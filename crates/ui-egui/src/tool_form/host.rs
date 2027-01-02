//! Desktop placement and presentation of a tool's portable title and completion actions.
use crate::ui_kit;
pub(crate) use solidcraft_ui_intent::tool::{SecondaryAction, ToolActions, ToolHeader};

pub(crate) struct ToolHost<'a> {
    pub panel: ui_kit::Panel<'a>,
    pub apply_help: Option<&'a str>,
    header: ToolHeader<'a>,
    actions: ToolActions<'a>,
    drag_key: &'a str,
    moved: egui::Vec2,
    docked: egui::Pos2,
    session: Option<(&'a str, u64)>,
}

impl<'a> ToolHost<'a> {
    /// Present a command form in a floating window with its own remembered placement.
    pub fn window(
        ctx: &egui::Context,
        id: egui::Id,
        session: (&str, u64),
        header: ToolHeader<'a>,
        actions: ToolActions<'a>,
        body: impl FnOnce(&mut egui::Ui),
    ) -> (bool, ui_kit::Action) {
        let accept = actions.can_accept();
        super::adapter::show(ctx, session.0, Some(session.1), header, actions, || {
            ui_kit::Window::new(id, header.icon, header.title)
                .fields()
                .actions(actions.accept.unwrap_or_default(), actions.cancel, actions.secondary.map(SecondaryAction::label))
                .apply_enabled(accept)
                .show(ctx, accept, body)
        })
    }

    pub fn new(
        panel: ui_kit::Panel<'a>,
        header: ToolHeader<'a>,
        actions: ToolActions<'a>,
        drag_key: &'a str,
        moved: egui::Vec2,
        docked: egui::Pos2,
    ) -> Self {
        Self {
            panel: panel.actions(actions.accept.unwrap_or_default(), actions.cancel),
            header,
            actions,
            drag_key,
            moved,
            docked,
            session: None,
            apply_help: None,
        }
    }

    pub fn session(mut self, key: &'a str, epoch: u64) -> Self {
        self.session = Some((key, epoch));
        self
    }

    fn capture<R>(&self, ctx: &egui::Context, body: impl FnOnce() -> R) -> R {
        if let Some((key, epoch)) = self.session {
            super::adapter::show(ctx, key, Some(epoch), self.header, self.actions, body)
        } else {
            let key = format!("tool:card:{:x}", egui::Id::unique(self.drag_key).value());
            super::adapter::show(ctx, &key, None, self.header, self.actions, body)
        }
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
        self.capture(&ui.ctx().clone(), || {
            let show = |ui: &mut egui::Ui| self.panel.feature_impl(ui, self.heading(), self.actions.applying, self.actions.valid, folded, body);
            match self.apply_help {
                Some(help) => ui_kit::with_apply_help(ui, help, show),
                None => show(ui),
            }
        })
    }

    /// The same with a message held in view between the form and the actions, and an optional
    /// diagram of a fixed height under it.
    pub fn with_notice(
        &self,
        ui: &mut egui::Ui,
        folded: Option<&mut bool>,
        body: impl FnOnce(&mut egui::Ui) -> ui_kit::ComputeStatus,
        notice: (egui::IdSalt, impl FnOnce(&mut egui::Ui, bool)),
        diagram: Option<(f32, impl FnOnce(&mut egui::Ui))>,
    ) -> (bool, ui_kit::Action) {
        self.capture(&ui.ctx().clone(), || {
            self.panel.feature_with_notice(ui, self.heading(), (self.actions.applying, self.actions.valid), folded, body, notice, diagram)
        })
    }
}
