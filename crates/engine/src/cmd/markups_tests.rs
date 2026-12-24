//! Review markups (`markup.*`): marking faces, following them through rebuilds, the history
//! marker and configurations, threads and closing, pictures, writers that meet, and hostile input.

use cad_geom::det::DetMath;
use serde_json::{Value, json};
use solidcraft_geom::Vec3Geom;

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
fn returning_to_a_replaced_design_restores_its_latest_review() {
    let mut s = Session::default();
    let id = s.document_id.clone();
    let text = r#"{"format":1,"next_id":1,"markups":[]}"#;
    s.hosted_review = Some(Box::new(solidcraft_io::markups::Hosted::import(text, 1).unwrap()));
    let checkpoint = s.checkpoint();
    run(&mut s, "markup.add", json!({"at":[1,2,3],"text":"Keep this"}));
    let same = s.checkpoint();
    run(&mut s, "markup.reply", json!({"markup":1,"text":"Keep this too"}));
    s.restore_checkpoint(same).unwrap();
    assert_eq!(listed(&mut s)[0]["thread"].as_array().unwrap().len(), 2);
    run(&mut s, "file.new", json!({}));
    assert!(s.hosted_review.is_none());
    s.hosted_review = Some(Box::new(solidcraft_io::markups::Hosted::import(text, 1).unwrap()));
    run(&mut s, "markup.add", json!({"at":[4,5,6],"text":"Save before leaving"}));
    let other = s.document_id.clone();
    assert!(s.restore_checkpoint(checkpoint).is_err());
    assert_eq!(s.document_id, other);
    assert_eq!(listed(&mut s)[0]["thread"][0]["text"], "Save before leaving");
    s.hosted_review.as_mut().unwrap().dirty = false;
    s.restore_checkpoint(checkpoint).unwrap();
    assert_eq!(s.document_id, id);
    assert!(s.review_dirty());
    assert_eq!(listed(&mut s)[0]["thread"][1]["text"], "Keep this too");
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
    // A review-only host cannot also remove the picture bytes from the design.
    let text = std::fs::read_to_string(s.review_set().unwrap()).unwrap();
    s.hosted_review = Some(Box::new(solidcraft_io::markups::Hosted::import(&text, 1).unwrap()));
    refusal(&mut s, "markup.image", json!({"markup": id, "remove": left}));
    refusal(&mut s, "markup.delete", json!({"markup": id}));
    assert!(s.doc.markup_images.contains_key(&left));
    assert_eq!(s.hosted_review.take().unwrap().text(), text);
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
    let newer = r#"{"format":5,"next_id":1,"markups":[],"areas":[]}"#;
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
    let keys = [
        "set",
        "markup",
        "text",
        "by",
        "reason",
        "status",
        "face",
        "edge",
        "body",
        "at",
        "feature",
        "occurrence",
        "targets",
        "if_target_revision",
        "include_samples",
        "view",
        "file",
        "name",
        "remove",
    ];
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

#[test]
fn mixed_markup_keeps_one_thread_and_resolves_each_pick_separately() {
    let (mut s, dir) = session("mixed");
    run(&mut s, "solid.box", json!({"length":10,"width":20,"height":30,"body_name":"Box"}));
    run(&mut s, "solid.box", json!({"length":5,"width":5,"height":5,"corner":[40,0,0],"body_name":"Other","name":"Peg"}));
    let face = json!({"type":"face","body":"Box","point":[5,10,30]});
    let edge = json!({"type":"edge","body":"Box","point":[5,0,30]});
    let vertex = json!({"type":"vertex","body":"Other","point":[40,0,5]});
    let file = dir.join("part.sc.markups.json");
    run(&mut s, "markup.add", json!({"text":"Original","body":"Box"}));
    assert_eq!(run(&mut s, "markup.list", json!({}))["format"], 1);
    let before = std::fs::read(&file).unwrap();
    let near = json!({"type":"vertex","body":"Other","point":[40.0001,0,5]});
    refusal(&mut s, "markup.add", json!({"text":"Repeated vertex","targets":[vertex,near]}));
    assert_eq!(std::fs::read(&file).unwrap(), before);
    for picks in
        [json!([]), json!([face, face]), json!([face,{"type":"body","name":"Box"}]), json!([edge,{"type":"vertex","body":"Box","point":[4,3,2]}])]
    {
        refusal(&mut s, "markup.add", json!({"text":"Invalid","targets":picks}));
        assert_eq!(std::fs::read(&file).unwrap(), before);
    }
    run(&mut s, "select.set", json!({"items":[face,edge,vertex]}));
    let made = run(&mut s, "markup.add", json!({"text":"Clearance"}));
    assert_eq!(made["markup"], 2);
    let group = run(&mut s, "markup.list", json!({}));
    assert_eq!(group["format"], 3);
    let picks = group["markups"][1]["targets"].as_array().unwrap();
    assert_eq!(picks.len(), 3);
    for (i, kind) in ["face", "edge", "vertex"].iter().enumerate() {
        assert_eq!(picks[i]["item"]["type"], *kind, "{picks:?}");
        assert_eq!(picks[i]["found"]["state"], "anchored");
    }
    run(&mut s, "markup.reply", json!({"markup":2,"text":"Checking"}));
    run(&mut s, "timeline.delete", json!({"features":["Peg"]}));
    let checked = listed(&mut s);
    let latest = &checked[1]["targets"];
    assert_eq!(latest[0]["found"]["state"], "anchored");
    assert_eq!(latest[1]["found"]["state"], "anchored");
    assert_eq!(latest[2]["found"]["state"], "gone");
    assert!(latest[2].get("item").is_none());
    assert_eq!(checked[1]["target_revision"], 0);
    let guid = &checked[1]["guid"];
    run(&mut s, "markup.edit", json!({"markup":guid,"targets":[edge,face],"if_target_revision":0,"by":"agent","reason":"Peg removed"}));
    let saved = std::fs::read(&file).unwrap();
    assert!(refusal(&mut s, "markup.edit", json!({"markup":guid,"targets":[face],"if_target_revision":0})).contains("targets changed"));
    assert_eq!(std::fs::read(&file).unwrap(), saved);
    run(&mut s, "markup.edit", json!({"markup":guid,"targets":[edge,face],"if_target_revision":1}));
    let mut reprojection = face.clone();
    reprojection["point"][0] = json!(5.00000000000002);
    run(&mut s, "markup.edit", json!({"markup":guid,"targets":[edge,reprojection],"if_target_revision":1}));
    let edited = listed(&mut s);
    assert_eq!(edited[1]["targets"].as_array().unwrap().len(), 2);
    assert_eq!(edited[1]["thread"][1]["text"], "Checking");
    assert_eq!(edited[1]["anchor"]["kind"], "edge");
    assert_eq!(edited[1]["target_revision"], 1);
    let change = &edited[1]["history"][0];
    assert_eq!(change["by"], "agent");
    assert_eq!(change["reason"], "Peg removed");
    assert_eq!(change["previous"][1]["geometry"]["kind"], "line");
    assert_eq!(change["previous"][2]["kind"], "vertex");
    run(&mut s, "markup.edit", json!({"markup":guid,"targets":[face],"if_target_revision":1}));
    let changed = listed(&mut s);
    assert_eq!(changed[1]["target_revision"], 2);
    assert_eq!(changed[1]["history"][0], *change);
    assert_eq!(changed[1]["history"][1]["previous"][0], edited[1]["anchor"]);
}

#[test]
fn a_resized_cylinder_matches_its_axis_and_span_independently_of_face_number() {
    let (mut s, _dir) = session("cylinder");
    run(&mut s, "solid.cylinder", json!({"radius":4,"height":8,"body_name":"Post"}));
    let st = s.world_state().unwrap();
    let body = st.body("Post").unwrap();
    let p = super::vec([4., 0., 3.]);
    let geometry =
        (0..body.body.face_count()).filter_map(|i| super::face_geometry(body, i, p)).find(|g| matches!(g, super::Geometry::Cylinder { .. })).unwrap();
    let anchor =
        super::Anchor::Face { body: "Post".into(), maker: 1, face: "F1:face:99".into(), geometry: Some(geometry), at: super::point(p), config: None };
    for (radius, x, ok) in [(4.5, 0., true), (4.5, 1., false), (10., 0., false)] {
        let (mut rebuilt, _dir) = session("rebuilt");
        run(&mut rebuilt, "solid.cylinder", json!({"radius":radius,"height":8,"body_name":"Post","base":[x,0,0]}));
        let state = rebuilt.world_state().unwrap();
        let found = super::imported_pick(state.body("Post").unwrap(), &anchor, p);
        assert_eq!(found.is_some(), ok, "radius {radius}, x {x}");
        if let Some(crate::Sel::Face { point, .. }) = found {
            assert!((point.x - radius).abs() < 1e-6);
        }
    }
}

#[test]
fn a_pick_just_off_an_arc_replays_at_the_exact_point_on_the_edge() {
    let (mut s, dir) = session("arc-pick");
    run(&mut s, "solid.box", json!({"body_name":"Block","length":26,"width":19,"height":7}));
    run(&mut s, "solid.fillet", json!({"edges":[[0,0,3]],"radius":6,"body":"Block"}));
    let d = 6. - 6. / std::f64::consts::SQRT_2;
    let near = [d + 0.004, d + 0.004, 7.];
    run(&mut s, "markup.add", json!({"text":"Pick","targets":[{"body":"Block","type":"edge","point":near}]}));
    let edge = listed(&mut s)[0]["anchor"]["edge"].clone();
    run(&mut s, "markup.add", json!({"text":"Name","body":"Block","edge":edge,"at":near}));
    let st = s.world_state().unwrap();
    let b = st.body("Block").unwrap();
    let set = super::set::read(dir.join("part.sc.markups.json").to_str().unwrap()).unwrap();
    for m in &set.markups {
        let at = super::vec(m.anchor.at().unwrap());
        assert!(at.dist(super::vec([d, d, 7.])) < super::MATCH_MM);
        assert!(super::imported_pick(b, &m.anchor, at).is_some());
    }
}

#[test]
fn history_keeps_the_actual_quarter_arc_instead_of_drawing_a_whole_circle() {
    let (mut s, _dir) = session("arc");
    run(&mut s, "solid.box", json!({"body_name":"Block","length":26,"width":19,"height":7}));
    run(&mut s, "solid.fillet", json!({"edges":[[0,0,3]],"radius":6,"body":"Block"}));
    // The rounded corner is a quarter circle about (6,6,7).
    let d = 6.0 - 6.0 / std::f64::consts::SQRT_2;
    run(&mut s, "markup.add", json!({"text":"Corner","targets":[{"body":"Block","type":"edge","point":[d,d,7]}]}));
    run(&mut s, "markup.edit", json!({"markup":1,"targets":[{"body":"Block","type":"face","point":[12,10,7]}]}));
    let list = run(&mut s, "markup.list", json!({}));
    assert_eq!(list["format"], 4);
    let old = &list["markups"][0]["history"][0]["previous"][0];
    let g = &old["geometry"];
    assert_eq!(g["kind"], "arc");
    assert!(close(&g["center"], [6., 6., 7.]));
    assert!((g["sweep"].as_f64().unwrap() - std::f64::consts::FRAC_PI_2).abs() < 1e-6);
    assert!(close(&g["start"], [6., 0., 7.]) || close(&g["start"], [0., 6., 7.]));
    assert!(old.get("samples").is_none());
}

#[test]
fn edge_samples_are_opt_in_and_survive_replacing_the_original_curve() {
    let (mut s, dir) = session("outline");
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Oval"}));
    run(&mut s, "sketch.ellipse", json!({"center":[0,0],"major":[15,0],"minor_radius":8}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"body_name":"Disc","sketch":"Oval","distance":9,"operation":"new"}));
    let added = run(&mut s, "markup.add", json!({"text":"Rim","targets":[{"type":"edge","body":"Disc","point":[-15,0,9]}]}));
    assert!(added["anchor"].get("samples").is_none());
    let file = dir.join("part.sc.markups.json");
    let saved = std::fs::read(&file).unwrap();
    let plain = run(&mut s, "markup.list", json!({}));
    let verbose = run(&mut s, "markup.list", json!({"include_samples":true}));
    assert_eq!(saved, std::fs::read(&file).unwrap());
    assert!(!plain.to_string().contains("\"samples\""));
    let a = &verbose["markups"][0];
    assert_eq!(plain["markups"][0]["targets"][0]["item"], a["targets"][0]["item"]);
    let samples = &a["anchor"]["samples"];
    let pts = samples.as_array().unwrap();
    assert!((5..=64).contains(&pts.len()));
    assert_eq!(pts.first(), pts.last());
    for p in pts {
        let x = p[0].as_f64().unwrap() / 15.;
        let y = p[1].as_f64().unwrap() / 8.;
        // Per-coordinate rounding to 0.001 mm perturbs x²/15² + y²/8² by less than 0.0002.
        assert!((x * x + y * y - 1.).abs() < 0.0002);
        assert_eq!(p[2], 9.);
    }
    run(&mut s, "markup.edit", json!({"markup":1,"targets":[{"type":"face","body":"Disc","point":[0,0,9]}]}));
    assert!(!listed(&mut s)[0].to_string().contains("\"samples\""));
    let history = run(&mut s, "markup.list", json!({"include_samples":true}));
    assert_eq!(history["markups"][0]["history"][0]["previous"][0]["samples"], *samples);
}
