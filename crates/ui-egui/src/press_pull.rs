//! Press Pull on a solid's flat faces (#20226): it moves them whole, the faces beside them
//! following, as Offset Face does, or extrudes their outline. The window's Flat face row says
//! which, and is kept for the next time (`press_pull_extrudes_faces`).

use solidcraft_engine::doc::expr::without_formula_marker;
use solidcraft_engine::{Sel, Session};

use crate::dialogs::tool_body::ToolBody;
use crate::dialogs::{Dialog, Kind, TWO_SIDES_REVERSED, planar_face};
use crate::tool_form::Field;
use crate::{SolveApp, selection};

fn flat(s: &Session, pick: &Sel) -> bool {
    matches!(pick, Sel::Face { body, index, .. } if planar_face(s, body, *index).is_some())
}

/// Whether `picks` can be moved as well as extruded: flat faces of one solid. An open body's face
/// is only extruded, and Offset Face takes one body's faces at a time.
fn movable(s: &Session, picks: &[Sel]) -> bool {
    let Some(Sel::Face { body, .. }) = picks.first() else { return false };
    picks.iter().all(|pick| flat(s, pick) && matches!(pick, Sel::Face { body: b, .. } if b == body))
        && crate::open_meshing::session_world(s).body(body).is_some_and(|b| b.is_closed())
}

/// Whether Press Pull moves `picks` rather than extruding them.
pub(crate) fn moves(app: &SolveApp, picks: &[Sel]) -> bool {
    !app.preferences.press_pull_extrudes_faces && movable(&app.session, picks)
}

/// Opens the Press Pull window on the selected faces and profiles, or with nothing picked yet.
pub(crate) fn open(app: &mut SolveApp) {
    let empty = app.session.selection.is_empty();
    let command = if moves(app, &app.session.selection) { "solid.offset_face" } else { "solid.extrude" };
    app.start(command);
    let Some(d) = &mut app.dialog else { return };
    // Opened by Press Pull, so the dialog says so, whatever was picked (#11705).
    d.press_pull = true;
    if empty && let Some(input) = d.inputs.first_mut() {
        input.accept |= selection::FACES | selection::EDGES;
    }
    // The panel is the Extrude or the Offset Face one, but Press Pull is the command that runs: the
    // ribbon shows Press Pull as the running command, and Repeat repeats it (#14359).
    if let Some(spec) = solidcraft_engine_app::find_command("solid.press_pull") {
        app.last_command = Some((spec.id.to_string(), spec.label.to_string()));
    }
}

fn picks(d: &Dialog) -> &[Sel] {
    d.inputs.first().map_or(&[], |input| &input.items)
}

/// The Flat face row of a Press Pull window, shown while its picks can be taken both ways.
pub(crate) fn row(app: &mut SolveApp, d: &Dialog, host: &mut impl ToolBody) {
    if !d.press_pull || !movable(&app.session, picks(d)) {
        return;
    }
    let extrudes = &mut app.preferences.press_pull_extrudes_faces;
    host.show([Field::binary("press_pull_face", "ui.press_pull_flat_face", extrudes, ["ui.move", "ui.extrude"])
        .with_help(tr!("ui.press_pull_flat_face_tip"))]);
}

/// Opens a Press Pull window again as the kind its picks and the Flat face row ask for, with the
/// same picks and distance; Cancel still puts back the selection from before the first one. An
/// extrude's start distance, not changed yet, gives way to Offset Face's: it is often more than
/// the face can move.
pub(crate) fn sync(app: &mut SolveApp) {
    let Some(d) = app.dialog.as_ref().filter(|d| d.press_pull && app.applying.is_none()) else { return };
    let distance = match &d.kind {
        Kind::OffsetFaces { distance } if !moves(app, picks(d)) && picks(d).iter().all(|pick| flat(&app.session, pick)) => Some(distance.clone()),
        Kind::Extrude { distance, direction, .. } if moves(app, picks(d)) => match *direction {
            // A reversed extrude measures its distance against the normal.
            1 | TWO_SIDES_REVERSED => Some(crate::dialogs_assembly::signed_text(without_formula_marker(distance), -1.0)),
            _ => (d.distance_kept || *distance != crate::dialogs::extrude_start_distance(app)).then(|| distance.clone()),
        },
        _ => return,
    };
    let picks = picks(d).to_vec();
    let Some((preselection, opened)) = app.dialog.as_mut().map(|d| (d.preselection.take(), d.opened)) else { return };
    crate::dialogs::cancel(app);
    app.session.selection = picks;
    open(app);
    let Some(d) = &mut app.dialog else { return };
    d.preselection = preselection;
    // The same window to the user: it stays where it was dragged.
    d.opened = opened;
    d.distance_kept = distance.is_some();
    if let Some(distance) = distance
        && let Some((.., value)) = d.primary()
    {
        *value = distance;
    }
}
