//! Add Drawing Revision (the ribbon's Drawing Review › Revision): a small window for the new
//! revision row's texts, its date today (the computer's local date, written in the drawing's date
//! format: [`written`], the one way the app writes a date into a drawing) and Drawn the name given for the
//! last row it added (`revision_drawn_last`, remembered across designs and restarts), then OK adds
//! the row with `drawing.revision.add`. The revision letter or number is the drawing's next one.
//! Esc or Cancel closes it with nothing added. The window belongs to the drawing it was opened on:
//! on another design tab or drawing it waits, hidden, until that drawing is shown again.

use serde_json::json;

use solidcraft_engine::geom::date::{DateFormat, Day};

use crate::{SolveApp, tr, ui_kit};

/// The window's fields while it is open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AddRevision {
    pub description: String,
    pub date: String,
    /// The drawing's date format its date is written in.
    pub dates: DateFormat,
    pub designer: String,
    pub checker: String,
    pub error: Option<String>,
    /// The design session (its `uid`) and drawing it was opened on, which its row goes to.
    pub owner: (u64, u64),
}

/// Today on this computer: the clock in the local time zone. The app gives the zone's offset
/// where the system has its own call for it (Windows, and the browser on the web, through
/// [`set_local_offset_source`]); Linux, macOS and the BSDs read the zone file. UTC only when
/// neither can say.
pub fn today() -> Day {
    let now = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let now = i64::try_from(now).unwrap_or(0);
    let local = now.saturating_add(offset_at(now).unwrap_or(0)).max(0);
    let (year, month, day) = civil_from_days(local.div_euclid(86_400));
    // A clock past the year 9999 reads as the day it counts from.
    from_calendar(ui_kit::calendar::Day { year, month, day }).unwrap_or(Day { year: 1970, month: 1, day: 1 })
}

/// `day` as the kit's calendar takes it.
pub fn to_calendar(day: Day) -> ui_kit::calendar::Day {
    ui_kit::calendar::Day { year: i64::from(day.year), month: i64::from(day.month), day: i64::from(day.day) }
}

/// A day of the kit's calendar as a drawing's.
pub fn from_calendar(day: ui_kit::calendar::Day) -> Option<Day> {
    Day::new(u16::try_from(day.year).ok()?, u8::try_from(day.month).ok()?, u8::try_from(day.day).ok()?)
}

/// The app's way of reading the local zone's offset (seconds east of UTC at a time in seconds since
/// 1970), on a system with no zone file to read.
static LOCAL_OFFSET: std::sync::OnceLock<fn(i64) -> Option<i64>> = std::sync::OnceLock::new();

/// Gives the window the system's own reading of the local zone's offset: the app calls it once at
/// start on Windows and on the web, where there is no zone file. A second call changes nothing.
pub fn set_local_offset_source(source: fn(i64) -> Option<i64>) {
    let _ = LOCAL_OFFSET.set(source);
}

/// Seconds east of UTC at `now`: the app's source when it gave one, else the zone file.
fn offset_at(now: i64) -> Option<i64> {
    LOCAL_OFFSET.get().and_then(|source| source(now)).or_else(|| local_offset(now))
}

/// (year, month, day) of `days` since 1970-01-01 (Howard Hinnant's civil_from_days).
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// Seconds east of UTC of the system's time zone at `now` (seconds since 1970): from `TZ` when it
/// names a zone, else `/etc/localtime`. `None` when neither can be read.
#[cfg(all(unix, not(target_arch = "wasm32")))]
fn local_offset(now: i64) -> Option<i64> {
    let path = match std::env::var("TZ") {
        Ok(tz) if !tz.is_empty() => {
            let name = tz.trim_start_matches(':');
            if name.starts_with('/') {
                std::path::PathBuf::from(name)
            } else if !name.is_empty() && !name.contains("..") && name.chars().all(|c| c.is_ascii_alphanumeric() || "/_-+".contains(c)) {
                std::path::Path::new("/usr/share/zoneinfo").join(name)
            } else {
                return None;
            }
        }
        _ => std::path::PathBuf::from("/etc/localtime"),
    };
    let bytes = std::fs::read(path).ok()?;
    tzif_offset(&bytes, now)
}

#[cfg(not(all(unix, not(target_arch = "wasm32"))))]
fn local_offset(_now: i64) -> Option<i64> {
    None
}

/// Seconds east of UTC at `now` in a TZif zone file (RFC 8536): the type of the last transition at
/// or before `now`, else the zone's first standard type. Reads the 64-bit block of version 2 and
/// later files, else the 32-bit one. `None` for anything that isn't a whole TZif file.
pub fn tzif_offset(bytes: &[u8], now: i64) -> Option<i64> {
    let word = |at: usize| -> Option<[u8; 4]> { bytes.get(at..at.checked_add(4)?)?.try_into().ok() };
    let header = |at: usize| -> Option<[usize; 6]> {
        if bytes.get(at..at.checked_add(4)?)? != b"TZif" {
            return None;
        }
        let mut counts = [0; 6];
        for (k, count) in counts.iter_mut().enumerate() {
            *count = usize::try_from(u32::from_be_bytes(word(at + 20 + k * 4)?)).ok()?;
        }
        Some(counts)
    };
    let [isut, isstd, leap, times, types, chars] = header(0)?;
    let v1 = times
        .checked_mul(5)?
        .checked_add(types.checked_mul(6)?)?
        .checked_add(chars)?
        .checked_add(leap.checked_mul(8)?)?
        .checked_add(isstd)?
        .checked_add(isut)?;
    let (at, size, times, types) = if bytes.get(4).is_some_and(|v| *v >= b'2') {
        let second = v1.checked_add(44)?;
        let [_, _, _, times, types, _] = header(second)?;
        (second.checked_add(44)?, 8, times, types)
    } else {
        (44, 4, times, types)
    };
    if types == 0 {
        return None;
    }
    let time = |i: usize| -> Option<i64> {
        let from = at.checked_add(i.checked_mul(size)?)?;
        let b = bytes.get(from..from.checked_add(size)?)?;
        Some(match b.try_into() {
            Ok(eight) => i64::from_be_bytes(eight),
            Err(_) => i64::from(i32::from_be_bytes(b.try_into().ok()?)),
        })
    };
    let indices = at.checked_add(times.checked_mul(size)?)?;
    let infos = indices.checked_add(times)?;
    let info = |t: usize| -> Option<(i64, bool)> {
        let from = infos.checked_add(t.checked_mul(6)?)?;
        Some((i64::from(i32::from_be_bytes(word(from)?)), *bytes.get(from.checked_add(4)?)? != 0))
    };
    let mut kind = None;
    for i in 0..times {
        if time(i)? > now {
            break;
        }
        kind = Some(usize::from(*bytes.get(indices.checked_add(i)?)?));
    }
    let kind = match kind {
        Some(kind) => kind,
        None => (0..types).find(|&t| info(t).is_some_and(|(_, dst)| !dst)).unwrap_or(0),
    };
    info(kind).map(|(offset, _)| offset)
}

/// The locale whose region this computer writes dates as, which only a drawing saved before date
/// formats follows ([`DateFormat::Computer`]).
fn region() -> Option<String> {
    #[cfg(test)]
    if let Some(region) = tests::region() {
        return Some(region);
    }
    solidcraft_ui_text::system_locale()
}

/// The date format of the drawing shown.
fn format(app: &SolveApp) -> DateFormat {
    app.session.drawing("drawing.revision.add").map(|drawing| drawing.dates).unwrap_or_default()
}

/// `day` as the app writes it into a drawing whose dates are in `format`: what a new row is dated and
/// what a calendar's pick gives. The engine saves it as a day, except in [`DateFormat::Computer`].
pub fn written(format: DateFormat, day: Day) -> String {
    format.written(region().as_deref(), day)
}

/// The day the calendar opens on for `text`, a date in a drawing whose dates are in `format`: none
/// when it isn't one.
pub fn selected(format: DateFormat, text: &str) -> Option<ui_kit::calendar::Day> {
    format.typed(region().as_deref(), text).map(to_calendar)
}

/// What to say of the date `text` in a drawing whose dates are in `format` when it isn't one day there
/// ([`DateFormat::meant`]) and so is kept as typed, with the format that is. None for one that is, and for
/// a text that isn't a date (`TBC`). The engine's own warning, in the app's language.
pub fn kept_as_typed(format: DateFormat, text: &str) -> Option<String> {
    let pattern = format.pattern()?;
    format.meant(text).is_err().then(|| tr!("revision.date_unread", date = text.trim(), format = pattern))
}

/// A new revision row's texts when nothing else is given: dated today, Drawn the name given for the
/// last row added (when there is one), and with `description`.
pub fn new_row(app: &SolveApp, description: Option<&str>) -> serde_json::Value {
    let mut set = serde_json::Map::new();
    set.insert("date".into(), json!(today_text(app)));
    let designer = app.preferences.revision_drawn_last.trim();
    if !designer.is_empty() {
        set.insert("designer".into(), json!(designer));
    }
    if let Some(description) = description {
        set.insert("description".into(), json!(description));
    }
    serde_json::Value::Object(set)
}

/// The first row a placed revision table adds to a drawing with none: First Issue, as [`new_row`]. The
/// words go on the paper, so they are in the drawing's language, and in reading order, as text stored
/// in a design is; in English where that language lacks them.
pub fn first_row(app: &SolveApp) -> serde_json::Value {
    let language = app.session.drawing("drawing.revision_table").map(|drawing| drawing.language.clone()).unwrap_or_default();
    let words = |language: &str| solidcraft_engine::paper_words::translated(language, "revision.first_issue");
    new_row(app, Some(words(&language).or_else(|| words("en")).unwrap_or("First Issue")))
}

/// Today in the date format of the drawing shown: what a new revision row is dated.
pub fn today_text(app: &SolveApp) -> String {
    written(format(app), today())
}

/// Open the window for the drawing shown, its date today, unless the open design shows no drawing.
pub fn open(app: &mut SolveApp) {
    open_on(app, today());
}

/// Open the window for the drawing shown with `date` as its date, in the drawing's date format
/// (#22084), and Drawn the name given for the last row it added.
pub fn open_on(app: &mut SolveApp, date: Day) {
    let Some(drawing) = app.session.open_drawing else { return };
    app.revision_dialog = Some(AddRevision {
        date: written(format(app), date),
        dates: format(app),
        designer: app.preferences.revision_drawn_last.clone(),
        owner: (app.session.uid, drawing),
        ..AddRevision::default()
    });
}

/// Whether `window` belongs to the drawing shown now.
fn shown(app: &SolveApp, window: &AddRevision) -> bool {
    app.session.open_drawing.is_some_and(|drawing| window.owner == (app.session.uid, drawing))
}

/// Esc closes the window before anything else takes the key, when it is shown. True when it did.
pub fn cancel_on_escape(app: &mut SolveApp, ctx: &egui::Context) -> bool {
    let open = app.revision_dialog.as_ref().is_some_and(|window| shown(app, window));
    // With its date's calendar open, Esc is the calendar's: it closes that, not the window.
    if open && !ui_kit::calendar::was_open(ctx) && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        app.revision_dialog = None;
        ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        return true;
    }
    false
}

pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut window) = app.revision_dialog.take() else { return };
    if !shown(app, &window) {
        // Another tab or drawing is shown: the window waits for its own.
        app.revision_dialog = Some(window);
        return;
    }
    let dates = format(app);
    // The drawing's format changed under the window: its day is written in the new one, never read as another
    // day in it. A text that isn't a day stays.
    if window.dates != dates {
        if let Some(day) = window.dates.typed(region().as_deref(), &window.date) {
            window.date = written(dates, day);
        }
        window.dates = dates;
    }
    let (closed, action) = ui_kit::Window::new(egui::Id::unique(("sc_add_revision", window.owner)), "drawing_revision", tr!("cmd.drawing_revision"))
        .actions(tr!("ui.heading_ok"), tr!("ui.cancel"), None)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, true, |ui| {
            // These labels are translated already. A second lookup would read German's "Datum" (a date)
            // as the English word for a tolerance's datum and show "Bezug".
            let labels = solidcraft_ui_text::resolved_labels();
            ui_kit::text_row(ui, tr!("revision.description"), &mut window.description, "");
            let chosen = selected(dates, &window.date);
            let picked = ui_kit::date_row(ui, tr!("revision.date"), &mut window.date, "revision_date", chosen, to_calendar(today()));
            if let Some(day) = picked.and_then(from_calendar) {
                window.date = written(dates, day);
            }
            ui_kit::text_row(ui, tr!("revision.drawn"), &mut window.designer, "");
            ui_kit::text_row(ui, tr!("revision.checked"), &mut window.checker, "");
            drop(labels);
            if let Some(error) = &window.error {
                ui_kit::text(ui, error, ui_kit::Text::Error("add_revision_error"));
            }
        });
    match action {
        ui_kit::Action::Ok => {
            let doubtful = kept_as_typed(dates, &window.date);
            let designer = window.designer.trim().to_string();
            let set = json!({
                "description": window.description.trim(),
                "date": window.date.trim(),
                "designer": designer,
                "checker": window.checker.trim(),
            });
            match app.run("drawing.revision.add", json!({"set": set})) {
                Ok(_) => {
                    if !designer.is_empty() {
                        app.preferences.revision_drawn_last = designer;
                    }
                    if let Some(notice) = doubtful {
                        app.set_status(notice, false);
                    }
                }
                Err(error) => {
                    window.error = Some(error);
                    app.revision_dialog = Some(window);
                }
            }
        }
        ui_kit::Action::None if !closed => app.revision_dialog = Some(window),
        _ => {}
    }
}

#[cfg(test)]
#[path = "revision_dialog_tests.rs"]
mod tests;
