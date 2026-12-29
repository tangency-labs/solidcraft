use crate::SolveApp;
use crate::context_menu::Target;
use crate::status_bar::{self, SketchState};
use crate::ui_intent::*;

pub(super) struct StatusLine {
    id: ModuleId,
    units: NodeId,
    navigation: NodeId,
    sketch: NodeId,
    feature: NodeId,
    selection: NodeId,
    component: NodeId,
}

impl StatusLine {
    pub(super) fn new() -> Result<Self, IdError> {
        let id = ModuleId::new("status")?;
        let root = id.as_node_id();
        Ok(Self {
            units: root.child("units")?,
            navigation: root.child("navigation")?,
            sketch: root.child("sketch")?,
            feature: root.child("feature")?,
            selection: root.child("selection")?,
            component: root.child("component")?,
            id,
        })
    }
}

fn message(key: &str) -> Text {
    Text::Msg { id: MessageId(key.into()), args: Default::default() }
}

fn menu(id: &NodeId, label: Text, help: &str, pressed: bool, availability: Availability) -> Node {
    let action = Action {
        label,
        icon: None,
        action: ActionRef::Ui(UiAction::OpenMenu { target: id.clone() }),
        availability,
        checked: None,
        pressed,
        busy: false,
        help: Some(message(help)),
        shortcut: None,
    };
    Node { id: id.clone(), kind: NodeKind::Action(action), hints: Hints::default() }
}

/// The status menus open only while the status bar is on screen.
fn menus_available(app: &SolveApp) -> bool {
    status_bar::shown(app) && !app.home.open
}

impl Module<SolveApp> for StatusLine {
    fn id(&self) -> &ModuleId {
        &self.id
    }

    fn role(&self) -> Role {
        Role::StatusLine
    }

    fn instance(&self) -> InstanceEpoch {
        InstanceEpoch { module: self.id.to_string(), instance: 0 }
    }

    fn describe(&self, app: &SolveApp) -> Node {
        let contents = status_bar::describe_contents(app);
        let open = |target| app.viewport.context_menu.is_some() && app.menu.target == target;
        let availability = if menus_available(app) { Availability::Enabled } else { Availability::Disabled(message("status.menus_unavailable")) };
        let mut children = vec![
            menu(&self.units, Text::User(contents.units), "status.units_tip", open(Target::Units), availability.clone()),
            menu(&self.navigation, contents.navigation, "status.navigation_tip", open(Target::Navigation), availability),
        ];
        if let Some(state) = contents.sketch {
            children.push(Node {
                id: self.sketch.clone(),
                kind: NodeKind::StatusItem {
                    label: message("ui.sketch"),
                    value: state.message(),
                    severity: if state == SketchState::Conflict { Severity::Error } else { Severity::Info },
                },
                hints: Hints { tint: Some(Tint(AccentRamp(state.tint().into()))), ..Hints::default() },
            });
        }
        if let Some(editing) = contents.editing {
            children.push(Node {
                id: self.feature.clone(),
                kind: NodeKind::StatusItem { label: message("operations.feature"), value: editing, severity: Severity::Info },
                hints: Hints::default(),
            });
        }
        for (id, label, value) in [
            (&self.selection, "ui.selection", status_bar::selection_summary(app).map(Text::User)),
            (&self.component, "ui.active_component", status_bar::active_component(app)),
        ] {
            if let Some(value) = value {
                children.push(Node {
                    id: id.clone(),
                    kind: NodeKind::StatusItem { label: message(label), value, severity: Severity::Info },
                    hints: Hints::default(),
                });
            }
        }

        // (last, so what is before it stays where it is as things are selected)
        if contents.selected > 0 {
            let args = [("count".into(), Arg::Text(contents.selected.to_string()))].into();
            let value = Text::Msg { id: MessageId("status.selected".into()), args };
            children.push(Node {
                id: self.selection.clone(),
                kind: NodeKind::StatusItem { label: message("ui.selection"), value, severity: Severity::Info },
                hints: Hints::default(),
            });
        }
        Node {
            id: self.id.as_node_id().clone(),
            kind: NodeKind::Group { purpose: GroupPurpose::Toolbar, label: None, children },
            hints: Hints::default(),
        }
    }

    fn handle(&mut self, app: &mut SolveApp, intent: Intent) -> Outcome {
        if intent.act == Act::Activate && intent.phase == Phase::Commit && menus_available(app) {
            if intent.node == self.units {
                status_bar::toggle_menu(app, Target::Units);
            } else if intent.node == self.navigation {
                status_bar::toggle_menu(app, Target::Navigation);
            }
        }
        Outcome::default()
    }
}
