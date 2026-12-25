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
    assert!(stream_key(&[("solid.shell".into(), json!({"thickness":1}))], 7, colors()).is_none());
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

/// An image relief shows a coarse relief first, which answers for no inputs: the one asked still
/// comes and replaces it. Once the image has moved on, the coarse relief of where it was still
/// shows, and the job is stopped rather than waited for, so the next starts at once.
#[test]
fn an_image_relief_shows_coarse_until_the_one_asked_is_made() {
    let s = fixture();
    let relief = |x: i32| -> Vec<(String, Value)> {
        vec![("mesh.image_relief".into(), json!({"body":"Plaque", "face":[x, 5, 8], "path":"logo.png", "resolution":"res / 2", "engrave":true}))]
    };
    assert_eq!(coarse(&relief(1)).unwrap()[0].1["resolution"], json!("(res / 2) * 4"));
    let edit = vec![("timeline.redefine".to_string(), json!({"feature":3, "command":"mesh.image_relief", "params":{"resolution":0.25}}))];
    assert_eq!(coarse(&edit).unwrap()[0].1["params"]["resolution"], json!(1.0));
    assert!(coarse(&extrude(5)).is_none());

    let keys = |c: &[(String, Value)]| (job_key(c, s.revision, colors()), stream_key(c, s.revision, colors()));
    let built = |height: i32| compute(&s, &extrude(height), colors()).unwrap();
    let start = |pv: &mut PreviewState, c: &[(String, Value)]| {
        let ((tx, rx), (coarse_tx, coarse_rx)) = (std::sync::mpsc::channel::<WorkerResult>(), std::sync::mpsc::channel());
        let progress = Arc::new(Progress::default());
        pv.running = Some((keys(c).0, rx));
        (pv.coarse, pv.coarse_sent) = (Some(coarse_rx), false);
        pv.running_progress = Some(progress.clone());
        pv.running_stream_key = keys(c).1;
        (tx, coarse_tx, progress)
    };
    let tall = |pv: &PreviewState, height: f64| pv.active && (pv.bounds.max.z - height).abs() < 1e-8;

    let mut pv = PreviewState::default();
    let (key, stream) = keys(&relief(1));
    let (tx, coarse_tx, progress) = start(&mut pv, &relief(1));
    coarse_tx.send(built(4)).unwrap();
    pv.poll(key, stream);
    assert!(tall(&pv, 4.0) && pv.running.is_some() && pv.shown_key.is_none(), "the coarse one shows and the one asked is still to come");
    tx.send(WorkerResult::settled(Ok(built(5)))).unwrap();
    pv.poll(key, stream);
    assert!(tall(&pv, 5.0) && pv.running.is_none() && pv.shown_key == Some(key) && !progress.is_cancelled());

    // Dragged on to 3 while the relief at 2 is being made.
    let (_tx, coarse_tx, progress) = start(&mut pv, &relief(2));
    let (key, stream) = keys(&relief(3));
    pv.poll(key, stream);
    assert!(pv.running.is_some() && !progress.is_cancelled(), "its coarse relief is waited for");
    coarse_tx.send(built(6)).unwrap();
    pv.poll(key, stream);
    assert!(tall(&pv, 6.0) && pv.running.is_none() && progress.is_cancelled() && pv.shown_key.is_none());
}

/// An image saved anew under the same name is another preview, for a new relief and an edited one;
/// the same file is the same.
#[test]
fn a_file_changed_under_the_same_name_is_another_preview() {
    let path = crate::scenario::image_file(b"one image");
    let new = vec![("mesh.image_relief".to_string(), json!({"face":[1, 5, 8], "path":path}))];
    let edit = vec![("timeline.redefine".to_string(), json!({"feature":3, "command":"mesh.image_relief", "params":{"path":path}}))];
    let keys = || [&new, &edit].map(|c| job_key(c, 1, colors()));
    let before = keys();
    assert_eq!(keys(), before);
    std::fs::write(&path, b"another, longer image").unwrap();
    let after = keys();
    assert!(before[0] != after[0] && before[1] != after[1]);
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
