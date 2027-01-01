//! Where a file of each kind starts (owner, 2026-12-10). A Linked design's file kinds are only
//! labels and starting points, never locks: a `.scasm` assembly opens in Assemble mode, a `.scprt`
//! part in the modelling workspace, each with the Browser in front, and a `.scdwg` drawing on its
//! sheet in Drawing (`drawing_workspace::show_drawing_file`, which the open runs for it). A `.sc`
//! starts as it always has, and so does an imported file, unless Preferences open assemblies with
//! their parts unlocked: that one starts in Assemble mode too. New Part and New Assembly start the same way.
//!
//! The kind is the extension alone, read when the file opens: no kind is saved in the file, and
//! nothing is greyed out or refused by kind. The start is made with the commands a person would
//! run (`assemble.begin`, the workspace switch, `panel.activate`), so a script or an MCP client
//! sees the same state, and leaving it (Finish Assemble, another workspace) works as usual.

use serde_json::json;

use crate::SolveApp;

/// The starting point of a file kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Start {
    /// `.scprt`: the modelling workspace, MODEL tab, Browser in front.
    Part,
    /// `.scasm`: Assemble mode (its own ribbon tab), Browser in front.
    Assembly,
    /// `.scdwg`: the drawing's sheet in Drawing, shown by the open itself.
    Drawing,
}

/// The starting point the file name `path` asks for, by its extension in any case; `None` for a
/// `.sc` (a Unified design) and every other file.
pub(crate) fn start_of(path: &str) -> Option<Start> {
    start_of_extension(std::path::Path::new(path).extension()?.to_str()?)
}

/// The starting point of the extension `ext` (no dot, any case).
pub(crate) fn start_of_extension(ext: &str) -> Option<Start> {
    if ext.eq_ignore_ascii_case(solidcraft_engine::io::PART_EXT) {
        Some(Start::Part)
    } else if ext.eq_ignore_ascii_case(solidcraft_engine::io::ASSEMBLY_EXT) {
        Some(Start::Assembly)
    } else if ext.eq_ignore_ascii_case(solidcraft_engine::io::DRAWING_EXT) {
        Some(Start::Drawing)
    } else {
        None
    }
}

/// A file just opened (`documents::design_opened`): the design it holds starts where its kind
/// does. The design shown gets the workspace, ribbon tab and Browser; one opened behind another
/// tab gets its mode, so its tab shows Assemble mode when it is brought forward.
pub(crate) fn opened(app: &mut SolveApp, path: &str) {
    let Some(start) = start_of(path) else { return };
    if app.session.path.as_deref().is_some_and(|p| crate::documents::same_path(p, path)) {
        begin(app, start);
    } else if start == Start::Assembly
        && let Some(session) = crate::documents::session_at_mut(app, path)
        && let Err(e) = session.execute("assemble.begin", &json!({}))
    {
        app.set_status(e.to_string(), true);
    }
}

/// An assembly a person opened with its parts unlocked (#25335) starts in Assemble mode, where a drag
/// moves a part, as a `.scasm` does. `uid` is the design it opened as: shown, or behind another tab.
/// A file of a single part has nothing to pull aside and starts as before.
pub(crate) fn opened_unlocked(app: &mut SolveApp, uid: u64) {
    let assembly = |s: &solidcraft_engine::Session| s.doc.occurrences.len() > 1;
    if app.session.uid == uid {
        if assembly(&app.session) {
            begin(app, Start::Assembly);
        }
        return;
    }
    if let Some(session) = crate::documents::session_behind_mut(app, uid)
        && assembly(session)
        && let Err(e) = session.execute("assemble.begin", &json!({}))
    {
        app.set_status(e.to_string(), true);
    }
}

/// Put the design shown at `start`. A step that cannot be made says why on the status line and
/// leaves the design open as it is.
pub(crate) fn begin(app: &mut SolveApp, start: Start) {
    let modelling = match start {
        // The open has shown the drawing on its sheet already.
        Start::Drawing => return,
        Start::Part | Start::Assembly => crate::workspace::enter(app, "design"),
    };
    let started = modelling.and_then(|()| match start {
        Start::Assembly => {
            // Finish Assemble goes back to the tab the mode was started from: ASSEMBLE.
            app.ui.tab = "ASSEMBLE".into();
            app.run("assemble.begin", json!({})).map(drop)
        }
        _ => {
            app.ui.tab = "MODEL".into();
            Ok(())
        }
    });
    if let Err(e) = started {
        app.set_status(e, true);
    }
    // The Browser comes to the front of its panel stack. A Browser the person closed stays
    // closed: the panel layout is theirs, and the window may have no panel runtime at all.
    if crate::browser::panel_open(app) {
        let _ = app.run("panel.activate", json!({"target": {"type": "instance", "id": "browser"}}));
    }
}
