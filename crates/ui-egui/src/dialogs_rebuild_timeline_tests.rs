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
