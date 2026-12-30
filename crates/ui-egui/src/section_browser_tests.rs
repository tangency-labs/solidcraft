//! Section Analysis in the browser (#822): an Analysis folder lists each plane of it with an eye
//! to hide and show it, and its menu edits or deletes it. In the viewport, a planar face's menu
//! starts a section on it (or adds its plane), and a cut face's menu edits or turns off its plane.

use egui::pos2;
use serde_json::json;
use solidcraft_engine::geom::prelude::*;

use crate::context_menu::{self, Target};
use crate::scenario::Harness;
use crate::test_support::click;

fn harness() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.ui.show_browser = true;
    h.frames(3);
    h
}

/// The one plane of the section (origin, normal).
fn only_cut(h: &Harness) -> (cad_values::Vec3, cad_values::Vec3) {
    let [c] = h.app.session.section[..] else { panic!("one section plane: {:?}", h.app.session.section) };
    (c.origin, c.normal)
}

/// Run an item of a section plane's row menu.
fn menu(h: &mut Harness, plane: u64, label: &str) {
    let items = context_menu::items(&h.app, &Target::Section { plane });
    let item = items.iter().find(|i| i.label == label).unwrap_or_else(|| panic!("no {label} in {items:?}")).clone();
    context_menu::run_item(&mut h.app, &item, pos2(0.0, 0.0));
    h.frames(3);
}

#[test]
fn no_analysis_folder_without_a_section() {
    let h = harness();
    assert!(crate::scenario::handle_at("row:Analysis").is_none());
    assert!(crate::scenario::handle_at("row:Section 1").is_none());
    drop(h);
}

#[test]
fn the_eye_hides_and_shows_the_section_and_delete_removes_it() {
    let mut h = harness();
    h.app.run("inspect.section", json!({"plane": "XZ", "offset": 15})).unwrap();
    h.frames(3);
    let section = only_cut(&h);
    assert!(crate::scenario::handle_at("row:Section 1").is_some(), "the section's plane is listed under Analysis");

    click(&mut h, "eye:Section 1");
    assert!(h.app.session.section.is_empty() && h.app.session.section_hidden.len() == 1, "the eye hides the plane");
    assert!(crate::scenario::handle_at("row:Section 1").is_some(), "a hidden plane stays listed");

    click(&mut h, "eye:Section 1");
    let back = only_cut(&h);
    assert!((back.0 - section.0).len() < 1e-9 && (back.1 - section.1).len() < 1e-9, "the same plane: {back:?} vs {section:?}");

    // The folder's eye is its own: hiding it hides the plane without changing the plane's eye,
    // and hiding the plane meanwhile keeps it hidden when the folder shows again.
    click(&mut h, "eye:Analysis");
    assert!(h.app.session.section.is_empty() && h.app.session.section_folder.is_some());
    menu(&mut h, 1, "Show/Hide");
    assert!(h.app.session.section.is_empty(), "the menu hides the plane itself");
    assert!(h.app.session.section_folder.is_some(), "the plane's eye doesn't change the folder's");
    click(&mut h, "eye:Analysis");
    assert!(h.app.session.section.is_empty(), "the plane was hidden on its own meanwhile");
    assert!(!h.app.session.section_folder.is_some());
    menu(&mut h, 1, "Show/Hide");
    assert!(!h.app.session.section.is_empty(), "Show/Hide in the menu brings it back");

    menu(&mut h, 1, "Delete");
    assert!(h.app.session.section.is_empty() && h.app.session.section_hidden.is_empty());
    assert!(crate::scenario::handle_at("row:Section 1").is_none(), "a deleted section leaves the browser");
}

fn ids(planes: &[solidcraft_engine::SectionPlane]) -> Vec<u64> {
    planes.iter().map(|c| c.id).collect()
}

/// The Analysis folder's eye belongs to its design: a section in another tab leaves it alone,
/// and coming back the folder's eye still brings its planes back.
#[test]
fn the_folder_eye_stays_with_its_design() {
    let mut h = box_in_view();
    corner(&mut h);
    click(&mut h, "eye:Analysis");
    assert_eq!(h.app.session.section_folder, Some(vec![1, 2]));
    crate::documents::open_tab(&mut h.app, solidcraft_engine::Session::default()).unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
    h.app.run("inspect.section", json!({"plane": "XY", "at": 5})).unwrap();
    h.frames(3);
    assert_eq!(h.app.session.section_folder, None);
    crate::documents::switch(&mut h.app, 0);
    h.frames(3);
    assert_eq!((ids(&h.app.session.section), h.app.session.section_folder.clone()), (vec![], Some(vec![1, 2])));
    click(&mut h, "eye:Analysis");
    assert_eq!(ids(&h.app.session.section), [1, 2]);
}

/// A plane added while the Analysis folder is hidden shows the folder again, and the planes it
/// hid come back with it.
#[test]
fn a_plane_added_while_the_folder_is_hidden_brings_its_planes_back() {
    let mut h = box_in_view();
    corner(&mut h);
    click(&mut h, "eye:Analysis");
    assert!(h.app.session.section.is_empty());
    menu_at(&mut h, [20.0, 15.0, 20.0]);
    pick(&mut h, "Section View");
    ok(&mut h);
    assert_eq!((ids(&h.app.session.section), h.app.session.section_folder.clone()), (vec![1, 2, 3], None));
    assert!(
        context_menu::items(&h.app, &Target::Section { plane: 1 })
            .iter()
            .any(|i| i.label == "Show/Hide" && i.params.as_ref().is_some_and(|p| p["visible"] == false))
    );
}

#[test]
fn deleting_a_hidden_section_forgets_it() {
    let mut h = harness();
    h.app.run("inspect.section", json!({"plane": "XY", "offset": 2})).unwrap();
    h.frames(3);
    click(&mut h, "eye:Section 1");
    menu(&mut h, 1, "Delete");
    assert!(h.app.session.section.is_empty() && h.app.session.section_hidden.is_empty());
    assert!(crate::scenario::handle_at("row:Analysis").is_none());
}

#[test]
fn edit_opens_the_section_dialog() {
    let mut h = harness();
    h.app.run("inspect.section", json!({"plane": "YZ"})).unwrap();
    h.frames(3);
    menu(&mut h, 1, "Edit Section Analysis");
    assert!(h.app.dialog.is_some(), "the Section Analysis dialog opens");
}

fn section_dialog(h: &Harness) -> (String, bool, Vec<solidcraft_engine::Sel>) {
    let d = h.app.dialog.as_ref().expect("the Section Analysis dialog");
    let crate::dialogs::Kind::Section { offset, flip, .. } = &d.kind else { panic!("not the section dialog: {:?}", d.kind) };
    (offset.clone(), *flip, d.inputs.first().map(|i| i.items.clone()).unwrap_or_default())
}

/// Save in the Section Analysis dialog (its OK).
fn ok(h: &mut Harness) {
    h.frames(2);
    h.step(&json!({"widget":"Save"})).unwrap();
    h.frames(3);
    assert!(h.app.dialog.is_none(), "Save closes the dialog");
}

/// Editing a section reopens its dialog at the plane and distance it was left at, so the cut
/// moves on from there instead of jumping back to the plane.
#[test]
fn edit_starts_from_the_section_as_it_was_left() {
    let mut h = harness();
    h.app.preferences.viewport_section_status = false;
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
    h.app.session.selection = vec![solidcraft_engine::Sel::Plane { name: "XY".into(), feature: None }];
    h.app.start("inspect.section");
    if let Some(crate::dialogs::Kind::Section { offset, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *offset = "12 mm".into();
    }
    ok(&mut h);
    let cut = only_cut(&h);
    assert!((cut.0.z + 12.0).abs() < 1e-9, "12 mm against XY's normal: {cut:?}");

    // The toolbar starts a new section (in place of this one), not an edit of it.
    h.app.session.selection.clear();
    h.app.start("inspect.section");
    let (offset, _, plane) = section_dialog(&h);
    assert_eq!(offset, "0 mm", "a new section starts at its plane");
    assert!(plane.is_empty(), "a new section picks its own plane: {plane:?}");
    crate::dialogs::cancel(&mut h.app);
    h.frames(2);
    assert!((only_cut(&h).0.z + 12.0).abs() < 1e-9, "cancelling keeps the section");

    menu(&mut h, 1, "Edit Section Analysis");
    let (offset, flip, plane) = section_dialog(&h);
    assert_eq!((offset.as_str(), flip), ("12 mm", false));
    assert_eq!(plane, vec![solidcraft_engine::Sel::Plane { name: "XY".into(), feature: None }]);
    crate::dialogs::cancel(&mut h.app);
    h.frames(2);

    // Hidden and shown again, it is still the section the dialog made.
    click(&mut h, "eye:Section 1");
    click(&mut h, "eye:Section 1");
    menu(&mut h, 1, "Edit Section Analysis");
    assert_eq!(section_dialog(&h).0, "12 mm");
    crate::dialogs::cancel(&mut h.app);
    h.frames(2);

    // A section made some other way (here a command) is not the dialog's: Edit starts afresh.
    h.app.run("inspect.section", json!({"plane": "XZ", "offset": 5})).unwrap();
    h.frames(3);
    menu(&mut h, 1, "Edit Section Analysis");
    let (offset, _, plane) = section_dialog(&h);
    assert_eq!(offset, "0 mm");
    assert!(plane.is_empty());
}

/// An emptied Distance or Slice thickness field is zero, as it was before the command refused
/// an empty text.
#[test]
fn an_emptied_distance_or_thickness_field_saves_as_zero() {
    for sliced in [false, true] {
        let mut h = harness();
        h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
        h.app.session.selection = vec![solidcraft_engine::Sel::Plane { name: "XZ".into(), feature: None }];
        h.app.start("inspect.section");
        if let Some(crate::dialogs::Kind::Section { offset, slice, thickness, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            (*offset, *slice, *thickness) = (String::new(), sliced, " ".into());
        }
        ok(&mut h);
        let cut = only_cut(&h);
        assert!(cut.0.len() < 1e-9, "sliced {sliced}: {cut:?}");
    }
}

/// A construction plane sets a fixed cut position when the section is saved.
#[test]
fn section_explains_when_it_copies_a_construction_plane() {
    for [width, height] in [[1280, 720], [820, 520]] {
        for plane in ["CutPlane", "XZ"] {
            let mut h = harness();
            h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
            h.app.run("construct.plane.offset", json!({"base":"XZ","offset":10,"name":"CutPlane"})).unwrap();
            h.call("ui.resize", json!({"width":width,"height":height}));
            h.app.run("select.set", json!({"items":[{"type":"plane","name":plane}]})).unwrap();
            h.step(&json!({"start":"inspect.section"})).unwrap();
            h.frames(3);

            let selection = h.call("ui.selection", json!({}));
            assert_eq!(selection.pointer("/result/dialog/0/items/0/name").and_then(|name| name.as_str()), Some(plane), "{selection}");
            let hint = crate::scenario::rect_of("dialog:hint:section_plane_copy");
            assert_eq!(hint.is_some(), plane == "CutPlane", "{plane} at {width} × {height}");
            if let Some(hint) = hint {
                assert!(hint.top() >= 0.0 && hint.bottom() <= height as f32, "{hint:?} at {width} × {height}");
            }
        }
    }
}

/// A construction plane picked in the view carries its feature id: the section cuts on that plane,
/// even where an older design holds another plane of the same name (#28984).
#[test]
fn section_cuts_on_the_picked_plane_when_two_share_its_name() {
    let mut h = harness();
    h.app.preferences.viewport_section_status = false;
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
    h.app.run("construct.plane.offset", json!({"base":"XY","offset":5,"name":"Cut"})).unwrap();
    h.app.run("construct.plane.offset", json!({"base":"XY","offset":15,"name":"Upper"})).unwrap();
    let upper = h.app.session.doc.find_feature("Upper").unwrap().id;
    if let Some(f) = std::sync::Arc::make_mut(&mut h.app.session.doc).features.iter_mut().find(|f| f.id == upper) {
        f.name = "Cut".into();
    }
    h.app.session.refresh();
    h.app.session.selection = vec![solidcraft_engine::Sel::Plane { name: "Cut".into(), feature: Some(upper) }];
    h.app.start("inspect.section");
    ok(&mut h);
    let (origin, normal) = only_cut(&h);
    assert!((origin.dot(normal).abs() - 15.0).abs() < 1e-9, "the cut is on the upper plane: {origin:?} {normal:?}");
}

/// The dialog's Hatch option: the preview follows it, OK makes the section with it, and the
/// section keeps it when hidden and shown again or edited.
#[test]
fn the_hatch_option_carries_through_the_section() {
    let mut h = harness();
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
    h.app.session.selection = vec![solidcraft_engine::Sel::Plane { name: "XY".into(), feature: None }];
    h.app.start("inspect.section");
    assert!(crate::viewport::section_hatch(&h.app), "a new section is hatched");
    if let Some(crate::dialogs::Kind::Section { hatch, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *hatch = false;
    }
    h.frames(2);
    assert!(!crate::viewport::section_hatch(&h.app), "the preview follows the option");
    ok(&mut h);
    assert!(!h.app.session.section.is_empty() && !h.app.session.section_hatch);

    click(&mut h, "eye:Section 1");
    click(&mut h, "eye:Section 1");
    assert!(!h.app.session.section.is_empty() && !h.app.session.section_hatch, "shown again, still plain");
    menu(&mut h, 1, "Edit Section Analysis");
    let d = h.app.dialog.as_ref().map(|d| &d.kind);
    assert!(matches!(d, Some(crate::dialogs::Kind::Section { hatch: false, .. })), "{d:?}");
}

/// One section per dialog: Save keeps a new one beside the sections on show, as a saved section
/// of the design; Done throws it away. Save waits for a plane (#2410).
#[test]
fn a_new_section_joins_those_on_show_and_done_throws_it_away() {
    let mut h = harness();
    h.app.preferences.viewport_section_status = false;
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
    h.app.run("inspect.section", json!({"plane": "XZ", "offset": 10})).unwrap();
    h.app.session.selection.clear();
    h.app.start("inspect.section");
    h.frames(3);
    assert!(section_dialog(&h).2.is_empty(), "no plane picked");
    h.step(&json!({"widget":"Save"})).unwrap();
    h.frames(3);
    assert_eq!(h.app.dialog.as_ref().and_then(|d| d.error.as_deref()), Some("select a plane or planar face first"));
    if let Some(d) = h.app.dialog.as_mut() {
        d.inputs[0].items = vec![solidcraft_engine::Sel::Plane { name: "YZ".into(), feature: None }];
    }
    h.step(&json!({"widget":"Done"})).unwrap();
    h.frames(3);
    assert!(h.app.dialog.is_none() && h.app.session.section.len() == 1, "Done keeps only the section there was");
    assert!(h.app.session.doc.saved_sections.is_empty());

    h.app.session.selection = vec![solidcraft_engine::Sel::Plane { name: "YZ".into(), feature: None }];
    h.app.start("inspect.section");
    ok(&mut h);
    assert_eq!(h.app.session.section.len(), 2, "Save adds the section to the one on show");
    let names: Vec<_> = h.app.session.doc.saved_sections.iter().map(|x| (x.name.clone(), x.planes.len())).collect();
    assert_eq!(names, [("Section 1".to_string(), 1)], "kept in the design, one plane");
}

/// The open dialog works its cut out once for each change, not once for each part of the window
/// that reads it (the model's key, picking, the clip, the arrow and the rings, the panel) in
/// every frame: each worked it out on a copy of the session and saved it there, copying the whole
/// design, which took seconds a frame on a large assembly while the dialog was open (#28122). The
/// preview leaves the design as it is; Save still keeps the cut as a saved section.
#[test]
fn the_dialog_works_its_cut_out_once_for_each_change() {
    let mut h = box_in_view();
    h.app.preferences.viewport_section_status = false;
    let doc = h.app.session.doc.clone();
    let undo = h.app.session.undo.len();
    h.app.session.selection = vec![solidcraft_engine::Sel::Plane { name: "XZ".into(), feature: None }];
    h.app.start("inspect.section");
    set_offset(&mut h, "5 mm");
    h.frames(3);
    let made = |h: &Harness| h.app.viewport.section_previews.load(std::sync::atomic::Ordering::Relaxed);
    let first = made(&h);
    assert!(first >= 1, "the cut is worked out");
    h.frames(5);
    assert_eq!(made(&h), first, "still frames take the cut worked out before");
    let [cut] = crate::viewport::section_planes(&h.app)[..] else { panic!("one plane") };
    assert!((cut.origin.y + 5.0).abs() < 1e-9, "{cut:?}");
    set_offset(&mut h, "8 mm");
    h.frame();
    assert_eq!(made(&h), first + 1, "a change is worked out once, for every reader of the frame");
    let [cut] = crate::viewport::section_planes(&h.app)[..] else { panic!("one plane") };
    assert!((cut.origin.y + 8.0).abs() < 1e-9, "the cut follows the change: {cut:?}");
    h.frames(3);
    assert_eq!(made(&h), first + 1);
    assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc), "the preview leaves the design as it is");
    assert_eq!(h.app.session.undo.len(), undo);
    assert!(h.app.session.section.is_empty() && h.app.session.doc.saved_sections.is_empty());
    ok(&mut h);
    let (origin, _) = only_cut(&h);
    assert!((origin.y + 8.0).abs() < 1e-9, "Save makes the cut it showed: {origin:?}");
    let names: Vec<_> = h.app.session.doc.saved_sections.iter().map(|x| x.name.clone()).collect();
    assert_eq!(names, ["Section 1"], "and keeps it in the design");
}

/// The kept cut follows the design, not only the dialog: a distance given as a parameter moves
/// the cut when the parameter changes, with the dialog's own text unchanged (#28122).
#[test]
fn the_dialogs_cut_follows_a_parameter_it_names() {
    let mut h = box_in_view();
    h.app.preferences.viewport_section_status = false;
    h.app.run("parameters.add", json!({"name": "CutDepth", "expression": "5 mm"})).unwrap();
    h.app.session.selection = vec![solidcraft_engine::Sel::Plane { name: "XZ".into(), feature: None }];
    h.app.start("inspect.section");
    set_offset(&mut h, "CutDepth");
    h.frames(3);
    let [cut] = crate::viewport::section_planes(&h.app)[..] else { panic!("one plane") };
    assert!((cut.origin.y + 5.0).abs() < 1e-9, "{cut:?}");
    let made = h.app.viewport.section_previews.load(std::sync::atomic::Ordering::Relaxed);
    h.app.session.execute("parameters.change", &json!({"name": "CutDepth", "expression": "8 mm"})).unwrap();
    h.frames(2);
    assert!(h.app.dialog.is_some(), "the dialog stays open");
    let [cut] = crate::viewport::section_planes(&h.app)[..] else { panic!("one plane") };
    assert!((cut.origin.y + 8.0).abs() < 1e-9, "the cut follows the parameter: {cut:?}");
    assert!(h.app.viewport.section_previews.load(std::sync::atomic::Ordering::Relaxed) > made, "worked out again");
}

/// A slice hides both sides of its plane and keeps a slab that thick centred on it (0: a hair,
/// so its cut still draws); it counts as two planes, and a saved section keeps it.
#[test]
fn a_slice_keeps_only_a_slab_about_its_plane() {
    use solidcraft_kernel::api::Vec3;
    let mut h = harness();
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
    let made = h.app.run("inspect.section", json!({"plane":"XY","at":10,"slice":4})).unwrap();
    assert_eq!(made["section"]["slice"], json!(4.0));
    let cuts = h.app.session.section_cuts();
    assert_eq!(cuts.len(), 2, "two walls");
    let kept = |cuts: &[solidcraft_engine::SectionPlane], z: f64| cuts.iter().all(|c| c.keeps(Vec3::new(5.0, 5.0, z), 0.0));
    assert!(kept(&cuts, 10.0) && kept(&cuts, 11.9) && kept(&cuts, 8.1), "the slab about z = 10");
    assert!(!kept(&cuts, 12.1) && !kept(&cuts, 7.9), "both sides hidden");
    assert_eq!(crate::viewport::section_planes(&h.app).len(), 2, "the view draws both walls");
    let picture = crate::control::view_scene(&h.app, solidcraft_engine::view::Guides::default()).unwrap();
    assert_eq!(picture.clip.len(), 2, "a picture of the view cuts with the two walls, once");

    h.app.run("inspect.section", json!({"replace":1,"plane":"XY","at":10,"slice":0})).unwrap();
    let cuts = h.app.session.section_cuts();
    assert!(kept(&cuts, 10.0) && !kept(&cuts, 10.1) && !kept(&cuts, 9.9), "thickness 0: just the cut");

    h.app.run("inspect.section.save", json!({"name":"Slab","plane":1})).unwrap();
    assert_eq!(h.app.session.doc.saved_sections[0].planes[0].slice, Some(0.0), "saved as a slice");
    h.app.run("inspect.section", json!({"clear":true})).unwrap();
    assert!(h.app.session.section_slices.is_empty());
    h.app.run("inspect.section.show", json!({"section":"Slab","add":true})).unwrap();
    assert_eq!(h.app.session.section_cuts().len(), 2, "shown again as a slice");

    h.app.run("inspect.section", json!({"plane":"YZ","add":true,"slice":2})).unwrap();
    h.app.run("inspect.section", json!({"plane":"XZ","add":true,"slice":2})).unwrap();
    assert!(
        h.app.run("inspect.section", json!({"plane":{"origin":[1,1,1],"normal":[0,0,1]},"add":true})).is_err(),
        "three slices fill the six planes"
    );
    h.app.run("inspect.section", json!({"replace":1,"plane":"XY","at":10})).unwrap();
    assert!(!h.app.session.section_slices.contains_key(&1), "moved without `slice`, it hides one side again");
    h.app.run("inspect.section", json!({"plane":{"origin":[1,1,1],"normal":[0,0,1]},"add":true})).unwrap();
    assert!(
        h.app.run("inspect.section.show", json!({"section":"Slab","add":true})).is_err(),
        "showing the saved slice on its plane would make seven cuts"
    );
    assert!(!h.app.session.section_slices.contains_key(&1), "and leaves the plane as it was");
}

/// Two saved sections on the same cut: Edit on one saves that one, not the other.
#[test]
fn editing_a_saved_section_saves_that_one() {
    let mut h = harness();
    // The dialog opens on the plane's geometry.
    h.app.preferences.viewport_section_status = true;
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
    h.app.run("inspect.section", json!({"plane":"XY","at":10,"save":"A"})).unwrap();
    h.app.run("inspect.section.save", json!({"name":"B","plane":1})).unwrap();
    crate::dialogs::edit_saved_section(&mut h.app, "B");
    let saved = h.app.dialog.as_ref().and_then(|d| d.extra.get("saved").cloned());
    assert_eq!(saved, Some(json!("B")));
}

/// Keep: Slice in the dialog makes a slice of the thickness given, and the dialog opens on it
/// as one again.
#[test]
fn the_dialog_keeps_a_slice_and_opens_on_it() {
    let mut h = harness();
    h.app.preferences.viewport_section_status = false;
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
    h.app.session.selection = vec![solidcraft_engine::Sel::Plane { name: "XZ".into(), feature: None }];
    h.app.start("inspect.section");
    h.frames(3);
    if let Some(crate::dialogs::Kind::Section { slice, thickness, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        (*slice, *thickness) = (true, "3 mm".into());
    }
    h.frames(2);
    assert_eq!(crate::viewport::section_planes(&h.app).len(), 2, "the preview cuts with both walls");
    ok(&mut h);
    assert_eq!(h.app.session.section_slices.get(&1), Some(&3.0));
    crate::dialogs::edit_section_plane(&mut h.app, Some(1));
    let kind = h.app.dialog.as_ref().map(|d| d.kind.clone());
    assert!(matches!(&kind, Some(crate::dialogs::Kind::Section { slice: true, thickness, .. }) if thickness == "3 mm"), "{kind:?}");
}

/// Apply keeps a new section, as Save does, and leaves the dialog open with no plane picked for
/// the next one, which Save then keeps beside it.
#[test]
fn apply_keeps_the_section_and_the_dialog_open_for_the_next() {
    let mut h = harness();
    h.app.preferences.viewport_section_status = false;
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
    h.app.session.selection = vec![solidcraft_engine::Sel::Plane { name: "XZ".into(), feature: None }];
    h.app.start("inspect.section");
    h.frames(3);
    if let Some(crate::dialogs::Kind::Section { rx, ry, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        (*rx, *ry) = ("20 deg".into(), "10 deg".into());
    }
    h.step(&json!({"widget":"Apply"})).unwrap();
    h.frames(3);
    assert_eq!(h.app.session.section.len(), 1, "the first section cuts");
    assert!(h.app.dialog.is_some() && section_dialog(&h).2.is_empty(), "the dialog stays, its plane cleared");
    assert_eq!(section_angles(&h), ("0 deg".to_string(), "0 deg".to_string()), "the next one starts unturned");
    if let Some(d) = h.app.dialog.as_mut() {
        d.inputs[0].items = vec![solidcraft_engine::Sel::Plane { name: "YZ".into(), feature: None }];
    }
    ok(&mut h);
    let names: Vec<_> = h.app.session.doc.saved_sections.iter().map(|x| x.name.clone()).collect();
    assert_eq!(names, ["Section 1", "Section 2"]);
    assert_eq!(h.app.session.section.len(), 2, "both cut");
}

#[test]
fn editing_programmatic_sections_keeps_actual_plane_flip_hatch_and_cancel_then_moves_it() {
    for params in [
        json!({"plane":"XY","at":-25.4,"flip":true,"hatch":false}),
        json!({"plane":{"origin":[7,-12,4],"normal":[-3,-4,0]},"offset":5,"hatch":false}),
        json!({"plane":{"origin":[7,-12,4],"normal":[0,0,-1]},"offset":-5,"flip":true}),
    ] {
        let mut h = harness();
        h.app.run("inspect.section", params).unwrap();
        assert!(h.app.dialog.is_none(), "programmatic commands never open a form");
        let cut = only_cut(&h);
        let hatch = h.app.session.section_hatch;
        crate::dialogs::edit_section(&mut h.app);
        let d = h.app.dialog.as_ref().unwrap();
        let cmds = crate::dialogs::apply_commands(&h.app, d).unwrap();
        let mut scratch = h.app.session.scratch();
        scratch.set_section_state(h.app.session.section_state());
        scratch.execute(&cmds[0].0, &cmds[0].1).unwrap();
        let [preview] = scratch.section[..] else { panic!("one section plane: {:?}", scratch.section) };
        assert!((preview.origin - cut.0).len() < 1e-9 && (preview.normal - cut.1).len() < 1e-9);
        assert_eq!(scratch.section_hatch, hatch);
        assert_eq!(only_cut(&h), cut, "edit intent cannot toggle the active cut off");
        crate::dialogs::cancel(&mut h.app);
        assert_eq!(only_cut(&h), cut);
        crate::dialogs::edit_section(&mut h.app);
        if let Some(crate::dialogs::Kind::Section { offset, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            *offset = "30 mm".into();
        }
        let cmds = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        h.app.run(&cmds[0].0, cmds[0].1.clone()).unwrap();
        assert_ne!(only_cut(&h).0, cut.0);
        assert!((only_cut(&h).1 - cut.1).len() < 1e-12, "moving the plane retains its clipping direction within normalisation precision");
    }
}

/// With the navigation bar on the top edge the Section status sits under it, not over it (#28996).
#[test]
fn the_section_status_keeps_clear_of_a_navigation_bar_at_the_top() {
    use crate::ui_kit::NavigationEdge;
    for edge in [NavigationEdge::Top, NavigationEdge::Bottom] {
        let mut h = box_in_view();
        h.app.preferences.navigation_bar.edge = edge;
        h.app.run("inspect.section", json!({"plane":"YZ","offset":3})).unwrap();
        h.frames(3);
        let effect = h.app.session.status_items().into_iter().find(|e| e.command == "inspect.section").unwrap();
        let item = crate::viewport_status::presentation(&h.app, &effect).unwrap();
        let pill = crate::scenario::rect_of(&format!("viewport_status:{}:item", item.id)).unwrap();
        let bar = h.app.viewport.layout.as_ref().unwrap().navigation;
        assert!(bar.is_positive() && !pill.intersects(bar), "{edge:?}: status {pill:?} over the bar {bar:?}");
        assert!(pill.center().y < bar.center().y || edge == NavigationEdge::Top, "at the bottom the status stays up top");
    }
    // A short bar off to one side is not in the way, so the status stays where it was.
    let mut h = box_in_view();
    h.app.preferences.navigation_bar.edge = NavigationEdge::Top;
    h.app.preferences.navigation_bar.position = serde_json::from_value(json!("right")).unwrap();
    h.app.preferences.navigation_bar.slots = vec!["home".into(), "fit".into()];
    h.app.run("inspect.section", json!({"plane":"YZ","offset":3})).unwrap();
    h.frames(4);
    let effect = h.app.session.status_items().into_iter().find(|e| e.command == "inspect.section").unwrap();
    let item = crate::viewport_status::presentation(&h.app, &effect).unwrap();
    let pill = crate::scenario::rect_of(&format!("viewport_status:{}:item", item.id)).unwrap();
    let bar = h.app.viewport.layout.as_ref().unwrap().navigation;
    assert!(!pill.x_range().intersects(bar.x_range()), "the bar is off to the side: {pill:?} {bar:?}");
    assert!(pill.top() < bar.bottom(), "the status stays at the top: {pill:?} {bar:?}");
}

#[test]
fn section_ribbon_toggle_and_setting_edit_have_separate_intent_and_compatibility() {
    let mut h = harness();
    h.app.preferences.viewport_status_details = false;
    h.app.run("inspect.zebra", json!({})).unwrap();
    h.app.run("inspect.section", json!({"plane":"YZ","offset":3})).unwrap();
    h.frames(3);
    let effect = h.app.session.status_items().into_iter().find(|e| e.command == "inspect.section").unwrap();
    let item = crate::viewport_status::presentation(&h.app, &effect).unwrap();
    h.step(&json!({"click":{"handle":format!("viewport_status:{}:setting",item.id)}})).unwrap();
    assert!(h.app.dialog.is_some() && !h.app.session.section.is_empty());
    crate::dialogs::cancel(&mut h.app);
    h.app.start("inspect.section");
    assert!(h.app.dialog.is_none() && h.app.session.section.is_empty());
    assert!(h.app.session.analysis.is_some());
    h.app.run("inspect.section", json!({"plane":"XY"})).unwrap();
    h.app.preferences.viewport_section_status = false;
    let cut = h.app.session.section.clone();
    h.app.start("inspect.section");
    assert!(h.app.dialog.is_some());
    assert_eq!(h.app.session.section, cut);
}

/// Reopened from a section's own geometry (Graphics → Show viewport section status), the dialog
/// holds the plane as numbers and picks none: the drag arrow still stands on that plane and its
/// tip reaches the cut (#11423), where the rings' centre is. A plane picked afterwards takes the
/// arrow over.
#[test]
fn a_section_reopened_from_its_geometry_keeps_its_drag_arrow() {
    use solidcraft_engine::doc::expr::Kind as ValueKind;
    for params in [
        json!({"plane":"XY","at":-25.4,"flip":true}),
        json!({"plane":{"origin":[7,-12,4],"normal":[-3,-4,0]},"offset":5}),
        json!({"plane":{"origin":[7,-12,4],"normal":[0,0,-1]},"offset":-5,"flip":true}),
    ] {
        let mut h = harness();
        h.app.preferences.viewport_section_status = true;
        h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
        h.app.run("inspect.section", params.clone()).unwrap();
        h.frames(3);
        let cut = only_cut(&h);
        menu(&mut h, 1, "Edit Section Analysis");
        let (offset, _, plane) = section_dialog(&h);
        assert!(plane.is_empty(), "{params}: no plane picked: {plane:?}");
        let d = h.app.dialog.as_ref().unwrap();
        let (base, dir) = crate::canvas::anchor(&h.app, d).unwrap_or_else(|| panic!("{params}: no arrow"));
        let dir = dir.unwrap_or_else(|| panic!("{params}: an arrow with no direction"));
        let distance = crate::length_input::eval(&h.app.session.doc, &offset, ValueKind::Length).unwrap();
        let tip = base + dir * distance;
        assert!((tip - cut.0).dot(cut.1).abs() < 1e-9 * cut.1.len(), "{params}: the arrow ends at {tip:?}, off the cut through {:?}", cut.0);
        assert!(dir.cross(cut.1).len() < 1e-9, "{params}: the arrow runs along the cut's normal: {dir:?} vs {:?}", cut.1);

        let mut d = h.app.dialog.take().unwrap();
        d.pick(&h.app.session, solidcraft_engine::Sel::Plane { name: "XZ".into(), feature: None });
        let (_, dir) = crate::canvas::anchor(&h.app, &d).unwrap_or_else(|| panic!("{params}: no arrow on the picked plane"));
        assert!(dir.is_some_and(|n| (n.y.abs() - 1.0).abs() < 1e-9), "{params}: the picked plane's arrow: {dir:?}");
    }
}

/// The Section status shows the first plane on show; with several, its setting edits that plane
/// in place from where it stands, keeping the others.
#[test]
fn section_status_setting_edits_the_plane_it_shows() {
    let mut h = harness();
    h.app.preferences.viewport_status_details = false;
    h.app.run("inspect.section", json!({"plane":"XY","at":4})).unwrap();
    h.app.run("inspect.section", json!({"plane":"YZ","at":2,"add":true})).unwrap();
    h.frames(3);
    let effect = h.app.session.status_items().into_iter().find(|e| e.command == "inspect.section").unwrap();
    let item = crate::viewport_status::presentation(&h.app, &effect).unwrap();
    assert!(item.setting.starts_with("Z "), "{}", item.setting);
    h.step(&json!({"click":{"handle":format!("viewport_status:{}:setting",item.id)}})).unwrap();
    let kind = h.app.dialog.as_ref().map(|d| d.kind.clone());
    assert!(matches!(kind, Some(crate::dialogs::Kind::Section { edit: Some(1), .. })), "{kind:?}");
    assert_eq!(h.app.session.section.len(), 2, "opening the dialog keeps every plane");
    let cmds = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let mut scratch = h.app.session.scratch();
    scratch.section = h.app.session.section.clone();
    scratch.execute(&cmds[0].0, &cmds[0].1).unwrap();
    let same = scratch.section.len() == 2
        && scratch
            .section
            .iter()
            .zip(&h.app.session.section)
            .all(|(a, b)| a.id == b.id && (a.origin - b.origin).len() < 1e-9 && (a.normal - b.normal).len() < 1e-9);
    assert!(same, "the form is the plane where it stands: {:?}", scratch.section);
}

/// With the Section status on, a plane made in the dialog reopens as it was typed, from the
/// status item's setting and from its row, not from its geometry.
#[test]
fn a_plane_made_in_the_dialog_reopens_from_its_draft_with_the_status_item_on() {
    let mut h = box_in_view();
    h.app.preferences.viewport_section_status = true;
    h.app.preferences.viewport_status_details = false;
    menu_at(&mut h, [20.0, 15.0, 20.0]);
    pick(&mut h, "Section View");
    let face = section_dialog(&h).2;
    assert!(matches!(face[..], [solidcraft_engine::Sel::Face { .. }]), "{face:?}");
    set_offset(&mut h, "7 mm");
    ok(&mut h);
    assert!((only_cut(&h).0.z - 13.0).abs() < 1e-9, "{:?}", only_cut(&h));

    let effect = h.app.session.status_items().into_iter().find(|e| e.command == "inspect.section").unwrap();
    let item = crate::viewport_status::presentation(&h.app, &effect).unwrap();
    h.step(&json!({"click":{"handle":format!("viewport_status:{}:setting",item.id)}})).unwrap();
    assert_eq!(section_dialog(&h), ("7 mm".to_owned(), false, face.clone()), "the status item's setting");
    assert!(h.app.dialog.as_ref().is_some_and(|d| !d.extra.contains_key("plane")), "not the geometry form");
    crate::dialogs::cancel(&mut h.app);
    h.frames(2);

    menu(&mut h, 1, "Edit Section Analysis");
    assert_eq!(section_dialog(&h), ("7 mm".to_owned(), false, face), "the row's Edit");
    assert!(h.app.dialog.as_ref().is_some_and(|d| !d.extra.contains_key("plane")), "not the geometry form");
}

/// A box seen from the home view, the window drawn.
fn box_in_view() -> Harness {
    let mut h = harness();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.app.cam = solidcraft_engine::view::home_camera(&h.app.session).unwrap();
    h.frames(3);
    h
}

/// Right-click the world point `at` and read the menu's labels.
fn menu_at(h: &mut Harness, at: [f64; 3]) -> Vec<String> {
    crate::context_menu::close(&mut h.app);
    h.frames(1);
    let p = h.at(&json!({"world": at})).unwrap();
    h.call("ui.menu", json!({"x": p[0], "y": p[1]}));
    h.frames(2);
    let menu = h.call("ui.menu", json!({}))["result"].clone();
    let rows = menu["items"].as_array().cloned().unwrap_or_default();
    // Its rows and those of its submenus.
    let children = rows.iter().flat_map(|i| i["children"].as_array().cloned().unwrap_or_default()).collect::<Vec<_>>();
    rows.iter().chain(&children).filter_map(|i| i["label"].as_str().map(str::to_owned)).collect()
}

fn pick(h: &mut Harness, label: &str) {
    assert_eq!(h.call("ui.menuPick", json!({"item": label}))["ok"], true, "{label}");
    h.frames(3);
}

/// Sets the open Section Analysis dialog's distance.
fn set_offset(h: &mut Harness, value: &str) {
    if let Some(crate::dialogs::Kind::Section { offset, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *offset = value.into();
    }
}

/// Section View on a planar face starts the Section Analysis dialog on the face's plane, with
/// its outward normal: at distance 0 it cuts nothing, and a positive distance cuts into the part,
/// where the arrow points: dragged in, the distance grows.
#[test]
fn section_view_on_a_face_starts_a_section_on_its_plane() {
    let mut h = box_in_view();
    let labels = menu_at(&mut h, [20.0, 15.0, 20.0]);
    assert!(labels.iter().any(|l| l == "Section View"), "{labels:?}");
    assert!(!labels.iter().any(|l| l == "Turn Off Section View"), "no section yet: {labels:?}");
    pick(&mut h, "Section View");
    let (offset, flip, plane) = section_dialog(&h);
    assert_eq!((offset.as_str(), flip), ("0 mm", false));
    assert!(matches!(plane[..], [solidcraft_engine::Sel::Face { .. }]), "{plane:?}");
    assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::Section { add: true, .. })));
    let preview = crate::viewport::section_planes(&h.app);
    let [cut] = preview[..] else { panic!("one plane: {preview:?}") };
    assert!((cut.normal - cad_values::Vec3::Z).len() < 1e-9 && (cut.origin.z - 20.0).abs() < 1e-9, "the top face's outward plane: {cut:?}");
    // The arrow dragged down into the box: a positive distance, the cut where it was let go.
    h.step(&json!({"drag": [{"handle": "arrow"}, {"world": [20, 15, 12]}]})).unwrap();
    h.frames(2);
    let (offset, ..) = section_dialog(&h);
    let dragged = crate::length_input::eval(&h.app.session.doc, &offset, solidcraft_engine::doc::expr::Kind::Length).unwrap();
    assert!((dragged - 8.0).abs() < 1.0, "dragged 8 mm in: {offset}");
    let [cut] = crate::viewport::section_planes(&h.app)[..] else { panic!("one plane") };
    assert!((cut.origin.z - (20.0 - dragged)).abs() < 1e-9, "{cut:?}");
    set_offset(&mut h, "5 mm");
    h.frames(2);
    let tip = crate::scenario::handle_at("arrow").expect("the arrow");
    let at = h.at(&json!({"world": [20, 15, 15]})).unwrap();
    assert!((tip.x - at[0] as f32).abs() < 2.0 && (tip.y - at[1] as f32).abs() < 2.0, "the arrow's tip sits on the cut: {tip:?} {at:?}");
    ok(&mut h);
    let (origin, normal) = only_cut(&h);
    assert!((normal - cad_values::Vec3::Z).len() < 1e-9 && (origin.z - 15.0).abs() < 1e-9, "{origin:?} {normal:?}");
}

/// With a section on, Section View on another face adds that face's plane to it: the dialog
/// says so, opens unflipped as the first plane did, the preview keeps the planes on show, and OK
/// leaves both. At 0 the new plane hides nothing more, so the first cut stays on show, the
/// picture as it was; moved in, it cuts its own side away as well.
#[test]
fn section_view_adds_a_face_plane_to_the_section_on_show() {
    let mut h = box_in_view();
    h.app.run("inspect.section", json!({"plane": {"origin": [0, 15, 0], "normal": [0, -1, 0]}, "hatch": false})).unwrap();
    h.frames(3);
    let labels = menu_at(&mut h, [40.0, 22.0, 10.0]);
    assert!(labels.iter().any(|l| l == "Section View"), "{labels:?}");
    pick(&mut h, "Section View");
    let kind = h.app.dialog.as_ref().map(|d| d.kind.clone());
    assert!(matches!(kind, Some(crate::dialogs::Kind::Section { add: true, flip: false, hatch: false, .. })), "{kind:?}");
    h.frames(2);
    assert!(crate::scenario::handle_at("dialog:hint:section_add").is_some(), "the dialog says the plane joins the section");
    let preview = crate::viewport::section_planes(&h.app);
    assert_eq!(preview.len(), 2, "the preview keeps the section's plane");
    assert!(
        hidden(&preview, [39.0, 5.0, 10.0]) && !hidden(&preview, [39.0, 20.0, 10.0]),
        "at the end face, the first cut stays as it was: {preview:?}"
    );
    let cam = h.app.cam;
    let picture = |planes: &[solidcraft_engine::SectionPlane]| {
        solidcraft_viewport::render(&solidcraft_engine::view::scene_with_section(&h.app.session, &cam, planes).unwrap(), &cam, 200, 140).rgba
    };
    assert!(picture(&preview) == picture(&h.app.session.section), "a plane added at 0 changes the picture");
    assert!(!crate::viewport::section_hatch(&h.app), "the preview keeps the section plain");
    set_offset(&mut h, "20 mm");
    h.frames(2);
    let preview = crate::viewport::section_planes(&h.app);
    assert!(hidden(&preview, [30.0, 5.0, 10.0]) && hidden(&preview, [10.0, 5.0, 10.0]) && hidden(&preview, [30.0, 20.0, 10.0]), "{preview:?}");
    assert!(!hidden(&preview, [10.0, 20.0, 10.0]), "the quarter both planes keep: {preview:?}");
    ok(&mut h);
    let planes: Vec<_> = h.app.session.section.iter().map(|c| (c.id, c.normal)).collect();
    assert_eq!(planes.len(), 2, "{planes:?}");
    assert!((planes[1].1 - cad_values::Vec3::X).len() < 1e-9 && (h.app.session.section[1].origin.x - 20.0).abs() < 1e-9, "{planes:?}");
    assert!(!h.app.session.section_hatch, "a plain section stays plain");
    assert!(hidden(&h.app.session.section, [30.0, 20.0, 10.0]) && !hidden(&h.app.session.section, [10.0, 20.0, 10.0]));
}

/// Whether a section of `planes` hides the world point `p`: some plane does.
fn hidden(planes: &[solidcraft_engine::SectionPlane], p: [f64; 3]) -> bool {
    let p = cad_values::Vec3::new(p[0], p[1], p[2]);
    !planes.iter().all(|c| c.keeps(p, 0.0))
}

/// Two planes by Section View (#8717): from the long front face 10 mm in, then from the end
/// face 18 mm in.
fn corner(h: &mut Harness) {
    menu_at(h, [20.0, 0.0, 10.0]);
    pick(h, "Section View");
    set_offset(h, "10 mm");
    ok(h);
    menu_at(h, [40.0, 22.0, 10.0]);
    pick(h, "Section View");
    set_offset(h, "18 mm");
    ok(h);
}

/// Each of the two planes cuts its own side away, an L round the corner they keep, and each flips
/// on its own: the second's Flip leaves the first as it was.
#[test]
fn each_plane_flips_on_its_own() {
    let mut h = box_in_view();
    corner(&mut h);
    let planes = h.app.session.section.clone();
    assert_eq!(planes.len(), 2);
    assert!(!hidden(&planes, [10.0, 20.0, 10.0]), "the corner both keep: {planes:?}");
    for p in [[30.0, 5.0, 10.0], [10.0, 5.0, 10.0], [30.0, 20.0, 10.0]] {
        assert!(hidden(&planes, p), "{p:?} is cut away: {planes:?}");
    }
    assert!((planes[0].origin.y - 10.0).abs() < 1e-9 && (planes[1].origin.x - 22.0).abs() < 1e-9, "{planes:?}");

    // Edit the second plane and flip it: the preview turns it alone round, and so does OK.
    menu(&mut h, 2, "Edit Section Analysis");
    let kind = h.app.dialog.as_ref().map(|d| d.kind.clone());
    assert!(matches!(kind, Some(crate::dialogs::Kind::Section { flip: false, edit: Some(2), .. })), "{kind:?}");
    if let Some(crate::dialogs::Kind::Section { flip, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *flip = true;
    }
    h.frames(2);
    let preview = crate::viewport::section_planes(&h.app);
    assert_eq!(preview[0], planes[0], "the first plane keeps its side");
    assert!((preview[1].normal + cad_values::Vec3::X).len() < 1e-9 && (preview[1].origin.x - 22.0).abs() < 1e-9, "{preview:?}");
    ok(&mut h);
    let after = h.app.session.section.clone();
    assert!(after[0] == planes[0] && (after[1].normal + cad_values::Vec3::X).len() < 1e-9, "{after:?}");
    assert!(!hidden(&after, [30.0, 20.0, 10.0]) && hidden(&after, [10.0, 20.0, 10.0]) && hidden(&after, [30.0, 5.0, 10.0]));
    // Editing the first plane opens it unflipped, as it was left.
    menu(&mut h, 1, "Edit Section Analysis");
    assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::Section { flip: false, edit: Some(1), .. })));
}

/// Each plane has its row under Analysis, with its own eye, double-click and menu.
#[test]
fn each_plane_has_its_own_row() {
    let mut h = box_in_view();
    corner(&mut h);
    assert!(crate::scenario::handle_at("row:Section 1").is_some() && crate::scenario::handle_at("row:Section 2").is_some());
    assert!(crate::scenario::handle_at("row:Section Analysis").is_none(), "the planes are the rows");
    let double = |h: &mut Harness, row: &str| {
        // Clear of the clicks before, so egui reads two clicks, not three.
        h.frames(60);
        h.step(&json!({"click": {"handle": row}, "double": true})).unwrap();
        h.frames(3);
        let kind = h.app.dialog.as_ref().map(|d| d.kind.clone());
        crate::dialogs::cancel(&mut h.app);
        h.frames(2);
        kind
    };
    let kind = double(&mut h, "row:Section 1");
    assert!(matches!(&kind, Some(crate::dialogs::Kind::Section { edit: Some(1), offset, .. }) if offset == "10 mm"), "{kind:?}");
    let kind = double(&mut h, "row:Section 2");
    assert!(matches!(&kind, Some(crate::dialogs::Kind::Section { edit: Some(2), offset, .. }) if offset == "18 mm"), "{kind:?}");

    // One eye takes its saved section out alone.
    click(&mut h, "eye:Section 2");
    let ids = |planes: &[solidcraft_engine::SectionPlane]| planes.iter().map(|c| c.id).collect::<Vec<_>>();
    assert_eq!((ids(&h.app.session.section), ids(&h.app.session.section_hidden)), (vec![1], vec![]));
    assert!(crate::scenario::handle_at("row:Section 2").is_some(), "a hidden plane keeps its row");
    click(&mut h, "eye:Section 2");
    assert_eq!(ids(&h.app.session.section), [1, 2]);

    // Delete takes out the row's saved section and its plane; the last one empties the folder.
    let delete = |h: &mut Harness, name: &str| {
        let items = context_menu::items(&h.app, &Target::SavedSection { name: name.into() });
        let item = items.iter().find(|i| i.label == "Delete").expect("Delete").clone();
        context_menu::run_item(&mut h.app, &item, pos2(0.0, 0.0));
        h.frames(3);
    };
    delete(&mut h, "Section 1");
    assert_eq!(ids(&h.app.session.section), [2]);
    assert!(crate::scenario::handle_at("row:Section 1").is_none() && crate::scenario::handle_at("row:Section 2").is_some());
    delete(&mut h, "Section 2");
    assert!(h.app.session.section.is_empty() && crate::scenario::handle_at("row:Analysis").is_none());
}

/// A cut face's menu offers Edit Section View right above Turn Off Section View: it opens the
/// dialog on that face's plane, where it was left.
#[test]
fn edit_section_view_edits_the_plane_clicked() {
    let mut h = box_in_view();
    corner(&mut h);
    for (at, id, offset) in [([22.0, 20.0, 10.0], 2, "18 mm"), ([10.0, 10.0, 10.0], 1, "10 mm")] {
        let labels = menu_at(&mut h, at);
        let edit = labels.iter().position(|l| l == "Edit Section View").unwrap_or_else(|| panic!("{labels:?}"));
        assert_eq!(labels.get(edit + 1).map(String::as_str), Some("Turn Off Section View"), "{labels:?}");
        pick(&mut h, "Edit Section View");
        let kind = h.app.dialog.as_ref().map(|d| d.kind.clone());
        assert!(matches!(&kind, Some(crate::dialogs::Kind::Section { edit: Some(e), offset: o, .. }) if *e == id && o == offset), "{at:?}: {kind:?}");
        crate::dialogs::cancel(&mut h.app);
        h.frames(2);
    }
}

/// Starting, adding, moving, flipping, hiding and removing section planes are undo steps, one
/// per OK or menu action; the dialog's preview takes none. Undo brings each section back.
#[test]
fn section_changes_are_undone_in_the_app() {
    let mut h = box_in_view();
    h.app.session.mark_saved();
    let start = h.app.session.undo.len();
    let mut states = vec![h.app.session.section_state()];
    menu_at(&mut h, [20.0, 0.0, 10.0]);
    pick(&mut h, "Section View");
    for d in ["4 mm", "8 mm", "10 mm"] {
        set_offset(&mut h, d);
        h.frames(2);
    }
    assert_eq!(h.app.session.undo.len(), start, "a preview takes no undo step");
    ok(&mut h);
    states.push(h.app.session.section_state());
    menu_at(&mut h, [40.0, 22.0, 10.0]);
    pick(&mut h, "Section View");
    set_offset(&mut h, "18 mm");
    ok(&mut h);
    states.push(h.app.session.section_state());
    menu(&mut h, 2, "Edit Section Analysis");
    if let Some(crate::dialogs::Kind::Section { flip, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *flip = true;
    }
    ok(&mut h);
    states.push(h.app.session.section_state());
    click(&mut h, "eye:Section 1");
    states.push(h.app.session.section_state());
    menu(&mut h, 2, "Delete");
    states.push(h.app.session.section_state());
    assert_eq!(h.app.session.undo.len(), start + 5, "one step each");
    for want in states.iter().rev().skip(1) {
        h.app.run("edit.undo", json!({})).unwrap();
        h.frames(2);
        assert_eq!(&h.app.session.section_state(), want);
    }
    assert!(crate::scenario::handle_at("row:Analysis").is_none(), "undone to no section");
    h.app.run("edit.redo", json!({})).unwrap();
    h.app.run("edit.redo", json!({})).unwrap();
    h.frames(3);
    assert_eq!(h.app.session.section_state(), states[2]);
    assert!(crate::scenario::handle_at("row:Section 2").is_some(), "redone, the rows are back");
    assert!(h.app.session.is_dirty(), "Save keeps each section in the design");
}

/// Section View cuts on the face right-clicked, even when the selection holds other faces before
/// it (a curved one, or another planar one).
#[test]
fn section_view_cuts_on_the_face_right_clicked() {
    let mut h = harness();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.app.run("solid.cylinder", json!({"base": [28, 15, 0], "radius": 5, "height": 20, "operation": "cut"})).unwrap();
    h.app.cam = solidcraft_engine::view::home_camera(&h.app.session).unwrap();
    h.frames(3);
    let face_at = |h: &mut Harness, at: [f64; 3]| {
        menu_at(h, at);
        let face = h.app.session.selection.first().cloned().expect("a face under the cursor");
        crate::context_menu::close(&mut h.app);
        face
    };
    let (hole, top, front) = (face_at(&mut h, [24.47, 18.53, 18.0]), face_at(&mut h, [10.0, 8.0, 20.0]), face_at(&mut h, [12.0, 0.0, 5.0]));
    let section_face = |h: &mut Harness, selection: &[&solidcraft_engine::Sel], at: [f64; 3]| {
        h.app.session.selection = selection.iter().map(|s| (*s).clone()).collect();
        let labels = menu_at(h, at);
        assert_eq!(h.app.session.selection.len(), selection.len(), "the right-click keeps the selection");
        let items = context_menu::items(&h.app, &Target::Viewport);
        let item = items.iter().find(|i| i.id == "ui.sectionView");
        (labels, item.and_then(|i| i.params.as_ref().and_then(|p| serde_json::from_value::<solidcraft_engine::Sel>(p["face"].clone()).ok())))
    };
    let index = |s: &solidcraft_engine::Sel| match s {
        solidcraft_engine::Sel::Face { index, .. } => *index,
        _ => usize::MAX,
    };
    let (labels, face) = section_face(&mut h, &[&hole, &top], [10.0, 8.0, 20.0]);
    assert_eq!(face.as_ref().map(index), Some(index(&top)), "the top face, not the hole before it: {labels:?}");
    let (_, face) = section_face(&mut h, &[&front, &top], [10.0, 8.0, 20.0]);
    assert_eq!(face.as_ref().map(index), Some(index(&top)), "the face clicked, not the first selected");
    let (labels, face) = section_face(&mut h, &[&top, &hole], [24.47, 18.53, 18.0]);
    assert!(face.is_none() && !labels.iter().any(|l| l == "Section View"), "the hole clicked is curved: {labels:?}");
}

/// Edit on a section of several planes edits the plane in place: the preview keeps the others,
/// the dialog says so, OK with no plane picked keeps the section, and a plane Section View added
/// reopens where it was left, its OK moving that plane alone.
#[test]
fn edit_moves_one_plane_of_several() {
    let mut h = box_in_view();
    h.app.run("inspect.section", json!({"plane": {"origin": [0, 15, 0], "normal": [0, -1, 0]}})).unwrap();
    h.frames(3);
    menu_at(&mut h, [40.0, 22.0, 10.0]);
    pick(&mut h, "Section View");
    set_offset(&mut h, "20 mm");
    ok(&mut h);
    let before = h.app.session.section.clone();
    assert_eq!(before.len(), 2);

    menu(&mut h, before[1].id, "Edit Section Analysis");
    let kind = h.app.dialog.as_ref().map(|d| d.kind.clone());
    let Some(crate::dialogs::Kind::Section { offset, flip: false, edit: Some(id), .. }) = kind else { panic!("{kind:?}") };
    assert_eq!((offset.as_str(), id), ("20 mm", before[1].id), "the plane Section View added, where it was left");
    h.frames(2);
    assert!(crate::scenario::handle_at("dialog:hint:section_edit").is_some(), "the dialog says it edits one plane");
    assert!(crate::scenario::handle_at("dialog:hint:section_off").is_none());
    assert_eq!(crate::viewport::section_planes(&h.app), before, "the preview is the section as it is");
    set_offset(&mut h, "30 mm");
    h.frames(2);
    let preview = crate::viewport::section_planes(&h.app);
    assert!(preview.len() == 2 && preview[0] == before[0] && (preview[1].origin.x - 10.0).abs() < 1e-9, "{preview:?}");
    ok(&mut h);
    let after = h.app.session.section.clone();
    assert!(after.len() == 2 && after[0] == before[0] && after[1].id == before[1].id && (after[1].origin.x - 10.0).abs() < 1e-9, "{after:?}");

    // Without the Section status, a section of several planes made some other way: Edit moves
    // the plane, and Save with none picked asks for one.
    h.app.preferences.viewport_section_status = false;
    h.app.run("inspect.section", json!({"plane": "XZ", "offset": 15})).unwrap();
    h.app.run("inspect.section", json!({"plane": "YZ", "offset": 20, "add": true})).unwrap();
    h.frames(3);
    let before = h.app.session.section.clone();
    menu(&mut h, 2, "Edit Section Analysis");
    let (offset, _, plane) = section_dialog(&h);
    assert!(offset == "0 mm" && plane.is_empty(), "{offset} {plane:?}");
    assert_eq!(crate::viewport::section_planes(&h.app), before, "the preview keeps every plane");
    h.frames(2);
    h.step(&json!({"widget":"Save"})).unwrap();
    h.frames(3);
    assert_eq!(h.app.session.section, before, "Save with no plane keeps the section");
    assert!(h.app.dialog.is_some(), "and asks for a plane");
    crate::dialogs::cancel(&mut h.app);
    h.frames(2);

    // Hidden, the plane stays hidden while the dialog is open; OK shows it where it is moved.
    click(&mut h, "eye:Section 2");
    menu(&mut h, 2, "Edit Section Analysis");
    assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::Section { edit: Some(2), .. })));
    assert_eq!((h.app.session.section.len(), h.app.session.section_hidden.len()), (1, 1), "opening the dialog changes nothing");
    if let Some(d) = h.app.dialog.as_mut() {
        d.inputs[0].items = vec![solidcraft_engine::Sel::Plane { name: "YZ".into(), feature: None }];
    }
    set_offset(&mut h, "-25 mm");
    ok(&mut h);
    let ids: Vec<u64> = h.app.session.section.iter().map(|c| c.id).collect();
    assert!(
        ids == [1, 2] && h.app.session.section_hidden.is_empty() && (h.app.session.section[1].origin.x - 25.0).abs() < 1e-9,
        "{:?}",
        h.app.session.section
    );
}

/// A curved face has no plane: its menu offers no Section View.
#[test]
fn section_view_is_not_offered_on_a_curved_face() {
    let mut h = harness();
    h.app.run("solid.cylinder", json!({"base": [0, 0, 0], "radius": 10, "height": 20})).unwrap();
    h.app.cam = solidcraft_engine::view::home_camera(&h.app.session).unwrap();
    h.frames(3);
    let side = menu_at(&mut h, [10.0 * 0.6, -10.0 * 0.8, 10.0]);
    assert!(side.iter().any(|l| l == "Press Pull") && !side.iter().any(|l| l == "Section View"), "the face's menu, without it: {side:?}");
    let top = menu_at(&mut h, [0.0, 0.0, 20.0]);
    assert!(top.iter().any(|l| l == "Section View"), "the flat end is planar: {top:?}");
}

/// Section View on a plane (#28448): an origin plane's row and a construction plane's row
/// offer it, as a planar face does. It opens the Section Analysis dialog on that plane, and with
/// a section on, the plane joins it.
#[test]
fn section_view_on_a_plane_row_starts_a_section_on_that_plane() {
    let mut h = box_in_view();
    let run = |h: &mut Harness, target: Target| {
        let items = context_menu::items(&h.app, &target);
        let item = items.iter().find(|i| i.label == "Section View").unwrap_or_else(|| panic!("no Section View in {items:?}")).clone();
        context_menu::run_item(&mut h.app, &item, pos2(0.0, 0.0));
        h.frames(3);
    };
    run(&mut h, Target::OriginPlane { name: "XZ".into() });
    let (offset, flip, plane) = section_dialog(&h);
    assert_eq!((offset.as_str(), flip), ("0 mm", false));
    assert!(matches!(&plane[..], [solidcraft_engine::Sel::Plane { name, .. }] if name == "XZ"), "{plane:?}");
    assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::Section { add: true, .. })));
    set_offset(&mut h, "10 mm");
    ok(&mut h);
    let (origin, normal) = only_cut(&h);
    assert!(normal.x.abs() < 1e-9 && normal.z.abs() < 1e-9 && (origin.y.abs() - 10.0).abs() < 1e-9, "10 mm off the XZ plane: {origin:?} {normal:?}");
    // A construction plane's row: its plane joins the section on show.
    h.app.run("construct.plane.offset", json!({"base":"XY","offset":12,"name":"Shelf"})).unwrap();
    h.frames(3);
    let shelf = h.app.session.doc.features.last().unwrap().id;
    run(&mut h, Target::Plane { id: shelf });
    let (_, _, plane) = section_dialog(&h);
    assert!(matches!(&plane[..], [solidcraft_engine::Sel::Plane { name, .. }] if name == "Shelf"), "{plane:?}");
    ok(&mut h);
    let cuts = &h.app.session.section;
    assert_eq!(cuts.len(), 2, "the plane joins the section: {cuts:?}");
    assert!(
        cuts.iter().any(|c| c.normal.x.abs() < 1e-9 && c.normal.y.abs() < 1e-9 && (c.origin.z - 12.0).abs() < 1e-9),
        "on the Shelf plane: {cuts:?}"
    );
}

/// With dialog values remembered, Section View on a plane after a section plane was edited adds
/// a plane: it does not replace the plane edited last, whose id the recalled dialog still held.
#[test]
fn section_view_after_editing_a_plane_adds_a_plane_with_remembered_dialog_values() {
    let mut h = box_in_view();
    h.app.preferences.remember_dialog_values = true;
    let run = |h: &mut Harness, target: Target| {
        let items = context_menu::items(&h.app, &target);
        let item = items.iter().find(|i| i.label == "Section View").unwrap_or_else(|| panic!("no Section View in {items:?}")).clone();
        context_menu::run_item(&mut h.app, &item, pos2(0.0, 0.0));
        h.frames(3);
    };
    run(&mut h, Target::OriginPlane { name: "XZ".into() });
    ok(&mut h);
    let first = h.app.session.section.first().expect("a section plane").id;
    crate::dialogs::edit_section_plane(&mut h.app, Some(first));
    h.frames(3);
    set_offset(&mut h, "5 mm");
    ok(&mut h);
    assert_eq!(h.app.session.section.len(), 1, "the edit replaces its plane");
    run(&mut h, Target::OriginPlane { name: "YZ".into() });
    assert!(
        matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::Section { add: true, edit: None, .. })),
        "a new plane, not an edit"
    );
    ok(&mut h);
    let cuts = &h.app.session.section;
    assert_eq!(cuts.len(), 2, "the YZ plane joins the section: {cuts:?}");
    assert!(cuts.iter().any(|c| c.id == first), "the edited plane stays: {cuts:?}");
}

/// Turn Off Section View on a cut face: with one plane it turns the section off; with two it
/// takes out the plane whose cut face was clicked and leaves the other.
#[test]
fn turn_off_section_view_removes_the_clicked_plane() {
    let mut h = box_in_view();
    h.app.run("inspect.section", json!({"plane": {"origin": [0, 15, 0], "normal": [0, -1, 0]}})).unwrap();
    h.frames(3);
    let labels = menu_at(&mut h, [20.0, 15.0, 10.0]);
    assert!(labels.iter().any(|l| l == "Turn Off Section View"), "the cut face's menu: {labels:?}");
    pick(&mut h, "Turn Off Section View");
    assert!(h.app.session.section.is_empty(), "one plane: the section is off");

    // Two planes each cut their side away (x > 20, y < 15), keeping a quarter: each cut face
    // is its own plane's.
    let two = |h: &mut Harness| {
        h.app.run("inspect.section", json!({"plane": {"origin": [0, 15, 0], "normal": [0, -1, 0]}})).unwrap();
        h.app.run("inspect.section", json!({"plane": {"origin": [20, 0, 0], "normal": [1, 0, 0]}, "add": true})).unwrap();
        h.frames(3);
    };
    two(&mut h);
    let labels = menu_at(&mut h, [20.0, 22.0, 10.0]);
    assert!(labels.iter().any(|l| l == "Turn Off Section View"), "the second plane's cut face: {labels:?}");
    pick(&mut h, "Turn Off Section View");
    let left: Vec<u64> = h.app.session.section.iter().map(|c| c.id).collect();
    assert_eq!(left, [1], "the clicked plane goes, the other stays");
    two(&mut h);
    menu_at(&mut h, [10.0, 15.0, 10.0]);
    pick(&mut h, "Turn Off Section View");
    let left: Vec<(u64, f64)> = h.app.session.section.iter().map(|c| (c.id, c.normal.x)).collect();
    assert_eq!(left, [(2, 1.0)], "the first plane's cut face takes out the first plane");

    // On a face the section keeps, the menu has no such item.
    let labels = menu_at(&mut h, [10.0, 25.0, 20.0]);
    assert!(labels.iter().any(|l| l == "Section View") && !labels.iter().any(|l| l == "Turn Off Section View"), "{labels:?}");

    // The cut face offers one way off; the Analysis folder's menu turns every plane off, hidden
    // ones too.
    two(&mut h);
    let labels = menu_at(&mut h, [20.0, 22.0, 10.0]);
    assert!(!labels.iter().any(|l| l == "Remove Section"), "{labels:?}");
    h.app.run("inspect.section", json!({"hide": 1})).unwrap();
    let off = context_menu::items(&h.app, &Target::Analysis).into_iter().find(|i| i.label == "Turn Off Section View").expect("on the folder's menu");
    assert!(off.enabled);
    context_menu::run_item(&mut h.app, &off, pos2(0.0, 0.0));
    assert!(h.app.session.section.is_empty() && h.app.session.section_hidden.is_empty());
    assert!(context_menu::items(&h.app, &Target::Analysis).iter().all(|i| !i.enabled || i.label.is_empty()));
}

/// Each plane keeps its hatch, by its number, whichever other planes are on show.
#[test]
fn hiding_a_plane_leaves_the_others_hatch() {
    let mut h = box_in_view();
    corner(&mut h);
    assert_eq!(crate::viewport::section_clip(&h.app).1[..2], [0, 1]);
    click(&mut h, "eye:Section 1");
    assert_eq!(crate::viewport::section_clip(&h.app).1[0], 1, "Section 2 keeps its hatch");
    let scene = solidcraft_engine::view::scene_with_section(&h.app.session, &h.app.cam, &h.app.session.section).unwrap();
    assert_eq!(scene.clip_hatch, [1]);
}

/// Saved sections are the rows of the Analysis folder, one plane each: each eye shows its
/// section beside the others or hides it, Edit opens the dialog on it and Save there keeps it
/// where it is moved, Delete removes it, and a plane made some other way is saved from its menu.
#[test]
fn saved_sections_live_in_the_analysis_folder() {
    let mut h = harness();
    h.app.preferences.viewport_section_status = false;
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.app.run("inspect.section", json!({"plane": "XZ", "offset": 5, "save": "First cut"})).unwrap();
    h.app.run("inspect.section", json!({"plane": "YZ", "offset": 3, "add": true, "save": "Second cut"})).unwrap();
    h.frames(3);
    assert!(crate::scenario::handle_at("row:First cut").is_some() && crate::scenario::handle_at("row:Second cut").is_some());
    assert!(crate::scenario::handle_at("row:Section 1").is_none(), "a saved plane has its saved row only");

    click(&mut h, "eye:First cut");
    assert_eq!(h.app.session.section.len(), 1, "its eye takes it out");
    assert!(crate::scenario::handle_at("row:First cut").is_some(), "and keeps its row");
    click(&mut h, "eye:First cut");
    assert_eq!(h.app.session.section.len(), 2, "shown again beside the other");

    let run = |h: &mut Harness, label: &str, name: &str| {
        let items = context_menu::items(&h.app, &Target::SavedSection { name: name.into() });
        let item = items.iter().find(|i| i.label == label).unwrap_or_else(|| panic!("no {label} in {items:?}")).clone();
        context_menu::run_item(&mut h.app, &item, pos2(0.0, 0.0));
        h.frames(3);
    };
    run(&mut h, "Edit Section Analysis", "Second cut");
    assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::Section { add: false, edit: Some(_), .. })));
    set_offset(&mut h, "8 mm");
    ok(&mut h);
    let second = h.app.session.doc.saved_sections.iter().find(|x| x.name == "Second cut").unwrap().planes[0].origin;
    assert!((second.x + 8.0).abs() < 1e-9, "Save keeps it where it moved: {second:?}");

    run(&mut h, "Delete", "First cut");
    assert_eq!(h.app.session.section.len(), 1);
    assert!(h.app.session.doc.saved_sections.iter().all(|x| x.name != "First cut"));

    h.app.run("inspect.section", json!({"plane": "XY", "offset": 2, "add": true})).unwrap();
    h.frames(3);
    let id = h.app.session.section.iter().map(|c| c.id).max().unwrap();
    menu(&mut h, id, "Save");
    assert!(h.app.session.doc.saved_sections.iter().any(|x| x.name == "Section 1"), "kept as the next Section N");
}

/// A different plane can take the missing plane's slot. The eye restores the
/// saved corner alongside it and takes only the corner away on the next click.
#[test]
fn saved_section_eye_restores_a_partial_corner_even_after_reopening() {
    let mut h = box_in_view();
    h.app.preferences.viewport_section_status = false;
    h.app.run("inspect.section", json!({"plane":"XY","at":10,"flip":true})).unwrap();
    h.app.run("inspect.section", json!({"plane":"YZ","at":20,"add":true})).unwrap();
    h.app.run("inspect.section.save", json!({"name":"Corner"})).unwrap();
    let path = h.dir.join("corner.solidcraft");
    h.app.run("file.save", json!({"path":path})).unwrap();

    for reopen in [false, true] {
        if reopen {
            h.app.run("doc.open", json!({"path":path})).unwrap();
            h.app.run("inspect.section.show", json!({"section":"Corner"})).unwrap();
        }
        assert!(crate::browser::saved_section_shown(&h.app, "Corner"));
        h.app.run("inspect.section", json!({"remove":2})).unwrap();
        h.app.run("inspect.section", json!({"plane":"XZ","at":15,"add":true})).unwrap();
        let other = h.app.session.section[1];
        assert_eq!(other.id, 2);
        h.frames(3);
        assert!(!crate::browser::saved_section_shown(&h.app, "Corner"));
        click(&mut h, "eye:Corner");
        assert!(crate::browser::saved_section_shown(&h.app, "Corner"));
        let cuts = crate::viewport::section_planes(&h.app);
        assert_eq!(cuts.len(), 3);
        assert!(!hidden(&cuts, [10.0, 5.0, 15.0]));
        assert!(hidden(&cuts, [10.0, 5.0, 5.0]), "the flipped first cut stays flipped");
        assert!(hidden(&cuts, [30.0, 5.0, 15.0]), "the second cut is back");
        assert!(hidden(&cuts, [10.0, 20.0, 15.0]), "the independent cut still cuts");
        click(&mut h, "eye:Corner");
        assert_eq!(h.app.session.section, [other]);
    }
}

#[test]
fn saved_section_eye_reuses_a_cut_through_another_point_on_the_plane() {
    let mut h = box_in_view();
    h.app.run("inspect.section", json!({"plane":"XY","at":10})).unwrap();
    h.app.run("inspect.section", json!({"plane":"XZ","at":15,"add":true})).unwrap();
    h.app.run("inspect.section", json!({"plane":"YZ","at":20,"add":true})).unwrap();
    h.app.run("inspect.section.save", json!({"name":"Corner"})).unwrap();
    h.app.run("inspect.section", json!({"remove":3})).unwrap();
    h.app.run("inspect.section", json!({"replace":2,"plane":{"origin":[10,15,0],"normal":[0,1,0]}})).unwrap();
    let shifted = h.app.session.section[1];
    h.frames(3);
    assert!(!crate::browser::saved_section_shown(&h.app, "Corner"));
    click(&mut h, "eye:Corner");
    assert_eq!(ids(&h.app.session.section), [1, 2, 3], "only the missing cut joins the section");
    assert_eq!(h.app.session.section[1], shifted, "keep the live plane and its point");
    assert!(crate::browser::saved_section_shown(&h.app, "Corner"));
    assert_eq!(h.app.run("inspect.section.list", json!({})).unwrap()["shown"], "Corner");
    click(&mut h, "eye:Corner");
    assert!(h.app.session.section.is_empty(), "the shifted cut belongs to the group too");
}

#[test]
fn saved_section_eye_leaves_other_sides_offsets_and_slice_widths_alone() {
    let mut h = box_in_view();
    h.app.run("inspect.section", json!({"plane":"XZ","at":15,"slice":4,"save":"Slab"})).unwrap();
    for other in [
        json!({"plane":"XZ","at":15,"slice":4,"flip":true}),
        json!({"plane":"XZ","at":16,"slice":4}),
        json!({"plane":{"origin":[10,15,0],"normal":[0,1,0]},"slice":2}),
    ] {
        h.app.run("inspect.section", other).unwrap();
        let before = h.app.session.section_state();
        h.frames(3);
        assert!(!crate::browser::saved_section_shown(&h.app, "Slab"));
        click(&mut h, "eye:Slab");
        assert_eq!(h.app.session.section.len(), 2);
        assert!(crate::browser::saved_section_shown(&h.app, "Slab"));
        click(&mut h, "eye:Slab");
        assert_eq!(h.app.session.section_state(), before);
    }
}

#[test]
fn saved_section_eye_counts_only_visible_planes_and_restores_slice_width() {
    let mut h = box_in_view();
    h.app.run("inspect.section", json!({"plane":"XY","at":10})).unwrap();
    h.app.run("inspect.section", json!({"plane":"YZ","at":20,"slice":4,"add":true})).unwrap();
    h.app.run("inspect.section", json!({"plane":"XZ","at":15,"add":true})).unwrap();
    h.app.run("inspect.section", json!({"hide":3})).unwrap();
    h.app.run("inspect.section.save", json!({"name":"Pair"})).unwrap();
    h.app.run("inspect.section", json!({"folder":false})).unwrap();
    assert!(crate::browser::saved_section_shown(&h.app, "Pair"), "both cuts return with the folder");
    h.app.run("inspect.section", json!({"hide":2})).unwrap();
    h.frames(3);
    assert!(!crate::browser::saved_section_shown(&h.app, "Pair"));
    click(&mut h, "eye:Pair");
    assert_eq!(ids(&h.app.session.section), [1, 2]);
    assert_eq!(ids(&h.app.session.section_hidden), [3]);

    h.app.run("inspect.section", json!({"plane":"YZ","at":20,"replace":2})).unwrap();
    h.frames(3);
    assert!(!crate::browser::saved_section_shown(&h.app, "Pair"), "a single wall is not the saved slice");
    click(&mut h, "eye:Pair");
    assert_eq!(h.app.session.section_slices.get(&2), Some(&4.0));
    assert_eq!(crate::viewport::section_planes(&h.app).len(), 3);
    assert!(crate::browser::saved_section_shown(&h.app, "Pair"));
    h.app.run("inspect.section", json!({"hide":[1,2]})).unwrap();
    h.app.run("inspect.section.save", json!({"name":"Hidden"})).unwrap();
    assert!(!crate::browser::saved_section_shown(&h.app, "Hidden"));
}

#[test]
fn saved_section_eye_distinguishes_coincident_attached_planes() {
    let mut h = box_in_view();
    h.app.run("construct.plane.offset", json!({"base":"XY","name":"Lower","offset":10})).unwrap();
    h.app.run("inspect.section", json!({"plane":"Lower","follow":true,"save":"Inside"})).unwrap();
    h.app.run("inspect.section", json!({"plane":"YZ","at":20,"add":true})).unwrap();
    h.app.run("inspect.section.save", json!({"name":"Pair"})).unwrap();
    h.frames(3);
    assert!(crate::browser::saved_section_shown(&h.app, "Inside"));
    assert!(!crate::browser::saved_section_shown(&h.app, "Pair"), "Save as leaves the live attachment with Inside");
    click(&mut h, "eye:Pair");
    assert!(crate::browser::saved_section_shown(&h.app, "Pair"));
    assert_eq!(h.app.session.section.len(), 3);
    click(&mut h, "eye:Pair");
    assert!(crate::browser::saved_section_shown(&h.app, "Inside"));
    assert_eq!(ids(&h.app.session.section), [1]);
}

/// The X and Y Angle of the dialog's plane.
fn section_angles(h: &Harness) -> (String, String) {
    match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(crate::dialogs::Kind::Section { rx, ry, .. }) => (rx.clone(), ry.clone()),
        other => panic!("not the section dialog: {other:?}"),
    }
}

/// X Angle turns the plane about its own x, then Y Angle about its y as X Angle left it, and the
/// distance runs along the turned normal.
#[test]
fn the_angles_turn_the_plane_about_its_own_axes() {
    let mut h = harness();
    h.app.preferences.viewport_section_status = false;
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    // XZ: x = +X, y = -Z, normal +Y.
    h.app.session.selection = vec![solidcraft_engine::Sel::Plane { name: "XZ".into(), feature: None }];
    h.app.start("inspect.section");
    h.frames(3);
    if let Some(crate::dialogs::Kind::Section { offset, rx, ry, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        (*offset, *rx, *ry) = ("5 mm".into(), "30 deg".into(), "30 deg".into());
    }
    ok(&mut h);
    let (origin, normal) = only_cut(&h);
    let want = solidcraft_kernel::api::Vec3::new(0.5, 0.75, 0.75_f64.sqrt() / 2.0);
    assert!((normal - want).len() < 1e-9, "turned normal: {normal:?}");
    assert!((normal.dot(origin) + 5.0).abs() < 1e-9, "5 mm against the turned normal: {origin:?}");
}

#[test]
fn typing_an_angle_on_a_single_support_preserves_the_distance_expression() {
    use crate::dialogs;
    use cad_values::Vec3;
    for face in [false, true] {
        let mut h = box_in_view();
        h.app.run("parameters.add", json!({"name":"depth","expression":"5 mm"})).unwrap();
        let support = if face {
            dialogs::face_sel(&h.app.session, Vec3::new(12., 6., 20.)).unwrap()
        } else {
            solidcraft_engine::Sel::Plane { name: "XY".into(), feature: None }
        };
        h.app.session.selection = vec![support];
        h.app.start("inspect.section");
        set_offset(&mut h, "depth");
        h.frames(4);
        let base = dialogs::section_cut(&h.app.session, h.app.dialog.as_ref().unwrap()).unwrap().0;
        h.step(&json!({"click":{"handle":"dialog:X Angle"}})).unwrap();
        h.step(&json!({"key":"A","cmd":true})).unwrap();
        h.step(&json!({"text":"30 deg"})).unwrap();
        h.frames(3);
        assert_eq!(section_dialog(&h).0, "depth");
        ok(&mut h);
        let (origin, normal) = only_cut(&h);
        assert!((normal.dot(base.normal()) - 0.75_f64.sqrt()).abs() < 1e-9);
        assert!((normal.dot(origin - base.origin) + 5.).abs() < 1e-9);
    }
}

/// Edit brings the angles back with the plane.
#[test]
fn edit_brings_the_angles_back() {
    let mut h = harness();
    h.app.preferences.viewport_section_status = false;
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.app.session.selection = vec![solidcraft_engine::Sel::Plane { name: "YZ".into(), feature: None }];
    h.app.start("inspect.section");
    h.frames(3);
    if let Some(crate::dialogs::Kind::Section { rx, ry, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        (*rx, *ry) = ("20 deg".into(), "-10 deg".into());
    }
    ok(&mut h);
    crate::dialogs::edit_section_plane(&mut h.app, None);
    h.frames(3);
    assert_eq!(section_angles(&h), ("20 deg".into(), "-10 deg".into()));
}

/// The × on the Section status hides the planes and keeps them in the Analysis folder: its eye
/// brings them back.
#[test]
fn the_status_close_hides_the_planes_and_the_folder_eye_brings_them_back() {
    let mut h = harness();
    h.app.run("inspect.section", json!({"plane":"XY","at":4})).unwrap();
    h.app.run("inspect.section", json!({"plane":"YZ","at":2,"add":true})).unwrap();
    let effect = h.app.session.status_items().into_iter().find(|e| e.command == "inspect.section").unwrap();
    let id = crate::viewport_status::identity(&effect);
    crate::viewport_status::dispatch(&mut h.app, vec![crate::ui_kit::StatusAction::Clear(id)]);
    assert!(h.app.session.section.is_empty(), "nothing cuts");
    assert_eq!(h.app.session.section_hidden.len(), 2, "both planes kept, hidden");
    crate::browser::set_analysis_shown(&mut h.app, true);
    assert_eq!(h.app.session.section.len(), 2, "the folder's eye shows them again");
}

/// A ring turns the plane about the rings' centre: that point stays on the plane, and the
/// distance follows.
#[test]
fn a_ring_turns_the_plane_about_the_rings_centre() {
    let mut h = harness();
    h.app.preferences.viewport_section_status = false;
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.app.session.selection = vec![solidcraft_engine::Sel::Plane { name: "XY".into(), feature: None }];
    h.app.start("inspect.section");
    h.frames(3);
    let mut d = h.app.dialog.take().unwrap();
    if let crate::dialogs::Kind::Section { offset, .. } = &mut d.kind {
        *offset = "10 mm".into();
    }
    // The rings' centre dragged to a point on the cut, 5 mm along x and 8 mm along y.
    d.extra.insert("pivot".into(), json!([5.0, 8.0, -10.0]));
    let ring = |started, done| crate::gizmo::Drag {
        handle: crate::gizmo::Handle::Ring(0),
        change: crate::gizmo::Change::Rotate { axis: 0, angle: 30f64.to_radians() },
        started,
        done,
    };
    crate::dialogs::section_ring_drag(&h.app, &mut d, ring(true, false));
    crate::dialogs::section_ring_drag(&h.app, &mut d, ring(false, true));
    h.app.dialog = Some(d);
    assert_eq!(section_angles(&h).0, "30 deg");
    ok(&mut h);
    let (origin, normal) = only_cut(&h);
    let pivot = solidcraft_kernel::api::Vec3::new(5.0, 8.0, -10.0);
    // The distance is written to a ten-thousandth of a millimetre.
    assert!(normal.dot(pivot - origin).abs() < 1e-3, "the rings' centre stays on the plane: {origin:?} {normal:?}");
}

/// A drag on the plane's x ring sets X Angle.
#[test]
fn the_x_ring_sets_x_angle() {
    let mut h = harness();
    h.app.preferences.viewport_section_status = false;
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    // Along the ring's axis, as the Move dialog's ring test looks: the ring is a true circle on screen.
    h.app.cam = h.app.cam.looking_from(solidcraft_kernel::api::Vec3::X);
    h.app.cam.target = solidcraft_kernel::api::Vec3::ZERO;
    h.app.cam.distance = 220.0;
    // XY: the x ring turns about +X, through Y and Z.
    h.app.session.selection = vec![solidcraft_engine::Sel::Plane { name: "XY".into(), feature: None }];
    h.app.start("inspect.section");
    h.frames(3);
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let radius = crate::gizmo::ring_radius(&proj, solidcraft_kernel::api::Vec3::ZERO).unwrap();
    // The scenario handle sits 60 degrees round the ring: turn it on by 30.
    let target = solidcraft_kernel::api::Vec3::Z * radius;
    h.step(&json!({"drag": [{"handle": "move_rx"}, {"world": [target.x, target.y, target.z]}], "steps": 12})).unwrap();
    h.frames(2);
    assert_eq!(section_angles(&h).0, "30 deg");
}

/// A 60 x 40 x 30 mm box with Section Analysis open on YZ, cutting at X = 20: what lies beyond X = 20
/// is hidden. Looked at from `from`, 0.25 mm a pixel at the middle of the cut. The plane's square is
/// 72 mm wide there, about that middle, so it reaches past the 40 x 30 mm cut face.
fn plane_in_view(from: [f64; 3], perspective: bool) -> Harness {
    let mut h = harness();
    h.call("ui.resize", json!({"width": 1280, "height": 720}));
    h.app.run("solid.box", json!({"length": 60, "width": 40, "height": 30})).unwrap();
    h.app.session.selection = vec![solidcraft_engine::Sel::Plane { name: "YZ".into(), feature: None }];
    h.app.start("inspect.section");
    set_offset(&mut h, "-20 mm");
    let mut cam = h.app.cam.looking_from(from.into());
    (cam.target, cam.distance, cam.fov) = (MIDDLE.into(), 150.0, if perspective { 0.7 } else { 0.0 });
    h.app.cam = cam;
    h.frames(3);
    let covered = |h: &Harness| crate::gizmo::mm_per_px(&crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap()), MIDDLE.into()).unwrap();
    h.app.cam.distance *= 0.25 / covered(&h);
    h.frames(3);
    assert!((covered(&h) - 0.25).abs() < 2e-5);
    h
}

const MIDDLE: [f64; 3] = [20.0, 20.0, 15.0];
/// A point of the cut face clear of the rings and the arrow, one of the square beside the body, and
/// one of the plane beside the square.
const ON_CUT: [f64; 3] = [20.0, 5.0, 4.0];
const ON_SQUARE: [f64; 3] = [20.0, 50.0, 40.0];
const BESIDE: [f64; 3] = [20.0, 62.0, 40.0];
const ASLANT: [f64; 3] = [1.0, -0.8, 0.6];

fn seen(h: &Harness, at: [f64; 3]) -> egui::Pos2 {
    crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap()).to_screen(at.into()).unwrap()
}

fn primary(h: &mut Harness, at: egui::Pos2, pressed: bool, modifiers: egui::Modifiers) {
    h.frame_with_modifiers(vec![egui::Event::PointerMoved(at)], modifiers);
    h.frame_with_modifiers(vec![egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers }], modifiers);
}

fn point_to(h: &mut Harness, at: egui::Pos2, modifiers: egui::Modifiers) {
    h.frame_with_modifiers(vec![egui::Event::PointerMoved(at)], modifiers);
}

/// Drags with the left button from `from` by `by` in 20 moves and lets go. Whether a selection box
/// was drawn on the way.
fn left_drag(h: &mut Harness, from: egui::Pos2, by: egui::Vec2, modifiers: egui::Modifiers) -> bool {
    primary(h, from, true, modifiers);
    let mut boxed = false;
    for k in 1..=20 {
        point_to(h, from + by * (k as f32 / 20.0), modifiers);
        boxed |= h.app.viewport.boxsel.is_some();
    }
    primary(h, from + by, false, modifiers);
    h.frames(2);
    boxed
}

fn distance_mm(h: &Harness) -> f64 {
    crate::length_input::eval(&h.app.session.doc, &section_dialog(h).0, solidcraft_engine::doc::expr::Kind::Length).unwrap()
}

/// The screen direction a growing distance takes the point `at` of the plane in, and how far 1 mm goes.
fn inward(h: &Harness, at: [f64; 3]) -> egui::Vec2 {
    seen(h, [at[0] - 1.0, at[1], at[2]]) - seen(h, at)
}

/// A drag that starts on the cut face or on the plane's square takes the plane along its normal: the
/// point pressed stays under the pointer, whichever field is active. It draws no box, and leaves the
/// selection and the picked plane alone (#40896).
#[test]
fn a_drag_on_a_sections_plane_moves_it() {
    for perspective in [false, true] {
        for from in [ON_CUT, ON_SQUARE] {
            for field in [None, Some("dialog:Distance"), Some("dialog:X Angle"), Some("dialog:field:Plane")] {
                let case = format!("perspective {perspective}, from {from:?}, {field:?} active");
                let mut h = plane_in_view(ASLANT, perspective);
                if let Some(field) = field {
                    let row = crate::scenario::rect_of(field).map(|r| r.center());
                    h.step(&json!({"click": row.map_or_else(|| json!({"handle": field}), |at| json!([at.x, at.y]))})).unwrap();
                    h.frames(3);
                }
                h.app.session.selection = vec![solidcraft_engine::Sel::Body { name: h.app.session.world_state().unwrap().bodies[0].name.clone() }];
                h.frames(2);
                let before = (section_dialog(&h).2, h.app.session.selection.clone());
                let press = seen(&h, from);
                let way = inward(&h, from).normalized() * 80.0;
                primary(&mut h, press, true, Default::default());
                point_to(&mut h, press + way * 0.2, Default::default());
                for k in 5..=20 {
                    point_to(&mut h, press + way * (k as f32 / 20.0), egui::Modifiers::CTRL);
                    assert!(h.app.viewport.boxsel.is_none(), "{case}: no selection box");
                }
                let moved = distance_mm(&h) + 20.0;
                assert!(moved > 10.0, "{case}: moved {moved}");
                let now = seen(&h, [from[0] - moved, from[1], from[2]]);
                assert!((now - (press + way)).length() < 0.2, "{case}: {now:?} under {:?}", press + way);
                let [cut] = crate::viewport::section_planes(&h.app)[..] else { panic!("one cut") };
                assert!((cut.origin.x - (20.0 - moved)).abs() < 1e-6, "{case}: the view cuts there: {cut:?}");
                primary(&mut h, press + way, false, Default::default());
                h.frames(2);
                assert_eq!((section_dialog(&h).2, h.app.session.selection.clone()), before, "{case}: nothing is picked or let go");
                let left = distance_mm(&h);
                point_to(&mut h, press, Default::default());
                assert_eq!(distance_mm(&h), left, "{case}: let go");
            }
        }
    }
}

/// Looking straight at the cut, a drag up and to the left makes the distance larger: 100 pixels at
/// 0.25 mm are 25 mm, on the grid and off it. The other way it gets smaller (#40896).
#[test]
fn a_drag_on_a_sections_plane_works_looking_straight_at_it() {
    let up_left = egui::Vec2::splat(-std::f32::consts::FRAC_1_SQRT_2) * 100.0;
    for perspective in [false, true] {
        for from in [[1.0, 0.0, 0.0], [1.0, -0.06, 0.05]] {
            for on in [ON_CUT, ON_SQUARE] {
                for (by, want) in [(up_left, 25.0), (-up_left, -25.0)] {
                    for modifiers in [Default::default(), egui::Modifiers::CTRL] {
                        let mut h = plane_in_view(from, perspective);
                        let press = seen(&h, on);
                        primary(&mut h, press, true, Default::default());
                        point_to(&mut h, press + by * 0.1, Default::default());
                        for k in 3..=20 {
                            point_to(&mut h, press + by * (k as f32 / 20.0), modifiers);
                        }
                        primary(&mut h, press + by, false, modifiers);
                        let moved = distance_mm(&h) + 20.0;
                        assert!(
                            (moved - want).abs() < 0.02,
                            "perspective {perspective}, seen from {from:?}, on {on:?}, {modifiers:?}: moved {moved}"
                        );
                    }
                }
            }
        }
    }
}

/// From straight at the cut to square to its normal, one pixel of a drag on the plane takes it at
/// most as far as 6 pixels cover (#40896).
#[test]
fn no_pixel_of_a_drag_on_a_sections_plane_is_worth_more_than_six() {
    for perspective in [false, true] {
        for degrees in [0.0_f64, 5.0, 9.5, 10.5, 15.0, 30.0, 60.0, 85.0] {
            use cad_geom::det::DetMath;
            let (s, c) = (degrees.to_radians().det_sin(), degrees.to_radians().det_cos());
            for sign in [1.0, -1.0] {
                let mut h = plane_in_view([c, -s * 0.8, s * 0.6], perspective);
                // On the wall of the cut face, 10 mm off the middle, where perspective counts little.
                let press = seen(&h, [20.0, 11.0, 6.0]);
                let way = if degrees < 10.0 { egui::Vec2::splat(-std::f32::consts::FRAC_1_SQRT_2) } else { inward(&h, MIDDLE).normalized() } * sign;
                primary(&mut h, press, true, Default::default());
                let (mut last, mut at) = (-20.0, 0);
                // The first move past the click's reach counts from the press.
                point_to(&mut h, press + way * 7.0, Default::default());
                for k in 7..=40 {
                    point_to(&mut h, press + way * k as f32, egui::Modifiers::CTRL);
                    let now = distance_mm(&h);
                    if now != last {
                        let most = 6.0 * 0.26 * f64::from(k - at);
                        assert!((now - last).abs() <= most, "perspective {perspective}, {degrees} degrees, pixel {k}: {last} to {now}");
                        (last, at) = (now, k);
                    }
                }
                primary(&mut h, press + way * 40.0, false, Default::default());
                assert!((last + 20.0).abs() > 0.4 * 40.0 * 0.25, "perspective {perspective}, {degrees} degrees: 40 pixels only to {last}");
            }
        }
    }
}

/// A short click on the cut face, the hand trembling a little, does what it did before: the click is
/// the picker's and the distance keeps its text (#40896).
#[test]
fn a_short_click_on_a_sections_cut_face_leaves_the_distance() {
    for perspective in [false, true] {
        let mut h = plane_in_view(ASLANT, perspective);
        set_offset(&mut h, "-(10 + 10) mm");
        h.frames(3);
        let press = seen(&h, ON_CUT);
        primary(&mut h, press, true, Default::default());
        for by in [(2.0, 1.0), (-4.0, 2.0), (3.0, -3.0)] {
            for modifiers in [egui::Modifiers::CTRL, Default::default()] {
                point_to(&mut h, press + egui::Vec2::from(by), modifiers);
                assert_eq!(section_dialog(&h).0, "-(10 + 10) mm", "still a click");
            }
        }
        primary(&mut h, press + egui::vec2(1.0, -2.0), false, Default::default());
        h.frames(3);
        assert_eq!(section_dialog(&h).0, "-(10 + 10) mm");
    }
}

/// Beside the plane, and on it with a modifier held as it starts, a drag is a selection box, as ever.
/// With Show Planes off no square is there to take: only the cut face (#40896).
#[test]
fn a_drag_beside_a_sections_plane_is_a_selection_box() {
    let by = egui::vec2(-60.0, 45.0);
    for perspective in [false, true] {
        let mut h = plane_in_view(ASLANT, perspective);
        let (cut, square, beside) = (seen(&h, ON_CUT), seen(&h, ON_SQUARE), seen(&h, BESIDE));
        assert!(left_drag(&mut h, beside, by, Default::default()), "perspective {perspective}: a box from beside the plane");
        assert_eq!(section_dialog(&h).0, "-20 mm");
        assert!(left_drag(&mut h, cut, by, egui::Modifiers::SHIFT), "perspective {perspective}: a box with Shift held");
        assert_eq!(section_dialog(&h).0, "-20 mm");

        let mut h = plane_in_view(ASLANT, perspective);
        h.app.dialog.as_mut().unwrap().extra.insert("planes_hidden".into(), json!(true));
        h.frames(2);
        assert!(left_drag(&mut h, square, by, Default::default()), "perspective {perspective}: no square is drawn");
        assert_eq!(section_dialog(&h).0, "-20 mm");
        let mut h = plane_in_view(ASLANT, perspective);
        h.app.dialog.as_mut().unwrap().extra.insert("planes_hidden".into(), json!(true));
        h.frames(2);
        assert!(!left_drag(&mut h, cut, by, Default::default()), "perspective {perspective}: the cut face is there");
        assert_ne!(section_dialog(&h).0, "-20 mm");
    }
}

/// The rings and their centre lie over the plane and go before it: with a pointer that hovers first
/// they take the press, and with a press that comes at once the plane still leaves it (#40896).
#[test]
fn a_sections_rings_and_centre_go_before_its_plane() {
    for hovers in [true, false] {
        for handle in ["move_rx", "move_ry", "centre"] {
            let mut h = plane_in_view(ASLANT, false);
            let from = if handle == "centre" { seen(&h, MIDDLE) } else { crate::scenario::handle_at(handle).unwrap_or_else(|| panic!("{handle}")) };
            let angles = section_angles(&h);
            if hovers {
                point_to(&mut h, from, Default::default());
                h.frames(2);
            }
            let press = egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() };
            h.frame_with(vec![egui::Event::PointerMoved(from), press]);
            for k in 1..=20 {
                point_to(&mut h, from + egui::vec2(-2.0, 1.5) * k as f32, Default::default());
                assert!(h.app.viewport.section_plane_drag.is_none(), "{handle}, hovers {hovers}");
            }
            primary(&mut h, from + egui::vec2(-40.0, 30.0), false, Default::default());
            h.frames(2);
            let d = h.app.dialog.as_ref().unwrap();
            if handle != "centre" {
                assert_eq!(section_angles(&h) != angles, hovers, "{handle}, hovers {hovers}");
                assert!(hovers || section_dialog(&h).0 == "-20 mm", "{handle}");
            } else if hovers {
                // The Distance arrow's tip lies on the centre too.
                assert!(d.extra.contains_key("pivot") || section_dialog(&h).0 != "-20 mm");
            }
        }
    }
}

/// Turning, panning and zooming the view work over the plane as beside it, and leave it where it is
/// (#40896).
#[test]
fn a_sections_plane_leaves_navigation_alone() {
    use egui::PointerButton::{Middle, Primary, Secondary};
    let camera = |h: &Harness| (h.app.cam.target, h.app.cam.distance, h.app.cam.eye());
    for (button, modifiers, space) in [
        (Middle, egui::Modifiers::default(), false),
        (Middle, egui::Modifiers::SHIFT, false),
        (Secondary, egui::Modifiers::default(), false),
        (Primary, egui::Modifiers::default(), true),
    ] {
        let case = format!("{button:?}, {modifiers:?}, Space {space}");
        let mut h = plane_in_view(ASLANT, false);
        let (before, from) = (camera(&h), seen(&h, ON_SQUARE));
        let key = |pressed| egui::Event::Key { key: egui::Key::Space, physical_key: None, pressed, repeat: false, modifiers };
        h.ctx.memory_mut(|m| m.stop_text_input());
        point_to(&mut h, from, modifiers);
        if space {
            h.frame_with(vec![key(true)]);
        }
        let press = |pos, pressed| egui::Event::PointerButton { pos, button, pressed, modifiers };
        h.frame_with_modifiers(vec![press(from, true)], modifiers);
        for k in 1..=10 {
            point_to(&mut h, from + egui::vec2(-6.0, 4.0) * k as f32, modifiers);
        }
        h.frame_with_modifiers(vec![press(from + egui::vec2(-60.0, 40.0), false)], modifiers);
        if space {
            h.frame_with(vec![key(false)]);
        }
        h.frames(2);
        assert_ne!(camera(&h), before, "{case}: the view moves");
        assert_eq!(section_dialog(&h).0, "-20 mm", "{case}");
    }
    let mut h = plane_in_view(ASLANT, false);
    let (before, from) = (camera(&h), seen(&h, ON_SQUARE));
    point_to(&mut h, from, Default::default());
    let wheel = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: egui::vec2(0.0, 2.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: Default::default(),
    };
    h.frame_with(vec![wheel]);
    h.frames(20);
    assert_ne!(camera(&h), before, "the wheel zooms");
    assert_eq!(section_dialog(&h).0, "-20 mm");
}

/// Back at the press, the distance is the one from before the drag, as it was typed, on the grid and
/// off it. One drag is one Undo step of the dialog (#40896).
#[test]
fn a_drag_on_a_sections_plane_back_at_its_start_gives_the_distance_typed() {
    const TYPED: &str = "-20.37 mm + 1/8 mm";
    for (from, perspective) in [([1.0, 0.0, 0.0], false), ([1.0, 0.0, 0.0], true), (ASLANT, false), (ASLANT, true)] {
        let mut h = plane_in_view(from, perspective);
        set_offset(&mut h, TYPED);
        h.frames(3);
        let press = seen(&h, ON_SQUARE);
        let away = egui::vec2(-60.0, -40.0);
        primary(&mut h, press, true, Default::default());
        h.frames(3);
        assert_eq!(section_dialog(&h).0, TYPED, "the press alone");
        for modifiers in [Default::default(), egui::Modifiers::CTRL] {
            point_to(&mut h, press + away, modifiers);
            assert_ne!(section_dialog(&h).0, TYPED, "{from:?}: it moves");
            point_to(&mut h, press, modifiers);
            assert_eq!(section_dialog(&h).0, TYPED, "{from:?}, {modifiers:?}: back at the press");
        }
        for k in 1..=10 {
            point_to(&mut h, press + away * (k as f32 / 10.0), Default::default());
        }
        primary(&mut h, press + away, false, Default::default());
        h.frames(2);
        assert_ne!(section_dialog(&h).0, TYPED);
        let features = h.app.session.doc.features.len();
        h.step(&json!({"key": "Z", "cmd": true})).unwrap();
        h.frames(2);
        assert_eq!(section_dialog(&h).0, TYPED, "{from:?}: one Undo takes the drag back");
        assert_eq!(h.app.session.doc.features.len(), features, "and nothing of the design");
    }
}

/// Either wall of a slice takes the slab along, its thickness as it was; another section's cut face
/// is not the plane being edited (#40896).
#[test]
fn a_drag_on_a_slices_walls_moves_the_slab_and_only_that_section() {
    for wall in [23.0, 17.0] {
        let mut h = plane_in_view(ASLANT, false);
        if let Some(crate::dialogs::Kind::Section { slice, thickness, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            (*slice, *thickness) = (true, "6 mm".into());
        }
        h.frames(3);
        // Where only that wall's square is: past the end of the other one's.
        let side = if wall > 20.0 { -14.5 } else { 54.5 };
        let from = seen(&h, [wall, side, if wall > 20.0 { 0.0 } else { 40.0 }]);
        let by = inward(&h, MIDDLE).normalized() * 40.0;
        assert!(!left_drag(&mut h, from, by, Default::default()), "wall at {wall}");
        let distance = distance_mm(&h);
        assert!(distance > -14.0, "wall at {wall}: {distance}");
        let cuts: Vec<f64> = crate::viewport::section_planes(&h.app).iter().map(|c| c.origin.x).collect();
        assert!(cuts.len() == 2 && (cuts[0] - cuts[1] - 6.0).abs() < 1e-9 && (cuts[0] + distance - 3.0).abs() < 1e-9, "{cuts:?}, {distance}");
    }

    let mut h = box_in_view();
    corner(&mut h);
    let first = h.app.session.section[0];
    menu_at(&mut h, [20.0, first.origin.y, 10.0]);
    pick(&mut h, "Edit Section View");
    h.app.dialog.as_mut().unwrap().extra.insert("planes_hidden".into(), json!(true));
    h.frames(3);
    let before = section_dialog(&h).0;
    let other = seen(&h, [h.app.session.section[1].origin.x, 28.5, 1.5]);
    assert!(crate::view_pick::section_plane_at(&h.app, other).is_some_and(|c| c.id != first.id), "the other plane's cut face");
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    assert!(!crate::canvas::owns_pointer(&h.app, &proj, other), "clear of the rings");
    assert!(left_drag(&mut h, other, egui::vec2(30.0, 30.0), Default::default()), "a selection box, as before");
    assert_eq!(section_dialog(&h).0, before);
}

/// #32599: Delete on a row of the dialog's Saved sections list dropped the saved section and
/// left its plane cutting the model, with no row left to name it; the next preview and Apply
/// joined that plane. `inspect.section.delete` takes the section's planes off show with it.
/// A saved section that is not on show goes without touching the cut. A dialog opened on the
/// saved section goes on as a new plane after its Delete: Done then cuts with one plane and
/// does not save "Cut A" back.
#[test]
fn the_dialogs_delete_takes_a_saved_sections_cut_off_the_model() {
    let mut h = harness();
    h.app.run("solid.box", json!({"length":100,"width":60,"height":40})).unwrap();
    h.app.run("inspect.section", json!({"plane":"XZ","at":30,"save":"Cut A"})).unwrap();
    assert_eq!(h.app.session.section.len(), 1, "the saved section is on show");
    crate::dialogs::edit_section_plane(&mut h.app, None);
    h.frames(3);
    assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::Section { .. })));
    click(&mut h, "section:delete:Cut A");
    h.frames(3);
    assert!(h.app.session.doc.saved_sections.is_empty(), "the saved section is gone");
    assert!(h.app.session.section.is_empty() && h.app.session.section_hidden.is_empty(), "and so is its cut: {:?}", h.app.session.section);
    assert!(h.app.session.section_cuts().is_empty());

    // Another cut on show stays when a saved section that is not on show is deleted.
    let mut h = harness();
    h.app.run("solid.box", json!({"length":100,"width":60,"height":40})).unwrap();
    h.app.run("inspect.section", json!({"plane":"XZ","at":30,"save":"Cut A"})).unwrap();
    h.app.run("inspect.section", json!({"plane":"XY","at":10})).unwrap();
    let before = only_cut(&h);
    crate::dialogs::edit_section_plane(&mut h.app, None);
    h.frames(3);
    click(&mut h, "section:delete:Cut A");
    h.frames(3);
    assert!(h.app.session.doc.saved_sections.is_empty());
    let after = only_cut(&h);
    assert!((after.0 - before.0).len() < 1e-9 && (after.1 - before.1).len() < 1e-9, "{after:?} vs {before:?}");

    // Opened on the saved section, deleted there, then Done.
    let mut h = harness();
    h.app.run("solid.box", json!({"length":100,"width":60,"height":40})).unwrap();
    h.app.run("inspect.section", json!({"plane":"XZ","at":30,"save":"Cut A"})).unwrap();
    crate::dialogs::edit_saved_section(&mut h.app, "Cut A");
    h.frames(3);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(matches!(d.kind, crate::dialogs::Kind::Section { edit: Some(_), .. }), "the dialog edits the section's plane");
    click(&mut h, "section:delete:Cut A");
    h.frames(3);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(matches!(d.kind, crate::dialogs::Kind::Section { edit: None, .. }), "the plane it edited is gone");
    assert!(!d.extra.contains_key("saved"));
    crate::dialogs::confirm(&mut h.app);
    h.frames(3);
    assert!(h.app.dialog.is_none(), "Done goes through: {:?}", h.app.status);
    assert_eq!(h.app.session.section.len(), 1, "one plane, the dialog's");
    assert!(!h.app.session.doc.saved_sections.iter().any(|x| x.name == "Cut A"), "the deleted section is not saved back");
}

/// A 60 x 40 x 25 block with a radius 8 hole along Z at (30, 20), cut through the hole's axis at
/// Y = 20: two cut faces of 22 x 25 mm.
fn block_cut_through_its_hole() -> Harness {
    let mut h = harness();
    h.app.preferences.quick_measure = true;
    h.app.run("solid.box", json!({"length": 60, "width": 40, "height": 25, "corner": [0, 0, 0], "body_name": "Block"})).unwrap();
    h.app.run("solid.cylinder", json!({"base": [30, 20, 0], "radius": 8, "height": 25, "operation": "cut", "targets": ["Block"]})).unwrap();
    // The far side is kept, so the view from the front looks at the cut.
    h.app.run("inspect.section", json!({"plane": "XZ", "at": 20, "flip": true})).unwrap();
    h.app.cam = solidcraft_engine::view::home_camera(&h.app.session).unwrap();
    h.frames(3);
    h
}

/// Run frames until `done`: a cut face is found on a thread of its own.
fn wait(h: &mut Harness, what: &str, done: impl Fn(&Harness) -> bool) {
    for _ in 0..400 {
        if done(h) {
            return;
        }
        h.frames(1);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("{what}: {:?}", h.app.session.selection);
}

/// Whether the Measure window shows the distance of a pair.
fn measured(h: &Harness) -> bool {
    let kind = h.app.dialog.as_ref().map(|d| &d.kind);
    matches!(kind, Some(crate::dialogs::Kind::Measure { result: Some(r), .. }) if r["distance_mm"].is_number())
}

fn cut_faces(h: &Harness) -> Vec<cad_values::Vec3> {
    let point = |s: &solidcraft_engine::Sel| match s {
        solidcraft_engine::Sel::CutFace { body, plane: 1, point } if body == "Block" => Some(*point),
        _ => None,
    };
    h.app.session.selection.iter().filter_map(point).collect()
}

/// A click on a cut face picks it, lit and measured as a planar face is; Ctrl+click adds the other
/// and takes one out again wherever on it the click is; and it goes when the section moves (#6620).
#[test]
fn a_cut_face_is_clicked_measured_and_let_go() {
    let mut h = block_cut_through_its_hole();
    h.step(&json!({"click": {"world": [5, 20, 5]}})).unwrap();
    let [point] = cut_faces(&h)[..] else { panic!("one cut face: {:?}", h.app.session.selection) };
    assert!((point.y - 20.0).abs() < 1e-6, "on the plane: {point:?}");
    wait(&mut h, "its size shows", |h| !h.app.quick_measure.lines(&h.app).is_empty());
    let rows = h.app.quick_measure.lines(&h.app);
    let size = |v: f64, power| crate::prefs::show_mm(&h.app, v, power);
    assert_eq!(rows, vec![("Area".to_string(), size(550.0, 2)), ("Perimeter".to_string(), size(94.0, 1))]);
    let sel = h.app.session.selection[0].clone();
    wait(&mut h, "it lights up", |h| crate::cut_face::lit(&h.app, &sel) != 0);

    h.step(&json!({"click": {"world": [55, 20, 5]}, "ctrl": true})).unwrap();
    assert_eq!(cut_faces(&h).len(), 2);
    let both = h.app.session.selection.clone();
    wait(&mut h, "both are found", |h| both.iter().all(|s| crate::cut_face::lit(&h.app, s) != 0));
    h.step(&json!({"click": {"world": [10, 20, 18]}, "ctrl": true})).unwrap();
    assert!(matches!(cut_faces(&h)[..], [p] if p.x > 40.0), "the other place on the first one takes it out: {:?}", h.app.session.selection);

    h.app.run("inspect.section", json!({"plane": "XZ", "at": 22, "flip": true, "replace": 1})).unwrap();
    h.frames(2);
    assert!(h.app.session.selection.is_empty(), "the section moved: {:?}", h.app.session.selection);
    // Without a section the same click picks the body's own faces, as ever.
    h.app.run("inspect.section", json!({"clear": true})).unwrap();
    h.frames(3);
    h.step(&json!({"click": {"world": [5, 0, 5]}})).unwrap();
    assert!(matches!(h.app.session.selection[..], [solidcraft_engine::Sel::Face { .. }]), "{:?}", h.app.session.selection);
}

/// Measure takes a cut face; a tool that needs a face of the body refuses it and says why, whether
/// the cut face is clicked in its window or was selected before (#6620).
#[test]
fn a_cut_face_is_measured_but_is_no_face_of_the_body() {
    let mut h = block_cut_through_its_hole();
    h.app.start("inspect.measure");
    h.frames(2);
    h.step(&json!({"click": {"world": [5, 20, 5]}})).unwrap();
    h.step(&json!({"click": {"world": [55, 20, 5]}})).unwrap();
    wait(&mut h, "both cut faces are found, then measured", measured);
    let d = h.app.dialog.as_ref().expect("Measure");
    assert!(
        matches!(d.inputs[0].items[..], [solidcraft_engine::Sel::CutFace { .. }, solidcraft_engine::Sel::CutFace { .. }]),
        "{:?}",
        d.inputs[0].items
    );
    let crate::dialogs::Kind::Measure { result: Some(result), .. } = &d.kind else { panic!("a measurement: {:?}", d.kind) };
    let apart = result["distance_mm"].as_f64().unwrap_or(f64::NAN);
    assert!((apart - 16.0).abs() < 1e-6, "the hole is 16 mm wide: {result}");
    crate::dialogs::cancel(&mut h.app);
    h.app.session.selection.clear();
    h.frames(2);

    let refused = |h: &Harness| h.app.dialog.as_ref().and_then(|d| d.pick_refused);
    h.app.start("solid.shell");
    h.frames(2);
    assert_eq!(refused(&h), None);
    h.step(&json!({"click": {"world": [5, 20, 5]}})).unwrap();
    assert_eq!(refused(&h), Some("cut_face.no_model_face"));
    assert!(h.app.dialog.as_ref().is_some_and(|d| d.inputs.iter().all(|i| i.items.is_empty())), "nothing is picked");
    crate::dialogs::cancel(&mut h.app);
    h.frames(2);

    h.step(&json!({"click": {"world": [5, 20, 5]}})).unwrap();
    assert_eq!(cut_faces(&h).len(), 1);
    h.app.start("solid.shell");
    h.frames(3);
    assert_eq!(refused(&h), Some("cut_face.no_model_face"));
    assert!(crate::scenario::rect_of("dialog:pick_refused").is_some(), "it is read under the form, though the thickness has the keyboard");
}

/// Once the pointer was on a cut face, its edges and corners are clicked as a body's are, and
/// Measure gives the distance between two (#6620): the hole through the block is 16 mm wide.
#[test]
fn the_edges_and_corners_of_a_cut_are_clicked_and_measured() {
    use solidcraft_engine::Sel;
    let mut h = block_cut_through_its_hole();
    let borders = |h: &Harness| h.app.cut_faces.offered();
    for (n, x) in [(1, 11), (2, 49)] {
        h.step(&json!({"move": {"world": [x, 20, 12]}})).unwrap();
        wait(&mut h, "the cut face offers its border", |h| borders(h) == n);
    }
    h.step(&json!({"click": {"world": [22, 20, 0]}})).unwrap();
    assert!(matches!(h.app.session.selection[..], [Sel::CutVertex { point, .. }] if point.dist(cad_values::Vec3::new(22.0, 20.0, 0.0)) < 1e-6));
    h.step(&json!({"click": {"world": [22, 20, 8]}})).unwrap();
    assert!(matches!(h.app.session.selection[..], [Sel::CutEdge { .. }]), "{:?}", h.app.session.selection);
    wait(&mut h, "its length shows", |h| !h.app.quick_measure.lines(&h.app).is_empty());
    let length = |h: &Harness, mm: f64| h.app.quick_measure.lines(&h.app) == vec![("Length".to_string(), crate::prefs::show_mm(&h.app, mm, 1))];
    assert!(length(&h, 25.0), "{:?}", h.app.quick_measure.lines(&h.app));
    // Another plane that shortens it and leaves the picked place is measured too.
    h.app.run("inspect.section", json!({"plane": "XY", "at": 20, "add": true})).unwrap();
    wait(&mut h, "its length up to that plane", |h| length(h, 20.0));
    h.app.run("inspect.section", json!({"remove": 2})).unwrap();
    wait(&mut h, "its whole length again", |h| length(h, 25.0));

    // It is no edge of the body.
    h.app.start("solid.fillet");
    h.frames(3);
    let d = h.app.dialog.as_ref().expect("Fillet");
    assert_eq!((d.pick_refused, d.inputs[0].items.len()), (Some("cut_edge.no_model_edge"), 0));
    crate::dialogs::cancel(&mut h.app);
    h.app.session.selection.clear();
    h.frames(2);

    h.app.start("inspect.measure");
    h.frames(2);
    h.step(&json!({"click": {"world": [22, 20, 8]}})).unwrap();
    h.step(&json!({"click": {"world": [38, 20, 0]}})).unwrap();
    wait(&mut h, "an edge and a corner of the cut are measured", measured);
    let d = h.app.dialog.as_ref().expect("Measure");
    assert!(matches!(d.inputs[0].items[..], [Sel::CutEdge { .. }, Sel::CutVertex { .. }]), "{:?}", d.inputs[0].items);
    let crate::dialogs::Kind::Measure { result: Some(result), .. } = &d.kind else { panic!("a measurement: {:?}", d.kind) };
    assert!((result["distance_mm"].as_f64().unwrap_or(f64::NAN) - 16.0).abs() < 1e-6, "{result}");
}

/// What is measured of a cut face follows the section (#6620): another plane that takes a part of
/// it off and leaves the picked place changes the readout, and the open Measure tool's result. Cut
/// again at X = 10 the 22 x 25 mm face is 10 x 25 = 250 mm², 70 mm round.
#[test]
fn a_measured_cut_face_follows_the_sections_other_planes() {
    let mut h = block_cut_through_its_hole();
    let at_x = json!({"plane": "YZ", "at": 10, "add": true});
    let rows = |h: &Harness, area: f64, round: f64| {
        let size = |v: f64, power| crate::prefs::show_mm(&h.app, v, power);
        vec![("Area".to_string(), size(area, 2)), ("Perimeter".to_string(), size(round, 1))]
    };
    h.step(&json!({"click": {"world": [5, 20, 5]}})).unwrap();
    wait(&mut h, "the whole face's size", |h| h.app.quick_measure.lines(&h.app) == rows(h, 550.0, 94.0));
    h.app.run("inspect.section", at_x.clone()).unwrap();
    wait(&mut h, "the smaller face's size", |h| h.app.quick_measure.lines(&h.app) == rows(h, 250.0, 70.0));
    assert_eq!(cut_faces(&h).len(), 1, "the pick stays");

    h.app.session.selection.clear();
    h.app.run("inspect.section", json!({"remove": 2})).unwrap();
    h.frames(2);
    h.app.start("inspect.measure");
    h.frames(2);
    h.step(&json!({"click": {"world": [5, 20, 5]}})).unwrap();
    let measured = |h: &Harness, area: f64| {
        let kind = h.app.dialog.as_ref().map(|d| &d.kind);
        let Some(crate::dialogs::Kind::Measure { result: Some(r), .. }) = kind else { return false };
        r["items"][0]["area_mm2"].as_f64().is_some_and(|a| (a - area).abs() < 1e-6)
    };
    wait(&mut h, "Measure has the whole face", |h| measured(h, 550.0));
    h.app.run("inspect.section", at_x).unwrap();
    wait(&mut h, "Measure has the smaller face", |h| measured(h, 250.0));
}

/// The place a picked edge of a cut is kept at lies on that edge, also where the lines it is drawn
/// with run further off it than the other rim is away (#6620): a ⌀100 mm tube, its wall 0.01 mm.
#[test]
fn a_picked_edge_of_a_thin_ring_is_kept_on_its_own_rim() {
    let mut h = harness();
    h.app.run("solid.cylinder", json!({"base": [0, 0, 0], "radius": 50, "height": 20, "body_name": "Tube"})).unwrap();
    h.app.run("solid.cylinder", json!({"base": [0, 0, 0], "radius": 49.99, "height": 20, "operation": "cut", "targets": ["Tube"]})).unwrap();
    h.app.run("inspect.section", json!({"plane": "XY", "at": 10})).unwrap();
    let on = solidcraft_engine::Sel::CutEdge { body: "Tube".into(), plane: 1, point: cad_values::Vec3::new(50.0, 0.0, 10.0) };
    let face = h.app.session.cut_face(&on).expect("the ring");
    let mesh = face.sheet().expect("its sheet").mesh();
    assert!(mesh.edges.len() >= 2, "both rims");
    for i in 0..mesh.edges.len() {
        let (found, off) = face.edge_at(crate::cut_face::middle(&mesh, i)).expect("an edge");
        assert!(off < 1e-6 && (found == i || mesh.circular_rim(i).contains(&found)), "{i}: {found}, {off} mm off");
    }
}

/// A click between the two rims of a thin ring takes the one under the pointer (#40194): half-way
/// along a drawn line, which runs further off its rim than the wall of the same tube is thick.
#[test]
fn a_click_on_a_thin_rings_rim_takes_that_rim() {
    use cad_geom::det::DetMath;
    use solidcraft_engine::Sel;
    let mut h = harness();
    h.call("ui.resize", json!({"width": 1280, "height": 720}));
    h.app.run("solid.cylinder", json!({"base": [0, 0, 0], "radius": 50, "height": 20, "body_name": "Tube"})).unwrap();
    h.app.run("solid.cylinder", json!({"base": [0, 0, 0], "radius": 49.99, "height": 20, "operation": "cut", "targets": ["Tube"]})).unwrap();
    h.app.run("inspect.section", json!({"plane": "XY", "at": 10})).unwrap();
    // Aslant from the front: there the tube's lower rims lie well below the cut on screen.
    h.app.cam = h.app.cam.looking_from(cad_values::Vec3::new(0.0, -1.0, 1.0));
    (h.app.cam.target, h.app.cam.distance, h.app.cam.fov) = (cad_values::Vec3::new(0.0, 0.0, 10.0), 200.0, 0.0);
    h.frames(3);
    // In the wall where the drawn lines of both rims have a corner, the frontmost: between their
    // corners the lines are off the wall.
    let radius = |p: cad_values::Vec3| p.x.det_hypot(p.y);
    let body = h.app.session.world_state().unwrap().bodies[0].mesh();
    let outer = body.positions.iter().copied().filter(|p| (radius(*p) - 50.0).abs() < 1e-9);
    let corner = outer.min_by(|a, b| a.y.total_cmp(&b.y)).expect("the outer wall");
    let on = |p: cad_values::Vec3, r: f64| [p.x * r / radius(p), p.y * r / radius(p), 10.0];
    h.step(&json!({"move": {"world": on(corner, 49.995)}})).unwrap();
    wait(&mut h, "the ring offers its rims", |h| h.app.cut_faces.offered() == 1);
    let picked = Sel::CutEdge { body: "Tube".into(), plane: 1, point: on(corner, 50.0).into() };
    let mesh = h.app.session.cut_face(&picked).expect("the ring").sheet().expect("its sheet").mesh();
    let front = |ends: &&[cad_values::Vec3]| ends[0].y < -40.0 && ends[1].y < -40.0;
    let outer = mesh.edges.iter().filter(|line| radius(line[0]) > 49.995);
    let halves: Vec<_> = outer.flat_map(|line| line.windows(2)).filter(front).map(|ends| (ends[0] + ends[1]) * 0.5).collect();
    let runs_off = halves.iter().map(|half| 50.0 - radius(*half)).fold(0.0, f64::max);
    assert!(halves.len() >= 10 && runs_off > 0.01, "the drawn lines run {runs_off} mm off their rim, less than the wall is thick");
    // One rim after the other: two clicks in one place would be a double-click.
    for r in [50.0, 49.99] {
        for half in &halves {
            let at = on(*half, r);
            h.step(&json!({"click": {"world": at}})).unwrap();
            let [Sel::CutEdge { point, .. }] = &h.app.session.selection[..] else { panic!("{at:?}: {:?}", h.app.session.selection) };
            assert!((radius(*point) - r).abs() < 1e-6, "at {at:?}: the rim of radius {}", radius(*point));
        }
    }
}

/// While a preview shows a part somewhere else, its cut face is measured there (#6620), by the
/// readout and by Measure, and back in its place after. A 60 x 40 x 25 mm block cut through its
/// ⌀16 mm hole has a face of 22 x 25 mm; shown 12 mm further back the cut misses the hole and is
/// 60 x 25 = 1500 mm², 170 mm round.
#[test]
fn a_cut_face_is_measured_where_a_preview_shows_its_part() {
    let mut h = harness();
    h.app.preferences.quick_measure = true;
    h.app.run("component.create", json!({"name": "Slider"})).unwrap();
    h.app.run("solid.box", json!({"length": 60, "width": 40, "height": 25, "corner": [0, 0, 0], "body_name": "Block"})).unwrap();
    h.app.run("solid.cylinder", json!({"base": [30, 20, 0], "radius": 8, "height": 25, "operation": "cut", "targets": ["Block"]})).unwrap();
    h.app.run("inspect.section", json!({"plane": "XZ", "at": 20, "flip": true})).unwrap();
    h.app.cam = solidcraft_engine::view::home_camera(&h.app.session).unwrap();
    h.frames(3);
    let face = json!({"type": "cut_face", "body": "Block", "plane": 1, "point": [5, 20, 5]});
    let show_at = |h: &mut Harness, y: f64| {
        let part = &h.app.session.doc.occurrences[0];
        let mut pose = part.transform;
        pose[3][1] += y;
        let moves = [(part.id, pose)].into();
        h.app.session.drag_preview = Some(solidcraft_engine::DragPreview { design: h.app.session.doc.clone(), moves });
    };
    let reads = |h: &Harness, area: f64, round: f64| {
        let size = |v: f64, power| crate::prefs::show_mm(&h.app, v, power);
        h.app.quick_measure.lines(&h.app) == [("Area".to_string(), size(area, 2)), ("Perimeter".to_string(), size(round, 1))]
    };
    h.app.run("select.set", json!({"items": [face]})).unwrap();
    wait(&mut h, "the face where the part is", |h| reads(h, 550.0, 94.0));
    show_at(&mut h, 12.0);
    wait(&mut h, "the face where the part shows", |h| reads(h, 1500.0, 170.0));
    h.app.session.drag_preview = None;
    wait(&mut h, "the face where the part is again", |h| reads(h, 550.0, 94.0));

    h.app.session.selection.clear();
    h.app.start("inspect.measure");
    h.frames(2);
    h.step(&json!({"click": {"world": [5, 20, 5]}})).unwrap();
    let measured = |h: &Harness, area: f64| {
        let kind = h.app.dialog.as_ref().map(|d| &d.kind);
        let Some(crate::dialogs::Kind::Measure { result: Some(r), .. }) = kind else { return false };
        r["items"][0]["area_mm2"].as_f64().is_some_and(|a| (a - area).abs() < 1e-6)
    };
    wait(&mut h, "Measure has the face where the part is", |h| measured(h, 550.0));
    show_at(&mut h, 12.0);
    wait(&mut h, "Measure has the face where the part shows", |h| measured(h, 1500.0));
}

/// A cut face is its own body's, however many walls of another body stand in front of it
/// (#40181): 35 ribs of a comb, then the block that is cut.
#[test]
fn a_cut_face_behind_many_ribs_is_the_bodys_that_is_cut() {
    use solidcraft_engine::Sel;
    let mut h = harness();
    h.app.run("solid.box", json!({"length": 60, "width": 70, "height": 2, "corner": [0, 0, 0], "body_name": "Comb"})).unwrap();
    for i in 0..35 {
        let rib = json!({"length": 60, "width": 1, "height": 25, "corner": [0, 2 * i, 0], "operation": "join", "targets": ["Comb"]});
        h.app.run("solid.box", rib).unwrap();
    }
    h.app.run("solid.box", json!({"length": 60, "width": 20, "height": 25, "corner": [0, 90, 0], "body_name": "Block"})).unwrap();
    h.app.run("inspect.section", json!({"plane": "XZ", "at": 100, "flip": true})).unwrap();
    // Straight along the ribs' normals, so the pointer's ray goes through every one of them.
    h.app.cam = h.app.cam.looking_from(-cad_values::Vec3::Y);
    (h.app.cam.target, h.app.cam.distance, h.app.cam.fov) = (cad_values::Vec3::new(30.0, 100.0, 12.0), 300.0, 0.0);
    h.frames(3);
    h.step(&json!({"click": {"world": [30, 100, 12]}})).unwrap();
    assert!(matches!(&h.app.session.selection[..], [Sel::CutFace { body, .. }] if body == "Block"), "{:?}", h.app.session.selection);
}

/// However many cut faces are picked, each stays found (#6620): looking for one never forgets
/// another, so they all stay lit and the search comes to an end.
#[test]
fn many_picked_cut_faces_all_stay_lit() {
    let mut h = harness();
    let picks: Vec<_> = (0..30)
        .map(|i| {
            let (x, name) = (20 * i, format!("Block {i}"));
            h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "body_name": name})).unwrap();
            json!({"type": "cut_face", "body": name, "plane": 1, "point": [x + 5, 5, 5]})
        })
        .collect();
    h.app.run("inspect.section", json!({"plane": "XZ", "at": 5})).unwrap();
    h.app.run("select.set", json!({"items": picks})).unwrap();
    let lit = |h: &Harness| h.app.session.selection.iter().filter(|s| crate::cut_face::lit(&h.app, s) != 0).count();
    wait(&mut h, "all of them light up", |h| lit(h) == 30);
    for _ in 0..5 {
        h.frames(1);
        assert_eq!(lit(&h), 30);
    }
}

/// A cut face that a measurement has found is meshed off the window thread too, before it lights
/// up: the view never draws one that would be meshed there and then (#6620).
#[test]
fn a_found_cut_face_lights_up_once_it_is_meshed() {
    let mut h = block_cut_through_its_hole();
    let sel = solidcraft_engine::Sel::CutFace { body: "Block".into(), plane: 1, point: cad_values::Vec3::new(5.0, 20.0, 5.0) };
    let face = h.app.session.cut_face(&sel).expect("a cut face");
    let meshed = || face.sheet_ready().is_some_and(|sheet| sheet.cached_mesh().is_some());
    assert!(!meshed() && crate::cut_face::lit(&h.app, &sel) == 0, "found, and not drawn yet");
    h.app.session.selection = vec![sel.clone()];
    wait(&mut h, "it lights up", |h| crate::cut_face::lit(&h.app, &sel) != 0);
    assert!(meshed());
}

/// What Measure has picked of a cut goes with the section's plane as the selection does, also when
/// the plane that takes its place runs through the picked point (#6620).
#[test]
fn measure_lets_go_of_a_cut_face_whose_plane_turned() {
    let mut h = block_cut_through_its_hole();
    h.app.start("inspect.measure");
    h.frames(2);
    h.step(&json!({"click": {"world": [5, 20, 5]}})).unwrap();
    let picks = |h: &Harness| h.app.dialog.as_ref().map(|d| d.inputs[0].items.len());
    assert_eq!(picks(&h), Some(1));
    // Another plane beside it leaves it.
    h.app.run("inspect.section", json!({"plane": "YZ", "at": 10, "add": true})).unwrap();
    h.frames(2);
    assert_eq!(picks(&h), Some(1));
    h.app.run("inspect.section", json!({"plane": "XY", "at": 5, "replace": 1})).unwrap();
    h.frames(2);
    assert_eq!(picks(&h), Some(0));
}

/// Over a cut face the right-click menu offers Select Other, for what lies beneath it, beside the
/// section's own entries, and leaves the selection as it is (#6620).
#[test]
fn the_menu_of_a_cut_face_offers_select_other() {
    let mut h = block_cut_through_its_hole();
    h.step(&json!({"click": {"world": [5, 20, 5]}, "button": "right"})).unwrap();
    let menu = h.call("ui.menu", json!({}))["result"].clone();
    let items: Vec<&str> = menu["items"].as_array().into_iter().flatten().filter_map(|i| i["id"].as_str()).collect();
    assert!(items.contains(&"ui.selectOther") && items.contains(&"ui.editSectionView"), "{items:?}");
    assert!(h.app.session.selection.is_empty());
}

/// A cut face attached in the chat is struck through once the design has none there any more
/// (#6620): that is found in the background, as nobody else asks for it. The block's cut reaches
/// Z = 25, then only Z = 10.
#[test]
fn a_chats_cut_face_is_missing_once_the_body_ends_below_it() {
    let mut h = harness();
    h.app.run("parameters.add", json!({"name": "tall", "expression": "25 mm"})).unwrap();
    h.app.run("solid.box", json!({"length": 60, "width": 40, "height": "tall", "corner": [0, 0, 0], "body_name": "Block"})).unwrap();
    h.app.run("inspect.section", json!({"plane": "XZ", "at": 20})).unwrap();
    let sel = solidcraft_engine::Sel::CutFace { body: "Block".into(), plane: 1, point: cad_values::Vec3::new(5.0, 20.0, 20.0) };
    let context = solidcraft_engine::selection_context::describe(&mut h.app.session, &[sel]);
    h.app.agent_chat.open = true;
    h.app.agent_chat.detection = Some(Default::default());
    h.app.agent_chat.pills.push(crate::agent_chat::Pill { id: 1, label: "Cut face".into(), context });
    // As the open chat asks each frame.
    let missing = |h: &mut Harness| {
        crate::agent_chat::refresh_gone(&mut h.app);
        h.app.agent_chat.gone.pills.clone()
    };
    for _ in 0..60 {
        assert_eq!(missing(&mut h), [false]);
        h.frames(1);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    h.app.run("parameters.change", json!({"name": "tall", "expression": "10 mm"})).unwrap();
    for _ in 0..400 {
        if missing(&mut h) == [true] {
            return;
        }
        h.frames(1);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("still there: {:?}", h.app.agent_chat.gone.pills);
}

/// Clicks on one cut face that came before it was found toggle it as later ones do (#6620): once
/// it is found, two at different places leave nothing picked, and a third leaves the third.
#[test]
fn early_clicks_on_one_cut_face_toggle_it_once_it_is_found() {
    let mut h = block_cut_through_its_hole();
    let at = |x: f64, z: f64| solidcraft_engine::Sel::CutFace { body: "Block".into(), plane: 1, point: cad_values::Vec3::new(x, 20.0, z) };
    // The other side of the hole is a cut face of its own.
    let other = at(55.0, 5.0);
    h.app.session.selection = vec![at(5.0, 5.0), other.clone(), at(8.0, 15.0), at(3.0, 20.0)];
    assert!(h.app.session.cut_face_ready(&other).is_none(), "not found yet");
    for _ in 0..400 {
        h.frames(1);
        if h.app.session.selection.len() == 2 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(h.app.session.selection, [other, at(3.0, 20.0)]);
}

/// The box in view with its front half cut away: the cut at y = 15 faces the front.
fn front_cut() -> Harness {
    let mut h = box_in_view();
    h.app.preferences.navigation.look_at_anim = false;
    h.app.run("inspect.section", json!({"plane": "XZ", "at": 15, "flip": true})).unwrap();
    h.frames(3);
    h
}

/// Whether the view faces the cut at y = 15 from the front, or from behind, at the zoom `distance`.
fn faces_the_cut(h: &Harness, front: bool, distance: f64) -> bool {
    let toward = if front { -cad_values::Vec3::Y } else { cad_values::Vec3::Y };
    let cam = h.app.cam;
    cam.back().dist(toward) < 1e-5 && (cam.target.y - 15.0).abs() < 1e-3 && (cam.distance - distance).abs() < 1e-9
}

/// A click on a section's row picks it and turns nothing; Look At then faces its cut, and from the
/// other side when asked again (#40153). Selecting something else lets go of it.
#[test]
fn look_at_faces_the_section_picked_in_the_browser() {
    let mut h = front_cut();
    let home = h.app.cam;
    click(&mut h, "row:Section 1");
    assert_eq!(h.app.cam, home, "a click on the row turns nothing");
    crate::viewport::look_at_selection(&mut h.app);
    h.frames(2);
    assert!(faces_the_cut(&h, true, home.distance), "{:?}", h.app.cam);
    crate::viewport::look_at_selection(&mut h.app);
    h.frames(2);
    assert!(faces_the_cut(&h, false, home.distance), "asked again: {:?}", h.app.cam);

    // Its own key works as Ctrl+8 does.
    crate::keymap::bind(&mut h.app, "view.normal_to", "N", true).unwrap();
    crate::keymap::press(&mut h.app, "N", false);
    h.frames(2);
    assert!(faces_the_cut(&h, true, home.distance), "its key: {:?}", h.app.cam);

    // A body selected takes the pick's place, and the pick doesn't come back with it gone.
    let body = h.app.session.model.state().bodies[0].name.clone();
    h.app.run("select.set", json!({"items": [{"type": "body", "name": body}]})).unwrap();
    h.frames(2);
    h.app.run("select.clear", json!({})).unwrap();
    h.app.cam = home;
    h.frames(2);
    crate::viewport::look_at_selection(&mut h.app);
    h.frames(2);
    assert_eq!(h.app.cam, home, "nothing is picked any more");
}

/// Look At in the row's menu, for a hidden and a saved section too, and in the cut face's menu.
#[test]
fn a_sections_menus_look_at_its_cut() {
    let mut h = front_cut();
    let home = h.app.cam;
    // A flat face still selected has its own Look At in the same menu.
    h.step(&json!({"click": {"world": [20, 25, 20]}})).unwrap();
    assert!(matches!(h.app.session.selection[..], [solidcraft_engine::Sel::Face { .. }]), "{:?}", h.app.session.selection);
    let labels = menu_at(&mut h, [20.0, 15.0, 10.0]);
    for label in ["Look At Section", "Look At"] {
        assert_eq!(labels.iter().filter(|l| *l == label).count(), 1, "{label}: {labels:?}");
    }
    pick(&mut h, "Look At Section");
    assert!(faces_the_cut(&h, true, home.distance), "from the cut face: {:?}", h.app.cam);
    h.app.session.selection.clear();

    h.app.cam = home;
    click(&mut h, "eye:Section 1");
    menu(&mut h, 1, "Look At");
    assert!(faces_the_cut(&h, true, home.distance), "a hidden section: {:?}", h.app.cam);
    assert!(h.app.session.section.is_empty(), "facing it doesn't show it");

    h.app.cam = home;
    h.app.run("inspect.section.save", json!({"name": "Middle"})).unwrap();
    h.app.run("inspect.section", json!({"clear": true})).unwrap();
    let items = context_menu::items(&h.app, &Target::SavedSection { name: "Middle".into() });
    let look = items.iter().find(|i| i.label == "Look At").expect("a saved section's menu has Look At").clone();
    context_menu::run_item(&mut h.app, &look, pos2(0.0, 0.0));
    h.frames(3);
    assert!(h.app.session.section.is_empty());
    // Its only plane was hidden when it was saved.
    assert!(faces_the_cut(&h, true, home.distance), "a saved section: {:?}", h.app.cam);
}

/// A cut face that is selected (#6620) is what Look At faces, not the section picked before it, and
/// Look At Section in its menu faces the same plane; both from the other side when asked again.
#[test]
fn look_at_faces_a_selected_cut_face_as_look_at_section_does() {
    let mut h = front_cut();
    let home = h.app.cam;
    click(&mut h, "row:Section 1");
    h.step(&json!({"click": {"world": [10, 15, 10]}})).unwrap();
    let selected = h.app.session.selection.clone();
    assert!(matches!(selected[..], [solidcraft_engine::Sel::CutFace { .. }]), "{selected:?}");
    wait(&mut h, "it is found", |h| crate::cut_face::lit(&h.app, &selected[0]) != 0);
    assert!(crate::section_look_at::picked(&h.app).is_none(), "the section's row is let go");
    for front in [true, false] {
        crate::viewport::look_at_selection(&mut h.app);
        h.frames(2);
        assert!(faces_the_cut(&h, front, home.distance), "Look At, front {front}: {:?}", h.app.cam);
    }
    h.app.cam = home;
    h.frames(2);
    let labels = menu_at(&mut h, [30.0, 15.0, 10.0]);
    assert_eq!(labels.iter().filter(|l| *l == "Look At Section").count(), 1, "{labels:?}");
    pick(&mut h, "Look At Section");
    assert!(faces_the_cut(&h, true, home.distance), "Look At Section: {:?}", h.app.cam);
    assert_eq!(h.app.session.selection, selected, "the cut face stays selected");
}

/// A section beside the model cuts nothing: with a panel over half of the view, Look At keeps the
/// same point of its plane however often it is asked, where a cut goes to the free half (#40157).
#[test]
fn look_at_a_section_that_cuts_nothing_stays_in_place() {
    let mut h = front_cut();
    let view = h.app.viewport.rect.unwrap();
    let panel = egui::Rect::from_min_max(pos2(view.center().x, view.top()), view.max);
    let look = |h: &mut Harness| {
        h.app.viewport.host_windows = Some(vec![panel]);
        let plane = json!(h.app.session.section[0].id);
        crate::section_look_at::look_at(&mut h.app, &plane);
        h.app.cam.target
    };
    let start = h.app.cam;
    let cut = look(&mut h);
    assert!((cut.x - 20.0).abs() > 1.0, "the cut's middle, x = 20, is off the view's middle: {cut:?}");

    h.app.cam = start;
    h.app.run("inspect.section", json!({"plane": "XZ", "at": 100})).unwrap();
    for turn in 0..4 {
        let at = look(&mut h);
        assert!((at - cad_values::Vec3::new(start.target.x, 100.0, start.target.z)).len() < 1e-6, "turn {turn}: {at:?}");
    }
}

/// The arrow keys pick a section as a click on its row does, a saved one too, and stop on the
/// folder with the pick kept (#40157).
#[test]
fn the_arrow_keys_pick_sections() {
    use crate::section_look_at::{Section, picked};
    let mut h = front_cut();
    h.app.run("inspect.section.save", json!({"name": "Middle"})).unwrap();
    h.app.run("inspect.section", json!({"plane": "XY", "at": 10, "add": true})).unwrap();
    h.frames(3);
    let (saved, plane) = (Section::Saved("Middle".into()), Section::Plane(h.app.session.section.last().unwrap().id));
    click(&mut h, "row:Middle");
    assert_eq!(picked(&h.app), Some(&saved));
    for (key, now) in [("ArrowDown", &plane), ("ArrowUp", &saved), ("ArrowUp", &saved)] {
        h.step(&json!({"key": key})).unwrap();
        h.frames(2);
        assert_eq!(picked(&h.app), Some(now), "{key}");
    }
}

/// The keys the row's menu stands for act on the section picked: V its eye, Delete the section.
#[test]
fn show_hide_and_delete_act_on_the_picked_section() {
    let mut h = front_cut();
    click(&mut h, "row:Section 1");
    crate::context_menu::toggle_visibility(&mut h.app);
    h.frames(2);
    assert_eq!((h.app.session.section.len(), h.app.session.section_hidden.len()), (0, 1), "V hides it");
    crate::context_menu::toggle_visibility(&mut h.app);
    h.frames(2);
    assert_eq!((h.app.session.section.len(), h.app.session.section_hidden.len()), (1, 0), "and shows it");
    assert!(!crate::delete::nothing_to_delete(&h.app));
    crate::delete::delete_selection(&mut h.app);
    h.frames(2);
    assert!(h.app.session.section.is_empty() && h.app.session.section_hidden.is_empty(), "Delete takes it out");
    assert_eq!(h.app.session.model.state().bodies.len(), 1, "and nothing of the model");
}

/// A section and a weld, a note, a saved view or every body are never picked together: Delete
/// takes what was picked last, and a pick let go doesn't come back (#40157).
#[test]
fn a_picked_section_and_any_other_pick_let_go_of_each_other() {
    let mut h = front_cut();
    let weld = crate::dialogs_weld::tests::tee_weld(&mut h.app, 0);
    let note = h.app.run("note.add", json!({"anchor": [0, 0, 20], "text": "Deburr"})).unwrap()["note"].clone();
    let note = solidcraft_engine::doc::ids::ObjectId::from_json(&note).unwrap();
    h.app.run("view.save", json!({"name": "Photo", "camera": h.app.cam})).unwrap();
    let body = h.app.session.model.state().bodies[0].name.clone();
    h.app.run("named_selection.save", json!({"items": [{"type": "body", "name": body}], "name": "Kept"})).unwrap();
    h.frames(3);
    let picked = |h: &Harness| crate::section_look_at::picked(&h.app).is_some();

    crate::browser::pick_weld(&mut h.app, weld, false);
    click(&mut h, "row:Section 1");
    assert!(picked(&h) && crate::browser::selected_weld(&h.app).is_none(), "the weld is let go");
    crate::model_notes::select(&mut h.app, Some(note));
    assert!(!picked(&h));
    h.frames(2);
    click(&mut h, "row:Section 1");
    assert!(picked(&h) && h.app.viewport.notes.selected.is_none(), "the note is let go");

    let later: [(&str, &dyn Fn(&mut crate::SolveApp)); 5] = [
        ("a weld", &|app| crate::browser::pick_weld(app, weld, false)),
        ("a note", &|app| crate::model_notes::select(app, Some(note))),
        ("a saved view", &|app| app.tree.picked_named = Some(crate::context_menu::RenameWhat::View("Photo".into()))),
        ("a named selection", &|app| app.tree.picked_named = Some(crate::context_menu::RenameWhat::Selection("Kept".into()))),
        ("every body", &|app| app.session.selection_all_bodies = true),
    ];
    for (what, select) in later {
        click(&mut h, "row:Section 1");
        assert!(picked(&h), "before {what}");
        select(&mut h.app);
        assert!(!picked(&h) && !crate::section_look_at::deletable(&h.app), "{what} is picked now");
        h.frames(2);
        assert!(h.app.tree.picked_section.is_none(), "{what}: the section doesn't come back");
        crate::browser::let_go_of_welds(&mut h.app);
        crate::model_notes::select(&mut h.app, None);
        h.app.session.clear_selection();
    }

    crate::browser::pick_weld(&mut h.app, weld, false);
    click(&mut h, "row:Section 1");
    crate::delete::delete_selection(&mut h.app);
    assert!(h.app.session.section.is_empty() && h.app.session.doc.welds.len() == 1, "Delete takes the section, not the weld");

    // The end of a line in an open 3D sketch, clicked in the view, is kept in a place of its own.
    h.app.run("inspect.section", json!({"plane": "XZ", "at": 15, "flip": true})).unwrap();
    let section = crate::section_look_at::Section::Plane(h.app.session.section[0].id);
    let sketch = h.app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.options", json!({"sketch_3d": true})).unwrap();
    h.app.run("sketch.line3d", json!({"points": [[0, 0, 0], [20, 10, 15]]})).unwrap();
    h.frames(3);
    let click_end = |h: &mut Harness| {
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let end = proj.to_screen(cad_values::Vec3::new(20., 10., 15.)).unwrap();
        assert!(crate::sketch3d::click(&mut h.app, &proj, end), "the click is on the line's end");
    };
    click_end(&mut h);
    crate::section_look_at::pick(&mut h.app, section);
    assert!(picked(&h) && crate::sketch3d::selected(&h.app).is_none(), "the line's end is let go");
    click_end(&mut h);
    assert!(!picked(&h) && !crate::section_look_at::deletable(&h.app), "the line's end is picked now");
    crate::delete::delete_selection(&mut h.app);
    let lines = h.app.session.model.state().sketch(sketch).unwrap().sketch.wires.len();
    assert!(h.app.session.section.len() == 1 && lines == 0, "Delete takes the line, not the section");
}

fn bore_block() -> Harness {
    let mut h = harness();
    h.app.run("solid.box", json!({"length":60,"width":36,"height":30,"body_name":"Block"})).unwrap();
    for (y, z) in [(10, 10), (26, 20)] {
        h.app.run("solid.cylinder", json!({"base":[-1,y,z],"axis":"X","radius":4,"height":62,"operation":"cut"})).unwrap();
    }
    h
}

fn section_point(x: f64, y: f64, z: f64) -> solidcraft_engine::Sel {
    solidcraft_engine::Sel::Vertex { body: "Block".into(), point: cad_values::Vec3::new(x, y, z) }
}

#[test]
fn section_first_click_takes_each_origin_plane() {
    for name in ["XY", "XZ", "YZ"] {
        let mut h = harness();
        // Keep the box away from the three squares. A coincident face is a valid support too.
        h.app.run("solid.box", json!({"corner":[25,25,25],"length":20,"width":20,"height":10})).unwrap();
        h.app.start("inspect.section");
        h.frames(3);
        h.step(&json!({"click":{"plane":name}})).unwrap();
        let picks = section_dialog(&h).2;
        assert!(matches!(&picks[..], [solidcraft_engine::Sel::Plane { name: picked, feature: None }] if picked == name), "{name}: {picks:?}");
        h.step(&json!({"key":"Enter"})).unwrap();
        assert!(h.app.dialog.is_none(), "{name}");
        only_cut(&h);
    }
}

#[test]
fn section_first_click_prefers_a_flat_face_to_an_origin_axis() {
    use crate::viewport::{Hit, candidate, candidates};
    use solidcraft_engine::Sel;
    let mut h = bore_block();
    let face = crate::dialogs::face_sel(&h.app.session, cad_values::Vec3::new(60., 18., 15.)).unwrap();
    let Sel::Face { body, index, point } = face else { panic!() };
    h.app.start("inspect.section");
    let hits = [Hit::Axis { name: "Y".into(), feature: None }, Hit::Face { body, index, point }];
    assert!(matches!(candidate(&h.app, &hits), Some((_, Sel::Face { .. }))));
    assert!(candidates(&h.app, &hits).iter().any(|(_, sel)| matches!(sel, Sel::Axis { .. })));
    assert!(matches!(candidate(&h.app, &hits[..1]), Some((_, Sel::Axis { .. }))));
}

#[test]
fn section_keeps_a_single_planar_face_in_the_plane_field() {
    use crate::dialogs;
    use cad_values::Vec3;
    use solidcraft_engine::Sel;
    let mut h = bore_block();
    let face = dialogs::face_sel(&h.app.session, Vec3::new(60., 18., 15.)).unwrap();
    let Sel::Face { ref body, index, .. } = face else { panic!() };
    h.app.session.selection = vec![face.clone()];
    h.app.start("inspect.section");
    let d = h.app.dialog.as_ref().unwrap();
    let input = &d.inputs[0];
    assert!(!input.multi && d.listed.is_none());
    assert_eq!(input.items, std::slice::from_ref(&face));
    assert_eq!(dialogs::selection_label(&h.app.session, h.app.preferences.origin_plane_names, d, input, &face), format!("{body} · face {index}"));
    let again = dialogs::face_sel(&h.app.session, Vec3::new(60., 18., 22.)).unwrap();
    assert!(crate::selection::same_item(&face, &again));
    let d = h.app.dialog.as_mut().unwrap();
    d.pick(&h.app.session, again.clone());
    assert_eq!(d.inputs[0].items, [again]);
    assert!(!d.inputs[0].multi && d.listed.is_none());
    assert_eq!(crate::viewport::section_planes(&h.app).len(), 1);
    ok(&mut h);
    dialogs::edit_section_plane(&mut h.app, None);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(!d.inputs[0].multi && d.listed.is_none());
}

#[test]
fn section_picking_the_only_plane_again_keeps_the_cut() {
    use solidcraft_engine::Sel;
    let mut h = bore_block();
    let xy = Sel::Plane { name: "XY".into(), feature: None };
    h.app.session.selection = vec![xy.clone()];
    h.app.start("inspect.section");
    let mut d = h.app.dialog.take().unwrap();
    let before = crate::dialogs::section_cut(&h.app.session, &d).unwrap();
    d.pick(&h.app.session, xy.clone());
    assert_eq!(d.inputs[0].items, [xy]);
    assert!(!d.inputs[0].multi && d.listed.is_none());
    assert_eq!(crate::dialogs::section_cut(&h.app.session, &d).unwrap(), before);
}

#[test]
fn section_through_bores_previews_without_features_and_replaces_one_reference() {
    use crate::dialogs::{self, section};
    use cad_values::Vec3;
    use solidcraft_engine::Sel;
    let mut h = bore_block();
    let a = dialogs::face_sel(&h.app.session, Vec3::new(30., 10., 14.)).unwrap();
    let b = dialogs::edge_sel(&h.app.session, Vec3::new(60., 26., 24.)).unwrap();
    let features = h.app.session.doc.features.len();
    h.app.session.selection = vec![a.clone()];
    h.app.start("inspect.section");
    let mut d = h.app.dialog.take().unwrap();
    let s = &h.app.session;
    assert_eq!(d.inputs[0].items, std::slice::from_ref(&a));
    assert!(d.listed.is_none());
    assert!(dialogs::apply_commands(&h.app, &d).is_err());
    let Sel::Edge { body, index, point } = b.clone() else { panic!() };
    let hit = crate::viewport::Hit::Edge { body, index, mid: point, point: Vec3::new(60., 26., 24.) };
    let rim = d.candidate(s, &hit).unwrap();
    let expected = Vec3::new(0., -10., 16.).normalized().unwrap();
    let (ghost, _) = section::ghost(s, &d, &rim).unwrap();
    assert!(ghost.normal().dist(expected) < 1e-8, "{ghost:?}");
    assert!(crate::viewport::section_preview(&h.app, &d).is_empty());
    assert_eq!(d.inputs[0].items.len(), 1);
    d.pick(s, rim);
    let cut = dialogs::section_cut(s, &d).unwrap().0;
    assert_eq!(cut, ghost);
    for p in [Vec3::new(60., 10., 10.), Vec3::new(0., 26., 20.)] {
        assert!(cut.height(p).abs() < 1e-8);
    }
    let choices = section::alternatives(s, &hit);
    assert_eq!(choices.len(), 2);
    assert!(matches!(choices[0].1,Sel::Vertex{point,..} if point.dist(Vec3::new(60.,26.,20.))<1e-8));
    assert!(matches!(choices[1].1,Sel::Vertex{point,..} if point.dist(Vec3::new(60.,26.,24.))<1e-8));
    assert_eq!(d.listed, Some(0));
    let shown = crate::viewport::section_preview(&h.app, &d);
    assert_eq!(shown.len(), 1);
    d.remove_listed(s, 0, 1, &b);
    d.pick(s, section_point(60., 10., 10.));
    assert!(d.error.as_deref().is_some_and(|e| e.contains("on the axis")), "{:?}", d.error);
    assert_eq!(d.inputs[0].items, std::slice::from_ref(&a));
    assert!(dialogs::apply_commands(&h.app, &d).is_err());
    let preview = crate::viewport::section_preview(&h.app, &d);
    assert_eq!(preview.len(), 1);
    assert_eq!((preview[0].origin, preview[0].normal), (shown[0].origin, shown[0].normal));
    d.pick(s, choices[0].1.clone());
    assert_eq!(d.inputs[0].items[0], a);
    assert_eq!(dialogs::section_cut(s, &d).unwrap().0, cut);
    assert!(s.section.is_empty());
    h.app.dialog = Some(d);
    ok(&mut h);
    let saved = only_cut(&h);
    assert!(saved.1.dist(expected) < 1e-8);
    assert_eq!(h.app.session.doc.features.len(), features);
    dialogs::edit_section_plane(&mut h.app, None);
    let d = h.app.dialog.as_mut().unwrap();
    assert_eq!(d.inputs[0].items.len(), 2);
    d.inputs[0].items = vec![a, b];
    assert!(dialogs::section_cut(&h.app.session, d).unwrap().0.normal().dist(expected) < 1e-8);
    if let dialogs::Kind::Section { rx, ry, .. } = &mut d.kind {
        *rx = "25 deg".into();
        *ry = "-15 deg".into();
    }
    let before = dialogs::section_cut(&h.app.session, d).unwrap().0;
    assert!(before.normal().dist(expected) > 0.1);
    d.inputs[0].items.reverse();
    let after = dialogs::section_cut(&h.app.session, d).unwrap().0;
    assert_eq!((after.x, after.y, after.origin), (before.x, before.y, before.origin));
    assert!(after.normal().dist(before.normal()) < 1e-8);
    if let dialogs::Kind::Section { flip, .. } = &mut d.kind {
        *flip = true;
    }
    assert!(crate::viewport::section_preview(&h.app, h.app.dialog.as_ref().unwrap())[0].normal.dist(-before.normal()) < 1e-8);
    dialogs::cancel(&mut h.app);
    assert_eq!(only_cut(&h), saved);
}

#[test]
fn section_rejects_bad_lines_and_points_without_losing_good_picks() {
    use crate::dialogs::{self, section_cut};
    use cad_values::Vec3;
    use solidcraft_engine::Sel;
    let mut h = bore_block();
    h.app.start("inspect.section");
    let s = &h.app.session;
    let mut d = h.app.dialog.take().unwrap();
    let axis = |name: &str| Sel::Axis { name: name.into(), feature: None };
    d.pick(s, axis("X"));
    for (p, msg) in [(Vec3::new(30., 0., 0.), "on one line"), (Vec3::new(60., 18., 30.), "not in one plane")] {
        d.pick(s, dialogs::edge_sel(s, p).unwrap());
        assert!(d.error.as_deref().is_some_and(|e| e.contains(msg)), "{:?}", d.error);
        assert_eq!(d.inputs[0].items, [axis("X")]);
    }
    d.pick(s, axis("Y"));
    assert!(section_cut(s, &d).unwrap().0.normal().dist(Vec3::Z) < 1e-9);
    d.pick(s, axis("Y"));
    if let dialogs::Kind::Section { placement, .. } = &mut d.kind {
        placement.normal = true;
    }
    d.pick(s, section_point(14., 0., 0.));
    let cut = section_cut(s, &d).unwrap().0;
    assert!(cut.normal().dist(Vec3::X) < 1e-9 && (cut.origin.x - 14.).abs() < 1e-9);
    d.pick(s, axis("X"));
    d.pick(s, section_point(14., 0., 0.));
    d.pick(s, section_point(0., 10., 10.));
    d.pick(s, section_point(60., 10., 10.));
    d.pick(s, section_point(30., 10., 10.));
    assert!(d.error.as_deref().is_some_and(|e| e.contains("on one line")));
    assert_eq!(d.inputs[0].items.len(), 2);
    d.pick(s, section_point(0., 26., 20.));
    assert!(section_cut(s, &d).unwrap().0.normal().dist(Vec3::new(0., -10., 16.).normalized().unwrap()) < 1e-9);
    d.pick(s, axis("X"));
    assert_eq!(d.inputs[0].items.len(), 3);
}

#[test]
fn section_snapping_the_pivot_preserves_depth_until_a_tilt() {
    use crate::dialogs::{self, Kind};
    use cad_values::Vec3;
    use solidcraft_engine::Sel;
    let mut h = bore_block();
    h.app.session.selection = vec![Sel::Plane { name: "XY".into(), feature: None }];
    h.app.start("inspect.section");
    let s = &h.app.session;
    let mut d = h.app.dialog.take().unwrap();
    if let Kind::Section { placement, .. } = &mut d.kind {
        placement.target = 2;
    }
    d.pick(s, section_point(3., 4., 10.));
    if let Kind::Section { placement, .. } = &mut d.kind {
        placement.target = 1;
    }
    d.pick(s, section_point(7., 18., 25.));
    let centre = dialogs::section_shown(&h.app, &d).unwrap().0;
    assert!(centre.dist(Vec3::new(7., 18., 10.)) < 1e-9);
    h.app.dialog = Some(d);
    h.frames(4);
    h.step(&json!({"click":{"handle":"dialog:X Angle"}})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"30 deg"})).unwrap();
    h.frames(3);
    let (p, n) = dialogs::section_shown(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert!(p.dist(centre) < 1e-8 && (n.y + 0.5).abs() < 1e-9, "{p:?} {n:?}");
}

#[test]
fn section_uses_bore_axes_in_the_rotated_occurrence() {
    use crate::dialogs;
    use cad_values::Vec3;
    let mut h = harness();
    h.app.run("component.create", json!({"name":"Part"})).unwrap();
    h.app.run("solid.box", json!({"length":60,"width":36,"height":30,"body_name":"Block"})).unwrap();
    for (y, z) in [(10, 10), (26, 20)] {
        h.app.run("solid.cylinder", json!({"base":[-1,y,z],"axis":"X","radius":4,"height":62,"operation":"cut"})).unwrap();
    }
    h.app.run("component.activate", json!({"component":"root"})).unwrap();
    h.app.run("occurrence.ground", json!({"occurrence":"Part:1","grounded":false})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence":"Part:1","origin":[0,0,0],"axis":[0,0,1],"angle":"90 deg"})).unwrap();
    h.app.session.selection =
        [Vec3::new(-10., 30., 14.), Vec3::new(-26., 30., 24.)].map(|p| dialogs::face_sel_shown(&h.app.session, p).unwrap()).into();
    h.app.start("inspect.section");
    let d = h.app.dialog.as_ref().unwrap();
    let cut = dialogs::section_cut(&h.app.session, d).unwrap().0;
    assert!(cut.normal().dist(Vec3::new(10., 0., 16.).normalized().unwrap()) < 1e-8, "{cut:?}");
    assert!(cut.height(Vec3::new(-26., 60., 20.)).abs() < 1e-8);
}

/// Exercise the viewport's actual snap priority. The edge first supplies its axis,
/// then wakes a separate centre for the second pick.
#[test]
fn section_hover_wakes_the_other_bores_centre_before_click() {
    use crate::dialogs::{self, section};
    use cad_values::Vec3;
    use solidcraft_engine::{Sel, snap::SnapKind};
    let mut h = bore_block();
    h.app.preferences.snap_points = true;
    h.call("ui.camera", json!({"yaw":-1.05,"pitch":0.36,"distance":125,"target":[30,18,15]}));
    h.app.start("inspect.section");
    h.frames(5);
    h.step(&json!({"click":{"world":[60,10,14]}})).unwrap();
    h.frames(2);
    h.step(&json!({"move":{"world":[60,26,24]}})).unwrap();
    h.frames(3);
    let at = Vec3::new(60., 26., 20.);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(matches!(d.inputs[0].items.as_slice(), [Sel::Edge { .. }]), "{:?}", d.inputs);
    assert!(h.app.viewport.woken.points.iter().any(|pt| pt.kind == SnapKind::Centre && pt.at.dist(at) < 1e-8), "{:?}", h.app.viewport.woken);
    h.step(&json!({"move":{"world":[60,26,20]}})).unwrap();
    h.frames(2);
    let d = h.app.dialog.as_ref().unwrap();
    let hover = section::hover(&h.app, d).unwrap();
    assert!(matches!(hover,Sel::Vertex{point,..} if point.dist(at)<1e-8), "{hover:?}");
    let (preview, _) = section::ghost(&h.app.session, d, &hover).unwrap();
    assert_eq!(d.inputs[0].items.len(), 1);
    assert!(h.app.session.section.is_empty());
    h.step(&json!({"click":{"world":[60,26,20]}})).unwrap();
    h.frames(2);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[0].items[1], hover);
    assert_eq!(dialogs::section_cut(&h.app.session, d).unwrap().0, preview);
}

#[test]
fn removing_the_support_previews_the_last_cut_when_the_remaining_point_is_on_the_axis() {
    use solidcraft_engine::Sel;
    let mut h = bore_block();
    let xy = Sel::Plane { name: "XY".into(), feature: None };
    h.app.session.selection = vec![xy.clone(), section_point(0., 0., 0.), Sel::Axis { name: "X".into(), feature: None }];
    h.app.start("inspect.section");
    let mut d = h.app.dialog.take().unwrap();
    let before = crate::viewport::section_preview(&h.app, &d);
    assert_eq!(before.len(), 1);
    d.remove_listed(&h.app.session, 0, 0, &xy);
    let error = crate::dialogs::apply_commands(&h.app, &d).unwrap_err();
    assert!(error.contains("on the axis"), "{error}");
    let preview = crate::viewport::section_preview(&h.app, &d);
    assert_eq!(preview.len(), 1);
    assert_eq!((preview[0].origin, preview[0].normal), (before[0].origin, before[0].normal));
}

#[test]
fn section_support_projects_the_pivot_and_takes_x_from_a_line_or_a_second_point() {
    use crate::dialogs::section_cut;
    use cad_values::Vec3;
    use solidcraft_engine::Sel;
    let mut h = bore_block();
    let xy = Sel::Plane { name: "XY".into(), feature: None };
    let p = section_point(5., 7., 20.);
    h.app.session.selection = vec![p.clone(), xy.clone(), Sel::Axis { name: "Y".into(), feature: None }];
    h.app.start("inspect.section");
    let d = h.app.dialog.as_mut().unwrap();
    let first = section_cut(&h.app.session, d).unwrap().0;
    assert_eq!(first.origin, Vec3::new(5., 7., 0.));
    assert!(first.x.dist(Vec3::Y) < 1e-9);
    for along_normal in [Sel::Axis { name: "Z".into(), feature: None }, section_point(5., 7., 10.)] {
        d.take_box(&h.app.session, vec![xy.clone(), p.clone(), along_normal], false);
        assert_eq!(d.error.as_deref(), Some(tr!("section.refs_direction")));
        assert_eq!(section_cut(&h.app.session, d).unwrap().0, first);
    }
    d.take_box(&h.app.session, vec![xy, p, section_point(5., 22., 10.)], false);
    assert_eq!(section_cut(&h.app.session, d).unwrap().0, first);
    d.take_box(&h.app.session, vec![section_point(6., 10., 14.)], true);
    assert_eq!(section_cut(&h.app.session, d).unwrap().0, first);
    assert_eq!(d.inputs[0].items.len(), 3);
}

#[test]
fn section_pivot_fields_move_the_handle_in_cut_coordinates_without_clipping_again() {
    use crate::dialogs;
    use cad_values::Vec3;
    use solidcraft_engine::Sel;
    let mut h = bore_block();
    h.app.run("parameters.add", json!({"name":"station","expression":"18 mm"})).unwrap();
    h.call("ui.resize", json!({"width":1440,"height":1080}));
    h.app.session.selection = vec![Sel::Plane { name: "XY".into(), feature: None }];
    h.app.start("inspect.section");
    set_offset(&mut h, "-10 mm");
    h.frames(5);
    let initial = crate::viewport::section_planes(&h.app)[0];
    h.step(&json!({"click":{"handle":"dialog:section:section.refs_pivot"}})).unwrap();
    h.frames(4);
    for (field, text) in [("X", "5 mm + 2 mm"), ("Y", "station")] {
        h.step(&json!({"click":{"handle":format!("dialog:{field}")}})).unwrap();
        h.step(&json!({"key":"A","cmd":true})).unwrap();
        h.step(&json!({"text":text})).unwrap();
        h.frames(3);
    }
    let cut = crate::viewport::section_planes(&h.app)[0];
    assert_eq!((cut.origin, cut.normal), (initial.origin, initial.normal));
    let p = dialogs::section_shown(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().0;
    assert!(p.dist(Vec3::new(7., 18., 10.)) < 1e-8, "{p:?}");
    h.app.run("parameters.change", json!({"name":"station","expression":"22 mm"})).unwrap();
    h.frames(2);
    let moved = Vec3::new(7., 22., 10.);
    assert!(dialogs::section_shown(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().0.dist(moved) < 1e-8);
    h.step(&json!({"click":{"handle":"dialog:X Angle"}})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"30 deg"})).unwrap();
    h.frames(3);
    ok(&mut h);
    let (origin, normal) = only_cut(&h);
    assert!((normal.y + 0.5).abs() < 1e-9);
    assert!((moved - origin).dot(normal).abs() < 1e-8);
}

#[test]
fn section_follow_keeps_draft_angles_and_refuses_a_moved_support() {
    use crate::dialogs;
    use solidcraft_engine::Sel;
    let mut h = harness();
    h.app.run("solid.box", json!({"length":60,"width":36,"height":30})).unwrap();
    h.app.run("parameters.add", json!({"name":"station","expression":"10 mm"})).unwrap();
    h.app.run("construct.plane.offset", json!({"base":"XY","name":"Datum","offset":"station"})).unwrap();
    let datum = h.app.session.doc.find_feature("Datum").unwrap().id;
    h.app.session.selection = vec![Sel::Plane { name: "Datum".into(), feature: Some(datum) }];
    h.app.start("inspect.section");
    h.frames(3);
    click(&mut h, "section:follow");
    if let dialogs::Kind::Section { rx, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
        *rx = "30 deg".into();
    }
    ok(&mut h);
    dialogs::edit_section(&mut h.app);
    h.frames(3);
    assert_eq!(section_angles(&h).0, "30 deg");
    let d = h.app.dialog.take().unwrap();
    assert!(dialogs::apply_commands(&h.app, &d).is_ok());
    h.app.run("parameters.change", json!({"name":"station","expression":"20 mm"})).unwrap();
    assert!(dialogs::apply_commands(&h.app, &d).is_err());
}

/// A shelled part's faces have no construction plane. Follow reference takes the face already
/// picked instead of asking for another, and Save keeps the section.
#[test]
fn section_follow_takes_the_picked_face_of_a_shelled_part_and_saves() {
    use cad_values::Vec3;
    let mut h = harness();
    h.app.run("solid.box", json!({"length":60,"width":36,"height":30})).unwrap();
    h.app.run("solid.shell", json!({"faces":[[30,18,30]],"thickness":2})).unwrap();
    let wall = crate::dialogs::face_sel(&h.app.session, Vec3::new(60., 18., 15.)).unwrap();
    h.app.session.selection = vec![wall];
    h.app.start("inspect.section");
    h.frames(3);
    click(&mut h, "section:follow");
    h.frames(3);
    ok(&mut h);
    let [saved] = &h.app.session.doc.saved_sections[..] else { panic!("{:?}", h.app.session.doc.saved_sections) };
    assert!(saved.planes[0].attachment.as_ref().is_some_and(|a| !a.stale));
    let (origin, normal) = only_cut(&h);
    assert!((origin.x - 60.).abs() < 1e-9 && normal.dist(Vec3::X) < 1e-9, "{origin:?} {normal:?}");
}

#[test]
fn section_toggle_keeps_an_incomplete_cut_visible_but_cannot_save_it() {
    let mut h = bore_block();
    h.app.start("inspect.section");
    let mut d = h.app.dialog.take().unwrap();
    let point = section_point(0., 26., 20.);
    for pick in [section_point(0., 10., 10.), section_point(60., 10., 10.), point.clone()] {
        d.pick(&h.app.session, pick);
    }
    let before = crate::viewport::section_preview(&h.app, &d);
    assert_eq!(before.len(), 1);
    d.pick(&h.app.session, point);
    assert!(crate::dialogs::apply_commands(&h.app, &d).is_err());
    assert_eq!(crate::viewport::section_preview(&h.app, &d), before);
}

#[test]
fn section_removing_the_leading_bore_changes_the_follow_reference() {
    use crate::dialogs;
    use cad_values::Vec3;
    let mut h = bore_block();
    let first = dialogs::face_sel(&h.app.session, Vec3::new(30., 10., 14.)).unwrap();
    let second = dialogs::edge_sel(&h.app.session, Vec3::new(60., 26., 24.)).unwrap();
    h.app.session.selection = vec![first.clone(), second];
    h.app.start("inspect.section");
    h.frames(3);
    click(&mut h, "section:follow");
    let mut d = h.app.dialog.take().unwrap();
    d.remove_listed(&h.app.session, 0, 0, &first);
    d.pick(&h.app.session, section_point(60., 10., 10.));
    let commands = dialogs::apply_commands(&h.app, &d).unwrap();
    assert!(commands[0].1["follow"]["edge"].is_number());
}

#[test]
fn section_reattach_previews_local_settings_cancels_and_can_keep_world_position() {
    use crate::dialogs::{self, section};
    use solidcraft_engine::Sel;
    let mut h = harness();
    h.app.run("solid.box", json!({"length":60,"width":36,"height":30})).unwrap();
    for (name, z) in [("Lower", 10), ("Upper", 20)] {
        h.app.run("construct.plane.offset", json!({"base":"XY","name":name,"offset":z})).unwrap();
    }
    let lower = h.app.session.doc.find_feature("Lower").unwrap().id;
    let upper = h.app.session.doc.find_feature("Upper").unwrap().id;
    let pick = Sel::Plane { name: "Upper".into(), feature: Some(upper) };
    h.app.run("inspect.section", json!({"plane":"Lower","follow":true,"save":"Inside","pivot":[3,4,10],"offset":"2 mm","flip":true})).unwrap();
    let before = h.app.session.doc.saved_sections.clone();
    for (keep, cancel, expected) in [(false, true, 18.), (true, false, 8.), (false, false, 18.)] {
        dialogs::edit_saved_section(&mut h.app, "Inside");
        h.frames(3);
        click(&mut h, "dialog:action:section_reattach");
        if keep {
            click(&mut h, "dialog:checkbox:section.keep_world");
        }
        let d = h.app.dialog.as_mut().unwrap();
        let ghost = section::ghost(&h.app.session, d, &pick).unwrap().0;
        assert_eq!(ghost.origin.z, expected);
        d.pick(&h.app.session, pick.clone());
        let preview = crate::viewport::section_preview(&h.app, h.app.dialog.as_ref().unwrap());
        assert_eq!(preview[0].origin.z, expected);
        assert_eq!(preview[0].normal, ghost.normal());
        assert_eq!(h.app.session.doc.saved_sections, before);
        if cancel {
            dialogs::cancel(&mut h.app);
            assert_eq!(h.app.session.doc.saved_sections, before);
            continue;
        }
        ok(&mut h);
        let saved = &h.app.session.doc.saved_sections[0];
        let a = saved.planes[0].attachment.as_ref().unwrap();
        assert_eq!(saved.id, before[0].id);
        assert_eq!(a.support.feature, upper);
        assert_eq!(a.placed(&a.last_support).unwrap().1.unwrap().z, expected + 2.);
        assert_eq!(only_cut(&h).0.z, expected);
        assert!(a.flip);
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.saved_sections, before);
    }
    h.app.run("timeline.suppress", json!({"feature":lower,"suppressed":true})).unwrap();
    dialogs::edit_saved_section(&mut h.app, "Inside");
    h.frames(3);
    assert!(dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_err());
    click(&mut h, "dialog:action:section_detach");
    let commands = dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert!(commands[0].1.get("pivot").is_none());
    assert!(commands[0].1.get("follow").is_none());
    ok(&mut h);
    assert_eq!(only_cut(&h).0.z, 8.);
    assert!(h.app.session.doc.saved_sections[0].planes[0].attachment.is_none());
}

/// An exploded view shows the part, and the cut that follows it, elsewhere. Edit works on the cut
/// as shown, on show already or not, and the design keeps it where it places the part.
#[test]
fn section_edited_in_an_exploded_view_is_kept_where_the_design_places_it() {
    let mut h = harness();
    let part = h.app.run("component.create", json!({"name":"Housing","grounded":false})).unwrap();
    h.app.run("solid.box", json!({"length":60,"width":36,"height":30})).unwrap();
    h.app.run("construct.plane.offset", json!({"base":"XY","name":"Bore","offset":10})).unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    // An exploded view pulls components apart, so the design needs two.
    h.app.run("component.create", json!({"name":"Lid"})).unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    h.app.run("inspect.section", json!({"plane":"Bore","follow":true,"save":"Inside"})).unwrap();
    h.app.run("explode.create", json!({"name":"Apart","moves":[{"occurrence":part["occurrence"],"translate":[0,0,50]}]})).unwrap();
    h.app.run("explode.show", json!({"view":"Apart"})).unwrap();
    for (on_show, distance) in [(true, 2.), (false, 3.)] {
        if !on_show {
            h.app.run("inspect.section", json!({"clear":true})).unwrap();
        }
        crate::dialogs::edit_saved_section(&mut h.app, "Inside");
        h.frames(3);
        set_offset(&mut h, &format!("{distance} mm"));
        ok(&mut h);
        assert!((only_cut(&h).0.z - (60. - distance)).abs() < 1e-8, "{:?}", only_cut(&h));
        let kept = &h.app.session.doc.saved_sections[0].planes[0];
        assert!((kept.origin.z - (10. - distance)).abs() < 1e-8, "{:?}", kept.origin);
        assert!(!kept.attachment.as_ref().unwrap().stale);
    }
}

#[test]
fn section_follow_binds_a_multi_reference_cut_to_the_picked_occurrence() {
    use crate::dialogs;
    use cad_values::Vec3;
    let mut h = harness();
    let part = h.app.run("component.create", json!({"name":"Housing","grounded":false})).unwrap();
    h.app.run("solid.box", json!({"length":60,"width":36,"height":30,"body_name":"Block"})).unwrap();
    h.app.run("solid.cylinder", json!({"base":[-1,18,10],"axis":"X","radius":5,"height":62,"operation":"cut"})).unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    let second = h.app.run("occurrence.copy", json!({"component":part["component"],"translate":[100,0,0]})).unwrap()["occurrence"].as_u64().unwrap();
    let bore = dialogs::face_sel_shown(&h.app.session, Vec3::new(130., 18., 15.)).unwrap();
    let next = dialogs::face_sel_shown(&h.app.session, Vec3::new(30., 4., 30.)).unwrap();
    h.app.session.selection = vec![bore, section_point(130., 4., 10.)];
    h.app.start("inspect.section");
    h.frames(3);
    click(&mut h, "section:follow");
    ok(&mut h);
    let at = &h.app.session.doc.saved_sections[0].planes[0];
    assert_eq!(at.attachment.as_ref().unwrap().support.path, [second]);
    assert!((at.origin.z - 10.).abs() < 1e-8);
    h.app.run("occurrence.move", json!({"occurrence":second,"translate":[0,0,8]})).unwrap();
    assert!((only_cut(&h).0.z - 18.).abs() < 1e-8);
    let poses = h.app.session.doc.occurrences.clone();
    dialogs::edit_section(&mut h.app);
    h.frames(3);
    click(&mut h, "dialog:action:section_reattach");
    click(&mut h, "dialog:checkbox:section.keep_world");
    h.app.dialog.as_mut().unwrap().pick(&h.app.session, next);
    ok(&mut h);
    let a = h.app.session.doc.saved_sections[0].planes[0].attachment.as_ref().unwrap();
    assert_eq!(a.support.path, [part["occurrence"].as_u64().unwrap()]);
    assert!((only_cut(&h).0.z - 18.).abs() < 1e-8);
    assert_eq!(h.app.session.doc.occurrences, poses);
}
