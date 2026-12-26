//! What a STEP file states about how it or its parts may be handled, as replies give it. It quotes the
//! file: a line never says that something is allowed or forbidden, nor that a signature is good.

use solidcraft_kernel::{Handling, MarkedItem, MarkedKind, SecurityClass};

use crate::schema::insert_step::{HandlingRule, HandlingTarget, SkippedSections};

/// How many characters of each quoted text a line gives, and how many targets.
pub const TEXT_CHARS: usize = 100;
pub const TARGETS: usize = 3;

/// `text` on one line and at most `chars` characters long, with an ellipsis where it is cut.
/// Control characters and those that turn the direction of the text around are left out, so what a
/// file gives can't change the line it is quoted in.
pub fn quote(text: &str, chars: usize) -> String {
    let turns = |c: char| matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    let mut line = String::new();
    let mut length = 0;
    for word in text.split_whitespace() {
        for c in (!line.is_empty()).then_some(' ').into_iter().chain(word.chars().filter(|c| !c.is_control() && !turns(*c))) {
            if length == chars {
                line.push('…');
                return line;
            }
            line.push(c);
            length += 1;
        }
    }
    line
}

fn short(text: &str) -> String {
    quote(text, TEXT_CHARS)
}

/// The rules as a reply lists them: the security classes, how many more there are, then the
/// signatures.
pub(super) fn rules(handling: &Handling) -> Vec<HandlingRule> {
    let mut rules: Vec<HandlingRule> = handling.security.iter().map(security_class).collect();
    let counted = |kind: &str, count: usize, text: String| HandlingRule { kind: kind.into(), text, count: Some(count), ..HandlingRule::default() };
    match handling.more_security {
        0 => {}
        n => rules.push(counted("more_security_classes", n, format!("{n} more security class{}, not listed", if n == 1 { "" } else { "es" }))),
    }
    match handling.signatures {
        0 => {}
        n => rules.push(counted("signature", n, format!("{n} signature{}, not checked", if n == 1 { "" } else { "s" }))),
    }
    rules
}

pub(super) fn skipped_sections(handling: &Handling) -> Option<SkippedSections> {
    let sections = SkippedSections { anchor: handling.anchors, reference: handling.references };
    (sections.anchor + sections.reference > 0).then_some(sections)
}

fn security_class(class: &SecurityClass) -> HandlingRule {
    let given = |text: &str| (!text.is_empty()).then(|| text.to_string());
    HandlingRule {
        kind: "security_class".into(),
        text: line(class),
        level: given(&class.level),
        name: given(&class.name),
        purpose: given(&class.purpose),
        bare: class.is_bare(),
        targets: class
            .items
            .iter()
            .map(|item| HandlingTarget {
                kind: item.kind.id().into(),
                name: item.name.clone(),
                revision: given(&item.revision),
                placements: Some(item.placements).filter(|n| *n > 0),
            })
            .collect(),
        more_targets: Some(class.more_items).filter(|n| *n > 0),
        shortened: class.shortened,
        count: None,
    }
}

/// `security class "confidential", purpose "export controlled", for Bracket (revision C, 10 placements)`.
fn line(class: &SecurityClass) -> String {
    let mut line = String::from("security class");
    if !class.level.is_empty() {
        line += &format!(" \"{}\"", short(&class.level));
    }
    for (what, text) in [("name", &class.name), ("purpose", &class.purpose)] {
        if !text.is_empty() {
            line += &format!(", {what} \"{}\"", short(text));
        }
    }
    if class.items.is_empty() {
        return line + ", for no part the file names";
    }
    let named: Vec<String> = class.items.iter().take(TARGETS).map(target).collect();
    line += &format!(", for {}", named.join(", "));
    match class.items.len() - named.len() + class.more_items {
        0 => line,
        more => format!("{line} and {more} more"),
    }
}

fn target(item: &MarkedItem) -> String {
    let name = short(&item.name);
    let count = |n: usize| format!("{n} placement{}", if n == 1 { "" } else { "s" });
    let mut notes = Vec::new();
    if !item.revision.is_empty() {
        notes.push(format!("revision {}", short(&item.revision)));
    }
    if item.kind == MarkedKind::Part && item.placements > 1 {
        notes.push(count(item.placements));
    }
    let named = if notes.is_empty() { name } else { format!("{name} ({})", notes.join(", ")) };
    if item.kind == MarkedKind::Placement && item.placements > 0 { format!("{} of {named}", count(item.placements)) } else { named }
}
