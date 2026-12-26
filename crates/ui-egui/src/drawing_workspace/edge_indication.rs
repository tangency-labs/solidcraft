//! The Drawing workspace's Edge Indication tool, and a placed one's card (#37705).
//!
//! The tool picks an edge of a view with the drawing tools' shared pick ([`edge_pick`]), then shows
//! the symbol under the pointer as the sheet will draw it, its leader on that edge, and the next
//! click places it with `drawing.edge_indication.add`. The card's fields say what is asked of the
//! edge and stay as they are for the next one, so the tool goes on until Esc or Finish; Esc drops
//! the pick first. While a field is refused the card says why and nothing is shown or placed.
//!
//! A placed one's card has the same fields and its edge, which can be picked again. Apply and OK
//! send what changed through `drawing.edge_indication.edit`, one undo step; the symbol is moved by
//! dragging it, as every annotation is.
use serde_json::{Map, Value, json};
use solidcraft_engine::doc::drawing::edge_indication::EdgeIndication;
use solidcraft_engine::doc::ids;
use solidcraft_engine::drawing_scene::edge_indication::{preview_scene, unsupported_view};
use solidcraft_engine::geom::edge_indication::{self as geom, Direction, Indication, Limits, Sign};
use solidcraft_kernel::api::record::Vec2;
use solidcraft_theme::Tokens;

use super::{close_panel, edge_pick, panels::Tool};
use crate::{
    SolveApp,
    drawing_edge_indication_tool_panel::{self, Rows},
    drawing_sheet_page::{Marks, OnScreen},
    ui_kit::Action,
};

/// How finely a preview's letters are flattened, on paper, as the Note tool's are.
const PREVIEW_TOLERANCE_MM: f64 = 0.01;

/// What the card's fields hold, as typed.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Fields {
    /// The row of Allowance: one limit of each [`Sign`] in [`SIGNS`]'s order, then two limits.
    pub(crate) allowance: usize,
    pub(crate) size: String,
    pub(crate) upper: String,
    pub(crate) lower: String,
    /// The row of Direction: either way, then [`DIRECTIONS`].
    pub(crate) direction: usize,
    pub(crate) all_round: bool,
}

const SIGNS: [Sign; 3] = [Sign::Plus, Sign::Minus, Sign::Either];
const DIRECTIONS: [Direction; 2] = [Direction::Horizontal, Direction::Vertical];
/// Allowance's row for two limits.
pub(crate) const TWO: usize = SIGNS.len();

impl Default for Fields {
    fn default() -> Self {
        Fields { allowance: 0, size: "0.3".into(), upper: "0.3".into(), lower: "0.1".into(), direction: 0, all_round: false }
    }
}

impl Fields {
    fn of(indication: &Indication) -> Self {
        let mut fields = Fields {
            direction: indication.direction.and_then(|of| DIRECTIONS.iter().position(|one| *one == of)).map_or(0, |at| at + 1),
            all_round: indication.all_round,
            ..Fields::default()
        };
        match indication.limits {
            Limits::One { sign, size_mm } => {
                fields.allowance = SIGNS.iter().position(|one| *one == sign).unwrap_or_default();
                fields.size = size_mm.to_string();
            }
            Limits::Two { upper_mm, lower_mm } => {
                (fields.allowance, fields.upper, fields.lower) = (TWO, upper_mm.to_string(), lower_mm.to_string());
            }
        }
        fields
    }

    /// The indication the fields make, or why they make none, in the card's words.
    fn indication(&self) -> Result<Indication, String> {
        let typed = super::parts_list::millimetres;
        let limits = match SIGNS.get(self.allowance) {
            Some(sign) => Limits::One { sign: *sign, size_mm: typed(&self.size)? },
            None => Limits::Two { upper_mm: typed(&self.upper)?, lower_mm: typed(&self.lower)? },
        };
        let direction = self.direction.checked_sub(1).and_then(|at| DIRECTIONS.get(at)).copied();
        let indication = Indication { limits, direction, all_round: self.all_round };
        indication.validate().map_err(|why| match (why.0, limits) {
            // Two limits carry their own signs; one takes its sign from Allowance.
            (geom::OUT_OF_RANGE, Limits::Two { .. }) => tr!("ui.drawing_edge_indication.two_out_of_range").to_owned(),
            (why, _) => reason(why),
        })?;
        Ok(indication)
    }
}

/// Why a limit is refused, in the card's words; any other refusal in the engine's.
fn reason(why: &str) -> String {
    match why {
        geom::OUT_OF_RANGE => tr!("ui.drawing_edge_indication.out_of_range").to_owned(),
        geom::OUT_OF_ORDER => tr!("ui.drawing_edge_indication.out_of_order").to_owned(),
        geom::ROUNDS_TO_ZERO => tr!("ui.drawing_edge_indication.rounds_to_zero").to_owned(),
        geom::ROUND_TO_SAME => tr!("ui.drawing_edge_indication.round_to_same").to_owned(),
        _ => crate::i18n::tr_diagnostic(why),
    }
}

/// The edge picked, on one sheet as of one revision of the design: a moved view or an undo drops it.
#[derive(Clone)]
struct Pick {
    sheet: u64,
    revision: u64,
    view: u64,
    picked: edge_pick::Picked,
}

impl Pick {
    /// Whether `other` is the same edge as it stands: of the same view, at the same revision.
    fn is(&self, other: &Pick) -> bool {
        let named = |pick: &Pick| (pick.sheet, pick.revision, pick.view);
        let (one, two) = (&self.picked, &other.picked);
        named(self) == named(other) && (&one.body, &one.of, &one.path) == (&two.body, &two.of, &two.path)
    }
}

#[derive(Default)]
pub(super) struct Draft {
    /// The placed one whose values the fields were filled from, and those values: an undo that
    /// changes them fills the fields again. None while placing.
    filled_from: Option<EdgeIndication>,
    fields: Fields,
    edge: Option<Pick>,
    /// A placed one's edge is being picked again: the next click on its view takes it.
    repick: bool,
    shown: Option<Shown>,
    /// Why the drawing can't write what the fields say, as the preview found at a revision of the
    /// design.
    refused: Option<(Fields, u64, String)>,
    /// Why a placed one's edge isn't found, as read at a revision of the design.
    lost: Option<(u64, Option<String>)>,
}

impl Draft {
    /// Whether the next click on a view's edge picks it.
    fn picking(&self) -> bool {
        self.repick || (self.filled_from.is_none() && self.edge.is_none())
    }
}

/// The preview last drawn, for the edge, the fields and the place it was drawn for: drawn again once
/// one of them differs, or while a text waits for a font (no marks).
struct Shown {
    edge: Pick,
    fields: Fields,
    at: Vec2,
    marks: Option<Marks>,
}

/// Whether the tool or a placed one's card is open: it shades the edge picked.
pub(crate) fn open(app: &SolveApp) -> bool {
    matches!(app.drawing_workspace.options, Some(Tool::EdgeIndication(_)))
}

/// Whether the sheet's clicks are the tool's: while placing, and while a placed one's edge is
/// picked again.
pub(crate) fn takes_clicks(app: &SolveApp) -> bool {
    match app.drawing_workspace.options {
        Some(Tool::EdgeIndication(None)) => true,
        Some(Tool::EdgeIndication(Some(_))) => app.drawing_workspace.edge_indication.as_ref().is_some_and(|draft| draft.repick),
        _ => false,
    }
}

/// Drops the picked edge, or the wait for one, and keeps the tool: the first Esc, as in the other
/// drawing tools. Whether there was one.
pub(crate) fn clear_picks(app: &mut SolveApp) -> bool {
    let placing = app.drawing_workspace.options == Some(Tool::EdgeIndication(None));
    app.drawing_workspace.edge_indication.as_mut().is_some_and(|draft| {
        let waiting = std::mem::take(&mut draft.repick);
        (placing && draft.edge.take().is_some()) || waiting
    })
}

/// The card: while placing (`selected` none) the edge picked, the fields and what the next click
/// does, then Finish (D08); a placed one's has Cancel, Apply and OK.
pub(super) fn card(app: &mut SolveApp, ctx: &egui::Context, selected: Option<u64>) {
    let placed = selected.map(|id| app.session.drawing("drawing.inspect").ok().and_then(|drawing| drawing.edge_indication(id).cloned()));
    let Some(placed) = placed.map_or(Some(None), |found| found.map(Some)) else {
        // An undo took it away.
        close_panel(app);
        return;
    };
    let mut draft = app.drawing_workspace.edge_indication.take().unwrap_or_default();
    if draft.filled_from != placed {
        draft = placed.as_ref().map_or_else(Draft::default, |placed| Draft {
            fields: Fields::of(&placed.indication),
            filled_from: Some(placed.clone()),
            ..Draft::default()
        });
    }
    let revision = app.session.revision;
    draft.edge = draft.edge.take().filter(|edge| edge.revision == revision);
    let refused = draft.fields.indication().err().or_else(|| {
        let (fields, at, why) = draft.refused.as_ref()?;
        (*fields == draft.fields && *at == revision).then(|| why.clone())
    });
    if let Some(placed) = placed.as_ref().filter(|_| draft.lost.as_ref().is_none_or(|(at, _)| *at != revision)) {
        draft.lost = Some((revision, lost(app, placed.id)));
    }
    // A lost edge says so until another is picked.
    let lost = draft.lost.as_ref().filter(|_| draft.edge.is_none()).and_then(|(_, why)| why.clone());
    let picked = draft.edge.as_ref().map(|edge| edge.picked.body.as_str()).or(placed.as_ref().map(|placed| placed.edge.body.as_str()));
    let step = match (&placed, draft.edge.is_some()) {
        (None, false) => Some("ui.drawing_edge_indication.pick"),
        // While the fields are refused a click places nothing: the card says why instead.
        (None, true) => refused.is_none().then_some("ui.drawing_edge_indication.place"),
        (Some(_), _) => draft.repick.then_some("ui.drawing_edge_indication.pick_again"),
    };
    let rows = Rows { edge: picked, picking: draft.picking(), lost: lost.as_deref(), fields: &mut draft.fields, refused: refused.as_deref(), step };
    let answer = drawing_edge_indication_tool_panel::card(app, ctx, placed.is_none(), rows);
    if answer.pick {
        // While placing, the next click picks as soon as no edge is.
        draft.repick = placed.is_some();
        draft.edge = None;
    }
    app.drawing_workspace.edge_indication = Some(draft);
    match (answer.action, placed) {
        // Esc typed in one of the card's fields reaches the card alone: it drops the pick first too.
        (Some(Action::Cancel), _) if app.esc_handled && clear_picks(app) => {}
        (Some(Action::Cancel), _) | (Some(Action::Ok), None) => {
            close_panel(app);
        }
        (Some(action @ (Action::Ok | Action::Apply)), Some(placed)) if save(app, &placed) && action == Action::Ok => {
            close_panel(app);
        }
        _ => {}
    }
}

/// Why the edge of indication `id` isn't found, as `drawing.edge_indication.inspect` says it.
fn lost(app: &mut SolveApp, id: u64) -> Option<String> {
    let read = app.run("drawing.edge_indication.inspect", json!({"edge_indication": ids::encode(id)})).ok()?;
    let why = read["attention"].get(0)?.as_str()?;
    (read["status"] != "ok").then(|| crate::i18n::tr_diagnostic(why))
}

/// Sends what the card changed on `placed`, one undo step; nothing when nothing did. Whether it is
/// saved: a refusal goes on the status line in the engine's words and leaves the card open.
fn save(app: &mut SolveApp, placed: &EdgeIndication) -> bool {
    let Some(draft) = app.drawing_workspace.edge_indication.as_ref() else { return false };
    let Ok(indication) = draft.fields.indication() else { return false };
    let mut set = Map::new();
    if indication != placed.indication {
        set.insert("indication".into(), json!(indication));
    }
    if let Some(edge) = &draft.edge {
        set.insert("edge".into(), edge.picked.edge());
    }
    if set.is_empty() {
        return true;
    }
    run(app, "drawing.edge_indication.edit", json!({"edge_indication": ids::encode(placed.id), "set": set}))
}

fn run(app: &mut SolveApp, command: &str, params: Value) -> bool {
    match app.run(command, params) {
        Ok(_) => true,
        Err(error) => {
            app.set_status(error, true);
            false
        }
    }
}

/// The tool at paper point `point` of sheet `sheet`: a click within `band` millimetres of an edge of
/// a drawn view picks it, and while placing the next click places the symbol there. The edge a click
/// would pick, and the one picked, are shaded. A curved face's outline is no edge, so the tool
/// passes over it.
pub(crate) fn on_sheet(app: &mut SolveApp, painter: &egui::Painter, at: OnScreen, sheet: u64, point: Vec2, band: f64, clicked: bool) {
    let revision = app.session.revision;
    let mut draft = app.drawing_workspace.edge_indication.take().unwrap_or_default();
    draft.edge = draft.edge.take().filter(|edge| edge.sheet == sheet && edge.revision == revision);
    // An edge picked again stays in its view, which the symbol is placed in.
    let home = draft.filled_from.as_ref().map(|placed| placed.view);
    let wanted = |view: u64, picked: &edge_pick::Picked| !picked.is_outline() && home.is_none_or(|home| home == view);
    let edge = draft.edge.clone();
    if clicked && draft.picking() {
        match edge_pick::pick(app, sheet, point, band, true) {
            Ok(Some((view, picked))) if wanted(view, &picked) => match unsupported(app, view) {
                Some(why) => app.set_status(crate::i18n::tr_diagnostic(&why), true),
                None => {
                    draft.edge = Some(Pick { sheet, revision, view, picked });
                    draft.repick = false;
                }
            },
            Ok(Some((view, _))) if home.is_some_and(|home| home != view) => {
                app.set_status(tr!("ui.drawing_edge_indication.other_view").to_owned(), true);
            }
            Ok(_) => {}
            Err(error) => app.set_status(error, true),
        }
    }
    let hovered = edge_pick::hovered(app, at, sheet, point, band, draft.picking())
        .filter(|(view, picked)| wanted(*view, picked) && unsupported(app, *view).is_none());
    if let Some((_, picked)) = &hovered {
        edge_pick::paint_pick(painter, at, picked.shape, &picked.stroke);
    }
    if let Some(edge) = &draft.edge {
        edge_pick::paint_pick(painter, at, edge.picked.shape, &edge.picked.stroke);
    }
    // The click that picked the edge places nothing.
    if let (Some(edge), None) = (edge, home) {
        preview(app, painter, at, &mut draft, &edge, point);
        if clicked && place(app, &draft.fields, &edge, point) {
            // The next click picks again; the fields stay.
            (draft.edge, draft.shown) = (None, None);
        }
    }
    app.drawing_workspace.edge_indication = Some(draft);
}

/// Why `view` takes no edge indications, if it takes none: said as one of its edges is clicked, not
/// once the symbol is placed.
fn unsupported(app: &SolveApp, view: u64) -> Option<String> {
    unsupported_view(app.session.drawing("drawing.inspect").ok()?, view)
}

/// The preview shown under the pointer, for tests.
#[cfg(test)]
pub(crate) fn previewed(app: &SolveApp) -> Option<&Marks> {
    app.drawing_workspace.edge_indication.as_ref()?.shown.as_ref()?.marks.as_ref()
}

/// Shows the symbol with its corner at `point`, drawn as the sheet will draw it, its leader too:
/// once for each place the pointer rests, since the leader and the side it leaves on follow it.
fn preview(app: &SolveApp, painter: &egui::Painter, at: OnScreen, draft: &mut Draft, edge: &Pick, point: Vec2) {
    use solidcraft_engine::geom::Vec2Geom as _;
    let same = |shown: &Shown| {
        let still = shown.at.dist(point) * edge_pick::at_scale(at) <= edge_pick::RELAYOUT_PX;
        still && shown.marks.is_some() && shown.fields == draft.fields && shown.edge.is(edge)
    };
    let (fields, revision) = (draft.fields.clone(), app.session.revision);
    if draft.refused.as_ref().is_some_and(|(refused, at, _)| *refused == fields && *at == revision) {
        return;
    }
    if !draft.shown.as_ref().is_some_and(same) {
        (draft.shown, draft.refused) = (None, None);
        let Ok(indication) = fields.indication() else { return };
        let centre = app.session.drawing("drawing.inspect").ok().and_then(|drawing| drawing.view_centre(edge.view).ok());
        let (Some(centre), Some(reference)) = (centre, edge.picked.reference(app)) else { return };
        let record = EdgeIndication { id: 0, view: edge.view, edge: reference, along: None, at: (point - centre).into(), indication };
        match preview_scene(&app.session, &record) {
            Ok(scene) => {
                if scene.is_none() {
                    painter.ctx().request_repaint();
                }
                let marks = scene.map(|scene| Marks::of(&scene, 0, PREVIEW_TOLERANCE_MM));
                draft.shown = Some(Shown { edge: edge.clone(), fields, at: point, marks });
            }
            // The card says why; it was drawn before the sheet.
            Err(why) => {
                draft.refused = Some((fields, revision, reason(&why)));
                painter.ctx().request_repaint();
            }
        }
    }
    if let Some(Shown { at: drawn_at, marks: Some(marks), .. }) = &draft.shown {
        at.paint_preview(painter, marks, point - *drawn_at, Tokens::get().accent);
    }
}

/// Adds the indication the fields make on `edge`, its corner at paper point `point`. Whether it was
/// added: fields the card refuses add nothing, and the engine's refusal goes on the status line.
fn place(app: &mut SolveApp, fields: &Fields, edge: &Pick, point: Vec2) -> bool {
    let Ok(indication) = fields.indication() else { return false };
    let centre = app.session.drawing("drawing.inspect").ok().and_then(|drawing| drawing.view_centre(edge.view).ok());
    let Some(centre) = centre else { return false };
    // On paper, from the view's centre, so it moves with the view.
    let at = point - centre;
    let params = json!({"view": ids::encode(edge.view), "edge": edge.picked.edge(), "at": [at.x, at.y], "indication": indication});
    run(app, "drawing.edge_indication.add", params)
}
