//! The command palette's ranking is worked out once per query and inputs, not at every frame.

use super::command_search::{CommandSearch, search};
use crate::SolveApp;
use serde_json::json;
use std::cell::Cell;

thread_local! {
    /// How many times this thread scored and sorted the commands for a query.
    pub(super) static RANKINGS: Cell<usize> = const { Cell::new(0) };
}

/// Frames the measurement asks for each query's results.
const FRAMES: u32 = 200;

fn rankings() -> usize {
    RANKINGS.with(Cell::get)
}

fn app() -> SolveApp {
    SolveApp::new(solidcraft_engine::Session::default(), Default::default())
}

/// The rows a window that never ranked before gives for `query`, after `setup`. Its ranking runs
/// on this thread too: it is left out of the count, which is the tested window's.
fn fresh(query: &str, setup: impl Fn(&mut SolveApp)) -> Vec<super::command_search::SearchMatch> {
    let counted = rankings();
    let mut app = app();
    setup(&mut app);
    let rows = search(&app, query);
    RANKINGS.with(|n| n.set(counted));
    rows
}

#[test]
fn quick_measurement_is_searchable_by_name_and_task() {
    let app = app();
    for query in ["Quick Measurement", "quickmeasure", "measure on selection", "edge length", "selection measurements", "automatic measurement"] {
        assert!(search(&app, query).iter().any(|row| row.0 == "view.quick_measure"), "{query}");
    }
    assert_eq!(search(&app, "measure").first().map(|row| row.0), Some("inspect.measure"));
}

/// A name read on a ribbon button finds its command, where the button shortens it, and so do
/// the names a button or window had before (#39154).
#[test]
fn a_ribbon_button_name_and_a_former_name_find_the_command() {
    let app = app();
    let finds = |query: &str, id: &str| {
        let rows = search(&app, query);
        assert!(rows.iter().any(|row| row.0 == id), "{query:?} finds {id}: {rows:?}");
    };
    for (query, id) in [
        ("Constr. Line", "sketch.construction_line"),
        ("Save View", "view.save"),
        ("Sketch Report", "sketch.inspect"),
        ("New Sketch", "sketch.create"),
        ("Mass Center", "inspect.center_of_mass"),
        ("Resize Part", "parts.resize"),
        ("Stock", "solid.bounding_solid"),
    ] {
        finds(query, id);
    }
    // The command's own name still comes first.
    assert_eq!(search(&app, "extrude").first().map(|row| row.0), Some("solid.extrude"));
}

/// The names #39154 decided: the ribbon button, its tooltip, menus and command search say the same,
/// and a name the command had before still finds it, in English and in the window's language.
fn one_name(id: &str, name: &str, button: &str, former: &[&str]) {
    let app = app();
    let command = solidcraft_engine_app::find_command(id).unwrap();
    assert_eq!(command.label, name, "{id}: the name in tooltips, menus and search");
    let family = crate::sketch_families::family(id).filter(|family| family.commands.first() == Some(&id));
    let shown = family.map_or_else(|| crate::workspace::ribbon_button_label(command), crate::workspace::ribbon_family_label);
    assert_eq!(shown, button, "{id}: the ribbon button");
    for query in [name, button].iter().chain(former) {
        let rows = search(&app, query);
        assert!(rows.iter().take(3).any(|row| row.0 == id && row.1 == name), "{query:?} finds {id}: {:?}", rows.iter().take(5).collect::<Vec<_>>());
    }
    // In every language the row is headed by the command's own name, and English finds it there too.
    for language in ["ar", "de", "he", "ja", "ko", "vi", "zh"] {
        let _language = solidcraft_ui_text::scope(language);
        let shown = solidcraft_ui_text::tr_command(id, name);
        for query in former {
            let rows = search(&app, query);
            assert!(rows.iter().any(|row| row.0 == id && row.1 == shown), "{language}: {query:?} finds {id}");
        }
    }
}

fn found_in_german(query: &str, id: &str) {
    let app = app();
    let _german = solidcraft_ui_text::scope("de");
    assert!(search(&app, query).iter().any(|row| row.0 == id), "{query:?} finds {id}");
}

#[test]
fn new_sketch_has_one_name() {
    one_name("sketch.create", "New Sketch", "New Sketch", &["Create Sketch"]);
    // The first row, as scripts and habits press Enter after the old name.
    assert_eq!(search(&app(), "Create Sketch").first().map(|row| row.0), Some("sketch.create"));
    found_in_german("Neue Skizze", "sketch.create");
    found_in_german("Skizze erstellen", "sketch.create");
}

/// The button has no room for "Save Named View", so it says Save View, as its neighbour says
/// Restore View.
#[test]
fn save_named_view_has_one_name() {
    one_name("view.save", "Save Named View", "Save View", &["New Named View"]);
    found_in_german("Neue benannte Ansicht", "view.save");
}

/// The button has no room for "Construction", so it abbreviates it.
#[test]
fn construction_line_has_one_name() {
    one_name("sketch.construction_line", "Construction Line", "Constr. Line", &["X-Lines"]);
    found_in_german("Hilfslinien", "sketch.construction_line");
}

#[test]
fn sketch_report_has_one_name() {
    one_name("sketch.inspect", "Sketch Report", "Sketch Report", &["Inspect Sketch"]);
    found_in_german("Skizze prüfen", "sketch.inspect");
}

/// It had the name of another command, Point Clouds, which lists them.
#[test]
fn point_cloud_has_one_name() {
    one_name("pointcloud.insert", "Point Cloud", "Point Cloud", &["Insert Point Cloud"]);
    assert_eq!(solidcraft_engine_app::find_command("pointcloud.list").unwrap().label, "Point Clouds");
    found_in_german("Punktwolke einfügen", "pointcloud.insert");
}

/// The title bar, Help, Home, a failed command, the crash window and the report's own window say
/// "Report a problem", in every language they are written in.
#[test]
fn report_a_problem_has_one_name() {
    one_name("diagnostics.report_issue", "Report a Problem", "Report a Problem", &["Report a bug", "Report an Issue", "Create Issue"]);
    for language in ["en", "ar", "de", "he", "ja", "ko", "vi", "zh"] {
        let locale = solidcraft_ui_text::Locale::for_language(language);
        let name = |id: &str| locale.text(id).trim_matches('…').to_lowercase();
        for id in [
            "ui.report_a_bug",
            "home.report_issue",
            "report.report_action",
            "crash.report",
            "ui.crash_card.report",
            "Create Issue…",
            "Report an Issue…",
            "cmd.diagnostics_report_issue",
        ] {
            assert_eq!(name(id), name("report.title"), "{language}: {id}");
        }
    }
}

#[test]
fn the_same_query_reuses_its_ranking_until_what_it_reads_changes() {
    let mut app = app();
    let before = rankings();
    let first = search(&app, "fil");
    assert_eq!(rankings(), before + 1, "the first call ranks the commands");
    for _ in 0..5 {
        assert_eq!(search(&app, "fil"), first, "the same rows, in the same order");
    }
    assert_eq!(search(&app, "  FIL "), first, "the same query once trimmed and lowered");
    assert_eq!(rankings(), before + 1, "nothing changed: no new ranking");
    assert_eq!(first, fresh("fil", |_| {}), "the same rows as a window that never ranked");

    // Another query ranks again, and so does going back to the first one.
    let fill = search(&app, "fill");
    assert_eq!(rankings(), before + 2);
    assert_eq!(fill, fresh("fill", |_| {}));
    assert_eq!(search(&app, "fil"), first);
    assert_eq!(rankings(), before + 3);

    // A command run from the box moves up the recent list: the order follows.
    let used = |app: &mut SolveApp| {
        app.sbox.used("solid.shell");
        app.sbox.used("solid.revolve");
    };
    used(&mut app);
    let all = search(&app, "");
    assert_eq!(rankings(), before + 4);
    assert_eq!((all[0].0, all[1].0), ("solid.revolve", "solid.shell"));
    assert_eq!(all, fresh("", used));
    assert_eq!(search(&app, ""), all);
    assert_eq!(rankings(), before + 4);

    // A change to the design changes which commands can run now (Undo, say).
    let boxed = |app: &mut SolveApp| {
        used(app);
        app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0]})).expect("a box");
    };
    boxed(&mut app);
    let after_box = search(&app, "");
    assert_eq!(rankings(), before + 5, "what can run changed: ranked again");
    assert_eq!(after_box, fresh("", boxed));
    assert_eq!(search(&app, ""), after_box);
    assert_eq!(rankings(), before + 5);
}

#[test]
fn the_ranking_follows_the_language_and_the_workspace() {
    let mut app = app();
    let before = rankings();
    let english = search(&app, "ex");
    {
        let _ja = solidcraft_ui_text::scope("ja");
        let japanese = search(&app, "ex");
        assert_eq!(rankings(), before + 2, "another language: ranked again");
        assert_eq!(japanese, fresh("ex", |_| {}), "the labels of that language");
        assert_eq!(search(&app, "ex"), japanese);
        assert_eq!(rankings(), before + 2);
    }
    {
        let _resolved = solidcraft_ui_text::resolved_labels();
        let resolved = search(&app, "ex");
        assert_eq!(rankings(), before + 3, "labels given back as they are: ranked again");
        assert_eq!(resolved, fresh("ex", |_| {}));
    }
    assert_eq!(search(&app, "ex"), english);
    assert_eq!(rankings(), before + 4);

    let drawing = |app: &mut SolveApp| crate::workspace::enter(app, "drawing").unwrap();
    drawing(&mut app);
    let rows = search(&app, "");
    assert_eq!(rankings(), before + 5, "another workspace lists other commands");
    assert!(rows.iter().all(|row| !row.0.starts_with("solid.")), "{rows:?}");
    assert_eq!(rows, fresh("", drawing));
}

/// The open palette asks for its results at every frame; it ranks the commands once.
#[test]
fn the_open_palette_does_not_rank_again_at_every_frame() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.call("ui.palette", json!({}));
    h.app.sbox.text = "extrude".into();
    let before = rankings();
    h.frames(3);
    let ranked = rankings();
    assert!(ranked > before, "the open palette ranks the commands for its query");
    h.frames(10);
    assert_eq!(rankings(), ranked, "nothing changed: the next frames reuse the ranking");
    assert!(crate::scenario::rect_of("menu:solid.extrude").is_some(), "the results are still shown");
}

/// PERF: what the open palette's results cost a frame, for a few queries.
/// `cargo test -p solidcraft-ui-egui --lib -- modules::command_search_tests::palette_results_per_frame --ignored --nocapture`
#[test]
#[ignore = "measurement"]
fn palette_results_per_frame() {
    let mut app = app();
    app.sbox.used("solid.extrude");
    app.sbox.used("solid.fillet");
    let module = CommandSearch::new().unwrap();
    let mut total = std::time::Duration::ZERO;
    for query in ["", "ext", "fillet", "constrain", "sketch line", "zzqx"] {
        let rows = module.results(&app, query).into_rows().len();
        let start = std::time::Instant::now();
        for _ in 0..FRAMES {
            std::hint::black_box(module.results(&app, query));
        }
        let elapsed = start.elapsed();
        total += elapsed;
        println!("PERF palette query {query:?}: {:.1} us/frame ({rows} rows)", elapsed.as_secs_f64() * 1e6 / f64::from(FRAMES));
    }
    println!("PERF palette all queries: {:.1} us/frame", total.as_secs_f64() * 1e6 / f64::from(FRAMES * 6));
}
