//! A note's styled text in the note editor (#27221): the text box that shows its styles, and the
//! format bar over it.
//!
//! - **The box** shows the note's text through [`crate::rich_editor`]: each field as one piece named
//!   by its key in brackets, each run in its style (bold, italic, underline, strikethrough, raised or
//!   lowered, its colour, its size relative to the drawing's text).
//! - **The bar** acts on what is selected in the box. With nothing selected, a style chosen is what
//!   the next letters typed take. A button is on only when all of the selection has its style; a size
//!   or colour all of it shares is shown, and a mixed one shows as mixed.
//! - **Paragraph settings** (list, indent, line spacing, alignment) go to every paragraph the
//!   selection touches.
//! - **Symbols** from the drawing symbol list ([`super::text_symbols::SYMBOLS`]) go in at the caret.
//! - **Fields** (the component's, the drawing's and the sheet's) go in at the caret whole, and
//!   stay live.
//!
//! The actions are plain functions on [`Styled`], so each is tested without a window.

use std::ops::Range;

use solidcraft_engine::geom::cell::{Part, Source};
use solidcraft_engine::sketch::{Baseline, List, MAX_INDENT, Paragraph, Rgb, Rich, RunStyle, TextAlign};
use solidcraft_theme::Tokens;

use crate::rich_editor;
use crate::ui_kit::{self, Button};

/// Text heights offered, in sheet millimetres.
pub(super) const SIZES_MM: [f64; 8] = [1.8, 2.5, 3.5, 5.0, 7.0, 10.0, 14.0, 20.0];
/// Line spacings offered, as multiples of the line height.
pub(super) const SPACINGS: [f64; 7] = [1.0, 1.15, 1.25, 1.5, 2.0, 2.5, 3.0];
/// The heights and spacings a typed value is kept within.
const SIZE_RANGE_MM: std::ops::RangeInclusive<f64> = 0.5..=100.0;
const SPACING_RANGE: std::ops::RangeInclusive<f64> = 0.5..=5.0;
/// The drawing text height the box's letters are sized against.
const BOX_TEXT_MM: f64 = 3.5;

/// A note's text as the editor holds it: the rich text, the box's text for it, the style chosen for
/// the next letters (if any), and the box's selection in characters.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Styled {
    pub rich: Rich<Part>,
    pub text: String,
    pub typing: Option<RunStyle>,
    pub selection: Range<usize>,
}

/// How the box names a field: its key in brackets.
pub(super) fn field_name(part: &Part) -> String {
    match part {
        Part::Field { key, .. } => format!("({key})"),
        Part::Text(text) => text.clone(),
    }
}

/// A style the bar turns on and off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Toggle {
    Bold,
    Italic,
    Underline,
    Strike,
    Super,
    Sub,
}

impl Toggle {
    fn is_on(self, style: &RunStyle) -> bool {
        match self {
            Toggle::Bold => style.bold,
            Toggle::Italic => style.italic,
            Toggle::Underline => style.underline,
            Toggle::Strike => style.strike,
            Toggle::Super => style.baseline == Baseline::Super,
            Toggle::Sub => style.baseline == Baseline::Sub,
        }
    }

    fn set(self, style: &mut RunStyle, on: bool) {
        match self {
            Toggle::Bold => style.bold = on,
            Toggle::Italic => style.italic = on,
            Toggle::Underline => style.underline = on,
            Toggle::Strike => style.strike = on,
            Toggle::Super | Toggle::Sub => {
                let wanted = if self == Toggle::Super { Baseline::Super } else { Baseline::Sub };
                style.baseline = if on { wanted } else { Baseline::Normal };
            }
        }
    }
}

impl Default for Styled {
    /// No text yet.
    fn default() -> Styled {
        Styled::of(Rich { paragraphs: Vec::new() })
    }
}

impl Styled {
    /// `rich` shown in the box, nothing selected.
    pub fn of(rich: Rich<Part>) -> Styled {
        let text = rich_editor::shown(&rich, &field_name);
        Styled { rich, text, typing: None, selection: 0..0 }
    }

    /// The styles of what is selected; nothing selected: the style the next letter takes.
    fn styles(&self) -> Vec<RunStyle> {
        if self.selection.is_empty()
            && let Some(typing) = self.typing
        {
            return vec![typing];
        }
        rich_editor::styles_in(&self.rich, &field_name, self.selection.clone())
    }

    /// Whether all of the selection has `toggle`'s style.
    pub fn is_on(&self, toggle: Toggle) -> bool {
        let styles = self.styles();
        !styles.is_empty() && styles.iter().all(|style| toggle.is_on(style))
    }

    /// The one value `read` gives for all of the selection: None when they differ (mixed).
    fn common<T: PartialEq>(&self, read: impl Fn(&RunStyle) -> T) -> Option<T> {
        let mut values = self.styles().into_iter().map(|style| read(&style));
        let first = values.next()?;
        values.all(|value| value == first).then_some(first)
    }

    /// The text height all of the selection shares: Some(None) for the drawing's own, None mixed.
    pub fn size(&self) -> Option<Option<f64>> {
        self.common(|style| style.size_mm)
    }

    /// The colour all of the selection shares: Some(None) for the text's own, None mixed.
    pub fn colour(&self) -> Option<Option<Rgb>> {
        self.common(|style| style.colour)
    }

    /// `change` made to the style of the selection, or with nothing selected to the next letters'.
    fn restyle(&mut self, change: impl Fn(&mut RunStyle)) {
        if self.selection.is_empty() {
            let mut next = self.styles().first().copied().unwrap_or_default();
            change(&mut next);
            self.typing = Some(next);
        } else {
            self.rich = rich_editor::restyle(&self.rich, &field_name, self.selection.clone(), change);
            self.text = rich_editor::shown(&self.rich, &field_name);
        }
    }

    /// `toggle` turned on for all of the selection, or off when all of it has it already.
    pub fn toggle(&mut self, toggle: Toggle) {
        let on = !self.is_on(toggle);
        self.restyle(|style| toggle.set(style, on));
    }

    /// The selection's text height set (None: the drawing's own).
    pub fn set_size(&mut self, size_mm: Option<f64>) {
        self.restyle(|style| style.size_mm = size_mm);
    }

    /// The selection's colour set (None: the text's own).
    pub fn set_colour(&mut self, colour: Option<Rgb>) {
        self.restyle(|style| style.colour = colour);
    }

    /// The paragraphs the selection touches.
    fn paragraphs(&self) -> Vec<&Paragraph<Part>> {
        let range = rich_editor::paragraphs_in(&self.rich, &field_name, self.selection.clone());
        self.rich.paragraphs.iter().skip(range.start).take(range.len()).collect()
    }

    /// The one value `read` gives for every paragraph the selection touches, if they agree.
    pub fn paragraph<T: PartialEq>(&self, read: impl Fn(&Paragraph<Part>) -> T) -> Option<T> {
        let mut values = self.paragraphs().into_iter().map(read);
        let first = values.next()?;
        values.all(|value| value == first).then_some(first)
    }

    fn set_paragraphs(&mut self, change: impl Fn(&mut Paragraph<Part>)) {
        self.rich = rich_editor::set_paragraphs(&self.rich, &field_name, self.selection.clone(), change);
    }

    /// Each paragraph the selection touches made a list of `list` (or none).
    pub fn set_list(&mut self, list: List) {
        self.set_paragraphs(|p| p.list = list);
    }

    /// Each paragraph the selection touches indented by `steps` (back when negative), within
    /// 0..=[`MAX_INDENT`].
    pub fn indent(&mut self, steps: i16) {
        self.set_paragraphs(|p| p.indent = (i16::from(p.indent) + steps).clamp(0, i16::from(MAX_INDENT)) as u8);
    }

    /// Each paragraph the selection touches aligned so (None: as the note is).
    pub fn set_align(&mut self, align: Option<TextAlign>) {
        self.set_paragraphs(|p| p.align = align);
    }

    /// Each paragraph the selection touches spaced so.
    pub fn set_spacing(&mut self, spacing: f64) {
        self.set_paragraphs(|p| p.line_spacing = spacing);
    }

    /// The box edited to read `now`, its caret then at `caret`: the rich text follows it.
    pub fn typed(&mut self, now: &str, caret: usize) {
        let edited = rich_editor::typed(&self.rich, &field_name, now, caret, self.typing);
        self.rich = edited.text;
        self.text = rich_editor::shown(&self.rich, &field_name);
        self.selection = edited.caret..edited.caret;
        self.typing = None;
    }

    /// `symbol` put in place of the selection, the caret after it.
    pub fn insert(&mut self, symbol: &str) {
        let chars: Vec<char> = self.text.chars().collect();
        let (start, end) = (self.selection.start.min(chars.len()), self.selection.end.min(chars.len()));
        let now: String = chars[..start].iter().copied().chain(symbol.chars()).chain(chars[end..].iter().copied()).collect();
        self.typed(&now, start + symbol.chars().count());
    }

    /// `field` put in place of the selection whole, styled as the text before it, the caret after it.
    pub fn insert_field(&mut self, field: Part) {
        let edited = rich_editor::insert_field(&self.rich, &field_name, self.selection.clone(), field);
        self.rich = edited.text;
        self.text = rich_editor::shown(&self.rich, &field_name);
        self.selection = edited.caret..edited.caret;
        self.typing = None;
    }
}

/// The fields the bar offers, by source: each source's name and its keys.
pub(super) const FIELDS: [(Source, &str, &[&str]); 3] = [
    (Source::Component, "component", &solidcraft_engine::doc::drawing::fields::COMPONENT),
    (Source::Drawing, "drawing", &solidcraft_engine::doc::drawing::fields::DRAWING),
    (Source::Sheet, "sheet", &solidcraft_engine::doc::drawing::fields::SHEET),
];

/// How the box draws a run: its letters sized against [`BOX_TEXT_MM`], raised or lowered smaller.
fn format(style: &RunStyle, field: bool, size: f32) -> egui::TextFormat {
    let t = Tokens::get();
    let scale = style.size_mm.map_or(1.0, |mm| (mm / BOX_TEXT_MM).clamp(0.6, 2.0) as f32);
    let shifted = style.baseline != Baseline::Normal;
    let px = size * scale * if shifted { 0.7 } else { 1.0 };
    let font = if style.bold { ui_kit::type_face::bold(px) } else { egui::FontId::proportional(px) };
    let ink = style.colour.map_or(if field { t.accent } else { t.form_ink }, |Rgb([r, g, b])| egui::Color32::from_rgb(r, g, b));
    let line = |on: bool| if on { egui::Stroke::new(1.0, ink) } else { egui::Stroke::NONE };
    egui::TextFormat {
        font_id: font,
        color: ink,
        italics: style.italic,
        underline: line(style.underline),
        strikethrough: line(style.strike),
        valign: match style.baseline {
            Baseline::Super => egui::Align::TOP,
            Baseline::Sub => egui::Align::BOTTOM,
            Baseline::Normal => egui::Align::Center,
        },
        background: if field { t.accent_soft } else { egui::Color32::TRANSPARENT },
        ..Default::default()
    }
}

/// The box's text laid out in its styles: `spans` when `text` is the text they are for, else plain.
fn layout(text: &str, shown: &str, spans: &[rich_editor::Span], size: f32, wrap: f32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = wrap;
    if text != shown {
        job.append(text, 0.0, format(&RunStyle::default(), false, size));
        return job;
    }
    let bytes: Vec<usize> = text.char_indices().map(|(at, _)| at).chain([text.len()]).collect();
    let byte = |c: usize| bytes.get(c).copied().unwrap_or(text.len());
    for span in spans {
        job.append(&text[byte(span.chars.start)..byte(span.chars.end)], 0.0, format(&span.style, span.field, size));
    }
    job
}

/// The note's text in a box that shows its styles; the selection is read back into `styled`.
pub(super) fn text_box(ui: &mut egui::Ui, id: egui::Id, styled: &mut Styled) -> egui::Response {
    let size = Tokens::get().font_label;
    let shown = styled.text.clone();
    let spans = rich_editor::spans(&styled.rich, &field_name);
    let mut layouter =
        |ui: &egui::Ui, text: &dyn egui::TextBuffer, wrap: f32| ui.fonts_mut(|f| f.layout_job(layout(text.as_str(), &shown, &spans, size, wrap)));
    let mut now = styled.text.clone();
    let output = egui::TextEdit::multiline(&mut now).id(id).desired_rows(4).desired_width(f32::INFINITY).layouter(&mut layouter).show(ui);
    let range = output.cursor_range.map(|r| {
        let (a, b) = (r.primary.index.0, r.secondary.index.0);
        a.min(b)..a.max(b)
    });
    if output.response.changed() {
        let caret = range.as_ref().map_or(now.chars().count(), |r| r.end);
        styled.typed(&now, caret);
        // The box shows the rich text's own text (a field taken whole), the caret where it lands.
        let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
        state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(styled.selection.end))));
        egui::TextEdit::store_state(ui.ctx(), id, state);
    } else if let Some(range) = range
        && range != styled.selection
    {
        styled.selection = range;
        styled.typing = None;
    }
    output.response.response
}

/// One toggle button of the bar: `mark` on it, `name` its tooltip, selected while on.
fn toggle_button(ui: &mut egui::Ui, styled: &mut Styled, toggle: Toggle, mark: &str, name: &str, target: &str) {
    let on = styled.is_on(toggle);
    let response = ui_kit::button(ui, mark, if on { Button::SmallSelected } else { Button::Small }).on_hover_text(name);
    crate::scenario::publish_rect(target, response.rect);
    if response.clicked() {
        styled.toggle(toggle);
    }
}

/// The format bar: character styles, size, colour, symbols; then list, indent, spacing and
/// paragraph alignment.
pub(super) fn bar(ui: &mut egui::Ui, styled: &mut Styled) {
    ui.horizontal_wrapped(|ui| {
        let toggles = [
            (Toggle::Bold, "ui.drawing_note.format.bold_mark", "ui.drawing_note.format.bold", "drawing:note:format:bold"),
            (Toggle::Italic, "ui.drawing_note.format.italic_mark", "ui.drawing_note.format.italic", "drawing:note:format:italic"),
            (Toggle::Underline, "ui.drawing_note.format.underline_mark", "ui.drawing_note.format.underline", "drawing:note:format:underline"),
            (Toggle::Strike, "ui.drawing_note.format.strike_mark", "ui.drawing_note.format.strike", "drawing:note:format:strike"),
            (Toggle::Super, "ui.drawing_note.format.super_mark", "ui.drawing_note.format.super", "drawing:note:format:super"),
            (Toggle::Sub, "ui.drawing_note.format.sub_mark", "ui.drawing_note.format.sub", "drawing:note:format:sub"),
        ];
        for (toggle, mark, name, target) in toggles {
            toggle_button(ui, styled, toggle, solidcraft_ui_text::tr_by_id(mark), solidcraft_ui_text::tr_by_id(name), target);
        }
        ui.separator();
        // Size: the shared height, the drawing's own when none is set; a mixed selection says so.
        let shared = styled.size();
        let mut size = shared.flatten().unwrap_or(BOX_TEXT_MM);
        let combo = ui_kit::ValueCombo::new("drawing:note:format:size", &SIZES_MM)
            .range(SIZE_RANGE_MM)
            .suffix(" mm")
            .width(84.0)
            .hover(tr!("ui.drawing_note.format.size"))
            .show(ui, &mut size);
        if combo.changed() {
            styled.set_size(Some(size));
        }
        if shared.is_none() {
            ui_kit::text(ui, tr!("ui.drawing_note.format.mixed"), ui_kit::Text::Note("drawing_note_format_mixed"));
        }
        // Colour: the shared colour, black for the text's own; Default takes a set colour away.
        let mut rgb = styled.colour().flatten().map_or([0, 0, 0], |Rgb(c)| c);
        let picked = egui::color_picker::color_edit_button_srgb(ui, &mut rgb).on_hover_text(tr!("ui.drawing_note.format.colour"));
        crate::scenario::publish_rect("drawing:note:format:colour", picked.rect);
        if picked.changed() {
            styled.set_colour(Some(Rgb(rgb)));
        }
        let default = ui_kit::button(ui, tr!("ui.drawing_note.format.colour_default"), Button::Small);
        crate::scenario::publish_rect("drawing:note:format:colour_default", default.rect);
        if default.clicked() {
            styled.set_colour(None);
        }
        ui.separator();
        let symbols = ui.menu_button(tr!("ui.drawing_note.format.symbols_mark"), |ui| {
            for (i, (symbol, key)) in super::text_symbols::SYMBOLS.iter().enumerate() {
                let item = ui.button(format!("{symbol}  {}", solidcraft_ui_text::tr_by_id(key)));
                crate::scenario::publish_rect(&format!("drawing:note:format:symbol:{i}"), item.rect);
                if item.clicked() {
                    styled.insert(symbol);
                    ui.close();
                }
            }
        });
        crate::scenario::publish_rect("drawing:note:format:symbols", symbols.response.rect);
        symbols.response.on_hover_text(tr!("ui.drawing_note.format.symbols"));
        let fields = ui.menu_button(tr!("ui.drawing_note.format.fields"), |ui| {
            for (source, name, keys) in FIELDS {
                let group = ui.menu_button(solidcraft_ui_text::tr_by_id(&format!("ui.drawing_note.format.field.{name}")), |ui| {
                    for key in keys {
                        let item = ui.button(solidcraft_ui_text::tr_by_id(&format!("ui.drawing_note.format.field.{name}.{key}")));
                        crate::scenario::publish_rect(&format!("drawing:note:format:field:{name}:{key}"), item.rect);
                        if item.clicked() {
                            styled.insert_field(Part::Field { source, key: (*key).into(), format: Default::default() });
                            ui.close();
                        }
                    }
                });
                crate::scenario::publish_rect(&format!("drawing:note:format:field:{name}"), group.response.rect);
            }
        });
        crate::scenario::publish_rect("drawing:note:format:fields", fields.response.rect);
        fields.response.on_hover_text(tr!("ui.drawing_note.format.fields_hint"));
    });
    ui.horizontal_wrapped(|ui| {
        // Lists: none, bullets, numbers, letters, for each paragraph the selection touches.
        const LISTS: [(List, &str, &str); 4] = [
            (List::None, "ui.drawing_note.format.list_none", "drawing:note:format:list:none"),
            (List::Bullet, "ui.drawing_note.format.list_bullet", "drawing:note:format:list:bullet"),
            (List::Number, "ui.drawing_note.format.list_number", "drawing:note:format:list:number"),
            (List::Letter, "ui.drawing_note.format.list_letter", "drawing:note:format:list:letter"),
        ];
        let labels = LISTS.map(|(_, key, _)| solidcraft_ui_text::tr_by_id(key));
        let targets = LISTS.map(|(.., target)| target);
        let shown = styled.paragraph(|p| p.list).and_then(|list| LISTS.iter().position(|(one, ..)| *one == list));
        let mut index = shown.unwrap_or(usize::MAX);
        ui_kit::segmented(ui, &mut index, &labels, ui_kit::Segments { targets: &targets, ..Default::default() });
        if Some(index) != shown
            && let Some((list, ..)) = LISTS.get(index)
        {
            styled.set_list(*list);
        }
        for (steps, mark, name, target) in [
            (-1, "ui.drawing_note.format.indent_less_mark", "ui.drawing_note.format.indent_less", "drawing:note:format:indent_less"),
            (1, "ui.drawing_note.format.indent_more_mark", "ui.drawing_note.format.indent_more", "drawing:note:format:indent_more"),
        ] {
            let button = ui_kit::button(ui, solidcraft_ui_text::tr_by_id(mark), Button::Small).on_hover_text(solidcraft_ui_text::tr_by_id(name));
            crate::scenario::publish_rect(target, button.rect);
            if button.clicked() {
                styled.indent(steps);
            }
        }
        ui.separator();
        let mut spacing = styled.paragraph(|p| p.line_spacing).unwrap_or(1.0);
        let combo = ui_kit::ValueCombo::new("drawing:note:format:spacing", &SPACINGS)
            .range(SPACING_RANGE)
            .suffix("×")
            .width(72.0)
            .hover(tr!("ui.drawing_note.format.spacing"))
            .show(ui, &mut spacing);
        if combo.changed() {
            styled.set_spacing(spacing);
        }
        ui.separator();
        // Paragraph alignment within the note; none: as the note is aligned.
        const ALIGNS: [(Option<TextAlign>, &str, &str); 4] = [
            (None, "ui.drawing_note.format.align_note", "drawing:note:format:align:note"),
            (Some(TextAlign::Left), "ui.drawing_note.align_left", "drawing:note:format:align:left"),
            (Some(TextAlign::Center), "ui.drawing_note.align_centre", "drawing:note:format:align:centre"),
            (Some(TextAlign::Right), "ui.drawing_note.align_right", "drawing:note:format:align:right"),
        ];
        let labels = ALIGNS.map(|(_, key, _)| solidcraft_ui_text::tr_by_id(key));
        let targets = ALIGNS.map(|(.., target)| target);
        let shown = styled.paragraph(|p| p.align).and_then(|align| ALIGNS.iter().position(|(one, ..)| *one == align));
        let mut index = shown.unwrap_or(usize::MAX);
        ui_kit::segmented(ui, &mut index, &labels, ui_kit::Segments { targets: &targets, ..Default::default() });
        if Some(index) != shown
            && let Some((align, ..)) = ALIGNS.get(index)
        {
            styled.set_align(*align);
        }
    });
}

#[cfg(test)]
#[path = "note_format_tests.rs"]
mod tests;
