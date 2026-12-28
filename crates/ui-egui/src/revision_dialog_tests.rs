#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::cell::RefCell;

use serde_json::json;

use super::*;
use crate::scenario::Harness;

thread_local! {
    /// The region this thread's test says the computer has.
    static REGION: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// The region a test chose, in place of the computer's own ([`super::region`]).
pub(super) fn region() -> Option<String> {
    REGION.with(|region| region.borrow().clone())
}

/// The computer writes dates as `locale`'s region does, from here to the end of this thread's test.
fn on_a_computer_in(locale: &str) {
    REGION.with(|region| *region.borrow_mut() = Some(locale.into()));
}

/// The open drawing as a build before drawings had a date format saved it, opened by this one: its
/// list of the changes it has lacks this one, so the change's step runs.
fn saved_before_date_formats(h: &mut Harness) {
    let drawing = h.app.session.drawing("test").unwrap();
    let mut saved: serde_json::Value = serde_json::from_str(&drawing.to_json().unwrap()).unwrap();
    // Drawing format 35 with the other changes of format 36 in its list: the dates' change alone runs.
    saved["format"] = json!("solidcraft-drawing/35");
    saved["format_pending"] = json!(["alternate-unit", "centre-lines-catch-up", "paper-text-messages", "start-alignment"]);
    let older = solidcraft_engine::doc::drawing::Drawing::from_json(&saved.to_string()).unwrap();
    h.app.session.doc_mut().put_drawing(std::sync::Arc::new(older));
    h.frames(3);
}

/// The date the open window shows.
fn window_date(h: &Harness) -> Option<String> {
    h.app.revision_dialog.as_ref().map(|window| window.date.clone())
}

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

const DAY: Day = Day { year: 2026, month: 12, day: 2 };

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
    // A new drawing's date format, whatever region the computer is in.
    let date = "2026-12-02";
    let window = h.app.revision_dialog.clone().expect("the window is open");
    assert_eq!((window.date.as_str(), window.designer.as_str()), (date, ""), "nothing remembered yet");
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
    if let Some(w) = h.app.revision_dialog.as_mut() {
        w.date = "2027-02-14".into();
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
/// written in the drawing's date format (#22084), never the computer's, and the window stays open with
/// it. Only a drawing saved before date formats follows the computer.
#[test]
fn the_windows_date_is_picked_from_a_calendar_in_the_drawings_format() {
    on_a_computer_in("en-US");
    for (format, want) in
        [("iso", "2026-12-24"), ("day_month_year_dot", "24.12.2026"), ("day_month_year_slash", "24/12/2026"), ("computer", "12/24/2026")]
    {
        let mut h = drawing();
        h.app.run("drawing.set", json!({"dates": format})).unwrap();
        open_on(&mut h.app, DAY);
        h.frames(3);
        let field = crate::scenario::handles("").into_iter().find(|(name, _)| name.contains("Date")).map(|(_, at)| at);
        let at = field.expect("the Date field's handle");
        h.step(&json!({"click": [at.x, at.y]})).unwrap();
        h.frames(3);
        let day = crate::scenario::handle_at("calendar:revision_date:day:24").expect("the calendar is open on December 2026");
        h.step(&json!({"click": [day.x, day.y]})).unwrap();
        h.frames(3);
        assert_eq!(window_date(&h).as_deref(), Some(want), "{format}");
        assert!(crate::scenario::handle_at("calendar:revision_date:day:24").is_none(), "the pick closes the calendar");
    }
}

/// The drawing's date format changed while the window is open: the window's day is written in the new format
/// and stays the same day, one that reads as another day there too; a text that is no day stays (#22084).
#[test]
fn an_open_windows_date_follows_the_drawings_format() {
    on_a_computer_in("en-US");
    let mut h = drawing();
    h.app.run("drawing.set", json!({"dates": "day_month_year_slash"})).unwrap();
    open_on(&mut h.app, DAY);
    h.frames(3);
    assert_eq!(window_date(&h).as_deref(), Some("02/12/2026"));
    for (format, want) in
        [("month_day_year_slash", "12/02/2026"), ("iso", "2026-12-02"), ("computer", "12/02/2026"), ("day_month_year_dot", "02.12.2026")]
    {
        h.app.run("drawing.set", json!({"dates": format})).unwrap();
        h.frames(3);
        assert_eq!(window_date(&h).as_deref(), Some(want), "{format}");
    }
    h.app.revision_dialog.as_mut().unwrap().date = "TBC".into();
    h.app.run("drawing.set", json!({"dates": "iso"})).unwrap();
    h.frames(3);
    assert_eq!(window_date(&h).as_deref(), Some("TBC"));
}

/// A new drawing's window dates today in ISO's form on every computer, and OK saves it so (#22084).
#[test]
fn a_new_drawing_dates_in_iso_whatever_the_computers_region() {
    for region in ["en-US", "en-GB", "de-DE", "ja-JP"] {
        on_a_computer_in(region);
        let mut h = drawing();
        open_on(&mut h.app, DAY);
        assert_eq!(window_date(&h).as_deref(), Some("2026-12-02"), "{region}");
        h.frames(3);
        h.step(&json!({"widget": "OK"})).unwrap();
        h.frames(3);
        assert_eq!(rows(&mut h)[0]["date"], "2026-12-02", "{region}");
        assert_eq!(new_row(&h.app, None)["date"], json!(DateFormat::Iso.show(today())), "{region}: a row added in the table's window");
    }
}

/// A drawing saved before date formats (#22084) still dates today as the computer's region writes
/// dates, as text, and a date already in a row stays as it was typed. Drawing Settings shows what it
/// has and changes it: today is then written in the format picked, the older rows as they were, and
/// both are there when the design is saved and opened again.
#[test]
fn an_older_drawing_dates_as_the_computer_until_a_format_is_picked() {
    for (region, today) in [("en-US", "12/02/2026"), ("de-DE", "02.12.2026")] {
        on_a_computer_in(region);
        let mut h = drawing();
        h.app.run("drawing.revision.add", json!({"set": {"date": "1 May 2026"}})).unwrap();
        saved_before_date_formats(&mut h);
        assert_eq!(h.app.run("drawing.inspect", json!({})).unwrap()["dates"], "computer");
        open_on(&mut h.app, DAY);
        assert_eq!(window_date(&h).as_deref(), Some(today), "{region}");
        h.frames(3);
        h.step(&json!({"widget": "OK"})).unwrap();
        h.frames(3);
        let dates = |h: &mut Harness| rows(h).as_array().unwrap().iter().map(|row| row["date"].clone()).collect::<Vec<_>>();
        assert_eq!(dates(&mut h), ["1 May 2026", today], "{region}: kept as text");

        crate::toolbar::run_file_row(&mut h.app, "drawing.set");
        h.frames(3);
        h.step(&json!({"click": {"handle": "dialog:Dates as"}})).unwrap();
        h.frames(3);
        assert!(crate::scenario::handle_at("dialog:list:drawing_settings_dates:computer").is_some(), "what it has is listed");
        h.step(&json!({"click": {"handle": "dialog:list:drawing_settings_dates:iso"}})).unwrap();
        h.frames(3);
        // The first Esc leaves the field, the second closes Drawing Settings.
        for _ in 0..2 {
            h.step(&json!({"key": "Escape"})).unwrap();
            h.frames(3);
        }
        open_on(&mut h.app, DAY);
        assert_eq!(window_date(&h).as_deref(), Some("2026-12-02"), "{region}: in the format picked");
        assert_eq!(dates(&mut h), ["1 May 2026", today], "{region}: the rows it had stay as they were");

        let saved = h.app.session.doc.to_json();
        let opened = solidcraft_engine::doc::Document::from_json(&saved).unwrap();
        assert_eq!(opened.drawings[0].dates, DateFormat::Iso, "{region}");
        assert_eq!(opened.drawings[0].revisions.rows().iter().map(|row| row.date.as_str()).collect::<Vec<_>>(), ["1 May 2026", today]);
    }
}

/// A date that could be two days, or none, in the drawing's format is kept as typed (#22084): OK adds the
/// row and says so once in the app's language, with the format that is one day. One that can only be one
/// day is saved as that day, and text that isn't a date as typed, with nothing to say.
#[test]
fn ok_keeps_a_date_that_could_be_two_days_as_typed_and_says_so() {
    let mut h = drawing();
    h.app.preferences.language = "de".into();
    open_on(&mut h.app, DAY);
    let ok = |h: &mut Harness, date: &str| {
        if let Some(window) = h.app.revision_dialog.as_mut() {
            window.date = date.into();
        }
        h.frames(3);
        h.step(&json!({"widget": "OK"})).unwrap();
        h.frames(3);
        assert!(h.app.revision_dialog.is_none(), "{date}: the window closes");
        h.app.status.take().map(|(text, _, error)| (text, error)).filter(|(text, _)| text.contains("YYYY-MM-DD"))
    };
    let (notice, error) = ok(&mut h, "02/12/2026").expect("a notice");
    assert!(!error && notice.contains("02/12/2026") && notice.contains("Zeichnung"), "{notice}");
    for date in ["21/12/2026", "TBC"] {
        open_on(&mut h.app, DAY);
        assert_eq!(ok(&mut h, date), None, "{date}");
    }
    let dates: Vec<_> = rows(&mut h).as_array().unwrap().iter().map(|row| row["date"].clone()).collect();
    assert_eq!(dates, ["02/12/2026", "2026-12-21", "TBC"]);
}

/// A new drawing takes the computer's order from Drawing Settings too, as every drawing had before formats: a date
/// written then is in it.
#[test]
fn a_new_drawing_takes_the_computers_order_from_its_settings() {
    on_a_computer_in("de-DE");
    let mut h = drawing();
    crate::toolbar::run_file_row(&mut h.app, "drawing.set");
    h.frames(3);
    h.step(&json!({"click": {"handle": "dialog:Dates as"}})).unwrap();
    h.frames(3);
    assert!(crate::scenario::handle_at("dialog:list:drawing_settings_dates:day_month_year_dot").is_some(), "the list is open");
    h.step(&json!({"click": {"handle": "dialog:list:drawing_settings_dates:computer"}})).unwrap();
    h.frames(3);
    assert_eq!(h.app.run("drawing.inspect", json!({})).unwrap()["dates"], "computer");
    open_on(&mut h.app, DAY);
    assert_eq!(window_date(&h).as_deref(), Some("02.12.2026"));
}

/// The window's labels are each language's own words, looked up once: German's date is "Datum", which
/// is also the English word for a tolerance's datum and was looked up again and shown as "Bezug".
#[test]
fn the_windows_labels_are_translated_once() {
    crate::i18n::install();
    for (language, labels) in [("en", ["Description", "Date", "Drawn", "Checked"]), ("de", ["Beschreibung", "Datum", "Gezeichnet", "Geprüft"])] {
        let mut h = drawing();
        h.app.preferences.language = language.into();
        h.frames(3);
        open_on(&mut h.app, DAY);
        h.frames(3);
        for label in labels {
            // The label column of the row the window named so: what is written there is the word itself.
            let column = crate::scenario::rect_of(&format!("dialog:label:{label}")).unwrap_or_else(|| panic!("{language}: no row {label}"));
            let there = h.widgets(label).into_iter().any(|[x, y]| column.contains(egui::pos2(x as f32, y as f32)));
            assert!(there, "{language}: the row {label} is labelled so");
        }
    }
}

/// The first row a placed revision table gives a drawing is in the drawing's language, not the app's,
/// and in reading order, as the sheet sets right-to-left text itself (#22084); a regional tag reads its
/// language's, Traditional Chinese its own, and one no catalog has English.
#[test]
fn the_first_rows_words_are_in_the_drawings_language() {
    crate::i18n::install();
    let mut h = drawing();
    h.app.preferences.language = "ja".into();
    for (language, words) in [
        ("de", "Erstausgabe"),
        ("de-AT", "Erstausgabe"),
        ("ar", "الإصدار الأول"),
        ("en", "First Issue"),
        ("fi", "Ensimmäinen julkaisu"),
        ("fr", "Première édition"),
        ("pt", "Primeira emissão"),
        ("zh", "首次发布"),
        ("zh-TW", "首次發行"),
        ("zh-HK", "首次發行"),
        ("sw", "First Issue"),
    ] {
        h.app.run("drawing.set", json!({"language": language})).unwrap();
        assert_eq!(first_row(&h.app)["description"], words, "{language}");
    }
}

/// Today, under the calendar's days, picks today's date from any month and closes the calendar, as a
/// click on the day does.
#[test]
fn today_in_the_calendar_picks_todays_date_from_another_month() {
    let mut h = drawing();
    open_on(&mut h.app, Day { year: 2024, month: 2, day: 10 });
    h.frames(3);
    let at = crate::scenario::handles("").into_iter().find(|(name, _)| name.contains("Date")).map(|(_, at)| at).expect("the Date field");
    h.step(&json!({"click": [at.x, at.y]})).unwrap();
    h.frames(3);
    h.step(&json!({"click": {"handle": "calendar:revision_date:next"}})).unwrap();
    h.frames(3);
    assert!(crate::scenario::handle_at("calendar:revision_date:day:31").is_some(), "stepped on to March 2024");
    h.step(&json!({"click": {"handle": "calendar:revision_date:today"}})).unwrap();
    h.frames(3);
    assert_eq!(h.app.revision_dialog.as_ref().map(|w| w.date.clone()), Some(today_text(&h.app)));
    assert!(crate::scenario::handle_at("calendar:revision_date:today").is_none(), "the pick closes the calendar");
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
        from_calendar(ui_kit::calendar::Day { year: parts[0], month: parts[1], day: parts[2] }).unwrap()
    };
    let before = system();
    let today = today();
    let after = system();
    assert!(today == before || today == after, "window {today:?}, system {before:?} / {after:?}");
}

/// Dates as, in Drawing Settings, picked by a click (#22084): the drawing keeps the format, its profile
/// stays its standard's, and Add Drawing Revision then writes today in it, so OK saves the day as ISO.
#[test]
fn dates_as_sets_the_drawings_format_and_the_window_writes_today_in_it() {
    let mut h = drawing();
    crate::toolbar::run_file_row(&mut h.app, "drawing.set");
    h.frames(3);
    h.step(&json!({"click": {"handle": "dialog:Dates as"}})).unwrap();
    h.frames(3);
    h.step(&json!({"click": {"handle": "dialog:list:drawing_settings_dates:day_month_year_dot"}})).unwrap();
    h.frames(3);
    let shown = h.app.run("drawing.inspect", json!({})).unwrap();
    assert_eq!(shown["dates"], "day_month_year_dot", "{shown}");
    assert!(h.app.session.drawing("test").unwrap().drafting_profile.is_none(), "no copy of the profile is taken for it");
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
