//! Focus-scoped completion keyboard handling before editors and CAD shortcuts see input.

use crate::ui_kit;
use egui::Key;

use crate::params_dialog::{every_parameter, exact_token, suggestions_for, unit_token, word_before};
use solidcraft_theme::Tokens;

#[derive(Clone)]
struct Popup {
    editor: egui::Id,
    frame: u64,
    word: String,
    cursor: usize,
    selected: usize,
    count: usize,
    accept: bool,
    dismissed: bool,
    explicit: bool,
    /// Where each suggestion was drawn, for a press on one (see [`complete`]).
    rows: Vec<egui::Rect>,
    /// The suggestions drawn. The one accepted is taken from them: the names every window reads can be gathered again, or
    /// dropped, by another window's pass between the drawing and this window's next one (#34244 review).
    shown: std::sync::Arc<[crate::params_dialog::Suggestion]>,
    /// A row is selected, so Enter and Tab complete it. A popup opened on a word that is
    /// itself a complete name (`width`) starts unarmed: it only shows the longer names, Enter
    /// and Tab reach the editor as if it were not there, and an arrow key arms it (#3663). A
    /// unit means something only after a value: after a number no popup opens, after a name or
    /// constant (`pi mm`) it is a complete name as above (#8862). A unit typed anywhere else
    /// (`rad` on the way to `radius`) is a prefix like any other and the popup is armed, unless
    /// Enter would turn it into a function: `2 * m` is two metres, not `2 * min(` (#8862).
    /// A press on a row inserts it whether or not the list is armed.
    armed: bool,
    /// A key armed the list (an arrow, or Ctrl+Space). Otherwise `armed` is worked out again
    /// every frame: the names it depends on are gathered only once a box has the focus, and
    /// the text before the word can change under it (`20 mm` replaced by `pi mm`).
    keyed: bool,
    /// The box was empty when last drawn: Down arrow there opens the list.
    empty: bool,
    /// Down arrow in the empty box opened it: every named parameter, however many (#9246).
    every: bool,
    /// The box was typed in since it took the focus. Until then an unarmed list only shows
    /// what longer names there are, for a value the window filled in (`T` in Edit Extrude
    /// lists `tan(`): Escape passes it by and closes the window as it would without the list,
    /// as Enter and Tab do (#9084).
    typed: bool,
}

/// The completion state of the editor with the keyboard in `viewport`: one per window, since each
/// window keeps its own focused editor (a dialog in its own window beside Parameters, #12266).
fn popup_id(viewport: egui::ViewportId) -> egui::Id {
    egui::Id::unique("expression_completion_keyboard").with(viewport)
}

/// The completion state of this window's focused editor. The id is worked out before the data
/// lock is taken: a context call inside it would wait on that lock.
fn stored(ctx: &egui::Context) -> Option<Popup> {
    let id = popup_id(ctx.viewport_id());
    ctx.data(|d| d.get_temp::<Popup>(id))
}

fn store(ctx: &egui::Context, popup: Popup) {
    let id = popup_id(ctx.viewport_id());
    ctx.data_mut(|d| d.insert_temp(id, popup));
}

fn forget(ctx: &egui::Context) {
    let id = popup_id(ctx.viewport_id());
    ctx.data_mut(|d| d.remove::<Popup>(id));
}

/// Run before any TextEdit or viewport shortcuts. Only the focused, recently drawn popup
/// owns these keys. Raw events are removed too: several expression editors inspect raw Tab.
pub(crate) fn begin_frame(ctx: &egui::Context) {
    let Some(mut popup) = stored(ctx) else { return };
    if ctx.memory(|m| m.has_focus(popup.editor))
        && popup.frame.saturating_add(1) >= ctx.cumulative_frame_nr()
        && ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, Key::Space))
    {
        ctx.input_mut(|i| {
            i.raw.events.retain(|e| !matches!(e, egui::Event::Key { key: Key::Space, modifiers, .. } if modifiers.ctrl));
        });
        popup.explicit = true;
        popup.dismissed = false;
        (popup.armed, popup.keyed) = (true, true);
        store(ctx, popup.clone());
    }
    // Down arrow in an empty box opens every named parameter (#9246): one need not remember
    // a letter of the name. Once the list is open, Down moves through it as below.
    if popup.empty
        && (popup.count == 0 || popup.dismissed)
        && ctx.memory(|m| m.has_focus(popup.editor))
        && popup.frame.saturating_add(1) >= ctx.cumulative_frame_nr()
        && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::ArrowDown))
    {
        ctx.input_mut(|i| {
            i.raw.events.retain(|e| !matches!(e, egui::Event::Key { key: Key::ArrowDown, modifiers, .. } if modifiers.is_none()));
        });
        (popup.explicit, popup.every, popup.dismissed) = (true, true, false);
        (popup.armed, popup.keyed, popup.selected) = (true, true, 0);
        store(ctx, popup.clone());
        return;
    }
    let escape_blurred = ctx.input(|i| i.key_pressed(Key::Escape)) && ctx.memory(|m| m.focused().is_none() && m.had_focus_last_frame(popup.editor));
    let focused = ctx.memory(|m| m.has_focus(popup.editor)) || escape_blurred;
    if popup.frame.saturating_add(1) < ctx.cumulative_frame_nr() || !focused || popup.dismissed || popup.count == 0 {
        if !focused || popup.frame.saturating_add(1) < ctx.cumulative_frame_nr() {
            forget(ctx);
        }
        return;
    }
    // Let the editor process a newly typed/deleted prefix before deciding what Enter means.
    // A prior frame's completion must never replace text changed in this input batch.
    if ctx.input(|i| {
        i.raw.events.iter().any(|e| {
            matches!(e, egui::Event::Text(_) | egui::Event::Paste(_) | egui::Event::Key { key: Key::Backspace | Key::Delete, pressed: true, .. })
                || matches!(e, egui::Event::Ime(egui::ImeEvent::Commit(text)) if !text.is_empty())
        })
    }) {
        return;
    }
    let mut consumed = false;
    ctx.input_mut(|input| {
        let mut owned = Vec::new();
        for event in &input.raw.events {
            if let egui::Event::Key { key, pressed: true, modifiers, .. } = event
                && *modifiers == egui::Modifiers::NONE
            {
                match key {
                    Key::ArrowDown if !popup.armed => (popup.armed, popup.keyed, popup.selected) = (true, true, 0),
                    Key::ArrowUp if !popup.armed => (popup.armed, popup.keyed, popup.selected) = (true, true, popup.count - 1),
                    Key::ArrowDown => popup.selected = (popup.selected + 1) % popup.count,
                    Key::ArrowUp => popup.selected = (popup.selected + popup.count - 1) % popup.count,
                    // Unarmed, the typed word is complete: Enter submits it and Tab moves on.
                    Key::Enter | Key::Tab if !popup.armed => continue,
                    Key::Enter | Key::Tab => popup.accept = true,
                    Key::Escape if !popup.armed && !popup.typed => continue,
                    Key::Escape => {
                        popup.dismissed = true;
                        popup.accept = false;
                    }
                    _ => continue,
                }
                owned.push(*key);
                consumed = true;
            }
        }
        let keep = |event: &egui::Event| {
            !matches!(event, egui::Event::Key { key, modifiers, .. }
            if owned.contains(key) && *modifiers == egui::Modifiers::NONE)
        };
        input.events.retain(keep);
        input.raw.events.retain(keep);
    });
    if consumed {
        // egui schedules navigation (and Escape blur) at begin_pass, before this hook.
        ctx.memory_mut(|m| {
            m.move_focus(egui::FocusDirection::None);
            m.request_focus(popup.editor);
        });
    }
    store(ctx, popup);
}

/// Whether [`begin_frame`] just asked the currently focused editor to open completions explicitly
/// (`Ctrl+Space` or `ArrowDown` in an empty box), after consuming that key from raw input (#24011).
pub(crate) fn explicit_open(ctx: &egui::Context) -> bool {
    stored(ctx).is_some_and(|p| ctx.memory(|m| m.has_focus(p.editor)) && (p.explicit || p.every) && !p.dismissed)
}

/// Whether the focused editor currently has an open completion popup, and whether it is accepting
/// the displayed selection on this frame (#24011).
pub(crate) fn open_state(ctx: &egui::Context) -> (bool, bool) {
    stored(ctx).filter(|p| ctx.memory(|m| m.has_focus(p.editor)) && !p.dismissed).map_or((false, false), |p| (p.count > 0, p.accept))
}

fn visible_popup(ctx: &egui::Context, editor: egui::Id) -> Option<Popup> {
    stored(ctx).filter(|p| p.editor == editor && p.count > 0 && !p.dismissed && p.frame.saturating_add(1) >= ctx.cumulative_frame_nr())
}

/// A popup lies outside the draft row. Its click still belongs to the editor,
/// whether press and release arrive together or on separate frames.
pub(crate) fn picking_suggestion(ctx: &egui::Context, editor: egui::Id) -> bool {
    let pending = editor.with("completion_picked_by_press");
    if ctx.data(|d| d.get_temp::<bool>(pending)).is_some() && ctx.input(|i| i.pointer.primary_released()) {
        return true;
    }
    pressed_suggestion(ctx, editor).is_some()
}

fn pressed_suggestion(ctx: &egui::Context, editor: egui::Id) -> Option<usize> {
    let pos = ctx.input(|i| i.pointer.primary_pressed().then(|| i.pointer.interact_pos()).flatten())?;
    visible_popup(ctx, editor)?.rows.iter().position(|r| r.contains(pos))
}

/// Suppress the transient parser message only while browsing a prefix with children.
pub(crate) fn navigating(ctx: &egui::Context, editor: egui::Id) -> bool {
    visible_popup(ctx, editor).is_some_and(|p| p.word.ends_with('.'))
}

/// Whether the suggestions of `editor` are open.
pub(crate) fn showing(ctx: &egui::Context, editor: egui::Id) -> bool {
    visible_popup(ctx, editor).is_some()
}

/// Whether the char at `at` is inside a text in quotes (`'…'` or `"…"`, a doubled quote within
/// it standing for one), as the text parameters' expressions read them.
pub(crate) fn in_quotes(text: &str, at: usize) -> bool {
    let chars: Vec<char> = text.chars().take(at).collect();
    let mut open: Option<char> = None;
    let mut i = 0;
    while let Some(&c) = chars.get(i) {
        match open {
            None if c == '\'' || c == '"' => open = Some(c),
            Some(q) if c == q => {
                if chars.get(i + 1) == Some(&q) {
                    i += 1;
                } else {
                    open = None;
                }
            }
            _ => {}
        }
        i += 1;
    }
    open.is_some()
}

pub(crate) fn complete(ui: &mut egui::Ui, resp: &egui::Response, text: &mut String) -> bool {
    complete_in(ui, resp, text, false)
}

/// [`complete`] for a box of words (sketch Text's `=` expressions): a name in quotes there is
/// text, so nothing is listed. A number field reads `1'` as a foot, so it keeps listing.
pub(crate) fn complete_text(ui: &mut egui::Ui, resp: &egui::Response, text: &mut String) -> bool {
    complete_in(ui, resp, text, true)
}

fn complete_in(ui: &mut egui::Ui, resp: &egui::Response, text: &mut String, quoted_is_text: bool) -> bool {
    let ctx = ui.ctx().clone();
    crate::parameter_hover::show(ui, resp, text, quoted_is_text);
    // The field's right-click menu is open (#8875): the suggestions wait rather than cover it.
    if ui_kit::text_menu_open(&ctx, resp.id) {
        return false;
    }
    // A press on a suggestion takes the focus from the editor before the list can see it
    // clicked, and the editor then gives up what was typed (#3257). The press picks the
    // suggestion under it, and the editor gets its focus back below.
    let pressed_row = pressed_suggestion(&ctx, resp.id);
    // Its release is a click away from the editor, which gives up the focus again: take it back,
    // and don't let the list take that release as a click on another row.
    let picked_by_press = resp.id.with("completion_picked_by_press");
    let released_after_press = ctx.data(|d| d.get_temp::<bool>(picked_by_press)).is_some() && ctx.input(|i| i.pointer.any_released());
    if released_after_press {
        ctx.data_mut(|d| d.remove::<bool>(picked_by_press));
        resp.request_focus();
    }
    if !ctx.memory(|m| m.has_focus(resp.id)) && pressed_row.is_none() {
        return false;
    }
    let state = egui::TextEdit::load_state(&ctx, resp.id);
    let cursor = state.as_ref().and_then(|s| s.cursor.char_range()).map(|r| r.primary.index.0).unwrap_or_else(|| text.chars().count());
    let (start, word) = word_before(text, cursor);
    // In a box of words, words in quotes are text as typed, not names (`='p_S'`, #29737
    // review): nothing to list. In a number field `1'` is a foot.
    if quoted_is_text && in_quotes(text, start) {
        if stored(&ctx).is_some_and(|p| p.editor == resp.id) {
            forget(&ctx);
        }
        return false;
    }
    let previous = stored(&ctx).filter(|p| p.editor == resp.id);
    // Dismissed suggestions stay closed until this box is typed in: another control rewriting
    // its text (a slider dragged while the box keeps the focus) or a moved caret is no reason.
    let dismissed = previous.as_ref().is_some_and(|p| p.dismissed) && !resp.changed();
    let typed = resp.changed() || previous.as_ref().is_some_and(|p| p.typed);
    // What the word follows, blanks aside.
    let before = text.chars().take(start).filter(|c| !c.is_whitespace()).last();
    // A word that is already a complete name opens unarmed: Enter submits it as typed. A unit is
    // a unit after a value it multiplies, a name or constant as much as a number (`pi mm`, #8862);
    // anywhere else (`rad`, half-way to `radius`) it is a prefix, so it stays armed.
    let after_value = before.is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | ')'));
    let armed = !exact_token(&ctx, &word) || (unit_token(&ctx, &word) && !after_value);
    let mut popup = previous.filter(|p| p.word == word && p.cursor == cursor).unwrap_or(Popup {
        editor: resp.id,
        frame: 0,
        word,
        cursor,
        selected: 0,
        count: 0,
        accept: false,
        dismissed,
        explicit: false,
        rows: Vec::new(),
        shown: Default::default(),
        armed,
        keyed: false,
        empty: false,
        every: false,
        typed,
    });
    popup.typed = typed;
    popup.empty = text.is_empty();
    popup.armed = popup.keyed || armed;
    // Never over a control being dragged: the drag dismisses them.
    if ctx.dragged_id().is_some_and(|id| id != resp.id) {
        popup.dismissed = true;
    }
    // A unit right after a number (`2 in`, `10 mm`, the form every dialog starts its sizes in)
    // is a unit, not the start of a name: no popup there, so nothing sits over the OK button.
    let number_before = before.is_some_and(|c| c.is_ascii_digit() || c == '.' || c == ')');
    let suppress_unit = !popup.explicit && number_before && unit_token(&ctx, &popup.word);
    let wants_completions = !popup.dismissed
        && (popup.every
            || (!suppress_unit && (popup.explicit || !popup.word.is_empty()) && !popup.word.chars().next().is_some_and(|c| c.is_ascii_digit())));
    if wants_completions {
        crate::params_dialog::request_completions(&ctx);
    }
    // Enter or Tab was taken for the list as it was drawn, armed: names gathered again since, by another
    // window's pass, do not take that back (#34244 review). Typing starts a new popup, which accepts nothing.
    let drawn = !popup.dismissed && !popup.shown.is_empty();
    let accepting = popup.accept && drawn;
    let taken = accepting || (pressed_row.is_some() && drawn);
    let list: std::sync::Arc<[_]> = if taken {
        popup.shown.clone()
    } else if popup.every {
        every_parameter(&ctx).into()
    } else if suppress_unit {
        Default::default()
    } else {
        suggestions_for(&ctx, &popup.word, popup.explicit).into()
    };
    popup.frame = ctx.cumulative_frame_nr();
    popup.count = list.len();
    popup.selected = popup.selected.min(list.len().saturating_sub(1));
    // A unit Enter would turn into a function submits as typed: `2 * m` is two metres, and
    // `min(` is one arrow key away. A longer parameter (`2 * mm`, `mm_wall`) still completes (#8862).
    let unit_to_function = unit_token(&ctx, &popup.word) && list.get(popup.selected).is_some_and(|s| s.kind == "function");
    popup.armed = popup.keyed || accepting || (armed && !unit_to_function);
    if list.is_empty() || popup.dismissed {
        // Nothing drawn: a press where the rows were is not on one, and a stale accept must
        // never carry over to a later repaint with a different list.
        popup.accept = false;
        popup.rows.clear();
        popup.shown = Default::default();
        store(&ctx, popup);
        return false;
    }
    let mut pick = match pressed_row {
        Some(row) => list.get(row).cloned(),
        None if popup.accept && popup.armed => list.get(popup.selected).cloned(),
        None => None,
    };
    popup.accept = false;
    let t = Tokens::get();
    let options: Vec<_> = list
        .iter()
        .map(|suggestion| ui_kit::PopupOption {
            text: &suggestion.text,
            kind: match suggestion.kind.as_str() {
                "group" => tr!("parameters.hierarchy.namespace_kind"),
                "parameter" => solidcraft_ui_text::tr_label("Parameter"),
                "function" => tr!("ui.function"),
                "unit" => solidcraft_ui_text::tr_label("Unit"),
                "constant" => tr!("ui.constant"),
                _ => &suggestion.kind,
            },
            detail: &suggestion.detail,
            color: match suggestion.kind.as_str() {
                "parameter" => t.form_ink,
                "function" => t.form_primary,
                _ => t.form_dim,
            },
        })
        .collect();
    let list_id = resp.id.with("completions");
    let icons: Vec<_> = list
        .iter()
        .map(|s| match s.kind.as_str() {
            "group" => "folder",
            "parameter" => "params",
            _ => "",
        })
        .collect();
    if let Some(index) = ui_kit::popup_list_with_icons(
        &ctx,
        list_id,
        resp.rect,
        popup.armed.then_some(popup.selected),
        &options,
        // Unarmed, the typed word is complete and Enter submits it; an arrow key arms the list.
        // Escape is the window's until the box is typed in.
        solidcraft_ui_text::tr_label(if popup.armed {
            "↑ ↓ choose · Enter / Tab complete · Esc dismiss"
        } else if popup.typed {
            "↑ ↓ choose · Enter applies what you typed · Esc dismiss"
        } else {
            "↑ ↓ choose · Enter applies this value"
        }),
        &icons,
    ) && pick.is_none()
        && !released_after_press
    {
        pick = list.get(index).cloned();
    }
    popup.rows = ctx.data(|d| d.get_temp::<Vec<egui::Rect>>(list_id.with("rows"))).unwrap_or_default();
    popup.shown = list;
    store(&ctx, popup);
    let Some(crate::params_dialog::Suggestion { text: pick, kind, .. }) = pick else { return false };
    let chars: Vec<char> = text.chars().collect();
    // A parameter takes the place of a plain value (`5 mm`) the caret is beside: joined to the
    // number it would mean nothing (#36847). A leading `=` stays: sketch Text reads what follows
    // it as an expression, and the name alone as words. The sketch dimension box does the same with a
    // dimension clicked for its name.
    let replaces_value = matches!(kind.as_str(), "parameter" | "group") && solidcraft_engine::doc::expr::is_literal(text);
    let value_at = chars.iter().position(|c| !c.is_whitespace()).filter(|i| chars.get(*i) == Some(&'=')).map_or(0, |i| i + 1);
    let (start, cursor) = if replaces_value { (value_at, chars.len()) } else { (start, cursor) };
    let before: String = chars.get(..start).map(|s| s.iter().collect()).unwrap_or_default();
    // Replace the rest of this same token too, including a stale path
    // suffix. Never consume a decimal operand (such as `.5`), the next
    // operator, unit or expression.
    let mut end = cursor.min(chars.len());
    if start < end && !pick.ends_with('(') {
        while let Some(&c) = chars.get(end) {
            if c.is_alphanumeric() || c == '_' {
                end += 1;
            } else if c == '.' {
                if chars.get(end + 1).is_some_and(char::is_ascii_digit) {
                    break;
                }
                end += 1;
            } else {
                break;
            }
        }
    }
    let after: String = chars.get(end..).map(|s| s.iter().collect()).unwrap_or_default();
    *text = format!("{before}{pick}{after}");
    let mut state = state.unwrap_or_default();
    state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(start + pick.chars().count()))));
    state.store(&ctx, resp.id);
    resp.request_focus();
    if pressed_row.is_some() && !ctx.input(|i| i.pointer.primary_released()) {
        ctx.data_mut(|d| d.insert_temp(picked_by_press, true));
    }
    // Do not leave the accepted popup owning Enter on the next frame.
    forget(&ctx);
    true
}

/// The open popup for tests: (number of rows, armed).
#[cfg(test)]
pub(crate) fn popup_state(ctx: &egui::Context) -> Option<(usize, bool)> {
    stored(ctx).filter(|p| p.count > 0 && !p.dismissed).map(|p| (p.count, p.armed))
}

#[cfg(test)]
mod tests {
    /// #29737 review: a name in quotes is text, so it is not completed; a doubled quote stays
    /// within the text, and a name after the closing quote is completed again.
    #[test]
    fn a_word_in_quotes_is_text_not_a_name() {
        let at = |t: &str| super::in_quotes(t, t.chars().count());
        assert!(!at("=p_S"));
        assert!(at("='p_S"));
        assert!(at("=\"p_S"));
        assert!(at("='it''s p_S"));
        assert!(!at("='SN-' + p_S"));
        assert!(!at("='a''' + p_S"));
        assert!(at("=\"'\" + 'p_S"));
    }

    use super::*;
    use crate::params_dialog::suggestions;
    use crate::{SolveApp, params_dialog};
    use serde_json::json;

    struct Editor {
        ctx: egui::Context,
        app: SolveApp,
        text: String,
        id: egui::Id,
        accepted: bool,
        leaked: Vec<Key>,
        /// A box of words, as sketch Text's: [`complete_text`].
        words: bool,
        /// The names are dropped before each frame's editor, as another window's pass can do.
        dropped: bool,
    }

    impl Editor {
        fn new(text: &str) -> Self {
            let ctx = crate::fonts::test_context();
            let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
            for (name, value) in [("width", 40), ("width_extra", 50), ("wing", 20), ("wire", 10), ("radius", 10)] {
                app.run("parameters.add", json!({"name":name,"expression":format!("{value} mm")})).unwrap();
            }
            params_dialog::publish(&mut app, &ctx);
            let id = egui::Id::unique("completion_test_editor");
            ctx.memory_mut(|m| m.request_focus(id));
            let mut editor = Self { ctx, app, text: text.into(), id, accepted: false, leaked: Vec::new(), words: false, dropped: false };
            editor.frame(Vec::new());
            let mut state = egui::TextEdit::load_state(&editor.ctx, id).unwrap();
            state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(text.chars().count()))));
            state.store(&editor.ctx, id);
            editor.frame(Vec::new());
            editor
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            self.accepted = false;
            self.leaked.clear();
            let mut output = self.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 400.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    begin_frame(ui.ctx());
                    if self.dropped {
                        params_dialog::drop_completions(ui.ctx());
                    } else {
                        params_dialog::publish(&mut self.app, ui.ctx());
                    }
                    egui::CentralPanel::default().show(ui, |ui| {
                        let response = ui.add(egui::TextEdit::singleline(&mut self.text).id(self.id));
                        let complete = if self.words { complete_text } else { complete };
                        self.accepted = complete(ui, &response, &mut self.text);
                        for key in [Key::ArrowUp, Key::ArrowDown, Key::Enter, Key::Tab, Key::Escape] {
                            if ui.input(|i| {
                                i.key_pressed(key)
                                    || i.raw.events.iter().any(|e| matches!(e, egui::Event::Key { key:k, pressed:true, .. } if *k == key))
                            }) {
                                self.leaked.push(key);
                            }
                        }
                    });
                },
            );
            // Nothing paints these frames: drop their texture updates on purpose.
            output.textures_delta.clear();
        }

        fn frames(&mut self, n: usize) {
            for _ in 0..n {
                self.frame(Vec::new());
            }
        }

        fn key(&mut self, key: Key) {
            self.frame(vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }]);
        }

        fn cursor(&self) -> usize {
            egui::TextEdit::load_state(&self.ctx, self.id).unwrap().cursor.char_range().unwrap().primary.index.0
        }

        fn selected(&self) -> usize {
            stored(&self.ctx).unwrap().selected
        }

        /// (rows, armed) of the open popup.
        fn popup(&self) -> Option<(usize, bool)> {
            popup_state(&self.ctx)
        }
    }

    /// #8533: a long parameter name widens the completion popup past a narrow editor.
    #[test]
    fn long_parameter_names_widen_the_completion_popup() {
        let short = Editor::new("wi");
        assert!(showing(&short.ctx, short.id));
        let short_w = crate::scenario::rect_of("dialog:suggestions").map(|r| r.width()).unwrap_or(0.0);

        let ctx = crate::fonts::test_context();
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        let long = "Driver_MountHole_to_Cover_Shared_Base_Layout_Angle";
        app.run("parameters.add", json!({"name": long, "expression": "8 deg"})).unwrap();
        params_dialog::publish(&mut app, &ctx);
        let id = egui::Id::unique("long_name_completion");
        ctx.memory_mut(|m| m.request_focus(id));
        let mut text = "Driver".to_string();
        let mut output = ctx.run_ui(
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 400.0))), ..Default::default() },
            |ui| {
                begin_frame(ui.ctx());
                params_dialog::publish(&mut app, ui.ctx());
                egui::CentralPanel::default().show(ui, |ui| {
                    let response = ui.add(egui::TextEdit::singleline(&mut text).id(id).desired_width(120.0));
                    let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
                    state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(text.chars().count()))));
                    state.store(ui.ctx(), id);
                    let _ = complete(ui, &response, &mut text);
                });
            },
        );
        output.textures_delta.clear();
        // A second frame so the popup sees the caret after "Driver".
        let mut output = ctx.run_ui(
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 400.0))), ..Default::default() },
            |ui| {
                begin_frame(ui.ctx());
                params_dialog::publish(&mut app, ui.ctx());
                egui::CentralPanel::default().show(ui, |ui| {
                    let response = ui.add(egui::TextEdit::singleline(&mut text).id(id).desired_width(120.0));
                    let _ = complete(ui, &response, &mut text);
                });
            },
        );
        output.textures_delta.clear();
        assert!(suggestions(&ctx, "Driver").iter().any(|s| s.text == long));
        let long_w = crate::scenario::rect_of("dialog:suggestions").map(|r| r.width()).unwrap_or(0.0);
        assert!(long_w > short_w + 40.0, "long name popup {long_w} should outgrow short {short_w}");
        assert!(long_w > 200.0, "popup should not stay locked to a narrow editor ({long_w})");
    }

    #[test]
    fn arrows_cycle_without_moving_caret_enter_accepts_selected_without_leaking() {
        let mut e = Editor::new("2 * wi");
        let list = suggestions(&e.ctx, "wi");
        assert!(list.len() >= 3);
        let cursor = e.cursor();
        e.key(Key::ArrowDown);
        assert_eq!(e.selected(), 1);
        assert_eq!(e.cursor(), cursor);
        assert!(e.leaked.is_empty());
        e.key(Key::ArrowUp);
        assert_eq!(e.selected(), 0);
        e.key(Key::ArrowUp);
        assert_eq!(e.selected(), list.len() - 1);
        e.key(Key::Enter);
        assert_eq!(e.text, format!("2 * {}", list.last().unwrap().text));
        assert!(e.accepted);
        assert!(e.leaked.is_empty());
        assert_eq!(e.cursor(), e.text.chars().count());
        assert!(e.ctx.memory(|m| m.has_focus(e.id)));
    }

    #[test]
    fn picking_a_parameter_keeps_the_add_row_open_for_more_arithmetic() {
        for separate_frames in [false, true] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.run("parameters.group.create", json!({"name":"servo","namespace":true})).unwrap();
            h.app.run("parameters.add", json!({"name":"servo.hole","expression":"4 mm"})).unwrap();
            h.run(&json!([
                {"start":"parameters.change"}, {"click":{"handle":"dialog:table:user:add"}},
                {"text":"drill_fit"}, {"key":"Enter"}, {"text":"servo."}
            ]))
            .unwrap();
            h.frames(4);
            let pos = stored(&h.ctx).unwrap().rows[0].center();
            h.app.synthetic.push(egui::Event::PointerMoved(pos));
            h.frame();
            for pressed in [true, false] {
                h.app.synthetic.push(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                });
                if separate_frames || !pressed {
                    h.frame();
                }
            }
            h.frames(3);
            assert!(h.app.session.doc.param("drill_fit").is_none(), "completion must not commit the draft");
            h.run(&json!([{"text":" + 0.2 mm"}, {"key":"Enter"}])).unwrap();
            h.frames(3);
            assert_eq!(h.app.session.doc.param("drill_fit").unwrap().expr, "servo.hole + 0.2 mm");
        }
    }

    #[test]
    fn namespaces_navigate_and_replace_only_the_token_at_the_caret() {
        let mut e = Editor::new("width + serOld.width * 2");
        let root = e.app.run("parameters.group.create", json!({"name":"servo","namespace":true})).unwrap();
        e.app.run("parameters.group.create", json!({"name":"mounting","parent":root["group"]["id"]})).unwrap();
        e.app.run("parameters.add", json!({"name":"servo.mounting.hole","expression":"2 mm"})).unwrap();
        e.app.run("parameters.add", json!({"name":"servo.width","expression":"20 mm"})).unwrap();
        let mut state = egui::TextEdit::load_state(&e.ctx, e.id).unwrap();
        state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(11))));
        state.store(&e.ctx, e.id);
        e.frames(3);
        assert_eq!(suggestions(&e.ctx, "ser")[0].text, "servo.");
        e.key(Key::Tab);
        assert_eq!(e.text, "width + servo. * 2");
        e.frames(3);
        assert!(navigating(&e.ctx, e.id));
        assert_eq!(suggestions(&e.ctx, "servo.").iter().map(|s| s.text.as_str()).collect::<Vec<_>>(), ["servo.mounting.", "servo.width"]);
        let at = stored(&e.ctx).unwrap().rows[0].center();
        e.frame(vec![egui::Event::PointerMoved(at)]);
        for pressed in [true, false] {
            e.frame(vec![egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }]);
        }
        assert_eq!(e.text, "width + servo.mounting. * 2");
        e.frames(3);
        e.key(Key::Enter);
        assert_eq!(e.text, "width + servo.mounting.hole * 2");
        assert_eq!(e.cursor(), "width + servo.mounting.hole".len());
        e.frames(2);
        assert!(!navigating(&e.ctx, e.id));
        assert!(e.ctx.memory(|m| m.has_focus(e.id)));
        assert!(suggestions(&e.ctx, "servo..").is_empty());
        assert!(suggestions(&e.ctx, "missing.").is_empty());
    }

    #[test]
    fn completion_search_reaches_beyond_the_first_command_page() {
        let mut e = Editor::new("zzz");
        e.app.run("parameters.group.create", json!({"name":"servo","namespace":true})).unwrap();
        let mut csv = "name,expression\n".to_string();
        for i in 0..300 {
            csv.push_str(&format!("part_{i},1 mm\n"));
        }
        csv.push_str("servo.zzz_width,20 mm\n");
        e.app.run("parameters.import", json!({"text":csv})).unwrap();
        e.frames(3);
        assert_eq!(suggestions(&e.ctx, "zzz")[0].text, "servo.zzz_width");
        assert!(suggestions(&e.ctx, "servo.")[0].detail.contains("20"));
        e.key(Key::Escape);
        assert!(e.popup().is_none());
    }

    /// #3257: a click on a suggestion inserts it, though the press takes the focus from the
    /// editor first; the editor keeps its focus and its caret goes after the inserted name.
    #[test]
    fn clicking_a_suggestion_inserts_it() {
        let mut e = Editor::new("2 * wi");
        let list = suggestions(&e.ctx, "wi");
        let rows = stored(&e.ctx).unwrap().rows;
        assert_eq!(rows.len(), list.len());
        let at = rows[1].center();
        let button =
            |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        e.frame(vec![egui::Event::PointerMoved(at)]);
        e.frame(vec![button(true)]);
        assert!(e.accepted, "the press picked the suggestion under it");
        e.frame(vec![button(false)]);
        assert_eq!(e.text, format!("2 * {}", list[1].text));
        assert!(e.ctx.memory(|m| m.has_focus(e.id)), "the editor keeps the focus");
        assert_eq!(e.cursor(), e.text.chars().count());
    }

    #[test]
    fn tab_accepts_selection_filtering_resets_it_and_escape_dismisses() {
        let mut e = Editor::new("wi");
        e.key(Key::ArrowDown);
        let expected = suggestions(&e.ctx, "wi").get(1).unwrap().text.clone();
        e.key(Key::Tab);
        assert_eq!(e.text, expected);
        assert!(e.accepted && e.leaked.is_empty());
        let mut e = Editor::new("wi");
        e.key(Key::ArrowDown);
        e.frame(vec![egui::Event::Text("d".into())]);
        assert_eq!(e.text, "wid");
        assert_eq!(e.selected(), 0);
        e.key(Key::Escape);
        assert!(e.leaked.is_empty());
        assert_eq!(e.text, "wid");
        e.key(Key::Enter);
        assert!(!e.accepted);
        assert!(e.leaked.contains(&Key::Enter));
    }

    /// Text another control writes into the box (a slider drag) leaves dismissed suggestions
    /// closed, though they would offer something for the new word; typing opens them again.
    #[test]
    fn dismissed_suggestions_stay_closed_until_the_box_is_typed_in() {
        let mut e = Editor::new("wid");
        assert!(showing(&e.ctx, e.id));
        e.key(Key::Escape);
        assert!(!showing(&e.ctx, e.id));
        e.text = "wir".into();
        e.frame(Vec::new());
        assert!(!suggestions(&e.ctx, "wir").is_empty());
        assert!(!showing(&e.ctx, e.id), "a rewritten value does not reopen them");
        e.key(Key::Backspace);
        assert_eq!(e.text, "wi");
        assert!(showing(&e.ctx, e.id), "typing does");
    }

    #[test]
    fn absent_popup_preserves_editor_and_application_keys() {
        let mut e = Editor::new("123");
        e.key(Key::ArrowDown);
        assert!(e.leaked.contains(&Key::ArrowDown));
        e.key(Key::Escape);
        assert!(e.leaked.contains(&Key::Escape));
        assert!(!e.ctx.memory(|m| m.has_focus(e.id)));
        e.ctx.memory_mut(|m| m.request_focus(e.id));
        e.frame(Vec::new());
        let mut state = egui::TextEdit::load_state(&e.ctx, e.id).unwrap();
        state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(e.text.chars().count()))));
        state.store(&e.ctx, e.id);
        e.frame(vec![egui::Event::Text("4".into())]);
        assert_eq!(e.text, "1234");
    }

    /// A word that is itself a complete name submits on Enter and lets Tab move on, whether or
    /// not longer names share its prefix. Those names stay listed, unarmed, so `width` shows
    /// `width_extra` instead of nothing (#3663).
    #[test]
    fn exact_tokens_submit_without_completing_longer_names() {
        for (text, rows) in [("width", true), ("2 mm", false)] {
            for key in [Key::Enter, Key::Tab] {
                let mut e = Editor::new(text);
                let popup = e.popup();
                assert_eq!(popup.is_some(), rows, "{text:?}: {popup:?}");
                if let Some((count, armed)) = popup {
                    assert!(count > 0 && !armed, "{text:?}: {popup:?}");
                }
                e.key(key);
                assert_eq!(e.text, text);
                assert!(!e.accepted);
                assert!(e.leaked.contains(&key), "{text:?} {key:?}");
            }
        }
    }

    /// A list that opened by itself on a value the window filled in leaves Escape to the window
    /// (#9084); once the box is typed in, Escape dismisses the list first.
    #[test]
    fn escape_passes_an_unarmed_list_until_the_box_is_typed_in() {
        let mut e = Editor::new("width");
        assert_eq!(e.popup().map(|(_, armed)| armed), Some(false));
        e.key(Key::Escape);
        assert!(e.leaked.contains(&Key::Escape));
        assert!(!e.ctx.memory(|m| m.has_focus(e.id)));

        let mut e = Editor::new("widt");
        e.frame(vec![egui::Event::Text("h".into())]);
        assert_eq!(e.text, "width");
        assert_eq!(e.popup().map(|(_, armed)| armed), Some(false));
        e.key(Key::Escape);
        assert!(e.leaked.is_empty());
        assert!(!showing(&e.ctx, e.id));
        assert!(e.ctx.memory(|m| m.has_focus(e.id)));
    }

    /// From the unarmed popup an arrow key picks a row (Down the first, Up the last); Enter or
    /// Tab then complete it as usual.
    #[test]
    fn arrows_arm_the_popup_on_an_exact_token() {
        let mut e = Editor::new("width");
        assert!(suggestions(&e.ctx, "width").iter().any(|s| s.text == "width_extra"));
        assert_eq!(e.popup().map(|(_, armed)| armed), Some(false));
        e.key(Key::ArrowDown);
        assert_eq!(e.popup().map(|(_, armed)| armed), Some(true));
        assert_eq!(e.selected(), 0);
        assert!(e.leaked.is_empty());
        e.key(Key::Enter);
        assert_eq!(e.text, "width_extra");
        assert!(e.accepted && e.leaked.is_empty());

        let mut e = Editor::new("2 * width");
        assert_eq!(e.popup().map(|(_, armed)| armed), Some(false));
        e.key(Key::ArrowUp);
        let (count, armed) = e.popup().unwrap();
        assert!(armed);
        assert_eq!(e.selected(), count - 1);
        e.key(Key::Tab);
        assert!(e.accepted && e.text.starts_with("2 * "));
        assert_ne!(e.text, "2 * width");
    }

    /// A unit right after a number is a unit: `10 mm` opens no popup even with a parameter
    /// `mm_wall` defined (a dialog starting on `2 in` otherwise listed names over its OK button),
    /// and Enter submits `10 mm`. After an operator the same word is a prefix again: `2 * mm`
    /// lists `mm_wall`, armed, so Enter completes it.
    #[test]
    fn a_unit_after_a_number_opens_no_popup() {
        let mut e = Editor::new("10 mm");
        assert!(e.popup().is_none());
        e.app.run("parameters.add", json!({"name":"mm_wall","expression":"3 mm"})).unwrap();
        e.frame(Vec::new());
        assert!(e.popup().is_none(), "{:?}", e.popup());
        assert!(suggestions(&e.ctx, "mm").iter().any(|s| s.text == "mm_wall"));
        e.key(Key::Enter);
        assert_eq!(e.text, "10 mm");
        assert!(!e.accepted && e.leaked.contains(&Key::Enter));

        let mut e = Editor::new("2 * mm");
        e.app.run("parameters.add", json!({"name":"mm_wall","expression":"3 mm"})).unwrap();
        e.frame(Vec::new());
        assert_eq!(e.popup(), Some((1, true)));
        e.key(Key::Enter);
        assert_eq!(e.text, "2 * mm_wall");
    }

    /// A unit after a name or constant multiplies it, as after a number: `pi mm` is π mm and
    /// `pi rad` half a turn. The longer names are listed unarmed, so Enter submits what was
    /// typed, and Down then Enter still completes `mm_wall` or `radius` (#8862).
    #[test]
    fn a_unit_after_a_name_submits_as_typed() {
        for (text, longer) in [("pi mm", "pi mm_wall"), ("pi rad", "pi radius")] {
            for arrow in [false, true] {
                let mut e = Editor::new(text);
                e.app.run("parameters.add", json!({"name":"mm_wall","expression":"3 mm"})).unwrap();
                e.frame(Vec::new());
                assert_eq!(e.popup(), Some((1, false)), "{text}");
                if arrow {
                    e.key(Key::ArrowDown);
                }
                e.key(Key::Enter);
                if arrow {
                    assert_eq!(e.text, longer);
                    assert!(e.accepted && e.leaked.is_empty(), "{text}");
                } else {
                    assert_eq!(e.text, text);
                    assert!(!e.accepted && e.leaked.contains(&Key::Enter), "{text}");
                }
            }
        }
    }

    /// A unit after an operator whose first longer name is a function is a unit: Enter submits
    /// `2 * m` as typed instead of writing `2 * min(`. The functions are listed unarmed, and Down
    /// then Enter still completes one (#8862).
    #[test]
    fn a_unit_that_would_become_a_function_submits_as_typed() {
        for arrow in [false, true] {
            let mut e = Editor::new("2 * m");
            let first = suggestions(&e.ctx, "m").first().cloned().expect("`m` starts a longer name");
            assert_eq!(first.kind, "function", "{}", first.text);
            assert_eq!(e.popup().map(|(_, armed)| armed), Some(false));
            if arrow {
                e.key(Key::ArrowDown);
            }
            e.key(Key::Enter);
            if arrow {
                assert_eq!(e.text, format!("2 * {}", first.text));
                assert!(e.accepted && e.leaked.is_empty());
            } else {
                assert_eq!(e.text, "2 * m");
                assert!(!e.accepted && e.leaked.contains(&Key::Enter));
            }
        }
    }

    /// Whether Enter completes follows the text as it is now, also when the word and the caret
    /// stay where they were: `pi*mm` replaced by `pi mm` in one go (a paste over the selected
    /// text) leaves `mm` at the same place, and Enter must then submit `pi mm` (#8862).
    #[test]
    fn replacing_the_text_before_a_unit_rearms_the_list() {
        let mut e = Editor::new("pi*mm");
        e.app.run("parameters.add", json!({"name":"mm_wall","expression":"3 mm"})).unwrap();
        e.frame(Vec::new());
        assert_eq!(e.popup(), Some((1, true)), "after `*` a unit is a prefix");
        e.frame(vec![egui::Event::Key { key: Key::A, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND }]);
        e.frame(vec![egui::Event::Text("pi mm".into())]);
        assert_eq!(e.cursor(), 5);
        assert_eq!(e.popup(), Some((1, false)));
        e.key(Key::Enter);
        assert_eq!(e.text, "pi mm");
        assert!(!e.accepted && e.leaked.contains(&Key::Enter));
    }

    /// Typing a name letter by letter passes through words that happen to be units: `ra` lists
    /// `radius` selected, and `rad` must keep it selected, so Enter completes the name instead
    /// of submitting one radian into a length (found testing #3663).
    #[test]
    fn a_unit_typed_on_the_way_to_a_name_stays_armed() {
        let mut e = Editor::new("ra");
        assert_eq!(e.popup().map(|(_, armed)| armed), Some(true));
        e.frame(vec![egui::Event::Text("d".into())]);
        assert_eq!(e.text, "rad");
        assert_eq!(e.popup(), Some((1, true)));
        e.key(Key::Enter);
        assert_eq!(e.text, "radius");
        assert!(e.accepted && e.leaked.is_empty());
    }

    #[test]
    fn typing_and_enter_in_one_batch_does_not_accept_stale_prefix() {
        let mut e = Editor::new("wi");
        e.frame(vec![
            egui::Event::Text("dth".into()),
            egui::Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE },
        ]);
        assert_eq!(e.text, "width");
        assert!(!e.accepted);
        assert!(e.leaked.contains(&Key::Enter));
    }

    /// (#34244 review) The same for text an input method commits: with the list open on `pi*mm`, `pi mm`
    /// committed over it and Enter in one batch submit `pi mm`, whose word and caret are those the list was
    /// drawn for. Fails when the commit does not count as typing: the box read `pi mm_wall`.
    #[test]
    fn an_input_methods_commit_and_enter_in_one_batch_do_not_accept_the_old_list() {
        let mut e = Editor::new("pi*");
        e.app.run("parameters.add", json!({"name": "mm_wall", "expression": "3 mm"})).unwrap();
        e.frame(vec![egui::Event::Text("mm".into())]);
        e.frame(Vec::new());
        assert!(stored(&e.ctx).is_some_and(|p| p.armed && p.count > 0), "the list is open and would take Enter");
        let mut state = egui::TextEdit::load_state(&e.ctx, e.id).unwrap();
        state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(5))));
        state.store(&e.ctx, e.id);
        e.frame(vec![
            egui::Event::Ime(egui::ImeEvent::Commit("pi mm".into())),
            egui::Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE },
        ]);
        assert_eq!((e.text.as_str(), e.accepted), ("pi mm", false));
        assert!(e.leaked.contains(&Key::Enter), "Enter submits what was typed");
    }

    #[test]
    fn ctrl_space_opens_empty_expression_suggestions_and_reopens_dismissed_ones() {
        for prefix in ["", "wi"] {
            let mut e = Editor::new(prefix);
            if !prefix.is_empty() {
                e.key(Key::Escape);
            }
            e.frame(vec![egui::Event::Key { key: Key::Space, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::CTRL }]);
            let popup = stored(&e.ctx).unwrap();
            assert!(popup.explicit && !popup.dismissed && popup.count > 0);
            assert_eq!(e.text, prefix, "Ctrl+Space does not add a space");
            e.key(Key::Tab);
            assert!(e.accepted);
            assert!(!e.text.is_empty());
        }
    }

    /// #36847: a parameter picked while the box holds a plain value replaces that value, with the
    /// caret before the number or after it, by key or by a press. A leading `=` stays, which makes
    /// sketch Text an expression. A function there, and anything picked within an expression, still
    /// goes in at the caret.
    #[test]
    fn a_picked_parameter_replaces_a_plain_value() {
        let open = |text: &str, caret: usize, pick: &str| {
            let mut e = Editor::new(text);
            let mut state = egui::TextEdit::load_state(&e.ctx, e.id).unwrap();
            state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(caret))));
            state.store(&e.ctx, e.id);
            e.frames(2);
            e.frame(vec![egui::Event::Key { key: Key::Space, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::CTRL }]);
            let word = word_before(text, caret).1;
            let row = suggestions_for(&e.ctx, &word, true).iter().position(|s| s.text == pick);
            (e, row.unwrap_or_else(|| panic!("{pick} is offered in {text:?} at {caret}")))
        };
        for (text, caret, pick, want) in [
            ("5 mm", 0, "width", "width"),
            ("5 mm", 2, "width", "width"),
            ("-2.5", 0, "width", "width"),
            ("=5 mm", 3, "width", "=width"),
            ("= 5 mm", 1, "width", "=width"),
            ("5 mm + wi", 9, "width", "5 mm + width"),
            ("5 wi", 4, "width", "5 width"),
            ("5 m", 3, "min(", "5 min("),
        ] {
            let (mut e, row) = open(text, caret, pick);
            for _ in 0..row {
                e.key(Key::ArrowDown);
            }
            e.key(Key::Enter);
            assert_eq!((e.text.as_str(), e.accepted), (want, true), "{text:?} at {caret}");
            assert_eq!(e.cursor(), want.find(pick).unwrap() + pick.len(), "{text:?} at {caret}");
        }
        // Sketch Text's expression keeps its `=` too, and with it follows the parameter.
        let (mut e, row) = open("=5 mm", 3, "width");
        e.words = true;
        for _ in 0..row {
            e.key(Key::ArrowDown);
        }
        e.key(Key::Enter);
        assert_eq!((e.text.as_str(), e.accepted), ("=width", true));

        let (mut e, row) = open("5 mm", 2, "width");
        e.frame(Vec::new());
        let pos = stored(&e.ctx).unwrap().rows[row].center();
        for pressed in [true, false] {
            let button = egui::PointerButton::Primary;
            e.frame(vec![egui::Event::PointerMoved(pos), egui::Event::PointerButton { pos, button, pressed, modifiers: egui::Modifiers::NONE }]);
        }
        assert_eq!(e.text, "width");
    }

    /// #9246: Down arrow in an empty box lists every named parameter, past the eight rows a
    /// typed word shows; the list scrolls to the chosen row and Enter inserts it. In a box that
    /// already holds text, Down stays the editor's.
    #[test]
    fn down_arrow_in_an_empty_box_lists_every_parameter_and_scrolls() {
        let mut e = Editor::new("");
        for i in 1..=15 {
            e.app.run("parameters.add", json!({"name":format!("p{i:02}"),"expression":"1 mm"})).unwrap();
        }
        e.frame(Vec::new());
        assert_eq!(e.popup(), None, "an empty box shows nothing until asked");
        e.key(Key::ArrowDown);
        e.frame(Vec::new());
        assert!(!e.leaked.contains(&Key::ArrowDown));
        assert_eq!(e.popup(), Some((20, true)), "every parameter, armed on the first");
        assert_eq!(e.selected(), 0);
        assert!(e.text.is_empty());

        e.key(Key::ArrowUp);
        e.frames(2);
        assert_eq!(e.selected(), 19);
        let rows = stored(&e.ctx).unwrap().rows;
        assert!(rows.last().is_some_and(|r| r.area() > 0.0), "the chosen last row is scrolled into view");
        assert!(rows.first().is_some_and(|r| r.area() <= 0.0), "the first row has scrolled out: {:?}", rows.first());
        let last = params_dialog::every_parameter(&e.ctx).last().map(|s| s.text.clone()).unwrap();
        e.key(Key::Enter);
        assert!(e.accepted);
        assert_eq!(e.text, last);

        let mut typed = Editor::new("width + ");
        typed.key(Key::ArrowDown);
        assert!(typed.leaked.contains(&Key::ArrowDown), "a box with text keeps Down for itself");
        assert_eq!(typed.popup(), None);

        // Preferences caps the list, so a large design does not list thousands; a hand-edited
        // cap below the accepted range still lists a few.
        for (cap, listed) in [(12, 12), (0, 5)] {
            let mut capped = Editor::new("");
            for i in 1..=15 {
                capped.app.run("parameters.add", json!({"name":format!("p{i:02}"),"expression":"1 mm"})).unwrap();
            }
            capped.app.preferences.parameter_list_rows = cap;
            capped.key(Key::ArrowDown);
            capped.frame(Vec::new());
            assert_eq!(capped.popup(), Some((listed, true)), "cap {cap}");
        }
    }

    #[test]
    fn modified_navigation_remains_available_to_the_editor() {
        let mut e = Editor::new("wi");
        e.frame(vec![egui::Event::Key {
            key: Key::ArrowUp,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers { ctrl: true, ..Default::default() },
        }]);
        assert!(e.leaked.contains(&Key::ArrowUp));
        assert!(!e.accepted);
        let mut e = Editor::new("wi");
        e.frame(vec![egui::Event::Key {
            key: Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers { shift: true, ..Default::default() },
        }]);
        assert!(e.leaked.contains(&Key::Tab));
        assert_eq!(e.text, "wi");
        assert!(!e.accepted);
    }

    /// (#34244 review) Enter takes the suggestion that was drawn also when the names were dropped since: the main window's
    /// pass drops them after a parameter changed, before a dialog in its own window reads its Enter. Before, the Enter
    /// was taken and nothing was completed.
    #[test]
    fn enter_takes_the_suggestion_drawn_after_another_window_dropped_the_names() {
        let mut e = Editor::new("wi");
        assert!(e.popup().is_some_and(|(rows, armed)| rows > 1 && armed), "{:?}", e.popup());
        e.key(Key::ArrowDown);
        let drawn = stored(&e.ctx).unwrap();
        let second = drawn.shown.get(1).unwrap().text.clone();
        e.dropped = true;
        e.key(Key::Enter);
        assert!(e.accepted && !e.leaked.contains(&Key::Enter));
        assert_eq!((e.text.as_str(), drawn.selected), (second.as_str(), 1));
    }

    /// (#34244 review) The list on `wi` is armed by itself, and Enter takes its first row also when `wi` became a
    /// parameter's name since it was drawn, as a change in the Parameters window makes it. Fails when `armed` is worked
    /// out again from the new names: the Enter was taken and nothing was completed. The next box typed to `wi` is a
    /// complete name, so Enter submits it as typed.
    #[test]
    fn enter_takes_the_suggestion_drawn_before_its_word_became_a_name() {
        let mut e = Editor::new("wi");
        assert!(e.popup().is_some_and(|(rows, armed)| rows > 1 && armed), "{:?}", e.popup());
        let first = stored(&e.ctx).unwrap().shown.first().unwrap().text.clone();
        e.app.run("parameters.add", json!({"name": "wi", "expression": "3 mm"})).unwrap();
        e.key(Key::Enter);
        assert!(e.accepted && !e.leaked.contains(&Key::Enter), "{:?}", e.leaked);
        assert_eq!(e.text, first);

        let mut e = Editor::new("wi");
        e.app.run("parameters.add", json!({"name": "wi", "expression": "3 mm"})).unwrap();
        e.frames(2);
        e.key(Key::Enter);
        assert!(!e.accepted && e.leaked.contains(&Key::Enter), "drawn with the new name, the word is complete");
        assert_eq!(e.text, "wi");
    }

    #[test]
    fn namespace_completion_keeps_the_argument_after_a_function() {
        let mut e = Editor::new("sqwidth * 2");
        let mut state = egui::TextEdit::load_state(&e.ctx, e.id).unwrap();
        state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(2))));
        state.store(&e.ctx, e.id);
        e.frame(Vec::new());
        e.key(Key::ArrowDown);
        e.frame(Vec::new());
        e.key(Key::Enter);
        assert!(e.accepted);
        assert_eq!(e.text, "sqrt(width * 2");
    }

    #[test]
    fn completion_preserves_decimal_operand_after_parameter_name() {
        let mut e = Editor::new("width.5");
        let mut state = egui::TextEdit::load_state(&e.ctx, e.id).unwrap();
        state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new("width".len()))));
        state.store(&e.ctx, e.id);
        e.frame(Vec::new());
        e.key(Key::ArrowDown);
        e.frame(Vec::new());
        e.key(Key::ArrowDown);
        e.frame(Vec::new());
        e.key(Key::Enter);
        assert!(e.accepted);
        assert_eq!(e.text, "width_extra.5");

        // Stale namespace suffix such as `.width` is still replaced cleanly.
        let root = e.app.run("parameters.group.create", json!({"name": "servo", "namespace": true})).unwrap()["group"]["id"].as_u64().unwrap();
        let _ = root;
        e.app.run("parameters.add", json!({"name": "servo.width", "expression": "10 mm"})).unwrap();
        e.app.run("parameters.add", json!({"name": "servo.height", "expression": "20 mm"})).unwrap();
        params_dialog::publish(&mut e.app, &e.ctx);
        e.text = "servo.width".into();
        let mut state = egui::TextEdit::load_state(&e.ctx, e.id).unwrap();
        state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new("servo.h".len().min("servo.".len())))));
        state.store(&e.ctx, e.id);
        e.frame(Vec::new());
        e.key(Key::ArrowDown);
        e.frame(Vec::new());
        e.key(Key::Enter);
        assert!(e.accepted);
        assert_eq!(e.text, "servo.height");
    }
}
