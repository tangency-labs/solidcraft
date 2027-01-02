//! The operations panel: every long operation under way, one row each, in the view's bottom-right
//! corner above the frame-rate readout (Preferences ▸ Layout ▸ "Show operations in the view"). A row is
//! the operation's short name, a progress bar (with the step it is on of how many, when the work
//! counts its steps) and a red X that cancels it. A new operation goes on top of the ones running;
//! one that ends fades out, and the rows above it move down into its place.
//!
//! The rows are read each frame from the work itself (the file being opened and the ones queued
//! behind it, a feature dialog's OK computing, the history's commands and a delete's check
//! computing off the window thread, an agent's command, a save being written, the bodies of an opened design
//! being meshed), so nothing has to be registered or forgotten. Work reports its progress, and
//! learns it was cancelled, through [`solidcraft_engine::doc::progress::Progress`]: the timeline's
//! evaluation reports each feature it reaches, and long work inside one reports its steps through
//! the kernel's watch ([`solidcraft_engine::kernel::watch::Watch`]); each stops at its next check
//! once cancelled. Each says how it ended ([`ended`]): its row fades out done (a full bar), failed
//! (red, saying why) or cancelled, and `ui.operations` ([`control`]) lists it for a minute; it
//! also cancels operations from the control channel.

use egui::{Align2, Color32, FontId, Rect, Sense, Stroke, pos2, vec2};
use serde_json::{Value, json};

use crate::SolveApp;
use crate::ui_kit::BackingTooltipExt as _;
use solidcraft_theme::Tokens;

/// How long a finished operation takes to fade out (ms).
pub const FADE_MS: f64 = 400.0;

/// How long the rows take to move into the place of one that went (s).
const SLIDE_S: f32 = 0.2;

/// The panel's width, and a row's height.
const WIDTH: f32 = 300.0;
const MIN_WIDTH: f32 = 120.0;
const ROW: f32 = 30.0;

/// Waiting agent commands the panel shows as rows of their own, and as many of the history's; those
/// past them are one summary row each. An agent may queue dozens, and so may one paste of many parts
/// (#42177 review), and a panel taller than the view is not drawn at all.
pub(crate) const MAX_WAITING_SHOWN: usize = 4;

/// The key of a waiting agent command's row, followed by its serial; and of the summary row.
const HELD: &str = "agent:held:";
const HELD_MORE: &str = "agent:held:more";
/// The same of the history's commands, computing or waiting.
const HISTORY: &str = "history:";
const HISTORY_MORE: &str = "history:more";
/// Each kind of waiting row with the key of its summary row, and whether it is an agent's.
const FOLDS: [(&str, &str, bool); 2] = [(HISTORY, HISTORY_MORE, false), (HELD, HELD_MORE, true)];

/// A place in a queue with a name, as the catalog orders them.
fn numbered(number: usize, name: &str) -> String {
    tr!("operations.numbered", number = &number.to_string(), name = name)
}

/// The keys of the waiting rows of one kind ([`FOLDS`]) past [`MAX_WAITING_SHOWN`], in the order they run.
fn folded(rows: &[Row], kind: &str) -> Vec<String> {
    rows.iter().filter(|r| r.queued && r.key.starts_with(kind)).skip(MAX_WAITING_SHOWN).map(|r| r.key.clone()).collect()
}

/// The panel's distance from the view's edges and from what is below it.
const MARGIN: f32 = 12.0;

/// One operation under way, as the panel shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// Stays the same for as long as the operation waits and runs: its kind, and its
    /// [`serial`] where several can be under way.
    pub key: String,
    /// The operation's short name.
    pub label: String,
    /// Steps done of how many, when the work counts them.
    pub steps: Option<(usize, usize)>,
    /// The steps are bytes (a file read or written): the bar says how far in per cent.
    pub percent: bool,
    /// The count over the bar in place of the steps' own (`3 / 12`), when the work says it
    /// better: an open's feature and the file it reads ([`overall_text`]).
    pub text: Option<String>,
    /// `steps` counts completed units (a batch's checks), not the step under way: the bar says
    /// `done / total`, including `0 / total`.
    pub completed: bool,
    /// Waiting for the one before it.
    pub queued: bool,
    /// Done, and waiting for the person to finish what they are doing (or for its design's tab)
    /// before it lands.
    pub waiting: bool,
    /// Asked to stop, and finishing its current step.
    pub cancelling: bool,
    /// How it ended, once it is gone (fading out); `None` while it runs, or when it didn't say.
    pub ended: Option<Outcome>,
    /// How to cancel it; `None`: it can't be (an opened design's bodies being meshed).
    cancel: Option<Cancel>,
    /// An agent's command: drawn in the agent cursor's colour.
    agent: bool,
    /// The steps of an agent's batch still to come, as (number, name): the row's tooltip.
    pub next: Vec<(usize, String)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Cancel {
    /// The running file operation.
    File,
    /// A finished file operation whose result waits to land (its serial).
    FileWaiting(u64),
    /// The `n`th queued file operation (from 0).
    FileQueued(usize),
    /// The feature dialog's OK, computing.
    Apply,
    /// The history's command computing off the window thread.
    History,
    /// The `n`th history command waiting its turn (from 0).
    HistoryQueued(usize),
    /// Cache catch-up after a sketch restores the complete model.
    SketchRefresh,
    /// A delete's check.
    DeleteCheck,
    /// An import's SMLib check of its parts, or the heal of the parts it failed.
    ImportCheck(u64),
    /// The SMLib checks of the last features' bodies.
    FeatureChecks,
    /// A saved design's signature check.
    Verify,
    /// A Thickness analysis measuring beside the window.
    Thickness,
    /// A Motion Study step solving beside the window.
    MotionStudy,
    /// Check Drawing checking beside the window.
    DrawingCheck,
    /// Opening a feature's editor.
    FeatureEdit,
    /// An agent's command.
    Agent,
    /// A save being written: it stops unless the file is already being replaced.
    Save,
    /// A Save All that waits for a move, which waits for a weld's bead.
    SaveAllWaits,
    /// A drawing being read for the Insert SVG/DXF window: its answer is dropped.
    DrawingRead,
    /// The request held behind the agent's command that has this [`ControlRequest::serial`].
    AgentQueued(u64),
    /// A summary row standing for the waiting ones past [`MAX_WAITING_SHOWN`].
    More,
}

impl Row {
    fn new(key: String, label: String) -> Self {
        Row {
            key,
            label,
            steps: None,
            percent: false,
            text: None,
            completed: false,
            queued: false,
            waiting: false,
            cancelling: false,
            ended: None,
            cancel: None,
            agent: false,
            next: Vec::new(),
        }
    }

    /// Whether its X does anything.
    pub fn cancellable(&self) -> bool {
        self.cancel.is_some() && !self.cancelling
    }

    /// The bar's fill (0..=1), or `None` while the work hasn't said how far it is.
    pub fn fraction(&self) -> Option<f32> {
        // One that ended done has nothing left to do, even when its work counted no steps: a full
        // bar, not the empty one a row without steps fades with.
        if self.ended == Some(Outcome::Done) {
            return Some(1.0);
        }
        let (done, total) = self.steps.filter(|(_, total)| *total > 0)?;
        Some((done.min(total) as f32 / total as f32).clamp(0.0, 1.0))
    }

    /// The text over the bar: the step it is on of how many (`3 / 12`), queued or cancelling.
    pub fn status(&self) -> Option<String> {
        match self.ended {
            Some(Outcome::Cancelled) => return Some(tr!("operations.stopped").to_string()),
            Some(Outcome::Failed(_)) => return Some(tr!("operations.failed").to_string()),
            Some(Outcome::Done) | None => {}
        }
        if self.cancelling {
            return Some(tr!("operations.cancelling").to_string());
        }
        if self.queued {
            return Some(tr!("operations.queued").to_string());
        }
        if self.waiting {
            return Some(tr!("operations.waiting").to_string());
        }
        if let Some(text) = &self.text {
            return Some(text.clone());
        }
        let (done, total) = self.steps.filter(|(_, total)| *total > 1)?;
        if self.percent {
            return Some(format!("{}%", (done.min(total) as f64 * 100.0 / total as f64).floor()));
        }
        if self.completed {
            return Some(format!("{} / {total}", done.min(total)));
        }
        Some(format!("{} / {total}", (done + 1).min(total)))
    }
}

/// A new operation's number, which names its row for as long as it waits, runs and runs again.
pub fn serial() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

fn command_name(id: &str) -> String {
    crate::agent_label::name(id)
}

/// The operations under way, oldest first.
pub fn current(app: &SolveApp) -> Vec<Row> {
    let mut rows = Vec::new();
    // The bodies of a design just opened, meshed for the view.
    // The live staged preview already has a cancellable file row.
    if !crate::file_load::browser_preview(app)
        && let Some((done, total)) = crate::open_meshing::progress(app)
    {
        rows.push(Row { steps: Some((done, total)), ..Row::new("meshing".into(), tr!("operations.meshing").to_string()) });
    }
    // A drawing being read for the Insert SVG/DXF window before its placement window opens.
    if let Some(read) = &app.insert_read {
        rows.push(Row {
            cancelling: read.cancelled,
            cancel: Some(Cancel::DrawingRead),
            ..Row::new(format!("insert_read:{}", read.serial), crate::dialogs_insert_drawing::reading_label(&read.name))
        });
    }
    // An import's SMLib check of its parts, then the heal of the parts it failed: both run
    // beside the window after a large import has shown. One row each, since they are two stages
    // of one background run (the check's row fades as the heal's appears).
    for (id, checks) in app.session.model.running_import_checks() {
        let Some(progress) = checks.progress() else { continue };
        let Some(run) = checks.run_id() else { continue };
        rows.push(import_check_row(id, run, progress));
    }
    if let Some(check) = app.session.model.running_feature_checks() {
        rows.push(feature_check_row(check));
    }
    if let Some(verifying) = &app.verifying {
        rows.push(Row {
            cancel: Some(Cancel::Verify),
            ..Row::new(format!("verify:{}", verifying.serial), tr!("operations.verify_signature").to_string())
        });
    }
    // A Thickness analysis measuring the shown bodies, one step a body.
    if let Some(m) = &app.thickness_measuring {
        rows.push(Row {
            steps: Some(m.job.steps()),
            completed: true,
            cancelling: m.job.progress.is_cancelled(),
            cancel: Some(Cancel::Thickness),
            ..Row::new(crate::thickness_job::key(m), command_name("inspect.thickness"))
        });
    }
    // A Motion Study step solving: the step of how many, once it has taken long enough to show.
    if let Some(solve) = crate::motion_study_job::solving(app).filter(|s| s.long()) {
        rows.push(Row {
            steps: Some((solve.step as usize, solve.total as usize)),
            completed: true,
            cancelling: solve.cancelling(),
            cancel: Some(Cancel::MotionStudy),
            ..Row::new(crate::motion_study_job::KEY.to_string(), command_name("motion.study"))
        });
    }
    if let Some(check) = &app.drawing_check {
        rows.push(Row {
            queued: check.queued(),
            cancel: Some(Cancel::DrawingCheck),
            ..Row::new(crate::drawing_check_job::key(check), command_name("drawing.check"))
        });
    }

    for (path, _) in &app.animations {
        let file = std::path::Path::new(path).file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        rows.push(Row::new(format!("animation:{path}"), format!("{} {file}", command_name("motion.export_animation"))));
    }
    if let Some(saving) = &app.saving {
        let command = saving.command();
        let (steps, percent) = work_steps(&saving.progress).map_or((None, false), |(steps, percent)| (Some(steps), percent));
        rows.push(Row {
            steps,
            percent,
            cancelling: saving.progress.is_cancelled(),
            cancel: (!saving.progress.is_committing()).then_some(Cancel::Save),
            ..Row::new(format!("save:{command}"), command_name(command))
        });
    }
    // A file being opened, inserted or exported, and those waiting behind it.
    let mut queued = 0;
    for file in app.file_load.operations() {
        let key = format!("file:{}", file.serial);
        let label = if file.name.is_empty() { command_name(file.command) } else { format!("{} {}", command_name(file.command), file.name) };
        let label = match file.importer_status {
            Some(stage) => format!("{label}: {}", stage.text),
            None => label,
        };
        let cancel = if file.waiting {
            Cancel::FileWaiting(file.serial)
        } else if file.queued {
            queued += 1;
            Cancel::FileQueued(queued - 1)
        } else {
            Cancel::File
        };
        rows.push(Row {
            steps: file.steps,
            percent: file.percent,
            text: file.text,
            queued: file.queued,
            waiting: file.waiting,
            cancelling: file.cancelled,
            cancel: Some(cancel),
            ..Row::new(key, label)
        });
    }
    if let Some(job) = &app.applying {
        let command: Option<&str> = match app.dialog.as_ref().and_then(crate::dialogs::Dialog::command) {
            Some(command) => Some(command),
            None => job.cmds.first().map(|(id, _)| id.as_str()),
        };
        let label = command.map_or_else(|| tr!("operations.feature").to_string(), command_name);
        rows.push(Row { steps: evaluation_steps(&job.progress), cancel: Some(Cancel::Apply), ..Row::new("apply".into(), label) });
    }
    if let Some(edit) = &app.pending_feature_edit {
        let cancelling = !edit.opens();
        rows.push(Row {
            cancelling,
            cancel: Some(Cancel::FeatureEdit),
            ..Row::new("feature_edit".into(), tr!("operations.feature_edit").to_string())
        });
    }
    if let Some(job) = app.sketch_refreshes.get(&app.session.uid) {
        rows.push(Row {
            steps: evaluation_steps(&job.progress),
            cancelling: job.progress.is_cancelled(),
            cancel: Some(Cancel::SketchRefresh),
            ..Row::new("sketch_refresh".into(), command_name("sketch.finish"))
        });
    } else if app.session.needs_sketch_finish_evaluation() && !app.stopped_sketch_refreshes.contains(&app.session.uid) {
        rows.push(Row { queued: true, cancel: Some(Cancel::SketchRefresh), ..Row::new("sketch_refresh".into(), command_name("sketch.finish")) });
    }
    if let Some(check) = &app.delete_check {
        rows.push(Row {
            steps: evaluation_steps(&check.progress),
            cancel: Some(Cancel::DeleteCheck),
            ..Row::new("delete_check".into(), command_name("selection.delete"))
        });
    }
    // The history's command computing, then those waiting their turn.
    if let Some(job) = &app.deferred {
        let key = format!("history:{}", job.serial);
        // Auto Constrain counts what it has judged of what it may add.
        let judged = job.progress.item().filter(|(_, _, total)| *total > 0).map(|(_, done, total)| (done, total));
        rows.push(Row {
            steps: judged.or_else(|| evaluation_steps(&job.progress)),
            completed: judged.is_some(),
            cancel: Some(Cancel::History),
            ..Row::new(key, command_name(&job.command.0))
        });
    }
    for (n, (id, _, serial)) in app.deferred_queue.iter().enumerate() {
        // (the first one waiting for a weld's bead says for which)
        let text = (n == 0).then(|| crate::weld_wait::reason(app)).flatten();
        let label = command_name(crate::weld_wait::label(id));
        rows.push(Row { queued: text.is_none(), text, cancel: Some(Cancel::HistoryQueued(n)), ..Row::new(format!("history:{serial}"), label) });
    }
    if app.save_all_waits {
        let (text, label) = (crate::weld_wait::save_all_reason(app), command_name("file.save_all"));
        rows.push(Row { queued: text.is_none(), text, cancel: Some(Cancel::SaveAllWaits), ..Row::new("save_all_waits".into(), label) });
    }
    if app.agent_computing().is_some() && !app.agent_quiet() {
        let steps = app.agent_steps();
        let label = steps.as_ref().map(|s| s.current()).or_else(|| app.agent_computing().map(|(_, label)| label)).unwrap_or_default();
        // A batch counts its steps; one command, the features it evaluates; a plugin, what it reports.
        let steps = steps.and_then(|s| if s.counts().1 > 1 { Some(s.counts()) } else { evaluation_steps(&s.progress) });
        let percent = app.agent_plugin_percent();
        rows.push(Row {
            steps: steps.or(percent.map(|p| (p, 100))),
            percent: steps.is_none() && percent.is_some(),
            cancel: Some(Cancel::Agent),
            agent: true,
            next: app.agent_next(),
            ..Row::new("agent".into(), label)
        });
    }
    // Each design change waiting behind it is an operation of its own, named by its place in the
    // queue (1 runs next).
    for (place, (serial, name)) in app.agent_held().into_iter().enumerate() {
        if crate::plugin_menu::quiet_panel_run(app, serial) {
            continue;
        }
        let label = numbered(place + 1, &name);
        rows.push(Row { queued: true, agent: true, cancel: Some(Cancel::AgentQueued(serial)), ..Row::new(format!("{HELD}{serial}"), label) });
    }
    rows
}

/// The operations panel's row for an import's background check or heal: one stage each, since
/// they run one after the other, named by the stage and the run's number.
fn import_check_row(id: u64, run: u64, progress: solidcraft_engine::kernel::ImportCheckProgress) -> Row {
    let (stage, label) = match progress.stage {
        solidcraft_engine::kernel::ImportCheckStage::Checking => ("check", tr!("operations.import_check")),
        solidcraft_engine::kernel::ImportCheckStage::Healing => ("heal", tr!("operations.import_heal")),
    };
    Row {
        // One step: the work inside it is a part's, so the bar's stripe says it is running.
        steps: (progress.total > 1).then_some((progress.done, progress.total)),
        cancelling: progress.cancelled,
        cancel: Some(Cancel::ImportCheck(id)),
        ..Row::new(format!("import-{stage}:{id}:{run}"), label.to_string())
    }
}

/// The operations panel's row for the SMLib checks of the last features' bodies: one row for the
/// batch, how many feature checks ended of how many started.
fn feature_check_row(progress: solidcraft_engine::doc::FeatureChecksProgress) -> Row {
    Row {
        // One check: the bar's stripe says it is running. The count is completed checks, not
        // the one under way.
        steps: (progress.total > 1).then_some((progress.done, progress.total)),
        completed: true,
        cancelling: progress.cancelling,
        cancel: Some(Cancel::FeatureChecks),
        ..Row::new(format!("feature-check:{}", progress.serial), tr!("operations.feature_check").to_string())
    }
}

/// Long work's steps (a file read or written), and whether they are bytes ([`Row::percent`]).
fn work_steps(progress: &solidcraft_engine::doc::progress::Progress) -> Option<((usize, usize), bool)> {
    progress.work().map(|(stage, done, total)| ((done, total), bytes_stage(stage)))
}

/// Stages of long work whose steps are bytes.
pub(crate) fn bytes_stage(stage: &str) -> bool {
    matches!(stage, "reading" | "writing")
}

/// How far a watched evaluation is: the long work inside one feature while there is some, else
/// the features evaluated of the timeline's.
fn evaluation_steps(progress: &solidcraft_engine::doc::progress::Progress) -> Option<(usize, usize)> {
    if let Some((_, done, total)) = progress.work().filter(|(_, done, total)| done < total) {
        return Some((done, total));
    }
    let (done, total) = progress.features();
    (total > 0).then_some((done, total))
}

/// Steps per feature in [`overall_steps`]: the share of the feature it is on.
const PER_FEATURE: usize = 1000;

/// How far an evaluation is over all its features, as steps that only grow: the features done
/// and the share of the current one's long work done. A bar that showed the long work's own
/// count (a STEP file's bytes, then its parts) went back to the start at each import, and to the
/// features' count between them. A STEP import's reading (bytes) and converting (parts) are each
/// half of its feature's share, so the bar doesn't go back between the two either. A total of 0
/// features (a STEP file opened itself) counts as one feature while there is long work.
pub(crate) fn overall_steps(features: (usize, usize), work: Option<(&str, usize, usize)>) -> Option<(usize, usize)> {
    let (done, total) = if features.1 == 0 { (0, 1) } else { features };
    let share = |d: usize, t: usize, of: usize| (d.min(t) as u128 * of as u128 / t.max(1) as u128) as usize;
    let within = match work.filter(|(_, d, t)| *t > 0 && d < t) {
        Some(("reading", d, t)) => share(d, t, PER_FEATURE / 2),
        Some(("converting", d, t)) => PER_FEATURE / 2 + share(d, t, PER_FEATURE / 2),
        Some((_, d, t)) => share(d, t, PER_FEATURE),
        None if features.1 == 0 => return None,
        None => 0,
    };
    Some((done.min(total) * PER_FEATURE + within.min(PER_FEATURE - 1), total * PER_FEATURE))
}

/// The count over an open's bar: the feature it is on of how many, then how far it is through
/// the file it reads in MB, or the part it converts (`Feature 12 of 40 · 123.4 / 470.0 MB`).
pub(crate) fn overall_text(features: (usize, usize), work: Option<(&str, usize, usize)>) -> Option<String> {
    let (done, total) = features;
    let count = |key: &str, d: usize, t: usize| solidcraft_ui_text::format(key, &[("done", &(d + 1).min(t).to_string()), ("total", &t.to_string())]);
    let feature = (total > 0).then(|| count("file_load.step_feature", done, total));
    let inner = work.filter(|(_, d, t)| *t > 0 && d < t).map(|(stage, d, t)| match stage {
        s if bytes_stage(s) => format!("{} / {} MB", mb(d), mb(t)),
        "converting" => count("file_load.step_part", d, t),
        _ => format!("{} / {t}", (d + 1).min(t)),
    });
    match (feature, inner) {
        (Some(feature), Some(inner)) => Some(format!("{feature} · {inner}")),
        (feature, inner) => feature.or(inner),
    }
}

/// Bytes in MB with one decimal (`123.4`).
pub(crate) fn mb(bytes: usize) -> String {
    format!("{:.1}", bytes as f64 / (1024.0 * 1024.0))
}

/// Cancel the operation `key` names (as [`current`] lists it). Its work stops at its next check
/// and nothing of it is applied; operations queued behind it go on.
pub fn cancel(app: &mut SolveApp, key: &str) -> Result<(), String> {
    // A summary row cancels the commands it stands for (each by its own serial, so the ones
    // after it do not shift).
    if let Some((kind, ..)) = FOLDS.iter().find(|(_, more, _)| key == *more) {
        let rows = current(app);
        let drawn: Vec<String> = app.operations.folded.extract_if(.., |key| key.starts_with(kind)).collect();
        // Those still waiting; with no panel drawn (off in Preferences), those past the first few.
        let keys: Vec<String> =
            if drawn.is_empty() { folded(&rows, kind) } else { drawn.into_iter().filter(|key| rows.iter().any(|r| r.key == *key)).collect() };
        if keys.is_empty() {
            return Err(format!("no operation `{key}` is under way"));
        }
        let count = keys.len();
        for key in keys {
            let _ = cancel(app, &key);
        }
        // One message for the one action, not the last command's; with what a paste that was under way
        // left behind, which nothing would say later.
        let more = tr!("operations.more_cancelled", count = &count.to_string());
        match crate::paste_job::dropped(app) {
            Some(left) => app.set_localized_status(format!("{more}. {left}"), false),
            None => app.set_status(more, false),
        }
        return Ok(());
    }
    let row = current(app).into_iter().find(|r| r.key == key).ok_or_else(|| format!("no operation `{key}` is under way"))?;
    let Some(how) = row.cancel else { return Err(tr!("operations.cannot_cancel", name = &row.label)) };
    if row.cancelling {
        return Ok(());
    }
    match how {
        Cancel::File => app.file_load.cancel_running(),
        Cancel::FileWaiting(serial) => crate::file_load::cancel_waiting(app, serial),
        Cancel::FileQueued(n) => app.file_load.cancel_queued(n),
        // Dropping the job stops its worker; the dialog stays open with its inputs.
        Cancel::Apply => {
            app.applying = None;
            crate::weld_wait::failed(app);
        }
        Cancel::History => {
            if let Some(job) = app.deferred.take() {
                app.redefine_after_finish.take_if(|(serial, _, _)| *serial == job.serial);
            }
            app.start_after_roll = None;
            crate::weld_wait::failed(app);
        }
        Cancel::HistoryQueued(n) => {
            if n < app.deferred_queue.len() {
                let (id, _, removed) = app.deferred_queue.remove(n);
                app.redefine_after_finish.take_if(|(serial, _, _)| *serial == removed);
                // (nor is a design saved or closed without the command cancelled)
                if crate::weld_wait::is_save(&id) {
                    crate::documents::save_dropped(app);
                } else {
                    crate::weld_wait::failed(app);
                }
            }
        }
        Cancel::SaveAllWaits => app.save_all_waits = false,
        Cancel::DeleteCheck => {
            if let Some(check) = app.delete_check.take() {
                check.progress.cancel();
                crate::weld_wait::failed(app);
            }
        }
        // It stops at its next check: the import stays as read, nothing it found is kept.
        Cancel::ImportCheck(id) => {
            if !app.session.model.cancel_import_check(id) {
                return Err(format!("no operation `{}` is under way", row.key));
            }
        }
        Cancel::FeatureChecks => {
            if !app.session.model.cancel_feature_checks() {
                return Err(format!("no operation `{}` is under way", row.key));
            }
        }
        // Dropping the check's answer is the cancel: the worker's read cannot be cut short, and
        // nothing it finds is applied.
        Cancel::Verify => {
            if app.verifying.take().is_none() {
                return Err(format!("no operation `{}` is under way", row.key));
            }
        }
        // It stops at its next check: the bodies done stay coloured, the rest are measured
        // when the analysis is run again.
        Cancel::Thickness => {
            if !crate::thickness_job::cancel(app) {
                return Err(format!("no operation `{}` is under way", row.key));
            }
        }
        // It stops at its next check: the pose that landed last stays shown.
        Cancel::MotionStudy => {
            if !crate::motion_study_job::cancel(app) {
                return Err(format!("no operation `{}` is under way", row.key));
            }
        }
        Cancel::DrawingCheck => {
            if !crate::drawing_check_job::cancel(app) {
                return Err(format!("no operation `{}` is under way", row.key));
            }
        }
        Cancel::FeatureEdit => {
            if let Some(edit) = app.pending_feature_edit.as_mut() {
                edit.cancel();
            }
        }
        Cancel::SketchRefresh => crate::sketch_view::cancel_refresh(app),
        Cancel::Agent => app.stop_agent_command(),
        Cancel::DrawingRead => {
            if let Some(read) = app.insert_read.as_mut() {
                read.cancel();
            }
            record(&mut app.operations, &row.key, row.label.clone(), Outcome::Cancelled);
            return Ok(());
        }
        // It says itself how it ended: a save already replacing the file goes through.
        Cancel::Save => {
            if let Some(saving) = &app.saving {
                saving.progress.cancel();
                if !saving.progress.is_cancelled() {
                    return Err(tr!("operations.cannot_cancel", name = &row.label));
                }
            }
            return Ok(());
        }
        Cancel::AgentQueued(serial) => app.cancel_held(serial),
        // Taken above: it is no row of `current`.
        Cancel::More => return Ok(()),
    }
    record(&mut app.operations, &row.key, row.label.clone(), Outcome::Cancelled);
    app.set_status(tr!("operations.cancelled", name = &row.label), false);
    Ok(())
}

/// How an operation ended.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// It did what it was asked.
    Done,
    /// It failed, saying why (as the status line does).
    Failed(String),
    /// It was cancelled: nothing of it was applied.
    Cancelled,
}

impl Outcome {
    fn id(&self) -> &'static str {
        match self {
            Outcome::Done => "done",
            Outcome::Failed(_) => "failed",
            Outcome::Cancelled => "cancelled",
        }
    }

    /// How long its row stays after it ended, fully shown and then fading (ms): a failure stays
    /// long enough to be seen.
    fn shown_for(outcome: Option<&Outcome>) -> (f64, f64) {
        match outcome {
            Some(Outcome::Failed(_)) => (FAILED_MS, FADE_MS),
            _ => (0.0, FADE_MS),
        }
    }
}

/// How long a failed operation's row stays before it fades (ms).
pub const FAILED_MS: f64 = 2500.0;

/// How long `ui.operations` lists an operation that ended (ms), and how many it keeps.
const FINISHED_MS: f64 = 60_000.0;
const FINISHED_KEPT: usize = 16;

/// An operation that ended, as `ui.operations` lists it for a while.
#[derive(Clone, Debug)]
struct Finished {
    key: String,
    label: String,
    outcome: Outcome,
    at: f64,
}

/// The operation `key` ended with `outcome`: its row fades out saying so, and `ui.operations`
/// lists it for a minute. The work itself calls this where it ends; an operation that ends
/// without it fades out without saying how. One never seen under way (done within the app's
/// wait, between two frames) had no row, and is not listed either.
pub(crate) fn ended(app: &mut SolveApp, key: &str, outcome: Outcome) {
    let Some(label) = app.operations.labels.iter().rev().find(|(k, _)| k == key).map(|(_, label)| label.clone()) else { return };
    record(&mut app.operations, key, label, outcome);
}

fn record(panel: &mut Panel, key: &str, label: String, outcome: Outcome) {
    let now = crate::now_ms();
    panel.finished.retain(|f| now - f.at < FINISHED_MS && f.key != key);
    if panel.finished.len() >= FINISHED_KEPT {
        panel.finished.remove(0);
    }
    panel.finished.push(Finished { key: key.to_string(), label, outcome, at: now });
}

/// Records how an operation ended, for work that finishes on its own (the tests read of a
/// drawing): `ui.operations` lists it with the ones it cancelled.
pub(crate) fn record_ended(app: &mut SolveApp, key: &str, label: String, outcome: Outcome) {
    record(&mut app.operations, key, label, outcome);
}

/// A row on screen: what it showed last, and since when it is gone (fading out).
#[derive(Clone, Debug)]
struct Shown {
    row: Row,
    gone_at: Option<f64>,
}

/// The panel's rows, kept from frame to frame for the fades.
#[derive(Clone, Debug)]
pub struct Panel {
    /// Oldest first: the bottom row.
    shown: Vec<Shown>,
    /// Where the panel was drawn this frame, for the toasts to keep clear of.
    pub(crate) rect: Option<Rect>,
    /// The operations that ended lately and how ([`ended`]), oldest first.
    finished: Vec<Finished>,
    /// The names of the operations seen under way, for those that end ([`ended`]).
    labels: Vec<(String, String)>,
    /// Whether [`show`] had room to show the panel's rows. The card over the design falls back to
    /// a file operation when it has not; it reads the last frame's value, because it decides
    /// before the panel is laid out. True until the first frame, which assumes the room is there.
    pub(crate) panel_drew: bool,
    /// The keys of the waiting commands the summary row stood for when the panel was last drawn:
    /// its X cancels those, even if the queue has moved since.
    folded: Vec<String>,
}

impl Default for Panel {
    fn default() -> Self {
        Panel { shown: Vec::new(), rect: None, finished: Vec::new(), labels: Vec::new(), panel_drew: true, folded: Vec::new() }
    }
}

impl Panel {
    /// Take in the operations under way `now` (ms on [`frame_ms`]'s clock), oldest first: a new one goes on top, one
    /// still running is brought up to date where it is, and one gone starts fading; rows that
    /// faded out go.
    pub fn update(&mut self, rows: Vec<Row>, now: f64) {
        for shown in &mut self.shown {
            match rows.iter().find(|r| r.key == shown.row.key) {
                Some(row) => (shown.row, shown.gone_at) = (row.clone(), None),
                None if shown.gone_at.is_none() => {
                    shown.gone_at = Some(now);
                    // Nothing left to cancel. Done: a full bar while it fades. Failed or
                    // cancelled: the bar where it stopped, saying so. Not said: as it was.
                    let outcome = self.finished.iter().rev().find(|f| f.key == shown.row.key).map(|f| f.outcome.clone());
                    let outcome = outcome.or_else(|| shown.row.cancelling.then_some(Outcome::Cancelled));
                    if outcome == Some(Outcome::Done) {
                        shown.row.steps = shown.row.steps.map(|(_, total)| (total, total));
                    }
                    shown.row.ended = outcome;
                    shown.row.cancel = None;
                    shown.row.cancelling = false;
                    shown.row.queued = false;
                    shown.row.waiting = false;
                }
                None => {}
            }
        }
        self.shown.retain(|s| {
            let (hold, fade) = Outcome::shown_for(s.row.ended.as_ref());
            s.gone_at.is_none_or(|gone| now - gone < hold + fade)
        });
        // Quick ones (each part of a paste) end faster than they fade: only the last few are left
        // to, or their rows alone would make the panel taller than the view.
        let fades = |s: &Shown| s.gone_at.is_some() && !matches!(s.row.ended, Some(Outcome::Failed(_) | Outcome::Cancelled));
        let mut extra = self.shown.iter().filter(|s| fades(s)).count().saturating_sub(MAX_WAITING_SHOWN);
        self.shown.retain(|s| {
            let goes = extra > 0 && fades(s);
            extra -= usize::from(goes);
            !goes
        });
        self.name(&rows);
        // Names are kept for the operations still on screen or under way, those the summary row
        // stands for too: one that ends there is listed like any other.
        let kept: std::collections::HashSet<&str> =
            self.shown.iter().map(|s| &s.row.key).chain(rows.iter().map(|r| &r.key)).chain(&self.folded).map(String::as_str).collect();
        self.labels.retain(|(key, _)| kept.contains(key.as_str()));
        for row in rows {
            if !self.shown.iter().any(|s| s.row.key == row.key) {
                self.shown.push(Shown { row, gone_at: None });
            }
        }
        // A summary row stands above the waiting rows it follows, also when one unfolds after it.
        for (kind, more, _) in FOLDS {
            let last = self.shown.iter().rposition(|s| s.row.key.starts_with(kind));
            if let (Some(at), Some(last)) = (self.shown.iter().position(|s| s.row.key == more), last)
                && last > at
            {
                self.shown[at..=last].rotate_left(1);
            }
        }
    }

    /// Keeps the names of `rows` for when they end ([`ended`]).
    fn name(&mut self, rows: &[Row]) {
        let named: std::collections::HashSet<&str> = rows.iter().map(|r| r.key.as_str()).collect();
        self.labels.retain(|(key, _)| !named.contains(key.as_str()));
        self.labels.extend(rows.iter().map(|r| (r.key.clone(), r.label.clone())));
    }

    /// The rows on screen, bottom first, with how opaque each is (fading out: less).
    pub fn rows(&self, now: f64) -> impl Iterator<Item = (&Row, f32)> {
        self.shown.iter().map(move |s| {
            let (hold, fade) = Outcome::shown_for(s.row.ended.as_ref());
            (&s.row, s.gone_at.map_or(1.0, |gone| (1.0 - (now - gone - hold) / fade).clamp(0.0, 1.0) as f32))
        })
    }

    /// Whether anything is on screen.
    pub fn is_empty(&self) -> bool {
        self.shown.is_empty()
    }
}

/// The panel's clock (ms): the frames' own time (`input.time`), not the wall clock. The app's
/// frames follow the wall clock, so nothing changes there; in a test harness, whose frames are
/// 1/60 s apart however long each takes, a row's fade lasts the same frames on any machine. On
/// the wall clock it lasted fewer frames on a loaded machine, and the toasts placed clear of the
/// panel moved sooner.
pub(crate) fn frame_ms(ctx: &egui::Context) -> f64 {
    ctx.input(|i| i.time) * 1000.0
}

/// Bring the panel up to date and draw it in `view`'s bottom-right corner, above the frame-rate
/// readout and its details, left of a pane over that corner. Off in Preferences: nothing.
pub(crate) fn show(app: &mut SolveApp, ui: &egui::Ui, view: Rect) {
    app.operations.rect = None;
    let now = frame_ms(ui.ctx());
    let mut rows = current(app);
    if !app.preferences.operations_panel {
        // Not shown, but the names are kept for `ui.operations`' list of those that ended.
        app.operations.shown.clear();
        app.operations.folded.clear();
        app.operations.update(rows, now);
        app.operations.shown.clear();
        app.operations.panel_drew = false;
        return;
    }
    // "Wait for files to open" gives a file operation the card over the design, with its own
    // Cancel: its row here would say the same thing twice. The card used as a fallback (no room
    // for the panel) keeps the row, so the panel can measure whether it has room again.
    if app.preferences.file_operations_wait {
        rows.retain(|r| !r.key.starts_with("file:"));
        app.operations.shown.retain(|s| !s.row.key.starts_with("file:"));
    }
    // An agent can queue dozens of commands, and so can a paste: those past the first few are one row.
    app.operations.name(&rows);
    app.operations.folded.clear();
    for (kind, key, agent) in FOLDS {
        let more = folded(&rows, kind);
        if more.is_empty() {
            continue;
        }
        let gone: std::collections::HashSet<&str> = more.iter().map(String::as_str).collect();
        rows.retain(|r| !gone.contains(r.key.as_str()));
        let label = tr!("operations.more_waiting", count = &more.len().to_string());
        rows.push(Row { queued: true, agent, cancel: Some(Cancel::More), ..Row::new(key.into(), label) });
        app.operations.folded.extend(more);
    }
    app.operations.update(rows, now);
    if app.operations.is_empty() {
        return;
    }
    let ctx = ui.ctx().clone();
    let t = Tokens::get();
    let painter = ui.painter().clone();
    let (pad, gap) = (t.space_4, t.space_3);
    // In the bottom-right corner, above the frame-rate readout, beside the panes over the view
    // and above the navigation bar where they meet.
    let n = app.operations.shown.len() as f32;
    let height = 2.0 * pad + n * ROW + (n - 1.0).max(0.0) * gap;
    let bottom = app.frame_rate.top.filter(|top| top.is_finite() && *top > view.top()).map_or(view.bottom() - MARGIN, |top| top - 6.0);
    let at = Rect::from_min_max(pos2(view.right() - MARGIN - WIDTH, bottom - height), pos2(view.right() - MARGIN, bottom));
    let mut column = crate::frame_rate::clear_corner_controls(app, &ctx, at, view);
    // A wide dialog such as the configuration table can leave less than WIDTH
    // beside it. Once the panel reaches the left edge, its Stop button is still
    // under the dialog. Shorten the bar and label, or try above the dialog.
    if let Some(card) = app.viewport.dialog_rect.filter(|card| card.intersects(column)) {
        let panes = crate::shell::covered_rects(app);
        let fits = |r: Rect| view.contains_rect(r) && !panes.iter().any(|pane| pane.intersects(r));
        let beside = Rect::from_min_max(column.min, pos2(card.left() - MARGIN, column.bottom()));
        if beside.width() >= MIN_WIDTH && fits(beside) {
            column = beside;
        } else {
            let above = at.translate(vec2(view.center().x - at.center().x, card.top() - MARGIN - at.bottom()));
            let clear = crate::frame_rate::clear_corner_controls(app, &ctx, above, view);
            if fits(clear) {
                column = clear;
            }
        }
    }
    let bottom = column.bottom();
    // Each row slides to its place: the rows above one that went move down into its place.
    let mut target = bottom - pad;
    let mut placed = Vec::new();
    for (row, alpha) in app.operations.rows(now) {
        let y = ctx.animate_value_with_time(egui::Id::unique(("sc_operation_y", &row.key)), target, SLIDE_S);
        placed.push((row.clone(), alpha, y));
        target -= ROW + gap;
    }
    let Some(top) = placed.iter().map(|(_, _, y)| *y - ROW).reduce(f32::min) else {
        app.operations.panel_drew = false;
        return;
    };
    let panel = Rect::from_min_max(pos2(column.left(), top - pad), pos2(column.right(), bottom));
    if panel.height() <= 0.0 || panel.top() < view.top() || panel.width() < MIN_WIDTH {
        app.operations.panel_drew = false;
        return;
    }
    // Clicks on the panel are its own, not the view's.
    let _ = ui.interact(panel, egui::Id::unique("sc_operations"), Sense::click());
    // The first surface outside the container hosts to ask for a blurred backdrop: the running-operations card.
    painter.add(crate::blur::Backdrop::new(panel).corners(t.radius_sm).shape(&painter));
    painter.rect(panel, t.radius_sm, t.overlay, t.control_border_stroke(t.border), egui::StrokeKind::Inside);
    crate::scenario::publish_rect("operations:panel", panel);
    app.operations.rect = Some(panel);
    app.operations.panel_drew = true;
    let mut cancel = None;
    for (row, alpha, y) in placed {
        let r = Rect::from_min_max(pos2(panel.left() + pad, y - ROW), pos2(panel.right() - pad, y));
        if paint_row(ui, &painter, &t, &row, alpha, r, panel) {
            cancel = Some(row.key.clone());
        }
    }
    if let Some(key) = cancel {
        let _ = self::cancel(app, &key);
    }
    // The bars and fades move: keep drawing while the panel shows.
    ctx.request_repaint_after(std::time::Duration::from_millis(33));
}

/// One row in `r`: name, bar with its step, and the X. True when the X was clicked.
fn paint_row(ui: &egui::Ui, painter: &egui::Painter, t: &Tokens, row: &Row, alpha: f32, r: Rect, panel: Rect) -> bool {
    let fade = |c: Color32| c.gamma_multiply(alpha);
    let accent = match row.ended {
        Some(Outcome::Failed(_)) => t.error,
        _ if row.agent => solidcraft_look::pointer::agent(),
        _ => t.form_primary,
    };
    // Over the row (the X's own tip wins over its corner), opening beside the panel so no row is
    // covered: why a failed row failed, else the steps of a batch still to come.
    let tip = match &row.ended {
        Some(Outcome::Failed(why)) => Some(why.clone()),
        _ if row.next.is_empty() => None,
        _ => Some(row.next.iter().map(|(n, name)| numbered(*n, name)).collect::<Vec<_>>().join("\n")),
    };
    if let Some(tip) = tip {
        let _ = ui.interact(r, egui::Id::unique(("sc_operation_row", &row.key)), Sense::hover()).backing_on_hover_text_beside(panel, tip);
    }
    crate::scenario::publish_rect(&format!("operations:row:{}", row.key), r);
    // The X on the right.
    let x = Rect::from_center_size(pos2(r.right() - ROW * 0.5, r.center().y), vec2(ROW - 6.0, ROW - 6.0));
    let response =
        ui.interact(x, egui::Id::unique(("sc_operation_cancel", &row.key)), if row.cancellable() { Sense::click() } else { Sense::hover() });
    let response = response.backing_on_hover_text(if row.cancellable() {
        tr!("operations.cancel", name = &row.label)
    } else {
        tr!("operations.cannot_cancel", name = &row.label)
    });
    if row.cancellable() && response.hovered() {
        painter.rect_filled(x, t.radius_sm, fade(t.hover));
    }
    let colour = if row.cancellable() { fade(t.error) } else { fade(t.text_dim).gamma_multiply(0.5) };
    let arm = x.shrink(x.width() * 0.3);
    let stroke = Stroke::new(2.0, colour);
    painter.line_segment([arm.left_top(), arm.right_bottom()], stroke);
    painter.line_segment([arm.right_top(), arm.left_bottom()], stroke);
    crate::scenario::publish_handle(&format!("operations:cancel:{}", row.key), x.center());
    // The name on the left, cut short to its share of the row.
    let name_w = (r.width() - ROW) * 0.4;
    let font = FontId::proportional(t.font_label);
    let job = egui::text::LayoutJob {
        wrap: egui::text::TextWrapping::truncate_at_width(name_w - 6.0),
        ..egui::text::LayoutJob::simple_singleline(row.label.clone(), font, fade(t.text))
    };
    let galley = painter.layout_job(job);
    let rise = egui::galley_cap_ink_rise(painter, &galley);
    painter.galley(pos2(r.left(), r.center().y - galley.size().y * 0.5 - rise), galley, fade(t.text));
    // The bar between them, the step over it.
    let bar = Rect::from_min_max(pos2(r.left() + name_w, r.center().y - 7.0), pos2(x.left() - 6.0, r.center().y + 7.0));
    painter.rect_filled(bar, t.space_3, fade(t.dialog_rule));
    match row.fraction() {
        Some(f) if f > 0.0 => {
            painter.rect_filled(Rect::from_min_size(bar.min, vec2(bar.width() * f, bar.height())), t.space_3, fade(accent));
        }
        Some(_) => {}
        // Not told how far it is: a stripe going to and fro.
        None if !row.queued && !row.waiting && !row.cancelling && row.ended.is_none() => {
            let phase = (ui.ctx().input(|i| i.time) * 0.8).fract() as f32;
            let w = bar.width() * 0.3;
            let left = bar.left() + (bar.width() - w) * (1.0 - (phase * 2.0 - 1.0).abs());
            painter.rect_filled(Rect::from_min_size(pos2(left, bar.top()), vec2(w, bar.height())), t.space_3, fade(accent));
        }
        None => {}
    }
    if let Some(status) = row.status() {
        // The text keeps to the bar (#29122): one wider than it would run over the name and the X.
        let font = FontId::monospace(t.font_small);
        let room = (bar.width() - 8.0).max(0.0);
        let fits = |text: &str| painter.layout_no_wrap(text.to_string(), font.clone(), Color32::PLACEHOLDER).size().x <= room;
        let (shown, cut) = status_over_bar(&status, fits);
        let job = egui::text::LayoutJob {
            wrap: egui::text::TextWrapping::truncate_at_width(room),
            ..egui::text::LayoutJob::simple_singleline(shown, font, fade(t.text))
        };
        let galley = painter.layout_job(job);
        let cut = cut || galley.elided;
        let rise = egui::galley_cap_ink_rise(painter, &galley);
        let at = Align2::CENTER_CENTER.anchor_size(bar.center(), galley.size()).translate(vec2(0.0, -rise));
        painter.galley(at.min, galley, fade(t.text));
        if cut {
            let _ = ui.interact(bar, egui::Id::unique(("sc_operation_status", &row.key)), Sense::hover()).backing_on_hover_text(status);
        }
    }
    row.cancellable() && response.clicked()
}

/// What a row shows over its bar of `status`, and whether that is less than all of it: all of it
/// when `fits` says so. Otherwise its parts (`Feature 1 of 1 · Part 1019 of 2025`) go from the
/// front, behind a "…", until the rest fits: the last part is the one that counts up. A last part
/// that does not fit either is returned as it is, for the painter to cut at the bar's width.
fn status_over_bar(status: &str, fits: impl Fn(&str) -> bool) -> (String, bool) {
    if fits(status) {
        return (status.to_string(), false);
    }
    let mut rest = status;
    while let Some((_, tail)) = rest.split_once(" · ") {
        let shown = format!("… {tail}");
        if fits(&shown) {
            return (shown, true);
        }
        rest = tail;
    }
    (rest.to_string(), true)
}

/// `ui.operations`: list the operations under way (`{}`), or cancel one (`{"cancel": key}`).
pub fn control(app: &mut SolveApp, p: &Value) -> Result<Value, String> {
    if let Some(key) = p.get("cancel").and_then(Value::as_str) {
        return cancel(app, key).map(|()| json!({"cancelled": key}));
    }
    let under_way = current(app);
    for row in &under_way {
        app.operations.labels.retain(|(key, _)| *key != row.key);
        app.operations.labels.push((row.key.clone(), row.label.clone()));
    }
    let rows: Vec<Value> = under_way
        .iter()
        .rev()
        .map(|r| {
            json!({
                "key": r.key,
                "label": r.label,
                "steps": r.steps.map(|(done, total)| json!({"done": done, "total": total})),
                "percent": r.percent,
                "text": r.text,
                "queued": r.queued,
                "cancelling": r.cancelling,
                "cancellable": r.cancellable(),
                "next": r.next.iter().map(|(_, name)| name).collect::<Vec<_>>(),
            })
        })
        .collect();
    // Those that ended in the last minute, newest first, and how.
    let now = crate::now_ms();
    let finished: Vec<Value> = app
        .operations
        .finished
        .iter()
        .rev()
        .filter(|f| now - f.at < FINISHED_MS)
        .map(|f| {
            let mut v = json!({"key": f.key, "label": f.label, "outcome": f.outcome.id(), "ms_ago": (now - f.at).max(0.0).round()});
            if let Outcome::Failed(why) = &f.outcome {
                v["error"] = json!(why);
            }
            v
        })
        .collect();
    Ok(json!({"operations": rows, "finished": finished, "shown": app.operations.rect.is_some()}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(key: &str, steps: Option<(usize, usize)>) -> Row {
        Row { steps, cancel: Some(Cancel::Apply), ..Row::new(key.into(), key.into()) }
    }

    /// An open's bar only moves forward through the STEP files its features read: each file's
    /// bytes and then its parts fill the share of its feature, and the stale end of the last
    /// import's count is not counted again.
    #[test]
    fn an_opens_bar_only_moves_forward_through_its_imports() {
        let at = |features, work| {
            let (d, t) = overall_steps(features, work).unwrap();
            d as f64 / t as f64
        };
        let seen = [
            at((3, 10), None),
            at((3, 10), Some(("reading", 10, 100))),
            at((3, 10), Some(("reading", 99, 100))),
            at((3, 10), Some(("converting", 0, 8))),
            at((3, 10), Some(("converting", 7, 8))),
            at((4, 10), Some(("converting", 8, 8))),
            at((4, 10), None),
            at((4, 10), Some(("reading", 1, 100))),
            at((10, 10), None),
        ];
        assert!(seen.windows(2).all(|w| w[0] <= w[1]), "{seen:?}");
        assert!(seen[1] > seen[0] && seen[4] < 0.4 && (seen[8] - 1.0).abs() < 1e-9, "{seen:?}");
        assert_eq!(overall_steps((0, 0), None), None);
        assert_eq!(overall_steps((0, 0), Some(("reading", 1, 2))), Some((250, 1000)));
    }

    /// A text wider than its bar keeps the part that counts up (#29122): the parts before it go,
    /// behind a "…". One that fits is shown whole, and a single part too wide is left to the
    /// painter, which cuts it at the bar's width.
    #[test]
    fn a_status_wider_than_its_bar_keeps_its_last_part() {
        let within = |room: usize| move |text: &str| text.chars().count() <= room;
        let open = "Feature 1 of 1 · Part 1019 of 2025";
        assert_eq!(status_over_bar(open, within(40)), (open.to_string(), false));
        assert_eq!(status_over_bar(open, within(20)), ("… Part 1019 of 2025".to_string(), true));
        assert_eq!(status_over_bar("a · b · Part 3 of 4", within(15)), ("… Part 3 of 4".to_string(), true));
        assert_eq!(status_over_bar("a · b · Part 3 of 4", within(17)), ("… b · Part 3 of 4".to_string(), true));
        assert_eq!(status_over_bar(open, within(5)), ("Part 1019 of 2025".to_string(), true));
        assert_eq!(status_over_bar("3 / 12", within(6)), ("3 / 12".to_string(), false));
        assert_eq!(status_over_bar("", within(0)), (String::new(), false));
    }

    /// An open's count says the feature it is on and how far the file it reads is.
    #[test]
    fn an_opens_count_says_the_feature_and_the_file_read() {
        crate::i18n::install();
        assert_eq!(overall_text((2, 5), Some(("reading", 3 << 20, 10 << 20))).as_deref(), Some("Feature 3 of 5 · 3.0 / 10.0 MB"));
        assert_eq!(overall_text((2, 5), Some(("converting", 3, 9))).as_deref(), Some("Feature 3 of 5 · Part 4 of 9"));
        assert_eq!(overall_text((2, 5), Some(("reading", 9, 9))).as_deref(), Some("Feature 3 of 5"));
        assert_eq!(overall_text((0, 0), Some(("reading", 1 << 20, 4 << 20))).as_deref(), Some("1.0 / 4.0 MB"));
        let mut open = row("open", Some((3500, 10000)));
        open.text = overall_text((3, 10), Some(("reading", 1 << 20, 4 << 20)));
        assert_eq!(open.status().as_deref(), Some("Feature 4 of 10 · 1.0 / 4.0 MB"));
    }

    /// One that ended done has a full bar even when its work counted no steps; one still running
    /// without them has none (its stripe says it is working).
    #[test]
    fn a_done_row_without_steps_has_a_full_bar() {
        let mut done = row("done", None);
        done.ended = Some(Outcome::Done);
        assert_eq!(done.fraction(), Some(1.0));
        assert_eq!(row("running", None).fraction(), None);
    }

    /// #42177 (review): a copy that waits behind the summary row keeps its name, however many wait, so
    /// that it can say how it ended.
    #[test]
    fn a_waiting_row_behind_the_summary_keeps_its_name() {
        let mut panel = Panel::default();
        let waiting: Vec<Row> = (0..100).map(|n| row(&format!("history:{n}"), None)).collect();
        panel.name(&waiting);
        panel.folded = waiting[4..].iter().map(|r| r.key.clone()).collect();
        panel.update(waiting[..4].to_vec(), 0.0);
        assert_eq!(panel.labels.len(), 100);
        panel.folded.clear();
        panel.update(waiting[..4].to_vec(), 10.0);
        assert_eq!(panel.labels.len(), 4, "one that is gone keeps none");
    }

    /// A new operation goes on top; one that ends shows a full bar, can't be cancelled and fades
    /// out over `FADE_MS`, then goes, and the rows above it take its place.
    #[test]
    fn new_rows_go_on_top_and_ended_ones_fade_out_then_go() {
        let mut panel = Panel::default();
        panel.update(vec![row("a", Some((1, 4)))], 0.0);
        panel.update(vec![row("a", Some((2, 4))), row("b", None)], 100.0);
        let keys: Vec<&str> = panel.rows(100.0).map(|(r, _)| r.key.as_str()).collect();
        assert_eq!(keys, ["a", "b"], "bottom first: the newer is above");
        assert_eq!(panel.rows(100.0).next().unwrap().0.steps, Some((2, 4)), "brought up to date in place");
        // `a` ends, saying it is done.
        panel.finished.push(Finished { key: "a".into(), label: "a".into(), outcome: Outcome::Done, at: 200.0 });
        panel.update(vec![row("b", None)], 200.0);
        let (a, alpha) = panel.rows(200.0 + FADE_MS / 2.0).next().unwrap();
        assert_eq!((a.key.as_str(), a.steps, a.cancellable()), ("a", Some((4, 4)), false));
        assert!((alpha - 0.5).abs() < 1e-3, "{alpha}");
        panel.update(vec![row("b", None)], 200.0 + FADE_MS);
        let keys: Vec<&str> = panel.rows(200.0 + FADE_MS).map(|(r, _)| r.key.as_str()).collect();
        assert_eq!(keys, ["b"]);
        // One failed stays a while where it stopped, red and saying so, then fades.
        panel.update(vec![row("f", Some((2, 5)))], 290.0 + FADE_MS);
        panel.finished.push(Finished { key: "f".into(), label: "f".into(), outcome: Outcome::Failed("no room".into()), at: 295.0 });
        panel.update(Vec::new(), 295.0 + FADE_MS);
        let failed = |panel: &Panel, at: f64| panel.rows(at).find(|(r, _)| r.key == "f").map(|(r, alpha)| (r.steps, r.status(), alpha));
        let says = Some(solidcraft_ui_text::tr_by_id("operations.failed").to_string());
        assert_eq!(failed(&panel, 295.0 + FADE_MS + FAILED_MS - 1.0), Some((Some((2, 5)), says, 1.0)), "shown in full while it holds");
        panel.update(Vec::new(), 300.0 + 2.0 * FADE_MS + FAILED_MS);
        assert!(failed(&panel, 300.0 + 2.0 * FADE_MS + FAILED_MS).is_none(), "then gone");
        // One that ends without saying how fades as it was.
        panel.update(vec![row("u", Some((1, 3)))], 300.0 + FADE_MS);
        panel.update(Vec::new(), 301.0 + FADE_MS);
        let (u, _) = panel.rows(301.0 + FADE_MS).find(|(r, _)| r.key == "u").unwrap();
        assert_eq!((u.steps, &u.ended, u.status().as_deref()), (Some((1, 3)), &None, Some("2 / 3")), "as it last was");
        panel.update(Vec::new(), 302.0 + 2.0 * FADE_MS);
        // One cancelled fades out where it stopped, saying so.
        panel.update(vec![row("b", Some((3, 9)))], 300.0 + FADE_MS);
        panel.finished.push(Finished { key: "b".into(), label: "b".into(), outcome: Outcome::Cancelled, at: 300.0 });
        panel.update(Vec::new(), 310.0 + FADE_MS);
        let (b, _) = panel.rows(310.0 + FADE_MS).next().unwrap();
        assert_eq!(
            (b.steps, &b.ended, b.status()),
            (Some((3, 9)), &Some(Outcome::Cancelled), Some(solidcraft_ui_text::tr_by_id("operations.stopped").to_string()))
        );
        panel.update(Vec::new(), 400.0 + 2.0 * FADE_MS);
        assert!(panel.is_empty());
        // One that comes back while fading is running again.
        panel.update(vec![row("b", None), row("c", None)], 1000.0);
        panel.update(vec![row("c", None)], 1010.0);
        panel.update(vec![row("b", None), row("c", None)], 1020.0);
        assert!(panel.rows(1020.0).all(|(_, alpha)| alpha == 1.0));
    }

    #[test]
    fn steps_read_as_the_step_on_of_how_many() {
        let r = row("a", Some((2, 12)));
        assert_eq!(r.status().as_deref(), Some("3 / 12"));
        assert_eq!(r.fraction(), Some(2.0 / 12.0));
        assert_eq!(row("a", Some((12, 12))).status().as_deref(), Some("12 / 12"));
        assert_eq!(row("a", Some((0, 1))).status(), None, "one step: just the bar");
        assert_eq!(row("a", None).fraction(), None);
        assert_eq!(row("a", Some((5, 0))).fraction(), None, "hostile counts");
        // Completed counts say how many are done, including none.
        let mut completed = row("a", Some((2, 12)));
        completed.completed = true;
        assert_eq!(completed.status().as_deref(), Some("2 / 12"));
        let mut none = row("a", Some((0, 12)));
        none.completed = true;
        assert_eq!(none.status().as_deref(), Some("0 / 12"));
    }

    /// A history command computing off the window thread shows as a row with its command's name
    /// and how far its evaluation is; the panel's X (here through `ui.operations`) cancels it:
    /// its worker stops, and nothing of it is applied.
    #[test]
    fn a_history_command_computing_is_listed_and_cancelled() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 20})).unwrap();
        // The boxes' own SMLib checks are not the rows this test is about.
        h.app.session.settle_feature_checks(true);
        assert!(!h.app.session.model.checking_features());
        let features = h.app.session.doc.features.len();
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        h.app.run_heavy("edit.undo", json!({})).unwrap();
        h.app.run_heavy("edit.undo", json!({})).unwrap();
        let listed = control(&mut h.app, &json!({})).unwrap();
        let rows = listed["operations"].as_array().unwrap().clone();
        assert_eq!(rows.len(), 2, "{listed}");
        let key = |i: usize| rows[i]["key"].as_str().unwrap().to_string();
        assert_eq!((rows[0]["queued"].clone(), rows[1]["queued"].clone()), (json!(true), json!(false)), "newest first: {listed}");
        assert_eq!(rows[1]["label"], command_name("edit.undo"));
        let progress = h.app.deferred.as_ref().unwrap().progress.clone();
        // The waiting one goes, and the running one keeps its key; then it stops.
        control(&mut h.app, &json!({"cancel": key(0)})).unwrap();
        assert!(h.app.deferred_queue.is_empty());
        assert_eq!(current(&h.app).iter().map(|r| r.key.clone()).collect::<Vec<_>>(), [key(1)]);
        control(&mut h.app, &json!({"cancel": key(1)})).unwrap();
        assert!(h.app.deferred.is_none() && progress.is_cancelled());
        h.frames(3);
        assert_eq!(h.app.session.doc.features.len(), features, "nothing was undone");
        assert!(control(&mut h.app, &json!({"cancel": key(1)})).is_err(), "gone");
        // Both are listed as ended, cancelled, newest first.
        let finished = control(&mut h.app, &json!({})).unwrap()["finished"].clone();
        let ended: Vec<(String, String)> =
            finished.as_array().unwrap().iter().map(|f| (f["key"].as_str().unwrap().into(), f["outcome"].as_str().unwrap().into())).collect();
        assert_eq!(ended, [(key(1), "cancelled".to_string()), (key(0), "cancelled".to_string())], "{finished}");
    }

    /// An operation seen under way says how it ended: `ui.operations` lists it for a while as done,
    /// or as failed with the error the status line gives, and its row fades out saying so.
    #[test]
    fn ended_operations_are_listed_with_their_outcome() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.frames(2);
        let outcome = |h: &mut crate::scenario::Harness, key: &str| {
            let listed = control(&mut h.app, &json!({})).unwrap();
            listed["finished"].as_array().unwrap().iter().find(|f| f["key"] == key).cloned()
        };
        // An undo computing (held), seen under way, then done.
        let (job, release) = crate::deferred::Deferred::held("edit.undo");
        let key = format!("history:{}", job.serial);
        h.app.deferred = Some(job);
        h.frames(2);
        assert!(crate::scenario::rect_of(&format!("operations:row:{key}")).is_some(), "seen under way");
        drop(release);
        h.frames(2);
        assert_eq!(h.app.session.doc.features.len(), 0, "the undo ran");
        let done = outcome(&mut h, &key).expect("listed once it ended");
        assert_eq!((done["outcome"].as_str(), done["label"].as_str()), (Some("done"), Some(command_name("edit.undo").as_str())), "{done}");
        // A redo with nothing to redo fails, saying why.
        h.app.run("edit.redo", json!({})).unwrap();
        let (job, release) = crate::deferred::Deferred::held("edit.redo");
        let key = format!("history:{}", job.serial);
        h.app.deferred = Some(job);
        h.frames(2);
        drop(release);
        h.frames(2);
        let failed = outcome(&mut h, &key).expect("listed once it ended");
        assert_eq!(failed["outcome"], "failed", "{failed}");
        assert!(failed["error"].as_str().is_some_and(|e| !e.is_empty()), "{failed}");
        let row = h
            .app
            .operations
            .rows(crate::operations::frame_ms(&h.ctx))
            .find(|(r, _)| r.key == key)
            .map(|(r, _)| r.clone())
            .expect("its row stays a while");
        assert_eq!(row.status(), Some(solidcraft_ui_text::tr_by_id("operations.failed").to_string()));
        // Done within the app's wait (never a row): not listed.
        h.app.apply_off_thread = Some(std::time::Duration::from_secs(60));
        h.app.run_heavy("edit.undo", json!({})).unwrap();
        let listed = control(&mut h.app, &json!({})).unwrap();
        assert_eq!(listed["finished"].as_array().unwrap().len(), 2, "{listed}");
    }

    /// The panel shows the rows in the view's corner, above the frame-rate readout, the newer
    /// above the older; off in Preferences it doesn't.
    #[test]
    fn the_panel_sits_in_the_corner_above_the_frame_rate_and_the_preference_turns_it_off() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.show_frame_rate = true;
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.frames(3);
        // A command computing (held until `release` goes) and one waiting behind it.
        let (job, release) = crate::deferred::Deferred::held("edit.undo");
        h.app.deferred = Some(job);
        let (running, waiting) = (h.app.deferred.as_ref().unwrap().serial, serial());
        h.app.deferred_queue.push(("edit.redo".into(), json!({}), waiting));
        h.frames(2);
        let panel = crate::scenario::rect_of("operations:panel").expect("the panel is drawn");
        let view = h.app.viewport.rect.unwrap();
        assert!(view.contains_rect(panel), "{panel:?} in {view:?}");
        assert!(panel.right() > view.center().x && panel.bottom() > view.center().y, "bottom right: {panel:?} in {view:?}");
        if let Some(readout) = crate::scenario::rect_of("viewport:frame_rate") {
            assert!(panel.bottom() <= readout.top(), "above the readout: {panel:?} {readout:?}");
        }
        let older = crate::scenario::rect_of(&format!("operations:row:history:{running}")).unwrap();
        let newer = crate::scenario::rect_of(&format!("operations:row:history:{waiting}")).unwrap();
        assert!(newer.bottom() <= older.top() + 0.5, "the newer on top: {newer:?} {older:?}");
        assert!(crate::scenario::handle_at(&format!("operations:cancel:history:{running}")).is_some());
        h.app.preferences.operations_panel = false;
        h.frame();
        assert!(h.app.operations.rect.is_none() && crate::scenario::rect_of("operations:panel").is_none());
        drop(release);
    }

    /// The feature checks' batch shows as one row: its count, the stripe while one check runs,
    /// and X cancels the batch.
    #[test]
    fn a_feature_check_is_an_operation_with_progress_and_cancel() {
        use solidcraft_engine::doc::FeatureChecksProgress;
        let row = feature_check_row(FeatureChecksProgress { serial: 9, done: 2, total: 5, cancelling: false });
        assert_eq!((row.key.as_str(), row.label.as_str()), ("feature-check:9", tr!("operations.feature_check")));
        assert_eq!(row.steps, Some((2, 5)));
        assert_eq!(row.status().as_deref(), Some("2 / 5"), "completed checks, not the one under way");
        assert!(row.cancellable() && !row.cancelling);
        let one = feature_check_row(FeatureChecksProgress { serial: 9, done: 0, total: 1, cancelling: true });
        assert_eq!(one.steps, None, "one check: the stripe says it runs");
        assert!(one.cancelling && !one.cancellable());
    }

    /// Auto Constrain's row counts what it has judged, not the one it is on (#40053).
    #[test]
    fn auto_constrains_row_counts_what_it_has_judged() {
        use solidcraft_engine::doc::progress;
        let mut h = crate::scenario::Harness::new();
        let (job, _keep) = crate::deferred::Deferred::held("sketch.auto_constrain");
        progress::watch(job.progress.clone(), || progress::item(Some(("", 1, 17))));
        h.app.deferred = Some(job);
        let status: Vec<_> = current(&h.app).iter().map(Row::status).collect();
        assert_eq!(status, [Some("1 / 17".to_string())]);
    }

    /// An import's SMLib check of its parts, then the heal of the parts it fails, run beside the
    /// window after a large import has shown: each is a row of the operations panel with its
    /// progress and Cancel, and Cancel stops it without keeping what it found.
    #[test]
    fn an_imports_check_and_heal_are_operations_with_their_progress_and_cancel() {
        let dir = std::env::temp_dir().join(format!("solidcraft-import-check-operation-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("block.step");
        std::fs::copy(solidcraft_kernel::STEP_BLOCK_EDGE_OFF_ITS_FACE_PATH, &path).unwrap();
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        app.insert_path_with(&path.to_string_lossy(), &Default::default(), false).unwrap();
        let id =
            app.session.doc.features.iter().find(|f| matches!(f.kind, solidcraft_engine::doc::FeatureKind::Import { .. })).expect("the import").id;
        // Hold a check running: this file is small, so its check otherwise ends at once.
        let end = app.session.model.running_import_check_for_tests(id);
        let row = current(&app).into_iter().find(|r| r.key.starts_with(&format!("import-check:{id}:"))).expect("the check is an operation");
        let key = row.key.clone();
        assert_eq!(row.label, tr!("operations.import_check"));
        assert!(row.cancellable() && row.fraction().is_none(), "one part at a time: the bar's stripe says it runs");
        // Cancel stops it: the row says so, its X is done, and nothing it found is kept.
        control(&mut app, &json!({"cancel": key.clone()})).unwrap();
        let row = current(&app).into_iter().find(|r| r.key == key).expect("still running");
        assert!(row.cancelling && !row.cancellable(), "cancelling: {row:?}");
        let finished = control(&mut app, &json!({})).unwrap()["finished"].clone();
        assert!(finished.as_array().unwrap().iter().any(|f| f["key"] == key && f["outcome"] == "cancelled"), "{finished}");
        // It ends: no row, and the import stays as read.
        end(Vec::new());
        assert!(current(&app).iter().all(|r| !r.key.starts_with("import-check:")), "gone");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A running batch of feature checks is an operation the window cancels; settling marks the
    /// features stale and takes the row away.
    #[test]
    fn a_running_feature_check_is_cancelled_from_the_panel() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let end = h.app.session.model.running_feature_checks_for_tests(std::time::Duration::from_secs(2));
        let progress = h.app.session.model.running_feature_checks().expect("the check is an operation");
        let key = format!("feature-check:{}", progress.serial);
        let row = current(&h.app).into_iter().find(|r| r.key == key).expect("the check's row");
        assert_eq!(row.label, tr!("operations.feature_check"));
        assert!(row.cancellable() && row.fraction().is_none());
        control(&mut h.app, &json!({"cancel": key.clone()})).unwrap();
        assert!(h.app.session.model.running_feature_checks().expect("still running").cancelling);
        h.app.session.settle_feature_checks(true);
        assert!(!h.app.session.model.checking_features());
        assert!(h.app.session.model.is_stale(), "the feature is checked again");
        assert!(current(&h.app).iter().all(|r| r.key != key), "the row goes");
        drop(end);
    }

    /// The two stages are two rows: the check with its parts, the heal with its own (one item at a
    /// time is the stripe), each named by the run's number so a later check of the same import is
    /// a new operation.
    #[test]
    fn an_imports_check_and_heal_rows_name_their_stage() {
        use solidcraft_engine::kernel::{ImportCheckProgress, ImportCheckStage};
        let checking = import_check_row(7, 3, ImportCheckProgress { stage: ImportCheckStage::Checking, done: 3, total: 100, cancelled: false });
        assert_eq!((checking.key.as_str(), checking.label.as_str()), ("import-check:7:3", tr!("operations.import_check")));
        assert_eq!(checking.steps, Some((3, 100)));
        assert!(!checking.cancelling && checking.cancellable());
        let healing = import_check_row(7, 3, ImportCheckProgress { stage: ImportCheckStage::Healing, done: 0, total: 1, cancelled: true });
        assert_eq!((healing.key.as_str(), healing.label.as_str()), ("import-heal:7:3", tr!("operations.import_heal")));
        assert_eq!(healing.steps, None, "one item: the stripe says it runs");
        assert!(healing.cancelling && !healing.cancellable());
    }

    /// A window with the stand-up note over the rows of two operations that just ended (as after opening a file, one
    /// row alone fits beside the navigation bar), and where the note's "Don't ask again" is. The rows go [`FADE_MS`] later.
    fn note_over_rows() -> (crate::scenario::Harness, egui::Pos2) {
        let mut h = crate::scenario::Harness::new();
        h.frames(3);
        h.app.stand_up = Some(vec!["Part".into()]);
        h.app.stand_up_note = true;
        h.frames(3);
        let low = crate::scenario::handle_at("stand_up:never").expect("the note");
        let now = frame_ms(&h.ctx);
        h.app.operations.update(vec![row("open", None), row("mesh", None)], now);
        h.frames(2);
        let at = crate::scenario::handle_at("stand_up:never").expect("the note");
        assert!(at.y < low.y - ROW / 2.0, "the rows lift the note: {low:?}, {at:?}");
        (h, at)
    }

    fn until_the_rows_went(h: &mut crate::scenario::Harness) {
        for _ in 0..60 {
            if h.app.operations.is_empty() {
                break;
            }
            h.frame();
        }
        h.frames(2);
        assert!(h.app.operations.rect.is_none(), "the rows went");
    }

    /// The rows below a note go while the pointer is on the note's button (#36935): the button stays under the
    /// pointer, so the click is its. It used to drop into their place, and the click missed it.
    #[test]
    fn a_note_the_pointer_is_on_stays_when_the_rows_below_it_go() {
        let (mut h, at) = note_over_rows();
        h.call("ui.move", json!({"x": at.x, "y": at.y}));
        until_the_rows_went(&mut h);
        assert_eq!(crate::scenario::handle_at("stand_up:never"), Some(at));
        h.call("ui.click", json!({"x": at.x, "y": at.y}));
        h.frames(3);
        assert!(h.app.stand_up.is_none(), "clicked");
        assert!(!h.app.preferences.offer_stand_up);
    }

    /// A note the pointer is on gives up its place where a new message would have no room above it: in a corner just
    /// high enough for both, both are drawn. With more room the note stays.
    #[test]
    fn a_note_the_pointer_is_on_leaves_room_for_a_new_message() {
        use crate::ui_kit::{present::notices, toast::Place};
        let mut h = crate::scenario::Harness::new();
        h.frames(3);
        h.app.stand_up = Some(vec!["Part".into()]);
        h.app.stand_up_note = true;
        h.frames(3);
        let described = |h: &crate::scenario::Harness| h.app.ui_runtime.placement(&h.app, "notices", None).expect("the notices");
        let note = described(&h);
        h.app.status = Some(("The file could not be saved".into(), h.app.status_now_ms(), true));
        h.frames(1);
        let both = described(&h);
        let sink = h.app.ui_runtime.post();
        let ctx = h.ctx.clone();
        let draw = |module: &_, free: egui::Rect, pointer: egui::Pos2| {
            let mut rects = Vec::new();
            let raw = egui::RawInput { events: vec![egui::Event::PointerMoved(pointer)], ..Default::default() };
            let mut output = ctx.run_ui(raw, |ui| {
                let (shown, _) = notices::stack(ui, free, None, Place::Corner, module, &sink, None, |_| None);
                rects = shown.iter().map(|p| p.toast.rect).collect();
            });
            output.textures_delta.clear();
            rects
        };
        let away = egui::pos2(5.0, 5.0);
        let corner = |height: f32| egui::Rect::from_min_max(egui::pos2(100.0, 700.0 - height), egui::pos2(500.0, 700.0));
        let packed = draw(&both, corner(600.0), away);
        assert_eq!(packed.len(), 2);
        for (height, stays) in [(700.0 - packed[1].top() + 1.0, false), (700.0 - packed[1].top() + 1.0 + ROW, true)] {
            let free = corner(height);
            draw(&note, free, away);
            // Over a row, then the row is gone while a message comes.
            let over = egui::Rect::from_min_max(free.min, free.max - egui::vec2(0.0, ROW));
            let held = draw(&note, over, away)[0];
            draw(&note, over, held.center());
            let now = draw(&both, free, held.center());
            assert_eq!(now.len(), 2, "both are drawn in {height}: {now:?}");
            assert!(now[1].bottom() <= now[0].top() && now[1].top() >= free.top(), "{now:?} in {free:?}");
            assert_eq!(now[0] == held, stays, "{height}: {held:?}, {now:?}");
        }
    }

    /// The note takes the rows' place once the pointer leaves it, and rows that come up under the pointer lift it: they
    /// never overlap.
    #[test]
    fn a_note_takes_the_rows_place_and_makes_room_for_new_ones() {
        let (mut h, at) = note_over_rows();
        h.call("ui.move", json!({"x": at.x, "y": at.y}));
        until_the_rows_went(&mut h);
        h.call("ui.move", json!({"x": 700.0, "y": 300.0}));
        let low = crate::scenario::handle_at("stand_up:never").unwrap();
        assert!(low.y > at.y + ROW / 2.0, "down in the rows' place: {at:?}, {low:?}");
        h.call("ui.move", json!({"x": low.x, "y": low.y}));
        let now = frame_ms(&h.ctx);
        h.app.operations.update(vec![row("save", None), row("check", None)], now);
        h.frames(2);
        let (panel, note) = (h.app.operations.rect.unwrap(), crate::scenario::rect_of("toast:stand_up").unwrap());
        assert!(note.bottom() <= panel.top(), "{note:?} over {panel:?}");
    }
}
