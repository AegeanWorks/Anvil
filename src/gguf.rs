//! Pure GGUF subset reader and f32 tensor editor. No I/O, no environment:
//! the shell maps the file and passes a byte slice in.

use crate::quant::{block_bytes, dequantize_block_into, quantize_block_into, BLOCK};
use crate::{Axis, EditSpec, Matrix, Tensor, Value};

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
    /// Absolute byte position where tensor data begins. In a real GGUF every
    /// TensorInfo.offset is relative to this base, not to the file start.
    pub data_offset: usize,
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

    // Same checks as string(), without allocating the skipped value.
    fn skip_string(&mut self) -> Result<(), String> {
        let n = self.u64()? as usize;
        let b = self.take(n)?;
        std::str::from_utf8(b).map(|_| ()).map_err(|_| "Why: GGUF key/tensor name is not UTF-8.".into())
    }

    // Fast path for GGUF arrays of strings (element type 8). The generic
    // fallback calls skip_string() once per element, paying for two take()
    // calls (checked_add + slice + bounds check + cursor write) plus a UTF-8
    // validation. Here each length-prefixed body is walked with a local index
    // and direct loads, collapsing the two take() calls into one checked end
    // offset per element. Truncation and overflow errors, their offsets, and
    // the UTF-8 error are reproduced byte-for-byte from take()/skip_string().
    fn skip_string_array(&mut self, count: u64) -> Result<(), String> {
        let bytes = self.bytes;
        let len = bytes.len();
        let mut pos = self.pos;
        for _ in 0..count {
            // Length prefix: exactly what take(8) + u64::from_le_bytes reads.
            let prefix_end = pos
                .checked_add(8)
                .ok_or_else(|| "Why: GGUF offset overflow.".to_string())?;
            if prefix_end > len {
                return Err(format!("Why: GGUF truncated at offset {pos} (need 8 bytes)."));
            }
            let n = u64::from_le_bytes([
                bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3],
                bytes[pos + 4], bytes[pos + 5], bytes[pos + 6], bytes[pos + 7],
            ]) as usize;
            // Body: exactly what take(n) reads, with the same truncation and
            // overflow errors and the same body-relative offset.
            let end = prefix_end
                .checked_add(n)
                .ok_or_else(|| "Why: GGUF offset overflow.".to_string())?;
            if end > len {
                return Err(format!("Why: GGUF truncated at offset {prefix_end} (need {n} bytes)."));
            }
            if std::str::from_utf8(&bytes[prefix_end..end]).is_err() {
                return Err("Why: GGUF key/tensor name is not UTF-8.".to_string());
            }
            pos = end;
        }
        self.pos = pos;
        Ok(())
    }

    fn skip_value(&mut self, kind: u32) -> Result<(), String> {
        match kind {
            0 | 7 => { self.u8()?; }
            1 => { self.u8()?; }
            2 | 3 => { self.u16()?; }
            4 | 5 | 6 => { self.u32()?; }
            10 | 11 | 12 => { self.u64()?; }
            8 => { self.skip_string()?; }
            9 => {
                let element = self.u32()?;
                let count = self.u64()?;
                if element == 8 {
                    self.skip_string_array(count)?;
                } else {
                    let width = match element { 0 | 1 | 7 => 1, 2 | 3 => 2, 4 | 5 | 6 => 4, 10 | 11 | 12 => 8, _ => 0 };
                    let total = (count as usize).checked_mul(width).filter(|_| count <= usize::MAX as u64);
                    match total {
                        // Fixed-width arrays that fit are skipped in one step; a short or
                        // other array falls back to per-element skipping for identical errors.
                        Some(total) if width > 0 && self.bytes.len() - self.pos >= total => { self.take(total)?; }
                        _ => for _ in 0..count { self.skip_value(element)?; },
                    }
                }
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
        c.skip_string()?;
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
    // GGUF tensor offsets are relative to the data section, which begins at
    // the header end rounded up to the file alignment (32 by default).
    let data_offset = (c.pos + 31) & !31;
    Ok(Gguf { version, data_offset, tensors })
}

/// IEEE-754 half to f32, as a pure bit operation.
pub fn f16_to_f32(h: u16) -> f32 {
    let sign = ((h as u32 & 0x8000) << 16) as u32;
    let exp = ((h >> 10) & 0x1f) as i32;
    let mant = (h & 0x03ff) as u32;
    let bits = if exp == 0 {
        if mant == 0 {
            sign
        } else {
            let mut m = mant;
            let mut e = exp;
            while m & 0x0400 == 0 { m <<= 1; e -= 1; }
            // A half subnormal is (mant / 1024) * 2^-14. After normalization the
            // value is (m / 1024) * 2^(e - 14), so the biased f32 exponent is
            // e - 14 + 127 = e + 113, not e + 127.
            sign | (((e + 113) as u32) << 23) | ((m & 0x03ff) << 13)
        }
    } else if exp == 31 {
        sign | 0x7f80_0000 | (mant << 13)
    } else {
        sign | (((exp - 15 + 127) as u32) << 23) | (mant << 13)
    };
    f32::from_bits(bits)
}

/// f32 to IEEE-754 half, round-to-nearest with overflow to infinity.
pub fn f32_to_f16(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xff) as i32 - 127;
    let mant = bits & 0x007f_ffff;
    if exp == 128 {
        return sign | 0x7e00; // NaN
    }
    if exp > 15 {
        return sign | 0x7c00; // infinity
    }
    if exp < -14 {
        // Half subnormals have a 2^-24 granularity: the mantissa with its
        // implicit bit is M * 2^(exp - 23), so the encoded half mantissa is
        // round(M / 2^(-exp - 1)). exp < -25 lies below half an ulp.
        if exp < -25 { return sign; }
        let shift = (-exp - 1) as u32;
        let rounded = ((mant | 0x0080_0000) + (1u32 << (shift - 1))) >> shift;
        return sign | rounded as u16;
    }
    let rounded = (mant + 0x1000) >> 13;
    if rounded == 0x0800 {
        let exp = exp + 1;
        if exp > 15 { return sign | 0x7c00; }
        return sign | (((exp + 15) as u16) << 10);
    }
    sign | (((exp + 15) as u16) << 10) | rounded as u16
}

/// GGML_TYPE_BF16 (dtype 32) to f32: the 16 high bits of an f32, zero-extended.
pub fn bf16_to_f32(b: u16) -> f32 {
    f32::from_bits((b as u32) << 16)
}

/// f32 to GGML_TYPE_BF16 with round-to-nearest-even on the discarded mantissa.
pub fn f32_to_bf16(value: f32) -> u16 {
    let mut bits = value.to_bits();
    let lsb = (bits >> 16) & 1;
    bits = bits.wrapping_add(0x7fff + lsb);
    (bits >> 16) as u16
}

/// The matrix a GGUF tensor name denotes, by suffix. Names anvil does not
/// recognize keep the historical down_proj channel so synthetic test tensors
/// and older single-matrix specs keep working.
pub fn matrix_for_tensor(name: &str) -> Matrix {
    if name.ends_with("ffn_gate.weight") {
        Matrix::GateProj
    } else if name.ends_with("ffn_up.weight") {
        Matrix::UpProj
    } else if name.ends_with("attn_output.weight") {
        Matrix::OProj
    } else if name.ends_with("attn_q.weight") {
        Matrix::QProj
    } else if name.ends_with("attn_k.weight") {
        Matrix::KProj
    } else if name.ends_with("attn_v.weight") {
        Matrix::VProj
    } else {
        Matrix::DownProj
    }
}

pub fn matrix_label(matrix: Matrix) -> &'static str {
    match matrix {
        Matrix::DownProj => "down_proj",
        Matrix::GateProj => "gate_proj",
        Matrix::UpProj => "up_proj",
        Matrix::OProj => "o_proj",
        Matrix::QProj => "q_proj",
        Matrix::KProj => "k_proj",
        Matrix::VProj => "v_proj",
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PrecisionReport {
    pub dtype: u32,
    pub max_abs_error: f32,
}

fn edit_quantized_report(
    bytes: &[u8], info: &TensorInfo, spec: &EditSpec, data_offset: usize, matrix: Matrix,
) -> Result<(TensorPatch, PrecisionReport), String> {
    let size = block_bytes(info.dtype).ok_or_else(|| "Why: unsupported quantized dtype.".to_string())?;
    if info.dims.len() != 2 {
        return Err("Why: quantized tensor is not 2-D. Fix: select a matrix weight.".into());
    }
    let rows = info.dims[0];
    let cols = info.dims[1];
    let total = rows.checked_mul(cols).ok_or_else(|| "Why: tensor size overflow.".to_string())?;
    if total % BLOCK != 0 {
        return Err(format!("Why: {total} values are not a multiple of the {BLOCK}-value quant block."));
    }
    let blocks = total / BLOCK;
    let start = data_offset.checked_add(info.offset).ok_or_else(|| "Why: tensor offset overflow.".to_string())?;
    let end = start.checked_add(blocks * size).ok_or_else(|| "Why: quant offset overflow.".to_string())?;
    if end > bytes.len() {
        return Err("Why: quantized tensor data runs past the file. Fix: use a complete GGUF.".into());
    }
    // Mean and true-input-coordinate edits are not block-local under the
    // blockwise fast path, so they go through the full dequantize/apply path.
    let needs_full = spec.iter().any(|edit| edit.matrix() == matrix
        && (edit.value() == Value::Mean || edit.axis() == Axis::GgufCol));
    if !needs_full {
        return edit_quantized_blockwise(bytes, info, spec, start, blocks, size, matrix);
    }
    let dtype = info.dtype;
    let threads = worker_count(blocks);
    let per = (blocks + threads - 1) / threads;
    let mut weights = vec![0.0f32; total];
    for result in parallel_chunks(&mut weights, per * BLOCK, threads, &|i, chunk: &mut [f32]| -> Result<(), String> {
        for (k, dst) in chunk.chunks_exact_mut(BLOCK).enumerate() {
            let at = start + (i * per + k) * size;
            let dst: &mut [f32; BLOCK] = dst.try_into().expect("block-sized chunk");
            dequantize_block_into(dtype, &bytes[at..at + size], dst)?;
        }
        Ok(())
    }) {
        result?;
    }
    let mut tensor = Tensor::new(rows, cols, weights)?;
    let mut applied = 0;
    for edit in spec.iter().filter(|e| e.matrix() == matrix) {
        tensor.apply(edit.axis(), edit.indices(), edit.value())?;
        applied += 1;
    }
    if applied == 0 {
        let label = matrix_label(matrix);
        return Err(format!("Why: spec has no {label} edits for this tensor. Fix: add an edit with matrix {label}."));
    }
    let mut out = bytes[start..start + blocks * size].to_vec();
    let data = tensor.data();
    let mut max_abs_error = 0.0f32;
    for result in parallel_chunks(&mut out, per * size, threads, &|i, chunk: &mut [u8]| -> Result<f32, String> {
        let mut maximum = 0.0f32;
        let mut encoded = [0u8; 34];
        let mut decoded = [0.0f32; BLOCK];
        for (k, dst) in chunk.chunks_exact_mut(size).enumerate() {
            let block = i * per + k;
            let values = &data[block * BLOCK..(block + 1) * BLOCK];
            let written = quantize_block_into(dtype, values, &mut encoded)?;
            dequantize_block_into(dtype, &encoded[..written], &mut decoded)?;
            for (before, after) in values.iter().zip(decoded.iter()) {
                maximum = maximum.max((before - after).abs());
            }
            dst.copy_from_slice(&encoded[..written]);
        }
        Ok(maximum)
    }) {
        max_abs_error = max_abs_error.max(result?);
    }
    Ok((TensorPatch { offset: start, bytes: out }, PrecisionReport { dtype, max_abs_error }))
}

const PARALLEL_MIN_BLOCKS: usize = 16_384;

fn worker_count(blocks: usize) -> usize {
    if blocks < PARALLEL_MIN_BLOCKS {
        1
    } else {
        std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).min(32)
    }
}

// Run `work(chunk_index, chunk)` over disjoint chunks, inline when one thread
// suffices. Results come back in chunk order.
fn parallel_chunks<T: Send, R: Send>(
    data: &mut [T], chunk_len: usize, threads: usize, work: &(impl Fn(usize, &mut [T]) -> R + Sync),
) -> Vec<R> {
    if threads <= 1 {
        return vec![work(0, data)];
    }
    std::thread::scope(|scope| {
        let handles: Vec<_> = data
            .chunks_mut(chunk_len)
            .enumerate()
            .map(|(i, chunk)| scope.spawn(move || work(i, chunk)))
            .collect();
        handles.into_iter().map(|h| h.join().expect("edit worker panicked")).collect()
    })
}
// Zero and scale edits are element-local, so each block is decoded, edited in
// spec order, requantized and written independently. Chunks of blocks run on
// scoped threads and write disjoint output ranges; the precision report is a
// max, which does not depend on chunk order. Only provably stable untouched Q8
// blocks bypass requantization, so every other block matches the reference.
struct BlockEdit {
    axis: Axis,
    value: Value,
    hits: Vec<u32>,
}

fn edit_quantized_blockwise(
    bytes: &[u8], info: &TensorInfo, spec: &EditSpec, start: usize, blocks: usize, size: usize, matrix: Matrix,
) -> Result<(TensorPatch, PrecisionReport), String> {
    let rows = info.dims[0];
    let cols = info.dims[1];
    if rows == 0 || cols == 0 {
        return Err("Why: tensor dimensions must be positive. Fix: use a real weight shape.".into());
    }
    let edits: Vec<_> = spec.iter().filter(|edit| edit.matrix() == matrix).collect();
    if edits.is_empty() {
        let label = matrix_label(matrix);
        return Err(format!("Why: spec has no {label} edits for this tensor. Fix: add an edit with matrix {label}."));
    }
    let plan = plan_edits(&edits, rows, cols)?;
    let mut touched = vec![false; blocks];
    for edit in &plan {
        for (index, &times) in edit.hits.iter().enumerate() {
            if times == 0 { continue; }
            match edit.axis {
                Axis::Row => {
                    let first = index * cols / BLOCK;
                    let last = (index * cols + cols - 1) / BLOCK;
                    touched[first..=last].fill(true);
                }
                Axis::Col if cols <= BLOCK => touched.fill(true),
                Axis::Col => {
                    for row in 0..rows { touched[(row * cols + index) / BLOCK] = true; }
                }
                // True input coordinates are routed to the full-dequant path, so
                // this arm is unreachable; marking everything keeps it safe if a
                // future caller forgets that routing.
                Axis::GgufCol => touched.fill(true),
            }
        }
    }    let dtype = info.dtype;
    let mut out = bytes[start..start + blocks * size].to_vec();
    let region = &mut out[..];
    let threads = worker_count(blocks);
    let per = (blocks + threads - 1) / threads;
    let work = |first_block: usize, chunk: &mut [u8]| -> Result<f32, String> {
        let mut maximum = 0.0f32;
        let mut values = [0.0f32; BLOCK];
        let mut encoded = [0u8; 34];
        let mut decoded = [0.0f32; BLOCK];
        for (k, dst) in chunk.chunks_exact_mut(size).enumerate() {
            let block = first_block + k;
            let at = start + block * size;
            let src = &bytes[at..at + size];
            if !touched[block] && dtype == 8 && q8_canonical(src) {
                continue;
            }
            dequantize_block_into(dtype, src, &mut values)?;
            if touched[block] {
                apply_block_edits(&mut values, block * BLOCK, cols, &plan);
            }
            let written = quantize_block_into(dtype, &values, &mut encoded)?;
            dequantize_block_into(dtype, &encoded[..written], &mut decoded)?;
            for (before, after) in values.iter().zip(decoded.iter()) { maximum = maximum.max((before - after).abs()); }
            dst.copy_from_slice(&encoded[..written]);
        }
        Ok(maximum)
    };
    let mut maximum = 0.0f32;
    for result in parallel_chunks(region, per * size, threads, &|i, chunk: &mut [u8]| work(i * per, chunk)) {
        maximum = maximum.max(result?);
    }
    Ok((TensorPatch { offset: start, bytes: out }, PrecisionReport { dtype, max_abs_error: maximum }))
}

fn apply_block_edits(values: &mut [f32; BLOCK], first: usize, cols: usize, plan: &[BlockEdit]) {
    for edit in plan {
        match edit.axis {
            Axis::Row => {
                for row in first / cols..=(first + BLOCK - 1) / cols {
                    let times = edit.hits[row];
                    if times == 0 { continue; }
                    let begin = first.max(row * cols);
                    let end = (first + BLOCK).min(row * cols + cols);
                    for value in &mut values[begin - first..end - first] { apply_op(value, edit.value, times); }
                }
            }
            // Unreachable: edit_quantized_report sends GgufCol specs to the full
            // dequantize/apply path, which uses Tensor::apply.
            Axis::GgufCol => {}
            Axis::Col => {
                let mut col = first % cols;
                for value in values.iter_mut() {
                    let times = edit.hits[col];
                    if times != 0 { apply_op(value, edit.value, times); }
                    col += 1;
                    if col == cols { col = 0; }
                }
            }
        }
    }
}
// Validate edit indices in spec order, then count how often each row or column
// is listed so element-local edits can be replayed per block or per element.
fn plan_edits(edits: &[&crate::Edit], rows: usize, cols: usize) -> Result<Vec<BlockEdit>, String> {
    let mut plan = Vec::with_capacity(edits.len());
    for edit in edits {
        for &index in edit.indices() {
            match edit.axis() {
                Axis::Row if index >= rows => return Err(format!("Why: row {index} outside 0..{rows}. Fix: correct the edit.")),
                Axis::Col if index >= cols => return Err(format!("Why: column {index} outside 0..{cols}. Fix: correct the edit.")),
                _ => {}
            }
        }
        let mut hits = vec![0u32; if edit.axis() == Axis::Row { rows } else { cols }];
        for &index in edit.indices() { hits[index] += 1; }
        plan.push(BlockEdit { axis: edit.axis(), value: edit.value(), hits });
    }
    Ok(plan)
}

fn apply_op(value: &mut f32, mode: Value, times: u32) {
    match mode {
        Value::Zero => *value = 0.0,
        Value::Scale(factor) => for _ in 0..times { *value *= factor },
        Value::Mean => unreachable!(),
    }
}

// Float tensors: only elements named by a zero or scale edit change, plus the
// untouched f16 values that the reference decode/encode round trip rewrites
// (infinities, NaNs and subnormals). Every other element is byte-identical.
fn edit_float_sparse(
    bytes: &[u8], dtype: u32, spec: &EditSpec, start: usize, rows: usize, cols: usize, width: usize, matrix: Matrix,
) -> Result<(TensorPatch, PrecisionReport), String> {
    if rows == 0 || cols == 0 {
        return Err("Why: tensor dimensions must be positive. Fix: use a real weight shape.".into());
    }
    let edits: Vec<_> = spec.iter().filter(|edit| edit.matrix() == matrix).collect();
    if edits.is_empty() {
        let label = matrix_label(matrix);
        return Err(format!("Why: spec has no {label} edits for this tensor. Fix: add an edit with matrix {label}."));
    }
    let plan = plan_edits(&edits, rows, cols)?;
    let mut out = bytes[start..start + rows * cols * width].to_vec();
    if dtype == 1 {
        let region = &mut out[..];
        let threads = if rows * cols < (1 << 22) { 1 } else { std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).min(32) };
        let per = ((rows * cols + threads - 1) / threads) * 2;
        std::thread::scope(|scope| {
            for chunk in region.chunks_mut(per) { scope.spawn(move || normalize_halves(chunk)); }
        });
    }
    let mut row_has = vec![false; rows];
    let mut col_has = vec![false; cols];
    for edit in &plan {
        let marks = if edit.axis == Axis::Row { &mut row_has } else { &mut col_has };
        for (index, &times) in edit.hits.iter().enumerate() { if times != 0 { marks[index] = true; } }
    }
    let col_list: Vec<usize> = (0..cols).filter(|&c| col_has[c]).collect();
    let mut element = |row: usize, col: usize| {
        let at = start + (row * cols + col) * width;
        let mut value = match dtype {
            0 => f32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]),
            32 => bf16_to_f32(u16::from_le_bytes([bytes[at], bytes[at + 1]])),
            _ => f16_to_f32(u16::from_le_bytes([bytes[at], bytes[at + 1]])),
        };
        for edit in &plan {
            let times = edit.hits[if edit.axis == Axis::Row { row } else { col }];
            if times != 0 { apply_op(&mut value, edit.value, times); }
        }
        let local = at - start;
        match dtype {
            0 => out[local..local + 4].copy_from_slice(&value.to_le_bytes()),
            32 => out[local..local + 2].copy_from_slice(&f32_to_bf16(value).to_le_bytes()),
            _ => out[local..local + 2].copy_from_slice(&f32_to_f16(value).to_le_bytes()),
        }
    };
    for row in 0..rows {
        if row_has[row] {
            for col in 0..cols { element(row, col); }
        } else {
            for &col in &col_list { element(row, col); }
        }
    }
    Ok((TensorPatch { offset: start, bytes: out }, PrecisionReport { dtype, max_abs_error: 0.0 }))
}

// Rewrite exactly the f16 values whose decode/encode round trip is not the
// identity: exponent 31 (infinity becomes NaN, NaN payloads canonicalize) and
// subnormals. All normal values and zeros round-trip exactly.
fn normalize_halves(chunk: &mut [u8]) {
    for pair in chunk.chunks_exact_mut(2) {
        let half = u16::from_le_bytes([pair[0], pair[1]]);
        let exponent = (half >> 10) & 0x1f;
        if exponent == 31 || (exponent == 0 && half & 0x03ff != 0) {
            pair.copy_from_slice(&f32_to_f16(f16_to_f32(half)).to_le_bytes());
        }
    }
}
// A positive normal half scale with an extremal +/-127 code and no -128
// requantizes exactly: the derived scale and all signed codes are unchanged.
// Subnormal, zero, negative and nonfinite scales use the full reference path.
fn q8_canonical(block: &[u8]) -> bool {
    let scale = u16::from_le_bytes([block[0], block[1]]);
    (0x0400..0x7c00).contains(&scale)
        && block[2..].iter().all(|&value| value != 128)
        && block[2..].iter().any(|&value| value == 127 || value == 129)
}

/// Apply validated down_proj edits and return only the edited GGUF bytes.
pub fn edit_tensor(bytes: &[u8], name: &str, spec: &EditSpec) -> Result<Vec<u8>, String> {
    Ok(edit_tensor_report(bytes, name, spec)?.0)
}

/// Same edit with a pure precision report: max absolute error introduced by
/// requantization (zero for floating dtypes).
pub fn edit_tensor_report(
    bytes: &[u8], name: &str, spec: &EditSpec,
) -> Result<(Vec<u8>, PrecisionReport), String> {
    let (patch, precision) = edit_tensor_patch(bytes, name, spec)?;
    Ok((patch.apply_to(bytes), precision))
}

/// The edited tensor bytes and where they go. Every byte outside
/// `offset..offset + bytes.len()` is unchanged, so a writer can copy the rest
/// straight from the source instead of building a full edited file in memory.
#[derive(Clone, PartialEq, Eq)]
pub struct TensorPatch {
    pub offset: usize,
    pub bytes: Vec<u8>,
}

impl TensorPatch {
    /// The full edited file: source bytes with the tensor region replaced.
    pub fn apply_to(&self, source: &[u8]) -> Vec<u8> {
        let mut out = source.to_vec();
        out[self.offset..self.offset + self.bytes.len()].copy_from_slice(&self.bytes);
        out
    }
}

impl std::fmt::Debug for TensorPatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "TensorPatch {{ offset: {}, len: {} }}", self.offset, self.bytes.len())
    }
}

/// Edit one tensor and return only its new bytes with a precision report.
pub fn edit_tensor_patch(
    bytes: &[u8], name: &str, spec: &EditSpec,
) -> Result<(TensorPatch, PrecisionReport), String> {
    let gguf = parse(bytes)?;
    let info = gguf.tensor(name).ok_or_else(|| {
        format!("Why: GGUF has no tensor {name:?}. Fix: check the tensor name.")
    })?;
    let matrix = matrix_for_tensor(name);
    if matches!(info.dtype, 2 | 6 | 7 | 8) {
        return edit_quantized_report(bytes, info, spec, gguf.data_offset, matrix);
    }
    let width = match info.dtype {
        0 => 4,
        1 | 32 => 2,
        other => return Err(format!("Why: tensor {name:?} has unsupported dtype {other}. Fix: use F32, F16, BF16 or Q4/Q5/Q8 weights.")),
    };
    if info.dims.len() != 2 {
        return Err(format!("Why: tensor {name:?} is not 2-D. Fix: select a matrix weight."));
    }
    let rows = info.dims[0];
    let cols = info.dims[1];
    let count = rows.checked_mul(cols).ok_or_else(|| "Why: tensor size overflow.".to_string())?;
    let start = gguf.data_offset.checked_add(info.offset).ok_or_else(|| "Why: tensor offset overflow.".to_string())?;
    let end = start.checked_add(count * width).ok_or_else(|| "Why: tensor offset overflow.".to_string())?;
    if end > bytes.len() {
        return Err(format!("Why: tensor {name:?} data runs past the file. Fix: use a complete GGUF."));
    }
    if !spec.iter().any(|edit| edit.matrix() == matrix && edit.value() == Value::Mean) {
        return edit_float_sparse(bytes, info.dtype, spec, start, rows, cols, width, matrix);
    }
    let mut weights = Vec::with_capacity(count);
    for i in 0..count {
        let s = start + i * width;
        let value = if width == 4 {
            f32::from_le_bytes([bytes[s], bytes[s + 1], bytes[s + 2], bytes[s + 3]])
        } else {
            let half = u16::from_le_bytes([bytes[s], bytes[s + 1]]);
            if info.dtype == 32 { bf16_to_f32(half) } else { f16_to_f32(half) }
        };
        weights.push(value);
    }
    let mut tensor = Tensor::new(rows, cols, weights)?;
    let mut applied = 0;
    for edit in spec.iter().filter(|e| e.matrix() == matrix) {
        tensor.apply(edit.axis(), edit.indices(), edit.value())?;
        applied += 1;
    }
    if applied == 0 {
        let label = matrix_label(matrix);
        return Err(format!("Why: spec has no {label} edits for this tensor. Fix: add an edit with matrix {label}."));
    }
    let mut out = bytes[start..end].to_vec();
    for (i, value) in tensor.data().iter().enumerate() {
        let s = i * width;
        if width == 4 {
            out[s..s + 4].copy_from_slice(&value.to_le_bytes());
        } else {
            let half = if info.dtype == 32 { f32_to_bf16(*value) } else { f32_to_f16(*value) };
            out[s..s + 2].copy_from_slice(&half.to_le_bytes());
        }
    }
    Ok((TensorPatch { offset: start, bytes: out }, PrecisionReport { dtype: info.dtype, max_abs_error: 0.0 }))
}

#[cfg(test)]
mod string_array_tests {
    use super::*;

    // Same header shape as tests/suite/gguf_metadata.rs: metadata followed by
    // one minimal 2x2 tensor table entry, so a truncated metadata buffer ends
    // exactly at the cut offset.
    fn gguf_with(metadata: &[u8], kv_count: u64) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"GGUF");
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(&1u64.to_le_bytes());
        bytes.extend_from_slice(&kv_count.to_le_bytes());
        bytes.extend_from_slice(metadata);
        bytes.extend_from_slice(&1u64.to_le_bytes());
        bytes.extend_from_slice(b"w");
        bytes.extend_from_slice(&2u32.to_le_bytes());
        bytes.extend_from_slice(&2u64.to_le_bytes());
        bytes.extend_from_slice(&2u64.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&0u64.to_le_bytes());
        bytes
    }

    // An array-of-strings metadata value: kind 9, element 8, then the given
    // count of length-prefixed strings.
    fn str_array(out: &mut Vec<u8>, name: &str, count: u64) {
        out.extend_from_slice(&(name.len() as u64).to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&9u32.to_le_bytes());
        out.extend_from_slice(&8u32.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
    }

    fn string(out: &mut Vec<u8>, value: &[u8]) {
        out.extend_from_slice(&(value.len() as u64).to_le_bytes());
        out.extend_from_slice(value);
    }

    #[test]
    fn string_array_fast_path_accepts_valid_strings() {
        let mut meta = Vec::new();
        str_array(&mut meta, "tokens", 3);
        for token in ["a", "bé", ""] { string(&mut meta, token.as_bytes()); }
        let gguf = parse(&gguf_with(&meta, 1)).unwrap();
        assert_eq!(gguf.tensors.len(), 1);
        assert_eq!(gguf.tensors[0].name, "w");
        assert_eq!(gguf.tensors[0].dims, vec![2, 2]);

        // A tokenizer-sized array exercises the tight loop repeatedly.
        let mut meta = Vec::new();
        str_array(&mut meta, "tokens", 1000);
        for i in 0..1000 { string(&mut meta, format!("token_{i}").as_bytes()); }
        let gguf = parse(&gguf_with(&meta, 1)).unwrap();
        assert_eq!(gguf.tensors.len(), 1);
        assert_eq!(gguf.tensors[0].name, "w");
    }

    #[test]
    fn string_array_truncated_length_prefix_keeps_exact_error() {
        let mut meta = Vec::new();
        str_array(&mut meta, "tokens", 2);
        string(&mut meta, b"a");
        meta.extend_from_slice(&[1u8, 2, 3]); // partial prefix for element 1
        let prefix_pos = 24 + meta.len() - 3; // 24-byte GGUF header
        let mut bytes = gguf_with(&meta, 1);
        bytes.truncate(prefix_pos + 3);
        assert_eq!(
            parse(&bytes).unwrap_err(),
            format!("Why: GGUF truncated at offset {prefix_pos} (need 8 bytes).")
        );
    }

    #[test]
    fn string_array_truncated_body_keeps_exact_error() {
        let mut meta = Vec::new();
        str_array(&mut meta, "tokens", 1);
        let n = 10u64;
        meta.extend_from_slice(&n.to_le_bytes());
        meta.extend_from_slice(b"short"); // 5 of the declared 10 bytes
        let body_pos = 24 + meta.len() - 5; // 24-byte GGUF header
        let mut bytes = gguf_with(&meta, 1);
        bytes.truncate(body_pos + 5);
        assert_eq!(
            parse(&bytes).unwrap_err(),
            format!("Why: GGUF truncated at offset {body_pos} (need {n} bytes).")
        );
    }

    #[test]
    fn string_array_invalid_utf8_keeps_exact_error() {
        let mut meta = Vec::new();
        str_array(&mut meta, "tokens", 2);
        string(&mut meta, b"ok");
        string(&mut meta, &[0xff, 0xfe]);
        assert_eq!(
            parse(&gguf_with(&meta, 1)).unwrap_err(),
            "Why: GGUF key/tensor name is not UTF-8."
        );
    }
}

#[cfg(test)]
mod half_conversion_tests {
    use super::{f16_to_f32, f32_to_f16};

    #[test]
    fn subnormal_half_scales_round_trip() {
        let ulp = 2f32.powi(-24);
        for (bits, units) in [(0x0001u16, 1.0f32), (0x0200, 512.0), (0x03fd, 1021.0), (0x03ff, 1023.0)] {
            let expected = units * ulp;
            let decoded = f16_to_f32(bits);
            assert!(
                (decoded - expected).abs() <= expected.abs() * 1e-6,
                "{bits:#06x}: decoded {decoded} expected {expected}"
            );
            assert_eq!(f32_to_f16(expected), bits, "{bits:#06x} re-encode");
        }
        assert_eq!(f16_to_f32(0x8001), -ulp);
        assert_eq!(f32_to_f16(-ulp), 0x8001);
    }

    #[test]
    fn normal_half_values_are_unchanged() {
        for bits in [0x3c00u16, 0xbc00, 0x7bff, 0x0400, 0x3555] {
            assert_eq!(f32_to_f16(f16_to_f32(bits)), bits, "{bits:#06x}");
        }
    }
}
