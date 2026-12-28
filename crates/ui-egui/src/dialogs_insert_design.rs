//! Insert Design's options: once a design is picked (from the file picker or the designs open in
//! other tabs), the panel on the right asks how a linked design that has components of its own
//! comes in, and OK inserts it beside the window as before (#5526, #11593). Both component options
//! start off: off, the design comes in as one linked component, which is what
//! `component.insert_design` does when it is not told. "Ask for its parameters" starts on and is
//! remembered while the app runs: on, a design with user parameters lists them before it comes in
//! (`link_parameters_dialog`); off, it comes in at its saved sizes at once, as before that dialog.
//! A script, the control channel or MCP calls the command with its own `structure`, `flexible`
//! and parameter options and never meets this panel.

use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::dialogs::{Dialog, Kind};
use crate::tool_form::Field;

/// The design being inserted and how it comes in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InsertDesign {
    pub path: String,
    /// The status line once it is in (a design open here with unsaved changes says which file).
    pub note: Option<String>,
    /// Keep the linked design's own components as components inside the linked one.
    pub keep: bool,
    /// The new occurrence is flexible: the design's joints come too. Needs `keep`.
    pub flexible: bool,
    /// As one component, list the design's user parameters before it comes in, so this design
    /// can set them. Off: it comes in at its saved sizes at once.
    pub ask_parameters: bool,
}

/// Open the panel for the design at `path`: the component options off, and "Ask for its
/// parameters" as it was last left (on at first).
pub fn open(app: &mut SolveApp, path: &str, note: Option<String>) {
    let ask_parameters = app.insert_design_asks_parameters;
    app.dialog =
        Some(Dialog::new(Kind::InsertDesign(InsertDesign { path: path.into(), note, keep: false, flexible: false, ask_parameters }), Vec::new()));
}

pub fn title() -> &'static str {
    "INSERT DESIGN"
}

pub fn rows(host: &mut impl ToolBody, f: &mut InsertDesign) {
    let name = std::path::Path::new(&f.path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| f.path.clone());
    let keep = f.keep;
    host.show([
        Field::value("file", tr!("ui.file"), &name).with_help(&f.path),
        Field::toggle("keep_components", tr!("insert_design.keep_components"), &mut f.keep).target("dialog:insert_design:keep"),
        Field::toggle("flexible", tr!("insert_design.flexible"), &mut f.flexible)
            .enabled(keep)
            .with_help(tr!("insert_design.flexible_help"))
            .target("dialog:insert_design:flexible"),
        Field::toggle("ask_parameters", tr!("insert_design.ask_parameters"), &mut f.ask_parameters)
            .enabled(!keep)
            .with_help(tr!("insert_design.ask_parameters_help"))
            .target("dialog:insert_design:ask_parameters"),
    ]);
}

/// OK: insert the design, read beside the window, as these options ask
/// ([`crate::linked_source::insert_design_options`]); as one component with "Ask for its
/// parameters" on, its parameters are read first and asked for when it has any. The component
/// choice is remembered for a paste of a copied occurrence, which has no panel of its own, and
/// the parameter choice for the next Insert Design.
pub fn run(app: &mut SolveApp, f: &InsertDesign) -> Result<(), String> {
    app.insert_design_keeps_components = f.keep;
    if !f.keep {
        app.insert_design_asks_parameters = f.ask_parameters;
    }
    if f.keep || !f.ask_parameters {
        app.insert_design_async(&f.path, f.note.clone(), &crate::linked_source::insert_design_options(f.keep, f.flexible));
    } else {
        // In one component, a design with user parameters asks which values its link passes
        // first (`link_parameters_dialog`); a link that keeps the design's components passes none.
        crate::link_parameters_dialog::ask_insert(app, &f.path, f.note.clone());
    }
    Ok(())
}
