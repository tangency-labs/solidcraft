//! Touch presentation of the same status description as the desktop bar.
//! A horizontal strip keeps every readout reachable without shrinking the actions.
use crate::{Container, Edge, Surface};
use egui::{FontId, Rect, Sense, pos2, vec2};
use solidcraft_theme::Tokens;
use solidcraft_ui_intent::{Act, Action, Availability, Described, InstanceEpoch, Intent, IntentSink, Node, NodeKind, Phase};

use super::super::text::resolve;

pub fn target_size() -> f32 {
    Tokens::get().space_24 * 2.0
}

/// Shared with the host's workspace reservation, including room for the scroll bar.
pub fn height() -> f32 {
    target_size() + Tokens::get().space_8 * 2.0
}

pub fn show(ui: &mut egui::Ui, described: &Described, sink: &IntentSink, spoken: &dyn Fn(&str, &str) -> Option<String>) -> Rect {
    let t = Tokens::get();
    let host = Container::new(ui.ctx(), Surface::ApplicationBar);
    let panel = host.edge("sc_status_bar", Edge::Bottom).exact_size(height()).show_separator_line(false);
    let response = host
        .show_edge(ui, panel, host.edge_frame(t.toolbar), |ui| {
            let r = ui.max_rect();
            ui.painter().hline(r.x_range(), r.top() + 0.5, t.primary_border(t.border));
            let NodeKind::Group { children, .. } = &described.root.kind else { return };
            ui.scope_builder(egui::UiBuilder::new().max_rect(r.shrink(t.space_4)), |ui| {
                let scroll = &mut ui.spacing_mut().scroll;
                scroll.floating = false;
                scroll.bar_width = t.space_8;
                scroll.bar_inner_margin = 0.0;
                scroll.bar_outer_margin = 0.0;
                egui::ScrollArea::horizontal()
                    .id_salt(("touch-status", &described.module, described.instance.instance))
                    .auto_shrink([false, false])
                    .min_scrolled_width(0.0)
                    .max_height(target_size() + t.space_8)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.x = t.space_8;
                        ui.horizontal(|ui| {
                            for node in children {
                                match &node.kind {
                                    NodeKind::Action(action) if action.availability != Availability::Hidden => {
                                        let response = action_button(ui, &described.instance, node, action, spoken);
                                        if response.clicked()
                                            && action.availability == Availability::Enabled
                                            && let Err(error) = sink.post(Intent {
                                                node: node.id.clone(),
                                                instance: described.instance.clone(),
                                                act: Act::Activate,
                                                phase: Phase::Commit,
                                            })
                                        {
                                            log::warn!("Status action {}: {error}", node.id);
                                        }
                                    }
                                    NodeKind::StatusItem { value, .. } => readout(ui, &described.instance, node, &resolve(value)),
                                    _ => {}
                                }
                            }
                        });
                    });
            });
        })
        .response;
    solidcraft_ui_registry::publish_target("status:bar", response.rect);
    response.rect
}

fn publish(ui: &egui::Ui, node: &Node, rect: Rect) {
    let visible = rect.intersect(ui.clip_rect());
    if !visible.is_positive() {
        return;
    }
    let handle = match node.id.as_str() {
        "status/units" => "status:units",
        "status/navigation" => "status:navigation",
        "status/feature" => "status:editing",
        "status/sketch" => "status:sketch",
        id => id,
    };
    solidcraft_ui_registry::publish_target(handle, visible);
    solidcraft_ui_registry::publish_target(&format!("intent:{}", node.id), visible);
}

fn action_button(
    ui: &mut egui::Ui,
    instance: &InstanceEpoch,
    node: &Node,
    action: &Action,
    spoken: &dyn Fn(&str, &str) -> Option<String>,
) -> egui::Response {
    let t = Tokens::get();
    let text = resolve(&action.label);
    let label = spoken(node.id.as_str(), &text).unwrap_or_else(|| text.clone());
    let enabled = action.availability == Availability::Enabled;
    let colour = if enabled { t.text } else { t.text_dim };
    let galley = ui.painter().layout_no_wrap(text, FontId::proportional(t.font_body), colour);
    let chevron = t.space_12;
    let width = (galley.size().x + t.space_8 * 3.0 + chevron).max(target_size());
    let (_, rect) = ui.allocate_space(vec2(width, target_size()));
    let response = ui.add_enabled_ui(enabled, |ui| ui.interact(rect, super::super::widget_id(instance, &node.id), Sense::click())).inner;
    let selected = action.pressed || action.checked == Some(true);
    ui.painter().rect_filled(rect, t.control_radius, if selected { t.selected_bg } else { t.input_fill() });
    if response.has_focus() {
        ui.painter().add(crate::actions::native_button_focus(ui, &response, rect));
    }
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    let rise = egui::galley_cap_ink_rise(ui.painter(), &galley);
    let text_rect = egui::Align2::LEFT_CENTER.anchor_size(rect.left_center() + vec2(t.space_8, 0.0), galley.size());
    ui.painter().galley(text_rect.min - vec2(0.0, rise), galley, colour);
    let arrow = Rect::from_center_size(pos2(rect.right() - t.space_8 - chevron / 2.0, rect.center().y), vec2(chevron, chevron));
    crate::dropdown_indicator(ui.painter(), arrow, t.text_dim);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, &label));
    ui.ctx().accesskit_node_builder(response.id, |n| {
        n.set_label(&label);
        if let Some(checked) = action.checked {
            n.set_toggled(checked.into());
        }
        if let Availability::Disabled(reason) = &action.availability {
            n.set_description(resolve(reason));
        } else if let Some(help) = &action.help {
            n.set_description(resolve(help));
        }
    });
    publish(ui, node, rect);
    response
}

fn readout(ui: &mut egui::Ui, instance: &InstanceEpoch, node: &Node, text: &str) {
    let t = Tokens::get();
    let dot = node.hints.tint.as_ref().map(|solidcraft_ui_intent::Tint(ramp)| super::status_line::colour(&t, &ramp.0));
    let colour = dot.unwrap_or(t.text_dim);
    let galley = ui.painter().layout_no_wrap(text.to_owned(), FontId::proportional(t.font_body), colour);
    let inset = t.space_8 + if dot.is_some() { t.space_8 + t.space_6 } else { 0.0 };
    let (_, rect) = ui.allocate_space(vec2(galley.size().x + inset + t.space_8, target_size()));
    let response = ui.interact(rect, super::super::widget_id(instance, &node.id), Sense::hover());
    t.secondary_vline(ui.painter(), rect.left(), (rect.top() + t.space_8)..=(rect.bottom() - t.space_8), t.border);
    if let Some(dot) = dot {
        ui.painter().circle_filled(pos2(rect.left() + t.space_8 + t.space_4, rect.center().y), t.space_3 + 0.5, dot);
    }
    let rise = egui::galley_cap_ink_rise(ui.painter(), &galley);
    let text_rect = egui::Align2::LEFT_CENTER.anchor_size(rect.left_center() + vec2(inset, 0.0), galley.size());
    ui.painter().galley(text_rect.min - vec2(0.0, rise), galley, colour);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
    publish(ui, node, rect);
}
