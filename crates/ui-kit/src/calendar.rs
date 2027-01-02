//! A month calendar for picking a date, in a popup under the field it fills: it opens when the
//! field is clicked, shows the month of the field's date (or this month), steps a month at a time
//! with the arrows either side of its title, and closes on a pick or a click outside. Today, under the
//! days, picks today's date from any month. The field stays a text field, so a date can still be
//! typed.
//!
//! Weeks start on Monday. Days are counted with the proleptic Gregorian calendar.

use egui::{Rect, Response, Sense, Ui, vec2};
use solidcraft_theme::Tokens;

/// A calendar day: year, month 1 to 12, day of the month from 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Day {
    pub year: i64,
    pub month: i64,
    pub day: i64,
}

/// The years the calendar shows, 1 to 9999: a date outside them stays typed text, and the arrows
/// stop at their ends.
pub const YEARS: std::ops::RangeInclusive<i64> = 1..=9999;

impl Day {
    /// The day, when it is one: a year in [`YEARS`], a month 1 to 12 and a day that month has.
    pub fn new(year: i64, month: i64, day: i64) -> Option<Self> {
        (YEARS.contains(&year) && (1..=12).contains(&month) && (1..=days_in_month(year, month)).contains(&day)).then_some(Self { year, month, day })
    }
}

/// Whether `year` is a leap year. This rule and [`days_in_month`] are also in `solidcraft_geom::date`,
/// which reads a drawing's dates: the kit draws with egui alone and doesn't depend on geom, so each has
/// its own, and `revision_dialog` hands days between them.
pub fn leap(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

/// How many days `month` (1 to 12) of `year` has; 0 for a month that isn't one.
pub fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap(year) => 29,
        2 => 28,
        _ => 0,
    }
}

/// Days since 1970-01-01 of a date (Howard Hinnant's `days_from_civil`).
pub fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The weekday of a date, Monday 0 to Sunday 6.
pub fn weekday(year: i64, month: i64, day: i64) -> i64 {
    // 1970-01-01 was a Thursday.
    (days_from_civil(year, month, day) + 3).rem_euclid(7)
}

/// The month after (`step` 1) or before (`step` -1) `year`-`month`, where `year` is in [`YEARS`]
/// and stays in it: past either end, the month itself.
pub fn step_month(year: i64, month: i64, step: i64) -> (i64, i64) {
    let index = year * 12 + (month - 1) + step;
    let stepped = (index.div_euclid(12), index.rem_euclid(12) + 1);
    if YEARS.contains(&year) && YEARS.contains(&stepped.0) { stepped } else { (year, month) }
}

/// Whether a calendar was open in the frame before this one: a window that closes on Esc leaves the
/// key to it, so Esc closes the calendar first.
pub fn was_open(ctx: &egui::Context) -> bool {
    let frame = ctx.cumulative_frame_nr();
    ctx.data(|d| d.get_temp::<u64>(open_frame_id())).is_some_and(|shown| shown + 1 >= frame)
}

fn open_frame_id() -> egui::Id {
    egui::Id::unique("ui_kit::calendar::open_frame")
}

/// The button under the days that picks today.
const TODAY: &str = "ui.calendar.today";
/// The arrows' names: the month before and the month after.
const PREVIOUS: &str = "ui.calendar.previous";
const NEXT: &str = "ui.calendar.next";

const MONTHS: &[&str] = &[
    "ui.calendar.month_01",
    "ui.calendar.month_02",
    "ui.calendar.month_03",
    "ui.calendar.month_04",
    "ui.calendar.month_05",
    "ui.calendar.month_06",
    "ui.calendar.month_07",
    "ui.calendar.month_08",
    "ui.calendar.month_09",
    "ui.calendar.month_10",
    "ui.calendar.month_11",
    "ui.calendar.month_12",
];
const WEEKDAYS: &[&str] = &[
    "ui.calendar.weekday_1",
    "ui.calendar.weekday_2",
    "ui.calendar.weekday_3",
    "ui.calendar.weekday_4",
    "ui.calendar.weekday_5",
    "ui.calendar.weekday_6",
    "ui.calendar.weekday_7",
];

/// What a [`cell`]'s calendar gave this frame: a day picked, or a date typed and entered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Picked {
    Day(Day),
    Typed(String),
}

/// The calendar under `field` while its popup is open, opened by a click on `field`: the month of
/// `selected`, or of `today` when there is none. Returns the day picked this frame, which closes it.
/// Handles: `calendar:{key}:day:{n}`, `calendar:{key}:previous`, `calendar:{key}:next` and
/// `calendar:{key}:today`.
pub fn popup(ui: &mut Ui, field: &Response, key: &str, selected: Option<Day>, today: Day) -> Option<Day> {
    match open(ui, field, key, selected, today, None) {
        Some(Picked::Day(day)) => Some(day),
        _ => None,
    }
}

/// A table cell showing a date (`text`) that opens the calendar when clicked, with a field above the
/// month to type the date instead: Enter there gives what was typed. As [`popup`] otherwise; the
/// typed field's handle is `calendar:{key}:text`. Tokens: `input_fill, control_radius, form_ink`;
/// the calendar's.
pub fn cell(ui: &mut Ui, text: &str, key: &str, selected: Option<Day>, today: Day) -> (Response, Option<Picked>) {
    let t = Tokens::get();
    let height = crate::table::cell_control_height(ui);
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    let fill = if response.hovered() { t.hover } else { t.input_fill() };
    ui.painter().rect_filled(rect, t.control_radius, fill);
    let inset = crate::table::cell_inset(ui);
    crate::text::paint_text(ui, rect.shrink2(vec2(inset, 0.0)), text, egui::FontId::proportional(t.font_label), t.form_ink, false);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), text));
    solidcraft_ui_registry::publish_handle(&format!("calendar:{key}:cell"), rect.center());
    let picked = open(ui, &response, key, selected, today, Some(text));
    (response, picked)
}

fn open(ui: &mut Ui, field: &Response, key: &str, selected: Option<Day>, today: Day, typed: Option<&str>) -> Option<Picked> {
    let popup_id = egui::Popup::default_response_id(field);
    let month_id = popup_id.with("month");
    let text_id = popup_id.with("text");
    let selected_id = popup_id.with("selected");
    let was_open = egui::Popup::is_id_open(ui.ctx(), popup_id);
    // The click that opens it is read by `show`, so it is always called: closed, it draws nothing.
    let popup = crate::Container::new(ui.ctx(), crate::Surface::Popup).menu(field).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    let mut draft: Option<String> = None;
    let shown = popup.show(|ui| {
        // Opened, or the date it reads changed while open (typed in its field): its month.
        let moved = ui.data(|d| d.get_temp::<Option<Day>>(selected_id)).is_some_and(|before| before != selected && selected.is_some());
        if !was_open || moved {
            let start = selected.unwrap_or(today);
            ui.data_mut(|d| {
                d.insert_temp(month_id, (start.year, start.month));
                if let (Some(typed), false) = (typed, was_open) {
                    d.insert_temp(text_id, typed.to_owned());
                }
            });
        }
        let frame = ui.ctx().cumulative_frame_nr();
        ui.data_mut(|d| {
            d.insert_temp(selected_id, selected);
            d.insert_temp(open_frame_id(), frame);
        });
        let at = ui.data(|d| d.get_temp::<(i64, i64)>(month_id)).unwrap_or((today.year, today.month));
        draft = typed.map(|_| ui.data(|d| d.get_temp::<String>(text_id)).unwrap_or_default());
        crate::scope(ui, |ui| {
            let entered = draft.as_mut().and_then(|draft| {
                let typed = ui.scope(|ui| crate::fields::text_field(ui, draft, ""));
                solidcraft_ui_registry::publish_handle(&format!("calendar:{key}:text"), typed.response.rect.center());
                typed.inner.0.then(|| Picked::Typed(draft.trim().to_owned()))
            });
            let day = month(ui, key, month_id, at, selected, today).map(Picked::Day);
            entered.or(day)
        })
    });
    let Some(shown) = shown else {
        ui.data_mut(|d| {
            d.remove::<(i64, i64)>(month_id);
            d.remove::<String>(text_id);
            d.remove::<Option<Day>>(selected_id);
        });
        return None;
    };
    let picked = shown.inner;
    if let Some(draft) = draft {
        ui.data_mut(|d| d.insert_temp(text_id, draft));
    }
    if picked.is_some() {
        egui::Popup::close_id(ui.ctx(), popup_id);
    }
    ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    picked
}

/// One month's grid, its title between the arrows that step to the month before and after, and Today
/// under its days.
fn month(ui: &mut Ui, key: &str, month_id: egui::Id, (year, month): (i64, i64), selected: Option<Day>, today: Day) -> Option<Day> {
    let t = Tokens::get();
    let cell = (t.font_label * 2.2).round();
    let width = cell * 7.0;
    let font = egui::FontId::proportional(t.font_label);
    // The title row: previous, the month and year, next.
    let (row, _) = ui.allocate_exact_size(vec2(width, cell), Sense::hover());
    let previous = Rect::from_min_size(row.min, vec2(cell, cell));
    let next = Rect::from_min_size(egui::pos2(row.right() - cell, row.top()), vec2(cell, cell));
    let back = crate::mirrored_icon_button_at(ui, previous, "chevron_right", solidcraft_ui_text::tr_by_id(PREVIOUS));
    let forward = crate::icon_button_at(ui, next, "chevron_right", solidcraft_ui_text::tr_by_id(NEXT));
    solidcraft_ui_registry::publish_handle(&format!("calendar:{key}:previous"), previous.center());
    solidcraft_ui_registry::publish_handle(&format!("calendar:{key}:next"), next.center());
    let step = if back.clicked() {
        -1
    } else if forward.clicked() {
        1
    } else {
        0
    };
    if step != 0 {
        ui.data_mut(|d| d.insert_temp(month_id, step_month(year, month, step)));
    }
    let name = MONTHS.get(usize::try_from(month - 1).unwrap_or(0)).map_or("", |k| solidcraft_ui_text::tr_by_id(k));
    ui.painter().text(row.center(), egui::Align2::CENTER_CENTER, format!("{name} {year}"), font.clone(), t.form_ink);
    // The weekdays' initials, then the days in their weeks.
    let (heads, _) = ui.allocate_exact_size(vec2(width, cell * 0.8), Sense::hover());
    for (i, label) in WEEKDAYS.iter().enumerate() {
        let x = heads.left() + cell * (i as f32 + 0.5);
        ui.painter().text(
            egui::pos2(x, heads.center().y),
            egui::Align2::CENTER_CENTER,
            solidcraft_ui_text::tr_by_id(label),
            font.clone(),
            t.form_dim,
        );
    }
    let first = weekday(year, month, 1);
    let days = days_in_month(year, month);
    let weeks = (first + days + 6) / 7;
    let (grid, _) = ui.allocate_exact_size(vec2(width, cell * weeks as f32), Sense::hover());
    let mut picked = None;
    for day in 1..=days {
        let slot = first + day - 1;
        let min = grid.min + vec2(cell * (slot % 7) as f32, cell * (slot / 7) as f32);
        let rect = Rect::from_min_size(min, vec2(cell, cell)).shrink(1.0);
        let response = ui.interact(rect, month_id.with(("day", year, month, day)), Sense::click());
        let this = Day { year, month, day };
        let chosen = selected == Some(this);
        let fill = if chosen {
            t.accent
        } else if response.hovered() {
            t.hover
        } else {
            egui::Color32::TRANSPARENT
        };
        ui.painter().rect_filled(rect, t.control_radius, fill);
        if this == today && !chosen {
            ui.painter().rect_stroke(rect, t.control_radius, egui::Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
        }
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), chosen, format!("{day} {name} {year}")));
        let ink = if chosen { t.on_accent } else { t.form_ink };
        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, day.to_string(), font.clone(), ink);
        solidcraft_ui_registry::publish_handle(&format!("calendar:{key}:day:{day}"), rect.center());
        if response.clicked() {
            picked = Some(this);
        }
    }
    let (foot, _) = ui.allocate_exact_size(vec2(width, t.control_height), Sense::hover());
    let now = crate::button_at(ui, "today", foot, solidcraft_ui_text::tr_by_id(TODAY), crate::Button::Small);
    solidcraft_ui_registry::publish_handle(&format!("calendar:{key}:today"), foot.center());
    if now.clicked() {
        picked = Some(today);
    }
    picked
}

#[cfg(test)]
#[path = "calendar_tests.rs"]
mod tests;
