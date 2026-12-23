//! Snap cycling (#6556): choosing what the point being placed snaps to.
//!
//! The drawing snap (`sketch_tools::refine_snap`) takes what it judges best under the cursor, so
//! where several curves and points lie close together the one that is meant can be hard to get.
//! `sketch.snap.next` and `sketch.snap.previous` (`]` and `[` by default) step through the points,
//! crossings, midpoints and curves within [`REACH_PX`] of the cursor, nearest first, starting from
//! the one the snap has taken. The one stepped to is held while the cursor moves: on a curve the
//! point slides along it, anything else keeps it where it is. The click places the point with the
//! constraint the same snap always makes.
//!
//! A held snap is let go by the click, by Esc, by another tool or sketch, and when the cursor is
//! more than [`RELEASE_PX`] from it.

use cad_values::{Plane, Vec2};
use egui::Pos2;
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::sketch::{CurveKind, Shape, Sketch};

use crate::SolveApp;
use crate::viewport::Proj;

/// How far (screen points) from the cursor the elements stepped through may lie.
const REACH_PX: f32 = 30.0;
/// How far (screen points) the cursor may go from the held snap before it is let go.
const RELEASE_PX: f32 = 80.0;

/// Something a point can be placed on, by the ids the drawing commands take.
#[derive(Clone, Debug, PartialEq)]
enum Element {
    Point(String),
    /// Two curves, and which of their crossings.
    Crossing(String, String, Vec2),
    /// The middle of a line.
    Middle(String),
    Curve(String),
}

#[derive(Clone, Debug)]
struct Held {
    sketch: u64,
    tool: &'static str,
    element: Element,
}

#[derive(Default)]
pub struct State {
    held: Option<Held>,
    /// The last click placed its point on a held snap, which the release of the same press must
    /// not snap again.
    placed: bool,
}

/// Where a held snap puts the point for the cursor.
#[derive(Clone, Debug)]
pub(crate) enum Snap {
    /// A fixed place: its badge, the point argument, and the curves to light up.
    At { at: Vec2, label: &'static str, arg: String, curves: Vec<String> },
    /// The nearest place on a curve: its index and id.
    On { at: Vec2, index: usize, id: String },
}

impl Snap {
    pub(crate) fn at(&self) -> Vec2 {
        match self {
            Snap::At { at, .. } | Snap::On { at, .. } => *at,
        }
    }
}

/// The running tool, when it is one that places points on the drawing snap.
fn placing(app: &SolveApp) -> Option<&'static str> {
    let tool = app.tool.as_ref()?;
    (!crate::tools::is_constraint_pick_tool(tool) && !matches!(tool.cmd, "sketch.break" | "sketch.trim") && !crate::sketch3d::active(app))
        .then_some(tool.cmd)
}

/// The held snap for the cursor at `lp` in `sk`. A click takes its tool out of the app while it
/// runs, so there the hold stands on its own.
pub(crate) fn held(app: &SolveApp, sk: &Sketch, lp: Vec2) -> Option<Snap> {
    let held = app.viewport.snap_cycle.held.as_ref()?;
    let same_tool = match app.tool.as_ref() {
        Some(_) => placing(app) == Some(held.tool),
        None => crate::sketch_tools::clicking(),
    };
    if !same_tool || crate::sketch_view::active_sketch(app) != Some(held.sketch) {
        return None;
    }
    resolve(sk, &held.element, lp)
}

fn resolve(sk: &Sketch, element: &Element, lp: Vec2) -> Option<Snap> {
    match element {
        Element::Point(id) => {
            let at = sk.points.get(sk.point_index(id)?)?.pos;
            Some(Snap::At { at, label: "Pt", arg: id.clone(), curves: Vec::new() })
        }
        Element::Crossing(a, b, near) => {
            // The curves can have moved since: the crossing nearest where it was.
            let (i, j) = (sk.curve_index(a)?, sk.curve_index(b)?);
            let at = sk.nearest_crossing(i, j, *near)?;
            Some(Snap::At { at, label: "X", arg: format!("x:{a}+{b}:{},{}", at.x, at.y), curves: vec![a.clone(), b.clone()] })
        }
        Element::Middle(id) => {
            let Some(Shape::Line { a, b }) = sk.shape(sk.curve_index(id)?) else { return None };
            Some(Snap::At { at: (a + b) * 0.5, label: "Mid", arg: format!("mid:{id}"), curves: vec![id.clone()] })
        }
        Element::Curve(id) => {
            let index = sk.curve_index(id)?;
            Some(Snap::On { at: nearest_on(sk, index, lp)?, index, id: id.clone() })
        }
    }
}

/// The place on curve `index` nearest `p`, between its ends unless it is an infinite line.
fn nearest_on(sk: &Sketch, index: usize, p: Vec2) -> Option<Vec2> {
    let curve = sk.curves.get(index)?;
    match sk.shape(index) {
        Some(shape @ Shape::Line { .. }) if curve.infinite => Some(shape.project(p)),
        Some(shape) => Some(shape.nearest(p)),
        None if curve.kind.is_freeform() => crate::sketch_tools::nearest_on_polyline(&sk.polyline(index), p),
        None => None,
    }
    .filter(|q| q.is_finite())
}

/// What the point can be placed on within `reach` of `lp`, nearest first. At one distance a point
/// comes before a crossing, a middle and a curve. `last` is the point placed before this one: a
/// shape can't end where it started.
fn elements(sk: &Sketch, lp: Vec2, reach: f64, last: Option<Vec2>) -> Vec<Element> {
    let near = |p: Vec2| p.dist(lp) <= reach && last.is_none_or(|l| l.dist(p) > 1e-9);
    let visible = solidcraft_engine::view::SketchPointVisibility::new(sk);
    let shown = solidcraft_engine::view::sketch_curves_visible(sk);
    let shown = |i: usize| shown.get(i).copied().unwrap_or(false);
    let mut found: Vec<(f64, u8, Element)> = Vec::new();
    for p in sk.points.iter().filter(|p| visible.takes(p) && near(p.pos)) {
        found.push((p.pos.dist(lp), 0, Element::Point(p.id.clone())));
    }
    for (at, i, j) in solidcraft_engine::sketch::curve_intersections_near(sk, lp, reach) {
        if near(at)
            && shown(i)
            && shown(j)
            && let (Some(a), Some(b)) = (sk.curves.get(i), sk.curves.get(j))
        {
            found.push((at.dist(lp), 1, Element::Crossing(a.id.clone(), b.id.clone(), at)));
        }
    }
    for (i, curve) in sk.curves.iter().enumerate().filter(|(i, _)| shown(*i)) {
        if matches!(curve.kind, CurveKind::Line { .. })
            && let Some(Shape::Line { a, b }) = sk.shape(i)
            && near((a + b) * 0.5)
            // A point there is offered as the point.
            && !sk.points.iter().any(|p| p.pos.dist((a + b) * 0.5) <= 1e-9)
        {
            found.push((((a + b) * 0.5).dist(lp), 2, Element::Middle(curve.id.clone())));
        }
        if let Some(at) = nearest_on(sk, i, lp).filter(|at| at.dist(lp) <= reach) {
            found.push((at.dist(lp), 3, Element::Curve(curve.id.clone())));
        }
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    found.into_iter().map(|(_, _, element)| element).collect()
}

/// The element a point argument of the drawing snap names.
fn of_arg(sk: &Sketch, at: Vec2, arg: &str) -> Option<Element> {
    if let Some(rest) = arg.strip_prefix("x:") {
        let (a, b) = rest.split_once(':')?.0.split_once('+')?;
        return Some(Element::Crossing(a.into(), b.into(), at));
    }
    if let Some(line) = arg.strip_prefix("mid:") {
        return Some(Element::Middle(line.into()));
    }
    if let Some(rest) = arg.strip_prefix("on:") {
        return Some(Element::Curve(rest.split_once(':')?.0.into()));
    }
    Some(Element::Point(sk.points.get(sk.resolve_point(arg)?)?.id.clone()))
}

fn same(a: &Element, b: &Element) -> bool {
    match (a, b) {
        (Element::Crossing(a, b, p), Element::Crossing(c, d, q)) => ((a == c && b == d) || (a == d && b == c)) && p.dist(*q) <= 1e-6,
        _ => a == b,
    }
}

/// Which of `elements` a step of `step` goes to from `from`: round at either end, and to the
/// nearest (or, backwards, the furthest) from a snap that is not one of them.
fn next(elements: &[Element], from: Option<&Element>, step: i64) -> Option<usize> {
    let count = i64::try_from(elements.len()).ok().filter(|n| *n > 0)?;
    let at = from.and_then(|f| elements.iter().position(|e| same(e, f))).and_then(|i| i64::try_from(i).ok());
    let to = match at {
        Some(i) => i + step,
        None if step > 0 => 0,
        None => count - 1,
    };
    usize::try_from(to.rem_euclid(count)).ok()
}

/// `sketch.snap.next` and `sketch.snap.previous`: hold the snap on the next element from the cursor.
/// Nothing happens without a tool placing points or with the cursor off the view.
pub(crate) fn step(app: &mut SolveApp, step: i64) {
    let Some(found) = target(app, step) else { return };
    app.viewport.snap_cycle.held = Some(found);
}

fn target(app: &mut SolveApp, step: i64) -> Option<Held> {
    let tool = placing(app)?;
    let sketch = crate::sketch_view::active_sketch(app)?;
    let (pos, rect) = (app.viewport.mouse?, app.viewport.rect?);
    let proj = crate::viewport::projection(app, rect);
    // What the snap takes on its own: the first in the list, so a step always changes it.
    let held = app.viewport.snap_cycle.held.take();
    let auto = crate::viewport::sketch_point_at(app, &proj, pos);
    let state = crate::open_meshing::shown_world(app);
    let ss = state.sketch(sketch)?;
    let (lp, reach) = cursor(&proj, &ss.plane, pos)?;
    let last = app.tool.as_ref().and_then(|t| t.pts.last()).map(|p| p.0);
    let mut list = elements(&ss.sketch, lp, reach, last);
    let auto = auto.and_then(|(at, arg)| of_arg(&ss.sketch, at, &arg?));
    if let Some(i) = auto.as_ref().and_then(|a| list.iter().position(|e| same(e, a))) {
        let first = list.remove(i);
        list.insert(0, first);
    }
    let from = held.as_ref().map(|h| &h.element).or(auto.as_ref());
    let to = next(&list, from, step)?;
    Some(Held { sketch, tool, element: list.swap_remove(to) })
}

/// The cursor on the sketch plane, and [`REACH_PX`] in sketch millimetres there.
fn cursor(proj: &Proj, plane: &Plane, pos: Pos2) -> Option<(Vec2, f64)> {
    let (o, d) = proj.ray(pos);
    let lp = plane.to_local(plane.intersect_ray(o, d)?);
    let (a, b) = (proj.to_screen(plane.to_world(lp))?, proj.to_screen(plane.to_world(lp + Vec2::X))?);
    let px = 1.0 / f64::from(a.distance(b)).max(1e-9);
    Some((lp, f64::from(REACH_PX) * px))
}

/// Each frame, before the tool follows the cursor: let go of a snap whose element, tool or sketch
/// is gone, or that the cursor has left behind.
pub(crate) fn update(app: &mut SolveApp, proj: &Proj, pointer: Option<Pos2>) {
    if app.viewport.snap_cycle.held.is_none() {
        return;
    }
    let keep = {
        let state = crate::open_meshing::shown_world(app);
        crate::sketch_view::active_sketch(app).and_then(|id| state.sketch(id)).is_some_and(|ss| {
            // Off the view the pointer is on a panel: the snap waits for it.
            let Some(pos) = pointer else { return held(app, &ss.sketch, Vec2::ZERO).is_some() };
            let Some((lp, _)) = cursor(proj, &ss.plane, pos) else { return false };
            held(app, &ss.sketch, lp).and_then(|snap| proj.to_screen(ss.plane.to_world(snap.at()))).is_some_and(|at| at.distance(pos) <= RELEASE_PX)
        })
    };
    if !keep {
        release(app);
    }
}

/// Let go of the held snap; whether there was one.
pub(crate) fn release(app: &mut SolveApp) -> bool {
    app.viewport.snap_cycle.held.take().is_some()
}

/// A tool's click has run: its point took the held snap, and the next one starts afresh.
pub(crate) fn clicked(app: &mut SolveApp) {
    app.viewport.snap_cycle.placed = release(app);
}

/// Whether the press now let go placed its point on a held snap.
pub(crate) fn take_placed(app: &mut SolveApp) -> bool {
    std::mem::take(&mut app.viewport.snap_cycle.placed)
}
