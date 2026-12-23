//! The Edit Dimension window's fields: one function that reads and writes the draft alone, so
//! another arrangement of the same fields replaces this file and nothing else.
use solidcraft_engine::doc::drawing::dimension::{MAX_DECIMALS, MAX_TEXT_BYTES, QUANTITY_TOKEN, TextAlong, TextLine, VALUE_TOKEN, symbol_name};
use solidcraft_engine::geom::gdt::{Characteristic, Layout};
use solidcraft_theme::Tokens;
use solidcraft_ui_text::tr;

use super::{Along, Draft};
use crate::drawing_sheet_page::Marks;
use crate::ui_kit;

/// What the window shows beside the draft, read only.
pub(super) struct Context<'a> {
    /// The window's id, from which its fields take theirs.
    pub(super) id: egui::Id,
    /// Whether the draft differs from the dimension as it is.
    pub(super) changed: bool,
    pub(super) tolerance_decimals: Option<u8>,
    /// Whether it has a text of its own; a chain or a set doesn't, as each member shows its number.
    pub(super) own_text: bool,
    /// Whether its text keeps a gap of its own from its line; an ordinate set's doesn't.
    pub(super) text_gap: bool,
    /// Whether its text can stand near or beyond an end: a linear dimension's or an angle's.
    pub(super) text_along: bool,
    /// Whether its text can stand above its line or in it as it chooses: a linear dimension's.
    pub(super) text_line: bool,
    /// The dimension as the draft would draw it, or why its edit is refused; none before the first.
    pub(super) preview: Option<Result<&'a Marks, &'a str>>,
    /// Why the last Apply or OK was refused, while the draft is the one refused.
    pub(super) refused: Option<&'a str>,
    /// The GD&T symbols offered, each laid out as its feature control frame draws it.
    pub(super) symbols: &'a [(Characteristic, Layout)],
}

/// What the fields ask of the window beyond the draft.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    /// The draft back to the dimension as it is.
    Revert,
}

/// Text heights offered, in millimetres: ISO 3098's.
const TEXT_HEIGHTS: [f64; 6] = [1.8, 2.5, 3.5, 5.0, 7.0, 10.0];
/// Gaps between a text and its line offered, in millimetres: the usual 1 and a step either side.
const GAPS: [f64; 4] = [0.5, 1.0, 1.5, 2.0];
/// Decimals offered: every count a dimension shows.
const DECIMALS: [f64; 7] = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
/// The places along its line a text is offered (#27222), in the order the Text position list shows
/// them; a dragged text's own place follows them, shown but never offered.
const ALONG: [Along; 5] = [
    Along::Middle,
    Along::End(TextAlong::NearLeft),
    Along::End(TextAlong::NearRight),
    Along::End(TextAlong::BeyondLeft),
    Along::End(TextAlong::BeyondRight),
];
/// Above its line or in it (#27222), as the Text line list shows them; none follows the standard.
const LINE: [Option<TextLine>; 3] = [None, Some(TextLine::Above), Some(TextLine::InLine)];
/// The most points a paper millimetre takes in the preview, so a short dimension isn't blown up.
const PREVIEW_MOST_SCALE: f64 = 12.0;
/// The preview's height, in rows of fields.
const PREVIEW_ROWS: f32 = 3.0;

/// The window's fields for `draft`, beside what `context` shows.
pub(super) fn layout(ui: &mut egui::Ui, draft: &mut Draft, context: &Context) -> Option<Action> {
    let t = Tokens::get();
    ui_kit::section_heading(ui, tr!("ui.drawing_dimension_window.preview"));
    preview(ui, context);
    if let Some(why) = context.refused.or(context.preview.and_then(Result::err)) {
        ui_kit::text(ui, why, ui_kit::Text::Error("drawing_dimension_window_refused"));
    }

    if context.own_text {
        text_fields(ui, draft, context);
    } else {
        // A chain's or a set's members each show their own number: what follows is what they share.
        ui_kit::text(ui, tr!("ui.drawing_dimension_window.members"), ui_kit::Text::Note("drawing_dimension_window_members"));
    }

    let width = t.form_card_width * 0.5;
    ui_kit::row(ui, tr!("ui.drawing_dimension_window.text_height"), |ui| {
        let heights = solidcraft_engine::doc::drawing::TEXT_HEIGHT_MM;
        ui_kit::ValueCombo::new("dimension_window:text_height", &TEXT_HEIGHTS)
            .range(heights)
            .speed(0.1)
            .suffix(" mm")
            .decimals(1)
            .width(width)
            .show(ui, &mut draft.text_height);
    });
    if context.text_gap {
        ui_kit::row(ui, tr!("ui.drawing_dimension_window.gap"), |ui| {
            ui_kit::ValueCombo::new("dimension_window:gap", &GAPS)
                .range(solidcraft_engine::doc::drawing::TEXT_GAP_MM)
                .speed(0.05)
                .suffix(" mm")
                .decimals(1)
                .width(width)
                .hover(tr!("ui.drawing_dimension_window.gap_hint"))
                .show(ui, &mut draft.gap);
        });
    }
    position_rows(ui, draft, context);
    ui_kit::row(ui, tr!("ui.drawing_dimension_window.precision"), |ui| {
        ui_kit::ValueCombo::new("dimension_window:decimals", &DECIMALS)
            .range(0.0..=f64::from(MAX_DECIMALS))
            .speed(0.05)
            .decimals(0)
            .width(width)
            .show(ui, &mut draft.decimals);
    });
    if let Some(decimals) = context.tolerance_decimals {
        ui_kit::row(ui, tr!("ui.drawing_dimension_window.tolerance_precision"), |ui| {
            ui_kit::text(ui, &decimals.to_string(), ui_kit::Text::Inline);
        });
    }
    ui_kit::button(ui, tr!("ui.revert"), ui_kit::Button::Enabled(context.changed)).clicked().then_some(Action::Revert)
}

/// Where the text sits (#27222): along its line or arc, and above or in its line, each where the
/// dimension takes it.
fn position_rows(ui: &mut egui::Ui, draft: &mut Draft, context: &Context) {
    if context.text_along {
        let mut labels = vec![
            tr!("ui.drawing_dimension_window.text_centred"),
            tr!("ui.drawing_dimension_window.text_near_left"),
            tr!("ui.drawing_dimension_window.text_near_right"),
            tr!("ui.drawing_dimension_window.text_beyond_left"),
            tr!("ui.drawing_dimension_window.text_beyond_right"),
        ];
        let mut index = ALONG.iter().position(|along| *along == draft.along).unwrap_or_else(|| {
            labels.push(tr!("ui.drawing_dimension_window.text_dragged"));
            ALONG.len()
        });
        let was = index;
        ui_kit::choice_row(ui, tr!("ui.drawing_dimension_window.text_position"), "dimension_window:text_position", &mut index, &labels);
        if index != was
            && let Some(along) = ALONG.get(index)
        {
            draft.along = *along;
        }
    }
    if context.text_line {
        let labels = [
            tr!("ui.drawing_dimension_window.text_line_standard"),
            tr!("ui.drawing_dimension_window.text_line_above"),
            tr!("ui.drawing_dimension_window.text_line_in"),
        ];
        let mut index = LINE.iter().position(|line| *line == draft.text_line).unwrap_or(0);
        let was = index;
        ui_kit::choice_row(ui, tr!("ui.drawing_dimension_window.text_line"), "dimension_window:text_line", &mut index, &labels);
        if index != was
            && let Some(line) = LINE.get(index)
        {
            draft.text_line = *line;
        }
    }
}

/// The Text section: the three parts of the dimension's own text and the symbols put in at the value
/// line's caret.
fn text_fields(ui: &mut egui::Ui, draft: &mut Draft, context: &Context) {
    ui_kit::section_heading(ui, tr!("ui.drawing_dimension_window.text_tab"));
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
        ui_kit::text(ui, tr!("ui.drawing_dimension_window.symbols"), ui_kit::Text::Inline);
        // The symbols every drawing text's palette offers ([`text_symbols::SYMBOLS`]); the GD&T ones follow.
        for &(glyph, name) in super::super::text_symbols::SYMBOLS {
            if ui_kit::button(ui, glyph, ui_kit::Button::Small).on_hover_text(tr(name)).clicked() {
                insert(ui.ctx(), line, &mut draft.line, glyph);
            }
        }
        if ui_kit::button(ui, tr!("ui.drawing_dimension_window.value"), ui_kit::Button::Small).clicked() {
            insert(ui.ctx(), line, &mut draft.line, VALUE_TOKEN);
        }
        let quantity = ui_kit::button(ui, tr!("ui.drawing_dimension_window.quantity"), ui_kit::Button::Small);
        if quantity.on_hover_text(tr!("ui.drawing_dimension_window.quantity_hint")).clicked() {
            insert(ui.ctx(), line, &mut draft.line, QUANTITY_TOKEN);
        }
    });
    // The GD&T symbols (#32090), each drawn as its feature control frame draws it: a click puts in its
    // frame's name (`{position}`), which the sheet draws with the frame's own strokes.
    ui.horizontal_wrapped(|ui| {
        ui_kit::text(ui, tr!("ui.drawing_dimension_window.geometric_characteristics"), ui_kit::Text::Inline);
        for (symbol, laid) in context.symbols {
            let icon = |painter: &egui::Painter, rect: egui::Rect, ink: egui::Color32| super::super::gdt::paint_layout(painter, rect, laid, ink);
            let button = ui_kit::painted_button(ui, super::super::gdt::name(*symbol), &icon, ui_kit::Button::Small);
            crate::scenario::publish_target(&format!("dimension_window:gdt:{}", symbol_name(*symbol)), button.rect);
            if button.clicked() {
                insert(ui.ctx(), line, &mut draft.line, &format!("{{{}}}", symbol_name(*symbol)));
            }
        }
    });
    field(ui, "ui.drawing_dimension_window.notes_below", "below", &mut draft.below, 2);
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
