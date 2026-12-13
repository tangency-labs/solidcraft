//! Classic status line. Children are ordered from the trailing edge inwards.
use crate::{BackingTooltipExt as _, Container, Edge, Surface};
use egui::{Color32, FontId, Rect, Sense, pos2, vec2};
use solidcraft_theme::Tokens;
use solidcraft_ui_intent::{Act, Action, Availability, Described, Intent, IntentSink, Node, NodeKind, Phase};

use super::super::text::resolve;

pub const HEIGHT: f32 = 24.0;

pub fn colour(t: &Tokens, tint: &str) -> Color32 {
    match tint {
        "error" => t.error,
        "sketch" => t.sketch,
        "sketch_fixed" => t.sketch_fixed,
        _ => t.text_dim,
    }
}

/// `spoken` gives the host's accessible name for a menu item from its node id and shown text;
/// the kit names none of the host's messages itself.
pub fn show(ui: &mut egui::Ui, described: &Described, sink: &IntentSink, spoken: &dyn Fn(&str, &str) -> Option<String>) -> Rect {
    let t = Tokens::get();
    let host = Container::new(ui.ctx(), Surface::ApplicationBar);
    let panel = host.edge("sc_status_bar", Edge::Bottom).exact_size(HEIGHT).show_separator_line(false);
    let response = host
        .show_edge(ui, panel, host.edge_frame(t.toolbar), |ui| {
            let r = ui.max_rect();
            ui.painter().hline(r.x_range(), r.top() + 0.5, t.primary_border(t.border));
            let NodeKind::Group { children, .. } = &described.root.kind else { return };
            let mut right = r.right() - t.space_6;
            for node in children {
                match &node.kind {
                    _ if *super::super::text::availability(node) == Availability::Hidden => {}
                    NodeKind::Action(action) => {
                        let (button, clicked) = menu_button(ui, right, node, action, spoken);
                        if clicked
                            && let Err(error) = sink.post(Intent {
                                node: node.id.clone(),
                                instance: described.instance.clone(),
                                act: Act::Activate,
                                phase: Phase::Commit,
                            })
                        {
                            log::warn!("Status action {}: {error}", node.id);
                        }
                        right = button.left() - if node.id.as_str() == "status/units" { t.space_4 } else { t.space_6 };
                    }
                    NodeKind::StatusItem { value, .. } => {
                        let Some(rect) = item(ui, right, node, resolve(value)) else { break };
                        right = rect.left();
                    }
                    _ => {}
                }
            }
        })
        .response;
    solidcraft_ui_registry::publish_target("status:bar", response.rect);
    response.rect
}

fn item(ui: &mut egui::Ui, right: f32, node: &Node, text: String) -> Option<Rect> {
    let t = Tokens::get();
    let r = ui.max_rect();
    let painter = ui.painter();
    let dot = node.hints.tint.as_ref().map(|solidcraft_ui_intent::Tint(ramp)| colour(&t, &ramp.0));
    let colour = dot.unwrap_or(t.text_dim);
    let galley = painter.layout_no_wrap(text.clone(), FontId::proportional(t.font_body), colour);
    let dot_width = if dot.is_some() { t.space_8 + t.space_6 } else { 0.0 };
    let rule = right - t.space_6;
    let left = rule - t.space_6 - (dot_width + galley.size().x);
    if left < r.left() + t.space_8 {
        return None;
    }
    t.secondary_vline(painter, rule, (r.top() + t.space_6)..=(r.bottom() - t.space_6), t.border);
    let item = Rect::from_min_max(pos2(left, r.top()), pos2(rule - t.space_6, r.bottom()));
    if let Some(dot) = dot {
        painter.circle_filled(pos2(item.left() + t.space_4, item.center().y), t.space_3 + 0.5, dot);
    }
    let rise = egui::galley_cap_ink_rise(painter, &galley);
    painter.galley(pos2(item.left() + dot_width, item.center().y - galley.size().y / 2.0 - rise), galley, colour);
    let handle = match node.id.as_str() {
        "status/feature" => "status:editing",
        "status/sketch" => "status:sketch",
        id => id,
    };
    ui.interact(item, egui::Id::unique(handle), Sense::hover()).widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &text));
    solidcraft_ui_registry::publish_target(handle, item);
    Some(item)
}

fn menu_button(ui: &mut egui::Ui, right: f32, node: &Node, action: &Action, spoken: &dyn Fn(&str, &str) -> Option<String>) -> (Rect, bool) {
    let text = resolve(&action.label);
    let handle = match node.id.as_str() {
        "status/units" => "status:units",
        "status/navigation" => "status:navigation",
        id => id,
    };
    let label = spoken(node.id.as_str(), &text).unwrap_or_else(|| text.clone());
    let t = Tokens::get();
    let r = ui.max_rect();
    let painter = ui.painter();
    let enabled = *super::super::text::availability(node) == Availability::Enabled;
    let colour = if enabled { t.text } else { t.text_dim };
    let galley = painter.layout_no_wrap(text, FontId::proportional(t.font_body), colour);
    let chevron = t.space_10;
    let width = t.space_6 + galley.size().x + t.space_4 + chevron + t.space_6;
    let button = Rect::from_min_max(pos2(right - width, r.top() + t.space_3), pos2(right, r.bottom() - t.space_3));
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let response = ui.interact(button, egui::Id::unique(("sc_status_menu", handle)), sense);
    if enabled && (response.hovered() || action.pressed) {
        painter.rect_filled(button, t.control_radius, t.hover);
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let text_at = pos2(button.left() + t.space_6, button.center().y - galley.size().y / 2.0 - egui::galley_cap_ink_rise(painter, &galley));
    painter.galley(text_at, galley, colour);
    let chevron_rect = Rect::from_center_size(pos2(button.right() - t.space_6 - chevron / 2.0, button.center().y), vec2(chevron, chevron));
    crate::dropdown_indicator(painter, chevron_rect, t.text_dim);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, &label));
    solidcraft_ui_registry::publish_target(handle, button);
    let tip = super::super::text::reason(super::super::text::availability(node)).or_else(|| super::super::text::help(node).map(resolve));
    let response = if let Some(tip) = tip { response.backing_on_hover_text(tip) } else { response };
    (button, enabled && response.clicked())
}
