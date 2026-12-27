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
//!
//! Not upstream: no counterpart in SMLib. Deviations: none. No recursion.

use crate::error::Result;
use crate::geom::extent3d::Extent3d;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::crv_basic::Boundary;
use crate::nurbs::srf_basic::Surface as Net;
use crate::nurbs::srf_match::{kept_behind, side_onto};
use crate::query::api_queries::curve_closest_point;
use crate::query::edge::calculate_tight_bounding_box;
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

/// What a side put on the solid's edges is off them at most, as a part of the solid's tolerance.
const ON: f64 = 0.01;

/// `tool` put onto the solid `b` where it lies a hair off it (module docs), no point of it moved
/// farther than `within` for each side and each plane it is put on: `None` where nothing of it
/// moves, or where it crosses a plane one of its sides lies in. Only a polynomial spline is asked, over its whole box.
///
/// # Errors
///
/// Those of the edges' boxes, the closest points and the changes to the surface.
pub fn onto_solid(k: &Kernel, tool: &Surface, b: &Brep, within: f64) -> Result<Option<Surface>> {
    let SurfaceKind::BSpline(spline) = tool.kind() else {
        return Ok(None);
    };
    let Some(net) = spline.gw_nurb().filter(|n| !n.is_rational()) else {
        return Ok(None);
    };
    let mut net = net.clone();
    let mut moved = false;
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
    for side in SIDES {
        let on = ON * b.tolerance();
        let made = side_onto(&net, side, within, on, |p| nearest(k, b, &edges, p, within))?;
        if let Some(made) = made {
            net = made;
            moved = true;
        }
    }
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
    Ok(moved.then(|| Surface::from(BSplineSurface::from_gw_nurb(&net))))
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

/// The nearest point to `p` of the edges `edges` of `b` (each with its box, widened by `within`),
/// where one is within `within`.
fn nearest(
    k: &Kernel,
    b: &Brep,
    edges: &[(EdgeId, Extent3d)],
    p: Point3,
    within: f64,
) -> Result<Option<Point3>> {
    let mut best: Option<(f64, Point3)> = None;
    for (e, bx) in edges {
        if !bx.contains_point(p, 0.0) {
            continue;
        }
        let edge = b.edge(*e)?;
        let Some(curve) = edge.curve.as_ref() else {
            continue;
        };
        let foot = curve_closest_point(k, curve, p);
        let foot = crate::error::native_failure(foot)?;
        let inside = foot.filter(|f| edge.interval.contains_value(f.parameter, 0.0));
        // past the edge's own part of the curve, its nearer end
        let points = match inside {
            Some(f) => vec![f.closest.point],
            None => vec![
                curve.evaluate_point(k, edge.interval.min())?,
                curve.evaluate_point(k, edge.interval.max())?,
            ],
        };
        for q in points {
            let d = (q - p).length();
            if d <= within && best.is_none_or(|(least, _)| d < least) {
                best = Some((d, q));
            }
        }
    }
    Ok(best.map(|(_, q)| q))
}
