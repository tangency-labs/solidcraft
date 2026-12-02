//! Desktop placement and presentation of a tool's portable title and completion actions.
use crate::ui_kit;
pub(crate) use solidcraft_panel_layout::tool::{ToolActions, ToolHeader};

pub(crate) struct ToolHost<'a> {
    pub panel: ui_kit::Panel<'a>,
    header: ToolHeader<'a>,
    actions: ToolActions<'a>,
    drag_key: &'a str,
    moved: egui::Vec2,
    docked: egui::Pos2,
}

impl<'a> ToolHost<'a> {
    pub fn new(
        panel: ui_kit::Panel<'a>,
        header: ToolHeader<'a>,
        actions: ToolActions<'a>,
        drag_key: &'a str,
        moved: egui::Vec2,
        docked: egui::Pos2,
    ) -> Self {
        Self { panel: panel.actions(actions.accept.unwrap_or_default(), actions.cancel), header, actions, drag_key, moved, docked }
    }

    fn heading(&self) -> ui_kit::FeatureOptions<'a> {
        ui_kit::FeatureOptions {
            icon: self.header.icon,
            title: self.header.title,
            drag_key: self.drag_key,
            moved: self.moved,
            docked: self.docked,
            apply_label: self.actions.apply,
        }
    }

    pub fn show(
        &self,
        ui: &mut egui::Ui,
        folded: Option<&mut bool>,
        body: impl FnOnce(&mut egui::Ui) -> ui_kit::ComputeStatus,
    ) -> (bool, ui_kit::Action) {
        self.panel.feature_impl(ui, self.heading(), self.actions.applying, self.actions.valid, folded, body)
    }

    pub fn with_diagram(
        &self,
        ui: &mut egui::Ui,
        body: impl FnOnce(&mut egui::Ui) -> ui_kit::ComputeStatus,
        diagram: (f32, impl FnOnce(&mut egui::Ui)),
    ) -> (bool, ui_kit::Action) {
        self.panel.feature_with_diagram(ui, self.heading(), (self.actions.applying, self.actions.valid), body, diagram)
    }
}
