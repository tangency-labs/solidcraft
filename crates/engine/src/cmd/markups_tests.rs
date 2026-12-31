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

#[test]
fn a_cached_angle_between_coincident_placements_cannot_validate_a_duplicate_edge() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name":"Part"}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Cube"}));
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "occurrence.copy", json!({"component":"Part","translate":[0,0,0]}));
    let world = s.world_state().unwrap();
    let edge = |i: usize| json!({"type":"edge","body":world.bodies[i].name,"at":[5,0,0]});
    let good = run(&mut s, "measurement.add", json!({"value":"angle","items":[edge(0),edge(1)]}));
    assert_eq!(good["exact"], true);
    assert_eq!(good["deg"].as_f64(), Some(0.0));
    let same = json!([edge(0), edge(0)]);
    refusal(&mut s, "measurement.add", json!({"value":"angle","items":same}));
    refusal(&mut s, "measurement.edit", json!({"measurement":good["id"],"items":same}));
    assert_eq!(kept(&mut s), [good]);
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

/// Out of the root into a component and back, with the way back off: the body is in the component.
#[test]
fn a_kept_measurement_is_found_where_the_transfer_back_is_suppressed() {
    let mut s = plate_pin_and_stop();
    run(&mut s, "measurement.add", json!({"value": "volume", "items": [{"type": "body", "body": "Pin"}]}));
    let volume = numbers(&mut s)[0].0.unwrap();
    let made = run(&mut s, "component.from_bodies", json!({"bodies": ["Pin"]}));
    assert_numbers(&mut s, &[volume]);
    run(&mut s, "component.move_bodies", json!({"bodies": ["Pin"], "component": 0}));
    assert!(kept(&mut s)[0]["items"][0].get("occurrence").is_none());
    let back = s.doc.features.last().unwrap().id;
    run(&mut s, "timeline.suppress", json!({"feature": back, "suppressed": true}));
    assert_numbers(&mut s, &[volume]);
    let occurrence = s.doc.occurrences.iter().find(|o| json!(o.component) == made["components"][0]["component"]).unwrap().id;
    assert_eq!(kept(&mut s)[0]["items"][0]["occurrence"], json!([occurrence]));
    run(&mut s, "timeline.suppress", json!({"feature": back, "suppressed": false}));
    assert_numbers(&mut s, &[volume]);
}

/// Of two placements of a part made into sheet metal, one gives its body away and goes: the other
/// one's measurement is not that body's.
#[test]
fn a_kept_measurement_never_takes_a_converted_body_that_left_from_another_placement() {
    let mut s = Session::default();
    let comp = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 2, "body_name": "Plate", "name": "Plate"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.copy", json!({"component": comp["component"], "translate": [0, 0, 50]}));
    let first = comp["occurrence"].as_u64().unwrap();
    let second = s.doc.occurrences.iter().map(|o| o.id).max().unwrap();
    run(&mut s, "measurement.add", json!({"value": "volume", "items": [{"type": "body", "body": "Plate"}]}));
    assert_eq!(kept(&mut s)[0]["items"][0]["occurrence"], json!([first]));
    run(&mut s, "component.activate", json!({"component": comp["component"]}));
    run(&mut s, "sheet.convert", json!({"body": "Plate", "face": [30, 20, 2]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let volume = numbers(&mut s)[0].0.unwrap();
    let sheet = s.model.state().bodies[0].name.clone();
    run(&mut s, "component.move_bodies", json!({"bodies": [sheet], "component": 0, "from_path": [second]}));
    assert_eq!(numbers(&mut s)[0], (None, "lost".to_string()));
    run(&mut s, "selection.delete", json!({"occurrences": [second]}));
    assert_eq!(numbers(&mut s)[0], (None, "lost".to_string()), "volume {volume}");
}

/// Where a label stands changes no geometry and moves no part.
#[test]
fn moving_a_kept_label_neither_evaluates_the_design_nor_solves_its_joints() {
    let mut s = plate_pin_and_stop();
    run(&mut s, "measurement.add", json!({"value": "volume", "items": [{"type": "body", "body": "Pin"}]}));
    let made = run(&mut s, "component.from_bodies", json!({"bodies": ["Plate", "Pin"]}));
    assert_eq!(made["components"].as_array().map(Vec::len), Some(2));
    run(&mut s, "joint.create", json!({"type": "rigid", "a": {"face": [5, 5, 10]}, "b": {"face": [20, 20, 15]}}));
    let volume = numbers(&mut s)[0].0.unwrap();
    let id = s.doc.measurements[0].id;
    let (model, world) = (s.model.state(), s.world_state().unwrap());
    super::super::joints::solve_counts::take();
    for params in [
        json!({"measurement": id, "visible": true}),
        json!({"measurement": id, "visible": true, "position": [0.2, 0.7]}),
        json!({"measurement": id, "visible": false}),
    ] {
        run(&mut s, "measurement.callout", params);
        assert!(std::sync::Arc::ptr_eq(&world, &s.world_state().unwrap()), "the placed parts are kept as they are");
    }
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.measurements[0].show_callout);
    assert_numbers(&mut s, &[volume]);
    assert!(std::sync::Arc::ptr_eq(&model, &s.model.state()));
    assert_eq!(super::super::joints::solve_counts::take(), (0, 0));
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
    // Suppression is independent of undo. The sibling comes back in its own placement even
    // when the design is opened without the transfer's undo step.
    let transfer = s.doc.features.last().unwrap().id;
    let bytes = solidcraft_io::write_design_container(&s.doc).unwrap();
    let mut reopened = Session::new(solidcraft_io::read_design(&bytes).unwrap());
    assert_eq!(kept(&mut reopened)[3]["state"], "lost");
    run(&mut reopened, "timeline.suppress", json!({"feature":transfer,"suppressed":true}));
    let restored = kept(&mut reopened);
    assert_eq!(restored[3]["state"], "ok", "{restored:?}");
    assert_eq!(restored[3]["items"][0]["occurrence"], json!([second]));
    run(&mut reopened, "timeline.suppress", json!({"feature":transfer,"suppressed":false}));
    assert_eq!(kept(&mut reopened)[3]["state"], "lost");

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

    // The radii are exact, but the full turns and axial limits come from the display mesh.
    let max = run(&mut s, "measurement.add", json!({"value": "max_distance", "items": [pin, hole]}));
    assert_eq!(max["exact"], false, "{max}");
    assert_eq!(kept(&mut s).last().unwrap()["exact"], false);

    // The farthest distance is read off points of the display mesh.
    let r = run(&mut s, "measurement.add", json!({"value": "max_distance", "items": [side, face("Stop", [70.3, 20.0, 5.0])]}));
    assert_eq!(r["exact"], false, "{r}");

    for (value, items, says) in [
        ("diameter", json!([top]), "one round face"),
        ("distance", json!([top]), "two different items"),
        ("distance", json!([top, top]), "two different items"),
        ("length", json!([rim, long]), "one edge"),
        ("area", json!([rim]), "one face"),
        ("volume", json!([top]), "closed bodies"),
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

/// The two blocks of #44982, 40 × 20 × 10 mm on top of each other: 7.85 g/cm³ below, 2.70 above.
fn two_blocks() -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name": "long", "expression": "40 mm"}));
    run(&mut s, "solid.box", json!({"length": "long", "width": 20, "height": 10, "body_name": "Lower", "name": "Lower block"}));
    run(
        &mut s,
        "solid.box",
        json!({"length": "long", "width": 20, "height": 10, "corner": [0, 0, 10], "operation": "new_body", "body_name": "Upper", "name": "Upper block"}),
    );
    run(&mut s, "material.create", json!({"name": "Heavy", "density_g_cm3": 7.85}));
    run(&mut s, "material.create", json!({"name": "Light", "density_g_cm3": 2.7}));
    run(&mut s, "material.assign", json!({"bodies": ["Lower"], "material": "Heavy"}));
    run(&mut s, "material.assign", json!({"bodies": ["Upper"], "material": "Light"}));
    s
}

/// Keep every value of Properties for the whole design.
fn keep_properties(s: &mut Session) {
    for (name, value) in [
        ("Weight", "mass"),
        ("Room", "volume"),
        ("Skin", "surface_area"),
        ("Balance", "center_of_mass"),
        ("Middle", "center_of_volume"),
        ("J", "inertia"),
        ("Main", "principal_moments"),
        ("Gyration", "radii_of_gyration"),
    ] {
        run(s, "measurement.add", json!({"name": name, "value": value, "items": [{"type": "component"}]}));
    }
}

/// The numbers of the kept measurement `name`, as the list has them now.
fn figures(s: &mut Session, name: &str) -> Vec<f64> {
    let row = kept(s).into_iter().find(|m| m["name"] == name).unwrap_or_else(|| panic!("no {name}"));
    assert_eq!((&row["state"], &row["exact"]), (&json!("ok"), &json!(true)), "{row}");
    if let Some(parts) = row["parts"].as_array() {
        return parts.iter().map(|p| p["value"].as_f64().unwrap()).collect();
    }
    vec![["g", "mm3", "mm2", "g_mm2"].iter().find_map(|k| row[*k].as_f64()).unwrap()]
}

#[track_caller]
fn assert_close(got: &[f64], want: &[f64]) {
    let near = |a: &f64, b: &f64| (a - b).abs() <= 1e-9 * b.abs().max(1.0);
    assert!(got.len() == want.len() && got.iter().zip(want).all(|(a, b)| near(a, b)), "{got:?}, not {want:?}");
}

/// The inertia of a 40 × 20 × `h` block of `m` grams about a centre `up` mm above or below its own.
fn block_ixx(m: f64, h: f64, up: f64) -> f64 {
    m * (20.0 * 20.0 + h * h) / 12.0 + m * up * up
}

/// The table of #44982, kept: 84.4 g, the centre of volume at Z 10, the centre of mass at Z 7.559
/// and Ixx 5123.87 g·mm², all of them what `component.properties` says; and the same after saving
/// and opening. No number is in the file.
#[test]
fn a_kept_mass_centre_and_inertia_are_those_of_properties_and_are_saved_without_their_numbers() {
    let mut s = two_blocks();
    keep_properties(&mut s);
    let bytes = solidcraft_io::write_design_container(&s.doc).unwrap();
    let doc = solidcraft_io::read_design(&bytes).unwrap();
    let saved = serde_json::to_string(&doc.measurements).unwrap();
    assert!(!saved.contains("84.4") && !saved.contains("7.559") && !saved.contains("5123"), "{saved}");
    for s in [&mut s, &mut Session::new(doc)] {
        let z = (62.8 * 5.0 + 21.6 * 15.0) / 84.4;
        assert_close(&figures(s, "Weight"), &[84.4]);
        assert_close(&figures(s, "Room"), &[16000.0]);
        assert_close(&figures(s, "Skin"), &[2.0 * 2800.0]);
        assert_close(&figures(s, "Balance"), &[20.0, 10.0, z]);
        assert!((z - 7.559).abs() < 5e-4);
        assert_close(&figures(s, "Middle"), &[20.0, 10.0, 10.0]);
        let ixx = block_ixx(62.8, 10.0, z - 5.0) + block_ixx(21.6, 10.0, 15.0 - z);
        assert!((ixx - 5123.87).abs() < 5e-3, "{ixx}");
        let j = figures(s, "J");
        assert_close(&j[..1], &[ixx]);
        // One calculation: every number is the one Properties shows.
        let total = run(s, "component.properties", json!({}))["total"].clone();
        let list = |v: &Value| -> Vec<f64> { v.as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect() };
        let t: Vec<Vec<f64>> = total["inertia_g_mm2"].as_array().unwrap().iter().map(list).collect();
        assert_eq!(j, [t[0][0], t[1][1], t[2][2], t[0][1], t[1][2], t[0][2]]);
        assert_eq!(figures(s, "Main"), list(&total["principal_moments_g_mm2"]));
        assert_eq!(figures(s, "Gyration"), list(&total["radii_of_gyration_mm"]));
        assert_eq!(figures(s, "Middle"), list(&total["center_of_volume"]));
        let about = kept(s).into_iter().find(|m| m["name"] == "J").unwrap()["about"].clone();
        assert_eq!(about, json!({"type": "center_of_mass"}));
    }
}

/// Another material moves the centre of mass and not the centre of volume, and a higher block
/// moves every value, with nothing picked again.
#[test]
fn kept_properties_follow_materials_and_sizes() {
    let mut s = two_blocks();
    keep_properties(&mut s);
    // A feature that reads the centre, so that the parameter follows too.
    run(
        &mut s,
        "solid.box",
        json!({"length": 5, "width": 5, "height": "Balance.z", "corner": [100, 0, 0], "operation": "new_body", "body_name": "Gauge", "name": "Gauge"}),
    );
    run(&mut s, "body.mass", json!({"bodies": ["Gauge"], "include": false}));
    let high = |s: &mut Session| {
        let r = run(s, "inspect.measure", json!({"body": "Gauge"}));
        r["bodies"][0]["volume_mm3"].as_f64().unwrap() / 25.0
    };
    assert_close(&[high(&mut s)], &[(62.8 * 5.0 + 21.6 * 15.0) / 84.4]);
    let gauge = s.doc.features.last().unwrap().id;

    run(&mut s, "material.assign", json!({"bodies": ["Upper"], "material": "Heavy"}));
    assert_close(&[high(&mut s)], &[10.0]);
    run(&mut s, "timeline.suppress", json!({"features": [gauge], "suppressed": true}));
    assert_close(&figures(&mut s, "Balance"), &[20.0, 10.0, 10.0]);
    assert_close(&figures(&mut s, "Middle"), &[20.0, 10.0, 10.0]);
    run(&mut s, "timeline.suppress", json!({"features": [gauge], "suppressed": false}));

    run(&mut s, "material.assign", json!({"bodies": ["Upper"], "material": "Light"}));
    run(&mut s, "timeline.edit", json!({"feature": "Upper block", "set": {"height": "20"}}));
    let z = (62.8 * 5.0 + 43.2 * 20.0) / 106.0;
    assert_close(&[high(&mut s)], &[z]);
    run(&mut s, "timeline.suppress", json!({"features": [gauge], "suppressed": true}));
    assert_close(&figures(&mut s, "Weight"), &[106.0]);
    assert_close(&figures(&mut s, "Room"), &[24000.0]);
    assert_close(&figures(&mut s, "Balance"), &[20.0, 10.0, z]);
    assert_close(&figures(&mut s, "Middle"), &[20.0, 10.0, 15.0]);
    let ixx = block_ixx(62.8, 10.0, z - 5.0) + block_ixx(43.2, 20.0, 20.0 - z);
    assert_close(&figures(&mut s, "J")[..1], &[ixx]);
    // A density changed in the material itself counts too.
    run(&mut s, "material.edit", json!({"material": "Light", "density_g_cm3": 7.85}));
    assert_close(&figures(&mut s, "Balance"), &[20.0, 10.0, 15.0]);
}

/// A hole at the kept centre of mass follows it when the blocks get longer, and the value it reads
/// is that of the step before it: the hole doesn't move its own place.
#[test]
fn a_hole_at_a_kept_centre_of_mass_follows_it_and_does_not_change_it() {
    let mut s = two_blocks();
    keep_properties(&mut s);
    run(
        &mut s,
        "solid.box",
        json!({"length": 10, "width": 20, "height": 10, "corner": [0, 0, 20], "operation": "join", "targets": ["Upper"], "name": "Boss"}),
    );
    let row = run(&mut s, "measurement.add", json!({"name": "Now", "value": "center_of_mass", "items": [{"type": "component"}]}));
    assert_eq!(row["parameter"]["after"], "Boss", "{row}");
    run(&mut s, "solid.hole", json!({"position": ["Now.x", "Now.y", 20], "diameter": 6, "depth": 5, "name": "Hole"}));
    assert_eq!(errors(&s), Vec::<String>::new());
    let centre = |long: f64| {
        let blocks = long * 20.0 * 10.0 * (7.85 + 2.7) / 1000.0;
        let boss = 10.0 * 20.0 * 10.0 * 2.7 / 1000.0;
        (blocks * long / 2.0 + boss * 5.0) / (blocks + boss)
    };
    let hole = |s: &mut Session| holes_at(s, "Upper", 3.0);
    let value = |s: &mut Session| {
        let row = kept(s).into_iter().find(|m| m["name"] == "Now").unwrap();
        ["parameter", "row"].map(|of| {
            let numbers = if of == "row" { &row["parts"] } else { &row["parameter"]["values"] };
            [0, 2].map(|n| numbers[n]["value"].as_f64().unwrap())
        })
    };
    assert_near(&hole(&mut s), &[centre(40.0)]);
    // The hole takes 0.38 g off the top, at the centre's own X: the row is of the design as it is now,
    // so its centre is lower, and the parameter is what it was before the hole.
    let [[x, before], [_, now]] = value(&mut s);
    assert_close(&[x], &[centre(40.0)]);
    assert!(before - now > 0.01, "{before} before the hole, {now} with it");
    run(&mut s, "parameters.change", json!({"name": "long", "expression": "60 mm"}));
    assert_eq!(errors(&s), Vec::<String>::new());
    assert_near(&hole(&mut s), &[centre(60.0)]);
    assert_close(&value(&mut s)[0][..1], &[centre(60.0)]);

    // The step a value is measured after can't read it, and is named.
    let e = refusal(&mut s, "timeline.edit", json!({"feature": "Boss", "set": {"length": "Now.x"}}));
    assert!(e.contains("circular") && e.contains("`Now.x` is measured after `Boss`"), "{e}");
    let e = refusal(&mut s, "parameters.change", json!({"name": "long", "expression": "2 * Now.x"}));
    assert!(e.contains("circular") && e.contains("block`"), "{e}");
}

/// A sketch point placed at a kept centre follows it, beside one placed by another point's
/// coordinate: `Balance.x` is the centre's, `p1.x` the point's.
#[test]
fn a_sketch_point_at_a_kept_centre_follows_it() {
    let mut s = two_blocks();
    keep_properties(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let place = |s: &mut Session, at: Value| run(s, "sketch.point", json!({"point": at}))["point"].as_str().unwrap().to_owned();
    let centre = place(&mut s, json!(["Balance.x", "Balance.y"]));
    let beside = place(&mut s, json!([format!("{centre}.x + 5"), "Balance.y"]));
    run(&mut s, "sketch.finish", json!({}));
    let at = |s: &Session, id: &str| {
        let state = s.model.state();
        let point = state.sketches[0].sketch.points.iter().find(|p| p.id == id).unwrap();
        [point.pos.x, point.pos.y]
    };
    assert_near(&[at(&s, &centre), at(&s, &beside)].concat(), &[20.0, 10.0, 25.0, 10.0]);
    run(&mut s, "parameters.change", json!({"name": "long", "expression": "60 mm"}));
    assert_eq!(errors(&s), Vec::<String>::new());
    assert_near(&[at(&s, &centre), at(&s, &beside)].concat(), &[30.0, 10.0, 35.0, 10.0]);
}

/// With the upper block suppressed the component weighs less, and the value of that body says why
/// it has none, as what reads it does.
#[test]
fn a_kept_mass_of_a_suppressed_body_has_none_and_says_why() {
    let mut s = two_blocks();
    keep_properties(&mut s);
    run(&mut s, "measurement.add", json!({"name": "Mass 1", "value": "mass", "items": [{"type": "body", "body": "Upper"}]}));
    run(
        &mut s,
        "solid.box",
        json!({"length": "Mass_1 / 2 / (1 g) * 1 mm", "width": 5, "height": 5, "corner": [100, 0, 0], "operation": "new_body", "body_name": "Rod", "name": "Rod"}),
    );
    let r = run(&mut s, "inspect.measure", json!({"body": "Rod"}));
    assert_close(&[r["bodies"][0]["volume_mm3"].as_f64().unwrap()], &[10.8 * 25.0]);
    run(&mut s, "timeline.suppress", json!({"features": ["Upper block"], "suppressed": true}));
    let e = errors(&s).join("\n");
    assert!(e.starts_with("Rod: ") && e.contains("`Mass_1` has no value") && e.contains("`Upper block`, which is suppressed"), "{e}");
    let row = kept(&mut s).into_iter().find(|m| m["name"] == "Mass 1").unwrap();
    assert_eq!((&row["state"], row.get("g")), (&json!("not_now"), None), "{row}");
    assert!(row["why"].as_str().unwrap().contains("`Upper block`, which is suppressed"), "{row}");
    assert_close(&figures(&mut s, "Weight"), &[62.8]);
    assert_close(&figures(&mut s, "Balance"), &[20.0, 10.0, 5.0]);
}

/// Renaming a kept centre renames each of its numbers in every expression, from the list of the
/// parameters too; a name that is no number of it is refused with what to use.
#[test]
fn a_renamed_centre_takes_the_expressions_of_its_numbers_along() {
    let mut s = two_blocks();
    keep_properties(&mut s);
    run(&mut s, "parameters.change", json!({"name": "reach", "expression": "Balance.x + 2 * Balance.y"}));
    // A text reads its numbers too.
    run(&mut s, "parameters.add", json!({"name": "label", "expression": "'at ' + number(Balance.x, 1)", "unit": "text"}));
    run(&mut s, "solid.hole", json!({"position": ["Balance.x", "Balance.y", 20], "diameter": 6, "depth": 5, "name": "Hole"}));
    let expression = |s: &Session| s.doc.params.iter().find(|p| p.name == "reach").unwrap().expr.clone();
    let id = kept(&mut s).into_iter().find(|m| m["name"] == "Balance").unwrap()["id"].clone();
    run(&mut s, "measurement.edit", json!({"measurement": id, "name": "Centre of all"}));
    assert_eq!(expression(&s), "Centre_of_all.x + 2 * Centre_of_all.y");
    assert_eq!(errors(&s), Vec::<String>::new());
    assert_near(&holes_at(&mut s, "Upper", 3.0), &[20.0]);
    run(&mut s, "parameters.rename", json!({"name": "Centre_of_all.x", "new_name": "Pivot.x"}));
    assert_eq!(expression(&s), "Pivot.x + 2 * Pivot.y");
    let label = |s: &Session| s.doc.text_params.iter().find(|p| p.name == "label").map(|p| (p.built, p.text.clone()));
    assert_eq!(label(&s), Some((true, "'at ' + number(Pivot.x, 1)".into())));
    let list = run(&mut s, "parameters.list", json!({"filter": "label"}));
    assert!(list.to_string().contains("at 20.0"), "{list}");
    assert_eq!(errors(&s), Vec::<String>::new());

    let e = refusal(&mut s, "parameters.change", json!({"name": "reach", "expression": "2 * Pivot"}));
    assert!(e.contains("`Pivot.x`"), "{e}");
    let e = refusal(&mut s, "measurement.delete", json!({"measurement": id}));
    assert!(e.contains("`Pivot.x` is used by"), "{e}");
}

/// In an inch design a kept mass is the same mass, and a centre is shown in inches and used as the
/// length it is.
#[test]
fn a_kept_mass_is_the_same_in_an_inch_design() {
    let mut s = two_blocks();
    keep_properties(&mut s);
    run(&mut s, "document.units", json!({"units": "in"}));
    assert_close(&figures(&mut s, "Weight"), &[84.4]);
    let list = run(&mut s, "parameters.list", json!({"filter": "measured"}));
    let row = |name: &str| list["parameters"].as_array().unwrap().iter().find(|r| r["name"] == name).unwrap().clone();
    assert_close(&[row("Weight")["value"].as_f64().unwrap()], &[84.4]);
    assert_eq!(row("Balance.x")["unit"], "in");
    assert_close(&[row("Balance.x")["display_value"].as_f64().unwrap()], &[20.0 / 25.4]);
    run(&mut s, "solid.hole", json!({"position": ["Balance.x", "Balance.y", "20 mm"], "diameter": "6 mm", "depth": "5 mm", "name": "Hole"}));
    assert_near(&holes_at(&mut s, "Upper", 3.0), &[20.0]);
}

/// An inertia about the origin, a point, an axis and a straight edge: the row names what it is
/// about, and the edge takes the axis along. A corner has no lasting name.
#[test]
fn a_kept_inertia_names_what_it_is_about() {
    let mut s = two_blocks();
    let mut add = |name: &str, about: Value| {
        run(&mut s, "measurement.add", json!({"name": name, "value": "inertia", "items": [{"type": "component"}], "about": about}))
    };
    let own = add("Own", Value::Null);
    let origin = add("Origin", json!([0, 0, 0]));
    let x = add("Axis", json!({"axis": "X"}));
    let edge = add("Edge", json!({"axis": {"edge": [40, 10, 0], "body": "Lower"}}));
    let part = |row: &Value, n: usize| row["parts"][n]["value"].as_f64().unwrap();
    let z = 638.0 / 84.4;
    assert_close(&[part(&origin, 0)], &[part(&own, 0) + 84.4 * (10.0 * 10.0 + z * z)]);
    assert_close(&[x["g_mm2"].as_f64().unwrap()], &[part(&origin, 0)]);
    assert_eq!(origin["about"], json!({"type": "point", "at": [0.0, 0.0, 0.0]}));
    assert_eq!((&x["about"]["type"], &x["about"]["along"]), (&json!("axis"), &json!([1.0, 0.0, 0.0])));
    assert_eq!((&edge["about"]["type"], &edge["about"]["name"], &edge["about"]["item"]), (&json!("item"), &json!("Lower"), &json!("edge")));
    assert_eq!(edge["about"]["at"][0].as_f64(), Some(40.0), "{edge}");
    // The edge runs along Y at X 40, Z 0.
    assert_close(&[edge["g_mm2"].as_f64().unwrap()], &[part(&own, 1) + 84.4 * (20.0 * 20.0 + z * z)]);
    assert_eq!(own["parameter"]["values"][0]["name"], "Own.xx");
    assert_eq!(edge["parameter"]["name"], "Edge");

    run(&mut s, "parameters.change", json!({"name": "long", "expression": "60 mm"}));
    let row = kept(&mut s).into_iter().find(|m| m["name"] == "Edge").unwrap();
    assert_eq!(row["about"]["at"][0].as_f64(), Some(60.0), "the edge moved, and the axis with it: {row}");

    let corner = json!({"value": "inertia", "items": [{"type": "component"}], "about": {"point": {"vertex": [0, 0, 0]}}});
    assert!(refusal(&mut s, "measurement.add", corner).contains("no lasting name"));
    let mass = json!({"value": "mass", "items": [{"type": "component"}], "about": [0, 0, 0]});
    assert!(refusal(&mut s, "measurement.add", mass).contains("only `inertia`"));
}

/// The second moments of area of a flat face, 20 × 10 mm: b·h³/12 about the axis along its width,
/// or along a picked edge.
#[test]
fn a_flat_faces_second_moments_of_area_are_kept() {
    let mut s = two_blocks();
    let face = json!({"type": "face", "body": "Lower", "at": [40, 10, 5]});
    let row = run(&mut s, "measurement.add", json!({"name": "Section", "value": "second_moments_of_area", "items": [face]}));
    let (along, across) = (20.0 * 1000.0 / 12.0, 10.0 * 8000.0 / 12.0);
    assert_close(&figures(&mut s, "Section"), &[along, across, 0.0]);
    assert_eq!((&row["parts"][0]["part"], &row["parts"][0]["unit"]), (&json!("xx"), &json!("mm⁴")), "{row}");
    let edge = json!({"type": "edge", "body": "Lower", "at": [40, 0, 5]});
    run(&mut s, "measurement.add", json!({"name": "Turned", "value": "second_moments_of_area", "items": [face, edge]}));
    assert_close(&figures(&mut s, "Turned"), &[across, along, 0.0]);
    run(&mut s, "parameters.change", json!({"name": "stiff", "expression": "Section.xx / (1 mm^4)"}));
    run(&mut s, "timeline.edit", json!({"feature": "Lower block", "set": {"height": "20"}}));
    assert_close(&figures(&mut s, "Section"), &[20.0 * 8000.0 / 12.0, 20.0 * 8000.0 / 12.0, 0.0]);
    let round = json!({"value": "second_moments_of_area", "items": [{"type": "body", "body": "Lower"}]});
    assert!(refusal(&mut s, "measurement.add", round).contains("one flat face"));
}

/// An open surface has an area and no mass: refused with the reason, and no number.
#[test]
fn a_body_without_a_closed_volume_keeps_no_mass() {
    let mut s = two_blocks();
    run(&mut s, "surface.offset", json!({"faces": [[20, 10, 20]], "distance": 5, "body_name": "Sheet"}));
    let sheet = json!([{"type": "body", "body": "Sheet"}]);
    for value in ["mass", "center_of_mass", "center_of_volume", "inertia"] {
        let e = refusal(&mut s, "measurement.add", json!({"value": value, "items": sheet}));
        assert!(e.contains("`Sheet` has no closed volume"), "{value}: {e}");
    }
    run(&mut s, "measurement.add", json!({"name": "Paint", "value": "surface_area", "items": sheet}));
    assert_close(&figures(&mut s, "Paint"), &[800.0]);
    let both = json!([{"type": "body", "body": "Lower"}, {"type": "body", "body": "Upper"}]);
    run(&mut s, "measurement.add", json!({"name": "Both", "value": "mass", "items": both}));
    assert_close(&figures(&mut s, "Both"), &[84.4]);
}

/// A placed component's values are those of the placement in the list, and of the component's own
/// coordinates in expressions, where its features are. One with components in it has a mass as a
/// parameter and no centre: components are placed after every step.
#[test]
fn a_kept_centre_of_a_placed_component_is_in_its_own_coordinates_in_expressions() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "body_name": "Slab", "name": "Slab"}));
    let part = part["component"].clone();
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [100, 0, 0]}));
    run(&mut s, "component.capture_position", json!({}));
    let item = json!([{"type": "component", "component": part}]);
    let row = run(&mut s, "measurement.add", json!({"name": "Mid", "value": "center_of_mass", "items": item}));
    assert_eq!(row["parts"][0]["value"].as_f64().map(|v| v.round()), Some(120.0), "{row}");
    assert_eq!(row["parameter"]["values"][0]["value"].as_f64().map(|v| v.round()), Some(20.0), "{row}");

    let whole = json!([{"type": "component"}]);
    let row = run(&mut s, "measurement.add", json!({"name": "All", "value": "mass", "items": whole}));
    assert_eq!(row["parameter"]["name"], "All", "{row}");
    let row = run(&mut s, "measurement.add", json!({"name": "Where", "value": "center_of_mass", "items": whole}));
    assert!(row["parameter"]["why"].as_str().is_some_and(|w| w.contains("placed after every step")), "{row}");
    assert_eq!(row["parts"][0]["value"].as_f64().map(|v| v.round()), Some(120.0), "{row}");
}

/// Fifty kept values of the same bodies cost an edit nothing while nothing uses them, one
/// calculation when some are used, and one to list them all.
#[test]
fn fifty_kept_properties_cost_an_edit_nothing_and_are_worked_out_together() {
    use solidcraft_doc::measured_at::take_times_measured as measured;
    let mut s = two_blocks();
    for n in 0..50 {
        let value = ["mass", "center_of_mass", "center_of_volume", "inertia", "principal_moments"][n % 5];
        run(&mut s, "measurement.add", json!({"name": format!("K{n}"), "value": value, "items": [{"type": "component"}]}));
    }
    measured();
    run(&mut s, "parameters.change", json!({"name": "long", "expression": "50 mm"}));
    assert_eq!(measured(), 0, "nothing uses them");
    assert_eq!(kept(&mut s).len(), 50);
    // With and without the inertia, in the design as it is now and as the parameters read it.
    let listed = measured();
    assert!(listed <= 4, "{listed}");
    run(&mut s, "solid.hole", json!({"position": ["K1.x", "K1.y", 20], "diameter": 6, "depth": 5, "name": "Hole"}));
    measured();
    run(&mut s, "parameters.change", json!({"name": "long", "expression": "60 mm"}));
    assert_eq!(measured(), 1, "the one in use");
    assert_near(&holes_at(&mut s, "Upper", 3.0), &[30.0]);
}

/// The numbers of the parameter of the kept measurement `name`, or why it has none.
fn read_as_parameter(s: &mut Session, name: &str) -> std::result::Result<Vec<f64>, String> {
    let row = kept(s).into_iter().find(|m| m["name"] == name).unwrap_or_else(|| panic!("no {name}"));
    let parameter = &row["parameter"];
    match parameter["values"].as_array() {
        Some(values) if !values.is_empty() => values.iter().map(|v| v["value"].as_f64().ok_or_else(|| parameter["why"].to_string())).collect(),
        _ => parameter["value"].as_f64().map(|v| vec![v]).ok_or_else(|| parameter["why"].to_string()),
    }
}

/// [`two_blocks`] and a component `Part` a quarter turn about Z and 100 mm along X away.
fn two_blocks_beside_a_part() -> (Session, Value, Value) {
    let mut s = two_blocks();
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let turn = json!({"occurrence": part["occurrence"], "translate": [100, 0, 0], "axis": [0, 0, 1], "angle": "90 deg", "capture": true});
    run(&mut s, "occurrence.move", turn);
    (s, part["component"].clone(), part["occurrence"].clone())
}

/// The point and the axis an inertia of a body is about stay beside the body when it goes into a
/// component that stands and is turned elsewhere: the block of 62.8 g has m (20² + 10²) / 3 about
/// the edge at its corner, before and after, in the list and as a parameter.
#[test]
fn a_kept_inertia_about_a_fixed_axis_stays_when_its_body_changes_component() {
    let line = 62.8 * (20.0 * 20.0 + 10.0 * 10.0) / 3.0;
    #[track_caller]
    fn check(s: &mut Session, line: f64, when: &str) {
        for name in ["Edge", "Corner"] {
            assert!((figures(s, name)[0] - line).abs() < 1e-6 * line, "{when}, {name}: {:?} is not {line}", figures(s, name));
            let about = kept(s).into_iter().find(|m| m["name"] == name).unwrap()["about"].clone();
            assert!(close(&about["at"], [0.0; 3]) && (name == "Corner" || close(&about["along"], [1.0, 0.0, 0.0])), "{when}: {about}");
        }
        let edge = read_as_parameter(s, "Edge");
        assert!(edge.as_ref().is_ok_and(|v| (v[0] - line).abs() < 1e-6 * line), "{when}, as a parameter: {edge:?}");
    }
    for (command, what) in
        [("component.move_features", json!({"features": ["Lower block"]})), ("component.move_bodies", json!({"bodies": ["Lower"]}))]
    {
        let (mut s, part, occurrence) = two_blocks_beside_a_part();
        for (name, about) in [("Edge", json!({"axis": "X"})), ("Corner", json!([0, 0, 0]))] {
            let given = json!({"name": name, "value": "inertia", "items": [{"type": "body", "body": "Lower"}], "about": about});
            run(&mut s, "measurement.add", given);
        }
        check(&mut s, line, "before");
        let mut p = what.clone();
        p["component"] = part;
        run(&mut s, command, p);
        check(&mut s, line, command);
        // It is the body's own from then on: it goes with the component.
        run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "translate": [0, 0, 7], "capture": true}));
        assert!((figures(&mut s, "Edge")[0] - line).abs() < 1e-6 * line, "{command}: {:?}", figures(&mut s, "Edge"));
        run(&mut s, "edit.undo", json!({}));
        if command == "component.move_bodies" {
            let step = s.doc.features.last().unwrap().id;
            run(&mut s, "timeline.suppress", json!({"features": [step], "suppressed": true}));
            check(&mut s, line, "the move suppressed");
            run(&mut s, "timeline.suppress", json!({"features": [step], "suppressed": false}));
        }
        run(&mut s, "edit.undo", json!({}));
        check(&mut s, line, "undone");
    }
}

/// A construction axis and an edge of another body can be left behind: the list still measures about
/// them, where they are. A parameter is worked out before components are placed, so it says why it
/// has no number instead of taking the axis for one of the other component.
#[test]
fn a_kept_inertia_about_an_axis_left_in_another_component_is_no_parameter() {
    let (mut s, part, _) = two_blocks_beside_a_part();
    run(&mut s, "construct.axis.two_points", json!({"a": {"point": [0, 0, 0]}, "b": {"point": [5, 0, 0]}, "name": "Spin"}));
    for (name, about) in [("Spin", json!({"axis": "Spin"})), ("Rim", json!({"axis": {"edge": [20, 0, 20], "body": "Upper"}}))] {
        let given = json!({"name": format!("About {name}"), "value": "inertia", "items": [{"type": "body", "body": "Lower"}], "about": about});
        run(&mut s, "measurement.add", given);
    }
    // About the upper edge at Y 0, Z 20 it is m (20² + 10²) / 12 and m (10² + 15²) for the way to it.
    let want = [62.8 * 500.0 / 3.0, 62.8 * (500.0 / 12.0 + 325.0)];
    let check = |s: &mut Session, when: &str| {
        for (name, want) in ["About Spin", "About Rim"].iter().zip(want) {
            assert!((figures(s, name)[0] - want).abs() < 1e-6 * want, "{when}, {name}: {:?} is not {want}", figures(s, name));
        }
    };
    check(&mut s, "before");
    run(&mut s, "component.move_features", json!({"component": part, "features": ["Lower block"]}));
    check(&mut s, "the block moved");
    for name in ["About Spin", "About Rim"] {
        let why = read_as_parameter(&mut s, name).unwrap_err();
        assert!(why.contains("another component"), "{name}: {why}");
    }
    run(&mut s, "component.move_features", json!({"component": part, "features": ["Spin", "Upper block"]}));
    check(&mut s, "all moved");
    for (name, want) in ["About Spin", "About Rim"].iter().zip(want) {
        let got = read_as_parameter(&mut s, name).unwrap();
        assert!((got[0] - want).abs() < 1e-6 * want, "{name}: {got:?}");
    }
}

/// A configuration that leaves a placement out changes a mass that is in use, although it changes no
/// placement and no body: 62.8 g for each slab.
#[test]
fn a_kept_mass_in_use_follows_the_placements_a_configuration_leaves_out() {
    let mut s = Session::default();
    run(&mut s, "material.create", json!({"name": "Heavy", "density_g_cm3": 7.85}));
    let part = run(&mut s, "component.create", json!({"name": "Part"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "body_name": "Slab", "name": "Slab"}));
    run(&mut s, "material.assign", json!({"bodies": ["Slab"], "material": "Heavy"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let second = run(&mut s, "occurrence.copy", json!({"component": part["component"], "translate": [0, 50, 0]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "measurement.add", json!({"name": "Total", "value": "mass", "items": [{"type": "component"}]}));
    let gauge = json!({"length": "Total / (1 g) * 1 mm", "width": 5, "height": 5, "corner": [0, -20, 0], "operation": "new_body", "body_name": "Gauge", "name": "Gauge"});
    run(&mut s, "solid.box", gauge);
    run(&mut s, "body.mass", json!({"bodies": ["Gauge"], "include": false}));
    let assert_total = |s: &mut Session, want: f64| {
        let long = s.model.state().body("Gauge").unwrap().body.exact_bounds().unwrap().size().x;
        assert!((figures(s, "Total")[0] - want).abs() < 1e-9 * want, "listed: {:?}", figures(s, "Total"));
        assert!((long - want).abs() < 1e-6, "in use it is {long} g, not {want} g");
    };
    assert_total(&mut s, 125.6);
    run(&mut s, "config.configure", json!({"occurrences": [second]}));
    let all = s.doc.configs.rows[0].name.clone();
    run(&mut s, "config.row", json!({"name": "One", "values": {format!("suppress_occurrence:{second}"): true}}));
    run(&mut s, "config.activate", json!({"row": "One"}));
    assert_total(&mut s, 62.8);
    run(&mut s, "config.activate", json!({"row": all}));
    assert_total(&mut s, 125.6);
}

/// What uses a kept surface area, volume or centre of bodies says so once one of them is left out of
/// the mass, instead of keeping the number it had.
#[test]
fn a_kept_value_in_use_has_no_number_once_its_body_is_left_out() {
    for (value, one) in [("surface_area", "1 mm"), ("volume", "1 mm^2"), ("center_of_volume", "1")] {
        let mut s = two_blocks();
        let both = json!([{"type": "body", "body": "Lower"}, {"type": "body", "body": "Upper"}]);
        run(&mut s, "measurement.add", json!({"name": "Both", "value": value, "items": both}));
        let name = if value == "center_of_volume" { "Both.z" } else { "Both" };
        let gauge = json!({"length": format!("{name} / ({one})"), "width": 5, "height": 5, "corner": [0, -20, 0], "operation": "new_body", "body_name": "Gauge", "name": "Gauge"});
        run(&mut s, "solid.box", gauge);
        assert_eq!(errors(&s), Vec::<String>::new(), "{value}");
        run(&mut s, "body.mass", json!({"bodies": ["Upper"], "include": false}));
        let e = errors(&s).join("\n");
        assert!(e.starts_with("Gauge: ") && e.contains("left out of the mass"), "{value}: {e:?}, {:?}", kept(&mut s)[0]);
        run(&mut s, "body.mass", json!({"bodies": ["Upper"], "include": true}));
        assert_eq!(errors(&s), Vec::<String>::new(), "{value}");
    }
}

/// Two blocks of one component, one of them moved and turned in it, as an import or an older design
/// has them: 10 mm apart where the design shows them, and so they are for a parameter. As they were
/// made the two faces meet.
#[test]
fn a_parameter_measures_bodies_where_their_component_has_them() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    let block = |name: &str| json!({"length": 10, "width": 10, "height": 10, "operation": "new_body", "body_name": name, "name": name});
    run(&mut s, "solid.box", block("Left"));
    run(&mut s, "solid.box", block("Right"));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": part["occurrence"], "translate": [100, 0, 0], "capture": true}));
    let put = |s: &mut Session, x: f64| {
        let offset =
            solidcraft_doc::rigid(cad_values::Vec3::new(x, 0.0, 0.0), cad_values::Vec3::ZERO, cad_values::Vec3::Z, std::f64::consts::FRAC_PI_2);
        s.doc_mut().body_offsets.insert("Right".into(), offset);
        s.refresh();
    };
    // Turned, it lies from -10 to 0 along X, and 30 further on from 20 to 30.
    put(&mut s, 30.0);
    let face = |body: &str, x: f64| json!({"type": "face", "body": body, "at": [x, 5, 5]});
    let gap = json!({"name": "Gap", "value": "distance", "items": [face("Left", 110.0), face("Right", 120.0)]});
    run(&mut s, "measurement.add", gap);
    run(&mut s, "measurement.add", json!({"name": "Turn", "value": "angle", "items": [face("Left", 110.0), face("Right", 120.0)]}));
    let gauge =
        json!({"length": "Gap", "width": 5, "height": 5, "corner": [0, -20, 0], "operation": "new_body", "body_name": "Gauge", "name": "Gauge"});
    run(&mut s, "solid.box", gauge);
    let check = |s: &mut Session, want: f64| {
        let row = kept(s)[0].clone();
        assert!((row["mm"].as_f64().unwrap() - want).abs() < 1e-9, "{row}");
        let read = read_as_parameter(s, "Gap");
        assert!(read.as_ref().is_ok_and(|v| (v[0] - want).abs() < 1e-9), "the parameter is {read:?}, not {want}");
        let long = s.model.state().body("Gauge").unwrap().body.exact_bounds().unwrap().size().x;
        assert!((long - want).abs() < 1e-9, "{long} is in use, not {want}");
        let shown = kept(s)[1]["deg"].as_f64().unwrap();
        assert!((read_as_parameter(s, "Turn").unwrap()[0] - shown).abs() < 1e-9, "{:?}, not {shown}", read_as_parameter(s, "Turn"));
    };
    check(&mut s, 10.0);
    // Moved on, with every body as it was: the number in use follows.
    put(&mut s, 45.0);
    check(&mut s, 25.0);
}

/// So does the axis beside a body that was moved in its component, when a step takes the body to
/// another component: before that step it is as the first component has it, after it as the other.
#[test]
fn a_kept_inertia_goes_with_a_body_that_was_moved_in_its_component() {
    let mut s = Session::default();
    run(&mut s, "material.create", json!({"name": "Heavy", "density_g_cm3": 7.85}));
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "body_name": "Slab", "name": "Slab"}));
    run(&mut s, "material.assign", json!({"bodies": ["Slab"], "material": "Heavy"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": part["occurrence"], "translate": [100, 0, 0], "capture": true}));
    let offset =
        solidcraft_doc::rigid(cad_values::Vec3::new(0.0, 30.0, 0.0), cad_values::Vec3::ZERO, cad_values::Vec3::Z, std::f64::consts::FRAC_PI_2);
    s.doc_mut().body_offsets.insert("Slab".into(), offset);
    s.refresh();
    // Turned, its 40 mm go along Y from (100, 30, 0).
    let about = json!({"axis": {"origin": [100, 30, 0], "dir": [0, 1, 0]}});
    run(&mut s, "measurement.add", json!({"name": "Edge", "value": "inertia", "items": [{"type": "body", "body": "Slab"}], "about": about}));
    let want = 62.8 * (20.0 * 20.0 + 10.0 * 10.0) / 3.0;
    let check = |s: &mut Session, when: &str| {
        for got in [figures(s, "Edge"), read_as_parameter(s, "Edge").unwrap()] {
            assert!((got[0] - want).abs() < 1e-6 * want, "{when}: {got:?} is not {want}");
        }
    };
    check(&mut s, "in the part");
    run(&mut s, "component.move_bodies", json!({"component": 0, "bodies": ["Slab"]}));
    check(&mut s, "moved out of it");
    let step = s.doc.features.last().unwrap().id;
    run(&mut s, "timeline.suppress", json!({"features": [step], "suppressed": true}));
    check(&mut s, "that step suppressed");
}

/// A construction point is no axis, and an axis or a plane no point: each has another inertia.
#[test]
fn an_inertia_is_kept_about_construction_geometry_of_the_kind_asked_for() {
    let mut s = two_blocks();
    run(&mut s, "construct.axis.two_points", json!({"a": {"point": [0, 0, 0]}, "b": {"point": [5, 0, 0]}, "name": "Spin"}));
    let point = run(&mut s, "construct.point.vertex", json!({"point": {"point": [1, 2, 3]}, "name": "Pivot"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": "5 mm", "name": "Level"}));
    let add = |about: Value| json!({"value": "inertia", "items": [{"type": "component"}], "about": about});
    for (about, what) in [
        (json!({"point": "Spin"}), "`Spin` is no construction point"),
        (json!({"point": {"construct_point": "Level"}}), "`Level` is no construction point"),
        (json!({"axis": "Pivot"}), "`Pivot` is no construction axis"),
        (json!({"axis": "Level"}), "`Level` is no construction axis"),
    ] {
        let e = refusal(&mut s, "measurement.add", add(about.clone()));
        assert!(e.contains(what), "{about}: {e}");
    }
    assert!(s.doc.measurements.is_empty(), "{point}");
    assert_eq!(run(&mut s, "measurement.add", add(json!({"point": "Pivot"})))["parts"].as_array().unwrap().len(), 6);
    assert!(run(&mut s, "measurement.add", add(json!({"axis": "Spin"})))["g_mm2"].is_number());
}

/// The step a value is measured after is the earliest one, however many later steps change the body
/// and leave the value alone: seventy holes between the ends of the bar.
#[test]
fn a_value_is_measured_after_its_earliest_step_past_many_holes() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 300, "width": 20, "height": 10, "body_name": "Bar", "name": "Bar"}));
    for n in 0..70 {
        let x = 4 + 4 * n;
        run(
            &mut s,
            "solid.cylinder",
            json!({"diameter": 2, "height": 10, "base": [x, 10, 0], "operation": "cut", "targets": ["Bar"], "name": format!("Hole {n}")}),
        );
    }
    let end = |x: f64| json!({"type": "face", "body": "Bar", "at": [x, 10, 5]});
    let row = run(&mut s, "measurement.add", json!({"name": "Long", "value": "distance", "items": [end(0.0), end(300.0)]}));
    assert_eq!((&row["mm"], &row["parameter"]["after"]), (&json!(300.0), &json!("Bar")), "{row}");
    run(&mut s, "timeline.edit", json!({"feature": "Hole 0", "set": {"radius": "Long / 300"}}));
    assert_eq!(errors(&s), Vec::<String>::new());
}

/// An inertia about a construction axis is there from the step that makes the axis, although no
/// body changes with it.
#[test]
fn an_inertia_about_a_construction_axis_is_measured_after_the_axis() {
    let mut s = two_blocks();
    run(&mut s, "construct.axis.two_points", json!({"a": {"point": [0, 0, 0]}, "b": {"point": [5, 0, 0]}, "name": "Spin"}));
    for name in ["Post", "Stop"] {
        run(
            &mut s,
            "solid.box",
            json!({"length": 5, "width": 5, "height": 5, "corner": [0, -30, 0], "operation": "new_body", "body_name": name, "name": name}),
        );
    }
    let given = json!({"name": "J", "value": "inertia", "items": [{"type": "body", "body": "Lower"}], "about": {"axis": "Spin"}});
    let row = run(&mut s, "measurement.add", given);
    assert_eq!(row["parameter"]["after"], "Spin", "{row}");
    run(&mut s, "timeline.edit", json!({"feature": "Post", "set": {"height": "J / (1 g*mm)"}}));
}

/// A text can show a coordinate of a kept centre, each of the three, and follows it and its name. The
/// coordinate of anything else stays the text that was typed.
#[test]
fn a_text_shows_the_coordinates_of_a_kept_centre() {
    let mut s = two_blocks();
    run(&mut s, "measurement.add", json!({"name": "Balance", "value": "center_of_volume", "items": [{"type": "component"}]}));
    let words = |s: &Session, name: &str| s.doc.text_value(name, &s.doc.param_values().0).unwrap();
    for (name, text) in
        [("across", "'X ' + Balance.x"), ("deep", "'Y ' + number(Balance.y, 1)"), ("high", "'Z ' + Balance.z"), ("typed", "'P ' + p1.x")]
    {
        s.doc_mut().set_text_param(name, text, None).unwrap();
    }
    s.refresh();
    let all = |s: &Session| ["across", "deep", "high", "typed"].map(|name| words(s, name));
    assert_eq!(all(&s), ["X 20 mm", "Y 10.0", "Z 10 mm", "'P ' + p1.x"]);
    run(&mut s, "parameters.change", json!({"name": "long", "expression": "60 mm"}));
    assert_eq!(all(&s)[0], "X 30 mm");
    run(&mut s, "parameters.rename", json!({"name": "Balance", "new_name": "Mid"}));
    assert_eq!(all(&s), ["X 30 mm", "Y 10.0", "Z 10 mm", "'P ' + p1.x"]);
    assert_eq!(s.doc.text_param("across").unwrap().text, "'X ' + Mid.x");
}
