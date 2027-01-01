//! Review markups (`markup.*`): marking faces, following them through rebuilds, the history
//! marker and configurations, threads and closing, pictures, writers that meet, and hostile input.
//! And kept measurements (`measurement.*`, #39287), which find their faces and edges the same way.

use cad_geom::det::DetMath;
use serde_json::{Value, json};
use solidcraft_kernel::api::record::Vec3;

use crate::{EngineError, Session};

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params).unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn refusal(s: &mut Session, id: &str, params: Value) -> String {
    match s.execute(id, &params) {
        Ok(v) => panic!("{id} {params} should be refused: {v}"),
        Err(e) => e.to_string(),
    }
}

/// A fresh folder for one test, and a session whose design is saved there as `part.sc` (the file
/// itself need not exist: the set goes beside it).
fn session(tag: &str) -> (Session, std::path::PathBuf) {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let dir = solidcraft_io::vfs::temp_dir().join(format!("solidcraft-markup-{tag}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let s = Session { path: Some(dir.join("part.sc").to_string_lossy().to_string()), ..Default::default() };
    (s, dir)
}

fn listed(s: &mut Session) -> Vec<Value> {
    run(s, "markup.list", json!({}))["markups"].as_array().cloned().unwrap_or_default()
}

fn close(a: &Value, b: [f64; 3]) -> bool {
    a.as_array().is_some_and(|a| a.len() == 3 && a.iter().zip(b).all(|(x, y)| x.as_f64().is_some_and(|x| (x - y).abs() < 1e-6)))
}

#[test]
fn a_markup_is_added_replied_to_closed_reopened_and_deleted_without_touching_the_design() {
    let (mut s, dir) = session("round-trip");
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "Box", "name": "Base"}));
    let doc = s.doc.clone();
    let undo = s.undo.len();
    let added = run(&mut s, "markup.add", json!({"body": "Box", "at": [5.0, 10.0, 30.0], "text": "Round this top.", "by": "Reviewer"}));
    let id = added["markup"].as_u64().unwrap();
    assert_eq!(added["anchor"]["kind"], "face", "{added}");
    assert_eq!(added["anchor"]["body"], "Box");
    assert_eq!(added["found"]["state"], "anchored", "{added}");
    assert!(dir.join("part.sc.markups.json").is_file());

    run(&mut s, "markup.reply", json!({"markup": id, "text": "Which radius?"}));
    run(&mut s, "markup.reply", json!({"markup": id, "text": "Two millimetres.", "by": "Reviewer"}));
    let closed = run(&mut s, "markup.resolve", json!({"markup": id, "reason": "Top edges rounded 2 mm."}));
    assert_eq!(closed, json!({"markup": id, "status": "resolved"}));
    // Closed once: closing again is refused until it is reopened.
    assert!(refusal(&mut s, "markup.reject", json!({"markup": id, "reason": "no"})).contains("reopen it first"));

    let rows = listed(&mut s);
    assert_eq!(rows.len(), 1);
    let m = &rows[0];
    assert_eq!(m["status"], "resolved");
    assert_eq!(m["note"], "Round this top.");
    let thread: Vec<(&str, bool)> =
        m["thread"].as_array().unwrap().iter().map(|t| (t["text"].as_str().unwrap(), t["reviewer"].as_bool().unwrap())).collect();
    assert_eq!(thread, [("Round this top.", true), ("Which radius?", false), ("Two millimetres.", true), ("Top edges rounded 2 mm.", false)]);
    assert_eq!(m["outcome"]["by"], "agent");
    assert_eq!(m["outcome"]["reason"], "Top edges rounded 2 mm.");

    // By its guid too.
    let guid = m["guid"].as_str().unwrap().to_string();
    assert_eq!(run(&mut s, "markup.reopen", json!({"markup": guid, "reason": "Still sharp at one corner."}))["status"], "open");
    assert_eq!(run(&mut s, "markup.list", json!({"status": "open"}))["markups"].as_array().unwrap().len(), 1);
    assert_eq!(run(&mut s, "markup.list", json!({"status": "resolved"}))["counts"], json!({"open": 1, "resolved": 0, "rejected": 0}));
    run(&mut s, "markup.reject", json!({"markup": id, "reason": "The corner is a sharp by design."}));
    assert_eq!(listed(&mut s)[0]["status"], "rejected");

    assert_eq!(run(&mut s, "markup.delete", json!({"markup": id})), json!({"deleted": id}));
    assert!(listed(&mut s).is_empty());
    // Numbers are never used again.
    let next = run(&mut s, "markup.add", json!({"at": [100.0, 100.0, 100.0], "text": "Out here."}))["markup"].as_u64().unwrap();
    assert!(next > id);

    // Not one write changed the design or made an undo step.
    assert!(std::sync::Arc::ptr_eq(&doc, &s.doc));
    assert_eq!(s.undo.len(), undo);
}

#[test]
fn what_a_markup_is_on_comes_from_the_call_the_selection_or_the_view() {
    let (mut s, _dir) = session("anchors");
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "Box", "name": "Base"}));
    // A point in space, away from every body.
    let a = run(&mut s, "markup.add", json!({"at": [50.0, 50.0, 50.0], "text": "Room for a bracket here."}));
    assert_eq!(a["anchor"]["kind"], "point");
    // A point on a face, with no body named: the face it lies on, found exactly.
    let a = run(&mut s, "markup.add", json!({"at": [10.0, 5.0, 15.0], "text": "This side."}));
    assert_eq!(a["anchor"]["kind"], "face", "{a}");
    let side = a["anchor"]["face"].as_str().unwrap().to_string();
    // The same face by name, with no point: a point on it is chosen.
    let a = run(&mut s, "markup.add", json!({"face": side, "text": "By name."}));
    assert_eq!(a["anchor"]["face"], side);
    assert!(a["anchor"]["at"][0].as_f64().is_some_and(|x| (x - 10.0).abs() < 1e-6), "{a}");
    // A point that is not on the named face is refused.
    assert!(refusal(&mut s, "markup.add", json!({"face": side, "at": [0.0, 5.0, 15.0], "text": "x"})).contains("does not lie on"));
    // A body alone, a feature by name.
    assert_eq!(run(&mut s, "markup.add", json!({"body": "Box", "text": "Lighter."}))["anchor"]["kind"], "body");
    let f = run(&mut s, "markup.add", json!({"feature": "Base", "text": "Taller."}));
    assert_eq!(f["anchor"]["kind"], "feature");
    assert_eq!(f["anchor"]["name"], "Base");
    // The selection, when the call names nothing.
    run(&mut s, "select.set", json!({"items": [{"type": "face", "body": "Box", "point": [5.0, 10.0, 30.0]}]}));
    let a = run(&mut s, "markup.add", json!({"text": "The selected face."}));
    assert_eq!(a["anchor"]["kind"], "face", "{a}");
    assert!(close(&a["anchor"]["at"], [5.0, 10.0, 30.0]), "{a}");
    // The view alone, even with something selected: the view is what the call names.
    let view = json!({"target": [0.0, 0.0, 0.0], "yaw": 30.0, "pitch": 20.0, "distance": 200.0, "fov": 45.0});
    let a = run(&mut s, "markup.add", json!({"view": view, "text": "The view, not the selected face."}));
    assert_eq!(a["anchor"]["kind"], "view", "{a}");
    run(&mut s, "select.clear", json!({}));
    let a = run(&mut s, "markup.add", json!({"view": view, "text": "This whole view."}));
    assert_eq!(a["anchor"]["kind"], "view");
    assert_eq!(listed(&mut s).last().unwrap()["view"], view);
    // Nothing at all.
    assert!(refusal(&mut s, "markup.add", json!({"text": "On what?"})).contains("say what the markup is on"));
}

/// A feature name two features share is refused with both ids, as `timeline.*` refuses it,
/// instead of marking the first of them; an id still marks either.
#[test]
fn a_feature_name_two_features_share_marks_neither() {
    let (mut s, _dir) = session("shared-name");
    let a = run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "name": "Peg"}))["feature"].as_u64().unwrap();
    let b = run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [30, 0, 0], "name": "Peg"}))["feature"].as_u64().unwrap();
    let e = refusal(&mut s, "markup.add", json!({"feature": "Peg", "text": "Which one?"}));
    assert!(e.contains(&format!("several features are called `Peg` (ids {a}, {b})")), "{e}");
    assert!(listed(&mut s).is_empty(), "nothing is marked");
    let m = run(&mut s, "markup.add", json!({"feature": b, "text": "This one."}));
    assert_eq!(m["anchor"]["feature"], b, "{m}");
}

/// A markup on a feature or a component is listed under its name now, not the one it had when it
/// was marked, also once the feature is deleted.
#[test]
fn a_markup_names_a_renamed_feature_or_component_by_its_name_now() {
    let (mut s, _dir) = session("renamed-names");
    let part = run(&mut s, "component.create", json!({"name": "Old part"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "name": "Boss"}));
    let occurrence = s.doc.occurrences[0].id;
    run(&mut s, "markup.add", json!({"occurrence": [occurrence], "text": "part"}));
    run(&mut s, "markup.add", json!({"feature": "Boss", "text": "feature"}));
    run(&mut s, "component.rename", json!({"component": part["component"], "name": "Bracket"}));
    run(&mut s, "timeline.rename", json!({"feature": "Boss", "name": "Nub"}));
    let names = |s: &mut Session| listed(s).iter().map(|m| m["anchor"]["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(names(&mut s), [s.doc.occurrences[0].name.clone(), "Nub".to_string()]);
    assert!(s.doc.occurrences[0].name.starts_with("Bracket"));

    run(&mut s, "timeline.delete", json!({"feature": "Nub"}));
    assert_eq!(names(&mut s)[1], "Nub");
    assert_eq!(listed(&mut s)[1]["found"]["why"], json!("the feature `Nub` was deleted"));
}

#[test]
fn an_edge_named_without_a_point_is_marked_at_a_point_on_it() {
    let (mut s, _dir) = session("edge-point");
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "Box", "name": "Base"}));
    let edges = run(&mut s, "model.edges", json!({"body": "Box"}))["edges"].as_array().cloned().unwrap();
    let named = |e: &Value| e["name"].as_str().map(str::to_string);
    let one = edges.iter().find(|e| named(e).is_some_and(|n| edges.iter().filter(|o| named(o).as_deref() == Some(n.as_str())).count() == 1)).unwrap();
    let a = run(&mut s, "markup.add", json!({"edge": named(one), "body": "Box", "text": "Break this edge."}));
    assert_eq!(a["anchor"]["kind"], "edge", "{a}");
    // The point kept lies on that straight edge, so the markup is found where it was made.
    let at: Vec<f64> = a["anchor"]["at"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
    let (p, q): (Vec<f64>, Vec<f64>) = (
        one["start"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect(),
        one["end"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect(),
    );
    let d: Vec<f64> = (0..3).map(|i| q[i] - p[i]).collect();
    let len2: f64 = d.iter().map(|x| x * x).sum();
    let k = ((0..3).map(|i| (at[i] - p[i]) * d[i]).sum::<f64>() / len2).clamp(0.0, 1.0);
    let off: f64 = (0..3).map(|i| (at[i] - (p[i] + k * d[i])).det_powi(2)).sum::<f64>().sqrt();
    assert!(off < 1e-6, "{at:?} is {off} mm off the edge {p:?}..{q:?}");
    assert_eq!(listed(&mut s).last().unwrap()["found"]["state"], "anchored");
}

#[test]
fn a_rebuild_keeps_the_face_anchor_and_says_where_it_moved() {
    let (mut s, _dir) = session("rebuild");
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "Box", "name": "Base"}));
    let top = run(&mut s, "markup.add", json!({"body": "Box", "at": [5.0, 10.0, 30.0], "text": "Top."}));
    let side = run(&mut s, "markup.add", json!({"body": "Box", "at": [5.0, 0.0, 10.0], "text": "Front, low down."}));
    let top_face = top["anchor"]["face"].as_str().unwrap().to_string();
    let side_face = side["anchor"]["face"].as_str().unwrap().to_string();
    assert_ne!(top_face, side_face);

    run(&mut s, "timeline.edit", json!({"feature": "Base", "set": {"height": "40"}}));
    let rows = listed(&mut s);
    // The top went up 10 mm: the markup is still on it, moved.
    assert_eq!(rows[0]["anchor"]["face"], top_face, "the set keeps the face's lasting name");
    assert_eq!(rows[0]["found"]["state"], "moved", "{}", rows[0]);
    assert!(close(&rows[0]["found"]["at"], [5.0, 10.0, 40.0]), "{}", rows[0]);
    assert!(close(&rows[0]["found"]["was"], [5.0, 10.0, 30.0]));
    assert!((rows[0]["found"]["moved_by"].as_f64().unwrap() - 10.0).abs() < 1e-6);
    // The marked point still lies on the taller front face.
    assert_eq!(rows[1]["found"]["state"], "anchored", "{}", rows[1]);

    // The body renamed: found again by the feature that made it.
    run(&mut s, "body.rename", json!({"body": "Box", "name": "Block"}));
    assert_eq!(listed(&mut s)[1]["found"]["state"], "anchored");
}

#[test]
fn a_face_left_out_by_the_marker_or_a_configuration_is_hidden_and_a_deleted_one_gone() {
    let (mut s, _dir) = session("hidden");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Base", "name": "Base"}));
    run(&mut s, "solid.box", json!({"corner": [20, 0, 0], "length": 5, "width": 5, "height": 5, "body_name": "Peg", "name": "Peg"}));
    let peg = run(&mut s, "markup.add", json!({"body": "Peg", "at": [22.0, 2.0, 5.0], "text": "Chamfer the peg."}))["markup"].as_u64().unwrap();
    let state = |s: &mut Session| {
        let rows = listed(s);
        let row = rows.iter().find(|m| m["id"] == json!(peg)).cloned().unwrap();
        (row["found"]["state"].as_str().unwrap().to_string(), row["found"]["why"].as_str().unwrap_or("").to_string())
    };
    assert_eq!(state(&mut s).0, "anchored");

    // Rolled back before the peg: hidden, not gone.
    run(&mut s, "timeline.rollback", json!({"position": 1}));
    let (st, why) = state(&mut s);
    assert_eq!(st, "hidden", "{why}");
    assert!(why.contains("history marker") && why.contains("Peg"), "{why}");
    run(&mut s, "timeline.rollback", json!({"position": "end"}));
    assert_eq!(state(&mut s).0, "anchored");

    // Suppressed: hidden.
    run(&mut s, "timeline.suppress", json!({"features": ["Peg"], "suppressed": true}));
    let (st, why) = state(&mut s);
    assert_eq!(st, "hidden", "{why}");
    assert!(why.contains("suppressed"), "{why}");
    run(&mut s, "timeline.suppress", json!({"features": ["Peg"], "suppressed": false}));
    assert_eq!(state(&mut s).0, "anchored");

    // Left out by another configuration: hidden.
    run(&mut s, "config.configure", json!({"features": ["Peg"]}));
    run(&mut s, "config.row", json!({"name": "No peg", "values": {"suppress:Peg": true}}));
    run(&mut s, "config.activate", json!({"row": "No peg"}));
    let (st, why) = state(&mut s);
    assert_eq!(st, "hidden", "{why}");
    let first = s.doc.configs.rows.first().map(|r| r.name.clone()).unwrap();
    run(&mut s, "config.activate", json!({"row": first}));
    assert_eq!(state(&mut s).0, "anchored");

    // Deleted: gone, in words that name no id.
    run(&mut s, "timeline.delete", json!({"features": ["Peg"]}));
    let (st, why) = state(&mut s);
    assert_eq!(st, "gone", "{why}");
    assert!(why.contains("deleted or replaced") && !why.chars().any(|c| c.is_ascii_digit()), "{why}");
}

#[test]
fn an_agent_says_it_in_280_characters_and_only_the_maker_changes_the_note() {
    let (mut s, _dir) = session("limits");
    let id = run(&mut s, "markup.add", json!({"at": [0.0, 0.0, 0.0], "text": "Here.", "by": "Reviewer"}))["markup"].as_u64().unwrap();
    let e = refusal(&mut s, "markup.reply", json!({"markup": id, "text": "x".repeat(658)}));
    assert!(e.contains("280") && e.contains("658") && e.contains("378 over"), "{e}");
    // The maker may write a long reply.
    run(&mut s, "markup.reply", json!({"markup": id, "text": "y".repeat(1000), "by": "Reviewer"}));
    // A closing reason is under the same rule.
    assert!(refusal(&mut s, "markup.resolve", json!({"markup": id, "reason": "z".repeat(300)})).contains("280"));
    assert!(refusal(&mut s, "markup.edit", json!({"markup": id, "text": "Changed."})).contains("only the markup's maker"));
    run(&mut s, "markup.edit", json!({"markup": id, "text": "Changed.", "by": "Reviewer"}));
    assert_eq!(listed(&mut s)[0]["note"], "Changed.");
    // An agent may pin it again.
    run(&mut s, "markup.edit", json!({"markup": id, "at": [1.0, 2.0, 3.0]}));
    assert!(close(&listed(&mut s)[0]["anchor"]["at"], [1.0, 2.0, 3.0]));
}

#[test]
fn a_picture_is_attached_listed_and_taken_off() {
    let (mut s, dir) = session("pictures");
    let id = run(&mut s, "markup.add", json!({"at": [0.0, 0.0, 0.0], "text": "See the picture."}))["markup"].as_u64().unwrap();
    let png = [0x89u8, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0];
    let shot = dir.join("view.png");
    std::fs::write(&shot, png).unwrap();
    let r = run(&mut s, "markup.image", json!({"markup": id, "file": shot.to_string_lossy(), "name": "screenshot"}));
    let file = r["image"].as_str().unwrap().to_string();
    // The bytes are the design's own entry, never a file beside it, never text.
    assert_eq!(s.doc.markup_images[&file].as_bytes(), png);
    assert!(!dir.join("part.sc.markups").join(&file).exists());
    let jpg = dir.join("photo.jpg");
    std::fs::write(&jpg, [0xFF, 0xD8, 0xFF, 0xE0, 1, 2]).unwrap();
    run(&mut s, "markup.image", json!({"markup": id, "file": jpg.to_string_lossy()}));
    let images = listed(&mut s)[0]["images"].as_array().cloned().unwrap();
    assert_eq!(images.len(), 2);
    assert_eq!(images[0]["name"], "screenshot");
    assert_eq!(images[1]["name"], "photo.jpg");
    assert_eq!(images[0]["in_design"], true);
    // A container saves them as parts, and they open again.
    let saved = solidcraft_io::write_design_container(&s.doc).unwrap();
    assert_eq!(solidcraft_io::read_design(&saved).unwrap().markup_images, s.doc.markup_images);
    // Not a picture, Base64 text, two sources, or nothing.
    let gif = dir.join("x.gif");
    std::fs::write(&gif, b"GIF89a").unwrap();
    assert!(refusal(&mut s, "markup.image", json!({"markup": id, "file": gif.to_string_lossy()})).contains("PNG or a JPEG"));
    // Base64 text is no way in: `data` is not a parameter.
    refusal(&mut s, "markup.image", json!({"markup": id, "data": solidcraft_doc::canvas::base64_encode(&png)}));
    assert!(refusal(&mut s, "markup.image", json!({"markup": id, "file": shot.to_string_lossy(), "remove": file})).contains("one of"));
    assert!(refusal(&mut s, "markup.image", json!({"markup": id})).contains("one of"));
    run(&mut s, "markup.image", json!({"markup": id, "remove": file}));
    assert!(!s.doc.markup_images.contains_key(&file));
    assert_eq!(listed(&mut s)[0]["images"].as_array().unwrap().len(), 1);
    // Deleting the markup takes its pictures out of the design.
    let left = listed(&mut s)[0]["images"][0]["file"].as_str().unwrap().to_string();
    assert!(s.doc.markup_images.contains_key(&left));
    run(&mut s, "markup.delete", json!({"markup": id}));
    assert!(s.doc.markup_images.is_empty());
}

/// Attaching a picture is one undo step on the design, as inserting a canvas is: undo takes its
/// bytes out again, and the set's record then says the design does not hold it.
#[test]
fn attaching_a_picture_is_an_undo_step() {
    let (mut s, dir) = session("picture-undo");
    let id = run(&mut s, "markup.add", json!({"at": [0.0, 0.0, 0.0], "text": "Undo me."}))["markup"].as_u64().unwrap();
    let shot = dir.join("view.png");
    std::fs::write(&shot, [0x89u8, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1]).unwrap();
    run(&mut s, "markup.image", json!({"markup": id, "file": shot.to_string_lossy()}));
    assert_eq!(s.doc.markup_images.len(), 1);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.markup_images.is_empty());
    assert_eq!(listed(&mut s)[0]["images"][0]["in_design"], false);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(listed(&mut s)[0]["images"][0]["in_design"], true);
}

/// The window and an agent, each with its own session on the design, add at once.
#[test]
fn two_writers_at_once_lose_nothing() {
    let (s, _dir) = session("writers");
    let path = s.path.clone().unwrap();
    const EACH: usize = 20;
    let writer = |who: &'static str| {
        let path = path.clone();
        std::thread::spawn(move || {
            let mut s = Session { path: Some(path), ..Default::default() };
            for i in 0..EACH {
                run(&mut s, "markup.add", json!({"at": [i as f64, 0.0, 0.0], "text": format!("{who} {i}"), "by": who}));
            }
        })
    };
    let (a, b) = (writer("window"), writer("agent"));
    a.join().unwrap();
    b.join().unwrap();
    let mut s = s;
    let rows = listed(&mut s);
    assert_eq!(rows.len(), 2 * EACH);
    let mut ids: Vec<u64> = rows.iter().map(|m| m["id"].as_u64().unwrap()).collect();
    ids.dedup();
    assert_eq!(ids.len(), 2 * EACH);
    for who in ["window", "agent"] {
        assert_eq!(rows.iter().filter(|m| m["by"] == who).count(), EACH);
    }
}

#[test]
fn a_set_from_a_newer_solidcraft_is_refused_and_kept() {
    let (mut s, dir) = session("newer");
    let set = dir.join("part.sc.markups.json");
    let newer = r#"{"format":2,"next_id":1,"markups":[],"areas":[]}"#;
    std::fs::write(&set, newer).unwrap();
    assert!(refusal(&mut s, "markup.list", json!({})).contains("newer SolidCraft"));
    assert!(refusal(&mut s, "markup.add", json!({"at": [0.0, 0.0, 0.0], "text": "x"})).contains("newer SolidCraft"));
    assert_eq!(std::fs::read_to_string(&set).unwrap(), newer);
}

#[test]
fn a_design_with_no_file_needs_a_set_and_a_set_is_a_markups_file() {
    let mut s = Session::default();
    assert!(refusal(&mut s, "markup.list", json!({})).contains("save it first"));
    assert!(refusal(&mut s, "markup.list", json!({"set": "/tmp/notes.json"})).contains(".markups.json"));
    let (_, dir) = session("explicit");
    let set = dir.join("review.markups.json").to_string_lossy().to_string();
    run(&mut s, "markup.add", json!({"set": set, "at": [0.0, 0.0, 0.0], "text": "In a named set."}));
    assert_eq!(run(&mut s, "markup.list", json!({"set": set}))["markups"].as_array().unwrap().len(), 1);
}

/// Every markup command, with each hostile value in each key it reads and as the whole call, on a
/// design with a set: refused or done, never a crash.
#[test]
fn hostile_markup_params_never_panic() {
    let (mut start, _dir) = session("hostile");
    run(&mut start, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Box"}));
    let id = run(&mut start, "markup.add", json!({"body": "Box", "at": [5.0, 5.0, 10.0], "text": "Seed."}))["markup"].as_u64().unwrap();
    // Each call starts from the seed set, so the calls that write leave the next one a set its size.
    let set_file = format!("{}.markups.json", start.path.clone().unwrap());
    let seed = std::fs::read(&set_file).unwrap();
    let fresh = |start: &Session| {
        std::fs::write(&set_file, &seed).unwrap();
        let mut s = start.scratch();
        s.path = start.path.clone();
        s
    };
    let keys =
        ["set", "markup", "text", "by", "reason", "status", "face", "edge", "body", "at", "feature", "occurrence", "view", "file", "name", "remove"];
    let commands = [
        "markup.list",
        "markup.add",
        "markup.edit",
        "markup.reply",
        "markup.image",
        "markup.resolve",
        "markup.reject",
        "markup.reopen",
        "markup.delete",
    ];
    let mut values = crate::tests::hostile_values();
    values.extend([
        json!("../../../etc/passwd"),
        json!("x.markups.json"),
        json!("/"),
        json!("\u{0}"),
        json!([0, 0]),
        json!([1, 2, 3, 4]),
        json!(u64::MAX),
        json!("ffffffffffffffffffffffffffffffff"),
        json!({"target": [0, 0, 0], "yaw": 1e308, "pitch": 0, "distance": -1}),
        json!("x".repeat(10_000)),
    ]);
    let mut internal = Vec::new();
    for cmd in commands {
        for k in keys {
            for v in &values {
                // Each value alone, and beside a call that is otherwise good.
                for p in [json!({ k: v.clone() }), {
                    let mut p = json!({"markup": id, "text": "ok", "reason": "ok", "at": [5.0, 5.0, 10.0]});
                    p[k] = v.clone();
                    p
                }] {
                    // Never write outside the test's folder.
                    if k == "set" && v.as_str().is_some_and(|t| t.ends_with(".markups.json")) {
                        continue;
                    }
                    let mut s = fresh(&start);
                    if let Err(EngineError::Internal(id, msg)) = s.execute(cmd, &p) {
                        internal.push(format!("{id} {p}: {msg}"));
                    }
                }
            }
        }
        for v in &values {
            let mut s = fresh(&start);
            if let Err(EngineError::Internal(id, msg)) = s.execute(cmd, v) {
                internal.push(format!("{id} {v}: {msg}"));
            }
        }
    }
    assert!(internal.is_empty(), "{internal:#?}");
}

/// The state of markup `id` as `markup.list` finds it.
fn state_of(s: &mut Session, id: u64) -> String {
    listed(s).iter().find(|m| m["id"] == json!(id)).and_then(|m| m["found"]["state"].as_str()).unwrap_or_default().to_string()
}

fn mark(s: &mut Session, what: Value) -> u64 {
    run(s, "markup.add", what)["markup"].as_u64().unwrap()
}

#[test]
fn a_markup_on_a_deleted_body_does_not_move_to_a_later_body_of_the_same_name() {
    let (mut s, _dir) = session("reused-name");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "name": "A"}));
    let id = mark(&mut s, json!({"body": "Body1", "text": "n"}));
    run(&mut s, "timeline.delete", json!({"features": ["A"]}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [50, 0, 0], "name": "B"}));
    assert_eq!(s.model.state().bodies[0].name, "Body1");
    assert_eq!(state_of(&mut s, id), "gone");
}

#[test]
fn a_markup_follows_its_body_when_bodies_of_one_feature_are_renamed() {
    let (mut s, _dir) = session("renamed-bodies");
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [20, 0], "p1": [30, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 5}));
    let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(names.len(), 2);
    let face = mark(&mut s, json!({"body": names[0], "at": [5.0, 5.0, 5.0], "text": "face"}));
    let edge = {
        let at = s.model.state().bodies[0].body.exact_bounds().unwrap();
        let at = [(at.min.x + at.max.x) / 2.0, at.min.y, at.max.z];
        let edges = run(&mut s, "model.edges", json!({"body": names[0]}));
        let named = edges["edges"].as_array().unwrap().iter().find_map(|e| {
            let name = e["name"].as_str()?;
            s.execute("markup.add", &json!({"body": names[0], "edge": name, "at": at, "text": "edge"})).ok()
        });
        named.and_then(|v| v["markup"].as_u64()).unwrap()
    };
    let anchored = |s: &mut Session| {
        for id in [face, edge] {
            assert_eq!(state_of(s, id), "anchored", "markup {id}");
        }
    };

    run(&mut s, "body.rename", json!({"body": names[0], "name": "Lid"}));
    anchored(&mut s);
    // What the window selects when the face's pin is clicked.
    let marked = |s: &mut Session| {
        let rows = listed(s);
        let a = rows.iter().find(|m| m["id"] == json!(face)).map(|m| m["anchor"].clone()).unwrap();
        let st = s.model.state();
        let (body, maker) = (a["body"].as_str().unwrap(), a["maker"].as_u64().unwrap());
        crate::marked_body(&s.doc, &st, body, maker, a["face"].as_str(), None, Some([5.0, 5.0, 5.0])).map(|b| b.name.clone())
    };
    assert_eq!(marked(&mut s).as_deref(), Some("Lid"));
    // The other body takes the old name: the face and edge stay where they were marked.
    run(&mut s, "body.rename", json!({"body": names[1], "name": names[0]}));
    anchored(&mut s);
    assert_eq!(marked(&mut s).as_deref(), Some("Lid"));
}

#[test]
fn a_markup_on_a_face_stays_on_it_when_its_body_is_joined_into_another() {
    let (mut s, _dir) = session("joined");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Base"}));
    run(&mut s, "solid.box", json!({"corner": [10, 0, 0], "length": 5, "width": 5, "height": 5, "body_name": "Peg"}));
    let id = mark(&mut s, json!({"body": "Peg", "at": [15.0, 2.0, 2.0], "text": "end"}));
    run(&mut s, "solid.combine", json!({"target": "Base", "tools": ["Peg"], "operation": "join"}));
    assert_eq!(s.model.state().bodies.len(), 1);
    assert_eq!(state_of(&mut s, id), "anchored");
}

#[test]
fn a_markup_on_a_joined_face_is_not_given_to_a_far_body_of_the_same_feature() {
    let (mut s, _dir) = session("joined-sibling");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 8, "corner": [40, 0, 0], "body_name": "Base"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [30, 0], "p1": [40, 10]}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 20], "p1": [10, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 5, "operation": "new_body"}));
    let beside_base = s
        .model
        .state()
        .bodies
        .iter()
        .find(|b| b.name != "Base" && b.body.exact_bounds().is_ok_and(|bb| bb.min.x > 20.0 && bb.min.y < 15.0))
        .map(|b| b.name.clone())
        .unwrap();
    let id = mark(&mut s, json!({"body": beside_base, "at": [35.0, 5.0, 5.0], "text": "top"}));
    run(&mut s, "solid.combine", json!({"target": "Base", "tools": [beside_base], "operation": "join"}));
    let row = listed(&mut s).into_iter().find(|m| m["id"] == json!(id)).unwrap();
    assert_eq!(row["found"]["state"], "anchored", "{}", row["found"]);
    // Base, and the two bodies of the extrude the marked one left.
    assert_eq!(s.model.state().bodies.len(), 3);
}

#[test]
fn a_markup_on_a_selected_mesh_body_is_found() {
    let (mut s, dir) = session("mesh-body");
    let stl = dir.join("cube.stl").to_string_lossy().to_string();
    let mut cube = Session::default();
    run(&mut cube, "solid.box", json!({"length": 20, "width": 20, "height": 20}));
    run(&mut cube, "file.export", json!({"path": stl}));
    run(&mut s, "file.insert_mesh", json!({"path": stl}));
    let name = s.model.state().bodies[0].name.clone();
    run(&mut s, "select.set", json!({"items": [{"type": "body", "name": name}]}));
    let id = mark(&mut s, json!({"text": "Too coarse."}));
    assert_eq!(state_of(&mut s, id), "anchored");
}

#[test]
fn a_markup_on_a_body_converted_to_sheet_metal_stays_on_it() {
    let (mut s, _dir) = session("converted");
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 2, "body_name": "Plate"}));
    let id = mark(&mut s, json!({"body": "Plate", "text": "Too thin."}));
    run(&mut s, "sheet.convert", json!({"body": "Plate", "face": [50, 30, 2]}));
    assert_eq!(state_of(&mut s, id), "anchored");
    let maker = listed(&mut s)[0]["anchor"]["maker"].as_u64().unwrap();
    let st = s.world_state().unwrap();
    assert_eq!(crate::marked_body(&s.doc, &st, "Plate", maker, None, None, None).map(|b| b.name.as_str()), Some("Plate"));
}

/// A plate 60 × 40 × 10 with a ⌀10 hole at [20, 20], a ⌀9.8 pin in the hole and a stop 0.3 mm
/// from the plate's side: the design of #39287.
fn plate_pin_and_stop() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "body_name": "Plate", "name": "Plate"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"diameter": 10, "height": 10, "base": [20, 20, 0], "operation": "cut", "targets": ["Plate"], "name": "Hole"}),
    );
    run(
        &mut s,
        "solid.cylinder",
        json!({"diameter": 9.8, "height": 20, "base": [20, 20, -5], "operation": "new_body", "body_name": "Pin", "name": "Pin"}),
    );
    run(
        &mut s,
        "solid.box",
        json!({"corner": [60.3, 0, 0], "length": 10, "width": 40, "height": 10, "operation": "new_body", "body_name": "Stop", "name": "Stop"}),
    );
    s
}

/// The issue's three measurements of [`plate_pin_and_stop`].
fn keep_the_three(s: &mut Session) {
    let face = |body: &str, at: [f64; 3]| json!({"type": "face", "body": body, "at": at});
    let kept = [
        ("Pin gap", "distance", json!([face("Pin", [24.9, 20.0, 5.0]), face("Plate", [25.0, 20.0, 5.0])])),
        ("Stop gap", "distance", json!([face("Plate", [60.0, 20.0, 5.0]), face("Stop", [60.3, 20.0, 5.0])])),
        ("Pin diameter", "diameter", json!([face("Pin", [24.9, 20.0, 5.0])])),
    ];
    for (name, value, items) in kept {
        run(s, "measurement.add", json!({"name": name, "value": value, "items": items}));
    }
}

fn kept(s: &mut Session) -> Vec<Value> {
    run(s, "measurement.list", json!({}))["measurements"].as_array().cloned().unwrap()
}

/// The number of each kept measurement, in the order they were kept (`None`: it has none), and its
/// state. One with no number says why, and has none under any key.
fn numbers(s: &mut Session) -> Vec<(Option<f64>, String)> {
    kept(s)
        .iter()
        .map(|m| {
            let n = ["mm", "deg", "mm2", "mm3"].iter().find_map(|k| m.get(*k)).map(|v| v.as_f64().unwrap());
            let state = m["state"].as_str().unwrap().to_string();
            assert_eq!(n.is_some(), state == "ok", "{m}");
            assert_eq!(m.get("why").is_some(), state != "ok", "{m}");
            assert!(state == "ok" || ["exact", "from", "to"].iter().all(|k| m.get(*k).is_none()), "{m}");
            (n, state)
        })
        .collect()
}

#[track_caller]
fn assert_numbers(s: &mut Session, want: &[f64]) {
    let got = numbers(s);
    assert_eq!(got.len(), want.len(), "{got:?}");
    for ((n, _), w) in got.iter().zip(want) {
        assert!(n.is_some_and(|n| (n - w).abs() < 1e-6), "{got:?}, not {want:?}");
    }
}

/// The table of #39287: ⌀10 less ⌀9.8 leaves a gap of 0.1 mm all round, ⌀9.6 one of 0.2 mm, and
/// the stop, which the pin does not touch, keeps its 0.3 mm.
#[test]
fn kept_measurements_follow_an_edit_and_are_saved_with_the_design_but_not_their_numbers() {
    let mut s = plate_pin_and_stop();
    assert!(serde_json::to_value(&*s.doc).unwrap().get("measurements").is_none(), "none kept, nothing written");
    keep_the_three(&mut s);
    assert_numbers(&mut s, &[0.1, 0.3, 9.8]);
    let rows = kept(&mut s);
    assert!(rows.iter().all(|m| m["exact"] == true), "{rows:?}");
    assert!((rows[0]["to"][0].as_f64().unwrap() - rows[0]["from"][0].as_f64().unwrap()).abs() <= 0.1 + 1e-9, "{}", rows[0]);
    assert_eq!(rows[0]["items"][0]["body"], "Pin", "{}", rows[0]);

    // Reading the list changes nothing: no undo step, the same design.
    let (undo, doc) = (s.undo.len(), s.doc.clone());
    kept(&mut s);
    assert_eq!(s.undo.len(), undo);
    assert!(std::sync::Arc::ptr_eq(&doc, &s.doc));

    run(&mut s, "timeline.edit", json!({"feature": "Pin", "set": {"radius": "4.8"}}));
    assert_numbers(&mut s, &[0.2, 0.3, 9.6]);

    // Saved, closed and opened: the same measurements and the same numbers, measured again. The
    // file holds what is measured and no number.
    let bytes = solidcraft_io::write_design_container(&s.doc).unwrap();
    let doc = solidcraft_io::read_design(&bytes).unwrap();
    assert_eq!(doc.measurements, s.doc.measurements);
    let saved = serde_json::to_value(&doc.measurements).unwrap();
    assert!(saved[0].as_object().unwrap().keys().all(|k| ["id", "name", "value", "items", "param", "after"].contains(&k.as_str())), "{saved}");
    let mut opened = Session::new(doc);
    assert_numbers(&mut opened, &[0.2, 0.3, 9.6]);
    assert_eq!(kept(&mut opened), kept(&mut s));

    // Undoing takes back the edit, then the last measurement.
    run(&mut s, "edit.undo", json!({}));
    assert_numbers(&mut s, &[0.1, 0.3, 9.8]);
    run(&mut s, "edit.undo", json!({}));
    assert_numbers(&mut s, &[0.1, 0.3]);
    run(&mut s, "edit.redo", json!({}));
    assert_numbers(&mut s, &[0.1, 0.3, 9.8]);
}

#[test]
fn a_kept_measurement_waits_for_a_suppressed_body_and_is_lost_with_a_deleted_one() {
    let mut s = plate_pin_and_stop();
    keep_the_three(&mut s);
    let states = |s: &mut Session| numbers(s).into_iter().map(|(_, state)| state).collect::<Vec<_>>();
    let why = |s: &mut Session, i: usize| kept(s)[i]["why"].as_str().unwrap().to_string();

    run(&mut s, "timeline.suppress", json!({"features": ["Pin"], "suppressed": true}));
    assert_eq!(states(&mut s), ["not_now", "ok", "not_now"]);
    assert_eq!(why(&mut s, 0), "the body `Pin` this face was on is made by `Pin`, which is suppressed");
    run(&mut s, "timeline.suppress", json!({"features": ["Pin"], "suppressed": false}));
    assert_numbers(&mut s, &[0.1, 0.3, 9.8]);

    // The hole's face alone: the plate is still there.
    run(&mut s, "timeline.suppress", json!({"features": ["Hole"], "suppressed": true}));
    assert_eq!(states(&mut s), ["not_now", "ok", "ok"]);
    assert_eq!(why(&mut s, 0), "the face of `Plate` is made by `Hole`, which is suppressed");
    let items = kept(&mut s)[0]["items"].clone();
    assert_eq!((&items[0]["state"], &items[1]["state"]), (&json!("ok"), &json!("not_now")), "{items}");
    run(&mut s, "timeline.suppress", json!({"features": ["Hole"], "suppressed": false}));

    run(&mut s, "timeline.rollback", json!({"position": 2}));
    assert_eq!(states(&mut s), ["not_now", "not_now", "not_now"]);
    assert!(why(&mut s, 1).contains("history marker"), "{}", why(&mut s, 1));
    run(&mut s, "timeline.rollback", json!({"position": "end"}));
    assert_numbers(&mut s, &[0.1, 0.3, 9.8]);

    run(&mut s, "timeline.delete", json!({"features": ["Hole"]}));
    assert_eq!(states(&mut s), ["lost", "ok", "ok"]);
    assert_eq!(why(&mut s, 0), "the face of `Plate` no longer exists");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "timeline.delete", json!({"features": ["Pin"]}));
    assert_eq!(states(&mut s), ["lost", "ok", "lost"]);
    assert_eq!(why(&mut s, 2), "the body `Pin` this face was on no longer exists");

    // A body another feature makes does not take the name's measurements over.
    run(
        &mut s,
        "solid.cylinder",
        json!({"diameter": 9.6, "height": 20, "base": [20, 20, -5], "operation": "new_body", "body_name": "Pin", "name": "Other pin"}),
    );
    assert_eq!(states(&mut s), ["lost", "ok", "lost"]);

    // Picked again, under its own name and id. Renaming one that is lost works too.
    let ids: Vec<u64> = kept(&mut s).iter().map(|m| m["id"].as_u64().unwrap()).collect();
    let pin = json!({"type": "face", "body": "Pin", "at": [24.8, 20.0, 5.0]});
    let r = run(&mut s, "measurement.edit", json!({"measurement": ids[2], "items": [pin]}));
    assert_eq!((&r["id"], &r["name"], &r["state"]), (&json!(ids[2]), &json!("Pin diameter"), &json!("ok")), "{r}");
    assert!((r["mm"].as_f64().unwrap() - 9.6).abs() < 1e-6, "{r}");
    let r = run(&mut s, "measurement.edit", json!({"measurement": ids[0], "name": "Old pin gap"}));
    assert_eq!((&r["name"], &r["state"]), (&json!("Old pin gap"), &json!("lost")), "{r}");
    assert_eq!(run(&mut s, "measurement.delete", json!({"measurement": ids[0]})), json!({"deleted": ids[0]}));
    assert_eq!(states(&mut s), ["ok", "ok"]);
    let gone = refusal(&mut s, "measurement.delete", json!({"measurement": ids[0]}));
    assert!(gone.contains("no measurement"), "{gone}");
}

/// A body renamed keeps its measurements. One whose body a lower pattern count removed is lost, and
/// stays lost when another body of that pattern is given the name.
#[test]
fn a_kept_measurement_follows_its_body_and_never_another_one_given_its_name() {
    let mut s = plate_pin_and_stop();
    keep_the_three(&mut s);
    run(&mut s, "body.rename", json!({"body": "Pin", "name": "Dowel"}));
    assert_numbers(&mut s, &[0.1, 0.3, 9.8]);
    assert_eq!(kept(&mut s)[2]["items"][0]["body"], "Dowel");

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block", "name": "Block"}));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Block"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20, "name": "Row"}));
    let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    let copies: Vec<&String> = names.iter().filter(|n| *n != "Block").collect();
    assert_eq!(copies.len(), 2, "{names:?}");
    let top = json!({"type": "face", "body": copies[1], "at": [45.0, 5.0, 10.0]});
    run(&mut s, "measurement.add", json!({"value": "area", "items": [top]}));
    assert_numbers(&mut s, &[100.0]);
    run(&mut s, "timeline.edit", json!({"feature": "Row", "set": {"pattern.count1": "2"}}));
    assert_eq!(numbers(&mut s)[0].1, "lost", "{:?}", kept(&mut s));
    run(&mut s, "body.rename", json!({"body": copies[0], "name": copies[1]}));
    assert_eq!(numbers(&mut s)[0].1, "lost", "{:?}", kept(&mut s));
}

/// One copy of a pattern is not another: with the copy measured gone, its distance, its volume and
/// its face are lost, though one copy is left and stands where the measured one did. Put back, it
/// is measured.
#[test]
fn a_kept_measurement_never_takes_another_copy_of_a_pattern_for_its_own() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block", "name": "Block"}));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Block"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20, "name": "Row"}));
    let last = s.model.state().bodies.iter().find(|b| b.body.exact_bounds().unwrap().min.x > 30.0).unwrap().name.clone();
    // A pocket in the first copy only: the two have volumes of their own.
    let first = s.model.state().bodies.iter().find(|b| (b.body.exact_bounds().unwrap().min.x - 20.0).abs() < 1e-6).unwrap().name.clone();
    run(
        &mut s,
        "solid.box",
        json!({"corner": [22, 2, 5], "length": 4, "width": 4, "height": 5, "operation": "cut", "targets": [first], "name": "Pocket"}),
    );
    // And a post 50 mm from the last copy, 70 mm from the one before.
    let post = json!({"corner": [100, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new_body", "body_name": "Post", "name": "Post"});
    run(&mut s, "solid.box", post);
    let whole = |body: &str| json!({"type": "body", "body": body});
    run(&mut s, "measurement.add", json!({"value": "distance", "items": [whole(&last), whole("Post")]}));
    run(&mut s, "measurement.add", json!({"value": "volume", "items": [whole(&last)]}));
    run(&mut s, "measurement.add", json!({"value": "area", "items": [{"type": "face", "body": last, "at": [50.0, 5.0, 5.0]}]}));
    assert_numbers(&mut s, &[50.0, 1000.0, 100.0]);
    let states = |s: &mut Session| numbers(s).into_iter().map(|(_, state)| state).collect::<Vec<_>>();
    run(&mut s, "timeline.edit", json!({"feature": "Row", "set": {"pattern.count1": "2"}}));
    assert_eq!(s.model.state().bodies.len(), 3);
    assert_eq!(states(&mut s), ["lost"; 3], "{:?}", kept(&mut s));
    run(&mut s, "timeline.edit", json!({"feature": "Row", "set": {"pattern.spacing1": "40"}}));
    assert_eq!(states(&mut s), ["lost"; 3], "{:?}", kept(&mut s));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "timeline.edit", json!({"feature": "Row", "set": {"pattern.count1": "3"}}));
    assert_numbers(&mut s, &[50.0, 1000.0, 100.0]);
}

/// The name of a suppressed body is free, and another body can take it. Each measurement stays with
/// its own body, the suppressed one's waiting for it, also when the suppressed body comes back and
/// one of the two has to take another name: the one built later, here once the one and once the
/// other.
#[test]
fn a_kept_measurement_finds_its_body_again_when_another_took_its_name() {
    for (hidden, other, waiting) in [("Pin", "Stop", ["not_now", "ok", "not_now"]), ("Stop", "Pin", ["ok", "not_now", "ok"])] {
        let mut s = plate_pin_and_stop();
        keep_the_three(&mut s);
        let states = |s: &mut Session| numbers(s).into_iter().map(|(_, state)| state).collect::<Vec<_>>();
        run(&mut s, "timeline.suppress", json!({"features": [hidden], "suppressed": true}));
        run(&mut s, "body.rename", json!({"body": other, "name": hidden}));
        assert_eq!(states(&mut s), waiting, "{:?}", kept(&mut s));

        run(&mut s, "timeline.suppress", json!({"features": [hidden], "suppressed": false}));
        assert_numbers(&mut s, &[0.1, 0.3, 9.8]);
        let state = s.model.state();
        let named = |at: &dyn Fn(Vec3) -> bool| state.bodies.iter().find(|b| at(b.body.exact_bounds().unwrap().min)).unwrap().name.clone();
        let (pin, stop) = (named(&|min| min.z < -4.0), named(&|min| min.x > 60.0));
        assert_ne!(pin, stop);
        let rows = kept(&mut s);
        assert_eq!((&rows[2]["items"][0]["body"], &rows[1]["items"][1]["body"]), (&json!(pin), &json!(stop)), "{rows:?}");
        run(&mut s, "timeline.edit", json!({"feature": "Pin", "set": {"radius": "4.8"}}));
        assert_numbers(&mut s, &[0.2, 0.3, 9.6]);
        for _ in 0..2 {
            run(&mut s, "edit.undo", json!({}));
        }
        assert_eq!(states(&mut s), waiting, "{:?}", kept(&mut s));
        for _ in 0..2 {
            run(&mut s, "edit.undo", json!({}));
        }
        assert_numbers(&mut s, &[0.1, 0.3, 9.8]);
    }
}

/// Two placements of one component are two things: each measurement stays with the placement it
/// was picked in, follows it where it moves, and is lost with it.
#[test]
fn a_kept_measurement_stays_with_its_placement_of_a_component() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Base", "name": "Base"}));
    let made = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    let (component, first) = (made["component"].clone(), made["occurrence"].as_u64().unwrap());
    run(
        &mut s,
        "solid.box",
        json!({"corner": [20, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new_body", "body_name": "Cube", "name": "Cube"}),
    );
    run(&mut s, "component.activate", json!({"component": 0}));
    let second = run(&mut s, "occurrence.copy", json!({"component": component, "translate": [30, 0, 0]}))["occurrence"].as_u64().unwrap();
    let world = s.world_state().unwrap();
    let at = |x: f64| world.bodies.iter().find(|b| (b.body.exact_bounds().unwrap().min.x - x).abs() < 1e-6).unwrap().name.clone();
    let (near, far) = (at(20.0), at(50.0));
    let side = |body: &str, x: f64| json!({"type": "face", "body": body, "at": [x, 5.0, 5.0]});
    for (body, x) in [(&near, 20.0), (&far, 50.0)] {
        run(&mut s, "measurement.add", json!({"value": "distance", "items": [side("Base", 10.0), side(body, x)]}));
    }
    assert_numbers(&mut s, &[10.0, 40.0]);
    assert_eq!(kept(&mut s)[1]["items"][1]["occurrence"], json!([second]));

    // A move not captured yet counts as well: the value is of what is shown.
    run(&mut s, "occurrence.move", json!({"occurrence": second, "translate": [7, 0, 0], "capture": false}));
    assert_numbers(&mut s, &[10.0, 47.0]);
    run(&mut s, "component.capture_position", json!({}));
    run(&mut s, "occurrence.move", json!({"occurrence": first, "translate": [2, 0, 0], "capture": true}));
    assert_numbers(&mut s, &[12.0, 47.0]);
    // The part made longer in its own component: both placements' sides move with it.
    let far_side = side(&near, 32.0);
    run(&mut s, "measurement.add", json!({"name": "Part length", "value": "distance", "items": [side(&near, 22.0), far_side]}));
    run(&mut s, "timeline.edit", json!({"feature": "Cube", "set": {"length": "12"}}));
    assert_numbers(&mut s, &[12.0, 47.0, 12.0]);

    run(&mut s, "selection.delete", json!({"occurrences": [second]}));
    let rows = kept(&mut s);
    assert_eq!((&rows[0]["state"], &rows[1]["state"]), (&json!("ok"), &json!("lost")), "{rows:?}");
    assert!(rows[1]["why"].as_str().unwrap().contains("was removed from the assembly"), "{}", rows[1]);
    run(&mut s, "edit.undo", json!({}));
    assert_numbers(&mut s, &[12.0, 47.0, 12.0]);

    // Put into another component, the placement has another path and keeps its measurements.
    let outer = run(&mut s, "component.create", json!({"name": "Assembly", "grounded": false}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.reparent", json!({"occurrence": second, "parent": outer["component"]}));
    assert_numbers(&mut s, &[12.0, 47.0, 12.0]);
    assert_eq!(kept(&mut s)[1]["items"][1]["occurrence"], json!([outer["occurrence"], second]));
}

/// A part in a subassembly placed twice is there twice, by the same occurrence of it. Each
/// measurement is lost with its placement of the subassembly and never read at the other one, also
/// when the part itself is taken out of the subassembly.
#[test]
fn a_kept_measurement_in_a_subassembly_placed_twice_stays_with_its_placement() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Base", "name": "Base"}));
    let unit = run(&mut s, "component.create", json!({"name": "Unit", "grounded": false}));
    let part = run(&mut s, "component.create", json!({"name": "Part", "parent": unit["component"], "grounded": false}));
    run(
        &mut s,
        "solid.box",
        json!({"corner": [20, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new_body", "body_name": "Cube", "name": "Cube"}),
    );
    run(&mut s, "component.activate", json!({"component": 0}));
    let (first, cube) = (unit["occurrence"].as_u64().unwrap(), part["occurrence"].as_u64().unwrap());
    let copied = run(&mut s, "occurrence.copy", json!({"component": unit["component"], "translate": [30, 0, 0]}));
    let second = copied["occurrence"].as_u64().unwrap();
    let world = s.world_state().unwrap();
    let at = |x: f64| world.bodies.iter().find(|b| (b.body.exact_bounds().unwrap().min.x - x).abs() < 1e-6).unwrap().name.clone();
    let side = |body: &str, x: f64| json!({"type": "face", "body": body, "at": [x, 5.0, 5.0]});
    for x in [20.0, 50.0] {
        run(&mut s, "measurement.add", json!({"value": "distance", "items": [side("Base", 10.0), side(&at(x), x)]}));
    }
    assert_numbers(&mut s, &[10.0, 40.0]);
    assert_eq!(kept(&mut s)[1]["items"][1]["occurrence"], json!([second, cube]));

    for (gone, stays, n) in [(first, 1, 40.0), (second, 0, 10.0)] {
        run(&mut s, "selection.delete", json!({"occurrences": [gone]}));
        let got = numbers(&mut s);
        assert!(got[stays].0.is_some_and(|got| (got - n).abs() < 1e-6), "{got:?}");
        assert_eq!(got[1 - stays].1, "lost", "{got:?}");
        run(&mut s, "edit.undo", json!({}));
        assert_numbers(&mut s, &[10.0, 40.0]);
    }

    // The part taken out of the unit from its second place: it is there, and nowhere in the first.
    run(&mut s, "occurrence.reparent", json!({"occurrence": cube, "path": [second, cube], "parent": 0}));
    let got = numbers(&mut s);
    assert_eq!(got[0].1, "lost", "{got:?}");
    assert!(got[1].0.is_some_and(|n| (n - 40.0).abs() < 1e-6), "{got:?}");
    assert_eq!(kept(&mut s)[1]["items"][1]["occurrence"], json!([cube]));
    run(&mut s, "edit.undo", json!({}));
    assert_numbers(&mut s, &[10.0, 40.0]);
}

/// Bodies made into components keep the measurements kept before.
#[test]
fn a_kept_measurement_survives_its_bodies_becoming_components() {
    let mut s = plate_pin_and_stop();
    keep_the_three(&mut s);
    let made = run(&mut s, "component.from_bodies", json!({"bodies": ["Plate", "Pin"]}));
    assert_numbers(&mut s, &[0.1, 0.3, 9.8]);
    // Placed once more, the body measured is still the one at its first place: lost with it.
    let pin = made["components"][1]["component"].clone();
    let first = kept(&mut s)[2]["items"][0]["occurrence"][0].as_u64().unwrap();
    run(&mut s, "occurrence.copy", json!({"component": pin, "translate": [0, 0, 50]}));
    assert_numbers(&mut s, &[0.1, 0.3, 9.8]);
    run(&mut s, "selection.delete", json!({"occurrences": [first]}));
    let rows = kept(&mut s);
    assert_eq!((&rows[0]["state"], &rows[2]["state"]), (&json!("lost"), &json!("lost")), "{rows:?}");
    run(&mut s, "edit.undo", json!({}));
    // Taken out of the component again from its first place: measured there, and gone from the other.
    let second = s.doc.occurrences.iter().map(|o| o.id).max().unwrap();
    let world = s.world_state().unwrap();
    let upper = world.bodies.iter().find(|b| b.body.exact_bounds().unwrap().min.z > 40.0).unwrap().name.clone();
    run(&mut s, "measurement.add", json!({"value": "volume", "items": [{"type": "body", "body": upper}]}));
    assert_eq!(kept(&mut s)[3]["items"][0]["occurrence"], json!([second]));
    run(&mut s, "component.move_bodies", json!({"bodies": ["Pin"], "component": 0, "from_path": [first]}));
    let rows = kept(&mut s);
    assert_eq!(rows.iter().map(|m| m["state"].as_str().unwrap()).collect::<Vec<_>>(), ["ok", "ok", "ok", "lost"], "{rows:?}");
    assert!(rows[2]["items"][0].get("occurrence").is_none(), "{}", rows[2]);
    // The step that moved the body taken back: where it was picked.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(kept(&mut s)[2]["items"][0]["occurrence"], json!([first]));
}

/// A flat surface 20 × 10 (`h`) at the origin, `Sheet`, whose four edges have one name: which of them was
/// picked is told by the point alone. With a component `Part` that stands 100, 5 mm off.
fn sheet_and_part() -> Session {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [100, 5, 0]}));
    run(&mut s, "component.capture_position", json!({}));
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "10 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": "h"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "Outline", "body_name": "Sheet", "name": "Sheet"}));
    s
}

/// A step that moves the body measured (into a component, or in place) can be suppressed, rolled
/// back, edited and deleted: the point picked goes with the body, so the edge measured stays the
/// 20 mm one and never becomes one of the 10 mm ones beside it.
#[test]
fn a_kept_measurement_stays_on_its_edge_when_a_step_that_moved_the_body_is_taken_back() {
    let into_part = ("component.move_bodies", json!({"bodies": ["Sheet"], "component": "Part"}), [0.0, 0.0]);
    let in_place = ("solid.move", json!({"bodies": ["Sheet"], "translate": [100, 5, 0]}), [100.0, 5.0]);
    for (command, params, by) in [into_part, in_place] {
        for after in [false, true] {
            let mut s = sheet_and_part();
            let at = if after { [10.0 + by[0], 10.0 + by[1], 0.0] } else { [10.0, 10.0, 0.0] };
            let edge = json!({"value": "length", "items": [{"type": "edge", "body": "Sheet", "at": at}]});
            if !after {
                run(&mut s, "measurement.add", edge.clone());
            }
            run(&mut s, command, params.clone());
            if after {
                run(&mut s, "measurement.add", edge);
            }
            let step = s.doc.features.last().unwrap().id;
            let check = |s: &mut Session, what: &str| {
                let rows = kept(s);
                assert!(rows[0]["mm"].as_f64().is_some_and(|mm| (mm - 20.0).abs() < 1e-6), "{command}, measured after: {after}, {what}: {rows:?}");
            };
            check(&mut s, "there");
            // Read from the file, with the model saved in it.
            let doc = solidcraft_io::read_design(&solidcraft_io::write_design_container(&s.doc).unwrap()).unwrap();
            check(&mut Session::new(doc), "opened");
            run(&mut s, "timeline.suppress", json!({"features": [step], "suppressed": true}));
            check(&mut s, "suppressed");
            run(&mut s, "timeline.suppress", json!({"features": [step], "suppressed": false}));
            check(&mut s, "back");
            let before = s.doc.features.len() - 1;
            run(&mut s, "timeline.rollback", json!({"position": before}));
            check(&mut s, "rolled back");
            run(&mut s, "timeline.rollback", json!({"position": "end"}));
            check(&mut s, "at the end");
            if command == "solid.move" {
                run(&mut s, "timeline.edit", json!({"feature": step, "set": {"translate": ["-9", "3", "0"]}}));
                check(&mut s, "moved elsewhere");
            }
            run(&mut s, "timeline.delete", json!({"features": [step]}));
            check(&mut s, "deleted");
        }
    }
}

/// A body that is joined into another one leaves its faces there: the point goes where the joined
/// body goes from then on.
#[test]
fn a_kept_measurement_follows_the_body_its_own_was_joined_into() {
    let mut s = sheet_and_part();
    let solid =
        |x: f64, name: &str| json!({"corner": [x, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new_body", "body_name": name});
    run(&mut s, "solid.box", solid(200.0, "Block"));
    run(&mut s, "solid.box", solid(210.0, "Ear"));
    run(&mut s, "measurement.add", json!({"value": "area", "items": [{"type": "face", "body": "Ear", "at": [220, 4, 4]}]}));
    run(&mut s, "solid.combine", json!({"target": "Block", "tools": ["Ear"], "operation": "join"}));
    assert_numbers(&mut s, &[100.0]);
    run(&mut s, "component.move_bodies", json!({"bodies": ["Block"], "component": "Part"}));
    let step = s.doc.features.last().unwrap().id;
    assert_numbers(&mut s, &[100.0]);
    assert_eq!(kept(&mut s)[0]["items"][0]["body"], "Block");
    run(&mut s, "timeline.suppress", json!({"features": [step], "suppressed": true}));
    assert_numbers(&mut s, &[100.0]);
}

/// Block 200 to 210 and `Ear` beside it, whose edge at x = 220, z = 12 is in two pieces of one name:
/// 5 mm from y = 0 and 20 mm up to y = 30. The 20 mm one is measured. Whatever moves Block by
/// 17.5 mm along the edge before Ear is on it moves nothing of Ear: with the point taken along, it
/// would lie on the 5 mm piece.
#[test]
fn a_kept_measurement_goes_with_the_body_it_is_on_at_each_step_and_no_other() {
    let solid = |name: &str, at: [f64; 2], size: [f64; 2]| {
        let place = json!({"corner": [at[0], at[1], 0], "length": size[0], "width": 30, "height": size[1]});
        let (mut p, body) = (place, json!({"operation": "new_body", "body_name": name}));
        p.as_object_mut().unwrap().extend(body.as_object().unwrap().clone());
        p
    };
    let ear = |s: &mut Session| {
        run(s, "solid.box", solid("Ear", [210.0, 0.0], [10.0, 12.0]));
        let notch = json!({"corner": [215, 5, 10], "length": 10, "width": 5, "height": 5, "operation": "cut", "targets": ["Ear"]});
        run(s, "solid.box", notch);
        run(s, "measurement.add", json!({"value": "length", "items": [{"type": "edge", "body": "Ear", "at": [220, 20, 12]}]}));
        assert_numbers(s, &[20.0]);
    };
    let face = json!({"value": "area", "items": [{"type": "face", "body": "Ear", "at": [220, 20, 9]}]});
    let block = |s: &mut Session| run(s, "solid.box", solid("Block", [200.0, 17.5], [10.0, 10.0]));
    let moved = |s: &mut Session, body: &str, by: f64| run(s, "solid.move", json!({"bodies": [body], "translate": [0, by, 0]}));
    let join = |s: &mut Session, target: &str, tool: &str| {
        run(s, "solid.combine", json!({"target": target, "tools": [tool], "operation": "join"}));
    };
    #[track_caller]
    fn assert_on_block(s: &mut Session) {
        assert_numbers(s, &[20.0]);
        assert_eq!(kept(s)[0]["items"][0]["body"], "Block");
    }

    // Block moved before Ear was made.
    let mut s = Session::default();
    block(&mut s);
    moved(&mut s, "Block", -17.5);
    ear(&mut s);
    // The whole face there, 30 × 12 less the notch, is found on Block as well.
    run(&mut s, "measurement.add", face);
    join(&mut s, "Block", "Ear");
    assert_numbers(&mut s, &[20.0, 350.0]);
    // From then on Ear goes with it.
    moved(&mut s, "Block", 17.5);
    assert_numbers(&mut s, &[20.0, 350.0]);
    assert_eq!(kept(&mut s)[1]["items"][0]["body"], "Block");

    // Only the upper half of Ear is joined on, after Block moved: the lower one is still there.
    let mut s = Session::default();
    block(&mut s);
    ear(&mut s);
    moved(&mut s, "Block", -17.5);
    let plane = json!({"origin": [0, 0, 5], "normal": [0, 0, 1]});
    run(&mut s, "solid.split_body", json!({"body": "Ear", "plane": plane, "keep_name_at": [215, 20, 2]}));
    assert_numbers(&mut s, &[20.0]);
    let upper = kept(&mut s)[0]["items"][0]["body"].as_str().unwrap().to_string();
    assert_ne!(upper, "Ear");
    moved(&mut s, &upper, 1.0);
    assert_numbers(&mut s, &[20.0]);
    join(&mut s, "Block", &upper);
    assert!(s.model.state().body("Ear").is_some());
    assert_on_block(&mut s);
    moved(&mut s, "Block", 17.5);
    assert_on_block(&mut s);

    // By way of a third body, which moves while Ear is on it and Block does not.
    let mut s = Session::default();
    block(&mut s);
    run(&mut s, "solid.box", solid("Mid", [205.0, 0.0], [5.0, 10.0]));
    ear(&mut s);
    join(&mut s, "Mid", "Ear");
    moved(&mut s, "Block", -17.5);
    moved(&mut s, "Mid", 2.0);
    assert_numbers(&mut s, &[20.0]);
    join(&mut s, "Block", "Mid");
    assert_on_block(&mut s);
}

/// With several edges of one name and none where the one measured was picked, the nearest one is
/// taken only when no other comes near: the 20 mm edge is followed 2 mm, but not 30 mm, where the
/// three others are nearer. Nor is one of two taken that meet where the point is.
#[test]
fn a_kept_measurement_is_lost_where_its_edge_cannot_be_told_from_others_of_its_name() {
    let mut s = sheet_and_part();
    run(&mut s, "measurement.add", json!({"value": "length", "items": [{"type": "edge", "body": "Sheet", "at": [10, 10, 0]}]}));
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "12 mm"}));
    assert_numbers(&mut s, &[20.0]);
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "40 mm"}));
    assert_eq!(numbers(&mut s), [(None, "lost".to_string())]);
    assert!(kept(&mut s)[0]["why"].as_str().unwrap().contains("can't be told"));
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "10 mm"}));
    assert_numbers(&mut s, &[20.0]);
    // The middle of the 10 mm edge, 5 mm up, in a surface 5 mm high: a corner now, on both edges.
    let id = kept(&mut s)[0]["id"].clone();
    run(&mut s, "measurement.edit", json!({"measurement": id, "items": [{"type": "edge", "body": "Sheet", "at": [20, 4, 0]}]}));
    assert_numbers(&mut s, &[10.0]);
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "5 mm"}));
    assert_eq!(numbers(&mut s), [(None, "lost".to_string())]);
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "10 mm"}));
    // An edge picked in a corner, where it meets another of its name, is that edge all the same.
    let mut picked = Vec::new();
    for index in 0..4 {
        let length = run(&mut s, "inspect.measure", json!({"items": [{"type": "edge", "body": "Sheet", "index": index}]}));
        let length = length["items"][0]["length_mm"].as_f64().unwrap();
        for corner in [[0, 0, 0], [20, 0, 0], [20, 10, 0], [0, 10, 0]] {
            let edge = json!({"type": "edge", "body": "Sheet", "index": index, "at": corner});
            if s.execute("measurement.add", &json!({"value": "length", "items": [edge]})).is_ok() {
                picked.push(length);
            }
        }
    }
    assert_eq!(picked.len(), 8, "each edge has two corners");
    assert_numbers(&mut s, &[&[10.0], picked.as_slice()].concat());
}

/// Convert to Sheet Metal makes the body anew, here a 100 × 60 × 2 mm plate as a sheet of its rule's
/// 2.5 mm: one measured before it is measured as the sheet, also when the sheet is renamed, and as
/// itself with the conversion suppressed. A converted body that
/// takes the name of a suppressed one never takes its measurements, and the suppressed one is
/// measured again when it is back, whichever of the two then has to take another name.
#[test]
fn a_kept_measurement_follows_the_sheet_its_own_body_became_and_no_other() {
    let volumes = |s: &mut Session| kept(s).iter().map(|m| m["mm3"].as_f64().map(|v| (v * 1e3).round() / 1e3)).collect::<Vec<_>>();
    let volume = |body: &str| json!({"value": "volume", "items": [{"type": "body", "body": body}]});
    let pin = json!({"length": 10, "width": 10, "height": 10, "operation": "new_body", "body_name": "Pin", "name": "Pin"});
    let plate =
        json!({"corner": [100, 0, 0], "length": 100, "width": 60, "height": 2, "operation": "new_body", "body_name": "Plate", "name": "Plate"});
    for boxes in [[&pin, &plate], [&plate, &pin]] {
        let mut s = Session::default();
        for params in boxes {
            run(&mut s, "solid.box", params.clone());
        }
        run(&mut s, "measurement.add", volume("Pin"));
        run(&mut s, "measurement.add", volume("Plate"));
        run(&mut s, "sheet.convert", json!({"body": "Plate", "face": [150, 30, 2], "name": "Converted"}));
        run(&mut s, "measurement.add", volume("Plate"));
        let all = [Some(1000.0), Some(15000.0), Some(15000.0)];
        assert_eq!(volumes(&mut s), all);

        run(&mut s, "timeline.suppress", json!({"features": ["Pin"], "suppressed": true}));
        run(&mut s, "body.rename", json!({"body": "Plate", "name": "Pin"}));
        let rows = kept(&mut s);
        assert_eq!((&rows[0]["state"], &rows[1]["state"], &rows[2]["state"]), (&json!("not_now"), &json!("ok"), &json!("ok")), "{rows:?}");
        run(&mut s, "timeline.suppress", json!({"features": ["Pin"], "suppressed": false}));
        assert_eq!(volumes(&mut s), all, "{:?}", kept(&mut s));

        run(&mut s, "timeline.suppress", json!({"features": ["Converted"], "suppressed": true}));
        assert_eq!(volumes(&mut s), [Some(1000.0), Some(12000.0), None], "{:?}", kept(&mut s));
    }
}

/// Every value `inspect.measure` gives of faces, edges and bodies, against the shape's own figures.
#[test]
fn each_value_of_a_kept_measurement_is_measured_and_says_whether_it_is_exact() {
    let mut s = plate_pin_and_stop();
    let face = |body: &str, at: [f64; 3]| json!({"type": "face", "body": body, "at": at});
    let (pin, hole) = (face("Pin", [24.9, 20.0, 5.0]), face("Plate", [25.0, 20.0, 5.0]));
    let (top, side) = (face("Plate", [50.0, 30.0, 10.0]), face("Plate", [60.0, 20.0, 5.0]));
    let whole = |body: &str| json!({"type": "body", "body": body});
    let rim = json!({"type": "edge", "body": "Plate", "at": [25.0, 20.0, 10.0]});
    let long = json!({"type": "edge", "body": "Plate", "at": [30.0, 0.0, 10.0]});
    let pi = std::f64::consts::PI;
    for (value, items, unit, want, exact) in [
        ("distance", json!([pin, side]), "mm", 60.0 - 24.9, true),
        ("distance", json!([rim, long]), "mm", 15.0, true),
        ("distance", json!([whole("Plate"), whole("Stop")]), "mm", 0.3, true),
        ("distance", json!([side, whole("Stop")]), "mm", 0.3, true),
        ("center_distance", json!([pin, side]), "mm", 40.0, true),
        ("center_distance", json!([pin, hole]), "mm", 0.0, true),
        ("angle", json!([top, side]), "deg", 90.0, true),
        ("diameter", json!([rim]), "mm", 10.0, true),
        ("radius", json!([pin]), "mm", 4.9, true),
        ("length", json!([rim]), "mm", 10.0 * pi, true),
        ("length", json!([long]), "mm", 60.0, true),
        ("area", json!([top]), "mm2", 2400.0 - 25.0 * pi, true),
        ("volume", json!([whole("Plate")]), "mm3", (2400.0 - 25.0 * pi) * 10.0, true),
    ] {
        let r = run(&mut s, "measurement.add", json!({"value": value, "items": items}));
        assert!(r[unit].as_f64().is_some_and(|n| (n - want).abs() <= want.max(1.0) * 1e-6), "{r}, not {want}");
        assert_eq!(r["exact"], json!(exact), "{r}");
    }
    let names: Vec<Value> = kept(&mut s).iter().take(5).map(|m| m["name"].clone()).collect();
    assert_eq!(names, ["Distance 1", "Distance 2", "Distance 3", "Distance 4", "Centre distance 1"]);

    // The farthest distance is read off points of the display mesh.
    let r = run(&mut s, "measurement.add", json!({"value": "max_distance", "items": [side, face("Stop", [70.3, 20.0, 5.0])]}));
    assert_eq!(r["exact"], false, "{r}");

    for (value, items, says) in [
        ("diameter", json!([top]), "one round face"),
        ("distance", json!([top]), "two different items"),
        ("distance", json!([top, top]), "two different items"),
        ("length", json!([rim, long]), "one edge"),
        ("area", json!([rim]), "one face"),
        ("volume", json!([top]), "one closed body"),
        ("distance", json!([face("Plate", [30.0, 20.0, 5.0]), side]), "at that point"),
        ("distance", json!([{"type": "face", "body": "Plate"}, side]), "`index`"),
        ("distance", json!([{"type": "face", "body": "Plate", "index": 99}, side]), "with that index"),
        ("distance", json!([face("Nothing", [0.0, 0.0, 0.0]), side]), "no body `Nothing`"),
        ("distance", json!([]), "one or two"),
        ("distance", json!([top, side, pin]), "one or two"),
    ] {
        let (doc, undo) = (s.doc.clone(), s.undo.len());
        let e = refusal(&mut s, "measurement.add", json!({"value": value, "items": items}));
        assert!(e.contains(says), "{value} {items}: {e}");
        assert!(std::sync::Arc::ptr_eq(&doc, &s.doc) && s.undo.len() == undo, "a refused call changes nothing");
    }
}

/// Each item of the list says which face or edge it is now and where, in the words
/// `measurement.add` takes: given back, they keep the same measurement, in a moved placement too.
#[test]
fn the_items_of_a_kept_measurement_can_be_given_back() {
    let mut s = plate_pin_and_stop();
    keep_the_three(&mut s);
    let rim = json!({"type": "edge", "body": "Plate", "at": [25.0, 20.0, 10.0]});
    run(&mut s, "measurement.add", json!({"value": "length", "items": [rim]}));
    run(&mut s, "measurement.add", json!({"value": "volume", "items": [{"type": "body", "body": "Pin"}]}));
    run(&mut s, "component.from_bodies", json!({"bodies": ["Stop"]}));
    let stop = s.doc.occurrences[0].id;
    run(&mut s, "occurrence.ground", json!({"occurrence": stop, "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": stop, "translate": [5, 0, 0], "capture": true}));
    let rows = kept(&mut s);
    assert_eq!(rows.len(), 5);
    assert!((rows[1]["mm"].as_f64().unwrap() - 5.3).abs() < 1e-6, "{}", rows[1]);
    for row in &rows {
        let items: Vec<Value> = row["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| {
                assert_eq!(item["type"] == "body", item.get("index").is_none() && item.get("at").is_none(), "{item}");
                let mut again = serde_json::Map::new();
                again.extend(["type", "body", "index", "at"].iter().filter_map(|k| Some(((*k).to_string(), item.get(*k)?.clone()))));
                Value::Object(again)
            })
            .collect();
        let again = run(&mut s, "measurement.add", json!({"value": row["value"], "items": items}));
        for key in ["mm", "mm3", "exact"] {
            assert_eq!(again.get(key), row.get(key), "{key}: {again}, not {row}");
        }
        // The point is found on the face or edge again, so its last digit can differ.
        let (now, was) = (again["items"].as_array().unwrap(), row["items"].as_array().unwrap());
        assert_eq!(now.len(), was.len());
        for (now, was) in now.iter().zip(was) {
            for key in ["type", "body", "index", "name", "occurrence", "state"] {
                assert_eq!(now.get(key), was.get(key), "{key}: {again}, not {row}");
            }
            let at = |item: &Value| item.get("at").map(|at| [0, 1, 2].map(|k| at[k].as_f64().unwrap()));
            match (at(now), at(was)) {
                (Some(now), Some(was)) => assert!(now.iter().zip(was).all(|(a, b)| (a - b).abs() < 1e-9), "{again}, not {row}"),
                (now, was) => assert_eq!(now, was, "{again}, not {row}"),
            }
        }
    }
    // What is not in the model now has no place to name.
    run(&mut s, "timeline.suppress", json!({"features": ["Pin"], "suppressed": true}));
    let gone = &kept(&mut s)[0]["items"][0];
    assert!(gone["state"] == "not_now" && gone.get("index").is_none() && gone.get("at").is_none(), "{gone}");
}

/// What a click picks, as `measurement.add` takes it, or why the design can't keep it. The command
/// refuses the same, so a button that is on never fails for what was picked.
#[test]
fn a_pick_becomes_an_item_of_a_kept_measurement_or_says_why_not() {
    use crate::{NotKept, Sel};
    use cad_values::Vec3;
    let (_, dir) = session("kept-mesh");
    let mut s = plate_pin_and_stop();
    let st = s.world_state().unwrap();
    let wall = |x: f64| {
        let at = Vec3::new(x, 20.0, 5.0);
        (solidcraft_doc::appearance::face_index_at(st.body("Plate").unwrap(), at).unwrap(), at)
    };
    let ((side, on_side), (hole, in_hole)) = (wall(60.0), wall(25.0));
    let pick = Sel::Face { body: "Plate".into(), index: side, point: on_side };
    assert_eq!(s.measurement_item(&pick), Ok(json!({"type": "face", "body": "Plate", "index": side, "at": [60.0, 20.0, 5.0]})));
    // A click on one piece of a wall can stand for another one, which the point is not on.
    let pick = Sel::Face { body: "Plate".into(), index: hole, point: on_side };
    assert_eq!(s.measurement_item(&pick), Ok(json!({"type": "face", "body": "Plate", "index": hole})));
    let whole = Sel::Body { name: "Pin".into() };
    assert_eq!(s.measurement_item(&whole), Ok(json!({"type": "body", "body": "Pin"})));
    for (sel, value) in [(Sel::Face { body: "Plate".into(), index: hole, point: in_hole }, "diameter"), (pick, "area"), (whole, "volume")] {
        let item = s.measurement_item(&sel).unwrap();
        run(&mut s, "measurement.add", json!({"value": value, "items": [item]}));
    }

    let stl = dir.join("cube.stl").to_string_lossy().to_string();
    let mut cube = Session::default();
    run(&mut cube, "solid.box", json!({"length": 20, "width": 20, "height": 20}));
    run(&mut cube, "file.export", json!({"path": stl}));
    run(&mut s, "file.insert_mesh", json!({"path": stl}));
    let mesh = s.model.state().bodies.iter().find(|b| b.body.is_mesh()).unwrap().name.clone();
    let origin = Vec3::new(0.0, 0.0, 0.0);
    for (sel, why) in [
        (Sel::Vertex { body: "Plate".into(), point: origin }, NotKept::Point),
        (Sel::Profile { sketch: 1, index: 0 }, NotKept::Sketch),
        (Sel::ConstructionPoint { name: "Point1".into(), feature: None }, NotKept::Construction),
        (Sel::Face { body: mesh.clone(), index: 0, point: origin }, NotKept::Mesh),
        (Sel::Edge { body: mesh.clone(), index: 0, point: origin }, NotKept::Mesh),
    ] {
        assert_eq!((s.measurement_refusal(&sel), s.measurement_item(&sel)), (Some(why), Err(why)), "{sel:?}");
    }
    let e = refusal(&mut s, "measurement.add", json!({"value": "area", "items": [{"type": "face", "body": mesh, "index": 0}]}));
    assert!(e.contains("mesh body"), "{e}");
}

/// The Measure window lists them beside its thread and stops when the design changes meanwhile.
#[test]
fn listing_kept_measurements_stops_when_it_is_cancelled() {
    let mut s = plate_pin_and_stop();
    keep_the_three(&mut s);
    let progress = std::sync::Arc::new(solidcraft_doc::progress::Progress::default());
    progress.cancel();
    let stopped = solidcraft_doc::progress::watch(progress, || s.execute("measurement.list", &json!({})));
    assert!(matches!(stopped, Err(crate::EngineError::Cancelled(_))), "{stopped:?}");
    assert_numbers(&mut s, &[0.1, 0.3, 9.8]);
}

/// While a joint drag's frame is shown, what is picked is where the frame shows it: the point is
/// kept on the body as its component has it, not where the frame put it.
#[test]
fn a_measurement_kept_while_a_part_is_shown_moved_keeps_the_point_on_the_part() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Base"}));
    let cube = run(&mut s, "component.create", json!({"name": "Cube", "grounded": false}))["occurrence"].as_u64().unwrap();
    run(
        &mut s,
        "solid.box",
        json!({"corner": [20, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new_body", "body_name": "Cube body"}),
    );
    run(&mut s, "component.activate", json!({"component": 0}));
    let mut shown = solidcraft_doc::IDENTITY;
    shown[3][0] = 30.0;
    s.drag_preview = Some(crate::DragPreview { design: s.doc.clone(), moves: [(cube, shown)].into() });
    let items = json!([
        {"type": "face", "body": "Base", "at": [10, 5, 5]},
        {"type": "face", "body": "Cube body", "at": [50, 5, 5]},
    ]);
    let r = run(&mut s, "measurement.add", json!({"value": "distance", "items": items}));
    assert!((r["mm"].as_f64().unwrap() - 40.0).abs() < 1e-6, "{r}");
    assert_eq!(s.doc.measurements[0].items[1].at, Some([20.0, 5.0, 5.0]));
    // The frame was for the design before: the part is back where the design has it.
    assert_numbers(&mut s, &[10.0]);
}

/// The farthest distance of two meshes is between two of their corners. It is exact when every
/// corner was compared, as of two boxes, and not when only some were, as of a fine sphere.
#[test]
fn the_farthest_distance_of_two_meshes_is_exact_only_when_every_corner_was_compared() {
    let (mut s, dir) = session("farthest-mesh");
    let mut insert = |name: &str, made: &str, p: Value| {
        let stl = dir.join(format!("{name}.stl")).to_string_lossy().to_string();
        let mut one = Session::default();
        run(&mut one, made, p);
        run(&mut one, "file.export", json!({"path": stl}));
        run(&mut s, "file.insert_mesh", json!({"path": stl}));
        let last = s.world_state().unwrap().bodies.last().unwrap().clone();
        assert!(last.body.is_mesh());
        json!({"type": "body", "body": last.name})
    };
    let near = insert("near", "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    let far = insert("far", "solid.box", json!({"corner": [30, 0, 0], "length": 10, "width": 10, "height": 10}));
    let ball = insert("ball", "solid.sphere", json!({"radius": 10, "center": [100, 0, 0]}));
    let r = run(&mut s, "measurement.add", json!({"value": "max_distance", "items": [near, far]}));
    assert!((r["mm"].as_f64().unwrap() - 1800.0_f64.sqrt()).abs() < 1e-4, "{r}");
    assert_eq!(r["exact"], true, "{r}");
    let r = run(&mut s, "measurement.add", json!({"value": "max_distance", "items": [near, ball]}));
    assert_eq!(r["exact"], false, "{r}");
}

/// A saved measurement this version can't read, or one edited by hand, is kept as it is, says so
/// and never stops the list.
#[test]
fn a_kept_measurement_from_a_newer_or_a_broken_file_is_listed_without_a_number() {
    let mut s = plate_pin_and_stop();
    keep_the_three(&mut s);
    let mut saved = serde_json::to_value(&*s.doc).unwrap();
    let good = saved["measurements"][0].clone();
    let mut broken = Vec::new();
    for (i, (key, value)) in [
        ("/value", json!("mean_curvature")),
        ("/items/0/type", json!("vertex")),
        ("/items/0/at", json!([1e300, 0, 0])),
        ("/items/0/at", json!(null)),
        ("/items/0/name", json!("")),
        ("/items/0/body", json!("")),
        ("/items/0/path", json!([7, 7, 7])),
        ("/items", json!([])),
        ("/items", json!([good["items"][0], good["items"][1], good["items"][0], good["items"][1]])),
    ]
    .into_iter()
    .enumerate()
    {
        let mut m = good.clone();
        *m.pointer_mut(key).unwrap_or(&mut Value::Null) = value.clone();
        if key == "/items/0/path" {
            m["items"][0]["path"] = value;
        }
        m["id"] = json!(1000 + i);
        broken.push(m);
    }
    let count = broken.len();
    saved["measurements"] = Value::from(broken);
    let doc: solidcraft_doc::Document = serde_json::from_value(saved.clone()).unwrap();
    assert_eq!(serde_json::to_value(&doc).unwrap()["measurements"][0]["value"], "mean_curvature");
    let mut s = Session::new(doc);
    let rows = kept(&mut s);
    assert_eq!(rows.len(), count);
    // The wrong path leads to no placement: the body is at the root, once, and in another
    // component than none, so only that one is still measured or lost, never wrong.
    for m in &rows {
        assert!(m["state"] != "ok" || (m["mm"].as_f64().unwrap() - 0.1).abs() < 1e-6, "{m}");
    }
    assert!(rows[0]["why"].as_str().unwrap().contains("mean_curvature"), "{}", rows[0]);
    // A new one never takes an id in use.
    let r = run(&mut s, "measurement.add", json!({"value": "volume", "items": [{"type": "body", "body": "Pin"}]}));
    assert!(r["id"].as_u64().unwrap() > 1000 + count as u64 - 1, "{r}");
}

/// Kept measurements cost an edit nothing: they are measured when the list is read, and then only
/// those whose bodies changed or moved since. 50 of them, each at another place of the pin and the
/// hole (`--nocapture` prints the times). A design keeps at most 1,000.
#[test]
fn fifty_kept_measurements_are_measured_when_asked_and_only_what_changed() {
    use solidcraft_doc::measured_at::take_times_measured as measured;
    let mut s = plate_pin_and_stop();
    let timed = |s: &mut Session, id: &str, p: Value| {
        let t = std::time::Instant::now();
        let r = run(s, id, p);
        (t.elapsed(), r)
    };
    let edit = |s: &mut Session, r: &str| timed(s, "timeline.edit", json!({"feature": "Pin", "set": {"radius": r}})).0;
    let without: Vec<_> = ["4.8", "4.7", "4.9"].iter().map(|r| edit(&mut s, r)).collect();
    let on = |body: &str, r: f64, i: usize| {
        let (sin, cos) = cad_geom::det::sin_cos(i as f64 * std::f64::consts::TAU / 50.0);
        json!({"type": "face", "body": body, "at": [20.0 + r * cos, 20.0 + r * sin, 5.0]})
    };
    for i in 0..50 {
        run(&mut s, "measurement.add", json!({"value": "distance", "items": [on("Pin", 4.9, i), on("Plate", 5.0, i)]}));
    }
    assert_eq!(measured(), 50);

    let with: Vec<_> = ["4.7", "4.6"].iter().map(|r| edit(&mut s, r)).collect();
    assert_eq!(measured(), 0, "an edit measures nothing");
    // The window has the list read on a copy: what that measured the design does not measure again.
    let on_copy = run(&mut s.scratch(), "measurement.list", json!({}));
    assert_eq!(measured(), 50);
    assert_eq!((run(&mut s, "measurement.list", json!({})), measured()), (on_copy, 0));
    edit(&mut s, "4.8");
    let (all, list) = timed(&mut s, "measurement.list", json!({}));
    assert_eq!(measured(), 50);
    let rows = list["measurements"].as_array().unwrap();
    assert!(rows.len() == 50 && rows.iter().all(|m| (m["mm"].as_f64().unwrap() - 0.2).abs() < 1e-6), "{list}");
    let (again, same) = timed(&mut s, "measurement.list", json!({}));
    assert_eq!((measured(), &same), (0, &list), "nothing changed");
    // The stop is none of theirs.
    run(&mut s, "timeline.edit", json!({"feature": "Stop", "set": {"length": "12"}}));
    let (_, same) = timed(&mut s, "measurement.list", json!({}));
    assert_eq!((measured(), &same), (0, &list), "another body changed");
    // An agent's is measured on a copy before the window keeps it: that takes the number from there.
    let add = json!({"value": "diameter", "items": [on("Pin", 4.8, 0)]});
    s.ahead().evaluate(&[("measurement.add".to_string(), add.clone())]).unwrap();
    assert_eq!((measured(), s.doc.measurements.len()), (1, 50));
    let kept = run(&mut s, "measurement.add", add);
    assert_eq!((measured(), kept["state"].as_str()), (0, Some("ok")), "{kept}");
    println!("edit without {without:?}, with 50 kept {with:?}; list of 50 {all:?}, again {again:?}");

    let one = s.doc.measurements[0].clone();
    s.doc_mut().measurements = vec![one; 1000];
    let e = refusal(&mut s, "measurement.add", json!({"value": "distance", "items": [on("Pin", 4.8, 0), on("Plate", 5.0, 0)]}));
    assert!(e.contains("at most 1000"), "{e}");
}

/// The cut face of a section is measured, but it goes with the section and is no face of its body:
/// the design keeps no measurement of it, and says so.
#[test]
fn a_sections_cut_face_is_measured_and_never_kept() {
    let mut s = plate_pin_and_stop();
    let face = |body: &str, at: [f64; 3]| json!({"type": "face", "body": body, "at": at});
    run(&mut s, "measurement.add", json!({"value": "area", "items": [face("Plate", [40.0, 30.0, 10.0])]}));
    run(&mut s, "inspect.section", json!({"plane": "XZ", "at": 20}));
    let cut = json!({"type": "cut_face", "body": "Plate", "plane": 1, "point": [5.0, 20.0, 5.0]});
    let r = run(&mut s, "inspect.measure", json!({"items": [cut]}));
    assert!((r["items"][0]["area_mm2"].as_f64().unwrap() - 150.0).abs() < 1e-6, "{r}");
    let doc = s.doc.clone();
    let id = doc.measurements[0].id;
    for (command, params) in [
        ("measurement.add", json!({"value": "area", "items": [cut]})),
        ("measurement.add", json!({"value": "distance", "items": [face("Stop", [60.3, 20.0, 5.0]), cut]})),
        ("measurement.edit", json!({"measurement": id, "items": [cut]})),
    ] {
        let e = refusal(&mut s, command, params);
        assert!(e.contains("a cut face goes with the section on show"), "{command}: {e}");
    }
    let e = refusal(&mut s, "measurement.add", json!({"value": "area", "items": [face("Plate", [5.0, 20.0, 5.0])]}));
    assert!(e.contains("at that point"), "the place of the cut is no face of the body: {e}");
    assert!(std::sync::Arc::ptr_eq(&doc, &s.doc), "a refused call changes nothing");
    // An edge and a corner of the cut face go with it.
    for (kind, point) in [("cut_face", [5.0, 20.0, 5.0]), ("cut_edge", [0.0, 20.0, 5.0]), ("cut_vertex", [0.0, 20.0, 0.0])] {
        let item = json!({"type": kind, "body": "Plate", "plane": 1, "point": point});
        let e = refusal(&mut s, "measurement.add", json!({"value": "distance", "items": [face("Stop", [60.3, 20.0, 5.0]), item]}));
        assert!(e.contains("a cut face goes with the section on show"), "{kind}: {e}");
        let sel: crate::Sel = serde_json::from_value(item).unwrap();
        assert_eq!((s.measurement_refusal(&sel), s.measurement_item(&sel)), (Some(crate::NotKept::CutFace), Err(crate::NotKept::CutFace)), "{kind}");
    }
}

/// A component inside another one is found by its path (its parent is a component, not a placement).
#[test]
fn a_markup_on_a_component_inside_another_is_anchored() {
    let (mut s, _dir) = session("nested");
    let outer = run(&mut s, "component.create", json!({"name": "Assembly"}));
    let inner = run(&mut s, "component.create", json!({"name": "Part"}));
    let path = json!([outer["occurrence"], inner["occurrence"]]);
    run(&mut s, "markup.add", json!({"occurrence": path, "text": "Which part?"}));
    assert_eq!(listed(&mut s)[0]["found"]["state"], "anchored");
}

/// Where the round faces of `body` of this radius stand in X, from the left.
fn holes_at(s: &mut Session, body: &str, radius: f64) -> Vec<f64> {
    let faces = run(s, "model.faces", json!({"body": body}));
    let round = faces["faces"].as_array().unwrap().iter().map(|f| &f["cylinder"]);
    let round = round.filter(|c| c["radius"].as_f64().is_some_and(|r| (r - radius).abs() < 1e-9));
    let mut at: Vec<f64> = round.map(|c| c["origin"][0].as_f64().unwrap()).collect();
    at.sort_by(f64::total_cmp);
    at
}

#[track_caller]
fn assert_near(got: &[f64], want: &[f64]) {
    assert!(got.len() == want.len() && got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6), "{got:?}, not {want:?}");
}

/// Two end faces 100 mm apart, their distance kept as `End span`, and five holes with 10 mm to
/// each end, whose pitch reads it: (100 - 20) / 4 = 20 mm.
fn row_of_holes() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 20, "height": 10, "body_name": "Bar", "name": "Bar"}));
    let end = |x: f64| json!({"type": "face", "body": "Bar", "at": [x, 10, 5]});
    let row = run(&mut s, "measurement.add", json!({"name": "End span", "value": "distance", "items": [end(0.0), end(100.0)]}));
    assert_eq!(row["parameter"], json!({"name": "End_span", "after": "Bar", "feature": s.doc.features[0].id, "value": 100.0}), "{row}");
    run(&mut s, "solid.hole", json!({"position": [10, 10, 10], "diameter": 6, "name": "First hole"}));
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features": ["First hole"], "dir1": [1, 0, 0], "count1": 5, "spacing1": "(End_span - 2 * 10 mm) / 4", "name": "Row"}),
    );
    s
}

fn errors(s: &Session) -> Vec<String> {
    s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| format!("{}: {e}", r.name))).collect()
}

/// The first example of #14145: the pitch follows the part, (120 - 20) / 4 = 25 mm, with nothing
/// picked again, through a save too. No number is in the file.
#[test]
fn a_kept_measurement_is_a_parameter_that_follows_the_model() {
    let mut s = row_of_holes();
    assert_near(&holes_at(&mut s, "Bar", 3.0), &[10.0, 30.0, 50.0, 70.0, 90.0]);
    run(&mut s, "timeline.edit", json!({"feature": "Bar", "set": {"length": "120"}}));
    assert_eq!(errors(&s), Vec::<String>::new());
    assert_near(&holes_at(&mut s, "Bar", 3.0), &[10.0, 35.0, 60.0, 85.0, 110.0]);

    // The table of the parameters: read only, with what it is and what uses it.
    let list = run(&mut s, "parameters.list", json!({"filter": "measured"}));
    let row = &list["parameters"][0];
    assert_eq!(
        (&row["name"], &row["value"], &row["unit"], &row["read_only"]),
        (&json!("End_span"), &json!(120.0), &json!("mm"), &json!(true)),
        "{list}"
    );
    assert_eq!(row["feature"], "Bar", "{list}");
    assert!(row["used_by"].as_array().is_some_and(|u| u.len() == 1), "{list}");
    let e = refusal(&mut s, "parameters.change", json!({"name": "End_span", "expression": "5"}));
    assert!(e.contains("read-only measurement"), "{e}");

    let bytes = solidcraft_io::write_design_container(&s.doc).unwrap();
    let doc = solidcraft_io::read_design(&bytes).unwrap();
    let saved = serde_json::to_value(&doc.measurements).unwrap();
    assert_eq!((&saved[0]["param"], &saved[0]["after"]), (&json!("End_span"), &json!(doc.features[0].id)), "{saved}");
    assert!(!saved.to_string().contains("120"), "{saved}");
    let mut opened = Session::new(doc);
    assert_eq!(errors(&opened), Vec::<String>::new());
    assert_near(&holes_at(&mut opened, "Bar", 3.0), &[10.0, 35.0, 60.0, 85.0, 110.0]);
    run(&mut opened, "timeline.edit", json!({"feature": "Bar", "set": {"length": "100"}}));
    assert_near(&holes_at(&mut opened, "Bar", 3.0), &[10.0, 30.0, 50.0, 70.0, 90.0]);

    // Undone and done again, the holes stand where they stood.
    run(&mut s, "edit.undo", json!({}));
    assert_near(&holes_at(&mut s, "Bar", 3.0), &[10.0, 30.0, 50.0, 70.0, 90.0]);
    run(&mut s, "edit.redo", json!({}));
    assert_near(&holes_at(&mut s, "Bar", 3.0), &[10.0, 35.0, 60.0, 85.0, 110.0]);
}

/// The other uses of #14145: a third of a height for an extrusion, a parameter of its own, a
/// diameter and an angle, in an inch design too.
#[test]
fn a_kept_measurement_is_used_in_any_expression_after_its_step() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 45, "body_name": "Block", "name": "Block"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"diameter": 12, "height": 100, "base": [20, 20, 0], "operation": "cut", "targets": ["Block"], "name": "Bore"}),
    );
    let face = |at: [f64; 3]| json!({"type": "face", "body": "Block", "at": at});
    run(&mut s, "measurement.add", json!({"name": "Largest height", "value": "distance", "items": [face([1.0, 1.0, 0.0]), face([1.0, 1.0, 45.0])]}));
    let rim = json!({"type": "edge", "body": "Block", "at": [26, 20, 45]});
    let bore = run(&mut s, "measurement.add", json!({"name": "Bore", "value": "diameter", "items": [rim]}));
    // (a parameter of the feature `Bore` has no such name: only names of parameters are in its way)
    assert_eq!((&bore["parameter"]["name"], &bore["parameter"]["after"]), (&json!("Bore"), &json!("Bore")), "{bore}");
    run(&mut s, "measurement.add", json!({"name": "Corner", "value": "angle", "items": [face([0.0, 1.0, 5.0]), face([1.0, 0.0, 5.0])]}));

    run(&mut s, "parameters.add", json!({"name": "third", "expression": "Largest_height / 3"}));
    run(
        &mut s,
        "solid.box",
        json!({"corner": [60, 0, 0], "length": "Bore * 2", "width": "sin(Corner / 3) * 20 mm", "height": "third", "operation": "new_body", "body_name": "Rest", "name": "Rest"}),
    );
    let size = |s: &Session| s.model.state().body("Rest").unwrap().body.exact_bounds().unwrap().size();
    let near = |s: &Session, want: [f64; 3]| {
        let d = size(s);
        assert!([d.x, d.y, d.z].iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6), "{d:?}, not {want:?}");
    };
    near(&s, [24.0, 10.0, 15.0]);
    run(&mut s, "timeline.edit", json!({"feature": "Block", "set": {"height": "60"}}));
    run(&mut s, "timeline.edit", json!({"feature": "Bore", "set": {"radius": "5"}}));
    assert_eq!(errors(&s), Vec::<String>::new());
    near(&s, [20.0, 10.0, 20.0]);
    // The model is the same in inches, and so is what is measured: the table shows inches.
    run(&mut s, "document.units", json!({"units": "in"}));
    near(&s, [20.0, 10.0, 20.0]);
    let list = run(&mut s, "parameters.list", json!({"filter": "measured"}));
    let row = list["parameters"].as_array().unwrap().iter().find(|r| r["name"] == "Largest_height").unwrap();
    assert_eq!((&row["unit"], &row["value"]), (&json!("in"), &json!(60.0)), "{row}");
    assert!((row["display_value"].as_f64().unwrap() - 60.0 / 25.4).abs() < 1e-9, "{row}");
}

/// A sketch's dimension reads a kept measurement: while the sketch is open, and again when the
/// model changes.
#[test]
fn a_sketch_dimension_reads_a_kept_measurement_and_follows_it() {
    let mut s = row_of_holes();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plan"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 40], "p1": [30, 60]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "End_span / 2"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": 20}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "End_span / 10", "operation": "new_body", "body_name": "Slab", "name": "Slab"}));
    let size = |s: &Session| {
        let d = s.model.state().body("Slab").unwrap().body.exact_bounds().unwrap().size();
        [d.x, d.y, d.z].map(|v| (v * 1e6).round() / 1e6)
    };
    assert_eq!(errors(&s), Vec::<String>::new());
    assert_eq!(size(&s), [50.0, 20.0, 10.0]);
    run(&mut s, "timeline.edit", json!({"feature": "Bar", "set": {"length": "120"}}));
    assert_eq!(errors(&s), Vec::<String>::new());
    assert_eq!(size(&s), [60.0, 20.0, 12.0]);
}

/// A step can't use what is measured after it: refused, naming the steps, and nothing changes.
#[test]
fn a_circle_through_a_kept_measurement_is_refused_and_names_its_steps() {
    let mut s = row_of_holes();
    let before = s.doc.clone();
    let e = refusal(&mut s, "timeline.edit", json!({"feature": "Bar", "set": {"width": "End_span / 5"}}));
    assert!(e.contains("circular") && e.contains("`End_span` is measured after `Bar`, so `Bar` cannot use it"), "{e}");
    assert_eq!(*before, *s.doc);
    // Through a parameter that the earlier step reads.
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "20 mm"}));
    run(&mut s, "timeline.edit", json!({"feature": "Bar", "set": {"width": "w"}}));
    let e = refusal(&mut s, "parameters.change", json!({"name": "w", "expression": "End_span / 5"}));
    assert!(e.contains("circular") && e.contains("`Bar`"), "{e}");

    // What the pattern makes can't size the pattern: the distance between its outer holes is there
    // only after it.
    let hole = |x: f64| json!({"type": "face", "body": "Bar", "at": [x + 3.0, 10, 5]});
    let row = run(&mut s, "measurement.add", json!({"name": "Holes", "value": "center_distance", "items": [hole(10.0), hole(90.0)]}));
    assert_eq!((&row["parameter"]["after"], &row["mm"]), (&json!("Row"), &json!(80.0)), "{row}");
    let e = refusal(&mut s, "timeline.edit", json!({"feature": "Row", "set": {"pattern.spacing1": "Holes / 4"}}));
    assert!(e.contains("`Holes` is measured after `Row`, so `Row` cannot use it"), "{e}");
    let e = refusal(&mut s, "timeline.edit", json!({"feature": "First hole", "set": {"diameter": "Holes / 10"}}));
    assert!(e.contains("`Holes` is measured after `Row`, which comes after `First hole`"), "{e}");
    assert_near(&holes_at(&mut s, "Bar", 3.0), &[10.0, 30.0, 50.0, 70.0, 90.0]);
}

/// A measurement whose face is gone stops what uses it with the reason, and never leaves the
/// number it had. It comes back with the face.
#[test]
fn a_lost_measurement_stops_what_uses_it_and_says_why() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "body_name": "Plate", "name": "Plate"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"diameter": 10, "height": 10, "base": [20, 20, 0], "operation": "cut", "targets": ["Plate"], "name": "Hole"}),
    );
    let wall = json!({"type": "face", "body": "Plate", "at": [25, 20, 5]});
    run(&mut s, "measurement.add", json!({"name": "Bore", "value": "diameter", "items": [wall]}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"diameter": "Bore - 0.2 mm", "height": 20, "base": [20, 20, 0], "operation": "new_body", "body_name": "Pin", "name": "Pin"}),
    );
    run(&mut s, "timeline.suppress", json!({"features": ["Hole"], "suppressed": true}));
    let e = errors(&s).join("\n");
    assert!(
        e.starts_with("Pin: ") && e.contains("the measurement `Bore` has no value: the face of `Plate` is made by `Hole`, which is suppressed"),
        "{e}"
    );
    let row = kept(&mut s)[0].clone();
    assert!(row["parameter"].get("value").is_none() && row["parameter"]["why"].as_str().is_some_and(|w| w.contains("suppressed")), "{row}");
    run(&mut s, "timeline.suppress", json!({"features": ["Hole"], "suppressed": false}));
    assert_eq!(errors(&s), Vec::<String>::new());

    // Deleted: the step it was measured after is the one before it now, where the face never was.
    run(&mut s, "timeline.delete", json!({"features": ["Hole"]}));
    // The pin still fails. Its message may name the reason from before until #45284 is fixed.
    let e = errors(&s).join("\n");
    assert!(e.starts_with("Pin: ") && e.contains("the measurement `Bore` has no value"), "{e}");
    let row = kept(&mut s)[0].clone();
    assert!(row["parameter"].get("value").is_none() && row["parameter"]["why"].as_str().is_some_and(|w| w.contains("no longer exists")), "{row}");
    // Picked again, what uses it is built again.
    run(
        &mut s,
        "solid.cylinder",
        json!({"diameter": 8, "height": 10, "base": [40, 20, 0], "operation": "cut", "targets": ["Plate"], "name": "New hole"}),
    );
    let id = kept(&mut s)[0]["id"].as_u64().unwrap();
    let new = json!({"type": "face", "body": "Plate", "at": [44, 20, 5]});
    // The new hole comes after the pin, which would have to wait for it.
    let e = refusal(&mut s, "measurement.edit", json!({"measurement": id, "items": [new]}));
    assert!(e.contains("`Bore` is measured after `New hole`, which comes after `Pin`"), "{e}");
    run(&mut s, "timeline.reorder", json!({"feature": "New hole", "position": 1}));
    run(&mut s, "measurement.edit", json!({"measurement": id, "items": [new]}));
    assert_eq!(errors(&s), Vec::<String>::new());
    let pin = s.model.state().body("Pin").unwrap().body.exact_bounds().unwrap().size();
    assert!((pin.x - 7.8).abs() < 1e-6, "{pin:?}");
}

/// An equation curve's own variable is no measurement of that name: no circle, no use of it, and no
/// failure with it. The end of the curve's range is read without the variable, so it is one.
#[test]
fn an_equation_curves_variable_is_no_kept_measurement() {
    let mut s = Session::default();
    let curve = |s: &mut Session, name: &str, end: Value| {
        run(s, "sketch.create", json!({"plane": "XY", "name": name}));
        run(s, "sketch.equation_curve", json!({"explicit": true, "y": "x / 10", "start": 0, "end": end}));
        run(s, "sketch.finish", json!({}));
    };
    curve(&mut s, "Before", json!(20));
    run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": 10, "body_name": "Bar", "name": "Bar"}));
    let end = |x: f64| json!({"type": "face", "body": "Bar", "at": [x, 10, 5]});
    let row = run(&mut s, "measurement.add", json!({"name": "x", "value": "distance", "items": [end(0.0), end(30.0)]}));
    assert_eq!((&row["parameter"]["name"], &row["parameter"]["after"]), (&json!("x"), &json!("Bar")), "{row}");
    run(&mut s, "timeline.edit", json!({"feature": "Bar", "set": {"height": "12"}}));
    assert_eq!(errors(&s), Vec::<String>::new());
    assert!(s.doc.measured_in_use().is_empty());
    run(&mut s, "timeline.export_script", json!({}));

    curve(&mut s, "After", json!("x"));
    assert_eq!(s.doc.measured_in_use().len(), 1);
    let sketch = s.doc.find_feature("After").unwrap().id;
    let reach = |s: &Session| s.model.state().sketch(sketch).unwrap().sketch.points.iter().map(|p| p.pos.x).fold(0.0, f64::max);
    assert!((reach(&s) - 30.0).abs() < 1e-9, "{}", reach(&s));
    let e = refusal(&mut s, "timeline.reorder", json!({"feature": "After", "position": 0}));
    assert!(e.contains("`x` is measured after `Bar`, which comes after `After`"), "{e}");
    // Lost, it stops the sketch that reads it alone.
    run(&mut s, "timeline.suppress", json!({"features": ["Bar"], "suppressed": true}));
    let e = errors(&s);
    assert!(e.len() == 1 && e[0].starts_with("After: ") && e[0].contains("the measurement `x` has no value"), "{e:?}");
}

/// The list of the parameters says why a measurement that nothing uses has no number, as it does
/// for one that is used.
#[test]
fn the_parameters_say_why_an_unused_measurement_has_no_number() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "body_name": "Plate", "name": "Plate"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"diameter": 10, "height": 10, "base": [20, 20, 0], "operation": "cut", "targets": ["Plate"], "name": "Hole"}),
    );
    let wall = json!({"type": "face", "body": "Plate", "at": [25, 20, 5]});
    run(&mut s, "measurement.add", json!({"name": "Bore", "value": "diameter", "items": [wall]}));
    let listed = |s: &mut Session| run(s, "parameters.list", json!({"filter": "measured"}))["parameters"][0].clone();
    let row = listed(&mut s);
    assert!(row["value"] == json!(10.0) && row["error"].is_null(), "{row}");
    run(&mut s, "timeline.suppress", json!({"features": ["Hole"], "suppressed": true}));
    let row = listed(&mut s);
    assert!(row["value"].is_null(), "{row}");
    assert_eq!(row["error"], "the measurement `Bore` has no value: the face of `Plate` is made by `Hole`, which is suppressed", "{row}");
}

/// A measurement nothing used yet is measured for the command that names it in the design as it is
/// then, after the edits left for that command to evaluate.
#[test]
fn a_command_after_a_deferred_edit_reads_the_measurement_of_the_edited_design() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": 10, "body_name": "Bar", "name": "Bar"}));
    let end = |x: f64| json!({"type": "face", "body": "Bar", "at": [x, 10, 5]});
    run(&mut s, "measurement.add", json!({"name": "Span", "value": "distance", "items": [end(0.0), end(30.0)]}));
    s.set_defer_edit_refreshes(true);
    run(&mut s, "timeline.edit", json!({"feature": "Bar", "set": {"length": "45"}}));
    s.set_defer_edit_refreshes(false);
    run(
        &mut s,
        "solid.box",
        json!({"corner": [0, 40, 0], "length": "Span", "width": 5, "height": 5, "operation": "new_body", "body_name": "Rule", "name": "Rule"}),
    );
    assert_eq!(errors(&s), Vec::<String>::new());
    let rule = s.model.state().body("Rule").unwrap().body.exact_bounds().unwrap().size();
    assert!((rule.x - 45.0).abs() < 1e-9, "{rule:?}");
}

/// Renamed on either side, the measurement, its parameter and every expression have one name, and
/// one that is used can't be deleted.
#[test]
fn a_renamed_measurement_takes_its_expressions_along() {
    let mut s = row_of_holes();
    let id = kept(&mut s)[0]["id"].as_u64().unwrap();
    let spacing =
        |s: &Session| s.doc.features[2].kind.inputs().into_iter().find(|(l, _, _)| l.contains("pacing") || l.contains("istance")).unwrap().1;
    let row = run(&mut s, "measurement.edit", json!({"measurement": id, "name": "Length over all"}));
    assert_eq!((&row["name"], &row["parameter"]["name"]), (&json!("Length over all"), &json!("Length_over_all")), "{row}");
    assert!(spacing(&s).contains("Length_over_all"), "{}", spacing(&s));
    run(&mut s, "parameters.rename", json!({"name": "Length_over_all", "new_name": "span"}));
    assert!(spacing(&s).contains("(span"), "{}", spacing(&s));
    assert_eq!((s.doc.measurements[0].name.as_str(), s.doc.measurements[0].param.as_deref()), ("span", Some("span")));
    run(&mut s, "timeline.edit", json!({"feature": "Bar", "set": {"length": "120"}}));
    assert_eq!(errors(&s), Vec::<String>::new());
    assert_near(&holes_at(&mut s, "Bar", 3.0), &[10.0, 35.0, 60.0, 85.0, 110.0]);

    let e = refusal(&mut s, "measurement.delete", json!({"measurement": id}));
    assert!(e.contains("`span` is used by") && e.contains("Row"), "{e}");
    let e = refusal(&mut s, "parameters.delete", json!({"name": "span"}));
    assert!(e.contains("Measure window"), "{e}");
    // A name something else has gets a number, and a unit's or a function's is no name.
    run(&mut s, "parameters.add", json!({"name": "Gap", "expression": "3 mm"}));
    let end = json!({"type": "edge", "body": "Bar", "at": [50, 0, 0]});
    for (name, want) in [("Gap", "Gap_2"), ("mm", "mm_2"), ("2 x", "_2_x"), ("Länge", "Länge")] {
        let row = run(&mut s, "measurement.add", json!({"name": name, "value": "length", "items": [end]}));
        assert_eq!((&row["name"], &row["parameter"]["name"]), (&json!(name), &json!(want)), "{row}");
    }
    // Neither is a name a measurement has free for another parameter.
    let e = refusal(&mut s, "parameters.change", json!({"name": "Gap_2", "expression": "1 mm"}));
    assert!(e.contains("read-only measurement"), "{e}");
}

/// The value is the one at its step: what comes later changes the row and not the parameter. A step
/// deleted leaves the measurement at the one before it, and one behind the marker gives none.
#[test]
fn a_kept_measurement_is_measured_at_its_step() {
    let mut s = row_of_holes();
    run(
        &mut s,
        "solid.box",
        json!({"corner": [100, 0, 0], "length": 30, "width": 20, "height": 10, "operation": "join", "targets": ["Bar"], "name": "Longer"}),
    );
    // The end face it measured is inside the bar now, so the list has it lost; the holes stand.
    let row = kept(&mut s)[0].clone();
    assert_eq!((&row["state"], &row["parameter"]["value"]), (&json!("lost"), &json!(100.0)), "{row}");
    assert_eq!(errors(&s), Vec::<String>::new());
    assert_near(&holes_at(&mut s, "Bar", 3.0), &[10.0, 30.0, 50.0, 70.0, 90.0]);
    // Measured whole once more: after the step that made it so.
    let end = |x: f64| json!({"type": "face", "body": "Bar", "at": [x, 10, 5]});
    let row = run(&mut s, "measurement.add", json!({"value": "distance", "items": [end(0.0), end(130.0)]}));
    assert_eq!(row["parameter"], json!({"name": "Distance_1", "after": "Longer", "feature": s.doc.features[3].id, "value": 130.0}), "{row}");
    run(
        &mut s,
        "solid.box",
        json!({"corner": [0, 40, 0], "length": "Distance_1", "width": 5, "height": 5, "operation": "new_body", "body_name": "Rule", "name": "Rule"}),
    );

    run(&mut s, "timeline.rollback", json!({"position": 2}));
    let row = kept(&mut s)[1].clone();
    assert!(row["parameter"]["why"].as_str().unwrap().contains("`Longer`, which is past the history marker"), "{row}");
    run(&mut s, "timeline.rollback", json!({"position": "end"}));
    assert_eq!(errors(&s), Vec::<String>::new());

    // The step that makes a face measured can fail: it gives no number then.
    run(&mut s, "timeline.delete", json!({"features": ["Longer"]}));
    let after = s.doc.measurements[1].after;
    assert_eq!(after, Some(s.doc.features[2].id), "the step before the one deleted");
    let e = errors(&s).join("\n");
    assert!(e.starts_with("Rule: ") && e.contains("the measurement `Distance_1` has no value"), "{e}");
}

/// Between two placed components a distance is kept and listed, but components are placed after
/// every step, so it is no parameter, and the row says so. Neither is a number read off the mesh.
#[test]
fn a_measurement_no_step_has_is_no_parameter() {
    let mut s = Session::default();
    for (name, x) in [("A", 0.0), ("B", 30.0)] {
        run(&mut s, "component.create", json!({"name": name}));
        run(
            &mut s,
            "solid.box",
            json!({"corner": [x, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new_body", "body_name": name, "name": name}),
        );
        run(&mut s, "component.activate", json!({"component": 0}));
    }
    let world: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
    let face = |body: &str, x: f64| json!({"type": "face", "body": body, "at": [x, 5, 5]});
    let row = run(&mut s, "measurement.add", json!({"value": "distance", "items": [face(&world[0], 10.0), face(&world[1], 30.0)]}));
    assert_eq!(row["mm"], json!(20.0), "{row}");
    assert!(row["parameter"].get("name").is_none(), "{row}");
    assert!(row["parameter"]["why"].as_str().unwrap().contains("two placed components"), "{row}");
    // Inside one of them it is one.
    let row = run(&mut s, "measurement.add", json!({"value": "distance", "items": [face(&world[1], 30.0), face(&world[1], 40.0)]}));
    assert_eq!((&row["parameter"]["value"], &row["parameter"]["name"]), (&json!(10.0), &json!("Distance_2")), "{row}");
}

/// What a file says of a kept parameter can be anything: a step that is none, two of one name, a
/// name that is no name. The design opens, and nothing panics.
#[test]
fn a_broken_kept_parameter_opens_and_says_why_it_has_no_value() {
    let s = row_of_holes();
    let whole = serde_json::to_value(&*s.doc).unwrap();
    for (param, after) in [
        (json!("End_span"), json!(999)),
        (json!("End_span"), json!(null)),
        (json!(""), json!(0)),
        (json!("a.b"), json!(u64::MAX)),
        (json!("Row"), json!(1)),
    ] {
        let mut v = whole.clone();
        (v["measurements"][0]["param"], v["measurements"][0]["after"]) = (param.clone(), after.clone());
        let twin = v["measurements"][0].clone();
        v["measurements"].as_array_mut().unwrap().push(twin);
        let mut s = Session::new(serde_json::from_value(v).unwrap());
        let e = errors(&s).join("\n");
        assert!(e.contains("Row: "), "{param} {after}: {e}");
        kept(&mut s);
        run(&mut s, "parameters.list", json!({}));
        let _ = s.execute("timeline.edit", &json!({"feature": "Bar", "set": {"length": "End_span"}}));
        let _ = s.execute("measurement.edit", &json!({"measurement": 1, "name": "x"}));
    }
}

/// Fifty kept measurements that nothing uses cost an edit nothing, and one that is used is measured
/// once for each change of what it measures.
#[test]
fn only_a_kept_measurement_that_is_used_is_measured_by_an_edit() {
    use solidcraft_doc::measured_at::take_times_measured as measured;
    let mut s = row_of_holes();
    let end = |x: f64| json!({"type": "face", "body": "Bar", "at": [x, 10, 5]});
    for _ in 0..50 {
        run(&mut s, "measurement.add", json!({"value": "distance", "items": [end(0.0), end(100.0)]}));
    }
    measured();
    run(&mut s, "timeline.edit", json!({"feature": "Bar", "set": {"length": "110"}}));
    assert_eq!(measured(), 1, "the one in use");
    run(&mut s, "timeline.edit", json!({"feature": "First hole", "set": {"diameter": "5"}}));
    assert_eq!(measured(), 0, "a later step leaves it alone");
}

/// A block 20 × 10 × 10 mm with a ⌀4 mm hole from top to bottom, the area of its cut at half
/// height kept as `CutArea`, and a bar `CutArea / 20 mm` wide, 10 deep and 10 high (#45318).
fn block_with_kept_cut() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "body_name": "Block", "name": "Block"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 4, "height": 10, "base": [10, 5, 0], "operation": "cut", "targets": ["Block"], "name": "Hole"}));
    keep_cut(&mut s, "CutArea", "Block", json!({"plane": "XY", "at": "5 mm"}));
    run(
        &mut s,
        "solid.box",
        json!({"corner": [0, 30, 0], "length": "CutArea / 20 mm", "width": 10, "height": 10, "operation": "new_body", "body_name": "Bar", "name": "Bar"}),
    );
    s
}

/// The area `cut` has of `body` is kept as `name`: the row the command gives.
fn keep_cut(s: &mut Session, name: &str, body: &str, cut: Value) -> Value {
    run(s, "measurement.add", json!({"name": name, "value": "cut_area", "items": [{"type": "body", "body": body}], "cut": cut}))
}

fn cut_refusal(s: &mut Session, body: &str, cut: Value) -> String {
    refusal(s, "measurement.add", json!({"value": "cut_area", "items": [{"type": "body", "body": body}], "cut": cut}))
}

/// How wide `body` is, and the area of its section at half height, where the bar and the block are
/// both cut.
fn width_and_section(s: &mut Session, body: &str) -> (f64, f64) {
    let width = s.model.state().body(body).unwrap().body.exact_bounds().unwrap().size().x;
    let cut = run(s, "inspect.section.measure", json!({"plane": "XY", "at": 5, "bodies": [body]}));
    (width, cut["area_mm2"].as_f64().unwrap())
}

/// The areas of all kept cuts, `None` where one has none.
fn areas(s: &mut Session) -> Vec<Option<f64>> {
    kept(s).iter().map(|row| row["mm2"].as_f64()).collect()
}

fn assert_areas(s: &mut Session, want: &[f64]) {
    let got = areas(s);
    let near = got.len() == want.len() && got.iter().zip(want).all(|(a, b)| a.is_some_and(|a| (a - b).abs() < 1e-6));
    assert!(near, "{got:?} is not {want:?}: {:?}", kept(s));
}

/// The example of #45318, by hand: the cut is 20 · 10 − π · 2² = 187.4336 mm² and the bar 187.4336 /
/// 20 = 9.37168 mm wide, 93.7168 mm² where it is cut. With a ⌀6 mm hole the cut is 200 − π · 3² =
/// 171.7257 mm² and the bar 8.58628 mm wide, with nothing picked again, through a save too.
#[test]
fn the_area_of_a_cut_is_kept_and_sizes_a_later_step() {
    let of_hole = |r: f64| 200.0 - std::f64::consts::PI * r * r;
    let assert_bar = |s: &mut Session, r: f64| {
        assert_eq!(errors(s), Vec::<String>::new());
        assert_areas(s, &[of_hole(r)]);
        let (width, section) = width_and_section(s, "Bar");
        assert!((width - of_hole(r) / 20.0).abs() < 1e-7 && (section - of_hole(r) / 2.0).abs() < 1e-6, "{r}: {width} mm, {section} mm²");
        let (_, block) = width_and_section(s, "Block");
        assert!((block - of_hole(r)).abs() < 1e-6, "inspect.section.measure has another number: {block}");
    };
    assert!((of_hole(2.0) - 187.4336).abs() < 5e-5 && (of_hole(3.0) - 171.7257).abs() < 5e-5);
    let mut s = block_with_kept_cut();
    assert_bar(&mut s, 2.0);
    let row = kept(&mut s)[0].clone();
    assert_eq!((&row["value"], &row["state"], &row["exact"]), (&json!("cut_area"), &json!("ok"), &json!(true)), "{row}");
    assert_eq!(row["cut"], json!({"offset": "-(5 mm)", "origin": [0.0, 0.0, 5.0], "normal": [0.0, 0.0, 1.0]}), "{row}");
    assert_eq!((&row["parameter"]["name"], &row["parameter"]["after"]), (&json!("CutArea"), &json!("Hole")), "{row}");

    run(&mut s, "timeline.edit", json!({"feature": "Hole", "set": {"radius": "3"}}));
    assert_bar(&mut s, 3.0);
    // Undone and done again.
    run(&mut s, "edit.undo", json!({}));
    assert_bar(&mut s, 2.0);
    run(&mut s, "edit.redo", json!({}));
    assert_bar(&mut s, 3.0);

    let bytes = solidcraft_io::write_design_container(&s.doc).unwrap();
    let doc = solidcraft_io::read_design(&bytes).unwrap();
    assert_eq!(doc.measurements, s.doc.measurements);
    let saved = serde_json::to_string(&doc.measurements).unwrap();
    assert!(!saved.contains("171.7") && !saved.contains("187.4"), "no number is saved: {saved}");
    let mut opened = Session::new(doc);
    assert_bar(&mut opened, 3.0);
    run(&mut opened, "timeline.edit", json!({"feature": "Hole", "set": {"radius": "2"}}));
    assert_bar(&mut opened, 2.0);
    assert_eq!(run(&mut opened, "parameters.list", json!({"filter": "measured"}))["parameters"][0]["unit"], "mm²");
}

/// A step the cut waits for can't use its area, and the message names both steps. A later change
/// that leaves the cut alone does not make it wait longer.
#[test]
fn a_step_before_a_kept_cut_can_not_use_it() {
    let mut s = block_with_kept_cut();
    let before = s.doc.clone();
    let e = refusal(&mut s, "timeline.edit", json!({"feature": "Block", "set": {"width": "CutArea / 20 mm"}}));
    assert!(e.contains("circular") && e.contains("`CutArea` is measured after `Hole`, which comes after `Block`"), "{e}");
    let e = refusal(&mut s, "timeline.edit", json!({"feature": "Hole", "set": {"radius": "CutArea / 100 mm"}}));
    assert!(e.contains("`CutArea` is measured after `Hole`, so `Hole` cannot use it"), "{e}");
    assert_eq!(*before, *s.doc, "a refused change changes nothing");

    let on_top = json!({"corner": [0, 0, 10], "length": 5, "width": 10, "height": 5, "operation": "join", "targets": ["Block"], "name": "Top"});
    run(&mut s, "solid.box", on_top);
    let row = keep_cut(&mut s, "Again", "Block", json!({"plane": "XY", "at": 5}));
    assert_eq!(row["parameter"]["after"], "Hole", "{row}");
    // Through the block that was added: 5 · 10 = 50 mm², there only after it.
    let row = keep_cut(&mut s, "Above", "Block", json!({"plane": "XY", "at": 12}));
    assert_eq!(row["parameter"]["after"], "Top", "{row}");
    assert!((row["mm2"].as_f64().unwrap() - 50.0).abs() < 1e-6, "{row}");
}

/// Where the plane does not cut the body there is no area: neither 0 mm² nor the one before. It is
/// refused when it is kept, and later it stops what uses it with the reason.
#[test]
fn a_plane_that_misses_its_body_gives_a_reason_and_no_number() {
    let mut s = block_with_kept_cut();
    let before = s.doc.clone();
    for at in [15, -3] {
        let e = cut_refusal(&mut s, "Block", json!({"plane": "XY", "at": at}));
        assert!(e.contains("the plane doesn't cut `Block`"), "{at}: {e}");
    }
    assert_eq!(*before, *s.doc);

    run(&mut s, "timeline.edit", json!({"feature": "Block", "set": {"height": "4"}}));
    let row = kept(&mut s)[0].clone();
    assert_eq!(row["state"], "unchecked", "{row}");
    assert!(row.get("mm2").is_none() && row["why"].as_str().unwrap().contains("the plane doesn't cut `Block`"), "{row}");
    assert!(row["parameter"].get("value").is_none() && row["parameter"]["why"].as_str().unwrap().contains("doesn't cut `Block`"), "{row}");
    let e = errors(&s).join("\n");
    assert!(e.starts_with("Bar: ") && e.contains("the measurement `CutArea` has no value: the plane doesn't cut `Block`"), "{e}");
    run(&mut s, "timeline.edit", json!({"feature": "Block", "set": {"height": "10"}}));
    assert_eq!(errors(&s), Vec::<String>::new());
    assert_areas(&mut s, &[200.0 - 4.0 * std::f64::consts::PI]);

    // Behind the marker the hole is not there yet, and the area at its step is no other step's.
    run(&mut s, "timeline.suppress", json!({"features": ["Block"], "suppressed": true}));
    let row = kept(&mut s)[0].clone();
    assert!(row["state"] == "not_now" && row.get("mm2").is_none() && row["parameter"].get("value").is_none(), "{row}");
    assert!(errors(&s).join("\n").contains("the measurement `CutArea` has no value"), "{:?}", errors(&s));
    run(&mut s, "timeline.suppress", json!({"features": ["Block"], "suppressed": false}));
    assert_eq!(errors(&s), Vec::<String>::new());
    run(&mut s, "timeline.delete", json!({"features": ["Block"]}));
    let row = kept(&mut s)[0].clone();
    assert!(row["state"] == "lost" && row.get("mm2").is_none() && row["parameter"].get("value").is_none(), "{row}");
}

/// A block 20 × 10 mm up to z = 10 and 10 × 10 mm from there to z = 20: a cut is 200 mm² below the
/// step and 100 mm² above it.
fn stepped_block() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "body_name": "Block", "name": "Base"}));
    run(
        &mut s,
        "solid.box",
        json!({"corner": [0, 0, 10], "length": 10, "width": 10, "height": 10, "operation": "join", "targets": ["Block"], "name": "Top"}),
    );
    s
}

/// A cut on a construction plane goes with the plane. Suppressed or deleted, the plane takes the area
/// with it, and the reason names the plane.
#[test]
fn a_kept_cut_follows_its_construction_plane() {
    let mut s = stepped_block();
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": "5 mm", "name": "Level"}));
    let row = keep_cut(&mut s, "Cut", "Block", json!({"plane": "Level"}));
    assert_eq!((&row["cut"]["follows"], &row["parameter"]["after"]), (&json!("Level"), &json!("Level")), "{row}");
    // 8 mm on against its normal, down to z = -3, it misses the block; 8 mm up it cuts at z = 13.
    let e = cut_refusal(&mut s, "Block", json!({"plane": "Level", "offset": "8 mm"}));
    assert!(e.contains("the plane doesn't cut `Block`"), "{e}");
    keep_cut(&mut s, "Higher", "Block", json!({"plane": "Level", "offset": "-8 mm"}));
    let rule =
        json!({"corner": [0, 30, 0], "length": "Cut / 10 mm", "width": 5, "height": 5, "operation": "new_body", "body_name": "Rule", "name": "Rule"});
    run(&mut s, "solid.box", rule);
    assert_areas(&mut s, &[200.0, 100.0]);
    assert!((width_and_section(&mut s, "Rule").0 - 20.0).abs() < 1e-9);

    run(&mut s, "timeline.edit", json!({"feature": "Level", "set": {"plane.distance": "11 mm"}}));
    assert_eq!(errors(&s), Vec::<String>::new());
    assert_areas(&mut s, &[100.0, 100.0]);
    assert!((width_and_section(&mut s, "Rule").0 - 10.0).abs() < 1e-9);
    // The plane can't use the area it gives.
    let e = refusal(&mut s, "timeline.edit", json!({"feature": "Level", "set": {"plane.distance": "Cut / 40 mm"}}));
    assert!(e.contains("`Cut` is measured after `Level`, so `Level` cannot use it"), "{e}");

    run(&mut s, "timeline.suppress", json!({"features": ["Level"], "suppressed": true}));
    let row = kept(&mut s)[0].clone();
    assert!(row["state"] == "not_now" && row["why"].as_str().unwrap().contains("`Level`, which its plane is on, is not in the model"), "{row}");
    assert_eq!(areas(&mut s), [None, None]);
    let e = errors(&s).join("\n");
    assert!(e.starts_with("Rule: ") && e.contains("the measurement `Cut` has no value") && e.contains("Level"), "{e}");
    run(&mut s, "timeline.suppress", json!({"features": ["Level"], "suppressed": false}));
    assert_areas(&mut s, &[100.0, 100.0]);
    run(&mut s, "timeline.delete", json!({"features": ["Level"]}));
    let row = kept(&mut s)[0].clone();
    assert!(row["state"] == "lost" && row["why"].as_str().unwrap().contains("`Level`, which its plane is on, was deleted"), "{row}");
    assert_eq!(areas(&mut s), [None, None]);
}

/// The distance of a cut can be an expression: it follows the parameter, which takes the measurement
/// among what uses it and along when it is renamed. What the model measures is refused there, also
/// through a parameter: the model can wait for the area.
#[test]
fn the_distance_of_a_kept_cut_can_use_a_parameter() {
    let mut s = stepped_block();
    run(&mut s, "parameters.add", json!({"name": "level", "expression": "30 mm"}));
    keep_cut(&mut s, "Cut", "Block", json!({"plane": "XY", "at": "level / 2"}));
    let rule =
        json!({"corner": [0, 30, 0], "length": "Cut / 10 mm", "width": 5, "height": 5, "operation": "new_body", "body_name": "Rule", "name": "Rule"});
    run(&mut s, "solid.box", rule);
    assert_areas(&mut s, &[100.0]);
    // At half of 10 mm the cut is below the step. The model at its step is the one before.
    run(&mut s, "parameters.change", json!({"name": "level", "expression": "10 mm"}));
    assert_eq!(errors(&s), Vec::<String>::new());
    assert_areas(&mut s, &[200.0]);
    assert!((width_and_section(&mut s, "Rule").0 - 20.0).abs() < 1e-9);

    let users: Vec<String> = s.doc.param_users("level").iter().map(solidcraft_doc::ParamUser::describe).collect();
    assert_eq!(users, ["measurement Cut (distance)"]);
    let e = refusal(&mut s, "parameters.delete", json!({"name": "level"}));
    assert!(e.contains("measurement Cut"), "{e}");
    run(&mut s, "parameters.rename", json!({"name": "level", "new_name": "height"}));
    let row = kept(&mut s)[0].clone();
    assert!(row["cut"]["offset"].as_str().unwrap().contains("height / 2"), "{row}");
    assert_areas(&mut s, &[200.0]);

    let e = cut_refusal(&mut s, "Block", json!({"plane": "XY", "at": "Cut / 10 mm"}));
    assert!(e.contains("the distance of its plane uses `Cut`, which is measured in the model"), "{e}");
    run(&mut s, "parameters.change", json!({"name": "height", "expression": "Cut / 10 mm"}));
    let row = kept(&mut s)[0].clone();
    assert!(row.get("mm2").is_none() && row["why"].as_str().unwrap().contains("uses `Cut`, which is measured in the model"), "{row}");
    assert!(errors(&s).join("\n").contains("the measurement `Cut` has no value"), "{:?}", errors(&s));
}

/// A cut stays in its body: the plane goes along when the component is moved or turned, into another
/// component and with a body moved to another one.
#[test]
fn a_kept_cut_goes_with_the_component_of_its_body() {
    let want = 200.0 - 4.0 * std::f64::consts::PI;
    let mut s = Session::default();
    let made = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    let (part, first) = (made["component"].clone(), made["occurrence"].clone());
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "body_name": "Block", "name": "Block"}));
    let hole = json!({"diameter": 4, "height": 10, "base": [10, 5, 0], "operation": "cut", "targets": ["Block"], "name": "Hole"});
    run(&mut s, "solid.cylinder", hole);
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": "5 mm", "name": "Level"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": first, "translate": [100, 0, 50], "capture": true}));
    // Picked where the design shows it: half height is z = 55 there.
    keep_cut(&mut s, "Fixed", "Block", json!({"plane": "XY", "at": 55}));
    let row = keep_cut(&mut s, "Follows", "Block", json!({"plane": "Level"}));
    assert_eq!(row["cut"]["origin"], json!([100.0, 0.0, 55.0]), "{row}");
    assert_eq!(kept(&mut s).iter().map(|r| r["parameter"]["after"].clone()).collect::<Vec<_>>(), ["Hole", "Level"]);
    assert_areas(&mut s, &[want, want]);

    run(&mut s, "occurrence.move", json!({"occurrence": first, "translate": [0, 0, 30], "axis": [1, 0, 0], "angle": "90 deg", "capture": true}));
    assert_areas(&mut s, &[want, want]);
    let turned = kept(&mut s)[0]["cut"]["normal"].clone();
    assert!(close(&turned, [0.0, -1.0, 0.0]), "a quarter turn about X takes Z to -Y: {turned}");

    let outer = run(&mut s, "component.create", json!({"name": "Assembly", "grounded": false}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.reparent", json!({"occurrence": first, "parent": outer["component"]}));
    assert_areas(&mut s, &[want, want]);
    let e = errors(&s);
    assert_eq!(e, Vec::<String>::new());

    // The features moved to the design's root: the plane is written in its coordinates from then on.
    run(&mut s, "component.move_features", json!({"features": ["Block", "Hole", "Level"], "component": 0}));
    assert_areas(&mut s, &[want, want]);
    let rows = kept(&mut s);
    assert!(rows.iter().all(|r| r["items"][0].get("occurrence").is_none() && r["parameter"]["value"].is_number()), "{rows:?}");
    // The body alone back into the part: a step of its own.
    run(&mut s, "component.move_bodies", json!({"component": part, "bodies": ["Block"]}));
    assert_areas(&mut s, &[want, want]);
    // The plane `Level` is left in the root: two components, as between two bodies.
    let rows = kept(&mut s);
    assert!((rows[0]["parameter"]["value"].as_f64().unwrap() - want).abs() < 1e-6, "{rows:?}");
    assert!(rows[1]["parameter"]["why"].as_str().unwrap().contains("in another placed component than the body"), "{rows:?}");
}

/// Where a component has a body that was moved in it, as an import does, is no part of the model. A
/// ball of 10 mm radius is cut at z = 105: with its centre at z = 97 that is 8 mm off the centre, π ·
/// (10² − 8²) = 36π mm², and at z = 99 it is 64π mm², in the list and in the step that uses it. A step
/// that takes the ball to another component takes the plane along.
#[test]
fn a_kept_cut_follows_where_its_component_has_the_body() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.sphere", json!({"radius": 10, "center": [0, 0, 0], "body_name": "Ball", "name": "Ball"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": part["occurrence"], "translate": [0, 40, 0], "capture": true}));
    let put = |s: &mut Session, z: f64| {
        let offset = solidcraft_doc::rigid(cad_values::Vec3::new(0.0, 0.0, z), cad_values::Vec3::ZERO, cad_values::Vec3::Z, 0.0);
        s.doc_mut().body_offsets.insert("Ball".into(), offset);
        s.refresh();
    };
    put(&mut s, 97.0);
    keep_cut(&mut s, "CutArea", "Ball", json!({"plane": "XY", "at": 105}));
    let bar = json!({"length": "CutArea / 20 mm", "width": 10, "height": 10, "corner": [0, -40, 0], "operation": "new_body", "body_name": "Bar", "name": "Bar"});
    run(&mut s, "solid.box", bar);
    let check = |s: &mut Session, want: f64| {
        assert_eq!(errors(s), Vec::<String>::new());
        assert_areas(s, &[want]);
        let wide = s.model.state().body("Bar").unwrap().body.exact_bounds().unwrap().size().x;
        assert!((wide - want / 20.0).abs() < 1e-9, "the bar is {wide} mm wide for {want} mm²");
    };
    check(&mut s, 36.0 * std::f64::consts::PI);
    put(&mut s, 99.0);
    check(&mut s, 64.0 * std::f64::consts::PI);
    run(&mut s, "component.move_bodies", json!({"component": 0, "bodies": ["Ball"]}));
    check(&mut s, 64.0 * std::f64::consts::PI);
    let step = s.doc.features.last().unwrap().id;
    run(&mut s, "timeline.suppress", json!({"features": [step], "suppressed": true}));
    check(&mut s, 64.0 * std::f64::consts::PI);
}

/// A plane of the section on show is kept as it is, and is measured with the section gone. A slice cuts
/// twice, so a point says which cut it is. A plane of a saved section goes on following its plane.
#[test]
fn a_plane_of_the_section_on_show_is_kept_with_its_body() {
    let mut s = stepped_block();
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": "5 mm", "name": "Level"}));
    // 4 mm about z = 10: one wall is below the step, one above it.
    run(&mut s, "inspect.section", json!({"plane": "XY", "at": 10, "slice": 4}));
    let e = cut_refusal(&mut s, "Block", json!({"section": 1}));
    assert!(e.contains("plane 1 is a slice, which cuts twice"), "{e}");
    let e = cut_refusal(&mut s, "Block", json!({"section": 1, "point": [5, 5, 10]}));
    assert!(e.contains("the point isn't on the section's plane 1"), "{e}");
    let e = cut_refusal(&mut s, "Block", json!({"section": 7}));
    assert!(e.contains("no plane 7"), "{e}");
    let e = cut_refusal(&mut s, "Block", json!({"section": 1, "plane": "XY"}));
    assert!(e.contains("not both"), "{e}");
    keep_cut(&mut s, "Lower", "Block", json!({"section": 1, "point": [5, 5, 8]}));
    keep_cut(&mut s, "Upper", "Block", json!({"section": 1, "point": [5, 5, 12]}));
    run(&mut s, "inspect.section", json!({"plane": "Level", "offset": "-2 mm", "slice": 2, "follow": true, "save": "Station", "flip": true}));
    // About z = 5 + 2, the walls are at 6 and 8.
    let row = keep_cut(&mut s, "Station", "Block", json!({"section": 1, "point": [5, 5, 8]}));
    assert_eq!((&row["cut"]["follows"], &row["cut"]["origin"]), (&json!("Level"), &json!([0.0, 0.0, 8.0])), "{row}");
    run(&mut s, "inspect.section", json!({"clear": true}));
    assert_areas(&mut s, &[200.0, 100.0, 200.0]);
    // 2.5 mm up, the lower wall would still be below the step at 8.5 and the one kept is at 10.5.
    run(&mut s, "timeline.edit", json!({"feature": "Level", "set": {"plane.distance": "7.5 mm"}}));
    assert_areas(&mut s, &[200.0, 100.0, 100.0]);
}

/// The face a cut's plane is on can be of another body than the one cut, and goes its own way: a step
/// takes that body to another component, which is moved then, and back. The block is 20 × 10 mm up to
/// z = 10 and 10 × 10 mm above, so the top of the post at z = 5 cuts 200 mm² and at z = 15 100 mm².
#[test]
fn a_kept_cut_follows_a_face_of_another_body_to_another_component() {
    use solidcraft_geom::prelude::*;
    let mut s = stepped_block();
    let post = json!({"corner": [30, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new_body", "body_name": "Post", "name": "Post"});
    run(&mut s, "solid.box", post);
    let top = {
        let body = &s.model.state().body("Post").unwrap().body.clone();
        (0..6).find(|i| body.face_plane(*i).is_some_and(|p| p.normal().z > 0.5)).unwrap()
    };
    let at_post = json!({"follow": {"body": "Post", "face": top}, "save": "At the post"});
    run(&mut s, "inspect.section", at_post);
    let row = keep_cut(&mut s, "CutArea", "Block", json!({"section": 1}));
    assert!(row["cut"]["follows"].as_str().unwrap().contains("Post") && row["parameter"]["after"] == "Post", "{row}");
    run(&mut s, "inspect.section", json!({"clear": true}));
    assert_areas(&mut s, &[200.0]);
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": part["occurrence"], "translate": [0, 40, 7], "capture": true}));

    run(&mut s, "component.move_bodies", json!({"component": part["component"], "bodies": ["Post"]}));
    assert_areas(&mut s, &[200.0]);
    // Components are placed after every step, so there is no number for one.
    let row = kept(&mut s)[0].clone();
    assert!(row["parameter"]["why"].as_str().unwrap().contains("in another placed component than the body"), "{row}");
    run(&mut s, "occurrence.move", json!({"occurrence": part["occurrence"], "translate": [0, 0, 10], "capture": true}));
    assert_areas(&mut s, &[100.0]);
    // The step suppressed leaves the post where it was made, and the cut with it.
    let step = s.doc.features.last().unwrap().id;
    run(&mut s, "timeline.suppress", json!({"features": [step], "suppressed": true}));
    assert_areas(&mut s, &[200.0]);
    run(&mut s, "timeline.suppress", json!({"features": [step], "suppressed": false}));
    assert_areas(&mut s, &[100.0]);
    // The block into the same component: both are in one again, and the cut stays where it is.
    run(&mut s, "component.move_bodies", json!({"component": part["component"], "bodies": ["Block"]}));
    assert_areas(&mut s, &[100.0]);
}

/// A plane keeps its angle to what it follows when a step takes that body to a component that is turned,
/// where an axis runs along another coordinate: here an edge of the block that is cut, and the axis
/// and the flat end of a pin beside it, all along X. The plane z = 7 − 0.75 · (x − 5) is in the block from
/// x = 0 to where it leaves it below at x = 5 + 7/0.75, and lies 10 mm deep in y.
#[test]
fn a_tilted_cut_turns_with_what_it_follows() {
    let area = (5.0 + 7.0 / 0.75) * 10.0 / 0.8;
    for (body, end) in [("Block", false), ("Pin", false), ("Pin", true)] {
        let mut s = stepped_block();
        let pin = json!({"base": [40, 5, 5], "axis": "X", "radius": 2, "height": 5, "operation": "new_body", "body_name": "Pin", "name": "Pin"});
        run(&mut s, "solid.cylinder", pin);
        let follow = {
            let (block, pin) = (s.model.state().body("Block").unwrap().body.clone(), s.model.state().body("Pin").unwrap().body.clone());
            let front =
                |e: &usize| solidcraft_kernel::edge_middle(&block, *e).unwrap().is_some_and(|p| close(&json!([p.x, p.y, p.z]), [10.0, 0.0, 0.0]));
            let face = |f: &usize| pin.face_plane(*f).is_some() == end;
            match body {
                "Block" => json!({"body": body, "edge": (0..block.topology().edge_count()).find(front).unwrap()}),
                _ => json!({"body": body, "face": (0..3).find(face).unwrap()}),
            }
        };
        let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let turned = json!({"occurrence": part["occurrence"], "axis": [0, 0, 1], "angle": "90 deg", "translate": [3, 40, 7], "capture": true});
        run(&mut s, "occurrence.move", turned);
        let tilted = json!({"plane": {"origin": [5, 5, 7], "normal": [0.6, 0, 0.8]}, "follow": follow, "save": "Tilted"});
        run(&mut s, "inspect.section", tilted);
        keep_cut(&mut s, "CutArea", "Block", json!({"section": 1}));
        assert_areas(&mut s, &[area]);

        run(&mut s, "component.move_bodies", json!({"component": part["component"], "bodies": [body]}));
        assert_areas(&mut s, &[area]);
        if body == "Block" {
            // As a parameter it is measured before that step, where the block was made.
            let row = kept(&mut s)[0].clone();
            assert!(row["parameter"]["value"].as_f64().is_some_and(|v| (v - area).abs() < 1e-9), "{row}");
        }
        // The same plane is picked there again.
        run(&mut s, "inspect.section", json!({"clear": true}));
        run(&mut s, "inspect.section", json!({"plane": {"origin": [5, 5, 7], "normal": [0.6, 0, 0.8]}, "follow": follow, "save": "Again"}));
        keep_cut(&mut s, "Again", "Block", json!({"section": 1}));
        assert_areas(&mut s, &[area, area]);
    }
}

/// A kept measurement is renamed with its name in expressions also when the step it was measured after
/// was deleted, and every step before that: what uses the name follows it.
#[test]
fn a_kept_measurement_without_its_step_is_renamed_in_expressions_too() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 30, "width": 5, "height": 5, "body_name": "Rod", "name": "Rod"}));
    let edge = json!([{"type": "edge", "body": "Rod", "at": [15, 0, 0]}]);
    let id = run(&mut s, "measurement.add", json!({"name": "Span", "value": "length", "items": edge}))["id"].clone();
    let rule = json!({"corner": [0, 40, 0], "length": "Span", "width": 5, "height": 5, "operation": "new_body", "body_name": "Rule", "name": "Rule"});
    run(&mut s, "solid.box", rule);
    run(&mut s, "timeline.delete", json!({"features": ["Rod"]}));
    assert!(s.doc.measurements[0].after.is_none() && s.doc.measurements[0].param.as_deref() == Some("Span"), "{:?}", s.doc.measurements);

    let row = run(&mut s, "measurement.edit", json!({"measurement": id, "name": "Reach"}));
    assert_eq!((&row["name"], &row["parameter"]["name"]), (&json!("Reach"), &json!("Reach")), "{row}");
    let e = errors(&s);
    assert!(e.len() == 1 && e[0].contains("`Reach`") && !e[0].contains("Span"), "{e:?}");
}

/// What has no exact cut is refused with the reason, as `inspect.section.measure` leaves it out, and
/// so is a sheet whose perforation is no part of its body.
#[test]
fn a_cut_that_can_not_be_measured_exactly_is_refused() {
    let (_, dir) = session("kept-cut-mesh");
    let stl = dir.join("cube.stl").to_string_lossy().to_string();
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20}));
    run(&mut s, "file.export", json!({"path": stl}));
    run(&mut s, "file.insert_mesh", json!({"path": stl}));
    let mesh = s.model.state().bodies.iter().find(|b| b.body.is_mesh()).unwrap().name.clone();
    let e = cut_refusal(&mut s, &mesh, json!({"plane": "XY", "at": 5}));
    assert!(e.contains("mesh body: it has no exact faces to section"), "{e}");
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[40, 0], [40, 25]], "ids": ["l1"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "S", "curves": ["l1"], "distance": 10, "body_name": "Wall"}));
    let e = cut_refusal(&mut s, "Wall", json!({"plane": "XY", "at": 5}));
    assert!(e.contains("open body: its section encloses no area"), "{e}");

    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "Panel 0.8", "thickness": "0.8", "active": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Blank"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Blank", "body_name": "Panel"}));
    let row = keep_cut(&mut s, "Panel cut", "Panel", json!({"plane": {"origin": [0, 5, 0], "normal": [0, 1, 0]}}));
    assert!((row["mm2"].as_f64().unwrap() - 16.0).abs() < 1e-6, "20 · 0.8: {row}");
    run(&mut s, "sheet.perforate", json!({"diameter": "2", "pitch": "10", "margin": "1", "pattern": "square"}));
    let row = kept(&mut s)[0].clone();
    assert!(row.get("mm2").is_none() && row["why"].as_str().unwrap().contains("the holes of its perforation are not in the body"), "{row}");
}

/// A cut can be picked again, by its plane or its body. A cut without a plane, a plane without a cut, a
/// face and two bodies are refused.
#[test]
fn a_kept_cut_is_picked_again_and_a_wrong_call_changes_nothing() {
    let mut s = stepped_block();
    run(&mut s, "solid.box", json!({"corner": [40, 0, 0], "length": 6, "width": 10, "height": 20, "operation": "new_body", "body_name": "Post"}));
    let row = keep_cut(&mut s, "Cut", "Block", json!({"plane": "XY", "at": 5}));
    let id = row["id"].clone();
    let body = |name: &str| json!({"type": "body", "body": name});
    let before = s.doc.clone();
    let cut = json!({"plane": "XY", "at": 5});
    for (command, params, why) in [
        ("measurement.add", json!({"value": "cut_area", "items": [body("Block")]}), "`cut_area` needs `cut`"),
        ("measurement.add", json!({"value": "volume", "items": [body("Block")], "cut": cut}), "`cut` goes with the value `cut_area`"),
        ("measurement.add", json!({"value": "cut_area", "items": [body("Block"), body("Post")], "cut": cut}), "measured of one body"),
        (
            "measurement.add",
            json!({"value": "cut_area", "items": [{"type": "face", "body": "Post", "at": [43, 5, 20]}], "cut": cut}),
            "of a body, not of a face",
        ),
        ("measurement.add", json!({"value": "cut_area", "items": [body("Post")], "cut": {}}), "`plane` must be XY"),
        (
            "measurement.add",
            json!({"value": "cut_area", "items": [body("Post")], "cut": {"plane": "XY", "point": [0, 0, 0]}}),
            "`point` goes with `section`",
        ),
        ("measurement.add", json!({"value": "cut_area", "items": [body("Post")], "cut": {"plane": "XY", "at": 5, "offset": 5}}), "not both"),
        ("measurement.add", json!({"value": "cut_area", "items": [body("Post")], "cut": {"plane": "XY", "at": "level"}}), "level"),
        ("measurement.edit", json!({"measurement": id, "items": [{"type": "face", "body": "Post", "at": [43, 5, 20]}]}), "of a body, not of a face"),
        ("measurement.edit", json!({"measurement": id, "cut": {"plane": "XY", "at": 50}}), "the plane doesn't cut `Block`"),
    ] {
        let e = refusal(&mut s, command, params);
        assert!(e.contains(why), "{command}, {why}: {e}");
    }
    assert_eq!(*before, *s.doc);
    run(&mut s, "measurement.edit", json!({"measurement": id, "cut": {"plane": "XY", "at": 15}}));
    assert_areas(&mut s, &[100.0]);
    run(&mut s, "measurement.edit", json!({"measurement": id, "items": [body("Post")]}));
    assert_areas(&mut s, &[60.0]);
    run(&mut s, "measurement.edit", json!({"measurement": id, "name": "Post cut"}));
    assert_eq!(kept(&mut s)[0]["parameter"]["name"], "Post_cut");
    assert_areas(&mut s, &[60.0]);
}

/// The area a picked cut face shows can be kept when it is all of the body's cut in that plane: not a
/// piece of it, and not where another plane of the section can hide a part.
#[test]
fn a_whole_cut_face_can_be_kept_and_a_part_of_one_not() {
    use crate::{NotKept, Sel};
    let mut s = plate_pin_and_stop();
    let cut = |x: f64, y: f64| Sel::CutFace { body: "Plate".into(), plane: 1, point: cad_values::Vec3::new(x, y, 5.0) };
    // Through the hole the plate is cut in two pieces.
    run(&mut s, "inspect.section", json!({"plane": "XZ", "at": 20}));
    let piece = cut(5.0, 20.0);
    assert_eq!(s.cut_area_item(&piece), Err(NotKept::CutPart), "nobody has looked for it yet");
    s.cut_face(&piece).unwrap();
    assert_eq!(s.cut_area_item(&piece), Err(NotKept::CutPart));
    // Beside the hole it is one piece, 60 · 10 mm².
    run(&mut s, "inspect.section", json!({"plane": "XZ", "at": 35}));
    let whole = cut(5.0, 35.0);
    s.cut_face(&whole).unwrap();
    let mut params = s.cut_area_item(&whole).unwrap();
    params["value"] = json!("cut_area");
    let row = run(&mut s, "measurement.add", params);
    assert_eq!((&row["name"], &row["parameter"]["name"]), (&json!("Cut area 1"), &json!("Cut_area_1")), "{row}");
    assert!((row["mm2"].as_f64().unwrap() - 600.0).abs() < 1e-6, "{row}");
    run(&mut s, "inspect.section", json!({"plane": "YZ", "at": 30, "add": true}));
    s.cut_face(&whole).unwrap();
    assert_eq!(s.cut_area_item(&whole), Err(NotKept::CutPart), "the other plane hides a half of it");
    assert_eq!(s.cut_area_item(&Sel::Body { name: "Plate".into() }), Err(NotKept::CutFace));
}
