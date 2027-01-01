//! The Touchpad preset while the touchpad is in use (#22442): with `touchpad_auto_preset` on, a
//! two-finger scroll, pinch or twist switches navigation to the Touchpad preset, and a mouse
//! wheel notch or a middle press switches back to the preset the user chose. Pointer
//! motion alone never switches, since both devices make it. The chosen preset stays the saved
//! one: [`saved_nav`] is what the settings file gets while the Touchpad preset is borrowed.

use crate::SolveApp;
use crate::prefs::TOUCHPAD_NAV;

/// Which device this frame's input came from, when only one device makes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Device {
    Touchpad,
    Mouse,
}

/// The device that made `events`, the last one that tells, or None when nothing tells. `swiping`
/// is whether a bracketed swipe goes on, kept from frame to frame. `browser`: a wheel notch comes in
/// points too, so a point step counts as a swipe only inside the bracket that
/// [`crate::WebWheelGestures`] puts round one.
pub(crate) fn device(events: &[egui::Event], swiping: &mut bool, browser: bool) -> Option<Device> {
    use egui::{Event, MouseWheelSource, MouseWheelUnit, PointerButton, TouchPhase};
    let mut last = None;
    for event in events {
        let device = match event {
            Event::Zoom(_) | Event::Rotate(_) => Some(Device::Touchpad),
            Event::MouseWheel { source: MouseWheelSource::Wheel, .. } => Some(Device::Mouse),
            // A precision touchpad scrolls in points, a wheel in lines (Windows, Wayland). X11 sends
            // both in lines, so a touchpad's scroll counts as the mouse there.
            Event::MouseWheel { source: MouseWheelSource::Unknown, unit: MouseWheelUnit::Line | MouseWheelUnit::Page, .. } => Some(Device::Mouse),
            Event::MouseWheel { source: MouseWheelSource::Unknown, unit: MouseWheelUnit::Point, phase, .. } => match phase {
                TouchPhase::Start => {
                    *swiping = true;
                    Some(Device::Touchpad)
                }
                TouchPhase::Move if browser && !*swiping => Some(Device::Mouse),
                TouchPhase::Move => Some(Device::Touchpad),
                TouchPhase::End | TouchPhase::Cancel => {
                    *swiping = false;
                    None
                }
            },
            Event::MouseWheel { .. } => Some(Device::Touchpad),
            // A touchpad's two-finger click is a right press too, so only the middle button tells.
            Event::PointerButton { button: PointerButton::Middle, pressed: true, .. } => Some(Device::Mouse),
            _ => None,
        };
        last = device.or(last);
    }
    last
}

/// Whether a button is held from an earlier frame: a press in this frame starts a drag, it isn't
/// in one.
pub(crate) fn held(pointer: &egui::PointerState) -> bool {
    egui::PointerButton::ALL.into_iter().any(|button| pointer.button_down(button) && !pointer.button_pressed(button))
}

/// Follows the device in use; called once a frame before navigation reads the preset. A choice
/// made in Preferences, turning the setting off, or a scripted press ends a borrowed Touchpad
/// preset. While the Preferences dialog is open nothing switches, so it shows what it saves, and
/// nothing switches in the middle of a drag (`held`: a button held from an earlier frame).
pub(crate) fn follow(app: &mut SolveApp, device: Option<Device>, held: bool) {
    if app.touchpad_borrowed.is_some() && app.preferences.navigation.nav != TOUCHPAD_NAV {
        app.touchpad_borrowed = None;
    }
    if !app.preferences.navigation.touchpad_auto_preset || app.synthetic_press {
        if let Some(chosen) = app.touchpad_borrowed.take() {
            app.preferences.navigation.nav = chosen;
        }
        return;
    }
    if held || app.prefs_window.shell.snapshot().is_some() {
        return;
    }
    match device {
        Some(Device::Touchpad) if app.preferences.navigation.nav != TOUCHPAD_NAV => {
            app.touchpad_borrowed = Some(std::mem::replace(&mut app.preferences.navigation.nav, TOUCHPAD_NAV.into()));
        }
        Some(Device::Mouse) => {
            if let Some(chosen) = app.touchpad_borrowed.take() {
                app.preferences.navigation.nav = chosen;
            }
        }
        _ => {}
    }
}

/// The preset the settings file keeps: the chosen one while the Touchpad preset is borrowed.
pub(crate) fn saved_nav(app: &SolveApp) -> Option<&str> {
    app.touchpad_borrowed.as_deref().filter(|_| app.preferences.navigation.nav == TOUCHPAD_NAV)
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, PointerButton, TouchPhase, pos2, vec2};

    fn app() -> SolveApp {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        app.preferences.navigation.nav = "fusion".into();
        app.preferences.navigation.touchpad_auto_preset = true;
        app
    }

    fn wheel(unit: MouseWheelUnit, source: MouseWheelSource) -> Event {
        Event::MouseWheel { unit, delta: vec2(0.0, -3.0), phase: TouchPhase::Move, source, modifiers: Modifiers::NONE }
    }

    fn press(button: PointerButton) -> Event {
        Event::PointerButton { pos: pos2(400.0, 300.0), button, pressed: true, modifiers: Modifiers::NONE }
    }

    /// One frame of `logic` with `events`, the way the window delivers them.
    fn frame(app: &mut SolveApp, ctx: &egui::Context, events: Vec<Event>) {
        let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| app.logic(ui.ctx()));
        out.textures_delta.clear();
    }

    fn saved_nav_in_file(app: &SolveApp) -> String {
        let saved: serde_json::Value = serde_json::from_str(&app.prefs()).unwrap_or_default();
        saved["preferences"]["nav"].as_str().unwrap_or_default().to_owned()
    }

    /// The device of one frame's `events` on the desktop.
    fn device(events: &[Event]) -> Option<Device> {
        super::device(events, &mut false, false)
    }

    /// In a browser a wheel notch comes in points as a touchpad's scroll does. The rule that tells
    /// them apart for zooming tells them apart here: a step of 40 points or more is a notch, a
    /// smaller one starts a swipe, and bigger steps in that swipe still belong to it.
    #[test]
    fn a_browsers_wheel_notch_is_the_mouse_and_a_small_step_the_touchpad() {
        use crate::prefs::BrowserScrollWheel::{AlwaysZoom, Automatic};
        let run = |mut gestures: crate::WebWheelGestures, browser: bool, mode, steps: &[(f64, f32)]| {
            let mut swiping = false;
            let mut seen = Vec::new();
            for &(time, y) in steps {
                let delta = vec2(0.0, y);
                let (unit, source) = (MouseWheelUnit::Point, MouseWheelSource::Unknown);
                let event = Event::MouseWheel { unit, delta, phase: TouchPhase::Move, source, modifiers: Modifiers::NONE };
                let mut raw = egui::RawInput { events: vec![event], ..Default::default() };
                gestures.update(&mut raw, time, mode);
                seen.push(super::device(&raw.events, &mut swiping, browser).unwrap());
            }
            seen
        };
        use Device::{Mouse, Touchpad};
        let web = crate::WebWheelGestures::default;
        assert_eq!(run(web(), true, Automatic, &[(1.0, 100.0), (1.05, -100.0)]), [Mouse, Mouse]);
        assert_eq!(run(web(), true, Automatic, &[(1.0, 4.0), (1.05, 90.0)]), [Touchpad, Touchpad], "one swipe");
        assert_eq!(run(web(), true, Automatic, &[(1.0, 4.0), (2.0, 100.0)]), [Touchpad, Mouse], "the swipe is over");
        assert_eq!(run(web(), true, AlwaysZoom, &[(1.0, 4.0)]), [Mouse], "a wheel that scrolls smoothly");
        // Windows sends points for the touchpad only.
        let windows = crate::WebWheelGestures::every_point_swipes;
        assert_eq!(run(windows(), false, Automatic, &[(1.0, 100.0), (1.05, 4.0), (2.0, 400.0)]), [Touchpad; 3]);
    }

    #[test]
    fn a_middle_press_during_a_left_drag_switches_nothing() {
        let mut app = app();
        let ctx = egui::Context::default();
        frame(&mut app, &ctx, vec![wheel(MouseWheelUnit::Point, MouseWheelSource::Unknown)]);
        frame(&mut app, &ctx, vec![Event::PointerMoved(pos2(400.0, 300.0)), press(PointerButton::Primary)]);
        frame(&mut app, &ctx, vec![press(PointerButton::Middle)]);
        assert_eq!(app.preferences.navigation.nav, TOUCHPAD_NAV, "the left button is still held");
        let release = |button| Event::PointerButton { pos: pos2(400.0, 300.0), button, pressed: false, modifiers: Modifiers::NONE };
        frame(&mut app, &ctx, vec![release(PointerButton::Primary), release(PointerButton::Middle)]);
        frame(&mut app, &ctx, vec![press(PointerButton::Middle)]);
        assert_eq!(app.preferences.navigation.nav, "fusion");
    }

    #[test]
    fn only_input_one_device_makes_tells_which_device_is_in_use() {
        use MouseWheelSource::{Momentum, Trackpad, Unknown, Wheel};
        assert_eq!(device(&[Event::Zoom(1.1)]), Some(Device::Touchpad));
        assert_eq!(device(&[Event::Rotate(0.1)]), Some(Device::Touchpad));
        assert_eq!(device(&[wheel(MouseWheelUnit::Point, Unknown)]), Some(Device::Touchpad));
        assert_eq!(device(&[wheel(MouseWheelUnit::Point, Trackpad)]), Some(Device::Touchpad));
        assert_eq!(device(&[wheel(MouseWheelUnit::Point, Momentum)]), Some(Device::Touchpad));
        assert_eq!(device(&[wheel(MouseWheelUnit::Line, Unknown)]), Some(Device::Mouse));
        assert_eq!(device(&[wheel(MouseWheelUnit::Point, Wheel)]), Some(Device::Mouse));
        assert_eq!(device(&[press(PointerButton::Middle)]), Some(Device::Mouse));
        // A touchpad clicks with the primary and secondary buttons too, and both devices move.
        assert_eq!(device(&[press(PointerButton::Primary), press(PointerButton::Secondary)]), None);
        assert_eq!(device(&[Event::PointerMoved(pos2(10.0, 10.0))]), None);
        assert_eq!(device(&[Event::Zoom(1.1), press(PointerButton::Middle)]), Some(Device::Mouse), "the last one tells");
    }

    #[test]
    fn the_touchpad_borrows_its_preset_and_the_mouse_gives_the_chosen_one_back_unsaved() {
        let mut app = app();
        let ctx = egui::Context::default();
        frame(&mut app, &ctx, vec![wheel(MouseWheelUnit::Point, MouseWheelSource::Unknown)]);
        assert_eq!(app.preferences.navigation.nav, TOUCHPAD_NAV);
        assert_eq!(saved_nav_in_file(&app), "fusion", "the borrowed preset is never written");
        frame(&mut app, &ctx, vec![Event::PointerMoved(pos2(50.0, 50.0))]);
        assert_eq!(app.preferences.navigation.nav, TOUCHPAD_NAV, "motion alone keeps it");
        frame(&mut app, &ctx, vec![wheel(MouseWheelUnit::Line, MouseWheelSource::Unknown)]);
        assert_eq!(app.preferences.navigation.nav, "fusion");
        assert_eq!(saved_nav_in_file(&app), "fusion");
    }

    #[test]
    fn off_or_mid_drag_or_a_new_choice_the_preset_stays_as_chosen() {
        let mut app = app();
        app.preferences.navigation.touchpad_auto_preset = false;
        follow(&mut app, Some(Device::Touchpad), false);
        assert_eq!(app.preferences.navigation.nav, "fusion", "off by default and when off");
        app.preferences.navigation.touchpad_auto_preset = true;
        follow(&mut app, Some(Device::Touchpad), true);
        assert_eq!(app.preferences.navigation.nav, "fusion", "never in the middle of a drag");
        follow(&mut app, Some(Device::Touchpad), false);
        assert_eq!(app.preferences.navigation.nav, TOUCHPAD_NAV);
        // A preset chosen in Preferences while the touchpad's is borrowed is the new choice.
        app.preferences.navigation.nav = "blender".into();
        follow(&mut app, Some(Device::Mouse), false);
        assert_eq!(app.preferences.navigation.nav, "blender");
        assert_eq!(saved_nav(&app), None);
        // Turning the setting off gives the chosen preset back at once.
        follow(&mut app, Some(Device::Touchpad), false);
        app.preferences.navigation.touchpad_auto_preset = false;
        follow(&mut app, None, false);
        assert_eq!(app.preferences.navigation.nav, "blender");
        // A wheel notch in the middle of a drag waits for the drag to end.
        app.preferences.navigation.touchpad_auto_preset = true;
        follow(&mut app, Some(Device::Touchpad), false);
        follow(&mut app, Some(Device::Mouse), true);
        assert_eq!(app.preferences.navigation.nav, TOUCHPAD_NAV, "never in the middle of a drag, either way");
        follow(&mut app, Some(Device::Mouse), false);
        assert_eq!(app.preferences.navigation.nav, "blender");
        // Someone who chose the Touchpad preset keeps it whatever the mouse does.
        app.preferences.navigation.nav = TOUCHPAD_NAV.into();
        follow(&mut app, Some(Device::Mouse), false);
        assert_eq!(app.preferences.navigation.nav, TOUCHPAD_NAV);
    }

    #[test]
    fn a_borrow_never_reaches_the_file_through_the_preferences_dialog_or_outlives_a_load() {
        let mut app = app();
        follow(&mut app, Some(Device::Touchpad), false);
        // Preferences opened while borrowed: its held snapshot has the borrowed preset.
        crate::prefs::open_at(&mut app, crate::prefs::PAGE_NAVIGATION);
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| crate::prefs::show(&mut app, ui.ctx()));
        out.textures_delta.clear();
        assert!(app.prefs_window.shell.snapshot().is_some(), "the dialog holds a snapshot");
        assert_eq!(saved_nav_in_file(&app), "fusion");
        // Loading settings that choose Touchpad ends the borrow: the loaded choice is kept.
        let mut loaded: serde_json::Value = serde_json::from_str(&app.prefs()).unwrap_or_default();
        loaded["preferences"]["nav"] = TOUCHPAD_NAV.into();
        loaded["preferences"]["touchpad_auto_preset"] = false.into();
        app.load_prefs(&loaded.to_string());
        follow(&mut app, None, false);
        assert_eq!(app.preferences.navigation.nav, TOUCHPAD_NAV);
        assert_eq!(saved_nav(&app), None);
    }

    /// What the dialog found is what Cancel goes back to, so it must hold the preset the user
    /// chose, never the one the touchpad borrowed: a preset picked in the dialog ends the borrow,
    /// and a snapshot of the borrowed preset would leave the app on a preset nobody chose, with
    /// nothing left to give the chosen one back.
    #[test]
    fn cancelling_the_preferences_dialog_gives_back_the_chosen_preset_not_the_borrowed_one() {
        use crate::prefs_window::Host;
        let mut app = app();
        follow(&mut app, Some(Device::Touchpad), false);
        assert_eq!(app.preferences.navigation.nav, TOUCHPAD_NAV, "the touchpad has the preset borrowed");
        crate::prefs::open_at(&mut app, crate::prefs::PAGE_NAVIGATION);
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| crate::prefs::show(&mut app, ui.ctx()));
        out.textures_delta.clear();
        let found = app.prefs_window.shell.snapshot().cloned().expect("the dialog holds what it found");
        assert!(!crate::prefs_window::apply_pending(&app), "a borrow is not a change the dialog has to apply");
        // A Cancel with nothing edited changes nothing the user sees: the viewport keeps navigating
        // by touchpad and the file keeps the chosen preset.
        Host::restore(&mut app, &found).expect("the settings go back");
        assert_eq!(app.preferences.navigation.nav, TOUCHPAD_NAV, "the borrow outlives a Cancel that changed nothing");
        assert_eq!(saved_nav_in_file(&app), "fusion");
        // A preset picked in the dialog is a choice: the borrow ends and the dialog sees a change.
        app.preferences.navigation.nav = "blender".into();
        follow(&mut app, Some(Device::Mouse), false);
        assert_eq!(app.preferences.navigation.nav, "blender");
        assert_eq!(saved_nav(&app), None, "the borrow is over");
        assert_eq!(saved_nav_in_file(&app), "fusion", "a change the dialog has not applied never reaches the file");
        assert!(crate::prefs_window::apply_pending(&app), "a preset chosen in the dialog is a change");
        // Cancel goes back to the preset chosen before the dialog opened, not to the borrowed one:
        // the borrowed one would leave the app on a preset nobody chose, with nothing to give the
        // chosen one back.
        Host::restore(&mut app, &found).expect("the settings go back");
        assert_eq!(app.preferences.navigation.nav, "fusion", "Cancel gives back the chosen preset");
        assert_eq!(saved_nav_in_file(&app), "fusion");
    }

    /// Apply makes the preset chosen in the dialog the state a later Cancel goes back to: the file
    /// gets the choice, and the snapshot Apply takes holds it rather than anything the touchpad
    /// borrowed, so the dialog has nothing left to apply and a Cancel keeps the choice.
    #[test]
    fn applying_a_preset_chosen_in_the_dialog_is_what_a_later_cancel_goes_back_to() {
        let mut app = app();
        follow(&mut app, Some(Device::Touchpad), false);
        assert_eq!(app.preferences.navigation.nav, TOUCHPAD_NAV, "the touchpad has the preset borrowed");
        crate::prefs::open_at(&mut app, crate::prefs::PAGE_NAVIGATION);
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| crate::prefs::show(&mut app, ui.ctx()));
        out.textures_delta.clear();
        // A preset picked in the dialog is a choice: the borrow ends, and the dialog sees a change.
        app.preferences.navigation.nav = "blender".into();
        follow(&mut app, Some(Device::Mouse), false);
        assert_eq!(app.preferences.navigation.nav, "blender");
        assert_eq!(saved_nav_in_file(&app), "fusion", "a change the dialog has not applied never reaches the file");
        assert!(crate::prefs_window::apply_pending(&app), "a preset chosen in the dialog is a change");
        // Apply, the way the dialog's footer button does it: the chosen preset is written and the
        // settings as they are now become what Cancel goes back to.
        crate::prefs_window::press(&mut app, crate::prefs::WINDOW_PAGES, crate::prefs_window::Button::Apply)
            .expect("Apply commits the chosen preset");
        assert_eq!(saved_nav_in_file(&app), "blender", "Apply writes the chosen preset");
        assert!(!crate::prefs_window::apply_pending(&app), "Apply leaves nothing to apply");
        // Cancel after Apply goes back to the applied choice, not to the preset the touchpad had
        // borrowed before it: the choice ended that borrow, so nothing puts the borrowed one back.
        crate::prefs_window::press(&mut app, crate::prefs::WINDOW_PAGES, crate::prefs_window::Button::Cancel).expect("Cancel goes back");
        assert_eq!(app.preferences.navigation.nav, "blender", "Cancel keeps the applied choice");
        assert_eq!(saved_nav_in_file(&app), "blender", "the file keeps the applied choice");
        assert!(!app.prefs_window.shell.open, "Cancel closes the dialog");
    }
}
