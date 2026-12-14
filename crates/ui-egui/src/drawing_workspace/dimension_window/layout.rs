//! The Edit Dimension window's fields: one function that reads and writes the draft alone, so
//! another arrangement of the same fields replaces this file and nothing else.
use solidcraft_engine::doc::drawing::dimension::{MAX_DECIMALS, MAX_TEXT_BYTES, QUANTITY_TOKEN, VALUE_TOKEN};
use solidcraft_theme::Tokens;
use solidcraft_ui_text::tr;

use super::Draft;
use crate::drawing_sheet_page::Marks;
use crate::ui_kit;

/// What the window shows beside the draft, read only.
pub(super) struct Context<'a> {
    /// The window's id, from which its fields take theirs.
    pub(super) id: egui::Id,
    /// Whether the draft differs from the dimension as it is.
    pub(super) changed: bool,
    /// The gap between the text and its line, in millimetres: the same for every dimension for now.
    pub(super) gap_mm: f64,
    pub(super) tolerance_decimals: Option<u8>,
    /// The dimension as the draft would draw it, or why its edit is refused; none before the first.
    pub(super) preview: Option<Result<&'a Marks, &'a str>>,
    /// Why the last Apply or OK was refused, while the draft is the one refused.
    pub(super) refused: Option<&'a str>,
}

/// What the fields ask of the window beyond the draft.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    /// The draft back to the dimension as it is.
    Revert,
}

/// The symbols of a dimension's text the palette puts in at the value line's caret: the dimension
/// group, each with what it is called. Only glyphs the paper's lettering draws (its own font, and
/// the bundled drawing symbols for ↧ ⌴ ⌵); none of the GD&T characteristics.
const SYMBOLS: [(&str, &str); 13] = [
    ("Ø", "ui.diameter"),
    ("R", "ui.radius"),
    ("SR", "ui.drawing_dimension_window.spherical_radius"),
    ("SØ", "ui.drawing_dimension_window.spherical_diameter"),
    ("□", "ui.drawing_dimension_window.square"),
    ("°", "ui.drawing_dimension_window.degrees"),
    ("±", "ui.drawing_dimension_window.plus_minus"),
    ("×", "ui.drawing_dimension_window.times"),
    ("↧", "ui.depth"),
    ("⌴", "ui.counterbore"),
    ("⌵", "ui.countersink"),
    ("THRU", "ui.drawing_dimension_window.through"),
    ("EQS", "ui.drawing_dimension_window.equally_spaced"),
];

/// Text heights offered, in millimetres: ISO 3098's.
const TEXT_HEIGHTS: [f64; 6] = [1.8, 2.5, 3.5, 5.0, 7.0, 10.0];
/// Decimals offered: every count a dimension shows.
const DECIMALS: [f64; 7] = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
/// The most points a paper millimetre takes in the preview, so a short dimension isn't blown up.
const PREVIEW_MOST_SCALE: f64 = 12.0;
/// The preview's height, in rows of fields.
const PREVIEW_ROWS: f32 = 3.0;

/// The window's fields for `draft`, beside what `context` shows.
pub(super) fn layout(ui: &mut egui::Ui, draft: &mut Draft, context: &Context) -> Option<Action> {
    let t = Tokens::get();
    ui_kit::section_heading(ui, tr("ui.drawing_dimension_window.preview"));
    preview(ui, context);
    if let Some(why) = context.refused.or(context.preview.and_then(Result::err)) {
        ui_kit::text(ui, why, ui_kit::Text::Error("drawing_dimension_window_refused"));
    }

    ui_kit::section_heading(ui, tr("ui.drawing_dimension_window.text_tab"));
    // Each text field, under its label, with a handle for tests and scenarios: `dimension_window:<salt>`.
    let field = |ui: &mut egui::Ui, key: &str, salt: &str, text: &mut ui_kit::TokenText, rows: usize| {
        let label = tr(key);
        ui_kit::text(ui, label, ui_kit::Text::Inline);
        let response = ui_kit::token_text_area(ui, label, context.id.with(salt), text, rows, MAX_TEXT_BYTES);
        crate::scenario::publish_target(&format!("dimension_window:{salt}"), response.rect);
    };
    field(ui, "ui.drawing_dimension_window.notes_above", "above", &mut draft.above, 2);
    field(ui, "ui.drawing_dimension_window.value", "line", &mut draft.line, 1);
    let line = context.id.with("line");
    ui.horizontal_wrapped(|ui| {
        ui_kit::text(ui, tr("ui.drawing_dimension_window.symbols"), ui_kit::Text::Inline);
        for (glyph, name) in SYMBOLS {
            if ui_kit::button(ui, glyph, ui_kit::Button::Small).on_hover_text(tr(name)).clicked() {
                insert(ui.ctx(), line, &mut draft.line, glyph);
            }
        }
        if ui_kit::button(ui, tr("ui.drawing_dimension_window.value"), ui_kit::Button::Small).clicked() {
            insert(ui.ctx(), line, &mut draft.line, VALUE_TOKEN);
        }
        let quantity = ui_kit::button(ui, tr("ui.drawing_dimension_window.quantity"), ui_kit::Button::Small);
        if quantity.on_hover_text(tr("ui.drawing_dimension_window.quantity_hint")).clicked() {
            insert(ui.ctx(), line, &mut draft.line, QUANTITY_TOKEN);
        }
    });
    field(ui, "ui.drawing_dimension_window.notes_below", "below", &mut draft.below, 2);

    let width = t.form_card_width * 0.5;
    ui_kit::row(ui, tr("ui.drawing_dimension_window.text_height"), |ui| {
        let heights = solidcraft_engine::doc::drawing::TEXT_HEIGHT_MM;
        ui_kit::ValueCombo::new("dimension_window:text_height", &TEXT_HEIGHTS)
            .range(heights)
            .speed(0.1)
            .suffix(" mm")
            .decimals(1)
            .width(width)
            .show(ui, &mut draft.text_height);
    });
    ui_kit::row(ui, tr("ui.drawing_dimension_window.gap"), |ui| {
        // Every dimension keeps the one gap for now: shown, not changed.
        let mut gap = context.gap_mm;
        ui.add_enabled_ui(false, |ui| {
            ui_kit::ValueCombo::new("dimension_window:gap", &[])
                .suffix(" mm")
                .decimals(1)
                .width(width)
                .hover(tr("ui.drawing_dimension_window.gap_fixed"))
                .show(ui, &mut gap)
        });
    });
    ui_kit::row(ui, tr("ui.drawing_dimension_window.precision"), |ui| {
        ui_kit::ValueCombo::new("dimension_window:decimals", &DECIMALS)
            .range(0.0..=f64::from(MAX_DECIMALS))
            .speed(0.05)
            .decimals(0)
            .width(width)
            .show(ui, &mut draft.decimals);
    });
    if let Some(decimals) = context.tolerance_decimals {
        ui_kit::row(ui, tr("ui.drawing_dimension_window.tolerance_precision"), |ui| {
            ui_kit::text(ui, &decimals.to_string(), ui_kit::Text::Inline);
        });
    }
    ui_kit::button(ui, tr("ui.revert"), ui_kit::Button::Enabled(context.changed)).clicked().then_some(Action::Revert)
}

/// The preview: the dimension on a piece of paper, fitted whole inside it.
fn preview(ui: &mut egui::Ui, context: &Context) {
    let t = Tokens::get();
    let size = egui::vec2(ui_kit::dimension(ui.available_width()), t.control_height * PREVIEW_ROWS);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    crate::scenario::publish_target("dimension_window:preview", rect);
    let painter = ui.painter();
    painter.rect_filled(rect, t.control_radius, t.paper_white);
    if let Some(Ok(marks)) = context.preview {
        marks.paint_fitted(painter, rect.shrink(t.space_8), PREVIEW_MOST_SCALE, t.paper_ink);
    }
}

/// Put `what` in `text` at the caret of its field `id`, over what is selected there, or at its end
/// when the field has never had a caret; the caret then follows it and the field takes the keyboard.
fn insert(ctx: &egui::Context, id: egui::Id, text: &mut ui_kit::TokenText, what: &str) {
    use egui::TextBuffer as _;
    let mut state = egui::text_edit::TextEditState::load(ctx, id).unwrap_or_default();
    let end = egui::text::CCursor { index: egui::text::CharIndex(text.text().chars().count()), prefer_next_row: false };
    let selected = state.cursor.char_range().map_or([end, end], |range| range.sorted_cursors());
    let mut at = text.delete_selected_ccursor_range(selected);
    text.insert_text_at(&mut at, what, usize::MAX);
    state.cursor.set_char_range(Some(egui::text::CCursorRange::one(at)));
    state.store(ctx, id);
    ctx.memory_mut(|memory| memory.request_focus(id));
}
