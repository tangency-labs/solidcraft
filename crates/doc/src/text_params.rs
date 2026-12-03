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
//! A text parameter can be built the same way (#26038): typed as an expression that joins texts
//! and parameters with `+`, or shows a number with `number()`, and names only parameters the design
//! has (`'STRIP-' + number(k, 0)`), it keeps that `expression` and its `text` follows it, worked out
//! again whenever a parameter changes ([`Document::refreshed_texts`]). Anything else typed is the
//! text itself, as before: `TAG-1`, a lone name, or one quoted text (`'A + B'`). A part number can
//! follow such an expression too ([`crate::metadata::PART_NUMBER_EXPRESSION`]).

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
    /// The text; with an `expression`, what it last came to.
    pub text: String,
    /// The words expression the text is built from (#26038), when it is built from one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expression: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub comment: String,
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
    while cs.get(i).is_some_and(|x| x.1.is_alphanumeric() || x.1 == '_') {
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
    let bare = !crate::expr::CONSTANTS.contains(&arg.as_str())
        && arg.chars().all(|c| c.is_alphanumeric() || c == '_')
        && arg.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_');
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
        Show::Number(Some(d)) => format!("{value:.*}", usize::from(d)),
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

/// Whether `s` is a words expression rather than a text: it parses, and either joins two or more
/// terms with `+` or shows a number with `number()` (#26038). One quoted text or a lone word is not.
pub fn is_expression(s: &str) -> bool {
    terms(s).is_ok_and(|t| t.len() > 1 || t.iter().any(|(t, _, _)| matches!(t, Term::Number { .. } | Term::NumberExpr { .. })))
}

/// The words expression with every reference to `old` renamed to `new` (quoted texts kept).
pub fn rename_reference(s: &str, old: &str, new: &str) -> String {
    let Ok(terms) = terms(s) else { return s.to_string() };
    let mut out = String::with_capacity(s.len());
    let mut last = 0;
    for (t, a, b) in terms {
        let (at, renamed) = match &t {
            Term::Name(n) if n == old => ((a, b), new.to_string()),
            Term::Number { name, at, .. } if name == old => (*at, new.to_string()),
            Term::NumberExpr { expr, at, .. } if crate::expr::references(expr).iter().any(|r| r == old) => {
                (*at, crate::expr::rename_reference(expr, old, new))
            }
            _ => continue,
        };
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

impl Document {
    pub fn text_param(&self, name: &str) -> Option<&TextParam> {
        self.text_params.iter().find(|p| p.name == name)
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
        self.eval_words_within(e, vals, 0)
    }

    /// The text a text parameter shows with number parameters at `vals`: its expression's words
    /// when it is built from one, else its text.
    pub fn text_param_value(&self, p: &TextParam, vals: &BTreeMap<String, Value>) -> Result<String> {
        self.text_param_value_within(p, vals, 0)
    }

    fn text_param_value_within(&self, p: &TextParam, vals: &BTreeMap<String, Value>, depth: usize) -> Result<String> {
        let Some(e) = &p.expression else { return Ok(p.text.clone()) };
        // Each step reads another text parameter: more steps than there are of them is a loop.
        if depth > self.text_params.len() {
            return Err(DocError::Expr(format!("text parameter `{}` is built from itself", p.name)));
        }
        self.eval_words_within(e, vals, depth + 1).map_err(|error| DocError::Expr(format!("`{}`: {error}", p.name)))
    }

    fn eval_words_within(&self, e: &str, vals: &BTreeMap<String, Value>, depth: usize) -> Result<String> {
        let number = |expr: &str, show: Show| {
            let value = crate::expr::eval_with(expr, &|n| {
                if self.text_param(n).is_some() {
                    return Err(DocError::Expr(format!("`{n}` is a text parameter: number() takes a number")));
                }
                vals.get(n).copied().ok_or_else(|| DocError::Expr(format!("unknown parameter `{n}`")))
            })
            .map_err(|error| DocError::Expr(format!("number({expr}): {error}")))?;
            show_number(value, &self.units, show)
        };
        eval_with_numbers(
            e,
            &|n, show| match (self.text_param(n), vals.get(n)) {
                (Some(_), _) if show != Show::Named => Err(DocError::Expr(format!("`{n}` is a text parameter: number() takes a number parameter"))),
                (Some(p), _) => self.text_param_value_within(p, vals, depth),
                (None, Some(v)) => show_number(*v, &self.units, show).map_err(|error| DocError::Expr(format!("`{n}`: {error}"))),
                (None, None) if self.name_taken(n) => Err(DocError::Expr(format!("`{n}` has no value"))),
                (None, None) => Err(DocError::Expr(format!("unknown parameter `{n}`"))),
            },
            &number,
        )
    }

    /// What text parameter `name` holds when `typed` is typed for it: the text and, when `typed` is
    /// an expression ([`is_expression`]) naming only parameters this design has, that expression,
    /// worked out now. One quoted text, a lone word or anything that is no expression is the text
    /// itself ([`unquote`]).
    pub fn typed_text(&self, name: &str, typed: &str) -> Result<(String, Option<String>)> {
        let names = references(typed);
        if !is_expression(typed) || !names.iter().all(|n| n != name && self.name_taken(n)) {
            if is_expression(typed) && names.iter().any(|n| n == name) {
                return Err(DocError::Expr(format!("text parameter `{name}` can't be built from itself")));
            }
            return Ok((unquote(typed), None));
        }
        let expression = typed.trim().to_string();
        let mut probe = self.clone();
        match probe.text_params.iter_mut().find(|p| p.name == name) {
            Some(p) => p.expression = Some(expression.clone()),
            None => probe.text_params.push(TextParam {
                name: name.into(),
                text: String::new(),
                expression: Some(expression.clone()),
                comment: String::new(),
            }),
        }
        let (vals, _) = self.param_values();
        let text = probe.eval_words(name, &vals)?;
        Ok((text, Some(expression)))
    }

    /// This design with every text parameter built from an expression, and every part number built
    /// from one ([`crate::metadata::PART_NUMBER_EXPRESSION`]), as the parameters make them now
    /// (#26038); `None` when none changes. An expression that can't be worked out keeps the text it
    /// had. A design without such expressions costs nothing.
    pub fn refreshed_texts(&self) -> Option<Document> {
        use crate::metadata::{Owner, PART_NUMBER, PART_NUMBER_EXPRESSION};
        let built = |m: &crate::Metadata| m.text(PART_NUMBER_EXPRESSION).is_some();
        if !self.text_params.iter().any(|p| p.expression.is_some()) && !built(&self.metadata) && !self.components.iter().any(|c| built(&c.metadata)) {
            return None;
        }
        let (vals, _) = self.param_values();
        let mut next: Option<Document> = None;
        for (i, p) in self.text_params.iter().enumerate() {
            if p.expression.is_none() {
                continue;
            }
            if let Ok(text) = self.text_param_value(p, &vals)
                && text != p.text
                && let Some(q) = next.get_or_insert_with(|| self.clone()).text_params.get_mut(i)
            {
                q.text = text;
            }
        }
        let number = |m: &crate::Metadata| -> Option<String> {
            let text = self.eval_words(m.text(PART_NUMBER_EXPRESSION)?, &vals).ok()?;
            (m.part_number() != Some(text.as_str())).then_some(text)
        };
        if let Some(text) = number(&self.metadata) {
            let _ = next.get_or_insert_with(|| self.clone()).metadata.set(Owner::Design, PART_NUMBER, text.into());
        }
        for (i, c) in self.components.iter().enumerate() {
            if let Some(text) = number(&c.metadata)
                && let Some(c) = next.get_or_insert_with(|| self.clone()).components.get_mut(i)
            {
                let _ = c.metadata.set(Owner::Component, PART_NUMBER, text.into());
            }
        }
        next
    }

    /// Set text parameter `name` to `text` (as typed: [`Document::typed_text`]), adding it when new.
    pub fn set_text_param(&mut self, name: &str, text: &str, comment: Option<&str>) -> Result<()> {
        if let Some(p) = Self::param_name_problem(name) {
            return Err(DocError::Invalid(p));
        }
        if text.len() > MAX_LEN {
            return Err(DocError::Expr("text too long".into()));
        }
        if comment.is_some_and(|c| c.len() > 4096) {
            return Err(DocError::Invalid("comment too long".into()));
        }
        let (text, expression) = self.typed_text(name, text)?;
        if let Some(p) = self.text_params.iter_mut().find(|p| p.name == name) {
            p.text = text;
            p.expression = expression;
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
        self.text_params.push(TextParam { name: name.to_string(), text, expression, comment: comment.unwrap_or_default().to_string() });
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
        self.favorites.remove(name);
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

    /// #26038: a text parameter typed as an expression follows the number parameters it reads, and
    /// so does a part number built from one; anything else typed stays the text it was.
    #[test]
    fn a_text_parameter_and_a_part_number_follow_the_numbers_they_are_built_from() {
        use crate::metadata::{Owner, PART_NUMBER_EXPRESSION};
        let mut doc = Document::new("Strip");
        doc.add_user_param("k", "4", Some(""), None).unwrap();
        doc.add_user_param("code", "'STRIP-' + number(k, 0)", Some(TEXT_UNIT), None).unwrap();
        doc.add_user_param("label", "code + ' (' + k + ' pins)'", Some(TEXT_UNIT), None).unwrap();
        assert_eq!(doc.text_param("code").map(|p| (p.text.as_str(), p.expression.as_deref())), Some(("STRIP-4", Some("'STRIP-' + number(k, 0)"))));
        assert_eq!(doc.text_param("label").unwrap().text, "STRIP-4 (4 pins)");
        assert!(doc.refreshed_texts().is_none(), "nothing to follow yet");

        // Texts, a lone word, one quoted text and names the design doesn't have stay as typed.
        for (typed, text) in [("TAG-1", "TAG-1"), ("k", "k"), ("'k + code'", "k + code"), ("A + B", "A + B"), ("\"x\"", "x")] {
            doc.set_text_param("plain", typed, None).unwrap();
            let p = doc.text_param("plain").unwrap();
            assert_eq!((p.text.as_str(), p.expression.as_deref()), (text, None), "{typed}");
        }
        assert!(doc.add_user_param("loop", "'x' + loop", Some(TEXT_UNIT), None).is_err());
        assert!(doc.change_param("code", "label + 'x'", None, None).is_err(), "code -> label -> code");
        assert!(doc.add_user_param("bad", "'x' + number(code, 0)", Some(TEXT_UNIT), None).is_err(), "number() of a text");

        let mut c = crate::Component { id: 1, name: "Strip".into(), ..Default::default() };
        c.metadata.set(Owner::Component, PART_NUMBER_EXPRESSION, "code".into()).unwrap();
        doc.components.push(c);
        doc.metadata.set(Owner::Design, PART_NUMBER_EXPRESSION, "'DES-' + code".into()).unwrap();
        doc = doc.refreshed_texts().expect("the part numbers are built");
        assert_eq!((doc.components[0].metadata.part_number(), doc.metadata.part_number()), (Some("STRIP-4"), Some("DES-STRIP-4")));

        doc.change_param("k", "12", None, None).unwrap();
        let sketch_words = doc.eval_words("label", &doc.param_values().0).unwrap();
        assert_eq!(sketch_words, "STRIP-12 (12 pins)", "a sketch text reads the new value at once");
        doc = doc.refreshed_texts().expect("k changed");
        assert_eq!(doc.text_param("code").unwrap().text, "STRIP-12");
        assert_eq!(doc.text_param("label").unwrap().text, "STRIP-12 (12 pins)");
        assert_eq!(doc.components[0].metadata.part_number(), Some("STRIP-12"));
        assert_eq!(doc.metadata.part_number(), Some("DES-STRIP-12"));
        assert!(doc.refreshed_texts().is_none(), "up to date");

        // What the texts read can't go, a rename reaches inside them, and the rows list them.
        assert!(doc.remove_param("k").is_err());
        assert!(doc.remove_text_param("code").is_err());
        doc.rename_param("k", "pins").unwrap();
        doc.rename_param("code", "mpn").unwrap();
        assert_eq!(doc.text_param("mpn").unwrap().expression.as_deref(), Some("'STRIP-' + number(pins, 0)"));
        assert_eq!(doc.text_param("label").unwrap().expression.as_deref(), Some("mpn + ' (' + pins + ' pins)'"));
        assert_eq!(doc.components[0].metadata.text(PART_NUMBER_EXPRESSION), Some("mpn"));
        let rows = doc.param_rows();
        let row = rows.iter().find(|r| r.name == "mpn").unwrap();
        assert_eq!(
            (row.expression.as_str(), row.text.as_deref(), row.uses.clone()),
            ("'STRIP-' + number(pins, 0)", Some("STRIP-12"), vec!["pins".to_string()])
        );

        // Typed as plain text again, it stops following.
        doc.change_param("mpn", "CUSTOM-1", None, None).unwrap();
        assert_eq!(doc.text_param("mpn").map(|p| (p.text.as_str(), p.expression.is_none())), Some(("CUSTOM-1", true)));
        let saved = serde_json::to_value(doc.text_param("mpn").unwrap()).unwrap();
        assert_eq!(saved, serde_json::json!({"name": "mpn", "text": "CUSTOM-1"}), "a plain text saves as before");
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
