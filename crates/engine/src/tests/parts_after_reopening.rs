//! A design that was saved and opened is edited as in the session that made it. Bodies given to a
//! component fell out of it at the first edit after opening (#41612): what gives a body to
//! another component leaves its shape as it is, so the model taken from the file did not say it.

use solidcraft_derive::json;

use super::run;
use crate::*;

/// Every body as the user sees it: its name, whose it is, its volume and where it stands; and what
/// the features say.
fn seen(s: &Session) -> Vec<String> {
    let owner = |b: &solidcraft_doc::ModelBody| {
        let id = s.doc.model_body_component(b);
        s.doc.components.iter().find(|c| c.id == id).map_or_else(|| "the design".to_string(), |c| c.name.clone())
    };
    let mm = |v: f64| (v * 1e3).round() / 1e3 + 0.0;
    let state = s.model.state();
    let mut seen: Vec<String> = state.bodies.iter().map(|b| format!("{} is in {}", b.name, owner(b))).collect();
    seen.extend(s.world_state().unwrap().bodies.iter().map(|b| {
        let m = solidcraft_kernel::measure(&b.body).unwrap();
        let (min, max) = (m.bbox.min, m.bbox.max);
        let at = [min.x, min.y, min.z, max.x, max.y, max.z].map(mm);
        format!("{}: {} mm3 at {at:?}", b.name, mm(m.volume))
    }));
    seen.sort();
    seen.extend(s.model.results.iter().map(|r| format!("{}: {:?} {:?}", r.name, r.error, r.warning)));
    seen
}

type Step = (&'static str, Value);

fn made(steps: &[Step]) -> Session {
    let mut s = Session::default();
    for (command, params) in steps {
        run(&mut s, command, params.clone());
    }
    s
}

fn saved_and_opened(s: &mut Session, path: &std::path::Path) -> Session {
    run(s, "file.save", json!({"path": path, "overwrite": true}));
    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": path}));
    opened
}

/// Makes `steps`, then each of `edits` on its own: right away, and after the design was saved and
/// opened. Both give the same model, which the next save keeps and Compute All builds too. Gives
/// what each edit left.
fn edited_alike(steps: &[Step], edits: &[Step]) -> Vec<Vec<String>> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("design.sc");
    let mut left = Vec::new();
    for (command, params) in edits {
        let what = format!("{command} {params}");
        let mut session = made(steps);
        let mut opened = saved_and_opened(&mut session, &path);
        assert_eq!(seen(&opened), seen(&session), "opened, before {what}");
        // Not the session that was saved: nothing it was asked since the last step counts here.
        let mut session = made(steps);
        run(&mut session, command, params.clone());
        run(&mut opened, command, params.clone());
        let want = seen(&session);
        assert_eq!(seen(&opened), want, "{what}, after opening");
        let again = saved_and_opened(&mut opened, &path);
        assert_eq!(seen(&again), want, "{what}, saved and opened again");
        run(&mut opened, "timeline.compute_all", json!({}));
        assert_eq!(seen(&opened), want, "{what}, all computed");
        left.push(want);
    }
    left
}

fn block(name: &str, x: f64, height: &str) -> Step {
    let feature = format!("{name} box");
    let params = json!({"length": 10, "width": 10, "height": height, "corner": [x, 0, 0], "body_name": name, "operation": "new", "name": feature});
    ("solid.box", params)
}

/// `Base`, `h` high, `Lid` with a round, `Knob`, and `Bar` cut in two (`Bar` and `Bar (1)`).
fn blocks() -> Vec<Step> {
    vec![
        ("parameters.add", json!({"name": "h", "expression": "10 mm"})),
        block("Base", 0.0, "h"),
        block("Lid", 20.0, "10 mm"),
        block("Knob", 40.0, "10 mm"),
        ("solid.fillet", json!({"edges": [[20, 0, 5]], "radius": 2, "name": "Round"})),
        ("solid.box", json!({"length": 30, "width": 10, "height": 10, "corner": [60, 0, 0], "body_name": "Bar", "operation": "new"})),
        (
            "solid.box",
            json!({"length": 5, "width": 10, "height": 20, "corner": [70, 0, -1], "operation": "cut", "targets": ["Bar"], "name": "Notch"}),
        ),
    ]
}

/// A parameter, a size and a feature suppressed: each before the bodies got their component.
fn edits() -> [Step; 5] {
    [
        ("parameters.change", json!({"name": "h", "expression": "30 mm"})),
        ("timeline.edit", json!({"feature": "Base box", "set": {"height": "30 mm"}})),
        ("timeline.edit", json!({"feature": "Notch", "set": {"length": "6 mm"}})),
        ("timeline.suppress", json!({"feature": "Base box", "suppressed": true})),
        ("timeline.suppress", json!({"feature": "Round", "suppressed": true})),
    ]
}

fn assert_seen(left: &[Vec<String>], want: &[&str]) {
    for seen in left {
        for line in want {
            assert!(seen.iter().any(|l| l.starts_with(line)), "{line} not in {seen:#?}");
        }
    }
}

/// New Component from Bodies, one of the parts moved: the others stay parts, where they were.
#[test]
fn parts_made_from_bodies_stay_parts_when_a_reopened_design_is_edited() {
    let mut steps = blocks();
    steps.push(("component.from_bodies", json!({"bodies": ["Base", "Lid", "Knob"]})));
    steps.push(("occurrence.move", json!({"occurrence": "Lid:1", "translate": [0, 0, 100]})));
    let left = edited_alike(&steps, &edits());
    let want = ["Lid is in Lid", "Knob is in Knob", "Bar is in the design", "Knob: 1000 mm3 at [40.0, 0.0, 0.0, 50.0, 10.0, 10.0]"];
    assert_seen(&left, &want);
    for seen in &left {
        assert!(seen.iter().any(|l| l.starts_with("Lid: ") && l.ends_with("at [20.0, 0.0, 100.0, 30.0, 10.0, 110.0]")), "{seen:#?}");
    }
}

/// Move to Component: into one that stands where the design does, on from there into another, into
/// one moved and turned, and one piece of a body cut in two.
#[test]
fn bodies_moved_to_a_component_stay_there_when_a_reopened_design_is_edited() {
    let mut steps = blocks();
    for name in ["Plain", "Next", "Turned"] {
        steps.push(("component.create", json!({"name": name, "grounded": false})));
        steps.push(("component.activate", json!({"component": 0})));
    }
    let turned = json!({"occurrence": "Turned:1", "translate": [0, 50, 0], "axis": [0, 0, 1], "angle": "30 deg"});
    steps.extend([
        ("occurrence.move", turned),
        ("component.move_bodies", json!({"bodies": ["Lid", "Bar"], "component": "Plain"})),
        ("component.move_bodies", json!({"bodies": ["Lid"], "component": "Next"})),
        ("component.move_bodies", json!({"bodies": ["Knob"], "component": "Turned"})),
        ("material.assign", json!({"bodies": ["Bar"], "material": "Steel"})),
    ]);
    let want = ["Lid is in Next", "Bar is in Plain", "Bar (1) is in the design", "Knob is in Turned"];
    assert_seen(&edited_alike(&steps, &edits()), &want);
}

/// The same edit with and without saving and opening in between gives the same model, whatever
/// kinds of feature stand after it.
#[test]
fn an_edit_after_reopening_gives_the_model_it_gives_without() {
    let tool = |name: &str, x: i32, width: i32| -> Step {
        ("solid.box", json!({"length": width, "width": 10, "height": 20, "corner": [x, 5, 0], "body_name": name, "operation": "new"}))
    };
    let steps = [
        ("parameters.add", json!({"name": "h", "expression": "10 mm"})),
        ("solid.box", json!({"length": 10, "width": 10, "height": "h", "corner": [200, 200, 0], "body_name": "Far", "name": "Far box"})),
        ("solid.box", json!({"length": 40, "width": 10, "height": 10, "body_name": "Bar", "operation": "new"})),
        tool("Kept", 20, 5),
        tool("Used", 30, 2),
        ("solid.combine", json!({"target": "Bar", "tools": ["Kept"], "operation": "cut", "keep_tools": true})),
        ("solid.combine", json!({"target": "Bar", "tools": ["Used"], "operation": "join"})),
        ("solid.mirror", json!({"bodies": ["Bar"], "plane": {"origin": [-10, 0, 0], "normal": [1, 0, 0]}})),
        ("solid.split_body", json!({"body": "Bar", "plane": {"origin": [10, 0, 0], "normal": [1, 0, 0]}})),
        ("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 90, 0], "body_name": "Post", "operation": "new"})),
        ("solid.pattern.rectangular", json!({"bodies": ["Post"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20})),
        ("solid.move", json!({"bodies": ["Post"], "translate": [0, 0, 0]})),
        ("solid.split_face", json!({"faces": [[5, 95, 10]], "plane": {"origin": [5, 90, 0], "normal": [1, 0, 0]}})),
        ("solid.cylinder", json!({"radius": 3, "height": 10, "base": [100, 0, 0], "body_name": "Rod", "operation": "new"})),
        ("solid.thread", json!({"face": [103, 0, 5], "designation": "M6", "length": 5, "from": [103, 0, 0]})),
        ("sketch.create", json!({"plane": "XZ", "name": "Ring"})),
        ("sketch.rectangle.two_point", json!({"p0": [120, 0], "p1": [130, 5]})),
        ("sketch.finish", json!({})),
        ("surface.revolve", json!({"sketch": "Ring", "axis": "y", "angle": "360 deg", "body_name": "Donut"})),
        ("surface.stitch", json!({"bodies": ["Donut"]})),
        ("component.from_bodies", json!({"bodies": ["Donut", "Rod", "Post (2)", "Kept"]})),
        ("solid.fillet", json!({"edges": [[20, 90, 5]], "radius": 1})),
        ("solid.bounding_solid", json!({"component": "Rod", "body_name": "Envelope"})),
    ];
    let edits = [
        ("parameters.change", json!({"name": "h", "expression": "25 mm"})),
        ("timeline.suppress", json!({"feature": "Far box", "suppressed": true})),
    ];
    assert_seen(&edited_alike(&steps, &edits), &["Donut is in Donut", "Rod is in Rod", "Post (2) is in Post (2)", "Kept is in Kept"]);
}
