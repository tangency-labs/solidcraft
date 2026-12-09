use super::*;

/// The targets are the linkage conditions: order 2 the form in the curve's direction, order 3
/// `3·H₂(x₁, x₂) + H₃(x₁)`.
#[test]
fn the_targets_are_the_height_s_taylor_terms_along_the_curve() {
    let mut forms = [[0.0; MAX_CONTINUITY + 1]; MAX_CONTINUITY - 1];
    forms[0] = [2.0, 0.5, -1.0, 0.0, 0.0];
    forms[1] = [0.3, -0.2, 0.1, 0.7, 0.0];
    let jet = Jet { order: 3, forms };
    let (x1, x2) = ([0.8, 0.4], [0.1, -0.5]);
    let got = jet.targets(&[x1, x2]).unwrap();
    let h2 = |a: [f64; 2], b: [f64; 2]| 2.0 * a[0] * b[0] + 0.25 * (a[0] * b[1] + a[1] * b[0]) - a[1] * b[1];
    assert!((got[0] - h2(x1, x1)).abs() < 1e-14);
    assert!((got[1] - (3.0 * h2(x1, x2) + jet.form(3, x1).unwrap())).abs() < 1e-14);
    assert!(jet.targets(&[x1]).is_none(), "order 3 reads c″");
}

/// A jet that is not finite says so, and has no form beyond its order.
#[test]
fn a_jet_past_its_order_or_not_finite_is_refused() {
    let jet = Jet { order: 2, forms: [[f64::NAN; MAX_CONTINUITY + 1]; MAX_CONTINUITY - 1] };
    assert!(!jet.is_finite());
    assert!(jet.form(3, [1.0, 0.0]).is_none(), "beyond its order");
}
