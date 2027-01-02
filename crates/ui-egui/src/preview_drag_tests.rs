//! Completed distances must reach the viewport before a continuously moving pointer stops.
use super::*;
use serde_json::json;

fn colors() -> Colors {
    Colors {
        body: [1, 1, 1, 255],
        added: [2, 2, 2, 255],
        new_body: [2, 2, 2, 255],
        removed: [3, 3, 3, 100],
        lost: [5, 5, 5, 100],
        selected: [7, 7, 7, 255],
        mirrored: [6, 6, 6, 100],
        edge: [0, 0, 0, 255],
        ghost: true,
        tint_new: true,
        cut_tint: true,
        replaced_ghost: true,
        glass_new: false,
        style: 0,
        wire_edge: [0, 0, 0, 255],
        hidden_edge: [0, 0, 0, 255],
        origin: Vec3::ZERO,
    }
}

fn fixture() -> Session {
    let mut s = solidcraft_engine_app::session_new(solidcraft_engine::doc::Document::new("Preview drag"));
    s.execute("sketch.create", &json!({"plane":"XY", "name":"Profile"})).unwrap();
    s.execute("sketch.rectangle.two_point", &json!({"p0":[0,0], "p1":[10,10]})).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    s
}

fn extrude(distance: i32) -> Vec<(String, Value)> {
    vec![("solid.extrude".into(), json!({"sketch":"Profile", "distance":distance, "operation":"new"}))]
}

fn check_drag(s: &Session, commands: impl Fn(i32) -> Vec<(String, Value)>, base_z: f64) {
    let original = serde_json::to_value(&*s.doc).unwrap();
    let undo = s.undo.len();
    let mut pv = PreviewState::default();
    for (finished, wanted) in [(10, 20), (20, 30), (30, 30)] {
        let old = commands(finished);
        let new = commands(wanted);
        let old_key = job_key(&old, s.revision, colors());
        let key = job_key(&new, s.revision, colors());
        let (tx, rx) = std::sync::mpsc::channel();
        pv.running = Some((old_key, rx));
        pv.running_tool = as_new_body(&old).is_some();
        pv.running_stream_key = stream_key(&old, s.revision, colors());
        let built = compute_tool(s, &old, colors()).unwrap();
        tx.send(WorkerResult::settled(Ok(built))).unwrap();
        pv.poll(key, stream_key(&new, s.revision, colors()));
        assert!(pv.active && pv.error.is_none(), "completed geometry must show during the drag: {:?}", pv.error);
        assert!((pv.bounds.max.z - base_z - f64::from(finished)).abs() < 1e-8);
        assert_eq!(pv.shown_key, Some(old_key));
        assert_eq!(pv.shown_key == Some(key), finished == wanted, "only the final distance satisfies the latest request");
        assert!(pv.running.is_none());
    }
    assert_eq!(serde_json::to_value(&*s.doc).unwrap(), original);
    assert_eq!(s.undo.len(), undo);
}

#[test]
fn new_body_extrude_keeps_moving_during_a_drag() {
    check_drag(&fixture(), extrude, 0.0);
}

#[test]
fn edited_new_body_extrude_keeps_moving_during_a_drag() {
    let mut s = fixture();
    let feature = s.execute("solid.extrude", &extrude(5)[0].1).unwrap()["feature"].as_u64().unwrap();
    check_drag(
        &s,
        |distance| vec![("timeline.redefine".into(), json!({"feature":feature,"command":"solid.extrude","params":extrude(distance)[0].1}))],
        0.0,
    );
}

#[test]
fn face_offset_keeps_moving_during_a_drag() {
    let mut s = solidcraft_engine_app::session_new(solidcraft_engine::doc::Document::new("Face offset drag"));
    s.execute("solid.box", &json!({"length":10,"width":10,"height":10})).unwrap();
    check_drag(&s, |distance| vec![("solid.offset_face".into(), json!({"faces":[[5,5,10]],"distance":distance}))], 10.0);
}

#[test]
fn join_tool_keeps_moving_without_waiting_for_its_boolean() {
    let mut s = fixture();
    s.execute("solid.box", &json!({"length":10,"width":10,"height":5})).unwrap();
    check_drag(&s, |distance| vec![("solid.extrude".into(), json!({"sketch":"Profile","distance":distance,"operation":"join"}))], 0.0);
}

#[test]
fn distance_stream_keeps_feature_selection_and_extent_context() {
    let old = extrude(10);
    let key = stream_key(&old, 7, colors());
    assert!(key.is_some());
    assert_eq!(key, stream_key(&extrude(20), 7, colors()));
    assert_ne!(key, stream_key(&old, 8, colors()));
    let mut recolored = colors();
    recolored.added = [40, 50, 60, 255];
    assert_ne!(key, stream_key(&old, 7, recolored));
    for (field, value) in [
        ("sketch", json!("Other")),
        ("profiles", json!([1])),
        ("face", json!([0, 0, 5])),
        ("operation", json!("cut")),
        ("direction", json!("negative")),
        ("distance2", json!(5)),
        ("to", json!([0, 0, 50])),
        ("taper", json!(5)),
        ("start_offset", json!(3)),
        ("participants", json!(["Other"])),
    ] {
        let mut changed = old.clone();
        changed[0].1[field] = value;
        assert_ne!(key, stream_key(&changed, 7, colors()), "changed {field} cannot reuse the old result");
    }
    for field in ["distance2", "to_offset"] {
        let mut from = old.clone();
        from[0].1[field] = json!(5);
        let mut to = from.clone();
        to[0].1[field] = json!(9);
        assert_eq!(stream_key(&from, 7, colors()), stream_key(&to, 7, colors()));
    }
    let edit =
        |feature, distance| vec![("timeline.redefine".into(), json!({"feature":feature,"command":"solid.extrude","params":extrude(distance)[0].1}))];
    assert_eq!(stream_key(&edit(2, 10), 7, colors()), stream_key(&edit(2, 20), 7, colors()));
    assert_ne!(stream_key(&edit(2, 10), 7, colors()), stream_key(&edit(3, 20), 7, colors()));
    assert_ne!(key, stream_key(&edit(2, 10), 7, colors()));
    let offset = |distance| vec![("solid.offset_face".into(), json!({"faces":[[5,5,10]],"distance":distance}))];
    assert!(stream_key(&offset(1), 7, colors()).is_some());
    assert_eq!(stream_key(&offset(1), 7, colors()), stream_key(&offset(5), 7, colors()));
    assert!(stream_key(&[], 7, colors()).is_none());
    let fillet = |radius| vec![("solid.fillet".into(), json!({"edges":[[5,0,10]],"radius":radius}))];
    assert_eq!(stream_key(&fillet(1), 7, colors()), stream_key(&fillet(2), 7, colors()));
    let other_edge = vec![("solid.fillet".into(), json!({"edges":[[0,5,10]],"radius":1}))];
    assert_ne!(stream_key(&fillet(1), 7, colors()), stream_key(&other_edge, 7, colors()), "other edges are another setup");
    assert!(stream_key(&[("solid.combine".into(), json!({"target":"A","tools":["B"]}))], 7, colors()).is_none());
    // The one size of a Shell, a Dome and a Bounding Solid streams while its arrow is pulled, in
    // Edit Feature too, and with the parameter it names set first; what they are made of does not.
    let wall = |thickness, direction| vec![("solid.shell".into(), json!({"faces":[[5,5,10]],"thickness":thickness,"direction":direction}))];
    assert!(stream_key(&wall(1, "inside"), 7, colors()).is_some());
    assert_eq!(stream_key(&wall(1, "inside"), 7, colors()), stream_key(&wall(2, "inside"), 7, colors()));
    assert_ne!(stream_key(&wall(1, "inside"), 7, colors()), stream_key(&wall(1, "both"), 7, colors()));
    for (command, size) in [("solid.dome", "height"), ("solid.bounding_solid", "margin")] {
        let edit = |v| vec![("timeline.redefine".into(), json!({"feature": 4, "command": command, "params": {size: v}}))];
        assert!(stream_key(&edit(1), 7, colors()).is_some(), "{command}");
        assert_eq!(stream_key(&edit(1), 7, colors()), stream_key(&edit(2), 7, colors()), "{command}");
    }
    let named = |value| {
        let mut cmds = wall(1, "inside");
        cmds.insert(0, ("parameters.change".into(), json!({"name": "wall", "expression": value})));
        cmds
    };
    assert!(stream_key(&named("1 mm"), 7, colors()).is_some());
    assert_eq!(stream_key(&named("1 mm"), 7, colors()), stream_key(&named("2 mm"), 7, colors()));
    assert!(stream_key(&named("1 mm")[..1], 7, colors()).is_none(), "a parameter on its own doesn't stream");
    let draft = |angle| vec![("solid.draft".into(), json!({"faces":[[5,0,5]],"neutral":"XY","angle":angle}))];
    assert!(stream_key(&draft(1), 7, colors()).is_some(), "a Draft angle streams");
    assert_eq!(stream_key(&draft(1), 7, colors()), stream_key(&draft(15), 7, colors()), "a typed-over angle is dropped, not waited for");
    for (field, value) in [("faces", json!([[0, 5, 5]])), ("neutral", json!("XZ")), ("pull", json!([0, 0, -1]))] {
        let mut changed = draft(1);
        changed[0].1[field] = value;
        assert_ne!(stream_key(&draft(1), 7, colors()), stream_key(&changed, 7, colors()), "changed {field} is another setup");
    }
    // Renamed in Edit Feature, the redefine is followed by a rename: the angle still streams,
    // and another name is another setup.
    let renamed = |angle, name| {
        vec![
            ("timeline.redefine".into(), json!({"feature": 4, "command": "solid.draft", "params": {"faces":[[5,0,5]],"neutral":"XY","angle":angle}})),
            ("timeline.rename".into(), json!({"feature": 4, "name": name})),
        ]
    };
    assert!(stream_key(&renamed(1, "Taper"), 7, colors()).is_some(), "a renamed Draft's angle streams");
    assert_eq!(stream_key(&renamed(1, "Taper"), 7, colors()), stream_key(&renamed(15, "Taper"), 7, colors()));
    assert_ne!(stream_key(&renamed(1, "Taper"), 7, colors()), stream_key(&renamed(1, "Taper2"), 7, colors()), "another name is another setup");
    assert!(stream_key(&renamed(1, "Taper")[1..], 7, colors()).is_none(), "a rename on its own doesn't stream");
    let mut mixed = old;
    mixed.push(("select.clear".into(), json!({})));
    assert!(stream_key(&mixed, 7, colors()).is_none());
}

#[test]
fn distance_results_reject_other_setups_and_obsolete_errors() {
    let s = fixture();
    let old = extrude(10);
    let current = extrude(20);
    for (revision, failed) in [(s.revision + 1, false), (s.revision, true)] {
        let mut built = compute_tool(&s, &old, colors()).unwrap();
        if failed {
            built.error = Some("old distance failed".into());
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let mut pv = PreviewState {
            running: Some((job_key(&old, s.revision, colors()), rx)),
            running_stream_key: stream_key(&old, s.revision, colors()),
            ..Default::default()
        };
        tx.send(WorkerResult::settled(Ok(built))).unwrap();
        pv.poll(job_key(&current, revision, colors()), stream_key(&current, revision, colors()));
        assert!(!pv.active && pv.error.is_none() && pv.shown_key.is_none());
    }
    let mut join = current.clone();
    join[0].1["operation"] = json!("join");
    assert!(as_new_body(&join).is_some());
    assert!(stream_key(&join, s.revision, colors()).is_none(), "tool previews retain their upstream streaming path");
}

/// A fillet's radius dragged (or typed): each finished preview shows while the next radius
/// computes, as a distance does; before, every one was dropped until the radius held still.
#[test]
fn fillet_preview_keeps_moving_while_its_radius_changes() {
    let mut s = solidcraft_engine_app::session_new(solidcraft_engine::doc::Document::new("Fillet drag"));
    s.execute("solid.box", &json!({"length":10,"width":10,"height":10})).unwrap();
    let fillet = |radius: i32| vec![("solid.fillet".into(), json!({"edges":[[5,0,10]],"radius":f64::from(radius) / 4.0}))];
    let mut pv = PreviewState::default();
    for (finished, wanted) in [(4, 6), (6, 8), (8, 8)] {
        let (old, new) = (fillet(finished), fillet(wanted));
        let old_key = job_key(&old, s.revision, colors());
        let key = job_key(&new, s.revision, colors());
        let (tx, rx) = std::sync::mpsc::channel();
        pv.running = Some((old_key, rx));
        pv.running_tool = false;
        pv.running_stream_key = stream_key(&old, s.revision, colors());
        tx.send(WorkerResult::settled(compute(&s, &old, colors()))).unwrap();
        pv.poll(key, stream_key(&new, s.revision, colors()));
        assert!(pv.active && pv.error.is_none(), "the finished radius shows during the drag: {:?}", pv.error);
        assert_eq!(pv.shown_key, Some(old_key));
        assert!(pv.running.is_none());
    }
}

/// A coil's pitch dragged (#34540): each finished coil shows while the next pitch computes, as a
/// distance does; before, every one was dropped until the slider held still. Its height above
/// the base grows by `revolutions` times the pitch step, so the shown coil is the finished one.
#[test]
fn coil_preview_keeps_moving_while_its_pitch_changes() {
    let s = solidcraft_engine_app::session_new(solidcraft_engine::doc::Document::new("Coil drag"));
    let coil = |pitch: i32| vec![("solid.coil".into(), json!({"diameter":40,"revolutions":2,"pitch":pitch,"section_size":3}))];
    let mut pv = PreviewState::default();
    let mut tops = Vec::new();
    for (finished, wanted) in [(8, 9), (9, 10), (10, 10)] {
        let (old, new) = (coil(finished), coil(wanted));
        let old_key = job_key(&old, s.revision, colors());
        let key = job_key(&new, s.revision, colors());
        assert!(stream_key(&old, s.revision, colors()).is_some(), "a coil's pitch streams");
        let (tx, rx) = std::sync::mpsc::channel();
        pv.running = Some((old_key, rx));
        pv.running_tool = false;
        pv.running_stream_key = stream_key(&old, s.revision, colors());
        tx.send(WorkerResult::settled(compute(&s, &old, colors()))).unwrap();
        pv.poll(key, stream_key(&new, s.revision, colors()));
        assert!(pv.active && pv.error.is_none(), "the finished pitch shows during the drag: {:?}", pv.error);
        assert_eq!(pv.shown_key, Some(old_key));
        assert_eq!(pv.shown_key == Some(key), finished == wanted, "only the final pitch satisfies the latest request");
        assert!(pv.running.is_none());
        tops.push(pv.bounds.max.z);
    }
    // Two turns: one more mm of pitch lifts the helix's end by 2 mm. The top is read off the
    // drawn mesh's end cap, whose tilt follows the pitch, so within a quarter mm.
    assert!(tops.windows(2).all(|w| (w[1] - w[0] - 2.0).abs() < 0.25), "{tops:?}");
    let base = coil(8);
    for (field, value) in
        [("axis", json!("X")), ("section", json!("square")), ("clockwise", json!(true)), ("base", json!([5, 0, 0])), ("operation", json!("new"))]
    {
        let mut changed = base.clone();
        changed[0].1[field] = value;
        assert_ne!(stream_key(&base, 7, colors()), stream_key(&changed, 7, colors()), "changed {field} is another setup");
    }
    for (command, field, from, to) in [
        ("solid.box", "height", 10, 20),
        ("solid.cylinder", "diameter", 4, 6),
        ("solid.cone", "top_radius", 1, 2),
        ("solid.sphere", "radius", 3, 5),
        ("solid.torus", "minor", 1, 2),
        ("solid.wedge", "length", 10, 12),
    ] {
        let at = |v: i32| vec![(command.to_string(), json!({ field: v }))];
        assert!(stream_key(&at(from), 7, colors()).is_some(), "{command} {field} streams");
        assert_eq!(stream_key(&at(from), 7, colors()), stream_key(&at(to), 7, colors()), "{command} {field}");
    }
}

/// Takes the finished preview of each size while the next one is asked for, and returns the top of
/// what is shown after each.
fn tops_while_dragged(s: &Session, commands: impl Fn(i32) -> Vec<(String, Value)>, sizes: [i32; 3]) -> Vec<f64> {
    let [a, b, c] = sizes;
    let mut pv = PreviewState::default();
    let mut tops = Vec::new();
    for (finished, wanted) in [(a, b), (b, c), (c, c)] {
        let (old, new) = (commands(finished), commands(wanted));
        let (old_key, key) = (job_key(&old, s.revision, colors()), job_key(&new, s.revision, colors()));
        let (tx, rx) = std::sync::mpsc::channel();
        pv.running = Some((old_key, rx));
        pv.running_tool = false;
        pv.running_stream_key = stream_key(&old, s.revision, colors());
        assert!(pv.running_stream_key.is_some(), "{old:?} streams");
        tx.send(WorkerResult::settled(compute(s, &old, colors()))).unwrap();
        pv.poll(key, stream_key(&new, s.revision, colors()));
        assert!(pv.active && pv.error.is_none(), "{old:?} shows during the drag: {:?}", pv.error);
        assert_eq!(pv.shown_key, Some(old_key));
        assert_eq!(pv.shown_key == Some(key), finished == wanted, "only the final size satisfies the latest request");
        tops.push(pv.bounds.max.z);
    }
    tops
}

/// A size of Revolve, Pipe or Hole dragged (#37089): each finished preview shows while the next
/// computes; before, every one was dropped until the slider held still.
#[test]
fn feature_previews_keep_moving_while_a_size_changes() {
    // The 10 mm square turned up about the X axis: its far edge stands at 10 sin(angle).
    let turned = |angle: i32| vec![("solid.revolve".into(), json!({"sketch":"Profile","axis":"X","angle":format!("{angle} deg"),"operation":"new"}))];
    let tops = tops_while_dragged(&fixture(), turned, [30, 45, 60]);
    assert!(tops.iter().zip([5.0, 7.071068, 8.660254]).all(|(top, want)| (top - want).abs() < 1e-3), "{tops:?}");

    let mut s = solidcraft_engine_app::session_new(solidcraft_engine::doc::Document::new("Feature drag"));
    let body = s.execute("solid.box", &json!({"length":10,"width":10,"height":10,"body_name":"Block"})).unwrap();
    assert!(body.is_object(), "{body}");
    // Round the block's top edge: half the pipe stands above it.
    let pipe = |d: i32| vec![("solid.pipe".into(), json!({"path_body":"Block","path_edges":[[5,0,10]],"diameter":d,"operation":"new"}))];
    let tops = tops_while_dragged(&s, pipe, [2, 4, 6]);
    assert!(tops.iter().zip([11.0, 12.0, 13.0]).all(|(top, want)| (top - want).abs() < 0.05), "{tops:?}");
    let hole = |d: i32| vec![("solid.hole".into(), json!({"position":[5,5,10],"type":"simple","diameter":d,"depth":4}))];
    tops_while_dragged(&s, hole, [2, 3, 4]);
}

/// Which values of these features stream (#37089), in Edit Feature too; everything else is their
/// setup, whose change starts a fresh preview.
#[test]
fn feature_sizes_stream_and_their_setup_does_not() {
    let cases = [
        ("solid.revolve", json!({"sketch":"P","axis":"X","angle":1,"angle2":1}), &["angle", "angle2"][..], &["sketch", "axis", "direction"][..]),
        (
            "solid.hole",
            json!({"position":[0,0,0],"type":"simple","diameter":1,"depth":1,"cb_diameter":1,"cb_depth":1,"cs_diameter":1,"cs_angle":1,"tip_angle":1,"thread_depth":1}),
            &["diameter", "depth", "cb_diameter", "cb_depth", "cs_diameter", "cs_angle", "tip_angle", "thread_depth"][..],
            &["position", "type", "thread", "clearance", "to"][..],
        ),
        (
            "solid.thread",
            json!({"faces":[],"length":1,"offset":1,"clearance":1,"chamfer_depth":1,"chamfer_angle":1}),
            &["length", "offset", "clearance", "chamfer_depth", "chamfer_angle"][..],
            &["faces", "designation", "modeled"][..],
        ),
        ("solid.pipe", json!({"path_edges":[],"diameter":1,"wall":1}), &["diameter", "wall"][..], &["path_edges", "section"][..]),
        ("solid.sweep", json!({"sketch":"P","path":[],"twist":1,"scale":1}), &["twist", "scale"][..], &["sketch", "path", "orientation"][..]),
        ("solid.rib", json!({"curves":[],"thickness":1,"depth":1,"draft":1}), &["thickness", "depth", "draft"][..], &["curves", "flip"][..]),
        ("solid.web", json!({"curves":[],"thickness":1,"depth":1,"draft":1}), &["thickness", "depth", "draft"][..], &["curves", "extend"][..]),
        ("surface.offset", json!({"body":"S","faces":[],"distance":1}), &["distance"][..], &["faces", "chain"][..]),
    ];
    let key = |command: &str, params: &Value| stream_key(&[(command.to_string(), params.clone())], 7, colors());
    let edit = |command: &str, params: &Value| {
        stream_key(&[("timeline.redefine".into(), json!({"feature":3,"command":command,"params":params}))], 7, colors())
    };
    for (command, params, sizes, setup) in cases {
        assert!(key(command, &params).is_some() && edit(command, &params).is_some(), "{command} streams");
        for size in sizes {
            let mut changed = params.clone();
            changed[*size] = json!(2);
            assert_eq!(key(command, &params), key(command, &changed), "{command} {size}");
            assert_eq!(edit(command, &params), edit(command, &changed), "{command} {size}, edited");
            changed.as_object_mut().unwrap().remove(*size);
            assert_ne!(key(command, &params), key(command, &changed), "{command} without {size} is another setup");
        }
        for field in setup {
            let mut changed = params.clone();
            changed[*field] = json!("other");
            assert_ne!(key(command, &params), key(command, &changed), "{command} {field}");
        }
    }
}

/// A 100 x 60 mm plate 2 mm thick, its bends 2 mm in radius.
fn sheet_plate() -> Session {
    let mut s = solidcraft_engine_app::session_new(solidcraft_engine::doc::Document::new("Sheet metal drag"));
    for (command, params) in [
        ("sheet.manage_rules", json!({"name":"AL2","thickness":"2 mm","bend_radius":"2 mm","active":true})),
        ("sketch.create", json!({"plane":"XY","name":"Base"})),
        ("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[100,60]})),
        ("sketch.finish", json!({})),
        ("sheet.flange", json!({"sketch":"Base","body_name":"Plate"})),
    ] {
        s.execute(command, &params).unwrap();
    }
    s
}

/// A size of Flange, Hem, Jog or Fold dragged (#37089): each finished preview shows while the next
/// computes, new and in Edit Feature; before, every one was dropped until the drag stopped. What
/// is shown is as high as the finished size makes it, not the size asked for since.
#[test]
fn sheet_metal_previews_keep_moving_while_a_size_changes() {
    let mut s = sheet_plate();
    let grows = |tops: &[f64], step: f64| tops.windows(2).all(|w| (w[1] - w[0] - step).abs() < 1e-3);

    // Square to the plate, a flange reaches as much further up as its height grows.
    let flange = |height: i32| json!({"edges":[[50,0,2]],"height":height});
    let tops = tops_while_dragged(&s, |h| vec![("sheet.flange".into(), flange(h))], [20, 25, 30]);
    assert!(grows(&tops, 5.0), "flange height {tops:?}");
    // Its edge's own height does the same.
    let own = |h: i32| vec![("sheet.flange".into(), json!({"edges":[{"point":[50,0,2],"height":h}],"height":10}))];
    let tops = tops_while_dragged(&s, own, [20, 25, 30]);
    assert!(grows(&tops, 5.0), "an edge's own height {tops:?}");
    // Up to a right angle, a steeper flange stands higher.
    let turned = |angle: i32| vec![("sheet.flange".into(), json!({"edges":[[50,0,2]],"height":20,"angle":format!("{angle} deg")}))];
    let tops = tops_while_dragged(&s, turned, [30, 45, 60]);
    assert!(tops.windows(2).all(|w| w[1] > w[0] + 1.0), "flange angle {tops:?}");

    // The hem lies over the plate: a wider gap lifts its top by as much.
    let hem = |gap: i32| vec![("sheet.hem".into(), json!({"edges":[[50,0,0]],"length":12,"gap":gap}))];
    let tops = tops_while_dragged(&s, hem, [1, 2, 3]);
    assert!(grows(&tops, 1.0), "hem gap {tops:?}");

    // A jog lifts the plate past its line by its offset.
    let line = json!([[50, 0, 2], [50, 60, 2]]);
    let jog = |offset: i32| vec![("sheet.jog".into(), json!({"points":line,"fixed":[10,30,2],"offset":offset}))];
    let tops = tops_while_dragged(&s, jog, [10, 12, 14]);
    assert!(grows(&tops, 2.0), "jog offset {tops:?}");
    let fold = |angle: i32| vec![("sheet.fold".into(), json!({"points":line,"fixed":[10,30,2],"angle":format!("{angle} deg")}))];
    let tops = tops_while_dragged(&s, fold, [30, 45, 60]);
    assert!(tops.windows(2).all(|w| w[1] > w[0] + 1.0), "fold angle {tops:?}");

    let feature = s.execute("sheet.flange", &flange(15)).unwrap()["feature"].as_u64().unwrap();
    let edit = |h: i32| vec![("timeline.redefine".into(), json!({"feature":feature,"command":"sheet.flange","params":flange(h)}))];
    let tops = tops_while_dragged(&s, edit, [20, 25, 30]);
    assert!(grows(&tops, 5.0), "flange height, edited {tops:?}");
}

/// Two flanges that meet at a corner, their height dragged (#37089): the finished height shows, but
/// its corner is not offered for the height asked for since. The last height, once it is in, offers
/// the corner again.
#[test]
fn a_dragged_flange_offers_its_corners_for_the_current_size_only() {
    let s = sheet_plate();
    let flanges = |height: i32| vec![("sheet.flange".to_string(), json!({"edges":[[50,0,2],[100,30,2]],"height":height}))];
    let mut pv = PreviewState::default();
    let mut tops = Vec::new();
    for (finished, wanted) in [(20, 25), (25, 30), (30, 30)] {
        let (old, new) = (flanges(finished), flanges(wanted));
        let key = job_key(&new, s.revision, colors());
        let built = compute(&s, &old, colors()).unwrap();
        assert_eq!(built.flange_corners.len(), 1, "the two flanges meet at one corner");
        let (tx, rx) = std::sync::mpsc::channel();
        pv.running = Some((job_key(&old, s.revision, colors()), rx));
        pv.running_stream_key = stream_key(&old, s.revision, colors());
        tx.send(WorkerResult::settled(Ok(built))).unwrap();
        pv.poll(key, stream_key(&new, s.revision, colors()));
        assert!(pv.active && pv.error.is_none(), "the finished height shows during the drag: {:?}", pv.error);
        let current = finished == wanted;
        assert_eq!(pv.flange_corners.len(), usize::from(current));
        assert_eq!(pv.flange_faces.len(), usize::from(current));
        assert_eq!(pv.shown_key == Some(key), current, "only the final height satisfies the latest request");
        tops.push(pv.bounds.max.z);
    }
    assert!(tops.windows(2).all(|w| (w[1] - w[0] - 5.0).abs() < 1e-3), "{tops:?}");

    // A height refused on the way is not reported for the one asked for since: the last good
    // flange stays.
    let (old, new) = (flanges(0), flanges(35));
    let (tx, rx) = std::sync::mpsc::channel();
    pv.running = Some((job_key(&old, s.revision, colors()), rx));
    pv.running_stream_key = stream_key(&old, s.revision, colors());
    tx.send(WorkerResult::settled(Err("the height is refused".into()))).unwrap();
    pv.poll(job_key(&new, s.revision, colors()), stream_key(&new, s.revision, colors()));
    assert!(pv.running.is_none() && pv.error.is_none() && pv.active, "{:?}", pv.error);
    assert_eq!(Some(pv.bounds.max.z), tops.last().copied());
}

/// Which values of the sheet metal features stream (#37089), a flange's also in its rows for each
/// edge, segment, further bend and corner; everything else is their setup, whose change starts a
/// fresh preview.
#[test]
fn sheet_metal_sizes_stream_and_their_setup_does_not() {
    let flange = json!({
        "type":"edge", "position":"inside", "flip":false, "distance":1, "height":1, "angle":1, "radius":1, "offset":1,
        "start_setback":1, "end_setback":1, "start_extension":1, "end_extension":1, "corner_relief":1, "corner_relief_shape":"round",
        "bend_relief_shape":"tear", "height_from":"inner", "rule":"AL2", "body":"Plate",
        "edges":[[50,0,2], {"point":[100,30,2], "height":1, "angle":1,
            "segments":[{"from":0.1, "to":0.5, "height":1, "angle":1, "flip":false, "relief":{"shape":"round", "width":1, "depth":1}}]}],
        "then":[{"height":1, "angle":1, "flip":true}],
        "corners":[{"covering":"a", "covered":"b", "kind":"partial_overlap", "overlap":1, "gap":1}],
    });
    let cases = [
        (
            "sheet.flange",
            flange,
            &[
                "/distance",
                "/height",
                "/angle",
                "/radius",
                "/offset",
                "/start_setback",
                "/end_setback",
                "/start_extension",
                "/end_extension",
                "/corner_relief",
                "/edges/1/height",
                "/edges/1/angle",
                "/edges/1/segments/0/from",
                "/edges/1/segments/0/to",
                "/edges/1/segments/0/height",
                "/edges/1/segments/0/angle",
                "/edges/1/segments/0/relief/width",
                "/edges/1/segments/0/relief/depth",
                "/then/0/height",
                "/then/0/angle",
                "/corners/0/overlap",
                "/corners/0/gap",
            ][..],
            &[
                "/type",
                "/position",
                "/flip",
                "/corner_relief_shape",
                "/bend_relief_shape",
                "/height_from",
                "/rule",
                "/body",
                "/edges/0",
                "/edges/1/point",
                "/edges/1/segments/0/flip",
                "/edges/1/segments/0/relief/shape",
                "/then/0/flip",
                "/corners/0/covering",
                "/corners/0/kind",
            ][..],
        ),
        (
            "sheet.hem",
            json!({"edges":[[50,0,2]],"length":1,"gap":1,"flip":false,"body":"Plate"}),
            &["/length", "/gap"][..],
            &["/edges", "/flip", "/body"][..],
        ),
        (
            "sheet.jog",
            json!({"sketch":1,"curve":"l1","offset":1,"angle":1,"radius":1,"measure":"outside","position":"start","stays":"left","flip":false}),
            &["/offset", "/angle", "/radius"][..],
            &["/sketch", "/curve", "/measure", "/position", "/stays", "/flip"][..],
        ),
        (
            "sheet.fold",
            json!({"sketch":1,"curve":"l1","angle":1,"radius":1,"position":"centerline","fixed":[0,0,0],"stays":"left","flip":false}),
            &["/angle", "/radius"][..],
            &["/sketch", "/curve", "/position", "/fixed", "/stays", "/flip"][..],
        ),
        ("sheet.path_flange", json!({"edge":[50,0,2],"sketch":1,"curves":["l1"],"radius":1}), &["/radius"][..], &["/edge", "/sketch", "/curves"][..]),
        (
            "sheet.corner_join",
            json!({"covering":"a","covered":"b","kind":"partial_overlap","overlap":1,"gap":1}),
            &["/overlap", "/gap"][..],
            &["/covering", "/covered", "/kind"][..],
        ),
    ];
    let key = |command: &str, params: &Value| stream_key(&[(command.to_string(), params.clone())], 7, colors());
    let edit = |command: &str, params: &Value| {
        stream_key(&[("timeline.redefine".into(), json!({"feature":3,"command":command,"params":params}))], 7, colors())
    };
    for (command, params, sizes, setup) in cases {
        assert!(key(command, &params).is_some() && edit(command, &params).is_some(), "{command} streams");
        for size in sizes {
            let mut changed = params.clone();
            *changed.pointer_mut(size).unwrap() = json!(2);
            assert_eq!(key(command, &params), key(command, &changed), "{command} {size}");
            assert_eq!(edit(command, &params), edit(command, &changed), "{command} {size}, edited");
            let (row, name) = size.rsplit_once('/').unwrap();
            changed.pointer_mut(row).unwrap().as_object_mut().unwrap().remove(name);
            assert_ne!(key(command, &params), key(command, &changed), "{command} without {size} is another setup");
        }
        for field in setup {
            let mut changed = params.clone();
            *changed.pointer_mut(field).unwrap() = json!("other");
            assert_ne!(key(command, &params), key(command, &changed), "{command} {field}");
        }
        // One more row in a list is another setup.
        for list in ["edges", "then", "corners"] {
            let mut changed = params.clone();
            let Some(rows) = changed.get_mut(list).and_then(Value::as_array_mut) else { continue };
            rows.extend(rows.last().cloned());
            assert_ne!(key(command, &params), key(command, &changed), "{command} with another of its {list}");
        }
    }
}

/// Edges picked one after another (#7167): the preview of the previous selection, still
/// running, is left behind and asked to stop, so the current selection's starts at once instead
/// of after it. `DETACHED` jobs are left behind at most: while they run, the next obsolete one is
/// waited for. A radius changing on the same edges still streams (above).
#[test]
fn a_new_selection_does_not_wait_for_the_previous_selections_preview() {
    let s = solidcraft_engine_app::session();
    let picks: Vec<Vec<(String, Value)>> = (1..=DETACHED + 2)
        .map(|n| {
            let edges: Vec<Value> = (0..n).map(|i| json!([5, i, 10])).collect();
            vec![("solid.fillet".into(), json!({"edges":edges,"radius":1.0}))]
        })
        .collect();
    let keys = |c: &[(String, Value)]| (job_key(c, s.revision, colors()), stream_key(c, s.revision, colors()));
    let running = |pv: &mut PreviewState, c: &[(String, Value)]| {
        let (tx, rx) = std::sync::mpsc::channel::<WorkerResult>();
        let progress = Arc::new(Progress::default());
        pv.running = Some((keys(c).0, rx));
        pv.running_progress = Some(progress.clone());
        pv.running_stream_key = keys(c).1;
        (tx, progress)
    };
    let mut pv = PreviewState::default();
    let mut left = Vec::new();
    for (n, next) in picks[1..=DETACHED].iter().enumerate() {
        let job = running(&mut pv, &picks[n]);
        let (key, stream) = keys(next);
        pv.poll(key, stream);
        assert!(pv.running.is_none(), "selection {} can start at once", n + 2);
        assert!(job.1.is_cancelled() && pv.detached.len() == n + 1, "the obsolete job is asked to stop and counted");
        left.push(job);
    }
    let (_tx, waited) = running(&mut pv, &picks[DETACHED]);
    let (key, stream) = keys(&picks[DETACHED + 1]);
    pv.poll(key, stream);
    assert!(pv.running.is_some() && !waited.is_cancelled(), "with {DETACHED} jobs left behind, the next obsolete one is waited for");

    // One that was left behind ends: its result is dropped and its place is free again.
    left[0].0.send(WorkerResult::settled(Err("stopped".into()))).unwrap();
    pv.poll(key, stream);
    assert!(pv.detached.len() == DETACHED && waited.is_cancelled(), "the waited one is left behind in turn");
    assert!(pv.running.is_none() && pv.shown_key.is_none() && pv.error.is_none(), "no obsolete result is shown");

    // A radius changing on the same edges is the same setup: the running job is kept.
    let mut pv = PreviewState::default();
    let (_tx, progress) = running(&mut pv, &picks[0]);
    let mut bigger = picks[0].clone();
    bigger[0].1["radius"] = json!(2.0);
    let (key, stream) = keys(&bigger);
    pv.poll(key, stream);
    assert!(pv.running.is_some() && !progress.is_cancelled() && pv.detached.is_empty());

    // A tool, and inputs that don't stream (no stream key), are waited for as before.
    let (key, _) = keys(&picks[1]);
    for (tool, stream) in [(true, keys(&picks[1]).1), (false, None)] {
        let mut pv = PreviewState::default();
        let (_tx, progress) = running(&mut pv, &picks[0]);
        pv.running_tool = tool;
        pv.poll(key, stream);
        assert!(pv.running.is_some() && !progress.is_cancelled() && pv.detached.is_empty(), "tool {tool}, stream {stream:?}");
    }

    // A dialog closed with jobs left behind still counts the one it leaves (it keeps running),
    // so no further one is left behind until they end; one that ends without a result too.
    let mut pv = PreviewState::default();
    let mut senders = Vec::new();
    for n in 0..DETACHED {
        let (tx, _) = running(&mut pv, &picks[n]);
        let (key, stream) = keys(&picks[n + 1]);
        pv.poll(key, stream);
        senders.push(tx);
    }
    let (tx, progress) = running(&mut pv, &picks[DETACHED]);
    pv.clear();
    assert!(progress.is_cancelled() && pv.detached.len() == DETACHED + 1, "the closed dialog's job is counted");
    let (_tx, waited) = running(&mut pv, &picks[0]);
    let (key, stream) = keys(&picks[1]);
    pv.poll(key, stream);
    assert!(pv.running.is_some() && !waited.is_cancelled(), "over the limit, the next obsolete job is waited for");
    drop(senders);
    drop(tx);
    pv.poll(key, stream);
    assert!(waited.is_cancelled() && pv.detached.len() == 1, "jobs that ended without a result free their places");
}

/// The job `spawn` starts is the one a newer selection asks to stop (#7167): held before its
/// feature, it is left behind, skips it once cancelled and ends; its result is never shown.
#[test]
fn a_preview_left_behind_stops_before_its_next_feature() {
    let mut s = solidcraft_engine_app::session_new(solidcraft_engine::doc::Document::new("Left behind"));
    s.execute("solid.box", &json!({"length":10,"width":10,"height":10})).unwrap();
    let fillet = s.execute("solid.fillet", &json!({"edges":[[5,0,10]],"radius":1.0})).unwrap()["feature"].as_u64().unwrap();
    let redefine = |edges: Value| {
        vec![("timeline.redefine".to_string(), json!({"feature":fillet,"command":"solid.fillet","params":{"edges":edges,"radius":2.0}}))]
    };
    let (first, second) = (redefine(json!([[5, 0, 10]])), redefine(json!([[5, 0, 10], [0, 5, 10]])));
    let keys = |c: &[(String, Value)]| (job_key(c, s.revision, colors()), stream_key(c, s.revision, colors()));
    assert!(keys(&first).1.is_some() && keys(&first).1 != keys(&second).1, "another selection is another setup");
    let mut pv = PreviewState::default();
    let progress = Arc::new(Progress::default());
    // The job waits before the fillet (feature 1) until it is cancelled.
    progress.hold_at(1);
    pv.running_stream_key = keys(&first).1;
    spawn(&mut pv, keys(&first).0, s.scratch(), first, colors(), false, PreviewWork { progress: progress.clone(), ..PreviewWork::default() });
    let (key, stream) = keys(&second);
    pv.poll(key, stream);
    assert!(progress.is_cancelled() && pv.running.is_none() && pv.detached.len() == 1, "left behind and asked to stop");
    let t0 = std::time::Instant::now();
    while !pv.detached.is_empty() {
        assert!(t0.elapsed() < std::time::Duration::from_secs(30), "the held job did not stop");
        std::thread::sleep(std::time::Duration::from_millis(5));
        pv.poll(key, stream);
    }
    assert!(pv.shown_key.is_none() && !pv.active && pv.error.is_none(), "its result is never shown");
}

/// A Rectangular Pattern's preview leaves a run for values typed on the way to others behind
/// instead of waiting for it (#8523): a spacing of 1 on the way to 15 over an 80 mm extent makes
/// 81 copies. Every value is its own setup, so a changed one never reuses the old result.
#[test]
fn a_rectangular_pattern_preview_leaves_runs_for_old_values_behind() {
    let pattern = |spacing: &str| {
        vec![(
            "solid.pattern.rectangular".to_string(),
            json!({"bodies":["Body1"],"dir1":[1,0,0],"distance1":"spacing_extent","spacing1":spacing,"extent1":"80 mm"}),
        )]
    };
    let one = stream_key(&pattern("1 mm"), 7, colors());
    assert!(one.is_some());
    assert_ne!(one, stream_key(&pattern("15 mm"), 7, colors()));
    assert_eq!(one, stream_key(&pattern("1 mm"), 7, colors()));
    let s = fixture();
    let mut pv = PreviewState::default();
    let (tx, rx) = std::sync::mpsc::channel::<WorkerResult>();
    pv.running = Some((job_key(&pattern("1 mm"), s.revision, colors()), rx));
    pv.running_stream_key = stream_key(&pattern("1 mm"), s.revision, colors());
    pv.poll(job_key(&pattern("15 mm"), s.revision, colors()), stream_key(&pattern("15 mm"), s.revision, colors()));
    assert!(pv.running.is_none(), "the run for the old spacing is left behind");
    drop(tx);
}

/// A loft preview left behind by a dragged end arrow stops within moments of being cancelled
/// (#28187), so the drag's latest value need not wait for it. Both ends turned in by 60 degrees at
/// strength 2.9 fold. The kernel's check that the walls do not fold used to take about 6 seconds
/// (on an M1 Pro) to refuse that; since solidcore#3767 its search gives up once it stops making
/// progress, well under a second. Cancelled as soon as the loft is being built, the job ends either
/// cancelled inside its kernel work or with the loft's fold refusal, and either way within 2 s.
#[test]
fn a_folding_loft_preview_left_behind_stops_inside_its_check() {
    let mut s = solidcraft_engine_app::session_new(solidcraft_engine::doc::Document::new("Folding loft"));
    for step in [
        ("sketch.create", json!({"name":"Base", "plane":"XY"})),
        ("sketch.rectangle.two_point", json!({"p0":[-10,-10], "p1":[10,10]})),
        ("sketch.finish", json!({})),
        ("sketch.create", json!({"name":"Top", "plane":{"origin":[0,0,40], "x_dir":[1,0,0], "y_dir":[0,1,0]}})),
        ("sketch.circle.center", json!({"center":[0,0], "radius":6})),
        ("sketch.finish", json!({})),
    ] {
        s.execute(step.0, &step.1).unwrap();
    }
    let turned = json!({"angle":-60, "strength":2.9});
    let cmds = vec![("solid.loft".to_string(), json!({"sections":[{"sketch":"Base"}, {"sketch":"Top"}], "leave":[turned, turned]}))];
    let (key, stream) = (job_key(&cmds, s.revision, colors()), stream_key(&cmds, s.revision, colors()));
    assert!(stream.is_some() && shapes_loft(&cmds), "a loft's end arrows stream");
    let mut pv = PreviewState::default();
    let progress = Arc::new(Progress::default());
    spawn(&mut pv, key, s.scratch(), cmds, colors(), false, PreviewWork { progress: progress.clone(), ..PreviewWork::default() });
    let Some((_, rx)) = pv.running.take() else { panic!("the preview did not start") };
    // Into the loft, the last feature, then a little into its kernel work.
    let t0 = std::time::Instant::now();
    while !matches!(progress.features(), (done, total) if total > 0 && done + 1 >= total) {
        assert!(t0.elapsed() < std::time::Duration::from_secs(30), "the preview never reached the loft");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    progress.cancel();
    let cancelled = std::time::Instant::now();
    let job = rx.recv_timeout(std::time::Duration::from_secs(60)).expect("the cancelled preview ends");
    let stopped = cancelled.elapsed();
    let error = match &job.job {
        Ok(built) => built.error.clone(),
        Err(e) => Some(e.clone()),
    };
    let error = error.expect("a cancelled loft builds nothing");
    assert!(error.contains("cancelled") || error.contains("may fold"), "the loft ends cancelled or refused as folding: {error}");
    assert!(stopped < std::time::Duration::from_secs(2), "the check ran on for {stopped:?} after the cancel");
}

/// #31181: a Cell Grid value typed over another drops that one's preview, so its key is a stream
/// key, and each value is its own setup.
#[test]
fn a_typed_over_cell_grid_value_is_not_waited_for() {
    let grid = |irregularity| vec![("solid.cell_grid".into(), json!({"size":"6 mm","irregularity":irregularity}))];
    assert!(stream_key(&grid("1"), 7, colors()).is_some());
    assert_ne!(stream_key(&grid("1"), 7, colors()), stream_key(&grid("2"), 7, colors()));
}
