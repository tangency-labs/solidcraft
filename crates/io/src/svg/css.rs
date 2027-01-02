//! The rules of an SVG's `<style>` sheets for the properties the reader acts on: `display`,
//! `visibility` and `font-size` (SVG 1.1, 6.2 to 6.4). Drawing programs hide a layer, or size its
//! text, with a class (`.st0 { display: none; }`). Only a simple selector is read: an element
//! name, classes and an id, alone or together (`text.note`, `.a.b`, `#layer2`), or a list of them.

use std::collections::{HashMap, HashSet};

use quick_xml::Reader;
use quick_xml::events::Event;

use super::{attr, attrs, reference_char};
/// The properties read from a sheet.
const PROPERTIES: [&str; 3] = ["display", "visibility", "font-size"];
/// The most selectors kept, later ones not being read. Only those that set a property in
/// [`PROPERTIES`] count.
const MAX_RULES: usize = 4096;
/// The most selectors tried against elements in one reading, so that many rules on one class and
/// many elements of that class cannot take for ever; past it the sheet is not applied.
const MAX_MATCHES: usize = 20_000_000;
/// The most classes one selector may ask for, and the longest value kept: longer ones are no
/// drawing's, and both are read again for every element.
const MAX_CLASSES: usize = 32;
const MAX_VALUE: usize = 64;

struct Rule {
    element: Option<String>,
    id: Option<String>,
    classes: Vec<String>,
    /// (property, value, `!important`)
    declarations: Vec<(&'static str, String, bool)>,
}

/// The sheets of one file.
#[derive(Default)]
pub(super) struct Sheet {
    rules: Vec<Rule>,
    /// Rules by one thing their selector asks for: `#id`, `.class` or an element name.
    by_key: HashMap<String, Vec<usize>>,
    matches: usize,
    /// Whether a limit was met, so that part of the sheet was not read.
    pub(super) cut: bool,
}

impl Sheet {
    /// The rules of every `<style>` element of `text`, which may stand after what they style.
    pub(super) fn read(text: &str) -> Sheet {
        let mut sheet = Sheet::default();
        if !text.contains("style") {
            return sheet;
        }
        let mut rd = Reader::from_reader(text.as_bytes());
        let mut buf = Vec::new();
        // The characters of the `<style>` element being read.
        let mut open: Option<String> = None;
        // A file the reader refuses is refused by the reading itself, with its own words.
        while let Ok(event) = rd.read_event_into(&mut buf) {
            match &event {
                Event::Start(e) if e.local_name().as_ref() == b"style" => {
                    let a = attrs(e);
                    let screen = |m: &str| m.split(',').any(|m| matches!(m.trim(), "" | "all" | "screen"));
                    let css = |t: &str| matches!(t.trim().to_ascii_lowercase().as_str(), "" | "text/css");
                    let read = attr(&a, "media").is_none_or(screen) && attr(&a, "type").is_none_or(css);
                    open = read.then(String::new);
                }
                Event::End(e) if e.local_name().as_ref() == b"style" => {
                    if let Some(css) = open.take() {
                        sheet.add(&css);
                    }
                }
                Event::Text(t) => open.iter_mut().for_each(|s| s.push_str(&String::from_utf8_lossy(t.as_ref()))),
                Event::CData(t) => open.iter_mut().for_each(|s| s.push_str(&String::from_utf8_lossy(t.as_ref()))),
                Event::GeneralRef(r) => open.iter_mut().for_each(|s| s.extend(reference_char(r))),
                Event::Eof => break,
                _ => {}
            }
            buf.clear();
        }
        sheet
    }

    fn add(&mut self, css: &str) {
        let css = without_comments_and_strings(css);
        let mut rest = css.as_str();
        while let Some(open) = rest.find(['{', ';']) {
            let (head, tail) = rest.split_at(open);
            // `@import …;` and the like end without a block.
            if tail.starts_with(';') {
                rest = tail.get(1..).unwrap_or("");
                continue;
            }
            // The block ends where its braces close: an `@media` block holds blocks of its own.
            let mut depth = 0usize;
            let end = tail.char_indices().find(|(_, c)| {
                match c {
                    '{' => depth += 1,
                    '}' => depth = depth.saturating_sub(1),
                    _ => {}
                }
                depth == 0
            });
            let end = end.map_or(tail.len(), |(at, _)| at);
            let body = tail.get(1..end).unwrap_or("");
            rest = tail.get(end + 1..).unwrap_or("");
            let head = head.trim().trim_start_matches("<!--").trim_start_matches("-->").trim();
            if head.starts_with('@') {
                continue;
            }
            let declarations = declarations(body);
            if declarations.is_empty() {
                continue;
            }
            for selector in head.split(',') {
                let Some(mut rule) = selector_of(selector.trim()) else { continue };
                if self.rules.len() >= MAX_RULES {
                    self.cut = true;
                    return;
                }
                rule.declarations.clone_from(&declarations);
                let key = match (&rule.id, rule.classes.first(), &rule.element) {
                    (Some(id), ..) => format!("#{id}"),
                    (None, Some(class), _) => format!(".{class}"),
                    (None, None, element) => element.clone().unwrap_or_else(|| "*".into()),
                };
                self.by_key.entry(key).or_default().push(self.rules.len());
                self.rules.push(rule);
            }
        }
    }

    /// Put what the sheets say of element `name` into its attributes `a`, as its `style`: a sheet
    /// wins over a presentation attribute, and the element's own `style` wins over a sheet unless
    /// the sheet says `!important`.
    pub(super) fn apply(&mut self, name: &str, a: &mut Vec<(String, String)>) {
        if self.rules.is_empty() || self.matches > MAX_MATCHES {
            return;
        }
        let id = attr(a, "id");
        let classes: HashSet<&str> = attr(a, "class").unwrap_or("").split_ascii_whitespace().collect();
        let keys =
            ["*".to_string(), name.to_string()].into_iter().chain(id.map(|id| format!("#{id}"))).chain(classes.iter().map(|c| format!(".{c}")));
        // For each property: what decides between two rules, and the winner's value.
        let mut won: [Option<((bool, [usize; 3], usize), &str)>; 3] = [None; 3];
        for key in keys {
            let Some(at) = self.by_key.get(&key) else { continue };
            self.matches = self.matches.saturating_add(at.len());
            if self.matches > MAX_MATCHES {
                self.cut = true;
                return;
            }
            for &order in at {
                let Some(rule) = self.rules.get(order) else { continue };
                let fits = rule.element.as_deref().is_none_or(|e| e == name)
                    && rule.id.as_deref().is_none_or(|i| id == Some(i))
                    && rule.classes.iter().all(|c| classes.contains(c.as_str()));
                if !fits {
                    continue;
                }
                let specificity = [usize::from(rule.id.is_some()), rule.classes.len(), usize::from(rule.element.is_some())];
                for (property, value, important) in &rule.declarations {
                    let weight = (*important, specificity, order);
                    if let Some(slot) = PROPERTIES.iter().position(|p| p == property).and_then(|i| won.get_mut(i))
                        && slot.is_none_or(|(held, _)| weight >= held)
                    {
                        *slot = Some((weight, value));
                    }
                }
            }
        }
        let own = attr(a, "style").map(declarations).unwrap_or_default();
        let mut add = String::new();
        let mut taken = Vec::new();
        for (property, won) in PROPERTIES.iter().zip(won) {
            let Some(((important, ..), value)) = won else { continue };
            if own.iter().any(|(p, _, own_important)| p == property && (*own_important || !important)) {
                continue;
            }
            add.push_str(&format!(";{property}:{value}{}", if important { "!important" } else { "" }));
            taken.push(*property);
        }
        if add.is_empty() {
            return;
        }
        a.retain(|(k, _)| !taken.contains(&k.as_str()));
        match a.iter_mut().find(|(k, _)| k == "style") {
            // What the sheet overrides goes: the reader hides on any `display: none` it finds.
            Some((_, style)) => {
                let overridden = |d: &str| d.split_once(':').is_some_and(|(k, _)| taken.iter().any(|p| k.trim().eq_ignore_ascii_case(p)));
                let mut kept: Vec<&str> = style.split(';').filter(|d| !overridden(d)).collect();
                kept.push(add.trim_start_matches(';'));
                *style = kept.join(";");
            }
            None => a.push(("style".into(), add)),
        }
    }
}

/// `css` with each `/* … */` comment made a space, each quoted string emptied and each escaped
/// brace, semicolon or quote replaced, so that what is left of those marks the sheet's structure.
/// No property read here takes a string.
fn without_comments_and_strings(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut chars = css.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '/' if chars.next_if_eq(&'*').is_some() => {
                let mut star = false;
                for c in chars.by_ref() {
                    if star && c == '/' {
                        break;
                    }
                    star = c == '*';
                }
                out.push(' ');
            }
            '"' | '\'' => {
                // A string ends at its quote, or unclosed at the end of its line.
                while let Some(d) = chars.next() {
                    if d == '\\' {
                        chars.next();
                    } else if d == c || d == '\n' {
                        break;
                    }
                }
                out.push(c);
                out.push(c);
            }
            '\\' => {
                out.push(c);
                match chars.next() {
                    Some('{' | '}' | ';' | '"' | '\'' | '/') => out.push('_'),
                    Some(d) => out.push(d),
                    None => {}
                }
            }
            _ => out.push(c),
        }
    }
    out
}

/// Whether `value` is one the reader takes for `property`: a declaration with any other is dropped,
/// so that it decides nothing.
fn valid(property: &str, value: &str) -> bool {
    let value = value.to_ascii_lowercase();
    match property {
        "display" => matches!(
            value.as_str(),
            "none"
                | "inline"
                | "block"
                | "inline-block"
                | "list-item"
                | "run-in"
                | "compact"
                | "marker"
                | "contents"
                | "flex"
                | "grid"
                | "table"
                | "inline-table"
                | "table-row-group"
                | "table-header-group"
                | "table-footer-group"
                | "table-row"
                | "table-column-group"
                | "table-column"
                | "table-cell"
                | "table-caption"
                | "inherit"
        ),
        "visibility" => matches!(value.as_str(), "visible" | "hidden" | "collapse" | "inherit"),
        _ => {
            let number = value.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%');
            let unit = value.get(number.len()..).unwrap_or("");
            match number.parse::<f64>() {
                Ok(n) => n >= 0.0 && matches!(unit, "" | "%" | "em" | "px" | "mm" | "cm" | "in" | "pt" | "pc" | "q"),
                Err(_) => {
                    matches!(value.as_str(), "inherit" | "xx-small" | "x-small" | "small" | "medium" | "large" | "x-large" | "xx-large")
                }
            }
        }
    }
}

/// The declarations of a block, or of a `style` attribute, that set a property the reader acts on.
fn declarations(body: &str) -> Vec<(&'static str, String, bool)> {
    // One declaration a property: the last, unless an earlier one is `!important` and it is not.
    let mut kept: Vec<(&'static str, String, bool)> = Vec::new();
    for (property, value) in body.split(';').filter_map(|d| d.split_once(':')) {
        let Some(property) = PROPERTIES.iter().find(|p| property.trim().eq_ignore_ascii_case(p)) else { continue };
        let value = value.trim();
        let (value, important) = match value.split_once('!') {
            Some((value, flag)) => (value.trim(), flag.trim().eq_ignore_ascii_case("important")),
            None => (value, false),
        };
        if value.len() > MAX_VALUE || !valid(property, value) {
            continue;
        }
        match kept.iter_mut().find(|(p, ..)| p == property) {
            Some(held) if important || !held.2 => (held.1, held.2) = (value.to_string(), important),
            Some(_) => {}
            None => kept.push((*property, value.to_string(), important)),
        }
    }
    kept
}

/// One simple selector, without its declarations; `None` for one the reader does not follow (a
/// combinator, a pseudo-class, an attribute).
fn selector_of(selector: &str) -> Option<Rule> {
    if selector.is_empty() || selector.contains(|c: char| c.is_whitespace() || matches!(c, '>' | '+' | '~' | ':' | '[' | '(')) {
        return None;
    }
    let mut rule = Rule { element: None, id: None, classes: Vec::new(), declarations: Vec::new() };
    let mut start = 0;
    let ends = selector.match_indices(['.', '#']).map(|(at, _)| at).chain(std::iter::once(selector.len()));
    for end in ends {
        let part = selector.get(start..end)?;
        if let Some(class) = part.strip_prefix('.') {
            if rule.classes.len() >= MAX_CLASSES {
                return None;
            }
            rule.classes.push(Some(class).filter(|c| !c.is_empty())?.to_string());
        } else if let Some(id) = part.strip_prefix('#') {
            // Two ids ask for both, which no element has: such a rule is not kept.
            if rule.id.is_some() {
                return None;
            }
            rule.id = Some(Some(id).filter(|i| !i.is_empty())?.to_string());
        } else if !part.is_empty() && part != "*" {
            rule.element = Some(part.to_string());
        }
        start = end;
    }
    Some(rule)
}
