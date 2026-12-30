//! Rebuild as Timeline (#37828) on the stepped shaft ⌀12 to 10 mm, ⌀8 to 18 mm, with a ⌀4 bore:
//! 416π mm³.

use std::f64::consts::PI;

use serde_json::json;

use super::*;
use crate::context_menu::{self, Target};
use crate::scenario::Harness;

fn shaft(h: &mut Harness) -> String {
    h.app.home.open = false;
    let r = &mut h.app;
    r.run("solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 6, "height": 10, "operation": "new"})).unwrap();
    r.run("solid.cylinder", json!({"base": [0, 0, 10], "axis": [0, 0, 1], "radius": 4, "height": 8, "operation": "join"})).unwrap();
    r.run("solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 2, "height": 18, "operation": "cut"})).unwrap();
    let name = h.app.session.world_state().unwrap().bodies[0].name.clone();
    h.frames(3);
    name
}

fn opened(h: &mut Harness, body: &str) {
    let items = context_menu::items(&h.app, &Target::Body { name: body.into() });
    let item = items.iter().find(|i| i.id == "import.rebuild_timeline").expect("Rebuild as Timeline in the body's menu").clone();
    context_menu::run_item(&mut h.app, &item, egui::Pos2::ZERO);
    read_through(h);
}

fn form(h: &Harness) -> &RebuildForm {
    match &h.app.dialog.as_ref().expect("the window is open").kind {
        Kind::RebuildTimeline(f) => f,
        other => panic!("not Rebuild as Timeline: {other:?}"),
    }
}

/// Frames until nothing is being read.
fn read_through(h: &mut Harness) {
    for _ in 0..2_000 {
        h.frames(1);
        if h.app.dialog.is_none() || (form(h).job.is_none() && form(h).shown.is_some()) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the body was not read: {:?}", h.app.status);
}

fn volume(h: &mut Harness) -> f64 {
    h.app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap()
}

#[test]
fn rebuild_as_timeline_opens_the_matching_result_in_a_tab() {
    let mut h = Harness::new();
    let body = shaft(&mut h);
    let (features, undo) = (h.app.session.doc.features.len(), h.app.session.undo.len());
    opened(&mut h, &body);
    let texts: Vec<String> = form(&h).rows.iter().map(|r| r.text.clone()).collect();
    let want: Vec<String> = [12.0, 8.0, 4.0, 10.0, 18.0].map(|v| length(&h.app, v)).into();
    assert_eq!(texts, want);
    assert!(form(&h).ready(&h.app));
    let tabs = h.app.docs.background().count();
    h.step(&json!({"widget": "OK"})).unwrap();
    h.frames(3);
    assert!(h.app.dialog.is_none(), "{:?}", h.app.status);
    assert_eq!(h.app.docs.background().count(), tabs + 1);
    assert!(h.app.session.doc.param("diameter_2").is_some(), "the new design is shown");
    assert!((volume(&mut h) - 416.0 * PI).abs() < 1e-3);
    // The design the body is in: as it was.
    let source = h.app.docs.background().next().expect("the first design stays open");
    assert_eq!((source.doc.features.len(), source.undo.len()), (features, undo));
}

/// Another value differs from the body and holds OK back; Keep puts the measured one back.
#[test]
fn rebuild_as_timeline_waits_for_a_match() {
    let mut h = Harness::new();
    let body = shaft(&mut h);
    opened(&mut h, &body);
    let Some(Kind::RebuildTimeline(f)) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("no window") };
    f.rows[1].text = "10 mm".into();
    h.frames(1);
    read_through(&mut h);
    assert!(!form(&h).ready(&h.app));
    let answer = form(&h).shown.as_ref().unwrap().answer.clone().unwrap();
    assert_eq!(answer.check.status, TimelineMatch::Differs);
    let differing = form(&h).clone();
    assert!(run(&mut h.app, &differing).is_err(), "nothing opens");
    let Some(Kind::RebuildTimeline(f)) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("no window") };
    let proposed = f.rows[1].proposed.clone();
    f.rows[1].text = proposed;
    f.rows[1].keep = true;
    h.frames(1);
    read_through(&mut h);
    assert!(form(&h).ready(&h.app));
    assert_eq!(form(&h).shown.as_ref().unwrap().params["keep"], json!(["diameter_2"]));
}

/// A part that is not turned says so, and marks what the section does not explain.
#[test]
fn rebuild_as_timeline_names_what_it_cannot_explain() {
    let mut h = Harness::new();
    let body = shaft(&mut h);
    h.app.run("solid.box", json!({"corner": [3, -1, 11], "length": 3, "width": 2, "height": 5, "operation": "cut"})).unwrap();
    h.frames(3);
    opened(&mut h, &body);
    let answer = form(&h).shown.as_ref().unwrap().answer.clone().unwrap();
    assert_eq!(answer.check.status, TimelineMatch::NotChecked);
    assert!(!answer.check.proposal.unresolved.is_empty() && !form(&h).ready(&h.app));
    // The faces that show the axis are lit, and none that is not explained.
    let lit = h.app.highlighted();
    assert!(!lit.is_empty(), "the axis's faces are lit");
    for sel in &lit {
        let Sel::Face { body: of, index, .. } = sel else { panic!("not a face: {sel:?}") };
        assert!(*of == body && answer.check.proposal.unresolved.iter().all(|u| u.face != *index), "{sel:?}");
    }
}

/// Coaxial faces of the body do for the body itself: they stay picked, and the axis is theirs.
#[test]
fn rebuild_as_timeline_starts_from_coaxial_faces() {
    let mut h = Harness::new();
    let body = shaft(&mut h);
    let faces = [[6.0, 0.0, 5.0], [4.0, 0.0, 14.0]]
        .map(|[x, y, z]| crate::dialogs::face_sel(&h.app.session, Vec3::new(x, y, z)).expect("a face there"))
        .to_vec();
    h.app.session.selection.clone_from(&faces);
    let items = context_menu::items(&h.app, &Target::Viewport);
    let item = items.iter().find(|i| i.id == "import.rebuild_timeline").expect("Rebuild as Timeline in the faces' menu").clone();
    context_menu::run_item(&mut h.app, &item, egui::Pos2::ZERO);
    read_through(&mut h);
    let asked = &form(&h).shown.as_ref().unwrap().params;
    assert_eq!(asked["body"], json!(body));
    assert_eq!(asked["faces"].as_array().map(Vec::len), Some(2), "{asked}");
    assert!(form(&h).ready(&h.app));
}

/// The body changes while the window is open: what is measured and proposed changes with it, and
/// what was typed or ticked stays.
#[test]
fn rebuild_as_timeline_measures_a_changed_body_again() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("parameters.add", json!({"name": "journal", "expression": "4 mm"})).unwrap();
    for (z, r, high, operation) in [(0, json!(6), 10, "new"), (10, json!("journal"), 8, "join"), (0, json!(2), 18, "cut")] {
        let part = json!({"base": [0, 0, z], "axis": [0, 0, 1], "radius": r, "height": high, "operation": operation});
        h.app.run("solid.cylinder", part).unwrap();
    }
    let body = h.app.session.world_state().unwrap().bodies[0].name.clone();
    h.frames(3);
    opened(&mut h, &body);
    let Some(Kind::RebuildTimeline(f)) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("no window") };
    f.rows[0].keep = true;
    f.rows[4].text = "17.5 mm".into();
    h.frames(1);
    read_through(&mut h);
    h.app.run("parameters.change", json!({"changes": {"journal": "5 mm"}})).unwrap();
    h.frames(1);
    read_through(&mut h);
    let rows = &form(&h).rows;
    // ⌀10 in place of ⌀8, and nothing else.
    for (row, want) in rows.iter().zip([12.0, 10.0, 4.0, 10.0, 18.0]) {
        assert!((row.measured - want).abs() < 1e-6, "{row:?}, not {want}");
    }
    assert!(rows[1].text == length(&h.app, 10.0) && !rows[1].keep, "{:?}", rows[1]);
    assert!(rows[0].keep && rows[4].text == "17.5 mm", "{rows:?}");
    let asked = &form(&h).shown.as_ref().unwrap().params;
    assert_eq!((&asked["keep"], &asked["values"]), (&json!(["diameter_1"]), &json!({"total_length": 17.5})));
}

/// No tab free: the result waits, and opens once there is one.
#[test]
fn rebuild_as_timeline_keeps_its_result_until_a_tab_is_free() {
    let mut h = Harness::new();
    let body = shaft(&mut h);
    opened(&mut h, &body);
    while h.app.docs.count() < crate::documents::MAX_OPEN {
        crate::documents::open_tab_behind(&mut h.app, Session::default()).unwrap();
    }
    let waiting = form(&h).clone();
    let refused = run(&mut h.app, &waiting).unwrap_err();
    assert!(refused.contains("designs can be open"), "{refused}");
    assert!(form(&h).ready(&h.app));
    let last = h.app.docs.background().last().map(|s| s.uid).and_then(|uid| crate::documents::tab_for_uid(&h.app, uid)).unwrap();
    crate::documents::close_clean_tab(&mut h.app, last, &json!({}), None).unwrap();
    run(&mut h.app, &waiting).unwrap();
    assert!(h.app.session.doc.param("diameter_2").is_some(), "the new design is shown");
}

/// A host that refuses the command refuses it without a file too, from a script and from OK.
#[test]
fn a_host_can_refuse_rebuild_as_timeline() {
    let mut h = Harness::new();
    let body = shaft(&mut h);
    opened(&mut h, &body);
    let tabs = h.app.docs.count();
    h.app.session.set_command_check(Some(Arc::new(|id, _, _| if id == "import.rebuild_timeline" { Err("not here".into()) } else { Ok(()) })));
    let waiting = form(&h).clone();
    assert!(run(&mut h.app, &waiting).unwrap_err().contains("not here"));
    assert!(h.app.run("import.rebuild_timeline", json!({"body": body})).unwrap_err().contains("not here"));
    assert_eq!(h.app.docs.count(), tabs);
    h.app.session.set_command_check(None);
    run(&mut h.app, &waiting).unwrap();
    assert_eq!(h.app.docs.count(), tabs + 1);
}
