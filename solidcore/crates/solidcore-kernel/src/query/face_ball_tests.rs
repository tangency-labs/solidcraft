#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use crate::geom::extent1d::Extent1d;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::math::{CPoint, NOW};
use crate::nurbs::srf_basic::Surface as Net;
use crate::topology::brep::sheet::sheet_on;

/// The sheet (x, y, z(x)) over x -10…10 and y -6…6, of degree 2 along x with the control heights
/// `z` at x = -10, -5, 0, 5, 10 and a double knot in the middle: two parabolas.
fn ridge(k: &mut Kernel, z: [f64; 5]) -> FaceBall {
    let (b, f) = ridge_sheet(k, z);
    FaceBall::of(k, &b, f).unwrap()
}

fn ridge_sheet(k: &mut Kernel, z: [f64; 5]) -> (Brep, FaceId) {
    let rows = [-10.0, -5.0, 0.0, 5.0, 10.0]
        .iter()
        .zip(z)
        .map(|(&x, z)| [-6.0, 6.0].map(|y| CPoint::new(x, y, z, NOW)).to_vec())
        .collect();
    let along = vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0];
    let net = Net::new(rows, 2, 1, along, vec![0.0, 0.0, 1.0, 1.0]).unwrap();
    let surface = Surface::from(BSplineSurface::from_gw_nurb(&net));
    sheet_on(k, surface, 1e-6).unwrap()
}

/// From (3, 1, 2) over a flat sheet, whose sides are x = ±10 and y = ±6, the nearest side is
/// √(5² + 2²) away. Over a sheet that rises to 8 in its middle the sides y = ±6 are bent: from
/// (0, 0, 8) they are 6 away, given to within the chords' distance and the edges' own.
#[test]
fn the_nearest_border_is_as_far_as_its_side() {
    let mut k = Kernel::default();
    let flat = ridge(&mut k, [0.0; 5]);
    let room = flat.room(Point3::new(3.0, 1.0, 2.0));
    assert!((room - 29f64.sqrt()).abs() < 2.0 * FLAT, "{room}");
    assert!(flat.room(Point3::new(10.0, 0.0, 0.0)) < 1e-9);
    let bent = ridge(&mut k, [0.0, 1.0, 8.0, 1.0, 0.0]);
    let room = bent.room(Point3::new(0.0, 0.0, 8.0));
    assert!(room <= 6.0 && room > 6.0 - 2.0 * FLAT, "{room}");
}

/// Lines beside the side y = 6 of a flat sheet, x -10…10: 0.03 inside it all along they are 0.03
/// off it; slanted by 0.01 a millimetre, 0.03 + 0.01 at the far end; past the corner at x = 10 as far
/// as they run on. Along the bent side of a ridge the line from its top, level, leaves it: at 0.1
/// from the crease the side is 0.14 - 0.0006 lower and the nearest of it is that by cos 54.5 deg.
/// Farther off than asked there is no answer.
#[test]
fn a_line_beside_a_border_is_as_far_as_its_ends() {
    let mut k = Kernel::default();
    let flat = ridge(&mut k, [0.0; 5]);
    let x = Vec3::new(1.0, 0.0, 0.0);
    let off = flat.beside(Point3::new(1.0, 5.97, 0.0), x * 2.0, 0.1);
    assert!((off - 0.03).abs() < 1e-5, "{off}");
    let slant = Vec3::new(1.0, 0.01, 0.0) * (1.0 + 1e-4f64).sqrt().recip();
    let off = flat.beside(Point3::new(1.0, 5.98, 0.0), slant * 2.0, 0.1);
    assert!((off - 0.04).abs() < 1e-5, "{off}");
    let off = flat.beside(Point3::new(9.0, 6.0, 0.0), x * 1.05, 0.1);
    assert!((off - 0.05).abs() < 1e-5, "{off}");
    assert_eq!(
        flat.beside(Point3::new(1.0, 5.8, 0.0), x * 2.0, 0.1),
        f64::INFINITY
    );
    let bent = ridge(&mut k, [0.0, 1.0, 8.0, 1.0, 0.0]);
    let off = bent.beside(Point3::new(0.0, 6.0, 8.0), x * 0.1, 0.2);
    assert!((off - 0.0812).abs() < 2.0 * FLAT, "{off}");
}

/// An edge that ends inside a span of its curve is a border to its own end only. The bent side
/// y = 6 of a ridge is one span up to its crease at x = 0; the edge cut off at x = -5, s = 0.5 of
/// it, where the side is 2.5 high and rises by 0.8, holds nothing of the side from there on.
#[test]
fn a_border_ends_where_its_edge_does() {
    let mut k = Kernel::default();
    let mut b = ridge_sheet(&mut k, [0.0, 1.0, 8.0, 1.0, 0.0]).0;
    let edges = crate::topology::brep::p1::edges(&b, None).unwrap();
    let at = |b: &Brep, e: EdgeId, t: f64| {
        let curve = b.edge(e).unwrap().curve.as_ref().unwrap();
        curve.evaluate_point(&Kernel::default(), t).unwrap()
    };
    let side = edges
        .into_iter()
        .find(|e| {
            let i = b.edge(*e).unwrap().interval;
            let middle = at(&b, *e, 0.5 * (i.min() + i.max()));
            middle.distance(Point3::new(0.0, 6.0, 8.0)) < 1e-9
        })
        .unwrap();
    let whole = b.edge(side).unwrap().interval;
    let quarter = |f: f64| whole.min() + f * (whole.max() - whole.min());
    let first = at(&b, side, quarter(0.25)).x < 0.0;
    let kept = if first {
        Extent1d::from_min_max(quarter(0.0), quarter(0.25))
    } else {
        Extent1d::from_min_max(quarter(0.75), quarter(1.0))
    };
    crate::topology::edge::set_interval(&mut b, side, &kept).unwrap();
    let mut chords = Vec::new();
    assert!(push_chords(&k, &b, side, &mut chords).unwrap());
    let near = |p: Point3| {
        chords
            .iter()
            .map(|c| distance_to_segment(p, c.a, c.b) - c.off)
            .fold(f64::INFINITY, f64::min)
    };
    assert!(near(Point3::new(-5.0, 6.0, 2.5)) <= 0.0);
    // At s = 0.6, x = -4, the side is 3.36 high: √(1 + 0.86²) from where the edge ends.
    let past = near(Point3::new(-4.0, 6.0, 3.36));
    assert!((past - 1.7396f64.sqrt()).abs() < 2.0 * FLAT, "{past}");
}

/// Two parabolas that meet in a crease at x = 0: with s = (x + 10) / 10 the first is
/// z = 2 s (1 - s) + 8 s², its slope 0.2 + 1.2 s, 1.4 at the crease. At x = -5 the slope is 0.8 and
/// changes by 0.12 a millimetre, so between the points 0.1 along the surface either way of there
/// the normal turns by 0.2 · 0.12 / (1 + 0.8²)^1.5 = 0.01143, and the bound is no more than a few
/// times that. A ball that reaches the crease has the whole angle of it, 2 atan 1.4, which lines
/// make as its supplement, 71.1 degrees.
#[test]
fn a_turn_is_bounded_from_both_sides_and_holds_a_crease() {
    let mut k = Kernel::default();
    let face = ridge(&mut k, [0.0, 1.0, 8.0, 1.0, 0.0]);
    let at = |s: f64| Point3::new(10.0 * s - 10.0, 0.0, 2.0 * s * (1.0 - s) + 8.0 * s * s);
    let turn = |s: f64, r: f64| {
        face.turn(at(s), Point2::new(s, 0.5), r)
            .unwrap()
            .unwrap_or(9.0)
    };
    let smooth = turn(0.5, 0.1);
    assert!((0.0112..0.05).contains(&smooth), "{smooth}");
    assert!(turn(0.5, 0.01) < 0.12 * smooth, "in step with the radius");
    let crease = std::f64::consts::PI - 2.0 * crate::math::det::atan2(1.4, 1.0);
    let over = turn(0.99, 0.2);
    assert!(over >= crease, "{over} over a crease of {crease}");
    // A flat sheet does not turn, but for the rounding of its bound.
    let flat = ridge(&mut k, [0.0; 5]);
    let none = flat.turn(Point3::ZERO, Point2::new(1.0, 0.5), 1.0).unwrap();
    assert!(none.is_some_and(|t| t < 1e-9), "{none:?}");
}
