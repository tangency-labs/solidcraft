// Copyright 2026 The AccessKit Authors. All rights reserved.
// Licensed under the Apache License, Version 2.0 (found in
// the LICENSE-APACHE file) or the MIT license (found in
// the LICENSE-MIT file), at your option.

use accesskit::Role;
use accesskit_consumer::{FilterResult, NodeRef};

pub(crate) use accesskit_consumer::common_filter as filter;

use crate::node::NodeWrapper;

/// Filter for determining if a node should be an accessibility element.
/// On iOS, a node with focusable children must NOT be an accessibility element
/// (must return false for isAccessibilityElement), otherwise VoiceOver will
/// ignore its children entirely.
///
/// A control that has its own interaction semantics — actions, a value, or a
/// toggled state — is a leaf accessibility element. Its descendants
/// (e.g. a `Role::Label` child) are collapsed into the parent's
/// `accessibilityLabel` via `accesskit_consumer::Node::labelled_by`, so
/// exposing them separately would let VoiceOver focus the label and skip
/// the actionable parent.
///
/// Otherwise, non-focusable children (e.g. Labels, Images) just provide
/// labeling info to the parent, so the parent should remain the
/// accessibility element.
fn is_independently_interactive(node: &NodeRef) -> bool {
    let wrapper = NodeWrapper(node);
    wrapper.has_non_scroll_action()
        || node.toggled().is_some()
        || (node.has_value() && !node.label_comes_from_value())
        || node.numeric_value().is_some()
}

fn has_interactive_descendant(node: &NodeRef) -> bool {
    node.filtered_children(&filter).any(|child| {
        is_independently_interactive(&child) || has_interactive_descendant(&child)
    })
}

pub(crate) fn filter_for_is_accessibility_element(node: &NodeRef) -> FilterResult {
    let result = filter(node);
    if result != FilterResult::Include {
        return result;
    }

    let wrapper = NodeWrapper(node);
    // SolidCraft: windows/panes may accept Click or Focus merely to come to
    // the front, and actionable containers (such as a clickable TreeItem) may
    // host independently interactive controls (e.g. a button). Only treat an
    // interactive node as a leaf when none of its descendants carry their own
    // interaction semantics.
    let container = matches!(
        node.role(),
        Role::Window | Role::Dialog | Role::Pane | Role::Group
    );
    if !container
        && !has_interactive_descendant(node)
        && (wrapper.has_non_scroll_action()
            || node.toggled().is_some()
            || node.has_value()
            || node.numeric_value().is_some())
    {
        return FilterResult::Include;
    }

    // If this node has any filtered children that are focusable or are
    // themselves containers (have their own filtered children), it should be
    // a container, not an accessibility element.
    if node.filtered_children(&filter).any(|child| {
        NodeWrapper(&child).can_be_focused() || child.filtered_children(&filter).next().is_some()
    }) {
        return FilterResult::ExcludeNode;
    }

    FilterResult::Include
}

#[cfg(test)]
mod tests {
    use super::*;
    use accesskit::{Action, Node, NodeId, Role, TreeId, TreeInfo, TreeUpdate};

    const ROOT_ID: NodeId = NodeId(0);
    const CHILD_1_ID: NodeId = NodeId(1);

    fn build_tree(nodes: Vec<(NodeId, Node)>) -> accesskit_consumer::Tree {
        let update = TreeUpdate {
            nodes,
            tree: Some(TreeInfo::new(ROOT_ID)),
            tree_id: TreeId::ROOT,
            focus: ROOT_ID,
        };
        accesskit_consumer::Tree::new(update, false)
    }

    fn filter_node(nodes: Vec<(NodeId, Node)>, target: NodeId) -> FilterResult {
        let tree = build_tree(nodes);
        let node = tree
            .state()
            .node_by_tree_local_id(target, TreeId::ROOT)
            .unwrap();
        filter_for_is_accessibility_element(&node)
    }

    fn make_button(label: &str) -> Node {
        let mut node = Node::new(Role::Button);
        node.set_label(label);
        node.add_action(Action::Click);
        node
    }

    #[test]
    fn leaf_button_is_element() {
        let mut root = Node::new(Role::Window);
        root.set_children(vec![CHILD_1_ID]);
        let child = make_button("OK");
        assert_eq!(
            filter_node(vec![(ROOT_ID, root), (CHILD_1_ID, child)], CHILD_1_ID),
            FilterResult::Include,
        );
    }

    #[test]
    fn hidden_node_excluded() {
        let mut root = Node::new(Role::Window);
        root.set_children(vec![CHILD_1_ID]);
        let mut hidden = make_button("Hidden");
        hidden.set_hidden();
        assert_ne!(
            filter_node(vec![(ROOT_ID, root), (CHILD_1_ID, hidden)], CHILD_1_ID),
            FilterResult::Include,
        );
    }

    #[test]
    fn checkbox_with_label_child_is_leaf() {
        const CHECKBOX_ID: NodeId = NodeId(1);
        const LABEL_ID: NodeId = NodeId(2);
        let mut root = Node::new(Role::Window);
        root.set_children(vec![CHECKBOX_ID]);
        let mut checkbox = Node::new(Role::CheckBox);
        checkbox.add_action(Action::Click);
        checkbox.set_children(vec![LABEL_ID]);
        let mut label = Node::new(Role::Label);
        label.set_value("Accept terms");
        assert_eq!(
            filter_node(
                vec![(ROOT_ID, root), (CHECKBOX_ID, checkbox), (LABEL_ID, label),],
                CHECKBOX_ID,
            ),
            FilterResult::Include,
        );
    }

    #[test]
    fn actionable_tree_item_with_button_child_is_container() {
        const ITEM_ID: NodeId = NodeId(1);
        const BUTTON_ID: NodeId = NodeId(2);
        let mut root = Node::new(Role::Window);
        root.set_children(vec![ITEM_ID]);
        let mut item = Node::new(Role::TreeItem);
        item.set_label("Sketch 1");
        item.add_action(Action::Click);
        item.set_children(vec![BUTTON_ID]);
        let button = make_button("Hide");
        assert_eq!(
            filter_node(
                vec![(ROOT_ID, root), (ITEM_ID, item), (BUTTON_ID, button)],
                ITEM_ID,
            ),
            FilterResult::ExcludeNode,
        );
    }
}
