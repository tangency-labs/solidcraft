//! Insert from an ordering code: pick an installed generator, type a manufacturer's ordering
//! code, see at once what it means (its fields, the configuration row and parameter values it
//! gives, where the row's numbers come from, or the generator's own reason for refusing it), change
//! a choice field to see the code it makes, and insert the part. The dialog only reads the
//! package; `generator.insert` does the work (docs/formats/generator.md, RFC 0017).

use serde_json::{Value as Json, json};
use solidcraft_engine::generator::code_template::FieldKind;
use solidcraft_engine::generator::{Package, Refusal, RefusalKind, Resolved, installed};

use crate::SolveApp;
use crate::dialogs::Kind;
use crate::dialogs::tool_body::ToolBody;
use crate::selection::SelInput;
use crate::tool_form::{Content, Field};

/// What the dialog holds.
#[derive(Clone, Debug, Default)]
pub struct Gen {
    /// The installed packages, read once when the dialog first draws.
    pub packages: Option<Vec<installed::Installed>>,
    fingerprint: Option<Vec<(std::path::PathBuf, Option<std::time::SystemTime>)>>,
    /// When the installed folders were last walked for changes: at most once a second, so the
    /// walk stays off most frames even with a large library installed.
    checked: Option<web_time::Instant>,
    /// Which of them is chosen.
    pub package: usize,
    /// The ordering code as typed.
    pub code: String,
    /// The last code prefix-matched against installed packages, so typing a new code switches to
    /// the matching generator without overriding a manual selection made for the same code.
    matched_code: String,
    /// The packages `matched_code` can mean, and how many were installed when it was read:
    /// finding them can run the packages' scripts, so not on every frame.
    matches: Vec<usize>,
    matched_among: usize,
    /// What the code meant, for the (package, code) it was read for.
    reading: Option<(usize, String, Result<Resolved, Refusal>)>,
}

pub fn start(_: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    (id == "generator.insert").then(|| (Kind::Generator(Gen::default()), Vec::new()))
}

/// A field's value as the person reads it.
fn shown(v: &Json) -> String {
    match v {
        Json::String(s) => s.clone(),
        Json::Object(o) => {
            o.iter().map(|(k, x)| if x == &Json::Bool(true) { k.clone() } else { format!("{k} {}", shown(x)) }).collect::<Vec<_>>().join(", ")
        }
        other => other.to_string(),
    }
}

/// [`shown`] for the window: a number has a real minus sign, and none on a zero. A text stays as it is.
fn window_text(v: &Json) -> String {
    match v {
        Json::Number(_) if v.as_f64() == Some(0.0) => "0".to_owned(),
        Json::Number(n) => solidcraft_display_units::shown(&n.to_string()).into_owned(),
        _ => shown(v),
    }
}

/// Where a row's numbers come from, as one line: `Catalog, page 12; Verified`.
fn row_line(r: &Resolved) -> Option<String> {
    let row = r.row.as_ref()?;
    let mut parts: Vec<String> = Vec::new();
    if !row.source.is_empty() {
        match &row.page {
            Some(page) => parts.push(format!("{}, {page}", row.source)),
            None => parts.push(row.source.clone()),
        }
    }
    parts.push(solidcraft_ui_text::tr_by_id(&format!("ui.generator.status.{}", row.status)).to_string());
    if !row.note.is_empty() {
        parts.push(row.note.clone());
    }
    Some(parts.join("; "))
}

/// The values a choice or letter-map field offers.
fn options(kind: &FieldKind) -> Option<Vec<String>> {
    match kind {
        FieldKind::Choice(values) => Some(values.clone()),
        FieldKind::Map(pairs) => Some(pairs.iter().map(|(_, v)| v.clone()).collect()),
        _ => None,
    }
}

/// How often an open dialog looks for libraries installed, updated or removed meanwhile.
const FINGERPRINT_EVERY: std::time::Duration = std::time::Duration::from_secs(1);

pub fn rows(app: &SolveApp, host: &mut impl ToolBody, k: &mut Gen) -> bool {
    let now = web_time::Instant::now();
    if k.checked.is_none_or(|at| now.duration_since(at) >= FINGERPRINT_EVERY) {
        k.checked = Some(now);
        let fingerprint = installed::fingerprint();
        if k.fingerprint.as_ref().is_some_and(|old| old != &fingerprint) {
            k.packages = None;
            k.reading = None;
            k.package = 0;
            k.matched_code.clear();
        }
        k.fingerprint = Some(fingerprint);
    }
    let packages = k.packages.get_or_insert_with(|| installed::list().0);
    if packages.is_empty() {
        let folder = installed::dir().map(|d| d.display().to_string()).unwrap_or_default();
        host.show([Field::hint("generator_none", &tr!(app, "ui.generator.parts_library", folder = &folder))]);
        return false;
    }
    let trimmed = k.code.trim().to_string();
    if trimmed.is_empty() {
        k.matched_code.clear();
        k.matches.clear();
    } else if k.code != k.matched_code || k.matched_among != packages.len() {
        k.matched_code = k.code.clone();
        k.matched_among = packages.len();
        k.matches = installed::matching_indices(packages, &trimmed);
        match k.matches.as_slice() {
            [only] => k.package = *only,
            [first, ..] if !k.matches.contains(&k.package) => k.package = *first,
            _ => {}
        }
    }
    let matches = k.matches.clone();
    if matches.len() > 1 {
        let names: Vec<&str> = matches.iter().map(|&i| packages[i].package.name.as_str()).collect();
        let mut local = matches.iter().position(|&i| i == k.package).unwrap_or(0);
        host.show([Field::hint("generator_multiple_matches", tr!(app, "ui.generator.multiple_matches"))]);
        host.show([Field::choice("generator_package", tr!(app, "ui.generator.generator"), &mut local, &names)]);
        if let Some(&picked) = matches.get(local) {
            k.package = picked;
        }
    } else {
        k.package = k.package.min(packages.len().saturating_sub(1));
        let names: Vec<&str> = packages.iter().map(|p| p.package.name.as_str()).collect();
        host.show([Field::choice("generator_package", tr!(app, "ui.generator.generator"), &mut k.package, &names)]);
    }
    let Some(chosen) = packages.get(k.package) else { return false };
    let g: &Package = &chosen.package;
    if !g.description.is_empty() {
        host.show([Field::content("generator_description", Content::Note(&g.description))]);
    }
    let enter = host.show([Field::text("generator_code", tr!(app, "ui.generator.code"), &mut k.code, tr!(app, "ui.generator.code_hint"))]);
    if trimmed.is_empty() {
        host.show([Field::hint("generator_type_a_code", tr!(app, "ui.generator.type_a_code"))]);
        return enter;
    }
    if matches.is_empty() {
        host.show([Field::error_status("generator_no_match", &tr!(app, "ui.generator.no_match", code = &trimmed))]);
        return enter;
    }
    let stale = !matches!(&k.reading, Some((i, c, _)) if *i == k.package && *c == k.code);
    if stale {
        k.reading = Some((k.package, k.code.clone(), g.parse(&k.code)));
    }
    match k.reading.as_ref().map(|r| &r.2) {
        Some(Ok(r)) => {
            if r.code != k.code.trim() {
                host.show([Field::value("generator_written_as", tr!(app, "ui.generator.written_as"), &r.code)]);
            }
            if let Some(t) = g.templates.get(r.template) {
                host.show([Field::value("generator_template", tr!(app, "ui.generator.template"), t.template.source())]);
            }
            // A choice field can be changed here: the code is written again from the fields.
            let mut edited: Option<(String, String)> = None;
            for (name, value) in &r.fields {
                // The letters of a letter map sit beside its value; the value is what is shown.
                if name.strip_suffix("_code").is_some_and(|base| r.fields.contains_key(base)) {
                    continue;
                }
                match g.declared.get(name).and_then(|d| options(&d.kind)) {
                    Some(list) => {
                        let current = shown(value);
                        let mut at = list.iter().position(|o| *o == current).unwrap_or(0);
                        let before = at;
                        let labels: Vec<&str> = list.iter().map(String::as_str).collect();
                        host.show([Field::choice(&format!("generator_field_{name}"), name, &mut at, &labels)]);
                        if at != before
                            && let Some(new) = list.get(at)
                        {
                            edited = Some((name.clone(), new.clone()));
                        }
                    }
                    None => {
                        host.show([Field::value(&format!("generator_field_{name}"), name, &window_text(value))]);
                    }
                }
            }
            if let Some((name, new)) = edited {
                let mut fields = r.fields.clone();
                fields.insert(name, Json::String(new));
                if let Ok((_, printed)) = g.code_for(&fields, None) {
                    k.code = printed;
                }
            }
            if let Some(row) = &r.configuration {
                host.show([Field::value("generator_configuration", tr!(app, "ui.generator.configuration"), row)]);
            }
            if !r.parameters.is_empty() {
                let line = r
                    .parameters
                    .iter()
                    .map(|(n, v)| {
                        // Expressions, or the words of a text parameter, which stay as they are.
                        let value = v.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '-' | '.' | '('));
                        format!("{n} = {}", if value { solidcraft_display_units::shown(v) } else { v.into() })
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                host.show([Field::value("generator_parameters", tr!(app, "ui.generator.parameters"), &line)]);
            }
            if let Some(d) = &r.description {
                host.show([Field::value("generator_makes", tr!(app, "ui.generator.makes"), d)]);
            }
            if let Some(line) = row_line(r) {
                host.show([Field::value("generator_source", tr!(app, "ui.generator.source"), &line)]);
            }
            for (i, warning) in r.warnings.iter().enumerate() {
                host.show([Field::warning(&format!("generator_warning_{i}"), warning)]);
            }
        }
        Some(Err(Refusal { kind, message })) => {
            let why = if *kind == RefusalKind::NotModelled { tr!(app, "ui.generator.not_modelled") } else { tr!(app, "ui.generator.refused") };
            host.show([Field::error_status("generator_refused", &format!("{why} {message}"))]);
        }
        None => {}
    }
    enter
}

pub fn commands(app: &SolveApp, k: &Gen) -> Result<Vec<(String, Json)>, String> {
    let Some(packages) = k.packages.as_ref().filter(|l| !l.is_empty()) else { return Err(tr!(app, "ui.generator.pick").into()) };
    let code = k.code.trim();
    if code.is_empty() {
        return Err(tr!(app, "ui.generator.type_a_code").into());
    }
    let matches =
        if k.matched_code == k.code && k.matched_among == packages.len() { k.matches.clone() } else { installed::matching_indices(packages, code) };
    if matches.is_empty() {
        return Err(tr!(app, "ui.generator.no_match", code = code));
    }
    let idx = if (k.matched_code == k.code && k.package < packages.len()) || matches.contains(&k.package) { k.package } else { matches[0] };
    let chosen = &packages[idx];
    chosen.package.parse(code).map_err(|r| r.message)?;
    Ok(vec![("generator.insert".into(), json!({"generator": chosen.path.to_string_lossy(), "code": code}))])
}

#[cfg(test)]
#[path = "dialogs_generator_tests.rs"]
mod tests;
