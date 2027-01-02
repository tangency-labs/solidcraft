//! Surface Loft's Closed switch: when it shows, what OK saves, what it hides, and saved lofts
//! opened and closed.
use crate::dialogs::{Dialog, Kind};
use crate::dialogs_surface::Surf;
use crate::scenario::{Harness, handle_at, rect_of};
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::FeatureKind;
use solidcraft_engine::kernel::Continuity;

const CLOSED: &str = "ui.surface_loft_closed";

/// Four circles of radius 5, 50 from Z and a quarter turn apart, as the sketches `C0` to `C3`; their ids.
fn ring(h: &mut Harness) -> Vec<u64> {
    [("C0", "XZ", 50), ("C1", "YZ", 50), ("C2", "XZ", -50), ("C3", "YZ", -50)]
        .into_iter()
        .map(|(name, plane, x)| {
            h.app.run("sketch.create", json!({"plane": plane, "name": name})).unwrap();
            h.app.run("sketch.circle.center", json!({"center": [x, 0], "radius": 5, "id": "c"})).unwrap();
            h.app.run("sketch.finish", json!({})).unwrap();
            h.app.session.doc.find_feature(name).unwrap().id
        })
        .collect()
}

/// The loft through the ring's circles as the feature and body `name`, made by a script with `params`.
fn scripted(h: &mut Harness, name: &str, params: &Value) {
    let mut p = json!({"sections": [{"sketch": "C0"}, {"sketch": "C1"}, {"sketch": "C2"}, {"sketch": "C3"}], "name": name, "body_name": name});
    p.as_object_mut().unwrap().extend(params.as_object().unwrap().clone());
    h.app.run("surface.loft", p).unwrap();
    h.frames(4);
}

fn new_loft(h: &mut Harness, sections: Vec<Sel>) {
    h.step(&json!({"call":"ui.start","params":{"command":"surface.loft"}})).unwrap();
    h.frames(3);
    h.app.dialog.as_mut().unwrap().inputs[0].items = sections;
    h.frames(3);
}

fn edit(h: &mut Harness, feature: &str) {
    h.step(&json!({"call":"ui.editFeature","params":{"feature":feature}})).unwrap();
    h.frames(8);
}

fn ok(h: &mut Harness) {
    h.frames(2);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?} {:?}", h.app.dialog.as_ref().map(|d| &d.error), h.app.session.log);
    h.frames(4);
}

fn click_closed(h: &mut Harness) {
    h.step(&json!({"click":{"handle":format!("dialog:{CLOSED}")}})).unwrap();
    h.frames(3);
}

/// Whether the form draws `row`, also where the card has to be scrolled to it.
fn shown(row: &str) -> bool {
    ["row", "widget"].iter().any(|kind| rect_of(&format!("dialog:{kind}:{row}")).is_some()) || handle_at(&format!("dialog:{row}")).is_some()
}

fn is_on(h: &Harness) -> bool {
    match &h.app.dialog {
        Some(Dialog { kind: Kind::Surface(Surf::Loft { closed, .. }), .. }) => *closed,
        _ => panic!("a Surface Loft"),
    }
}

fn set_continuity(h: &mut Harness, ends: [Continuity; 2]) {
    let Some(Dialog { kind: Kind::Surface(Surf::Loft { continuity, .. }), .. }) = &mut h.app.dialog else { panic!("a Surface Loft") };
    *continuity = ends;
    h.frames(3);
}

/// What OK would run for a new loft.
fn sent(h: &Harness) -> Value {
    crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1.clone()
}

fn saved(h: &Harness, name: &str) -> FeatureKind {
    h.app.session.doc.find_feature(name).unwrap().kind.clone()
}

fn saved_closed(h: &Harness, name: &str) -> bool {
    match saved(h, name) {
        FeatureKind::SurfaceLoft { closed, .. } => closed,
        other => panic!("a surface loft: {other:?}"),
    }
}

fn profile(sketch: u64) -> Sel {
    Sel::Profile { sketch, index: 0 }
}

/// The switch waits for three sections. On, the two ends' continuity goes, as the loft has no
/// ends, and OK makes the same closed sheet as the command does. Turned off, the loft is open
/// again, and stays so when it is opened once more.
#[test]
fn a_surface_loft_is_closed_and_opened_again_from_its_window() {
    let mut h = Harness::new();
    let rings = ring(&mut h);
    scripted(&mut h, "Script", &json!({"closed": true}));
    new_loft(&mut h, vec![profile(rings[0]), profile(rings[1])]);
    assert!(!shown(CLOSED), "two sections close only onto themselves");
    h.app.dialog.as_mut().unwrap().inputs[0].items = rings.iter().copied().map(profile).collect();
    h.frames(3);
    assert!(shown(CLOSED) && shown("Start continuity") && shown("End continuity"));
    assert_eq!(sent(&h)["closed"], json!(false));
    click_closed(&mut h);
    assert!(is_on(&h) && shown(CLOSED));
    assert!(!shown("Start continuity") && !shown("End continuity"), "a closed loft has no ends");
    assert_eq!(sent(&h)["closed"], json!(true));
    ok(&mut h);
    let name = h.app.session.doc.features.last().unwrap().name.clone();
    assert!(saved_closed(&h, &name));
    let state = h.app.session.world_state().unwrap();
    let areas: Vec<f64> = state.bodies.iter().map(|b| solidcraft_engine::kernel::measure(&b.body).unwrap().area).collect();
    assert_eq!(areas.len(), 2, "the script's and the window's");
    assert!((areas[0] - areas[1]).abs() < 1e-9 * areas[0], "{areas:?}");

    edit(&mut h, &name);
    assert!(is_on(&h));
    click_closed(&mut h);
    assert!(shown("Start continuity") && shown("End continuity"));
    ok(&mut h);
    assert!(!saved_closed(&h, &name));
    edit(&mut h, &name);
    assert!(!is_on(&h), "off stays off");
    ok(&mut h);
    assert!(!saved_closed(&h, &name));
}

/// Lofts saved by a script, closed or not, stay exactly as they were when opened and closed with OK.
#[test]
fn a_saved_surface_loft_opened_and_closed_with_ok_keeps_closed_as_it_was() {
    for params in [json!({"closed": true}), json!({}), json!({"continuity": ["g1", "g0"]}), json!({"keep_between": [1, 2]})] {
        let mut h = Harness::new();
        ring(&mut h);
        scripted(&mut h, "Loft", &params);
        let before = saved(&h, "Loft");
        edit(&mut h, "Loft");
        assert_eq!(is_on(&h), params.get("closed").is_some(), "{params}");
        ok(&mut h);
        assert_eq!(saved(&h, "Loft"), before, "{params}");
    }
}

/// The switch shows only where the loft can close: not with an end above Position, not with a guide
/// rail, not through curves drawn in 3D sketches. While it is on it stays, to be turned off.
#[test]
fn surface_loft_closed_shows_only_where_the_loft_can_close() {
    let mut h = Harness::new();
    let rings = ring(&mut h);
    h.app.run("sketch.create", json!({"plane": "XY", "name": "R"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 55, "id": "round"})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let rail = Sel::SketchCurve { id: "round".into(), sketch: Some(h.app.session.doc.find_feature("R").unwrap().id) };
    new_loft(&mut h, rings.iter().copied().map(profile).collect());
    assert!(shown(CLOSED));
    for ends in [[Continuity::G1, Continuity::G0], [Continuity::G0, Continuity::G2]] {
        set_continuity(&mut h, ends);
        assert!(!shown(CLOSED), "{ends:?}");
    }
    set_continuity(&mut h, [Continuity::G0; 2]);
    assert!(shown(CLOSED));
    h.app.dialog.as_mut().unwrap().inputs[1].items = vec![rail.clone()];
    h.frames(3);
    assert!(!shown(CLOSED), "a guide rail");
    h.app.dialog.as_mut().unwrap().inputs[1].items.clear();
    h.frames(3);
    click_closed(&mut h);
    h.app.dialog.as_mut().unwrap().inputs[1].items = vec![rail];
    h.frames(3);
    assert!(is_on(&h) && shown(CLOSED), "on, it can be turned off");

    let mut h = Harness::new();
    let mut picks = Vec::new();
    for (name, z) in [("Lo", 0), ("Mid", 15), ("Hi", 30)] {
        h.app.run("sketch.create3d", json!({"name": name})).unwrap();
        let made = h.app.run("sketch.line3d", json!({"points": [[0, z, z], [10, z, z]]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let sketch = h.app.session.doc.find_feature(name).unwrap().id;
        picks.push(Sel::SketchCurve { id: made["curves"][0].as_str().unwrap().into(), sketch: Some(sketch) });
    }
    new_loft(&mut h, picks);
    assert!(!shown(CLOSED), "3D sketches");
}

/// A loft kept between two sections does not close, and a closed one is not cut at its sections:
/// each switch hides the other, and the values stay their own.
#[test]
fn surface_loft_closed_and_keep_part_between_sections_hide_each_other() {
    const KEEP: &str = "ui.surface_loft_keep_between";
    let mut h = Harness::new();
    let rings = ring(&mut h);
    new_loft(&mut h, rings.into_iter().map(profile).collect());
    let keep = |h: &mut Harness, kept: Option<[usize; 2]>| {
        let Some(Dialog { kind: Kind::Surface(Surf::Loft { keep_between, .. }), .. }) = &mut h.app.dialog else { panic!("a Surface Loft") };
        *keep_between = kept;
        h.frames(3);
    };
    assert!(shown(CLOSED) && shown(KEEP));
    keep(&mut h, Some([1, 2]));
    assert!(!shown(CLOSED) && shown(KEEP), "only a part is kept");
    let p = sent(&h);
    assert_eq!((&p["closed"], &p["keep_between"]), (&json!(false), &json!([1, 2])));
    keep(&mut h, None);
    click_closed(&mut h);
    assert!(is_on(&h) && shown(CLOSED) && !shown(KEEP), "a closed loft is not cut");
    let p = sent(&h);
    assert_eq!((&p["closed"], p.get("keep_between")), (&json!(true), None));
    click_closed(&mut h);
    assert!(shown(CLOSED) && shown(KEEP));
}

/// Connectors and an end angle do not go with a closed loft: with the switch on none are sent, so
/// the loft builds, and the window still holds them for when it is turned off.
#[test]
fn closing_a_surface_loft_leaves_its_connectors_and_end_angles_out() {
    let mut h = Harness::new();
    ring(&mut h);
    let point = json!({"curve": "c", "at": 0.25});
    scripted(&mut h, "Joined", &json!({"connectors": [[point, point, point, point]]}));
    scripted(&mut h, "Leaning", &json!({"leave": [{"angle": 10}, null]}));
    for (name, held) in [("Joined", "connectors"), ("Leaning", "leave")] {
        let before = saved(&h, name);
        edit(&mut h, name);
        let params = sent(&h)["params"][held].clone();
        click_closed(&mut h);
        assert_ne!(sent(&h)["params"][held], params, "{name}: not sent");
        assert!(!shown("ui.loft_start_angle"), "{name}: no ends");
        click_closed(&mut h);
        assert_eq!(sent(&h)["params"][held], params, "{name}: back");
        ok(&mut h);
        assert_eq!(saved(&h, name), before, "{name}");
        edit(&mut h, name);
        click_closed(&mut h);
        ok(&mut h);
        let FeatureKind::SurfaceLoft { closed, connectors, leave, .. } = saved(&h, name) else { panic!("{name}") };
        assert!(closed && connectors.is_empty() && leave.iter().all(Option::is_none), "{name}");
    }
}
