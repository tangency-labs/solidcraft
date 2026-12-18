//! Typed contracts for the design notes commands (#33142).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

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
}
