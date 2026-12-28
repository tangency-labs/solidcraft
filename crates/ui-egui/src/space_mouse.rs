//! 3D mouse input, shared by the desktop and web apps. Each app reads the device its own way (the
//! desktop through HID, the web app through the browser's Gamepad API) and hands its six raw axes
//! to [`navigate_frame`] once per frame. This module maps them, applies the dead zone and drops
//! 3DxWare's emulated wheel; the page showing the camera moves it (`navigation::device`), so the
//! cap does what that page's camera may do. A device with a program of its own can drive the view
//! through that program instead: the desktop app reads it over the navigation bridge (or
//! OpenAxis) and hands it on as a cap's reading through [`cap_shares_frame`], the drag-like
//! messages of older device apps included ([`drag_travel`]), so every 3D mouse setting applies.

use std::time::Duration;

pub use solidcraft_space_mouse::ButtonSet;

use crate::SolveApp;

pub use solidcraft_space_mouse::{AxisCalibration, Calibration, Kind, Settle};

/// What a 3Dconnexion device reports at full deflection, in raw units, on every axis.
pub const FULL_SCALE: i16 = 350;

/// One reading of the six axes in the device's raw units: X right, Y towards the user, Z down,
/// and the rotations about those axes (right-handed).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Axes {
    pub translation: [i16; 3],
    pub rotation: [i16; 3],
}

impl Axes {
    /// The cap is pushed or turned past the dead zone of a reading read as it reports
    /// ([`DEAD_ZONE`], see [`shares`]): it is being moved.
    pub fn moving(self) -> bool {
        self.moving_past(DEAD_ZONE)
    }

    /// The cap is pushed or turned past `dead_zone` raw units ([`shares`]).
    pub fn moving_past(self, dead_zone: f64) -> bool {
        shares(self, dead_zone).iter().any(|&v| v != 0.0)
    }
}

impl From<Axes> for [i16; 6] {
    fn from(axes: Axes) -> Self {
        let ([x, y, z], [rx, ry, rz]) = (axes.translation, axes.rotation);
        [x, y, z, rx, ry, rz]
    }
}

impl From<[i16; 6]> for Axes {
    fn from([x, y, z, rx, ry, rz]: [i16; 6]) -> Self {
        Self { translation: [x, y, z], rotation: [rx, ry, rz] }
    }
}

/// The 3D mouse as of this frame.
#[derive(Debug, Default)]
pub struct Input {
    /// The device being read: where from and its vendor and product ids (`hid 256f:c63a`,
    /// `web 256f:c63a`), or where from alone (`spacenavd`). Its calibration is saved under it.
    pub device: Option<String>,
    /// This frame's reading, before calibration.
    pub raw: Axes,
    /// The guided calibration while its window is open, and the device it is for.
    pub calibrating: Option<(String, solidcraft_space_mouse::Wizard)>,
    /// Drops readings that have stopped changing close to the dead zone.
    pub settle: solidcraft_space_mouse::Settle,
    /// The buttons down as of the last frame, by number (3Dconnexion's button ids).
    pub buttons: ButtonSet,
    /// The buttons held past the long-press threshold as of the last frame, for a reader that tells
    /// long presses apart (smed); empty for the others.
    pub long_buttons: ButtonSet,
    /// Every button pressed since the app started, so Preferences can list the ones the device has.
    pub seen: ButtonSet,
    /// Every button long-pressed since the app started, so Preferences can list their long jobs.
    pub seen_long: ButtonSet,
    /// The device's rotation lock, for a reader that keeps one (smed: its Lock key or Preferences
    /// switch it, and the reader then sends no rotation); none for the others.
    pub lock: Option<bool>,
    /// A change of the rotation lock asked for in Preferences, for the reader to pass on.
    pub lock_request: Option<bool>,
    /// The modifiers the buttons hold down, as of the last frame.
    pub held: egui::Modifiers,
    /// The modifiers the keyboard holds, as the window last reported them (without `held`).
    pub keyboard: egui::Modifiers,
    /// The device `seen` is about, and the device and calibration `settle` is about.
    pub read_device: Option<String>,
    /// The device `buttons` are of, as the reader said with them.
    pub buttons_device: Option<String>,
    pub settled_for: Option<Calibration>,
    /// The device the calibration notice is up for and when it was shown or last pointed at
    /// (egui time), and the devices it went away from for this run ().
    pub offer_since: Option<(String, f64)>,
    pub offer_hidden: std::collections::BTreeSet<String>,
    /// When the offer was last looked at (egui time): a long gap is time away, not time shown.
    pub offer_seen: f64,
    /// The device last written to the log (one line per connect), `None` for none.
    pub logged_device: Option<String>,
    /// "Restore defaults" was clicked and waits for its answer.
    pub restore_pending: bool,
    /// The last look at the buttons had no state yet (`Buttons::pending`).
    pub buttons_pending: bool,
    /// The reader's connection the last look at the buttons came from (`Buttons::generation`).
    pub buttons_generation: u32,
    /// Nothing arrived since the last frame: the reading is the last value kept (spacenavd sends only on
    /// change, a HID device goes quiet), not a report or record just received, whatever its value. The
    /// calibration window needs the difference.
    pub retained: bool,
    /// The motion `navigate_frame` handed the view this frame (calibrated, reassigned, inverted and
    /// scaled), for the test model on the Preferences page to move with; none when the view got none.
    pub motion: Option<DeviceMotion>,
    /// The test model's view on that page, and when it was last drawn (`test_boat`).
    pub boat: Option<crate::test_boat::Boat>,
    /// The driver mapping navigation used last frame, which says what each axis does to the view.
    pub mapping: Option<DriverMapping>,
    /// Which of the Linux readers exist, as the app's reader last saw them; none where there is
    /// only one way to read the device.
    pub drivers: Option<DriversPresent>,
    /// The device app connected over the navigation bridge, by the name it gave (or "?" before it
    /// gave one); none while no app is connected, and in builds without a bridge.
    pub bridge: Option<String>,
    /// Drops emulated mouse-button events that 3DxWare emits alongside mapped 3D mouse buttons.
    button_guard: ButtonGuard,
}

/// What the Linux reader found: smed's socket, the spacenavd socket and a direct (hidraw) 3D mouse,
/// and whether that device was found but could not be opened (no permission), the last time it tried.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DriversPresent {
    pub smed: bool,
    pub spacenavd: bool,
    pub direct: bool,
    pub denied: bool,
}

/// What the reader saw of the buttons, taken in one look: the device they came from, those down
/// now (by number) and those that went down since the last look, even when they came up again
/// before it. The taps are a set of buttons, not a queue of presses: two taps of one button between
/// two looks reach the app as one, and run its job once. A reader that tells long presses apart
/// (smed) reports them in `long_down` and `long_taps`; a button is then in one or the other.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Buttons {
    pub device: Option<String>,
    pub down: ButtonSet,
    pub taps: ButtonSet,
    pub long_down: ButtonSet,
    pub long_taps: ButtonSet,
    /// The device's rotation lock, from a reader that keeps one.
    pub lock: Option<bool>,
    /// The reader has not yet seen the state of this device's buttons (a HID device's first report that
    /// carries them is still to come), so `down` is not known yet. The first look after that is a
    /// baseline, not a press.
    pub pending: bool,
    /// Which connection of the reader these buttons come from; a different one than the last look means
    /// the reader connected again in between, so what is down now is held, not pressed.
    pub generation: u32,
}

/// A key a 3D mouse button can stand in for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ButtonKey {
    Esc,
    Shift,
    Ctrl,
    Alt,
    Enter,
    Delete,
    Tab,
    Space,
}

/// What a 3D mouse button does.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ButtonJob {
    /// Opens Preferences at Navigation, where the 3D mouse's settings are.
    Settings,
    /// A view as `SolveApp::animate_view` takes it: `fit`, `home` or a standard view (`top`, …).
    View(String),
    /// Stands in for a key: Esc, Enter, Delete, Tab and Space when pressed, Shift, Ctrl and Alt for
    /// as long as it's held.
    Key(ButtonKey),
    /// Runs a command, as its keyboard shortcut would.
    Command(String),
}

/// What each of `device`'s buttons does, by number from 1: what the user set, else for a device
/// we have measured, its printed keys' jobs.
pub fn button_jobs(app: &SolveApp, device: &str) -> std::collections::BTreeMap<u8, ButtonJob> {
    app.preferences.space_mouse_buttons.get(device).cloned().unwrap_or_else(|| default_button_jobs(device))
}

/// A device read through smed starts from what was saved for it read directly. smed passes the axes
/// on unchanged (HID report 0x01, frame for frame) and numbers the keys by the same ids as the HID
/// report, so the calibration, the button jobs and the calibration offer's mark saved for
/// `hid V:P` carry over to `smed V:P`, each unless something is saved for it already. Once the
/// device has a calibration or button jobs of its own (carried over, or set before), it is marked
/// (`space_mouse_adopted`) and never adopts again, so resetting its buttons or forgetting its
/// calibration later is not undone at the next connect. The `hid`
/// entries stay as they are, for when it is read directly again. Long-press jobs have no `hid`
/// counterpart. Returns whether anything carried over.
pub fn adopt_direct_settings(prefs: &mut crate::prefs::Prefs, device: &str) -> bool {
    let Some(ids) = device.strip_prefix("smed ") else { return false };
    if prefs.space_mouse_adopted.contains(device) {
        return false;
    }
    let direct = format!("hid {ids}");
    let mut adopted = false;
    if !prefs.space_mouse_calibrations.contains_key(device)
        && let Some(calibration) = prefs.space_mouse_calibrations.get(&direct).cloned()
    {
        prefs.space_mouse_calibrations.insert(device.to_owned(), calibration);
        adopted = true;
    }
    if !prefs.space_mouse_buttons.contains_key(device)
        && let Some(jobs) = prefs.space_mouse_buttons.get(&direct).cloned()
    {
        prefs.space_mouse_buttons.insert(device.to_owned(), jobs);
        adopted = true;
    }
    if prefs.space_mouse_offered.contains(&direct) && prefs.space_mouse_offered.insert(device.to_owned()) {
        adopted = true;
    }
    // Settled once smed has a calibration or button jobs of its own, carried over or set before: a
    // later reset of them then stays a reset. With neither, a later direct read still carries over.
    if prefs.space_mouse_calibrations.contains_key(device) || prefs.space_mouse_buttons.contains_key(device) {
        prefs.space_mouse_adopted.insert(device.to_owned());
    }
    adopted
}

/// What each of `device`'s buttons does when held past the long-press threshold: what the user set,
/// else the measured defaults. A button with no long job does its short job on a long press too.
pub fn button_long_jobs(app: &SolveApp, device: &str) -> std::collections::BTreeMap<u8, ButtonJob> {
    app.preferences.space_mouse_long_buttons.get(device).cloned().unwrap_or_else(|| default_long_button_jobs(device))
}

/// The vendor and product ids in a device key (`hid 046d:c62b`, `smed 256f:c633`).
fn device_ids(device: &str) -> Option<(u16, u16)> {
    let (vendor, product) = device.split_once(' ')?.1.split_once(':')?;
    Some((u16::from_str_radix(vendor, 16).ok()?, u16::from_str_radix(product, 16).ok()?))
}

/// What Preferences calls button `number` of `device`: the name printed on it for a device we have
/// measured (`T`, `Esc`, `V1`; a symbol key in the user's language), else `Button 3`; a long press's
/// row adds that it is held.
pub fn button_name(device: &str, number: u8, long: bool) -> String {
    use solidcraft_space_mouse::buttons::Printed;
    let printed = device_ids(device).and_then(|(vendor, product)| solidcraft_space_mouse::buttons::printed(vendor, product, number));
    let printed = printed.map(|printed| match printed {
        Printed::Text(text) => text.to_owned(),
        Printed::Roll => tr!("ui.3d_mouse_view_roll").to_string(),
        // Not "Rotation lock": that is the checkbox in the same section, which the key switches.
        Printed::Lock => tr!("ui.3d_mouse_key_lock").to_string(),
    });
    let number = number.to_string();
    match (printed, long) {
        (Some(key), false) => key,
        (Some(key), true) => tr!("ui.3d_mouse_key_held", key = &key),
        (None, false) => tr!("ui.3d_mouse_button", number = &number),
        (None, true) => tr!("ui.3d_mouse_button_long", number = &number),
    }
}

fn job_of(action: solidcraft_space_mouse::buttons::Action) -> Option<ButtonJob> {
    use solidcraft_space_mouse::buttons::Action;
    Some(match action {
        Action::Menu => ButtonJob::Settings,
        Action::Fit => ButtonJob::View("fit".into()),
        Action::ViewTop => ButtonJob::View("top".into()),
        Action::ViewRight => ButtonJob::View("right".into()),
        Action::ViewFront => ButtonJob::View("front".into()),
        Action::ViewBottom => ButtonJob::View("bottom".into()),
        Action::ViewLeft => ButtonJob::View("left".into()),
        Action::ViewBack => ButtonJob::View("back".into()),
        Action::ViewIso => ButtonJob::View("iso".into()),
        Action::Esc => ButtonJob::Key(ButtonKey::Esc),
        Action::Shift => ButtonJob::Key(ButtonKey::Shift),
        Action::Ctrl => ButtonJob::Key(ButtonKey::Ctrl),
        Action::Alt => ButtonJob::Key(ButtonKey::Alt),
        Action::Enter => ButtonJob::Key(ButtonKey::Enter),
        Action::Delete => ButtonJob::Key(ButtonKey::Delete),
        Action::Tab => ButtonJob::Key(ButtonKey::Tab),
        Action::Space => ButtonJob::Key(ButtonKey::Space),
        Action::Roll | Action::RotationLock => return None,
    })
}

/// The ids whose measured jobs `device` starts with. The SpaceMouse Enterprise gets them only through
/// smed, which they came with: read directly it keeps starting with no jobs, as it always did.
fn measured_ids(device: &str) -> Option<(u16, u16)> {
    let ids = device_ids(device)?;
    (ids != (0x256f, 0xc633) || device.starts_with("smed ")).then_some(ids)
}

/// The printed keys' jobs on a device we have measured (`solidcraft_space_mouse::buttons`), from
/// its key (`hid 046d:c62b`, `web 046d:c62b`, `smed 256f:c633`). Only a key with vendor and product
/// ids gets them: the `spacenavd` and `3dxware` keys carry no ids, and spacenavd numbers its buttons
/// from 0, not by 3Dconnexion's ids as the table does. Keys with no job here (Roll, the rotation
/// lock, which a driver that keeps one handles itself) start empty, and so does an Enterprise read
/// without smed (`measured_ids`).
/// The SpaceMouse Enterprise read through smed also starts with SolidCraft's commands on its keys
/// 1–12 (`ENTERPRISE_COMMANDS`).
pub fn default_button_jobs(device: &str) -> std::collections::BTreeMap<u8, ButtonJob> {
    let table = measured_ids(device).and_then(|(vendor, product)| solidcraft_space_mouse::buttons::defaults(vendor, product));
    let mut jobs: std::collections::BTreeMap<u8, ButtonJob> =
        table.unwrap_or_default().into_iter().filter_map(|(number, action)| Some((number, job_of(action)?))).collect();
    if device.starts_with("smed ") && device_ids(device) == Some(ENTERPRISE) {
        jobs.extend(ENTERPRISE_COMMANDS.iter().map(|&(number, id)| (number, ButtonJob::Command(id.into()))));
    }
    jobs
}

/// The SpaceMouse Enterprise's vendor and product ids.
const ENTERPRISE: (u16, u16) = (0x256f, 0xc633);

/// SolidCraft's commands on the SpaceMouse Enterprise's keys 1–12 read through smed, by button
/// number (13 to 22 are printed "1" to "10", 77 and 78 "11" and "12"). 3Dconnexion's driver gives
/// these keys a job per application, so they are SolidCraft's choice rather than a measurement
/// (`solidcraft_space_mouse::buttons` holds those): the display's top row sketches, its bottom row
/// models, and 11 and 12 undo and redo. The views have keys of their own (T, R, F, ISO, Fit).
const ENTERPRISE_COMMANDS: &[(u8, &str)] = &[
    (13, "sketch.create"),
    (14, "sketch.line"),
    (15, "sketch.rectangle.two_point"),
    (16, "sketch.circle.center"),
    (17, "sketch.dimension"),
    (18, "sketch.finish"),
    (19, "solid.extrude"),
    (20, "solid.revolve"),
    (21, "solid.fillet"),
    (22, "solid.hole"),
    (77, "edit.undo"),
    (78, "edit.redo"),
];

/// The buttons the Buttons section lists for `device` before any is pressed: every key we have
/// measured on it, with or without a job. None for a device we haven't measured, or for an
/// Enterprise read without smed (`measured_ids`), whose buttons show once pressed, as before.
pub fn known_buttons(device: &str) -> Vec<u8> {
    measured_ids(device).map(|(vendor, product)| solidcraft_space_mouse::buttons::measured(vendor, product)).unwrap_or_default()
}

/// The measured long-press jobs of `device` (the Enterprise's T, R and F give the opposite views).
pub fn default_long_button_jobs(device: &str) -> std::collections::BTreeMap<u8, ButtonJob> {
    let table = measured_ids(device).and_then(|(vendor, product)| solidcraft_space_mouse::buttons::long_defaults(vendor, product));
    table.unwrap_or_default().into_iter().filter_map(|(number, action)| Some((number, job_of(action)?))).collect()
}

/// Whether a button may do anything now: only where navigation and the keyboard shortcuts would
/// work (`navigate_frame`, `toolbar::shortcuts`), so a press in the background, with a picker open
/// or while a field takes the keyboard doesn't move the view or run a command. The display says
/// "paused" while this is false for a window with the focus.
pub fn buttons_active(app: &SolveApp, ctx: &egui::Context, focused: bool) -> bool {
    app.preferences.space_mouse_enabled
        && focused
        && !app.prefs_window.shell.open
        && app.space_mouse.calibrating.is_none()
        && !app.home.open
        && !app.file_picker_busy()
        && !app.file_load_holds()
        // The keyboard shortcuts wait for a report draft too (`SolveApp::logic`).
        && app.issue_report.draft.is_none()
        && !crate::keymap::capturing(app)
        && !(egui::Popup::is_any_open(ctx) || crate::ui_kit::Menu::any_open(ctx))
        && !ctx.egui_wants_keyboard_input()
        && !crate::dim_view::editing()
        && !crate::dialogs_save_mesh::popup_open(ctx)
        && crate::toolbar::design_shown(app)
}

/// The 3D mouse's buttons this frame (`buttons`, bit N for button N + 1), before the app sees the
/// frame's input: each button just pressed does its job, and those standing in for Shift, Ctrl or
/// Alt hold them while down. Nothing runs where navigation wouldn't (`buttons_active`), so pressing
/// a button in Preferences finds it in the list instead, and a press made then isn't run later.
pub fn buttons_hook(app: &mut SolveApp, ctx: &egui::Context, seen: Buttons, raw: &mut egui::RawInput) {
    // The device the buttons came from, not the one the last frame ended with: a switch of device
    // (or a first one) starts the button history afresh at what is down now, so a button already down
    // when the device changes (held through a switch of reader) is not a press on the new device. A
    // press made on it is in `taps`, so it still runs the new device's own mapping.
    // The same for the first look at the buttons' state after a look that had none to give (the reader
    // had connected but the device had not yet reported them): what is down in it is held, not pressed.
    if app.space_mouse.buttons_device != seen.device
        || app.space_mouse.buttons_generation != seen.generation
        || (app.space_mouse.buttons_pending && !seen.pending)
    {
        app.space_mouse.buttons_device = seen.device.clone();
        app.space_mouse.buttons = seen.down;
        app.space_mouse.long_buttons = seen.long_down;
    }
    app.space_mouse.buttons_pending = seen.pending;
    app.space_mouse.buttons_generation = seen.generation;
    app.space_mouse.lock = seen.lock;
    let buttons = seen.down;
    let long_buttons = seen.long_down;
    let pressed = buttons.minus(app.space_mouse.buttons) | seen.taps;
    let long_pressed = long_buttons.minus(app.space_mouse.long_buttons) | seen.long_taps;
    app.space_mouse.buttons = buttons;
    app.space_mouse.long_buttons = long_buttons;
    app.space_mouse.seen |= buttons | seen.taps;
    app.space_mouse.seen_long |= long_buttons | seen.long_taps;
    // The keyboard's own modifiers, from what the window was told before anything is added to it.
    // egui drops its modifiers when the window loses focus, so those go too.
    let mut focused = ctx.input(|i| i.focused);
    for event in &raw.events {
        match event {
            egui::Event::ModifiersChanged(modifiers) => app.space_mouse.keyboard = *modifiers,
            egui::Event::WindowFocused(now) => {
                focused = *now;
                if !now {
                    app.space_mouse.keyboard = egui::Modifiers::NONE;
                }
            }
            _ => {}
        }
    }
    let keyboard = app.space_mouse.keyboard;
    let mut held = egui::Modifiers::NONE;
    let device = seen.device.clone().filter(|_| buttons_active(app, ctx, focused));
    let jobs = device.as_ref().map(|device| button_jobs(app, device)).unwrap_or_default();
    let long_jobs = device.as_ref().map(|device| button_long_jobs(app, device)).unwrap_or_default();
    let before = std::mem::replace(&mut app.space_mouse.held, egui::Modifiers::NONE);
    // Each button with a job for either kind of press: its short job, and its long job (the short
    // one when it has none of its own).
    let numbers: std::collections::BTreeSet<u8> = jobs.keys().chain(long_jobs.keys()).copied().collect();
    let mut non_modifier_active = false;
    for number in numbers {
        let short = jobs.get(&number);
        let long = long_jobs.get(&number).or(short);
        for (job, down, active) in [(short, buttons, pressed), (long, long_buttons, long_pressed)] {
            let Some(job) = job else { continue };
            match job {
                ButtonJob::Key(ButtonKey::Shift) if down.contains(number) => held.shift = true,
                ButtonJob::Key(ButtonKey::Alt) if down.contains(number) => held.alt = true,
                ButtonJob::Key(ButtonKey::Ctrl) if down.contains(number) => {
                    held.ctrl = true;
                    // Ctrl is the command key everywhere but on a Mac.
                    held.command |= !cfg!(target_os = "macos");
                }
                _ => {}
            }
            if !is_modifier_job(job) && (down.contains(number) || active.contains(number)) {
                non_modifier_active = true;
            }
            if active.contains(number) && !behind_card(ctx, job) {
                run_button_job(app, job, keyboard, raw);
            }
        }
    }
    if !app.preferences.space_mouse_enabled {
        app.space_mouse.button_guard.active_at = None;
    }
    let now = raw.time.unwrap_or_else(|| ctx.input(|i| i.time));
    app.space_mouse.button_guard.filter(non_modifier_active, now, ctx, &mut raw.events);
    app.space_mouse.held = held;
    let add = |modifiers: &mut egui::Modifiers| {
        modifiers.shift |= held.shift;
        modifiers.alt |= held.alt;
        modifiers.ctrl |= held.ctrl;
        modifiers.command |= held.command;
    };
    // egui keeps modifiers from frame to frame and takes new ones from `ModifiersChanged`: the
    // keyboard's get the held ones added, and a change in what's held is one of its own.
    let mut changed = false;
    for event in &mut raw.events {
        match event {
            egui::Event::ModifiersChanged(modifiers) => {
                add(modifiers);
                changed = true;
            }
            egui::Event::PointerButton { modifiers, .. } | egui::Event::Key { modifiers, .. } | egui::Event::MouseWheel { modifiers, .. } => {
                add(modifiers);
            }
            _ => {}
        }
    }
    if !changed && held != before {
        let mut modifiers = keyboard;
        add(&mut modifiers);
        raw.events.insert(0, egui::Event::ModifiersChanged(modifiers));
    }
}

/// Whether a card or modal window holds `job` back, as it holds back the keyboard's shortcuts
/// (`toolbar::shortcuts`): a command or Settings would act behind it. A key still reaches the card,
/// and a view only turns the camera.
pub(crate) fn behind_card(ctx: &egui::Context, job: &ButtonJob) -> bool {
    matches!(job, ButtonJob::Command(_) | ButtonJob::Settings) && crate::ui_kit::Container::modal_input_blocked(ctx)
}

// `modifiers` are the keyboard's own; the Esc event pushed here still gets the modifiers other buttons hold
// down, because `buttons_hook` adds them to every key event of the frame after all the jobs have run.
pub(crate) fn run_button_job(app: &mut SolveApp, job: &ButtonJob, modifiers: egui::Modifiers, raw: &mut egui::RawInput) {
    match job {
        // Navigation, where the 3D mouse's section is.
        ButtonJob::Settings => crate::prefs::open_at(app, crate::prefs::PAGE_MOUSE3D),
        ButtonJob::View(view) => show_view(app, view),
        ButtonJob::Key(key @ (ButtonKey::Esc | ButtonKey::Enter | ButtonKey::Delete | ButtonKey::Tab | ButtonKey::Space)) => {
            let key = match key {
                ButtonKey::Enter => egui::Key::Enter,
                ButtonKey::Delete => egui::Key::Delete,
                ButtonKey::Tab => egui::Key::Tab,
                ButtonKey::Space => egui::Key::Space,
                _ => egui::Key::Escape,
            };
            for pressed in [true, false] {
                raw.events.push(egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
            }
        }
        ButtonJob::Key(_) => {}
        ButtonJob::Command(id) => {
            if job_runs_now(app, job) {
                app.start(id);
            }
        }
    }
}

/// Whether a key with `job` would run it now: a command only where a click on its toolbar button
/// would start it ([`toolbar_starts`]); views, keys and Settings always.
/// The display greys what this is false for, so it shows what the keys do.
pub fn job_runs_now(app: &SolveApp, job: &ButtonJob) -> bool {
    match job {
        ButtonJob::Command(id) => solidcraft_engine::find_command(id).is_some_and(|c| toolbar_starts(app, c)),
        ButtonJob::Settings | ButtonJob::View(_) | ButtonJob::Key(_) => true,
    }
}

/// Whether a click on `command`'s toolbar button would start it now. A planned command starts only
/// where its button opens something, as Base View's does in Drawing.
fn toolbar_starts(app: &SolveApp, command: &solidcraft_engine::CommandSpec) -> bool {
    !crate::toolbar::coming_soon(app, command) && crate::toolbar::can_start(app, &crate::render_workspace::interactive_command_info(app, command))
}

/// Runs the command a device app names by its id, as a click on its toolbar button does: refused
/// where the button is grey ([`toolbar_starts`]), and the command of the tool, dialog or window that
/// is open ends it while clicks do. Nothing runs where a 3D mouse key does nothing
/// ([`buttons_active`]), behind a modal card such as "Save changes?", or once a command run earlier
/// in the frame has opened a menu. Returns whether it started or ended the command; a command that
/// then finds it cannot go on says so in the status bar.
pub fn run_command(app: &mut SolveApp, ctx: &egui::Context, id: &str) -> bool {
    // `buttons_active` sees a menu once it is drawn; one opened this frame is only in the app's state.
    let menu = app.viewport.context_menu.is_some();
    if menu || crate::ui_kit::Container::modal_input_blocked(ctx) || !buttons_active(app, ctx, ctx.input(|i| i.focused)) {
        return false;
    }
    let Some(command) = solidcraft_engine::find_command(id).filter(|command| toolbar_starts(app, command)) else { return false };
    if !crate::toolbar::end_running_tool(app, command.id) {
        // As a button of its own does: the family's main button keeps the variant it remembers.
        app.start_pinned(command.id, None);
    }
    true
}

/// The commands of `watched` that would not start now, in the order given: one SolidCraft does not
/// know, or one whose toolbar button would not start it ([`toolbar_starts`]). A device app on the
/// navigation bridge names the commands on its keys and greys these; [`run_command`] refuses them.
pub fn commands_not_running_now<'a>(app: &SolveApp, watched: &'a [String]) -> Vec<&'a str> {
    watched.iter().map(String::as_str).filter(|id| !solidcraft_engine::find_command(id).is_some_and(|command| toolbar_starts(app, command))).collect()
}

/// Whether `job` acts as a held keyboard modifier rather than a standalone action.
fn is_modifier_job(job: &ButtonJob) -> bool {
    matches!(job, ButtonJob::Key(ButtonKey::Shift | ButtonKey::Ctrl | ButtonKey::Alt))
}

/// 3DxWare turns a 3D mouse's side buttons into mouse-button clicks or menus for programs it has
/// no profile for (its keyboard and mouse emulation, as it does for the wheel; #1380, #25764).
/// While a SpaceMouse button with a non-modifier SolidCraft job is active and for [`WHEEL_QUIET_S`]
/// after, drop emulated secondary, middle, and extra pointer-button events so the button runs its
/// mapped job only without also opening a context or radial menu. Held modifier buttons
/// (`Shift`, `Ctrl`, `Alt`) and real mouse buttons already held down keep their pointer events.
#[derive(Debug, Default)]
struct ButtonGuard {
    active_at: Option<f64>,
    suppressed: [bool; 4],
}

impl ButtonGuard {
    fn slot(button: egui::PointerButton) -> Option<usize> {
        match button {
            egui::PointerButton::Secondary => Some(0),
            egui::PointerButton::Middle => Some(1),
            egui::PointerButton::Extra1 => Some(2),
            egui::PointerButton::Extra2 => Some(3),
            _ => None,
        }
    }

    fn filter(&mut self, active: bool, now: f64, ctx: &egui::Context, events: &mut Vec<egui::Event>) {
        if active {
            self.active_at = Some(now);
        }
        let recent = self.active_at.is_some_and(|at| (0.0..=WHEEL_QUIET_S).contains(&(now - at)));
        events.retain(|event| {
            let egui::Event::PointerButton { button, pressed, .. } = event else { return true };
            let Some(slot) = Self::slot(*button) else { return true };
            if *pressed {
                if recent {
                    self.suppressed[slot] = true;
                    return false;
                }
                return true;
            }
            if self.suppressed[slot] {
                self.suppressed[slot] = false;
                return false;
            }
            !(recent && !ctx.input(|i| i.pointer.button_down(*button)))
        });
    }
}

/// Seconds after the cap last moved that wheel events are still taken for 3DxWare's: one can be
/// queued just before the cap stops and only reach the next frame.
pub const WHEEL_QUIET_S: f64 = 0.15;

/// 3DxWare turns the cap's motion into mouse-wheel turns for programs it has no profile for (its
/// keyboard and mouse emulation), browsers included (#1336, #1380). Both apps read the cap
/// themselves, so those are dropped: wheel events while the cap is moving and for
/// [`WHEEL_QUIET_S`] after. 3DxWare sends them only well past the dead zone (from about a third
/// of full deflection), never at rest, so a wheel turn with the cap at rest is the user's.
#[derive(Debug, Default)]
pub struct WheelGuard {
    moved_at: Option<f64>,
}

impl WheelGuard {
    /// Takes this frame's reading (`now` in seconds) and drops the frame's wheel events if they
    /// are 3DxWare's.
    pub fn filter(&mut self, moving: bool, now: f64, events: &mut Vec<egui::Event>) {
        if moving {
            self.moved_at = Some(now);
        }
        let recent = self.moved_at.is_some_and(|at| (0.0..=WHEEL_QUIET_S).contains(&(now - at)));
        if recent {
            events.retain(|e| !matches!(e, egui::Event::MouseWheel { .. } | egui::Event::Zoom(_)));
        }
    }
}

/// Where one physical axis goes: its logical axis, and how.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AxisRule {
    pub output: usize,
    pub enabled: bool,
    pub reversed: bool,
    pub scale: f64,
}

/// The physical-to-logical axis mapping 3DxWare applies (the desktop reads it from the driver's
/// profile; direct reads bypass the driver).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DriverMapping {
    pub axes: [AxisRule; 6],
    pub overall_scale: f64,
}

impl Default for DriverMapping {
    fn default() -> Self {
        Self { axes: std::array::from_fn(|output| AxisRule { output, enabled: true, reversed: false, scale: 1.0 }), overall_scale: 1.0 }
    }
}

impl DriverMapping {
    /// What 3DxWare applies by default in object mode (#1172): the physical Ry and Rz swapped and
    /// reversed, so a tilt left/right rolls and a twist spins.
    pub fn object_mode() -> Self {
        let mut mapping = Self::default();
        mapping.axes[4] = AxisRule { output: 5, enabled: true, reversed: true, scale: 1.0 };
        mapping.axes[5] = AxisRule { output: 4, enabled: true, reversed: true, scale: 1.0 };
        mapping
    }

    /// The mapping with the user's per-axis choices folded in: `reverse` flips and `speed` scales
    /// each physical axis of the cap. A speed that is not a finite number counts as 1.
    pub fn with_user_axes(mut self, reverse: [bool; 6], speed: [f32; 6]) -> Self {
        for ((rule, reverse), speed) in self.axes.iter_mut().zip(reverse).zip(speed) {
            rule.reversed ^= reverse;
            rule.scale *= if speed.is_finite() { f64::from(speed).clamp(0.0, 3.0) } else { 1.0 };
        }
        self
    }

    /// The logical axes of a reading read as it reports, with [`DEAD_ZONE`] around rest.
    pub fn apply(self, axes: Axes) -> Motion {
        self.apply_past(axes, DEAD_ZONE)
    }

    /// The logical axes of a reading with `dead_zone` raw units around rest ([`shares`]): 0 for a
    /// calibrated reading, whose calibration has taken the device's own dead zone off already
    /// ([`reading_dead_zone`]).
    pub fn apply_past(self, axes: Axes, dead_zone: f64) -> Motion {
        let raw = shares(axes, dead_zone);
        let mut logical = [0.0; 6];
        for (input, rule) in self.axes.iter().enumerate() {
            if rule.enabled {
                let sign = if rule.reversed { -1.0 } else { 1.0 };
                if let Some(slot) = logical.get_mut(rule.output) {
                    *slot = raw[input] * sign * rule.scale * self.overall_scale;
                }
            }
        }
        Motion { translation: [logical[0], logical[1], logical[2]], rotation: [logical[3], logical[4], logical[5]] }
    }
}

/// The logical axes after the mapping, each in -1..1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Motion {
    pub translation: [f64; 3],
    pub rotation: [f64; 3],
}

/// One frame of 3D mouse motion, waiting for the page that shows the camera: the logical axes,
/// and how many seconds of motion they stand for (the frame's time, scaled by the speed).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DeviceMotion {
    pub motion: Motion,
    pub seconds: f64,
}

/// The saved calibration of the device being read, when it has one.
pub fn calibration(app: &SolveApp) -> Option<Calibration> {
    app.space_mouse.device.as_ref().and_then(|device| app.preferences.space_mouse_calibrations.get(device)).copied()
}

/// A reading on 3Dconnexion's axes: through `calibration` when there is one. Whether the cap is
/// moving is asked of this, never of the raw reading, so a device resting off zero isn't "moving"
/// and a short-range one moves as soon as it does.
pub fn calibrated(axes: Axes, calibration: Option<Calibration>) -> Axes {
    calibration.map_or(axes, |calibration| calibration.apply(axes.into()).into())
}

/// A calibrated reading of a return-to-centre cap through `settle`, `seconds` after the last
/// frame's: a lean held still near rest drops to 0 ([`Settle`]). Any other reading as it is.
fn settled(axes: Axes, calibration: Option<Calibration>, settle: &mut Settle, seconds: f64) -> Axes {
    match calibration {
        Some(calibration) if calibration.kind == solidcraft_space_mouse::Kind::ReturnToCenter => settle.filter(axes.into(), seconds).into(),
        _ => axes,
    }
}

/// Whether navigation reads `axes` from `device` as moving: through its `calibration`, through
/// `settle` as the last frame left it (a copy: the frame's own is not advanced) and past
/// [`reading_dead_zone`]. A lean that navigation has settled is not moving, so it doesn't keep the
/// wheel filter dropping the user's wheel or wake an idle page; a new push, however gentle, changes
/// the reading, so it is (#32226).
pub fn moving_as_navigated(axes: Axes, calibration: Option<Calibration>, mut settle: Settle, device: Option<&str>) -> bool {
    settled(calibrated(axes, calibration), calibration, &mut settle, 0.0).moving_past(reading_dead_zone(calibration, device))
}

/// The device's six calibrated motions, in the order of a reading: what each axis can be driven
/// by. They name no kind of device, since calibration defined them: Translation X is whatever the
/// user did for "slide right".
pub const MOTIONS: [&str; 6] = [
    "ui.3d_mouse_motion_translation_x",
    "ui.3d_mouse_motion_translation_y",
    "ui.3d_mouse_motion_translation_z",
    "ui.3d_mouse_motion_rotation_x",
    "ui.3d_mouse_motion_rotation_y",
    "ui.3d_mouse_motion_rotation_z",
];

/// What each logical axis does to the view, as `navigation::device_camera` applies it.
const VIEW_AXES: [&str; 6] = [
    "ui.3d_mouse_view_pan_sideways",
    "ui.3d_mouse_view_zoom",
    "ui.3d_mouse_view_pan_up_down",
    "ui.3d_mouse_view_orbit_up_down",
    "ui.3d_mouse_view_orbit_sideways",
    "ui.3d_mouse_view_roll",
];

/// The label of axis row `row`: what it does to the view through `mapping`, the mapping
/// navigation really uses, or "off" when that mapping leaves it out. Without a mapping (a build
/// with no 3D mouse reader, since the apps run navigation every frame before drawing), a plain
/// "Axis {n}": neither a guess at the view nor a motion name, which the dropdown already uses.
/// Two rows a driver profile sends to the same output both get its label; that's what they do.
pub fn row_label(mapping: Option<DriverMapping>, row: usize) -> &'static str {
    match mapping.and_then(|mapping| mapping.axes.get(row).copied()) {
        Some(rule) if rule.enabled => VIEW_AXES.get(rule.output).copied().unwrap_or("ui.3d_mouse_view_off"),
        Some(_) => "ui.3d_mouse_view_off",
        None => "ui.3d_mouse_view_unmapped",
    }
}

/// What the view does with calibrated motion `motion` under the axis assignment `source`: the label
/// of the row that reads it, the same label the rows show (and so the same after an invert or a
/// reassignment). `None` for a motion no row reads (an assignment that is not one motion per row).
pub fn motion_story(mapping: Option<DriverMapping>, source: [usize; 6], motion: usize) -> Option<&'static str> {
    source.iter().position(|&s| s == motion).map(|row| row_label(mapping, row))
}

/// What the circles' tooltips say each calibrated motion does, in `language`: `motion_story`, worded
/// as the rows are (a motion nothing reads says nothing). It names the view axis the motion drives,
/// not a direction, so an inverted axis reads the same; the page says the circles are before invert.
pub(crate) fn stories(language: &str, mapping: Option<DriverMapping>, source: [usize; 6]) -> [String; 6] {
    std::array::from_fn(|motion| {
        let row = source.iter().position(|&s| s == motion);
        motion_story(mapping, source, motion)
            .zip(row)
            .map(|(label, row)| solidcraft_ui_text::Locale::for_language(language).format(label, &[("n", &(row + 1).to_string())]))
            .unwrap_or_default()
    })
}

/// Which of the cap's motions drives each of its axes (`Prefs::space_mouse_axis_source`): row
/// `r` reads motion `source[r]`. Each motion drives exactly one row.
pub const SAME_AXES: [usize; 6] = [0, 1, 2, 3, 4, 5];

/// The reading with its rows reassigned: row `r` takes motion `source[r]`. A `source` that
/// isn't one motion per row reads as [`SAME_AXES`].
pub fn reassigned(axes: Axes, source: [usize; 6]) -> Axes {
    let source = if drives_each_once(source) { source } else { SAME_AXES };
    let raw: [i16; 6] = axes.into();
    source.map(|from| raw.get(from).copied().unwrap_or(0)).into()
}

/// Makes `row` read motion `from`. The row that read `from` before takes this row's old motion,
/// so each motion still drives exactly one row.
pub fn reassign(source: &mut [usize; 6], row: usize, from: usize) {
    if let Some(other) = source.iter().position(|&s| s == from)
        && row < source.len()
    {
        source.swap(row, other);
    }
}

/// Whether each of the six motions drives exactly one row.
pub fn drives_each_once(source: [usize; 6]) -> bool {
    let mut seen = [false; 6];
    source.iter().all(|&from| seen.get_mut(from).is_some_and(|seen| !std::mem::replace(seen, true)))
}

/// How long the calibration window waits before the next frame: 30 a second while the reading
/// changes, 10 while it holds still (the wizard goes by elapsed time, so a still reading needs only
/// enough frames for its timers), and 4 while the window is not in use. Every frame redraws the 3D
/// view behind the window as well, so this is most of what the window costs.
pub(crate) fn calibration_repaint_after(reading_changed: bool, focused: bool) -> Duration {
    Duration::from_millis(match (focused, reading_changed) {
        (false, _) => 250,
        (true, true) => 33,
        (true, false) => 100,
    })
}

/// Hands one frame of 3D mouse input, `seconds` after the previous frame, to the page showing
/// the camera. Nothing happens with navigation switched off, on the start page or while a file
/// picker is open, or while the reading is inside the dead zone (after calibration, which takes
/// off the device's own rest offset), so a cap resting just off zero doesn't keep redrawing.
/// Returns whether there was motion to hand over; it then asks for the next frame itself. The
/// reading goes through the device's saved calibration first, when it has one; while the
/// calibration window is open, the reading goes to it instead and the view stays put.
pub fn navigate_frame(app: &mut SolveApp, ctx: &egui::Context, mapping: DriverMapping, axes: Axes, seconds: f64) -> bool {
    let changed = app.space_mouse.raw != axes;
    app.space_mouse.raw = axes;
    app.space_mouse.motion = None;
    app.space_mouse.mapping = Some(mapping);
    if app.space_mouse.read_device != app.space_mouse.device {
        // Another device: its buttons and its resting hand are not the last one's.
        app.space_mouse.read_device = app.space_mouse.device.clone();
        app.space_mouse.seen = ButtonSet::EMPTY;
        app.space_mouse.seen_long = ButtonSet::EMPTY;
        app.space_mouse.settle = Default::default();
    }
    let calibration = calibration(app);
    if app.space_mouse.settled_for != calibration {
        app.space_mouse.settled_for = calibration;
        app.space_mouse.settle = Default::default();
    }
    if let Some((device, wizard)) = &mut app.space_mouse.calibrating {
        if app.space_mouse.device.as_ref() == Some(device) {
            wizard.feed_reading(axes.into(), seconds, !app.space_mouse.retained);
            ctx.request_repaint_after(calibration_repaint_after(changed, ctx.input(|i| i.focused)));
            return false;
        }
        // Another device is being read now, or none: what was recorded isn't its.
        app.space_mouse.calibrating = None;
    }
    let axes = calibrated(axes, calibration);
    // A hand leaning on a cap, holding it just past the dead zone, doesn't creep the view. A
    // trackball's slow roll is steady and meant, and a device without a calibration is read as it reports.
    let axes = settled(axes, calibration, &mut app.space_mouse.settle, seconds);
    // Then the user's choice of which motion drives which axis (invert and speed then go with the
    // axis, not the motion). After the settle: that works on the device's own calibrated axes.
    let axes = reassigned(axes, app.preferences.space_mouse_axis_source);
    // A calibrated reading has had the device's own dead zone taken off; one read as it reports
    // gets the usual one. Never both: a second dead zone would swallow the start of every push.
    let dead_zone = reading_dead_zone(calibration, app.space_mouse.device.as_deref());
    // Back at rest: the next push picks what the view turns around afresh.
    let moving = axes.moving_past(dead_zone);
    if !moving {
        crate::navigation::device_at_rest(app);
    }
    // Only the window with focus: with two windows open, the cap moves the one being used, not both.
    if !app.preferences.space_mouse_enabled || app.home.open || app.file_picker_busy() || !moving || !ctx.input(|i| i.focused) {
        return false;
    }
    let speed = f64::from(app.preferences.space_mouse_speed);
    if !speed.is_finite() {
        return false;
    }
    app.begin_external_navigation();
    let step = frame_step(seconds);
    let handed = DeviceMotion {
        motion: moved_as(
            mapping.with_user_axes(app.preferences.space_mouse_reverse, app.preferences.space_mouse_axis_speed).apply_past(axes, dead_zone),
            app.preferences.space_mouse_motion,
        ),
        seconds: step * speed.clamp(0.1, 5.0),
    };
    app.space_mouse.motion = Some(handed);
    app.viewport.device_motion = Some(handed);
    // The next frame as soon as the display takes one, as a drag gets: a fixed 16 ms timer drew the
    // cap's motion at about 60 frames a second whatever the display, unevenly on a faster one (#32226).
    ctx.request_repaint();
    true
}

/// The largest value a device app's message may carry (points, or zoom steps): a huge or
/// hostile number is cut to this before it becomes cap travel.
pub const BRIDGE_MAX_STEP: f64 = 10_000.0;

/// The standard views a device app may ask for over the navigation bridge, by the names
/// `SolveApp::animate_view` takes ("fit" frames everything, as Fit does).
pub const BRIDGE_VIEWS: [&str; 8] = ["front", "back", "left", "right", "top", "bottom", "iso", "fit"];

/// One value of a device app's message: finite and within [`BRIDGE_MAX_STEP`], else none.
pub fn bridge_step(value: f64) -> f64 {
    if value.is_finite() { value.clamp(-BRIDGE_MAX_STEP, BRIDGE_MAX_STEP) } else { 0.0 }
}

/// How far one zoom step of a device app (the bridge's `zoom`, a click of its ring or wheel) moves
/// the camera: this share of its distance, compounded, as a wheel click does.
pub const DEVICE_APP_ZOOM_STEP: f64 = 0.08;

/// How far one point of a device app's roll turns the view about the line of sight, in radians:
/// as far as one point of an orbit drag turns a free view.
pub const DEVICE_APP_ROLL_PER_POINT: f64 = 0.008;

/// The most cap travel a device app's drag-like messages may queue on one axis, in seconds of
/// full deflection: a flood moves the view at the cap's top speed for at most this long.
pub const MAX_CAP_TRAVEL: f64 = 1.0;

/// A device app's drag-like navigation (the navigation bridge's `axis`, `roll` and `zoom`) as the
/// travel of a 3D mouse's cap, so it reaches the view as a cap's reading through
/// [`cap_shares_frame`] and every 3D mouse setting applies to it. For each axis of a `motion`
/// (tx, ty, tz, rx, ry, rz), the seconds a full deflection takes to move the view as far as the
/// message says at speed 1, read without a driver profile in the Object motion model:
///
/// - `pan` (x, y) as a pan drag of as many points in a view `height` points tall: tx, tz;
/// - `zoom` in steps of [`DEVICE_APP_ZOOM_STEP`], positive zooming in: ty;
/// - `orbit` (x, y) as an orbit drag of as many points: x on rz reversed, y on rx;
/// - `roll` in points of [`DEVICE_APP_ROLL_PER_POINT`], positive turning the model clockwise on
///   the screen: ry reversed.
///
/// The reversed ones are the cap's Ry and Rz, which the object mode swaps and reverses
/// ([`DriverMapping::object_mode`]). Values that aren't finite numbers count as none.
pub fn drag_travel(orbit: [f64; 2], pan: [f64; 2], zoom: f64, roll: f64, height: f64) -> [f64; 6] {
    use crate::navigation::{CAP_ORBIT_POINTS_PER_SECOND, CAP_PAN_PER_SECOND, CAP_RADIANS_PER_SECOND, CAP_ZOOM_PER_SECOND};
    let [ox, oy] = orbit.map(bridge_step);
    let [px, py] = pan.map(bridge_step);
    let pan_per_second = CAP_PAN_PER_SECOND * if height.is_finite() { height.max(1.0) } else { 1.0 };
    [
        px / pan_per_second,
        bridge_step(zoom) * DEVICE_APP_ZOOM_STEP / CAP_ZOOM_PER_SECOND,
        py / pan_per_second,
        oy / CAP_ORBIT_POINTS_PER_SECOND,
        -bridge_step(roll) * DEVICE_APP_ROLL_PER_POINT / CAP_RADIANS_PER_SECOND,
        -ox / CAP_ORBIT_POINTS_PER_SECOND,
    ]
    .map(|travel| travel.clamp(-MAX_CAP_TRAVEL, MAX_CAP_TRAVEL))
}

/// Cap travel a device app queued ([`drag_travel`]) that the view hasn't been handed yet.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CapTravel([f64; 6]);

impl CapTravel {
    /// Queues more travel, each axis within [`MAX_CAP_TRAVEL`]; a value that isn't a finite
    /// number counts as none.
    pub fn add(&mut self, travel: [f64; 6]) {
        for (left, more) in self.0.iter_mut().zip(travel) {
            *left = (*left + bridge_step(more)).clamp(-MAX_CAP_TRAVEL, MAX_CAP_TRAVEL);
        }
    }

    /// Nothing queued.
    pub fn is_still(&self) -> bool {
        self.0 == [0.0; 6]
    }

    /// The travel still queued, by axis.
    pub fn left(&self) -> [f64; 6] {
        self.0
    }

    /// This frame's part of the travel as the cap's deflection (shares for [`cap_shares_frame`]):
    /// as much as a full deflection covers in the frame's step, which [`navigate_frame`] takes from
    /// `seconds` the same way, and the rest left for the next frames. A quick flick moves the view
    /// as far as it said, but no faster than the cap can. No time (the first frame) takes none.
    pub fn take_shares(&mut self, seconds: f64) -> [f64; 6] {
        let step = frame_step(seconds);
        if step <= 0.0 {
            return [0.0; 6];
        }
        let shares = self.0.map(|left| (left / step).clamp(-1.0, 1.0));
        for (left, share) in self.0.iter_mut().zip(shares) {
            *left -= share * step;
            if left.abs() < 1e-9 {
                *left = 0.0;
            }
        }
        shares
    }
}

/// The time one frame of 3D mouse motion stands for: a long gap (the first frame after a pause)
/// moves as far as a 50 ms one.
fn frame_step(seconds: f64) -> f64 {
    if seconds.is_finite() { seconds.clamp(0.0, 0.05) } else { 0.0 }
}

/// Shows the standard views a device app asked for (the bridge's `view`; names outside
/// [`BRIDGE_VIEWS`] are ignored), as a 3D mouse key set to that view does ([`ButtonJob::View`]).
/// As with the cap, nothing happens on the start page, while a file picker is open or in a window
/// without focus. Returns whether a view was shown.
pub fn device_app_views(app: &mut SolveApp, ctx: &egui::Context, views: &[String]) -> bool {
    if app.home.open || app.file_picker_busy() || !ctx.input(|i| i.focused) {
        return false;
    }
    let mut shown = false;
    for view in views.iter().filter(|name| BRIDGE_VIEWS.contains(&name.as_str())) {
        show_view(app, view);
        shown = true;
    }
    shown
}

/// A standard view, as a 3D mouse key or a device app asks for it by name.
fn show_view(app: &mut SolveApp, view: &str) {
    app.animate_view(view);
}

/// The 3D mouse key a device app's `motion` and `button` are read and saved under (calibration,
/// button jobs): `bridge ` and the name it gave for its device, else for itself.
pub fn bridge_device(name: &str) -> String {
    format!("{BRIDGE_DEVICE_PREFIX}{name}")
}

/// What every [`bridge_device`] key starts with.
pub const BRIDGE_DEVICE_PREFIX: &str = "bridge ";

/// The 3D mouse key a device read over OpenAxis (Rotatrix's ball, through its desktop app) is read
/// and saved under: `openaxis ` and the name its server gave.
pub fn openaxis_device(name: &str) -> String {
    format!("{OPENAXIS_DEVICE_PREFIX}{name}")
}

/// What every [`openaxis_device`] key starts with.
pub const OPENAXIS_DEVICE_PREFIX: &str = "openaxis ";

/// Whether `device` is a 3D mouse that another program reads and hands on already calibrated (the
/// navigation bridge's, or one read over OpenAxis): there is nothing to calibrate here.
pub fn read_by_device_app(device: &str) -> bool {
    device.starts_with(BRIDGE_DEVICE_PREFIX) || device.starts_with(OPENAXIS_DEVICE_PREFIX)
}

/// One axis of a cap read by another program (a device app's `motion`), a share of the cap's full deflection (-1 to 1; a value
/// past that is the cap at the end of its travel, and one that isn't a finite number is none), in
/// the raw units a cap reports: 0 stays 0, and any other value lands past the dead zone by its share
/// of the travel there is beyond it, so [`DriverMapping::apply`] reads back the share sent. Shares
/// under about 0.0015 round to rest.
pub fn cap_units(share: f64) -> i16 {
    let share = bridge_step(share).clamp(-1.0, 1.0);
    if share == 0.0 {
        return 0;
    }
    // Within ±FULL_TRAVEL, so the cast is exact.
    (share.signum() * (DEAD_ZONE + share.abs() * (FULL_TRAVEL - DEAD_ZONE))).round() as i16
}

/// A device app's six `motion` shares (tx, ty, tz, rx, ry, rz) as a cap's reading, which
/// [`DriverMapping::apply`] reads back as those shares: each group's push (translation, rotation)
/// is placed past the round dead zone along its own direction ([`shares`]). A push along one axis
/// lands where [`cap_units`] puts it. A group whose push is under half a raw unit past the dead
/// zone (a length of about 0.0015) is rest.
pub fn share_axes(shares: [f64; 6]) -> Axes {
    let [x, y, z, rx, ry, rz] = shares.map(|share| bridge_step(share).clamp(-1.0, 1.0));
    Axes { translation: group_units([x, y, z]), rotation: group_units([rx, ry, rz]) }
}

/// One group of [`share_axes`]: the push `shares` (each within -1..1) in raw units.
fn group_units(shares: [f64; 3]) -> [i16; 3] {
    let length = shares.iter().map(|s| s * s).sum::<f64>().sqrt();
    let past = FULL_TRAVEL - DEAD_ZONE;
    if !(length * past >= 0.5) {
        return [0; 3];
    }
    // Within ±(FULL_TRAVEL + DEAD_ZONE) on each axis, so the cast is exact.
    shares.map(|share| (share * past + share / length * DEAD_ZONE).round() as i16)
}

/// One frame of a 3D mouse that another program reads and hands on as shares of full deflection
/// (the navigation bridge's `motion`, or any other client of a device's own program): the device,
/// keyed `device` (for the bridge, [`bridge_device`]), is the 3D mouse read this frame, and
/// `shares` (tx, ty, tz, rx, ry, rz, see [`cap_units`]) its reading, zeros at rest. Call it every
/// frame while that device is the one read, as the HID reader calls [`navigate_frame`]. It goes
/// through [`navigate_frame`] as a cap read without a driver profile does (3DxWare's object mode),
/// so calibration, axis assignment, invert, speed, the motion model, the Traced pivot and its rest,
/// horizon lock and the sketch rules all apply. `arrived` says whether a reading came since the
/// last frame (the calibration window needs it). Its keys go to [`buttons_hook`] with the same
/// `device`. Returns whether the view got motion.
pub fn cap_shares_frame(app: &mut SolveApp, ctx: &egui::Context, device: String, shares: [f64; 6], arrived: bool, seconds: f64) -> bool {
    app.space_mouse.device = Some(device);
    app.space_mouse.retained = !arrived;
    navigate_frame(app, ctx, DriverMapping::object_mode(), share_axes(shares), seconds)
}

/// The cap's `motion` as the chosen motion model moves the view. Object moves the model the way
/// the cap goes. Target camera moves the camera that way instead, so the model goes the other way
/// along every axis; the view still turns around the same point. The user's per-axis Invert is
/// already in `motion`, so it still reverses its axis in either model.
pub fn moved_as(motion: Motion, model: crate::prefs::SpaceMouseMotion) -> Motion {
    match model {
        crate::prefs::SpaceMouseMotion::Object => motion,
        crate::prefs::SpaceMouseMotion::TargetCamera => Motion { translation: motion.translation.map(|v| -v), rotation: motion.rotation.map(|v| -v) },
    }
}

/// A reading as shares of full deflection (-1 to 1 on each axis), with `dead_zone` raw units
/// around rest taken off. The dead zone is round, not square: it is taken off the length of the
/// push (translation) and of the turn (rotation), each as a whole, and what is past it keeps the
/// push's direction. Taken axis by axis, a push a little off one axis read as along that axis
/// until its smaller part alone passed the dead zone, then turned with a jolt: slow, curved and
/// combined motions came out as steps (#32226). A push along one axis reads as it always has,
/// `(value - dead_zone) / (FULL_TRAVEL - dead_zone)`. A full cap deflection takes roughly one
/// viewport per second to pan and about two radians per second to turn, independent of frame rate.
pub fn shares(axes: Axes, dead_zone: f64) -> [f64; 6] {
    let dead = if dead_zone.is_finite() { dead_zone.clamp(0.0, FULL_TRAVEL / 2.0) } else { DEAD_ZONE };
    let group = |values: [i16; 3]| -> [f64; 3] {
        let values = values.map(f64::from);
        let length = values.iter().map(|v| v * v).sum::<f64>().sqrt();
        if !(length > dead) {
            return [0.0; 3];
        }
        // The part of the push past the dead zone, along its own direction. One division, so a push
        // along one axis (whose length is its value) reads exactly as `(|v| - dead) / (full - dead)`.
        let span = length * (FULL_TRAVEL - dead);
        values.map(|v| (v * (length - dead) / span).clamp(-1.0, 1.0))
    };
    let ([x, y, z], [rx, ry, rz]) = (group(axes.translation), group(axes.rotation));
    [x, y, z, rx, ry, rz]
}

/// The dead zone, in raw units, of a reading of `device` that `calibration` has been through (none:
/// read as the device reports). A calibration measured the device's own dead zone and takes it off,
/// together with the user's, so nothing more is taken here: a second dead zone would swallow the
/// calibration's eased start and the first part of every push (#32226). A device app's motion is
/// placed past [`DEAD_ZONE`] ([`share_axes`]), so it keeps that one, calibrated or not.
pub fn reading_dead_zone(calibration: Option<Calibration>, device: Option<&str>) -> f64 {
    if calibration.is_some() && !device.is_some_and(read_by_device_app) { 0.0 } else { DEAD_ZONE }
}

/// The raw reading, either way of 0, that counts as rest for a device read as it reports.
pub const DEAD_ZONE: f64 = 20.0;
/// The raw reading of a full deflection ([`FULL_SCALE`]).
const FULL_TRAVEL: f64 = 350.0;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Services;
    use cad_geom::det::DetMath;
    use solidcraft_engine::Session;
    use solidcraft_engine::geom::prelude::*;
    use solidcraft_viewport::Camera;

    /// The camera math the page applies the motion with (`navigation::device`): `sketch` keeps
    /// the orientation, as editing a sketch does.
    fn navigate(cam: &mut Camera, motion: Motion, seconds: f64, height: f64, sketch: bool) {
        crate::navigation::device_camera(cam, motion, seconds, height, !sketch, false, false, None, None);
    }

    /// A window that has run a frame, with or without focus. A context that has never run one
    /// reads as unfocused, so the tests run one first, as the app always has.
    fn window(focused: bool) -> egui::Context {
        let ctx = crate::fonts::test_context();
        let mut output = ctx.run_ui(egui::RawInput { focused, ..Default::default() }, |_| {});
        output.textures_delta.clear();
        ctx
    }

    /// One frame: the 3D mouse hands its motion over, and the modelling viewport applies it.
    fn frame(app: &mut SolveApp, ctx: &egui::Context, mapping: DriverMapping, axes: Axes, seconds: f64) -> bool {
        let handed = navigate_frame(app, ctx, mapping, axes, seconds);
        let page = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        crate::navigation::device(app, page, crate::navigation::NavCaps::MODEL);
        handed
    }

    /// The calibration window is told whether a reading is a report the device still sends or a value a
    /// daemon keeps: a ball that slows to a lower speed and keeps sending it is rolling (fresh), while the
    /// same readings as a kept value end the step.
    #[test]
    fn the_calibration_window_is_told_whether_the_reading_is_fresh() {
        use solidcraft_space_mouse::{Kind, Stage, Wizard};
        for (retained, step_done) in [(false, false), (true, true)] {
            let mut app = app();
            app.space_mouse.device = Some("hid 046d:c62b".into());
            app.space_mouse.retained = retained;
            app.space_mouse.calibrating = Some(("hid 046d:c62b".into(), Wizard::new(Kind::Trackball)));
            let ctx = egui::Context::default();
            ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
            let mut feed = |axes: Axes, frames: usize| {
                for _ in 0..frames {
                    frame(&mut app, &ctx, DriverMapping::default(), axes, 0.02);
                }
            };
            feed(Axes::default(), 400);
            feed(Axes { translation: [40, 3, 0], rotation: [0; 3] }, 30);
            feed(Axes { translation: [10, 0, 0], rotation: [0; 3] }, 35);
            let stage = app.space_mouse.calibrating.as_ref().map(|(_, wizard)| wizard.stage());
            assert_eq!(stage == Some(Stage::Step(1)), step_done, "retained {retained}: {stage:?}");
        }
    }

    fn raw(axes: Axes) -> Motion {
        DriverMapping::default().apply(axes)
    }

    fn app() -> SolveApp {
        let mut app = SolveApp::new(Session::default(), Services::default());
        app.home.open = false;
        app
    }

    #[test]
    fn the_calibration_window_repaints_fast_only_while_the_reading_moves() {
        use std::time::Duration;
        assert_eq!(calibration_repaint_after(true, true), Duration::from_millis(33));
        assert_eq!(calibration_repaint_after(false, true), Duration::from_millis(100), "a still reading: 10 frames a second");
        assert_eq!(calibration_repaint_after(true, false), Duration::from_millis(250));
        assert_eq!(calibration_repaint_after(false, false), Duration::from_millis(250));
    }

    /// A measured device's keys are named as printed, short and held; any other button by number.
    #[test]
    fn buttons_are_named_as_printed_on_measured_devices() {
        assert_eq!(button_name("smed 256f:c633", 3, false), "T");
        assert_eq!(button_name("smed 256f:c633", 176, false), "Space");
        // Names that are not printed come from the text catalog, which a unit test does not load:
        // compare with the same lookup (the Preferences test checks the English text).
        assert_eq!(button_name("smed 256f:c633", 3, true), tr!("ui.3d_mouse_key_held", key = "T"));
        assert_eq!(button_name("hid 046d:c62b", 23, false), "Esc");
        // The keys that carry a symbol are named in the user's language.
        assert_eq!(button_name("smed 256f:c633", 9, false), tr!("ui.3d_mouse_view_roll").to_string());
        assert_eq!(button_name("hid 046d:c62b", 27, false), tr!("ui.3d_mouse_key_lock").to_string());
        assert_eq!(button_name("smed 256f:c633", 4, false), tr!("ui.3d_mouse_button", number = "4"));
        assert_eq!(button_name("spacenavd", 3, false), tr!("ui.3d_mouse_button", number = "3"));
        assert_eq!(button_name("spacenavd", 3, true), tr!("ui.3d_mouse_button_long", number = "3"));
    }

    #[test]
    fn a_measured_device_starts_with_its_printed_keys() {
        let jobs = default_button_jobs("hid 046d:c62b");
        assert_eq!(jobs.get(&1), Some(&ButtonJob::Settings));
        assert_eq!(jobs.get(&3), Some(&ButtonJob::View("top".into())));
        assert_eq!(jobs.get(&25), Some(&ButtonJob::Key(ButtonKey::Shift)));
        // Roll and the rotation lock have nothing to do here yet; the numbered keys start empty.
        assert_eq!((jobs.get(&9), jobs.get(&27), jobs.get(&13)), (None, None, None));
        // Unmeasured, spacenavd (its own numbers) and nonsense keys start empty.
        for device in ["hid 256f:c63a", "spacenavd", "web 046d", "hid zz:c62b", ""] {
            assert!(default_button_jobs(device).is_empty(), "{device}");
        }
    }

    /// One frame of the window: the hook sees the frame's input, then egui runs it, as the app does.
    fn press(app: &mut SolveApp, ctx: &egui::Context, buttons: u32, events: Vec<egui::Event>) -> egui::RawInput {
        let mut raw = egui::RawInput { focused: true, events, ..Default::default() };
        let device = app.space_mouse.device.clone();
        // As the reader reports them: a button newly down since its own last look is a tap, and a reader
        // that has just connected to this device starts from nothing down.
        let before = if app.space_mouse.buttons_device == device { app.space_mouse.buttons } else { ButtonSet::EMPTY };
        let buttons = ButtonSet::from_mask(buttons);
        buttons_hook(app, ctx, Buttons { device, down: buttons, taps: buttons.minus(before), ..Default::default() }, &mut raw);
        ctx.run_ui(raw.clone(), |_| {}).textures_delta.clear();
        raw
    }

    fn escapes(raw: &egui::RawInput) -> usize {
        raw.events.iter().filter(|e| matches!(e, egui::Event::Key { key: egui::Key::Escape, pressed: true, .. })).count()
    }

    /// One frame with the reader's own snapshot (`taps` included).
    fn press_seen(app: &mut SolveApp, ctx: &egui::Context, seen: Buttons) -> egui::RawInput {
        let mut raw = egui::RawInput { focused: true, ..Default::default() };
        buttons_hook(app, ctx, seen, &mut raw);
        ctx.run_ui(raw.clone(), |_| {}).textures_delta.clear();
        raw
    }

    const ESC: u32 = 1 << 22;
    const SHIFT: u32 = 1 << 24;

    #[test]
    fn a_button_does_its_job_once_per_press_and_holds_its_modifier() {
        let mut app = app();
        app.space_mouse.device = Some("hid 046d:c62b".into());
        let ctx = window(true);
        let shifted = || ctx.input(|i| i.modifiers.shift);
        // Esc (button 23) presses Escape once, not again while it's held.
        assert_eq!(escapes(&press(&mut app, &ctx, ESC, vec![])), 1);
        assert_eq!(escapes(&press(&mut app, &ctx, ESC, vec![])), 0);
        // Shift (button 25) holds Shift for as long as it's down.
        press(&mut app, &ctx, SHIFT, vec![]);
        assert!(shifted());
        press(&mut app, &ctx, SHIFT, vec![]);
        assert!(shifted());
        press(&mut app, &ctx, 0, vec![]);
        assert!(!shifted());
        // Menu (button 1) opens Preferences; there, buttons only light up their rows.
        press(&mut app, &ctx, 1, vec![]);
        assert!(app.prefs_window.shell.open);
        press(&mut app, &ctx, 0, vec![]);
        assert_eq!(escapes(&press(&mut app, &ctx, ESC, vec![])), 0);
        assert!(app.space_mouse.seen.contains(23));
        // A job the user set replaces the defaults.
        app.prefs_window.shell.open = false;
        press(&mut app, &ctx, 0, vec![]);
        app.preferences.space_mouse_buttons.insert("hid 046d:c62b".into(), [(23, ButtonJob::Key(ButtonKey::Alt))].into());
        let raw = press(&mut app, &ctx, ESC, vec![]);
        assert_eq!((escapes(&raw), ctx.input(|i| i.modifiers.alt)), (0, true));
    }

    #[test]
    fn a_button_set_to_perspective_view_switches_it_once_per_press() {
        let device = "hid 046d:c62b";
        let mut app = app();
        app.space_mouse.device = Some(device.into());
        app.preferences.space_mouse_buttons.insert(device.into(), [(2, ButtonJob::Command("view.perspective".into()))].into());
        let ctx = window(true);
        let before = app.ui.perspective;
        press(&mut app, &ctx, 0b10, vec![]);
        assert_eq!(app.ui.perspective, !before);
        // Held, it doesn't switch again; the next press switches back.
        press(&mut app, &ctx, 0b10, vec![]);
        assert_eq!(app.ui.perspective, !before);
        press(&mut app, &ctx, 0, vec![]);
        press(&mut app, &ctx, 0b10, vec![]);
        assert_eq!(app.ui.perspective, before);
        assert!(app.session.undo.is_empty(), "a view setting, not an edit");
    }

    /// #17912: a button set to Show/Hide (`browser.visibility`, as the Buttons list offers it) hides
    /// and shows the selected body, as V does, where it used to say "`visible` must be true or
    /// false".
    #[test]
    fn a_button_set_to_show_hide_toggles_the_selected_body() {
        use solidcraft_engine::Sel;
        let device = "hid 046d:c62b";
        let mut app = app();
        app.space_mouse.device = Some(device.into());
        app.preferences.space_mouse_buttons.insert(device.into(), [(2, ButtonJob::Command("browser.visibility".into()))].into());
        app.run("solid.box", serde_json::json!({"length": 10, "width": 10, "height": 10, "body_name": "Ball"})).unwrap();
        app.run("select.set", serde_json::json!({"items": [Sel::Body { name: "Ball".into() }]})).unwrap();
        let ctx = window(true);
        assert!(app.session.body_visible("Ball"));
        press(&mut app, &ctx, 0b10, vec![]);
        assert!(!app.status.as_ref().is_some_and(|s| s.2), "no error: {:?}", app.status);
        assert!(!app.session.body_visible("Ball"), "the press hides the selected body");
        press(&mut app, &ctx, 0, vec![]);
        press(&mut app, &ctx, 0b10, vec![]);
        assert!(app.session.body_visible("Ball"), "the next press shows it again");
    }

    /// The keyboard and a button hold the same modifier: it stays down until both let go, whichever
    /// lets go first, for each of Shift, Ctrl and Alt.
    #[test]
    fn mapped_buttons_do_nothing_behind_an_issue_report_draft() {
        let device = "hid 046d:c62b";
        let mut app = app();
        app.space_mouse.device = Some(device.into());
        app.preferences.space_mouse_buttons.insert(
            device.into(),
            [
                (1, ButtonJob::Settings),
                (2, ButtonJob::Key(ButtonKey::Esc)),
                (3, ButtonJob::Key(ButtonKey::Shift)),
                (4, ButtonJob::View("top".into())),
                (5, ButtonJob::Command("edit.undo".into())),
            ]
            .into(),
        );
        let ctx = window(true);
        // A document change that Undo would take back.
        app.run("document.metadata.set", serde_json::json!({"values": {"author": "Jane"}})).unwrap();
        app.issue_report.draft = Some(crate::issue_report::draft_for(&app, None, None));
        let (cam, undo, dialog) = (app.cam, app.session.undo.len(), app.dialog.is_some());
        assert!(undo > 0 && app.session.doc.metadata.author() == Some("Jane"));
        let raw = press(&mut app, &ctx, 0b11111, vec![]);
        assert_eq!(app.session.doc.metadata.author(), Some("Jane"), "the mapped Undo did not run");
        assert_eq!(escapes(&raw), 0, "no Esc");
        assert!(!app.prefs_window.shell.open, "no Preferences");
        assert!(!ctx.input(|i| i.modifiers.shift), "no held Shift");
        assert_eq!((app.cam, app.session.undo.len(), app.dialog.is_some()), (cam, undo, dialog));
        // Once the draft is closed the same buttons work again (a fresh press).
        app.issue_report.draft = None;
        press(&mut app, &ctx, 0, vec![]);
        press(&mut app, &ctx, 0b11111, vec![]);
        assert!(app.prefs_window.shell.open);
        assert_eq!(app.session.doc.metadata.author(), None, "and the mapped Undo runs");
    }

    #[test]
    fn an_esc_button_pressed_while_a_shift_button_is_held_goes_out_shifted() {
        let device = "hid 046d:c62b";
        let mut app = app();
        app.space_mouse.device = Some(device.into());
        app.preferences
            .space_mouse_buttons
            .insert(device.into(), [(1, ButtonJob::Key(ButtonKey::Shift)), (2, ButtonJob::Key(ButtonKey::Esc))].into());
        let ctx = window(true);
        press(&mut app, &ctx, 0b01, vec![]);
        let raw = press(&mut app, &ctx, 0b11, vec![]);
        let shifted =
            raw.events.iter().any(|e| matches!(e, egui::Event::Key { key: egui::Key::Escape, pressed: true, modifiers, .. } if modifiers.shift));
        assert!(shifted, "{:?}", raw.events);
    }

    #[test]
    fn a_tap_between_two_frames_runs_its_job_once() {
        let mut app = app();
        app.space_mouse.device = Some("hid 046d:c62b".into());
        let ctx = window(true);
        // Down and up before the hook looked: nothing is held, the press is in `taps`.
        let tap = Buttons {
            device: Some("hid 046d:c62b".into()),
            down: ButtonSet::from_mask(0),
            taps: ButtonSet::from_mask(ESC),
            pending: false,
            generation: 0,
            ..Default::default()
        };
        assert_eq!(escapes(&press_seen(&mut app, &ctx, tap)), 1);
        assert_eq!(app.space_mouse.buttons, ButtonSet::EMPTY);
        let nothing = Buttons {
            device: Some("hid 046d:c62b".into()),
            down: ButtonSet::from_mask(0),
            taps: ButtonSet::from_mask(0),
            pending: false,
            generation: 0,
            ..Default::default()
        };
        assert_eq!(escapes(&press_seen(&mut app, &ctx, nothing)), 0, "and not again");
    }

    fn key_presses(raw: &egui::RawInput, key: egui::Key) -> usize {
        raw.events.iter().filter(|e| matches!(e, egui::Event::Key { key: k, pressed: true, .. } if *k == key)).count()
    }

    /// The Enterprise read through smed starts with SolidCraft's commands on its keys 1–12, each a
    /// command the app has, by the key printed on it; no other device or reader gets them.
    #[test]
    fn an_enterprise_through_smed_starts_with_commands_on_keys_1_to_12() {
        let jobs = default_button_jobs("smed 256f:c633");
        let printed = |key: &str| jobs.get(&smed_key(key)).cloned();
        let command = |id: &str| Some(ButtonJob::Command(id.into()));
        assert_eq!(printed("1"), command("sketch.create"));
        assert_eq!(printed("2"), command("sketch.line"));
        assert_eq!(printed("6"), command("sketch.finish"));
        assert_eq!(printed("7"), command("solid.extrude"));
        assert_eq!(printed("10"), command("solid.hole"));
        assert_eq!(printed("11"), command("edit.undo"));
        assert_eq!(printed("12"), command("edit.redo"));
        for &(number, id) in ENTERPRISE_COMMANDS {
            assert!(solidcraft_engine_app::find_command(id).is_some(), "{id} is a command");
            assert!(button_name("smed 256f:c633", number, false).parse::<u8>().is_ok_and(|key| (1..=12).contains(&key)), "{number}");
        }
        for device in ["hid 256f:c633", "web 256f:c633", "hid 046d:c62b", "smed 046d:c62b", "spacenavd"] {
            assert!(!default_button_jobs(device).values().any(|job| matches!(job, ButtonJob::Command(_))), "{device} starts with no commands");
        }
    }

    /// A measured device lists all its keys before any is pressed; an unknown one and an
    /// Enterprise read without smed list none.
    #[test]
    fn known_buttons_are_the_measured_keys_of_a_measured_device() {
        let enterprise = known_buttons("smed 256f:c633");
        for number in [9, 27, 103, 104, 105] {
            assert!(enterprise.contains(&number), "{number}: no job, still listed");
        }
        assert!(known_buttons("hid 046d:c62b").contains(&13), "the Pro's key 1");
        for device in ["hid 256f:c633", "hid 1234:5678", "spacenavd"] {
            assert!(known_buttons(device).is_empty(), "{device}");
        }
    }

    /// The button number of the Enterprise key printed `key`.
    fn smed_key(key: &str) -> u8 {
        (1..=u8::MAX).find(|&number| button_name("smed 256f:c633", number, false) == key).unwrap_or_else(|| panic!("no key {key}"))
    }

    /// A command job runs only when its command can start now; the other jobs always do.
    #[test]
    fn a_job_runs_now_unless_its_command_cannot_start() {
        let app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        assert!(!job_runs_now(&app, &ButtonJob::Command("sketch.line".into())), "no sketch is open");
        assert!(job_runs_now(&app, &ButtonJob::Command("edit.undo".into())), "the engine lets Undo start");
        assert!(!job_runs_now(&app, &ButtonJob::Command("no.such.command".into())));
        for job in [ButtonJob::Settings, ButtonJob::View("top".into()), ButtonJob::Key(ButtonKey::Esc)] {
            assert!(job_runs_now(&app, &job), "{job:?}");
        }
    }

    /// Of the commands a device app names, the ones that would not start now: the sketch tools
    /// without a sketch, an id SolidCraft does not know and a planned command; not one that can
    /// start, also when no ribbon shows it.
    #[test]
    fn the_commands_not_running_now_are_the_named_ones_a_key_would_not_run() {
        let app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        let specs = solidcraft_engine::command_specs();
        let off_ribbon = |command: &&solidcraft_engine::CommandSpec| command.tab.is_empty() && crate::workspace::destination(command).is_none();
        let hidden_runs = specs.iter().find(|c| off_ribbon(c) && c.planned.is_none() && toolbar_starts(&app, c)).map(|c| c.id);
        let planned = specs.iter().find(|c| c.planned.is_some()).map(|c| c.id);
        let mut watched: Vec<String> = ["sketch.line", "edit.undo", "no.such.command", "sketch.line"].map(String::from).to_vec();
        watched.extend(hidden_runs.into_iter().chain(planned).map(String::from));
        let off = commands_not_running_now(&app, &watched);
        let mut want = vec!["sketch.line", "no.such.command", "sketch.line"];
        want.extend(planned);
        assert_eq!(off, want, "in the order named, each as often as named");
        for id in off.iter().filter(|id| solidcraft_engine::find_command(id).is_some_and(|c| c.planned.is_none())) {
            assert!(!job_runs_now(&app, &ButtonJob::Command((*id).into())), "{id}: a key would not run it either");
        }
        assert!(commands_not_running_now(&app, &[]).is_empty());
    }

    /// A planned drawing tool whose button opens its options runs in Drawing, so its key is not grey
    /// there; in Design it is.
    #[test]
    fn a_planned_command_runs_where_its_button_opens_something() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let planned: Vec<String> = ["drawing.view.base.planned", "drawing.update.planned"].map(String::from).into();
        let job = ButtonJob::Command(planned[0].clone());
        assert_eq!(commands_not_running_now(&h.app, &planned), ["drawing.view.base.planned", "drawing.update.planned"]);
        assert!(!job_runs_now(&h.app, &job), "a mapped key does nothing either");
        assert!(!run_command(&mut h.app, &window(true), &planned[0]));
        h.app.run("solid.box", serde_json::json!({"length":40,"width":20,"height":10})).unwrap();
        crate::drawing_workspace::enter(&mut h.app, true).unwrap();
        h.app.run("drawing.create", serde_json::json!({})).unwrap();
        assert!(commands_not_running_now(&h.app, &planned).is_empty());
        assert!(run_command(&mut h.app, &window(true), &planned[0]));
        assert!(crate::drawing_workspace::placing_view(&h.app), "its options opened");
        assert!(crate::drawing_workspace::close_panel(&mut h.app) && !crate::drawing_workspace::placing_view(&h.app));
        assert!(job_runs_now(&h.app, &job));
        run_button_job(&mut h.app, &job, egui::Modifiers::NONE, &mut egui::RawInput::default());
        assert!(crate::drawing_workspace::placing_view(&h.app), "a mapped key opens them too");
    }

    /// Running a variant of a sketch tool by its id leaves the one the family's main button starts, as a
    /// toolbar button of its own does.
    #[test]
    fn a_variant_run_by_id_leaves_the_familys_main_button_alone() {
        let ctx = window(true);
        let mut app = app();
        app.run("sketch.create", serde_json::json!({"plane": "XY"})).unwrap();
        app.preferences.sketch_variants.remember("sketch.rectangle.three_point");
        assert!(run_command(&mut app, &ctx, "sketch.rectangle.center"));
        assert_eq!(app.tool.as_ref().map(|tool| tool.cmd), Some("sketch.rectangle.center"));
        assert_eq!(app.preferences.sketch_variants.resolve("sketch.rectangle.two_point"), "sketch.rectangle.three_point");
    }

    /// Of two commands run in one frame, the second does nothing when the first opened a menu, though
    /// the menu is not drawn yet.
    #[test]
    fn a_menu_opened_by_a_command_run_by_id_stops_the_next_one() {
        let ctx = window(true);
        let mut app = app();
        app.run("sketch.create", serde_json::json!({"plane": "XY"})).unwrap();
        assert!(run_command(&mut app, &ctx, "document.units"));
        assert!(app.viewport.context_menu.is_some());
        assert!(!run_command(&mut app, &ctx, "sketch.line") && app.tool.is_none());
        app.viewport.context_menu = None;
        assert!(run_command(&mut app, &ctx, "sketch.line"));
    }

    /// A device app's `run` does what a click on the command's button does: it starts the command, and
    /// ends it when it is the one running, unless clicks don't. A grey button's command, an unknown id
    /// and a place where a 3D mouse key does nothing run nothing.
    #[test]
    fn a_command_run_by_id_does_what_its_button_does() {
        let ctx = window(true);
        let mut app = app();
        assert!(!run_command(&mut app, &ctx, "sketch.line"), "no sketch is open");
        assert!(!run_command(&mut app, &ctx, "no.such.command"));
        app.run("sketch.create", serde_json::json!({"plane": "XY"})).unwrap();
        for blocked in [
            (|app, on| app.prefs_window.shell.open = on) as fn(&mut SolveApp, bool),
            |app, on| app.home.open = on,
            |app, on| app.issue_report.draft = on.then(|| crate::issue_report::draft_for(app, None, None)),
        ] {
            blocked(&mut app, true);
            assert!(!run_command(&mut app, &ctx, "sketch.line") && app.tool.is_none());
            blocked(&mut app, false);
        }
        assert!(!run_command(&mut app, &window(false), "sketch.line") && app.tool.is_none(), "in the background");
        assert!(run_command(&mut app, &ctx, "sketch.line"));
        assert_eq!(app.tool.as_ref().map(|tool| tool.cmd), Some("sketch.line"));
        assert!(run_command(&mut app, &ctx, "sketch.line") && app.tool.is_none(), "the second press ends it");
        app.preferences.ribbon_click_ends_tool = false;
        assert!(run_command(&mut app, &ctx, "sketch.line") && run_command(&mut app, &ctx, "sketch.line"));
        assert!(app.tool.is_some(), "clicks start it again, so a press does");
    }

    /// While a text field or a modal card has the keyboard, a device app's `run` does nothing.
    #[test]
    fn a_command_run_by_id_waits_for_no_text_field_or_modal_card() {
        let ctx = window(true);
        let mut app = app();
        app.run("sketch.create", serde_json::json!({"plane": "XY"})).unwrap();
        let mut text = String::new();
        for _ in 0..2 {
            ctx.run_ui(egui::RawInput { focused: true, ..Default::default() }, |ui| ui.text_edit_singleline(&mut text).request_focus())
                .textures_delta
                .clear();
        }
        assert!(ctx.egui_wants_keyboard_input());
        assert!(!run_command(&mut app, &ctx, "sketch.line") && app.tool.is_none(), "a text field");
        let ctx = window(true);
        for _ in 0..2 {
            ctx.run_ui(egui::RawInput { focused: true, ..Default::default() }, |ui| {
                egui::Modal::new(egui::Id::unique("card")).show(ui.ctx(), |ui| ui.label("Save changes?"));
            })
            .textures_delta
            .clear();
        }
        assert!(!run_command(&mut app, &ctx, "sketch.line") && app.tool.is_none(), "a modal card");
        assert!(run_command(&mut app, &window(true), "sketch.line"));
    }

    /// An Enterprise through smed: T, R and F held give the opposite views, its keys past 32 and the
    /// four keyboard keys do their jobs, and a long press does the button's long job instead of its
    /// short one; a button without a long job does its short job when held.
    #[test]
    fn an_enterprise_through_smed_runs_its_keyboard_keys_and_long_jobs() {
        let device = "smed 256f:c633";
        // Every measured job, short and long, as the device's keys are printed.
        let view = |name: &str| ButtonJob::View(name.into());
        let key = ButtonJob::Key;
        let short: std::collections::BTreeMap<u8, ButtonJob> = [
            (1, ButtonJob::Settings),
            (2, view("fit")),
            (3, view("top")),
            (5, view("right")),
            (6, view("front")),
            (11, view("iso")),
            (23, key(ButtonKey::Esc)),
            (24, key(ButtonKey::Alt)),
            (25, key(ButtonKey::Shift)),
            (26, key(ButtonKey::Ctrl)),
            (36, key(ButtonKey::Enter)),
            (37, key(ButtonKey::Delete)),
            (175, key(ButtonKey::Tab)),
            (176, key(ButtonKey::Space)),
        ]
        .into();
        let mut short = short;
        short.extend(ENTERPRISE_COMMANDS.iter().map(|&(number, id)| (number, ButtonJob::Command(id.into()))));
        assert_eq!(default_button_jobs(device), short);
        // Read without smed, the Enterprise keeps its old default: no jobs, short or long.
        for direct in ["hid 256f:c633", "web 256f:c633"] {
            assert!(default_button_jobs(direct).is_empty() && default_long_button_jobs(direct).is_empty(), "{direct}");
        }
        // Each view job is one the camera knows (the ISO key turns the view isometric).
        assert_eq!(solidcraft_viewport::StandardView::parse("iso"), Some(solidcraft_viewport::StandardView::Iso));
        let long = default_long_button_jobs(device);
        assert_eq!(long, [(3, view("bottom")), (5, view("left")), (6, view("back"))].into());
        assert!(default_long_button_jobs("hid 046d:c62b").is_empty(), "a device without long presses has no long jobs");
        let mut app = app();
        app.space_mouse.device = Some(device.into());
        let ctx = window(true);
        let set = |ids: &[u8]| {
            let mut set = ButtonSet::EMPTY;
            for &id in ids {
                set.insert(id);
            }
            set
        };
        let tap = |short: &[u8], long: &[u8]| Buttons { device: Some(device.into()), taps: set(short), long_taps: set(long), ..Default::default() };
        for (id, key) in [(36, egui::Key::Enter), (37, egui::Key::Delete), (175, egui::Key::Tab), (176, egui::Key::Space)] {
            let raw = press_seen(&mut app, &ctx, tap(&[id], &[]));
            assert_eq!((key_presses(&raw, key), escapes(&raw)), (1, 0), "button {id}");
        }
        // Esc (23) has no long job: held, it still presses Escape.
        assert_eq!(escapes(&press_seen(&mut app, &ctx, tap(&[], &[23]))), 1);
        // Given one, held it does that instead, and a short press keeps its own job.
        app.preferences.space_mouse_long_buttons.insert(device.into(), [(23, ButtonJob::Key(ButtonKey::Tab))].into());
        let raw = press_seen(&mut app, &ctx, tap(&[], &[23]));
        assert_eq!((key_presses(&raw, egui::Key::Tab), escapes(&raw)), (1, 0), "held");
        let raw = press_seen(&mut app, &ctx, tap(&[23], &[]));
        assert_eq!((key_presses(&raw, egui::Key::Tab), escapes(&raw)), (0, 1), "short");
        // Every key seen, short and long, is remembered for Preferences' rows.
        assert!(app.space_mouse.seen.contains(176) && app.space_mouse.seen.contains(23));
        assert!(app.space_mouse.seen_long.contains(23) && !app.space_mouse.seen_long.contains(176));
        // Cleared mappings give the old behaviour: no job, short or long.
        app.preferences.space_mouse_buttons.insert(device.into(), Default::default());
        app.preferences.space_mouse_long_buttons.insert(device.into(), Default::default());
        let raw = press_seen(&mut app, &ctx, tap(&[23, 3], &[23, 3]));
        assert!(raw.events.is_empty(), "a cleared mapping does nothing: {:?}", raw.events);
        // The lock the reader reports is what Preferences shows.
        for lock in [Some(true), Some(false), None] {
            press_seen(&mut app, &ctx, Buttons { device: Some(device.into()), lock, ..Default::default() });
            assert_eq!(app.space_mouse.lock, lock);
        }
    }

    /// Settings carry over from `hid V:P` to `smed V:P` once, each only where smed has none of its
    /// own, and never to anything else; short and long presses stay apart.
    #[test]
    fn a_device_read_through_smed_adopts_its_direct_settings_where_it_has_none() {
        let (direct, smed) = ("hid 256f:c633", "smed 256f:c633");
        let mut prefs = crate::prefs::Prefs::default();
        assert!(!adopt_direct_settings(&mut prefs, smed), "nothing saved, nothing to carry over");
        let calibration = solidcraft_space_mouse::Calibration {
            dead_zone_share: 0.07,
            kind: solidcraft_space_mouse::Kind::ReturnToCenter,
            axes: std::array::from_fn(|source| solidcraft_space_mouse::AxisCalibration {
                source,
                reversed: false,
                rest: 3,
                dead_zone: 9,
                full: [340; 2],
            }),
        };
        prefs.space_mouse_calibrations.insert(direct.into(), calibration);
        prefs.space_mouse_buttons.insert(direct.into(), [(3, ButtonJob::View("front".into()))].into());
        prefs.space_mouse_offered.insert(direct.into());
        // Its own button jobs are kept; the calibration and the mark it lacks carry over.
        prefs.space_mouse_buttons.insert(smed.into(), [(3, ButtonJob::View("back".into()))].into());
        assert!(adopt_direct_settings(&mut prefs, smed));
        assert_eq!(prefs.space_mouse_calibrations.get(smed), Some(&calibration));
        assert_eq!(prefs.space_mouse_buttons.get(smed).and_then(|jobs| jobs.get(&3)), Some(&ButtonJob::View("back".into())));
        assert!(prefs.space_mouse_offered.contains(smed));
        assert!(prefs.space_mouse_adopted.contains(smed));
        // Once: a reset of its buttons and a forgotten calibration stay so at the next connect.
        prefs.space_mouse_buttons.remove(smed);
        prefs.space_mouse_calibrations.remove(smed);
        assert!(!adopt_direct_settings(&mut prefs, smed), "once");
        assert!(!prefs.space_mouse_buttons.contains_key(smed) && !prefs.space_mouse_calibrations.contains_key(smed));
        // Its own button jobs and calibration already there, nothing to carry over: settled all the
        // same, so a later reset is not undone by the direct read's jobs.
        let (direct_own, smed_own) = ("hid 256f:c632", "smed 256f:c632");
        prefs.space_mouse_buttons.insert(direct_own.into(), [(3, ButtonJob::View("front".into()))].into());
        prefs.space_mouse_buttons.insert(smed_own.into(), [(3, ButtonJob::View("back".into()))].into());
        prefs.space_mouse_calibrations.insert(direct_own.into(), calibration);
        prefs.space_mouse_calibrations.insert(smed_own.into(), calibration);
        assert!(!adopt_direct_settings(&mut prefs, smed_own), "nothing it lacks");
        assert!(prefs.space_mouse_adopted.contains(smed_own), "settled");
        prefs.space_mouse_buttons.remove(smed_own);
        assert!(!adopt_direct_settings(&mut prefs, smed_own));
        assert!(!prefs.space_mouse_buttons.contains_key(smed_own), "the reset stays");
        // Either of its own is enough, its calibration alone or its button jobs alone.
        let calibrated = "smed 256f:c630";
        prefs.space_mouse_calibrations.insert(calibrated.into(), calibration);
        let mapped = "smed 256f:c62f";
        prefs.space_mouse_buttons.insert(mapped.into(), [(1, ButtonJob::Settings)].into());
        for device in [calibrated, mapped] {
            assert!(!adopt_direct_settings(&mut prefs, device));
            assert!(prefs.space_mouse_adopted.contains(device), "{device} settled");
        }
        // Saved for neither: not settled, so what is set for it read directly later still carries over.
        let (direct_new, smed_new) = ("hid 256f:c631", "smed 256f:c631");
        assert!(!adopt_direct_settings(&mut prefs, smed_new));
        assert!(!prefs.space_mouse_adopted.contains(smed_new));
        prefs.space_mouse_buttons.insert(direct_new.into(), [(1, ButtonJob::Settings)].into());
        assert!(adopt_direct_settings(&mut prefs, smed_new));
        assert_eq!(prefs.space_mouse_buttons.get(smed_new), prefs.space_mouse_buttons.get(direct_new));
        // A device read any other way adopts nothing.
        for other in [direct, "web 256f:c633", "spacenavd", "hid 046d:c62b", "smed"] {
            let before = prefs.clone();
            assert!(!adopt_direct_settings(&mut prefs, other), "{other}");
            assert_eq!(serde_json::to_value(&prefs).unwrap(), serde_json::to_value(&before).unwrap(), "{other}");
        }
        // Its own calibration is kept too; only what it lacks carries over.
        let (direct_pro, smed_pro) = ("hid 046d:c62b", "smed 046d:c62b");
        let own = solidcraft_space_mouse::Calibration { dead_zone_share: 0.2, ..calibration };
        prefs.space_mouse_calibrations.insert(direct_pro.into(), calibration);
        prefs.space_mouse_buttons.insert(direct_pro.into(), [(1, ButtonJob::Settings)].into());
        prefs.space_mouse_calibrations.insert(smed_pro.into(), own);
        assert!(adopt_direct_settings(&mut prefs, smed_pro));
        assert_eq!(prefs.space_mouse_calibrations.get(smed_pro), Some(&own));
        assert_eq!(prefs.space_mouse_buttons.get(smed_pro), prefs.space_mouse_buttons.get(direct_pro));
        // Through smed the short jobs come from the direct read, the long ones from the measurement.
        let mut app = app();
        app.preferences.space_mouse_buttons.insert(direct.into(), [(23, ButtonJob::Key(ButtonKey::Tab))].into());
        adopt_direct_settings(&mut app.preferences, smed);
        assert_eq!(button_jobs(&app, smed).get(&23), Some(&ButtonJob::Key(ButtonKey::Tab)));
        assert_eq!(button_long_jobs(&app, smed).get(&3), Some(&ButtonJob::View("bottom".into())));
    }

    #[test]
    fn a_press_on_a_new_device_runs_that_devices_mapping_whatever_the_frame_before_had() {
        let (a, b) = ("hid 046d:c62b", "hid 256f:c63a");
        let device = |name: Option<&str>, down: u32| Buttons { device: name.map(Into::into), down: ButtonSet::from_mask(down), ..Default::default() };
        let setup = || {
            let mut app = app();
            app.preferences.space_mouse_buttons.insert(a.into(), [(1, ButtonJob::Key(ButtonKey::Shift))].into());
            app.preferences.space_mouse_buttons.insert(b.into(), [(1, ButtonJob::Key(ButtonKey::Esc))].into());
            (app, window(true))
        };
        // A -> B with button 1 still down from before: A's Shift lets go, and the held button is not a
        // press on B. A fresh press on B (it arrives as a tap) runs B's Esc once.
        let (mut app, ctx) = setup();
        app.space_mouse.device = Some(a.into());
        press_seen(&mut app, &ctx, device(Some(a), 1));
        assert!(app.space_mouse.held.shift);
        assert_eq!(escapes(&press_seen(&mut app, &ctx, device(Some(b), 1))), 0, "held through the switch is not a press");
        assert!(!app.space_mouse.held.shift, "A's hold does not carry over");
        assert_eq!(escapes(&press_seen(&mut app, &ctx, device(Some(b), 1))), 0, "and holding is not pressing");
        press_seen(&mut app, &ctx, device(Some(b), 0));
        let tap = Buttons {
            device: Some(b.into()),
            down: ButtonSet::from_mask(1),
            taps: ButtonSet::from_mask(1),
            pending: false,
            generation: 0,
            ..Default::default()
        };
        assert_eq!(escapes(&press_seen(&mut app, &ctx, tap.clone())), 1, "a press on B runs B's job");
        // None -> B: the first press is not swallowed by there having been no device (it is a tap).
        let (mut app, ctx) = setup();
        app.space_mouse.device = None;
        press_seen(&mut app, &ctx, device(None, 0));
        assert_eq!(escapes(&press_seen(&mut app, &ctx, tap)), 1);
        // The device appears (reader connected, no state yet), a frame is drawn, and only then the first
        // report shows button 1 still down: held, not pressed.
        let (mut app, ctx) = setup();
        app.space_mouse.device = None;
        press_seen(&mut app, &ctx, device(None, 0));
        let waiting = Buttons {
            device: Some(b.into()),
            down: ButtonSet::from_mask(0),
            taps: ButtonSet::from_mask(0),
            pending: true,
            generation: 0,
            ..Default::default()
        };
        assert_eq!(escapes(&press_seen(&mut app, &ctx, waiting)), 0);
        assert_eq!(escapes(&press_seen(&mut app, &ctx, device(Some(b), 1))), 0, "the first state is a baseline");
        press_seen(&mut app, &ctx, device(Some(b), 0));
        assert_eq!(
            escapes(&press_seen(
                &mut app,
                &ctx,
                Buttons {
                    device: Some(b.into()),
                    down: ButtonSet::from_mask(1),
                    taps: ButtonSet::from_mask(1),
                    pending: false,
                    generation: 0,
                    ..Default::default()
                }
            )),
            1
        );
        // And a button already down when the first device appears is not a press.
        let (mut app, ctx) = setup();
        press_seen(&mut app, &ctx, device(None, 0));
        assert_eq!(escapes(&press_seen(&mut app, &ctx, device(Some(b), 1))), 0);
    }

    #[test]
    fn a_modifier_the_keyboard_and_a_button_share_stays_down_until_both_let_go() {
        for key in [ButtonKey::Shift, ButtonKey::Ctrl, ButtonKey::Alt] {
            let down = |ctx: &egui::Context| {
                let m = ctx.input(|i| i.modifiers);
                match key {
                    ButtonKey::Shift => m.shift,
                    ButtonKey::Ctrl => m.ctrl,
                    _ => m.alt,
                }
            };
            let keyboard = |on: bool| {
                let mut m = egui::Modifiers::NONE;
                match key {
                    ButtonKey::Shift => m.shift = on,
                    ButtonKey::Ctrl => m.ctrl = on,
                    _ => m.alt = on,
                }
                vec![egui::Event::ModifiersChanged(m)]
            };
            for button_first in [true, false] {
                let mut app = app();
                app.space_mouse.device = Some("hid 046d:c62b".into());
                app.preferences.space_mouse_buttons.insert("hid 046d:c62b".into(), [(1, ButtonJob::Key(key))].into());
                let ctx = window(true);
                press(&mut app, &ctx, 0, keyboard(true));
                press(&mut app, &ctx, 1, vec![]);
                assert!(down(&ctx), "{key:?} both");
                if button_first {
                    press(&mut app, &ctx, 0, vec![]);
                    assert!(down(&ctx), "{key:?} the keyboard still holds it");
                    press(&mut app, &ctx, 0, keyboard(false));
                } else {
                    press(&mut app, &ctx, 1, keyboard(false));
                    assert!(down(&ctx), "{key:?} the button still holds it");
                    press(&mut app, &ctx, 0, vec![]);
                }
                assert!(!down(&ctx), "{key:?} neither");
            }
        }
    }

    #[test]
    fn buttons_do_nothing_where_navigation_would_not() {
        let mut app = app();
        app.space_mouse.device = Some("hid 046d:c62b".into());
        app.preferences
            .space_mouse_buttons
            .insert("hid 046d:c62b".into(), [(1, ButtonJob::Key(ButtonKey::Esc)), (2, ButtonJob::Key(ButtonKey::Shift))].into());
        let (focused, unfocused) = (window(true), window(false));
        // A press while the window is in the background does nothing, and isn't run on refocus.
        assert_eq!(escapes(&press(&mut app, &unfocused, 1, vec![])), 0);
        assert_eq!(escapes(&press(&mut app, &focused, 1, vec![])), 0, "still held: not a new press");
        press(&mut app, &focused, 0, vec![]);
        assert_eq!(escapes(&press(&mut app, &focused, 1, vec![])), 1, "a press that is its own");
        // A held modifier button lets go in the background, and takes hold again on refocus.
        press(&mut app, &focused, 2, vec![]);
        assert!(focused.input(|i| i.modifiers.shift));
        press(&mut app, &unfocused, 2, vec![]);
        assert!(!unfocused.input(|i| i.modifiers.shift));
        // A file picker being open is no place for one either.
        press(&mut app, &focused, 0, vec![]);
        let slot: crate::picker_test_support::Slot = Default::default();
        crate::picker_test_support::open(&mut app, &slot);
        app.pick_open(|_, _| {});
        assert_eq!(escapes(&press(&mut app, &focused, 1, vec![])), 0);
        app.file_picker = None;
        press(&mut app, &focused, 0, vec![]);
        assert_eq!(escapes(&press(&mut app, &focused, 1, vec![])), 1);
    }

    #[test]
    fn preferences_and_calibration_let_go_of_a_held_modifier_button() {
        let mut app = app();
        app.space_mouse.device = Some("hid 046d:c62b".into());
        let ctx = window(true);
        press(&mut app, &ctx, SHIFT, vec![]);
        assert!(ctx.input(|i| i.modifiers.shift));
        app.prefs_window.shell.open = true;
        press(&mut app, &ctx, SHIFT, vec![]);
        assert!(!ctx.input(|i| i.modifiers.shift), "Preferences open");
        app.prefs_window.shell.open = false;
        press(&mut app, &ctx, SHIFT, vec![]);
        assert!(ctx.input(|i| i.modifiers.shift));
        crate::space_mouse_calibration::start(&mut app);
        press(&mut app, &ctx, SHIFT, vec![]);
        assert!(!ctx.input(|i| i.modifiers.shift), "calibrating");
    }

    #[test]
    fn losing_focus_clears_what_the_buttons_hold_and_the_keyboard_is_remembered_again_on_regain() {
        let mut app = app();
        app.space_mouse.device = Some("hid 046d:c62b".into());
        let ctx = window(true);
        press(&mut app, &ctx, SHIFT, vec![]);
        assert!(app.space_mouse.held.shift);
        press(&mut app, &ctx, SHIFT, vec![egui::Event::WindowFocused(false)]);
        assert_eq!(app.space_mouse.held, egui::Modifiers::NONE);
        assert!(!ctx.input(|i| i.modifiers.shift));
        // Back, the button still down: it holds Shift again, and a keyboard Shift lost with the
        // focus stays lost until the window says it is down.
        press(&mut app, &ctx, SHIFT, vec![egui::Event::WindowFocused(true)]);
        assert!(ctx.input(|i| i.modifiers.shift));
        assert_eq!(escapes(&press(&mut app, &ctx, SHIFT, vec![])), 0);
    }

    #[test]
    fn wheel_events_carry_the_held_modifiers() {
        let mut app = app();
        app.space_mouse.device = Some("hid 046d:c62b".into());
        let ctx = window(true);
        let raw = press(&mut app, &ctx, SHIFT, vec![wheel(1.0)]);
        assert!(raw.events.iter().any(|e| matches!(e, egui::Event::MouseWheel { modifiers, .. } if modifiers.shift)));
    }

    /// What the cap turns the view around is chosen when it starts turning and let go when it is
    /// back at rest.
    #[test]
    fn the_cap_lets_go_of_its_turning_point_at_rest() {
        let mut app = app();
        app.preferences.space_mouse_model_pivot = true;
        let ctx = window(true);
        app.space_mouse.device = Some("hid 046d:c62b".into());
        frame(&mut app, &ctx, DriverMapping::default(), Axes { translation: [300, 0, 0], rotation: [0; 3] }, 0.016);
        assert_eq!(app.viewport.device_pivot, None, "a pan alone turns around nothing");
        frame(&mut app, &ctx, DriverMapping::default(), Axes { translation: [300, 0, 0], rotation: [300, 0, 0] }, 0.016);
        assert!(app.viewport.device_pivot.is_some(), "a turn holds a point");
        assert!(app.viewport.device_turning, "the cap is turning");
        frame(&mut app, &ctx, DriverMapping::default(), Axes::default(), 0.016);
        assert_eq!(app.viewport.device_pivot, None, "at rest it is let go");
        assert!(!app.viewport.device_turning, "at rest the turn is over");
    }

    /// Target camera moves the camera the way the cap goes, so every axis moves the view the other
    /// way from Object; the per-axis Invert still reverses its own axis on top.
    #[test]
    fn target_camera_moves_every_axis_the_other_way() {
        let cap = Axes { translation: [300, -200, 150], rotation: [120, -250, 330] };
        let handed = |model: crate::prefs::SpaceMouseMotion, reverse: [bool; 6]| {
            let mut app = app();
            app.preferences.space_mouse_motion = model;
            app.preferences.space_mouse_reverse = reverse;
            app.space_mouse.device = Some("hid 046d:c62b".into());
            let ctx = window(true);
            frame(&mut app, &ctx, DriverMapping::object_mode(), cap, 0.016);
            app.space_mouse.motion.map(|m| m.motion)
        };
        let object = handed(crate::prefs::SpaceMouseMotion::Object, [false; 6]);
        let camera = handed(crate::prefs::SpaceMouseMotion::TargetCamera, [false; 6]);
        let object = object.unwrap_or_default();
        assert!(object.translation.iter().chain(&object.rotation).all(|v| *v != 0.0), "every axis moves: {object:?}");
        assert_eq!(camera, Some(Motion { translation: object.translation.map(|v| -v), rotation: object.rotation.map(|v| -v) }));
        let inverted = handed(crate::prefs::SpaceMouseMotion::TargetCamera, [true, false, false, false, false, false]).unwrap_or_default();
        assert_eq!(inverted.translation[0], object.translation[0], "Invert reverses its axis again");
        assert_eq!(moved_as(Motion::default(), crate::prefs::SpaceMouseMotion::TargetCamera), Motion::default(), "a cap at rest stays at rest");
    }

    #[test]
    fn another_device_starts_with_no_buttons_seen_and_no_settling() {
        let mut app = app();
        let ctx = window(true);
        app.space_mouse.device = Some("hid 046d:c62b".into());
        frame(&mut app, &ctx, DriverMapping::default(), Axes::default(), 0.016);
        app.space_mouse.seen = ButtonSet::from_mask(0b101);
        frame(&mut app, &ctx, DriverMapping::default(), Axes::default(), 0.016);
        assert_eq!(app.space_mouse.seen, ButtonSet::from_mask(0b101));
        app.space_mouse.device = Some("hid 256f:c63a".into());
        frame(&mut app, &ctx, DriverMapping::default(), Axes::default(), 0.016);
        assert_eq!(app.space_mouse.seen, ButtonSet::EMPTY);
    }

    #[test]
    fn per_axis_choices_flip_and_scale_one_physical_axis() {
        let mapping = DriverMapping::default().with_user_axes([false, true, false, false, false, false], [1.0, 1.0, 1.0, 0.5, f32::NAN, 1.0]);
        let still = Motion::default();
        assert_eq!(mapping.apply(Axes { translation: [0, 350, 0], rotation: [0; 3] }).translation[1], -raw(PUSH).translation[1]);
        assert_eq!(
            mapping.apply(Axes { translation: [350, 0, 0], rotation: [0; 3] }).translation[0],
            raw(Axes { translation: [350, 0, 0], rotation: [0; 3] }).translation[0]
        );
        assert_eq!(mapping.apply(Axes { translation: [0; 3], rotation: [350, 0, 0] }).rotation[0], 0.5);
        assert_eq!(mapping.apply(Axes { translation: [0; 3], rotation: [0, 350, 0] }).rotation[1], 1.0);
        assert_eq!(mapping.apply(Axes::default()), still);
        let off = DriverMapping::default().with_user_axes([false; 6], [0.0; 6]);
        assert_eq!(off.apply(PUSH), still);
    }

    #[test]
    fn solidworks_free_orbit_respects_per_axis_settings_through_both_poles() {
        let ctx = window(true);
        let initial = Camera { yaw: 0.0, pitch: 1.4, roll: 0.0, ..Default::default() };
        let axes = Axes { translation: [0; 3], rotation: [350, 0, 0] };
        let step = std::f64::consts::TAU / 128.0;
        for mapping in [DriverMapping::default(), DriverMapping::object_mode()] {
            for reversed in [false, true] {
                for speed in [0.5, 2.0] {
                    let mut app = app();
                    app.preferences.navigation.nav = "solidworks".into();
                    app.preferences.navigation.free_orbit = true;
                    app.preferences.space_mouse_reverse[3] = reversed;
                    app.preferences.space_mouse_axis_speed[3] = speed;
                    app.cam = initial;
                    for i in 0..128 {
                        let before = app.cam;
                        assert!(frame(&mut app, &ctx, mapping, axes, step / (2.0 * f64::from(speed))));
                        assert!((before.back().dot(app.cam.back()) - step.det_cos()).abs() < 1e-10);
                        if i == 0 {
                            let direction = if reversed { -1.0 } else { 1.0 };
                            assert!((app.cam.back().dot(initial.basis().1) - direction * step.det_sin()).abs() < 1e-10);
                        }
                    }
                    assert!(app.cam.back().dist(initial.back()) < 1e-9 && app.cam.basis().0.dist(initial.basis().0) < 1e-9);
                    assert_eq!((app.cam.target, app.cam.distance, app.cam.fov), (initial.target, initial.distance, initial.fov));
                    app.preferences.space_mouse_axis_speed[3] = 0.0;
                    let before = app.cam;
                    frame(&mut app, &ctx, mapping, axes, 0.04);
                    assert_eq!(app.cam, before);
                }
            }
        }
    }

    const PUSH: Axes = Axes { translation: [0, 350, 0], rotation: [0; 3] };

    fn wheel(dy: f32) -> egui::Event {
        egui::Event::MouseWheel {
            source: egui::MouseWheelSource::Unknown,
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, dy),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
        }
    }

    fn other() -> egui::Event {
        egui::Event::PointerMoved(egui::pos2(1.0, 2.0))
    }

    #[test]
    fn six_axes_move_the_camera_and_sketches_keep_their_orientation() {
        let mut cam = Camera::default();
        let before = cam;
        navigate(&mut cam, raw(Axes { translation: [350, 350, 350], rotation: [350, 350, 350] }), 0.02, 600.0, false);
        assert_ne!(cam.target, before.target);
        assert!(cam.distance < before.distance);
        assert_ne!(cam.yaw, before.yaw);
        assert_ne!(cam.pitch, before.pitch);
        assert_ne!(cam.roll, before.roll);
        let orientation = (cam.yaw, cam.pitch, cam.roll);
        navigate(&mut cam, raw(Axes { translation: [350, 0, 0], rotation: [350, 350, 350] }), 0.02, 600.0, true);
        assert_eq!((cam.yaw, cam.pitch, cam.roll), orientation);
        assert!(cam.is_valid());
    }

    #[test]
    fn individual_axes_have_physical_spacemouse_meaning() {
        let before = Camera::default();

        let mut slide = before;
        navigate(&mut slide, raw(Axes { translation: [350, 0, 0], rotation: [0; 3] }), 0.02, 600.0, false);
        assert_ne!(slide.target, before.target);
        assert_eq!(slide.distance, before.distance);

        let mut push = before;
        navigate(&mut push, raw(Axes { translation: [0, 350, 0], rotation: [0; 3] }), 0.02, 600.0, false);
        assert_eq!(push.target, before.target);
        assert!(push.distance < before.distance);

        let mut lift = before;
        navigate(&mut lift, raw(Axes { translation: [0, 0, 350], rotation: [0; 3] }), 0.02, 600.0, false);
        assert_ne!(lift.target, before.target);
        assert_eq!(lift.distance, before.distance);

        let mut tilt = before;
        navigate(&mut tilt, raw(Axes { translation: [0; 3], rotation: [350, 0, 0] }), 0.02, 600.0, false);
        assert_eq!((tilt.yaw, tilt.roll), (before.yaw, before.roll));
        assert_ne!(tilt.pitch, before.pitch);

        let mut roll = before;
        navigate(&mut roll, raw(Axes { translation: [0; 3], rotation: [0, 350, 0] }), 0.02, 600.0, false);
        assert_eq!((roll.pitch, roll.roll), (before.pitch, before.roll));
        assert_ne!(roll.yaw, before.yaw);

        let mut twist = before;
        navigate(&mut twist, raw(Axes { translation: [0; 3], rotation: [0, 0, 350] }), 0.02, 600.0, false);
        assert_eq!((twist.yaw, twist.pitch), (before.yaw, before.pitch));
        assert_ne!(twist.roll, before.roll);
    }

    /// Reverse zoom direction is a wheel and trackpad setting: it turns the wheel's zoom around
    /// and leaves the cap's, which has its own invert switch (#8993).
    #[test]
    fn reverse_zoom_setting_flips_the_wheel_and_leaves_the_cap() {
        let wheel_zooms_in = |reverse: bool| {
            let mut h = crate::scenario::Harness::new();
            h.app.preferences.navigation.zoom_reverse = reverse;
            h.app.preferences.navigation.smooth_wheel_zoom = false;
            h.call("ui.move", serde_json::json!({"x":800,"y":500}));
            let before = h.app.cam.half_height();
            h.call("ui.scroll", serde_json::json!({"x":800,"y":500,"delta":120}));
            h.app.cam.half_height() < before
        };
        assert!(wheel_zooms_in(false));
        assert!(!wheel_zooms_in(true), "the wheel turns around");
        // The cap's zoom axis pushed forward with the wheel reversed or not, and with the cap's own
        // invert switch for that axis on or off.
        let cap_distance = |wheel_reversed: bool, cap_inverted: bool| {
            let mut app = app();
            app.preferences.navigation.zoom_reverse = wheel_reversed;
            app.preferences.space_mouse_reverse[1] = cap_inverted;
            let ctx = window(true);
            app.space_mouse.device = Some("hid 046d:c62b".into());
            let before = app.cam.distance;
            frame(&mut app, &ctx, DriverMapping::default(), Axes { translation: [0, 350, 0], rotation: [0; 3] }, 0.02);
            (before, app.cam.distance)
        };
        let (before, normal) = cap_distance(false, false);
        assert!(normal < before, "pushing the cap forward zooms in");
        assert_eq!(cap_distance(true, false).1, normal, "the cap zooms the same way with the wheel reversed");
        assert!(cap_distance(false, true).1 > before, "the cap's own invert switch turns it around");
        assert_eq!(cap_distance(true, true).1, cap_distance(false, true).1);
    }

    #[test]
    fn object_mode_tilts_roll_and_twists_spin() {
        let before = Camera::default();
        let mut tilt = before;
        navigate(&mut tilt, DriverMapping::object_mode().apply(Axes { translation: [0; 3], rotation: [0, 350, 0] }), 0.02, 600.0, false);
        assert_eq!((tilt.yaw, tilt.pitch), (before.yaw, before.pitch));
        assert_ne!(tilt.roll, before.roll);
        let mut twist = before;
        navigate(&mut twist, DriverMapping::object_mode().apply(Axes { translation: [0; 3], rotation: [0, 0, 350] }), 0.02, 600.0, false);
        assert_ne!(twist.yaw, before.yaw);
        assert_eq!((twist.pitch, twist.roll), (before.pitch, before.roll));
        // The physical tilt right (Ry−) rolls one way and the clockwise twist (Rz+) spins the
        // other, as 3DxWare's profile has them (#1172).
        let tilt_right = DriverMapping::object_mode().apply(Axes { translation: [0; 3], rotation: [0, -350, 0] });
        assert_eq!(tilt_right, Motion { translation: [0.0; 3], rotation: [0.0, 0.0, 1.0] });
        let twist_clockwise = DriverMapping::object_mode().apply(Axes { translation: [0; 3], rotation: [0, 0, 350] });
        assert_eq!(twist_clockwise, Motion { translation: [0.0; 3], rotation: [0.0, -1.0, 0.0] });
        // Translations and the forward tilt are the raw axes.
        let all = Axes { translation: [100, -200, 300], rotation: [-150, 0, 0] };
        assert_eq!(DriverMapping::object_mode().apply(all), DriverMapping::default().apply(all));
    }

    /// A steady lean of 60 on X for two seconds, 20 ms a frame: whether the cap still moves the view at the end.
    fn still_moving_after_a_steady_lean(calibration: Option<Calibration>) -> bool {
        let mut app = app();
        app.space_mouse.device = Some("hid 046d:c62b".into());
        if let Some(calibration) = calibration {
            app.preferences.space_mouse_calibrations.insert("hid 046d:c62b".into(), calibration);
        }
        let ctx = window(true);
        let lean = Axes { translation: [60, 0, 0], rotation: [0; 3] };
        (0..100).map(|_| frame(&mut app, &ctx, DriverMapping::default(), lean, 0.02)).last().unwrap()
    }

    #[test]
    fn only_a_calibrated_cap_settles() {
        let axes = std::array::from_fn(|source| AxisCalibration { source, reversed: false, rest: 0, dead_zone: 0, full: [350; 2] });
        let calibration = |kind| Calibration { dead_zone_share: 0.0, kind, axes };
        assert!(!still_moving_after_a_steady_lean(Some(calibration(solidcraft_space_mouse::Kind::ReturnToCenter))), "a leaning hand on a cap");
        assert!(still_moving_after_a_steady_lean(Some(calibration(solidcraft_space_mouse::Kind::Trackball))), "a slow steady roll");
        assert!(still_moving_after_a_steady_lean(None), "a device read as it reports");
    }

    #[test]
    fn a_new_calibration_starts_settling_afresh() {
        let mut app = app();
        app.space_mouse.device = Some("hid 046d:c62b".into());
        let ctx = window(true);
        let axes = std::array::from_fn(|source| AxisCalibration { source, reversed: false, rest: 0, dead_zone: 0, full: [350; 2] });
        app.preferences
            .space_mouse_calibrations
            .insert("hid 046d:c62b".into(), Calibration { dead_zone_share: 0.0, kind: solidcraft_space_mouse::Kind::ReturnToCenter, axes });
        let lean = Axes { translation: [60, 0, 0], rotation: [0; 3] };
        for _ in 0..30 {
            frame(&mut app, &ctx, DriverMapping::default(), lean, 0.02);
        }
        assert!(!frame(&mut app, &ctx, DriverMapping::default(), lean, 0.02), "settled");
        app.preferences.space_mouse_calibrations.get_mut("hid 046d:c62b").unwrap().dead_zone_share = 0.01;
        assert!(frame(&mut app, &ctx, DriverMapping::default(), lean, 0.02), "a changed calibration is a fresh start");
    }

    /// The wheel filter and the browser's idle wake judge motion with navigation's own settle: a
    /// lean navigation has settled is not motion, so it doesn't keep dropping the user's wheel,
    /// while a gentle new push is (#32226).
    #[test]
    fn a_settled_lean_is_not_moving_for_the_wheel_but_a_new_push_is() {
        let mut app = app();
        app.space_mouse.device = Some("hid 046d:c62b".into());
        let ctx = window(true);
        let axes = std::array::from_fn(|source| AxisCalibration { source, reversed: false, rest: 0, dead_zone: 0, full: [350; 2] });
        let calibration = Calibration { dead_zone_share: 0.0, kind: solidcraft_space_mouse::Kind::ReturnToCenter, axes };
        app.preferences.space_mouse_calibrations.insert("hid 046d:c62b".into(), calibration);
        let device = app.space_mouse.device.clone();
        let lean = Axes { translation: [14, 0, 0], rotation: [0; 3] };
        let judge = |app: &SolveApp, axes| moving_as_navigated(axes, Some(calibration), app.space_mouse.settle, device.as_deref());
        assert!(judge(&app, lean), "a fresh lean is a push until it has held still");
        for _ in 0..30 {
            frame(&mut app, &ctx, DriverMapping::default(), lean, 0.02);
        }
        assert!(!frame(&mut app, &ctx, DriverMapping::default(), lean, 0.02), "navigation settled it");
        // Judged again and again, as each frame's wheel is: still settled, and the frame's own
        // settle isn't advanced by the judging.
        let settle = app.space_mouse.settle;
        for _ in 0..3 {
            assert!(!judge(&app, lean), "the settled lean doesn't hold the wheel");
        }
        assert_eq!(format!("{settle:?}"), format!("{:?}", app.space_mouse.settle));
        assert!(judge(&app, Axes { translation: [30, 0, 0], rotation: [0; 3] }), "a gentle new push");
        assert!(judge(&app, Axes { translation: [14, 0, 0], rotation: [0, 0, 20] }), "a turn begun while leaning");
        // Without a calibration nothing settles: the usual dead zone decides.
        assert!(!moving_as_navigated(lean, None, Settle::default(), None));
        assert!(moving_as_navigated(Axes { translation: [30, 0, 0], rotation: [0; 3] }, None, Settle::default(), None));
    }

    #[test]
    fn the_driver_choice_is_saved_and_an_older_file_reads_automatic() {
        use crate::prefs::SpaceMouseDriver;
        let mut saved = serde_json::to_value(crate::prefs::Prefs::default()).unwrap();
        assert_eq!(saved["space_mouse_driver"], "automatic");
        for driver in SpaceMouseDriver::ALL {
            saved["space_mouse_driver"] = serde_json::to_value(driver).unwrap();
            assert_eq!(crate::prefs::lenient(&saved).space_mouse_driver, driver);
            assert_eq!(SpaceMouseDriver::from_u8(driver.to_u8()), driver);
        }
        saved["space_mouse_driver"] = "direct".into();
        assert_eq!(crate::prefs::lenient(&saved).space_mouse_driver, SpaceMouseDriver::Direct);
        // One saved before the setting existed, or with a driver this version doesn't know.
        saved.as_object_mut().unwrap().remove("space_mouse_driver");
        assert_eq!(crate::prefs::lenient(&saved).space_mouse_driver, SpaceMouseDriver::Automatic);
        saved["space_mouse_driver"] = "evdev".into();
        assert_eq!(crate::prefs::lenient(&saved).space_mouse_driver, SpaceMouseDriver::Automatic);
        assert_eq!(SpaceMouseDriver::from_u8(200), SpaceMouseDriver::Automatic);
    }

    /// A push a little off one axis keeps its direction from the moment it moves: with the dead zone
    /// taken axis by axis, 200 on X and 25 on Z read as X alone until Z passed 20 on its own, then
    /// turned with a jolt (#32226). Along one axis nothing changes.
    #[test]
    fn a_push_a_little_off_one_axis_keeps_its_direction() {
        let read = |translation: [i16; 3]| shares(Axes { translation, rotation: [0; 3] }, DEAD_ZONE);
        let [x, _, z, ..] = read([200, 0, 25]);
        assert!(z > 0.0, "the small part moves too");
        assert!((z / x - 25.0 / 200.0).abs() < 1e-12, "in the push's own direction: {x} {z}");
        // A slow sweep from X towards Z turns smoothly: the direction read follows the push's.
        for step in 0..=90 {
            let angle = f64::from(step).to_radians();
            let (sin, cos) = angle.det_sin_cos();
            let push = [(200.0 * cos).round() as i16, 0, (200.0 * sin).round() as i16];
            let [x, _, z, ..] = read(push);
            let want = f64::from(push[2]).det_atan2(f64::from(push[0]));
            assert!((z.det_atan2(x) - want).abs() < 1e-12, "{step} degrees");
        }
        // Along one axis, as it always read: (value - 20) / 330, exactly, and full at 350.
        for value in [21_i16, 100, 349, 350, -350, -21] {
            let [x, ..] = read([value, 0, 0]);
            assert_eq!(x, f64::from(value.signum()) * (f64::from(value.abs()) - DEAD_ZONE) / (FULL_TRAVEL - DEAD_ZONE));
        }
        // Turning works the same way, apart from pushing.
        let turn = shares(Axes { translation: [0; 3], rotation: [10, 200, 0] }, DEAD_ZONE);
        assert!(turn[3] > 0.0 && (turn[3] / turn[4] - 0.05).abs() < 1e-12, "{turn:?}");
        assert_eq!(&turn[0..3], &[0.0; 3]);
    }

    /// A calibrated reading has had the device's dead zone taken off by its calibration, which
    /// eases the motion in from there; a second dead zone on top swallowed that start and the first
    /// part of every push (#32226). Read as it reports, a device keeps the one dead zone.
    #[test]
    fn a_calibrated_reading_has_only_its_calibrations_dead_zone() {
        let axes = std::array::from_fn(|source| AxisCalibration { source, reversed: false, rest: 0, dead_zone: 12, full: [350; 2] });
        let calibration = Calibration { dead_zone_share: 0.0, kind: solidcraft_space_mouse::Kind::ReturnToCenter, axes };
        assert_eq!(reading_dead_zone(Some(calibration), Some("hid 046d:c62b")), 0.0);
        assert_eq!(reading_dead_zone(None, Some("hid 046d:c62b")), DEAD_ZONE);
        // A device app's motion is placed past the dead zone, so its calibration keeps it.
        assert_eq!(reading_dead_zone(Some(calibration), Some(&bridge_device("SpacePilot"))), DEAD_ZONE);
        // Just past the measured dead zone: the calibration eases in from 1, and the view moves.
        let eased = calibrated(Axes { translation: [14, 0, 0], rotation: [0; 3] }, Some(calibration));
        assert!(eased.translation[0] > 0 && eased.translation[0] < 20, "{eased:?}");
        assert!(eased.moving_past(reading_dead_zone(Some(calibration), Some("hid 046d:c62b"))));
        assert!(!eased.moving(), "a second dead zone would have swallowed it");
        // Through a frame: a calibrated cap pushed just past its dead zone moves the view.
        let mut app = app();
        app.space_mouse.device = Some("hid 046d:c62b".into());
        app.preferences.space_mouse_calibrations.insert("hid 046d:c62b".into(), calibration);
        let ctx = window(true);
        assert!(frame(&mut app, &ctx, DriverMapping::default(), Axes { translation: [14, 0, 0], rotation: [0; 3] }, 0.02));
        let handed = app.space_mouse.motion.expect("motion handed to the view");
        assert!(handed.motion.translation[0] > 0.0 && handed.motion.translation[0] < 0.06, "{handed:?}");
        // And without a calibration the same reading is still rest.
        let mut app = self::app();
        app.space_mouse.device = Some("hid 046d:c62b".into());
        assert!(!frame(&mut app, &ctx, DriverMapping::default(), Axes { translation: [14, 0, 0], rotation: [0; 3] }, 0.02));
    }

    /// While the cap moves, the next frame is asked for at once, so the view moves at the display's
    /// rate rather than on a 16 ms timer (#32226).
    #[test]
    fn a_moving_cap_asks_for_the_next_frame_at_once() {
        let mut app = app();
        app.space_mouse.device = Some("hid 046d:c62b".into());
        let ctx = window(true);
        let (send, asked) = std::sync::mpsc::channel();
        ctx.set_repaint_observer(move |info| {
            let _ = send.send(info.delay);
        });
        assert!(navigate_frame(&mut app, &ctx, DriverMapping::default(), Axes { translation: [200, 0, 0], rotation: [0; 3] }, 0.02));
        let delays: Vec<std::time::Duration> = asked.try_iter().collect();
        assert!(delays.contains(&std::time::Duration::ZERO), "the next frame is asked for now: {delays:?}");
    }

    #[test]
    fn the_dead_zone_is_rest() {
        assert!(!Axes::default().moving());
        // The dead zone is round: 14 on two axes is a push of 19.8, inside it; 15 on two is 21.2,
        // past it, though neither axis alone is (#32226).
        assert!(!Axes { translation: [14, -14, 0], rotation: [0, 14, -14] }.moving());
        assert!(Axes { translation: [15, -15, 0], rotation: [0; 3] }.moving());
        assert!(Axes { translation: [0; 3], rotation: [0, 15, -15] }.moving());
        for i in 0..6 {
            let mut values = [0_i16; 6];
            values[i] = 21;
            let axes = Axes { translation: [values[0], values[1], values[2]], rotation: [values[3], values[4], values[5]] };
            assert!(axes.moving(), "axis {i}");
            values[i] = -21;
            let axes = Axes { translation: [values[0], values[1], values[2]], rotation: [values[3], values[4], values[5]] };
            assert!(axes.moving(), "axis {i} reversed");
        }
        assert!(Axes { translation: [i16::MIN, 0, 0], rotation: [0, 0, i16::MAX] }.moving());
    }

    #[test]
    fn a_mapping_never_reaches_past_the_six_axes() {
        let mut mapping = DriverMapping::default();
        mapping.axes[0].output = 6;
        mapping.axes[1].output = usize::MAX;
        let motion = mapping.apply(Axes { translation: [350, 350, 350], rotation: [350; 3] });
        assert_eq!(motion.translation, [0.0, 0.0, 1.0]);
        assert_eq!(motion.rotation, [1.0; 3]);
    }

    #[test]
    fn a_frame_moves_the_view_and_keeps_the_next_frame_coming() {
        let ctx = window(true);
        let mut app = app();
        let before = app.cam;
        assert!(frame(&mut app, &ctx, DriverMapping::default(), PUSH, 0.02));
        assert!(app.cam.distance < before.distance);
        // At rest, or with no time passed, nothing moves.
        let still = app.cam;
        assert!(!frame(&mut app, &ctx, DriverMapping::default(), Axes::default(), 0.02));
        assert!(frame(&mut app, &ctx, DriverMapping::default(), PUSH, 0.0));
        assert_eq!(app.cam.distance, still.distance);
    }

    #[test]
    fn only_the_focused_window_moves() {
        // Two windows side by side (#2077): the cap moves the one with focus and leaves the other.
        let mut app = app();
        let before = app.cam;
        assert!(!frame(&mut app, &window(false), DriverMapping::default(), PUSH, 0.02));
        assert_eq!(app.cam.distance, before.distance);
        assert!(frame(&mut app, &window(true), DriverMapping::default(), PUSH, 0.02));
        assert!(app.cam.distance < before.distance);
    }

    #[test]
    fn an_open_file_picker_holds_the_view_until_it_closes() {
        let ctx = window(true);
        let mut app = app();
        let slot: crate::picker_test_support::Slot = Default::default();
        crate::picker_test_support::open(&mut app, &slot);
        app.pick_open(|_, _| {});
        assert!(app.file_picker_busy());
        let before = app.cam;
        assert!(!frame(&mut app, &ctx, DriverMapping::default(), PUSH, 0.02));
        assert_eq!(app.cam.distance, before.distance);
        // Cancelled: the 3D mouse moves the view again.
        *slot.borrow_mut() = Some(None);
        crate::file_picker::tick(&mut app, &ctx);
        assert!(!app.file_picker_busy());
        assert!(frame(&mut app, &ctx, DriverMapping::default(), PUSH, 0.02));
        assert!(app.cam.distance < before.distance);
    }

    #[test]
    fn a_long_gap_between_frames_moves_as_far_as_a_short_one() {
        let ctx = window(true);
        let (mut short, mut long) = (app(), app());
        frame(&mut short, &ctx, DriverMapping::default(), PUSH, 0.05);
        frame(&mut long, &ctx, DriverMapping::default(), PUSH, 30.0);
        assert_eq!(short.cam.distance, long.cam.distance);
        for seconds in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0] {
            let mut app = app();
            let before = app.cam;
            frame(&mut app, &ctx, DriverMapping::default(), PUSH, seconds);
            assert_eq!(app.cam.distance, before.distance, "{seconds}");
        }
    }

    #[test]
    fn navigation_off_the_start_page_and_a_hostile_speed_leave_the_view_alone() {
        let ctx = window(true);
        for change in [
            (|app: &mut SolveApp| app.preferences.space_mouse_enabled = false) as fn(&mut SolveApp),
            |app| app.home.open = true,
            |app| app.preferences.space_mouse_speed = f32::NAN,
        ] {
            let mut app = Box::new(app());
            change(&mut app);
            let before = app.cam;
            assert!(!frame(&mut app, &ctx, DriverMapping::default(), PUSH, 0.02));
            assert_eq!(app.cam.distance, before.distance);
        }
        // Speed follows the preference, within 0.1 to 5 times.
        let speeds = [0.5, 2.0, 5.0, f32::MAX, 0.25, 0.0, -3.0];
        let distances: Vec<f64> = speeds
            .iter()
            .map(|&speed| {
                let mut app = Box::new(app());
                app.preferences.space_mouse_speed = speed;
                frame(&mut app, &ctx, DriverMapping::default(), PUSH, 0.02);
                assert!(app.cam.is_valid(), "{speed}");
                app.cam.distance
            })
            .collect();
        assert!(distances[1] < distances[0]);
        assert_eq!(distances[3], distances[2], "past 5 times is 5 times");
        // Under 0.1 times is 0.1 times (the f32 preference can't hold 0.1 exactly): still a
        // motion, less than at 0.25.
        assert_eq!(distances[6], distances[5], "under 0.1 times is 0.1 times");
        assert!(distances[4] < distances[5] && distances[5] < app().cam.distance);
    }

    #[test]
    fn wheel_turns_are_dropped_while_the_cap_moves_and_kept_at_rest() {
        let mut guard = WheelGuard::default();
        // At rest, the wheel is the user's.
        let mut events = vec![wheel(100.0), other()];
        guard.filter(false, 10.0, &mut events);
        assert_eq!(events.len(), 2);
        // Moving: 3DxWare's wheel (and a pinch zoom) goes; everything else stays.
        let mut events = vec![wheel(-100.0), other(), egui::Event::Zoom(1.1), wheel(100.0)];
        guard.filter(true, 11.0, &mut events);
        assert_eq!(events, vec![other()]);
        // Just after the cap stops, a queued one still goes.
        let mut events = vec![wheel(100.0)];
        guard.filter(false, 11.0 + WHEEL_QUIET_S - 0.01, &mut events);
        assert!(events.is_empty());
        // Later, the wheel is the user's again.
        let mut events = vec![wheel(100.0)];
        guard.filter(false, 11.0 + WHEEL_QUIET_S + 0.01, &mut events);
        assert_eq!(events.len(), 1);
        // A clock that goes back never swallows the user's wheel.
        let mut events = vec![wheel(100.0)];
        guard.filter(false, 5.0, &mut events);
        assert_eq!(events.len(), 1);
        let mut events = vec![wheel(100.0)];
        guard.filter(false, f64::NAN, &mut events);
        assert_eq!(events.len(), 1);
    }

    /// #25764: pressing a mapped SpaceMouse side button (e.g. Button 1 = Fit, Button 2 = Home)
    /// drops emulated secondary/middle/extra pointer-button events while keeping modifier-button
    /// mouse chords and real mouse buttons that were already held down.
    #[test]
    fn mapped_non_modifier_buttons_drop_emulated_pointer_buttons_only() {
        let device = "hid 256f:c635";
        let pos = egui::pos2(400.0, 300.0);
        let ptr = |button, pressed| egui::Event::PointerButton { pos, button, pressed, modifiers: egui::Modifiers::NONE };
        let run_at = |app: &mut SolveApp, ctx: &egui::Context, time: f64, down: u32, taps: u32, events: Vec<egui::Event>| -> egui::RawInput {
            let mut raw = egui::RawInput { focused: true, time: Some(time), events, ..Default::default() };
            let seen =
                Buttons { device: Some(device.into()), down: ButtonSet::from_mask(down), taps: ButtonSet::from_mask(taps), ..Default::default() };
            buttons_hook(app, ctx, seen, &mut raw);
            ctx.run_ui(raw.clone(), |_| {}).textures_delta.clear();
            raw
        };

        let mut app = app();
        app.space_mouse.device = Some(device.into());
        app.preferences.navigation.radial_context_menu = false;
        app.preferences.space_mouse_buttons.insert(
            device.into(),
            [(1, ButtonJob::View("fit".into())), (2, ButtonJob::View("home".into())), (3, ButtonJob::Key(ButtonKey::Shift))].into(),
        );
        let ctx = window(true);

        // Button 1 (Fit) pressed alongside emulated Secondary press + release: Fit runs, Secondary is dropped.
        let raw =
            run_at(&mut app, &ctx, 1.0, 0b001, 0b001, vec![ptr(egui::PointerButton::Secondary, true), ptr(egui::PointerButton::Secondary, false)]);
        assert!(!raw.events.iter().any(|e| matches!(e, egui::Event::PointerButton { .. })), "{:?}", raw.events);
        assert!(app.cam_anim.is_some(), "Fit animation started");

        // Button 2 (Home) tap with delayed Secondary release inside quiet window: dropped; Primary click kept.
        let raw = run_at(&mut app, &ctx, 1.5, 0, 0b010, vec![ptr(egui::PointerButton::Primary, true), ptr(egui::PointerButton::Primary, false)]);
        assert_eq!(raw.events.len(), 2, "Primary clicks are never dropped");
        let raw = run_at(&mut app, &ctx, 1.55, 0, 0, vec![ptr(egui::PointerButton::Secondary, false)]);
        assert!(raw.events.is_empty(), "trailing emulated release within quiet window is dropped");

        // Once the quiet window passes, a normal Secondary click works again.
        let raw = run_at(&mut app, &ctx, 2.0, 0, 0, vec![ptr(egui::PointerButton::Secondary, true), ptr(egui::PointerButton::Secondary, false)]);
        assert_eq!(raw.events.len(), 2, "real Secondary click after quiet window is kept");

        // Held modifier button (Shift) does not drop Secondary mouse clicks.
        let raw =
            run_at(&mut app, &ctx, 3.0, 0b100, 0b100, vec![ptr(egui::PointerButton::Secondary, true), ptr(egui::PointerButton::Secondary, false)]);
        assert_eq!(raw.events.iter().filter(|e| matches!(e, egui::Event::PointerButton { .. })).count(), 2);

        // A real Secondary button already held down keeps its release even if a mapped button is tapped.
        run_at(&mut app, &ctx, 4.0, 0, 0, vec![ptr(egui::PointerButton::Secondary, true)]);
        assert!(ctx.input(|i| i.pointer.secondary_down()));
        let raw = run_at(&mut app, &ctx, 4.05, 0b001, 0b001, vec![ptr(egui::PointerButton::Secondary, false)]);
        assert_eq!(raw.events.len(), 1, "release of already-held real mouse button is kept");
        assert!(!ctx.input(|i| i.pointer.secondary_down()));
    }

    /// A homemade device that sends push forward/back as its fifth axis, the other way round, at
    /// ten times 3Dconnexion's range.
    fn homemade() -> solidcraft_space_mouse::Calibration {
        let axis = |source, reversed| solidcraft_space_mouse::AxisCalibration { source, reversed, rest: 0, dead_zone: 0, full: [3500; 2] };
        solidcraft_space_mouse::Calibration {
            dead_zone_share: 0.0,
            kind: Default::default(),
            axes: [axis(0, false), axis(4, true), axis(2, false), axis(3, false), axis(1, false), axis(5, false)],
        }
    }

    #[test]
    fn a_devices_saved_calibration_puts_its_axes_on_3dconnexions() {
        let ctx = window(true);
        let mut reference = app();
        frame(&mut reference, &ctx, DriverMapping::default(), PUSH, 0.02);
        let sent = Axes { translation: [0; 3], rotation: [0, -3500, 0] };
        let mut calibrated = app();
        calibrated.space_mouse.device = Some("hid 1234:5678".into());
        calibrated.preferences.space_mouse_calibrations.insert("hid 1234:5678".into(), homemade());
        assert!(frame(&mut calibrated, &ctx, DriverMapping::default(), sent, 0.02));
        assert_eq!(calibrated.cam, reference.cam);
        // Another device's calibration isn't applied: the reading turns the view as it comes.
        let mut other = app();
        other.space_mouse.device = Some("hid 256f:c63a".into());
        other.preferences.space_mouse_calibrations.insert("hid 1234:5678".into(), homemade());
        frame(&mut other, &ctx, DriverMapping::default(), sent, 0.02);
        assert_ne!(other.cam, reference.cam);
    }

    #[test]
    fn while_calibrating_the_cap_feeds_the_calibration_and_the_view_stays() {
        let ctx = window(true);
        let mut app = app();
        crate::space_mouse_calibration::start(&mut app);
        assert!(app.space_mouse.calibrating.is_none(), "nothing to calibrate without a device");
        app.space_mouse.device = Some("hid 256f:c63a".into());
        crate::space_mouse_calibration::start(&mut app);
        // It asks what kind of device it is first.
        let Some((_, wizard)) = &mut app.space_mouse.calibrating else { panic!("calibration didn't start") };
        assert_eq!(wizard.stage(), solidcraft_space_mouse::Stage::Choose);
        wizard.choose(solidcraft_space_mouse::Kind::ReturnToCenter);
        let before = app.cam;
        assert!(!frame(&mut app, &ctx, DriverMapping::default(), PUSH, 0.02));
        assert_eq!(app.cam, before);
        assert_eq!(app.space_mouse.raw, PUSH);
        assert!(app.space_mouse.calibrating.as_ref().is_some_and(|(_, wizard)| wizard.progress() > 0.0));
        // Closing Preferences ends it, so the cap moves the view again.
        app.prefs_window.shell.open = false;
        crate::prefs::show(&mut app, &ctx);
        assert!(app.space_mouse.calibrating.is_none());
        assert!(frame(&mut app, &ctx, DriverMapping::default(), PUSH, 0.02));
    }

    #[test]
    fn a_reading_resting_off_zero_is_kept_for_calibration_and_doesnt_move_the_view() {
        let ctx = window(true);
        // Inside the dead zone and not calibrated: no motion, so no redraw either.
        let mut app = app();
        let resting = Axes { translation: [0, 15, 0], rotation: [0; 3] };
        let before = app.cam;
        assert!(!frame(&mut app, &ctx, DriverMapping::default(), resting, 0.02));
        assert_eq!(app.cam, before);
        // The calibration window gets it as it is, to measure where the cap rests.
        app.space_mouse.device = Some("web 1234:5678".into());
        crate::space_mouse_calibration::start(&mut app);
        frame(&mut app, &ctx, DriverMapping::default(), resting, 0.02);
        assert_eq!(app.space_mouse.raw, resting);
        app.space_mouse.calibrating = None;
        // A device resting far off zero, calibrated: still at rest, moving when pushed.
        let mut offset = homemade();
        for axis in &mut offset.axes {
            axis.rest = 1000;
        }
        app.preferences.space_mouse_calibrations.insert("web 1234:5678".into(), offset);
        let at_rest = Axes { translation: [1000; 3], rotation: [1000; 3] };
        assert!(!frame(&mut app, &ctx, DriverMapping::default(), at_rest, 0.02));
        assert_eq!(app.cam, before);
        assert!(frame(&mut app, &ctx, DriverMapping::default(), Axes { rotation: [1000, 1000 - 3500, 1000], ..at_rest }, 0.02));
    }

    #[test]
    fn another_device_turning_up_mid_calibration_ends_it() {
        let ctx = window(true);
        let mut app = app();
        app.space_mouse.device = Some("hid 256f:c63a".into());
        crate::space_mouse_calibration::start(&mut app);
        frame(&mut app, &ctx, DriverMapping::default(), PUSH, 0.02);
        app.space_mouse.device = Some("spacenavd".into());
        assert!(frame(&mut app, &ctx, DriverMapping::default(), PUSH, 0.02), "the new device moves the view");
        assert!(app.space_mouse.calibrating.is_none());
        assert!(app.preferences.space_mouse_calibrations.is_empty());
    }

    #[test]
    fn calibrations_are_saved_with_the_preferences() {
        let mut prefs = crate::prefs::Prefs::default();
        prefs.space_mouse_calibrations.insert("hid 1234:5678".into(), homemade());
        let mut saved = serde_json::to_value(&prefs).unwrap();
        assert_eq!(crate::prefs::lenient(&saved), prefs);
        // One that can't be read, or that could spin the view, is dropped on its own.
        let mut spinning = homemade();
        spinning.axes[0].full = [0; 2];
        saved["space_mouse_calibrations"]["spacenavd"] = serde_json::to_value(spinning).unwrap();
        saved["space_mouse_calibrations"]["web 046d:c62b"] = serde_json::json!({ "axes": "garbled" });
        assert_eq!(crate::prefs::lenient(&saved), prefs);
        // One saved before the dead zone setting existed reads with none.
        let mut older = serde_json::to_value(homemade()).unwrap();
        older.as_object_mut().unwrap().remove("dead_zone_share");
        saved["space_mouse_calibrations"]["hid 1234:5678"] = older;
        assert_eq!(crate::prefs::lenient(&saved), prefs);
    }

    #[test]
    fn picking_a_motion_another_axis_uses_swaps_the_two() {
        let mut source = SAME_AXES;
        reassign(&mut source, 1, 2);
        assert_eq!(source, [0, 2, 1, 3, 4, 5], "Y and Z swapped");
        reassign(&mut source, 4, 5);
        assert_eq!(source, [0, 2, 1, 3, 5, 4], "then roll and twist");
        reassign(&mut source, 1, 1);
        assert_eq!(source, [0, 1, 2, 3, 5, 4], "back again");
        assert!(drives_each_once(source));
        // A row or a motion that doesn't exist changes nothing.
        reassign(&mut source, 9, 0);
        reassign(&mut source, 0, 9);
        assert_eq!(source, [0, 1, 2, 3, 5, 4]);
        assert!(!drives_each_once([0, 0, 2, 3, 4, 5]) && !drives_each_once([0, 1, 2, 3, 4, 9]));
        // A value that doesn't drive each axis once is read as the default.
        let reading = Axes { translation: [1, 2, 3], rotation: [4, 5, 6] };
        assert_eq!(reassigned(reading, [0, 2, 1, 3, 5, 4]), Axes { translation: [1, 3, 2], rotation: [4, 6, 5] });
        assert_eq!(reassigned(reading, [0, 0, 2, 3, 4, 5]), reading);
    }

    #[test]
    fn a_reassigned_motion_drives_its_new_axis_and_invert_stays_with_the_axis() {
        let ctx = window(true);
        let press = Axes { translation: [0, 0, 350], rotation: [0; 3] };
        // With Y and Z swapped, pressing the cap does what pushing it back would.
        let mut reference = app();
        frame(&mut reference, &ctx, DriverMapping::default(), PUSH, 0.02);
        let mut swapped = app();
        swapped.preferences.space_mouse_axis_source = [0, 2, 1, 3, 4, 5];
        assert!(frame(&mut swapped, &ctx, DriverMapping::default(), press, 0.02));
        assert_eq!(swapped.cam, reference.cam);
        // Inverting the Y axis inverts whatever motion drives it now, not the Y motion.
        let mut inverted = app();
        inverted.preferences.space_mouse_reverse[1] = true;
        frame(&mut inverted, &ctx, DriverMapping::default(), PUSH, 0.02);
        let mut swapped_inverted = app();
        swapped_inverted.preferences.space_mouse_axis_source = [0, 2, 1, 3, 4, 5];
        swapped_inverted.preferences.space_mouse_reverse[1] = true;
        frame(&mut swapped_inverted, &ctx, DriverMapping::default(), press, 0.02);
        assert_eq!(swapped_inverted.cam, inverted.cam);
        assert_ne!(swapped_inverted.cam, reference.cam);
        // The same for the axis's speed.
        let mut slowed = app();
        slowed.preferences.space_mouse_axis_speed[1] = 0.5;
        frame(&mut slowed, &ctx, DriverMapping::default(), PUSH, 0.02);
        let mut swapped_slowed = app();
        swapped_slowed.preferences.space_mouse_axis_source = [0, 2, 1, 3, 4, 5];
        swapped_slowed.preferences.space_mouse_axis_speed[1] = 0.5;
        frame(&mut swapped_slowed, &ctx, DriverMapping::default(), press, 0.02);
        assert_eq!(swapped_slowed.cam, slowed.cam);
        assert_ne!(swapped_slowed.cam, reference.cam);
    }

    #[test]
    fn a_motion_swapped_into_a_row_the_driver_turns_off_moves_nothing_until_swapped_back() {
        let ctx = window(true);
        let mut pan_up_down_off = DriverMapping::default();
        pan_up_down_off.axes[2].enabled = false;
        let mut slowed = app();
        slowed.preferences.space_mouse_axis_speed[1] = 0.5;
        frame(&mut slowed, &ctx, pan_up_down_off, PUSH, 0.02);
        // Picking the push motion in the off row swaps the off row's motion into row 1.
        let mut app = app();
        app.preferences.space_mouse_axis_speed[1] = 0.5;
        reassign(&mut app.preferences.space_mouse_axis_source, 2, 1);
        assert_eq!(app.preferences.space_mouse_axis_source, [0, 2, 1, 3, 4, 5]);
        let still = app.cam;
        assert_ne!(slowed.cam, still);
        frame(&mut app, &ctx, pan_up_down_off, PUSH, 0.02);
        assert_eq!(app.cam, still);
        // Picking it back in row 1 recovers it, at the speed row 1 kept.
        reassign(&mut app.preferences.space_mouse_axis_source, 1, 1);
        assert_eq!(app.preferences.space_mouse_axis_source, SAME_AXES);
        frame(&mut app, &ctx, pan_up_down_off, PUSH, 0.02);
        assert_eq!(app.cam, slowed.cam);
    }

    #[test]
    fn the_choice_is_between_calibrated_motions_on_a_device_whose_calibration_shuffles_its_channels() {
        // `homemade()` reads Y from raw channel 4, reversed, and Ry from raw 1. With Y and Z
        // swapped, the choices are calibrated motions: pressing the cap (calibrated Z, raw 2)
        // drives Y, and pushing it back (calibrated Y, raw 4 the other way) drives Z.
        let ctx = window(true);
        let device = "hid 1234:5678";
        let setup = |source: [usize; 6]| {
            let mut app = app();
            app.space_mouse.device = Some(device.into());
            app.preferences.space_mouse_calibrations.insert(device.into(), homemade());
            app.preferences.space_mouse_axis_source = source;
            app
        };
        // Mixed motion: a press and a push back together, on the device's own channels.
        // A press at full travel, where the calibration's feather no longer shows, so the comparison is exact.
        let mixed = Axes { translation: [0, 0, 3500], rotation: [0; 3] };
        let expected = Axes { translation: [0, 350, 0], rotation: [0; 3] };
        let mut reference = app();
        frame(&mut reference, &ctx, DriverMapping::default(), expected, 0.02);
        let mut swapped = setup([0, 2, 1, 3, 4, 5]);
        assert!(frame(&mut swapped, &ctx, DriverMapping::default(), mixed, 0.02));
        assert_eq!(swapped.cam, reference.cam, "calibrated first, then the motions swapped, once");
        // Saved and loaded, it's the same choice; reset, the device reads as calibrated.
        let saved = serde_json::to_value(&swapped.preferences).unwrap();
        assert_eq!(crate::prefs::lenient(&saved).space_mouse_axis_source, [0, 2, 1, 3, 4, 5]);
        let mut unswapped_reference = app();
        frame(&mut unswapped_reference, &ctx, DriverMapping::default(), Axes { translation: [0, 0, 350], rotation: [0; 3] }, 0.02);
        let mut reset = setup(SAME_AXES);
        frame(&mut reset, &ctx, DriverMapping::default(), mixed, 0.02);
        assert_eq!(reset.cam, unswapped_reference.cam);
    }

    #[test]
    fn rows_say_what_they_do_to_the_view_through_the_mapping_navigation_uses() {
        let labels = |mapping| (0..6).map(|row| row_label(mapping, row)).collect::<Vec<_>>();
        assert_eq!(labels(Some(DriverMapping::default())), VIEW_AXES);
        // Linux, and Windows without a 3DxWare profile: object mode swaps the last two rows'
        // effect, so their labels swap with it.
        let object = labels(Some(DriverMapping::object_mode()));
        assert_eq!((object[4], object[5]), (VIEW_AXES[5], VIEW_AXES[4]));
        // An axis the mapping switches off says so.
        let mut off = DriverMapping::default();
        off.axes[2].enabled = false;
        assert_eq!(row_label(Some(off), 2), "ui.3d_mouse_view_off");
        // Without a mapping, rows claim no view effect and name none of the dropdown's motions.
        assert_eq!(labels(None), ["ui.3d_mouse_view_unmapped"; 6]);
    }

    #[test]
    fn each_frame_records_the_mapping_it_navigated_with() {
        let ctx = window(true);
        let mut app = app();
        assert!(app.space_mouse.mapping.is_none());
        frame(&mut app, &ctx, DriverMapping::object_mode(), Axes::default(), 0.02);
        assert_eq!(app.space_mouse.mapping, Some(DriverMapping::object_mode()));
        // A changed profile shows on the next frame, calibrating or not; a reassignment changes
        // which motion drives a row, never the row's label.
        app.space_mouse.device = Some("hid 1234:5678".into());
        app.preferences.space_mouse_axis_source = [0, 2, 1, 3, 4, 5];
        crate::space_mouse_calibration::start(&mut app);
        frame(&mut app, &ctx, DriverMapping::default(), Axes::default(), 0.02);
        assert_eq!(app.space_mouse.mapping, Some(DriverMapping::default()));
        assert_eq!(row_label(app.space_mouse.mapping, 1), VIEW_AXES[1]);
    }

    #[test]
    fn calibrating_records_the_device_before_the_axis_choice() {
        // With Y and Z swapped, a new calibration still learns the device's own channels.
        // Recorded after the swap, it would bake the swap in, and the swap would then apply twice.
        let ctx = window(true);
        let mut app = app();
        app.space_mouse.device = Some("hid 1234:5678".into());
        app.preferences.space_mouse_axis_source = [0, 2, 1, 3, 4, 5];
        crate::space_mouse_calibration::start(&mut app);
        // The calibration asks what kind of device it is first.
        app.space_mouse.calibrating.as_mut().unwrap().1.choose(solidcraft_space_mouse::Kind::ReturnToCenter);
        let feed = |app: &mut SolveApp, axes: Axes, seconds: f64| {
            for _ in 0..(seconds / 0.02).round() as usize {
                frame(app, &ctx, DriverMapping::default(), axes, 0.02);
            }
        };
        feed(&mut app, Axes::default(), 1.6);
        // And a hand resting on the cap, before the steps.
        feed(&mut app, Axes::default(), 2.6);
        for step in solidcraft_space_mouse::STEPS {
            let mut raw = [0_i16; 6];
            raw[step.axis] = if step.positive { 300 } else { -300 };
            feed(&mut app, raw.into(), 0.5);
            feed(&mut app, Axes::default(), 0.1);
        }
        let (_, wizard) = app.space_mouse.calibrating.as_ref().unwrap();
        let calibration = wizard.result().unwrap().unwrap();
        assert!(calibration.axes.iter().enumerate().all(|(c, axis)| axis.source == c && !axis.reversed), "{calibration:?}");
    }

    /// A device app's drag-like messages (`axis`, `roll`, `zoom`) as the navigation bridge hands them
    /// on: queued as cap travel and handed to the modelling viewport as a 3D mouse's reading, 16 ms a
    /// frame, until the queue is empty and the cap is back at rest. Returns whether any frame moved
    /// the view.
    fn drag(app: &mut SolveApp, ctx: &egui::Context, orbit: [f64; 2], pan: [f64; 2], zoom: f64, roll: f64) -> bool {
        let page = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let mut queued = CapTravel::default();
        queued.add(drag_travel(orbit, pan, zoom, roll, 600.0));
        let mut moved = false;
        for _ in 0..1000 {
            if queued.is_still() {
                break;
            }
            let shares = queued.take_shares(0.016);
            moved |= cap_shares_frame(app, ctx, bridge_device("MAKMOUSE"), shares, true, 0.016);
            crate::navigation::device(app, page, crate::navigation::NavCaps::MODEL);
        }
        assert!(queued.is_still(), "the queue empties");
        cap_shares_frame(app, ctx, bridge_device("MAKMOUSE"), [0.0; 6], true, 0.016);
        moved
    }

    /// Whether two cameras show the same view, within `tolerance` of a radian or a share of the
    /// distance: the cap's reading is in whole raw units, so a drag through it lands within a hair.
    fn same_view(a: Camera, b: Camera, tolerance: f64) -> bool {
        let scale = a.distance.max(1.0);
        (a.yaw - b.yaw).abs() < tolerance
            && (a.pitch - b.pitch).abs() < tolerance
            && (a.roll - b.roll).abs() < tolerance
            && (a.distance - b.distance).abs() < tolerance * scale
            && (a.target - b.target).length() < tolerance * scale
    }

    /// Each old drag-like message moves the view as far as the same drag, wheel click or roll did
    /// before it went through the 3D mouse path: pan and orbit as a drag of as many points, zoom 8 %
    /// a step, roll 0.008 radians a point, clockwise. A move bigger than the cap covers in a frame
    /// carries over to the next frames instead of being cut.
    #[test]
    fn a_device_apps_drag_like_messages_move_the_view_as_far_as_before() {
        let ctx = window(true);
        let before = app().cam;
        let mut panned = before;
        panned.pan(30.0, -20.0, 600.0);
        let mut orbited = before;
        orbited.orbit(40.0, 10.0);
        let mut zoomed = before;
        zoomed.zoom_at((-2.0 * DEVICE_APP_ZOOM_STEP).det_exp(), None);
        let mut rolled = before;
        rolled.roll_by(100.0 * DEVICE_APP_ROLL_PER_POINT);
        let cases = [
            ("pan", [0.0; 2], [30.0, -20.0], 0.0, 0.0, panned),
            ("orbit", [40.0, 10.0], [0.0; 2], 0.0, 0.0, orbited),
            ("zoom", [0.0; 2], [0.0; 2], 2.0, 0.0, zoomed),
            ("roll", [0.0; 2], [0.0; 2], 0.0, 100.0, rolled),
        ];
        for (what, orbit, pan, zoom, roll, expected) in cases {
            let mut app = self::app();
            assert!(drag(&mut app, &ctx, orbit, pan, zoom, roll), "{what} moved the view");
            assert!(same_view(app.cam, expected, 0.01), "{what}: {:?}, wanted {expected:?}", app.cam);
            assert_eq!(app.space_mouse.device.as_deref(), Some("bridge MAKMOUSE"), "{what}: read as the app's 3D mouse");
        }
        // Positive roll turns the model clockwise: a point on the right moves down.
        let mut app = self::app();
        drag(&mut app, &ctx, [0.0; 2], [0.0; 2], 0.0, 100.0);
        let (right, _, back) = before.basis();
        let (_, up, new_back) = app.cam.basis();
        assert!(new_back.dot(back) > 0.999_999, "the line of sight stays");
        assert!((right * 10.0).dot(up) < -1.0, "clockwise");
        // Zooming in and back out returns where it was.
        let mut app = self::app();
        drag(&mut app, &ctx, [0.0; 2], [0.0; 2], 3.0, 0.0);
        assert!(app.cam.distance < before.distance, "positive steps zoom in");
        drag(&mut app, &ctx, [0.0; 2], [0.0; 2], -3.0, 0.0);
        assert!((app.cam.distance / before.distance - 1.0).abs() < 0.01);
    }

    /// The 3D mouse settings apply to the old messages as to a cap: each one's axis inverted moves the
    /// view the other way, its axis speed and the overall speed scale it, Target camera turns every
    /// motion around, and with the horizon kept level a roll never tilts the horizon.
    #[test]
    fn a_device_apps_drag_like_messages_follow_the_3d_mouse_settings() {
        use crate::prefs::SpaceMouseMotion;
        let ctx = window(true);
        // Each message, and the cap axis it rides on (tx, ty, tz, rx, ry, rz).
        let cases: [(&str, [f64; 2], [f64; 2], f64, f64, usize); 6] = [
            ("pan x", [0.0; 2], [24.0, 0.0], 0.0, 0.0, 0),
            ("zoom", [0.0; 2], [0.0; 2], 1.5, 0.0, 1),
            ("pan y", [0.0; 2], [0.0, 24.0], 0.0, 0.0, 2),
            ("orbit y", [0.0, 12.0], [0.0; 2], 0.0, 0.0, 3),
            ("roll", [0.0; 2], [0.0; 2], 0.0, 40.0, 4),
            ("orbit x", [12.0, 0.0], [0.0; 2], 0.0, 0.0, 5),
        ];
        let moved = |setup: &dyn Fn(&mut SolveApp), orbit: [f64; 2], pan: [f64; 2], zoom: f64, roll: f64| {
            let mut app = self::app();
            setup(&mut app);
            drag(&mut app, &ctx, orbit, pan, zoom, roll);
            app.cam
        };
        let neg = |v: [f64; 2]| v.map(|x| -x);
        let dbl = |v: [f64; 2]| v.map(|x| 2.0 * x);
        for (what, orbit, pan, zoom, roll, axis) in cases {
            let plain = moved(&|_| {}, orbit, pan, zoom, roll);
            assert!(!same_view(plain, app().cam, 1e-3), "{what} moves the view");
            let back = moved(&|_| {}, neg(orbit), neg(pan), -zoom, -roll);
            let inverted = moved(&|app| app.preferences.space_mouse_reverse[axis] = true, orbit, pan, zoom, roll);
            assert!(same_view(inverted, back, 0.01), "{what}: its axis inverted moves it the other way");
            let other_axis = moved(&|app| app.preferences.space_mouse_reverse[(axis + 1) % 6] = true, orbit, pan, zoom, roll);
            assert!(same_view(other_axis, plain, 1e-9), "{what}: another axis inverted leaves it");
            let twice = moved(&|_| {}, dbl(orbit), dbl(pan), 2.0 * zoom, 2.0 * roll);
            let fast_axis = moved(&|app| app.preferences.space_mouse_axis_speed[axis] = 2.0, orbit, pan, zoom, roll);
            assert!(same_view(fast_axis, twice, 0.01), "{what}: its axis speed scales it");
            let fast = moved(&|app| app.preferences.space_mouse_speed = 2.0, orbit, pan, zoom, roll);
            assert!(same_view(fast, twice, 0.01), "{what}: the overall speed scales it");
            let target_camera = moved(&|app| app.preferences.space_mouse_motion = SpaceMouseMotion::TargetCamera, orbit, pan, zoom, roll);
            assert!(same_view(target_camera, back, 0.01), "{what}: Target camera moves the camera that way instead");
        }
        let level = moved(&|app| app.preferences.space_mouse_horizon_lock = true, [0.0; 2], [0.0; 2], 0.0, 40.0);
        assert_eq!(level.roll, 0.0, "the horizon lock keeps the view level");
        let off = moved(&|app| app.preferences.space_mouse_enabled = false, [40.0, 10.0], [30.0, 0.0], 2.0, 40.0);
        assert_eq!(off, app().cam, "Navigate with the 3D mouse off: a device app doesn't move it either");
    }

    #[test]
    fn a_device_app_moves_the_view_only_with_a_document_open_and_the_window_focused() {
        let ctx = window(true);
        let before = app().cam;
        let mut home = app();
        home.home.open = true;
        assert!(!drag(&mut home, &ctx, [40.0, 10.0], [0.0; 2], 0.0, 0.0));
        let mut unfocused = app();
        assert!(!drag(&mut unfocused, &window(false), [40.0, 10.0], [0.0; 2], 0.0, 0.0));
        assert_eq!((home.cam, unfocused.cam), (before, before));
    }

    #[test]
    fn a_device_app_asks_for_standard_views_as_a_3d_mouse_key_does() {
        let ctx = window(true);
        let mut app = self::app();
        app.preferences.navigation.look_at_anim = false;
        assert!(device_app_views(&mut app, &ctx, &["top".to_string()]));
        let mut key = self::app();
        key.preferences.navigation.look_at_anim = false;
        run_button_job(&mut key, &ButtonJob::View("top".into()), egui::Modifiers::NONE, &mut egui::RawInput::default());
        let target = |app: &SolveApp| app.cam_anim.map_or(app.cam, |a| a.to);
        assert_eq!(target(&app), target(&key), "the same view as the key's");
        let mut top = Camera::default();
        top.set_view(solidcraft_viewport::StandardView::Top);
        assert_eq!((target(&app).yaw, target(&app).pitch), (top.yaw, top.pitch));
        // Names it doesn't know are no view, nor is a window without focus.
        let still = app.cam;
        let unknown: Vec<String> = ["TOP", "named view", ""].map(String::from).into();
        assert!(!device_app_views(&mut app, &ctx, &unknown));
        assert!(!device_app_views(&mut app, &window(false), &["front".to_string()]));
        assert_eq!(app.cam, still);
    }

    #[test]
    fn a_flood_of_device_app_motion_stays_within_range() {
        let ctx = window(true);
        let mut app = self::app();
        let hostile = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, f64::MAX, -f64::MAX, 1e12];
        for value in hostile {
            let travel = drag_travel([value, -value], [value, value], value, value, value);
            assert!(travel.iter().all(|t| t.is_finite() && t.abs() <= MAX_CAP_TRAVEL), "{value}: {travel:?}");
            drag(&mut app, &ctx, [value, -value], [value, value], value, value);
            assert!(app.cam.is_valid(), "{value}");
        }
        // However much is queued, it is at most a second of full deflection, handed on no faster
        // than the cap moves.
        let mut queued = CapTravel::default();
        for _ in 0..100 {
            queued.add(drag_travel([1e4, 0.0], [0.0; 2], 0.0, 0.0, 600.0));
        }
        assert_eq!(queued.left()[5], -MAX_CAP_TRAVEL);
        assert_eq!(queued.take_shares(0.016)[5], -1.0);
        assert_eq!(queued.take_shares(0.0), [0.0; 6], "no time takes none");
        assert!((queued.left()[5] + MAX_CAP_TRAVEL - 0.016).abs() < 1e-12);
    }

    /// A device app's `motion` shares read back as the cap's: 1 is full deflection, a share is that
    /// share of the travel past the dead zone, and values past the travel or not numbers are clamped.
    /// A group's push is placed along its own direction, past the round dead zone.
    #[test]
    fn a_device_apps_motion_shares_are_the_caps_deflection() {
        for share in [0.0, 0.25, -0.5, 1.0, -1.0, 0.003] {
            let read = DriverMapping::default().apply(share_axes([share; 6]));
            for value in read.translation.into_iter().chain(read.rotation) {
                // Rounded to a whole raw unit: within half of one of the 330 past the dead zone.
                assert!((value - share).abs() <= 0.5 / 330.0 + 1e-12, "{share} read as {value}");
            }
        }
        assert_eq!(cap_units(1.0), FULL_SCALE);
        assert_eq!(cap_units(5.0), FULL_SCALE, "past full deflection is full deflection");
        assert_eq!(cap_units(f64::NAN), 0);
        assert_eq!(cap_units(-f64::INFINITY), 0);
        // A push under half a raw unit past the dead zone is rest: 0.0008 on three axes is a push
        // of 0.0014, under 0.5 / 330.
        assert!(!share_axes([0.0008; 6]).moving(), "a share too small to see is rest");
        assert!(share_axes([0.001; 6]).moving(), "a push of 0.0017 is seen");
    }

    /// A device app's `motion` moves the view exactly as the same values from a 3D mouse on HID,
    /// read without a driver profile: in both motion models, with an axis inverted and with the horizon
    /// kept level.
    #[test]
    fn a_device_apps_motion_moves_the_view_as_the_same_cap_does() {
        use crate::prefs::SpaceMouseMotion;
        // The raw units `share_axes` gives these shares (each group's push placed along its own
        // direction past the round dead zone), so both paths read the same numbers.
        let shares = [0.5, -0.25, 0.1, 0.4, -0.3, 0.2];
        let cap = Axes { translation: [183, -91, 37], rotation: [147, -110, 73] };
        assert_eq!(share_axes(shares), cap);
        for model in [SpaceMouseMotion::Object, SpaceMouseMotion::TargetCamera] {
            for reverse in [[false; 6], [true, false, false, false, true, false]] {
                for lock in [false, true] {
                    let ctx = window(true);
                    let setup = || {
                        let mut app = app();
                        app.preferences.space_mouse_motion = model;
                        app.preferences.space_mouse_reverse = reverse;
                        app.preferences.space_mouse_horizon_lock = lock;
                        app.preferences.space_mouse_model_pivot = true;
                        app.preferences.nav_bridge_enabled = true;
                        app
                    };
                    let page = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
                    let mut hid = setup();
                    hid.space_mouse.device = Some("hid 046d:c62b".into());
                    let mut from_app = setup();
                    for _ in 0..5 {
                        assert!(frame(&mut hid, &ctx, DriverMapping::object_mode(), cap, 0.016));
                        assert!(cap_shares_frame(&mut from_app, &ctx, bridge_device("Rotatrix"), shares, true, 0.016));
                        crate::navigation::device(&mut from_app, page, crate::navigation::NavCaps::MODEL);
                    }
                    let what = format!("{model:?} reverse {reverse:?} lock {lock}");
                    assert_ne!(hid.cam, app().cam, "{what}: the cap moved the view");
                    assert_eq!(from_app.cam, hid.cam, "{what}");
                    assert_eq!(from_app.viewport.device_pivot, hid.viewport.device_pivot, "{what}: the same Traced point");
                    assert_eq!(from_app.space_mouse.device.as_deref(), Some("bridge Rotatrix"));
                    // Rest from the app lets go of the turning point, as the cap's does.
                    cap_shares_frame(&mut from_app, &ctx, bridge_device("Rotatrix"), [0.0; 6], true, 0.016);
                    assert_eq!(from_app.viewport.device_pivot, None, "{what}");
                }
            }
        }
    }

    /// A device app's keys run the jobs set for them in the Buttons section, as a 3D mouse's do.
    #[test]
    fn a_device_apps_keys_run_their_button_jobs() {
        let mut app = app();
        let ctx = window(true);
        let device = bridge_device("Rotatrix");
        app.preferences.space_mouse_buttons.insert(device.clone(), [(2, ButtonJob::Key(ButtonKey::Esc))].into_iter().collect());
        let seen = |down: ButtonSet, taps: ButtonSet| Buttons { device: Some(device.clone()), down, taps, ..Default::default() };
        press_seen(&mut app, &ctx, seen(ButtonSet::EMPTY, ButtonSet::EMPTY));
        assert_eq!(escapes(&press_seen(&mut app, &ctx, seen(ButtonSet::of(2), ButtonSet::of(2)))), 1, "pressed once");
        assert!(app.space_mouse.seen.contains(2), "the Buttons section lists it");
        assert_eq!(escapes(&press_seen(&mut app, &ctx, seen(ButtonSet::of(2), ButtonSet::EMPTY))), 0, "held, not pressed again");
    }

    #[test]
    fn a_saved_axis_assignment_that_doesnt_drive_each_axis_once_loads_as_the_default() {
        let mut saved = serde_json::to_value(crate::prefs::Prefs::default()).unwrap();
        saved["space_mouse_axis_source"] = serde_json::json!([0, 2, 1, 3, 4, 5]);
        assert_eq!(crate::prefs::lenient(&saved).space_mouse_axis_source, [0, 2, 1, 3, 4, 5]);
        saved["space_mouse_axis_source"] = serde_json::json!([1, 1, 2, 3, 4, 5]);
        assert_eq!(crate::prefs::lenient(&saved).space_mouse_axis_source, SAME_AXES);
        // An older file without it, or one with the wrong length, loads with the default and
        // keeps every other setting.
        saved["space_mouse_speed"] = serde_json::json!(2.0);
        saved.as_object_mut().unwrap().remove("space_mouse_axis_source");
        let older = crate::prefs::lenient(&saved);
        assert_eq!((older.space_mouse_axis_source, older.space_mouse_speed), (SAME_AXES, 2.0));
        saved["space_mouse_axis_source"] = serde_json::json!([0, 1, 2, 3, 4]);
        let short = crate::prefs::lenient(&saved);
        assert_eq!((short.space_mouse_axis_source, short.space_mouse_speed), (SAME_AXES, 2.0));
    }
}
