//! Press Pull on a solid's flat faces (#20226): it moves them whole, the faces beside them
//! following, as Offset Face does. Profiles and the flat faces Offset Face can't move are extruded.

use solidcraft_engine::doc::expr::{Kind as ValueKind, without_formula_marker};
use solidcraft_engine::{Sel, Session};

use crate::dialogs::{Dialog, Kind, TWO_SIDES_REVERSED, planar_face};
use crate::{SolveApp, selection};

fn flat(s: &Session, pick: &Sel) -> bool {
    matches!(pick, Sel::Face { body, index, .. } if planar_face(s, body, *index).is_some())
}

/// Whether Press Pull moves `picks` rather than extruding them: flat faces of one solid. An open
/// body's face is only extruded, and Offset Face takes one body's faces at a time.
fn moves(s: &Session, picks: &[Sel]) -> bool {
    let Some(Sel::Face { body, .. }) = picks.first() else { return false };
    picks.iter().all(|pick| flat(s, pick) && matches!(pick, Sel::Face { body: b, .. } if b == body))
        && crate::open_meshing::session_world(s).body(body).is_some_and(|b| b.is_closed())
}

/// Opens the Press Pull window on the selected faces and profiles, or with nothing picked yet.
pub(crate) fn open(app: &mut SolveApp) {
    open_as(app, false);
}

/// [`open`], with `cuts` for faces that would move but go on as a cut instead ([`refused_inward`]).
fn open_as(app: &mut SolveApp, cuts: bool) {
    let empty = app.session.selection.is_empty();
    let command = if !cuts && moves(&app.session, &app.session.selection) { "solid.offset_face" } else { "solid.extrude" };
    app.start(command);
    let Some(d) = &mut app.dialog else { return };
    // Opened by Press Pull, so the dialog says so, whatever was picked (#11705).
    d.press_pull = true;
    if empty && let Some(input) = d.inputs.first_mut() {
        input.accept |= selection::FACES | selection::EDGES;
    }
    // The panel is the Extrude or the Offset Face one, but Press Pull is the command that runs: the
    // ribbon shows Press Pull as the running command, and Repeat repeats it (#14359).
    if let Some(spec) = solidcraft_engine::find_command("solid.press_pull") {
        app.last_command = Some((spec.id.to_string(), spec.label.to_string()));
    }
}

fn picks(d: &Dialog) -> &[Sel] {
    d.inputs.first().map_or(&[], |input| &input.items)
}

/// Opens a Press Pull window again as the kind its picks ask for once they change (a flat face
/// picked first, or another body's face added), with the same picks and distance; Cancel still puts
/// back the selection from before the first one. An extrude's start distance, not changed yet, gives
/// way to Offset Face's: it is often more than the face can move.
///
/// A flat face pushed in further than it can move (a boss's top past the plate the boss stands on)
/// goes on as a cut, which Extrude makes from the face's outline (#45744); see [`refused_inward`].
pub(crate) fn sync(app: &mut SolveApp) {
    let refused = refused_inward(app);
    let Some(d) = app.dialog.as_ref().filter(|d| d.press_pull && app.applying.is_none()) else { return };
    let distance = match &d.kind {
        Kind::OffsetFaces { distance } if !moves(&app.session, picks(d)) && picks(d).iter().all(|pick| flat(&app.session, pick)) => {
            Some(distance.clone())
        }
        Kind::OffsetFaces { distance } if refused.is_some() => Some(distance.clone()),
        Kind::Extrude { distance, direction, .. } if moves(&app.session, picks(d)) && !still_cuts(app, d) => match *direction {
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
    open_as(app, refused.is_some());
    let Some(d) = &mut app.dialog else { return };
    d.cut_past = refused;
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

/// How far in, in mm, the Press Pull window's flat faces were refused to move, when its preview
/// refused the distance it has. The refusal counts once the distance has stood for a frame, so the
/// preview has started on it: until then the error shown may be an earlier distance's.
fn refused_inward(app: &mut SolveApp) -> Option<f64> {
    let d = app.dialog.as_mut().filter(|d| d.press_pull && d.editing.is_none())?;
    let Kind::OffsetFaces { distance } = &d.kind else {
        d.distance_seen = None;
        return None;
    };
    let distance = distance.clone();
    let stood = d.distance_seen.as_deref() == Some(distance.as_str());
    d.distance_seen = Some(distance.clone());
    if !stood || app.applying.is_some() || app.preview.busy || app.preview.error.is_none() {
        return None;
    }
    let mm = crate::length_input::eval(&app.session.doc, &distance, ValueKind::Length).ok()?;
    let d = app.dialog.as_ref()?;
    (mm < -1e-9 && moves(&app.session, picks(d))).then_some(-mm)
}

/// Whether a Press Pull window that went on as a cut stays one: its distance still reaches as far
/// in as the move was refused at. A distance that does not read (one being typed) changes nothing.
fn still_cuts(app: &SolveApp, d: &Dialog) -> bool {
    let (Some(past), Kind::Extrude { distance, direction, .. }) = (d.cut_past, &d.kind) else { return false };
    let sign = if matches!(*direction, 1 | TWO_SIDES_REVERSED) { -1.0 } else { 1.0 };
    crate::length_input::eval(&app.session.doc, distance, ValueKind::Length).map_or(true, |mm| mm * sign <= 1e-9 - past)
}
