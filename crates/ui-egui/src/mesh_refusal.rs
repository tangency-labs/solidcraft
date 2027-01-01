//! A tool that needs a solid refuses a mesh body (an imported STL, say) and names Convert Mesh as
//! the way out. The refusal offers that step too, in the tool's window and in the status toast: a
//! button that opens Convert Mesh on the refused body (#36320).

use serde_json::json;

use crate::SolveApp;

/// The command that makes a mesh body a solid.
pub(crate) const CONVERT: &str = "mesh.convert";

/// How a refusal goes on after the name of the mesh body it is about.
const SAYS: [&str; 2] = [" is a mesh body", " is a mesh: convert it to a solid"];

/// What a refusal of a mesh body says that doesn't name it: Shell, Thicken and Offset Surface,
/// Convert to Sheet Metal, Solid Sweep.
const UNNAMED: [&str; 3] = [
    "mesh bodies can only be moved, measured and exported",
    "a mesh body has no faces to convert",
    "the tool is a mesh body; convert it to a solid first",
];

/// The mesh body `error` refuses, by the name the window shows it under, when Convert Mesh can be
/// started on it now. `error` is the engine's own message: a translated one has other words.
pub(crate) fn refused(app: &SolveApp, error: &str) -> Option<String> {
    let world = crate::open_meshing::session_world(&app.session);
    let meshes = world.bodies.iter().filter(|b| b.body.is_mesh());
    // The engine names a placed body as its component does, the window as it is placed.
    let named = meshes.filter_map(|b| {
        let name = [b.name.as_str(), b.definition_name()].into_iter().filter(|name| refuses(error, name)).max_by_key(|name| name.len())?;
        Some((name.len(), b.name.clone()))
    });
    // "Big Mesh is a mesh body" is about `Big Mesh`, also beside a body called `Mesh`; of the
    // placements of one body, the first is taken.
    let (_, body) = named.reduce(|best, next| if next.0 > best.0 { next } else { best })?;
    offered(app, &body).then_some(body)
}

/// [`refused`] for a tool that works on the bodies `operands`: a refusal that doesn't name the mesh
/// body is about the first mesh among them.
pub(crate) fn refused_operand(app: &SolveApp, error: &str, operands: &[String]) -> Option<String> {
    if UNNAMED.iter().any(|says| error.contains(says)) {
        return operands.iter().find(|body| offered(app, body)).cloned();
    }
    refused(app, error)
}

/// Whether Convert Mesh can be started on `body` now. A sketch being edited stands before the
/// conversion in the history, so the solid would be no use to it.
pub(crate) fn offered(app: &SolveApp, body: &str) -> bool {
    app.session.active_sketch.is_none()
        && !crate::drawing_workspace::active(app)
        && !app.session.visibility.locked_bodies.iter().any(|locked| locked == body)
        && crate::open_meshing::session_world(&app.session).body(body).is_some_and(|b| b.body.is_mesh())
        && solidcraft_engine::find_command(CONVERT).is_some_and(|c| c.info(&app.session).enabled)
}

/// Whether `error` says that the mesh body `name` can't be used as it is.
fn refuses(error: &str, name: &str) -> bool {
    let quoted = format!("`{name}`");
    let leads = |before: &str| before.ends_with(name) || before.ends_with(&quoted);
    SAYS.iter().any(|says| error.match_indices(says).filter_map(|(at, _)| error.get(..at)).any(leads))
        || error.contains(&format!("of mesh body {quoted}"))
        // The one refusal the window words itself, in its own language.
        || error.contains(&tr!("ui.transform_face.mesh_body", body = name))
}

/// Open the mesh tool `command` (Convert Mesh, Reduce Mesh) with `body` picked.
pub(crate) fn open_on(app: &mut SolveApp, command: &str, body: &str) {
    if app.run("select.set", json!({ "items": [{"type": "body", "name": body}] })).is_ok() {
        app.start(command);
    }
}

#[cfg(test)]
#[path = "mesh_refusal_tests.rs"]
mod tests;
