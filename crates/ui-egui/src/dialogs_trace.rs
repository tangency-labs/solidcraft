//! Motion Trace: the path a picked point of a component takes while a joint is driven between
//! two values or a motion study plays. The path is computed on a scratch copy (`motion.trace`),
//! off the window thread where there are threads, else in the frame, and drawn in the viewport; OK
//! keeps it as a 3D sketch spline (`motion.trace.keep`).

use crate::dialogs::tool_body::ToolBody;
use crate::tool_form::Field;
use cad_values::Vec3;
use egui::{Pos2, Stroke};
use serde_json::{Value, json};
use solidcraft_engine::doc::{IDENTITY, Mat, apply_point, mat_inverse, mat_mul};
use solidcraft_engine::{Sel, Session};
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use super::{Hover, body_of, capital, movable, num, pt, sel_items, snap_of};
use crate::selection::SelInput;
use crate::viewport::Proj;
use solidcraft_theme::Tokens;

/// How long until a frame looks again for a trace under way.
pub(super) const POLL: Duration = Duration::from_millis(30);

#[cfg(test)]
thread_local! {
    /// Traces started on this thread.
    pub(super) static STARTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A trace started: the key it is for and its answer once in. Dropped (the dialog closed), it
/// stops at its next sample.
#[derive(Debug)]
pub(super) struct Tracing {
    key: String,
    answer: Arc<OnceLock<Result<Value, String>>>,
    pub(super) stop: solidcraft_engine::kernel::Stop,
}

impl Drop for Tracing {
    fn drop(&mut self) {
        self.stop.stop();
    }
}

#[derive(Clone, Debug)]
pub struct TraceForm {
    /// Traced as a motion study plays (else as a joint is driven from `from` to `to`).
    pub by_study: bool,
    /// Indices into the design's joints and motion studies.
    pub joint: usize,
    pub index: usize,
    pub from: String,
    pub to: String,
    /// Keep a separate range draft for each joint and degree of freedom.
    ranges: BTreeMap<(u64, usize), (String, String)>,
    pub study: usize,
    /// Empty: the command's default.
    pub samples: String,
    pub hover: Hover,
    /// The trace shown: what it was computed for, and `motion.trace`'s answer (or why none).
    pub shown: Option<(String, Result<Value, String>)>,
    /// The last trace started: it replaces `shown` once it is in.
    pub(super) tracing: Option<Arc<Tracing>>,
    /// The picked part's frame as shown and the inverse of its placement: the traced path (where
    /// the parts are placed) is drawn moved with the part, through the picked point.
    pub view: Option<(Mat, Mat)>,
    /// The view revision and the trace `view` was read for.
    viewed: Option<(u64, String)>,
}

impl TraceForm {
    pub(crate) fn length_fields(&mut self, doc: &solidcraft_engine::doc::Document) -> Vec<&mut String> {
        let mut fields = Vec::new();
        if doc.assembly.joints.get(self.joint).is_some_and(|j| !j.kind.is_angle(self.index)) {
            fields.extend([&mut self.from, &mut self.to]);
        }
        for ((id, index), (from, to)) in &mut self.ranges {
            if doc.assembly.joints.iter().find(|j| j.id == *id).is_some_and(|j| !j.kind.is_angle(*index)) {
                fields.extend([from, to]);
            }
        }
        fields
    }
}
/// The dialog on a joint (an index into the design's joints), from its value now over a turn.
pub fn form(s: &Session, joint: usize) -> TraceForm {
    let (from, to) = range(s, joint, 0);
    TraceForm {
        by_study: false,
        joint,
        index: 0,
        from,
        to,
        ranges: BTreeMap::new(),
        study: 0,
        samples: String::new(),
        hover: None,
        shown: None,
        tracing: None,
        view: None,
        viewed: None,
    }
}

/// From a joint's value now over a turn (an angle) or 20 mm (a distance).
fn range(s: &Session, joint: usize, index: usize) -> (String, String) {
    let Some(j) = s.doc.assembly.joints.get(joint) else { return Default::default() };
    let v = j.values.get(index).copied().unwrap_or(0.0);
    if j.kind.is_angle(index) {
        (num(v.to_degrees(), "deg"), num(v.to_degrees() + 360.0, "deg"))
    } else {
        (crate::length_input::model(&s.doc, v), crate::length_input::model(&s.doc, v + 20.0))
    }
}

/// The occurrence path placing the picked body or sketch point: the instance clicked, also when
/// its component (or a sub-assembly holding it) is placed more than once (empty: the root design).
/// `None` for a sketch point of the root design, which no joint moves.
fn path(s: &Session, sel: &Sel) -> Option<Vec<u64>> {
    match sel {
        Sel::PlacedSketchPoint { path, .. } => return Some(path.clone()),
        Sel::SketchPoint { id } => {
            let sketch = id.split_once(':')?.0.parse().ok()?;
            let component = s.doc.feature(sketch)?.component;
            return (component != 0).then(|| s.feature_path(component));
        }
        _ => {}
    }
    let body = body_of(sel)?;
    s.doc.body_frames(&s.model.state()).into_iter().find(|(name, ..)| name == body).map(|(_, _, path, _)| path)
}

/// The pick: its occurrence path, the point where the part shows, and the part's frame as shown
/// and as placed (they differ under an exploded view or a move not captured yet).
pub(super) fn placement(s: &Session, inputs: &[SelInput]) -> Option<(Vec<u64>, Vec3, Mat, Mat)> {
    let pick = sel_items(inputs, 0).first()?;
    let (snap, path) = (snap_of(s, pick)?, path(s, pick)?);
    // A previewed motion study shows the parts of a flexible subassembly occurrence in poses that
    // are not the design's own: there the part's frame as shown and as placed differ by the pose
    // too, and the documents say both.
    if s.pending_poses.is_some() {
        let (_, shown) = s.placed_document().path_placement(&path)?;
        let (_, placed) = s.doc.path_placement(&path)?;
        return Some((path, snap.at, shown, placed));
    }
    let world = |shown: bool| {
        path.iter().try_fold(IDENTITY, |m, id| {
            let o = s.doc.occurrences.iter().find(|o| o.id == *id)?;
            Some(mat_mul(&m, s.pending_moves.get(id).filter(|_| shown).unwrap_or(&o.transform)))
        })
    };
    let (shown, placed) = (world(true)?, world(false)?);
    Some((path, snap.at, shown, placed))
}

/// The trace's parameters (OK's `motion.trace.keep` and the preview's `motion.trace`).
pub fn params(s: &Session, f: &TraceForm, inputs: &[SelInput]) -> Result<Value, String> {
    let mut p = picked_point(s, inputs)?;
    // Retain a geometric snap, rather than just its current world coordinates. Its parameters
    // are where the part is placed, as picked_point's are.
    if let Some(pick) = sel_items(inputs, 0).first()
        && let Some(snap) = snap_of(s, pick)
        && let Some(path) = path(s, pick)
    {
        let mut reference = snap.param;
        reference["occurrence"] = json!(path.last().copied().unwrap_or(0));
        p["point_ref"] = reference;
    }
    if f.by_study {
        p["study"] = json!(s.doc.assembly.studies.get(f.study).ok_or("no motion study yet")?.id);
    } else {
        let j = s.doc.assembly.joints.get(f.joint).ok_or("no joint that moves yet")?;
        p["joint"] = json!(j.id);
        p["index"] = json!(f.index);
        let kind = if j.kind.is_angle(f.index) { solidcraft_engine::doc::expr::Kind::Angle } else { solidcraft_engine::doc::expr::Kind::Length };
        p["from"] = json!(crate::length_input::expression(&s.doc, &f.from, kind));
        p["to"] = json!(crate::length_input::expression(&s.doc, &f.to, kind));
    }
    if !f.samples.trim().is_empty() {
        p["samples"] = json!(f.samples.trim().parse::<f64>().map_err(|_| "samples must be a number")?);
    }
    Ok(p)
}

/// The preview's `motion.trace` parameters: OK's, less `point_ref`, which only
/// `motion.trace.keep` reads.
pub(crate) fn preview_params(mut p: Value) -> Value {
    if let Some(o) = p.as_object_mut() {
        o.remove("point_ref");
    }
    p
}

/// The picked point as `motion.trace` and `motion.plot` take it: `{occurrence, point}`.
pub fn picked_point(s: &Session, inputs: &[SelInput]) -> Result<Value, String> {
    let (path, at, shown, placed) = placement(s, inputs).ok_or("select a point on a component")?;
    // The point starts where the part is placed, not where it may be shown.
    let at = mat_inverse(&shown).map(|m| apply_point(&placed, apply_point(&m, at))).ok_or("select a point on a component")?;
    let occurrence = if path.is_empty() { json!(0) } else { json!(path) };
    Ok(json!({"occurrence": occurrence, "point": pt(at)}))
}

/// Where and why the motion stopped short, ending the trace (`None`: it went all the way).
pub(crate) fn stop_text(v: &Value) -> Option<String> {
    let at = v["stopped_at"].as_u64()?.to_string();
    // The values come from the engine: a missing key is an empty name, never a panic.
    let name = |m: &serde_json::Map<String, Value>, key: &str| m.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
    if let Some(l) = v["stopped_by_loop"].as_object() {
        return Some(tr!("trace.stopped_by_loop", sample = &at, joint = &name(l, "joint")));
    }
    let c = v["stopped_by_contact"].as_object()?;
    Some(tr!("trace.stopped_by_contact", sample = &at, a = &name(c, "a"), b = &name(c, "b")))
}

/// `cmd` with `p` on a copy of the session.
fn trace_now(mut scratch: Session, cmd: &str, p: &Value) -> Result<Value, String> {
    scratch.execute(cmd, p).map_err(|e| e.to_string())
}

/// Start `cmd` with `p`, off the window thread where the app computes there, else at once.
fn start(app: &crate::SolveApp, cmd: &'static str, p: &Value, key: &str) -> Tracing {
    #[cfg(test)]
    STARTED.with(|n| n.set(n.get() + 1));
    let tracing = Tracing { key: key.to_string(), answer: Default::default(), stop: Default::default() };
    #[cfg(not(target_arch = "wasm32"))]
    if app.apply_off_thread.is_some() {
        let (scratch, p, answer) = (app.session.scratch_until(tracing.stop.clone()), p.clone(), tracing.answer.clone());
        #[cfg(test)]
        let gate = app.apply_gate.clone();
        let spawned = solidcraft_engine::kernel::kernel_thread("motion trace").spawn(move || {
            let trace = || {
                // Tests hold the trace until let go (`apply_gate`).
                #[cfg(test)]
                if let Some(gate) = gate {
                    let _ = gate.lock().unwrap().recv();
                }
                trace_now(scratch, cmd, &p)
            };
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(trace));
            let _ = answer.set(r.unwrap_or_else(|_| Err("the motion trace failed".into())));
        });
        if spawned.is_ok() {
            return tracing;
        }
    }
    let _ = tracing.answer.set(trace_now(app.session.scratch(), cmd, p));
    tracing
}

/// What a dialog shows of a motion run on a copy: the answer with the key it is for, and the last
/// run started.
pub(super) type Run<'a> = (&'a mut Option<(String, Result<Value, String>)>, &'a mut Option<Arc<Tracing>>);

/// Show `cmd`'s answer to `p` (the one `key` names) once it is in. One runs at a time: one no
/// longer wanted is stopped, and the last one wanted starts when it has ended.
pub(super) fn update(app: &crate::SolveApp, (shown, tracing): Run<'_>, cmd: &'static str, p: Result<Value, String>, key: &str) {
    if let Some(t) = tracing.as_ref().filter(|t| t.key != key) {
        t.stop.stop();
    }
    if shown.as_ref().is_some_and(|(k, _)| k == key) {
        return;
    }
    let r = match p {
        Ok(p) => {
            tracing.take_if(|t| t.stop.is_stopped() && t.answer.get().is_some());
            let t = tracing.get_or_insert_with(|| Arc::new(start(app, cmd, &p, key)));
            let r = t.answer.get().filter(|_| !t.stop.is_stopped()).cloned();
            if r.is_none() {
                // Why the values before had no trace is not why there is none yet.
                shown.take_if(|(_, r)| r.is_err());
            }
            r
        }
        Err(e) => Some(Err(e)),
    };
    if let Some(r) = r {
        *shown = Some((key.to_string(), r));
    }
}

/// The rows of the motion the path is taken over; true when Enter was pressed in a value.
pub(super) fn motion_rows(s: &Session, host: &mut impl ToolBody, f: &mut TraceForm) -> bool {
    let mut enter = false;
    let studies: Vec<&str> = s.doc.assembly.studies.iter().map(|m| m.name.as_str()).collect();
    f.by_study &= !studies.is_empty();
    if !studies.is_empty() {
        let mut by = usize::from(f.by_study);
        host.show([Field::choice("trace_source", "Motion", &mut by, &["Joint", "Motion Study"])]);
        f.by_study = by == 1;
    }
    if f.by_study {
        host.show([Field::choice("tr_study", "Study", &mut f.study, &studies)]);
    } else {
        let list = movable(s);
        if list.is_empty() {
            f.shown = None;
            if let Some(t) = &f.tracing {
                t.stop.stop();
            }
            host.show([Field::hint("trace_no_joint", solidcraft_ui_text::tr_label("no joint that moves yet"))]);
            return false;
        }
        let labels: Vec<&str> = list.iter().filter_map(|i| s.doc.assembly.joints.get(*i)).map(|j| j.name.as_str()).collect();
        let mut pos = list.iter().position(|i| *i == f.joint).unwrap_or(0);
        host.show([Field::choice("tr_joint", "Joint", &mut pos, &labels)]);
        let joint = list.get(pos).copied().unwrap_or(0);
        let dofs = s.doc.assembly.joints.get(joint).map(|j| j.kind.dofs()).unwrap_or(&[]);
        let mut index = if joint == f.joint { f.index.min(dofs.len().saturating_sub(1)) } else { 0 };
        if dofs.len() > 1 {
            let caps: Vec<_> = dofs.iter().map(|d| capital(d)).collect();
            let refs: Vec<_> = caps.iter().map(String::as_str).collect();
            host.show([Field::choice("tr_index", "  Of", &mut index, &refs)]);
        }
        if joint != f.joint || index != f.index {
            if let Some(old) = s.doc.assembly.joints.get(f.joint) {
                f.ranges.insert((old.id, f.index), (std::mem::take(&mut f.from), std::mem::take(&mut f.to)));
            }
            (f.joint, f.index) = (joint, index);
            (f.from, f.to) = s.doc.assembly.joints.get(joint).and_then(|j| f.ranges.remove(&(j.id, index))).unwrap_or_else(|| range(s, joint, index));
        }
        let role = s.doc.assembly.joints.get(joint).map_or(0, |j| j.id);
        enter |= host.show([
            Field::expr(&format!("trace_from_{role}_{index}"), "From", &mut f.from, ""),
            Field::expr(&format!("trace_to_{role}_{index}"), "To", &mut f.to, ""),
        ]);
    }
    let default = match s.doc.assembly.studies.get(f.study).filter(|_| f.by_study) {
        Some(m) => (u64::from(m.steps) + 1).clamp(2, 500),
        None => 100,
    };
    enter | host.show([Field::expr("samples", "Samples", &mut f.samples, &default.to_string())])
}

/// The dialog's rows; true when Enter was pressed in a value.
pub fn rows(app: &mut crate::SolveApp, host: &mut impl ToolBody, f: &mut TraceForm, inputs: &[SelInput]) -> bool {
    let enter = motion_rows(&app.session, host, f);
    let s = &app.session;
    if !f.by_study && movable(s).is_empty() {
        return enter;
    }
    // The preview, traced again when what it traces (or the design) changes.
    let p = params(s, f, inputs);
    // Not `revision`: selecting or hiding an item moves it too.
    let design = format!("{:?}:{}:", s.design_token(), s.model_revision());
    let key = format!("{design}{p:?}");
    // The design changed: the trace shown is not its.
    f.shown.take_if(|(k, _)| !k.starts_with(&design));
    update(app, (&mut f.shown, &mut f.tracing), "motion.trace", p.map(preview_params), &key);
    let viewed = Some((s.revision, key));
    if f.shown.as_ref().map(|(k, _)| k) != viewed.as_ref().map(|(_, k)| k) {
        host.request_frame_after(POLL);
    } else if f.viewed != viewed {
        // New, or the part may show elsewhere now: the viewport draws it in the next frame.
        f.view = placement(s, inputs).and_then(|(_, _, shown, placed)| Some((shown, mat_inverse(&placed)?)));
        f.viewed = viewed;
        host.request_repaint();
    }
    if let Some((_, r)) = &f.shown {
        match r {
            Ok(v) => {
                if let Some(why) = stop_text(v) {
                    host.show([Field::hint("trace_stop", &why)]);
                } else {
                    host.show([Field::hint("trace_result", &tr!("trace.points", count = &v["samples"].to_string()))]);
                }
            }
            Err(error) => {
                host.show([Field::error_status("trace_error", solidcraft_ui_text::tr_label(error))]);
            }
        }
    }
    enter
}

/// The traced path in the viewport, with a dot where it starts.
pub fn overlay(painter: &egui::Painter, proj: &Proj, f: &TraceForm) {
    let Some((_, Ok(v))) = &f.shown else { return };
    let at = |p: &Value| p.as_array().and_then(|a| Some(Vec3::new(a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?)));
    let shown = |p: Vec3| f.view.map_or(p, |(shown, inverse)| apply_point(&shown, apply_point(&inverse, p)));
    let pts: Vec<Pos2> = v["points"].as_array().into_iter().flatten().filter_map(at).map(shown).filter_map(|p| proj.to_screen(p)).collect();
    let t = Tokens::get();
    if let Some(first) = pts.first() {
        painter.circle_filled(*first, 3.5, t.preview_sketch);
    }
    painter.add(egui::Shape::line(pts, Stroke::new(2.0, t.preview_sketch)));
}

#[cfg(test)]
mod shared_status_baseline_tests {
    use super::*;

    #[test]
    fn stop_text_tolerates_missing_keys() {
        for v in [
            json!({"stopped_at":1,"stopped_by_contact":{}}),
            json!({"stopped_at":1,"stopped_by_contact":{"a":"A"}}),
            json!({"stopped_at":1,"stopped_by_loop":{}}),
        ] {
            assert!(stop_text(&v).is_some());
        }
    }

    #[test]
    fn stop_text_preserves_missing_values_and_loop_precedence() {
        for v in [json!({}), json!({"stopped_at":-1}), json!({"stopped_at":2}), json!({"stopped_at":2.5,"stopped_by_loop":{}})] {
            assert_eq!(stop_text(&v), None);
        }
        assert_eq!(
            stop_text(&json!({"stopped_at":3,"stopped_by_loop":{"joint":"Hinge"},"stopped_by_contact":{"a":"A","b":"B"}})),
            Some(tr!("trace.stopped_by_loop", sample = "3", joint = "Hinge"))
        );
        assert_eq!(
            stop_text(&json!({"stopped_at":4,"stopped_by_contact":{"a":"A","b":"B"}})),
            Some(tr!("trace.stopped_by_contact", sample = "4", a = "A", b = "B"))
        );
        assert_eq!(
            stop_text(&json!({"stopped_at":0,"stopped_by_contact":{"a":1,"b":null}})),
            Some(tr!("trace.stopped_by_contact", sample = "0", a = "", b = ""))
        );
    }
}
