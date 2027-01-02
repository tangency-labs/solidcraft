//! Numeric editing and keyboard focus bookkeeping. Not a drawn element, so it
//! lives outside the element files the gallery guard checks.

/// A short pause disambiguates a unit such as `m` while `mm` is being typed.
const UNIT_PREFIX_PAUSE: std::time::Duration = std::time::Duration::from_millis(300);

#[derive(Clone)]
struct NumericEdit {
    id: egui::Id,
    text: String,
    edited_at: f64,
    pass: u64,
    /// The window (viewport) the field is in: its passes count the pause, and its focus map
    /// holds the field (a dialog in its own window, #34244 review).
    viewport: egui::ViewportId,
}

/// The unfinished units being typed, at most one for each window: a field of one window neither
/// replaces nor ends that of another (#34244 review).
fn numeric_edits(ctx: &egui::Context) -> Vec<NumericEdit> {
    ctx.data(|data| data.get_temp(numeric_edits_id())).unwrap_or_default()
}

fn numeric_edits_id() -> egui::Id {
    egui::Id::unique("sc_numeric_edits")
}

/// Keeps `edit` as the one of `ctx`'s window; `None` ends it.
fn set_numeric_edit(ctx: &egui::Context, edit: Option<NumericEdit>) {
    let mut edits = numeric_edits(ctx);
    edits.retain(|e| e.viewport != ctx.viewport_id());
    edits.extend(edit);
    ctx.data_mut(|data| {
        if edits.is_empty() {
            data.remove::<Vec<NumericEdit>>(numeric_edits_id());
        } else {
            data.insert_temp(numeric_edits_id(), edits);
        }
    });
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

/// Add `drag`, shown by `format` and read by `parse`, so that its text is read back only when
/// it was edited. The shown text is the value rounded for display (10 mm is "0.3937" in
/// inches), and egui's DragValue reads its text back when it loses the keyboard: focusing the
/// field and leaving it, or typing the shown text back, set 9.99998 mm and reported a change.
/// Text that is still what the field showed when it took the keyboard keeps the exact value.
pub(crate) fn add_number<'a>(
    ui: &mut egui::Ui,
    drag: egui::DragValue<'a>,
    format: impl 'a + Fn(f64, std::ops::RangeInclusive<usize>) -> String,
    parse: impl 'a + Fn(&str) -> Option<f64>,
) -> egui::Response {
    let id = ui.next_auto_id();
    let key = id.with("sc_number_shown");
    let (shown_ctx, parse_ctx) = (ui.ctx().clone(), ui.ctx().clone());
    // Whether the text was last read as no number: egui then keeps the old value.
    let unread = std::rc::Rc::new(std::cell::Cell::new(false));
    let reads = unread.clone();
    let drag = drag
        .custom_formatter(move |value, decimals| {
            let text = format(value, decimals);
            // Taken when the field takes the keyboard (no entry, or one from an earlier focus)
            // and when its value changes other than by typing.
            let pass = shown_ctx.cumulative_pass_nr();
            let stale = shown_ctx
                .data(|data| data.get_temp::<Shown>(key))
                .is_none_or(|shown| pass > shown.focused + 1 || (shown.value != value && shown.typed != Some(value)));
            if stale && shown_ctx.memory(|memory| memory.has_focus(id)) {
                shown_ctx.data_mut(|data| data.insert_temp(key, Shown { text: text.clone(), value, focused: pass, typed: None }));
            }
            text
        })
        .custom_parser(move |text| {
            let shown = parse_ctx.data(|data| data.get_temp::<Shown>(key));
            let read = match shown {
                Some(shown) if shown.text.trim() == text.trim() => Some(shown.value),
                Some(shown) => {
                    let typed = parse(text);
                    parse_ctx.data_mut(|data| data.insert_temp(key, Shown { typed, ..shown }));
                    typed
                }
                None => parse(text),
            };
            reads.set(read.is_none() && !text.trim().is_empty());
            read
        });
    let response = ui.add(drag);
    if unread.get() && response.lost_focus() {
        crate::refuse_typed(ui.ctx(), "");
    }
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
    // This window's: a field of the same id in another window leaves it alone.
    let own = numeric_edits(ctx).into_iter().find(|edit| edit.viewport == ctx.viewport_id());
    let ours = own.is_some();
    let previous = own.filter(|edit| edit.id == response.id);
    if committed || !response.has_focus() || response.lost_focus() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        if previous.is_some() {
            set_numeric_edit(ctx, None);
        }
        return;
    }
    let forget = || {
        if ours {
            set_numeric_edit(ctx, None);
        }
    };
    let Some(text) = text.or_else(|| previous.as_ref().map(|edit| edit.text.as_str())) else { return };
    if !crate::expressions(ctx).is_some_and(|host| pending_unit(host.as_ref(), text)) {
        forget();
        return;
    }
    let edited_at = if edited {
        ui.input(|i| i.time)
    } else if let Some(edit) = previous.as_ref().filter(|edit| edit.text == text) {
        edit.edited_at
    } else {
        // Focusing an existing complete value, or changing it outside text editing, keeps
        // the existing immediate preview behaviour.
        forget();
        return;
    };
    let edit = NumericEdit { id: response.id, text: text.to_owned(), edited_at, pass: ctx.cumulative_pass_nr(), viewport: ctx.viewport_id() };
    set_numeric_edit(ctx, Some(edit));
}

/// Whether live previews may consume numeric fields this pass. Enter and focus loss commit
/// immediately. A pending prefix requests a repaint so a quiet editor publishes after the pause.
pub fn numeric_preview_ready(ctx: &egui::Context) -> bool {
    // Each is asked, as one that waits also asks for the pass that ends its wait.
    numeric_edits(ctx).iter().filter(|edit| !numeric_edit_ready(ctx, edit)).count() == 0
}

/// [`numeric_preview_ready`] for the field of one window.
fn numeric_edit_ready(ctx: &egui::Context, edit: &NumericEdit) -> bool {
    // The viewport schedules its preview before the dialog draws this pass, so it consumes
    // the previous pass's fields. Also allow a host that schedules after drawing its fields.
    // A field in another window (a dialog in its own window) is read by that window's passes; its
    // focus is not in this window's map, and the field drops the record itself when it loses it.
    let here = edit.viewport == ctx.viewport_id();
    let passes = ctx.cumulative_pass_nr_for(edit.viewport).saturating_sub(edit.pass);
    if passes > 1 || (here && !ctx.memory(|m| m.has_focus(edit.id))) {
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
                    | egui::Event::Ime(egui::ImeEvent::Commit(_))
                    | egui::Event::Paste(_)
                    | egui::Event::Cut
                    | egui::Event::Key { key: egui::Key::Backspace | egui::Key::Delete, pressed: true, .. }
            )
        })
    }) {
        ctx.request_repaint();
        return false;
    }
    // A field in another window may still hold a key queued for its next pass: there the timer
    // path below waits for that pass (#34244 review).
    if here && ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
        return true;
    }
    let deadline = edit.edited_at + UNIT_PREFIX_PAUSE.as_secs_f64();
    // A field in another window: its typing is queued for that window's next pass, which this
    // window cannot read, so the old text is released only once that window has had a pass at
    // or after the end of the pause: a key typed before then has reached the field (#34244
    // review).
    // A window closed or docked before it read its input runs no more passes, and its host no
    // longer lists it: only that ends the wait. However late this window's own pass comes, an
    // open window has still to read what was typed in it (#34244 review).
    let open = ctx.input(|i| i.raw.viewports.contains_key(&edit.viewport));
    // Typed there since its last pass, however late that was: the field has still to read it.
    #[cfg(not(target_arch = "wasm32"))]
    let typed = solidcraft_window_gpu::waiting::waiting(ctx, edit.viewport).typing;
    // The web build has one window.
    #[cfg(target_arch = "wasm32")]
    let typed = false;
    if !here && open && (typed || ctx.input_for(edit.viewport, |i| i.time) < deadline) {
        ctx.request_repaint_of(edit.viewport);
        ctx.request_repaint_after(UNIT_PREFIX_PAUSE / 10);
        return false;
    }
    let remaining = deadline - ctx.input(|i| i.time);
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

/// Marks the widget ids of pick fields ([`crate::selection_field`]).
#[derive(Clone)]
struct PickField;

pub(crate) fn note_pick_field(response: &egui::Response) {
    response.ctx.data_mut(|data| data.insert_temp(response.id, PickField));
}

/// True while a pick field holds the keyboard. It is no other field, so the active pick field
/// keeps its accent look beside the focus ring (#39320).
pub fn pick_field_has_focus(ctx: &egui::Context) -> bool {
    ctx.memory(|memory| memory.focused()).is_some_and(|id| ctx.data(|data| data.get_temp::<PickField>(id)).is_some())
}

fn tab_past_picks_id() -> egui::Id {
    egui::Id::unique("sc_tab_past_pick_fields")
}

/// The Tab that starts from no field goes to the first other control: the pick fields drawn in the
/// rest of this pass don't take it.
pub fn tab_past_pick_fields(ctx: &egui::Context) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|data| data.insert_temp(tab_past_picks_id(), pass));
}

pub(crate) fn tab_passes_pick_fields(ctx: &egui::Context) -> bool {
    let pass = ctx.cumulative_pass_nr();
    ctx.data(|data| data.get_temp::<u64>(tab_past_picks_id())) == Some(pass)
}

/// Only value boxes drawn this pass can receive the keyboard after a viewport pick.
pub fn canvas_value_fields(ctx: &egui::Context) -> Vec<(egui::Id, usize)> {
    ctx.data(|data| data.get_temp::<(u64, Vec<(egui::Id, usize)>)>(egui::Id::unique("sc_canvas_value_focus")))
        .filter(|(pass, _)| *pass == ctx.cumulative_pass_nr())
        .map(|(_, fields)| fields)
        .unwrap_or_default()
}

fn field_in_use_id() -> egui::Id {
    egui::Id::unique("sc_field_in_use")
}

/// Note, once the form is drawn, its value field in use while no field of the form has the
/// keyboard: the value is typed in its box in the view, or the keyboard is still on its way there.
/// A message that takes the form's room keeps it in view ([`crate::Panel::feature_with_notice`]),
/// and so does one that stands there when another field is named.
pub fn note_field_in_use(ctx: &egui::Context, field: egui::Id) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|data| data.insert_temp(field_in_use_id(), (pass, field)));
}

/// The field [`note_field_in_use`] named this pass.
pub(super) fn field_in_use(ctx: &egui::Context) -> Option<egui::Id> {
    ctx.data(|data| data.get_temp::<(u64, egui::Id)>(field_in_use_id())).filter(|(pass, _)| *pass == ctx.cumulative_pass_nr()).map(|(_, field)| field)
}

fn remedy_id() -> egui::Id {
    egui::Id::unique("sc_remedy_in_form")
}

/// Note, once the form is drawn, where in it a refusal's remedy sits, and how the form scrolls to
/// it. The message that says so takes its room from the form only after that, which would cover the
/// remedy again: the form keeps it in view ([`crate::Panel::feature_with_notice`]), before the
/// field in use.
pub fn note_remedy(ctx: &egui::Context, rect: egui::Rect, align: Option<egui::Align>) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|data| data.insert_temp(remedy_id(), (pass, rect, align)));
}

/// The remedy [`note_remedy`] named this pass.
pub(super) fn remedy(ctx: &egui::Context) -> Option<(egui::Rect, Option<egui::Align>)> {
    let noted = ctx.data(|data| data.get_temp::<(u64, egui::Rect, Option<egui::Align>)>(remedy_id()));
    noted.filter(|(pass, ..)| *pass == ctx.cumulative_pass_nr()).map(|(_, rect, align)| (rect, align))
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
