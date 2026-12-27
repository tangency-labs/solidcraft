//! What a STEP file states about how it or its parts may be handled, said once after the file is
//! opened or inserted: a security class with a name or a purpose, and that the file is signed. The
//! message quotes the file and stands above the others about it. It never says that something is
//! allowed or forbidden. Classes without a name and a purpose, which many older files give every
//! part, are only in Messages, as are the texts and names the message cuts short.
//!
//! [`say`] is where every open and insert says it: the file loader's, one run as a command (a
//! script's, the browser's) and one behind the design shown.

use serde_json::Value;
use solidcraft_engine::cmd::handling::{TARGETS, TEXT_CHARS, quote};
use solidcraft_engine::schema::insert_step::{HandlingRule, HandlingTarget, SkippedSections};
use solidcraft_ui_text::Locale;

use crate::SolveApp;

/// How much of the security classes the message tells: how many of them, how many of the things
/// each is on, and how many characters of a text.
#[derive(Clone, Copy)]
struct Form {
    classes: usize,
    targets: usize,
    chars: usize,
}

/// The message takes the first of these that keeps it within [`MESSAGE_WIDTH`], else the last: one
/// taller than the window is not drawn at all, and what stands behind it with it.
const FORMS: [Form; 4] = [
    Form { classes: 3, targets: TARGETS, chars: TEXT_CHARS },
    Form { classes: 3, targets: TARGETS, chars: 40 },
    Form { classes: 3, targets: 1, chars: 40 },
    Form { classes: 1, targets: 1, chars: 20 },
];
/// In characters of Latin text ([`width`]): about twelve lines in the narrowest place it is drawn.
const MESSAGE_WIDTH: usize = 450;
/// How many characters of what is said about the file already stay behind the message. Messages has
/// it whole.
const BEHIND_CHARS: usize = 160;
/// A security class with all the reply has of it.
const WHOLE: Form = Form { classes: usize::MAX, targets: usize::MAX, chars: usize::MAX };
/// How many entries of Messages the details of one file may take, of the
/// [`crate::messages::KEEP`] it holds, and how many characters of a text go in one: a little under
/// what an entry holds, for its number.
const ENTRIES: usize = 50;
const ENTRY_CHARS: usize = crate::messages::MAX_CHARS - 20;

/// Say what `reply`, of an opened or inserted file, holds in `handling` and `skipped_sections`.
/// `joins`: the status line is about this file already, and keeps its text, its error and what it
/// offers behind the message. A security class stays there until it is dismissed.
pub(crate) fn say(app: &mut SolveApp, reply: &Value, joins: bool) {
    let language = Locale::for_language(&app.preferences.language);
    let rules = rules(reply);
    let form = form(language, &rules);
    let mut details: Vec<String> = Vec::new();
    // What the message leaves out is there in full, in the order of the file.
    let named = rules.iter().filter(|rule| is_class(rule) && !rule.bare).enumerate();
    let cut = named.map(|(i, class)| (i, class, class_line(language, class, WHOLE)));
    let cut = cut.filter(|(i, class, whole)| *i >= form.classes || *whole != class_line(language, class, form));
    details.extend(cut.flat_map(|(.., whole)| entries(&whole)));
    let bare = rules.iter().filter(|rule| is_class(rule) && rule.bare);
    details.extend(bare.flat_map(|class| entries(&tr!(language, "handling.bare", class = &class_line(language, class, WHOLE)))));
    if details.len() > ENTRIES {
        details.truncate(ENTRIES);
        details.push(tr!(language, "handling.messages_part").to_string());
    }
    if let Some(sections) = reply.get("skipped_sections").and_then(|s| serde_json::from_value::<SkippedSections>(s.clone()).ok()) {
        let named = [("ANCHOR", sections.anchor), ("REFERENCE", sections.reference)];
        let named: Vec<String> = named.iter().filter(|(_, n)| *n > 0).map(|(name, n)| format!("{name} ({n})")).collect();
        details.push(tr!(language, "handling.sections", sections = &named.join(", ")));
    }
    // Messages shows the last one first.
    for line in details.iter().rev() {
        app.messages.push(line, false, crate::now_ms());
    }
    let Some((message, stays)) = message(language, &rules, form) else { return };
    if joins && app.status.is_some() {
        app.messages.push(&message, false, crate::now_ms());
        put_in_front(app, &message, stays);
    } else {
        app.set_localized_status(message.clone(), false);
        put_in_front(app, &message, stays);
    }
}

/// After [`say`] and more messages about the same file: its message stands above them again, and
/// Messages does not get it a second time.
pub(crate) fn keep_in_front(app: &mut SolveApp, reply: &Value) {
    let (language, rules) = (Locale::for_language(&app.preferences.language), rules(reply));
    if let Some((message, stays)) = message(language, &rules, form(language, &rules)) {
        put_in_front(app, &message, stays);
    }
}

fn put_in_front(app: &mut SolveApp, message: &str, stays: bool) {
    let Some((text, at, _)) = app.status.as_mut() else { return };
    if !text.starts_with(message) {
        let behind = if text.chars().count() > BEHIND_CHARS { quote(text, BEHIND_CHARS) } else { std::mem::take(text) };
        *text = format!("{message} · {behind}");
    }
    if stays {
        app.status_sticky_at = Some(*at);
    }
}

fn rules(reply: &Value) -> Vec<HandlingRule> {
    reply.get("handling").and_then(|rules| serde_json::from_value(rules.clone()).ok()).unwrap_or_default()
}

fn is_class(rule: &HandlingRule) -> bool {
    rule.kind == "security_class"
}

/// How much the message tells of `rules`.
fn form(language: Locale, rules: &[HandlingRule]) -> Form {
    let fits = |form: &Form| message(language, rules, *form).is_none_or(|(text, _)| width(&text) <= MESSAGE_WIDTH);
    let [.., last] = FORMS;
    FORMS.into_iter().find(fits).unwrap_or(last)
}

/// About how wide `text` is, in characters of Latin text: those of East Asian scripts are twice as
/// wide.
fn width(text: &str) -> usize {
    text.chars().map(|c| if c >= '\u{2e80}' { 2 } else { 1 }).sum()
}

/// The message for the status line, and whether it stays until it is dismissed: it does when it
/// names a security class. `None` when the file states nothing to say there.
fn message(language: Locale, rules: &[HandlingRule], form: Form) -> Option<(String, bool)> {
    let count = |kind: &str| rules.iter().find(|rule| rule.kind == kind).and_then(|rule| rule.count).unwrap_or(0);
    let named: Vec<&HandlingRule> = rules.iter().filter(|rule| is_class(rule) && !rule.bare).collect();
    let short: Vec<String> = named.iter().take(form.classes).map(|class| class_line(language, class, form)).collect();
    let mut said: Vec<String> = Vec::new();
    match named.len() - short.len() {
        _ if named.is_empty() => {}
        0 => said.push(tr!(language, "handling.stated", rules = &short.join("; "))),
        more => said.push(tr!(language, "handling.stated_more", rules = &short.join("; "), count = &more.to_string())),
    }
    let left_out = count("more_security_classes");
    if left_out > 0 {
        said.push(tr!(language, "handling.classes_left_out", count = &left_out.to_string()));
    }
    match count("signature") {
        0 => {}
        1 => said.push(tr!(language, "handling.signature_one").to_string()),
        n => said.push(tr!(language, "handling.signatures", count = &n.to_string())),
    }
    (!said.is_empty()).then(|| (said.join(" "), !named.is_empty()))
}

/// `line` as entries that Messages holds whole, numbered when it takes several. Each ends behind a
/// word where the text has any.
fn entries(line: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut rest = line;
    while let Some((limit, _)) = rest.char_indices().nth(ENTRY_CHARS) {
        let end = rest.get(..limit).and_then(|part| part.rfind(' ')).filter(|space| *space > limit / 2).unwrap_or(limit);
        let Some((part, next)) = rest.split_at_checked(end) else { break };
        parts.push(part);
        rest = next.trim_start();
    }
    parts.push(rest);
    if parts.len() == 1 {
        return vec![line.to_string()];
    }
    let count = parts.len();
    parts.into_iter().enumerate().map(|(i, part)| format!("({}/{count}) {part}", i + 1)).collect()
}

/// A security class with as much of its texts, and of the things it is given to, as `form` has.
fn class_line(language: Locale, class: &HandlingRule, form: Form) -> String {
    let Form { targets, chars, .. } = form;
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
    /// has every character of the rest, in entries it doesn't cut.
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
        assert_eq!((messages.len(), &messages[0]), (6, &said));
        assert!(messages[1].starts_with("(1/3) security class \"secret\", purpose \"xxx"), "{}", messages[1]);
        assert!(messages[3].starts_with("(3/3) xxx") && messages[3].ends_with("x\", for Part 1, Part 2, Part 3, Part 4, Part 5"), "{}", messages[3]);
        assert!(messages[4].contains("rule 4") && messages[5].contains("rule 5"));
        assert_eq!(messages[1..4].concat().matches('x').count(), 10_000);
        assert!(messages.iter().all(|m| !m.ends_with('…')));
    }

    /// Three classes with long texts, each on three parts with long names, are told so briefly that
    /// the message is drawn in a small window too, with what was said about the file behind it. A
    /// message taller than the window is not drawn at all. Messages has every text whole.
    #[test]
    fn long_classes_leave_the_message_low_enough_to_be_drawn() {
        for wide in ["W", "規"] {
            let long = |name: &str| format!("{name} {}", wide.repeat(140));
            let parts = |k: usize| -> Vec<Value> {
                (1..=3).map(|p| json!({"kind": "part", "name": long(&format!("Part {k}.{p}")), "revision": long("rev"), "placements": 12})).collect()
            };
            let rules: Vec<Value> = (1..=3)
                .map(|k| {
                    let mut class = class(&long("secret"), &long(&format!("purpose {k}")), json!(parts(k)));
                    class["name"] = json!(long(&format!("rule {k}")));
                    class
                })
                .collect();
            let reply = json!({"handling": rules});
            let mut h = crate::scenario::Harness::new();
            h.app.preferences.language = "en".into();
            let opened = format!("Opened bracket.step: {}", "9 bodies ".repeat(40));
            h.app.set_status(opened.clone(), false);
            say(&mut h.app, &reply, true);
            keep_in_front(&mut h.app, &reply);
            let said = h.app.status.as_ref().map(|s| s.0.clone()).unwrap();
            assert!(said.starts_with(&format!("This file states handling rules: security class \"secret {wide}")), "{said}");
            assert!(said.contains(", and 2 more in Messages. · Opened bracket.step: 9 bodies 9 bodies"), "{said}");
            let messages = messages(&h.app).concat();
            assert!(messages.contains(opened.trim_end()), "Messages has all of what stands behind it");
            for k in 1..=3 {
                for text in [format!("purpose {k}"), format!("rule {k}"), format!("Part {k}.1"), format!("Part {k}.3")] {
                    assert!(messages.contains(&long(&text)), "Messages has all of {text}");
                }
            }
            // The longest form of the same message is not drawn.
            let (longest, _) = message(Locale::for_language("en"), &super::rules(&reply), FORMS[0]).unwrap();
            let shown = h.app.status.replace((longest, h.app.status_now_ms(), false));
            h.call("ui.resize", json!({"width": 1280, "height": 720}));
            h.frames(3);
            assert!(crate::scenario::rect_of("toast").is_none());
            h.app.status = shown;
            for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
                h.call("ui.set", json!({"layout": mode}));
                for (width, height) in [(1280, 720), (900, 600), (700, 475)] {
                    h.call("ui.resize", json!({"width": width, "height": height}));
                    h.frames(3);
                    assert!(crate::scenario::rect_of("toast").is_some(), "{mode:?}, {width}x{height}: {said}");
                }
            }
        }
    }

    /// More than Messages has room for, and classes the reply doesn't list: both are said, and what
    /// was in Messages before is still there.
    #[test]
    fn more_than_messages_holds_is_said() {
        let mut app = app();
        app.set_status("Opened part", false);
        let mut rules: Vec<Value> = (0..100).map(|k| class("secret", &format!("rule {k} {}", "word ".repeat(1_000)), json!([]))).collect();
        rules.push(json!({"kind": "more_security_classes", "text": "", "count": 31}));
        say(&mut app, &json!({"handling": rules, "skipped_sections": {"anchor": 0, "reference": 2}}), true);
        let said = app.status.as_ref().map(|s| s.0.clone()).unwrap();
        assert!(said.contains("and 97 more in Messages. Security classes of the file that SolidCraft doesn't list: 31. · Opened part"), "{said}");
        let messages = messages(&app);
        assert_eq!(messages.len(), 1 + ENTRIES + 2 + 1);
        assert!(messages[1].starts_with("(1/2) ") && messages[1].ends_with("word") && messages[2].starts_with("(2/2) word"), "{messages:?}");
        assert_eq!(
            messages[ENTRIES + 1..],
            [
                "Messages shows only part of what the file states about its handling.",
                "SolidCraft doesn't read these sections of the file: REFERENCE (2).",
                "Opened part"
            ]
        );
    }

    /// A STEP file with a security class and what is said of it.
    fn stating(h: &mut crate::scenario::Harness) -> (std::path::PathBuf, &'static str) {
        h.app.home.open = false;
        let path = h.dir.join("bracket.step");
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Bracket"})).unwrap();
        h.app.run("file.export", json!({"path": path})).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let (head, tail) = text.rsplit_once("ENDSEC;").unwrap();
        let class = "#90001=SECURITY_CLASSIFICATION_LEVEL('confidential');\n#90002=SECURITY_CLASSIFICATION('','export controlled',#90001);\n";
        std::fs::write(&path, format!("{head}{class}ENDSEC;{tail}")).unwrap();
        (path, "This file states handling rules: security class \"confidential\", purpose \"export controlled\", for no part the file names.")
    }

    /// Opening a file: the message is above the one about the opened design.
    #[test]
    fn an_opened_file_says_its_handling() {
        let mut h = crate::scenario::Harness::new();
        let (path, said) = stating(&mut h);
        // As after the import options, which a STEP file asks for first.
        h.app.open_path_async_with_options(&path.to_string_lossy(), json!({}));
        h.settle();
        assert_eq!(messages(&h.app)[0], said);
        assert!(h.app.status.as_ref().is_some_and(|s| s.0.starts_with(&format!("{said} · "))), "{:?}", h.app.status);
        assert!(h.app.status_sticky_at.is_some());
    }

    /// A script's open and insert, one command's, and the window's own open and insert, here and in
    /// a tab behind: each says it once, on the status line until dismissed and in Messages.
    #[test]
    fn every_open_and_insert_says_the_handling_once() {
        let mut h = crate::scenario::Harness::new();
        let (path, said) = stating(&mut h);
        let file = path.to_string_lossy().into_owned();
        let check = |app: &mut SolveApp, how: &str| {
            assert_eq!(messages(app).iter().filter(|m| *m == said).count(), 1, "{how}: {:?}", messages(app));
            assert_eq!(app.messages.iter().map(|m| m.count).max(), Some(1), "{how}");
            let (text, at, _) = app.status.clone().unwrap();
            assert!(text.starts_with(said) && text.matches("states handling rules").count() == 1, "{how}: {text}");
            assert_eq!(app.status_sticky_at, Some(at), "{how}");
            app.messages.clear();
            app.set_status("Something else", false);
            app.messages.clear();
        };
        h.app.messages.clear();
        for command in ["file.insert_step", "doc.open"] {
            let reply = h.call("engine.script", json!({"commands": [{"command": command, "params": {"path": file}}]}));
            assert!(reply["ok"] == true, "{reply}");
            check(&mut h.app, &format!("a script's {command}"));
            h.app.run(command, json!({"path": file})).unwrap();
            check(&mut h.app, command);
        }
        h.app.insert_path_with(&file, &Default::default(), false).unwrap();
        check(&mut h.app, "the browser's insert");
        h.app.open_path_with(&file, &Default::default()).unwrap();
        check(&mut h.app, "the browser's open");
        for command in ["file.insert_step", "doc.open"] {
            let (reply, _) = h.call_queued("engine.execute", json!({"command": command, "params": {"path": file}}));
            assert!(reply["ok"] == true, "{reply}");
            check(&mut h.app, &format!("a program's {command}"));
        }
    }

    /// What is said about linked files comes before it and stays behind it, on the status line and
    /// in Messages.
    #[test]
    fn a_warning_about_links_goes_behind_it() {
        let mut app = app();
        let bracket = json!([{"kind": "part", "name": "Bracket", "placements": 1}]);
        let reply = json!({"handling": [class("confidential", "export controlled", bracket)], "link_warning": "pin.sc was not found"});
        say(&mut app, &reply, false);
        app.say_link_open_warning(&reply);
        assert_eq!(app.status_sticky_at, None, "the warning took its place");
        keep_in_front(&mut app, &reply);
        let (text, at, _) = app.status.clone().unwrap();
        assert!(text.starts_with("This file states handling rules: ") && text.contains(" · ") && text.contains("pin.sc was not found"), "{text}");
        assert_eq!((app.status_sticky_at, app.messages.iter().len()), (Some(at), 2));
    }
}
