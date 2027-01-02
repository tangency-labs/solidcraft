//! A weld symbol's place: the arrow along the joint and the elbow in the joint's frame, hostile
//! placements refused and nothing saved by default; the tie on a fillet's joint, leaning into the
//! corner picked whichever side is welded, moving and turning with the parts and its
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
    let placed = tie.resolve(&Placement { offset: Some([1.0, 10.0, 0.0]), along: Some(0.25), with: None });
    assert!(near(placed.arrow, [10.0, 0.0, 0.0]));
    assert!(near(placed.elbow.unwrap(), [11.0, 6.0, 8.0]), "{:?}", placed.elbow);
    // A point has a frame too, and its arrow stays on it.
    let point = Tie::new([[1.0, 2.0, 3.0]; 2], [0.0, 0.0, 1.0]).unwrap();
    let [u, s, _] = point.frame();
    assert!(near(s, [0.0, 0.0, 1.0]) && u.iter().zip(s).map(|(a, b)| a * b).sum::<f64>().abs() < 1e-12);
    assert_eq!(point.resolve(&Placement { along: Some(0.9), offset: None, with: None }).arrow, [1.0, 2.0, 3.0]);
}

/// W34: the arrow of a weld over a contact area lands on its rim, never on the hidden face: under the tee's plate
/// (8 x 40, on the base's top) in the middle of a long side of its foot; on two round bars end to end on their ring.
#[test]
fn a_contact_surface_weld_is_tied_at_its_rim() {
    let on = |part: &str| pick(None, Some([0.0; 3]), Some(part), Some(0));
    let weld = WeldSettings {
        weld_type: "interface".into(),
        size: Default::default(),
        picks: [("area".to_owned(), vec![on("base"), on("plate")])].into_iter().collect(),
        ..Default::default()
    };
    let (base, plate) = tee();
    let tie = tie_of(&weld, &base, &plate).unwrap();
    let [x, y, z] = tie.resolve(&Placement::default()).arrow;
    assert!((x.abs() - 4.0).abs() < 1e-6 && y.abs() < 1e-6 && z.abs() < 1e-6, "{tie:?}");
    let bar = |z: f64| solidcraft_kernel::cylinder([0.0, 0.0, z].into(), [0.0, 0.0, 1.0].into(), 10.0, 50.0).unwrap();
    let tie = tie_of(&weld, &bar(-50.0), &bar(0.0)).unwrap();
    let [x, y, z] = tie.resolve(&Placement::default()).arrow;
    assert!(((x * x + y * y).sqrt() - 10.0).abs() < 1e-6 && z.abs() < 1e-6, "{tie:?}");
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
        Placement { offset: Some([f64::INFINITY, 0.0, 0.0]), along: None, with: None },
        Placement { offset: Some([MAX_OFFSET_MM, 1.0, 0.0]), along: None, with: None },
        Placement { offset: None, along: Some(1.5), with: None },
        Placement { offset: None, along: Some(f64::NAN), with: None },
    ] {
        assert!(bad.validate().is_err(), "{bad:?}");
    }
    assert!(Placement { offset: Some([1.0, 2.0, 3.0]), along: Some(1.0), with: None }.validate().is_ok());
    assert_eq!(serde_json::to_string(&Placement::default()).unwrap(), "{}");
    let back: Placement = serde_json::from_str(r#"{"along":0.5}"#).unwrap();
    assert_eq!(back, Placement { offset: None, along: Some(0.5), with: None });
    assert!(serde_json::from_str::<Placement>(r#"{"along":0.5,"spin":1}"#).is_err());
}

#[test]
fn a_symbol_s_look_takes_the_design_s_default_where_it_sets_nothing_and_hostile_looks_are_refused() {
    let own = Look { colour: Some([200, 30, 30]), font_size: Some(20.0), jogged: Some(false), ..Default::default() };
    let (font, tail_lines) = (Some(Font::Monospace), Some(true));
    let design = Look { colour: Some([0, 0, 0]), line_width: Some(2.0), font: font.clone(), font_size: None, tail_lines, jogged: Some(true) };
    assert_eq!(
        own.clone().or(design),
        Look { colour: Some([200, 30, 30]), line_width: Some(2.0), font, font_size: Some(20.0), tail_lines, jogged: Some(false) }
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
fn a_weld_on_the_other_side_keeps_its_leader_on_the_arrow_side_w625() {
    let (base, plate) = tee();
    let arrow = tie_of(&fillet(&base, &plate, "arrow"), &base, &plate).unwrap();
    let other = tie_of(&fillet(&base, &plate, "other"), &base, &plate).unwrap();
    // its bead is at x -4; the arrow points to the corner at x 4 from its own side, so that "other side" is x -4
    assert_eq!(other, arrow);
    // a symbol dragged 30 out of the corner, 21.213 along x and up, stays there: it went to x -17.2, 21.2 under the
    // base's top, its leader through both parts
    let elbow = other.resolve(&Placement { offset: Some([0.0, 30.0, 0.0]), along: None, with: None }).elbow.unwrap();
    let out = 30.0 * std::f64::consts::FRAC_1_SQRT_2;
    assert!(near(elbow, [4.0 + out, 0.0, out]), "{elbow:?}");
}

#[test]
fn the_symbol_and_its_placement_move_and_turn_with_the_parts() {
    let (base, plate) = tee();
    let settings = fillet(&base, &plate, "arrow");
    let placement = Placement { offset: Some([5.0, 30.0, -8.0]), along: Some(0.25), with: None };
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
    // The other side: the same seam, and the leader still from the arrow side (W625).
    let other = WeldSettings { side: "other".into(), ..butt };
    let across = weld_tie(&other, &[("left", &left), ("right", &right)]).unwrap().unwrap();
    assert_eq!(across.run, tie.run);
    assert!(near(across.side, [0.0, 1.0, 0.0]), "{:?}", across.side);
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

/// The straight edge of `b` whose every point `on` holds for, picked at `at`.
fn edge_pick(b: &Body, name: &str, at: [f64; 3], on: impl Fn(Vec3) -> bool) -> WeldPick {
    let edge = b.edge_faces_and_points().iter().position(|(_, pts)| !pts.is_empty() && pts.iter().all(|p| on(*p)));
    WeldPick { edge: Some(at), ..pick(None, None, Some(name), Some(edge.unwrap())) }
}

/// W110: the same groove picked with one click on the seam, an edge of the left plate: the arrow
/// stood stuck at the click. It is tied to the seam between the plates on the side clicked: walls at
/// x -1 and 1, so mid-gap is x 0; the plates' sides are y 0 and -8; 120 mm long, so the arrow goes
/// 30 mm from the middle to a quarter.
#[test]
fn a_groove_picked_on_an_edge_of_its_seam_slides_its_arrow() {
    let (left, right) = (cuboid([-40.0, -8.0, 0.0], [-1.0, 0.0, 120.0]), cuboid([1.0, -8.0, 0.0], [40.0, 0.0, 120.0]));
    for (y, out) in [(0.0, 1.0), (-8.0, -1.0)] {
        let on_left = edge_pick(&left, "left", [-1.0, y, 60.0], |p| (p.x + 1.0).abs() < 1e-6 && (p.y - y).abs() < 1e-6);
        let on_right = edge_pick(&right, "right", [1.0, y, 60.0], |p| (p.x - 1.0).abs() < 1e-6 && (p.y - y).abs() < 1e-6);
        for picks in [vec![on_left.clone()], vec![on_left, on_right]] {
            let butt = WeldSettings {
                weld_type: "butt".into(),
                groove: "square".into(),
                picks: [("groove".to_owned(), picks)].into_iter().collect(),
                ..Default::default()
            };
            let tie = weld_tie(&butt, &[("left", &left), ("right", &right)]).unwrap().unwrap();
            assert!(near(tie.at(0.5), [0.0, y, 60.0]), "{:?}", tie.run);
            assert!(near(tie.side, [0.0, out, 0.0]), "{:?}", tie.side);
            let quarter = tie.resolve(&Placement { offset: None, along: Some(0.25), with: None }).arrow;
            assert!(((quarter[2] - 60.0).abs() - 30.0).abs() < 1e-6, "slid along the seam: {quarter:?}");
        }
    }
}

/// A weld of `weld_type` picked in `group` with one click.
fn one_click(weld_type: &str, group: &str, click: WeldPick) -> WeldSettings {
    WeldSettings { weld_type: weld_type.into(), picks: [(group.to_owned(), vec![click])].into_iter().collect(), ..Default::default() }
}

/// `tie`'s run is along y, `long` mm of it, its middle at `middle`, its side across it.
fn along_y(tie: &Tie, middle: [f64; 3], long: f64) {
    assert!(near(tie.at(0.5), middle), "{:?}", tie.run);
    assert!(((tie.run[1][1] - tie.run[0][1]).abs() - long).abs() < 1e-6, "{:?}", tie.run);
    assert!(tie.side[1].abs() < 1e-6, "across the run: {:?}", tie.side);
}

/// The tee's 40 mm long plate on a base only 20 mm wide along it (y -10 to 10): a bead, and so the
/// arrow, runs those 20 mm, not the plate's whole edge.
fn tee_on_a_narrow_base() -> (Body, Body) {
    (cuboid([-30.0, -10.0, -5.0], [30.0, 10.0, 0.0]), tee().1)
}

/// W110: a T's stem bevelled at 45° from its root at x -4 on the base has no flush seam. Picked with
/// one click on the bevel, on its root edge or on the base plate, the symbol is tied along that
/// root; on the bevel's top edge (x 4, 8 mm up), along that edge as far as the base goes.
#[test]
fn a_bevelled_t_picked_with_one_click_slides_its_arrow_along_the_root() {
    let (base, plate) = tee_on_a_narrow_base();
    // the stem kept where z is over x + 4
    let cut = cad_values::Plane::from_normal([-4.0, 0.0, 0.0].into(), [-1.0, 0.0, 1.0]).unwrap();
    let stem = solidcraft_kernel::half_space(&plate, &cut, true).unwrap().0.unwrap();
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let root = [-4.0, 0.0, 0.0];
    let bevel = pick(None, Some([0.0, 0.0, 4.0]), Some("plate"), Some(face(&stem, [h, 0.0, -h])));
    let on_base = pick(None, Some([-10.0, 0.0, 0.0]), Some("base"), Some(face(&base, [0.0, 0.0, 1.0])));
    let foot = edge_pick(&stem, "plate", root, |p| (p.x + 4.0).abs() < 1e-6 && p.z.abs() < 1e-6);
    let top = edge_pick(&stem, "plate", [4.0, 0.0, 8.0], |p| (p.x - 4.0).abs() < 1e-6 && (p.z - 8.0).abs() < 1e-6);
    for (click, middle) in [(bevel, root), (on_base, root), (foot, root), (top, [4.0, 0.0, 8.0])] {
        let butt = WeldSettings { groove: "bevel".into(), ..one_click("butt", "groove", click) };
        along_y(&tie_of(&butt, &base, &stem).unwrap(), middle, 20.0);
    }
}

/// W110: a fillet picked with one click on the plate's foot edge (x 4 on the base's top).
#[test]
fn a_fillet_picked_on_an_edge_slides_its_arrow_along_its_bead() {
    let (base, plate) = tee_on_a_narrow_base();
    let foot = edge_pick(&plate, "plate", [4.0, 0.0, 0.0], |p| (p.x - 4.0).abs() < 1e-6 && p.z.abs() < 1e-6);
    along_y(&tie_of(&one_click("fillet", "line", foot), &base, &plate).unwrap(), [4.0, 0.0, 0.0], 20.0);
}

/// W110: tacks picked on that foot edge, their arrow on the joint they are laid in.
#[test]
fn a_tack_picked_on_an_edge_keeps_its_arrow_on_its_joint() {
    let (base, plate) = tee_on_a_narrow_base();
    let foot = edge_pick(&plate, "plate", [4.0, 0.0, 0.0], |p| (p.x - 4.0).abs() < 1e-6 && p.z.abs() < 1e-6);
    along_y(&tie_of(&one_click("tack", "line", foot), &base, &plate).unwrap(), [4.0, 0.0, 0.0], 20.0);
}

/// W110: an edge weld on two plates face to face at x 4, their tops level at z 40, picked on the
/// first's top edge there, 60 mm long: the arrow runs the 40 mm the second plate shares.
#[test]
fn an_edge_weld_picked_on_an_edge_slides_its_arrow_along_its_bead() {
    let (base, plate) = (cuboid([0.0, -30.0, 0.0], [4.0, 30.0, 40.0]), cuboid([4.0, -20.0, 0.0], [8.0, 20.0, 40.0]));
    let top = edge_pick(&base, "base", [4.0, 0.0, 40.0], |p| (p.x - 4.0).abs() < 1e-6 && (p.z - 40.0).abs() < 1e-6);
    along_y(&tie_of(&one_click("edge", "line", top), &base, &plate).unwrap(), [4.0, 0.0, 40.0], 40.0);
}

/// W555 (ui-issues-24dec 28b): a slot 15 wide in the base under the tee's plate, along y from -7.5 to 7.5: the
/// bead lies on y -20 to -7.5 and 7.5 to 20, and the arrow in the middle of one of them, 13.75 off the middle, not
/// over the slot nor at the click on the plate's face. It slides over both, 40 mm, but where the slot leaves the
/// base's top in two faces and one is picked: along that one, 12.5 mm.
#[test]
fn an_arrow_on_a_joint_over_a_slot_lands_on_a_bead() {
    let (base, plate) = tee();
    let corner = |p: Vec3| (p.x - 4.0).abs() < 1e-6 && p.z.abs() < 1e-6;
    for (half, two_tops) in [(15.0, false), (31.0, true)] {
        let slot = cuboid([-half, -7.5, -3.0], [half, 7.5, 1.0]);
        let base = solidcraft_kernel::boolean(&base, &slot, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap();
        let at = [20.0, -15.0, 0.0];
        let top = pick(None, Some(at), Some("base"), Some(base.nearest_face(at.into()).unwrap().1));
        let wall = pick(None, Some([4.0, 0.0, 20.0]), Some("plate"), Some(face(&plate, [1.0, 0.0, 0.0])));
        let by_faces = WeldSettings { picks: [("line".to_owned(), vec![wall, top])].into_iter().collect(), ..Default::default() };
        let by_edge = one_click("fillet", "line", edge_pick(&plate, "plate", [4.0, -15.0, 0.0], corner));
        for (s, long) in [(by_faces, if two_tops { 12.5 } else { 40.0 }), (by_edge, 40.0)] {
            let tie = tie_of(&s, &base, &plate).unwrap();
            let [x, y, z] = tie.resolve(&Placement::default()).arrow;
            assert!((x - 4.0).abs() < 1e-6 && (y.abs() - 13.75).abs() < 1e-6 && z.abs() < 1e-6, "two tops {two_tops}: {tie:?}");
            assert!(((tie.run[1][1] - tie.run[0][1]).abs() - long).abs() < 1e-6, "two tops {two_tops}: {tie:?}");
        }
    }
}

/// W555: two lengths of 10, 30 apart, on the tee's 40 mm joint leave its middle bare, and so does a From/To of its
/// first 10: the arrow lands in the middle of a length, 5 mm from an end, 15 off the middle.
#[test]
fn an_arrow_between_two_lengths_lands_on_one() {
    let (base, plate) = tee();
    let whole = fillet(&base, &plate, "arrow");
    let spans = Some(crate::weld::WeldSpans { count: 2, length_mm: 10.0, pitch_mm: 30.0 });
    for s in [WeldSettings { spans, ..whole.clone() }, WeldSettings { extent: Some([0.0, 10.0]), ..whole }] {
        let tie = tie_of(&s, &base, &plate).unwrap();
        let [x, y, z] = tie.resolve(&Placement::default()).arrow;
        assert!((x - 4.0).abs() < 1e-6 && (y.abs() - 15.0).abs() < 1e-6 && z.abs() < 1e-6, "{tie:?}");
    }
}

/// W555: a symbol placed by hand never moves with its beads: 30 off the tee's joint it is at the same place with the
/// whole joint welded and with its first 10 alone, where the arrow stands 15 off the middle. The arrow then slid
/// from where it stands, the offset counted from it, the symbol is still there.
#[test]
fn a_symbol_placed_by_hand_stays_when_its_beads_change() {
    let (base, plate) = tee();
    let whole = fillet(&base, &plate, "arrow");
    let part = WeldSettings { extent: Some([0.0, 10.0]), ..whole.clone() };
    let by_hand = Placement { offset: Some([0.0, 30.0, 0.0]), along: None, with: None };
    let [was, now] = [whole, part].map(|s| tie_of(&s, &base, &plate).unwrap());
    let (before, after) = (was.resolve(&by_hand), now.resolve(&by_hand));
    assert!(near(before.elbow.unwrap(), after.elbow.unwrap()) && before.ahead == 0.0, "{before:?}, {after:?}");
    assert!((after.ahead.abs() - 15.0).abs() < 1e-6 && !near(before.arrow, after.arrow), "{after:?}");
    let slid = now.resolve(&Placement { offset: Some([-after.ahead, 30.0, 0.0]), along: Some(now.rest), with: None });
    assert!(near(slid.elbow.unwrap(), before.elbow.unwrap()) && near(slid.arrow, after.arrow) && slid.ahead == 0.0, "{slid:?}");
}

/// W555: two tacks of 5 at the ends of a 20 mm joint: once they are built the arrow lands in the middle of one, 7.5
/// off the joint's middle. A From/To 30 to 50 on a path of 40 along x and 20 up y covers x 30 to 40 of the first
/// run: the arrow at 35.
#[test]
fn an_arrow_lands_on_a_bead_its_builder_told_of() {
    let (base, plate) = tee_on_a_narrow_base();
    let foot = edge_pick(&plate, "plate", [4.0, 0.0, 0.0], |p| (p.x - 4.0).abs() < 1e-6 && p.z.abs() < 1e-6);
    let size = [("l".to_owned(), 5.0), ("n".to_owned(), 2.0)].into_iter().collect();
    let tacks = WeldSettings { size, tack_mode: "count".into(), ..one_click("tack", "line", foot) };
    let told = crate::weld_build::build_weld(&tacks, &[("base", &base), ("plate", &plate)]).unwrap().notices;
    let tie = tie_of(&tacks, &base, &plate).unwrap().on_beads(&tacks, &told);
    let y = tie.resolve(&Placement::default()).arrow[1];
    assert!((y.abs() - 7.5).abs() < 1e-6, "{tie:?}, {told:?}");

    let points = vec![(0.0, [0.0; 3]), (40.0, [40.0, 0.0, 0.0]), (60.0, [40.0, 20.0, 0.0])];
    let part = WeldSettings { extent: Some([30.0, 20.0]), ..Default::default() };
    let tie = Tie::new([[0.0; 3], [40.0, 0.0, 0.0]], [0.0, 0.0, 1.0]).unwrap();
    let on = tie.on_beads(&part, &[WeldNotice::PathCourse { points }]);
    assert!(near(on.resolve(&Placement::default()).arrow, [35.0, 0.0, 0.0]), "{on:?}");
    assert_eq!(tie.on_beads(&part, &[]), tie, "nothing told: the middle");
}

/// W555: a fillet and tacks picked by the plate's side alone, clicked 30 mm up: along the 20 mm they are laid on.
#[test]
fn a_weld_picked_by_one_face_slides_its_arrow_along_its_joint() {
    let (base, plate) = tee_on_a_narrow_base();
    for kind in ["fillet", "tack"] {
        let side = pick(None, Some([4.0, 0.0, 30.0]), Some("plate"), Some(face(&plate, [1.0, 0.0, 0.0])));
        along_y(&tie_of(&one_click(kind, "line", side), &base, &plate).unwrap(), [4.0, 0.0, 0.0], 20.0);
    }
}

/// #46197: a pipe r 30 standing on a pipe r 100 along y, its bore r 25 through the wall, welded round its foot by one
/// click on the big pipe 40 mm beside it: the bead round the foot and the
/// arrow on it nearest the click, (0, 30, 100).
#[test]
fn an_arrow_of_a_pipe_on_a_pipe_picked_by_one_face_stands_on_the_foot() {
    use solidcraft_kernel::{BoolOp, boolean, cylinder};
    let z = [0.0, 0.0, 1.0];
    let run = cylinder([0.0, -150.0, 0.0].into(), [0.0, 1.0, 0.0].into(), 100.0, 300.0).unwrap();
    let branch = boolean(&cylinder([0.0; 3].into(), z.into(), 30.0, 200.0).unwrap(), &run, BoolOp::Cut).unwrap().unwrap();
    let run = boolean(&run, &cylinder([0.0; 3].into(), z.into(), 25.0, 200.0).unwrap(), BoolOp::Cut).unwrap().unwrap();
    let click = [0.0, 70.0, 100.0];
    let side = pick(None, Some(click), Some("base"), Some(run.nearest_face(click.into()).unwrap().1));
    // (outside the branch, not in the bore under it)
    let beads = crate::weld_build::build_weld(&one_click("fillet", "line", side.clone()), &[("base", &run), ("plate", &branch)]).unwrap().bodies;
    let reach = beads.iter().map(|b| b.exact_bounds().unwrap().max.y).fold(f64::NEG_INFINITY, f64::max);
    assert!(reach > 30.5, "{reach}");
    for kind in ["fillet", "tack"] {
        let at = tie_of(&one_click(kind, "line", side.clone()), &run, &branch).unwrap().resolve(&Placement::default()).arrow;
        assert!(at.iter().zip([0.0, 30.0, 100.0]).all(|(a, b)| (a - b).abs() < 0.01), "{kind}: {at:?}");
    }
}

/// W555: a rod r 10 picked with the plate it stands on: the arrow on its foot below the click, not 40 mm up its
/// side. The tee made one part, its corner picked by the two faces: along the corner, 40 mm.
#[test]
fn an_arrow_of_two_faces_with_no_straight_joint_of_two_parts_stands_in_their_corner() {
    let (base, plate) = tee();
    let rod = solidcraft_kernel::cylinder([0.0; 3].into(), [0.0, 0.0, 1.0].into(), 10.0, 60.0).unwrap();
    let up = [0.0, -10.0, 40.0];
    let side = pick(None, Some(up), Some("plate"), Some(rod.nearest_face(up.into()).unwrap().1));
    let top = pick(None, Some([0.0, -25.0, 0.0]), Some("base"), Some(face(&base, [0.0, 0.0, 1.0])));
    let round = WeldSettings { picks: [("line".to_owned(), vec![side, top])].into_iter().collect(), ..Default::default() };
    let at = tie_of(&round, &base, &rod).unwrap().resolve(&Placement::default()).arrow;
    assert!(at.iter().zip([0.0, -10.0, 0.0]).all(|(a, b)| (a - b).abs() < 0.01), "{at:?}");

    let one = solidcraft_kernel::boolean(&base, &plate, solidcraft_kernel::BoolOp::Union).unwrap().unwrap();
    let on = |p: [f64; 3]| pick(None, Some(p), Some("tee"), Some(one.nearest_face(p.into()).unwrap().1));
    let line = vec![on([20.0, 0.0, 0.0]), on([4.0, 0.0, 20.0])];
    let own = WeldSettings { picks: [("line".to_owned(), line)].into_iter().collect(), ..Default::default() };
    along_y(&weld_tie(&own, &[("tee", &one)]).unwrap().unwrap(), [4.0, 0.0, 0.0], 40.0);
}

/// W625: round a bar r 10 on its plate the arrow slides round the foot, a quarter turn from (0, -10) to (10, 0) or
/// (-10, 0). Over the tee's plate picked by its long and its short foot edge, 40 and 8 mm, it slides over both: 24 from
/// either end is (4, 4), and 4 from the ends are (0, 20) on the short edge and (4, -16) on the long one. A straight
/// joint has its run alone.
#[test]
fn an_arrow_slides_round_a_bar_and_over_every_joint_picked_w625() {
    let (base, plate) = tee();
    let rod = solidcraft_kernel::cylinder([0.0; 3].into(), [0.0, 0.0, 1.0].into(), 10.0, 60.0).unwrap();
    let up = [0.0, -10.0, 40.0];
    let side = pick(None, Some(up), Some("plate"), Some(rod.nearest_face(up.into()).unwrap().1));
    let top = pick(None, Some([0.0, -25.0, 0.0]), Some("base"), Some(face(&base, [0.0, 0.0, 1.0])));
    let round = WeldSettings { picks: [("line".to_owned(), vec![side, top])].into_iter().collect(), ..Default::default() };
    let foot = weld_course(&round, &[("base", &base), ("plate", &rod)]).expect("round the bar");
    let from = foot.nearest([0.0, -10.0, 0.0]);
    let [x, y, z] = foot.at((from + 0.25).rem_euclid(1.0));
    assert!(foot.closes() && (x.abs() - 10.0).abs() < 0.01 && y.abs() < 0.01 && z.abs() < 0.01, "{x} {y} {z}");

    let long = edge_pick(&plate, "plate", [4.0, 0.0, 0.0], |p| (p.x - 4.0).abs() < 1e-6 && p.z.abs() < 1e-6);
    let short = edge_pick(&plate, "plate", [0.0, 20.0, 0.0], |p| (p.y - 20.0).abs() < 1e-6 && p.z.abs() < 1e-6);
    let two = WeldSettings { picks: [("line".to_owned(), vec![long, short])].into_iter().collect(), ..Default::default() };
    let over = weld_course(&two, &[("base", &base), ("plate", &plate)]).expect("over both edges");
    assert!(!over.closes() && near(over.at(0.5), [4.0, 4.0, 0.0]), "{:?}", over.at(0.5));
    let mut ends = [1.0, 11.0].map(|k| over.at(k / 12.0));
    ends.sort_by(|a, b| a[0].total_cmp(&b[0]));
    assert!(near(ends[0], [0.0, 20.0, 0.0]) && near(ends[1], [4.0, -16.0, 0.0]), "{ends:?}");

    // slid onto the short edge: the arrow there, the symbol as far from it as before, in the frame of the first
    let tie = tie_of(&two, &base, &plate).unwrap();
    let slid = Placement { offset: Some([0.0, 30.0, 0.0]), along: Some(over.nearest([0.0, 20.0, 0.0])), with: None };
    let at = tie.resolve_on(&slid, Some(&over));
    let elbow = at.elbow.unwrap();
    assert!(near(at.arrow, [0.0, 20.0, 0.0]), "{at:?}");
    assert!((0..3).all(|k| (elbow[k] - at.arrow[k] - 30.0 * tie.side[k]).abs() < 1e-6), "{at:?}");
    let still = Placement { along: None, ..slid };
    assert_eq!(tie.resolve_on(&still, Some(&over)), tie.resolve(&still), "an arrow not slid stays on its tie");

    assert!(weld_course(&fillet(&base, &plate, "arrow"), &[("base", &base), ("plate", &plate)]).is_none(), "straight");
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

/// W127: a weld all around laid in lengths writes them, n × l (e), and one with a From/To has no
/// lengths; neither is continuous, so neither has the all-around circle (ISO 2553:2019 4.5.2 a).
#[test]
fn a_weld_all_around_that_is_not_continuous_has_no_circle() {
    let told = |spans: Option<crate::weld::WeldSpans>, extent: Option<[f64; 2]>| {
        let s = WeldSettings {
            weld_type: "fillet".into(),
            size: [("a".to_owned(), 3.0)].into(),
            size_by_leg: false,
            all_around: true,
            spans,
            extent,
            ..Default::default()
        };
        let symbol = s.symbol().unwrap();
        (symbol.all_round, symbol.arrow_side.and_then(|side| side.intermittent).and_then(|i| i.count))
    };
    assert_eq!(told(None, None), (true, None));
    assert_eq!(told(Some(crate::weld::WeldSpans { count: 3, length_mm: 10.0, pitch_mm: 40.0 }), None), (false, Some(3)));
    assert_eq!(told(None, Some([0.0, 20.0])), (false, None));
}

/// w530: staggered lengths are on the symbol of the weld on both sides, asked and as built: 3 of 10 at
/// 40, the other side's from 20 on. On a joint of 100 the other side has no room for its third, from 100 on: 2
/// there and 3 here, both still staggered, and so the weld list; on one of 105 its third is cut to 5, which the
/// tail says. On one side alone nothing is staggered.
#[test]
fn a_staggered_weld_s_symbol_gives_its_lengths_w530() {
    use crate::symbol_drawing::Intermittent;
    use crate::weld::WeldSpans;
    use crate::weld_build::WeldNotice;
    use crate::weld_fillet::PlacedSection;
    let mut s = WeldSettings {
        weld_type: "fillet".into(),
        size: [("a".to_owned(), 3.0)].into(),
        spans: Some(WeldSpans { count: 3, length_mm: 10.0, pitch_mm: 40.0 }),
        both_sides: true,
        staggered: true,
        ..Default::default()
    };
    let row = |other_side: bool, joint: f64| WeldNotice::Sections {
        run: [[0.0; 3], [joint, 0.0, 0.0]],
        sections: (0..3_u32)
            .map(|k| (k + 1, f64::from(k) * 40.0 + if other_side { 20.0 } else { 0.0 }))
            .filter(|(_, from)| *from < joint)
            .map(|(number, from)| {
                let along = [from, (from + 10.0).min(joint)];
                PlacedSection { number, ends: along.map(|x| [x, 0.0, 0.0]), skip: false, other_side, along }
            })
            .collect(),
    };
    let laid = Some(Intermittent { count: Some(3), pitch_mm: 40.0, staggered: true });
    for notices in [vec![], vec![row(false, 120.0), row(true, 120.0)]] {
        let symbol = s.symbol_as_built(None, &notices, 1.0).unwrap();
        for side in [symbol.arrow_side.unwrap(), symbol.other_side.unwrap()] {
            assert_eq!((side.length_mm, side.intermittent), (Some(10.0), laid));
        }
    }
    for (joint, count, tail) in [(100.0, 2, None), (105.0, 3, Some("other side's last length 5"))] {
        let notices = [row(false, joint), row(true, joint)];
        let symbol = s.symbol_as_built(None, &notices, 1.0).unwrap();
        let there = Some(Intermittent { count: Some(count), pitch_mm: 40.0, staggered: true });
        let sides = [symbol.arrow_side.unwrap(), symbol.other_side.unwrap()].map(|side| (side.length_mm, side.intermittent));
        assert_eq!(sides, [(Some(10.0), laid), (Some(10.0), there)], "{joint}");
        assert_eq!(symbol.tail.as_deref(), tail, "{joint}");
        let listed = s.as_built(&notices, 1.0);
        assert_eq!([false, true].map(|other| listed.spans_of(other).map(|row| row.count)), [Some(3), Some(u32::from(count))]);
    }
    s.both_sides = false;
    assert!(s.symbol().unwrap().arrow_side.unwrap().intermittent.is_some_and(|row| !row.staggered));
}

/// B29-3 to B29-7: the symbol gives what the builder told it built, not what was asked: a3 drawn at
/// 47 % is 1.41, a1.4; a foot not welded all round has no circle; From/To 100 from 150 on a path of
/// 200 leaves 50; five of six lengths fit; 30 + 30 + 10 is no n x l (e), but 70 in 3 lengths. A
/// symbol set by hand stays.
#[test]
fn a_symbol_gives_the_size_and_the_lengths_built() {
    use crate::symbol_drawing::Size;
    use crate::weld::WeldSpans;
    use crate::weld_build::WeldNotice;
    use crate::weld_fillet::PlacedSection;
    let fillet = |edit: &dyn Fn(&mut WeldSettings)| {
        let mut s = WeldSettings { weld_type: "fillet".into(), size: [("a".to_owned(), 3.0)].into(), size_by_leg: false, ..Default::default() };
        edit(&mut s);
        s
    };
    let shown = |s: &WeldSettings, notices: &[WeldNotice]| s.symbol_as_built(s.symbol().ok().as_ref(), notices, 1.0).unwrap();
    let plain = fillet(&|_| {});
    let reduced = [WeldNotice::SizeReduced { share: 0.47 }];
    assert_eq!(shown(&plain, &reduced).arrow_side.unwrap().size, Some(Size::Throat(1.4)));
    assert_eq!(shown(&plain, &[]).arrow_side.unwrap().size, Some(Size::Throat(3.0)));
    let words = plain.notices_in_words(&reduced);
    assert!(matches!(&words[..], [w] if w.contains("a 3.00 mm") && w.contains("a 1.41 mm") && w.contains("symbol editor")), "{words:?}");
    // the size drawn as a value, by the same words (w868): 0.47 x 3 = 1.41
    let fits = plain.sizes_that_fit(&reduced);
    assert!(matches!(&fits[..], [(w, fit)] if *w == words[0] && fit.key == "a" && (fit.fits - 1.41).abs() < 1e-9), "{fits:?}");
    assert!(plain.sizes_that_fit(&[]).is_empty());
    let at = |s: &WeldSettings, fits: &[crate::weld_build::SizeFit], unit| s.at_fits(fits, [std::f64::consts::SQRT_2; 2], unit).map(|s| s.size["a"]);
    assert_eq!(at(&plain, &fits.iter().map(|(_, fit)| *fit).collect::<Vec<_>>(), 1.0), Some(1.41));
    // a leg of 3.0 that fits is a throat of 3 / 1.41421 = 2.1213: 2.12; in inches 0.083516, so 0.0835 x 25.4 = 2.1209
    let leg = [WeldNotice::JointsTooNarrow { count: 1, fits: Some(3.0) }.fit().unwrap()];
    assert_eq!(at(&plain, &leg, 1.0), Some(2.12));
    assert!((at(&plain, &leg, 25.4).unwrap() - 2.1209).abs() < 1e-9);
    // a leg of 4.5 is a throat of 3.18: the 3 asked fits, nothing changes
    assert_eq!(at(&plain, &[WeldNotice::JointsTooNarrow { count: 1, fits: Some(4.5) }.fit().unwrap()], 1.0), None);
    let mut by_hand = plain.symbol().unwrap();
    by_hand.arrow_side.as_mut().unwrap().size = Some(Size::Throat(2.0));
    assert_eq!(plain.symbol_as_built(Some(&by_hand), &reduced, 1.0), Some(by_hand.clone()));

    let around = fillet(&|s| s.all_around = true);
    assert!(shown(&around, &[]).all_round);
    assert!(!shown(&around, &[WeldNotice::AroundNotBuilt { why: String::new() }]).all_round);
    // W474: a side left out, by either builder; a ring told only that it has no ends keeps its circle
    let open = format!("{}, it stops at 2 place(s)", crate::weld_build::curved::STAYS_OPEN);
    assert!(!shown(&around, &[WeldNotice::AroundSidesFlush { sides: 1 }]).all_round);
    assert!(!shown(&around, &[WeldNotice::Curved(open)]).all_round);
    assert!(shown(&around, &[WeldNotice::Curved("This weld runs all the way round: it has no ends to taper or round.".into())]).all_round);

    let part = fillet(&|s| s.extent = Some([150.0, 100.0]));
    assert_eq!(shown(&part, &[]).arrow_side.unwrap().length_mm, Some(100.0));
    assert_eq!(shown(&part, &[WeldNotice::ExtentPastEnd { length: 200.0 }]).arrow_side.unwrap().length_mm, Some(50.0));
    let whole = fillet(&|s| s.extent = Some([0.0, 200.0]));
    assert_eq!(shown(&whole, &[WeldNotice::PathLength { length: 200.0 }]).arrow_side.unwrap().length_mm, None, "all of the joint");

    let row = |along: &[[f64; 2]]| WeldNotice::Sections {
        run: [[0.0; 3], [200.0, 0.0, 0.0]],
        sections: (1..)
            .zip(along)
            .map(|(number, &along)| PlacedSection { number, ends: along.map(|x| [x, 0.0, 0.0]), skip: false, other_side: false, along })
            .collect(),
    };
    let six = fillet(&|s| s.spans = Some(WeldSpans { count: 6, length_mm: 30.0, pitch_mm: 40.0 }));
    let side = shown(&six, &[row(&[[0.0, 30.0], [40.0, 70.0], [80.0, 110.0], [120.0, 150.0], [160.0, 190.0]])]).arrow_side.unwrap();
    assert_eq!((side.length_mm, side.intermittent.unwrap().count, side.intermittent.unwrap().pitch_mm), (Some(30.0), Some(5), 40.0));
    let uneven = shown(&six, &[row(&[[0.0, 30.0], [80.0, 110.0], [120.0, 130.0]])]);
    let side = uneven.arrow_side.unwrap();
    assert_eq!((side.length_mm, side.intermittent), (Some(70.0), None));
    assert_eq!(uneven.tail.as_deref(), Some("in 3 lengths"));
    // W478: continuous in front, 3 of 30 at 40 behind. Laid so, then 30 + 10 of them, then one of them.
    let behind = |along: &[[f64; 2]]| match row(along) {
        WeldNotice::Sections { run, sections } => {
            WeldNotice::Sections { run, sections: sections.into_iter().map(|l| PlacedSection { other_side: true, ..l }).collect() }
        }
        notice => notice,
    };
    let own = fillet(&|s| {
        s.both_sides = true;
        let spans = Some(Some(WeldSpans { count: 3, length_mm: 30.0, pitch_mm: 40.0 }));
        s.other_side = Some(crate::weld::WeldOtherSide { spans, ..crate::weld::WeldOtherSide::of(s) });
    });
    for (along, length, count, tail) in [
        (&[[0.0, 30.0], [40.0, 70.0], [80.0, 110.0]][..], 30.0, Some(3), None),
        (&[[0.0, 30.0], [40.0, 50.0]][..], 40.0, None, Some("other side in 2 lengths")),
        (&[[0.0, 30.0]][..], 30.0, None, None),
    ] {
        let symbol = shown(&own, &[behind(along)]);
        let (front, back) = (symbol.arrow_side.unwrap(), symbol.other_side.unwrap());
        assert_eq!((front.length_mm, front.intermittent), (None, None), "{along:?}");
        assert_eq!((back.length_mm, back.intermittent.and_then(|row| row.count)), (Some(length), count), "{along:?}");
        assert_eq!(symbol.tail.as_deref(), tail, "{along:?}");
    }
    assert_eq!(shown(&own, &[WeldNotice::SpansNotShown]).other_side.unwrap().length_mm, None, "built whole");
    let one = fillet(&|s| s.spans = Some(WeldSpans { count: 1, length_mm: 50.0, pitch_mm: 60.0 }));
    assert_eq!(shown(&one, &[]).arrow_side.unwrap().length_mm, Some(50.0));
}

/// W533: each sign gives its own side's built size, and so do the settings the weld list reads. a5 at half of it is
/// 2.5, at four fifths 4; a weld of its own behind, z6 with its legs held to 3, is z3. A staggered weld's
/// signs give its lengths too (w530).
#[test]
fn each_sign_gives_its_own_side_s_built_size_w533() {
    use crate::symbol_drawing::Size;
    use crate::weld::{WeldOtherSide, WeldSpans};
    use crate::weld_build::WeldNotice;
    let both =
        WeldSettings { weld_type: "fillet".into(), size: [("a".to_owned(), 5.0)].into(), size_by_leg: false, both_sides: true, ..Default::default() };
    let smaller = |share: f64| vec![WeldNotice::SizeReduced { share }];
    let told = |arrow: Vec<WeldNotice>, other: Vec<WeldNotice>| {
        let mut all: Vec<WeldNotice> = arrow.iter().chain(&other).cloned().collect();
        all.push(WeldNotice::SideSizes { arrow, other });
        all
    };
    let signs = |s: &WeldSettings, notices: &[WeldNotice]| {
        let symbol = s.symbol_as_built(s.symbol().ok().as_ref(), notices, 1.0).unwrap();
        [symbol.arrow_side, symbol.other_side].map(|side| side.unwrap().size.unwrap())
    };
    let throats = |a: f64, b: f64| [Size::Throat(a), Size::Throat(b)];
    assert_eq!(signs(&both, &told(Vec::new(), smaller(0.5))), throats(5.0, 2.5));
    assert_eq!(signs(&both, &told(smaller(0.5), Vec::new())), throats(2.5, 5.0));
    assert_eq!(signs(&both, &told(smaller(0.8), smaller(0.5))), throats(4.0, 2.5));
    assert_eq!(signs(&both, &told(smaller(0.5), smaller(0.5))), throats(2.5, 2.5));
    // one joint smaller behind, another on both sides: the smallest of each side
    let two = [told(Vec::new(), smaller(0.5)), told(smaller(0.8), smaller(0.8))].concat();
    assert_eq!(signs(&both, &two), throats(4.0, 2.5));
    let listed = both.as_built(&told(Vec::new(), smaller(0.5)), 1.0);
    assert_eq!((listed.size["a"], listed.other_side.unwrap().size["a"], both.size["a"]), (5.0, 2.5, 5.0));

    let row = WeldSettings { staggered: true, spans: Some(WeldSpans { count: 3, length_mm: 30.0, pitch_mm: 80.0 }), ..both.clone() };
    let symbol = row.symbol_as_built(None, &told(Vec::new(), smaller(0.5)), 1.0).unwrap();
    let back = symbol.other_side.unwrap();
    assert_eq!((back.size, back.length_mm, symbol.arrow_side.unwrap().length_mm), (Some(Size::Throat(2.5)), Some(30.0), Some(30.0)));

    let behind = WeldOtherSide { size_by_leg: true, size: [("z".to_owned(), 6.0)].into(), ..WeldOtherSide::of(&both) };
    let own = WeldSettings { other_side: Some(behind), ..both };
    let held = || vec![WeldNotice::LegCapped { part: "web".into(), rising: false, asked: 6.0, legs: 3.0 }];
    assert_eq!(signs(&own, &told(Vec::new(), held())), [Size::Throat(5.0), Size::Leg(3.0)]);
    assert_eq!(signs(&own, &told(smaller(0.5), held())), [Size::Throat(2.5), Size::Leg(3.0)]);
    let words = own.notices_in_words(&told(Vec::new(), held()));
    let [one] = &words[..] else { panic!("told once: {words:?}") };
    assert!(one.starts_with("On the other side: ") && one.contains("Size asked: z 6.00 mm; drawn: z 3.00 mm."), "{one}");
}

/// A penetration cut to fit is in the symbol as built (AlexanderMech, 22 Dec): a5 s25 between plates of 12 is
/// built 17.9 deep, s17.9 a5; where none fits, a5 alone; on the other side's own weld its sign alone. The
/// notice names both, once for two sides, and where the symbol is changed; the settings keep the 25.
#[test]
fn a_symbol_gives_the_penetration_built_w490() {
    use crate::symbol_drawing::Size;
    use crate::weld::WeldOtherSide;
    use crate::weld_build::WeldNotice;
    let size = |s: f64| -> std::collections::BTreeMap<String, f64> { [("a".to_owned(), 5.0), ("s".to_owned(), s)].into() };
    let deep = WeldSettings { weld_type: "fillet".into(), size: size(25.0), size_by_leg: false, ..Default::default() };
    let held = |built| vec![WeldNotice::PenetrationHeld { asked: 25.0, built, part: "web".into() }; 2];
    let signs = |s: &WeldSettings, notices: &[WeldNotice]| {
        let symbol = s.symbol_as_built(s.symbol().ok().as_ref(), notices, 1.0).unwrap();
        [symbol.arrow_side, symbol.other_side].map(|side| side.and_then(|side| side.size))
    };
    let total = |total_mm: f64| Some(Size::DeepPenetrationThroat { total_mm, nominal_mm: 5.0 });
    assert_eq!(signs(&deep, &[]), [total(25.0), None]);
    assert_eq!(signs(&deep, &held(Some(17.9))), [total(17.9), None]);
    assert_eq!(signs(&deep, &held(None)), [Some(Size::Throat(5.0)), None]);
    let other = WeldOtherSide::of(&deep);
    let own = WeldSettings { size: size(8.0), both_sides: true, other_side: Some(other), ..deep.clone() };
    assert_eq!(signs(&own, &held(Some(17.9))), [total(8.0), total(17.9)]);
    let told = deep.notices_in_words(&held(Some(17.9)));
    assert!(matches!(&told[..], [one] if ["25.00 mm", "17.90 mm", "symbol editor"].iter().all(|word| one.contains(word))), "{told:?}");
    assert_eq!(deep.size["s"], 25.0);
}

/// B29-U1: a weld of its own on the other side. Behind an 8 mm web standing on a plate, touching it, a
/// fillet or tacks can be laid; no groove is open there and no plates end flush. A V asked there
/// all the same leaves the arrow side's sign alone, and is told in plain words. Tacks 5 long at pitch 40
/// (35 between them) have no sign: the tail names their side.
#[test]
fn the_other_side_s_own_weld_is_offered_and_drawn_only_where_it_is_built_w455() {
    use crate::weld::WeldOtherSide;
    use crate::weld_build::{build_weld, other_side_types};
    let (base, plate) = tee();
    let parts = [("base", &base), ("plate", &plate)];
    // the web's foot edge at x 4, clicked
    let at = [4.0, 0.0, 0.0];
    let index = plate.nearest_edge(at.into(), 1e-3).unwrap().unwrap().0;
    let foot: std::collections::BTreeMap<String, Vec<WeldPick>> =
        [("line".to_owned(), vec![WeldPick { edge: Some(at), ..pick(None, None, Some("plate"), Some(index)) }])].into();
    let with = |weld_type: &str, size: &[(&str, f64)]| {
        let size = size.iter().map(|(key, v)| ((*key).to_owned(), *v)).collect();
        let arrow = WeldSettings { size: [("a".to_owned(), 3.0)].into(), both_sides: true, picks: foot.clone(), ..WeldSettings::default() };
        let other = WeldOtherSide { weld_type: weld_type.into(), groove: "v".into(), size, ..WeldOtherSide::of(&arrow) };
        WeldSettings { other_side: Some(other), ..arrow }
    };
    let signs = |s: &WeldSettings, notices: &[crate::weld_build::WeldNotice]| {
        let symbol = s.symbol_as_built(None, notices, 1.0).unwrap();
        (symbol.arrow_side.is_some(), symbol.other_side.is_some(), symbol.tail)
    };

    let own = with("fillet", &[("a", 2.0)]);
    assert_eq!(other_side_types(&own, &parts), Some(vec!["fillet", "tack"]));
    assert_eq!(other_side_types(&fillet(&base, &plate, "arrow"), &parts), None, "no weld of its own there");
    let built = build_weld(&own, &parts).unwrap();
    assert_eq!((built.bodies.len(), signs(&own, &built.notices)), (2, (true, true, None)));

    for (weld_type, size) in [("butt", vec![("h", 1.0)]), ("stud", vec![("d", 8.0)]), ("seam", vec![("w", 5.0)])] {
        let own = with(weld_type, &size);
        let built = build_weld(&own, &parts).unwrap();
        assert_eq!((built.bodies.len(), signs(&own, &built.notices)), (1, (true, false, None)), "{weld_type}: {:?}", built.notices);
        let said = own.notices_in_words(&built.notices).join(" ");
        assert!(said.contains("The symbol shows the arrow side only."), "{weld_type}: {said}");
        assert!(!said.contains('`') && !said.contains("::") && !said.contains("joint 0"), "{weld_type}: {said}");
    }

    let tacks = with("tack", &[("l", 5.0), ("e", 40.0)]);
    let built = build_weld(&tacks, &parts).unwrap();
    let behind = built.bodies.iter().filter(|b| b.exact_bounds().unwrap().max.x < 0.0).count();
    assert!(behind > 0 && behind + 1 == built.bodies.len(), "every tack behind the web: {behind} of {}", built.bodies.len());
    assert_eq!(signs(&tacks, &built.notices), (true, false, Some("other side: tack 5 (35)".to_owned())));
}

/// W51: a backing run is welded before the groove unless the weld says after; ISO's sign is the same
/// (ISO 2553:2019 Table 3 No. 5 a and b), so its tail names a back run; AWS's lines tell the order.
#[test]
fn a_back_run_after_the_groove_is_named_in_iso_s_tail_w51() {
    let tail = |after: bool, root: &str, standard: &str| {
        let s = WeldSettings {
            weld_type: "butt".into(),
            size: [("h".to_owned(), 1.0)].into(),
            root: root.into(),
            symbol_standard: standard.into(),
            process: Some("135".into()),
            back_run_after: after,
            ..Default::default()
        };
        s.symbol().unwrap().tail.unwrap()
    };
    // (JIS Z 3021:2016 Table A.3A names either)
    assert_eq!(tail(false, "backing_run", "jis_z_3021_2016"), "135/backing run");
    assert_eq!(tail(true, "backing_run", "jis_z_3021_2016"), "135/back run");
    assert_eq!(tail(false, "backing_run", "iso2553_2019_a"), "135");
    assert_eq!(tail(true, "backing_run", "iso2553_2019_a"), "135/back run");
    assert_eq!(tail(true, "backing_run", "aws_a2_4_2020"), "135");
    assert_eq!(tail(true, "as_welded", "iso2553_2019_a"), "135", "no run to name");
    // saved only when it is after
    assert!(serde_json::to_value(WeldSettings::default()).unwrap().get("back_run_after").is_none());
}

/// W51: what the view and the panel draw of a V with its back run, in every standard: the convention is the weld's
/// own ([`WeldSettings::convention`]), and what a standard writes itself comes between `shown` and the drawing (GOST's
/// text, which leaves the run to the weld's code). AWS alone takes two lines. By its name alone GB/T has no
/// letter for a strip and so no sign, and an unknown standard has no symbol.
#[test]
fn every_standard_draws_a_groove_and_its_back_run_from_the_weld_w51() {
    use crate::symbol_drawing::{Convention, Result, Style, draw_operations};
    let drawn = |standard: &str, root: &str, by_name: bool| {
        let s = WeldSettings {
            weld_type: "butt".into(),
            groove: "v".into(),
            size: [("h".to_owned(), 1.0)].into(),
            root: root.into(),
            symbol_standard: standard.into(),
            process: Some("135".into()),
            joint_standard: Some("5264-80".into()),
            weld_code: Some("С17".into()),
            back_run_after: true,
            ..Default::default()
        };
        let convention = if by_name { Convention::named(standard)? } else { s.convention()? };
        let note = s.written(s.symbol()?.shown(convention, 1.0), &[], 1.0)?;
        let lines = note.operations(convention, s.back_run_after);
        let measure = |text: &str, height: f64| text.chars().count() as f64 * height * 0.6;
        let away = cad_values::Vec2::new(1.0, 1.0);
        let d = draw_operations(&lines, convention, Style::default(), &[], away, |v| Ok((v.to_string(), v)), measure)?;
        // (the place kept for a finishing letter is empty)
        let said: Vec<String> = d.text.into_iter().map(|t| t.text).filter(|text| !text.is_empty()).collect();
        Result::Ok((lines.len(), said.join(" | ")))
    };
    let all = [
        ("iso2553_2019_a", 1, "135/back run"),
        ("iso2553_2019_b", 1, "135/back run"),
        ("aws_a2_4_2020", 2, "135"),
        ("jis_z_3021_2016", 1, "135/back run"),
        ("gb_t_324_2008", 1, "135/back run"),
        ("gost_2_312_72", 1, "ГОСТ 5264-80-С17"),
    ];
    assert_eq!(all.map(|(name, ..)| name), crate::symbol_standard::NAMES, "one for each standard");
    for (name, lines, said) in all {
        assert_eq!(drawn(name, "backing_run", false), Ok((lines, said.to_owned())), "{name}");
    }
    assert_eq!(drawn("gb_t_324_2008", "backing_permanent", false), Ok((1, "M | 135".to_owned())));
    assert!(drawn("gb_t_324_2008", "backing_permanent", true).is_err());
    assert!(drawn("gb_t_324_2030", "backing_run", false).is_err());
}

/// W51: a T's bevel with a fillet a 5 over it says both on its one side; AWS writes the fillet's leg,
/// 5√2 = 7.07, 7.1 to a tenth (A2.4:2012 Annex F5). A symbol saved without the fillet is no other
/// symbol set by hand, so the weld's own shows.
#[test]
fn a_groove_with_an_added_fillet_says_both_w51() {
    use crate::symbol_drawing::{Convention, Kind, Size};
    let mut s = WeldSettings {
        weld_type: "butt".into(),
        groove: "bevel".into(),
        size: [("a".to_owned(), 5.0)].into(),
        add_fillet: true,
        ..Default::default()
    };
    let side = s.symbol().unwrap().arrow_side.unwrap();
    assert_eq!((side.kind, side.size, side.fillet), (Kind::SingleBevelButt, None, Some(Size::Throat(5.0))));
    assert_eq!(s.symbol().unwrap().shown(Convention::AwsA2_4_2020, 1.0).arrow_side.unwrap().fillet, Some(Size::Leg(7.1)));
    // welded on both sides, each has its fillet (w876b); its sign says it, not the tail too (w876e)
    let both = WeldSettings { both_sides: true, ..s.clone() }.symbol().unwrap();
    for one in [&both.arrow_side, &both.other_side] {
        assert_eq!(one.as_ref().unwrap().fillet, Some(Size::Throat(5.0)));
    }
    assert!([&both.tail, &s.symbol().unwrap().tail].into_iter().flatten().all(|tail| !tail.contains("fillet")));
    let mut before = s.symbol().unwrap();
    before.arrow_side.as_mut().unwrap().fillet = None;
    assert_eq!(s.symbol_as_built(Some(&before), &[], 1.0), s.symbol().ok());
    s.add_fillet = false;
    assert_eq!(s.symbol().unwrap(), before);
}

/// B29-9, B29-10: AWS A2.4:2012 writes a fillet's leg, the throat times √2 (Annex F5: a5 is 7.07, 7.1
/// to a tenth), and its lengths as length-pitch with no count (8.4.2). In an inch design the
/// numbers are inches: 5.08 mm is 0.2; an angle stays degrees; a tack's lengths are its tail's words.
#[test]
fn a_symbol_is_written_as_its_standard_and_in_the_design_s_unit() {
    use crate::symbol_drawing::{Convention, Size};
    let s = WeldSettings {
        weld_type: "fillet".into(),
        size: [("a".to_owned(), 5.0)].into(),
        size_by_leg: false,
        spans: Some(crate::weld::WeldSpans { count: 5, length_mm: 30.0, pitch_mm: 40.0 }),
        ..Default::default()
    };
    let side = s.symbol().unwrap().shown(Convention::AwsA2_4_2020, 1.0).arrow_side.unwrap();
    let row = side.intermittent.unwrap();
    assert_eq!((side.size, side.length_mm, row.count, row.pitch_mm), (Some(Size::Leg(7.1)), Some(30.0), None, 40.0));
    let iso = s.symbol().unwrap();
    assert_eq!(iso.shown(Convention::Iso2553_2019B, 1.0), iso, "ISO writes the throat and the count");

    let leg = WeldSettings { size: [("z".to_owned(), 5.08)].into(), size_by_leg: true, spans: None, ..s };
    let inch = leg.symbol().unwrap().shown(Convention::Iso2553_2019B, 25.4).arrow_side.unwrap();
    assert!(matches!(inch.size, Some(Size::Leg(z)) if (z - 0.2).abs() < 1e-12), "{:?}", inch.size);
    let mut groove = WeldSettings { weld_type: "butt".into(), groove: "v".into(), size: Default::default(), ..Default::default() }.symbol().unwrap();
    groove.mark_groove(Some(2.54), [Some(60.0), None]);
    let side = groove.shown(Convention::Iso2553_2019B, 25.4).arrow_side.unwrap();
    assert!((side.gap_mm.unwrap() - 0.1).abs() < 1e-12 && side.angle_deg == Some(60.0), "{side:?}");

    let tack = WeldSettings {
        weld_type: "tack".into(),
        tack_mode: "pitch".into(),
        size: [("l".to_owned(), 12.7), ("e".to_owned(), 38.1)].into(),
        ..Default::default()
    };
    let saved = tack.symbol().unwrap();
    assert!(saved.tail.as_deref().is_some_and(|t| t.ends_with("tack 12.7 (25.4)")), "saved in mm: {:?}", saved.tail);
    let drawn = tack.symbol_as_built(Some(&saved), &[], 25.4).unwrap();
    assert!(drawn.tail.as_deref().is_some_and(|t| t.ends_with("tack 0.5 (1)")), "{:?}", drawn.tail);
}

/// What the symbol of a weld of `settings` (as a design file has them) says as it is drawn in `standard` in a design whose
/// length unit is `unit` mm: each side's sign with its lettering left, right, inside and outside of it, then ISO
/// system A's dashed line, the circle, the flag and the tail.
fn said(settings: &str, standard: &str, unit: f64) -> std::result::Result<String, String> {
    use crate::symbol_drawing::{Invalid, Side, Style, TextRole};
    use solidcraft_geom::paper::Item;
    let mut s: WeldSettings = serde_json::from_str(settings).map_err(|e| e.to_string())?;
    s.symbol_standard = standard.into();
    s.validate()?;
    let own = s.symbol_in_view(None, &[], || [None; 2], unit).ok_or("no symbol")?;
    let symbol = s.symbol_set_by_hand(own);
    let number = |v: f64| {
        let v = (v * 1000.0).round() / 1000.0;
        Ok::<_, Invalid>((v.to_string(), v))
    };
    let wide = |text: &str, high: f64| text.chars().count() as f64 * high * 0.6;
    let c = s.convention().map_err(|e| e.to_string())?;
    let drawn = symbol.shown(c, unit).draw(c, Style::default(), number, wide).map_err(|e| e.to_string())?;
    let mut out: Vec<String> = Vec::new();
    for (name, side, sign) in [("arrow", Side::Arrow, &symbol.arrow_side), ("other", Side::Other, &symbol.other_side)] {
        let Some(sign) = sign else { continue };
        let mut words = vec![name.to_owned(), sign.kind.name().to_owned()];
        for role in [TextRole::Size(side), TextRole::Length(side), TextRole::Gap(side), TextRole::Angle(side)] {
            words.extend(drawn.text.iter().filter(|t| t.role == role).map(|t| t.text.clone()));
        }
        out.push(words.join(" "));
    }
    if drawn.items.iter().any(|item| matches!(item, Item::Stroke { pattern: Some(_), .. })) {
        out.push("dashed".into());
    }
    if symbol.all_round {
        out.push("all around".into());
    }
    if symbol.field {
        out.push("field".into());
    }
    out.extend(drawn.text.iter().filter(|t| t.role == TextRole::Tail).map(|t| format!("tail {}", t.text)));
    Ok(out.join("; "))
}

/// Where [`said`] says something else than wanted: `iso` and `aws` are the signs in the two, `dashed` whether ISO system A
/// has its dashed line, `rest` what follows in all three (circle, flag, tail).
fn wrongly_said(settings: &str, iso: &str, aws: &str, dashed: bool, rest: &str, unit: f64) -> Vec<String> {
    let mut wrong = Vec::new();
    for (standard, signs, dashed) in [("iso2553_2019_a", iso, dashed), ("iso2553_2019_b", iso, false), ("aws_a2_4_2020", aws, false)] {
        let parts = [signs, if dashed { "dashed" } else { "" }, rest];
        let want = parts.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("; ");
        let got = said(settings, standard, unit).unwrap_or_else(|why| format!("refused: {why}"));
        if got != want {
            wrong.push(format!("{standard} {settings}\n    says  {got}\n    wants {want}"));
        }
    }
    wrong
}

/// W575: every weld type with its options, one row each in ISO 2553:2019 system A, system B and AWS A2.4:2012.
/// Left of the sign: a fillet's a or z with its letter, s before a (5.5), AWS the bare leg (8.2.1; a throat times √2,
/// Annex F5, to a tenth); every other size with no letter (5.2, 5.8 to 5.12). Right of it: a length, or n × l (e) with
/// e the clear space (5.3.2), AWS l-p with p centre to centre (8.4.2, 12.4.2, 13.7.2). Spots and overlay have no lengths
/// (5.8, f089). The dashed line is left out where both sides are alike and at spots and seams between the
/// sheets (4.7.1A); a tail alone has none.
#[test]
fn every_weld_type_says_its_numbers_in_iso_a_b_and_aws_w575() {
    let rows: &[(&str, &str, &str, bool, &str)] = &[
        // fillets: 5 √2 = 7.07, 3 √2 = 4.24, 4 √2 = 5.66; z6 with penetration has the throat 6 / √2 = 4.243, written
        // to a tenth as every size worked out (W554)
        (r#"{"size":{"a":5}}"#, "arrow fillet a5", "arrow fillet 7.1", true, ""),
        (r#"{"size":{"z":6},"size_by_leg":true}"#, "arrow fillet z6", "arrow fillet 6", true, ""),
        (r#"{"size":{"a":5,"s":8}}"#, "arrow fillet s8 a5", "arrow fillet 7.1", true, ""),
        (r#"{"size":{"z":6,"s":8},"size_by_leg":true}"#, "arrow fillet s8 a4.2", "arrow fillet 6", true, ""),
        (r#"{"side":"other"}"#, "other fillet a3", "other fillet 4.2", true, ""),
        (r#"{"spans":{"count":5,"length_mm":30,"pitch_mm":40}}"#, "arrow fillet a3 5×30 (10)", "arrow fillet 4.2 30-40", true, ""),
        (r#"{"spans":{"count":1,"length_mm":25,"pitch_mm":50}}"#, "arrow fillet a3 25", "arrow fillet 4.2 25", true, ""),
        (r#"{"extent":[10,60]}"#, "arrow fillet a3 60", "arrow fillet 4.2 60", true, ""),
        (r#"{"size":{"a":4},"both_sides":true}"#, "arrow fillet a4; other fillet a4", "arrow fillet 5.7; other fillet 5.7", false, ""),
        (
            r#"{"both_sides":true,"spans":{"count":3,"length_mm":20,"pitch_mm":50}}"#,
            "arrow fillet a3 3×20 (30); other fillet a3 3×20 (30)",
            "arrow fillet 4.2 20-50; other fillet 4.2 20-50",
            false,
            "",
        ),
        (
            r#"{"size":{"a":4},"both_sides":true,"other_side":{"weld_type":"fillet","size":{"z":7},"size_by_leg":true}}"#,
            "arrow fillet a4; other fillet z7",
            "arrow fillet 5.7; other fillet 7",
            true,
            "",
        ),
        (r#"{"all_around":true,"field_weld":true}"#, "arrow fillet a3", "arrow fillet 4.2", true, "all around; field"),
        (
            r#"{"process":"135","quality":"ISO 5817-C","position":"PB","filler":"G 3Si1","wps":"12","tail_text":"grind"}"#,
            "arrow fillet a3",
            "arrow fillet 4.2",
            true,
            "tail 135/ISO 5817-C/PB/G 3Si1/WPS 12/grind",
        ),
        // grooves: the penetration bare in ISO (5.4.1), in brackets in AWS (7.2); each side its own (5.4.2)
        (
            r#"{"weld_type":"butt","size":{"h":1},"spans":{"count":3,"length_mm":50,"pitch_mm":80}}"#,
            "arrow single-V butt 3×50 (30)",
            "arrow single-V butt 50-80",
            true,
            "",
        ),
        (
            r#"{"weld_type":"butt","size":{"h":1},"root":"backing_run"}"#,
            "arrow single-V butt; other backing run",
            "arrow single-V butt; other backing run",
            true,
            "",
        ),
        (
            r#"{"weld_type":"butt","size":{"h":1},"root":"backing_run","side":"other"}"#,
            "arrow backing run; other single-V butt",
            "arrow backing run; other single-V butt",
            true,
            "",
        ),
        (
            r#"{"weld_type":"butt","size":{"h":1},"root":"backing_permanent"}"#,
            "arrow single-V butt; other backing strip",
            "arrow single-V butt; other backing strip",
            true,
            "",
        ),
        (
            r#"{"weld_type":"butt","penetration":"partial","size":{"h":1,"s":6},"both_sides":true,
                "other_side":{"weld_type":"butt","penetration":"partial","size":{"h":1,"s":3}}}"#,
            "arrow single-V butt 6; other single-V butt 3",
            "arrow single-V butt (6); other single-V butt (3)",
            true,
            "",
        ),
        (
            r#"{"weld_type":"butt","groove":"bevel","size":{"h":1},"both_sides":true,"other_side":{"weld_type":"fillet","size":{"a":4}}}"#,
            "arrow single-bevel butt; other fillet a4",
            "arrow single-bevel butt; other fillet 5.7",
            true,
            "",
        ),
        // on a sketch: the root gap inside the sign, on one side alone (6.2), the included angle outside it on
        // both (6.3); a U's flanks of 10 degrees open 20 (ISO 9692-1:2004)
        (
            r#"{"weld_type":"butt","size":{"t":10},"root_gap":2.5,"angle":60,"path":{"sketch":1,"curves":["c1"]}}"#,
            "arrow single-V butt 2.5 60°",
            "arrow single-V butt 2.5 60°",
            true,
            "",
        ),
        (
            r#"{"weld_type":"butt","groove":"x","size":{"t":20},"root_gap":2.5,"angle":60,"path":{"sketch":1,"curves":["c1"]}}"#,
            "arrow single-V butt 2.5 60°; other single-V butt 60°",
            "arrow single-V butt 2.5 60°; other single-V butt 60°",
            false,
            "",
        ),
        (
            r#"{"weld_type":"butt","groove":"u","size":{"t":20},"root_gap":2,"angle":10,"path":{"sketch":1,"curves":["c1"]}}"#,
            "arrow single-U butt 2 20°",
            "arrow single-U butt 2 20°",
            true,
            "",
        ),
        // an edge weld's thickness of weld metal, never its width (5.10; AWS 13.2)
        (r#"{"weld_type":"edge","size":{"w":4}}"#, "arrow edge", "arrow edge", true, ""),
        (r#"{"weld_type":"edge","size":{"w":4,"s":2}}"#, "arrow edge 2", "arrow edge 2", true, ""),
        (r#"{"weld_type":"edge","size":{}}"#, "arrow edge", "arrow edge", true, ""),
        (
            r#"{"weld_type":"edge","size":{"w":4,"s":2},"spans":{"count":4,"length_mm":20,"pitch_mm":40}}"#,
            "arrow edge 2 4×20 (20)",
            "arrow edge 2 20-40",
            true,
            "",
        ),
        // a plug's depth of filling (5.6, 5.7; none: filled), slots in a row n × l (e) (Table 6 No. 4.3)
        (r#"{"weld_type":"plug","size":{}}"#, "arrow plug", "arrow plug", true, ""),
        (r#"{"weld_type":"plug","penetration":"partial","size":{"s":5}}"#, "arrow plug 5", "arrow plug 5", true, ""),
        (
            r#"{"weld_type":"plug","size":{},"spans":{"count":3,"length_mm":20,"pitch_mm":50}}"#,
            "arrow plug 3×20 (30)",
            "arrow plug 20-50 (3)",
            true,
            "",
        ),
        (r#"{"weld_type":"spot","size":{"d":5}}"#, "arrow resistance spot 5", "arrow resistance spot 5", false, ""),
        (r#"{"weld_type":"spot","size":{"d":5},"process":"21"}"#, "arrow resistance spot 5", "arrow resistance spot 5", false, "tail 21"),
        (r#"{"weld_type":"spot","size":{"d":5},"process":"52"}"#, "arrow spot 5", "arrow spot 5", true, "tail 52"),
        (r#"{"weld_type":"spot","size":{"d":5},"side":"other","process":"52"}"#, "other spot 5", "other spot 5", true, "tail 52"),
        // a row labelled once is n (e), e centre to centre (5.8); in AWS the pitch, and the number in brackets (11.3, 11.4.1)
        (
            r#"{"weld_type":"spot","size":{"d":5},"spots_grouped":true,"picks":{"point":[{"point":[0,0,0]},{"point":[25,0,0]},
                {"point":[50,0,0]},{"point":[75,0,0]},{"point":[100,0,0]}]}}"#,
            "arrow resistance spot 5 5 (25)",
            "arrow resistance spot 5 25 (5)",
            false,
            "",
        ),
        (r#"{"weld_type":"seam","size":{"w":4}}"#, "arrow resistance seam 4", "arrow resistance seam 4", false, ""),
        (r#"{"weld_type":"seam","size":{"w":4},"process":"15"}"#, "arrow seam 4", "arrow seam 4", true, "tail 15"),
        (
            r#"{"weld_type":"seam","size":{"w":4},"spans":{"count":3,"length_mm":40,"pitch_mm":100}}"#,
            "arrow resistance seam 4 3×40 (60)",
            "arrow resistance seam 4 40-100 (3)",
            false,
            "",
        ),
        (r#"{"weld_type":"seam","size":{"w":4},"extent":[0,30]}"#, "arrow resistance seam 4 30", "arrow resistance seam 4 30", false, ""),
        (r#"{"weld_type":"stud","size":{"d":8}}"#, "arrow stud 8", "arrow stud 8", true, ""),
        (r#"{"weld_type":"surfacing","size":{"t":3}}"#, "arrow surfacing 3", "arrow surfacing 3", true, ""),
        (
            r#"{"weld_type":"surfacing","size":{"t":3},"spans":{"count":3,"length_mm":40,"pitch_mm":100}}"#,
            "arrow surfacing 3",
            "arrow surfacing 3",
            true,
            "",
        ),
        // tacks: no sign (4.2), their lengths in the tail
        (r#"{"weld_type":"tack","size":{"l":5,"e":40}}"#, "", "", false, "tail tack 5 (35)"),
        (r#"{"weld_type":"tack","tack_mode":"count","size":{"l":5,"n":4},"process":"141"}"#, "", "", false, "tail 141/tack 4×5"),
        (
            r#"{"weld_type":"tack","tack_mode":"points","size":{"l":5},"picks":{"point":[{"point":[0,0,0]},{"point":[9,0,0]}]}}"#,
            "",
            "",
            false,
            "tail tack 2×5",
        ),
    ];
    let wrong: Vec<String> =
        rows.iter().flat_map(|(settings, iso, aws, dashed, rest)| wrongly_said(settings, iso, aws, *dashed, rest, 1.0)).collect();
    assert!(wrong.is_empty(), "{} of {}:\n{}", wrong.len(), rows.len() * 3, wrong.join("\n"));
}

/// W575: every groove from one side, from both (its sign on each, ISO 2553:2019 Table 2, and no dashed line) and 4 deep.
#[test]
fn every_groove_has_its_sign_on_the_sides_welded_w575() {
    let signs = [
        ("square", "square butt"),
        ("v", "single-V butt"),
        ("bevel", "single-bevel butt"),
        ("u", "single-U butt"),
        ("j", "single-J butt"),
        ("y", "single-V butt with broad root face"),
        ("hy", "single-bevel butt with broad root face"),
        ("x", "single-V butt"),
        ("k", "single-bevel butt"),
        ("uu", "single-U butt"),
        ("jj", "single-J butt"),
        ("flare_bevel", "flare-bevel butt"),
        ("flare_v", "flare-V butt"),
    ];
    assert_eq!(signs.map(|(groove, _)| groove), *crate::weld::ALL_GROOVES, "every groove there is");
    let mut wrong = Vec::new();
    for (groove, sign) in signs {
        let of = |more: &str| format!(r#"{{"weld_type":"butt","groove":"{groove}",{more}}}"#);
        let (one, both) = (format!("arrow {sign}"), format!("arrow {sign}; other {sign}"));
        wrong.extend(wrongly_said(&of(r#""size":{"h":1}"#), &one, &one, true, "", 1.0));
        wrong.extend(wrongly_said(&of(r#""size":{"h":1},"both_sides":true"#), &both, &both, false, "", 1.0));
        let deep = of(r#""size":{"h":1,"s":4},"penetration":"partial""#);
        wrong.extend(wrongly_said(&deep, &format!("arrow {sign} 4"), &format!("arrow {sign} (4)"), true, "", 1.0));
    }
    assert!(wrong.is_empty(), "{} of 117:\n{}", wrong.len(), wrong.join("\n"));
}

/// W575: the same in an inch design, each number the millimetres over 25.4: a 5.08 is 0.2, its AWS leg 0.2828, 0.283 to a
/// thousandth; an angle stays degrees.
#[test]
fn every_weld_type_says_its_numbers_in_inches_w575() {
    let rows: &[(&str, &str, &str, bool, &str)] = &[
        (r#"{"size":{"a":5.08}}"#, "arrow fillet a0.2", "arrow fillet 0.283", true, ""),
        (
            r#"{"size":{"z":6.35},"size_by_leg":true,"spans":{"count":2,"length_mm":25.4,"pitch_mm":76.2}}"#,
            "arrow fillet z0.25 2×1 (2)",
            "arrow fillet 0.25 1-3",
            true,
            "",
        ),
        (r#"{"size":{"z":6.35},"size_by_leg":true,"extent":[0,50.8]}"#, "arrow fillet z0.25 2", "arrow fillet 0.25 2", true, ""),
        (r#"{"weld_type":"butt","penetration":"partial","size":{"s":6.35}}"#, "arrow single-V butt 0.25", "arrow single-V butt (0.25)", true, ""),
        (
            r#"{"weld_type":"butt","size":{"t":25.4},"root_gap":2.54,"angle":60,"path":{"sketch":1,"curves":["c1"]}}"#,
            "arrow single-V butt 0.1 60°",
            "arrow single-V butt 0.1 60°",
            true,
            "",
        ),
        (r#"{"weld_type":"edge","size":{"s":3.175}}"#, "arrow edge 0.125", "arrow edge 0.125", true, ""),
        (r#"{"weld_type":"plug","penetration":"partial","size":{"s":5.08}}"#, "arrow plug 0.2", "arrow plug 0.2", true, ""),
        (
            r#"{"weld_type":"spot","size":{"d":5.08},"spots_grouped":true,"picks":{"point":[{"point":[0,0,0]},{"point":[25.4,0,0]},{"point":[50.8,0,0]}]}}"#,
            "arrow resistance spot 0.2 3 (1)",
            "arrow resistance spot 0.2 1 (3)",
            false,
            "",
        ),
        (r#"{"weld_type":"seam","size":{"w":6.35}}"#, "arrow resistance seam 0.25", "arrow resistance seam 0.25", false, ""),
        (r#"{"weld_type":"stud","size":{"d":9.525}}"#, "arrow stud 0.375", "arrow stud 0.375", true, ""),
        (r#"{"weld_type":"surfacing","size":{"t":3.175}}"#, "arrow surfacing 0.125", "arrow surfacing 0.125", true, ""),
        (r#"{"weld_type":"tack","tack_mode":"count","size":{"l":12.7,"n":4}}"#, "", "", false, "tail tack 4×0.5"),
    ];
    let wrong: Vec<String> =
        rows.iter().flat_map(|(settings, iso, aws, dashed, rest)| wrongly_said(settings, iso, aws, *dashed, rest, 25.4)).collect();
    assert!(wrong.is_empty(), "{} of {}:\n{}", wrong.len(), rows.len() * 3, wrong.join("\n"));
}

/// W575: a face has its contour on a fillet, a groove, an edge weld and a plug, and on no other type; "standard" says none;
/// blended toes have ISO 2553:2019 Table 3 No. 4's on the first three; each side its own.
#[test]
fn every_face_has_its_contour_where_the_type_has_one_w575() {
    use crate::symbol_drawing::Contour;
    let types = [
        ("fillet", r#"{"a":3}"#, true, true),
        ("butt", r#"{"h":1}"#, true, true),
        ("edge", r#"{"w":4}"#, true, true),
        ("plug", r#"{"h":1}"#, true, false),
        ("spot", r#"{"d":5}"#, false, false),
        ("seam", r#"{"w":4}"#, false, false),
        ("stud", r#"{"d":8}"#, false, false),
        ("surfacing", r#"{"t":3}"#, false, false),
    ];
    let faces = [("standard", None), ("flat", Some(Contour::Flush)), ("convex", Some(Contour::Convex)), ("concave", Some(Contour::Concave))];
    let mut wrong = Vec::new();
    for (weld_type, size, has, blends) in types {
        for (face, contour) in faces {
            for blended in [false, true] {
                let settings = format!(r#"{{"weld_type":"{weld_type}","size":{size},"face":"{face}","blend_toes":{blended}}}"#);
                let s: WeldSettings = serde_json::from_str(&settings).unwrap();
                let got = s.symbol().unwrap().arrow_side.unwrap().contour;
                let want = if blended && blends { Some(Contour::ToesBlended) } else { contour.filter(|_| has) };
                if got != want {
                    wrong.push(format!("{settings}: {got:?}, not {want:?}"));
                }
            }
        }
    }
    let own = r#"{"face":"concave","both_sides":true,"other_side":{"weld_type":"fillet","size":{"a":3},"face":"flat"}}"#;
    let symbol = serde_json::from_str::<WeldSettings>(own).unwrap().symbol().unwrap();
    let got = [symbol.arrow_side, symbol.other_side].map(|side| side.unwrap().contour);
    if got != [Some(Contour::Concave), Some(Contour::Flush)] {
        wrong.push(format!("{own}: {got:?}"));
    }
    assert!(wrong.is_empty(), "{} of 65:\n{}", wrong.len(), wrong.join("\n"));
}

/// W575: each value set on the symbol alone (AlexanderMech, 22 Dec: the editor "allows it all, but notifies the user"), on every
/// type: the symbol says it, the user is told, and the weld stays as it was.
#[test]
fn every_value_set_by_hand_is_said_told_and_leaves_the_weld_w575() {
    let rows: &[(&str, &str, &str, bool, &str)] = &[
        // 7 √2 = 9.9
        (r#"{"symbol_by_hand":{"arrow_side":{"size":{"kind":"throat","mm":7}}}}"#, "arrow fillet a7", "arrow fillet 9.9", true, ""),
        (r#"{"symbol_by_hand":{"arrow_side":{"size":null}}}"#, "arrow fillet", "arrow fillet", true, ""),
        (r#"{"symbol_by_hand":{"arrow_side":{"length_mm":55}}}"#, "arrow fillet a3 55", "arrow fillet 4.2 55", true, ""),
        (
            r#"{"symbol_by_hand":{"arrow_side":{"length_mm":20,"count":4,"pitch_mm":50}}}"#,
            "arrow fillet a3 4×20 (30)",
            "arrow fillet 4.2 20-50",
            true,
            "",
        ),
        (
            r#"{"spans":{"count":5,"length_mm":30,"pitch_mm":40},"symbol_by_hand":{"arrow_side":{"pitch_mm":null}}}"#,
            "arrow fillet a3 30",
            "arrow fillet 4.2 30",
            true,
            "",
        ),
        (
            r#"{"spans":{"count":5,"length_mm":30,"pitch_mm":40},"symbol_by_hand":{"arrow_side":{"count":null}}}"#,
            "arrow fillet a3 30 (10)",
            "arrow fillet 4.2 30-40",
            true,
            "",
        ),
        (
            r#"{"symbol_by_hand":{"other_side":{"sign":"fillet","size":{"kind":"leg","mm":6}}}}"#,
            "arrow fillet a3; other fillet z6",
            "arrow fillet 4.2; other fillet 6",
            true,
            "",
        ),
        (r#"{"symbol_by_hand":{"arrow_side":{"sign":null},"tail":"see note"}}"#, "", "", false, "tail see note"),
        (r#"{"symbol_by_hand":{"all_round":true,"field":true}}"#, "arrow fillet a3", "arrow fillet 4.2", true, "all around; field"),
        (
            r#"{"all_around":true,"field_weld":true,"symbol_by_hand":{"all_round":false,"field":false}}"#,
            "arrow fillet a3",
            "arrow fillet 4.2",
            true,
            "",
        ),
        (r#"{"process":"135","symbol_by_hand":{"tail":null}}"#, "arrow fillet a3", "arrow fillet 4.2", true, ""),
        (
            r#"{"weld_type":"butt","size":{"h":1},"symbol_by_hand":{"arrow_side":{"gap_mm":3,"angle_deg":50}}}"#,
            "arrow single-V butt 3 50°",
            "arrow single-V butt 3 50°",
            true,
            "",
        ),
        (
            r#"{"weld_type":"butt","size":{"h":1},"symbol_by_hand":{"arrow_side":{"size":{"kind":"butt_penetration","mm":5}}}}"#,
            "arrow single-V butt 5",
            "arrow single-V butt (5)",
            true,
            "",
        ),
        (
            r#"{"weld_type":"butt","size":{"h":1},"symbol_by_hand":{"arrow_side":{"sign":"seam","size":{"kind":"nominal","mm":4}}}}"#,
            "arrow seam 4",
            "arrow seam 4",
            true,
            "",
        ),
        (
            r#"{"weld_type":"edge","size":{"w":4},"symbol_by_hand":{"arrow_side":{"size":{"kind":"nominal","mm":6}}}}"#,
            "arrow edge 6",
            "arrow edge 6",
            true,
            "",
        ),
        (
            r#"{"weld_type":"plug","size":{"h":1},"symbol_by_hand":{"arrow_side":{"size":{"kind":"nominal","mm":7}}}}"#,
            "arrow plug 7",
            "arrow plug 7",
            true,
            "",
        ),
        (
            r#"{"weld_type":"spot","size":{"d":5},"symbol_by_hand":{"arrow_side":{"size":{"kind":"nominal","mm":9},"count":6,"pitch_mm":30}}}"#,
            "arrow resistance spot 9 6 (30)",
            "arrow resistance spot 9 30 (6)",
            false,
            "",
        ),
        (
            r#"{"weld_type":"seam","size":{"w":4},"symbol_by_hand":{"arrow_side":{"size":{"kind":"nominal","mm":7}}}}"#,
            "arrow resistance seam 7",
            "arrow resistance seam 7",
            false,
            "",
        ),
        (
            r#"{"weld_type":"stud","size":{"d":8},"symbol_by_hand":{"arrow_side":{"size":{"kind":"nominal","mm":12}}}}"#,
            "arrow stud 12",
            "arrow stud 12",
            true,
            "",
        ),
        (
            r#"{"weld_type":"surfacing","size":{"t":3},"symbol_by_hand":{"arrow_side":{"size":{"kind":"nominal","mm":4}}}}"#,
            "arrow surfacing 4",
            "arrow surfacing 4",
            true,
            "",
        ),
        (
            r#"{"weld_type":"tack","size":{"l":5,"e":40},"symbol_by_hand":{"arrow_side":{"sign":"fillet","size":{"kind":"leg","mm":4}}}}"#,
            "arrow fillet z4",
            "arrow fillet 4",
            true,
            "tail tack 5 (35)",
        ),
    ];
    let mut wrong = Vec::new();
    for (settings, iso, aws, dashed, rest) in rows {
        wrong.extend(wrongly_said(settings, iso, aws, *dashed, rest, 1.0));
        let s: WeldSettings = serde_json::from_str(settings).unwrap();
        let built = s.symbol_in_view(None, &[], || [None; 2], 1.0).unwrap();
        if s.symbol_told(&built, 1.0).is_none() || s.by_hand_refused().is_some() {
            wrong.push(format!("{settings}: told {:?}, refused {:?}", s.symbol_told(&built, 1.0), s.by_hand_refused()));
        }
        let plain = WeldSettings { symbol_by_hand: None, ..s.clone() };
        let bare = plain.symbol_in_view(None, &[], || [None; 2], 1.0);
        if (s.as_built(&[], 1.0).size, Some(built)) != (plain.as_built(&[], 1.0).size, bare) {
            wrong.push(format!("{settings}: the weld itself changed"));
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// W583: on a plug whose hole is read from the parts, d20 filled 5 deep, a plain number by hand is its depth of filling,
/// as it was before the symbol gave the hole; the hole's own number changes the hole.
#[test]
fn a_plug_s_hole_and_its_depth_are_set_by_hand_apart_w583() {
    use crate::symbol_drawing::Size;
    let hole = |wide_mm, depth| Some(Size::Hole { wide_mm, slot: false, depth_mm: Some(depth) });
    for (set, want, told) in [
        (r#"{"kind":"nominal","mm":7}"#, hole(20.0, 7.0), "arrow side size d20 s7 (the weld: d20 s5)"),
        (r#"{"kind":"hole","mm":{"wide_mm":22,"depth_mm":5}}"#, hole(22.0, 5.0), "arrow side size d22 s5 (the weld: d20 s5)"),
    ] {
        let s = format!(r#"{{"weld_type":"plug","penetration":"partial","size":{{"s":5}},"symbol_by_hand":{{"arrow_side":{{"size":{set}}}}}}}"#);
        let s: WeldSettings = serde_json::from_str(&s).unwrap();
        let built = s.own_symbol(1.0).unwrap().with_hole(Some((20.0, false, None)), 1.0);
        assert_eq!(s.symbol_told(&built, 1.0).as_deref(), Some(told));
        assert_eq!(s.symbol_set_by_hand(built).arrow_side.unwrap().size, want);
        assert_eq!(serde_json::from_str::<WeldSettings>(&serde_json::to_string(&s).unwrap()).unwrap(), s, "saved and read back");
    }
}

/// W639: a melt-through root's sign stands opposite the groove's, in ISO with the height asked and only with it (2553:2019
/// 4.5.5), in AWS with or without one (A2.4:2012 6.13); a partial weld has none in either. Saved and read back.
#[test]
fn a_melt_through_root_has_its_sign_where_its_height_is_asked_w639() {
    use crate::symbol_drawing::{Kind, Size};
    let (none, bare, two) = (None, Some((Kind::MeltThrough, None)), Some((Kind::MeltThrough, Some(Size::Nominal(2.0)))));
    for (standard, height, more, want) in [
        ("iso2553_2019_a", "null", "", none),
        ("iso2553_2019_b", "2", "", two),
        ("iso2553_2019_a", "2", r#","penetration":"partial","size":{"h":1,"s":4}"#, none),
        ("aws_a2_4_2020", "null", "", bare),
        ("aws_a2_4_2020", "2", "", two),
        ("aws_a2_4_2020", "null", r#","penetration":"partial","size":{"h":1,"s":4}"#, none),
        ("iso2553_2019_a", "2", r#","both_sides":true"#, none),
    ] {
        for other in [false, true] {
            let side = if other { r#","side":"other""# } else { "" };
            let size = if more.contains("size") { "" } else { r#","size":{"h":1}"# };
            let s = format!(
                r#"{{"weld_type":"butt","groove":"v","root":"melt_through","root_height":{height},"symbol_standard":"{standard}"{size}{more}{side}}}"#
            );
            let s: WeldSettings = serde_json::from_str(&s).unwrap();
            s.validate().unwrap();
            let symbol = s.symbol().unwrap();
            let behind = if other { symbol.arrow_side } else { symbol.other_side };
            let got = behind.filter(|side| side.kind != Kind::SingleVButt).map(|side| (side.kind, side.size));
            assert_eq!(got, want, "{standard}, height {height}{more}{side}");
            assert_eq!(serde_json::from_str::<WeldSettings>(&serde_json::to_string(&s).unwrap()).unwrap(), s);
        }
    }
    let s = WeldSettings { root_height: Some(0.0), ..WeldSettings::default() };
    assert!(s.validate().is_err() && !serde_json::to_string(&WeldSettings::default()).unwrap().contains("root_height"));
}

/// W878: what lies in a butt weld's root stands in the tail with its material and dimensions, between the filler and the
/// procedure (ISO 2553:2019 Table 3, footnote g), whole where its text has a `/`. Saved and read back; not on another
/// weld, not under another name, and no note without it.
#[test]
fn a_root_insert_is_named_in_the_tail_w878() {
    let butt = |more: &str| -> WeldSettings {
        serde_json::from_str(&format!(r#"{{"weld_type":"butt","size":{{"h":1}},"process":"141","filler":"W 19 9 L","wps":"7"{more}}}"#)).unwrap()
    };
    for (more, words) in [
        (r#","root_insert":"consumable","root_insert_note":"1/8 308L""#, "consumable insert 1/8 308L"),
        (r#","root_insert":"spacer","both_sides":true"#, "spacer"),
        (r#","root_insert":"spacer","both_sides":true,"other_side":{"weld_type":"fillet","size":{"a":3}}"#, "spacer"),
    ] {
        let s = butt(more);
        s.validate().unwrap();
        let tail = s.symbol().unwrap().tail.unwrap();
        assert_eq!(tail, format!("141/W 19 9 L/{words}/WPS 7"));
        assert_eq!(s.tail_items(&tail), ["141", "W 19 9 L", words, "WPS 7"]);
        assert_eq!(serde_json::from_str::<WeldSettings>(&serde_json::to_string(&s).unwrap()).unwrap(), s);
    }
    for more in [r#","root_insert":"ring""#, r#","root_insert_note":"3x10""#, r#","root_insert":"spacer","root_insert_note":" ""#] {
        assert!(butt(more).validate().is_err(), "{more}");
    }
    let fillet = WeldSettings { root_insert: Some("spacer".into()), ..WeldSettings::default() };
    assert!(fillet.validate().is_err() && !serde_json::to_string(&WeldSettings::default()).unwrap().contains("root_insert"));
}

/// W599: a spot's sign put by hand on the side the weld is not on says the weld's size, 5 and then 8, until another is
/// set there or it is left off; a stud's sign there has none of it. A whole symbol given keeps no more than was set.
#[test]
fn a_second_sign_by_hand_follows_the_weld_s_size_w599() {
    use crate::symbol_drawing::Size;
    use crate::weld_symbol_by_hand::SymbolByHand;
    for d in [5.0, 8.0] {
        for (set, want) in [
            (r#"{"sign":"spot"}"#, Some(Size::Nominal(d))),
            (r#"{"sign":"spot","size":{"kind":"nominal","mm":6}}"#, Some(Size::Nominal(6.0))),
            (r#"{"sign":"spot","size":null}"#, None),
            (r#"{"sign":"stud"}"#, None),
        ] {
            let s = format!(r#"{{"weld_type":"spot","process":"111","size":{{"d":{d}}},"symbol_by_hand":{{"other_side":{set}}}}}"#);
            let s: WeldSettings = serde_json::from_str(&s).unwrap();
            let (own, symbol) = (s.own_symbol(1.0).unwrap(), s.symbol().unwrap());
            assert_eq!(symbol.other_side.as_ref().map(|side| side.size), Some(want), "d {d}: {set}");
            assert_eq!(Some(SymbolByHand::between(&own, &symbol)), s.symbol_by_hand, "d {d}: {set}");
        }
    }
}

/// W575: a value by hand that the sign cannot carry is refused with why, and the symbol stays the weld's own.
#[test]
fn a_value_by_hand_no_symbol_can_carry_is_refused_w575() {
    let long = format!(r#"{{"symbol_by_hand":{{"tail":"{}"}}}}"#, "x".repeat(513));
    let rows = [
        r#"{"symbol_by_hand":{"arrow_side":{"size":{"kind":"throat","mm":0}}}}"#,
        r#"{"symbol_by_hand":{"arrow_side":{"size":{"kind":"throat","mm":-5}}}}"#,
        r#"{"symbol_by_hand":{"arrow_side":{"size":{"kind":"throat","mm":1e300}}}}"#,
        r#"{"symbol_by_hand":{"arrow_side":{"size":{"kind":"butt_penetration","mm":5}}}}"#,
        r#"{"symbol_by_hand":{"arrow_side":{"size":{"kind":"deep_penetration_throat","mm":{"total_mm":4,"nominal_mm":5}}}}}"#,
        r#"{"symbol_by_hand":{"arrow_side":{"length_mm":0}}}"#,
        r#"{"symbol_by_hand":{"arrow_side":{"count":3}}}"#,
        r#"{"symbol_by_hand":{"arrow_side":{"length_mm":30,"pitch_mm":20}}}"#,
        r#"{"symbol_by_hand":{"arrow_side":{"length_mm":30,"pitch_mm":50,"count":1}}}"#,
        r#"{"symbol_by_hand":{"arrow_side":{"gap_mm":2}}}"#,
        r#"{"symbol_by_hand":{"other_side":{"length_mm":5}}}"#,
        r#"{"symbol_by_hand":{"arrow_side":{"sign":null}}}"#,
        r#"{"symbol_by_hand":{"tail":""}}"#,
        r#"{"symbol_by_hand":{"tail":"a\nb"}}"#,
        r#"{"spans":{"count":5,"length_mm":30,"pitch_mm":40},"symbol_by_hand":{"all_round":true}}"#,
        r#"{"weld_type":"butt","size":{"h":1},"symbol_by_hand":{"arrow_side":{"angle_deg":400}}}"#,
        r#"{"weld_type":"butt","size":{"h":1},"symbol_by_hand":{"arrow_side":{"size":{"kind":"leg","mm":4}}}}"#,
        r#"{"weld_type":"spot","size":{"d":5},"symbol_by_hand":{"arrow_side":{"length_mm":5,"count":3,"pitch_mm":30}}}"#,
        long.as_str(),
    ];
    let mut wrong = Vec::new();
    for settings in rows {
        let s: WeldSettings = serde_json::from_str(settings).unwrap();
        let own = s.own_symbol(1.0).unwrap();
        let shown = settings.get(..100).unwrap_or(settings);
        if s.by_hand_refused().is_none() || s.symbol().ok().as_ref() != Some(&own) {
            wrong.push(format!("{shown}: refused {:?}, {:?}", s.by_hand_refused(), s.symbol()));
        }
        if !s.symbol_told(&own, 1.0).is_some_and(|told| told.contains("is not shown")) {
            wrong.push(format!("{shown}: told {:?}", s.symbol_told(&own, 1.0)));
        }
    }
    assert!(wrong.is_empty(), "{} of {}:\n{}", wrong.len(), rows.len(), wrong.join("\n"));
}

/// W575, W583: unequal legs are "z₁6 z₂8" (ISO 2553:2019 5.5.1, Table 6 No. 2.3) and "6 × 8" with no brackets (AWS
/// A2.4:2012 8.2.2, Figure 32 (D)); studs in a row are n (e) (5.11, Table 6 No. 8.1), in AWS the pitch, and their number
/// in brackets (14.3, 14.4).
#[test]
fn signs_the_standards_write_otherwise_w575() {
    let studs = r#"{"weld_type":"stud","size":{"d":8},"symbol_by_hand":{"arrow_side":{"count":4,"pitch_mm":30}}}"#;
    let rows = [
        (r#"{"size":{"z1":6,"z2":8}}"#, "iso2553_2019_b", "arrow fillet z₁6 z₂8"),
        (r#"{"size":{"z1":6,"z2":8}}"#, "aws_a2_4_2020", "arrow fillet 6 × 8"),
        (studs, "iso2553_2019_b", "arrow stud 8 4 (30)"),
        (studs, "aws_a2_4_2020", "arrow stud 8 30 (4)"),
    ];
    let mut wrong = Vec::new();
    for (settings, standard, want) in rows {
        let got = said(settings, standard, 1.0).unwrap_or_else(|why| format!("refused: {why}"));
        if got != want {
            wrong.push(format!("{standard} {settings}: {got}, not {want}"));
        }
    }
    assert!(wrong.is_empty(), "{} of {}:\n{}", wrong.len(), rows.len(), wrong.join("\n"));
}

/// W575: a design file keeps what the builder told (W206), so its numbers may be anything: on every type, on both sides and
/// with a weld of its own behind, the symbol, the list and the words are made of them without a panic.
#[test]
fn hostile_notices_make_no_symbol_panic_w575() {
    use crate::weld::{WeldOtherSide, WeldSpans};
    use crate::weld_build::WeldNotice;
    use crate::weld_fillet::PlacedSection;
    let odd = [0.0, -1.0, 1e-300, 1e300, f64::MAX, f64::NAN, f64::INFINITY];
    let mut notices: Vec<WeldNotice> = Vec::new();
    for v in odd {
        for w in odd {
            notices.push(WeldNotice::LegCapped { part: String::new(), rising: false, asked: v, legs: w });
            notices.push(WeldNotice::PenetrationHeld { asked: v, built: Some(w), part: String::new() });
            let row = |number, other_side| PlacedSection { number, ends: [[v; 3], [w; 3]], skip: false, other_side, along: [v, w] };
            notices.push(WeldNotice::Sections { run: [[v; 3], [w; 3]], sections: vec![row(1, false), row(0, false)] });
            notices.push(WeldNotice::Sections { run: [[v; 3], [w; 3]], sections: vec![row(u32::MAX, true)] });
        }
        notices.push(WeldNotice::SizeReduced { share: v });
        notices.push(WeldNotice::PathLength { length: v });
        notices.push(WeldNotice::JointPaths { lengths: vec![v, 1.0], closed: v > 0.0 });
        notices.push(WeldNotice::ExtentPastEnd { length: v });
        notices.push(WeldNotice::FaceDepthReduced { asked: v, depth: v });
        notices.push(WeldNotice::FaceHeightReduced { asked: v, height: v });
    }
    notices.push(WeldNotice::Sections { run: [[0.0; 3]; 2], sections: Vec::new() });
    notices.push(WeldNotice::JointPaths { lengths: Vec::new(), closed: true });
    notices.push(WeldNotice::TacksLaid { asked: [0, 5], there: [7, 9] });
    notices.push(WeldNotice::SpotLeftOut { spot: 0, why: String::new() });
    notices.push(WeldNotice::SpotLeftOut { spot: u32::MAX, why: String::new() });
    notices.push(WeldNotice::OtherSideNotBuilt { why: String::new() });
    notices.push(WeldNotice::PlugDrawn { full: true, flat: true });
    notices.push(WeldNotice::SpansNotShown);
    notices.push(WeldNotice::Curved(String::new()));
    let sizes: [(&str, &[(&str, f64)]); 9] = [
        ("fillet", &[("a", 5.0), ("s", 8.0)]),
        ("butt", &[("h", 1.0)]),
        ("edge", &[("w", 4.0)]),
        ("plug", &[("h", 1.0), ("s", 5.0)]),
        ("spot", &[("d", 5.0)]),
        ("seam", &[("w", 4.0)]),
        ("stud", &[("d", 8.0)]),
        ("surfacing", &[("t", 3.0)]),
        ("tack", &[("l", 5.0), ("n", 4.0)]),
    ];
    let mut wrong = Vec::new();
    for (weld_type, size) in sizes {
        let one = WeldSettings {
            weld_type: weld_type.into(),
            size: size.iter().map(|(key, v)| ((*key).to_owned(), *v)).collect(),
            tack_mode: "count".into(),
            spans: Some(WeldSpans { count: 3, length_mm: 10.0, pitch_mm: 40.0 }),
            ..Default::default()
        };
        let part = WeldSettings { spans: None, extent: Some([5.0, 20.0]), ..one.clone() };
        let both = WeldSettings { both_sides: true, ..one.clone() };
        let own = WeldSettings { other_side: Some(WeldOtherSide { spans: Some(one.spans.clone()), ..WeldOtherSide::of(&one) }), ..both.clone() };
        for s in [one, part, both, own] {
            for told in notices.iter().map(std::slice::from_ref).chain([&notices[..]]) {
                let all = std::panic::AssertUnwindSafe(|| {
                    let side = WeldNotice::SideSizes { arrow: told.to_vec(), other: told.to_vec() };
                    let told = [told, &[side][..]].concat();
                    let _ = (s.as_built(&told, 25.4), s.symbol_as_built(None, &told, 1.0), s.notices_in_words(&told));
                });
                if std::panic::catch_unwind(all).is_err() {
                    wrong.push(format!("{weld_type}, both sides {}, own {}: {:?}", s.both_sides, s.other_side.is_some(), told.first()));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} panicked:\n{}", wrong.len(), wrong.join("\n"));
}

/// W479: on both sides of a web leaning at 60 degrees, legs 1 / cos 30 of the throat in front and twice it
/// behind: an AWS sign for a5 gives 5.8 and 10, not 7.1 twice, and a leg typed stays as typed. An ISO sign
/// for z6 with penetration to 8 has the nominal throats 6 cos 30 = 5.196, written 5.2, and 3; one for a5 needs no
/// corner. With no corner read it is a square one's: 6 / sqrt 2 = 4.243, written 4.2.
#[test]
fn a_symbol_gives_each_side_s_leg_and_throat_at_its_own_corner_w479() {
    use crate::symbol_drawing::{Convention, Size};
    let of = |standard: &str, by_leg: bool, size: &[(&str, f64)]| WeldSettings {
        weld_type: "fillet".into(),
        symbol_standard: standard.into(),
        size: size.iter().map(|(key, v)| ((*key).to_owned(), *v)).collect(),
        size_by_leg: by_leg,
        both_sides: true,
        ..Default::default()
    };
    let corners = || [Some(1.0 / 0.75_f64.sqrt()), Some(2.0)];
    let sizes = |s: &WeldSettings, convention: Convention| {
        let symbol = s.symbol_in_corners(s.symbol().unwrap(), corners, 1.0).shown(convention, 1.0);
        [symbol.arrow_side, symbol.other_side].map(|side| side.unwrap().size.unwrap())
    };
    let aws = "aws_a2_4_2020";
    assert_eq!(sizes(&of(aws, false, &[("a", 5.0)]), Convention::AwsA2_4_2020), [Size::Leg(5.8), Size::Leg(10.0)]);
    assert_eq!(sizes(&of(aws, true, &[("z", 6.0)]), Convention::AwsA2_4_2020), [Size::Leg(6.0); 2]);
    assert_eq!(sizes(&of(aws, true, &[("z", 6.0), ("s", 8.0)]), Convention::AwsA2_4_2020), [Size::Leg(6.0); 2]);
    let deep = sizes(&of("iso2553_2019_b", true, &[("z", 6.0), ("s", 8.0)]), Convention::Iso2553_2019B);
    for (size, want) in deep.into_iter().zip([5.2, 3.0]) {
        assert!(matches!(size, Size::DeepPenetrationThroat { total_mm: 8.0, nominal_mm } if (nominal_mm - want).abs() < 1e-9), "{size:?}");
    }
    let deep = of("iso2553_2019_b", true, &[("z", 6.0), ("s", 8.0)]);
    let unread = deep.symbol_in_corners(deep.symbol().unwrap(), || [None; 2], 1.0).arrow_side.unwrap().size;
    assert_eq!(unread, Some(Size::DeepPenetrationThroat { total_mm: 8.0, nominal_mm: 4.2 }));
    let iso = of("iso2553_2019_b", false, &[("a", 5.0)]);
    assert_eq!(iso.symbol_in_corners(iso.symbol().unwrap(), || panic!("no corner needed"), 1.0), iso.symbol().unwrap());
}

/// W494: z6 with penetration to 8 on a web leaning at 60 degrees. The symbol its settings give has the nominal
/// throat 6 cos 30 = 5.196, written 5.2, there; one saved with a nominal throat of 5, set by hand, keeps its 5.
#[test]
fn a_symbol_set_by_hand_is_not_converted_to_its_corner_w494() {
    use crate::symbol_drawing::Size;
    let s = WeldSettings {
        weld_type: "fillet".into(),
        symbol_standard: "iso2553_2019_b".into(),
        size: [("z".to_owned(), 6.0), ("s".to_owned(), 8.0)].into(),
        size_by_leg: true,
        ..Default::default()
    };
    let corners = || [Some(1.0 / 0.75_f64.sqrt()), None];
    let own = s.symbol().unwrap();
    let shown = s.symbol_in_view(Some(&own), &[], corners, 1.0).unwrap().arrow_side.unwrap().size;
    assert!(matches!(shown, Some(Size::DeepPenetrationThroat { total_mm: 8.0, nominal_mm }) if (nominal_mm - 5.2).abs() < 1e-9), "{shown:?}");
    let mut by_hand = own;
    by_hand.arrow_side.as_mut().unwrap().size = Some(Size::DeepPenetrationThroat { total_mm: 8.0, nominal_mm: 5.0 });
    assert_eq!(s.symbol_in_view(Some(&by_hand), &[], corners, 1.0), Some(by_hand));
}

/// W503 (w394): a3 drawn at 47 % is 1.41, a1.4. With a size of 5 set on the symbol alone it says a5 and
/// the user is told; its length goes on following the weld (From/To 100 from 150 on a path of 200 leaves
/// 50); cleared, it says a1.4 again. In AWS, sized by its leg, a leg of 7 set by hand is written as 7,
/// beside the 1.4 x 1.414 = 2.0 of the bead.
#[test]
fn a_value_set_on_the_symbol_alone_stays_and_the_rest_follows_the_weld_w503() {
    use crate::symbol_drawing::Size;
    use crate::weld_build::WeldNotice;
    use crate::weld_symbol_by_hand::{SideByHand, SymbolByHand};
    let set = |size: Size| Some(SymbolByHand { arrow_side: SideByHand { size: Some(Some(size)), ..Default::default() }, ..Default::default() });
    let mut s = WeldSettings {
        weld_type: "fillet".into(),
        size: [("a".to_owned(), 3.0)].into(),
        size_by_leg: false,
        extent: Some([150.0, 100.0]),
        symbol_by_hand: set(Size::Throat(5.0)),
        ..Default::default()
    };
    let notices = [WeldNotice::SizeReduced { share: 0.47 }, WeldNotice::ExtentPastEnd { length: 200.0 }];
    let built = |s: &WeldSettings| s.symbol_in_view(s.symbol().ok().as_ref(), &notices, || [None; 2], 1.0).unwrap();
    let side = s.symbol_set_by_hand(built(&s)).arrow_side.unwrap();
    assert_eq!((side.size, side.length_mm), (Some(Size::Throat(5.0)), Some(50.0)));
    assert_eq!(s.symbol_told(&built(&s), 1.0).as_deref(), Some("arrow side size a5 (the weld: a1.4)"));
    assert_eq!((s.size["a"], s.as_built(&notices, 1.0).size["a"]), (3.0, 1.4), "the weld and its row in the list");
    assert!(s.notices_in_words(&notices).join(" ").contains("keeps the size set on it by hand"));

    s.symbol_standard = "aws_a2_4_2020".into();
    s.symbol_by_hand = set(Size::Leg(7.0));
    assert_eq!(s.symbol_told(&built(&s), 1.0).as_deref(), Some("arrow side size z7 (the weld: z2)"));
    s.symbol_by_hand = None;
    assert_eq!((s.symbol_set_by_hand(built(&s)), s.symbol_told(&built(&s), 1.0)), (built(&s), None));
}

/// W513: on a web leaning at 60 degrees a throat of 5 set on the symbol alone is a leg of 5 / cos 30 = 5.77 in
/// AWS, 5.8 to a tenth, not 5 x 1.414 = 7.1, and is told so beside the bead's 3 / cos 30 = 3.46. A leg set
/// there, and a throat in ISO, are written as typed.
#[test]
fn a_throat_set_on_an_aws_symbol_is_the_leg_of_its_own_corner_w513() {
    use crate::symbol_drawing::Size;
    use crate::weld_symbol_by_hand::{SideByHand, SymbolByHand};
    let shown = |standard: &str, size: Size| {
        let s = WeldSettings {
            weld_type: "fillet".into(),
            symbol_standard: standard.into(),
            size: [("a".to_owned(), 3.0)].into(),
            size_by_leg: false,
            symbol_by_hand: Some(SymbolByHand { arrow_side: SideByHand { size: Some(Some(size)), ..Default::default() }, ..Default::default() }),
            ..Default::default()
        };
        let corners = || [Some(1.0 / 0.75_f64.sqrt()), None];
        let built = s.symbol_in_view(s.symbol().ok().as_ref(), &[], corners, 1.0).unwrap();
        let s = s.by_hand_in_corners(corners, 1.0);
        (s.symbol_told(&built, 1.0).unwrap(), s.symbol_set_by_hand(built).shown(s.convention().unwrap(), 1.0).arrow_side.unwrap().size)
    };
    let (told, size) = shown("aws_a2_4_2020", Size::Throat(5.0));
    assert_eq!((told.as_str(), size), ("arrow side size z5.8 (the weld: z3.5)", Some(Size::Leg(5.8))));
    assert_eq!(shown("aws_a2_4_2020", Size::Leg(5.0)).1, Some(Size::Leg(5.0)));
    assert_eq!(shown("iso2553_2019_b", Size::Throat(5.0)).1, Some(Size::Throat(5.0)));
}

/// Staggered set, and taken off, on the symbol alone: told, kept from a whole symbol and in the file;
/// refused where the sides have no lengths to stagger.
#[test]
fn staggered_is_set_on_the_symbol_alone() {
    use crate::weld_symbol_by_hand::SymbolByHand;
    let weld =
        |rest: &str| serde_json::from_str::<WeldSettings>(&format!(r#"{{"weld_type":"fillet","size":{{"a":3}},"both_sides":true{rest}}}"#)).unwrap();
    let rows = weld(r#","spans":{"count":3,"length_mm":30,"pitch_mm":60},"symbol_by_hand":{"staggered":true}"#);
    let own = rows.own_symbol(1.0).unwrap();
    assert_eq!((own.is_staggered(), rows.by_hand_refused()), (false, None));
    let now = rows.symbol_set_by_hand(own.clone());
    assert!(now.is_staggered());
    assert_eq!(rows.symbol_told(&own, 1.0).as_deref(), Some("staggered yes (the weld: no)"));
    let set = SymbolByHand::between(&own, &now);
    assert_eq!(Some(&set), rows.symbol_by_hand.as_ref());
    assert_eq!(serde_json::to_string(&set).unwrap(), r#"{"staggered":true}"#);
    let back = SymbolByHand::between(&now, &own);
    assert_eq!((back.staggered, back.on(&now).0), (Some(false), own));
    let plain = weld(r#","symbol_by_hand":{"staggered":true}"#);
    assert!(plain.by_hand_refused().is_some_and(|why| why.contains("staggered needs lengths")), "{:?}", plain.by_hand_refused());
}

/// W503: a whole symbol keeps as set by hand only what it says other than the weld's own; `null` leaves a
/// value off; a value the symbol cannot carry is told, and the side stays the weld's.
#[test]
fn a_symbol_by_hand_holds_only_what_differs_w503() {
    use crate::symbol_drawing::{Contour, Kind, Size};
    use crate::weld_symbol_by_hand::SymbolByHand;
    let own =
        WeldSettings { weld_type: "fillet".into(), size: [("a".to_owned(), 3.0)].into(), size_by_leg: false, ..Default::default() }.symbol().unwrap();
    assert!(SymbolByHand::between(&own, &own).is_empty());
    let mut given = own.clone();
    given.tail = Some("by hand".into());
    let side = given.arrow_side.as_mut().unwrap();
    (side.kind, side.size, side.contour) = (Kind::Edge, Some(Size::Nominal(4.0)), None);
    let by_hand = SymbolByHand::between(&own, &given);
    assert_eq!(by_hand.on(&own), (given, Vec::new()));
    assert_eq!((by_hand.field, by_hand.all_round, by_hand.other_side.is_empty()), (None, None, true));
    let text = serde_json::to_string(&by_hand).unwrap();
    assert!(text.contains(r#""contour":null"#) && !text.contains("length_mm"), "{text}");
    assert_eq!(serde_json::from_str::<SymbolByHand>(&text).unwrap(), by_hand);

    // a pitch with no length to repeat
    let row: SymbolByHand = serde_json::from_str(r#"{"arrow_side":{"pitch_mm":40,"contour":"concave"},"field":true}"#).unwrap();
    let (kept, refused) = row.on(&own);
    assert_eq!((kept.arrow_side.clone(), kept.field, refused.len()), (own.arrow_side.clone(), true, 1));
    assert_ne!(kept.arrow_side.unwrap().contour, Some(Contour::Concave));
}

/// W554: numbers worked out for the symbol are written to a step. Four spots 29.999993 apart are 4 (30), 12.75 apart
/// 4 (12.75), and in an inch design 1.0625 in (26.9875 mm) and a few nanometres apart 4 (1.0625). A fillet a5 with one
/// leg of 8 has the other of 5 x 1.414 = 7.07, written 7.1; in inches, a5.08 (0.2 in) gives 0.283 in.
#[test]
fn a_spot_row_s_pitch_and_a_leg_of_the_throat_are_written_to_a_step_w554() {
    use crate::symbol_drawing::{Convention, Size};
    let side = |s: &WeldSettings, unit: f64| {
        s.symbol_as_built(s.symbol().ok().as_ref(), &[], unit).unwrap().shown(Convention::Iso2553_2019B, unit).arrow_side.unwrap()
    };
    for (apart, unit, want) in [(29.999993, 1.0, 30.0), (12.75, 1.0, 12.75), (26.987503, 25.4, 1.0625)] {
        let row = WeldSettings {
            weld_type: "spot".into(),
            size: [("d".to_owned(), 5.0)].into(),
            spots_grouped: true,
            picks: [("point".to_owned(), (0..4_u8).map(|n| pick(Some([f64::from(n) * apart, 0.0, 1.5]), None, None, None)).collect())].into(),
            ..Default::default()
        };
        let series = side(&row, unit).intermittent.expect("an even row is labelled once");
        assert!(series.count == Some(4) && (series.pitch_mm - want).abs() < 1e-9, "{series:?}");
    }
    for (a, z1, unit, want) in [(5.0, 8.0, 1.0, 7.1), (5.08, 7.62, 25.4, 0.283)] {
        let fillet = WeldSettings {
            weld_type: "fillet".into(),
            size: [("a".to_owned(), a), ("z1".to_owned(), z1)].into(),
            size_by_leg: false,
            ..Default::default()
        };
        let size = side(&fillet, unit).size;
        assert!(matches!(size, Some(Size::UnequalLegs { second_mm, .. }) if (second_mm - want).abs() < 1e-9), "{size:?}");
    }
}

/// W582: spots clicked on a sheet are saved with the face clicked, not as fixed points, and an even row of them
/// is labelled once all the same: 3 (30), its 29.999993 between two clicks written 30 (W554). The click on the
/// lower sheet names that sheet and is no spot. With the last one 10 off the line each keeps its own symbol. Clicked
/// out of order, the last between the others (0, 60, 30) or the middle one first, it is the same row.
#[test]
fn an_even_row_of_clicks_on_a_sheet_is_labelled_once_w582() {
    let clicked = |[first, second, last]: [[f64; 3]; 3]| {
        let on = |sheet: &str, at: [f64; 3]| pick(None, Some(at), Some(sheet), Some(0));
        let points = vec![on("top", first), on("low", [10.0, 0.0, 0.0]), on("top", second), on("top", last)];
        let s = WeldSettings {
            weld_type: "spot".into(),
            size: [("d".to_owned(), 5.0)].into(),
            spots_grouped: true,
            picks: [("point".to_owned(), points)].into(),
            ..Default::default()
        };
        s.symbol().unwrap().arrow_side.and_then(|side| side.intermittent)
    };
    let (a, b, c) = ([0.0, 0.0, 4.0], [29.999993, 0.0, 4.0], [60.0, 0.0, 4.0]);
    for order in [[a, b, c], [a, c, b], [b, a, c]] {
        let row = clicked(order).expect("an even row is labelled once");
        assert!(row.count == Some(3) && (row.pitch_mm - 30.0).abs() < 1e-9, "{order:?}: {row:?}");
    }
    assert_eq!(clicked([a, b, [60.0, 10.0, 4.0]]), None);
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
