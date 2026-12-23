//! The Title Block window (#19010): a picture of the sheet's block, a cell of it picked with a click, and
//! that cell's text under it with the text tools and Design Info ([`super::format_row`]). A click anywhere
//! on the block on the sheet opens it on that cell, and so does the block's row in the Drawing Browser.
//!
//! - **The picture** is the block as the sheet draws it ([`title_block_picture`]), with each linked value
//!   shown by its name, green, in place of what it reads now.
//! - **What is typed changes only that cell.** Where the cell showed a property of the whole drawing, a
//!   line under its text names the property and offers to change it for the whole drawing instead.
//! - **A cell's own content** comes back with one button: nothing is then saved for it.
//! - **A cell can show a logo** in place of its text ([`logo`]).
//!
//! OK and Apply run `drawing.properties.set`, `drawing.title_block.logo` and `drawing.sheet.set` for what was
//! edited, in one undo step; Cancel, the close button and Esc change nothing. The drawing is read when the
//! window opens, after Apply and when it changes under the window (an undo): a cell not edited then shows it
//! as it now is.

use serde_json::{Map, Value, json};
use solidcraft_engine::Session;
use solidcraft_engine::doc::bom::Tree;
use solidcraft_engine::doc::drawing::Drawing;
use solidcraft_engine::doc::drawing::cell_content::Typed;
use solidcraft_engine::doc::drawing::design_info::{InfoGroup, parse_field_token};
use solidcraft_engine::doc::drawing::fields::ParamGroup;
use solidcraft_engine::doc::drawing::rich_content::RichContent;
use solidcraft_engine::doc::ids::encode;
use solidcraft_engine::doc::metadata::{Owner, keys};
use solidcraft_engine::drawing_scene::{title_block_picture, with_logos};
use solidcraft_engine::geom::Aabb2;
use solidcraft_engine::geom::cell::{Content, HAlign, Part, Source, Warning};
use solidcraft_engine::geom::title_block::{self, CellKind};
use solidcraft_engine::sketch::{LineBreaks, Paragraph, Rgb, Rich, Run, TextAlign};
use solidcraft_engine::title_block_text::{self, CellText, Note};
use solidcraft_kernel::api::record::Vec2;
use solidcraft_ui_text::Msg;

use super::note_format::{self, Styled};
use crate::drawing_sheet_page::{Marks, OnScreen};
use crate::{SolveApp, ui_kit};

mod logo;

/// How a linked value's name shows in the picture.
const LINKED: Rgb = Rgb([0x0b, 0x7a, 0x3b]);
/// The most the picture is high, in screen points.
const PICTURE_HEIGHT: f32 = 220.0;
/// The window's width, in form cards: the text tools on one row with the longest word a language has.
const CARDS: f32 = 2.6;

/// A text cell as the window edits it.
struct Cell {
    name: String,
    /// What the block calls it: its label, else its name.
    label: String,
    /// The block's own content for it.
    own: RichContent,
    /// Its content as the window read it: `styled` differs once it is edited.
    read: RichContent,
    styled: Styled,
    /// Where the plain text it had when the window read it breaks: text typed since breaks by its script.
    breaks: LineBreaks,
    /// The logo it shows in place of its text.
    logo: logo::Logo,
    /// What it showed on the sheet when the window read it, or would without its logo.
    shown: CellText,
    /// The text height and alignment the block gives it.
    text: (f64, TextAlign),
    sources: Vec<Msg>,
    /// The drawing property that is all of its own content, when one is: its key and its label.
    property: Option<(&'static str, &'static str)>,
}

impl Cell {
    fn content(&self) -> RichContent {
        RichContent::new(self.styled.rich.clone())
    }

    fn edited(&self) -> bool {
        self.content() != self.read
    }

    /// Whether something is typed over the block's own content.
    fn overridden(&self) -> bool {
        self.content() != self.own
    }

    /// Where its plain text breaks once it is saved.
    fn line_breaks(&self) -> LineBreaks {
        match (self.overridden(), self.edited()) {
            (false, _) => LineBreaks::AtSpaces,
            (true, false) => self.breaks,
            (true, true) => LineBreaks::ByScript,
        }
    }

    /// Its text, when that is all it is: no field and no style.
    fn plain(&self) -> Option<String> {
        let content = self.content();
        let text = |part: Part| if let Part::Text(text) = part { Some(text) } else { None };
        content.is_unstyled().then(|| content.parts().0.into_iter().map(text).collect()).flatten()
    }
}

/// One value Design Info offers: its field, its group's name, its own and what it reads now.
struct Info {
    source: Source,
    key: String,
    group: String,
    name: String,
    value: String,
}

/// The block's picture, as last drawn.
struct Picture {
    marks: Marks,
    outline: Aabb2,
    cells: Vec<(String, Aabb2)>,
    /// What each cell's text says of itself once printed.
    notes: Vec<(String, Note)>,
}

/// The open window: its sheet, what it edits, and where it opened. Every app window draws the
/// drawing's cards, so like the Add Sheet card it paints only in the one it opened in.
pub(crate) struct Draft {
    document: u64,
    drawing: u64,
    sheet: u64,
    window: solidcraft_views::WindowId,
    cells: Vec<Cell>,
    /// The cell whose text is under the picture.
    picked: usize,
    /// Its text box takes the keyboard on the next frame.
    focus: bool,
    info: Vec<Info>,
    /// Drawing properties to set for the whole drawing: each one's key and its value.
    whole: Vec<(&'static str, String)>,
    picture: Option<Picture>,
    /// The contents the picture was last asked for: nothing while it is to be drawn again whatever they are
    /// (a logo chosen or removed, a text waiting for its font).
    asked: Option<Vec<RichContent>>,
    pixels: logo::Pixels,
    /// The picked cell's logo is to be asked for, once this frame's window is drawn.
    choosing: bool,
    /// The session's revision the cells were read at: another one (an undo, a redo) reads them again. Not
    /// the design itself, which held here would make each edit under the window copy it.
    revision: u64,
    /// Why the last OK or Apply was refused.
    error: Option<String>,
}

/// Where `content`'s value comes from, as the window says it: each source once, in the order its
/// fields come; text with no field is typed text only.
pub(crate) fn sources(content: &Content) -> Vec<Msg> {
    let mut out = Vec::new();
    for part in &content.0 {
        let Part::Field { source, key, .. } = part else { continue };
        let id = match source {
            Source::Component | Source::Parameter => msg!("ui.drawing_title_block.from_model"),
            Source::Drawing if property(key).is_some() => msg!("ui.drawing_title_block.from_properties"),
            Source::Drawing => msg!("ui.drawing_title_block.from_drawing"),
            Source::Sheet => msg!("ui.drawing_title_block.from_sheet"),
            Source::Revision => msg!("ui.drawing_title_block.from_revision"),
            Source::Prompt => msg!("ui.drawing_title_block.from_prompt"),
            Source::Row => continue,
        };
        if !out.contains(&id) {
            out.push(id);
        }
    }
    if out.is_empty() {
        out.push(msg!("ui.drawing_title_block.typed_only"));
    }
    out
}

/// The drawing property a `drawing` field reads, by its key: its number is its part number, and
/// `properties.<key>` the property itself. None for its name and language, which aren't properties.
fn property(field: &str) -> Option<&str> {
    match field {
        "number" => Some("part_number"),
        "organization" | "author" | "project" => Some(field),
        _ => field.strip_prefix("properties."),
    }
}

/// The label of the drawing property `key`.
fn property_label(key: &str) -> Option<(&'static str, &'static str)> {
    keys(Owner::Design).find(|known| known.name == key).map(|known| (known.name, known.label))
}

/// The name of a group of Design Info's rows.
fn group_name(group: InfoGroup) -> &'static str {
    solidcraft_ui_text::tr(match group {
        InfoGroup::Design => msg!("ui.drawing_title_block.group.design"),
        InfoGroup::Drawing => msg!("ui.drawing_title_block.group.drawing"),
        InfoGroup::Sheet => msg!("ui.drawing_title_block.group.sheet"),
        InfoGroup::Revision => msg!("ui.drawing_title_block.group.revision"),
        InfoGroup::Parameter(ParamGroup::User) => msg!("ui.drawing_title_block.group.user"),
        InfoGroup::Parameter(ParamGroup::Sketch) => msg!("ui.drawing_title_block.group.sketch"),
        InfoGroup::Parameter(ParamGroup::Feature) => msg!("ui.drawing_title_block.group.feature"),
        InfoGroup::Parameter(ParamGroup::Driven) => msg!("ui.drawing_title_block.group.driven"),
    })
}

/// `content` as the picture shows it: each field by its name, green unless it has a colour of its own.
fn named(cell: &Cell, content: &RichContent) -> CellText {
    let has_field = content.has_field(|_, _| true);
    let run = |run: &Run<Part>| match &run.content {
        Part::Text(text) => Run { content: text.clone(), style: run.style },
        field @ Part::Field { .. } => {
            // Interface words come in display order ([`solidcraft_ui_text::bidi`]); the sheet sets text in
            // reading order, which ordering them once more gives back.
            let name = solidcraft_ui_text::bidi::visual(&note_format::field_name(field)).into_owned();
            let mut style = run.style;
            style.colour = style.colour.or(Some(LINKED));
            Run { content: name, style }
        }
    };
    let paragraphs = content.rich().paragraphs.iter().map(|p| Paragraph {
        runs: p.runs.iter().map(run).collect(),
        align: p.align,
        list: p.list,
        indent: p.indent,
        line_spacing: p.line_spacing,
    });
    let rich = Rich { paragraphs: paragraphs.collect() };
    let text = rich.text();
    let styled = (has_field || !content.is_unstyled()).then_some(rich);
    CellText { name: cell.name.clone(), text, styled, breaks: cell.line_breaks(), replaced: None }
}

/// `cell` as the sheet prints it once it is saved, each linked value as `info` reads it now: what its fit is
/// measured on, where the picture shows the links' names.
fn printed(cell: &Cell, info: &[Info]) -> CellText {
    if !cell.edited() {
        return cell.shown.clone();
    }
    let name = cell.name.clone();
    if !cell.overridden() {
        // The block's own content again: the value the text typed over it hid.
        let text = cell.shown.replaced.clone().unwrap_or_else(|| cell.shown.text.clone());
        return CellText { name, text, styled: None, breaks: LineBreaks::AtSpaces, replaced: None };
    }
    let says = |part: &Part| match part {
        Part::Text(text) => text.clone(),
        Part::Field { source, key, .. } => {
            info.iter().find(|info| info.source == *source && info.key == *key).map(|info| info.value.clone()).unwrap_or_default()
        }
    };
    let content = cell.content();
    let said = content.said(content.reads().iter().map(|read| read.0.iter().map(says).collect()).collect());
    let text = said.text();
    CellText { name, text, styled: cell.plain().is_none().then_some(said), breaks: cell.line_breaks(), replaced: None }
}

/// The text box of `cell`, by its id in `ui`.
fn text_id(ui: &egui::Ui, cell: &Cell) -> egui::Id {
    ui.scope_id().with(("title_block_text", &cell.name))
}

/// The box's caret and selection put where `styled` has them, after a change the box didn't make itself.
fn put_caret(ui: &egui::Ui, id: egui::Id, styled: &Styled) {
    let at = |at: usize| egui::text::CCursor::new(at);
    let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
    state.cursor.set_char_range(Some(egui::text::CCursorRange::two(at(styled.selection.start), at(styled.selection.end))));
    egui::TextEdit::store_state(ui.ctx(), id, state);
}

impl Cell {
    /// The block's own content back in the text box: one step of its undo, as an edit is.
    fn give_back(&mut self) {
        // Nothing put in place of the selection keeps the text as it was for the undo; then it is replaced.
        self.styled.insert("");
        let own = Styled::of(self.own.rich().clone());
        (self.styled.rich, self.styled.text, self.styled.selection) = (own.rich, own.text, own.selection);
    }
}

impl Draft {
    /// The window's cells for sheet `sheet` of the open drawing, as it is now: none without the sheet or
    /// its title block.
    fn read(app: &mut SolveApp, sheet: u64) -> Option<Draft> {
        let drawing = app.session.drawing("drawing.inspect").ok()?.clone();
        let at = drawing.sheets.iter().position(|record| record.id == sheet)?;
        let record = &drawing.sheets[at];
        let block = record.title_block.as_ref()?;
        let state = app.session.model.state();
        let mut tree = Tree::new(&app.session.doc, &state);
        // Each cell's text, a cell's that shows a logo as it is without it.
        let has_logo = |cell: &&title_block::Cell| matches!(&cell.kind, CellKind::Text(text) if text.image.is_some());
        let logos = block.cells.iter().filter(has_logo).map(|cell| (cell.name.as_str(), None));
        let texts = with_logos(&drawing, sheet, logos).ok()?;
        let shown = title_block_text::shown(&app.session, &mut tree, &texts, at);
        let cells: Vec<Cell> = block
            .cells
            .iter()
            .filter_map(|cell| {
                let CellKind::Text(text) = &cell.kind else { return None };
                let shown = shown.iter().find(|shown| shown.name == cell.name)?.clone();
                let own = RichContent::plain(&text.content);
                let read = match record.typed(&cell.name) {
                    Some(Typed::Text(typed)) => RichContent::plain(&Content(vec![Part::Text(typed.to_owned())])),
                    Some(Typed::Content(typed)) => typed.clone(),
                    None => own.clone(),
                };
                let align = match text.align {
                    HAlign::Left => TextAlign::Left,
                    HAlign::Centre => TextAlign::Center,
                    HAlign::Right => TextAlign::Right,
                };
                let property = match text.content.0.as_slice() {
                    [Part::Field { source: Source::Drawing, key, .. }] => property(key).and_then(property_label),
                    _ => None,
                };
                Some(Cell {
                    name: cell.name.clone(),
                    label: cell.label.as_ref().map_or_else(|| cell.name.clone(), |label| label.text.clone()),
                    styled: Styled::of(read.rich().clone()),
                    breaks: record.line_breaks(&cell.name),
                    logo: logo::Logo::read(text.image.is_some()),
                    own,
                    read,
                    shown,
                    text: (text.cap_mm, align),
                    sources: sources(&text.content),
                    property,
                })
            })
            .collect();
        let info = title_block_text::design_info(&app.session, &mut tree, &drawing, at)
            .into_iter()
            .filter_map(|row| {
                let (source, key) = parse_field_token(&row.token)?;
                let name = format!("({})", note_format::field_label(source, &key));
                Some(Info { source, key, group: group_name(row.group).to_owned(), name, value: row.value })
            })
            .collect();
        Some(Draft {
            document: app.session.uid,
            drawing: drawing.id,
            sheet,
            window: app.view_windows.current_window(),
            cells,
            picked: 0,
            focus: true,
            info,
            whole: Vec::new(),
            picture: None,
            asked: None,
            pixels: logo::Pixels::default(),
            choosing: false,
            revision: app.session.revision,
            error: None,
        })
    }

    /// The window's cells read again from the drawing as it now is, the edited ones kept as they were
    /// edited: None without the sheet or its title block.
    fn reread(self, app: &mut SolveApp) -> Option<Draft> {
        let mut fresh = Draft::read(app, self.sheet)?;
        let picked = self.cells.get(self.picked).map(|cell| cell.name.clone());
        for edited in self.cells {
            let Some(cell) = fresh.cells.iter_mut().find(|cell| cell.name == edited.name) else { continue };
            // One that reads as it did keeps its box too: its caret, and what an undo in it gives back.
            if edited.edited() || edited.read == cell.read {
                cell.styled = edited.styled;
            }
            cell.logo.follow(edited.logo);
        }
        fresh.pick(picked.as_deref());
        (fresh.window, fresh.error, fresh.whole, fresh.focus) = (self.window, self.error, self.whole, self.focus);
        (fresh.pixels, fresh.choosing) = (self.pixels, self.choosing);
        Some(fresh)
    }

    /// Picks the cell named `name`, else the first.
    fn pick(&mut self, name: Option<&str>) {
        self.picked = self.cells.iter().position(|cell| Some(cell.name.as_str()) == name).unwrap_or(0);
        self.focus = true;
    }

    /// A logo was chosen or removed: the picture is drawn again, and what was refused before no longer
    /// counts.
    fn logo_changed(&mut self) {
        self.error = None;
        self.asked = None;
    }

    /// Whether it holds edits OK would save, on a sheet and a block `session`'s design still has.
    fn holds(&self, session: &Session) -> bool {
        let drawing = session.doc.drawing(self.drawing).filter(|_| self.document == session.uid);
        drawing.is_some_and(|drawing| self.has_block(drawing) && !self.steps(drawing).is_empty())
    }

    fn has_block(&self, drawing: &Drawing) -> bool {
        drawing.sheets.iter().any(|sheet| sheet.id == self.sheet && sheet.title_block.is_some())
    }

    /// The commands that make the drawing what the window says: the properties set for the whole
    /// drawing, the logos chosen and removed, then the cells edited, each its text, its styled content, or
    /// null for the block's own content. A cell not edited sends nothing. None when nothing changed.
    fn steps(&self, drawing: &Drawing) -> Vec<(&'static str, Value)> {
        let mut steps = Vec::new();
        let whole = self.whole.iter().filter(|(key, value)| value != drawing.properties.text(key).unwrap_or_default());
        let values: Map<String, Value> = whole.map(|(key, value)| ((*key).to_owned(), json!(value))).collect();
        if !values.is_empty() {
            steps.push(("drawing.properties.set", json!({"values": values})));
        }
        for (cell, file) in self.cells.iter().filter_map(|cell| Some((cell, cell.logo.step()?))) {
            steps.push(("drawing.title_block.logo", json!({"cell": cell.name, "file": file, "sheets": [encode(self.sheet)]})));
        }
        let typed = |cell: &Cell| match cell.plain() {
            _ if !cell.overridden() => Value::Null,
            Some(text) => json!(text),
            None => serde_json::to_value(cell.content()).unwrap_or_default(),
        };
        let cells: Map<String, Value> = self.cells.iter().filter(|cell| cell.edited()).map(|cell| (cell.name.clone(), typed(cell))).collect();
        if !cells.is_empty() {
            steps.push(("drawing.sheet.set", json!({"sheet": encode(self.sheet), "title_block_overrides": cells})));
        }
        steps
    }

    /// The block's picture for what the cells say now, drawn again only when one changes or while a text
    /// waits for its font.
    fn draw(&mut self, app: &SolveApp, drawing: &Drawing, ctx: &egui::Context) {
        let of: Vec<RichContent> = self.cells.iter().map(Cell::content).collect();
        if self.asked.as_ref() == Some(&of) {
            return;
        }
        let texts = || self.cells.iter().zip(&of).filter(|(cell, _)| !cell.logo.shows());
        let cells: Vec<CellText> = texts().map(|(cell, content)| named(cell, content)).collect();
        let prints: Vec<CellText> = texts().map(|(cell, _)| printed(cell, &self.info)).collect();
        let logos: Vec<_> = self.cells.iter().filter_map(|cell| Some((cell.name.as_str(), cell.logo.file()?))).collect();
        let drawn = if logos.is_empty() {
            title_block_picture(&app.session, drawing, self.sheet, &cells, &prints)
        } else {
            with_logos(drawing, self.sheet, logos).and_then(|drawing| title_block_picture(&app.session, &drawing, self.sheet, &cells, &prints))
        };
        self.asked = Some(of);
        match drawn {
            Ok(Some(drawn)) => {
                if drawn.pending {
                    self.asked = None;
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                }
                let marks = Marks::of(&drawn.scene, 0, super::note::PREVIEW_TOLERANCE_MM);
                self.pixels.show(drawn.logos);
                self.picture = Some(Picture { marks, outline: drawn.outline, cells: drawn.cells, notes: drawn.notes });
            }
            Ok(None) => self.picture = None,
            // A text the paper can't take: the last picture stays, and OK says why.
            Err(_) => {}
        }
    }
}

/// Open the window on sheet `sheet` of the open drawing, on its cell `cell`, when it has a title block
/// (true: opened). As every editor of the sheet's objects does, an open sketch finishes first and the
/// right panel closes. Open on that sheet already, it only goes to the cell, its edits as they are; with
/// edits on another sheet's block it stays there, and the status line says to finish it.
pub(crate) fn open(app: &mut SolveApp, sheet: u64, cell: Option<&str>) -> bool {
    let window = app.view_windows.current_window();
    let shown = (app.session.uid, app.session.open_drawing);
    if let Some(draft) = &mut app.drawing_workspace.title_block {
        if (draft.document, Some(draft.drawing)) == shown && draft.sheet == sheet {
            draft.window = window;
            draft.pick(cell);
            return true;
        }
        if draft.holds(&app.session) {
            draft.window = window;
            say_finish(app);
            return false;
        }
    }
    let has_block = app.session.drawing("drawing.inspect").is_ok_and(|d| d.sheets.iter().any(|s| s.id == sheet && s.title_block.is_some()));
    let entry = json!({"sheet": encode(sheet), "title_block_overrides": {}});
    if !has_block || !super::prepare_editor_with(app, "drawing.sheet.set", &entry) {
        return false;
    }
    let Some(mut draft) = Draft::read(app, sheet) else { return false };
    draft.pick(cell);
    super::close_panel(app);
    app.drawing_workspace.title_block = Some(draft);
    true
}

/// Whether `state`, `session`'s Drawing workspace, has the window with edits in it that OK would save: text
/// nobody may lose without a word.
pub(crate) fn holds(session: &Session, state: &super::State) -> bool {
    state.title_block.as_ref().is_some_and(|draft| draft.holds(session))
}

/// Whether the window is open on the sheet's drawing in this app window: it then has the keyboard, and takes
/// Esc after a list it opened ([`crate::toolbar`]), as the Edit Dimension window does.
pub(crate) fn editing(app: &SolveApp) -> bool {
    super::active(app)
        && app.drawing_workspace.title_block.as_ref().is_some_and(|draft| {
            draft.window == app.view_windows.current_window() && (draft.document, Some(draft.drawing)) == (app.session.uid, app.session.open_drawing)
        })
}

/// Drawing is left: the window closes, unless it holds edits. It then waits, and shows again with Drawing.
pub(super) fn leave(app: &mut SolveApp) {
    if !holds(&app.session, &app.drawing_workspace) {
        app.drawing_workspace.title_block = None;
    }
}

/// The status line's word that the open window's edits come first, by its sheet's name.
fn say_finish(app: &mut SolveApp) {
    let Some(draft) = &app.drawing_workspace.title_block else { return };
    let sheet = app.session.doc.drawing(draft.drawing).and_then(|drawing| drawing.sheets.iter().find(|sheet| sheet.id == draft.sheet));
    let says = tr!("ui.drawing_title_block.finish_first", sheet = sheet.map_or("", |sheet| sheet.name.as_str()));
    app.set_localized_status(says, true);
}

/// The window with its edits in front, its drawing open on its sheet, and the word to finish it: what closing
/// the design shows in place of losing them.
pub(crate) fn finish_first(app: &mut SolveApp) {
    let Some((drawing, sheet)) = app.drawing_workspace.title_block.as_ref().map(|draft| (draft.drawing, draft.sheet)) else { return };
    if !super::active(app)
        && let Err(why) = super::enter(app, true)
    {
        return app.set_status(why, true);
    }
    super::open_drawing(app, drawing);
    crate::drawing_sheet_page::select_sheet(app, sheet);
    let window = app.view_windows.current_window();
    if let Some(draft) = &mut app.drawing_workspace.title_block {
        draft.window = window;
    }
    say_finish(app);
}

/// What of sheet `sheet`'s title block is at `point` on its paper: the block's box, and the text cell
/// there (one that shows a logo too) with its box, if one is.
pub(crate) fn at(app: &SolveApp, sheet: u64, point: Vec2) -> Option<(Aabb2, Option<(String, Aabb2)>)> {
    let drawing = app.session.drawing("drawing.inspect").ok()?;
    let record = drawing.sheets.iter().find(|record| record.id == sheet)?;
    let placed = drawing.sheet_title_block_layout(record).ok()??;
    let block = record.title_block.as_ref()?;
    let is_text = |cell: &title_block::Cell| matches!(cell.kind, CellKind::Text(_));
    placed.outline.contains(point).then(|| {
        let mut cells = block.cells.iter().zip(&placed.cells);
        let cell = cells.find(|(cell, placed)| is_text(cell) && placed.rect.contains(point));
        (placed.outline, cell.map(|(cell, placed)| (cell.name.clone(), placed.rect)))
    })
}

/// A click at `point` on the paper of sheet `sheet`: on its title block, the window opens on the cell
/// there, or on the block's first where none is (the projection symbol).
pub(crate) fn open_on(app: &mut SolveApp, sheet: u64, point: Vec2) -> bool {
    let Some((_, cell)) = at(app, sheet, point) else { return false };
    open(app, sheet, cell.as_ref().map(|(name, _)| name.as_str()))
}

/// The open window's cell labelled `label`: its text as its box shows it, and whether something is typed
/// over it (for the tests).
#[cfg(test)]
pub(crate) fn field(app: &SolveApp, label: &str) -> Option<(String, bool)> {
    let draft = app.drawing_workspace.title_block.as_ref()?;
    draft.cells.iter().find(|cell| cell.label == label).map(|cell| (cell.styled.text.clone(), cell.overridden()))
}

/// The label of the cell whose text the open window shows (for the tests).
#[cfg(test)]
pub(crate) fn picked(app: &SolveApp) -> Option<String> {
    let draft = app.drawing_workspace.title_block.as_ref()?;
    draft.cells.get(draft.picked).map(|cell| cell.label.clone())
}

/// Whether the open window's cell labelled `label` shows a logo, and whether its picture shows every logo's
/// own pixels (for the tests).
#[cfg(test)]
pub(crate) fn logo_shown(app: &SolveApp, label: &str) -> Option<(bool, bool)> {
    let draft = app.drawing_workspace.title_block.as_ref()?;
    draft.cells.iter().find(|cell| cell.label == label).map(|cell| (cell.logo.shows(), draft.pixels.all_shown()))
}

/// What the open window says of the fit of its cell labelled `label` (for the tests).
#[cfg(test)]
pub(crate) fn fit(app: &SolveApp, label: &str) -> Vec<Note> {
    let Some(draft) = &app.drawing_workspace.title_block else { return Vec::new() };
    let Some(cell) = draft.cells.iter().find(|cell| cell.label == label) else { return Vec::new() };
    let notes = draft.picture.iter().flat_map(|picture| &picture.notes);
    notes.filter(|(name, _)| *name == cell.name).map(|(_, note)| note.clone()).collect()
}

/// What the open window says was refused (for the tests).
#[cfg(test)]
pub(crate) fn refused(app: &SolveApp) -> Option<String> {
    app.drawing_workspace.title_block.as_ref()?.error.clone()
}

/// Whether the window is open.
#[cfg(test)]
pub(crate) fn is_open(app: &SolveApp) -> bool {
    app.drawing_workspace.title_block.is_some()
}

/// The open window, if any. Its sheet or title block gone (an undo) closes it. Its drawing closed, or Drawing
/// left, closes it when nothing was edited; with edits it waits out of sight until its drawing shows again.
pub(crate) fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut draft) = app.drawing_workspace.title_block.take() else { return };
    if draft.window != app.view_windows.current_window() {
        app.drawing_workspace.title_block = Some(draft);
        return;
    }
    if !super::active(app) || (draft.document, Some(draft.drawing)) != (app.session.uid, app.session.open_drawing) {
        if draft.holds(&app.session) {
            app.drawing_workspace.title_block = Some(draft);
        }
        return;
    }
    let Some(mut drawing) = app.session.doc.drawing(draft.drawing).filter(|drawing| draft.has_block(drawing)).cloned() else { return };
    if draft.revision != app.session.revision {
        // The design changed under the window (an undo, a redo).
        let Some(fresh) = draft.reread(app) else { return };
        draft = fresh;
        let Some(now) = app.session.doc.drawing(draft.drawing).cloned() else { return };
        drawing = now;
    }
    draft.draw(app, &drawing, ctx);
    draft.pixels.tick(ctx);
    let can_choose = logo::can_choose(app);
    let changed = !draft.steps(&drawing).is_empty();
    let (closed, action) =
        ui_kit::Window::new(egui::Id::unique(("sc_drawing_title_block", draft.sheet)), "drawing_edit_table", tr!("ui.drawing_title_block.title"))
            .fields()
            .cards(CARDS)
            .actions(tr!("ui.heading_ok"), tr!("ui.cancel"), Some(tr!("ui.apply")))
            .apply_enabled(changed)
            .show(ctx, true, |ui| body(ui, &mut draft, can_choose));
    if closed || action == ui_kit::Action::Cancel {
        // Its Esc is taken: nothing behind the window acts on it too.
        ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        return;
    }
    if matches!(action, ui_kit::Action::Ok | ui_kit::Action::Apply) {
        match app.run_as_one(&draft.steps(&drawing)) {
            Ok(()) if action == ui_kit::Action::Ok => return,
            // Apply keeps the window, its cells read again from the drawing as it now is.
            Ok(()) => {
                let picked = draft.cells.get(draft.picked).map(|cell| cell.name.clone());
                if let Some(mut fresh) = Draft::read(app, draft.sheet) {
                    fresh.pick(picked.as_deref());
                    fresh.pixels = std::mem::take(&mut draft.pixels);
                    draft = fresh;
                }
            }
            Err(error) => draft.error = Some(error),
        }
    }
    let choosing = std::mem::take(&mut draft.choosing);
    app.drawing_workspace.title_block = Some(draft);
    if choosing {
        logo::choose(app);
    }
}

/// The picture, then the picked cell: its text with the text tools, or its logo.
fn body(ui: &mut egui::Ui, draft: &mut Draft, can_choose: bool) {
    // Tab and Shift+Tab go to the next cell and the one before, but not from another box being typed in (the
    // size, Design Info's search). Shift+Tab is asked first: the plain key is found in it too.
    let ours = draft.cells.get(draft.picked).map(|cell| text_id(ui, cell));
    let elsewhere = ui.ctx().text_edit_focused() && ui.memory(|memory| memory.focused()) != ours;
    let (before, next) = if elsewhere {
        (false, false)
    } else {
        let take = |modifiers| ui.input_mut(|input| input.consume_key(modifiers, egui::Key::Tab));
        (take(egui::Modifiers::SHIFT), take(egui::Modifiers::NONE))
    };
    let count = draft.cells.len();
    if count > 0 && (next || before) {
        draft.picked = (draft.picked + if next { 1 } else { count - 1 }) % count;
        draft.focus = true;
    }
    picture(ui, draft);
    ui_kit::text(ui, tr!("ui.drawing_title_block.hint"), ui_kit::Text::Note("drawing_title_block_hint"));
    let Some(cell) = draft.cells.get(draft.picked) else { return };
    let ask = if cell.logo.shows() {
        draft.focus = false;
        ui_kit::text(ui, &cell.label, ui_kit::Text::Heading("drawing_title_block_cell"));
        logo::show(ui, can_choose)
    } else {
        text(ui, draft, can_choose)
    };
    match ask {
        Some(logo::Ask::Choose) => draft.choosing = true,
        Some(logo::Ask::Remove) => {
            if let Some(cell) = draft.cells.get_mut(draft.picked) {
                cell.logo.remove();
            }
            draft.focus = true;
            draft.logo_changed();
        }
        None => {}
    }
    if let Some(error) = &draft.error {
        ui_kit::text(ui, error, ui_kit::Text::Report("error", true));
    }
}

/// The text tools, then the picked cell's text and what there is to say of it. What a click asked of its
/// logo.
fn text(ui: &mut egui::Ui, draft: &mut Draft, can_choose: bool) -> Option<logo::Ask> {
    let mut ask = None;
    let items: Vec<ui_kit::InfoItem> =
        draft.info.iter().map(|info| ui_kit::InfoItem { group: &info.group, token: &info.name, value: &info.value }).collect();
    let cell = draft.cells.get_mut(draft.picked)?;
    let id = text_id(ui, cell);
    let (over, done) = (cell.overridden(), cell.styled.steps());
    let t = solidcraft_theme::Tokens::get();
    let floor = ui.clip_rect().bottom();
    let frame = egui::Frame::new().stroke(egui::Stroke::new(1.0, t.border)).corner_radius(t.space_4).inner_margin(egui::Margin::same(4));
    let picked = frame
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            super::format_row::show(ui, &mut cell.styled, cell.text, &items, floor)
        })
        .inner;
    // A click on a tool goes on with the text, as in the note's editor: the next letters are typed in it.
    if cell.styled.steps() != done && ui.input(|input| input.pointer.any_click()) {
        draft.focus = true;
    }
    if let Some(info) = picked.and_then(|at| draft.info.get(at)) {
        // At the caret, which is the end of what is still selected: nothing selected is replaced.
        cell.styled.selection.start = cell.styled.selection.end;
        cell.styled.insert_field(Part::Field { source: info.source, key: info.key.clone(), format: Default::default() });
        put_caret(ui, id, &cell.styled);
        draft.focus = true;
    }
    ui.horizontal(|ui| {
        ui_kit::text(ui, &cell.label, ui_kit::Text::Heading("drawing_title_block_cell"));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if can_choose {
                let choose = ui_kit::button(ui, tr!("ui.drawing_title_cell.logo"), ui_kit::Button::Small);
                crate::scenario::publish_target("drawing:title_block:logo", choose.rect);
                if choose.clicked() {
                    ask = Some(logo::Ask::Choose);
                }
            }
            if cell.overridden() {
                let own = ui_kit::button(ui, tr!("ui.drawing_title_block.own"), ui_kit::Button::Small);
                crate::scenario::publish_target("drawing:title_block:own", own.rect);
                if own.clicked() {
                    cell.give_back();
                    put_caret(ui, id, &cell.styled);
                    draft.focus = true;
                }
            }
        });
    });
    let field = note_format::text_box(ui, id, &mut cell.styled);
    crate::scenario::publish_target("drawing:title_block:text", field.rect);
    if std::mem::take(&mut draft.focus) {
        ui.memory_mut(|memory| memory.request_focus(id));
    }
    // Where its value comes from and what it reads; with text typed over it, neither is so.
    if !cell.overridden() {
        let from: Vec<&str> = cell.sources.iter().copied().map(solidcraft_ui_text::tr).collect();
        ui_kit::text(ui, &from.join(" · "), ui_kit::Text::Note("drawing_title_block_from"));
    }
    if !cell.edited() && cell.content().has_field(|_, _| true) && !cell.shown.text.is_empty() {
        ui_kit::text(ui, &tr!("ui.drawing_title_block.shows", value = &cell.shown.text), ui_kit::Text::Note("drawing_title_block_shows"));
    }
    // Text typed over the cell again is the last choice: the whole drawing doesn't get the one before it.
    if !over
        && cell.overridden()
        && let Some((key, _)) = cell.property
    {
        draft.whole.retain(|(set, _)| *set != key);
    }
    whole_drawing(ui, cell, &mut draft.whole);
    let notes = draft.picture.iter().flat_map(|picture| &picture.notes).filter(|(name, _)| *name == cell.name);
    for (_, note) in notes {
        let says = match note {
            Note::Fit(Warning::Width) => tr!("ui.drawing_title_block.fit_width").to_owned(),
            Note::Fit(Warning::Clipped) => tr!("ui.drawing_title_block.fit_clipped").to_owned(),
            Note::Fit(Warning::Height) => tr!("ui.drawing_title_block.fit_height").to_owned(),
            Note::Fit(Warning::Chars { count, max }) => {
                tr!("ui.drawing_title_block.fit_chars", count = &count.to_string(), max = &max.to_string())
            }
            Note::Refused(why) => crate::i18n::tr_diagnostic(why),
        };
        ui_kit::text(ui, &says, ui_kit::Text::Note("drawing_title_block_fit"));
    }
    ask
}

/// Under a cell that shows a property of the whole drawing, once text is typed over it: a line naming the
/// property, and a button that gives it that text for the whole drawing, the cell showing it again.
fn whole_drawing(ui: &mut egui::Ui, cell: &mut Cell, whole: &mut Vec<(&'static str, String)>) {
    let Some((key, label)) = cell.property else { return };
    let label = solidcraft_ui_text::tr_by_id(label);
    if let Some(text) = cell.plain().filter(|_| cell.edited() && cell.overridden()) {
        ui.horizontal_wrapped(|ui| {
            ui_kit::text(ui, &tr!("ui.drawing_title_block.only_this", property = label), ui_kit::Text::Note("drawing_title_block_only_this"));
            let button = ui_kit::button(ui, tr!("ui.drawing_title_block.whole"), ui_kit::Button::Small);
            crate::scenario::publish_target("drawing:title_block:whole", button.rect);
            if button.clicked() {
                whole.retain(|(set, _)| *set != key);
                whole.push((key, text.trim().to_owned()));
                cell.give_back();
            }
        });
    } else if let Some((_, value)) = whole.iter().find(|(set, _)| *set == key) {
        let says = tr!("ui.drawing_title_block.whole_set", property = label, value = value);
        ui_kit::text(ui, &says, ui_kit::Text::Note("drawing_title_block_whole_set"));
    }
}

/// The block as the sheet draws it, the picked cell lit; a click on a cell picks it.
fn picture(ui: &mut egui::Ui, draft: &mut Draft) {
    let Some(drawn) = &draft.picture else { return };
    let t = solidcraft_theme::Tokens::get();
    let size = drawn.outline.size();
    let scale = (f64::from(ui.available_width()) / size.x).min(f64::from(PICTURE_HEIGHT) / size.y);
    let wanted = egui::vec2((size.x * scale) as f32, (size.y * scale) as f32);
    let (rect, response) = ui.vertical_centered(|ui| ui.allocate_exact_size(wanted, egui::Sense::click())).inner;
    crate::scenario::publish_rect("drawing:title_block:picture", rect);
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, egui::Color32::WHITE);
    let at = OnScreen::fitting(&drawn.outline, rect);
    let hover = response.hover_pos();
    let mut hovered = None;
    for (name, cell) in &drawn.cells {
        let Some(index) = draft.cells.iter().position(|cell| cell.name == *name) else { continue };
        let cell = at.rect(cell);
        crate::scenario::publish_target(&format!("drawing:title_block:cell:{name}"), cell);
        let over = hover.is_some_and(|p| cell.contains(p));
        if over {
            hovered = Some(index);
        }
        if index == draft.picked {
            painter.rect_filled(cell, 0.0, t.accent.gamma_multiply(0.18));
        } else if over {
            painter.rect_filled(cell, 0.0, t.accent.gamma_multiply(0.08));
        }
    }
    at.paint_pictured(&painter, &drawn.marks, Vec2::ZERO, egui::Color32::from_gray(20), draft.pixels.textures());
    let picked = draft.cells.get(draft.picked).and_then(|picked| drawn.cells.iter().find(|(name, _)| *name == picked.name));
    if let Some((_, cell)) = picked {
        painter.rect_stroke(at.rect(cell), 0.0, egui::Stroke::new(2.0, t.accent), egui::StrokeKind::Inside);
    }
    if let Some(index) = hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        if response.clicked() {
            draft.picked = index;
            draft.focus = true;
        }
    }
}
