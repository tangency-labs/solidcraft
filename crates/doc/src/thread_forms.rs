//! A design's threads, as ONE model on the kernel's thread service (`solidcraft_kernel::threads`):
//! a thread is its series, an item of the service's catalogue ([`ThreadItem`]: ISO metric coarse,
//! UNC, Trapezoidal (Tr), BSPP (G), ...), and its designation as the service reads it. Every size,
//! drill, tolerance class, limit of size and groove is the service's, worked out from the rules of
//! the standards. Every rule is the service's too: which series a Thread of a series takes (its
//! family, [`family`]), which size fits a cylinder ([`fit`], [`ScrewThread::fits`]), the drills a
//! tapped hole accepts ([`ScrewThread::drill_range`]), how a designation is spelled and what a
//! groove is at a radius. This module reads a designation through it ([`read_thread`],
//! [`tapped_thread`]) and words its refusals, lists the series and their sizes ([`thread_series`],
//! [`series_sizes`]), and holds a thread's options (hand, tip, the buttress's steep flank). It
//! keeps the series of older threads saved without a form ([`formless_series`]) and the automatic
//! metric sizes used to model them (`fit_saved_metric`). See docs/threads.md.
//!
//! The catalogue's last series, Custom, is a thread off the standards' lists: its designation
//! names its diameter, pitch and profile (`Custom 10x1.5x60`, `Custom Tr20x2.5`, [`custom_designation`]), and the
//! service reads, writes and builds it as any other thread, with no sizes, classes or table drill.
//!
//! A groove is the space between the teeth, in an axial half-plane: a polygon in (r, z), r from the
//! axis, z along it, its walls straight flanks: the service's basic groove ([`ThreadGroove`]),
//! which the screw sweep carries exactly, or a modelled thread's, the service's groove at the
//! middle of its class's tolerances, with the diameter its face is set to first
//! ([`ScrewThread::modelled_groove`], [`ScrewThread::modelled_crest_diameter`]). Its width and
//! extents at a radius, its section for the sweep and its place along a taper are the service's
//! (`solidcraft_kernel::threads::groove_width`, `groove_section`, `groove_at_major`, ...).

use serde::{Deserialize, Serialize};
use solidcraft_kernel::threads as kernel_threads;
use solidcraft_kernel::threads::{CatalogueThread, TapDrillFrom, ThreadClass, ThreadDimensions, ThreadRefusal};
pub use solidcraft_kernel::threads::{CustomProfile, FitRule, ThreadFamily, ThreadGroove, ThreadGroup, ThreadItem, ThreadSide};

/// Which way a thread turns.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadHand {
    #[default]
    Right,
    Left,
    /// A right- and a left-handed groove crossing on one face (a reversing screw).
    Both,
}

/// Which way the steep (load) flank of a buttress screw's teeth faces along the thread: towards
/// the thread's end (the way its axis points) or its start. A nut cut with the same setting mates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SteepFlank {
    Start,
    #[default]
    End,
}

/// Which of the thread's free ends are chamfered (ISO 4753's chamfered end).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadTip {
    /// Every end as cut.
    #[default]
    None,
    /// The end the thread starts from, which must be free.
    Start,
    /// Every free end the thread reaches.
    Both,
    /// Only the end opposite the start, which must be free.
    End,
}

/// For `skip_serializing_if`: a field at its default is left out of the saved document.
pub fn is_default<T: Default + PartialEq>(t: &T) -> bool {
    *t == T::default()
}

pub fn one_start() -> u32 {
    1
}

pub fn is_one_start(n: &u32) -> bool {
    *n == 1
}

/// The series a thread takes when it names none: ISO metric coarse, as a thread with no form
/// always was. A Thread with no designation is sized from its sizes.
pub fn default_series() -> ThreadItem {
    ThreadItem::IsoMetricCoarse
}

/// For `skip_serializing_if`: the default series is left out of the saved document.
pub fn is_default_series(item: &ThreadItem) -> bool {
    *item == default_series()
}

/// The family a series stands in, the thread service's (its catalogue item's `family`): ISO metric
/// for ISO metric coarse and fine, Unified for UNC, UNF, UNEF, UN and UNS; none for every other
/// series. A Thread of a series takes a designation of its own series or of another of its family
/// (`1/4-28 UNF` on a Thread of UNC), and no other; a Unified callout is kept as written.
pub fn family(series: ThreadItem) -> Option<ThreadFamily> {
    kernel_threads::item(series).family
}

/// Whether a series is Custom: a thread off the standards' lists, made from its designation alone
/// ([`custom_designation`]), with no sizes to fit a face from, no classes and no table drill.
pub fn is_custom(series: ThreadItem) -> bool {
    series == ThreadItem::Custom
}

/// The refusal of a Thread of the Custom series with no designation: the series lists no sizes to
/// fit its face from ([`fit`]).
pub const CUSTOM_NEEDS_DESIGNATION: &str =
    "a custom thread needs its profile, diameter and pitch: give its designation (`Custom 10x1.5x60` for a 60° V, `Custom Tr20x2.5`)";

/// A custom thread's designation as the thread service writes it
/// (`solidcraft_kernel::threads::custom_designation`): a V's `Custom <d>x<P>x<angle>`, another
/// profile's `Custom <symbol><d>x<P>`, the numbers in millimetres and degrees without trailing
/// zeros, such as `Custom 10x1.5x60`, `Custom Tr20x2.5` or `Custom Acme25.4x5.08`. Its hand and
/// starts are the Thread's options, not the designation's.
/// The service refuses numbers its rules reject (an angle off 20 to 90°, a pitch too coarse for
/// the diameter), saying why.
pub fn custom_designation(profile: CustomProfile, diameter: f64, pitch: f64) -> Result<String, String> {
    kernel_threads::custom_designation(profile, diameter, pitch).map_err(|why| custom_refusal(&why))
}

/// A custom thread's profile, major diameter and pitch (mm), as the thread service reads its
/// designation in any case and spacing (`custom tr 20 x 2.5`): the profile its reading names
/// (`CatalogueThread::custom`, a V at the angle read). None for a designation the service reads as
/// no custom thread, or refuses.
pub fn custom_parts(designation: &str) -> Option<(CustomProfile, f64, f64)> {
    let thread = read_thread(designation).ok()?;
    Some((thread.custom?, thread.major_diameter, thread.pitch))
}

/// One slot (diameter, pitch, or V angle) of a custom thread designation: either a literal number
/// (millimetres for lengths, degrees for angles) or an authored parameter expression.
#[derive(Clone, Debug, PartialEq)]
pub enum CustomSlot {
    Literal(f64),
    Expr(String),
}

/// The parsed profile and slots of a custom thread designation — either a literal designation
/// (`Custom 10x1.5x60`, `Custom Tr20x2.5`) or a parametric words expression (`'Custom ' +
/// number((ScrewDiameter + 0 mm) / 1 mm, 6) + 'x2x60'`).
#[derive(Clone, Debug, PartialEq)]
pub struct CustomExprParts {
    /// For V profiles with a literal angle, `CustomProfile::V(angle_deg)`; for V profiles with an
    /// expression angle, `CustomProfile::V(60.0)` with `angle = Some(CustomSlot::Expr(_))`;
    /// otherwise the named profile (`Trapezoidal`, `Acme`, `MetricButtress`, `InchButtress`, `Square`).
    pub profile: CustomProfile,
    pub diameter: CustomSlot,
    pub pitch: CustomSlot,
    pub angle: Option<CustomSlot>,
}

/// Build the evaluated literal custom thread designation and the authored designation (a words
/// expression when any of `diameter_expr`, `pitch_expr`, or `angle_expr` is `Some`, else the
/// literal designation). Length expressions are coerced to millimetres via `((expr) + 0 mm) / 1 mm`
/// so both unitless and length parameters resolve consistently in millimetres across design units
/// and unit-kind changes; leading `=` formula markers, inline definitions, and spaced inch/foot
/// unit marks are normalised, and the authored expression is validated through `doc.eval_words`.
pub fn custom_expr_designation(
    doc: &crate::Document,
    profile: CustomProfile,
    diameter: f64,
    diameter_expr: Option<&str>,
    pitch: f64,
    pitch_expr: Option<&str>,
    angle_expr: Option<&str>,
) -> Result<(String, String), String> {
    let evaluated = custom_designation(profile, diameter, pitch)?;
    if diameter_expr.is_none() && pitch_expr.is_none() && angle_expr.is_none() {
        return Ok((evaluated.clone(), evaluated));
    }
    let length_term = |raw: &str| {
        let body = normalize_unit_marks(expr_body(raw));
        if is_simple_atom(&body) { format!("number(({body} + 0 mm) / 1 mm, 6)") } else { format!("number((({body}) + 0 mm) / 1 mm, 6)") }
    };
    let angle_term = |raw: &str| format!("number({}, 6)", normalize_unit_marks(expr_body(raw)));
    let authored =
        build_custom_expr(profile, diameter, diameter_expr.map(length_term), pitch, pitch_expr.map(length_term), angle_expr.map(angle_term));
    let vals = doc.param_values().0;
    let authored = if doc.eval_words(&authored, &vals).is_ok() { authored } else { evaluated.clone() };
    Ok((evaluated, authored))
}

/// Parse a literal custom designation (`Custom Tr20x2.5`) or a six-place parametric custom words
/// expression (`'Custom ' + number((ScrewDiameter + 0 mm) / 1 mm, 6) + 'x2x60'`) into its profile
/// and slots, recovering user parameter expressions verbatim. Hand-authored expressions using a
/// different `number(...)` precision (such as `number(D, 0)`) return `None` so their precision is
/// left untouched.
pub fn custom_expr_parts(designation: &str) -> Option<CustomExprParts> {
    if let Some((profile, diameter, pitch)) = custom_parts(designation) {
        let angle = match profile {
            CustomProfile::V(a) => Some(CustomSlot::Literal(a)),
            _ => None,
        };
        return Some(CustomExprParts { profile, diameter: CustomSlot::Literal(diameter), pitch: CustomSlot::Literal(pitch), angle });
    }
    parse_custom_expr(designation)
}

fn six_places(value: f64) -> String {
    let text = format!("{value:.6}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Strip a leading formula marker (`=expr`) or inline parameter definition (`name = expr`) so the
/// expression body can be embedded inside `number(...)`.
fn expr_body(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed.starts_with('=') {
        return crate::expr::without_formula_marker(trimmed).trim();
    }
    crate::expr::definition(trimmed).map_or(trimmed, |(_, rhs)| rhs.trim())
}

/// Normalize inch (`"`) and foot (`'`) unit marks in a numeric expression so `text_params`'s
/// `number(...)` scanner accepts them (closing up `0.01 "` to `0.01"` and spelling standalone marks
/// as `in` / `ft`).
fn normalize_unit_marks(expr: &str) -> String {
    let mut out = String::with_capacity(expr.len());
    for c in expr.chars() {
        if c == '"' || c == '\'' {
            let trimmed_len = out.trim_end_matches(char::is_whitespace).len();
            let after_num = out.get(..trimmed_len).and_then(|s| s.chars().last()).is_some_and(|ch| ch.is_ascii_digit() || ch == '.');
            if after_num {
                out.truncate(trimmed_len);
                out.push(c);
            } else {
                if !out.ends_with(char::is_whitespace) && !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(if c == '"' { "in" } else { "ft" });
            }
        } else {
            out.push(c);
        }
    }
    out
}

enum CustomExprPart {
    Literal(String),
    Term(String),
}

fn is_simple_atom(s: &str) -> bool {
    let bare = !s.is_empty() && s.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_') && s.chars().all(|c| c.is_alphanumeric() || c == '_');
    bare || has_outer_parens(s)
}

fn has_outer_parens(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() < 2 || bytes.first() != Some(&b'(') || bytes.last() != Some(&b')') {
        return false;
    }
    let mut depth = 0usize;
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 && i + 1 < bytes.len() {
                    return false;
                }
            }
            _ => {}
        }
    }
    depth == 0
}

fn build_custom_expr(
    profile: CustomProfile,
    diameter: f64,
    diameter_term: Option<String>,
    pitch: f64,
    pitch_term: Option<String>,
    angle_term: Option<String>,
) -> String {
    let prefix = match profile {
        CustomProfile::V(_) => "Custom ",
        CustomProfile::Trapezoidal => "Custom Tr",
        CustomProfile::Acme => "Custom Acme",
        CustomProfile::MetricButtress => "Custom S",
        CustomProfile::InchButtress => "Custom Butt",
        CustomProfile::Square => "Custom Square",
    };
    let mut parts = Vec::new();
    parts.push(CustomExprPart::Literal(prefix.to_string()));
    match diameter_term {
        Some(t) => parts.push(CustomExprPart::Term(t)),
        None => parts.push(CustomExprPart::Literal(six_places(diameter))),
    }
    parts.push(CustomExprPart::Literal("x".to_string()));
    match pitch_term {
        Some(t) => parts.push(CustomExprPart::Term(t)),
        None => parts.push(CustomExprPart::Literal(six_places(pitch))),
    }
    if let CustomProfile::V(angle_deg) = profile {
        parts.push(CustomExprPart::Literal("x".to_string()));
        match angle_term {
            Some(t) => parts.push(CustomExprPart::Term(t)),
            None => parts.push(CustomExprPart::Literal(six_places(angle_deg))),
        }
    }
    let mut terms = Vec::new();
    let mut literal = String::new();
    let flush = |literal: &mut String, terms: &mut Vec<String>| {
        if !literal.is_empty() {
            terms.push(format!("'{literal}'"));
            literal.clear();
        }
    };
    for part in parts {
        match part {
            CustomExprPart::Literal(s) => literal.push_str(&s),
            CustomExprPart::Term(t) => {
                flush(&mut literal, &mut terms);
                terms.push(t);
            }
        }
    }
    flush(&mut literal, &mut terms);
    terms.join(" + ")
}

enum ParsedCustomTerm {
    Text(String),
    Number(String),
}

fn tokenize_custom_expr(s: &str) -> Option<Vec<ParsedCustomTerm>> {
    let cs: Vec<(usize, char)> = s.char_indices().collect();
    let at = |i: usize| cs.get(i).map_or(s.len(), |x| x.0);
    let mut out = Vec::new();
    let mut i = 0;
    let mut want_term = true;
    while let Some(&(_, c)) = cs.get(i) {
        if c.is_whitespace() {
            i += 1;
        } else if !want_term {
            if c != '+' {
                return None;
            }
            want_term = true;
            i += 1;
        } else if c == '\'' || c == '"' {
            let mut text = String::new();
            i += 1;
            loop {
                match cs.get(i).map(|x| x.1) {
                    None => return None,
                    Some(d) if d == c && cs.get(i + 1).is_some_and(|x| x.1 == c) => {
                        text.push(c);
                        i += 2;
                    }
                    Some(d) if d == c => {
                        i += 1;
                        break;
                    }
                    Some(d) => {
                        text.push(d);
                        i += 1;
                    }
                }
            }
            out.push(ParsedCustomTerm::Text(text));
            want_term = false;
        } else if c.is_alphabetic() || c == '_' {
            let start = i;
            while cs.get(i).is_some_and(|x| x.1.is_alphanumeric() || x.1 == '_') {
                i += 1;
            }
            let word = s.get(at(start)..at(i))?;
            if word != "number" {
                return None;
            }
            while cs.get(i).is_some_and(|x| x.1.is_whitespace()) {
                i += 1;
            }
            if !cs.get(i).is_some_and(|x| x.1 == '(') {
                return None;
            }
            i += 1;
            let arg_start = i;
            let mut depth = 0usize;
            let mut end = i;
            while let Some(&(_, ch)) = cs.get(end) {
                match ch {
                    '(' => depth += 1,
                    ')' if depth == 0 => break,
                    ')' => depth -= 1,
                    ',' if depth == 0 => break,
                    '\'' | '"' if end > i && cs.get(end - 1).is_some_and(|x| x.1.is_ascii_digit() || x.1 == '.') => {}
                    '\'' | '"' => return None,
                    _ => {}
                }
                end += 1;
            }
            let inner = s.get(at(arg_start)..at(end))?.trim();
            if inner.is_empty() {
                return None;
            }
            let mut close = end;
            // Only recover `number(..., 6)` terms authored at six places so hand-authored
            // expressions with custom rounding (such as `number(D, 0)`) stay untouched.
            if !cs.get(close).is_some_and(|x| x.1 == ',') {
                return None;
            }
            close += 1;
            while cs.get(close).is_some_and(|x| x.1.is_whitespace()) {
                close += 1;
            }
            let d_start = close;
            while cs.get(close).is_some_and(|x| x.1.is_ascii_digit()) {
                close += 1;
            }
            if s.get(at(d_start)..at(close)) != Some("6") {
                return None;
            }
            while cs.get(close).is_some_and(|x| x.1.is_whitespace()) {
                close += 1;
            }
            if !cs.get(close).is_some_and(|x| x.1 == ')') {
                return None;
            }
            out.push(ParsedCustomTerm::Number(inner.to_string()));
            i = close + 1;
            want_term = false;
        } else {
            return None;
        }
    }
    if want_term || !out.iter().any(|t| matches!(t, ParsedCustomTerm::Number(_))) {
        return None;
    }
    Some(out)
}

fn unwrap_mm_expr(inner: &str) -> String {
    fn strip_parens(s: &str) -> &str {
        if has_outer_parens(s) { s.get(1..s.len() - 1).unwrap_or(s).trim() } else { s }
    }
    let trimmed = inner.trim();
    let Some(before_div) = trimmed.strip_suffix("/ 1 mm").or_else(|| trimmed.strip_suffix("/ (1 mm)")).map(str::trim) else {
        return trimmed.to_string();
    };
    let unwrapped = strip_parens(before_div);
    if let Some(before_zero) = unwrapped.strip_suffix("+ 0 mm").map(str::trim) {
        strip_parens(before_zero).to_string()
    } else {
        unwrapped.to_string()
    }
}

fn parse_custom_expr(designation: &str) -> Option<CustomExprParts> {
    let terms = tokenize_custom_expr(designation)?;
    let mut iter = terms.into_iter();
    let ParsedCustomTerm::Text(head) = iter.next()? else { return None };
    let trimmed_head = head.trim_start();
    let prefix = trimmed_head.get(..6)?;
    if !prefix.eq_ignore_ascii_case("custom") {
        return None;
    }
    let after_custom = trimmed_head.get(6..)?;
    if !after_custom.starts_with(char::is_whitespace) {
        return None;
    }
    let rest = after_custom.trim_start();
    let letters = rest.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(rest.len());
    let (symbol, first_tail) = rest.split_at_checked(letters)?;
    let named_profile = match symbol.to_ascii_lowercase().as_str() {
        "" => None,
        "tr" => Some(CustomProfile::Trapezoidal),
        "acme" => Some(CustomProfile::Acme),
        "s" => Some(CustomProfile::MetricButtress),
        "butt" => Some(CustomProfile::InchButtress),
        "square" => Some(CustomProfile::Square),
        _ => return None,
    };

    let mut slots: Vec<CustomSlot> = Vec::new();
    let mut current_lit = String::new();
    let push_lit = |buf: &mut String, slots: &mut Vec<CustomSlot>| -> Option<()> {
        let s = buf.trim();
        if !s.is_empty() {
            let n: f64 = s.replace(',', ".").parse().ok()?;
            if !n.is_finite() || n <= 0.0 {
                return None;
            }
            slots.push(CustomSlot::Literal(n));
            buf.clear();
        }
        Some(())
    };
    let feed_text = |text: &str, buf: &mut String, slots: &mut Vec<CustomSlot>| -> Option<()> {
        for (idx, piece) in text.split(['x', 'X', '×']).enumerate() {
            if idx > 0 {
                push_lit(buf, slots)?;
            }
            buf.push_str(piece);
        }
        Some(())
    };
    feed_text(first_tail, &mut current_lit, &mut slots)?;
    for term in iter {
        match term {
            ParsedCustomTerm::Text(t) => feed_text(&t, &mut current_lit, &mut slots)?,
            ParsedCustomTerm::Number(expr) => {
                if !current_lit.trim().is_empty() {
                    return None;
                }
                current_lit.clear();
                slots.push(CustomSlot::Expr(expr));
            }
        }
    }
    push_lit(&mut current_lit, &mut slots)?;

    let length_slot = |slot: CustomSlot| match slot {
        CustomSlot::Literal(n) => CustomSlot::Literal(n),
        CustomSlot::Expr(e) => CustomSlot::Expr(unwrap_mm_expr(&e)),
    };
    match (named_profile, slots.as_slice().len()) {
        (None, 3) => {
            let mut s = slots.into_iter();
            let diameter = length_slot(s.next()?);
            let pitch = length_slot(s.next()?);
            let angle_slot = s.next()?;
            let profile = match &angle_slot {
                CustomSlot::Literal(a) => CustomProfile::V(*a),
                CustomSlot::Expr(_) => CustomProfile::V(60.0),
            };
            Some(CustomExprParts { profile, diameter, pitch, angle: Some(angle_slot) })
        }
        (Some(profile), 2) => {
            let mut s = slots.into_iter();
            let diameter = length_slot(s.next()?);
            let pitch = length_slot(s.next()?);
            Some(CustomExprParts { profile, diameter, pitch, angle: None })
        }
        _ => None,
    }
}

/// The thread service's refusal of a custom thread's numbers ([`custom_designation`]), worded for
/// the user.
fn custom_refusal(why: &ThreadRefusal) -> String {
    match why {
        ThreadRefusal::NotFinite { what } => format!("a custom thread's {what} is not a number"),
        ThreadRefusal::OutOfRange { what, value, above, up_to } => {
            format!("a custom thread's {what} {} is out of range (over {} and up to {})", show(*value), show(*above), show(*up_to))
        }
        ThreadRefusal::Invalid { why } => why.clone(),
        other => refusal(&series_name(ThreadItem::Custom), other),
    }
}

/// The longest designation, class or series name read, in bytes: longer text is refused before it
/// is read.
const MAX_TEXT: usize = 128;

/// Every series of the thread service's catalogue, in its order, with the catalogue's name for it
/// (`ISO metric coarse (M)`, `UNC`, `BSPT (R, Rp, Rc)`): what the Series lists offer.
pub fn thread_series() -> Vec<(ThreadItem, String)> {
    kernel_threads::items().into_iter().map(|i| (i.item, i.name)).collect()
}

/// The catalogue's sizes of a series by their designations, in its order (by major diameter, then
/// from the coarsest pitch): what the Size lists offer and automatic sizing picks from ([`fit`]).
pub fn series_sizes(item: ThreadItem) -> Vec<String> {
    kernel_threads::designations(item)
}

/// The catalogue's name for a series (`UNC`, `ISO metric coarse (M)`).
pub fn series_name(item: ThreadItem) -> String {
    kernel_threads::item(item).name
}

/// A series' key, as a design saves it and the commands take it (`iso_metric_coarse`, `unc`).
pub fn series_key(item: ThreadItem) -> String {
    match serde_json::to_value(item) {
        Ok(serde_json::Value::String(key)) => key,
        _ => String::new(),
    }
}

/// The series a name means: its key (`unc`, `iso_metric_coarse`, `bspp_g`) or the catalogue's name
/// for it (`UNC`, `BSPP (G)`), in any case, with spaces around it. None for any other text.
pub fn series_from_name(name: &str) -> Option<ThreadItem> {
    let name = name.trim();
    if name.is_empty() || name.len() > MAX_TEXT {
        return None;
    }
    serde_json::from_value(serde_json::Value::String(name.to_ascii_lowercase()))
        .ok()
        .or_else(|| kernel_threads::items().into_iter().find(|i| i.name.eq_ignore_ascii_case(name)).map(|i| i.item))
}

/// The series of the thread a designation names, as the service reads it. None where it reads none.
pub fn series_of(designation: &str) -> Option<ThreadItem> {
    read_thread(designation).ok().map(|t| t.series)
}

/// The series the last release's `unified` thread form held, its own first (UNC, UNF, UNEF, UN and
/// UNS): history, as that release read them. It refused a Thread saved with no form whose
/// designation named one of them, as metric ([`formless_series`]).
pub const UNIFIED_FORM_SERIES: &[ThreadItem] = &[ThreadItem::Unc, ThreadItem::Unf, ThreadItem::Unef, ThreadItem::UnConstantPitch, ThreadItem::Uns];

/// The series the last release read a Thread saved with no form in, from the `words` its
/// designation came to: the series of the thread they name, but never a Unified one
/// ([`UNIFIED_FORM_SERIES`]), which it refused as metric; else ISO metric coarse. History, as that
/// release read them: the series an older design's formless Thread opens in, and, while its
/// designation is a text parameter or expression, the one it is built in on each rebuild, from the
/// words that designation comes to then (a Thread's `series_from_designation`).
pub fn formless_series(words: Option<&str>) -> ThreadItem {
    words.and_then(series_of).filter(|item| !UNIFIED_FORM_SERIES.contains(item)).unwrap_or_else(default_series)
}

/// A thread as the thread service reads its designation: what every thread tool works from (a
/// Thread feature, a tapped hole, automatic sizing, a drawing's thread lines). [`read_thread`].
#[derive(Clone, Debug, PartialEq)]
pub struct ScrewThread {
    /// The series it stands in.
    pub series: ThreadItem,
    /// The catalogue's group of its series.
    pub group: ThreadGroup,
    /// The service's designation of it, the one spelling that finds it again, naming the size
    /// alone (`M8`, `1/4-20 UNC`): no lead, hand or class.
    pub designation: String,
    /// The tolerance class the designation read writes after the size (`2A` of `1/4-20 UNC-2A`,
    /// `6g` of `M8x1-6g`), as the thread's classes name it; none where it writes none.
    pub class: Option<String>,
    /// Whether the designation read ends in `LH`: a left-hand thread (`M8x1-LH`).
    pub left_hand: bool,
    /// The basic major diameter (mm); a taper thread's as the service names it (NPT's: the pipe's
    /// outside diameter).
    pub major_diameter: f64,
    /// The pitch (mm).
    pub pitch: f64,
    /// The starts the designation names: 1, or its lead over its pitch where it gives the lead
    /// (`M16xPh3P1.5`, `Tr40x14(P7)`: 2).
    pub starts: u32,
    /// The taper on the diameter (1/16 for R, Rc, NPT and NPTF); none for a parallel thread.
    pub taper: Option<f64>,
    /// The included angle of its flanks (degrees), where its standard states one.
    pub included_angle: Option<f64>,
    /// Its basic dimensions in millimetres, as the service gives them.
    pub dimensions_mm: ThreadDimensions,
    /// The tolerance classes the service gives it, each with its side; empty where its standard
    /// gives none.
    pub classes: Vec<ThreadClass>,
    /// A custom thread's profile (the Custom series), as the service reads its designation, a V
    /// at the angle read; none for every other thread.
    pub custom: Option<CustomProfile>,
}

/// The thread a designation names, as the thread service reads it: the catalogue's spelling
/// (`M8`, `1/4-20 UNC`, `R 1/2`) or any its families read (`M8x1.25`, `1-1/8-7 UNC`, a custom
/// `M7x0.9`, `Rc 1/2`, a lead `M16xPh3P1.5`, a class `1/4-20 UNC-2A`, a hand `M8x1-LH`), the
/// class after a hyphen or ISO 965-1's dash (`M20 × 2 – 5H`). The refusal is the service's,
/// worded: among them, for an ISO metric size whose class-shaped end is no class (`M8-5g`) or
/// repeats one class (`M8-6g6g`), that it is none, and for a Unified callout whose symbol names
/// another series than its size's (`1/4-20 UNF`), that the size is no size of that series.
pub fn read_thread(designation: &str) -> Result<ScrewThread, String> {
    let text = designation.trim();
    if text.is_empty() {
        return Err("a thread needs a designation".into());
    }
    if text.len() > MAX_TEXT {
        return Err(format!("unknown thread `{}…`: a designation is at most {MAX_TEXT} characters", shown(text)));
    }
    kernel_threads::find(text).map(ScrewThread::of).map_err(|why| refusal(text, &why))
}

/// The refusal of a written ISO metric class that is none: the classes each side takes.
fn not_a_class_why(class: &str) -> String {
    format!(
        "`{class}` is not an ISO 965-1 tolerance class: a shaft takes e, f, g or h, such as 6g, 4h or 5g6g (pitch diameter grade 3 to 9, then major diameter grade 4, 6 or 8); a hole takes G or H, such as 6H or 5H6H (grades 4 to 8); a class the same for both diameters is written once (6g, not 6g6g)"
    )
}

/// The thread a tapped hole's designation names ([`read_thread`]): one with an internal side, as
/// a hole takes it (`R 1/2` is a shaft's: its hole is `Rc 1/2`). It names the size alone: a class
/// written after it (`M8-6H`) is refused, the class going in the hole's `thread_class`.
pub fn tapped_thread(designation: &str) -> Result<ScrewThread, String> {
    let thread = read_thread(designation)?;
    thread.check_side(true)?;
    if let Some(class) = &thread.class {
        return Err(format!(
            "unknown tapped thread `{}`: a tapped hole's `thread` is its size alone, such as `{}`; give the class as `thread_class` ({class})",
            shown(designation.trim()),
            thread.designation
        ));
    }
    Ok(thread)
}

impl ScrewThread {
    fn of(found: CatalogueThread) -> ScrewThread {
        ScrewThread {
            series: found.item,
            group: found.group,
            major_diameter: found.dimensions_mm.major,
            pitch: found.dimensions_mm.pitch,
            // As the service reads a designation that gives the lead.
            starts: found.starts.max(1),
            taper: found.form.taper,
            included_angle: found.form.included_angle,
            dimensions_mm: found.dimensions_mm,
            classes: found.classes,
            class: found.class,
            left_hand: found.left_hand,
            designation: found.designation,
            custom: found.custom,
        }
    }

    /// Whether the thread is made on a side: it has a class of the side, or its standard gives it
    /// no class at all (it is made both ways). An R thread is a shaft's (its hole is Rc), an Rp,
    /// Rc or STI thread a hole's.
    pub fn takes_side(&self, internal: bool) -> bool {
        let side = side_of(internal);
        self.classes.is_empty() || self.classes.iter().any(|c| c.side == side)
    }

    /// [`takes_side`](Self::takes_side), with the refusal: `R 1/2` is an external thread, not a
    /// hole's; a hole takes `Rc 1/2`, the thread of the same size and form among the series' sizes
    /// on that side as the service lists them (`solidcraft_kernel::threads::designations_on`). An
    /// ISO 7-1 thread's also says how the standard names its sides: an internal taper thread is Rc,
    /// an external one R, and Rp is an internal thread.
    pub fn check_side(&self, internal: bool) -> Result<(), String> {
        if self.takes_side(internal) {
            return Ok(());
        }
        let (made, place) = if internal { ("an external", "a hole") } else { ("an internal", "a shaft") };
        let same =
            |t: &ScrewThread| (t.major_diameter - self.major_diameter).abs() <= 1e-9 && (t.pitch - self.pitch).abs() <= 1e-9 && t.taper == self.taper;
        let other = kernel_threads::designations_on(self.series, side_of(internal))
            .into_iter()
            .find(|other| *other != self.designation && read_thread(other).is_ok_and(|t| t.takes_side(internal) && same(&t)));
        let instead = other.map(|other| format!("; {place} takes `{other}`")).unwrap_or_default();
        let iso_7_1 = match (self.series, self.designation.starts_with("Rp ")) {
            (ThreadItem::BsptR, true) => "; Rp is an internal thread (ISO 7-1); an external pipe thread is R (taper, ISO 7-1) or G (ISO 228-1)",
            (ThreadItem::BsptR, false) if internal => ": an internal taper thread is Rc (ISO 7-1)",
            (ThreadItem::BsptR, false) => ": an external taper thread is R (ISO 7-1)",
            _ => "",
        };
        Err(format!("`{}` is {made} thread, not {place}'s{instead}{iso_7_1}", self.designation))
    }

    /// The tolerance classes the service gives the thread on one side, in its order: `6H` and `2B`
    /// in a hole, `6g` and `2A` on a shaft. A pipe thread's one tolerance a side (the service names
    /// it `internal` or `external`) is no class to choose and is left out
    /// ([`unlettered_class`](Self::unlettered_class)). Empty where its standard gives none.
    pub fn classes_on(&self, internal: bool) -> Vec<String> {
        let side = side_of(internal);
        self.classes.iter().filter(|c| c.side == side && !unlettered(&c.name)).map(|c| c.name.clone()).collect()
    }

    /// The one tolerance the thread's standard gives a side with no class letter, as the service
    /// names it (`internal` or `external`), where the service gives it limits of size: a G hole's
    /// (ISO 228-1 gives an internal G thread one tolerance, and an external one class A or B), an
    /// Rp hole's (ISO 7-1), an NPSL thread's on either side. It is no class to choose
    /// ([`classes_on`](Self::classes_on) leaves it out), but a Thread takes it as its class, and a
    /// modelled one is then made at its middle, as in any class. None for a side with lettered
    /// classes, and for a taper thread's tolerance (R, Rc, NPT), which is gauged and has no limits
    /// of size.
    pub fn unlettered_class(&self, internal: bool) -> Option<String> {
        let side = side_of(internal);
        self.classes.iter().filter(|c| c.side == side && unlettered(&c.name)).map(|c| c.name.clone()).find(|name| self.takes_class(name, internal))
    }

    /// Whether the thread takes `class` on one side, as written: one of
    /// [`classes_on`](Self::classes_on), or another the service works out limits for
    /// ([`takes_class`](Self::takes_class)), such as a side's one tolerance with no class letter
    /// ([`unlettered_class`](Self::unlettered_class)). The refusal names those it lists, or that
    /// one tolerance; for an ISO metric or a Unified class of the other side it also says what this
    /// side takes, as ISO 965-1 and ASME B1.1 write it (e, f, g or h for a shaft and G or H for a
    /// hole; A for a shaft, B for a hole).
    pub fn check_class(&self, class: &str, internal: bool) -> Result<(), String> {
        let offered = self.classes_on(internal);
        if offered.iter().any(|c| c == class) || self.takes_class(class, internal) {
            return Ok(());
        }
        let place = if internal { "in a hole" } else { "on a shaft" };
        let why = match (offered.is_empty(), self.unlettered_class(internal)) {
            (true, Some(one)) => format!(
                "`{}` {place} takes class {one}, not {}: its standard gives {} one tolerance, with no class letter",
                self.designation,
                shown(class),
                if internal { "a hole" } else { "a shaft" }
            ),
            (true, None) => format!("`{}` {place} takes no tolerance class", self.designation),
            (false, _) => format!("`{}` {place} takes class {}, not {}", self.designation, or_list(&offered), shown(class)),
        };
        Err(why + &self.other_side_hint(class, internal, &offered))
    }

    /// [`check_class`](Self::check_class) for a tapped hole, the thread's internal side, its refusal
    /// worded as a tapped hole's: an ISO metric tapped hole's class is one of the ISO 965-1 classes
    /// the service gives the size, a Unified one's one of the ASME B1.1 classes, and a thread the
    /// service gives no internal class has no tolerance class. A hole whose standard gives it one
    /// tolerance with no class letter ([`unlettered_class`](Self::unlettered_class): a G or Rp
    /// hole's `internal`), and another series, are refused as `check_class` refuses them.
    pub fn check_tapped_class(&self, class: &str) -> Result<(), String> {
        let offered = self.classes_on(true);
        if offered.iter().any(|c| c == class) || self.takes_class(class, true) {
            return Ok(());
        }
        let why = match (offered.is_empty(), family(self.series)) {
            (true, _) if self.unlettered_class(true).is_some() => return self.check_class(class, true),
            (true, _) => format!("a {} tapped hole has no tolerance class", self.designation),
            (false, Some(ThreadFamily::IsoMetric)) => {
                format!("an ISO metric tapped hole's class is {} (ISO 965-1), not {}", or_list(&offered), shown(class))
            }
            (false, Some(ThreadFamily::Unified)) => {
                format!("a Unified tapped hole's class is {} (ASME B1.1), not {}", or_list(&offered), shown(class))
            }
            (false, None) => return self.check_class(class, true),
        };
        Err(why + &self.other_side_hint(class, true, &offered))
    }

    /// Whether the thread takes `class` on one side beyond [`classes_on`](Self::classes_on): one the
    /// thread service works out limits for, as it does for an ISO metric thread's any ISO 965-1 class
    /// of that side (`5H6H`, a pitch diameter class then a crest diameter class: ISO 965-1:1998 5.2),
    /// which ISO 965-3 does not list among the recommended ones.
    fn takes_class(&self, class: &str, internal: bool) -> bool {
        !class.is_empty() && class_limits_mm(&self.designation, class, internal).is_some()
    }

    /// For an ISO metric or a Unified class of the other side, what this side takes, as ISO 965-1
    /// and ASME B1.1 write it (`; Unified class 2A is for an external thread; this hole needs 1B, 2B
    /// or 3B (ASME B1.1)`), `offered` being this side's classes; empty for any other class.
    fn other_side_hint(&self, class: &str, internal: bool, offered: &[String]) -> String {
        if !self.classes_on(!internal).iter().any(|c| c == class) {
            return String::new();
        }
        let (other, this) = if internal { ("external", "hole") } else { ("internal", "shaft") };
        match family(self.series) {
            Some(ThreadFamily::IsoMetric) => format!(
                "; ISO 965-1 class {class} is for an {other} thread; this {this} needs {} (uppercase for a hole, lowercase for a shaft)",
                if internal { "G or H, such as 6H or 5H6H" } else { "e, f, g or h, such as 6g or 5g6g" }
            ),
            Some(ThreadFamily::Unified) => {
                format!("; Unified class {class} is for an {other} thread; this {this} needs {} (ASME B1.1)", or_list(offered))
            }
            None => String::new(),
        }
    }

    /// The groove between the thread's teeth on one side, the service's basic groove. Refused for a
    /// thread whose form is no polygon (the knuckle thread's round one): it can only be cosmetic.
    pub fn groove(&self, internal: bool) -> Result<ThreadGroove, String> {
        groove(&self.designation, internal).map_err(|why| format!("{why}: a {} thread can only be cosmetic", self.designation))
    }

    /// The groove a modelled thread is cut with on one side, the thread service's
    /// (`solidcraft_kernel::threads::modelled_groove`): at the middle of the tolerances of `class`,
    /// one the thread takes on that side ([`classes_on`](Self::classes_on)), or with no class its
    /// basic groove ([`groove`](Self::groove)). Refused for a class the thread doesn't take there
    /// or one on a taper thread, and for a form that is no polygon (the knuckle thread's): it can
    /// only be cosmetic.
    pub fn modelled_groove(&self, internal: bool, class: Option<&str>) -> Result<ThreadGroove, String> {
        let class = self.class_named(class, internal)?;
        kernel_threads::modelled_groove(&self.designation, side_of(internal), class.as_ref())
            .map_err(|why| self.modelled_refusal(&why, class.as_ref(), internal))
    }

    /// The diameter a modelled thread sets the face it is cut on to before its groove is cut (mm),
    /// the thread service's (`solidcraft_kernel::threads::modelled_crest_diameter`): a shaft's
    /// major diameter, a hole's minor, at the middle of the limits of `class` or with no class the
    /// basic size; a taper thread's basic crest diameter at its gauge plane. Refused as
    /// [`modelled_groove`](Self::modelled_groove) is.
    pub fn modelled_crest_diameter(&self, internal: bool, class: Option<&str>) -> Result<f64, String> {
        let class = self.class_named(class, internal)?;
        let d = kernel_threads::modelled_crest_diameter(&self.designation, side_of(internal), class.as_ref())
            .map_err(|why| self.modelled_refusal(&why, class.as_ref(), internal))?;
        if d.is_finite() && d > 0.0 {
            Ok(d)
        } else {
            Err(format!("the thread service gives `{}` no {} diameter", self.designation, if internal { "minor" } else { "major" }))
        }
    }

    /// The tolerance class named `class` that the thread takes on one side, as the thread service
    /// holds it (one of [`classes_on`](Self::classes_on)); none for no class. The refusal is
    /// [`check_class`](Self::check_class)'s.
    fn class_named(&self, class: Option<&str>, internal: bool) -> Result<Option<ThreadClass>, String> {
        let Some(name) = class else { return Ok(None) };
        self.check_class(name, internal)?;
        let side = side_of(internal);
        match self.classes.iter().find(|c| c.side == side && c.name == name) {
            Some(found) => Ok(Some(found.clone())),
            None => Err(format!("`{}` has no class {}", self.designation, shown(name))),
        }
    }

    /// A refusal of the thread service for a modelled thread, worded: a class of a taper thread
    /// (which is gauged, with no limits of size to take the middle of); a class for the other side,
    /// or one the thread doesn't have, as [`check_class`](Self::check_class) words it; else the
    /// service's refusal, as [`groove`](Self::groove) words it without a class.
    fn modelled_refusal(&self, why: &ThreadRefusal, class: Option<&ThreadClass>, internal: bool) -> String {
        let d = shown(&self.designation);
        let Some(class) = class else {
            return format!("{}: a {d} thread can only be cosmetic", refusal(&self.designation, why));
        };
        let (place, name) = (if internal { "in a hole" } else { "on a shaft" }, shown(&class.name));
        if self.taper.is_some() {
            return format!(
                "`{d}` {place} takes no tolerance class for a modelled thread, not {name}: a taper thread is gauged, not made to a class's limits; leave the class out"
            );
        }
        if let Err(taken) = self.check_class(&class.name, internal) {
            return taken;
        }
        match why {
            ThreadRefusal::ClassNotOffered { .. } | ThreadRefusal::NotFound { .. } => format!("`{d}` {place} has no class {name} to model"),
            _ => format!("{}: no modelled {d} thread in class {name}", refusal(&self.designation, why)),
        }
    }

    /// The radii the thread spans on one side, (inner, outer), from its basic dimensions, the
    /// thread service's (`solidcraft_kernel::threads::span`): an external thread from its root to
    /// its major radius, an internal one from its minor radius to its root, each series' from its
    /// own standard's data (the knuckle thread's from DIN 405's). For a cosmetic thread whose groove
    /// the service doesn't give (a knuckle thread's). The refusal is the service's, worded.
    pub fn span(&self, internal: bool) -> Result<(f64, f64), String> {
        kernel_threads::span(&self.designation, side_of(internal)).map_err(|why| refusal(&self.designation, &why))
    }

    /// The external thread's root radius: the root of its groove, which a modelled thread is cut
    /// to, else (a knuckle thread) the inner radius of its span ([`span`](Self::span)).
    pub fn root_radius(&self) -> Result<f64, String> {
        match self.groove(false) {
            Ok(g) => Ok(g.root_r),
            Err(_) => self.span(false).map(|(root, _)| root),
        }
    }

    /// Whether a face of `diameter` mm on one side takes the thread, by the thread service's rule
    /// (`solidcraft_kernel::threads::fits`): the size of its series that fits the face ([`fit`]),
    /// with the thread itself among the sizes, is one of the thread's major diameter. A face nearer
    /// another size is that size's. The refusal is the service's, worded.
    pub fn fits(&self, internal: bool, diameter: f64) -> Result<bool, String> {
        kernel_threads::fits(&self.designation, side_of(internal), diameter).map_err(|why| refusal(&self.designation, &why))
    }

    /// The thread's designation in full as the thread service spells it
    /// (`solidcraft_kernel::threads::spell`): its size, then the class its designation writes and
    /// `-LH` for a left-hand thread (`M8x1-6g-LH`, `1/4-20 UNC-2A`).
    pub fn spelled(&self) -> Result<String, String> {
        kernel_threads::spell(&self.designation, self.class.as_deref(), self.left_hand).map_err(|why| refusal(&self.designation, &why))
    }

    /// The service's drill for a tapped hole of the thread (mm): the federal handbook H28's drill
    /// for classes 1B and 2B nearest 75% of thread, ISO 2306's drill from its tables or by its
    /// rule for another ISO metric size, the Pg rule's; else its internal minor diameter to 0.001
    /// mm, a taper thread's at its small end, a custom thread's its basic minor diameter.
    pub fn tap_drill(&self) -> Result<f64, String> {
        let drill = kernel_threads::default_tap_drill(&self.designation).map_err(|why| refusal(&self.designation, &why))?;
        if drill.is_finite() && drill > 0.0 { Ok(drill) } else { Err(format!("the thread service gives `{}` no drill", self.designation)) }
    }

    /// Whether the service's drill is a standard's ([`tap_drill`](Self::tap_drill)): a table's or
    /// its family's rule's (the Pg rule), not the minor diameter it falls back on. A custom
    /// thread's never is: its one drill is its basic minor diameter (`TapDrillFrom::BasicMinor`).
    pub fn drill_is_tabulated(&self) -> bool {
        kernel_threads::tap_drills(&self.designation).is_ok_and(|drills| drills.iter().any(|d| d.from != TapDrillFrom::BasicMinor))
    }

    /// The internal thread's minor diameter (mm), a drill under which would leave the tap cutting:
    /// its basic minor diameter, or a taper thread's minor at its small end, which is its drill.
    pub fn minor_diameter(&self) -> Result<f64, String> {
        let drill = self.tap_drill()?;
        Ok(self.minor_or(drill))
    }

    fn minor_or(&self, drill: f64) -> f64 {
        if self.taper.is_some() {
            return drill;
        }
        self.dimensions_mm
            .minor_internal
            .or_else(|| self.groove(true).ok().map(|g| 2.0 * g.crest_r))
            .filter(|m| m.is_finite() && *m > 0.0)
            .unwrap_or(drill)
    }

    /// The drills a tapped hole of the thread accepts (mm), (smallest, largest), the thread
    /// service's (`solidcraft_kernel::threads::tap_drill_range`): the drilled hole is the internal
    /// thread's minor diameter, so in the hole's `class` the class's minor diameter limits (M8 6H:
    /// 6.647 to 6.912 mm, ISO 965-1), with no class from the basic minor diameter to the standard
    /// drill (M8: 6.647 to 6.8 mm), a taper thread from its drill, its minor at its small end, to its
    /// minor at the gauge plane. A class no tapped hole of the thread takes is refused as
    /// [`check_tapped_class`](Self::check_tapped_class) words it.
    pub fn drill_range(&self, class: Option<&str>) -> Result<(f64, f64), String> {
        let class = match class {
            Some(name) => {
                self.check_tapped_class(name)?;
                Some(ThreadClass { name: name.to_string(), side: ThreadSide::Internal })
            }
            None => None,
        };
        let (a, b) = kernel_threads::tap_drill_range(&self.designation, class.as_ref()).map_err(|why| refusal(&self.designation, &why))?;
        if [a, b].iter().all(|d| d.is_finite() && *d > 0.0) {
            Ok((a.min(b), a.max(b)))
        } else {
            Err(format!("the thread service gives `{}` no drill", self.designation))
        }
    }

    /// Whether a hole of `diameter` mm can be tapped to the thread in the hole's `class`
    /// ([`drill_range`](Self::drill_range)); the refusal names the range and the limit the drill
    /// passes: under it the thread's minor diameter; over it the class's largest minor diameter,
    /// with no class the standard drill (a taper thread's minor diameter at its gauge plane).
    pub fn check_drill(&self, diameter: f64, class: Option<&str>) -> Result<(), String> {
        let drill = self.tap_drill()?;
        let (lo, hi) = self.drill_range(class)?;
        let why = if !(diameter.is_finite() && diameter >= lo - 1e-9) {
            "smaller than the thread's minor diameter: the tap cannot cut it".to_string()
        } else if diameter > hi + 1e-9 {
            let limit = match class {
                Some(class) => format!("class {}'s largest minor diameter", shown(class)),
                None if self.taper.is_some() => "the thread's minor diameter at its gauge plane".to_string(),
                None if (hi - drill).abs() <= 1e-9 => "the standard drill".to_string(),
                None => "the thread's minor diameter".to_string(),
            };
            format!("larger than {limit}: too little of the thread would engage")
        } else {
            return Ok(());
        };
        let in_class = class.map(|class| format!(" in class {}", shown(class))).unwrap_or_default();
        Err(format!(
            "a {} tapped hole{in_class} takes a drill from {} to {} mm (the standard drill {} mm): {} mm is {why}",
            self.designation,
            show(lo),
            show(hi),
            show(drill),
            show(diameter)
        ))
    }

    /// The minor diameter limits of an internal class of the thread, (smallest, largest) in mm, as
    /// the service writes them (1/4-20 UNC 2B: 4.9784 to 5.2578): the drills a tapped hole in the
    /// class accepts ([`drill_range`](Self::drill_range)). None where the service gives the class no
    /// such limits.
    pub fn class_minor_band(&self, class: &str) -> Option<(f64, f64)> {
        let limits = class_limits_mm(&self.designation, class, true)?;
        Some((limits.minor_min?, limits.minor_max?))
    }
}

/// The groove of the thread a designation names, on a hole (`internal`) or a shaft, as the thread
/// service gives it (`solidcraft_kernel::threads::groove`): the standard's basic groove in an axial
/// half-plane, lengths in mm, angles in radians, a taper thread's radii at its gauge plane (ISO
/// 7-1's, the American threads' hand-tight plane; `solidcraft_kernel::threads::groove_at_major`
/// moves them along its cone). The refusal is the service's, worded.
pub fn groove(designation: &str, internal: bool) -> Result<ThreadGroove, String> {
    let text = designation.trim();
    if text.len() > MAX_TEXT {
        return Err(format!("unknown thread `{}…`", shown(text)));
    }
    kernel_threads::groove(text, side_of(internal)).map_err(|why| refusal(text, &why))
}

/// The size of `series` a cylinder of `diameter` mm takes on its side, the thread service's
/// (`solidcraft_kernel::threads::fit`), by the standards' formulas: among the series' sizes made on
/// that side (past its largest, its family's listed sizes beyond it at their coarsest pitch), a
/// shaft the size whose basic major diameter is nearest; a hole (`FitRule::Nominal`) the size of
/// its nominal diameter (a 12 mm hole is M12), else the size whose standard drill is nearest; with
/// `FitRule::DrillOnly`, as designs saved before the nominal rule had it, a hole by the drill
/// alone (a 12 mm hole is M14's). None for a face outside every size's basic span, and for the
/// Custom series, which lists none ([`CUSTOM_NEEDS_DESIGNATION`]).
pub fn fit(series: ThreadItem, diameter: f64, internal: bool, rule: FitRule) -> Option<ScrewThread> {
    if !(diameter.is_finite() && diameter > 0.0) {
        return None;
    }
    kernel_threads::fit(series, diameter, side_of(internal), rule).and_then(|size| read_thread(&size).ok())
}

/// The automatic ISO metric coarse sizes and tap drills used by format 76 and earlier.
/// These pairs are saved-design compatibility data from 0.53.0's ISO_COARSE and METRIC_DRILLS.
/// The kernel still supplies the thread itself once its designation is known.
pub(crate) fn fit_saved_metric(diameter: f64, internal: bool, rule: FitRule) -> Option<ScrewThread> {
    const SIZES: &[(f64, f64)] = &[
        (1.6, 1.25),
        (2.0, 1.6),
        (2.5, 2.1),
        (3.0, 2.5),
        (4.0, 3.3),
        (5.0, 4.2),
        (6.0, 5.0),
        (8.0, 6.8),
        (10.0, 8.5),
        (12.0, 10.3),
        (14.0, 12.0),
        (16.0, 14.0),
        (18.0, 15.5),
        (20.0, 17.5),
        (22.0, 19.5),
        (24.0, 21.0),
        (27.0, 24.0),
        (30.0, 26.5),
        (36.0, 32.0),
        (42.0, 37.5),
        (48.0, 43.0),
        (56.0, 50.5),
    ];
    if !(diameter.is_finite() && diameter > 0.0) {
        return None;
    }
    let nominal = internal && rule == FitRule::Nominal;
    let target = |(major, drill): (f64, f64)| if internal { drill } else { major };
    let distance = |size| (target(size) - diameter).abs();
    let (major, _) = SIZES
        .iter()
        .copied()
        .find(|(major, _)| nominal && (major - diameter).abs() <= 0.01 * diameter + 0.03)
        .or_else(|| SIZES.iter().copied().min_by(|a, b| distance(*a).total_cmp(&distance(*b))).filter(|s| distance(*s) <= 0.15 * diameter))?;
    read_thread(&format!("M{major}")).ok()
}

/// The side of a thread: a hole's (internal) or a shaft's (external).
fn side_of(internal: bool) -> ThreadSide {
    if internal { ThreadSide::Internal } else { ThreadSide::External }
}

/// Whether a class the thread service names is a side's one tolerance with no class letter, which
/// the service names after the side (`internal`, `external`): a pipe thread's. A drawing's callout
/// writes no such class after the size (`drawing::hole_callout`).
pub(crate) fn unlettered(class: &str) -> bool {
    class.eq_ignore_ascii_case("internal") || class.eq_ignore_ascii_case("external")
}

/// The tolerance classes the thread service gives a thread on one side, in its order
/// ([`ScrewThread::classes_on`]): the internal classes (`2B`, `6H`) for a hole, the external ones
/// (`2A`, `6g`) for a shaft. `designation` names the size alone, without a class: `1/4-20 UNC` has
/// 1A, 2A and 3A outside and 1B, 2B and 3B inside, `1/4-32 UNEF` 2A and 3A, and 2B and 3B. Empty
/// where the service reads no thread or gives it no class.
pub fn thread_classes(designation: &str, internal: bool) -> Vec<String> {
    read_thread(designation).map(|t| t.classes_on(internal)).unwrap_or_default()
}

/// The limits of size of a thread in one tolerance class ([`class_limits_mm`]), in millimetres as
/// the thread service writes them: an inch limit times 25.4, rounded to four places. A limit the
/// standard does not give for the class's side is `None`, such as an internal thread's largest
/// major diameter.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ClassLimitsMm {
    /// The smallest major diameter.
    pub major_min: Option<f64>,
    /// The largest major diameter.
    pub major_max: Option<f64>,
    /// The smallest pitch diameter.
    pub pitch_min: Option<f64>,
    /// The largest pitch diameter.
    pub pitch_max: Option<f64>,
    /// The smallest minor diameter.
    pub minor_min: Option<f64>,
    /// The largest minor diameter.
    pub minor_max: Option<f64>,
}

/// The limits of size the thread service gives a thread in one of its classes on one side
/// ([`thread_classes`]): 1/4-20 UNC in class 2A has a major diameter of 6.1163 to 6.3221 mm
/// (0.2408 to 0.2489 in, ASME B1.1). `designation` names the size alone, without a class. None
/// where the service reads no thread, does not give it the class on that side, or gives the class
/// no limits of size (a taper pipe thread is gauged).
pub fn class_limits_mm(designation: &str, class: &str, internal: bool) -> Option<ClassLimitsMm> {
    if designation.len() > MAX_TEXT || class.len() > 32 {
        return None;
    }
    let class = ThreadClass { name: class.to_string(), side: side_of(internal) };
    let limits = kernel_threads::limits(designation, &class).ok()?.limits_mm;
    Some(ClassLimitsMm {
        major_min: limits.major_min,
        major_max: limits.major_max,
        pitch_min: limits.pitch_min,
        pitch_max: limits.pitch_max,
        minor_min: limits.minor_min,
        minor_max: limits.minor_max,
    })
}

/// The thread service's refusal of `designation`, worded for the user.
fn refusal(designation: &str, why: &ThreadRefusal) -> String {
    let d = shown(designation);
    match why {
        // A designation that starts with the Custom series' name and reads as no thread says how a
        // custom one is written.
        ThreadRefusal::NotFound { .. } if names_custom(&d) => format!(
            "unknown custom thread `{d}`: a custom thread is `Custom <d>x<P>x<angle>` for a V (20 to 90°), or `Custom <symbol><d>x<P>` for Tr, Acme, S, Butt or Square, in millimetres (such as Custom 10x1.5x60 or Custom Tr20x2.5)"
        ),
        ThreadRefusal::NotFound { .. } => {
            // A designation in ISO metric's letter M is refused as a metric thread, as the older
            // Thread tool's metric form refused it.
            let kind = if d.trim_start().starts_with(['M', 'm']) { "metric thread" } else { "thread" };
            format!("unknown {kind} `{d}`: no series of the thread catalogue reads it (such as M8, M8x1, 1/4-20 UNC, Tr20x4, G 1/2 or 1/2-14 NPT)")
        }
        ThreadRefusal::NotFinite { what } => format!("`{d}`: its {what} is not a number"),
        ThreadRefusal::OutOfRange { what, value, above, up_to } => {
            format!("`{d}`: its {what} {} is out of range (over {} and up to {})", show(*value), show(*above), show(*up_to))
        }
        ThreadRefusal::Invalid { why } => format!("`{d}`: {why}"),
        ThreadRefusal::Arithmetic { what } => format!("`{d}`: {what} is out of the thread service's reach"),
        ThreadRefusal::ClassNotOffered { class } => format!("`{d}` has no class {}", shown(&class.name)),
        // An ISO metric size's class-shaped end that is no ISO 965-1 class (`M8-5g`), or one class
        // written for both diameters (`M8-6g6g`).
        ThreadRefusal::NotAClass { class } | ThreadRefusal::RepeatedClass { class } => not_a_class_why(&shown(class)),
        // A Unified callout whose symbol names another series than its size and pitch belong to
        // (`1/4-20 UNF`: ASME B1.1's UNF 1/4 in has 28 threads per inch, 1/4-20 is UNC's).
        ThreadRefusal::SymbolMismatch { named, found } => {
            format!("`{d}` names no {} size: its size and pitch are `{}`", series_name(*named), shown(found))
        }
        ThreadRefusal::Kernel { operation } => format!("`{d}`: the thread service refused it ({operation})"),
    }
}

/// Whether text starts with the Custom series' name, in any case (`custom 10x1.5x60`): a refusal
/// of it says how a custom thread is written.
fn names_custom(text: &str) -> bool {
    let custom = series_name(ThreadItem::Custom);
    !custom.is_empty() && text.trim_start().get(..custom.len()).is_some_and(|head| head.eq_ignore_ascii_case(&custom))
}

/// Hostile text as a message shows it: at most 64 characters.
fn shown(text: &str) -> String {
    text.chars().take(64).collect()
}

/// Names as a sentence lists them: `2B or 3B`, `1B, 2B or 3B`.
fn or_list(names: &[String]) -> String {
    match names.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} or {last}", rest.join(", ")),
        None => String::new(),
    }
}

/// A length to three places, without trailing zeros (`6.647`, `7.14`, `28`).
fn show(v: f64) -> String {
    format!("{:.3}", (v * 1000.0).round() / 1000.0).trim_end_matches('0').trim_end_matches('.').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;
    use solidcraft_kernel::threads::ThreadProfile;

    const INCH: f64 = 25.4;

    /// Every series is the catalogue's, in its order and under its name, and every size of each
    /// reads back through the service as a thread of that series under the same designation. The
    /// last series, Custom, alone in the last group, lists no sizes: a custom thread is made from
    /// its designation alone, so a Thread of it needs one.
    #[test]
    fn every_series_is_the_catalogues_and_its_sizes_read_back() {
        let series = thread_series();
        let items: Vec<(ThreadItem, String)> = kernel_threads::items().into_iter().map(|i| (i.item, i.name)).collect();
        assert_eq!(series, items);
        assert_eq!(series.len(), 31);
        assert_eq!(series.first().map(|s| s.0), Some(ThreadItem::IsoMetricCoarse));
        assert_eq!(series.last(), Some(&(ThreadItem::Custom, "Custom".to_string())));
        let custom_group: Vec<ThreadItem> = kernel_threads::items().into_iter().filter(|i| i.group == ThreadGroup::Custom).map(|i| i.item).collect();
        assert_eq!(custom_group, [ThreadItem::Custom]);
        assert_eq!(kernel_threads::items().last().map(|i| i.group), Some(ThreadGroup::Custom));
        assert_eq!((series_name(ThreadItem::Custom), series_key(ThreadItem::Custom)), ("Custom".to_string(), "custom".to_string()));
        for (item, name) in &series {
            assert_eq!(series_name(*item), *name);
            assert_eq!(series_from_name(name), Some(*item), "{name}");
            assert_eq!(series_from_name(&series_key(*item)), Some(*item), "{name}");
            let sizes = series_sizes(*item);
            assert_eq!(sizes.is_empty(), is_custom(*item), "{name}");
            for size in sizes {
                let thread = read_thread(&size).unwrap();
                assert_eq!((thread.series, thread.designation.as_str()), (*item, size.as_str()), "{name}");
                assert!(thread.major_diameter > 0.0 && thread.pitch > 0.0 && thread.pitch < thread.major_diameter, "{size}");
            }
        }
        assert_eq!(series_from_name("unc"), Some(ThreadItem::Unc));
        assert_eq!(series_from_name("  bspp (g) "), Some(ThreadItem::BsppG));
        let long = "unc".repeat(100);
        for unknown in ["", "metric", "hexagonal", long.as_str()] {
            assert_eq!(series_from_name(unknown), None, "{unknown}");
        }
    }

    /// A designation reads as the service's thread: its series, its spelling, its basic major
    /// diameter and pitch in mm (an inch size times 25.4, the pitch 25.4/TPI) and its taper.
    #[test]
    fn a_designation_reads_as_the_services_thread_of_its_series() {
        for (text, series, designation, major, pitch) in [
            ("M8", ThreadItem::IsoMetricCoarse, "M8", 8.0, 1.25),
            ("m8x1.25", ThreadItem::IsoMetricCoarse, "M8", 8.0, 1.25),
            ("M10x1", ThreadItem::IsoMetricFine, "M10x1", 10.0, 1.0),
            ("1/4-20 UNC", ThreadItem::Unc, "1/4-20 UNC", 6.35, INCH / 20.0),
            ("1-1/8-7 UNC", ThreadItem::Unc, "1 1/8-7 UNC", 1.125 * INCH, INCH / 7.0),
            ("#10-32 UNF", ThreadItem::Unf, "#10-32 UNF", 0.19 * INCH, INCH / 32.0),
        ] {
            let thread = read_thread(text).unwrap();
            assert_eq!((thread.series, thread.designation.as_str()), (series, designation), "{text}");
            assert!((thread.major_diameter - major).abs() < 1e-9 && (thread.pitch - pitch).abs() < 1e-12, "{text}: {thread:?}");
            assert_eq!((thread.starts, thread.taper), (1, None), "{text}");
        }
        assert_eq!(read_thread("Tr20x4").unwrap().series, ThreadItem::Trapezoidal);
        assert_eq!(read_thread("G 1/2").unwrap().series, ThreadItem::BsppG);
        assert_eq!(read_thread("1/2-14 NPT").unwrap().taper, Some(1.0 / 16.0));
        assert_eq!(read_thread("R 1/2").unwrap().taper, Some(1.0 / 16.0));
        assert_eq!(series_of("1/4-28 UNF"), Some(ThreadItem::Unf));
        for bad in ["", "   ", "a screw", "M8xNaN", "1/4-0 UNC"] {
            assert!(read_thread(bad).is_err(), "{bad}");
        }
        let long = "M8".repeat(100);
        assert!(read_thread(&long).unwrap_err().contains("at most 128 characters"));
        assert!(read_thread("a screw").unwrap_err().starts_with("unknown thread `a screw`"));
    }

    /// What a designation says besides its size is the service's reading too: a class written after
    /// it (ASME B1.1's `-2A`, ISO 965-1's `-6g`), a lead that gives the starts (ISO 965-1's
    /// `Ph3P1.5`: lead 3, pitch 1.5, two starts), a trailing `LH`; the designation names the size
    /// alone.
    #[test]
    fn a_designations_class_lead_and_hand_are_the_services_reading() {
        let classed = read_thread("1/4-20 UNC-2A").unwrap();
        assert_eq!((classed.designation.as_str(), classed.class.as_deref(), classed.starts), ("1/4-20 UNC", Some("2A"), 1));
        assert_eq!(read_thread("M8x1-6g").unwrap().class.as_deref(), Some("6g"));
        let lead = read_thread("M16xPh3P1.5").unwrap();
        assert_eq!((lead.starts, lead.pitch, lead.left_hand), (2, 1.5, false));
        assert_eq!(read_thread("Tr40x14(P7)").unwrap().starts, 2);
        let left = read_thread("M8x1-LH").unwrap();
        assert!(left.left_hand && left.class.is_none() && left.designation == "M8x1", "{left:?}");
        let plain = read_thread("M8").unwrap();
        assert!(!plain.left_hand && plain.class.is_none() && plain.starts == 1);
    }

    /// A thread's sides are its classes': an R thread is a shaft's, its hole Rc; Rp and Rc are a
    /// hole's; ISO metric and Unified threads are made both ways. A tapped hole takes a thread with
    /// an internal side only.
    #[test]
    fn a_threads_sides_are_its_classes() {
        let metric = read_thread("M8").unwrap();
        assert!(metric.takes_side(true) && metric.takes_side(false));
        let r = read_thread("R 1/2").unwrap();
        assert!(r.takes_side(false) && !r.takes_side(true));
        let refused = tapped_thread("R 1/2").unwrap_err();
        assert!(refused.contains("is an external thread, not a hole's") && refused.contains("a hole takes `Rc 1/2`"), "{refused}");
        for internal_only in ["Rc 1/2", "Rp 1/2"] {
            let thread = tapped_thread(internal_only).unwrap();
            assert!(thread.takes_side(true) && !thread.takes_side(false), "{internal_only}");
            assert!(thread.check_side(false).unwrap_err().contains("is an internal thread, not a shaft's"), "{internal_only}");
        }
    }

    /// The classes are the service's on each side, a pipe thread's one tolerance a side left out;
    /// a class of the other side, or one the thread doesn't have, is refused naming those it has.
    #[test]
    fn a_threads_classes_are_the_services_on_each_side() {
        assert_eq!(thread_classes("1/4-20 UNC", false), ["1A", "2A", "3A"]);
        assert_eq!(thread_classes("1/4-20 UNC", true), ["1B", "2B", "3B"]);
        assert_eq!(thread_classes("1/4-32 UNEF", true), ["2B", "3B"]);
        assert!(thread_classes("Rc 1/2", true).is_empty());
        let quarter = read_thread("1/4-20 UNC").unwrap();
        assert_eq!(quarter.check_class("2A", false), Ok(()));
        assert_eq!(quarter.check_class("2B", true), Ok(()));
        assert_eq!(
            quarter.check_class("2A", true).unwrap_err(),
            "`1/4-20 UNC` in a hole takes class 1B, 2B or 3B, not 2A; Unified class 2A is for an external thread; this hole needs 1B, 2B or 3B (ASME B1.1)"
        );
        assert_eq!(
            quarter.check_class("2B", false).unwrap_err(),
            "`1/4-20 UNC` on a shaft takes class 1A, 2A or 3A, not 2B; Unified class 2B is for an internal thread; this shaft needs 1A, 2A or 3A (ASME B1.1)"
        );
        let m8 = read_thread("M8").unwrap();
        assert!(m8.classes_on(true).iter().any(|c| c == "6H") && m8.classes_on(false).iter().any(|c| c == "6g"));
        assert!(m8.check_class("6h", true).is_err() && m8.check_class(&"6H".repeat(500), true).is_err());
        let rc = read_thread("Rc 1/2").unwrap();
        assert_eq!(rc.check_class("2B", true).unwrap_err(), "`Rc 1/2` in a hole takes no tolerance class");
        // 1/4-20 UNC in class 2B: the minor diameter limits ASME B1.1 gives, 0.196 to 0.207 in.
        let band = quarter.class_minor_band("2B").unwrap();
        assert!((band.0 - 0.196 * INCH).abs() < 1e-9 && (band.1 - 0.207 * INCH).abs() < 1e-9, "{band:?}");
        let two_a = class_limits_mm("1/4-20 UNC", "2A", false).unwrap();
        for (limit, inches) in [(two_a.major_min, 0.2408), (two_a.major_max, 0.2489), (two_a.pitch_min, 0.2127), (two_a.pitch_max, 0.2164)] {
            assert!(limit.is_some_and(|mm| (mm - inches * INCH).abs() < 1e-4), "{limit:?}: {inches} in");
        }
        assert_eq!(class_limits_mm("1/4-20 UNC", "2A", true), None);
    }

    /// A side whose standard gives it one tolerance with no class letter takes it as its class, as
    /// the service names it, and the refusal of any other class there names it. ISO 228-1 gives an
    /// internal G thread one tolerance and an external one class A or B; ISO 7-1 gives Rp one; the
    /// federal handbook gives NPSL one on each side. A modelled G 1 hole in it is at its middle (ISO
    /// 228-1 table 1, G 1: D1 = 30.291 mm and TD1 = 0.640 mm, so (30.291 + 30.931) / 2 = 30.611 mm
    /// across its crests; D = 33.249 mm with no upper limit, moved with the flanks by TD2 / 2, half
    /// of 0.180 mm, as its pitch diameter goes to the middle of D2 to D2 + TD2: 33.339 mm at its
    /// roots), and with no class at its basic size, D1 and D. A taper thread's one tolerance (R, Rc)
    /// is gauged, with no limits of size: it takes no class.
    #[test]
    fn a_sides_one_tolerance_with_no_letter_is_its_class() {
        let g = read_thread("G 1").unwrap();
        assert!(g.classes_on(true).is_empty());
        assert_eq!(g.classes_on(false), ["A", "B"]);
        assert_eq!(g.unlettered_class(true).as_deref(), Some("internal"));
        assert_eq!(g.unlettered_class(false), None);
        assert_eq!(g.check_class("internal", true), Ok(()));
        assert_eq!(
            g.check_class("A", true).unwrap_err(),
            "`G 1` in a hole takes class internal, not A: its standard gives a hole one tolerance, with no class letter"
        );
        assert_eq!(g.check_class("internal", false).unwrap_err(), "`G 1` on a shaft takes class A or B, not internal");
        let crest = g.modelled_crest_diameter(true, Some("internal")).unwrap();
        assert!((crest - 30.611).abs() < 1e-9, "{crest}");
        let groove = g.modelled_groove(true, Some("internal")).unwrap();
        assert!((2.0 * groove.crest_r - 30.611).abs() < 1e-9 && (2.0 * groove.root_r - 33.339).abs() < 1e-9, "{groove:?}");
        let basic = g.modelled_groove(true, None).unwrap();
        assert!((2.0 * basic.crest_r - 30.291).abs() < 1e-9 && (2.0 * basic.root_r - 33.249).abs() < 1e-9, "{basic:?}");
        for (name, internal) in [("Rp 1/2", true), ("1/2-14 NPSL", true), ("1/2-14 NPSL", false)] {
            let t = read_thread(name).unwrap();
            let one = if internal { "internal" } else { "external" };
            assert_eq!(t.unlettered_class(internal).as_deref(), Some(one), "{name}");
            assert_eq!(t.check_class(one, internal), Ok(()), "{name}");
            let e = t.check_class("2B", internal).unwrap_err();
            assert!(e.contains(&format!("takes class {one}, not 2B")), "{name}: {e}");
        }
        for (name, internal) in [("Rc 1/2", true), ("R 1/2", false)] {
            let t = read_thread(name).unwrap();
            assert_eq!(t.unlettered_class(internal), None, "{name}");
            assert!(t.check_class(if internal { "internal" } else { "external" }, internal).is_err(), "{name}");
        }
    }

    /// A tapped hole is drilled to its internal thread's minor diameter, so it accepts the drills
    /// the standards put there, the service's: with no class from the basic minor diameter to the
    /// standard drill, M8 from D1 = 8 - 1.082532 x 1.25 = 6.646835 mm (ISO 724) to its ISO 2306
    /// drill 6.8 mm; in class 6H within 6H's minor diameter limits, D1 to D1 + TD1 = 6.647 + 0.265 =
    /// 6.912 mm (ISO 965-1, TD1 of grade 6 at a pitch of 1.25 mm: 265 µm); refusing others naming
    /// the range and the limit passed. 1/4-20 UNC's drill is the handbook's #7, 0.201 in = 5.1054 mm,
    /// within class 2B's minor diameter limits, 0.196 to 0.207 in = 4.9784 to 5.2578 mm (ASME B1.1).
    /// Rc 1/2 is drilled at ISO 7-1's minor where its useful thread ends, 18.631 - 13.2/16 = 17.806
    /// mm (the tap maker's 17.6 mm went with its table), which starts its range, up to its minor at
    /// the gauge plane, d1 = 18.631 mm; ISO 2306's Rp 1/2 drill, 18.5 mm, lies under its minor
    /// 18.631 mm, so its range runs from the drill. Every size of the series a tapped hole took (ISO
    /// metric, UNC, UNF, G, Rp, Rc, NPT) accepts its own drill, and its minor diameter lies between
    /// half its major diameter and the major.
    #[test]
    fn a_tapped_hole_accepts_drills_at_its_minor_diameter() {
        let m8 = tapped_thread("M8").unwrap();
        assert_eq!(m8.tap_drill(), Ok(6.8));
        assert!(m8.drill_is_tabulated());
        let (lo, hi) = m8.drill_range(None).unwrap();
        assert!((lo - (8.0 - 1.082532 * 1.25)).abs() < 1e-5 && (hi - 6.8).abs() < 1e-9, "{lo} {hi}");
        for ok in [6.8, 6.75, 6.648] {
            assert!(m8.check_drill(ok, None).is_ok(), "{ok}");
        }
        assert!(m8.check_drill(6.5, None).unwrap_err().contains("the tap cannot cut"));
        let e = m8.check_drill(7.14, None).unwrap_err();
        assert!(e.contains("from 6.647 to 6.8 mm") && e.contains("larger than the standard drill: too little of the thread"), "{e}");
        assert!(m8.check_drill(f64::NAN, None).is_err());
        let (lo, hi) = m8.drill_range(Some("6H")).unwrap();
        assert!((lo - 6.647).abs() < 5e-4 && (hi - 6.912).abs() < 5e-4, "6H: {lo} {hi}");
        for ok in [6.65, 6.8, 6.9] {
            assert!(m8.check_drill(ok, Some("6H")).is_ok(), "6H: {ok}");
        }
        let e = m8.check_drill(7.0, Some("6H")).unwrap_err();
        assert!(
            e.contains("tapped hole in class 6H takes a drill from 6.647 to 6.912 mm") && e.contains("larger than class 6H's largest minor"),
            "{e}"
        );
        assert!(m8.check_drill(6.8, Some("6g")).is_err(), "6g is a shaft's class");
        let quarter = tapped_thread("1/4-20 UNC").unwrap();
        assert!((quarter.tap_drill().unwrap() - 0.201 * INCH).abs() < 1e-9);
        let (lo, hi) = quarter.drill_range(Some("2B")).unwrap();
        assert!((lo - 0.196 * INCH).abs() < 1e-9 && (hi - 0.207 * INCH).abs() < 1e-9, "2B: {lo} {hi}");
        assert!(quarter.check_drill(0.201 * INCH, Some("2B")).is_ok() && quarter.check_drill(5.3, Some("2B")).is_err());
        let rc = tapped_thread("Rc 1/2").unwrap();
        let drill = rc.tap_drill().unwrap();
        assert!((drill - (18.631 - 13.2 / 16.0)).abs() < 2e-3, "{drill}");
        assert_eq!(rc.minor_diameter(), Ok(drill));
        let (lo, hi) = rc.drill_range(None).unwrap();
        assert!((lo - drill).abs() < 1e-9 && (hi - 18.631).abs() < 1e-6, "a taper's drill lies under its minor at the end: {lo} {hi}");
        assert!(rc.check_drill(drill, None).is_ok() && rc.check_drill(drill - 0.1, None).is_err());
        let rp = tapped_thread("Rp 1/2").unwrap();
        assert_eq!(rp.drill_range(None).unwrap().0, 18.5);
        for series in [
            ThreadItem::IsoMetricCoarse,
            ThreadItem::IsoMetricFine,
            ThreadItem::Unc,
            ThreadItem::Unf,
            ThreadItem::BsppG,
            ThreadItem::BsptR,
            ThreadItem::Npt,
        ] {
            // The sizes as a hole takes them: ISO 7-1's Rc and Rp of each size.
            for hole in kernel_threads::designations_on(series, ThreadSide::Internal) {
                let s = tapped_thread(&hole).unwrap();
                let (drill, minor) = (s.tap_drill().unwrap(), s.minor_diameter().unwrap());
                assert!(s.check_drill(drill, None).is_ok(), "{hole}");
                assert!(minor < s.major_diameter && minor > 0.5 * s.major_diameter, "{hole}: {minor}");
            }
        }
        assert_eq!(kernel_threads::designations_on(ThreadItem::BsptR, ThreadSide::Internal).len(), 2 * series_sizes(ThreadItem::BsptR).len());
    }

    #[test]
    fn saved_metric_sizes_keep_the_old_drills_nominal_range_and_limits() {
        let pick = |dia, internal, rule| fit_saved_metric(dia, internal, rule).map(|t| t.designation);
        assert_eq!(pick(12.1, true, FitRule::Nominal).as_deref(), Some("M12"));
        assert_eq!(pick(12.1, true, FitRule::DrillOnly).as_deref(), Some("M14"));
        // 11.13 is nearer the saved M12 drill (10.3) than M14's (12.0).
        assert_eq!(pick(11.13, true, FitRule::DrillOnly).as_deref(), Some("M12"));
        // A 9 mm shaft lies halfway between two entries. The first one wins.
        assert_eq!(pick(9.0, false, FitRule::Nominal).as_deref(), Some("M8"));
        assert!(pick(70.0, false, FitRule::Nominal).is_none());
    }

    /// Automatic sizing picks from the series' catalogue sizes made on the face's side, the
    /// service's: a shaft by its major diameter, a hole by its nominal diameter, else by the drill
    /// (by the drill alone under the old rule: a 12 mm hole is M14's, ISO 2306 drilling M14 at 12
    /// mm); a hole in the BSPT series takes Rc. Past the coarse series' last size, M68, a face takes
    /// ISO 261's listed size at its coarsest pitch (table 2: 100 mm has 6 mm, 150 mm 8 mm, and 75
    /// mm 4 mm, ISO 261 listing no 75 x 6). A face past every size's span is none: under M1's root
    /// diameter d3 = 1 - 1.226869 x 0.25 = 0.693 mm (ISO 724), or 100 m across.
    #[test]
    fn automatic_sizing_picks_from_the_series_catalogue_sizes() {
        let pick = |series, diameter, internal| fit(series, diameter, internal, FitRule::Nominal).map(|t| t.designation);
        assert_eq!(pick(ThreadItem::IsoMetricCoarse, 8.0, false).as_deref(), Some("M8"));
        assert_eq!(pick(ThreadItem::IsoMetricCoarse, 12.0, true).as_deref(), Some("M12"));
        assert_eq!(fit(ThreadItem::IsoMetricCoarse, 12.0, true, FitRule::DrillOnly).map(|t| t.designation).as_deref(), Some("M14"));
        assert_eq!(pick(ThreadItem::IsoMetricCoarse, 6.8, true).as_deref(), Some("M8"));
        assert_eq!(pick(ThreadItem::Unc, 6.35, false).as_deref(), Some("1/4-20 UNC"));
        assert_eq!(pick(ThreadItem::Unc, 0.201 * INCH, true).as_deref(), Some("1/4-20 UNC"));
        assert_eq!(pick(ThreadItem::Unc, 10.0, false).as_deref(), Some("3/8-16 UNC"));
        assert_eq!(pick(ThreadItem::BsptR, 20.955, false).as_deref(), Some("R 1/2"));
        assert_eq!(pick(ThreadItem::BsptR, 20.955, true).as_deref(), Some("Rc 1/2"));
        for (d, size) in [(100.0, "M100x6"), (150.0, "M150x8"), (75.0, "M75x4")] {
            assert_eq!(pick(ThreadItem::IsoMetricCoarse, d, false).as_deref(), Some(size), "{d}");
        }
        assert_eq!(pick(ThreadItem::IsoMetricCoarse, 0.5, false), None);
        assert_eq!(pick(ThreadItem::IsoMetricCoarse, 1e5, false), None);
        for bad in [0.0, -3.0, f64::NAN, f64::INFINITY] {
            assert_eq!(pick(ThreadItem::IsoMetricCoarse, bad, false), None, "{bad}");
        }
    }

    /// The grooves are the service's basic grooves, worked by hand from ISO 68-1 for M10 (H = P √3
    /// / 2, depth 5H/8, flats P/8 at the major and P/4 at the minor diameter, flanks 30°), and meet
    /// at the pitch line, where groove and tooth are each half a pitch. The grooves are the profile
    /// itself, exactly (D1 = d - 5H/4, d2 = d - 3H/4); the service's dimensions are ISO 724's, with
    /// its six-place factors (1.082532 P, 0.649519 P), within 5e-7 P of them. A taper groove moves
    /// along its cone; a knuckle thread's round form has none.
    #[test]
    fn the_grooves_are_the_services_basic_grooves() {
        let (d, p) = (10.0, 1.5);
        let h = p * 3f64.sqrt() / 2.0;
        let close = |a: f64, b: f64| (a - b).abs() < 1e-6;
        let external = groove("M10", false).unwrap();
        let internal = groove("M10", true).unwrap();
        assert!(close(external.crest_r, d / 2.0) && close(external.root_r, d / 2.0 - 5.0 * h / 8.0), "{external:?}");
        assert!(close(external.crest_flat, p / 8.0) && close(internal.crest_flat, p / 4.0), "{external:?} {internal:?}");
        assert!(close(internal.crest_r, d / 2.0 - 5.0 * h / 8.0) && close(internal.root_r, d / 2.0), "{internal:?}");
        assert!(close(external.basic_depth, 5.0 * h / 8.0) && internal.internal && !external.internal);
        assert!(
            (external.root_r - (d - 5.0 * h / 4.0) / 2.0).abs() < 1e-12,
            "the basic minor diameter D1 = d - 5H/4 exactly (ISO 724 prints 1.082532 P): {external:?}"
        );
        for g in [external, internal] {
            assert!((g.flank_lo - 30f64.to_radians()).abs() < 1e-12 && (g.flank_hi - 30f64.to_radians()).abs() < 1e-12, "{g:?}");
            assert!(close(kernel_threads::groove_width(&g, d / 2.0 - 3.0 * h / 8.0), p / 2.0), "{g:?}");
        }
        assert_eq!(kernel_threads::groove_major_r(&external), external.crest_r);
        let npt = groove("1/2-14 NPT", false).unwrap();
        assert_eq!(npt.taper, Some(1.0 / 16.0));
        let moved = kernel_threads::groove_at_major(&npt, 2.0 * npt.crest_r + 1.0);
        assert!((moved.crest_r - npt.crest_r - 0.5).abs() < 1e-12 && (moved.root_r - npt.root_r - 0.5).abs() < 1e-12);
        assert_eq!((moved.crest_flat, moved.basic_depth), (npt.crest_flat, npt.basic_depth));
        // 1/2 NPT (H28 table VII.2): its external thread starts at E0 + h = 0.75843 + 0.8/14 in, the
        // gauge plane L1 = 0.320 in further on, and runs L2 = 0.5337 in; the internal one starts at
        // its face, the gauge plane.
        assert!((kernel_threads::groove_start_major(&npt) - (0.75843 + 0.8 / 14.0) * INCH).abs() < 1e-3, "{npt:?}");
        assert!(npt.thread_length.is_some_and(|l| (l - 0.5337 * INCH).abs() < 1e-3), "{npt:?}");
        let nut = groove("1/2-14 NPT", true).unwrap();
        assert_eq!(kernel_threads::groove_start_major(&nut), 2.0 * nut.root_r);
        assert_eq!(kernel_threads::groove_start_major(&external), 2.0 * external.crest_r);
        let knuckle = series_sizes(ThreadItem::Knuckle).into_iter().next().unwrap();
        let refused = read_thread(&knuckle).unwrap().groove(false).unwrap_err();
        assert!(refused.contains("can only be cosmetic"), "{refused}");
    }

    /// The parallel pipe threads G (ISO 228-1) and Rp (ISO 7-1) of 1/8 to 1 as tapped holes take
    /// them: the standards' threads per inch, major (gauge) diameter d, pitch diameter d2 and minor
    /// diameter d1, their 55° form with no taper (Rc of the size is the taper one, 1 in 16), and the
    /// drills of ISO 2306 tables 5 (G) and 6 (Rp), where the tap maker's table had G 1/8 8.75 and
    /// 1/4 11.75, Rp 1/8 8.5, 1/4 11.4, 3/8 14.8 and 1 30.2. The tap maker's process bores went with
    /// its table: the service holds ISO 2306's one drill a size.
    #[test]
    fn dimensions_and_process_references_match_the_source_tables() {
        for (nominal, tpi, major, pitch, minor, g, rp) in [
            ("1/8", 28.0, 9.728, 9.147, 8.566, 8.8, 8.6),
            ("1/4", 19.0, 13.157, 12.301, 11.445, 11.8, 11.5),
            ("3/8", 19.0, 16.662, 15.806, 14.950, 15.25, 15.0),
            ("1/2", 14.0, 20.955, 19.793, 18.631, 19.0, 18.5),
            ("3/4", 14.0, 26.441, 25.279, 24.117, 24.5, 24.0),
            ("1", 11.0, 33.249, 31.770, 30.291, 30.75, 30.25),
        ] {
            for (family, drill) in [("G", g), ("Rp", rp)] {
                let thread = tapped_thread(&format!("{family} {nominal}")).unwrap();
                let d = thread.dimensions_mm;
                assert_eq!((d.tpi, d.major, d.pitch_diameter, d.minor_internal), (Some(tpi), major, Some(pitch), Some(minor)), "{family} {nominal}");
                assert!((thread.pitch - INCH / tpi).abs() < 1e-12, "{family} {nominal}");
                assert_eq!((thread.included_angle, thread.taper, thread.tap_drill()), (Some(55.0), None, Ok(drill)), "{family} {nominal}");
            }
            assert_eq!(read_thread(&format!("Rc {nominal}")).unwrap().taper, Some(1.0 / 16.0), "Rc {nominal}");
        }
    }

    /// The internal parallel pipe threads G and Rp of 1/8 to 1 read back from their designations,
    /// with the 55° form; BSPP is G. The series list the standards' sizes, 24 of G (ISO 228-1, 1/16
    /// to 6) and 15 of ISO 7-1 (1/16 to 6, each an R with its Rc and Rp), where the tap maker's table
    /// had 6 of G and 6 of Rp. Malformed pipe designations are refused, and an external R is no hole's.
    #[test]
    fn recognizes_internal_pipe_designations() {
        assert_eq!((series_sizes(ThreadItem::BsppG).len(), series_sizes(ThreadItem::BsptR).len()), (24, 15));
        for family in ["G", "Rp"] {
            for nominal in ["1/8", "1/4", "3/8", "1/2", "3/4", "1"] {
                let s = tapped_thread(&format!("{family} {nominal}")).unwrap();
                assert_eq!(tapped_thread(&s.designation), Ok(s.clone()), "{family} {nominal}");
                assert_eq!(s.included_angle, Some(55.0), "{family} {nominal}");
            }
        }
        assert_eq!(read_thread("BSPP 1/4").unwrap().designation, "G 1/4");
        assert!(read_thread(&" ".repeat(81)).is_err());
        for bad in ["NPT 1/4", "Rc 6.35", "Rc 2/8", "G 1/4 junk", "Rc NaN", "Rp"] {
            assert!(read_thread(bad).is_err(), "{bad}");
        }
        assert!(tapped_thread("R 1/4").is_err());
    }

    /// Rc and NPT holes: the size tables' diameters, the drill and the profile. The tap maker's
    /// drill (Yamawa YEU23, 17.6 mm for Rc 1/2 and 1/2 NPT) went with its table: a taper hole is
    /// drilled at the standard's minor where its thread ends, which the old catalogue gave beside
    /// the tap maker's drill (Rc 1/2: d1 18.631 at the face less 13.2 mm of useful thread at 1 in
    /// 16, ISO 7-1; 1/2 NPT: E1 - h = 0.77843 - 0.05714 in at the face less L2 = 0.5337 in at 1 in
    /// 16, H28 table VII.2); no external R.
    #[test]
    fn internal_taper_threads_take_the_tap_makers_drill() {
        let rc = tapped_thread("Rc1/2").unwrap();
        assert_eq!((rc.series, rc.designation.as_str(), rc.major_diameter), (ThreadItem::BsptR, "Rc 1/2", 20.955));
        let d = rc.tap_drill().unwrap();
        assert!((d - (18.631 - 13.2 / 16.0)).abs() < 2e-3, "{d}");
        let npt = tapped_thread("1/2 NPT").unwrap();
        assert_eq!((npt.series, npt.designation.as_str()), (ThreadItem::Npt, "1/2-14 NPT"));
        let d = npt.tap_drill().unwrap();
        assert!((d - (0.77843 - 0.8 / 14.0 - 0.5337 / 16.0) * INCH).abs() < 2e-3, "{d}");
        assert_eq!(rc.included_angle, Some(55.0));
        assert_eq!(npt.included_angle, Some(60.0));
        assert!(tapped_thread("R 1/2").is_err(), "an external taper thread is no hole's");
    }

    /// Unified tapped holes: the inch size times 25.4, the pitch 25.4/TPI, and the drill the federal
    /// handbook H28 gives classes 1B and 2B nearest 75% of thread, not the major less the pitch: the
    /// cutting-tap maker's table had the same drills, 1/4-20 UNC's #7 (0.201 in) and #10-32 UNF's
    /// #21 (0.159 in).
    #[test]
    fn tapped_catalogue_converts_inches_and_uses_tabulated_cut_drills() {
        let coarse = tapped_thread(" 1/4-20 unc ").unwrap();
        assert_eq!(coarse.designation, "1/4-20 UNC");
        assert_eq!(coarse.major_diameter, 6.35);
        assert_eq!(coarse.pitch, 1.27);
        let drill = coarse.tap_drill().unwrap();
        assert_eq!(drill, 5.1054);
        assert!((drill - (coarse.major_diameter - coarse.pitch)).abs() > 0.02);
        let fine = tapped_thread("#10-32 UNF").unwrap();
        assert_eq!(fine.major_diameter, 4.826);
        assert_eq!(fine.pitch, 25.4 / 32.0);
        assert_eq!(fine.tap_drill(), Ok(4.0386));
    }

    /// A tapped hole's tolerance class follows its thread's standard: ISO 965-1's internal classes
    /// (grade 4 to 8, position G or H; a pitch-diameter class then a different minor-diameter one of
    /// the same position) for ISO metric, ASME B1.1's 1B, 2B and 3B for Unified (class 1 from 1/4 in
    /// only: #10-32 UNF takes 2B or 3B). A G or Rp hole takes the one tolerance ISO 228-1 and ISO
    /// 7-1 give an internal thread, with no class letter, as `internal`, and the refusal of any
    /// other class names it; a taper pipe thread's hole (Rc, NPT), gauged, takes no class.
    #[test]
    fn a_tapped_holes_class_follows_its_threads_standard() {
        let m8 = tapped_thread("M8").unwrap();
        for class in ["6H", "5H", "7H", "4H", "8H", "6G", "7G", "5H6H", "4H5H", "7G6G"] {
            assert_eq!(m8.check_tapped_class(class), Ok(()), "{class}");
        }
        for class in ["6h", "6g", "9H", "3H", "6E", "H6", "6H6H", "5H6G", "2B", "", "6H ", "66", "6HH"] {
            let e = m8.check_tapped_class(class).unwrap_err();
            assert!(e.contains("an ISO metric tapped hole's class is"), "{class}: {e}");
        }
        assert!(m8.check_tapped_class(&"6".repeat(5000)).is_err(), "a hostile length is refused");
        for (name, offered, written) in [("1/4-20 UNC", &["1B", "2B", "3B"][..], "1B, 2B or 3B"), ("#10-32 UNF", &["2B", "3B"][..], "2B or 3B")] {
            let unified = tapped_thread(name).unwrap();
            for class in offered {
                assert_eq!(unified.check_tapped_class(class), Ok(()), "{name} {class}");
            }
            for class in ["2A", "2b", "4B", "6H", "2BB"] {
                let e = unified.check_tapped_class(class).unwrap_err();
                assert!(e.contains(&format!("a Unified tapped hole's class is {written}")), "{name} {class}: {e}");
            }
        }
        assert!(tapped_thread("#10-32 UNF").unwrap().check_tapped_class("1B").is_err(), "no class 1 under 1/4 in");
        for name in ["G 1/4", "Rp 1/4"] {
            let pipe = tapped_thread(name).unwrap();
            assert_eq!(pipe.check_tapped_class("internal"), Ok(()), "{name}");
            for class in ["6H", "2B", "A"] {
                let e = pipe.check_tapped_class(class).unwrap_err();
                let named = format!("`{name}` in a hole takes class internal, not {class}: its standard gives a hole one tolerance");
                assert!(e.contains(&named), "{name} {class}: {e}");
            }
        }
        for name in ["Rc 1/4", "1/4-18 NPT"] {
            let pipe = tapped_thread(name).unwrap();
            for class in ["6H", "2B", "A", "internal"] {
                let e = pipe.check_tapped_class(class).unwrap_err();
                assert!(e.contains(&format!("a {} tapped hole has no tolerance class", pipe.designation)), "{name} {class}: {e}");
            }
        }
    }

    /// ISO 965-1's classes from its grades (1998 and 2013 editions), as a designation writes one after
    /// its size (`M8-5g6g`) and the service reads it: an internal thread's pitch diameter D2 and minor
    /// diameter D1 grades 4 to 8, positions G and H; an external thread's pitch diameter d2 grades 3
    /// to 9 and major diameter d grades 4, 6 and 8, positions e, f, g and h. A class is written once
    /// for both diameters, so a lone grade must be one both take, and a pair is the pitch class then
    /// a different crest class of the same position (a class the same for both is written once:
    /// `6g`, not `6g6g`). Counts: external 3 x 4 = 12 lone, 7 x 3 x 4 - 12 = 72 pairs; internal
    /// 5 x 2 = 10 lone, 5 x 5 x 2 - 10 = 40 pairs. Every string of the class's shape over these
    /// digits and the letters around the positions (d to i, D to I, so wrong letters are tried), a
    /// pair with its letter twice, is counted; pairs of two letters are refused below.
    #[test]
    fn iso_965_classes_follow_the_grades_of_each_diameter() {
        let class_of = |class: &str| read_thread(&format!("M8-{class}")).ok().and_then(|t| t.class);
        let (mut external, mut internal) = (0, 0);
        for g in '0'..='9' {
            for p in ('d'..='i').chain('D'..='I') {
                for text in std::iter::once(format!("{g}{p}")).chain(('0'..='9').map(|g2| format!("{g}{p}{g2}{p}"))) {
                    match class_of(text.as_str()) {
                        Some(c) if c.chars().any(|l| l.is_ascii_uppercase()) => internal += 1,
                        Some(_) => external += 1,
                        None => {}
                    }
                }
            }
        }
        assert_eq!((external, internal), (12 + 72, 10 + 40));
        for class in ["4g", "6g", "8g", "4h", "6e", "6f", "5g6g", "3h4h", "7g6g", "9g8g", "5g4g", "9e8e", "4H", "8H", "6G", "5H6H", "7G6G", "4H8H"] {
            assert_eq!(class_of(class).as_deref(), Some(class), "{class}");
        }
        // No crest grade 3, 5, 7 or 9 on a shaft; grade 2, position d; a repeated or mixed class;
        // grades 3 and 9 in a hole; position E is a shaft's letter in the wrong case.
        for class in ["3g", "5g", "7g", "9g", "2g", "6d", "6g6g", "5g6h", "5g7g", "6G6g", "3H", "9H", "6H6H", "5H6G", "6E", "g6", "", "6"] {
            assert_eq!(class_of(class), None, "{class}");
        }
        assert_eq!(class_of("6g".repeat(5000).as_str()), None);
    }

    /// ISO metric tapped holes keep custom sizes, drilled as ISO 2306 drills them: its tables' drill
    /// where they list the size (M8 6.8, M8 x 1 7.0, M12 10.2: table 1, where the tap maker printed
    /// 10.3), the major less the pitch for a custom one (M8.5 x 1 7.5). A Unified callout of a size
    /// its series lacks, a pipe size or a pitch the standards don't give, an external taper thread
    /// and a pitch that is no number or no smaller than the diameter are refused.
    #[test]
    fn tapped_catalogue_preserves_metric_custom_and_rejects_unverified_threads() {
        for (name, d, p, drill) in [("M8", 8.0, 1.25, 6.8), ("M8x1", 8.0, 1.0, 7.0), ("M8.5x1", 8.5, 1.0, 7.5), ("M12", 12.0, 1.75, 10.2)] {
            let size = tapped_thread(name).unwrap();
            assert_eq!((size.major_diameter, size.pitch, size.tap_drill()), (d, p, Ok(drill)), "{name}");
        }
        for invalid in ["1/4-20 UNF", "#10-32 UNC", "1/4-19 BSP", "Rc 7/8", "R1/4", "1/4-27 NPT", "1/4-20", "M8xNaN", "M8x8"] {
            assert!(tapped_thread(invalid).is_err(), "{invalid}");
        }
    }

    /// Unified designations: an inch major times 25.4, the pitch 25.4/TPI (the service converts the
    /// inch pitch 1/n: to 1e-12 mm), a class read beside the size, and the groove the ISO metric
    /// basic profile in millimetres (ASME B1.1's is ISO 68-1's; ISO 724's six-place factors, to 1e-6
    /// mm). A numbered screw's major is (0.060 + 0.013 n) in (ASME B1.1). A shaft takes the size of
    /// its major diameter and a hole the size whose drill it is: 6.35 mm is 1/4-20 UNC's, 5.1054 mm
    /// its drill, and among the ISO metric coarse sizes 6.35 mm is M6's.
    #[test]
    fn unified_designations_use_inch_majors_and_exact_tpi_conversion() {
        for (text, major, tpi) in [
            ("1/4-20 UNC-2A", 6.35, 20.0),
            ("#10-32 UNF", 4.826, 32.0),
            ("0.25-32 UNEF-3B", 6.35, 32.0),
            ("3/8-20 UN-1A", 9.525, 20.0),
            ("1 1/4-12 UNF-2B", 31.75, 12.0),
            ("  1/4-20  unc-2a  ", 6.35, 20.0),
        ] {
            let thread = read_thread(text).unwrap();
            assert_eq!(family(thread.series), Some(ThreadFamily::Unified), "{text}: {:?}", thread.series);
            assert!((thread.major_diameter - major).abs() < 1e-12, "{text}: {thread:?}");
            assert!((thread.pitch - INCH / tpi).abs() < 1e-12, "{text}");
            assert_eq!(thread.starts, 1, "{text}");
            let (d, p) = (thread.major_diameter, thread.pitch);
            let r1 = (d - 5.0 * 3f64.sqrt() / 8.0 * p) / 2.0;
            for internal in [false, true] {
                let g = thread.groove(internal).unwrap();
                let (crest, flat, root) = if internal { (r1, p / 4.0, d / 2.0) } else { (d / 2.0, p / 8.0, r1) };
                let close = |a: f64, b: f64| (a - b).abs() < 1e-6;
                assert!(close(g.crest_r, crest) && close(g.crest_flat, flat) && close(g.root_r, root), "{text}: {g:?}");
                assert!(
                    close(g.basic_depth, 5.0 * p * 3f64.sqrt() / 16.0)
                        && close(g.flank_lo.to_degrees(), 30.0)
                        && close(g.flank_hi.to_degrees(), 30.0),
                    "{text}: {g:?}"
                );
            }
        }
        for series in [ThreadItem::Unc, ThreadItem::Unf] {
            for size in series_sizes(series) {
                let Some(n) = size.strip_prefix('#').and_then(|rest| rest.split('-').next()).and_then(|n| n.parse::<f64>().ok()) else { continue };
                let thread = read_thread(&size).unwrap();
                assert!((thread.major_diameter - (0.060 + 0.013 * n) * INCH).abs() < 1e-12, "{size}");
            }
        }
        let pick = |series, diameter, internal| fit(series, diameter, internal, FitRule::Nominal).map(|t| t.designation);
        assert_eq!(pick(ThreadItem::Unc, 6.35, false).as_deref(), Some("1/4-20 UNC"));
        assert_eq!(pick(ThreadItem::Unc, 5.1054, true).as_deref(), Some("1/4-20 UNC"));
        assert_eq!(pick(ThreadItem::IsoMetricCoarse, 6.35, false).as_deref(), Some("M6"));
    }

    /// A Unified class names its side: A for a shaft, B for a hole; the refusal of the other side's
    /// says what this side needs (ASME B1.1). A designation with no class takes either side.
    /// Malformed designations are refused: a number size past #12 or below #0, no or no number of
    /// threads per inch, a size that is no number or none, no series, a class that is none or text
    /// after the class or the series, a number out of reach, a hostile length.
    #[test]
    fn unified_classes_name_the_side_and_malformed_designations_are_refused() {
        for grade in 1..=3 {
            for (side, internal) in [("A", false), ("B", true)] {
                let thread = read_thread(&format!("1/4-20 UNC-{grade}{side}")).unwrap();
                let class = thread.class.clone().unwrap();
                assert!(thread.check_class(&class, internal).is_ok(), "{class}");
                let error = thread.check_class(&class, !internal).unwrap_err();
                assert!(error.contains(if internal { "shaft needs 1A, 2A or 3A" } else { "hole needs 1B, 2B or 3B" }), "{error}");
            }
        }
        let plain = read_thread("1/4-20 UNC").unwrap();
        assert!(plain.class.is_none() && plain.takes_side(false) && plain.takes_side(true));
        for text in [
            "#13-32 UNC",
            "#-1-32 UN",
            "1/4-0 UNC",
            "1/4-NaN UNC",
            "1/0-20 UNC",
            "0-20 UNC",
            "1/4-20",
            "1/4-20 UNC-4A",
            "1/4-20 UNC-2A-extra",
            "1/4-20 UNC-",
            "1/4-20 UNC-2AA",
            "1/4-1e309 UN",
            "1e309-20 UN",
            "1/4-20 UNF extra",
        ] {
            assert!(read_thread(text).is_err(), "{text}");
        }
        assert!(read_thread(&"1".repeat(5000)).is_err());
        // ASME B1.1's UNF 1/4 in has 28 threads per inch: 1/4-20 is UNC's size and pitch.
        assert_eq!(read_thread("1/4-20 UNF").unwrap_err(), "`1/4-20 UNF` names no UNF size: its size and pitch are `1/4-20 UNC`");
    }

    /// An ISO metric class (ISO 965-1) after the size names its side by its letter's case and
    /// leaves the size as it was, after a hyphen or ISO 965-1's dash, with or without spaces; a
    /// class-shaped end that is no class is refused as such, other endings as an unknown metric
    /// thread. A tapped hole's size names no class: its class is saved apart (`thread_class`).
    #[test]
    fn metric_classes_name_the_side_and_keep_the_size() {
        for (text, size, internal) in [
            ("M8-6g", "M8", false),
            ("M8x1-6H", "M8x1", true),
            ("M10x1.25-5g6g", "M10x1.25", false),
            ("M16xPh3P1.5-6g", "M16xPh3P1.5", false),
            ("M8 - 6g", "M8", false),
            ("M8- 6g", "M8", false),
            ("M20 × 2 – 5H", "M20x2", true),
        ] {
            let (classed, plain) = (read_thread(text).unwrap(), read_thread(size).unwrap());
            let size_of = |t: &ScrewThread| (t.designation.clone(), t.major_diameter, t.pitch, t.starts);
            assert_eq!(size_of(&classed), size_of(&plain), "{text}");
            assert_eq!(family(classed.series), Some(ThreadFamily::IsoMetric), "{text}");
            let class = classed.class.clone().unwrap();
            assert!(classed.check_class(&class, internal).is_ok(), "{text}");
            let error = classed.check_class(&class, !internal).unwrap_err();
            assert!(error.contains(if internal { "this shaft needs e, f, g or h" } else { "this hole needs G or H" }), "{text}: {error}");
        }
        assert_eq!(read_thread("M20 × 2 – 5H").unwrap().class.as_deref(), Some("5H"));
        for text in ["M8", "M8x1"] {
            let thread = read_thread(text).unwrap();
            assert!(thread.class.is_none() && thread.takes_side(true) && thread.takes_side(false), "{text}");
        }
        for text in ["M8-5g", "M8-6d", "M8-2A", "M8-9H"] {
            let error = read_thread(text).unwrap_err();
            assert!(error.contains("is not an ISO 965-1 tolerance class"), "{text}: {error}");
        }
        // A class the same for both diameters is written once (ISO 965-1): 6g6g is no class.
        let repeated = read_thread("M8-6g6g").unwrap_err();
        assert!(repeated.starts_with("`6g6g` is not an ISO 965-1 tolerance class") && repeated.ends_with("(6g, not 6g6g)"), "{repeated}");
        for text in ["M8-6g-L", "M8-6H/6g", "M8-", "M-6g", "M8 6g"] {
            let error = read_thread(text).unwrap_err();
            assert!(error.contains("unknown metric thread"), "{text}: {error}");
        }
        assert!(read_thread(&format!("M8-{}", "6g".repeat(5000))).is_err());
        // A tapped hole's size names no class: its class is saved apart (`thread_class`).
        assert!(tapped_thread("M8-6H").is_err());
        let m8 = tapped_thread("M8").unwrap();
        assert_eq!((m8.major_diameter, m8.pitch), (8.0, 1.25));
    }

    /// Pipe-thread designations read to the standards' sizes and write back as the service spells
    /// them, a size or a threads per inch the standards lack refused. An NPT thread's major diameter
    /// at its hand-tight plane, where its groove is given, is E1 + h (H28 table VII.2: E1 = E0 +
    /// L1/16, h = 0.8 P); the thread's own major diameter is H28's outside diameter of the pipe.
    /// ASME B1.20.1 writes 1 in NPT `1-11 1/2 NPT`; ISO 228-1 has G 7/8, which reads.
    #[test]
    fn pipe_designations_read_and_write_back() {
        for (s, series, major, tpi, written) in [
            ("G 1/2", ThreadItem::BsppG, 20.955, 14.0, "G 1/2"),
            ("G1/2A", ThreadItem::BsppG, 20.955, 14.0, "G 1/2"),
            ("Rp 1/2", ThreadItem::BsptR, 20.955, 14.0, "Rp 1/2"),
            ("RP3/4", ThreadItem::BsptR, 26.441, 14.0, "Rp 3/4"),
            ("R 1 1/4", ThreadItem::BsptR, 41.910, 11.0, "R 1 1/4"),
            ("Rc1/2", ThreadItem::BsptR, 20.955, 14.0, "Rc 1/2"),
        ] {
            let z = read_thread(s).unwrap();
            assert_eq!((z.series, z.designation.as_str()), (series, written), "{s}");
            assert!((z.major_diameter - major).abs() < 1e-9 && (z.pitch - INCH / tpi).abs() < 1e-12, "{s}");
        }
        for (s, major, tpi, written) in [
            ("1/2-14 NPT", (0.77843 + 0.8 / 14.0) * INCH, 14.0, "1/2-14 NPT"),
            ("1 NPT", (1.21363 + 0.4 / 16.0 + 0.8 / 11.5) * INCH, 11.5, "1-11 1/2 NPT"),
        ] {
            let z = read_thread(s).unwrap();
            assert_eq!((z.series, z.designation.as_str()), (ThreadItem::Npt, written), "{s}");
            let at_gauge = 2.0 * z.groove(false).unwrap().crest_r;
            assert!((at_gauge - major).abs() < 1e-9 && (z.pitch - INCH / tpi).abs() < 1e-12, "{s}: {at_gauge}");
        }
        for bad in ["R 1/2x", "1/2-18 NPT", "Rp 7/8"] {
            assert!(read_thread(bad).is_err(), "{bad}");
        }
        assert!(read_thread("G 7/8").is_ok());
        assert!(read_thread("R 1/2").unwrap().taper.is_some() && read_thread("1/2-14 NPT").unwrap().taper.is_some());
        assert_eq!(read_thread("G 1/2").unwrap().taper, None);
    }

    /// Designations read to their size, lead and series and write back as the service spells them,
    /// which reads back to the thread: ISO metric (ISO 965-1's lead form M16xPh3P1.5 is two starts
    /// of 1.5), trapezoidal (ISO 2903's Tr40x14(P7) two starts of 7; the service writes the size
    /// `Tr 20x4`, as ISO 2903 spaces it), metric buttress, Acme and inch buttress. A trapezoidal
    /// thread takes no metric designation.
    #[test]
    fn designations_read_and_write_back() {
        for (series, s, d, p, l, written) in [
            (ThreadItem::IsoMetricCoarse, "M10", 10.0, 1.5, 1.5, Some("M10")),
            (ThreadItem::IsoMetricFine, "M10x1", 10.0, 1.0, 1.0, Some("M10x1")),
            (ThreadItem::IsoMetricFine, "M16xPh3P1.5", 16.0, 1.5, 3.0, Some("M16x1.5")),
            (ThreadItem::Trapezoidal, "Tr20x4", 20.0, 4.0, 4.0, None),
            (ThreadItem::Trapezoidal, "Tr40x14(P7)", 40.0, 7.0, 14.0, None),
            (ThreadItem::ButtressMetric, "S40x7", 40.0, 7.0, 7.0, Some("S40x7")),
            (ThreadItem::Acme, "1/2-10 ACME", 12.7, 2.54, 2.54, Some("1/2-10 ACME")),
            (ThreadItem::Acme, "1 1/4-5 ACME", 31.75, 5.08, 5.08, Some("1 1/4-5 ACME")),
            (ThreadItem::ButtressInch, "2.5-8 BUTT", 63.5, 3.175, 3.175, None),
        ] {
            let z = read_thread(s).unwrap();
            let lead = z.pitch * f64::from(z.starts);
            assert!((z.major_diameter - d).abs() < 1e-9 && (z.pitch - p).abs() < 1e-9 && (lead - l).abs() < 1e-9, "{s}: {z:?}");
            assert_eq!(z.series, series, "{s}");
            if let Some(written) = written {
                assert_eq!(z.designation, written, "{s}");
            }
            let again = read_thread(&z.designation).unwrap();
            assert_eq!((again.series, again.major_diameter, again.pitch), (z.series, z.major_diameter, z.pitch), "{s}");
        }
        // The trapezoidal series stands in no family, so a Thread of it takes its own sizes alone.
        assert_eq!((family(ThreadItem::Trapezoidal), read_thread("M10").unwrap().series), (None, ThreadItem::IsoMetricCoarse));
    }

    /// The design diameters against the standards' tables: ISO 2904 (Tr10x2: d3 7.5, D4 10.5, D1 8;
    /// Tr40x7: 32, 41, 33; Tr100x20: 78, 102, 80), DIN 513 (S10x2: d3 6.529, D1 7; S40x7: 27.851,
    /// 29.5), ISO 68-1 (M10: d1 = 8.376); DIN 513's flat w = 0.26384 P, ASME B1.9's 0.16316 P (on
    /// 2.5-8 BUTT: no series has a 50 mm thread of 4 mm pitch) and B1.5's 0.3707 P.
    #[test]
    fn design_diameters_match_the_tables() {
        let ext = |d: &str| 2.0 * groove(d, false).unwrap().root_r;
        let int = |d: &str| {
            let g = groove(d, true).unwrap();
            (2.0 * g.crest_r, 2.0 * g.root_r)
        };
        for (tr, d3, d4, d1) in [("Tr10x2", 7.5, 10.5, 8.0), ("Tr40x7", 32.0, 41.0, 33.0), ("Tr100x20", 78.0, 102.0, 80.0)] {
            assert!((ext(tr) - d3).abs() < 1e-9 && (int(tr).0 - d1).abs() < 1e-9 && (int(tr).1 - d4).abs() < 1e-9, "{tr}");
        }
        for (s, d3, d1) in [("S10x2", 6.529, 7.0), ("S40x7", 27.851, 29.5)] {
            assert!((ext(s) - d3).abs() < 5e-4 && (int(s).0 - d1).abs() < 1e-9, "{s}");
        }
        assert!((ext("M10") - 8.376).abs() < 5e-4);
        assert!((groove("S10x2", false).unwrap().crest_flat - 0.26384 * 2.0).abs() < 1e-5);
        assert!((groove("2.5-8 BUTT", false).unwrap().crest_flat - 0.16316 * 3.175).abs() < 1e-4);
        assert!((groove("1-5 ACME", false).unwrap().crest_flat - 0.3707 * 5.08).abs() < 1e-3);
    }

    /// The basic profiles mesh: at the pitch line (half the basic depth in from the crest, the
    /// pitch diameter d - 3H/4 for ISO metric) groove and tooth are each half a pitch
    /// (symmetric forms). ISO 2902 and ASME B1.5 have no 20 mm thread of 2.5 mm pitch: the trapezoidal
    /// and Acme grooves are those of Tr 20x4 and 3/4-6 ACME.
    #[test]
    fn grooves_are_half_a_pitch_at_the_pitch_line() {
        for (text, metric) in [("M20", true), ("Tr 20x4", false), ("3/4-6 ACME", false)] {
            let thread = read_thread(text).unwrap();
            let (d, p) = (thread.major_diameter, thread.pitch);
            let g = thread.groove(false).unwrap();
            let r = d / 2.0 - if metric { 3.0 * p * 3f64.sqrt() / 16.0 } else { p / 4.0 };
            assert!((kernel_threads::groove_width(&g, r) - p / 2.0).abs() < 1e-9, "{text}: {g:?}");
        }
    }

    /// A custom thread (the Custom series) is the thread service's reading of its designation, a
    /// V's `Custom <d>x<P>x<angle>` or another profile's `Custom <symbol><d>x<P>`, in any case and
    /// spacing, with `x` or the times sign, written back as the service spells it; every profile's word reads back as written, the buttress profiles
    /// (S and Butt) as buttress threads. It has one start and no taper (hand and starts are the
    /// Thread's), no class, and is made both ways; its series lists no sizes, so no face is sized
    /// from it.
    #[test]
    fn a_custom_designation_reads_as_a_thread_off_the_lists() {
        for text in ["Custom 10x1.5x60", "  custom  10 x 1.5 x 60 ", "CUSTOM 10×1.5×60"] {
            let t = read_thread(text).unwrap();
            assert_eq!((t.series, t.group, t.designation.as_str()), (ThreadItem::Custom, ThreadGroup::Custom, "Custom 10x1.5x60"), "{text}");
            assert_eq!((t.major_diameter, t.pitch, t.starts, t.taper), (10.0, 1.5, 1, None), "{text}");
            assert!(t.classes.is_empty() && t.class.is_none() && !t.left_hand, "{text}: {t:?}");
            assert!(t.takes_side(false) && t.takes_side(true), "{text}");
            assert_eq!(custom_parts(text), Some((CustomProfile::V(60.0), 10.0, 1.5)), "{text}");
        }
        for (profile, d, p, written) in [
            (CustomProfile::V(60.0), 10.0, 1.5, "Custom 10x1.5x60"),
            (CustomProfile::V(29.5), 12.0, 1.75, "Custom 12x1.75x29.5"),
            (CustomProfile::Trapezoidal, 20.0, 2.5, "Custom Tr20x2.5"),
            (CustomProfile::Acme, 25.4, 5.08, "Custom Acme25.4x5.08"),
            (CustomProfile::MetricButtress, 20.0, 4.0, "Custom S20x4"),
            (CustomProfile::InchButtress, 50.8, 6.35, "Custom Butt50.8x6.35"),
            (CustomProfile::Square, 20.0, 4.0, "Custom Square20x4"),
        ] {
            assert_eq!(custom_designation(profile, d, p), Ok(written.to_string()));
            assert_eq!(read_thread(written).map(|t| (t.series, t.designation)), Ok((ThreadItem::Custom, written.to_string())), "{written}");
            assert_eq!(custom_parts(written), Some((profile, d, p)), "{written}");
            let buttress = matches!(profile, CustomProfile::MetricButtress | CustomProfile::InchButtress);
            let profile_kind = kernel_threads::find(written).map(|t| t.form.profile);
            assert_eq!(profile_kind == Ok(ThreadProfile::Buttress), buttress, "{written}: {profile_kind:?}");
        }
        assert_eq!(series_of("custom tr 20 x 2.5"), Some(ThreadItem::Custom));
        assert_eq!(custom_parts("M10"), None);
        assert!(series_sizes(ThreadItem::Custom).is_empty());
        assert!(fit(ThreadItem::Custom, 10.0, false, FitRule::Nominal).is_none() && fit(ThreadItem::Custom, 8.4, true, FitRule::Nominal).is_none());
    }

    /// A custom thread's basic groove is its profile's at any diameter and pitch, worked by hand:
    /// `Custom 10x1.5x60` is M10's ISO 68-1 groove (within ISO 724's six-place factors, 1e-6 mm);
    /// `Custom 10x1x90` the same construction at 90°, H = P / (2 tan 45°) = 0.5 and the depth 5H/8
    /// = 0.3125: the external crest at 5 with its P/8 = 0.125 flat and root at 4.6875, the internal
    /// crest at D1/2 = 4.6875 with its P/4 = 0.25 flat and root at 5, the flanks 45°, groove and
    /// tooth each half a pitch at the pitch line 3H/8 = 0.1875 under the major radius;
    /// `Custom Tr20x2.5` (no ISO 2902 size) ISO 2904's, its crest clearance ac 0.25 for a pitch of
    /// 2 to 5 mm: the external minor diameter d - P - 2 ac = 17, the internal minor d - P = 17.5 and
    /// major d + 2 ac = 20.5, the flanks 15°; `Custom Square20x4` half a pitch deep, its teeth half
    /// a pitch wide, the flanks square. A shaft's face is set to the major diameter and a hole's to
    /// the basic minor, D1 = d - 2 x 5H/8, which a tapped hole is drilled to: no table's drill.
    #[test]
    fn a_custom_threads_groove_is_its_profiles_at_any_size() {
        let close = |a: f64, b: f64| (a - b).abs() < 1e-6;
        for internal in [false, true] {
            let (custom, m10) = (groove("Custom 10x1.5x60", internal).unwrap(), groove("M10", internal).unwrap());
            let pairs = [
                (custom.crest_r, m10.crest_r),
                (custom.root_r, m10.root_r),
                (custom.crest_flat, m10.crest_flat),
                (custom.basic_depth, m10.basic_depth),
                (custom.flank_lo, m10.flank_lo),
                (custom.flank_hi, m10.flank_hi),
            ];
            assert!(pairs.iter().all(|(a, b)| close(*a, *b)) && custom.internal == internal, "{custom:?} against M10's {m10:?}");
        }
        let (ext, int) = (groove("Custom 10x1x90", false).unwrap(), groove("Custom 10x1x90", true).unwrap());
        assert!(close(ext.crest_r, 5.0) && close(ext.root_r, 4.6875) && close(ext.crest_flat, 0.125) && !ext.internal, "{ext:?}");
        assert!(close(int.crest_r, 4.6875) && close(int.root_r, 5.0) && close(int.crest_flat, 0.25) && int.internal, "{int:?}");
        for g in [ext, int] {
            assert!(close(g.flank_lo, 45f64.to_radians()) && close(g.flank_hi, 45f64.to_radians()) && close(g.basic_depth, 0.3125), "{g:?}");
            assert!(close(kernel_threads::groove_width(&g, 5.0 - 0.1875), 0.5), "{g:?}");
        }
        let (ext, int) = (groove("Custom Tr20x2.5", false).unwrap(), groove("Custom Tr20x2.5", true).unwrap());
        assert!(close(2.0 * ext.crest_r, 20.0) && close(2.0 * ext.root_r, 17.0), "{ext:?}");
        assert!(close(2.0 * int.crest_r, 17.5) && close(2.0 * int.root_r, 20.5), "{int:?}");
        for g in [ext, int] {
            assert!(close(g.flank_lo.to_degrees(), 15.0) && close(g.flank_hi.to_degrees(), 15.0), "{g:?}");
        }
        assert!(close(kernel_threads::groove_width(&ext, 10.0 - 2.5 / 4.0), 1.25), "half a pitch at the pitch diameter d - P/2: {ext:?}");
        let square = groove("Custom Square20x4", false).unwrap();
        assert!(close(square.crest_r, 10.0) && close(square.root_r, 8.0) && close(square.crest_flat, 2.0), "{square:?}");
        assert!(close(square.flank_lo, 0.0) && close(square.flank_hi, 0.0) && close(kernel_threads::groove_width(&square, 9.0), 2.0), "{square:?}");
        // H = P / (2 tan 30°), so D1 = d - 5 P / (8 tan 30°).
        let d1 = 10.0 - 5.0 * 1.5 / (8.0 * 30f64.to_radians().det_tan());
        let t = read_thread("Custom 10x1.5x60").unwrap();
        assert!(close(t.modelled_crest_diameter(false, None).unwrap(), 10.0) && close(t.modelled_crest_diameter(true, None).unwrap(), d1));
        let tapped = tapped_thread("Custom 10x1.5x60").unwrap();
        let drill = tapped.tap_drill().unwrap();
        assert!((drill - d1).abs() < 5e-4, "the basic minor diameter {d1}: {drill}");
        assert!(!tapped.drill_is_tabulated() && tapped.check_drill(drill, None).is_ok() && tapped.check_drill(d1 - 0.1, None).is_err());
    }

    /// A custom thread takes no tolerance class (no limits of size), and a designation the thread
    /// service's rules reject is refused saying why: an angle off 20 to 90° (both included), a pitch
    /// too coarse for its diameter, a number that is none or not above zero, no profile or an
    /// unknown one, no size, a V with no angle. Text the service reads as no thread says how a
    /// custom one is written.
    #[test]
    fn a_custom_thread_takes_no_class_and_a_rejected_designation_is_refused() {
        let t = read_thread("Custom 10x1.5x60").unwrap();
        assert!(t.classes_on(false).is_empty() && t.classes_on(true).is_empty());
        for (class, internal) in [("6g", false), ("6H", true), ("2A", false)] {
            let e = t.check_class(class, internal).unwrap_err();
            assert!(e.contains("takes no tolerance class"), "{class}: {e}");
            assert_eq!(class_limits_mm(&t.designation, class, internal), None, "{class}");
            assert!(t.modelled_groove(internal, Some(class)).is_err(), "{class}");
        }
        for angle in ["20", "90"] {
            assert!(read_thread(&format!("Custom 10x1x{angle}")).is_ok(), "{angle}");
        }
        for angle in ["95", "15", "19.9", "90.5"] {
            let text = format!("Custom 10x1x{angle}");
            let e = read_thread(&text).unwrap_err();
            assert!(e.contains("angle"), "{text}: {e}");
        }
        for bad in [
            "Custom 10x20x60",
            "Custom 0x1x60",
            "Custom 10x0x60",
            "Custom -10x1x60",
            "Custom 10xNaNx60",
            "Custom Hex10x1",
            "Custom Tr",
            "Custom 10x1",
            "Custom",
        ] {
            assert!(read_thread(bad).is_err(), "{bad}");
            assert_eq!(custom_parts(bad), None, "{bad}");
        }
        let unknown = refusal("Custom Hex10x1", &ThreadRefusal::NotFound { what: "thread".into() });
        assert!(unknown.starts_with("unknown custom thread `Custom Hex10x1`") && unknown.contains("Custom <d>x<P>x<angle>"), "{unknown}");
        assert!(CUSTOM_NEEDS_DESIGNATION.starts_with("a custom thread needs its profile, diameter and pitch"));
    }

    /// Parametric custom thread designations (`custom_expr_designation` / `custom_expr_parts`)
    /// round-trip across profiles, compound expressions, inch designs, unitless-to-length parameter
    /// changes, leading `=` formulas, and spaced inch/foot marks, while leaving literal designations
    /// literal and hand-authored non-6-place `number(...)` designations untouched.
    #[test]
    fn custom_expr_designation_round_trips_and_handles_units_and_syntax() {
        let mut doc = crate::Document::new("test");
        doc.units = "in".into();
        doc.set_param("ScrewDiameter", "15 mm", Some("mm"), None).unwrap();
        doc.set_param("ShaftD", "8 mm", Some("mm"), None).unwrap();
        doc.set_param("UnitlessD", "8", Some(""), None).unwrap();
        doc.set_param("ThreadPitch", "1.25 mm", Some("mm"), None).unwrap();
        doc.set_param("FlankAngle", "45 deg", Some("deg"), None).unwrap();

        // Literal values stay literal designations and parse back as literal slots.
        let (eval, authored) = custom_expr_designation(&doc, CustomProfile::V(60.0), 15.0, None, 2.0, None, None).unwrap();
        assert_eq!(eval, "Custom 15x2x60");
        assert_eq!(authored, eval);
        let lit = custom_expr_parts(&authored).unwrap();
        assert_eq!(
            lit,
            CustomExprParts {
                profile: CustomProfile::V(60.0),
                diameter: CustomSlot::Literal(15.0),
                pitch: CustomSlot::Literal(2.0),
                angle: Some(CustomSlot::Literal(60.0)),
            }
        );

        // Simple length parameter in an inch design still evaluates in millimetres and round-trips.
        let (eval, authored) = custom_expr_designation(&doc, CustomProfile::V(60.0), 15.0, Some("ScrewDiameter"), 2.0, None, None).unwrap();
        assert_eq!(eval, "Custom 15x2x60");
        assert!(authored.contains("ScrewDiameter"), "{authored}");
        let resolved = doc.eval_thread_designation(&authored, &doc.param_values().0);
        assert_eq!(read_thread(&resolved).unwrap().designation, "Custom 15x2x60");
        assert_eq!(
            custom_expr_parts(&authored).unwrap(),
            CustomExprParts {
                profile: CustomProfile::V(60.0),
                diameter: CustomSlot::Expr("ScrewDiameter".into()),
                pitch: CustomSlot::Literal(2.0),
                angle: Some(CustomSlot::Literal(60.0)),
            }
        );

        // Compound length expression (`ShaftD + 0 mm`), pitch parameter, and angle parameter.
        let (_, authored) =
            custom_expr_designation(&doc, CustomProfile::V(45.0), 8.0, Some("ShaftD + 0 mm"), 1.25, Some("ThreadPitch"), Some("FlankAngle")).unwrap();
        let resolved = doc.eval_thread_designation(&authored, &doc.param_values().0);
        assert_eq!(read_thread(&resolved).unwrap().designation, "Custom 8x1.25x45");
        assert_eq!(
            custom_expr_parts(&authored).unwrap(),
            CustomExprParts {
                profile: CustomProfile::V(60.0),
                diameter: CustomSlot::Expr("ShaftD + 0 mm".into()),
                pitch: CustomSlot::Expr("ThreadPitch".into()),
                angle: Some(CustomSlot::Expr("FlankAngle".into())),
            }
        );

        // Named profiles (Trapezoidal, Acme, MetricButtress, InchButtress, Square) round-trip.
        for profile in
            [CustomProfile::Trapezoidal, CustomProfile::Acme, CustomProfile::MetricButtress, CustomProfile::InchButtress, CustomProfile::Square]
        {
            let (_, authored) = custom_expr_designation(&doc, profile, 15.0, Some("ScrewDiameter"), 2.0, None, None).unwrap();
            let parsed = custom_expr_parts(&authored).unwrap();
            assert_eq!(parsed.profile, profile);
            assert_eq!(parsed.diameter, CustomSlot::Expr("ScrewDiameter".into()));
            assert_eq!(parsed.pitch, CustomSlot::Literal(2.0));
            assert_eq!(parsed.angle, None);
        }

        // Leading `=` formula marker and spaced inch mark (`ShaftD + 0.01 "`) evaluate cleanly.
        let (_, eq_authored) = custom_expr_designation(&doc, CustomProfile::V(60.0), 8.0, Some("=ShaftD"), 1.25, None, None).unwrap();
        assert!(!eq_authored.contains("=ShaftD"), "{eq_authored}");
        assert_eq!(read_thread(&doc.eval_thread_designation(&eq_authored, &doc.param_values().0)).unwrap().designation, "Custom 8x1.25x60");

        let (_, in_authored) = custom_expr_designation(&doc, CustomProfile::V(60.0), 8.254, Some("ShaftD + 0.01 \""), 1.25, None, None).unwrap();
        let in_thread = read_thread(&doc.eval_thread_designation(&in_authored, &doc.param_values().0)).unwrap();
        assert!((in_thread.major_diameter - 8.254).abs() < 1e-6, "{}", in_thread.major_diameter);

        // Unitless parameter (`UnitlessD = 8`) stays in mm when it later changes to `0.5 in` in an inch design.
        let (_, ul_authored) = custom_expr_designation(&doc, CustomProfile::V(60.0), 8.0, Some("UnitlessD"), 1.25, None, None).unwrap();
        assert_eq!(read_thread(&doc.eval_thread_designation(&ul_authored, &doc.param_values().0)).unwrap().designation, "Custom 8x1.25x60");
        doc.set_param("UnitlessD", "0.5 in", Some("in"), None).unwrap();
        let after_len = read_thread(&doc.eval_thread_designation(&ul_authored, &doc.param_values().0)).unwrap();
        assert!((after_len.major_diameter - 12.7).abs() < 1e-6, "{}", after_len.major_diameter);

        // Legacy `number(ScrewDiameter / 1 mm, 6)` form still parses cleanly.
        let legacy = custom_expr_parts("'Custom ' + number(ScrewDiameter / 1 mm, 6) + 'x2x60'").unwrap();
        assert_eq!(legacy.diameter, CustomSlot::Expr("ScrewDiameter".into()));

        // Hand-authored custom precision (`number(D, 0)`) is rejected so its precision stays untouched.
        assert!(custom_expr_parts("'Custom ' + number(UnitlessD, 0) + 'x1x60'").is_none());
        assert!(custom_expr_parts("'Custom ' + number(UnitlessD) + 'x1x60'").is_none());
    }
}
