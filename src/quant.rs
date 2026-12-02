//! Pure GGML quantized-block codec. Byte-in/byte-out: no file, clock or model IO.
//! Type numbers are the real GGUF/GGML enum, so blocks read from a standard
//! model file can be edited and written back unchanged.
//!
//! Q4_0 (2)  = f16 d + 16 nibbles              -> 18 bytes
//! Q5_0 (6)  = f16 d + 16 low nibbles + 4 high -> 22 bytes
//! Q5_1 (7)  = f16 d + f16 m + nibbles + high  -> 24 bytes
//! Q8_0 (8)  = f16 d + 32 int8 weights         -> 34 bytes

use crate::gguf::{f16_to_f32, f32_to_f16};

pub const BLOCK: usize = 32;
const MAX_BLOCK_BYTES: usize = 34;

pub fn block_bytes(dtype: u32) -> Option<usize> {
    match dtype {
        2 => Some(18),  // Q4_0
        6 => Some(22),  // Q5_0: scale only
        7 => Some(24),  // Q5_1: scale + minimum
        8 => Some(34),  // Q8_0
        _ => None,
    }
}

fn half(bytes: &[u8], at: usize) -> f32 {
    f16_to_f32(u16::from_le_bytes([bytes[at], bytes[at + 1]]))
}

pub fn dequantize_block(dtype: u32, bytes: &[u8]) -> Result<Vec<f32>, String> {
    let mut out = [0.0; BLOCK];
    dequantize_block_into(dtype, bytes, &mut out)?;
    Ok(out.to_vec())
}

/// Decode into caller-owned scratch space. Arithmetic and order match the Vec API.
pub fn dequantize_block_into(dtype: u32, bytes: &[u8], out: &mut [f32; BLOCK]) -> Result<(), String> {
    let size = block_bytes(dtype)
        .ok_or_else(|| format!("Why: dtype {dtype} is not a supported quantized block."))?;
    if bytes.len() < size {
        return Err(format!("Why: quantized block needs {size} bytes, got {}.", bytes.len()));
    }
    match dtype {
        2 => {
            let d = half(bytes, 0);
            for j in 0..16 { out[j] = ((bytes[2 + j] & 0x0f) as i32 - 8) as f32 * d; }
            for j in 0..16 { out[j + 16] = ((bytes[2 + j] >> 4) as i32 - 8) as f32 * d; }
        }
        6 | 7 => {
            let d = half(bytes, 0);
            let m = if dtype == 7 { half(bytes, 2) } else { 0.0 };
            let center = if dtype == 6 { 16.0 } else { 0.0 };
            let qs_at = if dtype == 7 { 4 } else { 2 };
            let qh_at = qs_at + 16;
            for j in 0..16 {
                let q = (bytes[qs_at + j] & 0x0f) as u32
                    | ((((bytes[qh_at + j / 8] >> (j % 8)) & 1) as u32) << 4);
                out[j] = (q as f32 - center) * d + m;
            }
            for j in 0..16 {
                let q = ((bytes[qs_at + j] >> 4) & 0x0f) as u32
                    | ((((bytes[qh_at + (j + 16) / 8] >> ((j + 16) % 8)) & 1) as u32) << 4);
                out[j + 16] = (q as f32 - center) * d + m;
            }
        }
        8 => {
            let d = half(bytes, 0);
            for i in 0..BLOCK {
                out[i] = (bytes[2 + i] as i8) as f32 * d;
            }
        }
        _ => unreachable!(),
    }
    Ok(())
}

fn clamp_u32(v: f32, max: u32) -> u32 {
    if !v.is_finite() { return 0; }
    v.round().max(0.0).min(max as f32) as u32
}

pub fn quantize_block(dtype: u32, values: &[f32]) -> Result<Vec<u8>, String> {
    let size = block_bytes(dtype).ok_or_else(|| format!("Why: dtype {dtype} is not supported."))?;
    let mut out = [0u8; MAX_BLOCK_BYTES];
    quantize_block_into(dtype, values, &mut out)?;
    Ok(out[..size].to_vec())
}

/// Encode into caller-owned scratch space and return the encoded byte count.
pub fn quantize_block_into(dtype: u32, values: &[f32], out: &mut [u8; MAX_BLOCK_BYTES]) -> Result<usize, String> {
    if values.len() != BLOCK {
        return Err(format!("Why: quantized block needs {BLOCK} values, got {}.", values.len()));
    }
    let size = block_bytes(dtype).ok_or_else(|| format!("Why: dtype {dtype} is not supported."))?;
    match dtype {
        2 => {
            let max_abs = values.iter().map(|v| v.abs()).fold(0.0f32, f32::max);
            let d = if max_abs == 0.0 { 0.0 } else { max_abs / 8.0 };
            out[0..2].copy_from_slice(&f32_to_f16(d).to_le_bytes());
            let mut qs = [0u8; 16];
            for j in 0..16 {
                let lo = clamp_u32(values[j] / d + 8.0, 15) as u8;
                let hi = clamp_u32(values[j + 16] / d + 8.0, 15) as u8;
                qs[j] = lo | (hi << 4);
            }
            out[2..18].copy_from_slice(&qs);
        }
        6 | 7 => {
            let min = values.iter().copied().fold(f32::INFINITY, f32::min);
            let max = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            let m = if dtype == 7 { min } else { 0.0 };
            let top = if dtype == 7 { (max - m) / 31.0 } else { max.abs() / 15.0 };
            let d = if top.is_finite() && top > 0.0 { top } else { 0.0 };
            let center = if dtype == 6 { 16.0 } else { 0.0 };
            out[0..2].copy_from_slice(&f32_to_f16(d).to_le_bytes());
            if dtype == 7 { out[2..4].copy_from_slice(&f32_to_f16(m).to_le_bytes()); }
            let mut qs = [0u8; 16];
            let mut qh = [0u8; 4];
            for j in 0..16 {
                let lo = clamp_u32(if d == 0.0 { center } else { (values[j] - m) / d + center }, 31);
                let hi = clamp_u32(if d == 0.0 { center } else { (values[j + 16] - m) / d + center }, 31);
                qs[j] = (lo as u8 & 0x0f) | ((hi as u8 & 0x0f) << 4);
                qh[j / 8] |= ((lo >> 4) as u8) << (j % 8);
                qh[(j + 16) / 8] |= ((hi >> 4) as u8) << ((j + 16) % 8);
            }
            let qs_at = if dtype == 7 { 4 } else { 2 };
            out[qs_at..qs_at + 16].copy_from_slice(&qs);
            out[qs_at + 16..size].copy_from_slice(&qh);
        }
        8 => {
            let max_abs = values.iter().map(|v| v.abs()).fold(0.0f32, f32::max);
            let d = if max_abs == 0.0 { 0.0 } else { max_abs / 127.0 };
            out[0..2].copy_from_slice(&f32_to_f16(d).to_le_bytes());
            for (i, v) in values.iter().enumerate() {
                let q = if d == 0.0 { 0.0 } else { (v / d).round() };
                let q = if q > 127.0 { 127 } else if q < -127.0 { -127 } else { q as i8 };
                out[2 + i] = q as u8;
            }
        }
        _ => unreachable!(),
    }
    Ok(size)
}

#[cfg(test)]
mod subnormal_scale_tests {
    use super::*;

    #[test]
    fn q8_block_with_subnormal_scale_round_trips() {
        let mut block = [0u8; 34];
        block[0..2].copy_from_slice(&0x03FDu16.to_le_bytes());
        for i in 0..32 {
            block[2 + i] = if i == 0 { 127 } else { (i as i8 - 16) as u8 };
        }
        let values = dequantize_block(8, &block).unwrap();
        assert!((values[0] - 127.0 * f16_to_f32(0x03FD)).abs() < 1e-12);
        let encoded = quantize_block(8, &values).unwrap();
        assert_eq!(encoded, block.to_vec());
    }
}
