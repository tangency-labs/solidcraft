use super::intent::{Effect, InstanceEpoch, ModuleId, NodeId};
use std::collections::{HashMap, HashSet};

/// Owned by one desktop host. Replacing a module instance also replaces its editing session.
#[derive(Default)]
pub struct PresentationState {
    pub(super) modules: HashMap<ModuleId, ModuleState>,
    pub(super) focus_request: Option<(InstanceEpoch, NodeId)>,
}

#[derive(Default)]
pub(super) struct ModuleState {
    epoch: u64,
    pub edits: HashMap<NodeId, Edit>,
    pub attempts: HashMap<NodeId, u64>,
    pub widgets: HashMap<NodeId, egui::Id>,
    pub measured: HashMap<NodeId, egui::Rect>,
    pub open_menus: HashSet<NodeId>,
    pub folds: HashMap<NodeId, bool>,
    pub pages: HashMap<NodeId, NodeId>,
    pub visible_rows: HashMap<NodeId, std::ops::Range<u32>>,
    pub scroll: HashMap<NodeId, f32>,
    pub drags: HashMap<NodeId, Drag>,
    pub attention: HashMap<NodeId, f64>,
}

pub(super) struct Drag {
    pub value: super::intent::ValueData,
    pub sent_live: bool,
}

#[derive(Default)]
pub(super) struct Edit {
    pub revision: u64,
    pub buffer: String,
    pub original: Option<super::intent::ValueData>,
    /// Live previews may advance the draft revision without ending the attempt.
    pub live_attempt: bool,
    // egui keeps both the caret range and the active IME region in this object.
    pub editor: egui::text_edit::TextEditState,
    pub focused: bool,
    pub completion: Option<(super::intent::ValueData, super::intent::Phase)>,
}

impl PresentationState {
    /// Row indices intersecting the collection viewport in the last presentation.
    pub fn visible_rows(&self, module: &ModuleId, collection: &NodeId) -> Option<std::ops::Range<u32>> {
        self.modules.get(module)?.visible_rows.get(collection).cloned()
    }

    pub(super) fn module(&mut self, id: &ModuleId, epoch: u64) -> (&mut ModuleState, &mut Option<(InstanceEpoch, NodeId)>) {
        let state = self.modules.entry(id.clone()).or_default();
        if state.epoch != epoch {
            if self.focus_request.as_ref().is_some_and(|(instance, _)| instance.module == id.as_str() && instance.instance != epoch) {
                self.focus_request = None;
            }
            *state = ModuleState { epoch, ..Default::default() };
        }
        (state, &mut self.focus_request)
    }

    /// Tag each effect with the instance that produced it, even if a newer snapshot is already visible.
    pub fn apply_effects(&mut self, ctx: &egui::Context, effects: &[(InstanceEpoch, Effect)]) {
        for (instance, effect) in effects {
            if let Effect::FocusRequest { node, .. } = effect {
                self.focus_request = Some((instance.clone(), node.clone()));
                ctx.request_repaint();
            }
        }
    }
}
