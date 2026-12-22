//! Add Drawing Revision (the ribbon's Drawing Review › Revision): a small window for the new
//! revision row's texts, its date today (the computer's local date) and Drawn the name given for the
//! last row it added (`revision_drawn_last`, remembered across designs and restarts), then OK adds
//! the row with `drawing.revision.add`. The revision letter or number is the drawing's next one.
//! Esc or Cancel closes it with nothing added. The window belongs to the drawing it was opened on:
//! on another design tab or drawing it waits, hidden, until that drawing is shown again.

use serde_json::json;

use solidcraft_engine::geom::date::Day;

use crate::{SolveApp, tr, ui_kit};

/// The window's fields while it is open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AddRevision {
    pub description: String,
    pub date: String,
    pub designer: String,
    pub checker: String,
    pub error: Option<String>,
    /// The design session (its `uid`) and drawing it was opened on, which its row goes to.
    pub owner: (u64, u64),
}

/// A calendar date.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Date {
    pub year: i64,
    pub month: i64,
    pub day: i64,
}

impl Date {
    /// Today on this computer: the clock in the local time zone. The app gives the zone's offset
    /// where the system has its own call for it (Windows, and the browser on the web, through
    /// [`set_local_offset_source`]); Linux, macOS and the BSDs read the zone file. UTC only when
    /// neither can say.
    pub fn today() -> Self {
        let now = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let now = i64::try_from(now).unwrap_or(0);
        let local = now.saturating_add(offset_at(now).unwrap_or(0)).max(0);
        let (year, month, day) = civil_from_days(local.div_euclid(86_400));
        Self { year, month, day }
    }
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

/// `date` as the region of `locale` (a BCP 47 tag such as `en-AU`, or a POSIX one such as
/// `en_AU.UTF-8`) writes it: day first in most places (`02/12/2026`, `02.12.2026` in much of
/// Europe), month first in the United States and a few others (`12/02/2026`), year first in East
/// Asia and South Africa (`2026/12/02`), Hungary (`2026. 12. 02.`) and Sweden, Lithuania and Canada
/// (`2026-12-02`). A locale with no region, or none at all, gives ISO 8601 (`2026-12-02`).
pub fn date_for(locale: Option<&str>, date: Date) -> String {
    let region = locale
        .and_then(|tag| tag.split(['.', '@']).next())
        .and_then(|tag| tag.split(['-', '_']).skip(1).find(|part| part.len() == 2 && part.chars().all(|c| c.is_ascii_alphabetic())))
        .map(str::to_ascii_uppercase);
    let Date { year: y, month: m, day: d } = date;
    match region.as_deref() {
        None | Some("SE" | "LT" | "CA") => format!("{y:04}-{m:02}-{d:02}"),
        Some("US" | "PR" | "PH" | "FM" | "MH" | "PW") => format!("{m:02}/{d:02}/{y:04}"),
        Some("CN" | "JP" | "KR" | "TW" | "HK" | "MO" | "ZA") => format!("{y:04}/{m:02}/{d:02}"),
        Some("HU") => format!("{y:04}. {m:02}. {d:02}."),
        Some(
            "DE" | "AT" | "CH" | "RU" | "PL" | "CZ" | "SK" | "NO" | "FI" | "DK" | "UA" | "TR" | "RO" | "HR" | "SI" | "RS" | "BY" | "KZ" | "IS" | "EE"
            | "LV" | "BG",
        ) => format!("{d:02}.{m:02}.{y:04}"),
        Some("NL") => format!("{d:02}-{m:02}-{y:04}"),
        Some(_) => format!("{d:02}/{m:02}/{y:04}"),
    }
}

/// The date `text` reads, written as the region of `locale` writes dates ([`date_for`]): its three
/// numbers in that region's order, whatever separates them. None when it isn't a date.
pub fn date_from(locale: Option<&str>, text: &str) -> Option<Date> {
    let numbers: Vec<i64> = text.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty()).filter_map(|n| n.parse().ok()).collect();
    let [a, b, c] = numbers[..] else { return None };
    let probe = date_for(locale, Date { year: 2000, month: 11, day: 22 });
    let order: Vec<i64> = probe.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty()).filter_map(|n| n.parse().ok()).collect();
    let pick = |value: i64| order.iter().position(|n| *n == value).and_then(|i| [a, b, c].get(i).copied());
    let (year, month, day) = (pick(2000)?, pick(11)?, pick(22)?);
    ui_kit::calendar::Day::new(year, month, day).map(|_| Date { year, month, day })
}

/// A new revision row's texts when nothing else is given: dated today, Drawn the name given for the
/// last row added (when there is one), and with `description`.
pub fn new_row(app: &SolveApp, description: Option<&str>) -> serde_json::Value {
    let mut set = serde_json::Map::new();
    set.insert("date".into(), json!(today_text()));
    let designer = app.preferences.revision_drawn_last.trim();
    if !designer.is_empty() {
        set.insert("designer".into(), json!(designer));
    }
    if let Some(description) = description {
        set.insert("description".into(), json!(description));
    }
    serde_json::Value::Object(set)
}

/// The first row a placed revision table adds to a drawing with none: First Issue, as [`new_row`].
pub fn first_row(app: &SolveApp) -> serde_json::Value {
    new_row(app, Some(tr!(app, "revision.first_issue")))
}

/// Today written as this computer's region writes dates: what a new revision row is dated.
pub fn today_text() -> String {
    date_for(solidcraft_ui_text::system_locale().as_deref(), Date::today())
}

impl Date {
    /// The calendar's day for this date.
    pub fn day(self) -> ui_kit::calendar::Day {
        ui_kit::calendar::Day { year: self.year, month: self.month, day: self.day }
    }
}

/// Open the window for the drawing shown, its date today, unless the open design shows no drawing.
pub fn open(app: &mut SolveApp) {
    open_on(app, Date::today());
}

/// Open the window for the drawing shown with `date` as its date and Drawn the name given for the
/// last row it added. The date is written in the drawing's date format when it has chosen one
/// (#22084), so it is saved as a day; otherwise as this computer's region writes dates.
pub fn open_on(app: &mut SolveApp, date: Date) {
    let Some(drawing) = app.session.open_drawing else { return };
    let format = app.session.drawing("drawing.revision.add").map(|d| d.drafting_profile().date).unwrap_or_default();
    let in_format = || {
        let part = |value: i64| u8::try_from(value).ok();
        Day::new(u16::try_from(date.year).ok()?, part(date.month)?, part(date.day)?).map(|day| format.show(day))
    };
    let written = match format.is_iso() {
        true => None,
        false => in_format(),
    };
    app.revision_dialog = Some(AddRevision {
        date: written.unwrap_or_else(|| date_for(solidcraft_ui_text::system_locale().as_deref(), date)),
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
    let (closed, action) = ui_kit::Window::new(egui::Id::unique(("sc_add_revision", window.owner)), "drawing_revision", tr!("cmd.drawing_revision"))
        .actions(tr!("ui.heading_ok"), tr!("ui.cancel"), None)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, true, |ui| {
            ui_kit::text_row(ui, tr!("revision.description"), &mut window.description, "");
            let locale = solidcraft_ui_text::system_locale();
            let selected = date_from(locale.as_deref(), &window.date).map(Date::day);
            let picked = ui_kit::date_row(ui, tr!("revision.date"), &mut window.date, "revision_date", selected, Date::today().day());
            if let Some(day) = picked {
                window.date = date_for(locale.as_deref(), Date { year: day.year, month: day.month, day: day.day });
            }
            ui_kit::text_row(ui, tr!("revision.drawn"), &mut window.designer, "");
            ui_kit::text_row(ui, tr!("revision.checked"), &mut window.checker, "");
            if let Some(error) = &window.error {
                ui_kit::text(ui, error, ui_kit::Text::Error("add_revision_error"));
            }
        });
    match action {
        ui_kit::Action::Ok => {
            let designer = window.designer.trim().to_string();
            let set = json!({
                "description": window.description.trim(),
                "date": window.date.trim(),
                "designer": designer,
                "checker": window.checker.trim(),
            });
            match app.run("drawing.revision.add", json!({"set": set})) {
                Ok(_) if !designer.is_empty() => app.preferences.revision_drawn_last = designer,
                Ok(_) => {}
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
