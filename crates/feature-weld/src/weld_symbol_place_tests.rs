//! A weld symbol's place: the arrow along the joint and the elbow in the joint's frame, hostile
//! placements refused and nothing saved by default; the tie on a fillet's joint, leaning into the
//! weld's corner or across the joint for the other side, moving and turning with the parts and its
//! placement with it (T216); none for a joint no longer found; a spot at its saved point, not at
//! the sheet its area pick names.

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
fn a_symbol_s_look_takes_the_design_s_default_where_it_sets_nothing_and_hostile_looks_are_refused() {
    let own = Look { colour: Some([200, 30, 30]), font_size: Some(20.0), ..Default::default() };
    let design = Look { colour: Some([0, 0, 0]), line_width: Some(2.0), font: Some(Font::Monospace), font_size: None };
    assert_eq!(
        own.clone().or(design),
        Look { colour: Some([200, 30, 30]), line_width: Some(2.0), font: Some(Font::Monospace), font_size: Some(20.0) }
    );
    for bad in [
        Look { font_size: Some(f64::NAN), ..Default::default() },
        Look { font_size: Some(1000.0), ..Default::default() },
        Look { line_width: Some(0.0), ..Default::default() },
        Look { line_width: Some(f64::INFINITY), ..Default::default() },
        Look { font: Some(Font::Named(" ".into())), ..Default::default() },
        Look { font: Some(Font::Named("x".repeat(1000))), ..Default::default() },
    ] {
        assert!(bad.validate().is_err(), "{bad:?}");
    }
    assert_eq!(serde_json::to_string(&Look::default()).unwrap(), "{}");
    assert_eq!(serde_json::to_string(&Look { font: Some(Font::Monospace), ..Default::default() }).unwrap(), r#"{"font":"monospace"}"#);
    let arial = Look { font: Some(Font::Named("Arial".into())), ..Default::default() };
    arial.validate().unwrap();
    assert_eq!(serde_json::to_string(&arial).unwrap(), r#"{"font":{"named":"Arial"}}"#);
    assert_eq!(serde_json::from_str::<Look>(r#"{"font":{"named":"Arial"}}"#).unwrap(), arial);
    assert!(serde_json::from_str::<Look>(r#"{"glow":1}"#).is_err());
    // saved on the weld: refused when out of range (the design's: doc's tests)
    let mut settings = WeldSettings { symbol_look: Some(own), ..Default::default() };
    assert!(settings.validate().is_ok());
    settings.symbol_look = Some(Look { line_width: Some(-1.0), ..Default::default() });
    assert!(settings.validate().is_err());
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

/// F10 (19 Dec): a groove picked on its two facing walls, as the weld tool takes it, is no flush
/// joint's own two faces: its one symbol is tied to the seam between the plates on the arrow side
/// (the upper sides, as the builder reads a square gap), in the middle of the gap, along the
/// plates' whole 120 mm, so its arrow slides along the weld; the leader out of the open side.
#[test]
fn a_groove_picked_on_its_walls_has_a_tie() {
    let (left, right) = (cuboid([-40.0, -8.0, 0.0], [-1.0, 0.0, 120.0]), cuboid([1.0, -8.0, 0.0], [40.0, 0.0, 120.0]));
    let groove = vec![
        pick(None, Some([-1.0, -4.0, 60.0]), Some("left"), Some(face(&left, [1.0, 0.0, 0.0]))),
        pick(None, Some([1.0, -4.0, 60.0]), Some("right"), Some(face(&right, [-1.0, 0.0, 0.0]))),
    ];
    let butt = WeldSettings {
        weld_type: "butt".into(),
        groove: "square".into(),
        picks: [("groove".to_owned(), groove)].into_iter().collect(),
        ..Default::default()
    };
    let tie = weld_tie(&butt, &[("left", &left), ("right", &right)]).unwrap().expect("a symbol for the groove");
    let [a, b] = tie.run;
    for end in [a, b] {
        assert!(end[0].abs() < 1e-6 && end[1].abs() < 1e-6, "on the seam, mid-gap, on the upper sides: {a:?} {b:?}");
    }
    assert!((a[2] - b[2]).abs() > 119.0, "along the plates, not a point: {a:?} {b:?}");
    assert!(near(tie.side, [0.0, 1.0, 0.0]), "out of the groove's open side: {:?}", tie.side);
    // The other side: the same seam, the leader from across it.
    let other = WeldSettings { side: "other".into(), ..butt };
    let across = weld_tie(&other, &[("left", &left), ("right", &right)]).unwrap().unwrap();
    assert_eq!(across.run, tie.run);
    assert!(near(across.side, [0.0, -1.0, 0.0]), "{:?}", across.side);
}

/// The same groove picked with one click on the left plate's wall: the other plate is the one
/// across the gap, as the builder takes it, and the symbol is tied to the same seam, so its arrow
/// slides along the weld rather than standing at the click.
#[test]
fn a_groove_picked_on_one_wall_has_the_same_tie() {
    let (left, right) = (cuboid([-40.0, -8.0, 0.0], [-1.0, 0.0, 120.0]), cuboid([1.0, -8.0, 0.0], [40.0, 0.0, 120.0]));
    let parts = [("left", &left), ("right", &right)];
    let settings = |groove| WeldSettings {
        weld_type: "butt".into(),
        groove: "square".into(),
        picks: [("groove".to_owned(), groove)].into_iter().collect(),
        ..Default::default()
    };
    let wall = pick(None, Some([-1.0, -4.0, 60.0]), Some("left"), Some(face(&left, [1.0, 0.0, 0.0])));
    let both = vec![wall.clone(), pick(None, Some([1.0, -4.0, 60.0]), Some("right"), Some(face(&right, [-1.0, 0.0, 0.0])))];
    let two = weld_tie(&settings(both), &parts).unwrap().expect("a symbol for the groove");
    let one = weld_tie(&settings(vec![wall]), &parts).unwrap().expect("a symbol for the one-click groove");
    assert_eq!(one.run, two.run, "on the seam, not at the click");
    assert!(near(one.side, two.side), "{:?} {:?}", one.side, two.side);
}

/// pg2, 14 Dec: a V butt on a backing strip may stand open up to 22 mm (AWS D1.1:2000 Figure 3.4,
/// B-U2-S), past the usual 5 mm reach: 12 mm open, its symbol is still tied to the joint. With no
/// strip (4 mm allowed, ISO 9692-1:2004 Table 1 ref. 1.3) the same joint has none.
#[test]
fn a_butt_on_a_backing_strip_open_past_5_mm_keeps_its_symbol() {
    let (left, right) = (cuboid([-40.0, -8.0, 0.0], [-6.0, 0.0, 120.0]), cuboid([6.0, -8.0, 0.0], [40.0, 0.0, 120.0]));
    let up = [0.0, 1.0, 0.0];
    let groove = vec![
        pick(None, Some([-20.0, 0.0, 60.0]), Some("left"), Some(face(&left, up))),
        pick(None, Some([20.0, 0.0, 60.0]), Some("right"), Some(face(&right, up))),
    ];
    let butt = |root: &str| WeldSettings {
        weld_type: "butt".into(),
        groove: "v".into(),
        root: root.into(),
        picks: [("groove".to_owned(), groove.clone())].into_iter().collect(),
        ..Default::default()
    };
    let tie = |s: &WeldSettings| weld_tie(s, &[("left", &left), ("right", &right)]).unwrap();
    assert!(tie(&butt("backing_permanent")).is_some(), "on a strip");
    assert_eq!(tie(&butt("as_welded")), None, "no strip");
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

/// pg2 6.3: many spots in one weld each get a symbol of their own by default; grouped, an even row
/// of them is labelled once, d ○ n (e) with e centre to centre (ISO 2553:2019 5.8, Table 6 No.
/// 5.1), and a row that is not even keeps one symbol per spot.
#[test]
fn spots_have_a_symbol_each_unless_an_even_row_is_grouped() {
    let row = |xs: &[f64], grouped: bool| WeldSettings {
        weld_type: "spot".into(),
        size: [("d".to_owned(), 6.0)].into(),
        spots_grouped: grouped,
        picks: [("point".to_owned(), xs.iter().map(|&x| pick(Some([x, 0.0, 1.5]), None, None, None)).collect())].into(),
        ..Default::default()
    };
    let even = [20.0, 45.0, 70.0, 95.0, 120.0];
    assert_eq!(spot_ties(&row(&even, false)).len(), 5);
    // a click on the other sheet of a spot names that sheet: one spot, one symbol
    let clicks = |bodies: &[&str]| WeldSettings {
        picks: [("point".to_owned(), bodies.iter().map(|b| pick(None, Some([1.0, 2.0, 3.0]), Some(b), Some(0))).collect())].into(),
        ..row(&even, false)
    };
    assert_eq!(spot_ties(&clicks(&["upper", "lower"])).len(), 1);
    assert_eq!(spot_ties(&clicks(&["upper", "lower", "upper"])).len(), 2);
    assert!(spot_ties(&WeldSettings { weld_type: "fillet".into(), ..row(&even, false) }).is_empty());
    let counted = |s: &WeldSettings| s.symbol().unwrap().arrow_side.and_then(|side| side.intermittent);
    assert_eq!(counted(&row(&even, false)), None, "one symbol per spot by default");
    let grouped = counted(&row(&even, true)).expect("an even row is labelled once");
    assert_eq!((grouped.count, grouped.pitch_mm), (Some(5), 25.0));
    assert_eq!(counted(&row(&[20.0, 45.0, 75.0], true)), None, "an uneven row keeps a symbol per spot");
    assert_eq!(row(&even, true).spot_row(), Some((5, 25.0)));
}
