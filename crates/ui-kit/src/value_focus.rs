//! Numeric editing and keyboard focus bookkeeping. Not a drawn element, so it
//! lives outside the element files the gallery guard checks.

use solidcraft_display_units::{shown, typed};
use std::sync::Arc;

/// A short pause disambiguates a unit such as `m` while `mm` is being typed.
const UNIT_PREFIX_PAUSE: std::time::Duration = std::time::Duration::from_millis(300);

#[derive(Clone)]
struct NumericEdit {
    id: egui::Id,
    text: String,
    edited_at: f64,
    pass: u64,
}

fn numeric_edit_id() -> egui::Id {
    egui::Id::unique("sc_numeric_edit")
}

/// The text a number field showed when it took the keyboard, and the exact value it showed.
#[derive(Clone)]
struct Shown {
    text: String,
    value: f64,
    /// The last pass the field had the keyboard: egui reads the text up to two passes later.
    focused: u64,
    /// What the typed text last read as: a value from anywhere else (an arrow-key step,
    /// assistive technology, the owner) is shown afresh, so leaving the field keeps it.
    typed: Option<f64>,
}

/// The text a number field is edited as, from what its formatter gave: with `-` for a minus, and no
/// sign on a number that rounds to zero (`-0.00`). People read [`shown`] of it.
pub(crate) fn number_text(formatted: &str) -> String {
    let text = typed(formatted);
    let zero = text.strip_prefix('-').filter(|rest| {
        let mut digits = rest.chars().take_while(|c| c.is_ascii_digit() || matches!(c, '.' | ',')).peekable();
        digits.peek().is_some() && digits.all(|c| !matches!(c, '1'..='9'))
    });
    zero.map_or_else(|| text.to_string(), str::to_owned)
}

/// Add `drag`, shown by `format` and read by `parse`, so that its text is read back only when
/// it was edited. The shown text is the value rounded for display (10 mm is "0.3937" in
/// inches), and egui's DragValue reads its text back when it loses the keyboard: focusing the
/// field and leaving it, or typing the shown text back, set 9.99998 mm and reported a change.
/// Text that is still what the field showed when it took the keyboard keeps the exact value.
///
/// The number is painted with a real minus sign, also while the field has the keyboard
/// ([`paint_minus`]). The text it is edited as is the one that is typed, copied and read back, with
/// `-`.
pub(crate) fn add_number<'a>(
    ui: &mut egui::Ui,
    drag: egui::DragValue<'a>,
    format: impl 'a + Fn(f64, std::ops::RangeInclusive<usize>) -> String,
    parse: impl 'a + Fn(&str) -> Option<f64>,
) -> egui::Response {
    let id = ui.next_auto_id();
    let key = id.with("sc_number_shown");
    let (shown_ctx, parse_ctx) = (ui.ctx().clone(), ui.ctx().clone());
    let drag = drag
        .custom_formatter(move |value, decimals| {
            let text = number_text(&format(value, decimals));
            let editing = shown_ctx.memory(|memory| memory.has_focus(id));
            // Taken when the field takes the keyboard (no entry, or one from an earlier focus)
            // and when its value changes other than by typing.
            let pass = shown_ctx.cumulative_pass_nr();
            let stale = shown_ctx
                .data(|data| data.get_temp::<Shown>(key))
                .is_none_or(|shown| pass > shown.focused + 1 || (shown.value != value && shown.typed != Some(value)));
            if stale && editing {
                shown_ctx.data_mut(|data| data.insert_temp(key, Shown { text: text.clone(), value, focused: pass, typed: None }));
            }
            if editing { text } else { shown(&text).into_owned() }
        })
        .custom_parser(move |text| {
            let shown = parse_ctx.data(|data| data.get_temp::<Shown>(key));
            match shown {
                Some(shown) if shown.text.trim() == text.trim() => Some(shown.value),
                Some(shown) => {
                    let typed = parse(text);
                    parse_ctx.data_mut(|data| data.insert_temp(key, Shown { typed, ..shown }));
                    typed
                }
                None => parse(text),
            }
        });
    let from = next_shape(ui);
    let response = ui.add(drag);
    paint_minus(ui, id, from);
    note_value_focus(ui.ctx(), &response);
    let (pass, focus) = (ui.ctx().cumulative_pass_nr(), ui.memory(|memory| memory.has_focus(id)));
    ui.data_mut(|data| {
        let Some(shown) = data.get_temp::<Shown>(key) else { return };
        if focus {
            data.insert_temp(key, Shown { focused: pass, ..shown });
        } else if pass > shown.focused + 2 {
            data.remove::<Shown>(key);
        }
    });
    response
}

/// Right after typing or pasting in a value field, writes each minus sign, and each dash that
/// stands for one, as `-` ([`typed`]). So the field's own controls, its owner and the design it is
/// saved in always get the `-` they read. The cursor stays: one character stands for one.
pub(crate) fn fold_typed_minus(response: &egui::Response, value: &mut String) {
    if response.changed()
        && let std::borrow::Cow::Owned(read) = typed(value)
        && read != *value
    {
        *value = read;
        // The field drew what was typed: draw what it holds now.
        response.ctx.request_repaint();
    }
}

/// Lays out the text of a value field in `font` as people read it, with a real minus sign on its
/// negative numbers ([`shown`]). The field still holds the `-` that was typed, so the cursor, the
/// selection, copying and undo work on that text: one character is painted for one. `wrap` is the
/// width a field of several lines wraps at. Its ink is the field's own.
pub(crate) fn value_galley(ui: &egui::Ui, text: &str, font: &egui::FontId, wrap: Option<f32>) -> Arc<egui::Galley> {
    let (text, font, ink) = (shown(text).into_owned(), font.clone(), egui::Color32::PLACEHOLDER);
    let mut job = match wrap {
        Some(width) => egui::text::LayoutJob::simple(text, font.clone(), ink, width),
        None => egui::text::LayoutJob::simple_singleline(text, font.clone(), ink),
    };
    // As egui lays out a text field: spaces typed at the end count, and so does its line spacing.
    job.keep_trailing_whitespace = true;
    let line = ui.fonts_mut(|fonts| fonts.row_height(&font)) + ui.spacing().extra_text_line_spacing;
    for section in &mut job.sections {
        section.format.line_height = Some(line);
    }
    ui.fonts_mut(|fonts| fonts.layout_job(job))
}

/// Where the next shape painted in `ui` goes, for [`paint_minus`].
pub(crate) fn next_shape(ui: &egui::Ui) -> egui::layers::ShapeIdx {
    ui.ctx().graphics(|graphics| graphics.get(ui.layer_id()).map_or(egui::layers::ShapeIdx(0), |list| list.next_idx()))
}

/// Paints the text of the number field `id`, drawn since `from`, with a real minus sign while it is
/// edited, in the frame that ends the edit as well. egui's DragValue takes no layouter, so this swaps
/// the text it painted for the one people read ([`shown`]), in the same style and with the same
/// selection. What is typed, copied, undone and read back is still the `-` of the field.
pub(crate) fn paint_minus(ui: &egui::Ui, id: egui::Id, from: egui::layers::ShapeIdx) {
    let layer = ui.layer_id();
    let mut found = None;
    ui.ctx().graphics_mut(|graphics| {
        let Some(list) = graphics.get_mut(layer) else { return };
        for at in (from.0..list.next_idx().0).map(egui::layers::ShapeIdx) {
            list.mutate_shape(at, |entry| {
                if let egui::Shape::Text(text) = &entry.shape
                    && shown(text.galley.text()) != text.galley.text()
                {
                    found = Some((at, Arc::clone(&text.galley)));
                }
            });
        }
    });
    let Some((at, typed)) = found else { return };
    let Some(mut read) = minus_galley(ui, &typed) else { return };
    let edited = ui.memory(|memory| memory.has_focus(id)).then(|| egui::TextEdit::load_state(ui.ctx(), id)).flatten();
    let range = edited.and_then(|state| state.cursor.range(&read));
    if let Some(range) = range {
        egui::text_selection::visuals::paint_text_selection(&mut read, ui.visuals(), &range, None);
    }
    // Centred text would move by half of what a wider sign adds: the end stays where it is.
    let moved = typed.pos_from_cursor(typed.end()).min - read.pos_from_cursor(read.end()).min;
    // The cursor before a wider sign belongs at the left end of that sign.
    let caret = range.map(|range| {
        let place = |galley: &egui::Galley| galley.pos_from_cursor(range.primary).min;
        place(&read) + moved - place(&typed)
    });
    let stroke = ui.visuals().text_cursor.stroke;
    ui.ctx().graphics_mut(|graphics| {
        let Some(list) = graphics.get_mut(layer) else { return };
        for later in (at.0 + 1..list.next_idx().0).map(egui::layers::ShapeIdx) {
            list.mutate_shape(later, |entry| {
                if let egui::Shape::LineSegment { points, stroke: line } = &mut entry.shape
                    && *line == stroke
                {
                    points.iter_mut().for_each(|point| *point += caret.unwrap_or_default());
                }
            });
        }
        list.mutate_shape(at, |entry| {
            if let egui::Shape::Text(text) = &mut entry.shape {
                text.pos += moved;
                text.galley = read;
            }
        });
    });
}

/// The text of `typed`, a line in one style, with real minus signs. Every other character stays where
/// it is, so the cursor and a click find their places as in the field's own text: a sign that is wider
/// than the hyphen reaches out to the left, for the first one into the field's margin.
fn minus_galley(ui: &egui::Ui, typed: &egui::Galley) -> Option<Arc<egui::Galley>> {
    use egui::text::{ByteIndex, LayoutSection};
    let [style] = typed.job.sections.as_slice() else { return None };
    let font = &style.format.font_id;
    let mut job = egui::text::LayoutJob { text: shown(typed.text()).into_owned(), sections: Vec::new(), ..(*typed.job).clone() };
    let mut start = 0;
    let mut push = |end: usize, leading_space: f32| {
        if end > start {
            job.sections.push(LayoutSection { leading_space, byte_range: ByteIndex(start)..ByteIndex(end), ..style.clone() });
            start = end;
        }
    };
    let changed: Vec<_> = job
        .text
        .char_indices()
        .zip(typed.text().chars())
        .filter(|((_, read), typed)| read != typed)
        .map(|((at, read), was)| (at, read, was))
        .collect();
    for (at, read, was) in changed {
        push(at, 0.0);
        push(at + read.len_utf8(), ui.fonts_mut(|fonts| fonts.glyph_width(font, was) - fonts.glyph_width(font, read)));
    }
    push(job.text.len(), 0.0);
    Some(ui.fonts_mut(|fonts| fonts.layout_job(job)))
}

/// [`add_number`] with egui's own number text, for a field without a formatter of its own.
pub(crate) fn add_plain_number<'a>(ui: &mut egui::Ui, drag: egui::DragValue<'a>, parse: impl 'a + Fn(&str) -> Option<f64>) -> egui::Response {
    let formatter = ui.style().number_formatter.clone();
    add_number(ui, drag, move |value, decimals| formatter.format(value, decimals), parse)
}

/// Whether the next `DragValue` to be added in `ui` (identified by `id`) is hovered, clipped to
/// `ui.clip_rect()`, and not covered by another layer.
pub(crate) fn hovered_number(ui: &egui::Ui, id: egui::Id) -> bool {
    ui.is_enabled()
        && ui.ctx().read_response(id).is_some_and(|last| {
            ui.input(|i| i.pointer.hover_pos())
                .is_some_and(|p| last.rect.intersect(ui.clip_rect()).contains(p) && ui.ctx().layer_id_at(p).is_none_or(|top| top == last.layer_id))
        })
}

/// Read and claim any focused or hover step count (`1.0` per arrow/notch, `10.0` with Shift,
/// `0.1` with Alt) for the next `DragValue` in `ui`.
pub(crate) fn take_numeric_step_delta(ui: &egui::Ui) -> f64 {
    let Some(host) = crate::expressions(ui.ctx()) else { return 0.0 };
    let id = ui.next_auto_id();
    host.numeric_step_delta(ui, id, hovered_number(ui, id))
}

/// Apply any numeric step for the next `DragValue` in `ui` to `value` (multiplied by `step_size`
/// and optionally clamped to `range`), returning whether `value` changed.
pub(crate) fn step_f64(ui: &egui::Ui, value: &mut f64, range: Option<std::ops::RangeInclusive<f64>>, step_size: f64) -> bool {
    let steps = take_numeric_step_delta(ui);
    if steps == 0.0 || !steps.is_finite() || step_size <= 0.0 || !step_size.is_finite() {
        return false;
    }
    let raw = *value + steps * step_size;
    if !raw.is_finite() {
        return false;
    }
    let next = match range {
        Some(range) => raw.clamp(*range.start(), *range.end()),
        None => raw,
    };
    if next != *value {
        *value = next;
        true
    } else {
        false
    }
}

/// Record a numeric editor's text without changing its editing or completion contract.
/// Native number controls supply None on frames when their parser was not called.
/// `edited` includes typing that did not parse to a changed numeric value.
/// Completion or stepping sets `committed` to accept an explicitly chosen value immediately.
/// Only an unfinished unit delays the preview; complete values remain immediate.
pub fn note_numeric_edit(ui: &egui::Ui, response: &egui::Response, text: Option<&str>, edited: bool, committed: bool) {
    let ctx = ui.ctx();
    let previous = ctx.data(|data| data.get_temp::<NumericEdit>(numeric_edit_id()));
    if committed || !response.has_focus() || response.lost_focus() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        if previous.as_ref().is_some_and(|edit| edit.id == response.id) {
            ctx.data_mut(|data| data.remove::<NumericEdit>(numeric_edit_id()));
        }
        return;
    }
    let previous = previous.filter(|edit| edit.id == response.id);
    let Some(text) = text.or_else(|| previous.as_ref().map(|edit| edit.text.as_str())) else { return };
    if !crate::expressions(ctx).is_some_and(|host| pending_unit(host.as_ref(), text)) {
        ctx.data_mut(|data| data.remove::<NumericEdit>(numeric_edit_id()));
        return;
    }
    let edited_at = if edited {
        ui.input(|i| i.time)
    } else if let Some(edit) = previous.as_ref().filter(|edit| edit.text == text) {
        edit.edited_at
    } else {
        // Focusing an existing complete value, or changing it outside text editing, keeps
        // the existing immediate preview behaviour.
        ctx.data_mut(|data| data.remove::<NumericEdit>(numeric_edit_id()));
        return;
    };
    let edit = NumericEdit { id: response.id, text: text.to_owned(), edited_at, pass: ctx.cumulative_pass_nr() };
    ctx.data_mut(|data| data.insert_temp(numeric_edit_id(), edit));
}

/// Whether live previews may consume numeric fields this pass. Enter and focus loss commit
/// immediately. A pending prefix requests a repaint so a quiet editor publishes after the pause.
pub fn numeric_preview_ready(ctx: &egui::Context) -> bool {
    let Some(edit) = ctx.data(|data| data.get_temp::<NumericEdit>(numeric_edit_id())) else { return true };
    // The viewport schedules its preview before the dialog draws this pass, so it consumes
    // the previous pass's fields. Also allow a host that schedules after drawing its fields.
    if ctx.cumulative_pass_nr().saturating_sub(edit.pass) > 1 || !ctx.memory(|m| m.has_focus(edit.id)) {
        return true;
    }
    // A queued edit must reach the field before an expired timer, or an Enter in the same
    // frame, can publish its old text (`m` then Enter must not release the earlier `2m`).
    // This matters when the host schedules previews before processing the current inputs.
    if ctx.input(|i| {
        i.events.iter().any(|event| {
            matches!(
                event,
                egui::Event::Text(_)
                    | egui::Event::Paste(_)
                    | egui::Event::Cut
                    | egui::Event::Key { key: egui::Key::Backspace | egui::Key::Delete, pressed: true, .. }
            )
        })
    }) {
        ctx.request_repaint();
        return false;
    }
    if ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
        return true;
    }
    let remaining = edit.edited_at + UNIT_PREFIX_PAUSE.as_secs_f64() - ctx.input(|i| i.time);
    if remaining > 0.0
        && let Ok(delay) = std::time::Duration::try_from_secs_f64(remaining)
    {
        ctx.request_repaint_after(delay);
        false
    } else {
        true
    }
}

pub(super) fn pending_unit(host: &dyn crate::Expressions, text: &str) -> bool {
    // A separator terminates the unit. Keep whole identifiers together so a parameter such
    // as `width2m` never looks like a number followed by `m`.
    let start = text.char_indices().rev().find(|(_, c)| !(c.is_alphanumeric() || *c == '_')).map_or(0, |(at, c)| at + c.len_utf8());
    let word = text.get(start..).unwrap_or_default();
    let unit_start = word.char_indices().rev().find(|(_, c)| !c.is_alphabetic()).map_or(0, |(at, c)| at + c.len_utf8());
    let unit = word.get(unit_start..).unwrap_or_default();
    let number = word.get(..unit_start).unwrap_or_default();
    if unit.is_empty() || !host.unit_is_prefix(unit) {
        return false;
    }
    if !number.is_empty() {
        return crate::parse_number(number).is_some();
    }
    host.is_unit(unit) || text.get(..start).unwrap_or_default().trim_end().chars().next_back().is_some_and(|c| c.is_ascii_digit() || c == ')')
}

/// Collect the expression editors drawn by a form, in display order.
pub fn value_fields(ctx: &egui::Context, draw: impl FnOnce() -> bool) -> (bool, Vec<(egui::Id, usize)>) {
    let id = egui::Id::unique("sc_value_fields");
    ctx.data_mut(|data| data.insert_temp(id, Vec::<(egui::Id, usize)>::new()));
    let enter = draw();
    let fields = ctx.data_mut(|data| data.remove_temp::<Vec<(egui::Id, usize)>>(id)).unwrap_or_default();
    (enter, fields)
}

/// The expression editor the form drew last so far, in [`value_fields`].
pub fn last_value_field(ctx: &egui::Context) -> Option<egui::Id> {
    ctx.data(|data| data.get_temp::<Vec<(egui::Id, usize)>>(egui::Id::unique("sc_value_fields"))).and_then(|fields| fields.last().map(|(id, _)| *id))
}

/// True while a text editor drawn by the kit holds the keyboard. A dialog uses this to keep at
/// most one field looking active: its pick fields drop their accent ring while a text field
/// has the keyboard (#10066).
pub fn editor_has_focus(ctx: &egui::Context) -> bool {
    ctx.data(|data| data.get_temp::<egui::Id>(egui::Id::unique("sc_focused_editor")))
        .is_some_and(|id| ctx.memory(|memory| memory.focused() == Some(id)))
}

/// Only value boxes drawn this pass can receive the keyboard after a viewport pick.
pub fn canvas_value_fields(ctx: &egui::Context) -> Vec<(egui::Id, usize)> {
    ctx.data(|data| data.get_temp::<(u64, Vec<(egui::Id, usize)>)>(egui::Id::unique("sc_canvas_value_focus")))
        .filter(|(pass, _)| *pass == ctx.cumulative_pass_nr())
        .map(|(_, fields)| fields)
        .unwrap_or_default()
}

fn value_focus_id() -> egui::Id {
    egui::Id::unique("sc_value_focus")
}

/// Note a value field (an expression, a number, a value box on the canvas) that holds the
/// keyboard, so the app knows a number pad can type into it (#24022).
pub fn note_value_focus(ctx: &egui::Context, response: &egui::Response) {
    // The widget's own focus, not `Response::has_focus`, which also asks that the window have it.
    if ctx.memory(|memory| memory.has_focus(response.id)) {
        ctx.data_mut(|data| data.insert_temp(value_focus_id(), response.id));
    }
}

/// The field that holds the keyboard, if it is a value field.
pub fn focused_value_field(ctx: &egui::Context) -> Option<egui::Id> {
    // The last value field to hold the keyboard: ids are per field, so it still holding it means
    // the one holding it now is that value field.
    ctx.data(|data| data.get_temp::<egui::Id>(value_focus_id())).filter(|id| ctx.memory(|memory| memory.has_focus(*id)))
}
