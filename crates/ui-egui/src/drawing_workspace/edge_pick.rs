//! Picking a line in a drawing view, shared by the Drawing tools that pick one (Dimension, Balloon,
//! Center Mark, Center Line): what is under the pointer ([`pick`]), shaded before the click and looked up once
//! for each place the pointer rests ([`hovered`]), and how the drawing commands name it
//! ([`Picked::edge`]). One tool is in hand at a time, so they share the one hover.
use cad_geom::sketch::{along, line_direction};
use cad_values::{Seg2, Vec2, Vec3};
use serde_json::{Value, json};
use solidcraft_engine::cmd::DrawingOutline;
use solidcraft_engine::{
    doc::drawing::{
        dimension::{EdgePick, ModelEdge, RoundFace},
        flat_ref::FlatRef,
    },
    drawing_dimension_paper::Turn,
    drawing_scene,
    geom::{PlaneGeom, Seg2Geom, Vec2Geom},
};
use solidcraft_kernel::hlr::Source;
use solidcraft_theme::Tokens;

use super::centre_mark::markable;
use crate::{SolveApp, drawing_sheet_page::OnScreen};

/// How far the pointer moves on paper, in screen points, before what is under it is looked up again
/// (and the Dimension tool's preview, or a dragged dimension, laid out again).
pub(crate) const RELAYOUT_PX: f64 = 1.0;

/// What a click would pick where the pointer is, looked up once for each place the pointer rests:
/// it is shaded before the click, as a sketch shades the curve under the pointer.
pub(super) struct Hover {
    sheet: u64,
    revision: u64,
    /// The sheet as drawn when it was picked ([`drawing_scene::drawn_serial`]): a view drawn again
    /// since, as Update draws a held drawing's, may show other lines there.
    drawn: u64,
    at: Vec2,
    want: Want,
    /// Whether places of a flat pattern view's flat were picked too ([`pick_with_flat`]).
    flat: bool,
    prefer_hidden: bool,
    hit: Option<(u64, Picked)>,
}

impl Hover {
    /// Whether a line is under the pointer, for the Dimension tool's Tab ([super::dimension::cycle_pick]).
    pub(super) fn has_line(&self) -> bool {
        self.hit.is_some()
    }
}

/// Which of the strokes within the pick band a pick takes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Want {
    /// The nearest.
    Nearest,
    /// The nearest circle or arc with a centre to mark ([`markable`]), or when there is
    /// none the nearest stroke: a filleted edge draws several strokes almost on top of each other,
    /// and the nearest may be an outline.
    Centre,
    /// The nearest of a view that can be cut, as the sheet shows it: none of a section that shows its cut
    /// face alone, which may lie over the view it cuts ([`drawing_scene::line_shown_to_cut_at`]).
    ToCut,
}

/// A line picked on a view: what drew it, how the drawing commands name that, and its shape on
/// paper.
#[derive(Clone, Debug)]
pub(crate) struct Picked {
    pub(super) body: String,
    pub(super) of: Of,
    pub(super) path: Vec<u64>,
    pub(super) shape: Shape,
    /// Its stroke on paper, as the view drew it when it was picked: the draft ends with the
    /// revision, so it never outlives a moved view. In a detail of a flat pattern view it is cut to
    /// the region, and `shape` is all of the place.
    pub(super) stroke: Vec<Seg2>,
    /// How far its view is turned on the sheet, which `shape` and `stroke` are drawn with.
    pub(super) turn: Turn,
    /// For an outline, the cylinder its face lies on as the view shows it and which of its
    /// silhouettes the stroke is, read once at the click ([`with_outline`]); none for an edge, a
    /// hover, or a face on no cylinder.
    pub(super) outline: Option<DrawingOutline>,
    /// For an outline, the surface its face lies on, read off the face of the model its view draws
    /// once at the click ([`with_outline`]): what one outline measures (the Dimension tool's
    /// `outline_kind`). An outline whose face is on another surface (a torus) is not picked. None for
    /// an edge, a hover, or a face that couldn't be read, which goes on as a cylinder's so the engine
    /// says why.
    pub(super) round: Option<RoundFace>,
    /// For an outline, its face's two round edges by their index among the body's edges (a whole
    /// cylinder's rims, a rounded corner's end arcs), read once at the click ([`with_outline`]):
    /// the outline's own length runs between their centres. None for an edge, a hover, or a face
    /// without exactly two.
    pub(super) ends: Option<[usize; 2]>,
    /// For the outline of a torus or of part of a cylinder, the edge it traces where it was clicked
    /// ([`Picked::traced_edge`]), read once at the click ([`with_traced`]).
    pub(super) traced: Option<usize>,
}

/// What drew a picked line: an edge of the body, or the outline (silhouette) of its curved face, by
/// their index among the body's edges or faces. A cylinder seen side on shows two outline lines. On
/// a flat pattern view, for the Dimension tool only, a place of the body's flat: a straight edge, a
/// bend line or a round cut-out (#19754).
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Of {
    Edge(usize),
    Outline(usize),
    Flat(FlatRef),
}

/// What a picked edge is on paper, read from the stroke the view draws for it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Shape {
    /// A line from one end to the other.
    Straight([Vec2; 2]),
    /// A circle or an arc about its centre: drawn as arcs, or as short lines that all lie on one
    /// circle.
    Round(Vec2),
    /// An ellipse a tilted circle makes, picked for its centre in the model (#33120): it pairs with
    /// a line or a circle by that centre but measures nothing alone. Its centre on paper is the
    /// middle of its stroke when that closes; none for an arc of it, whose centre isn't read.
    Ellipse(Option<Vec2>),
    /// Neither: a spline, or an ellipse whose centre the engine doesn't find.
    Other,
}

/// What a stroke drawn on paper is: one line (its pieces on one line, as hidden-line removal
/// splits it), a circle or an arc, or something else.
///
/// An edge the kernel holds as a spline is drawn as short lines even where it lies on a circle on
/// paper, such as where two fillets meet, seen along one fillet's axis (#25975). It is round here
/// too when the kernel finds the ends of its lines on one circle, to a millionth of one more than
/// the stroke's span, and none of the lines longer than the radius (`planar::lines_on_circle`): a few lines
/// meeting at corners are no arc. The engine measures its radius when it bounds a cylinder the
/// view looks along (`cylinder_edge_projection`) or keeps to the circle its ends and end
/// directions give (`end_tangent_circle_projection`), and says why not otherwise. A stroke that
/// keeps to a circle only more loosely, such as a variable fillet's end (#26625), is no circle
/// here: a click on it asks the engine (the Dimension tool's `measured_round`).
pub(crate) fn shape_of(path: &[Seg2]) -> Shape {
    let mut ends: Vec<Vec2> = Vec::new();
    let mut centre = None;
    for seg in path {
        match *seg {
            Seg2::Line { a, b } => ends.extend([a, b]),
            Seg2::Arc { center, .. } => centre = Some(center),
            _ => return Shape::Other,
        }
    }
    if let Some(centre) = centre {
        return if ends.is_empty() { Shape::Round(centre) } else { Shape::Other };
    }
    let (Some(first), Some(last)) = (ends.first().copied(), ends.last().copied()) else { return Shape::Other };
    let len = first.dist(last);
    let straight = (last - first).normalized().filter(|dir| ends.iter().all(|p| (*p - first).cross(*dir).abs() <= 1e-6 * len.max(1.0)));
    let Some(dir) = straight else {
        let lines: Vec<[[f64; 2]; 2]> = ends.as_chunks::<2>().0.iter().map(|[a, b]| [(*a).into(), (*b).into()]).collect();
        return solidcraft_kernel::planar::lines_on_circle(&lines, 1e-6).map_or(Shape::Other, |(centre, _)| Shape::Round(centre.into()));
    };
    let along = |p: &Vec2| (*p - first).dot(dir);
    let lo = ends.iter().copied().min_by(|p, q| along(p).total_cmp(&along(q))).unwrap_or(first);
    let hi = ends.iter().copied().max_by(|p, q| along(p).total_cmp(&along(q))).unwrap_or(last);
    Shape::Straight([lo, hi])
}

impl Picked {
    fn index(&self) -> usize {
        match self.of {
            Of::Edge(index) | Of::Outline(index) => index,
            // A flat's place is named by where it lies ([`Picked::flat_place`]), never by an index.
            Of::Flat(_) => usize::MAX,
        }
    }

    /// The edge, or the outline's face: both are named by the body, the index and the path.
    pub(crate) fn edge(&self) -> Value {
        json!({"body": self.body, "index": self.index(), "path": self.path})
    }

    pub(super) fn centre(&self) -> Value {
        self.centre_of(self.index())
    }

    /// The centre of edge `edge` of this pick's body, placed as this pick is.
    pub(super) fn centre_of(&self, edge: usize) -> Value {
        json!({"centre": {"body": self.body, "index": edge}, "path": self.path})
    }

    /// Whether the engine finds this edge's centre: it is a circle or an arc in the model, or, on
    /// `view`, the view draws it as a whole circle, by the same `whole_arc` test with the view's
    /// basis that `drawing.dimension.add` falls back to for a `{centre}` pick (#35510), such as a
    /// cross hole's rim seen along the hole. With no view (the Center Mark and Center Line tools,
    /// whose commands want a centre in the model), only the model's circles and arcs.
    pub(super) fn has_centre(&self, app: &SolveApp, view: Option<u64>) -> bool {
        let pick = EdgePick::Index { body: self.body.clone(), index: self.index() };
        let resolved = view.and_then(|view| app.session.drawing("drawing.inspect").ok()?.resolve_view(view).ok());
        app.session.doc.edge_has_centre(&app.session.model, &pick, &self.path, resolved.as_ref().map(|r| &r.basis))
    }

    /// The outermost point of this pick's circle or arc along `axis`, a direction on `view`'s own
    /// axes (the farthest that way with `high`), as `drawing.dimension.add` takes a corner of a
    /// dimension measured along `axis`: named by the edge and the side, so another corner or arc
    /// at that point doesn't take its place. `None` when the edge doesn't reach it.
    pub(super) fn extreme(&self, app: &SolveApp, view: u64, axis: Vec2, high: bool) -> Option<Value> {
        self.extreme_of(app, view, self.index(), axis, high).map(|(corner, _)| corner)
    }

    /// [`Picked::extreme`] of edge `edge` of this pick's body, placed as this pick is, and where that
    /// point is in the design.
    fn extreme_of(&self, app: &SolveApp, view: u64, edge: usize, axis: Vec2, high: bool) -> Option<(Value, Vec3)> {
        let at = solidcraft_engine::cmd::drawing_picked_extreme(&app.session, view, &self.body, edge, &self.path, axis, high)?;
        let side = if high { "high" } else { "low" };
        Some((json!({"extreme": {"body": self.body, "index": edge}, "side": side, "path": self.path}), at))
    }

    /// The end of this outline line of a cylinder, as a corner of a dimension measured along `axis`,
    /// square to it: the outermost point of one of its face's round edges on the `high` side. Of its
    /// two ends the one toward `at`, on the view's own axes. All the face's round edges count, not
    /// only two whole rims ([`Picked::ends`]): a post that overhangs its block has a rim in several
    /// arcs (#33143). `None` when no round edge ends the face (a mitred or coped tube), or on a
    /// section view, where the command takes no outermost point.
    pub(super) fn outline_end(&self, app: &SolveApp, view: u64, axis: Vec2, high: bool, at: Vec2) -> Option<Value> {
        let resolved = app.session.drawing("drawing.dimension.add").ok()?.resolve_view(view).ok()?;
        if resolved.cut.is_some() {
            return None;
        }
        let Shape::Straight([p, q]) = self.on_view() else { return None };
        let run = line_direction(p, q)?;
        let toward_q = along(at - (p + q) * 0.5, run) >= 0.0;
        let reach = |point: Vec3| along(resolved.basis.to_local(point), run);
        let Of::Outline(face) = self.of else { return None };
        let pick = EdgePick::Index { body: self.body.clone(), index: face };
        let rims = app.session.doc.face_round_edges(&app.session.model, &pick, &self.path);
        let found = rims.into_iter().filter_map(|edge| self.extreme_of(app, view, edge, axis, high));
        let best = found.max_by(|(_, a), (_, b)| if toward_q { reach(*a).total_cmp(&reach(*b)) } else { reach(*b).total_cmp(&reach(*a)) });
        best.map(|(corner, _)| corner)
    }

    /// The flat face beside this pick's edge that is square to `axis`, a direction on `view`'s own
    /// axes, as `drawing.dimension.add` takes a face.
    pub(super) fn face_across(&self, app: &SolveApp, view: u64, axis: Vec2) -> Option<Value> {
        let face = solidcraft_engine::cmd::drawing_picked_face_across(&app.session, view, &self.body, self.index(), &self.path, axis)?;
        Some(json!({"body": self.body, "index": face, "path": self.path}))
    }

    /// The edge as a drawing's record names it, found on the model now: `None` when it isn't found
    /// as one edge.
    pub(super) fn reference(&self, app: &SolveApp) -> Option<ModelEdge> {
        let pick = EdgePick::Index { body: self.body.clone(), index: self.index() };
        app.session.doc.edge_reference(&app.session.model, &pick, &self.path).ok()
    }

    /// Its shape on the view's own axes, before the view's turn on the sheet: what
    /// `drawing.dimension.add` reads a dimension's direction on (#27445). [`Picked::shape`] is for
    /// painting on the sheet.
    pub(super) fn on_view(&self) -> Shape {
        match self.shape {
            Shape::Straight(ends) => Shape::Straight(ends.map(|p| self.turn.back(p))),
            Shape::Round(centre) => Shape::Round(self.turn.back(centre)),
            Shape::Ellipse(centre) => Shape::Ellipse(centre.map(|c| self.turn.back(c))),
            Shape::Other => Shape::Other,
        }
    }

    pub(crate) fn is_outline(&self) -> bool {
        matches!(self.of, Of::Outline(_))
    }

    /// Its place on a flat pattern view's flat, as `drawing.dimension.add`'s flat kinds take one.
    pub(super) fn flat_place(&self) -> Option<Value> {
        let Of::Flat(place) = &self.of else { return None };
        Some(json!({ place.kind().name(): place.at() }))
    }

    /// Whether it is the outline of only part of a cylinder in its view, such as a fillet's
    /// quarter round: one of the cylinder's silhouettes is not on the body, so it has no diameter.
    pub(super) fn is_part_of_cylinder(&self) -> bool {
        self.outline.is_some_and(|outline| !outline.whole())
    }

    /// Whether `other` is this pick again: the same edge, or the same outline line (a cylinder's two
    /// outline lines share their face, so their strokes tell them apart), or the same line taken as
    /// the edge it traces.
    pub(super) fn same(&self, other: &Picked) -> bool {
        self.body == other.body && self.path == other.path && (self.stroke == other.stroke || (self.of == other.of && !self.is_outline()))
    }

    /// This outline pick as the edge it traces, drawn or not (#33716): what a tool takes when the
    /// outline itself makes no dimension. None for an edge, or an outline that traces none.
    pub(super) fn traced_edge(&self) -> Option<Picked> {
        self.traced.map(|index| Picked { of: Of::Edge(index), outline: None, round: None, ends: None, traced: None, ..self.clone() })
    }

    /// One end of a straight edge as a corner: named by the edges of this body that meet there
    /// so a corner shared with another touching body is unambiguous (#25108), falling back to the
    /// start point if no unique edge set names an end, or to the circle's centre when the edge is
    /// a round edge seen edge-on (#25581), or one `view` draws round ([`Picked::has_centre`]). In
    /// detail view `view`, an end its region shows (#37054).
    pub(super) fn end(&self, app: &SolveApp, view: u64) -> Option<Value> {
        let ends = solidcraft_engine::cmd::drawing_ends_to_measure(&app.session, view, &self.body, self.index(), &self.path);
        let pick = EdgePick::Index { body: self.body.clone(), index: self.index() };
        if let Ok(edges) = app.session.doc.edge_corner_edges(&app.session.model, &pick, &self.path, &ends) {
            let edges: Vec<Value> = edges.into_iter().map(|index| json!({"body": self.body, "index": index})).collect();
            return Some(json!({"edges": edges, "path": self.path}));
        }
        if let Ok(line) = app.session.doc.edge_line(&app.session.model, &pick, &self.path)
            && let Some(at) = ends.first().and_then(|&end| line.get(end))
        {
            return Some(json!({"point": [at.x, at.y, at.z], "path": self.path}));
        }
        self.has_centre(app, Some(view)).then(|| self.centre())
    }
}

/// The line under `point`, picked: on a drawn view, an edge of a body or the outline of its curved face.
/// A click (`draw`) draws the sheet's views out of date first, so it picks what the model is now;
/// a hover reads the sheet as it shows, so moving the pointer never draws a view on the window's
/// thread.
pub(super) fn pick(app: &mut SolveApp, sheet: u64, point: Vec2, band: f64, draw: bool) -> Result<Option<(u64, Picked)>, String> {
    pick_line(app, sheet, point, band, draw, false)
}

/// [`pick`], taking among the lines within `band` the one `want` says.
pub(super) fn pick_want(app: &mut SolveApp, sheet: u64, point: Vec2, band: f64, draw: bool, want: Want) -> Result<Option<(u64, Picked)>, String> {
    match want {
        Want::Nearest => return pick(app, sheet, point, band, draw),
        Want::ToCut => {
            let line = drawing_scene::line_shown_to_cut_at(&mut app.session, sheet, point, band);
            return Ok(line.map_err(|error| error.to_string())?.map(picked));
        }
        Want::Centre => {}
    }
    let hits = drawing_scene::lines_at(&mut app.session, sheet, point, band, draw).map_err(|error| error.to_string())?;
    let mut hits = hits.into_iter().map(picked);
    let Some(nearest) = hits.next() else { return Ok(None) };
    if markable(app, nearest.0, &nearest.1) {
        return Ok(Some(nearest));
    }
    Ok(Some(hits.find(|(view, line)| markable(app, *view, line)).unwrap_or(nearest)))
}

fn pick_line(app: &mut SolveApp, sheet: u64, point: Vec2, band: f64, draw: bool, prefer_hidden: bool) -> Result<Option<(u64, Picked)>, String> {
    let line = if prefer_hidden {
        drawing_scene::line_preferring_hidden(&mut app.session, sheet, point, band, draw)
    } else if draw {
        drawing_scene::line_at(&mut app.session, sheet, point, band)
    } else {
        drawing_scene::line_shown_at(&mut app.session, sheet, point, band)
    };
    Ok(line.map_err(|error| error.to_string())?.map(picked))
}

/// The view a line was found on, and the line as the drawing tools name it.
fn picked(hit: drawing_scene::LineHit) -> (u64, Picked) {
    let of = match hit.source {
        Source::Edge { edge, .. } => Of::Edge(edge),
        Source::Silhouette { face } => Of::Outline(face),
    };
    (
        hit.view,
        Picked {
            body: hit.body.body,
            of,
            path: hit.body.path,
            shape: shape_of(&hit.path),
            stroke: hit.path,
            turn: hit.turn,
            outline: None,
            round: None,
            ends: None,
            traced: None,
        },
    )
}

/// [`pick`], and on a flat pattern view, which draws no model lines, a place of its body's flat
/// (#19754): what the Dimension tool picks. The other tools never pick a flat's place.
pub(super) fn pick_with_flat(app: &mut SolveApp, sheet: u64, point: Vec2, band: f64, draw: bool) -> Result<Option<(u64, Picked)>, String> {
    let prefer_hidden = app.drawing_workspace.prefer_hidden_dimension;
    if let Some(hit) = pick_line(app, sheet, point, band, draw, prefer_hidden)? {
        return Ok(Some(hit));
    }
    let flat = drawing_scene::flat_line_at(&mut app.session, sheet, point, band, draw).map_err(|error| error.to_string())?;
    Ok(flat.map(|hit| {
        let picked = Picked {
            body: hit.body,
            of: Of::Flat(hit.place),
            path: Vec::new(),
            // Which way it is measured goes by its own ends, not by those the region leaves.
            shape: shape_of(&[hit.whole]),
            stroke: hit.path,
            turn: hit.turn,
            outline: None,
            round: None,
            ends: None,
            traced: None,
        };
        (hit.view, picked)
    }))
}

/// `picked` with its outline read: for an outline, the surface its face lies on ([`Picked::round`])
/// and, on a cylinder, the cylinder as `view` shows it and which of its silhouettes the picked
/// stroke is ([`Picked::outline`]), from a point in the stroke's middle; both on the model the view
/// draws. Read once at the click, since a hover need not know.
pub(super) fn with_outline(app: &SolveApp, view: u64, picked: Picked) -> Picked {
    let Of::Outline(face) = picked.of else { return picked };
    let at = picked.stroke.first().map(|seg| seg.point_at(0.5));
    let read = at.and_then(|at| solidcraft_engine::cmd::drawing_picked_outline(&app.session, view, &picked.body, face, &picked.path, at));
    Picked { outline: read.and_then(|r| r.outline), round: read.map(|r| r.round), ends: read.and_then(|r| r.ends), ..picked }
}

/// `picked`, read by [`with_outline`], with the edge its outline traces at `point`, where it was
/// clicked ([`Picked::traced`]).
pub(super) fn with_traced(app: &SolveApp, view: u64, picked: Picked, point: Vec2) -> Picked {
    let Of::Outline(face) = picked.of else { return picked };
    // Only these trace an edge a dimension can use instead: a whole cylinder's outline lines run
    // along none, and a cone's or a sphere's outline is its own size.
    if picked.round != Some(RoundFace::Torus) && !picked.is_part_of_cylinder() {
        return picked;
    }
    let traced = solidcraft_engine::cmd::drawing_traced_edge(&app.session, view, &picked.body, face, &picked.path, &picked.stroke, point, false);
    Picked { traced, ..picked }
}

/// Paints a picked edge's stroke, so the picks show: a straight one as one line from end to end of
/// `path`, which can be shorter than `shape` ([`Picked::stroke`]).
pub(super) fn paint_pick(painter: &egui::Painter, at: OnScreen, shape: Shape, path: &[Seg2]) {
    let stroke = egui::Stroke::new(2.5, Tokens::get().accent);
    if matches!(shape, Shape::Straight(_))
        && let Shape::Straight([a, b]) = shape_of(path)
    {
        painter.line_segment([at.screen(a), at.screen(b)], stroke);
        return;
    }
    for seg in path {
        let line: Vec<egui::Pos2> = (0..=24).map(|i| at.screen(seg.point_at(f64::from(i) / 24.0))).collect();
        painter.add(egui::Shape::line(line, stroke));
    }
}

/// The edge a click at `point` would pick, kept while the pointer rests there. None when the tool
/// picks nothing more (`more` false), where a click places what it picked instead.
pub(super) fn hovered(app: &mut SolveApp, at: OnScreen, sheet: u64, point: Vec2, band: f64, more: bool) -> Option<(u64, Picked)> {
    hovered_want(app, at, sheet, point, band, more, Want::Nearest)
}

/// [`hovered`], taking among the lines within `band` the one `want` says.
pub(super) fn hovered_want(app: &mut SolveApp, at: OnScreen, sheet: u64, point: Vec2, band: f64, more: bool, want: Want) -> Option<(u64, Picked)> {
    hovered_in(app, at, sheet, point, band, more, want, false)
}

/// [`hovered`], with a flat pattern view's places too ([`pick_with_flat`]): the Dimension tool's.
pub(super) fn hovered_with_flat(app: &mut SolveApp, at: OnScreen, sheet: u64, point: Vec2, band: f64, more: bool) -> Option<(u64, Picked)> {
    hovered_in(app, at, sheet, point, band, more, Want::Nearest, true)
}

#[allow(clippy::too_many_arguments)]
fn hovered_in(app: &mut SolveApp, at: OnScreen, sheet: u64, point: Vec2, band: f64, more: bool, want: Want, flat: bool) -> Option<(u64, Picked)> {
    if !more {
        app.drawing_workspace.edge_hover = None;
        return None;
    }
    let revision = app.session.revision;
    let drawn = drawing_scene::drawn_serial(&app.session);
    let prefer_hidden = flat && app.drawing_workspace.prefer_hidden_dimension;
    let kept = app
        .drawing_workspace
        .edge_hover
        .take()
        // A miss is not kept: the view under the pointer may be drawn since, and picking again
        // draws nothing ([`drawing_scene::line_shown_at`]). A line is kept only while the sheet is
        // as drawn when it was picked.
        .filter(|h| {
            h.sheet == sheet
                && h.want == want
                && h.revision == revision
                && h.drawn == drawn
                && h.flat == flat
                && h.prefer_hidden == prefer_hidden
                && h.hit.is_some()
                && h.at.dist(point) * at_scale(at) <= RELAYOUT_PX
        });
    let looked_up =
        |app: &mut SolveApp| if flat { pick_with_flat(app, sheet, point, band, false) } else { pick_want(app, sheet, point, band, false, want) };
    let hover = kept.unwrap_or_else(|| Hover { sheet, revision, drawn, at: point, want, flat, prefer_hidden, hit: looked_up(app).ok().flatten() });
    let hit = hover.hit.clone();
    app.drawing_workspace.edge_hover = Some(hover);
    hit
}

/// Paper points per millimetre on screen.
pub(super) fn at_scale(at: OnScreen) -> f64 {
    at.screen(Vec2::new(1.0, 0.0)).x as f64 - at.screen(Vec2::ZERO).x as f64
}

/// The body whose line is under the pointer, for tests.
#[cfg(test)]
pub(crate) fn hovered_body(app: &SolveApp) -> Option<&str> {
    app.drawing_workspace.edge_hover.as_ref().and_then(|h| h.hit.as_ref().map(|(_, picked)| picked.body.as_str()))
}

/// What is shaded under the pointer, for tests: its shape on paper.
#[cfg(test)]
pub(crate) fn hovered_shape(app: &SolveApp) -> Option<Shape> {
    app.drawing_workspace.edge_hover.as_ref().and_then(|h| h.hit.as_ref().map(|(_, picked)| picked.shape))
}
