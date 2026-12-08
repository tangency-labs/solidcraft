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
use solidcraft_engine::licences::{LICENSE_APACHE, LICENSE_MIT, NOTICE, THIRD_PARTY};

#[derive(Default)]
pub struct HelpState {
    pub menu: bool,
    pub about: bool,
    /// The result of Connect AI assistants, one line per client, while its window is open.
    pub connect: Option<Vec<String>>,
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
        solidcraft_kernel::kernel_route().line(),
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
        "connect" => app.help.connect = Some(connect_assistants()),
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

/// Add SolidCraft's MCP server to the AI assistants installed here (`solidcraft-cli mcp setup`),
/// with the `solidcraft-cli` beside this program. One line per client.
#[cfg(not(target_arch = "wasm32"))]
fn connect_assistants() -> Vec<String> {
    use solidcraft_engine::agent_setup as setup;
    let Some(cli) = crate::agent_chat::find_cli() else {
        return vec!["solidcraft-cli was not found next to SolidCraft; run `solidcraft-cli mcp setup` from a terminal.".into()];
    };
    let cli = cli.canonicalize().unwrap_or(cli).to_string_lossy().trim_start_matches(r"\\?\").to_owned();
    let Some(cli) = setup::lasting_cli(&cli) else {
        return vec![setup::NO_LASTING_CLI.into()];
    };
    match setup::setup(&[], &setup::Env::from_process(), &cli) {
        Ok((lines, _)) => lines,
        Err(e) => vec![e],
    }
}

#[cfg(target_arch = "wasm32")]
fn connect_assistants() -> Vec<String> {
    vec!["Connecting AI assistants needs the desktop app.".into()]
}

/// The Connect AI assistants result window.
fn connect(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(lines) = app.help.connect.clone() else {
        return;
    };
    let (closed, action) =
        ui_kit::Window::new(egui::Id::unique("sc_connect_assistants"), "help", solidcraft_ui_text::tr_label("Connect AI assistants"))
            .cards(2.0)
            .actions("", "ui.close", None)
            .show(ctx, true, |ui| {
                ui_kit::text(
                    ui,
                    solidcraft_ui_text::tr_label(
                        "Restart each assistant to load the SolidCraft server. Each file was backed up as .bak before it changed.",
                    ),
                    ui_kit::Text::Note("connect_note"),
                );
                ui_kit::text(ui, &lines.join("\n"), ui_kit::Text::Report("connect", false));
            });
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
                        for (id, title, text) in
                            [("notice", "help.notice", NOTICE), ("mit", "help.mit", LICENSE_MIT), ("apache", "help.apache", LICENSE_APACHE)]
                        {
                            ui_kit::section(ui, id, solidcraft_ui_text::tr_by_id(title), false, |ui| {
                                ui_kit::text(ui, text, ui_kit::Text::Report(id, false));
                            });
                        }
                        ui_kit::section(ui, "third_party", tr!("help.third_party"), false, |ui| {
                            if ui_kit::button(ui, solidcraft_ui_text::tr_label("Copy all licences"), ui_kit::Button::Normal).clicked() {
                                ctx.copy_text(solidcraft_engine::licences::all());
                            }
                            ui_kit::text_lines(ui, "sc_third_party", THIRD_PARTY);
                        });
                    });
                });
            });
        });
    if closed || action == ui_kit::Action::Cancel {
        app.help.about = false;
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
