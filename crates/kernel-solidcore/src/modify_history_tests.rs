//! Modifiers' histories (fillets, chamfers, shell, draft, offset, split, delete, surfaces): every
//! face and edge origin checked against the geometry of the operands (in tests only: the history
//! itself is recorded, never sampled), and the exact origins asserted where the outcome is known.

use cad_geom::det::DetMath;

// solidcore's own test support, read as it is: its expected volumes, not a design's geometry.
#[allow(clippy::disallowed_methods)]
#[path = "../../../solidcore/crates/solidcore/tests/support/annular_samples.rs"]
mod annular_samples;

use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_geom::prelude::*;

use crate::body::Body;
use crate::boolean_record::tests::{self, Reach, changes, to_edge, to_face};
use crate::history::BodyHistory;
use crate::history::{Change, EdgeOrigin, FaceOrigin, History};
use crate::{BoolOp, boolean, box_solid, cylinder, extrude};

const TOL: f64 = 0.05;

const fn face(face: usize) -> FaceOrigin {
    FaceOrigin::Face { operand: 0, face }
}

const fn edge(edge: usize) -> FaceOrigin {
    FaceOrigin::Edge { operand: 0, edge }
}

const fn reach(made: f64) -> Reach {
    Reach { made, moved: 0.0 }
}

/// [`checked`] at this module's mesh tolerance.
fn checked<'a>(r: &'a Body, operands: &[&Body], at: Reach, generated: &dyn Fn(usize) -> bool) -> &'a History {
    tests::checked(r, operands, TOL, at, generated)
}

/// [`checked`] for a modifier of one operand whose every face comes from something of it.
fn verified<'a>(r: &'a Body, operand: &Body, at: Reach) -> &'a History {
    checked(r, &[operand], at, &|_| false)
}

/// The faces whose origins are exactly `origins`.
fn with(h: &History, origins: &[FaceOrigin]) -> Vec<usize> {
    (0..h.faces.len()).filter(|i| h.faces[*i].origins == origins).collect()
}

/// The origins of every face made in place of edges (blends).
fn blends(h: &History) -> Vec<Vec<FaceOrigin>> {
    h.faces.iter().filter(|f| f.origins.iter().any(|o| matches!(o, FaceOrigin::Edge { .. }))).map(|f| f.origins.clone()).collect()
}

/// The index of the edge of `b` nearest `p`.
fn edge_at(b: &Body, p: Vec3) -> usize {
    b.nearest_edge(p, TOL).unwrap().unwrap().0
}

/// The index of the face of `b` holding `p`.
fn face_at(b: &Body, p: Vec3) -> usize {
    let m = b.mesh(&crate::MeshTolerance::chord(TOL)).unwrap();
    (0..b.face_count()).min_by(|x, y| to_face(&m, *x, p).total_cmp(&to_face(&m, *y, p))).unwrap()
}

fn volume(b: &Body) -> f64 {
    crate::measure(b).unwrap().volume
}

fn cube() -> Body {
    box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 20.0)).unwrap()
}

fn square(x0: f64, y0: f64, x1: f64, y1: f64) -> Loop2 {
    Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)])
}

/// An L-shaped prism (not convex), 20 high.
fn ell() -> Body {
    let outer = Loop2::polygon(&[
        Vec2::ZERO,
        Vec2::new(40.0, 0.0),
        Vec2::new(40.0, 15.0),
        Vec2::new(15.0, 15.0),
        Vec2::new(15.0, 30.0),
        Vec2::new(0.0, 30.0),
    ]);
    extrude(&Plane::XY, &[Region2 { outer, holes: vec![] }], 0.0, 20.0).unwrap().pop().unwrap()
}

#[test]
fn fillet_one_edge() {
    let b = cube();
    let at = Vec3::new(20.0, 30.0, 20.0);
    let r = crate::fillet(&b, &[at], 5.0).unwrap();
    let h = verified(&r, &b, reach(5.0));
    assert_eq!(with(h, &[edge(edge_at(&b, at))]).len(), 1);
    // Two faces along the edge and the two at its ends are trimmed, two are untouched.
    assert_eq!(changes(h), [2, 4, 0, 0, 1]);
}

#[test]
fn fillet_an_edge_a_cut_split() {
    let b = cube();
    // A slot through the back leaves two pieces of the top back edge.
    let notch = box_solid(Vec3::new(15.0, 25.0, -5.0), Vec3::new(25.0, 35.0, 25.0)).unwrap();
    let cut = boolean(&b, &notch, BoolOp::Cut).unwrap().unwrap();
    let at = Vec3::new(5.0, 30.0, 20.0);
    let piece = edge_at(&cut, at);
    assert_eq!(cut.history().unwrap().edges[piece].origins, [EdgeOrigin::Edge { operand: 0, edge: edge_at(&b, at) }]);
    let r = crate::fillet(&cut, &[at], 3.0).unwrap();
    let h = verified(&r, &cut, reach(3.0));
    assert_eq!(blends(h), [vec![edge(piece)]]);
    // Through the cut: the blend stands in place of the box's edge, which the cut split.
    let mut through = h.clone();
    through.substitute(0, cut.history().unwrap()).unwrap();
    through.check(&r, &[&b, &notch]).unwrap();
    assert_eq!(blends(&through), [vec![edge(edge_at(&b, at))]]);
}

#[test]
fn fillet_three_edges_at_a_corner() {
    let b = cube();
    let pts = [Vec3::new(20.0, 30.0, 20.0), Vec3::new(40.0, 15.0, 20.0), Vec3::new(40.0, 30.0, 10.0)];
    let r = crate::fillet_radii(&b, &pts.map(|p| (p, 4.0))).unwrap();
    let h = verified(&r, &b, reach(4.0 * 1.5));
    let edges: Vec<usize> = pts.iter().map(|p| edge_at(&b, *p)).collect();
    for e in &edges {
        assert_eq!(with(h, &[edge(*e)]).len(), 1, "{h:?}");
    }
    // The corner patch stands in place of the three edges meeting there.
    let mut corner: Vec<FaceOrigin> = edges.iter().map(|e| edge(*e)).collect();
    corner.sort();
    assert_eq!(with(h, &corner).len(), 1, "{:?}", blends(h));
}

#[test]
fn fillet_a_whole_loop() {
    let b = cube();
    let pts = [Vec3::new(20.0, 0.0, 20.0), Vec3::new(40.0, 15.0, 20.0), Vec3::new(20.0, 30.0, 20.0), Vec3::new(0.0, 15.0, 20.0)];
    let r = crate::fillet(&b, &pts, 3.0).unwrap();
    let h = verified(&r, &b, reach(3.0 * 1.5));
    let mut made: Vec<FaceOrigin> = blends(h).into_iter().flatten().collect();
    made.sort();
    let mut want: Vec<FaceOrigin> = pts.iter().map(|p| edge(edge_at(&b, *p))).collect();
    want.sort();
    assert_eq!(made, want);
}

#[test]
fn fillet_every_edge_of_a_box() {
    let b = cube();
    let pts: Vec<Vec3> = b.edges(TOL).unwrap().iter().map(|e| e.mid).collect();
    let r = crate::fillet(&b, &pts, 2.0).unwrap();
    let h = verified(&r, &b, reach(2.0 * 2.0));
    // Six faces shrunk, twelve cylinders, eight corners of three edges each.
    assert_eq!(changes(h), [0, 6, 0, 0, 20]);
    assert_eq!(blends(h).iter().filter(|o| o.len() == 1).count(), 12);
    assert_eq!(blends(h).iter().filter(|o| o.len() == 3).count(), 8);
}

#[test]
fn fillet_a_rolling_ball_chain() {
    let main = cylinder(Vec3::new(-40.0, 0.0, 0.0), Vec3::X, 15.0, 80.0).unwrap();
    let branch = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 35.0).unwrap();
    let tee = boolean(&main, &branch, BoolOp::Union).unwrap().unwrap();
    let at = Vec3::new(0.0, 10.0, 125f64.sqrt());
    let r = crate::fillet(&tee, &[at], 3.0).unwrap();
    let h = verified(&r, &tee, reach(3.0 * 2.0));
    assert!(!blends(h).is_empty());
    assert!(blends(h).iter().all(|o| o.len() == 1));
}

#[test]
fn fillet_variable_and_chord() {
    let b = cube();
    let at = Vec3::new(20.0, 30.0, 20.0);
    let r = crate::fillet_variable(&b, at, Vec3::new(0.0, 30.0, 20.0), 2.0, 5.0).unwrap();
    let h = verified(&r, &b, reach(5.0));
    assert_eq!(blends(h), [vec![edge(edge_at(&b, at))]]);
    let r = crate::fillet_chord(&b, &[at, Vec3::new(40.0, 15.0, 0.0)], 4.0).unwrap();
    let h = verified(&r, &b, reach(4.0));
    assert_eq!(blends(h).len(), 2);
}

#[test]
fn chamfer_cuts_one_edge() {
    let b = cube();
    let at = Vec3::new(20.0, 30.0, 20.0);
    let r = crate::chamfer(&b, &[at], 4.0).unwrap();
    let h = verified(&r, &b, reach(4.0));
    let chamfer = with(h, &[edge(edge_at(&b, at))]);
    assert_eq!(chamfer.len(), 1, "{h:?}");
    assert_eq!(h.faces[chamfer[0]].change, Change::Generated);
    assert_eq!(r.face_count(), 7);
}

#[test]
fn chamfer_cutters_mitre_at_a_corner() {
    let b = cube();
    let pts = [Vec3::new(20.0, 30.0, 20.0), Vec3::new(40.0, 15.0, 20.0)];
    let r = crate::chamfer(&b, &pts, 3.0).unwrap();
    let h = verified(&r, &b, reach(3.0 * 1.5));
    for p in pts {
        assert_eq!(with(h, &[edge(edge_at(&b, p))]).len(), 1, "{h:?}");
    }
    // The two chamfers meet along the mitre.
    let (a, c) = (edge(edge_at(&b, pts[0])), edge(edge_at(&b, pts[1])));
    assert!(h.edges.iter().any(|e| e.origins == [EdgeOrigin::meet(a, c)]));
}

#[test]
fn chamfer_with_two_sides() {
    let b = cube();
    let at = Vec3::new(20.0, 30.0, 20.0);
    let r = crate::chamfer_sides(&b, &[at], 2.0, crate::ChamferSide::Distance(4.0), false).unwrap();
    let h = verified(&r, &b, reach(4.0));
    assert_eq!(blends(h), [vec![edge(edge_at(&b, at))]]);
}

#[test]
fn delete_a_fillet() {
    let b = cube();
    let r = crate::fillet(&b, &[Vec3::new(20.0, 30.0, 20.0)], 5.0).unwrap();
    let round = with(r.history().unwrap(), &[edge(edge_at(&b, Vec3::new(20.0, 30.0, 20.0)))]);
    let back = crate::delete_faces(&r, &round).unwrap();
    let h = verified(&back, &r, Reach { made: 0.0, moved: 6.0 });
    // Every face is one of the filleted body's, trimmed back out to the sharp edge.
    assert_eq!(h.faces.len(), 6);
    assert!(h.faces.iter().all(|f| f.origins.len() == 1));
    // The faces either side of the round meet again where they met nowhere in its input.
    let (top, back_face) = (face_at(&r, Vec3::new(20.0, 10.0, 20.0)), face_at(&r, Vec3::new(20.0, 30.0, 5.0)));
    let (x, y) = (face(top), face(back_face));
    assert!(h.edges.iter().any(|e| e.origins == [EdgeOrigin::meet(x, y)]));
}

#[test]
fn offset_history_ignores_cylinder_tessellation_phase() {
    let input = cylinder(Vec3::ZERO, Vec3::Z, 1.0, 2.0).unwrap();
    let result = crate::transform(&input, Vec3::ZERO, Vec3::ZERO, Vec3::Z, std::f64::consts::PI / 7.0).unwrap();
    let original = History::identity(&input);
    // Rotation about its axis preserves the radius-1 cylinder and both caps:
    // all three faces have exactly zero separation, hence zero offset origins.
    // The rotation shifts the angular phase of the reference mesh. Chords from
    // different phases do not coincide, so a triangle centroid can be farther
    // than 0.5e-7 from the other mesh despite lying on the same exact support.
    // Refining that mesh changes the old classification as its sagitta shrinks.
    let h = crate::offset_backend::with_offsets(&result, &input, original.clone(), 1e-7).unwrap();
    assert_eq!(h.faces.len(), 3);
    for (actual, expected) in h.faces.iter().zip(&original.faces) {
        assert_eq!(actual.origins, expected.origins);
        assert_eq!(actual.change, Change::Kept);
    }
    let offsets = h.faces.iter().filter(|f| matches!(f.origins.as_slice(), [FaceOrigin::Offset { .. }])).count();
    assert_eq!(offsets, 0);
}

#[test]
fn shell_lines_the_walls_with_offsets() {
    let b = cube();
    let top = Vec3::new(20.0, 15.0, 20.0);
    let r = crate::shell(&b, &[top], 2.0).unwrap();
    // The cavity is 36 x 26 x 18 (the floor 2 thick, the top open).
    assert!((volume(&r) - (24000.0 - 36.0 * 26.0 * 18.0)).abs() < 1e-3, "{}", volume(&r));
    let h = verified(&r, &b, reach(2.0));
    // Five inner walls, each an offset of the face it lines; the top is left as a rim.
    let top = face_at(&b, top);
    for f in (0..6).filter(|f| *f != top) {
        let walls = with(h, &[FaceOrigin::Offset { operand: 0, face: f }]);
        assert_eq!(walls.len(), 1, "{h:?}");
        assert_eq!(h.faces[walls[0]].change, Change::Generated);
    }
    assert!(with(h, &[FaceOrigin::Offset { operand: 0, face: top }]).is_empty());
    assert_eq!(changes(h), [0, 6, 0, 0, 5], "{h:?}");
}

#[test]
fn shell_of_a_body_that_is_not_convex() {
    let b = ell();
    let r = crate::shell(&b, &[Vec3::new(5.0, 5.0, 20.0)], 2.0).unwrap();
    // An inner wall runs past its face by the thickness at a concave corner.
    let h = verified(&r, &b, reach(2.0 * 1.5));
    let offsets = h.faces.iter().filter(|f| matches!(f.origins.as_slice(), [FaceOrigin::Offset { .. }])).count();
    assert_eq!(offsets, 7, "{h:?}");
}

/// A shell of a block with a tab joined on a side: the cavity Cut sews the walls in pieces
/// across its slabs and joins them on their common supports, the history carried through.
#[test]
fn shell_of_a_stepped_body_joins_its_walls() {
    let stock = box_solid(Vec3::new(-20.0, -15.0, 0.0), Vec3::new(20.0, 15.0, 24.0)).unwrap();
    let tab = box_solid(Vec3::new(-12.0, -25.0, 8.0), Vec3::new(-4.0, -15.0, 16.0)).unwrap();
    let b = boolean(&stock, &tab, BoolOp::Union).unwrap().unwrap();
    let r = crate::shell(&b, &[Vec3::new(0.0, 0.0, 24.0)], 1.0).unwrap();
    let h = verified(&r, &b, reach(1.0 * 1.5));
    // Every face of the body but the open top is lined by one inner wall.
    let offsets = h.faces.iter().filter(|f| matches!(f.origins.as_slice(), [FaceOrigin::Offset { .. }])).count();
    assert_eq!(offsets, b.face_count() - 1, "{h:?}");
}

/// A shell of a painted block: the painted face (face 0) comes through as one face on its own
/// support, so the paint has one face to follow, and each of the five inner walls is an offset of
/// the face it lines, as on the plain block (`shell_lines_the_walls_with_offsets`).
#[test]
fn shell_of_a_painted_body() {
    let b = painted_cube();
    let top = Vec3::new(20.0, 15.0, 20.0);
    let r = crate::shell(&b, &[top], 2.0).unwrap();
    let h = verified(&r, &b, reach(2.0));
    assert_eq!(with(h, &[face(0)]).len(), 1, "the painted face is one face: {h:?}");
    let top = face_at(&b, top);
    for f in (0..6).filter(|f| *f != top) {
        let walls = with(h, &[FaceOrigin::Offset { operand: 0, face: f }]);
        assert_eq!(walls.len(), 1, "{h:?}");
        assert_eq!(h.faces[walls[0]].change, Change::Generated);
    }
    assert!(with(h, &[FaceOrigin::Offset { operand: 0, face: top }]).is_empty());
}

/// #42979: a cylinder's wall with a rib is stored in two pieces, split at its seam. One point
/// drafts the whole wall, as both points do.
#[test]
fn one_point_drafts_a_round_wall_stored_in_pieces() {
    let pin = crate::cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
    let rib = box_solid(Vec3::new(0.0, -4.0, 0.0), Vec3::new(16.0, 4.0, 20.0)).unwrap();
    let part = crate::boolean(&pin, &rib, crate::BoolOp::Union).unwrap().unwrap();
    let drafted = crate::draft(&part, &[Vec3::new(-10.0, 0.0, 5.0)], &Plane::XY, Vec3::Z, 1f64.to_radians()).unwrap();
    let volume = crate::measure_mass(&drafted).unwrap().volume;
    assert!((volume - 7098.8982).abs() < 0.01, "{volume}");
}

#[test]
fn draft_tilts_faces() {
    let b = cube();
    let side = Vec3::new(40.0, 15.0, 10.0);
    let r = crate::draft(&b, &[side], &Plane::XY, Vec3::Z, 5f64.to_radians()).unwrap();
    let h = verified(&r, &b, Reach { made: 0.0, moved: 2.0 });
    // The side tilts about its bottom edge (on the neutral plane z = 0); the top and the two
    // faces beside it lose a wedge along their moved edges. The bottom and the opposite side
    // are untouched.
    assert_eq!(changes(h), [2, 4, 0, 0, 0]);
    assert_eq!(with(h, &[face(face_at(&b, side))]).len(), 1);
    // Walls of a body that is not convex.
    let l = ell();
    let wall = Vec3::new(40.0, 7.0, 10.0);
    let r = crate::draft(&l, &[wall], &Plane::XY, Vec3::Z, 5f64.to_radians()).unwrap();
    let h = verified(&r, &l, Reach { made: 0.0, moved: 2.0 });
    assert_eq!(with(h, &[face(face_at(&l, wall))]).len(), 1);
}

/// One turn of a square-section spring about Z, right-handed: the section r 9 to 11, 2 high about
/// z = 0 at the start (+X), pitch 8. Its four helical walls are each stored as two faces that meet at
/// the half turn (-X), where the section's centre is at z = 4 (#11377).
fn square_section_spring() -> Body {
    let xz = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
    let section = Region2 {
        outer: Loop2::polygon(&[Vec2::new(9.0, -1.0), Vec2::new(11.0, -1.0), Vec2::new(11.0, 1.0), Vec2::new(9.0, 1.0)]),
        holes: Vec::new(),
    };
    crate::sweep_helix(&xz, &section, Vec3::ZERO, Vec3::Z, 8.0, 1.0).unwrap()
}

/// A square-section spring's outer cylindrical wall must move radially outwards (#11377).
#[test]
fn offset_outer_wall_of_square_section_spring() {
    let spring = square_section_spring();
    // Halfway round the turn, the section centre is at z = pitch / 2.
    let pick = Vec3::new(-11.0, 0.0, 4.0);
    assert!(spring.face_within(pick, 1e-3).unwrap().is_some(), "outer wall selection");
    std::thread::scope(|scope| {
        let spring = &spring;
        let handles: Vec<_> = [1.0, 2.0, 3.0, 6.6]
            .into_iter()
            .map(|distance| {
                std::thread::Builder::new()
                    .stack_size(16 * 1024 * 1024)
                    .spawn_scoped(scope, move || {
                        let moved = crate::offset_faces(spring, &[pick], distance).unwrap();
                        crate::validation::check_kept(&moved).unwrap();
                        // Integrating the 2 mm high radial section over one turn gives
                        // V = 2 * pi * (R^2 - r^2), independently of pitch; R = 11 + distance.
                        let radius = 11.0 + distance;
                        let want = 2.0 * std::f64::consts::PI * (radius * radius - 9.0 * 9.0);
                        // Keep the original 2 mm regression's bound unchanged. For the added
                        // sizes, boundary area is at most 2*pi*(R²-r²) + 16*(R-r)
                        // + 4*pi*(R+r) + 4*(R-r) < 2000 mm², using
                        // sqrt(r² + (pitch/TAU)²) <= r + pitch/TAU on each helicoid.
                        // The construction's 8e-4 mm surface certificate then permits 1.6 mm³.
                        let bound = if distance == 2.0 { 0.8 } else { 1.6 };
                        assert!((volume(&moved) - want).abs() < bound, "volume {}, expected {want}", volume(&moved));
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// The spring's inner cylindrical wall moves in towards the axis (#11377).
#[test]
fn offset_inner_wall_of_square_section_spring() {
    let spring = square_section_spring();
    let pick = Vec3::new(-9.0, 0.0, 4.0);
    assert!(spring.face_within(pick, 1e-3).unwrap().is_some(), "inner wall selection");
    std::thread::scope(|scope| {
        let handles: Vec<_> = [1.0_f64, 3.0]
            .into_iter()
            .map(|distance| {
                let spring = &spring;
                std::thread::Builder::new()
                    .stack_size(16 << 20)
                    .spawn_scoped(scope, move || {
                        let moved = crate::offset_faces(spring, &[pick], distance).unwrap();
                        crate::validation::check_kept(&moved).unwrap();
                        // The section 2 mm high from r = 9 - distance to 11, over one turn: V = 2 * pi * (11² - r²).
                        let radius = 9.0 - distance;
                        let want = 2.0 * std::f64::consts::PI * (11.0 * 11.0 - radius * radius);
                        // The boundary area is under the 2000 mm² the outer wall's test allows (the body is inside
                        // its largest), so the 8e-4 mm surface certificate permits 1.6 mm³ here too.
                        assert!((volume(&moved) - want).abs() < 1.6, "volume {}, expected {want}", volume(&moved));
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// The spring's upper flank, a helicoid in two half-turn faces, moves along its normal (#11377).
#[test]
fn offset_upper_flank_of_square_section_spring() {
    let spring = square_section_spring();
    // A quarter and three quarters round, 1 mm over the section's centre: one point on each half.
    let picks = [Vec3::new(0.0, 10.0, 3.0), Vec3::new(0.0, -10.0, 7.0)];
    for pick in picks {
        assert!(spring.face_within(pick, 1e-3).unwrap().is_some(), "flank selection");
    }
    let distance = 1.0;
    let moved = crate::offset_faces(&spring, &picks, distance).unwrap();
    crate::validation::check_kept(&moved).unwrap();
    // The flank is z = c φ + 1, c = pitch / 2π. Its unit normal at radius r is (-c, r) / s along φ
    // and z, s = √(r² + c²), so the point `distance` d along it is at R² = r² + (d c / s)², turned
    // back by atan(d c / (r s)) and up by d r / s. It stands h(R) = d r / s + c atan(d c / (r s))
    // over the old flank at its own radius and angle, whatever that angle, and the ends stay on
    // their radial planes. V = 2π ∫ (2 + h(R)) R dR over 9 <= R <= 11, by Simpson's rule (h is
    // smooth: 200 steps leave far less than the bound below).
    let c = 8.0 / std::f64::consts::TAU;
    let height = |outer: f64| {
        let mut r = outer;
        for _ in 0..60 {
            r = (outer * outer - distance * distance * c * c / (r * r + c * c)).sqrt();
        }
        let s = (r * r + c * c).sqrt();
        2.0 + distance * r / s + c * (distance * c / (r * s)).det_atan()
    };
    let step = 2.0 / 200.0;
    let sum: f64 = (0..=200)
        .map(|i| {
            let r = 9.0 + step * f64::from(i);
            let weight = match i {
                0 | 200 => 1.0,
                i if i % 2 == 1 => 4.0,
                _ => 2.0,
            };
            weight * height(r) * r
        })
        .sum();
    let want = std::f64::consts::TAU * sum * step / 3.0;
    // The 8e-4 mm surface certificate over the under 2000 mm² of boundary, as for the outer wall.
    assert!((volume(&moved) - want).abs() < 1.6, "volume {}, expected {want}", volume(&moved));
}

#[test]
fn offset_moves_a_face() {
    let b = ell();
    let top = Vec3::new(5.0, 5.0, 20.0);
    let r = crate::offset_faces(&b, &[top], 3.0).unwrap();
    // The L's plan is 40 x 15 + 15 x 15 = 825; 23 high.
    assert!((volume(&r) - 825.0 * 23.0).abs() < 1e-3, "{}", volume(&r));
    let h = verified(&r, &b, Reach { made: 0.0, moved: 3.0 * 1.1 });
    assert_eq!(h.faces.len(), b.face_count());
    let moved = with(h, &[face(face_at(&b, top))]);
    assert_eq!(moved.len(), 1);
    assert_eq!(h.faces[moved[0]].change, Change::Modified);
    assert!(h.edges.iter().all(|e| matches!(e.origins.as_slice(), [EdgeOrigin::Edge { .. }])));
    // Into the body by its whole height: nothing is left behind the face.
    let e = crate::offset_faces(&b, &[top], -20.0).unwrap_err();
    assert!(e.to_string().contains("no room"), "{e}");
    assert!(e.to_string().contains("the face may move in too far"), "{e}");
}

#[test]
fn transform_face_tracks_the_retrimmed_cap_and_the_stationary_floor() {
    let b = cube();
    let top = Vec3::new(20.0, 15.0, 20.0);
    let floor = Vec3::new(20.0, 15.0, 0.0);
    let raised = crate::transform_face(&b, top, Vec3::Z * 2.0, top, Vec3::Z, 0.0).unwrap();
    let h = verified(&raised, &b, Reach { made: 0.0, moved: 2.1 });
    for (before, after, change) in [(top, top + Vec3::Z * 2.0, Change::Modified), (floor, floor, Change::Kept)] {
        let i = raised.face_at_point(after).unwrap().unwrap();
        assert_eq!(h.faces[i].origins, [face(b.face_at_point(before).unwrap().unwrap())]);
        assert_eq!(h.faces[i].change, change);
    }
}

/// DM-1.1 (tangency-labs/solidcraft#16449): the top of the 40 x 30 x 20 block moved down 25 is
/// refused, and the words say where: the 20 long side edges close at 20 / 25 = 80 % of the
/// move, 20 mm of the 25 mm, at a corner of the block halfway up (z = 10).
#[test]
fn transform_face_refusal_names_the_edge_that_closes_and_how_far_the_move_gets() {
    let b = cube();
    let top = Vec3::new(20.0, 15.0, 20.0);
    let e = crate::transform_face(&b, top, Vec3::Z * -25.0, top, Vec3::Z, 0.0).unwrap_err().to_string();
    // the enclosure's low end is within 25 * 1e-9 below 20, so the bound reads 19.999999 or 20
    assert!(
        e.contains("closes when the move reaches 20 mm of its 25 mm (a move below 19.999999 mm keeps it)")
            || e.contains("closes when the move reaches 20 mm of its 25 mm (a move below 20 mm keeps it)"),
        "{e}"
    );
    assert!(e.contains(", 10), between faces "), "{e}");
}

#[test]
fn transform_face_noop_records_identity_over_the_rounded_input() {
    let b = cube();
    let rounded = crate::fillet(&b, &[Vec3::new(20.0, 30.0, 20.0)], 5.0).unwrap();
    assert!(rounded.rounds().is_some() && rounded.face_count() > b.face_count());
    let top = Vec3::new(20.0, 15.0, 20.0);
    let slide = crate::transform_face(&rounded, top, Vec3::X, top, Vec3::Z, 0.0).unwrap();
    assert!(slide.same(&rounded));
    assert_eq!(slide.history(), Some(&History::identity(&rounded)));
    assert!(slide.rounds().is_none());
}

/// A 60 x 50 x 20 block with a 14 x 10 pocket whose floor is at z 5 (#36367).
fn pocketed() -> Body {
    let block = box_solid(Vec3::ZERO, Vec3::new(60.0, 50.0, 20.0)).unwrap();
    let pocket = box_solid(Vec3::new(17.0, 20.0, 5.0), Vec3::new(31.0, 30.0, 30.0)).unwrap();
    boolean(&block, &pocket, BoolOp::Cut).unwrap().unwrap()
}

/// #36367: a pocket's floor moved onto or out through the underside leaves a through hole, not a
/// pocket that hangs below the block: 60 x 50 x 20 - 14 x 10 x 20 = 57200 in 10 faces. Short of
/// the underside it is the pocket, deeper.
#[test]
fn a_pockets_floor_moved_out_through_the_underside_leaves_a_through_hole() {
    let b = pocketed();
    let floor = Vec3::new(24.0, 25.0, 5.0);
    for (by, want, faces) in [(-4.5, 57270.0, 11), (-5.0, 57200.0, 10), (-5.5, 57200.0, 10), (-9.0, 57200.0, 10)] {
        // sliding the floor in its own plane as well changes nothing
        for side in [0.0, 3.0] {
            let r = crate::transform_face(&b, floor, Vec3::new(side, 0.0, by), floor, Vec3::Z, 0.0).unwrap();
            assert!((r.measured_volume().unwrap() - want).abs() < 1e-7, "{by}: {}", r.measured_volume().unwrap());
            assert_eq!(r.face_count(), faces, "{by}");
            // every face of the result is one of the block's, the walls and the underside included
            let h = r.history().unwrap();
            h.check(&r, &[&b]).unwrap();
            assert!(h.faces.iter().all(|f| matches!(f.origins[..], [FaceOrigin::Face { operand: 0, .. }])), "{by}: {h:?}");
        }
    }
}

/// #36367: with the floor's edge along the pocket's front wall rounded 1.5, the hole keeps what is
/// left of the round: a 14 long bead of (1 - pi / 4) 1.5^2 in the corner, from z 5 to 6.5. The
/// round pocket (radius 5) leaves a round hole.
#[test]
fn a_rounded_or_round_pockets_floor_moved_through_the_underside_leaves_a_through_hole() {
    let quarter = std::f64::consts::FRAC_PI_4;
    let rounded = crate::fillet(&pocketed(), &[Vec3::new(24.0, 20.0, 5.0)], 1.5).unwrap();
    let block = box_solid(Vec3::ZERO, Vec3::new(60.0, 50.0, 20.0)).unwrap();
    let bore = cylinder(Vec3::new(24.0, 25.0, 5.0), Vec3::Z, 5.0, 20.0).unwrap();
    let round = boolean(&block, &bore, BoolOp::Cut).unwrap().unwrap();
    // The floor of the rounded pocket is 8.5 wide: the ledge under the round is left, 1.5 wide.
    let ledge = 14.0 * (1.5 * 5.0 + (1.0 - quarter) * 1.5 * 1.5);
    for (b, want) in [(rounded, 57200.0 + ledge), (round, 60000.0 - 100.0 * quarter * 20.0)] {
        for by in [-5.0, -5.5] {
            let floor = Vec3::new(24.0, 25.0, 5.0);
            let r = crate::transform_face(&b, floor, Vec3::Z * by, floor, Vec3::Z, 0.0).unwrap();
            assert!((r.measured_volume().unwrap() - want).abs() < 1e-6, "{by}: {} not {want}", r.measured_volume().unwrap());
        }
    }
}

/// #36367: a floor moved past a bore under it takes away only the material there was. The bore
/// (radius 1, along the block at z 2.5) had 14 of its length under the pocket. Offset Face runs
/// the same operation.
#[test]
fn a_pockets_floor_moved_past_a_bore_counts_the_bore_once() {
    let bore = cylinder(Vec3::new(-1.0, 25.0, 2.5), Vec3::X, 1.0, 62.0).unwrap();
    let b = boolean(&pocketed(), &bore, BoolOp::Cut).unwrap().unwrap();
    let floor = Vec3::new(24.0, 25.0, 5.0);
    let want = 60000.0 - 14.0 * 10.0 * 19.5 - std::f64::consts::PI * (60.0 - 14.0);
    let turned = crate::transform_face(&b, floor, Vec3::Z * -4.5, floor, Vec3::Z, 0.0).unwrap();
    let offset = crate::offset_faces(&b, &[floor], -4.5).unwrap();
    for r in [turned, offset] {
        assert!((r.measured_volume().unwrap() - want).abs() < 1e-6, "{} not {want}", r.measured_volume().unwrap());
        r.history().unwrap().check(&r, &[&b]).unwrap();
    }
}

/// #38145: a face that comes to lie on another piece, or a wall that comes to lie along one, is
/// joined to it: a cut through both, and the body's area, take no wall between them. Beside a 20
/// cube lie pieces 2 x 5 x 5 from 22 to 24 and from 25 to 27; beside a 12 x 12 x 16 block, one that
/// only touches the wall the move makes longer.
#[test]
fn a_piece_a_moved_face_or_its_wall_comes_to_touch_is_joined() {
    let block = |lo: [f64; 3], size: [f64; 3]| {
        let lo = Vec3::from(lo);
        box_solid(lo, lo + Vec3::from(size)).unwrap()
    };
    let with = |a: &Body, b: &Body| boolean(a, b, BoolOp::Union).unwrap().unwrap();
    let small = [2.0, 5.0, 5.0];
    let two = with(&with(&block([0.0; 3], [20.0; 3]), &block([22.0, 5.0, 5.0], small)), &block([25.0, 5.0, 5.0], small));
    let along = with(&block([0.0; 3], [12.0, 12.0, 16.0]), &block([12.0, 24.0, 12.0], [8.0; 3]));
    // what the piece adds: its sides; its end is as large as what it covers
    for (what, b, at, by, volume, area, faces) in [
        ("the near face of the second", &two, [20.0, 10.0, 10.0], 5.0, 10_050.0, 2.0 * 400.0 + 4.0 * 500.0 + 40.0, 11),
        ("the far face of the second", &two, [20.0, 10.0, 10.0], 7.0, 10_800.0, 2.0 * 400.0 + 4.0 * 540.0, 6),
        // a 4 x 4 corner of the piece's side lies on the wall
        ("a piece along the wall", &along, [3.0, 12.0, 7.0], 16.0, 5376.0 + 512.0, 2.0 * (336.0 + 192.0 + 448.0) + 384.0 - 32.0, 12),
    ] {
        let r = crate::offset_faces(b, &[Vec3::from(at)], by).unwrap_or_else(|e| panic!("{what}: {e}"));
        let got: f64 = (0..r.face_count()).map(|f| r.face_area(f).unwrap().unwrap()).sum();
        assert!((r.measured_volume().unwrap() - volume).abs() < 1e-6, "{what}: {} not {volume}", r.measured_volume().unwrap());
        assert!((got - area).abs() < 1e-6, "{what}: area {got} not {area}");
        assert_eq!((r.face_count(), r.shell_count(), r.lumps().unwrap().len()), (faces, 1, 1), "{what}");
        r.history().unwrap().check(&r, &[b]).unwrap();
    }
}

/// #38507 review: in the 30 hollow of a 40 cube, an 8 x 13.5 post 6 deep has its face moved 18 over a
/// 4 x 6 x 1 piece with two sides flush with the post's. The kernel's move refuses that; it is one bar
/// of 24, which holds the piece whole.
#[test]
fn a_face_moved_over_a_flush_piece_in_a_closed_hollow_builds() {
    let block = |lo: [f64; 3], size: [f64; 3]| {
        let lo = Vec3::from(lo);
        box_solid(lo, lo + Vec3::from(size)).unwrap()
    };
    let with = |a: &Body, b: &Body| boolean(a, b, BoolOp::Union).unwrap().unwrap();
    let walls = boolean(&block([-20.0; 3], [40.0; 3]), &block([-15.0; 3], [30.0; 3]), BoolOp::Cut).unwrap().unwrap();
    let post = with(&walls, &block([-9.0, -5.0, -7.0], [6.0, 8.0, 13.5]));
    let b = with(&post, &block([-1.0, -5.0, 5.5], [4.0, 6.0, 1.0]));
    let r = crate::offset_faces(&b, &[Vec3::new(-3.0, -1.0, 0.0)], 18.0).unwrap();
    let want = 64_000.0 - 27_000.0 + 24.0 * 8.0 * 13.5;
    assert!((r.measured_volume().unwrap() - want).abs() < 1e-6, "{} not {want}", r.measured_volume().unwrap());
    r.history().unwrap().check(&r, &[&b]).unwrap();
}

/// #39345: two boxes in one body, whole faces on each other at x = 8.427. Their sizes and the notch cut into
/// the taller one are those of part 3387 of a set of random boxes. Where only the taller one's face lies, it moves by
/// 0.25 and adds what lies beside the lower box. Where both lie, the point does not tell which is meant,
/// and the two give different bodies: refused. Of two boxes of one size each face goes into the other box,
/// and either way nothing is added.
#[test]
fn a_face_picked_where_two_solids_touch_moves_only_where_it_does_not_matter_which() {
    let block = |lo: [f64; 3], hi: [f64; 3]| box_solid(lo.into(), hi.into()).unwrap();
    let beside = |a: &Body, b: &Body| {
        let both = solidcore_record::brep::part::compound(&[a.record(), b.record()]).unwrap();
        Body::from_record(both.brep).unwrap()
    };
    let (x, y) = (8.427, 3.068);
    let low = block([0.0; 3], [x, y, 4.927]);
    let notch = block([x, 0.0, 2.082], [17.986, 1.377, 4.36]);
    let cut = |b: &Body| boolean(b, &notch, BoolOp::Cut).unwrap().unwrap();
    let steps = cut(&beside(&block([x, 0.0, 0.0], [17.508, y, 11.507]), &low));
    let same = cut(&beside(&block([x, 0.0, 0.0], [17.508, y, 4.927]), &low));
    let moved = |b: &Body, z: f64| crate::offset_faces(b, &[Vec3::new(x, 2.0, z)], 0.25);
    let grew = |b: &Body, r: &Body| r.measured_volume().unwrap() - b.measured_volume().unwrap();
    let one = moved(&steps, 9.0).unwrap();
    assert!((grew(&steps, &one) - 0.25 * y * (11.507 - 4.927)).abs() < 1e-6, "{}", grew(&steps, &one));
    let two = moved(&steps, 1.0).unwrap_err().to_string();
    assert!(two.contains("two faces of the body lie on each other at the picked point"), "{two}");
    // Transform Face, with the lower box listed first: its face would go into the taller box, and the taller box's
    // face into its own
    let turned = beside(&low, &block([x, 0.0, 0.0], [17.508, y, 11.507]));
    // the lower box's top goes up along the taller box: the two stay two solids, as the kernel's own move has them
    let up = crate::offset_faces(&turned, &[Vec3::new(4.0, 2.0, 4.927)], 0.25).unwrap();
    assert!((grew(&turned, &up) - 0.25 * x * y).abs() < 1e-6, "{}", grew(&turned, &up));
    assert_eq!(up.material_region_count(), 2);
    let by = Vec3::new(0.25, 0.0, 0.0);
    let two = crate::transform_face(&turned, Vec3::new(x, 2.0, 1.0), by, Vec3::ZERO, Vec3::Z, 0.0).unwrap_err().to_string();
    assert!(two.contains("two faces of the body lie on each other at the picked point"), "{two}");
    let either = moved(&same, 1.0).unwrap();
    assert!(grew(&same, &either).abs() < 1e-6, "{}", grew(&same, &either));
}

/// #37519 with #38507: a round beside a face moved over a separate piece. In the hollow of the test
/// above, the post has an edge along the move rounded by 1, away from the flush piece: the kernel's
/// move refuses, the swept space makes the body, and no round is told of. A block with an edge
/// rounded by 2, its side moved past a bar that sticks out: the kernel moves it, the swept space
/// makes the body again, and the round the kernel extended is still told of.
#[test]
fn a_round_beside_a_face_moved_over_a_piece_goes_along() {
    let block = |lo: [f64; 3], size: [f64; 3]| {
        let lo = Vec3::from(lo);
        box_solid(lo, lo + Vec3::from(size)).unwrap()
    };
    let with = |a: &Body, b: &Body| boolean(a, b, BoolOp::Union).unwrap().unwrap();
    // what a round of radius 1 takes off an edge, for each mm of it
    let off = 1.0 - std::f64::consts::FRAC_PI_4;
    let walls = boolean(&block([-20.0; 3], [40.0; 3]), &block([-15.0; 3], [30.0; 3]), BoolOp::Cut).unwrap().unwrap();
    let post = crate::fillet(&block([-9.0, -5.0, -7.0], [6.0, 8.0, 13.5]), &[Vec3::new(-6.0, 3.0, 6.5)], 1.0).unwrap();
    let refused = with(&with(&walls, &post), &block([-1.0, -5.0, 5.5], [4.0, 6.0, 1.0]));
    let bar = crate::fillet(&block([-30.0, 0.0, 0.0], [30.0, 25.0, 25.0]), &[Vec3::new(-15.0, 0.0, 0.0)], 2.0).unwrap();
    let settled = with(&bar, &block([-60.0, 5.0, 10.0], [5.0, 25.0, 10.0]));
    for (what, b, at, by, want, told) in [
        ("the kernel refuses", refused, [-3.0, -1.0, 0.0], 18.0, 64_000.0 - 27_000.0 + 24.0 * (8.0 * 13.5 - off), 0),
        ("the kernel moves it", settled, [-30.0, 9.0, 11.0], 35.0, 65.0 * (625.0 - 4.0 * off) + 250.0, 1),
    ] {
        let at = Vec3::from(at);
        let face = b.face_within(at, 1e-6).unwrap().unwrap();
        let (sb, order) = crate::native::smlib_operand_ordered(&b).unwrap();
        let index = order.filter(|o| !o.faces.is_empty()).map_or(face, |o| o.faces.iter().position(|&f| f == face).unwrap());
        assert_eq!(sb.tagged(0).unwrap().offset_faces_by_index(&[index], by).is_err(), told == 0, "{what}");
        let r = crate::offset_faces(&b, &[at], by).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!((r.measured_volume().unwrap() - want).abs() < 1e-6, "{what}: {} not {want}", r.measured_volume().unwrap());
        assert_eq!(crate::extended_rounds(&r).len(), told, "{what}");
        r.history().unwrap().check(&r, &[&b]).unwrap();
    }
}

/// #38490: a face moved partly over a separate piece of its body, over one that is flush with its
/// walls, or along another piece adds the space there was. Beside a 30 x 25 x 25 block: a bar the
/// face passes that sticks out of the block's wall by 5; a post its walls are flush with. Above
/// a 20 x 15 x 20 block, with a small cube there too, a 5 thick plate just past its side comes down
/// along it. Each came out
/// with one piece taken away instead.
#[test]
fn a_face_moved_partly_over_or_along_a_separate_piece_leaves_that_piece() {
    let block = |lo: [f64; 3], size: [f64; 3]| {
        let lo = Vec3::from(lo);
        box_solid(lo, lo + Vec3::from(size)).unwrap()
    };
    let with = |a: &Body, b: &Body| boolean(a, b, BoolOp::Union).unwrap().unwrap();
    let past = with(&block([-30.0, 0.0, 0.0], [30.0, 25.0, 25.0]), &block([-60.0, 5.0, 10.0], [5.0, 25.0, 10.0]));
    let flush = with(&block([0.0, 0.0, -20.0], [25.0, 20.0, 20.0]), &block([10.0, 10.0, -45.0], [15.0, 10.0, 15.0]));
    let above = with(&block([20.0, 0.0, 30.0], [5.0, 20.0, 20.0]), &block([10.0, 0.0, 45.0], [5.0; 3]));
    let beside = with(&block([0.0; 3], [20.0, 15.0, 20.0]), &above);
    let round = with(&block([0.0; 3], [20.0; 3]), &cylinder(Vec3::new(25.0, 20.0, 10.0), Vec3::X, 4.0, 5.0).unwrap());
    let half = std::f64::consts::PI * 8.0;
    for (what, b, at, by, want) in [
        ("a bar that sticks out", past, [-30.0, 9.0, 11.0], 35.0, 65.0 * 625.0 + 250.0),
        ("a post flush with two walls", flush, [8.0, 7.0, -20.0], 25.0, 25.0 * 20.0 * 45.0),
        ("a plate along a wall", beside, [22.0, 7.0, 30.0], 30.0, 6000.0 + 5000.0 + 125.0),
        ("a pin half in the wall", round, [20.0, 7.0, 3.0], 20.0, 40.0 * 400.0 + half * 5.0),
    ] {
        assert!(b.lumps().unwrap().len() > 1, "{what}");
        let r = crate::offset_faces(&b, &[Vec3::from(at)], by).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!((r.measured_volume().unwrap() - want).abs() < 1e-6, "{what}: {} not {want}", r.measured_volume().unwrap());
        r.history().unwrap().check(&r, &[&b]).unwrap();
    }
}

/// #39890: a 9.356 chamfer round the top of a block opens its box-shaped cavity, at the front just
/// above the floor, and leaves what was over the cavity as a separate piece. The floor moved up ends
/// on the chamfer: past the front wall's end, at 0.062 up, the space over it is outside the part.
/// The space the whole floor swept, joined to the body, filled that too: 0.338^2 / 2 for each mm.
///
/// By hand: at each height the block's section less what of the cavity's is in it, both rectangles
/// with sides straight in the height, so Simpson's rule on each piece between the heights where the
/// chamfer passes a wall is exact.
#[test]
fn a_cavitys_floor_moved_up_past_a_chamfers_edge_ends_on_the_chamfer() {
    let (size, lo) = (Vec3::new(36.078, 33.949, 25.895), Vec3::new(1.693, 0.928, 17.405));
    let hi = lo + Vec3::new(32.06, 31.719, 7.396);
    let d = 9.356;
    let block = boolean(&box_solid(Vec3::ZERO, size).unwrap(), &box_solid(lo, hi).unwrap(), BoolOp::Cut).unwrap().unwrap();
    let (x, y, z) = (size.x, size.y, size.z);
    let rim = [Vec3::new(x, y / 2.0, z), Vec3::new(x / 2.0, 0.0, z), Vec3::new(0.0, y / 2.0, z), Vec3::new(x / 2.0, y, z)];
    let b = crate::chamfer(&block, &rim, d).unwrap();
    assert_eq!(b.shell_count(), 2);
    for by in [0.0, -0.4, 0.05, 0.4, 3.0] {
        let floor = Vec3::new(17.723, 16.7875, lo.z);
        let r = if by == 0.0 { b.clone() } else { crate::offset_faces(&b, &[floor], by).unwrap() };
        let (from, start) = (lo.z + by, z - d);
        let area = |h: f64| {
            let i = f64::max(h - start, 0.0);
            let open = |lo: f64, hi: f64, size: f64| f64::max(hi.min(size - i) - lo.max(i), 0.0);
            let cavity = if h > from && h < hi.z { open(lo.x, hi.x, x) * open(lo.y, hi.y, y) } else { 0.0 };
            (x - 2.0 * i) * (y - 2.0 * i) - cavity
        };
        let mut heights = vec![0.0, start, from, hi.z, z];
        heights.extend([lo.x, lo.y, x - hi.x, y - hi.y].map(|wall| start + wall));
        heights.sort_by(f64::total_cmp);
        let mut want = 0.0;
        for piece in heights.windows(2) {
            // just inside the ends, where the section jumps
            let (p, q) = (piece[0] + 1e-12, piece[1] - 1e-12);
            want += (piece[1] - piece[0]) / 6.0 * (area(p) + 4.0 * area(p.midpoint(q)) + area(q));
        }
        let got = r.measured_volume().unwrap();
        assert!((got - want).abs() < 1e-6, "{by}: {got} not {want}");
        if by != 0.0 {
            r.history().unwrap().check(&r, &[&b]).unwrap();
        }
    }
}

/// #39890: a round cavity beside a corner where two chamfers meet, opened by both. The edge the
/// chamfers cut on its wall is lowest between its ends, so its floor can pass that place and still
/// be under both ends and the middle. The floor moved short of the edge is the block drawn with the
/// higher floor; moved past its lowest point it is that too, or refused, with no wedge left outside
/// the chamfers.
#[test]
fn a_round_cavitys_floor_moved_past_the_lowest_point_of_its_edge_leaves_no_wedge() {
    let (x, y, z) = (53.679, 28.6171, 30.4274);
    let (axis, r, floor) = (Vec3::new(4.9337, 4.8723, 0.0), 4.5848, 22.3589);
    let rim = [Vec3::new(x / 2.0, 0.0, z), Vec3::new(0.0, y / 2.0, z), Vec3::new(x / 2.0, y, z), Vec3::new(x, y / 2.0, z)];
    let block = crate::chamfer(&box_solid(Vec3::ZERO, Vec3::new(x, y, z)).unwrap(), &rim, 7.0351).unwrap();
    let hollow = box_solid(Vec3::new(32.2074, 17.1703, 1.5), Vec3::new(36.2074, 21.1703, 4.5)).unwrap();
    let block = boolean(&block, &hollow, BoolOp::Cut).unwrap().unwrap();
    let drawn = |from: f64| {
        let cavity = crate::cylinder(axis + Vec3::Z * from, Vec3::Z, r, 31.4274 - from).unwrap();
        boolean(&block, &cavity, BoolOp::Cut).unwrap().unwrap()
    };
    let volume = |b: &Body| b.measured_volume().unwrap();
    let b = drawn(floor);
    assert_eq!(b.shell_count(), 2);
    let moved = |by: f64| crate::offset_faces(&b, &[Vec3::new(6.9969, 7.1647, floor)], by);
    let short = volume(&moved(1.0).unwrap());
    assert!((short - volume(&drawn(floor + 1.0))).abs() < 1e-6, "{short}");
    let want = volume(&drawn(floor + 1.8209));
    assert!((want - 42903.3181).abs() < 1e-3, "{want}");
    match moved(1.8209) {
        Ok(past) => assert!((volume(&past) - want).abs() < 1e-6, "{} not {want}", volume(&past)),
        Err(e) => assert!(e.to_string().contains("the face can't be moved by this amount"), "{e}"),
    }
}

/// #36367: a boss's top moved down onto the block leaves the block, and one moved out through a
/// plate over it is one body with the plate where they meet.
#[test]
fn a_bosss_top_moved_onto_the_block_or_through_a_plate() {
    let block = box_solid(Vec3::ZERO, Vec3::new(60.0, 50.0, 20.0)).unwrap();
    let boss = box_solid(Vec3::new(17.0, 20.0, 20.0), Vec3::new(31.0, 30.0, 26.0)).unwrap();
    let b = boolean(&block, &boss, BoolOp::Union).unwrap().unwrap();
    let top = Vec3::new(24.0, 25.0, 26.0);
    let level = crate::transform_face(&b, top, Vec3::Z * -6.0, top, Vec3::Z, 0.0).unwrap();
    assert!((level.measured_volume().unwrap() - 60000.0).abs() < 1e-6, "{} in {} faces", level.measured_volume().unwrap(), level.face_count());
    // A post up the side carries a plate from z 30 to 34 over all of the block.
    let post = box_solid(Vec3::new(50.0, 0.0, 20.0), Vec3::new(60.0, 50.0, 30.0)).unwrap();
    let plate = box_solid(Vec3::new(0.0, 0.0, 30.0), Vec3::new(60.0, 50.0, 34.0)).unwrap();
    let c = boolean(&boolean(&b, &post, BoolOp::Union).unwrap().unwrap(), &plate, BoolOp::Union).unwrap().unwrap();
    let was = 60000.0 + 840.0 + 5000.0 + 12000.0;
    for (by, more) in [(3.0, 420.0), (4.0, 560.0), (6.0, 560.0), (10.0, 14.0 * 10.0 * (4.0 + 2.0))] {
        let r = crate::transform_face(&c, top, Vec3::Z * by, top, Vec3::Z, 0.0).unwrap();
        assert!((r.measured_volume().unwrap() - was - more).abs() < 1e-6, "{by}: {}", r.measured_volume().unwrap() - was);
    }
}

/// #40942: a blind hole's floor moved past the hole's mouth stands on the block as a boss, as Press
/// Pull makes it. A 40 x 40 x 20 block with a hole of radius 6, 10 deep: the hole is gone and the
/// boss's side and top are all that is left of it. The same for a square pocket, for a hole with a
/// wider one above it (past the small one's end its floor is a boss in the wide one), for a hole
/// open at the block's side (the boss's flat side is one face with the block's), and for the block
/// turned and far from the origin. By hand: the space the floor swept, and the boss's side.
#[test]
fn a_blind_holes_floor_moved_past_its_mouth_is_a_boss() {
    let block = box_solid(Vec3::ZERO, Vec3::new(40.0, 40.0, 20.0)).unwrap();
    let cut = |a: &Body, b: &Body| boolean(a, b, BoolOp::Cut).unwrap().unwrap();
    let floor = Vec3::new(20.0, 20.0, 10.0);
    let hole = cut(&block, &cylinder(floor, Vec3::Z, 6.0, 10.0).unwrap());
    let square = cut(&block, &box_solid(Vec3::new(14.0, 14.0, 10.0), Vec3::new(26.0, 26.0, 20.0)).unwrap());
    let stepped = cut(&hole, &cylinder(Vec3::new(20.0, 20.0, 15.0), Vec3::Z, 9.0, 5.0).unwrap());
    // the hole's axis 3 inside the side at y = 17: a third of the round is outside
    let open = cut(&box_solid(Vec3::new(0.0, 17.0, 0.0), Vec3::new(40.0, 57.0, 20.0)).unwrap(), &cylinder(floor, Vec3::Z, 6.0, 10.0).unwrap());
    let (disc, round) = (std::f64::consts::PI * 36.0, std::f64::consts::TAU * 6.0);
    let (half, chord) = (std::f64::consts::PI * 2.0 / 3.0, 2.0 * 27f64.sqrt());
    let area = |b: &Body| (0..b.face_count()).map(|f| b.face_area(f).unwrap().unwrap()).sum::<f64>();
    let (axis, way) = (Vec3::new(2.0, 3.0, 5.0), Vec3::new(20_000.0, -5_000.0, 7_000.0));
    let far = |b: &Body| crate::transform(b, way, floor, axis, 0.7).unwrap();
    // the depth, the floor, its outline, the area without the hole and the faces: as many as before
    // the move (the kernel's cut leaves the open hole's wall in two, so the boss has two there too)
    for (what, b, deep, base, rim, without, faces) in [
        ("a round hole", &hole, 10.0, disc, round, 6400.0, 8),
        ("a square pocket", &square, 10.0, 144.0, 48.0, 6400.0, 11),
        ("a hole under a wider one", &stepped, 5.0, disc, round, 6400.0 + std::f64::consts::TAU * 9.0 * 5.0, 10),
        ("a hole open at the side", &open, 10.0, 36.0 * half + 1.5 * chord, 12.0 * half + chord, 6400.0, 9),
    ] {
        for by in [deep + 0.001, deep + 0.5, 12.0, 13.0, 40.0] {
            for (b, at) in [(b.clone(), floor), (far(b), floor + way)] {
                let r = crate::offset_faces(&b, &[at], by).unwrap_or_else(|e| panic!("{what} by {by}: {e}"));
                let want = b.measured_volume().unwrap() + base * by;
                let got = r.measured_volume().unwrap();
                assert!((got - want).abs() < 1e-6, "{what} by {by}: {got} not {want}");
                let want = without + rim * (by - deep);
                assert!((area(&r) - want).abs() < 1e-6, "{what} by {by}: area {} not {want}", area(&r));
                assert_eq!((b.face_count(), r.face_count(), r.material_region_count()), (faces, faces, 1), "{what} by {by}");
                assert!(r.validity().is_empty(), "{what} by {by}: {:?}", r.validity());
                r.history().unwrap().check(&r, &[&b]).unwrap();
            }
        }
    }
}

/// #40942 review: a hole's wall split into faces is one wall of the boss its floor becomes, and that
/// wall descends from all of them.
#[test]
fn a_boss_past_a_split_wall_descends_from_each_piece() {
    let block = box_solid(Vec3::ZERO, Vec3::new(40.0, 40.0, 20.0)).unwrap();
    let floor = Vec3::new(20.0, 20.0, 10.0);
    let hole = boolean(&block, &cylinder(floor, Vec3::Z, 6.0, 10.0).unwrap(), BoolOp::Cut).unwrap().unwrap();
    let round = |b: &Body| -> Vec<usize> { (0..b.face_count()).filter(|&f| b.planar_face(f).is_none()).collect() };
    let middle = Plane { origin: floor, ..Plane::YZ };
    let split = crate::split_faces(&hole, &round(&hole), &crate::SplitTool::Plane(middle)).unwrap();
    let walls = round(&split);
    // (three pieces: one half holds the cylinder's seam)
    assert_eq!(walls.len(), 3);
    let r = crate::offset_faces(&split, &[floor], 12.0).unwrap();
    let want = 32000.0 + std::f64::consts::PI * 36.0 * 2.0;
    assert!((r.measured_volume().unwrap() - want).abs() < 1e-6);
    let history = r.history().unwrap();
    history.check(&r, &[&split]).unwrap();
    let mut named: Vec<usize> = round(&r)
        .into_iter()
        .flat_map(|f| history.faces[f].origins.clone())
        .filter_map(|o| if let FaceOrigin::Face { operand: 0, face } = o { Some(face) } else { None })
        .collect();
    named.sort_unstable();
    named.dedup();
    assert_eq!(named, walls);
}

/// #40942: with a leaning wall beside it (a chamfer at the foot of the hole), or a chamfer at the
/// mouth, the space the floor sweeps past the mouth is not its own shape: refused, and no limit is
/// named that is more than the distance asked for.
#[test]
fn a_floor_with_a_chamfer_on_its_way_out_is_refused_with_no_false_limit() {
    let block = box_solid(Vec3::ZERO, Vec3::new(40.0, 40.0, 20.0)).unwrap();
    let floor = Vec3::new(20.0, 20.0, 10.0);
    let cut = |tool: &Body| boolean(&block, tool, BoolOp::Cut).unwrap().unwrap();
    let hole = cut(&cylinder(floor, Vec3::Z, 6.0, 10.0).unwrap());
    let square = cut(&box_solid(Vec3::new(14.0, 14.0, 10.0), Vec3::new(26.0, 26.0, 20.0)).unwrap());
    let slot = cut(&box_solid(Vec3::new(-1.0, 14.0, 10.0), Vec3::new(41.0, 26.0, 20.0)).unwrap());
    for (b, z) in [&hole, &square, &slot].into_iter().flat_map(|b| [(b, 10.0), (b, 20.0)]) {
        let side = if std::ptr::eq(b, &slot) { Vec3::new(20.0, 26.0, z) } else { Vec3::new(26.0, 20.0, z) };
        let b = crate::chamfer(b, &[side], 1.0).unwrap();
        for by in [11.5, 14.0] {
            let e = crate::offset_faces(&b, &[floor], by).map(|r| r.measured_volume()).unwrap_err().to_string();
            assert!(!e.contains("less than"), "{z} {by}: {e}");
        }
    }
}

/// #36367: where the pocket's walls are drafted, or the floor turns, the space the floor sweeps is
/// not its own shape, so a floor all through the underside is refused in words; short of it, it
/// moves. A turned floor that only partly passes the underside is cut there by the kernel itself.
#[test]
fn a_drafted_or_turned_floor_through_the_underside_is_refused() {
    let walls = [Vec3::new(17.0, 25.0, 12.0), Vec3::new(31.0, 25.0, 12.0)];
    let drafted = crate::draft(&pocketed(), &walls, &Plane { origin: Vec3::Z * 20.0, ..Plane::XY }, Vec3::Z, 0.1).unwrap();
    let floor = Vec3::new(24.0, 25.0, 5.0);
    let moved = |b: &Body, by: f64, angle: f64| crate::transform_face(b, floor, Vec3::Z * by, floor, Vec3::Y, angle);
    for (b, by, angle) in [(&drafted, -5.5, 0.0), (&pocketed(), -9.0, 0.2)] {
        let e = moved(b, by, angle).map(|r| r.measured_volume()).unwrap_err().to_string();
        assert!(e.contains("transform face: the face would pass through another face of the body; try a smaller distance or angle"), "{e}");
    }
    let volume = |b: &Body| b.measured_volume().unwrap();
    // the turned floor keeps its height at its middle line, so the volume is the flat one's
    let turned = volume(&moved(&pocketed(), -1.0, 0.2).unwrap());
    assert!((turned - (60000.0 - 14.0 * 10.0 * 16.0)).abs() < 1e-6, "{turned}");
    // 7 from the middle line the floor is 7 tan 0.2 lower: past the underside from 0.5 / tan 0.2
    // on, a wedge the pocket has nothing to take away from
    let slope = cad_geom::det::tan(0.2);
    let low = 7.0 * slope - 0.5;
    let partly = volume(&moved(&pocketed(), -4.5, 0.2).unwrap());
    let want = 60000.0 - 14.0 * 10.0 * 19.5 + 10.0 * low * low / (2.0 * slope);
    assert!((partly - want).abs() < 1e-6, "{partly} not {want}");
    assert!(volume(&moved(&drafted, -4.0, 0.0).unwrap()) < volume(&drafted));
}

/// #36367 review: what the floor passes lies in the space it swept though the floor itself is back
/// in the material. A bore (radius 1 at z 2.5) under a floor that turns 2 degrees or under
/// drafted walls is refused; the same moves with nothing under the floor build. A closed hollow
/// (a ball of radius 1.5) that the floor passes whole is part of the pocket then, and gone: the
/// floor 4.5 lower at z 0.5 leaves 60000 - 14 x 10 x 19.5 (#37378).
#[test]
fn a_floor_turned_or_drafted_past_a_bore_is_refused_and_past_a_hollow_opens_it() {
    let walls = [Vec3::new(17.0, 25.0, 12.0), Vec3::new(31.0, 25.0, 12.0)];
    let bore = cylinder(Vec3::new(-1.0, 25.0, 2.5), Vec3::X, 1.0, 62.0).unwrap();
    let bored = boolean(&pocketed(), &bore, BoolOp::Cut).unwrap().unwrap();
    let draft = |b: &Body| crate::draft(b, &walls, &Plane { origin: Vec3::Z * 20.0, ..Plane::XY }, Vec3::Z, 6_f64.to_radians()).unwrap();
    let ball = crate::sphere(Vec3::new(24.0, 25.0, 2.5), 1.5).unwrap();
    let hollow = boolean(&pocketed(), &ball, BoolOp::Cut).unwrap().unwrap();
    let floor = Vec3::new(24.0, 25.0, 5.0);
    let moved = |b: &Body, by: f64, turn: f64| crate::transform_face(b, floor, Vec3::Z * by, floor, Vec3::Y, turn.to_radians());
    for (b, by, turn) in [(&bored, -4.2, 2.0), (&draft(&bored), -4.5, 0.0)] {
        let e = moved(b, by, turn).map(|r| r.measured_volume()).unwrap_err().to_string();
        assert!(e.contains("the face would pass through another face of the body"), "{by} {turn}: {e}");
    }
    let past = volume(&moved(&hollow, -4.5, 0.0).unwrap());
    let want = 60000.0 - 14.0 * 10.0 * 19.5;
    assert!((past - want).abs() < 1e-6, "{past} not {want}");
    // clear of the bore and the hollow, or with neither there
    for (b, by, turn) in
        [(&bored, -0.5, 2.0), (&draft(&bored), -1.0, 0.0), (&hollow, -0.5, 0.0), (&pocketed(), -4.2, 2.0), (&draft(&pocketed()), -4.5, 0.0)]
    {
        assert!(moved(b, by, turn).is_ok(), "{by} {turn}");
    }
}

/// #36367 review: a slot (2 x 1) or a pocket from the side that the turned floor passes whole, off
/// the floor's middle and reaching out past the floor on both sides or on one, is refused; so is
/// a bore that a drafted pocket's floor passes to land on the underside itself. With nothing
/// passed the same moves build.
#[test]
fn a_floor_moved_past_a_slot_or_onto_the_underside_past_a_bore_is_refused() {
    let cut = |a: &Body, b: &Body| boolean(a, b, BoolOp::Cut).unwrap().unwrap();
    let slot = box_solid(Vec3::new(18.0, -1.0, 3.0), Vec3::new(20.0, 51.0, 4.0)).unwrap();
    let side = box_solid(Vec3::new(-1.0, 21.5, 3.0), Vec3::new(22.0, 23.5, 4.0)).unwrap();
    let bore = cylinder(Vec3::new(-1.0, 25.0, 2.5), Vec3::X, 1.0, 62.0).unwrap();
    let walls = [Vec3::new(17.0, 25.0, 12.0), Vec3::new(31.0, 25.0, 12.0)];
    let draft = |b: &Body| crate::draft(b, &walls, &Plane { origin: Vec3::Z * 20.0, ..Plane::XY }, Vec3::Z, 6_f64.to_radians()).unwrap();
    let floor = Vec3::new(24.0, 25.0, 5.0);
    let moved = |b: &Body, by: f64, turn: f64| crate::transform_face(b, floor, Vec3::Z * by, floor, Vec3::Y, turn.to_radians());
    for (b, by, turn) in [(cut(&pocketed(), &slot), -4.0, 2.0), (cut(&pocketed(), &side), -4.0, 2.0), (draft(&cut(&pocketed(), &bore)), -5.0, 0.0)] {
        let e = moved(&b, by, turn).map(|r| r.measured_volume()).unwrap_err().to_string();
        assert!(e.contains("the face would pass through another face of the body"), "{by} {turn}: {e}");
    }
    for (b, by, turn) in [(cut(&pocketed(), &slot), -0.5, 2.0), (pocketed(), -4.0, 2.0), (draft(&pocketed()), -5.0, 0.0)] {
        assert!(moved(&b, by, turn).is_ok(), "{by} {turn}");
    }
}

/// #36753: a bore that runs through the pocket's floor keeps the turned floor from closing, and
/// the move is refused with a closed hollow under the floor (a ball, or a box) as it is without
/// one: the block's open skin was dropped and the hollow, filled, came back as the part (0.38 and
/// 10.4 for a block of 57000). Short of the hollow, with no bore, the move builds: the floor
/// keeps its height at its middle line, so 60000 - 13.86 x 11.39 x (15.64 + 1) less the ball.
#[test]
fn a_hollow_under_a_floor_that_does_not_close_is_not_left_as_the_part() {
    let cut = |a: &Body, b: &Body| boolean(a, b, BoolOp::Cut).unwrap().unwrap();
    let block = box_solid(Vec3::ZERO, Vec3::new(60.0, 50.0, 20.0)).unwrap();
    let pocket = |x: f64, y: f64, z: f64, l: f64, w: f64| cut(&block, &box_solid(Vec3::new(x, y, z), Vec3::new(x + l, y + w, 34.0)).unwrap());
    let across = |x: f64, z: f64, r: f64| cylinder(Vec3::new(x, -1.0, z), Vec3::Y, r, 52.0).unwrap();
    let ball = crate::sphere(Vec3::new(24.49, 16.685, 2.18), 0.45).unwrap();
    let hollow = box_solid(Vec3::new(18.995, 17.565, 1.7), Vec3::new(21.015, 20.405, 3.51)).unwrap();
    let one = (pocket(16.44, 10.52, 4.36, 13.86, 11.39), across(29.79, 4.03, 0.91), ball.clone(), Vec3::new(23.37, 16.215, 4.36), -5.95, 8.64_f64);
    let two = (pocket(14.24, 13.15, 6.41, 11.63, 10.39), across(19.14, 6.23, 0.59), hollow, Vec3::new(20.055, 18.345, 6.41), -9.1, 11.23_f64);
    for (pocketed, bore, hollow, middle, by, turn) in [one, two] {
        let floor = middle + Vec3::new(4.0, 0.0, 0.0);
        let bored = cut(&pocketed, &bore);
        for b in [&bored, &cut(&bored, &hollow)] {
            let e = crate::transform_face(b, floor, Vec3::Z * by, middle, Vec3::Y, turn.to_radians()).map(|r| r.measured_volume());
            assert!(e.is_err(), "{by} {turn}: {e:?}");
        }
    }
    let hollowed = cut(&pocket(16.44, 10.52, 4.36, 13.86, 11.39), &ball);
    let middle = Vec3::new(23.37, 16.215, 4.36);
    let r = crate::transform_face(&hollowed, middle, Vec3::Z * -1.0, middle, Vec3::Y, 0.05).unwrap();
    let want = 60000.0 - 13.86 * 11.39 * 16.64 - 4.0 / 3.0 * std::f64::consts::PI * 0.45 * 0.45 * 0.45;
    assert!((r.measured_volume().unwrap() - want).abs() < 1e-6, "{} not {want}", r.measured_volume().unwrap());
}

/// #36367 review: between two walls that lean 1 in 2 the same way the floor keeps its size and
/// slides 2.25 sideways as it goes 4.5 down. A bore (radius 0.5, across the block at z 1.5) on the
/// side it slides away from is clear of it, so the body is the block less the pocket and all of
/// the bore, 60000 - 14 x 10 x 19.5 - pi 0.5^2 x 50; one on the other side is passed whole and
/// refused.
#[test]
fn a_floor_between_walls_that_lean_the_same_way_slides_as_it_goes() {
    let want = 60000.0 - 14.0 * 10.0 * 19.5 - std::f64::consts::PI * 0.25 * 50.0;
    let neutral = Plane { origin: Vec3::Z * 5.0, ..Plane::XY };
    let floor = Vec3::new(24.0, 25.0, 5.0);
    let lean = 0.5_f64.det_atan2(1.0);
    for lean in [lean, -lean] {
        let one = crate::draft(&pocketed(), &[Vec3::new(17.0, 25.0, 12.0)], &neutral, Vec3::Z, lean).unwrap();
        let pocket = crate::draft(&one, &[Vec3::new(31.0, 25.0, 12.0)], &neutral, Vec3::Z, -lean).unwrap();
        assert!((pocket.measured_volume().unwrap() - 57900.0).abs() < 1e-6, "{}", pocket.measured_volume().unwrap());
        let mut built = 0;
        for x in [17.7, 30.3] {
            let bore = cylinder(Vec3::new(x, -1.0, 1.5), Vec3::Y, 0.5, 52.0).unwrap();
            let b = boolean(&pocket, &bore, BoolOp::Cut).unwrap().unwrap();
            match crate::transform_face(&b, floor, Vec3::Z * -4.5, floor, Vec3::Z, 0.0) {
                Ok(r) => {
                    let got = r.measured_volume().unwrap();
                    assert!((got - want).abs() < 1e-6, "{x}: {got} not {want}");
                    built += 1;
                }
                Err(e) => assert!(e.to_string().contains("the face would pass through another face of the body"), "{x}: {e}"),
            }
        }
        assert_eq!(built, 1);
    }
}

/// #36367 review: two pockets' floors moved together past one bore. Each takes away 10 x 10 x 4.5
/// less the 10 mm of bore it passed: 60000 - 2 x 1500 - 2 x 450 - pi x (60 - 20).
#[test]
fn two_floors_offset_together_past_a_bore_count_it_once() {
    let block = box_solid(Vec3::ZERO, Vec3::new(60.0, 50.0, 20.0)).unwrap();
    let cut = |a: &Body, b: &Body| boolean(a, b, BoolOp::Cut).unwrap().unwrap();
    let pocket = |x: f64| box_solid(Vec3::new(x, 20.0, 5.0), Vec3::new(x + 10.0, 30.0, 30.0)).unwrap();
    let bore = cylinder(Vec3::new(-1.0, 25.0, 2.5), Vec3::X, 1.0, 62.0).unwrap();
    let b = cut(&cut(&cut(&block, &pocket(10.0)), &pocket(40.0)), &bore);
    let r = crate::offset_faces(&b, &[Vec3::new(15.0, 25.0, 5.0), Vec3::new(45.0, 25.0, 5.0)], -4.5).unwrap();
    let want = 60000.0 - 3000.0 - 900.0 - 40.0 * std::f64::consts::PI;
    assert!((r.measured_volume().unwrap() - want).abs() < 1e-6, "{} not {want}", r.measured_volume().unwrap());
    r.history().unwrap().check(&r, &[&b]).unwrap();
}

/// #39274: a 10 cube and a second one below and beside it that share an edge, one body. A face of
/// either moved `d` along its normal changes the volume by 100 `d`, and both cubes stay, or the move
/// is refused. The lower one came out as a hollow of the upper one: 1000 + 100 `d` - 1000.
#[test]
fn a_face_moved_beside_a_piece_that_shares_an_edge_keeps_the_piece() {
    let cube = |at: Vec3| box_solid(at, at + Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let top = Vec3::new(5.0, 5.0, 10.0);
    let besides = [Vec3::new(10.0, 0.0, -10.0), Vec3::new(-10.0, 0.0, -10.0), Vec3::new(0.0, 10.0, -10.0)];
    let bodies: Vec<(Vec3, Body)> = std::thread::scope(|scope| {
        let handles: Vec<_> = besides
            .into_iter()
            .map(|beside| {
                std::thread::Builder::new()
                    .stack_size(16 * 1024 * 1024)
                    .spawn_scoped(scope, move || {
                        let b = boolean(&cube(Vec3::ZERO), &cube(beside), BoolOp::Union).unwrap().unwrap();
                        assert_eq!((b.material_region_count(), b.shell_count()), (2, 2));
                        (beside, b)
                    })
                    .unwrap()
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let mut jobs = Vec::with_capacity(bodies.len() * 2 * 7 * 2);
    for (bi, &(beside, _)) in bodies.iter().enumerate() {
        let end = beside + Vec3::new(if beside.x < 0.0 { 0.0 } else { 10.0 }, 5.0, 5.0);
        for (at, out) in [(top, Vec3::Z), (end, Vec3::X * if beside.x < 0.0 { -1.0 } else { 1.0 })] {
            for d in [0.2, 1.0, 1.5, 3.0, -0.2, -1.0, -3.0] {
                jobs.push((bi, at, out, d, true));
                jobs.push((bi, at, out, d, false));
            }
        }
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(jobs.len());
    std::thread::scope(|scope| {
        let bodies = &bodies;
        let jobs = &jobs;
        let next = &next;
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                std::thread::Builder::new()
                    .stack_size(16 * 1024 * 1024)
                    .spawn_scoped(scope, move || {
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            if idx >= jobs.len() {
                                break;
                            }
                            let (bi, at, out, d, is_offset) = jobs[idx];
                            let (beside, ref b) = bodies[bi];
                            let r =
                                if is_offset { crate::offset_faces(b, &[at], d) } else { crate::transform_face(b, at, out * d, at, Vec3::Z, 0.0) };
                            // the kernel refuses some of the moves that leave the lower cube the larger one
                            let larger = if at == top { d > 0.0 } else { d < 0.0 };
                            let r = match r {
                                Err(_) if !larger => continue,
                                r => r.unwrap(),
                            };
                            let got = volume(&r);
                            assert!((got - 2000.0 - 100.0 * d).abs() < 1e-6, "{beside:?} {at:?} {d}: {got}");
                            assert_eq!((r.material_region_count(), r.shell_count()), (2, 2), "{beside:?} {at:?} {d}");
                            r.history().unwrap().check(&r, &[b]).unwrap();
                        }
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// #39274: a lid of three pieces of which the kernel gave back only the plate whose top moved (made
/// here by moving the plate alone): the whole lid with the plate's 12 x 1.3 top 10 higher is built
/// instead, and where the space the top swept is not known, the move is refused. A piece that the
/// face moved over whole is not lost.
#[test]
fn a_move_that_gives_back_one_piece_of_three_is_not_the_body() {
    let slab = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 2.0)).unwrap();
    let plate = box_solid(Vec3::new(10.0, 10.0, 2.5), Vec3::new(22.0, 11.3, 18.5)).unwrap();
    let post = box_solid(Vec3::new(10.0, 20.0, 2.5), Vec3::new(22.0, 23.0, 32.5)).unwrap();
    let b = crate::union_all(&[&slab, &plate, &post]).unwrap();
    assert_eq!(b.material_region_count(), 3);
    let at = Vec3::new(16.0, 10.6, 18.5);
    let top = b.face_at_point(at).unwrap().unwrap();
    let was = 2400.0 + 12.0 * 1.3 * 16.0 + 1080.0;
    let own = b.lumps().unwrap().into_iter().find(|p| (volume(p) - 12.0 * 1.3 * 16.0).abs() < 1e-6).unwrap();
    let alone = crate::offset_faces(&own, &[at], 10.0).unwrap();
    let alone = crate::record::after(alone, &own, &crate::record::counts(&[&b]));
    assert_eq!(alone.face_count(), 6);

    let whole = crate::swept_face::settled("offset faces", &b, &[top], Some(10.0), &alone).unwrap().unwrap();
    assert!((volume(&whole) - was - 156.0).abs() < 1e-6, "{} not {}", volume(&whole), was + 156.0);
    assert_eq!(whole.material_region_count(), 3);
    whole.history().unwrap().check(&whole, &[&b]).unwrap();
    let e = crate::swept_face::settled("offset faces", &b, &[top], None, &alone).map(|_| ()).unwrap_err().to_string();
    assert!(e.contains("a separate piece of the body would be lost"), "{e}");

    let lost = |space: &solidcraft_geom::Aabb3, r: &Body| crate::swept_face::loses_a_piece(&b, &[top], Some(space), r).unwrap();
    let swept = solidcraft_geom::Aabb3 { min: Vec3::new(10.0, 10.0, 18.5), max: Vec3::new(22.0, 11.3, 28.5) };
    // Clear of the slab all round: a face's box is a little larger than the face.
    let all = solidcraft_geom::Aabb3 { min: Vec3::new(-1.0, -1.0, -1.0), max: Vec3::new(41.0, 31.0, 33.5) };
    assert!(lost(&swept, &alone) && !lost(&all, &alone) && !lost(&swept, &whole));
    let right = crate::offset_faces(&b, &[at], 10.0).unwrap();
    assert!((volume(&right) - was - 156.0).abs() < 1e-6 && !lost(&swept, &right));
}

/// #39274: a lost piece is not lost sight of for being small. The top of a 100 x 100 x 2 slab goes 10
/// up, and what came back is the slab alone, without the 0.1 cube beside it: 0.001 of 120 000.001,
/// less than two volumes that count as the same may differ by (0.01). The cube is there again.
#[test]
fn a_tiny_piece_lost_by_a_large_move_is_missed() {
    let slab = box_solid(Vec3::ZERO, Vec3::new(100.0, 100.0, 2.0)).unwrap();
    let speck = box_solid(Vec3::new(200.0, 0.0, 0.0), Vec3::new(200.1, 0.1, 0.1)).unwrap();
    let b = crate::union_all(&[&slab, &speck]).unwrap();
    assert_eq!(b.material_region_count(), 2);
    let at = Vec3::new(50.0, 50.0, 2.0);
    let top = b.face_at_point(at).unwrap().unwrap();
    let own = b.lumps().unwrap().into_iter().find(|p| volume(p) > 1.0).unwrap();
    let alone = crate::offset_faces(&own, &[at], 10.0).unwrap();
    let alone = crate::record::after(alone, &own, &crate::record::counts(&[&b]));
    let whole = crate::swept_face::settled("offset faces", &b, &[top], Some(10.0), &alone).unwrap().unwrap();
    assert_eq!((whole.material_region_count(), whole.face_count()), (2, 12));
    assert!((volume(&whole) - 120_000.001).abs() < 1e-6, "{}", volume(&whole));
    whole.history().unwrap().check(&whole, &[&b]).unwrap();
}

/// #41711: a 40 x 20 x 10 block with a 40 x 10 x 5 rib along its whole side, the rib's underside 0.5
/// above the block's. Either underside goes past the other one, by Offset Face and by Move Face: the
/// wall between them turns round, and the volume changes by the face's area times the distance.
#[test]
fn a_flat_face_moves_past_the_parallel_one_along_its_whole_edge() {
    let ribbed = |sides: &[(f64, f64)]| {
        let mut b = box_solid(Vec3::ZERO, Vec3::new(40.0, 20.0, 10.0)).unwrap();
        for &(y, z) in sides {
            let rib = box_solid(Vec3::new(0.0, y, z), Vec3::new(40.0, y + 10.0, z + 5.0)).unwrap();
            b = boolean(&b, &rib, BoolOp::Union).unwrap().unwrap();
        }
        b
    };
    let (block, rib) = (Vec3::new(5.0, 5.0, 0.0), Vec3::new(5.0, 25.0, 0.5));
    let one: &[(f64, f64)] = &[(20.0, 0.5)];
    let two: &[(f64, f64)] = &[(20.0, 0.5), (-10.0, 2.0)];
    let mut wrong = Vec::new();
    for (sides, at, area, moves) in [
        (one, block, 800.0, &[-0.25, -0.5, -1.0, -4.5, 1.0][..]),
        (one, rib, 400.0, &[0.25, 0.5, 1.0, 7.0, -1.0][..]),
        // past the first rib only, level with the second one, and past both
        (two, block, 800.0, &[-0.25, -1.0, -2.0, -3.0][..]),
    ] {
        let b = ribbed(sides);
        let before = volume(&b);
        for &d in moves {
            let offset = crate::offset_faces(&b, &[at], d);
            let moved = crate::transform_face(&b, at, Vec3::Z * -d, at, Vec3::Z, 0.0);
            for (how, r) in [("offset", offset), ("move", moved)] {
                match r {
                    Err(e) => wrong.push(format!("{how} {at:?} by {d}: {e}")),
                    Ok(r) => {
                        let got = volume(&r);
                        if (got - before - area * d).abs() > 1e-6 {
                            wrong.push(format!("{how} {at:?} by {d}: {got}, not {}", before + area * d));
                        }
                        r.history().unwrap().check(&r, &[&b]).unwrap();
                        assert_eq!((r.material_region_count(), r.shell_count()), (1, 1), "{how} {at:?} by {d}");
                        assert_eq!(r.planar_face(r.face_at_point(at - Vec3::Z * d).unwrap().unwrap()).unwrap().normal(), -Vec3::Z);
                    }
                }
            }
        }
        // up past the rib's top the rib would hang free
        if at == block && sides.len() == 1 {
            assert!(crate::offset_faces(&b, &[at], -6.0).is_err());
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// #46612: a block with a rib along its whole side, the rib's underside above the block's. The block's
/// underside goes up to just the height of the rib's top, where the two touch along one line only: the
/// rib's volume is there after it, or the move is refused. It was gone without a word, as the step
/// between the two undersides was taken out first, which moved the rib's down with the block's. A
/// little less is built, as before, and so is the move level with the rib's underside (but for the
/// rib shorter than the block, the last one, which the kernel refuses there).
#[test]
fn a_rib_is_not_lost_where_a_face_moves_level_with_its_top() {
    let mut wrong = Vec::new();
    for ([l, w, h], [under, out, tall], ends) in [
        ([40.0, 20.0, 10.0], [0.5, 10.0, 5.0], 0.0),
        ([40.0, 20.0, 10.0], [1.0, 10.0, 4.0], 0.0),
        ([40.0, 20.0, 20.0], [2.0, 6.0, 8.0], 0.0),
        ([60.0, 30.0, 12.0], [0.5, 15.0, 3.0], 0.0),
        ([25.0, 25.0, 25.0], [5.0, 5.0, 5.0], 0.0),
        ([40.0, 20.0, 10.0], [0.5, 10.0, 5.0], 5.0),
    ] {
        let block = box_solid(Vec3::ZERO, Vec3::new(l, w, h)).unwrap();
        let rib = box_solid(Vec3::new(ends, w, under), Vec3::new(l - ends, w + out, under + tall)).unwrap();
        let b = boolean(&block, &rib, BoolOp::Union).unwrap().unwrap();
        let (at, top) = (Vec3::new(l / 2.0, w / 2.0, 0.0), under + tall);
        let level = [0.0, 1e-7, 1e-6, 1e-5, 1e-4].into_iter().flat_map(|d| [top - d, top + d]).map(|d| (d, false));
        for (d, built) in level.chain([(under, ends == 0.0), (top - 0.001, true), (top - 0.5, true)]) {
            let want = l * w * (h - d) + (l - 2.0 * ends) * out * tall;
            let (offset, moved) = (crate::offset_faces(&b, &[at], -d), crate::transform_face(&b, at, Vec3::Z * d, at, Vec3::Z, 0.0));
            for (how, r) in [("offset", offset), ("move", moved)] {
                match r {
                    Ok(r) if (volume(&r) - want).abs() > 1e-6 => wrong.push(format!("{l} x {w} x {h}, {how} by {d}: {}, not {want}", volume(&r))),
                    Err(e) if built => wrong.push(format!("{l} x {w} x {h}, {how} by {d}: {e}")),
                    _ => {}
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// #41723: a part 40 long and 30 deep under a V-shaped top, its front y = 0 up to x = 20 and coming
/// 4 forward from there on. The first front wall goes out past the whole of the second: the part is
/// then 30 + d deep under the V's 1400 mm2, whether its bottom is drawn as one line or as two. In
/// and out of a chamfer too, whose block is a plain one once its top has gone below it.
#[test]
fn a_wall_moves_past_the_whole_of_the_wall_beside_it() {
    let drawn = |plane: &Plane, points: &[[f64; 2]], to: f64| {
        let points: Vec<Vec2> = points.iter().map(|p| Vec2::new(p[0], p[1])).collect();
        extrude(plane, &[Region2 { outer: Loop2::polygon(&points), holes: vec![] }], -to, to).unwrap().remove(0)
    };
    let upright = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
    let plan = [[0.0, 0.0], [20.0, 0.0], [40.0, -4.0], [40.0, 30.0], [0.0, 30.0]];
    let mut wrong = Vec::new();
    let mut check = |name: &str, b: &Body, at: Vec3, out: Vec3, d: f64, want: f64, faces: usize| {
        let offset = crate::offset_faces(b, &[at], d);
        let moved = crate::transform_face(b, at, out * d, at, Vec3::Z, 0.0);
        for (how, r) in [("offset", offset), ("move", moved)] {
            match r {
                Err(e) => wrong.push(format!("{name}, {how} by {d}: {e}")),
                Ok(r) => {
                    let got = volume(&r);
                    if (got - want).abs() > 1e-9 * want || r.face_count() > faces {
                        wrong.push(format!("{name}, {how} by {d}: {got} with {} faces, not {want} with {faces}", r.face_count()));
                    }
                    r.history().unwrap().check(&r, &[b]).unwrap();
                }
            }
        }
    };
    for halves in [true, false] {
        for start in 0..5 {
            let mut side = vec![[-6.0, 0.0], [20.0, 0.0], [46.0, 0.0], [46.0, 43.0], [20.0, 30.0], [-6.0, 43.0]];
            if !halves {
                side.remove(1);
            }
            side.rotate_left(start);
            let b = boolean(&drawn(&Plane::XY, &plan, 200.0), &drawn(&upright, &side, 150.0), BoolOp::Intersect).unwrap().unwrap();
            for d in [4.0, 4.5, 12.0] {
                // (the kernel builds some of these itself, with a fold left on the V's crease)
                check(&format!("halves {halves} from {start}"), &b, Vec3::new(10.0, 0.0, 17.5), -Vec3::Y, d, 1400.0 * (30.0 + d), 10);
            }
        }
    }
    let block = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 20.0)).unwrap();
    let b = crate::chamfer(&block, &[Vec3::new(20.0, 0.0, 20.0)], 3.0).unwrap();
    check("chamfer", &b, Vec3::new(20.0, 15.0, 20.0), Vec3::Z, -5.0, 40.0 * 30.0 * 15.0, 6);
    let round = [[20.0, 0.0], [20.0, 30.0], [0.0, 15.0], [40.0, 15.0]].map(|[x, y]| Vec3::new(x, y, 20.0));
    let b = crate::chamfer(&block, &round, 3.0).unwrap();
    check("chamfers all round", &b, Vec3::new(20.0, 15.0, 20.0), Vec3::Z, -5.0, 40.0 * 30.0 * 15.0, 6);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// #40254: a part whose bottom and top each fold along an upright plane through its corner (20, 0),
/// the two about 4 degrees apart. The slanted wall there, along (2, -5), moves in by d, so it shifts
/// by d sqrt(29) / 5 along x. The kernel refuses the move, and the part is made without the faces the
/// wall takes in. The volume by hand: the plan after the move is cut along each fold, and over each
/// piece, fanned into triangles, the height is linear, so its integral is area times mean height.
#[test]
fn a_wall_moves_in_at_a_corner_where_bottom_and_top_fold() {
    // the unit vector across the fold, the height at it, and the rise per length before and after it
    let bottom = (Vec3::new(3.0, 1.0, 0.0).normalized().unwrap(), 0.0, 0.1, -0.25);
    let top = (Vec3::new(12.0, 5.0, 0.0).normalized().unwrap(), 60.0, -0.3, 0.3);
    let corner = Vec3::new(20.0, 0.0, 0.0);
    let drawn = |plane: &Plane, points: &[[f64; 2]], to: f64| {
        let points: Vec<Vec2> = points.iter().map(|p| Vec2::new(p[0], p[1])).collect();
        extrude(plane, &[Region2 { outer: Loop2::polygon(&points), holes: vec![] }], -to, to).unwrap().remove(0)
    };
    // the solid from the folded face on, up or down to `far`
    let beyond = |(across, at, before, after): (Vec3, f64, f64, f64), far: f64| {
        let side = [[-90.0, at - 90.0 * before], [0.0, at], [90.0, at + 90.0 * after], [90.0, far], [-90.0, far]];
        drawn(&Plane { origin: corner, x: across, y: Vec3::Z }, &side, 450.0)
    };
    let under = |(across, at, before, after): (Vec3, f64, f64, f64), plan: &[[f64; 2]]| {
        let past = |p: [f64; 2]| (Vec3::new(p[0], p[1], 0.0) - corner).dot(across);
        let mut volume = 0.0;
        for (side, slope) in [(-1.0, before), (1.0, after)] {
            let mut part: Vec<[f64; 2]> = Vec::new();
            for (&a, &b) in plan.iter().zip(plan.iter().cycle().skip(1)) {
                let (from, to) = (side * past(a), side * past(b));
                if from >= 0.0 {
                    part.push(a);
                }
                if (from >= 0.0) != (to >= 0.0) {
                    let t = from / (from - to);
                    part.push([a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])]);
                }
            }
            let height = |p: [f64; 2]| at + slope * past(p);
            for i in 2..part.len() {
                let (o, p, q) = (part[0], part[i - 1], part[i]);
                let area = 0.5 * ((p[0] - o[0]) * (q[1] - o[1]) - (p[1] - o[1]) * (q[0] - o[0]));
                volume += area * (height(o) + height(p) + height(q)) / 3.0;
            }
        }
        volume
    };
    let want = |plan: &[[f64; 2]]| under(top, plan) - under(bottom, plan);
    let mut plan = [[0.0, 0.0], [20.0, 0.0], [30.0, -25.0], [30.0, 45.0], [0.0, 45.0]];
    let b = boolean(&drawn(&Plane::XY, &plan, 480.0), &beyond(top, -500.0), BoolOp::Intersect).unwrap().unwrap();
    let b = boolean(&b, &beyond(bottom, 500.0), BoolOp::Intersect).unwrap().unwrap();
    assert!((volume(&b) - want(&plan)).abs() < 1e-6, "the part: {}, not {}", volume(&b), want(&plan));
    let (at, out) = (Vec3::new(25.0, -12.5, 30.0), Vec3::new(-5.0, -2.0, 0.0).normalized().unwrap());
    for d in [3.0, 4.0] {
        let shift = d * 29f64.sqrt() / 5.0;
        plan[1] = [20.0 + shift, 0.0];
        // (30, y) on the shifted wall
        plan[2] = [30.0, -2.5 * (10.0 - shift)];
        let want = want(&plan);
        for (how, r) in [("offset", crate::offset_faces(&b, &[at], -d)), ("move", crate::transform_face(&b, at, out * -d, at, Vec3::Z, 0.0))] {
            let r = r.unwrap_or_else(|e| panic!("{how} in by {d}: {e}"));
            assert!((volume(&r) - want).abs() < 1e-6, "{how} in by {d}: {}, not {want}", volume(&r));
            r.history().unwrap().check(&r, &[&b]).unwrap();
        }
    }
}

/// #41831: a plate with a disc about its corner at the origin, drawn in one outline, its side x = 0
/// moved in along the disc past the whole of the bevel at its other end. The disc stays whole, and of
/// the plate what lies past x = d outside it: a quarter of the disc, less its strip up to x = d, is
/// in both. 0.78.0 refused such moves where the side goes far round the disc. The last two are
/// built with "Certify geometry" off, the app's default; with it on they are refused, as in 0.77.0.
#[test]
fn a_side_moves_along_a_disc_past_the_whole_of_the_bevel_beside_it() {
    use crate::rigor::{Rigor, with_rigor};
    let (r, wide, deep, bevel, high) = (14.0f64, 50.0, 44.0, 4.0, 10.0);
    let corners = [[0.0, -r], [0.0, bevel - deep], [bevel, -deep], [wide, -deep], [wide, 0.0], [r, 0.0]].map(|[x, y]| Vec2::new(x, y));
    let mut segs = vec![Seg2::Arc { center: Vec2::ZERO, radius: r, start: 0.0, sweep: 1.5 * std::f64::consts::PI }];
    segs.extend(corners.windows(2).map(|w| Seg2::Line { a: w[0], b: w[1] }));
    let b = extrude(&Plane::XY, &[Region2 { outer: Loop2 { segs }, holes: vec![] }], 0.0, high).unwrap().remove(0);
    let at = Vec3::new(0.0, -27.0, 5.0);
    let mut wrong = Vec::new();
    let certified = [4.5, 8.0, 12.0, 12.5, 13.0, 13.5].map(|d| (d, Rigor::Certified));
    for (d, rigor) in certified.into_iter().chain([(13.9, Rigor::Fast), (13.99, Rigor::Fast)]) {
        let strip = 0.5 * (d * (r * r - d * d).sqrt() + r * r * (d / r).det_asin());
        let want = high * (0.75 * std::f64::consts::PI * r * r + strip + (wide - d) * deep);
        let offset = with_rigor(rigor, || crate::offset_faces(&b, &[at], -d));
        let shifted = with_rigor(rigor, || crate::transform_face(&b, at, Vec3::X * d, at, Vec3::Z, 0.0));
        for (how, moved) in [("offset", offset), ("move", shifted)] {
            match moved {
                Err(e) => wrong.push(format!("{how} by {d}: {e}")),
                Ok(moved) => {
                    let got = volume(&moved);
                    // the disc's wall, the four sides left, the top and the bottom
                    if (got - want).abs() > 1e-6 || moved.face_count() != 7 {
                        wrong.push(format!("{how} by {d}: {got} with {} faces, not {want}", moved.face_count()));
                    }
                    moved.history().unwrap().check(&moved, &[&b]).unwrap();
                    // the wall is round: its far point and two more on it
                    for turn in [45.0f64, 135.0, 200.0] {
                        let (sin, cos) = turn.to_radians().det_sin_cos();
                        let p = Vec3::new(r * cos, r * sin, 3.0);
                        assert!(moved.face_at_point(p).unwrap().is_some(), "{how} by {d}: no wall at {p:?}");
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// `n` x `n` cells of 45 x 45, each a 2 thick plate over a 40 x 40 x 4 pad whose four lower edges
/// are chamfered 2, all one body, with a point on each chamfer; `ball`: a hollow of radius 0.3 in
/// each pad, 2 in and 2 up from the middle of its front lower edge.
fn chamfered_pads(n: u32, ball: bool) -> (Body, Vec<Vec3>) {
    let side = 45.0 * f64::from(n);
    let mut b = box_solid(Vec3::Z * 4.0, Vec3::new(side, side, 6.0)).unwrap();
    let mut chamfers = Vec::new();
    for (i, j) in (0..n).flat_map(|i| (0..n).map(move |j| (i, j))) {
        let o = Vec3::new(2.5 + 45.0 * f64::from(i), 2.5 + 45.0 * f64::from(j), 0.0);
        let at = |x: f64, y: f64, z: f64| o + Vec3::new(x, y, z);
        b = boolean(&b, &box_solid(o, at(40.0, 40.0, 4.0)).unwrap(), BoolOp::Union).unwrap().unwrap();
        b = crate::chamfer(&b, &[at(20.0, 0.0, 0.0), at(20.0, 40.0, 0.0), at(0.0, 20.0, 0.0), at(40.0, 20.0, 0.0)], 2.0).unwrap();
        if ball {
            b = boolean(&b, &crate::sphere(at(20.0, 2.0, 2.0), 0.3).unwrap(), BoolOp::Cut).unwrap().unwrap();
        }
        chamfers.extend([at(20.0, 1.0, 1.0), at(20.0, 39.0, 1.0), at(1.0, 20.0, 1.0), at(39.0, 20.0, 1.0)]);
    }
    (b, chamfers)
}

/// The volume of one cell of [`chamfered_pads`] with its chamfers `d` wide: 45 x 45 x 2 and
/// 40 x 40 x 4, less four prisms d^2 / 2 x 40, which share d^3 / 3 at each corner. Moved 0.25 into
/// the pad, a chamfer 2 wide is 2 + 0.25 sqrt 2 wide.
fn chamfered_cell(d: f64) -> f64 {
    4050.0 + 6400.0 - 80.0 * d * d + 4.0 / 3.0 * d * d * d
}

/// The volume of `b` with the faces at `at` moved by -0.25, and the swept spaces and lines the
/// check of what they ran through took.
fn moved_chamfers(b: &Body, at: &[Vec3]) -> (f64, [usize; 2]) {
    crate::swept_face::WORK.set([0, 0]);
    let r = crate::offset_faces(b, at, -0.25).unwrap();
    (r.measured_volume().unwrap(), crate::swept_face::WORK.get())
}

/// #38630: the chamfers of many pads moved in one step. Each only slides its corners along the
/// upright edges of its own pad and passes no face, so nothing is swept and no line is drawn, for
/// 4, 16, and 36 faces: it was every chamfer against the walls of every pad.
#[test]
fn many_chamfers_moved_at_once_pass_no_face_and_are_not_searched() {
    let one = chamfered_cell(2.0 + 0.25 * std::f64::consts::SQRT_2);
    assert!((one - 10_024.245).abs() < 1e-3, "{one}");
    for n in [1, 2, 3] {
        let (b, chamfers) = chamfered_pads(n, false);
        let cells = f64::from(n * n);
        let was = b.measured_volume().unwrap();
        assert!((was - cells * chamfered_cell(2.0)).abs() < 1e-6 * cells, "{n}: {was}");
        let (got, work) = moved_chamfers(&b, &chamfers);
        assert!((got - cells * one).abs() < 1e-6 * cells, "{n}: {got} not {}", cells * one);
        assert_eq!(work, [0, 0], "{} faces", chamfers.len());
    }
}

/// #38630: with a ball-shaped hollow in the box round one chamfer of each pad, but behind the
/// chamfer (2 + 2 is past 2.354), the check runs, on what is near each chamfer only. A chamfer has
/// six places to look from: a point inside it, the middles of its four edges, and the middle of
/// its way. The ball adds three for each of the six on the chamfer before it and the two beside
/// that one: 4 x 6 + 3 x 18 = 78 places a pad, with two lines each at most.
#[test]
fn chamfers_near_a_hollow_are_searched_against_their_own_pad_only() {
    let ball = 4.0 / 3.0 * std::f64::consts::PI * 0.027;
    let one = chamfered_cell(2.0 + 0.25 * std::f64::consts::SQRT_2) - ball;
    std::thread::scope(|scope| {
        let handles: Vec<_> = [1u32, 2]
            .into_iter()
            .map(|n| {
                std::thread::Builder::new()
                    .stack_size(16 << 20)
                    .spawn_scoped(scope, move || {
                        let (b, chamfers) = chamfered_pads(n, true);
                        let pads = usize::try_from(n * n).unwrap();
                        let (got, [_, lines]) = moved_chamfers(&b, &chamfers);
                        let want = f64::from(n * n) * one;
                        assert!((got - want).abs() < 1e-6 * want, "{n}: {got} not {want}");
                        assert!(lines > 0 && lines <= 2 * 78 * pads, "{n}: {lines} lines");
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// A narrow annular end must be picked on its exact trims, independently of the body's length
/// (and hence the chord tolerance of the old picking mesh).
#[test]
fn offset_an_annular_end_near_either_circular_rim() {
    let boss = cylinder(Vec3::ZERO, Vec3::Z, 3.5, 200.0).unwrap();
    let bore = cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 1.75, 202.0).unwrap();
    let b = boolean(&boss, &bore, BoolOp::Cut).unwrap().unwrap();
    let centre = Vec3::new(2.625, 0.0, 200.0);
    let end = b.face_at_point(centre).unwrap().unwrap();
    let expected = crate::offset_faces(&b, &[centre], 4.0).unwrap();
    // The bore and outer wall keep their radii; only the length grows, from 200 to 204 mm.
    let want = annular_samples::annular_volume(204.0);
    assert!((volume(&expected) - want).abs() < want * 1e-7);
    let rim_points: Vec<Vec3> = annular_samples::rim_points(200.0).into_iter().map(Vec3::from).collect();
    let tolerance = b.record().tolerance;
    let within = centre + Vec3::Z * (tolerance * 0.5);
    let off = centre + Vec3::Z * (tolerance * 4.0);
    let far = [Vec3::new(0.0, 0.0, 200.0), Vec3::new(0.5, 0.0, 200.0), centre + Vec3::Z * 5.0, Vec3::new(9.0, 0.0, 200.0)];
    // Check all rim points, within/off points, and far refusals in parallel (all read `&b` and `&expected`).
    let total_jobs = rim_points.len() + 2 + far.len();
    let workers = std::thread::available_parallelism().map_or(2, usize::from).min(total_jobs).clamp(1, 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                std::thread::Builder::new()
                    .stack_size(8 << 20)
                    .spawn_scoped(scope, || {
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            if idx < rim_points.len() {
                                let p = rim_points[idx];
                                let holders: Vec<usize> =
                                    (0..b.face_count()).filter(|&f| b.point_lies_on_face(f, p, tolerance).unwrap().is_some()).collect();
                                assert_eq!(holders, [end], "only the annular face holds {p:?}");
                                assert_eq!(b.face_at_point(p).unwrap(), Some(end), "{p:?}");
                                let moved = crate::offset_faces(&b, &[p], 4.0).unwrap();
                                assert_eq!(moved.record(), expected.record(), "{p:?}");
                            } else if idx == rim_points.len() {
                                assert_eq!(b.face_at_point(within).unwrap(), Some(end));
                                assert_eq!(crate::offset_faces(&b, &[within], 4.0).unwrap().record(), expected.record());
                            } else if idx == rim_points.len() + 1 {
                                // Just off the end (beyond modelling tolerance, within the pick's reach) still picks it.
                                assert_eq!(b.face_at_point(off).unwrap(), None);
                                assert_eq!(crate::offset_faces(&b, &[off], 4.0).unwrap().record(), expected.record());
                            } else if idx < total_jobs {
                                let p = far[idx - rim_points.len() - 2];
                                let e = crate::offset_faces(&b, &[p], 4.0).unwrap_err();
                                assert!(e.to_string().contains("no face at"), "{p:?}: {e}");
                            } else {
                                break;
                            }
                        }
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// #21721's ring: circles of 100 and 50 mm, extruded `h`.
fn thin_ring(h: f64) -> Body {
    let region = Region2 { outer: Loop2::circle(Vec2::ZERO, 50.0), holes: vec![Loop2::circle(Vec2::ZERO, 25.0)] };
    extrude(&Plane::XY, &[region], 0.0, h).unwrap().pop().unwrap()
}

#[test]
fn offsetting_the_outer_wall_of_a_thin_ring_moves_the_wall_and_not_the_bottom() {
    let (pi, d) = (std::f64::consts::PI, 0.45);
    std::thread::scope(|scope| {
        let handles: Vec<_> = [0.1_f64, 0.2_f64, 1.0_f64]
            .into_iter()
            .map(|h| {
                std::thread::Builder::new()
                    .stack_size(16 << 20)
                    .spawn_scoped(scope, move || {
                        let ring = thin_ring(h);
                        let (outer, bore) = (Vec3::new(50.0, 0.0, h / 2.0), Vec3::new(-25.0, 0.0, h / 2.0));
                        std::thread::scope(|inner| {
                            let ring = &ring;
                            let h_outer = std::thread::Builder::new()
                                .stack_size(16 << 20)
                                .spawn_scoped(inner, move || {
                                    let r = crate::offset_faces(ring, &[outer], d).unwrap();
                                    let want = pi * ((50.0 + d).det_powi(2) - 25.0f64.det_powi(2)) * h;
                                    assert!((volume(&r) - want).abs() < want * 1e-6, "h {h}: {} vs {want}", volume(&r));
                                    assert!(
                                        r.face_at_point(Vec3::new(50.0 + d, 0.0, h / 2.0)).unwrap().is_some(),
                                        "h {h}: the outer wall did not move"
                                    );
                                })
                                .unwrap();
                            let r = crate::offset_faces(ring, &[outer, bore], d).unwrap();
                            let want = pi * ((50.0 + d).det_powi(2) - (25.0 - d).det_powi(2)) * h;
                            assert!((volume(&r) - want).abs() < want * 1e-6, "h {h}, both walls: {} vs {want}", volume(&r));
                            h_outer.join().unwrap();
                        });
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

#[test]
fn shell_and_draft_on_a_thin_ring_take_the_outer_wall_and_not_the_bottom() {
    let (pi, h) = (std::f64::consts::PI, 0.1);
    let ring = thin_ring(h);
    let outer = Vec3::new(50.0, 0.0, h / 2.0);
    // Open at the outer wall, the skins of the top, bottom and bore are left, joined at the bore.
    let t = 0.02;
    let r = crate::shell(&ring, &[outer], t).unwrap();
    let want = pi * (50.0f64.det_powi(2) - 25.0f64.det_powi(2)) * h - pi * (50.0f64.det_powi(2) - (25.0 + t).det_powi(2)) * (h - 2.0 * t);
    assert!((volume(&r) - want).abs() < want * 1e-6, "shell: {} vs {want}", volume(&r));
    // The outer wall leans in to radius 50 - h tan 5 deg at the top: a frustum less the bore.
    let a = 5f64.to_radians();
    let r = crate::draft(&ring, &[outer], &Plane::XY, Vec3::Z, a).unwrap();
    let top = 50.0 - h * a.det_tan();
    let want = pi * h * (2500.0 + 50.0 * top + top * top) / 3.0 - pi * 625.0 * h;
    assert!((volume(&r) - want).abs() < want * 1e-6, "draft: {} vs {want}", volume(&r));
}

#[test]
fn split_a_face() {
    let b = cube();
    let top = face_at(&b, Vec3::new(20.0, 15.0, 20.0));
    let plane = Plane::new(Vec3::new(10.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap();
    let (r, map) = crate::split_faces_with_map(&b, &[top], &crate::SplitTool::Plane(plane)).unwrap();
    let h = verified(&r, &b, reach(0.0));
    // Two pieces of the top; the faces whose edges the split cut are whole, as is the rest.
    assert_eq!(with(h, &[face(top)]), map.iter().enumerate().filter(|(_, f)| **f == top).map(|(i, _)| i).collect::<Vec<_>>());
    assert_eq!(changes(h), [5, 0, 2, 0, 0]);
    for (i, f) in map.iter().enumerate() {
        assert_eq!(h.faces[i].origins, [face(*f)]);
    }
    // The split line runs between pieces of one face: it comes from nothing.
    assert_eq!(h.edges.iter().filter(|e| e.origins.is_empty()).count(), 1);
}

#[test]
fn split_a_body() {
    let b = cube();
    let plane = Plane::new(Vec3::new(10.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap();
    let parts = crate::split_body(&b, &crate::SplitTool::Plane(plane)).unwrap();
    assert_eq!(parts.len(), 2);
    for p in &parts {
        let h = checked(p, &[&b], reach(0.0), &|i| p.history().is_some_and(|h| h.faces[i].change == Change::Generated));
        // One section face, new; the rest the box's faces or pieces of them.
        assert_eq!(h.faces.iter().filter(|f| f.origins.is_empty()).count(), 1);
    }
}

/// A closed solid as a surface: every face and edge kept in its place, nothing inside, and the
/// same area; a surface comes back a surface.
#[test]
fn a_solid_as_a_surface_keeps_every_face() {
    let b = cube();
    let skin = crate::as_surface(&b).unwrap();
    assert!(!b.is_surface() && skin.is_surface());
    assert_eq!(skin.face_count(), b.face_count());
    let h = verified(&skin, &b, reach(0.0));
    for (i, f) in h.faces.iter().enumerate() {
        assert_eq!(f.origins, [face(i)]);
        assert_eq!(f.change, Change::Kept);
    }
    assert!(h.edges.iter().all(|e| e.origins.len() == 1));
    let (a, c) = (crate::measure(&b).unwrap().area, crate::measure(&skin).unwrap().area);
    assert!((a - c).abs() <= 1e-9 * a, "{a} {c}");
    assert!(crate::as_surface(&skin).unwrap().is_surface());
}

/// A solid emptied and filled again is the solid it was, each region as it was: a cube, and a cube
/// of 30 round a cavity of 10, 27000 - 1000, whose inside stays empty. An open surface has nothing
/// to fill.
#[test]
fn an_emptied_solid_is_filled_as_it_was() {
    let round = |lo: f64, hi: f64| box_solid(Vec3::new(lo, lo, lo), Vec3::new(hi, hi, hi)).unwrap();
    let hollow = boolean(&round(0.0, 30.0), &round(10.0, 20.0), BoolOp::Cut).unwrap().unwrap();
    assert_eq!(hollow.record().regions.iter().map(|r| r.void).collect::<Vec<_>>(), [false, false, true]);
    for (b, volume) in [(round(0.0, 30.0), 27_000.0), (hollow, 26_000.0)] {
        let filled = crate::fill_closed_shells(&crate::as_surface(&b).unwrap()).unwrap();
        assert!(!filled.is_surface());
        assert_eq!(filled.record().regions, b.record().regions);
        let got = crate::measure(&filled).unwrap().volume;
        assert!((got - volume).abs() < 1e-9 * volume, "{got}");
        let h = verified(&filled, &b, reach(0.0));
        assert!(h.faces.iter().enumerate().all(|(i, f)| f.origins == [face(i)] && f.change == Change::Kept));
    }
    let open = crate::copy_faces(&cube(), &[Vec3::new(20.0, 15.0, 20.0)]).unwrap();
    assert!(crate::fill_closed_shells(&open).unwrap().is_surface());
}

#[test]
fn surfaces_keep_their_faces() {
    let b = cube();
    let top = Vec3::new(20.0, 15.0, 20.0);
    let copy = crate::copy_faces(&b, &[top]).unwrap();
    let h = verified(&copy, &b, reach(0.0));
    assert_eq!(h.faces[0].origins, [face(face_at(&b, top))]);
    assert_eq!(h.faces[0].change, Change::Kept);
    // Trimmed: the copy, cut back (its other piece is gone).
    let plane = Plane::new(Vec3::new(10.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap();
    let t = crate::trim(&copy, &crate::SplitTool::Plane(plane), Vec3::new(5.0, 15.0, 20.0)).unwrap();
    let h = verified(&t, &copy, reach(0.0));
    assert_eq!(h.faces[0].origins, [face(0)]);
    assert_eq!(h.faces[0].change, Change::Modified);
    // Extended: the face and its edges moved out.
    let x = crate::extend(&copy, &[Vec3::new(40.0, 15.0, 20.0)], 5.0).unwrap();
    let h = verified(&x, &copy, Reach { made: 0.0, moved: 5.0 * 1.1 });
    assert_eq!(h.faces[0].origins, [face(0)]);
    assert!(h.edges.iter().all(|e| e.origins.len() == 1));
    // Patched: a new face on the body's own edges.
    let open = crate::copy_faces(
        &b,
        &[
            Vec3::new(20.0, 15.0, 0.0),
            Vec3::new(20.0, 0.0, 10.0),
            Vec3::new(20.0, 30.0, 10.0),
            Vec3::new(0.0, 15.0, 10.0),
            Vec3::new(40.0, 15.0, 10.0),
        ],
    )
    .unwrap();
    let rim = [Vec3::new(20.0, 0.0, 20.0), Vec3::new(40.0, 15.0, 20.0), Vec3::new(20.0, 30.0, 20.0), Vec3::new(0.0, 15.0, 20.0)];
    let lid = crate::patch_edges(&open, &rim).unwrap();
    let h = checked(&lid, &[&open], reach(0.0), &|_| true);
    assert_eq!(h.faces[0].change, Change::Generated);
    assert!(h.edges.iter().all(|e| matches!(e.origins.as_slice(), [EdgeOrigin::Edge { operand: 0, .. }])));
    // Stitched: each face the one it was sewn from (its geometry checked against it), the five
    // walls each one of the open box's and the lid the patch, and the seam the edges sewn
    // together.
    let closed = crate::stitch(&[&open, &lid], 0.0).unwrap();
    let h = checked(&closed, &[&open, &lid], reach(0.0), &|_| false);
    let mut sewn: Vec<FaceOrigin> = h
        .faces
        .iter()
        .map(|f| match f.origins[..] {
            [o] => o,
            _ => panic!("a stitched face from one face: {f:?}"),
        })
        .collect();
    sewn.sort();
    let want = [(0, 0), (0, 1), (0, 2), (0, 3), (0, 4), (1, 0)].map(|(operand, face)| FaceOrigin::Face { operand, face });
    assert_eq!(sewn, want, "{h:?}");
    assert_eq!(h.edges.iter().filter(|e| e.origins.len() == 2).count(), 4);
    let patch = crate::patch_region(&Plane::XY, &Region2 { outer: square(0.0, 0.0, 10.0, 10.0), holes: vec![] }).unwrap();
    assert_eq!(patch.history().unwrap().operands, 0);
}

#[test]
fn thicken_offsets_the_surface() {
    let s = crate::patch_region(&Plane::XY, &Region2 { outer: square(0.0, 0.0, 10.0, 10.0), holes: vec![] }).unwrap();
    let t = crate::thicken(&s, 2.0, false).unwrap();
    assert!((volume(&t) - 200.0).abs() < 1e-6, "{}", volume(&t));
    // Along the sheet's normal (+Z).
    let m = t.mesh(&crate::MeshTolerance::chord(TOL)).unwrap();
    let (lo, hi) = m.positions.iter().fold((f64::MAX, f64::MIN), |(lo, hi), p| (lo.min(p.z), hi.max(p.z)));
    assert!(lo.abs() < 1e-9 && (hi - 2.0).abs() < 1e-9, "z {lo}..{hi}");
    let h = verified(&t, &s, reach(2.0));
    assert_eq!(with(h, &[face(0)]).len(), 1, "{h:?}");
    assert_eq!(with(h, &[FaceOrigin::Offset { operand: 0, face: 0 }]).len(), 1, "{h:?}");
    assert_eq!(blends(h).len(), 4, "{h:?}");
    let both = crate::thicken(&s, 2.0, true).unwrap();
    let m = both.mesh(&crate::MeshTolerance::chord(TOL)).unwrap();
    let (lo, hi) = m.positions.iter().fold((f64::MAX, f64::MIN), |(lo, hi), p| (lo.min(p.z), hi.max(p.z)));
    assert!((lo + 1.0).abs() < 1e-9 && (hi - 1.0).abs() < 1e-9, "z {lo}..{hi}");
    // Half each way: the skin in front is the face's offset, the one behind the face itself,
    // moved half the thickness, so the two skins have names of their own (#16784).
    let h = checked(&both, &[&s], Reach { made: 1.0, moved: 1.0 + 1e-6 }, &|_| false);
    assert_eq!(with(h, &[FaceOrigin::Offset { operand: 0, face: 0 }]).len(), 1, "{h:?}");
    assert_eq!(with(h, &[face(0)]).len(), 1, "{h:?}");
    let front = h.faces.iter().position(|f| f.origins[..] == [FaceOrigin::Offset { operand: 0, face: 0 }]).unwrap();
    let front_z = m.triangles.iter().zip(&m.tri_face).find(|(_, f)| **f as usize == front).and_then(|(t, _)| m.tri(t)).map(|[a, ..]| a.z).unwrap();
    assert!((front_z - 1.0).abs() < 1e-9, "the offset skin is the one along the normal: {front_z}");
    assert_eq!(blends(h).len(), 4, "{h:?}");
    let against = crate::thicken(&s, -2.0, false).unwrap();
    assert!((volume(&against) - 200.0).abs() < 1e-6);
}

/// tangency-labs/solidcraft#37149: a floor and a wall whose seam is not square to their side
/// edges, thickened into the corner. Its two sides and its walls are named from the sheet as a
/// square corner's are: the faces on the sheet are its own, the faces 3 off it their offsets, and
/// a side wall stands on its edge.
#[test]
fn thicken_a_skewed_corner_keeps_the_sides_of_the_sheet() {
    let outer = Loop2::polygon(&[Vec2::ZERO, Vec2::new(100.0, 0.0), Vec2::new(100.0, 50.0), Vec2::new(0.0, 40.0)]);
    let prism = extrude(&Plane::XY, &[Region2 { outer, holes: vec![] }], 0.0, 50.0).unwrap().pop().unwrap();
    // The floor, and the wall on the slanted edge y = 40 + x / 10.
    let kept = [face_at(&prism, Vec3::new(50.0, 20.0, 0.0)), face_at(&prism, Vec3::new(50.0, 45.0, 25.0))];
    let drop: Vec<usize> = (0..prism.face_count()).filter(|f| !kept.contains(f)).collect();
    let s = crate::remove_faces(&prism, &drop).unwrap();
    let t = crate::thicken(&s, -3.0, false).unwrap();
    let h = t.history().unwrap();
    let origins = |p: Vec3| h.faces[face_at(&t, p)].origins.clone();
    // The wall's inward normal is (1, -10, 0) / sqrt(101): 3 along it from (50, 45, 25).
    let (floor, wall) = (Vec3::new(50.0, 20.0, 0.0), Vec3::new(50.0, 45.0, 25.0));
    for (on, off) in [(floor, Vec3::new(50.0, 20.0, 3.0)), (wall, Vec3::new(50.298_511, 42.014_888, 25.0))] {
        let source = face_at(&s, on);
        assert_eq!(origins(on), [face(source)], "{h:?}");
        assert_eq!(origins(off), [FaceOrigin::Offset { operand: 0, face: source }], "{h:?}");
    }
    // The walls on the floor's edge y = 0 and on the wall's top edge, halfway through.
    assert_eq!(origins(Vec3::new(50.0, 0.0, 1.5)), [edge(edge_at(&s, Vec3::new(50.0, 0.0, 0.0)))], "{h:?}");
    assert_eq!(origins(Vec3::new(50.149_256, 43.507_444, 50.0)), [edge(edge_at(&s, Vec3::new(50.0, 45.0, 50.0)))], "{h:?}");
}

/// tangency-labs/solidcraft#13618: a hull's bottom and topside, meeting along a sharp chine and
/// narrowing along it, thickened half each way: two half walls joined across the skin. Each face's
/// two skins are named as one wall's are: the one in front its offset, the one behind the face
/// itself, moved. Nothing of the skin is left inside, and every other face stands on an edge of
/// it, the steps at the chine's two ends on the chine.
#[test]
fn thicken_a_narrowing_hull_half_each_way_names_both_skins() {
    use solidcraft_kernel_api::nets::{ControlNets as _, NetInput};
    let patch = |point: &dyn Fn(f64, f64) -> [f64; 3]| {
        let thirds = [0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0];
        let points = thirds.iter().map(|s| thirds.iter().map(|v| point(*s, *v)).collect()).collect();
        crate::backend::Solidcore.sheet_from_net(&NetInput { degree: [3, 3], knots: None, points, weights: None }).unwrap().0
    };
    let beam = |s: f64| 100.0 * (1.0 - 0.3 * s * s);
    let bottom = patch(&|s, v| [300.0 * s, beam(s) * v, 20.0 * v]);
    let topside = patch(&|s, v| [300.0 * s, beam(s) + 15.0 * v, 20.0 + 60.0 * v]);
    let skin = crate::stitch(&[&bottom, &topside], 1e-6).unwrap();
    let hull = crate::thicken(&skin, 2.0, true).unwrap();
    let h = hull.history().unwrap();
    h.check(&hull, &[&skin]).unwrap();
    for f in 0..2 {
        assert_eq!(with(h, &[FaceOrigin::Offset { operand: 0, face: f }]).len(), 1, "{h:?}");
        assert_eq!(with(h, &[face(f)]).len(), 1, "{h:?}");
    }
    assert_eq!(blends(h).len(), h.faces.len() - 4, "{h:?}");
    let on_edges: std::collections::BTreeSet<Vec<FaceOrigin>> = blends(h).into_iter().collect();
    assert_eq!(on_edges.len(), 7, "walls on the skin's six rim edges, and the steps on its chine: {h:?}");
}

#[test]
fn mirrored_copy_keeps_every_face_and_edge() {
    let b = ell();
    let m = [[-1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [100.0, 0.0, 0.0, 1.0]];
    let r = crate::transform_matrix(&b, m).unwrap();
    let h = r.history().unwrap();
    h.check(&r, &[&b]).unwrap();
    // Each edge is the mirror image of the one it says it is.
    let (rm, bm) = (r.mesh(&crate::MeshTolerance::chord(TOL)).unwrap(), b.mesh(&crate::MeshTolerance::chord(TOL)).unwrap());
    for (j, e) in h.edges.iter().enumerate() {
        let [EdgeOrigin::Edge { edge, .. }] = e.origins[..] else { panic!("edge {j}: {e:?}") };
        for p in &rm.edges[j] {
            assert!(to_edge(&bm, edge, Vec3::new(100.0 - p.x, p.y, p.z)) < 1e-6, "edge {j} is not the mirror of edge {edge}");
        }
    }
}

/// The block with a face painted: an authored boundary, so the cuts leave the faces they split
/// across their slabs in pieces (none of them joined on their common supports).
fn painted_cube() -> Body {
    cube().with_paint(Some(crate::Paint {
        opacity: 1.,
        faces: vec![crate::FacePaint { face: 0, color: [1., 0., 0.], opacity: 1., name: None }],
        name: None,
        layer: None,
    }))
}

/// The block `b` with box cuts of each common shape: a notch through the back, a pocket, a
/// step along one end, a slot across the top, a hole through, a corner bitten out.
fn box_cuts_of(b: &Body) -> Vec<(&'static str, Body, Body)> {
    [
        ("notch", Vec3::new(15.0, 25.0, -5.0), Vec3::new(25.0, 35.0, 25.0)),
        ("pocket", Vec3::new(10.0, 10.0, 10.0), Vec3::new(30.0, 20.0, 25.0)),
        ("step", Vec3::new(30.0, -5.0, 10.0), Vec3::new(45.0, 35.0, 25.0)),
        ("slot", Vec3::new(15.0, -5.0, 10.0), Vec3::new(25.0, 35.0, 25.0)),
        ("hole", Vec3::new(15.0, 10.0, -5.0), Vec3::new(25.0, 20.0, 25.0)),
        ("bite", Vec3::new(30.0, 20.0, 10.0), Vec3::new(45.0, 35.0, 25.0)),
    ]
    .into_iter()
    .map(|(name, lo, hi)| {
        let tool = box_solid(lo, hi).unwrap();
        let cut = boolean(b, &tool, BoolOp::Cut).unwrap().unwrap();
        (name, cut, tool)
    })
    .collect()
}

/// A fillet right after a box cut, on the plain and the painted block: the round stands in place
/// of the picked edge, and composed with the cut its history holds over the block and the tool.
#[test]
fn fillet_after_box_cuts() {
    let at = Vec3::new(5.0, 0.0, 20.0);
    for (b, painted) in [(cube(), false), (painted_cube(), true)] {
        for (name, cut, tool) in box_cuts_of(&b) {
            let r = crate::fillet(&cut, &[at], 2.0).unwrap();
            let h = verified(&r, &cut, reach(2.0 * 1.5));
            assert_eq!(blends(h), [vec![edge(edge_at(&cut, at))]], "{name} (painted: {painted})");
            let mut through = h.clone();
            through.substitute(0, cut.history().unwrap()).unwrap();
            through.check(&r, &[&b, &tool]).unwrap();
        }
    }
}

/// A chamfer right after a box cut, its cutter's cut going the prism way along the edge: the
/// cutter's walls meet the cut body's walls where a segment was split off. The cut body's ends
/// have their outlines in collinear edges (pocket, step, bite), each matched by the segment
/// running along it; walls the cut left in pieces across the slabs (step, slot, bite of the
/// painted block) are followed through the levels where one piece gives way to the next. Where
/// the cut joined those pieces, the line between two walls stays in edges split at the levels,
/// and each slab's edge runs along the one over its levels. Composed with the cut, over the
/// block and the tool.
#[test]
fn chamfer_after_box_cuts() {
    let at = Vec3::new(5.0, 0.0, 20.0);
    for (b, painted) in [(cube(), false), (painted_cube(), true)] {
        for (name, cut, tool) in box_cuts_of(&b) {
            let r = crate::chamfer(&cut, &[at], 2.0).unwrap();
            let h = verified(&r, &cut, reach(2.0 * 1.5));
            // The picked edge is one edge of the cut body on either block (its round is one face,
            // `fillet_after_box_cuts`), so its chamfer is one face too.
            assert_eq!(with(h, &[edge(edge_at(&cut, at))]).len(), 1, "{name} (painted: {painted}): {h:?}");
            let mut through = h.clone();
            through.substitute(0, cut.history().unwrap()).unwrap();
            through.check(&r, &[&b, &tool]).unwrap();
        }
    }
}

/// Shell, offset faces and draft straight through `crate::offset_backend`: refusals, and their
/// histories checked against the geometry and their numbers against the analytic ones.
mod smlib {
    use super::*;
    use crate::offset_backend;
    use cad_geom::det::DetMath;

    /// tangency-labs/solidcore#380: a closed shell whose wall leaves no room inside the body is
    /// refused before SMLib's offset sees it, by the body's own inradius (the L's legs are 15
    /// wide, the largest ball fits at the inner corner: 15 * sqrt(2) / (1 + sqrt(2)) = 8.79),
    /// never by its box (whose half extent, 10, the old guard used). The deepest point the
    /// search reports is what it found, not the inradius (#27213: "found", not "is"): measured
    /// 8.784922, 0.0019 short of the inner corner's 8.786797.
    #[test]
    fn a_wall_with_no_room_inside_is_refused() {
        let b = ell();
        // 15 sqrt 2 / (1 + sqrt 2) = 8.786797..., rounded up
        let inradius = 8.786_8;
        for t in [8.8, 9.5, 12.0] {
            let e = offset_backend::shell(&b, &[], t).unwrap_err().to_string();
            assert!(e.contains("no room"), "{t}: {e}");
            assert!(e.contains("shell: the wall may be too thick: no room for a cavity could be shown inside the body: "), "{t}: {e}");
            let deepest =
                e.split("the deepest point the search found is ").nth(1).and_then(|r| r.split(" mm").next()).and_then(|d| d.parse::<f64>().ok());
            assert!(deepest.is_some_and(|d| d > 8.78 && d <= inradius), "{t}: {e}");
        }
        // 8.78 leaves a cavity 0.0136 across at the inner corner: the room test finds it, and
        // the offset is what refuses it (an edge of the wall closes to nothing)
        let e = offset_backend::shell(&b, &[], 8.78).unwrap_err().to_string();
        assert!(!e.contains("no room") && e.contains("closes to nothing"), "{e}");
        let e = offset_backend::shell(&b, &[Vec3::new(5.0, 5.0, 20.0)], 8.8).unwrap_err();
        assert!(e.to_string().contains("no room"), "{e}");
        assert!(e.to_string().contains("shell: the wall may be too thick: no room for a cavity could be shown inside the body"), "{e}");
    }

    /// A hole's wall is stored as two halves; a pick on the line between them opens the whole
    /// wall (kernel-cases shell/4010). The cavity is the plate inset by 2.5 less the hole's
    /// cylinder, open to the hole.
    #[test]
    fn shell_open_at_a_hole_wall_opens_the_whole_wall() {
        let hole = Loop2::circle(Vec2::new(20.0, 15.0), 5.0);
        let plate = extrude(&Plane::XY, &[Region2 { outer: square(0.0, 0.0, 40.0, 30.0), holes: vec![hole] }], 0.0, 12.5).unwrap().pop().unwrap();
        let r = offset_backend::shell(&plate, &[Vec3::new(25.0, 15.0, 6.25)], 2.5).unwrap();
        let pi = std::f64::consts::PI;
        let want = (15000.0 - pi * 25.0 * 12.5) - (35.0 * 25.0 * 7.5 - pi * 25.0 * 7.5);
        // The measure is a mesh volume (within 1e-5 of the true one on this round hole).
        assert!((volume(&r) - want).abs() < want * 1e-5, "{} vs {want}", volume(&r));
        verified(&r, &plate, reach(2.5 * 1.5));
    }

    #[test]
    fn a_notched_half_torus_shell_opens_at_the_picked_plane() {
        let ring = crate::torus(Vec3::ZERO, 500.0, 0.5).unwrap();
        let lower_half = box_solid(Vec3::new(-501.5, -501.5, -1.5), Vec3::new(501.5, 501.5, 0.0)).unwrap();
        let half_ring = boolean(&ring, &lower_half, BoolOp::Cut).unwrap().unwrap();
        let notch = cylinder(Vec3::new(0.0, 500.5, 0.0), Vec3::Z, 0.06, 0.25).unwrap();
        let part = boolean(&half_ring, &notch, BoolOp::Cut).unwrap().unwrap();
        let shell = crate::shell(&part, &[Vec3::new(500.0, 0.0, 0.0)], 0.05).unwrap();

        // Opposite the notch, the curved wall occupies tube radii 0.45 to 0.5.
        // The opening has no material just above the removed flat face.
        assert_eq!(shell.classify_point(Vec3::new(0.0, -500.0, 0.475)).unwrap(), crate::PointClass::Inside);
        assert_eq!(shell.classify_point(Vec3::new(0.0, -500.0, 0.025)).unwrap(), crate::PointClass::Outside);
    }

    /// A 40 x 40 x 10 plate with an r2 hole 3 from its side, shelled 1.5 open at the top: the
    /// hole's offset just reaches the side's, so the walls would meet along a line. Refused,
    /// saying so and with the wall, never as SMLib's bare status.
    #[test]
    fn a_shell_whose_walls_would_meet_is_refused_saying_so() {
        let hole = Loop2::circle(Vec2::new(5.0, 20.0), 2.0);
        let plate = extrude(&Plane::XY, &[Region2 { outer: square(0.0, 0.0, 40.0, 40.0), holes: vec![hole] }], 0.0, 10.0).unwrap().pop().unwrap();
        let e = offset_backend::shell(&plate, &[Vec3::new(35.0, 20.0, 10.0)], 1.5).unwrap_err().to_string();
        assert!(e.contains("the 1.5 mm walls would meet along a line"), "{e}");
    }

    /// A wall refused for folding names a thinner wall only after building it (#20781): the
    /// walls tried run from just under the largest the kernel names, and the first that builds
    /// is the one the message gives; where none builds, the message says the wall is not the
    /// obstacle and shows no kernel internals.
    #[test]
    fn a_refused_shell_names_only_a_wall_that_builds() {
        use crate::offset_backend::{thinner_shell_hint, thinner_walls};
        use solidcraft_smlib::Error as SmError;
        let walls = thinner_walls(2.0, Some(0.8));
        assert_eq!(walls.len(), 3);
        assert!(walls.iter().all(|w| *w < 0.8 && *w > 0.0), "{walls:?}");
        assert!(thinner_walls(2.0, None).iter().all(|w| *w <= 1.0));
        let folds = SmError::WallFolds { largest: Some(0.8), at: None };
        let first = || crate::KernelError::Invalid("fold".into());
        // The 0.95 wall fails, the 0.75 wall builds: that is the one named.
        let e = thinner_shell_hint(2.0, &folds, first(), |w| w < 0.8 * 0.8).to_string();
        assert!(e.contains("a wall of 0.6 mm builds"), "{e}");
        let e = thinner_shell_hint(2.0, &folds, first(), |_| false).to_string();
        assert!(e.contains("no thinner wall builds either"), "{e}");
        assert!(!e.contains("shell_brep") && !e.contains("status") && !e.contains("1001"), "{e}");
    }

    /// The thinner walls are tried beside each other, and the answer is the one of trying them in
    /// turn: the first that builds, though a later one is done sooner; and a wall that builds
    /// stops the kernel work of those after it, never of those before.
    #[test]
    fn thinner_walls_tried_beside_each_other_name_the_first_that_builds() {
        use crate::offset_backend::first_that_builds;
        use std::sync::atomic::{AtomicBool, Ordering};
        let stopped = || solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped());
        let pause = std::time::Duration::from_millis(30);
        let late_first = |w: f64| {
            if w > 1.5 {
                std::thread::sleep(pause);
            }
            !stopped()
        };
        assert_eq!(first_that_builds(&[2.0, 1.0], late_first), Some(2.0));
        assert_eq!(first_that_builds(&[2.0, 1.0, 0.5], |w| w < 1.5), Some(1.0));
        assert_eq!(first_that_builds(&[2.0, 1.0], |_| false), None);
        assert_eq!(first_that_builds(&[], |_| true), None);
        // The first wall waits for the second to begin, and the second goes on until the first
        // stops it (each for a limited time: on one thread the second is never begun).
        let (begun, ended) = (AtomicBool::new(false), AtomicBool::new(false));
        let found = first_that_builds(&[2.0, 1.0], |w| {
            let first = w > 1.5;
            if !first {
                begun.store(true, Ordering::Relaxed);
            }
            for _ in 0..200 {
                if if first { begun.load(Ordering::Relaxed) } else { stopped() } {
                    break;
                }
                std::thread::sleep(pause);
            }
            if !first {
                ended.store(stopped(), Ordering::Relaxed);
            }
            first
        });
        assert_eq!(found, Some(2.0));
        assert_eq!(ended.into_inner(), begun.into_inner());
        // Where the kernel counts its work the walls are tried in turn, on this thread.
        let here = std::thread::current().id();
        let (found, _) =
            solidcraft_smlib::stop::within_polls(1000, || first_that_builds(&[2.0, 1.0], |w| std::thread::current().id() == here && w < 1.5));
        assert_eq!(found, Some(1.0));
    }

    /// Where the kernel refused a wall for folding and no thinner wall builds, the refusal says
    /// the wall is not the obstacle, in exactly these words.
    #[test]
    fn a_folding_shell_no_thinner_wall_fixes_says_so_in_its_words() {
        use crate::offset_backend::thinner_shell_hint;
        use solidcraft_smlib::Error as SmError;
        let folds = SmError::WallFolds { largest: None, at: None };
        let e = thinner_shell_hint(1.5875, &folds, crate::KernelError::Invalid("fold".into()), |_| false);
        assert_eq!(
            e,
            crate::KernelError::Invalid(
                "shell: the kernel refused a wall of 1.5875 mm, and no thinner wall builds either, so the wall is not the obstacle: \
                 a face of the body curves too tightly to offset inwards, or the body has faces too small or too many to offset into a solid \
                 (a curve cut as many tiny flat pieces, for example); round the tight bend or rebuild the body with smoother faces"
                    .into()
            )
        );
    }

    /// The bound a fold refusal names is the face's least radius rounded up to a hundredth of a
    /// millimetre (two significant figures under 0.1 mm). Every wall at or past the radius folds,
    /// and the bound is at or over the radius, so "the wall must be thinner than" it is true.
    #[test]
    fn a_fold_names_a_bound_at_or_over_the_radius() {
        use solidcraft_kernel_api::error::fold_wall_bound;
        for (radius, bound) in
            [(0.668634, 0.67), (0.6747217659156589, 0.68), (0.25, 0.25), (1.457435, 1.46), (2.0, 2.0), (0.0834, 0.084), (0.005, 0.005)]
        {
            let named = fold_wall_bound(radius);
            assert!((named - bound).abs() < 1e-12, "{radius}: {named}");
            assert!(named >= radius * (1.0 - 1e-12), "{radius}: {named}");
        }
    }

    /// A wall refused for folding says where the fold is proved and the largest wall that works
    /// on that side; one that rounds to 0 mm says that no wall works on that side, because the
    /// face comes to a crease there, rather than naming a 0 mm wall.
    #[test]
    fn a_folding_wall_names_where_it_folds_and_a_crease_as_a_crease() {
        let folds = |largest, at| crate::KernelError::WallFolds { op: "thicken".into(), largest, at }.to_string();
        assert_eq!(
            folds(Some(0.25), Some([1.0, -2.5, 3.0])),
            "invalid input: thicken: the wall is thicker than the face curves at (1, -2.5, 3), so the face's offset would fold there; on that side the wall must be thinner than 0.25 mm"
        );
        let crease = folds(Some(1e-9), Some([1.0, 2.0, 3.0]));
        assert!(crease.contains("comes to a sharp crease or point at (1, 2, 3)") && crease.contains("at any wall on that side"), "{crease}");
        assert!(!crease.contains("largest wall"), "{crease}");
        assert_eq!(folds(None, None), "invalid input: thicken: the wall is thicker than a face curves, so the face's offset would fold there");
    }

    /// A shell the kernel refuses for any other reason than a fold (a result that is not a solid,
    /// a refusal of its own, a status) at every wall keeps the kernel's refusal (solidcore#3424):
    /// a kernel defect is never told to the user as a face that curves too tightly. A thinner
    /// wall that builds is still named.
    #[test]
    fn a_shell_refused_at_every_wall_for_another_reason_keeps_the_kernels_refusal() {
        use crate::offset_backend::thinner_shell_hint;
        use solidcraft_smlib::Error as SmError;
        let not_solid = SmError::RefusedWithDiagnostic {
            refusal: solidcore_ops::Error::NotSolid,
            diagnostic: "offset::offset_executive::p2::shell_brep: the body built is not a manifold solid, as its input was".into(),
        };
        for (failure, solid) in
            [(not_solid, true), (SmError::NotSolid, true), (SmError::Status(1001), false), (SmError::Solidcore("shell: refused".into()), false)]
        {
            let first = crate::KernelError::Failed(format!("SMLib shell: operation: {failure}"));
            let e = thinner_shell_hint(1.5875, &failure, first.clone(), |_| false);
            assert_eq!(e, first, "{failure:?}");
            let e = thinner_shell_hint(1.5875, &failure, first.clone(), |w| w <= 0.8).to_string();
            // a bare status names no cause: the hint does not read one into it
            let why = if solid {
                "the walls offset from this body do not close into a solid"
            } else {
                "the kernel cannot offset this body's faces into that wall"
            };
            assert!(e.contains(&format!("{why}; a wall of 0.79375 mm builds")), "{e}");
        }
        // a result that closes but that a check refuses is not said to be open (#40400)
        let refused = SmError::ResultRefused(solidcore_ops::Error::NotSolid);
        let first = crate::KernelError::Failed(format!("SMLib shell: operation: {refused}"));
        let e = thinner_shell_hint(1.5875, &refused, first, |w| w <= 0.8).to_string();
        assert!(e.contains("the walls offset from this body come out with a faulty face or edge; a wall of 0.79375 mm builds"), "{e}");
    }

    /// The kernel's typed causes as the shell's hint names them (#18284, #18239): an edge of the
    /// offset that closes to nothing, a gap in a face's offset loops, or a body that is not a
    /// manifold solid is never told as a face that curves too tightly, nor as one another.
    #[test]
    fn a_shell_hint_names_the_kernels_own_cause() {
        use crate::offset_backend::thinner_shell_hint;
        use solidcore_ops::{Error as Ops, OffsetRefusal as Why, Unsoundness};
        use solidcraft_smlib::Error as SmError;
        let typed = |why| SmError::RefusedWithDiagnostic { refusal: Ops::OffsetRefused { face: None, why }, diagnostic: "offset::…".into() };
        let cases = [
            (typed(Why::NotCertified { distance: -0.5 }), "the kernel could not tell whether a face moved in that far would fold over itself"),
            (typed(Why::EdgeVanishes { closes: None }), "an edge of the wall closes to nothing"),
            (
                SmError::Refused(Ops::OffsetRefused { face: Some(3), why: Why::EdgeVanishes { closes: None } }),
                "an edge of the wall closes to nothing",
            ),
            (typed(Why::Unsound { what: Unsoundness::NotManifoldSolid }), "the walls offset from this body do not close into a solid"),
            (
                typed(Why::LoopGapUncertified),
                "a bridge across a gap in the outline of a face's offset is not certified within tolerance; no largest wall is certified",
            ),
            (typed(Why::TangentGapUncertified), "where an open face is tangent to a round, an end of the step between them falls off its edge"),
            (
                typed(Why::Collapses { distance: -2.0, radius: 1.5 }),
                "a face's offset collapses onto a line or point, as the face curves with a radius of 1.5 mm",
            ),
            (
                typed(Why::VoidsTouch { face: Some(7), at: [0.0, 0.0, 23.0] }),
                "the kernel refuses the offset: the wall is exactly half the radius of the dome of face 7: its inset ball, kept as a void of its own above that wall, would touch the main cavity at one point (0.0000, 0.0000, 23.0000)",
            ),
            (
                typed(Why::SeamIncidence { face: Some(2), ends: 1, rims: 1 }),
                "the kernel refuses the offset: the offset of face 2 loses its surface's seam, which meets the face's boundary at 1 end on 1 rim",
            ),
        ];
        for (failure, why) in cases {
            let first = crate::KernelError::Failed(format!("SMLib shell: operation: {failure}"));
            let e = thinner_shell_hint(2.4, &failure, first.clone(), |w| w <= 0.6).to_string();
            assert!(e.contains(&format!("shell: the kernel refused a wall of 2.4 mm: {why}")) && e.contains("a wall of 0.6 mm builds"), "{e}");
            assert!(!e.contains("curves tighter") && !e.contains("curves too tightly") && !e.contains("offset::"), "{e}");
            // where no thinner wall builds, the kernel's own refusal, naming its cause; a face it
            // could not settle, in plain words with what to do (#36479)
            if matches!(&failure, SmError::RefusedWithDiagnostic { refusal: Ops::OffsetRefused { why: Why::NotCertified { .. }, .. }, .. }) {
                let e = thinner_shell_hint(2.4, &failure, first, |_| false).to_string();
                assert!(e.contains("a face of the body could not be moved in by 2.4 mm") && e.contains("add that shape after the Shell"), "{e}");
                continue;
            }
            assert_eq!(thinner_shell_hint(2.4, &failure, first.clone(), |_| false), first, "{failure:?}");
        }
    }

    /// #37063: a wall that parts two faces at their corner is refused with both faces and what
    /// helps, as invalid input, which no certified run repeats. A half and a quarter of the wall
    /// are tried however wide the gap is, and the first that builds is named.
    #[test]
    fn a_shell_that_parts_two_faces_names_both_and_a_thinner_wall_that_builds() {
        use crate::offset_backend::gap_refusal;
        use solidcore_ops::{Error as Ops, OffsetRefusal as Why};
        use solidcraft_smlib::Error as SmError;
        let said = |off: f64, thickest: f64| {
            let why = Why::LoopGapOpen { beside: Some(7), off, tolerance: 3e-4 };
            let failure = SmError::RefusedWithDiagnostic { refusal: Ops::OffsetRefused { face: Some(18), why }, diagnostic: "offset::…".into() };
            let tried = std::sync::Mutex::new(Vec::new());
            let first = crate::KernelError::Failed("first".into());
            let e = gap_refusal(0.4, &failure, first, |w| {
                tried.lock().unwrap().push(w);
                w <= thickest
            });
            assert!(matches!(&e, crate::KernelError::Invalid(m) if m.contains("face 18 and face 7 no longer meet at their corner")), "{e}");
            assert!(e.to_string().contains("round or shape that corner after the Shell"), "{e}");
            let mut tried = tried.into_inner().unwrap();
            tried.sort_by(f64::total_cmp);
            (tried, e.to_string())
        };
        // a gap just past the tolerance, and one a hundred times it
        for off in [5e-4, 3e-2] {
            let (_, e) = said(off, 0.2);
            assert!(e.contains("; a wall of 0.2 mm builds;"), "{e}");
            let (tried, e) = said(off, 0.1);
            assert!(tried == [0.1, 0.2] && e.contains("; a wall of 0.1 mm builds;"), "{tried:?} {e}");
            let (tried, e) = said(off, 0.0);
            assert!(tried == [0.1, 0.2] && !e.contains("builds"), "{tried:?} {e}");
        }
    }

    /// #38609 review: a block of 23 x 35 x 32 mm with a ball of radius 6.612 mm on its corner. A
    /// closed shell of 2.735 mm parts two faces at a corner by far more than the kernel joins, and
    /// half that wall builds all the same: the refusal names it.
    #[test]
    fn a_ball_on_a_corner_is_refused_with_the_thinner_wall_that_builds() {
        let block = crate::box_solid(Vec3::ZERO, Vec3::new(23.0, 35.0, 32.0)).unwrap();
        let ball = crate::sphere(Vec3::new(23.425, 34.634, 30.327), 6.612).unwrap();
        let part = crate::boolean(&block, &ball, crate::BoolOp::Union).unwrap().unwrap();
        let e = offset_backend::shell(&part, &[], 2.735).unwrap_err();
        assert!(e.to_string().contains("no longer meet at their corner") && e.to_string().contains("; a wall of 1.3675 mm builds;"), "{e}");
        let made = offset_backend::shell(&part, &[], 1.3675).unwrap();
        assert!(made.validity().is_empty(), "{:?}", made.validity());
        assert_eq!(made.shell_count(), 2, "an outside and a cavity");
    }

    /// #37063: a cube rounded on every edge, whose corner patches run to a point where they meet
    /// the rounds unevenly. Moved in by 0.4 mm, patch 18 and the round beside it part by 3.2e-3 mm,
    /// ten times what the kernel joins there. The fast run leaves the refusal to the certified run
    /// that follows it, which can close a gap the fast run measures open, and the refusal that is
    /// shown names both faces.
    #[test]
    fn a_cube_whose_corner_patch_parts_from_its_round_is_refused_naming_both() {
        use crate::rigor::{CertifiedRetry, Rigor, with_rigor};
        let text = include_str!("../../../solidcore/crates/solidcore-step/tests/fixtures/rounded-cube-conic-corners.step");
        let cube = crate::step_import(text).unwrap().bodies.remove(0).body;
        let (e_fast, worded, e_cert) = std::thread::scope(|scope| {
            let h_fast = std::thread::Builder::new()
                .stack_size(16 << 20)
                .spawn_scoped(scope, || {
                    let retry = CertifiedRetry::follows(true);
                    let e = with_rigor(Rigor::Fast, || offset_backend::shell(&cube, &[], 0.4)).unwrap_err();
                    let worded = retry.worded_by_rigor();
                    drop(retry);
                    (e, worded)
                })
                .unwrap();
            let e_cert = with_rigor(Rigor::Certified, || offset_backend::shell(&cube, &[], 0.4)).unwrap_err();
            let (e_fast, worded) = h_fast.join().unwrap();
            (e_fast, worded, e_cert)
        });
        assert!(worded, "{e_fast}");
        assert!(matches!(&e_cert, crate::KernelError::Invalid(m) if m.contains("face 18 and face 6 no longer meet at their corner")), "{e_cert}");
        assert!(!e_cert.to_string().contains("builds"), "{e_cert}");
        let shared = cube.edge_faces_and_points().into_iter().any(|(faces, _)| faces.contains(&18) && faces.contains(&6));
        assert!(shared, "the two faces share an edge");
    }

    /// #17272: where two opposite faces lie exactly twice the wall apart, the kernel names half
    /// their gap, which is the refused wall itself: only at that wall do the insets meet on one
    /// plane, so the hint asks for a wall slightly thinner or thicker, never saying that the refused
    /// one is the largest that fits. A thicker wall, whose insets cross, must be thinner than half.
    #[test]
    fn a_shell_where_the_walls_meet_asks_for_another_wall_than_the_refused_one() {
        use crate::offset_backend::thinner_shell_hint;
        use solidcore_ops::{Error as Ops, OffsetRefusal as Why};
        use solidcraft_smlib::Error as SmError;
        let said = |wall: f64| {
            let failure = SmError::RefusedWithDiagnostic {
                refusal: Ops::OffsetRefused { face: None, why: Why::WallsMeetAcross { distance: -wall, largest: 2.0 } },
                diagnostic: "offset::…".into(),
            };
            let first = crate::KernelError::Failed(format!("SMLib shell: operation: {failure}"));
            thinner_shell_hint(wall, &failure, first, |w| w <= 1.5).to_string()
        };
        let e = said(2.0);
        assert!(e.contains("shell: the kernel refused a wall of 2 mm: the wall is exactly half the width between two opposite faces"), "{e}");
        assert!(e.contains("slightly thinner or slightly thicker than 2 mm") && e.contains("a wall of 1 mm builds"), "{e}");
        assert!(!e.contains("largest wall that fits") && !e.contains("must be thinner"), "{e}");
        let e = said(3.0);
        assert!(e.contains("a wall there must be thinner than 2 mm") && e.contains("a wall of 1.5 mm builds"), "{e}");
    }

    /// The typed refusal SMLib gives a closed shell of `b` with a wall of `t`.
    fn closed_shell_refusal(b: &Body, t: f64) -> solidcraft_smlib::Error {
        let (sb, _) = crate::native::smlib_body_ordered(b).unwrap();
        sb.tagged(0).unwrap().shell(&[], 1e-3, -t).err().unwrap_or_else(|| panic!("a closed shell of {t} builds"))
    }

    /// #18284: a 100 × 100 × 50 block with two r 10 bosses on top, 18 apart, shelled closed.
    /// The bosses' insets, of radius 10 - t on the same axes, miss each other from
    /// t = (10 + 10 - 18) / 2 = 1. At 1 itself they touch along a line, which bounds no solid, and
    /// the kernel refuses the wall as parting the bosses' insets, saying it must be thinner than
    /// 1; the hint says that and names a thinner wall that builds (0.5, whose insets of 9.5 still
    /// cross). Never a largest wall of 1, which is refused, nor a result that is not a solid. Past
    /// 1 each boss holds a hollow of its own, π (10 - t)² by 20: the shell builds, with a cavity.
    #[test]
    fn a_closed_shell_of_crossing_bosses_says_how_thin_the_wall_must_be() {
        let block = box_solid(Vec3::new(-50.0, -50.0, 0.0), Vec3::new(50.0, 50.0, 50.0)).unwrap();
        let boss = |y: f64| cylinder(Vec3::new(20.0, y, 50.0), Vec3::Z, 10.0, 20.0).unwrap();
        let b = boolean(&block, &boss(-9.0), BoolOp::Union).unwrap().unwrap();
        let b = boolean(&b, &boss(9.0), BoolOp::Union).unwrap().unwrap();
        let parted = |r: &solidcore_ops::Error| {
            matches!(
                r,
                solidcore_ops::Error::OffsetRefused { why: solidcore_ops::OffsetRefusal::BossInsetsPart { below, .. }, .. } if (*below - 1.0).abs() < 1e-9
            )
        };
        // All 5 shell checks read immutable `&b` independently.
        let jobs = [0u8, 1, 2, 3, 4];
        let workers = std::thread::available_parallelism().map_or(2, usize::from).min(jobs.len()).max(1);
        let next = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|scope| {
            let handles: Vec<_> = (0..workers)
                .map(|_| {
                    std::thread::Builder::new()
                        .stack_size(8 << 20)
                        .spawn_scoped(scope, || {
                            loop {
                                let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                let Some(&job) = jobs.get(idx) else { break };
                                match job {
                                    0 => {
                                        let refusal = closed_shell_refusal(&b, 1.0);
                                        assert!(
                                            matches!(&refusal, solidcraft_smlib::Error::RefusedWithDiagnostic { refusal, .. } | solidcraft_smlib::Error::Refused(refusal) if parted(refusal)),
                                            "{refusal:?}"
                                        );
                                    }
                                    1 => {
                                        let e = offset_backend::shell(&b, &[], 1.0).unwrap_err().to_string();
                                        assert!(
                                            e.contains(
                                                "shell: the kernel refused a wall of 1 mm: the wall parts the insets of two bosses whose sides cross, so the walls do not \
                                                 meet where the sides do; a wall there must be thinner than 1 mm; a wall of 0.5 mm builds"
                                            ),
                                            "{e}"
                                        );
                                        assert!(!e.contains("largest wall that fits") && !e.contains("not a manifold solid"), "{e}");
                                    }
                                    _ => {
                                        let t = [2.0, 4.0, 5.0][(job - 2) as usize];
                                        let made = offset_backend::shell(&b, &[], t).unwrap();
                                        assert!(made.validity().is_empty(), "{t}: {:?}", made.validity());
                                        assert_eq!(made.shell_count(), 2, "{t}: an outside and a cavity");
                                        let hollow =
                                            (100.0 - 2.0 * t) * (100.0 - 2.0 * t) * (50.0 - 2.0 * t) + 40.0 * std::f64::consts::PI * (10.0 - t) * (10.0 - t);
                                        let got = made.measured_volume().unwrap();
                                        assert!((got - (512_331.466_986_848_7 - hollow)).abs() < 1e-6, "{t}: {got}");
                                    }
                                }
                            }
                        })
                        .unwrap()
                })
                .collect();
            for h in handles {
                h.join().unwrap();
            }
        });
    }

    /// Bosses that touch along a line, shelled closed with a wall of 3, are hollowed to the volume
    /// by hand or refused by name, never made a body that is not valid. By hand: a Ø100 × 50
    /// cylinder, less its hollow (r 47, 44 high), with each boss's area and that of its inset over
    /// its height: a pair r 10 that only touches. A third boss
    /// that touches one of two whose insets part leaves these refused.
    #[test]
    fn a_closed_shell_of_touching_bosses_is_right_or_refused() {
        let on = |bosses: &[(f64, f64, f64, f64)]| {
            let mut b = cylinder(Vec3::ZERO, Vec3::Z, 50.0, 50.0).unwrap();
            for &(x, y, r, h) in bosses {
                let boss = cylinder(Vec3::new(x, y, 50.0), Vec3::Z, r, h).unwrap();
                b = boolean(&b, &boss, BoolOp::Union).unwrap().unwrap();
            }
            b
        };
        let made = crate::shell(&on(&[(-10.0, 0.0, 10.0, 20.0), (10.0, 0.0, 10.0, 20.0)]), &[], 3.0).unwrap();
        assert!(made.validity().is_empty(), "{:?}", made.validity());
        let want = std::f64::consts::PI * (50.0 * 50.0 * 50.0 - 47.0 * 47.0 * 44.0 + 2.0 * (10.0 * 10.0 - 7.0 * 7.0) * 20.0);
        let got = made.measured_volume().unwrap();
        assert!((got - want).abs() < 1e-6 * want, "{got} for {want}");
        for h in [20.0, 12.0] {
            let b = on(&[(10.0, 0.0, 8.0, 20.0), (-5.0, 0.0, 8.0, h), (-18.0, 0.0, 5.0, 20.0)]);
            let e = crate::shell(&b, &[], 3.0).unwrap_err().to_string();
            assert!(e.contains("the wall parts the insets of two bosses whose sides cross"), "{e}");
        }
    }

    /// #18239's S0711 in small: a 30 long prism whose section is a 20 wide base rising in
    /// straight flanks to a 2 wide crest, an arc of radius 20, at height 10.
    fn round_crested_prism() -> Body {
        use solidcore_record::profile::Seg2;
        let top = 399f64.sqrt();
        let start = top.det_atan2(1.0);
        let segs = vec![
            Seg2::Line { a: Vec2::new(-10.0, 0.0), b: Vec2::new(10.0, 0.0) },
            Seg2::Line { a: Vec2::new(10.0, 0.0), b: Vec2::new(1.0, 10.0) },
            Seg2::Arc { center: Vec2::new(0.0, 10.0 - top), radius: 20.0, start, sweep: std::f64::consts::PI - 2.0 * start },
            Seg2::Line { a: Vec2::new(-1.0, 10.0), b: Vec2::new(-10.0, 0.0) },
        ];
        extrude(&Plane::XY, &[Region2 { outer: Loop2 { segs }, holes: vec![] }], 0.0, 30.0).unwrap().pop().unwrap()
    }

    /// [`round_crested_prism`]'s base under a crest of three flats, 3 wide: a bevel either side, from
    /// (±1.5, 9.7) up to (±0.7, 10), and a flat top between them. A wall of 3 uses up both bevels
    /// and then the flat between them, which the kernel still refuses. The hollow would be a
    /// triangle: the flanks moved in meet at 6.860, under the top moved in, at 7.
    fn bevelled_crest_prism() -> Body {
        let at = [(-10.0, 0.0), (10.0, 0.0), (1.5, 9.7), (0.7, 10.0), (-0.7, 10.0), (-1.5, 9.7)].map(|(x, y)| Vec2::new(x, y));
        let segs = (0..at.len()).map(|i| solidcore_record::profile::Seg2::Line { a: at[i], b: at[(i + 1) % at.len()] }).collect();
        extrude(&Plane::XY, &[Region2 { outer: Loop2 { segs }, holes: vec![] }], 0.0, 30.0).unwrap().pop().unwrap()
    }

    /// A wall of 3 uses up the round crest along its whole length: the flanks moved in by 3 meet
    /// at height 6.627, under the crest's own offset at 7.025, so the hollow is a prism over a
    /// triangle. With n = sqrt(181) the length of a flank, the flanks moved in are
    /// x = ±(10 - 0.9 y - 0.3 n): they meet at y = (10 - 0.3 n) / 0.9 and stand
    /// w = 7.3 - 0.3 n either side of the middle at y = 3, so the triangle's area is w² / 0.9 and
    /// the hollow, 24 long, 284.083 mm³. The part is 30 (110 + 400 a - sqrt(399)), a = asin(1/20),
    /// and the shell the difference, 3016.917 mm³.
    #[test]
    fn a_closed_shell_whose_round_crest_is_used_up_closes_along_a_ridge() {
        let shelled = offset_backend::shell(&round_crested_prism(), &[], 3.0).unwrap();
        let w = 7.3 - 0.3 * 181f64.sqrt();
        let a = (1.0f64 / 20.0).det_asin();
        let want = 30.0 * (110.0 + 400.0 * a - 399f64.sqrt()) - 24.0 * w * w / 0.9;
        assert!((want - 3016.917).abs() < 1e-3);
        let volume = crate::measure(&shelled).unwrap().volume;
        assert!((volume - want).abs() < 1e-3, "{volume} against {want}");
    }

    /// Shelled closed, each bevel of the crest shortens by tan(14.11°) + tan(10.28°) = 0.433 of
    /// the wall, half the turns at its two ends, and with its length of 0.854 closes to nothing
    /// past about 1.98: at 3 an edge of the offset vanishes (the kernel's `EdgeVanishes`), and the
    /// hint names that, never a face that curves nor a body that is not a solid. A wall of 1.5
    /// keeps the crest and builds.
    #[test]
    fn a_closed_shell_whose_crest_closes_says_an_edge_closes_to_nothing() {
        let b = bevelled_crest_prism();
        let refusal = closed_shell_refusal(&b, 3.0);
        let vanishes = |r: &solidcore_ops::Error| {
            matches!(r, solidcore_ops::Error::OffsetRefused { why: solidcore_ops::OffsetRefusal::EdgeVanishes { .. }, .. })
        };
        assert!(
            matches!(&refusal, solidcraft_smlib::Error::RefusedWithDiagnostic { refusal, .. } | solidcraft_smlib::Error::Refused(refusal) if vanishes(refusal)),
            "{refusal:?}"
        );
        let e = offset_backend::shell(&b, &[], 3.0).unwrap_err().to_string();
        assert!(e.contains("shell: the kernel refused a wall of 3 mm: an edge of the wall closes to nothing"), "{e}");
        assert!(!e.contains("curves") && !e.contains("do not close into a solid"), "{e}");
        assert!(e.contains("a wall of 1.5 mm builds"), "{e}");
    }

    /// The crest above refused in a fast run that the evaluation runs again certified: the
    /// refusal is dropped for the certified run's, so no thinner wall is tried for it (each is a
    /// whole shell); it is the kernel's own refusal, with the same failure code, and the run says
    /// its wording depends on its rigor, so the evaluation runs the certified run whatever the
    /// refusal's kind. Run certified, or fast with no certified run after it (a preview), the
    /// hint is tried and named as before; the fast one still says its wording is its rigor's (the
    /// walls it tried were built fast), so a preview does not keep it as the feature's result.
    #[test]
    fn a_fast_shell_refusal_run_again_certified_tries_no_thinner_wall() {
        use crate::rigor::{CertifiedRetry, Rigor, with_rigor};
        let b = bevelled_crest_prism();
        let hinted = offset_backend::shell(&b, &[], 3.0).unwrap_err();
        let hinted_code = crate::failure::code_for(&hinted);
        let retry = CertifiedRetry::follows(true);
        let bare = with_rigor(Rigor::Fast, || offset_backend::shell(&b, &[], 3.0)).unwrap_err();
        assert!(retry.worded_by_rigor(), "{bare}");
        drop(retry);
        let e = bare.to_string();
        assert!(!e.contains("builds") && !e.contains("does not fit"), "{e}");
        assert!(hinted_code.is_some(), "{hinted}");
        assert_eq!(crate::failure::code_for(&bare), hinted_code, "{e}");
        for (rigor, retried) in [(Rigor::Certified, true), (Rigor::Fast, false)] {
            let retry = CertifiedRetry::follows(retried);
            let e = with_rigor(rigor, || offset_backend::shell(&b, &[], 3.0)).unwrap_err().to_string();
            assert_eq!(retry.worded_by_rigor(), rigor == Rigor::Fast, "{e}");
            drop(retry);
            assert!(e.contains("shell: the kernel refused a wall of 3 mm: an edge of the wall closes to nothing"), "{e}");
            assert!(e.contains("a wall of 1.5 mm builds"), "{e}");
        }
    }

    /// Two bars of radius `r` and length `h` from one point, the second leaning by `deg`, and a
    /// pick on the outer part of each far end.
    fn merging_bars(deg: f64, r: f64, h: f64) -> (Body, [Vec3; 2]) {
        let (s, c) = deg.to_radians().det_sin_cos();
        let axis = Vec3::new(s, 0.0, c);
        let bar = |axis: Vec3| cylinder(Vec3::ZERO, axis, r, h).unwrap();
        let body = boolean(&bar(Vec3::Z), &bar(axis), BoolOp::Union).unwrap().unwrap();
        (body, [Vec3::new(-5.0 / 13.0 * r, 0.0, h), axis * h + Vec3::new(c, 0.0, -s) * (5.0 / 13.0 * r)])
    }

    /// The points a refusal names, in the form `solid.shell` takes them.
    fn points_named(said: &str) -> Vec<Vec3> {
        said.split('[')
            .skip(1)
            .map(|rest| {
                let xyz: Vec<f64> = rest[..rest.find(']').unwrap()].split(", ").map(|v| v.parse().unwrap()).collect();
                Vec3::new(xyz[0], xyz[1], xyz[2])
            })
            .collect()
    }

    /// #40915: two bars that merge so narrowly that each passes through the other's far end, so
    /// each end is two flat faces that meet at corners only. A shell opened at the two large faces
    /// is refused with a point on each small one, and builds with those points added: the body less
    /// the bars of the inner radius from the wall up.
    #[test]
    fn a_shell_open_at_part_of_a_flat_end_names_the_rest_of_it_which_builds() {
        use crate::rigor::{Rigor, with_rigor};
        for deg in [12.0, 12.7, 15.0] {
            let (body, open) = merging_bars(deg, 13.0, 80.0);
            for wall in [0.5, 1.0, 2.0] {
                let shell = |open: &[Vec3]| with_rigor(Rigor::Fast, || offset_backend::shell(&body, open, wall));
                let e = shell(&open).unwrap_err();
                assert!(matches!(e, crate::KernelError::Invalid(_)), "{e}");
                let e = e.to_string();
                assert!(
                    e.contains(&format!("at corners only, and the kernel cannot close the end there with a wall of {wall} mm; open them")),
                    "{e}"
                );
                let named = points_named(&e);
                assert_eq!(named.len(), 2, "{e}");
                let made = shell(&[&open[..], &named].concat()).unwrap();
                assert!(made.validity().is_empty(), "{deg} {wall}: {:?}", made.validity());
                let (s, c) = deg.to_radians().det_sin_cos();
                let bore = |axis: Vec3| cylinder(axis * wall, axis, 13.0 - wall, 80.0 - wall).unwrap();
                let inside = boolean(&bore(Vec3::Z), &bore(Vec3::new(s, 0.0, c)), BoolOp::Union).unwrap().unwrap();
                let volume = |b: &Body| crate::measure_mass(b).unwrap().volume;
                let (is, want) = (volume(&made), volume(&body) - volume(&inside));
                assert!((is - want).abs() < 1e-7 * volume(&body), "{deg} {wall}: {is} for {want}");
            }
        }
    }

    /// The same bars where the evaluation would run a refused shell again certified (#40915): from
    /// the wall that can close no small face on, the fast answer is final. A thinner wall is left to
    /// the certified run, since a proof may close it: 0.05 mm at 18 degrees builds there.
    #[test]
    fn a_fast_shell_names_the_rest_of_a_flat_end_at_once_only_where_no_wall_could_close_it() {
        use crate::rigor::{CertifiedRetry, Rigor, with_rigor};
        let (body, open) = merging_bars(12.7, 13.0, 80.0);
        for (wall, last) in [(0.9, false), (0.95, true), (2.0, true)] {
            let retry = CertifiedRetry::follows(true);
            let e = with_rigor(Rigor::Fast, || offset_backend::shell(&body, &open, wall)).unwrap_err();
            assert_eq!(retry.worded_by_rigor(), !last, "{wall}: {e}");
            assert_eq!(points_named(&e.to_string()).len(), if last { 2 } else { 0 }, "{wall}: {e}");
        }
        let (body, open) = merging_bars(18.0, 13.0, 80.0);
        // the lids stay: both small faces and the strips beside them are walls, with an inside, so
        // it has more faces and holds more than the shell with those faces open
        let lidded = offset_backend::shell(&body, &open, 0.05).unwrap();
        assert!(lidded.validity().is_empty(), "{:?}", lidded.validity());
        let small = Vec3::new(12.9, 0.0, 80.0);
        let (s, c) = 18f64.to_radians().det_sin_cos();
        let other = Vec3::new(80.0 * s - 12.9 * c, 0.0, 80.0 * c + 12.9 * s);
        let opened = offset_backend::shell(&body, &[open[0], open[1], small, other], 0.05).unwrap();
        let volume = |b: &Body| crate::measure_mass(b).unwrap().volume;
        assert_eq!((lidded.face_count(), opened.face_count()), (28, 22));
        assert!((volume(&lidded) - volume(&opened) - 0.101934).abs() < 1e-5, "{} {}", volume(&lidded), volume(&opened));
        for p in [small, other] {
            assert!(lidded.nearest_face(p).unwrap().0 < 1e-6 && opened.nearest_face(p).unwrap().0 > 1e-3, "{p}");
        }
    }

    /// A stop during the extra try, or anywhere before it, comes back as the stop, never as a
    /// refusal: both where the fast answer is final (2 mm) and where no wall was left out (0.5 mm).
    #[test]
    fn a_shell_stopped_while_the_rest_of_a_flat_end_is_tried_is_a_stop() {
        use crate::rigor::{Rigor, with_rigor};
        use solidcraft_smlib::stop::within_polls;
        let (body, open) = merging_bars(12.7, 13.0, 80.0);
        for wall in [2.0, 0.5] {
            let shell = |polls| within_polls(polls, || with_rigor(Rigor::Fast, || offset_backend::shell(&body, &open, wall)).unwrap_err());
            // how many times a whole run checks for a stop, to a twenty-fifth
            let (mut runs, mut whole) = (0u64, 1u64);
            while shell(whole).1 {
                (runs, whole) = (whole, whole * 2);
            }
            while whole - runs > whole / 25 + 1 {
                let mid = runs + (whole - runs) / 2;
                if shell(mid).1 { runs = mid } else { whole = mid }
            }
            for hundredths in [5, 10, 15] {
                let polls = whole - whole * hundredths / 100;
                let (e, stopped) = shell(polls);
                assert!(stopped && matches!(e, crate::KernelError::Stopped(_)), "{wall} mm, stopped at check {polls} of {whole}: {e}");
            }
        }
    }

    /// A tube of outer radius 1 shelled open at the top by 2 mm cannot fit; whatever wall the
    /// refusal offers builds when used (#20781).
    #[test]
    fn a_shell_hint_on_a_thin_rod_builds_when_used() {
        let rod = cylinder(Vec3::ZERO, Vec3::Z, 1.0, 10.0).unwrap();
        let top = Vec3::new(0.2, 0.2, 10.0);
        match offset_backend::shell(&rod, &[top], 2.0) {
            Ok(_) => {}
            Err(e) => {
                let e = e.to_string();
                if let Some(at) = e.rfind("a wall of ").and_then(|i| e[i + 10..].find(" mm builds").map(|j| (i + 10, i + 10 + j))) {
                    let w: f64 = e[at.0..at.1].parse().unwrap();
                    assert!(offset_backend::shell(&rod, &[top], w).is_ok(), "{e}");
                } else {
                    assert!(!e.contains("shell_brep") && !e.contains("status 1001"), "{e}");
                }
            }
        }
    }

    /// #20781's situation: the largest wall the kernel names is a face's own radius of
    /// curvature, a wall that itself collapses. A post of radius 0.8276550758693992 stands on a
    /// plate whose rim is many small flat faces (a curve cut as flat pieces). Shelled 2 mm
    /// open at the post's top, the wall is refused, and whatever the refusal offers is strictly under
    /// that radius and builds when used; where no wall builds it says so plainly.
    #[test]
    fn a_shell_wall_named_under_a_radius_limit_builds_when_used() {
        const R: f64 = 0.8276550758693992;
        let rim: Vec<Vec2> = (0..96)
            .map(|i| {
                let a = std::f64::consts::TAU * f64::from(i) / 96.0;
                Vec2::new(8.0 * a.det_cos(), 8.0 * a.det_sin())
            })
            .collect();
        let plate = extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&rim), holes: vec![] }], 0.0, 10.0).unwrap().pop().unwrap();
        let post = cylinder(Vec3::new(0.0, 0.0, 9.0), Vec3::Z, R, 7.0).unwrap();
        let body = boolean(&plate, &post, BoolOp::Union).unwrap().unwrap();
        let top = Vec3::new(0.1, 0.1, 16.0);
        // The wall that is the radius itself collapses: it is never a wall to name.
        let (r_res, e) = std::thread::scope(|scope| {
            let h_r = std::thread::Builder::new().stack_size(16 << 20).spawn_scoped(scope, || offset_backend::shell(&body, &[top], R)).unwrap();
            let e = offset_backend::shell(&body, &[top], 2.0).unwrap_err().to_string();
            (h_r.join().unwrap(), e)
        });
        assert!(r_res.is_err(), "a wall of the post's own radius builds");
        let named = e.rfind("a wall of ").and_then(|i| e[i + 10..].find(" mm builds").map(|j| e[i + 10..i + 10 + j].to_string()));
        match named {
            Some(w) => {
                let w: f64 = w.parse().unwrap();
                assert!(w > 0.0 && w < R, "the wall named is not under the radius: {e}");
                assert!(offset_backend::shell(&body, &[top], w).is_ok(), "the wall named does not build: {e}");
            }
            None => {
                assert!(e.contains("no thinner wall builds either"), "{e}");
                assert!(!e.contains("shell_brep") && !e.contains("status") && !e.contains("1001"), "{e}");
            }
        }
    }

    /// A fold refusal is refused at once only where the kernel bounds it under the wall: a
    /// fold with no bound, or any other refusal, goes on to the thinner walls.
    #[test]
    fn only_a_bounded_fold_skips_the_thinner_walls() {
        use crate::offset_backend::fold_bound;
        use solidcraft_smlib::Error as SmError;
        assert_eq!(fold_bound(&SmError::WallFolds { largest: Some(0.67), at: Some([1.0, 2.0, 3.0]) }, 3.0), Some(0.67));
        assert_eq!(fold_bound(&SmError::WallFolds { largest: Some(0.0), at: None }, 3.0), Some(0.0));
        assert_eq!(fold_bound(&SmError::WallFolds { largest: None, at: None }, 3.0), None);
        assert_eq!(fold_bound(&SmError::WallFolds { largest: Some(3.5), at: None }, 3.0), None);
        assert_eq!(fold_bound(&SmError::WallFolds { largest: Some(f64::NAN), at: None }, 3.0), None);
        assert_eq!(fold_bound(&SmError::NotSolid, 3.0), None);
    }

    #[test]
    fn draft_tilts_a_side_and_keeps_its_name() {
        let b = cube();
        let side = Vec3::new(40.0, 15.0, 10.0);
        let deg = std::f64::consts::PI / 180.0;
        let r = offset_backend::draft(&b, &[side], &Plane::XY, Vec3::Z, 5.0 * deg).unwrap();
        // The side leans in 20 tan 5 deg at the top: a wedge of 20 x 20 tan 5 deg / 2 x 30 comes off.
        let wedge = 0.5 * 20.0 * 20.0 * (5.0 * deg).det_tan() * 30.0;
        assert!((volume(&r) - (24000.0 - wedge)).abs() < 1e-3, "{}", volume(&r));
        let h = verified(&r, &b, Reach { made: 0.0, moved: 2.0 });
        assert_eq!(h.faces.len(), 6);
        let tilted = with(h, &[face(face_at(&b, side))]);
        assert_eq!(tilted.len(), 1, "{h:?}");
        assert_eq!(h.faces[tilted[0]].change, Change::Modified);
        // A round wall along the pull leans in the same way: the rod drafts to a frustum, radius
        // 5 at the neutral plane and 5 - 10 tan 5 deg at the top. The top isn't parallel to the pull.
        let rod = cylinder(Vec3::ZERO, Vec3::Z, 5.0, 10.0).unwrap();
        let frustum = offset_backend::draft(&rod, &[Vec3::new(5.0, 0.0, 5.0)], &Plane::XY, Vec3::Z, 5.0 * deg).unwrap();
        let top = 5.0 - 10.0 * (5.0 * deg).det_tan();
        let exact = std::f64::consts::PI * 10.0 * (25.0 + 5.0 * top + top * top) / 3.0;
        assert!((volume(&frustum) - exact).abs() < 1e-3, "{} vs {exact}", volume(&frustum));
        let e = offset_backend::draft(&b, &[Vec3::new(20.0, 15.0, 20.0)], &Plane::XY, Vec3::Z, 5.0 * deg).unwrap_err();
        assert!(e.to_string().contains("not supported yet"), "{e}");
    }

    /// A 1 mm plate, 31.785 long and 3.05 wide, whose far end is an R4.65 arc tangent to its
    /// long side at (31.785, 3.05): its top face ends in a tip that thins as d² / 2R. SMLib was
    /// given a point inside the face and picked the face again; here that point fell 3 µm from
    /// the tip, 4e-7 mm from the long side, and Draft and Offset Face were refused as "equally
    /// near two faces". The face is now handed over by its index.
    #[test]
    fn a_top_face_ending_in_a_tangent_tip_drafts_and_offsets() {
        let (l, w, r) = (31.785_f64, 3.05_f64, 4.65_f64);
        // The arc's centre is (l, c), c = w - r; it meets y = 0 at x = l - h.
        let c = w - r;
        let h = (r * r - c * c).sqrt();
        let (from, to) = (cad_geom::det::atan2(-c, -h), std::f64::consts::FRAC_PI_2);
        let outer = Loop2 {
            segs: vec![
                Seg2::Line { a: Vec2::ZERO, b: Vec2::new(l - h, 0.0) },
                Seg2::Arc { center: Vec2::new(l, c), radius: r, start: from, sweep: to - from },
                Seg2::Line { a: Vec2::new(l, w), b: Vec2::new(0.0, w) },
                Seg2::Line { a: Vec2::new(0.0, w), b: Vec2::ZERO },
            ],
        };
        let plate = extrude(&Plane::XY, &[Region2 { outer, holes: vec![] }], 0.0, 1.0).unwrap().pop().unwrap();
        // The outline is 0 <= x <= l - sqrt(r² - (y - c)²) over 0 <= y <= w: its area, and the
        // moment of that area about the long side y = w, from the antiderivatives of
        // sqrt(r² - t²) and t sqrt(r² - t²), t = y - c.
        let s = |t: f64| 0.5 * (t * (r * r - t * t).sqrt() + r * r * cad_geom::det::asin(t / r));
        let ts = |t: f64| -cad_geom::det::powf(r * r - t * t, 1.5) / 3.0;
        let area = l * w - (s(w - c) - s(-c));
        let moment = l * w * w / 2.0 - ((w - c) * (s(w - c) - s(-c)) - (ts(w - c) - ts(-c)));
        assert!((volume(&plate) - area).abs() < 1e-6, "{} vs {area}", volume(&plate));
        let top = Vec3::new(0.4 * l, w / 2.0, 1.0);

        // Drafted 10° about its line on the plane y = w, pull +y: a positive angle leans a face
        // in going along the pull, so the top, which lies against the pull from that line, rises
        // (w - y) tan 10° above z = 1.
        let deg = std::f64::consts::PI / 180.0;
        let neutral = Plane { origin: Vec3::new(0.0, w, 0.0), x: Vec3::X, y: Vec3::Z };
        let drafted = offset_backend::draft(&plate, &[top], &neutral, Vec3::Y, 10.0 * deg).unwrap_or_else(|e| panic!("{e}"));
        let exact = area + cad_geom::det::tan(10.0 * deg) * moment;
        assert!((volume(&drafted) - exact).abs() < 1e-6, "{} vs {exact}", volume(&drafted));

        // Moved up 0.2: the plate is 1.2 thick.
        let (moved, faces) = offset_backend::offset_faces(&plate, &[top], 0.2).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(faces, [face_at(&plate, top)]);
        assert!((volume(&moved) - 1.2 * area).abs() < 1e-6, "{} vs {}", volume(&moved), 1.2 * area);
    }

    /// #22807: drafting an Ø20 x 100 mm cylinder by 6° about XY closes the cone to an apex at
    /// z = 10 / tan(6°) ≈ 95.14 mm < 100 mm. The refusal names that geometric reason and is
    /// `KernelError::Invalid`, not "not supported yet".
    #[test]
    fn draft_cylinder_closing_below_top_is_refused_with_reason() {
        let rod = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 100.0).unwrap();
        let e = offset_backend::draft(&rod, &[Vec3::new(10.0, 0.0, 50.0)], &Plane::XY, Vec3::Z, 6.0_f64.to_radians()).unwrap_err();
        assert!(matches!(e, crate::KernelError::Invalid(_)), "{e:?}");
        let text = e.to_string();
        assert!(text.contains("a drafted cone would close within the face"), "{text}");
        assert!(!text.contains("not supported yet"), "{text}");
    }

    /// #29848: a 60 m × 40 m × 25 m tray whose four vertical edges are rounded to 3000.01 mm
    /// and shelled inward by 3000 mm keeps 0.01 mm inner corner rounds that pass SMLib's
    /// full decoded check (`EachStep`) and yield the exact volume after the floor hole cut.
    #[test]
    fn large_tray_with_small_inner_corner_round_shells_and_passes_check() {
        let b = box_solid(Vec3::ZERO, Vec3::new(60000.0, 40000.0, 25000.0)).unwrap();
        let edges =
            [Vec3::new(0.0, 0.0, 12500.0), Vec3::new(60000.0, 0.0, 12500.0), Vec3::new(0.0, 40000.0, 12500.0), Vec3::new(60000.0, 40000.0, 12500.0)];
        let rounded = crate::fillet(&b, &edges, 3000.01).unwrap();
        let (shelled, _) =
            crate::validation::validating(crate::Validation::EachStep, || crate::shell(&rounded, &[Vec3::new(52500.0, 20000.0, 25000.0)], 3000.0));
        let shelled = shelled.unwrap();
        let hole = cylinder(Vec3::new(30000.0, 20000.0, 0.0), Vec3::Z, 5000.0, 25000.0).unwrap();
        let (final_body, _) = crate::validation::validating(crate::Validation::EachStep, || crate::boolean(&shelled, &hole, crate::BoolOp::Cut));
        let final_body = final_body.unwrap().unwrap();
        let expected = 93_539_969_999_994.0 / 5.0 + 1_500_015_000_003.0 / 10.0 * std::f64::consts::PI;
        let measured = volume(&final_body);
        assert!((measured - expected).abs() / expected < 1e-10, "measured={measured} expected={expected}");
    }

    /// Faces given by number to a body SMLib numbers apart: each wanted face must be met by
    /// exactly one SMLib face's inside point. Met once, it's that SMLib face; not met, or met by
    /// two (a point that fell on a neighbour), the draft is refused rather than guessed.
    #[test]
    fn numbered_faces_match_one_smlib_face_each_or_are_refused() {
        use crate::offset_backend::one_each;
        // SMLib faces 0..4 lie on body faces 2, 0, 3, (none), 1
        let on = [Some(2), Some(0), Some(3), None, Some(1)];
        assert_eq!(one_each("draft", &on, &[0, 3, 1]).unwrap(), vec![1, 2, 4]);
        assert!(one_each("draft", &on, &[4]).is_err(), "no SMLib face lies on face 4");
        // a second SMLib face whose point fell on face 3 makes face 3 ambiguous
        let twice = [Some(2), Some(0), Some(3), Some(3), Some(1)];
        let e = one_each("draft", &twice, &[3]).unwrap_err().to_string();
        assert!(e.contains("more than one"), "{e}");
        assert_eq!(one_each("draft", &twice, &[0, 2]).unwrap(), vec![1, 0]);
    }
}
