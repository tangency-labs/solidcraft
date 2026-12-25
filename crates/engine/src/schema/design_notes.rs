//! Typed contracts for the design notes commands (#33142).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use solidcraft_doc::design_notes::{DesignNote, ParamChange};

/// Turn recording of design notes on or off, or read whether it is on.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct DesignNotesRecordParams {
    /// True: record an entry at the end of each Assistant turn that changes the design; false:
    /// stop. Without it the setting is only read.
    #[serde(default)]
    pub on: Option<bool>,
}

/// Whether the design records notes, and how many entries it keeps.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DesignNotesRecord {
    pub on: bool,
    pub entries: usize,
}

/// List the design's notes. No parameters.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct DesignNotesListParams {}

/// Delete every entry of the design's notes. No parameters.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct DesignNotesClearParams {}

/// Write a note: a reason, and the features it is about.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct DesignNotesAddParams {
    /// What was decided and why (at most 4000 characters; a longer text is refused);
    /// empty only with a request.
    pub text: String,
    /// What was asked (at most 500 characters; a longer one is refused).
    #[serde(default)]
    pub request: String,
    /// The features it is about, by id.
    #[serde(default)]
    pub features: Vec<u64>,
}

/// Change a note. What is left out stays as it is.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct DesignNotesUpdateParams {
    /// The note's id, as `design_notes.list` gives it.
    pub id: u64,
    /// What was decided and why (at most 4000 characters; a longer text is refused);
    /// empty takes it out, of a note that still has something else.
    #[serde(default)]
    pub text: Option<String>,
    /// What was asked (at most 500 characters; a longer one is refused).
    #[serde(default)]
    pub request: Option<String>,
    /// The features it is about, by id; those the turn itself changed stay listed as such.
    #[serde(default)]
    pub features: Option<Vec<u64>>,
}

/// Delete single notes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct DesignNotesDeleteParams {
    /// The notes' ids, as `design_notes.list` gives them.
    pub ids: Vec<u64>,
}

/// The note as it is now.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DesignNotesWritten {
    pub entry: DesignNoteEntry,
}

/// How many notes were deleted, and how many the design still keeps.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DesignNotesDeleted {
    pub deleted: usize,
    pub entries: usize,
}

/// Whether the design records notes, and the entries it keeps, oldest first.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DesignNotesList {
    pub on: bool,
    pub entries: Vec<DesignNoteEntry>,
}

/// What `design_notes.clear` deleted, and whether the design still records notes.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DesignNotesCleared {
    /// How many entries were deleted.
    pub deleted: usize,
    pub on: bool,
}

/// One Assistant turn that changed the design, or a note written by hand.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DesignNoteEntry {
    pub id: u64,
    /// When the turn ended: milliseconds since 1970-01-01 00:00 UTC.
    pub at: u64,
    /// The agent's name; empty when it gave none, and for a note written by hand.
    pub agent: String,
    /// What was asked, as typed (at most 500 characters).
    pub request: String,
    /// What was decided and why; empty when nothing was written.
    pub text: String,
    /// Features the turn added, edited and deleted, by id.
    pub added: Vec<u64>,
    pub edited: Vec<u64>,
    pub deleted: Vec<u64>,
    /// Features the note is about without having changed them, by id.
    pub about: Vec<u64>,
    /// User parameters the turn changed.
    pub parameters: Vec<DesignNoteParameter>,
}

/// A parameter's expression and unit before (`from`: none when the turn added it) and after (`to`:
/// none when the turn removed it).
#[derive(Debug, Serialize, JsonSchema)]
pub struct DesignNoteParameter {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from_unit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to_unit: Option<String>,
}

impl From<&DesignNote> for DesignNoteEntry {
    fn from(note: &DesignNote) -> Self {
        // Every field by name: a new one is listed here too.
        let DesignNote { id, at, agent, request, text, added, edited, deleted, about, parameters } = note.clone();
        Self { id, at, agent, request, text, added, edited, deleted, about, parameters: parameters.into_iter().map(Into::into).collect() }
    }
}

impl From<ParamChange> for DesignNoteParameter {
    fn from(change: ParamChange) -> Self {
        let ParamChange { name, from, from_unit, to, to_unit } = change;
        Self { name, from, from_unit, to, to_unit }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Session,
        schema::{
            input_schema_for, output_schema_for,
            tests::{assert_keys, conforms},
        },
    };
    use serde_json::json;

    /// #33142: the per-design switch is read, set (one undo step, none when it is already so),
    /// undone, saved only while on, and refuses anything but a boolean.
    #[test]
    fn design_notes_record_is_set_read_undone_and_saved_only_while_on() {
        let mut s = Session::default();
        let saved = |s: &Session| serde_json::from_str::<serde_json::Value>(&s.doc.to_json()).unwrap();
        let schema = serde_json::to_value(output_schema_for::<DesignNotesRecord>()).unwrap();
        assert_keys(input_schema_for::<DesignNotesRecordParams>(), &["on"]);
        let r = s.execute("design_notes.record", &json!({})).unwrap();
        assert_eq!(r, json!({"on": false, "entries": 0}), "off by default");
        assert!(conforms(&schema, &schema, &r), "{r}");
        assert!(saved(&s).get("design_notes").is_none(), "nothing saved while off");
        let undo = s.undo.len();
        let r = s.execute("design_notes.record", &json!({"on": true})).unwrap();
        assert_eq!(r["on"], true, "{r}");
        assert_eq!(s.undo.len(), undo + 1, "one undo step");
        assert_eq!(saved(&s)["design_notes"]["record"], true);
        assert!(solidcraft_doc::format::read(&s.doc.to_json()).unwrap().design_notes.record, "read back");
        s.execute("design_notes.record", &json!({"on": true})).unwrap();
        assert_eq!(s.undo.len(), undo + 1, "turning on what is on adds no step");
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(!s.doc.design_notes.record, "undone");
        for wrong in [json!({"on": "yes"}), json!({"on": 1}), json!({"record": true})] {
            assert!(s.execute("design_notes.record", &wrong).is_err(), "{wrong}");
        }
    }

    const WORDS: &str = "zebra-quilt-4711";

    /// An entry whose request, reason and parameter values all carry [`WORDS`].
    fn private_note() -> DesignNote {
        let words = |what: &str| format!("{what} {WORDS}");
        let change = ParamChange { name: "wall".into(), from: Some(words("from")), from_unit: Some("text".into()), to: None, to_unit: None };
        DesignNote {
            at: 1_766_016_000_000,
            agent: "Test agent".into(),
            request: words("make the wall 3 mm"),
            text: words("because of"),
            added: vec![4],
            edited: vec![2],
            deleted: vec![3],
            parameters: vec![change],
            ..DesignNote::default()
        }
    }

    /// The parts of the design file at `path` that hold [`WORDS`], each part unpacked, and `file` when
    /// its raw bytes do (a plain JSON design, or a stored part).
    fn parts_with_the_words(path: &std::path::Path) -> Vec<String> {
        use std::io::Read;
        let holds = |bytes: &[u8]| bytes.windows(WORDS.len()).any(|w| w == WORDS.as_bytes());
        let bytes = std::fs::read(path).unwrap();
        let mut found: Vec<String> = holds(&bytes).then(|| "file".to_owned()).into_iter().collect();
        if solidcraft_io::is_design_container(&bytes) {
            let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
            for i in 0..zip.len() {
                let mut part = zip.by_index(i).unwrap();
                let mut unpacked = Vec::new();
                part.read_to_end(&mut unpacked).unwrap();
                if holds(&unpacked) {
                    found.push(part.name().unwrap().into_owned());
                }
            }
        }
        found
    }

    /// #33142 (review): the notes can be read, every field of each entry, and deleted all at once:
    /// one undo step, which brings them back. Recording stays on, and deleting none adds no step.
    #[test]
    fn design_notes_are_listed_and_deleted_as_one_undo_step() {
        let mut s = Session::default();
        assert_keys(input_schema_for::<DesignNotesListParams>(), &[]);
        assert_keys(input_schema_for::<DesignNotesClearParams>(), &[]);
        assert_eq!(s.execute("design_notes.list", &json!({})).unwrap(), json!({"on": false, "entries": []}));
        let undo = s.undo.len();
        assert_eq!(s.execute("design_notes.clear", &json!({})).unwrap(), json!({"deleted": 0, "on": false}));
        assert_eq!(s.undo.len(), undo, "nothing to delete adds no step");

        s.execute("design_notes.record", &json!({"on": true})).unwrap();
        for _ in 0..2 {
            s.doc_mut().design_notes.push(private_note());
        }
        let kept = s.doc.design_notes.clone();
        let undo = s.undo.len();
        let listed = s.execute("design_notes.list", &json!({})).unwrap();
        let schema = serde_json::to_value(output_schema_for::<DesignNotesList>()).unwrap();
        assert!(conforms(&schema, &schema, &listed), "{listed}");
        assert_eq!(listed["entries"].as_array().map(Vec::len), Some(2));
        assert_eq!(
            listed["entries"][1],
            json!({
                "id": 2, "at": 1_766_016_000_000_u64, "agent": "Test agent",
                "request": format!("make the wall 3 mm {WORDS}"), "text": format!("because of {WORDS}"),
                "added": [4], "edited": [2], "deleted": [3], "about": [],
                "parameters": [{"name": "wall", "from": format!("from {WORDS}"), "from_unit": "text"}],
            })
        );
        assert_eq!((s.undo.len(), &s.doc.design_notes), (undo, &kept), "listing changes nothing");

        let cleared = s.execute("design_notes.clear", &json!({})).unwrap();
        let schema = serde_json::to_value(output_schema_for::<DesignNotesCleared>()).unwrap();
        assert!(conforms(&schema, &schema, &cleared), "{cleared}");
        assert_eq!(cleared, json!({"deleted": 2, "on": true}), "recording stays on");
        assert!(s.doc.design_notes.entries.is_empty() && s.doc.design_notes.record);
        assert_eq!(s.undo.len(), undo + 1, "one undo step for all of them");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc.design_notes, kept, "one undo brings them all back");
        s.execute("edit.redo", &json!({})).unwrap();
        assert!(s.doc.design_notes.entries.is_empty());
        for id in ["design_notes.list", "design_notes.clear"] {
            assert!(s.execute(id, &json!({"id": 1})).is_err(), "{id} takes no parameters");
        }
    }

    /// #33142: a note is written, changed and deleted by id, each one undo step; a wrong id, an empty
    /// text or a feature the design has not is refused and changes nothing.
    #[test]
    fn a_design_note_is_added_changed_and_deleted_by_hand() {
        let mut s = Session::default();
        assert_keys(input_schema_for::<DesignNotesAddParams>(), &["features", "request", "text"]);
        assert_keys(input_schema_for::<DesignNotesUpdateParams>(), &["features", "id", "request", "text"]);
        assert_keys(input_schema_for::<DesignNotesDeleteParams>(), &["ids"]);
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let block = s.doc.features.last().unwrap().id;
        let undo = s.undo.len();
        let added = s.execute("design_notes.add", &json!({"text": "  10 mm fits the rail.  ", "features": [block, block]})).unwrap();
        let schema = serde_json::to_value(output_schema_for::<DesignNotesWritten>()).unwrap();
        assert!(conforms(&schema, &schema, &added), "{added}");
        let entry = &added["entry"];
        assert_eq!((&entry["text"], &entry["about"], &entry["agent"]), (&json!("10 mm fits the rail."), &json!([block]), &json!("")));
        assert!(entry["at"].as_u64().unwrap() > 1_700_000_000_000, "the time in ms: {entry}");
        assert_eq!(s.undo.len(), undo + 1);
        let id = entry["id"].as_u64().unwrap();

        s.doc_mut().design_notes.push(private_note());
        let changed = s.execute("design_notes.update", &json!({"id": id + 1, "text": "why", "features": []})).unwrap();
        assert_eq!((&changed["entry"]["text"], &changed["entry"]["added"]), (&json!("why"), &json!([4])), "what the turn changed stays");
        assert!(changed["entry"]["request"].as_str().unwrap().contains(WORDS), "what is left out stays: {changed}");
        let changed = s.execute("design_notes.update", &json!({"id": id + 1, "features": [4, 2, 3, block]})).unwrap();
        let only_block: Vec<u64> = [block].into_iter().filter(|b| ![4, 2, 3].contains(b)).collect();
        assert_eq!(changed["entry"]["about"], json!(only_block), "what the turn changed is not listed twice");
        let changed = s.execute("design_notes.update", &json!({"id": id + 1, "request": ""})).unwrap();
        assert_eq!(changed["entry"]["request"], "", "a request can be taken out");
        // An empty reason is taken out while the note has something else: changes, a request, features.
        let emptied = s.execute("design_notes.update", &json!({"id": id + 1, "text": " "})).unwrap();
        assert_eq!((&emptied["entry"]["text"], &emptied["entry"]["added"]), (&json!(""), &json!([4])));
        s.execute("edit.undo", &json!({})).unwrap();
        let emptied = s.execute("design_notes.update", &json!({"id": id, "text": ""})).unwrap();
        assert_eq!((&emptied["entry"]["text"], &emptied["entry"]["about"]), (&json!(""), &json!([block])));
        s.execute("edit.undo", &json!({})).unwrap();
        let asked = s.execute("design_notes.add", &json!({"text": "", "request": "Make it stiffer"})).unwrap();
        assert_eq!((&asked["entry"]["text"], &asked["entry"]["request"]), (&json!(""), &json!("Make it stiffer")));
        s.execute("edit.undo", &json!({})).unwrap();
        let undo = s.undo.len();
        s.execute("design_notes.update", &json!({"id": id + 1, "text": "why"})).unwrap();
        assert_eq!(s.undo.len(), undo, "changing nothing adds no step");

        let kept = s.doc.design_notes.clone();
        for (cmd, wrong) in [
            ("design_notes.add", json!({"text": " "})),
            ("design_notes.add", json!({"text": "x", "features": [block + 1000]})),
            ("design_notes.update", json!({"id": 999, "text": "x"})),
            ("design_notes.update", json!({"id": id, "features": [block + 1000]})),
            ("design_notes.update", json!({"id": id, "text": " ", "features": []})),
            ("design_notes.delete", json!({"ids": [id, 999]})),
            ("design_notes.delete", json!({"ids": []})),
        ] {
            assert!(s.execute(cmd, &wrong).is_err(), "{cmd} {wrong}");
        }
        assert_eq!((s.undo.len(), &s.doc.design_notes), (undo, &kept), "a refusal changes nothing");

        let deleted = s.execute("design_notes.delete", &json!({"ids": [id]})).unwrap();
        assert_eq!(deleted, json!({"deleted": 1, "entries": 1}));
        assert_eq!(s.undo.len(), undo + 1);
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc.design_notes, kept, "undo brings it back");
        // A note keeps a feature that was deleted since, and can still be changed.
        s.execute("timeline.delete", &json!({"feature": block.to_string()})).unwrap();
        let changed = s.execute("design_notes.update", &json!({"id": id, "text": "gone", "features": [block]})).unwrap();
        assert_eq!(changed["entry"]["about"], json!([block]));
    }

    /// #33142 (review): a text longer than a note keeps is refused, with the limit and its length, and
    /// changes nothing: it is never cut without a word. One of exactly that length is kept whole.
    #[test]
    fn a_design_note_too_long_is_refused_not_cut() {
        use solidcraft_doc::design_notes::{MAX_REQUEST_CHARS, MAX_TEXT_CHARS};
        let mut s = Session::default();
        // (characters, not bytes; the space around a text is not kept and does not count)
        let fits = "é".repeat(MAX_TEXT_CHARS);
        let id = s.execute("design_notes.add", &json!({"text": format!(" {fits}\n")})).unwrap()["entry"]["id"].as_u64().unwrap();
        assert_eq!(s.doc.design_notes.entries[0].text, fits);
        s.execute("design_notes.update", &json!({"id": id, "text": "short"})).unwrap();
        let updated = s.execute("design_notes.update", &json!({"id": id, "text": fits})).unwrap();
        assert_eq!(updated["entry"]["text"], json!(fits));
        let (undo, kept) = (s.undo.len(), s.doc.design_notes.clone());
        let long = "é".repeat(MAX_TEXT_CHARS + 21);
        for (cmd, params) in [("design_notes.add", json!({"text": long})), ("design_notes.update", json!({"id": id, "text": long}))] {
            let refusal = s.execute(cmd, &params).unwrap_err().to_string();
            assert!(refusal.contains("4021 characters") && refusal.contains("at most 4000"), "{cmd}: {refusal}");
        }
        // So is a request, at its own length.
        let asked = "é".repeat(MAX_REQUEST_CHARS + 1);
        for (cmd, params) in
            [("design_notes.add", json!({"text": "why", "request": asked})), ("design_notes.update", json!({"id": id, "request": asked}))]
        {
            let refusal = s.execute(cmd, &params).unwrap_err().to_string();
            assert!(refusal.contains("request has 501 characters") && refusal.contains("at most 500"), "{cmd}: {refusal}");
        }
        assert_eq!((s.undo.len(), &s.doc.design_notes), (undo, &kept), "a refusal changes nothing");
        let whole = "é".repeat(MAX_REQUEST_CHARS);
        let updated = s.execute("design_notes.update", &json!({"id": id, "request": format!(" {whole} ")})).unwrap();
        assert_eq!(updated["entry"]["request"], json!(whole));
        // The message an Assistant turn answers is still shortened: the person typed it for the Assistant.
        s.doc_mut().design_notes.push(DesignNote { request: asked, ..DesignNote::default() });
        let request = &s.doc.design_notes.entries.last().unwrap().request;
        assert!(request.chars().count() == MAX_REQUEST_CHARS && request.ends_with('…'), "{request}");
    }

    /// #33142 (review): after the notes are deleted and the design saved, none of what they held is
    /// left in the file, in any part of it, nor in the recovery copy. The version a save replaces
    /// stays beside the file as its `.bak`, as for any change, until the save after it.
    #[test]
    fn deleted_design_notes_leave_nothing_in_the_saved_file() {
        use crate::recovery::Autosaver;
        let dir = std::env::temp_dir().join(format!("solidcraft-design-notes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (name, inside) in [("part.sc", "document.json"), ("part.json", "file")] {
            let path = dir.join(name);
            let backup = solidcraft_io::backup_path(&path);
            let recovery = dir.join(format!("recovery-{name}"));
            let mut s = Session::default();
            let mut autosave = Autosaver::new(&recovery, std::time::Duration::from_secs(3600)).unwrap();
            let recovered = || -> Vec<std::path::PathBuf> {
                let files = std::fs::read_dir(&recovery).unwrap().map(|e| e.unwrap().path());
                files.filter(|p| p.extension().is_some_and(|x| x == "sc")).collect()
            };
            s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
            s.execute("design_notes.record", &json!({"on": true})).unwrap();
            s.doc_mut().design_notes.push(private_note());
            assert!(autosave.save(&s).unwrap());
            assert_eq!(recovered().len(), 1);
            assert!(!parts_with_the_words(&recovered()[0]).is_empty(), "the recovery copy holds them while the design does");
            s.execute("file.save", &json!({"path": path, "preview": true})).unwrap();
            assert!(parts_with_the_words(&path).iter().any(|p| p == inside), "{name}: the search finds them where they are saved");
            assert!(!s.is_dirty());

            s.execute("design_notes.clear", &json!({})).unwrap();
            assert!(s.is_dirty(), "{name}: there is something to save");
            assert!(autosave.save(&s).unwrap());
            assert_eq!(parts_with_the_words(&recovered()[0]), Vec::<String>::new(), "{name}: the next recovery copy is without them");
            s.execute("file.save", &json!({"path": path, "preview": true})).unwrap();
            assert_eq!(parts_with_the_words(&path), Vec::<String>::new(), "{name}");
            let mut back = Session::default();
            back.execute("doc.open", &json!({"path": path})).unwrap();
            assert_eq!(back.execute("design_notes.list", &json!({})).unwrap(), json!({"on": true, "entries": []}), "{name}");
            let json: serde_json::Value = serde_json::from_str(&back.doc.to_json()).unwrap();
            assert_eq!(json["design_notes"], json!({"record": true}), "{name}: no `entries`");
            assert!(!autosave.save(&s).unwrap() && recovered().is_empty(), "{name}: saved, so no recovery copy is left");
            assert!(!parts_with_the_words(&backup).is_empty(), "{name}: the version before is the .bak");
            s.execute("file.save", &json!({"path": path})).unwrap();
            assert_eq!(parts_with_the_words(&backup), Vec::<String>::new(), "{name}: until the next save");

            // Undone, they are the design's again, and saved again.
            s.execute("edit.undo", &json!({})).unwrap();
            s.execute("file.save", &json!({"path": path})).unwrap();
            assert!(!parts_with_the_words(&path).is_empty(), "{name}");
            autosave.discard();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A session whose design, saved at `path`, holds a private note, as do steps to undo and redo.
    fn saved_with_a_note(path: &std::path::Path) -> Session {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        s.execute("design_notes.record", &json!({"on": true})).unwrap();
        s.doc_mut().design_notes.push(private_note());
        for diameter in [4, 6] {
            s.execute("solid.sphere", &json!({"diameter": diameter, "operation": "new"})).unwrap();
        }
        s.execute("edit.undo", &json!({})).unwrap();
        s.execute("file.save_as", &json!({"path": path})).unwrap();
        s
    }

    /// Whether the design, or a state undo, redo or a checkpoint goes back to, holds [`WORDS`].
    fn session_holds_the_words(s: &Session) -> bool {
        let checkpoints = s.checkpoints.iter().flat_map(|c| std::iter::once(&c.doc).chain(c.undo.iter().chain(&c.redo).map(|step| &step.doc)));
        std::iter::once(&s.doc)
            .chain(s.undo.iter().chain(&s.redo).map(|step| &step.doc))
            .chain(checkpoints)
            .any(|doc| !doc.design_notes.entries.is_empty() || doc.to_json().contains(WORDS))
    }

    /// #33142: `file.save_as` with `design_notes: false` writes a copy without the notes, and only once
    /// it is written takes them out of the open design, which is then the copy, and out of what undo,
    /// redo and checkpoints bring back. The original file keeps them. The same however the save runs:
    /// here, on a copy taken up afterwards (the desktop window) or through a host (the browser).
    #[test]
    fn a_copy_saved_without_the_notes_leaves_them_only_in_the_original() {
        use crate::recovery::Autosaver;
        let dir = std::env::temp_dir().join(format!("solidcraft-copy-notes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for how in ["here", "window", "host"] {
            for ext in ["sc", "json"] {
                let case = format!("{how} {ext}");
                let (original, copy) = (dir.join(format!("{how}.{ext}")), dir.join(format!("{how} copy.{ext}")));
                let mut s = saved_with_a_note(&original);
                let before = std::fs::read(&original).unwrap();
                let checkpoint = s.checkpoint();
                let steps = (s.undo.len(), s.redo.len());
                let params = json!({"path": copy, "preview": true, "design_notes": false});
                match how {
                    "here" => drop(s.execute("file.save_as", &params).unwrap()),
                    "window" => {
                        let mut worker = s.scratch();
                        worker.path.clone_from(&s.path);
                        worker.execute("file.save_as", &params).unwrap();
                        assert!(session_holds_the_words(&s), "{case}: not before the save is taken up");
                        s.adopt_save(&worker);
                    }
                    _ => {
                        let mut worker = s.scratch();
                        worker.path.clone_from(&s.path);
                        let name = s.doc.name.clone();
                        let (_, bytes) = worker.prepare_host_save("file.save_as", &params).unwrap();
                        assert!(session_holds_the_words(&s), "{case}: not before the host has written it");
                        std::fs::write(&copy, bytes).unwrap();
                        s.adopt_host_save(&worker, &name);
                    }
                }
                assert_eq!(parts_with_the_words(&copy), Vec::<String>::new(), "{case}");
                assert_eq!(std::fs::read(&original).unwrap(), before, "{case}: the original is as it was");
                assert!(!parts_with_the_words(&original).is_empty(), "{case}: with its notes");
                assert_eq!(s.path.as_deref(), copy.to_str(), "{case}");
                assert!(!s.is_dirty(), "{case}: nothing to save");
                assert!(!session_holds_the_words(&s), "{case}");
                assert!(s.doc.design_notes.record, "{case}: recording stays as it was");
                assert_eq!((s.undo.len(), s.redo.len()), steps, "{case}: no step is lost");

                // Every state undo and redo reach is without them, and so are its recovery copy and file.
                let recovery = dir.join(format!("recovery {case}"));
                let mut autosave = Autosaver::new(&recovery, std::time::Duration::from_secs(3600)).unwrap();
                s.execute("edit.redo", &json!({})).unwrap();
                assert_eq!(s.doc.features.len(), 3, "{case}: redo still redoes");
                assert!(autosave.save(&s).unwrap(), "{case}");
                let files = std::fs::read_dir(&recovery).unwrap().map(|e| e.unwrap().path());
                let recovered: Vec<_> = files.filter(|p| p.extension().is_some_and(|x| x == "sc")).collect();
                assert_eq!(recovered.len(), 1, "{case}");
                assert_eq!(parts_with_the_words(&recovered[0]), Vec::<String>::new(), "{case}: the recovery copy");
                s.execute("edit.undo", &json!({})).unwrap();
                s.execute("edit.undo", &json!({})).unwrap();
                assert_eq!(s.doc.features.len(), 1, "{case}: undo still undoes");
                s.execute("file.save", &json!({"path": copy})).unwrap();
                assert_eq!(parts_with_the_words(&copy), Vec::<String>::new(), "{case}: undone and saved");
                s.restore_checkpoint(checkpoint).unwrap();
                s.execute("file.save", &json!({"path": copy})).unwrap();
                assert_eq!(parts_with_the_words(&copy), Vec::<String>::new(), "{case}: a checkpoint restored and saved");
                assert_eq!(std::fs::read(&original).unwrap(), before, "{case}");
                autosave.discard();
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #33142: a save without the notes that is refused or fails leaves them and every step as they
    /// were; one without the parameter keeps them; one asked for the design's own file is refused.
    #[test]
    fn a_copy_that_is_not_written_leaves_the_notes_in_the_open_design() {
        let dir = std::env::temp_dir().join(format!("solidcraft-copy-notes-kept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let original = dir.join("part.sc");
        let mut s = saved_with_a_note(&original);
        let docs = |s: &Session| -> Vec<solidcraft_doc::Document> {
            std::iter::once(&s.doc).chain(s.undo.iter().chain(&s.redo).map(|step| &step.doc)).map(|doc| (**doc).clone()).collect()
        };
        let before = docs(&s);
        let not_a_folder = dir.join("notes.txt");
        std::fs::write(&not_a_folder, "a file").unwrap();
        for (path, said) in [
            (dir.join(".").join("part.sc"), "design_notes.clear"),
            (dir.join("missing").join("copy.sc"), "no longer exists"),
            (not_a_folder.join("copy.sc"), "notes.txt"),
        ] {
            let e = s.execute("file.save_as", &json!({"path": path, "design_notes": false})).unwrap_err().to_string();
            assert!(e.contains(said), "{e}");
            assert!(docs(&s) == before, "{e}: the design and its steps are as they were");
            assert!(s.path.as_deref() == original.to_str() && !s.is_dirty(), "{e}");
        }
        // The next plain save is not taken for one without them.
        s.execute("file.save", &json!({})).unwrap();
        assert!(!parts_with_the_words(&original).is_empty());
        s.param_check = crate::schema::ParamCheck::Strict;
        assert!(s.execute("file.save", &json!({"design_notes": false})).is_err(), "only file.save_as takes it");
        s.param_check = crate::schema::ParamCheck::default();
        for command in ["file.save_as", "file.package"] {
            let e = s.execute(command, &json!({"path": dir.join("x.sc"), "design_notes": "no"})).unwrap_err().to_string();
            assert!(e.contains("true or false") && !dir.join("x.sc").exists(), "{command}: {e}");
        }
        let copy = dir.join("with.sc");
        s.execute("file.save_as", &json!({"path": copy})).unwrap();
        assert!(!parts_with_the_words(&copy).is_empty() && session_holds_the_words(&s), "kept unless told otherwise");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #33142: a note added while the copy was being written is in neither file: it stays in the open
    /// design as a change to save, and only the ones the copy left out go. A sketch open during the
    /// save can still be cancelled, without bringing them back.
    #[test]
    fn leaving_the_notes_out_keeps_a_newer_note_and_an_open_sketch() {
        let dir = std::env::temp_dir().join(format!("solidcraft-copy-notes-open-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = saved_with_a_note(&dir.join("part.sc"));
        let mut worker = s.scratch();
        worker.path.clone_from(&s.path);
        worker.execute("file.save_as", &json!({"path": dir.join("copy.sc"), "design_notes": false})).unwrap();
        s.doc_mut().design_notes.push(DesignNote { request: "newer".into(), ..DesignNote::default() });
        let name = s.doc.name.clone();
        s.adopt_host_save(&worker, &name);
        let requests: Vec<_> = s.doc.design_notes.entries.iter().map(|note| note.request.as_str()).collect();
        assert_eq!(requests, ["newer"]);
        assert!(s.is_dirty(), "it is in no file yet");

        let mut s = saved_with_a_note(&dir.join("sketched.sc"));
        let features = s.doc.features.len();
        s.execute("sketch.create", &json!({"plane": "xy"})).unwrap();
        assert!(s.active_sketch.is_some());
        s.execute("file.save_as", &json!({"path": dir.join("sketched copy.sc"), "design_notes": false})).unwrap();
        s.execute("sketch.cancel", &json!({})).unwrap();
        assert!(s.active_sketch.is_none() && s.doc.features.len() == features, "the sketch is gone, as before the save");
        assert!(!session_holds_the_words(&s));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #33142: notes of a newer version this one can't read are kept for the next save. Every file
    /// written without the notes is without those too, and so is the open design once it is that file;
    /// the original keeps them.
    #[test]
    fn notes_kept_unread_stay_out_of_every_file_written_without_the_notes() {
        let dir = std::env::temp_dir().join(format!("solidcraft-copy-notes-newer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut plain = Session::default();
        plain.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let mut file: serde_json::Value = serde_json::from_str(&plain.doc.to_json()).unwrap();
        file["format"] = json!(solidcraft_doc::format::format_string(solidcraft_doc::format::FORMAT + 1));
        file["design_notes"] = json!({"record": true, "entries": [{"id": "later", "request": WORDS}]});
        let original = dir.join("newer.json");
        std::fs::write(&original, file.to_string()).unwrap();
        let open = || {
            let mut s = Session::default();
            s.execute("doc.open", &json!({"path": original})).unwrap();
            assert!(s.doc.design_notes.entries.is_empty() && s.doc.to_json().contains(WORDS), "kept unread");
            s
        };
        let mut s = open();
        for (command, name) in [("file.save_as", "with.sc"), ("file.export", "with.json")] {
            let path = dir.join(name);
            open().execute(command, &json!({"path": path})).unwrap();
            assert!(!parts_with_the_words(&path).is_empty(), "{command}: kept unless told otherwise");
        }
        for (command, name, more) in [
            ("file.package", "sent.sc", json!({"design_notes": false})),
            ("file.package", "bodies.sc", json!({"keep_history": false})),
            ("file.export", "sent.json", json!({"design_notes": false})),
        ] {
            let path = dir.join(name);
            let mut params = json!({"path": path});
            params.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            s.execute(command, &params).unwrap();
            assert_eq!(parts_with_the_words(&path), Vec::<String>::new(), "{command} {name}");
            assert!(s.doc.to_json().contains(WORDS), "{command}: the open design keeps them");
        }
        for taken_up in [false, true] {
            let mut s = open();
            s.execute("solid.sphere", &json!({"diameter": 4, "operation": "new"})).unwrap();
            let path = dir.join(format!("copy {taken_up}.sc"));
            let params = json!({"path": path, "design_notes": false});
            if taken_up {
                let mut worker = s.scratch();
                worker.path.clone_from(&s.path);
                worker.execute("file.save_as", &params).unwrap();
                s.adopt_save(&worker);
            } else {
                s.execute("file.save_as", &params).unwrap();
            }
            assert_eq!(parts_with_the_words(&path), Vec::<String>::new());
            assert!(!s.is_dirty() && !session_holds_the_words(&s), "taken up: {taken_up}");
            s.execute("edit.undo", &json!({})).unwrap();
            assert!(!s.doc.to_json().contains(WORDS));
        }
        s.execute("sketch.create", &json!({"plane": "xy"})).unwrap();
        s.execute("design_notes.clear", &json!({})).unwrap();
        assert!(!s.doc.to_json().contains(WORDS), "Delete Saved Notes deletes them");
        s.execute("sketch.cancel", &json!({})).unwrap();
        assert!(!s.doc.to_json().contains(WORDS), "a sketch cancelled afterwards does not bring them back");
        assert!(!parts_with_the_words(&original).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
