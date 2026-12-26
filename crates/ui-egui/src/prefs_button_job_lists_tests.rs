//! The 3D mouse Buttons table builds its pickers' rows once per table, not once per picker
//! (#28119). The old per-picker code is kept here as the reference the shared rows must match.

use super::{
    BUTTON_JOB_LISTS_BUILT, BUTTON_JOB_PICKERS_DRAWN, ButtonJobLists, button_job_entries, button_job_label, button_job_value, distinct_job_labels,
    picked_job, picked_label,
};
use crate::SolveApp;
use crate::space_mouse::{ButtonJob, ButtonKey};
use serde_json::json;

/// The SpaceMouse Enterprise: every key has a press and a held picker.
const ENTERPRISE: &str = "smed 256f:c633";

/// The rows as the old `button_job_entries` built them, for every picker, every frame.
fn old_button_job_entries(app: &SolveApp, long: bool) -> (Vec<Option<ButtonJob>>, Vec<(String, String)>) {
    let views = ["home", "fit", "top", "front", "right", "left", "back", "bottom", "iso"].map(|view| ButtonJob::View(view.into()));
    let keys =
        [ButtonKey::Esc, ButtonKey::Shift, ButtonKey::Ctrl, ButtonKey::Alt, ButtonKey::Enter, ButtonKey::Delete, ButtonKey::Tab, ButtonKey::Space]
            .map(ButtonJob::Key);
    let commands = solidcraft_engine::command_specs().into_iter().map(|spec| ButtonJob::Command(spec.id.into()));
    let jobs: Vec<Option<ButtonJob>> =
        [None, Some(ButtonJob::Settings)].into_iter().chain(views.into_iter().chain(keys).chain(commands).map(Some)).collect();
    let entries = jobs.iter().map(|job| (button_job_value(job.as_ref()), button_job_label(app, long, job.as_ref()))).collect();
    (jobs, distinct_job_labels(app, entries))
}

/// The old picker's closed label: its own rows' label for `current`, else the job's own.
fn old_shown_in(entries: &[(String, String)], app: &SolveApp, long: bool, current: Option<&ButtonJob>) -> String {
    picked_label(entries, &button_job_value(current), || button_job_label(app, long, current))
}

/// The old picker's closed label, from rows it built for itself.
fn old_shown(app: &SolveApp, long: bool, current: Option<&ButtonJob>) -> String {
    old_shown_in(&old_button_job_entries(app, long).1, app, long, current)
}

/// The old picker's answer to a chosen value: the first of its own jobs with that value.
fn old_pick_in(jobs: Vec<Option<ButtonJob>>, chosen: &str) -> Option<Option<ButtonJob>> {
    jobs.into_iter().find(|job| button_job_value(job.as_ref()) == chosen)
}

/// The old picker's answer, from jobs it built for itself.
fn old_pick(app: &SolveApp, long: bool, chosen: &str) -> Option<Option<ButtonJob>> {
    old_pick_in(old_button_job_entries(app, long).0, chosen)
}

/// The new picker's closed label, from the shared rows.
fn new_shown(app: &SolveApp, lists: &ButtonJobLists, long: bool, current: Option<&ButtonJob>) -> String {
    let (_, entries) = lists.get(app, long);
    picked_label(entries, &button_job_value(current), || button_job_label(app, long, current))
}

/// A fixed-seed xorshift, so a failure replays.
struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next_u64() % u64::try_from(n.max(1)).unwrap_or(1)).unwrap_or(0)
    }

    fn flag(&mut self) -> bool {
        self.next_u64().is_multiple_of(2)
    }
}

fn app_in(language: &str) -> SolveApp {
    let mut app = SolveApp::new(Default::default(), Default::default());
    app.preferences.language = language.into();
    app
}

fn take(counter: &'static std::thread::LocalKey<std::cell::Cell<usize>>) -> usize {
    counter.with(|count| count.replace(0))
}

/// Jobs no row offers, or offers under a value spelled another way.
fn unlisted_jobs() -> Vec<ButtonJob> {
    vec![
        ButtonJob::Command("no.such.command".into()),
        ButtonJob::Command(String::new()),
        ButtonJob::Command(" solid.extrude ".into()),
        ButtonJob::Command("SOLID.EXTRUDE".into()),
        ButtonJob::View("sideways".into()),
        ButtonJob::View(String::new()),
        ButtonJob::View("ISO".into()),
    ]
}

/// Chosen values no row has, or that only look like one.
fn unlisted_values() -> Vec<String> {
    [
        "",
        "none ",
        "None",
        "settings:",
        "view:",
        "view:ISO",
        "key:esc",
        "key:Esc ",
        "cmd:",
        "cmd:no.such.command",
        "cmd:SOLID.EXTRUDE",
        "cmd: solid.extrude",
    ]
    .map(String::from)
    .into()
}

#[test]
fn the_shared_rows_are_the_rows_each_picker_built() {
    for language in ["en", "fr", "de", "system"] {
        let app = app_in(language);
        let lists = ButtonJobLists::default();
        take(&BUTTON_JOB_LISTS_BUILT);
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        for _ in 0..16 {
            let long = rng.flag();
            assert_eq!(lists.get(&app, long), &old_button_job_entries(&app, long), "{language}, long {long}");
        }
        for long in [false, true] {
            assert_eq!(lists.get(&app, long), &old_button_job_entries(&app, long), "{language}, long {long}");
            assert_eq!(lists.get(&app, long), &button_job_entries(&app, long), "{language}, long {long}");
        }
        // Two lists built for the table, the rest are the reference's and the direct call's.
        assert_eq!(take(&BUTTON_JOB_LISTS_BUILT), 2 + 2, "{language}: one build per column");
    }
}

#[test]
fn a_picker_shows_the_label_it_showed_before() {
    for language in ["en", "fr"] {
        let app = app_in(language);
        let lists = ButtonJobLists::default();
        let (mut currents, _) = old_button_job_entries(&app, false);
        currents.extend(unlisted_jobs().into_iter().map(Some));
        // Every row's job and each job no row offers, against one reference build per column.
        for long in [false, true] {
            let (_, old_entries) = old_button_job_entries(&app, long);
            for current in &currents {
                let old = old_shown_in(&old_entries, &app, long, current.as_ref());
                assert_eq!(new_shown(&app, &lists, long, current.as_ref()), old, "{language}, long {long}: {current:?}");
            }
        }
        // Fixed-seed picks against a reference that builds its rows for each picker, as before.
        let mut rng = Rng(0x2545_f491_4f6c_dd1d);
        for _ in 0..32 {
            let (long, current) = (rng.flag(), &currents[rng.below(currents.len())]);
            assert_eq!(new_shown(&app, &lists, long, current.as_ref()), old_shown(&app, long, current.as_ref()), "{current:?}");
        }
    }
}

#[test]
fn a_picked_value_names_the_job_it_named_before() {
    let app = app_in("en");
    let lists = ButtonJobLists::default();
    for long in [false, true] {
        let (old_jobs, entries) = old_button_job_entries(&app, long);
        let mut values: Vec<String> = entries.into_iter().map(|(value, _)| value).collect();
        values.extend(unlisted_values());
        for value in &values {
            assert_eq!(picked_job(&lists.get(&app, long).0, value), old_pick_in(old_jobs.clone(), value), "long {long}: {value:?}");
        }
        let mut rng = Rng(0xd1b5_4a32_d192_ed03);
        for _ in 0..16 {
            let value = &values[rng.below(values.len())];
            assert_eq!(picked_job(&lists.get(&app, long).0, value), old_pick(&app, long, value), "long {long}: {value:?}");
        }
    }
    // A value no row has picks nothing; an empty list has none; the first equal row wins.
    assert_eq!(picked_job(&lists.get(&app, false).0, "cmd:no.such.command"), None);
    assert_eq!(picked_job(&[], "none"), None);
    assert_eq!(picked_job(&[None], "none"), Some(None));
    assert_eq!(picked_job(&[Some(ButtonJob::Settings)], "settings"), Some(Some(ButtonJob::Settings)));
    let twice = [Some(ButtonJob::Command("solid.extrude".into())), Some(ButtonJob::Command("solid.extrude".into())), None];
    assert_eq!(picked_job(&twice, "cmd:solid.extrude"), old_pick_in(twice.to_vec(), "cmd:solid.extrude"));
}

/// The Buttons section on the 3D mouse page for `device`, in English, after it has settled.
fn buttons_page(device: &str) -> crate::scenario::Harness {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.call("ui.prefs", json!({"language": "en"}));
    h.app.space_mouse.device = Some(device.into());
    h.call("ui.resize", json!({"width": 1600, "height": 4000}));
    crate::prefs::open_at(&mut h.app, crate::prefs::PAGE_MOUSE3D);
    h.frames(10);
    h
}

/// (pickers drawn, lists built) over `frames` frames.
fn count_frames(h: &mut crate::scenario::Harness, frames: usize) -> (usize, usize) {
    take(&BUTTON_JOB_PICKERS_DRAWN);
    take(&BUTTON_JOB_LISTS_BUILT);
    h.frames(frames);
    (take(&BUTTON_JOB_PICKERS_DRAWN), take(&BUTTON_JOB_LISTS_BUILT))
}

#[test]
fn a_frame_builds_the_rows_once_per_column_not_once_per_picker() {
    let mut h = buttons_page(ENTERPRISE);
    let (drawn, built) = count_frames(&mut h, 1);
    // Each picker built its own rows before, so `built` was `drawn`.
    assert!(drawn >= 20, "the Enterprise's press and held pickers are drawn: {drawn}");
    assert!(built >= 1, "the pickers' rows are built: {built}");
    assert!(built * 10 <= drawn, "{built} builds for {drawn} pickers");
    assert!(h.widget("As a short press").is_some(), "the held pickers show their label");
}

#[test]
fn a_held_job_picked_in_the_shared_rows_is_saved() {
    let mut h = buttons_page(ENTERPRISE);
    // Button 3 held shows its measured view; the list's entry is the one outside the pickers' column.
    let column = h.widget("Bottom").expect("button 3's held job")[0];
    h.step(&json!({"widget": "Bottom"})).expect("button 3's held job");
    h.frames(3);
    let open = h.widgets("As a short press");
    let [x, y] = open.iter().copied().find(|&[x, _]| x != column).expect("the no-long-job entry in the list");
    h.call("ui.click", json!({"x": x, "y": y}));
    h.frames(3);
    let long = h.app.preferences.space_mouse_long_buttons.get(ENTERPRISE).cloned().unwrap_or_default();
    assert_eq!(long.get(&3), None, "button 3 held now does its short job: {long:?}");
    assert_eq!(long.get(&5), Some(&ButtonJob::View("left".into())), "the other long jobs kept");
}

/// Prints the counts per frame of the Enterprise's Buttons table:
/// `cargo test -p solidcraft-ui-egui --lib prefs::button_job_lists_tests -- --ignored --nocapture`.
#[test]
#[ignore = "bench: prints the counts"]
fn bench_button_job_lists() {
    const FRAMES: usize = 20;
    let mut h = buttons_page(ENTERPRISE);
    let (drawn, built) = count_frames(&mut h, FRAMES);
    let rows = button_job_entries(&h.app, false).0.len();
    let speedup = |before: usize, after: usize| if after == 0 { 0.0 } else { before as f64 / after as f64 };
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    println!("| Lists built, {FRAMES} frames | {drawn} | {built} | {:.1}x |", speedup(drawn, built));
    println!("| Rows labelled, {FRAMES} frames ({rows} a list) | {} | {} | {:.1}x |", drawn * rows, built * rows, speedup(drawn, built));
    assert!(built * 10 <= drawn, "{built} builds for {drawn} pickers");
}
