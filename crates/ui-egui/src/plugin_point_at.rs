//! Host-owned guidance: plugins name controls, never coordinates or input events.
use crate::SolveApp;

pub(crate) fn response(app: &mut SolveApp, ui: &egui::Ui, target: &str, response: &egui::Response) {
    region(app, ui, target, response.rect, response.clicked() || response.drag_started());
}

pub(crate) fn region(app: &mut SolveApp, ui: &egui::Ui, target: &str, rect: egui::Rect, acted: bool) {
    let owners: Vec<_> = app.session.plugin_point_at_targets().into_iter().filter(|(_, _, control)| control == target).collect();
    if owners.is_empty() {
        return;
    }
    if acted {
        for (plugin, _, _) in owners {
            app.session.clear_plugin_point_at(&plugin);
        }
    } else if ui.is_rect_visible(rect) {
        let tokens = solidcraft_theme::Tokens::get();
        let radius = tokens.control_radius;
        ui.painter().add(crate::ui_kit::CardSurface(tokens).focus(rect, radius));
    }
}

pub(crate) fn context_response(app: &mut SolveApp, ctx: &egui::Context, target: &str, response: &egui::Response) {
    let owners: Vec<_> = app.session.plugin_point_at_targets().into_iter().filter(|(_, _, control)| control == target).collect();
    if owners.is_empty() {
        return;
    }
    if response.clicked() || response.drag_started() {
        for (plugin, _, _) in owners {
            app.session.clear_plugin_point_at(&plugin);
        }
    } else {
        let tokens = solidcraft_theme::Tokens::get();
        let radius = tokens.control_radius;
        ctx.layer_painter(response.layer_id).add(crate::ui_kit::CardSurface(tokens).focus(response.rect, radius));
    }
}
