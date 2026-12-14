//! The right-click menu of the kit's text fields (#8875): Cut, Copy, Paste and Select All, the
//! edits Ctrl+X, Ctrl+C, Ctrl+V and Ctrl+A make, for the mouse, a pen or a touch screen.
//!
//! Every kit text field calls [`menu`] right after drawing its editor, with the text it edits, so
//! the menu acts on that text in the same frame: the caller sees the change in `changed()` as if
//! it were typed, and a field that commits when it loses focus (a sketch dimension, a rename)
//! keeps it, because the menu gives the focus back. Paste goes through the text buffer's own
//! insert with the field's character limit, and a single-line field turns line breaks into
//! spaces, as the keyboard's paste does. A password is never copied.
//!
//! A right press moves egui's cursor to the press, as a left press does; a press inside the
//! selection keeps the selection instead, so Copy and Cut take what was selected.
//!
//! The clipboard's text is read once, when the menu opens, to know whether Paste has anything to
//! paste. The browser only hands its clipboard to a paste the user makes (Ctrl+V), so in the web
//! app Paste stays disabled and the shortcut beside it says how.

use egui::text::{CCursor, CCursorRange};
use egui::text_edit::TextEditState;
use egui::{Response, TextBuffer, Ui};

/// What a field's menu may do with its text, besides what the buffer itself allows
/// (`TextBuffer::is_mutable`: a read-only text offers Copy and Select All only).
#[derive(Clone, Copy, Debug)]
pub struct Field {
    /// A password: its text is never copied or cut.
    pub secret: bool,
    /// More than one line: a pasted line break stays a line break.
    pub multiline: bool,
    /// The most characters the field holds (`TextEdit::char_limit`).
    pub limit: usize,
}

impl Field {
    /// A single-line field without a character limit.
    pub const LINE: Self = Self { secret: false, multiline: false, limit: usize::MAX };
    /// A multiline field without a character limit.
    pub const LINES: Self = Self { secret: false, multiline: true, limit: usize::MAX };

    /// This field, holding at most `limit` characters.
    pub const fn limited(self, limit: usize) -> Self {
        Self { limit, ..self }
    }
}

/// One entry of the menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edit {
    Cut,
    Copy,
    Paste,
    SelectAll,
}

impl Edit {
    pub const ALL: [Self; 4] = [Self::Cut, Self::Copy, Self::Paste, Self::SelectAll];

    /// The menu row's id (`menu:<id>` in scenarios), message, icon and shortcut.
    fn row(self) -> (&'static str, &'static str, &'static str, &'static str) {
        match self {
            Self::Cut => ("text_cut", "ui.cut", "cut", "Ctrl+X"),
            Self::Copy => ("text_copy", "ui.copy", "copy", "Ctrl+C"),
            Self::Paste => ("text_paste", "ui.paste", "paste", "Ctrl+V"),
            Self::SelectAll => ("text_select_all", "ui.select_all", "", "Ctrl+A"),
        }
    }
}

/// What the field's state allows now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State {
    /// The text can change (not read-only, not disabled).
    pub editable: bool,
    /// Some characters are selected.
    pub selected: bool,
    /// The text is a password.
    pub secret: bool,
    /// The clipboard holds text to paste.
    pub pastable: bool,
    /// The field holds some text.
    pub text: bool,
}

/// Whether `edit` can be chosen in a field in `state`.
pub fn enabled(edit: Edit, state: State) -> bool {
    match edit {
        Edit::Cut => state.editable && state.selected && !state.secret,
        Edit::Copy => state.selected && !state.secret,
        Edit::Paste => state.editable && state.pastable,
        Edit::SelectAll => state.text,
    }
}

/// The result of an [`apply`]: the selection after it, the text for the clipboard, and whether
/// the text changed.
#[derive(Clone, Debug, PartialEq)]
pub struct Done {
    pub range: CCursorRange,
    pub copied: Option<String>,
    pub changed: bool,
}

/// `range` within a text of `len` characters: a stale selection never reaches past the end.
fn clamp(range: CCursorRange, len: usize) -> CCursorRange {
    let at = |c: CCursor| CCursor::new(c.index.0.min(len));
    CCursorRange { primary: at(range.primary), secondary: at(range.secondary), h_pos: None }
}

/// Make `edit` on `text` with `range` selected (None: the caret at the end), pasting `clip`.
/// Does nothing that [`enabled`] would refuse.
pub fn apply(text: &mut dyn TextBuffer, range: Option<CCursorRange>, edit: Edit, clip: Option<&str>, field: Field) -> Done {
    let len = text.as_str().chars().count();
    let range = range.map_or_else(|| CCursorRange::one(CCursor::new(len)), |r| clamp(r, len));
    let selected = !range.is_empty();
    let copyable = selected && !field.secret;
    let unchanged = |range, copied| Done { range, copied, changed: false };
    match edit {
        Edit::SelectAll => unchanged(CCursorRange::two(CCursor::new(0), CCursor::new(len)), None),
        Edit::Copy => unchanged(range, copyable.then(|| range.slice_str(text.as_str()).to_owned())),
        Edit::Cut if copyable && text.is_mutable() => {
            let copied = range.slice_str(text.as_str()).to_owned();
            let at = text.delete_selected(&range);
            Done { range: CCursorRange::one(at), copied: Some(copied), changed: true }
        }
        Edit::Paste if text.is_mutable() => {
            let Some(clip) = clip.filter(|c| !c.is_empty()) else { return unchanged(range, None) };
            let before = text.as_str().to_owned();
            let mut at = text.delete_selected(&range);
            let line;
            let insert = if field.multiline {
                clip
            } else {
                line = clip.replace("\r\n", " ").replace(['\r', '\n'], " ");
                &line
            };
            text.insert_text_at(&mut at, insert, field.limit);
            let changed = text.as_str() != before;
            Done { range: CCursorRange::one(at), copied: None, changed }
        }
        Edit::Cut | Edit::Paste => unchanged(range, None),
    }
}

/// The field's selection a frame ago, while it has focus.
const LAST: &str = "sc_text_menu_last";
/// The selection a right press landed in, kept while the button is down.
const KEPT: &str = "sc_text_menu_kept";
/// The clipboard state recorded when the menu opened.
const CLIP: &str = "sc_text_menu_clip";
/// The field whose menu is open, and the pass that drew it.
const OPEN: &str = "sc_text_menu_open";

/// Whether `field`'s menu is open (drawn this pass). An expression field's suggestions wait
/// meanwhile, rather than cover the menu.
pub fn menu_open(ctx: &egui::Context, field: egui::Id) -> bool {
    let pass = ctx.cumulative_pass_nr();
    ctx.data(|d| d.get_temp::<(egui::Id, u64)>(egui::Id::unique(OPEN))).is_some_and(|(id, drawn)| id == field && drawn == pass)
}

#[cfg(test)]
thread_local! {
    /// What the tests' clipboard holds: tests never read the system clipboard.
    pub static TEST_CLIPBOARD: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Clipboard snapshot recorded when the text menu opens.
/// On iOS, stores only `UIPasteboard.hasStrings` and defers reading `UIPasteboard.string`
/// until the user explicitly selects Paste so opening the menu for Copy or Select All does
/// not trigger iOS 16+'s paste-permission prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
enum MenuClipboard {
    #[cfg_attr(all(not(test), target_os = "ios"), allow(dead_code))]
    Text(Option<String>),
    #[cfg_attr(not(any(test, target_os = "ios")), allow(dead_code))]
    Deferred(bool),
}

impl MenuClipboard {
    fn snapshot() -> Self {
        #[cfg(all(not(test), target_os = "ios"))]
        {
            Self::Deferred(solidcraft_window_gpu::ios_clipboard_has_text())
        }
        #[cfg(not(all(not(test), target_os = "ios")))]
        {
            Self::Text(clipboard_text())
        }
    }

    fn has_text(&self) -> bool {
        match self {
            Self::Text(text) => text.as_ref().is_some_and(|t| !t.is_empty()),
            Self::Deferred(has) => *has,
        }
    }

    fn text_for(&self, edit: Edit, read: impl FnOnce() -> Option<String>) -> Option<String> {
        if edit != Edit::Paste {
            return None;
        }
        match self {
            Self::Text(text) => text.clone(),
            Self::Deferred(true) => read(),
            Self::Deferred(false) => None,
        }
    }
}

/// The system clipboard's text, if it holds any.
fn clipboard_text() -> Option<String> {
    #[cfg(test)]
    {
        TEST_CLIPBOARD.with(|c| c.borrow().clone())
    }
    #[cfg(all(not(test), not(target_arch = "wasm32"), not(any(target_os = "ios", target_os = "android"))))]
    {
        arboard::Clipboard::new().and_then(|mut c| c.get_text()).ok().filter(|t| !t.is_empty())
    }
    #[cfg(all(not(test), target_os = "ios"))]
    {
        solidcraft_window_gpu::ios_clipboard_text().filter(|t| !t.is_empty())
    }
    #[cfg(all(not(test), any(target_arch = "wasm32", target_os = "android")))]
    {
        None
    }
}

/// The field's selection now, after keeping the one a right press landed in.
fn keep_selection(ui: &Ui, response: &Response, len: usize) -> Option<CCursorRange> {
    let (ctx, id) = (ui.ctx(), response.id);
    let mut state = TextEditState::load(ctx, id)?;
    let now = state.cursor.char_range().map(|r| clamp(r, len));
    let (pressed, down) = ui.input(|i| (i.pointer.button_pressed(egui::PointerButton::Secondary), i.pointer.secondary_down()));
    let last = ctx.data(|d| d.get_temp::<CCursorRange>(id.with(LAST))).map(|r| clamp(r, len));
    let mut kept = ctx.data(|d| d.get_temp::<CCursorRange>(id.with(KEPT)));
    if pressed && response.contains_pointer() {
        // The press put the caret where it landed; inside the selection, the selection stays.
        let inside = |selection: &CCursorRange| {
            let [min, max] = selection.sorted_cursors();
            now.is_some_and(|n| (min.index..=max.index).contains(&n.primary.index))
        };
        kept = last.filter(|l| !l.is_empty() && inside(l));
    }
    if !down {
        kept = None;
    }
    // Read before `data_mut`: both lock the context's memory.
    let focused = response.has_focus();
    let range = match kept {
        Some(keep) => {
            state.cursor.set_char_range(Some(keep));
            state.store(ctx, id);
            Some(keep)
        }
        // The click on a menu row took the focus before the field drew, and egui 0.37 drops an
        // unfocused field's selection: the row acts on the selection of the last focused frame.
        // Drop once emilk/egui#8763 is fixed.
        None if !focused => last.or(now),
        None => now,
    };
    ctx.data_mut(|d| {
        match kept {
            Some(keep) => {
                d.insert_temp(id.with(KEPT), keep);
            }
            None => d.remove::<CCursorRange>(id.with(KEPT)),
        }
        match range.filter(|_| focused) {
            Some(range) => {
                d.insert_temp(id.with(LAST), range);
            }
            None => d.remove::<CCursorRange>(id.with(LAST)),
        }
    });
    range
}

/// The right-click menu of the text field `response` draws, editing `text`: call it right after
/// adding the field's `TextEdit`. A change made from the menu marks `response` changed.
pub fn menu(ui: &Ui, response: &mut Response, text: &mut dyn TextBuffer, field: Field) {
    keep_clipped_mobile_ime(ui, response, text.is_mutable(), field.secret);
    let id = response.id;
    let len = text.as_str().chars().count();
    if response.has_focus() {
        super::keyboard_focus::note_focused_text(ui.ctx(), id, len);
    }
    let range = keep_selection(ui, response, len);
    if !super::Menu::context_active(response) {
        return;
    }
    let keyboard_open = response.has_focus() && ui.input(|input| input.modifiers.shift && input.key_pressed(egui::Key::F10));
    if !super::Menu::response_is_open(response) || response.secondary_clicked() || keyboard_open {
        let clip = MenuClipboard::snapshot();
        ui.ctx().data_mut(|d| d.insert_temp(id.with(CLIP), clip));
    }
    let clip = || ui.ctx().data(|d| d.get_temp::<MenuClipboard>(id.with(CLIP)));
    let state = State {
        editable: text.is_mutable() && ui.is_enabled(),
        selected: range.is_some_and(|r| !r.is_empty()),
        secret: field.secret,
        pastable: clip().is_some_and(|c| c.has_text()),
        text: len > 0,
    };
    let entries = Edit::ALL
        .into_iter()
        .map(|edit| {
            let (row, message, icon, key) = edit.row();
            super::Item::action(row, solidcraft_ui_text::tr_by_id(message), icon).key(&super::chord_label(key)).on_if(enabled(edit, state))
        })
        .collect::<Vec<_>>();
    let escape = super::Menu::response_is_open(response) && ui.ctx().input(|input| input.key_pressed(egui::Key::Escape));
    let output = super::Menu::context_items_output(response, &entries);
    if escape {
        ui.ctx().memory_mut(|memory| memory.request_focus(id));
    }
    let open = output.open;
    let picked = output.picked.and_then(|item| Edit::ALL.into_iter().find(|edit| edit.row().0 == item.id));
    if open {
        let pass = ui.ctx().cumulative_pass_nr();
        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique(OPEN), (id, pass)));
    }
    if open && ui.ctx().input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        // Esc closes the menu alone: the field keeps its focus, and its owner (a dimension's box,
        // a dialog) never sees the key that would cancel it.
        ui.ctx().memory_mut(|m| m.request_focus(id));
    }
    let Some(edit) = picked else { return };
    let pasted = clip().and_then(|c| c.text_for(edit, clipboard_text));
    let done = apply(text, range, edit, pasted.as_deref(), field);
    let ctx = ui.ctx();
    if let Some(copied) = done.copied {
        ctx.copy_text(copied);
    }
    let mut state = TextEditState::load(ctx, id).unwrap_or_default();
    state.cursor.set_char_range(Some(done.range));
    state.store(ctx, id);
    ctx.data_mut(|d| d.insert_temp(id.with(LAST), done.range));
    // The menu's click took the focus: give it back, so the field neither commits nor closes.
    ctx.memory_mut(|m| m.request_focus(id));
    if done.changed {
        response.mark_changed();
    }
}

/// Keep the software keyboard active and scroll a focused editable field back into view
/// when a docked mobile keyboard shrinks `content_rect` and temporarily clips it.
pub(crate) fn keep_clipped_mobile_ime(ui: &Ui, response: &Response, mutable: bool, secret: bool) {
    keep_clipped_mobile_ime_when(ui, response, mutable, secret, cfg!(any(target_os = "ios", target_os = "android")));
}

fn keep_clipped_mobile_ime_when(ui: &Ui, response: &Response, mutable: bool, secret: bool, enabled: bool) {
    if !enabled {
        return;
    }
    let keep = ui.is_visible()
        && ui.is_enabled()
        && mutable
        && response.has_focus()
        && response.sense.interactive()
        && ui.memory(|mem| mem.owns_ime_events(response.id));
    let state_id = response.id.with("sc_ime_content_rect");
    let prev_content_rect = ui.ctx().data(|d| d.get_temp::<egui::Rect>(state_id));
    let current_content_rect = keep.then(|| ui.ctx().content_rect());
    if prev_content_rect != current_content_rect {
        ui.ctx().data_mut(|d| match current_content_rect {
            Some(rect) => {
                d.insert_temp(state_id, rect);
            }
            None => d.remove::<egui::Rect>(state_id),
        });
    }
    if !keep {
        return;
    }
    // Only snap-scroll when the viewport content rect itself changed (docked keyboard / rotation)
    // and clipped the focused edit, never when the user manually scrolled an ancestor ScrollArea.
    let content_changed = prev_content_rect.is_some() && prev_content_rect != current_content_rect;
    if content_changed && !ui.clip_rect().contains_rect(response.rect) {
        ui.scroll_to_rect(response.rect, None);
    }
    // Compute layer transform outside `output_mut` to avoid nested egui context locks (#21091).
    let to_global = ui.ctx().layer_transform_to_global(ui.layer_id()).unwrap_or_default();
    let rect = to_global * response.rect;
    ui.output_mut(|o| {
        if o.ime.is_none() {
            o.ime = Some(egui::output::IMEOutput {
                purpose: if secret { egui::IMEPurpose::Password } else { egui::IMEPurpose::Normal },
                rect,
                cursor_rect: rect,
                should_interrupt_composition: false,
            });
        }
    });
}

#[cfg(test)]
mod mobile_ime_tests {
    use super::keep_clipped_mobile_ime_when;
    use egui::{Context, RawInput, Rect, TextBuffer, TextEdit, pos2, vec2};

    #[test]
    fn keyboard_insets_keep_focused_edit_alive_and_scroll_it_back_into_view() {
        let ctx = Context::default();
        let id = egui::Id::unique("keyboard_insets_field");
        let mut value = "https://solidcraft-consent-ui.invalid/v1".to_owned();
        let mut time = 0.0;
        let mut frame = |height, events| {
            time += 1.0 / 60.0;
            let mut field = Rect::NOTHING;
            let mut clip = Rect::NOTHING;
            let mut output = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, height))),
                    events,
                    time: Some(time),
                    ..Default::default()
                },
                |ui| {
                    egui::ScrollArea::vertical().auto_shrink([false, false]).animated(false).show(ui, |ui| {
                        ui.add_space(300.0);
                        let response = ui.add_sized(vec2(300.0, 40.0), TextEdit::singleline(&mut value).id(id));
                        keep_clipped_mobile_ime_when(ui, &response, value.is_mutable(), false, true);
                        field = response.rect;
                        clip = ui.clip_rect();
                        ui.add_space(100.0);
                    });
                },
            );
            output.textures_delta.clear();
            (output.platform_output.ime, field, clip)
        };

        let (_, field, _) = frame(600.0, vec![]);
        let at = field.center();
        frame(
            600.0,
            vec![
                egui::Event::PointerMoved(at),
                egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
            ],
        );
        let (ime, _, _) = frame(
            600.0,
            vec![
                egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE },
                egui::Event::PointerGone,
            ],
        );
        assert!(ctx.memory(|memory| memory.has_focus(id)), "tap focuses the field");
        assert!(ime.is_some(), "visible focused field requests the keyboard");

        let (ime, field, clip) = frame(160.0, vec![]);
        assert!(!clip.intersects(field), "keyboard initially clips the focused field");
        assert!(ime.is_some(), "clipping after keyboard appears must not disable IME");

        let (ime, _, clip) = frame(160.0, vec![]);
        let ime = ime.expect("keyboard stays enabled during scroll reveal");
        assert!(clip.intersects(ime.cursor_rect), "field is scrolled back into view");

        frame(
            160.0,
            vec![
                egui::Event::PointerMoved(pos2(20.0, 40.0)),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: vec2(0.0, 600.0),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        for _ in 0..3 {
            let (ime, _, clip) = frame(160.0, vec![]);
            let ime = ime.expect("manual scrolling does not dismiss the keyboard");
            assert!(!clip.intersects(ime.cursor_rect), "manual scrolling must not snap back to the edit");
        }

        ctx.memory_mut(|memory| memory.surrender_focus(id));
        assert!(frame(160.0, vec![]).0.is_none(), "blur still dismisses the keyboard");
    }

    #[test]
    fn clipped_mobile_ime_respects_hidden_disabled_readonly_and_blurred_states() {
        for case in ["clipped", "hidden", "disabled", "noninteractive", "readonly", "blurred"] {
            let ctx = Context::default();
            let id = egui::Id::unique(("clipped_ime_controls", case));
            let mut value = "API endpoint".to_owned();
            let raw = || RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 600.0))), ..Default::default() };
            let mut output = ctx.run_ui(raw(), |ui| {
                ui.memory_mut(|memory| memory.request_focus(id));
                let response = ui.add(TextEdit::singleline(&mut value).id(id));
                keep_clipped_mobile_ime_when(ui, &response, value.is_mutable(), false, true);
            });
            output.textures_delta.clear();
            assert!(output.platform_output.ime.is_some(), "{case}: initially focused and editable");
            let mut output = ctx.run_ui(raw(), |ui| {
                ui.set_clip_rect(Rect::from_min_max(pos2(0.0, 0.0), pos2(400.0, 100.0)));
                ui.add_space(300.0);
                match case {
                    "hidden" => ui.set_invisible(),
                    "disabled" => ui.disable(),
                    "blurred" => ui.memory_mut(|memory| memory.surrender_focus(id)),
                    _ => {}
                }
                if case == "readonly" {
                    let mut text = value.as_str();
                    let response = ui.add(TextEdit::singleline(&mut text).id(id));
                    keep_clipped_mobile_ime_when(ui, &response, text.is_mutable(), false, true);
                } else {
                    let response = ui.add(TextEdit::singleline(&mut value).id(id).interactive(case != "noninteractive"));
                    keep_clipped_mobile_ime_when(ui, &response, value.is_mutable(), false, true);
                }
            });
            output.textures_delta.clear();
            assert_eq!(output.platform_output.ime.is_some(), case == "clipped", "{case}");
        }
    }

    #[test]
    fn deferred_ios_clipboard_reads_only_when_paste_is_selected() {
        use super::{Edit, MenuClipboard};
        let mut reads = 0;
        let present = MenuClipboard::Deferred(true);
        assert!(present.has_text());
        for edit in [Edit::Copy, Edit::Cut, Edit::SelectAll] {
            assert_eq!(
                present.text_for(edit, || {
                    reads += 1;
                    Some("secret".to_owned())
                }),
                None
            );
        }
        assert_eq!(reads, 0, "non-paste actions must not read UIPasteboard.string");
        assert_eq!(
            present.text_for(Edit::Paste, || {
                reads += 1;
                Some("pasted".to_owned())
            }),
            Some("pasted".to_owned())
        );
        assert_eq!(reads, 1, "Paste reads UIPasteboard.string once on demand");

        let empty = MenuClipboard::Deferred(false);
        assert!(!empty.has_text());
        assert_eq!(
            empty.text_for(Edit::Paste, || {
                reads += 1;
                Some("unexpected".to_owned())
            }),
            None
        );
        assert_eq!(reads, 1, "empty pasteboard skips reading UIPasteboard.string");
    }
}
