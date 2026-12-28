use super::*;
use crate::eval::geometry::{Curve, Frame};

fn eval(c: &Curve) -> CurveEval {
    CurveEval::new(c).unwrap()
}

/// The x axis, each point's x its parameter.
fn axis() -> CurveEval {
    eval(&Curve::Line {
        start: [0.0; 3],
        end: [1.0, 0.0, 0.0],
    })
}

fn is(got: [f64; 2], want: [f64; 2]) -> bool {
    got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-12)
}

/// A circle of radius 2 about the origin leaves the half-plane x >= 1 at the angle π/3, where
/// 2 cos t = 1; the parameter given is still on it.
#[test]
fn a_circle_crosses_a_straight_boundary_at_its_angle() {
    let circle = eval(&Curve::Circle {
        frame: Frame {
            origin: [0.0; 3],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        },
        radius: 2.0,
    });
    let holds = |p: Vec3| p.x >= 1.0;
    let t = circle.face_crossing(3.0, 0.0, &holds);
    assert!((t - std::f64::consts::FRAC_PI_3).abs() < 1e-12, "{t}");
    assert!(holds(circle.point(t).unwrap()));
}

/// The face is 1 <= x <= 2 and is read over [0.9, 2.1]: the run read is cut back to the boundary
/// over what a joined face reads too.
#[test]
fn a_run_goes_up_to_the_crossing_where_a_joined_face_takes_the_rest() {
    let line = axis();
    let on = |p: Vec3| (1.0..=2.0).contains(&p.x);
    let part = |run, range, shared: &[[f64; 2]]| line.part_on_face(run, range, shared, &on);
    let read = [0.9, 2.1];
    let all = [0.0, 3.0];
    assert!(is(part(read, all, &[[0.0, 1.1], [1.9, 3.0]]), [1.0, 2.0]));
    assert!(is(part(read, all, &[[1.9, 3.0]]), [0.9, 2.0]));
    // a face narrower than its reading, or a curve that dips into it: a joined one reads all of it
    assert!(is(part(read, all, &[[0.0, 3.0]]), [1.0, 2.0]));
    // no joined face, one that does not reach the end, and the curve's own ends: as read
    assert_eq!(part(read, all, &[]), read);
    assert_eq!(part(read, all, &[[1.2, 1.8]]), read);
    assert_eq!(part(read, read, &[[0.9, 2.1]]), read);
    // neither end nor the middle of the part shared is the face's: as read
    assert_eq!(part([2.05, 2.1], [0.0, 2.1], &[[0.0, 3.0]]), [2.05, 2.1]);
    // a curve that ends on the boundary: nothing but its end
    let got = part([0.9, 1.0], [0.0, 1.0], &[[0.0, 1.0]]);
    assert!(is(got, [1.0, 1.0]), "{got:?}");
}
