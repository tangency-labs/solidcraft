use std::path::PathBuf;

use serde_json::Value;
use solidcraft_derive::json;

use super::{SaveAsParams, SaveParams, SaveResult};
use crate::Session;
use crate::schema::tests::{assert_keys, assert_strict_keeps_todays_errors, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

#[test]
fn schemas_and_the_key_check_agree() {
    let keys = [
        "also_export",
        "cache",
        "cache_level",
        "compression",
        "create_folders",
        "format",
        "linked_bodies",
        "overwrite",
        "path",
        "preview",
        "sign",
        "signing_key",
    ];
    assert_keys(input_schema_for::<SaveParams>(), &keys);
    assert_keys(input_schema_for::<SaveAsParams>(), &keys);
}

#[test]
fn strict_keeps_todays_errors() {
    assert_strict_keeps_todays_errors(&[
        ("file.save", json!({})),
        ("file.save", json!({"path": ""})),
        ("file.save", json!({"path": "  "})),
        ("file.save", json!({"path": null})),
        ("file.save_as", json!({})),
        ("file.save_as", json!({"path": ""})),
        ("file.save_as", json!({"path": "  "})),
        ("file.save_as", json!({"path": 5})),
        ("file.save_as", json!({"path": null})),
        ("file.save_as", json!({"path": ["a.sc"]})),
        ("file.save_as", json!({"path": "x".repeat(4096)})),
        // Words the handler refuses itself, in its own wording (which names `file.save`).
        ("file.save_as", json!({"path": "/tmp/solidcraft-save-schema-never.sc", "format": "xml"})),
        ("file.save_as", json!({"path": "/tmp/solidcraft-save-schema-never.sc", "compression": "max"})),
        ("file.save", json!({"path": "/tmp/solidcraft-save-schema-never.sc", "format": "xml"})),
        ("file.save", json!({"path": "/tmp/solidcraft-save-schema-never.sc", "compression": "max"})),
        ("file.save", json!({"path": "/tmp/solidcraft-save-schema-never.sc", "cache_level": 0})),
        ("file.save", json!({"path": "/tmp/solidcraft-save-schema-never.sc", "cache_level": 10})),
        ("file.save", json!({"path": "/tmp/solidcraft-save-schema-never.sc", "cache_level": 6.5})),
        ("file.save_as", json!({"path": "/tmp/solidcraft-save-schema-never.sc", "cache_level": "smallest"})),
        // A name that opens as another kind of file.
        ("file.save_as", json!({"path": "/tmp/solidcraft-save-schema-never.step"})),
        ("file.save", json!({"path": "/tmp/solidcraft-save-schema-never.stl"})),
    ]);
}

fn parse<T: serde::de::DeserializeOwned>(v: Value) -> Result<T, String> {
    serde_path_to_error::deserialize::<_, T>(&v).map_err(|e| e.to_string())
}

/// The types read each key as the handlers do: `null` is absent, `file.save` takes any text for
/// `path` (blank means the current file) and `file.save_as` takes not-blank text under 4096
/// bytes, with the handler's message for the rest.
#[test]
fn the_types_read_each_key_as_the_handlers_do() {
    let all = json!({"format": "json", "compression": "compact", "cache": false, "create_folders": true, "preview": true, "overwrite": true});
    for key in ["path", "format", "compression", "cache_level", "cache", "create_folders", "preview", "overwrite"] {
        assert!(parse::<SaveParams>(json!({ key: null })).is_ok(), "{key}: null reads as left out");
    }
    assert!(parse::<SaveParams>(json!({})).is_ok());
    assert!(parse::<SaveParams>(json!({"path": ""})).is_ok());
    assert!(parse::<SaveParams>(json!({"path": "a.sc"})).is_ok());
    let mut with_path = all.clone();
    with_path["path"] = json!("a.sc");
    assert!(parse::<SaveParams>(with_path.clone()).is_ok());
    assert!(parse::<SaveAsParams>(with_path).is_ok());
    assert!(parse::<SaveParams>(json!({"path": 5})).is_err());
    assert!(parse::<SaveParams>(json!({"cache": "yes"})).is_err());

    assert!(parse::<SaveAsParams>(json!({})).is_ok(), "a missing path is the handler's to refuse");
    assert!(parse::<SaveAsParams>(json!({"path": "x".repeat(4095)})).is_ok());
    for bad in [json!(""), json!(" \t"), json!(7), json!(null), json!(["a"]), json!("x".repeat(4096))] {
        assert_eq!(parse::<SaveAsParams>(json!({"path": bad})).err().as_deref().map(|e| e.ends_with("`path` is required")), Some(true), "{bad}");
    }
    // The words the handler checks are left to it, in both commands.
    assert!(parse::<SaveAsParams>(json!({"path": "a.sc", "format": "xml", "compression": "max"})).is_ok());
}

#[test]
fn the_schemas_take_what_the_handlers_read() {
    let takes = |schema: schemars::Schema, cases: &[(Value, bool)]| {
        let schema = schema.as_value();
        for (p, takes) in cases {
            assert_eq!(conforms(schema, schema, p), *takes, "{p}");
        }
    };
    takes(
        input_schema_for::<SaveParams>(),
        &[
            (json!({}), true),
            (json!({"path": "a.sc", "format": "container", "compression": "fast", "cache": true, "preview": false, "overwrite": false}), true),
            (json!({"format": "json", "compression": "compact"}), true),
            (json!({"format": "xml"}), false),
            (json!({"compression": "max"}), false),
            (json!({"cache_level": 1}), true),
            (json!({"cache_level": 9}), true),
            (json!({"cache_level": 0}), false),
            (json!({"cache_level": 10}), false),
            (json!({"cache_level": "6"}), false),
            (json!({"cache": 1}), false),
            (json!({"path": 1}), false),
        ],
    );
    takes(
        input_schema_for::<SaveAsParams>(),
        &[
            (json!({"path": "a.sc"}), true),
            (json!({"path": "a.json", "format": "json", "compression": "compact", "cache": false, "preview": true, "overwrite": true}), true),
            (json!({}), false),
            (json!({"path": "a.sc", "format": "xml"}), false),
        ],
    );
}

/// The `path` pattern is the not-blank one (`conforms` doesn't read patterns), with the length cap.
#[test]
fn save_as_path_schema_is_pinned() {
    let schema = input_schema_for::<SaveAsParams>();
    let path = &schema.as_value()["properties"]["path"];
    assert_eq!(path["pattern"], json!(crate::schema::types::not_blank_pattern()));
    assert_eq!(path["maxLength"], json!(4095));
    assert_eq!(schema.as_value()["required"], json!(["path"]));
    assert!(input_schema_for::<SaveParams>().as_value().get("required").is_none());
}

/// A misspelt key is reported by the check, with the key it probably meant.
#[test]
fn the_check_names_what_is_wrong() {
    let issues = |id: &str, p: Value| crate::schema::issues(id, &p).into_iter().map(|i| i.message).collect::<Vec<_>>();
    assert_eq!(issues("file.save", json!({"overwite": true})), ["unknown key `overwite`; did you mean `overwrite`?"]);
    assert_eq!(issues("file.save_as", json!({"path": "a.sc", "cache": "no"})), ["`cache` must be true or false"]);
    assert_eq!(issues("file.save_as", json!({"path": " "})), ["`path` is required"]);
    assert_eq!(issues("file.save", json!({"path": "a.sc", "format": "container"})), Vec::<String>::new());
}

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-save-schema-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
    dir
}

fn matches(id: &str, reply: &Value) {
    let schema = output_schema_for::<SaveResult>();
    let schema = schema.as_value();
    assert!(conforms(schema, schema, reply), "{id}: {reply} doesn't match {schema}");
    assert!(reply.get("param_warnings").is_none(), "{id}: {reply}");
}

/// Every form of both commands, in Warn: no `param_warnings`, and each reply matches the output
/// schema and is what the handler returned before (the keys a plain save has, nothing else).
#[test]
fn save_replies_match_the_output_schema() {
    let dir = folder("replies");
    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    run("solid.box", json!({"length": 10, "width": 20, "height": 5}));
    let design = dir.join("part.sc");
    let first = run("file.save_as", json!({"path": design}));
    assert_eq!(first["path"], json!(design), "{first}");
    assert!(first["bytes"].as_u64().is_some_and(|b| b > 0) && first["name"] == "part", "{first}");
    let mut keys: Vec<_> = first.as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
    keys.sort();
    assert_eq!(keys, ["bytes", "name", "path", "print_faces_left_out"], "{first}");
    matches("file.save_as", &first);
    matches("file.save", &run("file.save", json!({})));
    matches("file.save", &run("file.save", json!({"path": null, "format": null})));
    matches("file.save", &run("file.save", json!({"path": ""})));
    matches("file.save", &run("file.save", json!({"path": design, "compression": "compact", "cache": false, "preview": true, "overwrite": true})));
    matches("file.save", &run("file.save", json!({"path": design, "format": "container", "compression": "fast"})));
    matches("file.save", &run("file.save", json!({"path": design, "cache_level": 9})));
    matches("file.save_as", &run("file.save_as", json!({"path": dir.join("fastest.sc"), "cache_level": 1})));
    let json_file = dir.join("part.json");
    matches("file.save_as", &run("file.save_as", json!({"path": json_file})));
    matches("file.save_as", &run("file.save_as", json!({"path": dir.join("other.sc"), "format": "json", "overwrite": false})));
    matches("file.save", &run("file.save", json!({"path": dir.join("again.sc"), "preview": false, "cache": true})));

    // A misspelt key still runs in Warn, says so, and the reply still matches the schema.
    let warned = run("file.save", json!({"path": design, "overwite": true}));
    let warnings = warned["param_warnings"].as_array().cloned().unwrap_or_default();
    assert_eq!(warnings.len(), 1, "{warned}");
    assert!(warnings[0].as_str().is_some_and(|w| w.contains("overwite") && w.contains("overwrite")), "{warned}");
    let schema = output_schema_for::<SaveResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &warned), "{warned}");
    let warned = run("file.save_as", json!({"path": design, "compresion": "fast"}));
    assert!(warned["param_warnings"].as_array().is_some_and(|w| w.len() == 1), "{warned}");
    // In Strict the same misspelling is refused.
    let mut strict = crate::schema::tests::session_at(ParamCheck::Strict);
    assert!(strict.execute("file.save_as", &json!({"path": design, "overwite": true})).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A file a newer SolidCraft saved keeps its format number: the reply carries it and matches. What
/// could not be kept (`warnings`, `not_kept`) is part of the type, and serializes as the handler
/// has always written it.
#[test]
fn a_newer_files_reply_matches_the_output_schema() {
    let dir = folder("newer");
    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 5}));
    let plain = dir.join("plain.json");
    run(&mut s, "file.save_as", json!({"path": plain}));
    let mut file: Value = serde_json::from_str(&std::fs::read_to_string(&plain).unwrap_or_default()).unwrap_or_default();
    file["format"] = json!(solidcraft_doc::format::format_string(solidcraft_doc::format::FORMAT + 1));
    file["future_section"] = json!({"anything": [1, 2, 3]});
    file["features"][0]["draft_v2"] = json!({"angle": 3.0});
    let newer = dir.join("newer.json");
    std::fs::write(&newer, file.to_string()).unwrap_or_else(|e| panic!("{e}"));
    run(&mut s, "doc.open", json!({"path": newer}));
    let saved = run(&mut s, "file.save", json!({}));
    assert_eq!(saved["kept_format"], file["format"], "{saved}");
    assert!(saved.get("warnings").is_none() && saved.get("not_kept").is_none(), "{saved}");
    matches("file.save", &saved);
    let lost = serde_json::to_value(SaveResult {
        path: "a.sc".into(),
        bytes: 3,
        name: "a".into(),
        kept_format: Some("solidcraft/99".into()),
        cache_not_saved: None,
        preview_not_saved: None,
        warnings: Some(vec!["Not kept: x. The previous file is `a.sc.bak`.".into()]),
        link_warning: None,
        drawings_moved_in: Vec::new(),
        print_faces_left_out: Vec::new(),
        not_kept: Some(vec!["x".into()]),
        param_warnings: Vec::new(),
        signature: None,
        also_exported: None,
    })
    .unwrap_or_default();
    assert_eq!(
        lost,
        json!({"path": "a.sc", "bytes": 3, "name": "a", "kept_format": "solidcraft/99", "warnings": ["Not kept: x. The previous file is `a.sc.bak`."], "print_faces_left_out": [], "not_kept": ["x"]})
    );
    matches("file.save", &lost);
    let _ = std::fs::remove_dir_all(&dir);
}

/// What a save could not keep names the version it replaced only when there is one: the first save
/// to a new file makes no backup (#39399).
#[test]
fn a_reply_names_the_previous_file_only_when_the_save_kept_one() {
    let dir = folder("named-backup");
    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 5}));
    let mut file: Value = serde_json::from_str(&s.doc.to_json()).unwrap_or_default();
    file["format"] = json!(solidcraft_doc::format::format_string(solidcraft_doc::format::FORMAT + 1));
    let unread = json!({"name": "future", "expression": {"kind": "table"}});
    match file["params"].as_array_mut() {
        Some(params) => params.push(unread),
        None => file["params"] = json!([unread]),
    }
    let newer = dir.join("newer.json");
    std::fs::write(&newer, file.to_string()).unwrap_or_else(|e| panic!("{e}"));
    run(&mut s, "doc.open", json!({"path": newer}));
    // A parameter made here takes the unread one's name, so no save can keep that one.
    run(&mut s, "parameters.add", json!({"name": "future", "expression": "5"}));
    let copy = dir.join("copy.json");
    let backup = solidcraft_io::backup_path(&copy);
    let first = run(&mut s, "file.save_as", json!({"path": copy}));
    assert!(first["warnings"].to_string().contains("Not kept: "), "{first}");
    assert!(!backup.exists() && !first["warnings"].to_string().contains("The previous file"), "{first}");
    let second = run(&mut s, "file.save", json!({}));
    assert!(backup.is_file(), "{second}");
    let named = format!("The previous file is `{}`.", backup.display());
    assert!(second["warnings"].as_array().is_some_and(|w| w.iter().any(|w| w.as_str().is_some_and(|w| w.ends_with(&named)))), "{second}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Save As of a design with a drawing file: the reply names the drawing the new file holds, and
/// matches the output schema. The drawing file still draws the original (#39388).
#[test]
fn a_save_as_with_a_drawing_file_matches_the_output_schema() {
    let dir = folder("save-as-drawing-file");
    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    run("solid.box", json!({"length": 10, "width": 20, "height": 5}));
    run("file.save_as", json!({"path": dir.join("part.scprt")}));
    run("drawing.create", json!({"name": "Sheet"}));
    let drawing = dir.join("part.scdwg");
    run("drawing.save_file", json!({"path": drawing}));
    let kept = run("file.save", json!({}));
    assert!(kept.get("drawings_moved_in").is_none(), "{kept}");
    let before = std::fs::read(&drawing).unwrap_or_else(|e| panic!("{e}"));
    let saved = run("file.save_as", json!({"path": dir.join("copy.scprt")}));
    assert_eq!(saved["drawings_moved_in"], json!(["Sheet"]), "{saved}");
    matches("file.save_as", &saved);
    assert!(std::fs::read(&drawing).unwrap_or_else(|e| panic!("{e}")) == before, "the drawing file is as it was");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Save As to a new file whose link check stops at its limit: the reply names it in
/// `link_warning` and matches the output schema.
#[test]
fn an_incomplete_link_check_reply_matches_the_output_schema() {
    let dir = folder("save-link-limit-schema");
    let source = dir.join("assembly.sc");
    let mut assembly = solidcraft_doc::Document::new("Assembly");
    assembly.links =
        (1..=65_537).map(|id| (id, solidcraft_doc::DesignLink { path: "Missing.sc".into(), feature: 1, ..Default::default() })).collect();
    std::fs::write(&source, solidcraft_io::write_design(&assembly).unwrap()).unwrap();
    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    s.execute("doc.open", &json!({"path": source})).unwrap();
    let saved = s.execute("file.save_as", &json!({"path": dir.join("copy.sc")})).unwrap();
    assert!(saved["link_warning"].is_string(), "{saved}");
    matches("file.save_as", &saved);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A script or agent never produces a signature, but its save is not refused for asking: the file
/// is written unsigned and the warning says signing is only available from the app's Save (#18686).
#[test]
fn a_script_or_agent_cannot_sign_a_save() {
    let mut s = crate::session();
    s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
    let path = std::env::temp_dir().join(format!("solidcraft-script-sign-{}.sc", std::process::id()));
    let saved = s.execute("file.save", &json!({"path": path, "sign": true})).expect("the save is written, unsigned");
    assert!(path.exists(), "the file is written");
    assert!(saved.get("signature").is_none_or(serde_json::Value::is_null), "no signature: {saved}");
    assert!(solidcraft_io::read_design_provenance_chain(&std::fs::read(&path).unwrap()).is_none_or(|chain| chain.records.is_empty()));
    let warning = saved["warnings"][0].as_str().unwrap_or_default();
    assert!(warning.contains("only available from the app's Save"), "{saved}");
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(path.with_extension("sc.bak"));
}

/// `cache_level` sets how hard that save compresses the saved model, and nothing else: the
/// design and its saved model read back the same at every level, a higher level is no larger,
/// the reply has the keys of a plain save (nothing said about compression), and the next save
/// without it is at the default again. A number outside 1 to 9 is refused before anything is
/// written (#19988).
#[test]
fn cache_level_sets_how_hard_one_save_compresses_the_saved_model() {
    let dir = folder("cache-level");
    let mut s = crate::session();
    for i in 0..12 {
        s.execute("solid.box", &json!({"length": 10 + i, "width": 20, "height": 5, "corner": [40 * i, 0, 0], "operation": "new"}))
            .unwrap_or_else(|e| panic!("{e}"));
    }
    let saved_model = |s: &Session, path: &PathBuf| {
        let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{e}"));
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes.as_slice())).unwrap_or_else(|e| panic!("{e}"));
        let size = zip.by_name("cache/bodies.bin").unwrap_or_else(|e| panic!("{e}")).compressed_size();
        assert_eq!(solidcraft_io::read_design(&bytes).unwrap_or_else(|e| panic!("{e}")), *s.doc);
        assert!(solidcraft_io::read_design_geometry(&bytes).is_some(), "{}", path.display());
        size
    };
    let mut sizes = Vec::new();
    for level in [1, 6, 9] {
        let path = dir.join(format!("level-{level}.sc"));
        let reply = s.execute("file.save_as", &json!({"path": path, "cache_level": level})).unwrap_or_else(|e| panic!("{e}"));
        let mut keys: Vec<_> = reply.as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
        keys.sort();
        assert_eq!(keys, ["bytes", "name", "path", "print_faces_left_out"], "{reply}");
        sizes.push(saved_model(&s, &path));
    }
    assert!(sizes[0] > sizes[1] && sizes[1] >= sizes[2], "{sizes:?}");
    let plain = dir.join("plain.sc");
    s.execute("file.save_as", &json!({"path": plain})).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(saved_model(&s, &plain), sizes[1], "a save without a level is at the default, 6");
    let refused = dir.join("refused.sc");
    for level in [json!(0), json!(10), json!(-1), json!(6.5), json!("9"), json!(true)] {
        for command in ["file.save", "file.save_as"] {
            let error = s.execute(command, &json!({"path": refused, "cache_level": level})).err().map(|e| e.to_string()).unwrap_or_default();
            assert!(error.contains("`cache_level` must be a whole number from 1 to 9"), "{command} {level}: {error}");
        }
    }
    assert!(!refused.exists());
}
