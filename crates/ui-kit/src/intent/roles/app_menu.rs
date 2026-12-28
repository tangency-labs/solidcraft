//! Classic popup placement of the AppMenu role. The kit still uses short item ids
//! for keyboard navigation and existing automation handles. Its intent alias is the full path.
use super::super::{intent::*, menus::Entries};
use crate::Item;

pub fn menu<'a>(root: &'a Node, name: &str) -> Option<&'a Node> {
    let NodeKind::Group { children, .. } = &root.kind else { return None };
    children.iter().find(|node| node.id.as_str().rsplit('/').next() == Some(name))
}

pub fn rows(described: &Described, name: &str) -> Vec<Item> {
    let Some(Node { kind: NodeKind::Menu { children, .. }, .. }) = menu(&described.root, name) else { return Vec::new() };
    let mut entries = Entries { instance: &described.instance, nodes: Default::default() };
    let mut items: Vec<_> = children.iter().filter_map(|n| entries.item(n)).collect();
    classic_ids(&mut items, &entries.nodes);
    items
}

fn classic_ids(items: &mut Vec<Item>, nodes: &std::collections::HashMap<String, &Node>) {
    let mut recent_index = 0;
    items.retain_mut(|item| {
        let Some(node) = nodes.get(&item.id) else { return true };
        let row = item.id.rsplit('/').next().unwrap_or(&item.id);
        if !node.id.as_str().contains("/plugins/")
            && matches!(row, "ui.file.clear_recent" | "ui.file.save_json" | "ui.file.export" | "ui.file.export_mesh")
            || (row == "install_cli" && !cfg!(target_os = "macos"))
        {
            return false;
        }
        let legacy = match &node.kind {
            NodeKind::Action(Action { action: ActionRef::Command { id, .. }, .. }) if row.starts_with("plugin:") => {
                if item.id.contains("/file.menu.additional_formats/") { format!("plugin_export:{id}") } else { id.clone() }
            }
            _ if row.starts_with("recent:") => {
                let id = format!("recent:{recent_index}");
                recent_index += 1;
                id
            }
            _ => row.into(),
        };
        // Settings and Quit advertise accelerators in the macOS menu bar only.
        if matches!(row, "settings" | "quit") {
            item.shortcut.clear();
        }
        item.keep_open = row == "export_visible_only";
        item.id = legacy;
        if !item.children.is_empty() {
            classic_ids(&mut item.children, nodes);
            item.enabled = item.children.iter().any(|child| child.enabled);
        }
        true
    });
}
