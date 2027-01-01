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
//! `sketch.snap.hold` (`\` by default) holds the snap already taken instead (#18110). While its key
//! is down the snap stays, however far the cursor goes; the key coming up lets go of it. A snap that
//! only gives the line a direction (level, or parallel to another) lets the point slide along that.
//!
//! A held snap is let go by the click, by Esc, by another tool or sketch, and when the cursor is
//! more than [`RELEASE_PX`] from it.

use cad_values::{Plane, Vec2};
use egui::Pos2;
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::sketch::{CurveKind, Shape, Sketch};

use crate::SolveApp;
use crate::inference::Inference;
use crate::viewport::Proj;

/// How far (screen points) from the cursor the elements stepped through may lie.
const REACH_PX: f32 = 30.0;
/// How far (screen points) the cursor may go from the held snap before it is let go.
const RELEASE_PX: f32 = 80.0;

/// Holds the snap the cursor is on.
pub(crate) const HOLD: &str = "sketch.snap.hold";

/// Something a point can be placed on, by the ids the drawing commands take.
#[derive(Clone, Debug, PartialEq)]
enum Element {
    Point(String),
    /// Two curves, and which of their crossings.
    Crossing(String, String, Vec2),
    /// The middle of a line.
    Middle(String),
    Curve(String),
    /// Any other place the snap found (a corner of the model, or where a line touches a circle,
    /// say), with its badge, its point argument where it has one, and what the line was inferred
    /// to be there. Only [`hold`] takes these: a step never offers them.
    Place {
        at: Vec2,
        label: &'static str,
        arg: Option<String>,
        inferred: Vec<Inference>,
    },
    /// The line through two places, which the snap put the point on: level with the point before
    /// it, or parallel to a line, say. Only [`hold`] takes these too.
    Direction(Vec2, Vec2),
}

#[derive(Clone, Debug)]
struct Held {
    /// The design it was taken in (its session): another one can have the same ids.
    design: u64,
    sketch: u64,
    tool: &'static str,
    element: Element,
}

#[derive(Default)]
pub struct State {
    held: Option<Held>,
    /// The key that holds it while it is down, by its name in a shortcut; none when it stays until
    /// the click.
    key: Option<String>,
}

/// Where a held snap puts the point for the cursor.
#[derive(Clone, Debug)]
pub(crate) enum Snap {
    /// A fixed place: its badge, the point argument, the curves to light up, and what the line to
    /// it is inferred to be.
    At { at: Vec2, label: &'static str, arg: Option<String>, curves: Vec<String>, inferred: Vec<Inference> },
    /// The nearest place on a curve: its index and id.
    On { at: Vec2, index: usize, id: String },
    /// The nearest place on a line that is no curve.
    Along { at: Vec2 },
}

impl Snap {
    pub(crate) fn at(&self) -> Vec2 {
        match self {
            Snap::At { at, .. } | Snap::On { at, .. } | Snap::Along { at } => *at,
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
    if !same_tool || held.design != app.session.uid || crate::sketch_view::active_sketch(app) != Some(held.sketch) {
        return None;
    }
    resolve(sk, &held.element, lp)
}

fn fixed(at: Vec2, label: &'static str, arg: String, curves: Vec<String>) -> Snap {
    Snap::At { at, label, arg: Some(arg), curves, inferred: Vec::new() }
}

fn resolve(sk: &Sketch, element: &Element, lp: Vec2) -> Option<Snap> {
    match element {
        Element::Point(id) => {
            let at = sk.points.get(sk.point_index(id)?)?.pos;
            Some(fixed(at, "Pt", id.clone(), Vec::new()))
        }
        Element::Crossing(a, b, near) => {
            // The curves can have moved since: the crossing nearest where it was.
            let (i, j) = (sk.curve_index(a)?, sk.curve_index(b)?);
            let at = sk.nearest_crossing(i, j, *near)?;
            Some(fixed(at, "X", format!("x:{a}+{b}:{},{}", at.x, at.y), vec![a.clone(), b.clone()]))
        }
        Element::Middle(id) => {
            let Some(Shape::Line { a, b }) = sk.shape(sk.curve_index(id)?) else { return None };
            Some(fixed(a.lerp(b, 0.5), "Mid", format!("mid:{id}"), vec![id.clone()]))
        }
        Element::Curve(id) => {
            let index = sk.curve_index(id)?;
            Some(Snap::On { at: nearest_on(sk, index, lp)?, index, id: id.clone() })
        }
        Element::Place { at, label, arg, inferred } => {
            let curves = inferred.iter().map(|i| i.curve.clone()).collect();
            Some(Snap::At { at: *at, label, arg: arg.clone(), curves, inferred: inferred.clone() })
        }
        Element::Direction(a, b) => {
            let at = Shape::Line { a: *a, b: *b }.project(lp);
            at.is_finite().then_some(Snap::Along { at })
        }
    }
}

/// The place on curve `index` nearest `p`, between its ends unless it is an infinite line.
fn nearest_on(sk: &Sketch, index: usize, p: Vec2) -> Option<Vec2> {
    let curve = sk.curves.get(index)?;
    let at = match sk.shape(index) {
        Some(shape @ Shape::Line { .. }) if curve.infinite => shape.project(p),
        _ => sk.segs(index).iter().map(|s| s.point_at(s.closest_param(p))).min_by(|a, b| a.dist(p).total_cmp(&b.dist(p)))?,
    };
    at.is_finite().then_some(at)
}

/// The cursor on the sketch's plane, as the elements round it are looked for.
struct Cursor<'a> {
    proj: &'a Proj,
    plane: &'a Plane,
    /// On screen, and on the plane.
    pos: Pos2,
    at: Vec2,
}

impl<'a> Cursor<'a> {
    fn new(proj: &'a Proj, plane: &'a Plane, pos: Pos2) -> Option<Self> {
        Some(Self { proj, plane, pos, at: on_plane(proj, plane, pos)? })
    }

    /// How far (screen points) the place `p` of the plane is from the cursor. The plane can be
    /// tilted, so a distance along it says nothing of the one on screen.
    fn off(&self, p: Vec2) -> Option<f64> {
        let q = self.proj.to_screen(self.plane.to_world(p))?;
        Some(on_screen(q).dist(on_screen(self.pos))).filter(|d| d.is_finite())
    }

    /// A distance along the plane that everything within [`REACH_PX`] on screen lies in: how far the
    /// ring round the cursor reaches on it, with room for what lies between the points looked at.
    /// Where the ring runs off the plane (seen nearly edge-on), any distance.
    fn reach(&self) -> f64 {
        let mut far = 0.0_f64;
        for eighth in 0..8_u8 {
            let to = egui::Vec2::angled(f32::from(eighth) * std::f32::consts::FRAC_PI_4) * REACH_PX;
            let Some(p) = on_plane(self.proj, self.plane, self.pos + to) else { return f64::MAX };
            far = far.max(p.dist(self.at));
        }
        far * 1.25
    }
}

/// The place of the plane under `pos`.
fn on_plane(proj: &Proj, plane: &Plane, pos: Pos2) -> Option<Vec2> {
    let (o, d) = proj.ray(pos);
    plane.intersect_ray(o, d).map(|w| plane.to_local(w)).filter(|p| p.is_finite())
}

fn on_screen(p: Pos2) -> Vec2 {
    Vec2::new(f64::from(p.x), f64::from(p.y))
}

/// What the point can be placed on within [`REACH_PX`] of the cursor, nearest on screen first. At one
/// distance a point comes before a crossing, a middle and a curve. `last` is the point placed before
/// this one: a shape can't end where it started.
fn elements(sk: &Sketch, cursor: &Cursor, last: Option<Vec2>) -> Vec<Element> {
    let near = |p: Vec2| cursor.off(p).filter(|d| *d <= f64::from(REACH_PX) && last.is_none_or(|l| l.dist(p) > 1e-9));
    let visible = solidcraft_engine::view::SketchPointVisibility::new(sk);
    let shown = solidcraft_engine::view::sketch_curves_visible(sk);
    let shown = |i: usize| shown.get(i).copied().unwrap_or(false);
    let mut found: Vec<(f64, u8, Element)> = Vec::new();
    for p in sk.points.iter().filter(|p| visible.takes(p)) {
        if let Some(d) = near(p.pos) {
            found.push((d, 0, Element::Point(p.id.clone())));
        }
    }
    for (at, i, j) in solidcraft_engine::sketch::curve_intersections_near(sk, cursor.at, cursor.reach()) {
        if shown(i)
            && shown(j)
            && let (Some(d), Some(a), Some(b)) = (near(at), sk.curves.get(i), sk.curves.get(j))
        {
            found.push((d, 1, Element::Crossing(a.id.clone(), b.id.clone(), at)));
        }
    }
    for (i, curve) in sk.curves.iter().enumerate().filter(|(i, _)| shown(*i)) {
        if matches!(curve.kind, CurveKind::Line { .. })
            && let Some(Shape::Line { a, b }) = sk.shape(i)
            && let middle = a.lerp(b, 0.5)
            && let Some(d) = near(middle)
            // A point that shows there is offered as the point.
            && !sk.points.iter().any(|p| visible.takes(p) && p.pos.dist(middle) <= 1e-9)
        {
            found.push((d, 2, Element::Middle(curve.id.clone())));
        }
        // Where the snap would put the point, which is what is held.
        if let Some(d) = nearest_on(sk, i, cursor.at).and_then(|at| cursor.off(at)).filter(|d| *d <= f64::from(REACH_PX)) {
            found.push((d, 3, Element::Curve(curve.id.clone())));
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
    app.viewport.snap_cycle = State { held: Some(found), key: None };
}

/// `sketch.snap.hold`: hold the snap the cursor is on. One that is held stays as it is, and where
/// the snap has found nothing there is nothing to hold.
pub(crate) fn hold(app: &mut SolveApp) {
    if app.viewport.snap_cycle.held.is_none() {
        app.viewport.snap_cycle = State { held: taken(app), key: None };
    }
}

/// The key of `sketch.snap.hold` went down: hold the snap until it comes up. A snap that `]` or `[`
/// holds already stays until the click, and the key's own repeats take no new one.
pub(crate) fn press(app: &mut SolveApp, chord: &str, repeat: bool) {
    if repeat || app.viewport.snap_cycle.held.is_some() {
        return;
    }
    drop(app.run(HOLD, serde_json::json!({})));
    let key = chord.rsplit('+').next().filter(|key| crate::keymap::known_key(key));
    app.viewport.snap_cycle.key = key.filter(|_| app.viewport.snap_cycle.held.is_some()).map(Into::into);
}

/// What the snap has taken at the cursor by itself.
fn taken(app: &SolveApp) -> Option<Held> {
    let tool = placing(app)?;
    let sketch = crate::sketch_view::active_sketch(app)?;
    let (pos, rect) = (app.viewport.mouse?, app.viewport.rect?);
    let proj = crate::viewport::projection(app, rect);
    let (at, arg) = crate::viewport::sketch_point_at(app, &proj, pos)?;
    let labels = crate::sketch_tools::current_snap_labels();
    let inferred = crate::inference::all();
    let state = crate::open_meshing::shown_world(app);
    let sk = &state.sketch(sketch)?.sketch;
    let last = app.tool.as_ref().and_then(|t| t.pts.last()).map(|p| p.0);
    // The line the point can slide along with what was inferred: none where that fixes the point.
    let slides = |i: &Inference| crate::inference::direction_line(sk, last?, i).map(|(from, way)| Element::Direction(from, from + way));
    let element = match (&arg, &labels[..], &inferred[..]) {
        // Where a line touches a circle is one place, not any place on the circle.
        (Some(arg), _, [i]) if arg.starts_with("on:") && slides(i).is_none() => None,
        (Some(arg), ..) => of_arg(sk, at, arg).filter(|e| resolve(sk, e, at).is_some()),
        (None, [_], [i]) => slides(i),
        (None, ["H"], []) => Some(Element::Direction(at, at + Vec2::X)),
        (None, ["V"], []) => Some(Element::Direction(at, at + Vec2::Y)),
        // A plain grid point, or none: there is no snap.
        (None, [], _) => return None,
        _ => None,
    };
    let label = labels.first().copied().unwrap_or("Pt");
    let element = element.unwrap_or(Element::Place { at, label, arg, inferred });
    Some(Held { design: app.session.uid, sketch, tool, element })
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
    let cursor = Cursor::new(&proj, &ss.plane, pos)?;
    let last = app.tool.as_ref().and_then(|t| t.pts.last()).map(|p| p.0);
    let mut list = elements(&ss.sketch, &cursor, last);
    let auto = auto.and_then(|(at, arg)| of_arg(&ss.sketch, at, &arg?));
    if let Some(i) = auto.as_ref().and_then(|a| list.iter().position(|e| same(e, a))) {
        let first = list.remove(i);
        list.insert(0, first);
    }
    let from = held.as_ref().map(|h| &h.element).or(auto.as_ref());
    let to = next(&list, from, step)?;
    Some(Held { design: app.session.uid, sketch, tool, element: list.swap_remove(to) })
}

/// Each frame, before the tool follows the cursor: let go of a snap whose element, tool or sketch
/// is gone, that the cursor has left behind, or whose key came up.
pub(crate) fn update(app: &mut SolveApp, ctx: &egui::Context, proj: &Proj, pointer: Option<Pos2>) {
    if app.viewport.snap_cycle.held.is_none() {
        return;
    }
    let key = app.viewport.snap_cycle.key.clone();
    let keep = key.as_deref().is_none_or(|key| ctx.input(|i| crate::keymap::key_held(i, key) || clicked_before_release(i, key))) && {
        let state = crate::open_meshing::shown_world(app);
        crate::sketch_view::active_sketch(app).and_then(|id| state.sketch(id)).is_some_and(|ss| {
            // Off the view the pointer is on a panel: the snap waits for it. So does one its key holds.
            let Some(pos) = pointer.filter(|_| key.is_none()) else { return held(app, &ss.sketch, Vec2::ZERO).is_some() };
            let Some(cursor) = Cursor::new(proj, &ss.plane, pos) else { return false };
            held(app, &ss.sketch, cursor.at).and_then(|snap| cursor.off(snap.at())).is_some_and(|d| d <= f64::from(RELEASE_PX))
        })
    };
    if !keep {
        release(app);
    }
}

/// Whether a click came before `key` went up in this frame: the click still takes the held snap.
fn clicked_before_release(input: &egui::InputState, key: &str) -> bool {
    let click = |e: &egui::Event| matches!(e, egui::Event::PointerButton { button: egui::PointerButton::Primary, pressed: false, .. });
    let up = input.events.iter().position(|e| matches!(e, egui::Event::Key { key: k, pressed: false, .. } if crate::keymap::is_key(*k, key)));
    up.is_some_and(|up| input.events.iter().take(up).any(click))
}

/// Let go of the held snap; whether there was one.
pub(crate) fn release(app: &mut SolveApp) -> bool {
    std::mem::take(&mut app.viewport.snap_cycle).held.is_some()
}
