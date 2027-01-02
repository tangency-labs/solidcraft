//! A tool describes the meaning and binding of each control. Presentation and focus belong here.
//! A field borrows only its own draft value. Buttons report intent for the controller to process.
mod accessory;
pub(crate) mod adapter;
mod catalog;
pub(crate) mod draft_id;
mod drawing;
mod geometry_pick;
pub(crate) mod groups;
pub(crate) mod host;
pub(crate) mod presets;
mod weld;
pub(crate) use accessory::register_choice_image;
pub(crate) use accessory::register_model_preview;
#[cfg(test)]
pub(crate) use catalog::fitted;
pub(crate) use catalog::register_image;
pub(crate) use geometry_pick::pick_colour;
pub(crate) mod motion_controls;
mod numeric;
mod palette;
mod readouts;
mod report;
pub(crate) use report::filter_claimed_escape;
pub(crate) mod shaft_figure;
mod sketch_controls;
mod tiles;
pub(crate) use solidcraft_ui_intent::form::{Accessory, CatalogItem, Content, Control, Element, Field, Numeric, PaletteItem, Report, Swatch};

use crate::ui_kit as kit;
use solidcraft_ui_intent::form::ReferenceAttention;

/// The host can scroll the entire validation message and its recovery actions into view.
pub(crate) fn render_region<'a>(ui: &mut egui::Ui, fields: impl IntoIterator<Item = Field<'a>>) -> egui::Rect {
    ui.scope(|ui| render(ui, fields)).response.rect
}

/// The result records Enter from any editor. All elements must render even after Enter.
pub(crate) fn render<'a>(ui: &mut egui::Ui, fields: impl IntoIterator<Item = Field<'a>>) -> bool {
    let enabled = ui.is_enabled();
    let ctx = ui.ctx().clone();
    render_fields(
        ui,
        fields.into_iter().map(|mut field| {
            adapter::field(&ctx, &mut field, enabled);
            field
        }),
        None,
    )
}

/// Reserve the buttons' actual height, including wrapped rows, before sizing the scrolling text.
/// They can need more than a low dialog's message gets: they ask for it, with a line of the text,
/// and where even that is not there the text gives way.
/// A `new` message starts at its top, the same one stays where it was scrolled to.
pub(crate) fn render_refusal(ui: &mut egui::Ui, message: Option<Field<'_>>, actions: Vec<Field<'_>>, new: bool) {
    let row = kit::row_height();
    let gap = ui.spacing().item_spacing.y;
    let key = ui.make_persistent_id("refusal_actions_height");
    let previous = ui.data(|d| d.get_temp::<f32>(key)).unwrap_or(row);
    let mut line = 0.0;
    if let Some(message) = message {
        let reserved = if actions.is_empty() { 0.0 } else { previous + gap };
        let least = if actions.is_empty() { row } else { 0.0 };
        let height = (ui.available_height() - reserved).clamp(least, 3.0 * row);
        if new {
            egui::scroll_area::State::default().store(ui.ctx(), ui.make_persistent_id(egui::IdSalt::new("error_text")));
        }
        let scroll = egui::ScrollArea::vertical().id_salt("error_text").min_scrolled_height(0.0).max_height(height);
        line = scroll.show(ui, |ui| render(ui, [message])).content_size.y.min(row) + gap;
    }
    if actions.is_empty() {
        return;
    }
    let buttons = ui.horizontal_wrapped(|ui| {
        for (index, action) in actions.into_iter().enumerate() {
            // Each is drawn in a scope of its own, which would cut the label to what is left of the row.
            if index > 0
                && let Element::Action { label, .. } = &action.element
                && kit::ContentWidth::button(ui, label) > ui.available_size_before_wrap().x
            {
                ui.end_row();
            }
            render(ui, [action]);
        }
    });
    let height = buttons.response.rect.height();
    kit::Panel::need_notice_height(ui.ctx(), line + height);
    if (height - previous).abs() > 0.5 {
        ui.data_mut(|d| d.insert_temp(key, height));
        ui.ctx().request_discard("refusal action height");
    }
}

/// Only offer to define the name the feature actually refused. The editor also checks
/// its current text, since a preview can finish after the user has edited the field.
pub(crate) fn unknown_variable(doc: &solidcraft_engine::doc::Document, error: Option<&str>) -> Option<String> {
    let (_, rest) = error?.split_once("unknown parameter `")?;
    let (name, _) = rest.split_once('`')?;
    if doc.user_parameter_namespace(name).is_err() || doc.free_param_name(name) != name {
        return None;
    }
    Some(name.to_owned())
}

/// Share the refusal only with expression rows drawn by this feature panel, including
/// rows inside sections. Other editors (such as Change Parameters) keep their own rules.
pub(crate) fn value_fields(ctx: &egui::Context, unknown: Option<String>, draw: impl FnOnce() -> bool) -> (bool, Vec<(egui::Id, usize)>) {
    let Some(name) = unknown else { return kit::value_fields(ctx, draw) };
    let key = egui::Id::unique("feature_unknown_variable");
    ctx.data_mut(|data| data.insert_temp(key, name));
    let result = kit::value_fields(ctx, draw);
    ctx.data_mut(|data| data.remove::<String>(key));
    result
}

fn offer_variable(ui: &mut egui::Ui, value: &mut String) {
    use egui::text::{CCursor, CCursorRange};
    let name = value.trim();
    if !ui.is_enabled() || ui.data(|data| data.get_temp::<String>(egui::Id::unique("feature_unknown_variable"))).as_deref() != Some(name) {
        return;
    }
    let label = tr!("dialog.dimension_create_variable", name = name);
    let response = kit::button(ui, label, kit::Button::Normal);
    visible_target(ui, "dialog:create_variable", response.rect);
    if response.clicked() {
        // The feature command interprets a bare number in the field's own units and
        // commits the definition with the feature. Select just the seed for replacement.
        *value = format!("{name} = 1");
        if let Some(id) = kit::last_value_field(ui.ctx()) {
            let end = value.chars().count();
            let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
            state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(end - 1), CCursor::new(end))));
            state.store(ui.ctx(), id);
            ui.memory_mut(|m| m.request_focus(id));
        }
    }
}

/// Keep the native keyboard and commit event at the presentation boundary.
pub(crate) fn editing_value(ctx: &egui::Context, id: &str) -> bool {
    if ctx.input(|i| i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Tab)) {
        return false;
    }
    ctx.data(|d| d.get_temp::<(egui::Id, egui::Id)>(egui::Id::unique("tool_focused_expression")))
        .is_some_and(|(key, editor)| key == egui::Id::unique(id) && ctx.memory(|m| m.has_focus(editor)))
}

fn render_fields<'a>(ui: &mut egui::Ui, fields: impl IntoIterator<Item = Field<'a>>, parent: Option<&str>) -> bool {
    let mut enter = false;
    #[cfg(test)]
    let fields = {
        let fields: Vec<_> = fields.into_iter().collect();
        if let Err(reason) = solidcraft_ui_intent::form::validate(&fields) {
            panic!("invalid tool form: {reason}");
        }
        fields
    };
    let mut fields = fields.into_iter().peekable();
    let short_group = fields.size_hint().1.is_some_and(|count| count <= 4);
    let mut first = true;
    while let Some(Field { id, mut element, help, target, enabled, .. }) = fields.next() {
        if let Element::Reference { attention, .. } = &mut element {
            *attention = ReferenceAttention::Fixed(match *attention {
                ReferenceAttention::Edited => true,
                ReferenceAttention::Review => short_group,
                ReferenceAttention::None => first && fields.peek().is_none(),
                ReferenceAttention::Fixed(open) => open,
            });
        }
        first = false;
        // The kit already publishes each editor. Only look up its subrectangle when a
        // caller requests an additional target, after the editor has actually been drawn.
        let scoped = match parent {
            Some(parent) => Some(format!("{parent}/{id}")),
            None if matches!(element, Element::Reference { .. }) => Some(format!("dialog:reference:{id}")),
            None => None,
        };
        let editor_alias = (target.is_some() || scoped.is_some()).then_some(()).and_then(|()| match &element {
            Element::Expression { label, hint: "", positive: false, .. } => Some(target.and_then(|key| key.strip_prefix("dialog:")).unwrap_or(label)),
            Element::Expression { label, .. } | Element::Text { label, .. } => Some(*label),
            _ => None,
        });
        let expression = matches!(element, Element::Expression { .. });
        let mut control_rect = None;
        let host_id = ui.make_persistent_id(id);
        // Keep editor identity when conditional siblings appear earlier in the form.
        let row = ui.scope_builder(egui::UiBuilder::new().scope_id(host_id), |ui| {
            if !enabled {
                ui.disable();
            }
            if let (Element::Expression { label, value, hint: "", positive: false, .. }, Some(handle)) =
                (&mut element, target.and_then(|key| key.strip_prefix("dialog:")))
            {
                let enter = kit::expr_row_as(ui, label, handle, value);
                offer_variable(ui, value);
                enter
            } else {
                let draw = |ui: &mut egui::Ui| show(ui, id, host_id, element, help, &mut control_rect, scoped.as_deref());
                if let Some(help) = help { kit::with_row_label_tooltip(ui, help, draw) } else { draw(ui) }
            }
        });
        if expression && let Some(editor) = ui.memory(|m| m.focused()) {
            // Follow actual widget ownership: overlapping layers and adjacent editors cannot claim each other's draft.
            let belongs_to_field = ui.ctx().viewport(|viewport| {
                let widgets = &viewport.this_pass.widgets;
                let mut child = editor;
                while let Some(widget) = widgets.get(child) {
                    if widget.parent_id == row.response.id {
                        return true;
                    }
                    if widget.parent_id == child {
                        break;
                    }
                    child = widget.parent_id;
                }
                false
            });
            if belongs_to_field {
                ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("tool_focused_expression"), (egui::Id::unique(id), editor)));
            }
        }
        enter |= row.inner;
        if target.is_some() || scoped.is_some() {
            let rect = control_rect.or_else(|| editor_alias.and_then(|key| crate::scenario::rect_of(&format!("dialog:widget:{key}"))));
            for alias in target.into_iter().chain(scoped.as_deref()) {
                visible_target(ui, alias, rect.unwrap_or(row.response.rect));
            }
        }
        if let Some(help) = help {
            use kit::BackingTooltipExt as _;
            // The group explains its named control. Screen readers should read that explanation
            // as a description rather than announcing a second control named after a paragraph.
            if ui.ctx().has_accesskit_node(row.response.id) {
                ui.ctx().accesskit_node_builder(row.response.id, |node| node.set_description(help));
            }
            row.response.backing_on_hover_help(help);
        }
    }
    enter
}

/// How many frames after a section was asked for (`Field::reveal_in_view`) the form still scrolls to it.
const REVEAL_FRAMES: u64 = 2;

/// A partially obscured editor accepts automation input only in its visible part.
fn visible_target(ui: &egui::Ui, target: &str, rect: egui::Rect) {
    crate::scenario::publish_rect(target, rect);
    let shown = rect.intersect(ui.clip_rect());
    if shown.is_positive() {
        crate::scenario::publish_handle(target, shown.center());
    }
}

fn show(
    ui: &mut egui::Ui,
    id: &str,
    host_id: egui::Id,
    element: Element<'_>,
    help: Option<&str>,
    control_rect: &mut Option<egui::Rect>,
    scoped: Option<&str>,
) -> bool {
    match element {
        Element::Expression { label, value, hint, positive, .. } => {
            let enter = match (positive, hint.is_empty()) {
                (false, true) => kit::expr_row(ui, label, value),
                (true, true) => kit::expr_row_positive(ui, label, value),
                (false, false) => kit::hint_row(ui, label, value, hint),
                (true, false) => kit::hint_row_positive(ui, label, value, hint),
            };
            offer_variable(ui, value);
            enter
        }

        Element::Step { label, value, hint, step, advance } => {
            let enter = kit::step_row(ui, label, value, hint, step, advance);
            offer_variable(ui, value);
            enter
        }
        Element::Text { label, value, placeholder, changed, keyboard } => {
            let Some(ask) = keyboard else {
                let (entered, edited) = kit::text_row(ui, label, value, placeholder);
                if let Some(changed) = changed {
                    *changed = edited;
                }
                return entered;
            };
            let (entered, response) = kit::row(ui, label, |ui| kit::text_field_reserving(ui, value, placeholder, 0.0));
            if let Some(changed) = changed {
                *changed = response.changed();
            }
            if *ask {
                // A press still under way (the menu entry that opened the form) would take the
                // keyboard straight back.
                let pointer_busy = ui.input(|i| i.pointer.any_down() || i.pointer.any_pressed() || i.pointer.any_released());
                if ui.memory(|m| m.has_focus(response.id)) {
                    *ask = false;
                } else {
                    if !pointer_busy {
                        response.request_focus();
                        kit::select_all_text(ui.ctx(), response.id, value);
                    }
                    ui.ctx().request_repaint();
                }
            }
            entered
        }
        Element::Choice { label, selected, options, targets, picked, typed } => {
            if let Some(typed) = typed {
                let (response, escaped) = kit::row(ui, label, |ui| kit::dropdown_typed(ui, id, selected, options, typed.value, typed.expression));
                if escaped {
                    report::claim_escape(ui.ctx());
                }
                *control_rect = Some(response.rect);
            } else if let Some(targets) = targets {
                let response = kit::row(ui, label, |ui| {
                    // A dropdown when the words don't fit: cut off, the choices could not be told apart (#9083).
                    ui.scope(|ui| kit::segmented(ui, selected, options, kit::Segments { targets, proportional: true, ..Default::default() }))
                });
                *control_rect = Some(response.response.rect);
                if let Some(picked) = picked {
                    *picked = response.inner;
                }
            } else if let Some(picked) = picked {
                *picked = kit::row(ui, label, |ui| kit::dropdown_picked(ui, id, selected, options));
            } else {
                *control_rect = Some(kit::row(ui, label, |ui| kit::dropdown_with_keyboard_close(ui, id, selected, options)).rect);
            }
            false
        }
        Element::Binary { label, value, options } => {
            let translated = options.map(solidcraft_ui_text::tr_label);
            let mut selected = usize::from(*value);
            let mut switch = |ui: &mut egui::Ui, config| ui.scope(|ui| kit::segmented(ui, &mut selected, &translated, config)).response.rect;
            // Unlabelled, it switches between two sides of the form: the row's full width, its two
            // options always side by side (clipped rather than a dropdown when they don't fit).
            let rect = if label.is_empty() {
                switch(ui, kit::Segments { compact: true, ..Default::default() })
            } else {
                kit::row(ui, label, |ui| switch(ui, Default::default()))
            };
            *control_rect = Some(rect);
            *value = selected == 1;
            false
        }
        Element::Toggle(label, value) => {
            let response = kit::form_checkbox_with_help(ui, label, *value, help);
            *control_rect = Some(response.rect);
            let translated = solidcraft_ui_text::tr_label(label);
            for name in std::iter::once(label).chain((translated != label).then_some(translated)) {
                for role in ["", "row:", "control:", "checkbox:", "widget:"] {
                    visible_target(ui, &format!("dialog:{role}{name}"), response.rect);
                }
            }
            if response.clicked() {
                *value = !*value;
            }
            false
        }
        Element::Action { row_label, label, enabled, clicked } => {
            let button = |ui: &mut egui::Ui| kit::button(ui, label, crate::ui_kit::Button::Enabled(enabled));
            let response = match row_label {
                Some(name) => kit::row(ui, name, button),
                None => button(ui),
            };
            visible_target(ui, &format!("dialog:action:{id}"), response.rect);
            *clicked = response.clicked();
            *control_rect = Some(response.rect);
            false
        }
        Element::Hint(text) => {
            kit::text(ui, text, kit::Text::Hint(id));
            false
        }
        Element::Status(text, severity) => {
            use solidcraft_ui_intent::form::ResultSeverity;
            let tone = match severity {
                ResultSeverity::Normal => kit::StatusTone::Dim,
                ResultSeverity::Warning => kit::StatusTone::Warning,
                ResultSeverity::Error => kit::StatusTone::Error,
            };
            *control_rect = Some(kit::status_line(ui, text, tone).rect);
            false
        }
        Element::Value(label, text) => {
            kit::value_row(ui, label, text);
            false
        }
        Element::Section { label, expanded, reveal, scroll_to, children } => {
            if reveal {
                ui.ctx().data_mut(|data| data.insert_persisted(host_id, true));
            }
            // The request to scroll comes once, while a new window takes a few passes and frames to
            // find its size, so it is kept for those.
            let asked = host_id.with("scroll_to");
            let frame = ui.ctx().cumulative_frame_nr();
            if scroll_to {
                ui.ctx().data_mut(|data| data.insert_temp(asked, frame));
            }
            let top = ui.cursor().top();
            let enter = kit::section_with_key(ui, host_id, label, expanded, |ui| render_fields(ui, children, scoped)).unwrap_or(false);
            if let Some(since) = ui.ctx().data(|data| data.get_temp::<u64>(asked)) {
                if (since..=since + REVEAL_FRAMES).contains(&frame) {
                    let section = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), top..=ui.min_rect().bottom());
                    ui.scroll_to_rect_animation(section, None, egui::style::ScrollAnimation::none());
                    ui.ctx().request_repaint();
                } else {
                    ui.ctx().data_mut(|data| data.remove::<u64>(asked));
                }
            }
            enter
        }
        Element::Group { label, children, delete } => {
            let name = delete.target.strip_prefix("dialog:button:").and_then(|target| target.strip_suffix(":Delete")).unwrap_or(label);
            let response = kit::removable_heading(ui, label, name, delete.tooltip);
            *delete.clicked = response.clicked();
            visible_target(ui, delete.target, response.rect);
            *control_rect = solidcraft_ui_registry::rect_of(&format!("dialog:heading:{label}"));
            render_fields(ui, children, scoped)
        }
        Element::Reference { label, icon, attention, hovered, children, delete } => {
            let delete_target = delete.as_ref().map(|action| action.target);
            let enter = kit::card_section_with_trailing(
                ui,
                id,
                label,
                matches!(attention, ReferenceAttention::Fixed(true)),
                (icon, delete.map(|action| kit::CardDelete { tooltip: action.tooltip, target: action.target, clicked: action.clicked })),
                |over| {
                    if let Some(hovered) = hovered {
                        *hovered = over;
                    }
                },
                |ui| render_fields(ui, children, scoped),
            );
            if let Some((scoped, target)) = scoped.zip(delete_target)
                && let Some(rect) = solidcraft_ui_registry::rect_of(target)
            {
                visible_target(ui, &format!("{scoped}/delete"), rect);
            }
            // The card's stable interaction target toggles its heading even when expanded.
            *control_rect = solidcraft_ui_registry::rect_of(&format!("dialog:card_header:{label}"));
            enter.unwrap_or(false)
        }
        Element::Accessory(control) => accessory::show(ui, id, control, control_rect),
        Element::Numeric(control) => {
            *control_rect = Some(numeric::show(ui, control).rect);
            false
        }
        Element::Content(value) => report::show(ui, id, host_id, value, control_rect),
        Element::Control(control) => sketch_controls::show(ui, id, control, scoped),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui_intent::{Act, Intent, NodeKind, Phase, ValueData};

    #[test]
    fn tool_form_folded_panel_keeps_live_value_until_cancel() {
        let ctx = egui::Context::default();
        let draw = |value: &mut String, folded: bool| {
            adapter::show(&ctx, "tool:card:test", None, host::ToolHeader { icon: "", title: "Test" }, host::ToolActions::confirm(true), || {
                if !folded {
                    adapter::field(&ctx, &mut Field::expr("name", "Name", value, ""), true);
                }
            });
        };
        let mut value = String::from("original");
        draw(&mut value, false);
        let instance = adapter::descriptions(&ctx, |_| true).remove(0).instance;
        let post = |phase| {
            let node = crate::ui_intent::NodeId::new("tool:card:test/name").unwrap();
            let act = Act::Set(ValueData::Expression("preview".to_owned()));
            adapter::enqueue_if(&ctx, Intent { instance: instance.clone(), node, act, phase }, |_| true)
        };
        let live = post(Phase::Live);
        draw(&mut value, false);
        assert_eq!(live.get(), Some(&adapter::Status::Handled));
        assert_eq!(value, "preview");
        draw(&mut value, true);
        draw(&mut value, true);
        let cancel = post(Phase::Cancel);
        draw(&mut value, false);
        assert_eq!(cancel.get(), Some(&adapter::Status::Handled));
        assert_eq!(value, "original");
    }

    #[test]
    fn numeric_intents_validate_against_the_current_binding() {
        let ctx = egui::Context::default();
        let draw = |v: &mut f64, enabled| {
            adapter::show(&ctx, "tool", Some(1), host::ToolHeader { icon: "", title: "Test" }, host::ToolActions::confirm(true), || {
                let mut field = Field::numeric("length", Numeric::Continuous("Length", v, 0.0..=50.0));
                adapter::field(&ctx, &mut field, enabled);
            })
        };
        let mut length = 10.0;
        draw(&mut length, true);
        let tree = || adapter::descriptions(&ctx, |_| true).remove(0);
        let node = || {
            let NodeKind::Group { children, .. } = tree().root.kind else { panic!() };
            children[0].clone()
        };
        let post = |value| {
            adapter::enqueue_if(&ctx, Intent { instance: tree().instance, node: node().id, act: Act::Set(value), phase: Phase::Commit }, |_| true)
        };
        for value in [ValueData::Number(f64::NAN), ValueData::Number(f64::MAX), ValueData::Number(51.0), ValueData::Bool(true)] {
            let receipt = post(value);
            draw(&mut length, true);
            assert_eq!(receipt.get(), Some(&adapter::Status::Invalid));
            assert_eq!(length, 10.);
        }
        let disabled = post(ValueData::Number(25.0));
        draw(&mut length, false);
        assert_eq!(disabled.get(), Some(&adapter::Status::Invalid));
        assert_eq!(length, 10.);
        let removed = post(ValueData::Number(25.0));
        adapter::show(&ctx, "tool", Some(1), host::ToolHeader { icon: "", title: "Test" }, host::ToolActions::confirm(true), || {});
        assert_eq!(removed.get(), Some(&adapter::Status::Stale));
        assert_eq!(length, 10.);
    }
}
