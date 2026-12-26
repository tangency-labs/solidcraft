//! Create Sketch from Section (#17996) in the window: a button in the Section Analysis dialog and
//! an entry in the menu of a cut face. Both run `sketch.from_section`, on the plane on show there
//! and with the selected bodies, or every visible one when none is selected. It is computed beside
//! the window ([`crate::deferred`]): cutting every body of a large design takes a while.

use serde_json::{Value, json};
use solidcraft_engine::SectionPlane;

use crate::SolveApp;
use crate::dialogs::Dialog;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::tool_form::Field;
use crate::ui_kit::Item;

pub(crate) const CMD: &str = "sketch.from_section";
const LABEL: &str = "Create Sketch from Section";

/// The entry of a cut face's menu: a sketch on the cut `on`, the one under the pointer (of a
/// slice, the wall that was clicked). None while a sketch is edited.
pub(crate) fn menu_item(app: &SolveApp, on: SectionPlane) -> Option<Item> {
    if app.session.active_sketch.is_some() {
        return None;
    }
    // Every body selected at once is what the command takes by itself; named one by one they may be
    // more than a list can hold.
    let bodies = if app.session.all_bodies_selected() { Vec::new() } else { crate::context_menu::sel_bodies(app) };
    Some(crate::context_menu::cmd(app, CMD, LABEL).with(params(on, bodies)))
}

/// The button of the Section Analysis dialog `d`, on the plane it shows; off until it has one, and
/// while a reference is missing: the view then shows the last cut, which Save doesn't take either.
pub(crate) fn dialog_row(app: &mut SolveApp, d: &Dialog, host: &mut impl ToolBody) {
    let complete = crate::dialogs::section_cut(&app.session, d).is_ok();
    let plane = crate::dialogs::section_plane_of(app, d).filter(|_| complete);
    let mut clicked = false;
    render(host, [Field::action("sketch_from_section", solidcraft_ui_text::tr_command(CMD, LABEL), plane.is_some(), &mut clicked)]);
    if let Some(plane) = plane.filter(|_| clicked) {
        let bodies = d.selected_bodies(&app.session);
        run(app, params(plane, bodies));
    }
}

fn params(on: SectionPlane, bodies: Vec<String>) -> Value {
    let arr = |v: cad_values::Vec3| [v.x, v.y, v.z];
    let mut p = json!({"plane": {"origin": arr(on.origin), "normal": arr(on.normal)}});
    if !bodies.is_empty() {
        p["bodies"] = json!(bodies);
    }
    p
}

/// Whether a sketch asked for is still computing, or waits its turn.
fn computing(app: &SolveApp) -> bool {
    app.deferred.as_ref().is_some_and(|job| job.command.0 == CMD) || app.deferred_queue.iter().any(|(id, _, _)| id == CMD)
}

/// Makes the sketch. Asked for again while it computes, it is made once. The copy it is computed
/// on has no section, so the plane goes with it; with no such plane the command says so at once.
pub(crate) fn run(app: &mut SolveApp, params: Value) {
    if computing(app) {
        return;
    }
    let made = match solidcraft_engine::cmd::section_plane_written_out(&app.session, &params) {
        Some(params) => app.run_heavy(CMD, params),
        None => app.run(CMD, params),
    };
    if made.is_err() {
        app.restore_command_tab();
    }
    if !computing(app) {
        finished(app, &made);
    }
}

/// Says what the sketch made holds, and which bodies were left out, or why there is none.
pub(crate) fn finished(app: &mut SolveApp, made: &Result<Value, String>) {
    let reply = match made {
        Ok(reply) => reply,
        Err(why) => return app.set_status(why.clone(), true),
    };
    let name = reply["name"].as_str().unwrap_or_default();
    let mut text = match reply["bodies"].as_array().map_or(0, Vec::len) {
        1 => tr!("section.sketch_made_one", sketch = name),
        n => tr!("section.sketch_made", sketch = name, count = &n.to_string()),
    }
    .to_string();
    let skipped: Vec<&str> = reply["skipped"].as_array().into_iter().flatten().filter_map(|b| b["body"].as_str()).collect();
    if !skipped.is_empty() {
        text.push(' ');
        text.push_str(&tr!("section.sketch_skipped", bodies = &skipped.join(", ")));
    }
    app.set_localized_status(text, false);
}
