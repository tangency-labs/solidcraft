#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::json;

use super::*;
use crate::scenario::Harness;

/// A box's drawing open in the drawing workspace.
fn drawing() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 3})).unwrap();
    crate::drawing_workspace::enter(&mut h.app, true).unwrap();
    h.frames(4);
    h.app.run("drawing.create", json!({})).unwrap();
    h.frames(6);
    h
}

const DAY: Date = Date { year: 2026, month: 12, day: 2 };

fn rows(h: &mut Harness) -> serde_json::Value {
    h.app.run("drawing.inspect", json!({})).unwrap()["revisions"]["rows"].clone()
}

/// Add Drawing Revision on Drawing Review opens the window. OK adds the row with what was typed,
/// the revision the drawing's next one, and the next window opens with the same Drawn: a name is
/// typed once, for every design after.
#[test]
fn add_revision_adds_the_row_and_remembers_drawn() {
    let mut h = drawing();
    h.app.ui.tab = "DRAWING REVIEW".into();
    h.frames(4);
    assert!(crate::scenario::handle_at("button:drawing.revision").is_some(), "Add Drawing Revision is on DRAWING REVIEW");
    h.step(&json!({"click": {"handle": "button:drawing.revision"}})).unwrap();
    h.frames(3);
    assert!(h.app.revision_dialog.is_some(), "the button opens the window");
    h.app.revision_dialog = None;
    open_on(&mut h.app, DAY);
    let date = date_for(solidcraft_ui_text::system_locale().as_deref(), DAY);
    let window = h.app.revision_dialog.clone().expect("the window is open");
    assert_eq!((window.date.as_str(), window.designer.as_str()), (date.as_str(), ""), "nothing remembered yet");
    if let Some(w) = h.app.revision_dialog.as_mut() {
        w.description = "First issue".into();
        w.designer = " Sam Rivera ".into();
        w.checker = "Alex".into();
    }
    h.step(&json!({"widget": "OK"})).unwrap();
    h.frames(3);
    assert!(h.app.revision_dialog.is_none(), "OK closes it");
    let rows = rows(&mut h);
    assert_eq!(rows.as_array().map(Vec::len), Some(1), "{rows}");
    let row = &rows[0];
    assert_eq!(
        (&row["description"], &row["designer"], &row["checker"], &row["date"]),
        (&json!("First issue"), &json!("Sam Rivera"), &json!("Alex"), &json!(date)),
        "{row}"
    );
    assert_eq!(h.app.preferences.revision_drawn_last, "Sam Rivera");
    open_on(&mut h.app, DAY);
    assert_eq!(h.app.revision_dialog.as_ref().map(|w| w.designer.as_str()), Some("Sam Rivera"), "the next row starts with it");
}

/// Revision Table on Drawing Parts puts the drawing's revision table on the sheet shown, at its
/// bottom left, with its first row, in one click; Esc closes Add Drawing Revision with nothing added.
#[test]
fn revision_table_goes_on_the_sheet_and_esc_closes_the_window() {
    let mut h = drawing();
    h.app.ui.tab = "DRAWING PARTS".into();
    h.frames(4);
    h.step(&json!({"click": {"handle": "button:drawing.revision_table"}})).unwrap();
    h.frames(3);
    let d = h.app.session.drawing("test").unwrap();
    assert_eq!(d.tables.iter().filter(|t| matches!(t.kind, solidcraft_engine::doc::drawing::table::Kind::Revision)).count(), 1);
    open_on(&mut h.app, DAY);
    h.frames(2);
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);
    assert!(h.app.revision_dialog.is_none(), "Esc closes the window");
    assert_eq!(rows(&mut h).as_array().map(Vec::len), Some(1), "the table's first row, and none from the window");
}

/// A date typed as the region writes dates is read back in that region's order, whatever separates
/// its numbers; text that isn't a date, or a day the month hasn't, reads as none.
#[test]
fn a_typed_date_is_read_in_the_regions_order() {
    for locale in ["en-AU", "en-US", "de-DE", "ja-JP", "hu-HU", "sv-SE", "nl-NL"] {
        assert_eq!(date_from(Some(locale), &date_for(Some(locale), DAY)), Some(DAY), "{locale}");
    }
    assert_eq!(date_from(Some("en-AU"), "2-12-2026"), Some(DAY));
    assert_eq!(date_from(Some("en-US"), "12/2/2026"), Some(DAY));
    assert_eq!(date_from(None, "2026-12-02"), Some(DAY));
    for text in ["", "today", "31/02/2026", "02/13/2026", "1/2"] {
        assert_eq!(date_from(Some("en-AU"), text), None, "{text}");
    }
}

/// With the Date's calendar open, Esc closes the calendar and leaves the window and what was typed in
/// it; a second Esc closes the window. A date typed while the calendar is open moves it to that month.
#[test]
fn esc_closes_the_calendar_first_and_a_typed_date_moves_its_month() {
    let mut h = drawing();
    open_on(&mut h.app, DAY);
    h.frames(3);
    let at = crate::scenario::handles("").into_iter().find(|(name, _)| name.contains("Date")).map(|(_, at)| at).expect("the Date field");
    h.step(&json!({"click": [at.x, at.y]})).unwrap();
    h.frames(3);
    assert!(crate::scenario::handle_at("calendar:revision_date:day:31").is_some(), "open on December 2026");
    let locale = solidcraft_ui_text::system_locale();
    if let Some(w) = h.app.revision_dialog.as_mut() {
        w.date = date_for(locale.as_deref(), Date { year: 2027, month: 2, day: 14 });
    }
    h.frames(3);
    assert!(crate::scenario::handle_at("calendar:revision_date:day:28").is_some(), "now on February 2027");
    assert!(crate::scenario::handle_at("calendar:revision_date:day:29").is_none(), "February 2027 has 28 days");
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(3);
    assert!(crate::scenario::handle_at("calendar:revision_date:day:28").is_none(), "Esc closes the calendar");
    assert!(h.app.revision_dialog.is_some(), "and leaves the window open");
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(3);
    assert!(h.app.revision_dialog.is_none(), "a second Esc closes the window");
}

/// The window's Date opens a calendar on the month of the date it reads: a day picked there is
/// written as the region writes dates, and the window stays open with it.
#[test]
fn the_windows_date_is_picked_from_a_calendar() {
    let mut h = drawing();
    open_on(&mut h.app, DAY);
    h.frames(3);
    let field = crate::scenario::handles("").into_iter().find(|(name, _)| name.contains("Date")).map(|(_, at)| at);
    let at = field.expect("the Date field's handle");
    h.step(&json!({"click": [at.x, at.y]})).unwrap();
    h.frames(3);
    let day = crate::scenario::handle_at("calendar:revision_date:day:24").expect("the calendar is open on December 2026");
    h.step(&json!({"click": [day.x, day.y]})).unwrap();
    h.frames(3);
    let want = date_for(solidcraft_ui_text::system_locale().as_deref(), Date { year: 2026, month: 12, day: 24 });
    assert_eq!(h.app.revision_dialog.as_ref().map(|w| w.date.clone()), Some(want));
    assert!(crate::scenario::handle_at("calendar:revision_date:day:24").is_none(), "the pick closes the calendar");
}

/// The window belongs to the drawing it was opened on: while another design or drawing is shown it
/// waits, hidden, and Esc there leaves it; back on its own drawing it shows again.
#[test]
fn the_window_waits_for_its_own_drawing() {
    let mut h = drawing();
    open_on(&mut h.app, DAY);
    let own = h.app.revision_dialog.as_ref().map(|w| w.owner).unwrap();
    if let Some(w) = h.app.revision_dialog.as_mut() {
        w.owner.0 = own.0.wrapping_add(1);
    }
    h.frames(3);
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);
    assert!(h.app.revision_dialog.is_some(), "it waits for its own drawing");
    assert!(h.widget("OK").is_none(), "and isn't shown");
    if let Some(w) = h.app.revision_dialog.as_mut() {
        w.owner = own;
    }
    h.frames(3);
    assert!(h.widget("OK").is_some(), "back on its drawing it shows");
}

/// A revision's date is written as the computer's region writes dates.
#[test]
fn a_revisions_date_follows_the_region() {
    for (locale, want) in [
        (Some("en-AU"), "02/12/2026"),
        (Some("en_AU.UTF-8"), "02/12/2026"),
        (Some("en-GB"), "02/12/2026"),
        (Some("en-US"), "12/02/2026"),
        (Some("de-DE"), "02.12.2026"),
        (Some("ja-JP"), "2026/12/02"),
        (Some("en-ZA"), "2026/12/02"),
        (Some("hu-HU"), "2026. 12. 02."),
        (Some("sv-SE"), "2026-12-02"),
        (Some("zh-Hans-CN"), "2026/12/02"),
        (Some("en"), "2026-12-02"),
        (None, "2026-12-02"),
    ] {
        assert_eq!(date_for(locale, DAY), want, "{locale:?}");
    }
}

#[test]
fn the_date_is_counted_from_1970() {
    assert_eq!(civil_from_days(0), (1970, 1, 1));
    assert_eq!(civil_from_days(10_956), (1999, 12, 31));
    assert_eq!(civil_from_days(11_016), (2000, 2, 29));
    assert_eq!(civil_from_days(20_798), (2026, 12, 11));
}

/// A TZif file (RFC 8536) of `version` with one transition at `at` from standard time (+8 h) to
/// summer time (+10 h, the second type), in 32-bit or 64-bit times.
fn zone(version: u8, at: i64) -> Vec<u8> {
    let header = |out: &mut Vec<u8>| {
        out.extend_from_slice(b"TZif");
        out.push(version);
        out.extend_from_slice(&[0; 15]);
        for count in [0u32, 0, 0, 1, 2, 8] {
            out.extend_from_slice(&count.to_be_bytes());
        }
    };
    let body = |out: &mut Vec<u8>, wide: bool| {
        if wide {
            out.extend_from_slice(&at.to_be_bytes());
        } else {
            out.extend_from_slice(&i32::try_from(at).unwrap().to_be_bytes());
        }
        out.push(1);
        out.extend_from_slice(&28_800i32.to_be_bytes());
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(&36_000i32.to_be_bytes());
        out.extend_from_slice(&[1, 4]);
        out.extend_from_slice(b"STD\0DST\0");
    };
    let mut out = Vec::new();
    header(&mut out);
    body(&mut out, false);
    if version >= b'2' {
        header(&mut out);
        body(&mut out, true);
    }
    out
}

/// The local time's offset comes from the zone file: standard time before its transition, the
/// transition's type from it on, in both file versions; anything that isn't one gives none, and a file
/// cut short never crashes.
#[test]
fn the_zone_file_gives_the_local_offset() {
    for version in [0, b'2'] {
        let file = zone(version, 1_000_000);
        assert_eq!(tzif_offset(&file, 999_999), Some(28_800), "{version}");
        assert_eq!(tzif_offset(&file, 1_000_000), Some(36_000), "{version}");
        assert_eq!(tzif_offset(&file, 5_000_000), Some(36_000), "{version}");
        for cut in [0, 10, 43] {
            assert_eq!(tzif_offset(&file[..cut], 0), None, "{version} cut at {cut}");
        }
        for cut in 44..file.len() {
            let _ = tzif_offset(&file[..cut], 2_000_000);
        }
    }
    assert_eq!(tzif_offset(b"not a zone file at all, not even close to one", 0), None);
}

/// Today's date in the window is the date the system itself reports (`date`, in the local zone),
/// not the UTC date: read before and after, in case midnight passes between.
#[cfg(all(unix, not(target_arch = "wasm32")))]
#[test]
fn todays_date_is_the_systems_local_date() {
    let system = || {
        let out = std::process::Command::new("date").arg("+%Y %m %d").output().unwrap();
        let parts: Vec<i64> = String::from_utf8_lossy(&out.stdout).split_whitespace().map(|p| p.parse().unwrap()).collect();
        Date { year: parts[0], month: parts[1], day: parts[2] }
    };
    let before = system();
    let today = Date::today();
    let after = system();
    assert!(today == before || today == after, "window {today:?}, system {before:?} / {after:?}");
}

/// Dates as, in Drawing Settings, picked by a click (#22084): the drawing's profile keeps the format,
/// and Add Drawing Revision then writes today in it, so OK saves the day as ISO.
#[test]
fn dates_as_sets_the_drawings_format_and_the_window_writes_today_in_it() {
    let mut h = drawing();
    crate::toolbar::run_file_row(&mut h.app, "drawing.set");
    h.frames(3);
    h.step(&json!({"click": {"handle": "dialog:Dates as"}})).unwrap();
    h.frames(3);
    h.step(&json!({"click": {"handle": "dialog:list:drawing_settings_dates:day_month_year_dot"}})).unwrap();
    h.frames(3);
    let profile = h.app.run("drawing.inspect", json!({})).unwrap()["profile"].clone();
    assert_eq!(profile["date"], "day_month_year_dot", "{profile}");
    // The first Esc leaves the field, the second closes Drawing Settings.
    for _ in 0..2 {
        h.step(&json!({"key": "Escape"})).unwrap();
        h.frames(3);
    }
    open_on(&mut h.app, DAY);
    assert_eq!(h.app.revision_dialog.as_ref().map(|w| w.date.as_str()), Some("02.12.2026"));
    h.frames(3);
    h.step(&json!({"widget": "OK"})).unwrap();
    h.frames(3);
    assert_eq!(rows(&mut h)[0]["date"], "2026-12-02", "saved as a day");
}
