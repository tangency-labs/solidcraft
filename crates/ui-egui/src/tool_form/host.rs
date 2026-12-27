//! Desktop placement and presentation of a tool's portable title and completion actions.
use crate::ui_kit;
pub(crate) use solidcraft_ui_intent::tool::{SecondaryAction, ToolActions, ToolHeader};

pub(crate) struct ToolHost<'a> {
    pub panel: ui_kit::Panel<'a>,
    header: ToolHeader<'a>,
    actions: ToolActions<'a>,
    drag_key: &'a str,
    moved: egui::Vec2,
    docked: egui::Pos2,
}

impl<'a> ToolHost<'a> {
    /// Present a command form in a floating window with its own remembered placement.
    pub fn window(
        ctx: &egui::Context,
        id: egui::Id,
        header: ToolHeader<'a>,
        actions: ToolActions<'a>,
        body: impl FnOnce(&mut egui::Ui),
    ) -> (bool, ui_kit::Action) {
        let accept = actions.can_accept();
        ui_kit::Window::new(id, header.icon, header.title)
            .fields()
            .actions(actions.accept.unwrap_or_default(), actions.cancel, actions.secondary.map(SecondaryAction::label))
            .apply_enabled(accept)
            .show(ctx, accept, body)
    }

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
            apply_label: self.actions.secondary.map(SecondaryAction::label),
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

    /// [`Self::show`] with `head` between the title and the body, where it doesn't scroll.
    pub fn with_head(
        &self,
        ui: &mut egui::Ui,
        head: impl FnOnce(&mut egui::Ui),
        body: impl FnOnce(&mut egui::Ui) -> ui_kit::ComputeStatus,
    ) -> (bool, ui_kit::Action) {
        self.panel.feature_with_head(ui, self.heading(), (self.actions.applying, self.actions.valid), head, body)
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
