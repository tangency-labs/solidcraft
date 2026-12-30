//! Metrics elements for dense cards; see `docs/ui-kit.md` for tokens and usage.
use super::layout::FORM;
use egui::Ui;
use solidcraft_theme::Tokens;

/// Row height for controls. Tokens: `control_height`.
pub fn row_height() -> f32 {
    Tokens::get().control_height
}

/// The size of the icons in the ribbon and the Browser, on top of the interface scale: 100 % is the
/// design's own size, the default. What holds the icons, and so their click areas, grows with them;
/// text keeps its size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IconScale(u16);

impl Default for IconScale {
    fn default() -> Self {
        Self(100)
    }
}

impl IconScale {
    /// The scales offered (1 = 100 %).
    pub const RANGE: std::ops::RangeInclusive<f32> = 1.0..=2.0;

    /// `scale` to the nearest percent, within [`Self::RANGE`]; the default when it is no number.
    pub fn new(scale: f32) -> Self {
        if scale.is_finite() { Self((scale.clamp(*Self::RANGE.start(), *Self::RANGE.end()) * 100.0).round() as u16) } else { Self::default() }
    }

    /// `points` at this scale.
    pub fn of(self, points: f32) -> f32 {
        points * f32::from(self.0) / 100.0
    }

    /// How many points larger than at 100 % something `points` large is.
    pub fn more(self, points: f32) -> f32 {
        points * f32::from(self.0.saturating_sub(100)) / 100.0
    }
}

/// Feature heading height. Tokens: `form_header_height`.
pub fn header_height() -> f32 {
    Tokens::get().form_header_height
}

/// Sanitize an input dimension. Tokens: `none`.
pub fn dimension(value: f32) -> f32 {
    if value.is_finite() { value.max(0.0) } else { 0.0 }
}

/// A table column's header-width basis, as a multiple of `form_label_width`.
pub(super) const TABLE_COLUMN_BASIS: f32 = 3.2;

/// Share of a row given to the name in `label_actions`.
pub(super) const LABEL_ACTIONS_SHARE: f32 = 0.45;

/// Widest a label column may grow, as a multiple of `form_label_width`.
const LABEL_COLUMN_MAX: f32 = 1.6;

/// A label as drawn: the leading indent kept, the text itself translated (a nested row such as
/// `"  Of"` lines up under the one above and still translates). Measuring (`label_width`) and the
/// row label (`sized_row`) both prepare their text with this, so a label is translated exactly
/// once and the label column and the captions line up on the same text.
pub(super) fn indented_label(text: &str) -> String {
    let indent = text.len() - text.trim_start().len();
    format!("{}{}", &text[..indent], solidcraft_ui_text::tr_label(text.trim_start()))
}

/// Measured width of a label in the form label font. Tokens: `font_label, dialog_label`.
pub(super) fn label_width(ui: &Ui, text: &str) -> f32 {
    let t = Tokens::get();
    ui.painter().layout_no_wrap(indented_label(text), egui::FontId::proportional(t.font_label), t.dialog_label).size().x.ceil()
}

/// Minimum content widths for table controls, including their token/native control metrics.
pub struct ContentWidth;

impl ContentWidth {
    /// Width of native tabular text (`Text::MonoInline`) in the body font.
    pub fn monospace(ui: &Ui, text: &str) -> f32 {
        let t = Tokens::get();
        ui.painter().layout_no_wrap(text.to_owned(), egui::FontId::monospace(t.font_body), t.form_ink).size().x.ceil()
    }

    pub fn label(ui: &Ui, text: &str) -> f32 {
        label_width(ui, text)
    }

    /// Width of a strong configuration name, using the same font as its table cell.
    pub fn name(ui: &Ui, text: &str) -> f32 {
        let t = Tokens::get();
        ui.painter().layout_no_wrap(text.to_owned(), crate::type_face::semibold(t.font_label), t.form_ink).size().x.ceil()
    }

    /// Width of a grid text cell showing `text` in full: the cell's own font and insets.
    pub fn cell_text(ui: &Ui, text: &str) -> f32 {
        let t = Tokens::get();
        ui.painter().layout_no_wrap(text.to_owned(), super::grid::cell_font(), t.form_ink).size().x.ceil() + 2.0 * t.form_inset
    }

    pub fn button(ui: &Ui, label: &str) -> f32 {
        label_width(ui, label) + 2.0 * ui.spacing().button_padding.x
    }

    pub fn dropdown(ui: &Ui, options: &[&str]) -> f32 {
        let text = options.iter().map(|text| label_width(ui, text)).fold(0.0, f32::max);
        text + 2.0 * ui.spacing().button_padding.x + ui.spacing().icon_width + ui.spacing().icon_spacing
    }
}

/// Width of a table header column, measured directly: it never touches the form's shared label-column state.
/// Tokens: `form_label_width, font_label, dialog_label, space_4`.
pub(super) fn header_column(ui: &Ui, text: &str) -> f32 {
    let t = Tokens::get();
    let base = t.form_label_width;
    (label_width(ui, text) + t.space_4).clamp(base, base * LABEL_COLUMN_MAX).min(base * TABLE_COLUMN_BASIS * 0.5)
}

/// Base label column width for a row of `row_width` before any growth: wide manager and wide
/// feature cards use the approved 104 pt column; compact cards use `form_label_width`.
pub(super) fn base_label_width(row_width: f32) -> f32 {
    let t = Tokens::get();
    if row_width >= t.form_card_width + t.space_24 * 2.0 { t.form_label_width + t.space_24 + t.space_10 } else { t.form_label_width }
}

/// Label/control gutter for a row of `row_width` before any growth.
pub(super) fn base_label_gap(row_width: f32) -> f32 {
    let t = Tokens::get();
    if row_width >= t.form_card_width + t.space_24 * 2.0 { t.space_10 } else { t.space_8 }
}

/// Allocate exactly one control-height row. Long labels elide; controls cannot widen the card.
/// The design's label column is `form_label_width` wide; a dialog with longer labels widens the
/// column for all of its rows (up to 1.6 times that), so the controls still line up and labels
/// are not elided. The widest label of the last pass sizes the column, so it shrinks again a
/// frame after the long rows go away. A label wider than those of the rows above it in the same
/// pass (a window's first frame) has the pass run again where egui's pass budget allows, so the
/// rows do not show out of line.
/// Shared label width, capped at 1.6x. Tokens: `form_label_width, font_label, dialog_label, space_4`.
pub(super) fn label_column(ui: &Ui, text: &str, row_width: f32) -> f32 {
    if let Some(width) = ui.stack().iter().find_map(|node| node.tags().get_downcast::<f32>(super::layout::FIXED_LABEL)) {
        return width.min(row_width * 0.6);
    }
    let t = Tokens::get();
    let form_node = ui.stack().iter().find(|node| node.tags().contains(FORM));
    // Only the row's own form grows the card: a nested `scope` card (a reference card) has its own
    // labels, and publishing those under the outer card's key would change it on every pass.
    let grow = form_node.and_then(|node| node.tags().get_downcast::<super::layout::GrowLabel>(super::layout::GROW_LABEL)).copied();
    // Decide narrow vs wide once from the card's width before growth so widening a card never
    // shifts its own baseline while wide dialogs keep their 104 pt column.
    let base = base_label_width(grow.map_or(row_width, |grow| grow.base_row_width));
    let natural = label_width(ui, text);
    // The widest label the form's rows above this one were given room for in this pass; None
    // for its first row of the pass.
    let mut above = None;
    let widest = match form_node.map(|node| node.unique_id) {
        Some(form) => {
            let key = form.with("label_column");
            let pass = ui.ctx().cumulative_pass_nr();
            let (current, previous) = match ui.ctx().data(|d| d.get_temp::<(u64, f32, f32)>(key)) {
                Some((seen, current, previous)) if seen == pass => {
                    above = Some(current.max(previous));
                    (current, previous)
                }
                Some((seen, current, _)) if seen + 1 == pass => (0.0, current),
                _ => (0.0, 0.0),
            };
            let current = current.max(natural);
            ui.ctx().data_mut(|d| d.insert_temp(key, (pass, current, previous)));
            current.max(previous)
        }
        None => natural,
    };
    let column = |widest: f32| {
        let needed = widest + t.space_4;
        if grow.is_some() { needed.max(base).min(row_width * 0.7) } else { needed.clamp(base, base * LABEL_COLUMN_MAX).min(row_width * 0.5) }
    };
    // #32529: this label widens the column, but the rows above it are already laid out with
    // the narrower one (a new window's first frame: Move's Object, Selection and Move Type
    // boxes stood wider than its number fields). The pass runs again with the wider column.
    if above.is_some_and(|above| column(widest) - column(above) > 0.5) {
        ui.ctx().request_discard("form label column grew below its first rows");
    }
    if let Some(grow) = grow {
        let key = grow.key;
        // A growing card (#10620): labels up to the ordinary 1.6x cap keep the design's card
        // width; a longer label grows the column past the cap, and the extra the card must
        // gain is published under `key` so the card widens by the same amount and the
        // control column keeps its design width.
        let needed_label = (widest + t.space_4).max(base);
        let extra = (needed_label - base * LABEL_COLUMN_MAX).max(0.0);
        let previous = ui.ctx().data(|d| d.get_temp::<f32>(key)).unwrap_or(0.0);
        if (extra - previous).abs() > 0.5 {
            ui.ctx().request_discard("dialog label column width");
        }
        let pass = ui.ctx().cumulative_pass_nr();
        ui.ctx().data_mut(|d| {
            d.insert_temp(key, extra);
            d.insert_temp(super::Panel::label_needed_key(key), (pass, needed_label));
        });
    }
    column(widest)
}

#[cfg(test)]
#[path = "metrics_tests.rs"]
mod tests;

/// Row density for [`crate::table_custom`] and [`crate::Grid`]: `Regular` leaves `space_8` around
/// each row's controls ([`table_row_height`]); `Compact` drops that extra height for long lists
/// ([`compact_table_row_height`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TableDensity {
    #[default]
    Regular,
    Compact,
}

impl TableDensity {
    /// Row height for this density. Tokens: `control_height`, `space_8`.
    pub fn row_height(self) -> f32 {
        match self {
            TableDensity::Regular => table_row_height(),
            TableDensity::Compact => compact_table_row_height(),
        }
    }
}

/// Table rows leave four points above/below the shared control. Tokens: control_height, space_8.
pub fn table_row_height() -> f32 {
    Tokens::get().control_height + Tokens::get().space_8
}

/// Compact table rows drop the extra `space_8` for dense long lists. Tokens: `control_height`.
pub fn compact_table_row_height() -> f32 {
    Tokens::get().control_height
}

/// Label/control gutter for the same responsive form grid as label_column.
pub(super) fn label_gap(ui: &Ui, width: f32) -> f32 {
    let t = Tokens::get();
    if ui.stack().iter().any(|node| node.tags().contains(super::layout::FIXED_LABEL)) {
        t.space_14
    } else {
        let basis = ui
            .stack()
            .iter()
            .find_map(|node| node.tags().get_downcast::<super::layout::GrowLabel>(super::layout::GROW_LABEL))
            .map_or(width, |grow| grow.base_row_width);
        base_label_gap(basis)
    }
}
