//! Text parameters: named texts (`Label` = `TAG-1`) that the words of a sketch text can be built
//! from, by an expression that joins them and quoted texts with `+` (`Label + '-L'`). They are
//! kept apart from the number parameters: a text has no unit and no number expression reads it.
//! A parameter edit or a configuration row that sets one relabels every text built from it, and
//! the features that use those texts follow in the same rebuild.
//!
//! The words can show a number parameter's value too (#9281): `'Width: ' + Width` reads
//! `Width: 85 mm`, a length in the design's units, an angle in degrees (`30°`), or a mass in
//! kilograms, up to three decimals without trailing zeros. `number(Width)` is the number alone (`85`) and
//! `number(Width, 2)` gives it two decimals (`85.00`).
//!
//! A text parameter can be built the same way (#26038): typed as a words expression that reads a
//! parameter and quotes its texts or shows a number with `number()` (`'STRIP-' + number(k, 0)`),
//! it keeps that expression and reads what it comes to now, so it follows `k`. Any other input, a
//! bare name included, is a text as typed, as before.

use serde::{Deserialize, Serialize};

use std::collections::BTreeMap;

use crate::expr::{Kind, Value, value_in_unit};
use crate::{DocError, Document, MAX_PARAMS, Result};

/// The unit that marks a text parameter where parameters are listed, added or imported.
pub const TEXT_UNIT: &str = "text";

/// Longest text a text parameter holds, and longest words expression.
const MAX_LEN: usize = 4096;

/// A named text.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextParam {
    pub name: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub comment: String,
    /// `text` is a words expression built from parameters ([`is_built`]), not the text itself.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub built: bool,
}

/// Is `unit` the text unit, ignoring ASCII case and surrounding whitespace?
pub fn is_text_unit(unit: &str) -> bool {
    unit.trim().eq_ignore_ascii_case(TEXT_UNIT)
}

/// A text as typed for a text parameter: inside matching quotes, what they hold (a quote doubled
/// inside stands for one); else the text itself, without surrounding spaces.
pub fn unquote(s: &str) -> String {
    let t = s.trim();
    for q in ['\'', '"'] {
        if t.len() >= 2 && t.starts_with(q) && t.ends_with(q) {
            let inner = t.get(1..t.len() - 1).unwrap_or_default();
            let doubled = format!("{q}{q}");
            // Only a text whose inner quotes all come in pairs is one quoted text.
            if inner.replace(&doubled, "").contains(q) {
                break;
            }
            return inner.replace(&doubled, &q.to_string());
        }
    }
    t.to_string()
}

/// A text parameter's text as a parameters export writes it (#26038): a text as typed that an
/// import would read as something else, as one quoted text with its quotes doubled, so the import
/// gives back the same text. That is a text that reads like one built from parameters
/// (`"A" + k`), which the import would build, and a text with a space at an end or in quotes
/// itself (`"A"`), which the import would take off ([`unquote`]). Anything else as it is. The
/// quote is the one the text holds fewer of, so the export is never longer than the text as it
/// was typed, and an import, which takes at most 4096 bytes, takes it back.
pub fn exported(text: &str, built: bool) -> String {
    if built || (!is_built(text) && unquote(text) == text) {
        return text.to_string();
    }
    let q = if text.matches('"').count() < text.matches('\'').count() { '"' } else { '\'' };
    format!("{q}{}{q}", text.replace(q, &format!("{q}{q}")))
}

/// Whether a text parameter's input is a words expression built from parameters rather than a
/// text as typed: it reads a parameter, and it quotes a text or shows a number with `number()`
/// (`'STRIP-' + k`, `'STRIP-' + number(k, 0)`, `Label + '-L'`, `number(k)`). A bare name (`Label`),
/// one quoted text and anything that is not a words expression (`STRIP-4`) stay texts as typed.
pub fn is_built(s: &str) -> bool {
    let Ok(terms) = terms(s.trim()) else { return false };
    let reads = terms.iter().any(|(t, _, _)| !matches!(t, Term::Text(_)));
    let marked = terms.iter().any(|(t, _, _)| matches!(t, Term::Text(_) | Term::Number { .. } | Term::NumberExpr { .. }));
    reads && marked
}

/// Most built text parameters one evaluation reads, counting a text read twice twice: built texts
/// that read each other many times over are refused instead of taking ever longer.
const MAX_BUILT_READS: usize = 256;

/// The built text parameters an evaluation is reading through (to name a circle) and how many it
/// has read.
#[derive(Default)]
struct Reads {
    path: std::cell::Cell<Vec<String>>,
    count: std::cell::Cell<usize>,
}

/// The text parameters by name, for reading texts: the words of every built text look up the
/// names they read in the text list, and a scan of the list per name per text made a design with
/// many text parameters take quadratic time to list (#29895). A few names are found by a scan of
/// the list; a reader that asks for more gets an index, built once. Indexing every text parameter
/// to read one of them made each `parameters.add` cost more than the list it added to (#29895).
/// Of a repeated name the first wins, as [`Document::text_param`]'s scan finds it.
pub(crate) struct TextLookup<'a> {
    params: &'a [TextParam],
    scans: std::cell::Cell<usize>,
    by_name: std::cell::OnceCell<BTreeMap<&'a str, &'a TextParam>>,
}

/// How many names [`TextLookup`] finds by a scan before it indexes the list: enough to read one
/// text built from a few names, and a fixed number of scans for a listing of any length.
pub(crate) const SCANNED_NAMES: usize = 8;

impl<'a> TextLookup<'a> {
    pub(crate) fn new(params: &'a [TextParam]) -> Self {
        Self { params, scans: std::cell::Cell::new(0), by_name: std::cell::OnceCell::new() }
    }

    fn get(&self, name: &str) -> Option<&'a TextParam> {
        if self.by_name.get().is_none() && self.scans.get() < SCANNED_NAMES {
            self.scans.set(self.scans.get() + 1);
            #[cfg(test)]
            crate::params::param_rows_tests::count_text_scan();
            return self.params.iter().find(|p| p.name == name);
        }
        let by_name = self.by_name.get_or_init(|| {
            #[cfg(test)]
            crate::params::param_rows_tests::count_texts_indexed(self.params.len());
            let mut by_name = BTreeMap::new();
            for p in self.params {
                by_name.entry(p.name.as_str()).or_insert(p);
            }
            by_name
        });
        by_name.get(name).copied()
    }
}

enum Term {
    Text(String),
    Name(String),
    /// `number(name)` or `number(name, decimals)`, with the name's byte range.
    Number {
        name: String,
        at: (usize, usize),
        decimals: Option<u8>,
    },
    /// `number(expression, decimals)`: a number expression (`max(a, 2 mm) / (1 mm)`), with the
    /// expression's byte range.
    NumberExpr {
        expr: String,
        at: (usize, usize),
        decimals: Option<u8>,
    },
}

/// How the words show a number parameter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Show {
    /// As named: its value and unit, up to three decimals.
    Named,
    /// In `number(...)`: the number alone, with these decimals or up to three.
    Number(Option<u8>),
}

/// The function that shows a number parameter's value without its unit.
const NUMBER: &str = "number";

/// Most decimals `number(name, decimals)` takes.
const MAX_DECIMALS: u8 = 8;

/// The terms of a words expression with their byte ranges: quoted texts (single or double
/// quotes, a quote doubled inside stands for one) and parameter names, joined by `+`.
fn terms(s: &str) -> Result<Vec<(Term, usize, usize)>> {
    if s.len() > MAX_LEN {
        return Err(DocError::Expr("text expression too long".into()));
    }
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
                return Err(DocError::Expr(format!("unexpected `{c}`: a text expression joins quoted texts and text parameters with +")));
            }
            want_term = true;
            i += 1;
        } else if c == '\'' || c == '"' {
            let start = i;
            let mut text = String::new();
            i += 1;
            loop {
                match cs.get(i).map(|x| x.1) {
                    None => return Err(DocError::Expr(format!("a text in quotes ({c}) is not closed"))),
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
            out.push((Term::Text(text), at(start), at(i)));
            want_term = false;
        } else if c.is_alphabetic() || c == '_' {
            let start = i;
            i = word_end(&cs, i);
            let word = s.get(at(start)..at(i)).unwrap_or_default().to_string();
            if !crate::expr::parameter_path(&word) {
                return Err(DocError::Expr(format!("invalid text parameter path `{word}`")));
            }
            let open = skip_blanks(&cs, i);
            if word == NUMBER && cs.get(open).is_some_and(|x| x.1 == '(') {
                let (term, end) = number_call(s, &cs, open + 1)?;
                i = end;
                out.push((term, at(start), at(i)));
            } else {
                out.push((Term::Name(word), at(start), at(i)));
            }
            want_term = false;
        } else {
            return Err(DocError::Expr(format!("unexpected `{c}`: a text expression joins quoted texts and text parameters with +")));
        }
    }
    if want_term {
        let what = if out.is_empty() { "the text expression is empty" } else { "the text expression ends with +" };
        return Err(DocError::Expr(what.into()));
    }
    Ok(out)
}

fn word_end(cs: &[(usize, char)], mut i: usize) -> usize {
    while cs.get(i).is_some_and(|x| x.1.is_alphanumeric() || matches!(x.1, '_' | '.')) {
        i += 1;
    }
    i
}

fn skip_blanks(cs: &[(usize, char)], mut i: usize) -> usize {
    while cs.get(i).is_some_and(|x| x.1.is_whitespace()) {
        i += 1;
    }
    i
}

/// `number(` has been read up to `i`: a number parameter or number expression and, if wanted,
/// its decimals, then `)`; the term and where it ends.
fn number_call(s: &str, cs: &[(usize, char)], i: usize) -> Result<(Term, usize)> {
    let at = |i: usize| cs.get(i).map_or(s.len(), |x| x.0);
    let usage = || DocError::Expr("number() takes a number parameter or expression and, if wanted, its decimals: number(Width, 2)".into());
    // The argument runs to the first comma or closing bracket outside any brackets.
    let mut depth = 0usize;
    let mut end = i;
    while let Some(&(_, c)) = cs.get(end) {
        match c {
            '(' => depth += 1,
            ')' if depth == 0 => break,
            ')' => depth -= 1,
            ',' if depth == 0 => break,
            // An inch or foot mark is a unit only straight after a number (`1"`, `2.5'`), as in
            // the numeric lexer; any other quote starts a text, which number() does not take.
            '\'' | '"' if end > i && cs.get(end - 1).is_some_and(|x| x.1.is_ascii_digit() || x.1 == '.') => {}
            '\'' | '"' => return Err(usage()),
            _ => {}
        }
        end += 1;
    }
    let first = skip_blanks(cs, i);
    let mut last = end;
    while last > first && cs.get(last - 1).is_some_and(|x| x.1.is_whitespace()) {
        last -= 1;
    }
    if first >= last {
        return Err(usage());
    }
    let arg = s.get(at(first)..at(last)).unwrap_or_default().to_string();
    let mut i = end;
    let mut decimals = None;
    if cs.get(i).is_some_and(|x| x.1 == ',') {
        let from = skip_blanks(cs, i + 1);
        let mut to = from;
        while cs.get(to).is_some_and(|x| x.1.is_ascii_digit()) {
            to += 1;
        }
        let digits = s.get(at(from)..at(to)).unwrap_or_default();
        let n: u8 = digits.parse().map_err(|_| usage())?;
        if n > MAX_DECIMALS {
            return Err(DocError::Expr(format!("number() shows at most {MAX_DECIMALS} decimals")));
        }
        decimals = Some(n);
        i = skip_blanks(cs, to);
    }
    if !cs.get(i).is_some_and(|x| x.1 == ')') {
        return Err(usage());
    }
    let bare = !crate::expr::CONSTANTS.contains(&arg.as_str()) && crate::expr::parameter_path(&arg);
    let at = (at(first), at(last));
    let term = if bare { Term::Number { name: arg, at, decimals } } else { Term::NumberExpr { expr: arg, at, decimals } };
    Ok((term, i + 1))
}

/// A number parameter's value as the words show it: lengths in the design's units, angles in
/// degrees, masses in kilograms, and plain numbers without a unit.
pub fn show_number(v: Value, units: &str, show: Show) -> Result<String> {
    let (value, unit) = match v.kind() {
        Some(Kind::Unitless) => (v.v, ""),
        Some(Kind::Length) => {
            let (scale, name) = crate::display_units::unit_scale(units);
            (v.v * scale, name)
        }
        Some(Kind::Angle) => (v.v.to_degrees(), "°"),
        Some(Kind::Mass) => {
            let unit = Kind::Mass.default_unit();
            (value_in_unit(v, unit), unit)
        }
        _ => return Err(DocError::Expr("a text shows lengths, angles, masses and plain numbers only".into())),
    };
    if !value.is_finite() || value.abs() > 1e12 {
        return Err(DocError::Expr("the number is out of range for a text".into()));
    }
    let digits = match show {
        Show::Number(Some(d)) => {
            let t = format!("{value:.*}", usize::from(d));
            // A small negative rounds to zero: no minus sign, as the other readings show it.
            match t.strip_prefix('-') {
                Some(rest) if rest.chars().all(|c| c == '0' || c == '.') => rest.to_string(),
                _ => t,
            }
        }
        Show::Named | Show::Number(None) => {
            let t = format!("{value:.3}");
            let t = t.trim_end_matches('0').trim_end_matches('.');
            if t == "-0" { "0".to_string() } else { t.to_string() }
        }
    };
    Ok(match (show, unit) {
        (Show::Number(_), _) | (_, "") => digits,
        (Show::Named, "°") => format!("{digits}°"),
        (Show::Named, unit) => format!("{digits} {unit}"),
    })
}

/// The parameters a words expression names (none when it does not parse).
pub fn references(s: &str) -> Vec<String> {
    #[cfg(test)]
    crate::params::param_rows_tests::count_words_read();
    let mut out: Vec<String> = Vec::new();
    for (t, _, _) in terms(s).unwrap_or_default() {
        let names = match t {
            Term::Name(n) | Term::Number { name: n, .. } => vec![n],
            Term::NumberExpr { expr, .. } => crate::expr::references(&expr),
            Term::Text(_) => Vec::new(),
        };
        for n in names {
            if !out.contains(&n) {
                out.push(n);
            }
        }
    }
    out
}

/// The words expression with every reference to `old` renamed to `new` (quoted texts kept).
pub fn rename_reference(s: &str, old: &str, new: &str) -> String {
    rename_references(s, &|name| (name == old).then_some(new))
}

pub(crate) fn rename_references<'a>(s: &str, lookup: &dyn Fn(&str) -> Option<&'a str>) -> String {
    let Ok(terms) = terms(s) else { return s.to_string() };
    let mut out = String::with_capacity(s.len());
    let mut last = 0;
    for (t, a, b) in terms {
        let (at, renamed) = match &t {
            Term::Name(n) => ((a, b), lookup(n).map(str::to_owned)),
            Term::Number { name, at, .. } => (*at, lookup(name).map(str::to_owned)),
            Term::NumberExpr { expr, at, .. } => (*at, Some(crate::expr::rename_references(expr, lookup))),
            Term::Text(_) => continue,
        };
        let Some(renamed) = renamed else { continue };
        out.push_str(s.get(last..at.0).unwrap_or_default());
        out.push_str(&renamed);
        last = at.1;
    }
    out.push_str(s.get(last..).unwrap_or_default());
    out
}

/// The words an expression comes to, each parameter's text from `lookup`.
pub fn eval(s: &str, lookup: &dyn Fn(&str, Show) -> Result<String>) -> Result<String> {
    eval_with_numbers(s, lookup, &|_, _| Err(DocError::Expr("number() takes a number parameter here".into())))
}

/// [`eval`], where `number(expression, decimals)` shows what `numbers` makes of the expression.
pub fn eval_with_numbers(s: &str, lookup: &dyn Fn(&str, Show) -> Result<String>, numbers: &dyn Fn(&str, Show) -> Result<String>) -> Result<String> {
    let mut out = String::new();
    for (t, _, _) in terms(s)? {
        match t {
            Term::Text(text) => out.push_str(&text),
            Term::Name(n) => out.push_str(&lookup(&n, Show::Named)?),
            Term::Number { name, decimals, .. } => out.push_str(&lookup(&name, Show::Number(decimals))?),
            Term::NumberExpr { expr, decimals, .. } => out.push_str(&numbers(&expr, Show::Number(decimals))?),
        }
        if out.len() > MAX_LEN {
            return Err(DocError::Expr("the text is too long".into()));
        }
    }
    Ok(out)
}

/// Classify whether `input` builds text from parameters against a known namespace map.
pub(crate) fn builds_text_in(input: &str, namespaces: &BTreeMap<String, u64>) -> bool {
    is_built(input)
        && (!input.contains('.') || references(input).iter().all(|n| !n.contains('.') || crate::params::qualified_group(n, namespaces).is_ok()))
}

impl Document {
    /// Only opt into dotted words in a namespace that exists in this design.
    /// Stored parameters retain their explicit built flag across edits and reloads.
    pub fn builds_text(&self, input: &str) -> bool {
        is_built(input) && (!input.contains('.') || references(input).iter().all(|n| !n.contains('.') || self.user_parameter_namespace(n).is_ok()))
    }

    pub fn text_param(&self, name: &str) -> Option<&TextParam> {
        #[cfg(test)]
        crate::params::param_rows_tests::count_text_search();
        self.text_params.iter().find(|p| p.name == name)
    }

    /// An explicit font reference can include a namespace (`=Fonts.ttf`).
    /// A literal file with that name is written as `./=Fonts.ttf`.
    pub fn font_parameter(font: &str) -> Option<&str> {
        let name = font.trim_start().strip_prefix('=')?.trim();
        crate::expr::parameter_path(name).then_some(name)
    }

    /// Resolve a sketch text's font family. Only literal font choices can name files.
    pub fn text_font(&self, name: &str, vals: &BTreeMap<String, Value>) -> Result<String> {
        let value = self.text_value(name, vals)?;
        let family = value.trim();
        if family.is_empty() || solidcraft_sketch::check_family(family).is_err() {
            return Err(DocError::Invalid(format!("text parameter `{name}` must give a font family name")));
        }
        Ok(family.to_string())
    }

    /// Resolve a thread size with the sketch text evaluator, preserving literal designations.
    pub fn eval_thread_designation(&self, source: &str, vals: &BTreeMap<String, Value>) -> String {
        // A designation the thread service reads is literal, whatever words it shares with a
        // parameter's name.
        if crate::read_thread(source).is_ok() {
            return source.to_string();
        }
        self.eval_words(source, vals).unwrap_or_else(|_| source.to_string())
    }

    /// The words a words expression comes to in this design, number parameters from `vals`.
    pub fn eval_words(&self, e: &str, vals: &BTreeMap<String, Value>) -> Result<String> {
        let lookup = TextLookup::new(&self.text_params);
        self.eval_words_with(e, vals, &Reads::default(), &lookup)
    }

    /// What text parameter `name` reads now: its text, or what the words expression of a text
    /// built from parameters comes to, number parameters from `vals`.
    pub fn text_value(&self, name: &str, vals: &BTreeMap<String, Value>) -> Result<String> {
        let lookup = TextLookup::new(&self.text_params);
        self.text_value_with(&lookup, name, vals, &Reads::default())
    }

    /// [`Document::text_value`] against an index the caller already built: a caller that reads
    /// every text parameter in turn builds the index once for the whole listing (#29895).
    pub(crate) fn text_value_indexed(&self, lookup: &TextLookup<'_>, name: &str, vals: &BTreeMap<String, Value>) -> Result<String> {
        self.text_value_with(lookup, name, vals, &Reads::default())
    }

    fn text_value_with(&self, lookup: &TextLookup<'_>, name: &str, vals: &BTreeMap<String, Value>, reads: &Reads) -> Result<String> {
        let Some(p) = lookup.get(name) else { return Err(DocError::Expr(format!("unknown text parameter `{name}`"))) };
        if !p.built {
            return Ok(p.text.clone());
        }
        let mut path = reads.path.take();
        let refused = if let Some(at) = path.iter().position(|n| n == name) {
            let circle: Vec<&str> = path.get(at..).unwrap_or_default().iter().map(String::as_str).chain([name]).collect();
            Some(format!("text parameters are built from each other in a circle: {}", circle.join(" → ")))
        } else if reads.count.get() >= MAX_BUILT_READS {
            Some(format!("text parameters read each other more than {MAX_BUILT_READS} times"))
        } else {
            None
        };
        if let Some(why) = refused {
            reads.path.set(path);
            return Err(DocError::Expr(why));
        }
        reads.count.set(reads.count.get() + 1);
        path.push(name.to_string());
        reads.path.set(path);
        let words = self.eval_words_with(&p.text, vals, reads, lookup);
        let mut path = reads.path.take();
        path.pop();
        reads.path.set(path);
        words
    }

    fn eval_words_with(&self, e: &str, vals: &BTreeMap<String, Value>, reads: &Reads, lookup: &TextLookup<'_>) -> Result<String> {
        let number = |expr: &str, show: Show| {
            let value = crate::expr::eval_with(expr, &|n| {
                if lookup.get(n).is_some() {
                    return Err(DocError::Expr(format!("`{n}` is a text parameter: number() takes a number")));
                }
                vals.get(n).copied().ok_or_else(|| DocError::Expr(format!("unknown parameter `{n}`")))
            })
            .map_err(|error| DocError::Expr(format!("number({expr}): {error}")))?;
            show_number(value, &self.units, show)
        };
        eval_with_numbers(
            e,
            &|n, show| match (lookup.get(n), vals.get(n)) {
                (Some(_), _) if show != Show::Named => Err(DocError::Expr(format!("`{n}` is a text parameter: number() takes a number parameter"))),
                (Some(_), _) => self.text_value_with(lookup, n, vals, reads),
                (None, Some(v)) => show_number(*v, &self.units, show).map_err(|error| DocError::Expr(format!("`{n}`: {error}"))),
                (None, None) if self.has_parameter(n) => Err(DocError::Expr(format!("`{n}` has no value"))),
                (None, None) => Err(DocError::Expr(format!("unknown parameter `{n}`"))),
            },
            &number,
        )
    }

    /// Set text parameter `name` to `text` (as typed: [`unquote`]), adding it when new.
    pub fn set_text_param(&mut self, name: &str, text: &str, comment: Option<&str>) -> Result<()> {
        let namespace = self.user_parameter_namespace(name)?;
        let built = self.builds_text(text);
        self.set_text_param_resolved(name, text, comment, namespace, built)
    }

    pub(crate) fn set_text_param_with_namespaces(
        &mut self,
        name: &str,
        text: &str,
        comment: Option<&str>,
        roots: &std::collections::HashSet<String>,
        namespaces: &BTreeMap<String, u64>,
    ) -> Result<()> {
        let namespace = crate::params::user_parameter_namespace_with(name, roots, namespaces)?;
        let built = builds_text_in(text, namespaces);
        self.set_text_param_resolved(name, text, comment, namespace, built)
    }

    fn set_text_param_resolved(&mut self, name: &str, text: &str, comment: Option<&str>, namespace: Option<u64>, built: bool) -> Result<()> {
        if text.len() > MAX_LEN {
            return Err(DocError::Expr("text too long".into()));
        }
        if comment.is_some_and(|c| c.len() > 4096) {
            return Err(DocError::Invalid("comment too long".into()));
        }
        let text = if built { text.trim().to_string() } else { unquote(text) };
        if let Some(p) = self.text_params.iter_mut().find(|p| p.name == name) {
            p.text = text;
            p.built = built;
            if let Some(c) = comment {
                p.comment = c.to_string();
            }
            return Ok(());
        }
        if self.name_taken(name) {
            return Err(DocError::Invalid(format!("`{name}` is a number parameter")));
        }
        if self.params.len() + self.text_params.len() >= MAX_PARAMS {
            return Err(DocError::Invalid("too many parameters".into()));
        }
        self.user_parameter_groups.bind(name, namespace);
        self.text_params.push(TextParam { name: name.to_string(), text, comment: comment.unwrap_or_default().to_string(), built });
        Ok(())
    }

    /// Remove text parameter `name`; refused while a text uses it.
    pub(crate) fn remove_text_param(&mut self, name: &str) -> Result<()> {
        let users = self.param_users(name);
        if !users.is_empty() {
            let list: Vec<String> = users.iter().map(crate::ParamUser::describe).collect();
            return Err(DocError::Invalid(format!("`{name}` is used by {}", list.join(", "))));
        }
        self.text_params.retain(|p| p.name != name);
        self.user_parameter_groups.remove_member(name);
        self.favorites.remove(name);
        self.parameter_tags.remove_param(name);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_expressions_join_quoted_texts_and_parameters() {
        let look = |n: &str, _: Show| match n {
            "Label" => Ok("TAG-1".to_string()),
            _ => Err(DocError::Expr(format!("unknown text parameter `{n}`"))),
        };
        assert_eq!(eval("Label + '-L'", &look).unwrap(), "TAG-1-L");
        assert_eq!(eval("\"it's \" + Label", &look).unwrap(), "it's TAG-1");
        assert_eq!(eval("'it''s'", &look).unwrap(), "it's");
        assert_eq!(eval("'a+b' + 'c'", &look).unwrap(), "a+bc");
        for bad in ["", "Label +", "+ 'a'", "Label 'a'", "'open", "Label - 'a'", "Other"] {
            assert!(eval(bad, &look).is_err(), "{bad}");
        }
        assert_eq!(references("Label + 'Label' + Other + Label"), ["Label", "Other"]);
        assert_eq!(rename_reference("Label+'Label-' + Label", "Label", "Tag"), "Tag+'Label-' + Tag");
        assert_eq!(unquote(" 'A B' "), "A B");
        assert_eq!(unquote("\"it''s\""), "it''s");
        assert_eq!(unquote("'it''s'"), "it's");
        assert_eq!(unquote("'a' + 'b'"), "'a' + 'b'");
        assert_eq!(unquote("TAG-1"), "TAG-1");
    }

    #[test]
    fn mass_parameters_show_kilograms_in_the_words() {
        let doc = Document::new("Mass labels");
        let defs = [
            crate::expr::ParamDef { name: "Weight".into(), expr: "2".into(), unit: "kg".into() },
            crate::expr::ParamDef { name: "SmallWeight".into(), expr: "125".into(), unit: "g".into() },
        ];
        let (mut vals, errors) = crate::expr::eval_params(&defs, 1.0);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(doc.eval_words("'Weight: ' + Weight", &vals).unwrap(), "Weight: 2 kg");
        assert_eq!(doc.eval_words("SmallWeight", &vals).unwrap(), "0.125 kg");
        assert_eq!(doc.eval_words("number(Weight, 2)", &vals).unwrap(), "2.00");
        assert_eq!(doc.eval_words("number(SmallWeight)", &vals).unwrap(), "0.125");

        vals.insert("SquaredMass".into(), Value { v: 4.0, len: 0, ang: 0, mass: 2 });
        assert!(doc.eval_words("SquaredMass", &vals).is_err());
        assert!(doc.eval_words("number(SquaredMass)", &vals).is_err());
    }

    /// #9281: a number parameter in the words shows its value; `number()` drops the unit and
    /// can fix the decimals; a rename reaches inside `number()`.
    #[test]
    fn number_parameters_show_their_value_in_the_words() {
        let look = |n: &str, show: Show| match n {
            "Width" => show_number(Value::length(85.0), "mm", show),
            "Gap" => show_number(Value::length(12.7), "in", show),
            "Tilt" => show_number(Value::angle(30f64.to_radians()), "mm", show),
            "Count" => show_number(Value::num(4.0), "mm", show),
            "Area" => show_number(Value::of_kind(Kind::Area, 1.0), "mm", show),
            _ => Err(DocError::Expr(format!("unknown parameter `{n}`"))),
        };
        assert_eq!(eval("'Width: ' + Width", &look).unwrap(), "Width: 85 mm");
        assert_eq!(eval("Gap", &look).unwrap(), "0.5 in");
        assert_eq!(eval("Tilt + ' / ' + Count", &look).unwrap(), "30° / 4");
        assert_eq!(eval("number(Width) + 'x' + number( Width , 2 )", &look).unwrap(), "85x85.00");
        assert_eq!(eval("number(Tilt, 1)", &look).unwrap(), "30.0");
        for bad in ["number(Width", "number()", "number(Width, x)", "number(Width, 9)", "number(Width 2)", "Area", "number('a')"] {
            assert!(eval(bad, &look).is_err(), "{bad}");
        }
        assert_eq!(references("number(Width, 1) + Count"), ["Width", "Count"]);
        assert_eq!(references("'M' + number(max(Width, 2 mm) / (1 mm), 0)"), ["Width"]);
        assert_eq!(rename_reference("number( max(Width, 2 mm) / (1 mm) , 0)", "Width", "W"), "number( max(W, 2 mm) / (1 mm) , 0)");
        assert_eq!(rename_reference("number(Width, 1) + Width + 'Width'", "Width", "W"), "number(W, 1) + W + 'Width'");
        assert_eq!(show_number(Value::length(-0.0001), "mm", Show::Named).unwrap(), "0 mm");
        assert!(show_number(Value::num(f64::NAN), "mm", Show::Named).is_err());
    }

    /// A value that rounds to nothing shows as `0`, never `-0`, whether the words give the decimals or not.
    #[test]
    fn a_number_that_rounds_to_zero_shows_no_minus_sign() {
        let small = Value::length(-0.0004);
        assert_eq!(show_number(small, "mm", Show::Named).unwrap(), "0 mm");
        assert_eq!(show_number(small, "mm", Show::Number(None)).unwrap(), "0");
        assert_eq!(show_number(small, "mm", Show::Number(Some(0))).unwrap(), "0");
        assert_eq!(show_number(small, "mm", Show::Number(Some(2))).unwrap(), "0.00");
        assert_eq!(show_number(Value::angle(-0.001f64.to_radians()), "mm", Show::Number(Some(1))).unwrap(), "0.0");
        // A negative that does not round to zero keeps its sign.
        assert_eq!(show_number(Value::length(-0.006), "mm", Show::Number(Some(2))).unwrap(), "-0.01");
        assert_eq!(show_number(Value::length(-0.4), "mm", Show::Number(Some(1))).unwrap(), "-0.4");
    }

    /// #26038: `parameters.change` with several names reads each changed built text with that batch's
    /// numbers: a text naming nothing, or two built from each other, is refused and changes nothing,
    /// and a count changed together with a text built from it is seen.
    #[test]
    fn a_batch_change_refuses_a_text_that_cannot_be_read_and_sees_its_own_numbers() {
        let mut doc = Document::new("Batch texts");
        doc.add_user_param("k", "4", None, None).unwrap();
        doc.set_text_param("code", "'STRIP-' + number(k, 0)", None).unwrap();
        doc.set_text_param("other", "B", None).unwrap();
        let change = |doc: &mut Document, list: &[(&str, &str)]| {
            doc.change_params_atomic(&list.iter().map(|(n, e)| (n.to_string(), e.to_string())).collect::<Vec<_>>())
        };
        let before = doc.clone();
        let unknown = change(&mut doc, &[("code", "'STRIP-' + nosuch")]).unwrap_err().to_string();
        assert!(unknown.contains("`code`") && unknown.contains("nosuch"), "{unknown}");
        let circle = change(&mut doc, &[("code", "other + '-A'"), ("other", "code + '-B'")]).unwrap_err().to_string();
        assert!(circle.contains("circle"), "{circle}");
        assert_eq!(doc.text_param("code").unwrap().text, before.text_param("code").unwrap().text);
        assert_eq!(doc.text_param("other").unwrap().text, "B");
        assert!(!doc.text_param("other").unwrap().built);
        change(&mut doc, &[("k", "12"), ("code", "'S-' + number(k, 0)")]).unwrap();
        let (vals, _) = doc.param_values();
        assert_eq!(doc.text_value("code", &vals).unwrap(), "S-12");
    }

    #[test]
    fn dotted_words_need_a_namespace_before_becoming_references() {
        let mut doc = Document::new("words");
        let words = "'Drawing ' + part.rev";
        doc.set_text_param("title", words, None).unwrap();
        doc.import_params(&format!("name,expression,unit\nimported,{words},text\n")).unwrap();
        assert!(!doc.text_param("imported").unwrap().built);
        doc.configs.columns.push(crate::config::Column::Param("title".into()));
        doc.add_configuration_row("label".to_owned(), vec![words.to_owned()]).unwrap();
        let mut flat = Document::from_json(&doc.to_json()).unwrap();
        flat.apply_configuration("label").unwrap();
        assert!(flat.configuration_matches());
        assert_eq!(flat.text_value("title", &flat.param_values().0).unwrap(), words);
        doc.create_parameter_group("part", None, true).unwrap();
        doc.set_text_param("part.rev", "A", None).unwrap();
        doc.set_text_param("built", words, None).unwrap();
        let opened = Document::from_json(&doc.to_json()).unwrap();
        let vals = opened.param_values().0;
        assert_eq!(opened.text_value("title", &vals).unwrap(), words);
        assert_eq!(opened.text_value("built", &vals).unwrap(), "Drawing A");
    }

    /// #26038: a text parameter typed as a words expression that reads a parameter is built from
    /// it and follows it, `number()` with `if()` and the comparisons included; any other input
    /// stays a text as typed. A name it can't read and a circle are errors, not a crash or a hang.
    #[test]
    fn a_text_parameter_built_from_a_number_parameter_follows_it() {
        for built in ["'STRIP-' + k", "\"STRIP-\" + k", "'STRIP-' + number(k, 0)", "number(k)", "Label + '-L'"] {
            assert!(is_built(built), "{built}");
        }
        assert!(is_built("'S' + number(if(gt(k, 9), k, 0), 0)"));
        for typed in ["STRIP-4", "k", "'STRIP-4'", "'a' + 'b'", "concat(\"STRIP-\", k)", "M6 + washer", "a = b", ""] {
            assert!(!is_built(typed), "{typed}");
        }
        let count = |k: &str| crate::expr::eval_params(&[crate::expr::ParamDef { name: "k".into(), expr: k.into(), unit: String::new() }], 1.0);
        let (vals, errors) = count("4");
        assert!(errors.is_empty(), "{errors:?}");
        let mut doc = Document::new("Built texts");
        doc.set_text_param("code", " \"STRIP-\" + number(k, 0) ", None).unwrap();
        doc.set_text_param("label", "code + '-L'", None).unwrap();
        doc.set_text_param("plain", "STRIP-4", None).unwrap();
        doc.set_text_param("big", "'S' + number(if(gt(k, 9), k, 0), 0)", None).unwrap();
        let code = doc.text_param("code").unwrap();
        assert!(code.built && !doc.text_param("plain").unwrap().built);
        assert_eq!(code.text, "\"STRIP-\" + number(k, 0)", "kept as typed, without the spaces round it");
        assert_eq!(doc.text_value("code", &vals).unwrap(), "STRIP-4");
        assert_eq!(doc.text_value("label", &vals).unwrap(), "STRIP-4-L");
        assert_eq!(doc.text_value("big", &vals).unwrap(), "S0");
        assert_eq!(doc.eval_words("label + '/' + plain", &vals).unwrap(), "STRIP-4-L/STRIP-4");
        let (vals, _) = count("12");
        assert_eq!(doc.text_value("code", &vals).unwrap(), "STRIP-12");
        assert_eq!(doc.text_value("label", &vals).unwrap(), "STRIP-12-L");
        assert_eq!(doc.text_value("big", &vals).unwrap(), "S12");
        // Typed again as a text, it is a text again.
        doc.set_text_param("code", "'STRIP-9'", None).unwrap();
        assert!(!doc.text_param("code").unwrap().built);
        assert_eq!(doc.text_value("code", &vals).unwrap(), "STRIP-9");
        doc.set_text_param("code", "'x' + nope", None).unwrap();
        assert!(doc.text_value("code", &vals).unwrap_err().to_string().contains("nope"));
        doc.set_text_param("code", "'x' + label", None).unwrap();
        let e = doc.text_value("label", &vals).unwrap_err().to_string();
        assert!(e.contains("circle: label → code → label"), "{e}");
        // Saved with its flag, and read back built.
        let reopened = Document::from_json(&doc.to_json()).unwrap();
        assert!(reopened.text_param("big").unwrap().built && !reopened.text_param("plain").unwrap().built);
        assert_eq!(reopened.text_value("big", &vals).unwrap(), "S12");
    }

    /// A number expression inside `number()`: the words show its value, hostile input is refused.
    #[test]
    fn number_shows_a_number_expression() {
        let doc = Document::new("Expression labels");
        let defs = [crate::expr::ParamDef { name: "m_left".into(), expr: "5".into(), unit: "mm".into() }];
        let (vals, errors) = crate::expr::eval_params(&defs, 1.0);
        assert!(errors.is_empty(), "{errors:?}");
        let words = "'M' + number(max(m_left, 2 mm) / (1 mm), 0)";
        assert_eq!(doc.eval_words(words, &vals).unwrap(), "M5");
        assert_eq!(doc.eval_words("number(m_left * 2, 1)", &vals).unwrap(), "10.0");
        for bad in ["number(m_left +, 0)", "number(m_left / 0)", "number(nope + 1)", "number((m_left)", "number(m_left,)", "number('a' + 1)"] {
            assert!(doc.eval_words(bad, &vals).is_err(), "{bad}");
        }
    }

    /// Inch and foot marks after a number and constants work in `number()`; quoted texts do not.
    #[test]
    fn number_takes_unit_marks_and_constants() {
        let doc = Document::new("Mark labels");
        let (vals, _) = crate::expr::eval_params(&[], 1.0);
        assert_eq!(doc.eval_words("number(1\" / (1 mm), 1)", &vals).unwrap(), "25.4");
        assert_eq!(doc.eval_words("number(1' / (1 mm), 1)", &vals).unwrap(), "304.8");
        assert_eq!(doc.eval_words("number(pi, 2)", &vals).unwrap(), "3.14");
        for bad in ["number('a')", "number(\"a\")", "number('a)')", "number(\"a,1\")", "number(1 + 'a)')"] {
            assert!(doc.eval_words(bad, &vals).is_err(), "{bad}");
        }
        let look = |n: &str, _: Show| match n {
            "Pitch" => Ok("1.5".to_string()),
            _ => Err(DocError::Expr(format!("unknown `{n}`"))),
        };
        assert_eq!(eval("number(Pitch)", &look).unwrap(), "1.5");
        assert_eq!(references("number(Pitch, 1)"), ["Pitch"]);
    }
}
