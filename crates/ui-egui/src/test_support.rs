//! Headless test fixtures. Callers retain frame counts, input and command parameters.
use crate::{Services, SolveApp, scenario::Harness};
use serde_json::{Value, json};
use solidcraft_engine::Sel;

// The generic frame and event helpers are the kit's; SolidCraft's tests use them under these names.
pub(crate) use crate::ui_kit::test_support::{each_shape, key, pointer, raw_frame as frame, text_shapes};

/// What SolidCraft installs into the shared crates before its first frame: its catalogs, its
/// icons, its tab table, its navigation slots and its built-in themes. A test that reads theme files or draws icons without an app or a
/// test context ([`crate::fonts::test_context`]) calls it first.
/// The UI kit crate's sources (`crates/ui-kit/src`), which SolidCraft's source guards read beside
/// its own.
pub(crate) fn kit_src() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../ui-kit/src")
}

/// The kit's components and their tests, as paths in [`kit_src`]. The source guards hold them to
/// the rules of SolidCraft's own UI code (they are drawn from the kit's controls), not to the
/// kit's.
pub(crate) const KIT_COMPONENTS: &[&str] = &[
    "app_bar.rs",
    "app_bar_tests.rs",
    "blur.rs",
    "blur.wgsl",
    "blur_native.rs",
    "frame.rs",
    "history_bar.rs",
    "history_bar_tests.rs",
    "nav_bar.rs",
    "nav_bar_layout.rs",
    "nav_bar_tests.rs",
    "navigation_bar.rs",
    "panel_runtime",
    "prefs_window.rs",
    "prefs_window_tests.rs",
    "ribbon.rs",
    "ribbon_tests.rs",
    "start_page.rs",
    "theme_files.rs",
    "theme_options.rs",
    "view_compass.rs",
    "window_chrome",
    "window_chrome.rs",
];

/// Whether `path` (under [`kit_src`]) is kit code proper rather than one of its components.
pub(crate) fn in_kit(path: &std::path::Path) -> bool {
    path.strip_prefix(kit_src()).is_ok_and(|relative| !KIT_COMPONENTS.iter().any(|component| relative.starts_with(component)))
}

/// Every file of the kit crate's sources with the name the source guards give it: `ui_kit/<path>`
/// for kit code, the bare path for a component (the names they had in `ui-egui`).
pub(crate) fn kit_files() -> Vec<(std::path::PathBuf, String)> {
    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() { walk(&path, out) } else { out.push(path) }
        }
    }
    let root = kit_src();
    let mut files = Vec::new();
    walk(&root, &mut files);
    files.sort();
    files
        .into_iter()
        .map(|path| {
            let relative = path.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/");
            let relative = if relative == "lib.rs" { "mod.rs".to_string() } else { relative };
            let name = if in_kit(&path) { format!("ui_kit/{relative}") } else { relative };
            (path, name)
        })
        .collect()
}

/// The file a source guard names (`ui_kit/<path>`, a component, or a SolidCraft file).
pub(crate) fn guard_file(name: &str) -> std::path::PathBuf {
    if let Some(kit) = name.strip_prefix("ui_kit/") {
        return kit_src().join(if kit == "mod.rs" { "lib.rs" } else { kit });
    }
    if KIT_COMPONENTS.iter().any(|component| name.starts_with(component)) {
        let kit_path = kit_src().join(name);
        if kit_path.exists() {
            return kit_path;
        }
    }
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join(name)
}

pub(crate) fn host_data() {
    crate::i18n::install();
    solidcraft_look::install_tables();
    crate::workspace::install_tabs();
    crate::navigation_slots::install();
}

pub(crate) fn app_with_script(script: Value) -> SolveApp {
    let mut session = solidcraft_engine_app::session();
    session.run_script(&script).unwrap();
    SolveApp::new(session, Services::default())
}

pub(crate) fn sample_app() -> SolveApp {
    app_with_script(solidcraft_engine::sample::script())
}

pub(crate) fn run_all(app: &mut SolveApp, commands: Vec<(String, Value)>) {
    for (id, params) in commands {
        app.run(&id, params).unwrap();
    }
}

/// Run `id` for a test fixture. A command Assemble mode refuses (one that builds geometry) runs
/// with the mode left for it and entered again after, so a fixture can add a part between drags.
pub(crate) fn run_around_assemble(app: &mut SolveApp, id: &str, params: Value) -> Result<Value, String> {
    use solidcraft_engine::cmd::mode::{Verdict, verdict};
    let blocked = solidcraft_engine::find_command(id).is_some_and(|spec| verdict(&app.session, spec) == Verdict::Blocked);
    if !blocked || !app.session.assembling() {
        return app.run(id, params);
    }
    app.run("assemble.finish", json!({}))?;
    let reply = app.run(id, params);
    app.run("assemble.begin", json!({}))?;
    reply
}

pub(crate) fn play(h: &mut Harness) {
    while !h.app.synthetic.is_empty() {
        h.frame();
    }
    h.frames(2);
}

pub(crate) fn click(h: &mut Harness, handle: &str) {
    assert!(crate::scenario::handle_at(handle).is_some(), "{handle} is not drawn: {:?}", crate::scenario::handles(""));
    h.step(&json!({"click": {"handle": handle}})).unwrap();
    h.frames(3);
}

/// One component named Block, with its original occurrence free and the root active.
pub(crate) fn component_box() -> (Harness, u64, u64) {
    let mut h = Harness::new();
    let part = h.app.run("component.create", json!({"name":"Block","grounded":false})).unwrap();
    let component = part["component"].as_u64().unwrap();
    let occurrence = part["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    (h, component, occurrence)
}

/// Named 20 × 20 × 10 boxes with A grounded; preserve the caller's command entry point.
pub(crate) fn grounded_boxes(parts: &[(&str, i32)], mut run: impl FnMut(&str, Value) -> Value) {
    for (name, x) in parts {
        run("component.activate", json!({"component":"root"}));
        run("component.create", json!({"name":name}));
        run("solid.box", json!({"length":20,"width":20,"height":10,"corner":[x,0,0]}));
    }
    run("component.activate", json!({"component":"root"}));
    run("occurrence.ground", json!({"occurrence":"A:1","grounded":true}));
}

/// Text with its first outline selected; callers decide when to start tools and draw.
pub(crate) fn selected_text(text: &str, at: [i32; 2]) -> (Harness, String, String) {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    let result = h.app.run("sketch.text", json!({"text":text,"at":at,"height":10})).unwrap();
    let link = result["link"].as_str().unwrap().to_owned();
    let curve = result["curves"][0].as_str().unwrap().to_owned();
    h.app.session.selection = vec![Sel::SketchCurve { id: curve.clone(), sketch: None }];
    (h, link, curve)
}

/// SolidCraft's two-colour built-in themes (1-bit and 1-bit Dark): pure black and white, so a few
/// looks other themes tell apart by colour are told apart by text or shape instead.
pub(crate) fn is_two_colour(id: &str) -> bool {
    matches!(id, "1-bit" | "1-bit-dark")
}

/// A theme file with per-tab tables for SolidCraft's tabs (`tests/fixtures/theme-tabs.json`).
pub(crate) fn tab_fixture(base: &str) -> crate::theme_files::ThemeFile {
    let catalog: serde_json::Value = serde_json::from_str(include_str!("../tests/fixtures/theme-tabs.json")).unwrap();
    crate::theme_files::from_value(&catalog[base]).unwrap()
}

/// What lights up with the pointer at `p` ([`crate::viewport::follow_pointer_without_frame`]
/// compares it).
pub(crate) fn lit(h: &Harness, p: egui::Pos2) -> String {
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.expect("the viewport was laid out"));
    crate::viewport::hover_drawn(&crate::viewport::candidate(&h.app, &crate::viewport::pick(&h.app, &proj, p)).map(|(hit, _)| hit))
}

/// Points around `at`, from 10 to 160 screen points away, that light up what `at` does and that
/// `skip` leaves.
pub(crate) fn lit_alike_around(h: &Harness, at: egui::Pos2, skip: impl Fn(egui::Pos2) -> bool) -> Vec<egui::Pos2> {
    let want = lit(h, at);
    (10..=160)
        .step_by(6)
        .flat_map(|r| (0..24).map(move |k| at + egui::Vec2::angled(k as f32 * std::f32::consts::TAU / 24.0) * r as f32))
        .filter(|p| !skip(*p) && lit(h, *p) == want)
        .collect()
}

thread_local! {
    /// How far [`skip_wall_clock`] moved this test's wall clock on.
    static WALL_CLOCK_SKIPPED_MS: std::cell::Cell<f64> = const { std::cell::Cell::new(0.0) };
}

/// Move the wall clock ([`crate::now_ms`]) on by `ms` for this test's thread, as a machine so
/// loaded that `ms` go by between two frames.
pub(crate) fn skip_wall_clock(ms: f64) {
    WALL_CLOCK_SKIPPED_MS.with(|s| s.set(s.get() + ms));
}

/// How far this test's wall clock was moved on ([`crate::now_ms`] adds it).
pub(crate) fn wall_clock_skipped_ms() -> f64 {
    WALL_CLOCK_SKIPPED_MS.with(std::cell::Cell::get)
}

thread_local! {
    /// The status clock of the scenario harness running on this test's thread, in ms.
    static HARNESS_STATUS_CLOCK_MS: std::cell::Cell<Option<f64>> = const { std::cell::Cell::new(None) };
}

/// Sets the harness's status clock, which an app without its own ([`crate::SolveApp::status_clock_ms`]
/// is `None` until its first frame) ages its status message on.
pub(crate) fn set_harness_status_clock(ms: f64) {
    HARNESS_STATUS_CLOCK_MS.with(|c| c.set(Some(ms)));
}

/// The harness's status clock on this thread, if a harness has run.
pub(crate) fn harness_status_clock() -> Option<f64> {
    HARNESS_STATUS_CLOCK_MS.with(std::cell::Cell::get)
}

/// Save the complete native panel, including its feature footer, for requested visual evidence.
pub(crate) fn capture_tool_panel(app: &mut SolveApp, path: std::ffi::OsString) {
    capture_tool_panel_with_card(app, path, None);
}

pub(crate) fn capture_tool_panel_with_card(app: &mut SolveApp, path: std::ffi::OsString, open_card: Option<&str>) {
    let ctx = crate::fonts::test_context();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 3200.0));
    let mut textures = Default::default();
    for index in 0..7 {
        let mut events = Vec::new();
        if let Some(title) = open_card.filter(|_| matches!(index, 3 | 4)) {
            let pos = crate::scenario::handle_at(&format!("dialog:card_header:{title}")).unwrap();
            events.push(egui::Event::PointerMoved(pos));
            events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: index == 3, modifiers: Default::default() });
        } else if index == 5 {
            events.push(egui::Event::PointerGone);
        }
        let frame = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), events, ..Default::default() }, |ui| crate::dialogs::show(app, ui.ctx()));
        crate::ui_kit::test_textures_update(&mut textures, &frame.textures_delta);
        if index == 6 {
            let rect = crate::scenario::rect_of("dialog:header").unwrap().union(crate::scenario::rect_of("dialog:footer").unwrap());
            crate::ui_kit::test_raster(&ctx, frame.shapes, frame.pixels_per_point, rect.expand(5.0), &textures).save(&path).unwrap();
        }
    }
}

/// Simulate the negotiated input profiles at the resolver boundary. This does
/// not exercise device drivers, pointer picking or a running desktop host.
pub(crate) mod replay {
    use crate::{SolveApp, dialogs};
    use cad_geom::{affine, vector};
    use serde_json::Value;
    use solidcraft_manipulation::coverage::{ExactRoutes, Reason, Route, report};
    use solidcraft_manipulation::{Resolver, Sample, Snap, SpanMap};
    use solidcraft_ui_intent::manipulation::{Candidate, Capture, Edit, ManipulationSet, Motion, Operation, VERSION};
    use solidcraft_ui_intent::*;
    use std::collections::BTreeSet;

    pub(crate) struct Session {
        pub canvas: Node,
        pub instance: InstanceEpoch,
        pub sink: IntentSink,
        pub map: SpanMap,
    }

    pub(crate) fn profiles() -> impl Iterator<Item = (InputSource, Option<u16>)> {
        use InputSource::*;
        [Mouse, Finger, Pen, Ray, Hands, Keyboard, Agent].into_iter().map(|s| (s, Some(VERSION))).chain([(Mouse, None)])
    }

    pub(crate) fn caps(source: InputSource) -> HostCaps {
        use InputSource::*;
        let (screen, dimensions, pointer_precision, hover, text_entry) = match source {
            Mouse | Pen => (Screen::Desktop, Dimensions::Flat, PointerPrecision::Fine, true, TextEntry::Cheap),
            Finger => (Screen::Tablet, Dimensions::Flat, PointerPrecision::Coarse, false, TextEntry::Costly),
            Ray | Hands => (Screen::Room, Dimensions::Spatial, PointerPrecision::Coarse, false, TextEntry::None),
            Keyboard | Agent => (Screen::Desktop, Dimensions::Flat, PointerPrecision::Fine, false, TextEntry::Cheap),
        };
        let mut producible = BTreeSet::from([ActKind::Activate, ActKind::Set]);
        if !matches!(source, Keyboard | Agent) {
            producible.insert(ActKind::Canvas);
        }
        HostCaps { inputs: BTreeSet::from([source]), hover, pointer_precision, text_entry, producible, dimensions, screen }
    }

    fn sample(op: &Operation, source: InputSource, map: SpanMap, n: f64) -> Sample {
        let centre = op.datum.origin_mm;
        let axis = match op.motion {
            Motion::Span { direction, .. } => direction,
            Motion::Turn { axis, .. } => axis,
            Motion::Surface(_) | Motion::Translate { .. } => panic!("a pair requires its own exact actions"),
        };
        let side = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]].into_iter().find_map(|unit| vector::unit(vector::cross(axis, unit))).unwrap();
        let (point, normal) = match op.motion {
            Motion::Span { .. } => (affine::translated_point(centre, vector::scaled(axis, map.display(n).unwrap())), side),
            Motion::Turn { .. } => {
                let rotation = affine::rotation(centre, axis, n).unwrap();
                (affine::apply_point(&rotation, affine::translated_point(centre, side)), axis)
            }
            Motion::Surface(_) | Motion::Translate { .. } => panic!("expected a scalar driver"),
        };
        match source {
            InputSource::Hands => Sample::Point(point),
            InputSource::Mouse | InputSource::Pen | InputSource::Finger | InputSource::Ray => {
                Sample::Ray { origin: affine::translated_point(point, vector::scaled(normal, 20.)), direction: vector::scaled(normal, -1.) }
            }
            InputSource::Keyboard | InputSource::Agent => panic!("exact input has no spatial sample"),
        }
    }

    impl Session {
        fn script(&self, source: InputSource, version: Option<u16>, operation: &NodeId, end: Candidate, cancel: bool) -> (Vec<Intent>, Intent) {
            let NodeKind::Canvas { data, fallback, .. } = &self.canvas.kind else { panic!("missing canvas") };
            let set = ManipulationSet::decode_canvas(&self.canvas.id, data, fallback).unwrap();
            // The module knows the operation, but the host must address
            // values using the version-projected description it receives.
            let snapshot = self.canvas.for_manipulation_version(version);
            assert_eq!(snapshot.id, self.canvas.id);
            let fields = match (&snapshot.kind, version) {
                (NodeKind::Canvas { fallback, .. }, Some(VERSION)) => fallback.as_ref(),
                (NodeKind::Group { children, .. }, None) => {
                    let [fields] = children.as_slice() else { panic!("missing projected fallback") };
                    assert_eq!(fields.id, fallback.id);
                    fields
                }
                _ => panic!("unexpected negotiated description"),
            };
            let NodeKind::Group { children, .. } = &fields.kind else { panic!("missing exact fields") };
            let op = set.operations.iter().find(|op| &op.id == operation).unwrap();
            let (field, value, to) = match (&op.motion, &end) {
                (Motion::Span { length, .. }, Candidate::Span(n)) => (length, ValueData::Length(*n), *n),
                (Motion::Turn { angle, .. }, Candidate::Turn(n)) => (angle, ValueData::Angle(*n), *n),
                _ => panic!("operation and destination disagree"),
            };
            let child = children.iter().find(|c| &c.id == field).unwrap();
            let NodeKind::Value(v) = &child.kind else { panic!("missing exact value") };
            let revision = v.revision;
            let NodeKind::Group { children: original, .. } = &fallback.kind else { panic!("missing module fallback") };
            let driver = original.iter().find(|node| node.id == child.id).unwrap();
            assert!(matches!(&driver.kind, NodeKind::Value(value) if value.revision == revision));
            let exact = ExactRoutes { canvas: &self.canvas, pairs: &[], set_at: true, attempt_revision: revision };
            let profile = caps(source);
            let missing = report(&set, &profile, version, ExactRoutes { set_at: false, ..exact }, |_| true);
            assert!(missing.operations.iter().all(|(_, route)| *route == Route::Unsupported(Reason::NoSetAt)));
            let coverage = report(&set, &profile, version, exact, |m| matches!(m, Motion::Span { .. } | Motion::Turn { .. }));
            let (_, route) = coverage.operations.into_iter().find(|(id, _)| *id == operation).unwrap();
            let expected = match (version, source) {
                (None, _) => Route::ExactOnly(Reason::Version),
                (_, InputSource::Keyboard | InputSource::Agent) => Route::ExactOnly(Reason::NoPointer),
                _ => Route::Direct,
            };
            assert_eq!(route, expected, "simulated {source:?} {operation:?}");
            match route {
                Route::Unsupported(reason) => panic!("unsupported simulated route: {reason:?}"),
                Route::ExactOnly(_) => {
                    let entry = |phase| Intent {
                        node: child.id.clone(),
                        instance: self.instance.clone(),
                        phase,
                        act: Act::SetAt { revision, value: value.clone() },
                    };
                    (vec![entry(Phase::Live)], entry(if cancel { Phase::Cancel } else { Phase::Commit }))
                }
                Route::Direct => {
                    let (initial, from) = match v.value {
                        ValueData::Length(n) => (Candidate::Span(n), n),
                        ValueData::Angle(n) => (Candidate::Turn(n), n),
                        _ => panic!("not a scalar quantity"),
                    };
                    let at = |n| sample(op, source, self.map, n);
                    let mut resolver = Resolver::begin(&set, operation, initial, at(from)).unwrap();
                    let mut resolve = |n| match end {
                        Candidate::Span(_) => resolver.resolve_endpoint(at(n), self.map, Snap::Step(0.5), |_| None).unwrap(),
                        Candidate::Turn(_) => resolver.resolve(at(n), Snap::Targets { values: &[n], tolerance: 1e-10 }).unwrap(),
                        Candidate::Surface(_) | Candidate::Translate(_) => panic!("expected a scalar driver"),
                    };
                    let middle = resolve(from.midpoint(to));
                    let value = resolve(to);
                    assert_eq!(value, end, "simulated {source:?} {operation:?}");
                    let capture = Capture { id: 1, revision };
                    let post = |edit: Edit| edit.intent(self.instance.clone(), self.canvas.id.clone()).unwrap();
                    let events = vec![
                        post(Edit::Begin { operation: operation.clone(), capture }),
                        post(Edit::Update { capture, sequence: 1, value: middle }),
                        post(Edit::Update { capture, sequence: 2, value: value.clone() }),
                    ];
                    (events, post(if cancel { Edit::Cancel { capture } } else { Edit::Commit { capture, sequence: 3, value } }))
                }
            }
        }
    }

    type Commands = Vec<(String, Value)>;

    fn commands(app: &SolveApp) -> (Commands, Commands) {
        let d = app.dialog.as_ref().unwrap();
        (dialogs::preview_commands(app, d).unwrap(), dialogs::apply_commands(app, d).unwrap())
    }

    /// Compare both the live preview and settled payload in one dialog.
    /// The caller executes the common command once and verifies its Undo.
    pub(crate) fn scalar(
        app: &mut SolveApp,
        operation: NodeId,
        end: Candidate,
        open: impl Fn(&mut SolveApp) -> Session,
        flush: impl Fn(&mut SolveApp) -> Result<(), String>,
        can_apply: impl Fn(&SolveApp, &dialogs::Dialog) -> bool,
    ) -> Commands {
        let original = app.dialog.clone();
        let before = commands(app);
        let doc = app.session.doc.clone();
        let history = app.session.undo.len();
        let mut expected = None;
        for (source, version) in profiles() {
            for batched in [true, false] {
                for cancel in [true, false] {
                    app.dialog.clone_from(&original);
                    let session = open(app);
                    let (events, finish) = session.script(source, version, &operation, end.clone(), cancel);
                    for event in events {
                        session.sink.post(event).unwrap();
                        if !batched {
                            flush(app).unwrap();
                        }
                    }
                    if batched {
                        flush(app).unwrap();
                    }
                    assert!(!can_apply(app, app.dialog.as_ref().unwrap()));
                    let live = commands(app);
                    assert_ne!(live.0, before.0);
                    assert_ne!(live.1, before.1);
                    if let Some(reference) = &expected {
                        assert_eq!(&live, reference, "simulated {source:?}, batched={batched}");
                    } else {
                        expected = Some(live.clone());
                    }
                    assert_eq!(app.session.doc, doc);
                    assert_eq!(app.session.undo.len(), history);
                    session.sink.post(finish).unwrap();
                    flush(app).unwrap();
                    assert!(can_apply(app, app.dialog.as_ref().unwrap()));
                    assert_eq!(&commands(app), if cancel { &before } else { &live });
                    assert_eq!(app.session.doc, doc);
                    assert_eq!(app.session.undo.len(), history);
                }
            }
        }
        let (preview, apply) = expected.unwrap();
        assert_eq!(app.session.doc, doc);
        assert_eq!(app.session.undo.len(), history);
        let _ = app.session.preview(&preview).unwrap();
        assert_eq!(apply.len(), 1);
        apply
    }
}
