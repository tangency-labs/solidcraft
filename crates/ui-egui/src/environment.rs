//! Contextual environments: places you enter from a feature or a command, work in with their own
//! tools in the header, and leave with Finish or Cancel: Sketch, Assemble and Form.
//!
//! An environment has two halves. The engine half is its row in the mode table
//! (`solidcraft_engine::cmd::mode`): the commands that enter it, Finish and Cancel, what each
//! other command does while it is open (works inside it, finishes it first, or waits), the design
//! as it was entered, for Cancel, and the undo steps taken in it, which Finish folds into one.
//! The UI half is [`ContextualEnvironment`] here: the contextual tab it opens in the header, the
//! Finish and Cancel group pinned at that tab's right, the ribbon context it holds while open,
//! which document features it opens for editing, and how much of the design stays drawn.
//!
//! Every place that used to name SKETCH or ASSEMBLE MODE (the tab row, the contextual tab look,
//! the Exit group, going back to the tab a mode was started from, a double-click on a feature)
//! asks [`ENVIRONMENTS`] instead, so a new environment gets all of it by adding a row there and a
//! row in the engine's mode table. `docs/design/contextual-environments.md` has the survey.

use solidcraft_engine::cmd::mode::{self, Mode};
use solidcraft_engine::doc::FeatureKind;

use crate::SolveApp;

/// How much of the design an environment keeps drawn while it is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DocumentShown {
    /// The design stays drawn, with the browser and timeline beside it (Sketch, Assemble).
    Whole,
    /// The environment draws its own view of what it edits, with its panel beside it, and the
    /// header shows only its tab (Form: the cage and the Form panel).
    Own,
}

/// One contextual environment's UI: what it adds to the header while it is open and how it is
/// entered. The engine half is its row in the mode table, `mode::row(env.mode())`: the commands
/// that enter it, Finish and Cancel, and each command's verdict while it is open. Finish keeps
/// what was done in it as one undo step; Cancel puts the design back as it was entered.
pub(crate) trait ContextualEnvironment: Sync {
    /// The environment's row in the engine's mode table.
    fn mode(&self) -> Mode;

    /// The contextual tab it opens in the header while it is open.
    fn tab(&self) -> &'static str;

    /// The group at the right of [`Self::tab`] holding Finish and Cancel, captioned Exit.
    fn finish_panel(&self) -> &'static str;

    /// The first word of the ribbon context it holds while open: `sketch:<id>` for a sketch,
    /// `assemble` for Assemble mode.
    fn context_key(&self) -> &'static str;

    /// The ribbon context it holds now, `None` while it is not open in the design and view shown.
    fn context(&self, app: &SolveApp) -> Option<String>;

    /// Whether it is open in the design and view shown, so its tab is up.
    fn open(&self, app: &SolveApp) -> bool {
        self.context(app).is_some()
    }

    /// The tab selected on entry: [`Self::tab`] unless the environment says otherwise.
    fn entry_tab(&self, _app: &SolveApp) -> &'static str {
        self.tab()
    }

    /// Whether its tab stays in the row while it is closed, right after MODEL (Sketch's
    /// "always show the Sketch tab" preference).
    fn tab_kept(&self, _app: &SolveApp) -> bool {
        false
    }

    /// Whether a double-click on (or Edit of) a feature of this kind opens it in this environment.
    fn edits(&self, _kind: &FeatureKind) -> bool {
        false
    }

    /// Open feature `id` in this environment (only called for a feature [`Self::edits`] takes).
    fn enter_feature(&self, _app: &mut SolveApp, _id: u64) {}

    /// How much of the design stays drawn while it is open.
    fn document_shown(&self) -> DocumentShown {
        DocumentShown::Whole
    }
}

/// Sketch: a 2D or 3D sketch, on the model or on a drawing sheet.
pub(crate) struct Sketch;

impl ContextualEnvironment for Sketch {
    fn mode(&self) -> Mode {
        Mode::Sketch
    }

    fn tab(&self) -> &'static str {
        "SKETCH"
    }

    fn finish_panel(&self) -> &'static str {
        "FINISH SKETCH"
    }

    fn context_key(&self) -> &'static str {
        "sketch"
    }

    fn context(&self, app: &SolveApp) -> Option<String> {
        crate::workspace::focused_sketch(app).map(|id| format!("sketch:{id}"))
    }

    /// The 3D Brush's own ink sketch keeps the Annotate tab it is on (owner 2026-12-07: the brush
    /// moves out of sketch); its panel has Done, and Esc finishes it.
    fn entry_tab(&self, app: &SolveApp) -> &'static str {
        if crate::workspace::brush_on_annotate(app) { "ANNOTATE" } else { "SKETCH" }
    }

    fn tab_kept(&self, app: &SolveApp) -> bool {
        app.preferences.sketch_tab_always
    }

    fn edits(&self, kind: &FeatureKind) -> bool {
        matches!(kind, FeatureKind::Sketch { .. })
    }

    fn enter_feature(&self, app: &mut SolveApp, id: u64) {
        app.edit_sketch(id);
    }
}

/// Assemble mode (#28099): putting parts together by hand.
pub(crate) struct Assemble;

impl ContextualEnvironment for Assemble {
    fn mode(&self) -> Mode {
        Mode::Assemble
    }

    fn tab(&self) -> &'static str {
        crate::workspace::ASSEMBLE_MODE_TAB
    }

    fn finish_panel(&self) -> &'static str {
        "FINISH ASSEMBLE"
    }

    fn context_key(&self) -> &'static str {
        "assemble"
    }

    /// Open in the design shown (the engine's open mode is this one), and no sketch focused over
    /// it (a sketch's tab wins).
    fn context(&self, app: &SolveApp) -> Option<String> {
        let open = mode::open(&app.session).is_some_and(|row| row.mode == self.mode());
        (open && crate::workspace::focused_sketch(app).is_none()).then(|| self.context_key().to_string())
    }
}

/// Form: a T-spline or subdivision cage, created from SURFACE › FORMS or opened from a Form
/// feature. Finish fits it: a closed cage becomes a solid and an open one a surface. Cancel drops
/// it; the design was not changed while it was open.
pub(crate) struct Form;

/// The contextual tab Form opens while a Form is edited.
pub(crate) const FORM_TAB: &str = "FORM";

impl ContextualEnvironment for Form {
    fn mode(&self) -> Mode {
        Mode::Form
    }

    fn tab(&self) -> &'static str {
        FORM_TAB
    }

    fn finish_panel(&self) -> &'static str {
        "FINISH FORM"
    }

    fn context_key(&self) -> &'static str {
        "form"
    }

    fn context(&self, app: &SolveApp) -> Option<String> {
        app.session.forms_prototype.is_some().then(|| self.context_key().to_string())
    }

    fn edits(&self, kind: &FeatureKind) -> bool {
        matches!(kind, FeatureKind::Form { .. })
    }

    fn enter_feature(&self, app: &mut SolveApp, id: u64) {
        crate::forms_prototype::enter(app, id);
    }

    fn document_shown(&self) -> DocumentShown {
        DocumentShown::Own
    }
}

/// Every environment, in the order the open one is looked for: a sketch opened inside Assemble
/// mode shows SKETCH.
pub(crate) static ENVIRONMENTS: &[&dyn ContextualEnvironment] = &[&Sketch, &Assemble, &Form];

/// The environment open now that draws its own view ([`DocumentShown::Own`]), if any.
pub(crate) fn own_view(app: &SolveApp) -> Option<&'static dyn ContextualEnvironment> {
    open(app).filter(|env| env.document_shown() == DocumentShown::Own)
}

/// The environment open in the design and view shown, if any.
pub(crate) fn open(app: &SolveApp) -> Option<&'static dyn ContextualEnvironment> {
    ENVIRONMENTS.iter().copied().find(|env| env.open(app))
}

/// The environment holding ribbon context `context` (`sketch:12`, `assemble`), if any.
pub(crate) fn of_context(context: &str) -> Option<&'static dyn ContextualEnvironment> {
    let key = context.split(':').next().unwrap_or_default();
    ENVIRONMENTS.iter().copied().find(|env| env.context_key() == key)
}

/// Whether `tab` is an environment's contextual tab (SKETCH, ASSEMBLE MODE).
pub(crate) fn is_tab(tab: &str) -> bool {
    ENVIRONMENTS.iter().any(|env| env.tab() == tab)
}

/// Whether `(tab, panel)` is an environment's Finish and Cancel group.
pub(crate) fn is_finish_panel(tab: &str, panel: &str) -> bool {
    ENVIRONMENTS.iter().any(|env| env.tab() == tab && env.finish_panel() == panel)
}

/// The environment a double-click on a feature of `kind` opens, if any.
pub(crate) fn for_feature(kind: &FeatureKind) -> Option<&'static dyn ContextualEnvironment> {
    ENVIRONMENTS.iter().copied().find(|env| env.edits(kind))
}

/// Add the environments' tabs to the tab row: a kept tab right after MODEL (the first tab while
/// MODEL is hidden), an open one at the end, in [`ENVIRONMENTS`] order.
pub(crate) fn push_tabs(app: &SolveApp, tabs: &mut Vec<&'static str>) {
    for env in ENVIRONMENTS {
        if env.tab_kept(app) {
            let at = tabs.iter().position(|t| *t == "MODEL").map_or(0, |i| i + 1);
            tabs.insert(at, env.tab());
        } else if env.open(app) {
            tabs.push(env.tab());
        }
    }
}

#[cfg(test)]
#[path = "environment_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests;
