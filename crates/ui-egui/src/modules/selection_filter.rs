use crate::SolveApp;
use crate::selection_mode;
use crate::ui_intent::*;
use solidcraft_engine::PickMode;

enum Choice {
    Heading,
    FilterSummary,
    Mode {
        mode: PickMode,
        toggle: bool,
    },
    Filter {
        key: &'static str,
        standalone_label: Option<&'static str>,
    },
    Lasso,
    Shape(bool),
    Reset,
    /// Add mode (#24826): a plain click in the view adds to the selection.
    ClickAdds,
    DimensionsOnClick,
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
        add("selection_heading", "navbar.selection.heading", None, Choice::Heading)?;
        for (mode, icon) in crate::navigation_slots::selection_mode_icons() {
            add(&format!("mode:{}", selection_mode::id(mode)), selection_mode::label_id(mode), Some(icon), Choice::Mode { mode, toggle: false })?;
        }
        add("toggle:bodies", "Select bodies (a face picks its body)", None, Choice::Mode { mode: PickMode::Bodies, toggle: true })?;
        add("toggle:parts", "ui.select_components_by_face", None, Choice::Mode { mode: PickMode::Parts, toggle: true })?;
        add("solid_heading", "navbar.filters_solid", None, Choice::Heading)?;
        for (key, label) in selection_mode::SOLID_FILTERS {
            add(&format!("filter:{key}"), label, None, Choice::Filter { key, standalone_label: None })?;
        }
        add("sketch_heading", "navbar.filters_sketch", None, Choice::Heading)?;
        for (key, label, long) in selection_mode::SKETCH_FILTERS {
            add(&format!("filter:{key}"), label, None, Choice::Filter { key, standalone_label: Some(long) })?;
        }
        add("lasso", "ui.lasso_select", None, Choice::Lasso)?;
        add("shape_heading", "navbar.filters_shape", None, Choice::Heading)?;
        add("shape:rectangle", "navbar.shape_rectangle", None, Choice::Shape(false))?;
        add("shape:lasso", "navbar.shape_lasso", None, Choice::Shape(true))?;
        add("reset", "navbar.filters_reset", Some("reset"), Choice::Reset)?;
        add("pick_filters", "navbar.pick_filters", None, Choice::FilterSummary)?;
        // Add mode (#24826) beside the modes it changes, and only here: a mode switched while
        // working belongs in the tool's own menu, not in Preferences.
        add("click_adds", "prefs.selection_click_adds", None, Choice::ClickAdds)?;
        add("dimensions_on_click", "select.dimensions_on_click", None, Choice::DimensionsOnClick)?;
        Ok(Self { id, entries })
    }
}

/// The command the "Show dimensions on click" row runs.
const DIMENSIONS_ON_CLICK: &str = "select.dimensions_on_click";

/// The command the Add mode row runs; a sketch, which hides this menu, still has it by key and command search.
const CLICK_ADDS: &str = "select.click_adds";

fn message(key: &str) -> Text {
    super::command_catalog::label(key, solidcraft_ui_text::tr_label(key))
}

fn mode_target(current: PickMode, mode: PickMode, toggle: bool) -> PickMode {
    if toggle && current == mode { PickMode::Faces } else { mode }
}

impl Entry {
    fn describe(&self, app: &SolveApp) -> Node {
        Node { id: self.id.clone(), kind: self.kind(app), hints: Hints::default() }
    }

    fn kind(&self, app: &SolveApp) -> NodeKind {
        let label_by_id = || Text::Msg { id: MessageId(self.label.into()), args: Default::default() };
        let (checked, action, help) = match self.choice {
            Choice::Heading => return NodeKind::Text { role: TextRole::Heading, text: label_by_id() },
            Choice::FilterSummary => {
                let count = selection_mode::filters_off(app);
                let value = if count == 0 {
                    Text::User(String::new())
                } else {
                    Text::Msg { id: MessageId("navbar.filters_off".into()), args: [("count".into(), Arg::Integer(count as i64))].into() }
                };
                return NodeKind::Readout { label: label_by_id(), value };
            }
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
            Choice::ClickAdds => {
                let on = app.preferences.selection_click_adds;
                let command = ActionRef::Command { id: CLICK_ADDS.into(), params: Some(serde_json::json!({"on": !on})) };
                (Some(on), command, None)
            }
            Choice::DimensionsOnClick => {
                let on = app.preferences.dimensions_on_face_click;
                let command = ActionRef::Command { id: DIMENSIONS_ON_CLICK.into(), params: Some(serde_json::json!({"on": !on})) };
                (Some(on), command, None)
            }
        };
        NodeKind::Action(Action {
            label: message(self.label),
            icon: self.icon.map(|name| IconRef(name.into())),
            action,
            availability: Availability::Enabled,
            checked,
            pressed: false,
            busy: false,
            help,
            shortcut: None,
        })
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
            Choice::Heading | Choice::FilterSummary => return Outcome::default(),
            Choice::Mode { mode, toggle } => {
                let target = mode_target(app.ui.pick_mode, mode, toggle);
                selection_mode::set(app, target);
            }
            Choice::Filter { key, .. } => selection_mode::toggle_filter(app, key),
            Choice::Lasso => app.ui.lasso_select = !app.ui.lasso_select,
            Choice::Shape(lasso) => app.ui.lasso_select = lasso,
            Choice::Reset => selection_mode::reset_filters(app),
            Choice::ClickAdds => {
                let on = !app.preferences.selection_click_adds;
                let _ = app.run(CLICK_ADDS, serde_json::json!({"on": on}));
            }
            Choice::DimensionsOnClick => {
                let on = !app.preferences.dimensions_on_face_click;
                let _ = app.run(DIMENSIONS_ON_CLICK, serde_json::json!({"on": on}));
            }
        }
        Outcome { undo: UndoClass::Ui, ..Outcome::default() }
    }
}
