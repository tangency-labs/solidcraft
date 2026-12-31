//! The message after a damaged STEP file opened or was inserted: where it stops or which lines
//! could not be read, how many faces came in, and Repair Part for what is open. Programs get the
//! same in the reply's `incomplete` and never see this window.

use serde_json::Value;
use solidcraft_engine::{doc::kernel::api::import, schema::insert_step::Incomplete};

use crate::{SolveApp, ui_kit};

/// Lines, and files of an assembly, named in the message; the reply has the first 100.
const NAMED: usize = 5;

/// The message while it is open.
pub(crate) struct Shown {
    title: String,
    lines: Vec<String>,
    /// The part Repair Part starts with, when one is open.
    repair: Option<String>,
    /// The tab of the design it is about: it shows there alone, and closes with that design
    /// ([`crate::documents::close_design_windows`]).
    tab: u64,
}

/// Show the message, when `reply` is that of a damaged file's open or insert.
pub(crate) fn offer(app: &mut SolveApp, reply: &Value) {
    let Some(lost) = reply.get("incomplete").and_then(|told| serde_json::from_value::<Incomplete>(told.clone()).ok()) else { return };
    let _language = solidcraft_ui_text::scope(&app.preferences.language);
    let bodies = reply.get("bodies").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
    let world = crate::open_meshing::session_world(&app.session);
    let repair = crate::refused_part::needs_repair_among(&app.session.model, &world, bodies);
    let path = reply.get("path").and_then(Value::as_str).unwrap_or_default();
    let name = std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned());
    app.incomplete_file = Some(Shown {
        title: tr!("incomplete_file.title", name = &name),
        lines: sentences(&lost, repair.is_some()),
        repair,
        tab: app.docs.current_tab(),
    });
}

/// The message's sentences: the unit first, because every size depends on it. Of an assembly, each
/// says which part file it is about.
fn sentences(lost: &Incomplete, open: bool) -> Vec<String> {
    // Each damaged file: its name in an assembly, whether it stops early, whether its unit is lost.
    let files: Vec<(Option<&str>, bool, bool)> = if lost.files.is_empty() {
        vec![(None, lost.ends_early, lost.unit_assumed)]
    } else {
        lost.files.iter().map(|f| (Some(f.source_file.as_str()), f.ends_early, f.unit_assumed)).collect()
    };
    let about = |file: Option<&str>, sentence: String| file.map_or_else(|| sentence.clone(), |file| format!("{file}: {sentence}"));
    let mut out: Vec<String> =
        files.iter().filter(|(_, _, unit)| *unit).take(NAMED).map(|(file, ..)| about(*file, tr!("incomplete_file.unit").to_string())).collect();
    for (file, ..) in files.iter().filter(|(_, ends, _)| *ends).take(NAMED) {
        let cut = lost.unreadable.iter().find(|u| u.source_file.as_deref() == *file && u.reason == import::Incomplete::CUT_RECORD);
        let ends =
            cut.map_or_else(|| tr!("incomplete_file.ends_early").to_string(), |u| tr!("incomplete_file.ends_in_line", line = &u.line.to_string()));
        out.push(about(*file, ends));
    }
    let read = lost.faces_read;
    let faces = if lost.faces_missing_at_least > 0 {
        let total = read.saturating_add(lost.faces_missing_at_least);
        tr!("incomplete_file.faces_missing", read = &read.to_string(), total = &total.to_string())
    } else {
        tr!("incomplete_file.faces_read", read = &read.to_string())
    };
    out.push(if open { format!("{faces} {}", tr!("incomplete_file.open")) } else { faces });
    let line = |u: &solidcraft_engine::schema::insert_step::UnreadableRecord| {
        u.source_file.as_ref().map_or_else(|| u.line.to_string(), |file| format!("{} ({file})", u.line))
    };
    if let Some(first) = lost.unreadable.first() {
        let lines: Vec<String> = lost.unreadable.iter().take(NAMED).map(line).collect();
        out.push(if lost.unreadable_total == 1 {
            tr!("incomplete_file.not_read_one", line = &line(first))
        } else if lost.unreadable_total <= NAMED {
            tr!("incomplete_file.not_read", lines = &lines.join(", "))
        } else {
            tr!("incomplete_file.not_read_first", count = &lost.unreadable_total.to_string(), lines = &lines.join(", "))
        });
    }
    out
}

/// The window, while the message is open.
pub(crate) fn show(app: &mut SolveApp, ctx: &egui::Context) {
    // Behind another tab it waits for its own.
    let Some(shown) = app.incomplete_file.as_ref().filter(|shown| shown.tab == app.docs.current_tab()) else { return };
    let _language = solidcraft_ui_text::scope(&app.preferences.language);
    let repair = format!("{}…", tr!("cmd.body_repair"));
    let mut confirm = ui_kit::Confirm::new(egui::Id::unique("sc_incomplete_file"), "import", &shown.title).tone(ui_kit::Tone::Warning).actions(
        tr!("incomplete_file.close"),
        "",
        shown.repair.is_some().then_some(repair.as_str()),
    );
    confirm = confirm.secondary_left();
    let (closed, action) = confirm.show(ctx, true, |ui| {
        for line in &shown.lines {
            ui_kit::text(ui, line, ui_kit::Text::Report("incomplete_file_line", false));
        }
    });
    if closed || action != ui_kit::Action::None {
        let part = app.incomplete_file.take().and_then(|shown| shown.repair);
        if let (ui_kit::Action::Apply, Some(part)) = (action, part) {
            crate::refused_part::repair(app, &part);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The plate of #39295, cut off before its last face, opened as the window opens it: the
    /// message says how much came in, the part has the browser's mark, and Close closes it.
    #[test]
    fn a_cut_off_file_opens_with_the_message_and_the_browsers_mark() {
        let dir = std::env::temp_dir().join(format!("sc-incomplete-file-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("plate.step");
        let mut author = solidcraft_engine::Session::default();
        author.execute("solid.box", &serde_json::json!({"length": 40, "width": 24, "height": 10})).unwrap();
        author.execute("file.export_step", &serde_json::json!({"path": path})).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let last_face = text.match_indices("=ADVANCED_FACE(").last().unwrap().0;
        std::fs::write(&path, &text[..last_face + 20]).unwrap();

        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.open_path(path.to_str().unwrap());
        let shown = h.app.incomplete_file.as_ref().unwrap();
        assert_eq!(shown.title, "plate.step was not complete");
        let line = text[..last_face + 20].lines().count();
        let said = [
            format!("The file ends in the middle of line {line}."),
            "5 faces could be read. The part is open.".into(),
            format!("Not read: line {line}."),
        ];
        assert_eq!(shown.lines, said);
        let part = shown.repair.clone().unwrap();
        let world = crate::open_meshing::session_world(&h.app.session);
        assert!(crate::browser_defects::body_tip(&h.app.session.model, world.body(&part).unwrap()).unwrap().warning.is_some());
        h.app.run("file.new", serde_json::json!({})).unwrap();
        std::fs::write(&path, &text).unwrap();
        h.app.incomplete_file = None;
        h.app.open_path(path.to_str().unwrap());
        let faces: Vec<_> = h.app.session.model.state().bodies.iter().map(|b| b.body.face_count()).collect();
        assert_eq!(faces, [6], "the whole file opened");
        assert!(h.app.incomplete_file.is_none(), "a whole file has no message");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Opens `text`, a damaged file, as a person does, and gives the window with its message.
    fn told(path: &std::path::Path, text: &str) -> crate::scenario::Harness {
        std::fs::write(path, text).unwrap();
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.open_path(path.to_str().unwrap());
        assert!(h.app.incomplete_file.is_some());
        h
    }

    fn box_text(path: &std::path::Path) -> String {
        let mut author = solidcraft_engine::Session::default();
        author.execute("solid.box", &serde_json::json!({"length": 40, "width": 24, "height": 10})).unwrap();
        author.execute("file.export_step", &serde_json::json!({"path": path})).unwrap();
        std::fs::read_to_string(path).unwrap()
    }

    /// The message is about one design. It goes when a program replaces that design in its tab,
    /// and does not show over another tab, where Repair Part would find another part of that name.
    #[test]
    fn the_message_stays_with_the_design_it_is_about() {
        let dir = std::env::temp_dir().join(format!("sc-incomplete-stays-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("plate.step");
        let whole = box_text(&path);
        let cut = &whole[..whole.match_indices("=ADVANCED_FACE(").last().unwrap().0 + 20];

        let mut h = told(&path, cut);
        h.app.run("file.new", serde_json::json!({})).unwrap();
        assert!(h.app.incomplete_file.is_none(), "the design is gone, and the message with it");

        let mut h = told(&path, cut);
        h.frames(2);
        assert!(crate::scenario::handle_at("dialog:Close").is_some());
        let own = h.app.docs.active;
        crate::documents::new_tab(&mut h.app);
        h.frames(2);
        assert!(h.app.docs.active != own && crate::scenario::handle_at("dialog:Close").is_none(), "not over another design");
        crate::documents::switch(&mut h.app, own);
        h.frames(2);
        assert!(crate::scenario::handle_at("dialog:Close").is_some(), "back with its own");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A second file is told of by itself: what an earlier import lost is not in its message.
    #[test]
    fn a_later_file_does_not_get_the_earlier_ones_unit() {
        let dir = std::env::temp_dir().join(format!("sc-incomplete-unit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("plate.step");
        let whole = box_text(&path);
        let open_ended = whole.replace("ENDSEC;\nEND-ISO-10303-21;", "");
        let unit = whole.lines().find(|l| l.contains("LENGTH_UNIT()") && l.contains("SI_UNIT(")).unwrap();
        let lost_unit = open_ended.replace(unit, &unit.replace("SI_UNIT(", "SI_UNIT(?"));
        let mut h = told(&path, &lost_unit);
        let of = |h: &crate::scenario::Harness| h.app.incomplete_file.as_ref().unwrap().lines.clone();
        assert!(of(&h)[0].starts_with("The unit of length could not be read."), "{:?}", of(&h));
        let second = dir.join("second.step");
        std::fs::write(&second, open_ended).unwrap();
        h.app.insert_path(second.to_str().unwrap());
        assert_eq!(of(&h), ["The file ends before its closing line.", "6 faces could be read."]);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The web's design links ask for the load's result and are still a person's open; a program's
    /// open is answered and shows nothing.
    #[test]
    fn a_linked_file_shows_the_message_and_a_programs_open_does_not() {
        let dir = std::env::temp_dir().join(format!("sc-incomplete-linked-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("plate.step");
        let open_ended = box_text(&path).replace("ENDSEC;\nEND-ISO-10303-21;", "");
        std::fs::write(&path, open_ended).unwrap();
        for linked in [false, true] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            let path = path.to_str().unwrap();
            let reply = if linked { h.app.open_linked_design(path, "plate".into()) } else { h.app.open_path_answered(path) };
            let mut answer = None;
            for _ in 0..2000 {
                h.frames(1);
                answer = reply.try_recv().ok();
                if answer.is_some() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert_eq!(answer.unwrap()["ok"], true);
            assert_eq!(h.app.incomplete_file.is_some(), linked);
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn many_unread_lines_are_counted_and_the_first_named() {
        crate::i18n::install();
        let _language = solidcraft_ui_text::scope("en");
        let lost = |incomplete: Value| serde_json::from_value::<Incomplete>(incomplete).unwrap();
        let record = |line: usize| serde_json::json!({"line": line, "record": line, "reason": "expected `)`"});
        let many: Vec<_> = (11..19).map(record).collect();
        let many = serde_json::json!({"ends_early": false, "unreadable": many, "unreadable_total": 8, "faces_read": 40, "faces_missing_at_least": 3});
        assert_eq!(
            sentences(&lost(many), true),
            ["40 of at least 43 faces could be read. The part is open.", "8 records could not be read. The first are in lines 11, 12, 13, 14, 15."]
        );
        let one = serde_json::json!({
            "ends_early": false, "unreadable": [record(11)], "unreadable_total": 1, "faces_read": 7, "faces_missing_at_least": 0, "unit_assumed": true
        });
        assert_eq!(
            sentences(&lost(one), false),
            [
                "The unit of length could not be read. Sizes are taken as millimeters. Please check one dimension.",
                "7 faces could be read.",
                "Not read: line 11."
            ]
        );
    }

    /// Two damaged part files of an assembly: each is named with what it lost.
    #[test]
    fn an_assemblys_message_says_which_file_lost_what() {
        crate::i18n::install();
        let _language = solidcraft_ui_text::scope("en");
        let lost: Incomplete = serde_json::from_value(serde_json::json!({
            "ends_early": true, "unreadable_total": 2, "faces_read": 11, "faces_missing_at_least": 0, "unit_assumed": true,
            "unreadable": [
                {"source_file": "a.stp", "line": 90, "record": 80, "reason": import::Incomplete::CUT_RECORD},
                {"source_file": "b.stp", "line": 12, "record": 3, "reason": "expected `)`"}
            ],
            "files": [{"source_file": "a.stp", "ends_early": true}, {"source_file": "b.stp", "ends_early": false, "unit_assumed": true}]
        }))
        .unwrap();
        assert_eq!(
            sentences(&lost, true),
            [
                "b.stp: The unit of length could not be read. Sizes are taken as millimeters. Please check one dimension.",
                "a.stp: The file ends in the middle of line 90.",
                "11 faces could be read. The part is open.",
                "Not read: lines 90 (a.stp), 12 (b.stp)."
            ]
        );
    }
}
