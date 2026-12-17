use std::collections::BTreeSet;

use crate::{
    ActKind, Dimensions, Effect, Frame, Host, HostCaps, InputSource, Intent, IntentSink, ModuleId, Node, NodeId, PointerPrecision, PostError, Screen,
    TextEntry,
};

/// A headless host that posts its script on the next presentation.
#[derive(Default)]
pub struct TestHost {
    pending: Vec<Intent>,
    pub frames: Vec<Frame>,
    pub post_errors: Vec<PostError>,
    effects: Vec<(ModuleId, Effect)>,
}

impl TestHost {
    pub fn queue(&mut self, intent: Intent) {
        self.pending.push(intent);
    }

    pub fn last_frame(&self) -> Option<&Frame> {
        self.frames.last()
    }

    pub fn find(&self, id: &NodeId) -> Option<&Node> {
        let module = self.last_frame()?.modules.iter().find(|module| module.module.as_str() == id.first_segment())?;
        let mut pending = vec![&module.root];
        while let Some(node) = pending.pop() {
            if &node.id == id {
                return Some(node);
            }
            pending.extend(node.children());
        }
        None
    }

    pub fn effects(&self) -> &[(ModuleId, Effect)] {
        &self.effects
    }
}

impl Host for TestHost {
    fn caps(&self) -> HostCaps {
        use ActKind::*;
        HostCaps {
            inputs: BTreeSet::from([InputSource::Agent]),
            hover: true,
            pointer_precision: PointerPrecision::Fine,
            text_entry: TextEntry::Cheap,
            producible: BTreeSet::from([Activate, Set, Select, Pick, Move, Drop, Rename, Expand, Focus, Hover, Dismiss, Gesture, Canvas]),
            dimensions: Dimensions::Flat,
            screen: Screen::Desktop,
        }
    }

    fn present(&mut self, frame: &Frame, sink: &IntentSink) {
        self.frames.push(frame.clone());
        for intent in self.pending.drain(..) {
            if let Err(error) = sink.post(intent) {
                self.post_errors.push(error);
            }
        }
    }

    fn apply_effects(&mut self, effects: &[(ModuleId, Effect)]) {
        self.effects.extend_from_slice(effects);
    }
}
