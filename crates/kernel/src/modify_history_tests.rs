//! Modifiers' histories (fillets, chamfers, shell, draft, offset, split, delete, surfaces): every
//! face and edge origin checked against the geometry of the operands (in tests only: the history
//! itself is recorded, never sampled), and the exact origins asserted where the outcome is known.

/// Samples on the annulus with radii 1.75 and 3.5 mm.
mod annular_samples {
    use solidcraft_math::det::DetMath;

    /// Points 0.05 mm from either rim of the annulus.
    pub fn rim_points(z: f64) -> Vec<[f64; 3]> {
        let mut points = Vec::new();
        for angle in [0.3_f64, 1.0, 2.0] {
            let (sin, cos) = angle.det_sin_cos();
            for radius in [3.45, 1.8] {
                points.push([radius * cos, radius * sin, z]);
            }
        }
        points
    }

    /// Volume of the annulus extruded by `height`.
    pub fn annular_volume(height: f64) -> f64 {
        std::f64::consts::PI * (3.5_f64.det_powi(2) - 1.75_f64.det_powi(2)) * height
    }
}

use solidcraft_geom::prelude::*;
use solidcraft_math::det::DetMath;
use solidcraft_values::{Loop2, Plane, Region2, Vec2, Vec3};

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

/// Test change: main asks solidcore's own classifier (`offset_backend::with_offsets`), which this
/// kernel does not have: scx's history names what each face came from. The same turned cylinder is
/// read from the history `transform` gives, at three turns, with main's expectations.
#[test]
fn offset_history_ignores_cylinder_tessellation_phase() {
    let input = cylinder(Vec3::ZERO, Vec3::Z, 1.0, 2.0).unwrap();
    let original = History::identity(&input);
    // Rotation about its axis preserves the radius-1 cylinder and both caps:
    // all three faces have exactly zero separation, hence zero offset origins.
    // The rotation shifts where the cylinder's seam and its mesh's facets start, so nothing
    // read from either may show here.
    for turn in [1.0 / 7.0, 0.5, 1.3].map(|t| t * std::f64::consts::PI) {
        let result = crate::transform(&input, Vec3::ZERO, Vec3::ZERO, Vec3::Z, turn).unwrap();
        let h = result.history().unwrap();
        assert_eq!(h.faces.len(), 3, "{turn}");
        for (actual, expected) in h.faces.iter().zip(&original.faces) {
            assert_eq!(actual.origins, expected.origins, "{turn}");
            assert_eq!(actual.change, Change::Kept, "{turn}");
        }
        let offsets = h.faces.iter().filter(|f| matches!(f.origins.as_slice(), [FaceOrigin::Offset { .. }])).count();
        assert_eq!(offsets, 0, "{turn}");
    }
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
    // The top becomes the rim; the outer walls and floor bound the same regions as before, so
    // they are kept (solidcore reported all six as modified).
    assert_eq!(changes(h), [5, 1, 0, 0, 5], "{h:?}");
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
    for distance in [1.0, 2.0, 3.0, 6.6] {
        let moved = crate::offset_faces(&spring, &[pick], distance).unwrap();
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
    }
}

/// The spring's inner cylindrical wall moves in towards the axis (#11377).
#[test]
fn offset_inner_wall_of_square_section_spring() {
    let spring = square_section_spring();
    let pick = Vec3::new(-9.0, 0.0, 4.0);
    assert!(spring.face_within(pick, 1e-3).unwrap().is_some(), "inner wall selection");
    for distance in [1.0, 3.0] {
        let moved = crate::offset_faces(&spring, &[pick], distance).unwrap();
        crate::validation::check_kept(&moved).unwrap();
        // The section 2 mm high from r = 9 - distance to 11, over one turn: V = 2 * pi * (11² - r²).
        let radius = 9.0 - distance;
        let want = 2.0 * std::f64::consts::PI * (11.0 * 11.0 - radius * radius);
        // The boundary area is under the 2000 mm² the outer wall's test allows (the body is inside
        // its largest), so the 8e-4 mm surface certificate permits 1.6 mm³ here too.
        assert!((volume(&moved) - want).abs() < 1.6, "volume {}, expected {want}", volume(&moved));
    }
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
    assert!(e.to_string().contains("the face moves in too far"), "{e}");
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
/// refused.
///
/// Test change (r45): main names the edge that closes first and how far the move gets (20 mm of the
/// 25). scx says that the face moves past the far side and leaves nothing, as it does for Offset
/// Face ([`a_face_moved_past_the_far_side_is_refused_unless_another_lump_is_left`]). 19.999 is taken.
#[test]
fn transform_face_past_the_far_side_says_that_nothing_would_be_left() {
    let b = cube();
    let top = Vec3::new(20.0, 15.0, 20.0);
    let e = crate::transform_face(&b, top, Vec3::Z * -25.0, top, Vec3::Z, 0.0).unwrap_err().to_string();
    assert!(e.contains("the face moves onto or past the far side, so nothing of the body would be left"), "{e}");
    let thin = crate::transform_face(&b, top, Vec3::Z * -19.999, top, Vec3::Z, 0.0).unwrap();
    assert!((thin.measured_volume().unwrap() - 40.0 * 30.0 * 0.001).abs() < 1e-6);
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

/// Two runs of one operation built the same body: the same topology counts, volume and exact
/// box (each run makes its own body, so [`Body::same`], which asks for the very same one, is
/// not the test; solidcore's records were compared as values).
fn alike(a: &Body, b: &Body) -> bool {
    let (va, vb) = (volume(a), volume(b));
    let (ba, bb) = (a.exact_bounds().unwrap(), b.exact_bounds().unwrap());
    (a.face_count(), a.edge_count(), a.vertex_count()) == (b.face_count(), b.edge_count(), b.vertex_count())
        && (va - vb).abs() <= 1e-12 * vb.abs()
        && ba.min.dist(bb.min) <= 1e-9
        && ba.max.dist(bb.max) <= 1e-9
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
        let (both, _) = scx_brep::compound(&[a.scx().unwrap(), b.scx().unwrap()], &scx_brep::Document::default()).unwrap();
        Body::of_brep(both)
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
/// above, the post has an edge along the move rounded by 1, away from the flush piece. A block with
/// an edge rounded by 2, its side moved past a bar that sticks out. The round grows with the move in
/// both, and is told of.
///
/// Test change: main tells of no round in the first, which its kernel's own move refuses and the
/// swept space makes; here the axes come from the faces that grew.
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
        ("a flush piece in a hollow", refused, [-3.0, -1.0, 0.0], 18.0, 64_000.0 - 27_000.0 + 24.0 * (8.0 * 13.5 - off), 1),
        ("a bar that sticks out", settled, [-30.0, 9.0, 11.0], 35.0, 65.0 * (625.0 - 4.0 * off) + 250.0, 1),
    ] {
        let at = Vec3::from(at);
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
    let slope = 0.2_f64.det_tan();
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
///
/// Test change (r45): main refuses the two moves past the bore. scx builds them, and what they leave
/// is plain: the floor ends wholly under the bore (z 1.5 to 3.5), so the pocket goes down to it and
/// the bore opens into the pocket on both sides, `π` in section over the length outside the pocket.
/// Turned 2 degrees about its middle line at z 0.8, the floor takes `14 x 10 x 19.2`, and 46 of the
/// bore's 60 are left. Drafted 6 degrees about z 20, the pocket is `w(z) = 14 - 2 (20 - z) tan 6`
/// wide: to z 0.5 it takes `10 x 19.5 x (14 - 19.5 tan 6)`, and `60 - w(2.5)` of the bore is left.
#[test]
fn a_floor_turned_or_drafted_past_a_bore_or_a_hollow_opens_it() {
    let walls = [Vec3::new(17.0, 25.0, 12.0), Vec3::new(31.0, 25.0, 12.0)];
    let bore = cylinder(Vec3::new(-1.0, 25.0, 2.5), Vec3::X, 1.0, 62.0).unwrap();
    let bored = boolean(&pocketed(), &bore, BoolOp::Cut).unwrap().unwrap();
    let draft = |b: &Body| crate::draft(b, &walls, &Plane { origin: Vec3::Z * 20.0, ..Plane::XY }, Vec3::Z, 6_f64.to_radians()).unwrap();
    let ball = crate::sphere(Vec3::new(24.0, 25.0, 2.5), 1.5).unwrap();
    let hollow = boolean(&pocketed(), &ball, BoolOp::Cut).unwrap().unwrap();
    let floor = Vec3::new(24.0, 25.0, 5.0);
    let moved = |b: &Body, by: f64, turn: f64| crate::transform_face(b, floor, Vec3::Z * by, floor, Vec3::Y, turn.to_radians());
    let lean = 6_f64.to_radians().det_tan();
    let drafted = 60000.0 - 10.0 * 19.5 * (14.0 - 19.5 * lean) - std::f64::consts::PI * (60.0 - (14.0 - 35.0 * lean));
    for (b, by, turn, want) in [(&bored, -4.2, 2.0, 60000.0 - 14.0 * 10.0 * 19.2 - std::f64::consts::PI * 46.0), (&draft(&bored), -4.5, 0.0, drafted)]
    {
        let opened = moved(b, by, turn).unwrap();
        assert!(opened.validity().is_empty(), "{by} {turn}: {:?}", opened.validity());
        assert!((volume(&opened) - want).abs() < 1e-6, "{by} {turn}: {} not {want}", volume(&opened));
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
    for beside in [Vec3::new(10.0, 0.0, -10.0), Vec3::new(-10.0, 0.0, -10.0), Vec3::new(0.0, 10.0, -10.0)] {
        let b = boolean(&cube(Vec3::ZERO), &cube(beside), BoolOp::Union).unwrap().unwrap();
        assert_eq!((b.material_region_count(), b.shell_count()), (2, 2));
        let end = beside + Vec3::new(if beside.x < 0.0 { 0.0 } else { 10.0 }, 5.0, 5.0);
        for (at, out) in [(top, Vec3::Z), (end, Vec3::X * if beside.x < 0.0 { -1.0 } else { 1.0 })] {
            for d in [0.2, 1.0, 1.5, 3.0, -0.2, -1.0, -3.0] {
                let offset = crate::offset_faces(&b, &[at], d);
                let moved = crate::transform_face(&b, at, out * d, at, Vec3::Z, 0.0);
                for r in [offset, moved] {
                    // the kernel refuses some of the moves that leave the lower cube the larger one
                    let larger = if at == top { d > 0.0 } else { d < 0.0 };
                    let r = match r {
                        Err(_) if !larger => continue,
                        r => r.unwrap(),
                    };
                    let got = volume(&r);
                    assert!((got - 2000.0 - 100.0 * d).abs() < 1e-6, "{beside:?} {at:?} {d}: {got}");
                    assert_eq!((r.material_region_count(), r.shell_count()), (2, 2), "{beside:?} {at:?} {d}");
                    r.history().unwrap().check(&r, &[&b]).unwrap();
                }
            }
        }
    }
}

/// #39274: a lid of three pieces, a 40 x 30 x 2 slab with a 12 x 1.3 plate and a 12 x 3 post over it.
/// The plate's top moved 10 higher leaves the slab and the post, and adds 156 to the plate.
///
/// Test change: main also asks its own step that puts back a piece solidcore lost, which is not here.
#[test]
fn a_move_that_gives_back_one_piece_of_three_is_not_the_body() {
    let slab = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 2.0)).unwrap();
    let plate = box_solid(Vec3::new(10.0, 10.0, 2.5), Vec3::new(22.0, 11.3, 18.5)).unwrap();
    let post = box_solid(Vec3::new(10.0, 20.0, 2.5), Vec3::new(22.0, 23.0, 32.5)).unwrap();
    let b = crate::union_all(&[&slab, &plate, &post]).unwrap();
    assert_eq!(b.material_region_count(), 3);
    let was = 2400.0 + 12.0 * 1.3 * 16.0 + 1080.0;
    let whole = crate::offset_faces(&b, &[Vec3::new(16.0, 10.6, 18.5)], 10.0).unwrap();
    assert!((volume(&whole) - was - 156.0).abs() < 1e-6, "{} not {}", volume(&whole), was + 156.0);
    assert_eq!(whole.material_region_count(), 3);
    whole.history().unwrap().check(&whole, &[&b]).unwrap();
}

/// #39274: a lost piece is not lost sight of for being small. The top of a 100 x 100 x 2 slab goes 10
/// up beside a 0.1 cube, 0.001 of 120 000.001, less than two volumes that count as the same may differ
/// by (0.01). The cube is still there.
#[test]
fn a_tiny_piece_lost_by_a_large_move_is_missed() {
    let slab = box_solid(Vec3::ZERO, Vec3::new(100.0, 100.0, 2.0)).unwrap();
    let speck = box_solid(Vec3::new(200.0, 0.0, 0.0), Vec3::new(200.1, 0.1, 0.1)).unwrap();
    let b = crate::union_all(&[&slab, &speck]).unwrap();
    assert_eq!(b.material_region_count(), 2);
    let at = Vec3::new(50.0, 50.0, 2.0);
    let whole = crate::offset_faces(&b, &[at], 10.0).unwrap();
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

/// The volume of `b` with the faces at `at` moved by -0.25.
fn moved_chamfers(b: &Body, at: &[Vec3]) -> f64 {
    crate::offset_faces(b, at, -0.25).unwrap().measured_volume().unwrap()
}

/// #38630: the chamfers of many pads moved in one step, 4, 16, and 36 faces: each only slides its
/// corners along the upright edges of its own pad and passes no face.
///
/// Test change: main also counts the lines its own search draws (none here), which scx has not.
#[test]
fn many_chamfers_moved_at_once_pass_no_face() {
    let one = chamfered_cell(2.0 + 0.25 * std::f64::consts::SQRT_2);
    assert!((one - 10_024.245).abs() < 1e-3, "{one}");
    for n in [1, 2, 3] {
        let (b, chamfers) = chamfered_pads(n, false);
        let cells = f64::from(n * n);
        let was = b.measured_volume().unwrap();
        assert!((was - cells * chamfered_cell(2.0)).abs() < 1e-6 * cells, "{n}: {was}");
        let got = moved_chamfers(&b, &chamfers);
        assert!((got - cells * one).abs() < 1e-6 * cells, "{n}: {got} not {}", cells * one);
    }
}

/// #38630: with a ball-shaped hollow in the box round one chamfer of each pad, but behind the
/// chamfer (2 + 2 is past 2.354), the move passes nothing and the hollow stays.
///
/// Test change: main also bounds the lines its own search draws, which scx has not.
#[test]
fn chamfers_moved_near_a_hollow_keep_it() {
    let ball = 4.0 / 3.0 * std::f64::consts::PI * 0.027;
    let one = chamfered_cell(2.0 + 0.25 * std::f64::consts::SQRT_2) - ball;
    for n in [1, 2] {
        let (b, chamfers) = chamfered_pads(n, true);
        let got = moved_chamfers(&b, &chamfers);
        let want = f64::from(n * n) * one;
        assert!((got - want).abs() < 1e-6 * want, "{n}: {got} not {want}");
    }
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
    for p in annular_samples::rim_points(200.0).into_iter().map(Vec3::from) {
        let holders: Vec<usize> = (0..b.face_count()).filter(|&f| b.point_lies_on_face(f, p, b.tolerance()).unwrap().is_some()).collect();
        assert_eq!(holders, [end], "only the annular face holds {p:?}");
        assert_eq!(b.face_at_point(p).unwrap(), Some(end), "{p:?}");
        let moved = crate::offset_faces(&b, &[p], 4.0).unwrap();
        assert!(alike(&moved, &expected), "{p:?}");
    }
    let tolerance = b.tolerance();
    let within = centre + Vec3::Z * (tolerance * 0.5);
    assert_eq!(b.face_at_point(within).unwrap(), Some(end));
    assert!(alike(&crate::offset_faces(&b, &[within], 4.0).unwrap(), &expected));
    // Just off the end (beyond modelling tolerance, within the pick's reach) still picks it.
    let off = centre + Vec3::Z * (tolerance * 4.0);
    assert_eq!(b.face_at_point(off).unwrap(), None);
    assert!(alike(&crate::offset_faces(&b, &[off], 4.0).unwrap(), &expected));
    // Far from every face: refused.
    for p in [Vec3::new(0.0, 0.0, 200.0), Vec3::new(0.5, 0.0, 200.0), centre + Vec3::Z * 5.0, Vec3::new(9.0, 0.0, 200.0)] {
        let e = crate::offset_faces(&b, &[p], 4.0).unwrap_err();
        assert!(e.to_string().contains("no face at"), "{p:?}: {e}");
    }
}

/// #21721's ring: circles of 100 and 50 mm, extruded `h`.
fn thin_ring(h: f64) -> Body {
    let region = Region2 { outer: Loop2::circle(Vec2::ZERO, 50.0), holes: vec![Loop2::circle(Vec2::ZERO, 25.0)] };
    extrude(&Plane::XY, &[region], 0.0, h).unwrap().pop().unwrap()
}

#[test]
fn offsetting_the_outer_wall_of_a_thin_ring_moves_the_wall_and_not_the_bottom() {
    let (pi, d) = (std::f64::consts::PI, 0.45);
    for h in [0.1, 0.2, 1.0] {
        let ring = thin_ring(h);
        let (outer, bore) = (Vec3::new(50.0, 0.0, h / 2.0), Vec3::new(-25.0, 0.0, h / 2.0));
        let r = crate::offset_faces(&ring, &[outer], d).unwrap();
        let want = pi * ((50.0 + d).det_powi(2) - 25.0f64.det_powi(2)) * h;
        assert!((volume(&r) - want).abs() < want * 1e-6, "h {h}: {} vs {want}", volume(&r));
        assert!(r.face_at_point(Vec3::new(50.0 + d, 0.0, h / 2.0)).unwrap().is_some(), "h {h}: the outer wall did not move");
        let r = crate::offset_faces(&ring, &[outer, bore], d).unwrap();
        let want = pi * ((50.0 + d).det_powi(2) - (25.0 - d).det_powi(2)) * h;
        assert!((volume(&r) - want).abs() < want * 1e-6, "h {h}, both walls: {} vs {want}", volume(&r));
    }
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
    // The space outside, the material and the cavity: which of them are solid.
    let solid = |b: &Body| b.scx().unwrap().regions().map(|r| (r.is_outside(), r.is_solid())).collect::<Vec<_>>();
    let mut regions = solid(&hollow);
    regions.sort_unstable();
    assert_eq!(regions, [(false, false), (false, true), (true, false)]);
    for (b, volume) in [(round(0.0, 30.0), 27_000.0), (hollow, 26_000.0)] {
        let filled = crate::fill_closed_shells(&crate::as_surface(&b).unwrap()).unwrap();
        assert!(!filled.is_surface());
        assert!(filled.same_exact(&b));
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
    use crate::nets::NetInput;
    let patch = |point: &dyn Fn(f64, f64) -> [f64; 3]| {
        let thirds = [0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0];
        let points = thirds.iter().map(|s| thirds.iter().map(|v| point(*s, *v)).collect()).collect();
        crate::nets::sheet_from_net(&NetInput { degree: [3, 3], knots: None, points, weights: None }).unwrap().0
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
mod scx_offset_ops {
    use super::*;
    use crate::offset_backend;
    use solidcraft_math::det::DetMath;

    /// tangency-labs/solidcore#380: a closed shell whose wall leaves no room inside the body is
    /// refused before the kernel's offset sees it, by the body's own inradius (the L's legs are 15
    /// wide, the largest ball fits at the inner corner: 15 * sqrt(2) / (1 + sqrt(2)) = 8.79),
    /// never by its box (whose half extent, 10, the old guard used).
    #[test]
    fn a_wall_with_no_room_inside_is_refused() {
        let b = ell();
        // scx tells an L (not convex) that its moved faces wind round nothing (`NoSolid`): the
        // same want of room, in its words.
        let no_room = |e: &str| e.contains("no room") || e.contains("do not close into a solid");
        for t in [8.8, 9.5, 12.0] {
            let e = offset_backend::shell(&b, &[], t).unwrap_err().to_string();
            assert!(no_room(&e), "{t}: {e}");
        }
        let e = offset_backend::shell(&b, &[Vec3::new(5.0, 5.0, 20.0)], 8.8).unwrap_err().to_string();
        assert!(no_room(&e), "{e}");
    }

    /// The L above shelled with walls from past half a leg's width, 7.5, to under the largest ball,
    /// 8.79: the legs are 15 wide, so walls of `t` from both sides leave 15 - 2t < 0 of each leg.
    /// Test change: scx certifies it now (PF6299 r3), where it gave `NoSolid`: `WallTooThin` with a checked room, half the leg less two
    /// zones, closed or open at the top (asserted first). The shell is refused by that name and
    /// in those words, never a body with a gone-cavity note; the wall it offers, 0.95 of the room,
    /// builds with its cavity, less than the L's (40 x 15 + 15 x 15) x 20 = 16500 mm³.
    #[test]
    fn a_shell_of_an_l_past_half_its_legs_width_names_the_room() {
        let b = ell();
        let top = Vec3::new(5.0, 5.0, 20.0);
        let open_id = b.face_id(b.face_within(top, 1e-6).unwrap().unwrap()).unwrap();
        let brep = b.scx().unwrap();
        let want = 7.5 - 2.0 * brep.resolution().zone().mm();
        for (open, ids) in [(Vec::new(), Vec::new()), (vec![top], vec![open_id])] {
            for t in [7.75, 8.0, 8.5] {
                let said = crate::scx::with_cx(|cx| scx_offset::shell(brep, &ids, scx_num::units::Length::from_mm(-t), scx_offset::Join::Extend, cx));
                let Err(scx_offset::OffsetError::WallTooThin { room, asked, limit: scx_offset::WallLimit::Room, .. }) = said else {
                    panic!("{t}, {} open: {:?}", ids.len(), said.err())
                };
                assert!((asked.mm() - t).abs() < 1e-12 && (room.mm() - want).abs() < 1e-9, "{t}, {} open: {room:?} against {want}", ids.len());
                let _ = (crate::take_feature_notices(), crate::take_feature_notes());
                let e = offset_backend::shell(&b, &open, t).unwrap_err();
                assert!(crate::take_feature_notes().is_empty(), "{t}");
                assert_eq!(crate::failure::code_for(&e).map(|c| c.operation), Some("scx_offset::shell::WallTooThin".to_owned()), "{t}: {e}");
                let crate::KernelError::Invalid(words) = &e else { panic!("{t}: {e:?}") };
                let start =
                    format!("shell: the kernel refused a wall of {} mm: it leaves no room inside the body; a wall of ", crate::blend::trimmed_mm(t));
                assert!(words.starts_with(&start), "{words}");
                let w = named_wall(words).unwrap_or_else(|| panic!("{words}"));
                assert!((w - 0.95 * want).abs() < 1e-5, "{w} against 0.95 of {want}");
                let s = offset_backend::shell(&b, &open, w).unwrap_or_else(|e| panic!("{w}: {e}"));
                assert!(volume(&s) < 16500.0 - 1.0, "the {w} mm wall offered keeps its cavity: {}", volume(&s));
            }
        }
    }

    /// t2 zzLG (a): scx's `NoSolid` is a cause of its own, told in its own words ("do not close
    /// into a solid"), never as a want of room, whether or not a thinner wall is offered. Read
    /// from the refusal itself: scx now certifies the L it used to give it for (above).
    #[test]
    fn a_shells_no_solid_keeps_its_own_words() {
        let words = |builds: bool| offset_backend::hinted_shell_refusal(scx_offset::OffsetError::NoSolid, 8.0, |_| builds).to_string();
        let (offered, bare) = (words(true), words(false));
        assert!(
            offered.contains("the kernel refused a wall of 8 mm: the walls offset from this body do not close into a solid; a wall of "),
            "{offered}"
        );
        assert!(bare.ends_with("shell: the walls offset from this body do not close into a solid"), "{bare}");
        assert!(!offered.contains("no room") && !bare.contains("no room"), "{offered} / {bare}");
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
    /// saying so and with the wall, never as the kernel's bare status.
    #[test]
    fn a_shell_whose_walls_would_meet_is_refused_saying_so() {
        let hole = Loop2::circle(Vec2::new(5.0, 20.0), 2.0);
        let plate = extrude(&Plane::XY, &[Region2 { outer: square(0.0, 0.0, 40.0, 40.0), holes: vec![hole] }], 0.0, 10.0).unwrap().pop().unwrap();
        let e = offset_backend::shell(&plate, &[Vec3::new(35.0, 20.0, 10.0)], 1.5).unwrap_err().to_string();
        assert!(e.contains("the 1.5 mm walls would meet along a line"), "{e}");
    }

    /// A refused wall names a thinner wall only after building it (#20781): the walls tried run
    /// from just under the largest the kernel names, and the first that builds is the one the
    /// message gives; where none builds, the kernel's own refusal stands.
    #[test]
    fn a_refused_shell_names_only_a_wall_that_builds() {
        use crate::offset_backend::{thinner_shell_hint, thinner_walls};
        let walls = thinner_walls(2.0, Some(0.8));
        assert_eq!(walls.len(), 3);
        assert!(walls.iter().all(|w| *w < 0.8 && *w > 0.0), "{walls:?}");
        assert!(thinner_walls(2.0, None).iter().all(|w| *w <= 1.0));
        let first = || crate::KernelError::Invalid("fold".into());
        // The 0.95 wall fails, the 0.75 wall builds: that is the one named.
        let e = thinner_shell_hint(2.0, Some(0.8), "it folds", first(), |w| w < 0.8 * 0.8).to_string();
        assert!(e.contains("a wall of 0.6 mm builds"), "{e}");
        // Where none builds, the kernel's own refusal.
        assert_eq!(thinner_shell_hint(2.0, Some(0.8), "it folds", first(), |_| false), first());
    }

    /// The thinner wall a shell refusal names, if it names one.
    fn named_wall(e: &str) -> Option<f64> {
        let i = e.rfind("a wall of ")? + 10;
        let j = e[i..].find(" mm builds")?;
        e[i..i + j].parse().ok()
    }

    /// The refusal scx gives a closed shell of `b` with a wall of `t`.
    fn closed_shell_refusal(b: &Body, t: f64) -> scx_offset::OffsetError {
        let brep = b.scx().unwrap();
        crate::scx::with_cx(|cx| scx_offset::shell(brep, &[], scx_num::units::Length::from_mm(-t), scx_offset::Join::Extend, cx))
            .err()
            .unwrap_or_else(|| panic!("a closed shell of {t} builds"))
    }

    /// Where the kernel refused a wall and no thinner wall builds, the refusal is the kernel's
    /// own, in exactly its words.
    #[test]
    fn a_folding_shell_no_thinner_wall_fixes_says_so_in_its_words() {
        use crate::offset_backend::{shell_cause, thinner_shell_hint};
        // scx names no fold, so there is no "no thinner wall builds either" wording: the first
        // refusal stands.
        let failure = scx_offset::OffsetError::NoSolid;
        let (cause, largest) = shell_cause(&failure, 1.5875);
        let first = crate::KernelError::Invalid("shell: the wall is too thick: it leaves no room inside the body".into());
        assert_eq!(thinner_shell_hint(1.5875, largest, cause, first.clone(), |_| false), first);
    }

    /// A fold is the pin's WallFolds: scx's fold limit, the least inward radius of curvature
    /// where the face's offset begins to fold, is named as the largest wall that works on that
    /// side, and no thinner wall is tried for it. A wall with no room keeps its tried hint.
    ///
    /// Test change (scx PF5742): this test (PF5384) expected no largest wall for a fold and the
    /// hint to try thinner walls under its limit. The pin gives the fold's room as its largest
    /// wall (`WallFolds { largest }`) with no thinner-wall hint, so with a fold room of 0.8 mm the
    /// refusal is `WallFolds { largest: Some(0.8) }` in the pin's words, whichever walls would
    /// build, and the trial closure is never called. The Room cases are unchanged.
    #[test]
    fn a_fold_names_its_room_as_the_largest_wall_and_tries_no_thinner_wall() {
        use crate::offset_backend::hinted_shell_refusal;
        use scx_num::units::Length;
        use scx_offset::{OffsetError, WallLimit};
        let wall = |limit| OffsetError::WallTooThin { face: None, room: Length::from_mm(0.8), asked: Length::from_mm(2.0), limit };
        let fold = "shell: the wall is thicker than the face curves, so the face's offset would fold there; the largest wall that works on that side is 0.8 mm";
        for builds in [false, true] {
            let mut tried = Vec::new();
            let e = hinted_shell_refusal(wall(WallLimit::Fold), 2.0, |w| {
                tried.push(w);
                builds
            });
            assert!(tried.is_empty(), "{tried:?}");
            assert!(matches!(e, crate::KernelError::WallFolds { largest: Some(l), at: None, .. } if (l - 0.8).abs() < 1e-12), "{e:?}");
            let words = e.to_string();
            assert!(words.ends_with(fold) && !words.contains("builds"), "{words}");
        }
        // A wall with no room keeps its own cause, and names the room it measured.
        let room = hinted_shell_refusal(wall(WallLimit::Room), 2.0, |_| false).to_string();
        assert!(room.contains("it leaves no room inside the body; the largest wall that fits is 0.8 mm") && !room.contains("fold"), "{room}");
        let room = hinted_shell_refusal(wall(WallLimit::Room), 2.0, |w| w < 0.7).to_string();
        assert!(room.contains("it leaves no room inside the body; a wall of 0.6 mm builds"), "{room}");
    }

    /// A shell the kernel refuses at every wall keeps the kernel's refusal (solidcore#3424): a
    /// kernel defect is never told to the user as a face that curves too tightly. A thinner
    /// wall that builds is still named.
    #[test]
    fn a_shell_refused_at_every_wall_for_another_reason_keeps_the_kernels_refusal() {
        use crate::offset_backend::{shell_cause, thinner_shell_hint};
        use scx_offset::OffsetError;
        for (failure, why) in [
            (OffsetError::NoSolid, "the walls offset from this body do not close into a solid"),
            (OffsetError::Collapses { short: 0.0 }, "the wall's inner side closes up before it reaches that depth"),
        ] {
            let (cause, largest) = shell_cause(&failure, 1.5875);
            let first = crate::KernelError::Failed(format!("shell: {failure}"));
            assert_eq!(thinner_shell_hint(1.5875, largest, cause, first.clone(), |_| false), first, "{failure:?}");
            let e = thinner_shell_hint(1.5875, largest, cause, first.clone(), |w| w <= 0.8).to_string();
            assert!(e.contains(&format!("{why}; a wall of 0.79375 mm builds")), "{e}");
        }
    }

    /// The kernel's typed causes as the shell's hint names them (#18284, #18239): an inner side
    /// that closes up, or walls that do not close into a solid, are never told as a face that
    /// curves too tightly, nor as one another.
    #[test]
    fn a_shell_hint_names_the_kernels_own_cause() {
        use crate::offset_backend::{shell_cause, thinner_shell_hint};
        use scx_offset::OffsetError;
        // scx's two refusals that leave no solid; it has no separate gap or tangent-step causes.
        let cases = [
            // No overshoot measured: half the wall is tried first.
            (OffsetError::NoSolid, "the walls offset from this body do not close into a solid", 1.2),
            // An overshoot of 1 leaves 1.4 as the largest wall: the first tried is 0.95 of it.
            (OffsetError::Collapses { short: 1.0 }, "the wall's inner side closes up before it reaches that depth", 1.33),
            // scx PF4420, the pin's causes: each names the wall the hint tries under (1.4), so the
            // first tried is 0.95 of it.
            (
                OffsetError::BossInsetsPart { face: scx_brep::FaceId::from_raw(0), below: scx_num::units::Length::from_mm(1.4) },
                "the wall parts the insets of two bosses whose sides cross, so there is no offset where the sides meet",
                1.33,
            ),
            (
                OffsetError::WallsMeetAcross { face: scx_brep::FaceId::from_raw(0), largest: scx_num::units::Length::from_mm(1.4) },
                "the wall reaches half the width between two opposite faces of a boss",
                1.33,
            ),
        ];
        for (failure, why, wall) in cases.clone() {
            let (cause, largest) = shell_cause(&failure, 2.4);
            let first = crate::KernelError::Failed(format!("shell: {failure}"));
            let e = thinner_shell_hint(2.4, largest, cause, first.clone(), |w| w <= 1.4).to_string();
            assert!(e.contains(&format!("shell: the kernel refused a wall of 2.4 mm: {why}")), "{e}");
            assert_eq!(named_wall(&e), Some(wall), "{e}");
            assert!(!e.contains("curves tighter") && !e.contains("curves too tightly"), "{e}");
            for (other, _, _) in &cases {
                if other != &failure {
                    assert!(!e.contains(shell_cause(other, 2.4).0), "{e}");
                }
            }
            // where no thinner wall builds, the kernel's own refusal
            assert_eq!(thinner_shell_hint(2.4, largest, cause, first.clone(), |_| false), first, "{failure:?}");
        }
    }

    /// A face scx cannot move by the distance is named with what closes and where, in plain words
    /// (PF7408): a radius of 1.5 is gone at 1.5, so a wall of 2.4 leaves 1.5 - 2.4 = -0.9 of it. An
    /// offset that gives no wall is told by the same two figures; a cone's size does not add up so,
    /// and is told without. A tube of 7 round a ring of 5 is 2 too wide.
    #[test]
    fn a_face_that_cannot_be_moved_in_says_what_closes_and_where() {
        use crate::offset_backend::refused;
        use scx_offset::{OffsetError, OffsetFacesError, OffsetSurfaceError as Why, Part};
        let at = |cause| OffsetError::Faces(OffsetFacesError::Face { face: scx_brep::FaceId::from_raw(0), cause });
        let closes = |part| at(Why::Collapses { part, radius: -0.9, at: -1.5 });
        let cases = [
            (Part::Radius, "its radius would shrink to nothing at 1.5 mm"),
            (Part::Tube, "the radius of its tube would shrink to nothing at 1.5 mm"),
            (Part::Apex, "the cone would close at its tip at 1.5 mm"),
            (Part::Round, "the radius of the round would shrink to nothing at 1.5 mm"),
            (Part::Everywhere, "it curves too tightly, so it would fold over itself at 1.5 mm"),
        ];
        for (part, why) in cases {
            let e = refused("shell", Some(2.4), closes(part)).to_string();
            assert!(e.contains(&format!("shell: a face could not be moved in by 2.4 mm: {why}; the distance must be less than that")), "{e}");
            let e = refused("offset faces", None, closes(part)).to_string();
            let by = if part == Part::Apex { "" } else { " by 2.4 mm" };
            assert!(e.contains(&format!("offset faces: a face could not be moved{by}: {why}")), "{e}");
        }
        let e = refused("shell", Some(3.0), at(Why::Spindle { major: 5.0, minor: 7.0 })).to_string();
        assert!(e.contains("could not be moved in by 3 mm: its tube would have a radius of 7 mm, more than the 5 mm of the ring"), "{e}");
        assert!(e.contains("at least 2 mm smaller"), "{e}");
    }

    /// #17272: where two opposite faces lie exactly twice the wall apart, the kernel names half
    /// their gap, which is the refused wall itself: only at that wall do the insets meet on one
    /// plane, so the hint asks for a wall slightly thinner or thicker, never saying that the refused
    /// one is the largest that fits. A thicker wall, whose insets cross, must be thinner than half.
    #[test]
    fn a_shell_where_the_walls_meet_asks_for_another_wall_than_the_refused_one() {
        use crate::offset_backend::hinted_shell_refusal;
        use scx_offset::OffsetError;
        let failure = || OffsetError::WallsMeetAcross { face: scx_brep::FaceId::from_raw(0), largest: scx_num::units::Length::from_mm(2.0) };
        let said = |wall: f64| hinted_shell_refusal(failure(), wall, |w| w <= 1.5).to_string();
        let e = said(2.0);
        assert!(e.contains("shell: the kernel refused a wall of 2 mm: the wall is exactly half the width between two opposite faces"), "{e}");
        assert!(e.contains("slightly thinner or slightly thicker than 2 mm") && e.contains("a wall of 1 mm builds"), "{e}");
        assert!(!e.contains("largest wall that fits") && !e.contains("must be thinner"), "{e}");
        let e = said(3.0);
        assert!(e.contains("a wall there must be thinner than 2 mm") && e.contains("a wall of 1.5 mm builds"), "{e}");
        // Where no thinner wall builds, the refusal asks for the same.
        let e = hinted_shell_refusal(failure(), 2.0, |_| false).to_string();
        assert!(e.contains("slightly thinner or slightly thicker than 2 mm") && !e.contains("must be thinner"), "{e}");
    }

    /// A wall refused for folding says where the fold is proved and the largest wall that works
    /// on that side; one that rounds to 0 mm says that no wall works on that side, because the
    /// face comes to a crease there, rather than naming a 0 mm wall.
    #[test]
    fn a_folding_wall_names_where_it_folds_and_a_crease_as_a_crease() {
        let folds = |largest, at| crate::KernelError::WallFolds { op: "thicken".into(), largest, at }.to_string();
        assert_eq!(
            folds(Some(0.25), Some([1.0, -2.5, 3.0])),
            "invalid input: thicken: the wall is thicker than the face curves at (1, -2.5, 3), so the face's offset would fold there; the largest wall that works on that side is 0.25 mm"
        );
        let crease = folds(Some(1e-9), Some([1.0, 2.0, 3.0]));
        assert!(crease.contains("comes to a sharp crease or point at (1, 2, 3)") && crease.contains("at any wall on that side"), "{crease}");
        assert!(!crease.contains("largest wall"), "{crease}");
        assert_eq!(folds(None, None), "invalid input: thicken: the wall is thicker than a face curves, so the face's offset would fold there");
    }

    /// #18284: a 100 × 100 × 50 block with two r 10 bosses on top, 18 apart, shelled closed by
    /// 2. The bosses' insets, of radius 8, are 16 across, so they miss each other where the
    /// bosses' sides cross: the reflex edge there has no offset, and the kernel refuses a body
    /// that is not a manifold solid. The hint says that (a wall the hint names, whose insets
    /// still cross, builds), never that a face curves too tightly.
    #[test]
    fn a_closed_shell_of_crossing_bosses_says_their_insets_part() {
        let block = box_solid(Vec3::new(-50.0, -50.0, 0.0), Vec3::new(50.0, 50.0, 50.0)).unwrap();
        let boss = |y: f64| cylinder(Vec3::new(20.0, y, 50.0), Vec3::Z, 10.0, 20.0).unwrap();
        let b = boolean(&block, &boss(-9.0), BoolOp::Union).unwrap().unwrap();
        let b = boolean(&b, &boss(9.0), BoolOp::Union).unwrap().unwrap();
        let refusal = closed_shell_refusal(&b, 2.0);
        // Test change (scx PF4420, gate 928): this read TopologyChanges, scx's general refusal.
        // scx now names the pin's own cause, BossInsetsPart, with the wall below which the insets
        // still cross. Insets of radius 10 - w on axes 18 apart cross while 2 (10 - w) > 18, so
        // every wall under 1 mm keeps them crossing: `below` is 1 mm.
        match &refusal {
            scx_offset::OffsetError::BossInsetsPart { below, .. } => {
                assert!((below.mm() - 1.0).abs() <= 1e-9, "the insets cross below 1 mm: {refusal:?}");
            }
            other => panic!("the pin's cause, the bosses' insets parting: {other:?}"),
        }
        // At 1 and 2 mm the hint names the cause and a wall that builds, one under 1 mm, whose
        // insets still cross (ours: scx PF4420). Main (#18284) asks more, at 1 and 2 and at 4 and
        // 5 mm too, where its kernel found no thinner wall: that a wall there must be thinner than
        // 1 mm (its wording: "so the walls do not meet where the sides do; a wall there must be
        // thinner than 1 mm"), never a largest wall that fits, a face that curves, or a result
        // that is not a solid. Main named 0.5 at 1 and 2, its first try at half the wall; the port
        // tries under the limit the kernel names, so the wall named is any under 1 mm that builds.
        for t in [1.0, 2.0, 4.0, 5.0] {
            let e = offset_backend::shell(&b, &[], t).unwrap_err().to_string();
            assert!(e.contains("thinner than 1"), "{t}: the limit is named: {e}");
            if t < 3.0 {
                let wall = crate::blend::trimmed_mm(t);
                let cause = format!("shell: the kernel refused a wall of {wall} mm: the wall parts the insets of two bosses whose sides cross");
                assert!(e.contains(&cause), "{t}: {e}");
                let w = named_wall(&e).unwrap_or_else(|| panic!("{t}: names a wall that builds: {e}"));
                assert!(w > 0.0 && w < 1.0, "{t}: the wall named keeps the insets crossing: {w}");
                assert!(offset_backend::shell(&b, &[], w).is_ok(), "{t}: the wall named builds: {w}");
            }
            assert!(!e.contains("largest wall that fits"), "{t}: {e}");
            assert!(!e.contains("curves") && !e.contains("not a manifold solid") && !e.contains("do not close into a solid"), "{t}: {e}");
        }
    }

    /// #18239's S0711 in small: a 30 long prism whose section is a 20 wide base rising in
    /// straight flanks to a 2 wide crest, an arc of radius 20, at height 10. Shelled closed by
    /// 3, the crest's offset (radius 17, top at 7.03) closes to nothing under the flanks'
    /// offsets, which meet at (100 - 3 sqrt 181) / 9 = 6.63: solidcore refused that change of
    /// shape, scx follows it. The cavity is that triangle over the floor's offset at 3, 24
    /// long, so the wall is exact: 30 A - 24 T, A the section (110 and the crest's segment),
    /// T the triangle.
    #[test]
    fn a_closed_shell_whose_crest_closes_keeps_the_flanks_meeting_inside() {
        use solidcraft_values::Seg2;
        let top = 399f64.sqrt();
        let start = top.det_atan2(1.0);
        let section = Loop2 {
            segs: vec![
                Seg2::Line { a: Vec2::new(-10.0, 0.0), b: Vec2::new(10.0, 0.0) },
                Seg2::Line { a: Vec2::new(10.0, 0.0), b: Vec2::new(1.0, 10.0) },
                Seg2::Arc { center: Vec2::new(0.0, 10.0 - top), radius: 20.0, start, sweep: std::f64::consts::PI - 2.0 * start },
                Seg2::Line { a: Vec2::new(-1.0, 10.0), b: Vec2::new(-10.0, 0.0) },
            ],
        };
        let b = extrude(&Plane::XY, &[Region2 { outer: section, holes: vec![] }], 0.0, 30.0).unwrap().pop().unwrap();
        let r = offset_backend::shell(&b, &[], 3.0).unwrap();
        let s181 = 181f64.sqrt();
        let apex = (100.0 - 3.0 * s181) / 9.0;
        let half_floor = (100.0 - 3.0 * s181 - 27.0) / 10.0;
        let triangle = (apex - 3.0) * half_floor;
        let chord = 2.0 * (1.0f64 / 20.0).det_asin();
        let section_area = 110.0 + 200.0 * (chord - chord.det_sin());
        let want = 30.0 * section_area - 24.0 * triangle;
        assert!((volume(&r) - want).abs() < want * 1e-6, "{} vs {want}", volume(&r));
        assert!(r.validity().is_empty(), "{:?}", r.validity());
    }

    /// #37063: a wall that parts faces at their corner is refused with the corner and what helps, as
    /// invalid input. A half and a quarter of the wall are tried however wide the gap is, and the
    /// first that builds is named.
    #[test]
    fn a_shell_that_parts_faces_at_a_corner_names_it_and_a_thinner_wall_that_builds() {
        use crate::offset_backend::parted_refusal;
        let corner = "the faces round the corner at (20, 30, 40) would no longer meet in one point";
        for (thickest, tried_walls, builds) in [(0.2, vec![0.2], "; a wall of 0.2 mm builds;"), (0.1, vec![0.2, 0.1], "; a wall of 0.1 mm builds;")] {
            let mut tried = Vec::new();
            let e = parted_refusal(0.4, corner, |w| {
                tried.push(w);
                w <= thickest
            });
            assert!(matches!(&e, crate::KernelError::Invalid(m) if m.contains(&format!("with a wall of 0.4 mm {corner}"))), "{e}");
            assert!(e.to_string().contains(builds) && e.to_string().contains("round or shape that corner after the Shell"), "{e}");
            assert_eq!(tried, tried_walls);
        }
        let e = parted_refusal(0.4, corner, |_| false).to_string();
        assert!(!e.contains("builds") && e.contains("round or shape that corner after the Shell"), "{e}");
    }

    /// #38609 review: a block of 23 x 35 x 32 mm with a ball of radius 6.612 mm on its corner. Half of
    /// a wall of 2.735 mm builds, whatever the whole one does; a refusal of that names a wall that builds.
    ///
    /// Test change: main expects the refusal, for a gap solidcore leaves open; a shell that builds is
    /// as good an answer.
    #[test]
    fn a_ball_on_a_corner_shells_or_names_a_thinner_wall_that_builds() {
        let block = crate::box_solid(Vec3::ZERO, Vec3::new(23.0, 35.0, 32.0)).unwrap();
        let ball = crate::sphere(Vec3::new(23.425, 34.634, 30.327), 6.612).unwrap();
        let part = crate::boolean(&block, &ball, crate::BoolOp::Union).unwrap().unwrap();
        let half = offset_backend::shell(&part, &[], 1.3675).unwrap();
        let mut made = vec![half];
        match offset_backend::shell(&part, &[], 2.735) {
            Ok(whole) => made.push(whole),
            Err(e) => assert!(e.to_string().contains("a wall of 1.3675 mm builds"), "{e}"),
        }
        for made in made {
            assert!(made.validity().is_empty(), "{:?}", made.validity());
            assert_eq!(made.shell_count(), 2, "an outside and a cavity");
        }
    }

    /// The crest above, shelled past its inradius (the flanks' offsets meet on the floor's at
    /// 100 / (9 + sqrt 181) = 4.45), refused in a fast run that the evaluation runs again certified: the
    /// refusal is dropped for the certified run's, so no thinner wall is tried for it (each is a
    /// whole shell); it is the kernel's own refusal, with the same failure code. Run certified,
    /// or fast with no certified run after it, the hint is tried and named as before.
    #[test]
    fn a_fast_shell_refusal_run_again_certified_tries_no_thinner_wall() {
        use crate::rigor::{Rigor, with_certified_retry, with_rigor};
        use solidcraft_values::Seg2;
        let top = 399f64.sqrt();
        let start = top.det_atan2(1.0);
        let section = Loop2 {
            segs: vec![
                Seg2::Line { a: Vec2::new(-10.0, 0.0), b: Vec2::new(10.0, 0.0) },
                Seg2::Line { a: Vec2::new(10.0, 0.0), b: Vec2::new(1.0, 10.0) },
                Seg2::Arc { center: Vec2::new(0.0, 10.0 - top), radius: 20.0, start, sweep: std::f64::consts::PI - 2.0 * start },
                Seg2::Line { a: Vec2::new(-1.0, 10.0), b: Vec2::new(-10.0, 0.0) },
            ],
        };
        let b = extrude(&Plane::XY, &[Region2 { outer: section, holes: vec![] }], 0.0, 30.0).unwrap().pop().unwrap();
        let hinted = offset_backend::shell(&b, &[], 5.0).unwrap_err();
        let hinted_code = crate::failure::code_for(&hinted);
        let bare = with_rigor(Rigor::Fast, || with_certified_retry(|| offset_backend::shell(&b, &[], 5.0))).unwrap_err();
        let e = bare.to_string();
        assert!(!e.contains("builds") && !e.contains("does not fit"), "{e}");
        assert!(hinted_code.is_some(), "{hinted}");
        assert_eq!(crate::failure::code_for(&bare), hinted_code, "{e}");
        for e in [
            with_rigor(Rigor::Certified, || with_certified_retry(|| offset_backend::shell(&b, &[], 5.0))).unwrap_err().to_string(),
            with_rigor(Rigor::Fast, || offset_backend::shell(&b, &[], 5.0)).unwrap_err().to_string(),
        ] {
            assert!(e.contains("shell: the kernel refused a wall of 5 mm"), "{e}");
            assert!(named_wall(&e).is_some(), "{e}");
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
        assert!(offset_backend::shell(&body, &[top], R).is_err(), "a wall of the post's own radius builds");
        let e = offset_backend::shell(&body, &[top], 2.0).unwrap_err().to_string();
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

    #[test]
    fn draft_tilts_a_side_and_keeps_its_name() {
        let b = cube();
        let side = Vec3::new(40.0, 15.0, 10.0);
        let deg = std::f64::consts::PI / 180.0;
        let r = offset_backend::draft(&b, &[side], &Plane::XY, Vec3::Z, 5.0 * deg, offset_backend::DraftFrom::Face).unwrap();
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
        let frustum =
            offset_backend::draft(&rod, &[Vec3::new(5.0, 0.0, 5.0)], &Plane::XY, Vec3::Z, 5.0 * deg, offset_backend::DraftFrom::Face).unwrap();
        let top = 5.0 - 10.0 * (5.0 * deg).det_tan();
        let exact = std::f64::consts::PI * 10.0 * (25.0 + 5.0 * top + top * top) / 3.0;
        assert!((volume(&frustum) - exact).abs() < 1e-3, "{} vs {exact}", volume(&frustum));
        // The top lies across the pull: no tilt about a line on the neutral plane keeps it a
        // draft, so it is refused as the input's (scx's `PlaneAcrossPull`), not as a gap.
        let e =
            offset_backend::draft(&b, &[Vec3::new(20.0, 15.0, 20.0)], &Plane::XY, Vec3::Z, 5.0 * deg, offset_backend::DraftFrom::Face).unwrap_err();
        assert!(matches!(e, crate::KernelError::Invalid(_)) && e.to_string().contains("does not hold the pull"), "{e:?}");
    }

    /// A 1 mm plate, 31.785 long and 3.05 wide, whose far end is an R4.65 arc tangent to its
    /// long side at (31.785, 3.05): its top face ends in a tip that thins as d² / 2R. SMLib was
    /// given a point inside the face and picked the face again; here that point fell 3 µm from
    /// the tip, 4e-7 mm from the long side, and Draft and Offset Face were refused as "equally
    /// near two faces". The face is now handed over by its index.
    #[test]
    fn a_top_face_ending_in_a_tangent_tip_drafts_and_offsets() {
        use solidcraft_values::Seg2;
        let (l, w, r) = (31.785_f64, 3.05_f64, 4.65_f64);
        // The arc's centre is (l, c), c = w - r; it meets y = 0 at x = l - h.
        let c = w - r;
        let h = (r * r - c * c).sqrt();
        let (from, to) = (solidcraft_math::det::atan2(-c, -h), std::f64::consts::FRAC_PI_2);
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
        let s = |t: f64| 0.5 * (t * (r * r - t * t).sqrt() + r * r * solidcraft_math::det::asin(t / r));
        let ts = |t: f64| -solidcraft_math::det::powf(r * r - t * t, 1.5) / 3.0;
        let area = l * w - (s(w - c) - s(-c));
        let moment = l * w * w / 2.0 - ((w - c) * (s(w - c) - s(-c)) - (ts(w - c) - ts(-c)));
        assert!((volume(&plate) - area).abs() < 1e-6, "{} vs {area}", volume(&plate));
        let top = Vec3::new(0.4 * l, w / 2.0, 1.0);

        // Drafted 10° about its line on the plane y = w, pull +y: a positive angle leans a face
        // in going along the pull, so the top, which lies against the pull from that line, rises
        // (w - y) tan 10° above z = 1.
        let deg = std::f64::consts::PI / 180.0;
        let neutral = Plane { origin: Vec3::new(0.0, w, 0.0), x: Vec3::X, y: Vec3::Z };
        let drafted =
            offset_backend::draft(&plate, &[top], &neutral, Vec3::Y, 10.0 * deg, offset_backend::DraftFrom::Face).unwrap_or_else(|e| panic!("{e}"));
        let exact = area + solidcraft_math::det::tan(10.0 * deg) * moment;
        assert!((volume(&drafted) - exact).abs() < 1e-6, "{} vs {exact}", volume(&drafted));

        // Moved up 0.2: the plate is 1.2 thick. The port's offset_backend::offset_faces takes the
        // faces by index; the pick at `top` goes through the app's door, `crate::offset_faces`,
        // and the face moved is the top (main read it back as `[face_at(&plate, top)]`): the
        // bottom stays at z = 0 and the top is at z = 1.2.
        let moved = crate::offset_faces(&plate, &[top], 0.2).unwrap_or_else(|e| panic!("{e}"));
        assert!((volume(&moved) - 1.2 * area).abs() < 1e-6, "{} vs {}", volume(&moved), 1.2 * area);
        let bounds = moved.exact_bounds().unwrap();
        assert!(bounds.min.z.abs() < 1e-6 && (bounds.max.z - 1.2).abs() < 1e-6, "{bounds:?}");
    }

    /// #22807: drafting an Ø20 x 100 mm cylinder by 6° about XY closes the cone to an apex at
    /// z = 10 / tan(6°) ≈ 95.14 mm < 100 mm. The refusal names that geometric reason and is
    /// `KernelError::Invalid`, not "not supported yet".
    #[test]
    fn draft_cylinder_closing_below_top_is_refused_with_reason() {
        let rod = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 100.0).unwrap();
        let e =
            offset_backend::draft(&rod, &[Vec3::new(10.0, 0.0, 50.0)], &Plane::XY, Vec3::Z, 6.0_f64.to_radians(), offset_backend::DraftFrom::Face)
                .unwrap_err();
        // Test change (port): the refusal carries its face (decision 86), so its kind is read under it.
        assert!(matches!(e.peeled(), crate::KernelError::Invalid(_)), "{e}");
        let text = e.to_string();
        assert!(text.contains("a drafted cone would close within the face"), "{text}");
        assert!(!text.contains("not supported yet"), "{text}");
    }

    /// #29848: a 60 m × 40 m × 25 m tray whose four vertical edges are rounded to 3000.01 mm
    /// and shelled inward by 3000 mm keeps 0.01 mm inner corner rounds that pass the kernel's
    /// full check (`EachStep`) and yield the exact volume after the floor hole cut.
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

    /// scx says what does not follow the moved faces where a gap does not close (PF7212): each cause
    /// is told by the faces' numbers from 1 (decision 98), and has the cause the Parting Draft's
    /// advice goes by. On a block of 20 x 30 x 40, whose edges each lie between two faces.
    #[test]
    fn a_gap_that_does_not_close_says_what_and_between_which_faces() {
        use crate::OffsetCause as Cause;
        use crate::offset_backend::{gap_place, gap_words};
        use scx_local::GapCause as G;
        let b = box_solid(Vec3::ZERO, Vec3::new(20.0, 30.0, 40.0)).unwrap();
        let brep = b.scx().unwrap();
        let edge = b.edge_id(0).unwrap();
        let mut beside = crate::surfaces::use_faces(&b, 0);
        beside.sort_unstable();
        let [f, g] = beside[..] else { panic!("two faces beside an edge: {beside:?}") };
        let between = format!("the edge between faces {} and {}", f + 1, g + 1);
        let face = b.face_id(f).unwrap();
        let far = brep.vertices().find(|v| v.point().x > 19.0 && v.point().y > 29.0 && v.point().z > 39.0).unwrap().id();
        let named = format!("face {}", f + 1);
        let cases = [
            (G::EdgeVanishes { edge }, format!("{between} would shrink to nothing"), beside.clone(), Cause::EdgeVanishes),
            (G::FaceCloses { face }, format!("{named} would close to nothing between the faces beside it"), vec![f], Cause::FaceCloses),
            (G::NoCurve { edge }, format!("the faces beside {between} would no longer meet along it"), beside.clone(), Cause::LoopGap),
            (
                G::NoPoint { vertex: far },
                "the faces round the corner at (20, 30, 40) would no longer meet in one point".to_string(),
                Vec::new(),
                Cause::LoopGap,
            ),
            (G::OffSurface { vertex: far, face }, format!("the corner at (20, 30, 40) would come off {named}"), vec![f], Cause::LoopGap),
        ];
        for (gap, words, faces, cause) in cases {
            let (said, placed) = gap_words(Some(&b), gap).unwrap();
            assert_eq!(said, words);
            // The corner the words name is the error's place too.
            assert_eq!(placed.at.point, said.contains("corner").then_some([20.0, 30.0, 40.0]), "{said}");
            let (mut at, why) = gap_place(&b, gap);
            at.sort_unstable();
            assert_eq!((at, why), (faces, Some(cause)), "{gap:?}");
        }
        // an offset whose faces part so is still one scx does not build, and says the same
        let parted = scx_offset::OffsetError::Unsupported(scx_offset::OffsetUnsupported::TopologyChanges {
            faces: vec![face],
            cause: Some(scx_offset::TopologyCause::LoopCrossesItself { face }),
        });
        let said = crate::offset_backend::refused("offset faces", None, parted).to_string();
        assert!(said.contains("not supported yet: offset faces: the outline of a face would cross itself"), "{said}");
        // Each other cause has words and a place of its own, and so has a refusal without one
        // (behaviour decision 264).
        use scx_offset::TopologyCause as T;
        let other = b.face_id(g).unwrap();
        for (cause, words, on_edge) in [
            (Some(T::MayPass { face, passed: other }), format!("{named} would pass face {}", g + 1), false),
            (Some(T::EdgesMeet { edges: [None, Some(edge)] }), format!("two edges would come to lie on each other at {between}"), true),
            (Some(T::ShellsMeet { on: [None, Some(scx_brep::Entity::Face(face))] }), format!("another wall of the body at {named}"), false),
            (Some(T::CornerUndecided { face }), format!("whether {named} rounds a corner or cuts through it"), false),
            (None, format!("{named} and the faces beside it no longer meet as they did"), false),
        ] {
            let e = scx_offset::OffsetError::Unsupported(scx_offset::OffsetUnsupported::TopologyChanges { faces: vec![face], cause });
            let e = crate::offset_backend::refused_on(Some(&b), "offset faces", None, e);
            let said = e.to_string();
            assert!(said.contains(&words), "{said}");
            let at = e.location().unwrap_or_else(|| panic!("no place: {said}"));
            let index = if on_edge { at.edge.and_then(|e| e.index) } else { at.face.and_then(|f| f.index) };
            assert_eq!(index, Some(if on_edge { 0 } else { f }), "{said}");
        }
    }

    /// A round that can't follow an offset is refused in plain words with the number of the face they mean
    /// (scx PF9234, behaviour decision 206): the round another one stops square at, or the round itself.
    #[test]
    fn an_offset_that_a_round_cannot_follow_names_its_face() {
        use scx_offset::BlendWhy as W;
        let b = box_solid(Vec3::ZERO, Vec3::new(20.0, 30.0, 40.0)).unwrap();
        let (face, at) = (b.face_id(1).unwrap(), b.face_id(4).unwrap());
        for (why, words) in [
            (W::StopsAt { at }, "a round stops square at face 5, a round of another radius"),
            (W::Chain, "face 2 meets other rounds in a way that can't be made again"),
            (W::WhichEdge, "face 2 meets other rounds in one point"),
            (W::Unread, "face 2 is a round that can't follow this change"),
        ] {
            let e = scx_offset::OffsetError::Unsupported(scx_offset::OffsetUnsupported::Blend { face, why });
            let said = crate::offset_backend::refused_on(Some(&b), "shell", Some(2.0), e).to_string();
            assert!(said.contains("not supported yet: shell: ") && said.contains(words), "{said}");
        }
    }

    /// An offset scx makes by moving the faces is refused in the move's own words, not only as "the
    /// faces could not be put on their offsets".
    #[test]
    fn an_offset_refused_as_a_move_says_what_the_move_says() {
        let b = box_solid(Vec3::ZERO, Vec3::new(20.0, 30.0, 40.0)).unwrap();
        let why = scx_local::MoveRefusal::Separates { faces: vec![b.face_id(0).unwrap()] };
        let refused = scx_offset::OffsetError::Local(scx_local::LocalError::Refused(scx_local::LocalRefusal::Move(why)));
        let said = crate::offset_backend::refused("offset faces", None, refused).to_string();
        assert!(said.contains("offset faces: ") && said.contains("the move would cut the body into separate pieces"), "{said}");
    }
}

/// A face moved onto or past the far side of its body leaves no solid: refused, by both ways in, as
/// Transform Face and as Offset Face, never handed back as a body of no faces. Where the body has
/// another lump, that one is what is left.
#[test]
fn a_face_moved_past_the_far_side_is_refused_unless_another_lump_is_left() {
    let block = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
    let beside = crate::box_solid(Vec3::new(50.0, 0.0, 0.0), Vec3::new(60.0, 20.0, 30.0)).unwrap();
    let two = crate::boolean(&block, &beside, crate::BoolOp::Union).unwrap().unwrap();
    let side = Vec3::new(10.0, 10.0, 15.0);
    let volume = |b: &Body| crate::measure(b).unwrap().volume;
    let kernel = crate::scx::ScxKernel;
    let moved = |b: &Body, by: f64| -> [std::result::Result<Body, String>; 2] {
        let (shift, held) = (Vec3::X * by, b.scx_held().unwrap());
        let other = crate::scx::ops::offset::transform_face(&kernel, held, side, shift, side, Vec3::Z, 0.0).unwrap();
        [crate::transform_face(b, side, shift, side, Vec3::Z, 0.0).map_err(|e| e.to_string()), other.map(Body::held).map_err(|e| format!("{e:?}"))]
    };
    for by in [-10.0, -11.0, -40.0] {
        for r in moved(&block, by) {
            let e = r.map(|b| b.face_count()).unwrap_err();
            assert!(e.contains("nothing of the body would be left"), "{by}: {e}");
        }
        for r in moved(&two, by) {
            assert!((volume(&r.unwrap()) - 6000.0).abs() < 1e-6, "{by}: the other lump");
        }
    }
    for r in moved(&block, -9.0) {
        assert!((volume(&r.unwrap()) - 600.0).abs() < 1e-6);
    }
    // A rod's end moved in by exactly its length.
    let rod = crate::cylinder(Vec3::ZERO, Vec3::Z, 5.0, 20.0).unwrap();
    let end = Vec3::Z * 20.0;
    let e = crate::offset_faces(&rod, &[end], -20.0).map(|b| b.face_count()).unwrap_err().to_string();
    assert!(e.contains("nothing of the body would be left"), "{e}");
    let other = crate::scx::ops::offset::offset_faces(&kernel, rod.scx_held().unwrap(), &[end], -20.0).unwrap();
    assert!(other.is_err_and(|e| format!("{e:?}").contains("nothing of the body would be left")));
}

/// A top turned or drafted down onto the plate its block stands on, ending 0.000015 mm short of the
/// far side or past it, is refused (scx PF11477): the user reads how wide the strip is, where, and
/// what to do (behaviour decision 264). A 10 mm cube on a plate that shares its side at x = 10. The
/// strip is worked out by hand: the top falls 10 over 10 - short, and so meets the plate's top
/// `short` before that side. A strip of 0.001 mm is built: 1728 for the plate and 10 x 10 x (10 - short) / 2 above it.
#[test]
fn a_top_that_leaves_a_strip_too_narrow_says_how_wide_and_what_to_do() {
    let cube = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let plate = crate::box_solid(Vec3::new(-8.0, -6.0, -4.0), Vec3::new(10.0, 18.0, 0.0)).unwrap();
    let b = crate::boolean(&plate, &cube, crate::BoolOp::Union).unwrap().unwrap();
    let (top, hinge) = (Vec3::new(5.0, 5.0, 10.0), Vec3::new(0.0, 0.0, 10.0));
    let turned = |short: f64| crate::transform_face(&b, top, Vec3::ZERO, hinge, Vec3::Y, (10.0 / (10.0 - short)).det_atan());
    for short in [0.000_015, -0.000_015] {
        let e = turned(short).map(|b| b.face_count()).unwrap_err();
        let said = e.to_string();
        assert!(said.contains("a strip only 0.000015 mm wide would be left at (10, "), "{short}: {said}");
        assert!(said.contains("Move the face by a little more, or a little less"), "{short}: {said}");
        let [x, y, z] = e.location().and_then(|l| l.point).unwrap_or_else(|| panic!("no place: {said}"));
        assert!((x - 10.0).abs() < 1e-9 && z.abs() < 1e-9 && (y.abs() < 1e-9 || (y - 10.0).abs() < 1e-9), "({x}, {y}, {z})");
    }
    let built = crate::measure(&turned(0.001).unwrap()).unwrap().volume;
    let want = 18.0 * 24.0 * 4.0 + 10.0 * 10.0 * (10.0 - 0.001) / 2.0;
    // Where the top runs on under the plate for its last 0.001 mm, 0.000005 mm³ goes too.
    assert!((built - want).abs() < 1e-4, "{built} for {want}");
}
