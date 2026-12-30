//! #2403 (carried over from tangency-labs/smlib#94; the generic blend, hub #2243): a tangent
//! chain run over an earlier round's end curve, where that round has the chain's radius.
//!
//! The part is SolidCraft #851's knife-edge plate (capi `knife_edge_arc_part`): a 41 1/6 x 21
//! plate and the corner a circle of radius 21 about (62 1/6, -21) leaves, 10 high. At its front
//! corner (41 1/6, -21, 10) three edges meet: the top front edge, the top edge of the concave
//! R21 arc wall and the front upright at the arc. SolidCraft's rig rounds them R2 one fillet at a
//! time, each with its tangent chain (SolidCraft's `tangent_chain` default):
//! - `851-fillet-arc-then-top-front`: the arc's top edge, then the top front edge with the arc
//!   round's end curve on the front face and the upright under it;
//! - `851-fillet-top-front-then-upright`: the top front edge, then the upright with the first
//!   round's end curve on the wall and the arc's top edge.
//!
//! Along the end curve the second round's supports are the front face (or the wall) and the
//! earlier round. That round has the ball's radius, so its offset towards the ball is its own
//! spine (the arc round's centre circle, the top front round's axis): the new spine meets it
//! in one point, and the piece along the end curve is the ball about that point, the ball the
//! three faces front, top and wall touch: `C = (62 1/6 - sqrt(23^2 - 2^2), -19, 8)`. Both
//! orders end on the shape the three edges rounded together give (the fork's capi
//! `ball_knife_edge_arc_corner`): the corner face that ball's triangle between its contacts
//! with the three faces, G1 to the three rounds, and the same volume. SolidCraft's
//! expected.json gives that volume as 9524.342896 to its grid's 5e-3 (the capi's check).
//!
//! Before the fix both orders failed with status 1001: the round along the end curve was
//! traced, and its offsets meet in one point only. The end curve where the earlier round ends
//! on a plane square to its axis (the top front round's end arc on the left face, rig case
//! `851-fillet-top-front-then-front-left-upright`) already built, as the round about that axis
//! whose tube-centre radius is 0; it is unchanged.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test helpers

use std::f64::consts::PI;

use solidcore::blend::fillet_executive::session::FilletSession;
use solidcore::blend::fillet_solver::p1::FilletSurfaceGeneratorType;
use solidcore::boolean::api_brep::{boolean_difference, boolean_union};
use solidcore::geom::attribute::{AttributeStore, ObjectKey};
use solidcore::geom::global_solver::SolverOperation;
use solidcore::kernel::UpstreamFixes;
use solidcore::mass::integrator::properties::{brep_volume, PropertyAttributes};
use solidcore::math::{det, Point2, Point3, BIG_DOUBLE};
use solidcore::nurbs::knots::Side;
use solidcore::primitive::api_primitives::{create_box, create_cylinder};
use solidcore::query::api_queries::{get_edges, get_faces};
use solidcore::topology::brep::p2::is_manifold_solid;
use solidcore::topology::brep::p5::{stitch_and_orient, StitchAndOrientOptions};
use solidcore::topology::brep::validation::{check_brep, CheckLevel};
use solidcore::topology::edgeuse::p1 as eu1;
use solidcore::topology::face::p2 as face2;
use solidcore::topology::topology_traverser::face_edges;
use solidcore::topology::{edge, EdgeId, FaceId};
use solidcore::{Brep, Kernel};

const TIP: f64 = 62.0 + 1.0 / 6.0;
const WALL: f64 = 21.0;
const RAD: f64 = 2.0;

/// SolidCraft's expected.json volume of the three edges rounded R2 together, to its grid's
/// 5e-3 (the fork's capi `scenario_three_edges_at_the_knife_edge_arc_corner`).
const SOLIDCRAFT_VOLUME: f64 = 9524.342896;

/// Every fix.
fn kernel() -> Kernel {
    let mut k = Kernel::default();
    let mut f = UpstreamFixes::default();
    for &name in UpstreamFixes::NAMES {
        *f.flag_mut(name).unwrap() = true;
    }
    k.fixes = f;
    k
}

/// capi `knife_edge_arc_part`: the plate joined to the corner box less the wall's cylinder.
fn part(k: &mut Kernel) -> Brep {
    let x0 = TIP - WALL;
    let plate = create_box(k, Point3::new(0.0, -WALL, 0.0), x0, WALL, 10.0).unwrap();
    let corner = create_box(k, Point3::new(x0, -WALL, 0.0), WALL, WALL, 10.0).unwrap();
    let disc = create_cylinder(k, Point3::new(TIP, -WALL, 0.0), WALL, 10.0).unwrap();
    let corner = boolean_difference(k, corner, disc).unwrap();
    boolean_union(k, plate, corner).unwrap()
}

fn pick(k: &Kernel, b: &Brep, at: [f64; 3]) -> EdgeId {
    let p = Point3::new(at[0], at[1], at[2]);
    let mut best: Option<(EdgeId, f64)> = None;
    for e in get_edges(b).unwrap() {
        let Some(c) = edge::curve(b, e).unwrap() else {
            continue;
        };
        let ivl = edge::interval(b, e).unwrap();
        let d = c
            .drop_point(
                k,
                &ivl,
                p,
                None,
                BIG_DOUBLE,
                None,
                SolverOperation::Minimize,
            )
            .unwrap();
        if d.success && d.distance < 0.05 && best.is_none_or(|(_, bd)| d.distance < bd) {
            best = Some((e, d.distance));
        }
    }
    best.unwrap_or_else(|| panic!("no edge at {at:?}")).0
}

/// Rounds the edges at `at` R2 together (one fillet), or the executive's error.
fn round(k: &mut Kernel, b: &mut Brep, at: &[[f64; 3]]) -> Result<(), (i32, String)> {
    let edges: Vec<EdgeId> = at.iter().map(|&p| pick(k, b, p)).collect();
    let xs = vec![FilletSurfaceGeneratorType::Circular; edges.len()];
    let radii = vec![RAD; edges.len()];
    {
        let mut s = FilletSession::new(k, b).unwrap();
        s.prepare_per_edge_constant_radius(k, &edges, &radii, &xs, 1, 1.0)
            .unwrap();
        if s.do_fillet(k).is_err() {
            let info = s.error_info();
            return Err((info.code, info.comment.clone()));
        }
    }
    stitch_and_orient(k, b, &StitchAndOrientOptions::default()).unwrap();
    Ok(())
}

fn volume(k: &Kernel, b: &mut Brep) -> f64 {
    let store = AttributeStore::default();
    let attrs = PropertyAttributes {
        store: &store,
        key_of: &|_| ObjectKey(0),
    };
    brep_volume(k, b, 1e-11, &attrs).unwrap()
}

// the edges, by a point on each
const TOP_FRONT: [f64; 3] = [20.0, -21.0, 10.0];
const ARC_TOP: [f64; 3] = [47.3174, -6.1508, 10.0];
const UPRIGHT: [f64; 3] = [41.1667, -21.0, 5.0];
const LEFT_UPRIGHT: [f64; 3] = [0.0, -21.0, 5.0];
const LEFT_TOP: [f64; 3] = [0.0, -10.0, 10.0];

/// The arc round's end curve on the front face: its section in the plane y = -21 through
/// the wall's axis, the circle of radius 2 about (TIP - 23, -21, 8), at 45 degrees.
fn arc_round_end_curve() -> [f64; 3] {
    let h = RAD / 2.0f64.sqrt();
    [TIP - 23.0 + h, -21.0, 8.0 + h]
}

/// The top front round's end curve on the wall (its cylinder about y = -19, z = 8 met by the
/// wall rho = 21), at 45 degrees round its axis.
fn top_front_round_end_curve() -> [f64; 3] {
    let h = RAD / 2.0f64.sqrt();
    let (y, z) = (-19.0 - h, 8.0 + h);
    [TIP - (WALL * WALL - (y + 21.0) * (y + 21.0)).sqrt(), y, z]
}

/// The top front round's end arc on the left face x = 0, at 45 degrees.
fn top_front_round_end_arc() -> [f64; 3] {
    let h = RAD / 2.0f64.sqrt();
    [0.0, -19.0 - h, 8.0 + h]
}

/// The ball the front, the top and the wall touch (the offsets y = -19, z = 8 and rho = 23
/// about the wall's axis), and its contacts with them: the corner's three vertices.
fn arc_corner_ball() -> (Point3, [Point3; 3]) {
    let cx = TIP - (23.0f64 * 23.0 - RAD * RAD).sqrt();
    let k = WALL / 23.0;
    (
        Point3::new(cx, -19.0, 8.0),
        [
            Point3::new(cx, -19.0, 10.0),
            Point3::new(cx, -21.0, 8.0),
            Point3::new(TIP + (cx - TIP) * k, -21.0 + RAD * k, 8.0),
        ],
    )
}

/// The faces of `b` whose vertices are the three points `v` (within 1e-9).
fn corner_faces(b: &Brep, v: &[Point3; 3]) -> Vec<FaceId> {
    let mut out = Vec::new();
    for f in get_faces(b).unwrap() {
        let mut pts: Vec<Point3> = Vec::new();
        for e in face_edges(b, f).unwrap() {
            let v0 = edge::vertex(b, e).unwrap();
            let v1 = edge::other_vertex(b, e, v0).unwrap();
            for vv in [v0, v1].into_iter().flatten() {
                let p = b.vertex(vv).unwrap().point;
                if !pts.iter().any(|q| q.distance(p) <= 1e-9) {
                    pts.push(p);
                }
            }
        }
        if pts.len() == 3 && v.iter().all(|w| pts.iter().any(|p| p.distance(*w) <= 1e-9)) {
            out.push(f);
        }
    }
    out
}

/// What the corner face of `b` (the one face whose vertices are `v`) is: the worst distance
/// from the sphere about `c` of radius 2 of its surface (sampled 17 x 17 over its natural
/// domain) and of its edges, and the worst sine of the angle between that sphere's normal and
/// the normal of the face across each of its edges (sampled along that face's UV trim curve):
/// G1 where it is at rounding.
fn corner_face(k: &Kernel, b: &Brep, c: Point3, v: &[Point3; 3]) -> (f64, f64, f64) {
    let faces = corner_faces(b, v);
    assert_eq!(
        faces.len(),
        1,
        "one corner face with the ball's three contacts"
    );
    let f = faces[0];
    let s = face2::surface(b, f).unwrap().unwrap();
    let dom = s.natural_uv_domain_with_nurb(k).unwrap();
    let mut surf_off = 0.0f64;
    for i in 0..=16 {
        for j in 0..=16 {
            let uv = dom.evaluate(f64::from(i) / 16.0, f64::from(j) / 16.0);
            let p = s.evaluate_point(k, uv).unwrap();
            surf_off = surf_off.max(((p - c).length() - RAD).abs());
        }
    }
    let (mut edge_off, mut g1_off) = (0.0f64, 0.0f64);
    for e in face_edges(b, f).unwrap() {
        let curve = edge::curve(b, e).unwrap().unwrap();
        let ivl = edge::interval(b, e).unwrap();
        for t in 0..=32 {
            let p = curve
                .evaluate_point(k, ivl.min() + (ivl.max() - ivl.min()) * f64::from(t) / 32.0)
                .unwrap();
            edge_off = edge_off.max(((p - c).length() - RAD).abs());
        }
        for eu in edge::edgeuses(b, e, None, None).unwrap() {
            let Some(other) = eu1::face(b, eu).unwrap() else {
                continue;
            };
            if other == f {
                continue;
            }
            let os = face2::surface(b, other).unwrap().unwrap();
            let uv = eu1::uv_trim_curve(b, eu).unwrap().0.unwrap().clone();
            let ui = uv.natural_interval();
            for t in 1..32 {
                let w = uv
                    .evaluate_point(k, ui.evaluate(f64::from(t) / 32.0))
                    .unwrap();
                let at = Point2::new(w.x, w.y);
                let q = os.evaluate_point(k, at).unwrap();
                let n = os
                    .evaluate_normal(k, at, Side::Right, Side::Right)
                    .unwrap()
                    .unitize()
                    .unwrap();
                let radial = (q - c).unitize().unwrap();
                g1_off = g1_off.max(n.cross(radial).length());
            }
        }
    }
    (surf_off, edge_off, g1_off)
}

/// The rounded part's soundness, face count, volume and its arc corner's face.
fn assert_arc_corner_ball(name: &str, k: &mut Kernel, b: &mut Brep) -> f64 {
    let v = volume(k, b);
    let lines = check_brep(k, b, CheckLevel::Level2).unwrap().lines();
    let (c, contacts) = arc_corner_ball();
    let (surf, edges, g1) = corner_face(k, b, c, &contacts);
    let faces = get_faces(b).unwrap().len();
    eprintln!(
        "{name}: volume {v:.9} (SolidCraft {SOLIDCRAFT_VOLUME}); {faces} faces; corner face off \
         its ball {surf:.3e}, edges {edges:.3e}, G1 {g1:.3e}; check {lines:?}"
    );
    assert!(lines.is_empty(), "{name}: {lines:?}");
    assert!(
        is_manifold_solid(b).unwrap(),
        "{name}: not a manifold solid"
    );
    // the six faces of the part, the three rounds and the corner
    assert_eq!(faces, 10, "{name}");
    assert!(surf <= 1e-12 && edges <= 1e-12, "{name}: {surf} {edges}");
    assert!(g1 <= 1e-9, "{name}: {g1}");
    assert!((v - SOLIDCRAFT_VOLUME).abs() < 5e-3, "{name}: {v}");
    v
}

/// The three edges R2 together, the shape both orders end on (passes before the fix).
fn three_together() -> f64 {
    let mut k = kernel();
    let mut b = part(&mut k);
    round(&mut k, &mut b, &[TOP_FRONT, ARC_TOP, UPRIGHT]).unwrap();
    assert_arc_corner_ball("three together", &mut k, &mut b)
}

#[test]
fn three_edges_together_end_on_the_corner_ball() {
    three_together();
}

/// `851-fillet-arc-then-top-front`: the arc round ends on the front face in its section, a
/// circle of radius 2 in the plane y = -21; the top front edge's chain over it ends on the
/// ball about C, which lies on the arc round's centre circle: the corner face is that ball's
/// triangle, and the arc round is cut back to its section through C.
#[test]
fn arc_then_top_front_ends_on_the_corner_ball() {
    let mut k = kernel();
    let mut b = part(&mut k);
    round(&mut k, &mut b, &[ARC_TOP]).unwrap();
    round(&mut k, &mut b, &[TOP_FRONT, arc_round_end_curve(), UPRIGHT])
        .unwrap_or_else(|e| panic!("the top front chain failed: {e:?}"));
    let v = assert_arc_corner_ball("arc then top front", &mut k, &mut b);
    let want = three_together();
    assert!((v - want).abs() <= 1e-9 * want, "{v} {want}");
}

/// `851-fillet-top-front-then-upright`: the top front round ends on the wall in a space
/// curve; the upright's chain over it ends on the ball about C, which lies on the top front
/// round's axis.
#[test]
fn top_front_then_upright_ends_on_the_corner_ball() {
    let mut k = kernel();
    let mut b = part(&mut k);
    round(&mut k, &mut b, &[TOP_FRONT]).unwrap();
    round(
        &mut k,
        &mut b,
        &[UPRIGHT, top_front_round_end_curve(), ARC_TOP],
    )
    .unwrap_or_else(|e| panic!("the upright chain failed: {e:?}"));
    let v = assert_arc_corner_ball("top front then upright", &mut k, &mut b);
    let want = three_together();
    assert!((v - want).abs() <= 1e-9 * want, "{v} {want}");
}

/// `851-fillet-top-front-then-front-left-upright`, the end arc on a plane square to the
/// round's axis: the chain over it ends on the ball about (2, -19, 8) at the left front top
/// corner, built (before and after the fix) as the round about the top front round's axis
/// whose tube-centre radius is 0. Beyond the top front round alone, it takes the upright's
/// and the left top edge's spandrels, 8 and 19 long, and at the corner the cube of side 2
/// less the ball's octant, less the top front round's spandrel along its 2:
/// `27 (4 - pi) + 8 (1 - pi/6) - 2 (4 - pi) = 27 (4 - pi) + 2 pi / 3`.
#[test]
fn the_flat_end_arc_still_ends_on_its_corner_ball() {
    let mut k = kernel();
    let mut b = part(&mut k);
    round(&mut k, &mut b, &[TOP_FRONT]).unwrap();
    let first = volume(&k, &mut b);
    round(
        &mut k,
        &mut b,
        &[LEFT_UPRIGHT, top_front_round_end_arc(), LEFT_TOP],
    )
    .unwrap();
    let v = volume(&k, &mut b);
    let want = first - 27.0 * (4.0 - PI) - 2.0 * PI / 3.0;
    let lines = check_brep(&mut k, &mut b, CheckLevel::Level2)
        .unwrap()
        .lines();
    let c = Point3::new(2.0, -19.0, 8.0);
    let contacts = [
        Point3::new(0.0, -19.0, 8.0),
        Point3::new(2.0, -21.0, 8.0),
        Point3::new(2.0, -19.0, 10.0),
    ];
    let (surf, edges, g1) = corner_face(&k, &b, c, &contacts);
    eprintln!(
        "flat end arc: volume {v:.9} want {want:.9}; corner face off its ball {surf:.3e}, \
         edges {edges:.3e}, G1 {g1:.3e}; check {lines:?}"
    );
    assert!(lines.is_empty(), "{lines:?}");
    assert_eq!(get_faces(&b).unwrap().len(), 10);
    assert!(surf <= 1e-12 && edges <= 1e-12 && g1 <= 1e-9);
    assert!((v - want).abs() <= 1e-9 * want, "{v} {want}");
}

/// Rounds `edges` with constant radius `radius`, returning the executive's `(code, comment)` on
/// refusal.
fn round_radius(
    k: &mut Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    radius: f64,
) -> Result<(), (i32, String)> {
    let xs = vec![FilletSurfaceGeneratorType::Circular; edges.len()];
    let radii = vec![radius; edges.len()];
    {
        let mut s = FilletSession::new(k, b).unwrap();
        s.prepare_per_edge_constant_radius(k, edges, &radii, &xs, 1, 1.0)
            .unwrap();
        if s.do_fillet(k).is_err() {
            let info = s.error_info();
            return Err((info.code, info.comment.clone()));
        }
    }
    stitch_and_orient(k, b, &StitchAndOrientOptions::default()).unwrap();
    Ok(())
}

/// [`round_radius`] for an equal chamfer of distance `distance` (a linear section).
fn chamfer_distance(
    k: &mut Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    distance: f64,
) -> Result<(), (i32, String)> {
    let xs = vec![FilletSurfaceGeneratorType::Linear; edges.len()];
    let sizes = vec![distance; edges.len()];
    {
        let mut s = FilletSession::new(k, b).unwrap();
        s.prepare_per_edge_constant_radius(k, edges, &sizes, &xs, 1, 1.0)
            .unwrap();
        if s.do_fillet(k).is_err() {
            let info = s.error_info();
            return Err((info.code, info.comment.clone()));
        }
    }
    stitch_and_orient(k, b, &StitchAndOrientOptions::default()).unwrap();
    Ok(())
}

/// The volume an equal chamfer of distance `d` takes off (convex) or adds (concave) along a
/// closed chain of straight runs and corner arcs of radius `r` about vertical axes, square to
/// the base, past the arcs' radius (`d > r`, #12127), with `thetas` the corners' turn angles
/// and `straight` the runs' length between the arcs' tangent lines. Derived in solidcore-ops'
/// `tests/blend.rs` `a_chamfer_chain_past_its_corner_rounds_comes_to_a_sharp_inner_corner` for
/// a right turn; for a turn `theta` the sharp corner `P` stands `s = (d - r) tan(theta / 2)`
/// past each run's end section, so each run end loses the wedge `s d^2 / 6` and the corner's
/// cone, apex `P`, takes `(2 d / 3)` times its plan area `r s + r^2 theta / 2` (the triangles
/// `axis, V_i, P` and the sector of the arc).
fn chamfer_past_corners_taken(d: f64, r: f64, straight: f64, thetas: &[f64]) -> f64 {
    use solidcore::math::det;
    let corners: f64 = thetas
        .iter()
        .map(|&th| {
            let s = (d - r) * det::tan(0.5 * th);
            -2.0 * s * d * d / 6.0 + (2.0 * d / 3.0) * (r * s + 0.5 * r * r * th)
        })
        .sum();
    straight * d * d / 2.0 + corners
}

/// All concave edges of `b` lying completely on the horizontal plane `z = z_plane`.
fn concave_edges_on_z_plane(k: &Kernel, b: &mut Brep, z_plane: f64) -> Vec<EdgeId> {
    use solidcore::blend::fillet_solver::p5::{edge_bounds_material, is_concave_edge};
    let mut out = Vec::new();
    for e in get_edges(b).unwrap() {
        let Some(c) = edge::curve(b, e).unwrap() else {
            continue;
        };
        let ivl = edge::interval(b, e).unwrap();
        let on = [0.0, 0.5, 1.0]
            .iter()
            .all(|&t| (c.evaluate_point(k, ivl.evaluate(t)).unwrap().z - z_plane).abs() < 1e-4);
        if on && edge_bounds_material(b, e).unwrap() && is_concave_edge(k, b, e).unwrap() {
            out.push(e);
        }
    }
    out
}

/// All convex edges of `b` lying completely on the horizontal plane `z = z_plane`.
fn convex_edges_on_z_plane(k: &Kernel, b: &mut Brep, z_plane: f64) -> Vec<EdgeId> {
    use solidcore::blend::fillet_solver::p5::{edge_bounds_material, is_concave_edge};
    let mut out = Vec::new();
    for e in get_edges(b).unwrap() {
        let Some(c) = edge::curve(b, e).unwrap() else {
            continue;
        };
        let ivl = edge::interval(b, e).unwrap();
        let on = [0.0, 0.5, 1.0]
            .iter()
            .all(|&t| (c.evaluate_point(k, ivl.evaluate(t)).unwrap().z - z_plane).abs() < 1e-4);
        if on && edge_bounds_material(b, e).unwrap() && !is_concave_edge(k, b, e).unwrap() {
            out.push(e);
        }
    }
    out
}

/// The volume a round of radius `big_r` adds to (or takes off) a corner of turn `theta` rounded
/// `r < big_r`, over the kite between the sharp corner and the two flanks' feet: the piece under
/// the ball's own surface (#42251), and the two slanted ends of the flanking rounds,
/// `R^2 (R - r) tan(theta / 2) / 3`.
///
/// The ball of radius `r` has its centre at the height `R - (R - r) sin p`; with
/// `sin a = cos p sin(theta / 2)`, its contacts at the station `p` are the arc `|x| <= a` about the
/// middle, of height `R - (R - r) sin p - r cos x sin p / cos a` over the base. The surface's
/// area element there is `r (A + B cos x) dx dp`, `A = (R - r) cos a / cos(theta / 2)` and
/// `B = r cos(theta / 2) / cos^2 a`, and its slope to the base `cos x sin p / cos a`, so the sum
/// over `x` is in closed form and the one over `p` is Simpson's rule (4000 panels and 8000 agree to
/// 1e-13 of it). At `r = big_r` it is the ball's own corner.
fn ball_corner(theta: f64, r: f64, big_r: f64) -> f64 {
    let (sh, ch) = det::sin_cos(0.5 * theta);
    let q = big_r - r;
    let at = |p: f64| {
        let (s, c) = det::sin_cos(p);
        let sin_a = c * sh;
        let (a, cos_a) = (det::asin(sin_a), (1.0 - sin_a * sin_a).sqrt());
        let slope = s / cos_a;
        let height = big_r - q * s;
        let (along, turned) = (q * cos_a / ch, r * ch / (cos_a * cos_a));
        // the integrals of cos x, cos^2 x and cos^3 x over the arc
        let cos1 = 2.0 * sin_a;
        let cos2 = a + sin_a * cos_a;
        let cos3 = 2.0 * sin_a - 2.0 / 3.0 * sin_a * sin_a * sin_a;
        r * slope
            * (height * along * cos1 + (height * turned - r * slope * along) * cos2
                - r * slope * turned * cos3)
    };
    let panels = 4000;
    let step = 0.5 * PI / f64::from(panels);
    let sum: f64 = (0..=panels)
        .map(|i| {
            let weight = match i {
                0 => 1.0,
                _ if i == panels => 1.0,
                _ if i % 2 == 1 => 4.0,
                _ => 2.0,
            };
            weight * at(f64::from(i) * step)
        })
        .sum();
    sum * step / 3.0 + big_r * big_r * q * sh / ch / 3.0
}

/// Checks every `TightCorner` face on `b`: exact kind (`is_exact() == true`, `bound() == 0.0`),
/// exposes all four support surfaces (`base`, `cylinder`, `walls[0..2]`), recertifies to `0.0`,
/// round-trips through JSON `CornerRecord`, and meets every adjacent face with G1 normal
/// agreement (`<= 1e-8`).
fn assert_tight_corner_faces(k: &Kernel, b: &Brep, expected_count: usize) {
    use solidcore::surface::procedural_blend::convert::{corner_rebuild, corner_to_record};
    use solidcore::surface::procedural_blend::corner::CornerKind;

    let mut tc_faces = Vec::new();
    for f in get_faces(b).unwrap() {
        let Some(s) = face2::surface(b, f).unwrap() else {
            continue;
        };
        if let Some(pb) = s.procedural_blend() {
            if let Some(corner) = pb.corner().filter(|c| c.kind() == CornerKind::TightCorner) {
                assert!(corner.is_exact(), "TightCorner must be an exact kind");
                assert_eq!(corner.bound(), 0.0, "TightCorner bound must be 0.0");
                assert_eq!(
                    pb.bound(),
                    0.0,
                    "TightCorner ProceduralBlend bound must be 0.0"
                );
                for i in 0..4 {
                    assert!(
                        corner.support(i).is_some(),
                        "TightCorner missing support surface {i}"
                    );
                }
                assert!(corner.support(4).is_none());
                assert_eq!(pb.recertify(k).unwrap(), 0.0);
                let rec = corner_to_record(k, s).unwrap();
                let json = serde_json::to_string(&rec).unwrap();
                let back = corner_rebuild(k, &serde_json::from_str(&json).unwrap()).unwrap();
                assert_eq!(back.procedural_blend().unwrap().recertify(k).unwrap(), 0.0);
                let rec2 = corner_to_record(k, &back).unwrap();
                let back2 = corner_rebuild(k, &rec2).unwrap();
                assert_eq!(corner_to_record(k, &back2).unwrap(), rec2);
                tc_faces.push(f);
            }
        }
    }
    assert_eq!(
        tc_faces.len(),
        expected_count,
        "unexpected TightCorner face count"
    );

    // Verify G1 continuity along all boundary edges of each TightCorner face.
    let mut max_g1_err = 0.0_f64;
    for f in tc_faces {
        let s_f = face2::surface(b, f).unwrap().unwrap();
        let dom_f = s_f.natural_uv_domain_with_nurb(k).unwrap();
        for e in face_edges(b, f).unwrap() {
            let Some(c) = edge::curve(b, e).unwrap() else {
                continue;
            };
            let ivl = edge::interval(b, e).unwrap();
            let prim = eu1::primary_edgeuse(b, e).unwrap().unwrap();
            let rad = eu1::radial(b, prim).unwrap().unwrap();
            let f_other = match (eu1::face(b, prim).unwrap(), eu1::face(b, rad).unwrap()) {
                (Some(fa), Some(fb)) if fa == f => fb,
                (Some(fa), Some(fb)) if fb == f => fa,
                _ => continue,
            };
            let s_o = face2::surface(b, f_other).unwrap().unwrap();
            let dom_o = s_o.natural_uv_domain_with_nurb(k).unwrap();
            for t in [0.2, 0.5, 0.8] {
                let p = c.evaluate_point(k, ivl.evaluate(t)).unwrap();
                let d_f = s_f
                    .drop_point::<solidcore::surface::surface::p4::NoObject>(
                        k,
                        p,
                        &dom_f,
                        &solidcore::surface::surface::p5::DropPointOptions::default(),
                    )
                    .unwrap();
                let d_o = s_o
                    .drop_point::<solidcore::surface::surface::p4::NoObject>(
                        k,
                        p,
                        &dom_o,
                        &solidcore::surface::surface::p5::DropPointOptions::default(),
                    )
                    .unwrap();
                assert!(d_f.success && d_o.success);
                let n_f = s_f
                    .evaluate_normal(k, d_f.result_uv, Side::Left, Side::Left)
                    .unwrap()
                    .unitize()
                    .unwrap();
                let n_o = s_o
                    .evaluate_normal(k, d_o.result_uv, Side::Left, Side::Left)
                    .unwrap()
                    .unitize()
                    .unwrap();
                let sin_err = n_f.cross(n_o).length();
                max_g1_err = max_g1_err.max(sin_err);
            }
        }
    }
    assert!(
        max_g1_err <= 1e-8,
        "G1 discontinuity along TightConcave seam: {max_g1_err:.3e}"
    );
}

/// #17346 (`TestFillet01`) open U-pocket: 40 x 20 x 20 box with a 20 x 10 x 10 front pocket cut
/// out, vertical corners rounded at `r = 2 mm`, then the 5-edge pocket floor tangent chain
/// rounded at `R > r` (`R = 2.5, 4.0, 5.0, 8.0 mm`). Closed-form volume verified to `1e-9`.
#[test]
fn issue_17346_open_pocket_floor_fillet_larger_than_corner_fillet() {
    use solidcore::blend::definition_check::{bare_blend_faces, BlendFaceLog};

    for &big_r in &[2.5_f64, 4.0, 5.0, 8.0] {
        let mut k = kernel();
        let outer = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 20.0, 20.0).unwrap();
        let cut = create_box(&mut k, Point3::new(10.0, 0.0, 10.0), 20.0, 10.0, 10.0).unwrap();
        let mut b = boolean_difference(&mut k, outer, cut).unwrap();

        // Step 1: vertical concave pocket corners at r = 2 mm.
        let r = 2.0_f64;
        let v_edges = [
            pick(&k, &b, [10.0, 10.0, 15.0]),
            pick(&k, &b, [30.0, 10.0, 15.0]),
        ];
        round_radius(&mut k, &mut b, &v_edges, r).unwrap();

        // Step 2: 5-edge floor chain on z = 10 at R > r, with blend face log enabled.
        k.blend_face_log = Some(BlendFaceLog::default());
        let floor_edges = concave_edges_on_z_plane(&k, &mut b, 10.0);
        assert_eq!(floor_edges.len(), 5, "expected 5 pocket floor edges");
        round_radius(&mut k, &mut b, &floor_edges, big_r)
            .unwrap_or_else(|e| panic!("R={big_r} failed: {e:?}"));

        let lines = check_brep(&mut k, &mut b, CheckLevel::Level2)
            .unwrap()
            .lines();
        assert!(lines.is_empty(), "R={big_r}: check_brep {lines:?}");
        assert!(is_manifold_solid(&b).unwrap(), "R={big_r}: not manifold");
        assert_eq!(get_faces(&b).unwrap().len(), 17, "R={big_r}: face count");
        assert_eq!(get_edges(&b).unwrap().len(), 39, "R={big_r}: edge count");

        // Every blend face is a certified definition (#2489).
        let made = k.blend_face_log.as_ref().unwrap().last();
        let bare = bare_blend_faces(&b, made).unwrap();
        assert!(bare.is_empty(), "R={big_r}: bare blend faces {bare:?}");

        assert_tight_corner_faces(&k, &b, 2);

        // Exact closed-form volume check:
        // Base with r=2 vertical corners + straight cylinders outside the two R x R corner
        // squares (total straight length = (10 - R) + (20 - 2R) + (10 - R) = 40 - 4R)
        // + the two corners' pieces under the ball's surface.
        let base_r2 = 14_000.0 + 2.0 * 10.0 * (1.0 - 0.25 * PI) * r * r;
        let straight = (40.0 - 4.0 * big_r) * (1.0 - 0.25 * PI) * big_r * big_r;
        let corners = 2.0 * ball_corner(0.5 * PI, r, big_r);
        let want = base_r2 + straight + corners;
        let got = volume(&k, &mut b);
        eprintln!("#17346 R={big_r}: got={got:.12} want={want:.12}");
        assert!(
            (got - want).abs() <= 1e-9 * want,
            "R={big_r}: got {got:.12} want {want:.12}"
        );
    }
}

/// #15487 closed pocket: 100 x 60 x 20 plate with a 60 x 40 x 10 pocket, all 4 vertical
/// corners rounded at `r = 5 mm`, then all 8 floor edges rounded at `R = 5.5, 8.0, 9.5 mm`.
#[test]
fn issue_15487_closed_pocket_four_tight_corners() {
    use solidcore::blend::definition_check::{bare_blend_faces, BlendFaceLog};

    for &big_r in &[5.5_f64, 8.0, 9.5] {
        let mut k = kernel();
        let plate = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 100.0, 60.0, 20.0).unwrap();
        let pocket = create_box(&mut k, Point3::new(20.0, 10.0, 10.0), 60.0, 40.0, 10.0).unwrap();
        let mut b = boolean_difference(&mut k, plate, pocket).unwrap();

        let r = 5.0_f64;
        let v_edges = [
            pick(&k, &b, [20.0, 10.0, 15.0]),
            pick(&k, &b, [80.0, 10.0, 15.0]),
            pick(&k, &b, [80.0, 50.0, 15.0]),
            pick(&k, &b, [20.0, 50.0, 15.0]),
        ];
        round_radius(&mut k, &mut b, &v_edges, r).unwrap();
        let vol_before = volume(&k, &mut b);

        k.blend_face_log = Some(BlendFaceLog::default());
        let floor_edges = concave_edges_on_z_plane(&k, &mut b, 10.0);
        assert_eq!(floor_edges.len(), 8, "expected 8 closed pocket floor edges");
        round_radius(&mut k, &mut b, &floor_edges, big_r)
            .unwrap_or_else(|e| panic!("#15487 R={big_r} failed: {e:?}"));

        let lines = check_brep(&mut k, &mut b, CheckLevel::Level2)
            .unwrap()
            .lines();
        assert!(lines.is_empty(), "#15487 R={big_r}: check_brep {lines:?}");
        assert!(is_manifold_solid(&b).unwrap());

        let made = k.blend_face_log.as_ref().unwrap().last();
        let bare = bare_blend_faces(&b, made).unwrap();
        assert!(
            bare.is_empty(),
            "#15487 R={big_r}: bare blend faces {bare:?}"
        );

        assert_tight_corner_faces(&k, &b, 4);

        let straight_len = 2.0 * (60.0 - 2.0 * big_r) + 2.0 * (40.0 - 2.0 * big_r);
        let straight = straight_len * (1.0 - 0.25 * PI) * big_r * big_r;
        let corners = 4.0 * ball_corner(0.5 * PI, r, big_r);
        let added_want = straight + corners;
        let added_got = volume(&k, &mut b) - vol_before;
        eprintln!("#15487 R={big_r}: added got={added_got:.12} want={added_want:.12}");
        assert!(
            (added_got - added_want).abs() <= 1e-9 * added_want,
            "#15487 R={big_r}: added got {added_got:.12} want {added_want:.12}"
        );
    }
}

/// Non-90-degree pocket corners (60 deg acute and 120 deg obtuse wall angles): verifies the
/// corner's volume under the ball's surface ([`ball_corner`]) at any wedge angle.
#[test]
fn non_right_angle_pocket_acute_and_obtuse_tight_corners() {
    use solidcore::blend::definition_check::{bare_blend_faces, BlendFaceLog};
    use solidcore::geom::axis2_placement::Axis2Placement;
    use solidcore::math::{det, Vec3};

    let mut k = kernel();
    let base = create_box(&mut k, Point3::new(-40.0, -40.0, 0.0), 100.0, 100.0, 20.0).unwrap();

    // Build a trapezoid pocket cut via two rotated half-space boxes subtracted from an
    // oversized pocket prism: interior pocket floor has back wall y = 20, front wall y = -20,
    // left wall x = -20 (90 deg), and right wall tilted at 30 deg from +y (so interior angle at
    // top-right is 60 deg -> turn theta_0 = 120 deg, and at bottom-right is 120 deg -> turn
    // theta_0 = 60 deg!).
    let mut pocket = create_box(&mut k, Point3::new(-20.0, -20.0, 10.0), 60.0, 40.0, 10.0).unwrap();
    // Cut off the right side of `pocket` with a tilted slab whose inward face passes through
    // (20, 0, 10) with normal pointing along (cos 30, sin 30, 0) = (sqrt(3)/2, 0.5, 0).
    let mut clipper = create_box(&mut k, Point3::new(0.0, -50.0, 5.0), 50.0, 100.0, 20.0).unwrap();
    let cos30 = det::cos(PI / 6.0);
    let sin30 = det::sin(PI / 6.0);
    let mut frame = Axis2Placement::default();
    frame
        .set_canonical(
            Point3::new(20.0, 0.0, 0.0),
            Vec3::new(cos30, sin30, 0.0),
            Vec3::new(-sin30, cos30, 0.0),
        )
        .unwrap();
    solidcore::topology::brep::p5::transform(&mut k, &mut clipper, &frame, None, false).unwrap();
    pocket = boolean_difference(&mut k, pocket, clipper).unwrap();
    let mut b = boolean_difference(&mut k, base, pocket).unwrap();

    // Vertical corner edges of the trapezoidal pocket:
    // Top-left (-20, 20), bottom-left (-20, -20),
    // Top-right: cos30*(x - 20) + sin30*20 = 0 -> x = 20 - 20*tan(30) = 20 - 20/sqrt(3)
    // Bottom-right: x = 20 + 20/sqrt(3)
    let dx = 20.0 / 3.0_f64.sqrt();
    let v_edges = [
        pick(&k, &b, [-20.0, 20.0, 15.0]),
        pick(&k, &b, [-20.0, -20.0, 15.0]),
        pick(&k, &b, [20.0 - dx, 20.0, 15.0]),
        pick(&k, &b, [20.0 + dx, -20.0, 15.0]),
    ];
    let r = 2.0_f64;
    round_radius(&mut k, &mut b, &v_edges, r).unwrap();
    let vol_before = volume(&k, &mut b);

    let big_r = 4.5_f64;
    k.blend_face_log = Some(BlendFaceLog::default());
    let floor_edges = concave_edges_on_z_plane(&k, &mut b, 10.0);
    assert_eq!(floor_edges.len(), 8);
    round_radius(&mut k, &mut b, &floor_edges, big_r)
        .unwrap_or_else(|e| panic!("trapezoid pocket R={big_r} failed: {e:?}"));

    let lines = check_brep(&mut k, &mut b, CheckLevel::Level2)
        .unwrap()
        .lines();
    assert!(lines.is_empty(), "trapezoid check_brep {lines:?}");
    assert!(is_manifold_solid(&b).unwrap());
    let made = k.blend_face_log.as_ref().unwrap().last();
    assert!(bare_blend_faces(&b, made).unwrap().is_empty());
    assert_tight_corner_faces(&k, &b, 4);

    // Closed-form added volume for the 4 corners (turn angles 90, 90, 120, 60 deg) plus the 4
    // straight edges outside their virtual-corner setbacks R * tan(theta_0 / 2).
    let thetas = [0.5 * PI, 0.5 * PI, 2.0 * PI / 3.0, PI / 3.0];
    let l_left = 40.0;
    let l_top = 40.0 - dx;
    let l_bottom = 40.0 + dx;
    let l_right = 40.0 / cos30;
    let perimeter = l_left + l_top + l_bottom + l_right;
    let setback_sum: f64 = thetas
        .iter()
        .map(|&th| 2.0 * big_r * det::tan(0.5 * th))
        .sum();
    let straight_len = perimeter - setback_sum;
    let straight = straight_len * (1.0 - 0.25 * PI) * big_r * big_r;
    let corners: f64 = thetas.iter().map(|&th| ball_corner(th, r, big_r)).sum();
    let added_want = straight + corners;
    let added_got = volume(&k, &mut b) - vol_before;
    eprintln!("trapezoid R={big_r}: added got={added_got:.12} want={added_want:.12}");
    assert!(
        (added_got - added_want).abs() <= 1e-9 * added_want,
        "trapezoid added got {added_got:.12} want {added_want:.12}"
    );
}

/// Boundary refusal checks: an unjoined tight arc edge (without flanking straight edges) is
/// still refused at `r`, and an oversized floor radius exceeding pocket depth/width is refused
/// cleanly with `NoRoom`.
#[test]
fn tight_concave_boundary_refusals_keep_no_room() {
    use solidcore::blend::fillet_geom::p1::FilletErrorType;

    // 1. Unjoined single tight arc edge: no flanking rounds, must refuse with NoRoom.
    {
        let mut k = kernel();
        let outer = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 20.0, 20.0).unwrap();
        let cut = create_box(&mut k, Point3::new(10.0, 0.0, 10.0), 20.0, 10.0, 10.0).unwrap();
        let mut b = boolean_difference(&mut k, outer, cut).unwrap();
        let v_edges = [
            pick(&k, &b, [10.0, 10.0, 15.0]),
            pick(&k, &b, [30.0, 10.0, 15.0]),
        ];
        round_radius(&mut k, &mut b, &v_edges, 2.0).unwrap();

        let arc_only = pick(&k, &b, [28.0 + 2.0_f64.sqrt(), 8.0 + 2.0_f64.sqrt(), 10.0]);
        let (code, comment) = round_radius(&mut k, &mut b, &[arc_only], 5.0).unwrap_err();
        assert_eq!(code, FilletErrorType::NoRoom as i32, "{comment}");
    }

    // 2. Full 5-edge chain with R = 11 mm > pocket depth 10 mm and half-width 10 mm: NoRoom.
    {
        let mut k = kernel();
        let outer = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 20.0, 20.0).unwrap();
        let cut = create_box(&mut k, Point3::new(10.0, 0.0, 10.0), 20.0, 10.0, 10.0).unwrap();
        let mut b = boolean_difference(&mut k, outer, cut).unwrap();
        let v_edges = [
            pick(&k, &b, [10.0, 10.0, 15.0]),
            pick(&k, &b, [30.0, 10.0, 15.0]),
        ];
        round_radius(&mut k, &mut b, &v_edges, 2.0).unwrap();

        let floor_edges = concave_edges_on_z_plane(&k, &mut b, 10.0);
        let (code, comment) = round_radius(&mut k, &mut b, &floor_edges, 11.0).unwrap_err();
        assert_eq!(code, FilletErrorType::NoRoom as i32, "{comment}");
    }

    // 3. Tall narrow pocket (width 20, depth 30, r = 2): R = 11 exceeds width/2 while fitting
    //    on the 30 mm walls -> must refuse cleanly with NoRoom.
    {
        let mut k = kernel();
        let outer = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 20.0, 40.0).unwrap();
        let cut = create_box(&mut k, Point3::new(10.0, 0.0, 10.0), 20.0, 15.0, 30.0).unwrap();
        let mut b = boolean_difference(&mut k, outer, cut).unwrap();
        let v_edges = [
            pick(&k, &b, [10.0, 15.0, 25.0]),
            pick(&k, &b, [30.0, 15.0, 25.0]),
        ];
        round_radius(&mut k, &mut b, &v_edges, 2.0).unwrap();

        let floor_edges = concave_edges_on_z_plane(&k, &mut b, 10.0);
        let (code, comment) = round_radius(&mut k, &mut b, &floor_edges, 11.0).unwrap_err();
        assert_eq!(code, FilletErrorType::NoRoom as i32, "{comment}");
    }

    // 4. Wide shallow pocket (width 40, depth 10, r = 2): R = 11 fits floor width but exceeds
    //    10 mm wall height -> must refuse cleanly with NoRoom.
    {
        let mut k = kernel();
        let outer = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 60.0, 40.0, 20.0).unwrap();
        let cut = create_box(&mut k, Point3::new(10.0, 0.0, 10.0), 40.0, 30.0, 10.0).unwrap();
        let mut b = boolean_difference(&mut k, outer, cut).unwrap();
        let v_edges = [
            pick(&k, &b, [10.0, 30.0, 15.0]),
            pick(&k, &b, [50.0, 30.0, 15.0]),
        ];
        round_radius(&mut k, &mut b, &v_edges, 2.0).unwrap();

        let floor_edges = concave_edges_on_z_plane(&k, &mut b, 10.0);
        let (code, comment) = round_radius(&mut k, &mut b, &floor_edges, 11.0).unwrap_err();
        assert_eq!(code, FilletErrorType::NoRoom as i32, "{comment}");
    }
}

/// Mixed corner radii in one chain (`r_left = 1.5`, `r_right = 3.0`, floor `R = 5.0`) and an
/// arbitrary 3D rigid orientation + translation: verifies invariance and mixed-corner handling.
#[test]
fn tight_concave_mixed_radii_and_rotated_frame() {
    use solidcore::blend::definition_check::{bare_blend_faces, BlendFaceLog};
    use solidcore::geom::axis2_placement::Axis2Placement;
    use solidcore::math::Vec3;

    let mut k = kernel();
    let outer = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 20.0, 20.0).unwrap();
    let cut = create_box(&mut k, Point3::new(10.0, 0.0, 10.0), 20.0, 10.0, 10.0).unwrap();
    let mut b = boolean_difference(&mut k, outer, cut).unwrap();

    let r_left = 1.5_f64;
    let r_right = 3.0_f64;
    let e_left = pick(&k, &b, [10.0, 10.0, 15.0]);
    let e_right = pick(&k, &b, [30.0, 10.0, 15.0]);
    round_radius(&mut k, &mut b, &[e_left], r_left).unwrap();
    round_radius(&mut k, &mut b, &[e_right], r_right).unwrap();
    let vol_before = volume(&k, &mut b);

    // Rotate and translate the entire body to a non-axis-aligned 3D pose before the floor fillet.
    let x_ax = Vec3::new(2.0, 1.0, 2.0).unitize().unwrap();
    let y_ax = Vec3::new(-1.0, 2.0, 0.0).unitize().unwrap();
    let mut frame = Axis2Placement::default();
    frame
        .set_canonical(Point3::new(125.0, -83.0, 47.0), x_ax, y_ax)
        .unwrap();
    solidcore::topology::brep::p5::transform(&mut k, &mut b, &frame, None, false).unwrap();

    // Pick the 5 concave floor edges via their transformed midpoints.
    let local_pts = [
        Point3::new(10.0, 4.0, 10.0),
        Point3::new(20.0, 10.0, 10.0),
        Point3::new(30.0, 3.0, 10.0),
        Point3::new(
            10.0 + r_left * (1.0 - 0.5_f64.sqrt()),
            10.0 - r_left * (1.0 - 0.5_f64.sqrt()),
            10.0,
        ),
        Point3::new(
            30.0 - r_right * (1.0 - 0.5_f64.sqrt()),
            10.0 - r_right * (1.0 - 0.5_f64.sqrt()),
            10.0,
        ),
    ];
    let floor_edges: Vec<EdgeId> = local_pts
        .iter()
        .map(|&p| {
            let q = frame.transform_point(p);
            pick(&k, &b, [q.x, q.y, q.z])
        })
        .collect();

    let big_r = 5.0_f64;
    k.blend_face_log = Some(BlendFaceLog::default());
    round_radius(&mut k, &mut b, &floor_edges, big_r)
        .unwrap_or_else(|e| panic!("rotated mixed-radii pocket failed: {e:?}"));

    let lines = check_brep(&mut k, &mut b, CheckLevel::Level2)
        .unwrap()
        .lines();
    assert!(lines.is_empty(), "rotated check_brep {lines:?}");
    assert!(is_manifold_solid(&b).unwrap());
    let made = k.blend_face_log.as_ref().unwrap().last();
    assert!(bare_blend_faces(&b, made).unwrap().is_empty());
    assert_tight_corner_faces(&k, &b, 2);

    let straight = (40.0 - 4.0 * big_r) * (1.0 - 0.25 * PI) * big_r * big_r;
    let c_left = ball_corner(0.5 * PI, r_left, big_r);
    let c_right = ball_corner(0.5 * PI, r_right, big_r);
    let added_want = straight + c_left + c_right;
    let added_got = volume(&k, &mut b) - vol_before;
    eprintln!("rotated mixed radii: added got={added_got:.12} want={added_want:.12}");
    assert!(
        (added_got - added_want).abs() <= 1e-9 * added_want,
        "rotated mixed radii: got {added_got:.12} want {added_want:.12}"
    );
}

/// Convex-over-convex dual (solidcore#2546 / WR-739): 40 x 20 x 20 outer box with `r = 2` vertical
/// corners, then its top perimeter rounded at `R = 2.5, 5.0, 8.0` (> r), plus boundary
/// refusals for an unjoined single convex arc and `R = 11` (> half-width 10).
#[test]
fn convex_box_top_fillet_larger_than_vertical_corner_fillet() {
    use solidcore::blend::definition_check::{bare_blend_faces, BlendFaceLog};
    use solidcore::blend::fillet_geom::p1::FilletErrorType;

    let r = 2.0_f64;
    for big_r in [2.5_f64, 5.0_f64, 8.0_f64] {
        let mut k = kernel();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 20.0, 20.0).unwrap();
        let v_edges = [
            pick(&k, &b, [0.0, 0.0, 10.0]),
            pick(&k, &b, [40.0, 0.0, 10.0]),
            pick(&k, &b, [40.0, 20.0, 10.0]),
            pick(&k, &b, [0.0, 20.0, 10.0]),
        ];
        round_radius(&mut k, &mut b, &v_edges, r).unwrap();
        let vol_before = volume(&k, &mut b);

        k.blend_face_log = Some(BlendFaceLog::default());
        let top_edges = convex_edges_on_z_plane(&k, &mut b, 20.0);
        assert_eq!(top_edges.len(), 8);
        round_radius(&mut k, &mut b, &top_edges, big_r)
            .unwrap_or_else(|e| panic!("convex box R={big_r} failed: {e:?}"));

        let lines = check_brep(&mut k, &mut b, CheckLevel::Level2)
            .unwrap()
            .lines();
        assert!(
            lines.is_empty(),
            "convex box R={big_r}: check_brep {lines:?}"
        );
        assert!(is_manifold_solid(&b).unwrap());
        let made = k.blend_face_log.as_ref().unwrap().last();
        assert!(
            bare_blend_faces(&b, made).unwrap().is_empty(),
            "convex box R={big_r}: bare blend faces"
        );
        assert_tight_corner_faces(&k, &b, 4);

        let straight = (120.0 - 8.0 * big_r) * (1.0 - 0.25 * PI) * big_r * big_r;
        let corners = 4.0 * ball_corner(0.5 * PI, r, big_r);
        let removed_want = straight + corners;
        let removed_got = vol_before - volume(&k, &mut b);
        eprintln!("convex box R={big_r}: removed got={removed_got:.12} want={removed_want:.12}");
        assert!(
            (removed_got - removed_want).abs() <= 1e-9 * removed_want,
            "convex box R={big_r}: removed got {removed_got:.12} want {removed_want:.12}"
        );
    }

    // Unjoined single convex corner arc must stay refused with NoRoom.
    {
        let mut k = kernel();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 20.0, 20.0).unwrap();
        let v_edges = [
            pick(&k, &b, [0.0, 0.0, 10.0]),
            pick(&k, &b, [40.0, 0.0, 10.0]),
            pick(&k, &b, [40.0, 20.0, 10.0]),
            pick(&k, &b, [0.0, 20.0, 10.0]),
        ];
        round_radius(&mut k, &mut b, &v_edges, r).unwrap();
        let arc_only = pick(&k, &b, [38.0 + 2.0_f64.sqrt(), 18.0 + 2.0_f64.sqrt(), 20.0]);
        let (code, comment) = round_radius(&mut k, &mut b, &[arc_only], 5.0).unwrap_err();
        assert_eq!(code, FilletErrorType::NoRoom as i32, "{comment}");
    }

    // Oversized top loop (R = 11 > half-width 10) must refuse cleanly with NoRoom.
    {
        let mut k = kernel();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 20.0, 20.0).unwrap();
        let v_edges = [
            pick(&k, &b, [0.0, 0.0, 10.0]),
            pick(&k, &b, [40.0, 0.0, 10.0]),
            pick(&k, &b, [40.0, 20.0, 10.0]),
            pick(&k, &b, [0.0, 20.0, 10.0]),
        ];
        round_radius(&mut k, &mut b, &v_edges, r).unwrap();
        let top_edges = convex_edges_on_z_plane(&k, &mut b, 20.0);
        let (code, comment) = round_radius(&mut k, &mut b, &top_edges, 11.0).unwrap_err();
        assert_eq!(code, FilletErrorType::NoRoom as i32, "{comment}");
    }

    // Synthetic twin of solidcore#2546 `filleted_box.smb` (10-cube, r = 1 vertical rounds): verify
    // just-above-r boundary R = 1.01, R = 2.0, R = 3.0 build cleanly and R = 5.5 refuses.
    for big_r in [1.01_f64, 2.0_f64, 3.0_f64] {
        let mut k = kernel();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
        let v_edges = [
            pick(&k, &b, [0.0, 0.0, 5.0]),
            pick(&k, &b, [10.0, 0.0, 5.0]),
            pick(&k, &b, [10.0, 10.0, 5.0]),
            pick(&k, &b, [0.0, 10.0, 5.0]),
        ];
        round_radius(&mut k, &mut b, &v_edges, 1.0).unwrap();
        let vol_before = volume(&k, &mut b);
        let top_edges = convex_edges_on_z_plane(&k, &mut b, 10.0);
        round_radius(&mut k, &mut b, &top_edges, big_r)
            .unwrap_or_else(|e| panic!("10-cube r=1 R={big_r} failed: {e:?}"));
        assert!(check_brep(&mut k, &mut b, CheckLevel::Level2)
            .unwrap()
            .lines()
            .is_empty());
        assert!(is_manifold_solid(&b).unwrap());
        assert_eq!(get_faces(&b).unwrap().len(), 18);
        assert_tight_corner_faces(&k, &b, 4);
        let want = 4.0 * (10.0 - 2.0 * big_r) * (1.0 - 0.25 * PI) * big_r * big_r
            + 4.0 * ball_corner(0.5 * PI, 1.0, big_r);
        let got = vol_before - volume(&k, &mut b);
        assert!(
            (got - want).abs() <= 1e-9 * want,
            "10-cube R={big_r}: got {got:.12} want {want:.12}"
        );
    }
    {
        let mut k = kernel();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
        let v_edges = [
            pick(&k, &b, [0.0, 0.0, 5.0]),
            pick(&k, &b, [10.0, 0.0, 5.0]),
            pick(&k, &b, [10.0, 10.0, 5.0]),
            pick(&k, &b, [0.0, 10.0, 5.0]),
        ];
        round_radius(&mut k, &mut b, &v_edges, 1.0).unwrap();
        let top_edges = convex_edges_on_z_plane(&k, &mut b, 10.0);
        let (code, comment) = round_radius(&mut k, &mut b, &top_edges, 5.5).unwrap_err();
        assert_eq!(code, FilletErrorType::NoRoom as i32, "{comment}");
    }
}

/// Convex non-90-degree trapezoidal prism (60 deg acute, 120 deg obtuse, and two 90 deg outer
/// corners, `r = 2`, top round `R = 4.5`): verifies the corners' volume ([`ball_corner`]) at
/// any wedge angle on convex outer corners.
#[test]
fn convex_trapezoid_acute_and_obtuse_tight_corners() {
    use solidcore::blend::definition_check::{bare_blend_faces, BlendFaceLog};
    use solidcore::geom::axis2_placement::Axis2Placement;
    use solidcore::math::{det, Vec3};

    let mut k = kernel();
    let mut prism = create_box(&mut k, Point3::new(-20.0, -20.0, 0.0), 60.0, 40.0, 20.0).unwrap();
    let mut clipper = create_box(&mut k, Point3::new(0.0, -50.0, -5.0), 50.0, 100.0, 30.0).unwrap();
    let cos30 = det::cos(PI / 6.0);
    let sin30 = det::sin(PI / 6.0);
    let mut frame = Axis2Placement::default();
    frame
        .set_canonical(
            Point3::new(20.0, 0.0, 0.0),
            Vec3::new(cos30, sin30, 0.0),
            Vec3::new(-sin30, cos30, 0.0),
        )
        .unwrap();
    solidcore::topology::brep::p5::transform(&mut k, &mut clipper, &frame, None, false).unwrap();
    prism = boolean_difference(&mut k, prism, clipper).unwrap();

    let dx = 20.0 / 3.0_f64.sqrt();
    let v_edges = [
        pick(&k, &prism, [-20.0, 20.0, 10.0]),
        pick(&k, &prism, [-20.0, -20.0, 10.0]),
        pick(&k, &prism, [20.0 - dx, 20.0, 10.0]),
        pick(&k, &prism, [20.0 + dx, -20.0, 10.0]),
    ];
    let r = 2.0_f64;
    round_radius(&mut k, &mut prism, &v_edges, r).unwrap();
    let vol_before = volume(&k, &mut prism);

    let big_r = 4.5_f64;
    k.blend_face_log = Some(BlendFaceLog::default());
    let top_edges = convex_edges_on_z_plane(&k, &mut prism, 20.0);
    assert_eq!(top_edges.len(), 8);
    round_radius(&mut k, &mut prism, &top_edges, big_r)
        .unwrap_or_else(|e| panic!("convex trapezoid R={big_r} failed: {e:?}"));

    let lines = check_brep(&mut k, &mut prism, CheckLevel::Level2)
        .unwrap()
        .lines();
    assert!(lines.is_empty(), "convex trapezoid check_brep {lines:?}");
    assert!(is_manifold_solid(&prism).unwrap());
    let made = k.blend_face_log.as_ref().unwrap().last();
    assert!(bare_blend_faces(&prism, made).unwrap().is_empty());
    assert_tight_corner_faces(&k, &prism, 4);

    let thetas = [0.5 * PI, 0.5 * PI, 2.0 * PI / 3.0, PI / 3.0];
    let perimeter = 40.0 + (40.0 - dx) + (40.0 + dx) + 40.0 / cos30;
    let setback_sum: f64 = thetas
        .iter()
        .map(|&th| 2.0 * big_r * det::tan(0.5 * th))
        .sum();
    let straight = (perimeter - setback_sum) * (1.0 - 0.25 * PI) * big_r * big_r;
    let corners: f64 = thetas.iter().map(|&th| ball_corner(th, r, big_r)).sum();
    let removed_want = straight + corners;
    let removed_got = vol_before - volume(&k, &mut prism);
    eprintln!("convex trapezoid R={big_r}: removed got={removed_got:.12} want={removed_want:.12}");
    assert!(
        (removed_got - removed_want).abs() <= 1e-9 * removed_want,
        "convex trapezoid: got {removed_got:.12} want {removed_want:.12}"
    );
}

/// #12127 on the convex trapezoidal prism above (turns of 90, 90, 120 and 60 degrees, `r = 2`):
/// its top loop chamfered `d = 4.5`, past the corner rounds' radius, builds one valid solid
/// (its 10 faces and the chamfer's 4 flank planes and 4 corner cones) taking off the closed
/// form of [`chamfer_past_corners_taken`], which at the 120 and 60 degree corners is not the
/// right angle's.
#[test]
fn convex_trapezoid_chamfered_past_its_corner_rounds() {
    use solidcore::geom::axis2_placement::Axis2Placement;
    use solidcore::math::{det, Vec3};

    let mut k = kernel();
    let mut prism = create_box(&mut k, Point3::new(-20.0, -20.0, 0.0), 60.0, 40.0, 20.0).unwrap();
    let mut clipper = create_box(&mut k, Point3::new(0.0, -50.0, -5.0), 50.0, 100.0, 30.0).unwrap();
    let cos30 = det::cos(PI / 6.0);
    let sin30 = det::sin(PI / 6.0);
    let mut frame = Axis2Placement::default();
    frame
        .set_canonical(
            Point3::new(20.0, 0.0, 0.0),
            Vec3::new(cos30, sin30, 0.0),
            Vec3::new(-sin30, cos30, 0.0),
        )
        .unwrap();
    solidcore::topology::brep::p5::transform(&mut k, &mut clipper, &frame, None, false).unwrap();
    prism = boolean_difference(&mut k, prism, clipper).unwrap();

    let dx = 20.0 / 3.0_f64.sqrt();
    let v_edges = [
        pick(&k, &prism, [-20.0, 20.0, 10.0]),
        pick(&k, &prism, [-20.0, -20.0, 10.0]),
        pick(&k, &prism, [20.0 - dx, 20.0, 10.0]),
        pick(&k, &prism, [20.0 + dx, -20.0, 10.0]),
    ];
    let r = 2.0_f64;
    round_radius(&mut k, &mut prism, &v_edges, r).unwrap();
    let vol_before = volume(&k, &mut prism);
    assert_eq!(get_faces(&prism).unwrap().len(), 10);

    let d = 4.5_f64;
    let top_edges = convex_edges_on_z_plane(&k, &mut prism, 20.0);
    assert_eq!(top_edges.len(), 8);
    chamfer_distance(&mut k, &mut prism, &top_edges, d)
        .unwrap_or_else(|e| panic!("convex trapezoid chamfer d={d} failed: {e:?}"));

    let lines = check_brep(&mut k, &mut prism, CheckLevel::Level2)
        .unwrap()
        .lines();
    assert!(
        lines.is_empty(),
        "convex trapezoid chamfer check_brep {lines:?}"
    );
    assert!(is_manifold_solid(&prism).unwrap());
    assert_eq!(get_faces(&prism).unwrap().len(), 18);

    let thetas = [0.5 * PI, 0.5 * PI, 2.0 * PI / 3.0, PI / 3.0];
    let perimeter = 40.0 + (40.0 - dx) + (40.0 + dx) + 40.0 / cos30;
    let tangents: f64 = thetas.iter().map(|&th| 2.0 * r * det::tan(0.5 * th)).sum();
    let removed_want = chamfer_past_corners_taken(d, r, perimeter - tangents, &thetas);
    let removed_got = vol_before - volume(&k, &mut prism);
    eprintln!(
        "convex trapezoid chamfer d={d}: removed got={removed_got:.12} want={removed_want:.12}"
    );
    assert!(
        (removed_got - removed_want).abs() <= 1e-9 * removed_want,
        "convex trapezoid chamfer: got {removed_got:.12} want {removed_want:.12}"
    );
}

/// #12127 on the concave side: the #15487 closed pocket (`r = 5` corners), its floor loop
/// chamfered `d = 8`, past the corner rounds' radius. The chamfer adds material in the pocket,
/// the closed form of [`chamfer_past_corners_taken`] (the same plan regions and depths as on
/// a convex chain, filled instead of taken), and adds 8 faces (4 flank planes, 4 corner cones).
///
/// Blend definitions (#2489): the session logs all 8 faces as chamfer faces (each corner cone
/// takes the place of its arc edge's chamfer). The 4 flank planes carry their chamfer
/// definitions; the 4 corner cones are exact b-spline nets with no definition record yet (the
/// chamfer's tight corner has none), so exactly those 4 are bare. When the chamfer corner gets
/// its definition this count goes to 0.
#[test]
fn closed_pocket_floor_chamfered_past_its_corner_rounds() {
    use solidcore::blend::definition_check::{bare_blend_faces, BlendFaceKind, BlendFaceLog};

    let mut k = kernel();
    let plate = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 100.0, 60.0, 20.0).unwrap();
    let pocket = create_box(&mut k, Point3::new(20.0, 10.0, 10.0), 60.0, 40.0, 10.0).unwrap();
    let mut b = boolean_difference(&mut k, plate, pocket).unwrap();
    let r = 5.0_f64;
    let v_edges = [
        pick(&k, &b, [20.0, 10.0, 15.0]),
        pick(&k, &b, [80.0, 10.0, 15.0]),
        pick(&k, &b, [80.0, 50.0, 15.0]),
        pick(&k, &b, [20.0, 50.0, 15.0]),
    ];
    round_radius(&mut k, &mut b, &v_edges, r).unwrap();
    let vol_before = volume(&k, &mut b);
    let faces_before = get_faces(&b).unwrap().len();

    let d = 8.0_f64;
    k.blend_face_log = Some(BlendFaceLog::default());
    let floor_edges = concave_edges_on_z_plane(&k, &mut b, 10.0);
    assert_eq!(floor_edges.len(), 8);
    chamfer_distance(&mut k, &mut b, &floor_edges, d)
        .unwrap_or_else(|e| panic!("pocket chamfer d={d} failed: {e:?}"));

    let lines = check_brep(&mut k, &mut b, CheckLevel::Level2)
        .unwrap()
        .lines();
    assert!(lines.is_empty(), "pocket chamfer check_brep {lines:?}");
    assert!(is_manifold_solid(&b).unwrap());
    assert_eq!(get_faces(&b).unwrap().len(), faces_before + 8);

    let made = k.blend_face_log.as_ref().unwrap().last();
    assert_eq!(made.len(), 8, "pocket chamfer: made faces {made:?}");
    assert!(
        made.iter().all(|m| m.kind == BlendFaceKind::Chamfer),
        "pocket chamfer: made faces {made:?}"
    );
    let bare: Vec<_> = bare_blend_faces(&b, made)
        .unwrap()
        .into_iter()
        .map(|f| (f.kind, f.surface))
        .collect();
    assert_eq!(
        bare,
        vec![(BlendFaceKind::Chamfer, "b-spline"); 4],
        "pocket chamfer: bare blend faces"
    );

    let straight = 2.0 * (60.0 - 2.0 * r) + 2.0 * (40.0 - 2.0 * r);
    let added_want = chamfer_past_corners_taken(d, r, straight, &[0.5 * PI; 4]);
    let added_got = volume(&k, &mut b) - vol_before;
    eprintln!("pocket chamfer d={d}: added got={added_got:.12} want={added_want:.12}");
    assert!(
        (added_got - added_want).abs() <= 1e-9 * added_want,
        "pocket chamfer: got {added_got:.12} want {added_want:.12}"
    );
}

/// Convex box with four distinct vertical corner radii (`1.0, 1.5, 2.5, 3.0`) in an arbitrary
/// 3D rotated/translated pose, top perimeter rounded at `R = 5.0`.
#[test]
fn convex_mixed_radii_and_rotated_frame() {
    use solidcore::blend::definition_check::{bare_blend_faces, BlendFaceLog};
    use solidcore::geom::axis2_placement::Axis2Placement;
    use solidcore::math::Vec3;

    let mut k = kernel();
    let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 20.0, 20.0).unwrap();
    let corners_spec = [
        ([0.0, 0.0, 10.0], 1.0_f64),
        ([40.0, 0.0, 10.0], 1.5_f64),
        ([40.0, 20.0, 10.0], 2.5_f64),
        ([0.0, 20.0, 10.0], 3.0_f64),
    ];
    for (pt, rad) in corners_spec {
        let e = pick(&k, &b, pt);
        round_radius(&mut k, &mut b, &[e], rad).unwrap();
    }
    let vol_before = volume(&k, &mut b);

    let x_ax = Vec3::new(1.0, 2.0, -2.0).unitize().unwrap();
    let y_ax = Vec3::new(2.0, -1.0, 0.0).unitize().unwrap();
    let mut frame = Axis2Placement::default();
    frame
        .set_canonical(Point3::new(-64.0, 112.0, -29.0), x_ax, y_ax)
        .unwrap();
    solidcore::topology::brep::p5::transform(&mut k, &mut b, &frame, None, false).unwrap();

    let s2 = 0.5_f64.sqrt();
    let local_pts = [
        Point3::new(20.0, 0.0, 20.0),
        Point3::new(40.0, 10.0, 20.0),
        Point3::new(20.0, 20.0, 20.0),
        Point3::new(0.0, 10.0, 20.0),
        Point3::new(1.0 * (1.0 - s2), 1.0 * (1.0 - s2), 20.0),
        Point3::new(40.0 - 1.5 * (1.0 - s2), 1.5 * (1.0 - s2), 20.0),
        Point3::new(40.0 - 2.5 * (1.0 - s2), 20.0 - 2.5 * (1.0 - s2), 20.0),
        Point3::new(3.0 * (1.0 - s2), 20.0 - 3.0 * (1.0 - s2), 20.0),
    ];
    let top_edges: Vec<EdgeId> = local_pts
        .iter()
        .map(|&p| {
            let q = frame.transform_point(p);
            pick(&k, &b, [q.x, q.y, q.z])
        })
        .collect();

    let big_r = 5.0_f64;
    k.blend_face_log = Some(BlendFaceLog::default());
    round_radius(&mut k, &mut b, &top_edges, big_r)
        .unwrap_or_else(|e| panic!("convex rotated mixed-radii box failed: {e:?}"));

    let lines = check_brep(&mut k, &mut b, CheckLevel::Level2)
        .unwrap()
        .lines();
    assert!(lines.is_empty(), "convex rotated check_brep {lines:?}");
    assert!(is_manifold_solid(&b).unwrap());
    let made = k.blend_face_log.as_ref().unwrap().last();
    assert!(bare_blend_faces(&b, made).unwrap().is_empty());
    assert_tight_corner_faces(&k, &b, 4);

    let straight = (120.0 - 8.0 * big_r) * (1.0 - 0.25 * PI) * big_r * big_r;
    let corners: f64 = corners_spec
        .iter()
        .map(|&(_, rad)| ball_corner(0.5 * PI, rad, big_r))
        .sum();
    let removed_want = straight + corners;
    let removed_got = vol_before - volume(&k, &mut b);
    eprintln!("convex rotated mixed radii: removed got={removed_got:.12} want={removed_want:.12}");
    assert!(
        (removed_got - removed_want).abs() <= 1e-9 * removed_want,
        "convex rotated mixed radii: got {removed_got:.12} want {removed_want:.12}"
    );
}

/// Near misses and axis-crossing cases (#17346 review points 1, 2, 5):
/// 1. Drafted (tilted) top/base plane (`5 deg` off perpendicular to the vertical `r = 2` corner
///    cylinder and walls) builds with its volume by hand (#42253); cases 3 to 5 are refused.
/// 2. Drafted wall (`5 deg` off vertical in a pocket) builds with its volume by hand as well.
/// 3. Curved (cylindrical `R_wall = 25`) flanking wall beside a vertical `r = 2` corner cylinder
///    keeps today's `BallDoesNotFit` refusal naming `2`.
/// 4. Standalone convex cylinder top (`r = 2`, `R = 5 > r`) where the ball reaches the cylinder's
///    axis keeps today's `BallDoesNotFit` refusal naming `2`.
/// 5. Floor hole removing the trimmed base face right under apex `P` fails the `P`-in-base-face
///    room proof and keeps today's `NoRoom` refusal.
#[test]
fn tight_corner_near_misses_and_axis_crossing_keep_today_refusal() {
    use solidcore::blend::fillet_geom::p1::FilletErrorType;
    use solidcore::geom::axis2_placement::Axis2Placement;
    use solidcore::math::{det, Vec3};
    use solidcore::primitive::api_primitives::create_cylinder;

    // 1. Drafted base/top plane (5 deg off square to vertical r = 2 rounded walls).
    {
        let mut k = kernel();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 20.0, 25.0).unwrap();
        let v_edges = [
            pick(&k, &b, [0.0, 0.0, 10.0]),
            pick(&k, &b, [40.0, 0.0, 10.0]),
            pick(&k, &b, [40.0, 20.0, 10.0]),
            pick(&k, &b, [0.0, 20.0, 10.0]),
        ];
        round_radius(&mut k, &mut b, &v_edges, 2.0).unwrap();

        // Slice the top off with a plane tilted 5 deg around the X axis through (0, 0, 20).
        let mut slicer =
            create_box(&mut k, Point3::new(-10.0, -10.0, 0.0), 60.0, 40.0, 20.0).unwrap();
        let angle = 5.0 * PI / 180.0;
        let mut frame = Axis2Placement::default();
        frame
            .set_canonical(
                Point3::new(0.0, 0.0, 20.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, det::cos(angle), det::sin(angle)),
            )
            .unwrap();
        solidcore::topology::brep::p5::transform(&mut k, &mut slicer, &frame, None, false).unwrap();
        let mut b = boolean_difference(&mut k, b, slicer).unwrap();

        // Pick all 8 top perimeter edges (their z lies near 20 + y * tan(5 deg)).
        let top_edges: Vec<EdgeId> = get_edges(&b)
            .unwrap()
            .into_iter()
            .filter(|&e| {
                let Some(c) = edge::curve(&b, e).unwrap() else {
                    return false;
                };
                let ivl = edge::interval(&b, e).unwrap();
                let mid = c.evaluate_point(&k, ivl.evaluate(0.5)).unwrap();
                (mid.z - (20.0 + mid.y * det::tan(angle))).abs() < 0.05
            })
            .collect();
        assert_eq!(top_edges.len(), 8, "expected 8 tilted top loop edges");
        round_radius(&mut k, &mut b, &top_edges, 5.0)
            .unwrap_or_else(|e| panic!("top tilted by 5 deg: {e:?}"));
        let lines = check_brep(&mut k, &mut b, CheckLevel::Level2)
            .unwrap()
            .lines();
        assert!(lines.is_empty(), "top tilted by 5 deg: {lines:?}");
        assert!(is_manifold_solid(&b).unwrap());
        assert_tight_corner_faces(&k, &b, 4);
        // By hand, with a = 5 deg, R = 5, r = 2, in plan, z the drop below the tilted top.
        // Before: (800 - (4 - pi) r^2) (20 + 10 tan a) = 16628.232684.
        // A round in an edge of interior angle p takes R^2 (cot(p/2) - (pi - p)/2) per mm:
        // 95 deg at the front, 85 at the back, 90 at the two sloping sides. In plan it reaches
        // m = R (1 - sin a), R (1 + sin a) and R in from its wall. Its ends run straight from
        // the upright round's tangent point V to the corner of those three lines, P.
        // Between them the corner drops along each line from V(u) on the upright round's circle
        // to P as the conic [V, z = h; V, z = 0; P, z = 0] of weights 1, w, 1. At a wall
        // h = m / cos a and w = sqrt(1 - m / (2R)); between the walls both go over as 3u^2 - 2u^3.
        // It takes the integral over u of |(V - P) x V'| times that of (1 - s) z ds, s running
        // from V to P.
        // The ball clears the corner: C is R from both walls, so R - r further in than the
        // upright round's axis along n0 and n1, and at least that along every
        // (x n0 + y n1) / |x n0 + y n1| with x, y >= 0.
        // All rounds and corners together take 597.848971. The same sum with a = 0 is the
        // closed form of `convex_box_top_fillet_larger_than_vertical_corner_fillet`, 590.147624.
        let got = volume(&k, &mut b);
        let want = 16_030.383_713_114;
        assert!(
            (got - want).abs() <= 1e-9 * want,
            "top tilted by 5 deg: got {got:.12} want {want:.12}"
        );
    }

    // 2. Drafted vertical pocket back wall (5 deg off vertical) beside r = 2 corner.
    {
        let mut k = kernel();
        let outer = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 25.0, 20.0).unwrap();
        let mut cut = create_box(&mut k, Point3::new(10.0, 0.0, 10.0), 20.0, 15.0, 10.0).unwrap();
        // Trim the back of the pocket cutter at 5 deg off vertical.
        let mut clipper =
            create_box(&mut k, Point3::new(0.0, 0.0, -5.0), 40.0, 20.0, 25.0).unwrap();
        let angle = 5.0 * PI / 180.0;
        let mut frame = Axis2Placement::default();
        frame
            .set_canonical(
                Point3::new(0.0, 10.0, 10.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, det::cos(angle), det::sin(angle)),
            )
            .unwrap();
        solidcore::topology::brep::p5::transform(&mut k, &mut clipper, &frame, None, false)
            .unwrap();
        cut = boolean_difference(&mut k, cut, clipper).unwrap();
        let mut b = boolean_difference(&mut k, outer, cut).unwrap();

        let v_edges = [
            pick(&k, &b, [10.0, 10.0 - 5.0 * det::tan(angle), 15.0]),
            pick(&k, &b, [30.0, 10.0 - 5.0 * det::tan(angle), 15.0]),
        ];
        round_radius(&mut k, &mut b, &v_edges, 2.0).unwrap();

        let floor_edges = concave_edges_on_z_plane(&k, &mut b, 10.0);
        assert_eq!(
            floor_edges.len(),
            5,
            "expected 5 drafted pocket floor edges"
        );
        round_radius(&mut k, &mut b, &floor_edges, 5.0)
            .unwrap_or_else(|e| panic!("back wall leaning by 5 deg: {e:?}"));
        let lines = check_brep(&mut k, &mut b, CheckLevel::Level2)
            .unwrap()
            .lines();
        assert!(lines.is_empty(), "back wall leaning by 5 deg: {lines:?}");
        assert!(is_manifold_solid(&b).unwrap());
        assert_tight_corner_faces(&k, &b, 2);
        // The air of the pocket is the block of case 1 with its tilted top down: the floor is
        // square to the side walls and leans by a = 5 deg against the axes of the r = 2 rounds,
        // and meets the back wall at 85 deg in the air. The same sum as there gives the fill.
        // Before: 20000 - 20 (100 - 50 tan a) + 2 (4 - pi) 10 / cos a = 18104.722390.
        // The two sides, the back and the two corners add 206.363638.
        let got = volume(&k, &mut b);
        let want = 18_311.086_028_064;
        assert!(
            (got - want).abs() <= 1e-9 * want,
            "back wall leaning by 5 deg: got {got:.12} want {want:.12}"
        );
    }

    // 3. Curved flanking wall (R_wall = 25 cylinder meeting planar wall y = 10, vertical corners
    //    rounded at r = 2, top loop rounded at R = 5).
    {
        use solidcore::boolean::api_brep::boolean_intersection;

        let mut k = kernel();
        let cyl = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 25.0, 20.0).unwrap();
        let clip = create_box(&mut k, Point3::new(-30.0, -30.0, 0.0), 60.0, 40.0, 20.0).unwrap();
        let mut b = boolean_intersection(&mut k, cyl, clip).unwrap();

        let x_hit = (25.0_f64 * 25.0 - 10.0 * 10.0).sqrt();
        let v_edges = [
            pick(&k, &b, [-x_hit, 10.0, 10.0]),
            pick(&k, &b, [x_hit, 10.0, 10.0]),
        ];
        round_radius(&mut k, &mut b, &v_edges, 2.0).unwrap();

        let top_edges = convex_edges_on_z_plane(&k, &mut b, 20.0);
        // 1 straight planar wall edge + 2 corner r=2 arcs + 2 cylindrical-wall arcs split at the
        // cylinder's periodic seam = 5 edges.
        assert_eq!(top_edges.len(), 5, "expected 5 curved-wall top loop edges");
        let (code, comment) = round_radius(&mut k, &mut b, &top_edges, 5.0).unwrap_err();
        assert_eq!(code, FilletErrorType::NoRoom as i32, "{comment}");
        assert!(
            comment.contains("curves tighter than the rolling ball") && comment.contains('2'),
            "curved wall near miss changed refusal: {comment}"
        );
    }

    // 4. Standalone convex cylinder top (r = 2, R = 5 > r): ball reaches axis -> today's refusal.
    {
        let mut k = kernel();
        let mut b = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 2.0, 20.0).unwrap();
        let top_edges = convex_edges_on_z_plane(&k, &mut b, 20.0);
        assert!(!top_edges.is_empty());
        let (code, comment) = round_radius(&mut k, &mut b, &top_edges, 5.0).unwrap_err();
        assert_eq!(code, FilletErrorType::NoRoom as i32, "{comment}");
        assert!(
            comment.contains("curves tighter than the rolling ball") && comment.contains('2'),
            "standalone convex cylinder top changed refusal: {comment}"
        );
    }

    // 5. Floor hole removing the trimmed base face right under apex P = (25, 5, 10) while all
    //    flanking edges (len >= 8) and wall height (10) still exceed R = 5: must refuse via the
    //    P-inside-base-face room proof instead of placing an apex outside the floor face.
    {
        let mut k = kernel();
        let outer = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 20.0, 20.0).unwrap();
        let cut = create_box(&mut k, Point3::new(10.0, 0.0, 10.0), 20.0, 10.0, 10.0).unwrap();
        let mut b = boolean_difference(&mut k, outer, cut).unwrap();
        let v_edges = [
            pick(&k, &b, [10.0, 10.0, 15.0]),
            pick(&k, &b, [30.0, 10.0, 15.0]),
        ];
        round_radius(&mut k, &mut b, &v_edges, 2.0).unwrap();

        // Drill a through-hole centered directly on P = (25, 5) of radius 1.5 mm.
        let hole = create_cylinder(&mut k, Point3::new(25.0, 5.0, -1.0), 1.5, 15.0).unwrap();
        let mut b = boolean_difference(&mut k, b, hole).unwrap();

        let floor_edges = concave_edges_on_z_plane(&k, &mut b, 10.0);
        assert_eq!(floor_edges.len(), 5, "expected 5 pocket floor edges");
        let (code, comment) = round_radius(&mut k, &mut b, &floor_edges, 5.0).unwrap_err();
        assert_eq!(code, FilletErrorType::NoRoom as i32, "{comment}");
        assert!(
            comment.contains("curves tighter than the rolling ball") && comment.contains('2'),
            "floor hole under apex P changed refusal: {comment}"
        );
    }
}

/// #17379: a 40 mm sphere cut flat at z = 10 and x = -17.08, with an R1 fillet on the side flat's
/// circular rim (creating an R1 torus whose end curves run tangentially into the z = 10 rim and
/// the short straight edge between the flats), followed by an R1 fillet on the z = 10 closed
/// tangent chain.
///
/// The torus's offset by R1 collapses onto its centre circle (`QuadricKind::Circle`); both ends
/// of each torus end curve continue into blended edges, so `ball_zone_state` classifies them as
/// `ClosedPointBall` and `#2403` builds the two exact R1 corner balls about
/// `C = (-16.08, ±sqrt(19^2 - 16.08^2 - 9^2), 9)`, matching all three edges rounded R1 together.
#[test]
fn sphere_cut_flats_chain_over_torus_end_curves_builds_corner_balls() {
    use solidcore::blend::fillet_solver::p5::{edge_bounds_material, is_concave_edge};
    use solidcore::primitive::api_primitives::create_sphere_no_pole;

    let make_part = |k: &mut Kernel| -> Brep {
        let sphere = create_sphere_no_pole(k, Point3::ZERO, 20.0).unwrap();
        let top_cut = create_box(k, Point3::new(-30.0, -30.0, 10.0), 60.0, 60.0, 20.0).unwrap();
        let b = boolean_difference(k, sphere, top_cut).unwrap();
        let side_cut = create_box(k, Point3::new(-37.08, -30.0, -30.0), 20.0, 60.0, 60.0).unwrap();
        boolean_difference(k, b, side_cut).unwrap()
    };

    let side_arc_edges = |k: &Kernel, b: &mut Brep| -> Vec<EdgeId> {
        let mut out = Vec::new();
        for e in get_edges(b).unwrap() {
            let Some(c) = edge::curve(b, e).unwrap() else {
                continue;
            };
            let ivl = edge::interval(b, e).unwrap();
            let on_x = [0.0, 0.5, 1.0]
                .iter()
                .all(|&t| (c.evaluate_point(k, ivl.evaluate(t)).unwrap().x + 17.08).abs() < 1e-4);
            let below_top = c.evaluate_point(k, ivl.evaluate(0.5)).unwrap().z < 9.9;
            if on_x
                && below_top
                && edge_bounds_material(b, e).unwrap()
                && !is_concave_edge(k, b, e).unwrap()
            {
                out.push(e);
            }
        }
        out
    };

    // Baseline: all edges on the two cuts rounded R1 in one fillet.
    let mut k_all = kernel();
    let mut b_all = make_part(&mut k_all);
    let mut all_edges = convex_edges_on_z_plane(&k_all, &mut b_all, 10.0);
    all_edges.extend(side_arc_edges(&k_all, &mut b_all));
    round_radius(&mut k_all, &mut b_all, &all_edges, 1.0).unwrap();
    let v_all = volume(&k_all, &mut b_all);

    // Sequential (#17379): side flat's circular rim R1, then z = 10 closed tangent chain R1.
    let mut k = kernel();
    let mut b = make_part(&mut k);
    let side_rim = side_arc_edges(&k, &mut b);
    assert!(!side_rim.is_empty(), "side flat circular rim edges");
    round_radius(&mut k, &mut b, &side_rim, 1.0).unwrap();
    let top_chain = convex_edges_on_z_plane(&k, &mut b, 10.0);
    assert!(
        top_chain.len() >= 4,
        "short edge + 2 torus end curves + z=10 sphere rim (got {})",
        top_chain.len()
    );
    round_radius(&mut k, &mut b, &top_chain, 1.0)
        .unwrap_or_else(|e| panic!("z=10 R1 chain over torus end curves failed: {e:?}"));

    assert!(
        is_manifold_solid(&b).unwrap(),
        "result is not a manifold solid"
    );
    let lines = check_brep(&mut k, &mut b, CheckLevel::Level2)
        .unwrap()
        .lines();
    assert!(lines.is_empty(), "check_brep(Level2): {lines:?}");

    let v_seq = volume(&k, &mut b);
    let rel = (v_seq - v_all).abs() / v_all;
    assert!(
        rel <= 1e-8,
        "sequential volume {v_seq:.9} vs all-at-once {v_all:.9} (rel {rel:.3e})"
    );

    // Verify both exact R1 corner ball sphere triangles at C = (-16.08, ±y_c, 9.0):
    // exactly one face per corner lies on the unit sphere about C within 1e-9 and meets
    // its neighbouring faces with G1 normal agreement within 1e-4 rad.
    let y_c = (19.0f64 * 19.0 - 16.08 * 16.08 - 9.0 * 9.0).sqrt();
    for sign in [-1.0f64, 1.0] {
        let c = Point3::new(-16.08, sign * y_c, 9.0);
        let contacts = [
            Point3::new(-16.08, sign * y_c, 10.0),
            Point3::new(-17.08, sign * y_c, 9.0),
            Point3::new(
                c.x * (20.0 / 19.0),
                c.y * (20.0 / 19.0),
                c.z * (20.0 / 19.0),
            ),
        ];
        let mut matched = Vec::new();
        for f in get_faces(&b).unwrap() {
            let s = face2::surface(&b, f).unwrap().unwrap();
            let dom = s.natural_uv_domain_with_nurb(&k).unwrap();
            let mut surf_off = 0.0f64;
            for i in 0..=8 {
                for j in 0..=8 {
                    let uv = dom.evaluate(f64::from(i) / 8.0, f64::from(j) / 8.0);
                    let p = s.evaluate_point(&k, uv).unwrap();
                    surf_off = surf_off.max(((p - c).length() - 1.0).abs());
                }
            }
            if surf_off <= 1e-9 {
                matched.push((f, surf_off));
            }
        }
        assert_eq!(matched.len(), 1, "one corner ball face at {c:?}");
        let (f, surf_off) = matched[0];
        // `curve_crosses_quadric` stops Newton at `EFF_ZERO * (1 + |s|)` rad on major radius ~10.12,
        // placing the sphere centre within ~2e-11 mm of the analytical centre.
        assert!(
            surf_off <= 1e-9,
            "corner ball at {c:?} surf_off={surf_off:.3e}"
        );
        let mut pts = Vec::new();
        let mut g1_off = 0.0f64;
        for e in face_edges(&b, f).unwrap() {
            let v0 = edge::vertex(&b, e).unwrap();
            let v1 = edge::other_vertex(&b, e, v0).unwrap();
            for vv in [v0, v1].into_iter().flatten() {
                pts.push(b.vertex(vv).unwrap().point);
            }
            for eu in edge::edgeuses(&b, e, None, None).unwrap() {
                let Some(other) = eu1::face(&b, eu).unwrap() else {
                    continue;
                };
                if other == f {
                    continue;
                }
                let os = face2::surface(&b, other).unwrap().unwrap();
                let uv = eu1::uv_trim_curve(&b, eu).unwrap().0.unwrap().clone();
                let ui = uv.natural_interval();
                for t in 1..16 {
                    let w = uv
                        .evaluate_point(&k, ui.evaluate(f64::from(t) / 16.0))
                        .unwrap();
                    let at = Point2::new(w.x, w.y);
                    let q = os.evaluate_point(&k, at).unwrap();
                    let n = os
                        .evaluate_normal(&k, at, Side::Right, Side::Right)
                        .unwrap()
                        .unitize()
                        .unwrap();
                    let radial = (q - c).unitize().unwrap();
                    g1_off = g1_off.max(n.cross(radial).length());
                }
            }
        }
        // Each contact vertex lies within twice the 40 mm body's fillet curve tolerance (~1e-5)
        // of the analytical triple-tangency point, while the sphere patch itself is exact (<= 1e-9).
        for w in &contacts {
            assert!(
                pts.iter().any(|p| p.distance(*w) <= 2e-5),
                "corner ball at {c:?} missing contact {w:?}; verts={pts:?}"
            );
        }
        // On a radius-1 sphere, a ~1e-5 curve intersection offset shifts normals by Δs / r ~ 2.4e-5 rad.
        assert!(g1_off <= 1e-4, "corner ball at {c:?} g1_off={g1_off:.3e}");
    }
}

/// The faces of `b` that lie on the sphere of radius `r` about `c` (sampled 9 x 9 over their
/// natural domain, within `tol`), and the worst sine of the angle between that sphere's normal
/// and the normal of the face across each of their edges (sampled along that face's UV trim
/// curve): G1 where it is at rounding.
fn faces_on_ball(k: &Kernel, b: &Brep, c: Point3, r: f64, tol: f64) -> (Vec<FaceId>, f64) {
    let mut on = Vec::new();
    for f in get_faces(b).unwrap() {
        let s = face2::surface(b, f).unwrap().unwrap();
        let dom = s.natural_uv_domain_with_nurb(k).unwrap();
        let mut off = 0.0f64;
        for i in 0..=8 {
            for j in 0..=8 {
                let uv = dom.evaluate(f64::from(i) / 8.0, f64::from(j) / 8.0);
                let p = s.evaluate_point(k, uv).unwrap();
                off = off.max(((p - c).length() - r).abs());
            }
        }
        if off <= tol {
            on.push(f);
        }
    }
    let mut g1 = 0.0f64;
    for &f in &on {
        for e in face_edges(b, f).unwrap() {
            for eu in edge::edgeuses(b, e, None, None).unwrap() {
                let Some(other) = eu1::face(b, eu).unwrap() else {
                    continue;
                };
                if other == f {
                    continue;
                }
                let os = face2::surface(b, other).unwrap().unwrap();
                let uv = eu1::uv_trim_curve(b, eu).unwrap().0.unwrap().clone();
                let ui = uv.natural_interval();
                for t in 1..16 {
                    let w = uv
                        .evaluate_point(k, ui.evaluate(f64::from(t) / 16.0))
                        .unwrap();
                    let at = Point2::new(w.x, w.y);
                    let q = os.evaluate_point(k, at).unwrap();
                    let n = os
                        .evaluate_normal(k, at, Side::Right, Side::Right)
                        .unwrap()
                        .unitize()
                        .unwrap();
                    g1 = g1.max(n.cross((q - c).unitize().unwrap()).length());
                }
            }
        }
    }
    (on, g1)
}

/// solidcore #3650 (a practice part's rib running into a round boss, from a SolidCraft ticket;
/// this is its geometry rebuilt): a plate, a boss of radius 10 standing on it and a rib 6
/// wide and 8 high running from the boss to the plate's edge. The feet of the rib and of the
/// boss are rounded R2 first; then the upright edge where the rib's side meets the boss, with
/// its tangent chain: on past the feet the chain runs on along the crease between the two
/// foot rounds.
///
/// Along that crease both supports are rounds of the ball's radius on the ball's side, the
/// rib foot's cylinder (its offset collapsed onto its axis x = -5, z = 2) and the boss foot's
/// torus (onto its centre circle rho = 12, z = 2). Every ball touching both is the one about
/// where that axis crosses that circle, `C = (-5, sqrt(119), 2)`: the ball the plate, the
/// rib's side and the boss touch. So the round along the crease is a piece of that ball, and
/// the part ends on the shape the five edges rounded together give: one face on the ball, G1
/// to its neighbours, and the same volume. The rib's other side (x = 3, the ticket's edge 3)
/// is the mirror image and ends the same way.
#[test]
fn a_rib_side_rounded_after_both_feet_ends_on_the_ball_of_the_foot_rounds() {
    use solidcore::blend::definition_check::{bare_blend_faces, BlendFaceLog};

    let part = |k: &mut Kernel| -> Brep {
        let plate = create_box(k, Point3::new(-40.0, -40.0, -10.0), 80.0, 80.0, 10.0).unwrap();
        let boss = create_cylinder(k, Point3::new(0.0, 0.0, 0.0), 10.0, 20.0).unwrap();
        let rib = create_box(k, Point3::new(-3.0, 0.0, 0.0), 6.0, 40.0, 8.0).unwrap();
        let b = boolean_union(k, plate, boss).unwrap();
        boolean_union(k, b, rib).unwrap()
    };
    // both sides of the rib: x = -3 (the side as the ticket's edge 0 is) and its mirror x = 3
    for side in [-1.0f64, 1.0] {
        let rib_side = [3.0 * side, 91.0f64.sqrt(), 5.0];
        // a point of the crease between the rib foot's cylinder (about x = 5 side, z = 2) and
        // the boss foot's torus (rho = 12, z = 2), 45 degrees round the cylinder
        let h = 2.0f64.sqrt();
        let (x, rho) = (side * (5.0 - h), 12.0 - h);
        let crease = [x, (rho * rho - x * x).sqrt(), 2.0 - h];

        let mut k_all = kernel();
        let mut b_all = part(&mut k_all);
        let mut all = concave_edges_on_z_plane(&k_all, &mut b_all, 0.0);
        all.push(pick(&k_all, &b_all, rib_side));
        round_radius(&mut k_all, &mut b_all, &all, RAD).unwrap();
        let v_all = volume(&k_all, &mut b_all);

        let mut k = kernel();
        let mut b = part(&mut k);
        let feet = concave_edges_on_z_plane(&k, &mut b, 0.0);
        round_radius(&mut k, &mut b, &feet, RAD).unwrap();
        let chain = [pick(&k, &b, rib_side), pick(&k, &b, crease)];
        k.blend_face_log = Some(BlendFaceLog::default());
        round_radius(&mut k, &mut b, &chain, RAD).unwrap_or_else(|e| {
            panic!("side {side}: the rib side's chain over the feet failed: {e:?}")
        });
        // every face the chain made carries its definition
        let made = k.blend_face_log.as_ref().unwrap().last();
        assert!(
            !made.is_empty(),
            "side {side}: the chain made no blend faces"
        );
        let bare = bare_blend_faces(&b, made).unwrap();
        assert!(bare.is_empty(), "side {side}: bare blend faces {bare:?}");

        assert!(
            is_manifold_solid(&b).unwrap(),
            "side {side}: not a manifold solid"
        );
        let lines = check_brep(&mut k, &mut b, CheckLevel::Level2)
            .unwrap()
            .lines();
        assert!(lines.is_empty(), "side {side}: {lines:?}");
        let v = volume(&k, &mut b);
        let c = Point3::new(5.0 * side, 119.0f64.sqrt(), 2.0);
        let (on, g1) = faces_on_ball(&k, &b, c, RAD, 1e-9);
        let (on_all, _) = faces_on_ball(&k_all, &b_all, c, RAD, 1e-9);
        // faces, edges, vertices, loops and shells: as the five edges rounded together; the
        // manifold solid has no hole through it (Euler-Poincare: V - E + 2F - L = 2)
        let counts = |b: &Brep| {
            [
                get_faces(b).unwrap().len(),
                get_edges(b).unwrap().len(),
                b.vertices().len(),
                b.loops().len(),
                b.shells().len(),
            ]
        };
        let ([faces, edges, verts, loops, shells], all) = (counts(&b), counts(&b_all));
        eprintln!(
            "side {side}: volume {v:.9}, together {v_all:.9}; faces, edges, vertices, loops, \
             shells {:?}, together {all:?}; {} faces on the ball (together {}), G1 {g1:.3e}",
            [faces, edges, verts, loops, shells],
            on.len(),
            on_all.len()
        );
        assert_eq!([faces, edges, verts, loops, shells], all, "side {side}");
        assert_eq!(
            verts + 2 * faces,
            edges + loops + 2,
            "side {side}: V - E + 2F - L"
        );
        assert_eq!(on.len(), 1, "side {side}: one face on the ball about {c:?}");
        assert_eq!(
            on_all.len(),
            1,
            "side {side}: together, one face on the ball"
        );
        assert!(g1 <= 1e-9, "side {side}: {g1}");
        assert!(
            (v - v_all).abs() <= 1e-9 * v_all,
            "side {side}: {v} {v_all}"
        );
    }
}
