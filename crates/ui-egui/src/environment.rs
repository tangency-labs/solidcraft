//! Contextual environments: places you enter from a feature or a command, work in with their own
//! tools in the header, and leave with Finish or Cancel: Sketch, Assemble and Form.
//!
//! An environment has two halves. The engine half is its row in the mode table
//! (`solidcraft_engine::cmd::mode`): the commands that enter it, Finish and Cancel, what each
//! other command does while it is open (works inside it, finishes it first, or waits), the design
//! as it was entered, for Cancel, and the undo steps taken in it, which Finish folds into one.
//! The UI half is [`ContextualEnvironment`] here: the contextual tab it opens in the header, the
//! Finish and Cancel group pinned at that tab's right, the ribbon context it holds while open,
//! and which document features it opens for editing.
//!
//! Every place that used to name SKETCH or ASSEMBLE MODE (the tab row, the contextual tab look,
//! the Exit group, going back to the tab a mode was started from, a double-click on a feature)
//! asks [`ENVIRONMENTS`] instead, so a new environment gets all of it by adding a row there and a
//! row in the engine's mode table. `docs/design/contextual-environments.md` has the survey.

use solidcraft_engine::cmd::mode::{self, Mode};
use solidcraft_engine::doc::FeatureKind;

use crate::SolveApp;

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

    /// The kinds of thing a click in the view can take while it is open (bits of
    /// [`crate::selection::Accept`]): what it leaves out neither lights up under the pointer nor
    /// is picked ([`crate::pick_policy`]). Everything unless the environment says otherwise.
    fn picks(&self, _app: &SolveApp) -> crate::selection::Accept {
        crate::pick_policy::EVERYTHING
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

    /// The title of its card, the shared options card at the right ([`show_card`]): the feature
    /// or mode being edited. `None` for an environment that fills the card itself (Sketch's
    /// palette).
    fn card_title(&self, _app: &SolveApp) -> Option<String> {
        None
    }

    /// The icon in its card's header.
    fn card_icon(&self) -> &'static str {
        "edit"
    }

    /// Its card's rows, between the header and Cancel and Finish: standard kit rows, with
    /// anything advanced folded under More.
    fn card_rows(&self, _app: &mut SolveApp, _ui: &mut egui::Ui) {}

    /// Whether its card, docked at a side, takes that column's whole height. Cancel and Finish
    /// then stay where they are while rows come and go above them.
    fn card_fills_column(&self) -> bool {
        false
    }

    /// The labels of the Cancel and Finish pair at the foot of its card.
    fn card_actions(&self, _app: &SolveApp) -> (String, String) {
        (String::new(), String::new())
    }

    /// The scenario handles its card's Cancel and Finish are published under.
    fn card_handles(&self) -> (&'static str, &'static str) {
        ("environment_card:cancel", "environment_card:finish")
    }

    /// Cancel from its card: leave, discarding what was done in it.
    fn cancel(&self, _app: &mut SolveApp) {}

    /// Finish from its card: leave, keeping what was done in it.
    fn finish(&self, _app: &mut SolveApp, _ctx: &egui::Context) {}
}

/// A 3D sketch: its own tab, with the 3D tools and those of SKETCH that take 3D curves (#44209).
/// The engine half is the 2D sketch's row; turning 3D Sketch on or off in the palette moves
/// between the two.
pub(crate) struct Sketch3d;

impl ContextualEnvironment for Sketch3d {
    fn mode(&self) -> Mode {
        Mode::Sketch
    }

    fn tab(&self) -> &'static str {
        crate::workspace::SKETCH_3D_TAB
    }

    fn finish_panel(&self) -> &'static str {
        "FINISH SKETCH"
    }

    fn context_key(&self) -> &'static str {
        "sketch3d"
    }

    fn context(&self, app: &SolveApp) -> Option<String> {
        crate::workspace::focused_sketch(app).filter(|_| crate::sketch3d::active(app)).map(|id| format!("{}:{id}", self.context_key()))
    }

    /// The 3D Brush keeps the Annotate tab, as in [`Sketch`].
    fn entry_tab(&self, app: &SolveApp) -> &'static str {
        if crate::workspace::brush_on_annotate(app) { "ANNOTATE" } else { self.tab() }
    }
}

/// Sketch: a sketch on a plane, of the model or of a drawing sheet. With 3D Sketch turned on it
/// stays open beside [`Sketch3d`], whose tab is selected: the flat tools still have the plane that
/// was picked. A sketch started by 3D Sketch has none, so there it is closed.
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
        crate::workspace::focused_sketch(app).filter(|_| !crate::sketch3d::no_plane_chosen(app)).map(|id| format!("sketch:{id}"))
    }

    /// The 3D Brush's own ink sketch keeps the Annotate tab it is on (owner 2026-12-07: the brush
    /// moves out of sketch); its panel has Done, and Esc finishes it.
    fn entry_tab(&self, app: &SolveApp) -> &'static str {
        if crate::workspace::brush_on_annotate(app) { "ANNOTATE" } else { "SKETCH" }
    }

    fn tab_kept(&self, app: &SolveApp) -> bool {
        app.preferences.sketch_tab_always && !(crate::workspace::focused_sketch(app).is_some() && crate::sketch3d::no_plane_chosen(app))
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

    fn card_title(&self, app: &SolveApp) -> Option<String> {
        crate::assemble_snap::bar_shown(app).then(|| {
            let label = solidcraft_engine::find_command("assemble.begin").map_or("", |spec| spec.label);
            app.tr_command("assemble.begin", label).to_owned()
        })
    }

    fn card_icon(&self) -> &'static str {
        solidcraft_engine::find_command("assemble.begin").map_or("component", |spec| spec.icon)
    }

    fn card_rows(&self, app: &mut SolveApp, ui: &mut egui::Ui) {
        crate::assemble_snap::rows(app, ui);
    }

    fn card_actions(&self, app: &SolveApp) -> (String, String) {
        // The ribbon's short labels: the card is too narrow for "Cancel Assemble".
        (app.tr_label("Cancel").to_owned(), app.tr_label("Finish").to_owned())
    }

    fn cancel(&self, app: &mut SolveApp) {
        if let Err(error) = app.run("assemble.cancel", serde_json::json!({})) {
            app.set_status(error, true);
        }
    }

    fn finish(&self, app: &mut SolveApp, _ctx: &egui::Context) {
        if let Err(error) = app.run("assemble.finish", serde_json::json!({})) {
            app.set_status(error, true);
        }
    }
}

/// Form: a T-spline or subdivision cage, created from SURFACE › FORMS or opened from a Form
/// feature. Finish fits it: a closed cage becomes a solid and an open one a surface. Cancel drops
/// it; the design was not changed while it was open.
pub(crate) struct Form;

/// The contextual tab Form opens while a Form is edited.
pub(crate) const FORM_TAB: &str = solidcraft_engine::ribbon::FORM_TAB;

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

    fn card_title(&self, app: &SolveApp) -> Option<String> {
        crate::forms_prototype::card_shown(app).then(|| crate::forms_prototype::card_title(app))
    }

    fn card_icon(&self) -> &'static str {
        solidcraft_engine::find_command("form.prototype.create").map_or("edit", |spec| spec.icon)
    }

    fn card_rows(&self, app: &mut SolveApp, ui: &mut egui::Ui) {
        crate::forms_prototype::card_rows(app, ui);
    }

    // The Form's background jobs add rows on their own, under a pointer already on Finish.
    fn card_fills_column(&self) -> bool {
        true
    }

    fn card_actions(&self, app: &SolveApp) -> (String, String) {
        (tr!(app, "cmd.form.prototype.close").to_owned(), tr!(app, "forms.prototype.finish").to_owned())
    }

    fn card_handles(&self) -> (&'static str, &'static str) {
        ("forms_cancel", "forms_finish")
    }

    fn cancel(&self, app: &mut SolveApp) {
        crate::forms_prototype::cancel_from_card(app);
    }

    fn finish(&self, app: &mut SolveApp, ctx: &egui::Context) {
        crate::forms_prototype::finish_from_card(app, ctx);
    }
}

/// Every environment, in the order the open one is looked for: a sketch opened inside Assemble
/// mode shows SKETCH, and a 3D sketch 3D SKETCH.
pub(crate) static ENVIRONMENTS: &[&dyn ContextualEnvironment] = &[&Sketch3d, &Sketch, &Assemble, &Form];

/// The environment open in the design and view shown, if any.
pub(crate) fn open(app: &SolveApp) -> Option<&'static dyn ContextualEnvironment> {
    ENVIRONMENTS.iter().copied().find(|env| env.open(app))
}

/// The environment holding ribbon context `context` (`sketch:12`, `assemble`), if any.
pub(crate) fn of_context(context: &str) -> Option<&'static dyn ContextualEnvironment> {
    let key = context.split(':').next().unwrap_or_default();
    ENVIRONMENTS.iter().copied().find(|env| env.context_key() == key)
}

/// The environment whose rows fill the shared options card now (Assemble, Form), if any.
pub(crate) fn card_env(app: &SolveApp) -> Option<&'static dyn ContextualEnvironment> {
    ENVIRONMENTS.iter().copied().find(|env| env.card_title(app).is_some())
}

/// The shared options card's heading for [`card_env`]: its title and icon.
pub(crate) fn card_presentation(app: &SolveApp) -> Option<crate::panel_runtime::PanelPresentation> {
    let env = card_env(app)?;
    Some(crate::panel_runtime::PanelPresentation {
        title: env.card_title(app)?,
        icon: env.card_icon().into(),
        status: None,
        attention: false,
        actions: Vec::new(),
        menu_heading: None,
    })
}

/// Draw [`card_env`]'s card body: its rows, and Cancel and Finish at the foot, the one layout
/// every environment's card shares (`ui_kit::Panel::environment_card`). `false` when no
/// environment fills the card.
pub(crate) fn show_card(app: &mut SolveApp, ui: &mut egui::Ui) -> bool {
    let Some(env) = card_env(app) else { return false };
    let (cancel, finish) = env.card_actions(app);
    let ctx = ui.ctx().clone();
    let (cancelled, finished) = crate::ui_kit::scope(ui, |ui| {
        let top = ui.cursor().top();
        let (cancel, finish, height) =
            crate::ui_kit::Panel::environment_card(ui, "environment_card_footer", &cancel, &finish, |ui| env.card_rows(app, ui));
        crate::panel_runtime::report_content_extent(ui, top, height, false);
        let (cancel_handle, finish_handle) = env.card_handles();
        crate::scenario::publish_handle(cancel_handle, cancel.rect.center());
        crate::scenario::publish_handle(finish_handle, finish.rect.center());
        (cancel.clicked(), finish.clicked())
    });
    if finished {
        env.finish(app, &ctx);
    } else if cancelled {
        env.cancel(app);
    }
    true
}

/// Whether `tab` is an environment's contextual tab (SKETCH, 3D SKETCH, ASSEMBLE MODE).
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
