//! What was typed or clicked in a window and waits for its next pass. A window's input is read by
//! its own passes alone, so the app, drawing the main window, cannot see it there; the runner says
//! here that it is on its way (#34244 review).

/// What waits for a window's next pass.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Waiting {
    /// Typing: text, also from an input method, a paste, a cut, or a Backspace or Delete.
    pub typing: bool,
    /// A pointer button, pressed or released.
    pub click: bool,
    /// An Enter or an Escape: a dialog's OK or Cancel.
    pub answer: bool,
    /// Another key: a shortcut the window may hand on to the app (Save, an Undo of the design).
    pub key: bool,
}

impl Waiting {
    /// What waits in `events`.
    pub fn of(events: &[egui::Event]) -> Self {
        let typing = |e: &egui::Event| {
            matches!(
                e,
                egui::Event::Text(_)
                    | egui::Event::Ime(egui::ImeEvent::Commit(_))
                    | egui::Event::Paste(_)
                    | egui::Event::Cut
                    | egui::Event::Key { key: egui::Key::Backspace | egui::Key::Delete, pressed: true, .. }
            )
        };
        let answer = |e: &egui::Event| matches!(e, egui::Event::Key { key: egui::Key::Enter | egui::Key::Escape, pressed: true, .. });
        let key = |e: &egui::Event| matches!(e, egui::Event::Key { pressed: true, .. }) && !typing(e) && !answer(e);
        Self {
            typing: events.iter().any(typing),
            click: events.iter().any(|e| matches!(e, egui::Event::PointerButton { .. })),
            answer: events.iter().any(answer),
            key: events.iter().any(key),
        }
    }

    /// What waits here or in `other`.
    pub fn or(self, other: Self) -> Self {
        Self {
            typing: self.typing || other.typing,
            click: self.click || other.click,
            answer: self.answer || other.answer,
            key: self.key || other.key,
        }
    }
}

fn id(window: egui::ViewportId) -> egui::Id {
    egui::Id::unique("sc_window_input_waiting").with(window)
}

/// What waits for the next pass of `window`. Nothing under a host that does not say.
pub fn waiting(ctx: &egui::Context, window: egui::ViewportId) -> Waiting {
    let id = id(window);
    ctx.data(|data| data.get_temp(id)).unwrap_or_default()
}

/// Says that `what` waits for the next pass of `window`.
pub fn set_waiting(ctx: &egui::Context, window: egui::ViewportId, what: Waiting) {
    let id = id(window);
    ctx.data_mut(|data| data.insert_temp(id, what));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (#34244 review) Typing and clicks are told apart, and other input is neither; what waits is
    /// kept for each window alone.
    #[test]
    fn what_waits_is_told_by_its_kind_and_window() {
        let click = egui::Event::PointerButton {
            pos: egui::Pos2::ZERO,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        };
        let text = egui::Event::Text("m".into());
        let (typed, clicked) = (Waiting { typing: true, ..Default::default() }, Waiting { click: true, ..Default::default() });
        assert_eq!(Waiting::of(&[egui::Event::PointerGone]), Waiting::default());
        assert_eq!(Waiting::of(std::slice::from_ref(&text)), typed);
        assert_eq!(Waiting::of(std::slice::from_ref(&click)), clicked);
        assert_eq!(Waiting::of(&[click, text]), typed.or(clicked));
        assert_eq!(Waiting::of(&[egui::Event::Ime(egui::ImeEvent::Commit("日本".into()))]), typed, "an input method types too");
        for (key, answer) in [(egui::Key::Enter, true), (egui::Key::Escape, true), (egui::Key::F10, false), (egui::Key::S, false)] {
            let press = egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
            assert_eq!(Waiting::of(&[press]), Waiting { answer, key: !answer, ..Default::default() }, "{key:?}");
        }
        let (ctx, dialog) = (egui::Context::default(), egui::ViewportId::from_hash_of("dialog"));
        set_waiting(&ctx, dialog, typed);
        assert_eq!((waiting(&ctx, dialog), waiting(&ctx, egui::ViewportId::ROOT)), (typed, Waiting::default()));
    }
}
