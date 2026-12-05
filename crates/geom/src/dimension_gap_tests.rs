use super::*;

fn p(x: f64, y: f64) -> [f64; 2] {
    [x, y]
}

const GAP: f64 = 3.5;

#[test]
fn a_crossing_line_leaves_a_gap_around_the_curve() {
    let runs = clear_runs(&[vec![p(50.0, 0.0), p(50.0, 100.0)]], &[p(0.0, 50.0), p(100.0, 50.0)], GAP);
    assert_eq!(runs.len(), 2, "{runs:?}");
    assert!((runs[0][1][0] - (50.0 - GAP)).abs() < 1e-9, "{runs:?}");
    assert!((runs[1][0][0] - (50.0 + GAP)).abs() < 1e-9, "{runs:?}");
}

#[test]
fn a_line_along_a_curve_is_not_drawn_over_it_and_a_clear_line_is_whole() {
    let curves = [vec![p(0.0, 0.0), p(100.0, 0.0)]];
    // An extension line on top of the edge, carried on past its end.
    let runs = clear_runs(&curves, &[p(20.0, 0.0), p(130.0, 0.0)], GAP);
    assert_eq!(runs.len(), 1, "{runs:?}");
    assert!((runs[0][0][0] - (100.0 + GAP)).abs() < 1e-9, "{runs:?}");
    // A polyline (a dimension arc) clear of every curve stays one run with all its points.
    let arc = [p(0.0, 20.0), p(10.0, 25.0), p(20.0, 20.0)];
    assert_eq!(clear_runs(&curves, &arc, GAP), vec![arc.to_vec()]);
}

#[test]
fn a_line_far_from_the_origin_keeps_its_gap_around_a_curve_meeting_it() {
    // A view zoomed far into the sketch: the line's coordinates are large next to the curve's, and
    // the small difference between them has to survive the intersection maths. Rounded too early the
    // two roots become one, the covered span is a point, and the line draws over the curve.
    let runs = clear_runs(&[vec![p(0.0, 2.0), p(0.0, 1024.0)]], &[p(-32768.0, 0.0), p(32768.0, 0.0)], GAP);
    let edge = (GAP * GAP - 4.0).sqrt();
    assert_eq!(runs.len(), 2, "{runs:?}");
    assert!((runs[0][1][0] + edge).abs() < 1e-6, "{runs:?}");
    assert!((runs[1][0][0] - edge).abs() < 1e-6, "{runs:?}");
}

#[test]
fn hostile_input_never_panics() {
    assert!(clear_runs(&[vec![p(1.0, 1.0)], vec![]], &[p(1.0, 1.0), p(1.0, 1.0)], GAP).is_empty());
    let nan = [vec![p(f64::NAN, 0.0), p(1.0, f64::INFINITY)]];
    let _ = clear_runs(&nan, &[p(0.0, 0.0), p(f64::NAN, 5.0)], GAP);
    let _ = clear_runs(&[], &[p(0.0, 0.0), p(1e300, -1e300)], f64::NAN);
}
