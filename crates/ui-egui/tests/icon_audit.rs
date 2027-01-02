//! Runtime icon discovery: use the same headless UI and requests as control clients.
// Test helpers outside #[test] functions print what they skip or measure; clippy.toml
// `allow-print-in-tests` covers only #[test] functions and #[cfg(test)] code.
#![allow(clippy::print_stderr)]
use std::collections::BTreeMap;
use std::io::{BufWriter, Write as _};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_ui_egui::{icon_svg, scenario::Harness, workspace};

static EVIDENCE: OnceLock<Mutex<Option<BufWriter<std::fs::File>>>> = OnceLock::new();

thread_local! {
    static PART_EVIDENCE: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

fn reset_evidence() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/icon-audit");
    std::fs::create_dir_all(&dir).unwrap();
    let file = std::fs::File::create(dir.join("surfaces.txt")).unwrap();
    let slot = EVIDENCE.get_or_init(|| Mutex::new(None));
    *slot.lock().unwrap() = Some(BufWriter::with_capacity(256 * 1024, file));
}

fn flush_part_evidence() {
    PART_EVIDENCE.with(|buf| {
        let mut buf = buf.borrow_mut();
        if buf.is_empty() {
            return;
        }
        let slot = EVIDENCE.get_or_init(|| Mutex::new(None));
        let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/icon-audit");
            let _ = std::fs::create_dir_all(&dir);
            if let Ok(file) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("surfaces.txt")) {
                *guard = Some(BufWriter::with_capacity(256 * 1024, file));
            }
        }
        if let Some(writer) = guard.as_mut() {
            let _ = writer.write_all(buf.as_bytes());
            if std::thread::panicking() {
                let _ = writer.flush();
            }
        }
        buf.clear();
    });
}

fn finish_evidence() {
    flush_part_evidence();
    if let Some(slot) = EVIDENCE.get()
        && let Some(writer) = slot.lock().unwrap_or_else(|e| e.into_inner()).as_mut()
    {
        let _ = writer.flush();
    }
}

/// Adopt a cached `Session` while keeping the destination harness's isolated plugin state.
fn adopt_session(h: &mut Harness, mut session: Session) {
    std::mem::swap(&mut session.plugin_state, &mut h.app.session.plugin_state);
    h.app.session = session;
}

/// A harness whose feature windows don't choose their operation (`auto_operation`): this test
/// opens every window only to look at its icons, and each choice would run a Join on the design.
fn harness() -> Harness {
    let mut h = Harness::new();
    h.app.preferences.auto_operation = false;
    h.app.preferences.browser_components_open = true;
    h
}

fn click(h: &mut Harness, handle: &str) {
    h.step(&json!({"click":{"handle":handle}})).unwrap_or_else(|e| panic!("{handle}: {e}"));
}

/// Click a published handle directly in 2 frames (instead of `h.step`'s full settle loop).
fn click_fast(h: &mut Harness, handle: &str) {
    let at = solidcraft_ui_egui::scenario::handle_at(handle).unwrap_or_else(|| panic!("{handle}: missing handle"));
    let none = egui::Modifiers::NONE;
    h.frame_with(vec![
        egui::Event::PointerMoved(at),
        egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: none },
        egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: none },
    ]);
    h.frames(1);
}

/// Right-click a published handle directly in 2 frames.
fn right_click_fast(h: &mut Harness, handle: &str) {
    let at = solidcraft_ui_egui::scenario::handle_at(handle).unwrap_or_else(|| panic!("{handle}: missing handle"));
    let none = egui::Modifiers::NONE;
    h.frame_with(vec![
        egui::Event::PointerMoved(at),
        egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed: true, modifiers: none },
        egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed: false, modifiers: none },
    ]);
    h.frames(1);
}

/// Move the pointer onto a submenu trigger and advance the harness clock past egui's hover-open
/// delay in 3 frames instead of 24 (`ui.move` + 20 frames at 60 Hz).
fn hover_open(h: &mut Harness, pos: egui::Pos2) {
    let saved = h.frame_seconds;
    h.frame_with(vec![egui::Event::PointerMoved(pos)]);
    h.frame_seconds = 0.35;
    h.frames(2);
    h.frame_seconds = saved;
}

/// Advance the harness clock by `~0.7 s` in 2 frames (matching 20 frames at 60 Hz).
fn settle_clock(h: &mut Harness) {
    let saved = h.frame_seconds;
    h.frame_seconds = 0.35;
    h.frames(2);
    h.frame_seconds = saved;
}

fn escape(h: &mut Harness) {
    // The Escape that `ui.key` queues, delivered in one frame without the 4 settle frames a
    // control call runs: this test closes about 2,500 surfaces (#25666).
    let none = egui::Modifiers::NONE;
    let key = |pressed| egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers: none };
    h.frame_with(vec![egui::Event::ModifiersChanged(none), key(true), key(false), egui::Event::ModifiersChanged(none)]);
    if h.app.dialog.is_some() || h.app.tool.is_some() {
        h.frames(1);
    }
    // What `ui.menu {"close":true}` does, without the frames a control call settles with.
    solidcraft_ui_egui::context_menu::close(&mut h.app);
    h.app.params = None;
    h.app.design_properties = None;
}

/// Fast Escape for the `panels()` sweep: skips the extra settle frame when the first frame
/// already closed the dialog/tool.
fn escape_panel(h: &mut Harness) {
    escape(h);
}

fn planned_drawing_placeholder(id: &str) -> bool {
    if solidcraft_engine::cmd::drawing_pending_icon(id).is_none() {
        return false;
    }
    solidcraft_engine_app::find_command(id).is_some_and(|command| command.planned.is_some() && command.icon == icon_svg::PLACEHOLDER)
}

fn expected_planned_drawing_placeholder(h: &Harness) -> bool {
    // The renderer records icon names, not command ids. Only these two surfaces may
    // request the literal provisional glyph; unknown ids remain failures everywhere.
    if workspace::drawing_tab(&h.app.ui.tab) {
        return solidcraft_engine_app::command_specs().iter().any(|command| command.tab == h.app.ui.tab && planned_drawing_placeholder(command.id));
    }
    !h.app.sbox.text.is_empty()
        && solidcraft_ui_egui::shortcut_box::search(&h.app, &h.app.sbox.text).iter().take(56).any(|row| planned_drawing_placeholder(row.0))
}

fn permitted_request(name: &str, placeholder: bool, planned_drawing: bool) -> bool {
    !placeholder || (name == icon_svg::PLACEHOLDER && planned_drawing)
}

fn collect(h: &mut Harness, surface: &str, requested: &mut BTreeMap<String, bool>) {
    // Whether the surface may show the provisional glyph matters only for a placeholder request:
    // worked out then (it searches every command when the command search is open).
    let mut planned_drawing = None;
    // The control wrapper settles after draining. Read the same audit API directly,
    // so its extra frames cannot leave requests for the next, unrelated surface.
    let reply = icon_svg::audit::take();
    // Buffer lines per thread and flush once per part instead of reopening surfaces.txt ~3,100 times.
    use std::fmt::Write as _;
    PART_EVIDENCE.with(|buf| {
        let mut buf = buf.borrow_mut();
        let _ = writeln!(
            buf,
            "{surface}\tpanel={:?}\ttool={:?}\t{}",
            h.app.dialog.as_ref().map(|d| &d.kind),
            h.app.tool.as_ref().map(|t| t.cmd),
            serde_json::to_string(&reply).unwrap()
        );
    });
    for item in reply {
        let name = item.name.as_str();
        let placeholder = item.placeholder;
        if placeholder && !requested.contains_key(name) {
            eprintln!("{surface}: {name} fell back to the placeholder");
        }
        let planned_drawing = placeholder && *planned_drawing.get_or_insert_with(|| expected_planned_drawing_placeholder(h));
        assert!(permitted_request(name, placeholder, planned_drawing), "{surface}: unexpected placeholder request {name}");
        requested.insert(name.to_owned(), placeholder);
    }
}

/// Traverse the real opt-in workspace host, including a deliberately crowded
/// tab group's overflow menu. This deliberately uses no lookalike gallery.
fn universal_panel_host_menus(presets: &[&str], require_overflow: bool, requested: &mut BTreeMap<String, bool>) {
    use solidcraft_engine::panels::{Destination, LayoutAction, Mutation, Point, SectionId, Size};
    use solidcraft_ui_egui::panel_runtime::{HostControlTarget, HostPointerTarget, enable_host_specimen};
    fn click_control(h: &mut Harness, target: &HostControlTarget) {
        let control = h
            .app
            .universal_panel_frame()
            .unwrap()
            .controls
            .iter()
            .find(|control| control.target == *target)
            .unwrap_or_else(|| panic!("missing actual host control: {target:?}"));
        let bounds = control.bounds;
        assert!(control.enabled, "the audit must use an available real chrome control: {target:?}");
        let x = bounds.origin.x + bounds.size.width / 2.0;
        let y = bounds.origin.y + bounds.size.height / 2.0;
        if let HostControlTarget::Pointer(HostPointerTarget::Menu { instance }) = target {
            assert!(
                h.app
                    .universal_panel_frame()
                    .unwrap()
                    .layout
                    .sections
                    .iter()
                    .filter(|section| section.instance != *instance)
                    .all(|section| !section.outer.contains(Point { x, y })),
                "the real menu source must not be covered by another specimen card"
            );
        }
        assert_eq!(h.call("ui.move", json!({"x":x,"y":y}))["ok"], true);
        assert_eq!(h.call("ui.click", json!({"x":x,"y":y}))["ok"], true);
        h.frames(3);
    }
    let mut opened_menus = 0;
    let mut opened_overflow = 0;
    for &preset in presets {
        let mut h = harness();
        h.app.home.open = false;
        let (width, height) = if preset == "floating" { (1400, 1000) } else { (800, 600) };
        h.call("ui.resize", json!({"width":width,"height":height}));
        enable_host_specimen(&mut h.app, preset).unwrap();
        h.frames(3);
        if preset == "content_fill" {
            h.app
                .dispatch_panel_layout(LayoutAction::Apply {
                    expected_revision: None,
                    mutations: vec![Mutation::SetSize {
                        section: SectionId::new("specimen-section-0").unwrap(),
                        size: Size { width: 280.0, height: 220.0 },
                    }],
                })
                .unwrap();
        }
        if preset == "overflow" {
            let section = SectionId::new("specimen-section-0").unwrap();
            let members =
                h.app.panel_runtime().unwrap().layout().layout().instances.iter().skip(1).map(|instance| instance.id.clone()).collect::<Vec<_>>();
            h.app
                .dispatch_panel_layout(LayoutAction::Apply {
                    expected_revision: None,
                    mutations: members
                        .into_iter()
                        .enumerate()
                        .map(|(index, instance)| Mutation::Move {
                            instance,
                            destination: Destination::JoinTab { section: section.clone(), index: index + 1 },
                        })
                        .collect(),
                })
                .unwrap();
            h.frames(3);
            assert!(
                h.app.universal_panel_frame().unwrap().controls.iter().any(|control| {
                    control.enabled && control.target == HostControlTarget::Pointer(HostPointerTarget::TabOverflow { section: section.clone() })
                }),
                "the typed fixture must force a real tab overflow launcher"
            );
        }
        if preset == "floating" {
            // Audit visible menu widgets, rather than clicking a lower card
            // whose default clamped header is covered by its floating peers.
            let sections = h.app.panel_runtime().unwrap().layout().layout().sections.iter().map(|section| section.id.clone()).collect::<Vec<_>>();
            let origins = [Point { x: 40.0, y: 200.0 }, Point { x: 400.0, y: 200.0 }, Point { x: 40.0, y: 500.0 }, Point { x: 400.0, y: 500.0 }];
            h.app
                .dispatch_panel_layout(LayoutAction::Apply {
                    expected_revision: None,
                    mutations: sections
                        .into_iter()
                        .zip(origins)
                        .map(|(section, origin)| Mutation::SetFloatingRect { section, origin, size: Size { width: 280.0, height: 240.0 } })
                        .collect(),
                })
                .unwrap();
        }
        h.frames(3);
        collect(&mut h, &format!("universal host {preset}"), requested);
        let targets = h
            .app
            .universal_panel_frame()
            .unwrap()
            .controls
            .iter()
            .filter_map(|control| match &control.target {
                HostControlTarget::Pointer(
                    HostPointerTarget::Menu { .. }
                    | HostPointerTarget::TabOverflow { .. }
                    | HostPointerTarget::Overflow { .. }
                    | HostPointerTarget::OverflowAll,
                ) => Some(control.target.clone()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(!targets.is_empty(), "specimen must expose actual shared chrome: {preset}");
        for target in targets {
            click_control(&mut h, &target);
            assert!(h.app.universal_panel_frame().unwrap().menu_bounds.is_some(), "actual host menu must open for {preset}: {target:?}");
            opened_menus += 1;
            collect(&mut h, &format!("universal host {preset} {target:?}"), requested);
            if matches!(
                target,
                HostControlTarget::Pointer(
                    HostPointerTarget::Overflow { .. } | HostPointerTarget::OverflowAll | HostPointerTarget::TabOverflow { .. }
                )
            ) {
                opened_overflow += 1;
                let nested = h
                    .app
                    .universal_panel_frame()
                    .unwrap()
                    .controls
                    .iter()
                    .find_map(|control| match &control.target {
                        HostControlTarget::PanelMenu { .. } => Some(control.target.clone()),
                        _ => None,
                    })
                    .expect("overflow must expose the same per-instance action menu");
                click_control(&mut h, &nested);
                assert!(h.app.universal_panel_frame().unwrap().menu_bounds.is_some());
                collect(&mut h, &format!("universal host {preset} overflow actions"), requested);
            }
            h.step(&json!({"key":"Escape"})).unwrap();
            h.frames(2);
        }
    }
    assert!(opened_menus >= 3, "must traverse actual menus in every bounded preset");
    if require_overflow {
        assert!(opened_overflow > 0, "must traverse an actual overflow menu");
    }
}

fn menu(h: &mut Harness, target: Value, surface: &str, requested: &mut BTreeMap<String, bool>) {
    // Open on empty canvas so the picker cannot replace the prepared face/edge/sketch
    // selection with whatever happens to lie under the menu's anchor.
    let selection = h.app.session.selection.clone();
    let viewport = target["type"] == "viewport";
    let rect = h.app.viewport.rect.expect("a viewport");
    let reply = h.call("ui.menu", json!({"x":rect.right()-8.0,"y":rect.bottom()-8.0,"target":target}));
    assert_eq!(reply["ok"], true, "{surface}: {reply}");
    h.frames(1);
    let reply = h.call("ui.menu", json!({}));
    assert_eq!(reply["result"]["open"], true, "{surface}: {reply}");
    if viewport {
        assert_eq!(h.app.session.selection, selection, "{surface}: menu anchor replaced the prepared selection");
    }
    assert!(!reply["result"]["items"].as_array().unwrap().is_empty(), "{surface}: empty menu did not exercise its target");
    for item in reply["result"]["items"].as_array().unwrap().iter().chain(reply["result"]["radial"].as_array().unwrap()) {
        let id = item["id"].as_str().unwrap();
        let blank = item["icon"].as_str().unwrap().is_empty();
        // Planned workspace rows deliberately have no artwork until their workspace exists.
        let intentional = id == "-" || id.starts_with('#') || (id == "ui.workspace" && item["shortcut"] == "coming later");
        assert!(!blank || intentional, "{surface}: icon-less menu item {item}");
        assert!(item["placeholder"] == false || (item["icon"] == icon_svg::PLACEHOLDER && planned_drawing_placeholder(id)), "{surface}: {item}");
        flyout_icons(item, surface);
    }
    collect(h, surface, requested);
    escape(h);
}

/// The rows of an item's flyout, and of the flyouts inside it, all have real icons.
fn flyout_icons(item: &Value, surface: &str) {
    for child in item["children"].as_array().into_iter().flatten() {
        let id = child["id"].as_str().unwrap();
        assert!(!id.is_empty(), "{surface}: child has no identity");
        if id == "-" || id.starts_with('#') {
            continue;
        }
        let icon = child["icon"].as_str().unwrap();
        assert!(!icon.is_empty(), "{surface}: submenu row has no icon: {child}");
        assert!(
            child["placeholder"] == false || (icon == icon_svg::PLACEHOLDER && planned_drawing_placeholder(id)),
            "{surface}: submenu placeholder {icon}"
        );
        flyout_icons(child, surface);
    }
}

fn ribbon(h: &mut Harness, requested: &mut BTreeMap<String, bool>) {
    for tab in workspace::visible_tabs(&h.app) {
        click_fast(h, &format!("tab:{tab}"));
        let panels = solidcraft_ui_egui::scenario::handles(&format!("panel:{tab}:"));
        assert!(!panels.is_empty(), "no panels on {tab}");
        for (handle, _) in panels {
            click_fast(h, &handle);
            collect(h, &handle, requested);
            for (family, at) in solidcraft_ui_egui::scenario::handles("create_family:") {
                hover_open(h, at);
                collect(h, &family, requested);
            }
            escape(h);
        }
    }
}

/// Discover an inert package and traverse the host's actual plugin menus and ribbon groups.
fn plugin_slot_menus_and_ribbon(requested: &mut BTreeMap<String, bool>) {
    let mut h = harness();
    let root = h.dir.join("plugins");
    let package = root.join("icon-audit-helper");
    std::fs::create_dir_all(&package).unwrap();
    std::fs::write(package.join("entry.wasm"), []).unwrap();
    std::fs::write(
        package.join("plugin.json"),
        json!({
            "id":"icon-audit-helper","name":"Icon audit helper","version":"1.0","capabilities":["commands@0.1"],
            "runtime":{"module":"entry.wasm","commands":[],"entries":[{
                "name":"inspect","effect":"read","slots":[
                    {"kind":"menu","name":"File"},{"kind":"menu","name":"Help"},
                    {"kind":"ribbon","name":"Inspect"},{"kind":"ribbon","name":"Audit tools"}
                ]
            }]}
        })
        .to_string(),
    )
    .unwrap();
    h.app.session.plugin_state.plugins_dir = Some(root);
    h.app.home.open = false;
    h.app.preferences.ribbon_tabs_only = false;
    h.app.ui.tab = "INSPECT".into();
    h.call("ui.resize", json!({"width":2400,"height":1400}));
    // Discovery runs on a worker. Use the shared bounded scenario wait for this fixture's
    // unique group, so an earlier scan of the user's data directory cannot satisfy the wait.
    h.step(&json!({"until":{"shown_handles":["panel:INSPECT:plugin:icon-audit-helper","tab:INSPECT"]}})).unwrap();
    let label = "Icon audit helper · inspect";
    for (handle, surface) in [("appbar:file", "plugin File slot"), ("appbar:help", "plugin Help slot")] {
        click(&mut h, handle);
        assert!(h.widget(label).is_some(), "{surface}: the host item must show the plugin's name");
        collect(&mut h, surface, requested);
        escape(&mut h);
    }
    // Model's Plugins group already lists every command, so a slot is drawn only on the other tabs.
    let tab = "INSPECT";
    click(&mut h, &format!("tab:{tab}"));
    click(&mut h, &format!("panel:{tab}:plugin:icon-audit-helper"));
    assert!(h.widget(label).is_some(), "{tab}: the host group menu must show the plugin's name");
    collect(&mut h, &format!("plugin {tab} ribbon slot"), requested);
    escape(&mut h);
    assert_eq!(requested.get("prefs_plugins"), Some(&false), "the host plugin badge must resolve to real artwork");
}

fn assistant(h: &mut Harness, requested: &mut BTreeMap<String, bool>) {
    use solidcraft_ui_egui::agent_chat::{Item, backend::ToolStatus};
    h.call("ui.agent_chat", json!({"features":true,"open":true,"picker":false,"width":440}));
    h.app.agent_chat.items = vec![
        Item::User {
            text: "Round the plate edges".into(),
            image: false,
            pictures: vec![],
            context: Default::default(),
            files: vec![],
            quotes: vec![],
        },
        Item::Tool {
            id: "audit".into(),
            title: "solid.fillet".into(),
            kind: "other".into(),
            status: Some(ToolStatus::Failed),
            input: None,
            output: Some("Use a smaller radius".into()),
        },
        Item::Approval { id: 1, title: "Export plate.step".into(), tool: "export".into(), answer: None },
    ];
    h.frames(3);
    collect(h, "Assistant composer, tool and approval", requested);
    h.app.agent_chat.items.clear();
    h.call("ui.agent_chat", json!({"open":false}));
    h.frames(2);
}

/// Every `parts`th command from `part`, each started through its interactive entry point.
fn panels(h: &mut Harness, requested: &mut BTreeMap<String, bool>, part: usize, parts: usize) {
    for command in solidcraft_engine_app::command_specs().into_iter().skip(part).step_by(parts) {
        let panel = solidcraft_ui_egui::dialogs::Dialog::for_command(&h.app, command.id).is_some()
            || solidcraft_ui_egui::tools::Tool::for_command(command.id).is_some()
            || matches!(command.id, "parameters.change" | "document.metadata" | "material.properties.validate");
        if !panel {
            continue;
        }
        if matches!(command.id, "canvas.insert" | "canvas.decal") {
            h.step(&json!({"make_image":"audit-canvas.png"})).unwrap();
            h.step(&json!({"choose_file":"audit-canvas.png"})).unwrap();
        }
        let info = command.info(&h.app.session);
        let surface = format!("tool panel:{} enabled={} reason={:?}", command.id, info.enabled, info.disabled_reason);
        // What `ui.start` does for a command with no parameters, drawing one frame to paint the
        // opened panel/tool/status (instead of the 4 settle frames a control call runs).
        h.app.start(command.id);
        let opened = h.app.dialog.is_some() || h.app.tool.is_some() || h.app.params.is_some() || h.app.design_properties.is_some();
        h.frames(1);
        collect(h, &surface, requested);
        if opened {
            escape_panel(h);
        } else {
            solidcraft_ui_egui::context_menu::close(&mut h.app);
        }
    }
}

fn context_rows(h: &mut Harness, prefix: &str, requested: &mut BTreeMap<String, bool>) {
    for (handle, _) in solidcraft_ui_egui::scenario::handles(prefix) {
        if handle == "timeline:rollback" {
            continue;
        }
        right_click_fast(h, &handle);
        collect(h, &handle, requested);
        escape(h);
    }
}

/// The audit's parts, each on its own harness, run on threads beside each other: about 2,500
/// surfaces at a few frames each took two minutes one after another on a CI runner. Each part
/// is what the audit did before in one harness after another, from the same design and state;
/// the requests of all of them make the manifest.
type Part = Box<dyn FnOnce() -> BTreeMap<String, bool> + Send>;

/// How many parts the commands' searches and windows are split into.
const SEARCH_PARTS: usize = 6;
const PANEL_PARTS: usize = 3;
/// The most threads the parts run on: `threads-required` in .config/nextest.toml.
const THREADS: usize = 12;

fn cached_sample_session() -> Session {
    static SAMPLE: OnceLock<Mutex<Session>> = OnceLock::new();
    SAMPLE
        .get_or_init(|| {
            let mut s = solidcraft_engine_app::session();
            s.run_script(&solidcraft_engine::sample::script()).unwrap();
            Mutex::new(s)
        })
        .lock()
        .unwrap()
        .drawn_copy()
}

fn cached_later_sample_session() -> Session {
    static LATER: OnceLock<Mutex<Session>> = OnceLock::new();
    LATER
        .get_or_init(|| {
            let mut s = cached_sample_session();
            let body = s.model.state().bodies.first().unwrap().name.clone();
            s.execute("browser.group", &json!({"component":0,"folder":"bodies","items":[body]})).unwrap();
            s.execute("construct.plane.offset", &json!({"base":"XY","offset":25,"name":"Audit plane"})).unwrap();
            Mutex::new(s)
        })
        .lock()
        .unwrap()
        .drawn_copy()
}

fn cached_named_sample_session(name: &'static str) -> Option<Session> {
    static NAMED: OnceLock<Mutex<BTreeMap<&'static str, Option<Session>>>> = OnceLock::new();
    let map = NAMED.get_or_init(|| Mutex::new(BTreeMap::new()));
    if let Some(existing) = map.lock().unwrap().get(name) {
        return existing.as_ref().map(Session::drawn_copy);
    }
    let built = solidcraft_engine::sample::samples().into_iter().find(|s| s.name == name).map(|sample| {
        let mut s = solidcraft_engine_app::session();
        s.run_script(&(sample.script)()).unwrap();
        s
    });
    let ret = built.as_ref().map(Session::drawn_copy);
    map.lock().unwrap().entry(name).or_insert(built);
    ret
}

/// The sample design the audit's menus, searches and windows open on, the audit started.
fn sample_harness() -> Harness {
    let mut h = harness();
    h.app.home.open = false;
    h.app.services.install_app = Some(solidcraft_ui_egui::install::InstallApp {
        offer: Box::new(|| Some(solidcraft_ui_egui::install::Offer::Prompt)),
        prompt: Box::new(|| {}),
    });
    h.app.preferences.navigation.radial_context_menu = true;
    assert_eq!(h.call("ui.icon_audit", json!({"reset":true}))["ok"], true);
    adopt_session(&mut h, cached_sample_session());
    h.frames(3);
    h
}

/// The sample design as the menus leave it for the searches and windows: its body in a group
/// and an offset plane added.
fn later_sample_harness() -> Harness {
    let mut h = harness();
    h.app.home.open = false;
    h.app.services.install_app = Some(solidcraft_ui_egui::install::InstallApp {
        offer: Box::new(|| Some(solidcraft_ui_egui::install::Offer::Prompt)),
        prompt: Box::new(|| {}),
    });
    h.app.preferences.navigation.radial_context_menu = true;
    assert_eq!(h.call("ui.icon_audit", json!({"reset":true}))["ok"], true);
    adopt_session(&mut h, cached_later_sample_session());
    h.app.fit_view();
    h.frames(3);
    h
}

/// Run `parts` on threads (as many at once as there are cores, at most [`THREADS`]) and gather
/// their requests. A part that fails fails the test with its message.
fn run_parts(parts: Vec<(&'static str, Part)>) -> BTreeMap<String, bool> {
    let profile = std::env::var_os("ICON_AUDIT_PROFILE").is_some();
    let queue = std::sync::Mutex::new(parts.into_iter().collect::<std::collections::VecDeque<_>>());
    let requested = std::sync::Mutex::new(BTreeMap::new());
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, THREADS);
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..workers)
            .map(|i| {
                // The harness needs more than std's 2 MiB of stack (RUST_MIN_STACK in CI).
                std::thread::Builder::new()
                    .name(format!("icon-audit-{i}"))
                    .stack_size(64 << 20)
                    .spawn_scoped(scope, || {
                        loop {
                            let Some((label, part)) = queue.lock().unwrap_or_else(|e| e.into_inner()).pop_front() else { break };
                            struct FlushOnDrop;
                            impl Drop for FlushOnDrop {
                                fn drop(&mut self) {
                                    flush_part_evidence();
                                }
                            }
                            let _flush = FlushOnDrop;
                            let t0 = std::time::Instant::now();
                            let got = part();
                            drop(_flush);
                            if profile {
                                eprintln!("icon-audit part {label}: {:.3}s", t0.elapsed().as_secs_f64());
                            }
                            requested.lock().unwrap_or_else(|e| e.into_inner()).extend(got);
                        }
                    })
                    .unwrap()
            })
            .collect();
        let mut first_panic = None;
        for worker in workers {
            if let Err(panic) = worker.join()
                && first_panic.is_none()
            {
                first_panic = Some(panic);
            }
        }
        if let Some(panic) = first_panic {
            finish_evidence();
            std::panic::resume_unwind(panic);
        }
    });
    requested.into_inner().unwrap()
}

/// Status specimens, the Browser, the Assistant, the navigation bar, Preferences, the ribbon,
/// the File and Help menus and the Render workspace.
fn main_design_part() -> BTreeMap<String, bool> {
    let mut h = sample_harness();
    let mut requested = BTreeMap::new();
    for preset in ["kinds", "key"] {
        h.call("ui.status_fixture", json!({"preset":preset}));
        h.frames(1);
        collect(&mut h, "viewport status specimens", &mut requested);
        if preset == "kinds" {
            click_fast(&mut h, "viewport_status:summary");
            collect(&mut h, "viewport status summary menu", &mut requested);
            escape(&mut h);
        }
    }
    h.call("ui.status_fixture", json!({"preset":"off"}));
    collect(&mut h, "initial browser and timeline", &mut requested);
    // The Browser's search field in its header, with its kind filter (#1634).
    click_fast(&mut h, "browser:magnifier");
    collect(&mut h, "browser search field", &mut requested);
    click_fast(&mut h, "browser:magnifier");
    assistant(&mut h, &mut requested);

    let navigation = h.app.preferences.navigation_bar.clone();
    h.call("ui.prefs", json!({"navigation_bar":{"slots":["orbit","pan","zoom","spin","fit","look_at","home","selection_mode","drag_scope","visual_style","projection","display","grid","ground_shadow","ambient_occlusion"]}}));
    collect(&mut h, "navigation catalogue", &mut requested);
    // Drag is in the catalogue, not on the default bar: its menu opens while the catalogue shows.
    h.frames(1);
    click_fast(&mut h, "nav:slot:drag_scope");
    collect(&mut h, "navigation drag scopes", &mut requested);
    click_fast(&mut h, "nav:slot:drag_scope");
    let size = h.ctx.content_rect().size();
    h.call("ui.resize", json!({"width":500,"height":800}));
    h.frames(1);
    click_fast(&mut h, "nav:more");
    collect(&mut h, "navigation overflow", &mut requested);
    escape(&mut h);
    h.call("ui.resize", json!({"width":size.x,"height":size.y}));
    h.call("ui.prefs", json!({"navigation_bar":navigation}));
    h.frames(1);

    for (handle, surface) in [
        ("nav:slot:selection_mode", "navigation selection modes"),
        ("nav:slot:visual_style", "navigation visual styles"),
        ("nav:view", "navigation display"),
    ] {
        click_fast(&mut h, handle);
        collect(&mut h, surface, &mut requested);
        if handle == "nav:slot:visual_style" {
            click_fast(&mut h, "nav:style:tangent_edges");
            h.frames(3);
            collect(&mut h, "navigation tangent edges", &mut requested);
        }
        click_fast(&mut h, handle);
    }

    right_click_fast(&mut h, "nav:slot:pan");
    collect(&mut h, "navigation context menu", &mut requested);
    escape(&mut h);
    h.call("ui.prefs", json!({"open":"Interface/Navigation bar"}));
    settle_clock(&mut h);
    collect(&mut h, "navigation editor and available tiles", &mut requested);
    click_fast(&mut h, "prefs:navbar:slot:pan");
    right_click_fast(&mut h, "prefs:navbar:slot:pan");
    collect(&mut h, "navigation editor slot menu", &mut requested);
    escape(&mut h);
    h.call("ui.prefs", json!({"button":"cancel"}));
    h.frames(1);

    ribbon(&mut h, &mut requested);
    h.app.start("inspect.colored_components");
    h.frames(1);
    click_fast(&mut h, "panel:INSPECT:CHECK");
    collect(&mut h, "component colors enabled", &mut requested);
    escape(&mut h);
    h.app.start("inspect.colored_components");
    click_fast(&mut h, "appbar:file");
    collect(&mut h, "File", &mut requested);
    for (group, category) in [
        ("Insert", None),
        ("Export", Some("CAD & 2D")),
        ("Export", Some("Mesh")),
        ("Export", Some("Scene")),
        ("Export", Some("Simulation & Robotics")),
        ("Settings", None),
    ] {
        escape(&mut h);
        click_fast(&mut h, "appbar:file");
        click_fast(&mut h, &format!("menu:{group}"));
        if let Some(category) = category {
            click_fast(&mut h, &format!("menu:{category}"));
        }
        collect(&mut h, group, &mut requested);
    }
    assert!(requested.contains_key("mesh_import"));
    escape(&mut h);
    click_fast(&mut h, "appbar:help");
    collect(&mut h, "Help", &mut requested);
    escape(&mut h);
    menu(&mut h, json!({"type":"workspace"}), "workspace", &mut requested);
    requested
}

/// The Render workspace's ribbon (split from `main_design_part` for better work balance).
fn render_ribbon_part() -> BTreeMap<String, bool> {
    let mut h = sample_harness();
    let mut requested = BTreeMap::new();
    solidcraft_ui_egui::render_workspace::enter(&mut h.app, true).unwrap();
    h.frames(3);
    ribbon(&mut h, &mut requested);
    solidcraft_ui_egui::render_workspace::enter(&mut h.app, false).unwrap();
    h.frames(3);
    requested
}

/// The context menus of every kind of target and selection, the narrow window's overflow menus
/// and Select Other.
fn menus_part() -> BTreeMap<String, bool> {
    let mut h = sample_harness();
    let mut requested = BTreeMap::new();
    let body = h.app.session.model.state().bodies.first().unwrap().name.clone();
    let sketch = h.app.session.world_state().unwrap().sketches.first().unwrap().feature;
    for target in [
        json!({"type":"viewport"}),
        json!({"type":"body","name":body}),
        json!({"type":"sketch","id":sketch}),
        json!({"type":"feature","id":sketch}),
        json!({"type":"component","id":0}),
        json!({"type":"origin"}),
        json!({"type":"origin_plane","name":"XY"}),
        json!({"type":"units"}),
        json!({"type":"named_views"}),
        json!({"type":"named_view","name":"Top"}),
        json!({"type":"toolbar"}),
        json!({"type":"toolbar_command","id":"solid.extrude"}),
        json!({"type":"folder","component":0,"scope":"c0","folder":"bodies"}),
        json!({"type":"folder","component":0,"scope":"c0","folder":"sketches"}),
        json!({"type":"folder","component":0,"scope":"c0","folder":"construction"}),
    ] {
        menu(&mut h, target.clone(), &target.to_string(), &mut requested);
    }
    // The Section Analysis and a canvas have a menu only while they are there (#10745).
    // Escape after each menu ends the section, so each menu gets one of its own.
    let plane = h.app.run("inspect.section", json!({"plane": "YZ"})).unwrap()["section"]["id"].clone();
    menu(&mut h, json!({"type":"section","plane":plane}), "section", &mut requested);
    h.app.run("inspect.section", json!({"plane": "YZ"})).unwrap();
    menu(&mut h, json!({"type":"analysis"}), "analysis", &mut requested);
    h.app.run("inspect.section", json!({"clear": true})).unwrap();
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    png.extend(400u32.to_be_bytes());
    png.extend(200u32.to_be_bytes());
    png.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
    let data = std::env::temp_dir().join(format!("solidcraft-icon-audit-{}.png", std::process::id()));
    std::fs::write(&data, &png).unwrap();
    let data = data.to_string_lossy().into_owned();
    let canvas = h.app.run("canvas.insert", json!({"path": data, "plane": "XY", "width": 80})).unwrap()["canvas"].clone();
    menu(&mut h, json!({"type":"canvas","id":canvas}), "canvas", &mut requested);
    h.app.run("selection.delete", json!({"canvases": [canvas]})).unwrap();
    for selection in [
        json!({"type":"face","body":body,"index":0,"point":[0,0,0]}),
        json!({"type":"edge","body":body,"index":0,"point":[0,0,0]}),
        json!({"type":"vertex","body":body,"point":[0,0,0]}),
        json!({"type":"external_sketch_curve","sketch":sketch,"id":"l1"}),
    ] {
        h.app.run("select.set", json!({"items":[selection]})).unwrap();
        menu(&mut h, json!({"type":"viewport"}), &selection.to_string(), &mut requested);
    }
    h.app.run("select.clear", json!({})).unwrap();

    // Document tabs currently expose close buttons and an overflow list, but no
    // right-click menu (in this branch or origin/main).
    h.step(&json!({"click":{"handle":"tab:design:0"},"button":"right"})).unwrap();
    escape(&mut h);

    // Overflow uses egui's nested panel menus. Open each visible panel submenu.
    h.call("ui.resize", json!({"width":360,"height":1000}));
    let mut overflow_count = 0;
    let mut overflow_rows = 0;
    for tab in workspace::visible_tabs(&h.app) {
        // The tabs were clicked above at full width; narrow layouts can clip their hit regions.
        h.app.ui.tab = tab.into();
        h.frames(3);
        if solidcraft_ui_egui::scenario::handle_at("toolbar:overflow").is_some() {
            overflow_count += 1;
            click(&mut h, "toolbar:overflow");
            collect(&mut h, "overflow", &mut requested);
            for panel in workspace::panels(tab) {
                if let Some([x, y]) = h.widget(panel) {
                    hover_open(&mut h, egui::pos2(x as f32, y as f32));
                    overflow_rows += solidcraft_ui_egui::scenario::handles("toolbar:").iter().filter(|(name, _)| name != "toolbar:overflow").count();
                    collect(&mut h, &format!("overflow:{tab}:{panel}"), &mut requested);
                }
            }
            escape(&mut h);
        }
    }
    assert!(overflow_count > 0, "the narrow traversal must actually open overflow menus");
    assert!(overflow_rows > 0, "overflow submenus must actually draw command rows");
    h.call("ui.resize", json!({"width":1600,"height":1000}));
    // Browser grouping and construction planes add row-specific menus.
    let group = h.app.run("browser.group", json!({"component":0,"folder":"bodies","items":[body]})).unwrap()["group"].as_u64().unwrap();
    menu(&mut h, json!({"type":"group","scope":"c0","id":group}), "body group", &mut requested);
    h.app.run("construct.plane.offset", json!({"base":"XY","offset":25,"name":"Audit plane"})).unwrap();
    let plane = h.app.session.doc.features.last().unwrap().id;
    menu(&mut h, json!({"type":"plane","id":plane}), "construction plane", &mut requested);
    // Actual hit lists at body corners and face centres (including overlapping origin planes).
    h.app.fit_view();
    h.frames(3);
    for world in [[0.0, 0.0, 0.0], [40.0, 25.0, 8.0], [40.0, 25.0, 22.0]] {
        let [x, y] = h.at(&json!({"world":world})).unwrap();
        assert_eq!(h.call("ui.selectOther", json!({"x":x,"y":y}))["ok"], true);
        collect(&mut h, "Select Other", &mut requested);
        h.call("ui.selectOther", json!({"close":true}));
    }
    // Joint Limits opens a chooser only when more than one joint is available.
    let mut assembly = harness();
    assembly.app.home.open = false;
    for (name, x) in [("A", 0), ("B", 30), ("C", 60)] {
        assembly.app.run("component.activate", json!({"component":"root"})).unwrap();
        assembly.app.run("component.create", json!({"name":name})).unwrap();
        assembly.app.run("solid.box", json!({"length":20,"width":20,"height":10,"corner":[x,0,0]})).unwrap();
    }
    assembly.app.run("component.activate", json!({"component":"root"})).unwrap();
    assembly.app.run("occurrence.ground", json!({"occurrence":"A:1","grounded":true})).unwrap();
    for (part, x) in [("B:1", 40), ("C:1", 70)] {
        let a = json!({"occurrence":"A:1","face":[10,10,10]});
        let b = json!({"occurrence":part,"face":[x,10,0]});
        assembly.app.run("joint.create", json!({"type":"revolute","name":format!("Hinge {x}"),"a":a,"b":b})).unwrap();
    }
    assembly.frames(3);
    assembly.app.start("joint.limits");
    assembly.frames(3);
    let menu = assembly.call("ui.menu", json!({}));
    let rows = menu["result"]["items"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|row| row["icon"] == "joint" && row["placeholder"] == false));
    collect(&mut assembly, "Joint Limits chooser", &mut requested);
    requested
}

/// The Drawing workspace's sheet strip, browser, ribbon, management and settings.
fn drawing_part() -> BTreeMap<String, bool> {
    icon_svg::audit::start();
    let mut requested = BTreeMap::new();
    let mut drawing = Harness::new();
    drawing.app.home.open = false;
    // This scene audits the retained legacy management and docking controls.
    drawing.app.preferences.drawing_sheets_visibility = "legacy".into();
    workspace::enter(&mut drawing.app, "drawing").unwrap();
    drawing.frames(3);
    collect(&mut drawing, "Drawing sheet strip and browser", &mut requested);
    ribbon(&mut drawing, &mut requested);
    click(&mut drawing, "drawing:sheets:manage");
    collect(&mut drawing, "Drawing sheet management and docking", &mut requested);
    escape(&mut drawing);
    click(&mut drawing, "drawing:sheets:settings");
    collect(&mut drawing, "Drawing Sheet Settings", &mut requested);
    click(&mut drawing, "drawing:settings:close");
    collect(&mut drawing, "Drawing panel closed", &mut requested);
    requested
}

/// The timeline's menus, playback and folders.
fn history_part() -> BTreeMap<String, bool> {
    icon_svg::audit::start();
    let mut requested = BTreeMap::new();
    // Keep history traversal in a small fixture, independent of viewport/browser selection.
    let mut history = harness();
    history.app.home.open = false;
    for name in ["History A", "History B"] {
        history.app.run("solid.box", json!({"length":10,"width":10,"height":10,"name":name})).unwrap();
    }
    history.frames(3);
    history.app.run("timeline.roll_to", json!({"position":0})).unwrap();
    history.app.ui.tab = "INSPECT".into();
    history.frames(2);
    click(&mut history, "toolbar:timeline.play");
    history.frames(1);
    collect(&mut history, "history playback stop", &mut requested);
    history.app.ui.tab = "INSPECT".into();
    history.frames(2);
    click(&mut history, "toolbar:timeline.play");
    history.app.run("timeline.roll_to", json!({})).unwrap();
    // Named feature history has independent menus in both layout preferences.
    for left in [false, true] {
        history.app.run("view.history_layout", json!({"dock":if left { "left" } else { "bottom" }})).unwrap();
        history.frames(3);
        context_rows(&mut history, "timeline:", &mut requested);
    }
    // The transport controls have their own menu, independent of feature and folder rows.
    history.step(&json!({"click":{"handle":"history:back"},"button":"right"})).unwrap();
    collect(&mut history, "history transport menu", &mut requested);
    escape(&mut history);
    let features = history.app.session.doc.features.iter().take(2).map(|f| f.id).collect::<Vec<_>>();
    let reply = history.app.run("timeline.group", json!({"features":features,"name":"Audit history folder"})).unwrap();
    let group = solidcraft_engine::doc::ids::ObjectId::from_json(&reply["group"]).unwrap();
    history.frames(3);
    context_rows(&mut history, "timeline-folder:", &mut requested);
    history.app.tree.picked_timeline_groups.clear();
    history.app.run("select.set", json!({"items":features.iter().map(|id| json!({"type":"feature","id":id})).collect::<Vec<_>>()})).unwrap();
    history.frames(3);
    history.step(&json!({"click":{"handle":"timeline:History A"},"button":"right"})).unwrap();
    collect(&mut history, "history feature selection", &mut requested);
    escape(&mut history);
    history.app.run("select.clear", json!({})).unwrap();
    history.app.tree.picked_timeline_groups = vec![group];
    history.frames(3);
    history.step(&json!({"click":{"handle":"timeline-folder:Audit history folder"},"button":"right"})).unwrap();
    collect(&mut history, "history folder selection", &mut requested);
    escape(&mut history);
    history.app.tree.picked_timeline_groups.clear();
    requested
}

/// Part `part` of [`SEARCH_PARTS`] of the commands, each searched in the command search.
fn search_part(part: usize) -> BTreeMap<String, bool> {
    let mut h = later_sample_harness();
    let mut requested = BTreeMap::new();
    // Open the search box once so `sbox.design` and `sbox.hidden` stay warm across queries.
    // An empty query lists every non-hidden, non-agent-only command in this workspace; every
    // listed command matches its own full label (`score >= 500`), while unlisted script-only
    // commands match only their exact id (#9734). Computing the listed set once avoids calling
    // `shortcut_box::search` twice for all ~1,254 commands.
    solidcraft_ui_egui::shortcut_box::open(&mut h.app, None);
    let listed_ids: std::collections::HashSet<&'static str> =
        solidcraft_ui_egui::shortcut_box::search(&h.app, "").into_iter().map(|row| row.0).collect();
    // Search every command by its full label so results beyond the first page are painted. Search
    // leaves a script-only command out of a search by name and lists it for its exact id (#9734),
    // so such a command is searched by its id and its icon is painted too.
    for command in solidcraft_engine_app::command_specs().into_iter().skip(part).step_by(SEARCH_PARTS) {
        let by_label = listed_ids.contains(command.id);
        h.app.ui.palette_open = true;
        h.app.sbox.text = if by_label { command.label } else { command.id }.to_owned();
        // The box stays open from the last search, so the first frame draws the new rows.
        h.frames(1);
        collect(&mut h, command.id, &mut requested);
    }
    escape(&mut h);
    requested
}

/// The active sketch's ribbon and entity context menus (split from `panels_part` so no worker
/// carries both the ribbon sweep and a panel slice).
fn sketch_ribbon_part() -> BTreeMap<String, bool> {
    let mut h = later_sample_harness();
    let mut requested = BTreeMap::new();
    let sketch = h.app.session.world_state().unwrap().sketches.first().unwrap().feature;
    h.app.run("sketch.edit", json!({"sketch":sketch})).unwrap();
    h.frames(3);
    ribbon(&mut h, &mut requested);
    for selection in [json!({"type":"sketch_curve","id":"l1"}), json!({"type":"sketch_point","id":"p1"})] {
        h.app.run("select.set", json!({"items":[selection]})).unwrap();
        menu(&mut h, json!({"type":"viewport"}), "sketch entity", &mut requested);
    }
    h.app.run("select.clear", json!({})).unwrap();
    requested
}

/// Part `part` of [`PANEL_PARTS`] of the commands, each started through its interactive entry
/// point; `sketching`, in the sample's first sketch (some need an active sketch).
fn panels_part(sketching: bool, part: usize) -> BTreeMap<String, bool> {
    let mut h = later_sample_harness();
    let mut requested = BTreeMap::new();
    if sketching {
        let sketch = h.app.session.world_state().unwrap().sketches.first().unwrap().feature;
        h.app.run("sketch.edit", json!({"sketch":sketch})).unwrap();
        h.frames(3);
    }
    panels(&mut h, &mut requested, part, PANEL_PARTS);
    requested
}

/// The sheet metal and assembly samples' contextual tabs, browser rows and menus (split from
/// `sample_part` to keep CI work-stealing balanced).
fn sample_chrome_part(name: &'static str) -> BTreeMap<String, bool> {
    icon_svg::audit::start();
    let mut requested = BTreeMap::new();
    if let Some(session) = cached_named_sample_session(name) {
        let mut sample_h = harness();
        sample_h.app.home.open = false;
        adopt_session(&mut sample_h, session);
        sample_h.frames(3);
        ribbon(&mut sample_h, &mut requested);
        let joints = sample_h.app.session.doc.assembly.joints.iter().map(|j| j.id).collect::<Vec<_>>();
        for id in joints {
            menu(&mut sample_h, json!({"type":"joint","id":id}), "assembly joint", &mut requested);
        }
        let paths = sample_h.app.session.doc.occurrences.iter().map(|o| (o.id, o.component)).collect::<Vec<_>>();
        for (id, component) in paths {
            menu(&mut sample_h, json!({"type":"component","id":component}), "component", &mut requested);
            menu(&mut sample_h, json!({"type":"occurrence","path":[id]}), "occurrence", &mut requested);
        }
        context_rows(&mut sample_h, "row:", &mut requested);
        collect(&mut sample_h, name, &mut requested);
    }
    requested
}

/// Part `part` of [`PANEL_PARTS`] of the sheet metal or assembly sample's windows.
fn sample_part(name: &'static str, part: usize) -> BTreeMap<String, bool> {
    icon_svg::audit::start();
    let mut requested = BTreeMap::new();
    // Sheet and assembly contexts expose contextual tabs and browser row kinds that
    // a single solid part cannot offer. Use repository-owned public sample recipes.
    if let Some(session) = cached_named_sample_session(name) {
        let mut sample_h = harness();
        sample_h.app.home.open = false;
        adopt_session(&mut sample_h, session);
        sample_h.frames(3);
        panels(&mut sample_h, &mut requested, part, PANEL_PARTS);
        collect(&mut sample_h, name, &mut requested);
    }
    requested
}

/// A design with split, surface and mesh bodies (built once and reused via `drawn_copy`).
fn cached_geometry_session() -> Session {
    static GEOM: OnceLock<Mutex<Session>> = OnceLock::new();
    GEOM.get_or_init(|| {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length":10,"width":10,"height":10,"body_name":"Audit block"})).unwrap();
        s.execute("solid.split_body", &json!({"body":"Audit block","plane":{"origin":[5,0,0],"normal":[1,0,0]}})).unwrap();
        s.execute("sketch.create", &json!({"plane":"XY","name":"Wall profile"})).unwrap();
        s.execute("sketch.line", &json!({"points":[[20,0],[30,0]]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("surface.extrude", &json!({"sketch":"Wall profile","curves":["l1"],"distance":10,"body_name":"Audit surface"})).unwrap();
        // A law extension's History row has a drawing of its own (#22415).
        s.execute("surface.extend", &json!({"body":"Audit surface","edges":[[25,0,10]],"distance":5,"mode":"law","angle":"30 deg"})).unwrap();
        let mesh = std::env::temp_dir().join(format!("solidcraft-icon-audit-mesh-{}.obj", std::process::id()));
        std::fs::write(&mesh, "o Audit mesh\nv 40 0 0\nv 50 0 0\nv 40 10 0\nv 40 0 10\nf 1 3 2\nf 1 2 4\nf 1 4 3\nf 2 3 4\n").unwrap();
        s.execute("file.insert_mesh", &json!({"path":mesh})).unwrap();
        Mutex::new(s)
    })
    .lock()
    .unwrap()
    .drawn_copy()
}

/// A harness preloaded with the split/surface/mesh geometry design.
fn geometry_harness() -> Harness {
    let mut geometry = harness();
    geometry.app.home.open = false;
    adopt_session(&mut geometry, cached_geometry_session());
    geometry.frames(3);
    geometry
}

/// The split feature history and body/viewport context menus of the geometry design.
fn geometry_menus_part() -> BTreeMap<String, bool> {
    icon_svg::audit::start();
    let mut requested = BTreeMap::new();
    let mut geometry = geometry_harness();
    collect(&mut geometry, "Split feature history", &mut requested);
    let bodies = geometry.app.session.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    assert!(bodies.iter().any(|b| b == "Audit surface"));
    for name in bodies {
        menu(&mut geometry, json!({"type":"body","name":name}), &format!("solid/surface/mesh body {name}"), &mut requested);
        geometry.app.run("select.set", json!({"items":[{"type":"body","name":name}]})).unwrap();
        menu(&mut geometry, json!({"type":"viewport"}), &format!("solid/surface/mesh viewport {name}"), &mut requested);
    }
    requested
}

/// Part `part` of [`PANEL_PARTS`] of the windows on the split, surface and mesh bodies.
fn geometry_part(part: usize) -> BTreeMap<String, bool> {
    icon_svg::audit::start();
    let mut requested = BTreeMap::new();
    let mut geometry = geometry_harness();
    panels(&mut geometry, &mut requested, part, PANEL_PARTS);
    requested
}

/// Home's recent designs and the File menu's Open Recent, the design saved: saving and Home's
/// thumbnails take a few seconds of their own.
fn recent_part() -> BTreeMap<String, bool> {
    icon_svg::audit::start();
    let mut requested = BTreeMap::new();
    let mut geometry = geometry_harness();
    // Home recent-file context menus have their own native popup dispatch.
    let path = geometry.dir.join("audit.solidcraft");
    geometry.app.run("file.save", json!({"path":path})).unwrap();
    geometry.app.home.recent = vec![path.to_string_lossy().into_owned()];
    geometry.app.recoverable.push(solidcraft_engine::recovery::Entry {
        id: "icon-audit".into(),
        path: Some("audit.solidcraft".into()),
        name: "Audit design".into(),
        saved_at: 0,
        features: 1,
    });
    geometry.app.home.open = true;
    geometry.frames(3);
    context_rows(&mut geometry, "home:recent:", &mut requested);
    click(&mut geometry, "appbar:file");
    geometry.step(&json!({"widget":geometry.app.tr_by_id("ui.open_recent")})).expect("click Open Recent submenu");
    settle_clock(&mut geometry);
    assert!(geometry.widget(geometry.app.tr_by_id("ui.clear_recent")).is_some(), "the recent-design submenu must be open");
    collect(&mut geometry, "File recent designs", &mut requested);
    escape(&mut geometry);
    requested
}

/// Many open documents and their overflow list.
fn documents_part() -> BTreeMap<String, bool> {
    icon_svg::audit::start();
    let mut requested = BTreeMap::new();
    // Populate actual document slots, then click the same overflow launcher as a person.
    let mut documents = harness();
    for _ in 0..12 {
        solidcraft_ui_egui::documents::open_tab(&mut documents.app, solidcraft_engine_app::session()).unwrap();
    }
    documents.app.home.open = false;
    documents.call("ui.resize", json!({"width":640,"height":1000}));
    click(&mut documents, "tab:overflow");
    documents.frames(3);
    assert!(solidcraft_ui_egui::documents::tab_list_open(&documents.ctx), "the document list must actually be open");
    collect(&mut documents, "document overflow list (active icon is a selection marker)", &mut requested);
    requested
}

/// Features with warnings and errors in the history.
fn diagnostics_part() -> BTreeMap<String, bool> {
    icon_svg::audit::start();
    let mut requested = BTreeMap::new();
    // Diagnostic badges and Copy Error/Warning Message only appear on troubled features.
    for failing in [false, true] {
        let mut diagnostics = harness();
        diagnostics.app.home.open = false;
        if failing {
            diagnostics.app.session.run_script(&solidcraft_engine::sample::script()).unwrap();
            // a radius that divides by zero once the plate is 5 mm wide: no fillet can make that
            diagnostics.app.run("timeline.edit", json!({"feature":"Fillet1","set":{"radius":"6 mm * (75 mm / (width - 5 mm))"}})).unwrap();
            diagnostics.app.run("parameters.change", json!({"name":"width","expression":"5 mm"})).unwrap();
        } else {
            diagnostics.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"One"})).unwrap();
            // a round of 40 would leave nothing of the cube, so it is always made smaller, with a warning
            diagnostics.app.run("solid.fillet", json!({"edges":[[5,0,10]],"radius":40,"fit":"reduce","body":"One"})).unwrap();
        }
        for left in [false, true] {
            diagnostics.app.preferences.timeline_left = left;
            diagnostics.frames(3);
            context_rows(&mut diagnostics, "timeline:", &mut requested);
            collect(&mut diagnostics, if failing { "failed history" } else { "warning history" }, &mut requested);
        }
    }
    requested
}

/// One scenario that works dimension editors, corner popups, the sketch palette or hit lists.
fn scenario_part(name: &'static str, source: &'static str) -> BTreeMap<String, bool> {
    icon_svg::audit::start();
    let mut requested = BTreeMap::new();
    let mut scenario = harness();
    scenario.run(&serde_json::from_str(source).unwrap()).unwrap_or_else(|e| panic!("{name}: {e}"));
    collect(&mut scenario, name, &mut requested);
    requested
}

#[test]
fn requested_menu_icons_have_artwork_and_match_manifest() {
    reset_evidence();
    // Longest parts first (LPT) so no worker sits on a long tail at the end.
    let mut parts: Vec<(&'static str, Part)> = Vec::new();
    parts.extend((0..SEARCH_PARTS).map(|part| ("search", Box::new(move || search_part(part)) as Part)));
    parts.extend([
        ("corner popup", Box::new(|| scenario_part("corner popup", include_str!("scenarios/sketch_corner_window.json"))) as Part),
        ("main_design", Box::new(main_design_part)),
        ("menus", Box::new(menus_part)),
        (
            "dimensions and constraints",
            Box::new(|| scenario_part("dimensions and constraints", include_str!("scenarios/s11_sketch_constraints.json"))),
        ),
    ]);
    for part in 0..PANEL_PARTS {
        parts.push(("panels", Box::new(move || panels_part(false, part)) as Part));
        parts.push(("panels_sketch", Box::new(move || panels_part(true, part)) as Part));
        parts.push(("geometry", Box::new(move || geometry_part(part)) as Part));
        parts.push(("sample_sheet", Box::new(move || sample_part("Sheet Metal Bracket", part)) as Part));
        parts.push(("sample_hinge", Box::new(move || sample_part("Hinge Assembly", part)) as Part));
    }
    parts.extend([
        (
            "universal_host_a",
            Box::new(|| {
                icon_svg::audit::start();
                let mut requested = BTreeMap::new();
                universal_panel_host_menus(&["docks", "tabs", "collapsed", "floating", "overflow"], true, &mut requested);
                requested
            }) as Part,
        ),
        ("sample_hinge_chrome", Box::new(|| sample_chrome_part("Hinge Assembly"))),
        (
            "universal_host_b",
            Box::new(|| {
                icon_svg::audit::start();
                let mut requested = BTreeMap::new();
                universal_panel_host_menus(&["pinned", "columns", "stack_tabs", "content_fill", "inline"], false, &mut requested);
                requested
            }),
        ),
        ("sketch_ribbon", Box::new(sketch_ribbon_part)),
        (
            "plugin_slots",
            Box::new(|| {
                icon_svg::audit::start();
                let mut requested = BTreeMap::new();
                plugin_slot_menus_and_ribbon(&mut requested);
                requested
            }),
        ),
        ("sample_sheet_chrome", Box::new(|| sample_chrome_part("Sheet Metal Bracket"))),
    ]);
    for (name, source) in [
        ("sketch palette", include_str!("scenarios/sketch_palette_linetype_icons.json")),
        ("sketch Select Other", include_str!("scenarios/select_other_coincident_lines.json")),
        ("T-spline cage menu", include_str!("scenarios/surface_tspline_split_from_menu.json")),
        ("flange corner cards", include_str!("scenarios/sheet_flange_corner_cards.json")),
        ("canvas calibration", include_str!("scenarios/s19_canvas_calibrate.json")),
    ] {
        parts.push((name, Box::new(move || scenario_part(name, source)) as Part));
    }
    parts.extend([
        ("geometry_menus", Box::new(geometry_menus_part) as Part),
        ("diagnostics", Box::new(diagnostics_part)),
        ("history", Box::new(history_part)),
        ("drawing", Box::new(drawing_part)),
        ("recent", Box::new(recent_part)),
        ("render_ribbon", Box::new(render_ribbon_part)),
        ("documents", Box::new(documents_part)),
    ]);
    let requested = run_parts(parts);
    finish_evidence();
    icon_svg::audit::stop();
    let manifest = requested.iter().map(|(name, placeholder)| format!("{name}\t{placeholder}\n")).collect::<String>();
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../look/icons/design/requested_icons.txt");
    if std::env::var("UPDATE_ICON_MANIFEST").as_deref() == Ok("1") {
        std::fs::write(&path, &manifest).unwrap();
    } else {
        // A Windows checkout (core.autocrlf) gives the file CRLF line endings (#4932).
        let expected = std::fs::read_to_string(&path).unwrap_or_default().replace("\r\n", "\n");
        assert_eq!(
            expected, manifest,
            "Runtime icon discovery changed. Regenerate with UPDATE_ICON_MANIFEST=1 cargo test -p solidcraft-ui-egui --test icon_audit"
        );
    }
    // Each request was checked in its Drawing/search context by `collect` above.
    let missing = requested
        .iter()
        .filter(|(name, placeholder)| **placeholder && name.as_str() != icon_svg::PLACEHOLDER)
        .map(|(name, _)| name)
        .collect::<Vec<_>>();
    assert!(missing.is_empty(), "Runtime placeholder requests (see surface diagnostics above): {missing:?}");
}

#[test]
fn intentional_drawing_requests_do_not_allow_unknown_or_unplanned_icons() {
    assert!(!planned_drawing_placeholder("drawing.view.base.planned"));
    assert!(!planned_drawing_placeholder("drawing.unknown"));
    assert!(!planned_drawing_placeholder("solid.extrude"));
    assert!(permitted_request(icon_svg::PLACEHOLDER, true, true));
    assert!(!permitted_request(icon_svg::PLACEHOLDER, true, false));
    assert!(!permitted_request("missing_audit_test_icon", true, true));
    assert!(!permitted_request("drawing_unknown", true, true));
}

#[test]
fn audit_is_opt_in_drains_and_records_resolved_aliases() {
    icon_svg::audit::stop();
    icon_svg::resolve("extrude");
    assert!(icon_svg::audit::take().is_empty());
    icon_svg::audit::start();
    icon_svg::resolve("surface_extrude");
    icon_svg::resolve("surface_extrude");
    icon_svg::resolve("missing_audit_test_icon");
    let requests = icon_svg::audit::take();
    assert_eq!(requests.len(), 2);
    assert!(requests.iter().any(|r| r.name == "surface_extrude" && r.master == "extrude" && !r.placeholder));
    assert!(requests.iter().any(|r| r.name == "missing_audit_test_icon" && r.master == "placeholder" && r.placeholder));
    assert!(icon_svg::audit::take().is_empty());
    icon_svg::audit::stop();
}

/// Review evidence uses the application's actual SVG renderer, without a window or screenshot.
#[test]
fn offset_mode_artwork_review() {
    use solidcraft_theme::{ColorVision, Tokens};
    let names = [
        "offset",
        "offset_two_sides",
        "offset_symmetric",
        "sketch_chamfer",
        "sketch_chamfer_two_distances",
        "split_body",
        "gusset_side_negative",
        "gusset_side_center",
        "gusset_side_positive",
    ];
    let mut sheet = tiny_skia::Pixmap::new(400, names.len() as u32 * 88).unwrap();
    for (row, name) in names.iter().enumerate() {
        let resolved = icon_svg::resolve(name);
        assert!(!resolved.placeholder, "{name}");
        for (column, dark) in [false, true].into_iter().enumerate() {
            let [r, g, b, _] = Tokens::themed(dark, ColorVision::Off).panel.to_array();
            let mut background = tiny_skia::Paint::default();
            background.set_color_rgba8(r, g, b, 255);
            sheet.fill_rect(
                tiny_skia::Rect::from_xywh(column as f32 * 200.0, row as f32 * 88.0, 200.0, 88.0).unwrap(),
                &background,
                tiny_skia::Transform::identity(),
                None,
            );
            let mut x = column as i32 * 200 + 8;
            for px in [64, 24, 16] {
                let look = icon_svg::Look::themed(dark, resolved.accent, ColorVision::Off);
                let pm = icon_svg::render(icon_svg::doc_for(resolved.master, px).unwrap(), look, px).unwrap();
                sheet.draw_pixmap(x, row as i32 * 88 + 8, pm.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
                x += px as i32 + 16;
            }
        }
    }
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/icon-audit");
    std::fs::create_dir_all(&dir).unwrap();
    image::save_buffer(dir.join("offset-review.png"), sheet.data(), sheet.width(), sheet.height(), image::ColorType::Rgba8).unwrap();
}

#[test]
fn overflow_icons_with_many_pins_at_200_points() {
    let mut h = harness();
    icon_svg::audit::start();
    let steps = serde_json::from_str(include_str!("scenarios/s48_toolbar_many_pins.json")).unwrap();
    if let Err(error) = h.run(&steps) {
        h.step(&json!({"debug":"widgets"})).unwrap();
        h.step(&json!({"debug":"handles"})).unwrap();
        panic!("{error}");
    }
    let requested = icon_svg::audit::take();
    icon_svg::audit::stop();
    let manifest = std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../look/icons/design/requested_icons.txt")).unwrap();
    for icon in requested {
        assert!(!icon.placeholder, "{}", icon.name);
        assert!(manifest.lines().any(|line| line == format!("{}\tfalse", icon.name)), "{} is absent from runtime discovery", icon.name);
    }
}
