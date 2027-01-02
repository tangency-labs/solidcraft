//! What a face measures on the surface behind it (#9086), and around it (#12048).
//!
//! A curved face's area is the area of the surface it lies on: a cylinder's band is
//! r·θ·h and a whole sphere 4πr². A face on a sphere, cone or torus, cut or whole, and a
//! cylinder face that is no plain band take the kernel's exact face area (#22556, #32385).
//! The display mesh's triangles run inside a curve, so their sum falls short of it.
//!
//! A flat face's area is the area its exact edges enclose (#12372): its outer loop's area
//! less its holes'. The display mesh's polygon for a round hole runs inside the circle, so
//! the mesh's holes are too small and the face reads too big.

use cad_geom::det::DetMath;
use cad_values::Vec2;
use solidcraft_geom::prelude::*;
use solidcraft_geom::{Mesh, UnitVec3};
use solidcraft_kernel::api::eval::{CurveEval as _, RecordEval as _};
use solidcraft_kernel::api::record::Vec3;
use solidcraft_kernel::api::record::brep::Curve;
use solidcraft_kernel::{Body, FaceSurface};

/// The area of the patch of faces `patch` of `body`, worked out on the surface behind
/// them: a flat patch, a cylinder's band, or on a sphere, cone or torus the sum of the faces'
/// exact areas. A cylinder patch that is no band between two rims (a hole split out of it, a
/// bore through the wall) is that sum as well (#32385). A patch on a freeform surface, such
/// as the wall of a cylinder scaled unevenly, is the sum of its faces' exact areas too.
/// `None` where the kernel gives none, and the caller keeps the measure of the mesh.
pub(crate) fn patch_area(body: &Body, mesh: &Mesh, patch: &[usize]) -> Option<f64> {
    let Some(surface) = solidcraft_kernel::face_surface(body, *patch.first()?) else {
        return patch.iter().map(|&f| face_area(body, f)).sum();
    };
    match surface {
        FaceSurface::Plane { normal, point } => flat_patch(body, patch, normal, point),
        FaceSurface::Cylinder { origin, axis, radius } => {
            cylinder_band(body, mesh, patch, origin, axis, radius).or_else(|| surface_faces(body, patch, radius * 1e-6))
        }
        FaceSurface::Sphere { radius, .. } => surface_faces(body, patch, radius * 1e-6),
        FaceSurface::Cone { .. } => surface_faces(body, patch, body.size() * 1e-6),
        // A lemon's ring radius is negative (#34092): the torus's size is its ring's length.
        FaceSurface::Torus { major, minor, .. } => surface_faces(body, patch, (major.abs() + minor) * 1e-6),
    }
}

/// The exact area of one face, from its surface and trim by the kernel
/// ([`Body::face_area_until_stopped`]), with no display mesh (#22556). `None` where the kernel
/// gives none, and for work told to stop, whose answer is thrown away.
pub(crate) fn face_area(body: &Body, face: usize) -> Option<f64> {
    body.face_area_until_stopped(face).ok().flatten().filter(|a| a.is_finite())
}

/// Two orthonormal directions in a plane and a point on it: the plane's own 2D coordinates.
struct PlaneFrame {
    origin: Vec3,
    normal: Vec3,
    x: Vec3,
    y: Vec3,
}

impl PlaneFrame {
    fn new(normal: UnitVec3, origin: Vec3) -> Option<PlaneFrame> {
        let n = normal.vec();
        // The world axis least along the normal gives a direction across it.
        let across = if n.x.abs() <= n.y.abs() && n.x.abs() <= n.z.abs() {
            Vec3::X
        } else if n.y.abs() <= n.z.abs() {
            Vec3::Y
        } else {
            Vec3::Z
        };
        let x = n.cross(across).normalized()?;
        Some(PlaneFrame { origin, normal: n, x, y: n.cross(x) })
    }

    /// The 2D coordinates of point `p`.
    fn point(&self, p: Vec3) -> (f64, f64) {
        let d = p - self.origin;
        (d.dot(self.x), d.dot(self.y))
    }

    /// The 2D components of direction `d`.
    fn dir(&self, d: Vec3) -> (f64, f64) {
        (d.dot(self.x), d.dot(self.y))
    }
}

/// The area of a flat patch: every face of it lies on one plane, and each face's area is the
/// area its loops of exact edges enclose.
fn flat_patch(body: &Body, patch: &[usize], normal: UnitVec3, point: Vec3) -> Option<f64> {
    let tol = (body.size() * 1e-9).max(1e-9);
    let frame = PlaneFrame::new(normal, point)?;
    let mut total = 0.0;
    for &face in patch {
        match solidcraft_kernel::face_surface(body, face)? {
            FaceSurface::Plane { normal: n, point: p }
                if n.vec().dot(frame.normal).abs() >= 1.0 - 1e-9 && (p - point).dot(frame.normal).abs() <= tol => {}
            _ => return None,
        }
        total += flat_face(body, face, &frame, tol)?;
    }
    (total.is_finite() && total > 0.0).then_some(total)
}

/// The area of flat face `face`: the area its outer loop encloses, less the areas its holes
/// enclose. The outer loop is the one that encloses the most: every hole lies inside it.
fn flat_face(body: &Body, face: usize, frame: &PlaneFrame, tol: f64) -> Option<f64> {
    let mut loops: Vec<f64> = Vec::new();
    for edges in body.topology().face_edge_loops(face)? {
        let mut enclosed = 0.0;
        for (edge, forward) in edges {
            enclosed += edge_sweep(body, edge as usize, forward, frame, tol)?;
        }
        loops.push(enclosed.abs());
    }
    let outer = loops.iter().copied().fold(0.0, f64::max);
    let area = outer - (loops.iter().sum::<f64>() - outer);
    (area.is_finite() && area > 0.0).then_some(area)
}

/// Four-point Gauss–Legendre nodes and weights on `[−1, 1]`.
const GAUSS4: [(f64, f64); 4] = [
    (-0.861_136_311_594_052_6, 0.347_854_845_137_453_8),
    (-0.339_981_043_584_856_3, 0.652_145_154_862_546_2),
    (0.339_981_043_584_856_3, 0.652_145_154_862_546_2),
    (0.861_136_311_594_052_6, 0.347_854_845_137_453_8),
];

/// Gauss panels along an edge that is neither a line, a circle nor a conic.
const SWEEP_PANELS: usize = 64;

/// The signed area that edge `edge` sweeps about the frame's origin, `½∫(x dy − y dx)`, run
/// along the loop's direction (`forward`: from the edge's start to its end). Summed round a
/// loop, it is the area the loop encloses (by Green's theorem). A circle or an arc of one is
/// worked out in closed form: the triangle to its chord and the circular segment beyond it. So is
/// a conic, each of its arcs: the triangle to its chord and the conic's segment beyond it.
/// `None` for an edge off the plane, or one whose curve gives no derivative.
fn edge_sweep(body: &Body, edge: usize, forward: bool, frame: &PlaneFrame, tol: f64) -> Option<f64> {
    let triangle = |a: Vec3, b: Vec3| {
        let ((ax, ay), (bx, by)) = (frame.point(a), frame.point(b));
        0.5 * (ax * by - bx * ay)
    };
    let off = |p: Vec3, e_tolerance: f64| (p - frame.origin).dot(frame.normal).abs() > tol.max(e_tolerance);
    let e = body.edge_exact(edge);
    // A conic: a rational spline of degree 2 (three knots more than its points), each of whose
    // spans is a conic arc. The segment between an arc and its chord is exact at any weight
    // ([`cad_geom::conic_segment::moments`]); even steps of the parameter miss most of the arc of
    // a conic of large weight. An arc lies in the triangle of its ends and its control point (its
    // weights are positive), so the three on the plane put it there. A conic is read before the
    // circle below, which is found from points along the edge: a conic near a circle is no circle.
    if let Some(e) = &e
        && let Curve::RationalSpline { knots, homogeneous } = &e.curve
        && knots.len().checked_sub(homogeneous.len()) == Some(3)
    {
        let e_tolerance = body.edge_tolerance(edge)?;
        let c = solidcraft_kernel::record_eval().curve(e.parameters()).ok()?;
        let [t0, t1] = e.interval;
        // The edge's ends as its curve gives them, as a line's are.
        let (start, end) = (c.point(t0)?, c.point(t1)?);
        // No budget of its own: `source_curve` refuses a spline over its size limit.
        let mut work = usize::MAX;
        let mut arcs = Vec::new();
        for piece in solidcraft_kernel::form_maths::source_curve(e.parameters(), e.interval, &mut work).ok()? {
            let ([a, apex, b], w) = cad_geom::conic_segment::arc(&piece)?;
            if [a, apex, b].into_iter().any(|p| off(p, e_tolerance)) {
                return None;
            }
            let from_start = [a, apex, b].map(|p| {
                let (x, y) = frame.dir(p - start);
                Vec2::new(x, y)
            });
            arcs.push((from_start, w));
        }
        // The triangle to the edge's chord, `start × (end − start) / 2`, and the area between the
        // chord and the arcs: both from the edge's start, so that a short edge far from the frame's
        // origin keeps its digits.
        let ((x, y), (dx, dy)) = (frame.point(start), frame.dir(end - start));
        let swept = 0.5 * (x * dy - y * dx) + cad_geom::conic_segment::chain_area(&arcs);
        let swept = if forward { swept } else { -swept };
        return swept.is_finite().then_some(swept);
    }
    if let Some(c) = solidcraft_kernel::edge_circle(body, edge) {
        let along = c.axis.vec().dot(frame.normal);
        if along.abs() < 1.0 - 1e-9 || (c.center - frame.origin).dot(frame.normal).abs() > tol {
            return None;
        }
        // The arc runs counter-clockwise about its axis from its start to its end.
        let (a, b, turn) = if forward { (c.start, c.end, along.signum()) } else { (c.end, c.start, -along.signum()) };
        let segment = 0.5 * c.radius * c.radius * (c.angle - c.angle.det_sin());
        return Some(triangle(a, b) + turn * segment);
    }
    let e = e?;
    let e_tolerance = body.edge_tolerance(edge)?;
    if matches!(e.curve, Curve::Line { .. }) {
        let c = solidcraft_kernel::record_eval().curve(e.parameters()).ok()?;
        let [t0, t1] = e.interval;
        let (a, b) = (c.point(t0)?, c.point(t1)?);
        if off(a, e_tolerance) || off(b, e_tolerance) {
            return None;
        }
        return Some(if forward { triangle(a, b) } else { triangle(b, a) });
    }
    let c = solidcraft_kernel::record_eval().curve(e.parameters()).ok()?;
    let [t0, t1] = e.interval;
    let h = (t1 - t0) / SWEEP_PANELS as f64;
    let mut swept = 0.0;
    for panel in 0..SWEEP_PANELS {
        let start = t0 + h * panel as f64;
        for (x, w) in GAUSS4 {
            let (p, d) = c.derivs(start + 0.5 * h * (x + 1.0))?;
            if off(p, e_tolerance) {
                return None;
            }
            let ((px, py), (dx, dy)) = (frame.point(p), frame.dir(d));
            swept += 0.5 * h * w * 0.5 * (px * dy - py * dx);
        }
    }
    let swept = if forward { swept } else { -swept };
    swept.is_finite().then_some(swept)
}

/// The edges on the border of the patch: the ones a face of the patch shares with a face
/// outside it, and the ones it keeps to itself.
fn border_edges(mesh: &Mesh, patch: &[usize]) -> Vec<usize> {
    mesh.edge_faces
        .iter()
        .enumerate()
        .filter(|(_, faces)| {
            let inside = faces.iter().filter(|f| patch.contains(&(**f as usize))).count();
            inside > 0 && (faces.len() == 1 || inside < faces.len())
        })
        .map(|(edge, _)| edge)
        .collect()
}

/// The length of the edges around a face.
pub(crate) struct Perimeter {
    pub(crate) total: f64,
    /// The outer loop's length and the summed length of the hole loops, on a flat face with holes.
    pub(crate) outer_inner: Option<(f64, f64)>,
}

/// The perimeter of the patch of faces `patch`: the length of its drawn border edges, each as
/// long as `edge_len` says. A hidden seam is no border. `None` for a face with no border, such as
/// a whole sphere. Only a flat face tells an outer loop from its holes: the two rims of a
/// cylinder's side are neither.
pub(crate) fn patch_perimeter(mesh: &Mesh, patch: &[usize], flat: bool, edge_len: impl Fn(usize) -> f64) -> Option<Perimeter> {
    let edges: Vec<usize> = border_edges(mesh, patch).into_iter().filter(|&edge| mesh.edge_visible(edge)).collect();
    let lengths: Vec<f64> = edges.iter().map(|&edge| edge_len(edge)).collect();
    let total: f64 = lengths.iter().sum();
    if !(total > 0.0) {
        return None;
    }
    let outer_inner = flat.then(|| outer_loop_length(mesh, &edges, &lengths)).flatten().map(|outer| (outer, total - outer));
    Some(Perimeter { total, outer_inner })
}

/// The radius of the one circle that bounds the flat patch of faces `patch` (a pin's end), whole
/// or in arcs that go all the way round it. `circle` gives an edge's centre, radius and angle when
/// it is exactly a circle or an arc. `None` for any other border: a face with a hole, too, has no
/// diameter of its own (#37720).
pub(crate) fn patch_circle(mesh: &Mesh, patch: &[usize], tol: f64, circle: impl Fn(usize) -> Option<(Vec3, f64, f64)>) -> Option<f64> {
    let mut found: Option<(Vec3, f64)> = None;
    let mut turn = 0.0;
    for edge in border_edges(mesh, patch).into_iter().filter(|&edge| mesh.edge_visible(edge)) {
        let (center, radius, angle) = circle(edge)?;
        let (c, r) = *found.get_or_insert((center, radius));
        if c.dist(center) > tol || (r - radius).abs() > tol {
            return None;
        }
        turn += angle.abs();
    }
    found.filter(|_| (turn - std::f64::consts::TAU).abs() < 1e-3).map(|(_, radius)| radius)
}

/// The length of the outer loop of a flat face's border `edges`, when they form several loops.
/// The outer loop is the one with the widest box: every hole lies inside the outer loop, so a
/// hole's box fits in the outer loop's box, even when the hole's own length is the greater.
fn outer_loop_length(mesh: &Mesh, edges: &[usize], lengths: &[f64]) -> Option<f64> {
    let polylines: Vec<&Vec<Vec3>> = edges.iter().map(|&edge| mesh.edges.get(edge)).collect::<Option<_>>()?;
    let mut loop_of: Vec<usize> = (0..edges.len()).collect();
    // Two edges in one loop share an end: the tessellator ends every edge on its B-rep vertices'
    // own points, so a shared vertex is the same point to the last bit. A tolerance would join a
    // hole to the outer loop where the two pass closer than it. The ends are sorted along X and
    // each one meets only the ends with its X, so a face with many edges stays cheap.
    let mut ends: Vec<(Vec3, usize)> =
        polylines.iter().enumerate().flat_map(|(i, p)| [p.first(), p.last()].into_iter().flatten().map(move |end| (*end, i))).collect();
    ends.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
    for (i, (end, edge)) in ends.iter().enumerate() {
        for (other, other_edge) in ends.iter().skip(i + 1).take_while(|(other, _)| other.x == end.x) {
            if *end == *other {
                let (a, b) = (loop_root(&loop_of, *edge), loop_root(&loop_of, *other_edge));
                if let Some(slot) = loop_of.get_mut(a) {
                    *slot = b;
                }
            }
        }
    }
    let roots: Vec<usize> = (0..edges.len()).map(|edge| loop_root(&loop_of, edge)).collect();
    // Each loop's box, in one pass over the border points.
    let mut boxes: std::collections::BTreeMap<usize, (Vec3, Vec3)> = std::collections::BTreeMap::new();
    for (polyline, root) in polylines.iter().zip(&roots) {
        for p in polyline.iter() {
            let (low, high) = boxes.entry(*root).or_insert((*p, *p));
            (low.x, low.y, low.z) = (low.x.min(p.x), low.y.min(p.y), low.z.min(p.z));
            (high.x, high.y, high.z) = (high.x.max(p.x), high.y.max(p.y), high.z.max(p.z));
        }
    }
    if boxes.len() < 2 {
        return None;
    }
    let (outer, _) = boxes.into_iter().map(|(id, (low, high))| (id, low.dist(high))).max_by(|a, b| a.1.total_cmp(&b.1))?;
    Some(lengths.iter().zip(&roots).filter(|(_, r)| **r == outer).map(|(length, _)| *length).sum())
}

/// The loop `edge` belongs to, as the edge that stands for that loop.
fn loop_root(loop_of: &[usize], mut edge: usize) -> usize {
    while let Some(&next) = loop_of.get(edge) {
        if next == edge {
            break;
        }
        edge = next;
    }
    edge
}

/// Whether edge `edge` is a straight line parallel to `axis`.
fn straight_along(body: &Body, edge: usize, axis: UnitVec3) -> bool {
    let Some(e) = body.edge_exact(edge) else { return false };
    if !matches!(e.curve, Curve::Line { .. }) {
        return false;
    }
    let Ok(c) = solidcraft_kernel::record_eval().curve(e.parameters()) else { return false };
    let [t0, t1] = e.interval;
    let (Some(a), Some(b)) = (c.point(t0), c.point(t1)) else { return false };
    (b - a).normalized().is_some_and(|d| d.dot(axis.vec()).abs() >= 1.0 - 1e-9)
}

/// The area of a cylindrical band: the radius of the surface, the turn the band covers
/// and the distance between its two rims.
fn cylinder_band(body: &Body, mesh: &Mesh, patch: &[usize], origin: Vec3, axis: UnitVec3, radius: f64) -> Option<f64> {
    if !(radius.is_finite() && radius > 0.0) {
        return None;
    }
    let tol = radius * 1e-6;
    // The whole patch lies on one cylinder.
    for f in patch {
        match solidcraft_kernel::face_surface(body, *f)? {
            FaceSurface::Cylinder { origin: o, axis: a, radius: r } => {
                if (r - radius).abs() > tol || o.dist(origin) > tol || a.vec().dot(axis.vec()).abs() < 1.0 - 1e-9 {
                    return None;
                }
            }
            _ => return None,
        }
    }
    // The rims of the band: the circles that bound it, each across the axis.
    let mut rims: Vec<(f64, f64)> = Vec::new();
    for edge in border_edges(mesh, patch) {
        // An edge that is not a circle but a straight line along the axis (a seam, a straight
        // cut along the band) leaves the turn of the band to its rims alone. Any other edge
        // (the saddle rim of a bore through the wall) cuts the band: not ours to measure.
        let Some(circle) = solidcraft_kernel::edge_circle(body, edge) else {
            if straight_along(body, edge, axis) {
                continue;
            }
            return None;
        };
        if circle.axis.vec().dot(axis.vec()).abs() < 1.0 - 1e-9 || (circle.radius - radius).abs() > tol {
            return None;
        }
        let d = circle.center - origin;
        let height = d.dot(axis.vec());
        if (d - axis.vec() * height).len() > tol {
            return None;
        }
        rims.push((height, circle.angle));
    }
    // The two rims: the band runs between them, and both cover the same turn.
    let mut levels: Vec<(f64, f64)> = Vec::new();
    for (height, angle) in rims {
        match levels.iter_mut().find(|(h, _)| (*h - height).abs() <= tol) {
            Some((_, a)) => *a += angle,
            None => levels.push((height, angle)),
        }
    }
    if levels.len() != 2 {
        return None;
    }
    levels.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (low, low_turn) = levels[0];
    let (high, high_turn) = levels[1];
    let height = high - low;
    if !(height > 0.0) || (low_turn - high_turn).abs() > low_turn.max(high_turn) * 1e-6 {
        return None;
    }
    Some(radius * low_turn * height)
}

/// The area of a patch of faces on one curved surface: the sum of its faces' exact areas, each
/// from the kernel ([`face_area`]). Every face must lie on the first face's surface within `tol`
/// inside the body's box ([`solidcraft_kernel::same_surface`]); `None` otherwise, or where the
/// kernel gives a face no area. The display mesh's chords run inside the curve, so its sum
/// falls short (#22556, #32385).
fn surface_faces(body: &Body, patch: &[usize], tol: f64) -> Option<f64> {
    if !(tol.is_finite() && tol > 0.0) {
        return None;
    }
    let first = solidcraft_kernel::face_surface(body, *patch.first()?)?;
    let region = body.exact_bounds().unwrap_or_else(|_| body.outline_bounds());
    let mut total = 0.0;
    for &face in patch {
        if !solidcraft_kernel::same_surface(&first, &solidcraft_kernel::face_surface(body, face)?, tol, &region) {
            return None;
        }
        total += face_area(body, face)?;
    }
    (total.is_finite() && total > 0.0).then_some(total)
}
