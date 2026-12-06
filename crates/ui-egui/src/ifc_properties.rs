//! The body menu's IFC property sets. Edits go through the same command as scripts.

use serde::Deserialize;
use serde_json::{Value, json};
use solidcraft_ifc::pset_catalog::{self, PropertyTemplate, PsetTemplate};
use solidcraft_ifc::{Element, IfcVersion, PValue, Property, QuantityValue};

use crate::{SolveApp, ui_kit};
mod class_picker;
use class_picker::Picker;

pub(super) struct Inspector {
    id: String,
    index: usize,
    geometry: Result<Vec<GeometryMeasurement>, String>,
    edit: Option<Edit>,
    add_property: Option<AddProperty>,
    picker: Picker,
    pset_search: String,
    pset_choice: String,
    property_search: String,
    property_choice: String,
    error: Option<String>,
}

#[derive(Deserialize)]
struct GeometryBounds {
    min: [f64; 3],
    max: [f64; 3],
}

#[derive(Deserialize)]
struct GeometryMeasurement {
    name: String,
    #[serde(default)]
    closed: Option<bool>,
    #[serde(default)]
    volume_mm3: Option<f64>,
    #[serde(default)]
    area_mm2: Option<f64>,
    #[serde(default)]
    bbox: Option<GeometryBounds>,
    #[serde(default)]
    error: Option<String>,
}

struct Edit {
    set: String,
    name: String,
    original: PValue,
    input: Input,
    choices: Vec<&'static str>,
    search: String,
}

enum Input {
    Flag(bool),
    Text(String),
}

struct AddProperty {
    set: String,
    property: &'static PropertyTemplate,
    text: String,
    boolean: Option<bool>,
    choice: String,
    choice_search: String,
}

impl AddProperty {
    fn new(set: &str, property: &'static PropertyTemplate) -> Self {
        Self { set: set.into(), property, text: String::new(), boolean: None, choice: String::new(), choice_search: String::new() }
    }

    fn value(&self) -> Result<Value, String> {
        match self.property.kind {
            "boolean" => self.boolean.map(Value::from).ok_or_else(|| tr!("ifc.pset.choose_value").into()),
            "integer" => self.text.trim().parse::<i64>().map(Value::from).map_err(|_| tr!("ifc.properties.integer").into()),
            "real" => self
                .text
                .trim()
                .replace(',', ".")
                .parse::<f64>()
                .ok()
                .and_then(serde_json::Number::from_f64)
                .map(Value::Number)
                .ok_or_else(|| tr!("ifc.properties.number").into()),
            "text" => Ok(json!(self.text)),
            "enumeration" if !self.choice.is_empty() => Ok(json!(self.choice)),
            "enumeration" => Err(tr!("ifc.pset.choose_value").into()),
            _ => Err(tr!("ifc.pset.unsupported").into()),
        }
    }

    fn field(&mut self, ui: &mut egui::Ui) {
        ui.heading(&self.set);
        ui_kit::value_row(ui, tr!("ifc.pset.data_type"), self.property.data_type);
        match self.property.kind {
            "boolean" => {
                let options = [tr!("ifc.pset.choose_value"), "False", "True"];
                let mut selected = self.boolean.map_or(0, |value| if value { 2 } else { 1 });
                ui_kit::row(ui, self.property.name, |ui| ui_kit::dropdown(ui, "ifc_pset_boolean", &mut selected, &options));
                self.boolean = match selected {
                    1 => Some(false),
                    2 => Some(true),
                    _ => None,
                };
            }
            "enumeration" => {
                let values: Vec<_> = self.property.choices().collect();
                let options: Vec<_> = values.iter().map(|value| ui_kit::SearchOption { value, label: value, handle: Some(value) }).collect();
                if let Some(value) = ui_kit::row(ui, self.property.name, |ui| {
                    ui_kit::searchable_dropdown_fitting(
                        ui,
                        "ifc_pset_enum",
                        if self.choice.is_empty() { tr!("ifc.pset.choose_value") } else { &self.choice },
                        &mut self.choice_search,
                        &options,
                        None,
                        true,
                    )
                }) {
                    self.choice = value;
                    self.choice_search.clear();
                }
            }
            "integer" | "real" => {
                ui_kit::row(ui, self.property.name, |ui| ui_kit::scrollable_text_field(ui, &mut self.text, ""));
            }
            "text" => {
                ui_kit::multiline_text_field(ui, self.property.name, ui.scope_id().with("value"), &mut self.text);
            }
            _ => {
                ui_kit::status_line(ui, tr!("ifc.pset.unsupported"), ui_kit::StatusTone::Warning);
            }
        }
        if let Err(reason) = self.value() {
            ui_kit::status_line(ui, &reason, ui_kit::StatusTone::Warning);
        }
    }

    fn apply(&self, app: &mut SolveApp, element: &Element) -> Result<(), String> {
        if element.psets.iter().any(|set| set.name == self.set && set.get(self.property.name).is_some()) {
            return Err(tr!("ifc.properties.changed").into());
        }
        app.run("ifc.property.set", json!({"id": element.global_id.as_str(), "set": self.set, "name": self.property.name, "value": self.value()?}))?;
        Ok(())
    }
}

impl Edit {
    fn new(set: &str, property: &Property, choices: Vec<&'static str>) -> Self {
        let input = match &property.value {
            PValue::Bool(b) => Input::Flag(*b),
            value => Input::Text(value.bare_text()),
        };
        Self { set: set.into(), name: property.name.clone(), original: property.value.clone(), input, choices, search: String::new() }
    }

    fn value(&self) -> Result<Value, String> {
        match &self.input {
            Input::Flag(b) => Ok(json!(b)),
            Input::Text(s) => match self.original {
                PValue::Text(_) => Ok(json!(s)),
                PValue::Integer(_) => s.trim().parse::<i64>().map(Value::from).map_err(|_| tr!("ifc.properties.integer").into()),
                _ => s
                    .trim()
                    .replace(',', ".")
                    .parse::<f64>()
                    .ok()
                    .and_then(serde_json::Number::from_f64)
                    .map(Value::Number)
                    .ok_or_else(|| tr!("ifc.properties.number").into()),
            },
        }
    }

    fn field(&mut self, ui: &mut egui::Ui) {
        ui.heading(&self.set);
        match &mut self.input {
            Input::Flag(b) => {
                ui_kit::checkbox(ui, &self.name, b);
            }
            Input::Text(s) if !self.choices.is_empty() => {
                let options: Vec<_> = self.choices.iter().map(|value| ui_kit::SearchOption { value, label: value, handle: Some(value) }).collect();
                if let Some(value) = ui_kit::row(ui, &self.name, |ui| {
                    ui_kit::searchable_dropdown_fitting(ui, "ifc_property_enum_edit", s, &mut self.search, &options, None, true)
                }) {
                    *s = value;
                    self.search.clear();
                }
            }
            Input::Text(s) if matches!(self.original, PValue::Text(_)) => {
                ui_kit::multiline_text_field(ui, &self.name, ui.scope_id().with("value"), s);
            }
            Input::Text(s) => {
                let label = self.original.unit().map_or_else(|| self.name.clone(), |u| format!("{} ({u})", self.name));
                ui_kit::row(ui, &label, |ui| ui_kit::scrollable_text_field(ui, s, ""));
            }
        }
    }

    fn apply(&self, app: &mut SolveApp, element: &Element) -> Result<(), String> {
        let current = element.psets.iter().find(|s| s.name == self.set).and_then(|s| s.get(&self.name));
        if current != Some(&self.original) {
            return Err(tr!("ifc.properties.changed").into());
        }
        app.run("ifc.property.set", json!({"id": element.global_id.as_str(), "set": self.set, "name": self.name, "value": self.value()?}))?;
        Ok(())
    }
}

pub(super) fn item(app: &SolveApp, body: &str) -> Option<ui_kit::Item> {
    let element = app.session.doc.ifc.element_of_body(body)?;
    Some(crate::context_menu::act("ui.ifcProperties", tr!(app, "cmd.ifc_element"), "settings").with(json!({"id": element.global_id.as_str()})))
}

fn measure_geometry(app: &mut SolveApp, element: &Element) -> Result<Vec<GeometryMeasurement>, String> {
    let bodies = if element.bodies.is_empty() { vec![element.source.clone()] } else { element.bodies.clone() };
    if bodies.is_empty() {
        return Ok(Vec::new());
    }
    let reply = app.run("inspect.measure", json!({"bodies": bodies}))?;
    let raw_bodies = reply.get("bodies").cloned().ok_or_else(|| tr!("ifc.geometry.invalid_reply", reason = "missing bodies field").to_string())?;
    let measurements: Vec<GeometryMeasurement> = serde_json::from_value(raw_bodies).map_err(|error| {
        let reason = error.to_string();
        tr!("ifc.geometry.invalid_reply", reason = reason.as_str()).to_string()
    })?;
    if measurements.len() != bodies.len() {
        let expected = bodies.len().to_string();
        let actual = measurements.len().to_string();
        return Err(tr!("ifc.geometry.incomplete", expected = expected.as_str(), actual = actual.as_str()));
    }
    Ok(measurements)
}

pub(super) fn open(app: &mut SolveApp, params: &Value) {
    let found = params["id"].as_str().and_then(|id| {
        let model = app.session.doc.ifc.model()?.clone();
        let (index, element) = model.elements.iter().enumerate().find(|(_, element)| element.global_id.as_str() == id)?;
        Some((id.to_owned(), index, element.clone(), model))
    });
    let found = found.map(|(id, index, element, model)| {
        let geometry = measure_geometry(app, &element);
        Inspector {
            id,
            index,
            geometry,
            edit: None,
            add_property: None,
            picker: Picker::new(&element, &model),
            pset_search: String::new(),
            pset_choice: String::new(),
            property_search: String::new(),
            property_choice: String::new(),
            error: None,
        }
    });
    if found.is_none() {
        app.set_status(tr!("ifc.properties.changed"), true);
    }
    app.ifc_properties = found;
}

fn geometry_properties(ui: &mut egui::Ui, geometry: &Result<Vec<GeometryMeasurement>, String>) {
    ui_kit::section(ui, "calculated-geometry", tr!("ifc.geometry.section"), true, |ui| match geometry {
        Err(reason) => {
            ui_kit::status_line(ui, &tr!("ifc.geometry.failed", reason = reason), ui_kit::StatusTone::Warning);
        }
        Ok(bodies) if bodies.is_empty() => {
            ui_kit::text(ui, tr!("ifc.geometry.none"), ui_kit::Text::Note("ifc_empty"));
        }
        Ok(bodies) => {
            for body in bodies {
                ui.heading(&body.name);
                if let Some(reason) = &body.error {
                    ui_kit::status_line(ui, &tr!("ifc.geometry.failed", reason = reason), ui_kit::StatusTone::Warning);
                    continue;
                }
                let Some(bounds) = &body.bbox else {
                    ui_kit::status_line(ui, tr!("ifc.geometry.invalid_bounds"), ui_kit::StatusTone::Warning);
                    continue;
                };
                let [x, y, z] = [bounds.max[0] - bounds.min[0], bounds.max[1] - bounds.min[1], bounds.max[2] - bounds.min[2]];
                ui_kit::value_row(
                    ui,
                    tr!("ifc.geometry.dimensions"),
                    &format!("{} × {} × {}", PValue::LengthMm(x), PValue::LengthMm(y), PValue::LengthMm(z)),
                );
                if let Some(area) = body.area_mm2 {
                    ui_kit::value_row(ui, tr!("ifc.geometry.surface_area"), &PValue::AreaMm2(area).to_string());
                }
                if let Some(volume) = body.volume_mm3 {
                    ui_kit::value_row(ui, tr!("ifc.geometry.volume"), &PValue::VolumeMm3(volume).to_string());
                } else if body.closed == Some(false) {
                    ui_kit::text(ui, tr!("ifc.geometry.open"), ui_kit::Text::Note("ifc_open_geometry"));
                } else {
                    ui_kit::text(ui, tr!("ifc.geometry.volume_unavailable"), ui_kit::Text::Note("ifc_volume_unavailable"));
                }
            }
        }
    });
}

fn properties(
    ui: &mut egui::Ui,
    element: &Element,
    class: Option<(IfcVersion, &str)>,
    geometry: &Result<Vec<GeometryMeasurement>, String>,
    edit: &mut Option<Edit>,
) {
    ui_kit::value_row(ui, "GlobalId", element.global_id.as_str());
    geometry_properties(ui, geometry);
    if element.psets.iter().all(|s| s.properties.is_empty()) {
        ui_kit::text(ui, tr!("ifc.properties.empty"), ui_kit::Text::Note("ifc_empty"));
    }
    for (i, set) in element.psets.iter().enumerate() {
        let standard = class.is_some_and(|(schema, entity)| pset_catalog::for_class(schema, entity).any(|template| template.name == set.name));
        let title = format!("{} · {}", set.name, if standard { tr!("ifc.pset.standard") } else { tr!("ifc.pset.custom") });
        ui_kit::section(ui, ("pset", i), &title, true, |ui| {
            for property in &set.properties {
                ui.horizontal_top(|ui| {
                    if ui_kit::button(ui, tr!("ui.edit"), ui_kit::Button::Small).clicked() {
                        let choices = class
                            .and_then(|(schema, entity)| {
                                pset_catalog::for_class(schema, entity)
                                    .find(|template| template.name == set.name)?
                                    .properties
                                    .iter()
                                    .find(|template| template.name == property.name && template.kind == "enumeration")
                                    .map(|template| template.choices().collect())
                            })
                            .unwrap_or_default();
                        *edit = Some(Edit::new(&set.name, property, choices));
                    }
                    ui_kit::value_row(ui, &property.name, &property.value.to_string());
                });
            }
        });
    }
    for (i, set) in element.quantity_sets.iter().enumerate() {
        ui_kit::section(ui, ("qto", i), &set.name, false, |ui| {
            for q in &set.quantities {
                let text = match q.value {
                    QuantityValue::LengthMm(x) => PValue::LengthMm(x).to_string(),
                    QuantityValue::AreaMm2(x) => PValue::AreaMm2(x).to_string(),
                    QuantityValue::VolumeMm3(x) => PValue::VolumeMm3(x).to_string(),
                    QuantityValue::MassG(x) => PValue::MassG(x).to_string(),
                    QuantityValue::Count(x) => x.to_string(),
                };
                ui_kit::value_row(ui, &q.name, &text);
            }
        });
    }
}

fn standard_sets(ui: &mut egui::Ui, element: &Element, schema: IfcVersion, entity: &str, inspector: &mut Inspector) {
    let sets: Vec<_> = pset_catalog::for_class(schema, entity).collect();
    if sets.is_empty() {
        return;
    }
    let candidates = sets;
    ui_kit::section(ui, "standard-psets", tr!("ifc.pset.standard_sets"), false, |ui| {
        let options: Vec<_> =
            candidates.iter().map(|set| ui_kit::SearchOption { value: set.name, label: set.name, handle: Some(set.name) }).collect();
        if let Some(chosen) = ui_kit::row(ui, tr!("ifc.pset.set"), |ui| {
            ui_kit::searchable_dropdown_fitting(
                ui,
                "ifc_pset_set",
                if inspector.pset_choice.is_empty() { tr!("ifc.pset.choose_set") } else { &inspector.pset_choice },
                &mut inspector.pset_search,
                &options,
                None,
                true,
            )
        }) {
            inspector.pset_choice = chosen;
            inspector.property_choice.clear();
            inspector.property_search.clear();
        }
        let Some(set) = candidates.iter().find(|set| set.name == inspector.pset_choice).copied() else {
            return;
        };
        add_standard_property(ui, element, set, inspector);
    });
}

fn add_standard_property(ui: &mut egui::Ui, element: &Element, set: &'static PsetTemplate, inspector: &mut Inspector) {
    let properties: Vec<_> = set
        .properties
        .iter()
        .filter(|property| !element.psets.iter().any(|pset| pset.name == set.name && pset.get(property.name).is_some()))
        .collect();
    if properties.is_empty() {
        ui_kit::text(ui, tr!("ifc.pset.all_properties_added"), ui_kit::Text::Note("ifc_empty"));
        return;
    }
    let options: Vec<_> = properties
        .iter()
        .map(|property| ui_kit::SearchOption { value: property.name, label: property.name, handle: Some(property.data_type) })
        .collect();
    if let Some(chosen) = ui_kit::row(ui, tr!("ifc.pset.property"), |ui| {
        ui_kit::searchable_dropdown_fitting(
            ui,
            "ifc_pset_property",
            if inspector.property_choice.is_empty() { tr!("ifc.pset.choose_property") } else { &inspector.property_choice },
            &mut inspector.property_search,
            &options,
            None,
            true,
        )
    }) {
        inspector.property_choice = chosen;
        inspector.property_search.clear();
    }
    let Some(property) = set.properties.iter().find(|property| property.name == inspector.property_choice) else {
        return;
    };
    ui_kit::value_row(ui, tr!("ifc.pset.data_type"), property.data_type);
    let supported = matches!(property.kind, "boolean" | "integer" | "real" | "text" | "enumeration");
    if ui_kit::button(ui, tr!("ifc.pset.add_property"), ui_kit::Button::Enabled(supported)).clicked() && supported {
        inspector.add_property = Some(AddProperty::new(set.name, property));
        inspector.property_choice.clear();
    }
    if !supported {
        ui_kit::status_line(ui, tr!("ifc.pset.unsupported"), ui_kit::StatusTone::Warning);
    }
}

pub(super) fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut inspector) = app.ifc_properties.take() else { return };
    let data = app.session.doc.ifc.clone();
    let Some(model) = data.model() else {
        app.set_status(tr!("ifc.properties.changed"), true);
        return;
    };
    let Some(element) = model.elements.get(inspector.index).filter(|e| e.global_id.as_str() == inspector.id) else {
        app.set_status(tr!("ifc.properties.changed"), true);
        return;
    };
    let editing = inspector.edit.is_some() || inspector.add_property.is_some() || inspector.picker.dirty;
    let (ok, cancel) = if editing { (tr!("ui.apply"), tr!("ui.cancel")) } else { ("", tr!("ui.close")) };
    let (pivot, at) = crate::shell::floating_editor_anchor(app, ctx);
    let (closed, action) = ui_kit::Window::new(egui::Id::unique("sc_ifc_properties"), "settings", tr!("cmd.ifc_element"))
        .cards(2.0)
        .placed(pivot, at)
        .fields()
        .actions(ok, cancel, None)
        .show(ctx, inspector.picker.valid() && inspector.add_property.as_ref().is_none_or(|add| add.value().is_ok()), |ui| {
            ui.heading(&element.name);
            let id = inspector.id.clone();
            ui.push_id(&id, |ui| {
                if let Some(edit) = &mut inspector.edit {
                    edit.field(ui);
                } else if let Some(add) = &mut inspector.add_property {
                    add.field(ui);
                } else {
                    inspector.picker.fields(ui, element, model);
                    if !inspector.picker.dirty {
                        let selected_class = inspector.picker.selected_class();
                        properties(ui, element, selected_class, &inspector.geometry, &mut inspector.edit);
                        if let Some((schema, entity)) = selected_class {
                            standard_sets(ui, element, schema, entity, &mut inspector);
                        }
                    }
                }
            });
            if let Some(error) = &inspector.error {
                ui_kit::status_line(ui, error, ui_kit::StatusTone::Error);
            }
        });
    if closed || (!editing && action == ui_kit::Action::Cancel) {
        return;
    }
    if action == ui_kit::Action::Ok {
        inspector.error = if let Some(edit) = &inspector.edit {
            edit.apply(app, element).err()
        } else if let Some(add) = &inspector.add_property {
            add.apply(app, element).err()
        } else {
            inspector.picker.apply(app, element).err()
        };
        if inspector.error.is_none() {
            inspector.edit = None;
            inspector.add_property = None;
            if let Some(model) = app.session.doc.ifc.model().cloned()
                && let Some(now) = model.elements.iter().find(|element| element.global_id.as_str() == inspector.id)
            {
                inspector.picker = Picker::new(now, &model);
            }
        }
    } else if action == ui_kit::Action::Cancel {
        inspector.edit = None;
        inspector.add_property = None;
        inspector.picker = Picker::new(element, model);
        inspector.error = None;
    }
    app.ifc_properties = Some(inspector);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{context_menu, scenario::Harness};
    use solidcraft_engine::doc::ifc::IfcData;
    use solidcraft_ifc::{ElementClass, GlobalId, IfcModel, Quantity, QuantitySet, QuantityValue};

    #[test]
    fn inspector_computes_shape_measurements_and_keeps_imported_quantities() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "Wall shape"})).unwrap();
        let id = GlobalId::from_u128(31);
        let id_text = id.as_str().to_owned();
        let mut wall = Element::new(id, "Wall", ElementClass::Wall);
        wall.bodies = vec!["Wall shape".into()];
        wall.quantity_sets = vec![QuantitySet {
            name: "Qto_WallBaseQuantities".into(),
            quantities: vec![Quantity { name: "NetVolume".into(), value: QuantityValue::VolumeMm3(5400.0) }],
        }];
        h.app.session.doc_mut().ifc = IfcData::new(IfcModel { elements: vec![wall], ..Default::default() });

        open(&mut h.app, &json!({"id": id_text}));
        h.frames(3);

        let inspector = h.app.ifc_properties.as_ref().unwrap();
        let measurement = &inspector.geometry.as_ref().unwrap()[0];
        let bounds = measurement.bbox.as_ref().unwrap();
        assert_eq!((bounds.max[0] - bounds.min[0], bounds.max[1] - bounds.min[1], bounds.max[2] - bounds.min[2]), (10.0, 20.0, 30.0));
        assert_eq!(measurement.area_mm2, Some(2200.0));
        assert_eq!(measurement.volume_mm3, Some(6000.0));
        assert!(h.widget("Geometry (calculated from shape)").is_some());
        assert!(h.widget("10 mm × 20 mm × 30 mm").is_some());
        assert!(h.widget("2200 mm²").is_some());
        assert!(h.widget("6000 mm³").is_some());
        assert!(h.widget("Qto_WallBaseQuantities").is_some());
    }

    #[test]
    fn body_menu_edits_the_linked_ifc_element_and_undo_restores_it() {
        let mut h = Harness::new();
        let body = "Glass";
        h.app.run("solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": body})).unwrap();
        let menu = |app: &SolveApp| context_menu::entries(app, &context_menu::Target::Body { name: body.into() });
        assert!(menu(&h.app).iter().all(|i| i.id != "ui.ifcProperties"));
        let mut window = Element::new(GlobalId::from_u128(17), "W-17", ElementClass::Window);
        window.predefined_type = Some("SKYLIGHT".into());
        window.bodies = vec!["Frame".into(), body.into()];
        window.pset_mut("Pset_WindowCommon").set("External", PValue::Bool(false));
        h.app.session.doc_mut().ifc = IfcData::new(IfcModel { elements: vec![window], ..Default::default() });
        let entries = menu(&h.app);
        let at = entries.iter().position(|i| i.id == "ui.properties").unwrap();
        assert_eq!(entries[at + 1].id, "ui.ifcProperties");
        context_menu::run_item(&mut h.app, &entries[at + 1], egui::Pos2::ZERO);
        h.frames(3);
        assert!(h.widget("Window (IfcWindow)").is_some(), "the element's class, not its name or the selected body's");
        assert!(h.widget("SKYLIGHT").is_some());
        assert!(h.widget(&format!("Pset_WindowCommon · {}", tr!("ifc.pset.custom"))).is_some());
        let read = |h: &mut Harness| h.app.run("ifc.element", json!({"body": body})).unwrap()["properties"]["Pset_WindowCommon"]["External"].clone();
        for action in ["Cancel", "Apply"] {
            for label in ["Edit", "External", action] {
                h.step(&json!({"widget": label})).unwrap();
                h.frames(2);
            }
            assert_eq!(read(&mut h), json!(action == "Apply"));
        }
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(read(&mut h), json!(false));
        h.app.run("file.new", json!({})).unwrap();
        assert!(h.app.ifc_properties.is_none());
    }

    /// With "Keep dialogs and tools open when switching designs" the inspector stays with its
    /// design, as Parameters and Design Properties do (#26352); without it a switch closes it.
    #[test]
    fn the_inspector_stays_with_its_design_with_the_preference() {
        let mut h = Harness::new();
        h.app.preferences.keep_work_on_tab_switch = true;
        let id = GlobalId::from_u128(43);
        let id_text = id.as_str().to_owned();
        h.app.session.doc_mut().ifc = IfcData::new(IfcModel { elements: vec![Element::new(id, "Wall", ElementClass::Wall)], ..Default::default() });
        open(&mut h.app, &json!({"id": id_text}));
        crate::documents::new_design(&mut h.app);
        assert!(h.app.ifc_properties.is_none(), "the inspector stays with the first design");
        crate::documents::switch(&mut h.app, 0);
        assert_eq!(h.app.ifc_properties.as_ref().map(|i| i.id.as_str()), Some(id_text.as_str()));
        h.app.preferences.keep_work_on_tab_switch = false;
        crate::documents::switch(&mut h.app, 1);
        crate::documents::switch(&mut h.app, 0);
        assert!(h.app.ifc_properties.is_none(), "without the preference a switch closes it");
    }

    #[test]
    fn editing_preserves_measure_units_padded_names_and_concurrent_changes() {
        let mut h = Harness::new();
        let mut wall = Element::new(GlobalId::from_u128(19), "Wall", ElementClass::Wall);
        let set = " Sizes ";
        let name = " Width ";
        wall.pset_mut(set).set(name, PValue::LengthMm(120.0));
        wall.pset_mut("Sizes").set("Width", PValue::Integer(3));
        let mut edit = Edit::new(set, &wall.psets[0].properties[0], Vec::new());
        h.app.session.doc_mut().ifc = IfcData::new(IfcModel { elements: vec![wall], ..Default::default() });
        let apply = |edit: &Edit, h: &mut Harness| {
            let data = h.app.session.doc.ifc.clone();
            edit.apply(&mut h.app, &data.model().unwrap().elements[0])
        };
        let before = h.app.session.undo.len();
        edit.input = Input::Text("NaN".into());
        assert!(apply(&edit, &mut h).is_err());
        assert_eq!(h.app.session.undo.len(), before);
        edit.input = Input::Text("125,75".into());
        apply(&edit, &mut h).unwrap();
        let wall = h.app.session.doc.ifc.element_of_body("Wall").unwrap();
        assert_eq!(wall.psets[0].get(name), Some(&PValue::LengthMm(125.75)));
        assert_eq!(wall.psets[1].get("Width"), Some(&PValue::Integer(3)));
        edit.input = Input::Text("130".into());
        assert!(apply(&edit, &mut h).is_err(), "a stale field must not overwrite the new value");
        assert_eq!(h.app.session.undo.len(), before + 1);
    }

    #[test]
    fn adding_a_standard_enumeration_requires_a_valid_choice_and_undoes() {
        use solidcraft_ifc::catalog::Classification;

        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "Wall"})).unwrap();
        let mut wall = Element::new(GlobalId::from_u128(29), "Wall", ElementClass::Wall);
        wall.bodies = vec!["Wall".into()];
        wall.classification = Some(Classification {
            schema: IfcVersion::Ifc4,
            entity: "IfcWall".into(),
            subtype: None,
            object_type: None,
            assigned: false,
            required_attributes: Default::default(),
        });
        h.app.session.doc_mut().ifc = IfcData::new(IfcModel { elements: vec![wall], ..Default::default() });
        let data = h.app.session.doc.ifc.clone();
        let element = data.model().unwrap().elements.first().unwrap();
        let property = pset_catalog::for_class(IfcVersion::Ifc4, "IfcWall")
            .find(|set| set.name == "Pset_WallCommon")
            .unwrap()
            .properties
            .iter()
            .find(|property| property.name == "Status")
            .unwrap();
        let mut add = AddProperty::new("Pset_WallCommon", property);
        assert!(add.value().is_err());
        add.choice = "EXISTING".into();
        assert_eq!(add.value().unwrap(), json!("EXISTING"));
        let undo_before = h.app.session.undo.len();
        add.apply(&mut h.app, element).unwrap();
        assert_eq!(h.app.session.doc.ifc.element_of_body("Wall").unwrap().psets[0].get("Status"), Some(&PValue::Text("EXISTING".into())));
        assert_eq!(h.app.session.undo.len(), undo_before + 1);
        h.app.run("edit.undo", json!({})).unwrap();
        assert!(h.app.session.doc.ifc.element_of_body("Wall").unwrap().psets.is_empty());
    }

    #[test]
    fn picker_filters_classes_and_subtypes_then_cancels_or_applies_atomically() {
        let mut h = Harness::new();
        let wall = Element::new(GlobalId::from_u128(23), "W-23", ElementClass::Wall);
        let id = wall.global_id.as_str().to_owned();
        h.app.session.doc_mut().ifc = IfcData::new(IfcModel { elements: vec![wall], ..Default::default() });
        open(&mut h.app, &json!({"id":id}));
        h.frames(3);
        let before = h.app.session.undo.len();
        for action in ["Cancel", "Apply"] {
            for step in [
                json!({"widget":"Wall (IfcWall)"}),
                json!({"text":"PipeSegment"}),
                json!({"key":"Enter"}),
                json!({"widget":"Not specified"}),
                json!({"text":"RIGID"}),
                json!({"key":"Enter"}),
                json!({"widget":action}),
            ] {
                h.step(&step).unwrap();
                h.frames(3);
            }
            let element = h.app.session.doc.ifc.element(&id).unwrap();
            if action == "Cancel" {
                assert!(element.classification.is_none());
                assert_eq!(h.app.session.undo.len(), before);
            } else {
                assert_eq!(element.classification.as_ref().unwrap().entity, "IfcPipeSegment");
                assert_eq!(element.predefined_type.as_deref(), Some("RIGIDSEGMENT"));
                assert_eq!(h.app.session.undo.len(), before + 1);
            }
        }
    }
}
