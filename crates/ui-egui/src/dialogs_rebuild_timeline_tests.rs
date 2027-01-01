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

/// A part that is not turned, with a dimple no step makes, says so, and marks what is not explained.
#[test]
fn rebuild_as_timeline_names_what_it_cannot_explain() {
    let mut h = Harness::new();
    let body = shaft(&mut h);
    h.app.run("solid.sphere", json!({"center": [5, 0, 14], "radius": 2, "operation": "cut"})).unwrap();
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

/// #37754's plate: 40 x 24 x 10 mm, one corner rounded at R3, a 6 mm bore at (12, 12) as deep as
/// `deep`. Where `mesh`, read back from an STL.
fn plate(h: &mut Harness, deep: f64, mesh: bool) -> String {
    plate_with(h, deep, mesh, None)
}

/// The same with a hollow of a ball about `ball` besides.
fn plate_with(h: &mut Harness, deep: f64, mesh: bool, ball: Option<[f64; 3]>) -> String {
    h.app.home.open = false;
    let path = h.dir.join("plate.stl");
    let r = &mut h.app;
    r.run("solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 24, "height": 10, "operation": "new"})).unwrap();
    r.run("solid.fillet", json!({"edges": [[40, 0, 5]], "radius": 3})).unwrap();
    r.run("solid.cylinder", json!({"base": [12, 12, 10], "axis": [0, 0, -1], "radius": 3, "height": deep, "operation": "cut"})).unwrap();
    if let Some(center) = ball {
        r.run("solid.sphere", json!({"center": center, "radius": 3, "operation": "cut"})).unwrap();
    }
    if mesh {
        let stl = json!({"path": path.to_str().unwrap()});
        r.run("file.export_stl", stl.clone()).unwrap();
        r.run("file.new", json!({})).unwrap();
        r.run("file.insert_mesh", stl).unwrap();
    }
    let name = h.app.session.world_state().unwrap().bodies[0].name.clone();
    h.frames(3);
    name
}

fn edit_form(h: &mut Harness, edit: impl FnOnce(&mut RebuildForm)) {
    let Some(Kind::RebuildTimeline(f)) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("no window") };
    edit(f);
    h.frames(1);
    read_through(h);
}

/// Frames until the edit has been tried.
fn tried_through(h: &mut Harness) -> TriedEdit {
    for _ in 0..2_000 {
        h.frames(1);
        if let (None, Some(tried)) = (&form(h).trial, &form(h).tried) {
            return tried.result.clone().unwrap();
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the edit was not tried");
}

fn row<'a>(h: &'a Harness, id: &str) -> &'a Row {
    form(h).rows.iter().find(|r| r.id == id).unwrap_or_else(|| panic!("no {id}"))
}

/// R3 to R5 is tried before anything is made: with the whole height held the straight side gets
/// shorter, 21 to 19 mm; with the straight side held the height grows, 24 to 26 mm.
#[test]
fn rebuild_as_timeline_shows_what_a_radius_moves() {
    let mut h = Harness::new();
    let body = plate(&mut h, 10.0, true);
    opened(&mut h, &body);
    let (features, undo) = (h.app.session.doc.features.len(), h.app.session.undo.len());
    assert!(form(&h).ready(&h.app), "{:?}", form(&h).shown.as_ref().map(|s| s.answer.as_ref().map(|a| a.check.why.clone())));
    assert!(row(&h, "height").drives && !row(&h, "height_straight").drives);
    let after = |edit: &TriedEdit, id: &str| edit.dimensions.iter().find(|d| d.id == id).unwrap().after;
    let near = |a: f64, b: f64| (a - b).abs() < 1e-6;

    edit_form(&mut h, |f| {
        f.trying = Some("corner_1".into());
        f.try_text = "5 mm".into();
    });
    let held = tried_through(&mut h);
    assert!(near(after(&held, "height"), 24.0) && near(after(&held, "height_straight"), 19.0), "{held:?}");
    assert_eq!(held.moved.iter().map(|m| m.dimension.as_deref()).collect::<Vec<_>>(), [Some("corner_1")]);

    // Which of the two drives, as the window's own control sets it.
    h.step(&json!({"widget": "Straight side", "near": "Height held by"})).unwrap();
    h.frames(1);
    read_through(&mut h);
    assert_eq!(form(&h).shown.as_ref().unwrap().params["drive"], json!(["height_straight"]));
    assert!(!row(&h, "height").drives && row(&h, "height_straight").drives);
    let grown = tried_through(&mut h);
    assert!(near(after(&grown, "height"), 26.0) && near(after(&grown, "height_straight"), 21.0), "{grown:?}");
    assert!(near(after(&grown, "hole_1_x"), 12.0) && near(after(&grown, "hole_1_y"), 12.0), "{grown:?}");
    assert!(grown.moved.iter().any(|m| m.dimension.as_deref() == Some("height")), "{grown:?}");
    // Nothing was made or changed, and the edit is not in what OK makes.
    assert_eq!((h.app.session.doc.features.len(), h.app.session.undo.len()), (features, undo));
    h.step(&json!({"widget": "OK"})).unwrap();
    h.frames(3);
    assert!(h.app.dialog.is_none(), "{:?}", h.app.status);
    // By hand: 10·(40·24 − (1 − π/4)·3² − 9π).
    assert!((volume(&mut h) - 9_297.942).abs() < 1e-3);
}

/// In this design: a new component beside the body, in one undo step; the window waits meanwhile.
#[test]
fn rebuild_as_timeline_puts_the_result_beside_the_body() {
    let mut h = Harness::new();
    let body = plate(&mut h, 10.0, true);
    opened(&mut h, &body);
    let before = h.app.session.doc.clone();
    let (undo, tabs) = (h.app.session.undo.len(), h.app.docs.count());
    edit_form(&mut h, |f| f.into = HERE);
    h.step(&json!({"widget": "OK"})).unwrap();
    for _ in 0..2_000 {
        h.frames(1);
        if h.app.dialog.is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(h.app.dialog.is_none(), "{:?} {:?}", h.app.status, h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    assert_eq!((h.app.session.undo.len(), h.app.docs.count()), (undo + 1, tabs));
    assert_eq!(h.app.session.world_state().unwrap().bodies.len(), 2, "beside the body");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc, before);
}

/// A part a joint has moved is rebuilt where it shows, as it was checked, and not where the design
/// has it.
#[test]
fn rebuild_as_timeline_puts_the_result_where_the_part_shows() {
    let mut h = Harness::new();
    let part = h.app.run("component.create", json!({"name": "Slide", "grounded": false})).unwrap()["occurrence"].as_u64().unwrap();
    let body = plate(&mut h, 10.0, false);
    let design = h.app.session.doc.clone();
    let shift = solidcraft_engine::doc::rigid(Vec3::X * 25.0, Vec3::ZERO, Vec3::Z, 0.0);
    h.app.session.drag_preview = Some(solidcraft_engine::DragPreview { design, moves: [(part, shift)].into() });
    opened(&mut h, &body);
    edit_form(&mut h, |f| f.into = HERE);
    let (_, params) = form(&h).here(&h.app).unwrap().unwrap();
    assert_eq!(params["digest"], *form(&h).proposal().unwrap().record.digest);
    h.step(&json!({"widget": "OK"})).unwrap();
    for _ in 0..2_000 {
        h.frames(1);
        if h.app.dialog.is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(h.app.dialog.is_none(), "{:?} {:?}", h.app.status, h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    let state = h.app.session.world_state().unwrap();
    let new = state.bodies.iter().find(|b| b.name != body).unwrap();
    let low = new.mesh().bounds().min;
    assert!((low.x - 25.0).abs() < 1e-6 && low.y.abs() < 1e-6, "{low:?}");
}

/// Enter in a value that has just changed waits for its reading: what was read before does not go
/// into the design in its place.
#[test]
fn rebuild_as_timeline_waits_for_the_value_enter_ends() {
    let mut h = Harness::new();
    let body = plate(&mut h, 10.0, false);
    opened(&mut h, &body);
    assert!(form(&h).ready(&h.app));
    let before = h.app.session.doc.clone();
    // Typed and ended in one frame.
    let Some(Kind::RebuildTimeline(f)) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("no window") };
    f.into = HERE;
    f.rows.iter_mut().filter(|r| r.id == "corner_1").for_each(|r| r.text = "5 mm".into());
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_some() && h.app.session.doc == before, "the plate with its corner of 3 mm was put in");
    read_through(&mut h);
    assert!(!form(&h).ready(&h.app), "5 mm is not the body's");
    assert!(form(&h).here(&h.app).is_err());
}

/// A joint that is played or dragged moves the part and changes no design: what was read where the
/// part was is read again.
#[test]
fn rebuild_as_timeline_reads_a_moved_part_again() {
    let mut h = Harness::new();
    let body = plate(&mut h, 10.0, false);
    opened(&mut h, &body);
    assert!(form(&h).ready(&h.app));
    let mut at = [[0.0; 4]; 4];
    (0..4).for_each(|i| at[i][i] = 1.0);
    at[3][0] = 25.0;
    let design = h.app.session.doc.clone();
    h.app.session.drag_preview = Some(solidcraft_engine::DragPreview { design, moves: [(1, at)].into() });
    assert!(!form(&h).ready(&h.app), "read where it was");
    h.frames(1);
    read_through(&mut h);
    assert!(form(&h).shown.as_ref().unwrap().placed == Placed::of(&h.app.session) && form(&h).ready(&h.app));
}

/// A bore that stops at 6 mm is a hole of that depth. With a hollow beside it that no step makes,
/// OK waits, and the window offers the section tool for the body, with the body picked in it.
#[test]
fn rebuild_as_timeline_offers_the_section_tools_for_a_blind_bore() {
    for (mesh, button, inputs) in [(true, "mesh.section_stack", "Mesh body"), (false, "inspect.section", "")] {
        let mut h = Harness::new();
        let body = plate(&mut h, 6.0, mesh);
        opened(&mut h, &body);
        assert!(form(&h).ready(&h.app), "{button}: {:?}", form(&h).proposal());
        let mut h = Harness::new();
        let body = plate_with(&mut h, 6.0, mesh, Some([28.0, 12.0, 10.0]));
        opened(&mut h, &body);
        assert!(!form(&h).ready(&h.app), "{button}");
        let proposal = form(&h).proposal().unwrap();
        assert!(proposal.unresolved.iter().any(|u| u.why == UnresolvedWhy::Floor), "{button}: {:?}", proposal.unresolved);
        let name = if mesh { tr!("cmd.mesh_section_stack") } else { tr!("ui.section_analysis") };
        h.step(&json!({"widget": name})).unwrap();
        h.frames(3);
        let d = h.app.dialog.as_ref().unwrap_or_else(|| panic!("{button} did not open: {:?}", h.app.status));
        assert!(matches!(d.kind, Kind::MeshSectionStack { .. } | Kind::Section { .. }), "{button}: {:?}", d.kind);
        if mesh {
            let input = d.inputs.iter().find(|i| i.label == inputs).unwrap();
            assert_eq!(input.items, [Sel::Body { name: body.clone() }]);
        }
    }
}

/// On the exact part the faces an edit would move are lit, in place of all that show its direction.
#[test]
fn rebuild_as_timeline_lights_what_an_edit_moves() {
    let mut h = Harness::new();
    let body = plate(&mut h, 10.0, false);
    opened(&mut h, &body);
    assert_eq!(lit(&h).len(), 8, "two ends, four walls, the rounded corner and the bore");
    edit_form(&mut h, |f| {
        f.trying = Some("hole_1".into());
        f.try_text = "8 mm".into();
    });
    let edit = tried_through(&mut h);
    let bore = form(&h).proposal().unwrap().dimensions.iter().find(|d| d.id == "hole_1").unwrap().faces.clone();
    assert_eq!(edit.moved.iter().map(|m| &m.faces).collect::<Vec<_>>(), [&bore]);
    assert_eq!(lit(&h), bore.into_iter().collect());
}

/// #37827's block: 40 x 24 x 10 mm with a pocket 14 x 8 x 3 mm and an opening 4 x 9 mm.
fn pocketed(h: &mut Harness) -> String {
    h.app.home.open = false;
    let block = |corner: [f64; 3], size: [f64; 3], operation: &str| json!({"corner": corner, "length": size[0], "width": size[1], "height": size[2], "operation": operation});
    h.app.run("solid.box", block([0.0; 3], [40.0, 24.0, 10.0], "new")).unwrap();
    h.app.run("solid.box", block([6.0, 8.0, 7.0], [14.0, 8.0, 10.0], "cut")).unwrap();
    h.app.run("solid.box", block([28.0, 8.0, -1.0], [4.0, 9.0, 12.0], "cut")).unwrap();
    h.frames(3);
    h.app.session.world_state().unwrap().bodies[0].name.clone()
}

/// The faces lit.
fn lit(h: &Harness) -> BTreeSet<usize> {
    h.app.highlighted().iter().map(|s| if let Sel::Face { index, .. } = s { *index } else { usize::MAX }).collect()
}

fn faces_of(h: &Harness, step: &str) -> BTreeSet<usize> {
    form(h).steps().iter().find(|s| s.id == step).unwrap_or_else(|| panic!("no {step}")).faces.iter().copied().collect()
}

fn titles(h: &Harness) -> Vec<String> {
    form(h).steps().iter().map(|s| steps::title(&s.id)).collect()
}

/// A card for each step: the pointer on it lights its faces, Show keeps them lit, and OK opens a
/// design with one body and those features.
#[test]
fn rebuild_as_timeline_has_a_card_for_each_step() {
    let mut h = Harness::new();
    let body = pocketed(&mut h);
    let source = h.app.session.doc.clone();
    opened(&mut h, &body);
    assert_eq!(titles(&h), ["Stock", "Pocket 1", "Opening 1"]);
    assert_eq!(lit(&h).len(), 15, "every face is explained");
    let (pocket, opening) = (faces_of(&h, "pocket_1"), faces_of(&h, "opening_1"));
    assert_eq!((pocket.len(), opening.len()), (5, 4));
    // Opened by its title, with the pointer left on it.
    h.step(&json!({"widget": "Pocket 1"})).unwrap();
    h.frames(2);
    assert_eq!(lit(&h), pocket);
    assert!(form(&h).shown.as_ref().unwrap().answer.as_ref().unwrap().regions["pocket_1"].len() >= 12, "the edges it made are drawn");
    h.step(&json!({"widget": "Show in the view"})).unwrap();
    h.step(&json!({"move": {"world": [100, 100, 0]}})).unwrap();
    h.frames(2);
    assert!(form(&h).over.is_none() && lit(&h) == pocket);
    h.step(&json!({"widget": "Opening 1"})).unwrap();
    h.frames(2);
    assert_eq!(lit(&h), opening);
    assert!(form(&h).ready(&h.app));
    h.step(&json!({"widget": "OK"})).unwrap();
    h.frames(3);
    assert!(h.app.dialog.is_none(), "{:?}", h.app.status);
    assert!((volume(&mut h) - 8904.0).abs() < 1e-3);
    assert_eq!(h.app.session.world_state().unwrap().bodies.len(), 1);
    assert!(h.app.session.doc.param("pocket_1_depth").is_some(), "the new design is shown");
    assert_eq!(h.app.docs.background().next().expect("the first design stays open").doc, source);
}

/// The view has the sizes of the stock: 40 and 24 mm on its outline, 10 mm between its ends. The
/// 9 mm of the opening are not drawn there.
#[test]
fn rebuild_as_timeline_draws_the_sizes_of_the_stock_only() {
    let mut h = Harness::new();
    let body = pocketed(&mut h);
    opened(&mut h, &body);
    let proposal = form(&h).proposal().unwrap();
    let planes = planes(proposal);
    let drawn = |d: &ProposedDimension| span(d, &planes).map(|[a, b]| (d.id.clone(), (b - a).length()));
    let drawn: Vec<(String, f64)> = proposal.dimensions.iter().filter_map(drawn).collect();
    assert!(proposal.dimensions.iter().any(|d| d.id == "opening_1_height"));
    assert_eq!(drawn.len(), 3, "{drawn:?}");
    for (id, long) in [("width", 40.0), ("height", 24.0), ("depth", 10.0)] {
        assert!(drawn.iter().any(|(n, l)| n == id && (l - long).abs() < 1e-9), "{drawn:?}");
    }
}

/// Where the opening ends is chosen on its card, and As proposed takes it back.
#[test]
fn rebuild_as_timeline_takes_a_choice_about_a_step_and_back() {
    let mut h = Harness::new();
    let body = pocketed(&mut h);
    opened(&mut h, &body);
    h.step(&json!({"widget": "Opening 1"})).unwrap();
    h.step(&json!({"widget": "To a depth"})).unwrap();
    h.frames(1);
    read_through(&mut h);
    let asked = form(&h).shown.as_ref().unwrap().params["choices"].clone();
    let chosen = asked["ends"][0].clone();
    assert!(chosen["end"] == "distance" && faces_of(&h, "opening_1").contains(&(chosen["face"].as_u64().unwrap() as usize)), "{asked}");
    assert!(form(&h).ready(&h.app) && form(&h).rows.iter().any(|r| r.id == "opening_1_depth"));
    h.step(&json!({"widget": "As proposed"})).unwrap();
    h.frames(1);
    read_through(&mut h);
    assert!(form(&h).shown.as_ref().unwrap().params.get("choices").is_none());
    assert!(form(&h).ready(&h.app) && form(&h).rows.iter().all(|r| r.id != "opening_1_depth"));
}

/// A step that is not made stays in the base body, once that is asked for.
#[test]
fn rebuild_as_timeline_keeps_what_no_step_makes_as_a_base() {
    let mut h = Harness::new();
    let body = pocketed(&mut h);
    opened(&mut h, &body);
    h.step(&json!({"widget": "Pocket 1"})).unwrap();
    h.step(&json!({"widget": "Do not make this step"})).unwrap();
    h.frames(1);
    read_through(&mut h);
    assert!(!form(&h).ready(&h.app), "faces are left over");
    h.step(&json!({"widget": "Keep the rest as a base body"})).unwrap();
    h.frames(1);
    read_through(&mut h);
    assert!(form(&h).ready(&h.app));
    assert_eq!(titles(&h), ["Base body", "Opening 1"]);
    assert_eq!(lit(&h), faces_of(&h, "opening_1"), "the base is not explained");
}

/// An edit of the pocket is tried with the outer size kept: only its floor moves. Deeper than the
/// part, its floor is gone.
#[test]
fn rebuild_as_timeline_tries_an_edit_of_a_step() {
    let mut h = Harness::new();
    let body = pocketed(&mut h);
    opened(&mut h, &body);
    let design = h.app.session.doc.clone();
    edit_form(&mut h, |f| {
        f.trying = Some("pocket_1_depth".into());
        f.try_text = "5 mm".into();
        f.hold_box = true;
    });
    let deeper = tried_through(&mut h);
    assert!(deeper.broken.is_empty() && deeper.gone.is_empty() && deeper.moved.len() == 1, "{deeper:?}");
    assert!((deeper.volume_mm3.unwrap()[1] - 8680.0).abs() < 1e-3);
    assert!(lit(&h).len() == 1 && lit(&h).is_subset(&faces_of(&h, "pocket_1")));
    edit_form(&mut h, |f| f.try_text = "12 mm".into());
    let through = tried_through(&mut h);
    assert_eq!(through.gone.iter().map(|g| g.faces.len()).sum::<usize>(), 1, "{through:?}");
    edit_form(&mut h, |f| {
        f.trying = Some("depth".into());
        f.try_text = "12 mm".into();
    });
    let thicker = tried_through(&mut h);
    assert_eq!(thicker.broken, [steps::ENVELOPE]);
    assert_eq!(h.app.session.doc, design, "nothing is made or changed");
}

/// #46294's housing in inches: 60 x 40 x 20 mm with a draft of 3°, a wall of 2 mm open at the top
/// and a rib of 2 mm from wall to wall, its top at 12 mm.
fn housing(h: &mut Harness) -> String {
    h.app.home.open = false;
    let at = |z: f64| json!({"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
    for (command, params) in [
        ("solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 40, "height": 20, "operation": "new"})),
        (
            "solid.draft",
            json!({"faces": [[0, 20, 10], [60, 20, 10], [30, 0, 10], [30, 40, 10]], "angle": "3 deg", "neutral": "XY", "pull": [0, 0, 1]}),
        ),
        ("solid.shell", json!({"faces": [[30, 20, 20]], "thickness": 2})),
        ("sketch.create", json!({"name": "Across", "plane": at(12.0)})),
        ("sketch.line", json!({"points": [[30, 1], [30, 39]]})),
        ("sketch.finish", json!({})),
        ("solid.rib", json!({"sketch": "Across", "curves": ["l1"], "thickness": 2, "direction": "normal"})),
        ("document.units", json!({"units": "in"})),
    ] {
        h.app.run(command, params).unwrap();
    }
    h.frames(3);
    h.app.session.world_state().unwrap().bodies[0].name.clone()
}

/// The values on the card of a step, each with its name.
fn field_texts(h: &Harness, step: &str) -> Vec<String> {
    form(h).rows.iter().filter(|r| r.step.as_deref() == Some(step)).map(|r| format!("{}: {}", label(r), r.text)).collect()
}

/// A housing's cards: an angle is in degrees and a thickness in the design's unit, and where the
/// walls of the draft keep their sizes is chosen on its card.
#[test]
fn rebuild_as_timeline_has_cards_for_a_draft_a_shell_and_a_rib() {
    let mut h = Harness::new();
    let body = housing(&mut h);
    opened(&mut h, &body);
    assert!(form(&h).ready(&h.app), "{:?}", form(&h).proposal().map(|p| &p.why));
    assert_eq!(titles(&h), ["Stock", "Draft 1", "Shell 1", "Rib 1"]);
    assert_eq!(field_texts(&h, "draft_1"), ["Draft 1: Angle: 3°"]);
    let inch = |mm: f64| length(&h.app, mm);
    assert!(inch(2.0).contains("in"), "{}", inch(2.0));
    assert_eq!(field_texts(&h, "shell_1"), [format!("Shell 1: Thickness: {}", inch(2.0))]);
    assert!(field_texts(&h, "rib_1").contains(&format!("Rib 1: Thickness: {}", inch(2.0))), "{:?}", field_texts(&h, "rib_1"));
    let draft = form(&h).steps()[1].clone();
    let card = steps::Card::of(&h.app, form(&h), None, &draft);
    assert_eq!((card.leans.as_deref(), card.neutral), (Some("+Z"), 0));
    assert_eq!(card.neutrals, [inch(0.0), inch(20.0)]);
    let shell = steps::Card::of(&h.app, form(&h), None, &form(&h).steps()[2]);
    assert_eq!(shell.open.as_deref(), Some("1"));
    // The sizes of the steps are not drawn on the stock.
    let planes = planes(form(&h).proposal().unwrap());
    let drawn = form(&h).proposal().unwrap().dimensions.iter().filter(|d| span(d, &planes).is_some()).count();
    assert_eq!(drawn, 3);

    // The sizes meant at the top: 60 - 2 · 20 tan 3° = 57.90 mm there.
    h.step(&json!({"widget": "Draft 1"})).unwrap();
    // In inches both are too long to stand side by side: a list.
    for at in [0.0, 20.0] {
        h.step(&json!({"widget": length(&h.app, at), "near": "Neutral plane"})).unwrap();
        h.frames(1);
    }
    read_through(&mut h);
    assert!(form(&h).ready(&h.app));
    assert_eq!(form(&h).steps()[1].neutral.as_ref(), draft.neutrals.get(1));
    assert!((row(&h, "width").measured - 57.903).abs() < 1e-3, "{:?}", row(&h, "width"));
    h.step(&json!({"widget": "As proposed"})).unwrap();
    h.frames(1);
    read_through(&mut h);
    assert!((row(&h, "width").measured - 60.0).abs() < 1e-6);
}

/// Another angle, typed with and without its sign, is tried in degrees and sent in degrees.
#[test]
fn rebuild_as_timeline_tries_an_angle_in_degrees() {
    let mut h = Harness::new();
    let body = housing(&mut h);
    opened(&mut h, &body);
    for text in ["5°", "5 deg", "5"] {
        edit_form(&mut h, |f| {
            f.trying = Some("draft_1".into());
            f.try_text = text.into();
        });
        let edit = tried_through(&mut h);
        assert!((edit.volume_mm3.unwrap()[1] - 12_119.359).abs() < 1e-3, "{text}: {edit:?}");
    }
    edit_form(&mut h, |f| f.rows.iter_mut().filter(|r| r.id == "draft_1").for_each(|r| r.text = "2.9°".into()));
    read_through(&mut h);
    assert_eq!(form(&h).shown.as_ref().unwrap().params["values"], json!({"draft_1": 2.9}));
    assert!(!form(&h).ready(&h.app), "the body leans by 3°");
    let wrong = typed(&h.app, row(&h, "draft_1"), "0");
    assert_eq!(wrong, Err("Enter an angle greater than 0 for Draft 1: Angle".into()));
}

/// Goes on from an earlier body of the design: its features are kept, and the result is a design
/// of its own.
#[test]
fn rebuild_as_timeline_goes_on_from_an_earlier_body() {
    let mut h = Harness::new();
    let body = pocketed(&mut h);
    h.app.run("solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 24, "height": 10, "operation": "new"})).unwrap();
    let earlier = h.app.session.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).find(|n| *n != body).unwrap();
    opened(&mut h, &body);
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[2].items = vec![Sel::Body { name: earlier.clone() }];
    h.frames(1);
    read_through(&mut h);
    assert_eq!(form(&h).shown.as_ref().unwrap().params["onto"], json!(earlier));
    assert_eq!(titles(&h), ["Existing features", "Pocket 1", "Opening 1"]);
    assert!(form(&h).ready(&h.app) && h.widget("This design").is_none(), "only in a design of its own");
    h.step(&json!({"widget": "OK"})).unwrap();
    h.frames(3);
    assert!(h.app.dialog.is_none(), "{:?}", h.app.status);
    assert_eq!(h.app.session.world_state().unwrap().bodies.len(), 1);
    assert!((volume(&mut h) - 8904.0).abs() < 1e-3);
}

/// Four holes in rows are placed one by one, or as a pattern when that is chosen.
#[test]
fn rebuild_as_timeline_offers_a_pattern_for_holes_in_rows() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 24, "height": 10, "operation": "new"})).unwrap();
    for (x, y) in [(8, 6), (32, 6), (8, 18), (32, 18)] {
        h.app.run("solid.cylinder", json!({"base": [x, y, 0], "axis": [0, 0, 1], "radius": 2, "height": 10, "operation": "cut"})).unwrap();
    }
    // A pocket, so that it is no single profile.
    h.app.run("solid.box", json!({"corner": [15, 8, 7], "length": 10, "width": 8, "height": 10, "operation": "cut"})).unwrap();
    let body = h.app.session.world_state().unwrap().bodies[0].name.clone();
    h.frames(3);
    opened(&mut h, &body);
    assert!(form(&h).ready(&h.app), "{:?}", titles(&h));
    // The two are a list where the panel is too narrow for both.
    if h.widget("As a pattern").is_none() {
        h.step(&json!({"widget": "Each placed"})).unwrap();
        h.frames(2);
    }
    h.step(&json!({"widget": "As a pattern"})).unwrap();
    h.frames(1);
    read_through(&mut h);
    assert_eq!(form(&h).shown.as_ref().unwrap().params["choices"]["repeats"], json!("pattern"));
    assert!(form(&h).ready(&h.app) && form(&h).rows.iter().any(|r| r.id == "hole_1_spacing"), "{:?}", form(&h).rows);
}
