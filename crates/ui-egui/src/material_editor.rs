//! Design-owned physical materials, edited inside the existing assignment panel.
//! Drafts never mutate the document; Save is one ordinary material command.
use cad_geom::surface_sample::Sample;
use serde_json::{Value, json};
use solidcraft_engine::doc::physical_material::{
    Conditions, Elasticity, Family, MaterialAxes, MaterialCard, Property, PropertyData, Source, SourceKind,
};
use solidcraft_engine::doc::{Document, UserMaterial, appearance::Look};

use crate::dialogs::tool_body::desktop_fields;
use crate::dialogs_appearance::{LookValues, hex, look_value_rows};
use crate::tool_form::{Accessory, CatalogItem, Content, Field, Report, render};
use crate::{SolveApp, ui_kit};
use solidcraft_ui_intent::form::CardDelete;
use solidcraft_ui_text::tr_by_id;

const KINDS: [&str; 9] = [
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
const FAMILIES: [Family; 5] = [Family::Other, Family::Metal, Family::Polymer, Family::Wood, Family::Glass];
const SOURCE_KINDS: [SourceKind; 4] = [SourceKind::UserSupplied, SourceKind::Measurement, SourceKind::PublicReference, SourceKind::Illustrative];

/// The colour a look starts with: the one bodies show without a look.
const FIRST_COLOR: [u8; 3] = [176, 186, 198];

#[derive(Clone, Debug, Default)]
pub struct Editor {
    pub(crate) draft: Option<Draft>,
    error: Option<String>,
    /// The design revision and the command Save was refused with (none when the draft did not
    /// validate): `error` stays only while the draft would run it again on the same design.
    refused: Option<(u64, Option<(&'static str, Value)>)>,
    note: Option<String>,
    chosen_material: Option<String>,
    observed_index: Option<usize>,
    mixed_materials: bool,
}

impl Editor {
    /// Follow the targets until the user deliberately chooses a material. Keep a
    /// choice by name: inserting, renaming or deleting a library row must not
    /// silently turn it into another material at the same ordinal.
    pub(crate) fn sync_selection(&mut self, doc: &Document, bodies: &[String], index: &mut usize) {
        if self.editing() {
            return;
        }
        let names = doc.material_names();
        if self.observed_index.is_some_and(|previous| previous != *index) {
            self.chosen_material = names.get(*index).cloned();
        }
        let materials: Vec<_> = bodies
            .iter()
            .map(|body| {
                let assigned = doc.resolved_body_material(body).unwrap_or(solidcraft_engine::doc::DEFAULT_MATERIAL);
                doc.material_name(assigned).filter(|name| doc.material_density(name).is_some())
            })
            .collect();
        self.mixed_materials = materials.first().is_some_and(|first| materials.iter().any(|material| material != first));
        let common = materials.first().and_then(Option::as_ref).filter(|first| materials.iter().all(|material| material.as_ref() == Some(*first)));
        let selected = self.chosen_material.as_ref().or(common);
        *index = selected.and_then(|name| names.iter().position(|candidate| candidate == name)).unwrap_or(usize::MAX);
        self.observed_index = Some(*index);
    }

    pub fn editing(&self) -> bool {
        self.draft.is_some()
    }

    #[cfg(test)]
    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Show why Save was refused, for as long as the draft would run the same command on the
    /// same design.
    fn refuse(&mut self, error: String, revision: u64, doc: &Document) {
        self.refused = Some((revision, self.draft.as_ref().and_then(|d| d.command(doc).ok().flatten())));
        self.error = Some(error);
    }

    pub(crate) fn begin(&mut self, doc: &Document, source: Option<&str>, duplicate: bool) {
        self.draft = Some(Draft::new(doc, source, duplicate));
        self.error = None;
        self.refused = None;
        self.note = None;
    }

    pub(crate) fn save(&mut self, app: &mut SolveApp, index: &mut usize) -> Result<(), String> {
        let draft = self.draft.as_ref().ok_or_else(|| tr!("material.editor.no_draft").to_string())?;
        let name = draft.name.trim().to_string();
        if let Some((command, params)) = draft.command(&app.session.doc)? {
            app.run(command, params)?;
        }
        *index = app.session.doc.material_names().iter().position(|n| n == &name).unwrap_or(*index);
        self.chosen_material = Some(name);
        self.observed_index = Some(*index);
        self.draft = None;
        self.error = None;
        self.refused = None;
        self.note = Some(tr!("material.editor.saved").to_string());
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Draft {
    original: Option<UserMaterial>,
    /// The look the draft began with: the edited material's, or a copy of the duplicated one's.
    first_look: Option<Look>,
    first_sample: Option<Box<Sample>>,
    sample_enabled: bool,
    sample_text: String,
    sample: Option<Box<Sample>>,
    /// Whether the material has a look of its own, which its bodies show.
    pub(crate) look_enabled: bool,
    pub(crate) look: LookValues,
    pub(crate) name: String,
    pub(crate) density: String,
    pub(crate) card_enabled: bool,
    pub(crate) card: CardDraft,
}

impl Draft {
    fn new(doc: &Document, source: Option<&str>, duplicate: bool) -> Self {
        let user = source.and_then(|name| doc.user_material(name)).cloned();
        let original = (!duplicate).then(|| user.clone()).flatten();
        let name = match source {
            Some(name) if duplicate => tr!("material.editor.copy_name", name = name),
            Some(name) => name.to_string(),
            None => String::new(),
        };
        let first_look = source.and_then(|name| doc.material_look(name));
        let sample = source.and_then(|name| doc.surface_samples.get(name)).cloned().map(Box::new);
        let saved = user.as_ref().and_then(|m| m.physical_card.as_ref()).map(|card| card.card());
        Self {
            original,
            look_enabled: first_look.is_some(),
            look: first_look.as_ref().map_or_else(|| LookValues::new(FIRST_COLOR, 1.0, None), |l| LookValues::new(l.color, l.opacity, l.pbr)),
            first_look,
            first_sample: sample.clone(),
            sample_enabled: sample.is_some(),
            sample_text: sample.as_ref().and_then(|v| serde_json::to_string(v).ok()).unwrap_or_default(),
            sample,
            density: source.and_then(|name| doc.material_density(name)).map(|n| n.to_string()).unwrap_or_default(),
            card_enabled: saved.is_some(),
            card: saved.map(CardDraft::from_card).unwrap_or_else(|| CardDraft::empty(&name)),
            name,
        }
    }

    /// Whether the look is not the one the draft began with.
    fn look_changed(&self) -> bool {
        let now = self.look_enabled.then_some((self.look.color, self.look.opacity, self.look.pbr));
        now != self.first_look.as_ref().map(|l| (l.color, l.opacity, l.pbr))
    }

    fn add_look(&self, params: &mut Value) {
        if self.look_enabled {
            params["color"] = json!(self.look.color);
            params["opacity"] = json!(self.look.opacity);
            if let Some(pbr) = self.look.pbr {
                params["pbr"] = json!(pbr);
            }
        } else {
            params["color"] = Value::Null;
        }
    }

    /// Omit unchanged fields on edit: a look that wasn't changed keeps its name and its library
    /// receipt.
    pub(crate) fn command(&self, doc: &Document) -> Result<Option<(&'static str, Value)>, String> {
        let name = self.name.trim();
        if name.is_empty() || name.chars().count() > 128 {
            return Err(tr!("material.editor.name_required").to_string());
        }
        let density = number(&self.density, "density_g_cm3")?;
        if !solidcraft_engine::doc::valid_density(density) {
            return Err(tr!("material.editor.density_range").to_string());
        }
        let card = if self.card_enabled { Some(self.card.build()?) } else { None };
        let sample =
            if self.sample_enabled { Some(self.sample.as_deref().ok_or_else(|| tr!("material.editor.sample_invalid").to_string())?) } else { None };
        if let Some(original) = &self.original {
            if doc.user_material(&original.name) != Some(original) || doc.surface_samples.get(&original.name) != self.first_sample.as_deref() {
                return Err(tr!("material.editor.stale").to_string());
            }
            let mut params = json!({"material": original.name});
            if sample != self.first_sample.as_deref() {
                params["surface_sample"] = json!(sample);
            }
            if name != original.name {
                params["name"] = json!(name);
            }
            if density != original.density {
                params["density_g_cm3"] = json!(density);
            }
            if card.as_ref() != original.physical_card.as_ref().map(|c| c.card()) {
                params["physical_card"] = json!(card);
            }
            if self.look_changed() {
                self.add_look(&mut params);
            }
            if params.as_object().is_some_and(|p| p.len() == 1) {
                return Ok(None);
            }
            Ok(Some(("material.edit", params)))
        } else {
            let mut params = json!({"name":name,"density_g_cm3":density});
            if let Some(sample) = sample {
                params["surface_sample"] = json!(sample);
            }
            if let Some(card) = card {
                params["physical_card"] = json!(card);
            }
            if self.look_enabled {
                // Duplicate optical values without retaining a live library link.
                self.add_look(&mut params);
            }
            Ok(Some(("material.create", params)))
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct CardDraft {
    pub(crate) designation: String,
    pub(crate) family: Family,
    pub(crate) sources: Vec<Source>,
    pub(crate) properties: Vec<PropertyDraft>,
    add_kind: usize,
    /// A saved schema 2 card, which this panel can't draft yet: it is saved back as it is, so a
    /// name or density edit and Duplicate lose none of it. The panel shows it read-only. Boxed, so
    /// the dialog kinds stay small.
    pub(crate) kept: Option<Box<MaterialCard>>,
}

impl CardDraft {
    fn empty(name: &str) -> Self {
        Self { designation: name.into(), family: Family::Other, sources: Vec::new(), properties: Vec::new(), add_kind: 0, kept: None }
    }
    fn from_card(card: &MaterialCard) -> Self {
        Self {
            designation: card.designation.clone(),
            family: card.family,
            sources: card.sources.clone(),
            properties: card.properties.iter().map(PropertyDraft::from_property).collect(),
            add_kind: 0,
            kept: (card.schema_version != 1).then(|| Box::new(card.clone())),
        }
    }
    /// Add an empty property of `kind`, unless the card has one. A Density property starts at the
    /// material's assigned density (`density_g_cm3`, as typed) in kg/m³. A card with no source gets
    /// a User supplied one for it, which every property must name (#12219); it can be edited or
    /// replaced like any other.
    pub(crate) fn add_property(&mut self, kind: &'static str, density_g_cm3: &str) {
        if self.properties.iter().any(|p| p.kind == kind) {
            return;
        }
        if self.sources.is_empty() {
            self.sources.push(Source {
                id: "source-1".into(),
                title: tr!("material.editor.user_supplied").to_string(),
                kind: SourceKind::UserSupplied,
                license: None,
                reference: None,
            });
        }
        let mut property = PropertyDraft::empty(kind, self.sources.first().map(|s| s.id.clone()).unwrap_or_default());
        if kind == "density"
            && let Ok(g_cm3) = number(density_g_cm3, "density_g_cm3")
            && solidcraft_engine::doc::valid_density(g_cm3)
            && let Some(value) = property.values.first_mut()
        {
            // 7.85 g/cm³ is 7850 kg/m³, not 7849.999999999999; a density too small for six
            // decimals keeps its unrounded value rather than becoming 0, which no card accepts.
            let kg_m3 = g_cm3 * 1000.0;
            let rounded = (kg_m3 * 1e6).round() / 1e6;
            *value = if rounded > 0.0 { rounded } else { kg_m3 }.to_string();
        }
        self.properties.push(property);
    }
    pub(crate) fn build(&self) -> Result<MaterialCard, String> {
        if let Some(card) = &self.kept {
            return Ok(MaterialCard::clone(card));
        }
        let card = MaterialCard {
            schema_version: 1,
            designation: self.designation.clone(),
            family: self.family,
            description: None,
            designations: Vec::new(),
            similar_to: Vec::new(),
            sources: self.sources.clone(),
            properties: self.properties.iter().map(PropertyDraft::build).collect::<Result<_, _>>()?,
        };
        card.validate().map_err(|e| e.to_string())?;
        Ok(card)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct PropertyDraft {
    pub(crate) kind: &'static str,
    pub(crate) values: Vec<String>,
    pub(crate) orthotropic: bool,
    /// Values authored for the other elasticity model during this editing session.
    other_elasticity_values: Vec<String>,
    pub(crate) axes: MaterialAxes,
    pub(crate) source_id: String,
    /// Temperature K, moisture kg/kg dry basis, strain rate s^-1, state.
    pub(crate) conditions: [String; 4],
}

impl PropertyDraft {
    pub(crate) fn empty(kind: &'static str, source_id: String) -> Self {
        let count = match kind {
            "elasticity" => 2,
            "thermal_conductivity" | "thermal_expansion" => 3,
            _ => 1,
        };
        Self {
            kind,
            values: vec![String::new(); count],
            orthotropic: false,
            other_elasticity_values: Vec::new(),
            axes: MaterialAxes::Material123,
            source_id,
            conditions: Default::default(),
        }
    }
    pub(crate) fn set_elasticity_model(&mut self, orthotropic: bool) {
        if self.kind == "elasticity" && self.orthotropic != orthotropic {
            self.orthotropic = orthotropic;
            std::mem::swap(&mut self.values, &mut self.other_elasticity_values);
            self.values.resize(if orthotropic { 9 } else { 2 }, String::new());
        }
    }

    fn from_property(property: &Property) -> Self {
        let (values, orthotropic, axes) = match &property.data {
            PropertyData::Density { kg_m3 } => (vec![*kg_m3], false, MaterialAxes::Material123),
            PropertyData::Elasticity { model: Elasticity::Isotropic { young_modulus_pa, poisson_ratio } } => {
                (vec![*young_modulus_pa, *poisson_ratio], false, MaterialAxes::Material123)
            }
            PropertyData::Elasticity { model: Elasticity::Orthotropic { axes, young_moduli_pa, shear_moduli_pa, poisson_ratios } } => {
                (young_moduli_pa.iter().chain(shear_moduli_pa).chain(poisson_ratios).copied().collect(), true, *axes)
            }
            PropertyData::TensileStrength { pa }
            | PropertyData::CompressiveStrength { pa }
            | PropertyData::YieldStrength { pa }
            | PropertyData::ShearStrength { pa } => (vec![*pa], false, MaterialAxes::Material123),
            PropertyData::ThermalConductivity { w_m_k, axes } => (w_m_k.to_vec(), false, *axes),
            PropertyData::ThermalExpansion { per_k, axes } => (per_k.to_vec(), false, *axes),
            PropertyData::SpecificHeat { j_kg_k } => (vec![*j_kg_k], false, MaterialAxes::Material123),
            // Kinds from schema 2 on: a card with one is kept whole (`CardDraft::kept`), never drafted.
            PropertyData::ProofStress { pa }
            | PropertyData::FlexuralStrength { pa }
            | PropertyData::FlexuralModulus { pa }
            | PropertyData::TensileModulus { pa }
            | PropertyData::CompressiveYieldStrength { pa }
            | PropertyData::BearingUltimateStrength { pa, .. }
            | PropertyData::BearingYieldStrength { pa, .. }
            | PropertyData::CompressionModulus { pa }
            | PropertyData::ShearModulus { pa }
            | PropertyData::SecondaryModulus { pa }
            | PropertyData::SecondaryCompressionModulus { pa } => (vec![*pa], false, MaterialAxes::Material123),
            PropertyData::ElongationBreak { ratio: value }
            | PropertyData::ReductionOfArea { ratio: value }
            | PropertyData::PoissonRatio { ratio: value }
            | PropertyData::Hardness { value, .. }
            | PropertyData::HeatDeflection { k: value, .. } => (vec![*value], false, MaterialAxes::Material123),
        };
        let c = &property.conditions;
        Self {
            kind: property.data.kind(),
            values: values.iter().map(|v| v.to_string()).collect(),
            orthotropic,
            other_elasticity_values: Vec::new(),
            axes,
            source_id: property.source_id.clone(),
            conditions: [
                c.temperature_k.map(|v| v.to_string()).unwrap_or_default(),
                c.moisture_dry_basis_kg_kg.map(|v| v.to_string()).unwrap_or_default(),
                c.strain_rate_per_s.map(|v| v.to_string()).unwrap_or_default(),
                c.state.clone().unwrap_or_default(),
            ],
        }
    }
    fn build(&self) -> Result<Property, String> {
        let n = |i: usize| number(self.values.get(i).map(String::as_str).unwrap_or(""), self.kind);
        let vector = |offset| Ok::<_, String>([n(offset)?, n(offset + 1)?, n(offset + 2)?]);
        let data = match self.kind {
            "density" => PropertyData::Density { kg_m3: n(0)? },
            "elasticity" if self.orthotropic => PropertyData::Elasticity {
                model: Elasticity::Orthotropic {
                    axes: self.axes,
                    young_moduli_pa: vector(0)?,
                    shear_moduli_pa: vector(3)?,
                    poisson_ratios: vector(6)?,
                },
            },
            "elasticity" => PropertyData::Elasticity { model: Elasticity::Isotropic { young_modulus_pa: n(0)?, poisson_ratio: n(1)? } },
            "tensile_strength" => PropertyData::TensileStrength { pa: n(0)? },
            "compressive_strength" => PropertyData::CompressiveStrength { pa: n(0)? },
            "yield_strength" => PropertyData::YieldStrength { pa: n(0)? },
            "shear_strength" => PropertyData::ShearStrength { pa: n(0)? },
            "thermal_conductivity" => PropertyData::ThermalConductivity { w_m_k: vector(0)?, axes: self.axes },
            "thermal_expansion" => PropertyData::ThermalExpansion { per_k: vector(0)?, axes: self.axes },
            "specific_heat" => PropertyData::SpecificHeat { j_kg_k: n(0)? },
            _ => return Err(tr!("material.editor.invalid_property").to_string()),
        };
        let optional = |i: usize| -> Result<Option<f64>, String> {
            let text = self.conditions.get(i).map(String::as_str).unwrap_or("");
            if text.trim().is_empty() { Ok(None) } else { number(text, "conditions").map(Some) }
        };
        Ok(Property {
            data,
            source_id: self.source_id.clone(),
            conditions: Conditions {
                temperature_k: optional(0)?,
                moisture_dry_basis_kg_kg: optional(1)?,
                strain_rate_per_s: optional(2)?,
                state: self.conditions.get(3).filter(|s| !s.is_empty()).cloned(),
                // The editor drafts schema 1 cards only.
                ..Conditions::default()
            },
            basis: None,
        })
    }
}

fn number(value: &str, field: &str) -> Result<f64, String> {
    crate::ui_kit::parse_number(value).ok_or_else(|| format!("{field}: {}", tr!("material.editor.number_required")))
}

fn label_with_unit(label: &str, unit: &str) -> String {
    if unit.is_empty() { label.to_owned() } else { format!("{label} ({unit})") }
}

fn material_text<'a>(id: &'a str, label: &'a str, value: &'a mut String) -> Field<'a> {
    Field::text(id, label, value, tr!("ui.material_review.unknown")).target(id)
}

fn update_optional_text(value: &mut Option<String>, text: String) {
    if text != value.as_deref().unwrap_or_default() {
        *value = (!text.is_empty()).then_some(text);
    }
}

fn property_rows(ui: &mut egui::Ui, property: &mut PropertyDraft, sources: &[Source]) -> bool {
    let kind = property.kind;
    let mut model = usize::from(property.orthotropic);
    let mut axes = usize::from(property.axes == MaterialAxes::WoodLrt);
    let show_axes = property.orthotropic || matches!(kind, "thermal_conductivity" | "thermal_expansion");
    let mut remove = false;
    let value_fields: Vec<_> = (0..property.values.len())
        .map(|i| {
            let (label, unit): (String, &str) = match kind {
                "density" => ("ρ".into(), "kg/m³"),
                "elasticity" if property.orthotropic => {
                    let labels = ["E1", "E2", "E3", "G12", "G23", "G31", "ν12", "ν23", "ν31"];
                    (labels.get(i).copied().unwrap_or("").into(), if i < 6 { "Pa" } else { "1" })
                }
                "elasticity" => (if i == 0 { "E" } else { "ν" }.into(), if i == 0 { "Pa" } else { "1" }),
                "thermal_conductivity" => (format!("k{}", i + 1), "W/(m·K)"),
                "thermal_expansion" => (format!("α{}", i + 1), "K⁻¹"),
                "specific_heat" => ("c".into(), "J/(kg·K)"),
                _ => ("σ".into(), "Pa"),
            };
            (format!("{kind}:{label}"), format!("material:field:{kind}:value:{i}"), label_with_unit(&label, unit))
        })
        .collect();
    let condition_labels = ["material.editor.temperature", "material.editor.moisture", "material.editor.strain_rate", "material.editor.state"];
    let condition_units = ["K", "kg/kg", "s⁻¹", ""];
    let condition_fields: Vec<_> = (0..property.conditions.len())
        .map(|i| {
            let label = tr_by_id(condition_labels.get(i).copied().unwrap_or(""));
            let unit = condition_units.get(i).copied().unwrap_or("");
            (format!("material:field:{kind}:condition:{i}"), label_with_unit(label, unit))
        })
        .collect();
    let mut selected = sources.iter().position(|s| s.id == property.source_id).map_or(0, |i| i + 1);
    let labels: Vec<_> = std::iter::once(tr!("ui.material_review.unknown")).chain(sources.iter().map(|s| s.id.as_str())).collect();
    let before = selected;
    let source_id = format!("{kind}:source");
    let conditions_id = format!("{kind}:conditions");
    let axes_labels = [tr!("material.editor.axes_numeric"), tr!("material.editor.axes_wood")];
    let models = [tr!("material.editor.isotropic"), tr!("material.editor.orthotropic")];
    let mut fields = Vec::new();
    if kind == "elasticity" {
        fields.push(Field::choice("symmetry", tr!("material.editor.symmetry"), &mut model, &models));
    }
    if show_axes {
        fields.push(Field::choice("axes", tr!("material.editor.axes"), &mut axes, &axes_labels));
    }
    fields.extend(property.values.iter_mut().zip(&value_fields).map(|(value, (id, target, label))| material_text(id, label, value).target(target)));
    let conditions = property.conditions.iter_mut().zip(&condition_fields).map(|(value, (id, label))| material_text(id, label, value)).collect();
    fields.extend([
        Field::choice(&source_id, tr!("ui.material_review.source"), &mut selected, &labels),
        Field::section(&conditions_id, tr!("ui.material_review.conditions"), false, conditions),
    ]);
    let id = format!("physical:property:{kind}");
    let target = format!("{id}:remove");
    render(
        ui,
        [Field::reference_card(&id, tr_by_id(&format!("ui.material_review.{kind}")), "material", false, fields).with_card_delete(CardDelete {
            tooltip: tr!("material.editor.remove"),
            target: &target,
            clicked: &mut remove,
        })],
    );
    if show_axes {
        property.axes = if axes == 1 { MaterialAxes::WoodLrt } else { MaterialAxes::Material123 };
    }
    property.set_elasticity_model(model == 1);
    if selected != before {
        property.source_id = selected.checked_sub(1).and_then(|i| sources.get(i)).map(|s| s.id.clone()).unwrap_or_default();
    }
    remove
}

fn source_rows(ui: &mut egui::Ui, card: &mut CardDraft) {
    struct SourceRow {
        id: String,
        label: String,
        target: [String; 3],
        kind: usize,
        license: String,
        reference: String,
        remove_target: String,
        remove: bool,
    }

    let names = ["material.editor.user_supplied", "material.editor.measurement", "material.editor.public_reference", "material.editor.illustrative"]
        .map(tr_by_id);
    let mut rows = card
        .sources
        .iter()
        .enumerate()
        .map(|(i, s)| SourceRow {
            id: format!("physical:source:{}", s.id),
            label: format!("{} {}", tr!("ui.material_review.source"), i + 1),
            target: ["title", "license", "reference"].map(|slot| format!("material:field:source:{i}:{slot}")),
            kind: SOURCE_KINDS.iter().position(|k| k == &s.kind).unwrap_or(0),
            license: s.license.clone().unwrap_or_default(),
            reference: s.reference.clone().unwrap_or_default(),
            remove_target: format!("physical:source:{}:remove", s.id),
            remove: false,
        })
        .collect::<Vec<_>>();
    let count = rows.len();
    let mut add = false;
    let mut fields = card
        .sources
        .iter_mut()
        .zip(&mut rows)
        .map(|(source, row)| {
            let used = card.properties.iter().any(|p| p.source_id == source.id);
            let [title, license, reference] = &row.target;
            let field = Field::reference_card(
                &row.id,
                &row.label,
                "material",
                true,
                vec![
                    Field::value("source:id", tr!("material.editor.source_id"), &source.id),
                    material_text("title", tr!("material.editor.source_title"), &mut source.title).target(title),
                    Field::choice("kind", tr!("material.editor.source_kind"), &mut row.kind, &names),
                    material_text("license", tr!("ui.design_properties.license"), &mut row.license).target(license),
                    material_text("reference", tr!("material.editor.reference"), &mut row.reference).target(reference),
                ],
            );
            if used {
                field
            } else {
                field.with_card_delete(CardDelete { tooltip: tr!("material.editor.remove"), target: &row.remove_target, clicked: &mut row.remove })
            }
        })
        .collect::<Vec<_>>();
    fields.push(Field::action("physical:add_source", tr!("material.editor.add_source"), count < 32, &mut add));
    render(
        ui,
        [Field::accessory(
            "physical:sources",
            Accessory::CountedSection { label: tr!("material.editor.sources"), expanded: false, count, children: fields },
        )],
    );
    let mut remove = None;
    for (i, (source, row)) in card.sources.iter_mut().zip(rows).enumerate() {
        source.kind = SOURCE_KINDS.get(row.kind).copied().unwrap_or(SourceKind::UserSupplied);
        update_optional_text(&mut source.license, row.license);
        update_optional_text(&mut source.reference, row.reference);
        if row.remove {
            remove = Some(i);
        }
    }
    if let Some(i) = remove {
        card.sources.remove(i);
    }
    if add {
        let id = (1..=33).map(|i| format!("source-{i}")).find(|id| card.sources.iter().all(|s| &s.id != id)).unwrap_or_default();
        card.sources.push(Source { id, title: String::new(), kind: SourceKind::UserSupplied, license: None, reference: None });
    }
}
fn card_rows(ui: &mut egui::Ui, card: &mut CardDraft, density_g_cm3: &str) {
    let mut family = FAMILIES.iter().position(|v| v == &card.family).unwrap_or(0);
    let labels =
        ["material.editor.other", "material.editor.metal", "material.editor.polymer", "material.editor.wood", "material.editor.glass"].map(tr_by_id);
    render(
        ui,
        [
            material_text("material:field:designation", tr!("material.editor.designation"), &mut card.designation),
            Field::choice("physical:family", tr!("material.editor.family"), &mut family, &labels),
        ],
    );
    card.family = FAMILIES.get(family).copied().unwrap_or(Family::Other);
    source_rows(ui, card);
    let mut remove = None;
    for (i, property) in card.properties.iter_mut().enumerate() {
        if property_rows(ui, property, &card.sources) {
            remove = Some(i);
        }
    }
    if let Some(i) = remove {
        card.properties.remove(i);
    }
    let labels: Vec<_> = KINDS.iter().map(|kind| tr_by_id(&format!("ui.material_review.{kind}")).to_string()).collect();
    let refs: Vec<_> = labels.iter().map(String::as_str).collect();
    render(ui, [Field::choice("physical:add_kind", tr!("material.editor.add_property"), &mut card.add_kind, &refs)]);
    let kind = KINDS.get(card.add_kind).copied().unwrap_or("density");
    let mut add_property = false;
    render(ui, [Field::action("physical:add_property", tr!("Add"), card.properties.iter().all(|p| p.kind != kind), &mut add_property)]);
    if add_property {
        card.add_property(kind, density_g_cm3);
    }
}

/// The display compares sampled radiance with a fit under the same light. Neither
/// is read from the material's name, its engineering sources or a renderer.
fn sample_report(ui: &mut egui::Ui, sample: &Sample) {
    let a = sample.analyze();
    let number = |x: Option<f64>| x.map_or_else(|| "—".to_owned(), |v| format!("{v:.5}"));
    let rgb = |v: Option<[f64; 3]>| v.map_or_else(|| "—".to_owned(), |[r, g, b]| format!("{r:.4} {g:.4} {b:.4}"));
    let mut rows = vec![
        Report::line("source", format!("{} · {}", tr!("ui.material_review.source"), sample.source())),
        Report::line("conditions", format!("{} · {}", tr!("ui.material_review.conditions"), sample.conditions())),
        Report::line("tangent", format!("{} {}° · {}/64", tr!("Tangent"), sample.tangent_deg(), 64 - a.missing.len())),
        Report::line(
            "reciprocity",
            format!("{}  {}/28  Δ {} sr⁻¹", tr!("material.editor.sample_reciprocity"), a.reciprocal_pairs, number(a.max_reciprocity_error)),
        ),
        Report::line("error", format!("{}  {}/8  RMSE {} sr⁻¹", tr!("material.editor.sample_holdout"), a.withheld_pairs, number(a.withheld_rmse))),
    ];
    if !a.missing.is_empty() {
        let pairs = a.missing.iter().map(|[i, j]| format!("{i}→{j}")).collect::<Vec<_>>().join(", ");
        rows.push(Report::line("missing", format!("{}  {pairs}", tr!("material.editor.sample_missing"))));
    }
    rows.push(Report::line("energy", tr!("material.editor.sample_energy")));
    for (i, energy) in a.hemispherical_reflectance.into_iter().enumerate() {
        rows.push(Report::line(&format!("energy{i}"), format!("{i}   {}", rgb(energy))));
    }
    rows.push(Report::line("comparison", tr!("material.editor.sample_compare")));
    render(ui, [Field::content("material:sample_checks", Content::Report(&rows))]);
    for (id, label, probes, angles) in [
        ("flat", tr!("material.editor.sample_flat"), a.flat, [0, 90, 180, 270]),
        ("edge", tr!("material.editor.sample_edge"), a.edge, [-60, -30, 30, 60]),
    ] {
        ui_kit::text(ui, label, ui_kit::Text::Heading(id));
        for (probe, angle) in probes.iter().zip(angles) {
            ui_kit::row(ui, &format!("{angle}°").replace('-', "−"), |ui| {
                for value in [probe.sample, probe.diffuse] {
                    if let Some(linear) = value {
                        let [r, g, b] = linear.map(solidcraft_color::srgb::encode8);
                        ui_kit::patterned_swatch(ui, egui::Color32::from_rgb(r, g, b), false, None);
                    } else {
                        ui_kit::text(ui, "—", ui_kit::Text::Inline);
                    }
                }
            });
            let text = format!("{}  /  {}", rgb(probe.sample), rgb(probe.diffuse));
            ui_kit::text(ui, &text, ui_kit::Text::MonoNote(&format!("{id}{angle}")));
        }
    }
}

fn show_sample(ui: &mut egui::Ui, sample: &Sample) {
    let label = if sample.synthetic() { tr!("material.editor.sample_synthetic") } else { tr!("material.editor.sample_supplied") };
    ui_kit::section(ui, "material:sample_report", label, false, |ui| sample_report(ui, sample));
    render(ui, [Field::content("material:sample_scope", Content::Note(tr!("material.editor.sample_scope")))]);
}

fn sample_rows(ui: &mut egui::Ui, draft: &mut Draft) {
    render(
        ui,
        [Field::toggle("material:sample", tr!("material.editor.sample_attach"), &mut draft.sample_enabled)
            .with_help(tr!("material.editor.sample_policy"))
            .target("material:sample")],
    );
    if !draft.sample_enabled {
        return;
    }
    let mut changed = false;
    render(
        ui,
        [Field::content(
            "material:sample_table",
            Content::Multiline {
                label: tr!("material.editor.sample_policy"),
                value: &mut draft.sample_text,
                rows: 3,
                limit: 8192,
                changed: &mut changed,
            },
        )
        .target("material:sample_table")],
    );
    if changed {
        draft.sample = serde_json::from_str(&draft.sample_text).ok();
    }
    if let Some(sample) = draft.sample.as_deref() {
        show_sample(ui, sample);
        if let Some(rho) = sample.analyze().diffuse_reflectance {
            let color = rho.map(solidcraft_color::srgb::encode8);
            let mut apply = false;
            let label = format!("{} {}", tr!("material.editor.sample_fit"), hex(color));
            render(ui, [Field::action("material:sample_fit", &label, true, &mut apply).target("material:sample_fit")]);
            if apply {
                draft.look_enabled = true;
                draft.look = LookValues::new(color, 1.0, None);
            }
        }
    }
}

/// Only an enabled appearance has a surface response setting. A draft keeps its
/// last values when switched off, but those values won't be saved.
fn appearance_data(ui: &mut egui::Ui, has_pbr: Option<bool>) {
    let value = match has_pbr {
        None => tr!("material.editor.appearance_none"),
        Some(false) => tr!("material.editor.appearance_color"),
        Some(true) => tr!("material.editor.appearance_pbr"),
    };
    let row = Field::value("material:appearance_data", tr!("material.editor.appearance_data"), value);
    render(ui, [row.with_help(tr!("material.editor.appearance_limits"))]);
}

pub(crate) fn rows(app: &mut SolveApp, ui: &mut egui::Ui, index: &mut usize, editor: &mut Editor) {
    let names = app.session.doc.material_names();
    if editor.draft.is_none() {
        let placeholder = if editor.mixed_materials { "material.selection.mixed" } else { "material.selection.choose" };
        let current = names.get(*index).map_or("", String::as_str);
        let items = names
            .iter()
            .map(|name| CatalogItem {
                key: name.clone(),
                label: name.clone(),
                tip: String::new(),
                removable: false,
                image: None,
                color: None,
                target: format!("dialog:Material:{name}"),
            })
            .collect();
        let mut chosen = None;
        render(
            ui,
            [Field::accessory(
                "mat",
                Accessory::Catalog {
                    label: "Material",
                    current,
                    placeholder: tr_by_id(placeholder),
                    items,
                    selected: &mut chosen,
                    removed: &mut None,
                    open: &mut false,
                },
            )],
        );
        if let Some(name) = chosen
            && let Some(i) = names.iter().position(|candidate| candidate == &name)
        {
            *index = i;
            editor.chosen_material = Some(name);
            editor.observed_index = Some(i);
        }
        let selected = names.get(*index).map(String::as_str);
        let mut new = false;
        let mut duplicate = false;
        let mut edit = false;
        let can_edit = selected.and_then(|name| app.session.doc.user_material(name)).is_some();
        render(
            ui,
            [
                Field::action("material:new", tr!("New"), true, &mut new).target("material:new"),
                Field::action("material:duplicate", tr!("material.editor.duplicate"), selected.is_some(), &mut duplicate)
                    .target("material:duplicate"),
                Field::action("material:edit", tr!("Edit"), can_edit, &mut edit).target("material:edit"),
            ],
        );
        if new {
            editor.begin(&app.session.doc, None, false);
        }
        if duplicate {
            editor.begin(&app.session.doc, selected, true);
        }
        if edit {
            editor.begin(&app.session.doc, selected, false);
        }
        if editor.draft.is_none()
            && let Some(name) = selected
        {
            appearance_data(ui, app.session.doc.material_look(name).map(|look| look.pbr.is_some()));
            if let Some(sample) = app.session.doc.surface_samples.get(name) {
                show_sample(ui, sample);
            }
            crate::material_card_review::show_saved_material(ui, &app.session.doc, name);
        }
    }
    let mut save = false;
    let mut discard = false;
    if let Some(draft) = &mut editor.draft {
        let density_label = label_with_unit(tr!("material.editor.assigned_density"), "g/cm³");
        let card_was_enabled = draft.card_enabled;
        render(
            ui,
            [
                Field::hint("physical_edit", tr!("material.editor.scope")),
                material_text("material:field:name", tr!("Name"), &mut draft.name),
                material_text("material:field:density", &density_label, &mut draft.density),
                Field::toggle("material:look", tr!("material.editor.look"), &mut draft.look_enabled)
                    .with_help(tr!("material.editor.look_help"))
                    .target("material:look"),
            ],
        );
        if draft.look_enabled {
            let named = draft.first_look.as_ref().filter(|_| !draft.look_changed()).map(|look| look.name.clone());
            let caption = named.unwrap_or_else(|| hex(draft.look.color));
            desktop_fields(ui, |host| look_value_rows(host, &mut draft.look, &caption));
        }
        sample_rows(ui, draft);
        appearance_data(ui, draft.look_enabled.then_some(draft.look.pbr.is_some()));
        render(ui, [Field::toggle("physical:engineering_card", tr!("material.editor.engineering_card"), &mut draft.card_enabled)]);
        if !card_was_enabled && draft.card_enabled && draft.card.designation.is_empty() {
            draft.card.designation = draft.name.clone();
        }
        let (note_id, note) = if draft.card_enabled {
            if let Some(card) = &draft.card.kept {
                let kept = [Report::Note("card_kept".into(), tr!("material.editor.card_kept").into())];
                render(ui, [Field::content("card_kept", Content::Report(&kept))]);
                crate::material_card_review::show_card_section(ui, card);
            } else {
                card_rows(ui, &mut draft.card, &draft.density);
            }
            ("physical_claims", tr!("ui.material_review.claims"))
        } else {
            ("unknown_card", tr!("material.editor.unknown_card"))
        };
        let report = [Report::Note(note_id.into(), note.into())];
        render(ui, [Field::content(note_id, Content::Report(&report))]);
        let validation = draft.command(&app.session.doc);
        // A refused Save's message is about the command it ran and the design it ran on (#641):
        // once the draft would run another, or the design changed, it goes.
        if editor
            .refused
            .as_ref()
            .is_some_and(|(revision, was)| (*revision, was.as_ref()) != (app.session.revision, validation.as_ref().ok().and_then(|c| c.as_ref())))
        {
            editor.error = None;
            editor.refused = None;
        }
        let validation_report = validation.as_ref().err().map(|error| [Report::Error(error.clone())]);
        let mut fields = Vec::new();
        if let Some(report) = &validation_report {
            fields.push(Field::content("physical_validation", Content::Report(report)));
        }
        fields.extend([
            Field::action("material:save", tr!("ui.save"), validation.is_ok(), &mut save).target("material:save"),
            Field::action("material:discard", tr!("Discard"), true, &mut discard).target("material:discard"),
        ]);
        render(ui, fields);
    }
    if discard {
        editor.draft = None;
        editor.error = None;
        editor.refused = None;
    }
    if save && let Err(error) = editor.save(app, index) {
        editor.refuse(error, app.session.revision, &app.session.doc);
    }
    let error = editor.error.as_ref().map(|error| [Report::Error(error.clone())]);
    let note = editor.note.as_ref().map(|note| [Report::line("physical_saved", note.clone())]);
    let mut fields = Vec::new();
    if let Some(report) = &error {
        fields.push(Field::content("physical_save_error", Content::Report(report)));
    }
    if let Some(report) = &note {
        fields.push(Field::content("physical_saved", Content::Report(report)));
    }
    render(ui, fields);
}
