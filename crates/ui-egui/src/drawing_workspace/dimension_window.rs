//! A dimension's Edit Dimension window (#32090): its text round the measured number (notes above and
//! below the number's line, and the words before and after the number on it), its text height, the
//! gap between its text and its line, where its text sits (#27222) and its decimals, with a preview of the dimension as OK would
//! leave it. Hosted like the revision table's window ([`super::table_window`]): the kit's centred
//! card, in the app window it opened in.
//!
//! The state is apart from the looks: a [`Draft`] of the fields, the one `drawing.dimension.edit` it
//! makes ([`command`]), and the preview, worked out again only when the draft or the design changes.
//! The fields' layout is one function in [`layout`], which reads and writes the draft alone.
//!
//! Notes above and below stay in the dimension's own text, as lines round the line that holds
//! `{value}`: the text is the one place they are kept, and the sheet draws it as it is. A chain or
//! a set has no text: each of its members shows its own number, and the window edits what they share.
use serde_json::{Value, json};
use solidcraft_engine::doc::drawing::dimension::{self as dim, MAX_DECIMALS, MAX_TEXT_BYTES, TextAlong, TextLine, TextPlace, VALUE_TOKEN};
use solidcraft_engine::doc::ids;
use solidcraft_engine::drawing_dimension_paper::{self as paper, GAP_MM};
use solidcraft_engine::geom::gdt::{self, Characteristic};

use crate::drawing_sheet_page::Marks;
use crate::{SolveApp, ui_kit};

mod layout;

const EDIT: &str = "drawing.dimension.edit";
/// How finely the preview's curves are flattened, in paper millimetres: as a placing tool's preview.
const PREVIEW_TOLERANCE_MM: f64 = 0.01;

/// What the window can change, apart from how it shows it: the three parts of the dimension's text,
/// its text height and the gap between its text and its line in millimetres, and its decimals.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Draft {
    /// Lines of notes above the number's line.
    pub(super) above: ui_kit::TokenText,
    /// The line with the measured number (`{value}`) and the words before and after it, or the
    /// whole text when it shows no number.
    pub(super) line: ui_kit::TokenText,
    /// Lines of notes below the number's line.
    pub(super) below: ui_kit::TokenText,
    pub(super) text_height: f64,
    /// The gap between the text and its line: the usual one ([`GAP_MM`]) until [`Draft::with_gap`].
    pub(super) gap: f64,
    /// A whole number of decimals; a field's in-between value rounds ([`whole_decimals`]).
    pub(super) decimals: f64,
    /// Where its text sits along its line or arc (#27222): the middle until [`Draft::with_position`].
    pub(super) along: Along,
    /// Whether its text stands above its line or in it, or as its standard sets them (#27222).
    pub(super) text_line: Option<TextLine>,
}

/// Where a dimension's text sits along its line or arc, as the window offers it (#27222).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Along {
    /// In the middle.
    Middle,
    /// Near or beyond an end.
    End(TextAlong),
    /// At a place of its own, dragged there: shown, never picked.
    Dragged,
}

impl Draft {
    /// The draft with the gap `gap` between its text and its line.
    fn with_gap(self, gap: f64) -> Draft {
        Draft { gap, ..self }
    }

    /// The draft with its text at `along` its line, above or in it as `text_line` says.
    fn with_position(self, along: Along, text_line: Option<TextLine>) -> Draft {
        Draft { along, text_line, ..self }
    }

    /// The draft of a dimension whose text is `text` (`{value}` alone when it has none of its own).
    /// Each part holds as a token what the dimension's text does: `{value}`, `{qty}` and each field
    /// its sheet has ([`dim::is_text_token`]).
    fn of(text: &str, text_height: f64, decimals: u8) -> Draft {
        let lines: Vec<&str> = text.split('\n').collect();
        let part = |lines: &[&str]| ui_kit::TokenText::ruled(&lines.join("\n"), dim::is_text_token, MAX_TEXT_BYTES);
        let (above, line, below) = match lines.iter().position(|line| dim::text_shows_value(line)) {
            Some(at) => {
                let (above, rest) = lines.split_at(at);
                // The line found is the first of `rest`, which is never empty.
                let (line, below) = rest.split_at(rest.len().min(1));
                (part(above), part(line), part(below))
            }
            None => (part(&[]), part(lines.as_slice()), part(&[])),
        };
        Draft { above, line, below, text_height, gap: GAP_MM, decimals: f64::from(decimals), along: Along::Middle, text_line: None }
    }

    /// The dimension's text: the parts that hold anything, a line apart.
    pub(super) fn text(&self) -> String {
        [&self.above, &self.line, &self.below].iter().map(|part| part.text()).filter(|part| !part.is_empty()).collect::<Vec<_>>().join("\n")
    }
}

/// `decimals` as the whole number of decimals it rounds to, within what a dimension shows.
fn whole_decimals(decimals: f64) -> u8 {
    // A float cast saturates, and NaN casts to 0.
    decimals.round().clamp(0.0, f64::from(MAX_DECIMALS)) as u8
}

/// The one `drawing.dimension.edit` that takes `dimension` from `saved` to `draft`: only what
/// changed. None when nothing did.
fn command(dimension: u64, saved: &Draft, draft: &Draft) -> Option<Value> {
    let mut set = serde_json::Map::new();
    let text = draft.text();
    if text != saved.text() {
        set.insert("override_text".into(), json!(dim::own_text(&text)));
    }
    let decimals = whole_decimals(draft.decimals);
    if decimals != whole_decimals(saved.decimals) {
        set.insert("decimals".into(), json!(decimals));
    }
    if draft.text_height.is_finite() && (draft.text_height - saved.text_height).abs() > 1e-9 {
        set.insert("text_height".into(), json!(draft.text_height));
    }
    if draft.gap.is_finite() && (draft.gap - saved.gap).abs() > 1e-9 {
        set.insert("text_gap_mm".into(), json!(draft.gap));
    }
    // The middle takes a dragged text back to it, or a text near or beyond an end off that end.
    match draft.along {
        _ if draft.along == saved.along => {}
        Along::Middle if saved.along == Along::Dragged => {
            set.insert("text".into(), json!(TextPlace::Centred));
        }
        Along::Middle => {
            set.insert("text_along".into(), Value::Null);
        }
        Along::End(along) => {
            set.insert("text_along".into(), json!(along));
        }
        Along::Dragged => {}
    }
    if draft.text_line != saved.text_line {
        set.insert("text_line".into(), json!(draft.text_line));
    }
    (!set.is_empty()).then(|| json!({"dimension": ids::encode(dimension), "set": set}))
}

/// What the window shows read only, beside the draft.
struct Read {
    saved: Draft,
    /// The decimals its ± or limits tolerance is written with, if it has one.
    tolerance_decimals: Option<u8>,
    /// Whether it has a text of its own: a chain's or a set's members each show their own number.
    own_text: bool,
    /// Whether its text keeps a gap of its own from its line: an ordinate set's numbers don't.
    text_gap: bool,
    /// Whether its text can stand near or beyond an end: a linear dimension's or an angle's.
    text_along: bool,
    /// Whether its text can stand above its line or in it as it chooses: a linear dimension's.
    text_line: bool,
}

/// Dimension `dimension` of the open drawing as the window reads it, a chain or a set as a whole
/// (its members share its text height, gap and decimals). None when there is no such dimension.
fn read(app: &SolveApp, dimension: u64) -> Option<Read> {
    let drawing = app.session.drawing("drawing.inspect").ok()?;
    let d = drawing.dimension(dimension)?;
    let height = paper::text_height_mm(drawing, d);
    let along = match (d.text, d.text_along) {
        (TextPlace::At(_), _) => Along::Dragged,
        (TextPlace::Centred, Some(along)) => Along::End(along),
        (TextPlace::Centred, None) => Along::Middle,
    };
    let saved = Draft::of(d.override_text.as_deref().unwrap_or(VALUE_TOKEN), height, d.decimals)
        .with_gap(paper::text_gap_mm(d))
        .with_position(along, d.text_line);
    let tolerance_decimals = dim::tolerance_decimals(d, app.session.doc.drawing_units(drawing));
    Some(Read {
        saved,
        tolerance_decimals,
        own_text: d.kind.takes_text(),
        text_gap: d.kind.takes_text_gap(),
        text_along: d.kind.takes_text_along(),
        text_line: d.kind.takes_text_line(),
    })
}

/// Whether a double-click on dimension `dimension` opens the window, as it can't edit the text where
/// it is drawn: its own text has several lines, or it has none (a chain's or a set's members each
/// show their own number).
pub(crate) fn opens_on_double_click(app: &SolveApp, dimension: u64) -> bool {
    let Some(d) = app.session.drawing("drawing.inspect").ok().and_then(|drawing| drawing.dimension(dimension)) else { return false };
    !d.kind.takes_text() || d.override_text.as_deref().is_some_and(|text| text.contains('\n'))
}

/// The preview of a draft: the dimension alone as the draft's edit would draw it, or why the edit
/// is refused. Kept for the draft and the design it was worked out for.
struct Preview {
    draft: Draft,
    revision: u64,
    shown: Result<(solidcraft_engine::geom::paper::Scene, Marks), String>,
}

/// The open window: whose dimension, in which app window, what it saved and what it holds now.
pub(super) struct DimensionWindow {
    /// The design and drawing the dimension is on: the window closes when either goes.
    owner: (u64, u64),
    dimension: u64,
    window: solidcraft_views::WindowId,
    /// The design's revision `read` was taken at.
    revision: u64,
    read: Read,
    draft: Draft,
    preview: Option<Preview>,
    /// Why the last Apply or OK was refused, until the draft changes.
    refused: Option<(Draft, String)>,
    /// The GD&T symbols the window puts in, each laid out once as its feature control frame draws it.
    symbols: Vec<(Characteristic, gdt::Layout)>,
}

/// Open dimension `dimension`'s window, finishing an open sketch first as every editor does. A
/// member of a chain or a set opens the window of the whole chain or set, without the text it doesn't
/// have.
pub(crate) fn open(app: &mut SolveApp, dimension: u64) {
    let Some(read) = read(app, dimension) else { return };
    let Some(drawing) = app.session.open_drawing else { return };
    if !super::prepare_editor_with(app, EDIT, &json!({"dimension": ids::encode(dimension), "set": {}})) {
        return;
    }
    // One editor of the dimension at a time: the right panel gives way to the window.
    super::close_panel(app);
    app.drawing_workspace.dimension_window = Some(DimensionWindow {
        owner: (app.session.uid, drawing),
        dimension,
        window: app.view_windows.current_window(),
        revision: app.session.revision,
        draft: read.saved.clone(),
        read,
        preview: None,
        refused: None,
        symbols: Characteristic::ALL.iter().filter_map(|&c| Some((c, gdt::symbol(c, gdt::Style::default()).ok()?))).collect(),
    });
}

/// Whether the window is open in this app window: it then takes Esc ([`crate::toolbar`]), after a
/// list it opened, which takes it first.
pub(crate) fn editing(app: &SolveApp) -> bool {
    super::active(app) && app.drawing_workspace.dimension_window.as_ref().is_some_and(|open| open.window == app.view_windows.current_window())
}

/// The preview of the open window's draft, for a test to compare with what OK draws.
#[cfg(test)]
pub(crate) fn preview(app: &SolveApp) -> Option<Result<&solidcraft_engine::geom::paper::Scene, &str>> {
    let preview = app.drawing_workspace.dimension_window.as_ref()?.preview.as_ref()?;
    Some(preview.shown.as_ref().map(|(scene, _)| scene).map_err(String::as_str))
}

/// The open window, if any.
pub(super) fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut open) = app.drawing_workspace.dimension_window.take() else { return };
    // Another window's frame leaves it as it is; leaving the Drawing workspace closes it.
    if open.window != app.view_windows.current_window() {
        app.drawing_workspace.dimension_window = Some(open);
        return;
    }
    if !super::active(app) || app.session.open_drawing.is_none_or(|drawing| open.owner != (app.session.uid, drawing)) {
        return;
    }
    // A change made elsewhere (an undo, another editor): what the draft left as it was follows it.
    if open.revision != app.session.revision {
        let Some(now) = read(app, open.dimension) else { return };
        follow(&mut open.draft, &open.read.saved, &now.saved);
        open.read = now;
        open.revision = app.session.revision;
    }
    refresh_preview(app, &mut open);
    let refused = open.refused.as_ref().filter(|(draft, _)| *draft == open.draft).map(|(_, why)| why.as_str());
    let preview = open.preview.as_ref().map(|preview| preview.shown.as_ref().map(|(_, marks)| marks).map_err(String::as_str));
    let context = layout::Context {
        id: egui::Id::unique(("sc_drawing_dimension_window", open.dimension)),
        changed: open.draft != open.read.saved,
        tolerance_decimals: open.read.tolerance_decimals,
        own_text: open.read.own_text,
        text_gap: open.read.text_gap,
        text_along: open.read.text_along,
        text_line: open.read.text_line,
        preview,
        refused,
        symbols: &open.symbols,
    };
    let title = tr!("ui.drawing_dimension_window.title");
    let icon = solidcraft_engine::find_command(EDIT).map_or("", |c| c.icon);
    let (ok, cancel, apply) = (tr!("ui.heading_ok"), tr!("ui.cancel"), tr!("ui.apply"));
    let mut asked = None;
    let mut draft = open.draft.clone();
    let (closed, action) = ui_kit::Window::new(context.id, icon, title)
        .cards(2.0)
        .fields()
        .actions(ok, cancel, Some(apply))
        .apply_enabled(context.changed)
        .show(ctx, true, |ui| asked = layout::layout(ui, &mut draft, &context));
    open.draft = draft;
    if asked == Some(layout::Action::Revert) {
        open.draft = open.read.saved.clone();
    }
    match action {
        ui_kit::Action::Ok | ui_kit::Action::Apply => {
            if send(app, &mut open) && action == ui_kit::Action::Ok {
                return;
            }
        }
        // Cancel, its Esc and the header's close send nothing.
        ui_kit::Action::Cancel => {
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
            return;
        }
        _ if closed => return,
        _ => {}
    }
    app.drawing_workspace.dimension_window = Some(open);
}

/// `draft` after the dimension changed elsewhere from `was` to `now`: each field the draft left as
/// it was takes the dimension's new value, and each it changed keeps what was typed.
fn follow(draft: &mut Draft, was: &Draft, now: &Draft) {
    fn take<T: PartialEq + Clone>(field: &mut T, was: &T, now: &T) {
        if *field == *was {
            *field = now.clone();
        }
    }
    take(&mut draft.above, &was.above, &now.above);
    take(&mut draft.line, &was.line, &now.line);
    take(&mut draft.below, &was.below, &now.below);
    take(&mut draft.text_height, &was.text_height, &now.text_height);
    take(&mut draft.gap, &was.gap, &now.gap);
    take(&mut draft.decimals, &was.decimals, &now.decimals);
    take(&mut draft.along, &was.along, &now.along);
    take(&mut draft.text_line, &was.text_line, &now.text_line);
}

/// The preview of `open`'s draft, worked out again only when the draft or the design changed since.
fn refresh_preview(app: &SolveApp, open: &mut DimensionWindow) {
    let revision = app.session.revision;
    if open.preview.as_ref().is_some_and(|preview| preview.draft == open.draft && preview.revision == revision) {
        return;
    }
    let request =
        command(open.dimension, &open.read.saved, &open.draft).unwrap_or_else(|| json!({"dimension": ids::encode(open.dimension), "set": {}}));
    let shown = serde_json::from_value::<solidcraft_engine::schema::drawing_dimension::EditParams>(request)
        .map_err(|error| error.to_string())
        .and_then(|request| solidcraft_engine::cmd::drawing_dimension_edit_preview(&app.session, &request).map_err(|error| error.to_string()))
        .map(|scene| {
            let marks = Marks::of(&scene, 0, PREVIEW_TOLERANCE_MM);
            (scene, marks)
        })
        .map_err(|error| reason(&error));
    open.preview = Some(Preview { draft: open.draft.clone(), revision, shown });
}

/// Send `open`'s draft as one `drawing.dimension.edit`, nothing when nothing changed. Whether the
/// dimension is now as the draft says; a refusal keeps the draft and says why in the window.
fn send(app: &mut SolveApp, open: &mut DimensionWindow) -> bool {
    let Some(request) = command(open.dimension, &open.read.saved, &open.draft) else { return true };
    match app.run(EDIT, request) {
        Ok(_) => {
            // The fields read again from the dimension as it is now, at once, so Apply greys out: a
            // number between two decimals shows as the whole one it saved.
            if let Some(now) = read(app, open.dimension) {
                open.draft = now.saved.clone();
                open.read = now;
                open.revision = app.session.revision;
            }
            open.refused = None;
            true
        }
        Err(error) => {
            let why = reason(&error);
            app.set_status(why.clone(), true);
            open.refused = Some((open.draft.clone(), why));
            false
        }
    }
}

/// Why the edit is refused, in the user's words: the quantity's own reason where the text asks for a
/// count on a dimension of no Hole feature's hole.
fn reason(error: &str) -> String {
    if error.contains("the quantity counts a Hole feature's holes") {
        return tr!("ui.drawing_dimension_window.quantity_off_hole").to_owned();
    }
    crate::friendly_error(EDIT, error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_engine::doc::drawing::dimension::TEXT_TOKENS;

    fn draft(text: &str) -> Draft {
        Draft::of(text, 3.5, 2)
    }

    /// The text splits round the first line that shows the number, and joins back as it was; a text
    /// with no number is all one part.
    #[test]
    fn a_text_splits_round_its_numbers_line_and_joins_back() {
        let d = draft("2 HOLES\n2× {value} THRU\nEQS\nBOTH SIDES");
        assert_eq!((d.above.text(), d.line.text(), d.below.text()), ("2 HOLES", "2× {value} THRU", "EQS\nBOTH SIDES"));
        assert_eq!(d.text(), "2 HOLES\n2× {value} THRU\nEQS\nBOTH SIDES");
        let d = draft("SEE NOTE 3\nTYP");
        assert_eq!((d.above.text(), d.line.text(), d.below.text()), ("", "SEE NOTE 3\nTYP", ""));
        let d = draft(VALUE_TOKEN);
        assert_eq!(d.line.text(), VALUE_TOKEN);
        // A `{{value}}` is a brace pair's words, not the number: the line with the number is the next.
        let d = draft("{{value}}\n{value}");
        assert_eq!((d.above.text(), d.line.text()), ("{{value}}", "{value}"));
    }

    /// The edit holds only what changed, none when nothing did; the number alone again is no text of
    /// its own; decimals round to a whole number within what a dimension shows.
    #[test]
    fn the_command_holds_only_what_changed() {
        let saved = draft("{value}");
        assert_eq!(command(7, &saved, &saved), None);
        let mut d = saved.clone();
        d.above = ui_kit::TokenText::new("2 HOLES", TEXT_TOKENS, MAX_TEXT_BYTES);
        let id = ids::encode(7);
        assert_eq!(command(7, &saved, &d), Some(json!({"dimension": id, "set": {"override_text": "2 HOLES\n{value}"}})));
        let back = command(7, &d, &saved);
        assert_eq!(back, Some(json!({"dimension": id, "set": {"override_text": null}})));
        let mut d = saved.clone();
        (d.decimals, d.text_height) = (3.4, 5.0);
        assert_eq!(command(7, &saved, &d), Some(json!({"dimension": id, "set": {"decimals": 3, "text_height": 5.0}})));
        for (typed, whole) in [(-1.0, 0), (9.0, MAX_DECIMALS), (f64::NAN, 0), (2.5, 3)] {
            assert_eq!(whole_decimals(typed), whole, "{typed}");
        }
        d.text_height = f64::NAN;
        assert_eq!(command(7, &saved, &d), Some(json!({"dimension": id, "set": {"decimals": 3}})));
    }

    /// A changed place along the line goes in the edit as `text_along`, the middle as `null`, and a
    /// dragged text's way back to the middle as `text: centred`; a changed line goes as `text_line`,
    /// the standard's as `null`. Each alone, and a place changed elsewhere reaches a draft that left
    /// it (#27222).
    #[test]
    fn the_command_holds_a_changed_text_position() {
        let saved = draft("{value}");
        let id = ids::encode(7);
        let at = |along, line| saved.clone().with_position(along, line);
        let near = Along::End(TextAlong::NearRight);
        assert_eq!(command(7, &saved, &at(near, None)), Some(json!({"dimension": id, "set": {"text_along": "near_right"}})));
        assert_eq!(command(7, &at(near, None), &saved), Some(json!({"dimension": id, "set": {"text_along": null}})));
        let dragged = at(Along::Dragged, None);
        assert_eq!(command(7, &dragged, &saved), Some(json!({"dimension": id, "set": {"text": "centred"}})));
        assert_eq!(command(7, &dragged, &at(near, None)), Some(json!({"dimension": id, "set": {"text_along": "near_right"}})));
        assert_eq!(command(7, &saved, &at(Along::Middle, Some(TextLine::InLine))), Some(json!({"dimension": id, "set": {"text_line": "in_line"}})));
        assert_eq!(command(7, &at(Along::Middle, Some(TextLine::Above)), &saved), Some(json!({"dimension": id, "set": {"text_line": null}})));
        assert_eq!(command(7, &at(near, Some(TextLine::Above)), &at(near, Some(TextLine::Above))), None);
        let mut d = saved.clone();
        follow(&mut d, &saved, &at(Along::Dragged, Some(TextLine::Above)));
        assert_eq!(d, at(Along::Dragged, Some(TextLine::Above)), "a drag on the sheet reaches the window");
    }

    /// A changed gap between the text and its line goes in the edit as `text_gap_mm`, alone; a gap
    /// that isn't a number never does; a gap changed elsewhere reaches a draft that left it (#32090).
    #[test]
    fn the_command_holds_a_changed_gap() {
        let saved = draft("{value}");
        let id = ids::encode(7);
        assert_eq!(command(7, &saved, &saved.clone().with_gap(2.5)), Some(json!({"dimension": id, "set": {"text_gap_mm": 2.5}})));
        assert_eq!(command(7, &saved, &saved.clone().with_gap(f64::NAN)), None);
        let mut d = saved.clone();
        follow(&mut d, &saved, &saved.clone().with_gap(4.0));
        assert_eq!(d, saved.clone().with_gap(4.0));
    }

    /// A change made elsewhere reaches each field the draft left as it was, and no other.
    #[test]
    fn a_change_elsewhere_reaches_only_the_untouched_fields() {
        let was = draft("{value}");
        let mut d = was.clone();
        d.decimals = 4.0;
        let now = Draft::of("{value} TYP", 5.0, 1);
        follow(&mut d, &was, &now);
        assert_eq!((d.line.text(), d.text_height, d.decimals), ("{value} TYP", 5.0, 4.0));
    }

    /// A field of its sheet the text names is a token in the window's fields as `{value}` is
    /// (#32090), so it shows as a chip and goes whole. A name its sheet has no field for stays
    /// words, which the edit then refuses, naming it; doubled braces stay words.
    #[test]
    fn a_field_the_text_names_is_a_token_like_the_number() {
        let d = draft("DWG {drawing.number}\n{value} ({sheet.name}) {{sheet.name}}");
        assert_eq!(d.above.spans(), [std::ops::Range { start: 4, end: 20 }]);
        assert_eq!(d.line.spans(), [0..7, 9..21]);
        assert_eq!(draft("{value} {sheet.nmber}").line.spans(), [std::ops::Range { start: 0, end: 7 }], "no such field: words");
        let mut line = d.line.clone();
        egui::TextBuffer::delete_char_range(&mut line, egui::text::CharIndex(12)..egui::text::CharIndex(13));
        assert_eq!(line.text(), "{value} () {{sheet.name}}", "a deletion inside the field takes it whole");
    }

    /// The window's one token rule takes a field of its sheet, `{qty}` and a GD&T symbol in one
    /// text (#32090): each is a token, as `{value}` is, and the text joins back as it was. A deletion
    /// inside the symbol takes it whole.
    #[test]
    fn a_field_the_count_and_a_gdt_symbol_are_tokens_in_one_text() {
        let text = "SHEET {sheet.number} {qty}X {position} {value}";
        let spans = [6..20, 21..26, 28..38, 39..46];
        assert_eq!(ui_kit::TokenText::ruled(text, dim::is_text_token, MAX_TEXT_BYTES).spans(), spans);
        let d = draft(text);
        assert_eq!((d.above.text(), d.line.spans(), d.below.text()), ("", spans.to_vec(), ""));
        assert_eq!(d.text(), text);
        let mut line = d.line.clone();
        egui::TextBuffer::delete_char_range(&mut line, egui::text::CharIndex(30)..egui::text::CharIndex(31));
        assert_eq!(line.text(), "SHEET {sheet.number} {qty}X  {value}", "a deletion inside the symbol takes it whole");
    }
}
