//! Picking a line in a drawing view, shared by the Drawing tools that pick one (Dimension, Balloon,
//! Center Mark, Center Line): what is under the pointer ([`pick`]), shaded before the click and looked up once
//! for each place the pointer rests ([`hovered`]), and how the drawing commands name it
//! ([`Picked::edge`]). One tool is in hand at a time, so they share the one hover.
use std::collections::{BTreeMap, BTreeSet};

use cad_values::{Seg2, Vec2, Vec3};
use serde_json::{Value, json};
use solidcraft_engine::cmd::DrawingOutline;
use solidcraft_engine::{
    doc::drawing::{
        dimension::{CornerPick, EdgePick, ModelEdge, RoundFace},
        flat_ref::FlatRef,
    },
    drawing_dimension_paper::Turn,
    drawing_scene,
    geom::{Seg2Geom, Vec2Geom, Vec3Geom},
};
use solidcraft_kernel::hlr::Source;
use solidcraft_theme::Tokens;

use crate::{SolveApp, drawing_sheet_page::OnScreen};

/// How far the pointer moves on paper, in screen points, before what is under it is looked up again
/// (and the Dimension tool's preview, or a dragged dimension, laid out again).
pub(crate) const RELAYOUT_PX: f64 = 1.0;

/// Cached round-edge indices per `(view, body, path)` for one `(revision, drawn_serial)` of the
/// sheet, so hovering in Center Mark or Center Line over a view of a non-active configuration
/// evaluates that configuration at most once per body instead of once per pointer move.
#[derive(Default)]
pub(super) struct CentreCache {
    revision: u64,
    drawn: u64,
    by_body: BTreeMap<(u64, String, Vec<u64>), BTreeSet<usize>>,
}

impl CentreCache {
    /// Drops all cached round-edge sets when leaving the drawing workspace or changing tools.
    pub(super) fn clear(&mut self) {
        self.by_body.clear();
    }
}

/// What a click would pick where the pointer is, looked up once for each place the pointer rests:
/// it is shaded before the click, as a sketch shades the curve under the pointer.
pub(super) struct Hover {
    sheet: u64,
    revision: u64,
    /// The sheet as drawn when it was picked ([`drawing_scene::drawn_serial`]): a view drawn again
    /// since, as Update draws a held drawing's, may show other lines there.
    drawn: u64,
    at: Vec2,
    /// Whether places of a flat pattern view's flat were picked too ([`pick_with_flat`]).
    flat: bool,
    prefer_hidden: bool,
    hit: Option<(u64, Picked)>,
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
    /// revision, so it never outlives a moved view.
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
}

/// What drew a picked item: an edge of the body, the outline (silhouette) of its curved face, a
/// model vertex (corner), or—on a flat pattern view for the Dimension tool only—a place of the
/// body's flat (#19754).
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Of {
    Edge(usize),
    Outline(usize),
    Flat(FlatRef),
    /// A model vertex on the view: its topological vertex index on the uncut body (`None` on a
    /// section-cut body) and its exact 3D position in the view's world frame.
    Vertex {
        vertex: Option<usize>,
        point: Vec3,
    },
}

/// What a picked edge or vertex is on paper, read from the view's strokes or projected vertices.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Shape {
    /// A line from one end to the other.
    Straight([Vec2; 2]),
    /// A circle or an arc about its centre: drawn as arcs, or as short lines that all lie on one
    /// circle.
    Round(Vec2),
    /// A model vertex (corner) at its position on the sheet.
    Point(Vec2),
    /// Neither: a spline, or an ellipse a tilted circle makes.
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
            // A flat's place or a vertex is never named by a single edge/face index.
            Of::Flat(_) | Of::Vertex { .. } => usize::MAX,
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

    /// Serialises a resolved [`CornerPick`] into the `drawing.dimension.add` JSON parameter form
    /// carrying this pick's occurrence `path`.
    fn corner_pick_value(&self, pick: CornerPick) -> Option<Value> {
        match pick {
            CornerPick::Edges(edges) => {
                let edges: Vec<Value> = edges
                    .into_iter()
                    .filter_map(|e| match e {
                        EdgePick::Index { body, index } => Some(json!({"body": body, "index": index})),
                        EdgePick::Point(_) => None,
                    })
                    .collect();
                (!edges.is_empty()).then(|| json!({"edges": edges, "path": self.path}))
            }
            CornerPick::Point(p) => Some(json!({"point": [p.x, p.y, p.z], "path": self.path})),
            CornerPick::Centre(EdgePick::Index { body, index }) => Some(json!({"centre": {"body": body, "index": index}, "path": self.path})),
            CornerPick::Centre(EdgePick::Point(_)) | CornerPick::Intersection { .. } | CornerPick::Midpoint(_) | CornerPick::Extreme { .. } => None,
        }
    }

    /// A picked vertex as a `drawing.dimension.add` corner parameter: resolves on the session that
    /// drew `view` (so configured views match their own model), prefers naming the vertex by its
    /// body's incident edges so touching bodies stay unambiguous (#25108), and falls back to its
    /// exact 3D point when two edges share both ends so `which_end` disambiguates.
    pub(super) fn corner(&self, app: &SolveApp, view: u64) -> Option<Value> {
        let Of::Vertex { vertex, point } = self.of else { return None };
        let pick = solidcraft_engine::cmd::drawing_picked_vertex_corner(&app.session, view, &self.body, &self.path, vertex, point)?;
        self.corner_pick_value(pick)
    }

    /// Whether the engine finds this edge's centre in the model that drew `view`: it is a circle
    /// or an arc in the model. A curve round only as the view sees it, such as where two fillets
    /// meet (#25975), has a radius the engine measures but no centre to measure from.
    ///
    /// Results are cached per `(revision, drawn_serial, view, body, path)` in
    /// [`DrawingWorkspace::centre_cache`] so hovering across a view of a non-active configuration
    /// evaluates that configuration at most once per body.
    pub(super) fn has_centre(&self, app: &SolveApp, view: u64) -> bool {
        let (Of::Edge(index) | Of::Outline(index)) = self.of else { return false };
        let revision = app.session.revision;
        let drawn = drawing_scene::drawn_serial(&app.session);
        let key = (view, self.body.clone(), self.path.clone());
        if let Ok(cache) = app.drawing_workspace.centre_cache.try_borrow()
            && cache.revision == revision
            && cache.drawn == drawn
            && let Some(edges) = cache.by_body.get(&key)
        {
            return edges.contains(&index);
        }
        let edges: BTreeSet<usize> =
            solidcraft_engine::cmd::drawing_picked_body_round_edges(&app.session, view, &self.body, &self.path).into_iter().collect();
        let has = edges.contains(&index);
        if let Ok(mut cache) = app.drawing_workspace.centre_cache.try_borrow_mut() {
            if cache.revision != revision || cache.drawn != drawn {
                cache.revision = revision;
                cache.drawn = drawn;
                cache.by_body.clear();
            }
            cache.by_body.insert(key, edges);
        }
        has
    }

    /// The outermost point of this pick's circle or arc along `axis`, a direction on `view`'s own
    /// axes (the farthest that way with `high`), as `drawing.dimension.add` takes a corner of a
    /// dimension measured along `axis`: named by the edge and the side, so another corner or arc
    /// at that point doesn't take its place. `None` when the edge doesn't reach it.
    pub(super) fn extreme(&self, app: &SolveApp, view: u64, axis: Vec2, high: bool) -> Option<Value> {
        solidcraft_engine::cmd::drawing_picked_extreme(&app.session, view, &self.body, self.index(), &self.path, axis, high)?;
        let side = if high { "high" } else { "low" };
        Some(json!({"extreme": {"body": self.body, "index": self.index()}, "side": side, "path": self.path}))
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
        let (Of::Edge(index) | Of::Outline(index)) = self.of else { return None };
        let pick = EdgePick::Index { body: self.body.clone(), index };
        app.session.doc.edge_reference(&app.session.model, &pick, &self.path).ok()
    }

    /// Its shape on the view's own axes, before the view's turn on the sheet: what
    /// `drawing.dimension.add` reads a dimension's direction on (#27445). [`Picked::shape`] is for
    /// painting on the sheet.
    pub(super) fn on_view(&self) -> Shape {
        match self.shape {
            Shape::Straight(ends) => Shape::Straight(ends.map(|p| self.turn.back(p))),
            Shape::Round(centre) => Shape::Round(self.turn.back(centre)),
            Shape::Point(point) => Shape::Point(self.turn.back(point)),
            Shape::Other => Shape::Other,
        }
    }

    pub(crate) fn is_outline(&self) -> bool {
        matches!(self.of, Of::Outline(_))
    }

    pub(super) fn is_vertex(&self) -> bool {
        matches!(self.of, Of::Vertex { .. })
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

    /// Whether `other` is this pick again: the same edge, the same vertex, or the same outline
    /// line (a cylinder's two outline lines share their face, so their strokes tell them apart).
    pub(super) fn same(&self, other: &Picked) -> bool {
        self.body == other.body
            && self.path == other.path
            && match (&self.of, &other.of) {
                (Of::Vertex { point: a, .. }, Of::Vertex { point: b, .. }) => a.dist(*b) <= 1e-6,
                (a, b) => a == b && (!self.is_outline() || self.stroke == other.stroke),
            }
    }

    /// One end of a straight edge as a corner on the session that drew `view`: named by the edges
    /// of this body that meet there so a corner shared with another touching body is unambiguous
    /// (#25108), falling back to the start point if no unique edge set names an end, or to the
    /// circle's centre when the edge is a round edge seen edge-on (#25581). In detail view `view`,
    /// an end its region shows (#37054).
    pub(super) fn end(&self, app: &SolveApp, view: u64) -> Option<Value> {
        let (Of::Edge(index) | Of::Outline(index)) = self.of else { return None };
        let pick = solidcraft_engine::cmd::drawing_picked_edge_end(&app.session, view, &self.body, index, &self.path)?;
        self.corner_pick_value(pick)
    }
}

/// The line under `point`, picked: on a drawn view, an edge of a body or the outline of its curved face.
/// A click (`draw`) draws the sheet's views out of date first, so it picks what the model is now;
/// a hover reads the sheet as it shows, so moving the pointer never draws a view on the window's
/// thread.
pub(super) fn pick(app: &mut SolveApp, sheet: u64, point: Vec2, band: f64, draw: bool) -> Result<Option<(u64, Picked)>, String> {
    Ok(line_under(app, sheet, point, band, draw, false)?.map(picked_line))
}

fn line_under(
    app: &mut SolveApp,
    sheet: u64,
    point: Vec2,
    band: f64,
    draw: bool,
    prefer_hidden: bool,
) -> Result<Option<drawing_scene::LineHit>, String> {
    let line = if prefer_hidden {
        drawing_scene::line_preferring_hidden(&mut app.session, sheet, point, band, draw)
    } else if draw {
        drawing_scene::line_at(&mut app.session, sheet, point, band)
    } else {
        drawing_scene::line_shown_at(&mut app.session, sheet, point, band)
    };
    line.map_err(|error| error.to_string())
}

/// `hit` as a pick: the view it is on, and the edge or outline it names.
fn picked_line(hit: drawing_scene::LineHit) -> (u64, Picked) {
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
        },
    )
}

/// The paper span of a line hit's stroke, used to keep the middle half of short edges and arcs
/// pickable without endpoint vertices swallowing them at fit-sheet zoom.
fn stroke_span(path: &[Seg2]) -> f64 {
    path.iter().map(Seg2Geom::bounds).reduce(|a, b| a.union(&b)).map_or(0.0, |b| b.diagonal())
}

/// [`pick`], with visible model vertices (with corner priority over incident edges) and, on a flat
/// pattern view, places of its body's flat (#19754): what the Dimension tool picks. The other tools
/// pick edges only ([`pick`]).
pub(super) fn pick_with_flat(app: &mut SolveApp, sheet: u64, point: Vec2, band: f64, draw: bool) -> Result<Option<(u64, Picked)>, String> {
    let vertex_fn = if draw { drawing_scene::vertex_at } else { drawing_scene::vertex_shown_at };
    let vertex = vertex_fn(&mut app.session, sheet, point, band).map_err(|error| error.to_string())?;
    let prefer_hidden = app.drawing_workspace.prefer_hidden_dimension;
    let line = line_under(app, sheet, point, band, draw, prefer_hidden)?;
    let vertex_wins = match (&vertex, &line) {
        (Some(_), None) => true,
        (Some(v), Some(l)) => {
            let priority = (band * 0.5).min(stroke_span(&l.path) * 0.25);
            v.distance_mm <= priority || v.distance_mm <= l.distance_mm + 1e-3
        }
        (None, _) => false,
    };
    if vertex_wins && let Some(hit) = vertex {
        return Ok(Some((
            hit.view,
            Picked {
                body: hit.body.body,
                of: Of::Vertex { vertex: hit.vertex, point: hit.point_3d },
                path: hit.body.path,
                shape: Shape::Point(hit.point_mm),
                stroke: Vec::new(),
                turn: hit.turn,
                outline: None,
                round: None,
                ends: None,
            },
        )));
    }
    if let Some(hit) = line {
        return Ok(Some(picked_line(hit)));
    }
    let flat = drawing_scene::flat_line_at(&mut app.session, sheet, point, band, draw).map_err(|error| error.to_string())?;
    Ok(flat.map(|hit| {
        let picked = Picked {
            body: hit.body,
            of: Of::Flat(hit.place),
            path: Vec::new(),
            shape: shape_of(&hit.path),
            stroke: hit.path,
            turn: hit.turn,
            outline: None,
            round: None,
            ends: None,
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

/// Paints a picked edge's stroke or a picked vertex's marker, so the picks show.
pub(super) fn paint_pick(painter: &egui::Painter, at: OnScreen, shape: Shape, path: &[Seg2]) {
    let accent = Tokens::get().accent;
    if let Shape::Point(p) = shape {
        let sp = at.screen(p);
        painter.circle_filled(sp, 3.5, accent);
        painter.circle_stroke(sp, 6.0, egui::Stroke::new(1.5, accent));
        return;
    }
    let stroke = egui::Stroke::new(2.5, accent);
    if let Shape::Straight([a, b]) = shape {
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
    hovered_in(app, at, sheet, point, band, more, false)
}

/// [`hovered`], with a flat pattern view's places too ([`pick_with_flat`]): the Dimension tool's.
pub(super) fn hovered_with_flat(app: &mut SolveApp, at: OnScreen, sheet: u64, point: Vec2, band: f64, more: bool) -> Option<(u64, Picked)> {
    hovered_in(app, at, sheet, point, band, more, true)
}

fn hovered_in(app: &mut SolveApp, at: OnScreen, sheet: u64, point: Vec2, band: f64, more: bool, flat: bool) -> Option<(u64, Picked)> {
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
                && h.revision == revision
                && h.drawn == drawn
                && h.flat == flat
                && h.prefer_hidden == prefer_hidden
                && h.hit.is_some()
                && h.at.dist(point) * at_scale(at) <= RELAYOUT_PX
        });
    let looked_up = |app: &mut SolveApp| if flat { pick_with_flat(app, sheet, point, band, false) } else { pick(app, sheet, point, band, false) };
    let hover = kept.unwrap_or_else(|| Hover { sheet, revision, drawn, at: point, flat, prefer_hidden, hit: looked_up(app).ok().flatten() });
    let hit = hover.hit.clone();
    app.drawing_workspace.edge_hover = Some(hover);
    hit
}

/// Paper points per millimetre on screen.
pub(super) fn at_scale(at: OnScreen) -> f64 {
    at.screen(Vec2::new(1.0, 0.0)).x as f64 - at.screen(Vec2::ZERO).x as f64
}

/// What is shaded under the pointer, for tests: its shape on paper.
#[cfg(test)]
pub(crate) fn hovered_shape(app: &SolveApp) -> Option<Shape> {
    app.drawing_workspace.edge_hover.as_ref().and_then(|h| h.hit.as_ref().map(|(_, picked)| picked.shape))
}
