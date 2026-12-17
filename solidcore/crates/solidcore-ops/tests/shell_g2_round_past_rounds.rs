//! A block rounded curvature-continuously on one top edge and r 1 on the other three,
//! shelled closed deeper than the r 1 rounds (tangency-labs/solidcraft#34111, SCX's truth
//! catalogue entry 235): the rounds collapse, the top and the sides are mated across them,
//! and where they end on the curvature-continuous round the offset vertex is on that
//! round's offset edge with the top.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::f64::consts::PI;

use solidcore_ops::blend::{blend, Blend, Corners};
use solidcore_ops::{make_box, CheckLevel};

/// The SCX catalogue's cavity of the shell 2 deep, from the section's own definition.
#[allow(clippy::unreadable_literal)] // as the catalogue writes it
const CAVITY_AT_2: f64 = 2473.3334963843;

/// The cavity is the block's inner parallel body: a prism along x, 30 - 2t long, whose
/// section is the 20 x 10 one inset by t, sharp where the r 1 rounds were (t >= 1) and
/// cut at the top front by the parallel of the curvature-continuous section. That section
/// takes off the area of a ball of radius 4, D0 = 16 (1 - pi/4), between tangents set back
/// 4, and turns a quarter; its parallel at t takes off D(t) = D0 - t (8 - L) + t² (1 - pi/4)
/// (Steiner: the strip between a convex arc of length L turning pi/2 and its parallel is
/// t L - t² pi/4, and the two tangent strips are 2 * 4 t - t²), L the section's length. So
/// V(t) = (30 - 2t) ((20 - 2t)(10 - 2t) - D(t)); L is read from the catalogue's cavity at
/// t = 2, and the cavities at 1 and 1.5 must follow. On main the shells 1 and 1.5 deep
/// were refused as collapsing at the rounds: the offset vertex where a round
/// ended on the curvature-continuous one was solved from the top's offset, which meets that
/// round's offset tangentially, and landed 1.6 off, so the round's end edge was not
/// squeezed out.
#[test]
fn a_shell_past_the_rounds_meets_the_curvature_continuous_round() {
    let c = 1.0 - PI / 4.0;
    let d0 = 16.0 * c;
    let d_at_2 = 16.0 * 6.0 - CAVITY_AT_2 / 26.0;
    let slope = (d0 + 4.0 * c - d_at_2) / 2.0;
    for t in [1.0_f64, 1.5, 2.0] {
        let b = make_box([0.0; 3], [30.0, 20.0, 10.0]).unwrap();
        let front = solidcore_ops::pick::edges(&b, &[[15.0, 0.0, 10.0]], 1e-6)
            .unwrap()
            .unwrap();
        blend(&b, Blend::Curvature, &front, &[4.0], &[], Corners::Filled).unwrap();
        let rest = solidcore_ops::pick::edges(
            &b,
            &[[30.0, 10.0, 10.0], [15.0, 20.0, 10.0], [0.0, 10.0, 10.0]],
            1e-6,
        )
        .unwrap()
        .unwrap();
        blend(&b, Blend::Round, &rest, &[1.0; 3], &[], Corners::Filled).unwrap();
        let before = b.volume(1e-10).unwrap();
        let order = b.to_record().unwrap().1;
        solidcore_ops::offset::shell(&b, &order, &[], -t).unwrap_or_else(|e| panic!("t {t}: {e}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "t {t}: {}", report.text);
        let d = d0 - slope * t + c * t * t;
        let want = (30.0 - 2.0 * t) * ((20.0 - 2.0 * t) * (10.0 - 2.0 * t) - d);
        let got = before - b.volume(1e-10).unwrap();
        assert!(
            (got - want).abs() < 1e-7 * want,
            "t {t}: cavity {got} against {want}"
        );
    }
}
