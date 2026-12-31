//! The Navigation page of Preferences: the mouse mapping, Orbit around, the orbit style, the wheel
//! and trackpad settings and the view settings. The page reads and writes the host's
//! [`NavigationSettings`] through [`PrefsHost`]; it publishes its controls to the widget registry
//! like every kit page.
use crate::prefs_navigation::*;
use crate::{BackingTooltipExt as _, NavigatorAxis, settings_search, view_compass};
use egui::{Rect, Ui};
use solidcraft_theme::Tokens;
use solidcraft_ui_registry as registry;

/// What the Navigation page needs from its host: the settings, read and written as a whole, and
/// the parts of the page the host draws itself.
pub trait PrefsHost {
    /// The settings as they are now.
    fn navigation(&self) -> NavigationSettings;
    /// Replaces the settings with `settings` (the page calls this only when a control changed them).
    fn set_navigation(&mut self, settings: NavigationSettings);
    /// A tag drawn at the page heading, if the host has one.
    fn heading_tag(&self) -> Option<fn(&mut Ui)> {
        None
    }
    /// Rows the host draws in the Mouse section, below the mapping's bindings (SolidCraft's mouse
    /// gestures). They edit `settings`, the page's draft, so the host's edits and the kit
    /// controls' reach the host in the one write at the end of the frame.
    fn mouse_gesture_rows(&mut self, _settings: &mut NavigationSettings, _ui: &mut Ui) {}
    /// Whether the host has an editor for the radial context menu's tools: the page then shows
    /// Customize beside the menu's switch.
    fn has_radial_menu_editor(&self) -> bool {
        false
    }
    /// Customize was clicked: the host opens its editor.
    fn open_radial_menu_editor(&mut self) {}
    /// Rows the host draws at the end of the Orbit style section, below the keys that change an
    /// orbit drag (SolidCraft's Keep level key, which its command shortcuts can take).
    fn orbit_key_rows(&mut self, _ui: &mut Ui) {}
    /// Whether the platform the host runs on can deliver what `option` needs. An option it can't is
    /// not drawn, so nobody turns on a setting that silently does nothing; the saved value is kept.
    fn platform_delivers(&self, _option: PlatformOption) -> bool {
        true
    }
    /// The Custom navigator is chosen but has no body yet: the page says how to choose one.
    fn custom_navigator_needs_body(&self) -> bool {
        false
    }
    /// The label of the host's row in [`PrefsHost::wheel_rows`], so that the rows beside it line up.
    fn wheel_row_label(&self) -> Option<&'static str> {
        None
    }
    /// Rows the host draws below the wheel's zoom speed, in the same form (SolidCraft's Scroll
    /// wheel choice).
    fn wheel_rows(&mut self, _ui: &mut Ui) {}
}

/// A setting the page draws only where the platform delivers it ([`PrefsHost::platform_delivers`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlatformOption {
    /// A two-finger twist on the trackpad.
    TrackpadTwist,
    /// Moving the pointer to the other edge of the screen during an orbit drag.
    CursorWarp,
}

/// Restore Defaults for the Navigation page.
pub fn navigation_defaults<H: PrefsHost>(host: &mut H) {
    host.set_navigation(NavigationSettings::default());
}

/// Draws the Navigation page. The settings are read once, edited on a copy, and written back only
/// when the copy differs, so the host sees one change per frame at most.
pub fn navigation_page<H: PrefsHost>(ui: &mut Ui, host: &mut H) {
    let before = host.navigation();
    let mut s = before.clone();
    let t = Tokens::get();
    crate::settings_page(ui, |ui| {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        crate::settings_heading_with_tag(ui, text("prefs.navigation"), text("prefs.structure.navigation_note"), host.heading_tag());
        mouse(&mut s, host, ui, &t);
        orbit(&mut s, host, ui, &t);
        wheel(&mut s, host, ui, &t);
        view(&mut s, host, ui, &t);
    });
    if s != before {
        host.set_navigation(s);
    }
}

/// The page's words: the catalogue's text for an id.
fn text(id: &str) -> &str {
    solidcraft_ui_text::tr_by_id(id)
}

/// The legend follows the mapping, the buttons the user chose, ring ownership, wheel anchor and
/// right-orbit switch.
pub fn mapping_rows(s: &NavigationSettings) -> Vec<(Vec<String>, String)> {
    let chosen = |button: NavButton| nav_choice(s, button);
    let row = |button: NavButton, keys: NavKeys, mode: NavMode| {
        let button = button_label(button);
        let mut names = Vec::new();
        if keys.shift {
            names.push(text("prefs.shift").to_owned());
        }
        if keys.ctrl {
            names.push("Ctrl/Cmd".to_owned());
        }
        if keys.alt {
            names.push("Alt/Option".to_owned());
        }
        names.push(button);
        (names, text(mode_id(mode)).to_owned())
    };
    let mut gestures: Vec<_> = nav_preset(&s.nav)
        .bindings
        .iter()
        .filter(|binding| chosen(binding.button).is_none())
        .filter(|binding| !(s.gestures_active() && binding.button == NavButton::Right))
        .filter(|binding| s.right_drag_orbits || !(binding.button == NavButton::Right && binding.mode == NavMode::Orbit))
        .map(|binding| row(binding.button, binding.keys, binding.mode))
        .collect();
    // The preset's two-button drags (NX: middle + right pans, middle + left zooms, #22063).
    if chosen(NavButton::Middle).is_none() {
        gestures.extend(nav_preset(&s.nav).chords.iter().map(|(other, mode)| {
            let (mut names, action) = row(NavButton::Middle, NavKeys::default(), *mode);
            names.push(button_label(*other));
            (names, action)
        }));
        // CATIA: tapping that second button with the middle one still down switches the drag
        // (#14589).
        if let Some(mode) = nav_preset(&s.nav).chord_release {
            let (mut names, action) = row(NavButton::Middle, NavKeys::default(), mode);
            names.extend([text("nav.chord.side").to_owned(), text("nav.chord.tap").to_owned()]);
            gestures.push((names, action));
        }
    }
    gestures.extend(NavButton::ALL.into_iter().chain(NavButton::mapped_numbered(s)).filter_map(|button| {
        let choice = chosen(button)?;
        Some(row(button, choice.keys, choice.mode?))
    }));
    gestures.extend([
        (vec![text("prefs.wheel").to_owned()], text(if s.zoom_to_cursor { "prefs.zoom_toward_cursor" } else { "prefs.gesture_zoom" }).to_owned()),
        (vec![text("prefs.left_click").to_owned()], text("prefs.select").to_owned()),
        (
            vec![text("prefs.right_click").to_owned()],
            text(if s.mouse_gestures.enabled && s.nav == MOUSE_MODE { "prefs.context_menu_ring" } else { "prefs.context_menu" }).to_owned(),
        ),
    ]);
    if s.nav == TOUCHPAD_NAV {
        gestures.extend([
            (vec![text("prefs.shift").to_owned()], text("prefs.gesture_pan").to_owned()),
            (vec!["Alt/Option".to_owned()], text("prefs.gesture_orbit").to_owned()),
        ]);
    }
    gestures
}

/// The message id of what a drag does.
fn mode_id(mode: NavMode) -> &'static str {
    match mode {
        NavMode::Orbit => "prefs.gesture_orbit",
        NavMode::Pan => "prefs.gesture_pan",
        NavMode::Zoom => "prefs.gesture_zoom",
    }
}

/// A mouse button's name, as the page and its legend show it.
pub fn button_label(button: NavButton) -> String {
    let id = match button {
        NavButton::Left => "prefs.button_left",
        NavButton::Middle => "prefs.button_middle",
        NavButton::Right => "prefs.button_right",
        NavButton::Extra1 => "nav.buttons.extra1",
        NavButton::Extra2 => "nav.buttons.extra2",
        NavButton::Numbered(n) => return solidcraft_ui_text::format("nav.buttons.numbered", &[("number", &n.to_string())]),
    };
    text(id).to_owned()
}

/// The held keys a choice needs, as the button table's second drop-down shows them.
fn key_label(keys: NavKeys) -> String {
    let mut parts = Vec::new();
    if keys.shift {
        parts.push(text("prefs.shift"));
    }
    if keys.ctrl {
        parts.push("Ctrl/Cmd");
    }
    if keys.alt {
        parts.push("Alt/Option");
    }
    if parts.is_empty() { text("nav.buttons.no_key").to_owned() } else { parts.join("+") }
}

/// Whether this platform is a Mac, for the labels that name Cmd.
fn is_mac(ui: &Ui) -> bool {
    matches!(ui.ctx().os(), egui::os::OperatingSystem::Mac | egui::os::OperatingSystem::IOS)
}

/// A checkbox with the help the page gives it on hover (if any), published under `target` (if any).
fn check(ui: &mut Ui, label: &str, value: &mut bool, help: Option<&str>, target: Option<&str>) {
    let response = crate::checkbox(ui, label, value);
    let response = match help {
        Some(help) => response.backing_on_hover_text(help),
        None => response,
    };
    if let Some(target) = target {
        registry::publish_target(target, response.rect);
    }
}

fn mouse(s: &mut NavigationSettings, host: &mut impl PrefsHost, ui: &mut Ui, t: &Tokens) {
    crate::settings_section(ui, "mouse", text("prefs.mouse_heading"), |ui| {
        let help = if s.nav == TOUCHPAD_NAV {
            text("nav.touchpad.help").to_owned()
        } else if !s.free_orbit && s.nav != OPENSCAD_NAV {
            format!("{} {}", text("prefs.extra_navigation"), text("prefs.orbit_snap"))
        } else {
            text("prefs.extra_navigation").to_owned()
        };
        let gestures = mapping_rows(s);
        crate::settings_mouse_mapping(ui, &gestures, |ui| {
            let width = crate::ContentWidth::label(ui, text("prefs.mouse_mapping")) + t.space_16 + t.space_4;
            crate::settings_form(ui, width, |ui| {
                crate::settings_row_help(ui, text("prefs.mouse_mapping"), &help, |ui| {
                    let width = NAV_PRESETS
                        .iter()
                        .map(|preset| crate::ContentWidth::dropdown(ui, &[preset.translated_label()]))
                        .fold(t.space_24 * 9.0 + t.space_4, f32::max);
                    crate::settings_control_width(ui, width, |ui| {
                        let response = crate::dropdown_menu(ui, "pref_nav", nav_preset(&s.nav).translated_label(), |ui| {
                            for preset in NAV_PRESETS {
                                if crate::list_picker(ui, preset.id, preset.translated_label(), s.nav == preset.id)
                                    .backing_on_hover_text(preset.translated_help())
                                    .clicked()
                                {
                                    s.choose_preset(preset);
                                }
                            }
                        });
                        registry::publish_target("dialog:Pan, zoom, orbit", response.rect);
                        registry::publish_target("prefs:nav", response.rect);
                        response.backing_on_hover_text(nav_preset(&s.nav).translated_help());
                    });
                });
            });
        });
        check(
            ui,
            text("nav.touchpad_auto.label"),
            &mut s.touchpad_auto_preset,
            Some(text("nav.touchpad_auto.help")),
            Some("prefs:touchpad_auto_preset"),
        );
        if s.nav == "catia" {
            check(
                ui,
                text("nav.catia_edge_roll.label"),
                &mut s.catia_edge_roll,
                Some(text("nav.catia_edge_roll.help")),
                Some("prefs:catia_edge_roll"),
            );
        } else if s.nav == "freecad" {
            check(
                ui,
                text("nav.catia_edge_roll.label"),
                &mut s.freecad_edge_roll,
                Some(text("nav.catia_edge_roll.help")),
                Some("prefs:freecad_edge_roll"),
            );
        }
        if s.nav == "maya" {
            let axis = crate::checkbox(ui, text("nav.zoom_drag_horizontal.label"), &mut s.maya_horizontal_zoom)
                .backing_on_hover_text(text("nav.maya_horizontal_zoom.help"));
            registry::publish_target("prefs:maya_horizontal_zoom", axis.rect);
        }
        if nav_preset(&s.nav).bindings.iter().any(|b| b.button == NavButton::Right && b.mode == NavMode::Orbit) {
            check(
                ui,
                text("nav.right_drag_orbits.label"),
                &mut s.right_drag_orbits,
                Some(text("nav.right_drag_orbits.disabled_help")),
                Some("prefs:right_drag_orbits"),
            );
        }
        check(
            ui,
            text("nav.drag_keeps_mode.label"),
            &mut s.nav_drag_keeps_mode,
            Some(text("nav.drag_keeps_mode.help")),
            Some("prefs:nav_drag_keeps_mode"),
        );
        check(
            ui,
            text("nav.prefer_option_drag_rotation.label"),
            &mut s.prefer_option_drag_rotation,
            Some(text("nav.prefer_option_drag_rotation.help")),
            Some("prefs:prefer_option_drag_rotation"),
        );
        if host.platform_delivers(PlatformOption::CursorWarp) {
            check(
                ui,
                text("nav.orbit_cursor_wrap.label"),
                &mut s.orbit_cursor_wrap,
                Some(text("nav.orbit_cursor_wrap.help")),
                Some("prefs:orbit_cursor_wrap"),
            );
        }
        check(
            ui,
            text("nav.upright_orbit_unrolls.label"),
            &mut s.upright_orbit_unrolls,
            Some(text("nav.upright_orbit_unrolls.help")),
            Some("prefs:upright_orbit_unrolls"),
        );
        check(
            ui,
            text("nav.mark_orbit_point.label"),
            &mut s.mark_orbit_point,
            Some(text("nav.mark_orbit_point.help")),
            Some("prefs:mark_orbit_point"),
        );
        radial_menu(s, host, ui);
        check(
            ui,
            text("prefs.quick_menu_after_selection"),
            &mut s.quick_menu_after_selection,
            Some(text("prefs.quick_menu_after_selection_tip")),
            None,
        );
        let label = text("prefs.middle_double_click");
        let width = crate::ContentWidth::label(ui, label);
        crate::settings_form(ui, width, |ui| {
            crate::row(ui, label, |ui| {
                let current = MiddleDoubleClick::of_id(&s.middle_double_click);
                crate::settings_control_width(ui, t.space_24 * 9.0 + t.space_4, |ui| {
                    let response = crate::dropdown_menu(ui, "pref_middle_double_click", solidcraft_ui_text::tr_label(current.label()), |ui| {
                        for (mode, id, label) in MiddleDoubleClick::ALL {
                            if crate::list_picker(ui, id, solidcraft_ui_text::tr_label(label), current == mode).clicked() {
                                s.middle_double_click = id.into();
                            }
                        }
                    });
                    registry::publish_target("prefs:middle_double_click", response.rect);
                    response.backing_on_hover_text(solidcraft_ui_text::tr_label(
                        "Double-clicking the middle button in the view: Home (the home view, framing what is shown), Fit (frame what is shown, keeping the orientation) or nothing",
                    ));
                });
            });
        });
        button_rows(s, ui);
        host.mouse_gesture_rows(s, ui);
    });
}

/// The radial context menu's switch and, where the host has an editor for its tools, Customize.
fn radial_menu(s: &mut NavigationSettings, host: &mut impl PrefsHost, ui: &mut Ui) {
    let (label, help) = (tr_label("Radial context menu"), text("prefs.navigation.radial_help"));
    if !host.has_radial_menu_editor() {
        crate::checkbox(ui, &label, &mut s.radial_context_menu).backing_on_hover_text(help);
        return;
    }
    let customize = text("radial.customize");
    if settings_search::visible(ui, &[&label, customize]) {
        settings_search::push_passthrough(ui);
        ui.horizontal_wrapped(|ui| {
            crate::checkbox(ui, &label, &mut s.radial_context_menu).backing_on_hover_text(help);
            let button = crate::button(ui, customize, crate::Button::Normal);
            registry::publish_target("prefs:radial_customize", button.rect);
            if button.clicked() {
                host.open_radial_menu_editor();
            }
        });
        settings_search::pop_passthrough(ui);
    }
}

/// The Orbit around pictures, `key` naming their targets (`prefs:<key>:<option>`).
fn orbit_around_choices(around: &mut OrbitAround, ui: &mut Ui, t: &Tokens, key: &str, label: &str) {
    const ORDER: [OrbitAround; 4] = [OrbitAround::Origin, OrbitAround::ViewCentre, OrbitAround::Cursor, OrbitAround::Traced];
    let options = [
        crate::PictureChoice { key: "Origin", label: text("ui.origin"), figure: crate::paint_orbit_origin },
        crate::PictureChoice { key: "View center", label: text("ui.view_centre"), figure: crate::paint_orbit_centre },
        crate::PictureChoice { key: "Under the cursor", label: text("prefs.under_cursor"), figure: crate::paint_orbit_cursor },
        crate::PictureChoice { key: "Traced", label: text("ui.3d_mouse_orbit_traced"), figure: crate::paint_orbit_traced },
    ];
    let selected = ORDER.iter().position(|a| a == around).unwrap_or(1);
    let size = crate::PictureChoiceSize { width: t.space_24 * 8.0 + t.space_4, aspect: 120.0 / 64.0, caption: false };
    if let Some(chosen) = crate::settings_picture_choices_sized(ui, key, label, &options, selected, true, size).and_then(|i| ORDER.get(i)) {
        *around = *chosen;
    }
    // `prefs:option:<label>` names the Orbit around picker, not the 3D mouse's copy below it.
    if key == "orbit_around" {
        for option in &options {
            if let Some(rect) = registry::rect_of(&format!("prefs:orbit_around:{}", option.key)) {
                registry::publish_target(&format!("prefs:option:{}", option.label), rect);
            }
        }
    }
}

fn orbit(s: &mut NavigationSettings, host: &mut impl PrefsHost, ui: &mut Ui, t: &Tokens) {
    crate::settings_section(ui, "orbit_pivot", text("ui.orbit_around"), |ui| {
        orbit_around_choices(&mut s.orbit_around, ui, t, "orbit_around", text("ui.orbit_around"));
        check(
            ui,
            text("nav.orbit_around_selection.label"),
            &mut s.orbit_around_selection,
            Some(text("nav.orbit_around_selection.help")),
            Some("prefs:orbit_around_selection"),
        );
        ui.add_enabled_ui(s.orbit_around_selection, |ui| {
            check(
                ui,
                text("nav.orbit_keep_selection_centre.label"),
                &mut s.orbit_keep_selection_centre,
                Some(text("nav.orbit_keep_selection_centre.help")),
                Some("prefs:orbit_keep_selection_centre"),
            );
        });
        check(
            ui,
            text("nav.space_mouse_orbit_differs.label"),
            &mut s.space_mouse_orbit_differs,
            Some(text("nav.space_mouse_orbit_differs.help")),
            Some("prefs:space_mouse_orbit_differs"),
        );
        if s.space_mouse_orbit_differs {
            orbit_around_choices(&mut s.space_mouse_orbit_around, ui, t, "space_mouse_orbit_around", text("ui.3d_mouse_section"));
        }
    });
    crate::settings_section(ui, "orbit_style", text("prefs.navigation.orbit_style"), |ui| {
        let label = text("ui.orbit");
        let help = text("nav.free_orbit.snap_help");
        let width = crate::ContentWidth::label(ui, label) + t.space_16 + t.space_4;
        crate::settings_form(ui, width, |ui| {
            crate::settings_row_help(ui, label, help, |ui| {
                let options = [solidcraft_ui_text::tr("prefs.navigation.turntable"), solidcraft_ui_text::tr("prefs.navigation.free")];
                settings_search::note_choices(ui, &options);
                let mut selected = usize::from(s.free_orbit);
                let response = ui.scope(|ui| {
                    crate::segmented(
                        ui,
                        &mut selected,
                        &options,
                        crate::Segments { intrinsic: true, targets: &["prefs:turntable", "prefs:free_orbit"], ..Default::default() },
                    )
                });
                if response.inner {
                    s.free_orbit = selected == 1;
                }
                if !settings_search::texts_hit(ui, &[label]) {
                    for option in options {
                        if let Some(rect) = registry::rect_of(&format!("dialog:{label}:{option}")) {
                            settings_search::remember(ui, option, rect);
                            settings_search::follow(ui, option, rect);
                        }
                    }
                }
            });
        });
        check(ui, text("nav.arcball_orbit.label"), &mut s.arcball_orbit, Some(text("nav.arcball_orbit.help")), Some("prefs:arcball_orbit"));
        ui.add_enabled_ui(s.arcball_orbit, |ui| {
            crate::row(ui, text("ui.arcball_sensitivity"), |ui| {
                let response = crate::slider(
                    ui,
                    &mut s.arcball_sensitivity,
                    ARCBALL_SENSITIVITY,
                    crate::Slider { step: Some(0.05), format: |v| format!("{v:.2}×"), ..Default::default() },
                );
                registry::publish_target("prefs:arcball_sensitivity", response.rect);
                response
            });
        });
        ui.add_enabled_ui(s.free_orbit, |ui| {
            check(
                ui,
                text("nav.free_orbit_upright.label"),
                &mut s.free_orbit_upright,
                Some(text("nav.free_orbit_upright.help")),
                Some("prefs:free_orbit_upright"),
            );
        });
        key_row(s, ui, t, KeyRow::FreeOrbit);
        key_row(s, ui, t, KeyRow::Roll);
        host.orbit_key_rows(ui);
    });
}

/// Which of the two orbit-drag keys a row sets.
#[derive(Clone, Copy, PartialEq, Eq)]
enum KeyRow {
    /// The key that makes an orbit drag the other orbit style (#20917).
    FreeOrbit,
    /// The Roll key (#22691): held as a mouse orbit drag starts, the drag rolls the view like a dial.
    Roll,
}

/// The free-orbit key or the Roll key: no key, Alt or Ctrl, less the key the other one uses.
fn key_row(s: &mut NavigationSettings, ui: &mut Ui, t: &Tokens, which: KeyRow) {
    let (label, help, salt, target) = match which {
        KeyRow::FreeOrbit => ("nav.free_orbit_key.label", "nav.free_orbit_key.help", "pref_free_orbit_key", "prefs:free_orbit_key"),
        KeyRow::Roll => ("nav.roll_key.label", "nav.roll_key.help", "pref_roll_key", "prefs:roll_key"),
    };
    let label = text(label);
    let (current, taken) = match which {
        KeyRow::FreeOrbit => (FreeOrbitKey::of(s), FreeOrbitKey::roll_of(s)),
        KeyRow::Roll => (FreeOrbitKey::roll_of(s), FreeOrbitKey::of(s)),
    };
    let name = |key: FreeOrbitKey| match key {
        FreeOrbitKey::Off => text("nav.buttons.no_key"),
        FreeOrbitKey::Alt => "Alt/Option",
        FreeOrbitKey::Ctrl => "Ctrl/Cmd",
    };
    let mut picked = None;
    let width = crate::ContentWidth::label(ui, label) + t.space_16 + t.space_4;
    crate::settings_form(ui, width, |ui| {
        crate::settings_row_help(ui, label, text(help), |ui| {
            crate::settings_control_width(ui, t.space_24 * 4.0, |ui| {
                let response = crate::dropdown_menu(ui, salt, name(current), |ui| {
                    for &(key, id) in FreeOrbitKey::ALL {
                        let free = key == FreeOrbitKey::Off || key != taken;
                        if ui.add_enabled_ui(free, |ui| crate::list_picker(ui, id, name(key), current == key)).inner.clicked() {
                            picked = Some(id);
                        }
                    }
                });
                registry::publish_target(target, response.rect);
            });
        });
    });
    if let Some(id) = picked {
        match which {
            KeyRow::FreeOrbit => s.free_orbit_key = id.into(),
            KeyRow::Roll => s.roll_key = id.into(),
        }
    }
}

fn wheel(s: &mut NavigationSettings, host: &mut impl PrefsHost, ui: &mut Ui, t: &Tokens) {
    crate::settings_section(ui, "wheel_trackpad", text("prefs.wheel_trackpad"), |ui| {
        let available = ui.available_width();
        let gap = t.space_24 + t.space_8;
        let natural = [
            ["ui.zoom_to_the_cursor", "ui.reverse_zoom_direction", "ui.reverse_horizontal_pan_direction", "ui.reverse_vertical_pan_direction"],
            ["ui.smooth_wheel_zoom", "ui.two_finger_scroll_pans", "ui.reverse_trackpad_orbit_direction", "prefs.zoom_stop_at_model"],
        ]
        .map(|labels| labels.into_iter().map(|id| crate::ContentWidth::label(ui, text(id)) + t.space_24).fold(0.0, f32::max));
        let beside = available >= natural[0] + natural[1] + gap;
        let left = if beside { (available - gap) * natural[0] / (natural[0] + natural[1]).max(1.0) } else { available };
        let right = if beside { available - gap - left } else { available };
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Min).with_main_wrap(true), |ui| {
            ui.spacing_mut().item_spacing.x = gap;
            ui.allocate_ui_with_layout(egui::vec2(left, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                check(ui, &tr_label("Zoom to the cursor"), &mut s.zoom_to_cursor, Some(&tr_label(ZOOM_TO_CURSOR_HELP)), None);
                check(ui, &tr_label("Reverse zoom direction"), &mut s.zoom_reverse, Some(text("ui.reverse_zoom_direction_tip")), None);
                check(ui, &tr_label("ui.reverse_horizontal_pan_direction"), &mut s.pan_reverse_x, Some(&tr_label(PAN_X_HELP)), None);
                check(ui, &tr_label("ui.reverse_vertical_pan_direction"), &mut s.pan_reverse_y, Some(&tr_label(PAN_Y_HELP)), None);
            });
            ui.allocate_ui_with_layout(egui::vec2(right, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                check(ui, &tr_label("Smooth wheel zoom"), &mut s.smooth_wheel_zoom, Some(&tr_label(SMOOTH_HELP)), None);
                // Two mappings use two fingers for zoom, whatever the saved choice for the others.
                let zooms = match s.nav.as_str() {
                    TOUCHPAD_NAV => Some("nav.touchpad.scroll"),
                    FREECAD_GESTURE_NAV => Some("nav.freecad_gesture.scroll"),
                    _ => None,
                };
                let mut pans = zooms.is_none() && s.trackpad_pan;
                ui.add_enabled_ui(zooms.is_none(), |ui| {
                    let response = crate::checkbox(ui, text("ui.two_finger_scroll_pans"), &mut pans);
                    let response = match zooms {
                        Some(why) => response.backing_on_disabled_hover_text(text(why)),
                        None => response.backing_on_hover_text(text("ui.trackpad_pan_tip")),
                    };
                    registry::publish_target("prefs:trackpad_pan", response.rect);
                });
                if zooms.is_none() {
                    s.trackpad_pan = pans;
                }
                check(ui, &tr_label("ui.reverse_trackpad_orbit_direction"), &mut s.orbit_reverse, Some(&tr_label(ORBIT_HELP)), None);
                if host.platform_delivers(PlatformOption::TrackpadTwist) {
                    check(
                        ui,
                        text("prefs.trackpad_twist_turns"),
                        &mut s.trackpad_twist_turns,
                        Some(text("prefs.trackpad_twist_turns_tip")),
                        Some("prefs:trackpad_twist_turns"),
                    );
                    ui.add_enabled_ui(s.trackpad_twist_turns, |ui| {
                        check(
                            ui,
                            text("prefs.trackpad_twist_rolls"),
                            &mut s.trackpad_twist_rolls,
                            Some(text("prefs.trackpad_twist_rolls_tip")),
                            Some("prefs:trackpad_twist_rolls"),
                        );
                    });
                }
                let response = crate::checkbox(ui, text("prefs.zoom_stop_at_model"), &mut s.zoom_stop_at_model)
                    .backing_on_hover_text(text("prefs.zoom_stop_at_model_tip"));
                registry::publish_target("prefs:zoom_stop_at_model", response.rect);
            });
        });
        let label_width = [text("ui.wheel_zoom_speed"), text("prefs.trackpad_zoom_modifier")]
            .into_iter()
            .chain(host.wheel_row_label())
            .map(|label| crate::ContentWidth::label(ui, label))
            .fold(0.0, f32::max);
        crate::settings_form(ui, label_width, |ui| {
            crate::row(ui, text("ui.wheel_zoom_speed"), |ui| {
                let response = crate::slider(
                    ui,
                    &mut s.wheel_zoom_speed,
                    *WHEEL_ZOOM_SPEED.start()..=*WHEEL_ZOOM_SPEED.end(),
                    crate::Slider { step: Some(0.05), format: |v| format!("{v:.2}×"), ..Default::default() },
                );
                registry::publish_rect("prefs:wheel_zoom_speed", response.rect);
                response
            });
            host.wheel_rows(ui);
            crate::row(ui, text("prefs.trackpad_zoom_modifier"), |ui| {
                let mac = is_mac(ui);
                let choice = &mut s.trackpad_zoom_modifier;
                crate::settings_control_width(ui, t.space_24 * 7.0 + t.space_12, |ui| {
                    let response = crate::dropdown_menu(ui, "pref_trackpad_zoom_modifier", text(choice.label_id(mac)), |ui| {
                        for (index, value) in TrackpadZoomModifier::ALL.into_iter().enumerate() {
                            if crate::list_picker(ui, &format!("trackpad_zoom_modifier_{index}"), text(value.label_id(mac)), *choice == value)
                                .clicked()
                            {
                                *choice = value;
                            }
                        }
                    })
                    .backing_on_hover_text(text("prefs.trackpad_zoom_modifier.help"));
                    registry::publish_target("prefs:trackpad_zoom_modifier", response.rect);
                });
            });
        });
    });
}

/// The help under the wheel and pan settings, as the page's catalogue and English words give them.
const ZOOM_TO_CURSOR_HELP: &str = "The wheel zooms toward the point under the cursor (off: toward the view's center)";
const SMOOTH_HELP: &str = "Turn off to apply each wheel event immediately, without a smoothing tail";
const PAN_X_HELP: &str = "Horizontal two-finger scrolling and the thumb wheel pan the other way";
const PAN_Y_HELP: &str = "Vertical two-finger scrolling pans the other way";
const ORBIT_HELP: &str = "Shift with two-finger scrolling orbits the other way";

/// The catalogue's text for a label written in English.
fn tr_label(label: &str) -> String {
    solidcraft_ui_text::tr_label(label).to_owned()
}

/// The default view's six signed world axes, as the navigator figure poses them.
pub fn default_navigator_axes() -> [NavigatorAxis; 6] {
    let (right, up, back) = solidcraft_viewport::Camera::default().basis();
    let axes = view_compass::ViewAxes { right: right.into(), up: up.into(), back: back.into() };
    view_compass::AXES.map(|(name, direction)| {
        let ([x, y], depth) = axes.pose(direction);
        NavigatorAxis { name, direction, screen: egui::vec2(x as f32, y as f32), depth }
    })
}

/// The Signed axes card: the navigator as the default view poses it.
fn paint_signed_axes(p: &egui::Painter, rect: Rect) {
    crate::paint_navigation_axes(p, rect, &default_navigator_axes());
}

fn view(s: &mut NavigationSettings, host: &mut impl PrefsHost, ui: &mut Ui, t: &Tokens) {
    crate::settings_section(ui, "navigation_view", text("ui.tab_view"), |ui| {
        let options = [
            crate::PictureChoice { key: "Signed axes", label: text("prefs.navigation.axes_signed"), figure: paint_signed_axes },
            crate::PictureChoice { key: "Custom", label: solidcraft_ui_text::tr_label("Custom"), figure: crate::paint_navigation_custom },
        ];
        if let Some(index) = crate::settings_picture_choices_sized(
            ui,
            "navigator",
            text("View navigator"),
            &options,
            NavigatorStyle::ALL.iter().position(|style| *style == s.navigator_style).unwrap_or_default(),
            true,
            crate::PictureChoiceSize { width: t.space_24 * 8.0 - t.space_2, aspect: 178.0 / 115.0, caption: true },
        ) {
            s.navigator_style = NavigatorStyle::ALL.get(index).copied().unwrap_or_default();
        }
        if let Some(all) = ["Signed axes", "Custom"]
            .into_iter()
            .map(|key| registry::rect_of(&format!("prefs:navigator:{key}")))
            .collect::<Option<Vec<_>>>()
            .and_then(|rects| rects.into_iter().reduce(Rect::union))
        {
            registry::publish_target("prefs:navigator", all);
        }
        if s.navigator_style == NavigatorStyle::Custom && host.custom_navigator_needs_body() {
            crate::text(ui, text("view_gizmo.pick_body_hint"), crate::Text::Note("navigator_body_hint"));
        }
        crate::checkbox(ui, &tr_label("Animate view changes"), &mut s.look_at_anim).backing_on_hover_text(tr_label("ui.look_at_anim_desc"));
        let width = ["ui.animation_speed", "prefs.home_fit_size"].into_iter().map(|id| crate::ContentWidth::label(ui, text(id))).fold(0.0, f32::max);
        crate::settings_form(ui, width, |ui| {
            crate::row(ui, &tr_label("Animation speed"), |ui| {
                ui.add_enabled_ui(s.look_at_anim, |ui| {
                    // The slider clamps what it draws; a stored speed outside its range (the
                    // validator accepts more) stays as stored until the user moves the slider.
                    let mut shown = s.look_at_speed;
                    let response = crate::slider(
                        ui,
                        &mut shown,
                        0.5..=3.0,
                        crate::Slider { step: Some(0.25), format: |v| format!("{v:.2}×"), ..Default::default() },
                    );
                    if response.changed() {
                        s.look_at_speed = shown;
                    }
                    response
                })
                .inner
            });
            let (label, note) = (text("prefs.home_fit_size").to_owned(), text("prefs.home_fit_size_note").to_owned());
            crate::row(ui, &label, |ui| {
                let response = crate::slider(
                    ui,
                    &mut s.home_fit_size,
                    *HOME_FIT_SIZE.start()..=*HOME_FIT_SIZE.end(),
                    crate::Slider { step: Some(0.05), format: |v| format!("{:.0} %", v * 100.0), ..Default::default() },
                );
                registry::publish_rect("prefs:home_fit_size", response.rect);
                response.backing_on_hover_text(note);
            });
        });
        let (label, note) = (text("prefs.navigator_fit").to_owned(), text("prefs.navigator_fit_note").to_owned());
        let response = crate::checkbox(ui, &label, &mut s.navigator_fit).backing_on_hover_text(note);
        registry::publish_target("prefs:navigator_fit", response.rect);
        let (label, help) = (text("prefs.navigator_turn_around").to_owned(), text("prefs.navigator_turn_around_help").to_owned());
        let response = crate::checkbox(ui, &label, &mut s.navigator_turn_around).backing_on_hover_text(help);
        registry::publish_target("prefs:navigator_turn_around", response.rect);
        let (label, note) = (text("prefs.keep_hover_while_navigating").to_owned(), text("prefs.keep_hover_while_navigating_note").to_owned());
        let response = crate::checkbox(ui, &label, &mut s.keep_hover_while_navigating).backing_on_hover_text(note);
        registry::publish_target("prefs:keep_hover_while_navigating", response.rect);
        let (label, note) = (text("prefs.invert_navigator_arrows").to_owned(), text("prefs.invert_navigator_arrows_note").to_owned());
        let response = crate::checkbox(ui, &label, &mut s.invert_navigator_arrows).backing_on_hover_text(note);
        registry::publish_target("prefs:invert_navigator_arrows", response.rect);
        let (label, note) = (text("prefs.invert_curved_roll_arrows").to_owned(), text("prefs.invert_curved_roll_arrows_note").to_owned());
        let response = crate::checkbox(ui, &label, &mut s.invert_curved_roll_arrows).backing_on_hover_text(note);
        registry::publish_target("prefs:invert_curved_roll_arrows", response.rect);
        check(ui, text("prefs.browser_arrow_keys"), &mut s.browser_arrow_keys, Some(text("prefs.browser_arrow_keys_tip")), None);
    });
}

/// One row per mouse button: what dragging it does, with an optional key held. The side buttons
/// are here too; a plain click on one still goes Back.
fn button_rows(s: &mut NavigationSettings, ui: &mut Ui) {
    crate::settings_inline_note(ui, text("nav.buttons.help"));
    // The further buttons (6 and up) of a mouse with many have a row once they are mapped.
    let buttons: Vec<NavButton> = NavButton::ALL.into_iter().chain(NavButton::mapped_numbered(s)).collect();
    let actions = ["nav.buttons.as_preset", "nav.buttons.nothing", "prefs.gesture_orbit", "prefs.gesture_pan", "prefs.gesture_zoom"].map(text);
    let keys = [text("nav.buttons.no_key"), text("prefs.shift"), "Ctrl/Cmd", "Alt/Option"];
    let columns = [
        crate::Column::new(text("ui.3d_mouse_buttons"), 1.0)
            .flex()
            .min_content_width(buttons.iter().map(|b| crate::ContentWidth::label(ui, &button_label(*b))).fold(0.0, f32::max)),
        crate::Column::new(solidcraft_ui_text::tr_label("Actions"), 1.5).flex().min_content_width(crate::ContentWidth::dropdown(ui, &actions)),
        crate::Column::new(text("prefs.navigation.held_key"), 1.0).flex().min_content_width(crate::ContentWidth::dropdown(ui, &keys)),
    ];
    let mut shown = Vec::new();
    let mut changes: Vec<(NavButton, Option<NavChoice>)> = Vec::new();
    crate::table_custom(ui, "nav_buttons", &columns, "", |ui, table| {
        if !settings_search::suppress_chrome(ui) {
            table.headers(ui, |_, _| false);
        }
        for &button in &buttons {
            let name = button_label(button);
            settings_search::set_control(ui, &name);
            let show = settings_search::visible(ui, &[&name]);
            let current = nav_choice(s, button);
            let draw = |ui: &mut Ui| {
                let mut next: Option<Option<NavChoice>> = None;
                let response = table.row(ui, button.id(), false, |row| {
                    row.cell(|ui| crate::text(ui, &name, crate::Text::Cell));
                    let side = button.is_side();
                    let action_text = match current {
                        None if side => text("nav.buttons.nothing"),
                        None => text("nav.buttons.as_preset"),
                        Some(NavChoice { mode: Some(mode), .. }) => text(mode_id(mode)),
                        Some(NavChoice { mode: None, .. }) => text("nav.buttons.nothing"),
                    };
                    let keys = current.map_or(NavKeys::NONE, |c| c.keys);
                    row.cell(|ui| {
                        crate::named_control(ui, &name, |ui| {
                            let response = crate::dropdown_menu(ui, ("pref_nav_button", button.id()), action_text, |ui| {
                                let options: [(Option<Option<NavMode>>, &str); 5] = [
                                    (None, if side { "nav.buttons.nothing" } else { "nav.buttons.as_preset" }),
                                    (Some(Some(NavMode::Orbit)), "prefs.gesture_orbit"),
                                    (Some(Some(NavMode::Pan)), "prefs.gesture_pan"),
                                    (Some(Some(NavMode::Zoom)), "prefs.gesture_zoom"),
                                    (Some(None), "nav.buttons.nothing"),
                                ];
                                for (pick, label) in options {
                                    if side && pick == Some(None) {
                                        continue;
                                    }
                                    let on = current.map(|c| c.mode) == pick;
                                    if crate::list_picker(ui, label, text(label), on).clicked() {
                                        next = Some(pick.map(|mode| NavChoice { keys, mode }));
                                    }
                                }
                            });
                            registry::publish_target(&format!("prefs:nav_button:{}", button.id()), response.rect);
                        })
                    });
                    row.cell(|ui| {
                        crate::named_control(ui, &name, |ui| {
                            if current.is_some_and(|c| c.mode.is_some()) {
                                let key_text = key_label(keys);
                                let response = crate::dropdown_menu(ui, ("pref_nav_button_keys", button.id()), &key_text, |ui| {
                                    for (pick, label) in [
                                        (NavKeys::NONE, text("nav.buttons.no_key")),
                                        (NavKeys { shift: true, ctrl: false, alt: false }, text("prefs.shift")),
                                        (NavKeys { shift: false, ctrl: true, alt: false }, "Ctrl/Cmd"),
                                        (NavKeys { shift: false, ctrl: false, alt: true }, "Alt/Option"),
                                    ] {
                                        if crate::list_picker(ui, label, label, keys == pick).clicked() {
                                            next = current.map(|c| Some(NavChoice { keys: pick, ..c }));
                                        }
                                    }
                                });
                                registry::publish_target(&format!("prefs:nav_button_keys:{}", button.id()), response.rect);
                            }
                        })
                    });
                });
                (response, next)
            };
            if show {
                settings_search::push_passthrough(ui);
                let (response, next) = crate::named_control(ui, &name, draw);
                settings_search::pop_passthrough(ui);
                shown.push((name, response.rect));
                if let Some(choice) = next {
                    changes.push((button, choice));
                }
            } else {
                settings_search::run_hidden(ui, &name, draw);
                settings_search::recheck(ui, &[&name]);
            }
        }
    });
    for (button, choice) in changes {
        match choice {
            Some(choice) => s.nav_button_map.insert(button.id().to_owned(), choice.text()),
            None => s.nav_button_map.remove(button.id()),
        };
    }
    // Search reveals belong to the enclosing vertical scroller, outside the table's viewport.
    for (name, rect) in shown {
        settings_search::remember(ui, &name, rect);
        settings_search::follow(ui, &name, rect);
        registry::publish_target(&format!("dialog:row:{name}"), rect);
    }
    let reset = crate::button(ui, text("nav.buttons.reset"), crate::Button::Enabled(!s.nav_button_map.is_empty()));
    registry::publish_target("prefs:nav_button_reset", reset.rect);
    if reset.clicked() && !s.nav_button_map.is_empty() {
        s.nav_button_map.clear();
    }
}
