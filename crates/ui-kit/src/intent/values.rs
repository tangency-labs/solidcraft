use super::intent::*;
use super::present::semantics;
use super::text::{reason, resolve};
use super::{Presenter, widget_id};
use crate::BackingTooltipExt as _;
use egui::{Response, Ui, accesskit::Role};

fn value_row<R>(ui: &mut Ui, id: egui::Id, title: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    crate::row(ui, title, |ui| ui.scope_builder(egui::UiBuilder::new().scope_id(id.with("value")), add).inner)
}

/// The kit's ranged widgets panic on a minimum above the maximum. `present` may get a
/// description that never went through validation, so such a value uses the plain editor.
fn reversed_bounds(ty: &ValueType) -> bool {
    match ty {
        ValueType::Number { min: Some(lo), max: Some(hi), .. } => {
            !matches!(lo.partial_cmp(hi), Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal))
        }
        ValueType::Integer { min: Some(lo), max: Some(hi) } => lo > hi,
        _ => false,
    }
}

pub(super) fn display(value: &ValueData) -> String {
    match value {
        ValueData::Number(x) | ValueData::Length(x) => x.to_string(),
        ValueData::Angle(x) => x.to_degrees().to_string(),
        ValueData::Integer(x) => x.to_string(),
        ValueData::Text(s) | ValueData::Expression(s) | ValueData::Search(s) => s.clone(),
        _ => String::new(),
    }
}

/// The draft `text` as a value of `v`'s type. Integers accept the spellings `parse_number` does
/// (spaces, "−") and are parsed exactly, never through `f64`. Lengths are millimetres; with an
/// [`crate::fields::Expressions`] host installed, a typed unit such as "1 in" is converted.
pub(super) fn parse(ctx: &egui::Context, v: &ValueNode, text: &str) -> Option<ValueData> {
    let real = || crate::parse_number(text);
    match &v.ty {
        ValueType::Number { min, max, .. } => real().filter(|x| min.is_none_or(|m| *x >= m) && max.is_none_or(|m| *x <= m)).map(ValueData::Number),
        ValueType::Integer { min, max } => {
            let digits: String = text.chars().filter(|c| !c.is_whitespace()).map(|c| if c == '\u{2212}' { '-' } else { c }).collect();
            digits.parse().ok().filter(|x| min.is_none_or(|m| *x >= m) && max.is_none_or(|m| *x <= m)).map(ValueData::Integer)
        }
        ValueType::Length => match crate::fields::expressions(ctx) {
            Some(host) => host.parse_length_mm(text, 1.0).filter(|mm| mm.is_finite()).map(ValueData::Length),
            None => real().map(ValueData::Length),
        },
        ValueType::Angle => real().map(|degrees| match v.value {
            ValueData::Angle(radians) if degrees == radians.to_degrees() => ValueData::Angle(radians),
            _ => ValueData::Angle(degrees.to_radians()),
        }),
        ValueType::Expression => Some(ValueData::Expression(text.into())),
        ValueType::Text => Some(ValueData::Text(text.into())),
        ValueType::Search => Some(ValueData::Search(text.into())),
        _ => None,
    }
}

impl Presenter<'_> {
    pub(super) fn value(&mut self, ui: &mut Ui, node: &Node, v: &ValueNode, label: &str) {
        let id = &node.id;
        match (&v.ty, &v.value) {
            (ValueType::Bool, ValueData::Bool(on)) => {
                let mut on = *on;
                let r = crate::checkbox(ui, label, &mut on);
                self.value_control(id, v, &r, label, Role::CheckBox);
                if r.changed() {
                    self.post(id, Act::Set(ValueData::Bool(on)), Phase::Commit);
                }
            }
            (ValueType::Choice { options, cardinality }, ValueData::Choice(picks)) => self.choice(ui, node, options, *cardinality, picks, label),
            (ValueType::Color, ValueData::Color([r, g, b, a])) => {
                let mut rgb = [*r, *g, *b];
                let mut opacity = f64::from(*a) / 255.0;
                let response = value_row(ui, widget_id(self.instance, id), label, |ui| crate::color_field_with_opacity(ui, &mut rgb, &mut opacity));
                self.value_control(id, v, &response, label, Role::ColorWell);
                let rgba = [rgb[0], rgb[1], rgb[2], (opacity * 255.0).round() as u8];
                if ValueData::Color(rgba) != v.value {
                    self.post(id, Act::Set(ValueData::Color(rgba)), Phase::Commit);
                }
            }
            (ValueType::Reference { .. }, ValueData::Reference(picks)) => {
                value_row(ui, widget_id(self.instance, id), label, |ui| {
                    // Reserve the trailing button's actual translated width, then fill the rest with the picks.
                    let (r, clear) = ui
                        .with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let clear =
                                (!picks.is_empty()).then(|| crate::button(ui, solidcraft_ui_text::tr_by_id("ui.clear"), crate::Button::Small));
                            (crate::selection_field(ui, &picks.join(", "), crate::Selection { active: false, filled: !picks.is_empty() }), clear)
                        })
                        .inner;
                    self.value_control(id, v, &r, label, Role::Button);
                    if r.clicked() {
                        self.post(id, Act::Activate, Phase::Commit);
                    }
                    if let Some(clear) = clear {
                        self.track_focus(id, &clear);
                        solidcraft_ui_registry::publish_target(&format!("intent:{id}:clear"), clear.rect);
                        if clear.clicked() {
                            self.post(id, Act::Set(ValueData::Reference(Vec::new())), Phase::Commit);
                        }
                    }
                });
            }
            _ if node.hints.continuous == Some(Continuous(true)) && self.slider(ui, node, v, label) => {}
            _ if self.number_at_rest(ui, node, v, label) => {}
            _ => self.edit(ui, node, v, label),
        }
    }

    fn value_control(&mut self, id: &NodeId, v: &ValueNode, r: &Response, label: &str, role: Role) {
        semantics(r, role, label);
        self.control(id, r);
        if let Some(help) = &v.help {
            r.clone().backing_on_hover_text(resolve(help));
        }
        if let Some(why) = reason(&v.availability) {
            r.clone().backing_on_disabled_hover_text(why);
        }
    }

    fn edit(&mut self, ui: &mut Ui, node: &Node, v: &ValueNode, title: &str) {
        let id = widget_id(self.instance, &node.id);
        let edit = self.state.edits.entry(node.id.clone()).or_default();
        let was_focused = edit.focused;
        if !was_focused || (!edit.live_attempt && edit.revision < v.revision) {
            edit.live_attempt = false;
            edit.buffer = display(&v.value);
            edit.original = Some(v.value.clone());
            edit.editor = Default::default();
            edit.revision = v.revision;
            // A refreshed manipulation fallback starts a new attempt.
            // Live buffers and removed fields retain their original revision.
            if let Some(attempt) = self.state.attempts.get_mut(&node.id) {
                *attempt = v.revision;
            }
        }
        edit.editor.clone().store(ui.ctx(), id);
        if !was_focused
            && ui.memory(|m| m.has_focus(id))
            && matches!(v.ty, ValueType::Number { .. } | ValueType::Integer { .. } | ValueType::Length | ValueType::Angle)
        {
            crate::select_all_text(ui.ctx(), id, &edit.buffer);
        }
        let escape = was_focused && ui.input(|i| i.key_pressed(egui::Key::Escape));
        let r = value_row(ui, id, title, |ui| match &v.ty {
            ValueType::Search => crate::search_field(ui, id, &mut edit.buffer, ""),
            ty => crate::fields::buffered_field(ui, id, &mut edit.buffer, *ty == ValueType::Expression),
        });
        edit.editor = egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
        edit.focused = r.has_focus();
        let set = parse(ui.ctx(), v, &edit.buffer);
        let lost = r.lost_focus() || (was_focused && !edit.focused);
        let original = edit.original.clone().unwrap_or_else(|| v.value.clone());
        if escape {
            edit.buffer = display(&original);
            edit.focused = false;
            r.surrender_focus();
        }
        if r.changed() && set.is_some() && v.commit != CommitPolicy::OnSubmit && self.state.attempts.contains_key(&node.id) {
            edit.live_attempt = true;
        }
        if escape || lost {
            edit.live_attempt = false;
        }
        self.value_control(&node.id, v, &r, title, Role::TextInput);
        if let Some(edit) = self.state.edits.get_mut(&node.id) {
            edit.focused = r.has_focus();
            edit.completion = (edit.focused && !escape && !lost && v.commit == CommitPolicy::OnSubmit).then(|| match &set {
                Some(value) => (value.clone(), Phase::Commit),
                None => (original.clone(), Phase::Cancel),
            });
        }
        if escape {
            self.post(&node.id, Act::Set(original), Phase::Cancel);
        } else if let Some(set) = set {
            if r.changed() && v.commit != CommitPolicy::OnSubmit {
                self.post(&node.id, Act::Set(set.clone()), Phase::Live);
            }
            if lost {
                self.post(&node.id, Act::Set(set), Phase::Commit);
            }
        } else if lost {
            self.post(&node.id, Act::Set(original), Phase::Cancel);
        }
    }

    // Let the kit render the resting value (including units, precision, count arrows and scrubbing).
    // Once it takes keyboard focus the revision-aware editor owns the unrounded draft and caret.
    fn number_at_rest(&mut self, ui: &mut Ui, node: &Node, v: &ValueNode, title: &str) -> bool {
        if reversed_bounds(&v.ty) {
            return false;
        }
        let id = widget_id(self.instance, &node.id);
        if self.wants_focus(&node.id) || ui.memory(|m| m.has_focus(id)) || self.state.edits.get(&node.id).is_some_and(|e| e.focused) {
            return false;
        }
        let current = self.state.drags.get(&node.id).map_or(&v.value, |drag| &drag.value);
        let (r, value) = match (&v.ty, current) {
            (ValueType::Number { unit, min, max, step }, ValueData::Number(x)) => {
                let mut value = *x;
                let suffix = unit.as_ref().map(|u| format!(" {u}")).unwrap_or_default();
                let r = value_row(ui, id, title, |ui| {
                    crate::number_field_preserving(ui, &mut value, min.unwrap_or(f64::MIN)..=max.unwrap_or(f64::MAX), step.unwrap_or(0.01), &suffix)
                });
                (r, ValueData::Number(value))
            }
            (ValueType::Integer { min, max }, ValueData::Integer(x)) => {
                let mut value = *x;
                let r =
                    value_row(ui, id, title, |ui| crate::whole_number_field(ui, &mut value, min.unwrap_or(i64::MIN)..=max.unwrap_or(i64::MAX), ""));
                (r, ValueData::Integer(value))
            }
            (ValueType::Length, ValueData::Length(x)) => {
                let mut value = *x;
                let r = value_row(ui, id, title, |ui| crate::length_field(ui, &mut value, "mm", 2));
                (r, ValueData::Length(value))
            }
            (ValueType::Angle, ValueData::Angle(x)) => {
                let mut degrees = x.to_degrees();
                let r = value_row(ui, id, title, |ui| crate::angle_field(ui, &mut degrees));
                (r, ValueData::Angle(if degrees == x.to_degrees() { *x } else { degrees.to_radians() }))
            }
            _ => return false,
        };
        let changed =
            r.changed() && *current != value && (r.has_focus() || r.dragged() || (r.contains_pointer() && ui.input(|i| i.pointer.any_released())));
        self.value_control(&node.id, v, &r, title, Role::SpinButton);
        self.number_change(ui, &node.id, &r, value, changed, v);
        if r.has_focus() {
            ui.memory_mut(|m| m.request_focus(id));
        }
        true
    }

    fn slider(&mut self, ui: &mut Ui, node: &Node, v: &ValueNode, title: &str) -> bool {
        if reversed_bounds(&v.ty) {
            return false;
        }
        let current = self.state.drags.get(&node.id).map_or(&v.value, |drag| &drag.value);
        let id = widget_id(self.instance, &node.id);
        let (r, changed) = match (&v.ty, current) {
            (ValueType::Integer { min: Some(lo), max: Some(hi) }, ValueData::Integer(x)) => {
                let mut value = *x;
                let r = value_row(ui, id, title, |ui| {
                    crate::fields::slider_with_clamping(
                        ui,
                        &mut value,
                        *lo..=*hi,
                        crate::Slider { integer: true, show_value: false, ..Default::default() },
                        true,
                    )
                });
                (r, ValueData::Integer(value))
            }
            (ValueType::Number { min: Some(lo), max: Some(hi), step, .. }, ValueData::Number(x)) => {
                let mut value = *x;
                let r = value_row(ui, id, title, |ui| {
                    crate::fields::slider_with_clamping(
                        ui,
                        &mut value,
                        *lo..=*hi,
                        crate::Slider { step: *step, show_value: false, ..Default::default() },
                        true,
                    )
                });
                // The same tick can round differently when egui reconstructs it from the step.
                if let (Some(step), ValueData::Number(snapshot)) = (step, &v.value)
                    && value == lo + ((snapshot - lo) / step).round() * step
                    && (value - snapshot).abs() <= 4.0 * f64::EPSILON
                {
                    value = *snapshot;
                }
                (r, ValueData::Number(value))
            }
            _ => return false,
        };
        let edited = r.changed() && *current != changed;
        self.value_control(&node.id, v, &r, title, Role::Slider);
        self.number_change(ui, &node.id, &r, changed, edited, v);
        true
    }

    fn number_change(&mut self, ui: &Ui, id: &NodeId, r: &Response, changed: ValueData, edited: bool, v: &ValueNode) {
        if edited && r.enabled() {
            if r.dragged() || r.is_pointer_button_down_on() {
                let live = v.commit != CommitPolicy::OnSubmit;
                if live {
                    self.post(id, Act::Set(changed.clone()), Phase::Live);
                }
                let sent_live = live || self.state.drags.get(id).is_some_and(|drag| drag.sent_live);
                self.state.drags.insert(id.clone(), super::state::Drag { value: changed, sent_live });
            } else {
                self.state.drags.remove(id);
                self.post(id, Act::Set(changed), Phase::Commit);
            }
        }
        if !ui.input(|i| i.pointer.primary_down())
            && let Some(data) = self.state.drags.remove(id)
        {
            if r.enabled() {
                self.post(id, Act::Set(data.value), Phase::Commit);
            } else if data.sent_live {
                self.post(id, Act::Set(v.value.clone()), Phase::Cancel);
            }
        }
    }

    fn choice(&mut self, ui: &mut Ui, node: &Node, options: &[ChoiceOption], cardinality: Cardinality, picks: &[String], title: &str) {
        let options: Vec<_> = options.iter().filter(|o| o.availability != Availability::Hidden).collect();
        let selected = options.iter().position(|o| picks.contains(&o.id));
        let labels: Vec<_> = options.iter().map(|o| resolve(&o.label)).collect();
        let mut pick = None;
        let group = ui.vertical(|ui| {
            if !title.is_empty() {
                crate::section_heading(ui, title);
            }
            if cardinality == Cardinality::One && options.len() <= 4 {
                let mut index = selected.unwrap_or(usize::MAX);
                let enabled: Vec<_> = options.iter().map(|o| o.availability == Availability::Enabled).collect();
                let reasons: Vec<_> = options.iter().map(|o| reason(&o.availability)).collect();
                let reasons: Vec<_> = reasons.iter().map(Option::as_deref).collect();
                let labels: Vec<_> = labels.iter().map(String::as_str).collect();
                if crate::segmented(ui, &mut index, &labels, crate::Segments { enabled: &enabled, disabled_reasons: &reasons, ..Default::default() })
                {
                    pick = options.get(index).copied();
                }
                for index in 0..options.len() {
                    if let Some(r) = ui.ctx().read_response(ui.make_persistent_id(("segment", index))) {
                        self.control(&node.id, &r);
                    }
                }
            } else {
                let many = cardinality == Cardinality::Many;
                let mut rows = |ui: &mut Ui| {
                    for (o, label) in options.iter().zip(&labels) {
                        let mut on = picks.contains(&o.id);
                        let r = ui
                            .push_id(&o.id, |ui| {
                                ui.add_enabled_ui(o.availability == Availability::Enabled, |ui| {
                                    if many { crate::checkbox(ui, label, &mut on) } else { crate::list_picker(ui, &o.id, label, on) }
                                })
                                .inner
                            })
                            .inner;
                        if many {
                            self.control(&node.id, &r);
                        } else if r.enabled() {
                            // Only the dropdown trigger is the node's target; its open rows still
                            // belong to the enclosing focus scope.
                            self.focus_order.push(r.id);
                        }
                        if r.clicked() {
                            pick = Some(*o);
                            if !many {
                                ui.close();
                            }
                        }
                        if let Some(why) = reason(&o.availability) {
                            r.backing_on_disabled_hover_text(why);
                        }
                    }
                };
                if many {
                    rows(ui);
                } else {
                    let current = selected.and_then(|i| labels.get(i)).map_or("", String::as_str);
                    let r = crate::dropdown_menu(ui, node.id.as_str(), current, rows);
                    self.control(&node.id, &r);
                    semantics(&r, Role::ComboBox, title);
                }
            }
        });
        if cardinality == Cardinality::Many || options.len() <= 4 {
            semantics(&group.response, if cardinality == Cardinality::Many { Role::Group } else { Role::RadioGroup }, title);
        }
        solidcraft_ui_registry::publish_target(&format!("intent:{}", node.id), group.response.rect);
        if let Some(o) = pick {
            let mut selected = if cardinality == Cardinality::Many { picks.to_vec() } else { Vec::new() };
            if selected.contains(&o.id) {
                selected.retain(|p| p != &o.id);
            } else {
                selected.push(o.id.clone());
            }
            self.post(&node.id, Act::Set(ValueData::Choice(selected)), Phase::Commit);
        }
    }
}
