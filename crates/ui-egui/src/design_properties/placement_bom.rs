//! A single placement's bill of materials type. The Properties request owns this snapshot:
//! changing selection, editing the document or undoing an edit replaces the request.

use serde_json::{Value, json};
use solidcraft_engine::doc::{BomType, bom};

use crate::{SolveApp, ui_kit};

pub(super) struct Placement {
    path: Vec<u64>,
    names: String,
    inherited: BomType,
    own: Option<BomType>,
    linked: bool,
    reference: bool,
    inside_purchased: bool,
    suppressed: bool,
}

impl Placement {
    pub(super) fn read(app: &SolveApp, params: &Value, id: u64) -> Option<Self> {
        let doc = &app.session.doc;
        let occurrence = doc.occurrences.iter().find(|o| o.id == id)?;
        // occurrence.properties accepts a missing path only for an unambiguous placement.
        let path: Vec<u64> = match params.get("path") {
            Some(path) => serde_json::from_value(path.clone()).ok()?,
            None => {
                let mut path = doc.first_path(occurrence.parent);
                path.push(id);
                path
            }
        };
        if path.last() != Some(&id) {
            return None;
        }
        let mut parent = 0;
        let mut names = Vec::new();
        let mut components = Vec::new();
        let mut reference = false;
        let mut inside_purchased = false;
        let mut inherited = BomType::Normal;
        for next in &path {
            let item = doc.occurrences.iter().find(|o| o.id == *next && o.parent == parent)?;
            inherited = doc.components.iter().find(|c| c.id == item.component)?.metadata.bom_type();
            let effective = item.bom_type.unwrap_or(inherited);
            reference |= effective == BomType::Reference;
            inside_purchased |= *next != id && effective == BomType::Purchased;
            names.push(item.name.as_str());
            components.push(item.component);
            parent = item.component;
        }
        // A suppressed feature alone does not mean a suppressed part. Ask the report's
        // own tree, and only build one if the path contains a candidate.
        let suppressed = bom::suppressing_components(doc).any(|c| components.contains(&c)) && {
            let state = app.session.model.state();
            let tree = bom::Tree::new(doc, &state);
            components.iter().any(|&c| tree.switched_off(c))
        };
        Some(Self {
            path,
            names: names.join(" / "),
            inherited,
            own: occurrence.bom_type,
            linked: doc.link_keeping_occurrence(id).is_some(),
            reference,
            inside_purchased,
            suppressed,
        })
    }

    fn change(&self, choice: Option<BomType>) -> Option<Value> {
        if self.linked || choice == self.own {
            return None;
        }
        Some(json!({"occurrence": self.path.last()?, "path": self.path, "bom_type": choice.map_or("same_as_component", BomType::as_str)}))
    }

    pub(super) fn show(&self, ui: &mut egui::Ui, app: &SolveApp) -> Option<Value> {
        let label = |kind| match kind {
            None => tr!("bom.placement.inherit"),
            Some(BomType::Normal) => tr!("bom.placement.normal"),
            Some(BomType::Phantom) => tr!("bom.placement.phantom"),
            Some(BomType::Reference) => tr!("bom.placement.reference"),
            Some(BomType::Purchased) => tr!("bom.placement.purchased"),
            Some(BomType::Inseparable) => tr!("bom.placement.inseparable"),
        };
        ui_kit::value_row(ui, tr!("bom.placement.path"), &self.names);
        ui_kit::value_row(ui, tr!("bom.placement.component"), label(Some(self.inherited)));
        let scope = if self.linked {
            tr!("bom.placement.locked")
        } else if self.path.len() > 1 {
            tr!("bom.placement.shared")
        } else {
            tr!("bom.placement.local")
        };
        ui_kit::text(ui, scope, ui_kit::Text::Note("placement-scope"));
        let choices: Vec<_> = std::iter::once(None).chain(BomType::ALL.into_iter().map(Some)).collect();
        let labels: Vec<_> = choices.iter().copied().map(label).collect();
        let mut selected = choices.iter().position(|v| *v == self.own)?;
        ui.push_id((&app.session.document_id, &self.path), |ui| {
            ui.add_enabled_ui(!self.linked, |ui| {
                ui_kit::choice_row(ui, tr!("bom.placement.override"), "placement-bom-type", &mut selected, &labels);
            });
        });
        ui_kit::value_row(ui, tr!("bom.placement.effective"), label(Some(self.own.unwrap_or(self.inherited))));
        if self.reference {
            ui_kit::text(ui, tr!("bom.placement.excluded"), ui_kit::Text::Note("placement-reference"));
        }
        if self.inside_purchased {
            ui_kit::text(ui, tr!("bom.placement.contents"), ui_kit::Text::Note("placement-purchased"));
        }
        if self.suppressed {
            ui_kit::text(ui, tr!("bom.placement.suppressed"), ui_kit::Text::Note("placement-suppressed"));
        }
        self.change(*choices.get(selected)?)
    }
}
