//! Commands about people (#24180 W72): what a welder's certificate says, a name, an identity, a number,
//! stands in no crash journal, log, problem report or audit file, whether the command was accepted,
//! refused or never ended, and whatever the user let the Assistant do. Every place that writes a command
//! down asks here, and holds a placeholder.
//!
//! Named here is what may pass, not what is held back: of the user's weld library, where certificates
//! are, five commands; of a step inside another command, one that names a command that exists. So a new
//! command, a new field or a slip in either is held back until somebody says that it is harmless.
//!
//! Whose a certificate is goes to the app's own Assistant, which the user lets read it, and to nobody else
//! who runs a command ([`told`]): the control channel, the MCP server, the command line and plugins are
//! outside programs. The window reads the library itself and shows it to the user.

use crate::find_command;
use serde_json::Value;
use std::cell::Cell;

/// Stands where the reason of a refusal would.
pub const WITHHELD: &str = "the reason is not written down, for the command is about people";

/// What a caller hears whose parameters cannot be read: a parser's own words quote the value given.
pub const UNREAD: &str = "the parameters are not as engine.describe lists them; what was given is not repeated here, for it is about people";

/// Stands in an answer to an outside program where it would hear about people.
pub const UNTOLD: &str = "not told to outside programs, for it is about people";

thread_local! {
    /// Whether the command that runs on this thread answers the app's own Assistant. Nobody says so of any
    /// other caller, nor of a thread that this one starts: they are outside.
    static TOLD: Cell<bool> = const { Cell::new(false) };
    /// Whether one was told since [`was_told`] was asked last.
    static WAS: Cell<bool> = const { Cell::new(false) };
}

/// Run `run`, whose commands may say whose a certificate is only where `yes`: for the Assistant the user
/// let read it, never for an outside program, and not for a plugin the Assistant runs.
pub fn telling<T>(yes: bool, run: impl FnOnce() -> T) -> T {
    struct Back(bool);
    impl Drop for Back {
        fn drop(&mut self) {
            TOLD.with(|told| told.set(self.0));
        }
    }
    let _back = Back(TOLD.with(|told| told.replace(yes)));
    run()
}

/// Whether the command that runs now may say whose a certificate is ([`telling`]).
pub fn told() -> bool {
    let yes = TOLD.with(|told| told.get());
    if yes {
        WAS.with(|was| was.set(true));
    }
    yes
}

/// Whether a command on this thread was let say whose a certificate is since this was asked last, however it
/// was called: the conversation it answers is one about people from then on.
pub fn was_told() -> bool {
    WAS.with(|was| was.take())
}

/// Where the commands of the user's weld library are.
const LIBRARY: &str = "weld.library.";
/// Those of them that hold nothing about people. An export is none: its file may be named after somebody.
const HARMLESS: [&str; 5] = ["apply", "check", "delete", "list", "set"];
/// How a field about people is called; stems, so that a slip further on in the word is caught too.
const PEOPLE: [&str; 2] = ["welder", "certif"];
/// Parameters nested deeper than this are not looked through, and so held back.
const MAX_DEPTH: usize = 64;

/// Whether `word` (in lower case) is in `text`, in any case.
fn has(text: &str, word: &str) -> bool {
    text.as_bytes().windows(word.len()).any(|at| at.eq_ignore_ascii_case(word.as_bytes()))
}

/// Whether `text` calls anything as a field about people is called.
pub fn names_people(text: &str) -> bool {
    PEOPLE.iter().any(|stem| has(text, stem))
}

/// Whether `text`, a call as the Assistant's chat has it, names a command of the weld library that is not
/// known to be harmless, or the library's own file. A part called "Welder cart" is nothing of the kind.
pub fn reaches(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    let command = |at: usize| {
        let rest = &text[at + LIBRARY.len()..];
        let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '_'))).unwrap_or(rest.len());
        !HARMLESS.contains(&rest[..end].trim_end_matches('.'))
    };
    text.contains("weld-library.json") || text.match_indices(LIBRARY).any(|(at, _)| command(at))
}

/// Whether `text` holds a certificate's identity or number with a value, as JSON has it, also JSON within a
/// text. (A description of the commands names the fields without one.)
pub fn quotes(text: &str) -> bool {
    ["welder_id", "certificate_no"].iter().any(|field| {
        text.match_indices(field).any(|(at, _)| {
            let rest = text[at + field.len()..].trim_start_matches(['\\', '"']).trim_start();
            rest.strip_prefix(':').is_some_and(|value| value.trim_start().trim_start_matches('\\').starts_with('"'))
        })
    })
}

/// Whether the command `id` takes, gives or changes data about people, or is not known not to.
pub fn command(id: &str) -> bool {
    let id = id.trim().to_ascii_lowercase();
    id.strip_prefix(LIBRARY).is_some_and(|rest| !HARMLESS.contains(&rest))
}

/// Whether a call of `id` with `params` may hold such data: also one inside another command, or in a
/// text that is run or read as JSON.
pub fn call(id: &str, params: &Value) -> bool {
    command(id) || holds(params, 0)
}

fn holds(value: &Value, depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return true;
    }
    match value {
        // a part may be called "Welder cart": only a text that has fields counts
        Value::String(text) => has(text, LIBRARY) || (text.contains('{') && names_people(text)),
        Value::Array(all) => all.iter().any(|one| holds(one, depth + 1)),
        Value::Object(fields) => {
            // a step, as the control channel reads one: `command`, else `id`
            let step = fields.get("command").or_else(|| fields.get("id").filter(|_| fields.contains_key("params")));
            step.and_then(Value::as_str).is_some_and(|id| command(id) || find_command(id).is_none())
                || fields.iter().any(|(name, one)| names_people(name) || holds(one, depth + 1))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Whoever adds a command with a certificate in its parameters or its reply finds it held back.
    #[test]
    fn every_command_with_a_certificate_is_held_back() {
        let mut found = 0;
        for spec in crate::cmd::command_specs() {
            let schemas = [spec.contract.map(|contract| contract.input_schema()), spec.output.map(|output| output())];
            if serde_json::to_string(&schemas).unwrap().contains("welder_id") {
                assert!(command(spec.id), "{}", spec.id);
                found += 1;
            }
        }
        // set, delete, list and check
        assert!(found >= 4, "{found}");
    }

    #[test]
    fn nobody_is_told_unless_it_is_said_and_only_so_long() {
        assert!(!told());
        assert!(telling(true, || told() && !telling(false, told) && told()));
        assert!(!telling(true, || std::thread::spawn(told).join().unwrap()), "another thread is outside");
        assert!(std::panic::catch_unwind(|| telling::<()>(true, || panic!("made up"))).is_err() && !told(), "after a panic too");
    }

    #[test]
    fn a_call_about_certificates_is_told_from_one_that_only_sounds_like_it() {
        let own = json!({"welder_id": "W-07"}).to_string();
        for text in [
            r#"{"command":"weld.library.certificate.list","params":{}}"#,
            "WELD.Library.Export",
            "run('weld.library.certifcate.set')",
            "type settings/weld-library.json",
        ] {
            assert!(reaches(text), "{text}");
        }
        for text in ["Welder cart", "a certified part", r#"{"command":"weld.library.list"}"#, "weld.library.check."] {
            assert!(!reaches(text), "{text}");
        }
        // as it is, laid out, and within a text
        for text in [own.clone(), "\"certificate_no\" : \"C-1\"".into(), json!({"text": own}).to_string()] {
            assert!(quotes(&text), "{text}");
        }
        for text in ["[{welder_id?, certificate_no?}]", r#""welder_id": {"type": "string"}, "required": ["welder_id"]"#] {
            assert!(!quotes(text), "{text}");
        }
        was_told();
        assert!(!told() && !was_told() && telling(true, told) && was_told() && !was_told(), "told once, asked once");
    }

    #[test]
    fn only_what_is_known_to_be_harmless_passes() {
        let deep = (0..=MAX_DEPTH).fold(json!(1), |inner, _| json!([inner]));
        for (id, params) in [
            (" WELD.Library.Certificate.Set ", json!({})),
            ("weld.library.export", json!({"path": "C:/shared/Example Welder.json"})),
            ("weld.library.set", json!({"certificat": {"nme": "Example Welder"}})),
            ("plugin.run", json!({"params": {"command": "weld.libary.papers.set", "nme": "Example Welder"}})),
            ("plugin.run", json!({"params": [{"id": "weld.library.papers.set", "params": {"nme": "Example Welder"}}]})),
            ("plugin.run", json!({"params": {"text": "{\"Welder\": \"W-07\"}"}})),
            ("solid.box", deep),
        ] {
            assert!(call(id, &params), "{id} {params}");
        }
        for (id, params) in [
            ("weld.library.set", json!({"procedure": {"number": "WPS-017"}})),
            ("solid.box", json!({"length": 1, "name": "Welder cart"})),
            ("doc.open", json!({"path": "C:/welder/part.sc"})),
            ("select.set", json!({"items": [{"type": "body", "id": "b1"}]})),
            ("timeline.redefine", json!({"feature": "Slab", "command": "solid.extrude", "params": {"distance": 8}})),
        ] {
            assert!(!call(id, &params), "{id} {params}");
        }
    }
}
