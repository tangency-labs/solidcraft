//! Edit Link (#29459): one way to give a sketch's link a new source, whether it is current or
//! lost. A projection or an intersection opens the dialog that made it (Project, Intersect), with
//! one pick for the new source; Include 3D Geometry, which has no dialog, starts its pick in the
//! model. OK runs `sketch.repair_link`: the link keeps its kind, and its curves keep their ids and
//! the constraints on them where the new geometry has the same shape.

use serde_json::{Value, json};
use solidcraft_engine::sketch::LinkKind;

use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};

/// Edit `link` of `sketch` (the sketch being edited when `None`): its sketch opens first.
pub(crate) fn open(app: &mut SolveApp, sketch: Option<u64>, link: &str) {
    // An open dialog (Edit Text among them) ends as Cancel ends it, putting back what it showed.
    if app.dialog.is_some() {
        crate::dialogs::cancel(app);
    }
    if let Some(sketch) = sketch
        && app.session.active_sketch != Some(sketch)
    {
        app.edit_sketch(sketch);
    }
    let Some(active) = app.session.active_sketch.filter(|active| sketch.is_none_or(|sketch| sketch == *active)) else { return };
    let Some(kind) = app.session.doc.sketch(active).ok().and_then(|sk| sk.link(link)).filter(|l| crate::sketch_link_tree::listed(l)).map(|l| l.kind)
    else {
        return;
    };
    let command = match kind {
        LinkKind::Project => "sketch.project",
        LinkKind::Intersect => "sketch.intersect",
        LinkKind::Include => return crate::sketch_tools::start_repair(app, link),
        LinkKind::Text => return,
    };
    if let Some(dialog) = dialog(app, command, active, link) {
        app.tool = None;
        app.dialog = Some(dialog);
    }
}

/// `command`'s dialog (Project or Intersect) editing `link`: one pick, for the new source, and
/// Construction as the link's curves are now.
fn dialog(app: &SolveApp, command: &str, sketch: u64, link: &str) -> Option<Dialog> {
    let mut d = Dialog::for_command(app, command)?;
    let sk = app.session.doc.sketch(sketch).ok()?;
    let curves = sk.link_curves(link);
    let now = !curves.is_empty() && curves.iter().filter_map(|c| sk.curves.get(*c)).all(|c| c.construction);
    match &mut d.kind {
        Kind::SketchProject { construction, edit, .. } | Kind::SketchIntersect { construction, edit, .. } => {
            *construction = now;
            *edit = Some(link.to_string());
        }
        _ => return None,
    }
    // One new source, so no Tangent Chain either.
    for input in &mut d.inputs {
        input.multi = false;
        input.chain = None;
        input.items.clear();
    }
    Some(d)
}

/// What OK runs for `link`: the new source (`refs`, which must be one), named in the placement
/// the view shows as Project and Intersect name theirs, then Break Link when Link was turned off.
/// Construction follows the source change ([`repaired`]): its curves are known only then.
pub(crate) fn commands(app: &SolveApp, link: &str, refs: &[Value], linked: bool) -> Result<Vec<(String, Value)>, String> {
    let [source] = refs else { return Err(crate::tr!("ui.edit_link_one_source").to_string()) };
    let mut repair = json!({"link": link, "ref": source});
    crate::sketch_tools::projection_paths(app, &mut repair);
    let mut cmds = vec![("sketch.repair_link".to_string(), repair)];
    if !linked {
        cmds.push(("sketch.break_link".to_string(), json!({"link": link})));
    }
    Ok(cmds)
}

/// Once the Edit Link dialog `d` gave its link a new source (`reply`): the link's curves now take
/// the dialog's Construction (new ones and ones of another kind too), and the status line says
/// what changed.
pub(crate) fn repaired(app: &mut SolveApp, d: &Dialog, reply: &Value) -> Result<(), String> {
    if let Kind::SketchProject { construction, edit: Some(_), .. } | Kind::SketchIntersect { construction, edit: Some(_), .. } = &d.kind {
        let curves: Vec<&str> = reply.get("curves").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
        let sketch = app.session.active_sketch.and_then(|id| app.session.doc.sketch(id).ok());
        let differs = sketch.is_some_and(|sk| {
            curves.iter().any(|id| sk.curve_index(id).and_then(|c| sk.curves.get(c)).is_some_and(|c| c.construction != *construction))
        });
        if differs {
            app.run("sketch.construction", json!({"curves": curves, "value": construction}))?;
        }
    }
    app.set_status(status(reply), false);
    Ok(())
}

/// What the status line says once `sketch.repair_link` replied `reply`: the source changed, and
/// how many constraints on the old geometry couldn't be kept, when any.
pub(crate) fn status(reply: &Value) -> String {
    match reply.get("dropped_constraints").and_then(Value::as_array).map_or(0, Vec::len) {
        0 => crate::tr!("sketch.link_source_changed").to_string(),
        dropped => crate::tr!("sketch.link_source_changed_dropped", count = &dropped.to_string()),
    }
}

/// The dialog's line about `link` of the sketch being edited: the source it follows now, or that
/// its source is lost (true).
pub(crate) fn source_text(app: &SolveApp, link: &str) -> Option<(String, bool)> {
    let sketch = app.session.active_sketch?;
    let l = app.session.doc.sketch(sketch).ok()?.link(link)?;
    let source = crate::sketch_link_tree::label(app, l);
    Some(if crate::sketch_link_tree::status(app, sketch, l) == Some("Lost") {
        (crate::tr!("ui.edit_link_source_lost", source = &source), true)
    } else {
        (crate::tr!("ui.edit_link_source_now", source = &source), false)
    })
}
