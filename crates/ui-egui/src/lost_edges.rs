//! Marks in the view where the missing edges of a Fillet or Chamfer were: a red ring at the point
//! each was picked at, and for a straight edge a short dashed line the way it ran. The design keeps
//! no more of an edge than that, so the line does not claim where the edge ended. Display only:
//! nothing here is picked or decides anything about the model.
use crate::SolveApp;
use crate::dialogs::Dialog;
use crate::viewport::{LOST_SOURCE_RING, Proj};
use cad_values::Vec3;
use egui::{Pos2, Stroke};
use solidcraft_engine::doc::{Feature, FeatureKind, IDENTITY, Mat, ModelState, apply_point, apply_vector};
use solidcraft_engine::geom::Aabb3;
use solidcraft_engine::{Sel, Session};
use solidcraft_theme::Tokens;
use std::sync::{Arc, Weak};

/// How far the dashed line runs to each side of the ring's centre, in points, seen square on.
const REACH: f32 = 30.0;
/// The ring's radius while the edge's row in the Edges list is under the pointer.
const LIT_RING: f32 = 11.0;

/// Where a missing edge was, in the world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LostEdge {
    pub at: Vec3,
    /// The way a straight edge ran; zero for a curved one, or where none was saved.
    pub dir: Vec3,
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
    /// Each feature's component, and its missing edges as saved: the point and the direction.
    found: Vec<(u64, Vec<(Vec3, Vec3)>)>,
}

fn picks(f: &Feature) -> &[solidcraft_engine::doc::Position] {
    match &f.kind {
        FeatureKind::Fillet { edges, .. } | FeatureKind::Chamfer { edges, .. } => edges,
        _ => &[],
    }
}

/// The way the edge `f` was given at `p` ran.
fn direction(f: &Feature, p: Vec3) -> Vec3 {
    let index = picks(f).iter().position(|q| q.0 == p);
    index.and_then(|i| f.edge_refs.get(i)).map_or(Vec3::ZERO, |r| r.dir)
}

/// Where the view draws component `component`'s features. `None` where it can't be placed.
fn frame(s: &Session, component: u64) -> Option<Mat> {
    if component == 0 {
        return Some(IDENTITY);
    }
    s.occurrence_placement(&s.feature_path(component)).ok().map(|p| p.world)
}

fn place(frame: &Mat, at: Vec3, dir: Vec3, lit: bool) -> Option<LostEdge> {
    let (at, dir) = (apply_point(frame, at), apply_vector(frame, dir));
    (at.is_finite() && dir.is_finite()).then_some(LostEdge { at, dir, lit })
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
    rows.filter_map(|(row, &p)| place(&frame, p, direction(f, p), d.missing_hover == Some(row))).collect()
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
        let found = ids.iter().filter_map(|&id| s.doc.feature(id)).map(|f| (f.component, missing(s, f))).collect();
        *cache = Cache { session: s.uid, revision: s.revision, model: Arc::downgrade(&model), ids, found };
    }
    let placed = |(component, edges): &(u64, Vec<(Vec3, Vec3)>)| {
        let frame = frame(s, *component);
        edges.iter().filter_map(|&(at, dir)| place(frame.as_ref()?, at, dir, false)).collect::<Vec<_>>()
    };
    cache.found.iter().flat_map(placed).collect()
}

/// The missing edges of `f` as saved, found as its own evaluation looks for them.
fn missing(s: &Session, f: &Feature) -> Vec<(Vec3, Vec3)> {
    let lost = solidcraft_engine::doc::lost_blend_picks(&s.doc, &s.model.state_before(f.id), f).unwrap_or_default();
    lost.iter().filter_map(|&i| Some((picks(f).get(i)?.0, f.edge_refs.get(i).map_or(Vec3::ZERO, |r| r.dir)))).collect()
}

/// The ends on screen of the dashed line through `edge`'s mark, one to each side; none for an edge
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
        let Some(at) = proj.to_screen(edge.at) else { continue };
        let (ring, width) = if edge.lit { (LIT_RING, 3.0) } else { (LOST_SOURCE_RING, 2.0) };
        for end in ends(proj, &edge) {
            // Cut to the view: an end beside the eye lies any distance off screen.
            painter.extend(crate::ui_kit::dashed_line(&[at, end], painter.clip_rect(), Stroke::new(width, colour), 5.0, 3.0));
        }
        painter.circle_stroke(at, ring, Stroke::new(width, colour));
        painter.circle_filled(at, width, colour);
    }
}

/// Bring the missing edge in row `row` of `d`'s Edges list into the middle of the view, with
/// enough of the part around it to tell where it was. The view keeps its direction.
pub(crate) fn zoom_to(app: &mut SolveApp, d: &Dialog, row: usize) {
    let s = &app.session;
    let Some(f) = d.editing.and_then(|(id, _)| s.doc.feature(id)) else { return };
    let Some(&p) = d.missing_edges.get(row) else { return };
    let Some(edge) = frame(s, f.component).and_then(|frame| place(&frame, p, Vec3::ZERO, false)) else { return };
    // The body as it was when the edge was picked: the one there is now may have lost that side.
    let body = picks(f).iter().position(|q| q.0 == p).and_then(|i| f.edge_refs.get(i)).map(|r| Aabb3 { min: r.min, max: r.max }.diagonal());
    let size = body.filter(|size| size.is_finite() && *size > 0.0).unwrap_or_else(|| crate::viewport::scene_radius(app));
    let half = Vec3::new(size, size, size) * 0.1;
    app.fit_bounds(Aabb3 { min: edge.at - half, max: edge.at + half });
}
