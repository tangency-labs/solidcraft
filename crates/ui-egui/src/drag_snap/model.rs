//! Snapping a dragged sketch point to the model (#37068): the body corner, the middle of a
//! straight body edge or the body edge under the pointer. Letting go projects it into the sketch
//! and ties the point to it, in the drag's undo step: the constraint commands project a model
//! reference themselves (`sketch_project::project_operands`).

use cad_values::{Plane, Vec2, Vec3};
use egui::{Pos2, Stroke};
use serde_json::{Value, json};
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::sketch::{CurveKind, Sketch};
use std::cell::RefCell;

use super::{CURSOR_PX, POINT_PX, Snap, Target};
use crate::SolveApp;
use crate::viewport::{Hit, Proj};
use solidcraft_theme::Tokens;

/// Which part of the model a dragged point snapped to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// A corner of a body: coincident on release.
    Corner,
    /// The middle of the straight edge with this index: midpoint on release.
    Middle(usize),
    /// Somewhere on the edge with this index: point on curve on release.
    Edge(usize),
}

/// A place on a body, in world coordinates: the corner, or the middle of the edge.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelTarget {
    pub body: String,
    pub at: Vec3,
    pub part: Part,
}

thread_local! {
    /// The last target asked about, and whether the sketch can hold a projection of it: the answer
    /// takes the kernel in a sketch edited in place, and a drag asks again every frame.
    static LINKS: RefCell<Option<(ModelTarget, bool)>> = const { RefCell::new(None) };
}

pub(super) fn reset() {
    LINKS.with(|l| *l.borrow_mut() = None);
}

fn can_link(app: &SolveApp, t: &ModelTarget) -> bool {
    if let Some(known) = LINKS.with(|l| l.borrow().as_ref().filter(|(x, _)| x == t).map(|x| x.1)) {
        return known;
    }
    let can = match t.part {
        Part::Corner => app.session.can_link_sketch_vertex(&t.body, t.at),
        Part::Middle(_) | Part::Edge(_) => app.session.can_link_sketch_edge(&t.body, t.at),
    };
    LINKS.with(|l| *l.borrow_mut() = Some((t.clone(), can)));
    can
}

/// The snap of a dragged point (index `mi`, `p` on the sketch plane) with the pointer at `pointer`
/// on screen: `found`, what the sketch itself offers, or the model under the pointer. A point or a
/// midpoint of the sketch comes first, then a corner and an edge's middle, then a curve of the
/// sketch, then an edge; lining up comes last.
#[allow(clippy::too_many_arguments)]
pub fn or_model(
    app: &SolveApp,
    proj: &Proj,
    pointer: Pos2,
    sk: &Sketch,
    plane: &Plane,
    (mi, p): (usize, Vec2),
    found: Option<Snap>,
    mm_px: f64,
) -> Option<Snap> {
    let taken = matches!(found.as_ref().map(|s| &s.target), Some(Target::Point(_) | Target::Mid(_) | Target::Tangent { .. }));
    let on_curve = matches!(found.as_ref().map(|s| &s.target), Some(Target::On(_)));
    if taken || super::suppressed() || sk.view.three_d || app.session.sheet_sketching() || !(mm_px > 0.0 && mm_px.is_finite()) {
        return found;
    }
    match under(app, proj, pointer, plane, p, mm_px)
        .filter(|(t, _)| !(on_curve && matches!(t.part, Part::Edge(_))))
        .and_then(|(t, at)| snap_to(app, sk, mi, p, t, at, mm_px))
    {
        Some(snap) => super::keep(Some(snap)),
        None => found,
    }
}

/// The corner, middle or edge of the model under the pointer, and where it projects to on the
/// sketch plane.
fn under(app: &SolveApp, proj: &Proj, pointer: Pos2, plane: &Plane, p: Vec2, mm_px: f64) -> Option<(ModelTarget, Vec2)> {
    let hits = crate::viewport::pick(app, proj, pointer);
    if let Some((body, point)) = hits.iter().find_map(|h| match h {
        Hit::Vertex { body, point } if !body.is_empty() => Some((body, *point)),
        _ => None,
    }) {
        return Some((ModelTarget { body: body.clone(), at: point, part: Part::Corner }, plane.to_local(point)));
    }
    let (body, index, mid, point) = hits.iter().find_map(|h| match h {
        Hit::Edge { body, index, mid, point } => Some((body, *index, *mid, *point)),
        _ => None,
    })?;
    let near = proj.to_screen(mid).is_some_and(|m| f64::from(crate::viewport::seg_dist(pointer, m, m)) <= POINT_PX);
    if near && is_straight(app, body, index) {
        return Some((ModelTarget { body: body.clone(), at: mid, part: Part::Middle(index) }, plane.to_local(mid)));
    }
    // A drag crosses many edges. One that lies off the plane of a tilted sketch would pull the
    // point far from the pointer: only an edge that projects near it is a target.
    let at = plane.to_local(point);
    (at.dist(p) <= CURSOR_PX * mm_px).then(|| (ModelTarget { body: body.clone(), at: mid, part: Part::Edge(index) }, at))
}

fn is_straight(app: &SolveApp, body: &str, index: usize) -> bool {
    crate::open_meshing::shown_world(app).body(body).is_some_and(|b| solidcraft_kernel::datum::edge_line(&b.body, index).is_ok())
}

/// The snap to `t`, which projects to `at`. A projection of it that the sketch already holds is
/// the target itself; none where the point is tied to that already.
fn snap_to(app: &SolveApp, sk: &Sketch, mi: usize, p: Vec2, t: ModelTarget, at: Vec2, mm_px: f64) -> Option<Snap> {
    let point = sk.points.get(mi)?.id.clone();
    // Half a pixel: the edge's place under the pointer is read from its drawn line.
    let close = 0.5 * mm_px;
    let linked = |link: &Option<String>| link.is_some();
    let target = match t.part {
        Part::Corner => match sk.points.iter().enumerate().find(|(_, q)| linked(&q.link) && q.pos.dist(at) <= 1e-6) {
            Some((ti, _)) if super::already_coincident(sk, mi, ti) => return None,
            Some((_, q)) => Target::Point(q.id.clone()),
            None => Target::Model(t),
        },
        Part::Middle(_) => {
            let middle = |c: &CurveKind| match c {
                CurveKind::Line { a, b } => sk.point(*a).zip(sk.point(*b)).map(|(a, b)| (a + b) * 0.5),
                _ => None,
            };
            match sk.curves.iter().enumerate().find(|(_, c)| linked(&c.link) && middle(&c.kind).is_some_and(|m| m.dist(at) <= 1e-6)) {
                Some((ci, _)) if super::already_midpoint(sk, mi, ci) => return None,
                Some((_, c)) => Target::Mid(c.id.clone()),
                None => Target::Model(t),
            }
        }
        Part::Edge(_) => {
            let held = |i: usize| sk.shape(i).is_some_and(|s| s.dist(at) <= close);
            if sk.curves.iter().enumerate().any(|(i, c)| linked(&c.link) && held(i) && super::already_on_curve(sk, mi, i)) {
                return None;
            }
            Target::Model(t)
        }
    };
    if let Target::Model(t) = &target
        && !can_link(app, t)
    {
        return None;
    }
    Some(Snap { point, at, offset: at - p, target, guides: Vec::new(), align_targets: Vec::new() })
}

/// The constraint that ties `point` to `t`, which its command projects into the sketch first.
pub(super) fn constraint(point: &str, t: &ModelTarget) -> (&'static str, Value) {
    let at = [t.at.x, t.at.y, t.at.z];
    match t.part {
        Part::Corner => ("sketch.constraint.coincident", json!({"a": point, "b": {"vertex": at, "body": t.body}})),
        Part::Middle(_) => ("sketch.constraint.midpoint", json!({"point": point, "line": {"edge": at, "body": t.body}})),
        Part::Edge(_) => ("sketch.constraint.coincident", json!({"a": point, "b": {"edge": at, "body": t.body}})),
    }
}

/// After the release on `t`: the status line says what was projected, or why nothing was tied.
pub(super) fn report(app: &mut SolveApp, t: &ModelTarget, reply: &Value) {
    if let Some(error) = reply.pointer("/constraint/error").and_then(Value::as_str) {
        app.set_status(error.to_string(), true);
        return;
    }
    let id = if t.part == Part::Corner { "sketch.projected_vertex" } else { "sketch.projected_edge" };
    app.set_status(solidcraft_ui_text::tr_by_id(id), false);
}

/// Highlights the target in the model.
pub(super) fn highlight(app: &SolveApp, t: &ModelTarget, painter: &egui::Painter, proj: &Proj) {
    let index = match t.part {
        Part::Corner => {
            if let Some(p) = proj.to_screen(t.at) {
                crate::tools::highlight_point(painter, p);
            }
            return;
        }
        Part::Middle(i) | Part::Edge(i) => i,
    };
    let st = crate::open_meshing::shown_world(app);
    let Some(mesh) = st.body(&t.body).map(|b| b.mesh()) else { return };
    let Some(line) = mesh.edges.get(index) else { return };
    let stroke = Stroke::new(3.5, Tokens::view().sel_edge);
    for w in line.windows(2) {
        if let [a, b] = w
            && let (Some(a), Some(b)) = (proj.to_screen(*a), proj.to_screen(*b))
        {
            painter.line_segment([a, b], stroke);
        }
    }
}
