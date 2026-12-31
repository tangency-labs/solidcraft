//! Description-driven details content. No tool, document or command knowledge lives here.
use crate::BackingTooltipExt as _;
use crate::type_face::RichTextExt as _;
use egui::{RichText, Ui};
use solidcraft_theme::Tokens;

pub const FIELD_FOCUS: &str = "details_field_focus";
pub const CONTROL_FOCUS: &str = "details_control_focus";
pub const OWNED_POPUPS: &str = "details_owned_popups";
pub fn dismiss_details_popups(ctx: &egui::Context) {
    let popups = ctx.data(|data| data.get_temp::<Vec<egui::Id>>(egui::Id::unique(OWNED_POPUPS))).unwrap_or_default();
    for popup in popups {
        egui::Popup::close_id(ctx, popup);
    }
}
pub fn remember_control(ui: &Ui, id: egui::Id) {
    if !ui.is_visible() || !ui.is_enabled() {
        return;
    }
    ui.ctx().data_mut(|data| {
        let key = egui::Id::unique(CONTROL_FOCUS);
        let mut ids = data.get_temp::<Vec<egui::Id>>(key).unwrap_or_default();
        ids.push(id);
        data.insert_temp(key, ids);
    });
}
pub fn details_control_owns_focus(ctx: &egui::Context) -> bool {
    let ids = ctx.data(|data| data.get_temp::<Vec<egui::Id>>(egui::Id::unique(CONTROL_FOCUS))).unwrap_or_default();
    ctx.memory(|memory| memory.focused().is_some_and(|id| ids.contains(&id)))
}
pub fn details_field_owns_focus(ctx: &egui::Context) -> bool {
    let fields = ctx.data(|data| data.get_temp::<Vec<(egui::Id, egui::Rect)>>(egui::Id::unique(FIELD_FOCUS))).unwrap_or_default();
    let focused = ctx.memory(|memory| memory.focused());
    focused.is_some_and(|id| {
        fields.iter().any(|(field, rect)| *field == id || ctx.read_response(id).is_some_and(|response| rect.contains(response.rect.center())))
    })
}
pub fn details_field_owned_escape(ctx: &egui::Context) -> bool {
    if details_field_owns_focus(ctx) {
        return true;
    }
    let fields = ctx.data(|data| data.get_temp::<Vec<(egui::Id, egui::Rect)>>(egui::Id::unique(FIELD_FOCUS))).unwrap_or_default();
    // egui blurs native value editors before global shortcuts see Escape. The
    // preceding visible frame still owns that press, just as a text editor does.
    ctx.memory(|memory| memory.focused().is_none() && fields.iter().any(|(id, _)| memory.had_focus_last_frame(*id)))
}

#[derive(Clone, Debug, PartialEq)]
pub enum DetailValue {
    Number {
        value: f64,
        min: f64,
        max: f64,
        suffix: String,
    },
    /// A number from 0 to `max` that may be very small: shown and dragged to its own size.
    Quantity {
        value: f64,
        max: f64,
        suffix: String,
    },
    /// Shown to `decimals` places, as the design shows lengths.
    Length {
        value: f64,
        units: String,
        decimals: u8,
    },
    /// A length from 0 to `max`, in millimetres, that may be very small: shown to `decimals` places
    /// or as many more as it takes, and dragged to its own size.
    SmallLength {
        value: f64,
        max: f64,
        units: String,
        decimals: u8,
    },
    Angle(f64),
    Slider {
        value: f64,
        min: f64,
        max: f64,
    },
    Axis {
        value: [f64; 3],
        current: String,
    },
    Check(bool),
    Choice {
        selected: usize,
        options: Vec<String>,
    },
}

pub struct DetailSetting {
    pub id: String,
    pub label: String,
    pub value: DetailValue,
    pub enabled: bool,
    /// The label on its own line above the control, which then takes the card's whole width: for
    /// a label longer than the label column.
    pub stacked: bool,
}

pub struct DetailKey {
    pub colour: egui::Color32,
    pub pattern: bool,
    pub label: String,
    pub value: String,
    pub numeric: bool,
    pub pattern_colour: Option<egui::Color32>,
}

pub struct DetailFinding {
    pub id: String,
    pub label: String,
    pub value: String,
    /// What pointing at the value says; none: the value itself.
    pub tip: Option<String>,
    pub warning: bool,
    /// Whether a click on the row, or on its button, shows it in the view.
    pub target: bool,
    /// The row shown in the view now.
    pub selected: bool,
}

/// All blocks are optional. Strings and numeric values are current caller-owned data.
#[derive(Default)]
pub struct Details {
    pub caption: Option<String>,
    pub settings: Vec<DetailSetting>,
    pub key: Vec<DetailKey>,
    pub findings_title: String,
    pub findings_count: Option<String>,
    pub findings: Vec<DetailFinding>,
    pub readout: Vec<(String, String)>,
    pub actions: Vec<(String, String)>,
}

#[derive(Debug, PartialEq)]
pub enum DetailEvent {
    Change(String, DetailValue),
    Target(String),
    Action(String),
}

pub fn heading(ui: &mut Ui, label: &str) {
    heading_value(ui, label, None);
}
pub fn heading_value(ui: &mut Ui, label: &str, value: Option<&str>) {
    let t = Tokens::get();
    super::divider(ui, label);
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).semibold().size(t.font_small).color(t.text_dim));
        if let Some(value) = value {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(value).monospace().size(t.font_small).color(t.text_dim));
            });
        }
    });
}

/// Shared semantic swatch: pattern supplements the analysis colour in every vision mode.
pub fn patterned_swatch(ui: &mut Ui, colour: egui::Color32, pattern: bool, pattern_colour: Option<egui::Color32>) {
    let t = Tokens::get();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(t.space_12, t.space_12), egui::Sense::hover());
    ui.painter().rect_filled(rect, t.radius_sm, colour);
    if pattern {
        let painter = ui.painter().with_clip_rect(rect);
        for offset in [-t.space_8, -t.space_4, 0.0, t.space_4, t.space_8] {
            let from = rect.left_bottom() + egui::vec2(offset, 0.0);
            painter.line_segment([from, from + egui::vec2(rect.height(), -rect.height())], t.primary_border(pattern_colour.unwrap_or(t.text)));
        }
    }
}

pub fn setting(ui: &mut Ui, field: &DetailSetting, focus: bool) -> Option<DetailEvent> {
    if field.stacked {
        let t = Tokens::get();
        ui.add(egui::Label::new(RichText::new(&field.label).size(t.font_label).color(t.form_ink)).wrap());
        // No label column: the control takes the whole width under its label.
        return super::settings_form(ui, 0.0, |ui| setting_row(ui, field, "", focus));
    }
    setting_row(ui, field, &field.label, focus)
}

/// The step a [`DetailValue::Quantity`] is dragged in and shown to: a hundredth of its leading
/// digit's place, so that 0.0001 shows and moves as well as 25 does. The field shows two places more.
fn quantity_step(value: f64) -> f64 {
    let exponent = if value > 0.0 { format!("{value:e}").rsplit('e').next().and_then(|e| e.parse::<i32>().ok()).unwrap_or(0) } else { -2 };
    format!("1e{}", (exponent - 2).clamp(-12, 0)).parse().unwrap_or(0.01)
}

/// The decimal places that show `value` to its own size: `least`, or as many more as leave no more
/// than half a percent out.
fn places_for(value: f64, least: u8) -> u8 {
    let shows = |places: &u8| {
        let shown = format!("{value:.*}", usize::from(*places)).parse::<f64>().unwrap_or(value);
        (shown - value).abs() <= value.abs() * 0.005
    };
    (least..=12).find(shows).unwrap_or(least)
}

fn setting_row(ui: &mut Ui, field: &DetailSetting, label: &str, focus: bool) -> Option<DetailEvent> {
    let mut value = field.value.clone();
    let mut changed = false;
    super::row(ui, label, |ui| {
        ui.add_enabled_ui(field.enabled, |ui| {
            ui.style_mut().drag_value_text_style = egui::TextStyle::Monospace;
            let response = match &mut value {
                DetailValue::Number { value, min, max, suffix } => Some(super::number_field(ui, value, *min..=*max, 0.01, suffix)),
                DetailValue::Quantity { value, max, suffix } => {
                    let step = quantity_step(*value);
                    Some(super::number_field(ui, value, 0.0..=*max, step, suffix))
                }
                DetailValue::Length { value, units, decimals } => Some(super::length_field(ui, value, units, *decimals)),
                DetailValue::SmallLength { value, max, units, decimals } => {
                    let scale = super::fields::expressions(ui.ctx()).map_or(1.0, |host| host.unit_scale(units).0);
                    let (step, places) = (quantity_step(*value), places_for(*value * scale, *decimals));
                    Some(super::bounded_length_field(ui, value, units, places, 0.0..=*max, step))
                }
                DetailValue::Angle(value) => Some(super::angle_field(ui, value)),
                DetailValue::Slider { value, min, max } => Some(super::slider(ui, value, *min..=*max, Default::default())),
                DetailValue::Check(value) => Some(super::checkbox(ui, "", value)),
                DetailValue::Axis { value, .. } => {
                    let axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
                    let mut selected = axes.iter().position(|axis| *value == *axis).unwrap_or(usize::MAX);
                    let wanted_focus = (focus && ui.is_visible()).then_some(if selected < 3 { selected } else { 0 });
                    for index in 0..3 {
                        remember_control(ui, ui.make_persistent_id(("segment", index)));
                    }
                    if super::segmented(
                        ui,
                        &mut selected,
                        &["X", "Y", "Z"],
                        super::Segments { focus: wanted_focus, compact: true, ..Default::default() },
                    ) && let Some(axis) = axes.get(selected)
                    {
                        *value = *axis;
                        changed = true;
                    }
                    None
                }
                DetailValue::Choice { selected, options } => {
                    let before = *selected;
                    let current = options.get(*selected).cloned().unwrap_or_default();
                    let response = super::dropdown_menu(ui, &field.id, &current, |ui| {
                        for (index, option) in options.iter().enumerate() {
                            let response = ui.selectable_value(selected, index, option);
                            remember_control(ui, response.id);
                        }
                    });
                    ui.ctx().data_mut(|data| {
                        let key = egui::Id::unique(OWNED_POPUPS);
                        let mut popups = data.get_temp::<Vec<egui::Id>>(key).unwrap_or_default();
                        // ComboBox's native popup is keyed by the returned button response.
                        popups.push(response.id.with("popup"));
                        data.insert_temp(key, popups);
                    });
                    changed = *selected != before;
                    Some(response)
                }
            };
            if let Some(response) = response {
                solidcraft_ui_registry::publish_target(&format!("details:field:{}", field.id), response.rect);
                // Visibility reads Context::will_discard. Never re-enter Context while
                // holding its data write lock.
                let visible = ui.is_visible() && ui.is_enabled() && ui.is_rect_visible(response.rect);
                if focus {
                    ui.scroll_to_rect(response.rect, None);
                    if visible {
                        response.request_focus();
                    }
                }
                // A DragValue may focus its inner TextEdit rather than its outer
                // response. Retain only the actual native editor inside this field.
                let native_focus = ui.ctx().memory(|memory| memory.focused()).filter(|id| {
                    *id == response.id || ui.ctx().read_response(*id).is_some_and(|native| response.rect.contains(native.rect.center()))
                });
                ui.ctx().data_mut(|data| {
                    let key = egui::Id::unique(FIELD_FOCUS);
                    let mut fields = data.get_temp::<Vec<(egui::Id, egui::Rect)>>(key).unwrap_or_default();
                    if visible {
                        fields.push((response.id, response.rect));
                        if let Some(id) = native_focus {
                            fields.push((id, response.rect));
                        }
                    }
                    data.insert_temp(key, fields);
                });
                changed |= response.changed();
                // Enter commits this field only: the command dialog beside the popup must not
                // read the same press as its OK (#25927).
                if response.lost_focus() {
                    ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
                }
            }
        });
    });
    if let DetailValue::Axis { value: vector, current } = &value
        && ![[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].contains(vector)
    {
        let response = ui.add(egui::Label::new(RichText::new(current).monospace()).wrap()).backing_on_hover_text(current);
        solidcraft_ui_registry::publish_target(&format!("details:current:{}", field.id), response.rect);
    }
    changed.then(|| DetailEvent::Change(field.id.clone(), value))
}

/// Fixed caption and actions surround one bounded scrolling body. The six-row findings
/// preview expands inside that body; it never creates another popup or steals CAD input.
pub fn details(ui: &mut Ui, id: &str, description: &Details, max_height: f32, focus: Option<&str>) -> Vec<DetailEvent> {
    let t = Tokens::get();
    let mut events = Vec::new();
    ui.ctx().data_mut(|data| data.insert_temp(egui::Id::unique(FIELD_FOCUS), Vec::<(egui::Id, egui::Rect)>::new()));
    ui.ctx().data_mut(|data| data.insert_temp(egui::Id::unique(CONTROL_FOCUS), Vec::<egui::Id>::new()));
    ui.ctx().data_mut(|data| data.insert_temp(egui::Id::unique(OWNED_POPUPS), Vec::<egui::Id>::new()));
    ui.set_width((t.form_card_width + if description.findings.is_empty() { 0.0 } else { t.space_24 * 2.0 }).min(ui.available_width()));
    // A card's area is as tall as it was last frame: allowed `max_height`, a body that grew
    // after the first frame scrolls instead, and its last row was cut off (#10708).
    ui.set_max_height(max_height);
    super::scope(ui, |ui| {
        let mut caption_height = 0.0;
        if let Some(caption) = &description.caption {
            let response = ui.add(egui::Label::new(RichText::new(caption).size(t.font_label).color(t.text_dim)).wrap());
            caption_height = response.rect.height() + t.space_8;
            solidcraft_ui_registry::publish_rect("details:caption", response.rect);
        }
        let footer_height = if description.actions.is_empty() { 0.0 } else { t.control_height + t.space_16 };
        let body = egui::ScrollArea::vertical()
            .id_salt(("details", id))
            .max_height((max_height - caption_height - footer_height - t.space_24).max(0.0))
            .min_scrolled_height(0.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                if !description.settings.is_empty() {
                    heading(ui, solidcraft_ui_text::tr_by_id("ui.details_settings"));
                    let labels: Vec<&str> = description.settings.iter().filter(|field| !field.stacked).map(|field| field.label.as_str()).collect();
                    super::fitted_form(ui, &labels, |ui| {
                        for field in &description.settings {
                            ui.push_id(&field.id, |ui| {
                                if let Some(event) = setting(ui, field, focus == Some(field.id.as_str())) {
                                    events.push(event);
                                }
                            });
                        }
                    });
                }
                if !description.key.is_empty() {
                    heading(ui, solidcraft_ui_text::tr_by_id("ui.details_key"));
                    for (index, row) in description.key.iter().enumerate() {
                        let shown = ui.horizontal(|ui| {
                            patterned_swatch(ui, row.colour, row.pattern, row.pattern_colour);
                            let label = RichText::new(&row.label);
                            ui.label(if row.numeric { label.monospace() } else { label });
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.label(RichText::new(&row.value).monospace());
                            });
                        });
                        solidcraft_ui_registry::publish_rect(&format!("details:key:{index}"), shown.response.rect);
                    }
                }
                if !description.findings.is_empty() {
                    heading_value(ui, &description.findings_title, description.findings_count.as_deref());
                    let expanded_id = ui.make_persistent_id((id, "all_findings"));
                    let expanded = ui.data(|data| data.get_temp::<bool>(expanded_id)).unwrap_or(false);
                    // The value has more to say than the name: an order, a measure and a place.
                    let columns = [super::Column::new("", 1.0).flex(), super::Column::new("", 1.8).flex(), super::Column::new("", 0.0).icon_only()];
                    super::table_custom(ui, id, &columns, "", |ui, table| {
                        for row in description.findings.iter().take(if expanded { usize::MAX } else { 6 }) {
                            // Text that can be marked would take the click meant for its row.
                            let text = |ui: &mut Ui, text: RichText| ui.add(egui::Label::new(text).selectable(!row.target));
                            let shown = table.row(ui, &row.id, row.selected, |cells| {
                                cells.cell(|ui| {
                                    ui.horizontal(|ui| {
                                        if row.warning {
                                            let (rect, _) = ui.allocate_exact_size(egui::vec2(t.space_16, t.space_16), egui::Sense::hover());
                                            crate::icons::paint_icon(ui.painter(), rect, "warning", 1.0);
                                        }
                                        text(ui, RichText::new(&row.label)).backing_on_hover_text(&row.label);
                                    });
                                });
                                cells.cell(|ui| {
                                    text(ui, RichText::new(&row.value).monospace().size(t.font_small))
                                        .backing_on_hover_text(row.tip.as_ref().unwrap_or(&row.value));
                                });
                                cells.cell(|ui| {
                                    if row.target {
                                        let (rect, _) = ui.allocate_exact_size(egui::vec2(t.control_height, t.control_height), egui::Sense::hover());
                                        let response = ui
                                            .push_id(&row.id, |ui| {
                                                super::icon_button_at(ui, rect, "fit", solidcraft_ui_text::tr_by_id("ui.details_target"))
                                            })
                                            .inner;
                                        remember_control(ui, response.id);
                                        solidcraft_ui_registry::publish_target(&format!("details:target:{}", row.id), response.rect);
                                        if response.clicked() {
                                            events.push(DetailEvent::Target(row.id.clone()));
                                        }
                                    }
                                });
                            });
                            if row.target {
                                solidcraft_ui_registry::publish_target(&format!("details:finding:{}", row.id), shown.rect);
                                if shown.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                    events.push(DetailEvent::Target(row.id.clone()));
                                }
                            }
                        }
                    });
                    solidcraft_ui_registry::publish_count(
                        "details:findings_visible",
                        if expanded { description.findings.len() } else { description.findings.len().min(6) } as f64,
                    );
                    if !expanded && description.findings.len() > 6 {
                        let text = solidcraft_ui_text::format("ui.details_show_all", &[("count", &description.findings.len().to_string())]);
                        let response = super::button(ui, text, super::Button::Ghost);
                        remember_control(ui, response.id);
                        solidcraft_ui_registry::publish_target("details:show_all", response.rect);
                        if response.clicked() {
                            ui.data_mut(|data| data.insert_temp(expanded_id, true));
                        }
                    }
                } else if !description.readout.is_empty() {
                    heading(ui, solidcraft_ui_text::tr_by_id("ui.details_readout"));
                    let expanded_id = ui.make_persistent_id((id, "all_readout"));
                    let expanded = ui.data(|data| data.get_temp::<bool>(expanded_id)).unwrap_or(false);
                    let columns = [super::Column::new("", 1.0).flex(), super::Column::new("", 1.0).flex()];
                    super::table_custom(ui, id, &columns, "", |ui, table| {
                        for (index, (label, value)) in description.readout.iter().take(if expanded { usize::MAX } else { 6 }).enumerate() {
                            table.row(ui, &index.to_string(), false, |row| {
                                row.cell(|ui| {
                                    ui.label(label);
                                });
                                row.cell(|ui| {
                                    ui.label(RichText::new(value).monospace());
                                });
                            });
                        }
                    });
                    solidcraft_ui_registry::publish_count(
                        "details:readout_visible",
                        if expanded { description.readout.len() } else { description.readout.len().min(6) } as f64,
                    );
                    if !expanded && description.readout.len() > 6 {
                        let text = solidcraft_ui_text::format("ui.details_show_all", &[("count", &description.readout.len().to_string())]);
                        let response = super::button(ui, text, super::Button::Ghost);
                        remember_control(ui, response.id);
                        solidcraft_ui_registry::publish_target("details:show_all", response.rect);
                        if response.clicked() {
                            ui.data_mut(|data| data.insert_temp(expanded_id, true));
                        }
                    }
                }
            });
        solidcraft_ui_registry::publish_rect("details:body", body.inner_rect);
        if !description.actions.is_empty() {
            super::divider(ui, "details_actions");
            let actions = ui.horizontal(|ui| {
                for (id, label) in description.actions.iter().take(2) {
                    // A framed button, so it reads as one beside the plain rows above it.
                    let response = super::button(ui, label.as_str(), super::Button::Normal);
                    solidcraft_ui_registry::publish_target(&format!("dialog:action:{label}"), response.rect);
                    remember_control(ui, response.id);
                    solidcraft_ui_registry::publish_target(&format!("details:action:{id}"), response.rect);
                    if response.clicked() {
                        events.push(DetailEvent::Action(id.clone()));
                    }
                }
            });
            solidcraft_ui_registry::publish_rect("details:actions", actions.response.rect);
        }
    });
    events
}
