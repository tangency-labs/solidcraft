//! Drawing-time inference for the Line tool: while the next point is placed the
//! cursor snaps to directions and places taken from the existing geometry (parallel or
//! perpendicular to a line, straight on from the line it starts at, on the extension of a line,
//! tangent to a circle or arc, or through the centre of a circle or arc). A dashed guide and a label show it; placing the point adds
//! the matching constraint.

use cad_geom::det::DetMath;
use solidcraft_engine::geom::prelude::*;
use std::cell::RefCell;

use cad_values::Vec2;
use egui::Stroke;
use serde_json::json;
use solidcraft_engine::sketch::{CurveKind, Sketch};
use solidcraft_kernel::planar as arcs;

use crate::SolveApp;
use crate::viewport::Proj;
use solidcraft_theme::Tokens;

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Parallel,
    Perpendicular,
    Extension,
    Tangent,
    /// The new line passes through the centre of a circle or arc.
    Center,
    /// The new line goes straight on from the end of the line it starts at (#27900).
    Collinear,
    /// The 3-Point Arc's centre lands on an existing sketch point (`curve` is the point's id).
    ArcCentre,
}

/// A snap taken from existing geometry: what, to which curve, where the point goes, how far the
/// cursor was moved, and the guide to draw (sketch coordinates).
#[derive(Clone, Debug, PartialEq)]
pub struct Inference {
    pub kind: Kind,
    pub curve: String,
    pub at: Vec2,
    pub dist: f64,
    pub guide: (Vec2, Vec2),
    /// Point argument for the new endpoint: `"<id>.center"` when it lands on the centre, or
    /// `"on:<id>:x,y"` when it lands on the circle. None: a free point on the radial line.
    pub arg: Option<String>,
}

impl Inference {
    pub fn label(&self) -> &'static str {
        match self.kind {
            Kind::Parallel => "//",
            Kind::Perpendicular => "\u{22a5}",
            Kind::Extension => "Ext",
            Kind::Tangent => "T",
            Kind::Collinear => "Col",
            Kind::Center | Kind::ArcCentre => "Ctr",
        }
    }
}

thread_local! {
    static PENDING: RefCell<Vec<Inference>> = const { RefCell::new(Vec::new()) };
}

/// Forget the current inference (another snap won, or the tool ended).
pub fn clear() {
    PENDING.with(|p| p.borrow_mut().clear());
}

pub fn current() -> Option<Inference> {
    PENDING.with(|p| p.borrow().first().cloned())
}

pub(crate) fn all() -> Vec<Inference> {
    PENDING.with(|p| p.borrow().clone())
}

pub(crate) fn set_pending(i: Inference) {
    PENDING.with(|p| *p.borrow_mut() = vec![i]);
}

pub(crate) fn add_pending(i: Inference) {
    PENDING.with(|p| {
        let mut p = p.borrow_mut();
        if !p.iter().any(|x| x.kind == i.kind && x.curve == i.curve) {
            p.push(i);
        }
    });
}

/// Line `(origin, unit_dir)` represented by `i` when its endpoint can slide along a direction
/// rather than being locked to a single point (`Tangent` from off-circle or rim/center `Center`).
pub(crate) fn direction_line(sk: &Sketch, prev: Vec2, i: &Inference) -> Option<(Vec2, Vec2)> {
    match i.kind {
        Kind::Parallel | Kind::Perpendicular | Kind::Collinear => solidcraft_engine::sketch::unit_direction(prev, i.at).map(|dir| (prev, dir)),
        Kind::Extension => solidcraft_engine::sketch::unit_direction(i.guide.0, i.guide.1).map(|dir| (i.guide.0, dir)),
        Kind::Center if i.arg.is_none() => solidcraft_engine::sketch::unit_direction(prev, i.at).map(|dir| (prev, dir)),
        Kind::Tangent => {
            if solidcraft_engine::sketch::is_on_circle_rim(sk, &i.curve, prev) {
                solidcraft_engine::sketch::unit_direction(prev, i.at).map(|dir| (prev, dir))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn keep(i: Option<Inference>) -> Option<Inference> {
    PENDING.with(|p| *p.borrow_mut() = i.clone().into_iter().collect());
    i
}

/// Tangent from the previous point `prev` to a circle or arc, when the cursor `lp` is near the
/// tangent point (within `tol`). When `prev` is on the circle or arc itself (a line started at an
/// arc's end), the curve's tangent there, when the cursor is near that direction.
pub fn tangent(sk: &Sketch, prev: Vec2, lp: Vec2, tol: f64) -> Option<Inference> {
    let mut best: Option<Inference> = None;
    for (i, c) in sk.curves.iter().enumerate() {
        if c.construction || !matches!(c.kind, CurveKind::Circle { .. } | CurveKind::Arc { .. }) {
            continue;
        }
        let (Some(o), Some(r)) = (sk.center(i), sk.radius(i)) else { continue };
        let d = prev.dist(o);
        // Standing on the curve: the line leaves it along its tangent, either way (#12179).
        if (d - r).abs() <= 1e-6 * r.max(1.0) {
            let on_arc = sk.shape(i).is_none_or(|sh| sh.dist(prev) < 1e-6);
            let Some(dir) = (prev - o).normalized().map(|n| n.perp()) else { continue };
            let along = (lp - prev).dot(dir);
            let at = prev + dir * along;
            let e = at.dist(lp);
            if on_arc && along.abs() > tol && e < tol && best.as_ref().is_none_or(|b| e < b.dist) {
                best = Some(Inference { kind: Kind::Tangent, curve: c.id.clone(), at, dist: e, guide: (prev, at), arg: None });
            }
            continue;
        }
        if d <= r + 1e-9 {
            continue;
        }
        // The two tangent points seen from `prev`.
        let base = (prev - o).angle();
        let half = (r / d).det_acos();
        for s in [-1.0, 1.0] {
            let t = o + Vec2::from_angle(base + s * half) * r;
            let on_arc = sk.shape(i).is_none_or(|sh| sh.dist(t) < 1e-6);
            let e = t.dist(lp);
            if on_arc && e < tol && best.as_ref().is_none_or(|b| e < b.dist) {
                best = Some(Inference { kind: Kind::Tangent, curve: c.id.clone(), at: t, dist: e, guide: (prev, t), arg: None });
            }
        }
    }
    keep(best)
}

/// The two end points of line `c`, `None` for any other curve.
fn line_ends(sk: &Sketch, c: usize) -> Option<(Vec2, Vec2)> {
    match sk.curves.get(c)?.kind {
        CurveKind::Line { a, b } => Some((sk.point(a)?, sk.point(b)?)),
        _ => None,
    }
}

/// The directions the sketch's lines and arcs leave the point `p` in, when it is one of their
/// ends: (curve id, unit direction along the curve there). Construction curves are left out.
fn leaving(sk: &Sketch, p: Vec2) -> Vec<(String, Vec2)> {
    let near = |q: Option<Vec2>| q.is_some_and(|q| q.dist(p) <= 1e-7 * (1.0 + p.len()));
    let mut out = Vec::new();
    for (i, c) in sk.curves.iter().enumerate() {
        if c.construction {
            continue;
        }
        match c.kind {
            CurveKind::Line { a, b } => {
                if (near(sk.point(a)) || near(sk.point(b)))
                    && let Some((a, b)) = line_ends(sk, i)
                    && let Some(d) = arcs::unit_between(a.into(), b.into()).map(Vec2::from)
                {
                    out.push((c.id.clone(), d));
                }
            }
            CurveKind::Arc { .. } => {
                let Some(o) = sk.center(i) else { continue };
                let at_end = c.kind.point_ids().into_iter().any(|id| near(sk.point(id)) && sk.point(id).is_some_and(|q| q.dist(o) > 1e-9));
                if at_end && let Some(d) = arcs::left_normal_between(o.into(), p.into()).map(Vec2::from) {
                    out.push((c.id.clone(), d));
                }
            }
            _ => {}
        }
    }
    out
}

/// A 3-Point Arc from `start` to `end` whose third point is near the cursor `lp`: the point that
/// makes the arc tangent to a line or arc that ends at `start` or at `end` (within `tol` of the
/// cursor). The arc is the circle through both ends that touches that curve's direction at its
/// own end, and the point is the nearest point of that circle to the cursor, so the cursor's side
/// of the chord picks which of its two arcs is drawn (#20719).
pub fn arc_tangent(sk: &Sketch, start: Vec2, end: Vec2, lp: Vec2, tol: f64) -> Option<Inference> {
    let mut best: Option<Inference> = None;
    for (from, other) in [(start, end), (end, start)] {
        for (curve, dir) in leaving(sk, from) {
            // The circle through both ends that touches the curve's direction at `from`.
            let Some((centre, r)) = arcs::tangent_arc_centre(from.into(), other.into(), dir.into()) else { continue };
            let centre = Vec2::from(centre);
            let v = lp - centre;
            let d = v.len();
            if d <= 1e-12 || !r.is_finite() {
                continue;
            }
            let at = centre + v * (r / d);
            let off = (d - r).abs();
            if off < tol && at.dist(start) > tol && at.dist(end) > tol && best.as_ref().is_none_or(|b| off < b.dist) {
                best = Some(Inference { kind: Kind::Tangent, curve, at, dist: off, guide: (centre, at), arg: None });
            }
        }
    }
    keep(best)
}

/// The centre of the 3-Point Arc from `start` to `end` that lies on the perpendicular bisector of
/// the chord and nearest `p`; None when `start` and `end` coincide.
fn bisector_centre(start: Vec2, end: Vec2, p: Vec2) -> Option<Vec2> {
    arcs::bisector_centre(start.into(), end.into(), p.into()).map(Vec2::from)
}

/// A 3-Point Arc from `start` to `end` whose third point is near the cursor `lp`: when the centre
/// the cursor gives the arc comes within `tol` of an existing sketch point (or the origin), the
/// arc whose centre is on that point, or on the nearest point of the chord's perpendicular
/// bisector. The third point is the nearest point of that circle to the cursor, so the cursor's
/// side of the chord picks which of its two arcs is drawn. `curve` holds the point's id (#20719).
pub fn arc_centre(sk: &Sketch, start: Vec2, end: Vec2, lp: Vec2, tol: f64) -> Option<Inference> {
    let now = crate::tools::preview_circumcentre(start, lp, end)?;
    let visible = solidcraft_engine::view::SketchPointVisibility::new(sk);
    let origin = ("origin".to_string(), Vec2::new(0.0, 0.0));
    let mut best: Option<Inference> = None;
    for (id, p) in sk.points.iter().filter(|p| visible.takes(p)).map(|p| (p.id.clone(), p.pos)).chain(std::iter::once(origin)) {
        let off = now.dist(p);
        if off.is_nan() || off >= tol || best.as_ref().is_some_and(|b| off >= b.dist) {
            continue;
        }
        let Some(centre) = bisector_centre(start, end, p) else { continue };
        let r = centre.dist(start);
        let v = lp - centre;
        let d = v.len();
        if d <= 1e-12 || !r.is_finite() || r <= 1e-9 {
            continue;
        }
        let at = centre + v * (r / d);
        if at.dist(start) > tol && at.dist(end) > tol {
            best = Some(Inference { kind: Kind::ArcCentre, curve: id, at, dist: off, guide: (centre, at), arg: None });
        }
    }
    keep(best)
}

/// The 3-Point Arc `arc` was placed from `start` to `end` through `through`: when its third point
/// was the tangent snap, add a Tangent constraint with each line or arc that ends at `start` or
/// `end` and meets the arc there at a tangent; when it was the centre snap, a Coincident
/// constraint that keeps the arc's centre on the point. One that the sketch already implies or
/// would conflict with is not kept. The drawing's undo step takes them in.
pub fn commit_arc(app: &mut SolveApp, arc: &str, start: Vec2, end: Vec2, through: Vec2) {
    let Some(snap) = current().filter(|i| matches!(i.kind, Kind::Tangent | Kind::ArcCentre) && i.at.dist(through) < 1e-9) else { return };
    clear();
    if snap.kind == Kind::ArcCentre {
        let history = std::mem::take(&mut app.session.undo);
        let _ =
            app.session.execute("sketch.constraint.coincident", &json!({"a": format!("{arc}.center"), "b": snap.curve, "if_redundant": "refuse"}));
        app.session.undo = history;
        return;
    }
    let curves: Vec<String> = {
        let st = crate::open_meshing::session_world(&app.session);
        let Some(sk) = app.session.active_sketch.and_then(|s| st.sketch(s)).map(|s| &s.sketch) else { return };
        let Some(i) = sk.curve_index(arc) else { return };
        let (Some(centre), Some(r)) = (sk.center(i), sk.radius(i)) else { return };
        let mut ids: Vec<String> = Vec::new();
        for p in [start, end] {
            for (id, dir) in leaving(sk, p) {
                // Tangent: along the curve is across the arc's radius there.
                if id != arc
                    && arcs::is_square_to_radius(centre.into(), p.into(), dir.into())
                    && (p.dist(centre) - r).abs() <= 1e-6 * r.max(1.0)
                    && !ids.contains(&id)
                {
                    ids.push(id);
                }
            }
        }
        ids
    };
    let history = std::mem::take(&mut app.session.undo);
    for id in curves {
        let _ = app.session.execute("sketch.constraint.tangent", &json!({"a": id, "b": arc, "if_redundant": "refuse"}));
    }
    app.session.undo = history;
}

/// The line from `prev` passes near the centre of a circle or arc (within `tol`).
///
/// The point lands on that radial line, so the segment contains the centre. On the circle it
/// lands on the rim (a diameter, or a radius when the other end is already the centre's side).
/// On the centre point itself it lands on that point. A chord that misses the centre, or that
/// stops before reaching it, is left alone.
pub fn through_center(sk: &Sketch, prev: Vec2, lp: Vec2, tol: f64) -> Option<Inference> {
    let mut best: Option<Inference> = None;
    for (i, c) in sk.curves.iter().enumerate() {
        if !matches!(c.kind, CurveKind::Circle { .. } | CurveKind::Arc { .. }) {
            continue;
        }
        let (Some(o), Some(r)) = (sk.center(i), sk.radius(i)) else { continue };
        if r <= 1e-9 {
            continue;
        }
        // Already standing on the centre: every direction goes through it.
        let Some(dir) = (o - prev).normalized() else { continue };
        let off = (lp - prev).cross(dir).abs();
        if off > tol {
            continue;
        }
        let along = (lp - prev).dot(dir);
        if along < tol {
            continue;
        }
        let d = prev.dist(o);
        let past = along + tol >= d;
        let far = prev + dir * (d + r);
        let on_arc = sk.shape(i).is_none_or(|sh| sh.dist(far) < 1e-6);
        let near_curve = sk.shape(i).is_some_and(|sh| sh.dist(lp) < tol * 0.8);
        let rim = near_curve && on_arc && past && far.dist(lp) <= tol;
        let at_centre = lp.dist(o) <= tol;
        let (at, arg) = if rim && (!at_centre || far.dist(lp) <= lp.dist(o)) {
            (far, Some(format!("on:{}:{},{}", c.id, far.x, far.y)))
        } else if at_centre {
            (o, Some(format!("{}.center", c.id)))
        } else if past {
            let at = prev + dir * along;
            if at.dist(o) <= tol { (o, Some(format!("{}.center", c.id))) } else { (at, None) }
        } else {
            continue;
        };
        if at.dist(prev) < 1e-6 {
            continue;
        }
        let dist = at.dist(lp);
        if dist <= tol && best.as_ref().is_none_or(|b| dist < b.dist) {
            best = Some(Inference { kind: Kind::Center, curve: c.id.clone(), at, dist, guide: (prev, at), arg });
        }
    }
    keep(best)
}

fn from_sketch_line_inference(i: solidcraft_engine::sketch::LineInference) -> Inference {
    let kind = match i.kind {
        solidcraft_engine::sketch::LineInferenceKind::Parallel => Kind::Parallel,
        solidcraft_engine::sketch::LineInferenceKind::Perpendicular => Kind::Perpendicular,
        solidcraft_engine::sketch::LineInferenceKind::Extension => Kind::Extension,
        solidcraft_engine::sketch::LineInferenceKind::Collinear => Kind::Collinear,
    };
    Inference { kind, curve: i.curve, at: i.at, dist: i.dist, guide: i.guide, arg: None }
}

/// Line directions inferred from existing lines: parallel or perpendicular from `prev`, or
/// straight on from a line that ends there.
pub fn lines_directions(sk: &Sketch, prev: Vec2, lp: Vec2, tol: f64) -> Option<Inference> {
    keep(solidcraft_engine::sketch::infer_line_direction(sk, prev, lp, tol).map(from_sketch_line_inference))
}

/// Point locus along the infinite extension of an existing line beyond its ends.
pub fn extension(sk: &Sketch, prev: Vec2, lp: Vec2, tol: f64) -> Option<Inference> {
    keep(solidcraft_engine::sketch::infer_line_extension(sk, prev, lp, tol).map(from_sketch_line_inference))
}

/// Directions and places from lines: parallel or perpendicular to a line (from `prev`), straight
/// on from a line that ends at `prev`, or on the extension of a line beyond its ends.
pub fn lines(sk: &Sketch, prev: Vec2, lp: Vec2, tol: f64) -> Option<Inference> {
    let dir = lines_directions(sk, prev, lp, tol);
    let ext = extension(sk, prev, lp, tol);
    let best = match (dir, ext) {
        (Some(d), Some(e)) => Some(if d.dist <= e.dist { d } else { e }),
        (Some(d), None) => Some(d),
        (None, Some(e)) => Some(e),
        (None, None) => None,
    };
    keep(best)
}

/// The Line tool placed a segment ending at `end` (the new line `line`): add every constraint of
/// the inferences it was snapped by.
pub fn commit(app: &mut SolveApp, line: &str, end: Vec2, end_arg: Option<&str>) {
    let items = PENDING.with(|p| std::mem::take(&mut *p.borrow_mut()));
    for i in items {
        if i.at.dist(end) >= 1e-9 {
            continue;
        }
        // The endpoint is the circle's centre: the line already ends on that point.
        if matches!(i.kind, Kind::Center) && end_arg.is_some_and(|a| a.ends_with(".center")) {
            continue;
        }
        let (cmd, mut params) = match i.kind {
            Kind::Parallel => ("sketch.constraint.parallel", json!({"a": i.curve, "b": line})),
            Kind::Perpendicular => ("sketch.constraint.perpendicular", json!({"a": i.curve, "b": line})),
            Kind::Tangent => ("sketch.constraint.tangent", json!({"a": i.curve, "b": line})),
            Kind::Collinear => ("sketch.constraint.collinear", json!({"a": i.curve, "b": line})),
            Kind::Extension => ("sketch.constraint.coincident", json!({"a": format!("{line}.end"), "b": i.curve})),
            Kind::Center => ("sketch.constraint.coincident", json!({"a": format!("{}.center", i.curve), "b": line})),
            // Only the 3-Point Arc takes this one.
            Kind::ArcCentre => continue,
        };
        // An inference only adds what the sketch does not already have: one that is already implied
        // (redundant) or would conflict is simply not kept.
        params["if_redundant"] = json!("refuse");
        let _ = app.session.execute(cmd, &params);
    }
}

/// The dashed guides of all active inferences (while the Line tool is active).
pub fn show(app: &SolveApp, painter: &egui::Painter, proj: &Proj) {
    if app.tool.as_ref().is_none_or(|t| !matches!(t.cmd, "sketch.line" | "sketch.arc.three_point")) {
        return;
    }
    let items = all();
    if items.is_empty() {
        return;
    }
    let st = crate::open_meshing::session_world(&app.session);
    let Some(ss) = app.session.active_sketch.and_then(|s| st.sketch(s)) else { return };
    let to = |p: Vec2| proj.to_screen(ss.plane.to_world(p));
    let tk = Tokens::get();
    let mut display_budget = solidcraft_engine::render::SamplingBudget::new(32_768, 65_536);
    let mut drawn_curves: Vec<String> = Vec::new();
    for i in items {
        if !drawn_curves.contains(&i.curve)
            && let Some(ci) = ss.sketch.curve_index(&i.curve)
        {
            crate::tools::highlight_curve(app, &ss.sketch, ci, &ss.plane, painter, proj, &mut display_budget);
            drawn_curves.push(i.curve.clone());
            if matches!(i.kind, Kind::Center)
                && let Some(center) = ss.sketch.center(ci).and_then(to)
            {
                crate::tools::highlight_point(painter, center);
            }
        }
        if let (Some(a), Some(b)) = (to(i.guide.0), to(i.guide.1)) {
            painter.extend(crate::ui_kit::dashed_line(&[a, b], painter.clip_rect(), Stroke::new(1.0, tk.rubber_band), 5.0, 4.0));
        }
    }
}

/// Keeps `item` as the newer of two remembered things, the tracking rule a sketch and a drawing's
/// Section View tool share: already the newer, nothing changes; the older, the two swap, so going
/// back does not drop it; anything else drops the older.
pub(crate) fn remember_recent<T: PartialEq>(newer: &mut Option<T>, older: &mut Option<T>, item: T) {
    if newer.as_ref() == Some(&item) {
        return;
    }
    if older.as_ref() == Some(&item) {
        std::mem::swap(newer, older);
        return;
    }
    *older = newer.replace(item);
}

/// What a tracking guide starts from: a curve's centre or straight-edge midpoint, or, while a
/// drawing tool waits for a point, a sketch point itself (a line or arc end, a rectangle corner,
/// a free point; #9105).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum TrackRef {
    Curve(String),
    Point(String),
}

/// Where two remembered references' axes meet ([`Tracking::meeting_of`]), with the point
/// argument and position of the reference it is plumb with and of the one it is level with.
pub(crate) struct Meeting {
    pub at: Vec2,
    pub plumb: Option<(String, Vec2)>,
    pub level: Option<(String, Vec2)>,
}

/// The two most recent hovered references ([`TrackRef`]). Transient, per viewport, never a
/// constraint. A third hover drops the oldest.
#[derive(Default)]
pub(crate) struct Tracking {
    sketch: Option<u64>,
    document: std::sync::Weak<solidcraft_engine::doc::Document>,
    anchor: Option<TrackRef>,
    previous: Option<TrackRef>,
    pub(crate) guide: Option<(Vec2, Vec2)>,
    pub(crate) remembered_guide: Option<(Vec2, Vec2)>,
}

impl Tracking {
    /// `shown` is [`solidcraft_engine::view::sketch_curves_visible`] of `sk`, found once by the
    /// caller, so a loop over the curves does not scan the sketch for each.
    fn reference(sk: &Sketch, index: usize, shown: &[bool]) -> Option<Vec2> {
        if !shown.get(index).copied().unwrap_or(false) {
            return None;
        }
        match sk.curves.get(index)?.kind {
            CurveKind::Line { a, b } => Some((sk.point(a)? + sk.point(b)?) * 0.5),
            CurveKind::Circle { .. } | CurveKind::Arc { .. } => sk.center(index),
            _ => None,
        }
    }

    /// The sketch points a guide may start from: shown points other than the origin (the sketch
    /// axes already run through it) that are free or belong to at least one shown curve.
    fn point_references(sk: &Sketch) -> Vec<bool> {
        let visible = solidcraft_engine::view::SketchPointVisibility::new(sk);
        let mut used = vec![false; sk.points.len()];
        let mut shown = vec![false; sk.points.len()];
        let shown_curves = solidcraft_engine::view::sketch_curves_visible(sk);
        for (index, curve) in sk.curves.iter().enumerate() {
            let on = shown_curves.get(index).copied().unwrap_or(false);
            for p in curve.kind.point_ids() {
                if let Some(u) = used.get_mut(p) {
                    *u = true;
                }
                if on && let Some(s) = shown.get_mut(p) {
                    *s = true;
                }
            }
        }
        sk.points
            .iter()
            .enumerate()
            .map(|(i, p)| i != 0 && visible.takes(p) && (shown.get(i).copied().unwrap_or(false) || !used.get(i).copied().unwrap_or(true)))
            .collect()
    }

    fn point_of(sk: &Sketch, reference: &TrackRef) -> Option<Vec2> {
        match reference {
            TrackRef::Curve(id) => Self::reference(sk, sk.curve_index(id)?, &solidcraft_engine::view::sketch_curves_visible(sk)),
            TrackRef::Point(id) => {
                let index = sk.point_index(id)?;
                Self::point_references(sk).get(index).copied().unwrap_or(false).then(|| sk.point(index)).flatten()
            }
        }
    }

    /// The straight edges whose midpoint guides are live, with those midpoints, so a point placed
    /// on such a guide can stay lined up with it (#13413).
    pub(crate) fn line_midpoints(&self, sk: &Sketch) -> Vec<(String, Vec2)> {
        let shown = solidcraft_engine::view::sketch_curves_visible(sk);
        [&self.anchor, &self.previous]
            .into_iter()
            .flatten()
            .filter_map(|reference| {
                let TrackRef::Curve(id) = reference else { return None };
                let index = sk.curve_index(id)?;
                matches!(sk.curves.get(index)?.kind, CurveKind::Line { .. }).then_some(())?;
                Some((id.clone(), Self::reference(sk, index, &shown)?))
            })
            .collect()
    }

    /// Keep `reference` as one of the two remembered references ([`remember_recent`]).
    fn remember(&mut self, reference: TrackRef) {
        remember_recent(&mut self.anchor, &mut self.previous, reference);
    }

    /// Where the horizontal through one reference meets the vertical through the other, when
    /// that point is within a few pixels of the cursor and is not either reference itself.
    pub(crate) fn meeting(&self, sk: &Sketch, plane: &cad_values::Plane, proj: &Proj, cursor: egui::Pos2) -> Option<Vec2> {
        self.meeting_of(sk, plane, proj, cursor).map(|m| m.at)
    }

    /// [`Self::meeting`] with the references it comes from: the one it is plumb with (same x)
    /// and the one it is level with (same y), each as the point a constraint can name (#20859).
    pub(crate) fn meeting_of(&self, sk: &Sketch, plane: &cad_values::Plane, proj: &Proj, cursor: egui::Pos2) -> Option<Meeting> {
        let ra = self.anchor.as_ref()?;
        let rb = self.previous.as_ref()?;
        let a = Self::point_of(sk, ra)?;
        let b = Self::point_of(sk, rb)?;
        if a.dist(b) < 1e-6 {
            return None;
        }
        let to = |p: Vec2| proj.to_screen(plane.to_world(p));
        let mut best: Option<(f32, Meeting)> = None;
        // Plumb with the first, level with the second.
        for ((plumb, px), (level, lx)) in [((ra, a), (rb, b)), ((rb, b), (ra, a))] {
            let at = Vec2::new(px.x, lx.y);
            if at.dist(a) < 1e-6 || at.dist(b) < 1e-6 {
                continue;
            }
            let Some(screen) = to(at).filter(|p| proj.rect.contains(*p)) else { continue };
            let distance = cursor.distance(screen);
            if distance < 8.0 && best.as_ref().is_none_or(|(d, _)| distance < *d) {
                let source = |r: &TrackRef, p: Vec2| Self::target_id(sk, r).map(|id| (id, p));
                best = Some((distance, Meeting { at, plumb: source(plumb, px), level: source(level, lx) }));
            }
        }
        best.map(|(_, m)| m)
    }

    /// The point argument a constraint takes for `reference`: a line's "mid:<line>" (as the
    /// midpoint guide's), a circle's or arc's centre point, or the point itself.
    fn target_id(sk: &Sketch, reference: &TrackRef) -> Option<String> {
        match reference {
            TrackRef::Curve(id) => match sk.curves.get(sk.curve_index(id)?)?.kind {
                CurveKind::Line { .. } => Some(format!("mid:{id}")),
                CurveKind::Circle { c, .. } | CurveKind::Arc { c, .. } => sk.points.get(c).map(|p| p.id.clone()),
                _ => None,
            },
            TrackRef::Point(id) => Some(id.clone()),
        }
    }

    fn axis_guide(anchor: Vec2, at: Vec2, cursor: egui::Pos2, to: &impl Fn(Vec2) -> Option<egui::Pos2>) -> Option<(Vec2, Vec2)> {
        let origin = to(anchor)?;
        let mut distance = 6.0;
        let mut end = None;
        for candidate in [Vec2::new(at.x, anchor.y), Vec2::new(anchor.x, at.y)] {
            let Some(screen) = to(candidate) else { continue };
            let off_axis = cursor.distance(screen);
            if origin.distance(screen) > 8.0 && off_axis < distance {
                distance = off_axis;
                end = Some(candidate);
            }
        }
        end.map(|end| (anchor, end))
    }

    /// The one horizontal or vertical guide that shows at `cursor`, as its reference point and
    /// whether it is horizontal: None with no guide or with two (#25163). `at` is the sketch
    /// point under `cursor` and `to` puts a sketch point on screen; the caller rules out the
    /// crossing of two guides. A guide shows only within a few pixels of the cursor, so pulling
    /// the cursor onto it is a snap.
    pub(crate) fn single_guide(
        &self,
        sk: &Sketch,
        proj: &Proj,
        at: Vec2,
        cursor: egui::Pos2,
        to: &impl Fn(Vec2) -> Option<egui::Pos2>,
    ) -> Option<(Vec2, bool)> {
        if !at.x.is_finite() || !at.y.is_finite() {
            return None;
        }
        let guide = |reference: &Option<TrackRef>| {
            let from = reference.as_ref().and_then(|r| Self::point_of(sk, r))?;
            to(from).filter(|p| proj.rect.contains(*p))?;
            Self::axis_guide(from, at, cursor, to).map(|(from, end)| (from, end.y == from.y))
        };
        match (guide(&self.anchor), guide(&self.previous)) {
            (Some(one), None) | (None, Some(one)) => Some(one),
            _ => None,
        }
    }

    /// Follow the cursor: remember the reference under it and lay out the guides. With
    /// `points`, sketch points are references too (a drawing tool waits for a point);
    /// without, remembered points are let go.
    fn update(&mut self, sk: &Sketch, plane: &cad_values::Plane, proj: &Proj, cursor: egui::Pos2, points: bool) {
        self.guide = None;
        self.remembered_guide = None;
        if !points {
            for slot in [&mut self.anchor, &mut self.previous] {
                if matches!(slot, Some(TrackRef::Point(_))) {
                    *slot = None;
                }
            }
            if self.anchor.is_none() {
                self.anchor = self.previous.take();
            }
        }
        let to = |p: Vec2| proj.to_screen(plane.to_world(p));
        // Screen-space tolerances stay the same at any zoom; only visible references wake.
        // Centres and midpoints come first, so a point on one of them names the curve.
        let mut nearest = 8.0;
        let mut nearest_ref = None;
        let shown = solidcraft_engine::view::sketch_curves_visible(sk);
        for (index, curve) in sk.curves.iter().enumerate() {
            let Some(p) = Self::reference(sk, index, &shown).and_then(to).filter(|p| proj.rect.contains(*p)) else { continue };
            let distance = cursor.distance(p);
            if distance < nearest {
                nearest = distance;
                nearest_ref = Some(TrackRef::Curve(curve.id.clone()));
            }
        }
        if points {
            for (point, usable) in sk.points.iter().zip(Self::point_references(sk)) {
                let Some(p) = usable.then_some(point.pos).and_then(to).filter(|p| proj.rect.contains(*p)) else { continue };
                let distance = cursor.distance(p);
                if distance < nearest {
                    nearest = distance;
                    nearest_ref = Some(TrackRef::Point(point.id.clone()));
                }
            }
        }
        if let Some(reference) = nearest_ref {
            self.remember(reference);
        }
        let Some(anchor) = self.anchor.as_ref().and_then(|r| Self::point_of(sk, r)).or_else(|| {
            self.anchor = self.previous.take();
            self.anchor.as_ref().and_then(|r| Self::point_of(sk, r))
        }) else {
            self.anchor = None;
            self.previous = None;
            return;
        };
        if self.previous.as_ref().and_then(|r| Self::point_of(sk, r)).is_none() {
            self.previous = None;
        }
        let Some(origin) = to(anchor) else { return };
        if !proj.rect.contains(origin) {
            return;
        }
        let (ray, direction) = proj.ray(cursor);
        let Some(world) = plane.intersect_ray(ray, direction) else { return };
        let at = plane.to_local(world);
        if !at.x.is_finite() || !at.y.is_finite() {
            return;
        }
        // Near the crossing, both guides end on that point. Otherwise each reference keeps
        // its own axis; a single guide pulls the cursor onto it (`single_guide`, #25163).
        if let Some(meet) = self.meeting(sk, plane, proj, cursor) {
            let span = |from: Vec2| to(from).zip(to(meet)).filter(|(a, b)| a.distance(*b) > 8.0).map(|_| (from, meet));
            self.guide = span(anchor);
            if let Some(previous) = self.previous.as_ref().and_then(|r| Self::point_of(sk, r)) {
                self.remembered_guide = span(previous);
            }
            return;
        }
        // Finite guides connect the reference to the cursor's projection onto its axis.
        // No model-space length cap: the viewport clips them, as it does other sketch guides.
        self.guide = Self::axis_guide(anchor, at, cursor, &to);
        if let Some(previous) = self.previous.as_ref().and_then(|r| Self::point_of(sk, r)) {
            self.remembered_guide = Self::axis_guide(previous, at, cursor, &to);
        }
    }
}

/// Visual H/V tracking works before a tool's first click and while simply editing a sketch.
/// The crossing of the two remembered references is also a snap, and so is a single guide.
/// Existing snaps, picks and constraints retain their behaviour. While a drawing tool waits for
/// a point, sketch points (ends, corners, free points) are references too, unless the Sketch
/// preferences turn that off; idle hovering only wakes centres and midpoints (#9105).
pub(crate) fn track_and_show(app: &mut SolveApp, painter: &egui::Painter, proj: &Proj, cursor: Option<egui::Pos2>) {
    crate::scenario::publish_count("sketch_tracking_guides", 0.0);
    let document = std::sync::Arc::downgrade(&app.session.doc);
    let active = app.session.active_sketch;
    let points = app.preferences.sketch_tracking_points && app.tool.as_ref().is_some_and(|t| matches!(t.kind, crate::tools::Kind::Draw(_)));
    let tracking = &mut app.viewport.tracking;
    if tracking.sketch != active || !tracking.document.ptr_eq(&document) {
        *tracking = Tracking { sketch: active, document, ..Default::default() };
    }
    // The world is asked for only with a sketch to track in: outside a sketch, placing it every
    // frame placed every moved body again in each frame of a joint drag (#6325).
    let wanted =
        active.zip(cursor).filter(|_| app.preferences.sketch_tracking_guides && !crate::drag_snap::suppressed() && app.viewport.point_drag.is_none());
    let state = wanted.map(|_| crate::open_meshing::session_world(&app.session));
    let Some((ss, cursor)) = wanted.zip(state.as_deref()).and_then(|((id, cursor), state)| state.sketch(id).map(|ss| (ss, cursor))) else {
        *tracking = Tracking::default();
        return;
    };
    tracking.update(&ss.sketch, &ss.plane, proj, cursor, points);
    let shown = tracking.guide.is_some() || tracking.remembered_guide.is_some();
    crate::scenario::publish_count("sketch_tracking_guides", usize::from(shown) as f64);
    let tk = Tokens::get();
    let draw = |guide: (Vec2, Vec2)| {
        let (Some(a), Some(b)) = (proj.to_screen(ss.plane.to_world(guide.0)), proj.to_screen(ss.plane.to_world(guide.1))) else { return None };
        painter.extend(crate::ui_kit::dashed_line(&[a, b], painter.clip_rect(), Stroke::new(1.0, tk.rubber_band), 5.0, 4.0));
        painter.circle_stroke(a, 4.0, Stroke::new(1.0, tk.rubber_band));
        Some(b)
    };
    let ends = [tracking.guide.and_then(draw), tracking.remembered_guide.and_then(draw)];
    if let (Some(a), Some(b)) = (ends[0], ends[1])
        && a.distance(b) < 1.0
    {
        painter.circle_stroke(a, 4.0, Stroke::new(1.0, tk.rubber_band));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;

    fn sk() -> Sketch {
        let mut s = Sketch::new();
        let _ = s.add_line(Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0), None, None, Some("l1"));
        let _ = s.add_circle(Vec2::new(30.0, 0.0), 5.0, None, Some("c1"));
        s
    }

    #[test]
    fn tracking_has_pixel_tolerance_and_only_spans_reference_to_cursor() {
        use cad_values::Plane;
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.cam.yaw = 0.0;
        app.cam.pitch = std::f64::consts::FRAC_PI_2;
        let mut sk = Sketch::new();
        sk.add_circle(Vec2::new(-10.0, 3.0), 5.0, None, Some("c")).unwrap();
        sk.add_line(Vec2::new(10.0, -20.0), Vec2::new(30.0, -20.0), None, None, Some("l")).unwrap();
        for zoom in [60.0, 180.0] {
            app.cam.distance = zoom;
            let proj = crate::viewport::projection(&app, egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0)));
            let to = |p: Vec2| proj.to_screen(Plane::XY.to_world(p)).unwrap();
            let mut tracking = Tracking::default();
            let centre = Vec2::new(-10.0, 3.0);
            tracking.update(&sk, &Plane::XY, &proj, to(centre), false);
            assert!(tracking.guide.is_none(), "no zero-length guide at the centre");
            for end in [Vec2::new(35.0, 3.0), Vec2::new(-35.0, 3.0), Vec2::new(-10.0, 38.0), Vec2::new(-10.0, -38.0)] {
                tracking.update(&sk, &Plane::XY, &proj, to(end), false);
                let (a, b) = tracking.guide.expect("all four directions");
                assert!(a.dist(centre) < 1e-4 && b.dist(end) < 1e-4);
            }
            let end = Vec2::new(35.0, 3.0);
            tracking.update(&sk, &Plane::XY, &proj, to(end) + egui::vec2(0.0, 5.0), false);
            assert!(tracking.guide.is_some(), "5 screen points from the axis");
            tracking.update(&sk, &Plane::XY, &proj, to(end) + egui::vec2(0.0, 7.0), false);
            assert!(tracking.guide.is_none(), "7 screen points from the axis");
            let mid = Vec2::new(20.0, -20.0);
            tracking.update(&sk, &Plane::XY, &proj, to(mid), false);
            tracking.update(&sk, &Plane::XY, &proj, to(Vec2::new(20.0, 20.0)), false);
            assert!(tracking.guide.unwrap().0.dist(mid) < 1e-8, "new MID replaces centre");
            sk.curves.iter_mut().find(|c| c.id == "l").unwrap().id = "renamed".into();
            tracking.update(&sk, &Plane::XY, &proj, to(Vec2::new(20.0, 20.0)), false);
            assert!(tracking.guide.is_none(), "removed references cannot leave a stale guide");
            sk.curves.iter_mut().find(|c| c.id == "renamed").unwrap().id = "l".into();
        }
    }

    #[test]
    fn end_points_corners_and_free_points_start_guides_only_while_drawing() {
        use cad_values::Plane;
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.cam.yaw = 0.0;
        app.cam.pitch = std::f64::consts::FRAC_PI_2;
        app.cam.distance = 180.0;
        let mut sk = Sketch::new();
        sk.add_line(Vec2::new(-30.0, 20.0), Vec2::new(30.0, 20.0), None, None, Some("top")).unwrap();
        sk.add_line(Vec2::new(30.0, 20.0), Vec2::new(30.0, -20.0), None, None, Some("right")).unwrap();
        sk.add_arc(Vec2::new(-20.0, -10.0), Vec2::new(-10.0, -10.0), Vec2::new(-20.0, 0.0), [None; 3], Some("arc")).unwrap();
        sk.add_point(Vec2::new(15.0, -25.0), Some("free")).unwrap();
        let hidden = sk.add_line(Vec2::new(45.0, 35.0), Vec2::new(55.0, 35.0), None, None, Some("hidden")).unwrap();
        sk.curves.get_mut(hidden).unwrap().construction = true;
        sk.view.hide_construction = true;
        let proj = crate::viewport::projection(&app, egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0)));
        let to = |p: Vec2| proj.to_screen(Plane::XY.to_world(p)).unwrap();
        // Each point, then a cursor level with it far to the right: the guide runs from the point.
        for (point, end) in [
            (Vec2::new(30.0, 20.0), Vec2::new(70.0, 20.0)),    // a corner two lines share
            (Vec2::new(-30.0, 20.0), Vec2::new(-30.0, -45.0)), // a line end, plumb below it
            (Vec2::new(-20.0, 0.0), Vec2::new(60.0, 0.0)),     // an arc end
            (Vec2::new(15.0, -25.0), Vec2::new(15.0, 45.0)),   // a free point
        ] {
            let mut drawing = Tracking::default();
            drawing.update(&sk, &Plane::XY, &proj, to(point), true);
            drawing.update(&sk, &Plane::XY, &proj, to(end), true);
            let (a, b) = drawing.guide.unwrap_or_else(|| panic!("a guide from {point:?}"));
            assert!(a.dist(point) < 1e-9 && b.dist(end) < 1e-4, "{a:?} {b:?}");
            let mut idle = Tracking::default();
            idle.update(&sk, &Plane::XY, &proj, to(point), false);
            idle.update(&sk, &Plane::XY, &proj, to(end), false);
            assert!(idle.guide.is_none(), "idle hovering takes no point {point:?}");
        }
        // The origin (the axes run through it) and the ends of a hidden curve start nothing.
        for point in [Vec2::ZERO, Vec2::new(45.0, 35.0)] {
            let mut tracking = Tracking::default();
            tracking.update(&sk, &Plane::XY, &proj, to(point), true);
            assert!(tracking.anchor.is_none(), "{point:?}");
        }
        // A centre or midpoint still names its curve; a point and a midpoint meet as two
        // centres do, and leaving the drawing tool lets the point go but keeps the midpoint.
        let mut tracking = Tracking::default();
        tracking.update(&sk, &Plane::XY, &proj, to(Vec2::new(-20.0, -10.0)), true);
        assert_eq!(tracking.anchor, Some(TrackRef::Curve("arc".into())));
        tracking.update(&sk, &Plane::XY, &proj, to(Vec2::new(30.0, 0.0)), true);
        tracking.update(&sk, &Plane::XY, &proj, to(Vec2::new(15.0, -25.0)), true);
        assert_eq!(tracking.anchor, Some(TrackRef::Point("free".into())));
        assert_eq!(tracking.previous, Some(TrackRef::Curve("right".into())));
        let cross = Vec2::new(15.0, 0.0);
        assert!(tracking.meeting(&sk, &Plane::XY, &proj, to(cross)).unwrap().dist(cross) < 1e-9);
        tracking.update(&sk, &Plane::XY, &proj, to(Vec2::new(60.0, 0.0)), false);
        assert_eq!(tracking.anchor, Some(TrackRef::Curve("right".into())));
        assert!(tracking.previous.is_none());
    }

    #[test]
    fn two_recent_references_meet_and_a_third_drops_the_oldest() {
        use cad_values::Plane;
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.cam.yaw = 0.0;
        app.cam.pitch = std::f64::consts::FRAC_PI_2;
        app.cam.distance = 180.0;
        let mut sk = Sketch::new();
        sk.add_line(Vec2::new(-30.0, 20.0), Vec2::new(30.0, 20.0), None, None, Some("top")).unwrap();
        sk.add_line(Vec2::new(30.0, -20.0), Vec2::new(30.0, 20.0), None, None, Some("right")).unwrap();
        sk.add_circle(Vec2::new(-10.0, 3.0), 5.0, None, Some("c")).unwrap();
        sk.add_line(Vec2::new(50.0, -10.0), Vec2::new(50.0, 10.0), None, None, Some("far")).unwrap();
        let proj = crate::viewport::projection(&app, egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0)));
        let to = |p: Vec2| proj.to_screen(Plane::XY.to_world(p)).unwrap();
        let mut tracking = Tracking::default();
        let hover = |tracking: &mut Tracking, p: Vec2| tracking.update(&sk, &Plane::XY, &proj, to(p), false);
        hover(&mut tracking, Vec2::new(0.0, 20.0));
        hover(&mut tracking, Vec2::new(30.0, 0.0));
        let centre = Vec2::ZERO;
        let near = to(centre) + egui::vec2(4.0, 3.0);
        assert!(tracking.meeting(&sk, &Plane::XY, &proj, near).unwrap().dist(centre) < 1e-6);
        tracking.update(&sk, &Plane::XY, &proj, near, false);
        let (a, b) = tracking.guide.unwrap();
        let (c, d) = tracking.remembered_guide.unwrap();
        assert!(b.dist(centre) < 1e-6 && d.dist(centre) < 1e-6, "both guides end on the crossing");
        assert!(a.dist(Vec2::new(30.0, 0.0)) < 1e-6 && c.dist(Vec2::new(0.0, 20.0)) < 1e-6);
        assert!(tracking.meeting(&sk, &Plane::XY, &proj, to(centre) + egui::vec2(20.0, 0.0)).is_none());
        // Back to the first reference: both stay, in swapped order.
        hover(&mut tracking, Vec2::new(0.0, 20.0));
        assert_eq!(tracking.anchor, Some(TrackRef::Curve("top".into())));
        assert_eq!(tracking.previous, Some(TrackRef::Curve("right".into())));
        // A circle centre and a midpoint meet the same way.
        hover(&mut tracking, Vec2::new(-10.0, 3.0));
        let cross = Vec2::new(0.0, 3.0);
        assert!(tracking.meeting(&sk, &Plane::XY, &proj, to(cross)).unwrap().dist(cross) < 1e-6);
        // A third reference drops the oldest. The far edge shares a horizontal with the right edge,
        // so their axes do not invent the rectangle centre.
        hover(&mut tracking, Vec2::new(30.0, 0.0));
        hover(&mut tracking, Vec2::new(50.0, 0.0));
        assert_eq!(tracking.anchor, Some(TrackRef::Curve("far".into())));
        assert_eq!(tracking.previous, Some(TrackRef::Curve("right".into())));
        assert!(tracking.meeting(&sk, &Plane::XY, &proj, to(centre)).is_none());
        sk.curves.iter_mut().find(|c| c.id == "far").unwrap().id = "gone".into();
        tracking.update(&sk, &Plane::XY, &proj, to(Vec2::new(40.0, 40.0)), false);
        assert_eq!(tracking.anchor, Some(TrackRef::Curve("right".into())));
        assert!(tracking.previous.is_none());
        assert!(tracking.guide.is_none(), "a removed reference leaves no guide");
    }

    #[test]
    fn parallel_and_perpendicular_from_the_previous_point() {
        let s = sk();
        let i = lines(&s, Vec2::new(0.0, 20.0), Vec2::new(10.2, 29.9), 0.5).expect("parallel");
        assert_eq!(i.kind, Kind::Parallel);
        assert!((i.at - Vec2::new(0.0, 20.0)).cross(Vec2::new(1.0, 1.0)).abs() < 1e-9);
        let i = lines(&s, Vec2::new(0.0, 20.0), Vec2::new(10.1, 10.0), 0.5).expect("perpendicular");
        assert_eq!(i.kind, Kind::Perpendicular);
        assert!(lines(&s, Vec2::new(0.0, 20.0), Vec2::new(10.0, 25.0), 0.5).is_none());
    }

    #[test]
    fn extension_beyond_the_end() {
        let s = sk();
        let i = lines(&s, Vec2::new(30.0, 15.0), Vec2::new(20.1, 19.9), 0.5).expect("extension");
        assert_eq!(i.kind, Kind::Extension);
        assert!((i.at.x - i.at.y).abs() < 1e-9 && i.at.x > 10.0);
    }

    #[test]
    fn tangent_point_on_a_circle() {
        let s = sk();
        let prev = Vec2::new(30.0, 20.0);
        // Tangent points from (30, 20) to the circle at (30, 0) r 5.
        let half = (5.0f64 / 20.0).det_acos();
        let t = Vec2::new(30.0, 0.0) + Vec2::from_angle(std::f64::consts::FRAC_PI_2 + half) * 5.0;
        let i = tangent(&s, prev, t + Vec2::new(0.2, 0.1), 0.5).expect("tangent");
        assert_eq!(i.kind, Kind::Tangent);
        assert!(i.at.dist(t) < 1e-9);
        assert!((i.at - Vec2::new(30.0, 0.0)).dot(i.at - prev).abs() < 1e-9);
    }

    /// #12179: a line started on an arc (at its end point) or on a circle snaps along the
    /// curve's tangent there, so it leaves the curve smoothly.
    #[test]
    fn a_line_started_on_an_arc_or_circle_snaps_along_its_tangent() {
        let mut s = Sketch::new();
        // A half circle over the X axis, centre (0, 0), radius 10, from (10, 0) to (-10, 0).
        let _ = s.add_arc(Vec2::ZERO, Vec2::new(10.0, 0.0), Vec2::new(-10.0, 0.0), [None, None, None], Some("a1"));
        let end = Vec2::new(10.0, 0.0);
        // The tangent at (10, 0) is vertical: straight down from the arc's end.
        let i = tangent(&s, end, Vec2::new(10.3, -20.0), 0.5).expect("tangent at the arc's end");
        assert_eq!((i.kind.clone(), i.curve.as_str()), (Kind::Tangent, "a1"));
        assert!(i.at.dist(Vec2::new(10.0, -20.0)) < 1e-9, "{:?}", i.at);
        assert_eq!(i.guide.0, end);
        // Off the tangent, or still at the start point, nothing.
        assert!(tangent(&s, end, Vec2::new(14.0, -20.0), 0.5).is_none());
        assert!(tangent(&s, end, Vec2::new(10.1, 0.1), 0.5).is_none());
        // On a circle, anywhere on it: the tangent at (0, 10) is horizontal.
        let mut c = Sketch::new();
        let _ = c.add_circle(Vec2::ZERO, 10.0, None, Some("c1"));
        let i = tangent(&c, Vec2::new(0.0, 10.0), Vec2::new(-15.0, 10.2), 0.5).expect("tangent on the circle");
        assert!(i.at.dist(Vec2::new(-15.0, 10.0)) < 1e-9, "{:?}", i.at);
        // A point on the arc's circle but off the arc itself takes nothing from it.
        assert!(tangent(&s, Vec2::new(0.0, -10.0), Vec2::new(20.0, -10.2), 0.5).is_none());
    }

    /// #12179 in the app: the Line tool started on an arc's end and clicked near the arc's
    /// tangent there draws the line along that tangent, with a Tangent constraint. The end is at
    /// 45°, so no horizontal or vertical snap can stand in for the tangent one.
    #[test]
    fn the_line_tool_leaves_an_arcs_end_tangent_to_it() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        let k = 10.0 / 2f64.sqrt();
        h.app.run("sketch.arc.three_point", json!({"start": [k, k], "end": [-10, 0], "through": [0, 10]})).unwrap();
        h.app.cam.distance = 120.0;
        h.settle();
        h.step(&json!({"start": "sketch.line"})).unwrap();
        // The tangent at (k, k) runs along (1, -1); the second click is a little off it.
        for at in [[k, k], [k + 14.0, k - 14.3]] {
            h.step(&json!({"move": {"sketch": at}})).unwrap();
            h.frames(2);
            h.step(&json!({"click": {"sketch": at}})).unwrap();
            h.frames(2);
        }
        let sid = h.app.session.active_sketch.unwrap();
        let st = h.app.session.model.state();
        let sk = &st.sketch(sid).unwrap().sketch;
        let line = sk.curves.iter().position(|c| matches!(c.kind, CurveKind::Line { .. })).expect("a line");
        let arc = sk.curves.iter().position(|c| matches!(c.kind, CurveKind::Arc { .. })).expect("the arc");
        let CurveKind::Line { a, b } = sk.curves[line].kind else { panic!("not a line") };
        let (a, b) = (sk.point(a).unwrap(), sk.point(b).unwrap());
        assert!(a.dist(Vec2::new(k, k)) < 1e-6, "{a:?}");
        assert!(((b - a).x + (b - a).y).abs() < 1e-6 && b.x > a.x + 10.0, "along the tangent: {a:?} {b:?}");
        assert!(
            sk.constraints.iter().any(|c| matches!(c.kind, solidcraft_engine::sketch::ConstraintKind::Tangent { a: x, b: y } if (x, y) == (arc, line) || (x, y) == (line, arc))),
            "{:?}",
            sk.constraints
        );
    }

    /// #27900 in the app: a slanted line drawn on from its end, in the same chain or later, snaps
    /// straight on and stays so by a Collinear constraint. With Infer constraints off it only lands
    /// there.
    #[test]
    fn the_line_tool_goes_straight_on_from_a_slanted_lines_end() {
        // The second line's end is a little off the first one's direction, and off the grid.
        let points = [[0.0, 0.0], [17.0, 9.0], [37.5, 19.6]];
        for (new_chain, infer) in [(false, true), (true, true), (false, false)] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
            h.call("ui.view", json!({"view": "top"}));
            h.app.cam.distance = 120.0;
            h.settle();
            h.app.preferences.sketch_infer_constraints = infer;
            h.step(&json!({"start": "sketch.line"})).unwrap();
            for (n, at) in points.into_iter().enumerate() {
                h.step(&json!({"move": {"sketch": at}})).unwrap();
                h.frames(2);
                if n == 2 {
                    assert_eq!(crate::sketch_tools::current_snap_labels(), vec!["Col"]);
                }
                h.step(&json!({"click": {"sketch": at}})).unwrap();
                h.frames(2);
                if n == 1 && new_chain {
                    h.step(&json!({"key": "Escape"})).unwrap();
                    h.step(&json!({"start": "sketch.line"})).unwrap();
                    h.step(&json!({"click": {"sketch": at}})).unwrap();
                    h.frames(2);
                }
            }
            h.step(&json!({"key": "Escape"})).unwrap();
            let st = crate::open_meshing::session_world(&h.app.session);
            let sk = &st.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
            let ends: Vec<(Vec2, Vec2)> = sk
                .curves
                .iter()
                .filter_map(|c| match c.kind {
                    CurveKind::Line { a, b } => Some((sk.point(a)?, sk.point(b)?)),
                    _ => None,
                })
                .collect();
            let [(a, b), (c, d)] = ends[..] else { panic!("two lines: {ends:?}") };
            assert!(b.dist(c) < 1e-6 && d.x > c.x + 15.0, "{ends:?}");
            assert!((b - a).cross(d - c).abs() < 1e-6 * (b - a).len() * (d - c).len(), "straight on: {ends:?}");
            let held = sk.constraints.iter().any(|c| matches!(c.kind, solidcraft_engine::sketch::ConstraintKind::Collinear { .. }));
            assert_eq!(held, infer, "{new_chain} {:?}", sk.constraints);
        }
    }

    fn circle() -> Sketch {
        let mut s = Sketch::new();
        let _ = s.add_circle(Vec2::ZERO, 10.0, None, Some("c1"));
        s
    }

    /// `o` lies on the segment from `prev` to `at`.
    fn through(prev: Vec2, at: Vec2, o: Vec2) -> bool {
        let d = at - prev;
        let len2 = d.len2();
        if len2 < 1e-18 {
            return false;
        }
        let t = (o - prev).dot(d) / len2;
        (0.0..=1.0).contains(&t) && (prev + d * t).dist(o) < 1e-8
    }

    #[test]
    fn a_near_diameter_lands_on_the_circle_through_its_centre() {
        let s = circle();
        // Start on the left of the circle; the cursor is on the right, a fraction off the diameter.
        let i = through_center(&s, Vec2::new(-10.0, 0.0), Vec2::new(10.0, 0.3), 0.5).expect("diameter");
        assert_eq!(i.kind, Kind::Center);
        assert!(i.at.dist(Vec2::new(10.0, 0.0)) < 1e-9, "{:?}", i.at);
        assert!(through(Vec2::new(-10.0, 0.0), i.at, Vec2::ZERO));
        assert_eq!(i.arg.as_deref(), Some("on:c1:10,0"));
    }

    #[test]
    fn a_chord_that_misses_the_centre_stays_free() {
        let s = circle();
        assert!(through_center(&s, Vec2::new(-10.0, 0.0), Vec2::new(10.0, 4.0), 0.5).is_none());
        // Stopped short of the centre: still a free point on the near side.
        assert!(through_center(&s, Vec2::new(-30.0, 0.0), Vec2::new(-15.0, 0.1), 0.5).is_none());
    }

    #[test]
    fn the_endpoint_snaps_onto_the_centre_point() {
        let s = circle();
        let i = through_center(&s, Vec2::new(20.0, 0.0), Vec2::new(0.2, 0.1), 0.5).expect("centre");
        assert!(i.at.dist(Vec2::ZERO) < 1e-9);
        assert_eq!(i.arg.as_deref(), Some("c1.center"));
        // Already standing on the centre: nothing further to snap.
        assert!(through_center(&s, Vec2::ZERO, Vec2::new(10.0, 0.2), 0.5).is_none());
    }

    #[test]
    fn a_line_past_the_centre_locks_onto_the_radial_line() {
        let s = circle();
        let i = through_center(&s, Vec2::new(-20.0, 0.0), Vec2::new(5.0, 0.2), 0.5).expect("radial");
        assert!(i.at.dist(Vec2::new(5.0, 0.0)) < 1e-9, "{:?}", i.at);
        assert!(i.arg.is_none());
        assert!(through(Vec2::new(-20.0, 0.0), i.at, Vec2::ZERO));
    }

    #[test]
    fn an_arc_only_accepts_a_rim_point_that_lies_on_it() {
        let mut s = Sketch::new();
        // Quarter arc in the first quadrant.
        let _ = s.add_arc(Vec2::ZERO, Vec2::new(10.0, 0.0), Vec2::new(0.0, 10.0), [None; 3], Some("a1"));
        let on = through_center(&s, Vec2::new(-20.0, 0.0), Vec2::new(10.1, 0.2), 0.5).expect("on the arc");
        assert!(on.at.dist(Vec2::new(10.0, 0.0)) < 1e-9, "{:?}", on.at);
        assert!(on.arg.as_deref().unwrap().starts_with("on:a1:"));
        // The opposite point, (-10, 0), is not on this arc, so the line still locks through the
        // centre but does not claim a point on the arc.
        let off = through_center(&s, Vec2::new(20.0, 0.0), Vec2::new(-10.0, 0.2), 0.5).expect("through, off the arc");
        assert!(off.at.dist(Vec2::new(-10.0, 0.0)) < 1e-9, "{:?}", off.at);
        assert!(off.arg.is_none());
    }

    #[test]
    fn a_construction_circle_still_snaps_and_the_nearer_centre_wins() {
        let mut s = circle();
        s.curves[0].construction = true;
        let i = through_center(&s, Vec2::new(-10.0, 0.0), Vec2::new(9.8, 0.2), 0.5).expect("construction");
        assert!(i.at.dist(Vec2::new(10.0, 0.0)) < 1e-9);
        let _ = s.add_circle(Vec2::new(0.0, 40.0), 10.0, None, Some("c2"));
        let i = through_center(&s, Vec2::new(-20.0, 0.0), Vec2::new(10.0, 0.2), 0.5).expect("nearer");
        assert_eq!(i.curve, "c1");
    }

    #[test]
    fn show_highlights_inference_target_curve_and_center() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        app.session.execute("sketch.circle.center", &json!({"center": [0, 0], "radius": 10})).unwrap();
        app.cam.yaw = 0.0;
        app.cam.pitch = std::f64::consts::FRAC_PI_2;
        app.cam.distance = 80.0;
        app.tool = crate::tools::Tool::for_command("sketch.line");
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let proj = crate::viewport::projection(&app, rect);
        set_pending(Inference {
            kind: Kind::Center,
            curve: "c1".into(),
            at: Vec2::new(10.0, 0.0),
            dist: 0.0,
            guide: (Vec2::new(-20.0, 0.0), Vec2::new(10.0, 0.0)),
            arg: None,
        });
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| {
            let painter = ui.ctx().layer_painter(egui::LayerId::background());
            show(&app, &painter, &proj);
        });
        // Nothing is painted: drop the frame's texture changes.
        output.textures_delta.clear();
        clear();
        let tk = solidcraft_theme::Tokens::view();
        let expected_stroke = Stroke::new(3.5, tk.sel_edge);
        let mut has_target_curve = false;
        let mut has_center_fill = false;
        let mut has_center_ring = false;
        for clipped in &output.shapes {
            if let egui::epaint::Shape::Path(path) = &clipped.shape
                && path.stroke == expected_stroke.into()
            {
                has_target_curve = true;
            }
            if let egui::epaint::Shape::Circle(circle) = &clipped.shape {
                if circle.fill == tk.sel_vertex {
                    has_center_fill = true;
                }
                if circle.stroke == Stroke::new(2.0, tk.sel_edge) {
                    has_center_ring = true;
                }
            }
        }
        assert!(has_target_curve, "target curve highlight stroke was not painted");
        assert!(has_center_fill && has_center_ring, "center inference highlight dot was not painted");
    }

    #[test]
    fn commit_center_inference_only_skips_when_actual_end_arg_is_center() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        app.run("sketch.circle.center", json!({"center":[10,0],"radius":5})).unwrap();
        app.run("sketch.line", json!({"points":[[10,-5],[10,5]]})).unwrap();
        app.run("sketch.line", json!({"points":[[0,0],[10,0]]})).unwrap();

        let center_inf = || Inference {
            kind: Kind::Center,
            curve: "c1".into(),
            at: Vec2::new(10.0, 0.0),
            dist: 0.0,
            guide: (Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0)),
            arg: Some("c1.center".into()),
        };

        // Even when `i.arg` names `.center`, snapping to `mid:l1` (overlapping the center)
        // must still commit the coincident constraint to `c1.center`.
        set_pending(center_inf());
        commit(&mut app, "l2", Vec2::new(10.0, 0.0), Some("mid:l1"));
        let sid = app.session.active_sketch.unwrap();
        let st = crate::open_meshing::session_world(&app.session);
        let sk = &st.sketch(sid).unwrap().sketch;
        let has_coincident_to_center = sk.constraints.iter().any(|c| matches!(c.kind, solidcraft_engine::sketch::ConstraintKind::Coincident { .. }));
        assert!(has_coincident_to_center, "expected center coincident constraint when endpoint placed via mid:l1");
        drop(st);

        // When the endpoint itself was placed via `c1.center`, the line already ends there so no duplicate is added.
        let before = {
            let st = crate::open_meshing::session_world(&app.session);
            st.sketch(sid).unwrap().sketch.constraints.len()
        };
        set_pending(center_inf());
        commit(&mut app, "l2", Vec2::new(10.0, 0.0), Some("c1.center"));
        let st = crate::open_meshing::session_world(&app.session);
        assert_eq!(st.sketch(sid).unwrap().sketch.constraints.len(), before);
    }
}
