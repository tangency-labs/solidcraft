use super::intent::*;
use super::text::{availability, label, reason, resolve};
use super::{Presenter, widget_id};
use crate::{GridPin, Item, Menu, MenuAnchor};
use egui::Ui;

struct Entries<'a> {
    instance: &'a InstanceEpoch,
    nodes: std::collections::HashMap<String, &'a Node>,
}

/// The single bridge to the kit's menu vocabulary. Embedded values use the same editor as a form.
impl<'a> Entries<'a> {
    fn item(&mut self, node: &'a Node) -> Option<Item> {
        if *availability(node) == Availability::Hidden {
            return None;
        }
        let id = node.id.as_str();
        let title = label(node);
        let mut item = match &node.kind {
            NodeKind::Action(a) => {
                let mut item = Item::action(id, &title, a.icon.as_ref().map_or("", |i| &i.0));
                item.checked = a.checked;
                item.selected = a.pressed;
                item.shortcut = a.shortcut.clone().unwrap_or_default();
                item.tip = a.help.as_ref().map(resolve);
                item
            }
            NodeKind::Menu { children, icon, .. } => {
                Item::submenu(id, &title, icon.as_ref().map_or("", |i| &i.0), children.iter().filter_map(|n| self.item(n)).collect())
            }
            NodeKind::Group { children, .. } | NodeKind::ActionSet { children, .. } => {
                Item::submenu(id, &title, "", children.iter().filter_map(|n| self.item(n)).collect())
            }
            NodeKind::Separator => return Some(Item::sep()),
            NodeKind::Text { .. } | NodeKind::Deferred { .. } => return Some(Item::heading(&title)),
            NodeKind::Value(v) => {
                let mut item = Item::action(id, &title, "");
                item.keep_open = true;
                if let ValueData::Bool(on) = v.value {
                    item.checked = Some(on);
                }
                item
            }
            _ => Item::action(id, &title, ""),
        };
        item.widget_id = Some(widget_id(self.instance, &node.id));
        self.nodes.insert(id.to_owned(), node);
        Some(item.off_because(reason(availability(node))).alias(&format!("intent:{id}")))
    }
}

impl Presenter<'_> {
    pub(super) fn menu<'a>(
        &mut self,
        ui: &mut Ui,
        owner: &Node,
        children: impl Iterator<Item = &'a Node>,
        title: &str,
        icon: Option<&IconRef>,
        grid: bool,
    ) {
        let title = if title.is_empty() { solidcraft_ui_text::tr_by_id("ui.app_bar_more") } else { title };
        let trigger = crate::icon_label_button(ui, title, icon.map_or("chevron", |i| &i.0), ui.is_enabled(), false);
        self.control(&owner.id, &trigger);
        if !trigger.enabled() {
            self.state.open_menus.remove(&owner.id);
            return;
        }
        let popup = widget_id(self.instance, &owner.id).with("menu");
        let opening = trigger.clicked() && !self.state.open_menus.contains(&owner.id);
        if opening {
            self.state.open_menus.insert(owner.id.clone());
        } else if trigger.clicked() {
            self.state.open_menus.remove(&owner.id);
        }
        if !self.state.open_menus.contains(&owner.id) {
            return;
        }
        let mut entries = Entries { instance: self.instance, nodes: Default::default() };
        let items: Vec<_> = children.filter_map(|node| entries.item(node)).collect();
        let anchor = MenuAnchor::Rect(trigger.rect);
        // Only command entries fit the icon grid. Values and readouts need their labeled controls.
        let needs_controls = entries
            .nodes
            .values()
            .any(|node| !matches!(node.kind, NodeKind::Action(_) | NodeKind::Menu { .. } | NodeKind::Group { .. } | NodeKind::ActionSet { .. }));
        let deep_submenu = items.iter().flat_map(|item| &item.children).any(|child| !child.children.is_empty());
        let output = if grid && !needs_controls && !deep_submenu {
            Menu::grid_popup(ui.ctx(), popup, anchor, &items, opening, &GridPin { pin: "", unpin: "", handle: "" })
        } else {
            // Embedded form rows need room for both their label and their value column.
            let minimum_width = if needs_controls { solidcraft_theme::Tokens::get().form_card_width } else { 0.0 };
            Menu::popup_controls(ui.ctx(), popup, anchor, &items, opening, minimum_width, &mut |ui, item| {
                let node = *entries.nodes.get(&item.id)?;
                if matches!(node.kind, NodeKind::Action(_) | NodeKind::Menu { .. } | NodeKind::Group { .. } | NodeKind::ActionSet { .. }) {
                    return None;
                }
                let scope = ui.scope(|ui| self.node(ui, node));
                Some(self.state.widgets.get(&node.id).and_then(|id| ui.ctx().read_response(*id)).unwrap_or(scope.response))
            })
        };
        for (item, r) in &output.rows {
            if let Some(node) = entries.nodes.get(&item.id) {
                if *availability(node) == Availability::Enabled {
                    self.control(&node.id, r);
                } else {
                    solidcraft_ui_registry::publish_rect(&format!("intent:{}", node.id), r.rect);
                }
            }
        }
        if let Some(node) = output.picked.and_then(|item| entries.nodes.get(&item.id).copied()) {
            match &node.kind {
                NodeKind::Action(_) => self.post(&node.id, Act::Activate, Phase::Commit),
                NodeKind::Value(ValueNode { value: ValueData::Bool(on), .. }) => self.post(&node.id, Act::Set(ValueData::Bool(!on)), Phase::Commit),
                _ => {}
            }
        }
        if output.close {
            self.state.open_menus.remove(&owner.id);
        }
    }
}
