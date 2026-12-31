use cad_values::{Vec2, Vec3};

use super::{beziers, is_closed, open_beziers};
use crate::vec_geom::Vec2Geom;

fn v(x: f64, y: f64) -> Vec2 {
    Vec2::new(x, y)
}

fn close(a: Vec2, b: Vec2) -> bool {
    (a - b).len() <= 1e-12
}

/// An end mirrored in its neighbour has the knot intervals either side of it equal, so the
/// derivative there is the chord over its interval and the end's control a third of the way along
/// the chord. A curve that ends where it starts keeps both ends so, where the closed spline through
/// the same points leaves the first one the way it comes back to it.
#[test]
fn an_open_curve_leaves_and_arrives_along_its_end_chords_where_its_ends_meet() {
    let points = [v(0.0, 3.0), v(0.0, 21.0), v(15.0, 33.0), v(0.0, 3.0)];
    let open = open_beziers(&points, None).unwrap();
    assert_eq!(open.len(), 3);
    for (piece, ends) in open.iter().zip(points.windows(2)) {
        assert_eq!([piece[0], piece[3]], [ends[0], ends[1]]);
    }
    // (0, 3) + (0, 18) / 3 and (0, 3) + (15, 30) / 3.
    assert!(close(open[0][1], v(0.0, 9.0)), "{:?}", open[0]);
    assert!(close(open[2][2], v(5.0, 13.0)), "{:?}", open[2]);

    let fit = points.map(|p| Vec3::new(p.x, p.y, 0.0));
    assert!(is_closed(&fit));
    let closed = beziers(&fit).unwrap();
    assert!(closed[0][1].x < -1.0, "a corner turned: {:?}", closed[0]);
    // Between the ends, where no neighbour wraps round, the two are one curve.
    let middle = closed[1].map(|q| v(q.x, q.y));
    assert_eq!(open[1], middle);
}

/// Through points whose ends lie apart it is the spline [`beziers`] draws, turned at its end alone
/// where it is given a way to arrive; two points make a straight cubic, its controls at the thirds.
/// Fewer points, a way with no direction and numbers that are not finite make none.
#[test]
fn an_open_curve_is_the_spline_through_its_points() {
    let points = [v(0.0, 0.0), v(0.0, 20.0), v(15.0, 32.0), v(40.0, 30.0)];
    let fit = points.map(|p| Vec3::new(p.x, p.y, 0.0));
    let spline: Vec<[Vec2; 4]> = beziers(&fit)
        .unwrap()
        .iter()
        .map(|piece| piece.map(|q| v(q.x, q.y)))
        .collect();
    assert_eq!(open_beziers(&points, None).unwrap(), spline);
    let turned = open_beziers(&points, Some(v(2.0, 0.0))).unwrap();
    assert_eq!(turned[..2], spline[..2]);
    let ([start, out, before, end], was) = (turned[2], spline[2]);
    assert_eq!([start, out, end], [was[0], was[1], was[3]]);
    assert!(close(before, end - v(was[2].dist(end), 0.0)), "{before:?}");

    let two = [v(0.0, 0.0), v(30.0, 18.0)];
    let straight = open_beziers(&two, None).unwrap();
    assert_eq!(straight.len(), 1);
    assert!(close(straight[0][1], v(10.0, 6.0)) && close(straight[0][2], v(20.0, 12.0)));

    assert_eq!(open_beziers(&two[..1], None), None);
    assert_eq!(open_beziers(&points, Some(Vec2::ZERO)), None);
    assert_eq!(
        open_beziers(&[two[0], v(f64::NAN, 0.0), two[1]], None),
        None
    );
}
