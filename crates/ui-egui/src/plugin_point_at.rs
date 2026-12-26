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
    let Some(clip) = crate::ui_kit::Menu::row_paint_clip(response) else { return };
    painted_response(app, &ctx.layer_painter(response.layer_id).with_clip_rect(clip), target, response);
}

pub(crate) fn clear_target(app: &mut SolveApp, target: &str) {
    for (plugin, _, control) in app.session.plugin_point_at_targets() {
        if control == target {
            app.session.clear_plugin_point_at(&plugin);
        }
    }
}

pub(crate) fn painted_response(app: &mut SolveApp, painter: &egui::Painter, target: &str, response: &egui::Response) {
    let owners: Vec<_> = app.session.plugin_point_at_targets().into_iter().filter(|(_, _, control)| control == target).collect();
    if owners.is_empty() {
        return;
    }
    if response.clicked() || response.drag_started() {
        clear_target(app, target);
    } else if painter.clip_rect().intersects(response.rect) {
        let tokens = solidcraft_theme::Tokens::get();
        painter.add(crate::ui_kit::CardSurface(tokens).focus(response.rect, tokens.control_radius));
    }
}
