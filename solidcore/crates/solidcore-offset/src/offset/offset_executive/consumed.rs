//! Remove protrusions whose opposing planar walls consume their entire cavity.
//!
//! Only the source of the inner offset is simplified. The shell's outer operand is
//! retained. A positive-weight control hull proves each removed face lies between
//! the opposing planes; a concave root distinguishes a rib from its persistent wall.
//! An exact shoulder cut reconstructs the surviving planar neighbors. The
//! persistent wall's new boundary must remain on its original trimmed face.
//!
//! Upstream: none (regularized inner offsets).
//! Deviations: finite topology walks and at most the input face count of
//! reconstruction passes, each strictly decreasing the face count. No recursion.

use std::collections::BTreeSet;

use crate::curve::curve::CurveKind;
use crate::error::Result;
use crate::geom::extent2d::Extent2d;
use crate::intersect::point_class::PointClassType;
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3};
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::math::{gamma, CPoint, NOW};
use crate::nurbs::nurbs_crv::crv_split;
use crate::surface::implicit::rounding_index;
use crate::surface::surface::SurfaceKind;
use crate::topology::brep::p1 as bp1;
use crate::topology::brep::p2::is_manifold_solid;
use crate::topology::brep::p3::with_nurb;
use crate::topology::edge;
use crate::topology::edgeuse::{p1 as eu, p2 as eu2};
use crate::topology::face::{p2 as face, p4 as face4};
use crate::topology::vertex;
use crate::topology::{Brep, FaceId};

const OP: &str = "offset::offset_executive::consumed";

#[derive(Clone, Copy)]
pub(in crate::offset) struct Plane {
    pub(in crate::offset) origin: Point3,
    pub(in crate::offset) normal: Vec3,
}

/// The plane of face `id` with its outward normal (the face use's orientation applied);
/// `None` for a face on another kind of surface.
pub(in crate::offset) fn plane(b: &Brep, id: FaceId) -> Result<Option<Plane>> {
    let Some(surface) = b.face(id)?.surface.as_ref() else {
        return Ok(None);
    };
    let SurfaceKind::Plane(p) = surface.kind() else {
        return Ok(None);
    };
    let Some(fu) = face::outer_faceuse(b, id)? else {
        return Ok(None);
    };
    let sign = if b.faceuse(fu)?.orientation == OrientType::Same {
        1.0
    } else {
        -1.0
    };
    Ok(Some(Plane {
        origin: p.position().origin(),
        normal: p.evaluate_normal().unitize()? * sign,
    }))
}

fn same_plane(a: Plane, b: Plane) -> bool {
    let magnitude = a.normal.x.abs() * (a.origin.x.abs() + b.origin.x.abs())
        + a.normal.y.abs() * (a.origin.y.abs() + b.origin.y.abs())
        + a.normal.z.abs() * (a.origin.z.abs() + b.origin.z.abs());
    magnitude.is_finite()
        && a.normal == b.normal
        && a.normal.dot(b.origin - a.origin).abs() <= gamma(32) * magnitude
}

pub(in crate::offset) fn match_plane(b: &Brep, p: Plane) -> Result<Option<FaceId>> {
    let mut found = None;
    for f in bp1::faces(b, None)? {
        if plane(b, f)?.is_some_and(|q| same_plane(p, q)) {
            if found.is_some() {
                return Ok(None);
            }
            found = Some(f);
        }
    }
    Ok(found)
}

/// Positive rational hulls enclose the trimmed boundary of a plane, or the entire
/// parameter rectangle of another analytic face or of a B-spline that is its own net.
/// A blend's fitted net would not prove containment of its definition and is
/// therefore ineligible.
pub(super) fn in_slab(k: &Kernel, b: &Brep, f: FaceId, p: Plane, gap: f64) -> Result<bool> {
    let tolerance = b.tolerance();
    Ok(hull(k, b, f, 1)?.is_some_and(|points| {
        points
            .iter()
            .all(|&point| point_in_slab(point, p, gap, tolerance))
    }))
}

/// The most pieces [`within_width`] cuts each curve and each parameter direction into.
const MAX_PIECES: u32 = 8;

/// The control points whose positive rational hulls enclose face `f` ([`in_slab`]): its
/// trimmed boundary curves' for a plane, else its surface's net over the face's parameter
/// rectangle, an analytic surface's or a plain B-spline's (a lofted wall: its net is the
/// surface, not a fit of a definition, [`crate::surface::surface::Surface::net_is_fitted`]).
/// Each curve, and the rectangle in each direction, is cut into `pieces` equal parts first,
/// each enclosed by its own net: the nets close in on the face as the parts shrink. `None`
/// where no hull proves it: a face of another kind, or a boundary or net that cannot be made.
fn hull(k: &Kernel, b: &Brep, f: FaceId, pieces: u32) -> Result<Option<Vec<CPoint>>> {
    hull_over(k, b, f, pieces, false)
}

/// How near a knot a bound of the rectangle given to `copy_sub_patch` is moved onto that knot
/// (`1e-8`, `nurbs::srf_tool::p1::extract_patch`), doubled: the doubling covers the rounding
/// of the sums on both sides.
const SNAP_REACH: f64 = 2.0e-8;

/// The bounds to ask `copy_sub_patch` for so that the patch it cuts holds all of `[lo, hi]`
/// of a net with the distinct `knots` between `least` and `most`. The cut moves a bound onto
/// a knot within [`SNAP_REACH`] of it, so a knot that near on the inner side of a bound
/// would leave the strip between them out of the patch. Such a bound is asked for two
/// reaches further out, no further than the net's own end: a knot the cut can move it onto
/// then lies on its outer side. `None` where a knot still lies within reach on the inner
/// side of a bound, as it can at the net's end, and for bounds that are not numbers or out
/// of order.
fn cut_holding(lo: f64, hi: f64, least: f64, most: f64, knots: &[f64]) -> Option<(f64, f64)> {
    if !(lo.is_finite() && hi.is_finite() && lo <= hi) {
        return None;
    }
    let inside_low = |from: f64| {
        knots
            .iter()
            .any(|&knot| knot > lo && knot < from + SNAP_REACH)
    };
    let inside_high = |from: f64| {
        knots
            .iter()
            .any(|&knot| knot < hi && knot > from - SNAP_REACH)
    };
    let low = if inside_low(lo) {
        (lo - 2.0 * SNAP_REACH).max(least)
    } else {
        lo
    };
    let high = if inside_high(hi) {
        (hi + 2.0 * SNAP_REACH).min(most)
    } else {
        hi
    };
    (!inside_low(low) && !inside_high(high)).then_some((low, high))
}

/// [`hull`], and with `whole` one whose nets hold the face's whole rectangle: the rectangle
/// cut out of the net is the one [`cut_holding`] gives, and its last part ends on the
/// rectangle's own bound. Without `whole` a knot within `1e-8` inside a bound of the face's
/// rectangle leaves the strip between them out of the nets.
fn hull_over(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    pieces: u32,
    whole: bool,
) -> Result<Option<Vec<CPoint>>> {
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(None);
    };
    let pieces = pieces.clamp(1, MAX_PIECES);
    if matches!(surface.kind(), SurfaceKind::Plane(_)) {
        // A linear functional on a bounded planar region attains its extrema on
        // the boundary. Enclose the actual trimmed curves: a rotated UV rectangle
        // can extend beyond the face and cannot decide this case tightly.
        return boundary_hull(k, b, f, pieces);
    }
    let own_net = matches!(surface.kind(), SurfaceKind::BSpline(_)) && !surface.net_is_fitted();
    if !(own_net || surface.is_analytic()?) {
        return Ok(None);
    }
    let Some(nurb) = with_nurb(k, surface)? else {
        return Ok(None);
    };
    let domain = face::uv_domain(b, f)?;
    let natural = nurb.natural_uv_domain();
    if !(domain.min().x >= natural.min().x
        && domain.max().x <= natural.max().x
        && domain.min().y >= natural.min().y
        && domain.max().y <= natural.max().y)
    {
        return Ok(None);
    }
    let domain = if whole {
        let u = nurb.knots(SurfParamType::U, None)?.0;
        let v = nurb.knots(SurfParamType::V, None)?.0;
        let (lo, hi, least, most) = (domain.min(), domain.max(), natural.min(), natural.max());
        let (Some(u), Some(v)) = (
            cut_holding(lo.x, hi.x, least.x, most.x, &u),
            cut_holding(lo.y, hi.y, least.y, most.y, &v),
        ) else {
            return Ok(None);
        };
        Extent2d::from_bounds(u.0, v.0, u.1, v.1)
    } else {
        domain
    };
    let mut points = Vec::new();
    let part = |lo: f64, hi: f64, i: u32| {
        if whole && i == pieces {
            hi
        } else {
            lo + (hi - lo) * f64::from(i) / f64::from(pieces)
        }
    };
    for i in 0..pieces {
        for j in 0..pieces {
            let rectangle = if pieces == 1 {
                domain
            } else {
                Extent2d::from_bounds(
                    part(domain.min().x, domain.max().x, i),
                    part(domain.min().y, domain.max().y, j),
                    part(domain.min().x, domain.max().x, i + 1),
                    part(domain.min().y, domain.max().y, j + 1),
                )
            };
            let patch = nurb.copy_sub_patch(&rectangle)?;
            let Some(net) = patch.gw_nurb() else {
                return Ok(None);
            };
            points.extend(net.rows().flatten().copied());
        }
    }
    Ok(Some(points))
}

/// The control points whose positive rational hulls enclose the trimmed boundary curves of
/// face `f`, each curve cut into `pieces` equal parts first. `None` for a face without edges
/// or a curve without a net.
fn boundary_hull(k: &Kernel, b: &Brep, f: FaceId, pieces: u32) -> Result<Option<Vec<CPoint>>> {
    let edges = face4::edges(b, f, None, false, None)?;
    if edges.is_empty() {
        return Ok(None);
    }
    let mut points = Vec::new();
    for e in edges {
        let Some(curve) = edge::create_trimmed_nurbs_curve(k, b, e)? else {
            return Ok(None);
        };
        let CurveKind::BSpline(curve) = curve.kind() else {
            return Ok(None);
        };
        let Some(net) = curve.gw_nurb() else {
            return Ok(None);
        };
        if net.cpts().is_empty() {
            return Ok(None);
        }
        if pieces == 1 {
            points.extend_from_slice(net.cpts());
            continue;
        }
        let (Some(&first), Some(&last)) = (net.knots().first(), net.knots().last()) else {
            return Ok(None);
        };
        if !first.is_finite() || !last.is_finite() || first >= last {
            return Ok(None);
        }
        let mut rest = net.clone();
        for i in 1..pieces {
            let at = first + (last - first) * f64::from(i) / f64::from(pieces);
            let Ok((piece, after)) = crv_split(&rest, at) else {
                return Ok(None);
            };
            points.extend_from_slice(piece.cpts());
            rest = after;
        }
        points.extend_from_slice(rest.cpts());
    }
    Ok(Some(points))
}

/// Whether the trimmed part of the B-spline face `f` lies on the near side of `p`
/// ([`in_slab`] with no upper bound), read from its boundary curves. The whole parameter
/// rectangle may cross `p` where the face does not: a thread's flank runs out along the
/// plane it stands on, and the rectangle goes on below it. Where the depth along `p`'s
/// normal is monotone along one parameter direction over the rectangle, the trimmed region
/// has no interior minimum: from any point of it, that parameter line falls until it leaves
/// the region, at its boundary. The depth is monotone there when every two neighbours of the
/// net along that direction step the same way and have one weight, for then the weights
/// factor out of the derivative in that direction. The edges
/// are held to the body's tolerance. `false` where that is not shown, and for a net fitted to
/// a definition, which is not the surface.
fn boundary_before(k: &Kernel, b: &Brep, f: FaceId, p: Plane) -> Result<bool> {
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(false);
    };
    if !matches!(surface.kind(), SurfaceKind::BSpline(_)) || surface.net_is_fitted() {
        return Ok(false);
    }
    let Some(nurb) = with_nurb(k, surface)? else {
        return Ok(false);
    };
    let Some(net) = nurb.gw_nurb() else {
        return Ok(false);
    };
    let rows: Vec<&[CPoint]> = net.rows().collect();
    let along = rows
        .iter()
        .flat_map(|row| row.windows(2))
        .filter_map(|pair| <[CPoint; 2]>::try_from(pair).ok());
    let across = rows
        .windows(2)
        .filter_map(|pair| <[&[CPoint]; 2]>::try_from(pair).ok())
        .flat_map(|[row, next]| row.iter().zip(next).map(|(&q, &r)| [q, r]));
    if !one_way(along, p) && !one_way(across, p) {
        return Ok(false);
    }
    let tolerance = b.tolerance();
    Ok(boundary_hull(k, b, f, 1)?.is_some_and(|points| {
        points
            .iter()
            .all(|&point| point_in_slab(point, p, f64::INFINITY, tolerance))
    }))
}

/// Whether every step of `steps` changes the depth along `p`'s normal in one sense, beyond
/// its rounding, between two control points of one positive weight. Coincident points do not
/// change it. `false` for no step.
fn one_way(steps: impl Iterator<Item = [CPoint; 2]>, p: Plane) -> bool {
    let (mut rises, mut falls) = (false, false);
    for [from, to] in steps {
        if from.w != to.w || !(from.w > 0.0 && from.w.is_finite()) {
            return false;
        }
        let (q, r) = (from.to_euclid(), to.to_euclid());
        if q == r {
            continue;
        }
        let step = -p.normal.dot(r - q);
        let magnitude = p.normal.x.abs() * (q.x.abs() + r.x.abs())
            + p.normal.y.abs() * (q.y.abs() + r.y.abs())
            + p.normal.z.abs() * (q.z.abs() + r.z.abs());
        // a step that is not a number shows no sense
        if step.abs().partial_cmp(&(gamma(32) * magnitude)) != Some(std::cmp::Ordering::Greater) {
            return false;
        }
        rises |= step > 0.0;
        falls |= step < 0.0;
    }
    rises != falls
}

/// Whether every face of `faces` lies, by its hulls ([`hull`]), between two planes at most
/// `width` apart, square to one of the unit `directions` (#22790): the plane through the
/// faces' lowest hull point along it, and the plane `width` beyond, each point's rounding
/// bounded as [`in_slab`] bounds it. The faces are cut into 1, 2, 4, then 8 pieces each way
/// until one direction holds them. `false` for a face without such a hull.
pub(in crate::offset) fn within_width(
    k: &Kernel,
    b: &Brep,
    faces: &[FaceId],
    directions: &[Vec3],
    width: f64,
) -> Result<bool> {
    if !width.is_finite() || directions.is_empty() {
        return Ok(false);
    }
    let tolerance = b.tolerance();
    let mut pieces = 1;
    while pieces <= MAX_PIECES {
        k.check_cancelled(OP)?;
        let mut points = Vec::new();
        for &f in faces {
            let Some(hull) = hull(k, b, f, pieces)? else {
                return Ok(false);
            };
            points.extend(hull);
        }
        if points.is_empty()
            || points
                .iter()
                .any(|point| point.w != NOW && !(point.w > 0.0 && point.w.is_finite()))
        {
            return Ok(false);
        }
        for &direction in directions {
            let low = points
                .iter()
                .map(|point| direction.dot(point.to_euclid()))
                .fold(f64::INFINITY, f64::min);
            if !low.is_finite() {
                continue;
            }
            let slab = Plane {
                origin: direction * low,
                normal: -direction,
            };
            if points
                .iter()
                .all(|&point| point_in_slab(point, slab, width, tolerance))
            {
                return Ok(true);
            }
        }
        pieces *= 2;
    }
    Ok(false)
}

/// The `n` of the `γ_n` within which a point of face `f`'s hulls ([`hull`]) lies off its exact
/// place, relative to its net's largest coordinate: for a surface the one sub-patch's count
/// (`implicit::rounding_index` of its degrees), and for a plane eight times that of the
/// highest degree of its boundary curves, each trimmed and then split up to seven times in a
/// row. `None` for a face without a hull.
fn hull_rounding(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<usize>> {
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(None);
    };
    if matches!(surface.kind(), SurfaceKind::Plane(_)) {
        let mut index = 0;
        for e in face4::edges(b, f, None, false, None)? {
            let Some(curve) = edge::create_trimmed_nurbs_curve(k, b, e)? else {
                return Ok(None);
            };
            let CurveKind::BSpline(curve) = curve.kind() else {
                return Ok(None);
            };
            let Some(net) = curve.gw_nurb() else {
                return Ok(None);
            };
            index = index.max(rounding_index(net.degree(), 0).saturating_mul(8));
        }
        return Ok(Some(index));
    }
    let Some(nurb) = with_nurb(k, surface)? else {
        return Ok(None);
    };
    let Some(net) = nurb.gw_nurb() else {
        return Ok(None);
    };
    let (p, q) = net.degrees();
    Ok(Some(rounding_index(p, q)))
}

/// Whether face `f` lies, by its hulls ([`hull`]), within `radius` of the line through
/// `origin` along the unit `axis`, clear of that radius by the face's tolerances: a cylinder
/// is convex, so it holds what the hull points hold. The face is cut into 1, 2, 4, then 8
/// pieces each way until they do. The hulls are those of the face's whole rectangle
/// ([`hull_over`]).
///
/// Each point's distance is taken with what it can be off by. First the largest tolerance of
/// the body, the face's edges and their vertices: the face's boundary lies that near its
/// curves. Then four `γ_n` of the largest coordinate of the points and the origin, `n` the
/// hull's cutting ([`hull_rounding`]) and 32 more for the test's own operations: a
/// coordinate off by `γ` moves the distance by at most `√3 γ`. A distance that overflows or
/// is not a number is not within the radius. `false` for a face without such a hull.
pub(in crate::offset) fn within_cylinder(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    origin: Point3,
    axis: Vec3,
    radius: f64,
) -> Result<bool> {
    if !radius.is_finite() {
        return Ok(false);
    }
    let mut slack = b.tolerance();
    for e in face4::edges(b, f, None, false, None)? {
        slack = slack.max(edge::tolerance(b, e)?);
        for v in edge::vertices(b, e, None)?.into_iter().flatten() {
            slack = slack.max(vertex::tolerance(b, v)?);
        }
    }
    let Some(index) = hull_rounding(k, b, f)? else {
        return Ok(false);
    };
    let rounding = 4.0 * gamma(index.saturating_add(32));
    let size = |q: Point3| q.x.abs().max(q.y.abs()).max(q.z.abs());
    let mut pieces = 1;
    while pieces <= MAX_PIECES {
        k.check_cancelled(OP)?;
        let Some(points) = hull_over(k, b, f, pieces, true)? else {
            return Ok(false);
        };
        if points.is_empty()
            || points
                .iter()
                .any(|point| point.w != NOW && !(point.w > 0.0 && point.w.is_finite()))
        {
            return Ok(false);
        }
        let largest = points
            .iter()
            .map(|point| size(point.to_euclid()))
            .fold(size(origin), f64::max);
        let allowance = slack + rounding * largest;
        let inside = |point: &CPoint| {
            let from = point.to_euclid() - origin;
            let across = from - axis * axis.dot(from);
            across.length() + allowance <= radius
        };
        if points.iter().all(inside) {
            return Ok(true);
        }
        pieces *= 2;
    }
    Ok(false)
}

fn point_in_slab(point: CPoint, p: Plane, gap: f64, tolerance: f64) -> bool {
    if point.w != NOW && !(point.w > 0.0 && point.w.is_finite()) {
        return false;
    }
    let q = point.to_euclid();
    let d = -p.normal.dot(q - p.origin);
    // Reciprocal and homogeneous division, subtraction, dot product and the
    // magnitude sum use fewer than 32 rounded operations. Include cancellation
    // against the plane's origin instead of bounding only the final distance.
    let magnitude = p.normal.x.abs() * (q.x.abs() + p.origin.x.abs())
        + p.normal.y.abs() * (q.y.abs() + p.origin.y.abs())
        + p.normal.z.abs() * (q.z.abs() + p.origin.z.abs());
    let rounding = gamma(32) * magnitude;
    d.is_finite()
        && rounding.is_finite()
        && d - rounding >= -tolerance
        && d + rounding <= gap + tolerance
}

/// The protrusion is wholly beyond its shoulder. This distinguishes its short
/// wall from a persistent wall that also bounds a different concave corner.
pub(in crate::offset) fn beyond_shoulder(
    k: &Kernel,
    b: &Brep,
    group: &[FaceId],
    shoulder: Plane,
) -> Result<bool> {
    let halfspace = Plane {
        origin: shoulder.origin,
        normal: -shoulder.normal,
    };
    for &f in group {
        // The upper bound is absent: the same control-hull proof bounds only the
        // signed distance towards the shoulder's outward halfspace.
        if !in_slab(k, b, f, halfspace, f64::INFINITY)? && !boundary_before(k, b, f, halfspace)? {
            return Ok(false);
        }
    }
    Ok(true)
}

struct Candidate {
    faces: Vec<FaceId>,
    persistent: FaceId,
    shoulder: Plane,
}

/// A protrusion standing on a planar shoulder whose cavity is wholly consumed by its own
/// vertical walls together with a biting cavity cylinder (solidcraft#34938).
struct BittenCandidate {
    faces: Vec<FaceId>,
    biting: Vec<FaceId>,
    shoulder: Plane,
}

/// Clip convex 2D polygon `poly` against the closed half-plane `nx * x + ny * y <= rhs`.
/// Returns `None` if any computed coordinate is non-finite.
fn clip_polygon_halfplane(
    poly: &[(f64, f64)],
    nx: f64,
    ny: f64,
    rhs: f64,
) -> Option<Vec<(f64, f64)>> {
    if poly.is_empty() {
        return Some(Vec::new());
    }
    let Some(&last) = poly.last() else {
        return Some(Vec::new());
    };
    let mut prev = last;
    let mut prev_d = nx * prev.0 + ny * prev.1 - rhs;
    if !prev_d.is_finite() {
        return None;
    }
    let mut out = Vec::new();
    for &curr in poly {
        let curr_d = nx * curr.0 + ny * curr.1 - rhs;
        if !curr_d.is_finite() {
            return None;
        }
        let prev_in = prev_d <= 0.0;
        let curr_in = curr_d <= 0.0;
        if prev_in != curr_in {
            let denom = prev_d - curr_d;
            if !denom.is_finite() || denom == 0.0 {
                return None;
            }
            let frac = prev_d / denom;
            let ix = prev.0 + (curr.0 - prev.0) * frac;
            let iy = prev.1 + (curr.1 - prev.1) * frac;
            if !ix.is_finite() || !iy.is_finite() {
                return None;
            }
            out.push((ix, iy));
        }
        if curr_in {
            out.push(curr);
        }
        prev = curr;
        prev_d = curr_d;
    }
    Some(out)
}

/// The convex hull of `points`, counterclockwise from the lowest first coordinate.
fn convex_hull(mut points: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    points.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    points.dedup();
    if points.len() < 3 {
        return points;
    }
    let half = |sorted: &mut dyn Iterator<Item = (f64, f64)>| {
        let mut chain: Vec<(f64, f64)> = Vec::new();
        for p in sorted {
            while let [.., a, b] = chain.as_slice() {
                if (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0) > 0.0 {
                    break;
                }
                chain.pop();
            }
            chain.push(p);
        }
        chain.pop();
        chain
    };
    let mut hull = half(&mut points.iter().copied());
    hull.extend(half(&mut points.iter().rev().copied()));
    hull
}

/// Whether the inset by `t` of the protrusion with the convex `outline` (every column of it lies
/// inside) and the vertical planar `walls` (unit outward normals `(nx, ny)` and offsets `c`) is
/// either empty or wholly covered by one of `cylinders` (`(cu, cv, r)`). The outline closes the
/// side that a hole wider than the protrusion has taken away, where no wall is left.
fn inset_polygon_consumed_by_cylinder(
    walls: &[(f64, f64, f64)],
    cylinders: &[(f64, f64, f64)],
    outline: Vec<(f64, f64)>,
    t: f64,
    tol: f64,
) -> bool {
    if outline.len() < 3 || cylinders.is_empty() || !t.is_finite() || t <= 0.0 {
        return false;
    }
    let mut qt = outline;
    for &(nx, ny, c) in walls {
        let Some(clipped) = clip_polygon_halfplane(&qt, nx, ny, c - t + tol) else {
            return false;
        };
        qt = clipped;
        if qt.is_empty() {
            return true;
        }
    }
    // A disk is convex, so Q_t lies inside the expanded hole disk iff every vertex of Q_t does.
    for &(cu, cv, radius) in cylinders {
        let r_in = radius + t;
        if !r_in.is_finite() || r_in <= tol {
            continue;
        }
        let covered = qt.iter().all(|&(vx, vy)| {
            let d = det::hypot(vx - cu, vy - cv);
            let mag = vx.abs() + vy.abs() + cu.abs() + cv.abs() + r_in;
            let rounding = gamma(64) * mag;
            d.is_finite() && rounding.is_finite() && d + rounding <= r_in + tol
        });
        if covered {
            return true;
        }
    }
    false
}

/// Find all protrusions standing on a planar shoulder that are bitten by one or more cavity
/// cylinders parallel to the shoulder normal and whose entire cavity is consumed at inset `t`.
fn bitten_candidates(
    k: &Kernel,
    b: &mut Brep,
    open: &[FaceId],
    t: f64,
) -> Result<Vec<BittenCandidate>> {
    let faces = bp1::faces(b, None)?;
    let tol = b.tolerance();
    let mut found = Vec::new();
    for &shoulder_face in &faces {
        k.check_cancelled(OP)?;
        if open.contains(&shoulder_face) {
            continue;
        }
        let Some(shoulder) = plane(b, shoulder_face)? else {
            continue;
        };
        let mut visited_for_shoulder = BTreeSet::new();
        for e in face4::edges(b, shoulder_face, None, false, None)? {
            k.check_cancelled(OP)?;
            let adj_faces = edge::faces(b, e, None)?;
            let [f0, f1] = adj_faces.as_slice() else {
                continue;
            };
            let seed = if *f0 == shoulder_face {
                *f1
            } else if *f1 == shoulder_face {
                *f0
            } else {
                continue;
            };
            if seed == shoulder_face || open.contains(&seed) || visited_for_shoulder.contains(&seed)
            {
                continue;
            }
            // Must meet the shoulder at a concave, non-tangent crease.
            let outer = face::outer_faceuse(b, seed)?;
            let mut concave = false;
            for edgeuse in edge::edgeuses(b, e, None, None)? {
                if eu::face(b, edgeuse)? == Some(seed)
                    && eu::faceuse(b, edgeuse)? == outer
                    && !eu2::is_tangent_sector(k, b, edgeuse, 0.0, false, true)?
                    && !eu2::is_convex_radial_sector(k, b, edgeuse, 1, false, 0.0)?
                {
                    concave = true;
                    break;
                }
            }
            if !concave || !beyond_shoulder(k, b, &[seed], shoulder)? {
                continue;
            }

            // Flood-fill the entire connected protrusion wholly beyond `shoulder`.
            let mut group = vec![seed];
            let mut at = 0;
            while let Some(&f) = group.get(at) {
                k.check_cancelled(OP)?;
                for fe in face4::edges(b, f, None, false, None)? {
                    for next in edge::faces(b, fe, None)? {
                        if next != shoulder_face
                            && !open.contains(&next)
                            && !group.contains(&next)
                            && beyond_shoulder(k, b, &[next], shoulder)?
                        {
                            group.push(next);
                        }
                    }
                }
                at += 1;
            }
            visited_for_shoulder.extend(group.iter().copied());

            // Collect all non-shoulder boundary faces adjacent to `group`.
            let mut biting = Vec::new();
            let mut open_neighbour = false;
            for &f in &group {
                for fe in face4::edges(b, f, None, false, None)? {
                    for next in edge::faces(b, fe, None)? {
                        if next == shoulder_face || group.contains(&next) {
                            continue;
                        }
                        if open.contains(&next) {
                            open_neighbour = true;
                            break;
                        }
                        if !biting.contains(&next) {
                            biting.push(next);
                        }
                    }
                    if open_neighbour {
                        break;
                    }
                }
                if open_neighbour {
                    break;
                }
            }
            if open_neighbour || biting.is_empty() {
                continue;
            }

            let (u, v, n) = super::clip::plane_frame(shoulder)?;

            // Every biting boundary face must be a cavity cylinder parallel to `n` extending
            // strictly below the shoulder (so its inset spans the entire height above S_t).
            let mut cylinders = Vec::new();
            let mut all_cavity_cylinders = true;
            for &g in &biting {
                let Some(cyl) = super::eliminated_strip::cylinder_support(k, b, g)? else {
                    all_cavity_cylinders = false;
                    break;
                };
                if cyl.outward >= 0.0 || cyl.axis.cross(n).length() > gamma(64) {
                    all_cavity_cylinders = false;
                    break;
                }
                // Witness from the biting cylinder's own trimmed boundary vertices (not only its
                // surface control hull) that the face extends strictly below the shoulder plane.
                let mut goes_below = false;
                for e in face4::edges(b, g, None, false, None)? {
                    for v in edge::vertices(b, e, None)?.into_iter().flatten() {
                        let r = b.vertex(v)?;
                        let z = n.dot(r.point - shoulder.origin);
                        if z.is_finite() && z <= -(tol + r.tolerance) {
                            goes_below = true;
                            break;
                        }
                    }
                    if goes_below {
                        break;
                    }
                }
                if !goes_below {
                    all_cavity_cylinders = false;
                    break;
                }
                let d0 = cyl.origin - shoulder.origin;
                let (cu, cv) = (d0.dot(u), d0.dot(v));
                if !cu.is_finite() || !cv.is_finite() {
                    all_cavity_cylinders = false;
                    break;
                }
                cylinders.push((cu, cv, cyl.radius));
            }
            if !all_cavity_cylinders {
                continue;
            }

            // Collect positive-weight hull points of every face in `group`.
            let mut group_pts = Vec::new();
            let mut hulls_ok = true;
            for &f in &group {
                let Some(pts) = hull(k, b, f, 1)? else {
                    hulls_ok = false;
                    break;
                };
                if pts.is_empty()
                    || pts
                        .iter()
                        .any(|pt| pt.w != NOW && !(pt.w > 0.0 && pt.w.is_finite()))
                {
                    hulls_ok = false;
                    break;
                }
                group_pts.extend(pts);
            }
            if !hulls_ok || group_pts.is_empty() {
                continue;
            }

            let mut outline = Vec::new();
            let mut coords_ok = true;
            for &pt in &group_pts {
                let q = pt.to_euclid();
                let d0 = q - shoulder.origin;
                let (pu, pv) = (d0.dot(u), d0.dot(v));
                if !pu.is_finite() || !pv.is_finite() {
                    coords_ok = false;
                    break;
                }
                outline.push((pu, pv));
            }
            if !coords_ok {
                continue;
            }

            // Vertical planar faces of `group` whose material half-space encloses the entire
            // control hull of `group` (certifying no overhang outside the prism Q_0).
            let mut walls = Vec::new();
            for &f in &group {
                let Some(p) = plane(b, f)? else {
                    continue;
                };
                if p.normal.dot(n).abs() > gamma(64) {
                    continue;
                }
                if !group_pts
                    .iter()
                    .all(|&pt| point_in_slab(pt, p, f64::INFINITY, tol))
                {
                    continue;
                }
                let (nx_raw, ny_raw) = (p.normal.dot(u), p.normal.dot(v));
                let len = det::hypot(nx_raw, ny_raw);
                if !len.is_finite() || len <= 0.5 {
                    continue;
                }
                let (nx, ny) = (nx_raw / len, ny_raw / len);
                let d0 = p.origin - shoulder.origin;
                let c = nx * d0.dot(u) + ny * d0.dot(v);
                if c.is_finite() {
                    walls.push((nx, ny, c));
                }
            }

            if inset_polygon_consumed_by_cylinder(&walls, &cylinders, convex_hull(outline), t, tol)
            {
                found.push(BittenCandidate {
                    faces: group,
                    biting,
                    shoulder,
                });
            }
        }
    }
    Ok(found)
}

fn candidates(k: &Kernel, b: &mut Brep, open: &[FaceId], t: f64) -> Result<Vec<Candidate>> {
    let faces = bp1::faces(b, None)?;
    let mut found = Vec::new();
    for &seed in &faces {
        k.check_cancelled(OP)?;
        let seed_open = open.contains(&seed);
        let Some(a) = plane(b, seed)? else { continue };
        for &persistent in &faces {
            if seed == persistent {
                continue;
            }
            // Not upstream (SCX catalogue 17, #34025, #34359): an open face can be either
            // wall of the protrusion, the opposing wall or its own short wall (the seed).
            // It does not move, so the other wall's inset alone meets it: only where that
            // inset lands on it, the gap the wall's thickness within the tolerance. There
            // the offset leaves a cavity of no width, and the protrusion is consumed. A gap
            // short of the wall (the inset passes the open plane) or past it is left to the
            // ordinary offset, as before. Two open faces never move, so never meet.
            let opening = seed_open || open.contains(&persistent);
            if seed_open && open.contains(&persistent) {
                continue;
            }
            let Some(p) = plane(b, persistent)? else {
                continue;
            };
            // Sketch intersections can leave an axis direction a few ulps from
            // its opposing direction. The complete seed hull below must also fit
            // the slab, so an angular error cannot hide a varying wall width.
            if (a.normal + p.normal).length() > gamma(64) {
                continue;
            }
            let gap = -p.normal.dot(a.origin - p.origin);
            let magnitude = p.normal.x.abs() * (a.origin.x.abs() + p.origin.x.abs())
                + p.normal.y.abs() * (a.origin.y.abs() + p.origin.y.abs())
                + p.normal.z.abs() * (a.origin.z.abs() + p.origin.z.abs());
            // Independently intersected planes can differ by rounding at the
            // collapse event. Resolve their separation at the B-rep's tolerance.
            let rounding = gamma(32) * (magnitude + 2.0 * t);
            let meets = if opening {
                (gap - t).abs() <= b.tolerance() + rounding
            } else {
                gap > b.tolerance() && gap <= 2.0 * t + b.tolerance() + rounding
            };
            if !meets {
                continue;
            }
            if !in_slab(k, b, seed, p, gap)? {
                continue;
            }
            let mut group = vec![seed];
            let mut at = 0;
            while let Some(&f) = group.get(at) {
                k.check_cancelled(OP)?;
                for e in face4::edges(b, f, None, false, None)? {
                    for next in edge::faces(b, e, None)? {
                        if next != persistent
                            && !open.contains(&next)
                            && !group.contains(&next)
                            && in_slab(k, b, next, p, gap)?
                        {
                            group.push(next);
                        }
                    }
                }
                at += 1;
            }
            let mut concave_root = None;
            let mut analytic_boundary = true;
            let mut touches_persistent = false;
            for &f in &group {
                for e in face4::edges(b, f, None, false, None)? {
                    let neighbors = edge::faces(b, e, None)?;
                    for next in neighbors.into_iter().filter(|next| !group.contains(next)) {
                        touches_persistent |= next == persistent;
                        if !b.face(next)?.surface.as_ref().is_some_and(|s| {
                            matches!(
                                s.kind(),
                                SurfaceKind::Plane(_)
                                    | SurfaceKind::Cone(_)
                                    | SurfaceKind::Sphere(_)
                                    | SurfaceKind::Torus(_)
                            )
                        }) {
                            analytic_boundary = false;
                        }
                        // A line between planes has constant binormals: one evaluation
                        // determines its sector over the whole edge, without sampling.
                        if f == seed && next != persistent && plane(b, next)?.is_some() {
                            let Some(shoulder) = plane(b, next)? else {
                                continue;
                            };
                            let outer = face::outer_faceuse(b, f)?;
                            for edgeuse in edge::edgeuses(b, e, None, None)? {
                                if eu::face(b, edgeuse)? == Some(f)
                                    && eu::faceuse(b, edgeuse)? == outer
                                    && !eu2::is_tangent_sector(k, b, edgeuse, 0.0, false, true)?
                                    && !eu2::is_convex_radial_sector(k, b, edgeuse, 1, false, 0.0)?
                                    && beyond_shoulder(k, b, &group, shoulder)?
                                {
                                    concave_root = Some(shoulder);
                                }
                            }
                        }
                    }
                }
            }
            if let Some(shoulder) = concave_root {
                // A pillar, closed by side walls of its own, is not a rib that runs into
                // persistent walls: its collapse is a wall meeting across it, which
                // the offset reports by name instead.
                let mut pillar = false;
                for &f in group.iter().filter(|&&f| f != seed) {
                    if let Some(q) = plane(b, f)? {
                        pillar |= q.normal.dot(a.normal).abs() <= gamma(64)
                            && q.normal.dot(shoulder.normal).abs() <= gamma(64);
                    }
                }
                if analytic_boundary
                    && !pillar
                    && touches_persistent
                    && face::loops(b, persistent, false, None)?.len() == 1
                {
                    found.push(Candidate {
                        faces: group,
                        persistent,
                        shoulder,
                    });
                }
            }
        }
    }
    Ok(found)
}

fn boundary_stays_on(
    k: &Kernel,
    original: &mut Brep,
    old: FaceId,
    made: &Brep,
    new: FaceId,
) -> Result<bool> {
    let inside = |class| {
        matches!(
            class,
            PointClassType::Face | PointClassType::Edge | PointClassType::Vertex
        )
    };
    for e in face4::edges(made, new, None, false, None)? {
        let edge = made.edge(e)?;
        let Some(curve) = edge.curve.as_ref() else {
            return Ok(false);
        };
        let tolerance = original.tolerance();
        let runs = face::classify_free_curve_on_face(
            k,
            original,
            old,
            curve,
            edge.interval,
            tolerance,
            false,
        )?;
        let mut covered = edge.interval.min();
        for run in runs {
            if run.interval.min() > covered
                || !inside(run.start.0)
                || !inside(run.mid)
                || !inside(run.end.0)
            {
                return Ok(false);
            }
            covered = covered.max(run.interval.max());
        }
        if covered < edge.interval.max() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The vertices of `source` (the cut of `old`) that are a vertex of a `consumed` face of `old`:
/// within the two vertices' tolerances of one, which the cut left where the protrusion met a
/// surviving face's loop.
///
/// # Errors
///
/// Those of the topology walks.
fn freed_vertices(
    old: &Brep,
    consumed: &BTreeSet<FaceId>,
    source: &Brep,
) -> Result<Vec<crate::topology::VertexId>> {
    let mut corners: Vec<(Point3, f64)> = Vec::new();
    for &f in consumed {
        for e in face4::edges(old, f, None, false, None)? {
            for v in edge::vertices(old, e, None)?.into_iter().flatten() {
                let r = old.vertex(v)?;
                corners.push((r.point, r.tolerance));
            }
        }
    }
    let mut freed = Vec::new();
    for v in bp1::vertices(source, None)? {
        let r = source.vertex(v)?;
        if corners
            .iter()
            .any(|&(p, t)| p.distance(r.point) <= t + r.tolerance)
        {
            freed.push(v);
        }
    }
    Ok(freed)
}

/// Not upstream (solidcore#3762): the two shoulder planes a planar wall `f` (on `a`) of a
/// neck runs between: the planes of the faces it meets at concave edges, each square to
/// `a`, two of them facing each other across the neck (their outward normals opposite, the
/// distance between them positive). Every other edge of `f` is convex. `None` otherwise.
fn shoulders(k: &Kernel, b: &mut Brep, f: FaceId, a: Plane) -> Result<Option<[Plane; 2]>> {
    let outer = face::outer_faceuse(b, f)?;
    let mut found: Vec<Plane> = Vec::new();
    for e in face4::edges(b, f, None, false, None)? {
        let others: Vec<FaceId> = edge::faces(b, e, None)?
            .into_iter()
            .filter(|&g| g != f)
            .collect();
        let [g] = others.as_slice() else {
            return Ok(None);
        };
        let mut concave = None;
        for edgeuse in edge::edgeuses(b, e, None, None)? {
            if eu::face(b, edgeuse)? == Some(f) && eu::faceuse(b, edgeuse)? == outer {
                if eu2::is_tangent_sector(k, b, edgeuse, 0.0, false, true)? {
                    return Ok(None);
                }
                concave = Some(!eu2::is_convex_radial_sector(k, b, edgeuse, 1, false, 0.0)?);
            }
        }
        match concave {
            Some(true) => {
                let Some(q) = plane(b, *g)? else {
                    return Ok(None);
                };
                if q.normal.dot(a.normal).abs() > gamma(64) {
                    return Ok(None);
                }
                if !found.iter().any(|&h| same_plane(h, q)) {
                    found.push(q);
                }
            }
            Some(false) => {}
            None => return Ok(None),
        }
    }
    let [s1, s2] = found.as_slice() else {
        return Ok(None);
    };
    if (s1.normal + s2.normal).length() > gamma(64)
        || s1.normal.dot(s2.origin - s1.origin) <= b.tolerance()
    {
        return Ok(None);
    }
    Ok(Some([*s1, *s2]))
}

/// Not upstream (solidcore#3762): a neck narrower than twice the wall `t`, cut out of the
/// inset's source. Two planar walls facing away from each other, `gap` < 2 `t` apart, each
/// running between the same two shoulder planes ([`shoulders`]: a dumbbell's neck between
/// its two heads) hold no inset: every point between them is within `t` of one. And at each
/// end the walls' insets end on the shoulder plane's own inset, as a face on that plane
/// continued across the neck's mouth would give. So the sharp inset of the body is the
/// sharp inset of the body without the neck: the source cut by the box between the two
/// walls and the two shoulder planes, run past the body along the third direction.
///
/// The cut is kept only where it took exactly that prism: the volume removed is the
/// distance between the shoulders times `gap` times the walls' extent along the third
/// direction (their vertices', every edge of both a line), to 1e-9 of it, so no other
/// material lay in the box. `None` otherwise, and the source is left as it is.
pub(super) fn bridge_cut(
    k: &mut Kernel,
    source: &Brep,
    open: &[FaceId],
    t: f64,
) -> Result<Option<Brep>> {
    let tolerance = source.tolerance();
    // (the sector tests take the B-rep mutably, for its UV trims: a copy of its own)
    let mut work = source.clone_standing_for_self_keeping_definitions()?;
    let faces = bp1::faces(&work, None)?;
    for &seed in &faces {
        k.check_cancelled(OP)?;
        if open.contains(&seed) {
            continue;
        }
        let Some(a) = plane(&work, seed)? else {
            continue;
        };
        for &other in &faces {
            if other == seed || open.contains(&other) {
                continue;
            }
            let Some(p) = plane(&work, other)? else {
                continue;
            };
            if (a.normal + p.normal).length() > gamma(64) {
                continue;
            }
            // (the walls face away from each other, the material between them)
            let gap = -p.normal.dot(a.origin - p.origin);
            if !(gap > tolerance && gap < 2.0 * t - tolerance) {
                continue;
            }
            let (Some(sa), Some(sp)) = (
                shoulders(k, &mut work, seed, a)?,
                shoulders(k, &mut work, other, p)?,
            ) else {
                continue;
            };
            let same = (same_plane(sa[0], sp[0]) && same_plane(sa[1], sp[1]))
                || (same_plane(sa[0], sp[1]) && same_plane(sa[1], sp[0]));
            if !same {
                continue;
            }
            if let Some(cut) = cut_neck(k, &work, [seed, other], a, gap, sa)? {
                return Ok(Some(cut));
            }
        }
    }
    Ok(None)
}

/// [`bridge_cut`]'s cut of the neck between the walls `walls` (the first on `a`), `gap`
/// apart, and the shoulder planes `shoulders`, certified by the volume it removes.
fn cut_neck(
    k: &mut Kernel,
    source: &Brep,
    walls: [FaceId; 2],
    a: Plane,
    gap: f64,
    shoulders: [Plane; 2],
) -> Result<Option<Brep>> {
    let u = shoulders[0].normal;
    let length = u.dot(shoulders[1].origin - shoulders[0].origin);
    let y = -a.normal;
    let w = u.cross(y);
    // the walls' extent along `w`, from their vertices: every edge a line
    let (mut w0, mut w1) = (f64::INFINITY, f64::NEG_INFINITY);
    for f in walls {
        for e in face4::edges(source, f, None, false, None)? {
            if !matches!(
                source
                    .edge(e)?
                    .curve
                    .as_ref()
                    .map(crate::curve::curve::Curve::kind),
                Some(CurveKind::Line(_))
            ) {
                return Ok(None);
            }
            for v in [edge::start_vertex(source, e)?, edge::end_vertex(source, e)?]
                .into_iter()
                .flatten()
            {
                let q = w.dot(source.vertex(v)?.point);
                w0 = w0.min(q);
                w1 = w1.max(q);
            }
        }
    }
    // the body's extent along `w`, from its faces' boxes, to run the cutter past it
    let (mut b0, mut b1) = (f64::INFINITY, f64::NEG_INFINITY);
    for f in bp1::faces(source, None)? {
        let bx = crate::query::api_queries::face_bounding_box(k, source, f, true)?;
        let (lo, hi) = (bx.min(), bx.max());
        for x in [lo.x, hi.x] {
            for yy in [lo.y, hi.y] {
                for z in [lo.z, hi.z] {
                    let q = w.dot(Point3::new(x, yy, z));
                    b0 = b0.min(q);
                    b1 = b1.max(q);
                }
            }
        }
    }
    let height = w1 - w0;
    let reach = (b1 - b0).max(1.0);
    if ![length, height, reach, b0, b1]
        .iter()
        .all(|x| x.is_finite())
        || length <= 0.0
        || height <= 0.0
    {
        return Ok(None);
    }
    // the box's corner: on the first shoulder plane and on the first wall, below the body
    let on_wall = a.origin + u * u.dot(shoulders[0].origin - a.origin);
    let corner = on_wall + w * (b0 - reach - w.dot(on_wall));
    let mut cutter = crate::primitive::api_primitives::create_box(
        k,
        Point3::new(0.0, 0.0, 0.0),
        length,
        gap,
        b1 - b0 + 2.0 * reach,
    )?;
    let placement = crate::geom::axis2_placement::Axis2Placement::from_stored(corner, u, y);
    crate::topology::brep::p5::transform(k, &mut cutter, &placement, None, false)?;
    let mut before = source.clone_standing_for_self_keeping_definitions()?;
    let private = source.clone_standing_for_self_keeping_definitions()?;
    let Ok(mut cut) = super::cancel::privately(k, |k| {
        crate::boolean::api_brep::boolean_difference(k, private, cutter)
    }) else {
        return Ok(None);
    };
    let accuracy = 1e-10;
    let (Ok(v0), Ok(v1)) = (
        crate::mass::integrator::properties::brep_volume_default(k, &mut before, accuracy),
        crate::mass::integrator::properties::brep_volume_default(k, &mut cut, accuracy),
    ) else {
        return Ok(None);
    };
    let prism = length * gap * height;
    if ((v0 - v1) - prism).abs() > 1e-9 * prism.max(v0.abs()) {
        return Ok(None);
    }
    cut.refresh_cached_topology();
    Ok(Some(cut))
}

/// The area of the faces `faces` of `b` together.
pub(in crate::offset) fn openings_area(k: &Kernel, b: &mut Brep, faces: &[FaceId]) -> Result<f64> {
    let mut sum = 0.0;
    for &f in faces {
        sum += crate::mass::integrator::properties::face_area(k, b, f, 1e-10)?;
    }
    Ok(sum)
}

/// An area within `b`'s tolerance of nothing: the tolerance squared, at least.
fn tolerance_area(b: &Brep) -> f64 {
    let t = b.tolerance();
    t * t
}

/// The faces of `b` on each of `planes` (several where a cut split one), or `None` where a
/// plane holds none.
pub(in crate::offset) fn faces_on_planes(
    b: &Brep,
    planes: &[Plane],
) -> Result<Option<Vec<FaceId>>> {
    let mut out = Vec::new();
    for &p in planes {
        let mut any = false;
        for f in bp1::faces(b, None)? {
            if plane(b, f)?.is_some_and(|q| same_plane(p, q)) {
                out.push(f);
                any = true;
            }
        }
        if !any {
            return Ok(None);
        }
    }
    Ok(Some(out))
}

/// Simplify the inner source, retaining the original shell operand and remapping
/// selected planar openings by their unique supporting plane.
pub(super) fn regularize(
    k: &mut Kernel,
    original: &Brep,
    open: &[FaceId],
    t: f64,
) -> Result<Option<(Brep, Vec<FaceId>)>> {
    regularize_with(k, original, open, t, false)
}

/// [`regularize`], or (`necks`) only the necks the wall fills cut out ([`bridge_cut`]): the
/// retry of a shell the plain source refused.
pub(super) fn regularize_with(
    k: &mut Kernel,
    original: &Brep,
    open: &[FaceId],
    t: f64,
    necks: bool,
) -> Result<Option<(Brep, Vec<FaceId>)>> {
    // one plane for each of `openings`, in its order
    let mut opening_planes = Vec::new();
    for &f in open {
        let Some(p) = plane(original, f)? else {
            return Ok(None);
        };
        if match_plane(original, p)? != Some(f) {
            return Ok(None);
        }
        opening_planes.push(p);
    }
    let mut source = original.clone_standing_for_self()?;
    let mut openings = open.to_vec();
    let mut changed = false;
    let bound = source.face_list().len();
    // (solidcore#3762) a neck the wall fills, cut out: its heads' insets are the body's.
    // The openings are found again by their planes, a cut one in several faces.
    if necks {
        for _ in 0..bound {
            let Some(cut) = bridge_cut(k, &source, &openings, t)? else {
                break;
            };
            let Some(found) = faces_on_planes(&cut, &opening_planes)? else {
                return Ok(None);
            };
            // An opening on a shoulder plane would take in the neck's mouth there, which the
            // cut leaves on that plane: the openings may only lose area (a cut across them),
            // never gain it, else the neck is left to the plain offset.
            let mut cut = cut;
            if openings_area(k, &mut cut, &found)?
                > openings_area(k, &mut source, &openings)? * (1.0 + 1e-9) + tolerance_area(&source)
            {
                return Ok(None);
            }
            source = cut;
            openings = found;
            changed = true;
        }
        return Ok(changed.then_some((source, openings)));
    }
    for _ in 0..bound {
        let found = candidates(k, &mut source, &openings, t)?;
        if found.is_empty() {
            let bittens = bitten_candidates(k, &mut source, &openings, t)?;
            let mut clipped_one = None;
            for bitten in bittens {
                let consumed: BTreeSet<FaceId> = bitten.faces.into_iter().collect();
                let biting: BTreeSet<FaceId> = bitten.biting.into_iter().collect();
                if let Some(clipped) =
                    super::clip::clip_protrusion(k, &source, &consumed, &biting, bitten.shoulder)?
                {
                    clipped_one = Some((consumed, clipped));
                    break;
                }
            }
            let Some((consumed, clipped)) = clipped_one else {
                break;
            };
            let old = source.clone_standing_for_self()?;
            let before = source.face_list().len();
            source = clipped;
            source.refresh_cached_topology();
            if source.face_list().len() >= before || !is_manifold_solid(&source)? {
                return Ok(None);
            }
            let freed = freed_vertices(&old, &consumed, &source)?;
            crate::topology::brep::p5::remove_topological_joins(k, &mut source, &[], &freed)?;
            source.refresh_cached_topology();
            openings.clear();
            for &p in &opening_planes {
                let Some(f) = match_plane(&source, p)? else {
                    return Ok(None);
                };
                openings.push(f);
            }
            changed = true;
            continue;
        }
        let mut old = source.clone_standing_for_self()?;
        let shoulder = found.first().map(|candidate| candidate.shoulder);
        let mut consumed = BTreeSet::new();
        let mut persistent = BTreeSet::new();
        for candidate in found {
            consumed.extend(candidate.faces);
            persistent.insert(candidate.persistent);
        }
        // A curved surviving rib can share only part of the short wall. Whole-face
        // removal would consume that surviving portion too. Leave such a group to
        // offset-space regularization of its coincident planar patches.
        let mut planar_boundary = true;
        for &f in &consumed {
            for e in face4::edges(&source, f, None, false, None)? {
                for next in edge::faces(&source, e, None)? {
                    // an opening that is the opposing wall itself is cut at the shoulder
                    // with the protrusion and found again by its plane (SCX catalogue 17)
                    let other_opening = openings.contains(&next) && !persistent.contains(&next);
                    if !consumed.contains(&next)
                        && (other_opening || plane(&source, next)?.is_none())
                    {
                        planar_boundary = false;
                    }
                }
            }
        }
        if !planar_boundary {
            break;
        }
        let before = source.face_list().len();
        let clipped = match shoulder {
            Some(shoulder) => super::clip::clip(k, &source, &consumed, shoulder)?,
            None => None,
        };
        let Some(clipped) = clipped else {
            // This certificate does not cover every possible topology change.
            // Leave the source untouched and retain offset-space regularization.
            break;
        };
        source = clipped;
        source.refresh_cached_topology();
        if source.face_list().len() >= before {
            // The cut removed nothing: the certificate does not hold. The ordinary
            // offset of the original solid still builds what it always built.
            return Ok(None);
        }
        // A vertex the consumed faces shared with a surviving face's loop (a protrusion
        // whose corner touches its support's edge) is left by the cut splitting one edge
        // between the same two faces. The source is the body without the protrusion, which
        // has no vertex there: it is joined out, as no tolerance grows
        // (`remove_topological_joins`; one that would grow keeps it).
        let freed = freed_vertices(&old, &consumed, &source)?;
        crate::topology::brep::p5::remove_topological_joins(k, &mut source, &[], &freed)?;
        source.refresh_cached_topology();
        for f in persistent {
            // A support wall can itself belong to another proven consumed rib.
            // Only walls retained by the union need a containment certificate.
            if consumed.contains(&f) {
                continue;
            }
            // A wall whose containment is not proved declines the whole
            // reconstruction, so the ordinary offset of the original builds.
            let Some(p) = plane(&old, f)? else {
                return Ok(None);
            };
            let Some(new) = match_plane(&source, p)? else {
                return Ok(None);
            };
            if !boundary_stays_on(k, &mut old, f, &source, new)? {
                return Ok(None);
            }
        }
        // An opening that was the protrusion's own short wall went with it (SCX catalogue
        // 17, #34359): its plane holds no face of the source now, and the cavity has no
        // opening there.
        let mut kept = Vec::new();
        for (&p, f) in opening_planes.iter().zip(&openings) {
            if !consumed.contains(f) {
                kept.push(p);
            }
        }
        opening_planes = kept;
        openings.clear();
        for &p in &opening_planes {
            let Some(f) = match_plane(&source, p)? else {
                return Ok(None);
            };
            openings.push(f);
        }
        changed = true;
    }
    Ok(changed.then_some((source, openings)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boolean::api_brep::boolean_union;
    use crate::primitive::api_primitives::{create_box, create_cylinder};

    /// solidcraft#21873: a face is proved inside a cylinder on its control hulls. A 2 x 2 x 6
    /// block about the z axis has its upright edges `sqrt 2` from the axis, so each of its
    /// faces is within 1.42 of the axis and none within 1.41. The side of a cylinder of radius
    /// 1 about the axis has control points `sqrt 2` out until its turns are cut shorter than a
    /// quarter, so it is within 1.09 only by the cuts (`sec 22.5` is 1.0824). It reaches the
    /// radius 1, so it is not within it. No face is within a radius that is not a number.
    #[test]
    fn a_face_is_within_a_cylinder_by_its_hulls() {
        let mut k = Kernel::default();
        let origin = Point3::new(0.0, 0.0, 0.0);
        let axis = Vec3::new(0.0, 0.0, 1.0);
        let block = create_box(&mut k, Point3::new(-1.0, -1.0, 0.0), 2.0, 2.0, 6.0).unwrap();
        for f in bp1::faces(&block, None).unwrap() {
            assert!(within_cylinder(&k, &block, f, origin, axis, 1.42).unwrap());
            assert!(!within_cylinder(&k, &block, f, origin, axis, 1.41).unwrap());
            assert!(!within_cylinder(&k, &block, f, origin, axis, f64::NAN).unwrap());
        }
        let rod = create_cylinder(&mut k, origin, 1.0, 6.0).unwrap();
        let sides: Vec<FaceId> = bp1::faces(&rod, None)
            .unwrap()
            .into_iter()
            .filter(|&f| plane(&rod, f).unwrap().is_none())
            .collect();
        assert!(!sides.is_empty());
        for f in sides {
            assert!(within_cylinder(&k, &rod, f, origin, axis, 1.09).unwrap());
            assert!(!within_cylinder(&k, &rod, f, origin, axis, 1.0).unwrap());
            // off the axis by 0.5, the side reaches 1.5 from it
            let off = Point3::new(0.5, 0.0, 0.0);
            assert!(!within_cylinder(&k, &rod, f, off, axis, 1.45).unwrap());
            assert!(within_cylinder(&k, &rod, f, off, axis, 1.65).unwrap());
        }
    }

    /// solidcraft#21873 (review): a face whose rectangle starts a hair before a knot of its net
    /// is not taken as inside a cylinder its start lies outside of. The net is of degree 1 both
    /// ways, its u knots 0, 0.5, 1, its rows at x = 100 000 002, 2 and 1 in the plane y = 0,
    /// from z = 0 to z = 1: from u = 0.5 on it lies between x = 1 and x = 2, and before 0.5 it
    /// runs off at 200 000 000 a unit of u. A block's face is given this net over u from
    /// `0.5 - 5e-9`, where x is 3. Cutting that rectangle out of the net moves a bound onto a
    /// knot within `1e-8` of it (`copy_sub_patch`), here onto 0.5, which leaves the strip from
    /// x = 2 to x = 3 out of the patch. The face is not within 2.5 of the z axis. It is within
    /// 12: a rectangle asked for `4e-8` further out, where x is 11, holds it. Starting on the
    /// knot the face is within 2.5.
    #[test]
    fn a_face_that_starts_a_hair_before_a_knot_is_held_whole() {
        use crate::nurbs::b_spline_curve::KnotType;
        use crate::nurbs::b_spline_surface::{
            BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData,
        };
        use crate::surface::surface::Surface;
        let mut k = Kernel::default();
        let origin = Point3::new(0.0, 0.0, 0.0);
        let axis = Vec3::new(0.0, 0.0, 1.0);
        let points: Vec<Point3> = [100_000_002.0, 2.0, 1.0]
            .into_iter()
            .flat_map(|x| [Point3::new(x, 0.0, 0.0), Point3::new(x, 0.0, 1.0)])
            .collect();
        let net = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 1,
            v_degree: 1,
            control_points: &points,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[2, 1, 2],
            v_multiplicities: &[2, 2],
            u_knots: &[0.0, 0.5, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            uv_domain: None,
        })
        .unwrap();
        let mut block = create_box(&mut k, Point3::new(1.0, 0.0, 0.0), 1.0, 1.0, 1.0).unwrap();
        let f = bp1::faces(&block, None).unwrap()[0];
        block.face_mut(f).unwrap().surface = Some(Surface::from(net));
        let from = |block: &mut Brep, u: f64| {
            face::set_uv_domain(block, f, &Extent2d::from_bounds(u, 0.0, 1.0, 1.0)).unwrap();
        };
        from(&mut block, 0.5 - 5e-9);
        assert!(!within_cylinder(&k, &block, f, origin, axis, 2.5).unwrap());
        assert!(within_cylinder(&k, &block, f, origin, axis, 12.0).unwrap());
        from(&mut block, 0.5);
        assert!(within_cylinder(&k, &block, f, origin, axis, 2.5).unwrap());
    }

    /// solidcraft#21873 (review): the bounds a cut is asked for. They are the rectangle's own
    /// where no knot lies within reach on their inner side: far from every knot, on a knot,
    /// or with a knot a hair outside, onto which the cut only moves the bound outward. With a
    /// knot a hair inside, the bound is asked for two reaches further out. At the net's end
    /// it cannot be, so a knot a hair inside that end leaves no bounds. Nor do bounds that
    /// are not numbers or out of order.
    #[test]
    fn the_bounds_asked_of_a_cut_hold_the_whole_rectangle() {
        let knots = [0.0, 0.5, 1.0];
        let hair = 5e-9;
        let out = 2.0 * SNAP_REACH;
        let cut = |lo: f64, hi: f64| cut_holding(lo, hi, 0.0, 1.0, &knots);
        assert_eq!(cut(0.25, 0.75), Some((0.25, 0.75)));
        assert_eq!(cut(0.5, 1.0), Some((0.5, 1.0)));
        assert_eq!(cut(0.5 + hair, 1.0), Some((0.5 + hair, 1.0)));
        assert_eq!(cut(0.0, 0.5 - hair), Some((0.0, 0.5 - hair)));
        assert_eq!(cut(0.5 - hair, 1.0), Some((0.5 - hair - out, 1.0)));
        assert_eq!(cut(0.0, 0.5 + hair), Some((0.0, 0.5 + hair + out)));
        assert_eq!(cut_holding(0.0, 1.0, 0.0, 1.0, &[0.0, hair, 1.0]), None);
        assert_eq!(
            cut_holding(0.0, 1.0, 0.0, 1.0, &[0.0, 1.0 - hair, 1.0]),
            None
        );
        assert_eq!(cut(f64::NAN, 1.0), None);
        assert_eq!(cut(0.75, 0.25), None);
    }

    /// SolidCraft #34938: 3×3 pad `[8.5, 11.5]²` bitten by a Ø2.5 (`r = 1.25`) hole at `(10, y)`.
    /// At `y = 8.0`, the pad's inset cavity `[8.5 + t, 11.5 - t]²` still has two tiny back-corner
    /// pockets at `t = 1.13`, and is completely swallowed by the expanded hole at `t >= 1.138738`.
    /// At `y = 7.5, t = 1.2`, the pad cavity survives behind the expanded hole.
    #[test]
    fn inset_polygon_consumed_by_cylinder_separates_surviving_and_consumed_pad_cavities() {
        let walls = [
            (-1.0, 0.0, -8.5), // x >= 8.5
            (1.0, 0.0, 11.5),  // x <= 11.5
            (0.0, -1.0, -8.5), // y >= 8.5
            (0.0, 1.0, 11.5),  // y <= 11.5
        ];
        let outline = vec![(8.5, 8.5), (11.5, 8.5), (11.5, 11.5), (8.5, 11.5)];
        let tol = 1e-6;

        // y = 8.0: surviving at 1.0 and 1.13 (tiny corner pockets), consumed at 1.14 and 1.2.
        assert!(!inset_polygon_consumed_by_cylinder(
            &walls,
            &[(10.0, 8.0, 1.25)],
            outline.clone(),
            1.0,
            tol
        ));
        assert!(!inset_polygon_consumed_by_cylinder(
            &walls,
            &[(10.0, 8.0, 1.25)],
            outline.clone(),
            1.13,
            tol
        ));
        assert!(inset_polygon_consumed_by_cylinder(
            &walls,
            &[(10.0, 8.0, 1.25)],
            outline.clone(),
            1.14,
            tol
        ));
        assert!(inset_polygon_consumed_by_cylinder(
            &walls,
            &[(10.0, 8.0, 1.25)],
            outline.clone(),
            1.2,
            tol
        ));

        // y = 7.5: surviving at 1.2 (dist from (10, 7.5) to (9.7, 10.3) = 2.816 > 2.45).
        assert!(!inset_polygon_consumed_by_cylinder(
            &walls,
            &[(10.0, 7.5, 1.25)],
            outline.clone(),
            1.2,
            tol
        ));

        // Without the back wall the inset reaches the outline's far side, y = 11.5, past the hole.
        assert!(!inset_polygon_consumed_by_cylinder(
            &walls[..3],
            &[(10.0, 8.0, 1.25)],
            outline.clone(),
            1.2,
            tol
        ));

        // A hole wider than the pad has taken the front wall and both its corners: the three walls
        // left do not close, the outline does. At 1.814 the side walls' insets have passed each
        // other; at 1.45 the hole's covers the back corners, 4.089 from its axis; at 1 it does not.
        let walls = [(-1.0, 0.0, -10.5), (1.0, 0.0, 13.5), (0.0, 1.0, 16.71)];
        let at_side = 11.171 + (2.87_f64 * 2.87 - 1.5 * 1.5).sqrt();
        let outline = convex_hull(vec![
            (13.5, 16.71),
            (10.5, at_side),
            (12.0, 16.71),
            (13.5, at_side),
            (10.5, 16.71),
        ]);
        assert_eq!(outline.len(), 4, "{outline:?}");
        let hole = [(12.0, 11.171, 2.87)];
        for (t, gone) in [(1.814, true), (1.45, true), (1.0, false)] {
            assert_eq!(
                inset_polygon_consumed_by_cylinder(&walls, &hole, outline.clone(), t, tol),
                gone,
                "{t}"
            );
        }
    }

    /// Two 10 x 10 x 6 blocks, 4 apart along x, joined by a bar 4 long and 2 x 2 across
    /// (y 4 to 6, z 2 to 4): a neck narrower than two walls of 1.5 both ways.
    fn heads_and_bar(k: &mut Kernel) -> Brep {
        let a = create_box(k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 6.0).unwrap();
        let b = create_box(k, Point3::new(14.0, 0.0, 0.0), 10.0, 10.0, 6.0).unwrap();
        let bar = create_box(k, Point3::new(10.0, 4.0, 2.0), 4.0, 2.0, 2.0).unwrap();
        let ab = boolean_union(k, a, bar).unwrap();
        boolean_union(k, ab, b).unwrap()
    }

    /// The face of `b` on the plane through `origin` with outward normal `normal`.
    fn face_on(b: &Brep, origin: Point3, normal: Vec3) -> FaceId {
        let p = Plane { origin, normal };
        let found: Vec<FaceId> = bp1::faces(b, None)
            .unwrap()
            .into_iter()
            .filter(|&f| plane(b, f).unwrap().is_some_and(|q| same_plane(p, q)))
            .collect();
        assert_eq!(found.len(), 1, "one face on that plane");
        found[0]
    }

    /// solidcore#3762 (review): the neck is cut out for the cavity only where the openings,
    /// found again on their planes, gain no area. With no opening, the bar is cut out, leaving
    /// the two blocks apart. Opened at the first block's face the bar stands
    /// on (x = 10, a shoulder plane of the neck), the cut would leave the bar's mouth on that
    /// plane and open it too: the neck is left to the plain offset.
    #[test]
    fn a_neck_is_cut_out_only_where_its_openings_gain_no_area() {
        let mut k = Kernel::default();
        let body = heads_and_bar(&mut k);
        let cut = regularize_with(&mut k, &body, &[], 1.5, true).unwrap();
        let (source, open) = cut.expect("the bar is cut out of a closed shell's source");
        assert!(open.is_empty());
        assert_eq!(source.face_list().len(), 12, "two blocks apart");
        let shoulder = face_on(&body, Point3::new(10.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0));
        let cut = regularize_with(&mut k, &body, &[shoulder], 1.5, true).unwrap();
        assert!(
            cut.is_none(),
            "an opening on the neck's shoulder plane keeps the neck"
        );
    }
}
