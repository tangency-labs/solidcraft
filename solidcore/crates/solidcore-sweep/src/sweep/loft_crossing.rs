//! Whether a loft's sections may make its skin cross itself or fold: the cheap test a loft
//! takes before it checks its skin (solidcore-ops' loft), so that the validity check runs only
//! where the sections give a reason for it.
//!
//! Upstream: none (not in SMLib).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`sections_may_cross`] | (none) |
//!
//! Deviations: none (new code). It reads each section as a polygon of points on its curves and
//! decides nothing about the skin itself: `true` is a reason to check, never a refusal.

use crate::curve::curve::{Curve as KCurve, CurveKind};
use crate::kernel::Kernel;
use crate::topology::Brep;
use crate::Result;

/// Points on each curve, its ends included: each curve at this many steps of its parameter.
const STEPS: usize = 16;

/// Whether a loft through the sections (`counts[s]` curves each, in order, from `curves`) may
/// cross itself or fold; `true` where this cannot tell. Each section is read as the polygon of
/// [`STEPS`] steps along each of its curves, end to end, and each pair of neighbouring
/// sections is projected onto the plane of the first (its Newell normal). Closed sections
/// (`closed`): the pair is suspect where their outlines cross there or wind opposite ways.
/// Open sections: where they run opposite ways (their end-to-end chords point apart). A
/// section whose curves do not run end to end (one with holes), or that spans no plane, is
/// suspect. Sections stacked without crossing, as most lofts are, are not.
///
/// # Errors
///
/// Those of the curves' evaluations.
pub fn sections_may_cross(
    k: &Kernel,
    counts: &[usize],
    curves: &[KCurve],
    closed: bool,
) -> Result<bool> {
    let mut polygons = Vec::new();
    let mut rest = curves;
    for &n in counts {
        let Some((section, after)) = rest.split_at_checked(n) else {
            return Ok(true);
        };
        rest = after;
        let Some(points) = section_points(k, section)? else {
            return Ok(true);
        };
        polygons.push(points);
    }
    for pair in polygons.windows(2) {
        let [a, b] = pair else {
            return Ok(true);
        };
        let suspect = if closed {
            outlines_cross_or_turn(a, b)
        } else {
            run_opposite_ways(a, b)
        };
        if suspect {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The section's curves as one polygon, each at [`STEPS`] steps, end to end; `None` where a
/// curve does not start where the one before ends (to 1e-6 of the section's size) or a point
/// is not finite.
fn section_points(k: &Kernel, section: &[KCurve]) -> Result<Option<Vec<[f64; 3]>>> {
    let mut points: Vec<[f64; 3]> = Vec::new();
    let mut joins = Vec::new();
    for c in section {
        // an analytic curve's own stretch (a line's natural interval is unbounded)
        let domain = match c.kind() {
            CurveKind::Line(l) => l.step_interval(),
            CurveKind::Ellipse(e) => e.step_interval(),
            CurveKind::Hyperbola(h) => h.step_interval(),
            CurveKind::Parabola(p) => p.step_interval(),
            _ => c.natural_interval(),
        };
        let (t0, t1) = (domain.min(), domain.max());
        for i in 0..=STEPS {
            let t = t0 + (t1 - t0) * (i as f64 / STEPS as f64);
            let p = c.evaluate_point(k, t)?;
            let p = [p.x, p.y, p.z];
            if !p.iter().all(|x| x.is_finite()) {
                return Ok(None);
            }
            if i == 0 {
                joins.push((points.last().copied(), p));
            }
            points.push(p);
        }
    }
    let size = extent(&points);
    let near = |p: [f64; 3], q: [f64; 3]| norm(sub(p, q)) <= 1e-6 * size;
    for (end, start) in joins {
        if let Some(end) = end {
            if !near(end, start) {
                return Ok(None);
            }
        }
    }
    Ok((points.len() >= 2).then_some(points))
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn norm(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

/// The largest coordinate in size, at least 1.
fn extent(points: &[[f64; 3]]) -> f64 {
    points
        .iter()
        .flat_map(|p| p.iter().map(|x| x.abs()))
        .fold(1.0_f64, f64::max)
}

/// Whether open sections `a` and `b` run opposite ways: their end-to-end chords point apart.
fn run_opposite_ways(a: &[[f64; 3]], b: &[[f64; 3]]) -> bool {
    match (a.first(), a.last(), b.first(), b.last()) {
        (Some(&a0), Some(&a1), Some(&b0), Some(&b1)) => dot(sub(a1, a0), sub(b1, b0)) <= 0.0,
        _ => true,
    }
}

/// Whether the closed polygons `a` and `b`, projected onto `a`'s plane, cross each other or wind
/// opposite ways; `true` where `a` spans no plane or a polygon does not close.
fn outlines_cross_or_turn(a: &[[f64; 3]], b: &[[f64; 3]]) -> bool {
    let size = extent(a).max(extent(b));
    let closes = |p: &[[f64; 3]]| match (p.first(), p.last()) {
        (Some(&f), Some(&l)) => norm(sub(l, f)) <= 1e-6 * size,
        _ => false,
    };
    if !closes(a) || !closes(b) {
        return true;
    }
    // Newell normal of `a`
    let mut n = [0.0; 3];
    for w in a.windows(2) {
        if let [p, q] = w {
            n[0] += (p[1] - q[1]) * (p[2] + q[2]);
            n[1] += (p[2] - q[2]) * (p[0] + q[0]);
            n[2] += (p[0] - q[0]) * (p[1] + q[1]);
        }
    }
    let len = norm(n);
    // a NaN length is suspect too
    if len.is_nan() || len <= 1e-12 * size * size {
        return true;
    }
    let n = n.map(|x| x / len);
    let helper = if n[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let u = cross(n, helper);
    let u = u.map(|x| x / norm(u));
    let v = cross(n, u);
    let flat =
        |p: &[[f64; 3]]| -> Vec<[f64; 2]> { p.iter().map(|q| [dot(*q, u), dot(*q, v)]).collect() };
    let (pa, pb) = (flat(a), flat(b));
    let area = |p: &[[f64; 2]]| -> f64 {
        p.windows(2)
            .map(|w| match w {
                [p, q] => p[0] * q[1] - q[0] * p[1],
                _ => 0.0,
            })
            .sum()
    };
    let (aa, ab) = (area(&pa), area(&pb));
    let eps = 1e-9 * size * size;
    if aa.abs() <= eps || ab.abs() <= eps || (aa > 0.0) != (ab > 0.0) {
        return true;
    }
    let orient = |p: [f64; 2], q: [f64; 2], r: [f64; 2]| {
        (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0])
    };
    // one outline with points strictly inside and strictly outside the other crosses it (points
    // on the other's outline, within its size's 1e-9, count as neither: stacked equal sections
    // touch without crossing)
    let near = 1e-9 * size;
    if straddles(&pb, &pa, near) || straddles(&pa, &pb, near) {
        return true;
    }
    // a proper crossing of two edges, each other's ends strictly on either side; outlines that
    // only touch or run along each other (stacked equal sections) do not count
    let floor = eps * eps;
    for s in pa.windows(2) {
        for t in pb.windows(2) {
            if let ([p, q], [r, w]) = (s, t) {
                let (o1, o2) = (orient(*p, *q, *r), orient(*p, *q, *w));
                let (o3, o4) = (orient(*r, *w, *p), orient(*r, *w, *q));
                if o1 * o2 < -floor && o3 * o4 < -floor {
                    return true;
                }
            }
        }
    }
    false
}

/// Whether the closed polygon `of` has points strictly inside and strictly outside the closed
/// polygon `around` (even-odd rule); points within `near` of `around`'s edges count as neither.
fn straddles(of: &[[f64; 2]], around: &[[f64; 2]], near: f64) -> bool {
    let (mut inside, mut outside) = (false, false);
    for &p in of {
        let mut on_edge = false;
        let mut crossings = false;
        for e in around.windows(2) {
            let [a, b] = e else {
                continue;
            };
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let l2 = dx * dx + dy * dy;
            let t = if l2 > 0.0 {
                (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let (cx, cy) = (a[0] + t * dx - p[0], a[1] + t * dy - p[1]);
            if (cx * cx + cy * cy).sqrt() <= near {
                on_edge = true;
                break;
            }
            if (a[1] > p[1]) != (b[1] > p[1]) {
                let x = a[0] + (p[1] - a[1]) / (b[1] - a[1]) * dx;
                if x > p[0] {
                    crossings = !crossings;
                }
            }
        }
        if on_edge {
            continue;
        }
        if crossings {
            inside = true;
        } else {
            outside = true;
        }
        if inside && outside {
            return true;
        }
    }
    false
}

/// Whether a planar face of the closed body `b` (a loft's cap) has the whole body on the side
/// its outward normal points to (not upstream): the body is then inside out or crosses itself
/// there. A solid lies behind each of its faces near it, and it lies in the hull of its faces'
/// control points (a B-spline face's net, a plane's vertices), so in a valid solid some of those
/// points lie behind the face's plane; where every one lies on or in front of it (within `tol`)
/// and one lies farther than `tol` in front, no solid lies behind the face. A loft whose
/// sections go back down came out so with a positive volume and a clean check (five squares,
/// found by SCX's truth catalogue). A face whose outward side is not decided is skipped.
///
/// # Errors
///
/// Those of the topology queries and the normal's evaluation.
pub fn a_planar_face_faces_its_own_body(k: &Kernel, b: &Brep, tol: f64) -> Result<bool> {
    use solidcore_kernel::mass::integrator::properties::region_material;
    use crate::surface::surface::SurfaceKind;
    use crate::topology::face::p2::{face_side_regions, faceuses};

    let faces = crate::topology::brep::p1::faces(b, None)?;
    // the points whose hull holds the body
    let mut hull: Vec<[f64; 3]> = Vec::new();
    for v in crate::topology::brep::p1::vertices(b, None)? {
        let p = crate::topology::vertex::point(b, v)?;
        hull.push([p.x, p.y, p.z]);
    }
    for &f in &faces {
        let Some(surface) = b.face(f)?.surface.as_ref() else {
            return Ok(false);
        };
        match surface.kind() {
            SurfaceKind::Plane(_) => {}
            SurfaceKind::BSpline(spline) => {
                let (_, _, net) = spline.control_points()?;
                for p in net {
                    let e = p.to_euclid();
                    hull.push([e.x, e.y, e.z]);
                }
            }
            // a face of another kind: its hull is not read here
            _ => return Ok(false),
        }
    }
    for &f in &faces {
        let face = b.face(f)?;
        let Some(surface) = face.surface.as_ref() else {
            continue;
        };
        let SurfaceKind::Plane(plane) = surface.kind() else {
            continue;
        };
        let (Some(x), Some(y)) = faceuses(b, f)? else {
            continue;
        };
        let material = |r: Option<crate::topology::RegionId>| match r {
            Some(r) => region_material(b, r),
            None => Ok(false),
        };
        let [rx, ry] = face_side_regions(b, f)?;
        let outward_use = match (material(rx)?, material(ry)?) {
            (true, false) => y,
            (false, true) => x,
            _ => continue,
        };
        let uv = face.uv_domain.evaluate(0.5, 0.5);
        let n = crate::query::api_queries::face_normal_at_uv(k, b, f, uv, outward_use)?.value;
        let origin = plane.position().origin();
        let mut ahead = false;
        let mut behind = false;
        for p in &hull {
            let h = n.x * (p[0] - origin.x) + n.y * (p[1] - origin.y) + n.z * (p[2] - origin.z);
            if h < -tol {
                behind = true;
                break;
            }
            if h > tol {
                ahead = true;
            }
        }
        if ahead && !behind {
            return Ok(true);
        }
    }
    Ok(false)
}
