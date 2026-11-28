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
