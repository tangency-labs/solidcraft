use std::collections::{BTreeSet, HashSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{ActionSetPurpose, Arg, Availability, Cardinality, ModuleId, Node, NodeId, NodeKind, RowWindow, Text, ValueData, ValueNode, ValueType};

/// Maximum number of node-to-node edges from the root of a snapshot.
pub const MAX_DEPTH: usize = 64;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ValidationError {
    #[error("module {module} described root {node}")]
    InvalidModuleRoot { module: ModuleId, node: NodeId },
    #[error("{node} is outside module {module}")]
    OutsideModule { module: ModuleId, node: NodeId },
    #[error("node {node} exceeds maximum depth {MAX_DEPTH}")]
    MaxDepthExceeded { node: NodeId },
    #[error("expected an action at {node}")]
    ExpectedAction { node: NodeId },
    #[error("action {node} must be an immediate child of {owner}")]
    InvalidActionId { owner: NodeId, node: NodeId },
    #[error("choice {node} repeats option id {option}")]
    DuplicateChoiceOption { node: NodeId, option: String },
    #[error("non-finite number in {field} at {node}")]
    NonFiniteNumber { node: NodeId, field: String },
    #[error("progress fraction at {node} must be between zero and one")]
    ProgressOutOfRange { node: NodeId },
    #[error("value {node} has a minimum above its maximum")]
    ReversedBounds { node: NodeId },
    #[error("duplicate id {id}")]
    DuplicateId { id: NodeId },
    #[error("split action set {node} has no child {default}")]
    MissingSplitDefault { node: NodeId, default: NodeId },
    #[error("choice {node} has no option {option}")]
    UnknownChoice { node: NodeId, option: String },
    #[error("value {node} has data of the wrong type")]
    ValueTypeMismatch { node: NodeId },
    #[error("value {node} permits only one selection")]
    MultipleSelections { node: NodeId },
    #[error("canvas {node} has a fallback of the same kind")]
    SameCanvasFallback { node: NodeId },
    #[error("invalid manipulation description at {node}: {reason}")]
    InvalidManipulation { node: NodeId, reason: String },
    #[error("row window in {node} extends beyond the collection")]
    RowWindowOutOfBounds { node: NodeId },
}

/// Check snapshot identities, content and nesting, stopping each branch at the depth limit.
pub fn validate(root: &Node) -> Result<(), Vec<ValidationError>> {
    validate_tree(root, None).map(|_| ())
}

pub(crate) fn validate_tree<'a>(root: &'a Node, module: Option<&ModuleId>) -> Result<HashSet<&'a NodeId>, Vec<ValidationError>> {
    validate_nodes(vec![(root, 0)], module, HashSet::new(), Vec::new())
}

pub(crate) fn validate_window<'a>(
    collection: &'a NodeId,
    total_rows: u32,
    window: &'a RowWindow,
    module: &ModuleId,
) -> Result<HashSet<&'a NodeId>, Vec<ValidationError>> {
    let mut seen = HashSet::from([collection]);
    let mut errors = Vec::new();
    check_rows(collection, total_rows, window, Some(module), &mut seen, &mut errors);
    let pending = window.rows.iter().flat_map(|row| row.badges.iter().chain(&row.actions)).map(|node| (node, 1)).collect();
    let mut ids = validate_nodes(pending, Some(module), seen, errors)?;
    ids.remove(collection);
    Ok(ids)
}

fn validate_nodes<'a>(
    mut pending: Vec<(&'a Node, usize)>,
    module: Option<&ModuleId>,
    mut seen: HashSet<&'a NodeId>,
    mut errors: Vec<ValidationError>,
) -> Result<HashSet<&'a NodeId>, Vec<ValidationError>> {
    while let Some((node, depth)) = pending.pop() {
        let id = &node.id;
        if depth > MAX_DEPTH {
            errors.push(ValidationError::MaxDepthExceeded { node: id.clone() });
            continue;
        }
        check_id(id, module, &mut seen, &mut errors);
        check_texts(id, node.hints.help.iter().chain(node.hints.availability.as_ref().and_then(disabled_reason)), &mut errors);
        match &node.kind {
            NodeKind::Group { label, .. } => {
                check_texts(id, label, &mut errors);
            }
            NodeKind::Modal { title, .. } | NodeKind::Menu { label: title, .. } => {
                check_texts(id, [title], &mut errors);
            }
            NodeKind::Notice { text, .. } => {
                check_texts(id, [text], &mut errors);
            }
            NodeKind::ActionSet { purpose, children, label, .. } => {
                check_texts(id, label, &mut errors);
                if let ActionSetPurpose::Split { default } = purpose
                    && !children.iter().any(|child| &child.id == default)
                {
                    errors.push(ValidationError::MissingSplitDefault { node: id.clone(), default: default.clone() });
                }
            }
            NodeKind::Canvas { kind, data, fallback } => {
                if *kind == crate::CanvasKind::ManipulationSet
                    && let Err(reason) = crate::manipulation::ManipulationSet::decode(data, fallback)
                {
                    errors.push(ValidationError::InvalidManipulation { node: id.clone(), reason });
                }
                if matches!(&fallback.kind, NodeKind::Canvas { kind: other, .. } if other == kind) {
                    errors.push(ValidationError::SameCanvasFallback { node: id.clone() });
                }
            }
            NodeKind::Collection(collection) => {
                let window = &collection.window;
                check_texts(id, collection.columns.iter().map(|column| &column.label), &mut errors);
                check_rows(id, collection.total_rows, window, module, &mut seen, &mut errors);
                check_actions(id, &collection.selection_actions, &mut errors);
            }
            NodeKind::Value(value) => {
                check_value(id, value, &mut errors);
            }
            NodeKind::Text { text, .. } => {
                check_texts(id, [text], &mut errors);
            }
            NodeKind::Readout { label, value } | NodeKind::StatusItem { label, value, .. } => {
                check_texts(id, [label, value], &mut errors);
            }
            NodeKind::Action(action) => {
                check_texts(id, std::iter::once(&action.label).chain(&action.help).chain(disabled_reason(&action.availability)), &mut errors);
            }
            NodeKind::Progress { label, fraction } => {
                check_texts(id, [label], &mut errors);
                if let Some(fraction) = fraction {
                    if !fraction.is_finite() {
                        errors.push(ValidationError::NonFiniteNumber { node: id.clone(), field: "fraction".into() });
                    } else if !(0.0..=1.0).contains(fraction) {
                        errors.push(ValidationError::ProgressOutOfRange { node: id.clone() });
                    }
                }
            }
            NodeKind::Deferred { placeholder, .. } => {
                check_texts(id, placeholder, &mut errors);
            }
            NodeKind::Separator | NodeKind::Attention { .. } | NodeKind::FocusScope { .. } | NodeKind::Feed { .. } => {}
        }
        pending.extend(node.children().rev().map(|child| (child, depth + 1)));
    }
    if errors.is_empty() { Ok(seen) } else { Err(errors) }
}

fn check_rows<'a>(
    id: &NodeId,
    total_rows: u32,
    window: &'a RowWindow,
    module: Option<&ModuleId>,
    seen: &mut HashSet<&'a NodeId>,
    errors: &mut Vec<ValidationError>,
) {
    if total_rows.checked_sub(window.start).is_none_or(|remaining| window.rows.len() > remaining as usize) {
        errors.push(ValidationError::RowWindowOutOfBounds { node: id.clone() });
    }
    for row in &window.rows {
        check_id(&row.id, module, seen, errors);
        check_texts(&row.id, std::iter::once(&row.label).chain(&row.cells).chain(disabled_reason(&row.availability)), errors);
        check_actions(&row.id, &row.actions, errors);
    }
}

fn disabled_reason(availability: &Availability) -> Option<&Text> {
    match availability {
        Availability::Disabled(text) => Some(text),
        Availability::Enabled | Availability::Hidden => None,
    }
}

fn check_texts<'a>(id: &NodeId, texts: impl IntoIterator<Item = &'a Text>, errors: &mut Vec<ValidationError>) {
    for text in texts {
        if let Text::Msg { args, .. } = text {
            for (key, arg) in args {
                if matches!(arg, Arg::Number(number) if !number.is_finite()) {
                    errors.push(ValidationError::NonFiniteNumber { node: id.clone(), field: format!("args.{key}") });
                }
            }
        }
    }
}

fn check_actions(owner: &NodeId, actions: &[Node], errors: &mut Vec<ValidationError>) {
    for node in actions {
        if !matches!(node.kind, NodeKind::Action(_)) {
            errors.push(ValidationError::ExpectedAction { node: node.id.clone() });
        }
        if node.id.as_str().rsplit_once('/').map(|(parent, _)| parent) != Some(owner.as_str()) {
            errors.push(ValidationError::InvalidActionId { owner: owner.clone(), node: node.id.clone() });
        }
    }
}

fn check_id<'a>(id: &'a NodeId, module: Option<&ModuleId>, seen: &mut HashSet<&'a NodeId>, errors: &mut Vec<ValidationError>) {
    if let Some(module) = module
        && id.first_segment() != module.as_str()
    {
        errors.push(ValidationError::OutsideModule { module: module.clone(), node: id.clone() });
    }
    if !seen.insert(id) {
        errors.push(ValidationError::DuplicateId { id: id.clone() });
    }
}

fn check_value(id: &NodeId, value: &ValueNode, errors: &mut Vec<ValidationError>) {
    check_texts(id, value.label.iter().chain(&value.help).chain(disabled_reason(&value.availability)), errors);
    if let ValueData::Number(number) | ValueData::Length(number) | ValueData::Angle(number) = &value.value
        && !number.is_finite()
    {
        errors.push(ValidationError::NonFiniteNumber { node: id.clone(), field: "value".into() });
    }
    if let ValueType::Number { min, max, step, .. } = &value.ty {
        for (field, bound) in [("min", min), ("max", max), ("step", step)] {
            if bound.is_some_and(|n| !n.is_finite()) {
                errors.push(ValidationError::NonFiniteNumber { node: id.clone(), field: field.into() });
            }
        }
    }
    let reversed = match &value.ty {
        ValueType::Number { min: Some(min), max: Some(max), .. } => min > max,
        ValueType::Integer { min: Some(min), max: Some(max) } => min > max,
        _ => false,
    };
    if reversed {
        errors.push(ValidationError::ReversedBounds { node: id.clone() });
    }
    match (&value.ty, &value.value) {
        (ValueType::Bool, ValueData::Bool(_))
        | (ValueType::Number { .. }, ValueData::Number(_))
        | (ValueType::Integer { .. }, ValueData::Integer(_))
        | (ValueType::Length, ValueData::Length(_))
        | (ValueType::Angle, ValueData::Angle(_))
        | (ValueType::Expression, ValueData::Expression(_))
        | (ValueType::Text, ValueData::Text(_))
        | (ValueType::Search, ValueData::Search(_))
        | (ValueType::Color, ValueData::Color(_)) => {}
        (ValueType::Choice { options, cardinality }, data) => {
            let mut known = BTreeSet::new();
            for option in options {
                check_texts(id, std::iter::once(&option.label).chain(disabled_reason(&option.availability)), errors);
                if !known.insert(&option.id) {
                    errors.push(ValidationError::DuplicateChoiceOption { node: id.clone(), option: option.id.clone() });
                }
            }
            let ValueData::Choice(ids) = data else {
                errors.push(ValidationError::ValueTypeMismatch { node: id.clone() });
                return;
            };
            check_cardinality(id, *cardinality, ids.len(), errors);
            for option in ids {
                if !known.contains(option) {
                    errors.push(ValidationError::UnknownChoice { node: id.clone(), option: option.clone() });
                }
            }
        }
        (ValueType::Reference { multiplicity, .. }, ValueData::Reference(ids)) => check_cardinality(id, *multiplicity, ids.len(), errors),
        _ => errors.push(ValidationError::ValueTypeMismatch { node: id.clone() }),
    }
}

fn check_cardinality(node: &NodeId, cardinality: Cardinality, count: usize, errors: &mut Vec<ValidationError>) {
    if cardinality == Cardinality::One && count > 1 {
        errors.push(ValidationError::MultipleSelections { node: node.clone() });
    }
}
