//! Assembly motion dialogs: Contact Sets, Motion Study (keyframes on a timeline with playback),
//! Exploded View (a scale slider) and Configurations (a table of rows with Activate). What they
//! show while open (a study's pose, an explosion) is display only: pending occurrence moves,
//! computed on a scratch copy of the design and put back when the dialog closes.

use std::collections::BTreeMap;
use std::sync::Arc;

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::doc::joints::{JointKind, PlacedPose};
use solidcraft_engine::doc::{Document, Mat, Model, ModelState};
use solidcraft_engine::{AutomaticExplode, Session};
use solidcraft_ui_intent::form::CardDelete;

use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::dialogs::{Dialog, Kind};
use crate::selection::{BODIES, SelInput};
use crate::tool_form::{Control, Field, Numeric};
#[cfg(test)]
use solidcraft_theme::Tokens;

#[path = "configurations_ui.rs"]
mod configurations_ui;
use configurations_ui::configurations_rows;

#[path = "configuration_rules_ui.rs"]
pub(crate) mod configuration_rules_ui;
#[path = "dialogs_motion_plot.rs"]
pub mod plot;

/// One keyed value of a motion study: a joint's value (index) at steps.
#[derive(Clone, Debug)]
pub struct Track {
    card: crate::tool_form::draft_id::DraftId,
    /// Stable document identity; the chooser's position can change while the editor is open.
    pub joint: u64,
    pub index: usize,
    /// (step, value expression), in step order.
    pub points: Vec<(u32, String)>,
    /// Per-segment easing preserved across dialog edits.
    pub easings: Vec<solidcraft_engine::doc::motion::StudyEasing>,
    /// Per-segment `step`/`t` formulas preserved across dialog edits.
    pub curves: Vec<Option<String>>,
    /// Each target keeps its key values and timing rather than changing the units of existing keys.
    drafts: BTreeMap<(u64, usize), KeyDraft>,
}

// Dialog identity is transient. Track comparisons concern only editable motion data.
impl PartialEq for Track {
    fn eq(&self, other: &Self) -> bool {
        (self.joint, self.index, &self.points, &self.easings, &self.curves, &self.drafts)
            == (other.joint, other.index, &other.points, &other.easings, &other.curves, &other.drafts)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
struct KeyDraft {
    points: Vec<(u32, String)>,
    easings: Vec<solidcraft_engine::doc::motion::StudyEasing>,
    curves: Vec<Option<String>>,
}

impl Track {
    pub(crate) fn length_fields(&mut self, doc: &solidcraft_engine::doc::Document) -> Vec<&mut String> {
        let mut fields = Vec::new();
        for ((joint, index), points) in std::iter::once(((self.joint, self.index), &mut self.points))
            .chain(self.drafts.iter_mut().map(|(target, draft)| (*target, &mut draft.points)))
        {
            if doc.joint(joint).is_some_and(|j| !j.kind.is_angle(index)) {
                fields.extend(points.iter_mut().map(|(_, value)| value));
            }
        }
        fields
    }

    fn select_target(&mut self, joint: u64, index: usize) {
        if (self.joint, self.index) == (joint, index) {
            return;
        }
        self.drafts.insert(
            (self.joint, self.index),
            KeyDraft {
                points: std::mem::take(&mut self.points),
                easings: std::mem::take(&mut self.easings),
                curves: std::mem::take(&mut self.curves),
            },
        );
        let keys = self.drafts.remove(&(joint, index)).unwrap_or_default();
        (self.joint, self.index, self.points, self.easings, self.curves) = (joint, index, keys.points, keys.easings, keys.curves);
    }

    /// Insert a key at `step`, shifting `easings` and `curves` so subsequent segments keep their
    /// timing metadata. No-op when `step` already exists.
    pub fn insert_point(&mut self, step: u32, value: String) {
        if self.points.iter().any(|(s, _)| *s == step) {
            return;
        }
        let old_segs = self.points.len().saturating_sub(1);
        let idx = self.points.partition_point(|(s, _)| *s < step);
        let new_segs = self.points.len(); // points.len() + 1 - 1 after insertion
        if !self.easings.is_empty() {
            self.easings.resize(old_segs, solidcraft_engine::doc::motion::StudyEasing::Linear);
            if idx == 0 {
                self.easings.insert(0, solidcraft_engine::doc::motion::StudyEasing::Linear);
            } else if idx < self.points.len() {
                let inherited = self.easings[idx - 1];
                self.easings.insert(idx, inherited);
            } else {
                self.easings.resize(new_segs, solidcraft_engine::doc::motion::StudyEasing::Linear);
            }
        }
        if !self.curves.is_empty() {
            self.curves.resize(old_segs, None);
            if idx == 0 {
                self.curves.insert(0, None);
            } else if idx < self.points.len() {
                self.curves.insert(idx, None);
            } else {
                self.curves.resize(new_segs, None);
            }
        }
        self.points.insert(idx, (step, value));
    }

    /// Remove the key at `step`, dropping the adjacent segment entry so remaining segments keep
    /// their timing metadata.
    pub fn remove_point(&mut self, step: u32) {
        let Some(idx) = self.points.iter().position(|(s, _)| *s == step) else {
            return;
        };
        let old_segs = self.points.len().saturating_sub(1);
        self.points.remove(idx);
        let new_segs = self.points.len().saturating_sub(1);
        if new_segs == 0 {
            self.easings.clear();
            self.curves.clear();
            return;
        }
        let seg = idx.min(old_segs.saturating_sub(1));
        if !self.easings.is_empty() {
            self.easings.resize(old_segs, solidcraft_engine::doc::motion::StudyEasing::Linear);
            self.easings.remove(seg);
        }
        if !self.curves.is_empty() {
            self.curves.resize(old_segs, None);
            self.curves.remove(seg);
        }
    }
}

#[derive(Clone, Debug)]
pub enum Mo {
    ContactSet {
        name: String,
        /// The last collision check.
        check: Option<Value>,
        /// Opened by Edit Contact Set (#29458): the sets that exist, with no name or components
        /// for a new one.
        edit: bool,
    },
    MotionStudy {
        name: String,
        /// Editing this study (its id).
        study: Option<String>,
        steps: String,
        tracks: Vec<Track>,
        configs: Vec<solidcraft_engine::doc::motion::StudyConfigKey>,
        params: Vec<solidcraft_engine::doc::motion::StudyParamKey>,
        step: f64,
        playing: bool,
        /// Playback starts over at the end (else it stops there).
        looping: bool,
        /// Playback speed (index into `SPEEDS`).
        speed: usize,
        /// The step the shown pose is for (and its revision).
        shown: Option<(u64, u64)>,
        saved: Option<BTreeMap<u64, Mat>>,
        error: Option<String>,
        /// The chart and the collision check by the timeline.
        analysis: Box<plot::Analysis>,
        /// Display-only model/world cache for configuration and parameter keyframes.
        preview: Box<StudyPreview>,
    },
    Explode {
        name: String,
        scale: f64,
        preview: Option<Box<ExplodePreview>>,
        saved: Option<BTreeMap<u64, Mat>>,
        /// The exploded view's placements shown before the dialog showed anything.
        shown: Option<BTreeMap<u64, Mat>>,
        error: Option<String>,
    },
    Configurations {
        new_row: String,
        error: Option<String>,
        rule_editor: Box<configuration_rules_ui::Editor>,
    },
}

#[derive(Clone, Debug)]
pub struct ExplodePreview {
    doc: Arc<Document>,
    model: Arc<ModelState>,
    layout: Option<AutomaticExplode>,
    attempted_scale: Option<u64>,
}

type ModelStateKey = (Option<String>, Vec<(String, String)>);
const MAX_PREVIEW_STATES: usize = 16;

/// Display-only cache for studies with configuration or parameter keyframes: rebuilt once per
/// distinct `(active_config, active_params)` state while joint keyframes scrub over it.
#[derive(Clone, Debug, Default)]
pub struct StudyPreview {
    base_doc: Option<Arc<Document>>,
    base_model: Option<Arc<ModelState>>,
    base_token: Option<u64>,
    states: BTreeMap<ModelStateKey, (Arc<Document>, Model)>,
    /// Those of `states` whose own weld beads are being built beside the window: until they land their joints hold what the
    /// design's welds do (H15).
    own_beads: BTreeMap<ModelStateKey, crate::motion_study_job::Beside<(Arc<Document>, Model)>>,
    shown: Option<StudyFrame>,
    /// Steps shown as frames of a drag ([`began_on`]): the design and world the first was shown
    /// over, with the moves not captured then.
    frames: Option<StudyFrames>,
    /// The scratch copy steps are played on, the study made on it ([`study_start`]).
    copy: Option<StudyCopy>,
    /// The step solving beside the window ([`crate::motion_study_job`]): the pose shown stays
    /// until its answer lands.
    pub(crate) solving: Option<Arc<crate::motion_study_job::Solve>>,
    /// The step and study key a person stopped solving (the operations row's X): not solved
    /// again by itself until the step, the keys or the design change.
    stopped: Option<(u64, u64)>,
}

/// A scratch copy of the design with the study made on it, for the study's parameters of one
/// generation ([`study_params_now`]): making the study on a copy pins names, checks patterns
/// and refreshes the design, a sixth of each frame while a large assembly's study played, so
/// each step plays on a copy of this one instead.
#[derive(Clone)]
struct StudyCopy {
    design: Arc<Document>,
    model: Arc<ModelState>,
    pending: BTreeMap<u64, Mat>,
    generation: u64,
    session: Arc<Session>,
    study: Value,
    /// The pose the last step solved left, for a nearer step to start from
    /// ([`solidcraft_engine::study_step_copy`]).
    warm: Option<solidcraft_engine::WarmStart>,
    /// The steps played on this copy from the shown one on, filled ahead of the dialog by a
    /// `study poses` thread while any clone of the copy is kept ([`fill_step_poses`]).
    poses: Arc<StepPoses>,
}

/// A step as played on a [`StudyCopy`]: the occurrences it places otherwise than the design the
/// copy was made of, and the poses shown in place of that design's own (`None`: its own).
type StepPose = (Vec<(u64, Mat)>, Option<Vec<PlacedPose>>);

/// How many steps, from the shown one on, a study copy's list holds ([`StepPoses`]).
const STEPS_AHEAD: u32 = 256;

/// The steps of one study copy played so far, by step: at most `ahead` of them, from the shown
/// step on and round past the last step to the first, so a long study on a large assembly holds
/// a window of its steps rather than all of them. While the study plays, its thread plays the
/// window's steps ([`fill_step_poses`]) and waits while they are all listed; it ends when play
/// stops.
struct StepPoses {
    listed: std::sync::Mutex<ListedSteps>,
    /// Told when the shown step moves or play stops, to wake the thread.
    shown_moved: std::sync::Condvar,
    /// The study's steps, `0..steps`.
    steps: u32,
    ahead: u32,
}

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
struct ListedSteps {
    shown: u32,
    /// The study plays: the thread may play steps ahead.
    playing: bool,
    /// A thread plays the window's steps (or has stopped at a step it failed to play).
    filling: bool,
    poses: BTreeMap<u32, Arc<StepPose>>,
    /// Where the thread's last step left the copy, for the dialog's next step to start from when
    /// it is nearer than the dialog's own ([`nearer`]).
    warm: Option<solidcraft_engine::WarmStart>,
}

/// What a study copy's thread does next ([`StepPoses::next`]).
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, PartialEq)]
enum Next {
    Play(u32),
    /// The window is full: look again.
    Wait,
    /// Play stopped: end the thread.
    Stop,
}

impl StepPoses {
    fn new(total: u32, ahead: u32, shown: u32) -> Self {
        let listed = ListedSteps { shown, playing: false, filling: false, poses: BTreeMap::new(), warm: None };
        Self { listed: std::sync::Mutex::new(listed), shown_moved: std::sync::Condvar::new(), steps: total.saturating_add(1), ahead }
    }

    fn listed(&self) -> std::sync::MutexGuard<'_, ListedSteps> {
        self.listed.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Whether `step` is in the window that starts at `shown`.
    fn in_window(&self, shown: u32, step: u32) -> bool {
        let n = u64::from(self.steps);
        (u64::from(step) + n - u64::from(shown)) % n < u64::from(self.ahead)
    }

    #[cfg(test)]
    fn get(&self, step: u32) -> Option<Arc<StepPose>> {
        self.listed().poses.get(&step).cloned()
    }

    /// The listed pose of `step`, made the shown step: the window moves to it and lets the
    /// steps outside it go.
    fn show(&self, step: u32) -> Option<Arc<StepPose>> {
        let mut listed = self.listed();
        if listed.shown != step {
            listed.shown = step;
            listed.poses.retain(|s, _| self.in_window(step, *s));
            self.shown_moved.notify_all();
        }
        listed.poses.get(&step).cloned()
    }

    /// List `pose` of `step` if the step is in the window.
    fn put(&self, step: u32, pose: StepPose) -> Arc<StepPose> {
        let pose = Arc::new(pose);
        let mut listed = self.listed();
        if self.in_window(listed.shown, step) {
            listed.poses.insert(step, pose.clone());
        }
        pose
    }

    /// Whether the study plays; `true` when a thread must start to play its steps ahead.
    #[cfg(not(target_arch = "wasm32"))]
    fn set_playing(&self, playing: bool) -> bool {
        let mut listed = self.listed();
        if listed.playing != playing {
            listed.playing = playing;
            self.shown_moved.notify_all();
        }
        let start = playing && !listed.filling;
        listed.filling |= start;
        start
    }

    /// What the thread does next: play the first step of the window not listed yet, or, when
    /// they all are, wait up to `wait` for the shown step to move; stop when play has stopped.
    #[cfg(not(target_arch = "wasm32"))]
    fn next(&self, wait: std::time::Duration) -> Next {
        let missing = |l: &ListedSteps| {
            (0..self.ahead.min(self.steps))
                .map(|i| ((u64::from(l.shown) + u64::from(i)) % u64::from(self.steps)) as u32)
                .find(|s| !l.poses.contains_key(s))
        };
        let mut listed = self.listed();
        if listed.playing
            && let Some(step) = missing(&listed)
        {
            return Next::Play(step);
        }
        if listed.playing {
            listed = self.shown_moved.wait_timeout(listed, wait).unwrap_or_else(std::sync::PoisonError::into_inner).0;
        }
        if !listed.playing {
            listed.filling = false;
            return Next::Stop;
        }
        missing(&listed).map_or(Next::Wait, Next::Play)
    }
}

/// A step as `posed` shows it over `design`: the occurrences it places otherwise, and its poses
/// when they are not the design's own.
fn step_pose(design: &Document, posed: &Document) -> StepPose {
    let was: std::collections::HashMap<u64, Mat> = design.occurrences.iter().map(|o| (o.id, o.transform)).collect();
    let placed = posed.occurrences.iter().filter(|o| was.get(&o.id) != Some(&o.transform)).map(|o| (o.id, o.transform)).collect();
    let shown = &posed.assembly.poses;
    (placed, (shown != &design.assembly.poses).then(|| shown.clone()))
}

/// `pose` as the preview shows it: its placements over `base`, the moves shown before the dialog
/// showed a pose of its own. Not over the pose it showed last: a part this pose puts back where
/// the design has it would stay where that pose left it (#13511).
fn over(base: &BTreeMap<u64, Mat>, pose: &StepPose) -> StudyPose {
    let mut moves = base.clone();
    moves.extend(pose.0.iter().copied());
    (moves, pose.1.clone())
}

/// Play `step` of `study` on the copy `session`, made of `design`, from `warm` when it may stand
/// in for the design ([`solidcraft_engine::study_step_copy`]); with where the step leaves the
/// copy, for the next step to start from.
fn play_step(
    design: &Document,
    session: &Session,
    study: &Value,
    step: u32,
    warm: Option<&solidcraft_engine::WarmStart>,
) -> Result<(StepPose, Option<solidcraft_engine::WarmStart>), String> {
    let mut sc = solidcraft_engine::study_step_copy(session, study, f64::from(step), warm);
    let reply = sc.execute("motion.play", &json!({"study": study, "step": step})).map_err(|e| e.to_string())?;
    let next = solidcraft_engine::warm_start_after(session, study, f64::from(step), &sc, &reply);
    Ok((step_pose(design, &sc.doc), next))
}

/// Of the warm starts `a` and `b`, the one posed nearer `step`.
fn nearer<'a>(
    a: Option<&'a solidcraft_engine::WarmStart>,
    b: Option<&'a solidcraft_engine::WarmStart>,
    step: u32,
) -> Option<&'a solidcraft_engine::WarmStart> {
    let off = |w: &solidcraft_engine::WarmStart| (w.step() - f64::from(step)).abs();
    match (a, b) {
        (Some(a), Some(b)) => Some(if off(b) < off(a) { b } else { a }),
        (a, b) => a.or(b),
    }
}

/// While the study plays, play the steps of the copy's study in its list's window on a thread, so
/// that a playing study finds its steps made. Each step starts where the one before left the copy,
/// as the dialog's own do (the first from where the dialog's last step left it). The thread ends when play stops (it starts again
/// when play does), when the copy goes (a new generation of the study's parameters, another
/// design or other pending moves) and when a step fails to play: the dialog then plays each step
/// itself and shows why it fails.
#[cfg(not(target_arch = "wasm32"))]
fn fill_step_poses(copy: &StudyCopy, playing: bool) {
    if !copy.poses.set_playing(playing) {
        return;
    }
    let poses = Arc::downgrade(&copy.poses);
    let (design, session, study) = (copy.design.clone(), copy.session.clone(), copy.study.clone());
    let mut warm = {
        let listed = copy.poses.listed();
        nearer(copy.warm.as_ref(), listed.warm.as_ref(), listed.shown).cloned()
    };
    let _ = solidcraft_engine::kernel::kernel_thread("study poses").spawn(move || {
        loop {
            let Some(made) = poses.upgrade() else { return };
            let step = match made.next(std::time::Duration::from_millis(100)) {
                Next::Play(step) => step,
                Next::Wait => continue,
                Next::Stop => return,
            };
            drop(made);
            let Ok((pose, next)) = play_step(&design, &session, &study, step, warm.as_ref()) else { return };
            warm = next;
            let Some(made) = poses.upgrade() else { return };
            made.put(step, pose);
            made.listed().warm.clone_from(&warm);
        }
    });
}

impl std::fmt::Debug for StudyCopy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StudyCopy").field("generation", &self.generation).field("study", &self.study).finish_non_exhaustive()
    }
}

/// The design and world a study's steps are shown over as frames of a drag (`Session::drag_preview`):
/// the viewport keeps drawing that world and moves the parts a step moves on the GPU
/// (`viewport_joint_motions.rs`), so a step places, builds and uploads no body.
#[derive(Clone, Debug)]
struct StudyFrames {
    design: Arc<Document>,
    world: Arc<ModelState>,
    pending: BTreeMap<u64, Mat>,
}

#[derive(Clone, Debug)]
struct StudyFrame {
    doc: Arc<Document>,
    world: Arc<ModelState>,
    routes: Vec<(String, Vec<Vec3>)>,
}

fn shown_study_frame(app: &SolveApp) -> Option<&StudyFrame> {
    let Kind::Motion(Mo::MotionStudy { preview, .. }) = &app.dialog.as_ref()?.kind else { return None };
    preview.shown.as_ref()
}

impl StudyPreview {
    /// Take up the states whose own weld beads are there now; one that failed stays as it is shown. True: the pose is to be
    /// worked out again.
    fn take_own_beads(&mut self) -> bool {
        let mut landed = Vec::new();
        self.own_beads.retain(|key, slot| {
            let answer = slot.lock().ok().and_then(|mut slot| slot.take());
            let waits = answer.is_none();
            landed.extend(answer.map(|answer| (key.clone(), answer)));
            waits
        });
        let mut changed = false;
        for (key, answer) in landed {
            if let (Ok(state), Some(shown)) = (answer, self.states.get_mut(&key)) {
                (*shown, changed) = (state, true);
            }
        }
        changed
    }

    fn clear_shown(&mut self) -> bool {
        self.shown.take().is_some()
    }

    fn clear(&mut self) -> bool {
        self.base_doc = None;
        self.base_model = None;
        self.base_token = None;
        self.states.clear();
        self.own_beads.clear();
        self.copy = None;
        self.solving = None;
        self.stopped = None;
        self.clear_shown()
    }
}

/// The placed world shown by the open Motion Study dialog when it previews configuration or
/// parameter keyframes, `None` when the viewport should draw the live session.
pub(crate) fn preview_world(app: &SolveApp) -> Option<Arc<ModelState>> {
    shown_study_frame(app).map(|frame| frame.world.clone())
}

/// The design, world and uncaptured moves the open study's steps are shown over as frames of a
/// drag, while they are (see [`StudyFrames`]).
pub(crate) fn began_on(app: &SolveApp) -> Option<(&Arc<Document>, &Arc<ModelState>, &BTreeMap<u64, Mat>)> {
    let Some(Kind::Motion(Mo::MotionStudy { preview, .. })) = app.dialog.as_ref().map(|d| &d.kind) else {
        return None;
    };
    preview.frames.as_ref().map(|f| (&f.design, &f.world, &f.pending))
}

/// Stop showing steps as frames of a drag: the frame shown goes with them.
fn end_frames(app: &mut SolveApp, preview: &mut StudyPreview) {
    if let Some(f) = preview.frames.take() {
        if app.session.drag_preview.as_ref().is_some_and(|p| Arc::ptr_eq(&p.design, &f.design)) {
            app.session.drag_preview = None;
        }
        app.session.revision += 1;
    }
}

/// Show a step's occurrence moves `m` (over the moves shown before the dialog) as a frame of a
/// drag over the world shown before it, when that world can be placed. False: show them as
/// uncaptured moves instead.
fn show_as_frame(app: &mut SolveApp, saved: &mut Option<BTreeMap<u64, Mat>>, preview: &mut StudyPreview, m: &BTreeMap<u64, Mat>) -> bool {
    if app.viewport.gpu.is_none() {
        return false;
    }
    // Back to the moves from before the dialog showed anything: the frames are over them.
    restore(app, saved);
    let current = preview.frames.as_ref().is_some_and(|f| Arc::ptr_eq(&f.design, &app.session.doc) && f.pending == app.session.pending_moves);
    if !current {
        end_frames(app, preview);
        if app.session.drag_preview.is_some() {
            return false;
        }
        let Ok(world) = app.session.world_state() else { return false };
        preview.frames = Some(StudyFrames { design: app.session.doc.clone(), world, pending: app.session.pending_moves.clone() });
    }
    let base = &app.session.pending_moves;
    let moves = m.iter().filter(|(o, t)| base.get(o) != Some(t)).map(|(o, t)| (*o, *t)).collect();
    app.session.drag_preview = Some(solidcraft_engine::DragPreview { design: app.session.doc.clone(), moves });
    true
}

/// Stop the step `mo` is solving, and its playback (see [`crate::motion_study_job::cancel`]).
pub(crate) fn stop_solving(mo: &mut Mo) -> bool {
    let Mo::MotionStudy { preview, playing, step, .. } = mo else { return false };
    let Some(job) = preview.solving.take() else { return false };
    job.cancel();
    preview.stopped = Some((step.round().max(0.0) as u64, job.key));
    *playing = false;
    true
}

/// The open Motion Study dialog is playing its study: nothing under the pointer lights up then,
/// as during a joint drag, so each step picks nothing from the moved parts.
pub(crate) fn playing(app: &SolveApp) -> bool {
    matches!(app.dialog.as_ref().map(|d| &d.kind), Some(Kind::Motion(Mo::MotionStudy { playing: true, .. })))
}

/// The document matching [`preview_world`] for appearance and scene-key lookups.
pub(crate) fn preview_doc(app: &SolveApp) -> Option<Arc<Document>> {
    shown_study_frame(app).map(|frame| frame.doc.clone())
}

/// The routes of this same frame, including an empty set when an anchor cannot resolve.
pub(crate) fn preview_routes(app: &SolveApp) -> Option<&[(String, Vec<Vec3>)]> {
    shown_study_frame(app).map(|frame| frame.routes.as_slice())
}

impl Mo {
    pub fn title(&self) -> &'static str {
        match self {
            Mo::ContactSet { .. } => "CONTACT SET",
            Mo::MotionStudy { study: Some(_), .. } => "EDIT MOTION STUDY",
            Mo::MotionStudy { .. } => "MOTION STUDY",
            Mo::Explode { .. } => "EXPLODED VIEW",
            Mo::Configurations { .. } => "CONFIGURATIONS",
        }
    }

    /// A dialog with a table of cells, which own Enter.
    pub fn wide(&self) -> bool {
        matches!(self, Mo::Configurations { .. } | Mo::MotionStudy { .. })
    }

    /// The dialog shows a table now, so its card takes the wide form: the configurations always,
    /// a motion study once it has a key. A study with no key yet has no table and keeps a card's
    /// width, so it does not cover the model it is about to move (#31525).
    pub fn shows_table(&self) -> bool {
        match self {
            Mo::Configurations { .. } => true,
            Mo::MotionStudy { tracks, configs, params, .. } => !(tracks.is_empty() && configs.is_empty() && params.is_empty()),
            _ => false,
        }
    }
}

/// The dialog for a motion command.
pub fn start(app: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    let n = |prefix: &str, list: &str| -> String {
        let taken: Vec<String> = app
            .session
            .scratch()
            .execute(list, &json!({}))
            .ok()
            .and_then(|v| v.as_object().and_then(|o| o.values().find_map(|x| x.as_array().cloned())))
            .unwrap_or_default()
            .iter()
            .filter_map(|x| x.get("name").and_then(Value::as_str).map(str::to_string))
            .collect();
        (1..).map(|k| format!("{prefix}{k}")).find(|c| !taken.contains(c)).unwrap_or_default()
    };
    let (mo, inputs) = match id {
        "contact.create" => {
            (Mo::ContactSet { name: n("Contact Set", "contact.list"), check: None, edit: false }, vec![SelInput::new("Components", BODIES, true)])
        }
        // (#29458: `contact.edit` needs the set it edits; from the ribbon it opens the list of
        // sets, whose rows run it with their set)
        "contact.edit" => (Mo::ContactSet { name: String::new(), check: None, edit: true }, Vec::new()),
        "motion.study" => (
            Mo::MotionStudy {
                name: n("Motion Study", "motion.list"),
                study: None,
                steps: "100".into(),
                tracks: Vec::new(),
                configs: Vec::new(),
                params: Vec::new(),
                step: 0.0,
                playing: false,
                looping: true,
                speed: 2,
                shown: None,
                saved: None,
                error: None,
                analysis: Box::default(),
                preview: Box::default(),
            },
            // A point to plot, and the parts to check for collisions (each optional).
            vec![SelInput::joint_origin("Point"), SelInput::new("Components", BODIES, true), SelInput::new("Against", BODIES, true)],
        ),
        "explode.create" => {
            (Mo::Explode { name: n("Exploded View", "explode.list"), scale: 1.0, preview: None, saved: None, shown: None, error: None }, vec![])
        }
        "config.table" | "config.configure" => (Mo::Configurations { new_row: String::new(), error: None, rule_editor: Default::default() }, vec![]),
        _ => return None,
    };
    Some((Kind::Motion(mo), inputs))
}

// ---- pure mappings (tested) ----

/// Playback speeds offered (times `STEPS_PER_S`).
const SPEEDS: [(f64, &str); 5] = [(0.25, "0.25×"), (0.5, "0.5×"), (1.0, "1×"), (2.0, "2×"), (4.0, "4×")];
/// Steps played per second at 1×.
const STEPS_PER_S: f64 = 24.0;

/// The next playback step: `by` steps on; at the end it starts over (looping) or stops there.
/// Returns the step and whether it still plays. The dialog shows the nearest whole step, so the
/// end is passed once that would be after the last step.
pub fn advance(step: f64, by: f64, total: u32, looping: bool) -> (f64, bool) {
    let last = f64::from(total);
    let next = step + by.max(0.0);
    if next.round() <= last {
        (next, true)
    } else if looping && last > 0.0 {
        // Past the last whole step it starts over from step 0, keeping what is left of `by`.
        (((next + 0.5) % (last + 1.0) - 0.5).max(0.0), true)
    } else {
        (last, false)
    }
}

/// Study `key` as the Motion Study dialog edits it: (id, name, steps, keys as tracks with values
/// in degrees and mm). `key` is an id first when `id_first`, else a name first (as
/// `motion.study` reads a number and text). The dialog keys whole steps of its timeline, so a
/// study keyed between them or off it (made by a command) is refused rather than changed.
pub fn study_tracks(s: &Session, key: &str, id_first: bool) -> Result<(u64, String, String, Vec<Track>), String> {
    let studies = &s.doc.assembly.studies;
    let (by_id, by_name) = (studies.iter().find(|m| m.id.to_string() == key), studies.iter().find(|m| m.name == key));
    let m = if id_first { by_id.or(by_name) } else { by_name.or(by_id) }.ok_or_else(|| format!("no motion study `{key}`"))?;
    let last = f64::from(m.steps);
    if m.keys.iter().flat_map(|k| &k.points).any(|(st, _)| st.fract() != 0.0 || !(0.0..=last).contains(st)) {
        return Err(format!("{} has keys between whole steps or off its timeline, which this dialog can't keep: edit it with motion.study", m.name));
    }
    let tracks = m
        .keys
        .iter()
        .map(|k| {
            let joint = s.doc.joint(k.joint).ok_or_else(|| tr!("motion.missing_track_joint").to_owned())?;
            let angle = joint.kind.is_angle(k.index);
            let value = |v: f64| {
                if !angle {
                    return crate::length_input::model(&s.doc, v);
                }
                let (x, unit) = (v.to_degrees(), "deg");
                // Short where that keeps the value; else all its digits, so OK keeps the key.
                let short = crate::dialogs_assembly::num(x, unit);
                let kept = short.split(' ').next().and_then(|n| n.parse::<f64>().ok()).is_some_and(|y| (y - x).abs() <= 1e-9 * x.abs().max(1.0));
                if kept { short } else { format!("{x} {unit}") }
            };
            let points = k
                .points
                .iter()
                .enumerate()
                .map(|(i, (st, v))| (st.round().clamp(0.0, f64::from(m.steps)) as u32, k.expr(i).map(str::to_string).unwrap_or_else(|| value(*v))))
                .collect();
            Ok(Track {
                card: Default::default(),
                drafts: BTreeMap::new(),
                joint: joint.id,
                index: k.index,
                points,
                easings: k.easings.clone(),
                curves: k.curves.clone(),
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok((m.id, m.name.clone(), m.steps.to_string(), tracks))
}

fn study_model_keys(
    s: &Session,
    id: u64,
) -> (Vec<solidcraft_engine::doc::motion::StudyConfigKey>, Vec<solidcraft_engine::doc::motion::StudyParamKey>) {
    s.doc.assembly.studies.iter().find(|m| m.id == id).map_or_else(Default::default, |m| (m.configs.clone(), m.params.clone()))
}

/// What the Motion Study dialog opens on when the control channel's `ui.start` passes `params`:
/// `study` (an id or a name), opened to edit.
pub fn preset(s: &Session, k: &mut Mo, p: &Value) -> Result<(), String> {
    let Mo::MotionStudy { name, study, steps, tracks, configs, params, shown, preview, .. } = k else {
        return Err("not a Motion Study dialog".into());
    };
    let o = p.as_object().ok_or("`params` must be an object")?;
    if let Some(key) = o.keys().find(|k| k.as_str() != "study") {
        return Err(format!("unknown param `{key}` (Motion Study takes study)"));
    }
    let (key, id_first) = match o.get("study") {
        Some(Value::Number(n)) => (n.to_string(), true),
        Some(Value::String(x)) => (x.clone(), false),
        Some(_) => return Err("`study` must be an id or a name".into()),
        None => return Ok(()),
    };
    let (id, n, st, t) = study_tracks(s, &key, id_first)?;
    let (c, pk) = study_model_keys(s, id);
    (*study, *name, *steps, *tracks, *configs, *params, *shown) = (Some(id.to_string()), n, st, t, c, pk, None);
    preview.clear();
    Ok(())
}

/// What the study command's parameters were last made from: the dialog's inputs and the design.
#[derive(PartialEq)]
struct StudyInputs {
    design: (craft_plugin::DesignToken, usize),
    name: String,
    study: Option<String>,
    steps: String,
    tracks: Vec<(u64, usize, Vec<(u32, String)>, Vec<solidcraft_engine::doc::motion::StudyEasing>, Vec<Option<String>>)>,
    configs: Vec<solidcraft_engine::doc::motion::StudyConfigKey>,
    model_params: Vec<solidcraft_engine::doc::motion::StudyParamKey>,
}

/// A study command's parameters (or why there are none), as [`study_params_now`] shares them.
type StudyParams = Arc<Result<Value, String>>;

thread_local! {
    /// The last parameters [`study_params_now`] made, with what they were made from and their generation.
    static STUDY_PARAMS: std::cell::RefCell<Option<(StudyInputs, StudyParams, u64)>> = const { std::cell::RefCell::new(None) };
}

/// [`study_params`] for the open dialog, made again only when its inputs or the design change.
/// The dialog asks at every frame, twice, and freezing the units of every key point costs a
/// lexer pass each: on a study with many keys that took a quarter of a frame while it played.
/// Also returns a generation that changes whenever the parameters may have. They are shared, not
/// copied: a large study's parameters took a tenth of the dialog to clone, drop and format at
/// every frame.
fn study_params_now(
    s: &Session,
    name: &str,
    study: Option<&str>,
    steps: &str,
    tracks: &[Track],
    configs: &[solidcraft_engine::doc::motion::StudyConfigKey],
    model_params: &[solidcraft_engine::doc::motion::StudyParamKey],
) -> (StudyParams, u64) {
    let design = (s.design_token(), Arc::as_ptr(&s.doc) as usize);
    let same = |m: &StudyInputs, design: &(craft_plugin::DesignToken, usize)| {
        m.design == *design
            && m.name == name
            && m.study.as_deref() == study
            && m.steps == steps
            && m.tracks.len() == tracks.len()
            && m.tracks.iter().zip(tracks).all(|((j, i, p, e, c), t)| (*j, *i, p, e, c) == (t.joint, t.index, &t.points, &t.easings, &t.curves))
            && m.configs == configs
            && m.model_params == model_params
    };
    STUDY_PARAMS.with_borrow_mut(|memo| {
        if let Some((inputs, out, generation)) = memo.as_ref()
            && same(inputs, &design)
        {
            return (out.clone(), *generation);
        }
        let out = Arc::new(study_params(s, name, study, steps, tracks, configs, model_params));
        let generation = memo.as_ref().map_or(0, |(_, _, g)| g + 1);
        let inputs = StudyInputs {
            design,
            name: name.to_owned(),
            study: study.map(str::to_owned),
            steps: steps.to_owned(),
            tracks: tracks.iter().map(|t| (t.joint, t.index, t.points.clone(), t.easings.clone(), t.curves.clone())).collect(),
            configs: configs.to_vec(),
            model_params: model_params.to_vec(),
        };
        *memo = Some((inputs, out.clone(), generation));
        (out, generation)
    })
}

/// Whether OK has something to save: a study's keys, configurations or parameters that make its
/// command. Other motion windows always do.
pub fn ready(app: &SolveApp, k: &Mo) -> bool {
    match k {
        Mo::MotionStudy { name, study, steps, tracks, configs, params, .. } => {
            study_params_now(&app.session, name, study.as_deref(), steps, tracks, configs, params).0.is_ok()
        }
        _ => true,
    }
}

/// The study command's parameters.
pub fn study_params(
    s: &Session,
    name: &str,
    study: Option<&str>,
    steps: &str,
    tracks: &[Track],
    configs: &[solidcraft_engine::doc::motion::StudyConfigKey],
    model_params: &[solidcraft_engine::doc::motion::StudyParamKey],
) -> Result<Value, String> {
    let steps: u32 = steps.trim().parse().map_err(|_| "steps must be a whole number".to_string())?;
    let keys: Vec<Value> = tracks
        .iter()
        .filter(|t| !t.points.is_empty())
        .map(|t| {
            let j =
                s.doc.joint(t.joint).filter(|joint| t.index < joint.kind.dofs().len()).ok_or_else(|| tr!("motion.missing_track_joint").to_owned())?;
            let kind = if j.kind.is_angle(t.index) { solidcraft_engine::doc::expr::Kind::Angle } else { solidcraft_engine::doc::expr::Kind::Length };
            let points: Vec<_> = t.points.iter().map(|(st, v)| json!([st, crate::length_input::expression(&s.doc, v, kind)])).collect();
            let segs = t.points.len().saturating_sub(1);
            let mut obj = json!({"joint": j.id, "index": t.index, "points": points});
            if t.easings.iter().any(|e| !e.is_linear()) {
                obj["easings"] = json!(t.easings.iter().take(segs).collect::<Vec<_>>());
            }
            if t.curves.iter().any(Option::is_some) {
                obj["curves"] = json!(t.curves.iter().take(segs).collect::<Vec<_>>());
            }
            Ok(obj)
        })
        .collect::<Result<_, String>>()?;
    if keys.is_empty() && configs.is_empty() && model_params.is_empty() {
        // Add Key needs a joint that moves: with none, making one comes first (#36349).
        if s.doc.assembly.joints.iter().all(|j| j.kind == JointKind::Rigid) {
            return Err(tr!("motion.no_moving_joint").to_owned());
        }
        return Err("add a key for a joint first".into());
    }
    let mut p = json!({"name": name, "steps": steps, "keys": keys});
    if !configs.is_empty() {
        p["configs"] = json!(configs);
    }
    if !model_params.is_empty() {
        p["params"] = json!(model_params);
    }
    // The id as a number: a study may be named like another's id.
    if let Some(st) = study {
        p["study"] = st.parse::<u64>().map_or_else(|_| json!(st), |id| json!(id));
    }
    Ok(p)
}

/// The configurations table: columns and rows (name, value per column).
#[derive(Debug)]
pub struct Table {
    pub columns: Vec<String>,
    pub rows: Vec<(String, Vec<String>)>,
    pub active: Option<String>,
    /// Placement labels by id, shared by the picker and the headers at this design revision.
    pub occurrence_names: BTreeMap<u64, String>,
    /// Labels, by name, of the parameters a feature or a sketch dimension made: the name with where
    /// it comes from ("d7 (ContourFlange1, Distance)").
    pub parameter_labels: BTreeMap<String, String>,
}

pub fn table(v: &Value) -> Table {
    let columns: Vec<String> =
        v.get("columns").and_then(Value::as_array).into_iter().flatten().filter_map(|c| c.as_str().map(str::to_string)).collect();
    let cell = |x: Option<&Value>| match x {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(b)) => {
            if *b {
                "suppressed".into()
            } else {
                "on".into()
            }
        }
        Some(Value::Null) | None => String::new(),
        Some(o) => o.to_string(),
    };
    let rows = v
        .get("rows")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|r| {
            let name = r.get("name")?.as_str()?.to_string();
            let vals = r.get("values");
            Some((name, columns.iter().map(|c| cell(vals.and_then(|m| m.get(c)))).collect()))
        })
        .collect();
    Table {
        columns,
        rows,
        active: v.get("active").and_then(Value::as_str).map(str::to_string),
        occurrence_names: BTreeMap::new(),
        parameter_labels: BTreeMap::new(),
    }
}

/// The unit a value of this kind is shown in.
fn unit_of(k: solidcraft_engine::doc::expr::Kind) -> Option<&'static str> {
    match k {
        solidcraft_engine::doc::expr::Kind::Length => Some("mm"),
        solidcraft_engine::doc::expr::Kind::Angle => Some("deg"),
        _ => None,
    }
}

/// A column key ("param:width", "suppress:Fillet1") as (kind, name).
pub fn column_parts(c: &str) -> (&str, &str) {
    c.split_once(':').unwrap_or(("param", c))
}

/// The value a table cell edit sends: suppress columns take booleans, parameters expressions.
pub fn cell_value(column: &str, text: &str) -> Value {
    match column_parts(column).0 {
        "suppress" | "suppress_joint" | "suppress_occurrence" | "suppress_folder" | "suppress_weld" => {
            match text.trim().to_ascii_lowercase().as_str() {
                "suppressed" | "true" | "yes" | "1" | "off" => json!(true),
                "unsuppressed" | "false" | "no" | "0" | "on" => json!(false),
                _ => json!(text),
            }
        }
        _ => json!(text),
    }
}

// ---- display ----

/// Show `moves` as pending occurrence moves (display only), keeping what was there before.
fn display(app: &mut SolveApp, saved: &mut Option<BTreeMap<u64, Mat>>, moves: BTreeMap<u64, Mat>) {
    if saved.is_none() {
        *saved = Some(app.session.pending_moves.clone());
    }
    app.session.pending_moves = moves;
    app.session.revision += 1;
}

/// Put back what was shown before the dialog showed anything. The poses a study's preview
/// showed for the parts of flexible subassembly occurrences go with it.
fn restore(app: &mut SolveApp, saved: &mut Option<BTreeMap<u64, Mat>>) {
    if let Some(m) = saved.take() {
        app.session.pending_moves = m;
        app.session.pending_poses = None;
        app.session.revision += 1;
    }
}

/// The dialog closed (`applied`: by OK): what it showed goes away, unless OK made it the view.
pub fn closed(app: &mut SolveApp, d: &mut Dialog, applied: bool) {
    let Kind::Motion(k) = &mut d.kind else { return };
    match k {
        Mo::MotionStudy { saved, preview, .. } => {
            end_frames(app, preview);
            if preview.clear() {
                app.session.revision += 1;
            }
            restore(app, saved);
        }
        // OK shows the new view itself (explode.show).
        Mo::Explode { saved, shown, .. } if !applied => {
            let displayed = saved.is_some();
            restore(app, saved);
            if let Some(shown) = shown.take().filter(|_| displayed) {
                app.session.exploded = shown;
            }
        }
        _ => {}
    }
}

/// What a study's preview shows: the occurrence moves, and the poses shown in place of the
/// design's own (`None`: the design's).
pub(crate) type StudyPose = (BTreeMap<u64, Mat>, Option<Vec<PlacedPose>>);

/// Where the dialog takes a step of its study from ([`study_start`]).
enum Start {
    /// The copy's list: its thread played the step ahead ([`fill_step_poses`]), or it landed before.
    Listed(Arc<StepPose>),
    /// A scratch copy to play the step on, the study's id on it, and the design of the
    /// [`StudyCopy`] it comes from.
    Play(Box<Session>, Value, Arc<Document>),
}

/// Where to take `step` of the study from: the list of the copy kept for the study's parameters of
/// `generation` (made first when there is none), else a copy of that copy, posed where a step left
/// it when that is the same pose and nearer ([`solidcraft_engine::study_step_copy`]): the dialog's
/// last step or its thread's, whichever is nearer.
fn study_start(app: &SolveApp, params: &Value, generation: u64, step: u32, total: u32, copy: &mut Option<StudyCopy>) -> Result<Start, String> {
    let s = &app.session;
    let model = s.model.state();
    let kept = copy
        .as_ref()
        .filter(|c| c.generation == generation && Arc::ptr_eq(&c.design, &s.doc) && Arc::ptr_eq(&c.model, &model) && c.pending == s.pending_moves);
    let made = match kept {
        Some(c) => c,
        None => {
            *copy = None;
            let mut sc = s.scratch_building_no_beads();
            let study = scratch_study(&mut sc, params)?;
            copy.insert(StudyCopy {
                design: s.doc.clone(),
                model,
                pending: s.pending_moves.clone(),
                generation,
                session: Arc::new(sc),
                study,
                warm: None,
                poses: Arc::new(StepPoses::new(total, STEPS_AHEAD, step)),
            })
        }
    };
    if let Some(pose) = made.poses.show(step) {
        return Ok(Start::Listed(pose));
    }
    let listed = made.poses.listed();
    let warm = nearer(made.warm.as_ref(), listed.warm.as_ref(), step);
    let sc = solidcraft_engine::study_step_copy(&made.session, &made.study, f64::from(step), warm);
    drop(listed);
    Ok(Start::Play(Box::new(sc), made.study.clone(), made.session.doc.clone()))
}

/// The copy a step was played on and `motion.play`'s reply, for a later step to start from.
pub(crate) type Played = (Session, Value);

/// A step `step` that `played` solved landed: keep where it left its copy, for a nearer step to
/// start from, and its pose in the copy's list, when the dialog's copy is still the one it was
/// played from (`origin`).
fn keep_warm(copy: &mut Option<StudyCopy>, origin: &Arc<Document>, step: u32, played: &Played) {
    let Some(c) = copy.as_mut().filter(|c| Arc::ptr_eq(&c.session.doc, origin)) else { return };
    c.warm = solidcraft_engine::warm_start_after(&c.session, &c.study, f64::from(step), &played.0, &played.1);
    c.poses.put(step, step_pose(&c.design, &played.0.doc));
}

/// The study's pose at `step`, played on `sc` ([`study_start`]): the occurrence moves over `base`
/// ([`over`]) from where `design` has them, and the poses the copy ends with for the parts of
/// flexible occurrences of linked subassemblies. Such a part is no occurrence of its own, so no
/// move can show it; its pose can. No poses when they are the design's own, as in every design
/// without a flexible occurrence. Needs no window: it runs beside it ([`crate::motion_study_job`]).
/// The copy and the reply come back too, for the next step to start from ([`keep_warm`]).
pub(crate) fn play_pose(
    mut sc: Session,
    study: &Value,
    step: u32,
    design: &Document,
    base: &BTreeMap<u64, Mat>,
) -> Result<(StudyPose, Played), String> {
    let reply = sc.execute("motion.play", &json!({"study": study, "step": step})).map_err(|e| e.to_string())?;
    let pose = over(base, &step_pose(design, &sc.doc));
    Ok((pose, (sc, reply)))
}

/// Show a step's pose: a frame of a drag when it has no poses of its own (no flexible
/// subassembly) and the world can be placed, else as uncaptured moves and poses.
fn show_pose(app: &mut SolveApp, saved: &mut Option<BTreeMap<u64, Mat>>, preview: &mut StudyPreview, pose: StudyPose) {
    match pose {
        (m, None) if app.session.pending_poses.is_none() && show_as_frame(app, saved, preview, &m) => {}
        (m, poses) => {
            end_frames(app, preview);
            display(app, saved, m);
            // With the moves, under the one view revision `display` counts.
            app.session.pending_poses = poses;
        }
    }
}

fn design_token_hash(app: &SolveApp) -> u64 {
    use std::hash::{Hash, Hasher};
    let token = app.session.design_token();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    token.document_id.hash(&mut h);
    token.revision.hash(&mut h);
    h.finish()
}

/// The design and model of `step` of the study `params` on `sc`, a copy of the design, and whether a weld bead its joints
/// read there was missing, on a copy that builds none.
fn play_state(mut sc: Session, params: &Value, step: u32) -> Result<((Arc<Document>, Model), bool), String> {
    sc.pending_moves.clear();
    sc.pending_poses = None;
    let id = scratch_study(&mut sc, params)?;
    sc.execute("motion.play", &json!({"study": id, "step": step})).map_err(|e| e.to_string())?;
    Ok(((sc.doc.clone(), sc.model.clone()), sc.lacks_weld_beads()))
}

/// Evaluates a study with configuration/parameter keyframes on a scratch copy, caching the rebuilt
/// `(Document, Model)` per distinct `(active_config, active_params)` state and solving only joint
/// poses while scrubbing within that cached state.
fn study_model_preview(
    app: &SolveApp,
    params: &Value,
    configs: &[solidcraft_engine::doc::motion::StudyConfigKey],
    model_params: &[solidcraft_engine::doc::motion::StudyParamKey],
    step: u32,
    preview: &mut StudyPreview,
) -> Result<StudyFrame, String> {
    let live_model = app.session.model.state();
    let live_token = design_token_hash(app);
    if !preview.base_doc.as_ref().is_some_and(|d| Arc::ptr_eq(d, &app.session.doc))
        || !preview.base_model.as_ref().is_some_and(|m| Arc::ptr_eq(m, &live_model))
        || preview.base_token != Some(live_token)
    {
        preview.base_doc = Some(app.session.doc.clone());
        preview.base_model = Some(live_model);
        preview.base_token = Some(live_token);
        preview.states.clear();
        preview.own_beads.clear();
    }
    let mut sorted_configs = configs.to_vec();
    sorted_configs.sort_by_key(|c| c.step);
    let mut sorted_params = model_params.to_vec();
    sorted_params.sort_by_key(|p| p.step);
    let probe = solidcraft_engine::doc::motion::MotionStudy {
        id: 0,
        name: String::new(),
        steps: 0,
        keys: Vec::new(),
        configs: sorted_configs,
        params: sorted_params,
    };
    let state_key = (probe.active_config_at(f64::from(step)).map(str::to_string), probe.active_params_at(f64::from(step)));
    if !preview.states.contains_key(&state_key) {
        let matches_live = state_key.1.is_empty()
            && match state_key.0.as_deref() {
                None => true,
                Some(cfg) => app.session.doc.configs.active.as_deref() == Some(cfg) && app.session.doc.configuration_matches(),
            };
        let entry = if matches_live {
            (app.session.doc.clone(), app.session.model.clone())
        } else {
            let mut model_req = params.clone();
            if let Some(obj) = model_req.as_object_mut() {
                obj.insert("keys".into(), json!([]));
            }
            let (state, lacks_beads) = play_state(app.session.scratch_building_no_beads(), &model_req, step)?;
            if lacks_beads && crate::weld_wait::may_wait(app) {
                let own = app.session.scratch_with_own_beads();
                let job = crate::motion_study_job::beside(move || Ok(play_state(own, &model_req, step)?.0));
                preview.own_beads.insert(state_key.clone(), job);
            }
            state
        };
        if preview.states.len() >= MAX_PREVIEW_STATES
            && let Some(oldest) = preview.states.keys().next().cloned()
        {
            preview.states.remove(&oldest);
        }
        preview.states.insert(state_key.clone(), entry);
    }
    let (cached_doc, cached_model) = preview.states.get(&state_key).ok_or_else(|| "missing cached preview state".to_string())?;
    // (its joints hold what the welds of its state do: [`StudyPreview::own_beads`])
    let mut sc = app.session.scratch_building_no_beads();
    sc.doc = cached_doc.clone();
    sc.model = cached_model.clone();
    sc.pending_moves.clear();
    sc.pending_poses = None;
    let has_keys = params.get("keys").and_then(Value::as_array).is_some_and(|keys| !keys.is_empty());
    if has_keys {
        let mut pose_req = params.clone();
        if let Some(obj) = pose_req.as_object_mut() {
            obj.insert("configs".into(), json!([]));
            obj.insert("params".into(), json!([]));
        }
        let id = scratch_study(&mut sc, &pose_req)?;
        sc.execute("motion.play", &json!({"study": id, "step": step})).map_err(|e| e.to_string())?;
    }
    let world = sc.world_state().map_err(|e| e.to_string())?;
    Ok(StudyFrame { doc: sc.doc.clone(), world, routes: sc.shown_routes() })
}

/// Save the study being edited as an animated GIF or APNG, seen from the viewport's camera and
/// background. Drawn on a scratch copy, so the dialog's keys need not be saved first and the
/// design is not changed.
fn export_animation(app: &mut SolveApp, params: Value, name: &str) {
    // (before a file is asked for, W966)
    if crate::weld_wait::may_wait(app) && crate::weld_wait::needs_beads(app, "motion.export_animation") {
        crate::weld_wait::too_early(app, "motion.export_animation");
        return;
    }
    // The view as the viewport shows it: its camera, its background/theme, and its grid and axes.
    let (camera, guides) = (app.cam, crate::control::window_guides(app));
    let bg = match app.preferences.viewport_background_colours() {
        Some(b) if b.middle.is_none() && b.top == b.bottom => json!(b.top),
        Some(b) => match b.middle {
            Some(m) => json!({"top": b.top, "bottom": b.bottom, "middle": m}),
            None => json!({"top": b.top, "bottom": b.bottom}),
        },
        None if app.viewport_dark() => json!("dark"),
        None => json!("light"),
    };
    let file = format!("{}.gif", Some(name.trim()).filter(|n| !n.is_empty()).unwrap_or("Motion Study"));
    app.pick_save(&file, &["gif", "apng"], move |app, path| {
        let Some(mut path) = path else { return };
        // A name typed without an animation extension is still a GIF (not a folder of frames).
        let lower = path.to_ascii_lowercase();
        if !lower.ends_with(".gif") && !lower.ends_with(".apng") {
            path.push_str(".gif");
        }
        // At the rate the dialog plays it, so the animation lasts as long as playing does.
        let look = json!({"path": path, "camera": camera, "grid": guides.grid, "axes": guides.axes, "grid_base_mm": guides.ladder.base_unit, "grid_factor": guides.ladder.uniform_factor(), "fps": STEPS_PER_S, "background": bg});
        save_animation(app, params, look, path);
    });
}

/// The status once an animation is written to `path`, with `reply` what the command answered:
/// where it is, and why frames stand still when they do (a joint that can move nothing, or a
/// motion that stopped short).
fn animation_saved(path: &str, reply: &Value) -> String {
    // The values come from the engine: a missing key is an empty name, never a panic.
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    if let Some(u) = reply["unmoved"].get(0) {
        let reason = crate::i18n::tr_diagnostic(&text(&u["reason"]));
        return tr!("ui.animation_saved_unmoved", path = path, joint = &text(&u["name"]), reason = &reason);
    }
    // Frames count from 1, as the PNG files are named.
    let Some(frame) = reply["stopped_at"].as_u64().map(|k| k.saturating_add(1).to_string()) else {
        return tr!("ui.saved_to", path = path);
    };
    let (by_loop, contact) = (&reply["stopped_by_loop"], &reply["stopped_by_contact"]);
    if by_loop.is_object() {
        return tr!("ui.animation_saved_loop", path = path, frame = &frame, joint = &text(&by_loop["joint"]));
    }
    if contact.is_object() {
        return tr!("ui.animation_saved_contact", path = path, frame = &frame, a = &text(&contact["a"]), b = &text(&contact["b"]));
    }
    tr!("ui.saved_to", path = path)
}

/// Save the study `params` as the animation `path`, drawn as `look` says: beside the window where the design has welds,
/// whose beads are built again for each configuration the study puts on (H71), else at once.
fn save_animation(app: &mut SolveApp, params: Value, mut look: Value, path: String) {
    let beside = !app.session.doc.welds.is_empty() && crate::weld_wait::may_wait(app);
    let mut sc = if beside { app.session.scratch_with_own_beads() } else { app.session.scratch() };
    // Cut as the viewport is (a copy leaves the section out).
    sc.set_section_state(app.session.section_state());
    let mut work = move || {
        look["study"] = scratch_study(&mut sc, &params)?;
        sc.execute("motion.export_animation", &look).map_err(|e| e.to_string())
    };
    if beside {
        app.animations.push((path, crate::motion_study_job::beside(work)));
    } else {
        animation_ended(app, &path, work());
    }
}

/// Say that the animation `path` is saved, or why it is not.
fn animation_ended(app: &mut SolveApp, path: &str, made: Result<Value, String>) {
    match made {
        Ok(reply) => app.set_localized_status(animation_saved(crate::display_user_path(path), &reply), false),
        Err(why) => app.set_status(why, true),
    }
}

/// Each frame: say of the animations saved beside the window how they ended ([`save_animation`]).
pub(crate) fn tick_animations(app: &mut SolveApp, ctx: &egui::Context) {
    let mut ended = Vec::new();
    app.animations.retain(|(path, slot)| {
        let made = slot.lock().ok().and_then(|mut slot| slot.take());
        let waits = made.is_none();
        ended.extend(made.map(|made| (path.clone(), made)));
        waits
    });
    for (path, made) in ended {
        animation_ended(app, &path, made);
    }
    if !app.animations.is_empty() {
        ctx.request_repaint_after(crate::motion_study_job::POLL);
    }
}

/// Makes (or edits) the study on a scratch copy, as OK would: its id there (a name may be
/// another study's too).
pub fn scratch_study(sc: &mut Session, params: &Value) -> Result<Value, String> {
    Ok(sc.execute("motion.study", params).map_err(|e| e.to_string())?["study"].clone())
}

/// The explosion at `scale`, computed on a scratch copy.
fn explode_pose(app: &SolveApp, scale: f64) -> Result<BTreeMap<u64, Mat>, String> {
    let mut sc = app.session.scratch();
    sc.execute("explode.create", &json!({"name": "__preview", "scale": scale})).map_err(|e| e.to_string())?;
    sc.execute("explode.show", &json!({ "view": "__preview" })).map_err(|e| e.to_string())?;
    Ok(sc.pending_moves.clone())
}

fn preview_explode(
    app: &mut SolveApp,
    scale: f64,
    preview: &mut Option<Box<ExplodePreview>>,
    saved: &mut Option<BTreeMap<u64, Mat>>,
    error: &mut Option<String>,
) {
    let s = &app.session;
    let model = s.model.state();
    if preview.as_ref().is_none_or(|p| !Arc::ptr_eq(&p.doc, &s.doc) || !Arc::ptr_eq(&p.model, &model)) {
        *preview = Some(Box::new(ExplodePreview { doc: s.doc.clone(), model, layout: None, attempted_scale: None }));
    }
    let Some(preview) = preview.as_mut() else { return };
    let key = (scale * 1000.0).round() as u64;
    if preview.attempted_scale == Some(key) {
        return;
    }
    let moves = if s.command_check().is_some() {
        // A host can check the parameters of both commands, including each requested scale.
        explode_pose(app, scale)
    } else {
        match &preview.layout {
            Some(layout) => layout.placements(scale),
            None => s.prepare_automatic_explode().and_then(|layout| preview.layout.insert(layout).placements(scale)),
        }
        .map_err(|e| e.to_string())
    };
    match moves {
        Ok(moves) => {
            // Marked as a view's: they are shown only, not moves of the user's to keep.
            display(app, saved, moves.clone());
            app.session.exploded = moves;
            *error = None;
        }
        Err(e) => *error = Some(e),
    }
    preview.attempted_scale = Some(key);
}

// ---- rows ----

fn joints_moving(app: &SolveApp) -> Vec<(u64, &str, JointKind)> {
    app.session.doc.assembly.joints.iter().filter(|j| j.kind != JointKind::Rigid).map(|j| (j.id, j.name.as_str(), j.kind)).collect()
}

pub fn window_rows(app: &mut SolveApp, ui: &mut egui::Ui, k: &mut Mo) {
    if let Mo::Configurations { new_row, error, rule_editor } = k {
        configurations_rows(app, ui, new_row, error, rule_editor);
    }
}

/// The dialog's rows; true when Enter was pressed in a value.
pub fn rows(app: &mut SolveApp, host: &mut impl ToolBody, k: &mut Mo, inputs: &mut [SelInput]) -> bool {
    let mut enter = false;
    match k {
        Mo::ContactSet { name, check, edit } => {
            let list = app.session.execute("contact.list", &json!({})).unwrap_or(Value::Null);
            let was_enabled = list.get("enabled").and_then(Value::as_bool).unwrap_or(false);
            let mut enabled = was_enabled;
            if !*edit {
                host.show([Field::text("contact_name", "Name", name, "")]);
            }
            host.show([Field::toggle("contact_enabled", "Contact", &mut enabled)]);
            if enabled != was_enabled {
                let _ = app.run("contact.enable_sets", json!({ "enabled": enabled }));
            }
            for s in list.get("sets").and_then(Value::as_array).into_iter().flatten() {
                let Some(id) = s.get("id").and_then(Value::as_u64) else { continue };
                let name = s
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|name| !name.trim().is_empty())
                    .unwrap_or_else(|| solidcraft_ui_text::tr_label("Contact sets"));
                let off = s.get("suppressed").and_then(Value::as_bool).unwrap_or(false);
                let count = s.get("occurrences").and_then(Value::as_array).map_or(0, Vec::len);
                let count_label = tr!("contact.components_count", count = &count.to_string());
                let section_id = format!("contact:{id}");
                let suppress_id = format!("contact:{id}:suppress");
                let delete_id = format!("contact:{id}:delete");
                let delete_help = solidcraft_ui_text::tr_label("Delete the set");
                let (mut suppress, mut delete) = (false, false);
                let children = vec![
                    Field::hint("components_count", &count_label),
                    Field::action(&suppress_id, if off { "Unsuppress" } else { "Suppress" }, true, &mut suppress).target(&suppress_id),
                ];
                host.show([Field::reference_card(&section_id, name, "contact_sets", true, children).with_card_delete(CardDelete {
                    tooltip: delete_help,
                    target: &delete_id,
                    clicked: &mut delete,
                })]);
                if suppress {
                    let _ = app.run("contact.edit", json!({"set": id, "suppressed": !off}));
                }
                if delete {
                    let _ = app.run("contact.edit", json!({"set": id, "delete": true}));
                }
            }
            let mut check_collisions = false;
            host.show([Field::action("contact_check", "Check collisions", true, &mut check_collisions)]);
            if check_collisions {
                *check = Some(app.session.execute("contact.check", &json!({})).unwrap_or_else(|e| json!({"error": e.to_string()})));
            }
            if let Some(c) = check
                && host.expanded("contact_collisions", "Collisions", true)
            {
                let hits = c.get("collisions").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
                use solidcraft_ui_intent::form::{ResultGroup, ResultList, ResultRow, ResultSeverity};
                let body = if let Some(e) = c.get("error").and_then(Value::as_str) {
                    Field::error_status("error", solidcraft_ui_text::tr_label(e))
                } else if hits.is_empty() {
                    Field::hint("empty", solidcraft_ui_text::tr_label("none"))
                } else {
                    let rows = hits
                        .iter()
                        .map(|h| {
                            let label = format!("{} · {}", name_of(&h["a"]), name_of(&h["b"]));
                            let value = crate::prefs::show_mm(app, h["depth_mm"].as_f64().unwrap_or(0.0), 1);
                            ResultRow { label, help: value.clone(), value, ..Default::default() }
                        })
                        .collect();
                    Field::control(
                        "pairs",
                        Control::Results(ResultList {
                            id: "contact_collisions",
                            columns: [tr!("ui.bodies"), tr!("ui.depth")],
                            groups: vec![ResultGroup {
                                key: "hits".into(),
                                label: solidcraft_ui_text::tr_label("Collisions").to_owned(),
                                severity: ResultSeverity::Error,
                                rows,
                                ..Default::default()
                            }],
                            ..Default::default()
                        }),
                    )
                };
                host.show([body]);
                // Bodies the check left out are named, so "none" never stands for a pair it never
                // looked at (#29845).
                let unchecked: Vec<String> = c
                    .get("unchecked")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .map(|u| {
                        let text = |k: &str| u[k].as_str().unwrap_or_default().to_owned();
                        let (occurrence, body) = (text("occurrence"), text("body"));
                        match u["code"].as_str().unwrap_or_default() {
                            "mesh" => tr!("ui.contact_unchecked_mesh", occurrence = &occurrence, body = &body),
                            "placement" => tr!("ui.contact_unchecked_placement", occurrence = &occurrence, body = &body),
                            "tessellation" => tr!("ui.contact_unchecked_tessellation", occurrence = &occurrence, body = &body),
                            "partly" => tr!("ui.contact_unchecked_partly", occurrence = &occurrence, body = &body),
                            "not_in_component" => tr!("ui.contact_unchecked_not_in_component", body = &body),
                            _ => tr!("ui.contact_unchecked_other", occurrence = &occurrence, body = &body),
                        }
                    })
                    .collect();
                if !unchecked.is_empty() {
                    let text = unchecked.join("\n");
                    host.show([Field::warning("contact_unchecked", &text)]);
                }
            }
        }
        Mo::MotionStudy { .. } => enter = motion_study_rows(app, host, k, inputs),
        Mo::Explode { name, scale, preview, saved, shown, error } => {
            host.show([
                Field::text("explode_name", "Name", name, ""),
                Field::numeric("explode_scale", Numeric::Continuous("Explode", scale, 0.0..=2.0)),
            ]);
            let revision = app.session.revision;
            // The view shown before the dialog showed anything, for Cancel.
            if saved.is_none() {
                *shown = Some(app.session.exploded.clone());
            }
            preview_explode(app, *scale, preview, saved, error);
            if revision != app.session.revision {
                host.request_frame_after(std::time::Duration::ZERO);
            }
            if let Some(e) = error {
                host.show([Field::error_status("explode_error", solidcraft_ui_text::tr_label(e))]);
            }
        }
        Mo::Configurations { .. } => {}
    }
    let _ = inputs;
    enter
}

/// The Motion Study rows; true when Enter was pressed in a value.
fn motion_study_rows(app: &mut SolveApp, host: &mut impl ToolBody, k: &mut Mo, inputs: &mut [SelInput]) -> bool {
    let Mo::MotionStudy {
        name,
        study,
        steps,
        tracks,
        configs,
        params: model_params,
        step,
        playing,
        looping,
        speed,
        shown,
        saved,
        error,
        analysis,
        preview,
    } = k
    else {
        return false;
    };
    let mut enter = false;
    // An existing study opens to edit (and to chart); New makes another from these keys.
    // By id: two studies may share a name.
    let studies: Vec<(String, String)> = app.session.doc.assembly.studies.iter().map(|m| (m.id.to_string(), m.name.clone())).collect();
    if !studies.is_empty() {
        let labels: Vec<&str> = std::iter::once("New study").chain(studies.iter().map(|(_, n)| n.as_str())).collect();
        let was = study.as_ref().and_then(|id| studies.iter().position(|(x, _)| x == id)).map_or(0, |i| i + 1);
        let mut pick = was;
        host.show([Field::choice("ms_study", "Study", &mut pick, &labels)]);
        if pick != was {
            match pick.checked_sub(1).and_then(|i| studies.get(i)).map(|(id, _)| study_tracks(&app.session, id, true)) {
                Some(Ok((id, n, st, t))) => {
                    let (c, pk) = study_model_keys(&app.session, id);
                    (*study, *name, *steps, *tracks, *configs, *model_params, *shown, *playing) =
                        (Some(id.to_string()), n, st, t, c, pk, None, false);
                    if preview.clear() {
                        app.session.revision += 1;
                    }
                }
                Some(Err(e)) => app.set_status(e, true),
                None => {
                    *study = None;
                    if preview.clear() {
                        app.session.revision += 1;
                    }
                }
            }
        }
    }
    enter |= host.show([Field::text("ms_name", "Name", name, ""), Field::expr("ms_steps", "Steps", steps, "")]);
    let total = steps.trim().parse::<u32>().unwrap_or(100).clamp(1, 100_000);
    let moving = joints_moving(app);
    if moving.is_empty() {
        host.show([Field::hint("ms_no_moving_joints", tr!("motion.no_moving_joint"))]);
        if tracks.is_empty() {
            return enter;
        }
    }
    // Playback: to start, step back, play/stop, step on, to end; loop and speed.
    use solidcraft_ui_intent::form::Transport;
    let mut action = None;
    let speeds = SPEEDS.map(|(_, label)| label);
    host.show([Field::section(
        "motion_playback",
        "Playback",
        true,
        vec![
            Field::control("transport", Control::Playback { playing: *playing, action: &mut action }),
            Field::toggle("ms_loop", "Loop", looping),
            Field::choice("ms_speed", "", speed, &speeds),
        ],
    )]);
    let last = f64::from(total);
    if let Some(action) = action {
        *step = match action {
            Transport::Start => 0.0,
            Transport::Back => (step.round() - 1.0).max(0.0),
            Transport::Forward => (step.round() + 1.0).min(last),
            Transport::End => last,
            Transport::Play if step.round() >= last => 0.0,
            Transport::Play | Transport::Stop => *step,
        };
        *playing = action == Transport::Play;
    }
    let mut whole = step.round().min(last);
    let (mut changed, mut dragged) = (false, false);
    host.show([Field::control(
        "ms_step",
        Control::TimeSlider { label: "Step", value: &mut whole, last: total, changed: &mut changed, dragged: &mut dragged },
    )]);
    if changed {
        *step = whole;
    }
    if dragged {
        *playing = false;
    }
    host.show([Field::value("ms_step_caption", "Step", &format!("{} / {total}", step.round() as u32))]);
    if *playing {
        let dt = host.frame_delta_seconds().min(0.1);
        let fps = STEPS_PER_S * SPEEDS.get(*speed).map_or(1.0, |(rate, _)| *rate);
        (*step, *playing) = advance(*step, dt * fps, total, *looping);
        host.request_frame_after(std::time::Duration::ZERO);
    }
    // The chart and the collision check, by the timeline.
    let (study_now, generation) = study_params_now(&app.session, name, study.as_deref(), steps, tracks, configs, model_params);
    plot::rows(app, host, analysis, (&study_now, generation), step, playing, total, inputs);
    // Each keyed joint value owns a track card and its strip of keyframes.
    let now = step.round() as u32;
    let mut remove: Option<usize> = None;
    let mut joint_names: Vec<_> = moving.iter().map(|(_, name, _)| *name).collect();
    joint_names.push(tr!("motion.missing_track_joint"));
    for (ti, tr) in tracks.iter_mut().enumerate() {
        let before = moving.iter().position(|(id, _, _)| *id == tr.joint).unwrap_or(moving.len());
        let mut pos = before;
        let dofs = moving.get(before).map_or(&[][..], |(_, _, kind)| kind.dofs());
        let mut index = tr.index.min(dofs.len().saturating_sub(1));
        let (mut remove_track, mut add_key, mut delete_key) = (false, false, false);
        let title = tr!("motion.track_name", number = &(ti + 1).to_string());
        let card = tr.card.key("motion_track");
        // Retargeting a track or scrubbing the timeline changes which key the value editor addresses.
        let value_id = format!("value:{}:{}:{now}", tr.joint, tr.index);
        let add_help = solidcraft_ui_text::tr_label("Add a key at this step with the joint's value now");
        let remove_help = solidcraft_ui_text::tr_label("Remove the track");
        let resolved = before < moving.len();
        let options = if resolved { &joint_names[..moving.len()] } else { &joint_names };
        let mut fields = vec![Field::choice("joint", "Joint", &mut pos, options)];
        if dofs.len() > 1 {
            fields.push(Field::choice("dof", "Of", &mut index, dofs));
        }
        fields.push(Field::control(
            "keys",
            Control::Keyframes { label: "Keys", keys: tr.points.iter().map(|(step, _)| *step).collect(), last: total, now },
        ));
        if let Some((_, value)) = tr.points.iter_mut().find(|(s, _)| *s == now) {
            fields.push(Field::expr(&value_id, "Value", value, ""));
        }
        fields.extend([
            Field::action("add_key", "Key here", resolved, &mut add_key).with_help(add_help),
            Field::action("delete_key", "Delete key", true, &mut delete_key),
        ]);
        enter |= host.show([Field::reference_card(&card, &title, "motion_link", true, fields).with_card_delete(CardDelete {
            tooltip: remove_help,
            target: "dialog:widget:×",
            clicked: &mut remove_track,
        })]);

        if remove_track {
            remove = Some(ti);
        }
        if let Some((joint, _, _)) = moving.get(pos) {
            tr.select_target(*joint, if pos == before { index } else { 0 });
        }
        if add_key
            && !tr.points.iter().any(|(s, _)| *s == now)
            && let Some(j) = app.session.doc.joint(tr.joint)
        {
            let unit = if j.kind.is_angle(tr.index) { "deg" } else { crate::length_input::unit(&app.session.doc) };
            tr.insert_point(now, format!("0 {unit}"));
        }
        if delete_key {
            tr.remove_point(now);
        }
    }
    if let Some(i) = remove {
        tracks.remove(i);
    }
    let mut add_track = false;
    let mut export = false;
    host.show([
        Field::action("ms_add_track", "Add Key", !moving.is_empty(), &mut add_track)
            .with_help(solidcraft_ui_text::tr_label("Key a joint's value at this step")),
        Field::action("ms_export_animation", "Export Animation…", true, &mut export)
            .with_help(solidcraft_ui_text::tr_label("Save the study as an animated GIF, seen as the viewport shows it")),
    ]);
    if add_track && let Some((ji, _, kind)) = moving.first() {
        let unit = if kind.is_angle(0) { "deg" } else { crate::length_input::unit(&app.session.doc) };
        tracks.push(Track {
            card: Default::default(),
            drafts: BTreeMap::new(),
            joint: *ji,
            index: 0,
            points: vec![(now, format!("0 {unit}"))],
            easings: Vec::new(),
            curves: Vec::new(),
        });
    }
    // Show the pose at this step (again when the step, the keys, or the design change).
    let (params, generation) = study_params_now(&app.session, name, study.as_deref(), steps, tracks, configs, model_params);
    let params = params.as_ref().as_ref().map_err(Clone::clone);
    if export {
        match &params {
            Ok(p) => export_animation(app, (*p).clone(), name),
            Err(e) => *error = Some(e.clone()),
        }
    }
    let joints_only = configs.is_empty() && model_params.is_empty();
    let key = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (generation, design_token_hash(app)).hash(&mut h);
        // A frame of configuration or parameter keys carries the routes it draws: a route's
        // eye (or the Cable routes folder's) changed meanwhile shows the frame again. A joint
        // step draws the session's own routes, so the eyes are no reason to solve it again.
        if !joints_only {
            (app.session.folder_hidden("c0/routes"), &app.session.visibility.hidden_routes).hash(&mut h);
        }
        h.finish()
    };
    let wanted = (u64::from(now), key);
    // A step solving beside the window: its answer lands here, or it goes when it no longer
    // answers for what the dialog wants (the keys or the design changed, or the step it shows
    // was picked again). While it runs the dialog shows the last pose that landed, and playback
    // goes on: the next step solved is the one the playhead is on then.
    if let Some(job) = preview.solving.clone() {
        if job.key != key || !joints_only || (*shown == Some(wanted) && u64::from(job.step) != wanted.0) {
            preview.solving = None;
        } else if let Some(answer) = job.take_answer() {
            preview.solving = None;
            let outcome = match &answer {
                Ok(_) => crate::operations::Outcome::Done,
                Err(e) => crate::operations::Outcome::Failed(e.clone()),
            };
            crate::operations::ended(app, crate::motion_study_job::KEY, outcome);
            match answer {
                Ok((pose, played)) => {
                    keep_warm(&mut preview.copy, &job.origin, job.step, &played);
                    show_pose(app, saved, preview, pose);
                    *error = None;
                }
                Err(e) => *error = Some(e),
            }
            *shown = Some((u64::from(job.step), job.key));
        } else {
            host.request_frame_after(crate::motion_study_job::POLL);
        }
    }
    // The beads of another configuration are built beside the window, and its pose shown again once they are there (H15).
    if preview.take_own_beads() {
        *shown = None;
    }
    if !preview.own_beads.is_empty() {
        host.request_frame_after(crate::motion_study_job::POLL);
    }
    // The first pose waits for the weld beads the joints need: built here, the window would stand still (W966). The
    // poses after it find them there.
    let first = if joints_only { preview.copy.is_none() } else { preview.states.is_empty() };
    if first && *shown != Some(wanted) && crate::weld_wait::may_wait(app) && crate::weld_wait::needs_beads(app, "motion.play") {
        host.request_frame_after(crate::motion_study_job::POLL);
    } else if *shown != Some(wanted) && !(joints_only && (preview.solving.is_some() || preview.stopped == Some(wanted))) {
        if !joints_only {
            end_frames(app, preview);
            match params.and_then(|p| study_model_preview(app, p, configs, model_params, now, preview)) {
                Ok(frame) => {
                    restore(app, saved);
                    app.session.pending_poses = None;
                    preview.shown = Some(frame);
                    app.session.revision += 1;
                    *error = None;
                }
                Err(e) => *error = Some(e),
            }
            *shown = Some(wanted);
        } else {
            if preview.clear_shown() {
                app.session.revision += 1;
            }
            // The moves from before the dialog showed anything (it keeps them in `saved`).
            let base = saved.as_ref().unwrap_or(&app.session.pending_moves).clone();
            // Making the study on its copy is quick; solving the step can take seconds on a
            // large mechanism, so it runs beside the window and lands on a later frame, unless
            // the copy's thread played it ahead already.
            match params.and_then(|p| study_start(app, p, generation, now, total, &mut preview.copy)) {
                Ok(Start::Listed(pose)) => {
                    show_pose(app, saved, preview, over(&base, &pose));
                    *error = None;
                    *shown = Some(wanted);
                }
                Ok(Start::Play(sc, id, origin)) => {
                    let job = crate::motion_study_job::Solve::start(*sc, id, now, total, key, origin, app.session.doc.clone(), base);
                    preview.solving = Some(Arc::new(job));
                    host.request_frame_after(std::time::Duration::ZERO);
                }
                Err(e) => {
                    *error = Some(e);
                    *shown = Some(wanted);
                }
            }
        }
    }
    // Steps are played ahead only while the study plays.
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(copy) = &preview.copy {
        fill_step_poses(copy, *playing);
    }
    if let Some(e) = error {
        host.show([Field::error_status("motion_error", solidcraft_ui_text::tr_label(e))]);
    }
    enter
}

/// A JSON name or id as text.
fn name_of(v: &Value) -> String {
    v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())
}

/// The commands OK runs.
pub fn commands(app: &SolveApp, k: &Mo, inputs: &[SelInput]) -> Result<Vec<(String, Value)>, String> {
    Ok(match k {
        Mo::ContactSet { name, .. } => {
            let mut occs: Vec<u64> = Vec::new();
            for x in inputs.first().map(|i| i.items.as_slice()).unwrap_or(&[]) {
                if let solidcraft_engine::Sel::Body { name } = x
                    && let Some(b) = crate::open_meshing::session_world(&app.session).body(name)
                {
                    let comp = app.session.doc.model_body_component(b);
                    if let Some(o) = app.session.doc.occurrence_of(comp).map(|o| o.id)
                        && !occs.contains(&o)
                    {
                        occs.push(o);
                    }
                }
            }
            if occs.is_empty() {
                // Only managing the sets: nothing to add.
                return Ok(Vec::new());
            }
            vec![("contact.create".into(), json!({"name": name, "occurrences": occs}))]
        }
        Mo::MotionStudy { name, study, steps, tracks, configs, params, .. } => {
            vec![("motion.study".into(), study_params(&app.session, name, study.as_deref(), steps, tracks, configs, params)?)]
        }
        Mo::Explode { name, scale, .. } => {
            vec![("explode.create".into(), json!({"name": name, "scale": scale})), ("explode.show".into(), json!({ "view": name }))]
        }
        Mo::Configurations { .. } => Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history_off_thread_tests::{hold_work, until_settled};

    #[test]
    fn contact_set_rows_edit_the_selected_id_when_names_repeat() {
        let mut h = crate::scenario::Harness::new();
        for name in ["A", "B"] {
            h.app.run("component.activate", json!({"component": "root"})).unwrap();
            h.app.run("component.create", json!({"name": name})).unwrap();
        }
        for _ in 0..2 {
            h.app.run("contact.create", json!({"name": "Shared", "occurrences": ["A", "B"]})).unwrap();
        }
        let before = h.app.session.doc.assembly.contact_sets.clone();
        let second = before[1].id;
        h.app.start("contact.create");
        h.frames(3);
        for suppressed in [true, false] {
            h.step(&json!({"click": {"handle": format!("contact:{second}:suppress")}})).unwrap();
            let sets = &h.app.session.doc.assembly.contact_sets;
            assert_eq!(sets.len(), 2);
            assert_eq!(sets[0], before[0], "the first same-name set stays unchanged");
            let mut expected = before[1].clone();
            expected.suppressed = suppressed;
            assert_eq!(sets[1], expected, "the clicked second row changes");
        }
        h.step(&json!({"click":{"handle":format!("dialog:reference:contact:{second}")}})).unwrap();
        h.frames(1);
        assert!(crate::scenario::handle_at(&format!("contact:{second}:suppress")).is_none());
        assert!(crate::scenario::handle_at(&format!("contact:{}:suppress", before[0].id)).is_some());
        h.step(&json!({"click": {"handle": format!("contact:{second}:delete")}})).unwrap();
        assert_eq!(h.app.session.doc.assembly.contact_sets, vec![before[0].clone()]);
    }

    /// #29458: Edit Contact Set from the ribbon needs the set it edits, so it opens the list of
    /// sets (headed by Edit Contact Set, with no name or components for a new set) instead of
    /// running with none and failing. A row's Suppress edits its set, and OK makes no new set.
    #[test]
    fn edit_contact_set_from_the_ribbon_opens_the_sets_and_edits_the_one_clicked() {
        let mut h = crate::scenario::Harness::new();
        for name in ["A", "B"] {
            h.app.run("component.activate", json!({"component": "root"})).unwrap();
            h.app.run("component.create", json!({"name": name})).unwrap();
        }
        h.app.run("contact.create", json!({"name": "Pair", "occurrences": ["A", "B"]})).unwrap();
        let before = h.app.session.doc.assembly.contact_sets.clone();
        let id = before[0].id;
        h.app.start("contact.edit");
        h.frames(3);
        assert!(!h.app.status.as_ref().is_some_and(|(_, _, error)| *error), "{:?}", h.app.status);
        let dialog = h.app.dialog.as_ref().expect("the list of contact sets opens");
        assert!(matches!(dialog.kind, Kind::Motion(Mo::ContactSet { edit: true, .. })));
        assert_eq!(dialog.command(), Some("contact.edit"), "headed by Edit Contact Set");
        assert!(dialog.inputs.is_empty(), "no components to pick for a new set");
        h.step(&json!({"click": {"handle": format!("contact:{id}:suppress")}})).unwrap();
        let sets = &h.app.session.doc.assembly.contact_sets;
        assert_eq!(sets.len(), 1);
        assert!(sets[0].suppressed, "the clicked set is suppressed");
        let dialog = h.app.dialog.as_ref().expect("the list stays open");
        let Kind::Motion(k) = &dialog.kind else { panic!("not the contact set list") };
        assert_eq!(commands(&h.app, k, &dialog.inputs).unwrap(), Vec::new(), "OK makes no new set");
    }

    /// The depth Check collisions lists is in the design's units, as the Interference results are.
    #[test]
    fn contact_check_lists_the_depth_in_the_designs_units() {
        let mut h = crate::scenario::Harness::new();
        for (name, x) in [("A", 0), ("B", 15)] {
            h.app.run("component.activate", json!({"component": "root"})).unwrap();
            h.app.run("component.create", json!({"name": name})).unwrap();
            h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [x, 0, 0]})).unwrap();
        }
        h.app.run("contact.create", json!({"name": "Pair", "occurrences": ["A", "B"]})).unwrap();
        h.app.run("document.units", json!({"units": "in"})).unwrap();
        let checked = h.app.session.execute("contact.check", &json!({})).unwrap();
        let depth = checked["collisions"][0]["depth_mm"].as_f64().expect("the boxes overlap");
        h.app.start("contact.create");
        h.frames(3);
        h.step(&json!({"widget": "Check collisions"})).unwrap();
        h.frames(3);
        let shown = crate::prefs::show_mm(&h.app, depth, 1);
        assert!(shown.ends_with(" in"), "{shown}");
        assert!(h.widget(&shown).is_some(), "the depth is listed as {shown}");
        assert!(h.widget(&format!("{depth:.3} mm")).is_none(), "not in millimetres");
    }

    /// Playback runs on, starts over at the end when looping, else stops on the last step.
    #[test]
    fn playback_advances_loops_and_stops() {
        assert_eq!(advance(3.0, 2.0, 10, true), (5.0, true));
        assert_eq!(advance(9.5, 2.0, 10, true), (0.5, true));
        assert_eq!(advance(9.5, 2.0, 10, false), (10.0, false));
        assert_eq!(advance(4.0, -3.0, 10, false), (4.0, true));
    }

    /// Play runs on by itself at every speed, with no input: a frame's part of a step is kept
    /// until it makes a whole one (the Step slider showed whole steps by rounding the playhead,
    /// so at 1× and 60 frames a second it never left step 0, #12620).
    #[test]
    fn play_advances_without_input_at_every_speed() {
        let mut h = crate::scenario::Harness::new();
        for (name, x) in [("A", 0), ("B", 30)] {
            h.app.run("component.activate", json!({"component": "root"})).unwrap();
            h.app.run("component.create", json!({ "name": name })).unwrap();
            h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [x, 0, 0]})).unwrap();
        }
        let a = json!({"occurrence": "A:1", "face": [10, 10, 10]});
        h.app.run("joint.create", json!({"type": "revolute", "a": a, "b": {"occurrence": "B:1", "face": [40, 10, 0]}})).unwrap();
        h.app.start("motion.study");
        h.frames(3);
        for (index, (speed, _)) in SPEEDS.iter().enumerate() {
            let Some(Kind::Motion(Mo::MotionStudy { steps, tracks, step, playing, looping, speed: chosen, .. })) =
                h.app.dialog.as_mut().map(|d| &mut d.kind)
            else {
                panic!("no Motion Study dialog");
            };
            *steps = "1000".into();
            *tracks = vec![Track {
                card: Default::default(),
                drafts: BTreeMap::new(),
                joint: h.app.session.doc.assembly.joints[0].id,
                index: 0,
                points: vec![(0, "0 deg".into()), (1000, "90 deg".into())],
                easings: Vec::new(),
                curves: Vec::new(),
            }];
            (*step, *playing, *looping, *chosen) = (0.0, true, false, index);
            // One second at 60 frames a second, nothing touched.
            h.frames(60);
            let (_, at) = match h.app.dialog.as_ref().map(|d| &d.kind) {
                Some(Kind::Motion(Mo::MotionStudy { step, playing, .. })) => (*playing, *step),
                _ => panic!("no Motion Study dialog"),
            };
            let nominal = STEPS_PER_S * speed;
            assert!((at - nominal).abs() <= 2.0, "{speed}×: at step {at} after 1 s, not about {nominal}");
        }
        // With Loop on, a 10-step study at 1× goes round about 2.2 times in a second and plays on.
        if let Some(Kind::Motion(Mo::MotionStudy { steps, step, playing, looping, speed, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            *steps = "10".into();
            (*step, *playing, *looping, *speed) = (0.0, true, true, 2);
        }
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..60 {
            h.frame();
            if let Some(Kind::Motion(Mo::MotionStudy { step, playing, .. })) = h.app.dialog.as_ref().map(|d| &d.kind) {
                assert!(*playing, "the loop stopped at step {step}");
                seen.insert(step.round() as u32);
            }
        }
        assert_eq!(seen.len(), 11, "every step 0..=10 is shown: {seen:?}");
    }

    /// How many parts the dialog shows away from where the design has them.
    fn displaced(h: &crate::scenario::Harness) -> usize {
        let off = |a: &Mat, b: &Mat| a.iter().flatten().zip(b.iter().flatten()).any(|(x, y)| (x - y).abs() > 1e-9);
        let doc = &h.app.session.doc;
        h.app
            .session
            .pending_moves
            .iter()
            .filter(|(id, m)| doc.occurrences.iter().find(|o| o.id == **id).is_some_and(|o| off(&o.transform, m)))
            .count()
    }

    /// Show step `to` of a 10-step study that turns the hinge from 90° back to 0°.
    fn show_step(h: &mut crate::scenario::Harness, to: f64) {
        if let Some(Kind::Motion(Mo::MotionStudy { steps, tracks, step, playing, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            *steps = "10".into();
            *tracks = vec![Track {
                card: Default::default(),
                drafts: BTreeMap::new(),
                joint: h.app.session.doc.assembly.joints[0].id,
                index: 0,
                points: vec![(0, "90 deg".into()), (10, "0 deg".into())],
                easings: Vec::new(),
                curves: Vec::new(),
            }];
            (*step, *playing) = (to, false);
        }
        crate::motion_study_job::settle(h);
    }

    /// A step that puts a part back where the design has it shows the part there, after Go to
    /// Start and after the step before it: the pose is shown over the moves from before the
    /// dialog, not over the pose it showed last (#13511).
    #[test]
    fn a_step_that_puts_a_part_back_shows_it_there() {
        let mut h = crate::scenario::Harness::new();
        for (name, x) in [("A", 0), ("B", 30)] {
            h.app.run("component.activate", json!({"component": "root"})).unwrap();
            h.app.run("component.create", json!({ "name": name })).unwrap();
            h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [x, 0, 0]})).unwrap();
        }
        let a = json!({"occurrence": "A:1", "face": [10, 10, 10]});
        h.app.run("joint.create", json!({"type": "revolute", "name": "Hinge", "a": a, "b": {"occurrence": "B:1", "face": [40, 10, 0]}})).unwrap();
        // The design has the hinge at 0°, where the study's last step puts it.
        h.app.run("joint.drive", json!({"joint": "Hinge", "value": 0})).unwrap();
        h.app.start("motion.study");
        h.frames(3);
        show_step(&mut h, 0.0);
        assert_ne!(displaced(&h), 0, "step 0 turns the hinge to 90°");
        show_step(&mut h, 10.0);
        assert_eq!(displaced(&h), 0, "Go to End puts it back where the design has it");
        show_step(&mut h, 9.0);
        assert_ne!(displaced(&h), 0, "the step before turns it again");
        show_step(&mut h, 10.0);
        assert_eq!(displaced(&h), 0, "and the last step puts it back again");
    }

    /// A step solves beside the window: the frame that asks for it returns with the pose that was
    /// shown before, and the step's pose lands on a later frame. A step on a large mechanism took
    /// seconds on the window's thread, and the window froze for as long.
    #[test]
    fn a_step_solves_beside_the_window_and_lands_on_a_later_frame() {
        let mut h = crate::scenario::Harness::new();
        for (name, x) in [("A", 0), ("B", 30)] {
            h.app.run("component.activate", json!({"component": "root"})).unwrap();
            h.app.run("component.create", json!({ "name": name })).unwrap();
            h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [x, 0, 0]})).unwrap();
        }
        let a = json!({"occurrence": "A:1", "face": [10, 10, 10]});
        h.app.run("joint.create", json!({"type": "revolute", "name": "Hinge", "a": a, "b": {"occurrence": "B:1", "face": [40, 10, 0]}})).unwrap();
        h.app.run("joint.drive", json!({"joint": "Hinge", "value": 0})).unwrap();
        h.app.start("motion.study");
        h.frames(3);
        show_step(&mut h, 10.0);
        assert_eq!(displaced(&h), 0, "the last step is where the design has the hinge");
        if let Some(Kind::Motion(Mo::MotionStudy { step, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            *step = 0.0;
        }
        h.frame();
        let solve = crate::motion_study_job::solving(&h.app).expect("step 0 solves on a worker");
        assert_eq!((solve.step, solve.total), (0, 10));
        assert_eq!(displaced(&h), 0, "the frame did not wait for the step");
        crate::motion_study_job::settle(&mut h);
        assert_ne!(displaced(&h), 0, "step 0's pose landed: the hinge at 90°");
    }

    /// W966: the study's first pose waits for the weld beads beside the window, and comes by itself.
    #[test]
    fn a_study_waits_for_the_weld_beads_w966() {
        let mut h = crate::scenario::Harness::new();
        for (name, x) in [("A", 0), ("B", 30)] {
            h.app.run("component.activate", json!({"component": "root"})).unwrap();
            h.app.run("component.create", json!({ "name": name })).unwrap();
            h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [x, 0, 0]})).unwrap();
        }
        let a = json!({"occurrence": "A:1", "face": [10, 10, 10]});
        h.app.run("joint.create", json!({"type": "revolute", "name": "Hinge", "a": a, "b": {"occurrence": "B:1", "face": [40, 10, 0]}})).unwrap();
        h.app.apply_off_thread = Some(std::time::Duration::from_secs(3600));
        let made = |h: &crate::scenario::Harness| match h.app.dialog.as_ref().map(|d| &d.kind) {
            Some(Kind::Motion(Mo::MotionStudy { preview, .. })) => preview.copy.is_some(),
            _ => panic!("the study dialog is open"),
        };
        let held = crate::weld_wait::hold();
        h.app.start("motion.study");
        h.frames(3);
        assert!(!made(&h) && crate::motion_study_job::solving(&h.app).is_none(), "worked out before the bead");
        drop(held);
        h.frames(3);
        show_step(&mut h, 4.0);
        assert!(made(&h));
    }

    /// The operations row's X stops a step solving, and playback with it: the pose shown stays,
    /// and the step is not solved again by itself; picking another step solves that one.
    #[test]
    fn stopping_a_step_solving_keeps_the_pose_shown() {
        let mut h = crate::scenario::Harness::new();
        for (name, x) in [("A", 0), ("B", 30)] {
            h.app.run("component.activate", json!({"component": "root"})).unwrap();
            h.app.run("component.create", json!({ "name": name })).unwrap();
            h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [x, 0, 0]})).unwrap();
        }
        let a = json!({"occurrence": "A:1", "face": [10, 10, 10]});
        h.app.run("joint.create", json!({"type": "revolute", "name": "Hinge", "a": a, "b": {"occurrence": "B:1", "face": [40, 10, 0]}})).unwrap();
        h.app.run("joint.drive", json!({"joint": "Hinge", "value": 0})).unwrap();
        h.app.start("motion.study");
        h.frames(3);
        show_step(&mut h, 10.0);
        if let Some(Kind::Motion(Mo::MotionStudy { step, playing, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            (*step, *playing) = (0.0, true);
        }
        h.frame();
        assert!(crate::motion_study_job::solving(&h.app).is_some(), "a step solves");
        assert!(crate::motion_study_job::cancel(&mut h.app), "its X stops it");
        h.frames(5);
        assert!(crate::motion_study_job::solving(&h.app).is_none(), "not solved again by itself");
        let Some(Kind::Motion(Mo::MotionStudy { playing, step, .. })) = h.app.dialog.as_ref().map(|d| &d.kind) else {
            panic!("no Motion Study dialog");
        };
        assert!(!*playing, "playback stopped with it");
        let at = *step;
        assert_eq!(displaced(&h), 0, "the pose shown before stays");
        show_step(&mut h, if at.round() >= 5.0 { 0.0 } else { 9.0 });
        assert_ne!(displaced(&h), 0, "another step solves again");
    }

    /// While the study plays, the study copy's thread plays every step into its list, each as
    /// playing the step on the copy from the design would (each starts where the one before left
    /// the copy), so a playing study takes its steps from there. The thread ends when play stops,
    /// and the list goes with its copy when the study changes.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_study_s_steps_are_played_ahead_once_for_its_copy() {
        let mut h = crate::scenario::Harness::new();
        for (name, x) in [("A", 0), ("B", 30)] {
            h.app.run("component.activate", json!({"component": "root"})).unwrap();
            h.app.run("component.create", json!({ "name": name })).unwrap();
            h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [x, 0, 0]})).unwrap();
        }
        let a = json!({"occurrence": "A:1", "face": [10, 10, 10]});
        h.app.run("joint.create", json!({"type": "revolute", "name": "Hinge", "a": a, "b": {"occurrence": "B:1", "face": [40, 10, 0]}})).unwrap();
        h.app.start("motion.study");
        h.frames(3);
        show_step(&mut h, 4.0);
        let copy = |h: &crate::scenario::Harness| match h.app.dialog.as_ref().map(|d| &d.kind) {
            Some(Kind::Motion(Mo::MotionStudy { preview, .. })) => preview.copy.clone().expect("the step was played on a copy"),
            _ => panic!("the study dialog is open"),
        };
        let play = |h: &mut crate::scenario::Harness, on: bool| {
            if let Some(Kind::Motion(Mo::MotionStudy { playing, looping, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
                (*playing, *looping) = (on, true);
            }
            h.frames(1);
        };
        let first = copy(&h);
        std::thread::sleep(std::time::Duration::from_millis(200));
        let listed: Vec<u32> = first.poses.listed().poses.keys().copied().collect();
        assert_eq!(listed, [4], "a stopped study plays only the step it shows");
        play(&mut h, true);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while first.poses.listed().poses.len() < 11 {
            assert!(std::time::Instant::now() < deadline, "the thread plays all 11 steps");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        for step in 0..=10 {
            let (played, _) = play_step(&first.design, &first.session, &first.study, step, None).unwrap();
            let listed = first.poses.get(step).unwrap();
            assert_eq!((&listed.0, &listed.1), (&played.0, &played.1), "step {step}");
        }
        assert!(first.poses.listed().warm.is_some(), "the thread keeps where its last step left the copy");
        assert!(!first.poses.get(0).unwrap().0.is_empty(), "step 0 turns the hinge to 90°");
        // Another study: a new copy and list; the old list goes once its copy does.
        let (old, old_generation) = (Arc::downgrade(&first.poses), first.generation);
        drop(first);
        if let Some(Kind::Motion(Mo::MotionStudy { tracks, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            tracks[0].points[1].1 = "45 deg".into();
        }
        // The step shown lands; the thread plays the rest.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let new = loop {
            h.frames(1);
            let new = copy(&h);
            let shown = new.poses.listed().shown;
            if new.generation != old_generation && new.poses.get(shown).is_some() {
                break new;
            }
            assert!(std::time::Instant::now() < deadline, "the new study's shown step is in its list");
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while new.poses.get(10).is_none() {
            assert!(std::time::Instant::now() < deadline, "the thread plays the new study's steps");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(!new.poses.get(10).unwrap().0.is_empty(), "the new study's last step turns the hinge");
        // The old thread lets its list go once it wakes and finds the copy gone.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while old.upgrade().is_some() {
            assert!(std::time::Instant::now() < deadline, "the old list goes with its copy");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        play(&mut h, false);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while new.poses.listed().filling {
            assert!(std::time::Instant::now() < deadline, "stopping play ends the thread");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    /// A study copy's list holds the steps from the shown one on, round past the last step to the
    /// first, never more than its window: its thread plays only those while the study plays, the
    /// others go when the shown step moves, and the thread stops when play does.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_study_copys_list_holds_only_the_steps_ahead_of_the_shown_one() {
        let now = std::time::Duration::ZERO;
        let poses = StepPoses::new(999, 8, 500);
        let pose = || (Vec::new(), None);
        assert_eq!(poses.next(now), Next::Stop, "a stopped study plays nothing ahead");
        assert!(poses.set_playing(true), "play starts a thread");
        assert!(!poses.set_playing(true), "one thread at a time");
        assert_eq!(poses.next(now), Next::Play(500));
        for step in 500..508 {
            poses.put(step, pose());
        }
        poses.put(600, pose());
        assert_eq!(poses.next(now), Next::Wait, "the window is full: the thread waits");
        assert!(poses.get(600).is_none(), "a step past the window is not listed");
        assert!(poses.show(996).is_none());
        assert!(poses.listed().poses.is_empty(), "the steps behind the shown one go");
        for step in [996, 997, 998, 999, 0, 1, 2, 3] {
            assert_eq!(poses.next(now), Next::Play(step), "the window goes round to the first step");
            poses.put(step, pose());
        }
        assert_eq!(poses.next(now), Next::Wait);
        assert!(poses.show(1).is_some(), "a listed step is shown from the list");
        assert_eq!(poses.listed().poses.keys().copied().collect::<Vec<_>>(), [1, 2, 3]);
        assert_eq!(poses.next(now), Next::Play(4));
        // Whatever is shown and played, the list never holds more than the window.
        for i in 0..1000 {
            let shown = (i * 7) % 1000;
            poses.show(shown);
            for ahead in [0, 3, 7, 9, 500] {
                poses.put((shown + ahead) % 1000, pose());
            }
            assert!(poses.listed().poses.len() <= 8, "shown {shown}: {} listed", poses.listed().poses.len());
        }
        poses.set_playing(false);
        assert_eq!(poses.next(now), Next::Stop, "play stops: the thread ends");
        assert!(poses.set_playing(true), "play again starts a new thread");
    }

    /// What a dialog shows goes away when it closes; an exploded view applied with OK stays.
    #[test]
    fn shown_poses_are_put_back() {
        let mut app = SolveApp::new(Session::default(), crate::Services::default());
        app.session.pending_moves.insert(9, solidcraft_engine::doc::IDENTITY);
        let before = app.session.pending_moves.clone();
        let mut m = solidcraft_engine::doc::IDENTITY;
        m[3] = [5.0, 0.0, 0.0, 1.0];
        let shown: BTreeMap<u64, Mat> = [(3, m)].into_iter().collect();
        for (kind, applied, kept) in [("study", true, false), ("explode", false, false), ("explode", true, true)] {
            let mut saved = None;
            display(&mut app, &mut saved, shown.clone());
            assert_eq!(app.session.pending_moves, shown);
            let mo = if kind == "study" {
                Mo::MotionStudy {
                    name: "S".into(),
                    study: None,
                    steps: "10".into(),
                    tracks: vec![],
                    configs: vec![],
                    params: vec![],
                    step: 0.0,
                    playing: false,
                    looping: true,
                    speed: 2,
                    shown: None,
                    saved,
                    error: None,
                    analysis: Box::default(),
                    preview: Box::default(),
                }
            } else {
                Mo::Explode { name: "E".into(), scale: 1.0, preview: None, saved, shown: None, error: None }
            };
            let mut d = Dialog::new(Kind::Motion(mo), vec![]);
            closed(&mut app, &mut d, applied);
            assert_eq!(app.session.pending_moves == shown, kept, "{kind} {applied}");
            app.session.pending_moves = before.clone();
        }
    }

    fn add_explode_parts(app: &mut SolveApp) -> [u64; 2] {
        [("Left", 0), ("Right", 30)].map(|(name, x)| {
            let added = app.run("component.create", json!({"name": name})).unwrap();
            app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]})).unwrap();
            app.run("component.activate", json!({"component": "root"})).unwrap();
            added["occurrence"].as_u64().unwrap()
        })
    }

    #[test]
    fn exploded_view_slider_reuses_the_prepared_layout() {
        let mut h = crate::scenario::Harness::new();
        let [left, right] = add_explode_parts(&mut h.app);
        let view = h.app.run("explode.create", json!({"moves": [{"occurrence": "Right", "translate": [0, 20, 0]}]})).unwrap();
        h.app.start("explode.create");
        assert!(h.app.dialog.is_some());
        // A programmatic view change before the dialog draws its first preview.
        h.app.session.execute("explode.show", &json!({"view": view["view"]})).unwrap();
        let pending = h.app.session.pending_moves.clone();
        let prepared = |app: &SolveApp| {
            let Kind::Motion(Mo::Explode { preview: Some(preview), .. }) = &app.dialog.as_ref().unwrap().kind else {
                panic!("the prepared explode preview");
            };
            std::ptr::from_ref(preview.as_ref())
        };
        h.frame();
        let initial = prepared(&h.app);
        let Kind::Motion(Mo::Explode { scale, .. }) = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("the explode dialog") };
        *scale = 0.5;
        h.frame();
        assert_eq!(prepared(&h.app), initial);
        // The centres are 30 mm apart, so each half-scale move has length 7.5 mm.
        for (id, dx) in [(left, -7.5), (right, 7.5)] {
            let transform = h.app.session.pending_moves[&id];
            assert_eq!([transform[3][0], transform[3][1]], [dx, 0.0]);
        }
        crate::dialogs::cancel(&mut h.app);
        assert_eq!(h.app.session.pending_moves, pending);
    }

    #[test]
    fn exploded_view_slider_checks_both_commands_and_retries_when_the_scale_changes() {
        let mut h = crate::scenario::Harness::new();
        let app = &mut h.app;
        add_explode_parts(app);
        app.session.set_command_check(Some(Arc::new(|id, _, _| if id == "explode.show" { Err("temporary refusal".into()) } else { Ok(()) })));
        let (mut preview, mut saved, mut error) = (None, None, None);
        preview_explode(app, 1.0, &mut preview, &mut saved, &mut error);
        assert_eq!(error.as_deref(), Some("temporary refusal"));

        app.session.set_command_check(None);
        preview_explode(app, 1.0, &mut preview, &mut saved, &mut error);
        assert!(error.is_some() && app.session.pending_moves.is_empty());
        preview_explode(app, 0.5, &mut preview, &mut saved, &mut error);
        assert!(error.is_none());
        assert_eq!(app.session.pending_moves.len(), 2);
    }

    #[test]
    fn configuration_table_and_cells() {
        let v = json!({"columns": ["param:width", "suppress:Fillet1"], "rows": [
            {"name": "Default", "values": {"param:width": "80 mm", "suppress:Fillet1": false}},
            {"name": "Long", "values": {"param:width": "120 mm", "suppress:Fillet1": true}},
        ], "active": "Long"});
        let t = table(&v);
        assert_eq!(t.columns.len(), 2);
        assert_eq!(t.rows[1], ("Long".to_string(), vec!["120 mm".to_string(), "suppressed".to_string()]));
        assert_eq!(t.active.as_deref(), Some("Long"));
        assert_eq!(column_parts("suppress:Fillet1"), ("suppress", "Fillet1"));
        assert_eq!(cell_value("suppress:Fillet1", "Suppressed"), json!(true));
        assert_eq!(cell_value("suppress:Fillet1", "on"), json!(false));
        assert_eq!(cell_value("suppress_occurrence:42", "off"), json!(true));
        assert_eq!(cell_value("suppress_occurrence:42", "false"), json!(false));
        assert_eq!(cell_value("param:width", "90 mm"), json!("90 mm"));
    }

    fn select_rule_parameter(h: &mut crate::scenario::Harness, name: &str) {
        h.step(&json!({"click":{"handle":format!("dialog:Parameter:{name}")}})).unwrap();
        assert!(h.widget("Choose…").is_none(), "parameter choice should close and update the dropdown");
    }

    fn assert_preview_parameter(h: &crate::scenario::Harness, name: &str, value: &str) {
        let cell = crate::scenario::handle_at(&format!("config:preview:param:{name}")).unwrap();
        assert!(
            h.widgets(value).iter().any(|at| egui::pos2(at[0] as f32, at[1] as f32).distance(cell) < 1.0),
            "preview of {name} should show {value}"
        );
    }

    // Kit rows publish identities independently of translated text. Long forms scroll through
    // the same wheel events as a person; assertions still verify the saved rules and geometry.
    // A table row scrolled out of view is not built, so its handle is missing until the form
    // scrolls back up to the table above the rules. A text field scrolled out of view has no
    // handle either, but the kit still publishes its rect, which says which way to scroll.
    fn reveal_config_handle(h: &mut crate::scenario::Harness, handle: &str) {
        for _ in 0..24 {
            let header = crate::scenario::rect_of("dialog:header").unwrap();
            let footer = crate::scenario::rect_of("dialog:footer").unwrap();
            let field = handle.strip_prefix("dialog:").map(|own| format!("dialog:widget:{own}"));
            let at = crate::scenario::handle_at(handle)
                .or_else(|| crate::scenario::rect_of(handle).map(|rect| rect.center()))
                .or_else(|| field.and_then(|field| crate::scenario::rect_of(&field)).map(|rect| rect.center()));
            if handle.starts_with("config:activate:") && at.is_none() {
                h.call("ui.scroll", json!({"x":header.left()+Tokens::get().space_6,"y":(header.bottom()+footer.top())*0.5,"delta":160.0}));
                h.frames(6);
                continue;
            }
            let at = at.unwrap_or_else(|| panic!("missing {handle}: {:?}", h.app.dialog));
            if at.y > header.bottom() + 8.0 && at.y < footer.top() - 8.0 {
                return;
            }
            h.call(
                "ui.scroll",
                json!({"x":header.left()+Tokens::get().space_6,"y":(header.bottom()+footer.top())*0.5,"delta":if at.y >= footer.top()-Tokens::get().space_8 {-160.0} else {160.0}}),
            );
            h.frames(6);
        }
        panic!(
            "could not reveal {handle}: {:?}, header {:?}, footer {:?}",
            crate::scenario::handle_at(handle),
            crate::scenario::rect_of("dialog:header"),
            crate::scenario::rect_of("dialog:footer")
        );
    }

    fn click_config_handle(h: &mut crate::scenario::Harness, handle: &str) {
        reveal_config_handle(h, handle);
        h.step(&json!({"click":{"handle":handle}})).unwrap();
    }

    fn configuration_steps(h: &mut crate::scenario::Harness, steps: &Value) -> Result<(), String> {
        for (index, step) in steps.as_array().ok_or("steps must be an array")?.iter().enumerate() {
            let handle = match step["widget"].as_str() {
                Some("Save Rule") => Some("config:save_rule"),
                Some("Preview Row") => Some("config:preview_row"),
                Some("Apply") => Some("config:activate:Default"),
                Some("Drive parameter") => Some("dialog:Then"),
                Some("Choose…") => Some("config:choice:effect_parameter"),
                Some("Preview: Default") => Some("dialog:section:Preview: Default"),
                _ => step
                    .get("click")
                    .and_then(|c| c.get("handle"))
                    .and_then(Value::as_str)
                    .filter(|h| ["dialog:Value", "dialog:Minimum", "dialog:Maximum"].contains(h)),
            };
            if let Some(handle) = handle {
                click_config_handle(h, handle);
            } else {
                h.step(step).map_err(|error| format!("step {index}: {error}"))?;
            }
        }
        Ok(())
    }

    fn editing_rule() -> crate::scenario::Harness {
        let mut h = crate::scenario::Harness::new();
        h.call("ui.resize", json!({"width":1400,"height":1000}));
        h.app.home.open = false;
        h.app.run("parameters.change", json!({"name":"length","expression":"40 mm"})).unwrap();
        h.app.run("config.configure", json!({"params":["length"]})).unwrap();
        configuration_steps(&mut h, &json!([{"start":"config.table"},{"widget":"Add or edit rule"},{"widget":"Choose…"}])).unwrap();
        select_rule_parameter(&mut h, "length");
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        h
    }

    #[test]
    fn configuration_rule_is_checked_once_off_the_window_thread_and_keeps_its_id() {
        let mut h = editing_rule();
        let before = h.app.session.undo.len();
        let (record, calls) = std::sync::mpsc::channel();
        h.app.session.set_command_check(Some(Arc::new(move |id, _, _| {
            if id == "config.rule" {
                record.send(std::thread::current().id()).unwrap();
            }
            Ok(())
        })));
        let release = hold_work(&mut h);
        click_config_handle(&mut h, "config:save_rule");
        h.frames(2);
        assert!(h.app.computing_since().is_some() && h.app.session.doc.configs.rules.is_empty());
        click_config_handle(&mut h, "config:save_rule");
        assert!(h.app.deferred_queue.is_empty(), "a second click cannot add another rule");
        drop(release);
        until_settled(&mut h);
        assert_ne!(calls.try_recv().unwrap(), std::thread::current().id());
        assert!(calls.try_recv().is_err(), "adopting the result must not check every row again");
        assert_eq!(h.app.session.undo.len(), before + 1);
        let saved = &h.app.session.doc.configs.rules[0];
        assert_eq!(saved.id, "Rule1");
        assert_eq!(saved.length_unit.as_deref(), Some("mm"));

        configuration_steps(&mut h, &json!([{"click":{"handle":"dialog:Value"}},{"key":"A","cmd":true},{"text":"20 mm"}])).unwrap();
        let release = hold_work(&mut h);
        click_config_handle(&mut h, "config:save_rule");
        click_config_handle(&mut h, "config:activate:Default");
        assert!(h.app.deferred_queue.is_empty(), "Apply waits for the checked rule");
        drop(release);
        until_settled(&mut h);
        assert_eq!(h.app.session.doc.configs.rules.len(), 1, "an edit updates the new ID");
        click_config_handle(&mut h, "config:activate:Default");
        until_settled(&mut h);
        assert_eq!(h.app.session.doc.param("length").unwrap().expr, "20 mm", "Apply used the edited rule");
    }

    #[test]
    fn configuration_rule_stop_stays_reachable_in_a_narrow_window() {
        // Beside a tall editor, then above one that takes the whole width.
        for (width, height, browser) in [(1050, 700, false), (920, 640, true)] {
            let mut h = editing_rule();
            h.app.ui.show_browser = browser;
            h.call("ui.resize", json!({"width":width,"height":height}));
            h.frames(4);
            let before = h.app.session.doc.clone();
            let release = hold_work(&mut h);
            click_config_handle(&mut h, "config:save_rule");
            h.frames(4);
            let job = h.app.deferred.as_ref().unwrap();
            let stop = format!("operations:cancel:history:{}", job.serial);
            let progress = job.progress.clone();
            let panel = crate::scenario::rect_of("operations:panel").unwrap();
            let card = crate::scenario::rect_of("dialog:card").unwrap();
            assert!(!card.intersects(panel), "the rule editor {card:?} covers the Stop button on {panel:?}");
            crate::test_support::click(&mut h, &stop);
            assert!(progress.is_cancelled());
            drop(release);
            until_settled(&mut h);
            assert!(h.app.changing_rule.is_none());
            assert_eq!(h.app.session.doc, before);
        }
    }

    #[test]
    fn configuration_rule_cancelled_in_operations_does_not_undo_the_previous_edit() {
        for change_visibility in [false, true] {
            let mut h = editing_rule();
            let before = h.app.session.doc.clone();
            let steps = h.app.session.undo.len();
            let hidden = h.app.session.visibility.hidden_origin.clone();
            let release = hold_work(&mut h);
            click_config_handle(&mut h, "config:save_rule");
            let serial = h.app.changing_rule.as_ref().unwrap().serial;
            if change_visibility {
                // This edit has its own Undo step even though it keeps the same document.
                let show = hidden.iter().any(|name| name == "XY");
                h.app.run("browser.visibility", json!({"items":["XY"],"visible":show})).unwrap();
                assert_ne!(h.app.session.visibility.hidden_origin, hidden);
            }
            h.app.undo_or_redo("edit.undo");
            assert!(h.app.deferred_queue.first().is_some_and(|(id, _, _)| id == "edit.undo"));
            crate::operations::cancel(&mut h.app, &format!("history:{serial}")).unwrap();
            drop(release);
            until_settled(&mut h);
            assert!(h.app.changing_rule.is_none());
            assert_eq!(h.app.session.doc, before);
            assert_eq!(h.app.session.visibility.hidden_origin, hidden);
            assert_eq!(h.app.session.undo.len(), steps);
        }
    }

    #[test]
    fn cancelling_a_queued_rule_keeps_the_edit_that_ran_before_it() {
        let mut h = editing_rule();
        let parameter = hold_work(&mut h);
        h.app.run_heavy("parameters.change", json!({"name":"length","expression":"45 mm"})).unwrap();
        click_config_handle(&mut h, "config:save_rule");
        let serial = h.app.changing_rule.as_ref().unwrap().serial;
        assert!(h.app.deferred_queue.first().is_some_and(|(_, _, asked)| *asked == serial));

        // Let the parameter land and the rule start, keeping its answer back until Stop.
        let rule = hold_work(&mut h);
        drop(parameter);
        h.app.land_changes();
        h.frames(1);
        assert!(h.app.deferred.as_ref().is_some_and(|job| job.serial == serial));
        assert_eq!(h.app.session.doc.param("length").unwrap().expr, "45 mm");
        let applied = h.app.session.doc.clone();
        let step = h.app.session.undo.last().unwrap().id;

        h.app.undo_or_redo("edit.undo");
        assert!(h.app.deferred_queue.first().is_some_and(|(id, _, _)| id == "edit.undo"));
        crate::operations::cancel(&mut h.app, &format!("history:{serial}")).unwrap();
        drop(rule);
        until_settled(&mut h);
        assert_eq!(h.app.session.doc, applied);
        assert_eq!(h.app.session.undo.last().unwrap().id, step);
        h.app.undo_or_redo("edit.undo");
        until_settled(&mut h);
        assert_eq!(h.app.session.doc.param("length").unwrap().expr, "40 mm");
    }

    #[test]
    fn configuration_rule_refused_after_a_queued_undo_keeps_the_table() {
        let mut h = editing_rule();
        let configured = h.app.session.doc.clone();
        let step = h.app.session.undo.last().unwrap().id;
        let effect = json!({"type":"drive_parameter","parameter":"length","expression":"30 mm"});
        h.app.run_now("config.rule", json!({"rule":{"id":"Rule1","name":"Other","condition":{"type":"always"},"effect":effect}})).unwrap();
        h.frames(2);

        // Removing Rule1 changes the list Save saw. Undo behind the refused Save
        // must not take back the creation of the table as well.
        let release = hold_work(&mut h);
        h.app.run_heavy("edit.undo", json!({})).unwrap();
        click_config_handle(&mut h, "config:save_rule");
        h.app.undo_or_redo("edit.undo");
        assert!(matches!(h.app.deferred_queue.as_slice(), [(save, ..), (undo, ..)] if save == "config.rule" && undo == "edit.undo"));
        drop(release);
        until_settled(&mut h);
        assert_eq!(h.app.session.doc, configured);
        assert_eq!(h.app.session.undo.last().unwrap().id, step);
        let Some(Kind::Motion(Mo::Configurations { error, .. })) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("configurations closed") };
        assert!(error.is_some(), "the rule list changed while Save waited");
    }

    #[test]
    fn configuration_rule_stop_and_refusal_keep_the_draft_for_retry() {
        let mut h = editing_rule();
        let before = h.app.session.doc.clone();
        let release = hold_work(&mut h);
        click_config_handle(&mut h, "config:save_rule");
        h.app.cancel_computing();
        drop(release);
        h.frames(2);
        assert_eq!(h.app.session.doc, before);
        configuration_steps(
            &mut h,
            &json!([
                {"widget":"Drive parameter"},{"widget":"Range"},
                {"click":{"handle":"dialog:Minimum"}},{"key":"A","cmd":true},{"text":"100 mm"}
            ]),
        )
        .unwrap();
        let release = hold_work(&mut h);
        click_config_handle(&mut h, "config:save_rule");
        h.app.undo_or_redo("edit.undo");
        drop(release);
        until_settled(&mut h);
        assert_eq!(h.app.session.doc, before);
        let Some(Kind::Motion(Mo::Configurations { error, .. })) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("configurations closed") };
        assert!(error.as_deref().is_some_and(|e| e.contains("restricts the final value")), "{error:?}");
        configuration_steps(&mut h, &json!([{"click":{"handle":"dialog:Minimum"}},{"key":"A","cmd":true},{"text":"1 mm"}])).unwrap();
        click_config_handle(&mut h, "config:save_rule");
        until_settled(&mut h);
        assert_eq!(h.app.session.doc.configs.rules[0].id, "Rule1");
    }

    #[test]
    fn configuration_rule_redone_while_waiting_for_a_weld_keeps_the_editor() {
        let mut h = editing_rule();
        let beads = crate::weld_wait::hold();
        click_config_handle(&mut h, "config:save_rule");
        assert!(crate::weld_wait::waiting(&h.app));
        h.app.undo_or_redo("edit.undo");
        h.frames(2);
        assert!(h.app.changing_rule.is_none() && h.app.session.doc.configs.rules.is_empty());
        let release = hold_work(&mut h);
        h.app.undo_or_redo("edit.redo");
        assert!(crate::weld_wait::waiting(&h.app));
        drop(beads);
        h.frames(2);
        assert!(h.app.deferred.is_some() && h.app.session.doc.configs.rules.is_empty());
        drop(release);
        until_settled(&mut h);
        let Some(Kind::Motion(Mo::Configurations { rule_editor, .. })) = h.app.dialog.as_ref().map(|d| &d.kind) else {
            panic!("configurations closed")
        };
        assert_eq!(rule_editor.rule.id, "Rule1");
    }

    #[test]
    fn configuration_rule_does_not_replace_an_intervening_edit_or_a_reopened_dialogs_draft() {
        let mut h = editing_rule();
        let release = hold_work(&mut h);
        click_config_handle(&mut h, "config:save_rule");
        let effect = json!({"type":"drive_parameter","parameter":"length","expression":"30 mm"});
        h.app.run_now("config.rule", json!({"rule":{"id":"Rule1","name":"Other","condition":{"type":"always"},"effect":effect}})).unwrap();
        drop(release);
        until_settled(&mut h);
        assert_eq!(h.app.session.doc.configs.rules[0].name, "Other");
        let release = hold_work(&mut h);
        click_config_handle(&mut h, "config:save_rule");
        crate::dialogs::cancel(&mut h.app);
        h.app.start("config.table");
        h.frames(2);
        drop(release);
        until_settled(&mut h);
        let rules = &h.app.session.doc.configs.rules;
        assert_eq!(rules.len(), 2);
        assert_eq!(rules[1].id, "Rule2");
        let Some(Kind::Motion(Mo::Configurations { rule_editor, .. })) = h.app.dialog.as_ref().map(|d| &d.kind) else {
            panic!("configurations closed")
        };
        assert!(rule_editor.rule.id.is_empty(), "the new editor did not adopt the first editor's ID");
    }

    #[test]
    fn configuration_compound_condition_and_rule_order_are_editable_in_dialog() {
        let mut h = crate::scenario::Harness::new();
        h.call("ui.resize", json!({"width":1400,"height":1100}));
        configuration_steps(
            &mut h,
            &json!([
                {"call":"engine.execute","params":{"command":"parameters.change","params":{"name":"length","expression":"40 mm"}}},
                {"call":"engine.execute","params":{"command":"config.configure","params":{"params":["length"]}}},
                {"start":"config.table"},{"widget":"Add or edit rule"},
                {"widget":"Always"},{"click":{"handle":"dialog:When:All"}},{"widget":"Always"},{"click":{"handle":"dialog:When:Parameter"}},
                {"widget":"Choose…"}
            ]),
        )
        .unwrap();
        select_rule_parameter(&mut h, "length");
        click_config_handle(&mut h, "config:save_rule");
        assert!(!h.app.session.doc.configs.rules.is_empty(), "{:?}", h.app.dialog);
        assert!(
            matches!(&h.app.session.doc.configs.rules[0].condition,solidcraft_engine::doc::config::RuleCondition::All{conditions} if matches!(&conditions[0],solidcraft_engine::doc::config::RuleCondition::Parameter{..})),
            "{:?}",
            h.app.dialog
        );
        configuration_steps(&mut h, &json!([
            {"call":"engine.execute","params":{"command":"config.rule","params":{"rule":{"id":"last","name":"Last drive","condition":{"type":"always"},"effect":{"type":"drive_parameter","parameter":"length","expression":"20 mm"}}}}},
            {"widget":"Preview Row"},{"widget":"Preview: Default"}
        ])).unwrap();
        reveal_config_handle(&mut h, "config:preview:param:length");
        assert_preview_parameter(&h, "length", "20 mm");
        assert_eq!(h.app.session.doc.param("length").unwrap().expr, "40 mm");
        click_config_handle(&mut h, "config:rule:last:up");
        click_config_handle(&mut h, "config:preview_row");
        assert_eq!(h.app.session.doc.configs.rules[0].id, "last");
        reveal_config_handle(&mut h, "config:preview:param:length");
        assert_preview_parameter(&h, "length", "10");
        assert_eq!(h.app.session.doc.param("length").unwrap().expr, "40 mm");
    }

    #[test]
    fn configuration_rule_tables_keep_actions_and_preview_bands_at_small_widths() {
        for width in [1280, 720] {
            let mut h = crate::scenario::Harness::new();
            h.call("ui.resize", json!({"width":width,"height":720}));
            h.run(&json!([
                {"call":"engine.execute","params":{"command":"parameters.change","params":{"name":"length","expression":"40 mm"}}},
                {"call":"engine.execute","params":{"command":"config.configure","params":{"params":["length"]}}},
                {"call":"engine.execute","params":{"command":"config.rule","params":{"rule":{"id":"drive","name":"Drive length","condition":{"type":"always"},"effect":{"type":"drive_parameter","parameter":"length","expression":"20 mm"}}}}},
                {"start":"config.table"}
            ])).unwrap();
            click_config_handle(&mut h, "config:rule:drive:enabled");
            assert!(!h.app.session.doc.configs.rules[0].enabled);
            click_config_handle(&mut h, "config:rule:drive:enabled");
            assert!(h.app.session.doc.configs.rules[0].enabled);
            let before = h.app.session.doc.clone();
            configuration_steps(&mut h, &json!([{"widget":"Preview Row"},{"widget":"Preview: Default"}])).unwrap();
            reveal_config_handle(&mut h, "config:preview:param:length");
            assert_preview_parameter(&h, "length", "20 mm");
            assert!(h.widget("Matched").is_some());
            click_config_handle(&mut h, "dialog:table:configuration_preview:group:parameters");
            assert!(crate::scenario::handle_at("config:preview:param:length").is_none());
            click_config_handle(&mut h, "dialog:table:configuration_preview:group:parameters");
            assert!(crate::scenario::handle_at("config:preview:param:length").is_some());
            assert_eq!(h.app.session.doc, before, "preview and its section bands leave the design unchanged");
        }
    }

    #[test]
    fn configuration_rule_editor_creates_previews_edits_and_applies_driven_value() {
        let mut h = crate::scenario::Harness::new();
        h.call("ui.resize", json!({"width":1400,"height":1000}));
        configuration_steps(
            &mut h,
            &json!([
                {"call":"engine.execute","params":{"command":"parameters.change","params":{"name":"length","expression":"40 mm"}}},
                {"call":"engine.execute","params":{"command":"solid.box","params":{"length":"length","width":10,"height":10}}},
                {"call":"engine.execute","params":{"command":"config.configure","params":{"params":["length"]}}},
                {"start":"config.table"},
                {"widget":"Add or edit rule"},
                {"widget":"Choose…"}
            ]),
        )
        .unwrap();
        select_rule_parameter(&mut h, "length");
        configuration_steps(
            &mut h,
            &json!([
                {"widget":"Save Rule"}
            ]),
        )
        .unwrap();
        assert_eq!(h.app.session.doc.configs.rules.len(), 1);
        assert_eq!(h.app.session.doc.param("length").unwrap().expr, "40 mm");
        let before = h.app.session.doc.clone();
        configuration_steps(&mut h, &json!([{"widget":"Preview Row"}])).unwrap();
        assert_eq!(h.app.session.doc, before);
        configuration_steps(&mut h, &json!([{"widget":"Apply"}])).unwrap();
        assert_eq!(h.app.session.doc.param("length").unwrap().expr, "10");
        assert_eq!(h.app.session.doc.eval("length", solidcraft_engine::doc::expr::Kind::Length).unwrap(), 10.0);
        assert!(h.app.session.doc.configuration_matches());
        configuration_steps(
            &mut h,
            &json!([
                {"click":{"handle":"dialog:Value"}},{"key":"A","cmd":true},{"text":"20 mm"},{"widget":"Save Rule"},
                {"widget":"Apply"}
            ]),
        )
        .unwrap();
        assert_eq!(h.app.session.doc.param("length").unwrap().expr, "20 mm");
        assert_eq!(h.app.session.doc.configs.rows[0].cells[0], "40 mm");
        let before = h.app.session.doc.clone();
        configuration_steps(
            &mut h,
            &json!([
                {"widget":"Drive parameter"},{"widget":"Range"},
                {"click":{"handle":"dialog:Minimum"}},{"key":"A","cmd":true},{"text":"100 mm"},{"widget":"Save Rule"}
            ]),
        )
        .unwrap();
        assert_eq!(h.app.session.doc, before, "failed rule edit is atomic");
        assert!(
            h.widget("configuration rules: rule `New rule` restricts the final value").is_some()
                || h.output
                    .accesskit_update
                    .as_ref()
                    .unwrap()
                    .nodes
                    .iter()
                    .any(|(_, n)| n.label().or(n.value()).is_some_and(|text| text.contains("restricts the final value")))
        );
    }

    #[test]
    fn configuration_component_and_face_pickers_start_fresh_and_clear_inherited() {
        // 1000 wide: the view is narrower than the table's card (in a window under 960 the card
        // lies along the view's bottom instead).
        for (component, width) in [(true, 1400), (false, 1000)] {
            let mut h = crate::scenario::Harness::new();
            h.call("ui.resize", json!({"width":width,"height":720}));
            if component {
                h.call("engine.execute", json!({"command":"component.create","params":{"name":"Part"}}));
            }
            h.run(&json!([
                {"call":"engine.execute","params":{"command":"solid.box","params":{"length":10,"width":10,"height":10,"body_name":"Block"}}},
                {"start":"config.table"}, {"widget":"Add column"}
            ]))
            .unwrap();
            if component {
                h.step(&json!({"widget":"Part (component appearance)"})).unwrap();
                assert!(h.widget("Component: Part").is_some());
            } else {
                h.run(&json!([{"widget":"Face Appearance"},{"widget":"Faces on Block"},{"widget":"+z"}])).unwrap();
                assert!(h.widget("Face: Block / +z").is_some());
            }
            assert_eq!(h.app.session.doc.configs.rows.len(), 1);
            h.run(&json!([{"widget":"Library"},{"widget":"ABS - Red"},{"widget":"Apply"}])).unwrap();
            if component {
                assert_eq!(h.app.session.doc.appearances.components.values().next().unwrap().name, "ABS - Red");
            } else {
                assert_eq!(h.app.session.doc.appearances.faces[0].look.name, "ABS - Red");
                assert!(h.app.session.doc.appearances.faces[0].strict_name);
            }
            h.run(&json!([{"widget":"Library"},{"widget":"Follow inherited appearance"},{"widget":"Apply"}])).unwrap();
            assert!(h.app.session.doc.appearances.components.is_empty());
            assert!(h.app.session.doc.appearances.faces.is_empty());
            crate::scenario::check(&mut h, &json!({"windows_fit":{"max_width":Tokens::get().form_card_width * 3.0}})).unwrap();
        }
    }

    #[test]
    fn configuration_annulus_picker_exposes_both_certificates_despite_shared_legacy_name() {
        let mut h = crate::scenario::Harness::new();
        h.call("ui.resize", json!({"width":1400,"height":900}));
        h.run(&json!([
            {"call":"engine.execute","params":{"command":"sketch.create","params":{"plane":"XY"}}},
            {"call":"engine.execute","params":{"command":"sketch.circle.center","params":{"center":[0,0],"radius":10,"id":"outer"}}},
            {"call":"engine.execute","params":{"command":"sketch.circle.center","params":{"center":[0,0],"radius":9.999,"id":"inner"}}},
            {"call":"engine.execute","params":{"command":"sketch.finish","params":{}}},
            {"call":"engine.execute","params":{"command":"solid.extrude","params":{"distance":10,"profiles":[{"point":[9.9995,0]}],"body_name":"Ring"}}},
            {"start":"config.table"},{"widget":"Add column"},{"widget":"Face Appearance"},{"widget":"Faces on Ring"}
        ]))
        .unwrap();
        assert!(h.widget("side:outer").is_some());
        assert!(h.widget("side:inner").is_some());
        h.run(&json!([{"widget":"side:outer"},{"widget":"Library"},{"widget":"ABS - Red"},{"widget":"Apply"}])).unwrap();
        let solidcraft_engine::doc::config::Column::FaceAppearance(target) = &h.app.session.doc.configs.columns[0] else { panic!() };
        assert!(matches!(&target.certificate, Some(solidcraft_engine::doc::config::FaceCertificate::ExtrudeSide { curve, .. }) if curve == "outer"));
        let state = h.app.session.model.state();
        let body = state.body("Ring").unwrap();
        // The outer circle, one closed curve, is one wall face.
        let indices = h.app.session.doc.configuration_face_indices(body, target).unwrap();
        assert_eq!(indices.len(), 1);
        let painted = h.app.session.doc.face_colors(body);
        assert_eq!(painted.len(), 1);
        assert!(painted.iter().all(|(index, _)| indices.contains(index)));
    }

    #[test]
    fn configuration_style_picker_applies_then_inherits_material() {
        let steps: Value = serde_json::from_str(include_str!("../tests/scenarios/s80_configuration_styles.json")).unwrap();
        let mut harness = crate::scenario::Harness::new();
        for step in steps.as_array().unwrap() {
            harness.step(step).unwrap();
            match step.get("shot").and_then(Value::as_str) {
                Some("configuration_red") => {
                    let look = harness.app.session.doc.appearances.bodies.get("Block").unwrap();
                    assert_eq!(look.color, [196, 40, 40]);
                    assert!(harness.app.session.doc.configuration_matches());
                }
                Some("configuration_default") => {
                    assert!(!harness.app.session.doc.appearances.bodies.contains_key("Block"));
                    let state = harness.app.session.model.state();
                    let body = state.body("Block").unwrap();
                    let look = harness.app.session.doc.body_look("Block", body.feature).unwrap();
                    assert_eq!(look.name, "Steel");
                    assert_eq!(look.color, [158, 164, 172]);
                    assert!(harness.app.session.doc.configuration_matches());
                }
                _ => {}
            }
        }
    }

    #[test]
    fn configuration_table_actions_stay_on_one_line_at_normal_and_narrow_widths() {
        // 1000 wide: the view is narrower than the table's card (in a window under 960 the card
        // lies along the view's bottom instead).
        for width in [1400, 1000] {
            let mut harness = crate::scenario::Harness::new();
            harness.call("ui.resize", json!({"width": width, "height": 720}));
            harness
                .run(&json!([
                    {"call":"engine.execute","params":{"command":"solid.box","params":{"length":40,"width":20,"height":10,"body_name":"Block"}}},
                    {"start":"config.table"}
                ]))
                .unwrap();
            assert_single_line(&harness, "Configuration");
            for name in ["span", "thickness", "depth", "clearance"] {
                harness.call("engine.execute", json!({"command":"parameters.change","params":{"name":name,"expression":"10 mm"}}));
            }
            harness
                .run(&json!([
                    {"call":"engine.execute","params":{"command":"config.configure","params":{
                        "params":["span","thickness","depth","clearance"],"materials":["Block"],"appearances":["Block"]
                    }}},
                    {"call":"engine.execute","params":{"command":"config.row","params":{"name":"Default","values":{"param:span":"20 mm"}}}}
                ]))
                .unwrap();
            harness.frames(4);
            for label in ["Configuration", "Active", "Apply", "Add configuration", "Add column"] {
                assert_single_line(&harness, label);
            }
            crate::scenario::check(&mut harness, &json!({"windows_fit":{"max_width":Tokens::get().form_card_width * 3.0}})).unwrap();
            for name in ["span", "thickness", "depth", "clearance"] {
                harness.call("engine.execute", json!({"command":"config.column","params":{"param":name,"delete":true}}));
            }
            harness.call("engine.execute", json!({"command":"config.column","params":{"appearance":"Block","delete":true}}));
            assert_single_line(&harness, "Material: Block");
            harness.call("engine.execute", json!({"command":"config.column","params":{"material":"Block","delete":true}}));
            harness.call("engine.execute", json!({"command":"config.column","params":{"feature":"Box1"}}));
            assert_single_line(&harness, "Suppress: Box1");
        }
        fn assert_single_line(harness: &crate::scenario::Harness, label: &str) {
            let tree = harness.output.accesskit_update.as_ref().unwrap();
            let bounds = tree
                .nodes
                .iter()
                .filter(|(_, n)| n.label() == Some(label) || n.value() == Some(label))
                .filter_map(|(_, n)| n.bounds())
                .collect::<Vec<_>>();
            assert!(
                !bounds.is_empty(),
                "missing {label}; labels/values: {:?}",
                tree.nodes.iter().filter_map(|(_, n)| n.label().or(n.value())).collect::<Vec<_>>()
            );
            assert!(bounds.iter().all(|b| b.y1 - b.y0 <= Tokens::get().control_height as f64), "{label} wrapped: {bounds:?}");
        }
    }

    /// H71: the animation of a design with a weld is saved beside the window: listed as under way, told once it is there,
    /// and the design keeps no study.
    #[test]
    fn an_animation_of_a_welded_design_is_saved_beside_the_window_h71() {
        #[cfg(not(target_arch = "wasm32"))]
        if solidcraft_engine::capture::installed().is_none() {
            solidcraft_engine::capture::install(std::sync::Arc::new(|scene, cam, w, h| {
                let (rgba, renderer) = solidcraft_gpu::env::headless_rgba(scene, cam, w, h)?;
                Ok(solidcraft_engine::capture::Picture { rgba, renderer })
            }));
        }
        let mut h = crate::scenario::Harness::new();
        h.app.run("parameters.add", json!({"name":"gap","expression":"0 mm"})).unwrap();
        for (name, height, z) in [("Under", 1.5, "-1.5 mm - gap"), ("Top", 1.0, "0 mm")] {
            h.app.run("component.activate", json!({"component": "root"})).unwrap();
            h.app.run("component.create", json!({"name": name, "grounded": false})).unwrap();
            h.app.run("solid.box", json!({"length":60,"width":40,"height":height,"corner":[-30, -20, z],"body_name":name})).unwrap();
        }
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.app.run("config.configure", json!({"params":["gap"]})).unwrap();
        h.app.run("config.row", json!({"name":"Far","values":{"param:gap":"5 mm"}})).unwrap();
        let (_, face) = h.app.session.world_state().unwrap().body("Top").unwrap().body.nearest_face([0.0, 0.0, 1.0].into()).unwrap();
        let picks = json!({"point":[{"body":"Top","index":face,"face":[0.0,0.0,1.0]}]});
        h.app.run("weld.create", json!({"weld_type":"spot","size":{"d":5},"picks":picks})).unwrap();
        h.app.apply_off_thread = Some(std::time::Duration::from_secs(3600));

        let path = h.dir.join("apart.gif").to_string_lossy().into_owned();
        let study = json!({"name":"Apart","steps":2,"configs":[{"step":1,"config":"Far"}]});
        save_animation(&mut h.app, study, json!({"path":path,"samples":2,"width":16,"height":16}), path.clone());
        assert_eq!(h.app.animations.len(), 1, "beside the window");
        assert!(crate::operations::current(&h.app).iter().any(|row| row.key.starts_with("animation:")), "listed");
        let began = std::time::Instant::now();
        while !h.app.animations.is_empty() && began.elapsed() < std::time::Duration::from_secs(120) {
            std::thread::sleep(std::time::Duration::from_millis(5));
            h.frames(1);
        }
        assert!(h.app.status.as_ref().is_some_and(|s| !s.2), "{:?}", h.app.status);
        assert!(std::fs::read(&path).unwrap().starts_with(b"GIF89a"));
        assert!(h.app.session.doc.assembly.studies.is_empty(), "exporting saves no study");
    }

    /// Export Animation saves the study the dialog shows (its keys need not be saved) as a GIF,
    /// also when the name is typed without `.gif`, and the design keeps no study. The GIF plays
    /// at the dialog's rate: its 5 frames (steps 0 to 4) last 5/24 s, in hundredths.
    /// #31525: Motion Study opens at a card's width, and takes the wide form only once it has a
    /// key to show in its table.
    #[test]
    fn a_motion_study_is_a_cards_width_until_it_has_a_key() {
        let mut h = crate::scenario::Harness::new();
        for (name, x) in [("A", 0), ("B", 30)] {
            h.app.run("component.activate", json!({"component": "root"})).unwrap();
            h.app.run("component.create", json!({ "name": name })).unwrap();
            h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [x, 0, 0]})).unwrap();
        }
        let a = json!({"occurrence": "A:1", "face": [10, 10, 10]});
        h.app.run("joint.create", json!({"type": "revolute", "a": a, "b": {"occurrence": "B:1", "face": [40, 10, 0]}})).unwrap();
        h.app.start("motion.study");
        h.frames(3);
        let card = Tokens::get().form_card_width;
        let width = |h: &crate::scenario::Harness| crate::dialogs::card_width(h.app.dialog.as_ref().expect("the Motion Study dialog"));
        assert_eq!(width(&h), card, "no key yet: a card's width");
        crate::scenario::check(&mut h, &json!({"windows_fit": {"max_width": card * 1.5}})).expect("the window is drawn about a card wide");
        let joint = h.app.session.doc.assembly.joints[0].id;
        let Some(Kind::Motion(Mo::MotionStudy { tracks, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) else {
            panic!("no Motion Study dialog");
        };
        *tracks = vec![Track {
            card: Default::default(),
            drafts: BTreeMap::new(),
            joint,
            index: 0,
            points: vec![(0, "0 deg".into()), (4, "90 deg".into())],
            easings: Vec::new(),
            curves: Vec::new(),
        }];
        assert_eq!(width(&h), card * 3.0, "with a key the table gets the wide form");
        h.frames(3);
        crate::scenario::check(&mut h, &json!({"dialog_docked": {"min": card * 3.0 - 4.0, "max": card * 3.0 + 2.0}}))
            .expect("the window is drawn in the wide form");
    }

    #[test]
    fn export_animation_saves_the_dialogs_study_as_a_gif() {
        // Drawn as the CLI draws (the headless device), as scenario shots are.
        #[cfg(not(target_arch = "wasm32"))]
        if solidcraft_engine::capture::installed().is_none() {
            solidcraft_engine::capture::install(std::sync::Arc::new(|scene, cam, w, h| {
                let (rgba, renderer) = solidcraft_gpu::env::headless_rgba(scene, cam, w, h)?;
                Ok(solidcraft_engine::capture::Picture { rgba, renderer })
            }));
        }
        let mut h = crate::scenario::Harness::new();
        for (name, x) in [("A", 0), ("B", 30)] {
            h.app.run("component.activate", json!({"component": "root"})).unwrap();
            h.app.run("component.create", json!({ "name": name })).unwrap();
            h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [x, 0, 0]})).unwrap();
        }
        let a = json!({"occurrence": "A:1", "face": [10, 10, 10]});
        h.app.run("joint.create", json!({"type": "revolute", "a": a, "b": {"occurrence": "B:1", "face": [40, 10, 0]}})).unwrap();
        h.app.start("motion.study");
        h.frames(3);
        let Some(Kind::Motion(Mo::MotionStudy { name, steps, tracks, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) else {
            panic!("no Motion Study dialog");
        };
        *name = "Swing".into();
        *steps = "4".into();
        *tracks = vec![Track {
            card: Default::default(),
            drafts: BTreeMap::new(),
            joint: h.app.session.doc.assembly.joints[0].id,
            index: 0,
            points: vec![(0, "0 deg".into()), (4, "90 deg".into())],
            easings: Vec::new(),
            curves: Vec::new(),
        }];
        let dir = h.dir.clone();
        h.app.services.pick_save = Some(Box::new(move |name, extensions| {
            assert_eq!((name, extensions), ("Swing.gif", &["gif", "apng"][..]));
            Box::pin(std::future::ready(Some(dir.join("swing").to_string_lossy().into_owned())))
        }));
        h.frames(2);
        h.step(&json!({"widget": "Export Animation…"})).unwrap();
        h.frames(3);
        let gif = std::fs::read(h.dir.join("swing.gif")).unwrap();
        assert!(gif.starts_with(b"GIF89a"), "{:?}", h.app.status);
        assert!(h.app.status.as_ref().is_some_and(|s| !s.2), "{:?}", h.app.status);
        // Each frame's delay, from its graphic control block (after the 256-colour table).
        let (mut at, mut delays) = (13 + 768, Vec::new());
        while gif[at] != 0x3B {
            if gif[at] == 0x21 && gif[at + 1] == 0xF9 {
                delays.push(u16::from_le_bytes([gif[at + 4], gif[at + 5]]));
            }
            at += if gif[at] == 0x2C { 11 } else { 2 };
            while gif[at] != 0 {
                at += usize::from(gif[at]) + 1;
            }
            at += 1;
        }
        assert_eq!(delays, [4, 4, 5, 4, 4], "24 frames a second");
        assert!(h.app.session.doc.assembly.studies.is_empty(), "exporting saves no study");
    }

    /// Export Animation says when frames stand still: a motion a contact set stops partway, and a
    /// joint that can move nothing.
    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn export_animation_says_when_frames_stand_still() {
        if solidcraft_engine::capture::installed().is_none() {
            solidcraft_engine::capture::install(std::sync::Arc::new(|scene, cam, w, h| {
                let (rgba, renderer) = solidcraft_gpu::env::headless_rgba(scene, cam, w, h)?;
                Ok(solidcraft_engine::capture::Picture { rgba, renderer })
            }));
        }
        let mut h = crate::scenario::Harness::new();
        for (name, x) in [("A", 0), ("B", 20)] {
            h.app.run("component.activate", json!({"component": "root"})).unwrap();
            h.app.run("component.create", json!({ "name": name })).unwrap();
            h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]})).unwrap();
        }
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        let a = h.app.session.doc.occurrences[0].id;
        h.app.run("occurrence.ground", json!({"occurrence": a, "grounded": true})).unwrap();
        h.app.run("joint.create", json!({"type": "slider", "a": {"face": [10, 5, 5]}, "b": {"face": [20, 5, 5]}, "name": "Rail"})).unwrap();
        h.app.run("contact.create", json!({"occurrences": ["A", "B"]})).unwrap();
        // B is driven into A: they touch partway, and every later frame shows them touching.
        let dir = h.dir.clone();
        let params = json!({"name": "Push", "steps": 4, "keys": [{"joint": "Rail", "points": [[0, 10], [4, -10]]}]});
        h.app.services.pick_save = Some(Box::new(move |_, _| Box::pin(std::future::ready(Some(dir.join("push").to_string_lossy().into_owned())))));
        super::export_animation(&mut h.app, params.clone(), "Push");
        h.frames(3);
        assert!(h.dir.join("push.gif").exists(), "{:?}", h.app.status);
        let said = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
        assert!(said.starts_with("Saved ") && said.contains("frame 4") && said.contains("would pass through"), "{said}");
        h.app.run("joint.edit", json!({"joint": "Rail", "suppressed": true})).unwrap();
        super::export_animation(&mut h.app, params, "Push");
        h.frames(3);
        let said = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
        assert!(said.starts_with("Saved ") && said.contains("Rail is suppressed"), "{said}");
    }

    /// Export Animation takes the viewport's section planes, its slices and its hatch setting
    /// (#30192): with `hatch: false` the cut faces stay plain in every frame, and a slice stays a
    /// slab of two cuts.
    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn export_animation_takes_the_viewport_sections_slices_and_hatch_setting() {
        use std::sync::{Arc, Mutex};
        // Drawn as the CLI draws (the headless device); each scene's cut count and plain cut faces
        // are kept, from this test's thread only (the renderer is the process's).
        let seen: Arc<Mutex<Vec<(usize, bool)>>> = Arc::new(Mutex::new(Vec::new()));
        let me = std::thread::current().id();
        let mine: Arc<solidcraft_engine::capture::Renderer> = Arc::new({
            let seen = Arc::clone(&seen);
            move |scene, cam, w, h| {
                if std::thread::current().id() == me {
                    seen.lock().unwrap().push((scene.clip.len(), scene.plain_cap));
                }
                let (rgba, renderer) = solidcraft_gpu::env::headless_rgba(scene, cam, w, h)?;
                Ok(solidcraft_engine::capture::Picture { rgba, renderer })
            }
        });
        let mut h = crate::scenario::Harness::new();
        for (name, x) in [("A", 0), ("B", 30)] {
            h.app.run("component.activate", json!({"component": "root"})).unwrap();
            h.app.run("component.create", json!({ "name": name })).unwrap();
            h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [x, 0, 0]})).unwrap();
        }
        let a = json!({"occurrence": "A:1", "face": [10, 10, 10]});
        h.app.run("joint.create", json!({"type": "revolute", "a": a, "b": {"occurrence": "B:1", "face": [40, 10, 0]}})).unwrap();
        h.app.run("inspect.section", json!({"plane": "XZ", "at": 10, "hatch": false, "slice": 2})).unwrap();
        h.app.start("motion.study");
        h.frames(3);
        let Some(Kind::Motion(Mo::MotionStudy { steps, tracks, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) else {
            panic!("no Motion Study dialog");
        };
        *steps = "2".into();
        *tracks = vec![Track {
            card: Default::default(),
            drafts: BTreeMap::new(),
            joint: h.app.session.doc.assembly.joints[0].id,
            index: 0,
            points: vec![(0, "0 deg".into()), (2, "90 deg".into())],
            easings: Vec::new(),
            curves: Vec::new(),
        }];
        let dir = h.dir.clone();
        h.app.services.pick_save = Some(Box::new(move |_, _| Box::pin(std::future::ready(Some(dir.join("cut.gif").to_string_lossy().into_owned())))));
        h.frames(2);
        // Other tests install their renderers for the whole process without a lock
        // (`test_picture_renderer`), so one may replace this one during the export; then the
        // export runs again. A frame this renderer saw is still the export's own scene.
        let mut drawn = Vec::new();
        for _ in 0..5 {
            solidcraft_engine::capture::install(Arc::clone(&mine));
            h.step(&json!({"widget": "Export Animation…"})).unwrap();
            h.frames(3);
            assert!(h.app.status.as_ref().is_some_and(|s| !s.2), "{:?}", h.app.status);
            drawn = std::mem::take(&mut *seen.lock().unwrap());
            if !drawn.is_empty() && solidcraft_engine::capture::installed().is_some_and(|r| Arc::ptr_eq(&r, &mine)) {
                break;
            }
        }
        assert!(!drawn.is_empty(), "no frame drawn");
        assert!(drawn.iter().all(|&(cuts, plain)| cuts == 2 && plain), "every frame: the slice's two cuts, plain: {drawn:?}");
    }

    /// A design with no joint that moves: Motion Study's OK waits, so no refusal with Create
    /// Issue comes up, and the study says to create a joint, not to add a key that can't be
    /// added (#36349).
    #[test]
    fn a_study_without_a_moving_joint_says_to_create_one() {
        let mut h = crate::scenario::Harness::new();
        h.step(&json!({"start":"motion.study"})).unwrap();
        h.frames(2);
        let Some(Kind::Motion(k)) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("Motion Study opens") };
        assert!(!ready(&h.app, k), "nothing to save");
        assert_eq!(study_params(&h.app.session, "Study1", None, "100", &[], &[], &[]), Err(tr!("motion.no_moving_joint").to_owned()));
    }

    #[test]
    fn study_keys_by_joint_id() {
        let mut s = solidcraft_engine_app::session();
        for (name, x) in [("A", 0), ("B", 30)] {
            s.execute("component.activate", &json!({"component": "root"})).unwrap();
            s.execute("component.create", &json!({ "name": name })).unwrap();
            s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 10, "corner": [x, 0, 0]})).unwrap();
        }
        s.execute(
            "joint.create",
            &json!({"type": "revolute", "a": {"occurrence": "A:1", "face": [10, 10, 10]}, "b": {"occurrence": "B:1", "face": [40, 10, 0]}}),
        )
        .unwrap();
        let tracks = vec![Track {
            card: Default::default(),
            drafts: BTreeMap::new(),
            joint: s.doc.assembly.joints[0].id,
            index: 0,
            points: vec![(0, "0 deg".into()), (30, "90 deg".into())],
            easings: Vec::new(),
            curves: Vec::new(),
        }];
        let p = study_params(&s, "Study1", None, "60", &tracks, &[], &[]).unwrap();
        assert_eq!(p["steps"], 60);
        assert_eq!(p["keys"][0]["joint"], s.doc.assembly.joints[0].id);
        assert_eq!(p["keys"][0]["points"], json!([[0, "0 deg"], [30, "90 deg"]]));
        assert!(study_params(&s, "S", None, "x", &tracks, &[], &[]).is_err());
        assert!(study_params(&s, "S", None, "10", &[], &[], &[]).is_err());
    }

    #[test]
    fn the_dialog_makes_the_study_parameters_again_only_when_they_may_change() {
        let mut s = solidcraft_engine_app::session();
        for (name, x) in [("A", 0), ("B", 30)] {
            s.execute("component.activate", &json!({"component": "root"})).unwrap();
            s.execute("component.create", &json!({ "name": name })).unwrap();
            s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 10, "corner": [x, 0, 0]})).unwrap();
        }
        s.execute(
            "joint.create",
            &json!({"type": "revolute", "a": {"occurrence": "A:1", "face": [10, 10, 10]}, "b": {"occurrence": "B:1", "face": [40, 10, 0]}}),
        )
        .unwrap();
        let mut tracks = vec![Track {
            card: Default::default(),
            drafts: BTreeMap::new(),
            joint: s.doc.assembly.joints[0].id,
            index: 0,
            points: vec![(0, "0 deg".into()), (30, "90 deg".into())],
            easings: Vec::new(),
            curves: Vec::new(),
        }];
        let now = |s: &Session, tracks: &[Track]| study_params_now(s, "Study1", None, "60", tracks, &[], &[]);
        let (first, g) = now(&s, &tracks);
        assert_eq!(*first, study_params(&s, "Study1", None, "60", &tracks, &[], &[]));
        let (again, g_again) = now(&s, &tracks);
        assert!(Arc::ptr_eq(&again, &first) && g_again == g, "the same inputs and design: the same parameters, shared");

        tracks[0].points[1].1 = "45 deg".into();
        let (moved, g2) = now(&s, &tracks);
        assert_ne!(g2, g, "a key changed");
        assert_eq!(moved.as_ref().as_ref().unwrap()["keys"][0]["points"][1][1], "45 deg");

        s.execute("parameters.add", &json!({"name": "turn", "expression": "30 deg"})).unwrap();
        let (_, g3) = now(&s, &tracks);
        assert_ne!(g3, g2, "the design changed");
    }

    #[test]
    fn deleting_earlier_joints_keeps_active_and_parked_study_keys_on_their_joint() {
        let mut h = crate::scenario::Harness::new();
        for (pair, kind) in [("First", "revolute"), ("Rail", "slider"), ("Hinge", "revolute")] {
            for (end, x) in [("A", 0), ("B", 30)] {
                h.app.run("component.activate", json!({"component": "root"})).unwrap();
                h.app.run("component.create", json!({"name": format!("{pair}{end}")})).unwrap();
                h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"corner":[x,0,0]})).unwrap();
            }
            h.app
                .run(
                    "joint.create",
                    json!({"name":pair,"type":kind,
                "a":{"occurrence":format!("{pair}A:1"),"face":[10,10,10]},
                "b":{"occurrence":format!("{pair}B:1"),"face":[40,10,0]}}),
                )
                .unwrap();
        }
        let rail = h.app.session.doc.assembly.joints[1].id;
        let hinge = h.app.session.doc.assembly.joints[2].id;
        h.app.start("motion.study");
        let Some(Kind::Motion(Mo::MotionStudy { tracks, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("no editor") };
        let mut track = Track {
            card: Default::default(),
            drafts: BTreeMap::new(),
            joint: rail,
            index: 0,
            points: vec![(0, "12 mm".into())],
            easings: Vec::new(),
            curves: Vec::new(),
        };
        track.select_target(hinge, 0);
        track.points.push((0, "30 deg".into()));
        *tracks = vec![track];
        h.app.run("joint.delete", json!({"joint":"First"})).unwrap();
        h.frames(2);
        let Some(Kind::Motion(Mo::MotionStudy { tracks, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("no editor") };
        assert_eq!(study_params(&h.app.session, "Test", None, "20", tracks, &[], &[]).unwrap()["keys"][0]["joint"], hinge);
        assert_eq!(tracks[0].length_fields(&h.app.session.doc).into_iter().map(|s| s.as_str()).collect::<Vec<_>>(), ["12 mm"]);
        tracks[0].select_target(rail, 0);
        assert_eq!(tracks[0].points[0].1, "12 mm");
        h.app.run("joint.delete", json!({"joint":"Rail"})).unwrap();
        h.frames(2);
        let Some(Kind::Motion(Mo::MotionStudy { tracks, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("no editor") };
        assert_eq!(tracks[0].joint, rail);
        assert!(study_params(&h.app.session, "Test", None, "20", tracks, &[], &[]).is_err());
        tracks[0].select_target(hinge, 0);
        assert_eq!(tracks[0].points[0].1, "30 deg");
        assert_eq!(study_params(&h.app.session, "Test", None, "20", tracks, &[], &[]).unwrap()["keys"][0]["joint"], hinge);
    }

    #[test]
    fn study_tracks_keeps_parametric_expressions_through_round_trip() {
        let mut s = solidcraft_engine_app::session();
        for (name, x) in [("A", 0), ("B", 30)] {
            s.execute("component.activate", &json!({"component": "root"})).unwrap();
            s.execute("component.create", &json!({ "name": name })).unwrap();
            s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 10, "corner": [x, 0, 0]})).unwrap();
        }
        s.execute("parameters.add", &json!({"name": "stroke", "expression": "15 mm"})).unwrap();
        s.execute("parameters.add", &json!({"name": "swing", "expression": "45 deg"})).unwrap();
        s.execute(
            "joint.create",
            &json!({"type": "cylindrical", "name": "Cyl", "a": {"occurrence": "A:1", "face": [10, 10, 10]}, "b": {"occurrence": "B:1", "face": [40, 10, 0]}}),
        )
        .unwrap();
        s.execute(
            "motion.study",
            &json!({
                "name": "Parametric",
                "steps": 20,
                "keys": [
                    {"joint": "Cyl", "index": 0, "points": [[0, 0], [20, "swing"]]},
                    {"joint": "Cyl", "index": 1, "points": [[0, 0], [20, "stroke"]]}
                ]
            }),
        )
        .unwrap();
        let (id, name, steps, tracks) = study_tracks(&s, "Parametric", false).unwrap();
        assert_eq!(tracks[0].points[1].1, "swing");
        assert_eq!(tracks[1].points[1].1, "stroke");
        let p = study_params(&s, &name, Some(&id.to_string()), &steps, &tracks, &[], &[]).unwrap();
        s.execute("motion.study", &p).unwrap();
        s.execute("parameters.change", &json!({"name": "swing", "expression": "90 deg"})).unwrap();
        s.execute("parameters.change", &json!({"name": "stroke", "expression": "30 mm"})).unwrap();
        let listed = s.execute("motion.list", &json!({})).unwrap();
        assert_eq!(listed["studies"][0]["keys"][0]["points"][1][1], json!(90.0));
        assert_eq!(listed["studies"][0]["keys"][0]["expressions"], json!([null, "swing"]));
        assert_eq!(listed["studies"][0]["keys"][1]["points"][1][1], json!(30.0));
        assert_eq!(listed["studies"][0]["keys"][1]["expressions"], json!([null, "stroke"]));
    }

    #[test]
    fn track_cards_keep_their_keys_and_disclosures_after_removal() {
        let mut h = crate::scenario::Harness::new();
        h.call("ui.resize", json!({"width":1600,"height":1900}));
        h.app.home.open = false;
        for (name, x) in [("A", 0), ("B", 30)] {
            h.app.run("component.activate", json!({"component":"root"})).unwrap();
            h.app.run("component.create", json!({"name":name})).unwrap();
            h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"corner":[x,0,0]})).unwrap();
        }
        h.app
            .run(
                "joint.create",
                json!({"type":"cylindrical","name":"Spindle","a":{"occurrence":"A:1","face":[10,10,10]},"b":{"occurrence":"B:1","face":[40,10,0]}}),
            )
            .unwrap();
        h.app.run("motion.study",json!({"name":"Feed stroke","steps":40,"keys":[{"joint":"Spindle","index":0,"points":[[0,0],[20,45],[40,90]]},{"joint":"Spindle","index":1,"points":[[0,0],[20,12],[40,24]]}]})).unwrap();
        h.app.start("motion.study");
        let Kind::Motion(mo) = &mut h.app.dialog.as_mut().unwrap().kind else { panic!() };
        preset(&h.app.session, mo, &json!({"study":"Feed stroke"})).unwrap();
        let Mo::MotionStudy { step, .. } = mo else { panic!() };
        *step = 20.;
        h.frames(3);
        if let Some(path) = std::env::var_os("SOLIDCRAFT_MOTION_TRACK_CARDS_EVIDENCE") {
            crate::test_support::capture_tool_panel(&mut h.app, path);
            h.frames(2);
        }
        let Kind::Motion(Mo::MotionStudy { tracks, .. }) = &h.app.dialog.as_ref().unwrap().kind else { panic!() };
        let first = tracks[0].card.key("motion_track");
        // Close both cards. Header deletion must act on the first track while its editor is folded.
        h.step(&json!({"click":{"handle":"dialog:card_header:Track 2"}})).unwrap();
        h.step(&json!({"click":{"handle":"dialog:card_header:Track 1"}})).unwrap();
        h.step(&json!({"click":{"handle":format!("dialog:reference:{first}/delete")}})).unwrap();
        h.frames(2);
        let Some(Kind::Motion(Mo::MotionStudy { tracks, .. })) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!() };
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].index, 1);
        assert_eq!(study_params(&h.app.session, "Test", None, "40", tracks, &[], &[]).unwrap()["keys"][0]["points"][1][1], "12 mm");
        assert!(h.widget("Value").is_none(), "the remaining track stays collapsed");
        h.step(&json!({"click":{"handle":"dialog:card_header:Track 1"}})).unwrap();
        h.frames(1);
        assert!(h.widget("Value").is_some());
    }

    #[test]
    fn motion_study_preview_refreshes_when_referenced_parameter_changes() {
        let mut h = crate::scenario::Harness::new();
        for (name, x) in [("A", 0), ("B", 20)] {
            h.app.run("component.activate", json!({"component": "root"})).unwrap();
            h.app.run("component.create", json!({ "name": name })).unwrap();
            h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]})).unwrap();
        }
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        let a_id = h.app.session.doc.occurrences.iter().find(|o| o.name.starts_with("A:")).unwrap().id;
        let b_id = h.app.session.doc.occurrences.iter().find(|o| o.name.starts_with("B:")).unwrap().id;
        h.app.run("occurrence.ground", json!({"occurrence": a_id, "grounded": true})).unwrap();
        h.app.run("parameters.add", json!({"name": "stroke", "expression": "20 mm"})).unwrap();
        h.app.run("joint.create", json!({"type": "slider", "name": "Rail", "a": {"face": [10, 5, 5]}, "b": {"face": [20, 5, 5]}})).unwrap();
        h.app.run("motion.study", json!({"name": "Drive", "steps": 10, "keys": [{"joint": "Rail", "points": [[0, 0], [10, "stroke"]]}]})).unwrap();

        h.app.start("motion.study");
        {
            let k = &mut h.app.dialog.as_mut().unwrap().kind;
            let Kind::Motion(mo) = k else { panic!("no Motion Study dialog") };
            preset(&h.app.session, mo, &json!({"study": "Drive"})).unwrap();
            let Mo::MotionStudy { step, .. } = mo else { panic!("no Motion Study dialog") };
            *step = 10.0;
        }
        crate::motion_study_job::settle(&mut h);
        let base_x = h.app.session.doc.occurrences.iter().find(|o| o.id == b_id).unwrap().transform[3][0];
        let move_x = |h: &crate::scenario::Harness| h.app.session.pending_moves.get(&b_id).map(|m| m[3][0] - base_x).unwrap_or(f64::NAN);
        assert!((move_x(&h) - 20.0).abs() < 1e-6, "expected 20 mm preview delta, got {}", move_x(&h));

        // Repeated frame with unchanged inputs/design does not recompute the preview.
        let rev_idle = h.app.session.revision;
        h.frame();
        assert_eq!(h.app.session.revision, rev_idle);

        // Changing the referenced parameter refreshes the open dialog preview immediately.
        h.app.run("parameters.change", json!({"name": "stroke", "expression": "35 mm"})).unwrap();
        crate::motion_study_job::settle(&mut h);
        assert!((move_x(&h) - 35.0).abs() < 1e-6, "expected refreshed 35 mm preview delta, got {}", move_x(&h));

        let rev_after = h.app.session.revision;
        h.frame();
        assert_eq!(h.app.session.revision, rev_after);
    }
    #[test]
    fn track_targets_keep_independent_keys_and_easing() {
        let mut track = Track {
            card: Default::default(),
            joint: 0,
            index: 0,
            points: vec![(0, "0 deg".into()), (10, "90 deg".into())],
            easings: vec![solidcraft_engine::doc::motion::StudyEasing::EaseIn],
            curves: vec![Some("t * 90 deg".into())],
            drafts: BTreeMap::new(),
        };
        let angular = track.clone();
        track.select_target(0, 1);
        assert!(track.points.is_empty() && track.easings.is_empty() && track.curves.is_empty());
        track.insert_point(10, "6 mm".into());
        track.select_target(0, 0);
        assert_eq!((&track.points, &track.easings, &track.curves), (&angular.points, &angular.easings, &angular.curves));
        track.select_target(0, 1);
        assert_eq!(track.points, [(10, "6 mm".into())]);
    }

    #[test]
    fn track_insert_and_remove_point_keep_segment_easings_and_curves_aligned() {
        use solidcraft_engine::doc::motion::StudyEasing;
        let mut tr = Track {
            card: Default::default(),
            drafts: BTreeMap::new(),
            joint: 0,
            index: 0,
            points: vec![(0, "0 deg".into()), (10, "30 deg".into()), (20, "60 deg".into())],
            easings: vec![StudyEasing::EaseIn, StudyEasing::Step],
            curves: vec![None, Some("30 deg + t * 30 deg".into())],
        };
        // Inserting in segment 0 shifts segment 1 (`Step`, formula) to index 2.
        tr.insert_point(5, "15 deg".into());
        assert_eq!(tr.points.iter().map(|(s, _)| *s).collect::<Vec<_>>(), vec![0, 5, 10, 20]);
        assert_eq!(tr.easings, vec![StudyEasing::EaseIn, StudyEasing::EaseIn, StudyEasing::Step]);
        assert_eq!(tr.curves, vec![None, None, Some("30 deg + t * 30 deg".into())]);

        // Inserting before first key prepends a linear segment, keeping subsequent segments intact.
        tr.insert_point(0, "dup".into()); // existing step: no-op
        assert_eq!(tr.points.len(), 4);
        let mut tr_head = tr.clone();
        let shifted_points: Vec<(u32, String)> = tr_head.points.into_iter().map(|(s, v)| (s + 2, v)).collect();
        tr_head.points = shifted_points;
        tr_head.insert_point(0, "-5 deg".into());
        assert_eq!(tr_head.easings, vec![StudyEasing::Linear, StudyEasing::EaseIn, StudyEasing::EaseIn, StudyEasing::Step]);
        assert_eq!(tr_head.curves, vec![None, None, None, Some("30 deg + t * 30 deg".into())]);

        // Appending past last key appends a linear segment at the end.
        tr.insert_point(30, "90 deg".into());
        assert_eq!(tr.easings, vec![StudyEasing::EaseIn, StudyEasing::EaseIn, StudyEasing::Step, StudyEasing::Linear]);
        assert_eq!(tr.curves, vec![None, None, Some("30 deg + t * 30 deg".into()), None]);

        // Removing step 5 merges the first half and brings segment 2 (`Step`, formula) back to index 1.
        tr.remove_point(5);
        assert_eq!(tr.easings, vec![StudyEasing::EaseIn, StudyEasing::Step, StudyEasing::Linear]);
        assert_eq!(tr.curves, vec![None, Some("30 deg + t * 30 deg".into()), None]);

        // Removing the first point drops segment 0; removing trailing points down to 1 clears metadata.
        tr.remove_point(0);
        assert_eq!(tr.easings, vec![StudyEasing::Step, StudyEasing::Linear]);
        assert_eq!(tr.curves, vec![Some("30 deg + t * 30 deg".into()), None]);
        tr.remove_point(30);
        assert_eq!(tr.easings, vec![StudyEasing::Step]);
        assert_eq!(tr.curves, vec![Some("30 deg + t * 30 deg".into())]);
        tr.remove_point(10);
        assert!(tr.easings.is_empty() && tr.curves.is_empty());
    }

    #[test]
    fn motion_study_preview_swaps_config_geometry_and_restores_on_close() {
        use solidcraft_engine::geom::Vec3Geom;

        let mut h = crate::scenario::Harness::new();
        h.app.run("parameters.add", json!({"name": "span", "expression": "50 mm"})).unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.app.run("component.create", json!({"name": "Frame"})).unwrap();
        h.app.run("solid.box", json!({"length": "span", "width": 10, "height": 10, "corner": [0, 0, 0]})).unwrap();
        let extra = h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, 20, 0]})).unwrap();
        let extra_id = extra["feature"].as_u64().unwrap();
        let extra_name = h.app.session.doc.features.iter().find(|f| f.id == extra_id).unwrap().name.clone();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.app.run("component.create", json!({"name": "Arm"})).unwrap();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 10]})).unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        let frame_id = h.app.session.doc.occurrences.iter().find(|o| o.name.starts_with("Frame:")).unwrap().id;
        h.app.run("occurrence.ground", json!({"occurrence": frame_id, "grounded": true})).unwrap();
        h.app
            .run(
                "joint.create",
                json!({
                    "type": "revolute",
                    "name": "Hinge",
                    "a": {"occurrence": "Frame:1", "face": [5, 5, 10]},
                    "b": {"occurrence": "Arm:1", "face": [5, 5, 10]}
                }),
            )
            .unwrap();

        // Configure two rows with distinct frame sizes and suppressed feature visibility.
        h.app.run("config.configure", json!({"params": ["span"], "features": [&extra_name]})).unwrap();
        let suppress_key = format!("suppress:{extra_name}");
        h.app.run("config.row", json!({"name": "Large", "values": {"param:span": "50 mm", &suppress_key: false}})).unwrap();
        h.app.run("config.row", json!({"name": "Small", "values": {"param:span": "20 mm", &suppress_key: true}})).unwrap();
        h.app.run("config.activate", json!({"row": "Large"})).unwrap();

        h.app
            .run(
                "motion.study",
                json!({
                    "name": "Resize",
                    "steps": 50,
                    "keys": [{"joint": "Hinge", "points": [[0, 0], [50, 90]]}],
                    "configs": [{"step": 0, "config": "Small"}, {"step": 50, "config": "Large"}]
                }),
            )
            .unwrap();

        let world_bounds = |app: &SolveApp| {
            let w = crate::open_meshing::shown_world(app);
            let max_x = w.bodies.iter().filter_map(|b| b.body.exact_bounds().ok()).map(|b3| b3.max.x).fold(f64::NEG_INFINITY, f64::max);
            (w.bodies.len(), max_x)
        };
        h.app
            .run(
                "route.create",
                json!({"anchors": [
                    {"occurrence": "Frame:1", "point": [28, 2, 25]},
                    {"occurrence": "Arm:1", "point": [10, 5, 25]}
                ]}),
            )
            .unwrap();
        let original_route = h.app.session.shown_routes();
        let (live_count, live_max_x) = world_bounds(&h.app);
        assert_eq!(live_count, 3);
        assert!((live_max_x - 50.0).abs() < 1e-6, "live doc should be Large (50 mm), got {live_max_x}");

        h.app.start("motion.study");
        {
            let k = &mut h.app.dialog.as_mut().unwrap().kind;
            let Kind::Motion(mo) = k else { panic!("no Motion Study dialog") };
            preset(&h.app.session, mo, &json!({"study": "Resize"})).unwrap();
        }
        h.frame();

        // Step 0 previews Small: 20 mm body mesh and suppressed extra body without mutating live doc.
        let (small_count, small_max_x) = world_bounds(&h.app);
        assert_eq!(small_count, 2, "Small config suppresses Extra body");
        assert!((small_max_x - 20.0).abs() < 1e-6, "expected 20 mm Small preview, got {small_max_x}");
        assert_eq!(h.app.session.doc.configs.active.as_deref(), Some("Large"));
        assert!(h.app.session.pending_moves.is_empty());

        // Step 50 swaps back to Large geometry and unsuppresses Extra body.
        {
            let Kind::Motion(Mo::MotionStudy { step, .. }) = &mut h.app.dialog.as_mut().unwrap().kind else {
                panic!("no Motion Study dialog");
            };
            *step = 50.0;
        }
        h.frame();
        let (large_count, large_max_x) = world_bounds(&h.app);
        assert_eq!(large_count, 3, "Large config unsuppresses Extra body");
        assert!((large_max_x - 50.0).abs() < 1e-6, "expected 50 mm Large preview, got {large_max_x}");

        let posed_route = preview_routes(&h.app).unwrap();
        assert_eq!(posed_route.len(), 1);
        assert!(posed_route[0].1[0].dist(original_route[0].1[0]) < 1e-6, "the grounded anchor stays put");
        assert!(posed_route[0].1[1].dist(original_route[0].1[1]) > 1.0, "the arm anchor follows the keyed pose");
        // A route's eye changed while the study shows a frame draws that frame again: the
        // hidden route's line goes, and comes back with its eye.
        let route_id = h.app.session.doc.cable_routes[0].id;
        h.app.run("browser.visibility", json!({"routes": [route_id], "visible": false})).unwrap();
        h.frame();
        assert!(preview_routes(&h.app).unwrap().is_empty(), "a hidden route draws no line in the study's frame");
        h.app.run("browser.visibility", json!({"routes": [route_id], "visible": true})).unwrap();
        h.frame();
        assert_eq!(preview_routes(&h.app).unwrap().len(), 1, "the route shown again draws its line");

        // Scrubbing back to step 0 hits the Small cache cleanly.
        {
            let Kind::Motion(Mo::MotionStudy { step, .. }) = &mut h.app.dialog.as_mut().unwrap().kind else {
                panic!("no Motion Study dialog");
            };
            *step = 0.0;
        }
        h.frame();
        assert_eq!(world_bounds(&h.app).0, 2);
        let Kind::Motion(Mo::MotionStudy { preview, .. }) = &h.app.dialog.as_ref().unwrap().kind else {
            panic!("no Motion Study dialog");
        };
        assert_eq!(preview.states.len(), 2, "expected cached Small and Large states");

        // Closing restores live viewport world and clears preview state.
        crate::dialogs::cancel(&mut h.app);
        assert!(preview_world(&h.app).is_none());
        assert!(preview_doc(&h.app).is_none());
        let (restored_count, restored_max_x) = world_bounds(&h.app);
        assert_eq!(restored_count, 3);
        assert!((restored_max_x - 50.0).abs() < 1e-6);
    }
}
