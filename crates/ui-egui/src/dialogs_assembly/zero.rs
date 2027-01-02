//! Set Zero Here: the position a joint stands at gets another number (`joint.set_zero`), from the
//! joint's menu, Edit Joint and Drive Joints. The window says before OK which features will
//! rebuild with the new number, or why this value can't have another zero.

use serde_json::{Value, json};
use solidcraft_engine::doc::joints::Joint;

use super::{Asm, capital, drive_stop, num};
use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::dialogs::{Dialog, Kind};
use crate::tool_form::{Control, Field};

/// Features named in the window at most; the rest are counted.
const NAMED: usize = 8;

/// The Set Zero Here window.
#[derive(Clone, Debug)]
pub struct ZeroForm {
    /// The joint, by id.
    joint: u64,
    /// Which of its values.
    index: usize,
    /// The number this position gets, as typed.
    pub(crate) to: String,
    /// Opened from Drive Joints: the values it showed. OK drives the joint there first, in the
    /// same undo step, so "here" is where the window showed the part.
    drive: Option<Vec<String>>,
    focus: bool,
}

fn joint(app: &SolveApp, id: u64) -> Option<&Joint> {
    app.session.doc.assembly.joints.iter().find(|j| j.id == id)
}

/// Whether joint `id` offers Set Zero Here: it has a value of its own. One that can't have another
/// zero still opens the window, which says why and what to do instead.
pub(crate) fn offered(app: &SolveApp, id: u64) -> bool {
    joint(app, id).is_some_and(|j| j.constraint.is_none() && !j.kind.is_relation() && !j.kind.dofs().is_empty())
}

/// The window on value `index` of joint `id`, at the values `drive` when it comes from Drive Joints.
pub fn set_zero(app: &SolveApp, id: u64, index: usize, drive: Option<Vec<String>>) -> Option<Dialog> {
    let j = joint(app, id)?;
    j.kind.dofs().get(index)?;
    let form = ZeroForm { joint: id, index, to: nothing(app, j, index), drive, focus: true };
    Some(Dialog::new(Kind::Assembly(Asm::Zero(Box::new(form))), vec![]))
}

/// Set Zero Here asked for from another window: the joint, the value, and the values to drive it to.
pub(super) type Asked = (u64, usize, Option<Vec<String>>);

/// The button that opens the window from Edit Joint and Drive Joints.
pub(super) fn button<'a>(id: &'a str, target: &'a str, clicked: &'a mut bool) -> Field<'a> {
    Field::action(id, tr!("ui.set_zero_here"), true, clicked).target(target).with_help(tr!("joint.zero_hint_rebuilds"))
}

/// Zero as the value's field shows it.
fn nothing(app: &SolveApp, j: &Joint, index: usize) -> String {
    if j.kind.is_angle(index) { num(0.0, "deg") } else { crate::length_input::model(&app.session.doc, 0.0) }
}

impl ZeroForm {
    /// Whether the window shows the part somewhere else than the design has it.
    pub(super) fn previews(&self) -> bool {
        self.drive.is_some()
    }

    /// The typed numbers that are lengths, for the design's unit: the new one, and the drive's.
    pub(crate) fn length_fields(&mut self, doc: &solidcraft_engine::doc::Document) -> Vec<&mut String> {
        let Some(kind) = doc.assembly.joints.iter().find(|j| j.id == self.joint).map(|j| j.kind) else { return Vec::new() };
        let to = (!kind.is_angle(self.index)).then_some(&mut self.to);
        let driven = self.drive.iter_mut().flatten().enumerate().filter_map(|(i, v)| (!kind.is_angle(i)).then_some(v));
        to.into_iter().chain(driven).collect()
    }
}

/// The names of the features that will rebuild, the first [`NAMED`] and how many more.
fn rebuilds(app: &SolveApp, f: &ZeroForm) -> Option<String> {
    let all = solidcraft_engine::cmd::zero_rebuilds(&app.session, f.joint, f.index);
    if all.is_empty() {
        return None;
    }
    let names: Vec<&str> = all.iter().take(NAMED).map(|(_, name)| name.as_str()).collect();
    let names = names.join(", ");
    Some(match all.len().saturating_sub(NAMED) {
        0 => tr!("joint.zero_rebuilds", features = &names),
        more => tr!("joint.zero_rebuilds_more", features = &names, count = &more.to_string()),
    })
}

/// The window's rows. Reports Enter in the number.
pub(super) fn rows(app: &SolveApp, host: &mut impl ToolBody, f: &mut ZeroForm) -> bool {
    let Some(j) = joint(app, f.joint).cloned() else {
        host.show([Field::error_status("zero_problem", tr!("joint.zero_gone"))]);
        return false;
    };
    host.show([Field::value("zero_joint", solidcraft_ui_text::tr_label("Joint"), &j.name)]);
    let dofs = j.kind.dofs();
    if dofs.len() > 1 {
        let labels: Vec<String> = dofs.iter().map(|d| capital(d)).collect();
        let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        let was = f.index;
        host.show([Field::choice("zero_value", tr!("joint.zero_value"), &mut f.index, &refs)]);
        if f.index != was {
            // A number typed already stays, unless its unit may be one the other value can't have.
            let fits = f.to.trim().parse::<f64>().is_ok() || j.kind.is_angle(was) == j.kind.is_angle(f.index);
            if !fits || f.to == nothing(app, &j, was) {
                f.to = nothing(app, &j, f.index);
            }
        }
    }
    if let Some(why) = solidcraft_engine::cmd::zero_problem(&app.session, f.joint, f.index) {
        host.show([Field::error_status("zero_problem", &why)]);
        return false;
    }
    let key = format!("zero_to_{}_{}", j.id, f.index);
    let enter = host.show([Field::control(
        &key,
        Control::FocusedExpression { id: "sc_zero_value", label: tr!("joint.zero_to"), value: &mut f.to, select_all: &mut f.focus },
    )]);
    // A body of a feature that rebuilds, or built on one, can change its place.
    match rebuilds(app, f) {
        Some(line) => {
            host.show([Field::hint("zero_hint", tr!("joint.zero_hint_rebuilds"))]);
            host.show([Field::warning("zero_rebuilds", &line)]);
        }
        None => {
            host.show([Field::hint("zero_hint", tr!("joint.zero_hint"))]);
        }
    }
    // From Drive Joints: where the part stopped short of the values typed there.
    if f.drive.is_some()
        && let Some(why) = app.preview.stopped.as_ref().and_then(drive_stop)
    {
        host.show([Field::hint("drive_stopped", &why)]);
    }
    enter
}

/// OK's commands: the drive the window was opened at, then the zero. They are computed together:
/// a refused zero leaves the part undriven, and both are one undo step.
pub(super) fn commands(app: &SolveApp, f: &ZeroForm) -> Result<Vec<(String, Value)>, String> {
    if joint(app, f.joint).is_none() {
        return Err(tr!("joint.zero_gone").to_string());
    }
    if let Some(why) = solidcraft_engine::cmd::zero_problem(&app.session, f.joint, f.index) {
        return Err(why);
    }
    let to = match f.to.trim() {
        "" => json!(0),
        typed => json!(typed),
    };
    let drive = f.drive.as_ref().map(|values| ("joint.drive".to_string(), json!({"joint": f.joint, "values": values})));
    let zero = ("joint.set_zero".to_string(), json!({"joint": f.joint, "value": f.index, "to": to}));
    Ok(drive.into_iter().chain([zero]).collect())
}
