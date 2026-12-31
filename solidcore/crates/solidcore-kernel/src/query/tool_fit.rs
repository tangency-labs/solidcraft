//! A tool surface that lies a hair off the solid it was made on, put onto it: the B-rep half of a
//! split by a surface through a solid's own edges (solidcraft#41734). The surface half, and what
//! each change is bounded by, is [`crate::nurbs::srf_match`]'s `side_onto` and `kept_behind`.
//!
//! - **The sides** ([`onto_solid`]): a side of the tool's box that runs along edges of the solid,
//!   nowhere farther from them than its own fit may leave it, is put on them.
//! - **The planes:** a plane of the solid a side of the tool lies in, with the tool on one side of
//!   it but for a hair, is only touched: the tool is kept behind it. A tool that leaves the plane
//!   tangentially at that side (a skin carrying a wall on) passes it in a strip there otherwise,
//!   and the cut starts a crossing that leads nowhere. One that passes such a plane by more
//!   crosses it: its cut leaves the solid there and comes back, which putting its sides on the
//!   edges does not mend, so the tool is left as it is.
//! - **The proof:** keeping the tool behind one plane may move it past another or off an edge
//!   again. So the finished tool is asked once more: no control point of it, so nothing of it,
//!   is past a plane it was to be kept behind, and each side put on edges is proved within the
//!   solid's tolerance of them over its whole length ([`runs_along`]). One that is not is given up.
//!
//! Not upstream: no counterpart in SMLib. Deviations: none. No recursion.

use crate::curve::curve::Curve;
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::crv_basic::Boundary;
use crate::nurbs::srf_basic::{Direction, Surface as Net};
use crate::nurbs::srf_match::{kept_behind, side_onto};
use crate::nurbs::srf_tool::p1::extract_iso_crv;
use crate::query::edge::{calculate_tight_bounding_box, closest_point};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p1 as brep_p1;
use crate::topology::{Brep, EdgeId};

/// The sides of a surface's box.
const SIDES: [Boundary; 4] = [
    Boundary::Left,
    Boundary::Right,
    Boundary::Bottom,
    Boundary::Top,
];

/// What a side put on the solid's edges may be off them where it is asked, as a part of the solid's
/// tolerance.
const ON: f64 = 0.01;

/// The most stretches of a side [`runs_along`] asks for.
const STRETCHES: usize = 1024;

/// `tool` put onto the solid `b` where it lies a hair off it (module docs), no point of it moved
/// farther than `within` for each side and each plane it is put on: `None` where nothing of it
/// moves, where it crosses a plane one of its sides lies in, or where the finished tool is not
/// proved to lie on what it was put on. Only a polynomial spline is asked, and only where
/// `domain`, the part of it the tool covers, is its whole box.
///
/// # Errors
///
/// Those of the edges' boxes, the closest points and the changes to the surface.
pub fn onto_solid(
    k: &Kernel,
    tool: &Surface,
    domain: &Extent2d,
    b: &Brep,
    within: f64,
) -> Result<Option<Surface>> {
    // the whole spline is put onto the solid, so a part of it would come back grown
    let whole = tool.natural_uv_domain_with_nurb(k)?;
    if !whole.is_contained_by(domain, 0.0) {
        return Ok(None);
    }
    let SurfaceKind::BSpline(spline) = tool.kind() else {
        return Ok(None);
    };
    let Some(net) = spline.gw_nurb().filter(|n| !n.is_rational()) else {
        return Ok(None);
    };
    let mut net = net.clone();
    let mut reach = Extent3d::new();
    for p in net.rows().flatten() {
        reach.add_point(p.to_euclid());
    }
    reach.expand_absolute(within);
    // the edges a side may run along: those whose box meets the tool's
    let mut edges = Vec::new();
    for e in brep_p1::edges(b, None)? {
        let Some(mut bx) = calculate_tight_bounding_box(k, b, e)? else {
            continue;
        };
        bx.expand_absolute(within);
        if !bx.are_disjoint(&reach, 0.0) {
            edges.push((e, bx));
        }
    }
    let mut put = Vec::new();
    for side in SIDES {
        let on = ON * b.tolerance();
        let made = side_onto(&net, side, within, on, |p| {
            Ok(nearest(k, b, &edges, p, within)?.map(|(_, q)| q))
        })?;
        if let Some(made) = made {
            net = made;
            put.push(side);
        }
    }
    let mut moved = !put.is_empty();
    let mut seen: Vec<(Point3, Vec3)> = Vec::new();
    for f in brep_p1::faces(b, None)? {
        let face = b.face(f)?;
        let Some(surface) = face.surface.as_ref() else {
            continue;
        };
        let SurfaceKind::Plane(plane) = surface.kind() else {
            continue;
        };
        let normal = plane.evaluate_normal();
        let origin = surface.evaluate_point(k, face.uv_domain.evaluate(0.5, 0.5))?;
        let off = |p: Point3| (p - origin).dot(normal).abs();
        let again = |(o, n): &(Point3, Vec3)| {
            off(*o) <= b.tolerance() && n.cross(normal).length() <= ON * b.tolerance()
        };
        if seen.iter().any(again)
            || !SIDES
                .into_iter()
                .any(|s| side_row(&net, s).all(|p| off(p) <= within))
        {
            continue;
        }
        seen.push((origin, normal));
        if let Some(made) = kept_behind(&net, origin, normal, within)? {
            net = made;
            moved = true;
        } else if [normal, -normal]
            .into_iter()
            .all(|n| passes(&net, origin, n, within))
        {
            return Ok(None);
        }
    }
    if !moved {
        return Ok(None);
    }
    for (origin, normal) in seen {
        if kept_behind(&net, origin, normal, within)?.is_some() {
            return Ok(None);
        }
    }
    for side in put {
        if !runs_along(k, b, &edges, &side_curve(&net, side)?, within)? {
            return Ok(None);
        }
    }
    Ok(Some(Surface::from(BSplineSurface::from_gw_nurb(&net))))
}

/// Side `side` of `net` as a curve.
fn side_curve(net: &Net, side: Boundary) -> Result<Curve> {
    let at = net.parameter_bounds();
    let (t, along) = match side {
        Boundary::Left => (at.ul, Direction::V),
        Boundary::Right => (at.ur, Direction::V),
        Boundary::Bottom => (at.vb, Direction::U),
        Boundary::Top => (at.vt, Direction::U),
    };
    let curve = extract_iso_crv(net, t, along)?;
    Ok(Curve::from(BSplineCurve::from_gw_nurb(3, &curve)))
}

/// Whether every point of `side` is proved within the solid's tolerance of the edges `edges` of
/// `b` (as [`nearest`] takes them): stretch by stretch, each along one edge, a stretch that no
/// edge is proved for halved, so that a side may pass from one edge to the next.
fn runs_along(
    k: &Kernel,
    b: &Brep,
    edges: &[(EdgeId, Extent3d)],
    side: &Curve,
    within: f64,
) -> Result<bool> {
    let whole = side.natural_interval();
    let mut left = vec![(whole.min(), whole.max())];
    let mut asked = 0;
    while let Some((from, to)) = left.pop() {
        asked += 1;
        let middle = 0.5 * (from + to);
        if asked > STRETCHES || !(from < middle && middle < to) {
            return Ok(false);
        }
        let at = side.evaluate_point(k, middle)?;
        let Some((e, _)) = nearest(k, b, edges, at, within)? else {
            return Ok(false);
        };
        let edge = b.edge(e)?;
        let Some(curve) = edge.curve.as_ref() else {
            return Ok(false);
        };
        let (stretch, tol) = (Extent1d::from_min_max(from, to), b.tolerance());
        if !side.proved_near(k, &stretch, curve, &edge.interval, tol, &[])? {
            left.push((middle, to));
            left.push((from, middle));
        }
    }
    Ok(true)
}

/// Whether a control point of `net` lies more than `within` past the plane through `origin` with
/// unit normal `normal`.
fn passes(net: &Net, origin: Point3, normal: Vec3, within: f64) -> bool {
    net.rows()
        .flatten()
        .any(|c| (c.to_euclid() - origin).dot(normal) > within)
}

/// The control points of side `side` of `net`, which the side's curve lies between.
fn side_row(net: &Net, side: Boundary) -> impl Iterator<Item = Point3> + '_ {
    let (last_row, last_column) = (net.n(), net.m());
    net.rows().enumerate().flat_map(move |(i, r)| {
        r.iter()
            .enumerate()
            .filter(move |(j, _)| match side {
                Boundary::Left => i == 0,
                Boundary::Right => i == last_row,
                Boundary::Bottom => *j == 0,
                Boundary::Top => *j == last_column,
            })
            .map(|(_, c)| c.to_euclid())
    })
}

/// The nearest point to `p` of the edges `edges` of `b` (each with its box, widened by `within`)
/// and the edge it lies on, where one is within `within`.
fn nearest(
    k: &Kernel,
    b: &Brep,
    edges: &[(EdgeId, Extent3d)],
    p: Point3,
    within: f64,
) -> Result<Option<(EdgeId, Point3)>> {
    let mut best: Option<(f64, EdgeId, Point3)> = None;
    for (e, bx) in edges {
        if !bx.contains_point(p, 0.0) {
            continue;
        }
        let edge = b.edge(*e)?;
        let Some(curve) = edge.curve.as_ref() else {
            continue;
        };
        // over the edge's own part of the curve only: the rest of it may run nearer
        let foot = crate::error::native_failure(closest_point(k, b, *e, p))?.flatten();
        let ends = [edge.interval.min(), edge.interval.max()];
        for t in foot.map(|f| f.parameter).into_iter().chain(ends) {
            let q = curve.evaluate_point(k, t)?;
            let d = (q - p).length();
            if d <= within && best.is_none_or(|(least, _, _)| d < least) {
                best = Some((d, *e, q));
            }
        }
    }
    Ok(best.map(|(_, e, q)| (e, q)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::curve::p2::CurveKind;
    use crate::nurbs::crv_basic::Curve as Spline;
    use crate::nurbs::math::CPoint;
    use crate::primitive::api_curves::create_line_segment;
    use crate::primitive::api_trim_ops::create_planar_faces;

    fn at(x: f64, y: f64) -> Point3 {
        Point3::new(x, y, 0.0)
    }

    /// The planar face bounded by `curves`, and its edges as [`nearest`] takes them.
    fn face(k: &mut Kernel, curves: &[Curve]) -> (Brep, Vec<(EdgeId, Extent3d)>) {
        let b = create_planar_faces(k, curves).unwrap();
        let mut all = Extent3d::new();
        all.add_point(Point3::new(-100.0, -100.0, -100.0));
        all.add_point(Point3::new(100.0, 100.0, 100.0));
        let edges = b.edge_list().iter().map(|&e| (e, all)).collect();
        (b, edges)
    }

    fn line(a: Point3, z: Point3) -> Curve {
        Curve::from(create_line_segment(a, z).unwrap())
    }

    fn spline(points: &[Point3], degree: usize, knots: Vec<f64>) -> Curve {
        let points = points.iter().map(|p| CPoint::from_point(*p)).collect();
        let curve = Spline::new(points, degree, knots).unwrap();
        Curve::from(BSplineCurve::from_gw_nurb(3, &curve))
    }

    /// A hairpin that comes back 0.01 beside itself, its edge only the way out: the nearest point
    /// to one beside both legs is on the edge's own leg, though the leg past its end runs nearer.
    #[test]
    fn the_nearest_point_is_on_the_edges_own_part_of_its_curve() {
        let mut k = Kernel::default();
        let pin = [at(0.0, 0.0), at(20.0, 0.0), at(20.0, 0.01), at(0.0, 0.01)];
        let knots = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let pin = spline(&pin, 3, knots.to_vec());
        let (mut b, edges) = face(&mut k, &[pin, line(at(0.0, 0.01), at(0.0, 0.0))]);
        let long: Vec<_> = edges
            .into_iter()
            .filter(|(e, _)| {
                !matches!(
                    b.edge(*e).unwrap().curve.as_ref().unwrap().kind(),
                    CurveKind::Line(_)
                )
            })
            .collect();
        let e = long[0].0;
        let p = at(2.0, 0.008);
        let (_, whole) = nearest(&k, &b, &long, p, 0.02).unwrap().unwrap();
        assert!(whole.y > 0.009, "the way back: {whole:?}");
        let half = Extent1d::from_min_max(0.0, 0.5);
        b.edge_mut(e).unwrap().interval = half;
        let (on, own) = nearest(&k, &b, &long, p, 0.02).unwrap().unwrap();
        assert!(on == e && own.y < 0.001, "the way out: {own:?}");
        assert!((own.x - 2.0).abs() < 0.01, "{own:?}");
    }

    /// A side is proved along two edges in line, past the corner between them, and not where it
    /// leaves them between any samples: a bump 1e-3 high on a hundredth of its length.
    #[test]
    fn a_side_is_proved_along_its_whole_length() {
        let mut k = Kernel::default();
        let c = [
            at(0.0, 0.0),
            at(4.0, 0.0),
            at(9.0, 0.0),
            at(9.0, 5.0),
            at(0.0, 5.0),
        ];
        let sides: Vec<Curve> = (0..5).map(|i| line(c[i], c[(i + 1) % 5])).collect();
        let (b, edges) = face(&mut k, &sides);
        let along = |x: &[f64], y: &[f64]| {
            let p: Vec<Point3> = x.iter().zip(y).map(|(x, y)| at(*x, *y)).collect();
            let mut knots = vec![0.0];
            knots.extend(x);
            knots.push(9.0);
            spline(&p, 1, knots)
        };
        let straight = along(&[0.0, 9.0], &[0.0, 0.0]);
        assert!(runs_along(&k, &b, &edges, &straight, 0.01).unwrap());
        let bump = along(&[0.0, 5.0, 5.045, 5.09, 9.0], &[0.0, 0.0, -1e-3, 0.0, 0.0]);
        assert!(!runs_along(&k, &b, &edges, &bump, 0.01).unwrap());
    }
}
