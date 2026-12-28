//! Classic navigation presentation, including the registry names of its desktop menus.
use super::super::text::{availability, help, reason, resolve};
use crate::nav_bar::{Menu, SlotView};
use crate::{Item, MenuNumber};
use solidcraft_ui_intent::*;

pub fn key(node: &Node) -> &str {
    node.id.as_str().rsplit('/').next().unwrap_or_default()
}

pub fn children(node: &Node) -> &[Node] {
    match &node.kind {
        NodeKind::Menu { children, .. } | NodeKind::Group { children, .. } => children,
        _ => &[],
    }
}

pub fn child<'a>(node: &'a Node, name: &str) -> Option<&'a Node> {
    children(node).iter().find(|row| key(row) == name)
}

pub fn choice<'a>(menu: &'a Node, id: &str) -> Option<&'a Node> {
    children(menu).iter().find_map(|row| if key(row) == id { Some(row) } else { choice(row, id) })
}

fn checked_label(menu: &Node) -> Option<String> {
    children(menu).iter().find_map(|n| match &n.kind {
        NodeKind::Action(a) if a.checked == Some(true) => Some(resolve(&a.label)),
        _ => None,
    })
}

fn menu_text(menu: &Node, role: TextRole) -> Option<String> {
    children(menu).iter().find_map(|row| match &row.kind {
        NodeKind::Text { role: row_role, text } if *row_role == role => Some(resolve(text)),
        _ => None,
    })
}

/// Fill the measured slot with the content of this module instance.
pub fn slot<'a>(view: &mut SlotView<'a>, node: &'a Node) {
    match &node.kind {
        NodeKind::Action(a) => {
            view.name = resolve(&a.label);
            view.text.clone_from(&view.name);
            view.tip = help(node).map(resolve).unwrap_or_else(|| view.name.clone());
            view.icon = a.icon.as_ref().map_or("", |i| &i.0);
            view.key.clone_from(&a.shortcut);
            view.selected = a.pressed;
            view.enabled = *availability(node) == Availability::Enabled;
        }
        NodeKind::Menu { label, icon, .. } => {
            view.name = resolve(label);
            view.text.clone_from(&view.name);
            view.icon = icon.as_ref().map_or("", |i| &i.0);
            view.tip = menu_text(node, TextRole::Hint).unwrap_or_else(|| view.name.clone());
            if matches!(key(node), "selection_mode" | "visual_style")
                && let Some(value) = checked_label(node)
            {
                view.text = value;
            }
            if let Some(Node { kind: NodeKind::Value(ValueNode { value: ValueData::Number(percent), .. }), .. }) = child(node, "percent") {
                view.text = format!("{percent} %");
                view.name = format!("{} ({percent} %)", view.name);
            }
        }
        _ => {}
    }
    if let Some(state) = &node.hints.availability {
        view.enabled = *state == Availability::Enabled;
    }
    if let Some(tip) = reason(availability(node)).or_else(|| help(node).map(resolve)) {
        view.tip = tip;
    }
}

fn item(parent: &Node, node: &Node) -> Option<Item> {
    if *availability(node) == Availability::Hidden {
        return None;
    }
    let id = key(node);
    let menu = key(parent);
    let mut row = match &node.kind {
        NodeKind::Text { role: TextRole::Heading, text } => return Some(Item::heading(&resolve(text))),
        NodeKind::Separator => return Some(Item::sep()),
        NodeKind::Action(a) => {
            let mut item = Item::action(id, &resolve(&a.label), a.icon.as_ref().map_or("", |i| &i.0));
            item.selected = a.pressed && menu != "isolate";
            item.checked = a.checked;
            item.radio = a.checked.is_some() && matches!(menu, "visual_style" | "selection_mode" | "preset" | "ground_shadow_style" | "isolate");
            if id == "translucent"
                && let Availability::Disabled(reason) = availability(node)
            {
                item.shortcut = resolve(reason);
            }
            item
        }
        NodeKind::Menu { label, icon, .. } => {
            let mut item = Item::action(id, &resolve(label), icon.as_ref().map_or("", |i| &i.0));
            item.children = entries(node);
            item.shortcut = checked_label(node).or_else(|| menu_text(node, TextRole::Caption)).unwrap_or_default();
            item
        }
        NodeKind::Value(ValueNode { label: Some(label), value: ValueData::Bool(on), .. }) => {
            let mut item = Item::action(id, &resolve(label), if id == "agent_chat" { "agent_chat" } else { "select" });
            item.checked = Some(*on);
            item.selected = *on;
            item
        }
        NodeKind::Value(ValueNode {
            label: Some(label),
            value: ValueData::Number(value),
            ty: ValueType::Number { min: Some(min), max: Some(max), step, .. },
            ..
        }) => {
            let mut item = Item::action(id, &resolve(label), "");
            item.number = Some(MenuNumber { value: *value, min: *min, max: *max, speed: step.unwrap_or(1.0), suffix: " %".into() });
            item.keep_open = true;
            item
        }
        _ => return None,
    };
    let state = availability(node);
    row.enabled = *state == Availability::Enabled;
    if let Some(tip) = reason(state).or_else(|| help(node).map(resolve)) {
        row.tip = Some(tip);
    }
    let alias = match (menu, id) {
        ("selection_mode", _) => format!("nav:selection:{id}"),
        ("visual_style", "translucent") | ("isolate", _) => return Some(row),
        ("visual_style", _) => format!("nav:style:{id}"),
        ("preset", _) => format!("view:graphics_preset:{id}"),
        ("ground_shadow_style", _) => format!("view:ground_shadow:{id}"),
        ("display", "preset") => "view:graphics_preset".into(),
        ("display", "scale_bar") => "view:scale_bar_toggle".into(),
        ("display", "orthographic") => "view:orthographic".into(),
        ("display", "perspective") => "view:projection".into(),
        ("display", _) => format!("view:{id}"),
        ("sheet_zoom", "actual") => "sheet:actual_size".into(),
        ("sheet_zoom", "percent") => "sheet:zoom".into(),
        ("sheet_zoom", _) => format!("sheet:{id}"),
        _ => return Some(row),
    };
    row.aliases.push(alias);
    Some(row)
}

pub fn entries(menu: &Node) -> Vec<Item> {
    children(menu).iter().filter_map(|n| item(menu, n)).collect()
}

pub fn menu(node: &Node) -> Menu {
    Menu { entries: entries(node), close_on_pick: key(node) != "display" }
}
