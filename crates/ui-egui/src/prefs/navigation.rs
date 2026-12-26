//! Navigation preferences, composed from indexed shared controls and canonical figures.
use super::*;

/// The Navigation page of Preferences: the preset, mouse buttons, Orbit around, orbit style, wheel
/// and trackpad settings (the two-finger twist among them) and the view settings.
pub(super) fn show(app: &mut SolveApp, ui: &mut egui::Ui, t: &Tokens) {
    ui_kit::settings_page(ui, |ui| {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        ui_kit::settings_heading_with_tag(
            ui,
            tr!(app, "prefs.navigation"),
            tr!(app, "prefs.structure.navigation_note"),
            Some(crate::settings_profiles::tag),
        );
        mouse(app, ui, t);
        orbit(app, ui, t);
        wheel(app, ui, t);
        view(app, ui, t);
    });
}

/// The legend follows the runtime preset, ring ownership, wheel anchor and right-orbit switch.
pub(crate) fn mapping_rows(app: &SolveApp) -> Vec<(Vec<String>, String)> {
    let chosen = |button: NavButton| nav_choice(&app.preferences, button);
    let row = |button: NavButton, keys: NavKeys, mode: NavMode| {
        let button = button_label(button);
        let mut names = Vec::new();
        if keys.shift {
            names.push(tr!("prefs.shift"));
        }
        if keys.ctrl {
            names.push("Ctrl/Cmd");
        }
        if keys.alt {
            names.push("Alt/Option");
        }
        names.push(button.as_str());
        let action = match mode {
            NavMode::Orbit => "prefs.gesture_orbit",
            NavMode::Pan => "prefs.gesture_pan",
            NavMode::Zoom => "prefs.gesture_zoom",
        };
        (names.into_iter().map(str::to_owned).collect::<Vec<_>>(), solidcraft_ui_text::tr_by_id(action).to_string())
    };
    let mut gestures: Vec<_> = nav_preset(&app.preferences.nav)
        .bindings
        .iter()
        .filter(|binding| chosen(binding.button).is_none())
        .filter(|binding| !(crate::mouse_gesture::active(app) && binding.button == NavButton::Right))
        .filter(|binding| app.preferences.right_drag_orbits || !(binding.button == NavButton::Right && binding.mode == NavMode::Orbit))
        .map(|binding| row(binding.button, binding.keys, binding.mode))
        .collect();
    // The preset's two-button drags (NX: middle + right pans, middle + left zooms, #22063).
    if chosen(NavButton::Middle).is_none() {
        gestures.extend(nav_preset(&app.preferences.nav).chords.iter().map(|(other, mode)| {
            let (mut names, action) = row(NavButton::Middle, NavKeys::default(), *mode);
            names.push(button_label(*other));
            (names, action)
        }));
        // CATIA: tapping that second button with the middle one still down switches the drag
        // (#14589).
        if let Some(mode) = nav_chord_release(app) {
            let (mut names, action) = row(NavButton::Middle, NavKeys::default(), mode);
            names.extend([tr!("nav.chord.side").to_owned(), tr!("nav.chord.tap").to_owned()]);
            gestures.push((names, action));
        }
    }
    gestures.extend(NavButton::ALL.into_iter().chain(NavButton::mapped_numbered(&app.preferences)).filter_map(|button| {
        let choice = chosen(button)?;
        Some(row(button, choice.keys, choice.mode?))
    }));
    gestures.extend([
        (
            vec![tr!(app, "prefs.wheel").to_owned()],
            (if app.preferences.zoom_to_cursor { tr!(app, "prefs.zoom_toward_cursor") } else { tr!(app, "prefs.gesture_zoom") }).to_owned(),
        ),
        (vec![tr!(app, "prefs.left_click").to_owned()], tr!(app, "prefs.select").to_owned()),
        (
            vec![tr!(app, "prefs.right_click").to_owned()],
            app.tr_by_id(if app.preferences.mouse_gestures.enabled && app.preferences.nav == crate::mouse_gesture::MOUSE_MODE {
                "prefs.context_menu_ring"
            } else {
                "prefs.context_menu"
            })
            .to_owned(),
        ),
    ]);
    if app.preferences.nav == TOUCHPAD_NAV {
        gestures.extend([
            (vec![tr!(app, "prefs.shift").to_owned()], tr!(app, "prefs.gesture_pan").to_owned()),
            (vec!["Alt/Option".to_owned()], tr!(app, "prefs.gesture_orbit").to_owned()),
        ]);
    }
    gestures
}

fn mouse(app: &mut SolveApp, ui: &mut egui::Ui, t: &Tokens) {
    ui_kit::settings_section(ui, "mouse", tr!(app, "prefs.mouse_heading"), |ui| {
        let help = if app.preferences.nav == TOUCHPAD_NAV {
            tr!(app, "nav.touchpad.help").to_owned()
        } else if !app.preferences.free_orbit && app.preferences.nav != OPENSCAD_NAV {
            format!("{} {}", tr!(app, "prefs.extra_navigation"), tr!(app, "prefs.orbit_snap"))
        } else {
            tr!(app, "prefs.extra_navigation").to_owned()
        };
        let gestures = mapping_rows(app);
        ui_kit::settings_mouse_mapping(ui, &gestures, |ui| {
            let width = ui_kit::ContentWidth::label(ui, tr!(app, "prefs.mouse_mapping")) + t.space_16 + t.space_4;
            ui_kit::settings_form(ui, width, |ui| {
                ui_kit::settings_row_help(ui, tr!(app, "prefs.mouse_mapping"), &help, |ui| {
                    let width = NAV_PRESETS
                        .iter()
                        .map(|preset| ui_kit::ContentWidth::dropdown(ui, &[preset.translated_label()]))
                        .fold(t.space_24 * 9.0 + t.space_4, f32::max);
                    ui_kit::settings_control_width(ui, width, |ui| {
                        let response = ui_kit::dropdown_menu(ui, "pref_nav", nav_preset(&app.preferences.nav).translated_label(), |ui| {
                            for preset in NAV_PRESETS {
                                if ui_kit::list_picker(ui, preset.id, preset.translated_label(), app.preferences.nav == preset.id)
                                    .backing_on_hover_text(preset.translated_help())
                                    .clicked()
                                {
                                    choose_nav_preset(&mut app.preferences, preset);
                                }
                            }
                        });
                        crate::scenario::publish_target("dialog:Pan, zoom, orbit", response.rect);
                        crate::scenario::publish_target("prefs:nav", response.rect);
                        response.backing_on_hover_text(nav_preset(&app.preferences.nav).translated_help());
                    });
                });
            });
        });
        let auto = setting::touchpad_auto_preset(app, ui).backing_on_hover_text(tr!("nav.touchpad_auto.help"));
        crate::scenario::publish_target("prefs:touchpad_auto_preset", auto.rect);
        if app.preferences.nav == "maya" {
            let axis = setting::maya_horizontal_zoom(app, ui).backing_on_hover_text(tr!(app, "nav.maya_horizontal_zoom.help"));
            crate::scenario::publish_target("prefs:maya_horizontal_zoom", axis.rect);
        }
        if nav_preset(&app.preferences.nav).bindings.iter().any(|b| b.button == NavButton::Right && b.mode == NavMode::Orbit) {
            let response = setting::right_drag_orbits(app, ui).backing_on_hover_text(tr!("nav.right_drag_orbits.disabled_help"));
            crate::scenario::publish_target("prefs:right_drag_orbits", response.rect);
        }
        let keeps = setting::nav_drag_keeps_mode(app, ui).backing_on_hover_text(tr!("nav.drag_keeps_mode.help"));
        crate::scenario::publish_target("prefs:nav_drag_keeps_mode", keeps.rect);
        let rotate = setting::prefer_option_drag_rotation(app, ui).backing_on_hover_text(tr!(app, "nav.prefer_option_drag_rotation.help"));
        crate::scenario::publish_target("prefs:prefer_option_drag_rotation", rotate.rect);
        if super::platform::shown(app, super::platform::Needs::CursorWarp) {
            let wrap = setting::orbit_cursor_wrap(app, ui).backing_on_hover_text(tr!("nav.orbit_cursor_wrap.help"));
            crate::scenario::publish_target("prefs:orbit_cursor_wrap", wrap.rect);
        }
        let unrolls = setting::upright_orbit_unrolls(app, ui).backing_on_hover_text(tr!("nav.upright_orbit_unrolls.help"));
        crate::scenario::publish_target("prefs:upright_orbit_unrolls", unrolls.rect);
        let mark = setting::mark_orbit_point(app, ui).backing_on_hover_text(tr!("nav.mark_orbit_point.help"));
        crate::scenario::publish_target("prefs:mark_orbit_point", mark.rect);
        let radial_label = solidcraft_ui_text::tr_label("Radial context menu");
        if ui_kit::settings_search::visible(ui, &[radial_label, tr!(app, "radial.customize")]) {
            ui_kit::settings_search::push_passthrough(ui);
            ui.horizontal_wrapped(|ui| {
                setting::radial_context_menu(app, ui).backing_on_hover_text(tr!("prefs.navigation.radial_help"));
                let customize = ui_kit::button(ui, tr!(app, "radial.customize"), ui_kit::Button::Normal);
                crate::scenario::publish_target("prefs:radial_customize", customize.rect);
                if customize.clicked() {
                    app.menu.radial_editor = true;
                    app.menu.radial_editor_sketch = app.session.active_sketch.is_some();
                }
            });
            ui_kit::settings_search::pop_passthrough(ui);
        }
        setting::quick_menu_after_selection(app, ui);
        let label = tr!(app, "Middle double-click");
        let width = ui_kit::ContentWidth::label(ui, label);
        ui_kit::settings_form(ui, width, |ui| {
            ui_kit::row(ui, label, |ui| {
                let current = MiddleDoubleClick::of(app);
                ui_kit::settings_control_width(ui, t.space_24 * 9.0 + t.space_4, |ui| {
                    let response = ui_kit::dropdown_menu(ui, "pref_middle_double_click", solidcraft_ui_text::tr_label(current.label()), |ui| {
                        for (mode, id, label) in MiddleDoubleClick::ALL {
                            if ui_kit::list_picker(ui, id, solidcraft_ui_text::tr_label(label), current == mode).clicked() {
                                app.preferences.middle_double_click = id.into();
                            }
                        }
                    });
                    crate::scenario::publish_target("prefs:middle_double_click", response.rect);
                    response.backing_on_hover_text(solidcraft_ui_text::tr_label("Double-clicking the middle button in the view: Home (the home view, framing what is shown), Fit (frame what is shown, keeping the orientation) or nothing"));
                });
            });
        });
        button_rows(app, ui);
        crate::mouse_gesture::nav_rows(app, ui, t);
    });
}

/// The Orbit around pictures, `key` naming their targets (`prefs:<key>:<option>`); the choice
/// clicked, if any.
fn orbit_around_choices(app: &SolveApp, ui: &mut egui::Ui, t: &Tokens, key: &str, label: &str, around: OrbitAround) -> Option<OrbitAround> {
    const ORDER: [OrbitAround; 4] = [OrbitAround::Origin, OrbitAround::ViewCentre, OrbitAround::Cursor, OrbitAround::Traced];
    let options = [
        ui_kit::PictureChoice { key: "Origin", label: tr!(app, "ui.origin"), figure: ui_kit::paint_orbit_origin },
        ui_kit::PictureChoice { key: "View center", label: tr!(app, "ui.view_centre"), figure: ui_kit::paint_orbit_centre },
        ui_kit::PictureChoice { key: "Under the cursor", label: tr!(app, "prefs.under_cursor"), figure: ui_kit::paint_orbit_cursor },
        ui_kit::PictureChoice { key: "Traced", label: tr!(app, "ui.3d_mouse_orbit_traced"), figure: ui_kit::paint_orbit_traced },
    ];
    let selected = ORDER.iter().position(|a| *a == around).unwrap_or(1);
    let size = ui_kit::PictureChoiceSize { width: t.space_24 * 8.0 + t.space_4, aspect: 120.0 / 64.0, caption: false };
    let chosen = ui_kit::settings_picture_choices_sized(ui, key, label, &options, selected, true, size);
    // `prefs:option:<label>` names Navigation's own picker, not the 3D mouse's copy below it.
    for option in options.iter().filter(|_| key == "orbit_around") {
        if let Some(rect) = crate::scenario::rect_of(&format!("prefs:{key}:{}", option.key)) {
            crate::scenario::publish_target(&format!("prefs:option:{}", option.label), rect);
        }
    }
    chosen.and_then(|i| ORDER.get(i).copied())
}

fn orbit(app: &mut SolveApp, ui: &mut egui::Ui, t: &Tokens) {
    ui_kit::settings_section(ui, "orbit_pivot", tr!(app, "ui.orbit_around"), |ui| {
        let around = app.preferences.orbit_around;
        if let Some(chosen) = orbit_around_choices(app, ui, t, "orbit_around", tr!(app, "ui.orbit_around"), around) {
            app.preferences.orbit_around = chosen;
        }
        let selection = setting::orbit_around_selection(app, ui).backing_on_hover_text(tr!("nav.orbit_around_selection.help"));
        crate::scenario::publish_target("prefs:orbit_around_selection", selection.rect);
        ui.add_enabled_ui(app.preferences.orbit_around_selection, |ui| {
            let keep = setting::orbit_keep_selection_centre(app, ui).backing_on_hover_text(tr!("nav.orbit_keep_selection_centre.help"));
            crate::scenario::publish_target("prefs:orbit_keep_selection_centre", keep.rect);
        });
        let own = setting::space_mouse_orbit_differs(app, ui).backing_on_hover_text(tr!("nav.space_mouse_orbit_differs.help"));
        crate::scenario::publish_target("prefs:space_mouse_orbit_differs", own.rect);
        if app.preferences.space_mouse_orbit_differs {
            let around = app.preferences.space_mouse_orbit_around;
            if let Some(chosen) = orbit_around_choices(app, ui, t, "space_mouse_orbit_around", tr!(app, "ui.3d_mouse_section"), around) {
                app.preferences.space_mouse_orbit_around = chosen;
            }
        }
    });
    ui_kit::settings_section(ui, "orbit_style", tr!(app, "prefs.navigation.orbit_style"), |ui| {
        let label = tr!(app, "ui.orbit");
        let help = tr!(app, "nav.free_orbit.snap_help");
        let width = ui_kit::ContentWidth::label(ui, label) + t.space_16 + t.space_4;
        ui_kit::settings_form(ui, width, |ui| {
            ui_kit::settings_row_help(ui, label, help, |ui| {
                let options = [tr!("prefs.navigation.turntable"), tr!("prefs.navigation.free")];
                crate::ui_kit::settings_search::note_choices(ui, &options);
                let mut selected = usize::from(app.preferences.free_orbit);
                let response = ui.scope(|ui| {
                    ui_kit::segmented(
                        ui,
                        &mut selected,
                        &options,
                        ui_kit::Segments { intrinsic: true, targets: &["prefs:turntable", "prefs:free_orbit"], ..Default::default() },
                    )
                });
                if response.inner {
                    app.preferences.free_orbit = selected == 1;
                }
                if !crate::ui_kit::settings_search::texts_hit(ui, &[label]) {
                    for option in options {
                        if let Some(rect) = crate::scenario::rect_of(&format!("dialog:{label}:{option}")) {
                            crate::ui_kit::settings_search::remember(ui, option, rect);
                            crate::ui_kit::settings_search::follow(ui, option, rect);
                        }
                    }
                }
            });
        });
        let arcball = setting::arcball_orbit(app, ui).backing_on_hover_text(tr!("nav.arcball_orbit.help"));
        crate::scenario::publish_target("prefs:arcball_orbit", arcball.rect);
        ui.add_enabled_ui(app.preferences.arcball_orbit, |ui| {
            let response = setting::arcball_sensitivity(app, ui);
            crate::scenario::publish_target("prefs:arcball_sensitivity", response.rect);
        });
        ui.add_enabled_ui(app.preferences.free_orbit, |ui| {
            let response = setting::free_orbit_upright(app, ui).backing_on_hover_text(tr!("nav.free_orbit_upright.help"));
            crate::scenario::publish_target("prefs:free_orbit_upright", response.rect);
        });
        let label = tr!(app, "nav.free_orbit_key.label");
        let width = ui_kit::ContentWidth::label(ui, label) + t.space_16 + t.space_4;
        ui_kit::settings_form(ui, width, |ui| {
            ui_kit::settings_row_help(ui, label, tr!(app, "nav.free_orbit_key.help"), |ui| {
                let current = FreeOrbitKey::of(app);
                let name = |key: FreeOrbitKey| match key {
                    FreeOrbitKey::Off => tr!("nav.buttons.no_key"),
                    FreeOrbitKey::Alt => "Alt/Option",
                    FreeOrbitKey::Ctrl => "Ctrl/Cmd",
                };
                ui_kit::settings_control_width(ui, t.space_24 * 4.0, |ui| {
                    let taken = FreeOrbitKey::roll_of(app);
                    let response = ui_kit::dropdown_menu(ui, "pref_free_orbit_key", name(current), |ui| {
                        for &(key, id) in FreeOrbitKey::ALL {
                            let free = key == FreeOrbitKey::Off || key != taken;
                            if ui.add_enabled_ui(free, |ui| ui_kit::list_picker(ui, id, name(key), current == key)).inner.clicked() {
                                app.preferences.free_orbit_key = id.into();
                            }
                        }
                    });
                    crate::scenario::publish_target("prefs:free_orbit_key", response.rect);
                });
            });
        });
        roll_key_row(app, ui, t);
        level_key::row(app, ui, t);
    });
}

/// The Roll key (#22691): held as a mouse orbit drag starts, the drag rolls the view like a dial.
/// The free-orbit key's choices, less the key that one already uses.
fn roll_key_row(app: &mut SolveApp, ui: &mut egui::Ui, t: &Tokens) {
    let label = tr!(app, "nav.roll_key.label");
    let width = ui_kit::ContentWidth::label(ui, label) + t.space_16 + t.space_4;
    ui_kit::settings_form(ui, width, |ui| {
        ui_kit::settings_row_help(ui, label, tr!(app, "nav.roll_key.help"), |ui| {
            let current = FreeOrbitKey::roll_of(app);
            let taken = FreeOrbitKey::of(app);
            let name = |key: FreeOrbitKey| match key {
                FreeOrbitKey::Off => tr!("nav.buttons.no_key"),
                FreeOrbitKey::Alt => "Alt/Option",
                FreeOrbitKey::Ctrl => "Ctrl/Cmd",
            };
            ui_kit::settings_control_width(ui, t.space_24 * 4.0, |ui| {
                let response = ui_kit::dropdown_menu(ui, "pref_roll_key", name(current), |ui| {
                    for &(key, id) in FreeOrbitKey::ALL {
                        let free = key == FreeOrbitKey::Off || key != taken;
                        if ui.add_enabled_ui(free, |ui| ui_kit::list_picker(ui, id, name(key), current == key)).inner.clicked() {
                            app.preferences.roll_key = id.into();
                        }
                    }
                });
                crate::scenario::publish_target("prefs:roll_key", response.rect);
            });
        });
    });
}

fn wheel(app: &mut SolveApp, ui: &mut egui::Ui, t: &Tokens) {
    ui_kit::settings_section(ui, "wheel_trackpad", tr!(app, "prefs.wheel_trackpad"), |ui| {
        let available = ui.available_width();
        let gap = t.space_24 + t.space_8;
        let natural = [
            ["ui.zoom_to_the_cursor", "ui.reverse_zoom_direction", "ui.reverse_horizontal_pan_direction", "ui.reverse_vertical_pan_direction"],
            ["ui.smooth_wheel_zoom", "ui.two_finger_scroll_pans", "ui.reverse_trackpad_orbit_direction", "prefs.zoom_stop_at_model"],
        ]
        .map(|labels| labels.into_iter().map(|id| ui_kit::ContentWidth::label(ui, app.tr_by_id(id)) + t.space_24).fold(0.0, f32::max));
        let beside = available >= natural[0] + natural[1] + gap;
        let left = if beside { (available - gap) * natural[0] / (natural[0] + natural[1]).max(1.0) } else { available };
        let right = if beside { available - gap - left } else { available };
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Min).with_main_wrap(true), |ui| {
            ui.spacing_mut().item_spacing.x = gap;
            ui.allocate_ui_with_layout(egui::vec2(left, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                setting::zoom_to_cursor(app, ui);
                setting::zoom_reverse(app, ui);
                setting::pan_reverse_x(app, ui);
                setting::pan_reverse_y(app, ui);
            });
            ui.allocate_ui_with_layout(egui::vec2(right, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                setting::smooth_wheel_zoom(app, ui);
                let touchpad = app.preferences.nav == TOUCHPAD_NAV;
                let gesture = app.preferences.nav == FREECAD_GESTURE_NAV;
                let mut pans = if touchpad || gesture { false } else { app.preferences.trackpad_pan };
                ui.add_enabled_ui(!touchpad && !gesture, |ui| {
                    let response = ui_kit::checkbox(ui, tr!("ui.two_finger_scroll_pans"), &mut pans).backing_on_hover_text(if touchpad {
                        tr!("nav.touchpad.scroll")
                    } else if gesture {
                        tr!("nav.freecad_gesture.scroll")
                    } else {
                        tr!("ui.trackpad_pan_tip")
                    });
                    crate::scenario::publish_target("prefs:trackpad_pan", response.rect);
                });
                if !touchpad && !gesture {
                    app.preferences.trackpad_pan = pans;
                }
                setting::orbit_reverse(app, ui);
                if super::platform::shown(app, super::platform::Needs::TrackpadTwist) {
                    let twist = setting::trackpad_twist_turns(app, ui);
                    crate::scenario::publish_target("prefs:trackpad_twist_turns", twist.rect);
                    ui.add_enabled_ui(app.preferences.trackpad_twist_turns, |ui| {
                        let response = setting::trackpad_twist_rolls(app, ui);
                        crate::scenario::publish_target("prefs:trackpad_twist_rolls", response.rect);
                    });
                }
                let response = setting::zoom_stop_at_model(app, ui).backing_on_hover_text(tr!("prefs.zoom_stop_at_model_tip"));
                crate::scenario::publish_target("prefs:zoom_stop_at_model", response.rect);
            });
        });
        let mut labels = vec!["ui.wheel_zoom_speed", "prefs.trackpad_zoom_modifier"];
        if cfg!(target_arch = "wasm32") {
            labels.push("prefs.browser_scroll_wheel");
        }
        let label_width = labels.into_iter().map(|id| ui_kit::ContentWidth::label(ui, app.tr_by_id(id))).fold(0.0, f32::max);
        ui_kit::settings_form(ui, label_width, |ui| {
            setting::wheel_zoom_speed(app, ui);
            if cfg!(target_arch = "wasm32") {
                ui_kit::row(ui, tr!(app, "prefs.browser_scroll_wheel"), |ui| {
                    let choice = &mut app.preferences.browser_scroll_wheel;
                    let label_id = |value| match value {
                        BrowserScrollWheel::Automatic => "prefs.browser_scroll_wheel.automatic",
                        BrowserScrollWheel::AlwaysZoom => "prefs.browser_scroll_wheel.always_zoom",
                        BrowserScrollWheel::AlwaysPan => "prefs.browser_scroll_wheel.always_pan",
                    };
                    ui_kit::settings_control_width(ui, t.space_24 * 7.0 + t.space_12, |ui| {
                        let response =
                            ui_kit::dropdown_menu(ui, "pref_browser_scroll_wheel", solidcraft_ui_text::tr_by_id(label_id(*choice)), |ui| {
                                for (id, value) in [
                                    ("automatic", BrowserScrollWheel::Automatic),
                                    ("always_zoom", BrowserScrollWheel::AlwaysZoom),
                                    ("always_pan", BrowserScrollWheel::AlwaysPan),
                                ] {
                                    if ui_kit::list_picker(ui, id, solidcraft_ui_text::tr_by_id(label_id(value)), *choice == value).clicked() {
                                        *choice = value;
                                    }
                                }
                            })
                            .backing_on_hover_text(tr!("prefs.browser_scroll_wheel.help"));
                        crate::scenario::publish_target("prefs:browser_scroll_wheel", response.rect);
                    });
                });
            }
            ui_kit::row(ui, tr!(app, "prefs.trackpad_zoom_modifier"), |ui| {
                let platform = crate::tool_modifiers::Platform::of(ui.ctx());
                let choice = &mut app.preferences.trackpad_zoom_modifier;
                ui_kit::settings_control_width(ui, t.space_24 * 7.0 + t.space_12, |ui| {
                    let response =
                        ui_kit::dropdown_menu(ui, "pref_trackpad_zoom_modifier", solidcraft_ui_text::tr_by_id(choice.label_id(platform)), |ui| {
                            for (index, value) in TrackpadZoomModifier::ALL.into_iter().enumerate() {
                                if ui_kit::list_picker(
                                    ui,
                                    &format!("trackpad_zoom_modifier_{index}"),
                                    solidcraft_ui_text::tr_by_id(value.label_id(platform)),
                                    *choice == value,
                                )
                                .clicked()
                                {
                                    *choice = value;
                                }
                            }
                        })
                        .backing_on_hover_text(tr!("prefs.trackpad_zoom_modifier.help"));
                    crate::scenario::publish_target("prefs:trackpad_zoom_modifier", response.rect);
                });
            });
        });
    });
}

/// The Signed axes card: the navigator as the default view poses it.
fn paint_signed_axes(p: &egui::Painter, rect: egui::Rect) {
    ui_kit::paint_navigation_axes(p, rect, &crate::viewport::navigator_axes(&solidcraft_viewport::Camera::default()));
}

fn view(app: &mut SolveApp, ui: &mut egui::Ui, t: &Tokens) {
    ui_kit::settings_section(ui, "navigation_view", tr!(app, "ui.tab_view"), |ui| {
        let options = [
            ui_kit::PictureChoice { key: "Signed axes", label: tr!(app, "prefs.navigation.axes_signed"), figure: paint_signed_axes },
            ui_kit::PictureChoice { key: "Custom", label: solidcraft_ui_text::tr_label("Custom"), figure: ui_kit::paint_navigation_custom },
        ];
        if let Some(index) = ui_kit::settings_picture_choices_sized(
            ui,
            "navigator",
            tr!(app, "View navigator"),
            &options,
            NavigatorStyle::ALL.iter().position(|s| *s == app.preferences.navigator_style).unwrap_or_default(),
            true,
            ui_kit::PictureChoiceSize { width: t.space_24 * 8.0 - t.space_2, aspect: 178.0 / 115.0, caption: true },
        ) {
            app.preferences.navigator_style = NavigatorStyle::ALL.get(index).copied().unwrap_or_default();
        }
        if let Some(all) = ["Signed axes", "Custom"]
            .into_iter()
            .map(|key| crate::scenario::rect_of(&format!("prefs:navigator:{key}")))
            .collect::<Option<Vec<_>>>()
            .and_then(|rects| rects.into_iter().reduce(egui::Rect::union))
        {
            crate::scenario::publish_target("prefs:navigator", all);
        }
        if app.preferences.navigator_style == NavigatorStyle::Custom && app.view_gizmo.shape.is_none() {
            ui_kit::text(ui, tr!(app, "view_gizmo.pick_body_hint"), ui_kit::Text::Note("navigator_body_hint"));
        }
        setting::look_at_anim(app, ui);
        let width =
            ["ui.animation_speed", "prefs.home_fit_size"].into_iter().map(|id| ui_kit::ContentWidth::label(ui, app.tr_by_id(id))).fold(0.0, f32::max);
        ui_kit::settings_form(ui, width, |ui| {
            setting::look_at_speed(app, ui);
            let (label, note) = (tr!(app, "prefs.home_fit_size").to_owned(), tr!(app, "prefs.home_fit_size_note").to_owned());
            ui_kit::row(ui, &label, |ui| {
                let response = ui_kit::slider(
                    ui,
                    &mut app.preferences.home_fit_size,
                    0.1..=1.0,
                    ui_kit::Slider { step: Some(0.05), format: |v| format!("{:.0} %", v * 100.0), ..Default::default() },
                );
                crate::scenario::publish_rect("prefs:home_fit_size", response.rect);
                response.backing_on_hover_text(note);
            });
        });
        let (label, note) = (tr!(app, "prefs.navigator_fit").to_owned(), tr!(app, "prefs.navigator_fit_note").to_owned());
        let response = ui_kit::checkbox(ui, &label, &mut app.preferences.navigator_fit).backing_on_hover_text(note);
        crate::scenario::publish_target("prefs:navigator_fit", response.rect);
        let (label, help) = (tr!(app, "prefs.navigator_turn_around").to_owned(), tr!(app, "prefs.navigator_turn_around_help").to_owned());
        let response = ui_kit::checkbox(ui, &label, &mut app.preferences.navigator_turn_around).backing_on_hover_text(help);
        crate::scenario::publish_target("prefs:navigator_turn_around", response.rect);
        let (label, note) = (tr!(app, "prefs.keep_hover_while_navigating").to_owned(), tr!(app, "prefs.keep_hover_while_navigating_note").to_owned());
        let response = ui_kit::checkbox(ui, &label, &mut app.preferences.keep_hover_while_navigating).backing_on_hover_text(note);
        crate::scenario::publish_target("prefs:keep_hover_while_navigating", response.rect);
        let (label, note) = (tr!(app, "prefs.invert_navigator_arrows").to_owned(), tr!(app, "prefs.invert_navigator_arrows_note").to_owned());
        let response = ui_kit::checkbox(ui, &label, &mut app.preferences.invert_navigator_arrows).backing_on_hover_text(note);
        crate::scenario::publish_target("prefs:invert_navigator_arrows", response.rect);
        let (label, note) = (tr!(app, "prefs.invert_curved_roll_arrows").to_owned(), tr!(app, "prefs.invert_curved_roll_arrows_note").to_owned());
        let response = ui_kit::checkbox(ui, &label, &mut app.preferences.invert_curved_roll_arrows).backing_on_hover_text(note);
        crate::scenario::publish_target("prefs:invert_curved_roll_arrows", response.rect);
        setting::browser_arrow_keys(app, ui);
    });
}

/// One row per mouse button: what dragging it does, with an optional key held. The side buttons
/// are here too; a plain click on one still goes Back.
fn button_rows(app: &mut SolveApp, ui: &mut egui::Ui) {
    ui_kit::settings_inline_note(ui, tr!(app, "nav.buttons.help"));
    // The further buttons (6 and up) of a mouse with many have a row once they are mapped.
    let buttons: Vec<NavButton> = NavButton::ALL.into_iter().chain(NavButton::mapped_numbered(&app.preferences)).collect();
    let actions = [
        msg!("nav.buttons.as_preset"),
        msg!("nav.buttons.nothing"),
        msg!("prefs.gesture_orbit"),
        msg!("prefs.gesture_pan"),
        msg!("prefs.gesture_zoom"),
    ]
    .map(solidcraft_ui_text::tr);
    let keys = [tr!("nav.buttons.no_key"), tr!("prefs.shift"), "Ctrl/Cmd", "Alt/Option"];
    let columns = [
        ui_kit::Column::new(tr!("ui.3d_mouse_buttons"), 1.0)
            .flex()
            .min_content_width(buttons.iter().map(|b| ui_kit::ContentWidth::label(ui, &button_label(*b))).fold(0.0, f32::max)),
        ui_kit::Column::new(solidcraft_ui_text::tr_label("Actions"), 1.5).flex().min_content_width(ui_kit::ContentWidth::dropdown(ui, &actions)),
        ui_kit::Column::new(tr!("prefs.navigation.held_key"), 1.0).flex().min_content_width(ui_kit::ContentWidth::dropdown(ui, &keys)),
    ];
    let mut shown = Vec::new();
    ui_kit::table_custom(ui, "nav_buttons", &columns, "", |ui, table| {
        if !ui_kit::settings_search::suppress_chrome(ui) {
            table.headers(ui, |_, _| false);
        }
        for button in buttons {
            let name = button_label(button);
            ui_kit::settings_search::set_control(ui, &name);
            let show = ui_kit::settings_search::visible(ui, &[&name]);
            let draw = |ui: &mut egui::Ui| {
                table.row(ui, button.id(), false, |row| {
                    row.cell(|ui| ui_kit::text(ui, &name, ui_kit::Text::Cell));
                    let side = button.is_side();
                    let current = nav_choice(&app.preferences, button);
                    let action_text = match current {
                        None => {
                            if side {
                                tr!("nav.buttons.nothing")
                            } else {
                                tr!("nav.buttons.as_preset")
                            }
                        }
                        Some(NavChoice { mode: Some(NavMode::Orbit), .. }) => tr!("prefs.gesture_orbit"),
                        Some(NavChoice { mode: Some(NavMode::Pan), .. }) => tr!("prefs.gesture_pan"),
                        Some(NavChoice { mode: Some(NavMode::Zoom), .. }) => tr!("prefs.gesture_zoom"),
                        Some(NavChoice { mode: None, .. }) => tr!("nav.buttons.nothing"),
                    };
                    let keys = current.map_or(NavKeys::NONE, |c| c.keys);
                    let mut next: Option<Option<NavChoice>> = None;
                    row.cell(|ui| {
                        ui_kit::named_control(ui, &name, |ui| {
                            let response = ui_kit::dropdown_menu(ui, ("pref_nav_button", button.id()), action_text, |ui| {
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
                                    if ui_kit::list_picker(ui, label, solidcraft_ui_text::tr_by_id(label), on).clicked() {
                                        next = Some(pick.map(|mode| NavChoice { keys, mode }));
                                    }
                                }
                            });
                            crate::scenario::publish_target(&format!("prefs:nav_button:{}", button.id()), response.rect);
                        })
                    });
                    row.cell(|ui| {
                        ui_kit::named_control(ui, &name, |ui| {
                            if current.is_some_and(|c| c.mode.is_some()) {
                                let key_text = key_label(keys);
                                let response = ui_kit::dropdown_menu(ui, ("pref_nav_button_keys", button.id()), &key_text, |ui| {
                                    for (pick, label) in [
                                        (NavKeys::NONE, tr!("nav.buttons.no_key")),
                                        (NavKeys { shift: true, ctrl: false, alt: false }, tr!("prefs.shift")),
                                        (NavKeys { shift: false, ctrl: true, alt: false }, "Ctrl/Cmd"),
                                        (NavKeys { shift: false, ctrl: false, alt: true }, "Alt/Option"),
                                    ] {
                                        if ui_kit::list_picker(ui, label, label, keys == pick).clicked() {
                                            next = current.map(|c| Some(NavChoice { keys: pick, ..c }));
                                        }
                                    }
                                });
                                crate::scenario::publish_target(&format!("prefs:nav_button_keys:{}", button.id()), response.rect);
                            }
                        })
                    });
                    if let Some(choice) = next {
                        match choice {
                            Some(choice) => app.preferences.nav_button_map.insert(button.id().to_owned(), choice.text()),
                            None => app.preferences.nav_button_map.remove(button.id()),
                        };
                    }
                })
            };
            if show {
                ui_kit::settings_search::push_passthrough(ui);
                let response = ui_kit::named_control(ui, &name, draw);
                ui_kit::settings_search::pop_passthrough(ui);
                shown.push((name, response.rect));
            } else {
                ui_kit::settings_search::run_hidden(ui, &name, draw);
                ui_kit::settings_search::recheck(ui, &[&name]);
            }
        }
    });
    // Search reveals belong to the enclosing vertical scroller, outside the table's viewport.
    for (name, rect) in shown {
        ui_kit::settings_search::remember(ui, &name, rect);
        ui_kit::settings_search::follow(ui, &name, rect);
        crate::scenario::publish_target(&format!("dialog:row:{name}"), rect);
    }
    let reset = ui_kit::button(ui, tr!(app, "nav.buttons.reset"), ui_kit::Button::Enabled(!app.preferences.nav_button_map.is_empty()));
    crate::scenario::publish_target("prefs:nav_button_reset", reset.rect);
    if reset.clicked() && !app.preferences.nav_button_map.is_empty() {
        app.preferences.nav_button_map.clear();
    }
}

pub(super) fn button_label(button: NavButton) -> String {
    let id = match button {
        NavButton::Left => "prefs.button_left",
        NavButton::Middle => "prefs.button_middle",
        NavButton::Right => "prefs.button_right",
        NavButton::Extra1 => "nav.buttons.extra1",
        NavButton::Extra2 => "nav.buttons.extra2",
        NavButton::Numbered(n) => return tr!("nav.buttons.numbered", number = &n.to_string()),
    };
    solidcraft_ui_text::tr_by_id(id).to_owned()
}

/// The held keys a choice needs, as the second drop-down shows them.
fn key_label(keys: NavKeys) -> String {
    let mut parts = Vec::new();
    if keys.shift {
        parts.push(tr!("prefs.shift"));
    }
    if keys.ctrl {
        parts.push("Ctrl/Cmd");
    }
    if keys.alt {
        parts.push("Alt/Option");
    }
    if parts.is_empty() { tr!("nav.buttons.no_key").to_owned() } else { parts.join("+") }
}
