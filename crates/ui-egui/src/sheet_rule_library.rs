//! The Sheet Metal Rules manager's standard library and rule packs (#18304). Picking a material
//! and a gauge fills the open manager with the gauge's thickness and the material, and keeps the
//! rule's own working radius (the tooling's). The K-factor is the bend model's estimate for the
//! bend method picked at that R/T, labelled as an estimate, unless a pack gives a measured one,
//! and a radius under the material's published minimum is pointed out. As with a personal rule,
//! nothing changes in the design until the manager's OK.
//! A rule pack (a JSON or CSV file of rules, `docs/formats/sheet-rule-packs.md`) is imported
//! from a local file into the personal rules, and the personal rules export as one.

use solidcraft_engine::doc::Document;
use solidcraft_engine::doc::expr;
use solidcraft_engine::doc::sheet_library::{self as library, BendMethod, PackRule, RulePack};
use solidcraft_ui_text::tr_by_id;

use crate::SolveApp;
use crate::dialogs::tool_body::render;
use crate::dialogs::{Dialog, Kind};
use crate::dialogs_sheet::{RULE_FIELDS, Sm, design_rules};
use crate::tool_form::{Content, Control, Field};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Request {
    Import,
    Export,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct PanelState {
    /// The material picked: its name, or empty for none.
    material: String,
    /// Which sizes the thickness menu lists: gauges (0) or metric thicknesses (1); until picked,
    /// the design's units decide.
    series: Option<usize>,
    /// The gauge picked of it (its library rule's name), or empty.
    picked: String,
    /// The bend method the K-factor estimate is for (index into `BendMethod::ALL`).
    method: usize,
    /// What the last pick estimated or found: the K-factor estimate, a radius under the minimum.
    notes: Vec<(String, bool)>,
    request: Option<Request>,
}

const METHOD_KEYS: [&str; 3] = ["sheet.library.method_air", "sheet.library.method_bottoming", "sheet.library.method_coining"];

/// A gauge as its row in the menu reads: the gauge, whose chart it is, and its thickness.
fn gauge_label(r: &PackRule) -> String {
    let label = r.gauge_label();
    if label == r.rule.thickness { label } else { format!("{label}  {}", r.rule.thickness) }
}

const SERIES_KEYS: [&str; 2] = ["sheet.library.series_gauge", "sheet.library.series_metric"];

/// A row of the metric series (`1.5 mm`), not of a gauge chart.
fn is_metric(r: &PackRule) -> bool {
    r.gauge.ends_with(" mm")
}

/// The built-in pack is immutable. Keep references grouped by material and series so an
/// open rule manager does not rescan or copy the pack each frame.
struct MaterialSeries {
    name: &'static str,
    gauges: [Vec<&'static PackRule>; 2],
}

fn materials() -> &'static [MaterialSeries] {
    static MATERIALS: std::sync::OnceLock<Vec<MaterialSeries>> = std::sync::OnceLock::new();
    MATERIALS.get_or_init(|| {
        library::standard_materials()
            .into_iter()
            .map(|name| {
                let mut gauges = [Vec::new(), Vec::new()];
                for rule in library::standard_gauges(name) {
                    gauges[usize::from(is_metric(rule))].push(rule);
                }
                MaterialSeries { name, gauges }
            })
            .collect()
    })
}

fn slot<'a>(values: &'a mut [String], key: &str) -> Option<&'a mut String> {
    RULE_FIELDS.iter().position(|(k, _)| *k == key).and_then(|index| values.get_mut(index))
}

/// The manager's bend radius (mm) for a sheet `thickness` mm thick, worked out as the rule
/// would: `Thickness` in it is that thickness.
pub(crate) fn radius_mm(values: &[String], doc: &Document, thickness: f64) -> Option<f64> {
    let text = RULE_FIELDS.iter().position(|(k, _)| *k == "bend_radius").and_then(|index| values.get(index))?;
    let (vals, _) = doc.param_values();
    let unit = expr::length_unit_or_mm(&doc.units);
    let text = if expr::is_bare_number(text.trim()) { format!("{} {unit}", text.trim()) } else { text.clone() };
    let look = |n: &str| {
        if n == "Thickness" {
            Ok(expr::Value::length(thickness))
        } else {
            vals.get(n).copied().ok_or_else(|| solidcraft_engine::doc::DocError::Expr(format!("unknown parameter `{n}`")))
        }
    };
    expr::eval_with(&text, &look).and_then(|v| v.to_kind(expr::Kind::Length)).ok()
}

/// Fill the manager with a library pick: the gauge's thickness and the material, under the
/// pick's name (`Aluminium 5052-H32, 14 ga`): the design's rule of that name when it has one,
/// else a new rule, as a personal rule is recalled. The working radius, reliefs, gaps and angle
/// display stay as the manager shows them; a pack's own radius and K-factor are taken. Returns
/// the notes the section shows.
fn fill(sm: &mut Sm, entry: &PackRule, doc: &Document, method: BendMethod) -> Vec<(String, bool)> {
    let Sm::Rules { pick, name, values, unfold, material, active, loaded, .. } = sm else { return Vec::new() };
    // The pick gives a new thickness and its K-factor. A 90° bend deduction or allowance was the
    // chart's value for the old thickness, so the rule unfolds from its K-factor again (#6794).
    *unfold = crate::dialogs_sheet::unfold_index("k_factor");
    // The 90° value was for the old thickness too: cleared, so a later switch to Bend Deduction
    // or Bend Allowance starts from the pick's K-factor.
    if let Some(value) = slot(values, "unfold_value") {
        value.clear();
    }
    if let Some(thickness) = slot(values, "thickness") {
        *thickness = crate::length_input::stored(doc, &entry.rule.thickness);
    }
    if entry.given.bend_radius
        && let Some(radius) = slot(values, "bend_radius")
    {
        *radius = crate::length_input::stored(doc, &entry.rule.bend_radius);
    }
    let notes = estimate(values, entry, doc, method);
    material.clone_from(&entry.rule.material);
    let rules = design_rules(doc);
    *pick = rules.iter().position(|r| r.name == entry.rule.name).unwrap_or(rules.len());
    name.clone_from(&entry.rule.name);
    *active = doc.sheet_rule(None).name == entry.rule.name || *pick >= rules.len();
    // The manager loads a rule's values only when its Rule box changes: these are now its own.
    *loaded = Some(*pick);
    notes
}

/// The K-factor for a pick: the pack's own, else the bend model's estimate for `method` at the
/// manager's R/T, set in the manager. Returns what to say about it, and about a radius under the
/// material's published minimum.
fn estimate(values: &mut [String], entry: &PackRule, doc: &Document, method: BendMethod) -> Vec<(String, bool)> {
    let mut notes = Vec::new();
    let no_parameters = std::collections::BTreeMap::new();
    let Ok(thickness) = doc.rule_values(&no_parameters, &entry.rule).map(|v| v.thickness) else { return notes };
    let radius = radius_mm(values, doc, thickness);
    if entry.given.k_factor {
        if let Some(k) = slot(values, "k_factor") {
            k.clone_from(&entry.rule.k_factor);
        }
    } else if let (Some(hardness), Some(r)) = (entry.hardness, radius) {
        let k = library::k_factor_estimate(method, hardness, r / thickness);
        if let Some(slot) = slot(values, "k_factor") {
            *slot = format!("{k:.2}");
        }
        notes.push((
            tr!(
                "sheet.library.k_estimate",
                k = &format!("{k:.2}"),
                method = tr_by_id(METHOD_KEYS.get(method_index(method)).copied().unwrap_or("")),
                ratio = &format!("{:.2}", r / thickness)
            ),
            false,
        ));
    }
    if let (Some(min), Some(r)) = (entry.min_bend_radius_mm(thickness), radius)
        && r < min - 1e-9
    {
        let min = format!("{min:.2} mm");
        notes.push((tr!("sheet.library.under_minimum", material = &entry.rule.material, min = &min), true));
    }
    notes
}

fn method_index(method: BendMethod) -> usize {
    BendMethod::ALL.iter().position(|m| *m == method).unwrap_or(0)
}

/// One section above the Sheet Metal Rules manager's fields.
pub(crate) fn rows(host: &mut impl crate::dialogs::tool_body::ToolBody, d: &mut Dialog, doc: &Document, can_export: bool) {
    let Kind::Sheet(sm @ Sm::Rules { .. }) = &mut d.kind else { return };
    if host.expanded("sheet_rule_library", "sheet.library.title", false) {
        let state = d.standard_sheet_rules.get_or_insert_with(Default::default);
        render(host, [Field::hint("sheet_library_scope", tr!("sheet.library.scope"))]);
        let materials = materials();
        let display = if state.material.is_empty() { tr!("sheet.library.select_material") } else { &state.material };
        let chosen = crate::tool_form::presets::pick(
            host,
            "sheet_library_material",
            "sheet.library.material",
            display,
            materials.iter().position(|material| material.name == state.material),
            materials.len(),
            |index| materials.get(index).map(|material| material.name.into()),
        );
        if let Some(material) = chosen.and_then(|index| materials.get(index)).map(|material| material.name) {
            // A new material clears the pick and never keeps a gauge with another thickness:
            // only picking a thickness sets one.
            if material != state.material {
                state.picked.clear();
                state.notes.clear();
            }
            state.material = material.to_owned();
        }
        if !state.material.is_empty() {
            // Gauges or metric thicknesses: an inch design, or one set to ASME, lists gauges first.
            let inches = doc.first_choice() == solidcraft_engine::doc::design_standard::FirstChoice::Inch;
            let series = state.series.unwrap_or(if inches { 0 } else { 1 });
            let names = SERIES_KEYS.map(tr_by_id);
            let chosen_series = crate::tool_form::presets::pick(
                host,
                "sheet_library_series",
                "sheet.library.series",
                names.get(series).copied().unwrap_or_default(),
                Some(series),
                names.len(),
                |index| names.get(index).map(|name| (*name).into()),
            );
            if let Some(index) = chosen_series {
                state.series = Some(index);
            }
            let series = state.series.unwrap_or(series);
            let gauges = materials
                .iter()
                .find(|material| material.name == state.material)
                .and_then(|material| material.gauges.get(series))
                .map(Vec::as_slice)
                .unwrap_or_default();
            // The closed field shows only the gauge; the open list also formats its thickness.
            let active = gauges.iter().position(|r| r.rule.name == state.picked);
            let display = active.and_then(|index| gauges.get(index)).map_or(tr!("sheet.library.select_gauge"), |r| r.gauge.as_str());
            let chosen =
                crate::tool_form::presets::pick(host, "sheet_library_gauge", "sheet.library.gauge", display, active, gauges.len(), |index| {
                    gauges.get(index).map(|rule| gauge_label(rule).into())
                });
            let method = BendMethod::ALL.get(state.method).copied().unwrap_or_default();
            if let Some(entry) = chosen.and_then(|index| gauges.get(index)) {
                state.picked.clone_from(&entry.rule.name);
                state.notes = fill(sm, entry, doc, method);
            }
            let methods = METHOD_KEYS.map(tr_by_id);
            let chosen = crate::tool_form::presets::pick(
                host,
                "sheet_library_method",
                "sheet.library.method",
                methods.get(state.method).copied().unwrap_or_default(),
                Some(state.method),
                methods.len(),
                |index| methods.get(index).map(|name| (*name).into()),
            );
            if let Some(index) = chosen {
                state.method = index;
                // A method picked after the thickness estimates the K-factor again.
                if let (Some(entry), Sm::Rules { values, .. }) = (gauges.iter().find(|r| r.rule.name == state.picked), &mut *sm) {
                    state.notes = estimate(values, entry, doc, BendMethod::ALL.get(index).copied().unwrap_or_default());
                }
            }
            for (index, (note, warning)) in state.notes.iter().enumerate() {
                let key = format!("sheet_library_note_{index}");
                let target = format!("dialog:report:{key}");
                let field = if *warning { Field::content(&key, Content::Error(note)) } else { Field::hint(&key, note) };
                render(host, [field.target(&target)]);
            }
        }
        let (mut import, mut export) = (false, false);
        render(
            host,
            [
                Field::control(
                    "pack_files",
                    Control::Actions {
                        buttons: vec![
                            ("dialog:sheet.library:import", tr!("sheet.library.import"), true, &mut import),
                            ("dialog:sheet.library:export", tr!("sheet.library.export"), can_export, &mut export),
                        ],
                    },
                ),
                Field::hint("sheet_library_pack_scope", tr!("sheet.library.pack_scope")),
            ],
        );
        if import {
            state.request = Some(Request::Import);
        } else if export {
            state.request = Some(Request::Export);
        }
    }
}

/// The import or export a button of [`rows`] asked for, run once the dialog has drawn: it asks
/// for a local file and reports in the status line.
pub(crate) fn run_request(app: &mut SolveApp, d: &mut Dialog) {
    let Some(request) = d.standard_sheet_rules.as_mut().and_then(|state| state.request.take()) else { return };
    match request {
        Request::Import => app.pick_file(tr!("sheet.library.pack_kind"), &["json", "csv"], |app, path| {
            if let Some(path) = path {
                let (message, error) = import(app, &path);
                app.set_status(message, error);
            }
        }),
        Request::Export => app.pick_save("sheet-rules.json", &["json", "csv"], |app, path| {
            if let Some(path) = path {
                let (message, error) = export(app, &path);
                app.set_status(message, error);
            }
        }),
    }
}

/// Names the rules' values that add a number without a unit (`Thickness + 0.02`), which gives
/// another size in a design with another unit; None when there are none.
fn without_a_unit(rules: &[PackRule]) -> Option<String> {
    let found: Vec<String> =
        rules.iter().flat_map(|row| row.lengths_without_a_unit().into_iter().map(|key| format!("{} ({key})", row.rule.name))).collect();
    (!found.is_empty()).then(|| tr!("sheet.library.number_without_unit", values = &found.join(", ")))
}

fn import(app: &mut SolveApp, path: &str) -> (String, bool) {
    let bytes = match solidcraft_engine::io::vfs::read(path, library::MAX_PACK_BYTES) {
        Ok(bytes) => bytes,
        Err(e) => return (format!("{}: {e}", tr!("sheet.library.import_failed")), true),
    };
    let read = match library::read(&bytes) {
        Ok(read) => read,
        Err(e) => return (format!("{}: {e}", tr!("sheet.library.import_failed")), true),
    };
    let rules: Vec<_> = read.pack.rules.iter().map(|r| r.rule.clone()).collect();
    let (added, left_out) = app.preferences.personal_sheet_rules.import(&rules);
    let mut message = tr!("sheet.library.imported", count = &added.to_string());
    if !left_out.is_empty() {
        message.push(' ');
        message.push_str(&tr!("sheet.library.left_out", names = &left_out.join(", ")));
    }
    if !read.skipped.is_empty() {
        message.push(' ');
        message.push_str(&tr!("sheet.library.skipped", fields = &read.skipped.join(", ")));
    }
    if let Some(note) = without_a_unit(&read.pack.rules) {
        message.push(' ');
        message.push_str(&note);
    }
    (message, false)
}

fn export(app: &mut SolveApp, path: &str) -> (String, bool) {
    let (rules, left_out) = app.preferences.personal_sheet_rules.sheet_rules();
    // A rule that unfolds from a 90° value keeps its `unfold_method` and `unfold_value` (with the
    // K-factor it works out to). One whose value reads a design's parameters cannot be worked out
    // outside that design: left out and named.
    let mut needs_design = Vec::new();
    let rows: Vec<PackRule> = rules
        .into_iter()
        .filter_map(|rule| {
            let name = rule.name.clone();
            let row = PackRule::of(rule);
            if row.is_none() {
                needs_design.push(name);
            }
            row
        })
        .collect();
    let mut notes = Vec::new();
    if !left_out.is_empty() {
        notes.push(tr!("sheet.library.export_newer", names = &left_out.join(", ")));
    }
    if !needs_design.is_empty() {
        notes.push(tr!("sheet.library.export_needs_design", names = &needs_design.join(", ")));
    }
    let count = rows.len();
    if count == 0 {
        // No personal rule this version can write as a pack row.
        return (notes.join(" "), true);
    }
    // A personal rule saved before its numbers got their unit (#39398).
    notes.extend(without_a_unit(&rows));
    let pack = RulePack { rules: rows, ..RulePack::default() };
    let text = if path.to_lowercase().ends_with(".csv") { library::write_csv(&pack) } else { library::write_json(&pack) };
    match solidcraft_engine::io::vfs::write(path, text.as_bytes()) {
        Ok(()) => {
            let mut message = tr!("sheet.library.exported", count = &count.to_string());
            for note in &notes {
                message.push(' ');
                message.push_str(note);
            }
            (message, false)
        }
        Err(e) => (format!("{}: {e}", tr!("sheet.library.export_failed")), true),
    }
}

#[cfg(test)]
#[path = "sheet_rule_library_tests.rs"]
mod tests;
