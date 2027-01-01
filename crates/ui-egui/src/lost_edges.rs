//! Marks in the view where the missing edges of a Fillet or Chamfer were: a red ring at the point
//! each was picked at, and the whole edge as a dashed line. A design saved before edges kept their
//! shape has only the way a straight one ran: a short dashed line, which does not claim where the edge
//! ended. Display only: nothing here is picked or decides anything about the model.
use crate::SolveApp;
use crate::dialogs::Dialog;
use crate::viewport::{LOST_SOURCE_RING, Proj};
use cad_values::Vec3;
use egui::{Pos2, Stroke};
use solidcraft_engine::doc::{EdgeRef, Feature, FeatureKind, IDENTITY, Mat, ModelState, apply_point, apply_vector};
use solidcraft_engine::geom::Aabb3;
use solidcraft_engine::{Sel, Session};
use solidcraft_theme::Tokens;
use std::sync::{Arc, Weak};

/// How far the short dashed line runs to each side of the ring's centre, in points, seen square on.
const REACH: f32 = 30.0;
/// The ring's radius while the edge's row in the Edges list is under the pointer.
const LIT_RING: f32 = 11.0;

/// Where a missing edge was, in the world.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LostEdge {
    pub at: Vec3,
    /// The way a straight edge ran; zero for a curved one, or where none was saved.
    pub dir: Vec3,
    /// Points along the whole edge; none where its shape was not saved.
    pub shape: Vec<Vec3>,
    /// Its row in the Edges list is under the pointer.
    pub lit: bool,
}

/// The missing edges of the failed Fillets and Chamfers selected, kept while the selection and the
/// model stay as they are: finding them looks through each body's names, too much for every frame.
#[derive(Default)]
pub(crate) struct Cache {
    session: u64,
    revision: u64,
    model: Weak<ModelState>,
    ids: Vec<u64>,
    /// Each feature, and which of its picks are missing.
    found: Vec<(u64, Vec<usize>)>,
}

fn picks(f: &Feature) -> &[solidcraft_engine::doc::Position] {
    match &f.kind {
        FeatureKind::Fillet { edges, .. } | FeatureKind::Chamfer { edges, .. } => edges,
        _ => &[],
    }
}

/// What `f` keeps of the edge it was given at `p`.
fn kept(f: &Feature, p: Vec3) -> Option<&EdgeRef> {
    let index = picks(f).iter().position(|q| q.0 == p);
    index.and_then(|i| f.edge_refs.get(i))
}

/// Where the view draws component `component`'s features. `None` where it can't be placed.
fn frame(s: &Session, component: u64) -> Option<Mat> {
    if component == 0 {
        return Some(IDENTITY);
    }
    s.occurrence_placement(&s.feature_path(component)).ok().map(|p| p.world)
}

fn place(frame: &Mat, p: Vec3, kept: Option<&EdgeRef>, lit: bool) -> Option<LostEdge> {
    let (at, dir) = (apply_point(frame, p), apply_vector(frame, kept.map_or(Vec3::ZERO, |r| r.dir)));
    let mut shape: Vec<Vec3> = kept.map_or(&[][..], |r| r.shape_at(p)).iter().map(|q| apply_point(frame, *q)).collect();
    if !shape.iter().all(|q| q.is_finite()) {
        shape.clear();
    }
    (at.is_finite() && dir.is_finite()).then_some(LostEdge { at, dir, shape, lit })
}

/// The missing edges to mark: those the open Fillet or Chamfer editor lists, so that a mark goes
/// when its row does; with no window open, those of each selected Fillet or Chamfer that failed.
pub(crate) fn shown(app: &SolveApp) -> Vec<LostEdge> {
    let s = &app.session;
    let Some(d) = &app.dialog else { return selected(app) };
    if d.missing_edges.is_empty() {
        return Vec::new();
    }
    let Some(f) = d.editing.and_then(|(id, _)| s.doc.feature(id)) else { return Vec::new() };
    let Some(frame) = frame(s, f.component) else { return Vec::new() };
    let rows = d.missing_edges.iter().enumerate();
    rows.filter_map(|(row, &p)| place(&frame, p, kept(f, p), d.missing_hover == Some(row))).collect()
}

fn selected(app: &SolveApp) -> Vec<LostEdge> {
    let s = &app.session;
    let failed = |id: u64| s.model.result(id).is_some_and(|r| r.error.is_some() && !r.skipped && !r.stale);
    let ids: Vec<u64> = s
        .selection
        .iter()
        .filter_map(|sel| if let Sel::Feature { id } = sel { Some(*id) } else { None })
        .filter(|&id| s.doc.feature(id).is_some_and(|f| !picks(f).is_empty()) && failed(id) && s.feature_placement_visible(id))
        .collect();
    if ids.is_empty() {
        return Vec::new();
    }
    let Ok(mut cache) = app.viewport.lost_edges.lock() else { return Vec::new() };
    let model = s.model.state();
    if cache.session != s.uid || cache.revision != s.revision || cache.ids != ids || Weak::as_ptr(&cache.model) != Arc::as_ptr(&model) {
        let found = ids.iter().filter_map(|&id| s.doc.feature(id)).map(|f| (f.id, missing(s, f))).collect();
        *cache = Cache { session: s.uid, revision: s.revision, model: Arc::downgrade(&model), ids, found };
    }
    let placed = |(id, edges): &(u64, Vec<usize>)| {
        let f = s.doc.feature(*id)?;
        let frame = frame(s, f.component)?;
        Some(edges.iter().filter_map(|&i| place(&frame, picks(f).get(i)?.0, f.edge_refs.get(i), false)).collect::<Vec<_>>())
    };
    cache.found.iter().filter_map(placed).flatten().collect()
}

/// Which picks of `f` are missing, found as its own evaluation looks for them.
fn missing(s: &Session, f: &Feature) -> Vec<usize> {
    solidcraft_engine::doc::lost_blend_picks(&s.doc, &s.model.state_before(f.id), f).unwrap_or_default()
}

/// The dashed lines of `edge` on screen: the whole edge, in several pieces where part of it is behind
/// the eye, or the short line through its mark where its shape is not known.
pub(crate) fn lines(proj: &Proj, edge: &LostEdge) -> Vec<Vec<Pos2>> {
    if edge.shape.is_empty() {
        let Some(at) = proj.to_screen(edge.at) else { return Vec::new() };
        return ends(proj, edge).into_iter().map(|end| vec![at, end]).collect();
    }
    let mut out: Vec<Vec<Pos2>> = Vec::new();
    let mut joined = false;
    for pair in edge.shape.windows(2) {
        let &[a, b] = pair else { continue };
        let (from, to) = (proj.to_screen(a), proj.to_screen(b));
        let Some((begin, end)) = from.or_else(|| last_seen(proj, b, a)).zip(to.or_else(|| last_seen(proj, a, b))) else { continue };
        match out.last_mut().filter(|_| joined) {
            Some(line) => line.push(end),
            None => out.push(vec![begin, end]),
        }
        joined = to.is_some();
    }
    out
}

/// Where the way from `seen` to `hidden`, a point behind the eye, leaves the view: far off screen
/// unless it runs at the eye. `None` when `seen` is behind the eye too.
fn last_seen(proj: &Proj, mut seen: Vec3, mut hidden: Vec3) -> Option<Pos2> {
    let mut at = proj.to_screen(seen)?;
    for _ in 0..20 {
        let middle = (seen + hidden) * 0.5;
        match proj.to_screen(middle) {
            Some(p) => (seen, at) = (middle, p),
            None => hidden = middle,
        }
    }
    Some(at)
}

/// The ends on screen of the short dashed line through `edge`'s mark, one to each side; none for an edge
/// with no direction. Seen end on, the line shrinks into the ring.
pub(crate) fn ends(proj: &Proj, edge: &LostEdge) -> Vec<Pos2> {
    // At the mark's own depth: in perspective the line keeps its length near and far.
    let reach = f64::from(REACH) * 2.0 * proj.cam.half_height_at(edge.at) / f64::from(proj.rect.height().max(1.0));
    let ways = if edge.dir == Vec3::ZERO { vec![] } else { vec![edge.dir, edge.dir * -1.0] };
    ways.into_iter().filter_map(|way| proj.to_screen(edge.at + way * reach)).collect()
}

pub(crate) fn paint(app: &SolveApp, painter: &egui::Painter, proj: &Proj) {
    let colour = Tokens::get().sketch_lost;
    for edge in shown(app) {
        let (ring, width) = if edge.lit { (LIT_RING, 3.0) } else { (LOST_SOURCE_RING, 2.0) };
        for line in lines(proj, &edge) {
            // Cut to the view: an end beside the eye lies any distance off screen.
            painter.extend(crate::ui_kit::dashed_line(&line, painter.clip_rect(), Stroke::new(width, colour), 5.0, 3.0));
        }
        // The ring may be behind the eye while part of the edge is not.
        let Some(at) = proj.to_screen(edge.at) else { continue };
        painter.circle_stroke(at, ring, Stroke::new(width, colour));
        painter.circle_filled(at, width, colour);
    }
}

/// Bring the missing edge in row `row` of `d`'s Edges list, all of it, into the middle of the view, with
/// enough of the part around it to tell where it was. The view keeps its direction.
pub(crate) fn zoom_to(app: &mut SolveApp, d: &Dialog, row: usize) {
    let s = &app.session;
    let Some(f) = d.editing.and_then(|(id, _)| s.doc.feature(id)) else { return };
    let Some(&p) = d.missing_edges.get(row) else { return };
    let Some(edge) = frame(s, f.component).and_then(|frame| place(&frame, p, kept(f, p), false)) else { return };
    // The body as it was when the edge was picked: the one there is now may have lost that side.
    let body = kept(f, p).map(|r| Aabb3 { min: r.min, max: r.max }.diagonal());
    let size = body.filter(|size| size.is_finite() && *size > 0.0).unwrap_or_else(|| crate::viewport::scene_radius(app));
    let half = Vec3::new(size, size, size) * 0.1;
    let mut bounds = Aabb3 { min: edge.at - half, max: edge.at + half };
    for q in edge.shape {
        bounds.add(q - half);
        bounds.add(q + half);
    }
    app.fit_bounds(bounds);
}
