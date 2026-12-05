use super::intent::{Effect, ModuleId, NodeId};
use std::collections::{HashMap, HashSet};

/// Owned by one desktop host. Replacing a module instance also replaces its editing session.
#[derive(Default)]
pub struct PresentationState {
    pub(super) modules: HashMap<ModuleId, ModuleState>,
    pub(super) focus_request: Option<NodeId>,
}

#[derive(Default)]
pub(super) struct ModuleState {
    epoch: u64,
    pub edits: HashMap<NodeId, Edit>,
    pub widgets: HashMap<NodeId, egui::Id>,
    pub measured: HashMap<NodeId, egui::Rect>,
    pub open_menus: HashSet<NodeId>,
    pub folds: HashMap<NodeId, bool>,
    pub pages: HashMap<NodeId, NodeId>,
    pub scroll: HashMap<NodeId, f32>,
    pub drags: HashMap<NodeId, super::intent::ValueData>,
    pub attention: HashMap<NodeId, f64>,
}

#[derive(Default)]
pub(super) struct Edit {
    pub revision: u64,
    pub buffer: String,
    pub original: Option<super::intent::ValueData>,
    // egui keeps both the caret range and the active IME region in this object.
    pub editor: egui::text_edit::TextEditState,
    pub focused: bool,
}

impl PresentationState {
    pub(super) fn module(&mut self, id: &ModuleId, epoch: u64) -> (&mut ModuleState, &mut Option<NodeId>) {
        let state = self.modules.entry(id.clone()).or_default();
        if state.epoch != epoch {
            *state = ModuleState { epoch, ..Default::default() };
        }
        (state, &mut self.focus_request)
    }

    pub fn apply_effects(&mut self, ctx: &egui::Context, effects: &[(ModuleId, Effect)]) {
        for (_, effect) in effects {
            if let Effect::FocusRequest { node, .. } = effect {
                self.focus_request = Some(node.clone());
                ctx.request_repaint();
            }
        }
    }
}
