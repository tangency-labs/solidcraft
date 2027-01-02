//! Faces tilted about their lines on a neutral plane.

use cad_geom::det::hypot;
use solidcraft_kernel_api::Plane;

use super::*;

/// The plane z = `z`, its normal up.
fn level(z: f64) -> Plane {
    Plane { origin: v(0.0, 0.0, z), ..Plane::XY }
}

fn drafted(body: &dyn HeldBody, faces: &[Vec3], neutral: &Plane, angle: f64) -> Result<Arc<dyn HeldBody>, BackendError> {
    ScxKernel.draft(body, faces, neutral, Vec3::Z, angle).expect("scx takes it")
}

/// The angle whose tangent is a tenth: 1 mm in for every 10 mm up.
fn tenth() -> f64 {
    0.1_f64.det_atan()
}

/// The corners of `body` at `x` for the sides of [`BOX`] at y = 2 and 22, bottom and top.
fn box_with_side_at(low: f64, high: f64) -> Vec<[f64; 3]> {
    let mut all: Vec<[f64; 3]> = [2.0, 22.0].into_iter().flat_map(|y| [[1.0, y, 3.0], [1.0, y, 33.0], [low, y, 3.0], [high, y, 33.0]]).collect();
    all.sort_by_key(|p| p.map(|c| (c * 1e3).round() as i64));
    all
}

fn at_corners(what: &str, body: &dyn HeldBody, want: &[[f64; 3]]) {
    let got = corners(body);
    assert_eq!(got.len(), want.len(), "{what}: {got:?}");
    for (g, w) in got.into_iter().zip(want) {
        // Ten times rounding: the corners are met by planes at a slant.
        assert!(g.iter().zip(w).all(|(g, w)| (g - w).abs() <= 10.0 * ROUNDING), "{what}: {g:?}, not {w:?}");
    }
}

/// The side x = 11 of a box 30 high, tilted by 1 in 10 about its lower edge: in at the top by 3 mm,
/// out by 3 mm the other way, and by half of that at each end about the plane halfway up. A second
/// draft is added to the lean the first gave.
#[test]
fn a_side_turns_about_its_line_on_the_neutral_plane() {
    let body = made(BOX);
    let side = [v(11.0, 12.0, 18.0)];
    for (what, z, angle, low, high) in
        [("in", 3.0, tenth(), 11.0, 8.0), ("out", 3.0, -tenth(), 11.0, 14.0), ("about the middle", 18.0, tenth(), 12.5, 9.5)]
    {
        let tilted = drafted(&*body, &side, &level(z), angle).unwrap_or_else(|e| panic!("{what}: {e}"));
        at_corners(what, &*tilted, &box_with_side_at(low, high));
        assert_eq!(tilted.notes(), [], "{what}");
    }
    let once = drafted(&*body, &side, &level(3.0), tenth()).unwrap();
    let twice = drafted(&*once, &[v(9.5, 12.0, 18.0)], &level(3.0), tenth()).unwrap();
    // tan 2a = 2 tan a / (1 - tan² a).
    at_corners("twice", &*twice, &box_with_side_at(11.0, 11.0 - 30.0 * 0.2 / 0.99));
}

/// The face tilted and the four it meets are changed, the one across from it is not, and every edge
/// is still the box's.
#[test]
fn a_draft_says_what_it_changed() {
    let tilted = drafted(&*made(BOX), &[v(11.0, 12.0, 18.0)], &level(3.0), tenth()).unwrap();
    let history = tilted.history().unwrap().unwrap();
    assert_eq!((history.operands, history.faces.len(), history.edges.len()), (1, 6, 12));
    let mut from: Vec<usize> = Vec::new();
    for (face, prov) in &history.faces {
        let [FaceOrigin::Face { operand: 0, face: of }] = prov.origins.as_slice() else { panic!("face {face}: {prov:?}") };
        from.push(*of);
    }
    from.sort_unstable();
    assert_eq!(from, (0..6).collect::<Vec<_>>());
    // The bottom keeps its outline, as the turn is about its edge.
    let count = |change: Change| history.faces.iter().filter(|(_, prov)| prov.change == change).count();
    assert_eq!((count(Change::Kept), count(Change::Modified)), (2, 4));
    let mut edges: Vec<usize> = history
        .edges
        .iter()
        .map(|(edge, from)| match from.as_slice() {
            [EdgeOrigin::Edge { operand: 0, edge }] => *edge,
            other => panic!("edge {edge}: {other:?}"),
        })
        .collect();
    edges.sort_unstable();
    assert_eq!(edges, (0..12).collect::<Vec<_>>());
}

/// A cylinder's wall becomes a cone.
#[test]
fn a_round_wall_becomes_a_cone() {
    let tilted = drafted(&*made(CYLINDER), &[v(5.0, 2.0, 5.5)], &level(3.0), tenth()).unwrap();
    let radii: Vec<f64> = corners(&*tilted).iter().map(|p| hypot(p[0] - 1.0, p[1] - 2.0)).collect();
    assert_eq!(radii.len(), 2);
    for want in [4.0, 3.5] {
        assert!(radii.iter().any(|r| (r - want).abs() <= 10.0 * ROUNDING), "{radii:?}");
    }
    let half = one(&model(&*tilted), |s| if let SurfaceCarrier::Cone { half_angle, .. } = s { Some(*half_angle) } else { None });
    assert!((half.abs() - tenth()).abs() <= ROUNDING, "{half}");
}

/// The four sides of a box 20 by 20 by 30 leaning in at 45° meet over its middle, 10 mm up: the
/// body is the pyramid, and the note says so. In a box 10 high they meet just at the top.
#[test]
fn sides_that_meet_below_the_top_end_there_with_a_note() {
    for (height, words) in [(30.0, "before they reach the end 30.000 mm from it"), (10.0, "the draft used up a face")] {
        let body = made(Primitive::Box { a: Vec3::ZERO, b: v(20.0, 20.0, height) });
        let sides = [v(0.0, 10.0, 5.0), v(20.0, 10.0, 5.0), v(10.0, 0.0, 5.0), v(10.0, 20.0, 5.0)];
        let peak = drafted(&*body, &sides, &level(0.0), std::f64::consts::FRAC_PI_4).unwrap();
        at_corners("the pyramid", &*peak, &[[0.0, 0.0, 0.0], [0.0, 20.0, 0.0], [10.0, 10.0, 10.0], [20.0, 0.0, 0.0], [20.0, 20.0, 0.0]]);
        let notes = peak.notes();
        let [note] = notes.as_slice() else { panic!("{notes:?}") };
        assert!(note.text.contains(words) && note.text.contains("(10.000, 10.000, 10.000)"), "{note:?}");
        let [Place { on: PlaceOn::Made, point: Some(at), .. }, Place { on: PlaceOn::Operand(0), face: Some(_), .. }] = note.at.as_slice() else {
            panic!("{note:?}")
        };
        near("the peak", [at.x, at.y, at.z], [10.0, 10.0, 10.0]);
    }
}

/// The top can't be drafted along its own normal: alone it is refused, and picked with a side it
/// stays as it was, and the note says which face that is.
#[test]
fn a_face_across_the_pull_stays_and_is_named() {
    let body = made(BOX);
    let (top, side) = (v(6.0, 12.0, 33.0), v(11.0, 12.0, 18.0));
    let alone = drafted(&*body, &[top], &level(3.0), tenth()).unwrap_err();
    assert!(matches!(alone, BackendError::Invalid(_)), "{alone:?}");
    let both = drafted(&*body, &[top, side], &level(3.0), tenth()).unwrap();
    at_corners("with a side", &*both, &box_with_side_at(11.0, 8.0));
    let of = crate::picks::faces("pick", ours(&*body), &[top]).unwrap()[0];
    let notes = both.notes();
    let [note] = notes.as_slice() else { panic!("{notes:?}") };
    assert!(note.text.contains("was not drafted"), "{note:?}");
    let place = Place { on: PlaceOn::Operand(0), point: None, edge: None, face: Some(ours(&*body).ids().face(of).unwrap()) };
    assert_eq!(note.at, [place]);
}

/// What the values make impossible is refused as such, not as something scx can't do or a fault.
#[test]
fn a_draft_the_values_rule_out_is_refused_by_them() {
    let body = made(BOX);
    let side = v(11.0, 12.0, 18.0);
    for angle in [0.0, f64::NAN, std::f64::consts::FRAC_PI_2, -std::f64::consts::FRAC_PI_2] {
        let e = drafted(&*body, &[side], &level(3.0), angle).unwrap_err();
        assert!(matches!(&e, BackendError::Invalid(why) if why.contains("draft angle must be")), "{angle}: {e:?}");
    }
    let along = Plane { origin: Vec3::ZERO, x: Vec3::Y, y: Vec3::Z };
    let missed = v(60.0, 12.0, 18.0);
    for (faces, neutral, words) in [([side], along, "parallel to the pull"), ([missed], level(3.0), "no face near the pick")] {
        let e = drafted(&*body, &faces, &neutral, tenth()).unwrap_err();
        assert!(matches!(e.kind(), BackendError::Invalid(why) if why.contains(words)), "{e:?}");
    }
    let ball = drafted(&*made(SPHERE), &[v(5.0, 2.0, 3.0)], &level(3.0), tenth()).unwrap_err();
    assert!(matches!(ball, BackendError::Invalid(_)), "{ball:?}");
}

/// The side of a block 20 wide leaning in by 45° runs through a hole of radius 2 whose wall stands
/// 3 mm from it: refused, with the place.
#[test]
fn a_draft_through_a_hole_is_refused_and_placed() {
    let drilled = combined(
        Primitive::Box { a: Vec3::ZERO, b: v(20.0, 20.0, 10.0) },
        Primitive::Cylinder { base: v(15.0, 10.0, -5.0), axis: Vec3::Z, radius: 2.0, height: 20.0 },
        BoolOp::Cut,
    )
    .unwrap()
    .unwrap();
    let e = drafted(&*drilled, &[v(20.0, 3.0, 5.0)], &level(0.0), std::f64::consts::FRAC_PI_4).unwrap_err();
    assert!(matches!(e.kind(), BackendError::Invalid(why) if why.contains("cut through")), "{e:?}");
    let BackendError::Located { at, .. } = &e else { panic!("{e:?}") };
    let [Place { on: PlaceOn::Operand(0), point: Some(p), .. }] = at.as_slice() else { panic!("{at:?}") };
    // On the hole's wall, past the plane the side would lie on.
    assert!((hypot(p.x - 15.0, p.y - 10.0) - 2.0).abs() <= 1e-9 && p.x + p.z > 20.0, "{p:?}");
}
