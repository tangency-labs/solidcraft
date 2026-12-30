//! Checked definitions of the CONSTRUCT tools whose window is rows of picks
//! (`dialogs::construct_picks`; see `tools::REGISTRATIONS`).

use solidcraft_ui_intent::NodeId;
use solidcraft_ui_intent::form::registration::{Input, Registration, Route, Visit};
use solidcraft_ui_intent::form::{Accessory, Field, GeometryPick, PickOutcome};

/// What a pick can be sent as: each form of the command's reference to geometry.
const REFERENCE: &[&str] = &[
    "",
    ".type",
    ".face[]",
    ".face.x",
    ".face.y",
    ".face.z",
    ".edge[]",
    ".edge.x",
    ".edge.y",
    ".edge.z",
    ".vertex[]",
    ".vertex.x",
    ".vertex.y",
    ".vertex.z",
    ".sketch",
    ".point",
    ".point[]",
    ".point.x",
    ".point.y",
    ".point.z",
    ".curve",
    ".plane",
    ".plane.origin[]",
    ".plane.origin.x",
    ".plane.origin.y",
    ".plane.origin.z",
    ".plane.x_dir[]",
    ".plane.x_dir.x",
    ".plane.x_dir.y",
    ".plane.x_dir.z",
    ".plane.y_dir[]",
    ".plane.y_dir.x",
    ".plane.y_dir.y",
    ".plane.y_dir.z",
    ".plane.normal[]",
    ".plane.normal.x",
    ".plane.normal.y",
    ".plane.normal.z",
    ".axis",
    ".construct_point",
];

/// Plane Through Two Face Pairs: the two faces of each pair, in four rows.
pub(crate) fn plane_face_pairs() -> Result<Registration, String> {
    plane_rows("construct.plane.face_pairs")
}

/// A construction plane's window: one row for each reference, in the window's order.
fn plane_rows(command: &'static str) -> Result<Registration, String> {
    let (_, _, rows) = crate::dialogs::construct_picks(command).ok_or_else(|| format!("{command}: it has no rows of picks"))?;
    let boundary = NodeId::new(command).map_err(|e| format!("{command}: {e}"))?;
    let sent: Vec<Vec<String>> = rows.iter().map(|(_, _, key, _)| REFERENCE.iter().map(|form| format!("{key}{form}")).collect()).collect();
    let sent: Vec<Vec<&str>> = sent.iter().map(|forms| forms.iter().map(String::as_str).collect()).collect();
    // `attachment` places the plane's own origin and axes on it: the references it takes, in every
    // form, and its scalars. A script gives it; the window has no field for it.
    let mut attachment: Vec<String> =
        ["origin", "along", "toward"].iter().flat_map(|key| REFERENCE.iter().map(move |form| format!("attachment.{key}{form}"))).collect();
    attachment.extend(["axis", "offset[]", "rotation[]"].map(|key| format!("attachment.{key}")));
    let mut visit = Visit::new(boundary.clone());
    let mut inputs = Vec::new();
    for (i, ((label, ..), parameters)) in rows.iter().zip(&sent).enumerate() {
        let pick = GeometryPick {
            label,
            prompt: "",
            help: "",
            active: i == 0,
            filled: false,
            available: true,
            clearable: false,
            expanded: None,
            chain: None,
            listed: None,
            colour: None,
        };
        let id = format!("pick_{i}");
        visit = visit.batch(&[Field::accessory(&id, Accessory::GeometryPick(&pick, &mut PickOutcome::default()))])?;
        let field = boundary.child(&id).map_err(|e| format!("{command}: {id}: {e}"))?;
        inputs.push(Input { parameter: None, route: Route::PickGroup { field: field.clone(), role: field, parameters } });
    }
    for (parameter, reason) in [
        ("name", "the feature's name, given in the timeline"),
        ("participants", "a construction plane changes no body"),
        ("participants[]", "a construction plane changes no body"),
        ("reverse", "the Reverse normal switch, and the arrow on the plane, that every construction plane's window has"),
    ] {
        inputs.push(Input { parameter: Some(parameter), route: Route::System { reason } });
    }
    for parameter in &attachment {
        let reason = "where the plane's own origin and axes lie on it, which scripts give and no plane's window asks for";
        inputs.push(Input { parameter: Some(parameter), route: Route::System { reason } });
    }
    let mode = visit.finish(boundary.child("picks").map_err(|e| format!("{command}: {e}"))?, &inputs, None)?;
    Ok(Registration::Interactive { command, boundary, modes: vec![mode], inventory: None })
}
