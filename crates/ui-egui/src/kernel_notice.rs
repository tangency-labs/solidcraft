//! What a person is told about a design and the geometry kernel it opened with (#42580): the old
//! kernel opened it because the new one can't build it or took too long, or the new one gave it
//! another shape than it was saved with. Each stays up until it is answered, with a report already
//! filled in, and the last offers to open the design with the old kernel. The steps and bodies it
//! names keep a warning mark after it is answered ([`step_warning`], [`body_warning`]). The marks are
//! the window's own: no result of the design changes, so nothing else counts them as warnings.
//!
//! Only a design saved with the old kernel is ever spoken of ([`SavedWith`]): one the new kernel made is
//! never offered the old one, and a step that fails there shows as any failed step does.
//!
//! What opens a design calls [`say`]. Nothing does yet: the app has one kernel until the code that
//! connects the new one lands.
use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use solidcraft_engine::Session;
use solidcraft_engine::doc::{FeatureKind, ModelBody};

use crate::SolveApp;
use crate::ui_intent::{Arg, MessageId, Text};

/// A step that the new kernel can't build, or a body it gives another shape.
#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    /// The step, or the feature that holds the body as it was saved
    /// ([`solidcraft_engine::cmd::kept_body::KeptBody::base`], or the join that keeps it as one). Its
    /// mark goes by this, as names repeat and change.
    pub feature: u64,
    /// The step or the body, as the timeline and the browser name it.
    pub name: String,
    /// The kernel's refusal, or what differs from the saved shape. For the report and the mark's tooltip.
    pub detail: String,
}

/// The kernel a design was last saved with, as its file says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SavedWith {
    OldKernel,
    NewKernel,
}

/// How a design opened.
#[derive(Clone, Debug)]
pub enum Opened {
    /// With the old kernel, by itself. `steps` are those the new one can't build; none where it
    /// could not read the design at all, which `why` then says.
    WithOldKernel { steps: Vec<Finding>, why: String },
    /// With the old kernel, by itself, as the new one gave no answer in time. `why` says how long it
    /// was given and which step it was at, for the report.
    TookTooLong { why: String },
    /// With the new kernel, `bodies` with another shape than they were saved with. `open_old` opens
    /// the design with the old kernel instead, and asks first where edits would be lost. It opens
    /// it as a new session: the message belongs to the session it was said of, and stays with it.
    OtherShape { bodies: Vec<Finding>, open_old: fn(&mut SolveApp) },
}

/// What is still to be answered, by the design it is about ([`solidcraft_engine::Session::uid`]).
#[derive(Default)]
pub struct State {
    said: BTreeMap<u64, Opened>,
    /// Whether the design of this session and revision has a rebuilt body to use, as last looked up.
    rebuilt: Cell<Option<(u64, u64, bool)>>,
    /// What each design's steps and bodies are marked with. It outlasts the message.
    marked: Mutex<BTreeMap<u64, Marked>>,
    /// Counts what [`Self::marked`] was changed by, for the lists that keep what they drew.
    revision: u64,
    standing: Mutex<Option<(StandingKey, Arc<Standing>)>>,
}

impl State {
    /// Goes up whenever a mark may have come or gone without the design changing.
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }
}

/// The findings of one design.
enum Marked {
    /// Each step with its definition as it was when it was said, and as each rename since left it:
    /// once it is edited, what the new kernel said of it no longer holds. Nor is it marked while it is
    /// suppressed or rolled back, as no step is.
    Steps(Vec<(Finding, Vec<FeatureKind>)>),
    Bodies(Vec<Finding>),
}

/// The design's session, revision and document, and [`State::revision`].
type StandingKey = (u64, u64, usize, u64);

/// The marks that still hold: why, by the feature's id.
#[derive(Default)]
struct Standing {
    steps: BTreeMap<u64, String>,
    /// By the feature that holds the body as it was saved.
    bodies: BTreeMap<u64, String>,
    /// By their names now: the bodies a join keeps as one, which other features made.
    joined: BTreeMap<String, String>,
}

/// Says how the design `uid` opened, while its tab is the one shown. A design that keeps its bodies
/// as they were saved needs it too: this takes the place of the app's own message about them
/// ([`replaces_status`]).
///
/// Says and marks nothing for a design saved with the new kernel, whatever `opened` is.
pub fn say(app: &mut SolveApp, uid: u64, saved_with: SavedWith, opened: Opened) {
    if saved_with == SavedWith::NewKernel {
        return;
    }
    // What was said of designs closed since goes with them.
    let known: Vec<u64> = marked_mut(app).keys().chain(app.kernel_notices.said.keys()).copied().collect();
    for uid in known {
        if crate::documents::tab_for_uid(app, uid).is_none() {
            app.kernel_notices.said.remove(&uid);
            marked_mut(app).remove(&uid);
        }
    }
    let marked = match &opened {
        Opened::WithOldKernel { steps, .. } => {
            let doc = crate::documents::render_owner(app, uid).map(|s| s.doc.clone());
            let kind = |f: &Finding| doc.as_ref()?.feature(f.feature).map(|step| step.kind.clone());
            Marked::Steps(steps.iter().filter_map(|f| Some((f.clone(), vec![kind(f)?]))).collect())
        }
        Opened::TookTooLong { .. } => Marked::Steps(Vec::new()),
        Opened::OtherShape { bodies, .. } => Marked::Bodies(bodies.clone()),
    };
    marked_mut(app).insert(uid, marked);
    app.kernel_notices.said.insert(uid, opened);
    app.kernel_notices.revision += 1;
}

/// The new kernel builds step `feature` of the design `uid` after all: its mark goes.
pub fn builds(app: &mut SolveApp, uid: u64, feature: u64) {
    if let Some(Marked::Steps(steps)) = marked_mut(app).get_mut(&uid) {
        steps.retain(|(finding, _)| finding.feature != feature);
    }
    app.kernel_notices.revision += 1;
}

fn marked_mut(app: &SolveApp) -> MutexGuard<'_, BTreeMap<u64, Marked>> {
    app.kernel_notices.marked.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Adds to `known`, a step's definitions, what each rename since made of it: a body's or a
/// parameter's new name is written into the steps that use it, which is no edit of them.
fn follow_renames(session: &Session, feature: u64, known: &mut Vec<FeatureKind>) {
    let renames = ["body.rename", "component.rename", "parameters.rename", "parameters.group.rename"];
    let labels: Vec<&str> = renames.iter().filter_map(|id| Some(solidcraft_engine_app::find_command(id)?.label)).collect();
    let after = session.undo.iter().skip(1).map(|step| &step.doc).chain([&session.doc]);
    for (step, after) in session.undo.iter().zip(after) {
        if !labels.contains(&step.label.as_str()) {
            continue;
        }
        if let (Some(was), Some(now)) = (step.doc.feature(feature), after.feature(feature))
            && known.contains(&was.kind)
            && !known.contains(&now.kind)
        {
            known.push(now.kind.clone());
        }
    }
}

/// The marks of the design shown now that still hold, worked out once for each change of it.
fn standing(app: &SolveApp) -> Option<Arc<Standing>> {
    let session = &app.session;
    let mut all = marked_mut(app);
    let marked = all.get_mut(&session.uid)?;
    let key = (session.uid, session.revision, Arc::as_ptr(&session.doc) as usize, app.kernel_notices.revision);
    let mut kept = app.kernel_notices.standing.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((was, standing)) = kept.as_ref()
        && *was == key
    {
        return Some(standing.clone());
    }
    let mut standing = Standing::default();
    match marked {
        Marked::Steps(steps) => {
            let built = session.doc.marker.unwrap_or(session.doc.features.len());
            for (finding, known) in steps {
                let Some(at) = session.doc.feature_index(finding.feature) else { continue };
                let Some(step) = session.doc.features.get(at) else { continue };
                if !known.contains(&step.kind) {
                    follow_renames(session, finding.feature, known);
                }
                if at < built && !step.suppressed && known.contains(&step.kind) {
                    standing.steps.insert(finding.feature, finding.detail.clone());
                }
            }
        }
        Marked::Bodies(bodies) => {
            let saved = session.kept_as_saved();
            for finding in bodies {
                if saved.iter().any(|k| k.base == finding.feature) {
                    standing.bodies.insert(finding.feature, finding.detail.clone());
                }
                for body in session.one_body_as_saved(finding.feature) {
                    standing.joined.insert(body, finding.detail.clone());
                }
            }
        }
    }
    let standing = Arc::new(standing);
    *kept = Some((key, standing.clone()));
    Some(standing)
}

fn marked_line(id: &str, reason: &str) -> String {
    solidcraft_ui_text::format(id, &[("reason", &crate::i18n::tr_diagnostic(reason))])
}

/// The new kernel can't build step `id`, which the design shown now has from the old one.
pub(crate) fn marks_step(app: &SolveApp, id: u64) -> bool {
    standing(app).is_some_and(|marks| marks.steps.contains_key(&id))
}

/// What the warning mark of step `id` says of it: why the new kernel can't build it.
pub(crate) fn step_warning(app: &SolveApp, id: u64) -> Option<String> {
    standing(app)?.steps.get(&id).map(|why| marked_line("kernel_notice.step_mark", why))
}

/// What the warning mark of `body` says of it: how the new kernel's shape differs from the saved one it shows.
pub(crate) fn body_warning(app: &SolveApp, body: &ModelBody) -> Option<String> {
    let marks = standing(app)?;
    marks.bodies.get(&body.feature).or_else(|| marks.joined.get(&body.name)).map(|why| marked_line("kernel_notice.body_mark", why))
}

/// Adds [`step_warning`] to the step's tooltip, after a warning it has of its own.
pub(crate) fn add_step_warning(app: &SolveApp, id: u64, mut tip: crate::ui_kit::StatusTip) -> crate::ui_kit::StatusTip {
    if let Some(why) = step_warning(app, id) {
        let line = solidcraft_ui_text::format("timeline.feature_warning", &[("message", &why)]);
        tip.warning = Some(tip.warning.map_or(line.clone(), |own| format!("{own}\n{line}")));
    }
    tip
}

/// The first marked step in the history, which a click on the message's text goes to.
pub(crate) fn first_step(app: &SolveApp) -> Option<u64> {
    let marks = standing(app)?;
    app.session.doc.features.iter().map(|f| f.id).find(|id| marks.steps.contains_key(id))
}

/// What there is to say of the design shown now.
pub(crate) fn current(app: &SolveApp) -> Option<&Opened> {
    app.kernel_notices.said.get(&app.session.uid)
}

/// The message offers Use Rebuilt Body: the design came out with another shape, and shows a body as
/// it was saved.
pub(crate) fn offers_rebuilt(app: &SolveApp) -> bool {
    if !matches!(current(app), Some(Opened::OtherShape { .. })) {
        return false;
    }
    let (uid, revision) = (app.session.uid, app.session.revision);
    match app.kernel_notices.rebuilt.get() {
        Some((u, r, offered)) if (u, r) == (uid, revision) => offered,
        _ => {
            let offered = !app.session.rebuilt_to_use().is_empty();
            app.kernel_notices.rebuilt.set(Some((uid, revision, offered)));
            offered
        }
    }
}

/// The status message is the app's own about the same thing, that a body came out differently and is
/// kept as it was saved: it isn't shown while this one is. One about an edit such a body ignored,
/// which names its bodies, says something else and is.
pub(crate) fn replaces_status(app: &SolveApp) -> bool {
    app.offers_rebuilt() && app.status_rebuilt_bodies.is_empty() && offers_rebuilt(app)
}

/// The report can open: the organization's policy hasn't turned problem reports off.
pub(crate) fn offers_report(app: &SolveApp) -> bool {
    app.policy.allows("problem_reports")
}

/// The message, naming the first step or body and how many more there are.
pub(crate) fn text(opened: &Opened) -> Text {
    let (found, [none, one, more]) = match opened {
        Opened::TookTooLong { .. } => return Text::Msg { id: MessageId("kernel_notice.old_slow".into()), args: Default::default() },
        Opened::WithOldKernel { steps, .. } => (steps, ["kernel_notice.old_unread", "kernel_notice.old_step", "kernel_notice.old_steps"]),
        Opened::OtherShape { bodies, .. } => {
            (bodies, ["kernel_notice.other_shape", "kernel_notice.other_shape_body", "kernel_notice.other_shape_bodies"])
        }
    };
    let id = match found.as_slice() {
        [] => none,
        [_] => one,
        _ => more,
    };
    let mut args: BTreeMap<_, _> = Default::default();
    if let Some(first) = found.first() {
        args.insert("name".into(), Arg::Text(first.name.clone()));
        if found.len() > 1 {
            args.insert("count".into(), Arg::Text((found.len() - 1).to_string()));
        }
    }
    Text::Msg { id: MessageId(id.into()), args }
}

/// The report's subject and what it says failed, one line for each step or body. In English, as
/// the rest of a report's details are.
fn report(opened: &Opened) -> (&'static str, String) {
    let lines = |found: &[Finding]| found.iter().map(|f| format!("{}: {}", f.name, f.detail)).collect::<Vec<_>>().join("\n");
    match opened {
        Opened::WithOldKernel { steps, why } if steps.is_empty() => ("Opened with the old geometry kernel", why.clone()),
        Opened::WithOldKernel { steps, .. } => ("Opened with the old geometry kernel", lines(steps)),
        Opened::TookTooLong { why } => ("Opened with the old geometry kernel", why.clone()),
        Opened::OtherShape { bodies, .. } => ("Opened with a different shape than it was saved with", lines(bodies)),
    }
}

/// Answers the message with the button `key`. It stays up while the report it asked for can't
/// open, as another one is being written. Whether the design was changed.
pub(crate) fn respond(app: &mut SolveApp, key: &str) -> bool {
    let Some(opened) = current(app).cloned() else { return false };
    let mut changed = false;
    let done = match (key, &opened) {
        ("report", _) => {
            let (label, error) = report(&opened);
            app.notice_frame.ctx.clone().is_some_and(|ctx| crate::issue_report::begin_opened(app, &ctx, label, &error))
        }
        ("open_old", Opened::OtherShape { open_old, .. }) => {
            open_old(app);
            false
        }
        ("use_rebuilt", _) => {
            let offered = offers_rebuilt(app);
            // The app's own message would come up while this one's work still runs, with the same
            // button. Before the command, so that what it reports stays.
            if replaces_status(app) {
                app.status = None;
                app.status_use_rebuilt = false;
            }
            changed = offered && app.run_heavy("timeline.use_rebuilt", serde_json::json!({})).is_ok();
            changed
        }
        ("show", _) => {
            if let Some(step) = first_step(app) {
                let item = crate::ui_kit::Item::action("ui.findTimeline", "", "").with(serde_json::json!({ "feature": step }));
                crate::context_menu::run_item(app, &item, egui::Pos2::ZERO);
            }
            false
        }
        ("dismiss", _) => {
            // Closed with it, or it would come up now.
            if replaces_status(app) {
                app.status = None;
                app.status_use_rebuilt = false;
            }
            true
        }
        _ => false,
    };
    if done {
        app.kernel_notices.said.remove(&app.session.uid);
    }
    changed
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]
    use super::*;
    use crate::scenario::{Harness, rect_of};
    use serde_json::json;

    const REPORT: &str = "Create Issue…";
    const OPEN_OLD: &str = "Open With Old Kernel";
    const USE_REBUILT: &str = "Use Rebuilt Body";

    fn finding(name: &str, detail: &str) -> Finding {
        Finding { feature: 0, name: name.into(), detail: detail.into() }
    }

    fn old_kernel(steps: Vec<Finding>) -> Opened {
        Opened::WithOldKernel { steps, why: "the file's bodies don't read".into() }
    }

    /// Stands in for the code that will open the design with the old kernel.
    fn opens_old(app: &mut SolveApp) {
        app.session.uid += 1000;
    }

    fn other_shape(bodies: Vec<Finding>) -> Opened {
        Opened::OtherShape { bodies, open_old: opens_old }
    }

    fn harness(opened: Opened) -> Harness {
        crate::i18n::install();
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let uid = h.app.session.uid;
        say(&mut h.app, uid, SavedWith::OldKernel, opened);
        h.frames(3);
        h
    }

    fn click(h: &mut Harness, button: &str) {
        let at = h.widget(button).unwrap_or_else(|| panic!("no button {button}"));
        h.step(&json!({"click": at})).unwrap();
        h.frames(2);
    }

    #[test]
    fn the_message_names_the_first_step_or_body_and_counts_the_rest() {
        crate::i18n::install();
        let _language = solidcraft_ui_text::scope("en");
        let said = |opened: &Opened| {
            let Text::Msg { id, args } = text(opened) else { panic!("a message of the catalogue") };
            let arg = |key: &str| match args.get(key) {
                Some(Arg::Text(s)) => s.clone(),
                _ => String::new(),
            };
            solidcraft_ui_text::tr_by_id(&id.0).replace("{name}", &arg("name")).replace("{count}", &arg("count"))
        };
        let [one, two, three] = ["Fillet2", "Shell1", "Hole3"].map(|n| finding(n, "refused"));
        assert!(said(&old_kernel(vec![])).ends_with("the new one can't read it."));
        assert!(said(&old_kernel(vec![one.clone()])).ends_with("can't build Fillet2."));
        assert!(said(&old_kernel(vec![one.clone(), two.clone(), three])).ends_with("can't build Fillet2 and 2 more."));
        assert_eq!(said(&Opened::TookTooLong { why: "20 s".into() }).split(", ").nth(1), Some("because the new one took too long."));
        assert!(said(&other_shape(vec![])).ends_with("a different shape than it was saved with."));
        assert!(said(&other_shape(vec![one.clone()])).ends_with("gives Fillet2 a different shape than it was saved with."));
        assert!(said(&other_shape(vec![one, two])).ends_with("gives Fillet2 and 1 more a different shape than they were saved with."));
    }

    #[test]
    fn the_message_stays_up_until_it_is_closed_and_only_for_its_own_design() {
        let mut h = harness(old_kernel(vec![finding("Fillet2", "refused")]));
        h.frames(3600);
        assert!(rect_of("toast:kernel").is_some(), "it never goes by itself");
        let uid = h.app.session.uid;
        h.app.session.uid += 1;
        h.frames(3);
        assert!(rect_of("toast:kernel").is_none(), "another design's tab says nothing");
        h.app.session.uid = uid;
        h.frames(3);
        h.step(&json!({"click": {"handle": "toast:kernel:close"}})).unwrap();
        h.frames(2);
        assert!(rect_of("toast:kernel").is_none() && current(&h.app).is_none(), "closed");
    }

    #[test]
    fn a_message_of_a_closed_design_goes_when_the_next_is_said() {
        let mut h = harness(old_kernel(vec![finding("Fillet2", "refused")]));
        // Another session in its place: the first design is closed.
        h.app.session.uid += 1;
        let uid = h.app.session.uid;
        say(&mut h.app, uid, SavedWith::OldKernel, other_shape(vec![finding("Bracket", "smaller")]));
        assert!(h.app.kernel_notices.said.keys().eq([&uid]));
    }

    #[test]
    fn create_issue_opens_a_report_with_each_step_and_its_error() {
        let steps = vec![finding("Fillet2", "no round fits here"), finding("Shell1", "a wall closes up")];
        let mut h = harness(old_kernel(steps));
        click(&mut h, REPORT);
        h.frames(3);
        let draft = h.app.issue_report.draft.as_ref().unwrap();
        assert_eq!(draft.title, "Opened with the old geometry kernel");
        for part in ["Fillet2: no round fits here", "Shell1: a wall closes up", crate::help::VERSION] {
            assert!(draft.body.contains(part), "{part} in {}", draft.body);
        }
        assert!(current(&h.app).is_none(), "answered");
    }

    #[test]
    fn the_message_waits_while_another_report_is_being_written() {
        let mut h = harness(old_kernel(vec![finding("Fillet2", "refused")]));
        h.app.issue_report.draft = Some(crate::issue_report::draft_for(&h.app, None, None));
        respond(&mut h.app, "report");
        assert!(current(&h.app).is_some(), "still to be answered");
        assert_eq!(h.app.issue_report.draft.as_ref().unwrap().title, "", "the open report is kept");
    }

    #[test]
    fn a_kernel_that_took_too_long_is_said_without_a_step() {
        let mut h = harness(Opened::TookTooLong { why: "no answer in 20 s, at Loft1".into() });
        assert!(h.widget(OPEN_OLD).is_none(), "it is open with it already");
        click(&mut h, REPORT);
        h.frames(3);
        assert!(h.app.issue_report.draft.as_ref().unwrap().body.contains("no answer in 20 s, at Loft1"));
    }

    /// A plate saved by 0.67.0 that this version rebuilds differently: the app keeps the saved body
    /// and says so. This message takes that one's place, with its button.
    fn kept_plate() -> Harness {
        crate::i18n::install();
        let mut h = Harness::new();
        let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/../engine/src/tests/fixtures/plate-chamfered-bore-0.67.0.sc");
        let reply = h.app.run("doc.open", json!({"path": fixture})).unwrap();
        h.app.home.open = false;
        h.app.set_status(reply["warnings"].to_string(), false);
        crate::timeline::offer_rebuilt(&mut h.app, &reply);
        h.frames(3);
        assert!(h.app.offers_rebuilt() && rect_of("toast:kernel").is_none() && h.widget(USE_REBUILT).is_some(), "the app's own");
        h
    }

    fn feed(h: &mut Harness) -> String {
        let modules = h.call("ui.describe", json!({}))["result"]["modules"].clone();
        modules.as_array().unwrap().iter().find(|m| m["role"] == "notices").unwrap()["root"].to_string()
    }

    #[test]
    fn a_body_kept_as_saved_has_one_message_with_use_rebuilt_body_on_it() {
        let mut h = kept_plate();
        let uid = h.app.session.uid;
        say(&mut h.app, uid, SavedWith::OldKernel, other_shape(vec![finding("Body1", "smaller")]));
        h.frames(3);
        let shown = feed(&mut h);
        assert!(shown.contains("notices/kernel:") && !shown.contains("notices/status:"), "{shown}");
        for button in [OPEN_OLD, USE_REBUILT, REPORT] {
            assert!(h.widget(button).is_some(), "{button}");
        }
        // The app's own goes after its time; the button stays with this one.
        h.app.status = None;
        h.frames(3);
        click(&mut h, USE_REBUILT);
        for _ in 0..2000 {
            if h.app.session.kept_as_saved().is_empty() {
                break;
            }
            h.frame();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(h.app.session.kept_as_saved().is_empty() && current(&h.app).is_none(), "the rebuilt body, and answered");
    }

    #[test]
    fn use_rebuilt_body_leaves_no_second_message_up_while_it_computes() {
        let mut h = kept_plate();
        let uid = h.app.session.uid;
        say(&mut h.app, uid, SavedWith::OldKernel, other_shape(vec![finding("Body1", "smaller")]));
        h.frames(3);
        assert!(h.app.status.is_some(), "the app's own is still there, behind this one");
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        let (gate, held) = std::sync::mpsc::channel();
        h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(held)));
        click(&mut h, USE_REBUILT);
        assert!(!h.app.session.kept_as_saved().is_empty(), "still computing");
        let shown = feed(&mut h);
        assert!(!shown.contains("notices/kernel:") && !shown.contains("notices/status:"), "{shown}");
        h.app.apply_gate = None;
        gate.send(()).unwrap();
        for _ in 0..2000 {
            if h.app.session.kept_as_saved().is_empty() {
                break;
            }
            h.frame();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(h.app.session.kept_as_saved().is_empty(), "the rebuilt body");
    }

    #[test]
    fn a_body_kept_as_saved_is_marked_in_the_browser_until_the_rebuilt_one_is_used() {
        let mut h = kept_plate();
        let (uid, base) = (h.app.session.uid, h.app.session.kept_as_saved()[0].base);
        let warning = |h: &Harness| {
            let state = h.app.session.model.state();
            crate::browser_defects::body_row_tip(&h.app, state.body("Body1").unwrap()).and_then(|tip| tip.warning)
        };
        let before = warning(&h);
        let differs = Finding { feature: base, name: "Body1".into(), detail: "100 mm³ saved, 90 mm³ now".into() };
        say(&mut h.app, uid, SavedWith::OldKernel, other_shape(vec![differs]));
        respond(&mut h.app, "dismiss");
        h.frames(3);
        let marked = warning(&h).unwrap();
        assert!(marked.ends_with("different shape than it was saved with: 100 mm³ saved, 90 mm³ now"), "{marked}");
        h.app.run("timeline.use_rebuilt", json!({})).unwrap();
        assert_eq!(warning(&h), before, "the rebuilt body has none");
    }

    /// Nothing of the old kernel is said of a design the new one saved: no message, no mark, no button.
    #[test]
    fn a_design_saved_with_the_new_kernel_is_never_spoken_of() {
        crate::i18n::install();
        for saved_with in [SavedWith::NewKernel, SavedWith::OldKernel] {
            let spoken_of = saved_with == SavedWith::OldKernel;
            let mut h = Harness::new();
            h.app.home.open = false;
            h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Body1"})).unwrap();
            let (uid, step) = (h.app.session.uid, h.app.session.doc.features[0].id);
            let found = Finding { feature: step, name: "Box1".into(), detail: "no such edge".into() };
            let marks = h.app.kernel_notices.revision();
            for opened in [
                Opened::WithOldKernel { steps: vec![found.clone()], why: String::new() },
                Opened::TookTooLong { why: "no answer in 60 s".into() },
                other_shape(vec![found.clone()]),
            ] {
                let marked = matches!(opened, Opened::WithOldKernel { .. });
                say(&mut h.app, uid, saved_with, opened);
                assert_eq!(current(&h.app).is_some(), spoken_of);
                assert_eq!(step_warning(&h.app, step).is_some(), spoken_of && marked);
                respond(&mut h.app, "dismiss");
                assert!(current(&h.app).is_none());
            }
            assert_eq!(h.app.kernel_notices.revision() != marks, spoken_of);
        }
    }

    /// #37253's wheel, whose hub and rim 0.69.0 saved as one body: the pattern that joined them keeps
    /// it one, and the body is an earlier feature's.
    #[test]
    fn a_body_a_join_keeps_as_one_is_marked_in_the_browser() {
        crate::i18n::install();
        let mut h = Harness::new();
        let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/../engine/src/tests/fixtures/spoked-wheel-19-0.69.0.sc");
        h.app.run("doc.open", json!({"path": fixture})).unwrap();
        h.app.home.open = false;
        let join = h.app.session.doc.features.iter().find(|f| f.name == "Pat").unwrap().id;
        let kept = h.app.session.one_body_as_saved(join);
        let [name] = kept.as_slice() else { panic!("{kept:?}") };
        let made_by = h.app.session.model.state().body(name).unwrap().feature;
        assert_ne!(made_by, join, "another feature's body");
        let marks = |h: &Harness| {
            let state = h.app.session.model.state();
            state.bodies.iter().filter(|b| body_warning(&h.app, b).is_some()).count()
        };
        assert_eq!(marks(&h), 0);
        let uid = h.app.session.uid;
        let found = Finding { feature: join, name: name.clone(), detail: "one body saved, two now".into() };
        say(&mut h.app, uid, SavedWith::OldKernel, other_shape(vec![found]));
        assert_eq!(marks(&h), 1);
        h.app.run("timeline.use_rebuilt", json!({})).unwrap();
        assert_eq!(marks(&h), 0, "two bodies now");
    }

    #[test]
    fn a_click_on_the_message_goes_to_the_first_step_that_failed() {
        let mut h = harness(old_kernel(vec![]));
        h.app.run("solid.box", json!({"corner": [20, 0, 0], "length": 10, "width": 10, "height": 10})).unwrap();
        let ids: Vec<u64> = h.app.session.doc.features.iter().map(|f| f.id).collect();
        let [first, second] = ids.as_slice() else { panic!("{ids:?}") };
        let uid = h.app.session.uid;
        // Said in another order than the history's.
        let steps = [second, first].map(|id| Finding { feature: *id, name: "Box".into(), detail: "refused".into() });
        assert_eq!(first_step(&h.app), None);
        say(&mut h.app, uid, SavedWith::OldKernel, old_kernel(steps.to_vec()));
        h.frames(3);
        assert!(feed(&mut h).contains("/show\""), "the message offers it");
        h.app.run("select.set", json!({"items": []})).unwrap();
        let text = rect_of("toast:kernel").unwrap().min + egui::vec2(40.0, 14.0);
        h.step(&json!({"click": [text.x, text.y]})).unwrap();
        h.frames(3);
        assert_eq!(h.app.session.selection, [solidcraft_engine::Sel::Feature { id: *first }]);
        assert!(current(&h.app).is_some(), "and stays up");
    }

    #[test]
    fn closing_the_message_closes_the_one_it_replaced() {
        let mut h = kept_plate();
        let uid = h.app.session.uid;
        say(&mut h.app, uid, SavedWith::OldKernel, other_shape(vec![finding("Body1", "smaller")]));
        h.frames(3);
        respond(&mut h.app, "dismiss");
        h.frames(3);
        assert!(current(&h.app).is_none() && h.app.status.is_none());
    }

    #[test]
    fn an_edit_a_kept_body_ignores_is_still_said_beside_the_message() {
        let mut h = kept_plate();
        let uid = h.app.session.uid;
        say(&mut h.app, uid, SavedWith::OldKernel, other_shape(vec![finding("Body1", "smaller")]));
        h.app.run("parameters.change", json!({"name": "d1", "expression": "60 mm"})).unwrap();
        h.frames(3);
        let shown = feed(&mut h);
        assert!(shown.contains("notices/kernel:") && shown.contains("Body1 did not change"), "{shown}");
    }

    #[test]
    fn only_a_changed_shape_offers_the_old_kernel() {
        let h = harness(old_kernel(vec![finding("Fillet2", "refused")]));
        assert!(h.widget(REPORT).is_some() && h.widget(OPEN_OLD).is_none(), "it is open with it already");
        drop(h);
        let mut h = harness(other_shape(vec![finding("Bracket", "1000 mm³ saved, 990 mm³ now")]));
        let uid = h.app.session.uid;
        assert!(h.widget(USE_REBUILT).is_none(), "no body is kept as it was saved");
        click(&mut h, OPEN_OLD);
        assert_eq!(h.app.session.uid, uid + 1000, "opened with the old kernel");
        assert!(rect_of("toast:kernel").is_none());
    }

    #[test]
    fn a_policy_that_turns_reports_off_leaves_the_message_without_the_report() {
        let mut h = harness(old_kernel(vec![finding("Fillet2", "refused")]));
        h.app.policy = crate::policy::Policy::from_json(r#"{"AllowProblemReports": 0}"#);
        h.frames(2);
        assert!(rect_of("toast:kernel").is_some());
        assert!(h.widget(REPORT).is_none(), "no Create Issue…");
    }
}
