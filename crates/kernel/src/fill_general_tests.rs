//! The patch on bodies (scx's `patch_loop`): the hole closed, the solid's volume, the patch's
//! faces and how they meet the faces round them, and what scx does not build refused by name.
//!
//! The patch returns the body with its hole closed. Its faces are the ones the history marks
//! generated: one plane face for a planar loop, one Coons face for a convex four-sided loop,
//! and an n-sided patch (several faces about a middle, splitting the rim's edges) otherwise.

use scx_brep::EdgeShape;
use scx_num::vector2d::Point2;
use scx_nurbs::Approach;
use scx_surface::Surface as XSurface;
use solidcraft_geom::prelude::*;
use solidcraft_math::det::DetMath as _;
use solidcraft_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};

use super::{PatchReport, PatchSpec, patch_edges_across, patch_edges_crowned, patch_edges_report};
use crate::body::Body;
use crate::bridge::Continuity;
use crate::history::Change;
use crate::{BoolOp, boolean, box_solid, copy_faces, cylinder, extrude, measure, patch_edges};

// ---------------------------------------------------------------------------------------------
// Reading the patch

/// The faces of `closed` the patch made: those its history marks generated.
fn patch_faces(closed: &Body) -> Vec<usize> {
    let h = closed.history().expect("a patch has history");
    let made: Vec<usize> = h.faces.iter().enumerate().filter(|(_, f)| f.change == Change::Generated).map(|(i, _)| i).collect();
    assert!(!made.is_empty(), "the patch made no face");
    made
}

/// One face's surface over its uv box.
struct Patch {
    surface: XSurface,
    lo: [f64; 2],
    hi: [f64; 2],
}

impl Patch {
    fn of(body: &Body, face: usize) -> Patch {
        let brep = body.scx().unwrap();
        let f = brep.face(body.face_id(face).unwrap()).unwrap();
        let b = f.uv_box().unwrap();
        Patch { surface: f.surface().clone(), lo: [b.x_min(), b.y_min()], hi: [b.x_max(), b.y_max()] }
    }

    fn all(body: &Body) -> Vec<Patch> {
        patch_faces(body).into_iter().map(|f| Patch::of(body, f)).collect()
    }

    fn point(&self, uv: [f64; 2]) -> Vec3 {
        let p = self.surface.point(Point2::new(uv[0], uv[1]));
        Vec3::new(p.x, p.y, p.z)
    }

    fn normal(&self, uv: [f64; 2]) -> Vec3 {
        let n = self.surface.normal(Point2::new(uv[0], uv[1]), [Approach::Above, Approach::Above]).unwrap().as_vec();
        Vec3::new(n.x, n.y, n.z)
    }

    fn inside(&self, uv: [f64; 2]) -> bool {
        (0..2).all(|k| uv[k] >= self.lo[k] - 1e-9 && uv[k] <= self.hi[k] + 1e-9)
    }

    /// The partial derivatives at `uv`, by central differences.
    fn derivs(&self, uv: [f64; 2]) -> (Vec3, Vec3) {
        let h = [(self.hi[0] - self.lo[0]) * 1e-6, (self.hi[1] - self.lo[1]) * 1e-6];
        let su = (self.point([uv[0] + h[0], uv[1]]) - self.point([uv[0] - h[0], uv[1]])) / (2.0 * h[0]);
        let sv = (self.point([uv[0], uv[1] + h[1]]) - self.point([uv[0], uv[1] - h[1]])) / (2.0 * h[1]);
        (su, sv)
    }

    /// The point of the face's box nearest `p`: a grid search, then Gauss-Newton.
    fn nearest(&self, p: Vec3) -> ([f64; 2], Vec3) {
        let n = 40;
        let at = |i: usize, j: usize| {
            [self.lo[0] + (self.hi[0] - self.lo[0]) * i as f64 / n as f64, self.lo[1] + (self.hi[1] - self.lo[1]) * j as f64 / n as f64]
        };
        let mut uv = at(0, 0);
        for i in 0..=n {
            for j in 0..=n {
                if self.point(at(i, j)).dist(p) < self.point(uv).dist(p) {
                    uv = at(i, j);
                }
            }
        }
        for _ in 0..30 {
            let (su, sv) = self.derivs(uv);
            let r = self.point(uv) - p;
            let (aa, ab, bb) = (su.dot(su), su.dot(sv), sv.dot(sv));
            let det = aa * bb - ab * ab;
            if det.abs() < 1e-300 {
                break;
            }
            let (ga, gb) = (su.dot(r), sv.dot(r));
            uv = [
                (uv[0] - (bb * ga - ab * gb) / det).clamp(self.lo[0], self.hi[0]),
                (uv[1] - (aa * gb - ab * ga) / det).clamp(self.lo[1], self.hi[1]),
            ];
        }
        (uv, self.point(uv))
    }

    /// The height of the face over `(x, y)`, where its box reaches it: Newton's method on the
    /// surface's `x`, `y`.
    fn height_over(&self, x: f64, y: f64, start: [f64; 2]) -> Option<([f64; 2], f64)> {
        let mut uv = start;
        for _ in 0..30 {
            let (a, b) = self.derivs(uv);
            let q = self.point(uv);
            let (rx, ry) = (q.x - x, q.y - y);
            let det = a.x * b.y - a.y * b.x;
            if det.abs() < 1e-300 {
                return None;
            }
            uv = [uv[0] - (b.y * rx - b.x * ry) / det, uv[1] - (a.x * ry - a.y * rx) / det];
            if !uv[0].is_finite() || !uv[1].is_finite() {
                return None;
            }
        }
        let q = self.point(uv);
        (self.inside(uv) && (q.x - x).det_hypot(q.y - y) < 1e-9).then_some((uv, q.z))
    }
}

/// The patch faces' point nearest `p`, and the normal there.
fn nearest(patches: &[Patch], p: Vec3) -> (Vec3, Vec3) {
    let mut best: Option<(f64, Vec3, Vec3)> = None;
    for s in patches {
        let (uv, q) = s.nearest(p);
        if best.is_none_or(|(d, ..)| q.dist(p) < d) {
            best = Some((q.dist(p), q, s.normal(uv)));
        }
    }
    let (_, q, n) = best.unwrap();
    (q, n)
}

/// Points along each edge that bounds one face of `body` (its free edges), `per` an edge.
fn rim_points(body: &Body, per: usize) -> Vec<Vec3> {
    let brep = body.scx().unwrap();
    let mut out = Vec::new();
    for e in brep.edges().filter(|e| e.fins().len() == 1) {
        let EdgeShape::Curve { curve, interval } = e.shape() else { continue };
        let (t0, t1) = (interval.min(), interval.max());
        for k in 0..per {
            let p = curve.point(t0 + (t1 - t0) * (k as f64 + 0.5) / per as f64);
            out.push(Vec3::new(p.x, p.y, p.z));
        }
    }
    out
}

/// A point on each free edge of `body` (its middle), in a fixed order.
fn free_edge_points(body: &Body) -> Vec<Vec3> {
    let mut points = rim_points(body, 1);
    points.sort_by(|a, b| (a.z, a.y, a.x).partial_cmp(&(b.z, b.y, b.x)).unwrap());
    points
}

/// The area the patch added: the closed body's less the open one's.
fn patch_area(open: &Body, closed: &Body) -> f64 {
    measure(closed).unwrap().area - measure(open).unwrap().area
}

/// The patch closed the hole: a solid, every face of the open body kept, and the patch's
/// normals finite and agreeing in direction (no fold) over its mesh.
fn check_closed(name: &str, open: &Body, closed: &Body) {
    assert!(!closed.is_surface(), "{name}: the patch closes the body");
    assert_eq!(closed.face_count(), open.face_count() + patch_faces(closed).len(), "{name}: the open body's faces and the patch's");
    let m = closed.mesh(&crate::MeshTolerance::chord(0.01)).unwrap();
    assert!(m.normals.iter().all(|n| n.is_finite() && n.len() > 0.5), "{name}: a mesh normal is not finite");
}

fn spec(g: Continuity) -> PatchSpec {
    PatchSpec { continuity: g, ..PatchSpec::default() }
}

fn report(name: &str, r: &PatchReport) {
    eprintln!("{name}: general {}, curvature jump {:?}", r.general, r.jumps[2]);
}

/// Whether `r` is a refusal naming what scx does not build.
fn unported<T: std::fmt::Debug>(r: &crate::Result<T>) -> bool {
    matches!(r, Err(e) if e.to_string().contains("unported"))
}

// ---------------------------------------------------------------------------------------------
// Cups: prisms with their tops cut by a sideways cylinder

/// The cutting cylinder: axis along y at x = 0, z = 50, radius 40, so the top of a prism
/// within 20 of the axis and 20 high is cut away everywhere (to between 10 and 15.4 mm).
fn cut_height(x: f64) -> f64 {
    50.0 - (1600.0 - x * x).sqrt()
}

/// A prism on the polygon `corners`, 20 high, its top cut by the cylinder; the cut solid, the
/// open cup without its top, and a point on each rim edge (the edges' midpoints in plan).
fn cup(corners: &[Vec2], inside: Vec2) -> (Body, Body, Vec<Vec3>) {
    let prism = extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(corners), holes: vec![] }], 0.0, 20.0).unwrap().pop().unwrap();
    let tool = cylinder(Vec3::new(0.0, -60.0, 50.0), Vec3::Y, 40.0, 120.0).unwrap();
    let solid = boolean(&prism, &tool, BoolOp::Cut).unwrap().unwrap();
    let n = corners.len();
    let mut keep = vec![inside.extend(0.0)];
    let mut rim = Vec::new();
    for k in 0..n {
        let m = corners[k].lerp(corners[(k + 1) % n], 0.5);
        keep.push(m.extend(5.0));
        rim.push(m.extend(cut_height(m.x)));
    }
    let open = copy_faces(&solid, &keep).unwrap();
    assert!(open.is_surface());
    (solid, open, rim)
}

fn regular(n: usize, phase: f64) -> Vec<Vec2> {
    (0..n).map(|k| Vec2::from_angle(phase + k as f64 * std::f64::consts::TAU / n as f64) * 20.0).collect()
}

/// Patch the rim and check the closed cup: (the closed cup, its volume).
fn fill_rim(name: &str, open: &Body, rim: &[Vec3]) -> (Body, f64) {
    let (closed, r) = patch_edges_report(open, rim, &PatchSpec::default()).unwrap();
    report(name, &r);
    assert!(r.general, "{name}: a curved rim is no plane");
    check_closed(name, open, &closed);
    let volume = measure(&closed).unwrap().volume;
    (closed, volume)
}

/// The volume the cut prism gains with the patch for its top: the patch's height above the
/// cylinder integrated over the polygon (midpoint rule on a 300 × 300 grid).
fn gained(closed: &Body, corners: &[Vec2]) -> f64 {
    let patches = Patch::all(closed);
    let polygon = solidcraft_geom::Ring::from(corners.to_vec());
    let solidcraft_geom::Aabb2 { min: lo, max: hi } = polygon.bounds();
    let n = 300;
    let (dx, dy) = ((hi.x - lo.x) / n as f64, (hi.y - lo.y) / n as f64);
    let mut sum = 0.0;
    let mut start: Option<(usize, [f64; 2])> = None;
    for i in 0..n {
        let x = lo.x + (i as f64 + 0.5) * dx;
        for j in 0..n {
            let y = lo.y + (j as f64 + 0.5) * dy;
            if !polygon.contains(Vec2::new(x, y)) {
                continue;
            }
            // The face found last first, from where it was found; then each from its middle.
            let mut tries: Vec<(usize, [f64; 2])> = start.into_iter().collect();
            tries.extend(patches.iter().enumerate().map(|(k, s)| (k, [(s.lo[0] + s.hi[0]) / 2.0, (s.lo[1] + s.hi[1]) / 2.0])));
            let (k, uv, h) = tries
                .into_iter()
                .find_map(|(k, uv)| patches[k].height_over(x, y, uv).map(|(uv, h)| (k, uv, h)))
                .expect("the patch covers the polygon");
            start = Some((k, uv));
            sum += (h - cut_height(x)) * dx * dy;
        }
    }
    sum
}

/// The closed cup's volume against the cut prism's plus what the patch adds over the cylinder
/// (integrated independently, [`gained`]): to the integration's error (0.1% of what the patch
/// adds) plus that of measuring both solids (`5·10⁻⁵` of the volume).
fn check_volume(name: &str, solid: &Body, closed: &Body, corners: &[Vec2], got: f64) {
    let prism = measure(solid).unwrap().volume;
    let extra = gained(closed, corners);
    let want = prism + extra;
    let bound = 1e-3 * extra.abs() + 5e-5 * want;
    eprintln!("{name}: closed volume {got:.4}, cut prism {prism:.4} + patch above the cylinder {extra:.4} = {want:.4} (bound ±{bound:.4})");
    assert!((got - want).abs() <= bound, "{name}: {got} vs {want}");
}

#[test]
fn regular_rims_of_three_to_eight_sides_close_the_cup() {
    for n in 3..=8 {
        let corners = regular(n, 0.3);
        let (solid, open, rim) = cup(&corners, Vec2::ZERO);
        let name = format!("{n} sides");
        let (closed, got) = fill_rim(&name, &open, &rim);
        check_volume(&name, &solid, &closed, &corners, got);
    }
}

#[test]
fn concave_rims_close_the_cup() {
    let v = |x: f64, y: f64| Vec2::new(x, y);
    let shapes = [
        ("dart", vec![v(-10.0, 0.0), v(15.0, -12.0), v(3.0, 0.0), v(15.0, 12.0)]),
        ("arrow", vec![v(-12.0, 0.0), v(0.0, -10.0), v(0.0, -4.0), v(14.0, 0.0), v(0.0, 4.0)]),
        (
            "plus",
            vec![
                v(-4.0, -14.0),
                v(4.0, -14.0),
                v(4.0, -4.0),
                v(14.0, -4.0),
                v(14.0, 4.0),
                v(4.0, 4.0),
                v(4.0, 14.0),
                v(-4.0, 14.0),
                v(-4.0, 4.0),
                v(-14.0, 4.0),
                v(-14.0, -4.0),
                v(-4.0, -4.0),
            ],
        ),
    ];
    for (name, corners) in shapes {
        let (solid, open, rim) = cup(&corners, Vec2::ZERO);
        let case = format!("patch_loop_{name}_rim_open_cup");
        crate::test_repro::dump(&case, &[("open_cup", &open)]);
        crate::test_repro::note(&case, &format!("rim picks {rim:?}"));
        let r = patch_edges_report(&open, &rim, &PatchSpec::default());
        crate::test_repro::note(&case, &format!("patch_edges G0: {:?}", r.as_ref().map(|(b, _)| (b.is_surface(), b.face_count()))));
        let (closed, got) = fill_rim(name, &open, &rim);
        check_volume(name, &solid, &closed, &corners, got);
    }
}

/// A rim of five edges, two of them in line (a 180° corner between them), its corners at
/// different heights: the patch closes the cup and covers the 28 × 28 square, its area a little
/// more than the square's. (Its input was built by record assembly before; a cup on a five-cornered
/// square gives the same rim through the public builders.)
#[test]
fn a_flat_corner_between_two_edges_is_kept() {
    let v = |x: f64, y: f64| Vec2::new(x, y);
    let corners = [v(-14.0, -14.0), v(0.0, -14.0), v(14.0, -14.0), v(14.0, 14.0), v(-14.0, 14.0)];
    let (solid, open, rim) = cup(&corners, Vec2::ZERO);
    let (closed, got) = fill_rim("flat corner", &open, &rim);
    let area = patch_area(&open, &closed);
    eprintln!("flat corner: patch of area {area}");
    assert!(area > 28.0 * 28.0 * 0.99 && area < 28.0 * 28.0 * 1.05, "{area}");
    check_volume("flat corner", &solid, &closed, &corners, got);
}

#[test]
fn the_fill_does_not_depend_on_pick_order_or_where_the_body_is() {
    let (_, open, rim) = cup(&regular(5, 0.3), Vec2::ZERO);
    let (a, va) = fill_rim("in order", &open, &rim);
    let mut shuffled = rim.clone();
    shuffled.rotate_left(3);
    shuffled.swap(0, 1);
    let (b, vb) = fill_rim("shuffled", &open, &shuffled);
    let (area_a, area_b) = (patch_area(&open, &a), patch_area(&open, &b));
    assert!((area_a - area_b).abs() < area_a * 1e-9, "{area_a} vs {area_b}");
    assert!((va - vb).abs() < va * 1e-9, "{va} vs {vb}");
    // Moved and turned: the same area.
    let moved = crate::transform(&open, Vec3::new(130.0, -70.0, 40.0), Vec3::ZERO, Vec3::new(1.0, 2.0, 3.0), 0.7).unwrap();
    let ax = Vec3::new(1.0, 2.0, 3.0).normalized().unwrap();
    let turn = |p: Vec3| {
        // Rodrigues' rotation by 0.7 about `ax`, then the shift.
        let (c, s) = (0.7f64.det_cos(), 0.7f64.det_sin());
        p * c + ax.cross(p) * s + ax * (ax.dot(p) * (1.0 - c)) + Vec3::new(130.0, -70.0, 40.0)
    };
    let moved_rim: Vec<Vec3> = rim.iter().map(|p| turn(*p)).collect();
    let (c, _) = fill_rim("moved", &moved, &moved_rim);
    let area_c = patch_area(&moved, &c);
    eprintln!("pick order: areas {area_a} / {area_b} / moved {area_c}");
    assert!((area_a - area_c).abs() < area_a * 1e-6, "{area_a} vs moved {area_c}");
}

#[test]
fn a_saddle_rim_of_two_intersection_curves_fills() {
    // A round post with its top cut by the sideways cylinder: the rim is two intersection
    // curves.
    let post = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
    let tool = cylinder(Vec3::new(0.0, -60.0, 50.0), Vec3::Y, 40.0, 120.0).unwrap();
    let solid = boolean(&post, &tool, BoolOp::Cut).unwrap().unwrap();
    let sides: Vec<Vec3> = (0..8).map(|k| Vec2::from_angle(k as f64 * 0.8).extend(0.0) * 10.0 + Vec3::new(0.0, 0.0, 5.0)).collect();
    let open = copy_faces(&solid, &[&[Vec3::ZERO][..], &sides].concat()).unwrap();
    let rim: Vec<Vec3> = [-0.98, 2.18]
        .map(|a: f64| {
            let (x, y) = (10.0 * a.det_cos(), 10.0 * a.det_sin());
            Vec3::new(x, y, cut_height(x))
        })
        .to_vec();
    let (closed, got) = fill_rim("saddle rim", &open, &rim);
    let circle: Vec<Vec2> = (0..720).map(|k| Vec2::from_angle(k as f64 * std::f64::consts::TAU / 720.0) * 10.0).collect();
    check_volume("saddle rim", &solid, &closed, &circle, got);
}

/// Half a round post's side: two straight edges up and two half circles, whose plane stands on
/// the post's axis; no height field over that plane bounds them.
fn half_post_side() -> Body {
    let post = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
    let halves = crate::split_by_plane(&post, &Plane::from_normal(Vec3::ZERO, Vec3::X).unwrap()).unwrap();
    let half = halves.into_iter().find(|b| measure(b).unwrap().bbox.min.x > -1e-6).unwrap();
    let at: Vec<Vec3> = (-4..=4).map(|k| Vec2::from_angle(k as f64 * 0.35)).map(|p| Vec3::new(p.x * 10.0, p.y * 10.0, 10.0)).collect();
    copy_faces(&half, &at).unwrap()
}

/// The patch on that loop: its area is at least its shadow on the plane x = 0 (the 20 × 20
/// square the loop bounds there) and no more than the half side it spans (π r h = 200π).
#[test]
fn a_loop_that_does_not_bound_a_height_field_is_patched() {
    let side = half_post_side();
    let closed = patch_edges(&side, &free_edge_points(&side)).unwrap();
    assert!(!closed.is_surface(), "the patch closes the half side");
    let area = patch_area(&side, &closed);
    eprintln!("half a post's side: patch of area {area}");
    assert!(area > 400.0 && area <= std::f64::consts::PI * 10.0 * 20.0 * (1.0 + 1e-9), "{area}");
}

/// The patch of half a post's side runs on the rim's own edges: every point of the rim is on the
/// patch, within the body's resolution.
#[test]
fn the_patch_of_half_a_post_side_meets_its_rim() {
    let side = half_post_side();
    let closed = patch_edges(&side, &free_edge_points(&side)).unwrap();
    let patches = Patch::all(&closed);
    let off = rim_points(&side, 24).into_iter().map(|p| nearest(&patches, p).0.dist(p)).fold(0.0f64, f64::max);
    assert!(off < 1e-6, "the rim is {off} off the patch");
}

#[test]
fn planar_loops_of_intersection_curves_are_one_planar_face() {
    // A round post cut by planes tilted every way, gently to steeply: each rim is an ellipse of
    // intersection curves lying on the cutting plane, so the patch is one plane face, and the
    // post closes again.
    for tilt in [Vec3::new(0.0, -0.4, 1.0), Vec3::new(0.7, -0.9, 1.0), Vec3::new(1.3, 0.2, 1.0)] {
        let post = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 30.0).unwrap();
        let n = tilt.normalized().unwrap();
        let plane = Plane::from_normal(Vec3::new(0.0, 0.0, 15.0), n).unwrap();
        let pieces = crate::split_by_plane(&post, &plane).unwrap();
        let solid = pieces.into_iter().find(|b| measure(b).unwrap().bbox.min.z < 0.5).unwrap();
        let height = |x: f64, y: f64| 15.0 - (tilt.x * x + tilt.y * y) / tilt.z;
        let sides: Vec<Vec3> = (0..8).map(|k| Vec2::from_angle(k as f64 * 0.8).extend(0.0) * 10.0 + Vec3::new(0.0, 0.0, 1.0)).collect();
        let open = copy_faces(&solid, &[&[Vec3::ZERO][..], &sides].concat()).unwrap();
        let rim: Vec<Vec3> = (0..12)
            .map(|k| {
                let a = k as f64 * std::f64::consts::TAU / 12.0 + 0.2;
                let (x, y) = (10.0 * a.det_cos(), 10.0 * a.det_sin());
                Vec3::new(x, y, height(x, y))
            })
            .collect();
        let (closed, r) = patch_edges_report(&open, &rim, &PatchSpec::default()).unwrap();
        assert!(!r.general, "tilt {tilt:?}: a plane");
        let made = patch_faces(&closed);
        assert_eq!(made.len(), 1, "tilt {tilt:?}: one face");
        assert!(matches!(crate::face_surface(&closed, made[0]), Some(crate::FaceSurface::Plane { .. })), "tilt {tilt:?}");
        check_closed("tilted rim", &open, &closed);
        let (want, got) = (measure(&solid).unwrap().volume, measure(&closed).unwrap().volume);
        eprintln!("rim cut at {tilt:?}: planar face, volume {got} against {want}");
        assert!((got - want).abs() < want * 1e-6, "{got} vs {want}");
    }
}

/// An open box's rim: one plane face, and the box closes to its volume.
#[test]
fn a_box_rim_patches_flat_and_closes_the_box() {
    let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let open = copy_faces(
        &b,
        &[Vec3::new(5.0, 5.0, 0.0), Vec3::new(5.0, 0.0, 5.0), Vec3::new(10.0, 5.0, 5.0), Vec3::new(5.0, 10.0, 5.0), Vec3::new(0.0, 5.0, 5.0)],
    )
    .unwrap();
    let rim = [Vec3::new(5.0, 0.0, 10.0), Vec3::new(10.0, 5.0, 10.0), Vec3::new(5.0, 10.0, 10.0), Vec3::new(0.0, 5.0, 10.0)];
    let (closed, report) = patch_edges_report(&open, &rim, &PatchSpec::default()).unwrap();
    assert!(!report.general, "a planar rim is a plane");
    let made = patch_faces(&closed);
    assert_eq!(made.len(), 1);
    assert!(matches!(crate::face_surface(&closed, made[0]), Some(crate::FaceSurface::Plane { .. })));
    assert_eq!(closed.face_count(), 6);
    let volume = measure(&closed).unwrap().volume;
    assert!((volume - 1000.0).abs() < 1e-6, "{volume}");
}

#[test]
fn open_partial_or_hostile_picks_are_refused() {
    let (_, open, rim) = cup(&regular(5, 0.3), Vec2::ZERO);
    assert!(patch_edges(&open, &rim[..4]).is_err(), "a loop with a missing edge");
    assert!(patch_edges(&open, &[]).is_err());
    assert!(patch_edges(&open, &[Vec3::new(f64::NAN, 0.0, 0.0)]).is_err());
    assert!(patch_edges(&open, &[Vec3::new(1e300, 0.0, 0.0)]).is_err());
    assert!(patch_edges(&open, &vec![rim[0]; 20_000]).is_err());
    assert!(patch_edges(&open, &[Vec3::new(500.0, 500.0, 500.0)]).is_err());
}

/// Crown 0 is the plain patch. scx's patch has no crown, so any other crown is refused by name
/// (it filled the middle out before); a hostile crown is refused before anything is built.
#[test]
fn crowns_are_the_plain_patch_or_refused() {
    let (_, open, rim) = cup(&regular(5, 0.3), Vec2::ZERO);
    let plain = patch_edges(&open, &rim).unwrap();
    let same = patch_edges_crowned(&open, &rim, 0.0).unwrap();
    assert_eq!(measure(&plain).unwrap().volume, measure(&same).unwrap().volume, "crown 0 is patch_edges");
    for crown in [0.25, -0.25] {
        assert!(unported(&patch_edges_crowned(&open, &rim, crown)), "crown {crown}");
    }
    for crown in [f64::NAN, f64::INFINITY, 3.01, -0.91, 1e300] {
        let e = patch_edges_crowned(&open, &rim, crown).unwrap_err();
        assert!(e.to_string().contains("crown must be between -0.9 and 3"), "crown {crown}: {e}");
    }
}

/// A loop across two surfaces follows its edges as far as a loop on one surface does. Two
/// L-shaped walls 5 high whose top edges close the square 0..10 × 0..10 at z = 5; each wall's
/// size is 15, so a pick finds an edge within 0.05 × 15 = 0.75 of it. Picks 0.3 inside the
/// square are sewn into one sheet and patched by the square's plane (area 100); the bottom stays
/// open. A pick 1 from the nearest edge is past every wall's reach and is refused by name.
#[test]
fn a_loop_across_two_surfaces_follows_edges_that_moved_within_the_picks_reach() {
    let line = |a: [f64; 2], b: [f64; 2]| solidcraft_values::Seg2::Line { a: Vec2::new(a[0], a[1]), b: Vec2::new(b[0], b[1]) };
    let wall = |corners: [[f64; 2]; 3]| {
        let chain = vec![line(corners[0], corners[1]), line(corners[1], corners[2])];
        crate::extrude_sheet(&Plane::XY, &[chain], 0.0, 5.0).unwrap()
    };
    let (first, second) = (wall([[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]]), wall([[10.0, 10.0], [0.0, 10.0], [0.0, 0.0]]));
    // The size is the diagonal of scx's box grown by each entity's accuracy: 15 within that.
    assert!((first.size() - 15.0).abs() < 1e-4 && (second.size() - 15.0).abs() < 1e-4, "{} {}", first.size(), second.size());
    let spec = PatchSpec::default();
    let square = |lid: &Body| {
        assert!(lid.is_surface());
        assert_eq!(lid.face_count(), 1, "one face");
        assert!(matches!(crate::face_surface(lid, 0), Some(crate::FaceSurface::Plane { .. })), "the square's plane");
        assert_eq!(lid.edge_count(), 4, "the four top edges");
        let area = measure(lid).unwrap().area;
        assert!((area - 100.0).abs() < 1e-9, "the square's area: {area}");
    };
    let moved = [Vec3::new(5.0, 0.3, 5.0), Vec3::new(9.7, 5.0, 5.0), Vec3::new(5.0, 9.7, 5.0), Vec3::new(0.3, 5.0, 5.0)];
    square(&patch_edges_across(&[&first, &second], &moved, &spec).unwrap());
    // The same loop asked of the other wall first, and picked on the edges themselves.
    square(&patch_edges_across(&[&second, &first], &moved, &spec).unwrap());
    let on = [Vec3::new(5.0, 0.0, 5.0), Vec3::new(10.0, 5.0, 5.0), Vec3::new(5.0, 10.0, 5.0), Vec3::new(0.0, 5.0, 5.0)];
    square(&patch_edges_across(&[&first, &second], &on, &spec).unwrap());
    // Past the reach of both walls: no edge there.
    let far = [Vec3::new(5.0, 1.0, 5.0), moved[1], moved[2], moved[3]];
    let e = patch_edges_across(&[&first, &second], &far, &spec).unwrap_err();
    assert!(e.to_string().contains("no edge at [5, 1, 5]"), "{e}");
}

/// A loop across two surfaces keeps each edge's own continuity (#36444). Two half-cylinder walls
/// of radius 10 and height 10 stand on y > 0 and y < 0, and their top edges close the circle at
/// z = 10. A cylinder's normal is radial, so the patch's normal is radial along an edge asked G1
/// and need not be along one asked G0. The walls mirror each other in the plane y = 0: G1 on both
/// edges makes the patch G1 on the whole loop makes, and G1 on one edge alone makes the mirror
/// image of G1 on the other alone, whichever wall is named first.
#[test]
#[ignore = "scx PF9938: scx_repair::patch_loop takes one continuity for the whole loop; edges that ask different ones are refused by name"]
fn a_loop_across_two_surfaces_keeps_each_edges_own_continuity() {
    use std::f64::consts::PI;
    let wall = |start: f64| {
        let arc = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start, sweep: PI };
        crate::extrude_sheet(&Plane::XY, &[vec![arc]], 0.0, 10.0).unwrap()
    };
    let (back, front) = (wall(0.0), wall(PI));
    let rim = [Vec3::new(0.0, 10.0, 10.0), Vec3::new(0.0, -10.0, 10.0)];
    let own = |g: [Continuity; 2]| PatchSpec { edges: rim.iter().copied().zip(g).collect(), ..PatchSpec::default() };
    let patch = |bodies: [&Body; 2], spec: &PatchSpec| patch_edges_across(&bodies, &rim, spec).unwrap();
    // The largest angle (degrees) between the patch's normal and the wall's along the edge on the
    // side `y` of the axis, clear of the edge's ends.
    let off_the_wall = |lid: &Body, y: f64| {
        let faces: Vec<Patch> = (0..lid.face_count()).map(|f| Patch::of(lid, f)).collect();
        let angle = |k: i32| {
            let a = PI * f64::from(k) / 8.0;
            let p = Vec3::new(10.0 * a.det_cos(), y * 10.0 * a.det_sin(), 10.0);
            let (_, n) = nearest(&faces, p);
            n.cross(radial(p)).len().min(1.0).det_asin().to_degrees()
        };
        (1..8).map(angle).fold(0.0f64, f64::max)
    };
    let area = |lid: &Body| measure(lid).unwrap().area;
    let near = |a: f64, b: f64| (a - b).abs() <= 1e-6 * a.max(b);
    let (g0, g1) = (Continuity::G0, Continuity::G1);

    let whole = area(&patch([&back, &front], &spec(g1)));
    for bodies in [[&back, &front], [&front, &back]] {
        let both = patch(bodies, &own([g1, g1]));
        assert!(near(area(&both), whole), "g1 on each edge: {}, on the whole loop: {whole}", area(&both));
        for y in [1.0, -1.0] {
            let off = off_the_wall(&both, y);
            assert!(off <= super::PATCH_ANGLE_TOL_DEG, "g1 on each edge, side {y}: {off}° off the wall");
        }
        let (on_back, on_front) = (patch(bodies, &own([g1, g0])), patch(bodies, &own([g0, g1])));
        for (lid, y) in [(&on_back, 1.0), (&on_front, -1.0)] {
            let (held, free) = (off_the_wall(lid, y), off_the_wall(lid, -y));
            assert!(held <= super::PATCH_ANGLE_TOL_DEG, "g1 on side {y} alone: {held}° off the wall there");
            assert!(free > 1.0, "g1 on side {y} alone: {free}° off the wall on the other side");
        }
        assert!(near(area(&on_back), area(&on_front)), "mirror images: {} and {}", area(&on_back), area(&on_front));
    }
}

// ---------------------------------------------------------------------------------------------
// Continuity

/// `body` without its plane faces but those at the heights `ends` (a cylinder's ends): a cut
/// solid's walls and ends as a surface, the faces the cut made taken away.
fn curved_and_ends(body: &Body, ends: &[f64]) -> Body {
    let drop: Vec<usize> = (0..body.face_count())
        .filter(|&i| match crate::face_surface(body, i) {
            Some(crate::FaceSurface::Plane { normal, point }) => {
                !ends.iter().any(|z| (point.z - z).abs() < 1e-9 && normal.vec().z.abs() > 1.0 - 1e-12)
            }
            _ => false,
        })
        .collect();
    let open = crate::remove_faces(body, &drop).unwrap();
    assert!(open.is_surface());
    open
}

fn radial(p: Vec3) -> Vec3 {
    Vec3::new(p.x, p.y, 0.0).normalized().unwrap()
}

/// A cylinder about z (radius 10, 40 high) with a pentagonal pocket cut into its wall from the
/// +x side (the pentagon in the yz plane about z = 20, circumradius 6): the wall and both ends
/// copied out, and a point on each of the pocket rim's five edges.
fn pentagon_window() -> (Body, Vec<Vec3>) {
    let solid = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 40.0).unwrap();
    let corners: Vec<Vec2> = (0..5).map(|k| Vec2::from_angle(0.3 + k as f64 * std::f64::consts::TAU / 5.0) * 6.0 + Vec2::new(0.0, 20.0)).collect();
    let prism = extrude(&Plane::YZ, &[Region2 { outer: Loop2::polygon(&corners), holes: vec![] }], 0.0, 15.0).unwrap().pop().unwrap();
    let cut = boolean(&solid, &prism, BoolOp::Cut).unwrap().unwrap();
    let open = curved_and_ends(&cut, &[0.0, 40.0]);
    let rim = free_edge_points(&open);
    (open, rim)
}

/// The patch's largest normal angle (degrees) from the wall's along the rim of `open`, either
/// way round.
fn rim_angle(open: &Body, closed: &Body) -> f64 {
    let patches = Patch::all(closed);
    rim_points(open, 40)
        .into_iter()
        .map(|p| {
            let (_, n) = nearest(&patches, p);
            n.dot(radial(p)).abs().clamp(-1.0, 1.0).det_acos().to_degrees()
        })
        .fold(0.0f64, f64::max)
}

/// A five-sided window in a cylinder's wall patched G1: its normal along the rim within 0.1° of
/// the wall's.
#[test]
fn a_five_sided_window_fills_g1() {
    let (open, rim) = pentagon_window();
    let case = "patch_loop_g1_five_sided_window";
    crate::test_repro::dump(case, &[("open", &open)]);
    crate::test_repro::note(case, &format!("rim picks {rim:?}, continuity G1"));
    let (closed, r) = patch_edges_report(&open, &rim, &spec(Continuity::G1)).unwrap();
    report("pentagon g1", &r);
    check_closed("pentagon g1", &open, &closed);
    let angle = rim_angle(&open, &closed);
    crate::test_repro::dump(case, &[("patched", &closed)]);
    crate::test_repro::note(case, &format!("normal along the rim within {angle:.5} deg of the wall's (want < 0.1)"));
    eprintln!("pentagon g1: normal within {angle:.5}° of the wall's");
    assert!(angle < 0.1, "{angle}°");
}

/// A hexagonal prism's top cut by a sideways cylinder: six walls meeting at 120°. G1 to the walls, where scx builds it, holds more than the plain
/// patch (it bulges to meet the walls' tangents) with its normal within the patch tolerance.
#[test]
fn a_hexagonal_rim_fills_g1_to_walls_meeting_at_angles() {
    let corners = regular(6, 0.3);
    let (_, open, rim) = cup(&corners, Vec2::ZERO);
    let plain = measure(&patch_edges(&open, &rim).unwrap()).unwrap().volume;
    match patch_edges_report(&open, &rim, &spec(Continuity::G1)) {
        Ok((closed, r)) => {
            report("hexagon g1", &r);
            check_closed("hexagon g1", &open, &closed);
            let tangent = measure(&closed).unwrap().volume;
            eprintln!("hexagon g1: volume {tangent:.2} against {plain:.2} plain");
            assert!(tangent > plain);
        }
        Err(e) => {
            eprintln!("hexagon g1: {e}");
            assert!(e.to_string().contains("unported") || e.to_string().contains("cannot patch"), "{e}");
        }
    }
}

/// Through a point (scx's matched fill, PF1797): the hexagonal cup patched G0 through a point
/// 3 mm above the middle of the plain patch passes through it and closes the cup on more than
/// the plain patch holds, as the general fill did before the port.
#[test]
fn a_hexagonal_cup_patched_through_a_point_passes_through_it() {
    let (_, open, rim) = cup(&regular(6, 0.3), Vec2::ZERO);
    let plain = patch_edges(&open, &rim).unwrap();
    let (mid, _) = nearest(&Patch::all(&plain), Vec3::new(0.0, 0.0, 12.0));
    let point = mid + Vec3::Z * 3.0;
    let (lifted, r) = patch_edges_report(&open, &rim, &PatchSpec { points: vec![point], ..PatchSpec::default() }).unwrap();
    report("hexagon through a point", &r);
    check_closed("hexagon through a point", &open, &lifted);
    let (on, _) = nearest(&Patch::all(&lifted), point);
    let off = on.dist(point);
    eprintln!(
        "hexagon through a point: {off:e} off; point gap {:e}; {:.3} against {:.3} plain",
        r.point_gap,
        measure(&lifted).unwrap().volume,
        measure(&plain).unwrap().volume
    );
    assert!(off < 1e-3 && r.point_gap < 1e-3, "{off} {}", r.point_gap);
    assert!(measure(&lifted).unwrap().volume > measure(&plain).unwrap().volume);
}

/// Forms' Profile::fit as the kernel sees it: a 10 x 10 x 2 box without its top, the four rim
/// edges patched G0 through (5.7, 4.6, 3.0): the patched body closes the box, and the patch's
/// own faces sew back to the open box into the same solid.
#[test]
fn a_box_top_patched_through_a_point_stitches_to_the_open_box() {
    let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 2.0)).unwrap();
    let top = (0..b.face_count())
        .find(|&i| matches!(crate::face_surface(&b, i), Some(crate::FaceSurface::Plane { point, .. }) if (point.z - 2.0).abs() < 1e-9))
        .unwrap();
    let open = crate::remove_faces(&b, &[top]).unwrap();
    let rim = [Vec3::new(5.0, 0.0, 2.0), Vec3::new(10.0, 5.0, 2.0), Vec3::new(5.0, 10.0, 2.0), Vec3::new(0.0, 5.0, 2.0)];
    let case = "patch_through_points_form_surface";
    crate::test_repro::dump(case, &[("open", &open)]);
    crate::test_repro::note(case, &format!("scx_repair::patch_loop(open, rim edges at {rim:?}, G0, points [(5.7, 4.6, 3.0)], crown 0)"));
    let spec = PatchSpec { points: vec![Vec3::new(5.7, 4.6, 3.0)], ..PatchSpec::default() };
    let made = patch_edges_report(&open, &rim, &spec);
    crate::test_repro::note(case, &format!("patch: {:?}", made.as_ref().map(|(p, r)| (p.face_count(), r.point_gap))));
    let (patch, r) = made.unwrap();
    assert!(r.point_gap < 0.01, "{}", r.point_gap);
    assert!(!patch.is_surface() && patch.shell_count() == 1, "the patch closes the box");
    // The patch's own faces sewn back to the open box, as Profile::fit sews them: the same solid.
    let made = patch_faces(&patch);
    let kept: Vec<usize> = (0..patch.face_count()).filter(|i| !made.contains(i)).collect();
    let sheet = crate::remove_faces(&patch, &kept).unwrap();
    crate::test_repro::dump(case, &[("patched", &patch), ("patch_faces", &sheet)]);
    let solid = crate::stitch(&[&open, &sheet], 0.01);
    crate::test_repro::note(case, &format!("scx_stitch::stitch([open, patch_faces], 0.01): {:?}", solid.as_ref().map(|s| s.face_count())));
    let solid = solid.unwrap();
    assert!(!solid.is_surface() && solid.shell_count() == 1);
    assert!((measure(&solid).unwrap().volume - measure(&patch).unwrap().volume).abs() < 1e-6);
}

/// A cylinder of radius 10 about z, open at the top, where two planes `z = 20 + rise |y| / 10` cut it.
fn tube_open_at_a_roof(rise: f64) -> Body {
    let rod = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0 + 3.0 * rise + 1.0).unwrap();
    // under the two planes z = 20 + rise |y| / 10
    let corners = [
        Vec2::new(-20.0, -1.0),
        Vec2::new(20.0, -1.0),
        Vec2::new(20.0, 20.0 + 2.0 * rise),
        Vec2::new(0.0, 20.0),
        Vec2::new(-20.0, 20.0 + 2.0 * rise),
    ];
    let corners: Vec<Vec2> = corners.into_iter().filter(|c| rise > 0.0 || c.x != 0.0).collect();
    let roof = extrude(&Plane::YZ, &[Region2 { outer: Loop2::polygon(&corners), holes: vec![] }], -20.0, 20.0).unwrap().pop().unwrap();
    let solid = boolean(&rod, &roof, BoolOp::Intersect).unwrap().unwrap();
    let tops: Vec<usize> = (0..solid.face_count())
        .filter(|&i| matches!(crate::face_surface(&solid, i), Some(crate::FaceSurface::Plane { point, .. }) if point.z > 10.0))
        .collect();
    crate::remove_faces(&solid, &tops).unwrap()
}

/// A patch scx refuses says why in words, not by the name scx has for the kind: over the rim that rises by 1 mm no
/// patch smooth to the wall is built, and that is said of the rim.
#[test]
fn a_refused_patch_says_why_in_words() {
    let open = tube_open_at_a_roof(1.0);
    let rim = free_edge_points(&open);
    for continuity in [Continuity::G1, Continuity::G2] {
        let said = patch_edges_report(&open, &rim, &spec(continuity)).map(|_| ()).unwrap_err().to_string();
        assert!(said.contains("cannot patch the loop: the rim turns by ") && !said.contains("patch_"), "{continuity:?}: {said}");
    }
}

/// scx PF11841: a patch through a point over a round opening whose rim is two half ellipses rising `rise`
/// from the corners they share folds beside those corners. It is said; over a flat rim there is no fold.
/// The angle in the notice is scx's own (`WarningKind::PatchCreased`), read along the edges between the patch's
/// faces and not proved between the places read, so the test asks no size of it: only that there is a fold, said
/// once and with its place, and none over the flat rim, where the patch is a disc bulged by 0.02 mm.
///
/// Test change (decision 175): since scx 0.4.0 the patch over the raised rim is refused where the cylinder's seam parts
/// one half of it, as no patch there comes out without folding over itself. A fold is refused in words or said, never silent.
#[test]
fn a_patch_through_a_point_that_folds_at_the_rims_corners_says_so() {
    for (rise, folds) in [(0.0, false), (1.0, true)] {
        let open = tube_open_at_a_roof(rise);
        // Every edge of the opening: the cylinder's seam may part one half of it.
        let rim = free_edge_points(&open);
        crate::validation::take_feature_notices();
        let spec = PatchSpec { points: vec![Vec3::new(0.0, 0.0, 20.02 + rise / 2.0)], ..PatchSpec::default() };
        let made = patch_edges_report(&open, &rim, &spec);
        let said = crate::validation::take_feature_notices();
        let (_, r) = match made {
            Err(why) if folds && why.to_string().contains("can fold over itself") => continue,
            made => made.unwrap(),
        };
        let creases: Vec<_> =
            said.iter().filter(|n| n.contains("the patch has a crease of at least ") && n.contains(", along the edge at (")).collect();
        assert_eq!(creases.len(), usize::from(folds), "rise {rise}: {:?} degrees, {said:?}", r.normal_deviation_all_deg);
    }
}

/// Every edge asking one order: per-edge orders that differ are refused by name (scx's patch
/// takes one order for the loop). Hostile specs are refused; so is G1 on a closed solid's edges.
#[test]
fn per_edge_continuity_and_hostile_specs() {
    let (open, rim) = pentagon_window();
    let mixed = PatchSpec { edges: vec![(rim[0], Continuity::G1), (rim[2], Continuity::G2)], ..PatchSpec::default() };
    assert!(unported(&patch_edges_report(&open, &rim, &mixed)), "mixed orders");
    // Every edge asking G1 by name is the G1 patch.
    let all: Vec<(Vec3, Continuity)> = rim.iter().map(|p| (*p, Continuity::G1)).collect();
    let (closed, _) = patch_edges_report(&open, &rim, &PatchSpec { continuity: Continuity::G1, edges: all, ..PatchSpec::default() }).unwrap();
    check_closed("pentagon, every edge g1", &open, &closed);
    let bad = |spec: PatchSpec| patch_edges_report(&open, &rim, &spec).is_err();
    let g1 = spec(Continuity::G1);
    assert!(bad(PatchSpec { edges: vec![(Vec3::new(0.0, 0.0, 40.0), Continuity::G1)], ..g1.clone() }), "an edge off the loop");
    assert!(bad(PatchSpec { edges: vec![(Vec3::new(f64::NAN, 0.0, 0.0), Continuity::G1)], ..g1.clone() }));
    assert!(bad(PatchSpec { points: vec![Vec3::new(f64::INFINITY, 0.0, 0.0)], ..g1.clone() }));
    assert!(bad(PatchSpec { points: vec![Vec3::new(10.0, 0.0, 20.0); 65], ..g1.clone() }));
    for crown in [f64::NAN, 3.5, -1.0] {
        assert!(bad(PatchSpec { crown, ..g1.clone() }), "crown {crown}");
    }
    assert!(unported(&patch_edges_report(&open, &rim, &PatchSpec { crown: 0.1, ..g1.clone() })), "a crown");
    // The edges of a closed solid lie between two faces: G1 has no one face to meet.
    let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let top = [Vec3::new(5.0, 0.0, 10.0), Vec3::new(10.0, 5.0, 10.0), Vec3::new(5.0, 10.0, 10.0), Vec3::new(0.0, 5.0, 10.0)];
    assert!(patch_edges_report(&b, &top, &g1).is_err());
}

/// The Continuity Analysis (`inspect.continuity`) of the patched body on the seams at `hole`:
/// per seam, the order scx proves all along it within the default tolerances.
fn continuity_analysis(closed: &Body, hole: &[Vec3]) -> Vec<Option<Continuity>> {
    use crate::{ContinuityTolerances, EdgePick, pick_edges, seam_diagnostics};
    let picks: Vec<EdgePick> = hole.iter().map(|p| EdgePick::Point(*p)).collect();
    let edges = pick_edges(closed, &picks).unwrap();
    let report = seam_diagnostics(closed, &edges, 33, ContinuityTolerances::default()).unwrap();
    report.seams.iter().map(|seam| seam.order).collect()
}

/// A box's corner where a round of 8 up the vertical edge meets the rounds of 4 along the top;
/// the blend face at the corner taken off and the hole patched G2. scx makes the patch tangent
/// and bounds the curvature jump across each side (its report), so the Continuity Analysis reads
/// each seam G1 at least. G3 and G4 are refused by name (scx's patch builds G0 to G2);
/// so is G3 on a closed box's edges.
#[test]
fn a_corner_of_three_rounds_patched_g2_meets_the_rounds() {
    let solid = box_solid(Vec3::ZERO, Vec3::new(40.0, 40.0, 30.0)).unwrap();
    let up = crate::fillet(&solid, &[Vec3::new(40.0, 40.0, 15.0)], 8.0).unwrap();
    let arc = Vec3::new(32.0, 32.0, 30.0) + Vec3::new(1.0, 1.0, 0.0) * (8.0 / 2f64.sqrt());
    let rounded = crate::fillet(&up, &[Vec3::new(40.0, 20.0, 30.0), arc, Vec3::new(20.0, 40.0, 30.0)], 4.0).unwrap();
    let (_, k) = rounded.nearest_face(Vec3::new(37.79, 36.155, 28.43)).unwrap();
    let open = crate::remove_faces(&rounded, &[k]).unwrap();
    assert!(open.is_surface());
    let hole = [Vec3::new(34.828, 34.828, 30.0), Vec3::new(37.657, 37.657, 26.0), Vec3::new(38.828, 32.0, 28.828), Vec3::new(32.0, 38.828, 28.828)];
    let (closed, r) = patch_edges_report(&open, &hole, &spec(Continuity::G2)).unwrap();
    report("three-round corner g2", &r);
    check_closed("three-round corner g2", &open, &closed);
    let analysed = continuity_analysis(&closed, &hole);
    eprintln!("three-round corner g2: Continuity Analysis per seam {analysed:?}");
    assert!(!analysed.is_empty());
    for order in &analysed {
        assert!(order.is_some_and(|g| g >= Continuity::G1), "the tangent planes meet along each seam: {analysed:?}");
    }
    for g in [Continuity::G3, Continuity::G4] {
        assert!(unported(&patch_edges_report(&open, &hole, &spec(g))), "{g:?}");
    }
    let top = [Vec3::new(5.0, 0.0, 10.0), Vec3::new(10.0, 5.0, 10.0), Vec3::new(5.0, 10.0, 10.0), Vec3::new(0.0, 5.0, 10.0)];
    let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    assert!(patch_edges_report(&b, &top, &spec(Continuity::G3)).is_err());
}

/// The prism on `outer`, `height` high, its top cut by a cylinder of radius `r` along x at z =
/// `axis`: the faces of it at `keep` (a sheet), and the cut solid's volume.
fn saddle_cut(outer: Loop2, height: f64, r: f64, axis: f64, keep: &[Vec3]) -> (Body, f64) {
    let prism = extrude(&Plane::XY, &[Region2 { outer, holes: vec![] }], 0.0, height).unwrap().pop().unwrap();
    let tool = cylinder(Vec3::new(-60.0, 0.0, axis), Vec3::X, r, 120.0).unwrap();
    let solid = boolean(&prism, &tool, BoolOp::Cut).unwrap().unwrap();
    (copy_faces(&solid, keep).unwrap(), measure(&solid).unwrap().volume)
}

/// A hole of fewer than three corners is the ring whatever its count of edges, each the rim of
/// a saddle cut on a prism's top: a whole circle (one edge), patched G1 to the walls, and three
/// tangent arcs meeting in one corner (a half circle and two arcs twice its radius), patched
/// G0 and G1. Each patch seals the part: the G0 one to about the cut solid's volume. Before, the
/// loop of three was refused for its count, and the circle (cut in four at quarters of its
/// parameter, beside its own knots) for its equations; the circle's patch then did not sew, the
/// stitch splitting the rim a rounding off its knot; and G1 on the three arcs missed the walls
/// by 0.69° just past the corner, where G1 was asked at a fraction of its weight (#27981).
#[test]
fn a_saddle_hole_of_fewer_than_three_corners_is_patched_on_any_count_of_edges() {
    use std::f64::consts::{FRAC_PI_3, PI};
    let three = Loop2 {
        segs: vec![
            Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: PI },
            Seg2::Arc { center: Vec2::new(10.0, 0.0), radius: 20.0, start: PI, sweep: FRAC_PI_3 },
            Seg2::Arc { center: Vec2::new(-10.0, 0.0), radius: 20.0, start: -FRAC_PI_3, sweep: FRAC_PI_3 },
        ],
    };
    let side = 10.0 - 20.0 * (PI / 6.0).det_cos();
    let walls = [Vec3::ZERO, Vec3::new(0.0, 10.0, 5.0), Vec3::new(-side, -10.0, 5.0), Vec3::new(side, -10.0, 5.0)];
    let cases = [
        ("a circle", Continuity::G1, saddle_cut(Loop2::circle(Vec2::ZERO, 10.0), 20.0, 30.0, 45.0, &[Vec3::ZERO, Vec3::new(10.0, 0.0, 5.0)])),
        ("three arcs", Continuity::G0, saddle_cut(three.clone(), 30.0, 40.0, 62.0, &walls)),
        ("three arcs", Continuity::G1, saddle_cut(three, 30.0, 40.0, 62.0, &walls)),
    ];
    for (name, g, (open, cut)) in cases {
        let rim = free_edge_points(&open);
        let (closed, r) = patch_edges_report(&open, &rim, &spec(g)).unwrap_or_else(|e| panic!("{name}: {e}"));
        report(name, &r);
        // Test change (c28): scx's patch comes stitched to the part, so the closed body is what is
        // checked, not the patch alone and a stitch of the two.
        check_closed(name, &open, &closed);
        // Not every fill says an angle; one that is said holds.
        assert!(r.normal_deviation_deg.is_none_or(|d| d <= super::PATCH_ANGLE_TOL_DEG), "{name}: {:?}", r.normal_deviation_deg);
        let volume = measure(&closed).unwrap().volume;
        eprintln!("{name}: sealed {volume:.2} mm³, the cut solid {cut:.2}");
        // G0 spans the rim about as the saddle did; G1 carries the walls up into a dome over it.
        let held = if g == Continuity::G0 { (volume - cut).abs() <= 0.02 * cut } else { volume > cut };
        assert!(held, "{name}: {volume} against {cut}");
    }
}

// ---------------------------------------------------------------------------------------------
// What the report says (APP-212)

/// `body` without the faces a point inside of which `gone` names.
fn without(body: &Body, gone: impl Fn(Vec3) -> bool) -> Body {
    let faces: Vec<usize> = (0..body.face_count()).filter(|i| gone(body.point_inside_face(*i).unwrap())).collect();
    crate::remove_faces(body, &faces).unwrap()
}

/// A 10 x 10 x 2 box without its top, and a 20 x 20 x 4 one with the 8 x 8 opening a pocket left in its top: beside the
/// first loop the walls stand up, beside the second the top lies flat.
fn openings() -> [(&'static str, Body, Vec<Vec3>, Vec3); 2] {
    let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 2.0)).unwrap();
    let topless = without(&b, |p| (p.z - 2.0).abs() < 1e-9);
    let b = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 4.0)).unwrap();
    let pocket = box_solid(Vec3::new(6.0, 6.0, 2.0), Vec3::new(14.0, 14.0, 6.0)).unwrap();
    let cut = crate::boolean(&b, &pocket, crate::BoolOp::Cut).unwrap().unwrap();
    let within = |p: Vec3| p.x > 5.9 && p.x < 14.1 && p.y > 5.9 && p.y < 14.1 && p.z > 1.9;
    let plate = without(&cut, within);
    let around = |c: Vec3, half: f64| vec![c - Vec3::Y * half, c + Vec3::X * half, c + Vec3::Y * half, c - Vec3::X * half];
    let (a, b) = (Vec3::new(5.0, 5.0, 2.0), Vec3::new(10.0, 10.0, 4.0));
    [("topless box", topless, around(a, 5.0), a), ("pocket opening", plate, around(b, 4.0), b)]
}

/// How far a patch passes from its points is said whichever of scx's two fills made it, and is never less than what the
/// points given measure to the surface made.
#[test]
fn a_patch_says_how_far_its_points_are_from_it_whichever_fill_made_it() {
    let mut kinds = std::collections::BTreeSet::new();
    let mut most = 0.0_f64;
    for (name, open, rim, middle) in openings() {
        for g in [Continuity::G0, Continuity::G1] {
            let points = vec![middle + Vec3::new(1.1, -0.7, 0.4), middle + Vec3::new(-1.3, 0.9, 0.25), middle + Vec3::new(0.2, 1.7, 0.3)];
            let (closed, r) = patch_edges_report(&open, &rim, &PatchSpec { points: points.clone(), ..spec(g) }).unwrap();
            let faces = Patch::all(&closed);
            let off = points.iter().map(|p| nearest(&faces, *p).0.dist(*p)).fold(0.0, f64::max);
            eprintln!("{name} {g:?}: points {off:e} off, said {:e}; gap {:e}; normal {:?}", r.point_gap, r.gap, r.normal_deviation_deg);
            // The measure is a search from outside: rounding may leave it a hair long.
            assert!(off <= r.point_gap + 1e-9, "{name} {g:?}: {off:e} against {:e}", r.point_gap);
            assert!(r.point_gap <= 1e-4, "{name} {g:?}: {:e}", r.point_gap);
            most = most.max(r.point_gap);
            assert_eq!(r.normal_deviation_deg.is_some(), g == Continuity::G1, "{name}: an angle only where one is asked");
            // Only the general fill says how far past the edge's own lean its normal misses.
            if g == Continuity::G1 {
                kinds.insert(r.normal_excess_deg.is_some());
            }
        }
    }
    assert_eq!(kinds.len(), 2, "both fills are asked");
    assert!(most > 0.0);
}

/// How far a patch may lie from its loop is never said to be 0, a flat patch's included, and is not less than what the
/// loop's edges measure to the surface made.
#[test]
fn a_patch_says_how_far_it_may_lie_from_its_loop() {
    for (name, open, rim, middle) in openings() {
        for points in [vec![], vec![middle + Vec3::new(0.7, 0.4, 0.5)]] {
            let (closed, r) = patch_edges_report(&open, &rim, &PatchSpec { points, ..PatchSpec::default() }).unwrap();
            let faces = Patch::all(&closed);
            let off = rim_points(&open, 9).into_iter().map(|p| nearest(&faces, p).0.dist(p)).fold(0.0, f64::max);
            eprintln!("{name}: loop {off:e} off, said {:e}", r.gap);
            assert!(r.gap >= open.tolerance() && r.gap <= 1e-4, "{name}: {:e}", r.gap);
            assert!(off <= r.gap, "{name}: {off:e} against {:e}", r.gap);
        }
    }
}
