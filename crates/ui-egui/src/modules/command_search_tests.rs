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

/// Every term someone may know the tools by finds both `tools`.
fn found_by_pmi_and_tolerancing_terms(app: &SolveApp, tools: [&str; 2]) {
    for query in ["PMI", "GD&T", "GDT", "ISO GPS", "product manufacturing information"] {
        let rows = search(app, query);
        for id in tools {
            assert!(rows.iter().any(|row| row.0 == id), "{query} should find {id}");
        }
    }
}

#[test]
fn model_annotations_are_searchable_by_pmi_and_tolerancing_terms() {
    found_by_pmi_and_tolerancing_terms(&app(), ["annotation.frame.add", "annotation.datum.add"]);
}

#[test]
fn drawing_annotations_are_searchable_by_pmi_and_tolerancing_terms() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 3})).unwrap();
    h.call("ui.workspace", json!({"workspace": "drawing"}));
    h.app.run("drawing.create", json!({})).unwrap();
    h.frames(3);
    // In German too, where the tools have other names. The search reads this thread's language.
    for language in ["en", "de"] {
        h.app.preferences.language = language.into();
        let _language = solidcraft_ui_text::scope(language);
        let named = search(&h.app, "PMI").iter().any(|row| row.0 == "drawing.datum" && row.1 == "Datum Feature");
        assert_eq!(named, language == "en", "{language}: the tool has its {language} name");
        found_by_pmi_and_tolerancing_terms(&h.app, ["drawing.gdt", "drawing.datum"]);
    }
}

#[test]
fn quick_measurement_is_searchable_by_name_and_task() {
    let app = app();
    for query in ["Quick Measurement", "quickmeasure", "measure on selection", "edge length", "selection measurements", "automatic measurement"] {
        assert!(search(&app, query).iter().any(|row| row.0 == "view.quick_measure"), "{query}");
    }
    assert_eq!(search(&app, "measure").first().map(|row| row.0), Some("inspect.measure"));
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
