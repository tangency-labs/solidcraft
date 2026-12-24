//! Picking a line in a drawing view, shared by the Drawing tools that pick one (Dimension, Balloon,
//! Center Mark, Center Line): what is under the pointer ([`pick`]), shaded before the click and looked up once
//! for each place the pointer rests ([`hovered`]), and how the drawing commands name it
//! ([`Picked::edge`]). One tool is in hand at a time, so they share the one hover.
use cad_values::{Seg2, Vec2};
use serde_json::{Value, json};
use solidcraft_engine::cmd::DrawingOutline;
use solidcraft_engine::{
    doc::drawing::{
        dimension::{EdgePick, ModelEdge, RoundFace},
        flat_ref::FlatRef,
    },
    drawing_dimension_paper::Turn,
    drawing_scene,
    geom::{Seg2Geom, Vec2Geom},
};
use solidcraft_kernel::hlr::Source;
use solidcraft_theme::Tokens;

use crate::{SolveApp, drawing_sheet_page::OnScreen};

/// How far the pointer moves on paper, in screen points, before what is under it is looked up again
/// (and the Dimension tool's preview, or a dragged dimension, laid out again).
pub(crate) const RELAYOUT_PX: f64 = 3.0;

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

    /// Whether the engine finds this edge's centre: it is a circle or an arc in the model. A curve
    /// round only as the view sees it, such as where two fillets meet (#25975), has a radius the
    /// engine measures but no centre to measure from.
    pub(super) fn has_centre(&self, app: &SolveApp) -> bool {
        let pick = EdgePick::Index { body: self.body.clone(), index: self.index() };
        app.session.doc.edge_is_round(&app.session.model, &pick, &self.path)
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
    /// outline lines share their face, so their strokes tell them apart).
    pub(super) fn same(&self, other: &Picked) -> bool {
        self.body == other.body && self.of == other.of && self.path == other.path && (!self.is_outline() || self.stroke == other.stroke)
    }

    /// One end of a straight edge as a corner: named by the edges of this body that meet there
    /// so a corner shared with another touching body is unambiguous (#25108), falling back to the
    /// start point if no unique edge set names an end, or to the circle's centre when the edge is
    /// a round edge seen edge-on (#25581). In detail view `view`, an end its region shows (#37054).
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
        app.session.doc.edge_is_round(&app.session.model, &pick, &self.path).then(|| self.centre())
    }

    /// Resolves a snapped point (`Endpoint`, `Midpoint`, or `Center`) on this edge into the exact
    /// JSON corner reference accepted by `drawing.dimension.add`.
    pub(super) fn snap_point(&self, app: &SolveApp, snap: SnapKind) -> Option<Value> {
        let pick = EdgePick::Index { body: self.body.clone(), index: self.index() };
        match snap {
            SnapKind::Center(_) => self.has_centre(app).then(|| self.centre()),
            SnapKind::Midpoint(_) => Some(json!({"midpoint": self.edge()})),
            SnapKind::Endpoint(paper_pt) => {
                let Shape::Straight([a, b]) = self.shape else { return None };
                let end_idx = usize::from(paper_pt.dist(b) < paper_pt.dist(a));
                if let Ok(edges) = app.session.doc.edge_corner_edges(&app.session.model, &pick, &self.path, &[end_idx]) {
                    let edges: Vec<Value> = edges.into_iter().map(|index| json!({"body": self.body, "index": index})).collect();
                    return Some(json!({"edges": edges, "path": self.path}));
                }
                let line = app.session.doc.edge_line(&app.session.model, &pick, &self.path).ok()?;
                let at = line.get(end_idx)?;
                Some(json!({"point": [at.x, at.y, at.z], "path": self.path}))
            }
        }
    }
}

/// The line under `point`, picked: on a drawn view, an edge of a body or the outline of its curved face.
/// A click (`draw`) draws the sheet's views out of date first, so it picks what the model is now;
/// a hover reads the sheet as it shows, so moving the pointer never draws a view on the window's
/// thread.
pub(super) fn pick(app: &mut SolveApp, sheet: u64, point: Vec2, band: f64, draw: bool) -> Result<Option<(u64, Picked)>, String> {
    pick_line(app, sheet, point, band, draw, false)
}

fn pick_line(app: &mut SolveApp, sheet: u64, point: Vec2, band: f64, draw: bool, prefer_hidden: bool) -> Result<Option<(u64, Picked)>, String> {
    let line = if prefer_hidden {
        drawing_scene::line_preferring_hidden(&mut app.session, sheet, point, band, draw)
    } else if draw {
        drawing_scene::line_at(&mut app.session, sheet, point, band)
    } else {
        drawing_scene::line_shown_at(&mut app.session, sheet, point, band)
    };
    let Some(hit) = line.map_err(|error| error.to_string())? else { return Ok(None) };
    let of = match hit.source {
        Source::Edge { edge, .. } => Of::Edge(edge),
        Source::Silhouette { face } => Of::Outline(face),
    };
    Ok(Some((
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
    )))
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

/// Paints an edge or circle hovered under the pointer with a subtle halo so it stands out before
/// clicking, distinct from an already-picked edge ([`paint_picked`]).
pub(super) fn paint_hover(painter: &egui::Painter, at: OnScreen, shape: Shape, path: &[Seg2]) {
    let accent = Tokens::get().accent;
    let halo = egui::Stroke::new(3.5, accent.gamma_multiply(0.20));
    let core = egui::Stroke::new(1.5, accent);
    paint_stroke(painter, at, shape, path, halo);
    paint_stroke(painter, at, shape, path, core);
}

/// Key snap point detected on a hovered drawing edge, matching Inventor / Solid Edge glyphs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum SnapKind {
    Endpoint(Vec2),
    Midpoint(Vec2),
    Center(Vec2),
}

/// Returns the closest key snap point (endpoint, midpoint, or centre) on `shape` within
/// `snap_radius` paper millimetres of `point`.
pub(super) fn snap_on_shape(point: Vec2, shape: Shape, snap_radius: f64) -> Option<SnapKind> {
    let radius = snap_radius.max(0.0);
    let mut best: Option<(f64, SnapKind)> = None;
    let mut consider = |pt: Vec2, kind: SnapKind| {
        let d = point.dist(pt);
        if d <= radius && best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, kind));
        }
    };
    match shape {
        Shape::Straight([a, b]) => {
            consider(a, SnapKind::Endpoint(a));
            consider(b, SnapKind::Endpoint(b));
            let mid = (a + b) * 0.5;
            consider(mid, SnapKind::Midpoint(mid));
        }
        Shape::Round(centre) => {
            consider(centre, SnapKind::Center(centre));
        }
        Shape::Other => {}
    }
    best.map(|(_, kind)| kind)
}

/// Paints a crisp CAD snap glyph (square = Endpoint, triangle = Midpoint, crosshair circle = Center)
/// with a short label next to the cursor so the user knows exactly what point will be caught.
pub(super) fn paint_snap_marker(painter: &egui::Painter, at: OnScreen, snap: SnapKind) {
    let t = Tokens::get();
    let accent = t.accent;
    let bg = t.panel;
    let border = egui::Stroke::new(2.0, accent);
    let r = 5.0;
    let (screen, label) = match snap {
        SnapKind::Endpoint(p) => {
            let s = at.screen(p);
            let rect = egui::Rect::from_center_size(s, egui::vec2(r * 2.0, r * 2.0));
            painter.rect_filled(rect, 0.0, bg);
            painter.rect_stroke(rect, 0.0, border, egui::StrokeKind::Outside);
            (s, "Endpoint")
        }
        SnapKind::Midpoint(p) => {
            let s = at.screen(p);
            let pts = vec![
                egui::pos2(s.x, s.y - r - 1.0),
                egui::pos2(s.x + r + 1.0, s.y + r),
                egui::pos2(s.x - r - 1.0, s.y + r),
            ];
            painter.add(egui::Shape::convex_polygon(pts, bg, border));
            (s, "Midpoint")
        }
        SnapKind::Center(p) => {
            let s = at.screen(p);
            painter.circle_filled(s, r, bg);
            painter.circle_stroke(s, r, border);
            painter.line_segment([egui::pos2(s.x - r - 2.0, s.y), egui::pos2(s.x + r + 2.0, s.y)], border);
            painter.line_segment([egui::pos2(s.x, s.y - r - 2.0), egui::pos2(s.x, s.y + r + 2.0)], border);
            (s, "Center")
        }
    };
    let pos = egui::pos2(screen.x + r + 5.0, screen.y - r - 8.0);
    let font = egui::FontId::proportional(t.font_small);
    let galley = painter.layout_no_wrap(label.to_owned(), font, accent);
    let text_bg = egui::Rect::from_min_size(pos - egui::vec2(3.0, 1.0), galley.size() + egui::vec2(6.0, 2.0));
    painter.rect_filled(text_bg, 2.0, bg.gamma_multiply(0.9));
    painter.galley(pos, galley, accent);
}

/// Paints an already-picked edge or circle with a crisp contrast rim, clear selection colour,
/// and small endpoint / centre markers so picked geometry is unmistakable without looking thick.
pub(super) fn paint_picked(painter: &egui::Painter, at: OnScreen, shape: Shape, path: &[Seg2]) {
    let t = Tokens::get();
    let rim = egui::Stroke::new(4.0, t.sel_edge_rim.gamma_multiply(0.45));
    let core = egui::Stroke::new(2.0, t.sel_edge);
    paint_stroke(painter, at, shape, path, rim);
    paint_stroke(painter, at, shape, path, core);
    match shape {
        Shape::Straight([a, b]) => {
            for pt in [at.screen(a), at.screen(b)] {
                painter.circle_filled(pt, 2.5, t.sel_edge);
                painter.circle_stroke(pt, 2.5, egui::Stroke::new(0.8, t.sel_edge_rim));
            }
        }
        Shape::Round(centre) => {
            let pt = at.screen(centre);
            painter.circle_filled(pt, 2.5, t.sel_edge);
            painter.circle_stroke(pt, 2.5, egui::Stroke::new(0.8, t.sel_edge_rim));
        }
        Shape::Other => {}
    }
}

/// Paints a picked edge's stroke, so the picks show.
#[allow(dead_code)]
pub(super) fn paint_pick(painter: &egui::Painter, at: OnScreen, shape: Shape, path: &[Seg2]) {
    paint_picked(painter, at, shape, path);
}

fn paint_stroke(painter: &egui::Painter, at: OnScreen, shape: Shape, path: &[Seg2], stroke: egui::Stroke) {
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
        // Cache both hits and misses while the pointer rests within `RELAYOUT_PX` and the sheet
        // has not been redrawn; avoids rescanning every line on the view over empty paper.
        .filter(|h| {
            h.sheet == sheet
                && h.revision == revision
                && h.drawn == drawn
                && h.flat == flat
                && h.prefer_hidden == prefer_hidden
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
