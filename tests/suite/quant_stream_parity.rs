use anvil::gguf::{edit_tensor_report, parse, PrecisionReport};
use anvil::quant::{block_bytes, dequantize_block, quantize_block, BLOCK};
use anvil::{Axis, Edit, EditSpec, Matrix, Tensor, Value};

fn fixture(dtype: u32, rows: usize, cols: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"GGUF");
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(&1u64.to_le_bytes());
    bytes.extend_from_slice(&0u64.to_le_bytes());
    bytes.extend_from_slice(&1u64.to_le_bytes());
    bytes.extend_from_slice(b"w");
    bytes.extend_from_slice(&2u32.to_le_bytes());
    bytes.extend_from_slice(&(rows as u64).to_le_bytes());
    bytes.extend_from_slice(&(cols as u64).to_le_bytes());
    bytes.extend_from_slice(&dtype.to_le_bytes());
    let offset = ((bytes.len() + 8 + 31) / 32) * 32;
    bytes.extend_from_slice(&0u64.to_le_bytes());
    bytes.resize(offset, 0);
    let source: Vec<f32> = (0..rows * cols).map(|i| ((i * 17 % 79) as f32 - 39.0) / 7.0).collect();
    for values in source.chunks_exact(BLOCK) { bytes.extend_from_slice(&quantize_block(dtype, values).unwrap()); }
    bytes.extend_from_slice(b"trailing-data");
    bytes
}

// Independent materialized reference preserves the pre-optimization contract.
fn reference(bytes: &[u8], spec: &EditSpec) -> Result<(Vec<u8>, PrecisionReport), String> {
    let parsed = parse(bytes)?;
    let info = parsed.tensor("w").unwrap();
    let rows = info.dims[0];
    let cols = info.dims[1];
    let width = block_bytes(info.dtype).unwrap();
    let start = parsed.data_offset + info.offset;
    let count = rows * cols / BLOCK;
    let mut values = Vec::new();
    for index in 0..count {
        let at = start + index * width;
        values.extend(dequantize_block(info.dtype, &bytes[at..at + width])?);
    }
    let mut tensor = Tensor::new(rows, cols, values)?;
    let mut applied = 0;
    for edit in spec.iter().filter(|edit| edit.matrix() == Matrix::DownProj) {
        tensor.apply(edit.axis(), edit.indices(), edit.value())?;
        applied += 1;
    }
    if applied == 0 { return Err("Why: spec has no down_proj edits for this tensor. Fix: add an edit with matrix down_proj.".into()); }
    let mut output = bytes.to_vec();
    let mut maximum = 0.0f32;
    for (index, values) in tensor.data().chunks_exact(BLOCK).enumerate() {
        let encoded = quantize_block(info.dtype, values)?;
        let decoded = dequantize_block(info.dtype, &encoded)?;
        for (before, after) in values.iter().zip(decoded) { maximum = maximum.max((before - after).abs()); }
        let at = start + index * width;
        output[at..at + width].copy_from_slice(&encoded);
    }
    Ok((output, PrecisionReport { dtype: info.dtype, max_abs_error: maximum }))
}

#[test]
fn quantized_edits_match_materialized_reference_byte_for_byte() {
    let cases = [
        EditSpec::new(vec![Edit::new(0, Matrix::DownProj, Axis::Row, &[2, 5], Value::Zero)]),
        EditSpec::new(vec![Edit::new(0, Matrix::DownProj, Axis::Col, &[1, 9], Value::Scale(0.3))]),
        EditSpec::new(vec![
            Edit::new(0, Matrix::DownProj, Axis::Row, &[1, 3], Value::Scale(0.7)),
            Edit::new(0, Matrix::DownProj, Axis::Col, &[2, 7], Value::Scale(1.3)),
            Edit::new(0, Matrix::DownProj, Axis::Row, &[3], Value::Zero),
        ]),
        EditSpec::new(vec![
            Edit::new(0, Matrix::DownProj, Axis::Col, &[2], Value::Scale(0.7)),
            Edit::new(0, Matrix::DownProj, Axis::Row, &[3], Value::Mean),
        ]),
    ];
    for dtype in [2, 6, 7, 8] {
        for (rows, cols) in [(8, 12), (3, 32), (12, 8)] {
            let bytes = fixture(dtype, rows, cols);
            for (case, spec) in cases.iter().enumerate() {
                if spec.iter().any(|edit| edit.indices().iter().any(|&i| i >= if edit.axis() == Axis::Row { rows } else { cols })) { continue; }
                let (expected, expected_precision) = reference(&bytes, spec).unwrap();
                let (actual, actual_precision) = edit_tensor_report(&bytes, "w", spec).unwrap();
                assert_eq!(actual, expected, "dtype {dtype}, {rows}x{cols}, case {case}");
                assert_eq!(actual_precision.dtype, expected_precision.dtype);
                assert_eq!(actual_precision.max_abs_error.to_bits(), expected_precision.max_abs_error.to_bits(), "dtype {dtype}, {rows}x{cols}, case {case}");
            }
        }
    }
}

#[test]
fn quantized_invalid_indices_match_materialized_errors() {
    let bytes = fixture(8, 8, 12);
    for edit in [
        Edit::new(0, Matrix::DownProj, Axis::Row, &[8], Value::Zero),
        Edit::new(0, Matrix::DownProj, Axis::Col, &[12], Value::Scale(0.5)),
    ] {
        let spec = EditSpec::new(vec![edit]);
        assert_eq!(edit_tensor_report(&bytes, "w", &spec).unwrap_err(), reference(&bytes, &spec).unwrap_err());
    }
}

#[test]
fn quantized_blockwise_matches_reference_for_ordered_edit_combinations() {
    let mut state = 0x3719_2468_abcd_ef01u64;
    let mut next = || { state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); state };
    for dtype in [2, 6, 7, 8] {
        for (rows, cols) in [(8, 12), (3, 32), (12, 8), (2, 48)] {
            let bytes = fixture(dtype, rows, cols);
            for case in 0..40 {
                let mut edits = Vec::new();
                for _ in 0..4 {
                    let axis = if next() & 1 == 0 { Axis::Row } else { Axis::Col };
                    let bound = if axis == Axis::Row { rows } else { cols };
                    let index = (next() as usize) % bound;
                    let value = match next() % 4 { 0 => Value::Zero, 1 => Value::Scale(0.1), 2 => Value::Scale(2.0), _ => Value::Scale(0.7) };
                    edits.push(Edit::new(0, Matrix::DownProj, axis, &[index], value));
                }
                let spec = EditSpec::new(edits);
                let (expected, expected_precision) = reference(&bytes, &spec).unwrap();
                let (actual, actual_precision) = edit_tensor_report(&bytes, "w", &spec).unwrap();
                assert_eq!(actual, expected, "dtype {dtype}, {rows}x{cols}, case {case}");
                assert_eq!(actual_precision.max_abs_error.to_bits(), expected_precision.max_abs_error.to_bits(), "dtype {dtype}, {rows}x{cols}, case {case}");
            }
        }
    }
}

#[test]
fn q8_untouched_blocks_match_reference_at_scale_and_code_boundaries() {
    let spec = EditSpec::new(vec![Edit::new(0, Matrix::DownProj, Axis::Row, &[0], Value::Zero)]);
    for scale in [0x0000u16, 0x0001, 0x03ff, 0x0400, 0x0401, 0x3c00, 0x7bfe, 0x7bff, 0x7c00, 0x7e00, 0x8000, 0xbc00, 0xfc00] {
        for pattern in 0..6 {
            let mut bytes = fixture(8, 2, 32);
            let parsed = parse(&bytes).unwrap();
            let at = parsed.data_offset + 34;
            bytes[at..at + 2].copy_from_slice(&scale.to_le_bytes());
            for i in 0..32 { bytes[at + 2 + i] = ((i as i16 * 7 - 108) as i8) as u8; }
            match pattern {
                0 => bytes[at + 2] = 127,
                1 => bytes[at + 2] = (-127i8) as u8,
                2 => { bytes[at + 2] = 127; bytes[at + 3] = 128; },
                3 => bytes[at + 2] = 126,
                4 => bytes[at + 2..at + 34].fill(0),
                _ => { bytes[at + 2] = 127; bytes[at + 3] = 129; },
            }
            let (expected, expected_precision) = reference(&bytes, &spec).unwrap();
            let (actual, actual_precision) = edit_tensor_report(&bytes, "w", &spec).unwrap();
            assert_eq!(actual, expected, "scale {scale:04x}, pattern {pattern}");
            assert_eq!(actual_precision.max_abs_error.to_bits(), expected_precision.max_abs_error.to_bits(), "scale {scale:04x}, pattern {pattern}");
        }
    }
}

#[test]
fn parallel_chunks_match_reference_for_every_quantized_dtype() {
    let (rows, cols) = (1024, 544);
    let spec = EditSpec::new(vec![
        Edit::new(0, Matrix::DownProj, Axis::Row, &[0, 17, 17, 1023], Value::Scale(0.9)),
        Edit::new(0, Matrix::DownProj, Axis::Col, &[3, 100, 543], Value::Scale(1.2)),
        Edit::new(0, Matrix::DownProj, Axis::Row, &[500], Value::Zero),
        Edit::new(0, Matrix::DownProj, Axis::Col, &[100], Value::Scale(0.5)),
    ]);
    for dtype in [2, 6, 7, 8] {
        let bytes = fixture(dtype, rows, cols);
        let (expected, expected_precision) = reference(&bytes, &spec).unwrap();
        let (actual, actual_precision) = edit_tensor_report(&bytes, "w", &spec).unwrap();
        assert!(actual == expected, "dtype {dtype} bytes differ");
        assert_eq!(actual_precision.max_abs_error.to_bits(), expected_precision.max_abs_error.to_bits());
    }
}

fn float_fixture(dtype: u32, rows: usize, cols: usize, raw: &[u32]) -> Vec<u8> {
    let mut bytes = fixture(dtype, 0, 0);
    bytes.truncate(0);
    bytes.extend_from_slice(b"GGUF");
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(&1u64.to_le_bytes());
    bytes.extend_from_slice(&0u64.to_le_bytes());
    bytes.extend_from_slice(&1u64.to_le_bytes());
    bytes.extend_from_slice(b"w");
    bytes.extend_from_slice(&2u32.to_le_bytes());
    bytes.extend_from_slice(&(rows as u64).to_le_bytes());
    bytes.extend_from_slice(&(cols as u64).to_le_bytes());
    bytes.extend_from_slice(&dtype.to_le_bytes());
    let offset = ((bytes.len() + 8 + 31) / 32) * 32;
    bytes.extend_from_slice(&0u64.to_le_bytes());
    bytes.resize(offset, 0);
    for i in 0..rows * cols {
        let word = raw[i % raw.len()];
        if dtype == 0 { bytes.extend_from_slice(&word.to_le_bytes()); } else { bytes.extend_from_slice(&(word as u16).to_le_bytes()); }
    }
    bytes.extend_from_slice(b"trailing-data");
    bytes
}

fn float_reference(bytes: &[u8], spec: &EditSpec) -> Result<Vec<u8>, String> {
    let parsed = parse(bytes)?;
    let info = parsed.tensor("w").unwrap();
    let (rows, cols) = (info.dims[0], info.dims[1]);
    let width = if info.dtype == 0 { 4 } else { 2 };
    let start = parsed.data_offset + info.offset;
    let mut values = Vec::new();
    for i in 0..rows * cols {
        let s = start + i * width;
        values.push(match info.dtype {
            0 => f32::from_le_bytes([bytes[s], bytes[s + 1], bytes[s + 2], bytes[s + 3]]),
            32 => anvil::gguf::bf16_to_f32(u16::from_le_bytes([bytes[s], bytes[s + 1]])),
            _ => anvil::gguf::f16_to_f32(u16::from_le_bytes([bytes[s], bytes[s + 1]])),
        });
    }
    let mut tensor = Tensor::new(rows, cols, values)?;
    let mut applied = 0;
    for edit in spec.iter().filter(|edit| edit.matrix() == Matrix::DownProj) {
        tensor.apply(edit.axis(), edit.indices(), edit.value())?;
        applied += 1;
    }
    if applied == 0 { return Err("Why: spec has no down_proj edits for this tensor. Fix: add an edit with matrix down_proj.".into()); }
    let mut out = bytes.to_vec();
    for (i, value) in tensor.data().iter().enumerate() {
        let s = start + i * width;
        match info.dtype {
            0 => out[s..s + 4].copy_from_slice(&value.to_le_bytes()),
            32 => out[s..s + 2].copy_from_slice(&anvil::gguf::f32_to_bf16(*value).to_le_bytes()),
            _ => out[s..s + 2].copy_from_slice(&anvil::gguf::f32_to_f16(*value).to_le_bytes()),
        }
    }
    Ok(out)
}

#[test]
fn float_edits_match_materialized_reference_for_every_bit_pattern() {
    let halves: Vec<u32> = (0..65536u32).collect();
    let singles: Vec<u32> = (0..70_000u32).map(|i| i.wrapping_mul(2_654_435_761)).chain([0x7f80_0000, 0xff80_0000, 0x7fc0_0001, 0x8000_0000, 1]).collect();
    let cases = [
        EditSpec::new(vec![Edit::new(0, Matrix::DownProj, Axis::Row, &[2, 5, 5], Value::Scale(0.7))]),
        EditSpec::new(vec![Edit::new(0, Matrix::DownProj, Axis::Col, &[1, 9], Value::Zero)]),
        EditSpec::new(vec![
            Edit::new(0, Matrix::DownProj, Axis::Row, &[1, 3], Value::Scale(0.7)),
            Edit::new(0, Matrix::DownProj, Axis::Col, &[2, 7, 7], Value::Scale(1.3)),
            Edit::new(0, Matrix::DownProj, Axis::Row, &[3], Value::Zero),
            Edit::new(0, Matrix::DownProj, Axis::Col, &[2], Value::Scale(0.5)),
        ]),
        EditSpec::new(vec![
            Edit::new(0, Matrix::DownProj, Axis::Col, &[2], Value::Scale(0.7)),
            Edit::new(0, Matrix::DownProj, Axis::Row, &[3], Value::Mean),
        ]),
    ];
    for (dtype, raw, rows, cols) in [(1u32, &halves, 256, 256), (32, &halves, 256, 256), (0, &singles, 70, 1001), (1, &halves, 16, 16)] {
        let bytes = float_fixture(dtype, rows, cols, raw);
        for (case, spec) in cases.iter().enumerate() {
            let expected = float_reference(&bytes, spec).unwrap();
            let (actual, precision) = edit_tensor_report(&bytes, "w", spec).unwrap();
            assert!(actual == expected, "dtype {dtype} case {case} bytes differ");
            assert_eq!(precision.max_abs_error, 0.0);
        }
        let bad = EditSpec::new(vec![Edit::new(0, Matrix::DownProj, Axis::Row, &[rows], Value::Zero)]);
        assert_eq!(edit_tensor_report(&bytes, "w", &bad).unwrap_err(), float_reference(&bytes, &bad).unwrap_err());
        let none = EditSpec::new(vec![Edit::new(0, Matrix::GateProj, Axis::Row, &[0], Value::Zero)]);
        assert_eq!(edit_tensor_report(&bytes, "w", &none).unwrap_err(), float_reference(&bytes, &none).unwrap_err());
    }
}

#[test]
fn parallel_mean_fallback_matches_reference() {
    let spec = EditSpec::new(vec![
        Edit::new(0, Matrix::DownProj, Axis::Col, &[3], Value::Scale(1.5)),
        Edit::new(0, Matrix::DownProj, Axis::Row, &[7, 600], Value::Mean),
        Edit::new(0, Matrix::DownProj, Axis::Col, &[40], Value::Mean),
    ]);
    for dtype in [2, 6, 7, 8] {
        let bytes = fixture(dtype, 1024, 544);
        let (expected, expected_precision) = reference(&bytes, &spec).unwrap();
        let (actual, actual_precision) = edit_tensor_report(&bytes, "w", &spec).unwrap();
        assert!(actual == expected, "dtype {dtype} bytes differ");
        assert_eq!(actual_precision.max_abs_error.to_bits(), expected_precision.max_abs_error.to_bits());
    }
}