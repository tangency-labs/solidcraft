//! The text of a design saved as plain JSON. It is serde_json's pretty layout (two spaces a level,
//! one value a line) with one difference. A short list of plain numbers, such as a point
//! `[x, y]`, a direction `[x, y, z]` or a matrix row, stays on one line. Moving a sketch point then
//! changes one line of the file instead of four, so a diff in Git shows what changed.
//!
//! The layout works on serde_json's compact text and only adds whitespace outside strings. Keys
//! keep their order and every number and string keeps serde_json's exact text, so the file reads
//! back as the same design and saving it again gives the same bytes.
//!
//! [`compact`] takes that whitespace out again, so `pretty(&compact(text))` lays out any JSON text
//! the same way, whatever layout it was saved in (`solidcraft-cli textconv` uses it for `git diff`).

/// The most numbers a list may hold and still stay on one line. A longer list keeps one number a
/// line, so changing one of its numbers still changes one line.
const MAX_INLINE: usize = 16;

use std::io::{self, Write};
use std::ops::Range;

use solidcraft_geom::json_ser;

/// Stream compact JSON into `sink` in bounded chunks through the workspace's single canonical
/// serializer without buffering the full serialized document in memory.
#[inline(always)]
pub fn stream_compact<T: ?Sized + serde::Serialize>(sink: Box<dyn Write>, value: &T) -> serde_json::Result<()> {
    json_ser::stream_compact_dyn(sink, &value)
}

/// Stream compact JSON into a [`json_ser::JsonSink`] in bounded chunks, allowing direct
/// interception of floats and numeric slices and immediate early abort on sink errors.
#[inline(always)]
pub fn stream_sink<S: json_ser::JsonSink + 'static, T: ?Sized + serde::Serialize>(sink: S, value: &T) -> serde_json::Result<()> {
    json_ser::stream_sink_dyn(Box::new(sink), &value)
}

#[inline(never)]
fn bytes_to_pretty(bytes: &[u8], spans: &[Range<usize>], inline_short_numbers: bool) -> serde_json::Result<String> {
    let compact = std::str::from_utf8(bytes).map_err(|why| serde_json::Error::io(io::Error::other(why)))?;
    Ok(layout(compact, usize::MAX, spans, inline_short_numbers).unwrap_or_default())
}

/// Serialize `value` to compact JSON bytes through the workspace's canonical serializer.
#[inline(always)]
pub fn to_compact_bytes<T: ?Sized + serde::Serialize>(value: &T) -> serde_json::Result<Vec<u8>> {
    json_ser::to_compact_bytes_dyn(&value)
}

/// Serialize `value` to compact JSON text through the workspace's canonical serializer.
#[inline(always)]
pub fn to_compact_json<T: ?Sized + serde::Serialize>(value: &T) -> serde_json::Result<String> {
    json_ser::to_compact_json_dyn(&value)
}

/// Serialize `value` into a `serde_json::Value` through the canonical compact serializer instead
/// of monomorphizing `serde_json::value::Serializer` for every workspace type.
#[inline(always)]
pub fn to_json_value<T: ?Sized + serde::Serialize>(value: &T) -> serde_json::Result<serde_json::Value> {
    json_ser::to_json_value_dyn(&value)
}

/// Drop-in replacement for `serde_json::to_value` routed through the single canonical serializer.
#[inline(always)]
pub fn to_value<T: serde::Serialize>(value: T) -> serde_json::Result<serde_json::Value> {
    json_ser::to_json_value_dyn(&value)
}

#[inline(never)]
fn serialize_pretty_dyn(value: &dyn json_ser::EmitJson, inline_short_numbers: bool) -> serde_json::Result<String> {
    let (bytes, spans) = json_ser::to_compact_with_spans_dyn(value)?;
    bytes_to_pretty(&bytes, &spans, inline_short_numbers)
}

/// Serialize `value` to standard two-space pretty JSON (matching `serde_json::to_string_pretty`
/// byte-for-byte, preserving field order) through the single canonical serializer.
#[inline(always)]
pub fn to_pretty_json<T: ?Sized + serde::Serialize>(value: &T) -> serde_json::Result<String> {
    serialize_pretty_dyn(&value, false)
}

/// Serialize `value` to standard two-space pretty JSON bytes (matching `serde_json::to_vec_pretty`).
#[inline(always)]
pub fn to_pretty_bytes<T: ?Sized + serde::Serialize>(value: &T) -> serde_json::Result<Vec<u8>> {
    serialize_pretty_dyn(&value, false).map(String::into_bytes)
}

/// Lay out a serialized design without reformatting values supplied as raw JSON.
#[inline(always)]
pub(crate) fn pretty_serialized<T: ?Sized + serde::Serialize>(value: &T) -> serde_json::Result<String> {
    serialize_pretty_dyn(&value, true)
}

/// `compact`, serde_json's compact text of a value, laid out for reading and diffing. Text that is
/// not compact JSON comes back laid out as far as it goes, never a panic.
pub fn pretty(compact: &str) -> String {
    layout(compact, usize::MAX, &[], true).unwrap_or_default()
}

/// [`pretty`], or `None` once the laid-out text would pass `budget` bytes. Each line is indented two
/// spaces a level, so text from a file can lay out to many times its size. A caller laying out text
/// it did not write gives a budget.
pub fn pretty_within(compact: &str, budget: usize) -> Option<String> {
    layout(compact, budget, &[], true)
}

fn layout(compact: &str, budget: usize, raw: &[Range<usize>], inline_short_numbers: bool) -> Option<String> {
    let b = compact.as_bytes();
    let mut out = String::with_capacity(compact.len() + compact.len() / 2);
    let mut depth = 0usize;
    let mut i = 0;
    let mut raw = raw.iter().peekable();
    while let Some(&c) = b.get(i) {
        // One step adds at most a string of the input or one indented line, so this stops soon
        // after the budget is passed.
        if out.len() > budget {
            return None;
        }
        while raw.peek().is_some_and(|span| span.end <= i) {
            raw.next();
        }
        if let Some(span) = raw.peek().filter(|span| span.start == i) {
            out.push_str(compact.get(span.start..span.end).unwrap_or_default());
            i = span.end;
            raw.next();
            continue;
        }
        match c {
            b'"' => {
                let end = string_end(b, i);
                out.push_str(compact.get(i..end).unwrap_or_default());
                i = end;
            }
            b'{' | b'[' => {
                let close = if c == b'{' { b'}' } else { b']' };
                if b.get(i + 1) == Some(&close) {
                    out.push_str(if c == b'{' { "{}" } else { "[]" });
                    i += 2;
                } else if inline_short_numbers && let Some(end) = (c == b'[').then(|| short_numbers_end(b, i)).flatten() {
                    out.push_str(&compact.get(i..end).unwrap_or_default().replace(',', ", "));
                    i = end;
                } else {
                    out.push(char::from(c));
                    depth += 1;
                    new_line(&mut out, depth);
                    i += 1;
                }
            }
            b'}' | b']' => {
                depth = depth.saturating_sub(1);
                new_line(&mut out, depth);
                out.push(char::from(c));
                i += 1;
            }
            b',' => {
                out.push(',');
                new_line(&mut out, depth);
                i += 1;
            }
            b':' => {
                out.push_str(": ");
                i += 1;
            }
            _ => {
                // A number or a literal (`true`, `false`, `null`), up to the next structural byte.
                let start = i;
                while b.get(i).is_some_and(|c| !matches!(c, b',' | b'}' | b']' | b':' | b'"' | b'{' | b'[')) {
                    i += 1;
                }
                out.push_str(compact.get(start..i).unwrap_or_default());
            }
        }
    }
    (out.len() <= budget).then_some(out)
}

/// `text` with the whitespace outside its strings taken out (spaces, tabs, line feeds and carriage
/// returns). Keys keep their order, and numbers and strings keep their exact text. For a JSON text
/// that is serde_json's compact text of the same value. Text that is not JSON comes back with the
/// same whitespace taken out, never a panic.
pub fn compact(text: &str) -> String {
    let b = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while let Some(&c) = b.get(i) {
        match c {
            b'"' => {
                let end = string_end(b, i);
                out.push_str(text.get(i..end).unwrap_or_default());
                i = end;
            }
            b' ' | b'\t' | b'\n' | b'\r' => i += 1,
            _ => {
                // Up to the next quote or whitespace byte. Both are ASCII, so the run ends on a
                // character boundary.
                let start = i;
                while b.get(i).is_some_and(|c| !matches!(c, b'"' | b' ' | b'\t' | b'\n' | b'\r')) {
                    i += 1;
                }
                out.push_str(text.get(start..i).unwrap_or_default());
            }
        }
    }
    out
}

/// How deeply `text` nests its lists and objects, counting the brackets outside strings. Laying out
/// text indents each level, so text nested `n` deep lays out to about `n * n` bytes. A caller that
/// lays out text from a file checks this first.
pub fn depth(text: &str) -> usize {
    let b = text.as_bytes();
    let (mut depth, mut deepest) = (0usize, 0usize);
    let mut i = 0;
    while let Some(&c) = b.get(i) {
        match c {
            b'"' => {
                i = string_end(b, i);
                continue;
            }
            b'[' | b'{' => {
                depth += 1;
                deepest = deepest.max(depth);
            }
            b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        i += 1;
    }
    deepest
}

fn new_line(out: &mut String, depth: usize) {
    out.push('\n');
    for _ in 0..depth {
        out.push_str("  ");
    }
}

/// Where the string that opens at `start` ends (just past its closing quote), or the end of the text
/// when it never closes.
fn string_end(b: &[u8], start: usize) -> usize {
    let mut i = start + 1;
    while let Some(&c) = b.get(i) {
        match c {
            b'\\' => i += 2,
            b'"' => return i + 1,
            _ => i += 1,
        }
    }
    b.len()
}

/// Where the list that opens at `start` ends (just past its `]`), when it holds only numbers and
/// at most [`MAX_INLINE`] of them.
fn short_numbers_end(b: &[u8], start: usize) -> Option<usize> {
    let mut count = 1;
    let mut i = start + 1;
    loop {
        match b.get(i)? {
            b']' => return (count <= MAX_INLINE).then_some(i + 1),
            b',' => count += 1,
            c if c.is_ascii_digit() || matches!(c, b'-' | b'+' | b'.' | b'e' | b'E') => {}
            _ => return None,
        }
        i += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn laid_out(v: &Value) -> String {
        pretty(&serde_json::to_string(v).unwrap())
    }

    /// Without a list of numbers the text is serde_json's own pretty text, byte for byte. That
    /// covers nested objects and lists, empty ones, and strings holding quotes, escapes, brackets
    /// and characters outside ASCII.
    #[test]
    fn without_number_lists_the_text_is_serde_jsons_pretty_text() {
        let v = json!({
            "name": "Plate \"A\" {v2} [draft], 1:2",
            "path": "C:\\designs\\plate.sc",
            "notes": ["a,b", "", "\u{2300}20 mm", "\u{1F527}"],
            "empty_list": [],
            "empty_object": {},
            "flags": [true, false, null],
            "features": [{"id": 1, "kind": {"extrude": {"distance": 10.0}}}, {"id": 2, "name": "Sketch2"}],
            "mixed": [1, "two", 3.5],
            "nested": [[{"x": 1}], [[]]]
        });
        assert_eq!(laid_out(&v), serde_json::to_string_pretty(&v).unwrap());
    }

    /// A short list of numbers stays on one line, also inside another list, and every number keeps
    /// serde_json's text.
    #[test]
    fn a_short_list_of_numbers_stays_on_one_line() {
        let v = json!({"text": [1.4749999990191256, -0.0], "axis": [0, 0, 1], "tiny": [1e-12, 2.5e20], "rows": [[1.0, 0.0], [0.0, 1.0]]});
        let expected = "{\n  \"axis\": [0, 0, 1],\n  \"rows\": [\n    [1.0, 0.0],\n    [0.0, 1.0]\n  ],\n  \"text\": [1.4749999990191256, -0.0],\n  \"tiny\": [1e-12, 2.5e+20]\n}";
        assert_eq!(laid_out(&v), expected);
    }

    /// A list of more than [`MAX_INLINE`] numbers keeps one number a line, so changing one of them
    /// changes one line. Exactly [`MAX_INLINE`] stay on one line.
    #[test]
    fn a_long_list_of_numbers_keeps_one_number_a_line() {
        let long: Vec<u32> = (0..=MAX_INLINE as u32).collect();
        let text = laid_out(&json!({ "v": long }));
        // `{`, the key, one line per number, `]` and `}`.
        assert_eq!(text.lines().count(), MAX_INLINE + 5, "{text}");
        let full: Vec<u32> = (0..MAX_INLINE as u32).collect();
        assert_eq!(laid_out(&json!({ "v": full })).lines().count(), 3);
    }

    /// The text reads back as the same value, and laying it out again changes nothing.
    #[test]
    fn the_text_reads_back_as_the_same_value() {
        let v = json!({"a": [1, 2], "b": {"c": [[-1.5e-7, 3], "x,y"], "d": [{"e": [0.1, 0.2, 0.3]}]}, "f": "]]}"});
        let text = laid_out(&v);
        assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), v);
        let again: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(laid_out(&again), text);
    }

    /// Text that is not compact JSON, cut short or with an open string, is laid out as far as it
    /// goes without a panic. Taking its whitespace out never panics either.
    #[test]
    fn broken_text_never_panics() {
        for broken in ["", "[", "{\"a\":[1,2", "\"open", "\"esc\\", "]]}}", "[1,2,", "{\"k\":\"\u{e9}\"", "\u{e9}[1]", " \u{e9} \"x"] {
            let _ = pretty(broken);
            let _ = compact(broken);
        }
    }

    /// Within a budget the text is the same as without one. Past it there is no text, and the layout
    /// stops near the budget instead of finishing.
    #[test]
    fn a_budget_stops_the_layout() {
        let v = json!({"a": [1, 2], "b": [{"c": "d"}, {"e": [[1, 0], [0, 1]]}]});
        let text = serde_json::to_string(&v).unwrap();
        let full = pretty(&text);
        assert_eq!(pretty_within(&text, full.len()).as_deref(), Some(full.as_str()));
        assert_eq!(pretty_within(&text, full.len() - 1), None);
        let wide = format!("[{}0]", "[1,\"x\"],".repeat(100_000));
        assert_eq!(pretty_within(&wide, 1000), None);
    }

    /// The depth counts brackets outside strings only, and broken text never panics.
    #[test]
    fn depth_counts_brackets_outside_strings() {
        assert_eq!(depth("{\"a\": [1, {\"b\": \"[[[{{\"}]}"), 3);
        assert_eq!(depth("[]"), 1);
        assert_eq!(depth("12"), 0);
        assert_eq!(depth(&format!("{}{}", "[".repeat(500), "]".repeat(500))), 500);
        for broken in ["]]]", "[\"open", "\"esc\\", "\u{e9}["] {
            let _ = depth(broken);
        }
    }

    /// Taking the whitespace out of laid-out text gives serde_json's compact text back, also from a
    /// copy with Windows line endings and from serde_json's own pretty text. So laying it out
    /// again gives the same bytes, whatever layout the file had. Spaces inside strings stay.
    #[test]
    fn compact_undoes_any_layout() {
        let v = json!({"name": "a b\tc\r\nd", "pos": [40.0, 6.0], "rows": [[1, 0], [0, 1]], "f": [{"x": "{ [ , ] }"}], "e": {}});
        let compact_text = serde_json::to_string(&v).unwrap();
        let laid_out = pretty(&compact_text);
        assert_eq!(compact(&laid_out), compact_text);
        assert_eq!(compact(&laid_out.replace('\n', "\r\n")), compact_text);
        assert_eq!(compact(&serde_json::to_string_pretty(&v).unwrap()), compact_text);
        assert_eq!(pretty(&compact(&serde_json::to_string_pretty(&v).unwrap())), laid_out);
    }

    #[test]
    fn to_pretty_json_matches_serde_json_byte_for_byte() {
        #[derive(serde::Serialize)]
        struct Sample {
            z_last: [f64; 3],
            a_first: Vec<u32>,
            empty_arr: Vec<u32>,
            nested: serde_json::Value,
            text: String,
        }
        let sample = Sample {
            z_last: [1.5, -0.0, 2.25],
            a_first: vec![1, 2, 3],
            empty_arr: Vec::new(),
            nested: json!({"empty": {}, "flags": [true, false, null]}),
            text: "Quote \"x\" [1,2] \n\t \\ \u{2300}".to_owned(),
        };
        assert_eq!(to_pretty_json(&sample).unwrap(), serde_json::to_string_pretty(&sample).unwrap());
        assert_eq!(to_pretty_bytes(&sample).unwrap(), serde_json::to_vec_pretty(&sample).unwrap());
        assert_eq!(to_value(&sample).unwrap(), serde_json::to_value(&sample).unwrap());
    }

    #[test]
    fn derive_serialize_json_matches_serde_byte_for_byte() {
        use solidcraft_derive::SerializeJson;

        fn ser_doubled<S: serde::Serializer>(v: &u32, s: S) -> Result<S::Ok, S::Error> {
            s.serialize_u32(v.saturating_mul(2))
        }

        #[derive(SerializeJson)]
        #[serde(rename_all = "snake_case")]
        enum UnitKind {
            FastMode,
            #[serde(rename = "best")]
            AccurateMode,
        }

        #[derive(SerializeJson)]
        #[serde(tag = "type", rename_all = "snake_case")]
        enum TaggedKind {
            Empty,
            Box { w: f64, h: f64 },
        }

        #[derive(SerializeJson)]
        #[serde(tag = "t", content = "c", rename_all = "snake_case")]
        enum AdjKind {
            Unit,
            Val(i32),
        }

        #[derive(SerializeJson)]
        struct Record {
            #[serde(rename = "kind")]
            mode: UnitKind,
            #[serde(skip_serializing_if = "Option::is_none")]
            note: Option<String>,
            #[serde(serialize_with = "ser_doubled")]
            doubled: u32,
            #[serde(flatten)]
            tagged: TaggedKind,
            adj: AdjKind,
        }

        let r1 = Record { mode: UnitKind::AccurateMode, note: None, doubled: 4, tagged: TaggedKind::Box { w: 1.5, h: 2.0 }, adj: AdjKind::Val(-7) };
        let got1 = to_compact_json(&r1).unwrap();
        assert_eq!(got1, r#"{"kind":"best","doubled":8,"type":"box","w":1.5,"h":2.0,"adj":{"t":"val","c":-7}}"#);
        assert_eq!(serde_json::from_str::<Value>(&got1).unwrap(), serde_json::from_str::<Value>(&serde_json::to_string(&r1).unwrap()).unwrap());

        let r2 = Record { mode: UnitKind::FastMode, note: Some("hi".into()), doubled: 0, tagged: TaggedKind::Empty, adj: AdjKind::Unit };
        let got2 = to_compact_json(&r2).unwrap();
        assert_eq!(got2, r#"{"kind":"fast_mode","note":"hi","doubled":0,"type":"empty","adj":{"t":"unit"}}"#);
        assert_eq!(serde_json::from_str::<Value>(&got2).unwrap(), serde_json::from_str::<Value>(&serde_json::to_string(&r2).unwrap()).unwrap());
    }

    #[test]
    fn derive_serialize_json_edge_cases_and_declaration_order() {
        use solidcraft_derive::SerializeJson;

        // 1. Variant-level `#[serde(untagged)]` among unit variants must serialize as `null`, not `"Other"`.
        #[derive(SerializeJson)]
        enum MixedUnitUntagged {
            Named,
            #[serde(untagged)]
            Other,
        }
        assert_eq!(to_compact_json(&MixedUnitUntagged::Named).unwrap(), "\"Named\"");
        assert_eq!(to_compact_json(&MixedUnitUntagged::Other).unwrap(), "null");
        assert_eq!(serde_json::to_string(&MixedUnitUntagged::Other).unwrap(), "null");

        // 2. Raw-identifier variants strip `r#` before applying `rename_all` (explicit `rename` unchanged).
        #[derive(SerializeJson)]
        #[serde(rename_all = "snake_case")]
        #[allow(non_camel_case_types)]
        enum RawUnit {
            r#type,
            #[serde(rename = "custom")]
            r#match,
        }
        assert_eq!(to_compact_json(&RawUnit::r#type).unwrap(), "\"type\"");
        assert_eq!(to_compact_json(&RawUnit::r#match).unwrap(), "\"custom\"");

        #[derive(SerializeJson)]
        #[serde(tag = "k", rename_all = "snake_case")]
        #[allow(non_camel_case_types)]
        enum RawTagged {
            r#type { v: i32 },
        }
        assert_eq!(to_compact_json(&RawTagged::r#type { v: 3 }).unwrap(), r#"{"k":"type","v":3}"#);

        // 3. Internally-tagged newtype variant with `serialize_with` turning a scalar into an object.
        fn ser_scalar_as_obj<S: serde::Serializer>(v: &u32, s: S) -> Result<S::Ok, S::Error> {
            use serde::ser::SerializeMap;
            let mut m = s.serialize_map(Some(1))?;
            m.serialize_entry("val", v)?;
            m.end()
        }

        #[derive(SerializeJson)]
        #[serde(tag = "kind", rename_all = "snake_case")]
        enum TaggedNewtypeWith {
            Wrapped(#[serde(serialize_with = "ser_scalar_as_obj")] u32),
        }
        let wrapped = TaggedNewtypeWith::Wrapped(42);
        assert_eq!(to_compact_json(&wrapped).unwrap(), r#"{"kind":"wrapped","val":42}"#);
        assert_eq!(serde_json::to_string(&wrapped).unwrap(), r#"{"kind":"wrapped","val":42}"#);

        // 4. Foreign serializer (`serde_json::to_string`) preserves exact declaration order (`z`, `a`, `n`).
        #[derive(SerializeJson)]
        struct Ordered {
            z: i32,
            a: String,
            n: bool,
        }
        let ord = Ordered { z: 1, a: "hi\n\"q\"".into(), n: true };
        assert_eq!(to_compact_json(&ord).unwrap(), r#"{"z":1,"a":"hi\n\"q\"","n":true}"#);
        assert_eq!(serde_json::to_string(&ord).unwrap(), r#"{"z":1,"a":"hi\n\"q\"","n":true}"#);
    }
}
