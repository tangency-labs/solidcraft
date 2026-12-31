//! Messages (#2763): every status message of this run, kept so it can be read and copied after
//! the status chip has faded. Help › Messages… and a click on the chip open the window; the
//! control channel reads them as `ui.messages`.

use std::collections::VecDeque;

use egui::{RichText, vec2};
use serde_json::{Value, json};

use crate::SolveApp;
use solidcraft_theme::Tokens;
use solidcraft_ui_text::format;

/// Messages kept (the oldest go first).
pub const KEEP: usize = 200;
/// The longest message kept, in characters (a longer one is cut, saying so).
const MAX_CHARS: usize = 4000;

/// One status message.
#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub text: String,
    pub error: bool,
    /// When it last came (ms since the Unix epoch).
    pub at: f64,
    /// How many times in a row it came.
    pub count: u32,
}

#[derive(Default)]
pub struct Messages {
    /// Oldest first.
    list: VecDeque<Message>,
    /// The window is open.
    pub open: bool,
}

impl Messages {
    /// Keep a message: the same one again in a row counts up instead.
    pub fn push(&mut self, text: &str, error: bool, at: f64) {
        // The log on disk keeps what the person was told (`log_file`), its numbers with the `-` that
        // programs read.
        let logged = solidcraft_display_units::unshown(text);
        if error {
            log::warn!("{logged}");
        } else {
            log::info!("{logged}");
        }
        if let Some(last) = self.list.back_mut()
            && last.text == text
            && last.error == error
        {
            last.count = last.count.saturating_add(1);
            last.at = at;
            return;
        }
        let text =
            if text.chars().count() > MAX_CHARS { format!("{}…", text.chars().take(MAX_CHARS).collect::<String>()) } else { text.to_string() };
        self.list.push_back(Message { text, error, at, count: 1 });
        while self.list.len() > KEEP {
            self.list.pop_front();
        }
    }

    /// Oldest first.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &Message> + ExactSizeIterator {
        self.list.iter()
    }

    pub fn clear(&mut self) {
        self.list.clear();
    }

    /// The messages as text, oldest first, one per line: how long ago, `error:` for errors, the
    /// text and the repeat count. It is copied, so a negative number has the hyphen that a
    /// spreadsheet or a terminal reads (#40332).
    pub fn as_text(&self, now: f64) -> String {
        self.list.iter().map(|m| format!("{}\t{}", ago(now, m.at), solidcraft_display_units::unshown(&line(m)))).collect::<Vec<_>>().join("\n")
    }
}

/// A message as one line: `error:` for errors, and `(×n)` when it came more than once.
fn line(m: &Message) -> String {
    let repeats = if m.count > 1 { format!(" (×{})", m.count) } else { String::new() };
    format!("{}{}{repeats}", if m.error { "error: " } else { "" }, m.text)
}

/// How long ago `at` was, at `now` (both ms): seconds, minutes or hours.
pub(crate) fn ago(now: f64, at: f64) -> String {
    let s = ((now - at) / 1000.0).max(0.0).floor();
    let (id, n) = if s < 60.0 {
        ("messages.ago_s", s)
    } else if s < 3600.0 {
        ("messages.ago_min", (s / 60.0).floor())
    } else {
        ("messages.ago_h", (s / 3600.0).floor())
    };
    format(id, &[("n", &format!("{n:.0}"))])
}

/// `ui.messages`: `clear?: true` empties the list, `open?: bool` shows or hides the window; the
/// reply lists them, oldest first (`text`, `error`, `at` in ms since the epoch, `count`).
pub fn control(app: &mut SolveApp, p: &Value) -> Value {
    if p.get("clear").and_then(Value::as_bool) == Some(true) {
        app.messages.clear();
    }
    if let Some(open) = p.get("open").and_then(Value::as_bool) {
        app.messages.open = open;
    }
    let list: Vec<Value> = app
        .messages
        .iter()
        .map(|m| json!({"text": solidcraft_display_units::unshown(&m.text), "error": m.error, "at": m.at, "count": m.count}))
        .collect();
    json!({ "messages": list, "open": app.messages.open })
}

/// The Messages window.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    if !app.messages.open {
        return;
    }
    let t = Tokens::get();
    let now = crate::now_ms();
    let (closed, _) = crate::ui_kit::Window::new(egui::Id::unique("sc_messages"), "list", tr!("messages.title")).fields().actions("", "", None).show(
        ctx,
        true,
        |ui| {
            ui.horizontal(|ui| {
                let copy = crate::ui_kit::button(ui, tr!("messages.copy_all"), crate::ui_kit::Button::Enabled(app.messages.iter().len() > 0));
                crate::scenario::publish_handle("messages:copy", copy.rect.center());
                if copy.clicked() {
                    ctx.copy_text(app.messages.as_text(now));
                }
                let clear = crate::ui_kit::button(ui, tr!("messages.clear"), crate::ui_kit::Button::Enabled(app.messages.iter().len() > 0));
                crate::scenario::publish_handle("messages:clear", clear.rect.center());
                if clear.clicked() {
                    app.messages.clear();
                }
            });
            ui.separator();
            if app.messages.iter().len() == 0 {
                ui.label(RichText::new(tr!("messages.none")).color(t.text_dim));
                return;
            }
            egui::ScrollArea::vertical().max_height(solidcraft_theme::Tokens::get().form_card_width).auto_shrink([false, true]).show(ui, |ui| {
                for m in app.messages.iter().rev() {
                    ui.horizontal_top(|ui| {
                        ui.add_sized(vec2(70.0, 14.0), egui::Label::new(RichText::new(ago(now, m.at)).small().color(t.text_dim)));
                        let text = RichText::new(line(m)).color(if m.error { t.error } else { t.text });
                        ui.add(egui::Label::new(text).wrap().selectable(true));
                    });
                }
            });
        },
    );
    if closed {
        app.messages.open = false;
    }
    // The ages tick on while it is open.
    ctx.request_repaint_after(std::time::Duration::from_secs(1));
}

#[cfg(test)]
mod tests {
    use super::{KEEP, Messages};

    /// The window shows a real minus sign on a message's number. What is copied from the window, the
    /// replies of the control channel and the command log have the engine's `-` (#40332).
    #[test]
    fn a_message_shows_a_minus_sign_and_copies_and_reports_a_hyphen() {
        let mut h = crate::scenario::Harness::new();
        let (engine, window) = ("the offset -5 mm is too small for \"Rib -5\"", "the offset −5 mm is too small for \"Rib -5\"");
        crate::file_load_ui_tests::logged();
        h.app.set_status(engine, true);
        h.frames(1);
        let on_disk = crate::file_load_ui_tests::logged();
        assert!(on_disk.iter().any(|line| line == engine), "the log on disk: {on_disk:?}");
        for (open, place) in [(false, "the status line"), (true, "the message list")] {
            h.app.messages.open = open;
            h.frames(3);
            let painted = crate::test_support::painted_texts(&mut h);
            assert!(painted.iter().any(|text| text.contains(window)), "{place}: {painted:?}");
            assert!(!painted.iter().any(|text| text.contains(engine)), "{place}: {painted:?}");
        }
        assert_eq!(h.call("ui.inspect", serde_json::json!({}))["result"]["status"]["text"], engine);
        assert_eq!(h.call("ui.messages", serde_json::json!({}))["result"]["messages"][0]["text"], engine);
        // A refused command, in the log and in the window.
        assert!(h.app.run("solid.fillet", serde_json::json!({"radius": -5})).is_err());
        h.frames(1);
        let logged = h.app.session.log.last().cloned().unwrap_or_default();
        let shown = h.app.status.as_ref().map(|status| status.0.clone()).unwrap_or_default();
        assert!(!logged.contains('−'), "{logged}");
        assert_eq!(logged, solidcraft_display_units::unshown(&shown));
        // The check that every scenario runs finds a text that is painted as the engine wrote it.
        assert!(h.hyphens.is_empty(), "{:?}", h.hyphens);
        h.app.set_localized_status(engine.into(), true);
        h.frames(3);
        assert!(h.hyphens.iter().any(|text| text.contains(engine)), "{:?}", h.hyphens);
        assert!(h.app.messages.as_text(0.0).ends_with(&format!("error: {engine}")), "{}", h.app.messages.as_text(0.0));
    }

    #[test]
    fn repeats_count_up_and_the_oldest_go_past_the_limit() {
        crate::i18n::install();
        let mut m = Messages::default();
        m.push("Box done", false, 1000.0);
        m.push("Box done", false, 2000.0);
        m.push("`face` is required", true, 3000.0);
        let got: Vec<(&str, bool, u32)> = m.iter().map(|x| (x.text.as_str(), x.error, x.count)).collect();
        assert_eq!(got, [("Box done", false, 2), ("`face` is required", true, 1)]);
        assert_eq!(m.as_text(63_000.0), "1 min ago\tBox done (×2)\n1 min ago\terror: `face` is required");
        for i in 0..KEEP + 5 {
            m.push(&format!("message {i}"), false, 0.0);
        }
        assert_eq!(m.iter().len(), KEEP);
        assert_eq!(m.iter().next().map(|x| x.text.as_str()), Some("message 5"), "the oldest went first");
    }

    #[test]
    fn a_very_long_message_is_cut() {
        let mut m = Messages::default();
        m.push(&"x".repeat(10_000), true, 0.0);
        assert_eq!(m.iter().next().map(|x| x.text.chars().count()), Some(4001));
    }

    /// Status messages land in the list, a click on the chip and Help › Messages… open the window,
    /// and `ui.messages` reads, opens and clears it.
    #[test]
    fn status_messages_are_kept_and_the_window_opens() {
        use serde_json::json;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.set_status("STEP export needs a solid body", true);
        h.app.set_status("Box done", false);
        h.frames(2);
        let chip = crate::scenario::handle_at("status:chip").expect("the chip is drawn");
        h.call("ui.click", json!({"x": chip.x, "y": chip.y}));
        h.frames(2);
        assert!(h.app.messages.open, "a click on the chip opens the messages");
        assert!(crate::scenario::handle_at("messages:copy").is_some());
        let out = h.call("ui.messages", json!({}));
        let texts: Vec<&str> = out["result"]["messages"].as_array().into_iter().flatten().filter_map(|m| m["text"].as_str()).collect();
        assert_eq!(texts, ["STEP export needs a solid body", "Box done"], "{out}");
        assert_eq!(out["result"]["messages"][0]["error"], true);
        let out = h.call("ui.messages", json!({"clear": true, "open": false}));
        assert_eq!((out["result"]["messages"].as_array().map(Vec::len), out["result"]["open"].as_bool()), (Some(0), Some(false)));
        crate::help::run(&mut h.app, &h.ctx.clone(), "messages");
        assert!(h.app.messages.open, "Help › Messages… opens it too");
    }
}
