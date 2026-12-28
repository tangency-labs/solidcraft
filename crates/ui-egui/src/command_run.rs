//! Starting a command by its id, for every input that can: a keyboard shortcut (`keymap::press`), a
//! 3D mouse or pen button set to a command (`space_mouse::run_button_job`) and a helper app on the
//! navigation bridge ([`run_by_id`]). They share one check for "can it start", the toolbar button's
//! own ([`can_start`]), and one way to start it ([`run`]).

use crate::SolveApp;

/// What asks for the command. It decides only what a second press of the running tool does and
/// whether a sketch family's main button remembers the variant started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    /// As a click on a toolbar button of the command's own: the running tool ends while clicks do
    /// that (`ribbon_click_ends_tool`), and the family's main button keeps the variant it remembers.
    Button,
    /// A keyboard shortcut: the running tool ends while shortcuts do that (`shortcut_again_ends_tool`).
    Shortcut,
    /// A button of a device set to the command in Preferences: it starts the command each time.
    DeviceKey,
}

/// Whether a click on the toolbar button of command `id` would start it now. A planned command
/// starts only where its button opens something, as Base View's does in Drawing; an id SolidCraft
/// does not know never does.
pub fn can_start(app: &SolveApp, id: &str) -> bool {
    solidcraft_engine::find_command(id).is_some_and(|command| {
        !crate::toolbar::coming_soon(app, command) && crate::toolbar::can_start(app, &crate::render_workspace::interactive_command_info(app, command))
    })
}

/// The commands of `watched` that would not start now ([`can_start`]), in the order given. A helper
/// app names the commands on its keys and greys these; [`run_by_id`] refuses them.
pub fn cannot_start<'a>(app: &SolveApp, watched: &'a [String]) -> Vec<&'a str> {
    watched.iter().map(String::as_str).filter(|id| !can_start(app, id)).collect()
}

/// Starts command `id`, or ends it when it is the tool, dialog or window that is open and `source`
/// ends it. Refused where [`can_start`] is false. Returns whether it started or ended the command; a
/// command that then finds it cannot go on says so in the status bar.
pub(crate) fn run(app: &mut SolveApp, id: &str, source: Source) -> bool {
    if !can_start(app, id) {
        return false;
    }
    let ends = match source {
        Source::Button => app.preferences.ribbon_click_ends_tool,
        Source::Shortcut => app.preferences.shortcut_again_ends_tool,
        Source::DeviceKey => false,
    };
    if ends && crate::toolbar::end_running_command(app, id) {
        return true;
    }
    match source {
        Source::Button => app.start_pinned(id, None),
        Source::Shortcut | Source::DeviceKey => app.start(id),
    }
    true
}

/// Whether an input from outside the window's own keyboard and mouse may act now: only where the
/// keyboard shortcuts would work (`toolbar::shortcuts`), so nothing happens in the background, with
/// a picker, Preferences or a menu open, or while a field takes the keyboard. `focused`: whether the
/// window is in front.
pub fn input_free(app: &SolveApp, ctx: &egui::Context, focused: bool) -> bool {
    focused
        && !app.prefs_window.shell.open
        && app.space_mouse.calibrating.is_none()
        && !app.home.open
        && !app.file_picker_busy()
        && !app.file_load_holds()
        // The keyboard shortcuts wait for a report draft too (`SolveApp::logic`).
        && app.issue_report.draft.is_none()
        && !crate::keymap::capturing(app)
        && !(egui::Popup::is_any_open(ctx) || crate::ui_kit::Menu::any_open(ctx))
        && !ctx.egui_wants_keyboard_input()
        && !crate::dim_view::editing()
        && !crate::dialogs_save_mesh::popup_open(ctx)
        && crate::toolbar::design_shown(app)
}

/// Runs the command a helper app names by its id, as a click on its toolbar button does
/// ([`Source::Button`]). Nothing runs where [`input_free`] is false, behind a modal card such as
/// "Save changes?", or once a command run earlier in the frame has opened a menu. Returns whether it
/// started or ended the command.
pub fn run_by_id(app: &mut SolveApp, ctx: &egui::Context, id: &str) -> bool {
    // `input_free` sees a menu once it is drawn; one opened this frame is only in the app's state.
    let menu = app.viewport.context_menu.is_some();
    if menu || crate::ui_kit::Container::modal_input_blocked(ctx) || !input_free(app, ctx, ctx.input(|i| i.focused)) {
        return false;
    }
    run(app, id, Source::Button)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Services;
    use crate::space_mouse::{ButtonJob, job_runs_now};
    use solidcraft_engine::Session;

    fn window(focused: bool) -> egui::Context {
        let ctx = crate::fonts::test_context();
        let mut output = ctx.run_ui(egui::RawInput { focused, ..Default::default() }, |_| {});
        output.textures_delta.clear();
        ctx
    }

    fn app() -> SolveApp {
        let mut app = SolveApp::new(Session::default(), Services::default());
        app.home.open = false;
        app
    }

    /// Of the commands a helper app names, the ones that would not start now: the sketch tools
    /// without a sketch, an id SolidCraft does not know and a planned command; not one that can
    /// start, also when no ribbon shows it.
    #[test]
    fn the_commands_not_running_now_are_the_named_ones_a_key_would_not_run() {
        let app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        let specs = solidcraft_engine::command_specs();
        let off_ribbon = |command: &&solidcraft_engine::CommandSpec| command.tab.is_empty() && crate::workspace::destination(command).is_none();
        let hidden_runs = specs.iter().find(|c| off_ribbon(c) && c.planned.is_none() && can_start(&app, c.id)).map(|c| c.id);
        let planned = specs.iter().find(|c| c.planned.is_some()).map(|c| c.id);
        let mut watched: Vec<String> = ["sketch.line", "edit.undo", "no.such.command", "sketch.line"].map(String::from).to_vec();
        watched.extend(hidden_runs.into_iter().chain(planned).map(String::from));
        let off = cannot_start(&app, &watched);
        let mut want = vec!["sketch.line", "no.such.command", "sketch.line"];
        want.extend(planned);
        assert_eq!(off, want, "in the order named, each as often as named");
        for id in off.iter().filter(|id| solidcraft_engine::find_command(id).is_some_and(|c| c.planned.is_none())) {
            assert!(!job_runs_now(&app, &ButtonJob::Command((*id).into())), "{id}: a key would not run it either");
        }
        assert!(cannot_start(&app, &[]).is_empty());
    }

    /// A planned drawing tool whose button opens its options runs in Drawing, so its key is not grey
    /// there; in Design it is.
    #[test]
    fn a_planned_command_runs_where_its_button_opens_something() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let planned: Vec<String> = ["drawing.view.base.planned", "drawing.update.planned"].map(String::from).into();
        let job = ButtonJob::Command(planned[0].clone());
        assert_eq!(cannot_start(&h.app, &planned), ["drawing.view.base.planned", "drawing.update.planned"]);
        assert!(!job_runs_now(&h.app, &job), "a mapped key does nothing either");
        assert!(!run_by_id(&mut h.app, &window(true), &planned[0]));
        h.app.run("solid.box", serde_json::json!({"length":40,"width":20,"height":10})).unwrap();
        crate::drawing_workspace::enter(&mut h.app, true).unwrap();
        h.app.run("drawing.create", serde_json::json!({})).unwrap();
        assert!(cannot_start(&h.app, &planned).is_empty());
        assert!(run_by_id(&mut h.app, &window(true), &planned[0]));
        assert!(crate::drawing_workspace::placing_view(&h.app), "its options opened");
        assert!(crate::drawing_workspace::close_panel(&mut h.app) && !crate::drawing_workspace::placing_view(&h.app));
        assert!(job_runs_now(&h.app, &job));
        crate::space_mouse::run_button_job(&mut h.app, &job, egui::Modifiers::NONE, &mut egui::RawInput::default());
        assert!(crate::drawing_workspace::placing_view(&h.app), "a mapped key opens them too");
        assert!(crate::drawing_workspace::close_panel(&mut h.app));
        h.app.keymap.custom.insert(planned[0].clone(), vec!["F7".into()]);
        crate::keymap::press(&mut h.app, "F7", false);
        assert!(crate::drawing_workspace::placing_view(&h.app), "and so does a shortcut");
    }

    /// Running a variant of a sketch tool by its id leaves the one the family's main button starts, as a
    /// toolbar button of its own does.
    #[test]
    fn a_variant_run_by_id_leaves_the_familys_main_button_alone() {
        let ctx = window(true);
        let mut app = app();
        app.run("sketch.create", serde_json::json!({"plane": "XY"})).unwrap();
        app.preferences.sketch_variants.remember("sketch.rectangle.three_point");
        assert!(run_by_id(&mut app, &ctx, "sketch.rectangle.center"));
        assert_eq!(app.tool.as_ref().map(|tool| tool.cmd), Some("sketch.rectangle.center"));
        assert_eq!(app.preferences.sketch_variants.resolve("sketch.rectangle.two_point"), "sketch.rectangle.three_point");
    }

    /// Of two commands run in one frame, the second does nothing when the first opened a menu, though
    /// the menu is not drawn yet.
    #[test]
    fn a_menu_opened_by_a_command_run_by_id_stops_the_next_one() {
        let ctx = window(true);
        let mut app = app();
        app.run("sketch.create", serde_json::json!({"plane": "XY"})).unwrap();
        assert!(run_by_id(&mut app, &ctx, "document.units"));
        assert!(app.viewport.context_menu.is_some());
        assert!(!run_by_id(&mut app, &ctx, "sketch.line") && app.tool.is_none());
        app.viewport.context_menu = None;
        assert!(run_by_id(&mut app, &ctx, "sketch.line"));
    }

    /// A helper app's `run` does what a click on the command's button does: it starts the command, and
    /// ends it when it is the one running, unless clicks don't. A grey button's command, an unknown id
    /// and a place where where no input may act run nothing.
    #[test]
    fn a_command_run_by_id_does_what_its_button_does() {
        let ctx = window(true);
        let mut app = app();
        assert!(!run_by_id(&mut app, &ctx, "sketch.line"), "no sketch is open");
        assert!(!run_by_id(&mut app, &ctx, "no.such.command"));
        app.run("sketch.create", serde_json::json!({"plane": "XY"})).unwrap();
        for blocked in [
            (|app, on| app.prefs_window.shell.open = on) as fn(&mut SolveApp, bool),
            |app, on| app.home.open = on,
            |app, on| app.issue_report.draft = on.then(|| crate::issue_report::draft_for(app, None, None)),
        ] {
            blocked(&mut app, true);
            assert!(!run_by_id(&mut app, &ctx, "sketch.line") && app.tool.is_none());
            blocked(&mut app, false);
        }
        assert!(!run_by_id(&mut app, &window(false), "sketch.line") && app.tool.is_none(), "in the background");
        assert!(run_by_id(&mut app, &ctx, "sketch.line"));
        assert_eq!(app.tool.as_ref().map(|tool| tool.cmd), Some("sketch.line"));
        assert!(run_by_id(&mut app, &ctx, "sketch.line") && app.tool.is_none(), "the second press ends it");
        app.preferences.ribbon_click_ends_tool = false;
        assert!(run_by_id(&mut app, &ctx, "sketch.line") && run_by_id(&mut app, &ctx, "sketch.line"));
        assert!(app.tool.is_some(), "clicks start it again, so a press does");
    }

    /// While a text field or a modal card has the keyboard, a helper app's `run` does nothing.
    #[test]
    fn a_command_run_by_id_waits_for_no_text_field_or_modal_card() {
        let ctx = window(true);
        let mut app = app();
        app.run("sketch.create", serde_json::json!({"plane": "XY"})).unwrap();
        let mut text = String::new();
        for _ in 0..2 {
            ctx.run_ui(egui::RawInput { focused: true, ..Default::default() }, |ui| ui.text_edit_singleline(&mut text).request_focus())
                .textures_delta
                .clear();
        }
        assert!(ctx.egui_wants_keyboard_input());
        assert!(!run_by_id(&mut app, &ctx, "sketch.line") && app.tool.is_none(), "a text field");
        let ctx = window(true);
        for _ in 0..2 {
            ctx.run_ui(egui::RawInput { focused: true, ..Default::default() }, |ui| {
                egui::Modal::new(egui::Id::unique("card")).show(ui.ctx(), |ui| ui.label("Save changes?"));
            })
            .textures_delta
            .clear();
        }
        assert!(!run_by_id(&mut app, &ctx, "sketch.line") && app.tool.is_none(), "a modal card");
        assert!(run_by_id(&mut app, &window(true), "sketch.line"));
    }

    /// The same command from each input: a device key starts it again, a shortcut and a helper app end
    /// it on the second press only while their own preference says so, and none starts a grey one.
    #[test]
    fn every_input_starts_a_command_and_keeps_its_own_second_press() {
        let mut app = app();
        for source in [Source::Button, Source::Shortcut, Source::DeviceKey] {
            assert!(!run(&mut app, "sketch.line", source) && app.tool.is_none(), "{source:?}: no sketch is open");
        }
        app.run("sketch.create", serde_json::json!({"plane": "XY"})).unwrap();
        for (source, clicks_end, shortcuts_end, ends) in [
            (Source::Button, true, false, true),
            (Source::Button, false, true, false),
            (Source::Shortcut, false, true, true),
            (Source::Shortcut, true, false, false),
            (Source::DeviceKey, true, true, false),
        ] {
            app.preferences.ribbon_click_ends_tool = clicks_end;
            app.preferences.shortcut_again_ends_tool = shortcuts_end;
            app.tool = None;
            assert!(run(&mut app, "sketch.line", source));
            assert_eq!(app.tool.as_ref().map(|tool| tool.cmd), Some("sketch.line"), "{source:?}");
            assert!(run(&mut app, "sketch.line", source));
            assert_eq!(app.tool.is_none(), ends, "{source:?}");
        }
    }

    /// Turning the 3D mouse off stops its buttons, not the commands a helper app names.
    #[test]
    fn a_command_run_by_id_does_not_need_the_3d_mouse_on() {
        let ctx = window(true);
        let mut app = app();
        app.run("sketch.create", serde_json::json!({"plane": "XY"})).unwrap();
        app.preferences.space_mouse_enabled = false;
        assert!(!crate::space_mouse::buttons_active(&app, &ctx, true));
        assert!(run_by_id(&mut app, &ctx, "sketch.line"));
        assert_eq!(app.tool.as_ref().map(|tool| tool.cmd), Some("sketch.line"));
    }
}
