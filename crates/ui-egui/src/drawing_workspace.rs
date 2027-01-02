//! Drawing's native layout anchor. The centre is the sheet page (`drawing_sheet_page`) once a
//! drawing is open; no drawing document or paper scene is fabricated here. Missing tools expose
//! only agreed options; source services keep their existing ownership.

use cad_values::Vec2;
use egui::{Rect, Sense, Stroke, pos2, vec2};

use crate::drawing_sheet_page::{active_sheet, select_sheet};
use crate::i18n::tr_sheet_name;

use crate::SolveApp;
use crate::ui_kit::{self, Container, Edge, Surface};
use solidcraft_theme::Tokens;

pub(crate) mod balloon;
pub(crate) mod breaks;
pub(crate) mod browser;
pub(crate) mod centre_line;
pub(crate) mod centre_mark;
pub(crate) mod detail;
pub(crate) mod dimension;
pub(crate) mod drawing_settings;
pub(crate) mod edge_pick;
pub(crate) mod export;
mod first_sheet;
pub(crate) mod gdt;
pub(crate) mod insert_image;
pub(crate) mod kinds;
mod margins;
pub(crate) mod note;
mod panels;
pub(crate) mod parts_list;
pub(crate) mod placed_symbol;
pub(crate) mod placement;
pub(crate) mod print;
mod revision_table;
pub(crate) mod revision_tag;
pub(crate) mod section;
pub(crate) mod table_place;
pub(crate) mod table_window;
mod templates;
mod view_bodies;

use panels::Tool;

#[derive(Default)]
pub struct State {
    previous_tab: Option<String>,
    sheets_override: Option<((u64, u64), bool)>,
    pub settings_open: bool,
    sheet_notice: Option<panels::SheetNotice>,
    margins: Option<margins::Editor>,
    options: Option<Tool>,
    placement: Option<placement::Placement>,
    note: Option<note::Draft>,
    revision_tag: Option<revision_tag::Draft>,
    placed_symbol: Option<placed_symbol::Draft>,
    gdt: Option<gdt::Draft>,
    view_edit: Option<panels::ViewEdit>,
    /// The Drawing Browser's body rows (#30220): for each view whose Bodies row was open, the session, what the rows
    /// were read from and the bodies `drawing.view.inspect` listed (none when the view couldn't be read). Read again
    /// when the session or any of those changes.
    browser_bodies: std::collections::HashMap<u64, (u64, view_bodies::ReadFrom, Option<std::sync::Arc<[view_bodies::Listed]>>)>,
    detail: Option<detail::Draft>,
    section: Option<section::Draft>,
    detail_edit: Option<detail::DetailEdit>,
    breaks: Option<breaks::Draft>,
    export: Option<export::ExportForm>,
    /// The choices of the last export in this session: the panel opens with them. Kept when the
    /// drawing workspace closes, unlike `export`.
    export_last: Option<export::ExportForm>,
    dimension: Option<dimension::Draft>,
    /// Which way the Dimension tool's linear dimensions measure, kept from one to the next (#32740).
    dimension_lock: dimension::Lock,
    /// The centre annotation the Dimension tool picked, a pitch circle alone or one end of a
    /// distance (#32487); none while it picks lines only.
    dimension_centre: Option<dimension::CentreDraft>,
    /// The centre annotation shaded under the pointer while the Dimension tool could pick one.
    centre_hover: Option<dimension::CentreHover>,
    edge_hover: Option<edge_pick::Hover>,
    dimension_edit: Option<panels::DimensionEdit>,
    /// Only applies while the Dimension tool is in hand.
    prefer_hidden_dimension: bool,
    balloon: Option<balloon::Draft>,
    balloon_edit: Option<balloon::Edit>,
    /// The picture Insert Image places next (#19031).
    image: Option<insert_image::Draft>,
    /// The Center Line tool's overshoot and the holes it has picked (#19942).
    centre_line: Option<centre_line::Draft>,
    /// The centre marks the Center Mark tool turns to lie along the next straight edge clicked
    /// (Align to Edge, #32487); none while it adds marks.
    centre_align: Option<Vec<u64>>,
    parts_list: Option<parts_list::Draft>,
    /// What placing a table works from: its size and the lines it snaps to, made when the tool starts on a sheet
    /// and again when the design changes.
    table_placing: Option<table_place::Prepared>,
    /// The object whose options the panel shows because it was selected (it alone), and the one
    /// thing selected when that was last looked at: see [`follow_selection`].
    shown_for: Option<u64>,
    selection_seen: Option<u64>,
    add_sheet: Option<panels::AddSheet>,
    drawing_settings: Option<drawing_settings::Settings>,
    apply_template: Option<templates::ApplyTemplate>,
    rename_sheet: Option<u64>,
    /// The view whose Edit View opens with its Name field ready to type in (#24734).
    rename_view: Option<u64>,
    sheet_menu: Option<SheetMenu>,
    /// The sheet or drawing waiting on its delete Confirm: (document, drawing, row).
    delete: Option<(u64, u64, MenuRow)>,
    first_sheet: Option<first_sheet::BlankSheet>,
    /// The drawing that was open when New drawing… was chosen: its setup page's Back opens it
    /// again, and so does entering Drawing again with no drawing made. `pub(crate)` so the
    /// `drawing.close` view effect can tell this flow apart from a plain close (#31548).
    pub(crate) return_to: Option<u64>,
    strip: Option<Rect>,
    strip_sizes: [Option<egui::Vec2>; 2],
    settings: Option<Rect>,
    /// A table's editor open in its own window ([`table_window`]).
    table_window: Option<table_window::TableWindow>,
    /// What was selected in the other workspace when Drawing was entered (Design's selection while
    /// in Drawing, the drawing's while not): each workspace gets its own back when entered again.
    selection_away: Vec<solidcraft_engine::Sel>,
    /// The other workspace's whole-body scope (`Session::selection_all_bodies`), kept with
    /// `selection_away`: Design's Select All waits while in Drawing, where it would mean nothing.
    selection_all_away: bool,
    /// The session's selection is Drawing's (else Design's).
    selection_is_drawings: bool,
    /// The sheet page's camera, zoom and drawn marks: screen only, never saved.
    pub(crate) page: crate::drawing_sheet_page::Page,
    /// Camera and paint caches follow stable view identities, including hidden and moved views.
    pub(crate) pages: std::collections::HashMap<u64, crate::drawing_sheet_page::Page>,
    pub(crate) page_view: u64,
    /// Drawing-view selection belongs to a sheet, independently of its display cameras.
    pub(crate) sheet_selection: std::collections::HashMap<(u64, u64), u64>,
    pub(crate) sheet_picks: std::collections::HashMap<(u64, u64), Vec<solidcraft_engine::Sel>>,
    selection_sheet: Option<(u64, u64)>,
    /// The drawings, by session and id, whose projection was compared with the default since their
    /// design was opened: each is spoken of once (#32695).
    pub(crate) projection_seen: std::collections::HashSet<(u64, u64)>,
    /// Those of them whose notice wasn't closed yet, in the order they were shown.
    projection_notices: Vec<(u64, u64)>,
}

pub fn active(app: &SolveApp) -> bool {
    matches!(app.ui.tab.as_str(), "DRAWING LAYOUT" | "DRAWING ANNOTATE" | "DRAWING PARTS" | "DRAWING REVIEW")
        || (app.ui.tab == "SKETCH" && crate::workspace::sheet_scope(app))
}

pub fn enter(app: &mut SolveApp, drawing: bool) -> Result<(), String> {
    if drawing {
        let preserved_sketch = app.preferences.workspace_follows_view && app.session.active_sketch.is_some();
        if (!preserved_sketch && (app.session.active_sketch.is_some() || app.tool.is_some())) || app.dialog.is_some() || app.file_load.busy() {
            return Err("Finish the current operation before entering Drawing".into());
        }
        if !active(app) {
            app.drawing_workspace.previous_tab = Some(app.ui.tab.clone());
            app.ui.tab = "DRAWING LAYOUT".into();
            swap_selection(app);
            crate::select_other::close(app);
            sync_history(app);
            open_a_drawing(app);
        }
    } else if active(app) {
        // The drawing stays open, on its sheet and zoom, with a sheet sketch being edited still
        // being edited, for when Drawing is entered again: the model's commands work with either.
        app.ui.tab = app.drawing_workspace.previous_tab.take().unwrap_or_else(|| "MODEL".into());
        swap_selection(app);
        crate::select_other::close(app);
        sync_history(app);
        app.drawing_workspace.options = None;
        app.drawing_workspace.margins = None;
        app.drawing_workspace.placement = None;
        app.drawing_workspace.note = None;
        app.drawing_workspace.revision_tag = None;
        app.drawing_workspace.placed_symbol = None;
        app.drawing_workspace.gdt = None;
        app.drawing_workspace.view_edit = None;
        app.drawing_workspace.detail = None;
        app.drawing_workspace.section = None;
        app.drawing_workspace.breaks = None;
        app.drawing_workspace.dimension = None;
        dimension::stop_picking_edge(app);
        app.drawing_workspace.dimension_centre = None;
        app.drawing_workspace.centre_hover = None;
        app.drawing_workspace.prefer_hidden_dimension = false;
        app.drawing_workspace.edge_hover = None;
        app.drawing_workspace.dimension_edit = None;
        app.drawing_workspace.centre_line = None;
        app.drawing_workspace.centre_align = None;
        app.drawing_workspace.balloon = None;
        app.drawing_workspace.balloon_edit = None;
        app.drawing_workspace.image = None;
        app.drawing_workspace.parts_list = None;
        app.drawing_workspace.shown_for = None;
        app.drawing_workspace.selection_seen = None;
        app.drawing_workspace.add_sheet = None;
        app.drawing_workspace.drawing_settings = None;
        app.drawing_workspace.apply_template = None;
        app.drawing_workspace.rename_sheet = None;
        app.drawing_workspace.rename_view = None;
        app.drawing_workspace.sheet_menu = None;
        app.drawing_workspace.delete = None;
        app.drawing_workspace.first_sheet = None;
        app.drawing_workspace.strip = None;
        app.drawing_workspace.settings = None;
    }
    app.ui.ribbon_context = None;
    app.cancel_view_animation();
    Ok(())
}

/// Entering Drawing with no drawing open opens one: the design's first, fitted on its first
/// sheet. A drawing left open when Drawing was left is still open, on its sheet and zoom. A design
/// without drawings starts on the page that makes one.
fn open_a_drawing(app: &mut SolveApp) {
    if app.session.open_drawing.is_some() {
        return;
    }
    let left = app.drawing_workspace.return_to.filter(|id| app.session.doc.drawing(*id).is_some());
    let Some(id) = left.or_else(|| app.session.doc.drawings.first().map(|d| d.id)) else { return };
    open_drawing(app, id);
}

/// Says on the status line why command `id` was refused: the tool's name, then the reason, with
/// the command's own words ("invalid parameters for `...`") taken off, as the rest of the app says
/// it (#40129). Every drawing tool's refusal goes through here; an error that doesn't come from a
/// command, such as a line not found under the pointer, is shown as it is.
pub(crate) fn say_refused(app: &mut SolveApp, id: &str, error: &str) {
    app.set_status(refusal(id, error), true);
}

/// Why command `id` was refused, as [`say_refused`] says it. Of several commands run as one step,
/// the one that refused names itself in its words: its tool is named, not `id`'s.
pub(crate) fn refusal(id: &str, error: &str) -> String {
    let named = error.strip_prefix("invalid parameters for `").and_then(|rest| rest.split_once("`: ")).map(|(named, _)| named);
    let id = named.filter(|named| solidcraft_engine::find_command(named).is_some()).unwrap_or(id);
    crate::friendly_error(id, error)
}

/// Opens the design's drawing `id` on its first sheet, fitted, in place of the one open: the
/// drawing picker's choice, and the drawing beside a deleted one. The panels and picks of the
/// drawing left go with it.
pub(crate) fn open_drawing(app: &mut SolveApp, id: u64) {
    if app.session.open_drawing == Some(id) {
        app.drawing_workspace.return_to = None;
        return;
    }
    close_panel(app);
    match app.run("drawing.open", serde_json::json!({"drawing": solidcraft_engine::doc::ids::encode(id)})) {
        Ok(_) => {
            // Kept until the open succeeds: a failed Back leaves the setup page and its Back.
            app.drawing_workspace.return_to = None;
            app.session.selection.retain(|item| !matches!(item, solidcraft_engine::Sel::Drawing { drawing, .. } if *drawing != id));
            crate::drawing_sheet_page::fit(app);
        }
        Err(error) => say_refused(app, "drawing.open", &error),
    }
}

/// The drawing the picker lists after `id`, or before it when `id` is the last: the one that
/// opens in its place when `id` is deleted. The picker lists the design's drawings in order.
fn beside_in_picker(app: &SolveApp, id: u64) -> Option<u64> {
    let drawings = &app.session.doc.drawings;
    let at = drawings.iter().position(|drawing| drawing.id == id)?;
    drawings.get(at + 1).or_else(|| drawings.get(at.checked_sub(1)?)).map(|drawing| drawing.id)
}

/// A drawing file just opened (`doc.open` of a `.scdwg`): Drawing shows it, fitted on its first
/// sheet. The engine opened it already.
pub(crate) fn show_drawing_file(app: &mut SolveApp, id: u64) {
    if app.session.open_drawing != Some(id) {
        open_drawing(app, id);
    }
    match enter(app, true) {
        Ok(()) => crate::drawing_sheet_page::fit(app),
        Err(error) => app.set_status(error, true),
    }
}

/// New drawing…: closes the open drawing, which stays in the design, so the setup page shows to
/// make another; its Back opens the drawing left again.
pub(crate) fn new_drawing(app: &mut SolveApp) {
    let Some(open) = app.session.open_drawing else { return };
    close_panel(app);
    // `return_to` is set before the close, so the close's window effect (#31548) knows this is
    // New drawing… and keeps the drawing's Sheet views for the setup page to show in.
    app.drawing_workspace.return_to = Some(open);
    match app.run("drawing.close", serde_json::json!({})) {
        Ok(_) => {
            app.session.selection.retain(|item| !matches!(item, solidcraft_engine::Sel::Drawing { .. }));
        }
        Err(error) => {
            app.drawing_workspace.return_to = None;
            say_refused(app, "drawing.close", &error);
        }
    }
}

/// The drawing New drawing… left, while its setup page shows and the drawing is still there.
pub(crate) fn left_for_new(app: &SolveApp) -> Option<&solidcraft_engine::doc::drawing::Drawing> {
    if app.session.open_drawing.is_some() {
        return None;
    }
    app.drawing_workspace.return_to.and_then(|id| app.session.doc.drawing(id)).map(|drawing| drawing.as_ref())
}

/// Puts the selection kept for the workspace being entered back, and keeps the one of the
/// workspace being left: picking on a sheet never changes what Design has selected, and the
/// reverse. Drawing's own is kept only while its objects are still there.
pub(crate) fn swap_selection(app: &mut SolveApp) {
    select_receiver(app, active(app));
}

/// Whether the selection is the sheet's, not the model's.
pub(crate) fn selection_is_drawings(app: &SolveApp) -> bool {
    app.drawing_workspace.selection_is_drawings
}

pub(crate) fn select_receiver(app: &mut SolveApp, drawings: bool) {
    if app.drawing_workspace.selection_is_drawings == drawings {
        focus_sheet_selection(app);
        return;
    }
    remember_sheet_selection(app);
    app.drawing_workspace.selection_is_drawings = drawings;
    app.drawing_workspace.selection_sheet = None;
    let mut back = std::mem::take(&mut app.drawing_workspace.selection_away);
    let session = &app.session;
    back.retain(|item| match item {
        solidcraft_engine::Sel::Drawing { drawing, object } => {
            session.open_drawing == Some(*drawing) && session.doc.drawing(*drawing).is_some_and(|d| d.has_object(*object))
        }
        _ => true,
    });
    app.drawing_workspace.selection_away = std::mem::replace(&mut app.session.selection, back);
    let all_back = std::mem::take(&mut app.drawing_workspace.selection_all_away);
    app.drawing_workspace.selection_all_away = std::mem::replace(&mut app.session.selection_all_bodies, all_back);
    focus_sheet_selection(app);
}

fn remember_sheet_selection(app: &mut SolveApp) {
    if app.drawing_workspace.selection_is_drawings
        && let Some(owner) = app.drawing_workspace.selection_sheet
    {
        let mut picks = app.session.selection.clone();
        crate::sheet_views::filter_selection(&app.session, owner, &mut picks);
        if picks.is_empty() {
            app.drawing_workspace.sheet_picks.remove(&owner);
        } else {
            app.drawing_workspace.sheet_picks.insert(owner, picks);
        }
    }
}

/// A committed Sheet focus restores that sheet's picks; Model selection stays in its own slot.
pub(crate) fn focus_sheet_selection(app: &mut SolveApp) {
    if !app.drawing_workspace.selection_is_drawings {
        return;
    }
    let Some(owner) = app.session.open_drawing.zip(crate::drawing_sheet_page::active_sheet(app)) else { return };
    if app.drawing_workspace.selection_sheet != Some(owner) {
        remember_sheet_selection(app);
        let mut picks =
            app.drawing_workspace.sheet_picks.remove(&owner).unwrap_or_else(|| {
                app.session.selection.iter().filter(|pick| matches!(pick, solidcraft_engine::Sel::Drawing { .. })).cloned().collect()
            });
        crate::sheet_views::filter_selection(&app.session, owner, &mut picks);
        app.session.selection = picks;
        app.drawing_workspace.selection_sheet = Some(owner);
    } else {
        let mut picks = std::mem::take(&mut app.session.selection);
        crate::sheet_views::filter_selection(&app.session, owner, &mut picks);
        app.session.selection = picks;
    }
}

/// Receiver state borrowed by an inactive native host or a command in another window.
pub(crate) struct ReceiverScope {
    uid: u64,
    drawing: Option<u64>,
    model_focus: bool,
    selection: Vec<solidcraft_engine::Sel>,
    away: Vec<solidcraft_engine::Sel>,
    /// The whole-body scopes beside `selection` and `away`.
    all: bool,
    all_away: bool,
    drawings: bool,
    sheet: Option<(u64, u64)>,
    page: u64,
}

impl ReceiverScope {
    pub(crate) fn capture(app: &SolveApp) -> Self {
        Self {
            uid: app.session.uid,
            drawing: app.session.open_drawing,
            model_focus: app.session.model_focus,
            selection: app.session.selection.clone(),
            away: app.drawing_workspace.selection_away.clone(),
            all: app.session.selection_all_bodies,
            all_away: app.drawing_workspace.selection_all_away,
            drawings: app.drawing_workspace.selection_is_drawings,
            sheet: app.drawing_workspace.selection_sheet,
            page: app.drawing_workspace.page_view,
        }
    }

    pub(crate) fn restore(self, app: &mut SolveApp) {
        if app.session.uid != self.uid {
            return;
        }
        remember_sheet_selection(app);
        app.session.open_drawing = self.drawing;
        app.session.model_focus = self.model_focus;
        app.session.selection = self.selection;
        app.drawing_workspace.selection_away = self.away;
        app.session.selection_all_bodies = self.all;
        app.drawing_workspace.selection_all_away = self.all_away;
        app.drawing_workspace.selection_is_drawings = self.drawings;
        app.drawing_workspace.selection_sheet = self.sheet;
        crate::drawing_sheet_page::activate_view(app, self.page);
    }
}

/// Undo and redo take the steps of the workspace shown: the open drawing's in Drawing, the
/// model's everywhere else, a drawing open or not.
pub(crate) fn sync_history(app: &mut SolveApp) {
    sync_history_for(app, active(app));
}

pub(crate) fn sync_history_for(app: &mut SolveApp, drawing: bool) {
    app.session.model_focus = !drawing;
}

pub fn reset_document(app: &mut SolveApp) {
    if active(app) {
        app.ui.tab = "MODEL".into();
    }
    let uid = app.session.uid;
    let (mut projection_seen, mut projection_notices) =
        (std::mem::take(&mut app.drawing_workspace.projection_seen), std::mem::take(&mut app.drawing_workspace.projection_notices));
    projection_seen.retain(|(session, _)| *session != uid);
    projection_notices.retain(|(session, _)| *session != uid);
    app.drawing_workspace = State { projection_seen, projection_notices, ..State::default() };
}

/// What to say of a drawing whose projection isn't the one of your new drawings; `None` when they
/// match or `Prefs::warn_other_projection` is off.
fn other_projection(app: &SolveApp, drawing: &solidcraft_engine::doc::drawing::Drawing) -> Option<String> {
    use solidcraft_engine::geom::cell::Projection;
    if !app.preferences.warn_other_projection || drawing.projection == app.preferences.default_projection {
        return None;
    }
    Some(match drawing.projection {
        Projection::First => tr!(app, "drawing.other_projection_first", drawing = &drawing.name),
        Projection::Third => tr!(app, "drawing.other_projection_third", drawing = &drawing.name),
    })
}

/// Says once, when a sheet of a drawing is first shown after its design or drawing file is opened,
/// that its projection isn't the one of your new drawings (`Prefs::warn_other_projection`, #32695),
/// in whichever view the sheet is. A drawing made here isn't spoken of.
pub(crate) fn say_other_projection(app: &mut SolveApp, ctx: &egui::Context, drawing: &solidcraft_engine::doc::drawing::Drawing) {
    let key = (app.session.uid, drawing.id);
    if !app.preferences.warn_other_projection || !app.drawing_workspace.projection_seen.insert(key) {
        return;
    }
    if let Some(text) = other_projection(app, drawing) {
        app.messages.push(&text, false, crate::now_ms());
        app.drawing_workspace.projection_notices.push(key);
        ctx.request_repaint();
    }
}

fn projection_notice_key((session, drawing): (u64, u64)) -> String {
    format!("other_projection:{session}:{drawing}")
}

/// The notices about the design's drawings, by their keys. They are kept apart from the status
/// message, so that no later message takes their place: each stays until it is closed.
pub(crate) fn projection_notices(app: &SolveApp) -> Vec<(String, String)> {
    let here = app.drawing_workspace.projection_notices.iter().filter(|(session, _)| *session == app.session.uid);
    here.filter_map(|key| Some((projection_notice_key(*key), other_projection(app, app.session.doc.drawing(key.1)?)?))).collect()
}

pub(crate) fn close_projection_notice(app: &mut SolveApp, id: &str) {
    app.drawing_workspace.projection_notices.retain(|key| id.rsplit('/').next() != Some(projection_notice_key(*key).as_str()));
}

/// A command in hand, excluding the inspector that simply follows selection.
pub(crate) fn tool_active(app: &SolveApp) -> bool {
    let state = &app.drawing_workspace;
    state.add_sheet.is_some() || (state.options.is_some() && state.shown_for.is_none())
}

pub(crate) fn placing_view(app: &SolveApp) -> bool {
    app.drawing_workspace.placement.is_some()
}

pub(crate) fn placing_break(app: &SolveApp) -> bool {
    app.drawing_workspace.options == Some(Tool::Break)
}

pub(crate) fn placing_detail(app: &SolveApp) -> bool {
    app.drawing_workspace.options == Some(Tool::Detail(None))
}

pub(crate) fn placing_section(app: &SolveApp) -> bool {
    app.drawing_workspace.options == Some(Tool::Section)
}

pub(crate) fn placing_note(app: &SolveApp) -> bool {
    app.drawing_workspace.options == Some(Tool::Note(None))
}

/// Whether a GD&T tool or editor is open: it takes the sheet's clicks while it picks or places.
pub(crate) fn gdt_takes_clicks(app: &SolveApp) -> bool {
    matches!(app.drawing_workspace.options, Some(Tool::Gdt(_) | Tool::Datum(_))) && gdt::takes_clicks(app)
}

/// Whether a GD&T tool or editor is open.
pub(crate) fn gdt_open(app: &SolveApp) -> bool {
    matches!(app.drawing_workspace.options, Some(Tool::Gdt(_) | Tool::Datum(_)))
}

pub(crate) fn placing_dimension(app: &SolveApp) -> bool {
    app.drawing_workspace.options == Some(Tool::Dimension(None))
}

pub(crate) fn placing_parts_list(app: &SolveApp) -> bool {
    app.drawing_workspace.options == Some(Tool::PartsList(None))
}

pub(crate) fn placing_revision_tag(app: &SolveApp) -> bool {
    app.drawing_workspace.options == Some(Tool::RevisionTag(None))
}

pub(crate) fn placing_image(app: &SolveApp) -> bool {
    app.drawing_workspace.options == Some(Tool::Image)
}

pub(crate) fn placing_centre_mark(app: &SolveApp) -> bool {
    app.drawing_workspace.options == Some(Tool::CentreMark)
}

pub(crate) fn placing_centre_line(app: &SolveApp) -> bool {
    app.drawing_workspace.options == Some(Tool::CentreLine)
}

pub(crate) fn placing_balloon(app: &SolveApp) -> bool {
    app.drawing_workspace.options == Some(Tool::Balloon(None))
}

/// Drops the picks of the tool in hand, Dimension's, Balloon's or Center Line's, and keeps the tool:
/// the first Esc, as in a sketch. Whether there were any.
pub(crate) fn clear_picks(app: &mut SolveApp) -> bool {
    dimension::clear_picks(app) || balloon::clear_picks(app) || centre_line::clear_picks(app)
}

/// Whether a command works on a drawing's sheet: the drawing's own commands, and the design
/// windows its ribbon also opens (Bill of Materials, Flat Pattern, Design Properties). The command
/// search offers these on a sheet, and their shortcut keys run there.
pub(crate) fn runs_on_sheet(id: &str) -> bool {
    id.starts_with("drawing.") || matches!(id, "assembly.bom" | "sheet.flat_pattern" | "document.metadata")
}

/// The Drawing tool that does on a sheet what the sketch tool `command` does in a sketch, if
/// there is one: it starts from that tool's key, so the key learnt in a sketch works here.
pub(crate) fn counterpart(command: &'static str) -> Option<&'static str> {
    match command {
        "sketch.dimension" => Some("drawing.dimension"),
        _ => None,
    }
}

pub fn can_open_options(id: &str) -> bool {
    Tool::for_command(id).is_some()
        || matches!(id, "drawing.sheet.add" | "drawing.sheet.set" | "drawing.set" | templates::APPLY | templates::SAVE)
        || runs_for_the_sheet(id)
        || to_sheet(id).is_some()
}

/// The ribbon's own entry for command `id` (`drawing.view.base.planned` for `drawing.view.base`)
/// when picking that entry does the job. Command search lists the entry in place of the command,
/// so the tool shows once (#17818).
pub(crate) fn ribbon_entry(id: &str) -> Option<&'static str> {
    let command = solidcraft_engine::find_command(id)?;
    let entry = solidcraft_engine::find_command(&format!("{}.planned", command.id))?;
    (entry.label == command.label && can_open_options(entry.id)).then_some(entry.id)
}

/// The command that ribbon entry `id` shares its name with when picking the entry does nothing:
/// command search then lists the command alone.
pub(crate) fn command_of_idle_entry(id: &str) -> Option<&'static str> {
    let entry = solidcraft_engine::find_command(id)?;
    let command = solidcraft_engine::find_command(entry.id.strip_suffix(".planned")?)?;
    (entry.label == command.label && !can_open_options(entry.id)).then_some(command.id)
}

/// The id under which command search lists `id` (#17818): pins and recent commands are saved and
/// compared under it, however the command was named.
pub(crate) fn listed_id(id: &str) -> &str {
    ribbon_entry(id).or_else(|| command_of_idle_entry(id)).unwrap_or(id)
}

/// Planned ribbon ids whose click runs a working command on the open drawing (#18985, #18995). The
/// ids stay planned, so a script calls the real commands; the click passes what the page knows.
fn runs_for_the_sheet(id: &str) -> bool {
    matches!(
        id,
        "drawing.update.planned"
            | "drawing.check.planned"
            | "drawing.revision_table"
            | "drawing.view.flat_pattern"
            | "drawing.dimension.from_model.planned"
    )
}

/// Runs `id`'s command: Flat Pattern View on the sheet shown (see [`flat_view`]), Model Dimensions on the
/// view selected on it, Update, Check Drawing and Revision Table on the open drawing. A refusal, Check
/// Drawing's answer or what Model Dimensions added goes on the status line.
fn run_for_the_sheet(app: &mut SolveApp, id: &str) {
    let encode = solidcraft_engine::doc::ids::encode;
    if id == "drawing.view.flat_pattern" {
        flat_view(app);
        return;
    }
    if id == "drawing.dimension.from_model.planned" {
        let Some(view) = crate::drawing_sheet_page::selected_drawing_view(app) else {
            app.set_status(tr!(app, "ui.drawing_ribbon.select_view_first").to_string(), true);
            return;
        };
        match app.run("drawing.dimension.from_model", serde_json::json!({"view": encode(view)})) {
            Ok(reply) => {
                let count = |list: &str| reply[list].as_array().map_or(0, Vec::len).to_string();
                let text = tr!(app, "ui.drawing_ribbon.model_dimensions_added", added = &count("added"), skipped = &count("skipped"));
                app.set_status(text, false);
            }
            Err(why) => say_refused(app, "drawing.dimension.from_model", &why),
        }
        return;
    }
    let Some(sheet) = active_sheet(app) else {
        app.set_status(app.tr("ui.drawing_ribbon.open_drawing_first").to_string(), true);
        return;
    };
    let (command, params) = match id {
        "drawing.check.planned" => return crate::drawing_check_job::start(app),
        "drawing.update.planned" => ("drawing.update", serde_json::json!({})),
        _ => ("drawing.table.add", serde_json::json!({"sheet": encode(sheet), "kind": "revision"})),
    };
    if let Err(why) = app.run(command, params) {
        say_refused(app, command, &why);
    }
}

/// Places the flat pattern view of the last sheet metal body, with Edit View open on it when the design has
/// others to choose from (#37216). Where the last one's flat is refused (a feature changed the body past what
/// its flat holds), it shows the last body that has one, and the status line says why.
fn flat_view(app: &mut SolveApp) {
    let encode = solidcraft_engine::doc::ids::encode;
    let mut place = serde_json::json!({"sheet": active_sheet(app).map(encode)});
    let mut bodies: Vec<String> = app.session.model.state().surface_sheets.iter().map(|sheet| sheet.body.to_string()).collect();
    let several = bodies.len() > 1;
    let (mut made, mut refused) = (app.run("drawing.view.flat", place.clone()), None);
    if let Err(why) = &made {
        refused = Some(why.clone());
        bodies.pop();
        while let Some(body) = bodies.pop().filter(|_| made.is_err()) {
            place["body"] = body.into();
            made = app.run("drawing.view.flat", place.clone());
        }
    }
    if let Ok(made) = &made
        && let Some(view) = made["view"].as_str().and_then(solidcraft_engine::doc::ids::decode).filter(|_| several)
    {
        edit_object(app, "view", view);
    }
    if let Some(why) = refused {
        app.set_status(refusal("drawing.view.flat", &why), made.is_err());
    }
}

/// The ribbon's Move to sheet and Copy to sheet: whether each copies. They open the sheet list
/// the sheet's menu shows for a selected view.
fn to_sheet(id: &str) -> Option<bool> {
    match id {
        "drawing.view.move_to_sheet.planned" => Some(false),
        "drawing.view.copy_to_sheet.planned" => Some(true),
        _ => None,
    }
}

/// The selected objects of the open drawing, in the order they were selected.
pub(crate) fn selected_objects(app: &SolveApp) -> Vec<u64> {
    let open = app.session.open_drawing;
    app.session
        .selection
        .iter()
        .filter_map(|s| match s {
            solidcraft_engine::Sel::Drawing { drawing, object } if open == Some(*drawing) => Some(*object),
            _ => None,
        })
        .collect()
}

/// Dismiss the current Drawing inspector without touching source or drawing data. The Drawing
/// Settings and Apply Drawing Template windows are not the inspector: they stay beside it and
/// beside each other, and each closes itself when Drawing, its tab or its drawing goes.
pub fn close_panel(app: &mut SolveApp) -> bool {
    let open = app.drawing_workspace.settings_open
        || app.drawing_workspace.options.is_some()
        || app.drawing_workspace.add_sheet.is_some()
        || app.drawing_workspace.first_sheet.is_some()
        || app.drawing_workspace.table_window.is_some();
    app.drawing_workspace.settings_open = false;
    app.drawing_workspace.margins = None;
    app.drawing_workspace.sheet_menu = None;
    app.drawing_workspace.rename_sheet = None;
    app.drawing_workspace.rename_view = None;
    app.drawing_workspace.options = None;
    app.drawing_workspace.placement = None;
    app.drawing_workspace.table_placing = None;
    app.drawing_workspace.note = None;
    app.drawing_workspace.revision_tag = None;
    app.drawing_workspace.placed_symbol = None;
    app.drawing_workspace.view_edit = None;
    app.drawing_workspace.detail = None;
    app.drawing_workspace.section = None;
    app.drawing_workspace.detail_edit = None;
    app.drawing_workspace.breaks = None;
    app.drawing_workspace.export = None;
    app.drawing_workspace.dimension = None;
    dimension::stop_picking_edge(app);
    app.drawing_workspace.dimension_centre = None;
    app.drawing_workspace.centre_hover = None;
    app.drawing_workspace.prefer_hidden_dimension = false;
    app.drawing_workspace.edge_hover = None;
    app.drawing_workspace.dimension_edit = None;
    app.drawing_workspace.centre_line = None;
    app.drawing_workspace.centre_align = None;
    app.drawing_workspace.balloon = None;
    app.drawing_workspace.balloon_edit = None;
    app.drawing_workspace.image = None;
    app.drawing_workspace.parts_list = None;
    app.drawing_workspace.shown_for = None;
    app.drawing_workspace.add_sheet = None;
    app.drawing_workspace.first_sheet = None;
    app.drawing_workspace.table_window = None;
    app.drawing_workspace.settings = None;
    open
}

/// Finish, from a placing tool's card or a right-click on the sheet (D08): the tool in hand keeps
/// what it made and is put away. Center Line with a line or circle started keeps it and stays in
/// hand for the next one ([`centre_line::finish_set`]). Only Cancel (Escape, the card's close
/// button) drops picks. Whether a panel closed.
pub(crate) fn finish_tool(app: &mut SolveApp) -> bool {
    if placing_dimension(app) && app.preferences.drawing_dimension_card && dimension::has_picks(app) {
        if let Some(reason) = dimension::refusal(app) {
            app.set_status(reason.to_owned(), true);
            return false;
        }
        if !dimension::place_preview(app) {
            // No click places it while the typed angle can't be read.
            let unread = dimension::angle_unread(app);
            app.set_status(if unread { tr!("ui.drawing_dimension_tool.not_an_angle") } else { tr!("ui.drawing_dimension_tool.place") }, true);
            return false;
        }
        // Enter also consumes a refused placement, leaving its picks and error in place.
        if dimension::has_picks(app) {
            return false;
        }
    }
    if placing_centre_line(app) && centre_line::finish_set(app) {
        return false;
    }
    close_panel(app)
}

/// Esc with the panel open: a tool's or a double-click's panel closes (true), and the selection
/// stays for the next Esc. The panel that shows the selected object's options is not a step of its
/// own: Esc clears the selection, as in a sketch, and the panel goes with it. With no panel open,
/// Esc closes a window: Apply Drawing Template first, then Drawing Settings.
pub(crate) fn escape_panel(app: &mut SolveApp) -> bool {
    if placing_break(app) && app.drawing_workspace.breaks.as_mut().is_some_and(|draft| draft.first.take().is_some()) {
        return true;
    }
    let state = &app.drawing_workspace;
    if state.shown_for.is_some() && state.options.and_then(Tool::object) == state.shown_for {
        return false;
    }
    close_panel(app) || app.drawing_workspace.apply_template.take().is_some() || app.drawing_workspace.drawing_settings.take().is_some()
}

/// The one view, dimension, note, balloon or revision tag selected shows its options in the right panel, where a tool
/// shows its own, and they go when it is no longer the selection. A tool in hand, the sheet's
/// settings or a panel opened another way stays as it is; the panel closed by hand stays closed
/// until the selection changes.
pub(crate) fn follow_selection(app: &mut SolveApp) {
    let one = match selected_objects(app)[..] {
        [object] => Some(object),
        _ => None,
    };
    if one == app.drawing_workspace.selection_seen {
        return;
    }
    app.drawing_workspace.selection_seen = one;
    let state = &app.drawing_workspace;
    let ours = state.shown_for.is_some() && state.options.and_then(Tool::object) == state.shown_for;
    let free =
        !state.settings_open && state.add_sheet.is_none() && state.first_sheet.is_none() && state.placement.is_none() && state.options.is_none();
    if !ours && !free {
        app.drawing_workspace.shown_for = None;
        return;
    }
    if ours {
        close_panel(app);
    }
    // A table opens nothing when picked: its editor waits for a double-click.
    let kind = one
        .and_then(|object| kinds::editor(app.session.drawing("drawing.inspect").ok()?, object))
        .filter(|editor| editor.opens_on_select())
        .map(kinds::Editor::page);
    if let (Some(object), Some(kind)) = (one, kind) {
        edit_object(app, kind, object);
        app.drawing_workspace.shown_for = Some(object);
    }
}

fn prepare_editor(app: &mut SolveApp, command: &str) -> bool {
    prepare_editor_with(app, command, &serde_json::Value::Null)
}

fn prepare_editor_with(app: &mut SolveApp, command: &str, params: &serde_json::Value) -> bool {
    match crate::sketch_view::prepare_edit(app, command, params) {
        Ok(_) => {
            app.prepared_edit_starts.insert(app.session.uid, command.into());
            true
        }
        Err(error) => {
            say_refused(app, command, &error);
            false
        }
    }
}

/// Toolbar clicks inspect options. Engine execution still uses command parameters directly.
pub fn start(app: &mut SolveApp, id: &str) -> bool {
    start_from(app, id, None)
}

/// [`start`] from the ribbon button at `opener` (none from a key or the command search): a list
/// it opens, such as Move to sheet's, goes under that button.
pub fn start_from(app: &mut SolveApp, id: &str, opener: Option<Rect>) -> bool {
    // Select All selects what is on the sheet shown.
    if id == "select.all" && active(app) && app.session.open_drawing.is_some() {
        let sheet = active_sheet(app).map(solidcraft_engine::doc::ids::encode);
        if let Err(error) = app.run("select.all", serde_json::json!({"sheet": sheet})) {
            say_refused(app, "select.all", &error);
        }
        return true;
    }
    // Revision Table puts the drawing's revision table on the sheet shown, and a drawing with no
    // revision yet gets its first: First Issue, dated today, Drawn the name last given.
    if id == "drawing.revision_table" && active(app) && app.session.open_drawing.is_some() {
        let sheet = active_sheet(app).map(solidcraft_engine::doc::ids::encode);
        let first = crate::revision_dialog::first_row(app);
        if let Err(error) = app.run(id, serde_json::json!({"sheet": sheet, "first": first})) {
            say_refused(app, id, &error);
        }
        return true;
    }
    // Add Drawing Revision asks for the row's texts first.
    if id == "drawing.revision" && active(app) && app.session.open_drawing.is_some() {
        crate::revision_dialog::open(app);
        return true;
    }
    // Print works on the open drawing from any workspace: its key pressed in Design, with a drawing
    // still open, prints that drawing too, rather than running the command with no file (#32638).
    if id == "drawing.print" && app.session.open_drawing.is_some() {
        print::start(app);
        return true;
    }
    // Renumber goes by the sheet shown: its only parts list, else the drawing's only one (#3874).
    if id == "drawing.parts_list.renumber" && active(app) && app.session.open_drawing.is_some() {
        let params = match active_sheet(app) {
            Some(sheet) => serde_json::json!({"sheet": solidcraft_engine::doc::ids::encode(sheet)}),
            None => serde_json::json!({}),
        };
        if let Err(error) = app.run(id, params) {
            say_refused(app, id, &error);
        }
        return true;
    }
    // The File menu's current-view DXF entry exports the sheet when a drawing is open.
    let sheet_dxf = id == "file.export_view_dxf" && app.session.open_drawing.is_some();
    let id = if sheet_dxf { "drawing.export" } else { id };
    if !active(app) || !can_open_options(id) {
        return false;
    }
    if id == templates::SAVE {
        // Only the save picker opens, so the panels open stay open.
        templates::save(app);
        return true;
    }
    if let Some(copy) = to_sheet(id) {
        if crate::drawing_sheet_page::selected_drawing_view(app).is_some() {
            app.open_choice_menu(opener, crate::context_menu::Target::ViewToSheet { copy });
        } else {
            app.set_status(tr!(app, "ui.drawing_view_to_sheet.select_view").to_string(), true);
        }
        return true;
    }
    let command = match id {
        "drawing.view.base.planned" | "drawing.view.pictorial" => "drawing.view.base",
        "drawing.view.projected.planned" => "drawing.view.projected",
        "drawing.dimension" => "drawing.dimension.add",
        "drawing.note" => "drawing.note.add",
        "drawing.gdt" => "drawing.gdt.frame.add",
        "drawing.datum" => "drawing.gdt.datum.add",
        "drawing.parts_list" => "drawing.table.add",
        "drawing.balloon" => "drawing.balloon.add",
        "drawing.centre_mark" => "drawing.center_mark.add",
        "drawing.centre_line" => "drawing.center_line.add",
        "drawing.image" => "drawing.image.add",
        "drawing.revision.tag.add.planned" => "drawing.revision.tag.add",
        command => command,
    };
    if !prepare_editor(app, command) {
        return true;
    }
    close_panel(app);
    match id {
        "drawing.sheet.add" => open_add_sheet(app),
        "drawing.sheet.set" => app.drawing_workspace.settings_open = true,
        drawing_settings::COMMAND => app.drawing_workspace.drawing_settings = drawing_settings::open(app),
        templates::APPLY => app.drawing_workspace.apply_template = templates::ApplyTemplate::open(app),
        "drawing.view.base" | "drawing.view.base.planned" => {
            app.drawing_workspace.placement = placement::Placement::new(app);
            app.drawing_workspace.options = Some(Tool::Base);
        }
        "drawing.view.pictorial" => {
            app.drawing_workspace.placement = placement::Placement::pictorial(app);
            app.drawing_workspace.options = Some(Tool::Base);
        }
        "drawing.image" => {
            app.drawing_workspace.options = Some(Tool::Image);
            insert_image::start(app);
        }
        "drawing.view.break" => {
            breaks::start(app);
            app.drawing_workspace.options = Some(Tool::Break);
        }
        "drawing.gdt" => {
            gdt::start(app, gdt::Kind::Frame, None);
            app.drawing_workspace.options = Tool::for_command(id);
        }
        "drawing.datum" => {
            gdt::start(app, gdt::Kind::Datum, None);
            app.drawing_workspace.options = Tool::for_command(id);
        }
        _ if runs_for_the_sheet(id) => run_for_the_sheet(app, id),
        _ => app.drawing_workspace.options = Tool::for_command(id),
    }
    if sheet_dxf {
        let form = export::opening_form(app);
        app.drawing_workspace.export.get_or_insert(form).format = export::DXF_FORMAT;
    }
    true
}

/// Section View on view `parent`'s right-click menu: the tool, as the ribbon's button opens it, with
/// that view picked, so the first click starts its line.
pub(crate) fn start_section(app: &mut SolveApp, parent: u64) -> bool {
    let sheet = app.session.drawing("drawing.inspect").ok().and_then(|d| d.view(parent)).map(|view| view.sheet);
    if sheet.is_none() || !start(app, "drawing.view.section.planned") || !placing_section(app) {
        return false;
    }
    app.drawing_workspace.section = Some(section::Draft { sheet, parent: Some(parent), ..section::Draft::default() });
    true
}

pub(crate) fn start_projected(app: &mut SolveApp, parent: u64) -> bool {
    if !prepare_editor(app, "drawing.view.projected") {
        return false;
    }
    let Some(tool) = placement::Placement::from_parent(app, parent) else { return false };
    close_panel(app);
    app.drawing_workspace.placement = Some(tool);
    app.drawing_workspace.options = Some(Tool::Projected);
    true
}

/// Align to Edge on centre marks `marks` (#32487): the Center Mark tool opens to turn them to lie
/// along the next straight edge clicked ([`centre_mark::on_sheet`]). Whether it opened.
pub(crate) fn start_aligning_marks(app: &mut SolveApp, marks: Vec<u64>) -> bool {
    if marks.is_empty() || !prepare_editor(app, "drawing.center_mark.align") {
        return false;
    }
    close_panel(app);
    app.drawing_workspace.options = Some(Tool::CentreMark);
    app.drawing_workspace.centre_align = Some(marks);
    true
}

/// Hide in This View (#22107): view `view` of the open drawing leaves `body` out, added to the
/// bodies it leaves out now (its own list, or the one it takes from its parent, which becomes its
/// own). One `drawing.view.edit`, one undo step. A body already left out changes nothing.
pub(crate) fn hide_body_in_view(app: &mut SolveApp, view: u64, body: solidcraft_engine::doc::drawing_view::HiddenBody) -> Result<(), String> {
    let drawing = app.session.drawing("drawing.inspect").map_err(|error| error.to_string())?;
    let resolved = drawing.resolve_view(view).map_err(|error| error.to_string())?;
    let mut hidden: Vec<_> = resolved.hide_bodies.value.as_deref().unwrap_or_default().to_vec();
    if hidden.contains(&body) {
        return Ok(());
    }
    hidden.push(body);
    app.run("drawing.view.edit", serde_json::json!({"view": solidcraft_engine::doc::ids::encode(view), "set": {"hide_bodies": hidden}}))
        .map(|_| ())
        .map_err(|error| refusal("drawing.view.edit", &error))
}

/// Edit View on view `view`, its Name field ready to type in (#24734). A detail view's card has no
/// Name field, so a detail is renamed in Edit View too, as its View settings… opens it.
pub(crate) fn rename_view(app: &mut SolveApp, view: u64) {
    if app.session.drawing("drawing.inspect").ok().and_then(|drawing| drawing.view(view)).is_none() {
        return;
    }
    edit_object(app, "view", view);
    if app.drawing_workspace.options == Some(Tool::Detail(Some(view))) {
        app.drawing_workspace.options = Some(Tool::Edit(Some(view)));
    }
    app.drawing_workspace.rename_view = Some(view);
}

/// Edit object `object` of the open drawing, as a double-click on it at `at` does (the menu's Edit,
/// with `at` where the menu was opened).
pub(crate) fn edit(app: &mut SolveApp, object: u64, at: egui::Pos2) {
    let Some(kind) = app.session.drawing("drawing.inspect").ok().and_then(|drawing| page_for(drawing, object)) else { return };
    // A dimension's or a note's text is edited where it is drawn; the menu has no pointer on it,
    // so the box opens where the menu was opened.
    // From a row of the browser there is no place on the sheet to put the box: its options open.
    let on_sheet = app.viewport.rect.is_some_and(|sheet| sheet.contains(at)) && !crate::shell::covered(app, at);
    if on_sheet && edit_in_place(app, object, at) {
        return;
    }
    edit_object(app, kind, object);
}

/// A double-click on a dimension or a one-line note edits its text where it is, in the box a
/// sketch dimension's value is typed in (true: the box opened at `at`). Anything else (a view, a
/// table, a chain dimension, a note with fields or several lines) has no single text: its options
/// open instead ([`edit_object`]).
pub(crate) fn edit_in_place(app: &mut SolveApp, object: u64, at: egui::Pos2) -> bool {
    use crate::dim_view::SheetText;
    use solidcraft_engine::geom::cell::Part;
    let Ok(drawing) = app.session.drawing("drawing.inspect").cloned() else { return false };
    let (target, title, text) = if drawing.dimension(object).is_some() {
        let Ok(read) = app.run("drawing.dimension.inspect", serde_json::json!({"dimension": solidcraft_engine::doc::ids::encode(object)})) else {
            return false;
        };
        // Its text as a template (`{value}` is its measured number); a chain has none.
        if read["text"].is_null() {
            return false;
        }
        let text = read["record"]["override_text"].as_str().unwrap_or(solidcraft_engine::doc::drawing::dimension::VALUE_TOKEN);
        if text.contains('\n') {
            return false;
        }
        (SheetText::Dimension(object), "ui.drawing_panel.dimension", text.to_owned())
    } else if let Some(note) = drawing.notes.by_id(object) {
        let text = note.content.0.iter().map(|part| if let Part::Text(text) = part { Some(text.as_str()) } else { None }).collect::<Option<String>>();
        let Some(text) = text.filter(|text| !text.contains('\n')) else { return false };
        (SheetText::Note(object), "ui.drawing_panel.note", text)
    } else {
        return false;
    };
    let encode = solidcraft_engine::doc::ids::encode;
    let (command, params) = match &target {
        SheetText::Dimension(id) => ("drawing.dimension.edit", serde_json::json!({"dimension": encode(*id), "set": {"override_text": &text}})),
        SheetText::Note(id) => ("drawing.note.edit", serde_json::json!({"note": encode(*id), "set": {"content": &text}})),
        SheetText::TitleCell { .. } | SheetText::FrameCell { .. } => return false,
    };
    // Check the actual, already validated receiver before committing the prior sketch. The
    // parameters describe editor entry only; opening the field never changes its text.
    if app.session.open_drawing != Some(drawing.id) || !prepare_editor_with(app, command, &params) {
        return false;
    }
    // The Dimension tool stays in hand while one of its sheet's dimensions is edited, as in a
    // sketch; any other panel gives way to the box.
    if !placing_dimension(app) {
        close_panel(app);
    }
    crate::dim_view::edit_sheet_text(target, solidcraft_ui_text::tr_by_id(title), text, at);
    true
}

/// A double-click on a text cell of the sheet's title block or a value field of a GOST frame edits
/// what it shows, where it is, in the box a dimension's or a note's text is typed in (true: the box
/// opened at `at`). `point` is the pointer on paper. A cell that shows a logo or the projection
/// symbol has no text.
pub(crate) fn edit_title_cell(app: &mut SolveApp, sheet: u64, point: Vec2, at: egui::Pos2) -> bool {
    use solidcraft_engine::doc::ids::encode;
    use solidcraft_engine::geom::drawing_sheet::FrameField;
    let Ok(drawing) = app.session.drawing("drawing.inspect").cloned() else { return false };
    let record = drawing.sheets.iter().find(|record| record.id == sheet);
    let frame: Option<FrameField> = record.and_then(|record| {
        let layout = drawing.sheet_border_layout(record).ok().flatten()?;
        let field = layout.frame_fields().into_iter().find(|field| field.rect.contains(point))?;
        // The duplicate designation is a frame field too, but editing it still names a title-block
        // text cell: without one, offer no editor rather than sending an override validation refuses.
        solidcraft_engine::doc::drawing::fields::overridable(record.title_block.as_ref(), layout.gost_2_104, field.name).then_some(field)
    });
    let (name, title, target, cells) = if let Some(field) = frame {
        (
            field.name.to_string(),
            field.caption.to_string(),
            crate::dim_view::SheetText::FrameCell { sheet, cell: field.name.to_string() },
            "frame_cells",
        )
    } else {
        let Some(cell) = title_cell_at(&drawing, sheet, point) else { return false };
        // Titled as the sheet prints the cell's label, in the drawing's language.
        let title = cell
            .label
            .as_ref()
            .map_or_else(|| cell.name.clone(), |label| solidcraft_engine::paper_words::resolve(&drawing.language, &label.text).into_owned());
        (cell.name.clone(), title, crate::dim_view::SheetText::TitleCell { sheet, cell: cell.name.clone() }, "title_block_cells")
    };
    let Ok(read) = app.run("drawing.inspect", serde_json::json!({})) else { return false };
    let text = read["sheets"]
        .as_array()
        .and_then(|sheets| sheets.iter().find(|s| s["id"].as_str() == Some(encode(sheet).as_str())))
        .and_then(|s| s[cells].as_array()?.iter().find(|c| c["name"].as_str() == Some(name.as_str())))
        .and_then(|c| c["text"].as_str().map(str::to_owned));
    let Some(text) = text.filter(|text| !text.contains('\n')) else { return false };
    let mut overrides = serde_json::Map::new();
    overrides.insert(name, serde_json::json!(&text));
    let params = serde_json::json!({"sheet": encode(sheet), "title_block_overrides": overrides});
    if app.session.open_drawing != Some(drawing.id) || !prepare_editor_with(app, "drawing.sheet.set", &params) {
        return false;
    }
    close_panel(app);
    crate::dim_view::edit_sheet_text(target, &title, text, at);
    true
}

/// The text cell of sheet `sheet`'s title block at paper point `point`, if one is there: what a
/// double-click edits and a right-click puts a logo in. A cell that shows the projection symbol is
/// none.
pub(crate) fn title_cell_at(
    drawing: &solidcraft_engine::doc::drawing::Drawing,
    sheet: u64,
    point: Vec2,
) -> Option<&solidcraft_engine::geom::title_block::Cell> {
    use solidcraft_engine::geom::title_block::CellKind;
    let record = drawing.sheets.iter().find(|record| record.id == sheet)?;
    // The block where it is drawn: on an explicit-ASME sheet the zones move it (#26830).
    let placed = drawing.sheet_title_block_layout(record).ok()??;
    let block = record.title_block.as_ref()?;
    let (cell, _) = block.cells.iter().zip(&placed.cells).find(|(_, placed)| placed.rect.contains(point))?;
    matches!(cell.kind, CellKind::Text(_)).then_some(cell)
}

/// Where object `object` of `drawing` is edited, by what it is, as [`edit_object`] names it: a page
/// of the right panel or a tool card (a parts list's included), or for a revision table the table
/// window ([`kinds::editor`]). The one rule a double-click, a Browser row's Open, the sheet menu's
/// Edit and the selection follow.
pub(crate) fn page_for(drawing: &solidcraft_engine::doc::drawing::Drawing, object: u64) -> Option<&'static str> {
    kinds::editor(drawing, object).map(kinds::Editor::page)
}

pub(super) fn edit_object(app: &mut SolveApp, kind: &str, object: u64) {
    let Ok(drawing) = app.session.drawing("drawing.inspect") else { return };
    let Some(editor) = kinds::editor(drawing, object).filter(|editor| editor.page() == kind) else { return };
    let (command, receiver) = editor.command();
    let params = serde_json::Value::Object(serde_json::Map::from_iter([
        (receiver.into(), serde_json::json!(solidcraft_engine::doc::ids::encode(object))),
        ("set".into(), serde_json::json!({})),
    ]));
    if !prepare_editor_with(app, command, &params) {
        return;
    }
    let tool = match editor {
        // A detail view has its own card (#25423); its other settings are a button away there.
        kinds::Editor::View if detail::is_detail(app, object) => Tool::Detail(Some(object)),
        kinds::Editor::View => Tool::Edit(Some(object)),
        kinds::Editor::Dimension => Tool::Dimension(Some(object)),
        kinds::Editor::Note => Tool::Note(Some(object)),
        kinds::Editor::Balloon => Tool::Balloon(Some(object)),
        kinds::Editor::RevisionTag => Tool::RevisionTag(Some(object)),
        kinds::Editor::PartsList => Tool::PartsList(Some(object)),
        kinds::Editor::FeatureFrame => Tool::Gdt(Some(object)),
        kinds::Editor::DatumFeature => Tool::Datum(Some(object)),
        kinds::Editor::PlacedSymbol => Tool::PlacedSymbol(object),
        // A revision table's editor is the table window, in place of whatever the right panel showed.
        kinds::Editor::RevisionTable => {
            close_panel(app);
            return table_window::open(app, object);
        }
    };
    close_panel(app);
    match tool {
        Tool::Gdt(_) => gdt::start(app, gdt::Kind::Frame, Some(object)),
        Tool::Datum(_) => gdt::start(app, gdt::Kind::Datum, Some(object)),
        _ => {}
    }
    app.drawing_workspace.options = Some(tool);
}

pub(crate) fn covered_rects(app: &SolveApp) -> Vec<Rect> {
    if !active(app) || app.preferences.drawing_sheets_visibility != "legacy" {
        return Vec::new();
    }
    [app.drawing_workspace.strip, app.drawing_workspace.settings].into_iter().flatten().collect()
}

pub(crate) fn settings_rect(app: &SolveApp) -> Option<Rect> {
    active(app).then_some(app.drawing_workspace.settings).flatten()
}

fn panel_width(app: &SolveApp) -> f32 {
    if app.preferences.drawing_panel_width.is_finite() { app.preferences.drawing_panel_width.clamp(240.0, 560.0) } else { 320.0 }
}

/// The sheet page draws the open drawing's sheet; with no drawing open there is no paper, sample
/// geometry or camera, only a note.
pub fn show(app: &mut SolveApp, ui: &mut egui::Ui) {
    follow_selection(app);
    if crate::drawing_sheet_page::show(app, ui) {
        return;
    }
    show_setup(app, ui);
}

/// The page that makes a drawing, filling `ui`: shown while no drawing is open.
pub(crate) fn show_setup(app: &mut SolveApp, ui: &mut egui::Ui) {
    let rect = ui.max_rect();
    app.viewport.rect = Some(rect);
    let t = Tokens::get();
    ui.painter().rect_filled(rect, 0.0, t.viewport_top);
    let bounds = crate::shell::workspace_content(app, rect);
    first_sheet::show(app, ui, bounds);
}

const SHEETS_VISIBILITY: [(&str, &str); 4] = [
    ("multiple", "ui.drawing_sheets.multiple"),
    ("always", "ui.drawing_sheets.always"),
    ("off", "ui.drawing_sheets.off"),
    ("legacy", "ui.drawing_sheets.legacy"),
];

pub(crate) fn valid_sheets_visibility(value: &str) -> bool {
    SHEETS_VISIBILITY.iter().any(|(key, _)| *key == value)
}

pub(crate) fn sheets_visibility_choice(app: &mut SolveApp, ui: &mut egui::Ui) {
    let choices = SHEETS_VISIBILITY.map(|(_, label)| app.tr_by_id(label).to_string());
    let choices = choices.each_ref().map(String::as_str);
    let current = SHEETS_VISIBILITY.iter().position(|(key, _)| *key == app.preferences.drawing_sheets_visibility).unwrap_or_default();
    let mut selected = current;
    let response = ui_kit::dropdown(ui, "drawing_sheets_visibility", &mut selected, &choices);
    crate::scenario::publish_target("prefs:drawing_sheets_visibility", response.rect);
    if selected != current
        && let Some((key, _)) = SHEETS_VISIBILITY.get(selected)
        && app.preferences.drawing_sheets_visibility != *key
    {
        app.drawing_workspace.sheets_override = None;
        app.preferences.drawing_sheets_visibility = (*key).into();
    }
}

/// Add a Sheet from this window's view menu without visiting another window's Sheet.
pub(crate) fn new_sheet_from_view_menu(app: &mut SolveApp) -> Result<(), String> {
    if !crate::workspace::switcher_available(app) {
        return Err(tr!("workspace_focus.finish_operation").into());
    }
    let drawing = (app.docs.views.active().kind == solidcraft_views::ViewKind::Sheet)
        .then(|| crate::sheet_views::resolve(app, app.docs.views.active().subject.as_deref()).ok().map(|(drawing, _)| drawing))
        .flatten()
        .or(app.session.open_drawing.filter(|drawing| app.session.doc.drawing(*drawing).is_some()))
        .or_else(|| app.session.doc.drawings.first().map(|drawing| drawing.id));
    let Some(drawing) = drawing else { return crate::workspace::enter(app, "drawing") };
    let previous = app.session.open_drawing.replace(drawing);
    if prepare_editor(app, "drawing.sheet.add") {
        open_add_sheet(app);
    }
    app.session.open_drawing = previous;
    Ok(())
}

fn open_add_sheet(app: &mut SolveApp) {
    if let Some(form) = panels::AddSheet::open(app) {
        close_panel(app);
        app.drawing_workspace.add_sheet = Some(form);
    }
}

fn sheet_settings_actions(app: &mut SolveApp, ui: &mut egui::Ui) {
    let Some(active) = active_sheet(app) else { return };
    let Ok(drawing) = app.session.drawing("drawing.inspect").cloned() else { return };
    if drawing.sheets.len() > 1 && !sheets_visible(app) && app.preferences.drawing_sheets_visibility != "legacy" {
        let active_name = drawing.sheets.iter().find(|sheet| sheet.id == active).map(|sheet| tr_sheet_name(&sheet.name)).unwrap_or_default();
        let label = tr!(app, "ui.drawing_sheets.active").to_string();
        ui_kit::row(ui, &label, |ui| {
            ui_kit::dropdown_menu(ui, "drawing_active_sheet", &active_name, |ui| {
                for sheet in &drawing.sheets {
                    let key = format!("drawing_active_sheet:{}", sheet.id);
                    if ui_kit::list_picker(ui, &key, &tr_sheet_name(&sheet.name), sheet.id == active).clicked() {
                        select_sheet(app, sheet.id);
                    }
                }
            });
        });
    }
    if !sheets_visible(app) && ui_kit::button(ui, tr!(app, "ui.drawing_sheets.add"), ui_kit::Button::Normal).clicked() {
        open_add_sheet(app);
    }
}

fn toggle_sheet_settings(app: &mut SolveApp) {
    let open = !app.drawing_workspace.settings_open;
    close_panel(app);
    app.drawing_workspace.settings_open = open;
}

pub(crate) fn sheets_visible(app: &SolveApp) -> bool {
    if !active(app) || app.preferences.drawing_sheets_visibility == "legacy" {
        return false;
    }
    let Ok(drawing) = app.session.drawing("drawing.inspect") else { return false };
    if app.preferences.drawing_sheets_visibility == "off" {
        return false;
    }
    app.drawing_workspace
        .sheets_override
        .filter(|(id, _)| *id == (app.session.uid, drawing.id))
        .map_or_else(|| app.preferences.drawing_sheets_visibility == "always" || drawing.sheets.len() > 1, |(_, open)| open)
}

pub(crate) fn set_sheets_visible(app: &mut SolveApp, open: bool) {
    if active(app)
        && let Ok(drawing) = app.session.drawing("drawing.inspect")
        && sheets_visible(app) != open
    {
        app.drawing_workspace.sheets_override = Some(((app.session.uid, drawing.id), open));
    }
}

pub(crate) fn sheets_section(app: &mut SolveApp, ui: &mut egui::Ui) {
    let Ok(drawing) = app.session.drawing("drawing.inspect").cloned() else { return };
    let id = ("drawing_sheets", app.session.uid, drawing.id);
    let t = Tokens::get();
    let selected = active_sheet(app);
    let top = ui.next_widget_position().y;
    let body = egui::ScrollArea::vertical().id_salt(id).min_scrolled_height(0.0).show(ui, |ui| {
        for pair in drawing.sheets.chunks(2) {
            ui.spacing_mut().item_spacing.x = t.space_4;
            ui.columns(2, |columns| {
                for (ui, sheet) in columns.iter_mut().zip(pair) {
                    let width = ui.available_width();
                    ui.push_id(sheet.id, |ui| sheet_card(app, ui, &drawing, sheet, width, selected == Some(sheet.id)));
                }
            });
        }
    });
    crate::panel_runtime::report_content_extent(ui, top, body.content_size.y, false);
}

fn sheet_card(
    app: &mut SolveApp,
    ui: &mut egui::Ui,
    drawing: &solidcraft_engine::doc::drawing::Drawing,
    sheet: &solidcraft_engine::doc::drawing::Sheet,
    width: f32,
    selected: bool,
) {
    let t = Tokens::get();
    let accent = solidcraft_theme::TabAccent::current(ui.ctx());
    let row = ui_kit::row_height();
    let (card, _) = ui.allocate_exact_size(vec2(width, t.space_24 * 3.5 + row), Sense::hover());
    let photo = Rect::from_min_max(card.min, pos2(card.right(), card.bottom() - row));
    let rect = photo.shrink(t.space_4);
    let bottom = Rect::from_min_max(pos2(card.left(), photo.bottom()), card.max);
    let menu = Rect::from_min_max(pos2((bottom.right() - row).max(bottom.left()), bottom.top()), bottom.right_bottom());
    let name = Rect::from_min_max(pos2((bottom.left() + t.space_8).min(menu.left()), bottom.top()), menu.left_bottom());
    let key = solidcraft_engine::doc::ids::encode(sheet.id);
    let target = format!("drawing:sheets:sheet:{key}");
    let response = ui.interact(photo, ui.scope_id().with(&target), Sense::click());
    let shown = tr_sheet_name(&sheet.name);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, &shown));
    crate::scenario::publish_target(&target, photo);
    ui.painter().rect_filled(
        card,
        t.radius_md,
        if selected {
            accent.soft
        } else if response.hovered() {
            t.hover
        } else {
            t.pref_well
        },
    );
    ui.painter().rect_stroke(
        rect,
        t.radius_sm,
        t.control_border_stroke(if selected { accent.ink } else { t.control_border }),
        egui::StrokeKind::Inside,
    );
    paint_sheet_thumbnail(ui, rect, app, drawing, sheet);
    let ink = if selected { accent.ink } else { t.form_ink };
    let label = egui::RichText::new(shown).size(t.font_label).color(ink);
    let label = if selected { label.strong() } else { label };
    let name_response = ui.put(name, egui::Label::new(label).truncate().sense(Sense::click()));
    if response.clicked() || name_response.clicked() {
        select_sheet(app, sheet.id);
        // With sheets as design views, the card brings that sheet's view forward (opening it when
        // none is open), so the canvas shows the sheet clicked.
        if app.preferences.design_sub_tab_sheets
            && let Err(error) = crate::sheet_views::open_in(app, drawing.id, sheet.id, false)
        {
            app.set_status(error, true);
        }
    }

    let menu_button = ui_kit::icon_button_at(ui, menu, "dots", tr!(app, "ui.drawing_sheets.actions"));
    crate::scenario::publish_target(&format!("drawing:sheets:menu:{key}"), menu_button.rect);
    if menu_button.clicked() {
        let owner = (app.session.uid, drawing.id);
        let row = MenuRow::Sheet(sheet.id);
        let open = app.drawing_workspace.sheet_menu.as_ref().is_some_and(|menu| menu.owner == owner && menu.row == row);
        if open {
            app.drawing_workspace.sheet_menu = None;
        } else {
            open_sheet_menu(app, drawing.id, row, ui_kit::MenuAnchor::Rect(menu));
        }
    }
}

/// The row a Browser or sheet-card menu belongs to: one sheet, or the drawing itself (#19048).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum MenuRow {
    Sheet(u64),
    Drawing,
}

/// The open row menu: the (document, drawing) it belongs to, and which row.
struct SheetMenu {
    owner: (u64, u64),
    row: MenuRow,
    /// The button the menu hangs from, or the point of the right-click that opened it.
    anchor: ui_kit::MenuAnchor,
    first: bool,
}

fn open_sheet_menu(app: &mut SolveApp, drawing: u64, row: MenuRow, anchor: ui_kit::MenuAnchor) {
    app.drawing_workspace.sheet_menu = Some(SheetMenu { owner: (app.session.uid, drawing), row, anchor, first: true });
}

/// The sheet menu's Move up and Move down: entry id, label, why it is off at that end, and the
/// step to the neighbour the sheet swaps with.
const SHEET_MOVES: [(&str, &str, &str, isize); 2] = [
    ("move_up", "ui.drawing_sheets.move_up", "ui.drawing_sheets.at_start", -1),
    ("move_down", "ui.drawing_sheets.move_down", "ui.drawing_sheets.at_end", 1),
];

/// The drawing's sheet ids with `sheet` swapped with its neighbour `step` places on; `None` past
/// either end, or for a sheet the drawing lacks.
fn step_order(drawing: &solidcraft_engine::doc::drawing::Drawing, sheet: u64, step: isize) -> Option<Vec<u64>> {
    let mut order: Vec<u64> = drawing.sheets.iter().map(|s| s.id).collect();
    let at = order.iter().position(|id| *id == sheet)?;
    let to = at.checked_add_signed(step).filter(|to| *to < order.len())?;
    order.swap(at, to);
    Some(order)
}

/// Put the open drawing's sheets in `order` (every sheet's id): one undo step, none for the same
/// order. A refusal goes to the status line.
pub(crate) fn reorder_sheets(app: &mut SolveApp, order: &[u64]) {
    let sheets: Vec<String> = order.iter().copied().map(solidcraft_engine::doc::ids::encode).collect();
    if let Err(error) = app.run("drawing.sheet.reorder", serde_json::json!({ "sheets": sheets })) {
        say_refused(app, "drawing.sheet.reorder", &error);
    }
}

fn show_sheet_menu(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut menu) = app.drawing_workspace.sheet_menu.take() else { return };
    let (document, drawing_id) = menu.owner;
    if !active(app) || app.session.uid != document {
        return;
    }
    let Ok(drawing) = app.session.drawing("drawing.inspect").cloned() else { return };
    if drawing.id != drawing_id {
        return;
    }
    use ui_kit::Item;
    let items = match menu.row {
        MenuRow::Drawing => {
            // Each is off with the engine's own refusal (a sheet sketch open).
            let refusal = |id: &str| {
                solidcraft_engine::find_command(id).and_then(|spec| spec.allowed(&app.session).err()).map(|why| crate::i18n::tr_diagnostic(&why))
            };
            vec![
                Item::heading(&drawing.name),
                Item::action(drawing_settings::COMMAND, tr!(app, "cmd.drawing_set"), "settings"),
                Item::action(templates::APPLY, tr!(app, "cmd.drawing_template_apply"), "import").off_because(refusal(templates::APPLY)),
                Item::action(templates::SAVE, tr!(app, "cmd.drawing_template_save"), "save").off_because(refusal(templates::SAVE)),
                Item::sep(),
                Item::action("delete", tr!(app, "cmd.drawing_delete"), "delete").off_because(refusal("drawing.delete")),
            ]
        }
        MenuRow::Sheet(sheet_id) => {
            let Some(sheet) = drawing.sheets.iter().find(|sheet| sheet.id == sheet_id) else { return };
            let [up, down] = SHEET_MOVES.map(|(id, label, end, step)| {
                Item::action(id, app.tr_by_id(label), "reorder")
                    .off_because(step_order(&drawing, sheet_id, step).is_none().then(|| app.tr_by_id(end).into()))
            });
            vec![
                Item::heading(&tr_sheet_name(&sheet.name)),
                Item::action("open_new", tr!(app, "sheet_views.open_new"), "sheet"),
                Item::action("settings", tr!(app, "cmd.drawing_sheet_set"), "settings"),
                Item::action("rename", app.tr_label("Rename"), "rename"),
                Item::action("duplicate", tr!(app, "ui.drawing_sheets.duplicate"), "copy")
                    .off_because(Some(tr!(app, "ui.drawing_first.unavailable").into())),
                Item::action("add", tr!(app, "ui.drawing_sheets.add"), "plus"),
                up,
                down,
                Item::sep(),
                Item::action("delete", tr!(app, "cmd.drawing_sheet_delete"), "delete")
                    .off_because((drawing.sheets.len() <= 1).then(|| tr!(app, "ui.drawing_sheets.last_sheet").into())),
            ]
        }
    };
    let id = egui::Id::unique(("drawing_sheet_actions", menu.owner, menu.row));
    let output = ui_kit::Menu::popup(ctx, id, menu.anchor, &items, menu.first);
    menu.first = false;
    if let Some(action) = output.picked {
        if action.id == "delete" {
            app.drawing_workspace.delete = Some((document, drawing_id, menu.row));
            return;
        }
        let MenuRow::Sheet(sheet_id) = menu.row else {
            if matches!(action.id.as_str(), drawing_settings::COMMAND | templates::APPLY | templates::SAVE) {
                start(app, &action.id);
            }
            return;
        };
        match action.id.as_str() {
            "open_new" => {
                if let Err(error) = crate::sheet_views::open_in(app, drawing_id, sheet_id, true) {
                    app.set_status(error, true);
                }
            }
            "settings" | "rename" => {
                select_sheet(app, sheet_id);
                start(app, "drawing.sheet.set");
                if action.id == "rename" {
                    app.drawing_workspace.rename_sheet = Some(sheet_id);
                }
            }
            "add" => {
                if let Some(form) = panels::AddSheet::open_after(app, Some(sheet_id)) {
                    close_panel(app);
                    app.drawing_workspace.add_sheet = Some(form);
                }
            }
            id => {
                if let Some(&(.., step)) = SHEET_MOVES.iter().find(|(move_id, ..)| *move_id == id)
                    && let Some(order) = step_order(&drawing, sheet_id, step)
                {
                    reorder_sheets(app, &order);
                }
            }
        }
        return;
    }
    if !output.close {
        app.drawing_workspace.sheet_menu = Some(menu);
    }
}

fn paint_sheet_thumbnail(
    ui: &egui::Ui,
    rect: Rect,
    app: &SolveApp,
    drawing: &solidcraft_engine::doc::drawing::Drawing,
    sheet: &solidcraft_engine::doc::drawing::Sheet,
) {
    let t = Tokens::get();
    let inner = rect.shrink(t.space_4);
    let Ok(size) = sheet.sheet.size_mm() else { return };
    if !inner.is_positive() || size.x <= 0.0 || size.y <= 0.0 {
        return;
    }
    let scale = (f64::from(inner.width()) / size.x).min(f64::from(inner.height()) / size.y);
    let page = Rect::from_center_size(inner.center(), vec2((size.x * scale) as f32, (size.y * scale) as f32));
    let painter = ui.painter().with_clip_rect(page.intersect(ui.clip_rect()));
    painter.rect_filled(page, t.radius_sm, t.paper_white);
    let at = |mm: Vec2| pos2(page.left() + (mm.x * scale) as f32, page.bottom() - (mm.y * scale) as f32);
    let stroke = Stroke::new(t.space_2 * 0.5, t.paper_ink);
    let resolved = drawing.resolved_sheet(sheet).ok();
    let sheet = resolved.as_deref().unwrap_or(sheet);
    if let Ok(Some(layout)) = sheet.border_layout() {
        painter.rect_stroke(Rect::from_two_pos(at(layout.drawing_border.min), at(layout.drawing_border.max)), 0.0, stroke, egui::StrokeKind::Inside);
    }
    if let Ok(Some(block)) = sheet.title_block_outline() {
        painter.rect_stroke(Rect::from_two_pos(at(block.min), at(block.max)), 0.0, stroke, egui::StrokeKind::Inside);
    }
    // Use cached extents without requesting work for another sheet on the UI thread.
    for view in drawing.views.iter().filter(|view| view.sheet == sheet.id) {
        if let Ok(centre) = drawing.view_centre(view.id) {
            if let Some(bounds) = solidcraft_engine::drawing_scene::cached_view_boundary(&app.session, drawing.id, view.id) {
                let outline = Rect::from_two_pos(at(bounds.min + centre), at(bounds.max + centre));
                painter.rect_stroke(outline, 0.0, stroke, egui::StrokeKind::Inside);
            } else {
                painter.circle_filled(at(centre), t.space_2, t.paper_ink);
            }
        }
    }
}

fn dock(app: &SolveApp) -> &str {
    match app.preferences.drawing_sheet_dock.as_str() {
        "bottom" => "bottom",
        "under_browser" if app.ui.show_browser => "under_browser",
        _ => "top",
    }
}

fn strip_size(app: &SolveApp, ui: &egui::Ui, destination: &str) -> egui::Vec2 {
    let t = Tokens::get();
    let label = ui_kit::ContentWidth::button(ui, solidcraft_ui_text::tr_label("Sheet unavailable"));
    let spacing = ui.spacing().item_spacing;
    let height = ui_kit::row_height().max(t.space_24);
    let measured = if destination == "under_browser" {
        vec2(label.max(t.space_10 + 3.0 * t.space_24 + 3.0 * spacing.x) + 10.0, height * 2.0 + spacing.y + 10.0)
    } else {
        vec2(label + t.space_10 + 3.0 * t.space_24 + 4.0 * spacing.x + 10.0, height + 10.0)
    };
    // Retain measured card dimensions; the font/control metrics cover a first frame or scale change.
    app.drawing_workspace.strip_sizes.get(usize::from(destination == "under_browser")).copied().flatten().map_or(measured, |size| size.max(measured))
}

fn needs_vertical(app: &SolveApp, available: Rect, width: f32) -> bool {
    app.ui.show_browser && app.shell.browser.is_some_and(|b| available.right() - b.right() - Tokens::get().space_8 < width)
}

fn strip_position(app: &SolveApp, available: Rect, destination: &str, size: egui::Vec2) -> egui::Pos2 {
    let gap = Tokens::get().space_8;
    let beside = app.shell.browser.map_or(available.left(), |b| b.right() + gap);
    let x = beside.clamp(available.left(), (available.right() - size.x).max(available.left()));
    match destination {
        "bottom" => pos2(x, (available.bottom() - size.y).max(available.top())),
        "under_browser" => app.shell.browser.map_or(available.min, |b| pos2(b.left(), b.bottom() + gap)),
        _ => pos2(x, available.top()),
    }
}

fn strip_target(app: &SolveApp, available: Rect, at: egui::Pos2) -> Option<&'static str> {
    if !available.contains(at) {
        return None;
    }
    let edge = Tokens::get().space_24 * 2.0;
    if at.y <= available.top() + edge {
        Some("top")
    } else if at.y >= available.bottom() - edge {
        Some("bottom")
    } else if app.ui.show_browser && app.shell.browser.is_some_and(|b| at.x <= b.right() && at.y >= b.top()) {
        Some("under_browser")
    } else {
        None
    }
}

/// Same grip and highlighted docking vocabulary as History; no document state changes.
fn strip_drag(app: &mut SolveApp, ui: &mut egui::Ui, available: Rect) {
    let grip = ui_kit::panel_grip(ui);
    let drag = ui
        .interact(grip.rect, ui.scope_id().with("drawing_sheet_grip"), Sense::drag())
        .on_hover_text(solidcraft_ui_text::tr_label("Dock sheet tabs"));
    crate::scenario::publish_target("drawing:sheets:grip", drag.rect);
    if drag.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
    let target = ui.ctx().pointer_latest_pos().and_then(|p| strip_target(app, available, p));
    if drag.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        if let Some(target) = target {
            let horizontal = strip_size(app, ui, "top");
            let target = if target != "under_browser" && needs_vertical(app, available, horizontal.x) { "under_browser" } else { target };
            let size = strip_size(app, ui, target);
            let zone = Rect::from_min_size(strip_position(app, available, target, size), size);
            let t = Tokens::get();
            let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, ui.scope_id().with("drawing_dock_preview")));
            painter.rect(zone, t.radius_lg, t.accent.gamma_multiply(0.18), Stroke::new(t.space_2, t.accent), egui::StrokeKind::Inside);
            crate::scenario::publish_rect("drawing:sheets:dock_preview", zone);
        }
    }
    if drag.drag_stopped()
        && let Some(target) = target
    {
        app.preferences.drawing_sheet_dock = target.into();
    }
    // Keyboard-accessible alternative to dragging, like History's layout menu.
    if let Some(item) = ui_kit::Menu::context_items(&drag, &dock_items(app)) {
        apply_dock_item(app, &item);
    }
}

fn dock_items(app: &SolveApp) -> Vec<ui_kit::Item> {
    [("top", "Dock at top"), ("bottom", "Dock at bottom"), ("under_browser", "Dock beneath Browser")]
        .into_iter()
        .map(|(value, label)| {
            let mut item =
                ui_kit::Item::action(value, solidcraft_ui_text::tr_label(label), "").on_if(value != "under_browser" || app.ui.show_browser);
            item.checked = Some(app.preferences.drawing_sheet_dock == value);
            item.radio = true;
            item
        })
        .collect()
}

fn apply_dock_item(app: &mut SolveApp, item: &ui_kit::Item) {
    if matches!(item.id.as_str(), "top" | "bottom" | "under_browser") {
        app.preferences.drawing_sheet_dock.clone_from(&item.id);
    }
}

fn icon_action(ui: &mut egui::Ui, id: &str, icon: &str, label: &str, enabled: bool) -> egui::Response {
    let (rect, _) = ui.allocate_exact_size(vec2(Tokens::get().space_24, Tokens::get().space_24), Sense::hover());
    let r = ui.add_enabled_ui(enabled, |ui| ui_kit::icon_button_at(ui, rect, icon, label)).inner;
    crate::scenario::publish_target(id, rect);
    r
}

/// Draw after Browser, so the strip can hug its measured right or bottom edge.
pub fn chrome(app: &mut SolveApp, ui: &mut egui::Ui, domain: Rect) {
    app.drawing_workspace.strip = None;
    if !active(app) || app.preferences.drawing_sheets_visibility != "legacy" {
        return;
    }
    let mut available = crate::agent_chat::tool_space(app, domain);
    if let Some(settings) = settings_rect(app) {
        let gap = Tokens::get().space_8;
        if app.preferences.drawing_panel_side == "left" {
            available.min.x = available.left().max(settings.right() + gap).min(available.right());
        } else {
            available.max.x = available.right().min(settings.left() - gap).max(available.left());
        }
    }
    if let Some(bottom) = app.shell.cards.iter().map(Rect::bottom).max_by(f32::total_cmp) {
        available.min.y = available.min.y.max(bottom + Tokens::get().space_8);
    }
    if !available.is_positive() {
        return;
    }
    let destination =
        if dock(app) != "under_browser" && needs_vertical(app, available, strip_size(app, ui, "top").x) { "under_browser" } else { dock(app) }
            .to_string();
    let position = strip_position(app, available, &destination, strip_size(app, ui, &destination));
    let container = Container::new(ui.ctx(), Surface::Panel);
    let frame = container.frame(ui.ctx(), Tokens::get().panel, crate::frame::Side::Left).inner_margin(4);
    let card = container.area(egui::Id::unique("sc_drawing_sheets")).fixed_pos(position).show(ui.ctx(), |ui| {
        container.show_frame(ui, frame, available, |ui| {
            let buttons = |app: &mut SolveApp, ui: &mut egui::Ui| {
                icon_action(ui, "drawing:sheets:add", "plus", "Add sheet (not implemented)", false);
                let management = icon_action(ui, "drawing:sheets:manage", "dots", "Manage sheets and docking", true);
                let mut items = vec![
                    ui_kit::Item::action("manage", solidcraft_ui_text::tr_label("Manage sheets (not implemented)"), "").on_if(false),
                    ui_kit::Item::sep(),
                ];
                items.extend(dock_items(app));
                if let Some(item) = ui_kit::Menu::button_items(&management, &items) {
                    apply_dock_item(app, &item);
                }
                if icon_action(ui, "drawing:sheets:settings", "settings", "Sheet Settings", true).clicked() {
                    toggle_sheet_settings(app);
                }
            };
            if destination == "under_browser" {
                ui.horizontal(|ui| {
                    strip_drag(app, ui, available);
                    buttons(app, ui);
                });
                ui_kit::button(ui, solidcraft_ui_text::tr_label("Sheet unavailable"), ui_kit::Button::Enabled(false));
            } else {
                ui.horizontal(|ui| {
                    strip_drag(app, ui, available);
                    ui_kit::button(ui, solidcraft_ui_text::tr_label("Sheet unavailable"), ui_kit::Button::Enabled(false));
                    buttons(app, ui);
                });
            }
        });
    });
    app.drawing_workspace.strip = Some(card.response.rect);
    if let Some(size) = app.drawing_workspace.strip_sizes.get_mut(usize::from(destination == "under_browser")) {
        *size = Some(card.response.rect.size());
    }
    crate::scenario::publish_rect("drawing:sheets", card.response.rect);
}

/// The card of the drawing tool in hand, or of the placed object being edited, for each tool drawn
/// as a card ([`Tool::carded`]) rather than in the drawing's docked panel.
pub(crate) fn tool_card(app: &mut SolveApp, ctx: &egui::Context) {
    match app.drawing_workspace.options.filter(|tool| active(app) && tool.carded(app)) {
        Some(Tool::Detail(view)) => detail::card(app, ctx, view),
        Some(Tool::Dimension(None)) => dimension::show(app, dimension::Host::Card(ctx)),
        Some(Tool::CentreMark) => centre_mark::card(app, ctx),
        Some(Tool::CentreLine) => centre_line::card(app, ctx),
        Some(Tool::Image) => insert_image::card(app, ctx),
        Some(Tool::Balloon(None)) => balloon::card(app, ctx),
        Some(Tool::Balloon(Some(placed))) => balloon::editor(app, ctx, placed),
        Some(Tool::RevisionTag(selected)) => revision_tag::card(app, ctx, selected),
        Some(Tool::PlacedSymbol(placed)) => placed_symbol::card(app, ctx, placed),
        Some(Tool::PartsList(selected)) => parts_list::card(app, ctx, selected),
        _ => {}
    }
}

pub(crate) fn show_add_sheet(app: &mut SolveApp, ctx: &egui::Context) {
    first_sheet::show_picker(app, ctx);
    show_sheet_menu(app, ctx);
    show_delete_sheet(app, ctx);
    table_window::show(app, ctx);
    drawing_settings::show(app, ctx);
    templates::show(app, ctx);
    if app
        .drawing_workspace
        .add_sheet
        .as_ref()
        .is_some_and(|form| form.document != app.session.uid || app.session.doc.drawing(form.drawing).is_none())
    {
        app.drawing_workspace.add_sheet = None;
    }
    if app.drawing_workspace.add_sheet.as_ref().is_some_and(|form| form.window == app.view_windows.current_window())
        && let Some(form) = app.drawing_workspace.add_sheet.take()
    {
        let previous = app.session.open_drawing.replace(form.drawing);
        let revision = app.session.revision;
        app.drawing_workspace.add_sheet = panels::add_window(app, ctx, form);
        if app.session.revision == revision {
            // Merely painting or cancelling a form cannot change the window's receiver.
            app.session.open_drawing = previous;
        }
    }
}

/// The Confirm before a sheet or the whole drawing is deleted: one pending delete for either row.
fn show_delete_sheet(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(pending @ (document, drawing_id, row)) = app.drawing_workspace.delete.take() else { return };
    if !active(app) || app.session.uid != document {
        return;
    }
    let Ok(drawing) = app.session.drawing("drawing.inspect").cloned() else { return };
    if drawing.id != drawing_id {
        return;
    }
    let encode = solidcraft_engine::doc::ids::encode;
    let (label, message, command, params) = match row {
        MenuRow::Drawing => (
            tr!(app, "cmd.drawing_delete"),
            tr!("ui.drawing_browser.delete_confirm", name = &drawing.name),
            "drawing.delete",
            serde_json::json!({"drawing": encode(drawing_id)}),
        ),
        MenuRow::Sheet(sheet_id) => {
            let Some(sheet) = drawing.sheets.iter().find(|sheet| sheet.id == sheet_id).filter(|_| drawing.sheets.len() > 1) else { return };
            (
                tr!(app, "cmd.drawing_sheet_delete"),
                tr!("ui.drawing_sheets.delete_confirm", name = &tr_sheet_name(&sheet.name)),
                "drawing.sheet.delete",
                serde_json::json!({"sheet": encode(sheet_id), "contents": "delete"}),
            )
        }
    };
    let (closed, answer) = ui_kit::Confirm::new(egui::Id::unique(("drawing_delete", pending)), "delete", label)
        .tone(ui_kit::Tone::Danger)
        .actions(label, tr!(app, "ui.cancel"), None)
        .show(ctx, true, |ui| {
            ui.label(message);
        });
    if answer == ui_kit::Action::Ok {
        // The drawing beside it in the picker opens in its place, so deleting one of several does
        // not look like starting over; with none left, the page that makes one shows. Design's
        // undo brings the drawing back. `drawing.delete` itself only closes it.
        let beside = beside_in_picker(app, drawing_id);
        match app.run(command, params) {
            // The drawing's panels and drafts go with it once it is gone. A delete the engine
            // refuses (a sheet sketch started meanwhile) leaves them as they were.
            Ok(_) if row == MenuRow::Drawing => {
                // The delete has already closed the drawing's Sheet view (`sheet_views::drop_deleted`),
                // and the focus moved on: to another drawing's Sheet view, which opens that drawing,
                // or with none left to a Model view, which leaves Drawing. So the panels close here
                // whatever opened, and with no drawing left Drawing comes back on the page that makes one.
                close_panel(app);
                match beside {
                    Some(id) => open_drawing(app, id),
                    None => {
                        if let Err(error) = crate::workspace::enter(app, "drawing") {
                            app.set_status(error, true);
                        }
                    }
                }
            }
            Ok(_) => {}
            Err(error) => say_refused(app, command, &error),
        }
    } else if !closed && answer != ui_kit::Action::Cancel {
        app.drawing_workspace.delete = Some(pending);
    }
}

pub fn panel(app: &mut SolveApp, ui: &mut egui::Ui) {
    app.drawing_workspace.settings = None;
    if !active(app) || !docked(app) {
        return;
    }
    let left = app.preferences.drawing_panel_side == "left";
    let width = panel_width(app);
    let container = Container::new(ui.ctx(), Surface::Panel);
    if container.floating() {
        floating_panel(app, ui, left, width);
        return;
    }
    let r = container
        .edge(if left { "sc_drawing_settings_left" } else { "sc_drawing_settings_right" }, if left { Edge::Left } else { Edge::Right })
        .default_size(width)
        .size_range(240.0..=560.0)
        .resizable(true)
        .frame(container.edge_frame(Tokens::get().dialog_body).inner_margin(10))
        .show(ui, |ui| {
            ui_kit::scope(ui, |ui| {
                panel_body(app, ui);
            });
        });
    app.drawing_workspace.settings = Some(r.response.rect);
    app.preferences.drawing_panel_width = r.response.rect.width().clamp(240.0, 560.0);
    crate::scenario::publish_rect("drawing:settings", r.response.rect);
    let rect = r.response.rect;
    let rail = Rect::from_center_size(if left { rect.right_center() } else { rect.left_center() }, vec2(Tokens::get().space_4, rect.height()));
    crate::scenario::publish_target("drawing:settings:resize", rail);
}

/// Assistant's floating panel host and bounded resize rail; no independent window chrome.
fn floating_panel(app: &mut SolveApp, ui: &mut egui::Ui, left: bool, width: f32) {
    let ctx = ui.ctx().clone();
    let t = Tokens::get();
    let available = crate::agent_chat::tool_space(app, ui.available_rect_before_wrap());
    let mut bounds = available.shrink(crate::ui_kit::SHELL_GAP);
    bounds.min.y = available.top();
    let width = width.min(bounds.width().max(0.0));
    let position = pos2(if left { bounds.left() } else { bounds.right() - width }, bounds.top());
    bounds = Rect::from_min_size(position, vec2(width, bounds.height().max(0.0)));
    if !bounds.is_positive() {
        return;
    }
    let side = if left { crate::frame::Side::Left } else { crate::frame::Side::Right };
    let frame = ui_kit::Panel::feature_frame(&ctx, app.ui.layout, side);
    let inner = (bounds.size() - frame.total_margin().sum()).max(egui::Vec2::ZERO);
    let anchor = if left { bounds.left_top() } else { bounds.right_top() };
    let panel = ui_kit::Panel::new(panel_title(app), egui::Id::unique("sc_drawing_settings_floating"), anchor, available, side, frame).width(width);
    if let Some(card) = panel.window(&ctx).fixed_size(inner).show(&ctx, |ui| {
        ui.set_min_size(inner);
        ui.set_max_size(inner);
        ui.set_clip_rect(ui.clip_rect().intersect(Rect::from_min_size(ui.max_rect().min, inner)));
        ui_kit::scope(ui, |ui| {
            panel_body(app, ui);
        });
        let rect = ui.max_rect();
        let rail = if left {
            Rect::from_x_y_ranges(rect.right() - t.space_4..=rect.right(), rect.y_range())
        } else {
            Rect::from_x_y_ranges(rect.left()..=rect.left() + t.space_4, rect.y_range())
        };
        let response =
            ui.interact(rail, egui::Id::unique("sc_drawing_settings_resize"), Sense::drag()).on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
        crate::scenario::publish_target("drawing:settings:resize", rail);
        if response.dragged() {
            let delta = ui.input(|i| i.pointer.delta().x) * if left { 1.0 } else { -1.0 };
            if delta.is_finite() {
                app.preferences.drawing_panel_width = (width + delta).clamp(240.0, 560.0);
            }
        }
    }) {
        app.drawing_workspace.settings = Some(card.response.rect);
        crate::scenario::publish_rect("drawing:settings", card.response.rect);
    }
}

fn panel_title(app: &SolveApp) -> &'static str {
    app.drawing_workspace.options.map_or_else(|| tr!("cmd.drawing_sheet_set"), Tool::title)
}

pub(crate) fn inspector_visible(app: &SolveApp) -> bool {
    active(app) && app.preferences.drawing_sheets_visibility != "legacy" && docked(app)
}

/// Whether the drawing's docked panel has something to show: the sheet's settings, or a tool's
/// options. A tool drawn as its own card ([`Tool::carded`]) is not shown there too.
fn docked(app: &SolveApp) -> bool {
    app.drawing_workspace.settings_open || app.drawing_workspace.options.is_some_and(|tool| !tool.carded(app))
}

pub(crate) fn inspector_title(app: &SolveApp) -> &str {
    panel_title(app)
}

pub(crate) fn inspector_contents(app: &mut SolveApp, ui: &mut egui::Ui) {
    let top = ui.next_widget_position().y;
    let body = egui::ScrollArea::vertical().id_salt("drawing_inspector").min_scrolled_height(0.0).show(ui, |ui| panel_fields(app, ui));
    publish_body(&body);
    crate::panel_runtime::report_content_extent(ui, top, body.content_size.y, false);
}

/// The panel's scrolling body, for scenarios: a click on a Sheet Settings handle scrolled out of it
/// scrolls it into view first (`scenario::Harness::step`).
fn publish_body<R>(body: &egui::scroll_area::ScrollAreaOutput<R>) {
    crate::scenario::publish_rect("drawing:panel:body", body.inner_rect);
    crate::scenario::publish_count("drawing:panel:body:scroll_y", f64::from(body.state.clamped_offset().y));
    crate::scenario::publish_count("drawing:panel:body:content_height", f64::from(body.content_size.y));
}

fn panel_body(app: &mut SolveApp, ui: &mut egui::Ui) {
    let options = app.drawing_workspace.options;
    ui.horizontal(|ui| {
        ui.heading(panel_title(app));
        if icon_action(ui, "drawing:settings:close", "close", "Close drawing panel", true).clicked() {
            close_panel(app);
        }
    });
    if options.is_none() {
        ui.horizontal(|ui| {
            for (side, label) in [("left", "Dock left"), ("right", "Dock right")] {
                if ui_kit::button(ui, solidcraft_ui_text::tr_label(label), ui_kit::Button::Normal).clicked() {
                    app.preferences.drawing_panel_side = side.into();
                }
            }
        });
    }
    ui.separator();
    let body = egui::ScrollArea::vertical().show(ui, |ui| panel_fields(app, ui));
    publish_body(&body);
}

/// `add` inset by the panel's standard margin, without a frame of its own (the panel draws it).
pub(crate) fn inset<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let margin = Tokens::get().space_12;
    ui.add_space(margin);
    let rect = ui.available_rect_before_wrap().shrink2(vec2(margin, 0.0));
    let inner = ui.scope_builder(egui::UiBuilder::new().max_rect(rect), add).inner;
    ui.add_space(margin);
    inner
}

fn panel_fields(app: &mut SolveApp, ui: &mut egui::Ui) {
    if let Some(mut placement) = app.drawing_workspace.placement.take() {
        let mut picked = None;
        let finished = inset(ui, |ui| {
            let scale = app.session.drawing("drawing.view.base").ok().and_then(|drawing| placement.sheet_scale(drawing));
            picked = placement.fields(ui, &app.session.doc, scale);
            panels::finish_placement(ui)
        });
        if let Some((parent, named, degrees)) = picked {
            if let Some(parent) = parent {
                placement::apply_orientation(app, parent, named, degrees);
            }
            ui.ctx().request_repaint();
        }
        if finished {
            close_panel(app);
        } else {
            app.drawing_workspace.placement = Some(placement);
        }
    } else if let Some(Tool::Note(selected)) = app.drawing_workspace.options {
        note::editor(app, ui, selected);
    } else if let Some(Tool::Gdt(_) | Tool::Datum(_)) = app.drawing_workspace.options {
        gdt::panel(app, ui);
    } else if let Some(Tool::Edit(view)) = app.drawing_workspace.options {
        if panels::view_editor(app, ui, view) {
            close_panel(app);
        }
    } else if app.drawing_workspace.options == Some(Tool::Break) {
        if breaks::panel(app, ui) {
            close_panel(app);
        }
    } else if app.drawing_workspace.options == Some(Tool::Section) {
        if section::panel(app, ui) {
            close_panel(app);
        }
    } else if app.drawing_workspace.options == Some(Tool::Export) {
        if export::panel(app, ui) {
            close_panel(app);
        }
    } else if placing_dimension(app) {
        dimension::show(app, dimension::Host::Docked(ui));
    } else if let Some(Tool::Dimension(Some(placed))) = app.drawing_workspace.options {
        if panels::dimension_editor(app, ui, placed) {
            close_panel(app);
        }
    } else if let Some(tool) = app.drawing_workspace.options {
        panels::tool_body(app, ui, tool);
        if panels::footer(ui, tool) {
            close_panel(app);
        }
    } else if app.drawing_workspace.settings_open {
        panels::sheet_settings(app, ui);
    }
}

#[cfg(test)]
mod typed_number_tests;
#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::Harness;

    /// The lines of `text` (a drawing workspace file, its tests left out) that show a command's
    /// refusal as the engine wrote it: after each command run, an `Err(x)` within that statement
    /// that reaches `set_status(x` as it is. `file` names the file in what it answers.
    fn raw_refusals(file: &str, text: &str) -> Vec<String> {
        let indent = |line: &str| line.len() - line.trim_start().len();
        // A condition's `&& let` line is indented past the `if` its body and braces line up with.
        let indent_of = |line: &str| indent(line).saturating_sub(if line.trim_start().starts_with("&&") { 4 } else { 0 });
        let lines: Vec<&str> = text.lines().take_while(|line| !line.starts_with("#[cfg(test)]")).collect();
        let mut raw = Vec::new();
        for (at, line) in lines.iter().enumerate().filter(|(_, line)| line.contains("app.run(") || line.trim_start().starts_with(".run(")) {
            let base = indent_of(line);
            let mut statement = vec![(at, *line)];
            for (next, text) in lines.iter().enumerate().skip(at + 1) {
                if text.trim().is_empty() || text.trim() == "{" || indent(text) > base {
                    statement.push((next, text));
                    continue;
                }
                if indent(text) == base && text.trim_start().starts_with('}') {
                    statement.push((next, text));
                }
                break;
            }
            // The command's own `Err(x)`: on the line that runs it, or an arm of the match on it.
            for (from, (_, text)) in statement.iter().enumerate() {
                let trimmed = text.trim_start();
                if !(text.contains("run(") || trimmed.starts_with("Err(")) {
                    continue;
                }
                let Some(name) = text.split("Err(").nth(1).and_then(|rest| rest.split(')').next()).filter(|name| !name.is_empty()) else {
                    continue;
                };
                // What that error reaches: the rest of its line and the lines inside it.
                let depth = indent_of(text);
                let reached = statement[from + 1..].iter().take_while(|(_, text)| text.trim() == "{" || indent(text) > depth);
                for (line, text) in std::iter::once(&statement[from]).chain(reached) {
                    if text.contains(&format!("set_status({name},")) || text.contains(&format!("set_status({name}.clone(),")) {
                        raw.push(format!("{file}:{}: {}", line + 1, text.trim()));
                    }
                }
            }
        }
        raw.dedup();
        raw
    }

    /// A drawing tool's refused command goes on the status line through [`say_refused`], with the
    /// tool's name in front and the command's own words ("invalid parameters for `...`") taken off,
    /// never as the engine wrote it (#40129). Read from the code by [`raw_refusals`].
    #[test]
    fn a_refused_drawing_command_is_never_shown_raw() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = vec![src.join("drawing_workspace.rs")];
        let mut more: Vec<_> = std::fs::read_dir(src.join("drawing_workspace")).unwrap().map(|entry| entry.unwrap().path()).collect();
        more.sort();
        files.extend(more.into_iter().filter(|path| path.extension().is_some_and(|ext| ext == "rs")));
        let raw: Vec<String> =
            files.iter().flat_map(|file| raw_refusals(&file.display().to_string(), &std::fs::read_to_string(file).unwrap())).collect();
        assert!(raw.is_empty(), "refusals shown as the engine wrote them; use say_refused:\n{}", raw.join("\n"));
    }

    /// Of several commands run as one step, the one that refused is named; a refusal that names no
    /// command is named by the command given (#40129).
    #[test]
    fn a_refusal_names_the_command_that_refused() {
        let refused = |named: &str| format!("invalid parameters for `{named}`: the row is refused");
        assert_eq!(refusal("drawing.revision.edit", &refused("drawing.revision.add")), "Add Revision: the row is refused");
        assert_eq!(refusal("drawing.revision.edit", &refused("drawing.revision.edit")), "Edit Revision: the row is refused");
        assert_eq!(refusal("drawing.revision.edit", "the row is refused"), "Edit Revision: the row is refused");
    }

    /// [`raw_refusals`] finds a raw refusal in each form a drawing file handles one: a match arm, a
    /// one-line `if let`, and a `&& let` in a longer condition, whose body lines up with its `if`.
    /// An error that doesn't come from the command run (a pick's) is left alone.
    #[test]
    fn the_raw_refusal_reader_finds_each_form() {
        let arm = "fn a(app: &mut SolveApp) {\n    match app.run(\"x\", json!({})) {\n        Ok(_) => {}\n        Err(error) => app.set_status(error, true),\n    }\n}\n";
        let one_line =
            "fn a(app: &mut SolveApp) {\n    if let Err(error) = app.run(\"x\", json!({})) {\n        app.set_status(error, true);\n    }\n}\n";
        let chained = "fn a(app: &mut SolveApp) {\n    if ready\n        && let Err(error) = app.run(\"x\", json!({}))\n    {\n        app.set_status(error, true);\n    }\n}\n";
        for (form, text) in [("arm", arm), ("one_line", one_line), ("chained", chained)] {
            assert_eq!(raw_refusals(form, text).len(), 1, "{form}");
            assert!(raw_refusals(form, &text.replace("app.set_status(error, true)", "say_refused(app, \"x\", &error)")).is_empty(), "{form}");
        }
        let pick = "fn a(app: &mut SolveApp) {\n    match pick(app) {\n        Ok(_) => app.run(\"x\", json!({})).is_ok(),\n        Err(error) => app.set_status(error, true),\n    }\n}\n";
        assert!(raw_refusals("pick", pick).is_empty());
    }

    /// A key bound to a command the sheet has runs it on the sheet, as in the model: Design
    /// Properties on a plain key, the Bill of Materials on a Ctrl chord. A model command's key
    /// still runs nothing there, so it can't change the design behind the drawing.
    #[test]
    fn a_key_bound_to_a_sheet_command_runs_it_on_the_sheet() {
        use serde_json::json;
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":40,"width":20,"height":3})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.frames(4);
        h.app.run("drawing.create", json!({})).unwrap();
        h.frames(4);
        crate::keymap::bind(&mut h.app, "document.metadata", "F9", false).unwrap();
        crate::keymap::bind(&mut h.app, "assembly.bom", "Ctrl+Shift+K", false).unwrap();
        crate::keymap::bind(&mut h.app, "solid.extrude", "F8", false).unwrap();
        assert!(active(&h.app) && h.app.session.open_drawing.is_some(), "on the sheet");

        h.step(&json!({"key": "F8"})).unwrap();
        h.frames(3);
        assert!(h.app.tool.is_none() && h.app.dialog.is_none(), "a model command's key runs nothing on the sheet");

        h.step(&json!({"key": "F9"})).unwrap();
        h.frames(3);
        assert!(h.app.design_properties.is_some(), "Design Properties opens from its key on the sheet");
        h.app.design_properties = None;
        h.frames(3);

        h.step(&json!({"key": "K", "cmd": true, "shift": true})).unwrap();
        h.frames(3);
        assert!(h.app.bom.is_some(), "the Bill of Materials opens from its chord on the sheet");
    }

    #[test]
    fn inline_sheet_object_editors_finish_the_previous_sketch_at_entry() {
        use serde_json::json;
        for dimension in [false, true] {
            crate::dim_view::cancel();
            let mut h = Harness::new();
            drawing_with_a_view(&mut h).unwrap();
            let view = h.app.session.drawing("test").unwrap().views[0].id;
            let object = if dimension {
                h.app
                    .run("drawing.dimension.add", json!({"view":solidcraft_engine::doc::ids::encode(view),"kind":{"length":{"edge":[20,0,3]}}}))
                    .unwrap();
                h.app.session.drawing("test").unwrap().dimensions[0].id
            } else {
                h.app.run("drawing.note.add", json!({"anchor":{"sheet":"Sheet 1"},"at":[10,10],"content":"Entry keeps this text"})).unwrap();
                h.app.session.drawing("test").unwrap().notes[0].id
            };
            h.app.run("sketch.create", json!({"plane":"XY","name":"Before inline edit"})).unwrap();
            h.app.run("sketch.line", json!({"points":[[0,0],[10,0]]})).unwrap();
            let sketch = h.app.session.active_sketch;
            assert!(sketch.is_some());
            assert!(!edit_in_place(&mut h.app, u64::MAX, egui::Pos2::ZERO));
            assert_eq!(h.app.session.active_sketch, sketch, "an invalid object cannot finish a sketch");
            let drawing = h.app.session.drawing("test").unwrap().clone();
            assert!(edit_in_place(&mut h.app, object, egui::Pos2::ZERO));
            assert!(h.app.session.active_sketch.is_none(), "the sketch finishes before the text field opens");
            let target = crate::dim_view::sheet_editing().unwrap();
            assert_eq!(target, if dimension { crate::dim_view::SheetText::Dimension(object) } else { crate::dim_view::SheetText::Note(object) });
            assert_eq!(h.app.session.drawing("test").unwrap().as_ref(), drawing.as_ref(), "entering the editor does not author drawing text");
            crate::dim_view::cancel();
        }
    }

    #[test]
    fn a_refused_inline_editor_keeps_the_previous_sketch_open() {
        use serde_json::json;
        crate::dim_view::cancel();
        let mut h = Harness::new();
        drawing_with_a_view(&mut h).unwrap();
        h.app.run("drawing.note.add", json!({"anchor":{"sheet":"Sheet 1"},"at":[10,10],"content":"Protected"})).unwrap();
        let object = h.app.session.drawing("test").unwrap().notes[0].id;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.line", json!({"points":[[0,0],[10,0]]})).unwrap();
        let sketch = h.app.session.active_sketch;
        let bound = solidcraft_engine::doc::ids::encode(object);
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let observed = seen.clone();
        let protected = bound.clone();
        h.app.session.set_command_check(Some(std::sync::Arc::new(move |command, params, _| {
            if command == "drawing.note.edit" {
                observed.lock().unwrap().push(params.clone());
                if params["note"].as_str() == Some(protected.as_str()) {
                    return Err("refused test editor".into());
                }
            }
            Ok(())
        })));
        h.app.viewport.rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 1000.0)));
        let at = egui::pos2(900.0, 900.0);
        assert!(!crate::shell::covered(&h.app, at), "the public path attempts the inline editor first");
        let before = (h.app.session.doc.to_json(), h.app.session.undo.len(), h.app.session.redo.len());
        edit(&mut h.app, object, at);
        let calls = seen.lock().unwrap();
        assert_eq!(calls.len(), 2, "the inline path and its options fallback are both checked");
        assert!(calls.iter().all(|params| params["note"].as_str() == Some(bound.as_str())), "both authorization checks name the receiver");
        assert_eq!(h.app.session.active_sketch, sketch);
        assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len(), h.app.session.redo.len()), before);
        assert!(crate::dim_view::sheet_editing().is_none());
        assert!(h.app.drawing_workspace.options.is_none() && h.app.dialog.is_none(), "refusal opens no alternative editor");
        crate::dim_view::cancel();
    }

    #[test]
    fn inline_title_cell_entry_finishes_the_sketch_but_renaming_the_sheet_does_not() {
        use serde_json::json;
        use solidcraft_engine::doc::ids::encode;
        crate::dim_view::cancel();
        let mut h = Harness::new();
        drawing_with_a_view(&mut h).unwrap();
        h.app.run("drawing.sheet.set", json!({"sheet":"Sheet 1","title_block":"built-in"})).unwrap();
        let drawing = h.app.session.drawing("test").unwrap().clone();
        let record = &drawing.sheets[0];
        let layout = record.title_block_layout().unwrap().unwrap();
        let (cell, placed) = record
            .title_block
            .as_ref()
            .unwrap()
            .cells
            .iter()
            .zip(&layout.cells)
            .find(|(cell, _)| matches!(cell.kind, solidcraft_engine::geom::title_block::CellKind::Text(_)))
            .unwrap();
        let (sheet, name, point) = (record.id, cell.name.clone(), placed.rect.center());
        let overrides = record.title_block_overrides.clone();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.line", json!({"points":[[0,0],[10,0]]})).unwrap();
        let sketch = h.app.session.active_sketch;
        assert!(prepare_editor_with(&mut h.app, "drawing.sheet.set", &json!({"sheet":encode(sheet),"name":"Only rename"})));
        assert_eq!(h.app.session.active_sketch, sketch, "rename-only entry preserves the current edit");
        assert!(!edit_title_cell(&mut h.app, sheet, Vec2::new(-1e8, -1e8), egui::Pos2::ZERO));
        assert_eq!(h.app.session.active_sketch, sketch);
        assert!(edit_title_cell(&mut h.app, sheet, point, egui::Pos2::ZERO));
        assert!(h.app.session.active_sketch.is_none());
        assert_eq!(crate::dim_view::sheet_editing(), Some(crate::dim_view::SheetText::TitleCell { sheet, cell: name }));
        assert_eq!(h.app.session.drawing("test").unwrap().sheets[0].title_block_overrides, overrides);
        crate::dim_view::cancel();
        // A value cell in GOST's additional columns opens the same inline editor, under its caption.
        h.app.run("drawing.sheet.set", json!({"sheet":"Sheet 1","border":"gost","title_block":"gost-form-1"})).unwrap();
        let drawing = h.app.session.drawing("test").unwrap().clone();
        let record = &drawing.sheets[0];
        let layout = drawing.sheet_border_layout(record).unwrap().unwrap();
        let field = layout.frame_fields().into_iter().find(|field| field.name == "frame_first_used").unwrap();
        let gost_overrides = record.title_block_overrides.clone();
        assert!(edit_title_cell(&mut h.app, sheet, field.rect.center(), egui::Pos2::ZERO));
        assert_eq!(crate::dim_view::sheet_editing(), Some(crate::dim_view::SheetText::FrameCell { sheet, cell: "frame_first_used".into() }));
        assert_eq!(h.app.session.drawing("test").unwrap().sheets[0].title_block_overrides, gost_overrides, "opening the box types nothing");
        crate::dim_view::cancel();
        // Without a title block the duplicate designation has nowhere to store an override:
        // its frame field is not offered, while the seven independent frame values remain editable.
        h.app.run("drawing.sheet.set", json!({"sheet":"Sheet 1","title_block":null})).unwrap();
        let drawing = h.app.session.drawing("test").unwrap().clone();
        let record = &drawing.sheets[0];
        let layout = drawing.sheet_border_layout(record).unwrap().unwrap();
        let fields = layout.frame_fields();
        let duplicate = fields.iter().find(|field| field.name == "identification_number").unwrap();
        assert!(!edit_title_cell(&mut h.app, sheet, duplicate.rect.center(), egui::Pos2::ZERO));
        assert!(crate::dim_view::sheet_editing().is_none());
        let independent = fields.iter().find(|field| field.name == "frame_first_used").unwrap();
        assert!(edit_title_cell(&mut h.app, sheet, independent.rect.center(), egui::Pos2::ZERO));
        assert_eq!(crate::dim_view::sheet_editing(), Some(crate::dim_view::SheetText::FrameCell { sheet, cell: "frame_first_used".into() }));
        crate::dim_view::cancel();
    }

    /// The Drawing workspace is a normal workspace: it opens with default preferences.
    #[test]
    fn drawing_workspace_opens_with_default_preferences() {
        let mut h = Harness::new();
        h.app.home.open = false;
        let on =
            crate::context_menu::items(&h.app, &crate::context_menu::Target::Workspace).into_iter().find(|item| item.label == "Drawing").unwrap();
        assert!(on.enabled && on.id == "ui.workspace.drawing");
        crate::workspace::enter(&mut h.app, "drawing").unwrap();
        assert!(active(&h.app));
    }

    /// A preferences file written while Drawings was a setting still loads: the retired key is
    /// ignored and the other settings in it are kept.
    #[test]
    fn saved_preferences_with_the_retired_drawings_key_still_load() {
        let mut h = Harness::new();
        h.app.load_prefs(r#"{"preferences":{"drawings_preview":false,"default_units":"in"}}"#);
        assert_eq!(h.app.preferences.default_units, "in");
        crate::workspace::enter(&mut h.app, "drawing").unwrap();
        assert!(active(&h.app));
    }

    /// A box in Drawing, with a drawing of one base view open: its id.
    /// A diameter's card offers how it is shown, and Apply sends the choice: Horizontal makes it a
    /// linear dimension in one undo step. A radius's card offers no such choice.
    #[test]
    fn a_diameters_card_shows_it_as_a_horizontal_linear_dimension() {
        use serde_json::json;
        use solidcraft_engine::doc::drawing::dimension::DimensionKind;
        use solidcraft_engine::doc::drawing::measure::LinearDirection;
        use solidcraft_engine::doc::ids::{decode, encode};
        let mut h = Harness::new();
        h.app.preferences.workspace_follows_view = false;
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":40,"width":20,"height":20,"body_name":"Box"})).unwrap();
        let hole = json!({"radius":5,"height":22,"base":[20,-1,10],"axis":"Y","operation":"cut","targets":["Box"]});
        h.app.run("solid.cylinder", hole).unwrap();
        crate::workspace::enter(&mut h.app, "drawing").unwrap();
        h.app.run("drawing.create", json!({})).unwrap();
        h.app.run("drawing.view.base", json!({"sheet":"Sheet 1","scale":"1:1","position_mm":[150,150]})).unwrap();
        let view = encode(h.app.session.drawing("test").unwrap().views[0].id);
        let add = |h: &mut Harness, diameter: bool| {
            let added = h.app.run("drawing.dimension.add", json!({"view": view, "kind": {"radial": {"edge": [25, 0, 10], "diameter": diameter}}}));
            decode(added.unwrap()["dimension"].as_str().unwrap()).unwrap()
        };
        let (radius, id) = (add(&mut h, false), add(&mut h, true));

        edit_object(&mut h.app, "dimension", radius);
        h.frames(4);
        assert!(crate::scenario::handle_at("dialog:Shown as").is_none(), "a radius has no shown-as choice");
        h.step(&json!({"widget": "Cancel"})).unwrap();
        h.frames(2);

        edit_object(&mut h.app, "dimension", id);
        h.frames(4);
        h.step(&json!({"click": {"handle": "dialog:Shown as"}})).unwrap();
        h.frames(3);
        let horizontal = crate::scenario::rect_of("dialog:Shown as:Horizontal").expect("the Horizontal choice").center();
        h.step(&json!({"click": [horizontal.x, horizontal.y]})).unwrap();
        h.frames(3);
        let steps = h.app.session.undo.len();
        h.step(&json!({"widget": "Apply"})).unwrap();
        h.frames(3);
        let kind = h.app.session.drawing("test").unwrap().dimension(id).map(|d| d.kind.clone());
        assert!(matches!(kind, Some(DimensionKind::Radial { diameter: true, linear: Some(LinearDirection::Horizontal), .. })), "{kind:?}");
        assert_eq!(h.app.session.undo.len(), steps + 1, "one undo step");
    }

    /// A dimension's card sets how its text sits: Horizontal sends it as its own, in one undo step,
    /// and As the drawing clears it again.
    #[test]
    fn a_dimensions_card_sets_its_own_text_direction() {
        use serde_json::json;
        use solidcraft_engine::doc::drawing::dimension::TextDirection;
        let mut h = Harness::new();
        drawing_with_a_view(&mut h).unwrap();
        let view = solidcraft_engine::doc::ids::encode(h.app.session.drawing("test").unwrap().views[0].id);
        h.app.run("drawing.dimension.add", json!({"view": view, "kind": {"length": {"edge": [20, 0, 3]}}})).unwrap();
        let id = h.app.session.drawing("test").unwrap().dimensions[0].id;
        let own = |h: &Harness| h.app.session.drawing("test").unwrap().dimension(id).and_then(|d| d.text_direction);
        let pick = |h: &mut Harness, way: &str| {
            edit_object(&mut h.app, "dimension", id);
            h.frames(4);
            h.step(&json!({"click": {"handle": "dialog:Text direction"}})).unwrap();
            h.frames(3);
            let at = crate::scenario::rect_of(&format!("dialog:Text direction:{way}")).unwrap_or_else(|| panic!("the {way} choice")).center();
            h.step(&json!({"click": [at.x, at.y]})).unwrap();
            h.frames(3);
            h.step(&json!({"widget": "OK"})).unwrap();
            h.frames(3);
        };
        let steps = h.app.session.undo.len();
        pick(&mut h, "Horizontal");
        assert_eq!(own(&h), Some(TextDirection::Unidirectional));
        assert_eq!(h.app.session.undo.len(), steps + 1, "one undo step");
        pick(&mut h, "As the drawing");
        assert_eq!(own(&h), None, "follows its drawing again");
    }

    /// The view card's Automatic center marks box turns the view's rule on and off again with Apply,
    /// one undo step each (#32740).
    #[test]
    fn the_view_cards_box_turns_automatic_centre_marks_on_and_off() {
        use serde_json::json;
        let mut h = Harness::new();
        drawing_with_a_view(&mut h).unwrap();
        let view = h.app.session.drawing("test").unwrap().views[0].id;
        let on = |h: &Harness| h.app.session.drawing("test").unwrap().view(view).is_some_and(|v| v.centre_marks.is_some());
        h.frames(4);
        edit(&mut h.app, view, egui::pos2(400.0, 300.0));
        h.frames(4);
        let steps = h.app.session.undo.len();
        h.step(&json!({"widget": "Automatic center marks"})).unwrap();
        h.step(&json!({"widget": "Apply"})).unwrap();
        h.frames(3);
        assert!(on(&h), "ticked: the view's rule is on");
        assert_eq!(h.app.session.undo.len(), steps + 1, "one undo step");
        h.step(&json!({"widget": "Automatic center marks"})).unwrap();
        h.step(&json!({"widget": "Apply"})).unwrap();
        h.frames(3);
        assert!(!on(&h), "unticked: off again");
        assert_eq!(h.app.session.undo.len(), steps + 2);
    }

    fn drawing_with_a_view(h: &mut Harness) -> Option<u64> {
        h.app.preferences.workspace_follows_view = false;
        h.app.home.open = false;
        h.app.run("solid.box", serde_json::json!({"length":40,"width":20,"height":3})).unwrap();
        crate::workspace::enter(&mut h.app, "drawing").unwrap();
        h.app.run("drawing.create", serde_json::json!({})).unwrap();
        h.app.run("drawing.view.base", serde_json::json!({"sheet":"Sheet 1","scale":"1:1","position_mm":[150,150]})).unwrap();
        h.app.session.open_drawing
    }

    #[test]
    fn add_sheet_is_active_but_a_selection_inspector_is_idle() {
        let mut h = Harness::new();
        let drawing = drawing_with_a_view(&mut h).unwrap();
        let object = h.app.session.drawing("test").unwrap().views[0].id;
        h.app.session.selection = vec![solidcraft_engine::Sel::Drawing { drawing, object }];
        follow_selection(&mut h.app);
        assert_eq!(h.app.drawing_workspace.shown_for, Some(object));
        assert!(!tool_active(&h.app));

        open_add_sheet(&mut h.app);
        assert!(h.app.drawing_workspace.options.is_none());
        assert!(tool_active(&h.app));
    }

    /// The ribbon's Renumber numbers the sheet's parts list again in the order it shows, closing
    /// its gaps, as one step of the drawing (#3874).
    #[test]
    fn the_ribbons_renumber_renumbers_the_sheets_only_parts_list() {
        use serde_json::json;
        let mut h = Harness::new();
        h.app.preferences.workspace_follows_view = false;
        h.app.home.open = false;
        for (name, x) in [("Alpha", 0), ("Beta", 20), ("Gamma", 40)] {
            h.app.run("component.create", json!({"name": name})).unwrap();
            h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "body_name": name})).unwrap();
            h.app.run("component.activate", json!({"component": "root"})).unwrap();
        }
        crate::workspace::enter(&mut h.app, "drawing").unwrap();
        h.app.run("drawing.create", json!({})).unwrap();
        h.app.run("drawing.table.add", json!({"sheet": "Sheet 1", "kind": "parts_list"})).unwrap();
        h.app.session.model_focus = true;
        h.app.run("assembly.bom.item.set", json!({"levels": "flat", "row": "2", "item": 7})).unwrap();
        h.app.session.model_focus = false;
        let items = |h: &mut Harness| -> Vec<serde_json::Value> {
            let bom = h.app.run("assembly.bom", json!({"levels": "flat"})).unwrap();
            bom["rows"].as_array().unwrap().iter().map(|row| row["item"].clone()).collect()
        };
        assert_eq!(items(&mut h), [json!(1), json!(3), json!(7)], "a gap to close");
        let steps = h.app.session.undo.len();

        assert!(start(&mut h.app, "drawing.parts_list.renumber"));
        assert_eq!(items(&mut h), [json!(1), json!(2), json!(3)], "closed in the order shown");
        assert_eq!(h.app.session.undo.len(), steps + 1);
        assert_eq!(h.app.session.undo.last().map(|step| step.part), Some(h.app.session.open_drawing), "a step of the drawing");
    }

    /// A revision table is no parts list: its menu's Edit opens no parts-list page, and a parts
    /// list's still opens its own (GMHW26's review of #18984). Each table is named by its kind.
    #[test]
    fn a_revision_tables_edit_never_opens_the_parts_list_page() {
        use serde_json::json;
        let mut h = Harness::new();
        drawing_with_a_view(&mut h).unwrap();
        let table = |h: &mut Harness, kind: &str| {
            let added = h.app.run("drawing.table.add", json!({"sheet": "Sheet 1", "kind": kind})).unwrap();
            solidcraft_engine::doc::ids::decode(added["table"].as_str().unwrap()).unwrap()
        };
        let parts = table(&mut h, "parts_list");
        let revisions = table(&mut h, "revision");
        let drawing = h.app.session.drawing("test").unwrap();
        assert_eq!(page_for(drawing, parts), Some("parts_list"));
        assert_eq!(page_for(drawing, revisions), Some("revision_table"));
        edit(&mut h.app, revisions, egui::Pos2::ZERO);
        assert_eq!(h.app.drawing_workspace.options, None, "a revision table opens no page");
        edit(&mut h.app, parts, egui::Pos2::ZERO);
        assert_eq!(h.app.drawing_workspace.options, Some(Tool::PartsList(Some(parts))));
    }

    /// A placed dimension that reads the view's foreshortened length can be switched to the
    /// model's true length, and back, from its options (#23014).
    #[test]
    fn a_placed_dimension_switches_between_projected_and_true_readings() {
        use serde_json::json;
        let mut h = Harness::new();
        drawing_with_a_view(&mut h).unwrap();
        let view =
            h.app.run("drawing.view.base", json!({"sheet":"Sheet 1","view":"iso","scale":"1:1","position_mm":[300,150]})).unwrap()["view"].clone();
        h.app.run("drawing.dimension.add", json!({"view":view,"kind":{"length":{"edge":[20,0,3]}}})).unwrap();
        let id = h.app.session.drawing("test").unwrap().dimensions[0].id;
        let value = |h: &mut Harness| {
            let dimension = solidcraft_engine::doc::ids::encode(id);
            h.app.run("drawing.dimension.inspect", json!({"dimension": dimension})).unwrap()["value"].as_f64().unwrap()
        };
        let projected = value(&mut h);
        assert!(projected < 39.0, "the isometric view foreshortens the 40 mm edge: {projected}");
        edit_object(&mut h.app, "dimension", id);
        h.frames(4);
        for (option, expected) in [("True model", 40.0), ("Projected", projected)] {
            crate::test_support::click(&mut h, "dialog:Value");
            crate::test_support::click(&mut h, &format!("dialog:Value:{option}"));
            crate::test_support::click(&mut h, "dialog:button::Apply");
            assert!((value(&mut h) - expected).abs() < 1e-6, "{option}: {}", value(&mut h));
        }
        // Each Apply is one undo step.
        h.app.run("edit.undo", json!({})).unwrap();
        assert!((value(&mut h) - 40.0).abs() < 1e-6, "undone: {}", value(&mut h));
        h.app.run("edit.redo", json!({})).unwrap();
        assert!((value(&mut h) - projected).abs() < 1e-6, "redone: {}", value(&mut h));
    }

    /// A design saved with a drawing and opened again shows that drawing when Drawing is entered,
    /// on its first sheet, not the page that starts a new drawing.
    #[test]
    fn a_saved_drawing_opens_again_when_drawing_is_entered() {
        let dir = std::env::temp_dir().join(format!("solidcraft-drawing-reopen-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("plate.solidcraft").to_string_lossy().into_owned();
        let mut h = Harness::new();
        let drawing = drawing_with_a_view(&mut h);
        assert!(drawing.is_some());
        h.app.run("file.save", serde_json::json!({"path": path})).unwrap();
        h.app.run("doc.open", serde_json::json!({"path": path})).unwrap();
        assert!(!active(&h.app) && h.app.session.open_drawing.is_none(), "a design opens in Design");
        crate::workspace::enter(&mut h.app, "drawing").unwrap();
        h.frames(4);
        assert_eq!(h.app.session.open_drawing, drawing, "entering Drawing opens the design's drawing");
        let first = h.app.session.drawing("test").unwrap().sheets[0].id;
        assert_eq!(active_sheet(&h.app), Some(first), "on its first sheet");
        assert!(crate::scenario::handle_at("drawing:first:standard").is_none(), "not the new-drawing page");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// With the option on, a drawing whose projection isn't the default's is spoken of once each
    /// time its design is opened, in a notice that later messages leave alone and that also comes
    /// for a sheet beside the focused model; one made here, one that matches and any with the
    /// option off are not (#32695).
    #[test]
    fn an_opened_drawing_with_the_other_projection_is_spoken_of_once() {
        let dir = std::env::temp_dir().join(format!("solidcraft-drawing-projection-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("plate.solidcraft").to_string_lossy().into_owned();
        let mut h = Harness::new();
        h.app.preferences.workspace_follows_view = false;
        h.app.preferences.warn_other_projection = true;
        h.app.home.open = false;
        let says = |h: &Harness| {
            let shown = projection_notices(&h.app);
            assert_eq!(crate::scenario::rect_of("toast:other_projection").is_some(), !shown.is_empty(), "{shown:?}");
            shown.iter().any(|(_, text)| text.contains("uses first angle projection"))
        };
        h.app.run("solid.box", serde_json::json!({"length":40,"width":20,"height":3})).unwrap();
        crate::workspace::enter(&mut h.app, "drawing").unwrap();
        h.app.run("drawing.create", serde_json::json!({"projection": "first"})).unwrap();
        h.frames(2);
        assert!(!says(&h), "a drawing just made was not opened");
        h.app.run("file.save", serde_json::json!({"path": path})).unwrap();
        let reopened = |h: &mut Harness| {
            h.app.run("doc.open", serde_json::json!({"path": path})).unwrap();
            crate::workspace::enter(&mut h.app, "drawing").unwrap();
            h.frames(2);
            says(h)
        };
        assert!(reopened(&mut h), "said when the design is opened again");
        h.app.set_status("Saved plate", false);
        h.frames(2);
        h.app.status = None;
        h.frames(2);
        assert!(says(&h), "another message doesn't take its place");
        h.step(&serde_json::json!({"click": {"handle": "toast:other_projection:close"}})).unwrap();
        h.frames(2);
        assert!(!says(&h), "closed");
        crate::workspace::enter(&mut h.app, "design").unwrap();
        crate::workspace::enter(&mut h.app, "drawing").unwrap();
        h.frames(2);
        assert!(!says(&h), "once while the design stays open");
        h.app.preferences.default_projection = solidcraft_engine::geom::cell::Projection::First;
        assert!(!reopened(&mut h), "the projections match");
        h.app.preferences.default_projection = solidcraft_engine::geom::cell::Projection::Third;
        h.app.preferences.warn_other_projection = false;
        assert!(!reopened(&mut h), "the option is off");

        // the model has the focus, the sheet is only shown beside it
        h.app.preferences.warn_other_projection = true;
        h.app.preferences.workspace_follows_view = true;
        h.app.run("doc.open", serde_json::json!({"path": path})).unwrap();
        crate::workspace::enter(&mut h.app, "design").unwrap();
        h.frames(2);
        assert!(!says(&h), "no sheet is shown yet");
        let drawing = &h.app.session.doc.drawings[0];
        let subject = crate::sheet_views::subject(drawing.id, drawing.sheets[0].id);
        let model = h.app.docs.views.active().id;
        crate::documents::view_open(&mut h.app, solidcraft_views::ViewKind::Sheet, Some(subject), false);
        h.app.docs.views.set_layout_padded(solidcraft_views::Preset::SideBySide);
        crate::documents::view_activate(&mut h.app, model);
        assert!(!active(&h.app) && !says(&h));
        h.frames(2);
        assert!(!active(&h.app) && says(&h), "said of the sheet beside the model");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Leaving Drawing retains its document; undo follows the workspace receiving the command.
    #[test]
    fn leaving_drawing_keeps_the_drawing_open_and_each_workspace_undoes_its_own() {
        let mut h = Harness::new();
        let drawing = drawing_with_a_view(&mut h);
        crate::workspace::enter(&mut h.app, "design").unwrap();
        assert!(!active(&h.app));
        assert_eq!(h.app.session.open_drawing, drawing, "leaving Drawing keeps the drawing open");
        h.app.run("solid.box", serde_json::json!({"length":5,"width":5,"height":5})).unwrap();
        let features = h.app.session.doc.features.len();
        crate::workspace::enter(&mut h.app, "drawing").unwrap();
        assert_eq!(h.app.session.open_drawing, drawing, "the same drawing");
        let views = |h: &Harness| h.app.session.drawing("test").unwrap().views.len();
        assert_eq!(views(&h), 1);
        h.app.run("edit.undo", serde_json::json!({})).unwrap();
        assert_eq!(views(&h), 0, "undo in Drawing takes back the drawing's step");
        assert_eq!(h.app.session.doc.features.len(), features, "and not the model's");
        crate::workspace::enter(&mut h.app, "render").unwrap();
        assert_eq!(h.app.session.open_drawing, drawing, "Render leaves Drawing the same way");
        crate::workspace::enter(&mut h.app, "design").unwrap();
        h.app.run("edit.undo", serde_json::json!({})).unwrap();
        assert_eq!(h.app.session.doc.features.len(), features - 1, "undo in Design takes back the model's step");
        assert_eq!(views(&h), 0, "and leaves the drawing's alone");
    }

    /// With a drawing open, a model edit in Design (the box's length) works, and the drawing's view
    /// of it is out of date when Drawing is entered again. Drawing → Design → Drawing keeps the
    /// drawing on the same sheet and zoom, and Design's tab, selection, camera and history are as
    /// Design left them.
    #[test]
    fn workspaces_keep_their_own_state_and_model_edits_mark_the_views() {
        let mut h = Harness::new();
        let drawing = drawing_with_a_view(&mut h);
        crate::workspace::enter(&mut h.app, "design").unwrap();
        h.app.ui.tab = "SURFACE".into();
        let body = h.app.session.model.state().bodies[0].name.clone();
        h.app.run("select.set", serde_json::json!({"items":[{"type":"body","name":body}]})).unwrap();
        let (selected, cam, undo, redo) = (h.app.session.selection.clone(), h.app.cam, h.app.session.undo.len(), h.app.session.redo.len());
        assert!(!selected.is_empty());

        crate::workspace::enter(&mut h.app, "drawing").unwrap();
        let first = h.app.session.drawing("test").unwrap().sheets[0].id;
        solidcraft_engine::drawing_scene::extract(&mut h.app.session, first).unwrap();
        while solidcraft_engine::drawing_scene::step(&mut h.app.session) {}
        let current = h.app.run("drawing.status", serde_json::json!({})).unwrap();
        assert_eq!(current["views"][0]["status"], "current", "{current}");
        h.app.run("drawing.sheet.add", serde_json::json!({"name":"Second"})).unwrap();
        h.frames(3);
        let second = h.app.session.drawing("test").unwrap().sheets[1].id;
        select_sheet(&mut h.app, second);
        h.frames(3);
        // A sheet keeps its own selection (a pick of an object on another sheet is not kept when a
        // sheet is shown), so what Drawing selects is an object of the sheet it shows: a note.
        h.app.run("drawing.note.add", serde_json::json!({"anchor": {"sheet": "Second"}, "at": [100, 100], "content": "NOTE"})).unwrap();
        let note = h.app.session.drawing("test").unwrap().notes[0].id;
        let picked = serde_json::json!({"type":"drawing","drawing":solidcraft_engine::doc::ids::encode(drawing.unwrap()),"object":solidcraft_engine::doc::ids::encode(note)});
        h.app.run("select.set", serde_json::json!({"items":[picked]})).unwrap();
        let sheet_selection = h.app.session.selection.clone();
        let page = |h: &Harness| {
            let shown = crate::drawing_sheet_page::inspect(&h.app);
            (shown["drawing"].clone(), shown["sheet"].clone(), shown["zoom"].clone(), shown["visible_mm"].clone())
        };
        let shown = page(&h);
        assert_eq!(shown.1, serde_json::json!(solidcraft_engine::doc::ids::encode(second)));
        let drawing_steps = h.app.session.undo.len();

        crate::workspace::enter(&mut h.app, "design").unwrap();
        h.frames(3);
        assert_eq!(h.app.ui.tab, "SURFACE", "Design's tab");
        assert_eq!(h.app.session.selection, selected, "Design's selection");
        assert_eq!(h.app.cam, cam, "Design's camera");
        assert_eq!(h.app.session.undo.len(), drawing_steps, "the drawing's new sheet is its own step");
        assert!(undo < drawing_steps && h.app.session.redo.len() == redo);
        let block = h.app.session.doc.features[0].id;
        h.app.run("timeline.edit", serde_json::json!({"feature": block.to_string(), "set": {"length": 60}})).unwrap();
        assert_eq!(h.app.session.open_drawing, drawing, "the model edit leaves the drawing open");
        let status = h.app.run("drawing.status", serde_json::json!({})).unwrap();
        assert_eq!(status["views"][0]["status"], "out_of_date", "the view of the edited box: {status}");

        crate::workspace::enter(&mut h.app, "drawing").unwrap();
        h.frames(3);
        assert_eq!(h.app.session.open_drawing, drawing, "the same drawing");
        assert_eq!(active_sheet(&h.app), Some(second), "on the same sheet");
        assert_eq!(page(&h), shown, "at the same zoom and place");
        assert_eq!(h.app.session.selection, sheet_selection, "with its own selection");
    }

    /// The drawing open when Drawing was left is still open when it is entered again, not the
    /// design's first; a design opened afresh starts on its first drawing.
    #[test]
    fn the_drawing_left_last_comes_back_not_the_first() {
        let mut h = Harness::new();
        drawing_with_a_view(&mut h);
        h.app.run("drawing.create", serde_json::json!({"name":"Second"})).unwrap();
        let ids: Vec<u64> = h.app.session.doc.drawings.iter().map(|d| d.id).collect();
        let (first, later) = (ids[0], ids[1]);
        h.app.run("drawing.open", serde_json::json!({"drawing": solidcraft_engine::doc::ids::encode(later)})).unwrap();
        crate::workspace::enter(&mut h.app, "design").unwrap();
        assert_eq!(h.app.session.open_drawing, Some(later));
        crate::workspace::enter(&mut h.app, "drawing").unwrap();
        assert_eq!(h.app.session.open_drawing, Some(later), "the drawing left last");
        crate::workspace::enter(&mut h.app, "design").unwrap();
        h.app.run("drawing.close", serde_json::json!({})).unwrap();
        reset_document(&mut h.app);
        crate::workspace::enter(&mut h.app, "drawing").unwrap();
        assert_eq!(h.app.session.open_drawing, Some(first), "a fresh start opens the design's first drawing");
    }

    /// The Drawing browser's drop-down lists the design's drawings: New drawing… shows the setup
    /// page, whose Back returns to the drawing left; a drawing made there gets a name of its own;
    /// picking a drawing opens it.
    #[test]
    fn the_drawing_picker_opens_another_drawing_and_makes_a_new_one() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", serde_json::json!({"length":40,"width":20,"height":3})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.frames(4);
        h.step(&serde_json::json!({"click":{"handle":"drawing:first:standard"}})).unwrap();
        h.frames(4);
        let first = h.app.session.open_drawing.expect("the first drawing is open");

        let pick = |h: &mut Harness, handle: &str| {
            h.step(&serde_json::json!({"click":{"handle":"drawing:picker"}})).unwrap();
            h.frames(2);
            h.step(&serde_json::json!({"click":{"handle":handle}})).unwrap();
            h.frames(3);
        };
        pick(&mut h, "drawing:picker:new");
        assert!(h.app.session.open_drawing.is_none(), "New drawing… shows the setup page");
        assert_eq!(h.app.session.doc.drawings.len(), 1, "the drawing left stays in the design");
        h.step(&serde_json::json!({"click":{"handle":"drawing:first:back"}})).unwrap();
        h.frames(3);
        assert_eq!(h.app.session.open_drawing, Some(first), "Back opens the drawing left");

        pick(&mut h, "drawing:picker:new");
        h.step(&serde_json::json!({"click":{"handle":"drawing:first:standard"}})).unwrap();
        h.frames(4);
        let names: Vec<String> = h.app.session.doc.drawings.iter().map(|d| d.name.clone()).collect();
        assert_eq!(names.len(), 2, "{names:?}");
        assert_ne!(names[0], names[1], "the new drawing's name tells it apart");
        let second = h.app.session.doc.drawings[1].id;
        assert_eq!(h.app.session.open_drawing, Some(second), "the new drawing is open");

        pick(&mut h, &format!("drawing:picker:{}", solidcraft_engine::doc::ids::encode(first)));
        assert_eq!(h.app.session.open_drawing, Some(first), "picking a drawing opens it");
        assert_eq!(h.app.session.doc.drawings.len(), 2);
    }

    /// The Drawing browser lists every drawing of the design in its order (#37114): the open one with
    /// its sheets, the others by name; a click on one opens it, from the setup page too.
    #[test]
    fn the_browser_lists_every_drawing_and_a_click_opens_one() {
        let mut h = Harness::new();
        drawing_with_a_view(&mut h);
        for name in ["Second", "Third"] {
            h.app.run("drawing.create", serde_json::json!({ "name": name })).unwrap();
        }
        let encode = solidcraft_engine::doc::ids::encode;
        let ids: Vec<u64> = h.app.session.doc.drawings.iter().map(|d| d.id).collect();
        assert_eq!(ids.len(), 3);
        let row = |id: u64| format!("drawing:browser:{}", encode(id));
        // The drawings' rows and the open one's sheet rows, from the top down.
        let listed = |h: &mut Harness| {
            h.frames(3);
            let mut known: Vec<(String, String)> = Vec::new();
            for drawing in &h.app.session.doc.drawings {
                known.push((row(drawing.id), row(drawing.id)));
                known.extend(
                    drawing.sheets.iter().map(|s| (format!("drawing:browser:sheet:{}", encode(s.id)), format!("sheet of {}", row(drawing.id)))),
                );
            }
            let mut seen: Vec<(f32, String)> = crate::scenario::handles("drawing:browser:")
                .into_iter()
                .filter_map(|(name, at)| known.iter().find(|(key, _)| *key == name).map(|(_, what)| (at.y, what.clone())))
                .collect();
            seen.sort_by(|a, b| a.0.total_cmp(&b.0));
            seen.into_iter().map(|(_, what)| what).collect::<Vec<_>>()
        };
        for open in [ids[0], ids[2], ids[1]] {
            h.frames(3);
            h.step(&serde_json::json!({"click":{"handle":row(open)}})).unwrap();
            h.frames(3);
            assert_eq!(h.app.session.open_drawing, Some(open), "a click on its row opens the drawing");
            let wanted: Vec<String> =
                ids.iter().flat_map(|id| std::iter::once(row(*id)).chain((*id == open).then(|| format!("sheet of {}", row(open))))).collect();
            assert_eq!(listed(&mut h), wanted, "in the design's order, with the sheets of the open one");
        }
        new_drawing(&mut h.app);
        assert_eq!(listed(&mut h), ids.iter().map(|id| row(*id)).collect::<Vec<_>>(), "no sheets while the setup page shows");
        h.step(&serde_json::json!({"click":{"handle":row(ids[2])}})).unwrap();
        h.frames(3);
        assert_eq!(h.app.session.open_drawing, Some(ids[2]));
        assert!(left_for_new(&h.app).is_none(), "the setup page is left");
    }

    /// A double-click on another drawing's row only opens the drawing (#37114): the first click
    /// takes the rows of the drawing left away, and the second falls on a row of the one opened.
    #[test]
    fn a_double_click_on_a_drawing_row_opens_no_view_of_it() {
        let mut h = Harness::new();
        drawing_with_a_view(&mut h);
        for name in ["Second", "Third"] {
            h.app.run("drawing.create", serde_json::json!({ "name": name })).unwrap();
            h.app.run("drawing.view.base", serde_json::json!({"sheet":"Sheet 1","scale":"1:1","position_mm":[150,150]})).unwrap();
        }
        let ids: Vec<u64> = h.app.session.doc.drawings.iter().map(|d| d.id).collect();
        // The design keeps its drawings by name, so the open one is the first by its place in the list.
        for (id, clicks) in [(ids[1], 2), (ids[2], 2), (ids[1], 3), (ids[2], 3)] {
            open_drawing(&mut h.app, ids[0]);
            // Long enough that no click before counts with these.
            h.frames(30);
            let at = |id: u64| {
                let row = format!("drawing:browser:{}", solidcraft_engine::doc::ids::encode(id));
                crate::scenario::handles(&row).into_iter().find(|(name, _)| *name == row).unwrap().1
            };
            let (open, at) = (at(ids[0]), at(id));
            // Two clicks at one place, a few frames apart as a hand's are, so that the second meets
            // the rows of the drawing the first one opened.
            let (pos, button, modifiers) = (egui::pos2(at.x, at.y), egui::PointerButton::Primary, egui::Modifiers::NONE);
            // With a click on the open drawing's row just before them, the second counts as a third.
            for click in (0..clicks).rev() {
                let pos = if click == 2 { egui::pos2(open.x, open.y) } else { pos };
                h.app.synthetic.extend((0..4).map(|_| egui::Event::PointerMoved(pos)));
                h.app.synthetic.extend([true, false].map(|pressed| egui::Event::PointerButton { pos, button, pressed, modifiers }));
            }
            h.settle();
            h.frames(4);
            let met = crate::scenario::handles("drawing:browser:sheet:").into_iter().any(|(name, on)| name.contains(":view:") && on.y == at.y);
            assert!(met, "the second click fell on a view's row");
            assert_eq!(h.app.session.open_drawing, Some(id));
            assert!(h.app.session.selection.is_empty(), "{:?}", h.app.session.selection);
            assert_eq!(h.app.drawing_workspace.options, None, "no Edit View");
        }
    }

    /// A sheet sketch being edited never holds Design: the model's commands and sketch tools work on
    /// the model there, a model command ends the sheet sketch as Finish would, and undo takes the
    /// model's steps.
    #[test]
    fn a_sheet_sketch_stays_open_when_leaving_drawing_then_finishes_before_a_model_edit() {
        let mut h = Harness::new();
        let drawing = drawing_with_a_view(&mut h);
        let sheet = h.app.session.drawing("test").unwrap().sheets[0].id;
        h.app.run("drawing.sketch.create", serde_json::json!({"owner": solidcraft_engine::doc::ids::encode(sheet)})).unwrap();
        crate::workspace::enter(&mut h.app, "design").unwrap();
        assert!(!active(&h.app));
        assert_eq!(h.app.session.open_drawing, drawing);
        assert!(h.app.session.active_sheet_sketch.is_some(), "focus changes do not finish a sketch");
        let features = h.app.session.doc.features.len();
        h.app.run("solid.box", serde_json::json!({"length":5,"width":5,"height":5})).unwrap();
        assert!(h.app.session.active_sheet_sketch.is_none(), "slice3 one-edit authority finishes the sheet sketch");
        assert_eq!(h.app.session.open_drawing, drawing);
        assert_eq!(h.app.session.doc.features.len(), features + 1);
        h.app.run("edit.undo", serde_json::json!({})).unwrap();
        assert_eq!(h.app.session.doc.features.len(), features, "undo in Design takes back the model's step");
        assert!(h.app.session.active_sheet_sketch.is_none(), "and the sheet sketch stays finished");
        h.app.run("sketch.create", serde_json::json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.circle.center", serde_json::json!({"center": [0, 0], "radius": 3})).unwrap();
        h.app.run("sketch.finish", serde_json::json!({})).unwrap();
        assert!(h.app.session.active_sketch.is_none(), "Finish in Design finishes the model's sketch");
        assert!(h.app.session.active_sheet_sketch.is_none(), "the sheet sketch was finished when the model command started");
        crate::workspace::enter(&mut h.app, "drawing").unwrap();
        assert!(!h.app.session.sheet_sketching(), "back in Drawing no sheet sketch is being edited");
    }

    #[test]
    fn view_interior_opens_the_card_and_moves_a_view_in_one_undo_step() {
        use serde_json::json;
        use solidcraft_engine::{doc::ids::decode, drawing_scene};

        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":60,"width":35,"height":12})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.app.run("drawing.create", json!({})).unwrap();
        let created = h.app.run("drawing.view.base", json!({"sheet":"Sheet 1","scale":"1:1","position_mm":[175,140]})).unwrap();
        let id = decode(created["view"].as_str().unwrap()).unwrap();
        let sheet = active_sheet(&h.app).unwrap();
        drawing_scene::extract(&mut h.app.session, sheet).unwrap();
        drawing_scene::step(&mut h.app.session);
        h.frames(6);
        let paper = crate::scenario::rect_of("sheet:paper").unwrap();
        let mm_x = 175.0;
        let x = paper.left() + paper.width() * (mm_x / 420.0);
        let y = paper.bottom() - paper.height() * (140.0 / 297.0);
        h.step(&json!({"move":[x,y]})).unwrap();
        let hover = &crate::drawing_sheet_page::inspect(&h.app)["hover"];
        assert_eq!(hover["object"], created["view"]);
        assert_eq!(hover["on_edge"], false);
        // The hovered view is lit in the accent colour, as a sketch shows what the pointer is over
        // (it was outlined with a box before).
        assert_eq!(hover["lit"], true);
        h.step(&json!({"click":[x,y]})).unwrap();
        h.frames(3);
        // Selected, with its options on the right and nothing floating over the sheet: what the
        // card offered is in the right-click menu.
        assert_eq!(h.app.session.selection, [solidcraft_engine::Sel::Drawing { drawing: h.app.session.open_drawing.unwrap(), object: id }]);
        assert!(crate::scenario::handle_at("drawing:view_selection:project").is_none(), "no card over the view");
        assert_eq!(inspector_title(&h.app), "Edit View");
        h.step(&json!({"click":[x,y], "button":"right"})).unwrap();
        h.frames(3);
        let menu = crate::context_menu::describe(&h.app);
        let rows: Vec<&str> = menu["items"].as_array().unwrap().iter().filter_map(|item| item["label"].as_str()).collect();
        assert_eq!(
            &rows[..7],
            ["Edit View", "Rename", "Projected View", "Section View", "Move View to Sheet", "Copy View to Sheet", "Delete"],
            "{rows:?}"
        );
        crate::context_menu::close(&mut h.app);
        h.frames(2);

        let before = h.app.session.undo.len();
        h.step(&json!({"drag":[[x,y],[x+60.0,y+24.0]]})).unwrap();
        h.frames(4);
        let centre = |h: &Harness| h.app.session.drawing("drawing.inspect").unwrap().view_centre(id).unwrap();
        let after = centre(&h);
        assert!(after.x > 175.0 && after.y < 140.0, "{after:?}");
        assert_eq!(h.app.session.undo.len(), before + 1);
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(centre(&h), Vec2::new(175.0, 140.0));

        // Delete is the Delete key's, with no question of the drawing's own, and Ctrl+Z undoes it.
        h.frames(3);
        h.step(&json!({"click":[x,y]})).unwrap();
        h.frames(3);
        h.step(&json!({"key":"Delete"})).unwrap();
        h.frames(4);
        assert!(h.app.session.drawing("drawing.inspect").unwrap().view(id).is_none(), "the view is deleted at once");
        h.step(&json!({"key":"Z", "cmd": true})).unwrap();
        h.settle();
        assert!(h.app.session.drawing("drawing.inspect").unwrap().view(id).is_some(), "and Ctrl+Z brings it back");
    }

    /// The view editor saves both ways of drawing faces under visible edges.
    #[test]
    fn a_views_panel_saves_shaded_and_unlit_styles_with_edges() {
        use serde_json::json;
        use solidcraft_engine::render::VisualStyle;
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":40,"width":20,"height":3})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.frames(4);
        h.app.run("drawing.create", json!({})).unwrap();
        let made = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1"})).unwrap();
        let view = solidcraft_engine::doc::ids::decode(made["view"].as_str().unwrap()).unwrap();
        h.frames(4);
        let styles = [("Shaded with visible edges", VisualStyle::ShadedVisible), ("Unlit with visible edges", VisualStyle::UnlitVisible)];
        for (label, expected) in styles {
            edit(&mut h.app, view, egui::pos2(400.0, 300.0));
            h.frames(4);
            assert_eq!(h.app.drawing_workspace.options, Some(Tool::Edit(Some(view))));
            h.step(&json!({"click": {"handle": "drawing:edit:style"}})).unwrap();
            h.frames(2);
            h.step(&json!({"widget": label})).unwrap();
            h.frames(2);
            h.step(&json!({"widget": "OK"})).unwrap();
            h.frames(2);
            let style = h.app.session.drawing("drawing.inspect").unwrap().resolve_view(view).unwrap().visual_style.value;
            assert_eq!(style, expected);
            assert!(h.app.drawing_workspace.options.is_none(), "OK closes the panel");
        }
    }

    /// A detail view's card (#25423). Editing a detail view opens it, and editing a base view still
    /// opens Edit View. Shape switches the region keeping its centre and size (a circle of radius r
    /// becomes a square of side 2r), Width sets its size about its centre, the centre's X box moves
    /// it, and Border draws its outline round the detail. Each Apply or OK is one undo step; Cancel
    /// and Esc save nothing; View settings… opens Edit View for the same view.
    #[test]
    fn a_detail_views_card_reshapes_its_region_and_sets_its_border() {
        use serde_json::json;
        use solidcraft_engine::doc::drawing::view::{DetailBoundary, ViewKind};
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":40,"width":20,"height":3})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.frames(4);
        h.app.run("drawing.create", json!({})).unwrap();
        let base = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1"})).unwrap();
        let boundary = json!({"circle": {"centre": [5, 2], "radius": 4}});
        let made = h.app.run("drawing.view.detail", json!({"parent": base["view"], "boundary": boundary, "place": {"at": [300, 100]}})).unwrap();
        let view = solidcraft_engine::doc::ids::decode(made["view"].as_str().unwrap()).unwrap();
        let base = solidcraft_engine::doc::ids::decode(base["view"].as_str().unwrap()).unwrap();
        let detail = |h: &Harness| match h.app.session.drawing("drawing.inspect").unwrap().view(view).unwrap().kind {
            ViewKind::Detail { boundary, border, .. } => (boundary, border),
            _ => panic!("not a detail"),
        };
        h.frames(4);
        edit(&mut h.app, base, egui::pos2(400.0, 300.0));
        h.frames(2);
        assert_eq!(h.app.drawing_workspace.options, Some(Tool::Edit(Some(base))), "a base view opens Edit View");
        close_panel(&mut h.app);
        let steps = h.app.session.undo.len();
        let open = |h: &mut Harness| {
            edit(&mut h.app, view, egui::pos2(400.0, 300.0));
            h.frames(4);
            assert_eq!(h.app.drawing_workspace.options, Some(Tool::Detail(Some(view))), "a detail view opens its card");
            assert!(!inspector_visible(&h.app), "and not the drawing's panel too");
        };
        open(&mut h);
        h.step(&json!({"widget": "Rectangle"})).unwrap();
        h.frames(2);
        h.step(&json!({"widget": "8", "near": "Width"})).unwrap();
        h.step(&json!({"key": "A", "cmd": true})).unwrap();
        h.step(&json!({"text": "10"})).unwrap();
        h.frames(2);
        h.step(&json!({"widget": "Apply"})).unwrap();
        h.frames(2);
        assert_eq!(detail(&h), (DetailBoundary::Rectangle { min: [0.0, -2.0], max: [10.0, 6.0] }, false));
        assert_eq!(h.app.session.undo.len(), steps + 1, "Apply is one undo step");
        assert_eq!(h.app.drawing_workspace.options, Some(Tool::Detail(Some(view))), "and the card stays");
        h.step(&json!({"widget": "5", "near": "X"})).unwrap();
        h.step(&json!({"key": "A", "cmd": true})).unwrap();
        h.step(&json!({"text": "7"})).unwrap();
        h.frames(2);
        h.step(&json!({"widget": "OK"})).unwrap();
        h.frames(2);
        assert_eq!(detail(&h).0, DetailBoundary::Rectangle { min: [2.0, -2.0], max: [12.0, 6.0] }, "X moves the centre");
        assert_eq!(h.app.session.undo.len(), steps + 2);
        assert_eq!(h.app.drawing_workspace.options, None, "OK closes the card");

        // Cancel and Esc save nothing.
        for close in [json!({"widget": "Cancel"}), json!({"key": "Escape"})] {
            open(&mut h);
            h.step(&json!({"widget": "Border"})).unwrap();
            h.frames(2);
            h.step(&close).unwrap();
            h.frames(2);
            assert_eq!(h.app.drawing_workspace.options, None, "{close} closes the card");
            assert!(!detail(&h).1, "{close} saves nothing");
            assert_eq!(h.app.session.undo.len(), steps + 2);
        }

        open(&mut h);
        h.step(&json!({"widget": "Border"})).unwrap();
        h.frames(2);
        h.step(&json!({"widget": "OK"})).unwrap();
        h.frames(2);
        assert!(detail(&h).1, "the border is on");
        assert_eq!(h.app.session.undo.len(), steps + 3);
        h.app.run("edit.undo", json!({})).unwrap();
        assert!(!detail(&h).1, "and undone in one step");

        open(&mut h);
        h.step(&json!({"widget": "View settings…"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.drawing_workspace.options, Some(Tool::Edit(Some(view))), "View settings… opens Edit View");
        assert!(inspector_visible(&h.app));

        // Rename opens Edit View, which has the Name field, not the detail's card (#24734).
        close_panel(&mut h.app);
        rename_view(&mut h.app, view);
        assert_eq!(h.app.drawing_workspace.options, Some(Tool::Edit(Some(view))), "Rename on a detail opens Edit View");
        assert_eq!(h.app.drawing_workspace.rename_view, Some(view), "its Name field is to take the focus");
        h.frames(2);
        assert!(inspector_visible(&h.app));
        assert_eq!(h.app.drawing_workspace.rename_view, None, "and Edit View's Name field took it");
    }

    /// A view's panel has a Tangent edges tick (#26524). It shows the view's value, which a projected
    /// view takes from its parent; OK saves only that setting, as one undo step, and the views that
    /// follow the view draw it too. An undo after Apply reads the tick again.
    #[test]
    fn a_views_panel_shows_tangent_edges() {
        use serde_json::json;
        use solidcraft_engine::doc::drawing_view::TangentEdges::{Hide, Show};
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":40,"width":20,"height":3})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.frames(4);
        h.app.run("drawing.create", json!({})).unwrap();
        let made = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1"})).unwrap();
        let base = solidcraft_engine::doc::ids::decode(made["view"].as_str().unwrap()).unwrap();
        let made = h.app.run("drawing.view.projected", json!({"parent": made["view"], "side": "right"})).unwrap();
        let right = solidcraft_engine::doc::ids::decode(made["view"].as_str().unwrap()).unwrap();
        h.frames(4);
        // (what the view draws, what it sets itself, whether it sets its own visual style)
        let tangent = |h: &Harness, id: u64| {
            let drawing = h.app.session.drawing("drawing.inspect").unwrap();
            let own = &drawing.view(id).unwrap().settings;
            (drawing.resolve_view(id).unwrap().tangent_edges.value, own.tangent_edges, own.visual_style.is_some())
        };
        let tick_and_ok = |h: &mut Harness, id: u64| {
            edit(&mut h.app, id, egui::pos2(400.0, 300.0));
            h.frames(4);
            h.step(&json!({"widget": "Tangent edges"})).unwrap();
            h.frames(2);
            h.step(&json!({"widget": "OK"})).unwrap();
            h.frames(2);
            assert!(h.app.drawing_workspace.options.is_none(), "OK closes the panel");
        };
        tick_and_ok(&mut h, base);
        assert_eq!(tangent(&h, base), (Show, Some(Show), false), "the tick shows them, and nothing else is set");
        assert_eq!(tangent(&h, right), (Show, None, false), "the projected view follows");
        // The projected view's tick reads its parent's Show: a click unticks it.
        tick_and_ok(&mut h, right);
        assert_eq!(tangent(&h, right), (Hide, Some(Hide), false));
        assert_eq!(tangent(&h, base), (Show, Some(Show), false), "its parent keeps its own");
        h.step(&json!({"key":"Z", "cmd": true})).unwrap();
        h.settle();
        assert_eq!(tangent(&h, right), (Show, None, false), "one undo step: it follows again");
        // An undo after Apply reads the tick again, so OK doesn't write the undone value back.
        let steps = h.app.session.undo.len();
        edit(&mut h.app, base, egui::pos2(400.0, 300.0));
        h.frames(4);
        h.step(&json!({"widget": "Tangent edges"})).unwrap();
        h.frames(2);
        h.step(&json!({"widget": "Apply"})).unwrap();
        h.frames(2);
        assert_eq!(tangent(&h, base), (Hide, Some(Hide), false), "Apply unticks it");
        h.app.run("edit.undo", json!({})).unwrap();
        h.frames(3);
        h.step(&json!({"widget": "OK"})).unwrap();
        h.frames(2);
        assert_eq!(tangent(&h, base), (Show, Some(Show), false), "OK keeps what the undo put back");
        assert_eq!(h.app.session.undo.len(), steps, "and adds no undo step");
    }

    /// Edit View offers Modeled threads as symbols only when the design has a modeled thread, unticked
    /// as before (#30710): the tick and OK set it, and nothing else.
    #[test]
    fn a_views_panel_draws_modeled_threads_as_symbols() {
        use serde_json::json;
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.cylinder", json!({"radius": 4, "height": 20, "body_name": "Shaft"})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.frames(4);
        h.app.run("drawing.create", json!({})).unwrap();
        let made = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "view": "front"})).unwrap();
        let base = solidcraft_engine::doc::ids::decode(made["view"].as_str().unwrap()).unwrap();
        let own = |h: &Harness| h.app.session.drawing("test").unwrap().view(base).unwrap().settings.clone();
        edit(&mut h.app, base, egui::pos2(400.0, 300.0));
        h.frames(4);
        assert!(h.step(&json!({"widget": "Modeled threads as symbols"})).is_err(), "no modeled thread");
        h.app.run("solid.thread", json!({"face": [4, 0, 10], "designation": "M8", "length": 10, "from": [4, 0, 20], "modeled": true})).unwrap();
        h.frames(4);
        assert_eq!(own(&h).thread_symbols, None, "off as before");
        h.step(&json!({"widget": "Modeled threads as symbols"})).unwrap();
        h.frames(2);
        h.step(&json!({"widget": "OK"})).unwrap();
        h.frames(2);
        assert_eq!((own(&h).thread_symbols, own(&h).tangent_edges), (Some(true), None));
    }
    /// Edit View offers Follow Hide Edge Lines only when the design has a body set to Hide Edge Lines,
    /// unticked as before (#37057): the tick and OK set it, on that view alone.
    #[test]
    fn a_views_panel_follows_hidden_edge_lines() {
        use serde_json::json;
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 2, "body_name": "Plate"})).unwrap();
        let label = json!({"length": 10, "width": 1, "height": 0.5, "corner": [10, 5, 2], "operation": "new", "body_name": "Label"});
        h.app.run("solid.box", label).unwrap();
        enter(&mut h.app, true).unwrap();
        h.frames(4);
        h.app.run("drawing.create", json!({})).unwrap();
        let made = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "view": "top"})).unwrap();
        let base = solidcraft_engine::doc::ids::decode(made["view"].as_str().unwrap()).unwrap();
        let own = |h: &Harness| h.app.session.drawing("test").unwrap().view(base).unwrap().settings.follow_edge_lines;
        edit(&mut h.app, base, egui::pos2(400.0, 300.0));
        h.frames(4);
        assert!(h.step(&json!({"widget": "Follow Hide Edge Lines"})).is_err(), "no body hides its edge lines");
        h.app.run("body.edge_lines", json!({"body": "Label", "show": false})).unwrap();
        h.frames(4);
        assert_eq!(own(&h), None, "off as before");
        h.step(&json!({"widget": "Follow Hide Edge Lines"})).unwrap();
        h.frames(2);
        h.step(&json!({"widget": "OK"})).unwrap();
        h.frames(2);
        assert_eq!(own(&h), Some(true));
        assert_eq!(h.app.session.drawing("test").unwrap().view(base).unwrap().settings.tangent_edges, None, "nothing else is set");

        // Another design's hidden edge lines can't be read: a view of one isn't offered them.
        h.app.run("drawing.view.edit", json!({"view": made["view"], "set": {"follow_edge_lines": null}})).unwrap();
        let mut linked = (**h.app.session.drawing("test").unwrap()).clone();
        linked.sources[0].path = Some("other.sc".into());
        h.app.session.doc_mut().put_drawing(std::sync::Arc::new(linked));
        edit(&mut h.app, base, egui::pos2(400.0, 300.0));
        h.frames(4);
        assert!(h.step(&json!({"widget": "Follow Hide Edge Lines"})).is_err(), "a linked design's view");
    }

    /// Edit View turns a view's automatic centre marks on (#32487): the tick shows the kinds and
    /// limits, a kind unticked makes the kinds the view's own, and OK with Tangent edges ticked too
    /// saves both as one undo step. Follow parent view or drawing drops the view's own kinds again.
    #[test]
    fn a_views_panel_turns_automatic_centre_marks_on_with_their_kinds() {
        use serde_json::json;
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 3, "body_name": "Plate"})).unwrap();
        let hole = json!({"radius": 3, "height": 5, "base": [20, 10, -1], "axis": "Z", "operation": "cut", "targets": ["Plate"]});
        h.app.run("solid.cylinder", hole).unwrap();
        enter(&mut h.app, true).unwrap();
        h.frames(4);
        h.app.run("drawing.create", json!({})).unwrap();
        let made = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "view": "top"})).unwrap();
        let view = solidcraft_engine::doc::ids::decode(made["view"].as_str().unwrap()).unwrap();
        h.frames(4);
        let marks = |h: &Harness| h.app.session.drawing("drawing.inspect").unwrap().view(view).unwrap().centre_marks.clone();
        let steps = h.app.session.undo.len();
        edit(&mut h.app, view, egui::pos2(400.0, 300.0));
        h.frames(4);
        h.step(&json!({"widget": "Automatic center marks"})).unwrap();
        h.frames(2);
        h.step(&json!({"widget": "Center lines seen from the side"})).unwrap();
        h.step(&json!({"widget": "Tangent edges"})).unwrap();
        h.frames(2);
        h.step(&json!({"widget": "OK"})).unwrap();
        h.frames(2);
        assert_eq!(marks(&h).map(|rule| rule.kinds.map(|kinds| kinds.axes)), Some(Some(false)), "on, with kinds of its own");
        assert_eq!(h.app.session.undo.len(), steps + 1, "one undo step with Tangent edges");
        h.app.run("edit.undo", json!({})).unwrap();
        h.frames(2);
        assert_eq!(marks(&h), None, "undone in one step");
        h.app.run("edit.redo", json!({})).unwrap();
        h.frames(2);
        edit(&mut h.app, view, egui::pos2(400.0, 300.0));
        h.frames(4);
        h.step(&json!({"widget": "Follow parent view or drawing"})).unwrap();
        h.frames(2);
        h.step(&json!({"widget": "OK"})).unwrap();
        h.frames(2);
        assert_eq!(marks(&h).map(|rule| rule.kinds), Some(None), "it follows the drawing's again, marks still on");
    }

    /// Edit View's Hole patterns row gives the view kinds of its own with hole grids' lines on, the
    /// other kinds as they were, in one undo step (#32487).
    #[test]
    fn a_views_panel_turns_hole_pattern_lines_on() {
        use serde_json::json;
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 3, "body_name": "Plate"})).unwrap();
        for x in [10, 20, 30] {
            let hole = json!({"radius": 2, "height": 5, "base": [x, 10, -1], "axis": "Z", "operation": "cut", "targets": ["Plate"]});
            h.app.run("solid.cylinder", hole).unwrap();
        }
        enter(&mut h.app, true).unwrap();
        h.frames(4);
        h.app.run("drawing.create", json!({})).unwrap();
        let made = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "view": "top"})).unwrap();
        let view = solidcraft_engine::doc::ids::decode(made["view"].as_str().unwrap()).unwrap();
        h.app.run("drawing.auto_center_mark.set", json!({"view": made["view"].clone(), "enabled": true})).unwrap();
        h.frames(4);
        let kinds =
            |h: &Harness| h.app.session.drawing("drawing.inspect").unwrap().view(view).unwrap().centre_marks.as_ref().and_then(|rule| rule.kinds);
        assert_eq!(kinds(&h), None, "it follows the drawing's, with no hole grid lines");
        let steps = h.app.session.undo.len();
        edit(&mut h.app, view, egui::pos2(400.0, 300.0));
        h.frames(4);
        h.step(&json!({"widget": "Hole patterns (rows and grids)"})).unwrap();
        h.frames(2);
        h.step(&json!({"widget": "OK"})).unwrap();
        h.frames(2);
        let own = kinds(&h).unwrap();
        assert!(own.patterns && own.holes && own.bolt_circles && own.axes, "{own:?}");
        assert_eq!(h.app.session.undo.len(), steps + 1, "one undo step");
    }

    /// A view of an assembly with an exploded view offers it in the view's panel: picking it and OK
    /// saves the view drawing that exploded view, and picking Assembled puts it back. A projected
    /// view also offers Same as parent, which it shows until it picks its own. A design with no
    /// exploded views has no such row.
    #[test]
    fn a_views_panel_picks_an_exploded_view() {
        use serde_json::json;
        use solidcraft_engine::doc::drawing_view::Exploded;
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("component.create", json!({"name": "Base", "grounded": true})).unwrap();
        h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10})).unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.app.run("component.create", json!({"name": "Arm", "grounded": false})).unwrap();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 10]})).unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.frames(4);
        h.app.run("drawing.create", json!({})).unwrap();
        let made = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1"})).unwrap();
        let view = solidcraft_engine::doc::ids::decode(made["view"].as_str().unwrap()).unwrap();
        h.frames(4);
        edit(&mut h.app, view, egui::pos2(400.0, 300.0));
        h.frames(4);
        assert!(crate::scenario::handle_at("drawing:edit:exploded").is_none(), "no exploded views, no choice");
        close_panel(&mut h.app);

        h.app.run("explode.create", json!({"name": "Apart", "moves": [{"occurrence": "Arm:1", "translate": [0, 0, 30]}]})).unwrap();
        let apart = h.app.session.doc.assembly.exploded.iter().find(|v| v.name == "Apart").unwrap().id;
        h.frames(4);
        let made = h.app.run("drawing.view.projected", json!({"parent": made["view"], "side": "right"})).unwrap();
        let right = solidcraft_engine::doc::ids::decode(made["view"].as_str().unwrap()).unwrap();
        h.frames(4);
        let drawn = |h: &Harness, id: u64| {
            let drawing = h.app.session.drawing("drawing.inspect").unwrap();
            (drawing.resolve_view(id).unwrap().exploded.value, drawing.view(id).unwrap().settings.exploded)
        };
        // The base view picks Apart, then Assembled; the projected view follows it, then sets its
        // own and goes back to following.
        for (id, pick, expected, own) in [
            (view, "Apart", Exploded::View(apart), Some(Exploded::View(apart))),
            (right, "Assembled", Exploded::Assembled, Some(Exploded::Assembled)),
            (right, "Same as parent", Exploded::View(apart), None),
            (view, "Assembled", Exploded::Assembled, Some(Exploded::Assembled)),
        ] {
            edit(&mut h.app, id, egui::pos2(400.0, 300.0));
            h.frames(4);
            h.step(&json!({"click": {"handle": "drawing:edit:exploded"}})).unwrap();
            h.frames(2);
            h.step(&json!({"widget": pick})).unwrap();
            h.frames(2);
            h.step(&json!({"widget": "OK"})).unwrap();
            h.frames(2);
            assert_eq!(drawn(&h, id), (expected, own), "{pick}");
            assert!(h.app.drawing_workspace.options.is_none(), "OK closes the panel");
        }
        assert_eq!(drawn(&h, right), (Exploded::Assembled, None), "the projected view follows its parent");
    }
    /// One Apply in Edit View turns the view's automatic centre marks off and picks an exploded view,
    /// which takes none: both land, in one undo step (#32487).
    #[test]
    fn edit_view_turns_automatic_marks_off_before_it_picks_an_exploded_view() {
        use serde_json::json;
        use solidcraft_engine::doc::drawing_view::Exploded;
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("component.create", json!({"name": "Base", "grounded": true})).unwrap();
        h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10})).unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.app.run("component.create", json!({"name": "Arm", "grounded": false})).unwrap();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 10]})).unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.app.run("explode.create", json!({"name": "Apart", "moves": [{"occurrence": "Arm:1", "translate": [0, 0, 30]}]})).unwrap();
        let apart = h.app.session.doc.assembly.exploded.iter().find(|v| v.name == "Apart").unwrap().id;
        enter(&mut h.app, true).unwrap();
        h.frames(4);
        h.app.run("drawing.create", json!({})).unwrap();
        let made = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1"})).unwrap();
        let view = solidcraft_engine::doc::ids::decode(made["view"].as_str().unwrap()).unwrap();
        h.app.run("drawing.auto_center_mark.set", json!({"view": made["view"], "enabled": true})).unwrap();
        h.frames(4);
        edit(&mut h.app, view, egui::pos2(400.0, 300.0));
        h.frames(4);
        h.step(&json!({"widget": "Automatic center marks"})).unwrap();
        h.frames(2);
        h.step(&json!({"click": {"handle": "drawing:edit:exploded"}})).unwrap();
        h.frames(2);
        h.step(&json!({"widget": "Apart"})).unwrap();
        h.frames(2);
        let steps = h.app.session.undo.len();
        h.step(&json!({"widget": "OK"})).unwrap();
        h.frames(2);
        let exploded = h.app.session.drawing("drawing.inspect").unwrap().view(view).unwrap().settings.exploded;
        let marks = h.app.run("drawing.auto_center_mark.inspect", json!({"view": made["view"]})).unwrap();
        assert_eq!((exploded, marks["enabled"].clone()), (Some(Exploded::View(apart)), json!(false)), "both changes land");
        assert_eq!(h.app.session.undo.len(), steps + 1, "in one undo step");
    }

    /// A view of a folded sheet metal part lists its press-in hardware holes in its panel, as a flat pattern
    /// view does: a click adds the callout on the hole's edge, as one undo step.
    #[test]
    fn a_model_views_panel_adds_a_hardware_callout() {
        use serde_json::json;
        let mut h = Harness::new();
        h.app.home.open = false;
        let rule = json!({"name": "T2", "thickness": "2 mm", "k_factor": 0.5, "bend_radius": "1 mm", "gap": "0.5 mm", "active": true});
        h.app.run("sheet.manage_rules", rule).unwrap();
        h.app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("sheet.flange", json!({"sketch": "Base", "body_name": "Plate"})).unwrap();
        h.app.run("sheet.flange", json!({"edges": [[50, 0, 2]], "height": 20})).unwrap();
        h.app.run("sheet.hardware", json!({"kind": "flush_nut", "thread": "M5", "position": [20, 30, 2]})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.frames(4);
        h.app.run("drawing.create", json!({})).unwrap();
        let made = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "view": "front"})).unwrap();
        let view = solidcraft_engine::doc::ids::decode(made["view"].as_str().unwrap()).unwrap();
        h.frames(4);
        edit(&mut h.app, view, egui::pos2(400.0, 300.0));
        h.frames(4);
        h.step(&json!({"widget": "FLUSH NUT M5"})).unwrap();
        h.frames(2);
        let notes = |h: &Harness| h.app.session.drawing("drawing.inspect").unwrap().notes.len();
        assert_eq!(notes(&h), 1, "the click added the callout");
        h.step(&json!({"key":"Z", "cmd": true})).unwrap();
        h.settle();
        assert_eq!(notes(&h), 0, "one undo step takes it away");
    }

    /// A drawing of a 100 x 50 x 20 box, its front view at 1:2 centred on (150, 150), and a section
    /// of it through `line` (on the front's plane) placed at (300, 60), with its Edit View open: the
    /// harness, the front view and the section.
    fn section_in_edit_view(line: serde_json::Value) -> (Harness, u64, u64) {
        use serde_json::json;
        use solidcraft_engine::doc::ids::decode;
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":100,"width":50,"height":20})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.frames(4);
        h.app.run("drawing.create", json!({})).unwrap();
        let front = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "scale": "1:2", "position_mm": [150, 150]})).unwrap();
        let made = h.app.run("drawing.view.section", json!({"parent": front["view"], "line": line, "place": {"at": [300, 60]}})).unwrap();
        let (front, section) = (decode(front["view"].as_str().unwrap()).unwrap(), decode(made["view"].as_str().unwrap()).unwrap());
        h.frames(4);
        edit(&mut h.app, section, egui::pos2(400.0, 300.0));
        h.frames(4);
        assert_eq!(h.app.drawing_workspace.options, Some(Tool::Edit(Some(section))), "a section view opens Edit View");
        (h, front, section)
    }

    /// Section view `view`'s cutting line, its letter and where it stands on the sheet.
    fn section_now(h: &Harness, view: u64) -> (solidcraft_engine::doc::drawing::cutting_line::CuttingLine, String, cad_values::Vec2) {
        use solidcraft_engine::doc::drawing::view::ViewKind;
        let drawing = h.app.session.drawing("drawing.inspect").unwrap();
        let record = drawing.view(view).unwrap();
        let ViewKind::Section { line, .. } = &record.kind else { panic!("a section view") };
        (line.clone(), record.label.as_ref().unwrap().letter.clone(), drawing.view_centre(view).unwrap())
    }

    /// A section view's Edit View flips its cutting line (#32740): a click on Flip direction is one
    /// `drawing.view.edit` and one undo step, and the panel stays open. A half line's arrows go to its
    /// other side and its last leg mirrors through its turn; the section keeps its letter and its
    /// place on the sheet. An undo puts the line back.
    #[test]
    fn edit_view_flips_a_sections_cutting_line_in_one_undo_step() {
        use serde_json::json;
        let (mut h, _, section) =
            section_in_edit_view(json!({"kind": "half", "points": [[-10.0, 10.0], [50.0, 10.0], [50.0, -10.0]], "arrows": "left"}));
        let (before, letter, place) = section_now(&h, section);
        let steps = h.app.session.undo.len();
        h.step(&json!({"widget": "Flip direction"})).unwrap();
        h.frames(2);
        let (line, letter_now, place_now) = section_now(&h, section);
        assert_eq!(line, before.flipped().unwrap(), "the arrows flip and the last leg mirrors");
        assert_eq!(line.points().last().map(|p| (p.x, p.y)), Some((50.0, 30.0)), "{line:?}");
        assert_eq!((letter_now, place_now), (letter, place), "the section keeps its letter and its place");
        assert_eq!(h.app.session.undo.len(), steps + 1, "one undo step");
        assert_eq!(h.app.drawing_workspace.options, Some(Tool::Edit(Some(section))), "the panel stays open");
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(section_now(&h, section).0, before, "undone in one step");
    }

    /// A section view's Edit View hides its cutting line on the parent view and shows it again
    /// (#32740): each click is one undo step, the panel stays open, and the section keeps its label.
    #[test]
    fn edit_view_hides_and_shows_a_sections_cutting_line() {
        use serde_json::json;
        let (mut h, _, section) = section_in_edit_view(json!({"kind": "full", "points": [[50.0, -10.0], [50.0, 70.0]], "arrows": "right"}));
        let label = |h: &Harness| {
            let label = h.app.session.drawing("test").unwrap().view(section).unwrap().label.clone().unwrap();
            (label.show_cutting_line, label.shown, label.show_letter)
        };
        assert_eq!(label(&h), (true, true, true), "a new section shows its line");
        let steps = h.app.session.undo.len();
        for (k, shown) in [(1, false), (2, true)] {
            h.step(&json!({"widget": "Show cutting line"})).unwrap();
            h.frames(2);
            assert_eq!(label(&h), (shown, true, true), "click {k}");
            assert_eq!(h.app.session.undo.len(), steps + k, "one undo step each");
            assert_eq!(h.app.drawing_workspace.options, Some(Tool::Edit(Some(section))), "the panel stays open");
        }
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(label(&h), (false, true, true), "undone in one step");
    }

    /// A section view's Edit View switches its cutting line between full and half (#32740): each pick
    /// of Kind is one `drawing.view.edit` and one undo step, and the section keeps its letter and its
    /// place. Half turns the line at its middle, away from its arrows (Q6); Full takes it back to the
    /// line it was. A line the drawing would refuse, here one too short to turn, sends nothing: the
    /// status line gives the rule's words.
    #[test]
    fn edit_view_switches_a_section_between_full_and_half() {
        use serde_json::json;
        use solidcraft_engine::doc::drawing::cutting_line::SectionKind;
        let (mut h, _, section) = section_in_edit_view(json!({"kind": "full", "points": [[50.0, -10.0], [50.0, 70.0]], "arrows": "right"}));
        let pick = |h: &mut Harness, kind: &str| {
            h.step(&json!({"click": {"handle": "drawing:edit:cut_kind"}})).unwrap();
            h.frames(2);
            h.step(&json!({"widget": kind})).unwrap();
            h.frames(2);
        };
        let (before, letter, place) = section_now(&h, section);
        let steps = h.app.session.undo.len();
        pick(&mut h, "Half");
        let (half, letter_now, place_now) = section_now(&h, section);
        assert_eq!(half, before.switched(SectionKind::Half).unwrap(), "it turns at its middle");
        assert_eq!(half.points().get(1).map(|p| (p.x, p.y)), Some((50.0, 30.0)), "{half:?}");
        assert_eq!((letter_now, place_now), (letter.clone(), place), "the section keeps its letter and its place");
        assert_eq!(h.app.session.undo.len(), steps + 1, "one undo step");
        pick(&mut h, "Full");
        let (full, letter_now, place_now) = section_now(&h, section);
        assert_eq!(full, before, "back to the line it was");
        assert_eq!((letter_now, place_now), (letter, place));
        assert_eq!(h.app.session.undo.len(), steps + 2, "one undo step each");
        assert_eq!(h.app.drawing_workspace.options, Some(Tool::Edit(Some(section))), "the panel stays open");

        // A line 0.0000015 mm long would turn into legs shorter than the drawing takes.
        let short = json!({"kind": "full", "points": [[50.0, 10.0], [50.0, 10.0000015]], "arrows": "right"});
        h.app.run("drawing.view.edit", json!({"view": solidcraft_engine::doc::ids::encode(section), "set": {"line": short}})).unwrap();
        h.frames(2);
        let (short, ..) = section_now(&h, section);
        let steps = h.app.session.undo.len();
        pick(&mut h, "Half");
        assert_eq!(section_now(&h, section).0, short, "the line is kept as it was");
        assert_eq!(h.app.session.undo.len(), steps, "and nothing is sent");
        let said = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
        let why = "a cutting line's points are at least 0.000001 mm apart";
        assert_eq!(said, crate::friendly_error("drawing.view.edit", why), "the rule's words, before anything is sent");
    }

    /// A section of its cut face alone has a straight line, so its Edit View offers no Kind (#37702); Flip
    /// direction works as on any section, in one undo step, and it goes on showing its cut face alone.
    #[test]
    fn edit_view_flips_a_cut_face_alone_and_offers_no_kind() {
        use serde_json::json;
        use solidcraft_engine::doc::{drawing::view::ViewKind, ids};
        let line = json!({"kind": "full", "points": [[50.0, -10.0], [50.0, 70.0]], "arrows": "right"});
        let (mut h, front, _) = section_in_edit_view(line.clone());
        assert!(crate::scenario::handle_at("drawing:edit:cut_kind").is_some(), "a whole section has a Kind");
        for only in ["revolved", "removed"] {
            let mut p = json!({"parent": ids::encode(front), "line": line, "cut_only": only});
            if only == "removed" {
                p["place"] = json!({"at": [230, 60]});
            }
            let made = h.app.run("drawing.view.section", p).unwrap();
            let section = ids::decode(made["view"].as_str().unwrap()).unwrap();
            edit(&mut h.app, section, egui::pos2(400.0, 300.0));
            h.frames(4);
            assert_eq!(h.app.drawing_workspace.options, Some(Tool::Edit(Some(section))), "{only}");
            assert!(crate::scenario::handle_at("drawing:edit:cut_kind").is_none(), "{only}: no Kind");
            let now = |h: &Harness| {
                let d = h.app.session.drawing("test").unwrap().clone();
                let ViewKind::Section { line, .. } = d.view(section).unwrap().kind.clone() else { panic!("a section view") };
                (line, d.view_centre(section).unwrap(), d.cut_only(section).map(|only| only.name()))
            };
            let (before, place, _) = now(&h);
            let steps = h.app.session.undo.len();
            h.step(&json!({"widget": "Flip direction"})).unwrap();
            h.frames(2);
            assert_eq!(now(&h), (before.flipped().unwrap(), place, Some(only)), "{only}: {:?}", h.app.status);
            assert_eq!(h.app.session.undo.len(), steps + 1, "{only}: one undo step");
        }
    }

    fn native_break_fixture(width: u32, height: u32) -> (Harness, u64, u64) {
        use serde_json::json;
        use solidcraft_engine::doc::ids::decode;
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.preferences.drawing_sheets_visibility = "multiple".into();
        h.call("ui.resize", json!({"width":width,"height":height}));
        h.app.run("solid.box", json!({"length":240,"width":70,"height":20})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.app.run("drawing.create", json!({})).unwrap();
        let made = h.app.run("drawing.view.base", json!({"sheet":"Sheet 1","view":"front","scale":"1:1","position_mm":[160,160]})).unwrap();
        let view = decode(made["view"].as_str().unwrap()).unwrap();
        let sheet = active_sheet(&h.app).unwrap();
        h.app.ui.tab = "DRAWING LAYOUT".into();
        native_break_ready(&mut h, sheet);
        (h, view, sheet)
    }

    fn native_break_ready(h: &mut Harness, sheet: u64) {
        use solidcraft_engine::drawing_scene;
        drawing_scene::extract(&mut h.app.session, sheet).unwrap();
        for _ in 0..32 {
            if !drawing_scene::step(&mut h.app.session) {
                break;
            }
        }
        h.frames(6);
    }

    fn native_break_start(h: &mut Harness) {
        h.step(&serde_json::json!({"click":{"handle":"button:drawing.view.break"}})).unwrap();
        h.frames(3);
        assert!(placing_break(&h.app));
        assert!(inspector_visible(&h.app));
        assert_eq!(inspector_title(&h.app), "Break View");
    }

    fn native_sheet_click(h: &mut Harness, x_mm: f64, y_mm: f64) {
        let paper = crate::scenario::rect_of("sheet:paper").unwrap();
        let x = paper.left() + paper.width() * (x_mm as f32 / 420.0);
        let y = paper.bottom() - paper.height() * (y_mm as f32 / 297.0);
        h.step(&serde_json::json!({"click":[x,y]})).unwrap();
        h.frames(3);
    }

    fn native_break_count(h: &Harness, view: u64) -> usize {
        h.app.session.drawing("test").unwrap().view(view).unwrap().breaks.as_ref().map_or(0, |breaks| breaks.bands.len())
    }

    /// The ribbon starts the native tool on the real sheet. Each pair commits one break; the tool
    /// stays in hand, Escape drops it, and Undo removes only the last pair. Both panel sizes work.
    #[test]
    fn native_break_tool_repeats_on_the_sheet_at_both_window_sizes() {
        for (width, height) in [(1280, 720), (960, 640)] {
            let (mut h, view, sheet) = native_break_fixture(width, height);
            native_break_start(&mut h);
            native_sheet_click(&mut h, 110.0, 160.0);
            assert!(h.app.drawing_workspace.breaks.as_ref().unwrap().first.is_some());
            native_sheet_click(&mut h, 160.0, 160.0);
            assert_eq!(native_break_count(&h, view), 1);
            assert!(placing_break(&h.app), "another pair can follow");
            native_break_ready(&mut h, sheet);
            native_sheet_click(&mut h, 180.0, 160.0);
            native_sheet_click(&mut h, 195.0, 160.0);
            assert_eq!(native_break_count(&h, view), 2);
            assert!(h.app.drawing_workspace.breaks.as_ref().unwrap().first.is_none());
            h.step(&serde_json::json!({"key":"Escape"})).unwrap();
            h.frames(2);
            assert!(!placing_break(&h.app));
            assert!(h.app.drawing_workspace.breaks.is_none());
            h.app.run("edit.undo", serde_json::json!({})).unwrap();
            assert_eq!(native_break_count(&h, view), 1, "one undo removes the last pair");
        }
    }

    /// Break View on a view with a centre mark is refused: no break is made, and the status names
    /// the tool and says what to do in plain words, not the command's own (#40129).
    #[test]
    fn a_refused_break_names_the_tool_in_plain_words() {
        use serde_json::json;
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.preferences.drawing_sheets_visibility = "multiple".into();
        h.call("ui.resize", json!({"width":1280,"height":720}));
        h.app.run("solid.box", json!({"length":240,"width":70,"height":20,"body_name":"Bar"})).unwrap();
        let hole = json!({"radius":6,"height":100,"base":[200,-10,10],"axis":"Y","operation":"cut","targets":["Bar"]});
        h.app.run("solid.cylinder", hole).unwrap();
        enter(&mut h.app, true).unwrap();
        h.app.run("drawing.create", json!({})).unwrap();
        let made = h.app.run("drawing.view.base", json!({"sheet":"Sheet 1","view":"front","scale":"1:1","position_mm":[160,160]})).unwrap();
        let view = solidcraft_engine::doc::ids::decode(made["view"].as_str().unwrap()).unwrap();
        h.app.run("drawing.center_mark.add", json!({"view":made["view"],"edge":[206,0,10],"overshoot_mm":2.0})).unwrap();
        let sheet = active_sheet(&h.app).unwrap();
        h.app.ui.tab = "DRAWING LAYOUT".into();
        native_break_ready(&mut h, sheet);
        native_break_start(&mut h);
        h.app.status = None;
        native_sheet_click(&mut h, 110.0, 160.0);
        native_sheet_click(&mut h, 160.0, 160.0);
        assert_eq!(native_break_count(&h, view), 0, "no break is made");
        let status = h.app.status.as_ref().map(|status| status.0.clone()).unwrap_or_default();
        assert_eq!(
            status,
            "Break View: a broken view can only have linear and angle dimensions for now: remove its other annotations and sketches first"
        );
    }

    /// Pointer drags on the real angle and gap tracks work at both panel sizes. Saving the
    /// oblique angle cannot introduce a redraw requirement through its presentation round trip:
    /// another pair is accepted with the same angle and paper gap.
    #[test]
    fn native_break_oblique_angle_allows_a_second_pair() {
        use serde_json::json;
        for (width, height) in [(1280, 720), (960, 640)] {
            let (mut h, view, sheet) = native_break_fixture(width, height);
            native_break_start(&mut h);
            for (label, fraction) in [("Cut line angle for all breaks", 1.0 / 3.0), ("Gap on paper", 0.5)] {
                let track = crate::scenario::rect_of(&format!("dialog:slider_track:{label}")).unwrap();
                let range = track.x_range().shrink(track.height() / 2.5);
                assert!(range.span() > 0.0, "{width}×{height}: usable {label} track {track:?}");
                let start = track.center();
                let end = egui::pos2(egui::lerp(range, fraction), track.center().y);
                h.step(&json!({"drag":[[start.x,start.y],[end.x,end.y]],"steps":8})).unwrap();
                h.frames(3);
            }
            let degrees = h.app.drawing_workspace.breaks.as_ref().unwrap().angle_degrees;
            assert!((-80.0..=-40.0).contains(&degrees), "{width}×{height}: pointer chose an oblique angle: {degrees}");
            native_sheet_click(&mut h, 110.0, 160.0);
            native_sheet_click(&mut h, 160.0, 160.0);
            assert_eq!(native_break_count(&h, view), 1);
            let saved = h.app.session.drawing("test").unwrap().view(view).unwrap().breaks.as_ref().unwrap();
            let (angle, gap) = (saved.line_angle, saved.bands[0].gap_mm);
            assert!((angle - degrees.to_radians()).abs() < 1e-12, "the picked angle is saved");
            assert!((9.0..=12.0).contains(&gap), "{width}×{height}: pointer changed the default 5 mm gap: {gap}");
            native_break_ready(&mut h, sheet);
            native_sheet_click(&mut h, 180.0, 160.0);
            native_sheet_click(&mut h, 195.0, 160.0);
            let saved = h.app.session.drawing("test").unwrap().view(view).unwrap().breaks.as_ref().unwrap();
            assert_eq!(saved.bands.len(), 2);
            assert_eq!(saved.line_angle, angle);
            assert!(saved.bands.iter().all(|band| band.gap_mm == gap));
        }
    }

    /// Opening a file or command-created break must not round its angle or gap to the
    /// interactive slider's steps or range. The next pair uses precisely the saved values.
    #[test]
    fn native_break_preserves_saved_angle_and_gap_when_the_controls_only_paint() {
        use serde_json::json;
        for (degrees, gap) in [(-42.5_f64, 1.25), (270.0, 0.125)] {
            let (mut h, view, sheet) = native_break_fixture(1280, 720);
            let angle = degrees.to_radians();
            h.app
                .run(
                    "drawing.view.break",
                    json!({
                        "view": solidcraft_engine::doc::ids::encode(view), "angle_rad": angle,
                        "breaks":[{"start":40,"end":60,"gap_mm":gap}]
                    }),
                )
                .unwrap();
            native_break_ready(&mut h, sheet);
            h.app.session.selection = vec![solidcraft_engine::Sel::Drawing { drawing: h.app.session.open_drawing.unwrap(), object: view }];
            native_break_start(&mut h);
            h.frames(5);
            let shown = h.app.drawing_workspace.breaks.as_ref().unwrap();
            assert_eq!(shown.angle_degrees, angle.to_degrees());
            native_sheet_click(&mut h, 170.0, 160.0);
            native_sheet_click(&mut h, 190.0, 160.0);
            let saved = h.app.session.drawing("test").unwrap().view(view).unwrap().breaks.as_ref().unwrap();
            assert_eq!(saved.bands.len(), 2);
            assert_eq!(saved.line_angle, angle);
            assert!(saved.bands.iter().all(|band| band.gap_mm == gap));
        }
    }

    /// A pending pick never joins a line in another view. Escape discards that pair while keeping
    /// the tool in hand; a further Escape leaves it.
    #[test]
    fn native_break_tool_switches_views_and_cancels_pending_picks() {
        use serde_json::json;
        let (mut h, first, sheet) = native_break_fixture(1280, 720);
        let other = h.app.run("drawing.view.base", json!({"sheet":"Sheet 1","view":"front","scale":"1:2","position_mm":[170,80]})).unwrap();
        let other = solidcraft_engine::doc::ids::decode(other["view"].as_str().unwrap()).unwrap();
        native_break_ready(&mut h, sheet);
        native_break_start(&mut h);
        native_sheet_click(&mut h, 110.0, 160.0);
        assert_eq!(h.app.drawing_workspace.breaks.as_ref().unwrap().view, Some(first));
        let pending = h.app.drawing_workspace.breaks.as_ref().unwrap().first;
        native_sheet_click(&mut h, 400.0, 270.0);
        assert_eq!(h.app.drawing_workspace.breaks.as_ref().unwrap().first, pending, "empty paper cannot finish a pair");
        assert_eq!(native_break_count(&h, first), 0);
        native_sheet_click(&mut h, 140.0, 80.0);
        let draft = h.app.drawing_workspace.breaks.as_ref().unwrap();
        assert_eq!(draft.view, Some(other));
        assert!(draft.first.is_some());
        assert_eq!(native_break_count(&h, first), 0);
        assert_eq!(native_break_count(&h, other), 0);
        h.step(&json!({"key":"Escape"})).unwrap();
        h.frames(2);
        assert!(placing_break(&h.app), "Escape first cancels only the unfinished pair");
        let draft = h.app.drawing_workspace.breaks.as_ref().unwrap();
        assert_eq!(draft.view, Some(other));
        assert!(draft.first.is_none());
        h.step(&json!({"key":"Escape"})).unwrap();
        h.frames(2);
        assert!(h.app.drawing_workspace.breaks.is_none(), "Escape without a pending pair leaves the tool");
    }

    /// Rotating cuts never silently reuses offsets measured along their old normal. The explicit
    /// redraw action removes them in one command, retaining the chosen angle for the new pair.
    #[test]
    fn native_break_angle_change_requires_deliberate_redraw() {
        use serde_json::json;
        let (mut h, view, sheet) = native_break_fixture(1280, 720);
        native_break_start(&mut h);
        native_sheet_click(&mut h, 110.0, 160.0);
        native_sheet_click(&mut h, 160.0, 160.0);
        native_break_ready(&mut h, sheet);
        h.app.drawing_workspace.breaks.as_mut().unwrap().angle_degrees = -42.0;
        h.frames(2);
        assert_eq!(native_break_count(&h, view), 1);
        let saved = h.app.session.drawing("test").unwrap().view(view).unwrap().breaks.as_ref().unwrap();
        assert_eq!(saved.line_angle, -std::f64::consts::FRAC_PI_2, "existing cuts keep their original normal");
        assert!(inspector_visible(&h.app));
        assert!(h.widget("Redraw all breaks").is_some(), "the inspector exposes its redraw button to accessibility");
        assert_eq!(
            crate::scenario::handle_at("drawing:break:clear"),
            crate::scenario::rect_of("drawing:break:clear").map(|rect| rect.center()),
            "the visible redraw button is also an interaction target"
        );
        h.step(&json!({"click":{"handle":"drawing:break:clear"}})).unwrap();
        h.frames(2);
        assert_eq!(native_break_count(&h, view), 0);
        assert_eq!(h.app.drawing_workspace.breaks.as_ref().unwrap().angle_degrees, -42.0);
        native_break_ready(&mut h, sheet);
        native_sheet_click(&mut h, 110.0, 160.0);
        native_sheet_click(&mut h, 160.0, 160.0);
        let saved = h.app.session.drawing("test").unwrap().view(view).unwrap().breaks.as_ref().unwrap();
        assert!((saved.line_angle - (-42_f64).to_radians()).abs() < 1e-12);
    }

    /// #31816: Ctrl+W on a sheet closes its view, but a Ctrl+W chord bound to a tool the sheet has
    /// (here Ctrl+Shift+W for Dimension) still opens that tool there and closes nothing.
    #[test]
    fn a_ctrl_w_chord_bound_to_a_sheet_tool_opens_it() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", serde_json::json!({"length":40,"width":20,"height":3})).unwrap();
        h.app.run("drawing.create", serde_json::json!({})).unwrap();
        h.app.session.mark_saved();
        h.frames(4);
        crate::keymap::bind(&mut h.app, "sketch.dimension", "Ctrl+Shift+W", true).unwrap();
        let views = h.app.docs.views.len();
        h.step(&serde_json::json!({"key": "W", "cmd": true, "shift": true})).unwrap();
        h.frames(4);
        assert_eq!(h.app.drawing_workspace.options, Some(Tool::Dimension(None)), "the sheet's Dimension opened");
        assert_eq!((h.app.docs.views.len(), h.app.docs.count()), (views, 1), "nothing closed");
    }

    /// #12190: a two-key shortcut starts the sheet's own tool, as one key does, and no model command
    /// behind the sheet.
    #[test]
    fn two_keys_one_after_the_other_start_a_sheet_tool() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", serde_json::json!({"length":40,"width":20,"height":3})).unwrap();
        h.app.run("drawing.create", serde_json::json!({})).unwrap();
        h.frames(4);
        crate::keymap::bind(&mut h.app, "sketch.dimension", "N D", true).unwrap();
        crate::keymap::bind(&mut h.app, "solid.cylinder", "K K", true).unwrap();
        for key in ["K", "K", "N", "D"] {
            h.step(&serde_json::json!({"key": key})).unwrap();
            h.frames(2);
            assert_eq!(crate::keymap::waiting_first(&h.app).is_some(), key == "N", "{key}");
            assert!(h.app.dialog.is_none(), "{key}: no model command runs");
        }
        assert_eq!(h.app.drawing_workspace.options, Some(Tool::Dimension(None)));
        // A sketch tool and a drawing command may share a key; on the sheet the tool's key is not kept waiting.
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", serde_json::json!({"length":40,"width":20,"height":3})).unwrap();
        h.app.run("drawing.create", serde_json::json!({})).unwrap();
        h.frames(4);
        crate::keymap::bind(&mut h.app, "assembly.bom", "D P", true).unwrap();
        crate::keymap::bind(&mut h.app, "sketch.dimension", "D", true).unwrap();
        assert_eq!(crate::keymap::keys(&h.app, "assembly.bom"), ["D P"]);
        h.step(&serde_json::json!({"key": "D"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.drawing_workspace.options, Some(Tool::Dimension(None)));
        // A model command with the first key alone doesn't run on the sheet, so it is not in the way
        // there; nor does a model command take the second key from the sheet's own tool.
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", serde_json::json!({"length":40,"width":20,"height":3})).unwrap();
        h.app.run("drawing.create", serde_json::json!({})).unwrap();
        h.frames(4);
        crate::keymap::bind(&mut h.app, "solid.box", "N", true).unwrap();
        crate::keymap::bind(&mut h.app, "sketch.dimension", "N K", true).unwrap();
        crate::keymap::bind(&mut h.app, "assembly.bom", "J P", true).unwrap();
        crate::keymap::bind(&mut h.app, "solid.cylinder", "J K", true).unwrap();
        crate::keymap::bind(&mut h.app, "sketch.point", "K", true).unwrap();
        for key in ["N", "K"] {
            h.step(&serde_json::json!({"key": key})).unwrap();
            h.frames(2);
            assert!(h.app.dialog.is_none(), "{key}: no model command runs");
        }
        assert_eq!(h.app.drawing_workspace.options, Some(Tool::Dimension(None)));
        assert!(!crate::toolbar::run_two_keys(&mut h.app, false, true, "J K"), "K is left to what it does alone");
    }

    /// A blank sheet's ribbon offers every tool that has a working panel: a click opens it.
    #[test]
    fn a_blank_sheets_working_tools_open_from_the_ribbon() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", serde_json::json!({"length":40,"width":20,"height":3})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.frames(4);
        h.app.run("drawing.create", serde_json::json!({})).unwrap();
        h.frames(6);
        for (tab, id, tool) in [
            ("DRAWING LAYOUT", "drawing.view.base.planned", Tool::Base),
            ("DRAWING LAYOUT", "drawing.view.section.planned", Tool::Section),
            ("DRAWING ANNOTATE", "drawing.dimension", Tool::Dimension(None)),
            ("DRAWING ANNOTATE", "drawing.centre_mark", Tool::CentreMark),
            ("DRAWING ANNOTATE", "drawing.centre_line", Tool::CentreLine),
            ("DRAWING ANNOTATE", "drawing.note", Tool::Note(None)),
            ("DRAWING ANNOTATE", "drawing.gdt", Tool::Gdt(None)),
            ("DRAWING ANNOTATE", "drawing.datum", Tool::Datum(None)),
            ("DRAWING PARTS", "drawing.parts_list", Tool::PartsList(None)),
            ("DRAWING PARTS", "drawing.balloon", Tool::Balloon(None)),
            ("DRAWING REVIEW", "drawing.revision.tag.add.planned", Tool::RevisionTag(None)),
            ("DRAWING REVIEW", "drawing.export", Tool::Export),
        ] {
            close_panel(&mut h.app);
            h.app.ui.tab = tab.into();
            h.frames(4);
            assert!(crate::scenario::handle_at(&format!("button:{id}")).is_some(), "{id} is on {tab}");
            h.step(&serde_json::json!({"click":{"handle":format!("button:{id}")}})).unwrap();
            h.frames(4);
            assert_eq!(h.app.drawing_workspace.options, Some(tool), "{id} opens its panel from the ribbon");
            let spec = solidcraft_engine::find_command(id).unwrap();
            assert!(!crate::toolbar::coming_soon(&h.app, spec), "{id} is drawn as a working tool, not faded");
        }
        let auxiliary = solidcraft_engine::find_command("drawing.view.auxiliary.planned").unwrap();
        assert!(crate::toolbar::coming_soon(&h.app, auxiliary), "Auxiliary View opens nothing yet: faded, coming soon");
        assert_eq!(h.app.tr_by_id("ui.drawing_ribbon.planned"), "Coming soon");
    }

    /// The ribbon's Pictorial View is Base View's placement looking isometric (#18995): a click on
    /// the sheet places the view `drawing.view.base` makes with `view: "iso"`, and Esc ends it.
    #[test]
    fn pictorial_view_opens_base_view_placement_looking_isometric() {
        use serde_json::json;
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":40,"width":20,"height":3})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.app.run("drawing.create", json!({})).unwrap();
        h.frames(6);
        let spec = solidcraft_engine::find_command("drawing.view.pictorial").unwrap();
        assert!(!crate::toolbar::coming_soon(&h.app, spec), "Pictorial View is drawn as a working tool, not faded");
        assert!(start(&mut h.app, "drawing.view.pictorial"));
        h.frames(4);
        assert_eq!(h.app.drawing_workspace.options, Some(Tool::Base));
        assert!(placing_view(&h.app));
        let paper = crate::scenario::rect_of("sheet:paper").unwrap();
        let at = [paper.left() + paper.width() * 0.35, paper.center().y];
        h.step(&json!({"move": at})).unwrap();
        h.step(&json!({"click": at})).unwrap();
        h.frames(4);
        h.step(&json!({"key":"Escape"})).unwrap();
        h.frames(2);
        assert!(!placing_view(&h.app));
        let drawing = h.app.session.drawing("drawing.inspect").unwrap().clone();
        assert_eq!(drawing.views.len(), 1, "one click places one view");
        let placed = h.app.run("drawing.view.inspect", json!({"view": solidcraft_engine::doc::ids::encode(drawing.views[0].id)})).unwrap();
        let iso = h.app.run("drawing.view.base", json!({"sheet":"Sheet 1","view":"iso","scale":"1:1","position_mm":[300,200]})).unwrap();
        let iso = h.app.run("drawing.view.inspect", json!({"view": iso["view"]})).unwrap();
        assert_eq!((&placed["kind"], &placed["direction"]), (&iso["kind"], &iso["direction"]), "{placed}");
        // Scripts call the real command: the ribbon id stays planned and refuses.
        assert!(h.app.run("drawing.view.pictorial", json!({})).is_err());
    }

    /// The ribbon's Flat Pattern View and Model Dimensions run their commands (#18995): Model
    /// Dimensions on the view selected on the sheet, saying what it added, and Flat Pattern View on the
    /// sheet shown. Each is one undo step; a refusal goes on the status line and changes nothing.
    #[test]
    fn flat_pattern_and_model_dimensions_buttons_run_their_commands() {
        use serde_json::json;
        use solidcraft_engine::doc::drawing::view::ViewKind;
        let status = |h: &Harness| h.app.status.clone().map(|(text, _, error)| (text, error));
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":40,"width":20,"height":3})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.app.run("drawing.create", json!({})).unwrap();
        let top = h.app.run("drawing.view.base", json!({"sheet":"Sheet 1","view":"top","scale":"1:1","position_mm":[150,150]})).unwrap();
        let top = solidcraft_engine::doc::ids::decode(top["view"].as_str().unwrap()).unwrap();
        h.app.ui.tab = "DRAWING ANNOTATE".into();
        h.frames(4);
        for id in ["drawing.view.flat_pattern", "drawing.dimension.from_model.planned"] {
            let spec = solidcraft_engine::find_command(id).unwrap();
            assert!(!crate::toolbar::coming_soon(&h.app, spec), "{id} is drawn as a working tool, not faded");
        }
        let dimensions = |h: &Harness| h.app.session.drawing("drawing.inspect").unwrap().dimensions.len();

        crate::test_support::click(&mut h, "button:drawing.dimension.from_model.planned");
        assert_eq!(status(&h), Some((tr!(h.app, "ui.drawing_ribbon.select_view_first").to_string(), true)), "nothing selected");
        assert_eq!(dimensions(&h), 0);
        let drawing = h.app.session.open_drawing.unwrap();
        h.app.run("select.set", json!({"items": [solidcraft_engine::Sel::Drawing { drawing, object: top }]})).unwrap();
        crate::test_support::click(&mut h, "button:drawing.dimension.from_model.planned");
        assert_eq!(dimensions(&h), 2, "the top view shows the box's length and width: {:?}", h.app.status);
        let said = tr!(h.app, "ui.drawing_ribbon.model_dimensions_added", added = "2", skipped = "1");
        assert_eq!(status(&h), Some((said, false)), "its height is left out");
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(dimensions(&h), 0, "in one undo step");

        let views = h.app.session.drawing("drawing.inspect").unwrap().views.len();
        assert!(start(&mut h.app, "drawing.view.flat_pattern"));
        assert!(status(&h).is_some_and(|(_, error)| error), "a box has no flat pattern: {:?}", h.app.status);
        assert_eq!(h.app.session.drawing("drawing.inspect").unwrap().views.len(), views, "nothing changes");
        // Scripts call the real commands: the ribbon ids stay planned and refuse.
        for id in ["drawing.view.flat_pattern", "drawing.dimension.from_model.planned"] {
            assert!(h.app.run(id, json!({})).is_err(), "{id}");
        }

        // A sheet-metal plate, as `drawing.view.flat`'s own tests make it.
        let mut h = Harness::new();
        h.app.home.open = false;
        let rule = json!({"name": "T2", "thickness": "2 mm", "k_factor": 0.5, "bend_radius": "1 mm", "gap": "0.5 mm", "active": true});
        h.app.run("sheet.manage_rules", rule).unwrap();
        h.app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("sheet.flange", json!({"sketch": "Base", "body_name": "Plate"})).unwrap();
        h.app.run("sheet.flange", json!({"edges": [[50, 0, 2]], "height": 20})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.app.run("drawing.create", json!({})).unwrap();
        h.frames(6);
        let flats = |h: &Harness| {
            let drawing = h.app.session.drawing("drawing.inspect").unwrap();
            let sheet = drawing.sheets[0].id;
            drawing.views.iter().filter(|view| matches!(view.kind, ViewKind::Flat { .. }) && view.sheet == sheet).count()
        };
        h.app.status = None;
        crate::test_support::click(&mut h, "button:drawing.view.flat_pattern");
        assert_eq!(flats(&h), 1, "a flat pattern view on the sheet shown: {:?}", h.app.status);
        assert!(status(&h).is_none_or(|(_, error)| !error), "{:?}", h.app.status);
        assert!(h.app.drawing_workspace.options.is_none(), "one sheet metal body leaves nothing to choose");
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(flats(&h), 0, "in one undo step");
    }

    /// A new drawing of a design with two sheet metal bodies, `Plate` and then `Lid`, the last with a
    /// block joined onto it where `boss`.
    fn drawing_of_two_sheets(boss: bool) -> Harness {
        use serde_json::json;
        let mut h = Harness::new();
        h.app.home.open = false;
        for (body, x) in [("Plate", 0), ("Lid", 200)] {
            h.app.run("sketch.create", json!({"plane": "XY", "name": body})).unwrap();
            h.app.run("sketch.rectangle.two_point", json!({"p0": [x, 0], "p1": [x + 100, 60]})).unwrap();
            h.app.run("sketch.finish", json!({})).unwrap();
            h.app.run("sheet.flange", json!({"type": "base", "sketch": body, "body_name": body})).unwrap();
        }
        if boss {
            h.app.run("sketch.create", json!({"plane": "XY", "name": "Block"})).unwrap();
            h.app.run("sketch.rectangle.two_point", json!({"p0": [240, 20], "p1": [260, 40]})).unwrap();
            h.app.run("sketch.finish", json!({})).unwrap();
            h.app.run("solid.extrude", json!({"sketch": "Block", "distance": 10, "operation": "join", "name": "Boss"})).unwrap();
        }
        enter(&mut h.app, true).unwrap();
        h.app.run("drawing.create", json!({})).unwrap();
        h.frames(6);
        h
    }

    /// The flat pattern views of the open drawing, each with the body it shows.
    fn flat_views(h: &Harness) -> Vec<(u64, String)> {
        use solidcraft_engine::doc::drawing::view::ViewKind;
        let drawing = h.app.session.drawing("drawing.inspect").unwrap();
        let body = |kind: &ViewKind| if let ViewKind::Flat { body, .. } = kind { Some(body.clone()) } else { None };
        drawing.views.iter().filter_map(|view| Some((view.id, body(&view.kind)?))).collect()
    }

    /// Where the last sheet metal body's flat is refused, as after a block joined onto it, Flat Pattern View
    /// shows the other one's, open in Edit View, and the status line says why (#37216).
    #[test]
    fn a_flat_pattern_view_passes_over_a_body_whose_flat_is_refused() {
        let mut h = drawing_of_two_sheets(true);
        crate::test_support::click(&mut h, "button:drawing.view.flat_pattern");
        h.frames(4);
        let [(view, body)] = &flat_views(&h)[..] else { panic!("one flat pattern view: {:?}", h.app.status) };
        assert_eq!((body.as_str(), h.app.drawing_workspace.options), ("Plate", Some(Tool::Edit(Some(*view)))));
        let status = format!("{:?}", h.app.status);
        assert!(status.contains("the flat pattern of `Lid` can't include Boss"), "{status}");
    }

    /// With several sheet metal bodies, Flat Pattern View places the last one's flat with Edit View open on
    /// it, and Edit View's Body list changes which one it shows (#37216).
    #[test]
    fn a_flat_pattern_views_body_is_chosen_in_edit_view() {
        use serde_json::json;
        let mut h = drawing_of_two_sheets(false);
        crate::test_support::click(&mut h, "button:drawing.view.flat_pattern");
        h.frames(4);
        let [(view, body)] = &flat_views(&h)[..] else { panic!("one flat pattern view: {:?}", h.app.status) };
        assert_eq!((body.as_str(), h.app.drawing_workspace.options), ("Lid", Some(Tool::Edit(Some(*view)))));
        h.step(&json!({"click": {"handle": "drawing:edit:body"}})).unwrap();
        h.frames(2);
        h.step(&json!({"widget": "Plate"})).unwrap();
        h.frames(2);
        h.step(&json!({"widget": "OK"})).unwrap();
        h.frames(2);
        assert_eq!(flat_views(&h), [(*view, "Plate".to_owned())], "{:?}", h.app.status);
        assert!(h.app.drawing_workspace.options.is_none(), "OK closes the panel");
    }

    /// A drawing's views and notes are picked, selected all, cleared and deleted with the model's
    /// own controls: click, Shift-click, Ctrl+A, Escape and Delete on the session's selection.
    #[test]
    fn drawing_objects_take_the_shared_selection_keys() {
        use serde_json::json;
        use solidcraft_engine::Sel;
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":40,"width":20,"height":3})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.app.run("drawing.create", json!({})).unwrap();
        h.app.run("drawing.view.base", json!({"sheet":"Sheet 1","scale":"1:1","position_mm":[120,150]})).unwrap();
        h.app.run("drawing.view.base", json!({"sheet":"Sheet 1","scale":"1:1","position_mm":[260,150],"view":"top"})).unwrap();
        let sheet = crate::drawing_sheet_page::active_sheet(&h.app).unwrap();
        let began = std::time::Instant::now();
        while began.elapsed() < std::time::Duration::from_secs(10) {
            h.frame();
            if crate::drawing_jobs::idle(&h.app)
                && solidcraft_engine::drawing_scene::extract(&mut h.app.session, sheet)
                    .is_ok_and(|v| v.objects.iter().filter(|o| o.kind == solidcraft_engine::geom::paper::ObjectKind::View).count() >= 2)
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        h.frames(4);
        let drawing = h.app.session.drawing("drawing.inspect").unwrap().clone();
        let [a, b] = [drawing.views[0].id, drawing.views[1].id];
        let size = drawing.sheets[0].sheet.size_mm().unwrap();
        let screen = |h: &Harness, view: u64| {
            let paper = crate::scenario::rect_of("sheet:paper").unwrap();
            let c = h.app.session.drawing("drawing.inspect").unwrap().view_centre(view).unwrap();
            [paper.left() + (c.x / size.x) as f32 * paper.width(), paper.bottom() - (c.y / size.y) as f32 * paper.height()]
        };
        let picked = |h: &Harness| -> Vec<u64> {
            h.app.session.selection.iter().filter_map(|s| if let Sel::Drawing { object, .. } = s { Some(*object) } else { None }).collect()
        };

        h.step(&json!({"click": screen(&h, a)})).unwrap();
        h.frames(2);
        assert_eq!(picked(&h), [a], "a click selects the view under it");
        h.step(&json!({"click": screen(&h, b), "shift": true})).unwrap();
        h.frames(2);
        assert_eq!(picked(&h), [a, b], "Shift-click adds, as in the model");

        h.step(&json!({"key":"Escape"})).unwrap();
        h.frames(2);
        assert!(!h.app.session.has_selection(), "Escape clears the selection");

        h.step(&json!({"key":"A", "cmd": true})).unwrap();
        h.frames(2);
        assert_eq!(picked(&h), [a, b], "Ctrl+A selects everything on the sheet");

        assert!(start(&mut h.app, "drawing.note"));
        h.frames(2);
        h.step(&json!({"key":"Escape"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.drawing_workspace.options, None, "Escape puts the tool down first");
        assert_eq!(picked(&h), [a, b], "and keeps the selection for the next press");

        let undo = h.app.session.undo.len();
        h.step(&json!({"click": screen(&h, a)})).unwrap();
        h.frames(2);
        h.step(&json!({"key":"Delete"})).unwrap();
        h.frames(4);
        let left = h.app.session.drawing("drawing.inspect").unwrap();
        assert!(left.view(a).is_none() && left.view(b).is_some(), "Delete removes only the selected view");
        assert_eq!(h.app.session.undo.len(), undo + 1, "in one undo step");
        assert!(!h.app.session.has_selection());

        h.step(&json!({"key":"Z", "cmd": true})).unwrap();
        h.frames(2);
        assert!(h.app.session.drawing("drawing.inspect").unwrap().view(a).is_some(), "Ctrl+Z brings it back");
        h.step(&json!({"key":"Y", "cmd": true})).unwrap();
        h.frames(2);
        assert!(h.app.session.drawing("drawing.inspect").unwrap().view(a).is_none(), "and Ctrl+Y deletes it again");
    }

    /// The key that starts Dimension in a sketch starts Dimension on a sheet: D, or whatever key
    /// Sketch Dimension was rebound to.
    #[test]
    fn the_sketch_dimension_key_starts_the_dimension_tool_on_a_sheet() {
        use serde_json::json;
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":40,"width":20,"height":3})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.app.run("drawing.create", json!({})).unwrap();
        h.app.run("drawing.view.base", json!({"sheet":"Sheet 1","scale":"1:1","position_mm":[120,150]})).unwrap();
        h.frames(8);
        assert!(!placing_dimension(&h.app));
        h.step(&json!({"key":"D"})).unwrap();
        h.frames(2);
        assert!(placing_dimension(&h.app), "D starts Dimension, as in a sketch");
        h.step(&json!({"key":"Escape"})).unwrap();
        h.frames(2);
        assert!(!placing_dimension(&h.app), "and Esc puts it down");

        // M is now Sketch Move's default. Explicitly replace that sketch binding.
        let bound = h.call("ui.shortcut", json!({"command": "sketch.dimension", "key": "M", "replace": true}));
        assert!(bound["error"].is_null(), "{bound}");
        h.step(&json!({"key":"D"})).unwrap();
        h.frames(2);
        assert!(!placing_dimension(&h.app), "the old key no longer starts it");
        h.step(&json!({"key":"M"})).unwrap();
        h.frames(2);
        assert!(placing_dimension(&h.app), "the key Sketch Dimension was rebound to does");
        h.step(&json!({"key":"Escape"})).unwrap();
        h.frames(2);

        // A chord too, and the chords the app keeps for itself stay its own.
        h.call("ui.shortcut", json!({"command": "sketch.dimension", "key": "Ctrl+M"}));
        h.step(&json!({"key":"M", "cmd": true})).unwrap();
        h.frames(2);
        assert!(placing_dimension(&h.app), "Ctrl+M starts it once Sketch Dimension is bound to it");
    }

    /// Delete on a view that other views are projected from asks first, in the shared Delete
    /// question, listing those views by what they are called; then it deletes it and them together,
    /// in one undo step, and one Ctrl+Z brings all of them back. Nothing shown names a view by its id.
    #[test]
    fn delete_takes_a_view_with_the_views_projected_from_it() {
        use serde_json::json;
        use solidcraft_engine::doc::ids::encode;
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":40,"width":20,"height":10})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.app.run("drawing.create", json!({})).unwrap();
        let base = h.app.run("drawing.view.base", json!({"sheet":"Sheet 1","scale":"1:1","position_mm":[150,150]})).unwrap();
        for side in ["right", "above"] {
            h.app.run("drawing.view.projected", json!({"parent": base["view"], "side": side})).unwrap();
        }
        h.frames(8);
        let views: Vec<u64> = h.app.session.drawing("drawing.inspect").unwrap().views.iter().map(|view| view.id).collect();
        assert_eq!(views.len(), 3);
        let paper = crate::scenario::rect_of("sheet:paper").unwrap();
        let at = [paper.left() + paper.width() * (150.0 / 420.0), paper.bottom() - paper.height() * (150.0 / 297.0)];
        h.step(&json!({"click": at})).unwrap();
        h.frames(3);
        let undo = h.app.session.undo.len();
        h.step(&json!({"key":"Delete"})).unwrap();
        h.settle();
        let asked = h.call("ui.confirm", json!({}));
        let listed: Vec<&str> =
            asked["result"]["pending"]["deleted"].as_array().expect("the Delete question is open").iter().filter_map(|name| name.as_str()).collect();
        assert_eq!(listed.len(), 2, "the two views projected from it are listed: {asked}");
        let mut named = listed.clone();
        named.sort_unstable();
        assert_eq!(named, ["Above Front", "Right of Front"], "by what they are called");
        assert!(views.iter().all(|view| listed.iter().all(|name| !name.contains(&encode(*view)))), "never by an id: {listed:?}");
        assert_eq!(h.app.session.drawing("drawing.inspect").unwrap().views.len(), 3, "nothing is deleted before the answer");
        // On screen they read as the browser names them.
        h.frames(2);
        for name in ["Top View", "Right View"] {
            assert!(h.widget(&format!("  • {name}")).is_some(), "the question lists {name}");
        }
        h.call("ui.confirm", json!({"accept": true}));
        h.settle();
        assert!(h.app.session.drawing("drawing.inspect").unwrap().views.is_empty(), "the view and the two projected from it are gone");
        assert_eq!(h.app.session.undo.len(), undo + 1, "in one undo step");
        assert!(h.app.menu.confirm.is_none(), "with no question left open");
        h.step(&json!({"key":"Z", "cmd": true})).unwrap();
        h.settle();
        assert_eq!(h.app.session.drawing("drawing.inspect").unwrap().views.len(), 3, "one Ctrl+Z brings all three back");
        let said = h.call("ui.messages", json!({})).to_string();
        for view in views {
            assert!(!said.contains(&encode(view)), "no message names a view by its id: {said}");
        }
    }

    #[test]
    fn the_model_chooser_lists_nested_occurrences_and_places_the_chosen_one() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("component.create", serde_json::json!({"name":"Sub"})).unwrap();
        h.app.run("component.create", serde_json::json!({"name":"Leaf"})).unwrap();
        h.app.run("solid.box", serde_json::json!({"length":40,"width":20,"height":3})).unwrap();
        h.app.run("component.activate", serde_json::json!({"component":"root"})).unwrap();
        let occurrence = |h: &Harness, name: &str| {
            let doc = &h.app.session.doc;
            let component = doc.components.iter().find(|c| c.name == name).map(|c| c.id).unwrap();
            doc.occurrences.iter().find(|o| o.component == component).map(|o| o.id).unwrap()
        };
        let (sub, leaf) = (occurrence(&h, "Sub"), occurrence(&h, "Leaf"));
        enter(&mut h.app, true).unwrap();
        h.app.run("drawing.create", serde_json::json!({})).unwrap();
        h.frames(4);
        let listed = placement::sources(&h.app.session.doc);
        assert_eq!(
            listed.iter().map(|(_, path)| path.clone()).collect::<Vec<_>>(),
            vec![None, Some(vec![sub]), Some(vec![sub, leaf])],
            "the design, the sub-assembly, then the component nested in it"
        );
        let mut tool = placement::Placement::new(&h.app).unwrap();
        let drawing = h.app.session.drawing("drawing.inspect").unwrap();
        assert!(tool.request(drawing).unwrap().get("source").is_none(), "the whole design by default");
        tool.choose_source(Some(vec![sub, leaf]));
        let mut request = tool.request(drawing).unwrap();
        assert_eq!(request["source"], serde_json::json!({"occurrences": [[sub, leaf]]}));
        request["sheet"] = serde_json::json!("Sheet 1");
        let placed = h.app.run("drawing.view.base", request).unwrap();
        let inspected = h.app.run("drawing.view.inspect", serde_json::json!({"view": placed["view"]})).unwrap();
        assert_eq!(inspected["settings"]["occurrences"]["value"], serde_json::json!([[sub, leaf]]));
    }

    /// The Base View panel listed five scales and took no other (#32932): it lists the usual
    /// reductions and enlargements, and one typed in is placed as typed.
    #[test]
    fn base_view_places_at_a_listed_reduction_or_a_typed_scale() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", serde_json::json!({"length":4000,"width":2000,"height":300})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.app.run("drawing.create", serde_json::json!({})).unwrap();
        h.frames(4);
        let mut tool = placement::Placement::new(&h.app).unwrap();
        let place = |h: &mut Harness, tool: &placement::Placement| {
            let mut request = tool.request(h.app.session.drawing("drawing.inspect").unwrap())?;
            request["sheet"] = serde_json::json!("Sheet 1");
            let placed = h.app.run("drawing.view.base", request).unwrap();
            let inspected = h.app.run("drawing.view.inspect", serde_json::json!({"view": placed["view"]})).unwrap();
            Some(inspected["settings"]["scale"]["value"].clone())
        };
        assert_eq!(place(&mut h, &tool), Some(serde_json::json!("1:1")), "full size until another is chosen");
        for listed in ["1:200", "1:50", "1:4", "5:1", "50:1"] {
            assert!(tool.choose_scale(listed), "{listed} is listed");
            assert_eq!(place(&mut h, &tool), Some(serde_json::json!(listed)));
        }
        assert!(!tool.choose_scale("3:1"), "3:1 is typed, not listed");
        for (typed, placed) in [
            ("100:1", "100:1"),
            ("1:75", "1:75"),
            (" 1 : 30 ", "1:30"),
            ("0.04", "1:25"),
            ("1/8", "1:8"),
            ("3", "3:1"),
            ("1:2,5", "1:2.5"),
            ("0,04", "1:25"),
        ] {
            tool.type_scale(typed);
            assert_eq!(place(&mut h, &tool), Some(serde_json::json!(placed)), "typed {typed:?}");
        }
        // Nothing is previewed or placed while what is typed is no scale.
        for typed in ["", "1:", "big", "0", "1:0", "-2"] {
            tool.type_scale(typed);
            assert_eq!(place(&mut h, &tool), None, "typed {typed:?}");
        }
    }

    #[test]
    fn base_view_places_projected_views_until_escape() {
        use solidcraft_engine::doc::drawing::view::{ViewKind, ViewPlace};
        use solidcraft_engine::geom::drawing_view::ProjectedSide;

        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", serde_json::json!({"length":40,"width":20,"height":3})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.app.run("drawing.create", serde_json::json!({})).unwrap();
        h.frames(6);
        h.step(&serde_json::json!({"click":{"handle":"button:drawing.view.base.planned"}})).unwrap();
        h.frames(6);
        assert!(placing_view(&h.app));
        let paper = crate::scenario::rect_of("sheet:paper").unwrap();
        let y = paper.center().y;
        let base_x = paper.left() + paper.width() * 0.35;
        let projected_x = paper.left() + paper.width() * 0.57;
        h.step(&serde_json::json!({"move":[base_x,y]})).unwrap();
        assert!(h.app.session.drawing("drawing.inspect").unwrap().views.is_empty());
        h.step(&serde_json::json!({"click":[base_x,y]})).unwrap();
        h.frames(4);
        h.step(&serde_json::json!({"click":[projected_x,y]})).unwrap();
        h.step(&serde_json::json!({"key":"Escape"})).unwrap();
        h.frames(2);

        assert!(!placing_view(&h.app));
        let drawing = h.app.session.drawing("drawing.inspect").unwrap();
        assert_eq!(drawing.views.len(), 2);
        let base = drawing.views.iter().find(|view| matches!(view.kind, ViewKind::Base { .. })).unwrap();
        let projected = drawing.views.iter().find(|view| view.kind.parent() == Some(base.id)).unwrap();
        assert!(matches!(projected.kind, ViewKind::Projected { side: ProjectedSide::Right, .. }));
        assert!(matches!(projected.place, ViewPlace::Aligned(_)));
        assert_eq!(drawing.view_centre(base.id).unwrap().y, drawing.view_centre(projected.id).unwrap().y);
    }

    /// A sheet added from the Add Sheet window documents what the sheet it follows does, so its
    /// title block shows the same design (#19009); after a sheet that documents nothing or a linked
    /// design, nothing.
    #[test]
    fn an_added_sheet_documents_what_the_sheet_it_follows_does() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", serde_json::json!({"length":40,"width":20,"height":3})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.app.run("drawing.create", serde_json::json!({})).unwrap();
        let add = |h: &mut Harness| {
            h.frames(4);
            assert!(start(&mut h.app, "drawing.sheet.add"));
            h.frames(4);
            h.step(&serde_json::json!({"click":{"handle":"dialog:ok"}})).unwrap();
            h.frames(4);
            let drawing = h.app.session.drawing("drawing.inspect").unwrap();
            (drawing.sheets.first().unwrap().documents, drawing.sheets.last().unwrap().documents, drawing.sheets.len())
        };
        let (first, added, count) = add(&mut h);
        assert_eq!(count, 2);
        assert!(first.is_some(), "a new drawing's sheet documents the design");
        assert_eq!(added, first);
        h.app.run("drawing.sheet.set", serde_json::json!({"sheet": "Sheet 2", "documents": null})).unwrap();
        let (_, added, count) = add(&mut h);
        assert_eq!((added, count), (None, 3), "after a sheet that documents nothing");
        // A sheet a file made may document a linked design, whose file can't be read yet: the sheet
        // added after it documents nothing, as a new drawing of that design does, and is still added.
        let dir = std::env::temp_dir().join(format!("solidcraft-add-sheet-linked-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = |name: &str| dir.join(name).to_string_lossy().into_owned();
        h.app.run("file.save", serde_json::json!({"path": path("plate.solidcraft")})).unwrap();
        h.app.run("file.save", serde_json::json!({"path": path("case.solidcraft")})).unwrap();
        h.app.run("drawing.close", serde_json::json!({})).unwrap();
        h.app.run("drawing.create", serde_json::json!({"source": path("plate.solidcraft")})).unwrap();
        let mut linked = (**h.app.session.drawing("test").unwrap()).clone();
        let source = linked.sources[0].id;
        std::sync::Arc::make_mut(&mut linked.sheets[0]).documents = Some(solidcraft_engine::doc::drawing::SheetComponent { source, component: 0 });
        h.app.session.doc_mut().put_drawing(std::sync::Arc::new(linked));
        let (first, added, count) = add(&mut h);
        assert!(first.is_some(), "the sheet a file made documents the linked design");
        assert_eq!((added, count), (None, 2), "after a sheet that documents a linked design");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The preview beside a view, on a diagonal, looks the way the pictorial view a click there
    /// makes looks: isometric, as `drawing.view.projected` makes it by default (#13044).
    #[test]
    fn a_diagonal_placement_previews_the_isometric_view_it_places() {
        use solidcraft_engine::doc::drawing::{
            fold::Axonometry,
            view::{Beside, ViewKind},
        };
        use solidcraft_engine::geom::Vec3Geom;

        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", serde_json::json!({"length":40,"width":20,"height":3})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.app.run("drawing.create", serde_json::json!({})).unwrap();
        let base = h.app.run("drawing.view.base", serde_json::json!({"sheet":"Sheet 1","scale":"1:1","position_mm":[150,150]})).unwrap();
        h.frames(4);
        let parent = base["view"].as_str().and_then(solidcraft_engine::doc::ids::decode).unwrap();
        let tool = placement::Placement::from_parent(&h.app, parent).unwrap();
        let offset = Vec2::new(80.0, 80.0);
        let beside = Beside::of_offset(offset).unwrap();
        assert!(matches!(beside, Beside::Diagonal(_)), "{beside:?}");
        let drawing = h.app.session.drawing("drawing.inspect").unwrap();
        let request = tool.request_at(drawing, drawing.view_centre(parent).unwrap() + offset).unwrap();

        let placed = h.app.run("drawing.view.projected", serde_json::json!({"parent": base["view"], "side": beside})).unwrap();
        let id = placed["view"].as_str().and_then(solidcraft_engine::doc::ids::decode).unwrap();
        let drawing = h.app.session.drawing("drawing.inspect").unwrap();
        assert!(matches!(drawing.view(id).unwrap().kind, ViewKind::Pictorial { axonometry: Axonometry::Isometric, .. }));
        let basis = drawing.resolve_view(id).unwrap().basis;
        let direction = basis.y.cross(basis.x);
        let near = |got: &serde_json::Value, want: [f64; 3]| {
            let got: Vec<f64> = got.as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
            got.len() == 3 && got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-9)
        };
        assert!(near(&request["view"]["direction"], [direction.x, direction.y, direction.z]), "{request}");
        assert!(near(&request["view"]["up"], [basis.y.x, basis.y.y, basis.y.z]), "{request}");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn base_view_snapshot_draws_marks_while_a_drawing_is_open() {
        let mut h = Harness::new();
        h.app.run("solid.box", serde_json::json!({"length":40,"width":20,"height":3})).unwrap();
        h.app.run("drawing.create", serde_json::json!({})).unwrap();
        let drawing = h.app.session.open_drawing;
        let marks = placement::snapshot_marks(
            h.app.session.scratch(),
            &serde_json::json!({"view":"front","scale":"1:1","position_mm":[0,0],"scene":true,"chord_mm":0.1}),
        )
        .unwrap();
        assert!(marks.iter().next().is_some());
        assert_eq!(h.app.session.open_drawing, drawing);
    }

    #[test]
    fn a_smaller_sheet_warns_about_views_without_moving_them() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", serde_json::json!({"length":40,"width":20,"height":3})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.app.run("drawing.create", serde_json::json!({})).unwrap();
        let view = h.app.run("drawing.view.base", serde_json::json!({"sheet":"Sheet 1","scale":"1:1","position_mm":[310,180]})).unwrap();
        assert!(start(&mut h.app, "drawing.sheet.set"));
        h.frames(4);
        h.step(&serde_json::json!({"click":{"handle":"drawing:settings:paper"}})).unwrap();
        h.frames(3);
        h.step(&serde_json::json!({"click":{"handle":"drawing:settings:paper:A4"}})).unwrap();
        h.frames(4);
        assert!(h.widget("Views outside the drawing area (1)").is_some());
        let inspected = h.app.run("drawing.view.inspect", serde_json::json!({"view":view["view"]})).unwrap();
        assert_eq!(inspected["place"], serde_json::json!({"at":[310.0,180.0]}));
    }

    /// The sheet settings' "Title block reads the design": a new drawing's sheet reads it, unticking
    /// stops the sheet documenting the design, ticking it again starts; a linked design greys it out.
    #[test]
    fn title_block_reads_the_design_ticks_on_and_off() {
        let mut h = Harness::new();
        // The tick sits below the sheet's scale and line ends; a taller window keeps it on screen.
        h.call("ui.resize", serde_json::json!({"width":1600,"height":1400}));
        h.app.home.open = false;
        h.app.run("solid.box", serde_json::json!({"length":40,"width":20,"height":3})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.app.run("drawing.create", serde_json::json!({})).unwrap();
        let documents = |h: &Harness| h.app.session.drawing("test").unwrap().sheets[0].documents;
        assert!(documents(&h).is_some(), "a new drawing's sheet reads the design");
        assert!(start(&mut h.app, "drawing.sheet.set"));
        h.frames(4);
        h.step(&serde_json::json!({"click":{"handle":"drawing:settings:title_reads_design"}})).unwrap();
        h.frames(3);
        assert!(documents(&h).is_none(), "{:?}", h.app.status);
        h.step(&serde_json::json!({"click":{"handle":"drawing:settings:title_reads_design"}})).unwrap();
        h.frames(3);
        assert!(documents(&h).is_some(), "{:?}", h.app.status);
        // A drawing of a linked design, whose file can't be read yet: its sheet reads nothing and the
        // tick is greyed out, so a click leaves it unticked without a refusal.
        let dir = std::env::temp_dir().join(format!("solidcraft-title-reads-linked-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("plate.solidcraft").to_string_lossy().into_owned();
        h.app.run("file.save", serde_json::json!({"path": path})).unwrap();
        h.app.run("file.save", serde_json::json!({"path": dir.join("case.solidcraft").to_string_lossy()})).unwrap();
        h.app.run("drawing.close", serde_json::json!({})).unwrap();
        h.app.run("drawing.create", serde_json::json!({"source": path})).unwrap();
        assert!(documents(&h).is_none(), "a linked design's sheet reads nothing");
        h.app.status = None;
        assert!(start(&mut h.app, "drawing.sheet.set"));
        h.frames(4);
        h.step(&serde_json::json!({"click":{"handle":"drawing:settings:title_reads_design"}})).unwrap();
        h.frames(3);
        assert!(documents(&h).is_none(), "the greyed tick stays off: {:?}", h.app.status);
        assert!(h.app.status.as_ref().is_none_or(|(_, _, error)| !error), "and the click is no refusal: {:?}", h.app.status);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn blank_sheet_starts_a_drawing_from_the_workspace() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", serde_json::json!({"length":40,"width":20,"height":3})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.frames(4);
        assert!(h.app.session.open_drawing.is_none());
        h.step(&serde_json::json!({"click":{"handle":"drawing:first:blank"}})).unwrap();
        h.frames(3);
        assert!(h.app.drawing_workspace.first_sheet.is_some());
        assert!(h.app.session.open_drawing.is_none());
        h.step(&serde_json::json!({"widget":"Create Drawing"})).unwrap();
        h.frames(4);
        let drawing = h.app.session.drawing("drawing.inspect").unwrap();
        assert_eq!(drawing.sheets.len(), 1);
        assert_eq!(active_sheet(&h.app), Some(drawing.sheets[0].id));
    }

    /// A blank sheet starts from the preferred template's first sheet, not from hard-coded ISO
    /// defaults: choosing a GOST template in preferences offers its paper, frame and title block.
    #[test]
    fn blank_sheet_defaults_follow_the_preferred_gost_template() {
        use solidcraft_engine::doc::drawing::{gost, template};
        use solidcraft_engine::geom::drawing_sheet::{Orientation, PaperSize, SheetSize};

        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.preferences.part_drawing_template = "gost-a4-part".into();
        h.app.run("solid.box", serde_json::json!({"length":40,"width":20,"height":3})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.frames(4);
        h.step(&serde_json::json!({"click":{"handle":"drawing:first:blank"}})).unwrap();
        h.frames(3);
        h.step(&serde_json::json!({"widget":"Create Drawing"})).unwrap();
        h.frames(4);
        let drawing = h.app.session.drawing("drawing.inspect").unwrap();
        let sheet = &drawing.sheets[0];
        assert_eq!(sheet.sheet.size, SheetSize::Standard(PaperSize::A4));
        assert_eq!(sheet.sheet.orientation, Orientation::Portrait);
        assert_eq!(sheet.border, Some(gost::border()));
        assert_eq!(sheet.title_block, Some(template::named_block("gost-form-1").unwrap()));
        assert_eq!(drawing.language, "ru", "a GOST built-in keeps its standard's Russian");
    }

    /// The Blank Sheet form stays bound to the template whose border and block it displays, even
    /// if the preferred template changes while the form is open.
    #[test]
    fn blank_sheet_uses_the_template_it_displayed_when_the_preference_changes() {
        use solidcraft_engine::doc::drawing::{gost, template};
        use solidcraft_engine::geom::drawing_sheet::{Orientation, PaperSize, SheetSize};

        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.preferences.part_drawing_template = "gost-a4-part".into();
        h.app.run("solid.box", serde_json::json!({"length":40,"width":20,"height":3})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.frames(4);
        h.step(&serde_json::json!({"click":{"handle":"drawing:first:blank"}})).unwrap();
        h.frames(3);
        h.app.preferences.part_drawing_template = "iso-a3-part".into();
        h.frames(2);
        h.step(&serde_json::json!({"widget":"Create Drawing"})).unwrap();
        h.frames(4);
        let drawing = h.app.session.drawing("drawing.inspect").unwrap();
        let sheet = &drawing.sheets[0];
        assert_eq!(sheet.sheet.size, SheetSize::Standard(PaperSize::A4));
        assert_eq!(sheet.sheet.orientation, Orientation::Portrait);
        assert_eq!(sheet.border, Some(gost::border()));
        assert_eq!(sheet.title_block, Some(template::named_block("gost-form-1").unwrap()));
    }

    /// A preferred ISO template keeps the existing Blank Sheet paper default: an ordinary part
    /// still starts at A3 landscape, while its ISO frame and built-in block are retained.
    #[test]
    fn blank_sheet_keeps_the_iso_paper_default_with_a_preferred_template() {
        use solidcraft_engine::doc::drawing::template;
        use solidcraft_engine::geom::drawing_sheet::{Orientation, PaperSize, SheetSize};

        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.preferences.part_drawing_template = "iso-a4-part".into();
        h.app.run("solid.box", serde_json::json!({"length":40,"width":20,"height":3})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.frames(4);
        h.step(&serde_json::json!({"click":{"handle":"drawing:first:blank"}})).unwrap();
        h.frames(3);
        h.step(&serde_json::json!({"widget":"Create Drawing"})).unwrap();
        h.frames(4);
        let drawing = h.app.session.drawing("drawing.inspect").unwrap();
        let sheet = &drawing.sheets[0];
        assert_eq!(sheet.sheet.size, SheetSize::Standard(PaperSize::A3));
        assert_eq!(sheet.sheet.orientation, Orientation::Landscape);
        assert_eq!(sheet.border, Some(solidcraft_engine::geom::drawing_sheet::DrawingBorderProfile::iso()));
        assert_eq!(sheet.title_block, Some(template::named_block("built-in").unwrap()));
    }

    /// With the app in French, the sheet the first-sheet form makes is a French drawing (#19884):
    /// its title block's built-in labels print in French, as the app shows its words.
    #[test]
    fn a_blank_sheet_made_in_french_is_a_french_drawing() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.preferences.language = "fr".into();
        h.app.run("solid.box", serde_json::json!({"length":40,"width":20,"height":3})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.frames(4);
        h.step(&serde_json::json!({"click":{"handle":"drawing:first:blank"}})).unwrap();
        h.frames(3);
        let french = solidcraft_ui_text::Locale::for_language("fr");
        h.step(&serde_json::json!({"widget": french.text("cmd.drawing_create")})).unwrap();
        h.frames(4);
        let drawing = h.app.session.drawing("drawing.inspect").unwrap();
        assert_eq!(drawing.language, "fr");
        let block = drawing.sheets[0].title_block.as_ref().unwrap();
        let title = block.cells.iter().find(|cell| cell.name == "title").and_then(|cell| cell.label.as_ref()).unwrap();
        let printed = solidcraft_engine::paper_words::resolve(&drawing.language, &title.text);
        assert_eq!((&*printed, french.text("drawing.paper.cell.title")), ("Titre", "Titre"));
    }

    #[test]
    fn gost_paper_stays_standard_when_adding_a_sheet_and_can_be_changed_to_a5() {
        use serde_json::json;
        use solidcraft_engine::geom::drawing_sheet::{PaperSize, SheetSize};

        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":40,"width":20,"height":3})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.frames(4);
        h.step(&json!({"click":{"handle":"drawing:first:blank"}})).unwrap();
        h.frames(3);
        h.step(&json!({"click":{"handle":"drawing:paper-size:extended"}})).unwrap();
        h.frames(3);
        h.step(&json!({"click":{"handle":"drawing:paper-size:A0x2"}})).unwrap();
        h.step(&json!({"widget":"Create Drawing"})).unwrap();
        h.frames(4);
        let extended = SheetSize::Standard(PaperSize::A0x2);
        assert_eq!(h.app.session.drawing("drawing.inspect").unwrap().sheets[0].sheet.size, extended);

        assert!(start(&mut h.app, "drawing.sheet.add"));
        h.frames(3);
        assert!(h.widget("A0 × 2 · 1682 × 1189 mm").is_some());
        h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
        h.frames(4);
        assert_eq!(h.app.session.drawing("drawing.inspect").unwrap().sheets[1].sheet.size, extended);

        assert!(start(&mut h.app, "drawing.sheet.set"));
        h.frames(4);
        h.step(&json!({"click":{"handle":"drawing:settings:paper"}})).unwrap();
        h.frames(3);
        h.step(&json!({"click":{"handle":"drawing:settings:paper:A5"}})).unwrap();
        h.frames(4);
        let drawing = h.app.session.drawing("drawing.inspect").unwrap();
        assert_eq!(drawing.sheets[0].sheet.size, extended);
        assert_eq!(drawing.sheets[1].sheet.size, SheetSize::Standard(PaperSize::A5));
    }

    #[test]
    fn standard_view_layout_starts_a_drawing_with_four_views() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", serde_json::json!({"length":100,"width":60,"height":12})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.frames(4);
        h.step(&serde_json::json!({"click":{"handle":"drawing:first:standard"}})).unwrap();
        h.frames(4);
        let drawing = h.app.session.drawing("drawing.inspect").unwrap();
        assert_eq!(drawing.sheets.len(), 1);
        assert_eq!(drawing.views.len(), 4);
        assert_eq!(active_sheet(&h.app), Some(drawing.sheets[0].id));
    }

    #[test]
    fn sheets_panel_lists_sheets_of_the_open_drawing() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.ui.show_browser = true;
        h.app.run("solid.box", serde_json::json!({"length":40,"width":20,"height":3})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.app.run("drawing.create", serde_json::json!({})).unwrap();
        h.app.run("drawing.sheet.add", serde_json::json!({"name":"Inspection sheet"})).unwrap();
        h.frames(4);
        assert!(h.widget("Inspection sheet").is_some());
        let layout = h.app.panel_runtime().unwrap().layout().layout();
        for panel in ["browser", "drawing-sheets"] {
            assert!(layout.instances.iter().any(|instance| instance.id.0 == panel && instance.requested_open));
        }

        h.app.run("drawing.close", serde_json::json!({})).unwrap();
        h.frames(2);
        assert!(h.widget("Inspection sheet").is_none());
    }

    /// The Sheets panel grows with its sheets up to the room the window gives it (#19998): with
    /// five sheets in a tall window every card can be clicked without scrolling.
    #[test]
    fn sheets_panel_grows_with_its_sheets_instead_of_stopping_at_two_rows() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.ui.show_browser = true;
        h.call("ui.resize", serde_json::json!({"width":1400,"height":1000}));
        h.app.run("solid.box", serde_json::json!({"length":40,"width":20,"height":3})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.app.run("drawing.create", serde_json::json!({})).unwrap();
        let mut ids = Vec::new();
        for _ in 0..4 {
            let added = h.app.run("drawing.sheet.add", serde_json::json!({})).unwrap();
            ids.push(added["sheet"].as_str().unwrap().to_string());
        }
        h.frames(6);
        assert_eq!(h.app.session.drawing("drawing.inspect").unwrap().sheets.len(), 5);
        for key in ids.iter().rev() {
            h.step(&serde_json::json!({"click":{"handle":format!("drawing:sheets:sheet:{key}")}})).unwrap();
            h.frames(3);
            let selected = active_sheet(&h.app).map(solidcraft_engine::doc::ids::encode);
            assert_eq!(selected.as_deref(), Some(key.as_str()), "the card of sheet {key} is on screen and takes the click");
        }
    }

    #[test]
    fn sheet_menu_deletes_the_sheet_it_belongs_to_after_confirmation() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", serde_json::json!({"length":40,"width":20,"height":3})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.app.run("drawing.create", serde_json::json!({})).unwrap();
        let first = active_sheet(&h.app);
        let added = h.app.run("drawing.sheet.add", serde_json::json!({})).unwrap();
        let second = added["sheet"].as_str().unwrap();
        // Adding a sheet opens it as the focused view, so the first sheet's view is focused again:
        // the menu is then on a sheet that is not the one on the canvas.
        let (drawing, sheet) = (h.app.session.open_drawing.unwrap(), first.unwrap());
        crate::sheet_views::open_in(&mut h.app, drawing, sheet, false).unwrap();
        h.frames(4);
        h.step(&serde_json::json!({"click":{"handle":format!("drawing:sheets:menu:{second}")}})).unwrap();
        h.frames(3);
        h.step(&serde_json::json!({"widget":"Delete Sheet"})).unwrap();
        h.frames(3);
        assert_eq!(active_sheet(&h.app), first);
        assert_eq!(h.app.session.drawing("drawing.inspect").unwrap().sheets.len(), 2);
        h.step(&serde_json::json!({"click":{"handle":"dialog:ok"}})).unwrap();
        h.frames(3);
        assert_eq!(active_sheet(&h.app), first);
        assert_eq!(h.app.session.drawing("drawing.inspect").unwrap().sheets.len(), 1);
    }

    #[test]
    fn browser_sheet_context_menu_targets_the_clicked_sheet_when_cards_are_hidden() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.ui.show_browser = true;
        h.app.preferences.drawing_sheets_visibility = "off".into();
        h.app.run("solid.box", serde_json::json!({"length":40,"width":20,"height":3})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.app.run("drawing.create", serde_json::json!({})).unwrap();
        let first = active_sheet(&h.app);
        let added = h.app.run("drawing.sheet.add", serde_json::json!({"name":"Detail"})).unwrap();
        let second = added["sheet"].as_str().unwrap();
        // Adding a sheet opens it as the focused view, so the first sheet's view is focused again:
        // the menu is then on a sheet that is not the one on the canvas.
        let (drawing, sheet) = (h.app.session.open_drawing.unwrap(), first.unwrap());
        crate::sheet_views::open_in(&mut h.app, drawing, sheet, false).unwrap();
        h.frames(8);
        let row = serde_json::json!({"handle":format!("drawing:browser:sheet:{second}")});
        let at = h.at(&row).unwrap();
        h.step(&serde_json::json!({"click":row,"button":"right"})).unwrap();
        h.frames(3);

        assert_eq!(active_sheet(&h.app), first);
        // The menu opens at the pointer, not in the middle of the drawing (#28755).
        let item = h.widget("Delete Sheet").expect("the sheet's menu is open");
        assert!((item[0] - at[0]).abs() < 200.0 && (item[1] - at[1]).abs() < 300.0, "menu item at {item:?}, right-click at {at:?}");
        h.step(&serde_json::json!({"widget":"Delete Sheet"})).unwrap();
        h.frames(3);
        h.step(&serde_json::json!({"click":{"handle":"dialog:ok"}})).unwrap();
        h.frames(3);

        assert_eq!(active_sheet(&h.app), first);
        assert_eq!(h.app.session.drawing("drawing.inspect").unwrap().sheets.len(), 1);
    }

    /// The browser's rows of what is on a sheet take the clicks the design's browser rows take: a
    /// click selects the object (Shift adds), and a right-click opens the sheet's menu on it.
    #[test]
    fn browser_rows_select_their_objects_and_open_the_sheets_menu() {
        use serde_json::json;
        use solidcraft_engine::{Sel, doc::ids::encode};
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.ui.show_browser = true;
        h.app.run("solid.box", json!({"length":40,"width":20,"height":3})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.app.run("drawing.create", json!({})).unwrap();
        let view = h.app.run("drawing.view.base", json!({"sheet":"Sheet 1","scale":"1:1","position_mm":[150,150],"view":"top"})).unwrap();
        h.app.run("drawing.dimension.add", json!({"view": view["view"], "kind": {"length": {"edge": [20, 0, 3]}}})).unwrap();
        h.app.run("drawing.note.add", json!({"anchor": {"sheet": "Sheet 1"}, "at": [250, 220], "content": "DEBURR"})).unwrap();
        h.frames(8);
        let drawing = h.app.session.drawing("drawing.inspect").unwrap().clone();
        let sheet = encode(drawing.sheets[0].id);
        let (view, dimension, note) = (drawing.views[0].id, drawing.dimensions[0].id, drawing.notes[0].id);
        let handle = |kind: &str, object: u64| format!("drawing:browser:sheet:{sheet}:{kind}:{}", encode(object));
        let picked = |h: &Harness| -> Vec<u64> {
            h.app.session.selection.iter().filter_map(|s| if let Sel::Drawing { object, .. } = s { Some(*object) } else { None }).collect()
        };

        h.step(&json!({"click": {"handle": handle("dimension", dimension)}})).unwrap();
        h.frames(3);
        assert_eq!(picked(&h), [dimension], "a click on the row selects the dimension");
        h.step(&json!({"click": {"handle": handle("view", view)}, "shift": true})).unwrap();
        h.frames(3);
        assert_eq!(picked(&h), [dimension, view], "Shift-click adds, as in the model");

        // A right-click on a row outside the selection selects it, and the menu is about it.
        h.step(&json!({"click": {"handle": handle("note", note)}, "button": "right"})).unwrap();
        h.frames(3);
        assert_eq!(picked(&h), [note]);
        let menu = crate::context_menu::describe(&h.app);
        let rows: Vec<&str> = menu["items"].as_array().unwrap().iter().filter_map(|item| item["label"].as_str()).collect();
        assert_eq!(&rows[..2], ["Edit Note", "Delete"], "{rows:?}");
        crate::context_menu::pick(&mut h.app, "Edit Note").unwrap();
        h.frames(3);
        assert!(!crate::dim_view::editing() && inspector_visible(&h.app), "from the browser, Edit opens the note's options");
        close_panel(&mut h.app);
        h.step(&json!({"click": {"handle": handle("note", note)}, "button": "right"})).unwrap();
        h.frames(3);
        crate::context_menu::pick(&mut h.app, "Delete").unwrap();
        h.frames(4);
        assert!(h.app.session.drawing("drawing.inspect").unwrap().notes.by_id(note).is_none(), "the menu's Delete deletes it");
    }

    #[test]
    fn sheet_chooser_switches_canvas_and_falls_back_after_delete() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.ui.show_browser = true;
        h.app.run("solid.box", serde_json::json!({"length":40,"width":20,"height":3})).unwrap();
        enter(&mut h.app, true).unwrap();
        let first = h.app.run("drawing.create", serde_json::json!({})).unwrap()["sheets"][0]["id"].as_str().unwrap().to_string();
        h.frames(4);
        assert!(crate::scenario::handle_at(&format!("drawing:sheets:sheet:{first}")).is_none());

        let second = h.app.run("drawing.sheet.add", serde_json::json!({"name":"Inspection sheet"})).unwrap()["sheet"].as_str().unwrap().to_string();
        h.frames(4);
        let revision = h.app.session.revision;
        let undo = h.app.session.undo.len();
        h.step(&serde_json::json!({"click":{"handle":format!("drawing:sheets:sheet:{second}")}})).unwrap();
        h.frames(3);
        assert_eq!(crate::drawing_sheet_page::inspect(&h.app)["sheet"], second);
        assert_eq!((h.app.session.revision, h.app.session.undo.len()), (revision, undo));

        h.app.run("drawing.sheet.delete", serde_json::json!({"sheet":second})).unwrap();
        h.frames(3);
        assert_eq!(crate::drawing_sheet_page::inspect(&h.app)["sheet"], first);
        assert!(!sheets_visible(&h.app));

        h.app.run("drawing.sheet.add", serde_json::json!({"name":"Replacement sheet"})).unwrap();
        h.frames(4);
        assert!(h.widget("Replacement sheet").is_some());
    }

    #[test]
    fn workspace_and_options_leave_source_and_camera_unchanged() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", serde_json::json!({"length":40,"width":20,"height":3})).unwrap();
        h.app.ui.tab = "SURFACE".into();
        h.app.ui.show_timeline = true;
        h.app.preferences.history_in_browser = false;
        h.frames(4);
        assert!(crate::scenario::rect_of("history:card").is_some());
        let doc = h.app.session.doc.clone();
        let revision = h.app.session.revision;
        let undo = h.app.session.undo.len();
        let cam = h.app.cam;
        enter(&mut h.app, true).unwrap();
        assert!(start(&mut h.app, "drawing.view.base.planned"));
        h.frames(2);
        assert!(h.widget("Place standard views").is_some());
        assert!(h.widget("Finish").is_some());
        assert!(crate::scenario::rect_of("history:card").is_none());
        assert!(h.app.ui.show_timeline);
        assert_eq!(h.app.session.undo.len(), undo);
        assert_eq!(h.app.session.revision, revision);
        assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc));
        assert_eq!(h.app.cam, cam);
        enter(&mut h.app, false).unwrap();
        assert_eq!(h.app.ui.tab, "SURFACE");
        h.frames(4);
        assert!(crate::scenario::rect_of("history:card").is_some());
    }

    #[test]
    fn sheet_docking_and_settings_only_change_ui_preferences() {
        for layout in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
            let mut h = Harness::new();
            h.app.preferences.drawing_sheets_visibility = "legacy".into();
            h.app.home.open = false;
            h.app.ui.show_browser = true;
            h.app.ui.layout = layout;
            h.call("ui.resize", serde_json::json!({"width":1400,"height":1000}));
            h.app.run("solid.box", serde_json::json!({"length":40,"width":20,"height":3})).unwrap();
            enter(&mut h.app, true).unwrap();
            h.app.run("drawing.create", serde_json::json!({})).unwrap();
            let revision = h.app.session.revision;
            let doc = h.app.session.doc.clone();
            let cam = h.app.cam;
            h.frames(4);
            let strip = crate::scenario::rect_of("drawing:sheets").unwrap();
            let browser = crate::scenario::rect_of("browser:card").unwrap();
            assert!(strip.width() < 340.0 && strip.height() < 50.0, "single sheet strip should hug its contents: {strip:?}");
            assert!(strip.left() >= browser.right(), "sheet strip belongs beside Browser");
            for (destination, at) in [
                ("bottom", pos2(700.0, 980.0)),
                ("under_browser", pos2(browser.center().x, browser.bottom() + 80.0)),
                ("top", pos2(700.0, strip.center().y)),
            ] {
                let grip = crate::scenario::handle_at("drawing:sheets:grip").unwrap();
                h.app.synthetic.push(egui::Event::PointerMoved(grip));
                h.frame();
                h.app.synthetic.push(egui::Event::PointerButton {
                    pos: grip,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                });
                h.frame();
                h.app.synthetic.push(egui::Event::PointerMoved(at));
                h.frames(2);
                assert!(crate::scenario::rect_of("drawing:sheets:dock_preview").is_some(), "{layout:?} {destination}: highlighted docking preview");
                h.app.synthetic.push(egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                });
                h.frames(4);
                assert_eq!(h.app.preferences.drawing_sheet_dock, destination);
            }
            h.step(&serde_json::json!({"click":{"handle":"drawing:sheets:settings"}})).unwrap();
            h.frames(3);
            for (side, label) in [("left", "Dock left"), ("right", "Dock right")] {
                h.step(&serde_json::json!({"widget":label})).unwrap();
                h.frames(3);
                assert_eq!(h.app.preferences.drawing_panel_side, side);
                let panel = crate::scenario::rect_of("drawing:settings").unwrap();
                assert_eq!(panel.center().x < 700.0, side == "left", "{layout:?} {side}: {panel:?}");
                let rail = crate::scenario::handle_at("drawing:settings:resize").unwrap();
                h.call(
                    "ui.drag",
                    serde_json::json!({"x0":rail.x,"y0":rail.y,"x1":rail.x + if side == "left" {50.0} else {-50.0},"y1":rail.y,"steps":6}),
                );
                h.frames(3);
                assert!(app_width(&h) > panel.width() + 20.0, "{layout:?} {side}: properties resize");
            }
            assert_eq!(h.app.session.revision, revision);
            assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc));
            assert_eq!(h.app.cam, cam);
        }
        assert!(!can_open_options("drawing.view.auxiliary.planned"));
    }

    /// Both title block menus, Sheet Settings' and Add Sheet's, offer every built-in block to any sheet: the
    /// older 180 x 49 mm one too, on a sheet that has another (#22084).
    #[test]
    fn both_title_block_menus_offer_every_built_in_block() {
        use serde_json::json;
        use solidcraft_engine::paper_words::{BuiltInBlock, built_in_block};
        let mut h = Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width": 1400, "height": 1600}));
        h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 3})).unwrap();
        crate::workspace::enter(&mut h.app, "drawing").unwrap();
        h.app.run("drawing.create", json!({})).unwrap();
        h.frames(4);
        let block = |h: &Harness, sheet: usize| {
            let drawing = h.app.session.drawing("test").unwrap();
            built_in_block(drawing.sheets[sheet].title_block.as_ref().expect("it has a title block"))
        };
        let border = |h: &Harness, sheet: usize| h.app.session.drawing("test").unwrap().sheets[sheet].border.expect("it has a border");
        // Only GOST forms bring their standard's border. ISO forms stay border-neutral so an
        // existing ISO frame keeps its custom margins and filing flag.
        let wants_gost_border = |block: BuiltInBlock| {
            matches!(block, BuiltInBlock::GostForm1 | BuiltInBlock::GostForm1Assembly | BuiltInBlock::GostForm2 | BuiltInBlock::GostForm2a)
        };
        // The list beside its label, by the block it shows now: the sheet's row in the browser and the panel's
        // heading say Title block too.
        let pick = |h: &mut Harness, now: &str, row: &str| {
            h.step(&json!({"widget": now, "near": tr!("ui.drawing_panel.title_block")})).unwrap_or_else(|why| panic!("{now}: {why}"));
            h.frames(3);
            h.step(&json!({"click": {"handle": format!("dialog:list:{row}")}})).unwrap_or_else(|why| panic!("{row}: {why:?}"));
            h.frames(3);
        };
        let named = [
            (BuiltInBlock::Compact, tr!("ui.drawing_panel.block_180x49")),
            (BuiltInBlock::Iso7200, tr!("ui.drawing_panel.iso_7200")),
            (BuiltInBlock::Standard, tr!("ui.drawing_panel.built_in")),
            (BuiltInBlock::GostForm1, tr!("ui.drawing_panel.gost_form_1")),
            (BuiltInBlock::GostForm1Assembly, tr!("ui.drawing_panel.gost_form_1_assembly")),
            (BuiltInBlock::GostForm2, tr!("ui.drawing_panel.gost_form_2")),
            (BuiltInBlock::GostForm2a, tr!("ui.drawing_panel.gost_form_2a")),
        ];
        toggle_sheet_settings(&mut h.app);
        h.frames(3);
        assert_eq!(block(&h, 0), Some(BuiltInBlock::Standard));
        // Round twice: each is offered whichever the sheet has.
        let mut now = tr!("ui.drawing_panel.built_in");
        let mut current_border = solidcraft_engine::geom::drawing_sheet::DrawingBorderProfile::iso();
        for (at, (wanted, row)) in named.iter().chain(&named).enumerate() {
            let undo = h.app.session.undo.len();
            pick(&mut h, now, row);
            now = row;
            assert_eq!((block(&h, 0), h.app.session.undo.len()), (Some(*wanted), undo + 1), "{at}: {row}");
            if wants_gost_border(*wanted) {
                current_border = solidcraft_engine::doc::drawing::gost::border();
            }
            assert_eq!(border(&h, 0), current_border, "{at}: {row} leaves the border as its standard requires");
        }
        toggle_sheet_settings(&mut h.app);
        h.frames(3);
        for (count, (index, wanted)) in [
            (3, BuiltInBlock::Compact),
            (2, BuiltInBlock::Iso7200),
            (1, BuiltInBlock::Standard),
            (4, BuiltInBlock::GostForm1),
            (5, BuiltInBlock::GostForm1Assembly),
            (6, BuiltInBlock::GostForm2),
            (7, BuiltInBlock::GostForm2a),
        ]
        .into_iter()
        .enumerate()
        {
            let before: Vec<u64> = h.app.session.drawing("test").unwrap().sheets.iter().map(|sheet| sheet.id).collect();
            open_add_sheet(&mut h.app);
            h.frames(3);
            // It starts at the block of the sheet it follows.
            pick(&mut h, now, &format!("drawing_add_sheet_block_{index}"));
            h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
            h.frames(4);
            assert_eq!(h.app.session.drawing("test").unwrap().sheets.len(), count + 2, "{wanted:?}: the sheet is added");
            let added = h.app.session.drawing("test").unwrap().sheets.iter().position(|sheet| !before.contains(&sheet.id)).unwrap();
            assert_eq!(block(&h, added), Some(wanted));
            if wants_gost_border(wanted) {
                current_border = solidcraft_engine::doc::drawing::gost::border();
            }
            assert_eq!(border(&h, added), current_border, "{wanted:?}: its standard's border or the inherited one");
            // The next dialog shows what it would inherit: Form 2a after a first-sheet GOST form.
            let inherited = h.app.session.drawing("test").unwrap().sheets[added].clone();
            let shown = solidcraft_engine::doc::drawing::gost::following_block(&inherited).or(inherited.title_block.clone()).unwrap();
            let shown = built_in_block(&shown).expect("the inherited block is one of the named built-ins");
            now = named.iter().find(|(known, _)| *known == shown).expect("named above").1;
        }
    }

    /// Update Drawing, Check Drawing and Revision Table run their commands on the open drawing
    /// (#18985). Revision Table adds a revision table to the open sheet in one undo step; Check
    /// Drawing changes nothing and says what it found on the status line.
    #[test]
    fn the_review_and_table_buttons_run_their_commands() {
        use serde_json::json;
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":40,"width":20,"height":3})).unwrap();
        crate::workspace::enter(&mut h.app, "drawing").unwrap();
        let buttons = ["drawing.update.planned", "drawing.check.planned", "drawing.revision_table"];
        for id in buttons {
            assert!(can_open_options(id), "{id}");
            assert!(start(&mut h.app, id), "{id}");
            let status = h.app.status.clone().map(|(text, _, error)| (text, error));
            assert_eq!(status, Some((h.app.tr("ui.drawing_ribbon.open_drawing_first").to_string(), true)), "{id} with no drawing");
        }
        h.app.run("drawing.create", json!({})).unwrap();
        h.app.run("drawing.view.base", json!({"sheet":"Sheet 1","scale":"1:1","position_mm":[150,150]})).unwrap();
        h.frames(3);
        let drawing = |h: &Harness| h.app.session.drawing("test").unwrap().clone();
        let tables = |h: &Harness| drawing(h).tables.iter().filter(|t| t.kind == solidcraft_engine::doc::drawing::table::Kind::Revision).count();

        h.app.ui.tab = "DRAWING PARTS".into();
        h.frames(2);
        h.app.preferences.revision_drawn_last = "R. Brown".into();
        crate::test_support::click(&mut h, "button:drawing.revision_table");
        assert_eq!(tables(&h), 1, "a revision table on the open sheet");
        let sheet = drawing(&h).sheets[0].id;
        assert!(drawing(&h).tables.iter().all(|t| t.sheet == sheet));
        // Its first row comes with it: revision 1, First Issue, dated today, Drawn the last name given.
        let rows = |h: &Harness| drawing(h).revisions.rows().to_vec();
        let first = rows(&h);
        let texts: Vec<_> =
            ["revision", "description", "designer", "date"].iter().map(|k| first[0].field(k).unwrap_or_default().to_string()).collect();
        assert_eq!(first.len(), 1);
        assert_eq!(texts, ["1", crate::tr!(h.app, "revision.first_issue"), "R. Brown", &crate::revision_dialog::today_text(&h.app)]);
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!((tables(&h), rows(&h).len()), (0, 0), "in one undo step");
        // A drawing that has its revisions keeps them as they are.
        h.app.run("drawing.revision.add", json!({"set": {"description": "Made earlier"}})).unwrap();
        crate::test_support::click(&mut h, "button:drawing.revision_table");
        assert_eq!(rows(&h).iter().map(|r| r.field("description").unwrap_or_default().to_string()).collect::<Vec<_>>(), ["Made earlier"]);
        h.app.run("edit.undo", json!({})).unwrap();
        h.app.run("edit.undo", json!({})).unwrap();

        h.app.ui.tab = "DRAWING REVIEW".into();
        h.frames(2);
        let before = drawing(&h);
        crate::test_support::click(&mut h, "button:drawing.check.planned");
        let found = h.app.run("drawing.check", json!({})).unwrap()["findings"].as_array().map_or(0, Vec::len);
        let said = match found {
            0 => h.app.tr("ui.drawing_ribbon.check_clean").to_string(),
            n => h.app.tr("ui.drawing_ribbon.check_found").replace("{count}", &n.to_string()),
        };
        assert_eq!(h.app.status.as_ref().map(|(text, _, error)| (text.as_str(), *error)), Some((said.as_str(), false)));
        assert_eq!(drawing(&h), before, "Check Drawing changes nothing");
        h.app.status = None;
        crate::test_support::click(&mut h, "button:drawing.update.planned");
        assert!(h.app.status.as_ref().is_none_or(|(_, _, error)| !error), "Update Drawing runs: {:?}", h.app.status);
        for id in buttons {
            let spec = solidcraft_engine::find_command(id).unwrap();
            assert!(!crate::toolbar::coming_soon(&h.app, spec), "{id} is drawn as a working tool, not faded");
        }
        // Scripts call the real commands: the ribbon ids stay planned and refuse.
        for id in buttons {
            assert!(h.app.run(id, json!({})).is_err(), "{id}");
        }
    }

    /// The Check Drawing button checks beside the window (#33686): the click answers nothing yet
    /// and the check is an operations row, its answer said once it is in. A drawing changed
    /// meanwhile is checked again; closing it, or the row's X, drops the check.
    #[test]
    fn check_drawing_runs_beside_the_window() {
        use serde_json::json;
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":40,"width":20,"height":3})).unwrap();
        crate::workspace::enter(&mut h.app, "drawing").unwrap();
        h.app.run("drawing.create", json!({})).unwrap();
        let view = json!({"sheet":"Sheet 1","scale":"1:1","position_mm":[150,150]});
        h.app.run("drawing.view.base", view.clone()).unwrap();
        h.frames(3);
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        let label = crate::agent_label::name("drawing.check");
        let running = |h: &Harness| crate::operations::current(&h.app).into_iter().filter(|r| r.label == label).collect::<Vec<_>>();
        let settle = |h: &mut Harness| {
            for _ in 0..10_000 {
                h.frames(1);
                if running(h).is_empty() {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            panic!("the check never finished");
        };
        let said = |h: &Harness| h.app.status.as_ref().map(|(text, _, _)| text.clone());
        // What a check of the drawing as it is now says.
        let expected = |h: &mut Harness| {
            let found = h.app.run("drawing.check", json!({})).unwrap()["findings"].as_array().map_or(0, Vec::len);
            assert!(found > 0, "the title block has empty fields");
            tr!(h.app, "ui.drawing_ribbon.check_found", count = &found.to_string())
        };
        let click = |h: &mut Harness| {
            h.app.status = None;
            assert!(start(&mut h.app, "drawing.check.planned"));
        };

        click(&mut h);
        assert_eq!(said(&h), None, "nothing is checked on the window's thread");
        let row = running(&h);
        assert!(row.len() == 1 && row[0].cancellable(), "{row:?}");
        assert!(start(&mut h.app, "drawing.check.planned"));
        assert_eq!(running(&h)[0].key, row[0].key, "asked again of the same drawing: the one running is kept");
        settle(&mut h);
        let first = expected(&mut h);
        assert_eq!(said(&h), Some(first.clone()));

        // A view added while it checks: the answer is of the drawing with that view.
        click(&mut h);
        h.app.run("drawing.view.base", view).unwrap();
        settle(&mut h);
        let second = expected(&mut h);
        assert_ne!(first, second, "the views overlap");
        assert_eq!(said(&h).as_ref(), Some(&second));

        // The row's X drops it.
        click(&mut h);
        let key = running(&h)[0].key.clone();
        h.call("ui.operations", json!({"cancel": key}));
        settle(&mut h);
        assert_ne!(said(&h).as_ref(), Some(&second), "a cancelled check gives no answer");

        // So does leaving the drawing.
        click(&mut h);
        h.app.run("drawing.close", json!({})).unwrap();
        settle(&mut h);
        assert_eq!(said(&h), None, "nor does one whose drawing closed");
    }

    /// On the sheet page a check is a row drawn in the view, whose X drops it. A dropped check's
    /// worker runs on, so the next one is queued, its row shown, until that worker answers.
    #[test]
    fn a_drawing_check_has_its_row_on_the_sheet_and_waits_for_a_dropped_one() {
        use serde_json::json;
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":40,"width":20,"height":3})).unwrap();
        crate::workspace::enter(&mut h.app, "drawing").unwrap();
        h.app.run("drawing.create", json!({})).unwrap();
        h.app.run("drawing.view.base", json!({"sheet":"Sheet 1","scale":"1:1","position_mm":[150,150]})).unwrap();
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        h.frames(3);
        let row = |h: &Harness| {
            let label = crate::agent_label::name("drawing.check");
            crate::operations::current(&h.app).into_iter().find(|r| r.label == label)
        };
        let drawn = |key: &str| crate::scenario::rect_of(&format!("operations:row:{key}")).is_some();

        let worker = crate::drawing_check_job::held(&mut h.app);
        h.frames(2);
        let first = row(&h).unwrap().key;
        assert!(drawn(&first), "the row is drawn on the sheet");
        crate::test_support::click(&mut h, &format!("operations:cancel:{first}"));
        assert!(row(&h).is_none(), "its X drops it");

        h.app.status = None;
        assert!(start(&mut h.app, "drawing.check.planned"));
        h.frames(3);
        let waiting = row(&h).unwrap();
        assert!(waiting.queued && drawn(&waiting.key), "queued behind the dropped worker: {waiting:?}");
        assert!(h.app.status.is_none(), "nothing is checked meanwhile");

        drop(worker);
        for _ in 0..10_000 {
            h.frames(1);
            if row(&h).is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let said = h.app.status.as_ref().map(|(text, _, _)| text.clone()).unwrap_or_default();
        assert!(said.starts_with("Check Drawing found"), "{said}");
    }

    fn app_width(h: &Harness) -> f32 {
        h.app.preferences.drawing_panel_width
    }

    #[test]
    fn crowded_sheet_strip_moves_beneath_browser_without_changing_its_dock_preference() {
        for layout in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
            let mut h = Harness::new();
            h.app.preferences.drawing_sheets_visibility = "legacy".into();
            h.app.home.open = false;
            h.app.ui.show_browser = true;
            h.app.ui.layout = layout;
            h.call("ui.resize", serde_json::json!({"width":960,"height":600}));
            h.app.preferences.drawing_panel_width = 560.0;
            h.app.run("solid.box", serde_json::json!({"length":40,"width":20,"height":3})).unwrap();
            enter(&mut h.app, true).unwrap();
            h.app.run("drawing.create", serde_json::json!({})).unwrap();
            h.app.drawing_workspace.settings_open = true;
            h.frames(4);
            let browser = crate::scenario::rect_of("browser:card").unwrap();
            let strip = crate::scenario::rect_of("drawing:sheets").unwrap();
            assert!(strip.top() >= browser.bottom(), "{layout:?}: crowded sheet strip must not cover Browser: {strip:?} {browser:?}");
            assert_eq!(h.app.preferences.drawing_sheet_dock, "top");
            h.step(&serde_json::json!({"click":{"handle":"drawing:settings:close"}})).unwrap();
            h.frames(4);
            let browser = crate::scenario::rect_of("browser:card").unwrap();
            let strip = crate::scenario::rect_of("drawing:sheets").unwrap();
            assert!(
                strip.left() >= browser.right() && strip.height() < 50.0,
                "{layout:?}: preferred horizontal strip returns when room is available"
            );
            assert_eq!(h.app.preferences.drawing_sheet_dock, "top");
        }
    }

    /// The drawing settings panel's Tangent edges row shows the drawing's choice, and Show sets it for
    /// every view that doesn't choose, as one undo step.
    #[test]
    fn the_settings_panel_sets_the_drawings_tangent_edges() {
        use serde_json::json;
        use solidcraft_engine::doc::drawing_view::TangentEdges;
        let mut h = Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width": 1280, "height": 1600}));
        h.app.run("solid.box", json!({"length": 60, "width": 35, "height": 12})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.app.run("drawing.create", json!({})).unwrap();
        h.app.drawing_workspace.settings_open = true;
        h.frames(4);
        let edges = |h: &Harness| h.app.session.drawing("test").map(|d| d.tangent_edges).ok().flatten();
        assert_eq!(edges(&h), None, "a new drawing from a built-in hasn't chosen");
        let steps = h.app.session.undo.len();
        h.step(&json!({"click": {"handle": "drawing:settings:tangent:show"}})).unwrap();
        h.frames(2);
        assert_eq!(edges(&h), Some(TangentEdges::Show));
        assert_eq!(h.app.session.undo.len(), steps + 1);
        h.step(&json!({"click": {"handle": "drawing:settings:tangent:hide"}})).unwrap();
        h.frames(2);
        assert_eq!(edges(&h), Some(TangentEdges::Hide));
    }

    /// The notes "From the parent view" and "Overridden" are plain text: their panels write no
    /// character that only a face loaded on demand has (#40335).
    #[test]
    fn the_panels_notes_need_no_face_that_is_loaded_on_demand() {
        use serde_json::json;
        use solidcraft_engine::doc::ids;
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width": 1280, "height": 1600}));
        drawing_with_a_view(&mut h).unwrap();
        let view = ids::encode(h.app.session.drawing("test").unwrap().views[0].id);
        // Only a list the parent has of its own is said to be the parent's, not the drawing's default.
        h.app.run("drawing.view.edit", json!({"view": view, "set": {"shows": "design", "hide_bodies": []}})).unwrap();
        let made = h.app.run("drawing.view.projected", json!({"parent": view, "side": "above"})).unwrap();
        let kind = json!({"length": {"edge": [20, 0, 3]}});
        h.app.run("drawing.dimension.add", json!({"view": view, "kind": kind, "override_text": "SEE NOTE"})).unwrap();
        let dimension = h.app.session.drawing("test").unwrap().dimensions[0].id;
        h.settle();
        edit_object(&mut h.app, "view", ids::decode(made["view"].as_str().unwrap()).unwrap());
        h.frames(4);

        let screen = egui::RawInput { screen_rect: Some(h.ctx.content_rect()), focused: true, ..Default::default() };
        let written = |output: egui::FullOutput| -> Vec<String> {
            let texts = crate::test_support::text_shapes(&output).map(|text| text.galley.text().to_owned()).collect();
            let mut output = output;
            output.textures_delta.clear();
            texts
        };
        let edit_view = written(h.ctx.run_ui(screen.clone(), |ui| {
            h.app.logic(ui.ctx());
            h.app.ui(ui);
        }));
        let dimensions = written(h.ctx.run_ui(screen, |ui| panels::tool_body(&h.app, ui, Tool::Dimension(Some(dimension)))));
        for (panel, note) in [(edit_view, "From the parent view"), (dimensions, "SEE NOTE · Overridden")] {
            assert!(panel.iter().any(|text| text == note), "the panel says {note}: {panel:?}");
            let missing = crate::fonts::missing_from_bundled_faces(&panel.concat());
            assert!(missing.is_empty(), "beside {note}: {missing:?} in {panel:?}");
        }
    }

    /// A drawing in `units` with one length dimension of `tolerance`, its options panel open: its id.
    fn toleranced_dimension_open(h: &mut Harness, units: &str, tolerance: serde_json::Value) -> u64 {
        use serde_json::json;
        use solidcraft_engine::doc::ids;
        h.call("ui.resize", json!({"width": 1280, "height": 1600}));
        drawing_with_a_view(h).unwrap();
        h.app.run("drawing.set", json!({"units": units})).unwrap();
        let view = ids::encode(h.app.session.drawing("test").unwrap().views[0].id);
        let kind = json!({"length": {"edge": [20, 0, 3]}});
        h.app.run("drawing.dimension.add", json!({"view": view, "kind": kind, "tolerance": tolerance})).unwrap();
        let id = h.app.session.drawing("test").unwrap().dimensions[0].id;
        h.app.drawing_workspace.options = Some(Tool::Dimension(Some(id)));
        h.frames(4);
        id
    }

    #[test]
    fn dimension_card_finishes_without_changing_the_selected_dimension() {
        let mut h = Harness::new();
        h.call("ui.prefs", serde_json::json!({"drawing_dimension_card": true}));
        let object = toleranced_dimension_open(&mut h, "mm", serde_json::json!({"plus": 0.1, "minus": 0.2}));
        assert!(docked(&h.app));
        let drawing = h.app.session.open_drawing.unwrap();
        h.app.session.selection = vec![solidcraft_engine::Sel::Drawing { drawing, object }];
        let doc = h.app.session.doc.clone();
        assert!(start(&mut h.app, "drawing.dimension"));
        h.frames(4);
        assert!(!docked(&h.app));
        crate::test_support::click(&mut h, "drawing:dimension:prefer_hidden");
        assert!(h.app.drawing_workspace.prefer_hidden_dimension);
        let card = crate::scenario::rect_of("dialog:card").unwrap();
        let finish = crate::scenario::handle_at("dialog:cancel").unwrap();
        assert!(card.contains(finish) && finish.x > card.center().x);
        crate::test_support::click(&mut h, "dialog:cancel");
        assert!(!placing_dimension(&h.app));
        assert!(!h.app.drawing_workspace.prefer_hidden_dimension);
        assert_eq!(selected_objects(&h.app), [object]);
        assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc));
    }

    /// Picking Basic on a dimension that has a tolerance clears the tolerance with it, in one undo
    /// step, and that one undo brings both back.
    #[test]
    fn the_dimension_panels_basic_role_clears_the_tolerance_in_one_step() {
        use serde_json::json;
        use solidcraft_engine::doc::drawing::dimension::{DimensionRole, DimensionTolerance};
        let mut h = Harness::new();
        let id = toleranced_dimension_open(&mut h, "mm", json!({"plus": 0.1, "minus": 0.2}));
        let now = |h: &Harness| {
            let dimension = h.app.session.drawing("test").unwrap().dimension(id).unwrap();
            (dimension.role, dimension.tolerance.clone())
        };
        let before = (DimensionRole::Normal, Some(DimensionTolerance::PlusMinus { plus: 0.1, minus: 0.2 }));
        assert_eq!(now(&h), before);
        let steps = h.app.session.undo.len();
        h.step(&json!({"widget": "Normal", "near": "Role"})).unwrap();
        h.frames(2);
        h.step(&json!({"widget": "Basic"})).unwrap();
        h.frames(2);
        assert_eq!(now(&h), before, "nothing changes before OK");
        h.step(&json!({"widget": "OK"})).unwrap();
        h.frames(2);
        assert_eq!(now(&h), (DimensionRole::Exact, None));
        assert_eq!(h.app.session.undo.len(), steps + 1);
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(now(&h), before);
    }

    /// Picks `option` in the drop-down of row `row`.
    fn pick(h: &mut Harness, row: &str, option: &str) {
        h.step(&serde_json::json!({"click": {"handle": format!("dialog:{row}")}})).unwrap();
        h.frames(3);
        h.step(&serde_json::json!({"click": {"handle": format!("dialog:{row}:{option}")}})).unwrap();
        h.frames(3);
    }

    /// The settings panel's Second unit, Decimals and Place rows (#22084) each set the drawing's second
    /// unit in one undo step. A unit only a command gives, centimetres, is listed while the drawing has it,
    /// so it reads as itself and None takes it away.
    #[test]
    fn the_settings_panel_sets_the_second_unit() {
        use serde_json::json;
        use solidcraft_engine::doc::display_units::{AlternatePlacement, AlternateUnit};
        let mut h = Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width": 1280, "height": 1600}));
        drawing_with_a_view(&mut h).unwrap();
        h.app.drawing_workspace.settings_open = true;
        h.frames(4);
        let now = |h: &Harness| h.app.session.drawing("test").unwrap().alternate_unit.clone();
        let unit = |unit: &str, decimals, place| Some(AlternateUnit { unit: unit.into(), decimals, place });
        assert_eq!(now(&h), None);
        let steps = h.app.session.undo.len();
        pick(&mut h, "Second unit", "in");
        assert_eq!(now(&h), unit("in", 3, AlternatePlacement::Brackets));
        pick(&mut h, "Decimals", "2");
        assert_eq!(now(&h), unit("in", 2, AlternatePlacement::Brackets));
        h.step(&json!({"widget": "Below"})).unwrap();
        h.frames(3);
        assert_eq!(now(&h), unit("in", 2, AlternatePlacement::Below));
        pick(&mut h, "Second unit", "mm");
        assert_eq!(now(&h), unit("mm", 1, AlternatePlacement::Below), "the place stays, the decimals start again");
        assert_eq!(h.app.session.undo.len(), steps + 4);

        h.app.run("drawing.set", json!({"alternate_unit": {"unit": "cm", "decimals": 1, "place": "brackets"}})).unwrap();
        h.frames(3);
        assert!(h.widget("cm").is_some(), "the row shows the unit it has");
        pick(&mut h, "Second unit", "None");
        assert_eq!(now(&h), None);
        assert!(h.widget("cm").is_none(), "gone, it isn't offered");
    }

    /// The settings panel's checkbox (#34893) shows the unit after the drawing's lengths and hides it
    /// again, one undo step each; Undo puts it back.
    #[test]
    fn the_settings_panel_shows_the_units() {
        use serde_json::json;
        let mut h = Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width": 1280, "height": 1600}));
        drawing_with_a_view(&mut h).unwrap();
        h.app.drawing_workspace.settings_open = true;
        h.frames(4);
        let now = |h: &Harness| h.app.session.drawing("test").unwrap().show_units;
        let steps = h.app.session.undo.len();
        for on in [true, false] {
            assert_eq!(now(&h), !on);
            h.step(&json!({"widget": "Show the unit after each length"})).unwrap();
            h.frames(3);
            assert_eq!(now(&h), on);
        }
        assert_eq!(h.app.session.undo.len(), steps + 2);
        h.app.run("edit.undo", json!({})).unwrap();
        assert!(now(&h), "Undo takes back the last click");
    }

    /// The dimension panel's Second unit row (#22084) gives a dimension its own, or none, over the
    /// drawing's, and shows one only a command gives, centimetres, as itself.
    #[test]
    fn the_dimension_panel_sets_its_own_second_unit() {
        use serde_json::json;
        use solidcraft_engine::doc::display_units::{AlternatePlacement, AlternateUnit};
        use solidcraft_engine::doc::drawing::dimension::SecondUnit;
        use solidcraft_engine::doc::ids;
        let mut h = Harness::new();
        let id = toleranced_dimension_open(&mut h, "mm", json!({"plus": 0.1, "minus": 0.2}));
        let own = |h: &Harness| h.app.session.drawing("test").unwrap().dimension(id).unwrap().alternate_unit.clone();
        assert_eq!(own(&h), None);
        for (option, want) in [
            ("in", Some(SecondUnit::Unit(AlternateUnit { unit: "in".into(), decimals: 3, place: AlternatePlacement::Brackets }))),
            ("None", Some(SecondUnit::None)),
            ("As drawing", None),
        ] {
            pick(&mut h, "Second unit", option);
            h.step(&json!({"widget": "OK"})).unwrap();
            h.frames(3);
            assert_eq!(own(&h), want, "{option}");
            h.app.drawing_workspace.options = Some(Tool::Dimension(Some(id)));
            h.frames(4);
        }
        let cm = json!({"unit": "cm", "decimals": 1, "place": "brackets"});
        h.app.run("drawing.dimension.edit", json!({"dimension": ids::encode(id), "set": {"alternate_unit": cm}})).unwrap();
        // Closed as the window closes it, what was picked in it with it.
        close_panel(&mut h.app);
        h.frames(2);
        h.app.drawing_workspace.options = Some(Tool::Dimension(Some(id)));
        h.frames(4);
        assert!(h.widget("cm").is_some(), "the row shows the unit it has");
        let steps = h.app.session.undo.len();
        h.step(&json!({"widget": "OK"})).unwrap();
        h.frames(3);
        assert_eq!(h.app.session.undo.len(), steps, "OK with nothing picked keeps it");
        assert!(matches!(own(&h), Some(SecondUnit::Unit(unit)) if unit.unit == "cm"));
    }

    /// Under Plus and Minus the panel says where both limits are, signed as the drawing prints them,
    /// so a limit above the size in Minus is seen for what it is before OK (#46009).
    #[test]
    fn the_dimension_panel_says_where_the_limits_of_a_deviation_are() {
        use serde_json::json;
        for (minus, lower) in [(0.2, "\u{2212}0.2"), (-0.03, "+0.03"), (0.0, "0")] {
            let mut h = Harness::new();
            toleranced_dimension_open(&mut h, "mm", json!({"plus": 0.5, "minus": minus}));
            let line = format!("The limits are +0.5 and {lower} from the size.");
            assert!(h.widget(&line).is_some(), "{line}");
        }
        // Typed, and rounded to the decimals a drawing prints at most.
        for (typed, lower) in [("1/3", "\u{2212}0.333333"), ("-0.0000004", "0")] {
            let mut h = Harness::new();
            toleranced_dimension_open(&mut h, "mm", json!({"plus": 0.5, "minus": 0.2}));
            h.step(&json!({"widget": "0.2", "near": "Minus"})).unwrap();
            h.step(&json!({"key": "A", "cmd": true})).unwrap();
            h.step(&json!({"text": typed})).unwrap();
            h.frames(2);
            let line = format!("The limits are +0.5 and {lower} from the size.");
            assert!(h.widget(&line).is_some(), "{typed}: {line}");
        }
    }

    /// The dimension panel shows and takes a tolerance in the drawing's units: 0.01 typed in an
    /// inch drawing is kept as 0.254 mm, and the field left alone keeps its value.
    #[test]
    fn the_dimension_panel_takes_a_tolerance_in_an_inch_drawings_units() {
        use serde_json::json;
        use solidcraft_engine::doc::drawing::dimension::DimensionTolerance;
        let mut h = Harness::new();
        let id = toleranced_dimension_open(&mut h, "in", json!({"plus": 0.005, "minus": 0.002}));
        let stored = |h: &Harness| match h.app.session.drawing("test").unwrap().dimension(id).unwrap().tolerance {
            Some(DimensionTolerance::PlusMinus { plus, minus }) => (plus, minus),
            ref other => panic!("not deviations: {other:?}"),
        };
        let close = |(plus, minus): (f64, f64), want: (f64, f64)| (plus - want.0).abs() < 1e-9 && (minus - want.1).abs() < 1e-9;
        assert!(close(stored(&h), (0.127, 0.0508)), "{:?}", stored(&h));
        h.step(&json!({"widget": "0.005", "near": "Plus"})).unwrap();
        h.step(&json!({"key": "A", "cmd": true})).unwrap();
        h.step(&json!({"text": "0.01"})).unwrap();
        h.step(&json!({"widget": "OK"})).unwrap();
        h.frames(2);
        assert!(close(stored(&h), (0.254, 0.0508)), "{:?}", stored(&h));
    }

    /// #39134: the panel of a dimension that shows its sketch dimension's fit shows that fit and says
    /// where it is changed. Its rows take no click, and OK on another field sets no tolerance of its own.
    #[test]
    fn the_dimension_panel_shows_a_sketch_dimensions_fit_and_leaves_it_to_the_sketch() {
        use serde_json::json;
        use solidcraft_engine::doc::ids;
        let mut h = Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width": 1280, "height": 1600}));
        for (id, params) in [
            ("sketch.create", json!({"plane": "XY", "name": "Disc"})),
            ("sketch.circle.center", json!({"center": [0, 0], "radius": 10})),
            ("sketch.dimension", json!({"entities": ["c1"], "type": "diameter", "value": 20, "tolerance": {"fit": "H7"}})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"sketch": "Disc", "distance": 5})),
        ] {
            h.app.run(id, params).unwrap();
        }
        enter(&mut h.app, true).unwrap();
        h.app.run("drawing.create", json!({})).unwrap();
        let view = json!({"sheet": "Sheet 1", "view": "top", "scale": "1:1", "position_mm": [120, 120]});
        let view = h.app.run("drawing.view.base", view).unwrap()["view"].clone();
        let made = h.app.run("drawing.dimension.from_model", json!({"view": view, "sketch": "Disc"})).unwrap();
        let id = ids::decode(made["added"][0]["dimension"].as_str().unwrap()).unwrap();
        h.app.drawing_workspace.options = Some(Tool::Dimension(Some(id)));
        h.frames(4);
        for text in ["H7", "Set on the sketch dimension. Change it in the sketch."] {
            h.step(&json!({"expect": {"shown": text}})).unwrap();
        }
        h.step(&json!({"widget": "Normal", "near": "Role"})).unwrap();
        h.frames(2);
        h.step(&json!({"expect": {"not_shown": "Basic"}})).unwrap();

        h.step(&json!({"widget": "2", "near": "Decimals"})).unwrap();
        h.frames(2);
        h.step(&json!({"widget": "3"})).unwrap();
        h.step(&json!({"widget": "OK"})).unwrap();
        h.frames(2);
        let dimension = h.app.session.drawing("test").unwrap().dimension(id).unwrap();
        assert!(dimension.decimals == 3 && dimension.own().is_plain(), "{dimension:?}");

        // Moved to the disc's other rim with the panel open, it follows the sketch no more. The fit
        // shown until then isn't left in the fields for OK to save; the decimals picked are.
        h.app.drawing_workspace.options = Some(Tool::Dimension(Some(id)));
        h.frames(4);
        h.step(&json!({"expect": {"shown": "H7"}})).unwrap();
        h.step(&json!({"widget": "3", "near": "Decimals"})).unwrap();
        h.frames(2);
        h.step(&json!({"widget": "4"})).unwrap();
        h.frames(2);
        let onto = json!({"dimension": ids::encode(id), "slot": "edge", "pick": {"edge": [0, 10, 5]}});
        h.app.run("drawing.dimension.attach", onto).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.drawing("test").unwrap().dimension(id).unwrap().tolerance_from, None);
        h.step(&json!({"expect": {"not_shown": "Set on the sketch dimension. Change it in the sketch."}})).unwrap();
        h.step(&json!({"widget": "OK"})).unwrap();
        h.frames(2);
        let dimension = h.app.session.drawing("test").unwrap().dimension(id).unwrap();
        assert!(dimension.decimals == 4 && dimension.own().is_plain(), "{dimension:?}");
    }

    /// A template asked for as .json, or under a .scdwg drawing name, goes beside it as .scdwgt, and
    /// the status line says so.
    #[test]
    fn a_json_or_scdwg_template_name_is_saved_as_scdwgt_and_says_so() {
        use serde_json::json;
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":60,"width":35,"height":12})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.app.run("drawing.create", json!({})).unwrap();
        for (asked, written) in [("Shop.json", "Shop.scdwgt"), ("Older.scdwg", "Older.scdwgt")] {
            h.app.status = None;
            let path = h.dir.join(asked);
            let saved = h.app.run("drawing.template.save", json!({"path": path.to_string_lossy()})).unwrap();
            assert!(saved["path"].as_str().is_some_and(|p| p.ends_with(written)), "{saved}");
            let (text, _, error) = h.app.status.clone().unwrap();
            assert!(!error && text.contains(written) && text.contains(".scdwgt"), "{text}");
            assert!(!path.exists() && h.dir.join(written).is_file(), "{asked}");
        }
    }

    /// A design with a box, in Drawing, with a drawing made by `drawing.create` with `params` open.
    fn drawing_open(params: serde_json::Value) -> Harness {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.ui.show_browser = true;
        h.app.run("solid.box", serde_json::json!({"length":40,"width":20,"height":3})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.app.run("drawing.create", params).unwrap();
        h.frames(8);
        h
    }

    fn open_drawing_settings(h: &Harness) -> Option<(u64, u64)> {
        h.app.drawing_workspace.drawing_settings.as_ref().map(|settings| settings.owner)
    }

    fn the_drawing(h: &Harness) -> std::sync::Arc<solidcraft_engine::doc::drawing::Drawing> {
        h.app.session.drawing("drawing.inspect").unwrap().clone()
    }

    /// File › Drawing Settings… opens the window; each row it changes is one undo step, picking the
    /// value already set is none, and the window follows an undo. Running `drawing.set` opens nothing.
    #[test]
    fn file_menu_drawing_settings_opens_the_window_and_each_change_is_one_undo_step() {
        use serde_json::json;
        use solidcraft_engine::geom::{cell::Projection, paper::line::LineGroup};

        let mut h = drawing_open(json!({}));
        h.app.run("drawing.set", json!({"updates":"deferred"})).unwrap();
        h.frames(2);
        assert_eq!(open_drawing_settings(&h), None, "a command run by a program opens no window");

        // The row's own action, as the other File-row tests run it: the menu scrolls once its rows
        // outgrow the window, so a click by its text can land on a row scrolled out of view.
        crate::toolbar::run_file_row(&mut h.app, "drawing.set");
        h.frames(3);
        assert_eq!(open_drawing_settings(&h), Some((h.app.session.uid, the_drawing(&h).id)));

        let steps = h.app.session.undo.len();
        for _ in 0..2 {
            h.step(&json!({"click":{"handle":"drawing:drawing_settings:projection:first"}})).unwrap();
            h.frames(2);
            assert_eq!(the_drawing(&h).projection, Projection::First);
            assert_eq!(h.app.session.undo.len(), steps + 1, "one undo step, and none for picking it again");
        }
        h.step(&json!({"click":{"handle":"dialog:Line group"}})).unwrap();
        h.frames(3);
        h.step(&json!({"click":{"handle":"dialog:list:drawing_settings_line_group:0.7"}})).unwrap();
        h.frames(2);
        assert_eq!(the_drawing(&h).line_group, LineGroup::Mm0_7);
        assert_eq!(h.app.session.undo.len(), steps + 2);

        h.app.run("edit.undo", json!({})).unwrap();
        h.frames(2);
        assert_eq!(the_drawing(&h).line_group, LineGroup::Mm0_5);
        assert_eq!(the_drawing(&h).projection, Projection::First);
        assert!(open_drawing_settings(&h).is_some(), "the window stays open through an undo");
    }

    /// The Browser's drawing row has a menu whose Drawing Settings opens the window on that drawing.
    #[test]
    fn browser_drawing_row_menu_opens_drawing_settings() {
        use serde_json::json;

        let mut h = drawing_open(json!({}));
        let drawing = the_drawing(&h).id;
        let row = format!("drawing:browser:{}", solidcraft_engine::doc::ids::encode(drawing));
        h.step(&json!({"click":{"handle":row},"button":"right"})).unwrap();
        h.frames(3);
        // The drawing row opens the same popup as the sheet rows below it.
        h.step(&json!({"widget":"Drawing Settings"})).unwrap();
        h.frames(3);
        assert_eq!(open_drawing_settings(&h), Some((h.app.session.uid, drawing)));
    }

    /// Drawing Settings is a window of its own, not the right panel: picking one object and then
    /// another shows each one's options in the panel, and the window stays open beside them.
    #[test]
    fn selecting_objects_keeps_drawing_settings_open_beside_their_options() {
        use serde_json::json;

        let mut h = drawing_open(json!({}));
        let drawing = the_drawing(&h).id;
        let note = |h: &mut Harness, at: [f64; 2]| {
            let added = h.app.run("drawing.note.add", json!({"anchor":{"sheet":"Sheet 1"},"at":at,"content":"Deburr"})).unwrap();
            solidcraft_engine::doc::ids::decode(added["note"].as_str().unwrap()).unwrap()
        };
        let (first, second) = (note(&mut h, [50.0, 50.0]), note(&mut h, [120.0, 80.0]));
        h.step(&json!({"start":"drawing.set"})).unwrap();
        h.frames(2);
        for object in [first, second] {
            h.app.session.selection = vec![solidcraft_engine::Sel::Drawing { drawing, object }];
            h.frames(3);
            assert_eq!(h.app.drawing_workspace.options.and_then(Tool::object), Some(object), "the panel shows the picked note's options");
            assert_eq!(open_drawing_settings(&h), Some((h.app.session.uid, drawing)), "the window stays open");
        }
        // Esc clears the selection and its options first, then closes the window.
        h.step(&json!({"key": "Escape"})).unwrap();
        h.frames(2);
        assert!(h.app.session.selection.is_empty() && h.app.drawing_workspace.options.is_none());
        assert!(open_drawing_settings(&h).is_some());
        h.step(&json!({"key": "Escape"})).unwrap();
        h.frames(2);
        assert_eq!(open_drawing_settings(&h), None, "a second Esc closes the window");
    }

    /// Apply Drawing Template is a window of its own too: opening it leaves Drawing Settings open,
    /// and opening Drawing Settings leaves it open, in either order.
    #[test]
    fn drawing_settings_and_apply_drawing_template_stay_open_together() {
        let mut h = drawing_open(serde_json::json!({}));
        let drawing = Some((h.app.session.uid, the_drawing(&h).id));
        for order in [["Drawing Settings", "Apply Drawing Template"], ["Apply Drawing Template", "Drawing Settings"]] {
            for item in order {
                drawing_menu(&mut h, item);
            }
            assert_eq!(open_drawing_settings(&h), drawing, "Drawing Settings stays open, opened {order:?}");
            assert!(h.app.drawing_workspace.apply_template.is_some(), "Apply Drawing Template stays open, opened {order:?}");
            // Leaving Drawing closes both.
            enter(&mut h.app, false).unwrap();
            enter(&mut h.app, true).unwrap();
            h.frames(3);
            assert_eq!(open_drawing_settings(&h), None);
            assert!(h.app.drawing_workspace.apply_template.is_none());
        }
    }

    /// `ui.start` of `drawing.set` (the palette's and agents' way) opens the window. It belongs to the
    /// drawing it opened on: it closes when another drawing opens, and when its own drawing closes.
    #[test]
    fn drawing_settings_closes_with_its_drawing_and_opens_from_ui_start() {
        use serde_json::json;

        let mut h = drawing_open(json!({}));
        let first = the_drawing(&h).id;
        h.step(&json!({"start":"drawing.set"})).unwrap();
        h.frames(2);
        assert_eq!(open_drawing_settings(&h), Some((h.app.session.uid, first)));

        h.app.run("drawing.create", json!({"name":"Second"})).unwrap();
        h.frames(2);
        assert_ne!(the_drawing(&h).id, first);
        assert_eq!(open_drawing_settings(&h), None, "another drawing open closes the window");

        h.app.run("drawing.open", json!({"drawing": solidcraft_engine::doc::ids::encode(first)})).unwrap();
        h.step(&json!({"start":"drawing.set"})).unwrap();
        h.frames(2);
        assert_eq!(open_drawing_settings(&h), Some((h.app.session.uid, first)));
        h.app.run("drawing.close", json!({})).unwrap();
        h.frames(2);
        assert_eq!(open_drawing_settings(&h), None, "its drawing closed closes the window");
        h.app.run("drawing.open", json!({"drawing": solidcraft_engine::doc::ids::encode(first)})).unwrap();
        h.frames(2);
        assert_eq!(open_drawing_settings(&h), None, "reopening the drawing does not bring the window back");
    }

    /// A font this computer lacks is named under the Font row, and a language outside the catalogs
    /// shows its own tag. Picking the built-in font and a listed language is one undo step each.
    #[test]
    fn drawing_settings_font_and_language_rows_show_values_outside_their_lists() {
        use serde_json::json;

        let mut h = drawing_open(json!({"font":"No Such Family Q7","language":"fr-CA"}));
        assert!(start(&mut h.app, "drawing.set"));
        // The note is looked up on a worker (the font folders, read cold) that the window starts in
        // its first frame, inside `settle`'s last frames: `settle` alone still waits for it.
        h.settle();
        assert!(crate::scenario::rect_of("dialog:note:drawing_settings_font_note").is_some(), "the font's note shows");
        assert!(h.widget("fr-CA").is_some(), "the language shows its own tag, not English");

        let steps = h.app.session.undo.len();
        h.step(&json!({"click":{"handle":"dialog:Font"}})).unwrap();
        h.frames(3);
        h.step(&json!({"click":{"handle":"drawing:drawing_settings:font:built_in"}})).unwrap();
        h.frames(3);
        assert_eq!(the_drawing(&h).font, "");
        assert_eq!(h.app.session.undo.len(), steps + 1);
        assert!(crate::scenario::rect_of("dialog:note:drawing_settings_font_note").is_none(), "the built-in font needs no note");
        // An undo brings the font back without a reply to read the note from: it is looked up again.
        h.app.run("edit.undo", json!({})).unwrap();
        h.frames(2);
        h.settle();
        assert!(crate::scenario::rect_of("dialog:note:drawing_settings_font_note").is_some(), "the note follows an undo");
        h.app.run("edit.redo", json!({})).unwrap();
        h.frames(2);
        h.settle();
        assert!(crate::scenario::rect_of("dialog:note:drawing_settings_font_note").is_none(), "and a redo");
        assert_eq!(h.app.session.undo.len(), steps + 1);

        h.step(&json!({"click":{"handle":"dialog:Language"}})).unwrap();
        h.frames(3);
        h.step(&json!({"click":{"handle":"dialog:list:drawing_settings_language:de"}})).unwrap();
        h.frames(2);
        assert_eq!(the_drawing(&h).language, "de");
        assert_eq!(h.app.session.undo.len(), steps + 2);
    }

    /// The open drawing's sheet ids, in order.
    fn sheet_ids(h: &Harness) -> Vec<u64> {
        the_drawing(h).sheets.iter().map(|sheet| sheet.id).collect()
    }

    fn sheet_row(sheet: u64) -> String {
        format!("drawing:browser:sheet:{}", solidcraft_engine::doc::ids::encode(sheet))
    }

    /// A drawing of sheets A, B and C in the Browser, the sheet cards off: the harness and their ids.
    fn three_sheets() -> (Harness, [u64; 3]) {
        let mut h = drawing_open(serde_json::json!({}));
        h.app.preferences.drawing_sheets_visibility = "off".into();
        for name in ["B", "C"] {
            h.app.run("drawing.sheet.add", serde_json::json!({ "name": name })).unwrap();
        }
        h.frames(8);
        let ids = sheet_ids(&h);
        (h, [ids[0], ids[1], ids[2]])
    }

    /// Drag the Browser row `from` onto the middle of the row `to`.
    fn drag_row(h: &mut Harness, from: &str, to: &str) {
        let (from, to) = (crate::scenario::handle_at(from).unwrap(), crate::scenario::handle_at(to).unwrap());
        assert_eq!(h.call("ui.drag", serde_json::json!({"x0":from.x,"y0":from.y,"x1":to.x,"y1":to.y,"steps":12}))["ok"], true);
    }

    /// A sheet's row dragged onto another sheet's row goes before that sheet, in one undo step, and
    /// the page stays on its sheet. An undo puts the order back.
    #[test]
    fn dragging_a_sheet_row_reorders_the_sheets_in_one_undo_step() {
        let (mut h, [a, b, c]) = three_sheets();
        // As a person does: a click on B's row opens B in the Sheet view. Setting only the page's
        // sheet doesn't last, since the Sheet view shows its own sheet (C, the last added) each frame.
        h.step(&serde_json::json!({"click":{"handle":sheet_row(b)}})).unwrap();
        h.frames(3);
        assert_eq!(active_sheet(&h.app), Some(b), "the click opens B");
        let steps = h.app.session.undo.len();
        drag_row(&mut h, &sheet_row(c), &sheet_row(a));
        assert_eq!(sheet_ids(&h), [c, a, b]);
        assert_eq!(h.app.session.undo.len(), steps + 1);
        assert_eq!(active_sheet(&h.app), Some(b), "the page stays on its sheet");
        h.app.run("edit.undo", serde_json::json!({})).unwrap();
        assert_eq!(sheet_ids(&h), [a, b, c]);
    }

    /// A sheet dropped on the drawing's own row goes last; the last sheet dropped there changes
    /// nothing and makes no undo step.
    #[test]
    fn a_sheet_dropped_on_the_drawing_row_goes_last() {
        let (mut h, [a, b, c]) = three_sheets();
        let drawing = format!("drawing:browser:{}", solidcraft_engine::doc::ids::encode(the_drawing(&h).id));
        let steps = h.app.session.undo.len();
        drag_row(&mut h, &sheet_row(a), &drawing);
        assert_eq!(sheet_ids(&h), [b, c, a]);
        assert_eq!(h.app.session.undo.len(), steps + 1);
        drag_row(&mut h, &sheet_row(a), &drawing);
        assert_eq!(sheet_ids(&h), [b, c, a]);
        assert_eq!(h.app.session.undo.len(), steps + 1, "the last sheet stays last, with no undo step");
    }

    /// Right-click the sheet's Browser row, click `entry` in its menu, and close the menu.
    fn sheet_menu_entry(h: &mut Harness, sheet: u64, entry: &str) {
        h.step(&serde_json::json!({"click":{"handle":sheet_row(sheet)},"button":"right"})).unwrap();
        h.frames(3);
        h.step(&serde_json::json!({ "widget": entry })).unwrap();
        h.frames(3);
        h.app.drawing_workspace.sheet_menu = None;
        h.frames(2);
    }

    /// The sheet menu's Move up and Move down swap the sheet with its neighbour, one undo step
    /// each. They are off at the first and last sheet, and with one sheet.
    #[test]
    fn sheet_menu_moves_a_sheet_up_and_down() {
        let mut one = drawing_open(serde_json::json!({}));
        one.app.preferences.drawing_sheets_visibility = "off".into();
        one.frames(4);
        let (only, steps) = (sheet_ids(&one)[0], one.app.session.undo.len());
        for entry in ["Move up", "Move down"] {
            sheet_menu_entry(&mut one, only, entry);
        }
        assert_eq!(one.app.session.undo.len(), steps, "one sheet moves nowhere");

        let (mut h, [a, b, c]) = three_sheets();
        let steps = h.app.session.undo.len();
        sheet_menu_entry(&mut h, a, "Move up");
        sheet_menu_entry(&mut h, c, "Move down");
        assert_eq!((sheet_ids(&h), h.app.session.undo.len()), (vec![a, b, c], steps), "off at the first and the last sheet");
        sheet_menu_entry(&mut h, b, "Move up");
        assert_eq!(sheet_ids(&h), [b, a, c]);
        sheet_menu_entry(&mut h, b, "Move down");
        assert_eq!(sheet_ids(&h), [a, b, c]);
        assert_eq!(h.app.session.undo.len(), steps + 2);
    }

    /// The File menu offers Drawing Settings… only in Drawing with a drawing open.
    #[test]
    fn file_menu_offers_drawing_settings_only_with_a_drawing_open() {
        let offered = |h: &Harness| crate::toolbar::file_rows(&h.app).iter().any(|row| row.id == "drawing.set");
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", serde_json::json!({"length":40,"width":20,"height":3})).unwrap();
        assert!(!offered(&h), "not in Design");
        enter(&mut h.app, true).unwrap();
        assert!(!offered(&h), "not in Drawing without a drawing");
        h.app.run("drawing.create", serde_json::json!({})).unwrap();
        assert!(offered(&h), "in Drawing with a drawing open");
        enter(&mut h.app, false).unwrap();
        assert!(!offered(&h), "not once Drawing is left");
    }

    /// Right-clicks the Browser's drawing row and picks Delete Drawing, so its Confirm shows.
    fn ask_to_delete_the_drawing(h: &mut Harness, drawing: u64) {
        let row = format!("drawing:browser:{}", solidcraft_engine::doc::ids::encode(drawing));
        h.step(&serde_json::json!({"click":{"handle":row},"button":"right"})).unwrap();
        h.frames(3);
        h.step(&serde_json::json!({"widget":"Delete Drawing"})).unwrap();
        h.frames(3);
    }

    /// Delete Drawing on the Browser's drawing row asks first, then deletes the whole drawing as one
    /// step of the model and closes its panels. The page that starts a drawing shows. Design's
    /// Ctrl+Z brings the same drawing back, and entering Drawing opens it with no new step.
    #[test]
    fn browser_drawing_menu_deletes_the_open_drawing_after_confirmation() {
        use serde_json::json;

        let mut h = drawing_open(json!({"name":"Bracket"}));
        let drawing = the_drawing(&h);
        let steps = h.app.session.undo.len();
        assert!(start(&mut h.app, "drawing.sheet.set"));
        h.frames(2);
        ask_to_delete_the_drawing(&mut h, drawing.id);
        assert!(h.widget("Delete Bracket and all its sheets?").is_some(), "the Confirm names the drawing");
        assert!(std::sync::Arc::ptr_eq(&the_drawing(&h), &drawing), "nothing is deleted before the Confirm");

        h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
        h.frames(3);
        assert!(h.app.session.doc.drawings.is_empty());
        assert_eq!(h.app.session.open_drawing, None);
        assert_eq!(h.app.session.undo.len(), steps + 1, "one step of the model");
        assert!(!h.app.drawing_workspace.settings_open, "the drawing's panels close with it");
        assert!(crate::scenario::handle_at("drawing:first:standard").is_some(), "the page that starts a drawing shows");

        // With no drawing open, Drawing's own undo does nothing; the model's is Design's, entered
        // as the workspace menu does.
        crate::workspace::enter(&mut h.app, "design").unwrap();
        h.frames(2);
        h.step(&json!({"key":"Z","cmd":true})).unwrap();
        h.frames(3);
        assert_eq!(h.app.session.doc.drawings.len(), 1, "Design's Ctrl+Z undoes the delete");
        crate::workspace::enter(&mut h.app, "drawing").unwrap();
        h.frames(3);
        assert!(std::sync::Arc::ptr_eq(&the_drawing(&h), &drawing), "the same drawing is back, and open");
        assert_eq!(h.app.session.undo.len(), steps, "the undo took its one step and opening the drawing added none");
        assert_eq!(active_sheet(&h.app), Some(drawing.sheets[0].id));
    }

    /// Cancel in Delete Drawing's Confirm leaves the design, its steps and the open drawing as
    /// they were.
    #[test]
    fn cancelling_delete_drawing_changes_nothing() {
        use serde_json::json;

        let mut h = drawing_open(json!({"name":"Bracket"}));
        let (doc, steps, open) = (h.app.session.doc.clone(), h.app.session.undo.len(), h.app.session.open_drawing);
        let drawing = the_drawing(&h).id;
        ask_to_delete_the_drawing(&mut h, drawing);
        h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
        h.frames(3);
        assert!(std::sync::Arc::ptr_eq(&h.app.session.doc, &doc));
        assert_eq!((h.app.session.undo.len(), h.app.session.open_drawing), (steps, open));
    }

    /// A Delete Drawing the engine refuses (a sheet sketch started while the Confirm is up, as over
    /// the control channel) keeps the drawing and its open panels, and the status line says why.
    /// Both kinds are open: the Drawing Settings window, and the sheet's settings in the right
    /// panel, which a delete that goes through closes (`close_panel`).
    #[test]
    fn a_refused_delete_drawing_keeps_the_drawing_and_its_panels() {
        use serde_json::json;

        let mut h = drawing_open(json!({"name":"Bracket"}));
        let drawing = the_drawing(&h);
        assert!(start(&mut h.app, "drawing.set"));
        assert!(start(&mut h.app, "drawing.sheet.set"));
        h.frames(2);
        ask_to_delete_the_drawing(&mut h, drawing.id);
        let sheet = solidcraft_engine::doc::ids::encode(drawing.sheets[0].id);
        h.app.run("drawing.sketch.create", json!({"owner": sheet})).unwrap();
        let open = Some((h.app.session.uid, drawing.id));
        assert_eq!(open_drawing_settings(&h), open, "Drawing Settings is open when the delete is confirmed");
        assert!(h.app.drawing_workspace.settings_open, "and so is the sheet's settings panel");

        h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
        h.frames(3);
        assert_eq!(h.app.session.doc.drawings.len(), 1, "the engine refused the delete");
        assert_eq!(h.app.session.open_drawing, Some(drawing.id));
        assert_eq!(open_drawing_settings(&h), open, "a refused delete closes none of the drawing's panels");
        assert!(h.app.drawing_workspace.settings_open, "the sheet's settings panel stays open too");
        let (text, _, error) = h.app.status.clone().unwrap();
        assert!(error && text.contains("sheet sketch"), "{text}");
    }

    /// Delete Drawing with other drawings left opens the one after it in the picker, on its first
    /// sheet, not the page that starts a drawing, also when that drawing has no Sheet view open. The
    /// deleted drawing's panels close with it, and opening the next adds no step.
    #[test]
    fn delete_drawing_opens_the_next_drawing_in_the_picker() {
        use serde_json::json;

        let mut h = drawing_open(json!({"name":"Bracket"}));
        h.app.run("drawing.create", json!({"name":"Plate"})).unwrap();
        h.app.run("drawing.create", json!({"name":"Cover"})).unwrap();
        let ids: Vec<u64> = h.app.session.doc.drawings.iter().map(|d| d.id).collect();
        h.app.run("drawing.open", json!({"drawing": solidcraft_engine::doc::ids::encode(ids[1])})).unwrap();
        h.frames(3);
        assert!(start(&mut h.app, "drawing.sheet.set"));
        h.frames(2);
        let steps = h.app.session.undo.len();
        ask_to_delete_the_drawing(&mut h, ids[1]);
        h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
        h.frames(3);
        let left: Vec<u64> = h.app.session.doc.drawings.iter().map(|d| d.id).collect();
        assert_eq!(left, [ids[0], ids[2]]);
        assert_eq!(h.app.session.open_drawing, Some(ids[2]), "the drawing after it in the picker opens");
        assert_eq!(h.app.session.undo.len(), steps + 1, "one step of the model, and none for opening the next");
        assert!(!h.app.drawing_workspace.settings_open, "the deleted drawing's panels close with it");
        assert_eq!(active_sheet(&h.app), Some(the_drawing(&h).sheets[0].id), "on its first sheet");
        assert!(crate::scenario::handle_at("drawing:first:standard").is_none(), "not the page that starts a drawing");

        // The next drawing with no Sheet view open: the focus leaving the deleted drawing's view
        // doesn't reach it, so Delete Drawing opens it.
        h.app.run("drawing.open", json!({"drawing": solidcraft_engine::doc::ids::encode(ids[0])})).unwrap();
        h.frames(3);
        let covers: Vec<u64> = h
            .app
            .docs
            .views
            .views()
            .iter()
            .filter(|view| view.kind == solidcraft_views::ViewKind::Sheet)
            .filter(|view| {
                crate::sheet_views::resolve_for_session(&h.app.session, view.subject.as_deref()).is_some_and(|(drawing, _)| drawing == ids[2])
            })
            .map(|view| view.id)
            .collect();
        assert!(!covers.is_empty(), "Cover has a Sheet view to close");
        for view in covers {
            assert!(crate::documents::view_close(&mut h.app, view));
        }
        h.frames(2);
        ask_to_delete_the_drawing(&mut h, ids[0]);
        h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
        h.frames(3);
        assert_eq!(h.app.session.doc.drawings.iter().map(|d| d.id).collect::<Vec<_>>(), [ids[2]]);
        assert_eq!(h.app.session.open_drawing, Some(ids[2]), "the next drawing opens with no Sheet view of its own");
        assert_eq!(active_sheet(&h.app), Some(the_drawing(&h).sheets[0].id), "on its first sheet");
    }

    /// Delete Drawing on the last drawing in the picker opens the one before it. Deleting the only
    /// drawing left shows the page that starts a drawing.
    #[test]
    fn delete_drawing_of_the_last_in_the_picker_opens_the_one_before() {
        use serde_json::json;

        let mut h = drawing_open(json!({"name":"Bracket"}));
        let first = the_drawing(&h);
        h.app.run("drawing.create", json!({"name":"Plate"})).unwrap();
        h.frames(3);
        let last = the_drawing(&h).id;
        assert_eq!(h.app.session.doc.drawings.last().map(|d| d.id), Some(last), "Plate is last in the picker");
        ask_to_delete_the_drawing(&mut h, last);
        h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
        h.frames(3);
        assert_eq!(h.app.session.open_drawing, Some(first.id), "the drawing before it opens");
        assert_eq!(active_sheet(&h.app), Some(first.sheets[0].id), "on its first sheet");
        assert!(crate::scenario::handle_at("drawing:first:standard").is_none(), "not the page that starts a drawing");

        ask_to_delete_the_drawing(&mut h, first.id);
        h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
        h.frames(3);
        assert!(h.app.session.doc.drawings.is_empty());
        assert_eq!(h.app.session.open_drawing, None);
        assert!(crate::scenario::handle_at("drawing:first:standard").is_some(), "with none left, the page that starts a drawing shows");
    }

    /// Undo after Delete Drawing opened the next one: the delete is a step of the model, so
    /// Drawing's undo, which goes through the open drawing's own steps, leaves it alone. Design's
    /// undo brings the deleted drawing back in its old place in the picker. Undo opens and closes
    /// no drawing, so the one opened in its place stays open, in Design and back in Drawing.
    #[test]
    fn undo_after_delete_drawing_brings_it_back_and_keeps_the_neighbour_open() {
        use serde_json::json;

        let mut h = drawing_open(json!({"name":"A"}));
        h.app.run("drawing.create", json!({"name":"B"})).unwrap();
        h.app.run("drawing.create", json!({"name":"C"})).unwrap();
        let ids: Vec<u64> = h.app.session.doc.drawings.iter().map(|d| d.id).collect();
        h.app.run("drawing.open", json!({"drawing": solidcraft_engine::doc::ids::encode(ids[1])})).unwrap();
        h.frames(3);
        let b = h.app.session.doc.drawings[1].clone();
        let steps = h.app.session.undo.len();
        ask_to_delete_the_drawing(&mut h, ids[1]);
        h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
        h.frames(3);
        let left: Vec<u64> = h.app.session.doc.drawings.iter().map(|d| d.id).collect();
        assert_eq!((left, h.app.session.open_drawing), (vec![ids[0], ids[2]], Some(ids[2])), "C opens in B's place");

        // In Drawing, undo goes through C's own steps: it has none, so the delete stays.
        let refused = h.app.run("edit.undo", json!({})).unwrap_err();
        assert!(refused.contains("nothing to undo in this drawing"), "{refused}");
        let left: Vec<u64> = h.app.session.doc.drawings.iter().map(|d| d.id).collect();
        assert_eq!((left, h.app.session.open_drawing), (vec![ids[0], ids[2]], Some(ids[2])), "Drawing's undo leaves the delete");

        // Design's undo takes back the model's step: B is back where it was, and C stays open.
        // Design and Drawing are entered as the workspace menu does: a Sheet view left focused
        // would keep the drawing's undo.
        crate::workspace::enter(&mut h.app, "design").unwrap();
        h.frames(2);
        h.step(&json!({"key":"Z","cmd":true})).unwrap();
        h.frames(3);
        let back: Vec<u64> = h.app.session.doc.drawings.iter().map(|d| d.id).collect();
        assert_eq!(back, ids, "B is back in the picker, in its old place");
        assert!(std::sync::Arc::ptr_eq(&h.app.session.doc.drawings[1], &b), "the same drawing, as it was");
        assert_eq!(h.app.session.undo.len(), steps, "the undo took the delete's one step");
        assert_eq!(h.app.session.open_drawing, Some(ids[2]), "undo opens no drawing: C stays open");
        crate::workspace::enter(&mut h.app, "drawing").unwrap();
        h.frames(3);
        assert_eq!(h.app.session.open_drawing, Some(ids[2]), "entering Drawing again keeps C open, not B");
        assert_eq!(active_sheet(&h.app), Some(the_drawing(&h).sheets[0].id));
    }

    /// Right-clicks the Browser's drawing row and picks `item` from its menu.
    fn drawing_menu(h: &mut Harness, item: &str) {
        let row = format!("drawing:browser:{}", solidcraft_engine::doc::ids::encode(the_drawing(h).id));
        h.step(&serde_json::json!({"click":{"handle":row},"button":"right"})).unwrap();
        h.frames(3);
        h.step(&serde_json::json!({"widget":item})).unwrap();
        h.frames(3);
    }

    /// Apply Drawing Template on the Browser's drawing row shows what its dry run says before
    /// anything changes: here, the view the smaller sheet leaves outside. Apply is one undo step that
    /// moves no view, and an undo puts the paper back. Running the command opens no window.
    #[test]
    fn drawing_menu_applies_a_template_after_its_dry_run() {
        use serde_json::json;
        use solidcraft_engine::geom::drawing_sheet::{PaperSize, SheetSize};

        let mut h = drawing_open(json!({}));
        let view = h.app.run("drawing.view.base", json!({"sheet":"Sheet 1","scale":"1:1","position_mm":[310,180]})).unwrap();
        h.frames(4);
        let size = |h: &Harness| the_drawing(h).sheets[0].sheet.size;
        assert_eq!(size(&h), SheetSize::Standard(PaperSize::A3));
        h.app.run("drawing.template.apply", json!({"template":"iso-a4-part","dry_run":true})).unwrap();
        h.frames(2);
        assert!(h.app.drawing_workspace.apply_template.is_none(), "a command run by a program opens no window");

        let (doc, steps) = (h.app.session.doc.clone(), h.app.session.undo.len());
        drawing_menu(&mut h, "Apply Drawing Template");
        h.step(&json!({"click":{"handle":"drawing:template:iso-a4-part"}})).unwrap();
        h.frames(3);
        assert!(h.widget("Views outside the drawing area (1)").is_some(), "the dry run's answer shows first");
        assert!(std::sync::Arc::ptr_eq(&h.app.session.doc, &doc), "nothing changes before Apply");
        assert_eq!(h.app.session.undo.len(), steps);

        h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
        h.frames(3);
        assert_eq!(size(&h), SheetSize::Standard(PaperSize::A4));
        assert!(h.app.drawing_workspace.apply_template.is_none(), "Apply closes the window");
        let inspected = h.app.run("drawing.view.inspect", json!({"view":view["view"]})).unwrap();
        assert_eq!(inspected["place"], json!({"at":[310.0,180.0]}), "the view stays where it was");
        assert_eq!(h.app.session.undo.len(), steps + 1, "one undo step");

        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(size(&h), SheetSize::Standard(PaperSize::A3));
    }

    /// Everything on a sheet stays selected: after going to Design and back, and when more is added to
    /// the selection (Shift+click). The Sheet kept only some kinds when it put its picks away and back,
    /// and before each command, so a centre mark, a centre line, a GD&T frame or a datum was lost, and
    /// Delete left them on the sheet (#23234).
    #[test]
    fn every_kind_of_sheet_object_stays_selected() {
        use serde_json::json;

        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 10, "body_name": "Block"})).unwrap();
        let hole = json!({"radius": 3, "height": 40, "base": [20, -10, 5], "axis": "Y", "operation": "cut", "targets": ["Block"]});
        h.app.run("solid.cylinder", hole).unwrap();
        enter(&mut h.app, true).unwrap();
        h.app.run("drawing.create", json!({})).unwrap();
        let made = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "scale": "1:1", "position_mm": [175, 140]})).unwrap();
        let view = made["view"].clone();
        h.frames(4);
        let edges = h.app.session.model.state().body("Block").unwrap().mesh().edges.len();
        let on_edge = |index: usize| json!({"body": "Block", "index": index});
        // The first edge the front view takes for each: the hole's rim for the centre mark, a straight edge for the datum
        // and the frame naming it. The centre line runs between two of the box's corners.
        let marked = (0..edges).any(|i| h.app.run("drawing.center_mark.add", json!({"view": view, "edge": on_edge(i), "overshoot_mm": 2.0})).is_ok());
        let line = json!({"view": view, "a": [0, 0, 0], "b": [40, 0, 0], "overshoot_mm": 2.0});
        h.app.run("drawing.center_line.add", line).unwrap();
        let datum_edge =
            (0..edges).find(|i| h.app.run("drawing.gdt.datum.add", json!({"view": view, "controls": {"edge": on_edge(*i)}, "at": [0, 30]})).is_ok());
        let frame = json!({"view": view, "controls": {"edge": on_edge(datum_edge.unwrap())}, "at": [10, 40], "characteristic": "parallelism", "tolerance_mm": 0.05, "datums": [{"letters": "A"}]});
        h.app.run("drawing.gdt.frame.add", frame).unwrap();
        h.frames(3);
        assert!(marked, "a centre mark on the hole");

        let drawing = the_drawing(&h);
        let on = drawing.on_sheet(drawing.sheets[0].id);
        let objects = [on.views[0], on.centre_marks[0], on.centre_lines[0], on.feature_frames[0], on.datum_features[0]];
        let items: Vec<_> = objects.iter().map(|&object| solidcraft_engine::Sel::Drawing { drawing: drawing.id, object }).collect();
        // Shift+click: the four picked first are still there once the view is added to them.
        h.app.run("select.set", json!({"items": &items[1..]})).unwrap();
        h.frames(2);
        h.app.run("select.set", json!({"items": &items[..1], "add": true})).unwrap();
        h.frames(3);
        let kept = &h.app.session.selection;
        let lost: Vec<_> = items.iter().filter(|item| !kept.contains(item)).collect();
        assert!(lost.is_empty() && kept.len() == items.len(), "adding to the selection keeps what was picked before; lost {lost:?}");

        // Design and back: all five are still selected.
        enter(&mut h.app, false).unwrap();
        h.frames(2);
        enter(&mut h.app, true).unwrap();
        h.frames(3);
        let kept = &h.app.session.selection;
        let lost: Vec<_> = items.iter().filter(|item| !kept.contains(item)).collect();
        assert!(
            lost.is_empty() && kept.len() == items.len(),
            "a view, a centre mark, a centre line, a frame and a datum are still selected after Design and back; lost {lost:?}"
        );
    }

    /// A view picked while Apply Drawing Template is open leaves the window open: the view's panel
    /// opens beside it, as it does beside Drawing Settings.
    #[test]
    fn picking_a_view_keeps_apply_drawing_template_open() {
        use serde_json::json;

        let mut h = drawing_open(json!({}));
        let made = h.app.run("drawing.view.base", json!({"sheet":"Sheet 1","scale":"1:1","position_mm":[175,140]})).unwrap();
        let view = solidcraft_engine::doc::ids::decode(made["view"].as_str().unwrap()).unwrap();
        h.frames(4);
        drawing_menu(&mut h, "Apply Drawing Template");
        assert!(h.app.drawing_workspace.apply_template.is_some());

        let drawing = the_drawing(&h).id;
        h.app.run("select.set", json!({"items": [solidcraft_engine::Sel::Drawing { drawing, object: view }]})).unwrap();
        h.frames(3);
        assert_eq!(h.app.session.selection, [solidcraft_engine::Sel::Drawing { drawing, object: view }]);
        assert!(h.app.drawing_workspace.apply_template.is_some(), "the window stays open");
        assert_eq!(h.app.drawing_workspace.options.and_then(Tool::object), Some(view), "the view's panel opens beside the window");
    }

    /// Save as Drawing Template writes the open drawing to the `.scdwgt` file the save picker names, as
    /// no undo step; a `.json` name typed there keeps the engine's note that it went beside as `.scdwgt`.
    /// Apply Drawing Template's Template file… offers `.scdwgt`, `.scdwg` drawings and older `.json` templates, then
    /// restyles the changed drawing from that file in one step; a cancelled pick changes nothing, and a
    /// file that is not a template shows the engine's message with Apply off.
    #[test]
    fn the_open_drawing_saves_as_a_template_and_a_template_file_applies() {
        use serde_json::json;
        use solidcraft_engine::geom::drawing_sheet::{PaperSize, SheetSize};
        use std::{cell::RefCell, rc::Rc};

        let mut h = drawing_open(json!({"name":"Bracket"}));
        let size = |h: &Harness| the_drawing(h).sheets[0].sheet.size;
        let status = |h: &Harness| h.app.status.clone().map(|(text, ..)| text).unwrap_or_default();

        // The pickers answer as a person would, each noting the file types it offers.
        let offered: Rc<RefCell<Vec<Vec<String>>>> = Rc::default();
        let next: Rc<RefCell<Option<String>>> = Rc::default();
        let types = |extensions: &[&str]| extensions.iter().map(|e| e.to_string()).collect::<Vec<_>>();
        let (dir, seen) = (h.dir.clone(), offered.clone());
        h.app.services.pick_save = Some(Box::new(move |name, extensions| {
            seen.borrow_mut().push(types(extensions));
            Box::pin(std::future::ready(Some(dir.join(name).to_string_lossy().into_owned())))
        }));
        let (seen, answer) = (offered.clone(), next.clone());
        h.app.services.pick_open = Some(Box::new(move |filters| {
            seen.borrow_mut().push(filters.iter().flat_map(|f| f.extensions.clone()).collect());
            Box::pin(std::future::ready(answer.borrow_mut().take()))
        }));
        let folder = h.dir.clone();
        let choose = move |name: &str| Some(folder.join(name).to_string_lossy().into_owned());

        let steps = h.app.session.undo.len();
        drawing_menu(&mut h, "Save as Drawing Template");
        h.frames(3);
        assert!(h.dir.join("Bracket template.scdwgt").is_file(), "the .scdwgt file the save picker names is written");
        assert!(status(&h).contains("Bracket template.scdwgt"), "{}", status(&h));
        assert_eq!(h.app.session.undo.len(), steps, "saving a template is no undo step");

        let sheet = solidcraft_engine::doc::ids::encode(the_drawing(&h).sheets[0].id);
        h.app.run("drawing.sheet.set", json!({"sheet": sheet, "size": SheetSize::Standard(PaperSize::A4)})).unwrap();
        let steps = h.app.session.undo.len();
        drawing_menu(&mut h, "Apply Drawing Template");
        *next.borrow_mut() = choose("Bracket template.scdwgt");
        h.step(&json!({"click":{"handle":"drawing:template:file"}})).unwrap();
        h.frames(4);
        let changes = format!("{} changes to match the template.", the_drawing(&h).sheets[0].name);
        assert!(h.widget(&changes).is_some(), "the file's dry run shows");

        // No file chosen: the picker is cancelled.
        h.step(&json!({"click":{"handle":"drawing:template:file"}})).unwrap();
        h.frames(4);
        assert_eq!((size(&h), h.app.session.undo.len()), (SheetSize::Standard(PaperSize::A4), steps), "a cancelled pick changes nothing");
        assert!(h.widget(&changes).is_some(), "and keeps the file picked before");

        h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
        h.frames(3);
        assert_eq!((size(&h), h.app.session.undo.len()), (SheetSize::Standard(PaperSize::A3), steps + 1));

        // A `.json` name typed in the save picker: the template goes beside it as `.scdwgt`, and the
        // status line is the engine's note saying so, not a "saved" naming the `.json` file.
        let old = h.dir.join("Old.json").to_string_lossy().into_owned();
        h.app.services.pick_save = Some(Box::new(move |_, _| Box::pin(std::future::ready(Some(old.clone())))));
        drawing_menu(&mut h, "Save as Drawing Template");
        h.frames(3);
        assert!(h.dir.join("Old.scdwgt").is_file());
        assert_eq!(status(&h), solidcraft_ui_text::format("drawing.template_saved_as_scdwgt", &[("name", "Old.scdwgt")]));

        h.app.run("drawing.sheet.set", json!({"sheet": sheet, "size": SheetSize::Standard(PaperSize::A4)})).unwrap();
        std::fs::write(h.dir.join("notes.json"), r#"{"notes":[]}"#).unwrap();
        let doc = h.app.session.doc.clone();
        drawing_menu(&mut h, "Apply Drawing Template");
        *next.borrow_mut() = choose("notes.json");
        h.step(&json!({"click":{"handle":"drawing:template:file"}})).unwrap();
        h.frames(4);
        assert!(crate::scenario::rect_of("dialog:report:drawing_template_error").is_some(), "the engine's message shows");
        assert_eq!(crate::scenario::count_of("dialog:ok:enabled"), Some(0.0), "Apply is off");
        h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
        h.frames(3);
        assert!(std::sync::Arc::ptr_eq(&h.app.session.doc, &doc), "nothing changes");
        let template_types = vec!["scdwgt", "scdwg", "json"];
        assert_eq!(*offered.borrow(), [vec!["scdwgt"], template_types.clone(), template_types.clone(), template_types], "save offers .scdwgt");

        // The broken file put right and picked again at the same path, with the design unchanged: it
        // is read again, so its dry run replaces the message and Apply restyles the drawing.
        std::fs::copy(h.dir.join("Bracket template.scdwgt"), h.dir.join("notes.json")).unwrap();
        *next.borrow_mut() = choose("notes.json");
        h.step(&json!({"click":{"handle":"drawing:template:file"}})).unwrap();
        h.frames(4);
        assert!(crate::scenario::rect_of("dialog:report:drawing_template_error").is_none(), "the old message is gone");
        assert!(h.widget(&changes).is_some(), "the put-right file's dry run shows");
        h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
        h.frames(3);
        assert_eq!(size(&h), SheetSize::Standard(PaperSize::A3), "Apply restyles the drawing from it");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn new_sheet_view_menu_keeps_its_model_window_when_existing_sheets_are_elsewhere() {
        fn paint(h: &mut Harness, window: u32, events: Vec<egui::Event>) {
            let ctx = h.ctx.clone();
            let mut output = crate::view_windows::with_strip(&mut h.app, Some(window), |app| {
                Ok(ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
                        focused: true,
                        events,
                        ..Default::default()
                    },
                    |_ui| show_add_sheet(app, &ctx),
                ))
            })
            .unwrap();
            output.textures_delta.clear();
            h.output = output.platform_output;
            h.shapes = output.shapes;
        }
        fn click(h: &mut Harness, window: u32, label: &str) {
            let point = h.widget(label).unwrap_or_else(|| panic!("missing actual Add Sheet form control: {label}"));
            let pos = egui::pos2(point[0] as f32, point[1] as f32);
            paint(h, window, vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                paint(
                    h,
                    window,
                    vec![egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }],
                );
            }
        }
        for origin_is_child in [false, true] {
            let mut h = Harness::new();
            h.app.home.open = false;
            h.app.run("solid.box", serde_json::json!({"length":40,"width":30,"height":5})).unwrap();
            let root_model = h.app.docs.views.active().id;
            let drawing = h.app.run("drawing.create", serde_json::json!({})).unwrap();
            let drawing_id = h.app.session.open_drawing.unwrap();
            let original_sheet = solidcraft_engine::doc::ids::decode(drawing["sheets"][0]["id"].as_str().unwrap()).unwrap();
            let foreign_sheet = h.app.docs.views.active().id;
            let moved = if origin_is_child { crate::documents::view_duplicate(&mut h.app, root_model).unwrap() } else { foreign_sheet };
            h.app.run("tab.view.move_to_window", serde_json::json!({"view":moved})).unwrap();
            let child = h.app.docs.views.window_of(moved).unwrap();
            let (origin, model, foreign) = if origin_is_child { (child, moved, 0) } else { (0, root_model, child) };
            crate::view_windows::focus_view(&mut h.app, model, Some(origin)).unwrap();
            crate::sketch_view::sync(&mut h.app).unwrap();
            crate::view_windows::with_strip(&mut h.app, Some(child), |app| {
                crate::documents::keep_look(app);
                Ok(())
            })
            .unwrap();
            crate::view_windows::with_strip(&mut h.app, Some(origin), |app| {
                crate::documents::keep_look(app);
                Ok(())
            })
            .unwrap();
            let before_views = h.app.docs.views.views_of(origin).unwrap().views().to_vec();
            let before_layout = h.app.docs.views.views_of(origin).unwrap().tiles().cloned();
            let before_revision = h.app.session.revision;
            let camera = h.app.cam;
            let title = tr!(h.app, "ui.drawing_sheets.add").to_owned();
            for commit in [false, true] {
                crate::view_windows::with_strip(&mut h.app, Some(origin), |app| {
                    assert!(crate::sheet_views::menu_action(app, "sheet.new"));
                    let form = app.drawing_workspace.add_sheet.as_ref().expect("the existing Add Sheet form opens from Model");
                    assert_eq!((form.window, form.drawing, form.document), (origin, drawing_id, app.session.uid));
                    assert_eq!(app.docs.views.active().id, model);
                    assert_eq!(app.ui.tab, "MODEL", "opening a form does not project a foreign Drawing ribbon");
                    Ok(())
                })
                .unwrap();
                assert_eq!(crate::view_windows::focused_view(&h.app), model);
                assert_eq!(h.app.docs.views.views_of(origin).unwrap().views(), before_views.as_slice());
                assert_eq!(h.app.docs.views.views_of(origin).unwrap().tiles(), before_layout.as_ref());
                assert_eq!(h.app.cam, camera);
                paint(&mut h, foreign, Vec::new());
                assert!(h.widget(&title).is_none(), "the Add Sheet form cannot paint in a foreign window");
                for _ in 0..3 {
                    paint(&mut h, origin, Vec::new());
                }
                assert!(h.widget(&title).is_some(), "the actual Add Sheet form paints on its Model host");
                let button = if commit { title.clone() } else { tr!(h.app, "ui.cancel").to_owned() };
                click(&mut h, origin, &button);
                assert!(h.app.drawing_workspace.add_sheet.is_none());
                if !commit {
                    assert_eq!(h.app.session.revision, before_revision);
                    assert_eq!(crate::view_windows::focused_view(&h.app), model);
                    assert_eq!(h.app.docs.views.views_of(origin).unwrap().views(), before_views.as_slice());
                    assert_eq!(h.app.docs.views.views_of(origin).unwrap().tiles(), before_layout.as_ref());
                    assert_eq!(h.app.cam, camera);
                }
            }
            let record = h.app.session.doc.drawing(drawing_id).unwrap();
            assert_eq!(record.sheets.len(), 2);
            let new_sheet = record.sheets.iter().find(|sheet| sheet.id != original_sheet).unwrap().id;
            let active = h.app.docs.views.views_of(origin).unwrap().active();
            assert_eq!(active.kind, solidcraft_views::ViewKind::Sheet);
            assert_eq!(active.subject.as_deref(), Some(crate::sheet_views::subject(drawing_id, new_sheet).as_str()));
            assert!(h.app.docs.views.views_of(origin).unwrap().get(model).is_some());
            assert_eq!(h.app.docs.views.window_of(foreign_sheet), Some(foreign));
            assert_eq!(crate::view_windows::focused_view(&h.app), active.id);
        }
        let mut first = Harness::new();
        first.app.home.open = false;
        first.app.run("solid.box", serde_json::json!({"length":40,"width":30,"height":5})).unwrap();
        assert!(first.app.session.doc.drawings.is_empty());
        assert!(crate::sheet_views::menu_action(&mut first.app, "sheet.new"));
        first.frames(2);
        assert!(active(&first.app), "a design with no Drawings retains the existing first-Sheet entry flow");
        assert!(first.app.session.open_drawing.is_none());
        assert!(first.app.session.doc.drawings.is_empty(), "no Drawing or Sheet is created before confirmation");
        assert!(first.app.drawing_workspace.add_sheet.is_none());
    }

    /// The drawing panels' number fields take a decimal comma, as every other number field does
    /// (#1347): a tolerance of `0,1` greyed out OK, though a sketch dimension reads it.
    #[test]
    fn the_panels_number_fields_take_a_decimal_comma() {
        type Read = fn(&str) -> Option<f64>;
        let fields: [(&str, Read); 5] = [
            ("tolerance", |text| panels::tolerance_number(text, "mm")),
            ("offset", panels::offset_mm),
            ("margin", margins::millimetres),
            ("parts list size", |text| parts_list::millimetres(text).ok()),
            ("angle", placement::parse_angle_deg),
        ];
        for (name, read) in fields {
            assert_eq!(read("12.5"), Some(12.5), "{name}");
            assert_eq!(read("12,5"), Some(12.5), "{name}");
            for bad in ["1.234,5", "1,2,3", ",", "abc", "", "NaN", "inf"] {
                assert_eq!(read(bad), None, "{name}: {bad}");
            }
        }
        for text in ["-0,05 mm", "\u{2212}0,05", "-0.05mm"] {
            assert_eq!(panels::tolerance_number(text, "mm"), Some(-0.05), "{text}");
        }
        assert_eq!(panels::offset_mm("7,5 mm"), Some(7.5));
        assert_eq!(placement::parse_angle_deg("22,5°"), Some(22.5));
        // A custom sheet's sides.
        use solidcraft_engine::geom::drawing_sheet::{Orientation, Sheet, SheetSize};
        let mut choice =
            panels::PaperChoice::new(Sheet { size: SheetSize::Custom { sides_mm: [200.0, 400.0] }, orientation: Orientation::Landscape });
        (choice.short, choice.long) = ("210,5".into(), "297,25".into());
        assert_eq!(choice.selected().unwrap().size, SheetSize::Custom { sides_mm: [210.5, 297.25] });
    }

    #[test]
    fn base_view_placement_supports_all_orientations_and_in_plane_rotation() {
        use serde_json::json;
        use solidcraft_engine::doc::drawing::view::{ViewKind, ViewPlace};
        use solidcraft_engine::doc::drawing_view::ViewDirection;
        use solidcraft_engine::geom::drawing_view::NamedView;

        assert_eq!(placement::parse_angle_deg("0"), Some(0.0));
        assert_eq!(placement::parse_angle_deg("45°"), Some(45.0));
        assert_eq!(placement::parse_angle_deg("-90"), Some(270.0));
        assert_eq!(placement::parse_angle_deg("135.5 deg"), Some(135.5));
        assert_eq!(placement::parse_angle_deg(""), None);
        assert_eq!(placement::parse_angle_deg("abc"), None);
        assert_eq!(placement::parse_angle_deg("NaN"), None);
        assert_eq!(placement::format_angle_deg(0.0), "0");
        assert_eq!(placement::format_angle_deg(90.0), "90");
        assert_eq!(placement::format_angle_deg(45.5), "45.5");

        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":40,"width":20,"height":10})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.app.run("drawing.create", json!({})).unwrap();
        h.frames(6);
        h.step(&json!({"click":{"handle":"button:drawing.view.base.planned"}})).unwrap();
        h.frames(6);
        assert!(placing_view(&h.app));

        // Default remains Front at 0°.
        let drawing = h.app.session.drawing("drawing.inspect").unwrap();
        let default_req = h.app.drawing_workspace.placement.as_ref().unwrap().request(drawing).unwrap();
        assert_eq!(default_req["view"], json!("front"));

        for slug in ["front", "top", "right", "left", "bottom", "back", "iso_front_right", "iso_front_left", "iso_back_right", "iso_back_left"] {
            assert!(
                crate::scenario::rect_of(&format!("drawing:placement:orientation:{slug}")).is_some(),
                "missing placement orientation button {slug}"
            );
        }

        let click_target = |h: &mut Harness, target: &str| {
            let center = crate::scenario::rect_of(target).unwrap_or_else(|| panic!("missing target {target}")).center();
            h.step(&json!({"click":[center.x, center.y]})).unwrap();
            h.frames(3);
        };
        click_target(&mut h, "drawing:placement:orientation:iso_front_left");
        click_target(&mut h, "drawing:placement:angle:90");

        let paper = crate::scenario::rect_of("sheet:paper").unwrap();
        let y = paper.center().y;
        let base_x = paper.left() + paper.width() * 0.35;
        let projected_x = paper.left() + paper.width() * 0.57;
        h.step(&json!({"move":[base_x, y]})).unwrap();
        h.step(&json!({"click":[base_x, y]})).unwrap();
        h.frames(4);
        h.step(&json!({"click":[projected_x, y]})).unwrap();
        h.step(&json!({"key":"Escape"})).unwrap();
        h.frames(2);

        let drawing = h.app.session.drawing("drawing.inspect").unwrap();
        assert_eq!(drawing.views.len(), 2);
        let base = drawing.views.iter().find(|view| matches!(view.kind, ViewKind::Base { .. })).unwrap();
        let ViewKind::Base { view: direction, .. } = base.kind else { panic!("expected base view") };
        assert_eq!(direction, ViewDirection::rotated(NamedView::IsoFrontLeft, 90.0));
        let projected = drawing.views.iter().find(|view| view.kind.parent() == Some(base.id)).unwrap();
        assert!(matches!(projected.place, ViewPlace::Aligned(_)), "projected view stays aligned to rotated base view");
    }

    /// The Base View panel's Saved view list places a view along one of the design's named views. An
    /// Orientation button takes over from it again, before the view is placed and after.
    #[test]
    fn base_view_placement_offers_the_designs_named_views() {
        use cad_geom::det::DetMath;
        use serde_json::json;
        use solidcraft_engine::doc::drawing::view::ViewKind;
        use solidcraft_engine::doc::drawing_view::ViewDirection;
        use solidcraft_engine::geom::drawing_view::NamedView;

        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":40,"width":20,"height":10})).unwrap();
        let camera = json!({"target": [0, 0, 0], "yaw": 0.5, "pitch": 0.3, "distance": 100});
        h.app.run("view.save", json!({"name": "Detail", "camera": camera})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.app.run("drawing.create", json!({})).unwrap();
        h.frames(6);
        h.step(&json!({"click":{"handle":"button:drawing.view.base.planned"}})).unwrap();
        h.frames(6);
        let asked = |h: &Harness| {
            let drawing = h.app.session.drawing("drawing.inspect").unwrap();
            h.app.drawing_workspace.placement.as_ref().unwrap().request(drawing).unwrap()["view"].clone()
        };
        let click = |h: &mut Harness, target: &str| {
            let center = crate::scenario::rect_of(target).unwrap_or_else(|| panic!("missing target {target}")).center();
            h.step(&json!({"click":[center.x, center.y]})).unwrap();
            h.frames(3);
        };
        let choose = |h: &mut Harness| {
            h.step(&json!({"click":{"handle":"drawing:placement:saved_view"}})).unwrap();
            h.frames(3);
            h.step(&json!({"widget":"Detail"})).unwrap();
            h.frames(3);
        };
        choose(&mut h);
        assert_eq!(asked(&h), json!({"saved": "Detail"}));
        assert!(crate::scenario::rect_of("drawing:placement:angle:90").is_none(), "a named view has no angle to give");
        click(&mut h, "drawing:placement:orientation:top");
        assert_eq!(asked(&h), json!("top"), "an Orientation button replaces the named view");
        choose(&mut h);

        let paper = crate::scenario::rect_of("sheet:paper").unwrap();
        let at = [paper.left() + paper.width() * 0.35, paper.center().y];
        h.step(&json!({"move":at})).unwrap();
        h.step(&json!({"click":at})).unwrap();
        h.frames(4);
        let placed = |h: &Harness| {
            let drawing = h.app.session.drawing("drawing.inspect").unwrap();
            assert_eq!(drawing.views.len(), 1);
            let ViewKind::Base { view, .. } = drawing.views[0].kind else { panic!("a base view") };
            view
        };
        let ViewDirection::Looking(looking) = placed(&h) else { panic!("the named view's own direction") };
        // Yaw 0.5, pitch 0.3: the line of sight, from the orbit camera's definition.
        let sight = [0.5_f64.det_sin() * 0.3_f64.det_cos(), 0.5_f64.det_cos() * 0.3_f64.det_cos(), -0.3_f64.det_sin()];
        assert!(looking.direction.iter().zip(sight).all(|(a, b)| (a - b).abs() < 1e-9), "{looking:?}");
        h.app.run("view.delete", json!({"view": "Detail"})).unwrap();
        h.frames(3);
        assert!(crate::scenario::rect_of("drawing:placement:angle:90").is_none(), "the placed view keeps its own direction");
        assert_eq!(placed(&h), ViewDirection::Looking(looking));
        click(&mut h, "drawing:placement:orientation:top");
        assert_eq!(placed(&h), ViewDirection::Named(NamedView::Top), "the button turns the view just placed");
    }

    /// Sheet Settings sets the scale the sheet's views follow. Edit View shows a view that follows it
    /// with an empty Scale field: typing gives it its own scale, and emptying the field follows again.
    #[test]
    fn the_panels_set_and_follow_a_sheets_scale() {
        use serde_json::json;
        use solidcraft_engine::geom::drawing_view::Scale;

        let scale = |text: &str| Some(text.parse::<Scale>().unwrap());
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":40,"width":20,"height":10})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.app.run("drawing.create", json!({})).unwrap();
        let click = |h: &mut Harness, target: &str| {
            let center = crate::scenario::rect_of(target).unwrap_or_else(|| panic!("missing target {target}")).center();
            h.step(&json!({"click":[center.x, center.y]})).unwrap();
            h.frames(3);
        };
        h.app.drawing_workspace.settings_open = true;
        h.frames(6);
        click(&mut h, "drawing:settings:scale");
        h.step(&json!({"text":"1:2"})).unwrap();
        h.step(&json!({"key":"Enter"})).unwrap();
        h.frames(3);
        let drawing = |h: &Harness| h.app.session.drawing("drawing.inspect").unwrap().clone();
        assert_eq!(drawing(&h).sheets[0].scale, scale("1:2"));
        h.app.drawing_workspace.settings_open = false;

        let made = h.app.run("drawing.view.base", json!({"sheet":"Sheet 1","position_mm":[150,150]})).unwrap();
        let base = solidcraft_engine::doc::ids::decode(made["view"].as_str().unwrap()).unwrap();
        let own = |h: &Harness| drawing(h).view(base).unwrap().settings.scale;
        assert_eq!(own(&h), None);
        let steps = h.app.session.undo.len();
        edit(&mut h.app, base, egui::pos2(400.0, 300.0));
        h.frames(4);
        h.step(&json!({"widget":"OK"})).unwrap();
        h.frames(2);
        assert_eq!((own(&h), h.app.session.undo.len()), (None, steps), "OK with nothing typed changes nothing");

        edit(&mut h.app, base, egui::pos2(400.0, 300.0));
        h.frames(4);
        click(&mut h, "drawing:edit:scale");
        h.step(&json!({"text":"1:5"})).unwrap();
        h.step(&json!({"widget":"OK"})).unwrap();
        h.frames(2);
        assert_eq!(own(&h), scale("1:5"));

        edit(&mut h.app, base, egui::pos2(400.0, 300.0));
        h.frames(4);
        click(&mut h, "drawing:edit:scale");
        h.step(&json!({"key":"A","cmd":true})).unwrap();
        h.step(&json!({"key":"Backspace"})).unwrap();
        h.step(&json!({"widget":"OK"})).unwrap();
        h.frames(2);
        assert_eq!(own(&h), None, "an empty field follows the sheet");
    }

    /// #31852: the Projected View panel's Orientation buttons turn the view it projects from. A
    /// projected parent cannot be turned (the command refuses), so its buttons are disabled; a base
    /// parent's still act.
    #[test]
    fn projected_view_orientation_is_disabled_for_a_projected_parent() {
        use serde_json::json;
        use solidcraft_engine::doc::drawing::view::ViewKind;
        use solidcraft_engine::doc::drawing_view::ViewDirection;
        use solidcraft_engine::geom::drawing_view::NamedView;

        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":40,"width":20,"height":10})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.app.run("drawing.create", json!({})).unwrap();
        let base = h.app.run("drawing.view.base", json!({"sheet":"Sheet 1","scale":"1:1","position_mm":[150,150]})).unwrap();
        let projected = h.app.run("drawing.view.projected", json!({"parent": base["view"], "side": "right"})).unwrap();
        let id = |reply: &serde_json::Value| reply["view"].as_str().and_then(solidcraft_engine::doc::ids::decode).unwrap();
        let (base, projected) = (id(&base), id(&projected));
        let click = |h: &mut Harness, target: &str| {
            let center = crate::scenario::rect_of(target).unwrap_or_else(|| panic!("missing target {target}")).center();
            h.step(&json!({"click":[center.x, center.y]})).unwrap();
            h.frames(3);
        };
        let base_direction = |h: &Harness| {
            let drawing = h.app.session.drawing("drawing.inspect").unwrap();
            let ViewKind::Base { view, .. } = drawing.view(base).unwrap().kind else { panic!("the base view") };
            view
        };

        assert!(start_projected(&mut h.app, projected));
        h.frames(4);
        click(&mut h, "drawing:placement:orientation:top");
        let tool = h.app.drawing_workspace.placement.as_ref().expect("the tool stays open");
        assert_eq!(tool.orientation(), NamedView::Front, "a projected parent's Orientation buttons are disabled");
        assert_eq!(base_direction(&h), ViewDirection::rotated(NamedView::Front, 0.0), "nothing was turned");

        assert!(start_projected(&mut h.app, base));
        h.frames(4);
        click(&mut h, "drawing:placement:orientation:top");
        assert_eq!(base_direction(&h), ViewDirection::rotated(NamedView::Top, 0.0), "a base parent still turns");
    }

    #[test]
    fn edit_view_changes_base_view_orientation_and_rotation() {
        use serde_json::json;
        use solidcraft_engine::doc::drawing::view::ViewKind;
        use solidcraft_engine::doc::drawing_view::{Looking, ViewDirection};
        use solidcraft_engine::geom::drawing_view::NamedView;

        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":40,"width":20,"height":10})).unwrap();
        enter(&mut h.app, true).unwrap();
        h.app.run("drawing.create", json!({})).unwrap();
        let made = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "scale": "1:1", "position_mm": [150, 150]})).unwrap();
        let base = solidcraft_engine::doc::ids::decode(made["view"].as_str().unwrap()).unwrap();
        let made_right = h.app.run("drawing.view.projected", json!({"parent": made["view"], "side": "right"})).unwrap();
        let right = solidcraft_engine::doc::ids::decode(made_right["view"].as_str().unwrap()).unwrap();
        h.frames(4);

        // Projected views do not expose base-view orientation buttons.
        edit(&mut h.app, right, egui::pos2(400.0, 300.0));
        h.frames(4);
        assert!(crate::scenario::rect_of("drawing:edit:orientation:front").is_none());
        h.step(&json!({"widget": "Cancel"})).unwrap();
        h.frames(2);

        let base_dir = |h: &Harness, id: u64| {
            let drawing = h.app.session.drawing("drawing.inspect").unwrap();
            let ViewKind::Base { view, .. } = drawing.view(id).unwrap().kind else { panic!("expected base view") };
            view
        };
        let click_target = |h: &mut Harness, target: &str| {
            let center = crate::scenario::rect_of(target).unwrap_or_else(|| panic!("missing target {target}")).center();
            h.step(&json!({"click":[center.x, center.y]})).unwrap();
            h.frames(3);
        };

        let before_right_basis = h.app.session.drawing("drawing.inspect").unwrap().resolve_view(right).unwrap().basis;
        let steps_before = h.app.session.undo.len();

        edit(&mut h.app, base, egui::pos2(400.0, 300.0));
        h.frames(4);
        click_target(&mut h, "drawing:edit:orientation:top");
        assert_eq!(base_dir(&h, base), ViewDirection::Named(NamedView::Top), "Top takes effect on the click");
        click_target(&mut h, "drawing:edit:orientation:bottom");
        assert_eq!(base_dir(&h, base), ViewDirection::Named(NamedView::Bottom));
        click_target(&mut h, "drawing:edit:orientation:iso_back_left");
        assert_eq!(base_dir(&h, base), ViewDirection::Named(NamedView::IsoBackLeft), "isometric takes effect on the click");
        click_target(&mut h, "drawing:edit:angle:90");
        assert_eq!(base_dir(&h, base), ViewDirection::rotated(NamedView::IsoBackLeft, 90.0));
        let after_right_basis = h.app.session.drawing("drawing.inspect").unwrap().resolve_view(right).unwrap().basis;
        assert_ne!(after_right_basis, before_right_basis, "projected view follows the new base orientation");

        // Each chip is its own undo step; OK after undo writes nothing back.
        h.app.run("edit.undo", json!({})).unwrap();
        h.frames(3);
        assert_eq!(base_dir(&h, base), ViewDirection::Named(NamedView::IsoBackLeft));
        h.app.run("edit.undo", json!({})).unwrap();
        h.app.run("edit.undo", json!({})).unwrap();
        h.app.run("edit.undo", json!({})).unwrap();
        h.frames(3);
        assert_eq!(base_dir(&h, base), ViewDirection::Named(NamedView::Front));
        h.step(&json!({"widget": "OK"})).unwrap();
        h.frames(2);
        assert_eq!(base_dir(&h, base), ViewDirection::Named(NamedView::Front));
        assert_eq!(h.app.session.undo.len(), steps_before);

        // A custom oblique Looking direction is preserved unless a named orientation is picked.
        let custom = Looking { direction: [1.0, 2.0, 3.0], up: [0.0, 0.0, 1.0], origin: [0.0, 0.0, 0.0] };
        let custom_made =
            h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "view": custom, "scale": "1:1", "position_mm": [260, 150]})).unwrap();
        let custom_id = solidcraft_engine::doc::ids::decode(custom_made["view"].as_str().unwrap()).unwrap();
        h.frames(3);
        let steps_custom = h.app.session.undo.len();
        edit(&mut h.app, custom_id, egui::pos2(400.0, 300.0));
        h.frames(4);
        h.step(&json!({"widget": "OK"})).unwrap();
        h.frames(2);
        assert_eq!(base_dir(&h, custom_id), ViewDirection::Looking(custom));
        assert_eq!(h.app.session.undo.len(), steps_custom);

        edit(&mut h.app, custom_id, egui::pos2(400.0, 300.0));
        h.frames(4);
        click_target(&mut h, "drawing:edit:orientation:top");
        assert_eq!(base_dir(&h, custom_id), ViewDirection::Named(NamedView::Top), "a named chip replaces a custom direction on the click");
        h.step(&json!({"widget": "OK"})).unwrap();
        h.frames(2);
        assert_eq!(base_dir(&h, custom_id), ViewDirection::Named(NamedView::Top));
    }
    #[test]
    fn workspace_redo_keeps_model_and_drawing_histories_separate() {
        let mut h = Harness::new();
        let drawing = drawing_with_a_view(&mut h);
        crate::workspace::enter(&mut h.app, "design").unwrap();
        assert!(!active(&h.app));
        assert_eq!(h.app.session.open_drawing, drawing, "leaving Drawing keeps the drawing open");
        h.app.run("solid.box", serde_json::json!({"length":5,"width":5,"height":5})).unwrap();
        let features = h.app.session.doc.features.len();
        crate::workspace::enter(&mut h.app, "drawing").unwrap();
        assert_eq!(h.app.session.open_drawing, drawing, "the same drawing");
        let views = |h: &Harness| h.app.session.drawing("test").unwrap().views.len();
        assert_eq!(views(&h), 1);
        h.app.run("edit.undo", serde_json::json!({})).unwrap();
        assert_eq!(views(&h), 0, "undo in Drawing takes back the drawing's step");
        assert_eq!(h.app.session.doc.features.len(), features, "and not the model's");
        crate::workspace::enter(&mut h.app, "render").unwrap();
        assert_eq!(h.app.session.open_drawing, drawing, "Render leaves Drawing the same way");
        crate::workspace::enter(&mut h.app, "design").unwrap();
        h.app.run("edit.undo", serde_json::json!({})).unwrap();
        assert_eq!(h.app.session.doc.features.len(), features - 1, "undo in Design takes back the model's step");
        assert_eq!(views(&h), 0, "and leaves the drawing's alone");
        h.app.run("edit.redo", serde_json::json!({})).unwrap();
        assert_eq!(h.app.session.doc.features.len(), features);
        assert_eq!(views(&h), 0);
        crate::workspace::enter(&mut h.app, "drawing").unwrap();
        h.app.run("edit.redo", serde_json::json!({})).unwrap();
        assert_eq!(views(&h), 1);
        assert_eq!(h.app.session.doc.features.len(), features);
        assert_eq!(h.app.session.open_drawing, drawing);
    }

    /// The title block menus name every block a sheet can name (GOST's too), send that name, and call anything
    /// else Custom.
    #[test]
    fn the_title_block_menus_name_the_gost_blocks() {
        use solidcraft_engine::doc::drawing::{gost, template};
        assert_eq!(panels::block_label(Some(&gost::form_1(true))), tr!("ui.drawing_panel.gost_form_1_assembly"));
        assert_eq!(panels::block_label(Some(&gost::form_2())), tr!("ui.drawing_panel.gost_form_2"));
        assert_eq!(panels::block_label(Some(&gost::form_2a())), tr!("ui.drawing_panel.gost_form_2a"));
        assert_eq!(panels::block_label(None), tr!("ui.drawing_panel.none"));
        let mut own = gost::form_1(false);
        own.cells.pop();
        assert_eq!(panels::block_label(Some(&own)), tr!("ui.graphics_custom"));
        // Add Sheet: inherit sends nothing, each named block its name, and the last choice none.
        assert_eq!(panels::add_sheet_block(0), None);
        for (index, name) in template::BLOCK_NAMES.iter().enumerate() {
            let sent = panels::add_sheet_block(index + 1);
            assert_eq!(sent, Some(serde_json::json!(name)), "{name}");
            assert_ne!(panels::block_label(template::named_block(name).as_ref()), tr!("ui.graphics_custom"), "{name}");
        }
        assert_eq!(panels::add_sheet_block(template::BLOCK_NAMES.len() + 1), Some(serde_json::Value::Null));
    }
}
