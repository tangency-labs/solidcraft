//! Loft and Surface Loft shape handles (#16528). While either dialog is open with two or more
//! sections, every connector the loft shows gets a dot on each section, joined by a line from
//! section to section. A dot drags along its section's outline and stores that connector where
//! it is dropped. Add Connector in an outline's right-click menu adds one there, and Reset in a
//! stored connector's right-click menu removes it. The first and the last section get two arrows on the
//! section curve: one for how strongly the loft leaves the section (its length) and one that
//! turns the direction it leaves in about the section's tangent (the end's angle).
//!
//! The engine says where everything is ([`solidcraft_engine::Session::loft_handles`]); this
//! module only projects the pointer onto those polylines and writes the dialog's `connectors`
//! and `leave`, which go to the command as they are.

use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use crate::ui_kit::BackingTooltipExt as _;
use crate::ui_kit::{Item, Menu};
use crate::viewport::Proj;
use egui::{Color32, Pos2, Stroke, vec2};
use serde_json::{Map, Value, json};
use solidcore_record::Vec3;
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::doc::{LoftConnector, LoftConnectorPoint, LoftEndLeave, LoftHandleEnd, LoftHandlePoint, LoftHandles};
use solidcraft_engine::geom::prelude::*;
use solidcraft_theme::Tokens;
use std::sync::Arc;

/// The dialog parameter that holds the stored connectors, each a list of points
/// `{curve, at}`, one a section in section order.
const CONNECTORS: &str = "connectors";
/// The dialog parameter that holds the first and the last section's `{angle, strength}` (or null).
const LEAVE: &str = "leave";
/// The most connectors a loft takes (the engine's `MAX_LOFT_CONNECTORS`).
const MAX_CONNECTORS: usize = 64;
/// How long the strength arrow is at strength 1, in screen points.
const ARROW_PX: f64 = 80.0;
/// The shortest the strength arrow is drawn, in screen points, so it stays a handle.
const ARROW_MIN_PX: f64 = 16.0;
/// How long the angle arrow is, as a share of [`ARROW_PX`].
const ANGLE_ARROW: f64 = 0.6;
/// The square about a dot or an arrow's tip a press takes it in (points).
const GRIP: f32 = 16.0;
/// How near an outline (points) a right-click offers Add Connector there.
const OUTLINE_REACH: f32 = 6.0;
/// How opaque a connector the loft finds by itself is drawn, against a stored one.
const GHOST: f32 = 0.4;
/// The range of a dragged strength and angle (degrees), inside what the command takes.
const STRENGTH: (f64, f64) = (0.1, 2.9);
const ANGLE: f64 = 85.0;

/// The handles' state in an open Loft or Surface Loft dialog. UI state only, never saved or sent
/// with a command.
#[derive(Clone, Debug, Default)]
pub(crate) struct LoftShape {
    /// What the handles were last asked for: the command, its parameters, and the design's
    /// revision, active component and open sketch they were read against.
    asked: Option<Asked>,
    /// The last handles the engine gave, kept while it refuses newer parameters.
    shown: Option<Arc<Shown>>,
    /// The sections of the last parameters seen: a drag ends when they change.
    sections: Option<Value>,
    /// Where a press takes a handle, from the last frame drawn: navigation leaves those alone.
    grips: Vec<egui::Rect>,
    /// The handle being dragged.
    drag: Option<Drag>,
    /// The outline place under the pointer in the last frame (where it was, the section and the
    /// place along it): a right-click there offers Add Connector.
    near: Option<(Pos2, usize, f64)>,
    /// The outline place a right-click opened the menu for.
    menu_at: Option<(usize, f64)>,
    /// Which arrows showed in the last frame (`[end][0 angle, 1 strength]`): their rows show with
    /// them.
    ends_shown: [[bool; 2]; 2],
    /// Each end's typed angle and strength (`[end][0 angle, 1 strength]`), with the value each
    /// text was last written for: the text follows the value while it is not what was typed.
    typed: [[(String, Option<f64>); 2]; 2],
}

/// The question the handles answer: the loft command and its parameters, read against the
/// design's revision, active component and open sketch.
#[derive(Clone, Debug, PartialEq)]
struct Asked {
    command: String,
    params: Value,
    revision: u64,
    component: u64,
    sketch: Option<u64>,
}

/// A drag in progress.
#[derive(Clone, Debug)]
enum Drag {
    /// Connector `connector`'s dot on section `section`: where it is now, the range it may move
    /// in, and its place in the dialog's stored list once it is stored.
    Dot { connector: usize, section: usize, stored: Option<usize>, bounds: Bounds, at: Vec3 },
    /// An end's strength arrow, and how far past its tip the press was (model units).
    Strength { end: usize, grab: f64 },
    /// An end's angle arrow, and how far the press was turned from the arrow (degrees).
    Angle { end: usize, grab: f64 },
}

/// The engine's handles with what this module works out from them once.
#[derive(Debug)]
struct Shown {
    handles: LoftHandles,
    outlines: Vec<Outline>,
    /// Each connector's place along each section's outline (`[connector][section]`).
    places: Vec<Vec<f64>>,
    /// The closed sketch curves (circles, ellipses, periodic splines) of each section's sketch:
    /// only their fraction comes round from 1 to 0.
    closed: Vec<Vec<String>>,
}

/// A section's outline as points with the length along it at each.
#[derive(Debug)]
struct Outline {
    at: Vec<Vec3>,
    lengths: Vec<f64>,
    closed: bool,
    centre: Vec3,
    /// Twice its area as a vector: which way round it runs.
    turn: Vec3,
}

impl Outline {
    fn new(points: &[LoftHandlePoint]) -> Outline {
        let at: Vec<Vec3> = points.iter().map(|p| Vec3::from(p.at)).collect();
        let mut lengths = Vec::with_capacity(at.len());
        let mut sum = 0.0;
        let mut last: Option<Vec3> = None;
        for p in &at {
            if let Some(q) = last {
                sum += p.dist(q);
            }
            lengths.push(sum);
            last = Some(*p);
        }
        let centre = at.iter().fold(Vec3::default(), |s, p| s + *p) * (1.0 / at.len().max(1) as f64);
        let turn = at.windows(2).fold(Vec3::default(), |s, w| if let [a, b] = w { s + (*a - centre).cross(*b - centre) } else { s });
        let closed = at.len() > 2 && matches!((at.first(), at.last()), (Some(a), Some(b)) if a.dist(*b) <= sum * 1e-6);
        Outline { at, lengths, closed, centre, turn }
    }

    fn total(&self) -> f64 {
        self.lengths.last().copied().unwrap_or(0.0)
    }

    /// The segment place `s` lies on (from point `i` to `i + 1`) and how far along it.
    fn segment(&self, s: f64) -> Option<(usize, f64)> {
        let n = self.lengths.len();
        let total = self.total();
        if n < 2 || !(total >= 0.0 && total.is_finite()) || !s.is_finite() {
            return None;
        }
        let s = s.clamp(0.0, total);
        let i = self.lengths.partition_point(|l| *l <= s).saturating_sub(1).min(n - 2);
        let (a, b) = (*self.lengths.get(i)?, *self.lengths.get(i + 1)?);
        let t = if b > a { ((s - a) / (b - a)).clamp(0.0, 1.0) } else { 0.0 };
        Some((i, t))
    }

    /// The point at place `s`.
    fn point(&self, s: f64) -> Option<Vec3> {
        let (i, t) = self.segment(s)?;
        Some(self.at.get(i)?.lerp(*self.at.get(i + 1)?, t))
    }

    /// The place of the point of the outline nearest `p`.
    fn place_of(&self, p: Vec3) -> f64 {
        let mut best = (f64::INFINITY, 0.0);
        for (i, w) in self.at.windows(2).enumerate() {
            let ([a, b], Some(l)) = (w, self.lengths.get(i)) else { continue };
            let ab = *b - *a;
            let len2 = ab.dot(ab);
            let t = if len2 > 0.0 { ((p - *a).dot(ab) / len2).clamp(0.0, 1.0) } else { 0.0 };
            let d = (*a + ab * t).dist(p);
            if d < best.0 {
                best = (d, l + len2.sqrt() * t);
            }
        }
        best.1
    }

    /// How far apart places `a` and `b` are along the outline (the shorter way round a closed one).
    fn gap(&self, a: f64, b: f64) -> f64 {
        let total = self.total();
        if self.closed && total > 0.0 {
            let d = (a - b).rem_euclid(total);
            d.min(total - d)
        } else {
            (a - b).abs()
        }
    }
}

impl Shown {
    fn new(handles: LoftHandles, closed: Vec<Vec<String>>) -> Shown {
        let outlines: Vec<Outline> = handles.sections.iter().map(|s| Outline::new(&s.outline)).collect();
        let places: Vec<Vec<f64>> = handles
            .connectors
            .iter()
            .map(|c| c.points.iter().zip(&outlines).map(|(p, o)| o.place_of(Vec3::from(p.at))).collect::<Vec<f64>>())
            .collect();
        Shown { handles, outlines, places, closed }
    }

    /// The sketch curve and the fraction of its parameter at place `s` of section `k`, as a
    /// connector point stores it. A step of the polyline lies on the curve of the point it starts
    /// at (an outline point names the curve that follows it); where the step ends at a joint, the
    /// point's `before` names the same point as the end of that curve.
    fn on_curve(&self, k: usize, s: f64) -> Option<(String, f64)> {
        let (i, t) = self.outlines.get(k)?.segment(s)?;
        let points = &self.handles.sections.get(k)?.outline;
        let (a, b) = (points.get(i)?, points.get(i + 1)?);
        let curve = a.curve.as_ref()?;
        let fraction = match &b.before {
            Some(end) if &end.curve == curve => a.fraction + (end.fraction - a.fraction) * t,
            _ if b.curve.as_ref() == Some(curve) => {
                // Across the seam of a closed curve the fraction comes round from 1 to 0; an open
                // curve's runs straight from one label to the other (a whole line: 0 to 1).
                let (mut fa, mut fb) = (a.fraction, b.fraction);
                if self.closed.get(k).is_some_and(|c| c.contains(curve)) {
                    if fb - fa > 0.5 {
                        fa += 1.0;
                    } else if fa - fb > 0.5 {
                        fb += 1.0;
                    }
                }
                let f = fa + (fb - fa) * t;
                if f > 1.0 { f - 1.0 } else { f }
            }
            // The end of the step is on no label of this curve: only its start is known.
            _ => a.fraction,
        };
        fraction.is_finite().then(|| (curve.clone(), fraction.clamp(0.0, 1.0)))
    }

    /// Where on each section a connector added at place `s` of section `k` goes: between the
    /// connectors either side of it there, at the same share of the way on every section. None
    /// when it would sit on a dot or no place can be found.
    fn added(&self, k: usize, s: f64) -> Option<Vec<Value>> {
        let ok = self.outlines.get(k)?;
        let on_k: Vec<(usize, f64)> = self.places.iter().enumerate().filter_map(|(c, p)| Some((c, *p.get(k)?))).collect();
        if on_k.is_empty() || on_k.iter().any(|(_, u)| ok.gap(*u, s) < ok.total() * 0.005) {
            return None;
        }
        self.outlines
            .iter()
            .enumerate()
            .map(|(i, oi)| {
                let place = if i == k { s } else { self.carried(k, s, &on_k, i, oi)? };
                let (curve, at) = self.on_curve(i, place)?;
                Some(json!({"curve": curve, "at": at}))
            })
            .collect()
    }

    /// Place `s` of section `k` carried to section `i`, between the connectors either side.
    fn carried(&self, k: usize, s: f64, on_k: &[(usize, f64)], i: usize, oi: &Outline) -> Option<f64> {
        let ok = self.outlines.get(k)?;
        let (tk, ti) = (ok.total(), oi.total());
        let place = |c: usize| self.places.get(c).and_then(|p| p.get(i)).copied();
        if ok.closed && oi.closed && tk > 0.0 && ti > 0.0 {
            let back = |u: f64| (s - u).rem_euclid(tk);
            let ahead = |u: f64| (u - s).rem_euclid(tk);
            let prev = on_k.iter().min_by(|a, b| back(a.1).total_cmp(&back(b.1)))?;
            let next = on_k.iter().min_by(|a, b| ahead(a.1).total_cmp(&ahead(b.1)))?;
            let one = prev.0 == next.0;
            let span_k = if one { tk } else { back(prev.1) + ahead(next.1) };
            if span_k <= 0.0 {
                return None;
            }
            let share = back(prev.1) / span_k;
            let (pi, ni) = (place(prev.0)?, place(next.0)?);
            let fwd = (ni - pi).rem_euclid(ti);
            // The way round section `i` from `prev` to `next` that passes no other connector;
            // with no other connector to tell, the way the outlines turn.
            let same_turn = ok.turn.dot(oi.turn) >= 0.0;
            let forward = if one {
                same_turn
            } else {
                let others: Vec<f64> =
                    self.places.iter().enumerate().filter(|(c, _)| *c != prev.0 && *c != next.0).filter_map(|(_, p)| p.get(i).copied()).collect();
                let ahead_of_prev = |u: f64| (u - pi).rem_euclid(ti);
                let in_fwd = others.iter().any(|u| ahead_of_prev(*u) > 0.0 && ahead_of_prev(*u) < fwd);
                let in_back = others.iter().any(|u| ahead_of_prev(*u) > fwd);
                if in_fwd != in_back { !in_fwd } else { same_turn }
            };
            let span_i = match (one, forward) {
                (true, _) => ti,
                (false, true) => fwd,
                (false, false) => (pi - ni).rem_euclid(ti),
            };
            let at = if forward { pi + share * span_i } else { pi - share * span_i };
            Some(at.rem_euclid(ti))
        } else {
            // Open outlines: between the connectors either side, or the outline's ends, which
            // pair as the outlines run.
            let same_way = match (ok.at.first(), ok.at.last(), oi.at.first(), oi.at.last()) {
                (Some(a), Some(b), Some(c), Some(d)) => (*b - *a).dot(*d - *c) >= 0.0,
                _ => true,
            };
            let lower = on_k.iter().filter(|x| x.1 < s).max_by(|a, b| a.1.total_cmp(&b.1));
            let upper = on_k.iter().filter(|x| x.1 > s).min_by(|a, b| a.1.total_cmp(&b.1));
            let (ak, ai) = match lower {
                Some((c, u)) => (*u, place(*c)?),
                None => (0.0, if same_way { 0.0 } else { ti }),
            };
            let (bk, bi) = match upper {
                Some((c, u)) => (*u, place(*c)?),
                None => (tk, if same_way { ti } else { 0.0 }),
            };
            let share = if bk > ak { (s - ak) / (bk - ak) } else { 0.5 };
            Some(ai + share * (bi - ai))
        }
    }
}

/// The range a dragged dot may move in along its section: up to just before the dots either
/// side of it, the outline's ends, or (alone on a closed outline) all the way round.
#[derive(Clone, Copy, Debug)]
struct Bounds {
    lower: f64,
    upper: f64,
    lower_dot: bool,
    upper_dot: bool,
    total: f64,
    closed: bool,
}

impl Bounds {
    fn around(outline: &Outline, at: f64, others: &[f64]) -> Bounds {
        let total = outline.total();
        if outline.closed && total > 0.0 {
            let back = others.iter().map(|u| (at - u).rem_euclid(total)).filter(|x| *x > 0.0).fold(f64::INFINITY, f64::min);
            let ahead = others.iter().map(|u| (u - at).rem_euclid(total)).filter(|x| *x > 0.0).fold(f64::INFINITY, f64::min);
            if back.is_finite() && ahead.is_finite() {
                Bounds { lower: at - back, upper: at + ahead, lower_dot: true, upper_dot: true, total, closed: true }
            } else {
                Bounds { lower: at - total, upper: at + total, lower_dot: false, upper_dot: false, total, closed: true }
            }
        } else {
            let lower = others.iter().copied().filter(|u| *u < at).fold(f64::NEG_INFINITY, f64::max);
            let upper = others.iter().copied().filter(|u| *u > at).fold(f64::INFINITY, f64::min);
            Bounds {
                lower: if lower.is_finite() { lower } else { 0.0 },
                upper: if upper.is_finite() { upper } else { total },
                lower_dot: lower.is_finite(),
                upper_dot: upper.is_finite(),
                total,
                closed: false,
            }
        }
    }

    /// Place `s` kept inside the range.
    fn clamp(&self, s: f64) -> f64 {
        let margin = (self.total * 0.003).min((self.upper - self.lower) * 0.25).max(0.0);
        let lo = if self.lower_dot { self.lower + margin } else { self.lower };
        let hi = if self.upper_dot { self.upper - margin } else { self.upper };
        let (lo, hi) = (lo.min(hi), hi.max(lo));
        if !(lo.is_finite() && hi.is_finite() && s.is_finite()) {
            return s;
        }
        let outside = |x: f64| {
            if x < lo {
                lo - x
            } else if x > hi {
                x - hi
            } else {
                0.0
            }
        };
        let s = if self.closed && self.total > 0.0 {
            // The copy of `s` a whole turn either way that lies in the range, else nearest it.
            [s - self.total, s, s + self.total].into_iter().min_by(|a, b| outside(*a).total_cmp(&outside(*b))).unwrap_or(s)
        } else {
            s
        };
        let v = s.clamp(lo, hi);
        if self.closed && self.total > 0.0 { v.rem_euclid(self.total) } else { v }
    }
}

/// Whether `d` is a dialog these handles belong to.
pub(crate) fn applies(d: &Dialog) -> bool {
    matches!(d.kind, Kind::Loft { .. } | Kind::Surface(crate::dialogs_surface::Surf::Loft { .. }))
}

/// Whether a press at `p` belongs to these handles (drawn there in the last frame, or one is
/// being dragged), so navigation leaves it to them.
pub(crate) fn owns_pointer(d: &Dialog, p: Pos2) -> bool {
    d.loft_shape.drag.is_some() || d.loft_shape.grips.iter().any(|r| r.contains(p))
}

/// Which ends of a loft with parameters `p` take a `leave`: none with rails, a centerline or a
/// point section; on a surface loft only an end whose `continuity` (from `p`, or `continuity`
/// when given) is G0.
pub(crate) fn ends_allowed(p: &Value, continuity: Option<&Value>) -> [bool; 2] {
    let rails = p.get("rails").and_then(Value::as_array).is_some_and(|r| !r.is_empty());
    let centerline = p.get("centerline").is_some_and(|c| !c.is_null());
    let point = p.get("sections").and_then(Value::as_array).is_some_and(|s| s.iter().any(|sec| sec.get("point").is_some()));
    if rails || centerline || point {
        return [false; 2];
    }
    let continuity = continuity.or_else(|| p.get("continuity"));
    let g0 = |end: usize| {
        continuity.and_then(Value::as_array).and_then(|c| c.get(end)).and_then(Value::as_str).is_none_or(|w| w.trim().eq_ignore_ascii_case("g0"))
    };
    [g0(0), g0(1)]
}

/// Put the dialog's stored connectors and end leaves into the command's parameters `p` for a
/// loft of `sections` sections: connectors that do not have one point a section are not sent
/// (an empty list, so an edit does not keep the feature's either), nor a leave at an end that
/// takes none. Nothing is put in when the dialog has neither.
pub(crate) fn shape_params(extra: &Map<String, Value>, sections: usize, ends: [bool; 2], p: &mut Value) {
    let Value::Object(m) = p else { return };
    if extra.contains_key(CONNECTORS) {
        m.insert(CONNECTORS.into(), Value::Array(connector_list(extra, sections)));
    }
    if let Some(Value::Array(list)) = extra.get(LEAVE) {
        let one = |end: usize| if ends.get(end).copied().unwrap_or(false) { list.get(end).cloned().unwrap_or(Value::Null) } else { Value::Null };
        m.insert(LEAVE.into(), json!([one(0), one(1)]));
    }
}

/// Keep an edited loft's stored connectors and end leaves in its dialog's `extra`.
pub(crate) fn restore(extra: &mut Map<String, Value>, connectors: &[LoftConnector], leave: &[Option<LoftEndLeave>; 2]) {
    if !connectors.is_empty() {
        let points: Vec<&Vec<LoftConnectorPoint>> = connectors.iter().map(|c| &c.points).collect();
        if let Ok(v) = serde_json::to_value(points) {
            extra.insert(CONNECTORS.into(), v);
        }
    }
    if leave.iter().any(Option::is_some)
        && let Ok(v) = serde_json::to_value(leave)
    {
        extra.insert(LEAVE.into(), v);
    }
}

/// A right-click on a section's outline (within [`OUTLINE_REACH`] of it in the last frame): the
/// viewport's menu offers Add Connector there. False when the click is not on one, or when a
/// right-click confirms the dialog's input instead (Preferences), as on a Frame Member's tubes.
pub(crate) fn open_menu(app: &mut SolveApp, at: Pos2) -> bool {
    if app.preferences.right_click_confirms {
        return false;
    }
    let Some(d) = app.dialog.as_mut().filter(|d| applies(d)) else { return false };
    let Some((_, k, place)) = d.loft_shape.near.filter(|(p, ..)| p.distance(at) <= OUTLINE_REACH) else { return false };
    d.loft_shape.menu_at = Some((k, place));
    crate::context_menu::open_for(app, at, crate::context_menu::Target::LoftOutline);
    true
}

/// The outline's menu: Add Connector where it was right-clicked, available while a connector
/// can go there.
pub(crate) fn menu_items(app: &SolveApp) -> Vec<Item> {
    let can = app.dialog.as_ref().is_some_and(|d| added_at_menu(d).is_some());
    vec![crate::context_menu::act("ui.loftAddConnector", tr!("ui.loft_add_connector"), "").on(can)]
}

/// Whether the outline's menu still belongs to an open loft dialog.
pub(crate) fn menu_valid(app: &SolveApp) -> bool {
    app.dialog.as_ref().is_some_and(|d| applies(d) && d.loft_shape.menu_at.is_some())
}

/// The connector Add Connector would store: its points, one a section.
fn added_at_menu(d: &Dialog) -> Option<Vec<Value>> {
    let (k, place) = d.loft_shape.menu_at?;
    let shown = d.loft_shape.shown.as_ref()?;
    if connector_list(&d.extra, shown.outlines.len()).len() >= MAX_CONNECTORS {
        return None;
    }
    shown.added(k, place)
}

/// Add Connector from the outline's menu: a stored connector where the outline was right-clicked,
/// between the connectors either side of it on every section. Undo takes it back.
pub(crate) fn add_from_menu(app: &mut SolveApp) {
    let Some(d) = app.dialog.as_mut().filter(|d| applies(d)) else { return };
    let points = added_at_menu(d);
    d.loft_shape.menu_at = None;
    let (Some(points), Some(count)) = (points, d.loft_shape.shown.as_ref().map(|s| s.outlines.len())) else { return };
    let before = d.extra.clone();
    let mut list = connector_list(&d.extra, count);
    list.push(Value::Array(points));
    d.extra.insert(CONNECTORS.into(), Value::Array(list));
    crate::dialog_drag_undo::record(d, before);
}

/// The first and the last section's Angle and Strength rows, while their arrows show: typed
/// values move the arrows, dragged arrows rewrite the text. True when Enter was pressed in one.
pub(crate) fn rows(app: &SolveApp, ui: &mut egui::Ui, d: &mut Dialog) -> bool {
    let doc = &app.session.doc;
    let mut enter = false;
    notes(ui, d);
    for end in 0..2 {
        let labels = if end == 0 { ["ui.loft_start_angle", "ui.loft_start_strength"] } else { ["ui.loft_end_angle", "ui.loft_end_strength"] };
        for field in 0..2 {
            if !d.loft_shape.ends_shown.get(end).and_then(|f| f.get(field)).copied().unwrap_or(false) {
                continue;
            }
            let (angle, strength) = leave_of(&d.extra, end);
            let current = if field == 0 { angle } else { strength };
            // A text that is empty is the default; anything else must be a value in range.
            let read = |text: &str| -> Option<f64> {
                if text.trim().is_empty() {
                    return Some(if field == 0 { 0.0 } else { 1.0 });
                }
                if field == 0 {
                    let a = crate::length_input::eval(doc, text, ValueKind::Angle).ok()?.to_degrees();
                    (a.is_finite() && a.abs() <= ANGLE).then_some(a)
                } else {
                    let v = crate::length_input::eval(doc, text, ValueKind::Unitless).ok()?;
                    (v.is_finite() && (STRENGTH.0..=STRENGTH.1).contains(&v)).then_some(v)
                }
            };
            let Some(slot) = d.loft_shape.typed.get_mut(end).and_then(|f| f.get_mut(field)) else { continue };
            // The value moved (an arrow, Reset, Undo): the text shows it, unless it already reads so.
            if slot.1 != Some(current) && read(&slot.0) != Some(current) {
                slot.0 = shown_value(field, current);
                slot.1 = Some(current);
            }
            let mut text = slot.0.clone();
            let warning = if read(&text).is_none() {
                Some(if field == 0 {
                    tr!("ui.loft_angle_out_of_range", min = &format!("{}", -ANGLE), max = &format!("{ANGLE}"))
                } else {
                    tr!("ui.loft_strength_out_of_range", min = &format!("{}", STRENGTH.0), max = &format!("{}", STRENGTH.1))
                })
            } else {
                None
            };
            let label = labels.get(field).copied().unwrap_or_default();
            let hint = if field == 0 { "0 deg" } else { "1" };
            let (pressed, _) = crate::ui_kit::checked_row(ui, label, &mut text, hint, warning.as_deref());
            enter |= pressed;
            if text != slot.0 {
                if let Some(v) = read(&text).filter(|v| *v != current) {
                    if field == 0 {
                        set_leave(&mut d.extra, end, v, strength);
                    } else {
                        set_leave(&mut d.extra, end, angle, v);
                    }
                    slot.1 = Some(v);
                }
                slot.0 = text;
            }
        }
    }
    enter
}

/// What the dialog says about its connectors: that the stored ones do not fit the sections now
/// picked and are not used (Undo of the pick brings them back), and why the engine left any out.
fn notes(ui: &mut egui::Ui, d: &Dialog) {
    let sections = d.loft_shape.asked.as_ref().and_then(|a| a.params.get("sections")).and_then(Value::as_array).map(Vec::len);
    let stored = d.extra.get(CONNECTORS).and_then(Value::as_array).is_some_and(|l| !l.is_empty());
    if let Some(n) = sections
        && stored
        && connector_list(&d.extra, n).is_empty()
    {
        crate::ui_kit::status_line(ui, tr!("ui.loft_connectors_unused"), crate::ui_kit::StatusTone::Warning);
    }
    for problem in d.loft_shape.shown.iter().flat_map(|s| &s.handles.problems) {
        crate::ui_kit::status_line(ui, problem, crate::ui_kit::StatusTone::Warning);
    }
}

/// A value as its row shows it: an angle in degrees with its unit, a strength as a number, with
/// no trailing zeros.
fn shown_value(field: usize, v: f64) -> String {
    let number = format!("{v:.2}");
    let number = number.trim_end_matches('0').trim_end_matches('.');
    if field == 0 { format!("{number} deg") } else { number.to_string() }
}

/// Whether an end takes an angle: the kernel gave its section's plane and outward side (a
/// section that is not planar has neither).
fn angle_allowed(end: &LoftHandleEnd) -> bool {
    end.normal.is_some() && end.outward.is_some()
}

/// The stored connectors, when each has a point on every one of `sections` sections; else none.
fn connector_list(extra: &Map<String, Value>, sections: usize) -> Vec<Value> {
    match extra.get(CONNECTORS) {
        Some(Value::Array(list)) if list.iter().all(|c| c.as_array().is_some_and(|a| a.len() == sections)) => list.clone(),
        _ => Vec::new(),
    }
}

/// An end's angle (degrees) and strength in the dialog: 0 and 1 when it has none.
fn leave_of(extra: &Map<String, Value>, end: usize) -> (f64, f64) {
    let entry = extra.get(LEAVE).and_then(Value::as_array).and_then(|l| l.get(end));
    let number = |key: &str, default: f64| entry.and_then(|e| e.get(key)).and_then(Value::as_f64).filter(|x| x.is_finite()).unwrap_or(default);
    (number("angle", 0.0), number("strength", 1.0))
}

/// Set an end's angle and strength in the dialog; 0 and 1 is none.
fn set_leave(extra: &mut Map<String, Value>, end: usize, angle: f64, strength: f64) {
    let mut list = match extra.get(LEAVE) {
        Some(Value::Array(l)) if l.len() == 2 => l.clone(),
        _ => vec![Value::Null, Value::Null],
    };
    let entry = if angle == 0.0 && strength == 1.0 { Value::Null } else { json!({"angle": angle, "strength": strength}) };
    if let Some(slot) = list.get_mut(end) {
        *slot = entry;
    }
    extra.insert(LEAVE.into(), Value::Array(list));
}

/// The loft command and parameters the dialog would run now (the edited feature's, unwrapped).
fn loft_params(app: &SolveApp, d: &Dialog) -> Option<Asked> {
    let (cmd, p) = crate::dialogs::preview_commands(app, d).ok()?.into_iter().next()?;
    let (cmd, p) = if cmd == "timeline.redefine" { (p.get("command")?.as_str()?.to_string(), p.get("params")?.clone()) } else { (cmd, p) };
    let s = &app.session;
    matches!(cmd.as_str(), "solid.loft" | "surface.loft").then_some(Asked {
        command: cmd,
        params: p,
        revision: s.revision,
        component: s.active_component,
        sketch: s.active_sketch,
    })
}

/// The closed curves of each of a loft's `count` sections, from the sketch its parameters name.
fn closed_curves(app: &SolveApp, params: &Value, count: usize) -> Vec<Vec<String>> {
    let world = crate::open_meshing::session_world(&app.session);
    let sections = params.get("sections").and_then(Value::as_array);
    (0..count)
        .map(|k| {
            let sketch = sections.and_then(|s| s.get(k)).and_then(|s| s.get("sketch")).and_then(Value::as_u64).and_then(|id| world.sketch(id));
            sketch.map_or_else(Vec::new, |ss| ss.sketch.curves.iter().filter(|c| c.kind.ends().is_none()).map(|c| c.id.clone()).collect())
        })
        .collect()
}

/// The handles for `asked`: asked of the engine (on the window thread, a scratch copy of the
/// design) only when the parameters or the design changed and no handle is being dragged (a drag
/// moves its handle itself until it ends). A refusal keeps the last handles while the sections
/// are as many; the dialog shows the loft's refusal from its preview.
fn refresh(app: &SolveApp, d: &mut Dialog, asked: &Asked) -> Option<Arc<Shown>> {
    let state = &mut d.loft_shape;
    if state.drag.is_none() && state.asked.as_ref() != Some(asked) {
        match app.session.loft_handles(&asked.command, &asked.params) {
            Ok(handles) => {
                let closed = closed_curves(app, &asked.params, handles.sections.len());
                state.shown = Some(Arc::new(Shown::new(handles, closed)));
            }
            Err(_) => {
                let count = asked.params.get("sections").and_then(Value::as_array).map_or(0, Vec::len);
                if state.shown.as_ref().is_some_and(|s| s.handles.sections.len() != count) {
                    state.shown = None;
                }
            }
        }
        state.asked = Some(asked.clone());
    }
    state.shown.clone()
}

/// Millimetres per screen point at `c`.
fn mm_per_px(proj: &Proj, c: Vec3) -> Option<f64> {
    let (_, view) = proj.ray(proj.to_screen(c)?);
    let u = view.any_perp().normalized()?;
    let (a, b) = (proj.to_screen(c)?, proj.to_screen(c + u)?);
    let px = f64::from(a.distance(b));
    (px > 1e-9).then(|| 1.0 / px)
}

/// The place along an outline (on screen as `screen`) nearest the pointer `p`, and how far the
/// pointer is from it in points.
fn nearest_on_screen(screen: &[Option<Pos2>], outline: &Outline, p: Pos2) -> Option<(f64, f32)> {
    let mut best: Option<(f64, f32)> = None;
    for i in 0..screen.len().saturating_sub(1) {
        let (Some(Some(a)), Some(Some(b))) = (screen.get(i), screen.get(i + 1)) else { continue };
        let (Some(l0), Some(l1)) = (outline.lengths.get(i), outline.lengths.get(i + 1)) else { continue };
        let v = *b - *a;
        let t = if v.length_sq() > 0.0 { ((p - *a).dot(v) / v.length_sq()).clamp(0.0, 1.0) } else { 0.0 };
        let dist = p.distance(*a + v * t);
        if best.is_none_or(|(_, d)| dist < d) {
            best = Some((l0 + (l1 - l0) * f64::from(t), dist));
        }
    }
    best
}

/// The one item of a handle's right-click menu: Reset, available when `on`.
fn reset_item(on: bool) -> Item {
    Item::action("loft.reset", tr!("ui.reset"), "").on(on)
}

/// A value shown beside a dragged or hovered arrow.
fn readout(painter: &egui::Painter, at: Pos2, text: String) {
    let t = Tokens::get();
    let galley = painter.layout_no_wrap(text, egui::FontId::proportional(t.font_label), t.text);
    let rect = egui::Rect::from_min_size(at + vec2(12.0, -galley.size().y - 12.0), galley.size() + vec2(8.0, 4.0));
    painter.rect(rect, t.radius_sm.saturating_sub(1), t.overlay, Stroke::new(1.0, t.manipulator), egui::StrokeKind::Inside);
    painter.galley(rect.min + vec2(4.0, 2.0), galley, t.text);
}

/// Draw the handles of the open Loft or Surface Loft dialog `d` and take their drags (called by
/// the canvas while `d` is out of the app).
pub(crate) fn show(app: &SolveApp, ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj, d: &mut Dialog) {
    d.loft_shape.grips.clear();
    d.loft_shape.near = None;
    d.loft_shape.ends_shown = [[false; 2]; 2];
    let Some(asked) = loft_params(app, d) else {
        d.loft_shape.drag = None;
        return;
    };
    // Other sections end a drag. The stored connectors stay in the dialog: the command gets
    // none while they do not fit the sections (the rows say so), and Undo of the pick that
    // changed them finds them as they were.
    let sections_now = asked.params.get("sections").cloned();
    if d.loft_shape.sections.is_some() && d.loft_shape.sections != sections_now {
        d.loft_shape.drag = None;
    }
    d.loft_shape.sections = sections_now;
    let ends_ok = ends_allowed(&asked.params, None);
    let Some(shown) = refresh(app, d, &asked) else {
        d.loft_shape.drag = None;
        return;
    };
    if shown.outlines.len() < 2 {
        d.loft_shape.drag = None;
        return;
    }
    // An end's angle needs its section's plane and outward side from the kernel: a section that
    // is not planar has neither, and takes no angle.
    d.loft_shape.ends_shown = [0, 1].map(|e| {
        let end = shown.handles.ends.get(e).filter(|_| ends_ok.get(e).copied().unwrap_or(false));
        [end.is_some_and(angle_allowed), end.is_some()]
    });
    let mut held = false;
    connectors(ui, painter, proj, d, &shown, &mut held);
    arrows(ui, painter, proj, d, &shown, ends_ok, &mut held);
    if !held {
        d.loft_shape.drag = None;
    }
}

/// The connectors' dots and lines, the outline place a right-click adds one at, and their drags.
fn connectors(ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj, d: &mut Dialog, shown: &Shown, held: &mut bool) {
    let t = Tokens::get();
    let count = shown.outlines.len();
    let screens: Vec<Vec<Option<Pos2>>> = shown.outlines.iter().map(|o| o.at.iter().map(|p| proj.to_screen(*p)).collect()).collect();
    let hover = ui.input(|i| i.pointer.hover_pos());
    // The outline place under the pointer: a right-click there offers Add Connector (the
    // viewport's right-click asks [`open_menu`]). No widget, so a left click there still picks.
    d.loft_shape.near = None;
    // Each outline's middle, for scenarios to click or right-click on.
    for (k, (o, screen)) in shown.outlines.iter().zip(&screens).enumerate() {
        let at = |i: usize| screen.get(i).copied().flatten();
        let middle = o.segment(o.total() * 0.5).and_then(|(i, t)| Some(at(i)?.lerp(at(i + 1)?, t as f32)));
        if let Some(at) = middle {
            crate::scenario::publish_handle(&format!("loft.outline.{k}"), at);
        }
    }
    if d.loft_shape.drag.is_none()
        && let Some(p) = hover
    {
        let near = shown
            .outlines
            .iter()
            .zip(&screens)
            .enumerate()
            .filter_map(|(k, (o, s))| nearest_on_screen(s, o, p).map(|(place, dist)| (k, place, dist)))
            .min_by(|a, b| a.2.total_cmp(&b.2))
            .filter(|(_, _, dist)| *dist < OUTLINE_REACH);
        if let Some((k, place, _)) = near {
            d.loft_shape.near = Some((p, k, place));
        }
    }
    // Each connector's dot on each section: where it is drawn, whether it is hot.
    let mut dots: Vec<Vec<Option<(Pos2, bool)>>> = Vec::with_capacity(shown.handles.connectors.len());
    for (c, conn) in shown.handles.connectors.iter().enumerate() {
        let mut row = Vec::with_capacity(count);
        for (k, point) in conn.points.iter().enumerate() {
            let dragged_at = match &d.loft_shape.drag {
                Some(Drag::Dot { connector, section, at, .. }) if *connector == c && *section == k => Some(*at),
                _ => None,
            };
            let Some(pos) = proj.to_screen(dragged_at.unwrap_or_else(|| Vec3::from(point.at))) else {
                row.push(None);
                continue;
            };
            crate::scenario::publish_handle(&format!("loft.connector.{c}.{k}"), pos);
            // A stored connector also by its place in the dialog's list, which a requery keeps.
            if let Some(i) = conn.stored {
                crate::scenario::publish_handle(&format!("loft.stored.{i}.{k}"), pos);
            }
            let rect = egui::Rect::from_center_size(pos, vec2(GRIP, GRIP));
            d.loft_shape.grips.push(rect);
            let r = ui.interact(rect, egui::Id::unique(("sc_loft_dot", c, k)), egui::Sense::click_and_drag());
            let dragging = r.dragged_by(egui::PointerButton::Primary);
            let tip = if conn.stored.is_some() { tr!("ui.loft_connector_stored_tip") } else { tr!("ui.loft_connector_default_tip") };
            let r = if dragging { r } else { r.backing_on_hover_text(tip) };
            // Reset in a stored connector's right-click menu gives it back to the loft's own
            // pairing. The loft's own connectors have no menu.
            if let Some(i) = conn.stored
                && Menu::context_items(&r, &[reset_item(true)]).is_some()
            {
                let mut list = connector_list(&d.extra, count);
                if i < list.len() {
                    let before = d.extra.clone();
                    list.remove(i);
                    d.extra.insert(CONNECTORS.into(), Value::Array(list));
                    crate::dialog_drag_undo::record(d, before);
                }
            }
            if r.drag_started_by(egui::PointerButton::Primary)
                && let (Some(outline), Some(here)) = (shown.outlines.get(k), shown.places.get(c).and_then(|p| p.get(k)).copied())
            {
                let others: Vec<f64> = shown.places.iter().enumerate().filter(|(j, _)| *j != c).filter_map(|(_, p)| p.get(k).copied()).collect();
                let stored = conn.stored.filter(|i| *i < connector_list(&d.extra, count).len());
                let bounds = Bounds::around(outline, here, &others);
                d.loft_shape.drag = Some(Drag::Dot { connector: c, section: k, stored, bounds, at: Vec3::from(point.at) });
            }
            let mut pos = pos;
            if dragging
                && let Some(p) = r.interact_pointer_pos()
                && let (Some(outline), Some(screen)) = (shown.outlines.get(k), screens.get(k))
                && let Some(Drag::Dot { connector, section, stored, bounds, at }) = d.loft_shape.drag.clone()
                && connector == c
                && section == k
            {
                *held = true;
                crate::tool_modifiers::set_manipulator_dragging(true);
                if let Some((place, _)) = nearest_on_screen(screen, outline, p) {
                    let place = bounds.clamp(place);
                    let new_at = outline.point(place).unwrap_or(at);
                    let mut stored = stored;
                    if let Some((curve, fraction)) = shown.on_curve(k, place) {
                        write_dot(d, shown, c, k, &mut stored, curve, fraction);
                    }
                    d.loft_shape.drag = Some(Drag::Dot { connector, section, stored, bounds, at: new_at });
                    pos = proj.to_screen(new_at).unwrap_or(pos);
                }
            }
            let hot = r.hovered() || dragging;
            if hot {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
            }
            row.push(Some((pos, hot)));
        }
        dots.push(row);
    }
    // The lines first, then the dots over them, in one look: a stored connector in the
    // manipulator colour, one the loft finds by itself in the dim ink of inactive marks
    // (as a quiet joint symbol), ghosted.
    let ink_of = |stored: bool| if stored { t.manipulator } else { t.text_dim.gamma_multiply(GHOST) };
    let ring_of = |opaque: bool| if opaque { t.overlay } else { t.overlay.gamma_multiply(GHOST) };
    for (conn, row) in shown.handles.connectors.iter().zip(&dots) {
        let pts: Vec<Pos2> = row.iter().flatten().map(|(p, _)| *p).collect();
        painter.add(egui::Shape::line(pts, Stroke::new(1.5, ink_of(conn.stored.is_some()))));
    }
    for (conn, row) in shown.handles.connectors.iter().zip(&dots) {
        let stored = conn.stored.is_some();
        for (pos, hot) in row.iter().flatten() {
            let (ink, r) = if *hot { (t.accent, 6.5) } else { (ink_of(stored), 5.0) };
            painter.circle(*pos, r, ink, Stroke::new(1.5, ring_of(stored || *hot)));
        }
    }
}

/// Write a dragged dot (connector `c` on section `k`, now at `curve` and `fraction`) into the
/// dialog's stored connectors: the connector it is stored as (`stored`), or a new one with the
/// connector's other points as shown, whose place `stored` then holds.
fn write_dot(d: &mut Dialog, shown: &Shown, c: usize, k: usize, stored: &mut Option<usize>, curve: String, fraction: f64) {
    let count = shown.outlines.len();
    let mut list = connector_list(&d.extra, count);
    let point = json!({"curve": curve, "at": fraction.clamp(0.0, 1.0)});
    if let Some(slot) = stored.and_then(|i| list.get_mut(i)).and_then(Value::as_array_mut) {
        if let Some(p) = slot.get_mut(k) {
            *p = point;
        }
    } else {
        let Some(conn) = shown.handles.connectors.get(c) else { return };
        let points: Option<Vec<Value>> = conn
            .points
            .iter()
            .enumerate()
            .map(|(j, p)| {
                if j == k { Some(point.clone()) } else { p.curve.as_ref().map(|id| json!({"curve": id, "at": p.fraction.clamp(0.0, 1.0)})) }
            })
            .collect();
        let Some(points) = points else { return };
        if list.len() >= MAX_CONNECTORS {
            return;
        }
        list.push(Value::Array(points));
        *stored = Some(list.len().saturating_sub(1));
    }
    d.extra.insert(CONNECTORS.into(), Value::Array(list));
}

/// The arrows at the first and the last section: strength and angle, and their drags.
fn arrows(ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj, d: &mut Dialog, shown: &Shown, ends_ok: [bool; 2], held: &mut bool) {
    let t = Tokens::get();
    let [strength_ink, strength_hot] = [t.manipulator, t.accent];
    let [angle_ink, angle_hot] = crate::canvas::second_inks();
    let ends = &shown.handles.ends;
    for (e, end) in ends.iter().enumerate().take(2) {
        if !ends_ok.get(e).copied().unwrap_or(false) {
            continue;
        }
        let foot = Vec3::from(end.foot.at);
        let Some(fs) = proj.to_screen(foot) else { continue };
        let Some(px) = mm_per_px(proj, foot) else { continue };
        // The kernel's frame at the foot. Where it gives none (rails, holes, a section that is
        // not planar), one from the drawn section: its plane's normal and its direction there.
        let other = ends.get(1 - e.min(1)).map(|o| Vec3::from(o.foot.at));
        let outline = shown.outlines.get(if e == 0 { 0 } else { shown.outlines.len().saturating_sub(1) });
        let centre = outline.map(|o| o.centre);
        let towards_other = |n: Vec3| if other.is_some_and(|o| (o - foot).dot(n) < 0.0) { -n } else { n };
        let leaving = end.leaving.map(Vec3::from).and_then(|v| v.normalized()).or_else(|| {
            let n = end.normal.map(Vec3::from).or_else(|| outline.map(|o| o.turn))?.normalized()?;
            Some(towards_other(n))
        });
        let Some(l) = leaving else { continue };
        let tangent = end.tangent.map(Vec3::from).and_then(|v| v.normalized()).or_else(|| {
            let o = outline?;
            let s = o.place_of(foot);
            let span = o.total() * 0.001;
            (o.point(s + span)? - o.point(s - span)?).normalized()
        });
        // The side a positive angle turns the leaving direction to, square to it: about the
        // section's tangent towards the kernel's outward normal; without a tangent, that normal
        // made square to the leaving direction; without either, away from the outline's middle.
        let outward_given = end.outward.map(Vec3::from).and_then(|v| v.normalized());
        let side = match (tangent.and_then(|t| t.cross(l).normalized()), outward_given) {
            (Some(s), Some(out)) => Some(if s.dot(out) < 0.0 { -s } else { s }),
            (None, Some(out)) => (out - l * out.dot(l)).normalized(),
            (Some(s), None) => Some(if centre.is_some_and(|c| (foot - c).dot(s) < 0.0) { -s } else { s }),
            (None, None) => None,
        };
        // Without the kernel's plane the end takes no angle: its arrow is not drawn and the
        // strength arrow stands along the leaving direction.
        let angle_ok = angle_allowed(end);
        let Some(o) = side.or_else(|| (!angle_ok).then(|| l.any_perp().normalized()).flatten()) else { continue };
        let (angle, strength) = leave_of(&d.extra, e);
        let angle = if angle_ok { angle } else { 0.0 };
        let turn = angle.to_radians();
        let dir = l * turn.cos() + o * turn.sin();
        let across = o * turn.cos() - l * turn.sin();
        let base = px * ARROW_PX;
        let shown_len = (base * strength).max(px * ARROW_MIN_PX);
        let (Some(st), Some(at)) = (proj.to_screen(foot + dir * shown_len), proj.to_screen(foot + across * (base * ANGLE_ARROW))) else { continue };
        crate::scenario::publish_handle(&format!("loft.strength.{e}"), st);
        if angle_ok {
            crate::scenario::publish_handle(&format!("loft.angle.{e}"), at);
        }
        // Strength: dragged along its own line.
        let srect = egui::Rect::from_center_size(st, vec2(GRIP + 4.0, GRIP + 4.0));
        d.loft_shape.grips.push(srect);
        let sr = ui.interact(srect, egui::Id::unique(("sc_loft_strength", e)), egui::Sense::click_and_drag());
        let s_dragging = sr.dragged_by(egui::PointerButton::Primary);
        let sr = if s_dragging { sr } else { sr.backing_on_hover_text(tr!("ui.loft_strength_tip")) };
        if Menu::context_items(&sr, &[reset_item(strength != 1.0)]).is_some() {
            let before = d.extra.clone();
            set_leave(&mut d.extra, e, angle, 1.0);
            crate::dialog_drag_undo::record(d, before);
        }
        if sr.drag_started_by(egui::PointerButton::Primary)
            && let Some(p) = sr.interact_pointer_pos()
        {
            let grab = crate::canvas::along(proj, p, foot, dir).map_or(0.0, |v| v - base * strength);
            d.loft_shape.drag = Some(Drag::Strength { end: e, grab: if grab.is_finite() { grab } else { 0.0 } });
        }
        let mut strength_now = strength;
        if s_dragging
            && let Some(Drag::Strength { end: de, grab }) = d.loft_shape.drag.clone()
            && de == e
        {
            *held = true;
            crate::tool_modifiers::set_manipulator_dragging(true);
            if let Some(p) = sr.interact_pointer_pos()
                && let Some(v) = crate::canvas::along(proj, p, foot, dir)
                && base > 0.0
            {
                let raw = (v - grab) / base;
                let step = if crate::tool_modifiers::manipulator_free() { 0.01 } else { 0.1 };
                let s = ((raw / step).round() * step).clamp(STRENGTH.0, STRENGTH.1);
                let s = (s * 100.0).round() / 100.0;
                if s.is_finite() && s != strength {
                    set_leave(&mut d.extra, e, angle, s);
                    strength_now = s;
                }
            }
        }
        // Angle: turned about the section's tangent at the foot, in the plane of the two arrows.
        let mut angle_now = angle;
        let mut a_hot = false;
        if angle_ok {
            let arect = egui::Rect::from_center_size(at, vec2(GRIP + 4.0, GRIP + 4.0));
            d.loft_shape.grips.push(arect);
            let ar = ui.interact(arect, egui::Id::unique(("sc_loft_angle", e)), egui::Sense::click_and_drag());
            let a_dragging = ar.dragged_by(egui::PointerButton::Primary);
            let ar = if a_dragging { ar } else { ar.backing_on_hover_text(tr!("ui.loft_angle_tip")) };
            if Menu::context_items(&ar, &[reset_item(angle != 0.0)]).is_some() {
                let before = d.extra.clone();
                set_leave(&mut d.extra, e, 0.0, strength_now);
                crate::dialog_drag_undo::record(d, before);
            }
            let pointer_angle = |p: Pos2| -> Option<f64> {
                let m = l.cross(o);
                let (origin, ray) = proj.ray(p);
                let den = ray.dot(m);
                // Edge-on, a plane through the pointer magnifies its smallest move.
                if den.abs() <= 0.05 {
                    return None;
                }
                let q = origin + ray * ((foot - origin).dot(m) / den) - foot;
                Some((-q.dot(l)).atan2(q.dot(o)).to_degrees())
            };
            if ar.drag_started_by(egui::PointerButton::Primary)
                && let Some(p) = ar.interact_pointer_pos()
            {
                let grab = pointer_angle(p).map_or(0.0, |a| a - angle);
                d.loft_shape.drag = Some(Drag::Angle { end: e, grab });
            }
            if a_dragging
                && let Some(Drag::Angle { end: de, grab }) = d.loft_shape.drag.clone()
                && de == e
            {
                *held = true;
                crate::tool_modifiers::set_manipulator_dragging(true);
                if let Some(p) = ar.interact_pointer_pos()
                    && let Some(raw) = pointer_angle(p)
                {
                    // Within half a turn of where it is, then snapped (5°) unless free.
                    let a = (raw - grab - angle + 180.0).rem_euclid(360.0) - 180.0 + angle;
                    let a = if crate::tool_modifiers::manipulator_free() { (a * 10.0).round() / 10.0 } else { (a / 5.0).round() * 5.0 };
                    let a = a.clamp(-ANGLE, ANGLE);
                    let a = if a.abs() < 0.05 { 0.0 } else { a };
                    if a.is_finite() && a != angle {
                        set_leave(&mut d.extra, e, a, strength_now);
                        angle_now = a;
                    }
                }
            }
            a_hot = ar.hovered() || a_dragging;
        }
        // Drawn as they are after this frame's drag.
        let turn = angle_now.to_radians();
        let dir = l * turn.cos() + o * turn.sin();
        let across = o * turn.cos() - l * turn.sin();
        let shown_len = (base * strength_now).max(px * ARROW_MIN_PX);
        let (Some(st), Some(at)) = (proj.to_screen(foot + dir * shown_len), proj.to_screen(foot + across * (base * ANGLE_ARROW))) else { continue };
        let s_hot = sr.hovered() || s_dragging;
        let ink = |hot: bool, rest: Color32, lit: Color32| if hot { lit } else { rest };
        if angle_ok {
            crate::canvas::arrow_wide(painter, fs, at, ink(a_hot, angle_ink, angle_hot), if a_hot { 2.5 } else { 2.0 });
        }
        crate::canvas::arrow_wide(painter, fs, st, ink(s_hot, strength_ink, strength_hot), if s_hot { 2.5 } else { 2.0 });
        painter.circle(fs, 3.5, t.overlay, Stroke::new(1.5, strength_ink));
        if s_hot || a_hot {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        if s_hot {
            readout(painter, st, tr!("ui.loft_strength_readout", value = &format!("{strength_now:.2}")));
        } else if a_hot {
            readout(painter, at, tr!("ui.loft_angle_readout", value = &format!("{angle_now:.0}")));
        }
    }
}
