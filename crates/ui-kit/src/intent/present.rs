use super::intent::*;
pub use super::roles::{command_search, notices, selection_filter, status_line, touch_status_line, view_navigation, viewport_overlay};
pub use super::text::resolve;
use super::text::{availability, label, reason, tone};
use super::{PresentationState, Presenter, widget_id};
use crate::BackingTooltipExt as _;
use egui::{Ui, UiBuilder, accesskit::Role as AccessRole};
pub use solidcraft_ui_intent as ui_intent;

/// Draw a snapshot in the caller's surface. All input leaves through the host's ordered sink.
pub fn present(ui: &mut Ui, described: &Described, state: &mut PresentationState, sink: &IntentSink) {
    let _labels = solidcraft_ui_text::resolved_labels();
    let (state, focus_request) = state.module(&described.module, described.instance.instance);
    state.measured.clear();
    state.widgets.clear();
    state.visible_rows.clear();
    let mut host = Presenter { instance: &described.instance, sink, state, focus_request, focus_order: Vec::new(), reveals: Vec::new() };
    crate::scope(ui, |ui| host.node(ui, &described.root));
    let finished: Vec<_> = host
        .state
        .edits
        .extract_if(|id, _| !host.state.measured.contains_key(id))
        .filter_map(|(id, edit)| edit.completion.map(|(value, phase)| (id, value, phase)))
        .collect();
    for (id, value, phase) in finished {
        host.post(&id, Act::Set(value), phase);
    }
    let now = ui.input(|i| i.time);
    for (attention, target) in std::mem::take(&mut host.reveals) {
        if let Some(rect) = host.state.measured.get(&target).filter(|r| ui.is_rect_visible(**r)) {
            let start = *host.state.attention.entry(attention).or_insert(now);
            let strength = (1.0 - (now - start) as f32).clamp(0.0, 1.0);
            if strength == 0.0 {
                continue;
            }
            crate::ribbon::paint_reveal(ui.painter(), *rect, &solidcraft_theme::TabAccent::current(ui.ctx()), strength, true);
            ui.ctx().request_repaint();
        }
    }
    host.state.attention.retain(|id, _| host.state.measured.contains_key(id));
    let left: Vec<NodeId> = host.state.drags.keys().filter(|id| !host.state.measured.contains_key(*id)).cloned().collect();
    for id in left {
        if let Some(data) = host.state.drags.remove(&id) {
            host.post(&id, Act::Set(data.value), Phase::Commit);
        }
    }
    host.state.open_menus.retain(|id| host.state.measured.contains_key(id));
}

impl Presenter<'_> {
    pub(super) fn children(&mut self, ui: &mut Ui, children: &[Node]) {
        for child in children {
            self.node(ui, child);
        }
    }

    pub(super) fn node(&mut self, ui: &mut Ui, node: &Node) {
        let available = availability(node);
        if matches!(available, Availability::Hidden) {
            return;
        }
        let id = widget_id(self.instance, &node.id);
        let title = label(node);
        // A field's editor uses the node ID itself for its caret and IME composition.
        // Composite controls allocate their individual widgets inside the stable node scope.
        let scope_id = if matches!(node.kind, NodeKind::Value(_)) { id.with("scope") } else { id };
        // Anchor the node at the row's current leading edge, including rows packed from the right.
        let scope = UiBuilder::new().scope_id(scope_id).layout(egui::Layout::top_down(ui.layout().horizontal_placement()));
        let mut modal_rect = None;
        let drawn = ui.scope_builder(scope, |ui| {
            if matches!(available, Availability::Disabled(_)) {
                ui.disable();
            }
            match &node.kind {
                NodeKind::Group { purpose, children, .. } => self.group(ui, node, *purpose, &title, children),
                NodeKind::Modal { children, .. } => {
                    let frame = crate::Panel::card_frame(ui.ctx()).inner_margin(solidcraft_theme::Tokens::get().space_12);
                    let enabled = ui.is_enabled();
                    let modal = crate::Container::new(ui.ctx(), crate::Surface::Window).modal(id.with("modal")).frame(frame).show(ui.ctx(), |ui| {
                        if !enabled {
                            ui.disable();
                        }
                        ui.ctx().accesskit_node_builder(ui.unique_id(), |n| {
                            n.set_role(AccessRole::Dialog);
                            n.set_label(&title);
                            n.set_modal();
                        });
                        crate::section_heading(ui, &title);
                        self.focus_scope(ui, children, true);
                    });
                    modal_rect = Some(modal.response.rect);
                    if modal.should_close() {
                        self.post(&node.id, Act::Dismiss, Phase::Commit);
                    }
                }
                NodeKind::FocusScope { children } => self.focus_scope(ui, children, false),
                NodeKind::Text { role, .. } => {
                    let key = node.id.as_str();
                    let style = match role {
                        TextRole::Heading => crate::Text::Heading(key),
                        TextRole::Body => crate::Text::Inline,
                        TextRole::Note => crate::Text::Note(key),
                        TextRole::Hint | TextRole::Caption => crate::Text::Hint(key),
                    };
                    let r = crate::text(ui, &title, style);
                    if *role == TextRole::Heading {
                        semantics(&r, AccessRole::Heading, &title);
                    }
                }
                NodeKind::Readout { value, .. } => {
                    crate::value_row(ui, &title, &resolve(value));
                }
                NodeKind::Action(action) => self.action(ui, node, action, &title),
                NodeKind::ActionSet { purpose, children, .. } => self.action_set(ui, node, purpose, &title, children),
                NodeKind::Menu { children, icon, .. } => self.menu(ui, node, children.iter(), &title, icon.as_ref(), false),
                NodeKind::Separator => crate::divider(ui, node.id.as_str()),
                NodeKind::Value(value) => self.value(ui, node, value, &title),
                NodeKind::Collection(collection) => self.collection(ui, node, collection),
                NodeKind::Feed { entries } => {
                    ui.vertical(|ui| self.children(ui, entries));
                }
                NodeKind::Notice { severity, actions, .. } => {
                    let band = match severity {
                        Severity::Info => crate::AssistantTone::Neutral,
                        Severity::Warning => crate::AssistantTone::Warning,
                        Severity::Error => crate::AssistantTone::Error,
                    };
                    crate::banner(ui, band, |ui| {
                        ui.vertical(|ui| {
                            let r = crate::status_line(ui, &title, tone(*severity));
                            semantics(&r, AccessRole::Alert, &title);
                            self.action_row(ui, node, actions);
                        });
                    });
                }
                NodeKind::StatusItem { value, severity, .. } => {
                    crate::row(ui, &title, |ui| crate::status_line(ui, &resolve(value), tone(*severity)));
                }
                NodeKind::Progress { fraction, .. } => {
                    crate::row(ui, &title, |ui| {
                        let r = crate::progress(ui, node.id.as_str(), fraction.unwrap_or_default());
                        semantics(&r, AccessRole::ProgressIndicator, &title);
                        if fraction.is_none() {
                            ui.ctx().accesskit_node_builder(r.id, |n| n.clear_numeric_value());
                        }
                    });
                }
                NodeKind::Attention { target, .. } => {
                    self.reveals.push((node.id.clone(), target.clone()));
                }
                NodeKind::Deferred { placeholder, .. } => {
                    if placeholder.is_some() {
                        crate::text(ui, &title, crate::Text::Hint(node.id.as_str()));
                    }
                }
                NodeKind::Canvas { fallback, .. } => self.node(ui, fallback),
            }
        });
        self.state.measured.insert(node.id.clone(), modal_rect.unwrap_or(drawn.response.rect));
        if let Some(reason) = reason(available) {
            drawn.response.backing_on_disabled_hover_text(reason);
        }
    }

    fn focus_scope(&mut self, ui: &mut Ui, children: &[Node], modal: bool) {
        let start = self.focus_order.len();
        ui.vertical(|ui| self.children(ui, children));
        if !modal {
            return;
        }
        let controls = &self.focus_order[start..];
        let (Some(first), Some(last)) = (controls.first(), controls.last()) else { return };
        let focused = ui.memory(|m| m.focused()).and_then(|id| ui.ctx().read_response(id));
        // Composite controls may focus their own editor in a popup. Its layer must belong
        // to an actual control in this modal, not merely be above the modal's layer.
        let popup_focus = focused.as_ref().is_some_and(|focused| {
            controls.iter().any(|id| {
                ui.ctx().read_response(*id).is_some_and(|owner| {
                    let popup = egui::Popup::default_response_id(&owner);
                    focused.layer_id == egui::LayerId::new(egui::Order::Foreground, popup) && egui::Popup::is_id_open(ui.ctx(), popup)
                })
            })
        });
        if popup_focus {
            return;
        }
        let inside = focused.as_ref().is_some_and(|r| controls.contains(&r.id) || r.layer_id == ui.layer_id());
        let tab = ui.input(|i| i.key_pressed(egui::Key::Tab).then_some(i.modifiers.shift));
        let target = ui.memory(|m| match tab {
            Some(false) if m.had_focus_last_frame(*last) => Some(*first),
            Some(true) if m.had_focus_last_frame(*first) => Some(*last),
            _ if !inside => Some(*first),
            _ => None,
        });
        if let Some(id) = target {
            let previous = ui.memory(|m| m.focused());
            let scope = ui.unique_id();
            let layer = ui.layer_id();
            ui.memory_mut(|m| {
                if tab == Some(false) && m.had_focus_last_frame(*last) {
                    // Accept egui's pending hand-off inside the modal, including single-control modals.
                    m.interested_in_focus(scope, layer);
                    m.ignore_focus(scope);
                }
                m.request_focus(id);
            });
            if previous != Some(id)
                && let Some((node, _)) = self.state.widgets.iter().find(|(_, widget)| **widget == id)
            {
                self.post(node, Act::Focus, Phase::Commit);
            }
        }
    }

    fn group(&mut self, ui: &mut Ui, node: &Node, purpose: GroupPurpose, title: &str, children: &[Node]) {
        match purpose {
            GroupPurpose::Section => {
                if !title.is_empty() {
                    crate::section_heading(ui, title);
                }
                ui.vertical(|ui| self.children(ui, children));
            }
            GroupPurpose::Disclosure => {
                let mut open = self.state.folds.get(&node.id).copied().unwrap_or(false);
                let r = ui
                    .horizontal(|ui| {
                        let size = egui::Vec2::splat(crate::row_height());
                        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                        let r = crate::disclosure_button_at(ui, rect, open, title);
                        crate::section_heading(ui, title);
                        r
                    })
                    .inner;
                if r.clicked() {
                    open = !open;
                }
                self.state.folds.insert(node.id.clone(), open);
                self.control(&node.id, &r);
                if open {
                    self.children(ui, children);
                }
            }
            GroupPurpose::Steps | GroupPurpose::Tabs => {
                let children: Vec<_> = children.iter().filter(|child| *availability(child) != Availability::Hidden).collect();
                if children.is_empty() {
                    return;
                }
                let labels: Vec<_> = children.iter().map(|child| label(child)).collect();
                let labels: Vec<_> = labels.iter().map(String::as_str).collect();
                let mut selected = children.iter().position(|c| Some(&c.id) == self.state.pages.get(&node.id)).unwrap_or_default();
                if purpose == GroupPurpose::Steps {
                    let stages = ui.horizontal(|ui| crate::StageBar::chips(ui, selected, &labels, |r| self.control(&node.id, r)));
                    selected = stages.inner.stage.unwrap_or(selected);
                    solidcraft_ui_registry::publish_target(&format!("intent:{}", node.id), stages.response.rect);
                } else {
                    let tabs = ui.scope(|ui| {
                        crate::PageSwitch::new(node.id.as_str(), &labels).show_controls(ui, &mut selected, |r| self.control(&node.id, r))
                    });
                    solidcraft_ui_registry::publish_target(&format!("intent:{}", node.id), tabs.response.rect);
                }
                if let Some(child) = children.get(selected) {
                    self.state.pages.insert(node.id.clone(), child.id.clone());
                    self.node(ui, child);
                }
            }
            GroupPurpose::Toolbar => self.action_row(ui, node, children),
            GroupPurpose::Inline => {
                ui.horizontal_wrapped(|ui| self.children(ui, children));
            }
        }
    }
}

pub(super) fn semantics(r: &egui::Response, role: AccessRole, label: &str) {
    r.ctx.accesskit_node_builder(r.id, |n| {
        n.set_role(role);
        if !label.is_empty() {
            n.set_label(label);
        }
    });
}
