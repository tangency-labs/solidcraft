//! Insert Design's options: once a design is picked (from the file picker or the designs open in
//! other tabs), the panel on the right asks how a linked design that has components of its own
//! comes in, and OK inserts it beside the window as before (#5526, #11593). Every option starts
//! off: off, the design comes in as one linked component, which is what `component.insert_design`
//! does when it is not told. A script, the control channel or MCP calls the command with its own
//! `structure`, `flexible` and `whole_bodies` and never meets this panel.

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
    /// A body made of several separate pieces stays one body.
    pub whole_bodies: bool,
}

/// Open the panel for the design at `path`, every option off.
pub fn open(app: &mut SolveApp, path: &str, note: Option<String>) {
    app.dialog = Some(Dialog::new(Kind::InsertDesign(InsertDesign { path: path.into(), note, ..Default::default() }), Vec::new()));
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
        Field::toggle("whole_bodies", tr!("insert_design.whole_bodies"), &mut f.whole_bodies)
            .with_help(tr!("insert_design.whole_bodies_help"))
            .target("dialog:insert_design:whole_bodies"),
    ]);
}

/// OK: insert the design, read beside the window, as these options ask
/// ([`crate::linked_source::insert_design_options`]). The choice is remembered for a paste of a
/// copied occurrence, which has no panel of its own.
pub fn run(app: &mut SolveApp, f: &InsertDesign) -> Result<(), String> {
    app.insert_design_keeps_components = f.keep;
    let mut options = crate::linked_source::insert_design_options(f.keep, f.flexible);
    if f.whole_bodies {
        options.push(("whole_bodies", true));
    }
    app.insert_design_async(&f.path, f.note.clone(), &options);
    Ok(())
}
