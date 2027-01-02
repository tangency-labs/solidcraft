//! Messages (#2763): every status message of this run, kept so it can be read and copied after
//! the status chip has faded. Help › Messages… and a click on the chip open the window (a click on
//! a running tool's own hint goes to the tool instead); the control channel reads them as
//! `ui.messages`.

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
        // The log on disk keeps what the person was told (`log_file`).
        if error {
            log::warn!("{text}");
        } else {
            log::info!("{text}");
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
    /// text and the repeat count.
    pub fn as_text(&self, now: f64) -> String {
        self.list.iter().map(|m| format!("{}\t{}", ago(now, m.at), line(m))).collect::<Vec<_>>().join("\n")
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
    let list: Vec<Value> = app.messages.iter().map(|m| json!({"text": m.text, "error": m.error, "at": m.at, "count": m.count})).collect();
    json!({ "messages": list, "open": app.messages.open })
}

/// The Messages window.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    if !app.messages.open {
        return;
    }
    let t = Tokens::get();
    let now = crate::now_ms();
    let window = crate::ui_kit::Window::new(egui::Id::unique("sc_messages"), "list", tr!("messages.title")).fields().actions("", "", None);
    let (window, height) = if app.docs.step_instructions.is_empty() {
        (window, t.form_card_width)
    } else {
        (window.cards(2.0), (2.0 * t.form_card_width).min(ctx.content_rect().height() * 0.65))
    };
    let (closed, _) = window.show(ctx, true, |ui| {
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
        if app.messages.iter().len() == 0 && app.docs.step_instructions.is_empty() {
            ui.label(RichText::new(tr!("messages.none")).color(t.text_dim));
            return;
        }
        egui::ScrollArea::vertical().max_height(height).auto_shrink([false, true]).show(ui, |ui| {
            crate::step_instructions::show(ui, app.session.uid, &mut app.docs.step_instructions);
            for m in app.messages.iter().rev() {
                ui.horizontal_top(|ui| {
                    ui.add_sized(vec2(70.0, 14.0), egui::Label::new(RichText::new(ago(now, m.at)).small().color(t.text_dim)));
                    let text = RichText::new(line(m)).color(if m.error { t.error } else { t.text });
                    ui.add(egui::Label::new(text).wrap().selectable(true));
                });
            }
        });
    });
    if closed {
        app.messages.open = false;
    }
    // The ages tick on while it is open.
    ctx.request_repaint_after(std::time::Duration::from_secs(1));
}

#[cfg(test)]
mod tests {
    use super::{KEEP, Messages};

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

    #[test]
    fn step_links_use_the_part_and_entity_number_even_after_clearing_messages() {
        use serde_json::json;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let record =
            |part: &str, id: u64, name: &str| json!({"source_file":part,"id":id,"kind":"TASK_STEP","text":{"name":name},"references":{},"issues":[]});
        let reply = json!({"path":"/upload/set.stpx","step_tasks":[
            record("a.stp", 1, "Drill"),
            record("a.stp", 2, "Drill"),
            {"source_file":"a.stp","id":3,"kind":"APPLIED_ACTION_METHOD_ASSIGNMENT","text":{},
                "references":{"assigned_action_method":[1],"items":[5,6]},"issues":[]},
            {"source_file":"a.stp","id":4,"kind":"PROPERTY_DEFINITION","text":{"name":"H1"},"references":{},"issues":[]},
            {"source_file":"a.stp","id":5,"kind":"PROPERTY_DEFINITION","text":{"name":"H2"},"references":{},"issues":[]},
            record("b.stp", 5, "Wrong part"),
            record("b.stp", 6, "Not in a")
        ]});
        h.app.finish_command("doc.open", &Ok(reply));
        assert!(!h.app.messages.open);
        h.call("ui.messages", json!({"clear":true,"open":true}));
        h.frames(3);
        h.step(&json!({"click":{"handle":"dialog:section:STEP work instructions 1 · a.stp"}})).unwrap();
        h.frames(3);
        assert!(h.widget("set.stpx · a.stp").is_some());
        assert!(h.widget("#1 · Drill · TASK_STEP").is_some());
        h.step(&json!({"widget":"assigned_action_method · #3 · APPLIED_ACTION_METHOD_ASSIGNMENT"})).unwrap();
        h.frames(2);
        assert!(h.widget("items · #5 · H2 · PROPERTY_DEFINITION").is_some());
        assert!(h.widget("items · #4 · H1 · PROPERTY_DEFINITION").is_none());
        assert!(h.widget("items · Cannot resolve #6 in this file").is_some());
        h.step(&json!({"widget":"#2"})).unwrap();
        h.frames(2);
        assert!(h.widget("#2 · Drill · TASK_STEP").is_some());
        assert!(h.widget("assigned_action_method · #3 · APPLIED_ACTION_METHOD_ASSIGNMENT").is_none());
    }

    #[test]
    fn step_relationships_keep_the_return_edge_and_the_condition_as_data() {
        use serde_json::json;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let reply = json!({"path":"part.step","step_tasks":[
            {"id":1,"kind":"TASK_STEP","text":{"name":"Check"},"references":{},"issues":[]},
            {"id":2,"kind":"LOOPING_ELEMENT","text":{"name":"Rework"},"references":{},"issues":[]},
            {"id":3,"kind":"SERIAL_ACTION_METHOD","text":{},"references":{"relating_method":[1],"related_method":[2]},"issues":[]},
            {"id":4,"kind":"SERIAL_ACTION_METHOD","text":{},"references":{"relating_method":[2],"related_method":[1]},"cycle":"loop_return","issues":[]},
            {"id":5,"kind":"RELATIONSHIP_CONDITION","text":{"condition_description":"solid.box"},"references":{"applicable_relationships":[4]},"issues":[]}
        ]});
        h.app.finish_command("file.insert_step", &Ok(reply));
        let before = h.app.session.revision;
        h.app.messages.open = true;
        h.frames(3);
        h.step(&json!({"click":{"handle":"dialog:section:STEP work instructions 1 · part.step"}})).unwrap();
        h.frames(3);
        h.step(&json!({"widget":"related_method · #4 · SERIAL_ACTION_METHOD"})).unwrap();
        h.frames(2);
        assert!(h.widget("Loop return").is_some());
        assert!(h.widget("#2 Rework → #1 Check").is_some());
        assert!(h.widget("relating_method · #2 · Rework · LOOPING_ELEMENT").is_some());
        assert!(h.widget("related_method · #1 · Check · TASK_STEP").is_some());
        h.step(&json!({"widget":"applicable_relationships · #5 · RELATIONSHIP_CONDITION"})).unwrap();
        h.frames(2);
        assert!(h.widget("condition_description · solid.box").is_some());
        assert_eq!(h.app.session.revision, before);
    }
}
