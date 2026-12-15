//! Input on the wire (docs/docking-protocol.md, Input): the host's egui events as `input.pointer`,
//! `input.key` and `input.text` notes, and those notes as the guest's egui events. No egui type
//! travels, so the two apps need not be built on the same egui.
//!
//! Keys travel as the W3C UI Events `KeyboardEvent.code` (the physical key) and
//! `KeyboardEvent.key` (the logical key) values; egui's [`egui::Key::from_name`] reads both. A
//! keyboard shortcut (feature `keys`) travels as a [`Chord`]: its logical key and the platform's
//! command key rather than Control or Command.

use crate::protocol::{Button, Chord, Clipboard, HostNote, KeyInput, Modifiers, PointerEvent, PointerInput, ScrollUnit, Surface, TextInput};

/// An egui shortcut as the wire's chord: the command key as `command`, and Control as `ctrl` only
/// where it is not the command key (macOS, held with or without Command).
pub fn chord_of(shortcut: egui::KeyboardShortcut) -> Chord {
    let m = shortcut.modifiers;
    Chord {
        key: key_of(shortcut.logical_key, false),
        command: m.command || m.mac_cmd,
        ctrl: m.ctrl && (m.mac_cmd || !m.command),
        alt: m.alt,
        shift: m.shift,
    }
}

/// Whether `pressed` is one of `shortcuts`: the same key with exactly the same modifiers, as their
/// chords say ([`chord_of`]). egui's own matching takes extra modifiers.
pub fn is_one_of(pressed: egui::KeyboardShortcut, shortcuts: &[egui::KeyboardShortcut]) -> bool {
    let pressed = chord_of(pressed);
    shortcuts.iter().any(|shortcut| chord_of(*shortcut) == pressed)
}

/// The wire's chord as an egui shortcut on this platform; `None` for a key egui does not know.
/// Match it with [`egui::Modifiers::matches_exact`], so that a chord without Shift or Alt is not
/// also taken with them.
pub fn shortcut_of(chord: &Chord) -> Option<egui::KeyboardShortcut> {
    let key = egui::Key::from_name(&chord.key)?;
    // Control besides the command key is the Mac's: egui matches it with `mac_cmd`.
    let mac_cmd = chord.command && chord.ctrl;
    let modifiers = egui::Modifiers { alt: chord.alt, ctrl: chord.ctrl, shift: chord.shift, mac_cmd, command: chord.command };
    Some(egui::KeyboardShortcut::new(modifiers, key))
}

/// Modifiers as the wire has them: `meta` is the Command key on macOS (egui's `mac_cmd`).
pub fn modifiers_to_wire(modifiers: egui::Modifiers) -> Modifiers {
    Modifiers { shift: modifiers.shift, ctrl: modifiers.ctrl, alt: modifiers.alt, meta: modifiers.mac_cmd }
}

/// The wire's modifiers as egui has them on this platform: the command key is meta on macOS and
/// ctrl elsewhere.
pub fn modifiers_from_wire(modifiers: Modifiers) -> egui::Modifiers {
    let mac = cfg!(target_os = "macos");
    egui::Modifiers {
        alt: modifiers.alt,
        ctrl: modifiers.ctrl,
        shift: modifiers.shift,
        mac_cmd: mac && modifiers.meta,
        command: if mac { modifiers.meta } else { modifiers.ctrl },
    }
}

/// The command key alone, as the wire has it on this platform.
fn command_only() -> Modifiers {
    if cfg!(target_os = "macos") { Modifiers { meta: true, ..Modifiers::default() } } else { Modifiers { ctrl: true, ..Modifiers::default() } }
}

/// Host: the note that carries `event` to `surface`, its positions already in the surface's points,
/// with the `modifiers` held. `None` for an event the protocol does not carry: a button past the
/// fifth has no name, and egui's own bookkeeping events stay the host's.
///
/// The host's window integration turns the copy and cut shortcuts into `Copy` and `Cut` events
/// without their key presses; they travel as those key presses, which the guest turns back. A paste
/// travels as the text pasted (`clipboard.paste`).
pub fn to_note(surface: Surface, event: &egui::Event, modifiers: egui::Modifiers) -> Option<HostNote> {
    let pointer = |event| HostNote::Pointer(PointerInput { surface, event, modifiers: modifiers_to_wire(modifiers) });
    let shortcut = |key: egui::Key| {
        HostNote::Key(KeyInput { code: code_of(key), key: key_of(key, false), pressed: true, repeat: false, modifiers: command_only() })
    };
    Some(match event {
        egui::Event::PointerMoved(pos) => pointer(PointerEvent::Move { pos: [pos.x, pos.y] }),
        egui::Event::PointerGone => pointer(PointerEvent::Leave),
        egui::Event::PointerButton { pos, button, pressed, modifiers } => HostNote::Pointer(PointerInput {
            surface,
            event: PointerEvent::Button { pos: [pos.x, pos.y], button: button_to_wire(*button)?, pressed: *pressed },
            modifiers: modifiers_to_wire(*modifiers),
        }),
        egui::Event::MouseWheel { unit, delta, modifiers, .. } => HostNote::Pointer(PointerInput {
            surface,
            event: PointerEvent::Scroll { delta: [delta.x, delta.y], unit: unit_to_wire(*unit) },
            modifiers: modifiers_to_wire(*modifiers),
        }),
        egui::Event::Zoom(factor) => pointer(PointerEvent::Pinch { factor: *factor }),
        egui::Event::Key { key, physical_key, pressed, repeat, modifiers } => HostNote::Key(KeyInput {
            code: code_of(physical_key.unwrap_or(*key)),
            key: key_of(*key, modifiers.shift),
            pressed: *pressed,
            repeat: *repeat,
            modifiers: modifiers_to_wire(*modifiers),
        }),
        egui::Event::Text(text) => HostNote::Text(TextInput { text: text.clone() }),
        egui::Event::Copy => shortcut(egui::Key::C),
        egui::Event::Cut => shortcut(egui::Key::X),
        egui::Event::Paste(text) => HostNote::Paste(Clipboard { text: text.clone() }),
        _ => return None,
    })
}

/// Guest: the host's input as egui events, keeping the modifiers held between notes.
#[derive(Default)]
pub struct Translator {
    modifiers: egui::Modifiers,
}

impl Translator {
    /// The egui events a pointer note stands for.
    pub fn pointer(&mut self, input: &PointerInput) -> Vec<egui::Event> {
        let modifiers = modifiers_from_wire(input.modifiers);
        let mut events = self.modifiers_now(modifiers);
        events.push(match input.event {
            PointerEvent::Enter { pos } | PointerEvent::Move { pos } => egui::Event::PointerMoved(egui::pos2(pos[0], pos[1])),
            PointerEvent::Leave => egui::Event::PointerGone,
            PointerEvent::Button { pos, button, pressed } => {
                egui::Event::PointerButton { pos: egui::pos2(pos[0], pos[1]), button: button_from_wire(button), pressed, modifiers }
            }
            PointerEvent::Scroll { delta, unit } => egui::Event::MouseWheel {
                unit: unit_from_wire(unit),
                delta: egui::vec2(delta[0], delta[1]),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers,
            },
            PointerEvent::Pinch { factor } => egui::Event::Zoom(factor),
        });
        events
    }

    /// The egui events a key note stands for: the copy and cut shortcuts become `Copy` and `Cut`,
    /// as a window's integration makes them. A key egui does not know gives none (its text still
    /// arrives as `input.text`).
    pub fn key(&mut self, input: &KeyInput) -> Vec<egui::Event> {
        let modifiers = modifiers_from_wire(input.modifiers);
        let mut events = self.modifiers_now(modifiers);
        let physical_key = egui::Key::from_name(&input.code);
        // A layout without Latin letters still has the shortcuts on the keys that hold them.
        let Some(key) = egui::Key::from_name(&input.key).or(physical_key) else { return events };
        let shortcut = input.pressed && modifiers.command_only();
        events.push(match key {
            egui::Key::Copy => egui::Event::Copy,
            egui::Key::Cut => egui::Event::Cut,
            egui::Key::C if shortcut => egui::Event::Copy,
            egui::Key::X if shortcut => egui::Event::Cut,
            _ => egui::Event::Key { key, physical_key, pressed: input.pressed, repeat: input.repeat, modifiers },
        });
        events
    }

    /// A text note's event.
    pub fn text(&mut self, input: &TextInput) -> egui::Event {
        egui::Event::Text(input.text.clone())
    }

    /// `ModifiersChanged` when the held modifiers changed since the last note.
    fn modifiers_now(&mut self, modifiers: egui::Modifiers) -> Vec<egui::Event> {
        if modifiers == self.modifiers {
            return Vec::new();
        }
        self.modifiers = modifiers;
        vec![egui::Event::ModifiersChanged(modifiers)]
    }
}

/// The wire's buttons are the five a mouse has; egui's further extra buttons do not travel.
fn button_to_wire(button: egui::PointerButton) -> Option<Button> {
    Some(match button {
        egui::PointerButton::Primary => Button::Primary,
        egui::PointerButton::Secondary => Button::Secondary,
        egui::PointerButton::Middle => Button::Middle,
        egui::PointerButton::Extra1 => Button::Back,
        egui::PointerButton::Extra2 => Button::Forward,
        _ => return None,
    })
}

fn button_from_wire(button: Button) -> egui::PointerButton {
    match button {
        Button::Primary => egui::PointerButton::Primary,
        Button::Secondary => egui::PointerButton::Secondary,
        Button::Middle => egui::PointerButton::Middle,
        Button::Back => egui::PointerButton::Extra1,
        Button::Forward => egui::PointerButton::Extra2,
    }
}

fn unit_to_wire(unit: egui::MouseWheelUnit) -> ScrollUnit {
    match unit {
        egui::MouseWheelUnit::Point => ScrollUnit::Points,
        egui::MouseWheelUnit::Line => ScrollUnit::Lines,
        egui::MouseWheelUnit::Page => ScrollUnit::Pages,
    }
}

fn unit_from_wire(unit: ScrollUnit) -> egui::MouseWheelUnit {
    match unit {
        ScrollUnit::Points => egui::MouseWheelUnit::Point,
        ScrollUnit::Lines => egui::MouseWheelUnit::Line,
        ScrollUnit::Pages => egui::MouseWheelUnit::Page,
    }
}

/// The W3C `KeyboardEvent.code` of `key`'s physical key. A key egui knows only logically (`Colon`,
/// `Plus`) has no code of its own and keeps egui's name, which [`egui::Key::from_name`] reads.
pub fn code_of(key: egui::Key) -> String {
    use egui::Key;
    let code = match key {
        Key::ArrowDown => "ArrowDown",
        Key::ArrowLeft => "ArrowLeft",
        Key::ArrowRight => "ArrowRight",
        Key::ArrowUp => "ArrowUp",
        Key::Equals => "Equal",
        Key::OpenBracket => "BracketLeft",
        Key::CloseBracket => "BracketRight",
        Key::Backtick => "Backquote",
        Key::SuperLeft => "MetaLeft",
        Key::SuperRight => "MetaRight",
        Key::Menu => "ContextMenu",
        Key::Num0 | Key::Num1 | Key::Num2 | Key::Num3 | Key::Num4 | Key::Num5 | Key::Num6 | Key::Num7 | Key::Num8 | Key::Num9 => {
            return format!("Digit{}", key.name());
        }
        _ if is_letter(key) => return format!("Key{}", key.name()),
        _ => key.name(),
    };
    code.to_owned()
}

/// The W3C `KeyboardEvent.key` of logical key `key`, `shift` held: the character it types, or its
/// name.
pub fn key_of(key: egui::Key, shift: bool) -> String {
    use egui::Key;
    let named = match key {
        Key::ArrowDown => "ArrowDown",
        Key::ArrowLeft => "ArrowLeft",
        Key::ArrowRight => "ArrowRight",
        Key::ArrowUp => "ArrowUp",
        Key::Space => " ",
        Key::ShiftLeft | Key::ShiftRight => "Shift",
        Key::ControlLeft | Key::ControlRight => "Control",
        Key::AltLeft | Key::AltRight => "Alt",
        Key::SuperLeft | Key::SuperRight => "Meta",
        Key::Menu => "ContextMenu",
        Key::Minus => "-",
        Key::Quote => "'",
        _ if is_letter(key) && !shift => return key.name().to_lowercase(),
        // Digits and punctuation: the character itself.
        _ => key.symbol_or_name(),
    };
    named.to_owned()
}

fn is_letter(key: egui::Key) -> bool {
    let name = key.name();
    name.len() == 1 && name.bytes().all(|b| b.is_ascii_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every key egui knows reads back from its code, and from its key value without shift.
    #[test]
    fn every_key_reads_back_from_its_code_and_its_key() {
        for key in egui::Key::ALL {
            assert_eq!(egui::Key::from_name(&code_of(*key)), Some(*key), "code {}", code_of(*key));
            let logical = key_of(*key, false);
            if !matches!(logical.as_str(), "Shift" | "Control" | "Alt" | "Meta") {
                assert_eq!(egui::Key::from_name(&logical), Some(*key), "key {logical:?}");
            }
        }
        assert_eq!((code_of(egui::Key::A), key_of(egui::Key::A, false), key_of(egui::Key::A, true)), ("KeyA".into(), "a".into(), "A".into()));
        assert_eq!((code_of(egui::Key::Num1), key_of(egui::Key::Num1, false)), ("Digit1".into(), "1".into()));
    }

    /// A shortcut goes over as its chord and comes back as itself: the command key alone, with
    /// Shift, Alt, the Mac's Control besides Command, and a key with no modifier.
    #[test]
    fn shortcuts_come_back_from_their_chords() {
        let cmd_ctrl = egui::Modifiers { ctrl: true, mac_cmd: true, command: true, ..egui::Modifiers::NONE };
        for (modifiers, key, chord) in [
            (egui::Modifiers::COMMAND, egui::Key::Z, Chord { key: "z".into(), command: true, ..Chord::default() }),
            (
                egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
                egui::Key::Z,
                Chord { key: "z".into(), command: true, shift: true, ..Chord::default() },
            ),
            (egui::Modifiers::ALT, egui::Key::U, Chord { key: "u".into(), alt: true, ..Chord::default() }),
            (cmd_ctrl, egui::Key::F, Chord { key: "f".into(), command: true, ctrl: true, ..Chord::default() }),
            (egui::Modifiers::NONE, egui::Key::Delete, Chord { key: "Delete".into(), ..Chord::default() }),
            (egui::Modifiers::NONE, egui::Key::S, Chord { key: "s".into(), ..Chord::default() }),
        ] {
            let shortcut = egui::KeyboardShortcut::new(modifiers, key);
            assert_eq!(chord_of(shortcut), chord, "{shortcut:?}");
            assert_eq!(shortcut_of(&chord), Some(shortcut), "{chord:?}");
        }
        // Control as the command key elsewhere (egui sets both) is the command key alone.
        let ctrl = egui::KeyboardShortcut::new(egui::Modifiers { ctrl: true, command: true, ..egui::Modifiers::NONE }, egui::Key::Y);
        assert_eq!(chord_of(ctrl), Chord { key: "y".into(), command: true, ..Chord::default() });
        assert_eq!(shortcut_of(&Chord { key: "NoSuchKey".into(), ..Chord::default() }), None);
    }

    /// A pressed key is one of the shortcuts only with exactly their modifiers.
    #[test]
    fn a_pressed_key_is_one_of_the_shortcuts_with_exactly_their_modifiers() {
        let save = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::S);
        let on_mac = egui::Modifiers { mac_cmd: true, command: true, ..egui::Modifiers::NONE };
        let elsewhere = egui::Modifiers { ctrl: true, command: true, ..egui::Modifiers::NONE };
        assert!(is_one_of(egui::KeyboardShortcut::new(on_mac, egui::Key::S), &[save]));
        assert!(is_one_of(egui::KeyboardShortcut::new(elsewhere, egui::Key::S), &[save]));
        assert!(!is_one_of(egui::KeyboardShortcut::new(elsewhere | egui::Modifiers::SHIFT, egui::Key::S), &[save]));
        assert!(!is_one_of(egui::KeyboardShortcut::new(egui::Modifiers { ctrl: true, ..on_mac }, egui::Key::S), &[save]));
        assert!(!is_one_of(egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::D), &[save]));
    }

    /// A press, a scroll and a copy go over and come back as the egui events they were, the copy
    /// as the shortcut's `Copy`; changed modifiers come first.
    #[test]
    fn host_events_come_back_as_the_guests() {
        let mut translator = Translator::default();
        let shift = egui::Modifiers { shift: true, ..egui::Modifiers::default() };
        let press = egui::Event::PointerButton { pos: egui::pos2(3.0, 4.0), button: egui::PointerButton::Secondary, pressed: true, modifiers: shift };
        let Some(HostNote::Pointer(note)) = to_note(Surface::Panel, &press, shift) else { panic!("a pointer note") };
        assert_eq!(translator.pointer(&note), vec![egui::Event::ModifiersChanged(shift), press]);

        let scroll = egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, -2.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: shift,
        };
        let Some(HostNote::Pointer(note)) = to_note(Surface::Panel, &scroll, shift) else { panic!("a pointer note") };
        assert_eq!(translator.pointer(&note), vec![scroll]);

        let Some(HostNote::Key(note)) = to_note(Surface::Panel, &egui::Event::Copy, egui::Modifiers::default()) else { panic!("a key note") };
        let events = translator.key(&note);
        assert_eq!(events.last(), Some(&egui::Event::Copy));

        let typed =
            egui::Event::Key { key: egui::Key::Z, physical_key: Some(egui::Key::Y), pressed: false, repeat: false, modifiers: egui::Modifiers::NONE };
        let Some(HostNote::Key(note)) = to_note(Surface::Panel, &typed, egui::Modifiers::NONE) else { panic!("a key note") };
        assert_eq!((note.code.as_str(), note.key.as_str()), ("KeyY", "z"));
        assert_eq!(translator.key(&note).last(), Some(&typed));
        let paste = to_note(Surface::Panel, &egui::Event::Paste("x".into()), egui::Modifiers::NONE);
        assert_eq!(paste, Some(HostNote::Paste(Clipboard { text: "x".into() })));
    }
}
