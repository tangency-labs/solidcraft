use std::collections::BTreeMap;

use crate::{SolveApp, ui_kit as kit};
use serde_json::json;
use solidcraft_ifc::catalog::{self, Class, Classification};
use solidcraft_ifc::{Element, ElementClass, IfcModel, IfcVersion, LayerSet, PValue, QuantityValue};

const SCHEMAS: [IfcVersion; 3] = [IfcVersion::Ifc2x3, IfcVersion::Ifc4, IfcVersion::Ifc4x3];
/// Longest material name `ifc.class.set` takes, in characters (an IFC label's limit).
const MAX_MATERIAL_CHARS: usize = 255;
const NEW_MATERIAL: &str = "new";

/// What an element is made of, as export associates it: its layer set when the model has one by
/// that name, otherwise its material.
#[derive(Clone, Debug, PartialEq)]
enum Association {
    None,
    Material(String),
    LayerSet(String),
}

impl Association {
    fn of(element: &Element, model: &IfcModel) -> Self {
        match (&element.layer_set, &element.material) {
            (Some(set), _) if model.layer_set_named(set).is_some() => Self::LayerSet(set.clone()),
            (_, Some(material)) => Self::Material(material.clone()),
            _ => Self::None,
        }
    }
}

pub(super) struct Picker {
    original: Option<Classification>,
    family: ElementClass,
    legacy_kind: Option<String>,
    original_association: Association,
    schema: IfcVersion,
    entity: String,
    subtype: String,
    custom: String,
    required_inputs: BTreeMap<String, String>,
    association: Association,
    /// The name of a material the model gets, while "New material…" is chosen.
    new_material: Option<String>,
    class_search: String,
    subtype_search: String,
    material_search: String,
    /// The classification was edited: it is checked and sent, not kept as the file gave it.
    class_dirty: bool,
    pub(super) dirty: bool,
}

fn family_label(family: ElementClass) -> String {
    solidcraft_ui_text::tr_by_id(&format!("ifc.class.{}", family.as_snake())).into()
}

fn label(class: &Class) -> String {
    let family = family_label(class.family());
    if family.contains(&format!("({})", class.name)) { family } else { class.name.into() }
}

fn millimetres(value: f64) -> String {
    PValue::LengthMm((value * 10.0).round() / 10.0).to_string()
}

fn layer_set_label(set: &LayerSet) -> String {
    tr!("ifc.picker.layer_set_option", name = &set.name, count = &set.layers.len().to_string(), thickness = &millimetres(set.thickness_mm()))
}

impl Picker {
    pub(super) fn new(element: &Element, model: &IfcModel) -> Self {
        let exact = element.classification.as_ref();
        let association = Association::of(element, model);
        let mut picker = Self {
            original: exact.cloned(),
            family: element.class,
            legacy_kind: element.predefined_type.clone(),
            original_association: association.clone(),
            schema: exact.map_or(IfcVersion::Ifc4, |c| c.schema),
            entity: exact.map(|c| c.entity.clone()).unwrap_or_default(),
            subtype: exact.and_then(|c| c.subtype.clone()).unwrap_or_default(),
            custom: exact.and_then(|c| c.object_type.clone()).unwrap_or_default(),
            required_inputs: BTreeMap::new(),
            association,
            new_material: None,
            class_search: String::new(),
            subtype_search: String::new(),
            material_search: String::new(),
            class_dirty: false,
            dirty: false,
        };
        picker.reset_required_inputs(element);
        picker
    }

    fn matches(&self, element: &Element, model: &IfcModel) -> bool {
        self.original == element.classification
            && self.family == element.class
            && self.legacy_kind == element.predefined_type
            && self.original_association == Association::of(element, model)
    }

    pub(super) fn selected_class(&self) -> Option<(IfcVersion, &'static str)> {
        catalog::lookup(self.schema, &self.entity).map(|class| (self.schema, class.name))
    }

    fn select(&mut self, entity: String, element: &Element) {
        if self.entity != entity {
            self.entity = entity;
            self.subtype = catalog::lookup(self.schema, &self.entity)
                .filter(|c| c.required_subtype())
                .and_then(|c| c.choices().find(|s| *s == "NOTDEFINED"))
                .unwrap_or("")
                .into();
            self.reset_required_inputs(element);
            self.subtype_search.clear();
            self.class_dirty = true;
            self.dirty = true;
        }
    }

    /// Marks the classification edited. An import-only class becomes the class export writes for
    /// it, as `ifc.class.set` assigns no import-only class.
    fn edit_class(&mut self) {
        if let Some(class) = catalog::export_class(self.schema, &self.entity) {
            self.entity = class.name.into();
        }
        self.class_dirty = true;
        self.dirty = true;
    }

    fn reset_required_inputs(&mut self, element: &Element) {
        self.required_inputs.clear();
        if let Some(selection) =
            element.classification.as_ref().filter(|selection| selection.schema == self.schema && selection.entity == self.entity)
        {
            self.required_inputs.extend(selection.required_attributes.iter().map(|(name, value)| (name.clone(), value.to_string())));
        }
        if let Some(class) = catalog::lookup(self.schema, &self.entity) {
            for name in class.required_attributes() {
                let value = self.required_inputs.entry(name.into()).or_default();
                if value.trim().is_empty()
                    && let Some(measure) = matching_measure(element, name)
                {
                    *value = measure.to_string();
                }
            }
        }
    }

    pub(super) fn fields(&mut self, ui: &mut egui::Ui, element: &Element, model: &IfcModel) {
        if !self.dirty && !self.matches(element, model) {
            *self = Self::new(element, model);
        }
        let mut version = match self.schema {
            IfcVersion::Ifc2x3 => 0,
            IfcVersion::Ifc4 => 1,
            IfcVersion::Ifc4x3 => 2,
        };
        kit::row(ui, tr!("ifc.picker.schema"), |ui| kit::dropdown(ui, "ifc_schema", &mut version, &SCHEMAS.map(|s| s.schema_name())));
        if self.schema != SCHEMAS[version] {
            self.schema = SCHEMAS[version];
            self.edit_class();
            if let Some(class) = catalog::lookup(self.schema, &self.entity)
                && !class.choices().any(|kind| kind == self.subtype)
            {
                self.subtype = class.choices().find(|s| class.required_subtype() && *s == "NOTDEFINED").unwrap_or("").into();
            }
            self.reset_required_inputs(element);
            self.class_search.clear();
            self.subtype_search.clear();
        }
        let classes: Vec<_> = catalog::classes(self.schema).iter().filter(|class| !class.import_only()).collect();
        let labels: Vec<_> = classes.iter().map(|class| label(class)).collect();
        let opts: Vec<_> = classes.iter().zip(&labels).map(|(c, label)| kit::SearchOption { value: c.name, label, handle: Some(c.name) }).collect();
        let shown = match catalog::lookup(self.schema, &self.entity) {
            Some(class) => label(class),
            None if self.entity.is_empty() => family_label(element.class),
            None => self.entity.clone(),
        };
        if let Some(chosen) = kit::row(ui, tr!("ifc.properties.class"), |ui| {
            kit::searchable_dropdown_fitting(ui, "ifc_class", &shown, &mut self.class_search, &opts, None, true)
        }) {
            self.select(chosen, element);
            self.class_search.clear();
        }
        match catalog::lookup(self.schema, &self.entity) {
            Some(class) => self.class_fields(ui, class),
            None if !self.dirty => {
                if let Some(kind) = &self.legacy_kind {
                    kit::value_row(ui, tr!("ifc.properties.predefined_type"), kind);
                }
            }
            None => {}
        }
        self.association_fields(ui, model);
        if let Some(problem) = self.problem() {
            kit::status_line(ui, &problem, kit::StatusTone::Warning);
        }
    }

    fn class_fields(&mut self, ui: &mut egui::Ui, class: &'static Class) {
        if class.import_only() {
            let supertype = class.supertype(self.schema).map_or(class.name, |supertype| supertype.name);
            kit::status_line(ui, &tr!("ifc.picker.import_only", class = class.name, supertype = supertype), kit::StatusTone::Dim);
        }
        let unset = tr!("ifc.picker.unset");
        let mut choices: Vec<_> = class.choices().map(|value| kit::SearchOption { value, label: value, handle: Some(value) }).collect();
        if !choices.is_empty() {
            if !class.required_subtype() {
                choices.insert(0, kit::SearchOption { value: "", label: unset, handle: None });
            }
            let shown = if self.subtype.is_empty() { unset } else { self.subtype.as_str() };
            if let Some(value) = kit::row(ui, tr!("ifc.properties.predefined_type"), |ui| {
                kit::searchable_dropdown_fitting(ui, "ifc_subtype", shown, &mut self.subtype_search, &choices, None, true)
            }) {
                if value != self.subtype {
                    self.edit_class();
                }
                self.subtype = value;
                self.subtype_search.clear();
            }
        }
        if self.subtype == "USERDEFINED" && kit::row(ui, tr!("ifc.picker.object_type"), |ui| kit::text_field(ui, &mut self.custom, "")).1 {
            self.edit_class();
        }
        for name in class.required_attributes() {
            let unit = if name.contains("Area") { "mm²" } else { "mm" };
            let label = format!("{name} ({unit})");
            let value = self.required_inputs.entry(name.into()).or_default();
            if kit::row(ui, &label, |ui| kit::text_field(ui, value, "")).1 {
                self.edit_class();
            }
        }
    }

    /// The material association: one of the model's layer sets or materials, or a new material.
    fn association_fields(&mut self, ui: &mut egui::Ui, model: &IfcModel) {
        let mut choices: Vec<(String, Association)> = model
            .layer_sets
            .iter()
            .map(|set| (layer_set_label(set), Association::LayerSet(set.name.clone())))
            .chain(model.materials.iter().map(|material| (material.name.clone(), Association::Material(material.name.clone()))))
            .collect();
        if let Association::Material(name) = &self.association
            && !choices.iter().any(|(_, choice)| *choice == self.association)
        {
            choices.push((name.clone(), self.association.clone()));
        }
        let values: Vec<String> = (0..choices.len()).map(|index| index.to_string()).collect();
        let new_label = tr!("ifc.picker.new_material");
        let mut opts: Vec<_> = choices.iter().zip(&values).map(|((label, _), value)| kit::SearchOption { value, label, handle: None }).collect();
        opts.push(kit::SearchOption { value: NEW_MATERIAL, label: new_label, handle: None });
        let shown = if self.new_material.is_some() {
            new_label.to_owned()
        } else {
            choices
                .iter()
                .find(|(_, choice)| *choice == self.association)
                .map_or_else(|| tr!("ifc.picker.no_material").to_owned(), |(label, _)| label.clone())
        };
        if let Some(chosen) = kit::row(ui, tr!("ifc.picker.material"), |ui| {
            kit::searchable_dropdown_fitting(ui, "ifc_material", &shown, &mut self.material_search, &opts, None, true)
        }) {
            self.material_search.clear();
            if chosen == NEW_MATERIAL {
                self.new_material.get_or_insert_with(String::new);
                self.dirty = true;
            } else if let Some((_, choice)) = chosen.parse::<usize>().ok().and_then(|index| choices.get(index)) {
                self.dirty |= self.new_material.is_some() || *choice != self.association;
                self.new_material = None;
                self.association = choice.clone();
            }
        }
        if let Some(name) = &mut self.new_material {
            kit::row(ui, tr!("ifc.picker.material_name"), |ui| kit::text_field(ui, name, ""));
        } else if let Association::LayerSet(name) = &self.association
            && let Some(set) = model.layer_set_named(name)
        {
            kit::section(ui, "ifc_layers", &tr!("ifc.picker.layers", count = &set.layers.len().to_string()), false, |ui| {
                for (index, layer) in set.layers.iter().enumerate() {
                    kit::value_row(ui, &format!("{}. {}", index + 1, layer.material), &millimetres(layer.thickness_mm));
                }
            });
        }
    }

    fn kind(&self) -> Option<&str> {
        (!self.subtype.is_empty()).then_some(self.subtype.as_str())
    }

    /// The association the dialog applies: a new material's name, or the chosen one.
    fn chosen_association(&self) -> Association {
        match &self.new_material {
            Some(name) => Association::Material(name.trim().to_owned()),
            None => self.association.clone(),
        }
    }

    /// Why the edits cannot be applied. An unedited classification is kept as the file gave it.
    fn problem(&self) -> Option<String> {
        if !self.dirty {
            return None;
        }
        if let Some(name) = &self.new_material {
            let name = name.trim();
            if name.is_empty() || name.chars().count() > MAX_MATERIAL_CHARS || name.chars().any(char::is_control) {
                return Some(tr!("ifc.picker.material_name_required").into());
            }
        }
        if !self.class_dirty {
            return self.original.is_none().then(|| tr!("ifc.picker.choose").into());
        }
        let Some(class) = catalog::lookup(self.schema, &self.entity) else {
            return Some(tr!("ifc.picker.choose").into());
        };
        self.required_values(class).and_then(|values| class.validate_for(self.kind(), Some(&self.custom), &values)).err()
    }

    pub(super) fn valid(&self) -> bool {
        self.problem().is_none()
    }

    fn required_values(&self, class: &Class) -> Result<BTreeMap<String, f64>, String> {
        class
            .required_attributes()
            .map(|name| {
                let raw = self.required_inputs.get(name).map_or("", String::as_str);
                let value = raw.trim().replace(',', ".").parse::<f64>().ok().filter(|value| value.is_finite() && *value > 0.0);
                value.map(|value| (name.to_owned(), value)).ok_or_else(|| format!("{} requires a positive, finite {name}", class.name))
            })
            .collect()
    }

    pub(super) fn apply(&self, app: &mut SolveApp, element: &Element) -> Result<(), String> {
        let model = app.session.doc.ifc.model().ok_or_else(|| tr!("ifc.properties.changed").to_string())?;
        if !self.matches(element, model) {
            return Err(tr!("ifc.properties.changed").into());
        }
        if let Some(problem) = self.problem() {
            return Err(problem);
        }
        let (material, layer_set) = match self.chosen_association() {
            unchanged if unchanged == self.original_association => (None, None),
            Association::Material(name) => (Some(name), None),
            Association::LayerSet(name) => (None, Some(name)),
            Association::None => (None, None),
        };
        let params = if self.class_dirty {
            let class = catalog::lookup(self.schema, &self.entity).ok_or_else(|| tr!("ifc.picker.choose").to_string())?;
            json!({
                "id": element.global_id.as_str(),
                "schema": self.schema,
                "entity": self.entity,
                "subtype": self.kind(),
                "object_type": (self.subtype == "USERDEFINED").then_some(&self.custom),
                "required_attributes": self.required_values(class)?,
                "material": material,
                "layer_set": layer_set,
            })
        } else {
            // The classification as it is: the command keeps its ObjectType and attributes.
            let original = self.original.as_ref().ok_or_else(|| tr!("ifc.picker.choose").to_string())?;
            json!({
                "id": element.global_id.as_str(),
                "schema": original.schema,
                "entity": original.entity,
                "subtype": original.subtype,
                "material": material,
                "layer_set": layer_set,
            })
        };
        app.run("ifc.class.set", params)?;
        Ok(())
    }
}

fn matching_measure(element: &Element, name: &str) -> Option<f64> {
    let area = name.contains("Area");
    let mut candidates = Vec::new();
    for property in element.psets.iter().flat_map(|set| &set.properties).filter(|property| property.name.eq_ignore_ascii_case(name)) {
        let value = match (&property.value, area) {
            (PValue::AreaMm2(value), true) | (PValue::LengthMm(value), false) => Some(*value),
            _ => None,
        };
        if let Some(value) = value.filter(|value| value.is_finite() && *value > 0.0) {
            candidates.push(value);
        }
    }
    for quantity in element.quantity_sets.iter().flat_map(|set| &set.quantities).filter(|quantity| quantity.name.eq_ignore_ascii_case(name)) {
        let value = match (quantity.value, area) {
            (QuantityValue::AreaMm2(value), true) | (QuantityValue::LengthMm(value), false) => Some(value),
            _ => None,
        };
        if let Some(value) = value.filter(|value| value.is_finite() && *value > 0.0) {
            candidates.push(value);
        }
    }
    let first = *candidates.first()?;
    candidates.iter().all(|value| *value == first).then_some(first)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::Harness;
    use solidcraft_engine::doc::ifc::IfcData;
    use solidcraft_ifc::{GlobalId, Layer, Material, Quantity, QuantitySet};

    #[test]
    fn required_fields_prefill_from_matching_measures_and_are_shown() {
        let mut h = Harness::new();
        let id = GlobalId::from_u128(37);
        let id_text = id.as_str().to_owned();
        let mut element = Element::new(id, "Rebar", ElementClass::Reinforcement);
        element.pset_mut("Pset_Reinforcement").set("NominalDiameter", PValue::LengthMm(16.0));
        element.quantity_sets = vec![QuantitySet {
            name: "Qto_ReinforcementBaseQuantities".into(),
            quantities: vec![Quantity { name: "CrossSectionArea".into(), value: QuantityValue::AreaMm2(201.0) }],
        }];
        let model = IfcModel { elements: vec![element.clone()], ..Default::default() };
        h.app.session.doc_mut().ifc = IfcData::new(model);
        crate::ifc_properties::open(&mut h.app, &json!({"id": id_text}));
        let inspector = h.app.ifc_properties.as_mut().unwrap();
        inspector.picker.schema = IfcVersion::Ifc2x3;
        inspector.picker.entity = "IfcReinforcingBar".into();
        inspector.picker.subtype = "NOTDEFINED".into();
        inspector.picker.class_dirty = true;
        inspector.picker.dirty = true;
        inspector.picker.reset_required_inputs(&element);

        assert_eq!(inspector.picker.required_inputs["NominalDiameter"], "16");
        assert_eq!(inspector.picker.required_inputs["CrossSectionArea"], "201");
        h.frames(3);
        assert!(h.widget("NominalDiameter (mm)").is_some());
        assert!(h.widget("CrossSectionArea (mm²)").is_some());
    }

    #[test]
    fn an_imported_layer_set_is_shown_and_a_material_replaces_it_without_reclassifying() {
        let mut h = Harness::new();
        let id = GlobalId::from_u128(41);
        let id_text = id.as_str().to_owned();
        let mut wall = Element::new(id, "W-41", ElementClass::Wall);
        wall.layer_set = Some("Exterior".into());
        wall.classification = Some(Classification {
            schema: IfcVersion::Ifc2x3,
            entity: "IfcWallStandardCase".into(),
            subtype: None,
            object_type: None,
            assigned: false,
            required_attributes: Default::default(),
        });
        let imported = wall.classification.clone();
        let layers = vec![Layer { material: "Concrete".into(), thickness_mm: 200.0 }, Layer { material: "Brick".into(), thickness_mm: 160.0 }];
        let model = IfcModel {
            elements: vec![wall],
            materials: vec![Material::named("Brick"), Material::named("Concrete")],
            layer_sets: vec![LayerSet { name: "Exterior".into(), layers }],
            ..Default::default()
        };
        h.app.session.doc_mut().ifc = IfcData::new(model);
        crate::ifc_properties::open(&mut h.app, &json!({"id": id_text}));
        h.frames(3);
        let before = h.app.session.undo.len();
        for step in [json!({"widget":"Exterior (layers: 2, 360 mm)"}), json!({"text":"Brick"}), json!({"key":"Enter"}), json!({"widget":"Apply"})] {
            h.step(&step).unwrap();
            h.frames(3);
        }
        let element = h.app.session.doc.ifc.element(&id_text).unwrap();
        assert_eq!((element.material.as_deref(), element.layer_set.as_deref()), (Some("Brick"), None));
        assert_eq!(element.classification, imported);
        assert_eq!(h.app.session.undo.len(), before + 1);
    }
}
