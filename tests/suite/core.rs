use anvil::{
    judge, Axis, Edit, EditSpec, Matrix, Metrics, Tensor, Value, Verdict, MAX_EDITS,
};

fn edit(layer: usize, axis: Axis, idx: &[usize]) -> Edit {
    Edit::new(layer, Matrix::DownProj, axis, idx, Value::Zero)
}

#[test]
fn edit_spec_is_capped_and_validated() {
    let too_many: Vec<usize> = (0..=MAX_EDITS).collect();
    assert!(EditSpec::new(vec![edit(0, Axis::Col, &too_many)])
        .validate(30)
        .is_err());
    assert!(EditSpec::new(vec![edit(30, Axis::Col, &[1])])
        .validate(30)
        .is_err());
    assert!(EditSpec::new(vec![edit(0, Axis::Col, &[])])
        .validate(30)
        .is_err());
    assert!(EditSpec::new(vec![Edit::new(
        0,
        Matrix::DownProj,
        Axis::Col,
        &[1],
        Value::Scale(f32::NAN)
    )])
    .validate(30)
    .is_err());
    assert!(EditSpec::new(vec![edit(0, Axis::Row, &[1, 2])])
        .validate(30)
        .is_ok());
}

#[test]
fn overlapping_edits_are_refused_because_a_scale_compounds() {
    // Wave 28's 72-103 candidate was built on an incumbent that already halves
    // 72-87, so its first step applied 0.5 twice and measured a quarter; the
    // mixture was only caught by reading the numbers (ADR-151). A spec cannot
    // express that by accident any more.
    let first = Edit::new(1, Matrix::DownProj, Axis::Row, &[72, 73, 74], Value::Scale(0.5));
    let overlapping = Edit::new(1, Matrix::DownProj, Axis::Row, &[74, 75], Value::Scale(0.5));
    let error = EditSpec::new(vec![first.clone(), overlapping]).validate(30).unwrap_err();
    assert!(error.contains("overlap"), "{error}");

    // Disjoint rows on the same tensor are the normal chain and still pass.
    let disjoint = Edit::new(1, Matrix::DownProj, Axis::Row, &[88, 89], Value::Scale(0.5));
    assert!(EditSpec::new(vec![first.clone(), disjoint]).validate(30).is_ok());

    // A different axis or matrix is a different set of weights, so it is free.
    let other_axis = Edit::new(1, Matrix::DownProj, Axis::Col, &[72], Value::Scale(0.5));
    let other_matrix = Edit::new(1, Matrix::UpProj, Axis::Row, &[72], Value::Scale(0.5));
    assert!(EditSpec::new(vec![first.clone(), other_axis, other_matrix]).validate(30).is_ok());
}

#[test]
fn row_and_col_edits_hit_different_weights() {
    // Crucible lesson: residual-stream units are down_proj ROWS, not columns.
    let data = vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
    let mut by_row = Tensor::new(2, 3, data.clone()).unwrap();
    let mut by_col = Tensor::new(2, 3, data).unwrap();
    by_row.apply(Axis::Row, &[1], Value::Zero).unwrap();
    by_col.apply(Axis::Col, &[1], Value::Zero).unwrap();
    assert_eq!(by_row.data(), &[1.0, 2.0, 3.0, 0.0, 0.0, 0.0]);
    assert_eq!(by_col.data(), &[1.0, 0.0, 3.0, 4.0, 0.0, 6.0]);
}

#[test]
fn gguf_col_targets_a_true_input_coordinate() {
    // dims[0]=4 is the contiguous axis, dims[1]=2 the neuron axis. A true input
    // coordinate i holds the flat values {i, i + dims[0]} = {i, i + 4}. The
    // historical Col steps by dims[1] = 2 instead, so on a non-square matrix the
    // two axes touch different weights; only on square matrices do they agree.
    let data = vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0];
    let mut gguf = Tensor::new(4, 2, data.clone()).unwrap();
    let mut col = Tensor::new(4, 2, data).unwrap();
    gguf.apply(Axis::GgufCol, &[1], Value::Scale(0.5)).unwrap();
    col.apply(Axis::Col, &[1], Value::Scale(0.5)).unwrap();
    // GgufCol: flat 1 and 5 -> 2 becomes 1, 6 becomes 3.
    assert_eq!(gguf.data(), &[1.0, 1.0, 3.0, 4.0, 5.0, 3.0, 7.0, 8.0]);
    // Col: flat 1, 3, 5, 7 -> 2, 4, 6, 8 halve.
    assert_eq!(col.data(), &[1.0, 1.0, 3.0, 2.0, 5.0, 3.0, 7.0, 4.0]);
    // Square: both axes are the same input coordinate.
    let square = vec![1.0, 2.0, 3.0, 4.0];
    let mut a = Tensor::new(2, 2, square.clone()).unwrap();
    let mut b = Tensor::new(2, 2, square).unwrap();
    a.apply(Axis::GgufCol, &[1], Value::Zero).unwrap();
    b.apply(Axis::Col, &[1], Value::Zero).unwrap();
    assert_eq!(a.data(), b.data());
    // Out-of-range input coordinates are refused.
    let mut t = Tensor::new(4, 2, vec![0.0; 8]).unwrap();
    assert!(t.apply(Axis::GgufCol, &[4], Value::Zero).is_err());
}

#[test]
fn quality_per_sec_rewards_speed_instead_of_inverting_it() {
    let m = Metrics { passed: 12, total: 20, median_tok_s: 20.0 };
    assert!((m.quality_per_sec() - 12.0).abs() < 1e-9);
}

#[test]
fn verdict_applies_the_crucible_win_rule() {
    let base = Metrics { passed: 10, total: 20, median_tok_s: 10.0 };
    let gain = Metrics { passed: 13, total: 20, median_tok_s: 10.0 };
    let control = Metrics { passed: 11, total: 20, median_tok_s: 10.0 };
    assert_eq!(judge(base, gain, &[control], 0.0), Verdict::Adopt);

    let weak = Metrics { passed: 12, total: 20, median_tok_s: 10.0 };
    assert_eq!(judge(base, weak, &[control], 0.0), Verdict::Reject);

    let close_control = Metrics { passed: 12, total: 20, median_tok_s: 10.0 };
    assert_eq!(judge(base, gain, &[close_control], 0.0), Verdict::Reject);

    assert_eq!(judge(base, gain, &[control], 3.0), Verdict::Reject);

    let slower = Metrics { passed: 13, total: 20, median_tok_s: 5.0 };
    assert_eq!(judge(base, slower, &[control], 0.0), Verdict::Tradeoff);

    let empty = Metrics { passed: 0, total: 0, median_tok_s: 0.0 };
    assert_eq!(judge(base, empty, &[], 0.0), Verdict::Invalid);
}
