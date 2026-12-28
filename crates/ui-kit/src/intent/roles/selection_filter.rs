//! Classic placements of the selection filter inside the ribbon and navigation menus.
use crate::Item;
use crate::menu::MenuActivation;
use solidcraft_ui_intent::{Action, Availability, Described, Node, NodeKind, TextRole};

use super::super::text::{label, reason, resolve};

#[derive(Clone, Copy)]
pub enum Placement {
    Ribbon,
    Navigation,
}

fn entries(root: &Node) -> impl Iterator<Item = (&str, &Node)> {
    let children = match &root.kind {
        NodeKind::Group { children, .. } => children.as_slice(),
        _ => &[],
    };
    children.iter().filter_map(|node| match &node.kind {
        _ if *super::super::text::availability(node) == Availability::Hidden => None,
        _ => Some((node.id.as_str().rsplit('/').next()?, node)),
    })
}

fn row(module: &Described, node: &Node, action: &Action, id: &str) -> Item {
    let mut item = Item::action(id, &resolve(&action.label), action.icon.as_ref().map_or("", |icon| &icon.0))
        .off_because(reason(super::super::text::availability(node)))
        .alias(&format!("intent:{}", node.id));
    if item.tip.is_none() {
        item.tip = node.hints.help.as_ref().map(resolve);
    }
    item.checked = action.checked;
    item.activation = Some(std::sync::Arc::new(MenuActivation { node: node.id.clone(), instance: module.instance.clone() }));
    item
}

/// The ribbon uses longer sketch labels because it has no Sketch section heading.
fn ribbon(module: &Described) -> Vec<Item> {
    let mut rows = vec![Item::heading(&label(&module.root))];
    for (key, node) in entries(&module.root) {
        let NodeKind::Action(action) = &node.kind else { continue };
        let mut item = if let Some(mode) = key.strip_prefix("toggle:") {
            row(module, node, action, &format!("selection_mode:{mode}"))
        } else if let Some(filter) = key.strip_prefix("filter:") {
            let mut item = row(module, node, action, &format!("selection_filter:{filter}"));
            if let Some(long) = &action.help {
                item.label = resolve(long);
            }
            item
        } else if key == "lasso" {
            row(module, node, action, "selection_lasso")
        } else {
            continue;
        };
        item.keep_open = true;
        rows.push(item);
    }
    rows
}

fn navigation(module: &Described) -> Vec<Item> {
    let mut rows = Vec::new();
    let mut filters = Vec::new();
    for (key, node) in entries(&module.root) {
        let action = match &node.kind {
            NodeKind::Text { role: TextRole::Heading, text } => {
                let heading = Item::heading(&resolve(text));
                if key == "selection_heading" {
                    rows.push(heading);
                } else {
                    if !filters.is_empty() {
                        filters.push(Item::sep());
                    }
                    filters.push(heading);
                }
                continue;
            }
            NodeKind::Readout { label, value } if key == "pick_filters" => {
                let mut submenu = Item::submenu(key, &resolve(label), "filter", std::mem::take(&mut filters)).alias("nav:selection:pick_filters");
                submenu.tip = node.hints.help.as_ref().map(resolve);
                submenu = submenu.off_because(reason(super::super::text::availability(node)));
                submenu.keep_open = true;
                submenu.shortcut = resolve(value);
                rows.extend([Item::sep(), submenu]);
                continue;
            }
            NodeKind::Action(action) => action,
            _ => continue,
        };
        if let Some(mode) = key.strip_prefix("mode:") {
            if mode == "sketch" {
                rows.push(Item::sep());
            }
            let mut item = row(module, node, action, mode).alias(&format!("nav:selection:{mode}"));
            item.selected = action.checked == Some(true);
            item.radio = true;
            rows.push(item);
        } else if let Some(filter) = key.strip_prefix("filter:") {
            let mut item = row(module, node, action, key).alias(&format!("nav:{key}"));
            item.indent = usize::from(matches!(filter, "sketch_curves" | "sketch_points"));
            filters.push(item);
        } else if let Some(shape) = key.strip_prefix("shape:") {
            let id = if shape == "rectangle" { "shape:0" } else { "shape:1" };
            let mut item = row(module, node, action, id).alias(&format!("nav:{key}"));
            item.radio = true;
            item.keep_open = true;
            filters.push(item);
        } else if key == "reset" {
            filters.extend([Item::sep(), row(module, node, action, "filters_reset").alias("nav:filter:reset")]);
        } else if key == "dimensions_on_click" {
            rows.extend([Item::sep(), row(module, node, action, key).alias("nav:selection:dimensions_on_click")]);
        }
    }
    rows
}

pub fn items(module: &Described, placement: Placement) -> Vec<Item> {
    match placement {
        Placement::Ribbon => ribbon(module),
        Placement::Navigation => navigation(module),
    }
}
