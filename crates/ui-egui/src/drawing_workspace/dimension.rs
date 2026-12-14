//! The Drawing workspace's Dimension tool, as the sketch's: pick one edge of a view for its length,
//! or a circle's or an arc's radius or diameter; pick a second for the distance between the two, or
//! the angle between two lines that aren't parallel. A curved face seen side on shows no circle: one
//! of its two outline lines, or both, gives a cylinder's diameter, a cone's included angle or a
//! sphere's SØ or SR, by the surface the face lies on in the model. The outline of only part of a
//! cylinder, such as a rounded corner, has no diameter: picked with another outline it gives the
//! distance between them. An outline of any other surface, such as a torus, has no size of its own
//! and is not picked, with a reason. Once the picks say what it measures, the
//! dimension follows the pointer until a click on the sheet, or Enter, places it, horizontal, vertical or
//! aligned by where the pointer is ([`linear_axis`], the sketch tool's rule) and
//! an angle in the sector the pointer is in ([`in_sector`]). A click on another
//! edge of the same view while one is picked takes it as the second pick. A first click on a
//! pitch circle, nearer than the model line there or as near, picks the circle alone, for its
//! diameter, the PCD ([`pitch_at`]).
//!
//! A drawing's dimensions are reference dimensions: each measures the view as it shows the model
//! and never drives it. The preview is `drawing.dimension.add` itself, dry run with the pointer as
//! its place (`line_through_mm`, or a radius's or a sphere's `text_to_mm`), so it is laid out as the placed one will be; the click adds the
//! same thing, and Enter adds it where the preview is ([`place_preview`]). Esc drops the picks, then leaves the tool,
//! through the workspace's own Esc.
use cad_geom::det::DetMath;
use cad_values::{Seg2, Vec2};
use serde_json::{Value, json};
use solidcraft_engine::sketch::{LinearAxis, in_sector, linear_axis};
use solidcraft_engine::{
    doc::{drawing::dimension::RoundFace, ids},
    geom::{Seg2Geom, Vec2Geom},
};
use solidcraft_theme::Tokens;

use super::close_panel;
use super::edge_pick::{Picked, RELAYOUT_PX, Shape, at_scale, hovered, paint_pick, pick, with_outline};
use crate::{
    SolveApp,
    drawing_sheet_page::OnScreen,
    ui_kit::{self, Button},
};

const COMMAND: &str = "drawing.dimension.add";
/// How finely a preview's curves and letters are flattened, on paper: finer than the sheet needs at
/// any zoom it shows a dimension being placed at.
const PREVIEW_TOLERANCE_MM: f64 = 0.01;
/// Two lines whose directions' cross product is under this are parallel.
const PARALLEL: f64 = 1e-6;

/// The tool's picks and its preview, on one sheet as of one revision of the design.
pub(super) struct Draft {
    sheet: u64,
    revision: u64,
    view: u64,
    picks: Vec<Picked>,
    /// A straight edge picked alone makes the body's overall width or height, rounded corners
    /// included, not the edge's own length: set by a double-click on the edge or the panel's option.
    overall: bool,
    preview: Option<Preview>,
}

/// A pitch circle picked, beside [`Draft`], which picks model lines: the tool makes the circle's
/// diameter, its PCD, alone, so the next click places it ([`pitch_at`]).
pub(super) struct PitchDraft {
    sheet: u64,
    revision: u64,
    view: u64,
    circle: u64,
    /// Its round strokes on paper, as the sheet drew them when it was picked.
    stroke: Vec<Seg2>,
    preview: Option<Preview>,
}

impl PitchDraft {
    /// What `drawing.dimension.add` takes for it with its text at `at`: where the pointer is, its
    /// leader turned to it, as a radius's is.
    fn params(&self, at: Vec2) -> Value {
        json!({"view": ids::encode(self.view), "kind": {"pitch": {"circle": ids::encode(self.circle)}}, "text_to_mm": [at.x, at.y]})
    }
}

/// How much farther than the model line under the pointer a pitch circle may be and still be
/// picked instead, on paper: a tie goes to the circle, drawn over the holes' lines it goes through.
const PITCH_TIE_MM: f64 = 0.05;

/// The pitch circle a click at `point` takes instead of the model line there (`line`, its stroke):
/// the one under the pointer, when it is no farther than the line, give or take [`PITCH_TIE_MM`].
fn pitch_at(app: &mut SolveApp, sheet: u64, point: Vec2, band: f64, line: Option<&[Seg2]>) -> Option<PitchDraft> {
    let hit = solidcraft_engine::drawing_scene::centre_at(&mut app.session, sheet, point, band).ok().flatten()?;
    let off = |seg: &Seg2| seg.point_at(seg.closest_param(point)).dist(point);
    let to_line = line.map_or(f64::INFINITY, |stroke| stroke.iter().map(off).fold(f64::INFINITY, f64::min));
    if hit.distance_mm > to_line + PITCH_TIE_MM {
        return None;
    }
    Some(PitchDraft { sheet, revision: app.session.revision, view: hit.view, circle: hit.circle, stroke: hit.path, preview: None })
}

/// The pitch circle shaded under the pointer before the first pick, kept while the pointer rests
/// there and the sheet is as drawn, as [`hovered`] keeps the line.
pub(super) struct PitchHover {
    sheet: u64,
    revision: u64,
    drawn: u64,
    at: Vec2,
    circle: PitchDraft,
}

/// The round strokes of the pitch circle a first click at `point` would pick ([`pitch_at`]), looked
/// up once for each place the pointer rests. A miss isn't kept, as [`hovered`] keeps none.
fn hovered_pitch(app: &mut SolveApp, at: OnScreen, sheet: u64, point: Vec2, band: f64, line: Option<&[Seg2]>) -> Option<Vec<Seg2>> {
    let revision = app.session.revision;
    let drawn = solidcraft_engine::drawing_scene::drawn_serial(&app.session);
    let kept = app
        .drawing_workspace
        .pitch_hover
        .take()
        .filter(|h| h.sheet == sheet && h.revision == revision && h.drawn == drawn && h.at.dist(point) * at_scale(at) <= RELAYOUT_PX);
    let hover = kept.or_else(|| pitch_at(app, sheet, point, band, line).map(|circle| PitchHover { sheet, revision, drawn, at: point, circle }))?;
    let stroke = hover.circle.stroke.clone();
    app.drawing_workspace.pitch_hover = Some(hover);
    Some(stroke)
}

/// The pitch circle picked, shaded with its dimension following the pointer: placed by a click
/// (`clicked`) where the engine takes it, else kept, with the status bar saying why.
fn on_pitch(app: &mut SolveApp, painter: &egui::Painter, at: OnScreen, point: Vec2, clicked: bool, mut pitch: PitchDraft) -> Option<PitchDraft> {
    // `run` puts a refusal's reason in the status bar itself.
    if clicked && app.run(COMMAND, pitch.params(point)).is_ok() {
        return None;
    }
    if pitch.preview.as_ref().is_none_or(|p| p.at.dist(point) * at_scale(at) > RELAYOUT_PX) {
        pitch.preview = Some(laid_out(app, &pitch.params(point), point));
    }
    paint_pick(painter, at, Shape::Other, &pitch.stroke);
    if let Some(marks) = pitch.preview.as_ref().and_then(|p| p.marks.as_ref()) {
        at.paint_preview(painter, marks, Vec2::ZERO, Tokens::get().accent);
    }
    painter.ctx().request_repaint();
    Some(pitch)
}

/// What the pointer did on the sheet this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Clicks {
    /// A click that isn't the second of a double-click.
    pub clicked: bool,
    /// A double-click.
    pub double: bool,
}

impl Clicks {
    /// The frame's clicks from egui's two answers. A user's double-click is two frames: the first
    /// click only `clicked`, the second `clicked` and `double_clicked` both, which is the
    /// double-click alone, not another click for the tool to place something with.
    pub(crate) fn of_frame(clicked: bool, double_clicked: bool) -> Clicks {
        Clicks { clicked: clicked && !double_clicked, double: double_clicked }
    }

    /// Whether this frame offers the overall size option (a hint at the panel's checkbox): a
    /// double-click, on a draft that offers it, on the edge it picked (`on_picked_edge` is only asked
    /// when the rest holds). It sets nothing.
    pub(crate) fn offers_overall(self, offers: bool, on_picked_edge: impl FnOnce() -> bool) -> bool {
        self.double && offers && on_picked_edge()
    }
}

impl Draft {
    /// Whether the picks are one straight edge along the view's width or height, the only thing an
    /// overall size is asked of: a slanted edge is not offered it, since it would measure the edge.
    fn offers_overall(&self) -> bool {
        matches!(self.picks.as_slice(), [one] if matches!(one.on_view(), Shape::Straight([a, b]) if overall_direction(a, b).is_some()))
    }

    /// Whether the picks are one outline of part of a cylinder (a fillet's quarter round), which
    /// has no size alone: past its ends it waits for a second line to measure to (#27328). Beside
    /// it, where it shows its own length (#23177), a preview shows instead.
    fn waits_for_second(&self) -> bool {
        !self.overall && self.preview.is_none() && matches!(self.picks.as_slice(), [one] if one.is_part_of_cylinder())
    }

    /// Asks for the body's overall size (or the edge's own length) when [`Draft::offers_overall`].
    fn set_overall(&mut self, on: bool) {
        if self.offers_overall() {
            self.overall = on;
            self.preview = None;
        }
    }
}

/// Sets the open draft's overall size option, as the panel's checkbox does. Whether the draft offers it.
pub(crate) fn set_overall(app: &mut SolveApp, on: bool) -> bool {
    app.drawing_workspace.dimension.as_mut().is_some_and(|draft| {
        draft.set_overall(on);
        draft.offers_overall()
    })
}

/// The dimension the picks make with the pointer at `at`, drawn as it will be placed.
struct Preview {
    at: Vec2,
    /// The dimension alone on its sheet, as the sheet will draw it once placed.
    marks: Option<crate::drawing_sheet_page::Marks>,
    /// Why the engine won't place it here, when it won't (#20181): the panel says so before the
    /// click, where the preview would otherwise just be missing.
    refused: Option<String>,
}

/// A picked stroke [`shape_of`](super::edge_pick::shape_of) finds neither straight nor round, as round when the engine measures
/// its radius in `view` all the same: the end of a variable fillet (#26625) keeps to the circle its
/// ends and end directions give only within the tolerance the engine reads that circle to, not the
/// millionth a stroke is held to on paper. The radius is added on a copy of the session, as the
/// preview is ([`preview`]), so nothing is added, and nothing the session counts or records (usage,
/// the crash journal, an edit about to start) sees it. Its centre on paper is [`stroke_centre`]'s:
/// it only tells which way a dimension between two centres runs.
fn measured_round(app: &SolveApp, view: u64, picked: &Picked) -> Option<Shape> {
    let params = json!({"view": ids::encode(view), "kind": {"radial": {"edge": picked.edge()}}});
    app.session.scratch().execute(COMMAND, &params).ok()?;
    stroke_centre(&picked.stroke).map(Shape::Round)
}

/// The centre on paper of the circle through a stroke's start, a point in its middle and its end,
/// as the engine finds an edge's centre (`edge_circle`). The middle point is where the middle
/// piece starts, a point the view drew on the curve, or the middle of a stroke drawn as one piece
/// (a spline the view keeps as one Bézier). `None` for a stroke whose three points lie on one line.
fn stroke_centre(stroke: &[Seg2]) -> Option<Vec2> {
    let (first, last) = (stroke.first()?.point_at(0.0), stroke.last()?.point_at(1.0));
    let middle = match stroke {
        [only] => only.point_at(0.5),
        _ => stroke.get(stroke.len() / 2)?.point_at(0.0),
    };
    solidcraft_kernel::planar::circumcentre(first.into(), middle.into(), last.into()).map(Into::into)
}

/// A linear dimension's direction as `drawing.dimension.add` takes it, square to a line running
/// along `dir`: horizontal or vertical when that is one, else along it.
fn across(dir: Vec2) -> Value {
    let n = dir.perp();
    if n.y.abs() <= PARALLEL * n.len() {
        json!("horizontal")
    } else if n.x.abs() <= PARALLEL * n.len() {
        json!("vertical")
    } else {
        json!({"along": [n.x, n.y]})
    }
}

fn axis_name(axis: LinearAxis) -> &'static str {
    match axis {
        LinearAxis::Aligned => "aligned",
        LinearAxis::Horizontal => "horizontal",
        LinearAxis::Vertical => "vertical",
    }
}

/// Where two lines meet on paper, and the smaller angle between them there as the layout draws it
/// (the first ray and the sweep): the frame [`in_sector`] tests the pointer against.
fn smaller_angle(a: [Vec2; 2], b: [Vec2; 2]) -> Option<(Vec2, Vec2, f64)> {
    let (da, db) = ((a[1] - a[0]).normalized()?, (b[1] - b[0]).normalized()?);
    let turn = da.perp().dot(db);
    if turn.abs() < PARALLEL {
        return None;
    }
    let vertex = a[0] + da * ((b[0] - a[0]).perp().dot(db) / turn);
    let ray = |p: Vec2, q: Vec2| (if p.dist(vertex) >= q.dist(vertex) { p } else { q } - vertex).normalized();
    let (from_a, from_b) = (ray(a[0], a[1]).unwrap_or(da), ray(b[0], b[1]).unwrap_or(db));
    let from_b = if from_a.dot(from_b) < 0.0 { -from_b } else { from_b };
    let cross = from_a.perp().dot(from_b);
    let d0 = if cross >= 0.0 { from_a } else { from_b };
    Some((vertex, d0, cross.abs().det_atan2(from_a.dot(from_b))))
}

/// The `kind` of `drawing.dimension.add` the picks make with the pointer at `at`, as the sketch's
/// Dimension tool reads the same picks: one line its length, one circle or arc its size, two lines
/// the angle between them or, parallel, the distance across them, a line and a circle from the line
/// to the centre, two circles between their centres. A curve round only on paper has no centre
/// ([`Picked::has_centre`]), so it measures only alone. Outlines are measured by [`outline_kind`].
///
/// `at` is on the sheet, as the picks are drawn. Which way it measures is worked out on the view's own
/// axes ([`Picked::on_view`]), as the command reads it, so horizontal and vertical turn with the view.
pub(crate) fn kind_for(app: &SolveApp, picks: &[Picked], at: Vec2) -> Option<Value> {
    // The picks are all of one view, so of one turn.
    let at = picks.first()?.turn.back(at);
    if picks.iter().any(Picked::is_outline) {
        return outline_kind(picks, at);
    }
    Some(match picks {
        [one] => match one.on_view() {
            Shape::Straight([a, b]) => json!({"length": {"edge": one.edge(), "direction": axis_name(linear_axis(a, b, at))}}),
            Shape::Round(_) => json!({"radial": {"edge": one.edge()}}),
            Shape::Other => return None,
        },
        [first, second] => match (first.on_view(), second.on_view()) {
            (Shape::Straight(a), Shape::Straight(b)) => match smaller_angle(a, b) {
                Some((vertex, d0, sweep)) => {
                    let t = at - vertex;
                    let other_side = !(in_sector(d0, sweep, t) || in_sector(-d0, sweep, t));
                    json!({"angle": {"a": first.edge(), "b": second.edge(), "other_side": other_side}})
                }
                None => {
                    let dir = (a[1] - a[0]).normalized()?;
                    json!({"linear": {"a": first.end(app)?, "b": second.end(app)?, "direction": across(dir)}})
                }
            },
            (Shape::Straight([p, q]), Shape::Round(_)) if second.has_centre(app) => {
                json!({"linear": {"a": second.centre(), "b": first.end(app)?, "direction": across((q - p).normalized()?)}})
            }
            (Shape::Round(_), Shape::Straight([p, q])) if first.has_centre(app) => {
                json!({"linear": {"a": first.centre(), "b": second.end(app)?, "direction": across((q - p).normalized()?)}})
            }
            (Shape::Round(c), Shape::Round(d)) if first.has_centre(app) && second.has_centre(app) => {
                json!({"linear": {"a": first.centre(), "b": second.centre(), "direction": axis_name(linear_axis(c, d, at))}})
            }
            _ => return None,
        },
        _ => return None,
    })
}

/// The `kind` outline picks make with the pointer at `at`, on the view's own axes. A curved face
/// seen side on is measured by its outline, by the surface the face lies on ([`Picked::round`]):
/// one of its outline lines, or both, is a cylinder's Ø, a cone's included angle (#24658) or a
/// sphere's SØ or SR. One outline line of a cylinder with the pointer beside it, not past one of
/// its ends, is its own length (#23177): between the centres of its face's two round edges
/// ([`Picked::ends`]), a cylinder's height or a rounded corner's length. A cone's line gives its
/// angle there too: between its rims' centres runs its axis, not the slanted line. Otherwise one outline of only part of a
/// cylinder (a fillet's quarter round) has no Ø and measures nothing until a second line is
/// picked (#27328); an outline of any other surface (a torus) is never picked (`no_size` in
/// [`on_sheet`]). Two outlines of different cylinders, parallel on paper, are the distance across
/// them, each by the silhouette it is
/// ([`DrawingOutline::sides`](solidcraft_engine::cmd::DrawingOutline::sides)). An outline with an
/// edge measures nothing.
fn outline_kind(picks: &[Picked], at: Vec2) -> Option<Value> {
    // A face that couldn't be read goes as a cylinder's, as before the tool read surfaces, so the
    // engine's own reason shows.
    let of_face = |p: &Picked, part_waits: bool| {
        let face = json!({"face": p.edge()});
        match p.round {
            Some(RoundFace::Cylinder) | None => (!(part_waits && p.is_part_of_cylinder())).then(|| json!({"cylinder": face})),
            Some(RoundFace::Cone) => Some(json!({"cone": face})),
            Some(RoundFace::Sphere) => Some(json!({"sphere": face})),
            Some(RoundFace::Other) => None,
        }
    };
    match picks {
        [one] => match (one.ends, one.on_view()) {
            (Some([a, b]), Shape::Straight([from, to]))
                if one.round == Some(RoundFace::Cylinder) && cad_geom::sketch::end_passed(from, to, at).is_none() =>
            {
                Some(json!({"linear": {"a": one.centre_of(a), "b": one.centre_of(b), "direction": "aligned"}}))
            }
            _ => of_face(one, true),
        },
        // Two outlines of one face: its size, or for part of a cylinder the engine's reason why not.
        [a, b] if a.body == b.body && a.of == b.of && a.path == b.path => of_face(a, false),
        [a, b] => {
            let (Shape::Straight(on_a), Shape::Straight(on_b)) = (a.shape, b.shape) else { return None };
            // Lines that meet at an angle ([`smaller_angle`]) aren't parallel: no distance across.
            if smaller_angle(on_a, on_b).is_some() {
                return None;
            }
            let [side_a, side_b] = a.outline?.sides(&b.outline?)?;
            let silhouette = |p: &Picked, side| json!({"face": p.edge(), "side": side});
            // No direction: the engine measures square to the silhouettes. One read off the strokes would
            // be wrong in a turned view, whose strokes are turned and whose measuring isn't.
            Some(json!({"silhouettes": {"a": silhouette(a, side_a), "b": silhouette(b, side_b)}}))
        }
        _ => None,
    }
}

pub(super) fn panel(app: &mut SolveApp, ui: &mut egui::Ui) {
    let picked = has_picks(app);
    let refused = refusal(app).map(str::to_owned);
    let waits = app.drawing_workspace.dimension.as_ref().is_some_and(Draft::waits_for_second);
    let key = match (picked, &refused) {
        (true, Some(_)) => "ui.drawing_dimension_tool.refused",
        (true, None) if waits => "ui.drawing_dimension_tool.second",
        (true, None) => "ui.drawing_dimension_tool.place",
        (false, _) => "ui.drawing_dimension_tool.pick",
    };
    let text = match &refused {
        Some(reason) => solidcraft_ui_text::format(key, &[("reason", reason)]),
        None => solidcraft_ui_text::tr_by_id(key).to_owned(),
    };
    // The option is for a lone straight edge: what it picks stays the edge's own length without it.
    let straight = app.drawing_workspace.dimension.as_ref().is_some_and(Draft::offers_overall);
    let mut overall = app.drawing_workspace.dimension.as_ref().is_some_and(|draft| draft.overall);
    let close = super::inset(ui, |ui| {
        ui_kit::text(ui, &text, ui_kit::Text::Note(key));
        if straight && ui_kit::checkbox(ui, tr!("ui.drawing_dimension_tool.overall"), &mut overall).changed() {
            set_overall(app, overall);
        }
        ui.separator();
        ui_kit::button(ui, tr!("ui.cancel"), Button::Normal).clicked()
    });
    if close {
        close_panel(app);
    }
}

/// Why the dimension can't go where the pointer is, as the engine says, while it can't (#20181).
pub(crate) fn refusal(app: &SolveApp) -> Option<&str> {
    let workspace = &app.drawing_workspace;
    let preview = match &workspace.dimension_pitch {
        Some(pitch) => pitch.preview.as_ref(),
        None => workspace.dimension.as_ref()?.preview.as_ref(),
    };
    preview?.refused.as_deref()
}

/// The engine's reason without the command's name in front, in the user's language where known.
fn reason(error: &solidcraft_engine::EngineError) -> String {
    let text = error.to_string();
    let prefix = format!("invalid parameters for `{COMMAND}`: ");
    crate::i18n::tr_diagnostic(text.strip_prefix(&prefix).unwrap_or(&text))
}

/// Whether the tool has picked something for the dimension it is making.
pub(crate) fn has_picks(app: &SolveApp) -> bool {
    app.drawing_workspace.dimension_pitch.is_some() || app.drawing_workspace.dimension.as_ref().is_some_and(|draft| !draft.picks.is_empty())
}

/// Drops the tool's picks, keeping the tool: the first Esc, as in the sketch. Whether there were any.
pub(crate) fn clear_picks(app: &mut SolveApp) -> bool {
    let pitch = app.drawing_workspace.dimension_pitch.take().is_some();
    let lines = app.drawing_workspace.dimension.take().is_some_and(|draft| !draft.picks.is_empty());
    pitch || lines
}

/// The overall size of the body of a lone straight edge, when the draft asks for it: along the edge,
/// as the view shows it, so the end edge of a plate with rounded corners gives the plate's width. An
/// edge along neither the view's width nor its height (slanted) has none.
fn overall_kind(draft: &Draft) -> Option<Value> {
    let [one] = draft.picks.as_slice() else { return None };
    let Shape::Straight([a, b]) = one.on_view() else { return None };
    if !draft.overall {
        return None;
    }
    let direction = overall_direction(a, b)?;
    Some(json!({"overall": {"body": one.body, "path": one.path, "direction": direction}}))
}

/// Which way an overall size along the straight edge from `a` to `b`, on the view's own axes, reads:
/// `horizontal` along its width, `vertical` along its height, none for a slanted one. The same tolerance as a
/// picked edge's straightness ([`PARALLEL`]).
pub(crate) fn overall_direction(a: Vec2, b: Vec2) -> Option<&'static str> {
    let run = b - a;
    if run.y.abs() <= PARALLEL * run.x.abs().max(1.0) {
        Some("horizontal")
    } else if run.x.abs() <= PARALLEL * run.y.abs().max(1.0) {
        Some("vertical")
    } else {
        None
    }
}

/// What `drawing.dimension.add` takes for the picks with the text at `at`, or `None` when they make
/// no dimension.
fn params_for(app: &SolveApp, draft: &Draft, at: Vec2) -> Option<Value> {
    let kind = overall_kind(draft).or_else(|| kind_for(app, &draft.picks, at))?;
    // A radius's or a sphere's text goes where the pointer is, its leader turned to it; the others'
    // line or arc passes through the pointer, their text on it, as a sketch dimension's line does.
    let drag = if kind.get("radial").is_some() || kind.get("sphere").is_some() { "text_to_mm" } else { "line_through_mm" };
    let mut params = json!({"view": ids::encode(draft.view), "kind": kind});
    params[drag] = json!([at.x, at.y]);
    Some(params)
}

/// The dimension the picks make with the pointer at `at`, drawn as the placed one will be: the same
/// group from the same layout, at its paper size, so the preview is what the click places.
fn preview(app: &mut SolveApp, draft: &Draft, at: Vec2) -> Option<Preview> {
    let params = params_for(app, draft, at)?;
    Some(laid_out(app, &params, at))
}

/// The dimension `params` adds, with the pointer at `at`, laid out as the placed one will be, or the
/// engine's reason why not.
fn laid_out(app: &SolveApp, params: &Value, at: Vec2) -> Preview {
    match solidcraft_engine::cmd::drawing_dimension_preview(&app.session, params) {
        Ok(scene) => Preview { at, marks: Some(crate::drawing_sheet_page::Marks::of(&scene, 0, PREVIEW_TOLERANCE_MM)), refused: None },
        Err(error) => Preview { at, marks: None, refused: Some(reason(&error)) },
    }
}

/// Adds the dimension the picks make with its text at `at`, as a click there does; on a refusal the
/// status bar says why and the picks stay. Whether it was added.
fn place(app: &mut SolveApp, draft: &Draft, at: Vec2) -> bool {
    let Some(params) = params_for(app, draft, at) else {
        let why = if draft.waits_for_second() { tr!("ui.drawing_dimension_tool.second") } else { tr!("ui.drawing_dimension_tool.measures_nothing") };
        app.set_status(why, true);
        return false;
    };
    // `run` puts a refusal's reason in the status bar itself.
    app.run(COMMAND, params).is_ok()
}

/// Enter (#22661): places the dimension where its preview is, the place the tool last laid it out,
/// as a click there would. Whether the tool took the key: only while a preview of the picks shows
/// on the drawing's open sheet, as of this revision; otherwise Enter is left to the rest of the app.
pub(crate) fn place_preview(app: &mut SolveApp) -> bool {
    let revision = app.session.revision;
    let sheet = crate::drawing_sheet_page::active_sheet(app);
    if let Some(pitch) = app.drawing_workspace.dimension_pitch.take() {
        let at = pitch.preview.as_ref().map(|p| p.at).filter(|_| Some(pitch.sheet) == sheet && pitch.revision == revision);
        let placed = at.is_some_and(|at| app.run(COMMAND, pitch.params(at)).is_ok());
        if !placed {
            app.drawing_workspace.dimension_pitch = Some(pitch);
        }
        return at.is_some();
    }
    let Some(draft) = app.drawing_workspace.dimension.take() else { return false };
    let Some(at) = draft.preview.as_ref().map(|p| p.at).filter(|_| Some(draft.sheet) == sheet && draft.revision == revision) else {
        app.drawing_workspace.dimension = Some(draft);
        return false;
    };
    if !place(app, &draft, at) {
        app.drawing_workspace.dimension = Some(draft);
    }
    true
}

pub(crate) fn on_sheet(app: &mut SolveApp, painter: &egui::Painter, at: OnScreen, sheet: u64, point: Vec2, band: f64, clicks: Clicks) {
    let Clicks { clicked, .. } = clicks;
    let revision = app.session.revision;
    if let Some(pitch) = app.drawing_workspace.dimension_pitch.take().filter(|pitch| pitch.sheet == sheet && pitch.revision == revision) {
        app.drawing_workspace.dimension_pitch = on_pitch(app, painter, at, point, clicked, pitch);
        return;
    }
    let mut draft = app.drawing_workspace.dimension.take().filter(|draft| draft.sheet == sheet && draft.revision == revision);
    // A double-click on the lone picked straight edge only offers the overall size, pointing to the
    // panel's option: placing stays what it was, the edge's own length, until the option is ticked.
    if let Some(d) = &draft
        && let [only] = d.picks.as_slice()
        && clicks.offers_overall(
            d.offers_overall(),
            || matches!(pick(app, sheet, point, band, true), Ok(Some((view, ref hit))) if view == d.view && hit.same(only)),
        )
    {
        app.set_status(tr!("ui.drawing_dimension_tool.overall_hint"), false);
    }
    if clicked {
        let more = draft.as_ref().is_none_or(|draft| draft.picks.len() < 2);
        let hit = if more {
            match pick(app, sheet, point, band, true) {
                Ok(hit) => hit,
                Err(error) => {
                    app.set_status(error, true);
                    None
                }
            }
        } else {
            None
        };
        // A first click on a pitch circle, nearer than the line there or as near, picks the circle
        // alone: the next click places its PCD.
        if draft.is_none()
            && let Some(pitch) = pitch_at(app, sheet, point, band, hit.as_ref().map(|(_, picked)| picked.stroke.as_slice()))
        {
            app.drawing_workspace.dimension_pitch = Some(pitch);
            painter.ctx().request_repaint();
            return;
        }
        // A curve that is neither a line nor a circle on paper (a tilted circle, a spline) is
        // picked as round when the engine measures its radius all the same ([`measured_round`]);
        // otherwise the tool says it can't be dimensioned rather than pick it.
        let hit = match hit {
            Some((view, picked)) if picked.shape == Shape::Other && !picked.is_outline() => match measured_round(app, view, &picked) {
                Some(shape) => Some((view, Picked { shape, ..picked })),
                None => {
                    app.set_status(tr!("ui.drawing_dimension_tool.curve"), true);
                    None
                }
            },
            hit => hit,
        };
        let hit = hit.map(|(view, picked)| (view, with_outline(app, view, picked)));
        // An outline of a face on a surface the tool reads no size off (a torus) has none of its own
        // and pairs with no second line: the click ends there, the picks stay, nothing is placed, and
        // the status bar says why.
        let no_size = hit.as_ref().is_some_and(|(_, picked)| picked.is_outline() && picked.round == Some(RoundFace::Other));
        if no_size {
            app.set_status(tr!("ui.drawing_dimension_tool.outline_no_size"), true);
        }
        match (&mut draft, hit) {
            _ if no_size => {}
            // A first pick, or another edge of the same view as the first.
            (None, Some((view, picked))) => draft = Some(Draft { sheet, revision, view, picks: vec![picked], overall: false, preview: None }),
            (Some(d), Some((view, picked))) if view == d.view && !d.picks.iter().any(|p| p.same(&picked)) => {
                // A second pick that makes no dimension with the first is refused with a reason,
                // rather than taken and then a place on the sheet asked for in vain (#20181).
                let mut picks = d.picks.clone();
                picks.push(picked);
                if kind_for(app, &picks, point).is_some() {
                    d.picks = picks;
                    d.preview = None;
                } else {
                    app.set_status(tr!("ui.drawing_dimension_tool.measures_nothing"), true);
                }
            }
            // Anywhere else: the dimension the picks make goes where the pointer is.
            (Some(d), _) => {
                if place(app, d, point) {
                    draft = None;
                }
            }
            (None, None) => {}
        }
    }
    // The edge a click would take is shaded before the click, as the sketch's Dimension tool shades
    // the curve under the pointer: an edge of the picked view that is not picked yet.
    let more = draft.as_ref().is_none_or(|draft| draft.picks.len() < 2);
    let line = hovered(app, at, sheet, point, band, more);
    // Before the first pick, a pitch circle a click would take instead is shaded instead.
    let circle = match draft {
        None => hovered_pitch(app, at, sheet, point, band, line.as_ref().map(|(_, edge)| edge.stroke.as_slice())),
        Some(_) => None,
    };
    if let Some(stroke) = circle {
        paint_pick(painter, at, Shape::Other, &stroke);
    } else if let Some((view, edge)) = line
        && draft.as_ref().is_none_or(|d| view == d.view && !d.picks.iter().any(|p| p.same(&edge)))
    {
        paint_pick(painter, at, edge.shape, &edge.stroke);
    }
    if let Some(d) = &mut draft {
        let stale = d.preview.as_ref().is_none_or(|p| p.at.dist(point) * at_scale(at) > RELAYOUT_PX);
        if stale {
            d.preview = preview(app, d, point);
        }
        for picked in &d.picks {
            paint_pick(painter, at, picked.shape, &picked.stroke);
        }
        // In the accent colour, as every preview on the sheet is; otherwise just as it will print.
        if let Some(marks) = d.preview.as_ref().and_then(|p| p.marks.as_ref()) {
            at.paint_preview(painter, marks, Vec2::ZERO, Tokens::get().accent);
        }
        painter.ctx().request_repaint();
    }
    app.drawing_workspace.dimension = draft;
}

/// The pitch circle picked, for tests.
#[cfg(test)]
pub(crate) fn picked_pitch(app: &SolveApp) -> Option<u64> {
    app.drawing_workspace.dimension_pitch.as_ref().map(|pitch| pitch.circle)
}

/// The pitch circle shaded under the pointer, for tests.
#[cfg(test)]
pub(crate) fn hovered_pitch_circle(app: &SolveApp) -> Option<u64> {
    app.drawing_workspace.pitch_hover.as_ref().map(|hover| hover.circle.circle)
}

/// The picks so far, for tests: their shapes on paper.
#[cfg(test)]
pub(crate) fn picked_shapes(app: &SolveApp) -> Vec<Shape> {
    app.drawing_workspace.dimension.as_ref().map(|d| d.picks.iter().map(|p| p.shape).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::super::edge_pick::{Of, shape_of};
    use cad_geom::det;
    use cad_geom::det::DetMath;
    use cad_values::Vec3;
    use solidcraft_engine::drawing_dimension_paper::Turn;

    use super::*;

    /// A box with a 6 mm hole through it inside component Block, and a front view of it.
    fn block_in_a_component() -> (SolveApp, Value, u64) {
        let mut s = solidcraft_engine_app::session();
        let block = s.execute("component.create", &json!({"name": "Block"})).unwrap()["occurrence"].as_u64().unwrap();
        s.execute("solid.box", &json!({"length": 20, "width": 30, "height": 10, "body_name": "Block", "operation": "new"})).unwrap();
        s.execute("solid.hole", &json!({"position": [10, 15, 10], "direction": [0, 0, -1], "diameter": 6})).unwrap();
        s.execute("component.activate", &json!({"component": 0})).unwrap();
        s.execute("drawing.create", &json!({})).unwrap();
        let view = s.execute("drawing.view.base", &json!({"sheet": "Sheet 1", "scale": "1:1", "position_mm": [200, 150]})).unwrap()["view"].clone();
        (SolveApp::new(s, crate::Services::default()), view, block)
    }

    /// The index of Block's edge whose points all pass `on`.
    fn edge_of(app: &SolveApp, on: impl Fn(Vec3) -> bool) -> usize {
        let state = app.session.model.state();
        let mesh = state.body("Block").unwrap().mesh();
        mesh.edges.iter().position(|line| line.iter().all(|p| on(*p))).unwrap()
    }

    fn add(app: &mut SolveApp, view: &Value, kind: Value) -> Result<Value, String> {
        app.session.execute("drawing.dimension.add", &json!({"view": view, "kind": kind})).map_err(|e| e.to_string())
    }

    /// An edge picked on a part inside a component is dimensioned.
    #[test]
    fn an_edge_of_a_part_in_a_component_can_be_dimensioned() {
        let (mut app, view, block) = block_in_a_component();
        let index = edge_of(&app, |p| p.y.abs() < 1e-9 && p.z.abs() < 1e-9);
        let picked = Picked {
            body: "Block".into(),
            of: Of::Edge(index),
            path: vec![block],
            shape: Shape::Other,
            stroke: Vec::new(),
            turn: Turn::default(),
            outline: None,
            round: None,
            ends: None,
        };
        add(&mut app, &view, json!({"length": {"edge": picked.edge()}})).unwrap();
    }

    /// Two parallel edges, and a hole's rim with an edge, picked on a part inside a component are
    /// dimensioned across: the picks' ends and centres carry the path too.
    #[test]
    fn two_picks_on_a_part_in_a_component_can_be_dimensioned_across() {
        let (mut app, view, block) = block_in_a_component();
        let bottom = edge_of(&app, |p| p.y.abs() < 1e-9 && p.z.abs() < 1e-9);
        let top = edge_of(&app, |p| p.y.abs() < 1e-9 && (p.z - 10.0).abs() < 1e-9);
        let rim = edge_of(&app, |p| (p.z - 10.0).abs() < 1e-9 && ((p.x - 10.0).det_hypot(p.y - 15.0) - 3.0).abs() < 1e-6);
        let pick = |index, shape| Picked {
            body: "Block".into(),
            of: Of::Edge(index),
            path: vec![block],
            shape,
            stroke: Vec::new(),
            turn: Turn::default(),
            outline: None,
            round: None,
            ends: None,
        };
        let line = |z: f64| Shape::Straight([Vec2::new(0.0, z), Vec2::new(20.0, z)]);
        for picks in [[pick(bottom, line(0.0)), pick(top, line(10.0))], [pick(rim, Shape::Round(Vec2::new(10.0, 10.0))), pick(bottom, line(0.0))]] {
            let kind = kind_for(&app, &picks, Vec2::new(30.0, 5.0)).unwrap();
            add(&mut app, &view, kind.clone()).unwrap_or_else(|e| panic!("{kind}: {e}"));
        }
    }

    /// Dimensioning across edges whose corners touch another body names each corner by its body's
    /// edges instead of a bare point, avoiding "is a corner of more than one body" (#25108).
    #[test]
    fn touching_bodies_at_a_shared_corner_can_be_dimensioned() {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 20, "width": 30, "height": 10, "corner": [0, 0, 0], "body_name": "Lower", "operation": "new"}))
            .unwrap();
        s.execute("solid.hole", &json!({"position": [10, 0, 5], "direction": [0, 1, 0], "diameter": 4, "targets": ["Lower"]})).unwrap();
        s.execute("solid.box", &json!({"length": 20, "width": 30, "height": 15, "corner": [0, 0, 10], "body_name": "Upper", "operation": "new"}))
            .unwrap();
        s.execute("drawing.create", &json!({})).unwrap();
        let view = s.execute("drawing.view.base", &json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [200, 150]})).unwrap()
            ["view"]
            .clone();
        let mut app = SolveApp::new(s, crate::Services::default());

        // Sanity: a bare point at the shared corner is indeed refused as ambiguous.
        let bare = add(&mut app, &view, json!({"linear": {"a": [0, 0, 10], "b": [0, 0, 25], "direction": "vertical"}})).unwrap_err();
        assert!(bare.contains("is a corner of more than one body"), "{bare}");

        let edge_on = |app: &SolveApp, body: &str, on: &dyn Fn(Vec3) -> bool| -> usize {
            let state = app.session.model.state();
            let mesh = state.body(body).unwrap().mesh();
            mesh.edges.iter().position(|line| line.iter().all(|p| on(*p))).unwrap()
        };
        let pick = |body: &str, index: usize, shape| Picked {
            body: body.into(),
            of: Of::Edge(index),
            path: Vec::new(),
            shape,
            stroke: Vec::new(),
            turn: Turn::default(),
            outline: None,
            round: None,
            ends: None,
        };
        let line = |z: f64| Shape::Straight([Vec2::new(0.0, z), Vec2::new(20.0, z)]);

        let upper_seam = edge_on(&app, "Upper", &|p| p.y.abs() < 1e-9 && (p.z - 10.0).abs() < 1e-9);
        let upper_top = edge_on(&app, "Upper", &|p| p.y.abs() < 1e-9 && (p.z - 25.0).abs() < 1e-9);
        let lower_seam = edge_on(&app, "Lower", &|p| p.y.abs() < 1e-9 && (p.z - 10.0).abs() < 1e-9);
        let lower_bot = edge_on(&app, "Lower", &|p| p.y.abs() < 1e-9 && p.z.abs() < 1e-9);
        let hole_rim = edge_on(&app, "Lower", &|p| p.y.abs() < 1e-9 && ((p.x - 10.0).det_hypot(p.z - 5.0) - 2.0).abs() < 1e-6);

        for (picks, want_value) in [
            ([pick("Upper", upper_seam, line(10.0)), pick("Upper", upper_top, line(25.0))], 15.0),
            ([pick("Lower", lower_bot, line(0.0)), pick("Lower", lower_seam, line(10.0))], 10.0),
            ([pick("Lower", hole_rim, Shape::Round(Vec2::new(10.0, 5.0))), pick("Lower", lower_seam, line(10.0))], 5.0),
        ] {
            let kind = kind_for(&app, &picks, Vec2::new(30.0, 12.0)).unwrap();
            let added = add(&mut app, &view, kind.clone()).unwrap_or_else(|e| panic!("{kind}: {e}"));
            let value = added["value"].as_f64().unwrap_or_else(|| panic!("no value in {added}"));
            assert!((value - want_value).abs() < 1e-6, "got {value}, expected {want_value}: {added}");
        }
    }

    /// Touching component occurrences sharing a world corner can also be dimensioned across (#25108).
    #[test]
    fn touching_component_occurrences_at_a_shared_corner_can_be_dimensioned() {
        let mut s = solidcraft_engine_app::session();
        let occ1 = s.execute("component.create", &json!({"name": "Board"})).unwrap()["occurrence"].as_u64().unwrap();
        s.execute("solid.box", &json!({"length": 20, "width": 30, "height": 10, "corner": [0, 0, 0], "body_name": "Board", "operation": "new"}))
            .unwrap();
        s.execute("component.activate", &json!({"component": 0})).unwrap();
        let occ2 = s.execute("occurrence.copy", &json!({"component": "Board", "translate": [0, 0, 10]})).unwrap()["occurrence"].as_u64().unwrap();
        s.execute("drawing.create", &json!({})).unwrap();
        let view = s.execute("drawing.view.base", &json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [200, 150]})).unwrap()
            ["view"]
            .clone();
        let mut app = SolveApp::new(s, crate::Services::default());

        let state = app.session.model.state();
        let mesh = state.body("Board").unwrap().mesh();
        let seam = mesh.edges.iter().position(|l| l.iter().all(|p| p.y.abs() < 1e-9 && p.z.abs() < 1e-9)).unwrap();
        let top = mesh.edges.iter().position(|l| l.iter().all(|p| p.y.abs() < 1e-9 && (p.z - 10.0).abs() < 1e-9)).unwrap();
        let line = |z: f64| Shape::Straight([Vec2::new(0.0, z), Vec2::new(20.0, z)]);
        let picks = [
            Picked {
                body: "Board".into(),
                of: Of::Edge(seam),
                path: vec![occ2],
                shape: line(10.0),
                stroke: Vec::new(),
                turn: Turn::default(),
                outline: None,
                round: None,
                ends: None,
            },
            Picked {
                body: "Board".into(),
                of: Of::Edge(top),
                path: vec![occ2],
                shape: line(20.0),
                stroke: Vec::new(),
                turn: Turn::default(),
                outline: None,
                round: None,
                ends: None,
            },
        ];
        let _ = occ1;
        let kind = kind_for(&app, &picks, Vec2::new(30.0, 15.0)).unwrap();
        let added = add(&mut app, &view, kind.clone()).unwrap_or_else(|e| panic!("{kind}: {e}"));
        let value = added["value"].as_f64().unwrap_or_else(|| panic!("no value in {added}"));
        assert!((value - 10.0).abs() < 1e-6, "got {value}, expected 10.0: {added}");
    }

    /// A round edge seen edge-on (such as a boss's top rim in a front view) can be dimensioned
    /// against a parallel edge (distance = 18 mm), another parallel edge-on rim (12 mm), a
    /// perpendicular edge (90° angle), and a face-on hole's centre (15 mm) (#25581).
    #[test]
    fn round_edge_seen_edge_on_can_be_dimensioned_against_another_edge() {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 80, "width": 50, "height": 6, "body_name": "Plate"})).unwrap();
        s.execute("solid.cylinder", &json!({"radius": 12, "height": 12, "base": [40, 25, 6], "operation": "join", "targets": ["Plate"]})).unwrap();
        s.execute(
            "solid.cylinder",
            &json!({"radius": 1.5, "height": 52, "base": [15, -1, 3], "axis": "Y", "operation": "cut", "targets": ["Plate"]}),
        )
        .unwrap();
        s.execute("drawing.create", &json!({})).unwrap();
        let view = s.execute("drawing.view.base", &json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [200, 150]})).unwrap()
            ["view"]
            .clone();
        let mut app = SolveApp::new(s, crate::Services::default());

        let edge_on = |app: &SolveApp, on: &dyn Fn(Vec3) -> bool| -> usize {
            let state = app.session.model.state();
            let mesh = state.body("Plate").unwrap().mesh();
            mesh.edges.iter().position(|line| !line.is_empty() && line.iter().all(|p| on(*p))).unwrap()
        };
        let picked = |index: usize, shape| Picked {
            body: "Plate".into(),
            of: Of::Edge(index),
            path: Vec::new(),
            shape,
            stroke: Vec::new(),
            turn: Turn::default(),
            outline: None,
            round: None,
            ends: None,
        };

        let plate_bottom = edge_on(&app, &|p| p.y.abs() < 1e-6 && p.z.abs() < 1e-6);
        let plate_left = edge_on(&app, &|p| p.x.abs() < 1e-6 && p.y.abs() < 1e-6);
        let boss_top = edge_on(&app, &|p| (p.z - 18.0).abs() < 1e-6 && ((p.x - 40.0).det_hypot(p.y - 25.0) - 12.0).abs() < 1e-4);
        let boss_base = edge_on(&app, &|p| (p.z - 6.0).abs() < 1e-6 && ((p.x - 40.0).det_hypot(p.y - 25.0) - 12.0).abs() < 1e-4);
        let front_hole = edge_on(&app, &|p| p.y.abs() < 1e-6 && ((p.x - 15.0).det_hypot(p.z - 3.0) - 1.5).abs() < 1e-4);

        let horiz = |x0: f64, x1: f64, z: f64| Shape::Straight([Vec2::new(x0, z), Vec2::new(x1, z)]);
        let vert = |x: f64, z0: f64, z1: f64| Shape::Straight([Vec2::new(x, z0), Vec2::new(x, z1)]);

        for (picks, at, want_value) in [
            ([picked(plate_bottom, horiz(0.0, 80.0, 0.0)), picked(boss_top, horiz(28.0, 52.0, 18.0))], Vec2::new(90.0, 9.0), 18.0),
            ([picked(boss_base, horiz(28.0, 52.0, 6.0)), picked(boss_top, horiz(28.0, 52.0, 18.0))], Vec2::new(90.0, 12.0), 12.0),
            ([picked(plate_left, vert(0.0, 0.0, 6.0)), picked(boss_top, horiz(28.0, 52.0, 18.0))], Vec2::new(15.0, 12.0), 90.0),
            ([picked(front_hole, Shape::Round(Vec2::new(15.0, 3.0))), picked(boss_top, horiz(28.0, 52.0, 18.0))], Vec2::new(90.0, 10.0), 15.0),
        ] {
            let kind = kind_for(&app, &picks, at).unwrap_or_else(|| panic!("no kind for {picks:?}"));
            let added = add(&mut app, &view, kind.clone()).unwrap_or_else(|e| panic!("{kind}: {e}"));
            let value = added["value"].as_f64().unwrap_or_else(|| panic!("no value in {added}"));
            assert!((value - want_value).abs() < 1e-6, "got {value}, expected {want_value}: {added}");
        }

        // End-to-end: picking the drawn boss rim and plate bottom directly on the sheet via HLR
        // classifies the rim as straight and places the 18 mm height dimension.
        let sheet = app.session.doc.drawings[0].sheets[0].id;
        // View centre at (200, 150) at 1:1 maps the part's box centre (40, 9) to (200, 150):
        // plate bottom z=0 is at y = 141, boss top z=18 is at y = 159.
        let (_, picked_rim) = pick(&mut app, sheet, Vec2::new(200.0, 159.0), 2.0, true).unwrap().expect("boss top rim hit on sheet");
        let (_, picked_bottom) = pick(&mut app, sheet, Vec2::new(200.0, 141.0), 2.0, true).unwrap().expect("plate bottom hit on sheet");
        assert!(matches!(picked_rim.shape, Shape::Straight(_)), "edge-on rim draws straight: {:?}", picked_rim.shape);
        let kind = kind_for(&app, &[picked_bottom, picked_rim], Vec2::new(260.0, 150.0)).expect("sheet picks make a linear dimension");
        let added = add(&mut app, &view, kind.clone()).unwrap_or_else(|e| panic!("{kind}: {e}"));
        let value = added["value"].as_f64().unwrap();
        assert!((value - 18.0).abs() < 1e-6, "got {value}, expected 18.0: {added}");
    }

    /// On a view turned on its sheet, the same picks with the pointer at the same place over the part
    /// make the dimension they make on the unturned view (#27445): horizontal and vertical are the
    /// view's, and turn with it. An 80 × 40 plate seen face on, its top right corner cut off by 15,
    /// with two holes, at (20, 10) and (50, 30).
    #[test]
    fn a_turned_views_picks_make_the_dimension_they_make_unturned() {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 80, "width": 10, "height": 40, "body_name": "Plate"})).unwrap();
        for (x, z) in [(20, 10), (50, 30)] {
            let hole = json!({"radius": 3, "height": 12, "base": [x, -1, z], "axis": "Y", "operation": "cut", "targets": ["Plate"]});
            s.execute("solid.cylinder", &hole).unwrap();
        }
        s.execute("solid.chamfer", &json!({"body": "Plate", "edges": [[80, 5, 40]], "distance": 15})).unwrap();
        s.execute("drawing.create", &json!({})).unwrap();
        let at = json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [200, 150]});
        let view = s.execute("drawing.view.base", &at).unwrap()["view"].clone();
        let mut app = SolveApp::new(s, crate::Services::default());
        let sheet = app.session.doc.drawings[0].sheets[0].id;

        let (bottom, top, left, slant) = ((35.0, 0.0), (35.0, 40.0), (0.0, 20.0), (72.0, 33.0));
        let (low_hole, high_hole) = ((17.0, 10.0), (47.0, 30.0));
        let across_holes = det::hypot(30.0, 20.0);
        let across_corner = det::hypot(15.0, 15.0);
        // The picks, whether the overall size is asked for, the pointer, the direction sent and the value.
        type Case<'a> = (&'a [(f64, f64)], bool, (f64, f64), Option<&'a str>, f64);
        let cases: [Case; 14] = [
            (&[bottom, top], false, (-20.0, 20.0), Some("vertical"), 40.0),
            (&[bottom, high_hole], false, (-20.0, 15.0), Some("vertical"), 30.0),
            (&[left, high_hole], false, (25.0, -20.0), Some("horizontal"), 50.0),
            (&[slant, low_hole], false, (60.0, 10.0), None, 75.0 / f64::sqrt(2.0)),
            (&[low_hole, high_hole], false, (30.0, 28.0), Some("aligned"), across_holes),
            (&[low_hole, high_hole], false, (52.0, 60.0), Some("horizontal"), 30.0),
            (&[low_hole, high_hole], false, (100.0, 32.0), Some("vertical"), 20.0),
            (&[slant], false, (85.0, 45.0), Some("aligned"), across_corner),
            (&[slant], false, (64.0, 70.0), Some("horizontal"), 15.0),
            (&[slant], false, (110.0, 24.0), Some("vertical"), 15.0),
            (&[bottom, left], false, (20.0, 25.0), None, 90.0),
            (&[low_hole], false, (10.0, 25.0), None, 6.0),
            (&[bottom], true, (40.0, -20.0), Some("horizontal"), 80.0),
            (&[left], true, (-20.0, 20.0), Some("vertical"), 40.0),
        ];
        for turn in [0.0, 30.0, 90.0, 180.0, 270.0] {
            app.session.execute("drawing.view.edit", &json!({"view": view, "set": {"rotation": turn}})).unwrap();
            for (over, overall, pointer, direction, want) in cases {
                // Where the view draws the part's point (x, z) of its front face on the sheet.
                let d = &app.session.doc.drawings[0];
                let (id, centre) = (d.views[0].id, d.view_centre(d.views[0].id).unwrap());
                let on = solidcraft_engine::drawing_view::on_sheet(&app.session, d, id, "test").unwrap();
                let frame = solidcraft_engine::drawing_view::view_frame(&d.resolve_view(id).unwrap(), &on.extents.model, centre, "test").unwrap();
                let paper = |(x, z): (f64, f64)| frame.to_paper(Vec3::new(x, 0.0, z));
                let what = format!("turned {turn}: {over:?}, the pointer at {pointer:?}");
                let picks: Vec<Picked> = over
                    .iter()
                    .map(|p| pick(&mut app, sheet, paper(*p), 1.0, true).unwrap().unwrap_or_else(|| panic!("{what}: nothing at {p:?}")).1)
                    .collect();
                let mut draft = Draft { sheet, revision: app.session.revision, view: id, picks, overall: false, preview: None };
                draft.set_overall(overall);
                assert_eq!(draft.overall, overall, "{what}: the overall size is offered");
                let params = params_for(&app, &draft, paper(pointer)).unwrap_or_else(|| panic!("{what}: no dimension"));
                if let Some(direction) = direction {
                    let kind = params["kind"].as_object().and_then(|kind| kind.values().next()).unwrap();
                    assert_eq!(kind["direction"], direction, "{what}: {params}");
                }
                let added = app.session.execute(COMMAND, &params).unwrap_or_else(|e| panic!("{what}: {params}: {e}"));
                let value = added["value"].as_f64().unwrap_or_else(|| panic!("{what}: no value in {added}"));
                assert!((value - want).abs() < 1e-6, "{what}: got {value}, expected {want}: {params}");
            }
        }
    }

    /// The Sample Plate's front view draws its two end lines as the outlines of its rounded corners
    /// (fillets, each a quarter of a cylinder). One alone has no Ø and waits for a second line; the
    /// two give the plate's 80 mm width between them (#27328). A corner's outline with the boss's,
    /// a whole cylinder, gives the distance to the boss's near side; the boss's outline alone, its Ø.
    #[test]
    fn outlines_of_rounded_corners_are_dimensioned_between() {
        let mut s = solidcraft_engine_app::session();
        s.run_script(&solidcraft_engine::sample::script()).unwrap();
        s.execute("drawing.create", &json!({})).unwrap();
        let view = s.execute("drawing.view.base", &json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [200, 150]})).unwrap()
            ["view"]
            .clone();
        let mut app = SolveApp::new(s, crate::Services::default());
        let sheet = app.session.doc.drawings[0].sheets[0].id;
        // At 1:1 the part's box (x 0..80, z 0..22) is centred on (200, 150): the plate's ends are at
        // x = 160 and 240, its 8 mm thickness from y = 139 to 147, the boss's left side at x = 188.
        let mut picked = |at: Vec2| {
            let (picked_view, picked) = pick(&mut app, sheet, at, 1.0, true).unwrap().unwrap_or_else(|| panic!("nothing at {at:?}"));
            assert!(picked.is_outline(), "an outline at {at:?}: {picked:?}");
            with_outline(&app, picked_view, picked)
        };
        let (left, right, boss) = (picked(Vec2::new(160.0, 143.0)), picked(Vec2::new(240.0, 143.0)), picked(Vec2::new(188.0, 155.0)));
        for corner in [&left, &right] {
            assert!(corner.is_part_of_cylinder(), "a corner is part of a cylinder: {corner:?}");
            assert_eq!(kind_for(&app, std::slice::from_ref(corner), Vec2::new(200.0, 120.0)), None, "one corner alone measures nothing");
        }
        assert!(!boss.is_part_of_cylinder(), "the boss is a whole cylinder: {boss:?}");
        let draft = Draft { sheet, revision: 0, view: 0, picks: vec![left.clone()], overall: false, preview: None };
        assert!(draft.waits_for_second());
        assert!(!Draft { overall: true, ..draft }.waits_for_second(), "the overall size measures one corner's line");

        for (picks, want) in
            [(vec![left.clone(), right.clone()], 80.0), (vec![right, left.clone()], 80.0), (vec![left, boss.clone()], 28.0), (vec![boss], 24.0)]
        {
            let kind = kind_for(&app, &picks, Vec2::new(200.0, 120.0)).unwrap_or_else(|| panic!("no kind for {picks:?}"));
            let added = add(&mut app, &view, kind.clone()).unwrap_or_else(|e| panic!("{kind}: {e}"));
            let value = added["value"].as_f64().unwrap_or_else(|| panic!("no value in {added}"));
            assert!((value - want).abs() < 1e-6, "got {value}, expected {want}: {kind}");
        }
    }

    /// One outline line with the pointer beside it gives its own length (#23177): in the Sample
    /// Plate's front view, the boss's side line its 14 mm height (from the plate's top at z = 8 to
    /// its own at z = 22), a rounded corner's line the plate's 8 mm thickness. Past the line's end
    /// they stay as they were: the boss's Ø, and nothing for the corner until a second line.
    #[test]
    fn one_outline_beside_it_gives_its_length() {
        let mut s = solidcraft_engine_app::session();
        s.run_script(&solidcraft_engine::sample::script()).unwrap();
        s.execute("drawing.create", &json!({})).unwrap();
        let view = s.execute("drawing.view.base", &json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [200, 150]})).unwrap()
            ["view"]
            .clone();
        let mut app = SolveApp::new(s, crate::Services::default());
        let sheet = app.session.doc.drawings[0].sheets[0].id;
        // As in `outlines_of_rounded_corners_are_dimensioned_between`: the plate's left end at
        // x = 160 from y = 139 to 147, the boss's left side at x = 188 from y = 147 to 161.
        let mut picked = |at: Vec2| {
            let (picked_view, picked) = pick(&mut app, sheet, at, 1.0, true).unwrap().unwrap_or_else(|| panic!("nothing at {at:?}"));
            with_outline(&app, picked_view, picked)
        };
        let (corner, boss) = (picked(Vec2::new(160.0, 143.0)), picked(Vec2::new(188.0, 155.0)));
        for (one, beside, want) in [(&corner, Vec2::new(150.0, 143.0), 8.0), (&boss, Vec2::new(178.0, 154.0), 14.0)] {
            let kind = kind_for(&app, std::slice::from_ref(one), beside).unwrap_or_else(|| panic!("no kind beside {one:?}"));
            assert!(kind.get("linear").is_some(), "a length: {kind}");
            let added = add(&mut app, &view, kind.clone()).unwrap_or_else(|e| panic!("{kind}: {e}"));
            let value = added["value"].as_f64().unwrap_or_else(|| panic!("no value in {added}"));
            assert!((value - want).abs() < 1e-6, "got {value}, expected {want}: {kind}");
        }
        assert_eq!(kind_for(&app, std::slice::from_ref(&corner), Vec2::new(150.0, 120.0)), None, "past its end, a corner alone measures nothing");
        let past = kind_for(&app, std::slice::from_ref(&boss), Vec2::new(178.0, 175.0)).unwrap_or_else(|| panic!("no kind past the boss's end"));
        assert!(past.get("cylinder").is_some(), "past its end, the boss's Ø: {past}");
        // A lone corner's line waits for a second line only where it shows no length.
        let draft = Draft { sheet, revision: 0, view: 0, picks: vec![corner], overall: false, preview: None };
        assert!(draft.waits_for_second());
        let beside = Preview { at: Vec2::new(150.0, 143.0), marks: None, refused: None };
        assert!(!Draft { preview: Some(beside), ..draft }.waits_for_second(), "beside it, its length shows");
    }

    /// The distance between two outlines is read square to them in a turned view too: the sheet
    /// shows the lines turned, while the engine measures on the view as it is before its turn.
    #[test]
    fn outlines_in_a_turned_view_read_the_same_distance() {
        let mut s = solidcraft_engine_app::session();
        s.run_script(&solidcraft_engine::sample::script()).unwrap();
        s.execute("drawing.create", &json!({})).unwrap();
        let view = s.execute("drawing.view.base", &json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [200, 150]})).unwrap()
            ["view"]
            .clone();
        let mut app = SolveApp::new(s, crate::Services::default());
        let sheet = app.session.doc.drawings[0].sheets[0].id;
        for turn in [30.0_f64, 90.0, 180.0, 270.0] {
            app.session.execute("drawing.view.edit", &json!({"view": view, "set": {"rotation": turn}})).unwrap();
            // Where the turned view draws the part's point (x, z) on the sheet.
            let d = &app.session.doc.drawings[0];
            let (id, centre) = (d.views[0].id, d.view_centre(d.views[0].id).unwrap());
            let on = solidcraft_engine::drawing_view::on_sheet(&app.session, d, id, "test").unwrap();
            let frame = solidcraft_engine::drawing_view::view_frame(&d.resolve_view(id).unwrap(), &on.extents.model, centre, "test").unwrap();
            let mut picked = |x: f64, z: f64| {
                let at = frame.to_paper(Vec3::new(x, 25.0, z));
                let (picked_view, picked) = pick(&mut app, sheet, at, 1.0, true).unwrap().unwrap_or_else(|| panic!("{turn}: nothing at {at:?}"));
                with_outline(&app, picked_view, picked)
            };
            let (left, right, boss) = (picked(0.0, 4.0), picked(80.0, 4.0), picked(28.0, 16.0));
            for (picks, want) in [([left.clone(), right], 80.0), ([left, boss], 28.0)] {
                let kind = kind_for(&app, &picks, Vec2::new(200.0, 120.0)).unwrap_or_else(|| panic!("{turn}: no kind for {picks:?}"));
                let added = add(&mut app, &view, kind.clone()).unwrap_or_else(|e| panic!("{turn}: {kind}: {e}"));
                let value = added["value"].as_f64().unwrap_or_else(|| panic!("{turn}: no value in {added}"));
                assert!((value - want).abs() < 1e-6, "{turn}: got {value}, expected {want}: {kind}");
            }
        }
    }

    /// A stroke of short lines along a circle, as a spline edge is drawn (#25975), is round about
    /// the centre the kernel finds for it (`planar::lines_on_circle`, whose own tests cover the
    /// fit): a quarter, and a whole circle, whose last end is its first. One along an ellipse is
    /// not. The pieces of one line are still straight, from end to end.
    #[test]
    fn a_stroke_of_short_lines_on_one_circle_is_round() {
        use std::f64::consts::{FRAC_PI_2, PI, TAU};
        let centre = Vec2::new(127.0, 183.0);
        let lines = |ry: f64, from: f64, to: f64, n: usize| -> Vec<Seg2> {
            let at = |i: usize| {
                let t = from + (to - from) * i as f64 / n as f64;
                centre + Vec2::new(2.0 * t.det_cos(), ry * t.det_sin())
            };
            (0..n).map(|i| Seg2::Line { a: at(i), b: at(i + 1) }).collect()
        };
        let whole = lines(2.0, 0.0, TAU, 64);
        let (Some(Seg2::Line { a: first, .. }), Some(Seg2::Line { b: last, .. })) = (whole.first(), whole.last()) else { panic!("{whole:?}") };
        assert_eq!(first, last, "the whole circle closes");
        for path in [lines(2.0, FRAC_PI_2, PI, 1000), whole] {
            let shape = shape_of(&path);
            assert!(matches!(shape, Shape::Round(c) if c.dist(centre) < 1e-6), "{shape:?}");
        }
        assert_eq!(shape_of(&lines(1.9, FRAC_PI_2, PI, 1000)), Shape::Other);
        let piece = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        let pieces = [piece((0.0, 0.0), (2.0, 0.0)), piece((5.0, 0.0), (10.0, 0.0))];
        assert_eq!(shape_of(&pieces), Shape::Straight([Vec2::ZERO, Vec2::new(10.0, 0.0)]));
    }

    /// A stroke the engine reads as round has its centre on paper from its start, a point in its
    /// middle and its end, however the view drew it (#26625): a quarter circle of radius 3 about
    /// (123, 192) drawn as 7 short lines, as 8, and as one cubic (whose middle keeps to the circle
    /// within 0.0008). One straight piece has none.
    #[test]
    fn a_strokes_centre_is_the_circles_through_its_start_middle_and_end() {
        use std::f64::consts::{FRAC_PI_2, PI};
        let centre = Vec2::new(123.0, 192.0);
        let at = |angle: f64| centre + Vec2::new(3.0 * angle.det_cos(), 3.0 * angle.det_sin());
        let lines = |n: usize| -> Vec<Seg2> {
            let angle = |i: usize| FRAC_PI_2 + FRAC_PI_2 * i as f64 / n as f64;
            (0..n).map(|i| Seg2::Line { a: at(angle(i)), b: at(angle(i + 1)) }).collect()
        };
        for n in [7, 8] {
            let found = stroke_centre(&lines(n));
            assert!(found.is_some_and(|c| c.dist(centre) < 1e-9), "{n} lines: {found:?}");
        }
        let k = 3.0 * 0.552_284_749_8;
        let (p0, p3) = (at(FRAC_PI_2), at(PI));
        let cubic = [Seg2::Cubic { p0, p1: p0 + Vec2::new(-k, 0.0), p2: p3 + Vec2::new(0.0, k), p3 }];
        let found = stroke_centre(&cubic);
        assert!(found.is_some_and(|c| c.dist(centre) < 0.01), "one cubic: {found:?}");
        assert_eq!(stroke_centre(&[Seg2::Line { a: Vec2::ZERO, b: Vec2::new(10.0, 0.0) }]), None);
    }
}
