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
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::math::{gamma, CPoint, NOW};
use crate::nurbs::nurbs_crv::crv_split;
use crate::surface::surface::SurfaceKind;
use crate::topology::brep::p1 as bp1;
use crate::topology::brep::p2::is_manifold_solid;
use crate::topology::brep::p3::with_nurb;
use crate::topology::edge;
use crate::topology::edgeuse::{p1 as eu, p2 as eu2};
use crate::topology::face::{p2 as face, p4 as face4};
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

fn match_plane(b: &Brep, p: Plane) -> Result<Option<FaceId>> {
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
    let mut points = Vec::new();
    let part = |lo: f64, hi: f64, i: u32| lo + (hi - lo) * f64::from(i) / f64::from(pieces);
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

/// Whether the 2D convex inset polygon of `walls` (unit outward normals `(nx, ny)` and
/// offsets `c`, bounding `group` inside `[u_lo, u_hi] x [v_lo, v_hi]`) is bounded at `d = 0`
/// and at inset `t` is either empty or wholly covered by one of `cylinders` (`(cu, cv, r)`).
fn inset_polygon_consumed_by_cylinder(
    walls: &[(f64, f64, f64)],
    cylinders: &[(f64, f64, f64)],
    bounds: ((f64, f64), (f64, f64)),
    t: f64,
    tol: f64,
) -> bool {
    if walls.len() < 3 || cylinders.is_empty() || !t.is_finite() || t <= 0.0 {
        return false;
    }
    let ((u_lo, u_hi), (v_lo, v_hi)) = bounds;
    let span = (u_hi - u_lo).max(v_hi - v_lo).max(1.0);
    let pad = span;
    let mut q0 = vec![
        (u_lo - pad, v_lo - pad),
        (u_hi + pad, v_lo - pad),
        (u_hi + pad, v_hi + pad),
        (u_lo - pad, v_hi + pad),
    ];
    for &(nx, ny, c) in walls {
        let Some(clipped) = clip_polygon_halfplane(&q0, nx, ny, c + tol) else {
            return false;
        };
        q0 = clipped;
        if q0.len() < 3 {
            return false;
        }
    }
    // Every vertex of Q_0 must lie strictly inside the outer padding box, proving Q_0 is bounded.
    let half_pad = 0.5 * pad;
    if !q0.iter().all(|&(x, y)| {
        x > u_lo - half_pad && x < u_hi + half_pad && y > v_lo - half_pad && y < v_hi + half_pad
    }) {
        return false;
    }
    let mut qt = q0;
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

            let (mut u_lo, mut u_hi) = (f64::INFINITY, f64::NEG_INFINITY);
            let (mut v_lo, mut v_hi) = (f64::INFINITY, f64::NEG_INFINITY);
            let mut coords_ok = true;
            for &pt in &group_pts {
                let q = pt.to_euclid();
                let d0 = q - shoulder.origin;
                let (pu, pv) = (d0.dot(u), d0.dot(v));
                if !pu.is_finite() || !pv.is_finite() {
                    coords_ok = false;
                    break;
                }
                u_lo = u_lo.min(pu);
                u_hi = u_hi.max(pu);
                v_lo = v_lo.min(pv);
                v_hi = v_hi.max(pv);
            }
            if !(coords_ok && u_lo < u_hi && v_lo < v_hi) {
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

            if inset_polygon_consumed_by_cylinder(
                &walls,
                &cylinders,
                ((u_lo, u_hi), (v_lo, v_hi)),
                t,
                tol,
            ) {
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
        if open.contains(&seed) {
            continue;
        }
        let Some(a) = plane(b, seed)? else { continue };
        for &persistent in &faces {
            if seed == persistent {
                continue;
            }
            // Not upstream (SCX catalogue 17, #34025): an open face can be the opposing wall.
            // It does not move, so the seed's inset alone meets it: only where that inset
            // lands on it, the gap the wall's thickness within the tolerance. There the
            // offset leaves a cavity of no width, and the protrusion is consumed. A gap
            // short of the wall (the inset passes the open plane) or past it is left to the
            // ordinary offset, as before.
            let opening = open.contains(&persistent);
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

/// Simplify the inner source, retaining the original shell operand and remapping
/// selected planar openings by their unique supporting plane.
pub(super) fn regularize(
    k: &mut Kernel,
    original: &Brep,
    open: &[FaceId],
    t: f64,
) -> Result<Option<(Brep, Vec<FaceId>)>> {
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
    use super::inset_polygon_consumed_by_cylinder;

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
        let bounds = ((8.5, 11.5), (8.5, 11.5));
        let tol = 1e-6;

        // y = 8.0: surviving at 1.0 and 1.13 (tiny corner pockets), consumed at 1.14 and 1.2.
        assert!(!inset_polygon_consumed_by_cylinder(
            &walls,
            &[(10.0, 8.0, 1.25)],
            bounds,
            1.0,
            tol
        ));
        assert!(!inset_polygon_consumed_by_cylinder(
            &walls,
            &[(10.0, 8.0, 1.25)],
            bounds,
            1.13,
            tol
        ));
        assert!(inset_polygon_consumed_by_cylinder(
            &walls,
            &[(10.0, 8.0, 1.25)],
            bounds,
            1.14,
            tol
        ));
        assert!(inset_polygon_consumed_by_cylinder(
            &walls,
            &[(10.0, 8.0, 1.25)],
            bounds,
            1.2,
            tol
        ));

        // y = 7.5: surviving at 1.2 (dist from (10, 7.5) to (9.7, 10.3) = 2.816 > 2.45).
        assert!(!inset_polygon_consumed_by_cylinder(
            &walls,
            &[(10.0, 7.5, 1.25)],
            bounds,
            1.2,
            tol
        ));

        // Unbounded walls (missing back wall) must be rejected.
        assert!(!inset_polygon_consumed_by_cylinder(
            &walls[..3],
            &[(10.0, 8.0, 1.25)],
            bounds,
            1.2,
            tol
        ));
    }
}
