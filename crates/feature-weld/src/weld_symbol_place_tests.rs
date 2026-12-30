//! A weld symbol's place: the arrow along the joint and the elbow in the joint's frame, hostile
//! placements refused and nothing saved by default; the tie on a fillet's joint, leaning into the
//! weld's corner or across the joint for the other side, moving and turning with the parts and its
//! placement with it (T216); none for a joint no longer found; a spot at its saved point, not at
//! the sheet its area pick names; a fillet read by the face of the part standing on the other,
//! wherever its elbow sits, and from the picked corner for a weld on the other side.

use cad_values::Vec3;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::{affine, box_solid, transform_matrix};

use super::*;

fn near(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6)
}

fn cuboid(a: [f64; 3], b: [f64; 3]) -> Body {
    box_solid(a.into(), b.into()).unwrap()
}

/// The face of box `b` whose outward normal is `n`.
fn face(b: &Body, n: [f64; 3]) -> usize {
    (0..b.try_record().unwrap().faces.len())
        .find(|&f| b.planar_face(f).and_then(|p| p.x.cross(p.y).normalized()).is_some_and(|m| m.dot(Vec3::from(n)) > 1.0 - 1e-9))
        .unwrap()
}

/// A 60 x 60 x 5 base and an 8 mm plate standing on it along y, 40 long.
fn tee() -> (Body, Body) {
    (cuboid([-30.0, -30.0, -5.0], [30.0, 30.0, 0.0]), cuboid([-4.0, -20.0, 0.0], [4.0, 20.0, 40.0]))
}

fn pick(point: Option<[f64; 3]>, face: Option<[f64; 3]>, body: Option<&str>, index: Option<usize>) -> WeldPick {
    WeldPick { point, edge: None, face, body: body.map(Into::into), index, name: None, from_edges: None, source: None }
}

/// A fillet in the corner between the base's top and the plate's +x side, on `side`.
fn fillet(base: &Body, plate: &Body, side: &str) -> WeldSettings {
    let picks = vec![
        pick(None, Some([10.0, 0.0, 0.0]), Some("base"), Some(face(base, [0.0, 0.0, 1.0]))),
        pick(None, Some([4.0, 0.0, 10.0]), Some("plate"), Some(face(plate, [1.0, 0.0, 0.0]))),
    ];
    WeldSettings { side: side.into(), picks: [("line".to_owned(), picks)].into_iter().collect(), ..Default::default() }
}

fn tie_of(settings: &WeldSettings, base: &Body, plate: &Body) -> Option<Tie> {
    weld_tie(settings, &[("base", base), ("plate", plate)]).unwrap()
}

#[test]
fn the_arrow_lands_along_the_joint_and_the_elbow_sits_in_the_joint_s_frame() {
    let tie = Tie::new([[0.0, 0.0, 0.0], [40.0, 0.0, 0.0]], [0.0, 3.0, 4.0]).unwrap();
    assert!(near(tie.side, [0.0, 0.6, 0.8]), "the side is made unit");
    let [u, s, w] = tie.frame();
    assert!(near(u, [1.0, 0.0, 0.0]) && near(s, [0.0, 0.6, 0.8]) && near(w, [0.0, -0.8, 0.6]), "{u:?} {s:?} {w:?}");
    let middle = tie.resolve(&Placement::default());
    assert_eq!((middle.arrow, middle.elbow), ([20.0, 0.0, 0.0], None));
    let placed = tie.resolve(&Placement { offset: Some([1.0, 10.0, 0.0]), along: Some(0.25) });
    assert!(near(placed.arrow, [10.0, 0.0, 0.0]));
    assert!(near(placed.elbow.unwrap(), [11.0, 6.0, 8.0]), "{:?}", placed.elbow);
    // A point has a frame too, and its arrow stays on it.
    let point = Tie::new([[1.0, 2.0, 3.0]; 2], [0.0, 0.0, 1.0]).unwrap();
    let [u, s, _] = point.frame();
    assert!(near(s, [0.0, 0.0, 1.0]) && u.iter().zip(s).map(|(a, b)| a * b).sum::<f64>().abs() < 1e-12);
    assert_eq!(point.resolve(&Placement { along: Some(0.9), offset: None }).arrow, [1.0, 2.0, 3.0]);
}

#[test]
fn hostile_ties_and_placements_are_refused_and_a_default_saves_nothing() {
    assert_eq!(Tie::new([[0.0; 3]; 2], [0.0; 3]), None);
    assert_eq!(Tie::new([[f64::NAN, 0.0, 0.0], [0.0; 3]], [0.0, 0.0, 1.0]), None);
    // Ends so far apart that the step between them overflows: refused, not a NaN arrow later.
    assert_eq!(Tie::new([[-1e308, 0.0, 0.0], [1e308, 0.0, 0.0]], [0.0, 1.0, 0.0]), None);
    // Far out but usable: the ends come back exactly.
    let wide = Tie::new([[-1e307, 0.0, 0.0], [1e307, 0.0, 0.0]], [0.0, 1.0, 0.0]).unwrap();
    assert_eq!((wide.at(0.0), wide.at(1.0)), ([-1e307, 0.0, 0.0], [1e307, 0.0, 0.0]));
    for bad in [
        Placement { offset: Some([f64::INFINITY, 0.0, 0.0]), along: None },
        Placement { offset: Some([MAX_OFFSET_MM, 1.0, 0.0]), along: None },
        Placement { offset: None, along: Some(1.5) },
        Placement { offset: None, along: Some(f64::NAN) },
    ] {
        assert!(bad.validate().is_err(), "{bad:?}");
    }
    assert!(Placement { offset: Some([1.0, 2.0, 3.0]), along: Some(1.0) }.validate().is_ok());
    assert_eq!(serde_json::to_string(&Placement::default()).unwrap(), "{}");
    let back: Placement = serde_json::from_str(r#"{"along":0.5}"#).unwrap();
    assert_eq!(back, Placement { offset: None, along: Some(0.5) });
    assert!(serde_json::from_str::<Placement>(r#"{"along":0.5,"spin":1}"#).is_err());
}

#[test]
fn a_fillet_s_symbol_is_tied_to_its_joint_leaning_into_the_weld_s_corner() {
    let (base, plate) = tee();
    let tie = tie_of(&fillet(&base, &plate, "arrow"), &base, &plate).unwrap();
    let [a, b] = tie.run;
    assert!(near(tie.at(0.5), [4.0, 0.0, 0.0]), "{a:?} {b:?}");
    assert!((Vec3::from(a).dist(Vec3::from(b)) - 40.0).abs() < 1e-6);
    let s = tie.side;
    assert!(s[0] > 0.1 && s[2] > 0.1 && s[1].abs() < 1e-9, "into the corner: {s:?}");
    // Both sides: the arrow still comes from the weld's own corner.
    let mut both = fillet(&base, &plate, "arrow");
    both.both_sides = true;
    assert_eq!(tie_of(&both, &base, &plate).unwrap().side, s);
}

#[test]
fn a_weld_on_the_other_side_has_its_leader_come_from_across_the_joint() {
    let (base, plate) = tee();
    let arrow = tie_of(&fillet(&base, &plate, "arrow"), &base, &plate).unwrap();
    let other = tie_of(&fillet(&base, &plate, "other"), &base, &plate).unwrap();
    assert_eq!(other.run, arrow.run);
    assert!(near(other.side, arrow.side.map(|v| -v)), "{:?} against {:?}", other.side, arrow.side);
}

#[test]
fn the_symbol_and_its_placement_move_and_turn_with_the_parts() {
    let (base, plate) = tee();
    let settings = fillet(&base, &plate, "arrow");
    let placement = Placement { offset: Some([5.0, 30.0, -8.0]), along: Some(0.25) };
    let before = tie_of(&settings, &base, &plate).unwrap().resolve(&placement);
    let m = affine::rotation([7.0, -3.0, 11.0], [1.0, 2.0, 3.0], 37f64.to_radians()).unwrap();
    let (base_m, plate_m) = (transform_matrix(&base, m).unwrap(), transform_matrix(&plate, m).unwrap());
    let after = tie_of(&settings, &base_m, &plate_m).unwrap().resolve(&placement);
    assert!(near(after.arrow, affine::apply_point(&m, before.arrow)), "{:?}", after.arrow);
    let (e0, e1) = (before.elbow.unwrap(), after.elbow.unwrap());
    assert!(near(e1, affine::apply_point(&m, e0)), "{e1:?} against {e0:?}");
}

#[test]
fn a_joint_no_longer_found_has_no_tie() {
    let (base, plate) = tee();
    let settings = fillet(&base, &plate, "arrow");
    let lifted = cuboid([-4.0, -20.0, 50.0], [4.0, 20.0, 90.0]);
    assert_eq!(tie_of(&settings, &base, &lifted), None);
    // A part its pick names that the design no longer has: the same.
    assert_eq!(weld_tie(&settings, &[("base", &base)]).unwrap(), None);
}

#[test]
fn a_spot_s_symbol_sits_at_its_saved_point_not_at_its_sheet_pick() {
    let spot = |picks: Vec<(&str, WeldPick)>| WeldSettings {
        weld_type: "spot".into(),
        picks: picks.into_iter().map(|(group, p)| (group.to_owned(), vec![p])).collect(),
        ..Default::default()
    };
    let point = pick(Some([1.0, 2.0, 3.0]), None, None, None);
    let tie = weld_tie(&spot(vec![("point", point.clone())]), &[]).unwrap().unwrap();
    assert_eq!((tie.run, tie.side), ([[1.0, 2.0, 3.0]; 2], [0.0, 0.0, 1.0]));
    // The area pick names the lower sheet at the origin; it sorts first, but the spot is at its point.
    let sheet = pick(None, Some([0.0, 0.0, 0.0]), Some("lower"), Some(0));
    let both = weld_tie(&spot(vec![("area", sheet.clone()), ("point", point)]), &[]).unwrap().unwrap();
    assert_eq!(both.run, [[1.0, 2.0, 3.0]; 2]);
    // With no point pick, the other picks' saved place is used (a surfacing weld's area).
    assert_eq!(weld_tie(&spot(vec![("area", sheet)]), &[]).unwrap().unwrap().run, [[0.0; 3]; 2]);
    assert_eq!(weld_tie(&WeldSettings::default(), &[]).unwrap(), None);
}

/// A one-sided weld seen from both sides (ISO 2553:2019 4.7.2.1): a single-V butt between two
/// plates along x, its groove open to +z. From above, and in an elevation with the leader from
/// above, the arrow is on the weld's side and the symbol reads as saved. From below, or in the
/// elevation with the leader from below, the arrow is on the other side: the symbol reads the
/// weld on its other side, so the sheet still says the same weld.
#[test]
fn a_one_sided_weld_seen_from_both_sides_keeps_its_meaning() {
    use crate::symbol_drawing::{Kind, Size, WeldSide};
    let tie = Tie::new([[0.0, 0.0, 0.0], [100.0, 0.0, 0.0]], [0.0, 0.0, 1.0]).unwrap();
    let up = [0.0, 0.0, 1.0];
    let (top, bottom, front) = ([0.0, 0.0, 1.0], [0.0, 0.0, -1.0], [0.0, -1.0, 0.0]);
    // Plan views look along the side: the way the view faces decides, wherever the leader comes in.
    for leader in [[0.0, 1.0, 0.0], [0.0, -1.0, 0.0], [1.0, 1.0, 0.0]] {
        assert!(!tie.seen_from_across(leader, top), "from above, leader {leader:?}");
        assert!(tie.seen_from_across(leader, bottom), "from below, leader {leader:?}");
    }
    // An elevation sees the side across it: the leader decides.
    assert!(!tie.seen_from_across(up, front));
    assert!(!tie.seen_from_across([1.0, 0.0, 0.5], front));
    assert!(tie.seen_from_across([0.0, 0.0, -1.0], front));
    assert!(tie.seen_from_across([-1.0, 0.0, -0.5], front));
    // A leader along the joint reaches neither side: the elevation faces across the side, so the
    // saved reading stands.
    assert!(!tie.seen_from_across([1.0, 0.0, 0.0], front));
    // The leader's part along the view's own axis counts for nothing.
    assert!(tie.seen_from_across([0.0, 5.0, -1.0], front));

    let v = WeldSide { kind: Kind::SingleVButt, size: Some(Size::ButtPenetration(6.0)), length_mm: None, intermittent: None, contour: None };
    let symbol =
        crate::symbol_drawing::Weld { arrow_side: Some(v.clone()), other_side: None, all_round: false, field: true, tail: Some("111".into()) };
    assert_eq!(as_seen(&symbol, false), symbol);
    let seen = as_seen(&symbol, true);
    assert_eq!((seen.arrow_side, seen.other_side.as_ref()), (None, Some(&v)));
    assert_eq!((seen.field, seen.tail.as_deref()), (true, Some("111")), "marks and tail stay with the weld");
    assert_eq!(as_seen(&as_seen(&symbol, true), true), symbol, "seen across twice is as saved");
}

/// A fillet reads the same weld wherever its elbow sits (#33890 review): the plate standing on the
/// base, the fillet along its +x foot. A view looking at the bead sees the arrow on the weld's side,
/// one from behind the plate on its other side, whether the elbow is above or below the joint; only
/// an end-on view, both sides lying across it, goes by the way the leader comes in.
#[test]
fn a_fillet_reads_the_same_weld_wherever_its_elbow_sits() {
    let (base, plate) = tee();
    let tie = tie_of(&fillet(&base, &plate, "arrow"), &base, &plate).unwrap();
    assert!(near(tie.faces, [1.0, 0.0, 0.0]), "the standing plate's face: {:?}", tie.faces);
    let (right, left, front) = ([1.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, -1.0, 0.0]);
    let (above, below) = ([0.0, 0.0, 1.0], [0.0, 0.0, -1.0]);
    assert!(!tie.seen_from_across(above, right), "right view, elbow above: arrow side");
    assert!(!tie.seen_from_across(below, right), "right view, elbow below: arrow side");
    assert!(tie.seen_from_across(above, left), "left view, elbow above: other side");
    assert!(tie.seen_from_across(below, left), "left view, elbow below: other side");
    assert!(!tie.seen_from_across([36.0, 0.0, -45.0], front), "front view, elbow 36 right and 45 down: arrow side");
    assert!(tie.seen_from_across([-36.0, 0.0, -45.0], front), "front view, elbow behind the plate: other side");
}

/// A fillet set on the other side is read from the corner that was picked (#33890 review): its
/// saved symbol already says "other", so the view looking at the picked corner reads it as saved,
/// and the view from behind the plate reads the weld on the arrow side, where it is built.
#[test]
fn a_fillet_on_the_other_side_is_read_from_the_picked_corner() {
    use crate::symbol_drawing::{Kind, Size, WeldSide};
    let (base, plate) = tee();
    let tie = tie_of(&fillet(&base, &plate, "other"), &base, &plate).unwrap();
    assert!(near(tie.faces, [1.0, 0.0, 0.0]), "not turned round: {:?}", tie.faces);
    let bead = WeldSide { kind: Kind::Fillet, size: Some(Size::Throat(3.0)), length_mm: None, intermittent: None, contour: None };
    let saved = crate::symbol_drawing::Weld { arrow_side: None, other_side: Some(bead.clone()), all_round: false, field: false, tail: None };
    for leader in [[0.0, 0.0, 1.0], [0.0, 0.0, -1.0]] {
        let right = as_seen(&saved, tie.seen_from_across(leader, [1.0, 0.0, 0.0]));
        assert_eq!((right.arrow_side, right.other_side.as_ref()), (None, Some(&bead)), "right view, leader {leader:?}: other side");
        let left = as_seen(&saved, tie.seen_from_across(leader, [-1.0, 0.0, 0.0]));
        assert_eq!((left.arrow_side.as_ref(), left.other_side), (Some(&bead), None), "left view, leader {leader:?}: arrow side");
    }
}
