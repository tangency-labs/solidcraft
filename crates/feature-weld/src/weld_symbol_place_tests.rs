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
