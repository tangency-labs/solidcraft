//! Motion Study analysis rows: a chart over the study's timeline of a joint's value, or of a
//! picked point's travel, as value, velocity or acceleration (`motion.plot`), with a cursor at
//! the step shown; and the parts that collide as the study plays (`motion.interference`). Both
//! are worked out on a scratch copy, again only when what they are for changes.

use crate::dialogs_assembly::stop_text;
#[cfg(test)]
use crate::tool_form::motion_controls::value_at;
use cad_geom::det::DetMath;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Weak};

use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_engine::doc::joints::JointKind;

use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::selection::SelInput;
use crate::tool_form::{Control, Field};

/// Most samples the chart takes (each is a solve).
const SAMPLES: u64 = 201;
pub const QUANTITIES: [&str; 3] = ["Value", "Velocity", "Acceleration"];

/// What the chart shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Plotted {
    Nothing,
    /// A joint's value: (joint id, value index).
    Joint(u64, usize),
    /// The picked point: its distance from where it starts.
    Point,
}

#[derive(Clone, Debug, Default)]
pub struct Analysis {
    pub(super) simulation: super::simulation::Simulation,
    /// Index into `choices`.
    pub what: usize,
    /// Index into `QUANTITIES`.
    pub quantity: usize,
    /// Seconds the whole study takes (empty: rates per step).
    pub duration: String,
    /// Collisions among all components (0) or in the design's contact sets (1).
    pub among: usize,
    /// The joint last picked in the browser, which the chart then shows.
    followed: Option<u64>,
    /// The chart's `motion.plot` answer (or why none) and what it was for.
    plot: Option<(u64, Result<Value, String>)>,
    /// The same chart worked out beside the window, with the weld beads of the configurations the study puts on.
    own_plot: Option<OwnPlot>,
    /// The last collision check's answer and what it was for.
    collisions: Option<(u64, Result<Value, String>)>,
    /// The collision check under way, off the window thread.
    check: Option<Check>,
    /// The picked parts' occurrences ([`picked_occurrences`]).
    picked: Vec<Picked>,
}

/// A chart under way off the window thread, what it is for and what stops it.
#[derive(Clone, Debug)]
struct OwnPlot {
    key: u64,
    answer: crate::motion_study_job::Beside<Value>,
    progress: Arc<solidcraft_engine::doc::progress::Progress>,
}

impl OwnPlot {
    fn start(mut sc: Session, study: Value, params: Value, key: u64) -> Self {
        let progress = Arc::new(solidcraft_engine::doc::progress::Progress::default());
        let watched = progress.clone();
        let work = move || solidcraft_engine::doc::progress::watch(watched, || plot_now(&mut sc, &study, params));
        Self { key, answer: crate::motion_study_job::beside(work), progress }
    }
}

/// The chart `p` of the study `st`, on `sc`, a copy of the design.
fn plot_now(sc: &mut Session, st: &Value, mut p: Value) -> Result<Value, String> {
    p["study"] = super::scratch_study(sc, st)?;
    sc.execute("motion.plot", &p).map_err(|e| e.to_string())
}

/// A collision check under way, off the window thread: where it leaves its reply, what it was
/// for (the key of the study and the parts it checks), the design it is for (the reply of a
/// design changed since is dropped), and when it started.
#[derive(Clone, Debug)]
pub struct Check {
    reply: Arc<std::sync::Mutex<Option<Result<Value, String>>>>,
    key: u64,
    design: std::sync::Weak<solidcraft_engine::doc::Document>,
    started: f64,
}

/// What the chart can show: (label, what).
pub fn choices(s: &Session, point: bool) -> Vec<(String, Plotted)> {
    let mut out = vec![("None".to_string(), Plotted::Nothing)];
    for j in s.doc.assembly.joints.iter().filter(|j| j.kind != JointKind::Rigid && !j.suppressed) {
        let dofs = j.kind.dofs();
        for (i, d) in dofs.iter().enumerate() {
            out.push((if dofs.len() > 1 { format!("{} · {d}", j.name) } else { j.name.clone() }, Plotted::Joint(j.id, i)));
        }
    }
    if point {
        out.push(("Picked point".into(), Plotted::Point));
    }
    out
}

/// `motion.plot`'s parameters for `study` (the study command's parameters).
pub fn plot_params(s: &Session, what: Plotted, study: &Value, duration: &str, inputs: &[SelInput]) -> Result<Value, String> {
    let name = study.get("study").or_else(|| study.get("name")).cloned().unwrap_or(Value::Null);
    let steps = study["steps"].as_u64().unwrap_or(100);
    let mut p = json!({"study": name, "samples": steps.saturating_add(1).clamp(3, SAMPLES)});
    match what {
        Plotted::Nothing => return Err(String::new()),
        Plotted::Joint(id, _) => p["joints"] = json!([id]),
        Plotted::Point => {
            let picked = crate::dialogs_assembly::picked_point(s, inputs)?;
            p["joints"] = json!([]);
            p["occurrence"] = picked["occurrence"].clone();
            p["point"] = picked["point"].clone();
        }
    }
    let d = duration.trim();
    if !d.is_empty() {
        let seconds =
            crate::ui_kit::parse_number(d).filter(|x| (1e-3..=1e9).contains(x)).ok_or("the duration must be a number of seconds, 0.001 or more")?;
        p["duration"] = json!(seconds);
    }
    Ok(p)
}

fn nums(v: &Value) -> Vec<f64> {
    v.as_array().into_iter().flatten().map(|x| x.as_f64().unwrap_or(f64::NAN)).collect()
}

/// The chart's line from `motion.plot`'s answer: (study steps, values, unit).
pub fn line(v: &Value, what: Plotted, quantity: usize) -> Option<(Vec<f64>, Vec<f64>, String)> {
    let series = match what {
        Plotted::Nothing => return None,
        Plotted::Joint(_, i) => v["joints"].as_array()?.iter().find(|j| j["index"] == i)?,
        Plotted::Point => &v["point"],
    };
    let unit = series[["unit", "velocity_unit", "acceleration_unit"].get(quantity)?].as_str()?.to_string();
    let ys = match (what, quantity) {
        (Plotted::Point, 0) => {
            let at = |p: &Value| [0, 1, 2].map(|c| p[c].as_f64().unwrap_or(f64::NAN));
            let pts: Vec<[f64; 3]> = series["position"].as_array()?.iter().map(at).collect();
            let start = *pts.first()?;
            pts.iter().map(|p| p.iter().zip(&start).map(|(a, b)| (a - b).det_powi(2)).sum::<f64>().sqrt()).collect()
        }
        (Plotted::Point, 1) => nums(&series["speed"]),
        (Plotted::Point, _) => nums(&series["acceleration_norm"]),
        (_, q) => nums(&series[*["value", "velocity", "acceleration"].get(q)?]),
    };
    Some((nums(&v["step"]), ys, unit))
}

/// A short number for an axis or a readout.
fn key_of(x: impl std::fmt::Debug) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    format!("{x:?}").hash(&mut h);
    h.finish()
}

/// The occurrences found for picked bodies: in this design and world, for these names.
/// Occurrences found for picks, with the design and world they were found in: held weakly, so
/// that the dialog does not keep a closed design or an old world.
type Picked = (Weak<solidcraft_engine::doc::Document>, Weak<solidcraft_engine::doc::ModelState>, Vec<String>, Vec<u64>);

/// The occurrences of the bodies picked in input `i` (the instance each pick is on), kept in
/// `kept` for the design, world and picks they were found for: finding them walks every body of
/// the world, a twentieth of each frame on a large assembly while its study played.
fn picked_occurrences(s: &Session, inputs: &[SelInput], i: usize, kept: &mut Vec<Picked>) -> Vec<u64> {
    let names: Vec<&str> = inputs.get(i).map(|inp| inp.items.iter().filter_map(crate::dialogs_assembly::body_of).collect()).unwrap_or_default();
    let world = s.model.state();
    // A held design keeps its allocation, so its address names it while it is held.
    kept.retain(|(doc, w, _, _)| std::ptr::eq(doc.as_ptr(), Arc::as_ptr(&s.doc)) && std::ptr::eq(w.as_ptr(), Arc::as_ptr(&world)));
    if names.is_empty() {
        return Vec::new();
    }
    if let Some((_, _, _, out)) = kept.iter().find(|(_, _, n, _)| n.iter().map(String::as_str).eq(names.iter().copied())) {
        return out.clone();
    }
    let mut out = Vec::new();
    for (name, _, path, _) in s.doc.body_frames(&world) {
        if let Some(o) = path.last().filter(|_| names.contains(&name.as_str()))
            && !out.contains(o)
        {
            out.push(*o);
        }
    }
    kept.push((Arc::downgrade(&s.doc), Arc::downgrade(&world), names.iter().map(|n| n.to_string()).collect(), out.clone()));
    out
}

/// The step ranges where any pair collides, from `motion.interference`'s answer.
pub fn collision_bands(v: &Value) -> Vec<[f64; 2]> {
    let ranges = v["collisions"].as_array().into_iter().flatten().flat_map(|c| c["steps"].as_array().cloned().unwrap_or_default());
    ranges.filter_map(|r| Some([r.get(0)?.as_f64()?, r.get(1)?.as_f64()?])).collect()
}

/// The analysis rows by a study's timeline: `study` is the study command's parameters (or why
/// there are none yet) with their generation (`study_params_now`), `step` the step shown (a click on the chart or a collision moves it).
#[allow(clippy::too_many_arguments)]
pub fn rows(
    app: &SolveApp,
    host: &mut impl ToolBody,
    a: &mut Analysis,
    study: (&Result<Value, String>, u64),
    step: &mut f64,
    playing: &mut bool,
    total: u32,
    inputs: &[SelInput],
) {
    // The collision check first: the chart below it shades what it finds.
    collision_rows(app, host, a, study, step, playing, inputs);
    plot_rows(app, host, a, study, step, playing, total, inputs);
}

/// The Collisions rows: Check collisions and what it found (a click on a pair shows its first step).
#[allow(clippy::too_many_arguments)]
fn collision_rows(
    app: &SolveApp,
    host: &mut impl ToolBody,
    a: &mut Analysis,
    (study, generation): (&Result<Value, String>, u64),
    step: &mut f64,
    playing: &mut bool,
    inputs: &[SelInput],
) {
    // Collisions over the whole study: of the picked components (against the other picks, if
    // any), else among all components or in the contact sets.
    // Offered when there is a set to check (suppressed ones don't count).
    let assembly = &app.session.doc.assembly;
    let sets = assembly.contact_all || assembly.contact_sets.iter().any(|c| !c.suppressed);
    a.among = if sets { a.among.min(1) } else { 0 };
    let (parts, against) = (picked_occurrences(&app.session, inputs, 1, &mut a.picked), picked_occurrences(&app.session, inputs, 2, &mut a.picked));
    let among = if !parts.is_empty() {
        let mut p = json!({"occurrences": parts});
        if !against.is_empty() {
            p["against"] = json!(against);
        }
        p
    } else {
        json!({"contact_sets": a.among == 1})
    };
    let token = app.session.design_token();
    // By the parameters' generation: formatting a large study's parameters took a tenth of the
    // dialog at every frame.
    let key = key_of((study.is_ok(), generation, &among, &token.document_id, &token.revision));
    if a.collisions.as_ref().is_some_and(|(k, _)| *k != key) {
        a.collisions = None;
    }
    // A check under way: its reply when it is in, and what it was for.
    if let Some(c) = a.check.take() {
        match c.reply.lock().map(|mut r| r.take()).map_err(|_| ()) {
            Ok(Some(r)) => {
                // A reply of a design changed since (a script, the control channel, undo) is
                // dropped: it says nothing about the design as it is now.
                if c.key == key && c.design.upgrade().is_some_and(|d| Arc::ptr_eq(&d, &app.session.doc)) {
                    a.collisions = Some((key, r));
                }
                host.request_frame_after(std::time::Duration::ZERO);
            }
            // Still running: it comes in a later frame.
            Ok(None) => {
                a.check = Some(c);
                host.request_frame_after(std::time::Duration::from_millis(100));
            }
            // A poisoned lock (its thread panicked) leaves nothing.
            Err(()) => {}
        }
    }
    let checking = a.check.is_some();
    let (mut cancelled, mut run) = (false, false);
    let mut fields = Vec::new();
    if sets && parts.is_empty() {
        fields.push(Field::choice("ms_among", "", &mut a.among, &["All components", "Contact sets"]));
    }
    let progress;
    if let Some(c) = a.check.as_ref() {
        fields.push(Field::action("motion_cancel_check", tr!("ui.cancel"), true, &mut cancelled));
        let seconds = ((crate::now_ms() - c.started) / 1000.0).floor().max(0.0);
        progress = tr!("dialog.computing", seconds = &format!("{seconds:.0}"));
        fields.push(Field::hint("collision_progress", &progress));
    } else {
        fields.push(Field::action("check_collisions", "Check collisions", study.is_ok(), &mut run).target("motion:check"));
    }
    host.show([Field::section("motion_collisions", "Collisions", true, fields)]);
    if checking && cancelled {
        a.check = None;
    }
    if run && let Ok(st) = study {
        a.collisions = None;
        a.check = Some(start_check(app, st, among, key));
    }
    match a.collisions.as_ref().map(|(_, r)| r) {
        Some(Ok(v)) => {
            let hits = v["collisions"].as_array().cloned().unwrap_or_default();
            if hits.is_empty() {
                host.show([Field::hint("motion_no_collisions", tr!("motion.no_collisions"))]);
            }
            for (i, c) in hits.iter().enumerate() {
                let steps: Vec<String> = c["steps"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|r| {
                        let (from, to) = (r[0].as_f64().unwrap_or(0.0).round(), r[1].as_f64().unwrap_or(0.0).round());
                        if from == to { format!("{from}") } else { format!("{from}-{to}") }
                    })
                    .collect();
                let name = |k: &str| c[k].as_str().unwrap_or_default().to_string();
                let text = tr!("motion.collision", a = &name("a"), b = &name("b"), steps = &steps.join(", "));
                // A click shows where they first collide.
                let mut seek = false;
                host.show([Field::action(&format!("collision_{i}"), &text, true, &mut seek).target(&format!("motion:collision:{i}"))]);
                if seek && let Some(first) = c["first_step"].as_f64() {
                    (*step, *playing) = (first, false);
                }
            }
            if v["truncated"] == true {
                let to = v["checked_to"].as_f64().map(|x| x.round().to_string()).unwrap_or_default();
                host.show([Field::hint("collision_truncated", &tr!("motion.checked_to", step = &to))]);
            }
        }
        Some(Err(e)) => {
            host.show([Field::error_status("collision_error", solidcraft_ui_text::tr_label(e))]);
        }
        None => {}
    }
}

/// Start the collision check of the study `st` and the parts `p` names: off the window thread, on
/// a kernel thread, so a slow pair does not freeze the window until the app is closed (#15333).
/// The reply comes in a later frame. With no threads (the browser) the check runs here.
fn start_check(app: &SolveApp, st: &Value, p: Value, key: u64) -> Check {
    let check = Check { reply: Default::default(), key, design: Arc::downgrade(&app.session.doc), started: crate::now_ms() };
    let out = check.reply.clone();
    #[cfg(not(target_arch = "wasm32"))]
    if app.apply_off_thread.is_some() {
        let (st, p, out) = (st.clone(), p.clone(), out.clone());
        let sc = app.session.scratch();
        #[cfg(test)]
        let gate = app.apply_gate.clone();
        let spawned = solidcraft_engine::kernel::kernel_thread("motion interference").spawn(move || {
            let r = check_now(sc, &st, p);
            // Tests hold the reply until let go (`apply_gate`).
            #[cfg(test)]
            if let Some(gate) = gate {
                let _ = gate.lock().unwrap().recv();
            }
            if let Ok(mut slot) = out.lock() {
                *slot = Some(r);
            }
        });
        if spawned.is_ok() {
            return check;
        }
    }
    let r = check_now(app.session.scratch(), st, p);
    if let Ok(mut slot) = out.lock() {
        *slot = Some(r);
    }
    check
}

/// The collision check of the study `st` and the parts `p` names, on a copy of the session: the
/// study as the dialog has it, then `motion.interference` on it.
fn check_now(mut sc: Session, st: &Value, mut p: Value) -> Result<Value, String> {
    super::scratch_study(&mut sc, st).and_then(|id| {
        p["study"] = id;
        sc.execute("motion.interference", &p).map_err(|e| e.to_string())
    })
}

/// The Plot rows: what to chart, and the chart (a click on it moves the step).
#[allow(clippy::too_many_arguments)]
fn plot_rows(
    app: &SolveApp,
    host: &mut impl ToolBody,
    a: &mut Analysis,
    (study, generation): (&Result<Value, String>, u64),
    step: &mut f64,
    playing: &mut bool,
    total: u32,
    inputs: &[SelInput],
) {
    let s = &app.session;
    let picked = inputs.first().is_some_and(|i| !i.items.is_empty());
    let list = choices(s, picked);
    a.what = a.what.min(list.len().saturating_sub(1));
    // A joint picked in the browser is charted (until the box or another pick says otherwise).
    let browsed = app.tree.picked_joints.first().copied();
    if browsed != a.followed {
        a.followed = browsed;
        if let Some(i) = browsed.and_then(|id| list.iter().position(|(_, w)| *w == Plotted::Joint(id, 0))) {
            a.what = i;
        }
    }
    let labels: Vec<_> = list.iter().map(|(l, _)| l.as_str()).collect();
    host.show([Field::choice("ms_plot", "Plot", &mut a.what, &labels)]);
    let what = list.get(a.what).map_or(Plotted::Nothing, |(_, w)| *w);
    let bands = a.collisions.as_ref().and_then(|(_, r)| r.as_ref().ok()).map(collision_bands).unwrap_or_default();
    if what != Plotted::Nothing {
        host.show([
            Field::choice("ms_quantity", "motion.plot_quantity", &mut a.quantity, &QUANTITIES),
            Field::expr("duration", "Duration", &mut a.duration, "motion.duration_hint"),
        ]);
        let token = s.design_token();
        let params = study.as_ref().map_err(Clone::clone).and_then(|st| plot_params(s, what, st, &a.duration, inputs).map(|p| (st, p)));
        let key = key_of((generation, params.as_ref().map(|(_, p)| p), &token.document_id, &token.revision));
        // (the first waits for the weld beads the joints need, W966)
        if a.plot.is_none() && crate::weld_wait::may_wait(app) && crate::weld_wait::needs_beads(app, "motion.plot") {
            host.request_frame_after(crate::motion_study_job::POLL);
        } else if a.plot.as_ref().is_none_or(|(k, _)| *k != key) {
            if let Some(old) = a.own_plot.take() {
                old.progress.cancel();
            }
            let r = params.and_then(|(st, p)| {
                let mut sc = s.scratch_building_no_beads();
                let r = plot_now(&mut sc, st, p.clone());
                // (another configuration's weld beads are built beside the window, and the chart is drawn again then: H40)
                if sc.lacks_weld_beads() && crate::weld_wait::may_wait(app) {
                    a.own_plot = Some(OwnPlot::start(s.scratch_with_own_beads(), st.clone(), p, key));
                }
                r
            });
            a.plot = Some((key, r));
        }
        if let Some(own) = a.own_plot.as_ref().filter(|own| own.key == key) {
            match own.answer.lock().ok().and_then(|mut answer| answer.take()) {
                Some(answer) => {
                    // (one that failed leaves the chart as it is shown)
                    if answer.is_ok() {
                        a.plot = Some((key, answer));
                    }
                    a.own_plot = None;
                }
                None => host.request_frame_after(crate::motion_study_job::POLL),
            }
        }
        match a.plot.as_ref().map(|(_, result)| result) {
            Some(Ok(v)) => {
                if let Some((xs, ys, unit)) = line(v, what, a.quantity) {
                    let mut seek = None;
                    host.show([Field::control(
                        "plot",
                        Control::Plot { xs: &xs, ys: &ys, unit: &unit, last: total, now: *step, bands: &bands, seek: &mut seek },
                    )]);
                    if let Some(to) = seek {
                        (*step, *playing) = (to, false);
                    }
                }
                if let Some(why) = stop_text(v) {
                    host.show([Field::hint("plot_stopped", &why)]);
                }
            }
            Some(Err(e)) => {
                host.show([Field::error_status("plot_error", solidcraft_ui_text::tr_label(e))]);
            }
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The chart's line: a joint's quantity with its unit, or a point's distance from its start.
    #[test]
    fn lines_come_from_the_plot_answer() {
        let v = json!({"step": [0.0, 1.0, 2.0],
            "joints": [{"index": 0, "unit": "deg", "velocity_unit": "deg/s", "acceleration_unit": "deg/s²",
                "value": [0, 10, 30], "velocity": [5, 15, 25], "acceleration": [10, 10, 10]}],
            "point": {"unit": "mm", "velocity_unit": "mm/step", "acceleration_unit": "mm/step²",
                "position": [[0, 0, 0], [3, 4, 0], [6, 8, 0]], "speed": [5, 5, 5], "acceleration_norm": [0, 0, 0]}});
        assert_eq!(line(&v, Plotted::Joint(7, 0), 1), Some((vec![0.0, 1.0, 2.0], vec![5.0, 15.0, 25.0], "deg/s".into())));
        assert_eq!(line(&v, Plotted::Point, 0).map(|l| l.1), Some(vec![0.0, 5.0, 10.0]));
        assert_eq!(line(&v, Plotted::Point, 2).map(|l| l.2), Some("mm/step²".into()));
        assert_eq!(line(&v, Plotted::Joint(7, 1), 0), None);
        assert_eq!(line(&v, Plotted::Nothing, 0), None);
        assert_eq!(value_at(&[0.0, 2.0, 4.0], &[0.0, 10.0, 30.0], 3.0), Some(20.0));
        assert_eq!(value_at(&[0.0, 2.0], &[1.0, 3.0], 9.0), None);
        let hits = json!({"collisions": [{"steps": [[11.0, 15.0], [20.0, 20.0]]}]});
        assert_eq!(collision_bands(&hits), vec![[11.0, 15.0], [20.0, 20.0]]);
        // A duration is a number of seconds, more than 0; empty is per step.
        let s = Session::default();
        let study = json!({"name": "S", "steps": 10});
        let p = |d: &str| plot_params(&s, Plotted::Joint(7, 0), &study, d, &[]);
        assert_eq!(p("2").unwrap()["duration"], json!(2.0));
        assert_eq!(p("2,5").unwrap()["duration"], json!(2.5));
        assert!(p("").unwrap().get("duration").is_none());
        for bad in ["1e400", "nan", "-1", "0", "soon"] {
            assert!(p(bad).is_err(), "{bad}");
        }
    }

    /// The analysis of the open Motion Study dialog, and its step.
    fn shown(h: &crate::scenario::Harness) -> (Analysis, f64) {
        match h.app.dialog.as_ref().map(|d| &d.kind) {
            Some(crate::dialogs::Kind::Motion(crate::dialogs_motion::Mo::MotionStudy { analysis, step, .. })) => ((**analysis).clone(), *step),
            _ => panic!("no Motion Study dialog"),
        }
    }

    /// In the dialog: a slider pushing B 1 mm a step from 10 mm off A to 5 mm into it. Plotting
    /// the slider's velocity draws a chart of -1 mm/step; a click on the chart moves the step
    /// there, and Check collisions names A and B from step 11.
    #[test]
    fn the_study_dialog_charts_a_joint_and_finds_collisions() {
        let mut h = crate::scenario::Harness::new();
        for (name, x) in [("A", 0), ("B", 20)] {
            h.app.run("component.activate", json!({"component": "root"})).unwrap();
            h.app.run("component.create", json!({ "name": name })).unwrap();
            h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]})).unwrap();
        }
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.app.run("occurrence.ground", json!({"occurrence": "A:1", "grounded": true})).unwrap();
        h.app.run("joint.create", json!({"type": "slider", "a": {"face": [10, 5, 5]}, "b": {"face": [20, 5, 5]}, "name": "Rail"})).unwrap();
        h.app.run("joint.drive", json!({"joint": "Rail", "value": 10})).unwrap();
        let push = h
            .app
            .run("motion.study", json!({"name": "Push", "steps": 15, "keys": [{"joint": "Rail", "points": [[0, 10], [15, -5]]}]}))
            .unwrap()["study"]
            .to_string();
        // A study keyed between whole steps or off its timeline is not opened (the dialog would move its keys).
        h.app.run("motion.study", json!({"name": "Fine", "steps": 15, "keys": [{"joint": "Rail", "points": [[0, 10], [7.5, -5]]}]})).unwrap();
        h.app.run("motion.study", json!({"name": "Off", "steps": 15, "keys": [{"joint": "Rail", "points": [[-1, 10], [15, -5]]}]})).unwrap();
        // A tiny key keeps its value in the form (OK writes the study back from it).
        h.app.run("motion.study", json!({"name": "Tiny", "steps": 15, "keys": [{"joint": "Rail", "points": [[0, 0.00004], [15, 3]]}]})).unwrap();
        let (_, _, _, tiny) = crate::dialogs_motion::study_tracks(&h.app.session, "Tiny", false).unwrap();
        assert_eq!(tiny[0].points, vec![(0, "0.00004 mm".to_string()), (15, "3 mm".to_string())]);
        for bad in
            [json!({"study": "Nope"}), json!({"study": "Push", "step": 3}), json!({"study": [1]}), json!({"study": "Fine"}), json!({"study": "Off"})]
        {
            let r = h.call("ui.start", json!({"command": "motion.study", "params": bad}));
            assert!(r["ok"] == false && h.app.dialog.is_none(), "{bad}: {r}");
        }
        // The control channel opens the saved study to edit (and chart).
        let r = h.call("ui.start", json!({"command": "motion.study", "params": {"study": "Push"}}));
        assert_eq!(r["ok"], true, "{r}");
        if let Some(crate::dialogs::Kind::Motion(crate::dialogs_motion::Mo::MotionStudy { study, steps, tracks, analysis, .. })) =
            h.app.dialog.as_mut().map(|d| &mut d.kind)
        {
            assert_eq!((study.as_deref(), steps.as_str()), (Some(push.as_str()), "15"));
            assert_eq!(
                *tracks,
                vec![crate::dialogs_motion::Track {
                    card: Default::default(),
                    drafts: Default::default(),
                    joint: h.app.session.doc.assembly.joints[0].id,
                    index: 0,
                    points: vec![(0, "10 mm".into()), (15, "-5 mm".into())],
                    easings: Vec::new(),
                    curves: Vec::new(),
                }]
            );
            (analysis.what, analysis.quantity) = (1, 1);
        }
        h.frames(4);
        let (a, _) = shown(&h);
        let plot = a.plot.as_ref().and_then(|(_, r)| r.as_ref().ok()).cloned().unwrap_or_default();
        let (_, ys, unit) = line(&plot, Plotted::Joint(0, 0), 1).unwrap();
        assert!(unit == "mm/step" && ys.len() == 16 && ys.iter().all(|v| (v + 1.0).abs() < 1e-9), "{plot}");
        // Reveal the graph before clicking its plot area, just as a user would in the scrollable tool.
        for _ in 0..24 {
            let viewport = crate::scenario::rect_of("dialog:body:viewport").unwrap();
            let chart = crate::scenario::rect_of("motion:chart").unwrap();
            if viewport.contains(chart.center()) {
                break;
            }
            let delta = if chart.center().y > viewport.center().y { -120. } else { 120. };
            h.call("ui.scroll", json!({"x":viewport.center().x,"y":viewport.center().y,"delta":delta}));
            h.frames(6);
        }
        let chart = crate::scenario::rect_of("motion:chart").unwrap();
        // The plot area starts 6 points in: two thirds of the way along is step 10.
        let x = chart.left() + 6.0 + (chart.width() - 12.0) * 2.0 / 3.0;
        h.step(&json!({"click": [x, chart.center().y]})).unwrap();
        h.frames(2);
        assert_eq!(shown(&h).1, 10.0);
        let [bx, by] = h.widget("Check collisions").unwrap();
        h.step(&json!({"click": [bx, by]})).unwrap();
        h.frames(2);
        let (a, _) = shown(&h);
        let found = a.collisions.as_ref().and_then(|(_, r)| r.as_ref().ok()).cloned().unwrap_or_default();
        assert_eq!((&found["collisions"][0]["a"], &found["collisions"][0]["first_step"]), (&json!("A:1"), &json!(11.0)), "{:?}", a.collisions);
        assert_eq!(collision_bands(&found), vec![[11.0, 15.0]]);
    }

    /// The Motion Study dialog over two boxes and a slider pushing B into A, with the study
    /// "Push" open.
    fn study_dialog() -> crate::scenario::Harness {
        let mut h = crate::scenario::Harness::new();
        for (name, x) in [("A", 0), ("B", 20)] {
            h.app.run("component.activate", json!({"component": "root"})).unwrap();
            h.app.run("component.create", json!({ "name": name })).unwrap();
            h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]})).unwrap();
        }
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.app.run("occurrence.ground", json!({"occurrence": "A:1", "grounded": true})).unwrap();
        h.app.run("joint.create", json!({"type": "slider", "a": {"face": [10, 5, 5]}, "b": {"face": [20, 5, 5]}, "name": "Rail"})).unwrap();
        h.app.run("joint.drive", json!({"joint": "Rail", "value": 10})).unwrap();
        h.app.run("motion.study", json!({"name": "Push", "steps": 15, "keys": [{"joint": "Rail", "points": [[0, 10], [15, -5]]}]})).unwrap();
        let r = h.call("ui.start", json!({"command": "motion.study", "params": {"study": "Push"}}));
        assert_eq!(r["ok"], true, "{r}");
        h.frames(4);
        h
    }

    /// #15333: the dialog's Check collisions ran on the window thread, so a slow pair froze the
    /// window until the app was closed as not responding (the session then ended without a clean
    /// exit). The check runs off the window thread now: the window answers while it runs, and
    /// the reply of a design changed since is dropped.
    #[test]
    fn the_study_dialog_checks_collisions_off_the_window_thread() {
        let mut h = study_dialog();
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        // The check's reply waits for this, so the test sees the check under way.
        let (release, gate) = std::sync::mpsc::channel();
        h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(gate)));
        let [bx, by] = h.widget("Check collisions").unwrap();
        h.step(&json!({"click": [bx, by]})).unwrap();
        h.frames(2);
        // The check is under way, off the window thread: the window answered while it ran, and its
        // answer is not in yet (before the fix the check ran here and its answer was in at once).
        assert!(shown(&h).0.collisions.is_none(), "the check is under way, off the window thread");
        // The design changes meanwhile: the reply says nothing about the design as it is now.
        h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [100, 0, 0]})).unwrap();
        release.send(()).unwrap();
        for _ in 0..100 {
            h.frames(1);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(shown(&h).0.collisions.is_none(), "the reply of a design changed since is dropped");
    }
}
