//! Candidate and saved-card review through the shared physical-material validator.
use serde_json::{Value, json};
use solidcraft_display_units::Signed;
use solidcraft_engine::doc::physical_material::{Family, MaterialCard, Property, PropertyData, admit_card, schema_id};

use crate::dialogs::tool_body::{ToolBody, desktop_fields};
use crate::tool_form::{Content, Field, Report, render};
use crate::{SolveApp, ui_kit};
use solidcraft_ui_text::tr_by_id;

const MAX_BYTES: usize = 256 * 1024;
const KINDS: &[&str] = &[
    "density",
    "elasticity",
    "tensile_strength",
    "compressive_strength",
    "yield_strength",
    "shear_strength",
    "thermal_conductivity",
    "thermal_expansion",
    "specific_heat",
];

#[derive(Default)]
pub struct ReviewWindow {
    input: String,
    reviewed: Option<(MaterialCard, Value)>,
    error: Option<String>,
}

impl ReviewWindow {
    pub(crate) fn present(&mut self, app: &mut SolveApp, host: &mut impl ToolBody) {
        let mut changed = false;
        let mut review = false;
        host.show([
            Field::hint("manage", tr!("ui.material_review.scope")),
            Field::content(
                "sc_material_card_input",
                Content::Multiline {
                    label: tr!("ui.material_review.input"),
                    value: &mut self.input,
                    rows: 5,
                    limit: MAX_BYTES,
                    changed: &mut changed,
                },
            )
            .target("review:input"),
            Field::action("review_card", tr!("ui.material_review.review"), true, &mut review),
        ]);
        if changed {
            self.reviewed = None;
            self.error = None;
        }
        if review {
            self.review(app);
        }
        if let Some(error) = &self.error {
            host.show([Field::content("material_error", Content::Report(&[Report::Error(error.clone())]))]);
        }
        if let Some((card, report)) = &self.reviewed {
            host.show([Field::content("material_card", Content::Report(&card_report(card, report)))]);
        }
    }

    fn review(&mut self, app: &mut SolveApp) {
        self.reviewed = None;
        let result = (|| {
            if self.input.len() > MAX_BYTES {
                return Err(tr!("ui.material_review.limit").to_string());
            }
            let value: Value = serde_json::from_str(&self.input).map_err(|e| e.to_string())?;
            let report = app.run("material.properties.validate", json!({"card":value}))?;
            let card = admit_card(&value).map_err(|e| e.to_string())?;
            Ok((card, report))
        })();
        match result {
            Ok(reviewed) => {
                self.reviewed = Some(reviewed);
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }
}

/// Open only through ui.start; executing the validator never opens a window.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut window) = app.material_card_review.take() else { return };
    let viewport = crate::agent_chat::tool_space(app, crate::shell::content_rect(app, app.viewport.rect.unwrap_or_else(|| ctx.content_rect())));
    if !viewport.is_finite() || !viewport.is_positive() {
        app.material_card_review = Some(window);
        return;
    }
    let side = crate::frame::Side::Right;
    let (_, docked) = crate::shell::floating_editor_anchor(app, ctx);
    let title = tr!("ui.material_review.title");
    let moved = crate::frame::dock_offset(ctx, "material_card_review");
    let drag_bounds = crate::shell::tool_drag_rect(app, viewport);
    let anchor = crate::frame::offset_anchor(docked, moved, drag_bounds, side);
    let panel = ui_kit::Panel::new(
        title,
        egui::Id::unique("sc_material_card_review"),
        anchor,
        drag_bounds,
        side,
        ui_kit::Panel::feature_frame(ctx, app.ui.layout, side),
    )
    .width((solidcraft_theme::Tokens::get().form_card_width * 3.0).min((docked.x - drag_bounds.left()).max(crate::frame::DIALOG_MIN_W)));
    use crate::tool_form::host::{ToolActions, ToolHeader, ToolHost};
    let header = ToolHeader { icon: solidcraft_engine::find_command("material.properties.validate").map_or("", |c| c.icon), title };
    let host = ToolHost::new(panel, header, ToolActions::confirm(true), "material_card_review", moved, docked);
    let mut close = false;
    host.panel.window(ctx).show(ctx, |ui| {
        let (closed, action) = host.show(ui, None, |ui| {
            desktop_fields(ui, |body| window.present(app, body));
            ui_kit::ComputeStatus { text: None, busy: false, applying: false }
        });
        close = closed || matches!(action, ui_kit::Action::Ok | ui_kit::Action::Cancel);
    });
    if !close {
        app.material_card_review = Some(window);
    }
}

fn value(rows: &mut Vec<Report>, field: &str, value: Option<String>, unit: &str) {
    let value = value.unwrap_or_else(|| tr!("ui.material_review.unknown").to_string());
    rows.push(Report::line(field, format!("{field}: {value} {unit}")));
}

fn numbers(rows: &mut Vec<Report>, field: &str, values: &[f64], unit: &str) {
    value(rows, field, Some(values.iter().map(|v| format!("{:e}", Signed(*v))).collect::<Vec<_>>().join(", ")), unit);
}

/// Review a saved card inside the existing physical-material assignment panel.
/// Reading properties never changes the assigned density or the candidate reviewer.
pub(crate) fn show_saved_material(ui: &mut egui::Ui, doc: &solidcraft_engine::doc::Document, name: &str) {
    let mut rows = Vec::new();
    value(&mut rows, tr!("Density"), doc.material_density(name).map(|density| density.to_string()), "g/cm³");
    let Some(record) = doc.user_material(name).and_then(|material| material.physical_card.as_ref()) else {
        value(&mut rows, tr!("ui.material_review.properties"), None, "");
        render(ui, [Field::content("material_values", Content::Report(&rows))]);
        return;
    };
    render(ui, [Field::content("material_values", Content::Report(&rows))]);
    show_record(ui, record);
}

/// Read-only card preview shared by the saved-material panel and library picker.
pub(crate) fn show_record(ui: &mut egui::Ui, record: &solidcraft_engine::doc::physical_material::ValidatedCard) {
    show_card_section(ui, record.card());
}

/// A card's read-only review, checked again, in a closed Properties section.
pub(crate) fn show_card_section(ui: &mut egui::Ui, card: &MaterialCard) {
    let make_rows = || card_rows(card);
    render(ui, [Field::content("saved_physical_card", Content::ReportSection { label: tr!("ui.material_review.properties"), rows: &make_rows })]);
}

pub(crate) fn record_rows(record: &solidcraft_engine::doc::physical_material::ValidatedCard) -> Vec<Report> {
    card_rows(record.card())
}

fn card_rows(card: &MaterialCard) -> Vec<Report> {
    match card.validate() {
        Ok(report) => card_report(card, &json!({"validation":report})),
        Err(error) => vec![Report::Error(error.to_string())],
    }
}

fn card_report(card: &MaterialCard, report: &Value) -> Vec<Report> {
    let mut rows = vec![Report::line("designation", &card.designation)];
    // Schema identifiers are inert metadata, not translated source claims or assigned body axes.
    let family = serde_json::to_value(card.family).unwrap_or(Value::Null);
    value(&mut rows, "family", family.as_str().map(str::to_string), "");
    if let Some(description) = &card.description {
        rows.push(Report::line("description", format!("{}: {description}", tr!("ui.material_review.description"))));
    }
    for (names, key) in [(&card.designations, "designations"), (&card.similar_to, "similar_to")] {
        if !names.is_empty() {
            let label = format!("ui.material_review.{key}");
            rows.push(Report::line(key, format!("{}: {}", tr_by_id(&label), names.join(", "))));
        }
    }
    rows.push(Report::line("properties", tr!("ui.material_review.properties")));
    // Every value of a kind, repeats included. A schema 1 kind the card lacks shows as unknown.
    let labelled: Vec<(&Property, String)> = card.properties.iter().zip(card.labels()).collect();
    for &kind in KINDS {
        let mut given = labelled.iter().filter(|(p, _)| p.data.kind() == kind).peekable();
        if given.peek().is_none() {
            let label = format!("ui.material_review.{kind}");
            rows.push(Report::line(kind, format!("{}: {}", tr_by_id(&label), tr!("ui.material_review.unknown"))));
        }
        rows.extend(given.map(|(property, label)| property_section(card, property, label)));
    }
    // A later schema's kind shows only when the card gives it.
    let later = labelled.iter().filter(|(p, _)| !KINDS.contains(&p.data.kind()));
    rows.extend(later.map(|(property, label)| property_section(card, property, label)));
    if let Some(moduli) = report.get("validation").and_then(|v| v.get("isotropic_moduli")).filter(|v| v.is_object()) {
        rows.push(Report::line("derived", tr!("ui.material_review.derived")));
        for field in ["shear_pa", "bulk_pa"] {
            value(&mut rows, field, moduli.get(field).and_then(Value::as_f64).map(|v| format!("{:e}", Signed(v))), "Pa");
        }
    }
    rows.push(Report::Note("claims".into(), tr!("ui.material_review.claims").into()));
    rows
}

/// One property in its own section, titled with its kind and what tells its repeats apart, such
/// as "Tensile strength (z, typical)".
fn property_section(card: &MaterialCard, property: &Property, label: &str) -> Report {
    let id = format!("ui.material_review.{}", property.data.kind());
    let name = tr_by_id(&id);
    let qualifiers: Vec<&str> = label.split(':').skip(1).collect();
    let title = if qualifiers.is_empty() { name.to_string() } else { format!("{name} ({})", qualifiers.join(", ")) };
    let mut rows = Vec::new();
    data_rows(&mut rows, &property.data);
    if let Some(axes) = serde_json::to_value(&property.data)
        .ok()
        .and_then(|d| d.get("axes").or_else(|| d.get("model").and_then(|m| m.get("axes"))).and_then(Value::as_str).map(str::to_string))
    {
        let axes = if axes == "wood_lrt" { "wood_lrt (1=L, 2=R, 3=T)".to_string() } else { axes };
        value(&mut rows, "axes", Some(axes), "");
        rows.push(Report::line("axes", tr!("ui.material_review.axes")));
    }
    value(&mut rows, "basis", property.basis.map(|b| schema_id(&b)), "");
    rows.push(Report::line("conditions", tr!("ui.material_review.conditions")));
    let c = &property.conditions;
    value(&mut rows, "temperature_k", c.temperature_k.map(|v| v.to_string()), "K");
    if let Some(max) = c.temperature_max_k {
        value(&mut rows, "temperature_max_k", Some(max.to_string()), "K");
    }
    value(&mut rows, "state", c.state.clone(), "");
    if card.family == Family::Wood || c.moisture_dry_basis_kg_kg.is_some() {
        value(&mut rows, "moisture_dry_basis_kg_kg", c.moisture_dry_basis_kg_kg.map(|v| v.to_string()), tr!("ui.material_review.moisture_unit"));
    }
    if card.family == Family::Polymer || c.strain_rate_per_s.is_some() {
        value(&mut rows, "strain_rate_per_s", c.strain_rate_per_s.map(|v| v.to_string()), "s⁻¹");
    }
    if let Some(direction) = c.direction {
        value(&mut rows, "direction", Some(schema_id(&direction)), "");
    }
    if let Some(method) = &c.method {
        value(&mut rows, "method", Some(method.clone()), "");
    }
    if let Some(form) = c.product_form {
        value(&mut rows, "product_form", Some(schema_id(&form)), "");
    }
    if c.thickness_min_m.is_some() || c.thickness_max_m.is_some() {
        value(&mut rows, "thickness_min_m", c.thickness_min_m.map(|v| v.to_string()), "m");
        value(&mut rows, "thickness_max_m", c.thickness_max_m.map(|v| v.to_string()), "m");
    }
    if c.diameter_min_m.is_some() || c.diameter_max_m.is_some() {
        value(&mut rows, "diameter_min_m", c.diameter_min_m.map(|v| v.to_string()), "m");
        value(&mut rows, "diameter_max_m", c.diameter_max_m.map(|v| v.to_string()), "m");
    }
    if c.area_min_m2.is_some() || c.area_max_m2.is_some() {
        value(&mut rows, "area_min_m2", c.area_min_m2.map(|v| v.to_string()), "m²");
        value(&mut rows, "area_max_m2", c.area_max_m2.map(|v| v.to_string()), "m²");
    }
    if let Some(class) = &c.casting_class {
        value(&mut rows, "casting_class", Some(class.clone()), "");
    }
    if let Some(location) = c.casting_location {
        value(&mut rows, "casting_location", Some(schema_id(&location)), "");
    }
    rows.push(Report::line("source", tr!("ui.material_review.source")));
    if let Some(source) = card.sources.iter().find(|s| s.id == property.source_id) {
        rows.push(Report::line("source_title", &source.title));
        value(&mut rows, "source_id", Some(source.id.clone()), "");
        value(&mut rows, "kind", serde_json::to_value(source.kind).ok().and_then(|v| v.as_str().map(str::to_string)), "");
        value(&mut rows, "license", source.license.clone(), "");
        value(&mut rows, "reference", source.reference.clone(), "");
    }
    Report::Section { id: label.to_string(), label: title, expanded: true, rows }
}

fn data_rows(rows: &mut Vec<Report>, data: &PropertyData) {
    match data {
        PropertyData::Density { kg_m3 } => numbers(rows, "density", &[*kg_m3], "kg/m³"),
        PropertyData::Elasticity { model } => match model {
            solidcraft_engine::doc::physical_material::Elasticity::Isotropic { young_modulus_pa, poisson_ratio } => {
                numbers(rows, "E", &[*young_modulus_pa], "Pa");
                numbers(rows, "ν", &[*poisson_ratio], "");
            }
            solidcraft_engine::doc::physical_material::Elasticity::Orthotropic { young_moduli_pa, shear_moduli_pa, poisson_ratios, .. } => {
                numbers(rows, "E1, E2, E3", young_moduli_pa, "Pa");
                numbers(rows, "G12, G23, G31", shear_moduli_pa, "Pa");
                numbers(rows, "ν12, ν23, ν31", poisson_ratios, "");
            }
        },
        PropertyData::TensileStrength { pa } | PropertyData::CompressiveStrength { pa } | PropertyData::YieldStrength { pa } => {
            numbers(rows, "σ", &[*pa], "Pa");
        }
        PropertyData::ShearStrength { pa } => numbers(rows, "τ", &[*pa], "Pa"),
        PropertyData::ThermalConductivity { w_m_k, .. } => numbers(rows, "k1, k2, k3", w_m_k, "W/(m·K)"),
        PropertyData::ThermalExpansion { per_k, .. } => numbers(rows, "α1, α2, α3", per_k, "K⁻¹"),
        PropertyData::SpecificHeat { j_kg_k } => numbers(rows, "c", &[*j_kg_k], "J/(kg·K)"),
        PropertyData::ElongationBreak { ratio } => numbers(rows, "A", &[*ratio], "1"),
        PropertyData::ProofStress { pa } | PropertyData::FlexuralStrength { pa } | PropertyData::CompressiveYieldStrength { pa } => {
            numbers(rows, "σ", &[*pa], "Pa");
        }
        PropertyData::FlexuralModulus { pa } | PropertyData::TensileModulus { pa } | PropertyData::CompressionModulus { pa } => {
            numbers(rows, "E", &[*pa], "Pa");
        }
        PropertyData::ShearModulus { pa } => numbers(rows, "G", &[*pa], "Pa"),
        PropertyData::SecondaryModulus { pa } | PropertyData::SecondaryCompressionModulus { pa } => numbers(rows, "E", &[*pa], "Pa"),
        PropertyData::ReductionOfArea { ratio } => numbers(rows, "Z", &[*ratio], "1"),
        PropertyData::PoissonRatio { ratio } => numbers(rows, "ν", &[*ratio], ""),
        PropertyData::BearingUltimateStrength { pa, edge_distance_ratio } | PropertyData::BearingYieldStrength { pa, edge_distance_ratio } => {
            numbers(rows, "σ", &[*pa], "Pa");
            value(rows, "e/D", Some(edge_distance_ratio.to_string()), "");
        }
        PropertyData::Hardness { scale, value: number } => value(rows, &schema_id(scale), Some(number.to_string()), ""),
        PropertyData::HeatDeflection { k, load_pa } => {
            numbers(rows, "T", &[*k], "K");
            value(rows, "load_pa", load_pa.map(|load| format!("{:e}", Signed(load))), "Pa");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::Harness;
    use std::sync::Arc;

    fn candidate() -> Value {
        json!({"schema_version":1,"designation":"Original synthetic candidate","family":"wood",
            "sources":[{"id":"example","title":"Original illustrative <b>source</b>","kind":"illustrative",
                "license":"Unverified licence claim","reference":"https://invalid.example/not-fetched"}],
            "properties":[{"source_id":"example","data":{"kind":"elasticity","model":{
                "symmetry":"isotropic","young_modulus_pa":12e9,"poisson_ratio":0.25}},
                "conditions":{"temperature_k":293.15,"moisture_dry_basis_kg_kg":0.,"state":"synthetic specimen"}}]})
    }

    #[test]
    fn clicked_candidate_review_and_close_preserve_design_history_and_unknowns() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        h.app.run("edit.undo", json!({})).unwrap();
        let doc = h.app.session.doc.clone();
        let before = (
            h.app.session.revision,
            h.app.session.model.is_stale(),
            h.app.session.undo.len(),
            h.app.session.redo.len(),
            h.app.session.selection.clone(),
        );
        h.step(&json!({"start":"material.properties.validate"})).unwrap();
        h.app.material_card_review.as_mut().unwrap().input = candidate().to_string();
        h.frames(2);
        h.step(&json!({"widget":"Review card"})).unwrap();
        let (card, report) = h.app.material_card_review.as_ref().unwrap().reviewed.as_ref().unwrap();
        assert_eq!(card.designation, "Original synthetic candidate");
        assert_eq!(card.properties.len(), 1, "missing values were not filled with zeros");
        assert_eq!(card.sources[0].title, "Original illustrative <b>source</b>");
        assert_eq!(card.properties[0].conditions.moisture_dry_basis_kg_kg, Some(0.));
        assert_eq!(report["validation"]["isotropic_moduli"], json!({"shear_pa":4.8e9,"bulk_pa":8e9}));
        assert_eq!(report["validation"]["source_review_required"], json!(["example"]));
        assert!(h.widget("Original synthetic candidate").is_some());
        assert!(h.widget("Density: Unknown").is_some());
        assert!(h.widget("E: 1.2e10 Pa").is_some());
        h.ctx.memory_mut(|m| m.request_focus(egui::Id::unique("sc_material_card_input")));
        h.step(&json!({"text":" "})).unwrap();
        assert!(h.app.material_card_review.as_ref().unwrap().reviewed.is_none(), "editing invalidates the old report");
        h.step(&json!({"click":{"handle":"dialog:close"}})).unwrap();
        assert!(h.app.material_card_review.is_none());
        assert!(Arc::ptr_eq(&doc, &h.app.session.doc));
        assert_eq!(
            before,
            (
                h.app.session.revision,
                h.app.session.model.is_stale(),
                h.app.session.undo.len(),
                h.app.session.redo.len(),
                h.app.session.selection.clone()
            )
        );
    }

    #[test]
    fn invalid_and_oversized_candidates_never_keep_a_previous_review() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        let doc = app.session.doc.clone();
        let mut window = ReviewWindow { input: candidate().to_string(), ..Default::default() };
        window.review(&mut app);
        assert!(window.reviewed.is_some());
        for input in ["[".into(), "{\"schema_version\":2}".into(), "é".repeat(MAX_BYTES / 2 + 1)] {
            window.input = input;
            window.review(&mut app);
            assert!(window.reviewed.is_none());
            assert!(window.error.is_some());
        }
        assert!(window.error.as_deref().unwrap().contains("256 KiB"));
        assert!(Arc::ptr_eq(&doc, &app.session.doc));
        assert!(app.session.undo.is_empty() && app.session.redo.is_empty());
        assert!(!app.session.is_dirty());
    }

    #[test]
    fn every_property_variant_renders_its_declared_si_unit_and_inert_source() {
        let fixtures = [
            (json!({"kind":"density","kg_m3":600.}), "kg/m³"),
            (
                json!({"kind":"elasticity","model":{"symmetry":"orthotropic","axes":"wood_lrt",
                "young_moduli_pa":[12e9,3e9,1e9],"shear_moduli_pa":[2e9,1e9,0.5e9],"poisson_ratios":[0.,0.,0.]}}),
                "Pa",
            ),
            (json!({"kind":"tensile_strength","pa":1e8}), "Pa"),
            (json!({"kind":"compressive_strength","pa":1e8}), "Pa"),
            (json!({"kind":"yield_strength","pa":1e8}), "Pa"),
            (json!({"kind":"shear_strength","pa":1e8}), "Pa"),
            (json!({"kind":"thermal_conductivity","w_m_k":[1.,2.,3.],"axes":"material123"}), "W/(m·K)"),
            (json!({"kind":"thermal_expansion","per_k":[-1e-6,0.,2e-6],"axes":"material123"}), "K⁻¹"),
            (json!({"kind":"specific_heat","j_kg_k":500.}), "J/(kg·K)"),
        ];
        for (data, unit) in fixtures {
            let mut h = Harness::new();
            h.app.start("material.properties.validate");
            let mut card = candidate();
            card["properties"][0]["data"] = data;
            h.app.material_card_review.as_mut().unwrap().input = card.to_string();
            h.frames(2);
            h.step(&json!({"widget":"Review card"})).unwrap();
            assert!(h.app.material_card_review.as_ref().unwrap().error.is_none(), "{card}");
            assert!(
                h.output
                    .accesskit_update
                    .iter()
                    .flat_map(|tree| &tree.nodes)
                    .any(|(_, node)| node.label().or_else(|| node.value()).is_some_and(|label| label.ends_with(unit))),
                "expected {unit} for {card}"
            );
            assert!(h.widget("Original illustrative <b>source</b>").is_some(), "source is displayed as literal text");
            if card["properties"][0]["data"]["kind"] == "thermal_expansion" {
                // The number's sign and its exponent's are minus signs, and zero has none (#40332).
                assert!(h.widget("α1, α2, α3: −1e−6, 0e0, 2e−6 K⁻¹").is_some());
            }
        }
    }

    #[test]
    fn executing_json_validation_does_not_open_the_inspector() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        app.run("material.properties.validate", json!({"card":candidate()})).unwrap();
        assert!(app.material_card_review.is_none());
    }

    #[test]
    fn reviewer_messages_exist_in_every_locale() {
        let keys = [
            "title",
            "scope",
            "input",
            "review",
            "limit",
            "unknown",
            "properties",
            "conditions",
            "source",
            "axes",
            "derived",
            "claims",
            "moisture_unit",
        ];
        for catalog in crate::i18n::LOCALES.iter().filter(|c| c.id != "en-GB") {
            let path = std::path::Path::new(env!("OUT_DIR")).join("locales").join(format!("{}.json", catalog.id));
            let messages: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
            for key in keys.into_iter().chain(KINDS.iter().copied()) {
                let key = format!("ui.material_review.{key}");
                assert!(messages.get(&key).and_then(Value::as_str).is_some_and(|s| !s.is_empty()), "{}: {key}", catalog.id);
            }
        }
    }
}
