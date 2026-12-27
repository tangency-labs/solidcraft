//! Context pills (#2286): a pick made with Pick context (or `@`) sits in the message at the place
//! where the user made it, so "make A match B" cannot be read the other way round.
//!
//! A pill is text: `«1: Plate · 3 faces»`. The box stays an ordinary text field, so editing, paste,
//! selection and input methods keep working; the marker is only drawn as a pill and deleted as one.
//! What the pill stands for is kept beside the box ([`super::Pill`]); a marker whose number matches
//! no pick is plain text. When the message is sent the numbers are made 1, 2, 3 in reading order and
//! the agent gets the numbered groups after the message (see `Context::prompt_block`).

use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, FontId, Stroke};
use solidcraft_engine::geom::SliceSort as _;

/// Opens a pill's marker.
pub const OPEN: char = solidcraft_engine::selection_context::PILL_OPEN;
/// Closes it.
pub const CLOSE: char = solidcraft_engine::selection_context::PILL_CLOSE;
/// Opens a quote pill's marker.
pub const QUOTE_OPEN: char = '“';
/// Closes a quote pill's marker.
pub const QUOTE_CLOSE: char = '”';
/// The longest label a quote pill carries.
pub const QUOTE_MAX_LABEL: usize = 30;
/// The longest marker (characters) that counts as one; anything longer is plain text.
const MAX_MARKER: usize = 120;
/// The longest label a marker carries.
#[cfg(test)]
const MAX_LABEL: usize = solidcraft_engine::selection_context::PILL_MAX_LABEL;
/// The most digits of a pill's number.
const MAX_DIGITS: usize = 6;

/// Where a pill's marker is in a text, in characters (the end is not part of it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub id: u32,
    pub start: usize,
    pub end: usize,
}

/// The selection-pill markers in `text`, in reading order.
pub fn spans(text: &str) -> Vec<Span> {
    spans_delimited(text, OPEN, CLOSE)
}

/// The quote-pill markers in `text`, in reading order.
pub fn quote_spans(text: &str) -> Vec<Span> {
    spans_delimited(text, QUOTE_OPEN, QUOTE_CLOSE)
}

fn spans_delimited(text: &str, open: char, close: char) -> Vec<Span> {
    let chars: Vec<char> = text.chars().collect();
    let mut found = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars.get(i) == Some(&open)
            && let Some(span) = marker_at(&chars, i, open, close)
        {
            i = span.end;
            found.push(span);
        } else {
            i += 1;
        }
    }
    found
}

/// The marker that starts at `start` (an `open`), if it is well formed: digits, a colon, a label on
/// one line, `close`.
fn marker_at(chars: &[char], start: usize, open: char, close: char) -> Option<Span> {
    let mut at = start + 1;
    let mut id: u32 = 0;
    let mut digits = 0;
    while let Some(d) = chars.get(at).and_then(|c| c.to_digit(10)) {
        digits += 1;
        if digits > MAX_DIGITS {
            return None;
        }
        id = id * 10 + d;
        at += 1;
    }
    if digits == 0 || chars.get(at) != Some(&':') {
        return None;
    }
    while at < chars.len() && at - start < MAX_MARKER {
        match chars.get(at) {
            Some(&c) if c == close => return Some(Span { id, start, end: at + 1 }),
            Some(&c) if c == open || c == '\n' => return None,
            None => return None,
            Some(_) => at += 1,
        }
    }
    None
}

/// The marker for pill `id` with `label` (made safe: no brackets, one line, a bounded length).
pub fn marker(id: u32, label: &str) -> String {
    solidcraft_engine::selection_context::pill_marker(id, label)
}

/// Compact single-line excerpt for a quote pill (no marker delimiters, collapsed whitespace, bounded).
pub fn quote_label(text: &str) -> String {
    let clean: String = text
        .chars()
        .map(|c| {
            if c == OPEN || c == CLOSE || c.is_control() {
                ' '
            } else if c == QUOTE_OPEN || c == QUOTE_CLOSE {
                '"'
            } else {
                c
            }
        })
        .collect();
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.chars().count() > QUOTE_MAX_LABEL {
        let head: String = clean.chars().take(QUOTE_MAX_LABEL - 1).collect();
        format!("{}…", head.trim_end())
    } else {
        clean
    }
}

/// The marker for quote pill `id` with `label`.
pub fn quote_marker(id: u32, label: &str) -> String {
    format!("{QUOTE_OPEN}{id}: {}{QUOTE_CLOSE}", quote_label(label))
}

/// The byte index of character `n` in `text` (the end of the text past its last character).
pub(super) fn byte_at(text: &str, n: usize) -> usize {
    text.char_indices().nth(n).map_or(text.len(), |(b, _)| b)
}

/// Character index right after any leading known quote pills and surrounding whitespace so new
/// quotes insert cleanly at the start of the composer in order.
pub fn leading_quote_insert_pos(text: &str, known_ids: &[u32]) -> usize {
    let chars: Vec<char> = text.chars().collect();
    let mut at = 0;
    while at < chars.len() && chars[at].is_whitespace() {
        at += 1;
    }
    for span in quote_spans(text) {
        if !known_ids.contains(&span.id) || span.start != at {
            break;
        }
        at = span.end;
        while at < chars.len() && chars[at].is_whitespace() {
            at += 1;
        }
    }
    at
}

/// Put `marker` into `text` at character `at` (clamped to the text), with a space on a side that
/// would touch other text. Returns the character index after the marker and its space: where the
/// caret goes, so the user keeps typing.
pub fn insert(text: &mut String, at: usize, marker: &str) -> usize {
    let at = at.min(text.chars().count());
    // Never inside another marker (the caret can sit in one: it is text): after it.
    let at = spans(text).into_iter().chain(quote_spans(text)).find(|s| s.start < at && at < s.end).map_or(at, |s| s.end);
    let before = text.chars().take(at).last();
    let after = text.chars().nth(at);
    let mut put = String::new();
    if before.is_some_and(|c| !c.is_whitespace()) {
        put.push(' ');
    }
    put.push_str(marker);
    let space_after = after.is_none_or(|c| !c.is_whitespace());
    if space_after {
        put.push(' ');
    }
    let len = put.chars().count();
    text.insert_str(byte_at(text, at), &put);
    at + len
}

/// `text` without the characters `start..end`.
pub fn remove(text: &str, start: usize, end: usize) -> String {
    text.chars().enumerate().filter(|(n, _)| *n < start || *n >= end).map(|(_, c)| c).collect()
}

/// Make the markers of `known` pills read 1, 2, 3 in reading order, each with its pill's own label
/// (a pill used twice keeps one number). A marker of no known pill (one pasted from an earlier
/// message, or typed) stands for nothing, so it is turned into `‹1: …›` text: the agent must not
/// read it as one of the numbered groups. Returns the new text and the old number of each new one
/// (index 0 is number 1).
pub fn renumber(text: &str, known: &[(u32, String)]) -> (String, Vec<u32>) {
    renumber_delimited(text, known, OPEN, CLOSE, true)
}

/// Renumber known quote-pill markers in reading order (`1, 2, 3...`). Unknown quote-like text is
/// left untouched as plain text.
pub fn renumber_quotes(text: &str, known: &[(u32, String)]) -> (String, Vec<u32>) {
    renumber_delimited(text, known, QUOTE_OPEN, QUOTE_CLOSE, false)
}

fn renumber_delimited(text: &str, known: &[(u32, String)], open: char, close: char, neutralize_unknown: bool) -> (String, Vec<u32>) {
    let chars: Vec<char> = text.chars().collect();
    let mut order: Vec<u32> = Vec::new();
    let mut out = String::new();
    let mut at = 0;
    for span in spans_delimited(text, open, close) {
        let Some((_, label)) = known.iter().find(|(id, _)| *id == span.id) else {
            out.extend(chars.get(at..span.start).unwrap_or_default());
            if neutralize_unknown {
                out.push('‹');
                out.extend(chars.get(span.start + 1..span.end.saturating_sub(1)).unwrap_or_default());
                out.push('›');
            } else {
                out.extend(chars.get(span.start..span.end).unwrap_or_default());
            }
            at = span.end;
            continue;
        };
        let new = match order.iter().position(|id| *id == span.id) {
            Some(n) => n,
            None => {
                order.push(span.id);
                order.len() - 1
            }
        };
        out.extend(chars.get(at..span.start).unwrap_or_default());
        let id = u32::try_from(new + 1).unwrap_or(u32::MAX);
        if open == OPEN {
            out.push_str(&marker(id, label));
        } else {
            out.push_str(&quote_marker(id, label));
        }
        at = span.end;
    }
    out.extend(chars.get(at..).unwrap_or_default());
    (out, order)
}

/// Every marker in `text` with its number raised by `by`: a queued message joining an earlier one in
/// one prompt must not reuse its numbers.
pub fn shift(text: &str, by: u32) -> String {
    shift_delimited(text, by, OPEN, CLOSE)
}

/// Every quote marker in `text` with its number raised by `by`.
pub fn shift_quotes(text: &str, by: u32) -> String {
    shift_delimited(text, by, QUOTE_OPEN, QUOTE_CLOSE)
}

fn shift_delimited(text: &str, by: u32, open: char, close: char) -> String {
    if by == 0 {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut at = 0;
    for span in spans_delimited(text, open, close) {
        out.extend(chars.get(at..span.start).unwrap_or_default());
        let body: String = chars.get(span.start..span.end).unwrap_or_default().iter().collect();
        // «12: label» -> «(12 + by): label»
        let rest = body.split_once(':').map_or("", |(_, r)| r);
        out.push(open);
        out.push_str(&span.id.saturating_add(by).to_string());
        out.push(':');
        out.push_str(rest);
        at = span.end;
    }
    out.extend(chars.get(at..).unwrap_or_default());
    out
}

/// How a marker is drawn.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
#[derive(Clone, Copy, Debug)]
pub struct Look {
    pub background: Color32,
    pub text: Color32,
    /// What it stands for has left the design: struck through and dimmed.
    pub gone: bool,
}

/// `text` as a layout job: the markers `look` returns something for are drawn as pills, the rest is
/// plain. The text keeps every character, so the caret and the selection are those of the box.
#[cfg(test)]
pub fn job(text: &str, font: &FontId, color: Color32, wrap_width: f32, look: &dyn Fn(u32) -> Option<Look>) -> LayoutJob {
    job_with_quotes(text, font, color, wrap_width, look, &|_| None)
}

/// [`job`], also styling quote-pill markers (`“1: …”`) for which `quote_look` returns a [`Look`].
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn job_with_quotes(
    text: &str,
    font: &FontId,
    color: Color32,
    wrap_width: f32,
    look: &dyn Fn(u32) -> Option<Look>,
    quote_look: &dyn Fn(u32) -> Option<Look>,
) -> LayoutJob {
    let plain = TextFormat { font_id: font.clone(), color, ..Default::default() };
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap_width;
    let mut styled: Vec<(Span, Look)> = spans(text)
        .into_iter()
        .filter_map(|span| look(span.id).map(|l| (span, l)))
        .chain(quote_spans(text).into_iter().filter_map(|span| quote_look(span.id).map(|l| (span, l))))
        .collect();
    styled.sort_by_key_erased(|(span, _)| span.start);
    let mut at = 0;
    for (span, look) in styled {
        if span.start < at {
            continue;
        }
        let (a, b) = (byte_at(text, span.start), byte_at(text, span.end));
        if let Some(before) = text.get(byte_at(text, at)..a)
            && !before.is_empty()
        {
            job.append(before, 0.0, plain.clone());
        }
        let mut format = TextFormat { font_id: font.clone(), color: look.text, background: look.background, ..Default::default() };
        if look.gone {
            format.strikethrough = Stroke::new(1.0, look.text);
        }
        if let Some(body) = text.get(a..b)
            && !body.is_empty()
        {
            job.append(body, 0.0, format);
        }
        at = span.end;
    }
    if let Some(rest) = text.get(byte_at(text, at)..)
        && (!rest.is_empty() || job.sections.is_empty())
    {
        job.append(rest, 0.0, plain);
    }
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markers_are_found_in_reading_order() {
        let text = "make «2: Boss · 1 face» fit «10: Plate · 3 faces» now";
        let found = spans(text);
        assert_eq!(found.iter().map(|s| s.id).collect::<Vec<_>>(), vec![2, 10]);
        assert_eq!(found[0].start, 5);
        assert_eq!(text.chars().nth(found[0].end - 1), Some(CLOSE));
    }

    #[test]
    fn malformed_markers_are_plain_text() {
        for text in ["«x: no digits»", "«1 no colon»", "«1: open", "«1: two «2: nested»»", "«1: line\nbreak»", "« : »", "«1234567: long»"]
        {
            let ids: Vec<u32> = spans(text).iter().map(|s| s.id).collect();
            // Only a well-formed inner marker may survive.
            assert!(ids.iter().all(|id| *id == 2), "{text}: {ids:?}");
        }
        let long = format!("«1: {}»", "x".repeat(200));
        assert!(spans(&long).is_empty());
    }

    #[test]
    fn a_marker_is_made_safe() {
        let m = marker(3, "bad « » label\nwith lines");
        assert_eq!(spans(&m).len(), 1, "{m}");
        assert_eq!(m, "«3: bad label with lines»");
        let m = marker(1, &"y".repeat(100));
        assert!(m.chars().count() <= MAX_LABEL + 8, "{m}");
        assert_eq!(spans(&m).len(), 1);
    }

    #[test]
    fn insert_adds_spaces_only_where_text_would_touch() {
        let mut text = String::from("fit to");
        let at = insert(&mut text, 3, "«1: A»");
        assert_eq!(text, "fit «1: A» to");
        assert_eq!(at, "fit «1: A»".chars().count());
        let mut text = String::from("fit ");
        insert(&mut text, 4, "«1: A»");
        assert_eq!(text, "fit «1: A» ");
        let mut text = String::new();
        let at = insert(&mut text, 99, "«1: A»");
        assert_eq!(text, "«1: A» ");
        assert_eq!(at, text.chars().count());
        // Non-ASCII text around the caret.
        let mut text = String::from("größe prüfen");
        insert(&mut text, 5, "«1: A»");
        assert!(text.starts_with("größe «1: A»"), "{text}");
    }

    #[test]
    fn a_pick_made_with_the_caret_inside_a_marker_goes_after_it() {
        let mut text = String::from("a «1: Plate» b");
        let inside = 6;
        let at = insert(&mut text, inside, "«2: X»");
        assert_eq!(text, "a «1: Plate» «2: X» b");
        assert_eq!(spans(&text).iter().map(|s| s.id).collect::<Vec<_>>(), vec![1, 2]);
        assert_eq!(at, "a «1: Plate» «2: X»".chars().count(), "the caret is after the new mark");
        // At either edge of a marker the pick goes where the caret is.
        let mut text = String::from("a «1: Plate» b");
        insert(&mut text, 2, "«2: X»");
        assert!(text.starts_with("a «2: X» «1: Plate»"), "{text}");
    }

    #[test]
    fn remove_takes_exactly_the_marker() {
        let text = "a «1: A» b";
        let s = &spans(text)[0];
        assert_eq!(remove(text, s.start, s.end), "a  b");
    }

    #[test]
    fn renumbering_follows_reading_order_and_normalises_labels() {
        let known = vec![(7, "Plate".to_string()), (3, "Boss".to_string())];
        let text = "put «7: stale» on «3: x» then «7: again» and «9: unknown»";
        let (out, old) = renumber(text, &known);
        assert_eq!(out, "put «1: Plate» on «2: Boss» then «1: Plate» and ‹9: unknown›");
        assert_eq!(old, vec![7, 3]);
    }

    #[test]
    fn shifting_raises_every_number() {
        assert_eq!(shift("«1: A» and «2: B»", 3), "«4: A» and «5: B»");
        assert_eq!(shift("«1: A»", 0), "«1: A»");
        assert_eq!(shift("no markers", 5), "no markers");
    }

    #[test]
    fn the_layout_job_keeps_every_character() {
        let font = FontId::proportional(12.0);
        let look = |id: u32| (id == 1).then_some(Look { background: Color32::GRAY, text: Color32::WHITE, gone: false });
        let text = "ä «1: Plate» ö «2: other» ü";
        let j = job(text, &font, Color32::BLACK, 300.0, &look);
        assert_eq!(j.text, text);
        // One run per plain stretch and one for the pill.
        assert_eq!(j.sections.len(), 3);
        let gone = |_: u32| Some(Look { background: Color32::GRAY, text: Color32::WHITE, gone: true });
        let j = job(text, &font, Color32::BLACK, 300.0, &gone);
        assert_eq!(j.text, text);
        assert!(j.sections.iter().any(|s| s.format.strikethrough != Stroke::NONE));
    }

    #[test]
    fn quote_markers_are_found_and_disambiguated_from_selection_pills() {
        let text = "“2: L'icône Windows sans cadr…” check «1: Plate · 3 faces» now";
        let quotes = quote_spans(text);
        let picks = spans(text);
        assert_eq!(quotes.len(), 1);
        assert_eq!(quotes[0].id, 2);
        assert_eq!(text.chars().nth(quotes[0].end - 1), Some(QUOTE_CLOSE));
        assert_eq!(picks.len(), 1);
        assert_eq!(picks[0].id, 1);
        assert!(quotes[0].end < picks[0].start);
    }

    #[test]
    fn quote_label_trims_collapses_newlines_and_truncates_with_ellipsis() {
        assert_eq!(quote_label("  hello\n\tworld  "), "hello world");
        let long = "L'icône Windows sans cadre est plus nette sur fond sombre";
        let label = quote_label(long);
        assert!(label.chars().count() <= QUOTE_MAX_LABEL, "{label}");
        assert!(label.ends_with('…'), "{label}");
        let marker = quote_marker(1, "bad “quote” «pick»\nline");
        assert_eq!(quote_spans(&marker).len(), 1, "{marker}");
        assert!(spans(&marker).is_empty(), "{marker}");
    }

    #[test]
    fn leading_quote_insert_pos_places_quotes_at_start_in_order() {
        let mut text = String::from("why is it chamfered?");
        let first = quote_marker(1, "First reply excerpt");
        let at = leading_quote_insert_pos(&text, &[]);
        let caret = insert(&mut text, at, &first);
        assert_eq!(text, format!("{first} why is it chamfered?"));
        assert_eq!(caret, format!("{first} ").chars().count());

        let second = quote_marker(2, "Second reply excerpt");
        let at2 = leading_quote_insert_pos(&text, &[1]);
        let caret2 = insert(&mut text, at2, &second);
        assert_eq!(text, format!("{first} {second} why is it chamfered?"));
        assert_eq!(caret2, format!("{first} {second} ").chars().count());

        // Caret inside a quote pill when inserting a pick pushes the pick after the quote pill.
        let pick_at = insert(&mut text, 3, "«1: Body1»");
        assert!(text.starts_with(&format!("{first} «1: Body1» {second}")), "{text}");
        assert!(pick_at > first.chars().count());
    }

    #[test]
    fn renumber_quotes_and_shift_quotes_keep_selection_pills_untouched() {
        let known = vec![(5, quote_label("Alpha")), (2, quote_label("Beta"))];
        let text = "“5: stale” and «7: Plate» and “2: Beta” and “9: typed”";
        let (out, order) = renumber_quotes(text, &known);
        assert_eq!(out, "“1: Alpha” and «7: Plate» and “2: Beta” and “9: typed”");
        assert_eq!(order, vec![5, 2]);
        assert_eq!(shift_quotes(&out, 3), "“4: Alpha” and «7: Plate» and “5: Beta” and “12: typed”");
        assert_eq!(shift(&out, 3), "“1: Alpha” and «10: Plate» and “2: Beta” and “9: typed”");
    }

    #[test]
    fn job_with_quotes_styles_both_picks_and_quotes_and_keeps_text() {
        let font = FontId::proportional(12.0);
        let text = "“1: Excerpt…” check «1: Plate»";
        let pick_look = |id: u32| (id == 1).then_some(Look { background: Color32::GRAY, text: Color32::WHITE, gone: false });
        let quote_look = |id: u32| (id == 1).then_some(Look { background: Color32::LIGHT_BLUE, text: Color32::BLUE, gone: false });
        let j = job_with_quotes(text, &font, Color32::BLACK, 300.0, &pick_look, &quote_look);
        assert_eq!(j.text, text);
        assert_eq!(j.sections.len(), 3);
        assert_eq!(j.sections[0].format.background, Color32::LIGHT_BLUE);
        assert_eq!(j.sections[2].format.background, Color32::GRAY);
    }
}
