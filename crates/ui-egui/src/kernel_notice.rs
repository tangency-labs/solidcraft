//! What a person is told about a design and the geometry kernel it opened with (#42580): the old
//! kernel opened it because the new one can't build it, or the new one gave it another shape than
//! it was saved with. Each stays up until it is answered, with a report already filled in, and the
//! second offers to open the design with the old kernel.
//!
//! What opens a design calls [`say`]. Nothing does yet: the app has one kernel until the code that
//! connects the new one lands.
use std::collections::BTreeMap;

use crate::SolveApp;
use crate::ui_intent::{Arg, MessageId, Text};

/// A step that the new kernel can't build, or a body it gives another shape.
#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    /// The step or the body, as the timeline and the browser name it.
    pub name: String,
    /// The kernel's refusal, or what differs from the saved shape. For the report only.
    pub detail: String,
}

/// How a design opened.
#[derive(Clone, Debug)]
pub enum Opened {
    /// With the old kernel, by itself. `steps` are those the new one can't build; none where it
    /// could not read the design at all, which `why` then says.
    WithOldKernel { steps: Vec<Finding>, why: String },
    /// With the new kernel, `bodies` with another shape than they were saved with. `open_old` opens
    /// the design with the old kernel instead, and asks first where edits would be lost. It opens
    /// it as a new session: the message belongs to the session it was said of, and stays with it.
    OtherShape { bodies: Vec<Finding>, open_old: fn(&mut SolveApp) },
}

/// What is still to be answered, by the design it is about ([`solidcraft_engine::Session::uid`]).
#[derive(Default)]
pub struct State(BTreeMap<u64, Opened>);

/// Says how the design `uid` opened, while its tab is the one shown. Not of a design whose bodies
/// the app already says came out differently (`SolveApp::offers_rebuilt`): one message a design.
pub fn say(app: &mut SolveApp, uid: u64, opened: Opened) {
    // What was said of designs closed since goes with them.
    let closed: Vec<u64> = app.kernel_notices.0.keys().copied().filter(|uid| crate::documents::tab_for_uid(app, *uid).is_none()).collect();
    for uid in closed {
        app.kernel_notices.0.remove(&uid);
    }
    app.kernel_notices.0.insert(uid, opened);
}

/// What there is to say of the design shown now.
pub(crate) fn current(app: &SolveApp) -> Option<&Opened> {
    app.kernel_notices.0.get(&app.session.uid)
}

/// The report can open: the organization's policy hasn't turned problem reports off.
pub(crate) fn offers_report(app: &SolveApp) -> bool {
    app.policy.allows("problem_reports")
}

/// The message, naming the first step or body and how many more there are.
pub(crate) fn text(opened: &Opened) -> Text {
    let (found, [none, one, more]) = match opened {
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
        Opened::OtherShape { bodies, .. } => ("Opened with a different shape than it was saved with", lines(bodies)),
    }
}

/// Answers the message with the button `key`. It stays up while the report it asked for can't
/// open, as another one is being written.
pub(crate) fn respond(app: &mut SolveApp, key: &str) {
    let Some(opened) = current(app).cloned() else { return };
    let done = match (key, &opened) {
        ("report", _) => {
            let (label, error) = report(&opened);
            app.notice_frame.ctx.clone().is_some_and(|ctx| crate::issue_report::begin_opened(app, &ctx, label, &error))
        }
        ("open_old", Opened::OtherShape { open_old, .. }) => {
            open_old(app);
            false
        }
        ("dismiss", _) => true,
        _ => false,
    };
    if done {
        app.kernel_notices.0.remove(&app.session.uid);
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]
    use super::*;
    use crate::scenario::{Harness, rect_of};
    use serde_json::json;

    const REPORT: &str = "Create Issue…";
    const OPEN_OLD: &str = "Open With Old Kernel";

    fn finding(name: &str, detail: &str) -> Finding {
        Finding { name: name.into(), detail: detail.into() }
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
        say(&mut h.app, uid, opened);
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
        assert!(said(&other_shape(vec![one.clone()])).starts_with("Fillet2 came out with a different shape"));
        assert!(said(&other_shape(vec![one, two])).starts_with("Fillet2 and 1 more came out with"));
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
        say(&mut h.app, uid, other_shape(vec![finding("Bracket", "smaller")]));
        assert!(h.app.kernel_notices.0.keys().eq([&uid]));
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
    fn only_a_changed_shape_offers_the_old_kernel() {
        let h = harness(old_kernel(vec![finding("Fillet2", "refused")]));
        assert!(h.widget(REPORT).is_some() && h.widget(OPEN_OLD).is_none(), "it is open with it already");
        drop(h);
        let mut h = harness(other_shape(vec![finding("Bracket", "1000 mm³ saved, 990 mm³ now")]));
        let uid = h.app.session.uid;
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
