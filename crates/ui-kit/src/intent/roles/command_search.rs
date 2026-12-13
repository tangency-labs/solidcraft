//! Classic command results keep the menu's shortcut column and matched-text highlighting.
use super::super::text::resolve;
use crate::{BackingTooltipExt as _, MenuItem};
use egui::{Response, Ui};
use solidcraft_ui_intent::{Action, ActionRef, Availability, Node, NodeKind, Row};

pub struct CommandRow<'a> {
    pub node: &'a Node,
    pub command: &'a str,
    action: &'a Action,
    row: &'a Row,
}

impl<'a> CommandRow<'a> {
    pub fn from_row(row: &'a Row) -> Option<Self> {
        let node = row.actions.first()?;
        let NodeKind::Action(action) = &node.kind else { return None };
        if *super::super::text::availability(node) == Availability::Hidden {
            return None;
        }
        let ActionRef::Command { id, .. } = &action.action else { return None };
        Some(Self { node, command: id, action, row })
    }

    pub fn enabled(&self) -> bool {
        *super::super::text::availability(self.node) == Availability::Enabled
    }

    pub fn has_ribbon_place(&self) -> bool {
        !self.row.cells.is_empty()
    }

    pub fn show(&self, ui: &mut Ui, query: &str, highlighted: bool, dim: bool) -> Response {
        let label = resolve(&self.action.label);
        let icon = self.action.icon.as_ref().map_or("", |icon| icon.0.as_str());
        let mut item = MenuItem::new(self.command, &label, icon);
        item.enabled = self.enabled();
        item.highlighted = highlighted;
        item.shortcut = self.action.shortcut.as_deref().unwrap_or_default();
        let path = match self.row.cells.as_slice() {
            [tab, panel] => Some(format!("{} › {}", resolve(tab), resolve(panel))),
            _ => None,
        };
        let response = ui
            .scope(|ui| {
                if dim {
                    ui.set_opacity(0.35);
                }
                item.search_row(ui, query, path.as_deref().unwrap_or(self.command), None)
            })
            .inner;
        solidcraft_ui_registry::publish_target(&format!("search:command:{}", self.command), response.rect);
        if let Some(why) = super::super::text::reason(super::super::text::availability(self.node)) {
            response.backing_on_disabled_hover_text(why)
        } else if let Some(help) = &self.node.hints.help {
            response.backing_on_hover_text(resolve(help))
        } else {
            response
        }
    }
}
