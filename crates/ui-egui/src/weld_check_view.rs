//! The Weld Check view (`inspect.weld_check`, a toggle on the Inspect panel): its status pill with the welds that need a
//! look, and in the pill's card the legend of the colours it gives the weld beads, and under it what was said of the
//! welds, each with a button that goes to its weld. With the analysis statuses off the legend lies in the view.

use std::collections::{BTreeSet, HashMap};

use egui::Color32;
use solidcraft_engine::schema::weld_check::{WeldFinding, WeldGrade, WeldVents};
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::ui_kit::{DetailFinding, DetailKey, Details};

/// The legend's place in the view, and what its rows' clicks are kept under ([`crate::viewport_details::clicked_row`]).
pub(crate) const LEGEND: &str = "weld_check:legend";

/// The colour the view draws the beads of a weld of `grade` in.
pub(crate) fn colour(t: &Tokens, grade: WeldGrade) -> Color32 {
    let [r, g, b] = grade.colour(&t.analysis).map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8);
    Color32::from_rgb(r, g, b)
}

/// A number that changes when the colour the view gives a bead may, its weld's grade or the theme's and the colour vision
/// mode's colours: 0 while it is off. Looks kept by it are looked up anew ([`crate::viewport`]).
pub(crate) fn colouring(s: &solidcraft_engine::Session) -> u64 {
    use std::hash::{Hash as _, Hasher as _};
    let grades = s.weld_check_key();
    if grades == 0 {
        return 0;
    }
    let mut h = std::hash::DefaultHasher::new();
    (grades, Tokens::get().analysis.draft.map(|colour| colour.map(f32::to_bits))).hash(&mut h);
    h.finish() | 1
}

fn label(grade: WeldGrade) -> &'static str {
    match grade {
        WeldGrade::Ok => tr!("ui.weld_check.ok"),
        WeldGrade::Notice => tr!("ui.weld_check.notice"),
        WeldGrade::Fault => tr!("ui.weld_check.fault"),
    }
}

/// What the pill says: how many welds have a fault and how many a notice, the worst first, or that nothing is off; and while the vent and
/// drain holes of a galvanised part are not read, that too, as nothing said of them is no answer. With no weld in any count it says so, but
/// for while the beads are still `building`: nothing is known of them yet.
pub(crate) fn counts([ok, notice, fault]: [usize; 3], vents: Option<WeldVents>, building: bool) -> String {
    if ok + notice + fault == 0 {
        return if building { String::new() } else { tr!("ui.weld_check.no_welds").to_owned() };
    }
    let faults = (fault > 0).then(|| tr!("ui.weld_check.faults", count = &fault.to_string()));
    let notices = (notice > 0).then(|| tr!("ui.weld_check.notices", count = &notice.to_string()));
    let fine = (notice + fault == 0).then(|| label(WeldGrade::Ok).to_owned());
    let unread = matches!(vents, Some(WeldVents::Unread | WeldVents::Reading)).then(|| tr!("ui.weld_check.vents_unread").to_owned());
    [faults, notices, fine, unread].into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

/// The measured value and the limit it is past, as "3.60 mm / 2.50 mm".
fn numbers(app: &SolveApp, row: &WeldFinding) -> String {
    let say = |v: f64| match row.unit.as_str() {
        "mm" => crate::prefs::show_mm(app, v, 1),
        "deg" => format!("{v:.1}°"),
        _ => format!("{v:.2}"),
    };
    row.value.into_iter().chain(row.limit).map(say).collect::<Vec<_>>().join(" / ")
}

fn finding(app: &SolveApp, at: usize, row: &WeldFinding) -> DetailFinding {
    let name = app.session.doc.welds.iter().find(|w| w.id == row.weld).map_or_else(|| row.number.clone(), |w| w.name());
    let label = format!("{name}: {}", row.text);
    DetailFinding { id: format!("{}:{at}", row.weld), label, value: numbers(app, row), warning: row.grade == WeldGrade::Fault, target: true }
}

/// The rows of the list, one for each of `found`. Information that says the same of several welds is one row with how many
/// (what no weld's record has filled in would be a row for each of a frame's 150), and no one weld to go to.
fn listed(app: &SolveApp, found: &[WeldFinding]) -> Vec<DetailFinding> {
    let information = |row: &WeldFinding| row.grade == WeldGrade::Ok;
    let mut welds: HashMap<&str, BTreeSet<u64>> = HashMap::new();
    for row in found.iter().filter(|row| information(row)) {
        welds.entry(&row.text).or_default().insert(row.weld);
    }
    let shown = |(at, row): (usize, &WeldFinding)| {
        let of = if information(row) { welds.remove(row.text.as_str())?.len() } else { 1 };
        let mut shown = finding(app, at, row);
        if of > 1 {
            shown.label = tr!("ui.weld_check.on_welds", count = &of.to_string(), what = &row.text);
            (shown.value, shown.target) = (String::new(), false);
        }
        Some(shown)
    };
    found.iter().enumerate().filter_map(shown).collect()
}

/// The legend's buttons that read the vent and drain holes, and that stop it.
const VENTS: [&str; 2] = ["vents:read", "vents:stop"];

/// The one of [`VENTS`] there is something to do for: the holes are read when asked, as it is slow on a large weldment.
fn vent_button(app: &SolveApp) -> Option<(String, String)> {
    let (id, label) = match app.session.weld_vents()? {
        // (not while an exploded view draws the parts apart)
        WeldVents::Unread if !app.session.weld_beads_building() && !app.session.shown_apart() => (VENTS[0], tr!("ui.weld_check.read_vents")),
        WeldVents::Reading => (VENTS[1], tr!("ui.weld_check.stop_vents")),
        _ => return None,
    };
    Some((id.to_owned(), label.to_owned()))
}

/// Do what the button of the row of [`LEGEND`] pressed this frame says.
pub(crate) fn take_click(app: &mut SolveApp, ctx: &egui::Context) {
    if let Some(row) = crate::viewport_details::clicked_row(ctx, LEGEND) {
        act(app, &row);
    }
}

/// Do what the button of `row` says: read the vent holes or stop that, or go to the row's weld, selected as by a click on its
/// row in the Welds folder, its beads framed.
pub(crate) fn act(app: &mut SolveApp, row: &str) {
    if let Some(button) = VENTS.iter().position(|id| *id == row) {
        drop(app.run("inspect.weld_check", serde_json::json!({"enabled": true, "vents": button == 0})));
        return;
    }
    let Some(weld) = row.split(':').next().and_then(|id| id.parse::<u64>().ok()) else { return };
    // selecting a weld clears the selection, which an open tool or dialog has its picks in
    if app.dialog.is_some() || app.tool.is_some() || app.session.active_sketch.is_some() {
        app.set_localized_status(tr!("ui.edit_in_place_busy").to_string(), true);
        return;
    }
    crate::browser::select_weld(app, weld);
    if let Some(bounds) = crate::viewport::weld_bounds(app, weld) {
        app.frame_bounds(bounds);
    }
}

/// The legend: the three colours, each with how many welds have it, and the findings, while the view is on.
pub(crate) fn legend(app: &SolveApp) -> Option<Details> {
    if !app.session.weld_check() {
        return None;
    }
    let grades = app.session.weld_grades();
    let t = Tokens::get();
    let key = [WeldGrade::Ok, WeldGrade::Notice, WeldGrade::Fault]
        .into_iter()
        .map(|grade| DetailKey {
            colour: colour(&t, grade),
            pattern: grade == WeldGrade::Fault,
            label: label(grade).to_owned(),
            value: grades.values().filter(|g| **g == grade).count().to_string(),
            numeric: false,
            pattern_colour: None,
        })
        .collect();
    let findings = listed(app, &app.session.weld_findings());
    Some(Details {
        caption: Some(tr!("ui.weld_check.caption").to_owned()),
        key,
        findings_title: tr!("ui.weld_check.findings").to_owned(),
        findings_count: Some(findings.len().to_string()),
        findings,
        actions: vent_button(app).into_iter().collect(),
        ..Default::default()
    })
}

#[cfg(test)]
#[path = "weld_check_view_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
