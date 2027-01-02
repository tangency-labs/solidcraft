use serde_json::Value;
use solidcraft_derive::json;

use super::{NewDesignParams, NewDesignResult};
use crate::schema::tests::{assert_keys, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(input_schema_for::<NewDesignParams>(), &["background", "name", "new_tab"]);
    let issues = |p: Value| crate::schema::issues("file.new", &p).into_iter().map(|i| i.message).collect::<Vec<_>>();
    assert!(issues(json!({})).is_empty());
    assert!(issues(json!({"name": "Gearbox"})).is_empty());
    assert!(issues(json!({"name": "Gearbox", "new_tab": true})).is_empty());
    assert_eq!(issues(json!({"nmae": "Gearbox"})).len(), 1);
    assert_eq!(issues(json!({"new_tab": "yes"})).len(), 1);
}

/// `new_tab` needs design tabs, which only the desktop window has: where there is one design, it
/// is refused rather than quietly replacing the design the caller meant to keep. Left out or
/// false, the reply names the design that took the place of the one before.
#[test]
fn new_tab_is_refused_where_there_are_no_tabs() {
    let mut s = crate::session();
    s.execute("solid.box", &json!({"length": 2, "width": 2, "height": 2})).unwrap();
    let before = (s.document_id.clone(), s.doc.features.len());
    let refused = s.execute("file.new", &json!({"name": "Sheet 2", "new_tab": true})).unwrap_err().to_string();
    assert!(refused.contains("new_tab") && refused.contains("desktop window"), "{refused}");
    assert_eq!((s.document_id.clone(), s.doc.features.len()), before, "a refused call changes nothing");
    s.mark_saved();
    for p in [json!({"new_tab": false}), json!({"name": "Sheet 2", "new_tab": null}), json!({"name": "Sheet 2"})] {
        let reply = s.execute("file.new", &p).unwrap_or_else(|e| panic!("{p}: {e}"));
        assert_eq!(reply, json!({"name": p["name"].as_str().unwrap_or("Untitled"), "document_id": s.document_id}), "{p}");
        assert_ne!(s.document_id, before.0, "{p}: another design");
    }
}

/// `file.new` has no call the handler refuses, so strict has no error of today's to keep: every
/// call that works with the check off still works in strict, with the same reply. A `name` that
/// is not text is the one call strict now refuses, which the handler read as left out.
#[test]
fn strict_keeps_todays_replies() {
    let reply = |level: ParamCheck, p: &Value| {
        let mut s = crate::schema::tests::session_at(level);
        // Each session has ids of its own: checked here, left out of what is compared.
        s.execute("file.new", p).map_err(|e| e.to_string()).map(|mut reply| {
            assert_eq!(reply.as_object_mut().unwrap().remove("document_id"), Some(json!(s.document_id)), "{p}");
            reply
        })
    };
    for p in [
        json!({}),
        json!(null),
        json!({"name": null}),
        json!({"name": "Gearbox lid"}),
        json!({"name": ""}),
        json!({"name": "  "}),
        json!({"name": "Untitled"}),
    ] {
        let off = reply(ParamCheck::Off, &p);
        assert!(off.is_ok(), "{p}");
        assert_eq!(reply(ParamCheck::Strict, &p), off, "{p}");
    }
    assert_eq!(reply(ParamCheck::Off, &json!({"name": 5})), Ok(json!({"name": "Untitled"})));
    assert!(reply(ParamCheck::Strict, &json!({"name": 5})).is_err());
}

/// The type reads `name` as the handler does: text, or `null` and absent as left out.
#[test]
fn the_types_read_each_key_as_the_handler_does() {
    let read = |p: Value| serde_json::from_value::<NewDesignParams>(p).map(|p| p.name);
    assert_eq!(read(json!({})).ok(), Some(None));
    assert_eq!(read(json!({"name": null})).ok(), Some(None));
    assert_eq!(read(json!({"name": "Lid"})).ok(), Some(Some("Lid".to_string())));
    assert_eq!(read(json!({"name": ""})).ok(), Some(Some(String::new())));
    assert!(read(json!({"name": 5})).is_err());
}

#[test]
fn the_schema_takes_what_the_handler_reads() {
    let schema = input_schema_for::<NewDesignParams>();
    let schema = schema.as_value();
    for (p, takes) in [(json!({}), true), (json!({"name": "Lid"}), true), (json!({"name": 5}), false), (json!({"title": "x"}), false)] {
        assert_eq!(conforms(schema, schema, &p), takes, "{p}");
    }
}

/// Real calls in Warn reply as before, with no warnings, and match the output schema.
#[test]
fn replies_match_the_output_schema() {
    let schema = output_schema_for::<NewDesignResult>();
    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    for (p, name) in [
        (json!({}), "Untitled"),
        (json!({"name": null}), "Untitled"),
        (json!({"name": "Gearbox lid"}), "Gearbox lid"),
        (json!({"name": ""}), ""),
        (json!({"name": "Untitled"}), "Untitled"),
    ] {
        let reply = s.execute("file.new", &p).unwrap_or_else(|e| panic!("{p}: {e}"));
        assert_eq!(reply, json!({"name": name, "document_id": s.document_id}), "{p}");
        assert!(reply.get("param_warnings").is_none(), "{p}: {reply}");
        assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{p}: {reply}");
    }
    assert_eq!(s.doc.name, "Untitled");
}

/// One design and no tabs: a new design takes the place of unsaved work, and the reply says so.
#[test]
fn a_design_replaced_with_unsaved_changes_is_said() {
    let schema = output_schema_for::<NewDesignResult>();
    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    s.execute("solid.box", &json!({"length": 1, "width": 1, "height": 1})).unwrap();
    let reply = s.execute("file.new", &json!({})).unwrap();
    assert!(reply["warning"].as_str().is_some_and(|w| w.contains("unsaved changes")), "{reply}");
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    let reply = s.execute("file.new", &json!({})).unwrap();
    assert!(reply.get("warning").is_none(), "nothing was lost: {reply}");
}

/// A misspelt key still runs in Warn, says so, and the reply still matches.
#[test]
fn a_misspelt_key_is_reported_in_warn() {
    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    let reply = s.execute("file.new", &json!({"nmae": "Lid"})).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(reply["name"], "Untitled", "{reply}");
    assert!(reply["param_warnings"].as_array().is_some_and(|w| w.len() == 1), "{reply}");
    let schema = output_schema_for::<NewDesignResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
}

/// The same of a design recovered in its place: `warning`, beside the links' own `warnings`.
#[test]
fn a_design_replaced_by_a_recovered_one_is_said() {
    let dir = std::env::temp_dir().join(format!("solidcraft-recover-warning-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    s.execute("solid.box", &json!({"length": 1, "width": 1, "height": 1})).unwrap();
    let mut saver = crate::recovery::Autosaver::new(&dir, std::time::Duration::ZERO).unwrap();
    assert!(saver.save(&s).unwrap());
    drop(saver);
    let params = json!({"dir": dir, "id": crate::recovery::orphans(&dir)[0].id});
    let reply = s.execute("doc.recover", &params).unwrap();
    assert!(reply["warning"].as_str().is_some_and(|w| w.contains("unsaved changes")), "{reply}");
    let mut empty = crate::schema::tests::session_at(ParamCheck::Warn);
    let reply = empty.execute("doc.recover", &params).unwrap();
    assert!(reply.get("warning").is_none(), "nothing was lost: {reply}");
    std::fs::remove_dir_all(&dir).unwrap();
}
