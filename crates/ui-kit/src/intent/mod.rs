mod actions;
mod collections;
#[cfg(test)]
mod intent_tests;
pub mod manipulations;
mod menus;
pub mod present;
mod roles;
mod state;
mod text;
mod values;

pub use present::present;
pub use state::PresentationState;

use egui::{Id, Response};
use intent::{Act, InstanceEpoch, Intent, IntentSink, NodeId, Phase};
use solidcraft_ui_intent as intent;

fn widget_id(instance: &InstanceEpoch, node: &NodeId) -> Id {
    Id::unique(("ui-intent", instance.instance, node))
}

struct Presenter<'a> {
    instance: &'a InstanceEpoch,
    sink: &'a IntentSink,
    state: &'a mut state::ModuleState,
    focus_request: &'a mut Option<(InstanceEpoch, NodeId)>,
    focus_order: Vec<Id>,
    reveals: Vec<(NodeId, NodeId)>,
}

impl Presenter<'_> {
    fn wants_focus(&self, node: &NodeId) -> bool {
        self.focus_request.as_ref().is_some_and(|(instance, target)| instance == self.instance && target == node)
    }

    fn post(&self, node: &NodeId, act: Act, phase: Phase) {
        let act = match (act, self.state.attempts.get(node)) {
            (Act::Set(value), Some(&revision)) => Act::SetAt { revision, value },
            (other, _) => other,
        };
        if let Err(error) = self.sink.post(Intent { node: node.clone(), instance: self.instance.clone(), act, phase }) {
            log::debug!("Desktop intent for {node}: {error}");
        }
    }

    fn control(&mut self, node: &NodeId, response: &Response) {
        solidcraft_ui_registry::publish_target(&format!("intent:{node}"), response.rect);
        self.track_focus(node, response);
    }

    fn track_focus(&mut self, node: &NodeId, response: &Response) {
        if response.enabled() {
            self.focus_order.push(response.id);
            if self.wants_focus(node) {
                response.request_focus();
                *self.focus_request = None;
            }
            if response.gained_focus() {
                self.post(node, Act::Focus, Phase::Commit);
            }
            if response.has_focus() || !self.state.widgets.contains_key(node) {
                self.state.widgets.insert(node.clone(), response.id);
            }
        }
    }
}
