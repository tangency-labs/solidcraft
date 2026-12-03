//! Shared chord keycaps and the search box of Preferences' title bar and the Browser's header.
use crate::icons;
use egui::{FontId, Rect, Response, Sense, Stroke, Ui, pos2, vec2};
use solidcraft_theme::Tokens;

fn chord_parts(chord: &str) -> Vec<&str> {
    // A literal plus key follows the separator, as in Ctrl++; keep its own full keycap.
    if let Some(prefix) = chord.strip_suffix('+') {
        let prefix = prefix.strip_suffix('+').unwrap_or(prefix);
        let mut parts: Vec<_> = prefix.split('+').filter(|part| !part.is_empty()).collect();
        parts.push("+");
        parts
    } else {
        // A plus with a space on each side is part of one keycap ("Middle + Right drag"), not
        // a separator.
        let bytes = chord.as_bytes();
        let mut parts = Vec::new();
        let mut start = 0;
        for (i, c) in chord.char_indices() {
            let spaced = i > 0 && bytes.get(i - 1) == Some(&b' ') && bytes.get(i + 1) == Some(&b' ');
            if c == '+' && !spaced {
                parts.push(chord.get(start..i).unwrap_or_default());
                start = i + 1;
            }
        }
        parts.push(chord.get(start..).unwrap_or_default());
        parts
    }
}

/// Natural width including padding for the focus ring and an empty binding's plus cue.
pub fn shortcut_binding_width(ui: &Ui, chord: &str, unassigned: &str) -> f32 {
    let t = Tokens::get();
    if chord.is_empty() {
        return super::ContentWidth::label(ui, unassigned) + t.space_12 + t.space_8 + t.space_4 * 2.0;
    }
    let parts = chord_parts(chord);
    parts
        .iter()
        .map(|part| ui.painter().layout_no_wrap((*part).to_owned(), FontId::monospace(t.font_small), t.form_dim).size().x + t.space_10)
        .sum::<f32>()
        + t.space_4 * parts.len().saturating_sub(1) as f32
        + t.space_4 * 2.0
}

/// One focusable binding, with a separate full keycap for every modifier and key; an empty
/// chord shows the host's `unassigned` text. Read-only callers keep exactly the same caps
/// without an interactive recorder target.
pub fn shortcut_binding(ui: &mut Ui, chord: &str, unassigned: &str, editable: bool) -> Response {
    let t = Tokens::get();
    let (rect, response) = ui.allocate_exact_size(
        vec2(shortcut_binding_width(ui, chord, unassigned), t.control_height),
        if editable { Sense::click() } else { Sense::hover() },
    );
    if editable && response.clicked() {
        response.request_focus();
    }
    let mut x = rect.left() + t.space_4;
    if chord.is_empty() {
        let ink = if editable { t.form_primary } else { t.form_dim };
        let icon = Rect::from_center_size(pos2(x + t.space_12 * 0.5, rect.center().y), vec2(t.space_12, t.space_12));
        icons::paint_ink(ui.painter(), icon, "plus", ink);
        let galley = ui.painter().layout_no_wrap(unassigned.to_owned(), FontId::proportional(t.font_label), ink);
        let rise = egui::galley_cap_ink_rise(ui.painter(), &galley);
        ui.painter().galley(pos2(icon.right() + t.space_8, rect.center().y - galley.size().y / 2.0 - rise), galley, ink);
    } else {
        for part in chord_parts(chord) {
            let width = ui.painter().layout_no_wrap(part.to_owned(), FontId::monospace(t.font_small), t.form_dim).size().x + t.space_10;
            super::CommandSearch::key(ui, pos2(x + width, rect.center().y), part);
            x += width + t.space_4;
        }
    }
    if response.has_focus() || (editable && response.hovered()) {
        ui.painter().rect_stroke(rect.shrink(0.5), t.radius_sm, Stroke::new(1.0, t.form_primary), egui::StrokeKind::Inside);
    }
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            if editable { egui::Role::Button } else { egui::Role::Label },
            ui.is_enabled(),
            if chord.is_empty() { unassigned } else { chord },
        )
    });
    if editable { response.on_hover_cursor(egui::CursorIcon::PointingHand) } else { response }
}

/// One binding cap of a [`binding_row`].
pub struct BindingSlot {
    /// The cap's text (a chord such as `Ctrl+Right drag`), or, while recording, what is held.
    pub text: String,
    /// Not a binding: the add (＋) cap, or the unassigned cap of a row without any.
    pub empty: bool,
}

/// What a row of [`binding_row`] shows.
pub struct BindingRow<'a> {
    /// The row's stable id: its scenario names and its egui id.
    pub id: &'a str,
    pub label: &'a str,
    /// A caption under the name (where the bindings come from).
    pub note: Option<String>,
    /// The name's hover text and its accessible name's extra part.
    pub hover: &'a str,
    pub slots: Vec<BindingSlot>,
    /// Whether the caps and the row's buttons can be clicked.
    pub editing: bool,
    /// The slot being recorded, drawn as the primary button.
    pub recording: Option<usize>,
    /// The slot open for changing elsewhere: its keycaps stay as they are, outlined, and the row
    /// is marked as while recording.
    pub selected: Option<usize>,
    /// The empty cap's text when the row has no binding.
    pub unassigned: &'a str,
    /// The hover text of an editable cap and of the add cap.
    pub cap_hint: &'a str,
    /// The row's buttons at its end: (kind, icon, enabled, label).
    pub actions: Vec<(&'static str, &'static str, bool, &'a str)>,
    /// Scenario names: `{prefix}:bindings:{id}`, `{prefix}:capture:{id}[:{slot}]`,
    /// `{prefix}:{kind}:{id}`, and the handle `{handle}:{id}[:{slot}]`.
    pub prefix: &'a str,
    pub handle: &'a str,
    /// The text a settings search matches the row by.
    pub search_label: &'a str,
    /// A settings search is under way: the row is built even off screen.
    pub filtering: bool,
}

/// What was clicked in a [`binding_row`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingEvent {
    Slot(usize),
    Action(&'static str),
}

/// A row of the Keyboard Shortcuts and Navigation pages: the name with a caption under it, the
/// bindings as keycaps that wrap (and scroll sideways when one is still too wide), and buttons at
/// the end. A row being recorded is highlighted with an accent strip; off-screen rows aren't
/// built. Tokens: `control_height, font_label, font_caption, form_ink, text_dim, form_primary,
/// selected_bg, dialog_rule, radius_md, space_3/4/8/14`.
pub fn binding_row(ui: &mut Ui, row: &BindingRow<'_>) -> Option<BindingEvent> {
    let t = Tokens::get();
    let widths: Vec<f32> = row
        .slots
        .iter()
        .enumerate()
        .map(|(slot, s)| {
            if row.recording == Some(slot) {
                super::ContentWidth::button(ui, &s.text)
            } else if !s.empty {
                shortcut_binding_width(ui, &s.text, row.unassigned)
            } else if row.slots.len() == 1 {
                shortcut_binding_width(ui, "", row.unassigned)
            } else {
                t.control_height
            }
        })
        .collect();
    let width = ui.available_width().max(0.0);
    let actions_width =
        if row.editing && !row.actions.is_empty() { t.control_height * row.actions.len() as f32 + t.space_4 * (row.actions.len() - 1) as f32 } else { 0.0 };
    // The name column fits the caption too, so a short name ("Fit") doesn't wrap it letter by letter.
    let note_width =
        row.note.as_ref().map_or(0.0, |s| ui.painter().layout_no_wrap(s.clone(), FontId::proportional(t.font_caption), t.text_dim).size().x);
    let name_width = super::ContentWidth::label(ui, row.label).max(note_width).min(width * 0.45);
    let widest = widths.iter().copied().fold(0.0, f32::max);
    let beside = width - name_width - t.space_14 - actions_width - t.space_8 >= widest;
    let controls_width = (width - actions_width - t.space_8 - if beside { name_width + t.space_14 } else { 0.0 }).max(0.0);
    let mut lines = 1usize;
    let mut line_width = 0.0;
    for next in &widths {
        if line_width > 0.0 && line_width + t.space_8 + next > controls_width.max(widest) {
            lines += 1;
            line_width = 0.0;
        }
        line_width += if line_width > 0.0 { t.space_8 + next } else { *next };
    }
    let mut name_text = egui::text::LayoutJob::simple(row.label.to_owned(), FontId::proportional(t.font_label), t.form_ink, 0.0);
    if let Some(note) = &row.note {
        name_text.append(&format!("\n{note}"), 0.0, egui::TextFormat::simple(FontId::proportional(t.font_caption), t.text_dim));
    }
    name_text.wrap.max_width = if beside { name_width.max(1.0) } else { width.max(1.0) };
    let label_galley = ui.painter().layout_job(name_text);
    let label_height = label_galley.size().y.max(t.control_height);
    let control_height = lines as f32 * t.control_height + lines.saturating_sub(1) as f32 * t.space_4;
    let height = if beside { label_height.max(control_height) } else { label_height + control_height + t.space_4 } + t.space_8;
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    super::settings_search::follow(ui, row.search_label, rect);
    if !row.filtering && row.recording.is_none() && row.selected.is_none() && !ui.is_rect_visible(rect) {
        return None;
    }
    if row.filtering {
        super::settings_search::reveal(ui);
        super::settings_search::push_force(ui);
    }
    // The rows wrap their bindings instead of using Table, but recording and hover share its
    // selection language. The surrounding card's padding holds the accent strip.
    let highlight = rect.expand2(vec2(t.space_8, 0.0));
    let hovered = row.editing && ui.is_enabled() && ui.rect_contains_pointer(rect);
    if row.recording.is_some() || row.selected.is_some() {
        let fill = if hovered { t.selected_bg.lerp_to_gamma(t.form_primary, 0.08) } else { t.selected_bg };
        ui.painter().rect_filled(highlight, t.radius_md, fill);
        let bar = Rect::from_min_max(highlight.min, pos2(highlight.left() + t.space_3, highlight.bottom()));
        ui.painter().with_clip_rect(ui.clip_rect().intersect(bar)).rect_filled(highlight, t.radius_md, t.form_primary);
    } else if hovered {
        ui.painter().rect_filled(highlight, t.radius_md, t.text.gamma_multiply(0.06));
    }
    let mut event = None;
    ui.push_id(row.id, |ui| {
        use super::container::BackingTooltipExt;
        let name = Rect::from_min_size(rect.min + vec2(0.0, t.space_4), vec2(if beside { name_width } else { width }, label_height));
        let rise = egui::galley_cap_ink_rise(ui.painter(), &label_galley);
        ui.painter().galley(pos2(name.left(), name.center().y - label_galley.size().y / 2.0 - rise), label_galley, t.form_ink);
        let response = ui.interact(name, ui.scope_id().with("command"), Sense::hover()).backing_on_hover_text(row.hover);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), format!("{} ({})", row.label, row.hover)));
        let top = if beside { name.top() } else { name.bottom() + t.space_4 };
        let total = widths.iter().sum::<f32>() + widths.len().saturating_sub(1) as f32 * t.space_8;
        let left = if beside { rect.right() - actions_width - t.space_8 - total.min(controls_width) } else { rect.left() };
        let used_width = total.min(controls_width);
        let controls = Rect::from_min_size(pos2(left, top), vec2(used_width, control_height));
        solidcraft_ui_registry::publish_rect(&format!("{}:bindings:{}", row.prefix, row.id), controls);
        let mut draw = |ui: &mut Ui| {
            ui.allocate_ui_with_layout(vec2(used_width.max(widest), t.control_height), egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true), |ui| {
                ui.spacing_mut().item_spacing = vec2(t.space_8, t.space_4);
                for (slot, s) in row.slots.iter().enumerate() {
                    let capture = if row.recording == Some(slot) {
                        super::button(ui, &s.text, super::Button::Primary)
                    } else if !s.empty {
                        shortcut_binding(ui, &s.text, row.unassigned, row.editing)
                    } else if row.slots.len() == 1 {
                        shortcut_binding(ui, "", row.unassigned, row.editing)
                    } else {
                        let (r, _) = ui.allocate_exact_size(vec2(t.control_height, t.control_height), Sense::hover());
                        super::quiet_icon_button_at(ui, r, "plus", row.cap_hint)
                    };
                    if row.selected == Some(slot) {
                        ui.painter().rect_stroke(capture.rect, t.radius_sm, Stroke::new(2.0, t.form_primary), egui::StrokeKind::Outside);
                    }
                    if row.editing {
                        let capture = capture.backing_on_hover_text(row.cap_hint);
                        let name = if slot == 0 { row.id.to_owned() } else { format!("{}:{slot}", row.id) };
                        solidcraft_ui_registry::publish_target(&format!("{}:capture:{name}", row.prefix), capture.rect);
                        if ui.is_rect_visible(capture.rect) {
                            solidcraft_ui_registry::publish_handle(&format!("{}:{name}", row.handle), capture.rect.center());
                        }
                        if capture.clicked() {
                            capture.surrender_focus();
                            event = Some(BindingEvent::Slot(slot));
                        }
                    }
                }
            });
        };
        ui.scope_builder(egui::UiBuilder::new().max_rect(controls).layout(egui::Layout::top_down(egui::Align::Min)), |ui| {
            if widest > controls_width {
                egui::ScrollArea::horizontal().id_salt("binding_scroll").auto_shrink([false, true]).show(ui, &mut draw);
            } else {
                draw(ui);
            }
        });
        if row.editing && !row.actions.is_empty() {
            let actions = Rect::from_min_size(pos2(rect.right() - actions_width, top), vec2(actions_width, t.control_height));
            ui.scope_builder(egui::UiBuilder::new().max_rect(actions).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
                ui.spacing_mut().item_spacing.x = t.space_4;
                for (kind, icon, enabled, label) in &row.actions {
                    let button = ui
                        .add_enabled_ui(*enabled, |ui| {
                            let (r, _) = ui.allocate_exact_size(vec2(t.control_height, t.control_height), Sense::hover());
                            super::quiet_icon_button_at(ui, r, icon, label)
                        })
                        .inner;
                    solidcraft_ui_registry::publish_target(&format!("{}:{kind}:{}", row.prefix, row.id), button.rect);
                    if button.clicked() {
                        event = Some(BindingEvent::Action(kind));
                    }
                }
            });
        }
    });
    super::settings_search::remember(ui, row.search_label, rect);
    t.secondary_hline(ui.painter(), rect.x_range(), rect.bottom(), t.dialog_rule);
    if row.filtering {
        super::settings_search::pop_force(ui);
    }
    event
}

/// The shortcut pill at the end of a search field names the key that focuses it, as this platform
/// names it: "Cmd F" on macOS, where the shortcut is Cmd+F, and "Ctrl F" elsewhere (#22641).
fn pill_chord(mac: bool) -> String {
    chord_label_for_platform("Ctrl+F", mac).replace('+', " ")
}

/// Native text editing with the same token frame and leading magnifier as command search. Its frame
/// and clear button are published as `{prefix}:search:frame` and `{prefix}:search:clear`.
pub fn preferences_search_field(ui: &mut Ui, id: egui::Id, value: &mut String, hint: &str, prefix: &str) -> Response {
    let t = Tokens::get();
    let height = t.form_close_size;
    let (r, _) = ui.allocate_exact_size(vec2(super::metrics::dimension(ui.available_width()), height), Sense::hover());
    let search = SearchBox::frame(ui, r, id, t.control_radius, None, prefix);
    let show_clear = !value.is_empty();
    let clear_side = if show_clear {
        height
    } else {
        super::CommandSearch::key(ui, r.right_center() - vec2(t.space_6, 0.0), &pill_chord(cfg!(target_os = "macos"))) + t.space_12
    };
    let response = search.editor(ui, value, hint, usize::MAX, clear_side);
    if show_clear {
        let clear_rect = Rect::from_center_size(pos2(r.right() - height * 0.5, r.center().y), vec2(height, height));
        let clear = ui.push_id(id.with("clear"), |ui| super::quiet_icon_button_at(ui, clear_rect, "close", "Clear")).inner;
        solidcraft_ui_registry::publish_handle(&format!("{prefix}:search:clear"), clear_rect.center());
        if clear.clicked() {
            value.clear();
        }
    }
    response
}

/// A search box: one token frame, the magnifier at its leading end, then a frameless editor, with
/// room at its trailing end for the caller's buttons. Preferences' search and the Browser's share it.
pub struct SearchBox {
    rect: Rect,
    id: egui::Id,
    frame: Response,
    /// The magnifier, when it is a button ([`SearchBox::frame`]'s `end`).
    pub magnifier: Option<Response>,
}

impl SearchBox {
    /// Paints the frame in `rect` with `radius` corners, its border `form_primary` while the field
    /// `id` has the keyboard, and the magnifier: an icon, or a button labelled `end` (it ends the
    /// search; the caller reads [`SearchBox::magnifier`]). The frame is published as `{prefix}:search:frame`.
    /// Tokens: `control_fill, control_border, form_primary, form_dim, space_4/8/14`; quiet icon button tokens.
    pub fn frame(ui: &mut Ui, rect: Rect, id: egui::Id, radius: impl Into<egui::CornerRadius>, end: Option<&str>, prefix: &str) -> Self {
        let t = Tokens::get();
        let frame = ui.interact(rect, id.with("frame"), Sense::click());
        let focused = ui.memory(|m| m.has_focus(id));
        let border = if focused { Stroke::new(1.0, t.form_primary) } else { t.control_border_stroke(t.control_border) };
        ui.painter().rect(rect, radius, t.control_fill, border, egui::StrokeKind::Inside);
        let side = t.space_14;
        let icon = Rect::from_center_size(pos2(rect.left() + t.space_8 + side * 0.5, rect.center().y), vec2(side, side));
        let magnifier = match end {
            Some(label) => {
                let button = Rect::from_center_size(icon.center(), egui::Vec2::splat(rect.height() - 2.0 * t.space_4));
                Some(ui.push_id(id.with("magnifier"), |ui| super::quiet_icon_button_at(ui, button, "zoom", label)).inner)
            }
            None => {
                icons::paint_ink(ui.painter(), icon, "zoom", t.form_dim);
                None
            }
        };
        solidcraft_ui_registry::publish_rect(&format!("{prefix}:search:frame"), rect);
        Self { rect, id, frame, magnifier }
    }

    /// The frameless editor, from the magnifier to `trailing` short of the frame's end, holding at
    /// most `limit` characters; a click on the frame's empty part gives it the keyboard.
    /// Tokens: `font_label, form_ink, space_4/6/8/14`.
    pub fn editor(&self, ui: &mut Ui, value: &mut String, hint: &str, limit: usize, trailing: f32) -> Response {
        let t = Tokens::get();
        let r = self.rect;
        let start = r.left() + t.space_8 + t.space_14 + t.space_6;
        let editor = Rect::from_min_max(pos2(start.min(r.right()), r.top()), pos2((r.right() - trailing).max(start - t.space_6), r.bottom()));
        let response = ui
            .scope_builder(egui::UiBuilder::new().max_rect(editor), |ui| {
                ui.set_clip_rect(ui.clip_rect().intersect(editor));
                // As in command search: egui 0.37 floors a text edit's height at the theme's
                // interact height, which centered the text below the field's middle (#22642).
                ui.spacing_mut().interact_size.y = editor.height();
                let mut response = ui.add_sized(
                    editor.size(),
                    // As tall as the frame, not a field's height: the editor stays inside its box.
                    super::fields::text_input(egui::TextEdit::singleline(value))
                        .min_size(vec2(0.0, editor.height()))
                        .id(self.id)
                        .char_limit(limit)
                        .hint_text(solidcraft_ui_text::tr_label(hint))
                        .font(FontId::proportional(t.font_label))
                        .text_color(t.form_ink)
                        .margin(vec2(t.space_4, 0.0))
                        .clip_text(true)
                        .frame(egui::Frame::NONE),
                );
                super::text_menu::menu(ui, &mut response, value, super::text_menu::Field::LINE.limited(limit));
                response
            })
            .inner;
        if self.frame.clicked() {
            response.request_focus();
        }
        super::layout::publish(ui, &response, egui::Role::TextInput);
        response.widget_info(|| {
            let mut info = egui::WidgetInfo::labeled(egui::Role::TextInput, ui.is_enabled(), solidcraft_ui_text::tr_label(hint));
            info.current_text_value = Some(value.clone());
            info
        });
        response
    }
}

/// A stored chord as this platform names it: on macOS Ctrl is the primary modifier, shown as
/// Cmd, and Alt is Option; elsewhere the chord is unchanged. A recorded macOS Control+Command
/// chord (`Ctrl+Cmd+…`) names both keys explicitly, so its Ctrl stays.
pub fn chord_label(key: &str) -> String {
    chord_label_for_platform(key, cfg!(target_os = "macos"))
}

pub fn chord_label_for_platform(key: &str, mac: bool) -> String {
    let both = key.starts_with("Ctrl+Cmd+");
    key.split('+')
        .map(|part| match (mac, part) {
            (true, "Ctrl") if !both => "Cmd",
            (true, "Alt") => "Option",
            _ => part,
        })
        .collect::<Vec<_>>()
        .join("+")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_field_pill_names_the_shortcut_as_the_platform_names_it() {
        // #22641: the pill was a literal "Ctrl F" even on macOS, where the shortcut is Cmd+F.
        assert_eq!(pill_chord(true), "Cmd F");
        assert_eq!(pill_chord(false), "Ctrl F");
    }

    #[test]
    fn an_empty_search_field_draws_the_pill_with_that_label() {
        let ctx = crate::test_support::context();
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 100.0))), ..Default::default() };
        let mut value = String::new();
        let output = crate::test_support::raw_frame(&ctx, input, |ui| {
            preferences_search_field(ui, egui::Id::unique("prefs_search"), &mut value, "Search settings", "prefs");
        });
        let expected = pill_chord(cfg!(target_os = "macos"));
        assert!(
            output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == expected)),
            "the field ends with a pill naming the shortcut: {expected}"
        );
    }
}
