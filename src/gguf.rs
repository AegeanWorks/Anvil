//! Pure GGUF subset reader and f32 tensor editor. No I/O, no environment:
//! the shell maps the file and passes a byte slice in.

use crate::{EditSpec, Matrix, Tensor};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TensorInfo {
    pub name: String,
    pub dims: Vec<usize>,
    pub dtype: u32,
    pub offset: usize,
}

#[derive(Clone, Debug)]
pub struct Gguf {
    pub version: u32,
    pub tensors: Vec<TensorInfo>,
}

impl Gguf {
    pub fn tensor(&self, name: &str) -> Option<&TensorInfo> {
        self.tensors.iter().find(|t| t.name == name)
    }
}

struct Cursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.pos.checked_add(n).ok_or_else(|| "Why: GGUF offset overflow.".to_string())?;
        if end > self.bytes.len() {
            return Err(format!("Why: GGUF truncated at offset {} (need {} bytes).", self.pos, n));
        }
        let slice = &self.bytes[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, String> { Ok(self.take(1)?[0]) }
    fn u16(&mut self) -> Result<u16, String> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Result<u32, String> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn u64(&mut self) -> Result<u64, String> {
        let b = self.take(8)?;
        Ok(u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]))
    }
    fn string(&mut self) -> Result<String, String> {
        let n = self.u64()? as usize;
        let b = self.take(n)?;
        String::from_utf8(b.to_vec()).map_err(|_| "Why: GGUF key/tensor name is not UTF-8.".into())
    }

    fn skip_value(&mut self, kind: u32) -> Result<(), String> {
        match kind {
            0 | 7 => { self.u8()?; }
            1 => { self.u8()?; }
            2 | 3 => { self.u16()?; }
            4 | 5 | 6 => { self.u32()?; }
            10 | 11 | 12 => { self.u64()?; }
            8 => { self.string()?; }
            9 => {
                let element = self.u32()?;
                let count = self.u64()?;
                for _ in 0..count { self.skip_value(element)?; }
            }
            other => return Err(format!("Why: unsupported GGUF metadata type {other}. Fix: use a standard GGUF file.")),
        }
        Ok(())
    }
}

/// Parse the GGUF header and tensor descriptors. Tensor data is not copied.
pub fn parse(bytes: &[u8]) -> Result<Gguf, String> {
    let mut c = Cursor { bytes, pos: 0 };
    if c.take(4)? != b"GGUF" {
        return Err("Why: not a GGUF file (bad magic). Fix: point at a GGUF model.".into());
    }
    let version = c.u32()?;
    let tensor_count = c.u64()?;
    let kv_count = c.u64()?;
    for _ in 0..kv_count {
        let _key = c.string()?;
        let kind = c.u32()?;
        c.skip_value(kind)?;
    }
    let mut tensors = Vec::new();
    for _ in 0..tensor_count {
        let name = c.string()?;
        let n_dim = c.u32()?;
        let mut dims = Vec::new();
        for _ in 0..n_dim {
            let d = c.u64()? as usize;
            if d == 0 { return Err("Why: GGUF tensor has a zero dimension.".into()); }
            dims.push(d);
        }
        let dtype = c.u32()?;
        let offset = c.u64()? as usize;
        tensors.push(TensorInfo { name, dims, dtype, offset });
    }
    Ok(Gguf { version, tensors })
}

/// Apply validated down_proj edits to one f32 tensor and return the whole GGUF
/// file with only those weight bytes changed. Header and padding are preserved.
pub fn edit_tensor(bytes: &[u8], name: &str, spec: &EditSpec) -> Result<Vec<u8>, String> {
    let gguf = parse(bytes)?;
    let info = gguf.tensor(name).ok_or_else(|| {
        format!("Why: GGUF has no tensor {name:?}. Fix: check the tensor name.")
    })?;
    if info.dtype != 0 {
        return Err(format!("Why: tensor {name:?} is not F32. Fix: convert it first (only F32 edits are supported)."));
    }
    if info.dims.len() != 2 {
        return Err(format!("Why: tensor {name:?} is not 2-D. Fix: select a matrix weight."));
    }
    let rows = info.dims[0];
    let cols = info.dims[1];
    let count = rows.checked_mul(cols).ok_or_else(|| "Why: tensor size overflow.".to_string())?;
    let end = info.offset.checked_add(count * 4).ok_or_else(|| "Why: tensor offset overflow.".to_string())?;
    if end > bytes.len() {
        return Err(format!("Why: tensor {name:?} data runs past the file. Fix: use a complete GGUF."));
    }
    let mut weights = Vec::with_capacity(count);
    for i in 0..count {
        let s = info.offset + i * 4;
        weights.push(f32::from_le_bytes([bytes[s], bytes[s + 1], bytes[s + 2], bytes[s + 3]]));
    }
    let mut tensor = Tensor::new(rows, cols, weights)?;
    let mut applied = 0;
    for edit in spec.iter().filter(|e| e.matrix() == Matrix::DownProj) {
        tensor.apply(edit.axis(), edit.indices(), edit.value())?;
        applied += 1;
    }
    if applied == 0 {
        return Err("Why: spec has no down_proj edits for this tensor. Fix: add an edit with matrix down_proj.".into());
    }
    let mut out = bytes.to_vec();
    for (i, value) in tensor.data().iter().enumerate() {
        let s = info.offset + i * 4;
        out[s..s + 4].copy_from_slice(&value.to_le_bytes());
    }
    Ok(out)
}
