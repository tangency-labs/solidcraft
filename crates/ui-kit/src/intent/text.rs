use super::intent::{Arg, Availability, Node, NodeKind, Severity, Text};

pub fn resolve(text: &Text) -> String {
    match text {
        Text::User(value) => value.clone(),
        Text::Msg { id, args } => {
            let args: Vec<_> = args
                .iter()
                .map(|(key, value)| {
                    let value = match value {
                        Arg::Text(value) => value.clone(),
                        Arg::Number(value) => value.to_string(),
                        Arg::Integer(value) => value.to_string(),
                        Arg::Bool(value) => value.to_string(),
                    };
                    (key.as_str(), value)
                })
                .collect();
            let args: Vec<_> = args.iter().map(|(key, value)| (*key, value.as_str())).collect();
            solidcraft_ui_text::format(&id.0, &args)
        }
    }
}

pub(super) fn label(node: &Node) -> String {
    let text = match &node.kind {
        NodeKind::Group { label, .. } | NodeKind::ActionSet { label, .. } => label.as_ref(),
        NodeKind::Modal { title, .. } => Some(title),
        NodeKind::Text { text, .. } | NodeKind::Notice { text, .. } => Some(text),
        NodeKind::Readout { label, .. } | NodeKind::Progress { label, .. } | NodeKind::Menu { label, .. } | NodeKind::StatusItem { label, .. } => {
            Some(label)
        }
        NodeKind::Action(action) => Some(&action.label),
        NodeKind::Value(value) => value.label.as_ref(),
        NodeKind::Deferred { placeholder, .. } => placeholder.as_ref(),
        _ => None,
    };
    text.map(resolve).unwrap_or_default()
}

pub(super) fn availability(node: &Node) -> &Availability {
    if let Some(state) = &node.hints.availability {
        return state;
    }
    match &node.kind {
        NodeKind::Action(action) => &action.availability,
        NodeKind::Value(value) => &value.availability,
        _ => &Availability::Enabled,
    }
}

pub(super) fn help(node: &Node) -> Option<&Text> {
    node.hints.help.as_ref().or(match &node.kind {
        NodeKind::Action(action) => action.help.as_ref(),
        NodeKind::Value(value) => value.help.as_ref(),
        _ => None,
    })
}

pub(super) fn reason(state: &Availability) -> Option<String> {
    if let Availability::Disabled(text) = state { Some(resolve(text)) } else { None }
}

pub(super) fn tone(severity: Severity) -> crate::StatusTone {
    match severity {
        Severity::Info => crate::StatusTone::Dim,
        Severity::Warning => crate::StatusTone::Warning,
        Severity::Error => crate::StatusTone::Error,
    }
}
