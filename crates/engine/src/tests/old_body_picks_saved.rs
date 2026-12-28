//! Designs saved by older versions with a pick that names no body and misses its own body's box by a
//! rounding error (#37153). Those versions took the larger body around it, whose box holds the pick.
//! The saved step keeps that body until its faces are picked again; a step made now takes the body
//! its pick lies on.

use super::*;

/// The design saved in `file`, with nothing said about it on opening.
#[track_caller]
fn opened(path: &std::path::Path) -> Session {
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{}: {said}", path.display());
    s
}

/// The volume of the solid body `name`, or the area of the surface body.
#[track_caller]
fn size(s: &mut Session, name: &str) -> f64 {
    let m = run(s, "inspect.measure", json!({"bodies": [name]}));
    m["bodies"][0]["volume_mm3"].as_f64().or_else(|| m["bodies"][0]["area_mm2"].as_f64()).unwrap()
}

/// Build the step `name` again.
fn rebuild(s: &mut Session, name: &str) {
    for suppressed in [true, false] {
        run(s, "timeline.suppress", json!({"feature": name, "suppressed": suppressed}));
    }
}

/// Each design, the step with the pick, and the sizes 0.73.0 shows. In all of them it took the
/// larger body: the offset surface has the area of `D`'s top, 12.907310 x 9.679076 mm, not of `T`'s,
/// 12.887310 x 9.659076; the offset face made `D` 39.979146 x 8.463226 x (20.185839 + 0.762590) mm;
/// the dome raised `D`, whose box has 2010.569 mm³; and `Top` has the area of the offset of `Copy`,
/// not of `Sheet`, 65,550.45 mm².
const SAVED: [(&str, &str, [(&str, f64); 2]); 4] = [
    ("surface-offset-in-a-copy-0.73.0.sc", "F", [("Off", 124.930_832), ("T", 3_866.858_15)]),
    ("offset-face-in-a-copy-0.69.0.sc", "F", [("D", 7_087.954_209), ("T", 6_803.633_326)]),
    ("dome-in-a-copy-0.69.0.sc", "F", [("D", 2_139.232_997), ("T", 2_009.537_136)]),
    ("offset-dome-twice-0.73.0.sc", "Second", [("Top", 66_113.532_75), ("Sheet", 65_363.288_56)]),
];

/// Opened, built again, saved after an edit elsewhere, opened and built again: the sizes stay.
#[test]
fn a_saved_pick_with_no_body_keeps_its_body_after_an_edit_elsewhere_and_a_save() {
    let dir = tempfile::tempdir().unwrap();
    for (file, step, sizes) in SAVED {
        let mut s = opened(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file));
        let holds = |s: &mut Session, when: &str| {
            for (body, saved) in sizes {
                let got = size(s, body);
                assert!(rel(got, saved) < 1e-6, "{file}, {when}: {body} is {got}, saved {saved}");
            }
            let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
            assert!(errors.is_empty(), "{file}, {when}: {errors:?}");
        };
        holds(&mut s, "opened");
        rebuild(&mut s, step);
        holds(&mut s, "built again");
        run(&mut s, "solid.box", json!({"corner": [2000, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new", "body_name": "Far"}));
        let path = dir.path().join(file);
        run(&mut s, "file.save_as", json!({"path": path}));
        let mut s = opened(&path);
        holds(&mut s, "saved and opened");
        rebuild(&mut s, step);
        holds(&mut s, "saved, opened and built again");
    }
}

/// In the design saved by 0.73.0, the same pick made now offsets `T`, the body it lies on, and so
/// does the saved step once its face is picked again. A new thickness alone keeps `D`.
#[test]
fn a_pick_made_now_takes_its_own_body_and_so_does_a_saved_step_picked_again() {
    const OF_D: f64 = 124.930_832;
    const OF_T: f64 = 124.479_504;
    let file = "src/tests/fixtures/surface-offset-in-a-copy-0.73.0.sc";
    let mut s = opened(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(file));
    let pick = json!([[-223.91516713340562, 313.0845925698364, 39.2708625293826]]);
    run(&mut s, "surface.offset", json!({"faces": pick, "distance": 0.5, "body_name": "New"}));
    let got = size(&mut s, "New");
    assert!(rel(got, OF_T) < 1e-6, "made now: {got}");
    run(&mut s, "timeline.edit", json!({"feature": "F", "set": {"distance": 0.6}}));
    let got = size(&mut s, "Off");
    assert!(rel(got, OF_D) < 1e-6, "another distance: {got}");
    // Sent again whole, as its window does: the same pick keeps `D`, one 1 mm beside it takes `T`.
    let beside = json!([[-222.91516713340562, 313.0845925698364, 39.2708625293826]]);
    for (faces, area) in [(&pick, OF_D), (&beside, OF_T)] {
        let params = json!({"faces": faces, "distance": 0.7, "body_name": "Off"});
        run(&mut s, "timeline.redefine", json!({"feature": "F", "command": "surface.offset", "params": params}));
        let got = size(&mut s, "Off");
        assert!(rel(got, area) < 1e-6, "sent again, {faces}: {got}");
    }
    let mut s = opened(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(file));
    run(&mut s, "timeline.edit", json!({"feature": "F", "set": {"faces": pick}}));
    let got = size(&mut s, "Off");
    assert!(rel(got, OF_T) < 1e-6, "picked again: {got}");
}

/// A patch over the open top of `Part`, 20 x 10 mm, saved before with picks a rounding error above it:
/// `Around`, 0.001 mm larger on every side, was taken. It stays so when only its
/// other values or the whole step with the same edges is sent, and goes to `Part` once its edges are picked again.
#[test]
fn a_saved_patch_keeps_its_body_until_its_edges_are_picked_again() {
    let (of_part, of_around) = (20.0 * 10.0, 20.002 * 10.002);
    let mut s = Session::default();
    for (name, g) in [("Part", 0.0), ("Around", 0.001)] {
        let block = json!({"corner": [-g, -g, -g], "length": 20.0 + 2.0 * g, "width": 10.0 + 2.0 * g, "height": 5.0 + 2.0 * g, "body_name": name, "operation": "new"});
        run(&mut s, "solid.box", block);
    }
    let edges = json!([[10, 0, 5], [20, 5, 5], [10, 10, 5], [0, 5, 5]]);
    run(&mut s, "surface.patch", json!({"edges": edges, "body": "Part", "body_name": "Lid", "name": "Close"}));
    let mut doc = (*s.doc).clone();
    let step = doc.features.iter_mut().find(|f| f.name == "Close").unwrap();
    let solidcraft_doc::FeatureKind::Patch { edges: picks, body, .. } = &mut step.kind else { panic!("a Patch") };
    *body = None;
    for pick in picks.iter_mut() {
        pick.0.z = 5.0 + 1e-9;
    }
    let above = json!(picks.iter().map(|p| [p.0.x, p.0.y, p.0.z]).collect::<Vec<_>>());
    step.edge_names.clear();
    step.exact_box_pick = true;
    let old = Session::opened(doc, None);
    let edits = [
        ("only its other values", "timeline.edit", json!({"feature": "Close", "set": {"continuity": {"all": "g0"}, "points": []}}), of_around),
        ("sent again whole", "timeline.redefine", json!({"feature": "Close", "command": "surface.patch", "params": {"edges": above}}), of_around),
        ("picked again", "timeline.edit", json!({"feature": "Close", "set": {"edges": above}}), of_part),
    ];
    for (what, command, params, area) in edits {
        let mut s = Session::opened((*old.doc).clone(), None);
        let got = size(&mut s, "Lid");
        assert!((got - of_around).abs() < 1e-3, "as saved: {got}");
        run(&mut s, command, params);
        let got = size(&mut s, "Lid");
        assert!((got - area).abs() < 1e-3, "{what}: {got}, not {area}");
    }
}

/// The same patch, saved with the names of `Around`'s edges. Picked again, it is on `Part` and keeps
/// the names of `Part`'s edges, so it follows `Part` to 15 x 12 mm. The pick on the back edge, at
/// (15, 10), then lies on the right edge: sent once more, it is still the back edge.
#[test]
fn a_saved_patch_picked_again_keeps_its_own_bodys_edges() {
    let mut s = Session::default();
    for (name, value) in [("W", "20"), ("D", "10")] {
        run(&mut s, "parameters.add", json!({"name": name, "expression": value}));
    }
    run(&mut s, "solid.box", json!({"length": "W", "width": "D", "height": 5, "body_name": "Part"}));
    let around =
        json!({"corner": [-0.001, -0.001, -0.001], "length": 20.002, "width": 10.002, "height": 5.002, "body_name": "Around", "operation": "new"});
    run(&mut s, "solid.box", around);
    let edges = json!([[10, -0.001, 5.001], [20.001, 5, 5.001], [15, 10.001, 5.001], [-0.001, 5, 5.001]]);
    run(&mut s, "surface.patch", json!({"edges": edges, "body": "Around", "body_name": "Lid", "name": "Close"}));
    let mut doc = (*s.doc).clone();
    let step = doc.features.iter_mut().find(|f| f.name == "Close").unwrap();
    assert!(step.edge_names.len() == 4 && step.edge_names.iter().all(|n| !n.is_empty()), "{:?}", step.edge_names);
    let solidcraft_doc::FeatureKind::Patch { edges: picks, body, .. } = &mut step.kind else { panic!("a Patch") };
    *body = None;
    for (pick, at) in picks.iter_mut().zip([[10.0, 0.0], [20.0, 5.0], [15.0, 10.0], [0.0, 5.0]]) {
        pick.0 = solidcraft_values::Vec3::new(at[0], at[1], 5.0 + 1e-9);
    }
    let picks = json!(picks.iter().map(|p| [p.0.x, p.0.y, p.0.z]).collect::<Vec<_>>());
    step.exact_box_pick = true;
    let mut s = Session::opened(doc, None);
    let got = size(&mut s, "Lid");
    assert!((got - 20.002 * 10.002).abs() < 1e-3, "as saved: {got}");
    let again = json!({"feature": "Close", "set": {"edges": picks}});
    run(&mut s, "timeline.edit", again.clone());
    let got = size(&mut s, "Lid");
    assert!((got - 200.0).abs() < 1e-3, "picked again: {got}");
    run(&mut s, "parameters.change", json!({"name": "W", "expression": "15"}));
    run(&mut s, "parameters.change", json!({"name": "D", "expression": "12"}));
    let got = size(&mut s, "Lid");
    assert!((got - 180.0).abs() < 1e-3, "with `Part` 15 x 12: {got}");
    let names = |s: &Session| s.doc.features.iter().find(|f| f.name == "Close").unwrap().edge_names.clone();
    let before = names(&s);
    run(&mut s, "timeline.edit", again);
    assert_eq!(names(&s), before, "sent once more");
    let got = size(&mut s, "Lid");
    assert!((got - 180.0).abs() < 1e-3, "sent once more: {got}");
}

/// Two bodies of two posts 10 mm wide each, `Around` 0.001 mm larger on every side, and an old Offset
/// Face of 2 mm that raised `Around`'s first post. A pattern made now raises its second post too, by
/// 2 x 10.002² mm³, and leaves `Part` as it is. A step made since raises `Part`'s, 2 x 10² mm³ each.
#[test]
fn a_new_pattern_of_a_saved_step_copies_it_on_the_body_the_step_has() {
    let mut s = Session::default();
    for (name, g) in [("Part", 0.0), ("Around", 0.001)] {
        let mut block = |x: f64, length: f64, height: f64, how: Value| {
            let mut p = json!({"corner": [x - g, -g, -g], "length": length + 2.0 * g, "width": 10.0 + 2.0 * g, "height": height + 2.0 * g});
            p.as_object_mut().unwrap().extend(how.as_object().unwrap().clone());
            run(&mut s, "solid.box", p);
        };
        block(0.0, 30.0, 5.0, json!({"operation": "new", "body_name": name}));
        for x in [0.0, 20.0] {
            block(x, 10.0, 15.0, json!({"operation": "join", "targets": [name]}));
        }
    }
    let plain = [size(&mut s, "Part"), size(&mut s, "Around")];
    run(&mut s, "solid.offset_face", json!({"faces": [[5, 5, 15]], "body": "Part", "distance": 2, "name": "Raise"}));
    for (saved_before, raised) in [(true, [0.0, 2.0 * 2.0 * 10.002 * 10.002]), (false, [2.0 * 2.0 * 100.0, 0.0])] {
        let mut doc = (*s.doc).clone();
        let step = doc.features.iter_mut().find(|f| f.name == "Raise").unwrap();
        // A rounding error above the top of `Part`, in the box of `Around`.
        let solidcraft_doc::FeatureKind::OffsetFace { faces, body, .. } = &mut step.kind else { panic!("an Offset Face") };
        *body = None;
        faces[0].0.z = 15.0 + 1e-9;
        step.face_names.clear();
        step.exact_box_pick = saved_before;
        let mut s = Session::opened(doc, None);
        run(&mut s, "solid.pattern.rectangular", json!({"features": ["Raise"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 20}));
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.is_empty(), "saved before: {saved_before}: {errors:?}");
        for (i, name) in ["Part", "Around"].into_iter().enumerate() {
            let got = size(&mut s, name) - plain[i];
            assert!((got - raised[i]).abs() < 1e-3, "saved before: {saved_before}: {name} grew by {got}, not {}", raised[i]);
        }
    }
}
