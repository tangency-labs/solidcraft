//! What a STEP file states about how it or its parts may be handled, said once after the file is
//! opened or inserted: a security class with a name or a purpose, and that the file is signed. The
//! message quotes the file and stands above the others about it. It never says that something is
//! allowed or forbidden. Classes without a name and a purpose, which many older files give every
//! part, are only in Messages, as are the texts and names the message cuts short.

use serde_json::Value;
use solidcraft_engine::cmd::handling::{TARGETS, TEXT_CHARS, quote};
use solidcraft_engine::schema::insert_step::{HandlingRule, HandlingTarget, SkippedSections};
use solidcraft_ui_text::Locale;

use crate::SolveApp;

/// How many security classes the message names.
const CLASSES: usize = 3;

/// Say what `reply`, of an opened or inserted file, holds in `handling` and `skipped_sections`.
/// `joins`: the status line is about this file already, and keeps its text, its error and what it
/// offers behind the message. A security class stays there until it is dismissed.
pub(crate) fn say(app: &mut SolveApp, reply: &Value, joins: bool) {
    let language = Locale::for_language(&app.preferences.language);
    let rules: Vec<HandlingRule> = reply.get("handling").and_then(|rules| serde_json::from_value(rules.clone()).ok()).unwrap_or_default();
    let sections: Option<SkippedSections> = reply.get("skipped_sections").and_then(|s| serde_json::from_value(s.clone()).ok());
    let (bare, named): (Vec<_>, Vec<_>) = rules.iter().filter(|rule| rule.kind == "security_class").partition(|rule| rule.bare);
    let signatures = rules.iter().find(|rule| rule.kind == "signature").and_then(|rule| rule.count).unwrap_or(0);

    let short: Vec<String> = named.iter().take(CLASSES).map(|class| class_line(language, class, TARGETS, TEXT_CHARS)).collect();
    let whole: Vec<String> = named.iter().map(|class| class_line(language, class, usize::MAX, usize::MAX)).collect();
    let mut message = match named.len() - short.len() {
        _ if named.is_empty() => String::new(),
        0 => tr!(language, "handling.stated", rules = &short.join("; ")),
        more => tr!(language, "handling.stated_more", rules = &short.join("; "), count = &more.to_string()),
    };
    if signatures > 0 {
        if !message.is_empty() {
            message.push(' ');
        }
        message.push_str(&match signatures {
            1 => tr!(language, "handling.signature_one").to_string(),
            n => tr!(language, "handling.signatures", count = &n.to_string()),
        });
    }

    let mut details = Vec::new();
    if let Some(sections) = sections {
        let named = [("ANCHOR", sections.anchor), ("REFERENCE", sections.reference)];
        let named: Vec<String> = named.iter().filter(|(_, n)| *n > 0).map(|(name, n)| format!("{name} ({n})")).collect();
        details.push(tr!(language, "handling.sections", sections = &named.join(", ")));
    }
    details.extend(bare.iter().map(|class| tr!(language, "handling.bare", class = &class_line(language, class, usize::MAX, usize::MAX))));
    // What the message leaves out is there in full.
    details.extend(whole.into_iter().enumerate().filter(|(i, line)| short.get(*i) != Some(line)).map(|(_, line)| line));
    for line in details {
        app.messages.push(&line, false, crate::now_ms());
    }
    if message.is_empty() {
        return;
    }
    match app.status.as_mut().filter(|_| joins) {
        Some((text, ..)) => {
            *text = format!("{message} · {text}");
            app.messages.push(&message, false, crate::now_ms());
        }
        None => app.set_localized_status(message, false),
    }
    if !named.is_empty() {
        app.status_sticky_at = app.status.as_ref().map(|(_, at, _)| *at);
    }
}

/// A security class with at most `targets` of the things it is given to, each text cut at `chars`
/// characters.
fn class_line(language: Locale, class: &HandlingRule, targets: usize, chars: usize) -> String {
    let text = |text: &Option<String>| quote(text.as_deref().unwrap_or_default(), chars);
    let (level, name, purpose) = (text(&class.level), text(&class.name), text(&class.purpose));
    let line = match (name.is_empty(), purpose.is_empty()) {
        (true, true) => tr!(language, "handling.class", level = &level),
        (false, true) => tr!(language, "handling.class_name", level = &level, name = &name),
        (true, false) => tr!(language, "handling.class_purpose", level = &level, purpose = &purpose),
        (false, false) => tr!(language, "handling.class_name_purpose", level = &level, name = &name, purpose = &purpose),
    };
    if class.targets.is_empty() {
        return tr!(language, "handling.class_unnamed", class = &line);
    }
    let items: Vec<String> = class.targets.iter().take(targets).map(|target| target_text(language, target, chars)).collect();
    let more = class.targets.len() - items.len() + class.more_targets.unwrap_or(0);
    let items = items.join(", ");
    if more > 0 {
        tr!(language, "handling.class_for_more", class = &line, items = &items, count = &more.to_string())
    } else {
        tr!(language, "handling.class_for", class = &line, items = &items)
    }
}

fn target_text(language: Locale, target: &HandlingTarget, chars: usize) -> String {
    let name = quote(&target.name, chars);
    let revision = target.revision.as_deref().map(|revision| quote(revision, chars));
    let some = target.kind == "placement";
    let count = target.placements.filter(|n| *n > 1 && !some).map(|n| n.to_string());
    let named = match (&revision, &count) {
        (None, None) => name,
        (Some(revision), None) => tr!(language, "handling.item_revision", name = &name, revision = revision),
        (None, Some(count)) => tr!(language, "handling.item_placements", name = &name, count = count),
        (Some(revision), Some(count)) => {
            tr!(language, "handling.item_revision_placements", name = &name, revision = revision, count = count)
        }
    };
    match target.placements.filter(|_| some) {
        Some(n) => tr!(language, "handling.some_placements", name = &named, count = &n.to_string()),
        None => named,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn app() -> SolveApp {
        SolveApp::new(solidcraft_engine::Session::default(), Default::default())
    }

    fn messages(app: &SolveApp) -> Vec<String> {
        app.messages.iter().rev().map(|m| m.text.clone()).collect()
    }

    fn class(level: &str, purpose: &str, targets: Value) -> Value {
        let mut class = json!({"kind": "security_class", "text": "", "level": level, "targets": targets});
        class[if purpose.is_empty() { "bare" } else { "purpose" }] = if purpose.is_empty() { json!(true) } else { json!(purpose) };
        class
    }

    /// The message names the class, the part, its version and its placements, first on the status
    /// line and in Messages, and stays there. The text about the file, its error and Undo are kept.
    #[test]
    fn a_security_class_is_said_first_and_stays() {
        let mut app = app();
        app.set_status("1 body could not be read", true);
        app.status_undo = true;
        let bracket =
            json!([{"kind": "part", "name": "Bracket", "revision": "C", "placements": 10}, {"kind": "placement", "name": "Pin", "placements": 2}]);
        say(&mut app, &json!({"handling": [class("confidential", "export controlled", bracket)]}), true);
        let said = "This file states handling rules: security class \"confidential\", purpose \"export controlled\", for \
                    Bracket (revision C, placements: 10), some placements of Pin (2).";
        let status = app.status.clone().unwrap();
        assert_eq!((status.0, status.2), (format!("{said} · 1 body could not be read"), true));
        assert_eq!((app.status_sticky_at, app.status_undo), (Some(status.1), true));
        assert_eq!(messages(&app), [said, "1 body could not be read"]);
    }

    /// The class every part of an older file has says nothing: no message, and Messages lists it.
    /// So do the sections passed over.
    #[test]
    fn a_bare_class_is_only_in_messages() {
        let mut app = app();
        app.set_status("Opened part", false);
        let part = json!([{"kind": "part", "name": "Part", "placements": 1}]);
        say(&mut app, &json!({"handling": [class("confidential", "", part)], "skipped_sections": {"anchor": 1, "reference": 0}}), true);
        assert_eq!(app.status.as_ref().map(|s| s.0.as_str()), Some("Opened part"));
        assert_eq!(app.status_sticky_at, None);
        assert_eq!(
            messages(&app),
            [
                "The file gives a security class without a name or a purpose: security class \"confidential\", for Part.",
                "SolidCraft doesn't read these sections of the file: ANCHOR (1).",
                "Opened part"
            ]
        );
    }

    /// A signature alone is said and fades. A file that states nothing changes nothing.
    #[test]
    fn signatures_are_said_as_not_checked() {
        let mut app = app();
        say(&mut app, &json!({"path": "a.step"}), true);
        assert!(app.status.is_none() && messages(&app).is_empty());
        say(&mut app, &json!({"handling": [{"kind": "signature", "text": "", "count": 1}]}), false);
        say(&mut app, &json!({"handling": [{"kind": "signature", "text": "", "count": 2}]}), false);
        assert_eq!(
            messages(&app),
            ["The file has 2 signatures. SolidCraft didn't check them.", "The file has 1 signature. SolidCraft didn't check it."]
        );
        assert_eq!(app.status_sticky_at, None);
    }

    /// 10,000 characters, five parts and five classes: the message is cut and says so, and Messages
    /// has the rest.
    #[test]
    fn long_texts_and_lists_are_cut_in_the_message() {
        let mut app = app();
        let parts: Vec<Value> = (1..=5).map(|k| json!({"kind": "part", "name": format!("Part {k}"), "placements": 1})).collect();
        let mut rules = vec![class("secret", &"x".repeat(10_000), json!(parts))];
        rules.extend((2..=5).map(|k| class("secret", &format!("rule {k}"), json!([]))));
        say(&mut app, &json!({"handling": rules}), false);
        let said = app.status.as_ref().map(|s| s.0.clone()).unwrap();
        assert!(said.chars().count() < 500, "{said}");
        assert!(said.contains(&format!("purpose \"{}…\", for Part 1, Part 2, Part 3 and 2 more; ", "x".repeat(100))), "{said}");
        assert!(said.ends_with("purpose \"rule 3\", for no part the file names, and 2 more in Messages."), "{said}");
        let messages = messages(&app);
        assert_eq!((messages.len(), &messages[0]), (4, &said));
        assert!(messages[1].contains("rule 5") && messages[2].contains("rule 4") && messages[3].contains(&"x".repeat(3_000)));
    }

    /// Opening a file: the message is above the one about the opened design.
    #[test]
    fn an_opened_file_says_its_handling() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let path = h.dir.join("bracket.step");
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Bracket"})).unwrap();
        h.app.run("file.export", json!({"path": path})).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let (head, tail) = text.rsplit_once("ENDSEC;").unwrap();
        let class = "#90001=SECURITY_CLASSIFICATION_LEVEL('confidential');\n#90002=SECURITY_CLASSIFICATION('','export controlled',#90001);\n";
        std::fs::write(&path, format!("{head}{class}ENDSEC;{tail}")).unwrap();
        // As after the import options, which a STEP file asks for first.
        h.app.open_path_async_with_options(&path.to_string_lossy(), json!({}));
        h.settle();
        let said = "This file states handling rules: security class \"confidential\", purpose \"export controlled\", for no part the file names.";
        assert_eq!(messages(&h.app)[0], said);
        assert!(h.app.status.as_ref().is_some_and(|s| s.0.starts_with(&format!("{said} · "))), "{:?}", h.app.status);
        assert!(h.app.status_sticky_at.is_some());
    }
}
