//! The on-screen keyboard on a tablet or a phone (#24022). A field that takes the keyboard by
//! itself (a sketch tool's value box, a dialog's first value) asks the platform for text input,
//! and on a touch screen that brings up the system keyboard over half the screen. While the app
//! is used with a finger or a pen, a focused field asks for nothing until you tap it; then a
//! value field gets the number pad under it, and any other text field the system keyboard. The
//! pad's Keyboard key hands that field over to the system keyboard, and with the `number_pad`
//! preference off (Preferences, Pen & Touch) every tapped field gets that one. A mouse keeps today's
//! behaviour, and so does a hardware keyboard (its keys still reach the focused field).
//!
//! The pad's keys reach the field as the keys they stand for, next frame, so every field edits
//! as if they were typed. The sketch dimension box draws its own pad (`dim_view`).

use egui::{Event, Key, Modifiers, Pos2, Rect, vec2};

use crate::SolveApp;
use crate::input_sources::Source;
use crate::ui_kit::{Container, PadKey, Surface};
use solidcraft_theme::Tokens;

/// How wide the pad is: four keys a fingertip can hit.
const PAD_WIDTH: f32 = 220.0;

#[derive(Clone, Copy, Default)]
struct State {
    /// The focused field tapped with a finger or a pen: it may have its pad or the keyboard.
    tapped: Option<egui::Id>,
    /// The value field whose pad gave way to the system keyboard.
    keyboard: Option<egui::Id>,
    /// egui's focus rule from before the pad showed: a tap on the pad keeps the field's keyboard.
    surrender_before: Option<egui::SurrenderFocusOn>,
}

fn state_id() -> egui::Id {
    egui::Id::unique("sc_touch_keyboard")
}

/// Let the focused field `id` have the system keyboard, as if it had been tapped (the dimension
/// box's own pad handing over).
pub(crate) fn allow(ctx: &egui::Context, id: egui::Id) {
    ctx.data_mut(|data| data.get_temp_mut_or_default::<State>(state_id()).tapped = Some(id));
}

/// After the frame: the number pad under a tapped value field, and no system keyboard for a
/// field that hasn't been tapped, while the app is used with a finger or a pen.
pub(crate) fn hold(app: &mut SolveApp, ctx: &egui::Context) {
    let mut s = ctx.data(|data| data.get_temp::<State>(state_id())).unwrap_or_default();
    let by_hand = matches!(app.pointers.latest(), Some((Source::Touch | Source::Pen, _)));
    let focused = ctx.memory(|memory| memory.focused());
    s.tapped = s.tapped.filter(|id| Some(*id) == focused);
    s.keyboard = s.keyboard.filter(|id| Some(*id) == focused);
    let mut pad = None;
    if let Some(id) = focused.filter(|_| by_hand) {
        // Not `read_response`: working out a response gives up the field's keyboard on a press
        // elsewhere, a press on the pad included.
        let field = ctx.viewport(|v| v.this_pass.widgets.get(id).or_else(|| v.prev_pass.widgets.get(id)).map(|w| w.rect));
        let tap = ctx.input(|i| (i.pointer.any_pressed() || i.pointer.any_released()).then(|| i.pointer.interact_pos()).flatten());
        if tap.zip(field).is_some_and(|(p, r)| r.contains(p)) {
            s.tapped = Some(id);
        }
        let wants_pad =
            app.preferences.number_pad && s.tapped == Some(id) && s.keyboard != Some(id) && crate::ui_kit::focused_value_field(ctx) == Some(id);
        if let Some(field) = field.filter(|_| wants_pad) {
            let (key, rect) = show_pad(ctx, field);
            pad = Some((rect, field));
            if key == Some(PadKey::Keyboard) {
                s.keyboard = Some(id);
            }
            app.synthetic.extend(key.map(pad_events).unwrap_or_default());
        }
        if s.tapped != Some(id) || pad.is_some() {
            ctx.output_mut(|o| o.ime = None);
        }
    }
    // While the pad shows, a press on it doesn't take the keyboard from the field; a press
    // anywhere else does, as egui's own rule would.
    match (pad.is_some(), s.surrender_before) {
        (true, None) => {
            s.surrender_before = Some(ctx.options(|o| o.input_options.surrender_focus_on));
            ctx.options_mut(|o| o.input_options.surrender_focus_on = egui::SurrenderFocusOn::Never);
        }
        (false, Some(before)) => {
            s.surrender_before = None;
            ctx.options_mut(|o| o.input_options.surrender_focus_on = before);
        }
        _ => {}
    }
    if let (Some((rect, field)), Some(id)) = (pad, focused)
        && let Some(p) = ctx.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten())
        && !rect.contains(p)
        && !field.contains(p)
    {
        ctx.memory_mut(|memory| memory.surrender_focus(id));
    }
    ctx.data_mut(|data| data.insert_temp(state_id(), s));
}

/// The pad under `field` (above it when there's no room below), kept on screen; the key tapped,
/// and where the pad is.
fn show_pad(ctx: &egui::Context, field: Rect) -> (Option<PadKey>, Rect) {
    let area = egui::Id::unique("sc_number_pad_area");
    let t = Tokens::get();
    let size = ctx.memory(|m| m.area_rect(area)).map_or(vec2(PAD_WIDTH, 8.0 * 44.0), |r| r.size());
    let screen = ctx.content_rect();
    let gap = t.space_4;
    let below = field.bottom() + gap;
    let y = if below + size.y <= screen.bottom() { below } else { (field.top() - gap - size.y).max(screen.top()) };
    let x = field.left().min(screen.right() - size.x).max(screen.left());
    let shown = Container::new(ctx, Surface::Popup).area(area).fixed_pos(Pos2::new(x, y)).order(egui::Order::Foreground).show(ctx, |ui| {
        let frame = Container::popup_frame(ui.style()).fill(t.dialog_body).inner_margin(t.space_4);
        Container::show_backing(ui, frame, |ui| {
            ui.set_width(PAD_WIDTH);
            crate::ui_kit::number_pad(ui).0
        })
        .inner
    });
    (shown.inner, shown.response.rect)
}

/// The keys a pad key stands for.
fn pad_events(key: PadKey) -> Vec<Event> {
    let press =
        |key: Key, modifiers: Modifiers| [true, false].map(|pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
    match key {
        PadKey::Insert(text) => vec![Event::Text(text.to_owned())],
        PadKey::Backspace => press(Key::Backspace, Modifiers::NONE).to_vec(),
        PadKey::Clear => [press(Key::A, Modifiers::COMMAND), press(Key::Backspace, Modifiers::NONE)].concat(),
        PadKey::Enter => press(Key::Enter, Modifiers::NONE).to_vec(),
        PadKey::Cancel => press(Key::Escape, Modifiers::NONE).to_vec(),
        PadKey::Keyboard => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use crate::dialogs::Kind;
    use crate::input_sources::{Phase, PointerEvent, PointerFrame, Source};
    use crate::scenario::Harness;
    use serde_json::json;

    /// A finger lands on the screen (only the platform's pointer stream says so).
    fn finger(h: &mut Harness) {
        let mut frame = PointerFrame::default();
        for phase in [Phase::Down, Phase::Up] {
            frame.push(PointerEvent::new(Source::Touch, 7, phase, egui::pos2(4.0, 4.0), 0.0));
        }
        h.frame_with_input(vec![], frame);
    }

    fn pad_key(label: &str) -> Option<[f32; 2]> {
        let suffix = format!(":{label}");
        solidcraft_ui_registry::handles("dialog:button:").into_iter().find(|(k, _)| k.ends_with(&suffix)).map(|(_, at)| [at.x, at.y])
    }

    fn distance(h: &Harness) -> Option<String> {
        match &h.app.dialog.as_ref()?.kind {
            Kind::Extrude { distance, .. } => Some(distance.clone()),
            _ => None,
        }
    }

    /// With a finger, a dialog's value field asks for no system keyboard until it is tapped;
    /// tapped, it gets the number pad, whose keys type into it as typing would, and Keyboard hands
    /// it to the system keyboard. With a mouse the field asks for the keyboard as before.
    #[test]
    fn a_tapped_value_field_types_on_the_number_pad_and_asks_for_no_keyboard_before() {
        crate::dim_view::cancel();
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[50,30]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.call("ui.prefs", json!({"value_boxes_in_view": false}));
        h.call("ui.view", json!({"view":"top"}));
        h.call("ui.view", json!({"view":"fit"}));
        h.step(&json!({"start":"solid.extrude"})).unwrap();
        h.frames(8);
        if h.app.dialog.as_ref().is_some_and(|d| d.items().is_empty()) {
            h.step(&json!({"click": {"world": [15, 10, 0]}})).unwrap();
        }
        crate::test_support::click(&mut h, "dialog:Distance");
        h.frames(2);
        assert!(h.output.ime.is_some() && pad_key("8").is_none(), "a mouse: the keyboard, no pad");
        finger(&mut h);
        h.frames(2);
        assert!(h.output.ime.is_none() && pad_key("8").is_none(), "a finger: nothing until the field is tapped");
        crate::test_support::click(&mut h, "dialog:Distance");
        h.frames(2);
        assert!(h.output.ime.is_none() && pad_key("8").is_some(), "tapped: the pad, still no system keyboard");
        for label in ["Clear", "1", "2"] {
            let at = pad_key(label).unwrap_or_else(|| panic!("the pad's {label} key"));
            h.step(&json!({"click": at})).unwrap();
            h.frames(1);
        }
        assert_eq!(distance(&h).as_deref(), Some("12"));
        let at = pad_key("Keyboard").expect("the pad's Keyboard key");
        h.step(&json!({"click": at})).unwrap();
        h.frames(2);
        assert!(h.output.ime.is_some() && pad_key("8").is_none(), "Keyboard: the system keyboard instead of the pad");
        assert_eq!(distance(&h).as_deref(), Some("12"), "the field kept its value and the keyboard");
    }

    /// With the number pad turned off in Preferences, a field tapped with a finger or a pen gets
    /// the system keyboard at once and no pad (#33837).
    #[test]
    fn with_the_pad_turned_off_a_tapped_field_gets_the_system_keyboard() {
        crate::dim_view::cancel();
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[50,30]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.call("ui.prefs", json!({"value_boxes_in_view": false, "number_pad": false}));
        h.call("ui.view", json!({"view":"top"}));
        h.call("ui.view", json!({"view":"fit"}));
        h.step(&json!({"start":"solid.extrude"})).unwrap();
        h.frames(8);
        if h.app.dialog.as_ref().is_some_and(|d| d.items().is_empty()) {
            h.step(&json!({"click": {"world": [15, 10, 0]}})).unwrap();
        }
        finger(&mut h);
        crate::test_support::click(&mut h, "dialog:Distance");
        h.frames(2);
        assert!(h.output.ime.is_some() && pad_key("8").is_none(), "off: the system keyboard, no pad");
        h.call("ui.prefs", json!({"number_pad": true}));
        h.frames(2);
        assert!(h.output.ime.is_none() && pad_key("8").is_some(), "on again: the pad");
    }
}
