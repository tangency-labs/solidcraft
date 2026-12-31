//! Taking a part out of a design, as a Delete or as a Remove (#29204).
//!
//! A Remove of a placement is a step of the timeline: the component and its features stay, so
//! nothing before it fails, and the part is back when the step is suppressed, deleted or rolled
//! back before. A Delete takes the component's own features away, so a feature made of its body
//! fails; one that does the same to each body it lists keeps working on the others.

use std::collections::BTreeSet;

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::FeatureKind;

use super::run;
use crate::*;

/// A command with its parameters.
type Step = (&'static str, Value);

/// The parts of [`three_parts`] with the X of each one's corner.
const PARTS: [(&str, i64); 3] = [("A", 0), ("B", 40), ("C", 80)];

/// Components A, B and C, each a 20 x 20 x 10 mm box (`Abody`, `Bbody`, `Cbody`) in a row along X.
fn three_parts() -> Session {
    let mut s = Session::default();
    for (name, x) in PARTS {
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [x, 0, 0], "body_name": format!("{name}body")}));
        run(&mut s, "component.activate", json!({"component": "root"}));
    }
    s
}

/// Run `steps` one after another.
fn run_all(s: &mut Session, steps: &[Step]) {
    for (command, params) in steps {
        run(s, command, params.clone());
    }
}

/// Every body the design shows, as its name, its box in micrometres and its volume in
/// thousandths of a mm³, sorted.
fn shown(s: &Session) -> Vec<(String, [i64; 6], i64)> {
    let round = |v: f64| (v * 1000.0).round() as i64;
    let mut out: Vec<_> = s
        .world_state()
        .unwrap()
        .bodies
        .iter()
        .map(|b| {
            let m = solidcraft_kernel::measure(&b.body).unwrap();
            let (min, max) = (m.bbox.min, m.bbox.max);
            (b.name.clone(), [min.x, min.y, min.z, max.x, max.y, max.z].map(round), round(m.volume))
        })
        .collect();
    out.sort();
    out
}

/// The names of the bodies the design shows, sorted.
fn shown_names(s: &Session) -> Vec<String> {
    shown(s).into_iter().map(|(name, ..)| name).collect()
}

/// The names of the features that fail.
fn failing(s: &Session) -> Vec<String> {
    s.model.results.iter().filter(|r| r.error.is_some()).map(|r| r.name.clone()).collect()
}

/// The first placement of the component named `name`.
fn placement(s: &Session, name: &str) -> u64 {
    let component = s.doc.components.iter().find(|c| c.name == name).unwrap_or_else(|| panic!("no component {name}")).id;
    s.doc.occurrences.iter().find(|o| o.component == component).unwrap_or_else(|| panic!("no placement of {name}")).id
}

/// Remove the first placement of the component named `name`. Returns the Remove's feature id.
fn remove_part(s: &mut Session, name: &str) -> u64 {
    let id = placement(s, name);
    run(s, "solid.remove", json!({"occurrences": [id]}))["feature"].as_u64().unwrap()
}

/// A rectangle sketched on XY from (`x0`, 5) to (`x1`, 15).
fn rectangle(x0: i64, x1: i64) -> Vec<Step> {
    vec![
        ("sketch.create", json!({"plane": "XY"})),
        ("sketch.rectangle.two_point", json!({"p0": [x0, 5], "p1": [x1, 15]})),
        ("sketch.finish", json!({})),
    ]
}

/// What a design can do with the parts of [`three_parts`], by name.
fn uses_of_the_parts() -> Vec<(&'static str, Vec<Step>)> {
    let all = json!(["Abody", "Bbody", "Cbody"]);
    let mut extruded = rectangle(5, 95);
    // Not through the parts: a cut that splits a body names the pieces, and is left as it is.
    extruded.push(("solid.extrude", json!({"distance": 5, "operation": "cut", "targets": all})));
    vec![
        ("nothing", vec![]),
        ("move", vec![("solid.move", json!({"bodies": all, "translate": [0, 0, 30]}))]),
        ("move, copy", vec![("solid.move", json!({"bodies": all, "translate": [0, 0, 30], "copy": true}))]),
        ("scale about the centre", vec![("solid.scale", json!({"bodies": all, "factor": 2, "about": "center"}))]),
        ("align", vec![("solid.align", json!({"bodies": all, "from": [0, 0, 0], "to": [0, 0, 50]}))]),
        ("mirror", vec![("solid.mirror", json!({"bodies": all, "plane": "XZ"}))]),
        ("pattern", vec![("solid.pattern.rectangular", json!({"bodies": all, "dir1": [0, 1, 0], "count1": 3, "spacing1": 30}))]),
        ("join", vec![("solid.combine", json!({"target": "Abody", "tools": ["Bbody"], "operation": "join"}))]),
        ("extruded cut", extruded),
        (
            "box cut",
            vec![("solid.box", json!({"length": 90, "width": 5, "height": 5, "corner": [5, 5, 5], "operation": "cut", "participants": all}))],
        ),
        ("fillet", vec![("solid.fillet", json!({"edges": [[0, 0, 5], [40, 0, 5]], "radius": 2}))]),
        ("shell", vec![("solid.shell", json!({"faces": [[50, 10, 10]], "thickness": 2}))]),
        ("hole", vec![("solid.hole", json!({"position": [50, 10, 10], "diameter": 5, "depth": 5}))]),
        (
            "sketch on its face",
            vec![
                ("sketch.create", json!({"plane": {"face": [50, 10, 10]}})),
                ("sketch.circle.center", json!({"center": [0, 0], "radius": 3})),
                ("sketch.finish", json!({})),
                ("solid.extrude", json!({"distance": 5, "operation": "new_body", "body_name": "Boss"})),
            ],
        ),
        ("plane on its face", vec![("construct.plane.offset", json!({"base": {"face": [50, 10, 10]}, "offset": 5}))]),
        ("joint", vec![("joint.create", json!({"type": "rigid", "a": {"face": [20, 10, 5]}, "b": {"face": [40, 10, 5]}}))]),
    ]
}

/// Whatever the design did with a part before, removing its placement makes no feature fail and
/// changes no other body; suppressing or deleting the Remove, rolling back before it and undoing it
/// bring the part back as it was. Saved and rebuilt, the design is the same.
#[test]
fn removing_a_part_changes_nothing_else() {
    let dir = std::env::temp_dir().join(format!("solidcraft-remove-part-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (label, steps) in uses_of_the_parts() {
        let mut s = three_parts();
        run_all(&mut s, &steps);
        assert!(failing(&s).is_empty(), "{label}: {:?}", failing(&s));
        let before = shown(&s);
        let path = [placement(&s, "B")];
        let own: BTreeSet<String> = s.occurrence_bodies(&path, true).unwrap().into_iter().collect();
        let left: Vec<_> = before.iter().filter(|(name, ..)| !own.contains(name)).cloned().collect();

        let remove = remove_part(&mut s, "B");
        assert!(failing(&s).is_empty(), "{label}: {:?}", failing(&s));
        assert_eq!(shown(&s), left, "{label}: removed");
        run(&mut s, "timeline.compute_all", json!({}));
        assert!(failing(&s).is_empty(), "{label}, rebuilt: {:?}", failing(&s));
        assert_eq!(shown(&s), left, "{label}: rebuilt");

        let file = dir.join(format!("{}.solidcraft", label.replace([' ', ','], "-"))).to_string_lossy().to_string();
        run(&mut s, "file.save_as", json!({"path": file}));
        let mut again = Session::default();
        run(&mut again, "doc.open", json!({"path": file}));
        run(&mut again, "timeline.compute_all", json!({}));
        assert!(failing(&again).is_empty(), "{label}, reopened: {:?}", failing(&again));
        assert_eq!(shown(&again), left, "{label}: reopened");

        run(&mut s, "timeline.suppress", json!({"feature": remove, "suppressed": true}));
        assert_eq!(shown(&s), before, "{label}: the Remove suppressed");
        run(&mut s, "timeline.suppress", json!({"feature": remove, "suppressed": false}));
        assert_eq!(shown(&s), left, "{label}: the Remove back");
        let at = s.doc.feature_index(remove).unwrap();
        run(&mut s, "timeline.rollback", json!({"position": at}));
        assert_eq!(shown(&s), before, "{label}: rolled back before the Remove");
        run(&mut s, "timeline.rollback", json!({"position": "end"}));
        assert_eq!(shown(&s), left, "{label}: rolled to the end");
        run(&mut s, "timeline.delete", json!({"feature": remove}));
        assert_eq!(shown(&s), before, "{label}: the Remove deleted");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(shown(&s), left, "{label}: its deletion undone");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A Remove takes out the placements it lists and no others: a second placement of the component
/// stays, and everything inside a removed one goes with it. The parts list counts what is left.
#[test]
fn removing_one_placement_keeps_the_others() {
    let mut s = three_parts();
    run(&mut s, "occurrence.copy", json!({"component": "B", "translate": [0, 50, 0]}));
    run(&mut s, "component.activate", json!({"component": "C"}));
    run(&mut s, "component.create", json!({"name": "Inner"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [80, 30, 0], "body_name": "Innerbody"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    assert_eq!(shown(&s).len(), 5);
    let quantities = |s: &mut Session| -> Vec<(String, u64)> {
        let bom = run(s, "assembly.bom", json!({}));
        let rows = bom["rows"].as_array().unwrap_or_else(|| panic!("{bom}")).clone();
        rows.iter().map(|r| (r["definition"].as_str().unwrap_or_default().to_string(), r["count"].as_u64().unwrap_or_default())).collect()
    };
    let all = quantities(&mut s);
    assert!(all.contains(&("B".into(), 2)) && all.contains(&("Inner".into(), 1)), "{all:?}");

    remove_part(&mut s, "B");
    assert_eq!(shown(&s).len(), 4, "{:?}", shown_names(&s));
    remove_part(&mut s, "C");
    assert_eq!(shown(&s).len(), 2, "the part inside C goes with it: {:?}", shown_names(&s));
    let left = quantities(&mut s);
    assert!(left.contains(&("B".into(), 1)) && !left.iter().any(|(name, _)| name == "C" || name == "Inner"), "{left:?}");
    assert_eq!(s.doc.components.iter().filter(|c| ["A", "B", "C", "Inner"].contains(&c.name.as_str())).count(), 4, "the components stay");
}

/// The part being worked in can be removed: work goes on in the design.
#[test]
fn removing_the_active_part_goes_back_to_the_design() {
    let mut s = three_parts();
    run(&mut s, "component.activate", json!({"component": "B"}));
    remove_part(&mut s, "B");
    assert_eq!(s.active_component, 0);
    assert_eq!(shown_names(&s), ["Abody", "Cbody"]);
}

/// A Remove can be edited to take out other parts, and a deleted component leaves its list; a
/// Remove left without a part goes too.
#[test]
fn a_remove_of_parts_follows_its_list() {
    let mut s = three_parts();
    let (a, b, c) = (placement(&s, "A"), placement(&s, "B"), placement(&s, "C"));
    let remove = run(&mut s, "solid.remove", json!({"occurrences": [b]}))["feature"].as_u64().unwrap();
    let listed = |s: &Session| match s.doc.feature(remove).map(|f| &f.kind) {
        Some(FeatureKind::Remove { occurrences, .. }) => Some(occurrences.clone()),
        None => None,
        other => panic!("{other:?}"),
    };
    run(&mut s, "timeline.redefine", json!({"feature": remove, "command": "solid.remove", "params": {"occurrences": [b, c]}}));
    assert_eq!((listed(&s), shown_names(&s)), (Some(vec![b, c]), vec!["Abody".to_string()]));
    run(&mut s, "timeline.redefine", json!({"feature": remove, "command": "solid.remove", "params": {"occurrences": [a, c]}}));
    assert_eq!((listed(&s), shown_names(&s)), (Some(vec![a, c]), vec!["Bbody".to_string()]));

    run(&mut s, "component.delete", json!({"component": "C"}));
    assert_eq!((listed(&s), failing(&s).len()), (Some(vec![a]), 0));
    let r = run(&mut s, "selection.delete", json!({"components": ["A"]}));
    assert_eq!((listed(&s), failing(&s).len()), (None, 0), "{r}");
    assert_eq!(shown_names(&s), ["Bbody"]);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!((listed(&s), shown_names(&s)), (Some(vec![a]), vec!["Bbody".to_string()]));
}

/// A copy of an assembly leaves out the part the assembly removes, and so does a design it is
/// inserted into.
#[test]
fn a_removed_part_stays_out_of_an_inserted_design() {
    let dir = std::env::temp_dir().join(format!("solidcraft-remove-insert-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("row.solidcraft").to_string_lossy().to_string();
    let mut s = three_parts();
    remove_part(&mut s, "B");
    run(&mut s, "file.save_as", json!({"path": file}));
    let mut flat = Session::default();
    run(&mut flat, "component.insert_design", json!({"path": file}));
    assert!(failing(&flat).is_empty(), "{:?}", failing(&flat));
    assert_eq!(shown(&flat).len(), 2, "as one component: {:?}", shown_names(&flat));
    let mut host = Session::default();
    run(&mut host, "component.insert_design", json!({"path": file, "structure": true}));
    assert!(failing(&host).is_empty(), "{:?}", failing(&host));
    assert_eq!(shown(&host).len(), 2, "{:?}", shown_names(&host));
    // The linked design decides what is inside it, for a Remove as for a delete.
    let (inside, features) = (placement(&host, "A"), host.doc.features.len());
    for (command, params) in [("solid.remove", json!({"occurrences": [inside]})), ("selection.delete", json!({"occurrences": [inside]}))] {
        assert!(host.execute(command, &params).is_err(), "{command}");
        assert_eq!((host.doc.features.len(), shown(&host).len()), (features, 2), "{command}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// What can't be removed is refused with the design unchanged: no such placement, a name two share,
/// one that is taken out already, and a list with nothing in it, too much in it or no ids in it.
#[test]
fn removing_a_placement_that_is_not_there_is_refused() {
    let mut s = three_parts();
    run(&mut s, "occurrence.copy", json!({"component": "B", "translate": [0, 50, 0]}));
    let shared = s.doc.occurrences.iter().map(|o| o.id).max().unwrap();
    let a = placement(&s, "A");
    let name = s.doc.occurrences.iter().find(|o| o.id == a).unwrap().name.clone();
    s.doc_mut().occurrences.iter_mut().find(|o| o.id == shared).unwrap().name = name.clone();
    let c = remove_part(&mut s, "C");
    let (gone, features) = (placement(&s, "C"), s.doc.features.len());
    let before = shown(&s);
    for (list, says) in [
        (json!([999_999]), "no occurrence"),
        (json!(["nowhere"]), "no occurrence"),
        (json!([name]), "occurrence"),
        (json!([gone]), "is not in the design"),
        (json!([]), "must list"),
        (json!(vec![1; 10_001]), "at most 10000"),
        (json!([{"id": 1}]), "names or ids"),
        (json!({"id": 1}), "names or ids"),
        (json!("B"), "no occurrence"),
    ] {
        let e = s.execute("solid.remove", &json!({"occurrences": list})).unwrap_err().to_string();
        assert!(e.contains(says), "{e}");
        assert_eq!((s.doc.features.len(), shown(&s)), (features, before.clone()), "{e}");
    }
    assert!(s.execute("solid.remove", &json!({})).is_err(), "nothing named");
    // A wrong list beside bodies is refused too, not left out.
    assert!(s.execute("solid.remove", &json!({"bodies": ["Abody"], "occurrences": {"id": 1}})).is_err());
    assert_eq!(s.doc.features.len(), features);
    // The same placement twice is one.
    let b = placement(&s, "B");
    let remove = run(&mut s, "solid.remove", json!({"occurrences": [b, b.to_string()]}))["feature"].as_u64().unwrap();
    assert_ne!(remove, c);
    assert!(matches!(&s.doc.feature(remove).unwrap().kind, FeatureKind::Remove { occurrences, .. } if *occurrences == [b]));
}

/// Deleting a part keeps a feature that does the same to each part working on the others, exactly
/// as it did: cuts, copies, mirrors and patterns, with the names of the bodies they make.
#[test]
fn deleting_a_part_keeps_features_working_on_the_others() {
    let kept = ["nothing", "move", "move, copy", "align", "mirror", "pattern", "extruded cut", "box cut"];
    let uses = uses_of_the_parts();
    assert_eq!(uses.iter().filter(|(label, _)| kept.contains(label)).count(), kept.len());
    for (label, steps) in uses {
        let mut s = three_parts();
        run_all(&mut s, &steps);
        let before = shown(&s);
        let dry = run(&mut s, "selection.delete", json!({"components": ["B"], "dry_run": true}));
        assert_eq!(shown(&s), before, "{label}: a dry run changes nothing");
        let done = run(&mut s, "selection.delete", json!({"components": ["B"]}));
        assert_eq!(dry["would_fail"], done["would_fail"], "{label}");
        if !kept.contains(&label) {
            continue;
        }
        assert_eq!((&done["would_fail"], failing(&s).len()), (&json!([]), 0), "{label}: {done}");
        // B is the one part between x = 40 and x = 60.
        let left: Vec<_> = before.iter().filter(|(_, at, _)| at[0] < 40_000 || at[0] >= 60_000).cloned().collect();
        assert_eq!(left.len() * 3, before.len() * 2, "{label}");
        assert_eq!(shown(&s), left, "{label}");
        run(&mut s, "timeline.compute_all", json!({}));
        assert_eq!(shown(&s), left, "{label}: rebuilt");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(shown(&s), before, "{label}: undone");
    }
}

/// A feature made of the deleted part's own body fails and is named: a join, a fillet of its edge,
/// a hole in it, a sketch on its face.
#[test]
fn deleting_a_part_names_the_features_made_of_it() {
    for (label, steps) in uses_of_the_parts() {
        if !["join", "fillet", "shell", "hole", "sketch on its face", "scale about the centre"].contains(&label) {
            continue;
        }
        let mut s = three_parts();
        run_all(&mut s, &steps);
        let r = run(&mut s, "selection.delete", json!({"components": ["B"]}));
        assert!(!r["would_fail"].as_array().unwrap().is_empty(), "{label}: {r}");
        assert!(!failing(&s).is_empty(), "{label}");
    }
}

/// A cut that named only the deleted part fails: with no name left it would cut every body.
#[test]
fn a_cut_of_the_deleted_part_alone_cuts_nothing_else() {
    for named in ["targets", "participants"] {
        let mut s = three_parts();
        run_all(&mut s, &rectangle(5, 95));
        let mut cut = json!({"distance": 5, "operation": "cut"});
        cut[named] = json!(["Bbody"]);
        run(&mut s, "solid.extrude", cut);
        let name = s.doc.features.last().unwrap().name.clone();
        let others: Vec<_> = shown(&s).into_iter().filter(|(body, ..)| body != "Bbody").collect();
        let r = run(&mut s, "selection.delete", json!({"components": ["B"]}));
        assert_eq!(r["would_fail"], json!([name]), "{named}: {r}");
        assert_eq!(shown(&s), others, "{named}");
    }
}

/// The copies a pattern no longer makes leave the lists of later features too, and the copies of
/// the other parts keep their names and what was done to them.
#[test]
fn copies_of_a_deleted_part_leave_later_features() {
    let mut s = three_parts();
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Abody", "Bbody", "Cbody"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 30}));
    let copies: Vec<String> = shown(&s).into_iter().filter(|(_, at, _)| at[1] >= 30_000).map(|(name, ..)| name).collect();
    assert_eq!(copies.len(), 3);
    run(&mut s, "solid.move", json!({"bodies": copies, "translate": [0, 0, 40]}));
    let before = shown(&s);
    let left: Vec<_> = before.iter().filter(|(_, at, _)| at[0] != 40_000).cloned().collect();
    assert_eq!((before.len(), left.len()), (6, 4));
    let r = run(&mut s, "selection.delete", json!({"components": ["B"]}));
    assert_eq!((&r["would_fail"], failing(&s).len()), (&json!([]), 0), "{r}");
    assert_eq!(shown(&s), left);
}

/// A pattern that numbers its copies keeps the numbers of the ones left when the first or the last
/// of its bodies is deleted, so a later feature finds them. When one in the middle goes no numbering
/// gives the others their names: the pattern is left as it was, and the delete says it fails.
#[test]
fn numbered_copies_keep_their_numbers() {
    for (start, gone, left, fails) in [
        (None, "A", vec!["Block 3", "Block 4", "Block 5", "Block 6"], false),
        (Some(7), "A", vec!["Block 9", "Block 10", "Block 11", "Block 12"], false),
        (Some(7), "C", vec!["Block 7", "Block 8", "Block 9", "Block 10"], false),
        (None, "B", vec![], true),
    ] {
        let mut s = three_parts();
        let mut row = json!({"bodies": ["Abody", "Bbody", "Cbody"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 30,
            "body_name_template": "Block {i}", "name": "Row"});
        if let Some(start) = start {
            row["body_name_start"] = json!(start);
        }
        run(&mut s, "solid.pattern.rectangular", row);
        if !fails {
            run(&mut s, "solid.move", json!({"bodies": left, "translate": [0, 0, 40]}));
        }
        let going = placement(&s, gone);
        let x = PARTS.iter().find(|(name, _)| *name == gone).unwrap().1 * 1000;
        let kept: Vec<_> = shown(&s).into_iter().filter(|(_, at, _)| at[0] != x).collect();
        let r = run(&mut s, "selection.delete", json!({"occurrences": [going]}));
        assert_eq!(r["would_fail"], if fails { json!(["Row"]) } else { json!([]) }, "{start:?} {gone}: {r}");
        if !fails {
            assert_eq!(shown(&s), kept, "{start:?} {gone}");
        }
    }
}

/// What was recorded for a copy the pattern no longer makes goes with it when the feature of its
/// body is deleted, as when its component is: a body that has the name later starts afresh.
#[test]
fn a_gone_copys_colour_does_not_come_back() {
    for by_feature in [true, false] {
        let mut s = three_parts();
        run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Abody", "Bbody"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 30}));
        let copy = shown(&s).into_iter().find(|(_, at, _)| at[0] == 0 && at[1] >= 30_000).unwrap().0;
        run(&mut s, "appearance.assign", json!({"bodies": [copy], "color": "#d01c1c"}));
        assert!(s.doc.appearances.bodies.contains_key(copy.as_str()));
        if by_feature {
            let made_a = s.doc.features.iter().find(|f| f.body_names.iter().any(|name| name == "Abody")).unwrap().id;
            run(&mut s, "timeline.delete", json!({"feature": made_a}));
        } else {
            run(&mut s, "component.delete", json!({"component": "A"}));
        }
        assert!(failing(&s).is_empty() && !shown_names(&s).contains(&copy), "{:?}", failing(&s));
        assert!(!s.doc.appearances.bodies.contains_key(copy.as_str()), "by feature {by_feature}");
    }
}

/// Deleting the feature that made a body does the same as deleting its component, and
/// `timeline.dependents` says beforehand what the delete then does.
#[test]
fn deleting_the_feature_of_a_body_keeps_the_others_too() {
    for (label, steps) in uses_of_the_parts() {
        let mut s = three_parts();
        run_all(&mut s, &steps);
        let made_b = s.doc.features.iter().find(|f| f.body_names.iter().any(|name| name == "Bbody")).unwrap().id;
        let foretold = run(&mut s, "timeline.dependents", json!({"feature": made_b}))["would_fail"].clone();
        let worked: Vec<String> = failing(&s);
        assert!(worked.is_empty(), "{label}: {worked:?}");
        run(&mut s, "timeline.delete", json!({"feature": made_b}));
        assert_eq!(foretold, json!(failing(&s)), "{label}");
        if ["nothing", "move", "move, copy", "align", "mirror", "pattern", "extruded cut", "box cut"].contains(&label) {
            assert!(failing(&s).is_empty(), "{label}: {:?}", failing(&s));
        }
    }
}

/// Copies a pattern no longer makes leave nothing behind in a Remove that took one of them out:
/// neither with the pattern deleted nor with its count reduced does the Remove fail.
#[test]
fn a_remove_of_a_patterns_copy_does_not_fail_without_the_copy() {
    for deleted in [true, false] {
        let mut s = three_parts();
        let pattern =
            run(&mut s, "solid.pattern.rectangular", json!({"components": ["B"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 30}))["feature"]
                .as_u64()
                .unwrap();
        let last = s.doc.occurrences.iter().map(|o| o.id).max().unwrap();
        run(&mut s, "solid.remove", json!({"occurrences": [last]}));
        assert_eq!(shown(&s).len(), 4, "A, C, B and one copy");
        if deleted {
            assert_eq!(run(&mut s, "timeline.dependents", json!({"feature": pattern}))["would_fail"], json!([]));
            run(&mut s, "timeline.delete", json!({"feature": pattern}));
            assert!(!s.doc.features.iter().any(|f| matches!(f.kind, FeatureKind::Remove { .. })), "it goes with the copy");
        } else {
            run(&mut s, "timeline.edit", json!({"feature": pattern, "set": {"pattern": {"count1": "2"}}}));
        }
        assert!(failing(&s).is_empty(), "deleted {deleted}: {:?}", failing(&s));
        assert_eq!(shown(&s).len(), if deleted { 3 } else { 4 }, "deleted {deleted}");
    }
}

/// A suppressed step before a Move that turns about its bodies' centre does not keep the Move from
/// going on with the bodies left, about the point it turned about before.
#[test]
fn a_turn_after_a_suppressed_step_goes_on_with_the_bodies_left() {
    let mut s = three_parts();
    let aside = run(&mut s, "solid.move", json!({"bodies": ["Cbody"], "translate": [0, 100, 0], "name": "Aside"}))["feature"].as_u64().unwrap();
    run(
        &mut s,
        "solid.move",
        json!({"bodies": ["Abody", "Bbody"], "translate": [0, 0, 0], "axis": [0, 0, 1], "angle": "90 deg", "origin": [0, 0, 0], "follow_bodies": true, "name": "Turn"}),
    );
    run(&mut s, "timeline.suppress", json!({"features": [aside], "suppressed": true}));
    let of_a = |s: &Session| shown(s).into_iter().find(|(name, ..)| name == "Abody").unwrap();
    let turned = of_a(&s);
    assert_ne!(turned.1, [0, 0, 0, 20_000, 20_000, 10_000], "A was turned");
    let made_b = s.doc.features.iter().find(|f| f.body_names.iter().any(|name| name == "Bbody")).unwrap().id;
    run(&mut s, "timeline.delete", json!({"feature": made_b}));
    assert!(failing(&s).is_empty(), "{:?}", failing(&s));
    assert_eq!(of_a(&s), turned, "A stays where the Move put it");
}

/// With the history rolled back before a Move that turns about its bodies' centre, where that
/// centre was can't be told: the Move is left as it is and fails, instead of turning the bodies left
/// about another point.
#[test]
fn a_rolled_back_turn_is_not_moved_to_another_centre() {
    let mut s = three_parts();
    run(&mut s, "solid.move", json!({"bodies": ["Bbody"], "translate": [0, 100, 0], "name": "Aside"}));
    run(
        &mut s,
        "solid.move",
        json!({"bodies": ["Abody", "Bbody"], "translate": [0, 0, 0], "axis": [0, 0, 1], "angle": "90 deg", "origin": [0, 0, 0], "follow_bodies": true, "name": "Turn"}),
    );
    let aside = s.doc.features.iter().position(|f| f.name == "Aside").unwrap();
    run(&mut s, "timeline.rollback", json!({"position": aside}));
    let made_b = s.doc.features.iter().find(|f| f.body_names.iter().any(|name| name == "Bbody")).unwrap().id;
    run(&mut s, "timeline.delete", json!({"feature": made_b}));
    run(&mut s, "timeline.rollback", json!({"position": "end"}));
    assert_eq!(failing(&s), ["Turn"]);
    assert_eq!(shown(&s)[0].1, [0, 0, 0, 20_000, 20_000, 10_000], "A stands where it was made");
}

/// The step belongs to the assembly the part is in, not to the part being worked in: deleting that
/// one does not bring the removed part back. A refused Remove leaves the part being worked in active.
#[test]
fn a_remove_belongs_to_the_assembly_of_the_part() {
    let mut s = three_parts();
    run(&mut s, "component.activate", json!({"component": "A"}));
    let (a, b) = (s.active_component, placement(&s, "B"));
    let remove = run(&mut s, "solid.remove", json!({"occurrences": [b]}))["feature"].as_u64().unwrap();
    assert_eq!((s.active_component, s.doc.feature(remove).unwrap().component), (a, 0));
    let own = placement(&s, "A");
    let refused = s.execute("solid.remove", &json!({"occurrences": [own], "keep_removed": true}));
    assert!(refused.is_err() && s.active_component == a, "{refused:?}");
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.delete", json!({"component": "A"}));
    assert_eq!(shown_names(&s), ["Cbody"]);
}

/// A step that takes out a body along with a placement is the design's when the body is in another
/// part: deleting the part being worked in leaves both out. In one assembly, it is the assembly's.
#[test]
fn a_remove_of_a_body_and_a_part_belongs_to_what_holds_both() {
    let mut s = three_parts();
    run(&mut s, "component.activate", json!({"component": "A"}));
    let b = placement(&s, "B");
    let remove = run(&mut s, "solid.remove", json!({"occurrences": [b], "bodies": ["Cbody"]}))["feature"].as_u64().unwrap();
    assert_eq!(s.doc.feature(remove).unwrap().component, 0);
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.delete", json!({"component": "A"}));
    assert_eq!((shown_names(&s), failing(&s)), (vec![], vec![]));

    let mut s = three_parts();
    let unit = run(&mut s, "component.create", json!({"name": "Unit"}))["component"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, 50, 0], "body_name": "Ubody"}));
    run(&mut s, "component.create", json!({"name": "P", "parent": unit}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, 80, 0], "body_name": "Pbody"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let p = placement(&s, "P");
    let remove = run(&mut s, "solid.remove", json!({"occurrences": [p], "bodies": ["Ubody"]}))["feature"].as_u64().unwrap();
    assert_eq!(s.doc.feature(remove).unwrap().component, unit);
}

/// An assembly holding a removed part is copied and extracted to its own design without that part,
/// and extracting it leaves no Remove of placements that are not here any more.
#[test]
fn a_copied_or_extracted_assembly_leaves_the_removed_part_out() {
    let dir = std::env::temp_dir().join(format!("solidcraft-remove-extract-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // The Remove is the assembly's own step, or the design's when it takes out a part elsewhere too.
    for also_outside in [false, true] {
        let mut s = three_parts();
        let unit = run(&mut s, "component.create", json!({"name": "Unit"}))["component"].as_u64().unwrap();
        for (name, y) in [("P", 50), ("Q", 80)] {
            run(&mut s, "component.create", json!({"name": name, "parent": unit}));
            run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, y, 0], "body_name": format!("{name}body")}));
        }
        run(&mut s, "component.activate", json!({"component": "root"}));
        let mut out = vec![placement(&s, "Q")];
        if also_outside {
            out.push(placement(&s, "B"));
        }
        let remove = run(&mut s, "solid.remove", json!({"occurrences": out}))["feature"].as_u64().unwrap();
        assert_eq!(s.doc.feature(remove).unwrap().component, if also_outside { 0 } else { unit });
        let before = shown(&s).len();

        run(&mut s, "component.paste_new", json!({"component": "Unit", "translate": [0, 200, 0]}));
        assert!(failing(&s).is_empty(), "{:?}", failing(&s));
        assert_eq!(shown(&s).len(), before + 1, "outside {also_outside}: the copy has P alone: {:?}", shown_names(&s));
        run(&mut s, "edit.undo", json!({}));

        let file = dir.join(format!("unit-{also_outside}.solidcraft")).to_string_lossy().to_string();
        run(&mut s, "component.extract", json!({"component": unit, "path": file}));
        assert!(failing(&s).is_empty(), "{:?}", failing(&s));
        assert_eq!(shown(&s).len(), before, "{:?}", shown_names(&s));
        for f in &s.doc.features {
            if let FeatureKind::Remove { occurrences, .. } = &f.kind {
                assert!(occurrences.iter().all(|id| s.doc.occurrences.iter().any(|o| o.id == *id)), "{}: {occurrences:?}", f.name);
            }
        }
        let mut part = Session::default();
        run(&mut part, "doc.open", json!({"path": file}));
        assert_eq!((shown(&part).len(), failing(&part).len()), (1, 0), "P alone: {:?}", shown_names(&part));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A design with a removed part opens with its saved model, not evaluated again: what was built on
/// the part is fingerprinted as it is built, with the part still standing.
#[test]
fn a_design_with_a_removed_part_keeps_its_saved_model() {
    for (label, steps) in uses_of_the_parts() {
        let mut s = three_parts();
        run_all(&mut s, &steps);
        remove_part(&mut s, "B");
        assert!(s.model.is_current(&s.doc), "{label}");
        let saved = s.model.saved(&s.doc).unwrap_or_else(|| panic!("{label}: no saved model"));
        let whole = solidcraft_doc::Model::adopt_whole(&s.doc, &saved).unwrap_or_else(|e| panic!("{label}: {e}"));
        assert!(whole.is_current(&s.doc), "{label}");
    }
}

/// While an earlier sketch is edited, a part removed after it stays out of the view, as a body
/// removed after it does.
#[test]
fn a_part_removed_later_stays_out_of_the_view_while_a_sketch_is_edited() {
    let mut s = three_parts();
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": "30 mm", "name": "Edited"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [5, 5]}));
    run(&mut s, "sketch.finish", json!({}));
    remove_part(&mut s, "B");
    run(&mut s, "timeline.roll_to", json!({"feature": "Edited"}));
    run(&mut s, "sketch.edit", json!({"sketch": "Edited"}));
    assert!(s.model.state().body("Bbody").is_some());
    let later: Vec<bool> = ["Abody", "Bbody", "Cbody"].iter().map(|name| s.body_removed_later(name)).collect();
    assert_eq!(later, [false, true, false]);
}

/// Of a part placed twice, only the placement the edited sketch is on stays in view when it is taken
/// out later; the other one is out, though it shows the same body.
#[test]
fn the_other_placement_of_a_sketched_part_stays_out_when_removed_later() {
    // On the first placement or the second, with the face's edges projected (the default) or not.
    for (y, projects) in [(0, true), (0, false), (60, true), (60, false)] {
        let mut s = three_parts();
        s.auto_project = projects;
        run(&mut s, "occurrence.copy", json!({"component": "B", "translate": [0, 60, 0]}));
        let at = |s: &Session, y: i64| shown(s).into_iter().find(|(_, at, _)| at[0] == 40_000 && at[1] == y).unwrap().0;
        let (first, second) = (at(&s, 0), at(&s, 60_000));
        let b = s.doc.components.iter().find(|c| c.name == "B").unwrap().id;
        let both: Vec<u64> = s.doc.occurrences.iter().filter(|o| o.component == b).map(|o| o.id).collect();
        run(&mut s, "sketch.create", json!({"plane": {"face": [50, 10 + y, 10]}, "name": "OnB"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 3}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.remove", json!({"occurrences": both}));
        run(&mut s, "timeline.roll_to", json!({"feature": "OnB"}));
        run(&mut s, "sketch.edit", json!({"sketch": "OnB"}));
        let out = (s.body_removed_later(&first), s.body_removed_later(&second));
        assert_eq!(out, (y != 0, y == 0), "on the one at {y}, projected {projects}: {first}, {second}");
    }
}

/// `with_failing` takes what a delete would leave failing with it, and what fails without that, in
/// one undo step. Its dry run and its delete name the same features, each with its id.
#[test]
fn a_delete_with_what_fails_leaves_nothing_failing() {
    let made_of_b = ["join", "fillet", "shell", "hole", "sketch on its face", "plane on its face", "scale about the centre"];
    for (label, steps) in uses_of_the_parts() {
        if !made_of_b.contains(&label) {
            continue;
        }
        let mut s = three_parts();
        run_all(&mut s, &steps);
        if label == "sketch on its face" {
            // On the boss's top edge, so it fails only once the boss is gone.
            let (_, b, _) = shown(&s).into_iter().find(|(name, ..)| name == "Boss").unwrap();
            let mm = |v: i64| v as f64 / 1000.0;
            let rim = [mm(b[3]), mm(b[1] + b[4]) / 2.0, mm(b[5])];
            run(&mut s, "solid.fillet", json!({"edges": [rim], "radius": 1, "name": "BossRound"}));
        }
        let (before, undo) = (shown(&s), s.undo.len());
        let ask = json!({"components": ["B"], "with_failing": true});
        let mut dry = ask.clone();
        dry["dry_run"] = json!(true);
        let dry = run(&mut s, "selection.delete", dry);
        assert_eq!(shown(&s), before, "{label}: a dry run changes nothing");
        let names: Vec<(u64, String)> = s.doc.features.iter().map(|f| (f.id, f.name.clone())).collect();
        let done = run(&mut s, "selection.delete", ask);
        assert_eq!((&dry["deleted"], &dry["deleted_features"]), (&done["deleted"], &done["deleted_features"]), "{label}");
        assert_eq!((&done["would_fail"], done.get("would_fail_features")), (&json!([]), None), "{label}: {done}");
        assert!(failing(&s).is_empty(), "{label}: {:?}", failing(&s));
        let gone: Vec<_> = names.into_iter().filter(|(id, _)| s.doc.feature(*id).is_none()).collect();
        assert!(gone.len() > 1, "{label}: more than B's box went");
        assert_eq!(done["deleted_features"], json!(gone.iter().map(|(id, _)| id).collect::<Vec<_>>()), "{label}");
        assert_eq!(done["deleted"], json!(gone.iter().map(|(_, name)| name).collect::<Vec<_>>()), "{label}");
        assert_eq!(s.undo.len(), undo + 1, "{label}: one undo step");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(shown(&s), before, "{label}: undone");
    }
}

/// Without `with_failing`, a delete names what would fail with ids that go with the names, and
/// changes nothing it wasn't asked for.
#[test]
fn a_delete_names_what_fails_with_its_ids() {
    let mut s = three_parts();
    run_all(&mut s, &rectangle(5, 15));
    let hole = run(&mut s, "solid.hole", json!({"position": [50, 10, 10], "diameter": 5, "depth": 5, "name": "Bore"}))["feature"].clone();
    let r = run(&mut s, "selection.delete", json!({"components": ["B"]}));
    assert_eq!((&r["would_fail"], &r["would_fail_features"]), (&json!(["Bore"]), &json!([hole])), "{r}");
    assert!(r["deleted_bodies"].as_array().unwrap().contains(&json!("Bbody")), "{r}");
    assert_eq!(failing(&s), ["Bore"]);
}

/// A joint on a face that goes is named as one that would stop working; `with_failing` deletes it.
#[test]
fn a_joint_that_loses_its_face_goes_with_what_fails() {
    for with_failing in [false, true] {
        let mut s = three_parts();
        let made_b = s.doc.features.iter().find(|f| f.body_names.iter().any(|n| n == "Bbody")).unwrap().id;
        let joint = run(&mut s, "joint.create", json!({"type": "rigid", "name": "Glue", "a": {"face": [20, 10, 5]}, "b": {"face": [40, 10, 5]}}));
        let joint = joint["joint"].clone();
        let r = run(&mut s, "selection.delete", json!({"items": [{"type": "feature", "id": made_b}], "with_failing": with_failing}));
        if with_failing {
            assert_eq!(r["deleted_joints"], json!([joint]), "{r}");
            assert!(r["would_fail_joints"].is_null() || r["would_fail_joints"] == json!([]), "{r}");
        } else {
            assert_eq!(r["would_fail_joints"], json!(["Glue"]), "{r}");
        }
        assert_eq!(s.doc.assembly.joints.is_empty(), with_failing);
    }
}

/// Timeline folders go with what is in them, in the same step. A list that isn't one of folder ids
/// is refused, and nothing is deleted.
#[test]
fn a_delete_takes_timeline_folders_and_refuses_a_bad_list() {
    let mut s = three_parts();
    run_all(&mut s, &rectangle(5, 15));
    let sketch = s.doc.features.last().unwrap().id;
    let folder = run(&mut s, "timeline.group", json!({"name": "Work", "features": [sketch]}))["group"].clone();
    let (features, undo) = (s.doc.features.len(), s.undo.len());
    let items = json!([{"type": "feature", "id": sketch}]);
    let long: Vec<u64> = (0..10_001).collect();
    for bad in [json!("Work"), json!([{"id": 1}]), json!([-1]), json!(long)] {
        assert!(s.execute("selection.delete", &json!({"items": items, "groups": bad})).is_err());
        assert_eq!((s.doc.features.len(), s.doc.timeline_groups.len(), s.undo.len()), (features, 1, undo));
    }
    run(&mut s, "selection.delete", json!({"items": items, "groups": [folder]}));
    assert_eq!((s.doc.features.len(), s.doc.timeline_groups.len(), s.undo.len()), (features - 1, 0, undo + 1));
}

/// A Delete Face the neighbours can't close names the feature of the face in the way, for a front
/// end to show, beside the words it always had.
#[test]
fn a_refused_delete_face_says_which_face_is_in_the_way() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 10, "height": 20, "name": "Pin", "body_name": "Pin"}));
    let refused = s.execute("face.delete", &json!({"faces": [[0, 0, 20]]})).expect_err("a pin's end can't be closed");
    let faces = refused.refused_faces().unwrap_or_else(|| panic!("no face in {refused}"));
    assert_eq!((faces.body.as_str(), faces.head), ("Pin", solidcraft_doc::RefusedHead::DeleteFace));
    assert_eq!(faces.groups[0].faces[0].feature.as_deref(), Some("Pin"));
    assert!(refused.to_string().contains("Delete Face"), "{refused}");
}
