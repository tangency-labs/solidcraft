//! The message after a damaged STEP file opened or was inserted: where it stops or which lines
//! could not be read, how many faces came in, and Repair Part for what is open. Programs get the
//! same in the reply's `incomplete` and never see this window.

use serde_json::Value;
use solidcraft_engine::doc::kernel::{IssueKind, api::import::Incomplete};

use crate::{SolveApp, ui_kit};

/// Lines named in the message; the reply has the first 100.
const LINES: usize = 5;

/// The message while it is open.
pub(crate) struct Shown {
    title: String,
    lines: Vec<String>,
    /// The part Repair Part starts with, when one is open.
    repair: Option<String>,
}

/// Show the message, when `reply` is that of a damaged file's open or insert.
pub(crate) fn offer(app: &mut SolveApp, reply: &Value) {
    let Some(told) = reply.get("incomplete") else { return };
    let _language = solidcraft_ui_text::scope(&app.preferences.language);
    // The reply counts for every file of an assembly. Only the import's own report says at which
    // line its file stops.
    let reports = || app.session.model.results.iter().rev().filter_map(|r| r.import_report.as_deref()).filter(|r| r.incomplete.is_some());
    let unit_lost = reports().any(|r| r.issues.iter().any(|i| i.kind == IssueKind::UnitAssumed));
    let Some(report) = reports().next().and_then(|r| r.incomplete.as_ref()) else { return };
    let count = |key: &str| told.get(key).and_then(Value::as_u64).unwrap_or(0);
    let bodies = reply.get("bodies").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
    let world = crate::open_meshing::session_world(&app.session);
    let repair = crate::refused_part::needs_repair_among(&app.session.model, &world, bodies);
    let path = reply.get("path").and_then(Value::as_str).unwrap_or_default();
    let name = std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned());
    app.incomplete_file = Some(Shown {
        title: tr!("incomplete_file.title", name = &name),
        lines: sentences(report, unit_lost, count("faces_read"), count("faces_missing_at_least"), repair.is_some()),
        repair,
    });
}

/// The message's sentences: the unit first, because every size depends on it.
fn sentences(lost: &Incomplete, unit_lost: bool, read: u64, missing: u64, open: bool) -> Vec<String> {
    let mut out = Vec::new();
    if unit_lost {
        out.push(tr!("incomplete_file.unit").to_string());
    }
    if let Some(line) = lost.ends_at_line {
        let inside = lost.unreadable.last().is_some_and(|u| u.line == line && u.reason == Incomplete::CUT_RECORD);
        out.push(if inside { tr!("incomplete_file.ends_in_line", line = &line.to_string()) } else { tr!("incomplete_file.ends_early").to_string() });
    }
    let faces = if missing > 0 {
        tr!("incomplete_file.faces_missing", read = &read.to_string(), total = &read.saturating_add(missing).to_string())
    } else {
        tr!("incomplete_file.faces_read", read = &read.to_string())
    };
    out.push(if open { format!("{faces} {}", tr!("incomplete_file.open")) } else { faces });
    if let Some(first) = lost.unreadable.first() {
        let lines: Vec<String> = lost.unreadable.iter().take(LINES).map(|u| u.line.to_string()).collect();
        out.push(if lost.unreadable_total == 1 {
            tr!("incomplete_file.not_read_one", line = &first.line.to_string())
        } else if lost.unreadable_total <= LINES {
            tr!("incomplete_file.not_read", lines = &lines.join(", "))
        } else {
            tr!("incomplete_file.not_read_first", count = &lost.unreadable_total.to_string(), lines = &lines.join(", "))
        });
    }
    out
}

/// The window, while the message is open.
pub(crate) fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(shown) = app.incomplete_file.as_ref() else { return };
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

    #[test]
    fn many_unread_lines_are_counted_and_the_first_named() {
        crate::i18n::install();
        let _language = solidcraft_ui_text::scope("en");
        let record =
            |line: usize| solidcraft_engine::doc::kernel::api::import::UnreadableRecord { line, record: line as u64, reason: "expected `)`".into() };
        let mut lost = Incomplete { unreadable: (11..19).map(record).collect(), unreadable_total: 8, ..Incomplete::default() };
        assert_eq!(
            sentences(&lost, false, 40, 3, true),
            ["40 of at least 43 faces could be read. The part is open.", "8 records could not be read. The first are in lines 11, 12, 13, 14, 15."]
        );
        lost.unreadable.truncate(1);
        lost.unreadable_total = 1;
        assert_eq!(
            sentences(&lost, true, 7, 0, false),
            [
                "The unit of length could not be read. Sizes are taken as millimeters. Please check one dimension.",
                "7 faces could be read.",
                "Not read: line 11."
            ]
        );
        assert_eq!(
            sentences(&Incomplete { ends_at_line: Some(90), ..Incomplete::default() }, false, 7, 0, false)[0],
            "The file ends before its closing line."
        );
    }
}
