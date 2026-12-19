//! Keyboard-first completions for both the attached and file buffers.
use super::suggestions::{Suggestion, suggest};
use crate::ui_kit;
use egui::{
    Context, Event, Id, Key, Rect, Response, TextEdit,
    text::{CCursor, CCursorRange},
};

#[derive(Default)]
pub(super) struct List {
    entries: Vec<Suggestion>,
    caret: usize,
}

#[derive(Clone, Copy)]
struct Focus {
    editor: Id,
    frame: u64,
    count: usize,
    row: usize,
    open: bool,
    accept: bool,
}

fn owner() -> Id {
    Id::unique("tsx_completion_owner")
}

// Like expression fields, consume keys before CAD shortcuts and the text editor.
// A hidden, blurred or different buffer must never receive the previous pick.
pub(crate) fn begin_frame(ctx: &Context) {
    let Some(mut focus) = ctx.data(|d| d.get_temp::<Focus>(owner())) else { return };
    ctx.data_mut(|d| d.remove::<Focus>(owner()));
    let id = focus.editor;
    let escape = ctx.input(|i| i.key_pressed(Key::Escape));
    if focus.frame.saturating_add(1) < ctx.cumulative_frame_nr()
        || !ctx.memory(|m| m.has_focus(id) || (escape && m.focused().is_none() && m.had_focus_last_frame(id)))
    {
        return;
    }
    let mut consumed = false;
    ctx.input_mut(|input| {
        let editing = input.events.iter().any(|e| {
            matches!(
                e,
                Event::Text(_) | Event::Paste(_) | Event::Cut | Event::Ime(_) | Event::Key { key: Key::Delete | Key::Backspace, pressed: true, .. }
            )
        });
        let owns = |e: &Event| {
            matches!(e, Event::Key {key:Key::Space, modifiers, ..} if (modifiers.ctrl || modifiers.command) && !modifiers.alt && !modifiers.shift)
                || (focus.count > 0
                    && matches!(e, Event::Key{ key:Key::ArrowUp | Key::ArrowDown | Key::Enter | Key::Tab | Key::Escape,
                modifiers, ..} if modifiers.is_none()))
        };
        for event in input.events.iter().filter(|e| owns(e)) {
            if let Event::Key { key, pressed: true, .. } = event {
                match key {
                    Key::Space => {
                        focus.open = true;
                        focus.row = 0;
                    }
                    Key::ArrowDown => focus.row = (focus.row + 1) % focus.count,
                    Key::ArrowUp => focus.row = (focus.row + focus.count - 1) % focus.count,
                    Key::Escape => {
                        focus.open = false;
                        focus.accept = false;
                    }
                    Key::Tab | Key::Enter => focus.accept = !editing && focus.open,
                    _ => continue,
                }
                consumed = true;
            }
        }
        input.events.retain(|e| !owns(e));
        input.raw.events.retain(|e| !owns(e));
    });
    if consumed {
        ctx.memory_mut(|m| {
            m.move_focus(egui::FocusDirection::None);
            m.request_focus(id);
        });
    }
    ctx.data_mut(|d| d.insert_temp(owner(), focus));
}

impl List {
    pub(super) fn show(&mut self, response: &Response, anchor: Option<Rect>, source: &mut String, blocked: bool) -> bool {
        let ctx = &response.ctx;
        let id = response.id;
        let popup = id.with("tsx_suggestions");
        let frame = ctx.cumulative_frame_nr();
        let mut focus = ctx
            .data(|d| d.get_temp::<Focus>(owner()))
            .filter(|f| f.editor == id && f.frame.saturating_add(1) >= frame)
            .unwrap_or(Focus { editor: id, frame, count: 0, row: 0, open: false, accept: false });
        let mut state = TextEdit::load_state(ctx, id).unwrap_or_default();
        let cursor = state.cursor.char_range().filter(|r| r.is_empty()).map(|r| r.primary.index.0);
        let mut accepted = false;
        if !blocked
            && !ui_kit::text_menu_open(ctx, id)
            && focus.open
            && let Some(anchor) = anchor
            && let Some(caret) = cursor
        {
            let pointer = ctx.input(|i| i.pointer.primary_pressed().then(|| i.pointer.press_origin()).flatten());
            let pressed = pointer
                .and_then(|pos| ctx.data(|d| d.get_temp::<Vec<Rect>>(popup.with("rows"))).and_then(|rows| rows.iter().position(|r| r.contains(pos))));
            if focus.count == 0 || response.changed() {
                self.entries = suggest(source, caret);
                self.caret = caret;
                focus.row = 0;
                focus.accept = false;
            }
            if self.caret != caret || (pointer.is_some() && pressed.is_none()) || self.entries.is_empty() {
                focus.open = false;
            } else {
                let selected = pressed.or_else(|| focus.accept.then_some(focus.row));
                let selected = selected.or_else(|| {
                    let color = solidcraft_theme::Tokens::get().form_ink;
                    let rows = self
                        .entries
                        .iter()
                        .map(|s| ui_kit::PopupOption {
                            text: &s.label,
                            detail: if s.label == s.replacement { "" } else { &s.replacement },
                            kind: "",
                            color,
                        })
                        .collect::<Vec<_>>();
                    ui_kit::popup_list(
                        ctx,
                        popup,
                        anchor,
                        Some(focus.row),
                        &rows,
                        solidcraft_ui_text::tr_label("↑ ↓ choose · Enter / Tab complete · Esc dismiss"),
                    )
                });
                if let Some(index) = selected {
                    focus.open = false;
                    // Revalidate against the actual draft before touching any bytes.
                    if !response.changed()
                        && let Some(entry) = self.entries.get(index)
                        && let Some(next) = insert(source, caret, entry)
                    {
                        state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(next))));
                        state.store(ctx, id);
                        response.request_focus();
                        ctx.request_repaint();
                        accepted = true;
                    }
                }
            }
        } else {
            focus.open = false;
        }
        if !focus.open {
            self.entries.clear();
        }
        if response.has_focus() || accepted {
            focus.frame = frame;
            focus.count = self.entries.len();
            focus.accept = false;
            ctx.data_mut(|d| d.insert_temp(owner(), focus));
        }
        accepted
    }
}

fn insert(text: &mut String, caret: usize, entry: &Suggestion) -> Option<usize> {
    if !suggest(text, caret).iter().any(|s| s.range == entry.range && s.replacement == entry.replacement && s.caret == entry.caret) {
        return None;
    }
    let byte = |pos| text.char_indices().map(|(i, _)| i).chain(std::iter::once(text.len())).nth(pos);
    let range = byte(entry.range.start)?..byte(entry.range.end)?;
    text.get(range.clone())?;
    text.replace_range(range, &entry.replacement);
    Some(entry.range.start + entry.caret)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::solid_code::Search;

    struct Field {
        ctx: Context,
        id: Id,
        search: Search,
        text: String,
    }
    impl Field {
        fn new(marked: &str) -> Self {
            let (start, end) = marked.split_once('|').unwrap();
            let mut f = Self {
                ctx: crate::fonts::test_context(),
                id: Id::unique("tsx_keyboard_test"),
                search: Search::default(),
                text: format!("{start}{end}"),
            };
            f.ctx.memory_mut(|m| m.request_focus(f.id));
            f.frame(vec![]);
            let mut state = TextEdit::load_state(&f.ctx, f.id).unwrap();
            state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(start.chars().count()))));
            state.store(&f.ctx, f.id);
            f.frame(vec![]);
            f
        }
        fn frame(&mut self, events: Vec<Event>) {
            let mut output = self.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(720., 480.))),
                    events,
                    focused: true,
                    ..Default::default()
                },
                |ui| {
                    begin_frame(ui.ctx());
                    self.search.draw(ui, self.id, &mut self.text, vec![]);
                },
            );
            output.textures_delta.clear();
        }
        fn key(&mut self, key: Key) {
            self.frame(vec![Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: if key == Key::Space {
                    egui::Modifiers { ctrl: true, command: true, ..Default::default() }
                } else {
                    egui::Modifiers::NONE
                },
            }]);
        }
        fn open(&mut self) {
            self.key(Key::Space);
            self.frame(vec![]);
            assert!(!self.search.completion.entries.is_empty());
        }
    }

    #[test]
    fn arrows_escape_tab_and_enter_belong_to_the_focused_popup() {
        let mut f = Field::new("/* Ø */ <history>\n  <feature id={3} type=\"f|et\" />");
        f.open();
        let first = f.text.clone();
        f.key(Key::ArrowDown);
        assert_eq!(f.ctx.data(|d| d.get_temp::<Focus>(owner())).unwrap().row, 1);
        f.key(Key::Escape);
        assert_eq!(f.text, first);
        assert!(f.search.completion.entries.is_empty());
        assert!(f.ctx.memory(|m| m.has_focus(f.id)));
        for key in [Key::Tab, Key::Enter] {
            let mut f = Field::new("/* Ø */ <history>\n  <feature id={3} type=\"fill|t\" />");
            f.open();
            f.key(key);
            assert_eq!(f.text, "/* Ø */ <history>\n  <feature id={3} type=\"fillet\" />");
            assert_eq!(TextEdit::load_state(&f.ctx, f.id).unwrap().cursor.char_range().unwrap().primary.index.0, f.text.chars().count() - 4);
            assert!(f.search.completion.entries.is_empty());
        }
    }

    #[test]
    fn editing_while_open_refilters_without_accepting_a_stale_suggestion() {
        let mut f = Field::new("<feature type=\"f|\"/>");
        f.open();
        f.frame(vec![Event::Text("il".into())]);
        assert_eq!(f.search.completion.entries.len(), 1);
        let pick = &f.search.completion.entries[0];
        assert_eq!(pick.label, "fillet");
        let mut different = "<feature type=\"box\"/>".to_owned();
        assert_eq!(insert(&mut different, f.search.completion.caret, pick), None);
        assert_eq!(different, "<feature type=\"box\"/>");
        f.key(Key::Enter);
        assert_eq!(f.text, "<feature type=\"fillet\"/>");
    }

    #[test]
    fn clicking_a_suggestion_edits_the_draft_and_keeps_keyboard_focus() {
        let mut f = Field::new("<history>\n <fea|");
        f.open();
        let pos = f.ctx.data(|d| d.get_temp::<Vec<Rect>>(f.id.with("tsx_suggestions").with("rows"))).unwrap()[0].center();
        f.frame(vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            f.frame(vec![Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }]);
        }
        assert_eq!(f.text, "<history>\n <feature");
        assert!(f.ctx.memory(|m| m.has_focus(f.id)));
    }
}
