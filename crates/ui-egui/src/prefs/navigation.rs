//! Navigation preferences, composed from indexed shared controls and canonical figures.
use super::*;
use crate::nav_bindings::{self as nb, Binding, Gesture, NavAction, Trigger, WheelAxis, ZoomAxis};

/// The Navigation page of Preferences: the mouse mapping and what each action is bound to, Orbit
/// around, orbit style, wheel and trackpad settings (the two-finger twist among them) and the view
/// settings.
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

/// The bindings editor's own state: the binding being changed or added, a binding waiting for
/// "Use anyway", the last message, and a change waiting to replace the Custom mapping.
#[derive(Clone, Default)]
struct Editor {
    /// The action, the binding being changed (none: a new one being added) and its changed copy.
    editing: Option<(NavAction, Option<Binding>, Binding)>,
    /// A binding another action has: the action, what it replaces, the binding.
    pending: Option<(NavAction, Option<Binding>, Binding)>,
    message: Option<String>,
    /// A change made on a mapping while a Custom one exists, waiting for "Overwrite Custom".
    replace: Option<Change>,
    /// The mapping in use when the editor was last shown (`nav`, Custom in use): choosing
    /// another one, here or in the status bar, closes the editor.
    mapping: Option<(String, bool)>,
}

/// A change to the bindings, as the editor makes it.
#[derive(Clone, Copy)]
enum Change {
    /// The action, the binding it replaces, the binding, and whether to take it from another action.
    Set(NavAction, Option<Binding>, Binding, bool),
    Remove(NavAction, Binding),
}

fn editor_id() -> egui::Id {
    egui::Id::unique("prefs_nav_bindings_editor")
}

/// A button's name.
fn button_name(button: NavButton) -> String {
    match button {
        NavButton::Left => tr!("nav.button.left").to_owned(),
        NavButton::Middle => tr!("nav.button.middle").to_owned(),
        NavButton::Right => tr!("nav.button.right").to_owned(),
        NavButton::Extra1 => tr!("nav.button.back").to_owned(),
        NavButton::Extra2 => tr!("nav.button.forward").to_owned(),
        NavButton::Numbered(n) => tr!("nav.button.numbered", number = &n.to_string()),
    }
}

/// The keys of `keys` as keycap parts, as this platform names them (Cmd and Option on macOS).
fn key_parts(keys: nb::Keys) -> Vec<String> {
    let mut parts = Vec::new();
    if keys.shift {
        parts.push(tr!("prefs.shift").to_owned());
    }
    if keys.ctrl {
        parts.push("Ctrl/Cmd".to_owned());
    }
    if keys.alt {
        parts.push("Alt/Option".to_owned());
    }
    if let Some(key) = keys.key {
        parts.push(key.name().to_owned());
    }
    parts
}

/// A binding as its keycaps show it: the keys, then what is done (`Ctrl+Right drag`), then its
/// options.
pub(crate) fn binding_label(b: &Binding) -> String {
    let what = match b.trigger {
        Trigger::Buttons(set, gesture) => {
            let buttons: Vec<String> = set.buttons().map(button_name).collect();
            let (rest, last) = match buttons.split_last() {
                Some((last, rest)) => (rest.to_vec(), last.clone()),
                None => (Vec::new(), String::new()),
            };
            let done = match gesture {
                Gesture::Drag => tr!("nav.binding.drag", button = &last),
                Gesture::Click => tr!("nav.binding.click", button = &last),
            };
            // Several buttons dragged together are one keycap: "Middle + Right drag".
            let mut parts = rest;
            parts.push(done);
            parts.join(" + ")
        }
        Trigger::Wheel(WheelAxis::Vertical) => tr!("nav.binding.wheel").to_owned(),
        Trigger::Wheel(WheelAxis::Side) => tr!("nav.binding.side_wheel").to_owned(),
        Trigger::Move => tr!("nav.binding.move").to_owned(),
    };
    // The zoom direction is the editor's to show, not the keycap's.
    let mut parts = key_parts(b.keys);
    parts.push(what);
    parts.join("+")
}

fn action_name(action: NavAction) -> &'static str {
    match action {
        NavAction::Select => tr!("prefs.select"),
        NavAction::ContextMenu => tr!("prefs.context_menu"),
        NavAction::Orbit => tr!("prefs.gesture_orbit"),
        NavAction::Pan => tr!("prefs.gesture_pan"),
        NavAction::Zoom => tr!("prefs.gesture_zoom"),
        NavAction::Roll => tr!("nav.action.roll"),
    }
}

fn action_help(action: NavAction) -> &'static str {
    match action {
        NavAction::Select => tr!("nav.action.select.help"),
        NavAction::ContextMenu => tr!("nav.action.context_menu.help"),
        NavAction::Orbit => tr!("nav.action.orbit.help"),
        NavAction::Pan => tr!("nav.action.pan.help"),
        NavAction::Zoom => tr!("nav.action.zoom.help"),
        NavAction::Roll => tr!("nav.action.roll.help"),
    }
}

fn mouse(app: &mut SolveApp, ui: &mut egui::Ui, t: &Tokens) {
    ui_kit::settings_section(ui, "mouse", tr!(app, "prefs.mouse_heading"), |ui| {
        let mut ed: Editor = ui.data(|d| d.get_temp(editor_id())).unwrap_or_default();
        preset_row(app, ui, t);
        let mapping = || Some((app.preferences.nav.clone(), app.preferences.nav_custom));
        if ed.mapping != mapping() {
            ed = Editor::default();
        }
        binding_rows(app, ui, t, &mut ed);
        // The editor's own changes (starting the Custom mapping) keep it open.
        ed.mapping = Some((app.preferences.nav.clone(), app.preferences.nav_custom));
        ui.data_mut(|d| d.insert_temp(editor_id(), ed));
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
        setting::radial_context_menu(app, ui).backing_on_hover_text(tr!("prefs.navigation.radial_help"));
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
        crate::mouse_gesture::nav_rows(app, ui, t);
    });
}

/// The mouse mapping: the presets and the Custom one. Switching asks nothing: the Custom mapping
/// stays, to be chosen again.
fn preset_row(app: &mut SolveApp, ui: &mut egui::Ui, t: &Tokens) {
    // The bindings below say what each mapping does; only the Touchpad has more to tell.
    let help = (app.preferences.nav == TOUCHPAD_NAV).then(|| tr!(app, "nav.touchpad.help").to_owned());
    let custom = solidcraft_ui_text::tr_label("Custom");
    let width = ui_kit::ContentWidth::label(ui, tr!(app, "prefs.mouse_mapping")) + t.space_16 + t.space_4;
    ui_kit::settings_form(ui, width, |ui| {
        let label = tr!(app, "prefs.mouse_mapping");
        let control = |ui: &mut egui::Ui| {
            // As wide as the longest mapping name.
            let width = NAV_PRESETS
                .iter()
                .map(|preset| preset.translated_label())
                .chain([custom])
                .map(|label| ui_kit::ContentWidth::dropdown(ui, &[label]))
                .fold(t.space_24 * 9.0 + t.space_4, f32::max);
            ui_kit::settings_control_width(ui, width, |ui| {
                let using_custom = app.preferences.nav_custom;
                let current = nav_preset(&app.preferences.nav);
                let custom_help = tr!("nav.bindings.custom_help", preset = nav_preset(nb::custom_base(&app.preferences)).translated_label());
                let shown = if using_custom { custom } else { current.translated_label() };
                let response = ui_kit::dropdown_menu(ui, "pref_nav", shown, |ui| {
                    for preset in NAV_PRESETS {
                        if ui_kit::list_picker(ui, preset.id, preset.translated_label(), !using_custom && app.preferences.nav == preset.id)
                            .backing_on_hover_text(preset.translated_help())
                            .clicked()
                        {
                            choose_nav_preset(&mut app.preferences, preset);
                        }
                    }
                    // Always offered: before there is one it starts with no bindings to add to.
                    let pick_help = if nb::custom_exists(&app.preferences) { custom_help.clone() } else { tr!(app, "nav.bindings.custom_new_help").to_owned() };
                    if ui_kit::list_picker(ui, nb::CUSTOM, custom, using_custom).backing_on_hover_text(&pick_help).clicked() {
                        nb::choose_custom(&mut app.preferences);
                    }
                });
                crate::scenario::publish_target("dialog:Pan, zoom, orbit", response.rect);
                crate::scenario::publish_target("prefs:nav", response.rect);
                response.backing_on_hover_text(if using_custom { custom_help.as_str() } else { current.translated_help() });
            });
        };
        match &help {
            Some(help) => ui_kit::settings_row_help(ui, label, help, control),
            None => ui_kit::row(ui, label, control),
        }
    });
}

/// One row per action with its bindings as keycaps (the Keyboard Shortcuts page's rows): ＋ adds
/// a binding and opens it to choose its buttons and keys, a keycap opens it for changing.
fn binding_rows(app: &mut SolveApp, ui: &mut egui::Ui, t: &Tokens, ed: &mut Editor) {
    let filtering = crate::ui_kit::settings_search::querying(ui);
    let gestures = crate::mouse_gesture::active(app);
    for action in NavAction::ALL {
        let table = nb::table(&app.preferences);
        let bindings: Vec<Binding> = table.of(action).map(|e| e.binding).collect();
        let editable = !action.locked();
        let mut slots: Vec<ui_kit::BindingSlot> = bindings.iter().map(|b| ui_kit::BindingSlot { text: binding_label(b), empty: false }).collect();
        if slots.is_empty() || (editable && bindings.len() < nb::MAX_PER_ACTION) {
            slots.push(ui_kit::BindingSlot { text: String::new(), empty: true });
        }
        // The binding open in the editor is marked; a new one shows on the add cap.
        let open = ed.editing.filter(|(a, _, _)| *a == action).map(|(_, original, _)| original.and_then(|o| bindings.iter().position(|b| *b == o)).unwrap_or(bindings.len()));
        let adding = open.filter(|i| *i == bindings.len());
        let note = if !editable {
            Some(tr!(app, "nav.bindings.locked").to_owned())
        } else if gestures && bindings.iter().any(|b| matches!(b.trigger, Trigger::Buttons(set, _) if set.contains(NavButton::Right))) {
            Some(tr!(app, "nav.bindings.gestures_have_right").to_owned())
        } else {
            None
        };
        let label = action_name(action);
        let search_label = format!("{label} · {}", slots.iter().map(|s| s.text.as_str()).collect::<Vec<_>>().join(", "));
        // A settings search shows only the rows it finds, by the action or its bindings.
        if filtering && !crate::ui_kit::settings_search::matches_text(&crate::ui_kit::settings_search::query(ui), &[label, &search_label]) {
            continue;
        }
        if let Some(slot) = adding.and_then(|i| slots.get_mut(i)) {
            slot.text = tr!(app, "nav.bindings.new").to_owned();
        }
        let row = ui_kit::BindingRow {
            id: action.id(),
            label,
            note,
            hover: action_help(action),
            slots,
            editing: editable,
            recording: adding,
            selected: open.filter(|i| Some(*i) != adding),
            unassigned: tr!("prefs.shortcuts_not_assigned"),
            cap_hint: tr!("nav.bindings.cap_hint"),
            actions: Vec::new(),
            prefix: "nav_binding",
            handle: "nav_binding",
            search_label: &search_label,
            filtering,
        };
        // As wide as the page shows, so a long binding wraps or scrolls in its row instead of
        // widening the page.
        let shown = (ui.clip_rect().right() - ui.cursor().left()).clamp(0.0, ui.available_width());
        let event = ui.scope(|ui| {
            ui.set_max_width(shown);
            ui_kit::binding_row(ui, &row)
        });
        match event.inner {
            // The open binding's keycap closes the editor again.
            Some(ui_kit::BindingEvent::Slot(slot)) if open == Some(slot) => *ed = Editor { mapping: ed.mapping.take(), ..Editor::default() },
            Some(ui_kit::BindingEvent::Slot(slot)) => {
                ed.message = None;
                ed.pending = None;
                ed.replace = None;
                ed.editing = Some(match bindings.get(slot) {
                    Some(b) => (action, Some(*b), *b),
                    None => (action, None, nb::new_binding()),
                });
            }
            Some(ui_kit::BindingEvent::Action(_)) | None => {}
        }
        if ed.editing.is_some_and(|(a, _, _)| a == action) {
            edit_panel(app, ui, t, ed, action);
        }
    }
}

/// Makes `change`, in the Custom mapping. On a preset while a Custom mapping exists, it waits for
/// "Overwrite Custom" (`confirmed`). Whether it was made.
fn apply_change(app: &mut SolveApp, ed: &mut Editor, change: Change, confirmed: bool) -> bool {
    if !app.preferences.nav_custom && nb::custom_exists(&app.preferences) {
        if !confirmed {
            ed.replace = Some(change);
            return false;
        }
        nb::start_custom(&mut app.preferences);
    }
    ed.replace = None;
    match change {
        Change::Remove(action, binding) => {
            nb::remove(&mut app.preferences, action, binding);
            true
        }
        Change::Set(action, replacing, binding, force) => commit(app, ed, action, replacing, binding, force),
    }
}

/// Sets what the editor gave, or explains why not; a binding another action has waits for "Use
/// anyway".
fn commit(app: &mut SolveApp, ed: &mut Editor, action: NavAction, replacing: Option<Binding>, binding: Binding, force: bool) -> bool {
    match nb::set(&mut app.preferences, action, replacing, binding, force) {
        Ok(()) => {
            ed.pending = None;
            true
        }
        Err(nb::Refusal::Taken(other)) => {
            ed.message = Some(tr!("nav.bindings.used_by", binding = &binding_label(&binding), action = action_name(other)));
            ed.pending = Some((action, replacing, binding));
            false
        }
        Err(nb::Refusal::Unfit(why)) => {
            ed.message = Some(solidcraft_ui_text::tr_by_id(why).to_owned());
            false
        }
        Err(nb::Refusal::Full) => {
            ed.message = Some(tr!("nav.bindings.full", count = &nb::MAX_PER_ACTION.to_string()));
            false
        }
    }
}

/// The binding being added or changed: its buttons and keys, for Zoom the wheels too, and its
/// options.
fn edit_panel(app: &mut SolveApp, ui: &mut egui::Ui, t: &Tokens, ed: &mut Editor, action: NavAction) {
    let Some((_, original, mut draft)) = ed.editing else { return };
    let name = |control: &str| format!("prefs:nav_binding_editor:{control}");
    ui_kit::settings_card(ui, |ui| {
        ui.spacing_mut().item_spacing = egui::vec2(t.space_8, t.space_4);
        // Zoom and Roll also take the wheels.
        if matches!(action, NavAction::Zoom | NavAction::Roll) {
            let buttons = match draft.trigger {
                Trigger::Buttons(set, _) => set,
                // A drag of no button yet: nothing chosen until a button is.
                _ => nb::ButtonSet::EMPTY,
            };
            let gestures = [
                (tr!("nav.bindings.edit.drag"), Trigger::Buttons(buttons, Gesture::Drag)),
                (tr!("nav.binding.wheel"), Trigger::Wheel(WheelAxis::Vertical)),
                (tr!("nav.binding.side_wheel"), Trigger::Wheel(WheelAxis::Side)),
            ];
            let labels: Vec<&str> = gestures.iter().map(|(l, _)| *l).collect();
            let same_kind = |a: Trigger, b: Trigger| matches!((a, b), (Trigger::Buttons(..), Trigger::Buttons(..))) || a == b;
            let mut selected = gestures.iter().position(|(_, g)| same_kind(*g, draft.trigger)).unwrap_or(0);
            ui_kit::row(ui, tr!(app, "nav.bindings.edit.using"), |ui| {
                if ui_kit::segmented(ui, &mut selected, &labels, ui_kit::Segments { intrinsic: true, ..Default::default() })
                    && let Some((_, g)) = gestures.get(selected)
                {
                    draft.trigger = *g;
                }
            });
        }
        // The buttons dragged; two or more are a chord.
        if let Trigger::Buttons(set, gesture) = draft.trigger {
            ui.horizontal_wrapped(|ui| {
                ui_kit::text(ui, tr!(app, "nav.bindings.edit.buttons"), ui_kit::Text::Cell);
                for button in [NavButton::Left, NavButton::Middle, NavButton::Right, NavButton::Extra2, NavButton::Extra1] {
                    let mut on = set.contains(button);
                    let response = ui_kit::checkbox(ui, &button_name(button), &mut on);
                    crate::scenario::publish_target(&name(button.id()), response.rect);
                    if response.changed() {
                        let set = if on { set.with(button) } else { set.without(button) };
                        if !set.is_empty() {
                            draft.trigger = Trigger::Buttons(set, gesture);
                        }
                    }
                }
            });
        }
        // The keys held.
        ui.horizontal_wrapped(|ui| {
            ui_kit::text(ui, tr!(app, "nav.bindings.edit.keys"), ui_kit::Text::Cell);
            // Named for every platform: the same keys are Cmd and Option on macOS.
            for (label, field) in [(tr!("prefs.shift"), 0), ("Ctrl/Cmd", 1), ("Alt/Option", 2)] {
                let mut on = [draft.keys.shift, draft.keys.ctrl, draft.keys.alt][field];
                let response = ui_kit::checkbox(ui, label, &mut on);
                crate::scenario::publish_target(&name(["shift", "ctrl", "alt"][field]), response.rect);
                if response.changed() {
                    match field {
                        0 => draft.keys.shift = on,
                        1 => draft.keys.ctrl = on,
                        _ => draft.keys.alt = on,
                    }
                }
            }
        });
        // A drag from empty space only; a plain left one must be.
        if matches!(draft.trigger, Trigger::Buttons(_, Gesture::Drag)) {
            let forced = matches!(draft.trigger, Trigger::Buttons(set, _) if set == nb::ButtonSet::one(NavButton::Left)) && draft.keys.is_empty();
            if forced {
                draft.empty_only = true;
            }
            ui.add_enabled_ui(!forced, |ui| {
                let response = ui_kit::checkbox(ui, tr!(app, "nav.bindings.edit.empty"), &mut draft.empty_only).backing_on_hover_text(tr!(app, "nav.bindings.edit.empty_help"));
                crate::scenario::publish_target(&name("empty"), response.rect);
            });
        } else {
            draft.empty_only = false;
        }
        if action == NavAction::Zoom && matches!(draft.trigger, Trigger::Buttons(_, Gesture::Drag)) {
            let labels = [tr!("nav.bindings.edit.vertical"), tr!("nav.bindings.edit.horizontal"), tr!("nav.bindings.edit.both")];
            let axes = [ZoomAxis::Vertical, ZoomAxis::Horizontal, ZoomAxis::Either];
            let mut selected = axes.iter().position(|a| *a == draft.zoom_axis).unwrap_or(0);
            ui_kit::row(ui, tr!(app, "nav.bindings.edit.direction"), |ui| {
                if ui_kit::segmented(ui, &mut selected, &labels, ui_kit::Segments { intrinsic: true, ..Default::default() }) {
                    draft.zoom_axis = axes.get(selected).copied().unwrap_or_default();
                }
            });
        } else {
            draft.zoom_axis = ZoomAxis::Vertical;
        }
        // Each change applies at once; one that can't waits in the editor with its message (or
        // for "Use anyway" / "Overwrite Custom") while the binding stays as it was.
        let changed = ed.editing.is_some_and(|(_, _, shown)| shown != draft);
        if let Some(editing) = ed.editing.as_mut() {
            editing.2 = draft;
        }
        if changed {
            ed.message = None;
            ed.pending = None;
            ed.replace = None;
            // A new binding is made once its input is chosen, not before.
            if Some(draft) != original && nb::chosen(&draft) {
                let change = Change::Set(action, original, draft, false);
                if apply_change(app, ed, change, false) {
                    applied(ed, change);
                }
            }
        }
        // Remove, and beside it what the last change met: a message, "Use binding here anyway",
        // "Overwrite Custom", where the binding being changed is in view.
        ui.horizontal_wrapped(|ui| {
            if let Some(old) = original {
                let remove = ui_kit::button(ui, tr!(app, "nav.bindings.edit.remove"), ui_kit::Button::Normal);
                crate::scenario::publish_target(&name("remove"), remove.rect);
                if remove.clicked() {
                    ed.message = None;
                    ed.pending = None;
                    let change = Change::Remove(action, old);
                    if apply_change(app, ed, change, false) {
                        applied(ed, change);
                    }
                }
            }
            outcome(app, ui, ed);
        });
    });
}

/// After `change` was made: a set binding stays open in the editor as the one now in the table,
/// a removed one closes it.
fn applied(ed: &mut Editor, change: Change) {
    ed.message = None;
    ed.pending = None;
    ed.replace = None;
    match change {
        Change::Set(action, _, binding, _) => ed.editing = Some((action, Some(binding), binding)),
        Change::Remove(..) => ed.editing = None,
    }
}

/// Puts the editor back to the binding as it is in the table (a new one not yet added closes).
fn revert(ed: &mut Editor) {
    ed.message = None;
    ed.pending = None;
    ed.replace = None;
    ed.editing = match ed.editing {
        Some((action, Some(original), _)) => Some((action, Some(original), original)),
        _ => None,
    };
}

/// The last change's message, and for a binding another action has, Use anyway and Cancel.
fn outcome(app: &mut SolveApp, ui: &mut egui::Ui, ed: &mut Editor) {
    if let Some(m) = &ed.message {
        ui_kit::text(ui, m, ui_kit::Text::Report("nav_binding_message", true));
    }
    if let Some(change) = ed.replace {
        ui_kit::text(ui, tr!(app, "nav.bindings.replace_prompt"), ui_kit::Text::Report("nav_replace_prompt", true));
        ui.horizontal_wrapped(|ui| {
            let cancel = ui_kit::button(ui, app.tr_label("Cancel"), ui_kit::Button::Normal);
            crate::scenario::publish_target("prefs:nav_binding_replace_cancel", cancel.rect);
            let replace = ui_kit::button(ui, tr!(app, "nav.bindings.replace"), ui_kit::Button::Normal);
            crate::scenario::publish_target("prefs:nav_binding_replace", replace.rect);
            if replace.clicked() {
                if apply_change(app, ed, change, true) {
                    applied(ed, change);
                }
            } else if cancel.clicked() {
                revert(ed);
            }
        });
    }
    let Some((action, replacing, binding)) = ed.pending else { return };
    ui.horizontal_wrapped(|ui| {
        let anyway = ui_kit::button(ui, tr!(app, "nav.bindings.use_anyway"), ui_kit::Button::Normal);
        crate::scenario::publish_target("prefs:nav_binding_use_anyway", anyway.rect);
        let cancel = ui_kit::button(ui, app.tr_label("Cancel"), ui_kit::Button::Normal);
        crate::scenario::publish_target("prefs:nav_binding_cancel", cancel.rect);
        if anyway.clicked() {
            ed.message = None;
            let change = Change::Set(action, replacing, binding, true);
            if apply_change(app, ed, change, true) {
                applied(ed, change);
            }
        } else if cancel.clicked() {
            revert(ed);
        }
    });
}

fn orbit(app: &mut SolveApp, ui: &mut egui::Ui, t: &Tokens) {
    ui_kit::settings_section(ui, "orbit_pivot", tr!(app, "ui.orbit_around"), |ui| {
        let options = [
            ui_kit::PictureChoice { key: "Origin", label: tr!(app, "ui.origin"), figure: ui_kit::paint_orbit_origin },
            ui_kit::PictureChoice { key: "View center", label: tr!(app, "ui.view_centre"), figure: ui_kit::paint_orbit_centre },
            ui_kit::PictureChoice { key: "Under the cursor", label: tr!(app, "prefs.under_cursor"), figure: ui_kit::paint_orbit_cursor },
        ];
        let selected = match app.preferences.orbit_around {
            OrbitAround::Origin => 0,
            OrbitAround::ViewCentre => 1,
            OrbitAround::Cursor => 2,
        };
        if let Some(index) = ui_kit::settings_picture_choices_sized(
            ui,
            "orbit_around",
            tr!(app, "ui.orbit_around"),
            &options,
            selected,
            true,
            ui_kit::PictureChoiceSize { width: t.space_24 * 8.0 + t.space_4, aspect: 120.0 / 64.0, caption: false },
        ) {
            app.preferences.orbit_around = match index {
                0 => OrbitAround::Origin,
                2 => OrbitAround::Cursor,
                _ => OrbitAround::ViewCentre,
            };
        }
        for option in &options {
            if let Some(rect) = crate::scenario::rect_of(&format!("prefs:orbit_around:{}", option.key)) {
                crate::scenario::publish_target(&format!("prefs:option:{}", option.label), rect);
            }
        }
    });
    ui_kit::settings_section(ui, "orbit_style", tr!(app, "prefs.navigation.orbit_style"), |ui| {
        let label = tr!(app, "ui.orbit");
        let help = tr!(app, "nav.free_orbit.poles_help");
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
        ui.add_enabled_ui(app.preferences.free_orbit, |ui| {
            let response = setting::free_orbit_upright(app, ui).backing_on_hover_text(tr!("nav.free_orbit_upright.help"));
            crate::scenario::publish_target("prefs:free_orbit_upright", response.rect);
        });
        // The keys held during an orbit drag: one turns it into the other style, one snaps it; the
        // two never share a key.
        let free_label = tr!(app, "nav.orbit_style_key.label");
        let snap_label = tr!(app, "nav.orbit_snap_key.label");
        let width = ui_kit::ContentWidth::label(ui, free_label).max(ui_kit::ContentWidth::label(ui, snap_label)) + t.space_16 + t.space_4;
        ui_kit::settings_form(ui, width, |ui| {
            let (free, snap) = (OrbitKey::free(&app.preferences), OrbitKey::snap(&app.preferences));
            if let Some(id) = orbit_key_row(ui, t, free_label, tr!(app, "nav.free_orbit_key.help"), "free_orbit_key", free, snap) {
                app.preferences.free_orbit_key = id.into();
            }
            if let Some(id) = orbit_key_row(ui, t, snap_label, tr!(app, "nav.orbit_snap_key.help"), "orbit_snap_key", snap, free) {
                app.preferences.orbit_snap_key = id.into();
            }
        });
    });
}

/// One orbit key row: a dropdown of the keys, `current` chosen and the one `taken` by the other
/// row unavailable (no key always is). The id of the key picked.
fn orbit_key_row(ui: &mut egui::Ui, t: &Tokens, label: &str, help: &str, target: &str, current: OrbitKey, taken: OrbitKey) -> Option<&'static str> {
    let mut picked = None;
    ui_kit::settings_row_help(ui, label, help, |ui| {
        ui_kit::settings_control_width(ui, t.space_24 * 4.0, |ui| {
            let response = ui_kit::dropdown_menu(ui, format!("pref_{target}"), current.label(), |ui| {
                for &(key, id) in OrbitKey::ALL {
                    let free = key == OrbitKey::Off || key != taken;
                    if ui.add_enabled_ui(free, |ui| ui_kit::list_picker(ui, id, key.label(), current == key)).inner.clicked() {
                        picked = Some(id);
                    }
                }
            });
            crate::scenario::publish_target(&format!("prefs:{target}"), response.rect);
        });
    });
    picked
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
                ui.add_enabled_ui(!touchpad, |ui| {
                    let response = ui_kit::checkbox(ui, tr!("ui.two_finger_scroll_pans"), &mut app.preferences.trackpad_pan)
                        .backing_on_hover_text(if touchpad { tr!("nav.touchpad.scroll") } else { tr!("ui.trackpad_pan_tip") });
                    crate::scenario::publish_target("prefs:trackpad_pan", response.rect);
                });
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
