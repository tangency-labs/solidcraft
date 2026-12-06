use crate::SolveApp;
use crate::ui_intent::{
    ActKind, Dimensions, Effect, Frame, Host, HostCaps, InputSource, InstanceEpoch, IntentSink, ModuleId, PointerPrecision, Role, Screen, TextEntry,
};
use crate::ui_kit::{PresentationState, present::status_line};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct DesktopState {
    presentation: PresentationState,
    unplaced: BTreeSet<Role>,
    /// The instance each module last described, which a focus request belongs to.
    instances: BTreeMap<ModuleId, InstanceEpoch>,
}

struct DesktopHost<'a> {
    ui: &'a mut egui::Ui,
    state: DesktopState,
    presented: bool,
    status_rect: Option<egui::Rect>,
}

impl Host for DesktopHost<'_> {
    fn caps(&self) -> HostCaps {
        use ActKind::*;
        HostCaps {
            inputs: BTreeSet::from([InputSource::Mouse, InputSource::Keyboard]),
            hover: true,
            pointer_precision: PointerPrecision::Fine,
            text_entry: TextEntry::Cheap,
            producible: BTreeSet::from([Activate, Set, Select, Pick, Move, Drop, Rename, Expand, Focus, Hover, Dismiss, Gesture, Canvas]),
            dimensions: Dimensions::Flat,
            screen: Screen::Desktop,
        }
    }

    fn present(&mut self, frame: &Frame, sink: &IntentSink) {
        for module in &frame.modules {
            self.state.instances.insert(module.module.clone(), module.instance.clone());
        }
        // A settle snapshot follows dispatched input. Paint it on the next pass so
        // the edge only consumes space once and a click only posts one activation.
        if self.presented {
            self.ui.ctx().request_repaint();
            return;
        }
        self.presented = true;
        for module in &frame.modules {
            // Classic placement until the layout catalogue supplies bands (D4, PR-28).
            match module.role {
                Role::StatusLine => self.status_rect = Some(status_line::show(self.ui, module, sink, &status_spoken)),
                role if self.state.unplaced.insert(role) => log::warn!("UI role {role:?}: no placement yet"),
                _ => {}
            }
        }
    }

    fn apply_effects(&mut self, effects: &[(ModuleId, Effect)]) {
        let effects: Vec<_> =
            effects.iter().filter_map(|(module, effect)| Some((self.state.instances.get(module)?.clone(), effect.clone()))).collect();
        self.state.presentation.apply_effects(self.ui.ctx(), &effects);
    }
}

impl SolveApp {
    pub(crate) fn present_modules(&mut self, ui: &mut egui::Ui) {
        let mut rt = std::mem::take(&mut self.ui_runtime);
        if crate::status_bar::shown(self) {
            if !rt.visible.contains("status")
                && let Ok(id) = ModuleId::new("status")
            {
                rt.visible.insert(id);
            }
        } else {
            rt.visible.remove("status");
        }
        let mut host = DesktopHost { ui, state: std::mem::take(&mut self.module_presentation), presented: false, status_rect: None };
        let report = rt.frame(self, &mut host);
        self.ui_runtime = rt;
        self.shell.status_bar = host.status_rect;
        self.module_presentation = host.state;
        for intent in report.stale {
            log::warn!("Stale UI intent for {} ({:?})", intent.node, intent.instance);
        }
        for intent in report.unroutable {
            log::warn!("Unroutable UI intent for {}", intent.node);
        }
        for (module, errors) in report.invalid {
            log::warn!("Invalid UI module {module}: {errors:?}");
        }
        if let Some(ms) = report.repaint_after_ms {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(ms));
        }
    }
}

/// The status line's accessible names, as the status bar has always spoken them.
fn status_spoken(node: &str, shown: &str) -> Option<String> {
    match node {
        "status/units" => Some(solidcraft_ui_text::format("browser.units", &[("units", shown)])),
        "status/navigation" => Some(solidcraft_ui_text::format("status.navigation", &[("mapping", shown)])),
        _ => None,
    }
}
