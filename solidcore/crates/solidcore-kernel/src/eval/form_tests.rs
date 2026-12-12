//! The NURBS forms' tests: a whole turn's parameterization on its frame's quarter grid.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use super::*;

/// A whole turn starting a hair off a quarter line is parameterized exactly from that line (a
/// seam measured at coordinates tens of thousands of mm from the origin carries a few units of
/// the position's last place over the radius as its angle), while a seam really off the line by
/// more than that keeps its own start.
#[test]
fn a_whole_turn_a_hair_off_a_quarter_line_starts_on_it() {
    let far = 1.0 + 4.0e4 / 2.6;
    let hair = 64.0 * f64::EPSILON * far;
    let t = [1.9e-11, 1.9e-11 + TAU];
    assert!(
        t[0] > 0.0 && t[0] < hair,
        "the case's hair is within the room taken"
    );
    assert_eq!(whole_turn_on_line(t, far, 0.0), [0.0, TAU]);
    // The same whole turn the other side of the line, and a start genuinely off it.
    assert_eq!(
        whole_turn_on_line([-1.9e-11, -1.9e-11 + TAU], far, 0.0),
        [0.0, TAU]
    );
    assert_eq!(
        whole_turn_on_line([1.0e-5, 1.0e-5 + TAU], far, 0.0),
        [1.0e-5, 1.0e-5 + TAU]
    );
    // Less than a turn is never moved.
    assert_eq!(
        whole_turn_on_line([1.9e-11, 1.9e-11 + 1.0], far, 0.0),
        [1.9e-11, 1.9e-11 + 1.0]
    );
    // An edge's tolerance reach adds to the hair: a seam within the tolerance's angle of the
    // line is parameterized from it, one beyond it is not.
    let tol = 2e-5 * 2.6;
    assert_eq!(whole_turn_on_line(t, far, tol), [0.0, TAU]);
    assert_eq!(
        whole_turn_on_line([1.0e-5, 1.0e-5 + TAU], far, tol),
        [0.0, TAU]
    );
    assert_eq!(
        whole_turn_on_line([1.0e-4, 1.0e-4 + TAU], far, tol),
        [1.0e-4, 1.0e-4 + TAU]
    );
    // An interval that is not a finite range of at most a turn is left for `quarters` to refuse.
    assert_eq!(
        whole_turn_on_line([0.0, 2.0 * TAU], 1.0, tol),
        [0.0, 2.0 * TAU]
    );
    assert_eq!(
        whole_turn_on_line([0.0, f64::INFINITY], 1.0, tol),
        [0.0, f64::INFINITY]
    );
    let left = whole_turn_on_line([0.0, f64::NAN], 1.0, tol);
    assert_eq!(left[0], 0.0);
    assert!(left[1].is_nan());
}

/// The form of a whole-turn circle whose seam is a hair off a quarter line is four whole
/// quarters on the line: no control points a hair apart (issue #22886's check failure,
/// `SmBSplineCurve` test #15), and the edge's parameters run the form's whole range.
#[test]
fn a_whole_turn_circles_form_holds_no_hair_quarters() {
    let frame = Frame {
        origin: [4.0e4, 2.7e4, -1.8e4],
        x_axis: [0.95, -0.23, 0.21],
        y_axis: [-0.22, -0.06, 0.97],
    };
    let radius = 2.6;
    let t = [1.9e-11, 1.9e-11 + TAU];
    let (form, on) = curve(
        &Curve::Circle {
            frame: frame.clone(),
            radius,
        },
        t,
    )
    .unwrap();
    let Curve::RationalSpline { knots, homogeneous } = form else {
        panic!("a circle's form is a rational spline")
    };
    // The form's parameter counts quarter turns: the whole turn spans exactly four of them.
    assert!(
        (on[0] - 0.0).abs() < 1e-9 && (on[1] - 4.0).abs() < 1e-9,
        "{on:?}"
    );
    let least = homogeneous
        .windows(2)
        .map(|w| {
            let (a, b) = (
                [w[0][0] / w[0][3], w[0][1] / w[0][3], w[0][2] / w[0][3]],
                [w[1][0] / w[1][3], w[1][1] / w[1][3], w[1][2] / w[1][3]],
            );
            let d = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
            (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
        })
        .fold(f64::MAX, f64::min);
    assert!(least > radius * 0.1, "control points {least:e} apart");
    // The knots are whole quarters: the form is not cut to the hair.
    assert!(
        knots.iter().all(|k| (k.round() - k).abs() < 1e-9),
        "{knots:?}"
    );
}

/// A whole turn whose seam is really off the quarter line keeps its fifth quarter, cut to the
/// seam: #21017's stepped tapered hole closes on its seam that way.
#[test]
fn a_whole_turn_really_off_the_line_keeps_its_fifth_quarter() {
    let frame = Frame {
        origin: [0.0, 1.0, 0.0],
        x_axis: [1.0, 0.0, 0.0],
        y_axis: [0.0, 0.0, 1.0],
    };
    let (form, _) = curve(
        &Curve::Circle { frame, radius: 2.6 },
        [1.0e-5, 1.0e-5 + TAU],
    )
    .unwrap();
    let Curve::RationalSpline { knots, .. } = form else {
        panic!("a circle's form is a rational spline")
    };
    let last = *knots.last().unwrap();
    let first = knots[0];
    assert!((last - first - 4.0).abs() < 1e-9, "{knots:?}");
    assert!(first > 0.0 && last > 4.0, "{knots:?}");
}

/// An edge the read holds to a tolerance takes its whole turn's form from the quarter line its
/// start lies within that tolerance's angle of, circle or ellipse, on either side of any of the
/// four quarter lines; a start beyond the tolerance's angle keeps its own start (issue #22886's
/// near-origin seams, whose offsets the file holds rather than the position's rounding).
#[test]
fn a_whole_turn_within_its_tolerance_of_a_quarter_line_starts_on_it() {
    let tol = 1.0e-5;
    for (what, c, reach) in [
        (
            "circle",
            Curve::Circle {
                frame: Frame {
                    origin: [0.0, 0.0, 0.0],
                    x_axis: [1.0, 0.0, 0.0],
                    y_axis: [0.0, 0.0, 1.0],
                },
                radius: 2.6,
            },
            tol / 2.6,
        ),
        (
            "ellipse",
            Curve::Ellipse {
                frame: Frame {
                    origin: [0.0, 0.0, 0.0],
                    x_axis: [1.0, 0.0, 0.0],
                    y_axis: [0.0, 0.0, 1.0],
                },
                radii: [3.0, 1.5],
            },
            tol / 3.0,
        ),
    ] {
        for line in [0.0, FRAC_PI_2, FRAC_PI_2 * 2.0, -FRAC_PI_2] {
            for sign in [1.0, -1.0] {
                let inside = line + sign * reach * 0.9;
                let (form, on) = curve_within_tolerance(&c, [inside, inside + TAU], tol).unwrap();
                let Curve::RationalSpline { knots, .. } = form else {
                    panic!("{what}: a conic's form is a rational spline")
                };
                assert!(
                    (on[0] - line / FRAC_PI_2).abs() < 1e-9
                        && (on[1] - (line / FRAC_PI_2 + 4.0)).abs() < 1e-9,
                    "{what} at {line:+} {sign:+}: {on:?}"
                );
                assert!(
                    (knots[0] - on[0]).abs() < 1e-9
                        && (knots[knots.len() - 1] - on[1]).abs() < 1e-9,
                    "{what} at {line:+} {sign:+}: {knots:?}"
                );
                let outside = line + sign * reach * 1.1;
                let (form, on) = curve_within_tolerance(&c, [outside, outside + TAU], tol).unwrap();
                let Curve::RationalSpline { knots, .. } = form else {
                    panic!("{what}: a conic's form is a rational spline")
                };
                let (s0, s1) = (param(outside), param(outside + TAU));
                assert!(
                    (on[0] - s0).abs() < 1e-9 && (on[1] - s1).abs() < 1e-9,
                    "{what} at {line:+} {sign:+}: {on:?}"
                );
                // The kept start is off the line, so the form's knots are not whole quarters.
                assert!(
                    (knots[0].round() - knots[0]).abs() > 1e-9,
                    "{what} at {line:+} {sign:+}: {knots:?}"
                );
            }
        }
    }
}
