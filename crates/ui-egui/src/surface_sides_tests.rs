//! Surface Extrude's and Surface Revolve's sides, Start and taper corners in their windows: each
//! row shown and hidden, what OK saves, and saved features opened and closed.

use crate::dialogs::{Dialog, Kind, TWO_SIDES, TWO_SIDES_REVERSED};
use crate::dialogs_surface::Surf;
use crate::scenario::Harness;
use serde_json::{Value, json};
use solidcraft_engine::doc::{Direction, Extent, FeatureKind};
use solidcraft_engine::kernel::DraftCorner;

/// A 10 mm square on XY under a lid whose bottom is at z = 20, extruded as the feature "Wall"
/// (the body "Sheet") with `params`.
fn walls(params: Value) -> Harness {
    walls_in(Harness::new(), params)
}

/// [`walls`] in the design of `h`.
fn walls_in(mut h: Harness, params: Value) -> Harness {
    h.app.run("solid.box", json!({"corner":[-5,-5,20],"length":20,"width":20,"height":4,"body_name":"Lid"})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Base"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let mut p = json!({"sketch":"Base","name":"Wall","body_name":"Sheet"});
    p.as_object_mut().unwrap().extend(params.as_object().unwrap().clone());
    h.app.run("surface.extrude", p).unwrap();
    h.frames(4);
    h
}

/// A line from x = 20 to 30 turned about Z as the feature "Wall" (the body "Sheet") with `params`.
fn fan(params: Value) -> Harness {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XZ","name":"Base"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[20,0],[30,0]],"ids":["l1"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let mut p = json!({"sketch":"Base","curves":["l1"],"axis":"Z","name":"Wall","body_name":"Sheet"});
    p.as_object_mut().unwrap().extend(params.as_object().unwrap().clone());
    h.app.run("surface.revolve", p).unwrap();
    h.frames(4);
    h
}

fn open(h: &mut Harness) {
    h.step(&json!({"call":"ui.editFeature","params":{"feature":"Wall"}})).unwrap();
    h.frames(8);
}

fn ok(h: &mut Harness) {
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    h.frames(4);
}

fn choose(h: &mut Harness, row: &str, option: &str) {
    h.step(&json!({"click":{"handle":format!("dialog:{row}")}})).unwrap();
    pick(h, row, option);
}

/// The option of a row whose choices stand side by side.
fn pick(h: &mut Harness, row: &str, option: &str) {
    h.step(&json!({"click":{"handle":format!("dialog:{row}:{option}")}})).unwrap();
    h.frames(3);
}

fn type_in(h: &mut Harness, row: &str, text: &str) {
    h.step(&json!({"click":{"handle":format!("dialog:{row}")}})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":text})).unwrap();
    h.frames(2);
}

fn shown(h: &mut Harness, row: &str) -> bool {
    h.at(&json!({"handle":format!("dialog:{row}")})).is_ok()
}

fn saved(h: &Harness) -> FeatureKind {
    h.app.session.doc.find_feature("Wall").unwrap().kind.clone()
}

fn extent(h: &Harness) -> Extent {
    match saved(h) {
        FeatureKind::SurfaceExtrude { extent, .. } => extent,
        other => panic!("surface extrude: {other:?}"),
    }
}

/// What the surface extrude's rows save. Its profiles are left out: a whole sketch comes back from
/// the window as the profiles picked in it.
fn values(h: &Harness) -> (Extent, bool, bool) {
    match saved(h) {
        FeatureKind::SurfaceExtrude { extent, to_next, whole_curves, .. } => (extent, to_next, whole_curves),
        other => panic!("surface extrude: {other:?}"),
    }
}

/// The surface revolve's second angle and whether it is symmetric.
fn turn(h: &Harness) -> (Option<String>, bool) {
    match saved(h) {
        FeatureKind::SurfaceRevolve { angle2, symmetric, .. } => (angle2.map(|a| a.to_string()), symmetric),
        other => panic!("surface revolve: {other:?}"),
    }
}

fn direction(h: &Harness) -> usize {
    match &h.app.dialog {
        Some(Dialog { kind: Kind::Surface(Surf::Extrude { direction, .. }), .. }) => *direction,
        _ => panic!("surface extrude dialog"),
    }
}

/// The sheet's lowest and highest z.
fn heights(h: &Harness) -> (f64, f64) {
    let state = h.app.session.world_state().unwrap();
    let bb = solidcraft_engine::kernel::measure(&state.body("Sheet").unwrap().body).unwrap().bbox;
    (bb.min.z, bb.max.z)
}

fn assert_heights(h: &Harness, low: f64, high: f64) {
    let (min, max) = heights(h);
    assert!((min - low).abs() < 1e-6 && (max - high).abs() < 1e-6, "{min} to {max}, expected {low} to {high}");
}

fn length(h: &Harness, text: Option<&str>) -> Option<f64> {
    text.map(|t| h.app.session.doc.eval(t, solidcraft_engine::doc::expr::Kind::Length).unwrap())
}

/// Two Sides shows Distance 2 and Reverse Direction and hides the taper; OK saves the second
/// distance; One Side takes the rows and the saved distance away, and it stays away.
#[test]
fn surface_extrude_two_sides_adds_a_second_distance_and_one_side_takes_it_off() {
    let mut h = walls(json!({"distance":"10 mm"}));
    open(&mut h);
    assert!(!shown(&mut h, "Distance 2") && !shown(&mut h, "Reverse Direction") && shown(&mut h, "Taper Angle"));
    choose(&mut h, "Direction", "Two Sides");
    assert_eq!(direction(&h), TWO_SIDES);
    assert!(shown(&mut h, "Distance 2") && shown(&mut h, "Reverse Direction") && !shown(&mut h, "Taper Angle"));
    type_in(&mut h, "Distance 2", "4 mm");
    ok(&mut h);
    assert_eq!(length(&h, extent(&h).distance2.as_deref()), Some(4.0));
    assert_heights(&h, -4.0, 10.0);

    // Opened again it shows the second side; Reverse Direction swaps the sides.
    open(&mut h);
    assert_eq!(direction(&h), TWO_SIDES);
    h.step(&json!({"click":{"handle":"dialog:Reverse Direction"}})).unwrap();
    h.frames(3);
    assert_eq!(direction(&h), TWO_SIDES_REVERSED);
    ok(&mut h);
    assert_eq!(extent(&h).direction, Direction::Negative);
    assert_heights(&h, -10.0, 4.0);

    open(&mut h);
    assert_eq!(direction(&h), TWO_SIDES_REVERSED);
    choose(&mut h, "Direction", "One Side");
    assert!(!shown(&mut h, "Distance 2") && !shown(&mut h, "Reverse Direction") && shown(&mut h, "Taper Angle"));
    ok(&mut h);
    assert_eq!(extent(&h).distance2, None);
    assert_heights(&h, 0.0, 10.0);
    open(&mut h);
    assert_eq!(direction(&h), 0, "One Side stays");
    ok(&mut h);
    assert_eq!(extent(&h).distance2, None);
}

/// Two Sides picked at Flipped keeps the first side where it was.
#[test]
fn surface_extrude_two_sides_from_flipped_keeps_the_first_side() {
    let mut h = walls(json!({"distance":"10 mm","direction":"negative"}));
    open(&mut h);
    choose(&mut h, "Direction", "Two Sides");
    assert_eq!(direction(&h), TWO_SIDES_REVERSED);
    type_in(&mut h, "Distance 2", "3 mm");
    ok(&mut h);
    assert_heights(&h, -10.0, 3.0);
}

/// Surface extrudes saved by a script open showing what they have, and OK with nothing changed
/// saves the same extent.
#[test]
fn surface_extrude_opened_and_closed_keeps_every_saved_value() {
    for (params, side) in [
        (json!({"distance":"10 mm","distance2":"4 mm"}), TWO_SIDES),
        (json!({"distance":"10 mm","distance2":"4 mm","direction":"negative","start_offset":"3 mm"}), TWO_SIDES_REVERSED),
        (json!({"distance":"10 mm","direction":"symmetric","start_offset":"-2 mm"}), 1),
        (json!({"distance":"10 mm","taper":"5 deg"}), 0),
        (json!({"distance":"10 mm","direction":"negative","taper":"5 deg","corner":"round"}), 2),
        (json!({"distance":"10 mm","corner":"tangent"}), 0),
        (json!({"to":[5,5,20],"distance2":"4 mm"}), TWO_SIDES),
        (json!({"to":[5,5,20],"distance2":"4 mm","direction":"negative"}), TWO_SIDES_REVERSED),
        (json!({"to_next":true,"start_offset":"2 mm"}), 0),
        (json!({"distance":"10 mm","distance2":"4 mm","direction":"symmetric"}), TWO_SIDES),
        (json!({"to":[5,5,20],"distance2":"4 mm","direction":"symmetric"}), TWO_SIDES),
        (json!({"distance":"10 mm","distance2":"4 mm","taper":"0 deg"}), TWO_SIDES),
        (json!({"distance":"10 mm","direction":"symmetric","taper":"0 deg"}), 1),
        (json!({"to":[5,5,20],"taper":"0 deg"}), 0),
        (json!({"to_next":true,"taper":"0 deg"}), 0),
    ] {
        let mut h = walls(params.clone());
        let before = values(&h);
        open(&mut h);
        assert_eq!(direction(&h), side, "{params}");
        assert_eq!(shown(&mut h, "Distance 2"), params.get("distance2").is_some(), "{params}");
        assert_eq!(shown(&mut h, "Offset"), params.get("start_offset").is_some(), "{params}: a start in use is open");
        assert_eq!(shown(&mut h, "Taper Angle up"), params.get("taper").is_some() || side == 0 && params.get("distance").is_some(), "{params}");
        let leans = params.get("taper").is_some_and(|t| t != "0 deg");
        assert_eq!(shown(&mut h, "Corners"), leans || params.get("corner").is_some(), "{params}");
        ok(&mut h);
        assert_eq!(values(&h), before, "{params}");
    }
}

/// What a saved feature carries along does not hold the rows back: a symmetric one with a second
/// distance takes the side chosen, and a zero taper beside a second distance can be cleared.
#[test]
fn surface_extrude_saved_symmetric_and_zero_taper_can_be_changed() {
    let symmetric = json!({"distance":"10 mm","distance2":"4 mm","direction":"symmetric"});
    for (side, saves) in [("One Side", Direction::Positive), ("Symmetric", Direction::Symmetric), ("Flipped", Direction::Negative)] {
        let mut h = walls(symmetric.clone());
        open(&mut h);
        choose(&mut h, "Direction", side);
        ok(&mut h);
        assert_eq!((extent(&h).direction, extent(&h).distance2), (saves, None), "{side}");
    }
    let mut h = walls(symmetric);
    open(&mut h);
    h.step(&json!({"click":{"handle":"dialog:Reverse Direction"}})).unwrap();
    h.frames(3);
    ok(&mut h);
    assert_eq!(extent(&h).direction, Direction::Negative);
    assert_heights(&h, -10.0, 4.0);

    // To Object saved as negative, then a distance with the sides swapped back.
    let mut h = walls(json!({"to":[5,5,20],"distance2":"4 mm","direction":"negative"}));
    open(&mut h);
    choose(&mut h, "Extent Type", "Distance");
    type_in(&mut h, "Distance", "10 mm");
    h.step(&json!({"click":{"handle":"dialog:Reverse Direction"}})).unwrap();
    h.frames(3);
    ok(&mut h);
    assert_eq!(extent(&h).direction, Direction::Positive);
    assert_heights(&h, -4.0, 10.0);

    let mut h = walls(json!({"distance":"10 mm","distance2":"4 mm","taper":"0 deg"}));
    open(&mut h);
    h.step(&json!({"click":{"handle":"dialog:Taper Angle"}})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"key":"Backspace"})).unwrap();
    ok(&mut h);
    assert_eq!(extent(&h).taper, None);
}

/// To Object takes a second side too: One Side and Two Sides, the second distance going away from
/// the object, and One Side takes it off.
#[test]
fn surface_extrude_to_object_shows_and_drops_its_second_side() {
    let mut h = walls(json!({"to":[5,5,20],"distance2":"4 mm"}));
    assert_heights(&h, -4.0, 20.0);
    open(&mut h);
    type_in(&mut h, "Distance 2", "6 mm");
    ok(&mut h);
    assert_heights(&h, -6.0, 20.0);
    open(&mut h);
    pick(&mut h, "Direction", "One Side");
    assert!(!shown(&mut h, "Distance 2"));
    ok(&mut h);
    assert_eq!(extent(&h).distance2, None);
    assert_heights(&h, 0.0, 20.0);
    // To Next takes no second side.
    open(&mut h);
    pick(&mut h, "Direction", "Two Sides");
    assert!(shown(&mut h, "Distance 2"));
    choose(&mut h, "Extent Type", "To Next");
    assert!(!shown(&mut h, "Distance 2"));
    ok(&mut h);
    assert_eq!(extent(&h).distance2, None);
    assert_heights(&h, 0.0, 20.0);
}

/// Start, in Advanced as Extrude's is: Offset shows its length and the walls begin there; Profile
/// Plane takes a saved one off, and it stays off.
#[test]
fn surface_extrude_starts_at_an_offset_and_goes_back_to_the_profile_plane() {
    let mut h = walls(json!({"distance":"10 mm"}));
    open(&mut h);
    assert!(!shown(&mut h, "Start") && !shown(&mut h, "Offset"), "Advanced is folded while nothing in it is used");
    h.step(&json!({"click":{"handle":"dialog:section:Advanced"}})).unwrap();
    h.frames(3);
    assert!(shown(&mut h, "Start") && !shown(&mut h, "Offset"));
    h.step(&json!({"click":{"handle":"dialog:Start"}})).unwrap();
    assert!(shown(&mut h, "Start:Offset") && !shown(&mut h, "Start:From Object"));
    pick(&mut h, "Start", "Offset");
    type_in(&mut h, "Offset", "3 mm");
    ok(&mut h);
    assert_eq!(length(&h, extent(&h).start_offset.as_deref()), Some(3.0));
    assert_heights(&h, 3.0, 13.0);
    open(&mut h);
    assert!(shown(&mut h, "Offset"));
    choose(&mut h, "Start", "Profile Plane");
    assert!(!shown(&mut h, "Offset"));
    ok(&mut h);
    assert_eq!(extent(&h).start_offset, None);
    assert_heights(&h, 0.0, 10.0);
    open(&mut h);
    ok(&mut h);
    assert_eq!(extent(&h).start_offset, None, "the start stays off");
}

/// The window remembers Advanced as it was left, folded by a plain extrude too: one saved with a
/// start opens it once, leaves it folded after that if the user folds it, and opens it again the
/// next time it is edited. A start remembered for a new extrude opens it as well.
#[test]
fn surface_extrude_opens_advanced_for_a_saved_start_after_a_plain_one_left_it_folded() {
    let mut h = walls(json!({"distance":"10 mm"}));
    h.app.run("surface.extrude", json!({"sketch":"Base","distance":"10 mm","start_offset":"3 mm","name":"Raised","body_name":"High"})).unwrap();
    h.frames(4);
    let edit = |h: &mut Harness, feature: &str| {
        h.step(&json!({"call":"ui.editFeature","params":{"feature":feature}})).unwrap();
        h.frames(8);
    };
    edit(&mut h, "Wall");
    assert!(!shown(&mut h, "Start"), "a plain extrude leaves Advanced folded");
    h.step(&json!({"widget":"Cancel"})).unwrap();
    h.frames(4);

    for _ in 0..2 {
        edit(&mut h, "Raised");
        assert!(shown(&mut h, "Start") && shown(&mut h, "Offset"), "the saved start is in view");
        h.step(&json!({"click":{"handle":"dialog:section:Advanced"}})).unwrap();
        h.frames(8);
        assert!(!shown(&mut h, "Start") && !shown(&mut h, "Offset"), "folded by the user, it stays folded");
        ok(&mut h);
        let FeatureKind::SurfaceExtrude { extent, .. } = &h.app.session.doc.find_feature("Raised").unwrap().kind else { panic!("surface extrude") };
        assert_eq!(extent.start_offset.as_deref(), Some("3 mm"));
    }

    h.app.preferences.remember_dialog_values = true;
    edit(&mut h, "Raised");
    let raised = h.app.dialog.clone().unwrap();
    h.step(&json!({"click":{"handle":"dialog:section:Advanced"}})).unwrap();
    h.step(&json!({"widget":"Cancel"})).unwrap();
    h.frames(4);
    crate::dialogs::remember(&mut h.app, &raised);
    h.step(&json!({"start":"surface.extrude"})).unwrap();
    h.frames(8);
    assert!(shown(&mut h, "Offset"), "the remembered start is in view");
}

/// Corners shows while the taper leans the walls. Automatic saves no rule; a saved rule can be
/// changed but, as the command cannot take it off, Automatic is not offered then.
#[test]
fn surface_extrude_taper_corners_show_with_a_taper() {
    let mut h = walls(json!({"distance":"10 mm"}));
    open(&mut h);
    assert!(!shown(&mut h, "Corners"), "no taper, no corners");
    h.step(&json!({"click":{"handle":"dialog:Taper Angle up"}})).unwrap();
    h.frames(3);
    assert!(shown(&mut h, "Corners"));
    ok(&mut h);
    assert!(extent(&h).taper.is_some());
    assert_eq!(extent(&h).corner, None, "Automatic leaves the rule to the command");

    open(&mut h);
    choose(&mut h, "Corners", "Round");
    ok(&mut h);
    assert_eq!(extent(&h).corner, Some(DraftCorner::Round));

    open(&mut h);
    h.step(&json!({"click":{"handle":"dialog:Corners"}})).unwrap();
    assert!(!shown(&mut h, "Corners:Automatic") && shown(&mut h, "Corners:Round"));
    pick(&mut h, "Corners", "ui.continuity_tangent");
    ok(&mut h);
    assert_eq!(extent(&h).corner, Some(DraftCorner::Tangent));

    // Back at no taper on a new feature the row goes, and nothing is sent for it.
    let mut h = walls(json!({"distance":"10 mm"}));
    open(&mut h);
    h.step(&json!({"click":{"handle":"dialog:Taper Angle up"}})).unwrap();
    h.frames(3);
    choose(&mut h, "Corners", "Round");
    h.step(&json!({"click":{"handle":"dialog:Taper Angle down"}})).unwrap();
    h.frames(3);
    assert!(!shown(&mut h, "Corners"));
    ok(&mut h);
    assert_eq!(extent(&h).corner, None);
}

/// The arrow `handle` of profiles about (5, 5) ends at the height `z`.
fn assert_tip(h: &mut Harness, handle: &str, z: f64) {
    let tip = h.at(&json!({"world":[5,5,z]})).unwrap();
    let at = h.at(&json!({"handle":handle})).unwrap_or_else(|_| panic!("{handle} is shown"));
    assert!((at[0] - tip[0]).abs() < 1.0 && (at[1] - tip[1]).abs() < 1.0, "{handle}: {at:?} expected {tip:?}");
}

/// The second distance has its own drag arrow, the other way from the first, and both begin at
/// the Start offset. A short arrow is drawn longer than its distance, so both are 10 mm or more.
#[test]
fn surface_extrude_two_sides_has_a_second_arrow_from_the_start() {
    let mut h = walls(json!({"distance":"10 mm","distance2":"14 mm","start_offset":"3 mm"}));
    open(&mut h);
    assert_tip(&mut h, "arrow", 13.0);
    assert_tip(&mut h, "arrow2", -11.0);
    ok(&mut h);
    assert_heights(&h, -11.0, 13.0);
}

/// A To Offset that carries the first side back across the sketch turns the second side round too:
/// its arrow points where the model puts that side, in the solid Extrude's window as well.
#[test]
fn to_object_carried_back_past_the_sketch_turns_the_second_arrow_round() {
    let back = json!({"to":[5,5,20],"to_offset":"-32 mm","distance2":"14 mm"});
    let mut h = walls(back.clone());
    assert_heights(&h, -12.0, 14.0);
    open(&mut h);
    assert_tip(&mut h, "arrow", -12.0);
    assert_tip(&mut h, "arrow2", 14.0);
    ok(&mut h);
    assert_heights(&h, -12.0, 14.0);

    let mut h = walls(json!({"distance":"1 mm"}));
    let mut solid = json!({"sketch":"Base","operation":"new","name":"Block","body_name":"Block"});
    solid.as_object_mut().unwrap().extend(back.as_object().unwrap().clone());
    h.app.run("solid.extrude", solid).unwrap();
    h.frames(4);
    h.step(&json!({"call":"ui.editFeature","params":{"feature":"Block"}})).unwrap();
    h.frames(8);
    assert_tip(&mut h, "arrow2", 14.0);
}

/// Double-clicking the arrow in the view turns the direction round and keeps the distances, as in
/// Extrude: One Side and Flipped swap, and Two Sides' sides do. Symmetric and To Object stay.
#[test]
fn surface_extrude_arrow_double_click_reverses_the_direction() {
    let turn_round = |h: &mut Harness| {
        open(h);
        h.step(&json!({"click":{"handle":"arrow"},"double":true})).unwrap();
        h.frames(2);
        ok(h);
    };
    let mut h = walls(json!({"distance":"10 mm"}));
    turn_round(&mut h);
    assert_heights(&h, -10.0, 0.0);
    turn_round(&mut h);
    assert_heights(&h, 0.0, 10.0);

    let mut h = walls(json!({"distance":"10 mm","distance2":"4 mm"}));
    turn_round(&mut h);
    assert_eq!(extent(&h).direction, Direction::Negative);
    assert_heights(&h, -10.0, 4.0);
    turn_round(&mut h);
    assert_heights(&h, -4.0, 10.0);

    for stays in [json!({"distance":"10 mm","direction":"symmetric"}), json!({"to":[5,5,20]})] {
        let mut h = walls(stays.clone());
        let before = heights(&h);
        open(&mut h);
        let side = direction(&h);
        h.step(&json!({"click":{"handle":"arrow"},"double":true})).unwrap();
        h.frames(2);
        assert_eq!(direction(&h), side, "{stays}");
        ok(&mut h);
        assert_heights(&h, before.0, before.1);
    }
}

/// A zero taper the feature was saved with stays when another extent is chosen, and its row with
/// it; one that leans the walls is hidden there and not sent.
#[test]
fn surface_extrude_saved_zero_taper_stays_when_the_direction_changes() {
    for side in ["Two Sides", "Symmetric"] {
        let mut h = walls(json!({"distance":"10 mm","taper":"0 deg"}));
        open(&mut h);
        choose(&mut h, "Direction", side);
        assert!(shown(&mut h, "Taper Angle"), "{side}");
        ok(&mut h);
        assert_eq!(extent(&h).taper.as_deref(), Some("0 deg"), "{side}");
        // Leaning walls take one side: that taper goes, and comes back with One Side.
        open(&mut h);
        choose(&mut h, "Direction", "One Side");
        h.step(&json!({"click":{"handle":"dialog:Taper Angle up"}})).unwrap();
        h.frames(3);
        choose(&mut h, "Direction", side);
        assert!(!shown(&mut h, "Taper Angle"), "{side}");
        ok(&mut h);
        assert_eq!(extent(&h).taper, None, "{side}");
    }
}

/// A taper written with a parameter that is zero is a zero one too: it stays, as it was written,
/// when Two Sides or Symmetric is chosen. With a parameter that leans the walls it goes,
/// however little: the command takes no taper there but exactly 0.
#[test]
fn surface_extrude_saved_taper_of_a_zero_parameter_stays_when_the_direction_changes() {
    for (angle, stays) in [("0 deg", true), ("5 deg", false), ("0.00000000000001 deg", false)] {
        for side in ["Two Sides", "Symmetric"] {
            let mut h = Harness::new();
            h.app.run("parameters.add", json!({"name":"Lean","expression":angle})).unwrap();
            let mut h = walls_in(h, json!({"distance":"10 mm","taper":"Lean"}));
            assert_eq!(extent(&h).taper.as_deref(), Some("Lean"));
            open(&mut h);
            choose(&mut h, "Direction", side);
            assert_eq!(shown(&mut h, "Taper Angle"), stays, "{side}, {angle}");
            ok(&mut h);
            assert_eq!(extent(&h).taper.as_deref(), stays.then_some("Lean"), "{side}, {angle}");
        }
    }
}

/// An angle typed into the row a saved zero taper keeps beside Two Sides is not dropped in
/// silence: the window stays open with the command's reason, and zero again is accepted.
#[test]
fn surface_extrude_angle_typed_beside_two_sides_is_refused_with_its_reason() {
    let mut h = walls(json!({"distance":"10 mm","distance2":"4 mm","taper":"0 deg"}));
    let before = values(&h);
    open(&mut h);
    type_in(&mut h, "Taper Angle", "5 deg");
    let mut why = None;
    for _ in 0..200 {
        h.frames(1);
        h.step(&json!({"widget":"OK"})).unwrap();
        let d = h.app.dialog.as_ref().expect("the window stays open");
        why = d.error.clone().or_else(|| h.app.preview.error.clone());
        if why.is_some() {
            break;
        }
    }
    let why = why.expect("the window says why");
    assert!(why.contains("taper") && why.contains("two-sided"), "{why}");
    assert!(shown(&mut h, "Taper Angle"), "the angle stays in view");
    assert_eq!(values(&h), before, "nothing changed");
    type_in(&mut h, "Taper Angle", "0 deg");
    h.frames(8);
    ok(&mut h);
    assert_eq!(values(&h), before);
}

/// A curved face takes no second side, so To Object offers none there. Two Sides chosen before the
/// face stays in view, to be taken off.
#[test]
fn surface_extrude_to_a_curved_face_offers_no_second_side() {
    let mut h = walls(json!({"to":[5,5,20]}));
    open(&mut h);
    assert!(shown(&mut h, "Direction:Two Sides"), "a flat face square to the sketch takes one");
    h.step(&json!({"widget":"Cancel"})).unwrap();
    h.frames(4);

    h.app.run("solid.sphere", json!({"center":[5,5,-30],"radius":15,"body_name":"Ball"})).unwrap();
    h.app.run("surface.extrude", json!({"sketch":"Base","to":[-2.2,-0.4,-18],"name":"Skirt","body_name":"Skirt"})).unwrap();
    h.frames(4);
    h.step(&json!({"call":"ui.editFeature","params":{"feature":"Skirt"}})).unwrap();
    h.frames(8);
    assert!(!shown(&mut h, "Direction:Two Sides"));
    choose(&mut h, "Extent Type", "Distance");
    choose(&mut h, "Direction", "Two Sides");
    choose(&mut h, "Extent Type", "To Object");
    assert!(shown(&mut h, "Direction:Two Sides") && shown(&mut h, "Distance 2"), "what is chosen stays in view");
    pick(&mut h, "Direction", "One Side");
    assert!(!shown(&mut h, "Direction:Two Sides") && !shown(&mut h, "Distance 2"));
    ok(&mut h);
    let FeatureKind::SurfaceExtrude { extent, .. } = &h.app.session.doc.find_feature("Skirt").unwrap().kind else { panic!("surface extrude") };
    assert!(extent.to.is_some() && extent.distance2.is_none());
}

/// In an inch design the new lengths start in inches and what is typed is saved in them.
#[test]
fn surface_extrude_second_distance_follows_the_designs_unit() {
    let mut h = Harness::new();
    h.app.run("document.units", json!({"units":"in"})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Base"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("surface.extrude", json!({"sketch":"Base","distance":"1 in","name":"Wall","body_name":"Sheet"})).unwrap();
    h.frames(4);
    open(&mut h);
    choose(&mut h, "Direction", "Two Sides");
    type_in(&mut h, "Distance 2", "2");
    ok(&mut h);
    assert_heights(&h, -50.8, 25.4);
}

/// Surface Revolve's Two Sides shows Angle 2 and saves it; Symmetric and One Side take it off.
#[test]
fn surface_revolve_two_sides_adds_a_second_angle() {
    let mut h = fan(json!({"angle":"60 deg"}));
    open(&mut h);
    assert!(!shown(&mut h, "Angle 2"));
    choose(&mut h, "Direction", "Two Sides");
    assert!(shown(&mut h, "Angle 2"));
    type_in(&mut h, "Angle 2", "30 deg");
    ok(&mut h);
    assert_eq!(turn(&h), (Some("30 deg".into()), false));
    for (side, symmetric) in [("Symmetric", true), ("One Side", false)] {
        let mut h = fan(json!({"angle":"60 deg","angle2":"30 deg"}));
        open(&mut h);
        choose(&mut h, "Direction", side);
        assert!(!shown(&mut h, "Angle 2"), "{side}");
        ok(&mut h);
        assert_eq!(turn(&h), (None, symmetric), "{side}");
        open(&mut h);
        assert!(!shown(&mut h, "Angle 2"), "{side} stays");
        ok(&mut h);
        assert_eq!(turn(&h), (None, symmetric), "{side}");
    }
}

/// Surface revolves saved by a script open showing their second angle, and OK with nothing
/// changed saves the same feature, one saved with both a second angle and Symmetric too.
#[test]
fn surface_revolve_opened_and_closed_keeps_every_saved_value() {
    for params in [
        json!({"angle":"60 deg"}),
        json!({"angle":"60 deg","symmetric":true}),
        json!({"angle":"60 deg","angle2":"30 deg"}),
        json!({"angle":"60 deg","angle2":"30 deg","symmetric":true}),
    ] {
        let mut h = fan(params.clone());
        let before = saved(&h);
        open(&mut h);
        assert_eq!(shown(&mut h, "Angle 2"), params.get("angle2").is_some(), "{params}");
        ok(&mut h);
        assert_eq!(saved(&h), before, "{params}");
    }
}
