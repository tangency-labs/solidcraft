//! Declarative, app-independent plugin panels. Values are millimetres and degrees.
use std::collections::{BTreeMap, BTreeSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Effect, EntryKind, HostError, Result, RuntimeManifest, invalid, plain, valid_command_name, valid_id};

#[path = "ui_controls.rs"]
mod controls;
pub use controls::{CONTROLS_SINCE, ControlsSpec, event_prop};

/// 2 adds the `controls` widget: a tree of the app's own UI kit controls. 3 is a tree of calls to the
/// kit's functions. The app can draw it, but it isn't offered yet: `ui-provider.describe` can't return
/// a `controls` widget, so none of such a panel's entries would run (#36013).
pub const UI_VERSION: u32 = 2;
// Panels, widgets, rows, chart points, workspaces, ribbon tabs and panel data have no count or
// size limit: a plugin declares and sends as much as it needs.
/// The deepest a table row is drawn indented. A row's `indent` value may be anything; past this
/// level the app draws it at this depth, so a deep tree stays readable in the panel's width.
pub const MAX_TABLE_ROW_INDENT: usize = 8;

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Declarations {
    pub ui_version: u32,
    pub panels: Vec<PanelSpec>,
    #[serde(default)]
    pub workspaces: Vec<WorkspaceSpec>,
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PanelSpec {
    pub id: String,
    pub title: String,
    pub zones: Vec<DockZone>,
    /// `false` keeps the panel out of the dock until the plugin calls `show-panel(id, true)`.
    #[serde(default = "shown", skip_serializing_if = "is_shown")]
    pub initially_visible: bool,
    /// The height in points the panel opens at when it is first docked. The host clamps it to
    /// its own bounds, and the user's resizing wins afterwards. Without it the host's default holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_height: Option<f32>,
    pub layout: Layout,
}
fn shown() -> bool {
    true
}
fn is_shown(value: &bool) -> bool {
    *value
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum DockZone {
    Left,
    Right,
    Bottom,
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    pub root: u32,
    pub nodes: Vec<Node>,
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Node {
    pub widget: Widget,
}
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Widget {
    Group(Vec<u32>),
    Tabs(Vec<Tab>),
    Split(SplitSpec),
    Toolbar(Vec<ButtonSpec>),
    Button(ButtonSpec),
    Form(FormSpec),
    ItemList(ListSpec),
    ItemTree(TreeSpec),
    Table(TableSpec),
    Chart(ChartSpec),
    Text(String),
    Progress(String),
    EmptyState(String),
    /// A tree of the app's own UI kit controls (UI version 2).
    Controls(ControlsSpec),
    Unknown,
}
impl<'de> Deserialize<'de> for Widget {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let (tag, payload) = match Value::deserialize(deserializer)? {
            Value::Object(object) if object.len() == 1 => {
                object.into_iter().next().ok_or_else(|| <D::Error as serde::de::Error>::custom("widget must have one kind"))?
            }
            Value::String(tag) => (tag, Value::Null),
            _ => return Err(serde::de::Error::custom("widget must have one kind")),
        };
        let result = match tag.as_str() {
            "group" => serde_json::from_value(payload).map(Self::Group),
            "tabs" => serde_json::from_value(payload).map(Self::Tabs),
            "split" => serde_json::from_value(payload).map(Self::Split),
            "toolbar" => serde_json::from_value(payload).map(Self::Toolbar),
            "button" => serde_json::from_value(payload).map(Self::Button),
            "form" => serde_json::from_value(payload).map(Self::Form),
            "item-list" => serde_json::from_value(payload).map(Self::ItemList),
            "item-tree" => serde_json::from_value(payload).map(Self::ItemTree),
            "table" => serde_json::from_value(payload).map(Self::Table),
            "chart" => serde_json::from_value(payload).map(Self::Chart),
            "text" => serde_json::from_value(payload).map(Self::Text),
            "progress" => serde_json::from_value(payload).map(Self::Progress),
            "empty-state" => serde_json::from_value(payload).map(Self::EmptyState),
            "controls" => serde_json::from_value(payload).map(Self::Controls),
            _ => Ok(Self::Unknown),
        };
        result.map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum FieldKind {
    Number,
    Length,
    Angle,
    Text,
    Toggle,
    Choice,
    Selection,
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Field {
    pub key: String,
    pub label: String,
    pub kind: FieldKind,
    pub choices: Vec<String>,
    pub on_change: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Column {
    pub key: String,
    pub label: String,
    pub unit: Option<String>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SelectionMode {
    None,
    Single,
    Multi,
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TableSpec {
    pub bind: String,
    pub row_id: String,
    pub columns: Vec<Column>,
    pub select: SelectionMode,
    pub on_select: Option<String>,
    pub on_edit: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ButtonSpec {
    pub label: String,
    pub icon: Option<String>,
    pub entry: String,
    /// Omitted buttons remain enabled; bindings read the panel's data.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<BindableBool>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(untagged, deny_unknown_fields)]
pub enum BindableBool {
    Literal(bool),
    Binding { bind: String },
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Tab {
    pub label: String,
    pub child: u32,
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SplitSpec {
    pub vertical: bool,
    pub first: u32,
    pub second: u32,
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FormSpec {
    pub bind: String,
    pub fields: Vec<Field>,
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListSpec {
    pub bind: String,
    pub on_select: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TreeSpec {
    pub bind: String,
    pub on_select: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChartSpec {
    pub kind: ChartKind,
    pub series: Vec<ChartSeries>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ChartKind {
    Line,
    Bar,
    Scatter,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ColorRole {
    Accent,
    Ok,
    Warn,
    Danger,
    Dim,
    #[serde(rename = "series-1")]
    Series1,
    #[serde(rename = "series-2")]
    Series2,
    #[serde(rename = "series-3")]
    Series3,
    #[serde(rename = "series-4")]
    Series4,
    #[serde(rename = "series-5")]
    Series5,
    #[serde(rename = "series-6")]
    Series6,
    #[serde(rename = "series-7")]
    Series7,
    #[serde(rename = "series-8")]
    Series8,
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChartSeries {
    pub label: String,
    pub role: ColorRole,
    pub x: String,
    pub y: String,
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RibbonGroup {
    pub name: String,
    pub entries: Vec<String>,
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RibbonTab {
    pub name: String,
    pub groups: Vec<RibbonGroup>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum DesignKind {
    Part,
    Assembly,
    Sketch,
    Drawing,
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceSpec {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub applies_to: Vec<DesignKind>,
    #[serde(default)]
    pub ribbon: Vec<RibbonTab>,
    #[serde(default)]
    pub panels: Vec<(DockZone, Vec<String>)>,
    #[serde(default)]
    pub builtin_panels: Vec<String>,
    #[serde(default)]
    pub on_enter: Option<String>,
    #[serde(default)]
    pub on_exit: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum UiValue {
    None,
    Flag(bool),
    Integer(i64),
    Number(f64),
    Text(String),
    GeometryRef(String),
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Datum {
    pub path: String,
    pub value: UiValue,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum EventKind {
    Press,
    Select,
    Edit,
    Change,
    Enter,
    Exit,
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UiEvent {
    pub panel: String,
    pub event: EventKind,
    pub path: String,
    /// An opaque row id, separate from the slash path; it may itself contain slashes.
    pub row: Option<String>,
    pub value: Option<UiValue>,
}

impl UiEvent {
    pub fn validate(&self) -> Result<()> {
        if !valid_id(&self.panel) || self.path.chars().any(char::is_control) || self.row.as_ref().is_some_and(|row| !plain(row)) {
            return Err(HostError::InvalidInput {
                field: "ui.event".into(),
                reason: "requires a panel id, printable path and optional row id".into(),
            });
        }
        match &self.value {
            Some(UiValue::Number(value)) if !value.is_finite() => {
                Err(HostError::InvalidInput { field: "ui.event.value".into(), reason: "number must be finite".into() })
            }
            _ => Ok(()),
        }
    }
}

fn check_path(path: &str) -> Result<()> {
    if !path.starts_with('/') || path.split('/').skip(1).any(|part| part.is_empty() || part.chars().any(char::is_control)) {
        return Err(HostError::InvalidInput { field: "ui.path".into(), reason: "requires a slash path with nonempty printable segments".into() });
    }
    Ok(())
}
fn command_entry(runtime: &RuntimeManifest, name: &str) -> bool {
    runtime.entries.iter().any(|entry| entry.kind == EntryKind::Command && entry.name == name)
}

fn validate_ribbon(workspace: &WorkspaceSpec, runtime: &RuntimeManifest) -> Result<()> {
    let mut tabs = BTreeSet::new();
    for tab in &workspace.ribbon {
        if !plain(&tab.name) || !tabs.insert(&tab.name) {
            return Err(invalid("runtime.ui.workspaces.ribbon", "distinct printable tab names are required"));
        }
        let mut groups = BTreeSet::new();
        for group in &tab.groups {
            if !plain(&group.name) || !groups.insert(&group.name) {
                return Err(invalid("runtime.ui.workspaces.ribbon", "distinct printable group names are required"));
            }
            if group.entries.iter().any(|entry| !command_entry(runtime, entry)) {
                return Err(invalid("runtime.ui.workspaces.ribbon", "each ribbon entry must name a declared command entry"));
            }
        }
    }
    Ok(())
}

fn validate_placements(workspace: &WorkspaceSpec, panels: &[PanelSpec]) -> Result<()> {
    let mut zones = BTreeSet::new();
    let mut placed = BTreeSet::new();
    if workspace.panels.len() > 3 {
        return Err(invalid("runtime.ui.workspaces.panels", "at most one placement per dock zone"));
    }
    for (zone, ids) in &workspace.panels {
        if !zones.insert(zone) {
            return Err(invalid("runtime.ui.workspaces.panels", "distinct dock zones are required"));
        }
        for id in ids {
            if !placed.insert(id) || !panels.iter().any(|panel| panel.id == *id && panel.zones.contains(zone)) {
                return Err(invalid("runtime.ui.workspaces.panels", "each panel appears once in one of its declared dock zones"));
            }
        }
    }
    let mut builtin = BTreeSet::new();
    if workspace.builtin_panels.iter().any(|id| !valid_id(id) || !builtin.insert(id)) {
        return Err(invalid("runtime.ui.workspaces.builtin_panels", "distinct host panel ids are required"));
    }
    Ok(())
}

impl Declarations {
    /// Package `.svg` icon paths named by panel buttons and toolbar buttons, with their manifest
    /// field paths for `plugin.check`. Values not ending in `.svg` name the host icon registry.
    pub fn panel_icons(&self) -> Vec<(String, String)> {
        let mut icons = Vec::new();
        for panel in &self.panels {
            for (node_index, node) in panel.layout.nodes.iter().enumerate() {
                match &node.widget {
                    Widget::Button(spec) => {
                        if let Some(icon) = spec.icon.as_deref().filter(|icon| icon.ends_with(".svg")) {
                            let field = format!("runtime.ui.panels.{}.layout.nodes.{node_index}.widget.button.icon", panel.id);
                            icons.push((field, icon.to_owned()));
                        }
                    }
                    Widget::Toolbar(buttons) => {
                        for (button_index, spec) in buttons.iter().enumerate() {
                            if let Some(icon) = spec.icon.as_deref().filter(|icon| icon.ends_with(".svg")) {
                                let field = format!("runtime.ui.panels.{}.layout.nodes.{node_index}.widget.toolbar.{button_index}.icon", panel.id);
                                icons.push((field, icon.to_owned()));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        icons
    }

    pub fn validate(&self, runtime: &RuntimeManifest) -> Result<()> {
        let mut ids = BTreeSet::new();
        for panel in &self.panels {
            if !valid_id(&panel.id) || !ids.insert(&panel.id) || !plain(&panel.title) || panel.zones.is_empty() || panel.zones.len() > 3 {
                return Err(invalid("runtime.ui.panels", "distinct panel ids, printable titles and 1..3 dock zones required"));
            }
            if panel.zones.iter().collect::<BTreeSet<_>>().len() != panel.zones.len() {
                return Err(invalid("runtime.ui.panels.zones", "distinct dock zones required"));
            }
            if panel.default_height.is_some_and(|height| !(height.is_finite() && height > 0.0)) {
                return Err(invalid("runtime.ui.panels.default_height", "a positive number of points required"));
            }
            panel.layout.validate(runtime)?;
            let controls = panel.layout.nodes.iter().filter(|node| matches!(node.widget, Widget::Controls(_))).count();
            if controls > 0 && self.ui_version < CONTROLS_SINCE {
                return Err(invalid("runtime.ui.ui_version", "a controls widget needs ui_version 2"));
            }
            // Node ids, handles and events are per panel, so a panel has one tree.
            if controls > 1 {
                return Err(invalid("runtime.ui.controls", "at most one controls widget per panel"));
            }
        }
        ids.clear();
        for workspace in &self.workspaces {
            if !valid_id(&workspace.id) || !ids.insert(&workspace.id) || !plain(&workspace.name) || !valid_command_name(&workspace.icon) {
                return Err(invalid("runtime.ui.workspaces", "distinct lowercase ids, printable names and icon registry names are required"));
            }
            let kinds: BTreeSet<_> = workspace.applies_to.iter().collect();
            if kinds.is_empty() || kinds.len() != workspace.applies_to.len() {
                return Err(invalid("runtime.ui.workspaces.applies_to", "requires 1..4 distinct design kinds"));
            }
            validate_ribbon(workspace, runtime)?;
            validate_placements(workspace, &self.panels)?;
            for hook in [&workspace.on_enter, &workspace.on_exit].into_iter().flatten() {
                let entry = runtime.entries.iter().find(|entry| entry.name == *hook);
                if !entry.is_some_and(|entry| entry.kind == EntryKind::Command && entry.effect == Effect::Read) {
                    return Err(invalid("runtime.ui.workspaces.hooks", "enter and exit hooks must name declared read-only command entries"));
                }
            }
        }
        Ok(())
    }
    pub fn panel(&self, id: &str) -> Option<&PanelSpec> {
        self.panels.iter().find(|panel| panel.id == id)
    }
    /// Resolve an action only through the declaration, never a plugin-supplied command id.
    pub fn action_command(&self, plugin: &str, node: u32, event: &UiEvent) -> Result<String> {
        event.validate()?;
        if !valid_id(plugin) {
            return Err(invalid("ui.event.plugin", "unknown plugin"));
        }
        let panel = self.panel(&event.panel).ok_or_else(|| invalid("ui.event.panel", "unknown panel"))?;
        let widget = panel.layout.nodes.get(node as usize).ok_or_else(|| invalid("ui.event.node", "unknown node"))?;
        let entry = match (&widget.widget, event.event) {
            (Widget::Button(button), EventKind::Press) if event.path == button.entry => Some(button.entry.as_str()),
            (Widget::Toolbar(buttons), EventKind::Press) => {
                buttons.iter().find(|button| button.entry == event.path).map(|button| button.entry.as_str())
            }
            (Widget::Form(form), EventKind::Change) => {
                form.fields.iter().find(|field| event.path == format!("{}/{}", form.bind, field.key)).and_then(|field| field.on_change.as_deref())
            }
            (Widget::ItemList(list), EventKind::Select) if event.path == list.bind => list.on_select.as_deref(),
            (Widget::Table(table), EventKind::Select) if event.path == table.bind && table.select != SelectionMode::None => {
                table.on_select.as_deref()
            }
            (Widget::Table(table), EventKind::Edit) if event.path == table.bind => table.on_edit.as_deref(),
            (Widget::Controls(controls), _) => controls.entry_for(event),
            _ => None,
        }
        .ok_or_else(|| invalid("ui.event", "the widget has no declared action for this event"))?;
        Ok(format!("{plugin}.{entry}"))
    }
}
impl Layout {
    fn children(&self, index: usize) -> Vec<u32> {
        match self.nodes.get(index).map(|node| &node.widget) {
            Some(Widget::Group(children)) => children.clone(),
            Some(Widget::Tabs(tabs)) => tabs.iter().map(|tab| tab.child).collect(),
            Some(Widget::Split(split)) => vec![split.first, split.second],
            _ => Vec::new(),
        }
    }
    pub fn validate(&self, runtime: &RuntimeManifest) -> Result<()> {
        if self.nodes.get(self.root as usize).is_none() {
            return Err(invalid("runtime.ui.layout.root", "root must name a node"));
        }
        // Every edge is checked. A rooted tree visits each node once when rendered.
        let mut indegree = vec![0usize; self.nodes.len()];
        for index in 0..self.nodes.len() {
            self.validate_widget(index, runtime)?;
            for child in self.children(index) {
                let degree = indegree.get_mut(child as usize).ok_or_else(|| invalid("runtime.ui.layout", "child must name a node"))?;
                *degree += 1;
                if *degree > 1 {
                    return Err(invalid("runtime.ui.layout", "a node may have only one parent"));
                }
            }
        }
        // An unknown future container may own children this build cannot interpret. It is
        // rendered as one placeholder, so disconnected nodes under it remain inert.
        let has_unknown = self.nodes.iter().any(|node| matches!(node.widget, Widget::Unknown));
        if indegree.get(self.root as usize) != Some(&0)
            || (!has_unknown && indegree.iter().enumerate().any(|(index, degree)| index != self.root as usize && *degree != 1))
        {
            return Err(invalid("runtime.ui.layout", "all nodes must belong to the root tree"));
        }
        let mut ready: Vec<usize> = indegree.iter().enumerate().filter(|(_, degree)| **degree == 0).map(|(index, _)| index).collect();
        let mut visited = 0;
        while let Some(index) = ready.pop() {
            visited += 1;
            for child in self.children(index) {
                if let Some(degree) = indegree.get_mut(child as usize) {
                    *degree -= 1;
                    if *degree == 0 {
                        ready.push(child as usize);
                    }
                }
            }
        }
        if visited != self.nodes.len() {
            return Err(invalid("runtime.ui.layout", "layout must not contain cycles"));
        }
        Ok(())
    }
    fn validate_widget(&self, index: usize, runtime: &RuntimeManifest) -> Result<()> {
        let entry = |name: &str| {
            if runtime.entries.iter().any(|entry| entry.name == name && entry.kind == crate::EntryKind::Command) {
                Ok(())
            } else {
                Err(invalid("runtime.ui.entry", format!("unknown command entry `{name}`")))
            }
        };
        let optional = |name: &Option<String>| name.as_deref().map_or(Ok(()), entry);
        let button = |button: &ButtonSpec| {
            if !plain(&button.label) || button.icon.as_ref().is_some_and(|icon| !plain(icon)) {
                return Err(invalid("runtime.ui.label", "printable label required"));
            }
            entry(&button.entry)
        };
        match self.nodes.get(index).map(|node| &node.widget) {
            Some(Widget::Button(spec)) => button(spec)?,
            Some(Widget::Toolbar(buttons)) => {
                for spec in buttons {
                    button(spec)?;
                }
            }
            Some(Widget::Form(form)) => {
                check_path(&form.bind)?;
                let mut keys = BTreeSet::new();
                for field in &form.fields {
                    if !plain(&field.key)
                        || field.key.contains('/')
                        || !keys.insert(&field.key)
                        || !plain(&field.label)
                        || field.choices.iter().any(|choice| !plain(choice))
                    {
                        return Err(invalid("runtime.ui.form", "distinct field keys and printable labels required"));
                    }
                    optional(&field.on_change)?;
                }
            }
            Some(Widget::ItemList(list)) => {
                check_path(&list.bind)?;
                optional(&list.on_select)?;
            }
            Some(Widget::ItemTree(tree)) => {
                check_path(&tree.bind)?;
                optional(&tree.on_select)?;
            }
            Some(Widget::Table(table)) => {
                check_path(&table.bind)?;
                if !plain(&table.row_id) || table.row_id.contains('/') {
                    return Err(invalid("runtime.ui.table.row_id", "row id must name a field"));
                }
                optional(&table.on_select)?;
                optional(&table.on_edit)?;
                let mut keys = BTreeSet::new();
                for column in &table.columns {
                    if !plain(&column.key)
                        || column.key.contains('/')
                        || !keys.insert(&column.key)
                        || !plain(&column.label)
                        || column.unit.as_ref().is_some_and(|unit| !plain(unit))
                    {
                        return Err(invalid("runtime.ui.table.columns", "distinct column keys and printable labels required"));
                    }
                }
            }
            Some(Widget::Text(text) | Widget::EmptyState(text)) if text.chars().any(char::is_control) => {
                return Err(invalid("runtime.ui.text", "printable text required"));
            }
            Some(Widget::Progress(path)) => check_path(path)?,
            Some(Widget::Controls(controls)) => controls.validate(runtime)?,
            Some(Widget::Tabs(tabs)) if tabs.iter().any(|tab| !plain(&tab.label)) => {
                return Err(invalid("runtime.ui.tabs", "printable labels required"));
            }
            Some(Widget::Chart(chart)) => {
                for series in &chart.series {
                    check_path(&series.x)?;
                    check_path(&series.y)?;
                }
            }
            _ => (),
        }
        Ok(())
    }
}

/// Successful calls update a private pending snapshot. The renderer adopts it once per frame.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct PanelData {
    values: BTreeMap<String, UiValue>,
    #[serde(skip)]
    pending: Option<BTreeMap<String, UiValue>>,
}
// Frame adoption changes presentation, not the logical state used to reject stale jobs.
impl PartialEq for PanelData {
    fn eq(&self, other: &Self) -> bool {
        self.pending.as_ref().unwrap_or(&self.values) == other.pending.as_ref().unwrap_or(&other.values)
    }
}

impl PanelData {
    pub fn values(&self) -> &BTreeMap<String, UiValue> {
        &self.values
    }
    pub fn get(&self, path: &str) -> Option<&UiValue> {
        self.values.get(path)
    }
    pub fn set_data(&mut self, updates: &[Datum]) -> Result<()> {
        let mut next = self.pending.as_ref().unwrap_or(&self.values).clone();
        for datum in updates {
            check_path(&datum.path)?;
            match &datum.value {
                UiValue::Number(value) if !value.is_finite() => {
                    return Err(HostError::InvalidInput { field: datum.path.clone(), reason: "number must be finite".into() });
                }
                _ => (),
            }
            next.insert(datum.path.clone(), datum.value.clone());
        }
        self.pending = Some(next);
        Ok(())
    }
    /// Apply data for a panel's layout, all or nothing. Rows and chart points have no limit.
    pub fn set_data_for(&mut self, _layout: &Layout, updates: &[Datum]) -> Result<()> {
        self.set_data(updates)
    }
    pub fn clear_data(&mut self) {
        self.pending = Some(BTreeMap::new());
    }
    pub fn merge_frame(&mut self) -> bool {
        if let Some(next) = self.pending.take() {
            let changed = self.values != next;
            self.values = next;
            changed
        } else {
            false
        }
    }
    pub fn rows(&self, bind: &str) -> Vec<(String, BTreeMap<String, UiValue>)> {
        let mut rows: BTreeMap<String, BTreeMap<String, UiValue>> = BTreeMap::new();
        let prefix = format!("{}/", bind.trim_end_matches('/'));
        for (path, value) in &self.values {
            if let Some(rest) = path.strip_prefix(&prefix) {
                let (row, key) = rest.split_once('/').unwrap_or((rest, ""));
                rows.entry(row.into()).or_default().insert(key.into(), value.clone());
            }
        }
        let mut rows: Vec<_> = rows.into_iter().collect();
        rows.sort_by(|(left, _), (right, _)| match (left.parse::<u64>(), right.parse::<u64>()) {
            (Ok(left_number), Ok(right_number)) => left_number.cmp(&right_number).then_with(|| left.cmp(right)),
            (Ok(_), Err(_)) => std::cmp::Ordering::Less,
            (Err(_), Ok(_)) => std::cmp::Ordering::Greater,
            (Err(_), Err(_)) => left.cmp(right),
        });
        rows
    }
    pub fn json(&self) -> Result<Value> {
        serde_json::to_value(&self.values).map_err(|error| HostError::InvalidInput { field: "ui.data".into(), reason: error.to_string() })
    }
}

/// Resolve only panel declarations: workspace placements refer to these same panels.
pub(crate) fn resolve_layout_files(manifest: &mut Value, read: &mut impl FnMut(&str) -> Result<Vec<u8>>) -> Result<Vec<(usize, String)>> {
    let mut resolved = Vec::new();
    let mut files = BTreeMap::<String, Value>::new();
    let Some(panels) = manifest.pointer_mut("/runtime/ui/panels").and_then(Value::as_array_mut) else { return Ok(resolved) };
    for (index, panel) in panels.iter_mut().enumerate() {
        let Some(layout) = panel.get_mut("layout") else { continue };
        let Some(file) = layout.get("file") else { continue };
        let file = file.as_str().ok_or_else(|| invalid("runtime.ui.layout.file", "must name a package file"))?.to_string();
        let refuse = |reason: String| invalid(format!("layout {file}"), reason);
        if layout.as_object().is_none_or(|o| o.len() != 1) {
            return Err(refuse("file cannot be combined with inline layout fields".into()));
        }
        // Use the icon path alphabet and component rules, with a JSON extension.
        let safe = file.strip_suffix(".json").is_some_and(|stem| crate::images::valid_path(&format!("{stem}.svg")));
        if !safe {
            return Err(refuse("must be a relative .json path inside the package, with no . or .. components".into()));
        }
        let value = if let Some(value) = files.get(&file) {
            value.clone()
        } else {
            let bytes = read(&file).map_err(|e| refuse(e.to_string()))?;
            let value: Value = serde_json::from_slice(crate::without_byte_order_mark(&bytes)).map_err(|e| refuse(e.to_string()))?;
            // Report a malformed layout against its file, before manifest deserialization.
            serde_json::from_value::<Layout>(value.clone()).map_err(|e| refuse(e.to_string()))?;
            files.insert(file.clone(), value.clone());
            value
        };
        *layout = value;
        resolved.push((index, file));
    }
    Ok(resolved)
}
