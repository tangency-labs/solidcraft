//! Designs saved by older versions with a pick that names no body and misses its own body's box by a
//! rounding error (#37153). Those versions took the larger body around it, whose box holds the pick.
//! A pick off every body keeps that body until its faces are picked again; a step made now takes the
//! body its pick lies on, and so does a saved step whose pick scx finds on a body.

use super::*;

/// The design saved in `file`, and what opening it said.
#[track_caller]
fn opened(path: &std::path::Path) -> (Session, String) {
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    (s, said)
}

/// [`opened`], with no body said to have come out differently.
#[track_caller]
fn opened_the_same(path: &std::path::Path) -> Session {
    let (s, said) = opened(path);
    assert!(!said.contains("came out differently"), "{}: {said}", path.display());
    s
}

/// The fixture `file` opened: the bodies `changed` are said to have come out differently, no other.
#[track_caller]
fn opened_as_saved(file: &str, changed: &[&str]) -> Session {
    let (s, said) = opened(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file));
    for body in changed {
        assert!(said.contains(&format!("{body} came out differently")), "{file}: {body}: {said}");
    }
    assert_eq!(said.matches("came out differently").count(), changed.len(), "{file}: {said}");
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

/// The top of `D` and of `T` in `surface-offset-in-a-copy-0.73.0.sc`, by the sizes of the two boxes.
const OF_D: f64 = 12.907310334434163 * 9.679075520941144;
const OF_T: f64 = 12.887310334434163 * 9.659075520941144;

/// A design, the step with the pick, the sizes it was saved with, the bodies that come out differently,
/// and the sizes where the step takes the body its pick lies on.
struct Case {
    file: &'static str,
    step: &'static str,
    saved: Vec<(&'static str, f64)>,
    changed: &'static [&'static str],
    picked: Vec<(&'static str, f64)>,
}

/// The four designs. In all of them 0.73.0 took the larger body: the offset surface has the area of `D`'s
/// top, not of `T`'s; the offset face raised `D` by 0.762590 mm; the dome raised `D`; and `Top` is the
/// offset of `Copy`, not of `Sheet`. The sizes with the picked body follow from the designs' own:
/// - the offset surface has the area of `T`'s top;
/// - the offset face raises the box `T`, 39.959146 x 8.443226 x 20.165839 mm, by 0.762590 and leaves the
///   box `D`, 39.979146 x 8.463226 x 20.185839;
/// - the dome adds 2/3 of its height, 0.738185, times the area under it, as it did to `D` in the saved design
///   (2139.232997 less the box's 2010.568743 is 2/3 x 0.738185 x 13.046479 x 20.039666). It goes on the box
///   `T`, 13.044479 x 20.037666 x 7.688156, and leaves the box `D`;
/// - the area of a surface's offset is A + a d + b d² in the distance d. `Sheet` is d = 0, `Copy` d = 3,
///   and the saved `Top`, 1 beyond `Copy`, d = 4. Those three give a and b, and `Top` is d = 1.
fn cases() -> Vec<Case> {
    let (t_area, t_height, raised) = (39.95914584344757 * 8.443225740039193, 20.16583933006012, 0.7625900484221191);
    let (t_foot, t_tall, dome) = (13.04447931240475 * 20.037665707403846, 7.68815554249054, 0.7381852491792285);
    let (sheet, copy, beyond) = (65_363.288_561_77, 65_925.572_166_63, 66_113.532_75);
    let (at_3, at_4) = ((copy - sheet) / 3.0, (beyond - sheet) / 4.0);
    let bend = at_4 - at_3;
    let top = sheet + at_3 - 2.0 * bend;
    vec![
        Case {
            file: "surface-offset-in-a-copy-0.73.0.sc",
            step: "F",
            saved: vec![("Off", OF_D), ("T", 3_866.858_15)],
            changed: &["Off"],
            picked: vec![("Off", OF_T), ("T", 3_866.858_15)],
        },
        Case {
            file: "offset-face-in-a-copy-0.69.0.sc",
            step: "F",
            saved: vec![("D", 7_087.954_209), ("T", 6_803.633_326)],
            changed: &["D", "T"],
            picked: vec![("D", 39.979145843447576 * 8.463225740039192 * 20.18583933006012), ("T", t_area * (t_height + raised))],
        },
        Case {
            file: "dome-in-a-copy-0.69.0.sc",
            step: "F",
            saved: vec![("D", 2_139.232_997), ("T", 2_009.537_136)],
            changed: &["D", "T"],
            picked: vec![("D", 13.04647931240475 * 20.039665707403845 * 7.6901555424905395), ("T", t_foot * (t_tall + 2.0 / 3.0 * dome))],
        },
        Case {
            file: "offset-dome-twice-0.73.0.sc",
            step: "Second",
            saved: vec![("Top", beyond), ("Sheet", sheet)],
            changed: &["Top"],
            picked: vec![("Top", top), ("Sheet", sheet)],
        },
    ]
}

/// The bodies have the sizes `want`, and no step failed.
#[track_caller]
fn holds(s: &mut Session, when: &str, want: &[(&str, f64)]) {
    for (body, want) in want {
        let got = size(s, body);
        assert!(rel(got, *want) < 1e-6, "{when}: {body} is {got}, not {want}");
    }
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{when}: {errors:?}");
}

/// An edit elsewhere, saved as `path` and opened again.
#[track_caller]
fn edited_elsewhere_and_saved(s: &mut Session, path: &std::path::Path) -> Session {
    run(s, "solid.box", json!({"corner": [2000, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new", "body_name": "Far"}));
    run(s, "file.save_as", json!({"path": path}));
    opened_the_same(path)
}

/// Opened, the bodies are as saved, also after an edit elsewhere, a save and another open. Undo shows the
/// step built again, and that too stays through a rebuild, an edit elsewhere and a save.
///
/// Test change (round 49): main has the step built again on the body 0.73.0 took. The pick is on `T`'s
/// (`Sheet`'s) own face to its last digit; 0.73.0 took the other body because its box of `T` came out a
/// last digit short. scx's does not, so the step takes the body its pick lies on. The open says so and
/// keeps the saved bodies, and the step built again has the sizes worked out in [`cases`].
#[test]
fn a_saved_pick_with_no_body_keeps_its_body_after_an_edit_elsewhere_and_a_save() {
    let dir = tempfile::tempdir().unwrap();
    for Case { file, step, saved, changed, picked } in cases() {
        let mut s = opened_as_saved(file, changed);
        holds(&mut s, &format!("{file}, opened"), &saved);
        let mut kept = edited_elsewhere_and_saved(&mut s, &dir.path().join(format!("kept-{file}")));
        holds(&mut kept, &format!("{file}, saved and opened"), &saved);

        let mut s = opened_as_saved(file, changed);
        run(&mut s, "edit.undo", json!({}));
        holds(&mut s, &format!("{file}, undone"), &picked);
        rebuild(&mut s, step);
        holds(&mut s, &format!("{file}, built again"), &picked);
        let mut s = edited_elsewhere_and_saved(&mut s, &dir.path().join(file));
        holds(&mut s, &format!("{file}, built again, saved and opened"), &picked);
        rebuild(&mut s, step);
        holds(&mut s, &format!("{file}, saved, opened and built again"), &picked);
    }
}

/// In the design saved by 0.73.0, the same pick made now offsets `T`, the body it lies on, and so
/// does the saved step, whatever of it is sent again.
///
/// Test change (round 49): main keeps `D` under the saved step until its face is picked again. scx takes
/// `T` as soon as the step is built again, as in the test above: the saved `Off` is kept on opening, and
/// after Undo a new distance, the same pick sent again and one beside it all give `T`'s top.
#[test]
fn a_pick_made_now_takes_its_own_body_and_so_does_a_saved_step_picked_again() {
    let file = "surface-offset-in-a-copy-0.73.0.sc";
    let mut s = opened_as_saved(file, &["Off"]);
    holds(&mut s, "opened", &[("Off", OF_D)]);
    run(&mut s, "edit.undo", json!({}));
    let pick = json!([[-223.91516713340562, 313.0845925698364, 39.2708625293826]]);
    run(&mut s, "surface.offset", json!({"faces": pick, "distance": 0.5, "body_name": "New"}));
    holds(&mut s, "made now", &[("New", OF_T)]);
    run(&mut s, "timeline.edit", json!({"feature": "F", "set": {"distance": 0.6}}));
    holds(&mut s, "another distance", &[("Off", OF_T)]);
    // Sent again whole, as its window does: the same pick, and one 1 mm beside it.
    let beside = json!([[-222.91516713340562, 313.0845925698364, 39.2708625293826]]);
    for faces in [&pick, &beside] {
        let params = json!({"faces": faces, "distance": 0.7, "body_name": "Off"});
        run(&mut s, "timeline.redefine", json!({"feature": "F", "command": "surface.offset", "params": params}));
        holds(&mut s, &format!("sent again, {faces}"), &[("Off", OF_T)]);
    }
    let mut s = opened_as_saved(file, &["Off"]);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "timeline.edit", json!({"feature": "F", "set": {"faces": pick}}));
    holds(&mut s, "picked again", &[("Off", OF_T)]);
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
