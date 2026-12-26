use super::{Group, Page};
use solidcraft_ui_intent::{Act, Described, HostInstance, Intent, IntentQueue, Node, NodeId, NodeKind, Phase, Row, SelectMode};
use solidcraft_ui_kit::{self as kit, PresentationState};
use std::collections::{BTreeMap, VecDeque};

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
    collapsed_children: BTreeMap<NodeId, Vec<Row>>,
    preview: Option<Node>,
}

impl Default for Example {
    fn default() -> Self {
        let mut snapshot = serde_json::from_str::<Described>(include_str!("described.json"));
        let preview = snapshot.as_mut().ok().and_then(|d| {
            let NodeKind::Group { children, .. } = &mut d.root.kind else { return None };
            let index = children.iter().position(|node| node.id.as_str() == "demo/modal")?;
            Some(children.remove(index))
        });
        Self { snapshot, preview, state: Default::default(), queue: Default::default(), log: Default::default(), collapsed_children: BTreeMap::new() }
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
                if let NodeKind::Group { children, .. } = &mut snapshot.root.kind {
                    match (&stamped.intent.act, stamped.intent.node.as_str()) {
                        (Act::Activate, "demo/open-preview") => children.extend(self.preview.take()),
                        (Act::Dismiss, "demo/modal") => {
                            if let Some(index) = children.iter().position(|node| node.id == stamped.intent.node) {
                                self.preview = Some(children.remove(index));
                            }
                        }
                        _ => {}
                    }
                }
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
pub(crate) fn apply(child: &mut Node, intent: &Intent, collapsed_children: &mut BTreeMap<NodeId, Vec<Row>>) {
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
            if *mode == SelectMode::Replace
                && let Some(rows) = collapsed_children.get_mut(&child.id)
            {
                for row in rows {
                    row.selected = ids.contains(&row.id);
                }
            }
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
                    if let Some(mut rows) = collapsed_children.remove(&child.id) {
                        c.window.rows.append(&mut rows);
                    }
                } else {
                    collapsed_children.insert(child.id.clone(), c.window.rows.split_off(1));
                }
                c.total_rows = c.window.rows.len() as u32;
            }
        }
        _ => {}
    }
}
