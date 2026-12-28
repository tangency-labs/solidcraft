//! Loft and Surface Loft shape handles (#16528). While either dialog is open with two or more
//! sections, every connector the loft shows gets a dot on each section, joined by a line from
//! section to section. A dot drags along its section's outline and stores that connector where
//! it is dropped. Add Connector in an outline's right-click menu adds one there, and Reset in a
//! stored connector's right-click menu removes it. The first and the last section get two arrows on the
//! section curve: one for how strongly the loft leaves the section (its length) and one that
//! turns the direction it leaves in about the section's tangent (the end's angle).
//!
//! The engine says where everything is ([`solidcraft_engine::Session::loft_handles`]): the
//! outlines with their lengths, each dot's place along its outline, and the directions the arrows
//! stand in; the kernel turns the pointer into the angle arrow's angle. This module only finds the
//! pointer on those polylines on screen and writes the dialog's `connectors` and `leave`, which go
//! to the command as they are.
//!
//! A handle dropped where the loft is refused (its walls may fold, or it turns into a section's
//! plane) goes back to where its drag began once the preview says so, and the dialog says why.

use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::dialogs::{Dialog, Kind};
use crate::tool_form::{Accessory, Field};
use crate::ui_kit::BackingTooltipExt as _;
use crate::ui_kit::{Item, Menu};
use crate::viewport::Proj;
use egui::{Color32, Pos2, Stroke, vec2};
use serde_json::{Map, Value, json};
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::doc::{FeatureKind, LoftConnector, LoftConnectorPoint, LoftEndLeave, LoftHandleAt, LoftHandleSection, LoftHandles};
use solidcraft_engine::geom::prelude::*;
use solidcraft_kernel::api::Vec3;
use solidcraft_math::det::DetMath;
use solidcraft_theme::Tokens;
use std::sync::Arc;

/// The dialog parameter that holds the stored connectors, each a list of points
/// `{curve, at}`, one a section in section order.
const CONNECTORS: &str = "connectors";
/// The dialog parameter that holds the first and the last section's `{angle, strength}` (or null).
const LEAVE: &str = "leave";
/// The dialog parameter that has the ends' angles held along the whole end. The dialog holds it
/// only once it is ticked for a loft saved without it ([`legacy_angle`]): without it the command
/// keeps what the loft has.
const ALONG_END: &str = "angle_along_end";
/// Each end's crown, which an edited Surface Loft keeps and its dialog does not show.
const CROWN: &str = "crown";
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
    /// Why the last Add Connector stored nothing (the engine's reason), until the next one.
    notice: Option<String>,
    /// The handles shown answer the current parameters (the last query did not fail).
    fresh: bool,
    /// Why the engine gives no handles for the current parameters, in its words.
    refused: Option<String>,
    /// The loft builds and the engine refused its handles: none are drawn, and the dialog says why.
    bare: bool,
    /// Which arrows showed in the last frame (`[end][0 angle, 1 strength]`): their rows show with
    /// them.
    ends_shown: [[bool; 2]; 2],
    /// Each end's typed angle and strength (`[end][0 angle, 1 strength]`), with the value each
    /// text was last written for: the text follows the value while it is not what was typed.
    typed: [[(String, Option<f64>); 2]; 2],
    /// What the drag in progress goes back to where the loft is refused at its drop: the
    /// connectors and end leaves when it began (or when the drop before it began, while that
    /// one was not answered), and how many drags that takes back.
    before_drag: Option<(Kept, usize)>,
    /// The last drop, until the preview answers for it.
    dropped: Option<Dropped>,
}

/// The dialog's stored connectors and end leaves, each `None` when it has none.
type Kept = [Option<Value>; 2];

/// A drop the preview has not answered for yet: what goes back where the loft is refused, the
/// loft parameters it was dropped at, and how many drags led there (each an Undo step).
#[derive(Clone, Debug)]
struct Dropped {
    before: Kept,
    params: Value,
    drags: usize,
}

/// The question the handles answer: the loft command and its parameters, read against the
/// design's revision, active component and open sketch.
#[derive(Clone, Debug, PartialEq)]
struct Asked {
    command: String,
    params: Value,
    /// The loft being edited, if one is.
    edited: Option<String>,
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
}

/// A section's outline as points with the length along it at each, as the engine measures it.
#[derive(Debug)]
struct Outline {
    at: Vec<Vec3>,
    lengths: Vec<f64>,
    closed: bool,
}

impl Outline {
    fn new(section: &LoftHandleSection) -> Outline {
        let at = section.outline.iter().map(|p| Vec3::from(p.at)).collect();
        Outline { at, lengths: section.lengths.clone(), closed: section.closed }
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
}

impl Shown {
    fn new(handles: LoftHandles) -> Shown {
        let outlines: Vec<Outline> = handles.sections.iter().map(Outline::new).collect();
        let places: Vec<Vec<f64>> = handles.connectors.iter().map(|c| c.places.clone()).collect();
        Shown { handles, outlines, places }
    }

    /// The sketch curve and the fraction of its parameter at place `s` of section `k`, as a
    /// connector point stores it: between the labels of the step it lies on. A step lies on the
    /// curve of the point it starts at (an outline point names the curve that follows it); its
    /// end on that curve is the next point's `before` where that point starts another curve or
    /// the curve's seam, else the next point's own label.
    fn on_curve(&self, k: usize, s: f64) -> Option<(String, f64)> {
        let (i, t) = self.outlines.get(k)?.segment(s)?;
        let points = &self.handles.sections.get(k)?.outline;
        let (a, b) = (points.get(i)?, points.get(i + 1)?);
        let curve = a.curve.as_ref()?;
        let end = match &b.before {
            Some(end) if &end.curve == curve => end.fraction,
            _ if b.curve.as_ref() == Some(curve) => b.fraction,
            // The step's end has no label on its curve: only its start is known.
            _ => a.fraction,
        };
        let fraction = a.fraction + (end - a.fraction) * t;
        fraction.is_finite().then(|| (curve.clone(), fraction.clamp(0.0, 1.0)))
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

/// Put the dialog's stored connectors and end leaves into the command's parameters `p` for a
/// loft of `sections` sections: connectors that do not have one point a section are not sent
/// (an empty list, so an edit does not keep the feature's either). Nothing is put in when the
/// dialog has neither. (A value the engine refuses at an end is cleared by the canvas, which
/// reads the refusal from the handles.)
pub(crate) fn shape_params(extra: &Map<String, Value>, sections: usize, p: &mut Value) {
    let Value::Object(m) = p else { return };
    if extra.contains_key(CONNECTORS) {
        m.insert(CONNECTORS.into(), Value::Array(connector_list(extra, sections)));
    }
    if let Some(Value::Array(list)) = extra.get(LEAVE) {
        m.insert(LEAVE.into(), json!([list.first().cloned().unwrap_or(Value::Null), list.get(1).cloned().unwrap_or(Value::Null)]));
    }
    if let Some(along) = extra.get(ALONG_END) {
        m.insert(ALONG_END.into(), along.clone());
    }
}

/// Whether `kind` is a loft saved before its end angles were held along the whole end, with an
/// angle at an end (behaviour decision 159): its dialog offers to hold it so.
pub(crate) fn legacy_angle(kind: &FeatureKind) -> bool {
    match kind {
        FeatureKind::Loft { leave, angle_along_end: false, .. } | FeatureKind::SurfaceLoft { leave, angle_along_end: false, .. } => {
            LoftEndLeave::any_angle(leave)
        }
        _ => false,
    }
}

/// The command's parameters `p` for a loft along a centerline, which takes no connectors or end
/// leaves: where the dialog holds some, none are sent in so many words, since an edit that names
/// none keeps the feature's stored ones. The dialog still holds them, for when the type is set
/// back.
pub(crate) fn no_shape_params(extra: &Map<String, Value>, p: &mut Value) {
    let Value::Object(m) = p else { return };
    if extra.contains_key(CONNECTORS) {
        m.insert(CONNECTORS.into(), json!([]));
    }
    if extra.contains_key(LEAVE) {
        m.insert(LEAVE.into(), json!([null, null]));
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

/// What is set for each end of a loft, `[first, last]`, after its sections are put in the order `order` names: it
/// stays with its section while that is still an end, and an end whose section wasn't one before has `none`.
pub(crate) fn ends_reordered<T: Clone>(ends: [T; 2], order: &[usize], none: &T) -> [T; 2] {
    let [first, last] = ends;
    let end_of = |old: Option<&usize>| match old {
        Some(0) => first.clone(),
        Some(k) if k + 1 == order.len() => last.clone(),
        _ => none.clone(),
    };
    [end_of(order.first()), end_of(order.last())]
}

/// The dialog's sections put in the order `order` names (new section k is old section
/// `order[k]`, #34781): each stored connector's points go with their sections, and an end's
/// leave and crown as [`ends_reordered`] says.
pub(crate) fn reordered(extra: &mut Map<String, Value>, order: &[usize]) {
    let n = order.len();
    if let Some(Value::Array(list)) = extra.get_mut(CONNECTORS) {
        for connector in list.iter_mut() {
            if let Value::Array(points) = connector
                && points.len() == n
            {
                let moved: Vec<Value> = order.iter().filter_map(|&k| points.get(k).cloned()).collect();
                if moved.len() == n {
                    *points = moved;
                }
            }
        }
    }
    for (key, none) in [(LEAVE, Value::Null), (CROWN, json!(0.0))] {
        if let Some(Value::Array(list)) = extra.get(key) {
            let end = |k: usize| list.get(k).cloned().unwrap_or_else(|| none.clone());
            let ends = ends_reordered([end(0), end(1)], order, &none);
            extra.insert(key.into(), json!(ends));
        }
    }
}

/// Drop the dialog's stored connectors, end leaves and crowns: its sections changed so that they no
/// longer have a section each. They stay as none, not left out: an edit that names none keeps the
/// feature's own, which the changed sections are then refused for.
pub(crate) fn forget(extra: &mut Map<String, Value>) {
    for (key, none) in [(CONNECTORS, json!([])), (LEAVE, json!([null, null])), (CROWN, json!([0.0, 0.0]))] {
        if let Some(held) = extra.get_mut(key) {
            *held = none;
        }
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
    // (how far the click is from where the pointer found the outline: a segment of one point)
    let Some((_, k, place)) = d.loft_shape.near.filter(|(p, ..)| crate::canvas::to_segment(at, *p, *p) <= OUTLINE_REACH) else { return false };
    d.loft_shape.menu_at = Some((k, place));
    crate::context_menu::open_for(app, at, crate::context_menu::Target::LoftOutline);
    true
}

/// The outline's menu: Add Connector where it was right-clicked, available while the place is on
/// a sketch curve and the loft takes more connectors (whether one fits there, the engine says).
pub(crate) fn menu_items(app: &SolveApp) -> Vec<Item> {
    let can = app.dialog.as_ref().is_some_and(|d| menu_point(d).is_some());
    vec![crate::context_menu::act("ui.loftAddConnector", tr!("ui.loft_add_connector"), "").on(can)]
}

/// Whether the outline's menu still belongs to an open loft dialog.
pub(crate) fn menu_valid(app: &SolveApp) -> bool {
    app.dialog.as_ref().is_some_and(|d| applies(d) && d.loft_shape.menu_at.is_some())
}

/// The point Add Connector asks the engine about: the right-clicked place as a point of its
/// section's sketch curve.
fn menu_point(d: &Dialog) -> Option<LoftHandleAt> {
    let (k, place) = d.loft_shape.menu_at?;
    let shown = d.loft_shape.shown.as_ref()?;
    if connector_list(&d.extra, shown.outlines.len()).len() >= MAX_CONNECTORS {
        return None;
    }
    let (curve, fraction) = shown.on_curve(k, place)?;
    Some(LoftHandleAt { section: k, curve, fraction })
}

/// Add Connector from the outline's menu: the engine proposes a connector through the
/// right-clicked point, with its point on every section in order with the others, and the dialog
/// stores it (Undo takes it back). Where none fits, the engine's reason shows in the dialog.
pub(crate) fn add_from_menu(app: &mut SolveApp) {
    let Some(d) = app.dialog.as_ref().filter(|d| applies(d)) else { return };
    let (Some(at), Some(asked)) = (menu_point(d), d.loft_shape.asked.clone()) else { return };
    let reply = app.session.loft_handles_editing(asked.edited.as_deref(), &asked.command, &asked.params, Some(&at));
    let Some(d) = app.dialog.as_mut() else { return };
    d.loft_shape.menu_at = None;
    let count = d.loft_shape.shown.as_ref().map_or(0, |s| s.outlines.len());
    let proposed = match reply {
        Ok(handles) => match handles.proposed {
            Some(c) => Ok(c),
            None => Err(handles.problems.last().cloned().unwrap_or_else(|| tr!("ui.loft_connector_not_placed").to_string())),
        },
        Err(e) => Err(e.to_string()),
    };
    let points: Result<Vec<Value>, String> = proposed.and_then(|c| {
        c.points
            .iter()
            .map(|p| p.curve.as_ref().map(|id| json!({"curve": id, "at": p.fraction.clamp(0.0, 1.0)})))
            .collect::<Option<Vec<Value>>>()
            .filter(|points| points.len() == count)
            .ok_or_else(|| tr!("ui.loft_connector_not_placed").to_string())
    });
    match points {
        Ok(points) => {
            d.loft_shape.notice = None;
            let before = d.extra.clone();
            let mut list = connector_list(&d.extra, count);
            list.push(Value::Array(points));
            d.extra.insert(CONNECTORS.into(), Value::Array(list));
            crate::dialog_drag_undo::record(d, before);
        }
        Err(why) => d.loft_shape.notice = Some(why),
    }
}

/// The first and the last section's Angle and Strength rows, while their arrows show: typed
/// values move the arrows, dragged arrows rewrite the text. True when Enter was pressed in one.
pub(crate) fn rows(app: &SolveApp, host: &mut impl ToolBody, d: &mut Dialog) -> bool {
    let doc = &app.session.doc;
    let mut enter = false;
    notes(host, d);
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
            let mut focused = false;
            enter |= host.show([Field::accessory(
                label,
                Accessory::ValidatedExpression { label, value: &mut text, placeholder: hint, warning: warning.as_deref(), focused: &mut focused },
            )]);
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
    hold_angle_row(host, d);
    enter
}

/// Hold the angle along the whole end, on a loft saved while an end's angle was held at its
/// section's control points only, as long as an end has an angle. Ticked, the loft saves
/// `angle_along_end` and its shape changes; unticked, it keeps the shape it was saved with.
fn hold_angle_row(host: &mut impl ToolBody, d: &mut Dialog) {
    let angled = d.loft_shape.ends_shown.iter().enumerate().any(|(end, [angle_shown, _])| *angle_shown && leave_of(&d.extra, end).0 != 0.0);
    if !d.legacy_loft_angle || !angled {
        return;
    }
    let before = d.extra.get(ALONG_END).and_then(Value::as_bool).unwrap_or(false);
    let mut hold = before;
    host.show([Field::toggle("loft_hold_angle", "ui.loft_hold_angle", &mut hold).with_help(tr!("ui.loft_hold_angle_tip"))]);
    if hold && !before {
        d.extra.insert(ALONG_END.into(), json!(true));
    } else if before && !hold {
        d.extra.remove(ALONG_END);
    }
}

/// What the dialog says about its connectors: that the stored ones do not fit the sections now
/// picked and are not used (Undo of the pick brings them back), and why the engine left any out.
/// Stored connectors the engine left out (a curve their section no longer has) have no dot to
/// reset, so a button removes them (Undo brings them back). And why a loft that builds has no
/// handles at all.
fn notes(host: &mut impl ToolBody, d: &mut Dialog) {
    let sections = d.loft_shape.asked.as_ref().and_then(|a| a.params.get("sections")).and_then(Value::as_array).map(Vec::len);
    let stored = d.extra.get(CONNECTORS).and_then(Value::as_array).is_some_and(|l| !l.is_empty());
    if let Some(n) = sections
        && stored
        && connector_list(&d.extra, n).is_empty()
    {
        host.show([Field::warning("unused_connectors", tr!("ui.loft_connectors_unused"))]);
    }
    for (i, problem) in d.loft_shape.shown.iter().flat_map(|s| &s.handles.problems).enumerate() {
        host.show([Field::warning(&format!("connector_problem_{i}"), problem)]);
    }
    if let Some(why) = &d.loft_shape.notice {
        host.show([Field::warning("loft_notice", why)]);
    }
    // Only once there are two sections, and only for a loft that builds: one that does not shows
    // its own reason. A loft to a point never has handles, so none are missing there.
    let to_point = d.loft_shape.asked.as_ref().is_some_and(Asked::to_point);
    if let Some(why) = d.loft_shape.refused.as_ref().filter(|_| d.loft_shape.bare)
        && sections.is_some_and(|n| n >= 2)
        && !to_point
    {
        host.show([Field::warning("loft_no_handles", &tr!("ui.loft_no_handles", reason = why))]);
    }
    let (count, lost) = unplaced(d);
    if !lost.is_empty() {
        let mut remove = false;
        host.show([Field::action("remove_lost_connectors", tr!("ui.loft_remove_lost_connectors"), true, &mut remove)
            .target("dialog:loft_remove_lost_connectors")]);
        if remove {
            let before = d.extra.clone();
            let kept: Vec<Value> =
                connector_list(&d.extra, count).into_iter().enumerate().filter(|(i, _)| !lost.contains(i)).map(|(_, c)| c).collect();
            d.extra.insert(CONNECTORS.into(), Value::Array(kept));
            crate::dialog_drag_undo::record(d, before);
        }
    }
}

/// The places in the dialog's stored list (of connectors on `count` sections) of the stored
/// connectors the handles left out: each names a curve its section no longer has, and has no
/// dot. None while the handles shown answer older parameters.
fn unplaced(d: &Dialog) -> (usize, Vec<usize>) {
    let Some(shown) = d.loft_shape.shown.as_ref().filter(|_| d.loft_shape.fresh) else { return (0, Vec::new()) };
    let count = shown.outlines.len();
    let stored = connector_list(&d.extra, count).len();
    (count, (0..stored).filter(|i| !shown.handles.connectors.iter().any(|c| c.stored == Some(*i))).collect())
}

/// A value as its row shows it: an angle in degrees with its unit, a strength as a number, with
/// no trailing zeros.
fn shown_value(field: usize, v: f64) -> String {
    let number = format!("{v:.2}");
    let number = number.trim_end_matches('0').trim_end_matches('.');
    if field == 0 { format!("{number} deg") } else { number.to_string() }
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

impl Asked {
    /// Whether one of the loft's sections is a sketch point.
    fn to_point(&self) -> bool {
        self.params.get("sections").and_then(Value::as_array).is_some_and(|l| l.iter().any(|s| s.get("point").is_some_and(|p| !p.is_null())))
    }
}

/// The loft command and parameters the dialog would run now (the edited feature's, unwrapped).
fn loft_params(app: &SolveApp, d: &Dialog) -> Option<Asked> {
    let (cmd, p) = crate::dialogs::preview_commands(app, d).ok()?.into_iter().next()?;
    let edited = (cmd == "timeline.redefine").then(|| p.get("feature")).flatten().map(|f| f.as_str().map_or_else(|| f.to_string(), str::to_owned));
    let (cmd, p) = if cmd == "timeline.redefine" { (p.get("command")?.as_str()?.to_string(), p.get("params")?.clone()) } else { (cmd, p) };
    let s = &app.session;
    matches!(cmd.as_str(), "solid.loft" | "surface.loft").then_some(Asked {
        command: cmd,
        params: p,
        edited,
        revision: s.revision,
        component: s.active_component,
        sketch: s.active_sketch,
    })
}

/// The handles for `asked`: asked of the engine (on the window thread, a scratch copy of the
/// design) only when the parameters or the design changed and no handle is being dragged (a drag
/// moves its handle itself until it ends). A refusal keeps the last handles while the sections
/// are as many, and its reason, until the preview says that the loft builds without them (`built`):
/// then they go, and [`notes`] says why. They stay gone while newer parameters are refused too.
fn refresh(app: &SolveApp, d: &mut Dialog, asked: &Asked, built: bool) -> Option<Arc<Shown>> {
    let state = &mut d.loft_shape;
    if state.drag.is_none() && state.asked.as_ref() != Some(asked) {
        // What the last Add Connector could not do belongs to the dialog as it was.
        state.notice = None;
        state.refused = None;
        match app.session.loft_handles_editing(asked.edited.as_deref(), &asked.command, &asked.params, None) {
            Ok(handles) => {
                state.shown = Some(Arc::new(Shown::new(handles)));
                state.fresh = true;
            }
            Err(e) => {
                state.fresh = false;
                state.refused = Some(e.to_string());
                let count = asked.params.get("sections").and_then(Value::as_array).map_or(0, Vec::len);
                if state.shown.as_ref().is_some_and(|s| s.handles.sections.len() != count) {
                    state.shown = None;
                }
            }
        }
        state.asked = Some(asked.clone());
    }
    state.bare = built && state.refused.is_some() && state.drag.is_none();
    if state.bare {
        state.shown = None;
    }
    state.shown.clone()
}

/// The place along an outline (on screen as `screen`) nearest the pointer `p`, and how far the
/// pointer is from it in points.
fn nearest_on_screen(screen: &[Option<Pos2>], outline: &Outline, p: Pos2) -> Option<(f64, f32)> {
    let mut best: Option<(f64, f32)> = None;
    for i in 0..screen.len().saturating_sub(1) {
        let (Some(Some(a)), Some(Some(b))) = (screen.get(i), screen.get(i + 1)) else { continue };
        let (Some(l0), Some(l1)) = (outline.lengths.get(i), outline.lengths.get(i + 1)) else { continue };
        // The screen helpers the other handles find the pointer on a segment with.
        let t = crate::view_pick::seg_param(p, *a, *b);
        let dist = crate::canvas::to_segment(p, *a, *b);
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
    d.loft_shape.bare = false;
    d.loft_shape.ends_shown = [[false; 2]; 2];
    let Some(mut asked) = loft_params(app, d) else {
        d.loft_shape.drag = None;
        return;
    };
    // A loft along a centerline has no handles: the ones drawn for the loft before the type was
    // set to Centerline go, so none is left on the canvas that the loft would not take.
    if asked.params.get("centerline").is_some_and(|c| !c.is_null()) {
        d.loft_shape.drag = None;
        d.loft_shape.shown = None;
        d.loft_shape.asked = None;
        d.loft_shape.refused = None;
        return;
    }
    // A drop the loft is refused at goes back before the handles are asked again, so the reason
    // shows with the values put back.
    let refused = settle_drop(app, d, &asked);
    if refused.is_some() {
        let Some(again) = loft_params(app, d) else {
            d.loft_shape.drag = None;
            return;
        };
        asked = again;
    }
    // Other sections end a drag. The stored connectors stay in the dialog: the command gets
    // none while they do not fit the sections (the rows say so), and Undo of the pick that
    // changed them finds them as they were.
    let sections_now = asked.params.get("sections").cloned();
    if d.loft_shape.sections.is_some() && d.loft_shape.sections != sections_now {
        d.loft_shape.drag = None;
    }
    d.loft_shape.sections = sections_now;
    // The preview was brought up to these parameters just before the canvas draws, except while a
    // number is typed: its answer is then still the one for the parameters before.
    let built = matches!(app.preview.answer(), Some(Ok(()))) && crate::ui_kit::numeric_preview_ready(ui.ctx());
    let Some(shown) = refresh(app, d, &asked, built) else {
        d.loft_shape.drag = None;
        return;
    };
    if let Some(why) = refused {
        d.loft_shape.notice = Some(tr!("ui.loft_drop_refused", reason = &why).to_string());
    }
    if shown.outlines.len() < 2 {
        d.loft_shape.drag = None;
        return;
    }
    // Each end's angle and strength as the engine takes them: an arrow and its row show where it
    // refuses neither. A value it refuses (rails picked after a drag, a section changed to one
    // with holes) is cleared, as it no longer does anything; Undo of that pick brings it back.
    d.loft_shape.ends_shown = [0, 1].map(|e| {
        let end = shown.handles.ends.get(e);
        [end.is_some_and(|x| x.angle_refused.is_none()), end.is_some_and(|x| x.strength_refused.is_none())]
    });
    if d.loft_shape.fresh {
        for e in 0..2 {
            let [takes_angle, takes_strength] = d.loft_shape.ends_shown.get(e).copied().unwrap_or_default();
            let (angle, strength) = leave_of(&d.extra, e);
            let (a, s) = (if takes_angle { angle } else { 0.0 }, if takes_strength { strength } else { 1.0 });
            if (a, s) != (angle, strength) && d.loft_shape.drag.is_none() {
                set_leave(&mut d.extra, e, a, s);
            }
        }
    }
    let (was_dragging, before) = (d.loft_shape.drag.is_some(), kept(&d.extra));
    let mut held = false;
    connectors(ui, painter, proj, d, &shown, &mut held);
    arrows(ui, painter, proj, d, &shown, &mut held);
    if !held {
        d.loft_shape.drag = None;
    }
    match (was_dragging, d.loft_shape.drag.is_some()) {
        // A drag begins. Over a drop not answered yet, it goes back as far as that one would.
        (false, true) => {
            d.loft_shape.before_drag = Some(d.loft_shape.dropped.take().map_or((before, 0), |dropped| (dropped.before, dropped.drags)));
        }
        // A drop that changed something waits for the preview's answer.
        (true, false) => {
            if let Some((before, drags)) = d.loft_shape.before_drag.take()
                && before != kept(&d.extra)
                && let Some(now) = loft_params(app, d)
            {
                d.loft_shape.dropped = Some(Dropped { before, params: now.params, drags: drags + 1 });
            }
        }
        _ => {}
    }
}

/// The dialog's stored connectors and end leaves.
fn kept(extra: &Map<String, Value>) -> Kept {
    [extra.get(CONNECTORS).cloned(), extra.get(LEAVE).cloned()]
}

/// Put `kept` back as the dialog's stored connectors and end leaves.
fn put_back(extra: &mut Map<String, Value>, kept: Kept) {
    for (key, value) in [CONNECTORS, LEAVE].into_iter().zip(kept) {
        match value {
            Some(value) => extra.insert(key.into(), value),
            None => extra.remove(key),
        };
    }
}

/// The preview's answer to the last drop, once it has one for the parameters the drop left
/// (`asked`): where the loft is refused, the connectors and end leaves go back to where the drag
/// began, its Undo steps go, and the reason comes back. Other parameters since (a value typed,
/// a pick, Undo) or no preview forget the drop.
fn settle_drop(app: &SolveApp, d: &mut Dialog, asked: &Asked) -> Option<String> {
    let dropped = d.loft_shape.dropped.as_ref().filter(|_| d.loft_shape.drag.is_none())?;
    if dropped.params != asked.params || !d.preview_enabled {
        d.loft_shape.dropped = None;
        return None;
    }
    let why = app.preview.answer()?.err().map(str::to_string);
    let dropped = d.loft_shape.dropped.take()?;
    let why = why?;
    put_back(&mut d.extra, dropped.before);
    for _ in 0..dropped.drags {
        crate::dialog_drag_undo::taken_back(d);
    }
    Some(why)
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
            let r = crate::motion::handle(ui, rect, egui::Id::unique(("sc_loft_dot", c, k)), egui::Sense::click_and_drag());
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
            .map(
                |(j, p)| {
                    if j == k { Some(point.clone()) } else { p.curve.as_ref().map(|id| json!({"curve": id, "at": p.fraction.clamp(0.0, 1.0)})) }
                },
            )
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
fn arrows(ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj, d: &mut Dialog, shown: &Shown, held: &mut bool) {
    let t = Tokens::get();
    let [strength_ink, strength_hot] = [t.manipulator, t.accent];
    let [angle_ink, angle_hot] = crate::canvas::second_inks();
    let ends = &shown.handles.ends;
    for (e, end) in ends.iter().enumerate().take(2) {
        let [angle_ok, strength_ok] = d.loft_shape.ends_shown.get(e).copied().unwrap_or_default();
        if !angle_ok && !strength_ok {
            continue;
        }
        let foot = Vec3::from(end.foot.at);
        let Some(fs) = proj.to_screen(foot) else { continue };
        let Some(px) = crate::gizmo::mm_per_px(proj, foot) else { continue };
        // The directions the engine stands the arrows in: the strength arrow along `direction` at
        // angle 0, turning towards `side`. An end that takes no angle has no angle arrow, and
        // its strength arrow stands along `direction`.
        let Some(l) = end.direction.map(Vec3::from) else { continue };
        let Some(o) = end.side.map(Vec3::from).or_else(|| (!angle_ok).then(Vec3::default)) else { continue };
        let (angle, strength) = leave_of(&d.extra, e);
        let angle = if angle_ok { angle } else { 0.0 };
        let turn = angle.to_radians();
        let dir = l * turn.det_cos() + o * turn.det_sin();
        let across = o * turn.det_cos() - l * turn.det_sin();
        let base = px * ARROW_PX;
        let shown_len = (base * strength).max(px * ARROW_MIN_PX);
        let (Some(st), Some(at)) = (proj.to_screen(foot + dir * shown_len), proj.to_screen(foot + across * (base * ANGLE_ARROW))) else { continue };
        if strength_ok {
            crate::scenario::publish_handle(&format!("loft.strength.{e}"), st);
        }
        if angle_ok {
            crate::scenario::publish_handle(&format!("loft.angle.{e}"), at);
        }
        let mut strength_now = strength;
        let mut s_hot = false;
        if strength_ok {
            // Strength: dragged along its own line.
            let srect = egui::Rect::from_center_size(st, vec2(GRIP + 4.0, GRIP + 4.0));
            d.loft_shape.grips.push(srect);
            let sr = crate::motion::handle(ui, srect, egui::Id::unique(("sc_loft_strength", e)), egui::Sense::click_and_drag());
            let s_dragging = sr.dragged_by(egui::PointerButton::Primary);
            s_hot = sr.hovered() || s_dragging;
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
        }
        // Angle: turned about the section's tangent at the foot, in the plane of the two arrows.
        let mut angle_now = angle;
        let mut a_hot = false;
        if angle_ok {
            let arect = egui::Rect::from_center_size(at, vec2(GRIP + 4.0, GRIP + 4.0));
            d.loft_shape.grips.push(arect);
            let ar = crate::motion::handle(ui, arect, egui::Id::unique(("sc_loft_angle", e)), egui::Sense::click_and_drag());
            let a_dragging = ar.dragged_by(egui::PointerButton::Primary);
            let ar = if a_dragging { ar } else { ar.backing_on_hover_text(tr!("ui.loft_angle_tip")) };
            if Menu::context_items(&ar, &[reset_item(angle != 0.0)]).is_some() {
                let before = d.extra.clone();
                set_leave(&mut d.extra, e, 0.0, strength_now);
                crate::dialog_drag_undo::record(d, before);
            }
            // The angle the pointer turns the arrow to, in the plane of the two arrows (the kernel's
            // `loft_arrow_angle`).
            let pointer_angle = |p: Pos2| -> Option<f64> {
                let (origin, ray) = proj.ray(p);
                solidcraft_kernel::loft_arrow_angle(origin, ray, foot, l, o)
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
        let dir = l * turn.det_cos() + o * turn.det_sin();
        let across = o * turn.det_cos() - l * turn.det_sin();
        let shown_len = (base * strength_now).max(px * ARROW_MIN_PX);
        let (Some(st), Some(at)) = (proj.to_screen(foot + dir * shown_len), proj.to_screen(foot + across * (base * ANGLE_ARROW))) else { continue };
        let ink = |hot: bool, rest: Color32, lit: Color32| if hot { lit } else { rest };
        if angle_ok {
            crate::canvas::arrow_wide(painter, fs, at, ink(a_hot, angle_ink, angle_hot), if a_hot { 2.5 } else { 2.0 });
        }
        if strength_ok {
            crate::canvas::arrow_wide(painter, fs, st, ink(s_hot, strength_ink, strength_hot), if s_hot { 2.5 } else { 2.0 });
        }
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
