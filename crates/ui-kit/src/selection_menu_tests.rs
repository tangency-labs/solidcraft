use super::*;
use egui::{Pos2, RawInput, pos2};

const SCREEN: Rect = Rect { min: Pos2::ZERO, max: pos2(800.0, 600.0) };
/// The area that keeps its selection: the top half, where both labels are.
const AREA: Rect = Rect { min: Pos2::ZERO, max: pos2(800.0, 300.0) };

struct Harness {
    ctx: Context,
    time: f64,
    word: Pos2,
}

impl Harness {
    fn new() -> Self {
        let mut h = Self { ctx: Context::default(), time: 0.0, word: Pos2::ZERO };
        let label = h.frame(vec![]).0;
        h.word = pos2(label.left() + 8.0, label.center().y);
        h
    }

    /// One frame; the label's rect and what the frame asked to copy.
    fn frame(&mut self, events: Vec<Event>) -> (Rect, Option<String>) {
        self.time += 0.05;
        let input = RawInput { events, time: Some(self.time), screen_rect: Some(SCREEN), ..Default::default() };
        let mut label = Rect::NOTHING;
        let mut output = self.ctx.run_ui(input, |ui| {
            label = ui.label("hello world again").rect;
            ui.label("second paragraph");
            let area = ui.interact(AREA, egui::Id::unique("selection_menu_test_area"), egui::Sense::hover());
            keep_selection_on_right_click(&area);
        });
        output.textures_delta.clear();
        let copied = output.platform_output.commands.iter().find_map(|c| match c {
            OutputCommand::CopyText(text) => Some(text.clone()),
            _ => None,
        });
        (label, copied)
    }

    fn click(&mut self, at: Pos2, button: PointerButton) {
        let press = |pressed| Event::PointerButton { pos: at, button, pressed, modifiers: Default::default() };
        self.frame(vec![Event::PointerMoved(at), press(true)]);
        self.frame(vec![press(false)]);
    }

    /// Double-click "hello", then wait past the double-click time.
    fn select_word(&mut self) {
        self.click(self.word, PointerButton::Primary);
        self.click(self.word, PointerButton::Primary);
        self.frame(vec![]);
        self.time += 2.0;
    }

    /// What Ctrl+C copies now, and what the menu would offer.
    fn copy(&mut self) -> (Option<String>, Option<String>) {
        self.time += 2.0;
        let copied = self.frame(vec![Event::Copy]).1;
        (copied, selected_label_text(&self.ctx))
    }
}

/// A right-click on selected label text inside an area that keeps it, or on the area beside the
/// text, leaves the selection as it was, for Ctrl+C and for the menu's Copy row (#10882). Without
/// the area egui's own behaviour stands: the press starts a new selection.
#[test]
fn a_right_click_in_a_text_menu_area_keeps_the_selected_text() {
    let mut h = Harness::new();
    h.select_word();
    let hello = Some("hello".to_owned());
    assert_eq!(h.copy(), (hello.clone(), hello.clone()), "the double click selects one word");

    let word = h.word;
    h.click(word, PointerButton::Secondary);
    assert_eq!(h.copy(), (hello.clone(), hello.clone()), "a right-click on the word keeps it selected");

    h.click(pos2(400.0, 200.0), PointerButton::Secondary);
    assert_eq!(h.copy(), (hello.clone(), hello.clone()), "a right-click beside the text, in the area, keeps it");

    // A press held over several frames waits for its release.
    let press = |pressed| Event::PointerButton { pos: word, button: PointerButton::Secondary, pressed, modifiers: Default::default() };
    h.frame(vec![Event::PointerMoved(word), press(true)]);
    h.frame(vec![]);
    h.frame(vec![]);
    h.frame(vec![press(false)]);
    assert_eq!(h.copy(), (hello.clone(), hello), "a long right press keeps it too");

    h.click(pos2(400.0, 500.0), PointerButton::Secondary);
    assert_eq!(h.copy(), (None, None), "outside the area a right-click ends the selection, as egui does");
}

/// A left click still starts a new selection: the old one is no longer offered to copy.
#[test]
fn a_left_click_still_ends_the_selection() {
    let mut h = Harness::new();
    h.select_word();
    h.click(pos2(400.0, 500.0), PointerButton::Primary);
    assert_eq!(h.copy(), (None, None));
}

/// Starting a new drag-selection inside the text area while another label is already selected
/// settles and reports the newly dragged text.
#[test]
fn a_new_drag_selection_replaces_an_existing_selection_and_settles() {
    let mut h = Harness::new();
    h.select_word();
    assert_eq!(selected_label_text(&h.ctx).as_deref(), Some("hello"));

    // Drag across "second paragraph" without clicking outside first.
    let from = pos2(h.word.x, 30.0);
    let to = pos2(h.word.x + 110.0, 30.0);
    h.frame(vec![Event::PointerMoved(from)]);
    h.frame(vec![Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Default::default() }]);
    h.frame(vec![Event::PointerMoved(to)]);
    h.frame(vec![Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Default::default() }]);
    h.frame(vec![]);

    let settled = selected_label_text(&h.ctx).expect("new drag selection settles");
    assert!(settled.contains("second"), "{settled:?}");
}
