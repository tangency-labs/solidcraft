use super::{Group, Page};
use solidcraft_ui_intent::{Act, Described, HostInstance, Intent, IntentQueue, Node, NodeId, NodeKind, Phase, Row, SelectMode};
use solidcraft_ui_kit::{self as kit, PresentationState};
use std::collections::VecDeque;

pub const PAGE: Page = Page {
    id: "described-ui",
    title: "gallery.described.title",
    group: Group::Layout,
    items: &["present", "PresentationState"],
    what: "gallery.described.description",
    usage: "ui_kit::present(ui, &described, &mut presentation_state, &sink);",
    dos: &["gallery.described.do"],
    donts: &["gallery.described.dont"],
    demo: |ui, demo| demo.described.show(ui),
};

pub(crate) struct Example {
    snapshot: Result<Described, serde_json::Error>,
    state: PresentationState,
    queue: IntentQueue,
    log: VecDeque<String>,
    collapsed_children: Vec<Row>,
}

impl Default for Example {
    fn default() -> Self {
        Self {
            snapshot: serde_json::from_str(include_str!("described.json")),
            state: Default::default(),
            queue: Default::default(),
            log: Default::default(),
            collapsed_children: Vec::new(),
        }
    }
}

impl Example {
    fn show(&mut self, ui: &mut egui::Ui) {
        let snapshot = match &mut self.snapshot {
            Ok(snapshot) => snapshot,
            Err(error) => {
                kit::status_line(ui, &error.to_string(), kit::StatusTone::Error);
                return;
            }
        };
        kit::present(ui, snapshot, &mut self.state, &self.queue.sink(HostInstance::default()));
        for stamped in self.queue.drain() {
            if stamped.intent.phase == Phase::Commit {
                apply(&mut snapshot.root, &stamped.intent, &mut self.collapsed_children);
            }
            if let Ok(json) = serde_json::to_string(&stamped.intent) {
                if self.log.len() == 20 {
                    self.log.pop_back();
                }
                self.log.push_front(json);
            }
            ui.ctx().request_repaint();
        }
        kit::section_heading(ui, solidcraft_ui_text::tr_by_id("gallery.described.log"));
        let lines = self.log.iter().map(String::as_str).collect::<Vec<_>>().join("\n");
        kit::text_lines(ui, "described-intents", &lines);
    }
}

// This example owns the data. The presenter sees only the snapshot at the start of the frame.
fn apply(child: &mut Node, intent: &Intent, collapsed_children: &mut Vec<Row>) {
    match (&mut child.kind, &intent.act) {
        (NodeKind::Group { children, .. }, _) => {
            for n in children {
                apply(n, intent, collapsed_children);
            }
        }
        (NodeKind::Attention { .. }, Act::Activate) if intent.node.as_str() == "demo/replay" => {
            // Each new request gets its own pulse lifetime.
            let next = if child.id.as_str() == "demo/attention" { "demo/attention:replay" } else { "demo/attention" };
            if let Ok(id) = NodeId::new(next) {
                child.id = id;
            }
        }
        (NodeKind::Value(v), Act::Set(data)) if child.id == intent.node => {
            v.value = data.clone();
            v.revision = v.revision.saturating_add(1);
        }
        (NodeKind::Collection(c), Act::Select { ids, mode }) if c.window.rows.iter().any(|r| r.id == intent.node) => {
            for row in &mut c.window.rows {
                match mode {
                    SelectMode::Replace => row.selected = ids.contains(&row.id),
                    SelectMode::Toggle if ids.contains(&row.id) => row.selected = !row.selected,
                    SelectMode::Range if ids.contains(&row.id) => row.selected = true,
                    _ => {}
                }
            }
        }
        (NodeKind::Collection(c), Act::Expand(open)) => {
            // The sample tree has a single body and its sketch.
            if let Some(body) = c.window.rows.first_mut().filter(|row| row.id == intent.node && row.expanded != Some(*open)) {
                body.expanded = Some(*open);
                if *open {
                    c.window.rows.append(collapsed_children);
                } else {
                    *collapsed_children = c.window.rows.split_off(1);
                }
                c.total_rows = c.window.rows.len() as u32;
            }
        }
        _ => {}
    }
}
