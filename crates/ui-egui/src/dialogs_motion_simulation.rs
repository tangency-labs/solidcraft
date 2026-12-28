//! Drive loads in Motion Study. The solver supplies both the plotted effort and the
//! assembly shown at the cursor. Playing the keys again would miss free motion and stops.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, mpsc};

use serde_json::{Value, json};
use solidcraft_engine::doc::motion::MotionStudy;
use solidcraft_engine::doc::progress::Progress;
use solidcraft_engine::doc::{Document, Mat, joints};
use solidcraft_engine::schema::motion_simulate::{DriveSample, GroupPose, SimulateResult};
use solidcraft_engine::{MotionPlacements, Session};

use crate::dialogs::tool_body::ToolBody;
use crate::tool_form::{Control, Field};

/// An integral number of evenly spaced output intervals, independent of the integration step.
/// A power of two makes the final time exactly the requested duration.
const INTERVALS: u32 = 256;

#[derive(Clone, Debug)]
pub(super) struct Simulation {
    pub(super) active: bool,
    pub(super) parked_picks: Vec<crate::selection::SelInput>,
    duration: String,
    gravity: bool,
    drive: usize,
    cursor: f64,
    inputs: Option<Inputs>,
    job: Option<Arc<Job>>,
    result: Option<Answer>,
}

impl Default for Simulation {
    fn default() -> Self {
        Self {
            active: false,
            parked_picks: Vec::new(),
            duration: "1".into(),
            gravity: true,
            drive: 0,
            cursor: 0.0,
            inputs: None,
            job: None,
            result: None,
        }
    }
}

/// The generation covers the study (including edits in the dialog) and the design.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(any(test, target_arch = "wasm32"), derive(serde::Serialize, serde::Deserialize))]
struct Inputs {
    generation: u64,
    seconds: f64,
    gravity: bool,
}

type Answer = Result<Arc<Results>, String>;

#[derive(Debug)]
struct Job {
    inputs: Inputs,
    progress: Arc<Progress>,
    started: web_time::Instant,
    reply: Mutex<mpsc::Receiver<Answer>>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

impl Job {
    fn start(app: &crate::SolveApp, base: &BTreeMap<u64, Mat>, study: &Value, inputs: Inputs) -> Result<Arc<Self>, String> {
        let (send, receive) = mpsc::channel();
        let progress = Arc::new(Progress::default());
        let job = Arc::new(Self { inputs, progress: progress.clone(), started: web_time::Instant::now(), reply: Mutex::new(receive) });
        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut scratch = app.session.scratch();
            scratch.pending_moves.clone_from(base);
            let study = study.clone();
            solidcraft_engine::kernel::kernel_thread("motion simulation")
                .spawn(move || {
                    let result = solidcraft_engine::doc::progress::watch(progress, || simulate(&mut scratch, &study, inputs));
                    let _ = send.send(result.map(Arc::new));
                })
                .map_err(|e| e.to_string())?;
        }
        #[cfg(target_arch = "wasm32")]
        {
            let host = app.browser_motion.as_ref().ok_or_else(|| tr!("motion.sim_failed").to_owned())?;
            host.submit(BrowserMotion::new(&app.session.doc, base, study, inputs, send, progress)?)?;
        }
        Ok(job)
    }

    fn poll(&self) -> Option<Answer> {
        match self.reply.lock().ok().map(|r| r.try_recv()) {
            Some(Ok(answer)) => Some(answer),
            Some(Err(mpsc::TryRecvError::Empty)) => None,
            _ => Some(Err(tr!("motion.sim_failed").to_owned())),
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub trait BrowserMotionHost {
    fn submit(&self, job: BrowserMotion) -> Result<(), String>;
}

/// The page retains the reply channel and cancellation token. Only the design, pending
/// placements and study parameters travel to the worker. It has no command dispatcher.
#[cfg(any(test, target_arch = "wasm32"))]
pub struct BrowserMotion {
    request: Vec<u8>,
    send: mpsc::Sender<Answer>,
    progress: Arc<Progress>,
}

#[cfg(any(test, target_arch = "wasm32"))]
impl BrowserMotion {
    fn new(
        doc: &Document,
        base: &BTreeMap<u64, Mat>,
        study: &Value,
        inputs: Inputs,
        send: mpsc::Sender<Answer>,
        progress: Arc<Progress>,
    ) -> Result<Self, String> {
        use solidcraft_engine::io::{DesignCompression, write_design_container_with_compression};
        let design = write_design_container_with_compression(doc, DesignCompression::Fast).map_err(|e| e.to_string())?;
        let header = serde_json::to_vec(&(base, study, inputs)).map_err(|e| e.to_string())?;
        let size = u32::try_from(header.len()).map_err(|e| e.to_string())?;
        let mut request = Vec::with_capacity(4 + header.len() + design.len());
        request.extend(size.to_le_bytes());
        request.extend(header);
        request.extend(design);
        Ok(Self { request, send, progress })
    }

    pub fn take_request(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.request)
    }

    pub fn cancelled(&self) -> bool {
        self.progress.is_cancelled()
    }

    /// Worker entry point. Domain errors travel back as part of the answer.
    pub fn run(bytes: &[u8]) -> Result<Vec<u8>, String> {
        let (size, rest) = bytes.split_first_chunk::<4>().ok_or("missing motion request")?;
        let (header, design) = rest.split_at_checked(u32::from_le_bytes(*size) as usize).ok_or("truncated motion request")?;
        let (base, study, inputs): (BTreeMap<u64, Mat>, Value, Inputs) = serde_json::from_slice(header).map_err(|e| e.to_string())?;
        let (doc, _) = solidcraft_engine::io::read_design_with_model(design).map_err(|e| e.to_string())?;
        let mut sc = Session::default();
        sc.doc = Arc::new(doc);
        sc.refresh();
        sc.pending_moves = base;
        serde_json::to_vec(&simulate(&mut sc, &study, inputs)).map_err(|e| e.to_string())
    }

    pub fn finish(self, reply: Result<&[u8], String>) {
        if !self.cancelled() {
            let result = reply.and_then(|bytes| serde_json::from_slice::<Result<Results, String>>(bytes).map_err(|e| e.to_string())?);
            let _ = self.send.send(result.map(Arc::new));
        }
    }
}

pub(super) fn label(doc: &Document, tracks: &[super::Track]) -> &'static str {
    let (mut rotary, mut linear) = (false, false);
    for t in tracks.iter().filter(|t| !t.points.is_empty()) {
        if let Some(j) = doc.joint(t.joint) {
            if j.kind.is_angle(t.index) {
                rotary = true;
            } else {
                linear = true;
            }
        }
    }
    match (rotary, linear) {
        (true, false) => tr!("motion.sim_torque"),
        (false, true) => tr!("motion.sim_force"),
        _ => tr!("motion.sim_loads"),
    }
}

/// Preserve short segments and repeated turns, even in a very short simulation.
/// Round up to a power of two to land exactly on the requested end time.
fn intervals(doc: &Document, study: &MotionStudy) -> Result<u32, String> {
    let assembly = &doc.assembly;
    if (assembly.contact_enabled && (assembly.contact_all || assembly.contact_sets.iter().any(|c| !c.suppressed)))
        || assembly.joints.iter().filter(|j| !j.suppressed).any(|j| j.dynamics.iter().flatten().any(|d| d.friction.is_some_and(|f| f > 0.0)))
    {
        return Err(tr!("motion.sim_contact").to_owned());
    }
    let unsupported = || tr!("motion.sim_incomplete").to_owned();
    if study.has_model_keys() {
        return Err(unsupported());
    }
    let mut count = INTERVALS;
    for key in &study.keys {
        let j = doc.joint(key.joint).ok_or_else(unsupported)?;
        if j.suppressed
            || !matches!(j.kind, joints::JointKind::Revolute | joints::JointKind::Cylindrical | joints::JointKind::Planar | joints::JointKind::Slider)
            || assembly.links.iter().any(|l| l.b == key.joint && l.ib == key.index)
        {
            return Err(unsupported());
        }
        for pair in key.points.windows(2) {
            let [a, b] = pair else { continue };
            // The engine reports duplicate times.
            if b.0 <= a.0 {
                continue;
            }
            let turns = if j.kind.is_angle(key.index) { (b.1 - a.1).abs() / std::f64::consts::TAU } else { 0.0 };
            let needed = (64.0 * turns).max(8.0) * f64::from(study.steps) / (b.0 - a.0);
            while f64::from(count) < needed {
                if count >= 4096 {
                    return Err(tr!("motion.sim_resolution").to_owned());
                }
                count *= 2;
            }
        }
    }
    Ok(count)
}

fn simulate(sc: &mut Session, study: &Value, inputs: Inputs) -> Result<Results, String> {
    let study_id = super::scratch_study(sc, study)?;
    let study = sc.doc.assembly.studies.iter().find(|m| Some(m.id) == study_id.as_u64()).ok_or_else(|| tr!("motion.sim_failed").to_owned())?;
    let count = intervals(&sc.doc, study)?;
    let expected: Vec<_> = study.keys.iter().map(|k| (k.joint, k.index)).collect();
    let interval = inputs.seconds / f64::from(count);
    // Keep even the longest accepted study within the fixed-step solver's budget.
    let step = interval.min(0.001_f64.max(inputs.seconds / 1_000_000.0));
    let mut params = json!({"study": study_id, "duration": inputs.seconds, "output_interval": interval, "step": step, "use_joint_dynamics":true, "require_closure":true});
    if !inputs.gravity {
        params["gravity"] = json!([0, 0, 0]);
    }
    let raw = sc.execute("motion.simulate", &params).map_err(|e| e.to_string())?;
    let result: SimulateResult = serde_json::from_value(raw).map_err(|e| e.to_string())?;
    let mut doc = sc.doc.clone();
    if !sc.pending_moves.is_empty() {
        for o in &mut Arc::make_mut(&mut doc).occurrences {
            if let Some(m) = sc.pending_moves.get(&o.id) {
                o.transform = *m;
            }
        }
    }
    Results::new(&doc, result, count, &expected)
}

#[derive(Debug)]
#[cfg_attr(any(test, target_arch = "wasm32"), derive(serde::Serialize, serde::Deserialize))]
struct Drive {
    name: String,
    angular: bool,
    effort: Vec<f64>,
    position: Vec<f64>,
    peak: usize,
}

#[derive(Debug)]
#[cfg_attr(any(test, target_arch = "wasm32"), derive(serde::Serialize, serde::Deserialize))]
pub(super) struct Results {
    intervals: u32,
    samples: Vec<Sample>,
    bindings: MotionPlacements,
    drives: Vec<Drive>,
    xs: Vec<f64>,
    warnings: Vec<String>,
}

/// Only the solver data needed for playback crosses back from the browser worker.
#[derive(Debug)]
#[cfg_attr(any(test, target_arch = "wasm32"), derive(serde::Serialize, serde::Deserialize))]
struct Sample {
    time: f64,
    groups: Vec<GroupPose>,
    drives: Vec<DriveSample>,
}

impl Results {
    fn new(doc: &Document, run: SimulateResult, intervals: u32, expected: &[(u64, usize)]) -> Result<Self, String> {
        let invalid = || tr!("motion.sim_failed").to_owned();
        let first = run.samples.first().ok_or_else(invalid)?;
        if run.samples.len() != intervals as usize + 1 {
            return Err(invalid());
        }
        if first.drives.is_empty() {
            return Err(tr!("motion.sim_no_drive").to_owned());
        }
        // The command can skip an inactive key with a warning. A partial set of
        // drives would also change the loads on the remaining axes.
        if !first.drives.iter().map(|d| (d.joint, d.index)).eq(expected.iter().copied()) {
            return Err(tr!("motion.sim_incomplete").to_owned());
        }
        let mut drives = Vec::new();
        for (slot, drive) in first.drives.iter().enumerate() {
            let joint = doc.joint(drive.joint).ok_or_else(invalid)?;
            let dofs = joint.kind.dofs();
            let axis = dofs.get(drive.index).ok_or_else(invalid)?;
            let name = if dofs.len() > 1 { format!("{} · {axis}", joint.name) } else { joint.name.clone() };
            let angular = joint.kind.is_angle(drive.index);
            let mut effort = Vec::with_capacity(run.samples.len());
            let mut position = Vec::with_capacity(run.samples.len());
            let mut peak = 0;
            let mut maximum = 0.0;
            let joint_slot = first.joints.iter().position(|j| j.joint == joint.id).ok_or_else(invalid)?;
            for (i, sample) in run.samples.iter().enumerate() {
                let d = sample.drives.get(slot).filter(|d| d.joint == joint.id && d.index == drive.index).ok_or_else(invalid)?;
                let j = sample.joints.get(joint_slot).filter(|j| j.joint == joint.id).ok_or_else(invalid)?;
                effort.push(d.effort);
                position.push(*j.values.get(drive.index).ok_or_else(invalid)?);
                if d.effort.abs() > maximum {
                    maximum = d.effort.abs();
                    peak = i;
                }
            }
            drives.push(Drive { name, angular, effort, position, peak });
        }

        let bindings = MotionPlacements::new(doc, &run.groups).ok_or_else(invalid)?;
        let mut warnings = run.warnings;
        warnings.extend(run.param_warnings);
        // A prescribed motion can be clipped at a joint limit without the solver
        // reporting a separate impact. The sampled holding load is not an impact peak.
        if !run.impacts.is_empty() || run.samples.iter().flat_map(|s| &s.joints).any(|j| j.at_stop.as_ref().is_some_and(|ends| ends.contains(&true)))
        {
            warnings.push(tr!("motion.sim_stop").to_owned());
        }
        let xs = (0..=intervals).map(f64::from).collect();
        let samples = run.samples.into_iter().map(|s| Sample { time: s.time, groups: s.groups, drives: s.drives }).collect();
        Ok(Self { intervals, samples, bindings, drives, xs, warnings })
    }

    pub(super) fn placements(&self, index: usize) -> Option<BTreeMap<u64, Mat>> {
        self.bindings.at(&self.samples.get(index)?.groups)
    }
}

/// Keep small, non-zero loads visible on light parts.
fn readout(v: f64) -> String {
    if v == 0.0 {
        "0".into()
    } else if v.abs() < 0.001 || v.abs() >= 1e6 {
        format!("{v:.3e}")
    } else {
        format!("{v:.5}").trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

impl Simulation {
    pub(super) fn long(&self) -> bool {
        self.job.as_ref().is_some_and(|job| job.started.elapsed() >= crate::motion_study_job::SHOWN_AFTER)
    }

    pub(super) fn cancel_job(&mut self) -> bool {
        let Some(job) = self.job.take() else { return false };
        job.progress.cancel();
        true
    }

    fn update_inputs(&mut self, current: Option<Inputs>, playing: &mut bool) {
        if current != self.inputs {
            self.cancel_job();
            self.inputs = current;
            self.result = None;
            self.drive = 0;
            self.cursor = 0.0;
            *playing = false;
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn rows(
        &mut self,
        app: &crate::SolveApp,
        host: &mut impl ToolBody,
        (study, generation): (&Result<Value, String>, u64),
        base: &BTreeMap<u64, Mat>,
        playing: &mut bool,
        looping: &mut bool,
        speed: &mut usize,
    ) -> Option<(usize, &Results)> {
        host.show([
            Field::expr("ms_seconds", tr!("motion.sim_duration"), &mut self.duration, ""),
            Field::toggle("ms_gravity", tr!("motion.sim_gravity"), &mut self.gravity),
        ]);
        let seconds = crate::ui_kit::parse_number(self.duration.trim()).filter(|s| (0.001..=3600.0).contains(s));
        let current = seconds.map(|seconds| Inputs { generation, seconds, gravity: self.gravity });
        self.update_inputs(current, playing);
        if let Some(job) = &self.job {
            if let Some(answer) = job.poll() {
                if Some(job.inputs) == current {
                    self.result = Some(answer);
                }
                self.job = None;
            } else {
                host.show([Field::hint("ms_running", tr!("motion.sim_running"))]);
                host.request_frame_after(crate::motion_study_job::POLL);
                return None;
            }
        }
        let Some(inputs) = current else {
            host.show([Field::error_status("ms_seconds_error", tr!("motion.sim_duration_error"))]);
            return None;
        };
        let study = match study {
            Ok(p) => p,
            Err(e) => {
                host.show([Field::error_status("ms_study_error", solidcraft_ui_text::tr_label(e))]);
                return None;
            }
        };
        if !matches!(self.result, Some(Ok(_))) {
            let mut run = false;
            host.show([Field::action("ms_run", tr!("motion.sim_run"), true, &mut run)]);
            if run {
                match Job::start(app, base, study, inputs) {
                    Ok(job) => {
                        self.job = Some(job);
                        self.result = None;
                        host.request_frame_after(std::time::Duration::ZERO);
                    }
                    Err(e) => self.result = Some(Err(e)),
                }
            }
        }
        let results = match self.result.as_ref()? {
            Ok(r) => r,
            Err(e) => {
                host.show([Field::error_status("ms_run_error", solidcraft_ui_text::tr_label(e))]);
                return None;
            }
        };
        let names: Vec<_> = results.drives.iter().map(|d| d.name.as_str()).collect();
        host.show([Field::choice("ms_drive", tr!("motion.sim_drive"), &mut self.drive, &names)]);
        let drive = results.drives.get(self.drive)?;
        let (unit, load, peak_label, position_label, position_unit) = if drive.angular {
            ("N·m", tr!("motion.sim_torque"), tr!("motion.sim_peak"), tr!("motion.sim_angle"), "°")
        } else {
            ("N", tr!("motion.sim_force"), tr!("motion.sim_peak_force"), tr!("motion.sim_position"), " mm")
        };
        super::playback(host, &mut self.cursor, playing, looping, speed, results.intervals, Some(inputs.seconds));
        let mut seek = None;
        host.show([Field::control(
            "ms_torque_plot",
            Control::Plot {
                xs: &results.xs,
                ys: &drive.effort,
                unit,
                last: results.intervals,
                now: self.cursor.round(),
                bands: &[],
                seek: &mut seek,
            },
        )]);
        let mut peak = false;
        host.show([Field::action("ms_peak", peak_label, true, &mut peak)]);
        if let Some(at) = if peak { Some(drive.peak as f64) } else { seek } {
            self.cursor = at;
            *playing = false;
            host.request_frame_after(std::time::Duration::ZERO);
        }
        let i = self.cursor.round() as usize;
        let sample = results.samples.get(i)?;
        let reading = sample.drives.get(self.drive)?;
        let velocity_unit = if drive.angular { "°/s" } else { "mm/s" };
        let decimals = if inputs.seconds / f64::from(results.intervals) < 0.001 { 6 } else { 3 };
        host.show([
            Field::value("ms_time", tr!("motion.sim_time"), &format!("{:.decimals$} / {:.decimals$} s", sample.time, inputs.seconds)),
            Field::value("ms_angle", position_label, &format!("{}{position_unit}", readout(*drive.position.get(i)?))),
            Field::value("ms_velocity", tr!("motion.sim_velocity"), &format!("{} {velocity_unit}", readout(reading.velocity))),
            Field::value("ms_torque", load, &format!("{} {unit}", readout(reading.effort))),
            Field::value("ms_power", tr!("motion.sim_power"), &format!("{} W", readout(reading.power_w))),
        ]);
        for (i, warning) in results.warnings.iter().enumerate() {
            host.show([Field::hint(&format!("ms_warning_{i}"), solidcraft_ui_text::tr_label(warning))]);
        }
        Some((i, results))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dialogs::Kind;
    use crate::dialogs_motion::Mo;
    use crate::scenario::{Harness, rect_of};

    /// A 100 mm horizontal arm rotates down through 90° in one second. The block has
    /// no keys or joints: it only falls if the viewport is playing the dynamics samples.
    fn arm() -> (Harness, u64, u64, f64) {
        let mut h = Harness::new();
        for (name, corner, length) in [("Frame", [-50, 10, 0], 200), ("Arm", [0, -5, -5], 100), ("Block", [120, 0, 0], 10)] {
            h.app.run("component.activate", json!({"component": "root"})).unwrap();
            h.app.run("component.create", json!({"name": name, "grounded": name == "Frame"})).unwrap();
            h.app.run("solid.box", json!({"length": length, "width": 10, "height": 10, "corner": corner})).unwrap();
        }
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.app
            .run(
                "joint.create",
                json!({"type": "revolute", "name": "Hinge", "flip": true,
            "a": {"occurrence": "Frame", "point": [0,0,0], "z": [0,1,0]},
            "b": {"occurrence": "Arm", "point": [0,0,0], "z": [0,1,0]}}),
            )
            .unwrap();
        h.app.run("motion.study", json!({"name": "Swing", "steps": 10, "keys": [{"joint": "Hinge", "points": [[0, 0], [10, 90]]}]})).unwrap();
        let id = |name: &str| h.app.session.doc.occurrences.iter().find(|o| o.name.starts_with(name)).unwrap().id;
        let (arm, block) = (id("Arm:"), id("Block:"));
        let mass = h.app.run("motion.simulate", json!({"duration": 0.01, "summary_only": true})).unwrap();
        let group = mass["groups"].as_array().unwrap().iter().find(|g| g["occurrences"] == json!([arm])).unwrap();
        (h, arm, block, group["mass_kg"].as_f64().unwrap())
    }

    fn stage(kind: &str, keys: Value) -> (Harness, Value) {
        let mut h = Harness::new();
        for (name, z) in [("Base", -30), ("Stage", -5)] {
            h.app.run("component.activate", json!({"component":"root"})).unwrap();
            h.app.run("component.create", json!({"name":name, "grounded":name=="Base"})).unwrap();
            h.app.run("solid.box", json!({"length":100,"width":40,"height":10,"corner":[-50,-20,z]})).unwrap();
        }
        h.app.run("component.activate", json!({"component":"root"})).unwrap();
        h.app
            .run(
                "joint.create",
                json!({"name":"Axis","type":kind,"flip":true,
            "a":{"occurrence":"Base","point":[0,0,0],"z":[0,0,1],"x":[1,0,0]},
            "b":{"occurrence":"Stage","point":[0,0,0],"z":[0,0,1],"x":[1,0,0]}}),
            )
            .unwrap();
        let study = json!({"name":"Test","steps":100,"keys":keys});
        (h, study)
    }

    fn key(index: usize, from: f64, to: f64) -> Value {
        json!({"joint":"Axis","index":index,"points":[[0,from],[100,to]],"easings":["ease_in_out"]})
    }

    #[test]
    fn browser_motion_round_trips_the_desktop_study_and_rejects_bad_frames() {
        let (h, study) = stage("slider", json!([key(0, 0.0, 10.0)]));
        let inputs = Inputs { generation: 1, seconds: 0.5, gravity: true };
        let mut sc = h.app.session.scratch();
        let (send, receive) = mpsc::channel();
        let progress = Arc::new(Progress::default());
        let mut web = BrowserMotion::new(&sc.doc, &sc.pending_moves, &study, inputs, send.clone(), progress.clone()).unwrap();
        let bytes = web.take_request();
        for n in [0, 3, 4, bytes.len() / 2] {
            assert!(BrowserMotion::run(&bytes[..n]).is_err());
        }
        let reply = BrowserMotion::run(&bytes).unwrap();
        web.finish(Ok(&reply));
        let result = receive.try_recv().unwrap().unwrap();
        let desktop = simulate(&mut sc, &study, inputs).unwrap();
        assert_eq!(result.drives[0].effort, desktop.drives[0].effort);
        assert_eq!(result.drives[0].position, desktop.drives[0].position);
        for i in [0, 128, 256] {
            assert_eq!(result.placements(i), desktop.placements(i));
        }
        let cancelled = BrowserMotion::new(&sc.doc, &sc.pending_moves, &study, inputs, send, progress.clone()).unwrap();
        progress.cancel();
        cancelled.finish(Ok(&reply));
        assert!(receive.try_recv().is_err());
    }

    #[test]
    fn editing_a_running_study_releases_the_slot_and_rejects_late_answers() {
        let inputs = Inputs { generation: 1, seconds: 1.0, gravity: true };
        for changed in
            [Some(Inputs { seconds: 2.0, ..inputs }), Some(Inputs { gravity: false, ..inputs }), Some(Inputs { generation: 2, ..inputs }), None]
        {
            let (send, reply) = mpsc::channel();
            let progress = Arc::new(Progress::default());
            let job = Arc::new(Job { inputs, progress: progress.clone(), started: web_time::Instant::now(), reply: Mutex::new(reply) });
            let mut sim = Simulation { inputs: Some(inputs), job: Some(job), cursor: 15.0, ..Simulation::default() };
            let mut playing = true;
            drop(sim.clone());
            sim.update_inputs(Some(inputs), &mut playing);
            assert!(sim.job.is_some() && !progress.is_cancelled());
            sim.update_inputs(changed, &mut playing);
            assert!(sim.job.is_none() && progress.is_cancelled());
            assert!(send.send(Err("late".to_owned())).is_err());
            assert!(!playing && sim.result.is_none() && sim.cursor == 0.0);
        }
    }

    #[test]
    fn a_driven_angle_keeps_the_turns_in_its_first_key() {
        let (h, study) = stage("revolute", json!([key(0, 450.0, -270.0)]));
        let r = simulate(&mut h.app.session.scratch(), &study, Inputs { generation: 0, seconds: 1.0, gravity: false }).unwrap();
        for (i, s) in r.samples.iter().enumerate() {
            let t = s.time;
            let want = 450.0 - 720.0 * t * t * (3.0 - 2.0 * t);
            assert!((r.drives[0].position[i] - want).abs() < 1e-6, "{t} s: {} vs {want}", r.drives[0].position[i]);
        }
    }

    #[test]
    fn a_lift_reports_the_load_at_start_and_stop() {
        let (mut h, study) = stage("slider", json!([key(0, 0.0, 120.0)]));
        h.app.run("motion.study", study.clone()).unwrap();
        let r = h.app.run("motion.simulate", json!({"study":"Test","duration":1.0,"output_interval":0.25})).unwrap();
        let mass = r["groups"][0]["mass_kg"].as_f64().unwrap();
        for s in r["samples"].as_array().unwrap() {
            let t = s["time"].as_f64().unwrap();
            let force = s["drives"][0]["effort"].as_f64().unwrap();
            let want = mass * (9.80665 + 0.12 * (6.0 - 12.0 * t));
            assert!((force - want).abs() < 1e-8, "{t} s: {force} vs {want} N");
        }
        let r = simulate(&mut h.app.session.scratch(), &study, Inputs { generation: 0, seconds: 1.0, gravity: true }).unwrap();
        assert_eq!(r.drives.len(), 1);
    }

    #[test]
    fn cylindrical_and_planar_axes_keep_their_own_load_position_and_units() {
        use cad_geom::det::DetMath;

        for (kind, keys, targets) in [
            ("cylindrical", json!([key(0, 0.0, -720.0), key(1, 0.0, 80.0)]), vec![-720.0, 80.0]),
            ("planar", json!([key(0, 0.0, 75.0), key(1, 0.0, -35.0), key(2, 0.0, 135.0)]), vec![75.0, -35.0, 135.0]),
        ] {
            let (mut h, study) = stage(kind, keys);
            h.app.run("motion.study", study.clone()).unwrap();
            let id = h.app.session.doc.occurrences.iter().find(|o| o.name.starts_with("Stage:")).unwrap().id;
            let info = h.app.run("motion.simulate", json!({"duration":0.001,"summary_only":true})).unwrap();
            let mass = info["groups"][0]["mass_kg"].as_f64().unwrap();
            let inertia = mass * (0.1 * 0.1 + 0.04 * 0.04) / 12.0;
            let r = simulate(&mut h.app.session.scratch(), &study, Inputs { generation: 0, seconds: 1.0, gravity: true }).unwrap();
            assert_eq!(r.drives.len(), targets.len());
            assert_ne!(r.drives[0].name, r.drives[1].name);
            for (i, s) in r.samples.iter().enumerate() {
                let t = s.time;
                let factor = t * t * (3.0 - 2.0 * t);
                let moves = r.placements(i).unwrap();
                for (k, &end) in targets.iter().enumerate() {
                    let d = &r.drives[k];
                    let spin = if kind == "planar" { k == 2 } else { k == 0 };
                    assert_eq!(d.angular, spin);
                    let pos = end * factor;
                    let acc = end * (6.0 - 12.0 * t);
                    let want = if spin { inertia * acc.to_radians() } else { mass * (acc / 1000.0 + if kind == "planar" { 0.0 } else { 9.80665 }) };
                    assert!((d.effort[i] - want).abs() < 1e-8, "{kind} axis {k} at {t} s");
                    assert!((d.position[i] - pos).abs() < 1e-6);
                    let velocity = end * 6.0 * t * (1.0 - t);
                    let power = want * if spin { velocity.to_radians() } else { velocity / 1000.0 };
                    assert!((s.drives[k].velocity - velocity).abs() < 1e-6);
                    assert!((s.drives[k].power_w - power).abs() < 1e-8);
                    if spin {
                        assert!((moves[&id][0][0] - pos.to_radians().det_cos()).abs() < 1e-6);
                    } else {
                        let axis = if kind == "planar" { k } else { 2 };
                        assert!((moves[&id][3][axis] - pos).abs() < 1e-6);
                    }
                }
            }
        }
    }

    #[test]
    fn a_drive_clipped_at_a_limit_warns_that_the_plot_excludes_impulses() {
        let (mut h, study) = stage("slider", json!([key(0, 0.0, 120.0)]));
        h.app.run("joint.limits", json!({"joint":"Axis","min":-5.0,"max":70.0})).unwrap();
        let inputs = Inputs { generation: 0, seconds: 1.0, gravity: true };
        let r = simulate(&mut h.app.session.scratch(), &study, inputs).unwrap();
        assert!(r.warnings.iter().any(|w| w == tr!("motion.sim_stop")));
        let last = &r.samples.last().unwrap().drives[0];
        assert!((r.drives[0].position.last().unwrap() - 70.0).abs() < 1e-6);
        assert!(last.effort > 0.0 && last.velocity.abs() < 1e-8 && last.power_w.abs() < 1e-8);
        let short = json!({"name":"Short","steps":100,"keys":[key(0,0.0,60.0)]});
        let r = simulate(&mut h.app.session.scratch(), &short, inputs).unwrap();
        assert!(!r.warnings.iter().any(|w| w == tr!("motion.sim_stop")));
    }

    #[test]
    fn a_slider_study_exposes_force_and_applies_its_damping() {
        let (mut h, study) = stage("slider", json!([key(0, 0.0, 100.0)]));
        h.app.run("joint.dynamics", json!({"joint":"Axis","damping":2.0})).unwrap();
        h.app.run("motion.study", study.clone()).unwrap();
        let r = simulate(&mut h.app.session.scratch(), &study, Inputs { generation: 0, seconds: 1.0, gravity: false }).unwrap();
        // Midpoint speed is 150 mm/s, acceleration zero. Damping is in N·s/m.
        assert!(!r.drives[0].angular);
        assert!((r.drives[0].effort[128] - 0.3).abs() < 1e-8);
        let opened = h.call("ui.start", json!({"command":"motion.study","params":{"study":"Test"}}));
        assert_eq!(opened["ok"], true, "{opened}");
        h.frames(4);
        h.step(&json!({"widget":"Motor force"})).unwrap();
        h.frames(2);
        assert!(simulation(&h).active);
    }

    #[test]
    fn unsupported_tracks_and_contacts_do_not_leave_a_partial_plot() {
        let (mut h, _, _, _) = arm();
        h.app
            .run(
                "joint.create",
                json!({"name":"Ball","type":"ball","flip":true,
          "a":{"occurrence":"Frame","point":[120,0,0],"z":[0,0,1]},
          "b":{"occurrence":"Block","point":[120,0,0],"z":[0,0,1]}}),
            )
            .unwrap();
        let mut study =
            json!({"name":"Mixed","steps":10,"keys":[{"joint":"Hinge","points":[[0,0],[10,10]]},{"joint":"Ball","points":[[0,0],[10,20]]}]});
        let inputs = Inputs { generation: 0, seconds: 1.0, gravity: true };
        let err = simulate(&mut h.app.session.scratch(), &study, inputs).unwrap_err();
        assert_eq!(err, tr!("motion.sim_incomplete"));
        study["keys"].as_array_mut().unwrap().pop();
        h.app.run("contact.create", json!({"occurrences":["Arm","Block"]})).unwrap();
        h.app.run("contact.enable_sets", json!({})).unwrap();
        assert_eq!(simulate(&mut h.app.session.scratch(), &study, inputs).unwrap_err(), tr!("motion.sim_contact"));
    }

    #[test]
    fn fast_rotations_get_more_samples_or_an_explicit_error() {
        let (mut h, study) = stage("revolute", json!([key(0, 0.0, 3600.0)]));
        h.app.run("motion.study", study).unwrap();
        let doc = &h.app.session.doc;
        let mut m = doc.assembly.studies[0].clone();
        assert_eq!(intervals(doc, &m).unwrap(), 1024);
        m.keys[0].points[1].0 = 0.1;
        assert_eq!(intervals(doc, &m).unwrap_err(), tr!("motion.sim_resolution"));
        assert_ne!(readout(0.000001), "0");
    }

    fn simulation(h: &Harness) -> &Simulation {
        let Some(Kind::Motion(Mo::MotionStudy { analysis, .. })) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("no study") };
        &analysis.simulation
    }

    #[test]
    fn a_study_drive_can_be_simulated_without_gravity() {
        let (h, _, block, _) = arm();
        let mut sc = h.app.session.scratch();
        let study = json!({"name":"Level", "steps":10, "keys":[{"joint":"Hinge","points":[[0,0],[10,90]]}]});
        let r = simulate(&mut sc, &study, Inputs { generation: 1, seconds: 2.0, gravity: false }).unwrap();
        let mid = INTERVALS as usize / 2;
        assert_eq!(r.samples[mid].time, 1.0);
        assert!((r.drives[0].position[mid] - 45.0).abs() < 1e-6);
        assert!(r.drives[0].effort[mid].abs() < 1e-6);
        assert!(r.placements(mid).unwrap()[&block][3][2].abs() < 1e-7);
        assert_eq!(h.app.session.doc.assembly.studies.len(), 1);
    }

    #[test]
    fn long_simulation_stops_on_edit_on_the_operations_x_and_on_close() {
        let (mut h, _, _, _) = arm();
        let duration = |h: &mut Harness, value: &str| {
            let Some(Kind::Motion(Mo::MotionStudy { analysis, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("no study") };
            analysis.simulation.duration = value.to_owned();
            h.frames(2);
        };
        let start = |h: &mut Harness| {
            h.step(&json!({"widget":"Run simulation"})).unwrap();
            let job = simulation(h).job.as_ref().expect("started");
            Arc::downgrade(&job.progress)
        };
        let stopped = |progress: std::sync::Weak<Progress>| {
            // The thread keeps a strong reference during the entire solve.
            let began = std::time::Instant::now();
            while progress.upgrade().is_some() && began.elapsed() < std::time::Duration::from_secs(10) {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert!(progress.upgrade().is_none(), "simulation thread did not exit");
        };
        h.call("ui.resize", json!({"width":1280,"height":720}));
        h.call("ui.start", json!({"command":"motion.study","params":{"study":"Swing"}}));
        h.frames(4);
        h.step(&json!({"widget":"Motor torque"})).unwrap();
        h.frames(3);
        duration(&mut h, "600");
        let first = start(&mut h);
        duration(&mut h, "610");
        assert!(simulation(&h).job.is_none() && simulation(&h).result.is_none());
        let second = start(&mut h);
        stopped(first);
        std::thread::sleep(crate::motion_study_job::SHOWN_AFTER);
        h.frame();
        crate::operations::cancel(&mut h.app, crate::motion_study_job::KEY).unwrap();
        h.frames(2);
        assert!(simulation(&h).job.is_none() && simulation(&h).result.is_none());
        stopped(second);
        let last = start(&mut h);
        crate::dialogs::cancel(&mut h.app);
        stopped(last);
    }

    #[test]
    fn torque_chart_seeks_the_solved_frame_and_restores_the_design() {
        let (mut h, arm, block, mass) = arm();
        let doc = h.app.session.doc.clone();
        let old_moves = h.app.session.pending_moves.clone();
        h.call("ui.resize", json!({"width": 1280, "height": 720}));
        let opened = h.call("ui.start", json!({"command": "motion.study", "params": {"study": "Swing"}}));
        assert_eq!(opened["ok"], true, "{opened}");
        h.frames(4);
        let picks = h.app.dialog.as_ref().unwrap().inputs.clone();
        h.step(&json!({"widget": "Motor torque"})).unwrap();
        h.frames(3);
        assert!(simulation(&h).active);
        assert!(h.app.dialog.as_ref().unwrap().inputs.is_empty());
        h.step(&json!({"widget": "Run simulation"})).unwrap();
        let began = std::time::Instant::now();
        while simulation(&h).job.is_some() && began.elapsed() < std::time::Duration::from_secs(60) {
            std::thread::sleep(std::time::Duration::from_millis(2));
            h.frame();
        }
        h.frames(4);
        let results = simulation(&h).result.as_ref().expect("ran the study").as_ref().unwrap();
        let drive = &results.drives[0];
        let mid = INTERVALS as usize / 2;
        // A linear drive takes exactly the torque that opposes gravity, m g L cos(45°).
        assert!((drive.effort[mid] + mass * 9.80665 * 0.05 * std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-5);
        assert!((drive.position[mid] - 45.0).abs() < 1e-6);
        for _ in 0..16 {
            let viewport = rect_of("dialog:body:viewport").unwrap();
            let chart = rect_of("motion:chart").unwrap();
            if viewport.contains(chart.center()) {
                break;
            }
            h.call("ui.scroll", json!({"x":viewport.center().x,"y":viewport.center().y,"delta":-110}));
            h.frames(6);
        }
        let chart = rect_of("motion:chart").unwrap();
        h.step(&json!({"click": [chart.center().x, chart.center().y]})).unwrap();
        h.frames(2);
        assert_eq!(simulation(&h).cursor, mid as f64);
        let placed = &h.app.session.pending_moves;
        assert!((placed[&arm][0][2] + std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-6);
        assert!((placed[&block][3][2] + 0.5 * 9806.65 * 0.5 * 0.5).abs() < 1e-6);
        h.step(&json!({"widget":"Go to peak torque"})).unwrap();
        h.frames(2);
        assert_eq!(simulation(&h).cursor, 0.0);
        assert!(h.app.session.pending_moves[&block][3][2].abs() < 1e-7);
        // The player advances the simulation clock, independently of the ten keyed steps.
        let Some(Kind::Motion(Mo::MotionStudy { playing, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("no study") };
        *playing = true;
        h.frames(30);
        let at = simulation(&h).cursor.round();
        assert!((at - mid as f64).abs() <= 1.0, "half a second at 1x, sample {at}");
        let time = at / f64::from(INTERVALS);
        assert!((h.app.session.pending_moves[&block][3][2] + 0.5 * 9806.65 * time * time).abs() < 1e-6);
        h.call("ui.resize", json!({"width": 900, "height": 580}));
        h.frames(3);
        h.step(&json!({"widget": "Gravity (−Z)"})).unwrap();
        h.frames(2);
        assert!(simulation(&h).result.is_none(), "old torque discarded on a change of gravity");
        assert_eq!(old_moves, h.app.session.pending_moves);
        h.step(&json!({"widget":"Motor torque"})).unwrap();
        h.frames(3);
        assert!(!simulation(&h).active);
        assert_eq!(h.app.dialog.as_ref().unwrap().inputs, picks);
        crate::dialogs::cancel(&mut h.app);
        assert!(Arc::ptr_eq(&doc, &h.app.session.doc));
        assert_eq!(old_moves, h.app.session.pending_moves);
    }
}
