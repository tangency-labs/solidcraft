use crate::SolveApp;
use crate::selection_mode;
use crate::ui_intent::*;
use solidcraft_engine::PickMode;

enum Choice {
    Mode { mode: PickMode, toggle: bool },
    Filter { key: &'static str, standalone_label: Option<&'static str> },
    Lasso,
    Shape(bool),
    Reset,
}

struct Entry {
    id: NodeId,
    label: &'static str,
    icon: Option<&'static str>,
    choice: Choice,
}

pub(super) struct SelectionFilter {
    id: ModuleId,
    entries: Vec<Entry>,
}

impl SelectionFilter {
    pub(super) fn new() -> Result<Self, IdError> {
        let id = ModuleId::new("selection_filter")?;
        let mut entries = Vec::new();
        let mut add = |key: &str, label, icon, choice| -> Result<(), IdError> {
            entries.push(Entry { id: id.as_node_id().child(key)?, label, icon, choice });
            Ok(())
        };
        for (mode, icon) in crate::navigation_slots::selection_mode_icons() {
            add(&format!("mode:{}", selection_mode::id(mode)), selection_mode::label_id(mode), Some(icon), Choice::Mode { mode, toggle: false })?;
        }
        add("toggle:bodies", "Select bodies (a face picks its body)", None, Choice::Mode { mode: PickMode::Bodies, toggle: true })?;
        add("toggle:parts", "ui.select_components_by_face", None, Choice::Mode { mode: PickMode::Parts, toggle: true })?;
        let solids = selection_mode::SOLID_FILTERS.map(|(key, label)| (key, label, None));
        let sketch = selection_mode::SKETCH_FILTERS.map(|(key, label, long)| (key, label, Some(long)));
        for (key, label, standalone_label) in solids.into_iter().chain(sketch) {
            add(&format!("filter:{key}"), label, None, Choice::Filter { key, standalone_label })?;
        }
        add("lasso", "ui.lasso_select", None, Choice::Lasso)?;
        add("shape:rectangle", "navbar.shape_rectangle", None, Choice::Shape(false))?;
        add("shape:lasso", "navbar.shape_lasso", None, Choice::Shape(true))?;
        add("reset", "navbar.filters_reset", Some("reset"), Choice::Reset)?;
        Ok(Self { id, entries })
    }
}

fn message(key: &str) -> Text {
    super::command_catalog::label(key, solidcraft_ui_text::tr_label(key))
}

fn mode_target(current: PickMode, mode: PickMode, toggle: bool) -> PickMode {
    if toggle && current == mode { PickMode::Faces } else { mode }
}

impl Entry {
    fn describe(&self, app: &SolveApp) -> Node {
        let (checked, action, help) = match self.choice {
            Choice::Mode { mode, toggle } => {
                let target = mode_target(app.ui.pick_mode, mode, toggle);
                let command = ActionRef::Command { id: "select.mode".into(), params: Some(serde_json::json!({"mode":target})) };
                (Some(app.ui.pick_mode == mode), command, None)
            }
            Choice::Filter { key, standalone_label } => {
                (Some(!app.ui.pick_off.iter().any(|off| off == key)), ActionRef::Ui(UiAction::Toggle), standalone_label.map(message))
            }
            Choice::Shape(lasso) => (Some(app.ui.lasso_select == lasso), ActionRef::Ui(UiAction::ApplyPreset), None),
            Choice::Lasso => (Some(app.ui.lasso_select), ActionRef::Ui(UiAction::Toggle), None),
            Choice::Reset => (None, ActionRef::Ui(UiAction::ApplyPreset), None),
        };
        Node {
            id: self.id.clone(),
            kind: NodeKind::Action(Action {
                label: message(self.label),
                icon: self.icon.map(|name| IconRef(name.into())),
                action,
                availability: Availability::Enabled,
                checked,
                pressed: false,
                busy: false,
                help,
                shortcut: None,
            }),
            hints: Hints::default(),
        }
    }
}

impl Module<SolveApp> for SelectionFilter {
    fn id(&self) -> &ModuleId {
        &self.id
    }

    fn role(&self) -> Role {
        Role::SelectionFilter
    }

    fn instance(&self) -> InstanceEpoch {
        InstanceEpoch { module: self.id.to_string(), instance: 0 }
    }

    fn describe(&self, app: &SolveApp) -> Node {
        Node {
            id: self.id.as_node_id().clone(),
            kind: NodeKind::Group {
                purpose: GroupPurpose::Section,
                label: Some(message("Selection filter")),
                children: self.entries.iter().map(|entry| entry.describe(app)).collect(),
            },
            hints: Hints::default(),
        }
    }

    fn handle(&mut self, app: &mut SolveApp, intent: Intent) -> Outcome {
        if intent.act != Act::Activate || intent.phase != Phase::Commit {
            return Outcome::default();
        }
        let Some(entry) = self.entries.iter().find(|entry| entry.id == intent.node) else { return Outcome::default() };
        match entry.choice {
            Choice::Mode { mode, toggle } => {
                let target = mode_target(app.ui.pick_mode, mode, toggle);
                selection_mode::set(app, target);
            }
            Choice::Filter { key, .. } => selection_mode::toggle_filter(app, key),
            Choice::Lasso => app.ui.lasso_select = !app.ui.lasso_select,
            Choice::Shape(lasso) => app.ui.lasso_select = lasso,
            Choice::Reset => selection_mode::reset_filters(app),
        }
        Outcome { undo: UndoClass::Ui, ..Outcome::default() }
    }
}
