//! Opening a design one of whose bodies was saved in a form this version cannot read.

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use sha2::Digest as _;
use solidcraft_doc::unread_body::UnreadBody;

use super::super::Session;

const REBUILT: &str = "its saved shape could not be read, so what is shown is rebuilt and may differ from it";

fn volumes(s: &Session) -> Vec<(String, f64)> {
    s.model.state().bodies.iter().map(|b| (b.name.clone(), solidcraft_kernel::measure(&b.body).unwrap().volume.round())).collect()
}

/// A script's open of `path`: the session, and what the open warns of.
fn open(path: &Path) -> (Session, Vec<String>) {
    let mut s = Session::default();
    let said = open_in(&mut s, path);
    (s, said)
}

/// What opening `path` in `s` warns of, but for the kernel route of the made-up other version.
fn open_in(s: &mut Session, path: &Path) -> Vec<String> {
    let said = s.execute("doc.open", &json!({"path": path})).unwrap();
    let said = said["warnings"].as_array().into_iter().flatten().map(|w| w.as_str().unwrap().to_string());
    said.filter(|w| !w.starts_with("This design was built on the kernel route")).collect()
}

/// `s` saved as another version's design, the bytes of each body called one of `lost` damaged at
/// their start, so that they are no form this version knows. Returns those bytes too.
fn saved_with_lost(s: &Session, lost: &[&str], path: PathBuf) -> (PathBuf, Vec<Vec<u8>>) {
    let saved = s.model.saved(&s.doc).unwrap();
    let bytes = solidcraft_io::write_design_container_with_cache(&s.doc, solidcraft_io::DesignCompression::Fast, None, Some(&saved)).unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
    let mut parts: Vec<(String, Vec<u8>)> = Vec::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        parts.push((entry.name().unwrap().to_string(), data));
    }
    let at = |name: &str| parts.iter().position(|(n, _)| n == name).unwrap();
    let (manifest_at, payload_at) = (at("cache/model.json"), at("cache/bodies.bin"));
    let mut manifest: Value = serde_json::from_slice(&parts[manifest_at].1).unwrap();
    let mut damaged = Vec::new();
    for name in lost {
        let records = manifest["model"]["model_bodies"].as_array().unwrap();
        let body = records.iter().rfind(|r| r["name"] == *name).unwrap()["body"].as_u64().unwrap() as usize;
        let slice = manifest["bodies"][body][0].as_u64().unwrap() as usize;
        let of = |k: usize| manifest["slices"][slice][k].as_u64().unwrap() as usize;
        let range = of(0)..of(0) + of(1);
        parts[payload_at].1[range.start..range.start + 8].copy_from_slice(b"NOFORM99");
        damaged.push(parts[payload_at].1[range].to_vec());
    }
    manifest["payload"] = json!(sha2::Sha256::digest(&parts[payload_at].1).iter().map(|b| format!("{b:02x}")).collect::<String>());
    manifest["evaluation"] = json!(format!("{}/x86_64-windows", "0".repeat(64)));
    manifest["app"] = json!("0.1.0");
    parts[manifest_at].1 = serde_json::to_vec(&manifest).unwrap();
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    for (name, data) in parts {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(&data).unwrap();
    }
    zip.finish().unwrap();
    (path, damaged)
}

/// A 10 x 10 block "Read", `height` high, and a 20 x 10 x 5 block "Lost" beside it.
fn two_blocks(height: u32) -> Session {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"body_name": "Read", "length": 10, "width": 10, "height": height})).unwrap();
    s.execute("solid.box", &json!({"body_name": "Lost", "corner": [50, 0, 0], "length": 20, "width": 10, "height": 5})).unwrap();
    s
}

/// The open says it once, of that body alone; the bytes go with the design through each save, and
/// opening the design again says nothing more of them.
#[test]
fn a_body_whose_saved_shape_cannot_be_read_is_rebuilt_said_and_kept_in_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let (path, bytes) = saved_with_lost(&two_blocks(10), &["Lost"], dir.path().join("other.sc"));
    let whole = [("Read".to_string(), 1000.0), ("Lost".to_string(), 1000.0)];

    let (mut s, said) = open(&path);
    assert_eq!(said, [format!("Lost: {REBUILT}")]);
    assert_eq!(volumes(&s), whole);
    assert!(!s.is_dirty(), "keeping the bytes is no edit");

    let mut from = path;
    for name in ["first.sc", "second.sc"] {
        let to = dir.path().join(name);
        s.execute("file.save_as", &json!({"path": to})).unwrap();
        let kept = solidcraft_io::read_design(&std::fs::read(&to).unwrap()).unwrap().unread_bodies;
        let features = vec![s.doc.features[1].id];
        let want = UnreadBody { name: "Lost".into(), features, app: "0.1.0".into(), kernel: "scx".into(), bytes: bytes[0].as_slice().into() };
        assert_eq!(kept, [want], "{name}, from {from:?}");
        let (again, said) = open(&to);
        assert_eq!(said, [""; 0], "{name}");
        assert_eq!(volumes(&again), whole);
        (s, from) = (again, to);
    }
    // A plain JSON design has no place for them, so it is refused rather than losing them.
    let e = s.execute("file.save_as", &json!({"path": dir.path().join("plain.json")})).unwrap_err().to_string();
    assert!(e.contains("saved shapes this version can't read"), "{e}");
}

/// A window does not take that model for the design's, which would show it without the body: it
/// opens rebuilt, and says the same.
#[test]
fn a_window_opens_a_design_with_an_unreadable_body_rebuilt() {
    let dir = tempfile::tempdir().unwrap();
    let (path, _) = saved_with_lost(&two_blocks(10), &["Lost"], dir.path().join("other.sc"));
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("a model without the body is shown"))), ..Session::default() };
    assert_eq!(open_in(&mut s, &path), [format!("Lost: {REBUILT}")]);
    assert_eq!(volumes(&s).len(), 2);
    assert!(!s.rechecking());
}

/// The bodies that do open are compared all the same: "Read", saved 12 high and rebuilt 10 high,
/// is kept as it was saved.
#[test]
fn the_other_bodies_are_still_kept_as_they_were_saved() {
    let dir = tempfile::tempdir().unwrap();
    let (tall, _) = saved_with_lost(&two_blocks(12), &["Lost"], dir.path().join("tall.sc"));
    // The design says 10; the bodies are those of 12.
    let (low, _) = saved_with_lost(&two_blocks(10), &["Lost"], dir.path().join("low.sc"));
    let path = with_model_of(&low, &tall, dir.path().join("mixed.sc"));
    let (s, said) = open(&path);
    assert_eq!(said.len(), 2, "{said:?}");
    assert_eq!(said[0], format!("Lost: {REBUILT}"));
    assert!(said[1].starts_with("Read came out differently"), "{said:?}");
    let mut got = volumes(&s);
    got.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(got, [("Lost".to_string(), 1000.0), ("Read".to_string(), 1200.0)]);
}

/// The design of `design` with the model cache of `model`, as if that version had built it so.
fn with_model_of(design: &Path, model: &Path, to: PathBuf) -> PathBuf {
    let part = |path: &Path, name: &str| {
        let mut data = Vec::new();
        zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap().by_name(name).unwrap().read_to_end(&mut data).unwrap();
        data
    };
    let own: Value = serde_json::from_slice(&part(design, "cache/model.json")).unwrap();
    let mut manifest: Value = serde_json::from_slice(&part(model, "cache/model.json")).unwrap();
    manifest["document"] = own["document"].clone();
    let mut archive = zip::ZipArchive::new(std::fs::File::open(design).unwrap()).unwrap();
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&to).unwrap());
    for i in 0..archive.len() {
        let name = archive.by_index(i).unwrap().name().unwrap().to_string();
        let data = match name.as_str() {
            "cache/model.json" => serde_json::to_vec(&manifest).unwrap(),
            "cache/bodies.bin" => part(model, &name),
            _ => part(design, &name),
        };
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(&data).unwrap();
    }
    zip.finish().unwrap();
    to
}

/// Where rebuilding fails on such a body, the open says that its shape was saved and that the file
/// still holds it: a feature that changed it when it was saved fails now, or the body is not built.
#[test]
fn a_body_that_cannot_be_rebuilt_either_is_said_to_be_still_in_the_file() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"body_name": "Block", "length": 10, "width": 10, "height": 10})).unwrap();
    s.execute("solid.fillet", &json!({"edges": [[5, 0, 10]], "radius": 2})).unwrap();
    let round = s.doc.features[1].id;
    let mut doc = (*s.doc).clone();
    if let solidcraft_doc::FeatureKind::Fillet { radius, .. } = &mut doc.features[1].kind {
        *radius = "50".into();
    }
    let s = Session::new(doc);
    assert!(s.model.result(round).unwrap().error.is_some());
    let body =
        |name: &str, features: Vec<u64>| UnreadBody { name: name.into(), features, app: "0.1.0".into(), kernel: "x".into(), bytes: b"x".into() };
    let made = s.doc.features[0].id;
    let said = super::unread_saved::notices(&s, &[body("Block", vec![made, round]), body("Gone", vec![made]), body("Block", vec![made])]);
    let still = "The file still holds the saved shape, and saving the design keeps it there";
    assert_eq!(said.len(), 3, "{said:?}");
    assert!(said[0].starts_with("Block: its shape was saved") && said[0].contains(&s.doc.features[1].name) && said[0].ends_with(still), "{said:?}");
    assert!(said[1].starts_with("Gone: its shape was saved") && said[1].contains("no longer builds") && said[1].ends_with(still), "{said:?}");
    assert_eq!(said[2], format!("Block: {REBUILT}"));
}

/// `s` saved, its model called `form` and its bodies' bytes made ones no version knows. Returns the
/// file's bodies part.
fn saved_in_a_later_form(s: &Session, form: &str, path: &Path) -> Vec<u8> {
    let own = path.with_extension("own.sc");
    saved_with_lost(s, &["Read", "Lost"], own.clone());
    let mut manifest: Value = serde_json::from_slice(&part_of(&own, "cache/model.json")).unwrap();
    manifest["format"] = json!(form);
    manifest["app"] = json!("9.1.0");
    // What a later version adds stays as it came too.
    manifest["later"] = json!({"packed": [1, 2, 3]});
    let mut archive = zip::ZipArchive::new(std::fs::File::open(&own).unwrap()).unwrap();
    let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    for i in 0..archive.len() {
        let name = archive.by_index(i).unwrap().name().unwrap().to_string();
        let data = if name == "cache/model.json" { serde_json::to_vec(&manifest).unwrap() } else { part_of(&own, &name) };
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(&data).unwrap();
    }
    zip.finish().unwrap();
    part_of(path, "cache/bodies.bin")
}

fn part_of(path: &Path, name: &str) -> Vec<u8> {
    let mut data = Vec::new();
    zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap().by_name(name).unwrap().read_to_end(&mut data).unwrap();
    data
}

const LATER: &str = "This design was saved by a newer version of SolidCraft (9.1.0), and this version can't read the shapes saved with it. What you see is rebuilt from its steps and may look different.";

/// `path` holds the model it was opened with: the same bodies part, and a manifest that differs
/// from `first`'s in nothing but the name of the design's bytes, which are this file's.
fn holds_the_later_model(path: &Path, first: &Path, bodies: &[u8]) {
    assert!(part_of(path, "cache/bodies.bin") == bodies, "{path:?}");
    let read = |path: &Path| serde_json::from_slice::<Value>(&part_of(path, "cache/model.json")).unwrap();
    let (mut now, mut then) = (read(path), read(first));
    let digest: String = sha2::Sha256::digest(part_of(path, "document.json")).iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(now["document"], json!(digest), "{path:?}");
    now["document"].take();
    then["document"].take();
    assert_eq!(now, then, "{path:?}");
}

/// A form of a later number, or of another word: the design is rebuilt from its steps, the open
/// says so once, and the model goes with the design through each save.
#[test]
fn a_model_in_a_later_form_is_said_and_kept_through_saves() {
    for form in ["solidcraft-model-cache/12", "solidcraft-model-cache/13+rib-draft", "solidcraft-packed/1"] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("later.sc");
        let bodies = saved_in_a_later_form(&two_blocks(10), form, &path);
        let mut from = path.clone();
        for name in ["first.sc", "second.sc"] {
            let (mut s, said) = open(&from);
            assert_eq!(said.len(), 1, "{form}: {said:?}");
            assert!(said[0].starts_with(LATER) && !said[0].contains("could not be rebuilt"), "{said:?}");
            assert_eq!(volumes(&s), [("Read".to_string(), 1000.0), ("Lost".to_string(), 1000.0)]);
            assert!(!s.is_dirty(), "keeping it is no edit");
            let to = dir.path().join(name);
            let saved = s.execute("file.save_as", &json!({"path": to})).unwrap();
            assert!(!saved.to_string().contains("newer version"), "{saved}");
            holds_the_later_model(&to, &path, &bodies);
            from = to;
        }
        // Plain JSON has no place for it: refused rather than losing it.
        let (mut s, _) = open(&from);
        let e = s.execute("file.save_as", &json!({"path": dir.path().join("plain.json")})).unwrap_err().to_string();
        assert!(e.contains("saved shapes this version can't read"), "{e}");
    }
}

/// An edit makes the shapes wrong: the save leaves them out, says so once and names the file that
/// still has them. Undoing the edit brings them back, as the design builds them again.
#[test]
fn a_model_in_a_later_form_is_left_out_once_the_design_is_changed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("later.sc");
    let bodies = saved_in_a_later_form(&two_blocks(10), "solidcraft-model-cache/12", &path);
    let first = dir.path().join("copy.sc");
    std::fs::copy(&path, &first).unwrap();
    let (mut s, _) = open(&path);
    s.execute("solid.box", &json!({"body_name": "New", "corner": [0, 50, 0], "length": 5, "width": 5, "height": 5})).unwrap();
    let saved = s.execute("file.save", &json!({"path": path})).unwrap();
    let said: Vec<&str> =
        saved["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|w| w.contains("newer version")).collect();
    assert_eq!(said.len(), 1, "{saved}");
    assert!(said[0].contains("are not in the file any more") && said[0].contains(".bak"), "{said:?}");
    assert!(part_of(&dir.path().join("later.sc.bak"), "cache/bodies.bin") == bodies);
    // The file has this version's own model, and says nothing of another.
    assert_eq!(open(&path).1, [""; 0]);
    let again = s.execute("file.save", &json!({"path": path})).unwrap();
    assert!(!again.to_string().contains("newer version"), "said once: {again}");

    s.execute("edit.undo", &json!({})).unwrap();
    s.execute("file.save", &json!({"path": path})).unwrap();
    holds_the_later_model(&path, &first, &bodies);
}

/// The steps that fail here are named, for the user to look at.
#[test]
fn a_model_in_a_later_form_names_the_steps_that_did_not_build() {
    let mut s = two_blocks(10);
    s.execute("solid.fillet", &json!({"edges": [[5, 0, 10]], "radius": 2})).unwrap();
    let round = s.doc.features[2].name.clone();
    let mut doc = (*s.doc).clone();
    if let solidcraft_doc::FeatureKind::Fillet { radius, .. } = &mut doc.features[2].kind {
        *radius = "50".into();
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("later.sc");
    let bodies = saved_in_a_later_form(&Session::new(doc), "solidcraft-model-cache/12", &path);
    let (mut s, said) = open(&path);
    let said: Vec<&String> = said.iter().filter(|w| w.starts_with(LATER)).collect();
    assert_eq!(said.len(), 1);
    assert!(said[0].contains(&format!("{round} could not be rebuilt.")), "{said:?}");
    let to = dir.path().join("saved.sc");
    let saved = s.execute("file.save_as", &json!({"path": to})).unwrap();
    assert!(!saved.to_string().contains("Model cache saved partially"), "{saved}");
    holds_the_later_model(&to, &path, &bodies);
}
