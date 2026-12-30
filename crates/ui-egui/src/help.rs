//! The Help menu (the ? button on the application bar): Documentation (the online book), About
//! SolidCraft (version, commit, build date, licences, attributions, fonts), the keyboard shortcuts
//! (read only), Messages (every status message of the run, #2763), and Report an Issue, which
//! opens a local editable report draft.

use crate::SolveApp;
use crate::ui_kit;
use crate::ui_kit::BackingTooltipExt as _;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
static BUILD: std::sync::OnceLock<(&'static str, &'static str)> = std::sync::OnceLock::new();

/// Records the running program's commit (short, with `+` when its tree had changes) and its UTC
/// build date (`YYYY-MM-DD`). The program stamps both in its own build script and calls this when
/// it starts, so a new commit rebuilds the program and not this crate. The first call wins.
pub fn set_build(commit: &'static str, date: &'static str) {
    let _ = BUILD.set((commit, date));
}

/// The commit [`set_build`] recorded: `"unknown"` without Git, or before a program set it (tests).
pub fn commit() -> &'static str {
    BUILD.get().map_or("unknown", |build| build.0)
}

/// The build date [`set_build`] recorded, `"unknown"` like [`commit`].
pub fn build_date() -> &'static str {
    BUILD.get().map_or("unknown", |build| build.1)
}
/// The user and developer guide (docs/book, published by .github/workflows/pages.yml).
pub const DOCS_URL: &str = "https://docs.solidcraft.io/";
const ATTRIBUTION: &str = include_str!(concat!(env!("OUT_DIR"), "/package-inputs/ATTRIBUTION.md"));
/// ATTRIBUTION.md as Markdown, parsed once: its tables run to a thousand rows (#7776).
static ATTRIBUTION_BLOCKS: std::sync::LazyLock<Vec<crate::update::Block>> = std::sync::LazyLock::new(|| crate::update::parse_markdown(ATTRIBUTION));
use solidcraft_engine::cmd::formats::info;
use solidcraft_engine::io::formats::{FORMATS, Gap, IN_BROWSER};
use solidcraft_engine::licences;
use solidcraft_engine::schema::formats::{Becomes, FormatInfo, WriteOf};

#[derive(Default)]
pub struct HelpState {
    pub menu: bool,
    pub about: bool,
    /// About is about to show its file formats: they are unfolded in the next frame.
    pub formats: bool,
    /// Connect AI assistants, while its window is open.
    pub connect: Option<ConnectView>,
    /// The GPU the window renders with (set by the host).
    pub gpu: Option<String>,
}

/// One line per fact, for bug reports.
pub fn diagnostics(app: &SolveApp) -> String {
    diagnostics_for_session(app.viewport.gpu.is_some(), app.help.gpu.as_deref(), app.custom_titlebar, &app.policy, &app.session)
}

/// [`diagnostics`] for a specific design session (including a background tab).
pub(crate) fn diagnostics_for_session(
    has_gpu: bool,
    gpu: Option<&str>,
    custom_titlebar: bool,
    policy: &crate::policy::Policy,
    session: &solidcraft_engine::Session,
) -> String {
    let renderer = if has_gpu { "GPU" } else { "CPU" };
    let count = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    format!(
        "SolidCraft {VERSION} ({}, built {})\nOS: {} {}\nRenderer: {renderer}{}\n{}\nWindow: {}\nDesign: {} ({}, {}){}",
        commit(),
        build_date(),
        std::env::consts::OS,
        std::env::consts::ARCH,
        gpu.map(|g| format!(", {g}")).unwrap_or_default(),
        session.doc.runs_on.run(solidcraft_kernel::kernel_route).line(),
        if custom_titlebar { "custom title bar" } else { "system title bar" },
        session.doc.name,
        count(session.doc.features.len(), "feature", "features"),
        count(crate::open_meshing::session_world(session).bodies.len(), "body", "bodies"),
        policy_line_for(policy),
    )
}

/// The diagnostics' Policy line while an organization's policy is set: what it locks, not its name.
fn policy_line_for(policy: &crate::policy::Policy) -> String {
    if !policy.managed() {
        return String::new();
    }
    let locked = policy.locked();
    format!("\nPolicy: managed; locks {}", if locked.is_empty() { "nothing".to_string() } else { locked.join(", ") })
}

/// Whether this build has a Help menu item at all: Install solidcraft-cli command is macOS only,
/// and the Mac App Store build has no Check for Updates (the store updates it,
/// [`crate::update::STORE_BUILD`]).
pub fn listed(item: &str) -> bool {
    match item {
        "install_cli" => cfg!(target_os = "macos"),
        "updates" => !crate::update::STORE_BUILD,
        _ => true,
    }
}

/// Whether a Help menu item can run now: behind an open bug report, the items that open a
/// window would cover it (#7188). Report an Issue… shows the report.
pub fn available(app: &SolveApp, item: &str) -> bool {
    if item == "updates" && crate::update::STORE_BUILD {
        return false;
    }
    app.issue_report.draft.is_none() || !matches!(item, "about" | "shortcuts" | "messages" | "crashes" | "connect" | "updates")
}

/// Run a Help menu item: `docs`, `about`, `updates`, `version` (the release notes), `shortcuts`, `messages`, `report`, `crashes`,
/// `connect`, `install_cli` (macOS).
pub fn run(app: &mut SolveApp, ctx: &egui::Context, item: &str) {
    app.help.menu = false;
    if !available(app, item) {
        return;
    }
    match item {
        "docs" => ctx.open_url(egui::OpenUrl::new_tab(DOCS_URL)),
        "about" => app.help.about = true,
        "version" => {
            ctx.open_url(egui::OpenUrl::new_tab(crate::update::release_notes_url(crate::update::current_version(), crate::update::release_build())))
        }
        "updates" => crate::update::check_now(app, ctx),
        "shortcuts" => {
            app.keymap.open = true;
        }
        "crashes" => crate::crash_ui::open(app),
        "connect" => app.help.connect = Some(connect_view(None)),
        "install_cli" => {
            let (msg, error) = crate::cli_link::install_from_menu();
            app.set_status(msg, error);
        }
        "messages" => app.messages.open = true,
        id if crate::links::by_id(id).is_some() => {
            crate::links::run(ctx, id);
        }
        "report" => {
            let dialog = app.dialog.clone();
            let error = dialog.as_ref().and_then(|d| d.error.clone()).or_else(|| app.preview.error.clone());
            crate::issue_report::begin(app, ctx, dialog.as_ref(), error.as_deref());
        }
        _ => {}
    }
}

/// The Connect AI assistants window: the assistants found when it opened, each with its state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ConnectView {
    /// The `solidcraft-cli` written into the assistants' files, or why there is none.
    pub cli: Option<String>,
    pub problem: Option<String>,
    pub assistants: Vec<solidcraft_engine::agent_setup::Assistant>,
    /// What the last Connect did, and whether it failed.
    pub result: Option<(String, bool)>,
}

/// The `solidcraft-cli` beside this program, as the path to write into an assistant's settings.
#[cfg(not(target_arch = "wasm32"))]
fn lasting_cli() -> Result<String, String> {
    use solidcraft_engine::agent_setup as setup;
    let cli = crate::agent_chat::find_cli()
        .ok_or_else(|| "solidcraft-cli was not found next to SolidCraft; run `solidcraft-cli mcp setup` from a terminal.".to_owned())?;
    let cli = setup::plain_path(&cli.canonicalize().unwrap_or(cli));
    setup::lasting_cli(&cli).ok_or_else(|| setup::NO_LASTING_CLI.to_owned())
}

#[cfg(target_arch = "wasm32")]
fn lasting_cli() -> Result<String, String> {
    Err("Connecting AI assistants needs the desktop app.".into())
}

/// Look for the assistants on this computer now (the same detection as the start-up
/// registration and `solidcraft-cli mcp setup`), writing nothing.
fn connect_view(result: Option<(String, bool)>) -> ConnectView {
    use solidcraft_engine::agent_setup as setup;
    match lasting_cli() {
        Ok(cli) => {
            let assistants = setup::assistants(&setup::Env::from_process(), &cli);
            ConnectView { cli: Some(cli), problem: None, assistants, result }
        }
        Err(problem) => ConnectView { cli: None, problem: Some(problem), assistants: Vec::new(), result },
    }
}

/// Add the `solidcraft` server to one assistant, then look again so every row is current.
fn connect_one(view: &ConnectView, client: &'static str, file: &std::path::Path) -> ConnectView {
    use solidcraft_engine::agent_setup as setup;
    let name = crate::ai_connect::client_name(client);
    let result = match &view.cli {
        Some(cli) => match setup::connect(&setup::Env::from_process(), cli, client, file) {
            Ok(()) => (tr!("help.connect_done", name = name).to_string(), false),
            Err(e) => (format!("{name}: {e}"), true),
        },
        None => (view.problem.clone().unwrap_or_default(), true),
    };
    connect_view(Some(result))
}

fn state_label(state: &solidcraft_engine::agent_setup::State) -> String {
    use solidcraft_engine::agent_setup::State;
    match state {
        State::Connected => tr!("help.connect_state_connected").to_string(),
        State::NotConnected => tr!("help.connect_state_not_connected").to_string(),
        State::Outdated => tr!("help.connect_state_outdated").to_string(),
        State::Custom => tr!("help.connect_state_custom").to_string(),
        State::Unreadable(_) => tr!("help.connect_state_unreadable").to_string(),
    }
}

/// The Connect AI assistants window.
fn connect(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(view) = app.help.connect.clone() else {
        return;
    };
    let mut picked: Option<(&'static str, std::path::PathBuf)> = None;
    let (closed, action) =
        ui_kit::Window::new(egui::Id::unique("sc_connect_assistants"), "help", solidcraft_ui_text::tr_label("Connect AI assistants"))
            .cards(2.0)
            .actions("", "ui.close", None)
            .show(ctx, true, |ui| {
                if let Some(problem) = &view.problem {
                    ui_kit::text(ui, problem, ui_kit::Text::Error("connect_problem"));
                    return;
                }
                ui_kit::text(ui, tr!("help.connect_found_note"), ui_kit::Text::Note("connect_note"));
                let columns = [
                    ui_kit::Column::new(tr!("help.connect_assistant"), 1.0).flex(),
                    ui_kit::Column::new(tr!("help.connect_state"), 1.0).flex(),
                    ui_kit::Column::new("", 1.0).flex(),
                ];
                ui_kit::table_fitted(ui, "connect_assistants", &columns, tr!("help.connect_none"), |ui, table| {
                    table.headers(ui, |_, _| false);
                    for (i, a) in view.assistants.iter().enumerate() {
                        let name = crate::ai_connect::client_name(a.client);
                        let path = a.file.display().to_string();
                        table.row(ui, &i.to_string(), false, |row| {
                            row.cell(|ui| ui_kit::text(ui, name, ui_kit::Text::Cell).backing_on_hover_text(&path));
                            let state = state_label(&a.state);
                            row.cell(|ui| {
                                let r = ui_kit::text(ui, &state, ui_kit::Text::Cell);
                                if let solidcraft_engine::agent_setup::State::Unreadable(why) = &a.state {
                                    r.backing_on_hover_text(why);
                                }
                            });
                            row.cell(|ui| {
                                if a.state.connectable() {
                                    let b = ui_kit::button(ui, tr!("help.connect_action"), ui_kit::Button::Normal).backing_on_hover_text(&path);
                                    crate::scenario::publish_target(&format!("connect:{}:{i}", a.client), b.rect);
                                    if b.clicked() {
                                        picked = Some((a.client, a.file.clone()));
                                    }
                                }
                            });
                        });
                    }
                });
                if let Some((said, error)) = &view.result {
                    ui_kit::text(
                        ui,
                        said,
                        if *error { ui_kit::Text::Error("connect_result") } else { ui_kit::Text::Report("connect_result", false) },
                    );
                }
                if let Some(cli) = &view.cli {
                    ui.add_space(solidcraft_theme::Tokens::get().space_8);
                    ui_kit::text(ui, tr!("help.connect_other"), ui_kit::Text::Heading("connect_other"));
                    ui_kit::text(ui, tr!("help.connect_other_note"), ui_kit::Text::Note("connect_other_note"));
                    let snippet = solidcraft_engine::agent_setup::snippet(cli);
                    ui_kit::read_only_text(ui, &snippet);
                    let copy = ui_kit::button(ui, tr!("ui.copy"), ui_kit::Button::Normal);
                    crate::scenario::publish_target("connect:copy_snippet", copy.rect);
                    if copy.clicked() {
                        ctx.copy_text(snippet);
                    }
                }
            });
    if let Some((client, file)) = picked {
        app.help.connect = Some(connect_one(&view, client, &file));
    }
    if closed || action == ui_kit::Action::Cancel {
        app.help.connect = None;
    }
}

/// The Help menu under the ? button, and the About window.
pub fn show(app: &mut SolveApp, ctx: &egui::Context, anchor: egui::Pos2) {
    if app.help.menu {
        use crate::ui_kit::{Item, Menu, MenuAnchor};
        let mut items = Vec::new();
        for (id, label, icon) in [
            ("docs", "Documentation", "library"),
            ("about", "About SolidCraft", "help"),
            ("updates", tr!("update.check_for_updates"), "update"),
            ("shortcuts", "Keyboard Shortcuts", "list"),
            ("messages", "Messages…", "list"),
            ("report", "Report an Issue…", "bug_report"),
            ("crashes", "Crash Reports…", "status_error"),
            ("connect", "Connect AI assistants…", "settings"),
            ("install_cli", "Install solidcraft-cli command", "settings"),
        ]
        .into_iter()
        .filter(|(id, ..)| listed(id))
        {
            items.push(Item::action(id, label, icon).on_if(available(app, id)));
            if id == "about" && app.header.version == crate::toolbar::VersionPlace::HelpMenu {
                let label = tr!("help.version", version = crate::update::current_version());
                items.push(Item::action("version", &label, "update"));
            }
        }
        items.push(Item::sep());
        items.extend(crate::links::LINKS.iter().map(|link| Item::action(link.id, solidcraft_ui_text::tr_by_id(link.menu), link.icon)));
        let plugins = crate::plugin_slots::items(app, crate::plugin_slots::Slot::Menu("Help"));
        if !plugins.is_empty() {
            items.push(Item::sep());
        }
        items.extend(plugins.iter().map(|entry| Item::action(&entry.command, &entry.label, &entry.icon)));
        let just_opened = ctx.data(|d| d.get_temp::<bool>(egui::Id::unique("sc_help_opened")).unwrap_or(false));
        let out = Menu::popup(ctx, egui::Id::unique("sc_help_menu"), MenuAnchor::Point(anchor), &items, just_opened);
        if out.close {
            app.help.menu = false;
        }
        if let Some(picked) = out.picked {
            if plugins.iter().any(|entry| entry.command == picked.id) {
                crate::plugin_slots::begin(app, &picked.id);
            } else {
                run(app, ctx, &picked.id);
            }
        }
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique("sc_help_opened"), false));
    }
    about(app, ctx);
    connect(app, ctx);
    crate::crash_ui::show(app, ctx);
    crate::messages::show(app, ctx);
}

/// SolidCraft's own licences in About: each section's id, its title's message id and its text.
const LICENCES: [(&str, &str, fn() -> solidcraft_engine::Result<&'static str>); 3] =
    [("notice", "help.notice", licences::notice), ("mit", "help.mit", licences::license_mit), ("apache", "help.apache", licences::license_apache)];

/// A licence text, or why it can't be read.
fn text_or_error(text: solidcraft_engine::Result<&'static str>) -> std::borrow::Cow<'static, str> {
    text.map_or_else(|e| e.to_string().into(), Into::into)
}

fn about(app: &mut SolveApp, ctx: &egui::Context) {
    if !app.help.about {
        return;
    }
    let (closed, action) = ui_kit::Window::new(egui::Id::unique("sc_about"), "help", solidcraft_ui_text::tr_label("About SolidCraft"))
        .cards(2.0)
        .actions("", "ui.close", None)
        .show(ctx, true, |ui| {
            ui_kit::text(ui, &tr!("help.build", version = VERSION, commit = commit(), date = build_date()), ui_kit::Text::Report("version", false));
            ui_kit::text(
                ui,
                solidcraft_ui_text::tr_label("Open-source parametric 3D CAD in Rust. Licensed MIT OR Apache-2.0."),
                ui_kit::Text::Note("description"),
            );
            crate::policy::note(app, ui, "about:managed");
            ui.horizontal(|ui| {
                for link in crate::links::LINKS {
                    let button = ui_kit::button(ui, solidcraft_ui_text::tr_by_id(link.label), ui_kit::Button::Normal).backing_on_hover_text(link.url);
                    crate::scenario::publish_target(&format!("about:{}", link.id), button.rect);
                    if button.clicked() {
                        crate::links::run(ui.ctx(), link.id);
                    }
                }
            });
            let copy = ui_kit::button(ui, solidcraft_ui_text::tr_label("Copy diagnostic information"), ui_kit::Button::Normal);
            crate::scenario::publish_target("about:copy_diagnostics", copy.rect);
            if copy.clicked() {
                ctx.copy_text(diagnostics(app));
            }
            egui::ScrollArea::vertical().max_height(solidcraft_theme::Tokens::get().control_height * 15.0).show(ui, |ui| {
                let formats = egui::Id::unique("sc_about_formats");
                if std::mem::take(&mut app.help.formats) {
                    ui.data_mut(|d| d.insert_persisted(formats, true));
                }
                ui_kit::section_with_key(ui, formats, tr!("help.formats"), false, |ui| file_formats(app, ui, IN_BROWSER));
                ui_kit::section(ui, "attributions", tr!("help.attributions"), false, |ui| {
                    crate::update::markdown_blocks(ui, &ATTRIBUTION_BLOCKS, &solidcraft_theme::Tokens::get());
                });
                ui_kit::section(ui, "fonts", tr!("help.fonts"), false, |ui| {
                    ui_kit::text(ui, tr!("help.font_details"), ui_kit::Text::Report("fonts", false));
                });
                ui_kit::section(ui, "licences", tr!("help.licences"), false, |ui| {
                    // Indented, so the licences read as the children of Licences (#14388).
                    ui.spacing_mut().indent = solidcraft_theme::Tokens::get().space_14;
                    ui.indent("licence_list", |ui| {
                        for (id, title, text) in LICENCES {
                            ui_kit::section(ui, id, solidcraft_ui_text::tr_by_id(title), false, |ui| {
                                ui_kit::text(ui, &text_or_error(text()), ui_kit::Text::Report(id, false));
                            });
                        }
                        ui_kit::section(ui, "third_party", tr!("help.third_party"), false, |ui| {
                            if ui_kit::button(ui, solidcraft_ui_text::tr_label("Copy all licences"), ui_kit::Button::Normal).clicked() {
                                // A text that can't be read is reported, and the clipboard keeps what it held.
                                match licences::all() {
                                    Ok(text) => ctx.copy_text(text),
                                    Err(e) => app.set_status(e.to_string(), true),
                                }
                            }
                            ui_kit::text_lines(ui, "sc_third_party", &text_or_error(licences::third_party()));
                        });
                    });
                });
            });
        });
    if closed || action == ui_kit::Action::Cancel {
        app.help.about = false;
    }
}

/// Opens About with its file formats unfolded: what File Formats does when a person starts it.
pub fn show_formats(app: &mut SolveApp) {
    if available(app, "about") {
        app.help.about = true;
        app.help.formats = true;
    }
}

/// The files this build opens and writes, one row a format with the endings of its files below it,
/// from the registry the commands use (`engine.formats`), so it needs no network. What a browser
/// leaves out follows below the table.
fn file_formats(app: &SolveApp, ui: &mut egui::Ui, browser: bool) {
    let list: Vec<(FormatInfo, Option<Gap>)> = FORMATS.iter().map(|f| (info(f, browser), f.gap(browser))).collect();
    ui_kit::text(ui, tr!("help.formats.intro"), ui_kit::Text::Note("formats_intro"));
    let columns = [
        ui_kit::Column::new(tr!("help.formats.name"), 1.52).flex(),
        ui_kit::Column::new(tr!("help.formats.opens"), 1.79).flex(),
        ui_kit::Column::new(tr!("help.formats.writes"), 1.03).flex(),
    ];
    ui_kit::table_fitted(ui, "about_formats", &columns, "", |ui, table| {
        table.headers(ui, |_, _| false);
        for (format, _) in &list {
            table.row(ui, format.id, false, |row| {
                let read = format.read.as_ref().map(|read| opens_as(&read.becomes)).unwrap_or_default();
                let written = format.write.as_ref().map(|write| writes(write.of)).unwrap_or_default();
                row.cell(|ui| ui_kit::text(ui, solidcraft_ui_text::tr_label(format.label), ui_kit::Text::NameCell(false)));
                row.cell(|ui| ui_kit::text(ui, &read, ui_kit::Text::Cell));
                row.cell(|ui| ui_kit::text(ui, written, ui_kit::Text::Cell));
            });
            // Some have too many endings for a cell, and every one of them has to be read here.
            ui_kit::Table::row_note(ui, |ui| {
                ui_kit::text(ui, &dotted(&format.extensions), ui_kit::Text::Note(format.id));
            });
        }
    });
    for (format, gap) in &list {
        let name = solidcraft_ui_text::tr_label(format.label);
        let text = match gap {
            None => continue,
            Some(Gap::Unread) => tr!("help.formats.gap.unread", format = name),
            Some(Gap::PartsOnly) => tr!("help.formats.gap.parts_only", format = name),
            Some(Gap::Unwritten) => tr!("help.formats.gap.unwritten", format = name),
        };
        ui_kit::text(ui, &text, ui_kit::Text::Note(&format!("{}_gap", format.id)));
    }
    for (name, extensions) in solidcraft_engine::plugin::open_filters(&app.session) {
        ui_kit::text(ui, &tr!("help.formats.plugin", name = &name, files = &dotted(&extensions)), ui_kit::Text::Report("formats_plugin", false));
    }
    ui_kit::text(ui, tr!("help.formats.other"), ui_kit::Text::Note("formats_other"));
    // The web app runs no plugins.
    if !browser {
        ui_kit::text(ui, tr!("help.formats.plugins"), ui_kit::Text::Note("formats_plugins"));
    }
}

/// `.step, .stp`: the endings as they stand in a file name.
fn dotted(extensions: &[impl std::fmt::Display]) -> String {
    extensions.iter().map(|extension| format!(".{extension}")).collect::<Vec<_>>().join(", ")
}

/// What an opened file becomes, and what it can become instead.
fn opens_as(becomes: &[Becomes]) -> String {
    let name = |becomes: &Becomes| match becomes {
        Becomes::Design => tr!("help.formats.becomes.design"),
        Becomes::Drawing => tr!("help.formats.becomes.drawing"),
        Becomes::ExactBodies => tr!("help.formats.becomes.exact"),
        Becomes::Board => tr!("help.formats.becomes.board"),
        Becomes::MeshBodies => tr!("help.formats.becomes.mesh"),
        Becomes::PointCloud => tr!("help.formats.becomes.points"),
        Becomes::Sketch => tr!("help.formats.becomes.sketch"),
    };
    becomes.iter().map(name).collect::<Vec<_>>().join(" / ")
}

fn writes(of: WriteOf) -> &'static str {
    match of {
        WriteOf::Everything => tr!("help.formats.writes.everything"),
        WriteOf::Bodies => tr!("help.formats.writes.bodies"),
        WriteOf::Design => tr!("help.formats.writes.design"),
        WriteOf::View => tr!("help.formats.writes.view"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_attributions_read_as_formatted_text_not_raw_markdown() {
        use crate::update::{Block, Span};
        // #7776: every table line of ATTRIBUTION.md is a row, every `|---|` line marks a header,
        // and no `#`, `**` or `|` is left in what reads as running text.
        let lines: Vec<&str> = ATTRIBUTION.lines().map(str::trim).filter(|l| l.starts_with('|')).collect();
        let rules = lines.iter().filter(|l| l.chars().all(|c| matches!(c, '-' | ':' | '|' | ' '))).count();
        let rows: Vec<_> = ATTRIBUTION_BLOCKS.iter().filter(|b| matches!(b, Block::Row { .. })).collect();
        let headers = rows.iter().filter(|b| matches!(b, Block::Row { header: true, .. })).count();
        assert!(rows.len() > 500 && rules > 5, "{} rows, {rules} rules", rows.len());
        assert_eq!((rows.len(), headers), (lines.len() - rules, rules));
        assert!(ATTRIBUTION_BLOCKS.iter().any(|b| matches!(b, Block::Heading(s) if s == &[Span::Text("Attribution".into())])));
        for block in ATTRIBUTION_BLOCKS.iter() {
            if let Block::Paragraph(spans) | Block::Item(_, spans) = block {
                for span in spans {
                    if let Span::Text(t) = span {
                        assert!(!t.contains("**") && !t.starts_with('#') && !t.starts_with('|'), "{t}");
                    }
                }
            }
        }
    }

    fn painted(ctx: &egui::Context, draw: impl FnMut(&mut egui::Ui)) -> Vec<String> {
        laid_out(ctx, draw).into_iter().map(|(text, _)| text).collect()
    }

    /// Every text painted, and whether it was cut short to fit.
    fn laid_out(ctx: &egui::Context, draw: impl FnMut(&mut egui::Ui)) -> Vec<(String, bool)> {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1400.0))),
            time: Some(ctx.input(|i| i.time) + 1e-4),
            ..Default::default()
        };
        let mut output = ctx.run_ui(raw, draw);
        output.textures_delta.clear();
        output
            .shapes
            .iter()
            .filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some((t.galley.text().to_string(), t.galley.elided)) } else { None })
            .collect()
    }

    /// #36653: File Formats, started from the command search, shows its list in About, unfolded and
    /// in the app's language, also when the section was folded before.
    #[test]
    fn file_formats_opens_about_with_the_list_unfolded_in_the_apps_language() {
        let mut h = crate::scenario::Harness::new();
        h.call("ui.resize", serde_json::json!({"width": 1280, "height": 720}));
        h.app.home.open = false;
        for (language, section, exact) in [("en", "File formats", "Exact bodies"), ("de", "Dateiformate", "Exakte Körper")] {
            h.call("ui.prefs", serde_json::json!({"language": language}));
            h.app.help.about = true;
            h.frames(3);
            let heading = format!("dialog:section:{section}");
            assert!(solidcraft_ui_registry::rect_of(&heading).is_some(), "{language}: About has the section");
            assert!(h.widget(exact).is_none(), "{language}: folded until it is asked for");
            h.app.help.about = false;
            h.frames(2);
            h.app.start("engine.formats");
            h.frames(3);
            assert!(h.app.help.about, "{language}: About opens");
            assert!(h.widget("STEP").is_some() && h.widget(exact).is_some(), "{language}: the list is unfolded");
            h.step(&serde_json::json!({"click": {"handle": heading}})).unwrap();
            h.frames(2);
            assert!(h.widget(exact).is_none(), "{language}: it folds again");
            h.app.help.about = false;
            h.frames(2);
        }
    }

    /// The list has a row for every format the commands know, on the desktop and in a browser. Only
    /// the browser's says what needs the desktop app, and only the desktop's names plugins.
    #[test]
    fn the_format_list_says_what_a_browser_leaves_out() {
        let app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        for (language, needs_desktop, plugins) in
            [("en", "The desktop app", "Preferences › Plugins"), ("de", "Die Desktop-App", "Einstellungen › Erweiterungen")]
        {
            let _language = solidcraft_ui_text::scope(language);
            for browser in [false, true] {
                let ctx = egui::Context::default();
                let mut texts = Vec::new();
                for _ in 0..3 {
                    texts = painted(&ctx, |ui| file_formats(&app, ui, browser));
                }
                for format in FORMATS {
                    let label = solidcraft_ui_text::tr_label(format.label);
                    assert!(texts.iter().any(|t| t == label), "{language}, browser {browser}: no row for {label} in {texts:?}");
                }
                let notes: Vec<&String> = texts.iter().filter(|t| t.contains(needs_desktop)).collect();
                let named = ["STEP XML", "Creo", "Rhino"].map(|name| notes.iter().filter(|t| t.starts_with(&format!("{name}: "))).count());
                assert_eq!((notes.len(), named), if browser { (3, [1; 3]) } else { (0, [0; 3]) }, "{language}, browser {browser}: {notes:?}");
                assert_eq!(texts.iter().any(|t| t.contains(plugins)), !browser, "{language}, browser {browser}");
            }
        }
    }

    /// Nothing in the list is cut off at the width About has, every ending of every format can be
    /// read, and a format whose name is more than a proper name has it in each language.
    #[test]
    fn the_format_list_can_be_read_in_full_in_every_language() {
        const NAMES: [&str; 13] =
            ["STEP", "STEP XML", "IGES", "FreeCAD", "Rhino", "Creo", "KiCad PCB", "STL", "3MF", "OBJ", "SprutCAM OSD", "glTF", "OpenUSD"];
        let app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        let mut cut = Vec::new();
        for language in ["en", "de", "ar", "he", "ja", "vi", "zh", "ko"] {
            let _language = solidcraft_ui_text::scope(language);
            let ctx = crate::fonts::test_context();
            let mut shown = Vec::new();
            for _ in 0..3 {
                shown = laid_out(&ctx, |ui| {
                    let t = solidcraft_theme::Tokens::get();
                    ui.set_max_width(t.form_card_width * 2.0 - t.space_14 * 2.0);
                    file_formats(&app, ui, false);
                });
            }
            cut.extend(shown.iter().filter(|(_, elided)| *elided).map(|(text, _)| format!("{language}: {text}")));
            for format in FORMATS {
                assert!(shown.iter().any(|(text, _)| *text == dotted(format.extensions)), "{language}: the endings of {}", format.id);
                let translated = solidcraft_ui_text::tr_label(format.label) != format.label;
                assert_eq!(translated, language != "en" && !NAMES.contains(&format.label), "{language}: {}", format.label);
            }
        }
        assert!(cut.is_empty(), "cut off: {cut:?}");
    }

    /// #14388: the licences inside Licences are indented under its heading, so they read as its
    /// children rather than as more sections beside it.
    #[test]
    fn the_licences_sit_indented_under_their_heading() {
        let mut h = crate::scenario::Harness::new();
        h.app.help.about = true;
        h.frames(2);
        let key = |id: &str| format!("dialog:section:{}", solidcraft_ui_text::tr_by_id(id));
        h.step(&serde_json::json!({"click": {"handle": key("help.licences")}})).unwrap();
        h.frames(2);
        let left = |id: &str| solidcraft_ui_registry::rect_of(&key(id)).map(|r| r.left());
        let parent = left("help.licences").expect("the Licences heading");
        assert_eq!(left("help.fonts"), Some(parent), "Fonts stays beside Licences");
        for child in ["help.notice", "help.mit", "help.apache", "help.third_party"] {
            let x = left(child).unwrap_or_else(|| panic!("{child} is not shown"));
            assert!(x >= parent + solidcraft_theme::Tokens::get().space_14 - 0.5, "{child} at {x}, Licences at {parent}");
        }
    }

    #[test]
    fn about_knows_its_build_and_diagnostics_say_where_it_runs() {
        assert!(!commit().is_empty() && !build_date().is_empty(), "{} {}", commit(), build_date());
        assert!(ATTRIBUTION.contains("ATTRIBUTION") || ATTRIBUTION.contains("Attribution"));
        let app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        let d = diagnostics(&app);
        assert!(d.contains(VERSION) && d.contains(std::env::consts::OS) && d.contains("Renderer: CPU"), "{d}");
        // Which kernel makes the bodies, the default route included.
        assert!(d.contains(&solidcraft_kernel::kernel_route().line()) && d.contains("Kernel: "), "{d}");
    }

    /// One feature and one body are counted in the singular (#9085), more in the plural.
    #[test]
    fn diagnostics_count_one_feature_and_one_body_in_the_singular() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        assert!(diagnostics(&app).ends_with("(0 features, 0 bodies)"), "{}", diagnostics(&app));
        app.session.execute("solid.box", &serde_json::json!({"length": 10, "width": 10, "height": 10})).unwrap();
        assert!(diagnostics(&app).ends_with("(1 feature, 1 body)"), "{}", diagnostics(&app));
        app.session.execute("solid.box", &serde_json::json!({"length": 10, "width": 10, "height": 10, "corner": [30, 0, 0]})).unwrap();
        assert!(diagnostics(&app).ends_with("(2 features, 2 bodies)"), "{}", diagnostics(&app));
    }
}
