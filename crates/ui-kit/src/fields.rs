//! Fields elements for dense cards; see `docs/ui-kit.md` for tokens and usage.
use super::{
    layout::{label, publish},
    metrics::*,
    text::paint_text,
};
use crate::BackingTooltipExt as _;
use crate::{Container, Surface};
use egui::{Response, RichText, Ui, vec2};
use solidcraft_theme::Tokens;
use std::{cell::RefCell, rc::Rc, sync::Arc};

/// One alignment policy for every kit text input. Align the galley itself rather than
/// approximating font metrics with integer margins (Plex Mono and Sans differ).
pub(super) fn text_input(edit: egui::TextEdit<'_>) -> egui::TextEdit<'_> {
    let t = Tokens::get();
    edit.align(egui::Align2::LEFT_CENTER).margin(vec2(t.form_inset, 0.0)).min_size(vec2(0.0, t.control_height))
}

/// The host's expression language, as the kit's value fields use it. The kit draws and edits the
/// text; it never parses expressions itself. The host installs one per context with
/// [`install_expressions`]. Without one, a field's label drag changes nothing (no text is a
/// literal), an editor offers no completion or stepping, and a length field edits plain
/// millimetres: scale 1.0 and suffix "mm", shown with `decimals` places and read back as a
/// plain number.
pub trait Expressions: Send + Sync {
    /// Whether the trimmed `text` is a plain literal: a number with an optional unit ("20 mm",
    /// "-1.5 in"), not a parameter or a formula. Only a literal can be changed by a label drag.
    fn is_literal(&self, text: &str) -> bool;
    /// Whether `unit`, the text after a literal's number as written (" mm", "in", ""), is a unit
    /// of the language. An empty unit is a unit-less number.
    fn is_unit(&self, unit: &str) -> bool;
    /// Whether this nonempty spelling can still grow into a longer unit ("m" into "mm").
    /// Hosts without overlapping unit spellings keep immediate previews.
    fn unit_is_prefix(&self, _unit: &str) -> bool {
        false
    }
    /// Offer completion and stepping for this frame under the editor `response` over `text`.
    /// Returns true when either changed the text; that frame's Enter then accepts the change
    /// instead of submitting.
    fn complete(&self, ui: &mut Ui, response: &Response, text: &mut String) -> bool;
    /// This frame's step count (1.0 per arrow/notch, 10.0 with Shift, 0.1 with Alt) for a
    /// drag-or-type number field `id`, handling focused arrow/wheel stepping and hovered wheel
    /// stepping. A host that does not step answers `0.0`.
    fn numeric_step_delta(&self, _ui: &Ui, _id: egui::Id, _hovered: bool) -> f64 {
        0.0
    }
    /// The width a completing value field keeps clear at its right edge for the host's step
    /// arrows while they can show, so its text never runs under them. 0 (the default) keeps
    /// none, and a host returns 0 while its arrows are off, so the layout is then unchanged.
    fn step_column(&self, _ctx: &egui::Context) -> f32 {
        0.0
    }
    /// The display unit for the design unit name `units`: units per millimetre and the unit's
    /// name, as a length field's suffix shows it.
    fn unit_scale(&self, units: &str) -> (f64, &'static str);
    /// The millimetre length `mm` as a number in the display unit `unit`, without the unit,
    /// with `decimals` places (the language may show more where the unit needs them).
    fn length_number(&self, mm: f64, unit: &str, decimals: u8) -> String;
    /// The length typed as `text` in millimetres: a bare number is in the display unit (`scale`
    /// units per millimetre), an explicit unit is honoured. None when `text` is not a length.
    fn parse_length_mm(&self, text: &str, scale: f64) -> Option<f64>;
    /// Step size in this unit for a label drag, given the viewport's half-height in millimetres and current value.
    fn scrub_step(&self, _unit: &str, _half_height_mm: Option<f64>, current_value: f64) -> f64 {
        scrub_step(current_value)
    }
}

/// Where a context keeps its installed [`Expressions`].
fn expressions_id() -> egui::Id {
    egui::Id::unique("sc_kit_expressions")
}

/// Give every kit value field in `ctx` the host's expression language. Installing again replaces it.
pub fn install_expressions(ctx: &egui::Context, expressions: Arc<dyn Expressions>) {
    ctx.data_mut(|data| data.insert_temp(expressions_id(), expressions));
}

/// The expression language installed in `ctx`, if any.
pub fn expressions(ctx: &egui::Context) -> Option<Arc<dyn Expressions>> {
    ctx.data(|data| data.get_temp::<Arc<dyn Expressions>>(expressions_id()))
}

/// Where a context keeps its active viewport view scale (view half-height in millimetres).
fn view_scale_id() -> egui::Id {
    egui::Id::unique("sc_kit_view_scale")
}

/// Set the viewport half-height in millimetres for scale-adaptive scrubbing.
pub fn set_viewport_half_height(ctx: &egui::Context, half_height: f64) {
    if half_height.is_finite() && half_height > 0.0 {
        ctx.data_mut(|d| d.insert_temp(view_scale_id(), half_height));
    }
}

/// The viewport half-height in millimetres, if installed in `ctx`.
pub fn viewport_half_height(ctx: &egui::Context) -> Option<f64> {
    ctx.data(|d| d.get_temp::<f64>(view_scale_id()))
}

/// Where a context keeps whether a label scrub wraps the cursor at the window's edges.
fn scrub_wrap_id() -> egui::Id {
    egui::Id::unique("sc_kit_scrub_wrap")
}

/// Whether a label scrub that reaches the left or right edge of the window moves the cursor to
/// the opposite edge and keeps going (#22495). Off, or never set, the drag stops at the edge.
/// The app sets it each frame from its preference, and off for a synthetic drag, which has no
/// real cursor to move.
pub fn set_scrub_cursor_wrap(ctx: &egui::Context, wrap: bool) {
    ctx.data_mut(|d| d.insert_temp(scrub_wrap_id(), wrap));
}

fn scrub_cursor_wrap(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(scrub_wrap_id())).unwrap_or(false)
}

/// How close to the window's edge (points) a label scrub moves the cursor to the other side.
const SCRUB_WRAP_MARGIN: f32 = 4.0;

/// Where a scrub at `x`, at or past the left or right edge of `rect`, continues on the opposite
/// side; `None` while it is well inside, or the window is too narrow to wrap in.
pub fn scrub_wrapped(rect: egui::Rect, x: f32) -> Option<f32> {
    let (lo, hi) = (rect.min.x + SCRUB_WRAP_MARGIN, rect.max.x - SCRUB_WRAP_MARGIN);
    if !x.is_finite() || !lo.is_finite() || !hi.is_finite() || hi - lo < 4.0 * SCRUB_WRAP_MARGIN {
        return None;
    }
    let to = if x <= lo {
        x + (hi - lo) - 2.0 * SCRUB_WRAP_MARGIN
    } else if x >= hi {
        x - (hi - lo) + 2.0 * SCRUB_WRAP_MARGIN
    } else {
        return None;
    };
    Some(to.clamp(lo + SCRUB_WRAP_MARGIN, hi - SCRUB_WRAP_MARGIN))
}

/// Where a context keeps the ID of the row currently being scrubbed, if any.
fn scrub_active_id() -> egui::Id {
    egui::Id::unique("sc_kit_scrub_active")
}

pub fn set_scrubbing(ctx: &egui::Context, id: egui::Id, active: bool) {
    ctx.data_mut(|d| {
        if active {
            d.insert_temp(scrub_active_id(), id);
        } else if d.get_temp::<egui::Id>(scrub_active_id()) == Some(id) {
            d.remove::<egui::Id>(scrub_active_id());
        }
    });
}

/// Whether a value label scrub drag is currently active in `ctx`.
pub fn is_scrubbing(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<egui::Id>(scrub_active_id())).is_some()
}

/// Quantize `raw` to the nearest 1, 2, or 5 in its power of ten.
pub fn snap_to_125(raw: f64) -> f64 {
    let raw = raw.max(1e-9);
    let p = 10f64.powf(raw.log10().floor());
    let m = raw / p;
    let mantissa = if m < 1.5 {
        1.0
    } else if m < 3.5 {
        2.0
    } else if m < 7.5 {
        5.0
    } else {
        10.0
    };
    mantissa * p
}

/// A plain number typed into a field, with a decimal point or a decimal comma (#1347): "2.5"
/// and "2,5" are both 2.5, as a numeric keypad types either depending on the locale. Spaces are
/// ignored and "−" is a minus, as in egui's own parser. A comma beside a point ("1.234,5") or a
/// second comma is not guessed at: the text is not a number.
///
/// A fraction or mixed number is a number too, as inch sizes are written: "3/4" is 0.75 and
/// "1 1/2" or "-1 1/2" is 1.5 or -1.5 (the space then parts the whole from the fraction).
pub fn parse_number(text: &str) -> Option<f64> {
    if text.contains('/') {
        return parse_fraction(text);
    }
    let t: String = text.chars().filter(|c| !c.is_whitespace()).map(|c| if c == '\u{2212}' { '-' } else { c }).collect();
    let t = if !t.contains('.') && t.matches(',').count() == 1 { t.replacen(',', ".", 1) } else { t };
    t.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// "a/b", "w a/b" or a signed one of those, each part a [`parse_number`]; a zero denominator or
/// anything more is not a number.
fn parse_fraction(text: &str) -> Option<f64> {
    let t = text.trim().replace('\u{2212}', "-");
    let (negative, t) = match t.strip_prefix('-') {
        Some(rest) => (true, rest.trim_start()),
        None => (false, t.as_str()),
    };
    let parts: Vec<&str> = t.split_whitespace().collect();
    let (whole, fraction) = match parts.as_slice() {
        [fraction] => (0.0, *fraction),
        [whole, fraction] if !whole.contains('/') => (parse_number(whole)?, *fraction),
        _ => return None,
    };
    if fraction.matches('/').count() != 1 {
        return None;
    }
    let (n, d) = fraction.split_once('/')?;
    let (n, d) = (parse_number(n)?, parse_number(d)?);
    if d == 0.0 || n < 0.0 || d < 0.0 || whole < 0.0 {
        return None;
    }
    let v = whole + n / d;
    Some(if negative { -v } else { v }).filter(|v| v.is_finite())
}

/// Expression editor with the application's existing completion and number-focus behaviour.
/// Values carry their own unit text ("20 mm", "45 deg"): there is no unit suffix. Returns accepted Enter.
/// Tokens: `control_height, control_fill, form_inset, font_label, space_4; scope tokens`.
pub fn field(ui: &mut Ui, value: &mut String) -> bool {
    editor(ui, value, "", true).0
}

/// Expression editor with empty-value hint. Tokens: `same as field`.
pub fn hint_field(ui: &mut Ui, value: &mut String, hint: &str) -> bool {
    editor(ui, value, hint, true).0
}

/// [`hint_field`] for a value the form checks before it runs: `flagged`, it is outlined in the
/// warning colour (the caller says why in words under it, [`super::warning_caption`]). Returns
/// accepted Enter and the editor's response. Tokens: `same as field, warning`.
pub fn checked_field(ui: &mut Ui, value: &mut String, hint: &str, flagged: bool) -> (bool, Response) {
    let (enter, _, response) = editor(ui, value, hint, true);
    if flagged {
        let t = Tokens::get();
        ui.painter().rect_stroke(response.rect, t.control_radius, egui::Stroke::new(1.5, t.warning), egui::StrokeKind::Inside);
    }
    (enter, response)
}

/// The whole numbers a count field may hold, and how its text evaluates (parameters and
/// expressions included). `eval` returns None for text that is not a value.
pub struct Count<'a> {
    pub min: i64,
    pub max: i64,
    pub eval: &'a dyn Fn(&str) -> Option<f64>,
}

/// Expression editor for a whole-number count (a pattern's quantity), with up and down step
/// arrows at its right edge and Up/Down keys when focused. Each step changes the evaluated
/// count by one within the limits: a plain number is replaced, while an expression keeps its
/// parameters and gains or adjusts a trailing `+ n`. The text changes as if typed, so previews
/// follow. Returns accepted Enter.
/// Tokens: field tokens, `control_border`, `selected_bg`, `form_ink`, `form_dim`.
pub fn count_field(ui: &mut Ui, value: &mut String, limits: &Count<'_>) -> bool {
    // Remember the editor id across frames, so the key is handled before TextEdit sees it.
    // At a limit, keep ordinary text editing; only the focused field steps.
    let focus_id = ui.scope_id().with(("count_field", label(ui)));
    let focused = ui.ctx().data(|d| d.get_temp::<egui::Id>(focus_id)).is_some_and(|id| ui.memory(|m| m.has_focus(id)));
    let keyboard_step = if ui.is_enabled() && focused {
        [(egui::Key::ArrowUp, 1), (egui::Key::ArrowDown, -1)].into_iter().find_map(|(key, delta)| {
            let next = step_count(value, delta, limits)?;
            ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, key)).then_some(next)
        })
    } else {
        None
    };
    let t = Tokens::get();
    let reserve = (t.control_height * 0.75).round();
    let (enter, _, response) = editor_reserving(ui, value, "", true, reserve);
    ui.ctx().data_mut(|d| d.insert_temp(focus_id, response.id));
    let row = label(ui).to_owned();
    if let Some(next) = keyboard_step.or_else(|| step_arrows(ui, response.rect, reserve, &row, "1", |delta| step_count(value, delta, limits))) {
        *value = next;
    }
    enter
}

/// The memory key marking a value field that draws step arrows of its own.
const OWN_ARROWS: &str = "sc_own_step_arrows";
const HOST_COLUMN: &str = "sc_host_step_column";

/// Whether the value field `id` kept the host's step column clear of its text
/// ([`Expressions::step_column`]): only such a field has room for the host's arrows, so
/// an editor drawn without it (a table cell, a value typed on the canvas) shows none. The
/// mark holds the frame it was set in, so an id an unreserved editor reuses later is not taken
/// for a reserved one.
pub fn keeps_step_column(ctx: &egui::Context, id: egui::Id) -> bool {
    let frame = ctx.cumulative_frame_nr();
    ctx.data(|data| data.get_temp::<u64>(id.with(HOST_COLUMN))) == Some(frame)
}

/// Whether the value field `id` draws step arrows of its own ([`count_field`],
/// [`stepped_field`]), with their own bounds and steps: a host's arrows leave such a field
/// alone, so one click is never stepped twice.
pub fn has_own_arrows(ctx: &egui::Context, id: egui::Id) -> bool {
    ctx.data(|data| data.get_temp::<bool>(id.with(OWN_ARROWS))).unwrap_or(false)
}

/// Expression editor with up and down step arrows at its right edge, like [`count_field`] for
/// any value: `next` says what the field's own text steps to for an arrow (`1` up, `-1` down),
/// and None on an arrow disables it, so an expression can be left as typed. `step` names the
/// amount the arrows add, for their accessible name. Returns accepted Enter. Tokens: field
/// tokens, `control_border`, `selected_bg`, `form_ink`, `form_dim`.
pub fn stepped_field(ui: &mut Ui, value: &mut String, hint: &str, step: &str, next: impl Fn(&str, i64) -> Option<String>) -> bool {
    let t = Tokens::get();
    let reserve = (t.control_height * 0.75).round();
    let (enter, _, response) = editor_reserving(ui, value, hint, true, reserve);
    let row = label(ui).to_owned();
    let stepped = {
        let text = value.as_str();
        step_arrows(ui, response.rect, reserve, &row, step, |delta| next(text, delta))
    };
    if let Some(stepped) = stepped {
        *value = stepped;
    }
    enter
}

/// The up and down step arrows at the right edge of a field (`rect`), in a column `width` wide:
/// `next(1)` and `next(-1)` say what each arrow steps to, None disabling it, and `step` names
/// the amount for the button's accessible name ("1" for a whole number, "10 deg" for an angle).
/// Returns what the clicked arrow stepped to. Also the app's value fields' arrows under its
/// value stepping preference (#6477), so both draw and answer alike. Tokens: `control_border`,
/// `control_radius`, `selected_bg`, `form_ink`, `form_dim`.
pub fn step_arrows<V>(ui: &mut Ui, rect: egui::Rect, width: f32, row: &str, step: &str, next: impl Fn(i64) -> Option<V>) -> Option<V> {
    sensed_step_arrows(ui, (rect, width), row, step, next, egui::Sense::click())
}

/// [`step_arrows`] that take no keyboard focus, for arrows shown only while the pointer is
/// over a field or the field has the focus: a focused arrow would hide itself when the pointer
/// leaves and lose that focus. Up and Down in the field step it from the keyboard.
pub fn pointer_step_arrows<V>(ui: &mut Ui, rect: egui::Rect, width: f32, row: &str, step: &str, next: impl Fn(i64) -> Option<V>) -> Option<V> {
    sensed_step_arrows(ui, (rect, width), row, step, next, egui::Sense::CLICK)
}

fn sensed_step_arrows<V>(
    ui: &mut Ui,
    (rect, width): (egui::Rect, f32),
    row: &str,
    step: &str,
    next: impl Fn(i64) -> Option<V>,
    sense: egui::Sense,
) -> Option<V> {
    let t = Tokens::get();
    let column = egui::Rect::from_min_max(egui::pos2((rect.right() - width).max(rect.left()), rect.top()), rect.max);
    let painter = ui.painter_at(rect);
    painter.vline(column.left(), column.y_range().shrink(t.space_4), egui::Stroke::new(1.0, t.control_border));
    let mut stepped = None;
    for (delta, half, name) in [(1, column.split_top_bottom_at_fraction(0.5).0, "up"), (-1, column.split_top_bottom_at_fraction(0.5).1, "down")] {
        let next = next(delta);
        let arrow = ui.interact(half, ui.scope_id().with(("sc_count_step", row, name)), sense);
        let enabled = ui.is_enabled() && next.is_some();
        // The arrows stand inside the field, which claims the pointer across its whole rect:
        // they are not text, so each one takes the ordinary cursor back after it. The pointer
        // is read from the rect rather than from the hover the field competes for.
        let over = ui.rect_contains_pointer(half);
        if over {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Default);
        }
        if enabled && over {
            painter.rect_filled(half.shrink(1.0), t.control_radius, t.selected_bg);
        }
        let ink = if enabled { t.form_ink } else { t.form_dim };
        let (c, w, h) = (half.center(), (width * 0.18).max(2.0), (half.height() * 0.2).max(2.0));
        let tip = if delta > 0 { -h } else { h };
        painter.add(egui::Shape::convex_polygon(
            vec![egui::pos2(c.x, c.y + tip * 0.5), egui::pos2(c.x + w, c.y - tip * 0.5), egui::pos2(c.x - w, c.y - tip * 0.5)],
            ink,
            egui::Stroke::NONE,
        ));
        let sign = if delta > 0 { "+" } else { "−" };
        arrow.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, format!("{} {sign}{step}", solidcraft_ui_text::tr_label(row))));
        solidcraft_ui_registry::publish_handle(&format!("dialog:{row} {name}"), half.center());
        if enabled && arrow.clicked() {
            stepped = next;
        }
    }
    stepped
}

/// `text` stepped by `delta` whole numbers within `limits`, or None when it does not evaluate
/// or the step would leave the limits. A typed number between whole numbers steps to the next
/// one; an expression that evaluates between them is left alone.
fn step_count(text: &str, delta: i64, limits: &Count<'_>) -> Option<String> {
    const SAFE: f64 = 1e15;
    let trimmed = text.trim();
    let now = (limits.eval)(trimmed).filter(|v| v.is_finite() && v.abs() < SAFE)?;
    let from = if delta > 0 { now.floor() } else { now.ceil() } as i64;
    let target = from.saturating_add(delta).clamp(limits.min, limits.max);
    let moves = if delta > 0 { target as f64 > now } else { (target as f64) < now };
    if !moves {
        return None;
    }
    if trimmed.parse::<f64>().is_ok() {
        return Some(target.to_string());
    }
    // An expression: adjust its trailing `+ n` / `- n`, or add one, and check that it now says `target`.
    let offset = |base: &str, n: i64| match n {
        0 => base.to_owned(),
        n if n > 0 => format!("{base} + {n}"),
        n => format!("{base} - {}", n.unsigned_abs()),
    };
    let tail = trimmed.rfind(['+', '-']).and_then(|at| {
        let (base, number) = (trimmed[..at].trim_end(), trimmed[at + 1..].trim());
        let n: i64 = number.bytes().all(|b| b.is_ascii_digit()).then(|| number.parse().ok()).flatten()?;
        let base_ok = !base.is_empty() && !base.ends_with(['+', '-', '*', '/', '^', '(', ',']);
        base_ok.then(|| (base, if trimmed[at..].starts_with('-') { -n } else { n }))
    });
    let step = target - now.round() as i64;
    let candidates =
        [tail.map(|(base, n)| offset(base, n.saturating_add(step))), Some(offset(trimmed, step)), Some(offset(&format!("({trimmed})"), step))];
    candidates.into_iter().flatten().find(|c| (limits.eval)(c).is_some_and(|v| (v - target as f64).abs() < 1e-9))
}

/// A value a label drag can change: a number with an optional unit ("20 mm", "1,5 in", "45°").
#[derive(Clone, Debug, PartialEq)]
pub struct Literal {
    pub number: f64,
    /// The text after the number, as written (" mm").
    pub unit: String,
    pub comma: bool,
}

/// The largest value a label drag reads or writes.
const LITERAL_CAP: f64 = 1e12;

/// `text` as a [`Literal`] of the `expressions` language, or None for anything else: a parameter,
/// a formula, an empty field. Dragging never rewrites an expression, so a driving parameter stays driving.
pub fn literal(expressions: &dyn Expressions, text: &str) -> Option<Literal> {
    let text = text.trim();
    if !expressions.is_literal(text) {
        return None;
    }
    let sign = usize::from(text.starts_with(['-', '+']));
    let end = text.char_indices().skip(sign).find(|(_, c)| !(c.is_ascii_digit() || *c == '.' || *c == ',')).map_or(text.len(), |(at, _)| at);
    let (number, unit) = (text.get(..end)?, text.get(end..)?);
    // An exponent ("1e3") or anything else that is not a unit is left alone.
    if !expressions.is_unit(unit) {
        return None;
    }
    let comma = number.contains(',');
    let number: f64 = number.replace(',', ".").parse().ok().filter(|n: &f64| n.is_finite() && n.abs() < LITERAL_CAP)?;
    Some(Literal { number, unit: unit.to_owned(), comma })
}

/// How much one point of drag changes a value of this size, before Shift or Ctrl: about a
/// hundredth of it, as a power of ten, so 20 mm moves by 0.1 mm and 250 mm by 1 mm.
pub fn scrub_step(number: f64) -> f64 {
    let decade = number.abs().max(1.0).log10().floor().clamp(0.0, 8.0);
    10f64.powf(decade - 2.0)
}

/// `anchor` moved by `points` of drag at `step` per point, on the step's grid.
/// When `clamp_positive` is true, a value that starts at zero or above stops at zero.
pub fn scrubbed(anchor: f64, points: f32, step: f64, clamp_positive: bool) -> f64 {
    let moved = ((anchor + f64::from(points) * step) / step).round() * step;
    let moved = if clamp_positive && anchor >= 0.0 { moved.max(0.0) } else { moved };
    // Literal values are capped where `literal` reads them; a drag never leaves that range.
    if moved.is_finite() && moved.abs() < LITERAL_CAP { moved } else { anchor }
}

/// The scrubbed text: as many decimals as the step needs, the unit and decimal mark as typed.
pub fn scrub_text(number: f64, step: f64, literal: &Literal) -> String {
    let decimals = (-step.log10()).ceil().clamp(0.0, 6.0) as usize;
    let mut text = format!("{number:.decimals$}");
    if text.starts_with('-') && text.trim_start_matches(['-', '0', '.']).is_empty() {
        text.remove(0);
    }
    if literal.comma {
        text = text.replace('.', ",");
    }
    text + &literal.unit
}

/// An ongoing label drag: the value and pointer x it is measured from, and the speed in use.
/// `last` is the pointer x the previous frame saw, `jump` a cursor wrap asked for and not yet
/// reported by the pointer, `waited` the frames since it was asked for, and `stuck` that a jump
/// never came, so this drag asks for no more.
#[derive(Clone)]
struct Scrub {
    anchor: f64,
    origin: f32,
    step: f64,
    last: f32,
    jump: Option<f32>,
    waited: u8,
    stuck: bool,
}

/// Frames a label scrub waits for the pointer to report a cursor wrap. A host that moves the
/// cursor reports it within a frame or two; one that doesn't (Wayland, the browser) never does.
const SCRUB_WRAP_WAIT: u8 = 10;

/// Dragging a row's label sideways changes the literal value in its field: Shift for a tenth of
/// the speed, Ctrl (Cmd on a Mac) for ten times. The text changes as if typed, so previews
/// follow, and the dialog's OK still makes the one command (and the one undo step). A field
/// holding an expression or a parameter is left alone. Returns whether the text changed.
pub(super) fn scrub(ui: &Ui, label: &Response, value: &mut String, clamp_positive: bool) -> bool {
    let id = label.id.with("sc_scrub");
    let Some(expr) = expressions(ui.ctx()) else {
        set_scrubbing(ui.ctx(), id, false);
        ui.ctx().data_mut(|data| data.remove::<Scrub>(id));
        return false;
    };
    let Some(now) = literal(expr.as_ref(), value).filter(|_| ui.is_enabled()) else {
        set_scrubbing(ui.ctx(), id, false);
        ui.ctx().data_mut(|data| data.remove::<Scrub>(id));
        return false;
    };
    if label.hovered() || label.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    if !label.dragged() {
        set_scrubbing(ui.ctx(), id, false);
        ui.ctx().data_mut(|data| data.remove::<Scrub>(id));
        return false;
    }
    set_scrubbing(ui.ctx(), id, true);
    let factor = ui.input(|i| {
        if i.modifiers.shift {
            0.1
        } else if i.modifiers.command {
            10.0
        } else {
            1.0
        }
    });
    // Measured from where the pointer is, not summed per frame, so no frame's jump is lost or doubled.
    let (Some(x), Some(pressed)) = ui.input(|i| (i.pointer.latest_pos().map(|p| p.x), i.pointer.press_origin().map(|p| p.x))) else {
        return false;
    };
    let base = ui.ctx().data(|data| data.get_temp::<Scrub>(id));
    let base_step = expr.scrub_step(&now.unit, viewport_half_height(ui.ctx()), now.number);
    let target_step = base_step * factor;
    // A new drag starts from where it was pressed.
    let mut state = base.unwrap_or(Scrub { anchor: now.number, origin: pressed, step: target_step, last: x, jump: None, waited: 0, stuck: false });
    // The frame that reports a cursor wrap moves the origin with it, so the value changes only by
    // what the hand did. Where the cursor can't be moved (Wayland, the browser) the jump never
    // arrives: after a few frames this drag stops asking, so no later fast move is taken for the
    // jump, and it stops at the edge as without wrapping.
    if let Some(jump) = state.jump {
        if ((x - state.last) - jump).abs() < jump.abs() * 0.5 {
            state.origin += jump;
            state.jump = None;
        } else {
            state.waited = state.waited.saturating_add(1);
            if state.waited > SCRUB_WRAP_WAIT {
                state.jump = None;
                state.stuck = true;
            }
        }
    }
    state.last = x;
    // A changed modifier starts over from here, after any jump this frame reported is taken in.
    let same_step = (state.step - target_step).abs() <= state.step * 1e-9;
    if !same_step {
        state.anchor = now.number;
        state.origin = x;
        state.step = target_step;
    }
    if state.jump.is_none()
        && !state.stuck
        && scrub_cursor_wrap(ui.ctx())
        && let (Some(to), Some(y)) = (scrub_wrapped(ui.ctx().content_rect(), x), ui.input(|i| i.pointer.latest_pos().map(|p| p.y)))
    {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::CursorPosition(egui::pos2(to, y)));
        state.jump = Some(to - x);
        state.waited = 0;
    }
    let points = x - state.origin;
    let text = scrub_text(scrubbed(state.anchor, if points.is_finite() { points } else { 0.0 }, state.step, clamp_positive), state.step, &now);
    ui.ctx().data_mut(|data| data.insert_temp(id, state));
    if text == *value {
        return false;
    }
    *value = text;
    true
}

/// Names, thread designations and plain numeric counts do not accept expression completion.
/// Plain text editor without expression completion; returns (Enter, changed). Tokens: `same as field`.
pub fn text_field(ui: &mut Ui, value: &mut String, hint: &str) -> (bool, bool) {
    let (enter, changed, _) = editor(ui, value, hint, false);
    (enter, changed)
}

/// A date's text field with a month calendar ([`crate::calendar`]) that opens under it when it is
/// clicked: the date can be typed or picked. `selected` is the date the text reads, if any; the
/// calendar opens on its month, or on `today`'s. Returns the day picked this frame, for the caller to
/// write as its dates are written. Tokens: `same as field`; the calendar's.
pub fn date_field(
    ui: &mut Ui,
    value: &mut String,
    key: &str,
    selected: Option<crate::calendar::Day>,
    today: crate::calendar::Day,
) -> Option<crate::calendar::Day> {
    let (_, _, response) = editor(ui, value, "", false);
    crate::calendar::popup(ui, &response, key, selected, today)
}

/// Plain single-line field that also accepts horizontal wheel and trackpad input.
/// Returns (Enter, changed). Tokens: `same as field`.
pub fn scrollable_text_field(ui: &mut Ui, value: &mut String, hint: &str) -> (bool, bool) {
    let (enter, changed, _) = editor_with(ui, value, hint, false, 0.0, |ui, edit| scroll_text_edit(ui, row_height(), false, edit.clip_text(false)));
    (enter, changed)
}

/// Plain field reserving trailing space for an in-field value such as a counter.
pub fn text_field_reserving(ui: &mut Ui, value: &mut String, hint: &str, reserve: f32) -> (bool, Response) {
    let (enter, _, response) = editor_reserving(ui, value, hint, false, reserve);
    (enter, response)
}

/// [`text_field`] with a tooltip; returns (Enter, changed). Tokens: `same as field`.
pub fn text_field_tip(ui: &mut Ui, value: &mut String, hint: &str, tip: &str) -> (bool, bool) {
    let (enter, changed, response) = editor(ui, value, hint, false);
    response.backing_on_hover_text(tip);
    (enter, changed)
}

/// Expression field for a single-value popup which keeps ownership of keyboard focus.
/// Tokens: field tokens. Preserves the legacy Edit Dimension focus behavior.
pub fn focused_field(ui: &mut Ui, value: &mut String) -> bool {
    let (enter, _, response) = editor(ui, value, "", true);
    crate::hold_focus(&response);
    enter
}

/// Plain text editor which keeps keyboard focus (a name asked for in a one-field card); returns
/// accepted Enter. Tokens: `same as field`.
pub fn focused_text_field(ui: &mut Ui, value: &mut String, hint: &str) -> bool {
    let (enter, _, response) = editor(ui, value, hint, false);
    crate::hold_focus(&response);
    enter
}

/// Multiline plain text with a stable focus ID. The caller owns Enter/Shift+Enter routing.
/// Tokens: control_height, control_fill, form_inset and font_label.
pub fn multiline_text_field(ui: &mut Ui, label: &str, id: egui::Id, value: &mut String) -> Response {
    super::layout::sized_row(ui, label, row_height() * 3.0, |ui| {
        let t = Tokens::get();
        let edit = text_input(egui::TextEdit::multiline(value)).id(id).desired_rows(3).font(egui::FontId::monospace(t.font_label));
        let mut response = scroll_text_edit(ui, row_height() * 3.0, true, edit);
        super::text_menu::menu(ui, &mut response, value, super::text_menu::Field::LINES);
        publish(ui, &response, egui::Role::TextInput);
        response
    })
}

/// A short text typed in place on the canvas (a model note at its callout): it wraps at
/// `width` and grows with its lines up to `max_height`, then scrolls (the caret stays in sight).
/// Shift+Enter starts a new line; a plain Enter, returned with the response, is the caller's (it
/// commits the text). `look` is the fill and the ink of a note with its own colour; without it the
/// field looks as every other. Tokens: `control_fill`, `form_ink`, `font_small`, `form_inset`, `space_4`.
pub fn note_field(
    ui: &mut Ui,
    id: egui::Id,
    value: &mut String,
    hint: &str,
    look: Option<(egui::Color32, egui::Color32)>,
    width: f32,
    max_height: f32,
) -> (Response, bool) {
    let t = Tokens::get();
    let focused = ui.memory(|m| m.has_focus(id));
    let enter = focused
        && ui.input(|i| {
            i.events.iter().any(|event| {
                matches!(event, egui::Event::Key { key: egui::Key::Enter, pressed: true, modifiers, .. }
                    if !modifiers.shift && !modifiers.alt && !modifiers.command && !modifiers.ctrl)
            })
        });
    let mut response = egui::ScrollArea::vertical()
        .id_salt(id.with("scroll"))
        // The frame around the field is as wide as this area: no wider than the text (#39424).
        .max_width(dimension(width))
        .max_height(dimension(max_height).max(t.control_height))
        .auto_shrink([false, true])
        .show(ui, |ui| {
            let (fill, ink) = look.unwrap_or((t.input_fill(), t.form_ink));
            if look.is_some() {
                // The theme's own caret and hint may not show on the note's colour.
                ui.visuals_mut().weak_text_color = Some(ink);
                ui.visuals_mut().text_cursor.stroke.color = ink;
            }
            ui.add(
                egui::TextEdit::multiline(value)
                    .id(id)
                    .hint_text(solidcraft_ui_text::tr_label(hint))
                    .font(egui::FontId::proportional(t.font_small))
                    .desired_width(dimension(width))
                    .desired_rows(1)
                    .margin(vec2(t.form_inset, t.space_4))
                    .text_color(ink)
                    .background_color(fill)
                    .return_key(egui::KeyboardShortcut::new(egui::Modifiers::SHIFT, egui::Key::Enter)),
            )
        })
        .inner;
    super::text_menu::menu(ui, &mut response, value, super::text_menu::Field::LINES);
    publish(ui, &response, egui::Role::TextInput);
    (response, enter)
}

/// The viewport owns the field chrome; only the editable text and caret scroll.
fn scroll_text_edit(ui: &mut Ui, height: f32, multiline: bool, edit: egui::TextEdit<'_>) -> Response {
    use egui::scroll_area::{DragScroll, ScrollBarVisibility, ScrollSource};

    let t = Tokens::get();
    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
        let size = vec2(dimension(ui.available_width()), height);
        let rect = egui::Rect::from_min_size(ui.cursor().min, size);
        ui.set_clip_rect(ui.clip_rect().intersect(rect));
        ui.painter().rect_filled(rect, t.control_radius, t.input_fill());
        // Don't turn vertical wheel input into horizontal motion (or vice versa).
        ui.style_mut().always_scroll_the_only_direction = false;
        let area = if multiline {
            egui::ScrollArea::vertical()
        } else {
            egui::ScrollArea::horizontal().scroll_bar_visibility(ScrollBarVisibility::AlwaysHidden)
        };
        let mut response = area
            .max_width(size.x)
            .max_height(size.y)
            .min_scrolled_width(0.0)
            .min_scrolled_height(0.0)
            .auto_shrink(false)
            .animated(false)
            // A pointer drag belongs to text selection, not scrolling the viewport.
            .scroll_source(ScrollSource { drag: DragScroll::Never, ..Default::default() })
            .show(ui, |ui| {
                let frame = egui::Frame::NONE.inner_margin(egui::Margin::symmetric(t.form_inset.round() as i8, 0));
                let width = dimension(ui.available_width());
                // `add_sized` centres overflowing widgets; grow from the top left instead.
                let reveal_caret = ui.input(|input| input.key_pressed(egui::Key::Home) || input.key_pressed(egui::Key::End));
                let output = edit.frame(frame).desired_width(width).min_size(vec2(width, height)).show(ui);
                if reveal_caret
                    && output.response.has_focus()
                    && let Some(cursor) = output.cursor_range
                {
                    // TextEdit requests scrolling on cursor changes. Home or End must also
                    // reveal a caret that was already at the boundary before a wheel scroll.
                    let origin = output.galley_pos.to_vec2() - vec2(output.galley.rect.left(), 0.0);
                    let caret = output.galley.pos_from_cursor(cursor.primary).translate(origin);
                    let axis = usize::from(multiline);
                    let clip = ui.clip_rect();
                    if caret.min[axis] < clip.min[axis] || caret.max[axis] > clip.max[axis] {
                        ui.scroll_to_rect(caret, None);
                    }
                }
                output.response.response
            })
            .inner;
        let visuals = ui.visuals();
        let stroke = if response.has_focus() { visuals.selection.stroke } else { visuals.widgets.style(&response).bg_stroke };
        ui.painter().rect_stroke(rect, t.control_radius, stroke, egui::StrokeKind::Inside);
        // Keep the text editor's ID and events, but anchor menus and scenario handles to the viewport.
        response.rect = rect;
        response
    })
    .inner
}

/// Supplied entry in a searchable dropdown. Handles are optional stable application aliases.
pub struct SearchOption<'a> {
    pub value: &'a str,
    pub label: &'a str,
    pub handle: Option<&'a str>,
}

/// Outcome of [`SearchRowPainter::paint_row`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchRowPaint {
    /// Fall back to painting the standard UI label text.
    Fallback,
    /// Custom row content fit completely inside the row rect.
    Painted,
    /// Custom row content was clipped/faded to fit; show the full label on hover.
    PaintedTruncated,
}

/// Optional custom row painter for a searchable dropdown (for example, rendering font names in
/// their own typeface). Invoked only for rows inside or near the scroll viewport.
pub trait SearchRowPainter {
    /// Does `query`, in lower case, find `option` by something other than its label (for example,
    /// a font's name in another language)?
    fn also_found(&self, _option: &SearchOption<'_>, _query: &str) -> bool {
        false
    }
    /// Is `option` the one in use, where its label can't tell: two options may be shown by one
    /// name. None: the one whose label is the text the closed control shows.
    fn is_current(&self, _option: &SearchOption<'_>) -> Option<bool> {
        None
    }
    /// Called once per frame while the popup is open, before visible rows paint.
    fn begin(&mut self, _ui: &Ui, _row_size: egui::Vec2) {}
    /// Paint `option` inside `rect` using `ink`.
    fn paint_row(&mut self, ui: &mut Ui, rect: egui::Rect, option: &SearchOption<'_>, ink: egui::Color32) -> SearchRowPaint;
    /// Hint that an off-screen row just outside the viewport may scroll into view soon.
    fn prefetch(&mut self, _option: &SearchOption<'_>) {}
    /// Called once per frame after visible and overscan rows have been visited.
    fn end(&mut self, _ctx: &egui::Context) {}
}

/// Searchable dropdown with an optional custom-value action and loading message.
/// Focuses the search box on opening. The editor keeps its usual key handling; Escape closes
/// the popup regardless of which widget has focus.
/// Returns a chosen value; callers keep domain-specific validation and discovery.
/// Tokens: control_height, space_24, font_label and scope control tokens.
pub fn searchable_dropdown(
    ui: &mut Ui,
    id: &str,
    current: &str,
    filter: &mut String,
    options: &[SearchOption<'_>],
    custom: Option<&str>,
    pending: Option<&str>,
) -> Option<String> {
    searchable_dropdown_with(
        ui,
        id,
        current,
        filter,
        options,
        SearchMenu { custom, pending, icon: None, fit_contents: false, keyboard_selection: false, painter: None },
    )
}

/// [`searchable_dropdown`] with a host-supplied [`SearchRowPainter`] for visible rows.
#[allow(clippy::too_many_arguments)]
pub fn searchable_dropdown_with_painter(
    ui: &mut Ui,
    id: &str,
    current: &str,
    filter: &mut String,
    options: &[SearchOption<'_>],
    custom: Option<&str>,
    pending: Option<&str>,
    painter: &mut dyn SearchRowPainter,
) -> Option<String> {
    searchable_dropdown_with(
        ui,
        id,
        current,
        filter,
        options,
        SearchMenu { custom, pending, icon: None, fit_contents: false, keyboard_selection: false, painter: Some(painter) },
    )
}

/// Searchable dropdown whose list fits its matches up to the usual scrolling limit.
/// Keeps a loading status below the list, inside the popup, using [`searchable_dropdown`] theme tokens.
/// Opting into `keyboard_selection` lets Up/Down highlight a match and Enter choose it (the
/// current value when unfiltered, otherwise the first match before an arrow is used). Escape
/// closes only the popup. Leave it off to keep the editor's usual key handling.
pub fn searchable_dropdown_fitting(
    ui: &mut Ui,
    id: &str,
    current: &str,
    filter: &mut String,
    options: &[SearchOption<'_>],
    pending: Option<&str>,
    keyboard_selection: bool,
) -> Option<String> {
    searchable_dropdown_with(
        ui,
        id,
        current,
        filter,
        options,
        SearchMenu { custom: None, pending, icon: None, fit_contents: true, keyboard_selection, painter: None },
    )
}

/// [`searchable_dropdown_fitting`] with a host-supplied [`SearchRowPainter`] for visible rows.
#[allow(clippy::too_many_arguments)]
pub fn searchable_dropdown_fitting_with_painter(
    ui: &mut Ui,
    id: &str,
    current: &str,
    filter: &mut String,
    options: &[SearchOption<'_>],
    pending: Option<&str>,
    keyboard_selection: bool,
    painter: &mut dyn SearchRowPainter,
) -> Option<String> {
    searchable_dropdown_with(
        ui,
        id,
        current,
        filter,
        options,
        SearchMenu { custom: None, pending, icon: None, fit_contents: true, keyboard_selection, painter: Some(painter) },
    )
}

/// The family reached by arrow navigation while this searchable dropdown is open.
pub fn searchable_dropdown_highlight(ui: &Ui, id: &str) -> Option<String> {
    let widget = ui.make_persistent_id(egui::IdSalt::new(id));
    if !egui::ComboBox::is_open(ui.ctx(), widget) {
        return None;
    }
    ui.data(|data| data.get_temp(widget.with("search_keyboard").with("cursor")))
}

struct SearchMenu<'a> {
    custom: Option<&'a str>,
    pending: Option<&'a str>,
    icon: Option<&'static str>,
    fit_contents: bool,
    keyboard_selection: bool,
    painter: Option<&'a mut dyn SearchRowPainter>,
}

/// Does `query`, in lower case, find `option` in a search list?
fn search_finds(painter: Option<&dyn SearchRowPainter>, option: &SearchOption<'_>, query: &str) -> bool {
    option.label.to_lowercase().contains(query) || painter.is_some_and(|painter| painter.also_found(option, query))
}

/// Is `option` the one in use in a search list whose closed control shows `current`?
fn is_current_option(painter: Option<&dyn SearchRowPainter>, option: &SearchOption<'_>, current: &str) -> bool {
    painter.and_then(|painter| painter.is_current(option)).unwrap_or(option.label == current)
}

fn searchable_dropdown_with(
    ui: &mut Ui,
    id: &str,
    current: &str,
    filter: &mut String,
    options: &[SearchOption<'_>],
    menu: SearchMenu<'_>,
) -> Option<String> {
    let SearchMenu { custom, pending, icon, fit_contents, keyboard_selection, painter } = menu;
    super::settings_search::note_current(ui, current);
    let mut chosen = None;
    let row = label(ui).to_owned();
    let combo = egui::ComboBox::from_id_salt(id)
        .width(if icon.is_some() { Tokens::get().control_height } else { dimension(ui.available_width()) })
        .height(Tokens::get().space_24 * 14.0)
        .selected_text(if icon.is_some() { "" } else { current })
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    let combo = if let Some(icon) = icon {
        combo.icon(move |ui, rect, _, _| crate::icons::paint_ink(ui.painter(), rect.shrink(Tokens::get().space_2), icon, Tokens::get().form_dim))
    } else {
        combo.icon(dropdown_arrow)
    };
    let state = ui.make_persistent_id(egui::IdSalt::new(id)).with("search_keyboard");
    if fit_contents {
        let query = filter.to_lowercase();
        let layout = (options.iter().filter(|option| search_finds(painter.as_deref(), option, &query)).count(), pending.is_some());
        let changed = ui.data_mut(|data| {
            let previous = data.get_temp::<(usize, bool)>(state.with("layout"));
            data.insert_temp(state.with("layout"), layout);
            let changed = previous.is_some_and(|previous| previous != layout);
            if changed {
                // The popup is measured again below, and the editor can lose the keyboard in that
                // pass; ask for focus again instead of treating the earlier request as final.
                data.remove::<bool>(state.with("focused"));
            }
            changed
        });
        let widget = ui.make_persistent_id(egui::IdSalt::new(id));
        let popup = widget.with("popup");
        // The native combo's outer scroll area otherwise keeps the last frame's height,
        // preventing a short list from growing when the filter or loading state changes.
        if changed
            && egui::ComboBox::is_open(ui.ctx(), widget)
            && let Some(mut area) = egui::containers::AreaState::load(ui.ctx(), popup)
        {
            area.size = None;
            ui.memory_mut(|memory| memory.areas_mut().set_state(egui::LayerId::new(egui::Order::Foreground, popup), area));
            ui.ctx().request_discard("searchable dropdown contents changed");
        }
    }
    let popup = super::container::show_combo(ui, ui.make_persistent_id(egui::IdSalt::new(id)), combo, |ui| {
        let t = Tokens::get();
        let popup_min_width = if painter.is_some() {
            let most = (ui.ctx().content_rect().width() - t.space_24 * 2.0).max(0.0);
            dimension(t.form_card_width.min(most))
        } else {
            0.0
        };
        if popup_min_width > 0.0 {
            ui.set_min_width(ui.available_width().max(popup_min_width));
        }
        // Opted-in pickers keep editor focus while arrows move the highlighted result.
        // Only those pickers consume Enter before it reaches an enclosing dialog.
        let search_id = state.with("editor");
        let focused = ui.memory(|memory| memory.has_focus(search_id));
        let (up, down, enter, escape) = if keyboard_selection && focused {
            ui.input_mut(|input| {
                (
                    input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
                    input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
                    input.consume_key(egui::Modifiers::NONE, egui::Key::Enter),
                    input.consume_key(egui::Modifiers::NONE, egui::Key::Escape),
                )
            })
        } else {
            (false, false, false, false)
        };
        if escape {
            ui.close();
        }
        let search = ui.add(
            text_input(egui::TextEdit::singleline(filter))
                .id(search_id)
                .char_limit(1024)
                .hint_text(solidcraft_ui_text::tr_label("Search"))
                .desired_width(f32::INFINITY),
        );
        if !ui.data(|data| data.get_temp::<bool>(state.with("focused"))).unwrap_or(false) {
            if search.has_focus() {
                ui.data_mut(|data| data.insert_temp(state.with("focused"), true));
            } else {
                search.request_focus();
                ui.ctx().request_repaint();
            }
        }
        // Preferences types into its own search only while no field has the keyboard.
        if search.has_focus() {
            super::settings_search::note_key_sink(ui.ctx());
        }
        solidcraft_ui_registry::publish_handle(&format!("dialog:{row} search"), search.rect.center());
        if let Some(custom) = custom {
            let response = ui.selectable_label(false, custom);
            solidcraft_ui_registry::publish_handle(&format!("dialog:{row} file"), response.rect.center());
            if response.clicked() || enter {
                chosen = Some(filter.trim().to_owned());
                ui.close();
            }
            return;
        }
        let query = filter.to_lowercase();
        let visible: Vec<_> = options.iter().filter(|option| search_finds(painter.as_deref(), option, &query)).collect();
        let cursor_id = state.with("cursor");
        let initial = if query.is_empty() { visible.iter().position(|option| is_current_option(painter.as_deref(), option, current)) } else { None };
        // Only deliberate arrow navigation is stored. Until then, discovery can add the
        // current value and update its automatic highlight without leaving a stale cursor.
        let mut cursor = initial;
        if keyboard_selection {
            let navigated = ui.data(|data| data.get_temp::<String>(cursor_id));
            if !search.changed() {
                cursor = navigated.as_ref().and_then(|value| visible.iter().position(|option| option.value == value.as_str())).or(initial);
            }
            if search.changed() || navigated.as_ref().is_some_and(|value| !visible.iter().any(|option| option.value == value.as_str())) {
                ui.data_mut(|data| data.remove::<String>(cursor_id));
            }
        }
        if down && !visible.is_empty() {
            cursor = Some(cursor.map_or(0, |index| (index + 1).min(visible.len().saturating_sub(1))));
        }
        if up && !visible.is_empty() {
            cursor = Some(cursor.map_or(visible.len().saturating_sub(1), |index| index.saturating_sub(1)));
        }
        if enter && let Some(option) = visible.get(cursor.unwrap_or(0)) {
            chosen = Some(option.value.to_owned());
            ui.close();
        }
        if (up || down)
            && let Some(option) = cursor.and_then(|index| visible.get(index))
        {
            // Keep the chosen value when newly discovered options change the row order.
            ui.data_mut(|data| data.insert_temp(cursor_id, option.value.to_owned()));
        }
        let scroll_area = egui::ScrollArea::vertical()
            .id_salt(format!("{id}_list"))
            .max_height(t.space_24 * 10.0)
            .min_scrolled_height(if fit_contents { 0.0 } else { t.space_24 * 10.0 })
            .auto_shrink([false, fit_contents]);
        if let Some(row_painter) = painter {
            let item_h = t.space_24;
            let spacing = ui.spacing().item_spacing.y;
            let stride = item_h + spacing;
            let trailing_pending = !fit_contents && pending.is_some();
            let total_rows = visible.len() + usize::from(trailing_pending);
            let total_height = if total_rows == 0 { 0.0 } else { (total_rows as f32 * stride - spacing).max(0.0) };
            scroll_area.show_viewport(ui, |ui, viewport| {
                let list_width = dimension(ui.available_width().max(popup_min_width));
                ui.set_min_size(vec2(list_width, total_height));
                let origin = ui.max_rect().min;
                if (up || down)
                    && let Some(cursor_idx) = cursor
                {
                    let cursor_rect =
                        egui::Rect::from_min_size(egui::pos2(origin.x, origin.y + cursor_idx as f32 * stride), vec2(list_width, item_h));
                    ui.scroll_to_rect(cursor_rect, Some(egui::Align::Center));
                }
                let first = if stride > 0.0 { (viewport.min.y / stride).floor().max(0.0) as usize } else { 0 };
                let last = if stride > 0.0 { ((viewport.max.y / stride).ceil().max(0.0) as usize + 1).min(total_rows) } else { total_rows };
                let visible_end = last.min(visible.len());
                let visible_start = first.min(visible_end);
                let text_pad = ui.spacing().button_padding.x;
                let text_width = (list_width - 2.0 * text_pad).max(0.0);
                row_painter.begin(ui, vec2(text_width, item_h));
                let button_font = egui::TextStyle::Button.resolve(ui.style());
                for index in visible_start..visible_end {
                    let Some(option) = visible.get(index) else { continue };
                    let row_rect = egui::Rect::from_min_size(egui::pos2(origin.x, origin.y + index as f32 * stride), vec2(list_width, item_h));
                    let selected = cursor.map_or_else(|| is_current_option(Some(&*row_painter), option, current), |cursor| cursor == index);
                    let row_id = ui.make_persistent_id(("search_row", index, option.value));
                    let response = ui.interact(row_rect, row_id, egui::Sense::click());
                    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, selected, option.label));
                    let visuals = ui.style().interact_selectable(&response, selected);
                    if selected || response.hovered() || response.has_focus() {
                        ui.painter().rect_filled(row_rect, visuals.corner_radius, visuals.weak_bg_fill);
                    }
                    let ink = visuals.text_color();
                    let text_rect = egui::Rect::from_min_max(
                        egui::pos2(row_rect.left() + text_pad, row_rect.top()),
                        egui::pos2((row_rect.right() - text_pad).max(row_rect.left() + text_pad), row_rect.bottom()),
                    );
                    let truncated = match row_painter.paint_row(ui, text_rect, option, ink) {
                        SearchRowPaint::Painted => false,
                        SearchRowPaint::PaintedTruncated => true,
                        SearchRowPaint::Fallback => super::text::paint_text_char_elided(ui, text_rect, option.label, button_font.clone(), ink),
                    };
                    if let Some(handle) = option.handle {
                        solidcraft_ui_registry::publish_handle(handle, row_rect.center());
                    }
                    let clicked = response.clicked();
                    if truncated {
                        response.backing_on_hover_text(option.label);
                    }
                    if clicked {
                        chosen = Some(option.value.to_owned());
                        ui.close();
                    }
                }
                const OVERSCAN: usize = 4;
                let pre_start = visible_start.saturating_sub(OVERSCAN);
                let post_end = (visible_end + OVERSCAN).min(visible.len());
                for index in (pre_start..visible_start).chain(visible_end..post_end) {
                    if let Some(option) = visible.get(index) {
                        row_painter.prefetch(option);
                    }
                }
                row_painter.end(ui.ctx());
                if trailing_pending
                    && let Some(pending) = pending
                    && (first..last).contains(&visible.len())
                {
                    let pending_rect =
                        egui::Rect::from_min_size(egui::pos2(origin.x, origin.y + visible.len() as f32 * stride), vec2(list_width, item_h));
                    paint_text(ui, pending_rect, pending, egui::TextStyle::Body.resolve(ui.style()), t.form_dim, false);
                }
            });
        } else {
            scroll_area.show(ui, |ui| {
                for (index, option) in visible.iter().enumerate() {
                    let response = ui.selectable_label(cursor.map_or(current == option.label, |cursor| cursor == index), option.label);
                    if (up || down) && cursor == Some(index) {
                        response.scroll_to_me(Some(egui::Align::Center));
                    }
                    if let Some(handle) = option.handle {
                        solidcraft_ui_registry::publish_handle(handle, response.rect.center());
                    }
                    if response.clicked() {
                        chosen = Some(option.value.to_owned());
                        ui.close();
                    }
                }
                if !fit_contents && let Some(pending) = pending {
                    ui.label(pending);
                }
            });
        }
        if fit_contents && let Some(pending) = pending {
            ui.label(pending);
        }
    });
    let response = popup.response;
    if popup.inner.is_some() && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        response.request_focus();
    }
    if !egui::ComboBox::is_open(ui.ctx(), response.id) {
        ui.data_mut(|data| {
            data.remove::<bool>(state.with("focused"));
            data.remove::<String>(state.with("cursor"));
        });
    }
    publish(ui, &response, egui::Role::ComboBox);
    chosen
}

/// Longest search text and custom value a `search_picker` takes.
const SEARCH_TEXT_CAP: usize = 256;
/// Characters of a label shown on a `search_picker` row, and of a tip or note shown with it.
const SEARCH_LABEL_CAP: usize = 64;
const SEARCH_NOTE_CAP: usize = 1024;
/// Characters of a `search_picker` note shown under its list; the rest shows on hover.
const SEARCH_NOTE_SHOWN: usize = 200;
/// Rows a `search_picker` makes room for when it opens with none.
const SEARCH_ROWS_AWAITED: usize = 6;

/// Paints a `search_picker` row's symbol in the square it is given, in the ink it is given.
pub type SearchIcon<'a> = &'a dyn Fn(&egui::Painter, egui::Rect, egui::Color32);

/// One row of a `search_picker`. The value, label, tip and aliases are searched; `tip` also shows
/// on hover, and a change of `group` between rows draws a heading.
#[derive(Default)]
pub struct SearchChoice<'a> {
    pub value: &'a str,
    pub label: &'a str,
    pub tip: &'a str,
    pub group: Option<&'a str>,
    /// Other words the row is found by, as its label is: "pos" for Position, "mmc" for a maximum
    /// material modifier.
    pub aliases: &'a [&'a str],
    /// The row's symbol, drawn in a square before its label. Once any row has one, every label
    /// starts after that square, so the list stays aligned.
    pub icon: Option<SearchIcon<'a>>,
    /// Why the row can't be picked now: it stays listed, greyed, with this on hover, and neither a
    /// click nor Enter picks it.
    pub disabled: Option<&'a str>,
}

/// What a `search_picker` shows.
pub struct SearchPicker<'a> {
    /// ComboBox id salt; it also keys the search text, so one per picker in the window.
    pub id: &'a str,
    /// Scenario names: the control `{handles}`, its box `{handles}:search`, its custom row
    /// `{handles}:custom` and its rows `{handles}:{value}`.
    pub handles: &'a str,
    /// The text on the closed control, and the value of the row to highlight.
    pub current: &'a str,
    pub current_value: &'a str,
    /// The search box's empty-text hint.
    pub hint: &'a str,
    pub choices: &'a [SearchChoice<'a>],
    /// Offer what was typed as a value of its own when it is not a listed one.
    pub custom: bool,
    /// A dim line under the list: still listing, or why it could not.
    pub note: Option<&'a str>,
    /// With two or more groups, each folds under its header. Before anything is typed, only the
    /// current value's group and this one are open (every group, when neither names one); a group
    /// with a match opens once something is typed; a fold made by hand stays until the popup closes.
    pub open_group: Option<&'a str>,
    pub enabled: bool,
    /// The heading over the listed rows; none: "Available models", as the agent chat's pickers say.
    pub heading: Option<&'a str>,
    /// The current choice's symbol, drawn before its text on the closed control.
    pub current_icon: Option<SearchIcon<'a>>,
}

impl Default for SearchPicker<'_> {
    fn default() -> Self {
        Self {
            id: "",
            handles: "",
            current: "",
            current_value: "",
            hint: "",
            choices: &[],
            custom: false,
            note: None,
            open_group: None,
            enabled: true,
            heading: None,
            current_icon: None,
        }
    }
}

/// A `search_picker` choice: a listed value, or one typed into the box.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Picked {
    Listed(String),
    Custom(String),
}

/// Dropdown whose popup opens on a focused search box over a list of `choices`, filtered as the
/// box is typed in, with an optional row taking the typed text as a value of its own. Enter picks
/// the exact or first match, else the typed text. Only the rows in view are laid out, so a long
/// list stays cheap. Returns the pick and the control's response.
/// Tokens: dropdown tokens, field tokens, `space_24`, `font_small`, `text_dim`, `form_card_width`.
pub fn search_picker(ui: &mut Ui, p: SearchPicker<'_>) -> egui::InnerResponse<Option<Picked>> {
    super::settings_search::note_current(ui, p.current);
    // As in `dropdown_menu_with_close_behavior`: only a search probe skips the real control.
    if super::settings_search::querying(ui)
        && (!ui.is_visible() || (super::settings_search::suppress_chrome(ui) && !super::settings_search::texts_hit(ui, &[p.current])))
    {
        return egui::InnerResponse::new(None, super::settings_search::hidden_response(ui));
    }
    let state = egui::Id::unique(p.id);
    let mut picked = None;
    let response = ui
        .add_enabled_ui(p.enabled, |ui| {
            let side = search_icon_side();
            let combo = egui::ComboBox::from_id_salt(p.id).width(dimension(ui.available_width())).height(Tokens::get().space_24 * 20.0);
            let combo = match p.current_icon {
                // The square the icon is painted in once the control is laid out.
                Some(_) => combo.selected_text((egui::Atom::custom(egui::IdSalt::new("search_picker_icon"), vec2(side, side)), p.current)),
                None => combo.selected_text(p.current),
            };
            let combo = combo.icon(dropdown_arrow).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
            let response = super::container::show_combo(ui, ui.make_persistent_id(egui::IdSalt::new(p.id)), combo, |ui| {
                picked = search_picker_popup(ui, &p, state)
            })
            .response;
            if let Some(icon) = p.current_icon {
                let left = response.rect.left() + ui.spacing().button_padding.x;
                let square = egui::Rect::from_center_size(egui::pos2(left + side / 2.0, response.rect.center().y), vec2(side, side));
                let ink = if ui.is_enabled() { ui.visuals().text_color() } else { Tokens::get().text_dim };
                icon(ui.painter(), square, ink);
            }
            // Closed: the next opening starts with an empty box that has the focus.
            if !egui::ComboBox::is_open(ui.ctx(), response.id) {
                ui.data_mut(|data| {
                    data.remove::<String>(state.with("filter"));
                    data.remove::<bool>(state.with("focused"));
                    data.remove::<f32>(state.with("height"));
                    data.remove::<SearchFolds>(state.with("folds"));
                });
            }
            response
        })
        .inner;
    publish(ui, &response, egui::Role::ComboBox);
    solidcraft_ui_registry::publish_target(p.handles, response.rect);
    egui::InnerResponse::new(picked, response)
}

/// What a `search_picker` shows while it is open; the pick, if one was made this frame.
fn search_picker_popup(ui: &mut Ui, p: &SearchPicker<'_>, state: egui::Id) -> Option<Picked> {
    let t = Tokens::get();
    let (filter_id, focused_id, folds_id) = (state.with("filter"), state.with("focused"), state.with("folds"));
    // Esc closes this popup only: left in the input, it would also cancel a dialog around it.
    if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        ui.close();
    }
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
    // The rows' text starts where the box's and the headings' do.
    ui.spacing_mut().button_padding.x = t.form_inset;
    ui.set_min_width(search_popup_width(ui, p));
    let mut filter: String = ui.data(|data| data.get_temp(filter_id)).unwrap_or_default();
    let search = ui.add(
        text_input(egui::TextEdit::singleline(&mut filter))
            .id(state.with("search"))
            .char_limit(SEARCH_TEXT_CAP)
            .hint_text(p.hint)
            .background_color(t.input_fill())
            .desired_width(f32::INFINITY),
    );
    t.input_bevel(ui, &search);
    solidcraft_ui_registry::publish_target(&format!("{}:search", p.handles), search.rect);
    // Asked until it has it: over a modal window egui drops the request of the opening's first frame.
    if !ui.data(|data| data.get_temp::<bool>(focused_id)).unwrap_or(false) {
        if search.has_focus() {
            ui.data_mut(|data| data.insert_temp(focused_id, true));
        } else {
            search.request_focus();
            ui.ctx().request_repaint();
        }
    }
    if search.has_focus() {
        super::settings_search::note_key_sink(ui.ctx());
    }
    if search.changed() {
        ui.data_mut(|data| data.insert_temp(filter_id, filter.clone()));
    }
    let typed = filter.trim();
    let query: String = typed.chars().flat_map(char::to_lowercase).collect();
    // One buffer for every row: this runs each frame the popup is open, over a list of thousands.
    let mut searched = String::new();
    let mut hit = |choice: &SearchChoice<'_>| {
        searched.clear();
        for text in [choice.value, choice.label, choice.tip].into_iter().chain(choice.aliases.iter().copied()) {
            searched.extend(text.chars().take(SEARCH_TEXT_CAP).flat_map(char::to_lowercase));
            searched.push('\n');
        }
        searched.contains(&query)
    };
    let visible: Vec<&SearchChoice<'_>> = p.choices.iter().filter(|choice| query.is_empty() || hit(choice)).collect();
    // Two or more groups fold under their headers: open by default are the current value's group,
    // `open_group`, and every group once something is typed; a fold made by hand stays until the
    // popup closes.
    let grouped = search_groups(p.choices).iter().filter(|(group, _)| group.is_some()).count() >= 2;
    let folds: SearchFolds = ui.data(|data| data.get_temp(folds_id)).unwrap_or_default();
    let current_group = p.choices.iter().find(|c| c.value == p.current_value).and_then(|c| c.group).filter(|g| !g.is_empty());
    let nothing_preferred = p.open_group.is_none() && current_group.is_none();
    let is_open = |group: &str| {
        folds.get(group).copied().unwrap_or(!query.is_empty() || nothing_preferred || Some(group) == p.open_group || Some(group) == current_group)
    };
    let rows = search_rows(&visible, grouped, &is_open);
    let shown: Vec<&SearchChoice<'_>> = rows.iter().filter_map(|row| if let SearchRow::Choice(c) = row { Some(*c) } else { None }).collect();
    let custom = (p.custom && !typed.is_empty() && !p.choices.iter().any(|c| c.value == typed)).then_some(typed);
    let mut picked = None;
    let mut toggled: Option<(String, bool)> = None;
    // Every label starts after the icons' column once any row has an icon.
    let icons = p.choices.iter().any(|c| c.icon.is_some());
    if search.lost_focus() && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)) {
        // A greyed row is never the one Enter takes.
        let found = visible.iter().find(|c| c.value == typed && c.disabled.is_none()).or_else(|| shown.iter().find(|c| c.disabled.is_none()));
        picked = match (typed.is_empty(), found, custom) {
            // Nothing asked for: the choice stands.
            (true, ..) => {
                ui.close();
                None
            }
            (_, Some(choice), _) => Some(Picked::Listed(choice.value.to_owned())),
            (_, None, Some(model)) => Some(Picked::Custom(model.to_owned())),
            (_, None, None) => {
                search.request_focus();
                None
            }
        };
    }
    let width = ui.available_width();
    let note = p.note.map(|note| {
        let shown = compact(note, SEARCH_NOTE_SHOWN);
        ui.painter().layout(shown, egui::FontId::proportional(t.font_small), t.text_dim, width)
    });
    let gap = ui.spacing().item_spacing.y;
    let note_height = note.as_ref().map_or(0.0, |note| note.size().y + gap);
    let row_height = row_height();
    let most = ui.ctx().content_rect().height() - t.space_24 * 4.0;
    // A popup's Ui stays within its size of the last frame, so it can't grow once it is open. All
    // that can change below the box shares a height fixed when it opens, the list taking the rest.
    let height = ui.data_mut(|data| {
        *data.get_temp_mut_or_insert_with(state.with("height"), || {
            let rows = p.choices.len() + search_groups(p.choices).iter().filter(|(group, _)| group.is_some()).count();
            // No rows yet: they may still be on their way, and this can't grow to take them.
            let rows = if rows == 0 { SEARCH_ROWS_AWAITED } else { rows };
            let heading = t.space_16 + gap;
            let custom = if p.custom { heading + row_height + gap } else { 0.0 };
            let list = (rows as f32 * (row_height + gap)).clamp(custom + row_height + gap, t.space_24 * 10.0);
            (heading + list + note_height).min(most).max(heading + custom + row_height + gap)
        })
    });
    ui.allocate_ui(vec2(dimension(width), height), |ui| {
        ui.set_min_height(height);
        if let Some(model) = custom {
            search_heading(ui, solidcraft_ui_text::tr_by_id("ui.agent_chat_custom_heading"), t.space_16);
            let text = solidcraft_ui_text::format("ui.agent_chat_model_custom", &[("model", &compact(model, SEARCH_LABEL_CAP))]);
            let row = search_row(ui, &text, false);
            solidcraft_ui_registry::publish_target(&format!("{}:custom", p.handles), row.rect);
            if row.clicked() {
                picked = Some(Picked::Custom(model.to_owned()));
            }
        }
        if !visible.is_empty() {
            search_heading(ui, p.heading.unwrap_or_else(|| solidcraft_ui_text::tr_by_id("ui.agent_chat_models_heading")), t.space_16);
            // Rows of one height, group headings too: only those in view are laid out.
            let list = (ui.available_height() - note_height).max(row_height);
            egui::ScrollArea::vertical()
                .id_salt(state.with("list"))
                .max_height(list)
                .min_scrolled_height(list)
                .auto_shrink([false, false])
                .show_rows(ui, row_height, rows.len(), |ui, range| {
                    for row in rows.get(range).unwrap_or_default() {
                        match row {
                            SearchRow::Heading(group) => search_heading(ui, group, row_height),
                            SearchRow::Group { name, count, open } => {
                                let response = search_group_row(ui, name, *count, *open);
                                solidcraft_ui_registry::publish_target(&format!("{}:group:{}", p.handles, name), response.rect);
                                if response.clicked() {
                                    toggled = Some(((*name).to_owned(), !*open));
                                }
                            }
                            SearchRow::Choice(choice) => {
                                let label = compact(choice.label, SEARCH_LABEL_CAP);
                                let selected = choice.value == p.current_value;
                                let response = if icons || choice.disabled.is_some() {
                                    search_row_drawn(ui, &label, selected, choice, icons)
                                } else {
                                    search_row(ui, &label, selected)
                                };
                                solidcraft_ui_registry::publish_target(&format!("{}:{}", p.handles, choice.value), response.rect);
                                let tip = choice.disabled.unwrap_or(choice.tip);
                                let response = if tip.is_empty() { response } else { response.backing_on_hover_text(compact(tip, SEARCH_NOTE_CAP)) };
                                if response.clicked() && choice.disabled.is_some() {
                                    // Typing and Enter go on in the box.
                                    search.request_focus();
                                } else if response.clicked() {
                                    picked = Some(Picked::Listed(choice.value.to_owned()));
                                }
                            }
                        }
                    }
                });
        }
        if let Some((group, open)) = toggled {
            let mut folds = folds;
            folds.insert(group, open);
            ui.data_mut(|data| data.insert_temp(folds_id, folds));
            // The click took the focus from the box; typing goes on filtering.
            search.request_focus();
        }
        if let Some(note) = note {
            let response = ui.add(egui::Label::new(note));
            if let Some(whole) = p.note.filter(|whole| whole.chars().count() > SEARCH_NOTE_SHOWN) {
                response.backing_on_hover_text(compact(whole, SEARCH_NOTE_CAP));
            }
        }
    });
    if picked.is_some() {
        ui.close();
    }
    picked
}

enum SearchRow<'a> {
    /// A lone group's dim heading.
    Heading(&'a str),
    /// One of several groups: its header, with how many of its choices are listed, folded or open.
    Group {
        name: &'a str,
        count: usize,
        open: bool,
    },
    Choice(&'a SearchChoice<'a>),
}

/// The folds made by hand in one opening of a `search_picker`: group name to open.
type SearchFolds = std::collections::HashMap<String, bool>;

/// The groups among `choices` in order of first appearance, each with its choices; `None` is the
/// choices with no group.
fn search_groups<'a, 'c, I>(choices: I) -> Vec<(Option<&'a str>, Vec<&'c SearchChoice<'a>>)>
where
    'a: 'c,
    I: IntoIterator<Item = &'c SearchChoice<'a>>,
{
    let mut groups: Vec<(Option<&'a str>, Vec<&'c SearchChoice<'a>>)> = Vec::new();
    for choice in choices {
        let group = choice.group.filter(|g| !g.is_empty());
        match groups.iter_mut().find(|(name, _)| *name == group) {
            Some((_, members)) => members.push(choice),
            None => groups.push((group, vec![choice])),
        }
    }
    groups
}

/// The list's rows: each group's choices under its header, which folds them when there are several
/// groups and is a plain heading when there is one; choices with no group as they are.
fn search_rows<'a>(visible: &[&'a SearchChoice<'a>], grouped: bool, is_open: &dyn Fn(&str) -> bool) -> Vec<SearchRow<'a>> {
    let mut rows = Vec::with_capacity(visible.len());
    for (group, members) in search_groups(visible.iter().copied()) {
        match group {
            Some(name) if grouped => {
                let open = is_open(name);
                rows.push(SearchRow::Group { name, count: members.len(), open });
                if open {
                    rows.extend(members.into_iter().map(SearchRow::Choice));
                }
            }
            Some(name) => {
                rows.push(SearchRow::Heading(name));
                rows.extend(members.into_iter().map(SearchRow::Choice));
            }
            None => rows.extend(members.into_iter().map(SearchRow::Choice)),
        }
    }
    rows
}

/// The header of one of several groups in a `search_picker`: a chevron, the name, how many of its
/// choices are listed, and a rule. A click folds or opens the group.
fn search_group_row(ui: &mut Ui, name: &str, count: usize, open: bool) -> Response {
    let t = Tokens::get();
    let (rect, response) = ui.allocate_exact_size(vec2(dimension(ui.available_width()), row_height()), egui::Sense::click());
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let painter = ui.painter();
    if response.hovered() {
        painter.rect_filled(rect, t.radius_sm, t.hover);
    }
    let y = rect.center().y;
    super::disclosure(painter, egui::pos2(rect.left() + t.form_inset + t.space_8 * 0.5, y), open, t.text_dim);
    let small = egui::FontId::proportional(t.font_small);
    let title = painter.layout_no_wrap(compact(&name.to_uppercase(), SEARCH_LABEL_CAP), small.clone(), t.text);
    let title_pos = egui::pos2(rect.left() + t.form_inset + t.space_16, y - title.size().y / 2.0 - egui::galley_cap_ink_rise(painter, &title));
    let title_width = title.size().x;
    painter.galley(title_pos, title, t.text);
    let number = painter.layout_no_wrap(count.to_string(), small, t.text_dim);
    let pad = t.space_8 * 0.75;
    let badge_height = (number.size().y + pad).min(rect.height());
    let badge = egui::Rect::from_min_size(
        egui::pos2(title_pos.x + title_width + t.space_8, y - badge_height / 2.0),
        vec2(number.size().x + pad * 2.0, badge_height),
    );
    painter.rect_filled(badge, t.radius_sm, t.chip);
    painter.galley(egui::pos2(badge.left() + pad, y - number.size().y / 2.0 - egui::galley_cap_ink_rise(painter, &number)), number, t.text_dim);
    let (rule_from, rule_to) = (badge.right() + t.space_8, rect.right() - t.form_inset);
    if rule_from < rule_to {
        painter.hline(rule_from..=rule_to, y, egui::Stroke::new(1.0, t.border));
    }
    response.backing_on_hover_text(solidcraft_ui_text::format("ui.agent_chat_provider_models", &[("count", &count.to_string())]))
}

/// A `search_picker` row: as `list_picker`, but read from the left, as a list of ids is.
fn search_row(ui: &mut Ui, text: &str, selected: bool) -> Response {
    ui.add_sized(vec2(dimension(ui.available_width()), row_height()), egui::Button::selectable(selected, (text, egui::Atom::grow())))
}

/// The side of the square a `search_picker` symbol is drawn in.
fn search_icon_side() -> f32 {
    row_height() - Tokens::get().space_8
}

/// A `search_picker` row drawn by hand, for a list with symbols or a greyed row: a symbol's square
/// (when `icons`), then the label, in the dim ink and taking no clicks when the row is `disabled`.
fn search_row_drawn(ui: &mut Ui, text: &str, selected: bool, choice: &SearchChoice<'_>, icons: bool) -> Response {
    let t = Tokens::get();
    let disabled = choice.disabled.is_some();
    // A greyed row takes its click only to give the search box its focus back (the caller does).
    let (rect, response) = ui.allocate_exact_size(vec2(dimension(ui.available_width()), row_height()), egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, !disabled, selected, text));
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let visuals = ui.style().interact_selectable(&response, selected);
    if selected || (!disabled && (response.hovered() || response.has_focus())) {
        ui.painter().rect_filled(rect, visuals.corner_radius, visuals.weak_bg_fill);
    }
    let ink = if disabled { t.text_dim } else { visuals.text_color() };
    let mut left = rect.left() + ui.spacing().button_padding.x;
    if icons {
        let side = search_icon_side();
        if let Some(icon) = choice.icon {
            icon(ui.painter(), egui::Rect::from_center_size(egui::pos2(left + side / 2.0, rect.center().y), vec2(side, side)), ink);
        }
        left += side + t.space_8;
    }
    let text_rect = egui::Rect::from_min_max(egui::pos2(left, rect.top()), egui::pos2(rect.right() - ui.spacing().button_padding.x, rect.bottom()));
    paint_text(ui, text_rect, text, egui::TextStyle::Button.resolve(ui.style()), ink, false);
    response
}

/// A dim one-line heading in a `search_picker`'s popup.
fn search_heading(ui: &mut Ui, text: &str, height: f32) {
    let t = Tokens::get();
    let (rect, response) = ui.allocate_exact_size(vec2(dimension(ui.available_width()), height), egui::Sense::hover());
    paint_text(
        ui,
        rect.shrink2(vec2(t.form_inset, 0.0)),
        &compact(text, SEARCH_LABEL_CAP),
        egui::FontId::proportional(t.font_small),
        t.text_dim,
        false,
    );
    if text.chars().count() > SEARCH_LABEL_CAP {
        response.backing_on_hover_text(compact(text, SEARCH_NOTE_CAP));
    }
}

/// A `search_picker` popup's width: the control's, wide enough for the longest label and to search
/// in, and never wider than the window.
fn search_popup_width(ui: &Ui, p: &SearchPicker<'_>) -> f32 {
    let t = Tokens::get();
    let longest = p.choices.iter().map(|c| c.label).max_by_key(|label| label.chars().take(SEARCH_LABEL_CAP + 1).count()).unwrap_or("");
    let text = ui.painter().layout_no_wrap(compact(longest, SEARCH_LABEL_CAP), egui::TextStyle::Button.resolve(ui.style()), t.text).size().x;
    let icons = if p.choices.iter().any(|c| c.icon.is_some()) { search_icon_side() + t.space_8 } else { 0.0 };
    let wanted = text + icons + ui.spacing().button_padding.x * 2.0 + ui.spacing().scroll.bar_width + t.space_8;
    let most = (ui.ctx().content_rect().width() - t.space_24 * 2.0).max(0.0);
    dimension(wanted.max(ui.available_width()).max(t.form_card_width).min(most))
}

/// `text` cut to `max_chars`, with an ellipsis if anything was left out.
fn compact(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let short: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() { format!("{short}…") } else { short }
}

/// Completion/focus implementation shared by field variants. Tokens: `same as field`.
fn editor(ui: &mut Ui, value: &mut String, hint: &str, completion: bool) -> (bool, bool, Response) {
    editor_reserving(ui, value, hint, completion, 0.0)
}

/// `editor` whose text stops `reserve` points short of its right edge, for controls drawn there.
fn editor_reserving(ui: &mut Ui, value: &mut String, hint: &str, completion: bool, reserve: f32) -> (bool, bool, Response) {
    editor_with(ui, value, hint, completion, reserve, |ui, edit| ui.add_sized(vec2(dimension(ui.available_width()), row_height()), edit))
}

/// The form editor with a caller-owned draft and widget identity.
pub(crate) fn buffered_field(ui: &mut Ui, id: egui::Id, value: &mut String, expression: bool) -> Response {
    let before = value.clone();
    let mut response = editor_with(ui, value, "", expression, 0.0, |ui, edit| {
        let edit = if expression { edit } else { edit.font(egui::FontId::proportional(Tokens::get().font_label)) };
        ui.add_sized(vec2(dimension(ui.available_width()), row_height()), edit.id(id))
    })
    .2;
    // An accepted completion rewrites the text after the editor answered: report it as a change.
    if *value != before {
        response.mark_changed();
    }
    response
}

fn editor_with(
    ui: &mut Ui,
    value: &mut String,
    hint: &str,
    completion: bool,
    reserve: f32,
    show: impl FnOnce(&mut Ui, egui::TextEdit<'_>) -> Response,
) -> (bool, bool, Response) {
    let t = Tokens::get();
    // A field reserving a column draws arrows of its own there ([`count_field`],
    // [`stepped_field`]); a completing field keeps the host's step column, if any.
    let own_arrows = reserve > 0.0;
    let reserve = if !own_arrows && completion { expressions(ui.ctx()).map_or(0.0, |e| e.step_column(ui.ctx())) } else { reserve };
    let font = egui::FontId::monospace(t.font_label);
    let mut edit = text_input(egui::TextEdit::singleline(value)).hint_text(hint).font(font).background_color(t.input_fill()).clip_text(true);
    if reserve > 0.0 {
        let inset = t.form_inset.round() as i8;
        edit = edit.margin(egui::Margin { left: inset, right: inset.saturating_add(reserve.round() as i8), top: 0, bottom: 0 });
    }
    let mut response = show(ui, edit);
    if own_arrows {
        ui.ctx().data_mut(|data| data.insert_temp(response.id.with(OWN_ARROWS), true));
    } else if reserve > 0.0 {
        let frame = ui.ctx().cumulative_frame_nr();
        ui.ctx().data_mut(|data| data.insert_temp(response.id.with(HOST_COLUMN), frame));
    }
    if response.has_focus() {
        ui.ctx().data_mut(|data| data.insert_temp(egui::Id::unique("sc_focused_editor"), response.id));
    }
    super::keyboard_focus::note_selects_on_arrival(ui.ctx(), response.id);
    super::text_menu::menu(ui, &mut response, value, super::text_menu::Field::LINE);
    if response.has_focus() {
        super::settings_search::note_key_sink(ui.ctx());
    }
    if completion && ui.is_enabled() {
        ui.ctx().data_mut(|data| {
            let id = egui::Id::unique("sc_value_fields");
            if data.get_temp::<Vec<(egui::Id, usize)>>(id).is_some() {
                data.get_temp_mut_or_default::<Vec<(egui::Id, usize)>>(id).push((response.id, value.chars().count()));
            }
        });
    }
    solidcraft_theme::TabAccent::number_focus(ui, &response);
    t.input_bevel(ui, &response);
    let label = solidcraft_ui_text::tr_label(label(ui));
    response.widget_info(|| {
        let mut info = egui::WidgetInfo::labeled(egui::Role::TextInput, ui.is_enabled(), label);
        info.current_text_value = Some(value.clone());
        info
    });
    super::layout::publish_geometry(ui, &response);
    // A completion's Enter accepts the suggestion, rather than submitting the dialog.
    let edited = response.changed();
    let completed = completion && expressions(ui.ctx()).is_some_and(|e| e.complete(ui, &response, value));
    if completion {
        super::note_numeric_edit(ui, &response, Some(value), edited, completed);
        super::note_value_focus(ui.ctx(), &response);
        super::note_typed_expression(&response, value);
    }
    if completed {
        response.mark_changed();
    }
    (!completed && response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)), response.changed(), response)
}

/// The one dropdown arrow every kit dropdown draws (the kit chevron, dimmed), instead of egui's triangle.
fn dropdown_arrow(ui: &Ui, rect: egui::Rect, _visuals: &egui::style::WidgetVisuals, _open: bool) {
    super::dropdown_indicator(ui.painter(), rect, Tokens::get().text_dim);
}

/// Native dropdown with kit arrow and scenario option handles. Tokens: `text_dim; scope control/font tokens`.
pub fn dropdown(ui: &mut Ui, id: &str, selected: &mut usize, options: &[&str]) -> Response {
    dropdown_indexed(ui, id, selected, options, false, "")
}

/// Close after keyboard or accessibility selection, return focus to the trigger, and keep
/// the Enter that picked the option from submitting the enclosing form.
pub fn dropdown_with_keyboard_close(ui: &mut Ui, id: &str, selected: &mut usize, options: &[&str]) -> Response {
    dropdown_indexed(ui, id, selected, options, true, "")
}

/// [`dropdown_with_keyboard_close`] whose box takes a typed value too: a double click, F2 or Enter turns it into an editor,
/// Enter or leaving it takes the text, Escape leaves the value as it was. A typed option selects that option; any other text
/// goes to `value` and `selected` goes past the options, where `value` is what the box shows. Also returns whether Escape
/// was used up here. Tokens: `same as dropdown and field`.
pub fn dropdown_typed(ui: &mut Ui, id: &str, selected: &mut usize, options: &[&str], value: &mut String, expression: bool) -> (Response, bool) {
    let trigger = ui.make_persistent_id(egui::IdSalt::new(id));
    let typing = trigger.with("typing");
    let field = typing.with("field");
    if let Some(mut draft) = ui.data(|data| data.get_temp::<String>(typing)) {
        let mut response = buffered_field(ui, field, &mut draft, expression);
        if response.has_focus() {
            ui.data_mut(|data| data.insert_temp(typing, draft));
            return (response, false);
        }
        ui.data_mut(|data| data.remove::<String>(typing));
        ui.ctx().request_repaint();
        // (the row went out of sight while typed in: that text belongs to no value any more)
        if !response.lost_focus() {
            return (response, false);
        }
        let escaped = ui.input_mut(|input| {
            input.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
            input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
        });
        let text = draft.trim();
        if escaped {
            ui.memory_mut(|memory| memory.request_focus(trigger));
        } else if !text.is_empty() {
            let named = |option: &&str| option.eq_ignore_ascii_case(text) || solidcraft_ui_text::tr_label(option).eq_ignore_ascii_case(text);
            *selected = options.iter().position(named).unwrap_or(options.len());
            if *selected == options.len() {
                *value = text.to_owned();
            }
            response.mark_changed();
        }
        return (response, escaped);
    }
    let shown = options.get(*selected).map_or(value.as_str(), |option| solidcraft_ui_text::tr_label(option)).to_owned();
    // (before the list is drawn, which opens on Enter)
    let ready = ui.is_enabled() && ui.memory(|memory| memory.has_focus(trigger)) && !egui::ComboBox::is_open(ui.ctx(), trigger);
    let keyed = ready
        && ui
            .input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::F2) || input.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
    let response = dropdown_indexed(ui, id, selected, options, true, value);
    if keyed || (ui.is_enabled() && response.double_clicked()) {
        use egui::text::{CCursor, CCursorRange};
        // (the first of the two clicks opened the list)
        egui::Popup::close_id(ui.ctx(), trigger.with("popup"));
        let mut state = egui::TextEdit::load_state(ui.ctx(), field).unwrap_or_default();
        state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(shown.chars().count()))));
        state.store(ui.ctx(), field);
        ui.data_mut(|data| data.insert_temp(typing, shown));
        ui.memory_mut(|memory| memory.request_focus(field));
        ui.ctx().request_repaint();
    }
    (response, false)
}

/// In a card that grows ([`super::Panel::grow_label`]), record the width this dropdown needs to
/// show the widest of `options` in full, `lead` being what it draws before the text. Measuring
/// from text metrics rather than the painted trigger avoids sub-pixel rounding feedback at
/// fractional display scales. The enclosing card combines the widest dropdown with the label
/// column under [`super::Panel::choice_width_key`]. Tokens: the dropdown's.
fn note_choice_width<'a>(ui: &Ui, options: impl Iterator<Item = &'a str>, lead: f32) {
    if !(ui.is_visible() || ui.is_sizing_pass() || ui.ctx().will_discard()) {
        return;
    }
    let Some(grow) = ui.stack().iter().find_map(|node| node.tags().get_downcast::<super::layout::GrowLabel>(super::layout::GROW_LABEL)).copied()
    else {
        return;
    };
    let options: Vec<&str> = options.map(solidcraft_ui_text::tr_label).collect();
    let needed = super::ContentWidth::dropdown(ui, &options) + lead;
    let key = super::Panel::choice_needed_key(grow.key);
    let pass = ui.ctx().cumulative_pass_nr();
    ui.ctx().data_mut(|d| {
        let noted = match d.get_temp::<(u64, f32)>(key) {
            Some((seen, other)) if seen == pass => other.max(needed),
            _ => needed,
        };
        d.insert_temp(key, (pass, noted));
    });
}

/// `other` is shown while `selected` is past the options.
fn dropdown_indexed(ui: &mut Ui, id: &str, selected: &mut usize, options: &[&str], close_on_keyboard: bool, other: &str) -> Response {
    let before = *selected;
    let text = options.get(*selected).copied().map(solidcraft_ui_text::tr_label).unwrap_or(other);
    let row = label(ui).to_string();
    let mut restore_focus = false;
    let mut trigger = dropdown_menu(ui, id, text, |ui| {
        for (index, option) in options.iter().enumerate() {
            let response = ui.selectable_value(selected, index, solidcraft_ui_text::tr_label(option));
            solidcraft_ui_registry::publish_target(&format!("dialog:{row}:{option}"), response.rect);
            // Non-pointer activation does not trigger the popup's click-to-close.
            if close_on_keyboard && response.clicked() && !response.clicked_by(egui::PointerButton::Primary) {
                ui.close();
                restore_focus = true;
            }
        }
    });
    note_choice_width(ui, options.iter().copied(), 0.0);
    if *selected != before {
        trigger.mark_changed();
    }
    if restore_focus {
        trigger.request_focus();
        ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
    }
    trigger
}

/// The standard dropdown with a leading application icon on the current value and each option.
/// The text job reserves the icon's space; the native combo and selectable items own interaction.
pub fn dropdown_icons(ui: &mut Ui, id: &str, selected: &mut usize, options: &[(&str, &str)]) -> Response {
    let before = *selected;
    let (text, icon) = options.get(*selected).copied().unwrap_or(("", ""));
    let row = label(ui).to_owned();
    let mut trigger = dropdown_menu_width(ui, id, text, Some(icon), false, egui::PopupCloseBehavior::CloseOnClick, |ui| {
        for (index, (text, icon)) in options.iter().enumerate() {
            let response = ui.selectable_label(*selected == index, leading_icon_text(text));
            paint_dropdown_icon(ui, response.rect, icon);
            solidcraft_ui_registry::publish_target(&format!("dialog:{row}:{text}"), response.rect);
            if response.clicked() {
                *selected = index;
            }
        }
    });
    let t = Tokens::get();
    note_choice_width(ui, options.iter().map(|(text, _)| *text), t.space_16 + t.space_6);
    if *selected != before {
        trigger.mark_changed();
    }
    trigger
}

pub(super) fn leading_icon_text(text: &str) -> egui::text::LayoutJob {
    let t = Tokens::get();
    let mut job = egui::text::LayoutJob::default();
    job.append(
        text,
        t.space_16 + t.space_6,
        egui::TextFormat { font_id: egui::FontId::proportional(t.font_label), color: t.form_ink, ..Default::default() },
    );
    job
}

pub(super) fn leading_icon_rect(ui: &Ui, rect: egui::Rect) -> egui::Rect {
    let t = Tokens::get();
    egui::Rect::from_center_size(egui::pos2(rect.left() + ui.spacing().button_padding.x + t.space_8, rect.center().y), vec2(t.space_16, t.space_16))
}

fn paint_dropdown_icon(ui: &Ui, rect: egui::Rect, icon: &str) {
    let rect = leading_icon_rect(ui, rect);
    crate::icons::paint_ink(ui.painter(), rect, icon, Tokens::get().form_ink);
    solidcraft_ui_registry::publish_rect(&format!("dialog:dropdown_icon:{icon}"), rect);
}

/// [`dropdown`] whose options each show a picture beside them while hovered, painted by `preview`
/// for that option's index, so a choice can be seen before it is picked. Tokens: dropdown tokens,
/// the tooltip frame.
pub fn dropdown_previews(ui: &mut Ui, id: &str, selected: &mut usize, options: &[&str], preview: impl Fn(&mut Ui, usize)) -> Response {
    let before = *selected;
    let text = options.get(*selected).copied().map(solidcraft_ui_text::tr_label).unwrap_or("");
    let row = label(ui).to_string();
    let mut trigger = dropdown_menu(ui, id, text, |ui| {
        for (index, option) in options.iter().enumerate() {
            let response = ui.selectable_value(selected, index, solidcraft_ui_text::tr_label(option));
            solidcraft_ui_registry::publish_target(&format!("dialog:{row}:{option}"), response.rect);
            Container::tooltip_ui(&response, |ui| {
                preview(ui, index);
                solidcraft_ui_registry::publish_rect(&format!("dialog:preview:{row}:{option}"), ui.min_rect());
            });
        }
    });
    if *selected != before {
        trigger.mark_changed();
    }
    trigger
}

/// [`dropdown`] that also says whether an option was clicked, the one already shown included (a
/// pick of the shown option changes nothing, yet it is a choice).
pub fn dropdown_picked(ui: &mut Ui, id: &str, selected: &mut usize, options: &[&str]) -> bool {
    let text = options.get(*selected).copied().map(solidcraft_ui_text::tr_label).unwrap_or("");
    let row = label(ui).to_string();
    let mut picked = false;
    let trigger = dropdown_menu(ui, id, text, |ui| {
        for (index, option) in options.iter().enumerate() {
            let response = ui.selectable_value(selected, index, solidcraft_ui_text::tr_label(option));
            picked |= response.clicked();
            solidcraft_ui_registry::publish_handle(&format!("dialog:{row}:{option}"), response.rect.center());
        }
    });
    // The row is a handle as every dropdown's is, so a scenario or the control channel opens it
    // and picks an option, the same value included.
    solidcraft_ui_registry::publish_handle(&format!("dialog:{row}"), trigger.rect.center());
    picked
}

/// The dropdown [`super::segmented`] shows when its words don't fit side by side. Like a segment,
/// an option picked again counts, and option `n` answers to `targets[n]` too. Tokens: the dropdown's.
pub(super) fn dropdown_in_place_of_segments(ui: &mut Ui, id: &str, selected: &mut usize, options: &[&str], targets: &[&str]) -> bool {
    let text = options.get(*selected).copied().map(solidcraft_ui_text::tr_label).unwrap_or("");
    let row = label(ui).to_string();
    let mut picked = false;
    let mut restore_focus = false;
    let trigger = dropdown_menu(ui, id, text, |ui| {
        for (index, option) in options.iter().enumerate() {
            let response = ui.selectable_value(selected, index, solidcraft_ui_text::tr_label(option));
            picked |= response.clicked();
            // Non-pointer activation does not trigger the popup's click-to-close.
            if response.clicked() && !response.clicked_by(egui::PointerButton::Primary) {
                ui.close();
                restore_focus = true;
            }
            for target in std::iter::once(format!("dialog:{row}:{option}")).chain(targets.get(index).map(|target| (*target).to_string())) {
                solidcraft_ui_registry::publish_target(&target, response.rect);
            }
        }
    });
    note_choice_width(ui, options.iter().copied(), 0.0);
    if restore_focus {
        trigger.request_focus();
        ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
    }
    picked
}

/// [`dropdown`] over a long list, its options under group headings, that opens with its current
/// choice in the middle of its view, the options on either side of it shown ([`dropdown`] always
/// opens at the top of its list). `headings` puts a heading over the option at its index; headings
/// and options are translated. The choice is brought into view once, as the list opens, and the
/// list scrolls freely after that. Its options are published as [`dropdown`]'s are
/// (`dialog:<row>:<option>`), and the part of the list in view as `dialog:list:<row>`. Tokens:
/// dropdown tokens, the menu heading's.
pub fn dropdown_grouped(ui: &mut Ui, id: &str, selected: &mut usize, options: &[&str], headings: &[(usize, &str)]) -> Response {
    let text = options.get(*selected).copied().map(solidcraft_ui_text::tr_label).unwrap_or("");
    let row = label(ui).to_string();
    // Whether the list was open the frame before.
    let was_open = ui.make_persistent_id((id, "open"));
    let revealed = ui.ctx().data(|d| d.get_temp::<bool>(was_open)).unwrap_or(false);
    let mut open = false;
    let trigger = dropdown_menu(ui, id, text, |ui| {
        open = true;
        // As wide as its widest heading: a heading is drawn, not laid out, so it would not widen
        // the list as a long option does, and would run past its edge.
        let widest = headings.iter().map(|(_, heading)| crate::Menu::heading_width(ui, heading)).fold(0.0, f32::max);
        ui.set_min_width(widest);
        solidcraft_ui_registry::publish_rect(&format!("dialog:list:{row}"), ui.clip_rect());
        for (index, option) in options.iter().enumerate() {
            for (_, heading) in headings.iter().filter(|(at, _)| *at == index) {
                crate::Menu::heading(ui, heading);
            }
            let response = ui.selectable_value(&mut *selected, index, solidcraft_ui_text::tr_label(option));
            solidcraft_ui_registry::publish_target(&format!("dialog:{row}:{option}"), response.rect);
            if !revealed && index == *selected && !ui.clip_rect().contains_rect(response.rect) {
                response.scroll_to_me_animation(Some(egui::Align::Center), egui::style::ScrollAnimation::none());
                // The list is laid out again where it opens, in the same frame: it is never shown,
                // nor its options published, at the top first.
                ui.ctx().request_discard("a long list opens at its choice");
            }
        }
    });
    ui.ctx().data_mut(|d| d.insert_temp(was_open, open));
    note_choice_width(ui, options.iter().copied(), 0.0);
    trigger
}

/// Dropdown with caller-supplied kit choices/actions, including disabled entries and stable
/// application handles. Tokens: dropdown tokens. Use `dropdown` for a simple indexed list.
pub fn dropdown_menu(ui: &mut Ui, id: impl egui::AsIdSalt, current: &str, add: impl FnOnce(&mut Ui)) -> Response {
    dropdown_menu_with_close_behavior(ui, id, current, egui::PopupCloseBehavior::CloseOnClick, add)
}

/// Whether the dropdown with this salt currently has its value popup open.
pub fn dropdown_is_open(ui: &Ui, id: impl egui::AsIdSalt) -> bool {
    egui::ComboBox::is_open(ui.ctx(), ui.make_persistent_id(egui::IdSalt::new(&id)))
}

/// A width-bounded toolbar picker. Long selected values and popup rows truncate;
/// callers can retain their complete labels in hover text.
pub fn bounded_dropdown_menu(ui: &mut Ui, id: impl egui::AsIdSalt, current: &str, width: f32, add: impl FnOnce(&mut Ui)) -> Response {
    super::settings_search::note_current(ui, current);
    if super::settings_search::querying(ui)
        && (!ui.is_visible() || (super::settings_search::suppress_chrome(ui) && !super::settings_search::texts_hit(ui, &[current])))
    {
        return super::settings_search::hidden_response(ui);
    }
    let width = dimension(width);
    let response = ui
        .allocate_ui_with_layout(vec2(width, row_height()), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_width(width);
            let widget = ui.make_persistent_id(egui::IdSalt::new(&id));
            let combo = egui::ComboBox::from_id_salt(id)
                .width(width)
                .height(Tokens::get().space_24 * 14.0)
                .selected_text(current)
                .truncate()
                .icon(dropdown_arrow);
            let popup = super::container::show_combo(ui, widget, combo, |ui| {
                ui.set_max_width(width);
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                add(ui);
            });
            let response = popup.response;
            if popup.inner.is_some() && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
                response.request_focus();
            }
            if response.has_focus() && ui.visuals().widgets.active.bg_stroke == ui.visuals().widgets.inactive.bg_stroke {
                ui.painter().rect_stroke(response.rect, Tokens::get().control_radius, ui.visuals().selection.stroke, egui::StrokeKind::Inside);
            }
            response
        })
        .inner;
    publish(ui, &response, egui::Role::ComboBox);
    // The shared kit publication supplies chrome and row metadata, but omits
    // the selected value. Restore both for the final focus/click announcement;
    // visual truncation must not truncate the accessible captured-source name.
    response.widget_info(|| {
        let row_label = label(ui);
        let name = if row_label.trim().is_empty() { current } else { solidcraft_ui_text::tr_label(row_label) };
        let mut info = egui::WidgetInfo::labeled(egui::Role::ComboBox, ui.is_enabled(), name);
        info.current_text_value = Some(current.to_owned());
        info
    });
    response
}

/// Dropdown with explicit dismissal behavior. For editable content use `CloseOnClickOutside`
/// and close the popup when a choice is accepted.
pub fn dropdown_menu_with_close_behavior(
    ui: &mut Ui,
    id: impl egui::AsIdSalt,
    current: &str,
    close_behavior: egui::PopupCloseBehavior,
    add: impl FnOnce(&mut Ui),
) -> Response {
    dropdown_menu_width(ui, id, current, None, false, close_behavior, add)
}

/// Intrinsic-width variant for horizontal toolbars and bottom strips.
pub fn compact_dropdown_menu(ui: &mut Ui, id: impl egui::AsIdSalt, current: &str, add: impl FnOnce(&mut Ui)) -> Response {
    dropdown_menu_width(ui, id, current, None, true, egui::PopupCloseBehavior::CloseOnClick, add)
}

/// [`compact_dropdown_menu`] with explicit dismissal behavior, as [`dropdown_menu_with_close_behavior`].
pub fn compact_dropdown_menu_with_close_behavior(
    ui: &mut Ui,
    id: impl egui::AsIdSalt,
    current: &str,
    close_behavior: egui::PopupCloseBehavior,
    add: impl FnOnce(&mut Ui),
) -> Response {
    dropdown_menu_width(ui, id, current, None, true, close_behavior, add)
}

fn dropdown_menu_width(
    ui: &mut Ui,
    id: impl egui::AsIdSalt,
    current: &str,
    leading_icon: Option<&str>,
    compact: bool,
    close_behavior: egui::PopupCloseBehavior,
    add: impl FnOnce(&mut Ui),
) -> Response {
    super::settings_search::note_current(ui, current);
    // Only a search probe may skip the real control. A dialog's first frame is not visible yet,
    // and a stand-in there makes the next frame too short to show OK.
    if super::settings_search::querying(ui)
        && (!ui.is_visible() || (super::settings_search::suppress_chrome(ui) && !super::settings_search::texts_hit(ui, &[current])))
    {
        return super::settings_search::hidden_response(ui);
    }
    let t = Tokens::get();
    let width = if compact {
        ui.painter().layout_no_wrap(current.to_owned(), egui::FontId::proportional(t.font_label), t.form_ink).size().x + t.space_24 + t.space_8
    } else {
        dimension(ui.available_width())
    };
    let selected_text = if leading_icon.is_some() { egui::WidgetText::from(leading_icon_text(current)) } else { current.into() };
    let widget = ui.make_persistent_id(egui::IdSalt::new(&id));
    let combo = egui::ComboBox::from_id_salt(id)
        .width(width)
        .height(Tokens::get().space_24 * 14.0)
        .selected_text(selected_text)
        .icon(dropdown_arrow)
        .close_behavior(close_behavior);
    let popup = super::container::show_combo(ui, widget, combo, add);
    let response = popup.response;
    // The native popup closes on Escape; keep the same key from reaching the enclosing window.
    // Only this dropdown's shown popup owns the key, and its trigger regains keyboard focus.
    if popup.inner.is_some() && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        response.request_focus();
    }
    if let Some(icon) = leading_icon {
        paint_dropdown_icon(ui, response.rect, icon);
    }
    if response.has_focus() && ui.visuals().widgets.active.bg_stroke == ui.visuals().widgets.inactive.bg_stroke {
        ui.painter().rect_stroke(response.rect, t.control_radius, ui.visuals().selection.stroke, egui::StrokeKind::Inside);
    }
    publish(ui, &response, egui::Role::ComboBox);
    // Kit chrome publishes the row label after egui's selected-text metadata.
    // Keep that label when present, and the visible action/value for a bare
    // dropdown, without losing its full current value in the final announcement.
    response.widget_info(|| {
        let row_label = label(ui);
        let name = if row_label.trim().is_empty() { current } else { solidcraft_ui_text::tr_label(row_label) };
        let mut info = egui::WidgetInfo::labeled(egui::Role::ComboBox, ui.is_enabled(), name);
        info.current_text_value = Some(current.to_owned());
        info
    });
    response
}

/// Selection target state; filled targets retain their reserved trailing space.
pub struct Selection {
    pub active: bool,
    pub filled: bool,
}

/// Three looks: the active input in accent, a filled one in a quiet neutral tint, an empty one plain.
/// Tab reaches it, and the focus ring goes around any of the three. Enter or Space clicks it and
/// leaves it the keyboard; a pointer click does not, as on the icon buttons.
pub fn selection_field(ui: &mut Ui, text: &str, options: Selection) -> Response {
    let Selection { active, filled } = options;
    let t = Tokens::get();
    let sense = if crate::value_focus::tab_passes_pick_fields(ui.ctx()) { egui::Sense::CLICK } else { egui::Sense::click() };
    let (rect, response) = ui.allocate_exact_size(vec2(dimension(ui.available_width()), row_height()), sense);
    crate::value_focus::note_pick_field(&response);
    if response.clicked_by(egui::PointerButton::Primary) {
        response.surrender_focus();
    }
    // A separate action fill lets two-colour palettes reserve the focus accent for inverted ink.
    let inverted = t.form_primary_fill != t.form_primary;
    if active && !filled && !inverted {
        ui.painter().rect_filled(rect, t.control_radius, t.selected_bg);
    }
    let (fill, border) = match (active, filled) {
        (true, _) if inverted => (t.selected_bg, t.form_primary),
        (false, _) if inverted => (t.control_fill, t.control_border),
        (true, true) => (t.selected_bg, t.form_primary),
        (true, false) => (t.control_fill, t.form_primary),
        (false, true) => (t.control_fill.lerp_to_gamma(t.form_ink, 0.06), t.control_border.lerp_to_gamma(t.form_ink, 0.35)),
        (false, false) => (t.control_fill, t.control_border),
    };
    ui.painter().rect(
        if active && !filled && !inverted { rect.shrink(t.space_2) } else { rect },
        t.control_radius,
        fill,
        match (active, filled) {
            (true, _) => egui::Stroke::new(1.0, border),
            // A theme's control border can fix its own colour; a filled field keeps its tint.
            (false, true) => egui::Stroke::new(t.control_border_stroke(border).width, border),
            (false, false) => t.control_border_stroke(border),
        },
        egui::StrokeKind::Inside,
    );
    let end = if filled { t.space_24 } else { t.space_8 };
    let text_rect = egui::Rect::from_min_max(
        rect.min + vec2(t.form_inset.min(rect.width()), 0.0),
        egui::pos2((rect.right() - end).max(rect.left() + t.form_inset.min(rect.width())), rect.bottom()),
    );
    paint_text(
        ui,
        text_rect,
        text,
        crate::type_face::medium(t.font_label),
        match (active, filled) {
            (true, _) if inverted => t.selected_ink,
            (true, true) => t.selected_ink,
            (false, true) => t.form_ink,
            _ => t.form_dim,
        },
        false,
    );
    if response.has_focus() {
        crate::app_bar::paint_focus(ui.painter(), rect, t.control_radius);
    }
    publish(ui, &response, egui::Role::Button);
    solidcraft_ui_registry::publish_rect(&format!("dialog:field:{}", label(ui)), rect);
    solidcraft_ui_registry::publish_count(&format!("dialog:selection:{}:filled", label(ui)), f64::from(filled));
    solidcraft_ui_registry::publish_count(&format!("dialog:selection:{}:active", label(ui)), f64::from(active));
    response
}

/// Paired values with compact captions and optional independent scenario/accessibility names.
pub fn value_pair(ui: &mut Ui, label: &str, values: [&mut String; 2], axes: [&str; 2], names: Option<[&str; 2]>) -> bool {
    paired_fields(ui, label, values, axes, names.unwrap_or(axes), |ui, value, _| field(ui, value))
}

/// Keep a pair on one aligned row when both editors have room. A compact form keeps
/// the group caption and gives each named endpoint its own labelled row.
pub fn text_pair(ui: &mut Ui, label: &str, values: [&mut String; 2], captions: [&str; 2], names: [&str; 2], hints: [&str; 2]) -> bool {
    let t = Tokens::get();
    let width = dimension(ui.available_width());
    let control_width = width - label_column(ui, label, width) - label_gap(ui, width);
    // The enclosing field owns the pair. Display names may change when a preceding item is removed.
    let ids = [0, 1].map(|index| ui.make_persistent_id(("text_pair", index)));
    let editor = |ui: &mut Ui, value: &mut String, index: usize| {
        editor_with(ui, value, hints[index], false, 0.0, |ui, edit| {
            ui.add_sized(vec2(dimension(ui.available_width()), row_height()), edit.id(ids[index]))
        })
        .0
    };
    let endpoint_width = t.control_height + t.space_24;
    if control_width >= 2.0 * endpoint_width + t.space_8 {
        return paired_fields(ui, label, values, ["", ""], names, editor);
    }
    super::section_heading(ui, label);
    let mut enter = false;
    for (index, value) in values.into_iter().enumerate() {
        enter |= super::row(ui, captions[index], |ui| super::layout::named_control(ui, names[index], |ui| editor(ui, value, index)));
    }
    enter
}

fn paired_fields(
    ui: &mut Ui,
    label: &str,
    values: [&mut String; 2],
    axes: [&str; 2],
    names: [&str; 2],
    mut show: impl FnMut(&mut Ui, &mut String, usize) -> bool,
) -> bool {
    let t = Tokens::get();
    super::row(ui, label, |ui| {
        // A word before one value only ("to") takes its room from both, so the editors stay alike.
        let captions = if axes[0].is_empty() == axes[1].is_empty() {
            [0.0; 2]
        } else {
            axes.map(|axis| match axis {
                "" => 0.0,
                _ => ui.painter().layout_no_wrap(axis.to_owned(), egui::FontId::proportional(t.font_label), t.dialog_label).size().x + t.space_8,
            })
        };
        let width = ((dimension(ui.available_width()) - t.space_8 - captions[0] - captions[1]) / 2.0).max(0.0);
        let mut enter = false;
        ui.spacing_mut().item_spacing.x = t.space_8;
        for (index, ((axis, value), name)) in axes.into_iter().zip(values).zip(names).enumerate() {
            let width = width + captions[index];
            ui.allocate_ui_with_layout(vec2(width, row_height()), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_clip_rect(ui.clip_rect().intersect(ui.max_rect()));
                if !axis.is_empty() {
                    ui.label(RichText::new(axis).size(t.font_label).color(t.dialog_label));
                }
                enter |= super::layout::named_control(ui, name, |ui| show(ui, value, index));
            });
        }
        enter
    })
}

/// Paired fields that retain authored out-of-range values until an explicit edit.
/// Uses the same row geometry; typing and dragging still respect the current bounds.
pub fn number_pair_preserving<T: egui::emath::Numeric>(
    ui: &mut Ui,
    label: &str,
    values: [&mut T; 2],
    range: std::ops::RangeInclusive<T>,
    speed: f64,
    suffix: &str,
) -> [Response; 2] {
    let t = Tokens::get();
    super::row(ui, label, |ui| {
        let width = ((dimension(ui.available_width()) - t.space_8) / 2.0).max(0.0);
        ui.spacing_mut().item_spacing.x = t.space_8;
        values.map(|value| {
            ui.allocate_ui_with_layout(vec2(width, row_height()), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_clip_rect(ui.clip_rect().intersect(ui.max_rect()));
                number_field_preserving(ui, value, range.clone(), speed, suffix)
            })
            .inner
        })
    })
}

/// Variable-radius location editor. Tokens: scope's control and typography tokens.
/// Retains the established 0.01 step, fractional range and locale parser.
/// Locale-aware variable-radius position editor. Tokens: `scope control/font tokens`.
pub fn fraction_field(ui: &mut Ui, value: &mut f64) -> Response {
    let step_changed = super::step_f64(ui, value, Some(0.01..=0.99), 0.01);
    let mut response = super::add_plain_number(ui, egui::DragValue::new(value).speed(0.01).range(0.01..=0.99).fixed_decimals(2), parse_number);
    if step_changed {
        response.mark_changed();
    }
    solidcraft_ui_registry::publish_target(&format!("dialog:fraction:{}", label(ui)), response.rect);
    response
}

#[cfg(test)]
#[path = "fields_tests.rs"]
mod tests;

/// Stable-ID inline editor for tables. Completion is owned by the caller so Enter can commit
/// a cell without submitting its panel. Tokens: control_height/fill, form_inset, font_label, text/error.
pub fn cell_editor(ui: &mut Ui, id: egui::Id, value: &mut String, hint: &str, invalid: bool) -> Response {
    bounded_cell_editor(ui, id, value, hint, invalid, usize::MAX)
}

/// Stable-ID cell/name editor with a caller-supplied character cap. Tokens: cell_editor tokens.
pub fn bounded_cell_editor(ui: &mut Ui, id: egui::Id, value: &mut String, hint: &str, invalid: bool, limit: usize) -> Response {
    cell_editor_frame(ui, id, value, hint, invalid, limit, EditorSurface::Form, 0.0)
}

enum EditorSurface {
    Form,
    Frameless,
    Shell,
}

// A refused grid edit shares the editor's border, rather than adding an outer outline.
pub(super) const CELL_INVALID: &str = "sc_cell_invalid";

fn cell_invalid(ui: &Ui) -> bool {
    ui.stack().iter().any(|node| node.tags().contains(CELL_INVALID))
}

fn paint_cell_border(ui: &Ui, response: &Response, rect: egui::Rect, invalid: bool) {
    let t = Tokens::get();
    let stroke = if invalid {
        egui::Stroke::new(1.0, t.form_error)
    } else if response.has_focus() {
        egui::Stroke::new(1.5, solidcraft_theme::TabAccent::number_focus_color(ui))
    } else {
        egui::Stroke::new(1.0, if response.hovered() { t.control_border.lerp_to_gamma(t.form_dim, 0.35) } else { t.control_border })
    };
    ui.painter().rect_stroke(rect, t.control_radius, stroke, egui::StrokeKind::Inside);
}

/// Draw a table editor with the requested surface and space reserved for an in-field control.
fn cell_editor_frame(
    ui: &mut Ui,
    id: egui::Id,
    value: &mut String,
    hint: &str,
    invalid: bool,
    limit: usize,
    surface: EditorSurface,
    reserve: f32,
) -> Response {
    let mut t = Tokens::get();
    let height = super::table::cell_control_height(ui);
    let cell_inset = super::table::cell_inset(ui);
    let invalid = invalid || cell_invalid(ui);
    let cell_frame = matches!(surface, EditorSurface::Form);
    let frame = !matches!(surface, EditorSurface::Frameless);
    if matches!(surface, EditorSurface::Shell) {
        t.control_fill = t.field;
        t.form_ink = t.text;
    }
    let editor = text_input(egui::TextEdit::singleline(value))
        .min_size(vec2(0.0, height))
        .char_limit(limit)
        .id(id)
        .hint_text(solidcraft_ui_text::tr_label(hint))
        .font(if frame { egui::FontId::monospace(t.font_label) } else { egui::FontId::proportional(t.font_label) })
        .background_color(if invalid { t.form_error_fill } else { t.input_fill() })
        .text_color(if invalid { t.error_ink() } else { t.form_ink })
        .clip_text(true);
    let editor = if reserve > 0.0 {
        let inset = cell_inset.round() as i8;
        editor.margin(egui::Margin { left: inset, right: inset.saturating_add(reserve.round() as i8), top: 0, bottom: 0 })
    } else {
        editor.margin(vec2(cell_inset, 0.0))
    };
    // Own the table border completely: egui's frame, accent overlay and bevel must not
    // compete for the same corners. Keep the reserved in-field control's text margin.
    let editor = if cell_frame {
        let inset = cell_inset.round() as i8;
        editor.frame(
            egui::Frame::NONE
                .inner_margin(egui::Margin { left: inset, right: inset.saturating_add(reserve.round() as i8), top: 0, bottom: 0 })
                .fill(if invalid { t.form_error_fill } else { t.input_fill() })
                .corner_radius(t.control_radius),
        )
    } else if invalid {
        editor.frame(
            egui::Frame::NONE
                .inner_margin(egui::Margin::symmetric(cell_inset as i8, 0))
                .fill(t.form_error_fill)
                .stroke(egui::Stroke::new(1.0, t.form_error))
                .corner_radius(t.control_radius),
        )
    } else if frame {
        editor
    } else {
        editor.frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(t.space_8 as i8, 0)))
    };
    let mut response = ui.add_sized(vec2(dimension(ui.available_width()), height), editor);
    super::keyboard_focus::note_selects_on_arrival(ui.ctx(), response.id);
    super::text_menu::menu(ui, &mut response, value, super::text_menu::Field::LINE.limited(limit));
    if frame {
        publish(ui, &response, egui::Role::TextInput);
    } else {
        super::layout::publish_geometry(ui, &response);
    }
    response.widget_info(|| {
        let mut info = egui::WidgetInfo::labeled(egui::Role::TextInput, ui.is_enabled(), solidcraft_ui_text::tr_label(label(ui)));
        info.current_text_value = Some(value.clone());
        info
    });
    if cell_frame {
        paint_cell_border(ui, &response, response.rect, invalid);
    } else {
        solidcraft_theme::TabAccent::number_focus(ui, &response);
        t.input_bevel(ui, &response);
    }
    response
}

/// Where the larger cell editor drawn open in this pass is kept: its id and the frame.
fn larger_cell_editor_id() -> egui::Id {
    egui::Id::unique("sc_larger_cell_editor")
}

/// Record that the larger editor of the cell `id` is open in this pass.
fn note_larger_cell_editor(ctx: &egui::Context, id: egui::Id) {
    // Read the frame first: the context is locked while its data is written.
    let frame = ctx.cumulative_frame_nr();
    ctx.data_mut(|d| d.insert_temp(larger_cell_editor_id(), (id, frame)));
}

/// Close the larger editor a cell had open in the last pass ([`wide_cell_editor`] or
/// [`expandable_cell_editor`]) and keep the typing in its cell, which stays in edit with the
/// focus. Returns whether one was open. For an Escape that a window routes before it draws its
/// cells (#28413): egui has taken the focus from the editor by then, so it is handed back.
pub fn close_larger_cell_editor(ctx: &egui::Context) -> bool {
    let Some((id, frame)) = ctx.data(|d| d.get_temp::<(egui::Id, u64)>(larger_cell_editor_id())) else { return false };
    ctx.data_mut(|d| d.remove::<(egui::Id, u64)>(larger_cell_editor_id()));
    if frame.saturating_add(1) < ctx.cumulative_frame_nr() || !ctx.memory(|m| m.has_focus(id) || m.had_focus_last_frame(id)) {
        return false;
    }
    let now = ctx.cumulative_frame_nr();
    ctx.data_mut(|d| {
        d.insert_temp(id.with("expanded"), false);
        d.insert_temp(id.with("compact"), now);
    });
    ctx.memory_mut(|m| {
        m.move_focus(egui::FocusDirection::None);
        m.request_focus(id);
    });
    true
}

/// Table cell editor that opens wide while it has the focus and its text no longer fits
/// (#9358): over the cells to its right up to `right`, wrapping onto as many lines as the text
/// needs, with `note` (the live value, or an error when its flag is set) under it. Otherwise,
/// when there is no room to its right, and once [`close_larger_cell_editor`] closed it (until
/// that edit of the cell ends), it is [`cell_editor`]. Enter does not break the
/// line: the caller commits on it as for the cell. Tokens: cell_editor tokens, popup frame.
pub fn wide_cell_editor(ui: &mut Ui, id: egui::Id, value: &mut String, hint: &str, invalid: bool, right: f32, note: (&str, bool)) -> Response {
    let t = Tokens::get();
    let height = super::table::cell_control_height(ui);
    let inset = super::table::cell_inset(ui);
    let invalid = invalid || cell_invalid(ui);
    let cell = egui::Rect::from_min_size(ui.cursor().min, vec2(dimension(ui.available_width()), height));
    let focused = ui.memory(|m| m.has_focus(id) || m.had_focus_last_frame(id));
    let font = egui::FontId::monospace(t.font_label);
    let text_width = ui.fonts_mut(|f| f.layout_no_wrap(value.clone(), font.clone(), t.form_ink)).size().x;
    let fits = text_width + 2.0 * inset <= cell.width();
    // Closed by `close_larger_cell_editor`, it stays in its cell for the rest of that edit only:
    // the mark is the frame it was last drawn compact in, and it holds while the editor is
    // drawn in every frame and keeps the focus. The cell's next edit opens wide again.
    let compact_id = id.with("compact");
    let now = ui.ctx().cumulative_frame_nr();
    let marked = ui.data(|d| d.get_temp::<u64>(compact_id));
    let kept_focus = ui.memory(|m| m.had_focus_last_frame(id));
    let compact = focused && marked.is_some_and(|at| at == now || (at.saturating_add(1) >= now && kept_focus));
    if compact {
        ui.data_mut(|d| d.insert_temp(compact_id, now));
    } else if marked.is_some() {
        ui.data_mut(|d| d.remove::<u64>(compact_id));
    }
    if !focused || fits || compact || right <= cell.right() || !ui.is_rect_visible(cell) {
        return cell_editor(ui, id, value, hint, invalid);
    }
    note_larger_cell_editor(ui.ctx(), id);
    // The cell keeps its place in the row; the editor itself floats over it.
    let (rect, _) = ui.allocate_exact_size(cell.size(), egui::Sense::hover());
    ui.painter().rect_filled(rect, t.control_radius, if invalid { t.form_error_fill } else { t.input_fill() });
    let width = right - rect.left();
    let (ctx, enabled) = (ui.ctx().clone(), ui.is_enabled());
    let focus_color = solidcraft_theme::TabAccent::number_focus_color(ui);
    let area = Container::new(&ctx, Surface::Popup).area(id.with("wide")).fixed_pos(rect.min).constrain(true).order(egui::Order::Foreground);
    // An imported theme's fill may be translucent. The editor lies over other cells, so it is
    // painted as that fill looks on the dialog body, which its error text is chosen for.
    let popup_background = solidcraft_theme::composite(t.control_fill, t.dialog_body.to_opaque());
    let shown = area.show(&ctx, |ui| {
        ui.visuals_mut().selection.stroke.color = focus_color;
        let frame = Container::popup_frame(ui.style())
            .fill(popup_background)
            .stroke(egui::Stroke::NONE)
            .corner_radius(t.control_radius)
            .inner_margin(0.0)
            .show(ui, |ui| {
                ui.set_width(width);
                let editor = text_input(egui::TextEdit::multiline(value))
                    .min_size(vec2(0.0, height))
                    .id(id)
                    .return_key(None)
                    .desired_rows(1)
                    .desired_width(width)
                    .hint_text(solidcraft_ui_text::tr_label(hint))
                    .font(font)
                    .frame(
                        egui::Frame::NONE
                            .inner_margin(egui::Margin::symmetric(inset as i8, 0))
                            .fill(if invalid { t.form_error_fill } else { t.input_fill() })
                            .corner_radius(t.control_radius),
                    )
                    .background_color(if invalid { t.form_error_fill } else { t.input_fill() })
                    .text_color(if invalid { t.error_ink_over(popup_background) } else { t.form_ink });
                let mut response = ui.add(editor);
                // The area's first frame is a sizing pass that disables its widgets, and egui
                // takes the focus from a disabled one: hand it straight back.
                if ui.is_sizing_pass() {
                    response.request_focus();
                }
                // It wraps but stays one line: Enter (or Shift+Enter, which moves up a row) ends the
                // edit as in a single-line field.
                // Raw events, as the table reads them: an accepted completion has already taken its Enter.
                let enter = ui.input(|i| {
                    i.raw.events.iter().any(|e| {
                        matches!(e, egui::Event::Key { key: egui::Key::Enter, pressed: true, repeat: false, modifiers, .. }
                            if *modifiers == egui::Modifiers::NONE || modifiers.shift_only())
                    })
                });
                if response.has_focus() && enter {
                    response.surrender_focus();
                }
                super::text_menu::menu(ui, &mut response, value, super::text_menu::Field::LINE);
                publish(ui, &response, egui::Role::TextInput);
                let (text, error) = note;
                if !text.is_empty() {
                    let ink = if error { t.error_report_ink_over(popup_background) } else { t.form_dim };
                    ui.add_space(t.space_2);
                    ui.horizontal(|ui| {
                        ui.add_space(inset);
                        ui.add(egui::Label::new(RichText::new(text).size(t.font_small).color(ink)).wrap());
                    });
                    ui.add_space(t.space_2);
                }
                response
            });
        paint_cell_border(ui, &frame.inner, frame.response.rect, invalid);
        frame.inner
    });
    let response = shown.inner;
    response.widget_info(|| {
        let mut info = egui::WidgetInfo::labeled(egui::Role::TextInput, enabled, solidcraft_ui_text::tr_label(hint));
        info.current_text_value = Some(value.clone());
        info
    });
    response
}

/// Keep wrapped editing visually multiline while storing every pasted line ending as one space.
struct SingleLineBuffer<'a>(&'a mut String);

impl egui::TextBuffer for SingleLineBuffer<'_> {
    fn type_id(&self) -> std::any::TypeId {
        std::any::TypeId::of::<SingleLineBuffer<'static>>()
    }

    fn is_mutable(&self) -> bool {
        true
    }

    fn as_str(&self) -> &str {
        self.0.as_str()
    }

    fn insert_text(&mut self, text: &str, at: egui::text::CharIndex) -> usize {
        self.0.insert_text(&text.replace("\r\n", " ").replace(['\r', '\n'], " "), at)
    }

    fn delete_char_range(&mut self, range: std::ops::Range<egui::text::CharIndex>) {
        self.0.delete_char_range(range);
    }
}

/// A grid cell's text and expand control before its editor opens. The button's response
/// lets the grid start its normal edit while the host requests the expanded view.
/// Tokens: cell_editor, form_close_size, font_label.
pub fn expandable_cell_preview(ui: &mut Ui, id: egui::Id, value: &str, handle: &str) -> Response {
    let t = Tokens::get();
    let height = super::table::cell_control_height(ui);
    let inset = super::table::cell_inset(ui);
    let (rect, response) = ui.allocate_exact_size(vec2(dimension(ui.available_width()), height), egui::Sense::hover());
    ui.painter().rect_filled(rect, t.control_radius, t.input_fill());
    let text = egui::Rect::from_min_max(rect.min, egui::pos2((rect.right() - t.form_close_size).max(rect.left()), rect.bottom()));
    paint_text(ui, text.shrink2(vec2(inset, 0.0)), value, egui::FontId::monospace(t.font_label), t.form_ink, false);
    solidcraft_ui_registry::publish_target(handle, rect);
    response.union(expand_cell_button(ui, id, rect, handle, false))
}

fn expand_cell_button(ui: &mut Ui, id: egui::Id, rect: egui::Rect, handle: &str, open: bool) -> Response {
    let t = Tokens::get();
    let button_rect =
        egui::Rect::from_center_size(egui::pos2(rect.right() - t.form_close_size / 2.0, rect.center().y), vec2(t.form_close_size, t.form_close_size));
    let button = ui
        .scope_builder(egui::UiBuilder::new().id_salt(id.with("expand_button")).max_rect(button_rect), |ui| {
            ui.set_clip_rect(ui.clip_rect().intersect(rect.shrink(t.control_border_stroke(t.control_border).width.max(1.0))));
            super::compact_button(ui, "…", solidcraft_ui_text::tr_by_id("ui.expand_text_editor"), true, open)
        })
        .inner;
    button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), solidcraft_ui_text::tr_by_id("ui.expand_text_editor")));
    solidcraft_ui_registry::publish_target(&format!("{handle}:expand"), button.rect);
    button
}

/// A compact single-line cell with an explicit, wrapped 30-character/five-row editor.
/// The returned editor response retains the caller's change and focus-loss commit handling.
/// Its rectangle includes the overlay frame and scrollbar while expanded.
/// Tokens: cell_editor, form_close_size, popup frame and font_label.
pub fn expandable_cell_editor(ui: &mut Ui, id: egui::Id, value: &mut String, hint: &str, handle: &str) -> Response {
    let t = Tokens::get();
    let height = super::table::cell_control_height(ui);
    let inset = super::table::cell_inset(ui);
    let open_id = id.with("expanded");
    let focused = ui.memory(|m| m.has_focus(id) || m.had_focus_last_frame(id));
    let mut open = focused && ui.data(|d| d.get_temp::<bool>(open_id).unwrap_or(false));
    let width = dimension(ui.available_width());
    let anchor = egui::Rect::from_min_size(ui.cursor().min, vec2(width, height));
    // A pass being thrown away (a form's label column grew, #32529) shows nothing, so nothing
    // in it is visible: that is no scroll out of view, and the editor stays open for the rerun.
    let discarding = ui.ctx().will_discard();
    if open && !discarding && !ui.is_rect_visible(anchor) {
        ui.memory_mut(|m| m.surrender_focus(id));
        open = false;
    }
    let mut response = if open {
        let (rect, response) = ui.allocate_exact_size(anchor.size(), egui::Sense::hover());
        ui.painter().rect_filled(rect, t.control_radius, t.input_fill());
        let text = egui::Rect::from_min_max(rect.min, egui::pos2((rect.right() - t.form_close_size).max(rect.left()), rect.bottom()));
        paint_text(ui, text.shrink2(vec2(inset, 0.0)), value, egui::FontId::monospace(t.font_label), t.form_ink, false);
        response
    } else {
        cell_editor_frame(ui, id, value, hint, false, usize::MAX, EditorSurface::Form, t.form_close_size)
    };
    let button = expand_cell_button(ui, id, response.rect, handle, open);
    // Focus leaves a field on pointer press, before the button reports a released click.
    let opening = (button.clicked() || button.is_pointer_button_down_on()) && !open;
    open |= opening;
    // Keep this frame's inline TextEdit in its layer. Opening the popup on the next frame
    // avoids registering that same editor id in both Middle and Foreground in one frame.
    if opening {
        response.request_focus();
        ui.ctx().request_repaint();
    }
    if open && !opening && ui.is_rect_visible(response.rect) {
        let font = egui::FontId::monospace(t.font_label);
        let text_width = ui.fonts_mut(|f| f.layout_no_wrap("M".repeat(30), font.clone(), t.form_ink)).size().x;
        let width = (text_width + 2.0 * t.form_inset).max(width);
        let height = (ui.fonts_mut(|f| f.row_height(&font)) + ui.spacing().extra_text_line_spacing) * 5.0 + t.space_8;
        let ctx = ui.ctx().clone();
        note_larger_cell_editor(&ctx, id);
        let shown = Container::new(&ctx, Surface::Popup)
            .area(id.with("expanded_popup"))
            .fixed_pos(response.rect.min)
            .constrain(true)
            .order(egui::Order::Foreground)
            .show(&ctx, |ui| {
                Container::popup_frame(ui.style())
                    .fill(t.control_fill)
                    .show(ui, |ui| {
                        ui.set_width(width);
                        egui::ScrollArea::vertical()
                            .max_height(height.min(ctx.content_rect().height() - t.space_24))
                            .show(ui, |ui| {
                                let mut buffer = SingleLineBuffer(value);
                                let mut response = ui.add(
                                    text_input(egui::TextEdit::multiline(&mut buffer))
                                        .id(id)
                                        .font(font)
                                        .hint_text(solidcraft_ui_text::tr_label(hint))
                                        .align(egui::Align2::LEFT_TOP)
                                        .desired_width(width)
                                        .desired_rows(5)
                                        .return_key(None)
                                        .lock_focus(false)
                                        .text_color(t.form_ink)
                                        .background_color(t.input_fill()),
                                );
                                if opening || button.clicked() || ui.is_sizing_pass() {
                                    response.request_focus();
                                }
                                let menu_was_open = crate::Menu::response_is_open(&response);
                                super::text_menu::menu(ui, &mut response, value, super::text_menu::Field::LINE);
                                let enter = ui.input(|i| i.raw.events.iter().any(|event| matches!(event,
                                    egui::Event::Key { key: egui::Key::Enter, pressed: true, repeat: false, modifiers, .. } if *modifiers == egui::Modifiers::NONE
                                )));
                                if response.has_focus() && enter && !menu_was_open {
                                    response.surrender_focus();
                                }
                                publish(ui, &response, egui::Role::TextInput);
                                response
                            })
                            .inner
                    })
                    .inner
            });
        response = shown.inner.with_new_rect(shown.response.rect);
        if egui::Popup::is_id_open(&ctx, egui::Popup::default_response_id(&response))
            || crate::Menu::response_is_open(&response)
            || (response.lost_focus() && shown.response.contains_pointer() && ui.input(|i| i.pointer.any_down()))
        {
            response.request_focus();
        }
        solidcraft_ui_registry::publish_target(&format!("{handle}:popup"), response.rect.intersect(shown.response.rect));
        open = opening || ctx.memory(|m| m.has_focus(id));
    } else if !(open && discarding) {
        open = opening;
    }
    ui.data_mut(|d| d.insert_temp(open_id, open));
    response.widget_info(|| {
        let mut info = egui::WidgetInfo::labeled(egui::Role::TextInput, ui.is_enabled(), solidcraft_ui_text::tr_label(hint));
        info.current_text_value = Some(value.clone());
        info
    });
    solidcraft_ui_registry::publish_target(handle, response.rect);
    response
}

/// Search input with native accessibility and a stable caller ID. Tokens: cell_editor tokens.
pub fn search_field(ui: &mut Ui, id: egui::Id, value: &mut String, hint: &str) -> Response {
    let t = Tokens::get();
    let catalog = super::layout::in_catalog(ui);
    let height = if catalog { t.space_16 + t.space_2 } else { t.control_height };
    let limit = if catalog { 128 } else { usize::MAX };
    let editor = text_input(egui::TextEdit::singleline(value))
        .id(id)
        .char_limit(limit)
        .hint_text(hint)
        .min_size(vec2(0.0, height))
        .margin(egui::Margin { left: t.space_24 as i8, right: t.space_8 as i8, top: 0, bottom: 0 })
        .font(egui::FontId::proportional(t.font_small))
        .background_color(t.input_fill())
        .clip_text(true)
        .text_color(t.form_ink);
    let mut response = ui.add_sized(vec2(dimension(ui.available_width()), height), editor);
    super::text_menu::menu(ui, &mut response, value, super::text_menu::Field::LINE.limited(limit));
    let icon = egui::Rect::from_center_size(egui::pos2(response.rect.left() + t.space_12, response.rect.center().y), vec2(t.space_12, t.space_12));
    crate::icons::paint_ink(ui.painter(), icon, "zoom", t.form_dim);
    super::layout::publish_geometry(ui, &response);
    response.widget_info(|| {
        let mut info = egui::WidgetInfo::labeled(egui::Role::TextInput, ui.is_enabled(), hint);
        info.current_text_value = Some(value.clone());
        info
    });
    if response.has_focus() {
        super::settings_search::note_key_sink(ui.ctx());
    }
    solidcraft_theme::TabAccent::number_focus(ui, &response);
    t.input_bevel(ui, &response);
    response
}

/// Search on application chrome uses the shell palette, including custom themes.
pub fn shell_search_field(ui: &mut Ui, id: egui::Id, value: &mut String, hint: &str) -> Response {
    let t = Tokens::get();
    ui.scope(|ui| {
        let visuals = ui.visuals_mut();
        visuals.weak_text_color = Some(t.text_dim);
        visuals.selection.bg_fill = t.accent_soft;
        visuals.selection.stroke = egui::Stroke::new(1.0, t.accent);
        for state in [&mut visuals.widgets.inactive, &mut visuals.widgets.hovered, &mut visuals.widgets.active] {
            state.bg_stroke = egui::Stroke::new(1.0, t.border);
        }
        cell_editor_frame(ui, id, value, hint, false, usize::MAX, EditorSurface::Shell, 0.0)
    })
    .inner
}

/// Compact icon action opening the shared searchable menu.
pub fn searchable_icon_dropdown(ui: &mut Ui, icon: &'static str, label: &str, filter: &mut String, options: &[SearchOption<'_>]) -> Option<String> {
    searchable_dropdown_with(
        ui,
        "icon_search_menu",
        label,
        filter,
        options,
        SearchMenu { custom: None, pending: None, icon: Some(icon), fit_contents: false, keyboard_selection: false, painter: None },
    )
}

/// The filter at the top of a long menu: a search glyph, a frameless editor and a rule under
/// them, so it reads as the menu's search box and not as one more entry. Tokens: `space_8/16,
/// font_label, form_dim, form_ink, dialog_rule`.
pub fn menu_filter(ui: &mut Ui, id: egui::Id, value: &mut String, hint: &str) -> Response {
    let t = Tokens::get();
    let (rect, _) = ui.allocate_exact_size(vec2(dimension(ui.available_width()), row_height()), egui::Sense::hover());
    let glyph = egui::Rect::from_center_size(egui::pos2(rect.left() + t.space_8 + t.space_16 / 2.0, rect.center().y), vec2(t.space_16, t.space_16));
    crate::icons::paint_ink(ui.painter(), glyph, "zoom", t.form_dim);
    let field = egui::Rect::from_min_max(egui::pos2((glyph.right() + t.space_8).min(rect.right()), rect.top()), rect.max);
    let hint_text = solidcraft_ui_text::tr_label(hint);
    let response = ui
        .scope_builder(egui::UiBuilder::new().max_rect(field).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
            ui.set_clip_rect(ui.clip_rect().intersect(field));
            ui.add_sized(
                field.size(),
                text_input(egui::TextEdit::singleline(value))
                    .id(id)
                    .char_limit(256)
                    .hint_text(hint_text)
                    .font(egui::FontId::proportional(t.font_label))
                    .text_color(t.form_ink)
                    .frame(egui::Frame::NONE)
                    .clip_text(true),
            )
        })
        .inner;
    response.widget_info(|| {
        let mut info = egui::WidgetInfo::labeled(egui::Role::TextInput, ui.is_enabled(), hint_text);
        info.current_text_value = Some(value.clone());
        info
    });
    super::layout::publish_geometry(ui, &response);
    if ui.rect_contains_pointer(rect) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
    }
    super::Menu::separator(ui);
    response
}

/// Behaviour of the one kit slider. Appearance is always owned by `slider`.
/// Values/ranges stay in caller units; formatting never rounds saved values during drawing.
#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Slider {
    pub step: Option<f64>,
    #[serde(skip)]
    #[schemars(skip)]
    pub format: fn(f64) -> String,
    pub show_value: bool,
    pub integer: bool,
    /// A logarithmic range which clamps only on edits.
    pub logarithmic: bool,
    pub workspace_accent: bool,
    /// Blur's off endpoint uses a muted hollow thumb; positive values use solid accent.
    pub off_endpoint: bool,
}

/// Bounded read-only code box for diagnostic payloads. Native selection and copying
/// remain available; the caller's source cannot be edited. Uses shared form styling.
pub fn read_only_text(ui: &mut Ui, text: &str) -> Response {
    let mut source = text;
    egui::ScrollArea::vertical()
        .max_height(160.0)
        .show(ui, |ui| {
            let mut response = ui.add(egui::TextEdit::multiline(&mut source).code_editor().desired_width(ui.available_width()).desired_rows(8));
            super::text_menu::menu(ui, &mut response, &mut source, super::text_menu::Field::LINES);
            response
        })
        .inner
}

impl Default for Slider {
    fn default() -> Self {
        Self {
            step: None,
            format: |v| format!("{v:.2}"),
            show_value: true,
            integer: false,
            logarithmic: false,
            workspace_accent: false,
            off_endpoint: false,
        }
    }
}

/// The static display suffix a slider's formatter appends (such as `"×"`, `"pt"` or `"°"`), and
/// how many times the value the number before it is: 100 for a value shown in percent (`"100%"`
/// for `1.0`), else 1. `None` when the formatter has no suffix or scales the number otherwise.
fn format_suffix(format: fn(f64) -> String) -> Option<(f64, String)> {
    let split = |v: f64| -> Option<(f64, String)> {
        let s: String = format(v).chars().filter(|c| !c.is_whitespace()).map(|c| if c == '\u{2212}' { '-' } else { c }).collect();
        let num_end = s.find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+'))).unwrap_or(s.len());
        let num: f64 = s.get(..num_end)?.parse().ok()?;
        let suffix = s.get(num_end..)?.to_string();
        Some((num, suffix))
    };
    let (n1, s1) = split(1.0)?;
    let (n2, s2) = split(2.0)?;
    let shown_as = |scale: f64| (n1 - scale).abs() < 1e-6 && (n2 - 2.0 * scale).abs() < 1e-6;
    let scale = if shown_as(1.0) {
        1.0
    } else if s1 == "%" && shown_as(100.0) {
        100.0
    } else {
        return None;
    };
    (!s1.is_empty() && s1 == s2).then_some((scale, s1))
}

/// A number typed into a slider's value box, read as egui's own parser reads it: spaces are
/// ignored, "−" is a minus, and a display suffix (such as `"×"` or `"pt"`) is stripped. A value
/// shown in percent is typed in percent, with or without the `%`: `150` is 1.5.
fn typed_number(text: &str, suffix: Option<&(f64, String)>) -> Option<f64> {
    let text: String = text.chars().filter(|c| !c.is_whitespace()).map(|c| if c == '\u{2212}' { '-' } else { c }).collect();
    let trimmed = suffix.and_then(|(_, s)| text.strip_suffix(s.as_str())).unwrap_or(&text);
    let typed: f64 = trimmed.parse().ok()?;
    Some(typed / suffix.map_or(1.0, |(scale, _)| *scale))
}

/// Whether `event` changes the text of a focused editor.
fn edits_text(event: &egui::Event) -> bool {
    matches!(
        event,
        egui::Event::Text(_)
            | egui::Event::Paste(_)
            | egui::Event::Cut
            | egui::Event::Ime(egui::ImeEvent::Commit(_))
            | egui::Event::Key { key: egui::Key::Backspace | egui::Key::Delete, pressed: true, .. }
    )
}

/// The only slider element, including stepped preferences and editor-free timeline controls.
/// Native input, keyboard routing, enabled state and accessibility; one token-painted track/thumb.
/// Tokens: control_height, space_24/8/4/2, dialog_rule, control_fill, form_primary.
#[crate::plugin(T = f64)]
pub fn slider<T: egui::emath::Numeric>(ui: &mut Ui, value: &mut T, range: std::ops::RangeInclusive<T>, options: Slider) -> Response {
    let edits_only = options.off_endpoint || options.logarithmic;
    slider_with_clamping(ui, value, range, options, edits_only)
}

/// Keep saved values outside the slider's range or between its steps until the user edits them.
pub fn slider_preserving<T: egui::emath::Numeric>(ui: &mut Ui, value: &mut T, range: std::ops::RangeInclusive<T>, options: Slider) -> Response {
    slider_with_clamping(ui, value, range, options, true)
}

pub(crate) fn slider_with_clamping<T: egui::emath::Numeric>(
    ui: &mut Ui,
    value: &mut T,
    range: std::ops::RangeInclusive<T>,
    options: Slider,
    edits_only: bool,
) -> Response {
    if super::settings_search::suppress_chrome(ui) {
        return super::settings_search::hidden_response(ui);
    }
    // Own form styling even in callers such as the viewport menu which have no kit scope.
    super::scope(ui, |ui| {
        let t = Tokens::get();
        ui.style_mut().drag_value_text_style = egui::TextStyle::Monospace;
        let primary = if options.workspace_accent { solidcraft_theme::TabAccent::current(ui.ctx()).ink } else { t.form_primary };
        let limits = (range.start().to_f64(), range.end().to_f64());
        let reserved = if options.show_value {
            // Reserve the actual formatted editor, including suffixes and localized Instant.
            // Endpoints keep its width stable as a preference is dragged through its range.
            let font = egui::TextStyle::Monospace.resolve(ui.style());
            let text_width = [limits.0, limits.1, value.to_f64()]
                .into_iter()
                .map(|v| ui.painter().layout_no_wrap((options.format)(v), font.clone(), t.form_ink).size().x.ceil())
                .fold(0.0, f32::max);
            let editor_width = (text_width + ui.spacing().button_padding.x * 2.0).max(ui.spacing().interact_size.x);
            (editor_width + ui.spacing().item_spacing.x).max(t.space_24 * 2.0 + t.space_4)
        } else {
            t.space_4
        };
        ui.spacing_mut().slider_width = dimension(ui.available_width() - reserved);
        let mut widget = egui::Slider::new(value, range)
            .show_value(options.show_value)
            .handle_shape(egui::style::HandleShape::Circle)
            .trailing_fill(false)
            .logarithmic(options.logarithmic);
        if edits_only {
            widget = widget.clamping(egui::SliderClamping::Edits);
        }
        // The value box reads its text back when it loses the keyboard, and that text is the
        // value rounded for display: text nobody edited must not replace the value.
        let edited = ui.next_auto_id().with("sc_slider_edited");
        let shown = Rc::new(RefCell::new(String::new()));
        if options.show_value {
            let (current, ctx) = (Rc::clone(&shown), ui.ctx().clone());
            let suffix = format_suffix(options.format);
            // Match egui's effective step and integer mode: `Slider::new` enables integer
            // mode (`step = 1.0`) for integral `T`, `step_by` overrides that unless
            // `options.integer` later calls `widget.integer()` (which sets `step = 1.0`).
            let integer = options.integer || T::INTEGRAL;
            let step = if options.integer { Some(1.0) } else { options.step.or(T::INTEGRAL.then_some(1.0)) };
            widget = widget
                .custom_formatter(move |v, _| {
                    let text = (options.format)(v);
                    current.borrow_mut().clone_from(&text);
                    text
                })
                .custom_parser(move |text| {
                    // Text that matches what is shown counts only when keys made it so: one more
                    // edit of edited text, or several in this frame. Without one it is the shown
                    // text itself (also regenerated, as after an `f32` round trip).
                    if *shown.borrow() == text {
                        let keys = ctx.input(|i| i.events.iter().filter(|event| edits_text(event)).count());
                        let was_edited = ctx.data(|data| data.get_temp::<bool>(edited).unwrap_or(false));
                        if keys == 0 || (keys == 1 && !was_edited) {
                            return None;
                        }
                    }
                    ctx.data_mut(|data| data.insert_temp(edited, true));
                    let mut parsed = typed_number(text, suffix.as_ref())?;
                    // Quantize to the stored representation (clamping, step grid, integer and `T`)
                    // so `DragValue`'s `EditState::value` equals what `Slider::get_value` reads
                    // back on the next frame instead of clobbering typed text mid-edit on `f32`
                    // or stepped sliders (#28681).
                    let (lo, hi) = (limits.0.min(limits.1), limits.0.max(limits.1));
                    parsed = parsed.clamp(lo, hi);
                    if let Some(step) = step.filter(|s| s.is_finite() && *s > 0.0) {
                        let start = limits.0;
                        parsed = (start + ((parsed - start) / step).round() * step).clamp(lo, hi);
                    }
                    if integer {
                        parsed = parsed.round().clamp(lo, hi);
                    }
                    Some(T::from_f64(parsed).to_f64())
                });
        }
        if let Some(step) = options.step {
            // When a step grid is specified, disable egui's smart aim so pixel drags round
            // cleanly onto every step instead of skipping odd half-steps (#28681).
            widget = widget.step_by(step).smart_aim(false);
        }
        if options.integer {
            widget = widget.integer();
        }
        let layer = ui.layer_id();
        let paint_start = ui.ctx().graphics(|graphics| graphics.get(layer).map_or(egui::layers::ShapeIdx(0), |list| list.next_idx()));
        let response = ui.add(widget);
        if !response.has_focus() {
            ui.data_mut(|data| data.remove::<bool>(edited));
        }
        let slider = egui::Rect::from_min_size(response.rect.min, vec2(ui.spacing().slider_width, response.rect.height()));
        // egui 0.36.2 paints the rail, then the circular handle, then the value editor.
        // Suppress only a positively identified pair added by this widget. A backing
        // rectangle would flatten translucent/blurred parents. Unexpected painting
        // (including an invisible or clipped widget) keeps the native shapes intact.
        let native_thumb = ui.ctx().graphics_mut(|graphics| {
            let list = graphics.get_mut(layer)?;
            let paint_end = list.next_idx();
            if paint_end.0.saturating_sub(paint_start.0) < 2 {
                return None;
            }
            let handle_idx = egui::layers::ShapeIdx(paint_start.0 + 1);
            let rail_height = ui.spacing().slider_rail_height.max(0.0);
            let native_radius = slider.height() / 2.5;
            let native_range = slider.x_range().shrink(native_radius);
            let mut rail_matches = false;
            let mut thumb = None;
            // Indexed reads via mutate_shape are bounded and allocate nothing; do not
            // scan the layer's earlier parent/sibling paints looking for a match.
            list.mutate_shape(paint_start, |entry| {
                if let egui::Shape::Rect(rail) = &entry.shape {
                    let expected = egui::Rect::from_center_size(slider.center(), vec2(slider.width(), rail_height));
                    rail_matches = entry.clip_rect == ui.clip_rect()
                        && (rail.rect.min - expected.min).length_sq() < 0.0001
                        && (rail.rect.max - expected.max).length_sq() < 0.0001
                        && rail.stroke == egui::Stroke::NONE;
                }
            });
            list.mutate_shape(handle_idx, |entry| {
                if let egui::Shape::Circle(handle) = &entry.shape {
                    let matches = entry.clip_rect == ui.clip_rect()
                        && (handle.center.y - slider.center().y).abs() < 0.01
                        // egui's handle range reverses when the control is narrower
                        // than its diameter; either endpoint still belongs to it.
                        && handle.center.x >= native_range.min.min(native_range.max) - 0.01
                        && handle.center.x <= native_range.min.max(native_range.max) + 0.01
                        && (handle.radius - native_radius).abs() < 0.01;
                    thumb = matches.then_some(handle.center.x);
                }
            });
            if rail_matches && thumb.is_some() {
                list.mutate_shape(paint_start, |entry| entry.shape = egui::Shape::Noop);
                list.mutate_shape(handle_idx, |entry| entry.shape = egui::Shape::Noop);
            }
            thumb
        });
        if ui.ctx().memory(|memory| memory.focused()).is_some_and(|id| {
            ui.ctx().read_response(id).is_some_and(|focused| response.rect.contains(focused.rect.center()))
                || egui::TextEdit::load_state(ui.ctx(), id).is_some()
        }) {
            super::settings_search::note_key_sink(ui.ctx());
        }
        // Match egui's native input range (handle_radius = thickness / 2.5), so the
        // painted thumb stays under the pointer even at the two ends of the range.
        let input_radius = ui.text_style_height(&egui::TextStyle::Body).max(ui.spacing().interact_size.y) / 2.5;
        let track = egui::Rect::from_center_size(slider.center(), vec2((slider.width() - input_radius * 2.0).max(0.0), t.space_4));
        let fraction = if limits.1 != limits.0 { ((value.to_f64() - limits.0) / (limits.1 - limits.0)).clamp(0.0, 1.0) as f32 } else { 0.0 };
        let center_x = if options.logarithmic { native_thumb } else { Some(egui::lerp(track.x_range(), fraction)) };
        if let Some(x) = center_x {
            let center = egui::pos2(x, track.center().y);
            ui.painter().rect_filled(track, t.control_radius, t.dialog_rule);
            ui.painter().rect_filled(egui::Rect::from_min_max(track.min, egui::pos2(center.x, track.bottom())), t.control_radius, primary);
            let off = options.off_endpoint && value.to_f64() == 0.0;
            let fill = if off {
                egui::Color32::TRANSPARENT
            } else if options.off_endpoint {
                primary
            } else {
                t.control_fill
            };
            ui.painter().circle(center, t.space_8, fill, egui::Stroke::new(t.space_2, if off { t.form_dim } else { primary }));
        }
        publish(ui, &response, egui::Role::Slider);
        response.widget_info(|| egui::WidgetInfo::slider(ui.is_enabled(), value.to_f64(), solidcraft_ui_text::tr_label(label(ui))));
        solidcraft_ui_registry::publish_rect(&format!("dialog:slider_track:{}", label(ui)), slider);
        solidcraft_ui_registry::publish_target(&format!("dialog:slider:{}", label(ui)), response.rect);
        response
    })
}

/// Shared slider with a compact mixed-aware value editor at the right.
/// The caller owns commit timing, just as for `mixed_scalar_field`.
pub fn mixed_slider(ui: &mut Ui, value: &mut f64, range: std::ops::RangeInclusive<f64>, mixed: Option<&str>) -> Response {
    let t = Tokens::get();
    ui.horizontal(|ui| {
        let width = if mixed.is_some() { t.space_24 * 2.0 } else { t.space_24 + t.space_12 };
        let track = ui
            .allocate_ui(vec2((ui.available_width() - width - t.space_8).max(0.0), row_height()), |ui| {
                slider(ui, value, range.clone(), Slider { show_value: false, workspace_accent: true, ..Default::default() })
            })
            .inner;
        let field = ui
            .allocate_ui(vec2(width, row_height()), |ui| {
                ui.visuals_mut().widgets.inactive.bg_fill = egui::Color32::TRANSPARENT;
                ui.visuals_mut().widgets.inactive.bg_stroke = egui::Stroke::NONE;
                ui.visuals_mut().widgets.inactive.weak_bg_fill = egui::Color32::TRANSPARENT;
                ui.style_mut().text_styles.insert(egui::TextStyle::Monospace, egui::FontId::monospace(t.font_label));
                scalar_field_impl(ui, value, range, mixed, true)
            })
            .inner;
        field.union(track)
    })
    .inner
}

/// Locale-aware bounded scalar field, used for dimensionless material properties.
pub fn scalar_field(ui: &mut Ui, value: &mut f64, range: std::ops::RangeInclusive<f64>) -> Response {
    mixed_scalar_field(ui, value, range, None)
}

/// A bounded scalar with a translated mixed-value placeholder. Typing or dragging
/// replaces the placeholder; commit ownership remains with the caller.
pub fn mixed_scalar_field(ui: &mut Ui, value: &mut f64, range: std::ops::RangeInclusive<f64>, mixed: Option<&str>) -> Response {
    scalar_field_impl(ui, value, range, mixed, false)
}

fn scalar_field_impl(ui: &mut Ui, value: &mut f64, range: std::ops::RangeInclusive<f64>, mixed: Option<&str>, plain: bool) -> Response {
    ui.style_mut().drag_value_text_style = egui::TextStyle::Monospace;
    let before = *value;
    let parsed = std::cell::Cell::new(false);
    let parse = |text: &str| {
        let value = parse_number(text);
        parsed.set(value.is_some());
        value
    };
    let mut response = ui.add_sized(vec2(dimension(ui.available_width()), row_height()), |ui: &mut Ui| {
        let step_changed = super::step_f64(ui, value, Some(range.clone()), 0.01);
        let field = egui::DragValue::new(value).range(range).speed(0.01);
        let field = if plain { field.fixed_decimals(2) } else { field };
        let mut resp = if let Some(mixed) = mixed.filter(|_| !ui.ctx().is_being_dragged(ui.next_auto_id())) {
            super::add_number(ui, field, move |_, _| mixed.to_owned(), parse)
        } else {
            super::add_plain_number(ui, field, parse)
        };
        if step_changed {
            resp.mark_changed();
        }
        resp
    });
    // Entering the first target's existing number still sets every mixed target.
    // Merely focusing and leaving the translated placeholder is inert.
    if mixed.is_some() {
        response.flags.set(egui::response::Flags::CHANGED, *value != before || parsed.get());
    }
    if !plain {
        Tokens::get().input_bevel(ui, &response);
    }
    solidcraft_ui_registry::publish_target(&format!("dialog:scalar:{}", label(ui)), response.rect);
    response
}

/// Length held in millimetres, dragged or typed in the design's units ("0.5 in", "2 cm + 3 mm" parse).
/// Tokens: control_height, scope control/font tokens.
pub fn length_field(ui: &mut Ui, value: &mut f64, units: &str, decimals: u8) -> Response {
    let step_changed = super::step_f64(ui, value, None, 0.5);
    let typed = std::cell::Cell::new(None);
    let mut response = add_length(ui, egui::DragValue::new(value).speed(0.5), units, decimals, &typed);
    if step_changed {
        response.mark_changed();
    }
    let typed = typed.take();
    super::note_numeric_edit(ui, &response, typed.as_deref(), typed.is_some(), typed.is_none() && response.changed());
    Tokens::get().input_bevel(ui, &response);
    solidcraft_ui_registry::publish_target(&format!("dialog:length:{}", label(ui)), response.rect);
    response
}

/// A model-space length with tool-specific bounds and drag step, shown in design units.
pub fn bounded_length_field(ui: &mut Ui, value: &mut f64, units: &str, decimals: u8, range: std::ops::RangeInclusive<f64>, speed: f64) -> Response {
    let step_changed = super::step_f64(ui, value, Some(range.clone()), speed);
    let typed = std::cell::Cell::new(None);
    let mut response = add_length(ui, egui::DragValue::new(value).range(range).speed(speed), units, decimals, &typed);
    if step_changed {
        response.mark_changed();
    }
    let typed = typed.take();
    super::note_numeric_edit(ui, &response, typed.as_deref(), typed.is_some(), typed.is_none() && response.changed());
    solidcraft_ui_registry::publish_target(&format!("dialog:length:{}", label(ui)), response.rect);
    response
}

/// Angle in degrees, dragged or typed. Tokens: control_height, scope control/font tokens.
pub fn angle_field(ui: &mut Ui, value: &mut f64) -> Response {
    // An owner that keeps the angle in radians gives back the value the field set a hair off
    // (-3 deg as -2.9999999999999996). The field takes that for a change made elsewhere and
    // rewrites what is being typed from it, which drops a decimal point just typed: "-3." became
    // "-3", and the 7 after it made -37 (#10582). It is given the value it set instead.
    let set = ui.next_auto_id().with("angle_field_set");
    let mut shown = *value;
    if let Some(last) = ui.data(|d| d.get_temp::<f64>(set)).filter(|last| (last - shown).abs() <= 1e-9 * last.abs().max(1.0)) {
        shown = last;
    }
    let step_changed = super::step_f64(ui, &mut shown, None, 1.0);
    let mut response = super::add_plain_number(ui, egui::DragValue::new(&mut shown).speed(1.0).suffix("°"), parse_number);
    if step_changed {
        response.mark_changed();
    }
    if response.changed() {
        *value = shown;
        ui.data_mut(|d| d.insert_temp(set, shown));
    }
    Tokens::get().input_bevel(ui, &response);
    solidcraft_ui_registry::publish_target(&format!("dialog:angle:{}", label(ui)), response.rect);
    response
}

/// Bounded multiline data input. Caller owns validation and keyboard semantics.
/// Tokens: control_height/fill, form_inset, font_label.
#[crate::plugin]
pub fn text_area(ui: &mut Ui, label: &str, id: egui::Id, value: &mut String, rows: usize, limit: usize) -> Response {
    let t = Tokens::get();
    let mut response = ui.add_sized(
        vec2(dimension(ui.available_width()), row_height() * rows.clamp(1, 16) as f32),
        text_input(egui::TextEdit::multiline(value))
            .id(id)
            .desired_rows(rows.clamp(1, 16))
            .char_limit(limit)
            .font(egui::FontId::monospace(t.font_label))
            .background_color(t.input_fill()),
    );
    super::text_menu::menu(ui, &mut response, value, super::text_menu::Field::LINES.limited(limit));
    t.input_bevel(ui, &response);
    response.widget_info(|| {
        let mut info = egui::WidgetInfo::labeled(egui::Role::MultilineTextInput, ui.is_enabled(), label);
        info.current_text_value = Some(value.clone());
        info
    });
    response
}

/// Secret input with a stable ID. Never publishes its value in accessibility/scenario metadata.
/// Tokens: cell_editor tokens.
pub fn password_field(ui: &mut Ui, id: egui::Id, value: &mut String, hint: &str) -> Response {
    let t = Tokens::get();
    let mut response = ui.add_sized(
        vec2(dimension(ui.available_width()), row_height()),
        text_input(egui::TextEdit::singleline(value))
            .id(id)
            .password(true)
            .hint_text(hint)
            .font(egui::FontId::monospace(t.font_label))
            .background_color(t.input_fill()),
    );
    super::text_menu::menu(ui, &mut response, value, super::text_menu::Field { secret: true, ..super::text_menu::Field::LINE });
    publish(ui, &response, egui::Role::TextInput);
    response
}

/// The unit a number field shows and reads a length in, which its owner keeps in millimetres.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LengthUnit {
    /// A design unit: mm, cm, m, in or ft.
    pub name: &'static str,
    /// The places a length is shown with. A design in millimetres keeps the places the field's
    /// `speed` gives.
    pub decimals: u8,
}

/// What a bounded number field writes behind its number.
#[derive(Clone, Copy)]
enum NumberUnit<'a> {
    Suffix(&'a str),
    Length(LengthUnit),
}

/// How a bounded number field writes and reads its value.
#[derive(Clone)]
struct NumberText {
    suffix: String,
    /// What the field shows for a value of 1: units per millimetre for a length, else 1.
    scale: f64,
    /// The host's expressions and the unit of a length.
    length: Option<(Arc<dyn Expressions>, LengthUnit)>,
}

impl NumberText {
    fn new(ctx: &egui::Context, unit: NumberUnit<'_>) -> Self {
        let unit = match unit {
            NumberUnit::Suffix(suffix) => return Self { suffix: suffix.to_owned(), scale: 1.0, length: None },
            NumberUnit::Length(unit) => unit,
        };
        let Some(host) = expressions(ctx) else {
            return Self { suffix: " mm".to_owned(), scale: 1.0, length: None };
        };
        let (scale, name) = host.unit_scale(unit.name);
        Self { suffix: format!(" {name}"), scale, length: Some((host, LengthUnit { name, ..unit })) }
    }

    /// The millimetre length `mm` in another unit with the design's decimals. One that would read 0
    /// gets three significant digits: 3.5 mm is 0.0035 m, not 0.00 m. None for a number without a
    /// unit and in millimetres, which the field writes itself.
    fn in_unit(&self, mm: f64) -> Option<String> {
        let (host, unit) = self.length.as_ref().filter(|_| self.scale != 1.0)?;
        let text = host.length_number(mm, unit.name, unit.decimals);
        if mm == 0.0 || parse_number(&text) != Some(0.0) {
            return Some(text);
        }
        Some(format!("{:.2e}", mm * self.scale).parse::<f64>().map_or(text, |short| short.to_string()))
    }

    /// Every digit of `value`. A converted length has twelve, so the noise of the conversion
    /// (0.30000000000000004) does not show.
    fn every_digit(&self, value: f64) -> String {
        if self.scale == 1.0 {
            return value.to_string();
        }
        let shown = value * self.scale;
        format!("{shown:.11e}").parse::<f64>().unwrap_or(shown).to_string()
    }

    /// The value typed as `text`: a number in the unit shown, or for a length also one with a unit.
    fn read(&self, text: &str) -> Option<f64> {
        let number = parse_number(text).map(|number| number / self.scale);
        number.or_else(|| self.length.as_ref().and_then(|(host, _)| host.parse_length_mm(text, self.scale)))
    }

    /// Whether the unit at the end of `text` may still go on, as `20 m` does to `20 mm`.
    fn unit_may_go_on(&self, text: &str) -> bool {
        self.length.as_ref().is_some_and(|(host, _)| super::value_focus::pending_unit(host.as_ref(), text))
    }
}

/// Bounded integer or decimal preference with its original drag step and unit suffix.
/// Tokens: scope control/font tokens. Values and limits are caller data.
pub fn number_field<T: egui::emath::Numeric>(ui: &mut Ui, value: &mut T, range: std::ops::RangeInclusive<T>, speed: f64, suffix: &str) -> Response {
    bounded_number_field(ui, value, range, speed, NumberUnit::Suffix(suffix), true, false)
}

/// [`number_field`] for a length the caller keeps in millimetres, shown and typed in `unit`. A
/// length typed with a unit ("10 mm", "0.5 in") keeps its own. A unit that may still go on ("20 m"
/// on the way to "20 mm") is taken when the field is left. `range` and `speed` are in
/// millimetres. In millimetres it looks as [`number_field`] with the suffix " mm" does.
pub fn number_length_field(ui: &mut Ui, value: &mut f64, range: std::ops::RangeInclusive<f64>, speed: f64, unit: LengthUnit) -> Response {
    bounded_number_field(ui, value, range, speed, NumberUnit::Length(unit), true, false)
}

/// A bounded editor that preserves an existing out-of-range value until the person edits it.
/// Useful when a selected resource profile changes the admissible range: revealing the field
/// must not silently lower saved intent. Typing and dragging still respect the current limits.
pub fn number_field_preserving<T: egui::emath::Numeric>(
    ui: &mut Ui,
    value: &mut T,
    range: std::ops::RangeInclusive<T>,
    speed: f64,
    suffix: &str,
) -> Response {
    bounded_number_field(ui, value, range, speed, NumberUnit::Suffix(suffix), false, false)
}

/// [`number_field_preserving`] for a length, as [`number_length_field`].
pub fn number_length_field_preserving(ui: &mut Ui, value: &mut f64, range: std::ops::RangeInclusive<f64>, speed: f64, unit: LengthUnit) -> Response {
    bounded_number_field(ui, value, range, speed, NumberUnit::Length(unit), false, false)
}

/// A number editor for narrow columns that displays large magnitudes in scientific notation.
pub fn compact_number_field(ui: &mut Ui, value: &mut f64, range: std::ops::RangeInclusive<f64>, speed: f64, suffix: &str) -> Response {
    bounded_number_field(ui, value, range, speed, NumberUnit::Suffix(suffix), true, true)
}

/// [`compact_number_field`] for a length, as [`number_length_field`].
pub fn compact_length_field(ui: &mut Ui, value: &mut f64, range: std::ops::RangeInclusive<f64>, speed: f64, unit: LengthUnit) -> Response {
    bounded_number_field(ui, value, range, speed, NumberUnit::Length(unit), true, true)
}

fn bounded_number_field<T: egui::emath::Numeric>(
    ui: &mut Ui,
    value: &mut T,
    range: std::ops::RangeInclusive<T>,
    speed: f64,
    unit: NumberUnit<'_>,
    clamp_existing: bool,
    compact: bool,
) -> Response {
    let id = ui.next_auto_id();
    let rem_key = id.with("sc_int_step_rem");
    if T::INTEGRAL && !ui.memory(|m| m.has_focus(id)) && !super::hovered_number(ui, id) {
        ui.data_mut(|d| d.remove::<f64>(rem_key));
    }
    let mut step_changed = false;
    let delta = super::take_numeric_step_delta(ui) * speed;
    if delta != 0.0 && delta.is_finite() {
        let step = if T::INTEGRAL {
            let mut total = ui.data(|d| d.get_temp::<f64>(rem_key)).unwrap_or(0.0) + delta;
            let whole = total.trunc();
            total -= whole;
            ui.data_mut(|d| d.insert_temp(rem_key, total));
            whole
        } else {
            delta
        };
        if step != 0.0 {
            let next = (value.to_f64() + step).clamp(range.start().to_f64(), range.end().to_f64());
            let converted = T::from_f64(next);
            if converted.to_f64() != value.to_f64() {
                *value = converted;
                step_changed = true;
            } else if T::INTEGRAL {
                ui.data_mut(|d| d.remove::<f64>(rem_key));
            }
        }
    }
    let text = NumberText::new(ui.ctx(), unit);
    let widget = egui::DragValue::new(value).range(range).clamp_existing_to_range(clamp_existing).speed(speed).suffix(text.suffix.as_str());
    let editing = ui.memory(|memory| memory.has_focus(id));
    let (ctx, plain) = (ui.ctx().clone(), ui.style().number_formatter.clone());
    let (written, read) = (text.clone(), text.clone());
    let format = move |value: f64, decimals: std::ops::RangeInclusive<usize>| {
        if compact && ctx.memory(|memory| memory.has_focus(id)) {
            written.every_digit(value)
        } else if compact && (value * written.scale).abs() >= 1e6 {
            format!("{:.3e}", value * written.scale)
        } else if let Some(length) = written.in_unit(value) {
            length
        } else if compact {
            egui::emath::format_with_decimals_in_range(value, decimals)
        } else {
            plain.format(value, decimals)
        }
    };
    let typing = ui.ctx().clone();
    let parse = move |typed: &str| {
        // A light is saved at every key, so `20 mm` must not be 20 m on the way (#46405). egui reads
        // the text once more when the field has lost the keyboard: a unit that ends there is taken then.
        if read.unit_may_go_on(typed) && typing.memory(|memory| memory.has_focus(id)) { None } else { read.read(typed) }
    };
    let mut response = super::add_number(ui, widget, format, parse);
    // The click selected as many characters as the rounded text has. From now on the field shows
    // every digit, so select those (#46405).
    if compact && !editing && response.clicked() {
        let mut state = egui::TextEdit::load_state(ui.ctx(), response.id).unwrap_or_default();
        state.cursor.set_char_range(Some(egui::text::CCursorRange::select_all_str(&text.every_digit(value.to_f64()))));
        state.store(ui.ctx(), response.id);
    }
    if step_changed {
        response.mark_changed();
    }
    if response.has_focus() {
        super::settings_search::note_key_sink(ui.ctx());
    }
    Tokens::get().input_bevel(ui, &response);
    response.widget_info(|| {
        let mut info = egui::WidgetInfo::drag_value(ui.is_enabled(), value.to_f64());
        info.label = Some(solidcraft_ui_text::tr_label(label(ui)).to_string());
        info
    });
    super::layout::publish_geometry(ui, &response);
    response
}

/// [`number_field`] for a whole number, with the step arrows a count field has at its right edge
/// (#11829): an arrow steps the value by one within `range`, as Up and Down do. The field grows
/// by the arrows' column, so its text keeps its room. Tokens: `control_height`, number_field and
/// step arrow tokens.
pub fn whole_number_field<T: egui::emath::Numeric>(ui: &mut Ui, value: &mut T, range: std::ops::RangeInclusive<T>, suffix: &str) -> Response {
    let reserve = (Tokens::get().control_height * 0.75).round();
    let mut response = ui
        .scope(|ui| {
            ui.spacing_mut().interact_size.x += reserve;
            number_field(ui, value, range.clone(), 1.0, suffix)
        })
        .inner;
    let row = label(ui).to_owned();
    let (now, lo, hi) = (value.to_f64(), range.start().to_f64(), range.end().to_f64());
    if let Some(next) = step_arrows(ui, response.rect, reserve, &row, "1", |delta| step_whole(now, lo, hi, delta)) {
        *value = T::from_f64(next);
        response.mark_changed();
    }
    response
}

/// `now` stepped by `delta` whole numbers within `lo..=hi`, or None when that does not move it the
/// arrow's way: at a limit, or past one (a saved value the arrow must not pull the other way).
fn step_whole(now: f64, lo: f64, hi: f64, delta: i64) -> Option<f64> {
    let next = (now.round() + delta as f64).clamp(lo, hi);
    if delta > 0 { next > now } else { next < now }.then_some(next)
}

/// Three bounded numeric components sharing the available control-column width.
/// Each field retains the standard parser, bevel and focus behaviour. Tokens:
/// number_field typography/chrome and the enclosing row's spacing.
pub fn vector3_field(ui: &mut Ui, values: &mut [f64; 3], range: std::ops::RangeInclusive<f64>, suffix: &str) -> bool {
    vector3(ui, values, |ui, value| number_field(ui, value, range.clone(), 0.01, suffix))
}

/// [`vector3_field`] for lengths, as [`number_length_field`].
pub fn vector3_length_field(ui: &mut Ui, values: &mut [f64; 3], range: std::ops::RangeInclusive<f64>, unit: LengthUnit) -> bool {
    vector3(ui, values, |ui, value| number_length_field(ui, value, range.clone(), 0.01, unit))
}

fn vector3(ui: &mut Ui, values: &mut [f64; 3], field: impl Fn(&mut Ui, &mut f64) -> Response) -> bool {
    let mut changed = false;
    let label = super::layout::label(ui).to_owned();
    ui.columns(3, |columns| {
        for (axis, (ui, value)) in columns.iter_mut().zip(values).enumerate() {
            let width = ui.available_width().max(0.0);
            ui.spacing_mut().text_edit_width = width;
            ui.spacing_mut().interact_size.x = width;
            ui.set_clip_rect(ui.clip_rect().intersect(ui.max_rect()));
            let response = field(ui, value);
            solidcraft_ui_registry::publish_target(&format!("dialog:vector:{label}:{axis}"), response.rect);
            changed |= response.changed();
        }
    });
    changed
}

/// Equal-width numeric cells within a shared `row`. Returns each field's response in order.
/// Tokens: `control_height`, inherited item spacing and number-field tokens.
pub fn number_fields<T: egui::emath::Numeric>(
    ui: &mut Ui,
    values: &mut [T],
    range: std::ops::RangeInclusive<T>,
    speed: f64,
    suffix: &str,
) -> Vec<Response> {
    let gap = ui.spacing().item_spacing.x;
    let width = dimension(ui.available_width() - gap * values.len().saturating_sub(1) as f32) / values.len().max(1) as f32;
    values
        .iter_mut()
        .enumerate()
        .map(|(index, value)| {
            ui.push_id(index, |ui| {
                ui.allocate_ui_with_layout(vec2(width, row_height()), egui::Layout::top_down_justified(egui::Align::LEFT), |ui| {
                    ui.spacing_mut().text_edit_width = width;
                    ui.spacing_mut().interact_size.x = width;
                    number_field(ui, value, range.clone(), speed, suffix)
                })
                .inner
            })
            .inner
        })
        .collect()
}

/// A number on a range track, without unit: dragged `speed` a point, shown with `decimals`, typed
/// as a sum of numbers (`relative_number`).
/// Tokens: scope control/font tokens. Values are caller data.
pub fn track_number(ui: &mut Ui, value: &mut f64, speed: f64, decimals: usize) -> Response {
    // The field reads its text at every key and once more on the frame after Enter, so a sign
    // ("+30") counts from the value the edit began with, kept while the field has the keyboard,
    // not from the value an earlier reading already moved it to.
    let id = ui.next_auto_id();
    let start = id.with("track_number_start");
    let now = ui.data(|d| d.get_temp::<f64>(start)).unwrap_or(*value);
    if ui.memory(|m| m.has_focus(id)) {
        ui.data_mut(|d| d.insert_temp(start, now));
    } else {
        ui.data_mut(|d| d.remove_temp::<f64>(start));
    }
    let step_changed = super::step_f64(ui, value, None, speed);
    let mut response =
        super::add_plain_number(ui, egui::DragValue::new(value).speed(speed).fixed_decimals(decimals), move |s| relative_number(s, now));
    if step_changed {
        response.mark_changed();
    }
    Tokens::get().input_bevel(ui, &response);
    super::layout::publish_geometry(ui, &response);
    response
}

/// A value typed as a sum of numbers (`parse_number` each), added to `now` when it
/// starts with a sign: "+30" moves the value by 30, "0-5" is −5. A term keeps its inner spaces,
/// so "1 1/2" is the mixed number 1.5 and not "11/2"; spaces after a sign are dropped ("+ 1/4").
fn relative_number(text: &str, now: f64) -> Option<f64> {
    let text = text.trim().replace('\u{2212}', "-");
    let mut total = if text.starts_with(['+', '-']) { now } else { 0.0 };
    let mut term = String::new();
    let mut prev = ' ';
    for c in text.chars() {
        if c.is_whitespace() && matches!(prev, '+' | '-') && term.trim_end().ends_with(['+', '-']) {
            continue;
        }
        if (c == '+' || c == '-') && !term.trim().is_empty() && !matches!(prev, 'e' | 'E') {
            total += parse_number(&term)?;
            term.clear();
        }
        term.push(c);
        if !c.is_whitespace() {
            prev = c;
        }
    }
    total += parse_number(&term)?;
    total.is_finite().then_some(total)
}

/// Growing plain-text message editor; its parent owns scrolling and Enter routing.
/// Tokens: control_fill, form_inset, font_label. Use text_area for bounded data input.
#[cfg(any(not(target_arch = "wasm32"), test))]
pub fn message_field(ui: &mut Ui, id: egui::Id, value: &mut String, hint: &str) -> Response {
    let t = Tokens::get();
    let mut response = ui.add(
        text_input(egui::TextEdit::multiline(value))
            .id(id)
            .hint_text(hint)
            .desired_rows(2)
            .desired_width(f32::INFINITY)
            .font(egui::FontId::proportional(t.font_label))
            .background_color(t.input_fill()),
    );
    super::text_menu::menu(ui, &mut response, value, super::text_menu::Field::LINES);
    t.input_bevel(ui, &response);
    response
}

/// Edit a millimetre value through a control expressed in the current design units.
/// Keep the stored value untouched unless the user actually changes the field.
/// The units, formatting and parsing come from the host's [`Expressions`]; without one the
/// field edits plain millimetres.
/// A length `drag` in millimetres, shown in `units` with `decimals` places. `typed` takes the
/// text when it was edited; shown text left as it was keeps the exact value (`add_number`).
fn add_length(ui: &mut Ui, drag: egui::DragValue<'_>, units: &str, decimals: u8, typed: &std::cell::Cell<Option<String>>) -> Response {
    let Some(host) = expressions(ui.ctx()) else {
        let places = usize::from(decimals.min(8));
        return super::add_number(ui, drag.suffix(" mm"), move |mm, _| format!("{mm:.places$}"), parse_number);
    };
    let (scale, unit) = host.unit_scale(units);
    let parser = Arc::clone(&host);
    let parse = move |text: &str| {
        typed.set(Some(text.to_owned()));
        parser.parse_length_mm(text, scale)
    };
    super::add_number(ui, drag.suffix(format!(" {unit}")), move |mm, _| host.length_number(mm, unit, decimals), parse)
}

/// Small model-anchored value editor. Retains its focus ID and native hit height so it does
/// not intercept nearby canvas picks; the owner keeps completion and selection handling.
/// With `keep_tab` Tab stays with the field (the caller acts on it) instead of moving the
/// keyboard to the next widget. `hint` is a label shown, translated, while the field is empty
/// (what stands in for a value there); `""` for none.
pub fn canvas_value_field(ui: &mut Ui, id: egui::Id, value: &mut String, keep_tab: bool, hint: &str) -> Response {
    let t = Tokens::get();
    // Its frame's side margins are the theme's text-edit padding.
    let margins = 2.0 * ui.spacing().button_padding.x;
    let width = grown_width(ui, value, &egui::TextStyle::Body.resolve(ui.style()), t.space_24 * 3.0, margins);
    // At least that wide: in an area the space left is last frame's width, which can't grow.
    let mut edit = egui::TextEdit::singleline(value).id(id).desired_width(width).min_size(vec2(width, 0.0)).background_color(t.input_fill());
    if !hint.is_empty() {
        edit = edit.hint_text(solidcraft_ui_text::tr_label(hint).to_owned());
    }
    if keep_tab {
        edit = edit.event_filter(egui::EventFilter { tab: true, horizontal_arrows: true, ..Default::default() });
    }
    let mut response = ui.add(edit);
    super::text_menu::menu(ui, &mut response, value, super::text_menu::Field::LINE);
    t.input_bevel(ui, &response);
    super::note_value_focus(ui.ctx(), &response);
    super::note_typed_expression(&response, value);
    let pass = ui.ctx().cumulative_pass_nr();
    let field = (response.id, value.chars().count());
    ui.ctx().data_mut(|data| {
        let key = egui::Id::unique("sc_canvas_value_focus");
        let entry = data.get_temp_mut_or_default::<(u64, Vec<(egui::Id, usize)>)>(key);
        if entry.0 != pass {
            entry.0 = pass;
            entry.1.clear();
        }
        entry.1.push(field);
    });
    response
}

/// How wide a value field on the canvas is: `base` for a number, as wide as an expression typed
/// into it (parameter names, a formula), up to three times `base`. `room` is what it needs beside
/// its text: a field's own side margins, both together, which also hold the cursor after the
/// last character. Narrower, the field slides its text left while it is edited and cuts off its
/// first character (#21922).
fn grown_width(ui: &Ui, value: &str, font: &egui::FontId, base: f32, room: f32) -> f32 {
    let text = ui.fonts_mut(|fonts| fonts.layout_no_wrap(value.to_owned(), font.clone(), egui::Color32::PLACEHOLDER).size().x);
    (text + room).clamp(base, base * 3.0)
}

/// Placement editor whose owner routes Enter and Tab (including rejected expressions).
/// Completion remains with the caller. Tokens: cell_editor tokens.
pub fn placement_field(ui: &mut Ui, id: egui::Id, value: &mut String, hint: &str) -> Response {
    let t = Tokens::get();
    let font = egui::FontId::proportional(t.font_body);
    // As wide as its text with the side margins `text_input` gives it, within the room its owner
    // keeps for it (the content size and those margins).
    let size = vec2(grown_width(ui, value, &font, placement_base(), 2.0 * t.form_inset), placement_field_content_size(ui, value).y);
    // egui 0.37 floors a text edit's height at the theme's interact height: lower it for this one.
    let interact = std::mem::replace(&mut ui.spacing_mut().interact_size.y, size.y);
    let mut response = ui.add(
        text_input(egui::TextEdit::singleline(value))
            .id(id)
            .min_size(size)
            .desired_width(size.x)
            .return_key(None)
            .event_filter(egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, ..Default::default() })
            .font(font)
            .background_color(t.input_fill())
            .text_color(t.form_ink)
            .clip_text(true),
    );
    ui.spacing_mut().interact_size.y = interact;
    super::text_menu::menu(ui, &mut response, value, super::text_menu::Field::LINE);
    publish(ui, &response, egui::Role::TextInput);
    response.widget_info(|| {
        let mut info = egui::WidgetInfo::labeled(egui::Role::TextInput, ui.is_enabled(), solidcraft_ui_text::tr_label(hint));
        info.current_text_value = Some(value.clone());
        info
    });
    solidcraft_theme::TabAccent::number_focus(ui, &response);
    t.input_bevel(ui, &response);
    response.backing_on_hover_text(solidcraft_ui_text::tr_label(hint))
}

/// Attached Library dropdown and text editor inside one bordered control.
/// The caller retains draft, completion and commit ownership.
pub fn library_cell(ui: &mut Ui, id: egui::Id, value: &mut String, hint: &str, menu: impl FnOnce(&mut Ui)) -> Response {
    let t = Tokens::get();
    let (rect, _) = ui.allocate_exact_size(vec2(dimension(ui.available_width()), row_height()), egui::Sense::hover());
    ui.painter().rect(rect, t.control_radius, t.control_fill, t.control_border_stroke(t.control_border), egui::StrokeKind::Inside);
    let split = (rect.right() - t.space_24).max(rect.left());
    let field = egui::Rect::from_min_max(rect.min, egui::pos2(split, rect.bottom()));
    let response = ui
        .scope_builder(egui::UiBuilder::new().max_rect(field).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
            ui.set_clip_rect(ui.clip_rect().intersect(field));
            cell_editor_frame(ui, id, value, hint, false, usize::MAX, EditorSurface::Frameless, 0.0)
        })
        .inner;
    let button = egui::Rect::from_min_max(egui::pos2(split, rect.top()), rect.max);
    t.secondary_vline(ui.painter(), split, rect.y_range(), t.dialog_rule);
    let library = super::icon_button_at(ui, button, "chevron", "Library");
    solidcraft_ui_registry::publish_handle("dialog:menu:Library", button.center());
    solidcraft_ui_registry::publish_rect("dialog:menu:Library", button);
    let popup = Container::new(ui.ctx(), Surface::Popup).menu(&library);
    let open = popup.is_open();
    popup.show(|ui| super::scope(ui, menu));
    if open {
        ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    }
    if value.is_empty() { response.backing_on_hover_text(solidcraft_ui_text::tr_label(hint)) } else { response }
}

/// Inline tree-name editor in caller-owned geometry; preserves its native focus and selection ID.
/// Tokens: text. The caller retains commit/cancel and select-all behavior.
pub fn inline_name(ui: &mut Ui, rect: egui::Rect, id: egui::Id, value: &mut String) -> Response {
    let mut response = ui
        .put(rect, egui::TextEdit::singleline(value).id(id).frame(egui::Frame::NONE).text_color(Tokens::get().text).align(egui::Align2::LEFT_CENTER));
    super::text_menu::menu(ui, &mut response, value, super::text_menu::Field::LINE);
    response
}

/// The placement editor's content size, before its horizontal text margins and outer frame.
/// Floating owners use the same measurement to place adjacent editors without overlap.
pub fn placement_field_content_size(ui: &Ui, value: &str) -> egui::Vec2 {
    let t = Tokens::get();
    let font = egui::FontId::proportional(t.font_body);
    // Retain the native hit target: a taller editor would intercept nearby sketch picks.
    let height = ui.fonts_mut(|fonts| fonts.row_height(&font)) + ui.spacing().extra_text_line_spacing + t.space_4;
    // Room for the cursor after the last character.
    vec2(grown_width(ui, value, &font, placement_base(), t.space_6), height)
}

/// A placement editor's width for a number.
fn placement_base() -> f32 {
    let t = Tokens::get();
    t.control_height * 3.0 - t.space_6
}

#[cfg(test)]
mod step_whole_tests {
    use super::step_whole;

    #[test]
    fn a_step_moves_one_whole_number_within_the_limits() {
        assert_eq!(step_whole(2.0, 0.0, 6.0, 1), Some(3.0));
        assert_eq!(step_whole(2.0, 0.0, 6.0, -1), Some(1.0));
        assert_eq!(step_whole(6.0, 0.0, 6.0, 1), None);
        assert_eq!(step_whole(0.0, 0.0, 6.0, -1), None);
    }

    /// A value past a limit (#11829) only steps back into range: Up never lowers it, Down never
    /// raises it.
    #[test]
    fn a_value_past_a_limit_is_not_pulled_the_other_way() {
        assert_eq!(step_whole(300.0, 1.0, 200.0, 1), None);
        assert_eq!(step_whole(300.0, 1.0, 200.0, -1), Some(200.0));
        assert_eq!(step_whole(-3.0, 0.0, 6.0, -1), None);
        assert_eq!(step_whole(-3.0, 0.0, 6.0, 1), Some(0.0));
    }
}
