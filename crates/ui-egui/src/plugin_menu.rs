//! The Plugins menu, and the dialog each plugin entry gets from its input schema.
//!
//! The menu sits after File in the application bar (desktop builds only; the web build runs no
//! plugins). "Install plugin…" comes first, then one row per command of each installed plugin
//! that is turned on in Preferences › Plugins, labelled by [`command_title`]. A plugin with more
//! than one command gets a submenu named after the plugin. The Model tab of the ribbon has a
//! Plugins group with individual commands or explicitly declared menus ([`ribbon_buttons`]).
//! A plugin turned off shows in neither place, and nothing opens or runs until the user picks
//! one specific command.
//!
//! Choosing an entry opens a dialog built from its `input_schema`: a number field, a whole number
//! field, a checkbox, a dropdown, a text field or a selection field per property. A selection
//! field is the pick control Extrude's Profiles and Chamfer's Edges have: the viewport picks into
//! the active one (through a [`crate::dialogs::Kind::PluginPick`] dialog, so picking is the
//! native tools' own), and Run sends the picks as explicit references. Parts of a schema this
//! dialog does not draw (nested objects, other lists) leave Run off with a note to run the entry
//! from the agent or the CLI, where the full schema is available.
//!
//! Run goes through the same `plugin.run` request the control channel sends, with the package's
//! content hash read when the dialog opened: the computation runs on its worker and comes back as
//! one undo step. Optional field hooks use the same engine validation on a read-only command
//! worker. Programmatic calls never open this dialog.

use std::path::Path;
use std::sync::Arc;

use serde_json::{Map, Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::plugin::conditions::{FieldConditions, InputConditions, validate_conditions, visible_values};

use crate::selection::{Accept, SelInput};

use crate::SolveApp;
use crate::tool_form::host::{SecondaryAction, ToolActions, ToolHeader, ToolHost};
use crate::tool_form::{Content, Field as ToolField, render};
use crate::ui_kit;

mod form_fields;

/// The menu row that installs a plugin.
const INSTALL: &str = "install";
/// Last import report…: the report of the last file an importer plugin opened, again.
const LAST_REPORT: &str = "last_import_report";

/// The start of a plugin command's ribbon button id: `plugin_entry:<plugin id>:<entry name>`.
pub(crate) const RIBBON_PREFIX: &str = "plugin_entry:";
pub(crate) const RIBBON_GROUP_PREFIX: &str = "plugin_group:";
/// How long a plugin dialog's preview runs before the dialog says it is being made (#29076).
const PREVIEW_WORKING_MS: f64 = 500.0;

/// The menu's state, and the open entry dialog.
#[derive(Default)]
pub(crate) struct State {
    pub(crate) open: bool,
    /// The pass the menu opened on: that click is not a click elsewhere.
    opened_pass: u64,
    /// The left edge of the Plugins button, where the menu opens.
    x: f32,
    /// Where the menu's top is: the app bar's bottom, unless the ribbon's Plugins group opened it.
    y: Option<f32>,
    /// The plugins listed when the menu last opened.
    pub(crate) listed: Vec<Listed>,
    /// `listed` has been read since the plugins last changed: by the background discovery, which
    /// the ribbon and menus wait for rather than reading the plugin folders themselves.
    pub(crate) loaded: bool,
    /// The explicit ribbon group's menu, or the complete Plugins menu when absent.
    ribbon_group: Option<String>,
    /// Clicking the group's button again is handled by its toggle, not as an outside click.
    ribbon_group_anchor: Option<egui::Rect>,
    /// The open entry dialogs, oldest first: each plugin entry has its own, with its own window,
    /// title and field values, so several can be open at once.
    pub(crate) dialogs: Vec<EntryDialog>,
    /// The next dialog's id.
    next_dialog: u64,
    /// Set while several dropped or handed-over files open: a form holding one keeps it.
    pub(crate) keeps_form_file: bool,
    /// The runs waiting in the control queue: each one's request serial and the session it is for.
    pending: Vec<(u64, u64)>,
    /// Trusted folder consent keyed by an internal request serial, never by JSON arguments.
    folder_consents: std::collections::BTreeMap<u64, solidcraft_engine::plugin::folders::DialogFolders>,
    panel_pick: Option<PanelPick>,
    panel_runs: Vec<PanelRun>,
    folder_ask: Option<FolderAsk>,
    deferred: Vec<DeferredFolder>,
    deferred_dialogs: std::collections::BTreeSet<u64>,
    panel_generations: std::collections::BTreeMap<String, u64>,
    /// The dialog the viewport previews this pass, found before the dialogs are taken out of
    /// `dialogs` to be drawn (`preview_commands` cannot find a dialog that is out of the list).
    previewed: Option<u64>,
}

/// How long a panel's run is under way before it shows as an operation: a quick one (most field
/// changes) would only flash a row (#33497).
const PANEL_RUN_SHOWN_AFTER: std::time::Duration = std::time::Duration::from_millis(500);

/// A folder a run was refused for, until the user answers the window that asks for it.
struct FolderAsk {
    plugin: Listed,
    folder: craft_plugin::FilePermission,
    generation: u64,
    session: u64,
    dialog: Option<u64>,
    request: Value,
    consent: Option<solidcraft_engine::plugin::folders::DialogFolders>,
    /// The refused run's reply: what the user sees when they choose no folder.
    refused: Value,
}

/// A folder the user chose, while its approval is stored; the refused run is then queued again.
struct DeferredFolder {
    generation: u64,
    reply: std::sync::mpsc::Receiver<Value>,
    session: u64,
    dialog: Option<u64>,
    request: Value,
    consent: Option<solidcraft_engine::plugin::folders::DialogFolders>,
}

/// A docked panel's action in the control queue (#22032): the design it was queued on, and the
/// revision the run left it at, which a form the action asks for with `forms.open` opens against.
struct PanelRun {
    /// The entry's count of panel actions when this one was asked for: a newer action wins over a retry.
    generation: u64,
    request: Value,
    /// Already queued again after a folder was chosen: it asks for no other.
    retried: bool,
    serial: u64,
    /// When the panel asked for it ([`quiet_panel_run`]).
    asked: web_time::Instant,
    session: u64,
    reply: std::sync::mpsc::Receiver<Value>,
    source_guard: Option<solidcraft_engine::schema::plugin::FormGuard>,
    /// A successful reply held until its design is in front again.
    received: Option<Value>,
}

#[cfg(test)]
impl State {
    /// The most recently opened entry dialog.
    pub(crate) fn dialog(&self) -> Option<&EntryDialog> {
        self.dialogs.last()
    }
}

pub(crate) use crate::plugins::Plugin as Listed;

struct PanelPick {
    id: u64,
    session: u64,
    document: Arc<solidcraft_engine::doc::Document>,
    plugin: String,
    approval: String,
    entry: String,
    event: solidcraft_engine::plugin::ui::UiEvent,
    previous: Option<Sel>,
}

/// Panels use the same single-target selection control and viewport picker as entry forms.
pub(crate) fn start_panel_picking(
    app: &mut SolveApp,
    plugin: String,
    approval: String,
    entry: String,
    event: solidcraft_engine::plugin::ui::UiEvent,
) {
    if app.tool.is_some() || app.dialog.as_ref().is_some_and(|dialog| !matches!(dialog.kind, crate::dialogs::Kind::PluginPick { .. })) {
        return;
    }
    if let Some(dialog) = app.dialog.take() {
        keep_picks(app, &dialog);
    }
    let id = app.plugin_menu.next_dialog;
    app.plugin_menu.next_dialog = id.saturating_add(1);
    let input = SelInput::new(
        "ui.plugin_panel_selection",
        crate::selection::PROFILES
            | crate::selection::EDGES
            | crate::selection::FACES
            | crate::selection::BODIES
            | crate::selection::PLANES
            | crate::selection::AXES
            | crate::selection::VERTICES
            | crate::selection::SKETCH_LINES
            | crate::selection::EXTERNAL_POINTS,
        false,
    );
    let mut picker = crate::dialogs::Dialog::new(crate::dialogs::Kind::PluginPick { dialog: id }, vec![input]);
    picker.awaiting_pick = true;
    app.plugin_menu.panel_pick =
        Some(PanelPick { id, session: app.session.uid, document: app.session.doc.clone(), plugin, approval, entry, event, previous: None });
    app.dialog = Some(picker);
}

/// One property of an entry's input schema, as a field of the dialog.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Field {
    pub(crate) key: String,
    pub(crate) label: String,
    /// The schema's `description`: the row label's hover text.
    pub(crate) tip: Option<String>,
    /// A dialog hook's `hint`, drawn under the field while its reply stands (#23623).
    pub(crate) hint: Option<String>,
    pub(crate) required: bool,
    pub(crate) kind: Kind,
    /// Installed-family picker for an otherwise ordinary string.
    pub(crate) font: bool,
    /// A string whose choices the dialog hook lists, each with its title
    /// (`craft_plugin::HOOK_CHOICES_KEY`): a dropdown while the hook's reply lists some, else a
    /// text box. The value stays the string sent.
    pub(crate) listed: bool,
    /// A choice's pictures, one package image path (`x-solidcraft-icon`) per option in order;
    /// empty unless every option names one.
    pub(crate) images: Vec<String>,
    /// Optional package raster per option, including partially illustrated lists.
    pub(crate) swatches: Vec<Option<String>>,
    /// Optional larger `x-solidcraft-image` path per option. A loaded picture wins over the
    /// option's swatch; the swatch stays as the fallback when the picture does not load.
    pub(crate) pictures: Vec<Option<String>>,
    /// Whether an option names a larger `x-solidcraft-image`: the list then shows a big picture of
    /// the highlighted option.
    pub(crate) pictured: bool,
    conditions: FieldConditions,
    order: usize,
    pub(crate) visible: bool,
    pub(crate) enabled: bool,
    available: Vec<usize>,
    pub(crate) edited: bool,
    prefilled: bool,
    pub(crate) grant_read: bool,
    pub(crate) file_dialog: Option<bool>,
    /// Actual folder interaction, separate from stored values protected as edits.
    folder_chosen: bool,
    controls: Option<Map<String, Value>>,
    hook: Option<solidcraft_engine::plugin::dialog::FieldPatch>,
    hook_baseline: Option<Input>,
    pub(crate) layout: Layout,
    /// A length field's design units per millimetre, as the dialog last drew it: a length typed
    /// into it while it has no number reads bare numbers in them.
    pub(crate) length_scale: Option<f64>,
}

/// How a field sits in the dialog, from the layout annotations of `craft_plugin::layout`.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Layout {
    /// A heading drawn above the field; empty for a divider line.
    pub(crate) section: Option<String>,
    /// The heading folds the fields under it, down to the next heading.
    pub(crate) collapsible: bool,
    /// Whether a collapsible section starts folded when the dialog opens.
    pub(crate) section_folded: bool,
    /// The choice field whose current value is this field's unit.
    pub(crate) unit_from: Option<String>,
    /// The field's own unit, drawn while that choice has nothing chosen.
    pub(crate) unit: Option<String>,
    /// An `https` page the field's help link opens.
    pub(crate) help: Option<String>,
}
impl Layout {
    fn read(property: &Value, collapsible: bool) -> Self {
        use craft_plugin::layout::{HELP, SECTION, SECTION_OPEN, UNIT_FROM, help_url};
        let text = |key: &str| property.get(key).and_then(Value::as_str).map(str::trim).map(str::to_owned);
        let section = text(SECTION);
        let collapsible = collapsible && section.as_ref().is_some_and(|s| !s.is_empty());
        Self {
            collapsible,
            section_folded: collapsible && property.get(SECTION_OPEN).and_then(Value::as_bool) == Some(false),
            section,
            // A property name, matched exactly as the manifest check matched it.
            unit_from: property.get(UNIT_FROM).and_then(Value::as_str).map(str::to_owned),
            unit: ["unit", "x-unit", "units"].into_iter().find_map(|key| text(key).filter(|u| !u.is_empty())),
            help: text(HELP).filter(|url| help_url(url)),
        }
    }
}

/// What a field holds, with its schema limits.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Kind {
    Number {
        min: Option<f64>,
        max: Option<f64>,
        exclusive_min: bool,
        exclusive_max: bool,
        step: Option<f64>,
        unit: Option<String>,
    },
    Integer {
        min: Option<i64>,
        max: Option<i64>,
        unit: Option<String>,
    },
    Boolean,
    /// A string from a fixed list: the values sent, and the titles shown for them (a value's own
    /// text when the schema gives it no title).
    Choice {
        values: Vec<String>,
        titles: Vec<String>,
    },
    Text {
        min_length: Option<usize>,
        max_length: Option<usize>,
        /// `format` is `directory`: when the host has a folder picker, a Browse button fills
        /// this field. Without one, including the browser build, the field stays a text box.
        directory: bool,
    },
    /// Geometry picked in the viewport: what it takes, how many, and whether it sends body names
    /// (a `bodies` or `body_ids` list) rather than selection references.
    Selection {
        accept: Accept,
        min: usize,
        max: Option<usize>,
        names: bool,
    },
}

/// The annotation that makes an array property a selection field.
pub(crate) const SELECTION_KEY: &str = "x-solidcraft-selection";

/// What a selection field may take (`"accept"` in [`SELECTION_KEY`]), and the pick kind each is.
/// Sketch points and curves are picked with their sketch: ids repeat from one sketch to the next.
pub(crate) const CATEGORIES: &[(&str, Accept)] = &[
    ("profile", crate::selection::PROFILES),
    ("edge", crate::selection::EDGES),
    ("face", crate::selection::FACES),
    ("body", crate::selection::BODIES),
    ("sketch_point", crate::selection::EXTERNAL_POINTS),
    ("sketch_curve", crate::selection::SKETCH_LINES),
    // A point clicked on the model: a body vertex, a snap point woken by hovering an edge or a
    // face (a hole's centre, an edge's middle and ends, a face's centre), or a point on no body
    // (the design's origin, a sketch curve's snap points), sent as a vertex.
    ("vertex", crate::selection::VERTICES | crate::selection::SNAP_POINTS),
];

/// A field's current value.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Input {
    /// A stored value this widget cannot represent: keep it visible until corrected.
    Raw(String),
    Number(f64),
    Integer(i64),
    /// A number or whole number with no default: typed, and empty until filled.
    Typed(String),
    Boolean(bool),
    /// The chosen option; `None` until one is chosen, when the schema gives no default (the
    /// dropdown then leads with "Choose…").
    Choice(Option<usize>),
    Text(String),
    /// The picks, in the order they were picked.
    Selection(Vec<Sel>),
}

/// Why Run is off.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Problem {
    /// A required field is empty.
    Missing(String),
    /// A field's value is outside what its schema allows.
    Invalid(String),
}

/// The fields of an input schema, each with its default, or `None` when the schema has parts this
/// dialog does not draw (the entry is then run from the agent or the CLI).
pub(crate) fn form(schema: &Value) -> Option<Vec<(Field, Input)>> {
    validate_conditions(schema).ok()?;
    solidcraft_engine::plugin::directory_read_fields(schema).ok()?;
    craft_plugin::file_dialog_fields(schema).ok()?;
    let conditions = InputConditions::parse(schema).ok()?;
    let schema = schema.as_object()?;
    if schema.get("type").is_some_and(|t| t != "object") || ["$ref", "oneOf", "anyOf", "allOf", "if", "not"].iter().any(|k| schema.contains_key(*k)) {
        return None;
    }
    let required: Vec<&str> = match schema.get("required") {
        None => Vec::new(),
        Some(list) => list.as_array()?.iter().map(Value::as_str).collect::<Option<_>>()?,
    };
    let properties = match schema.get("properties") {
        // A required key that no field can fill: the dialog could only send it empty.
        None if !required.is_empty() => return None,
        None => return Some(Vec::new()),
        Some(p) => p.as_object()?,
    };
    if required.iter().any(|key| !properties.contains_key(*key)) {
        return None;
    }
    let collapsible = schema.get(craft_plugin::layout::SECTIONS).is_some();
    let mut fields = properties
        .iter()
        .map(|(key, property)| {
            let (mut field, input) = field(key, property, required.contains(&key.as_str()))?;
            field.layout = Layout::read(property, collapsible);
            Some((field, input))
        })
        .collect::<Option<Vec<_>>>()?;
    // The default remains required-first; open_entry applies declared order only on opt-in.
    let rank = |key: &str| required.iter().position(|r| *r == key).unwrap_or(usize::MAX);
    fields.sort_by(|(a, _), (b, _)| rank(&a.key).cmp(&rank(&b.key)).then_with(|| a.key.cmp(&b.key)));
    for (field, _) in &mut fields {
        field.conditions = conditions.fields.get(&field.key).cloned().unwrap_or_default();
        field.order = conditions.order.iter().position(|name| name == &field.key).unwrap_or(usize::MAX);
    }
    refresh_conditions(&mut fields).then_some(fields)
}

fn field(key: &str, property: &Value, required: bool) -> Option<(Field, Input)> {
    if let Some(mode) = property.get("x-solidcraft-file-dialog").and_then(Value::as_str) {
        let mut simple = json!({"type":"string"});
        for key in ["title", "description"] {
            if let Some(value) = property.get(key) {
                simple[key] = value.clone();
            }
        }
        let (mut field, input) = field(key, &simple, required)?;
        field.file_dialog = Some(mode == "save");
        return Some((field, input));
    }
    let p = property.as_object()?;
    // Only keywords the dialog draws or checks before Run turns on; any other constraint
    // (`pattern`, `const`, `items`, `oneOf`, ...) would let an invalid value through.
    let font = craft_plugin::font_field(property).ok()?;
    let listed = craft_plugin::hook_choices_field(property).ok()?;
    let kind = p.get("type")?.as_str()?;
    if kind == "array" {
        return selection_field(key, p, required);
    }
    let choice = p.contains_key("enum") || p.contains_key("oneOf");
    let allowed: &[&str] = match (kind, choice) {
        ("number", false) => &["minimum", "maximum", "exclusiveMinimum", "exclusiveMaximum", "multipleOf"],
        ("integer", false) => &["minimum", "maximum", "exclusiveMinimum", "exclusiveMaximum"],
        ("boolean", false) => &[],
        // A list of values, or of `{"const": value, "title": shown}` options; not both.
        ("string", true) if p.contains_key("enum") != p.contains_key("oneOf") => &["enum", "oneOf", "minLength", "maxLength", "format"],
        ("string", false) => &["minLength", "maxLength", "format", craft_plugin::FONT_KEY, craft_plugin::HOOK_CHOICES_KEY],
        _ => return None,
    };
    const ANNOTATIONS: &[&str] = &[
        "type",
        "title",
        "description",
        "default",
        "unit",
        "x-unit",
        "units",
        "examples",
        "$comment",
        "deprecated",
        "x-solidcraft-visible-when",
        "x-solidcraft-enabled-when",
        "x-solidcraft-defaults",
        "x-solidcraft-grant",
        craft_plugin::layout::SECTION,
        craft_plugin::layout::SECTION_OPEN,
        craft_plugin::layout::UNIT_FROM,
        craft_plugin::layout::HELP,
    ];
    if p.keys().any(|k| !ANNOTATIONS.contains(&k.as_str()) && !allowed.contains(&k.as_str())) {
        return None;
    }
    // A constraint of the wrong JSON type is a schema this dialog can't check either.
    let numeric = |k: &str| p.get(k).is_none_or(|v| v.as_f64().is_some_and(f64::is_finite));
    let exclusive = |k: &str| p.get(k).is_none_or(|v| v.is_boolean() || v.as_f64().is_some_and(f64::is_finite));
    let count = |k: &str| p.get(k).is_none_or(|v| v.as_u64().is_some());
    let words = |k: &str| p.get(k).is_none_or(Value::is_string);
    if !(numeric("minimum") && numeric("maximum") && numeric("multipleOf") && exclusive("exclusiveMinimum") && exclusive("exclusiveMaximum"))
        || !(count("minLength") && count("maxLength"))
        || !(words("title") && words("description") && words("unit") && words("x-unit") && words("units") && words("format"))
    {
        return None;
    }
    let text = |k: &str| p.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
    let number = |k: &str| p.get(k).and_then(Value::as_f64).filter(|n| n.is_finite());
    let unit = text("unit").or_else(|| text("x-unit")).or_else(|| text("units"));
    let default = p.get("default");
    let mut images = Vec::new();
    let mut swatches = Vec::new();
    let mut pictures = Vec::new();
    let mut pictured = false;
    let (kind, input) = match kind {
        "number" if !choice => {
            // `exclusiveMinimum` as a number (draft 6+); a boolean beside `minimum` (draft 4).
            let (min, exclusive_min) = match (number("exclusiveMinimum"), number("minimum")) {
                (Some(e), Some(m)) if m > e => (Some(m), false),
                (Some(e), _) => (Some(e), true),
                (None, m) => (m, p.get("exclusiveMinimum") == Some(&Value::Bool(true))),
            };
            let (max, exclusive_max) = match (number("exclusiveMaximum"), number("maximum")) {
                (Some(e), Some(m)) if m < e => (Some(m), false),
                (Some(e), _) => (Some(e), true),
                (None, m) => (m, p.get("exclusiveMaximum") == Some(&Value::Bool(true))),
            };
            let step = number("multipleOf").filter(|s| *s > 0.0);
            if p.contains_key("multipleOf") && step.is_none() {
                return None;
            }
            if let (Some(lo), Some(hi)) = (min, max)
                && (lo > hi || (lo == hi && (exclusive_min || exclusive_max)))
            {
                return None;
            }
            let input = match default.and_then(Value::as_f64).filter(|n| n.is_finite()) {
                Some(n) => Input::Number(n),
                None => Input::Typed(String::new()),
            };
            (Kind::Number { min, max, exclusive_min, exclusive_max, step, unit }, input)
        }
        "integer" if !choice => {
            let (min, max) = (integer_bound(p, true)?, integer_bound(p, false)?);
            if let (Some(lo), Some(hi)) = (min, max)
                && lo > hi
            {
                return None;
            }
            let input = match default.and_then(Value::as_i64) {
                Some(n) => Input::Integer(n),
                None => Input::Typed(String::new()),
            };
            (Kind::Integer { min, max, unit }, input)
        }
        "boolean" => (Kind::Boolean, Input::Boolean(default.and_then(Value::as_bool).unwrap_or(false))),
        "string" if choice => {
            let (values, titles, listed) = choices(p)?;
            // A finite choice still obeys the string's original bounds. Directory fields keep
            // their text/picker path and grant checks rather than becoming dropdowns.
            if text("format").as_deref() == Some("directory")
                || values.iter().any(|value| {
                    let length = value.chars().count() as u64;
                    p.get("minLength").and_then(Value::as_u64).is_some_and(|min| length < min)
                        || p.get("maxLength").and_then(Value::as_u64).is_some_and(|max| length > max)
                })
            {
                return None;
            }
            images = listed;
            let named = |key: &str| -> Vec<Option<String>> {
                p.get("oneOf")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .map(|option| option.get(key).and_then(Value::as_str).map(str::to_owned))
                    .collect()
            };
            swatches = named(solidcraft_engine::plugin::swatches::KEY);
            pictures = named(solidcraft_engine::plugin::swatches::IMAGE_KEY);
            pictured = p
                .get("oneOf")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .any(|option| option.get(solidcraft_engine::plugin::swatches::IMAGE_KEY).is_some());
            let chosen = default.and_then(Value::as_str).and_then(|d| values.iter().position(|o| o == d));
            (Kind::Choice { values, titles }, Input::Choice(chosen))
        }
        "string" => {
            let length = |k: &str| p.get(k).and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok());
            let input = Input::Text(default.and_then(Value::as_str).unwrap_or_default().to_owned());
            let directory = p.get("format").and_then(Value::as_str).is_some_and(|format| format.trim() == "directory");
            (Kind::Text { min_length: length("minLength"), max_length: length("maxLength"), directory }, input)
        }
        _ => return None,
    };
    let label = text("title").unwrap_or_else(|| key.to_owned());
    Some((
        Field {
            key: key.to_owned(),
            label,
            tip: text("description"),
            hint: None,
            required,
            kind,
            font,
            listed,
            images,
            swatches,
            pictures,
            pictured,
            conditions: Default::default(),
            order: 0,
            visible: true,
            enabled: true,
            available: Vec::new(),
            edited: false,
            prefilled: false,
            file_dialog: None,
            grant_read: p.get("x-solidcraft-grant").is_some(),
            folder_chosen: false,
            controls: None,
            hook: None,
            hook_baseline: None,
            layout: Layout::default(),
            length_scale: None,
        },
        input,
    ))
}

/// An array property as a selection field: one annotated with [`SELECTION_KEY`]
/// (`{"version": 1, "accept": [...]}`, sending selection references), or one of the list inputs
/// the manifest reserves without it: `bodies` and `body_ids` take bodies and send their names;
/// `selection`, `target` and `targets` take edges, faces and bodies. `minItems` and `maxItems` are
/// the counts Run checks; `maxItems: 1` makes a pick replace the last one. `None` for any other
/// array, an annotation this host does not read, or an `items` that is not the type sent.
fn selection_field(key: &str, p: &Map<String, Value>, required: bool) -> Option<(Field, Input)> {
    const KEYWORDS: &[&str] = &[
        "type",
        "title",
        "description",
        "minItems",
        "maxItems",
        "items",
        "$comment",
        "deprecated",
        SELECTION_KEY,
        "x-solidcraft-visible-when",
        "x-solidcraft-enabled-when",
        craft_plugin::layout::SECTION,
        craft_plugin::layout::SECTION_OPEN,
        craft_plugin::layout::HELP,
    ];
    if p.keys().any(|k| !KEYWORDS.contains(&k.as_str())) {
        return None;
    }
    let (accept, names) = match p.get(SELECTION_KEY) {
        Some(annotation) => (annotated_accept(annotation)?, false),
        None => match key {
            "bodies" | "body_ids" => (crate::selection::BODIES, true),
            "selection" | "target" | "targets" => (crate::selection::EDGES | crate::selection::FACES | crate::selection::BODIES, false),
            _ => return None,
        },
    };
    // Each item is a body name or a selection reference: `items` may say so, and nothing more.
    if let Some(items) = p.get("items") {
        let items = items.as_object()?;
        if items.len() != 1 || items.get("type")?.as_str()? != if names { "string" } else { "object" } {
            return None;
        }
    }
    let count = |k: &str| match p.get(k) {
        None => Some(None),
        Some(v) => v.as_u64().and_then(|n| usize::try_from(n).ok()).map(Some),
    };
    let (min, max) = (count("minItems")?, count("maxItems")?);
    if max == Some(0) || min.zip(max).is_some_and(|(lo, hi)| lo > hi) {
        return None;
    }
    let text = |k: &str| match p.get(k) {
        None => Some(None),
        Some(v) => Some(Some(v.as_str()?.trim()).filter(|s| !s.is_empty()).map(str::to_owned)),
    };
    let (title, tip) = (text("title")?, text("description")?);
    let kind = Kind::Selection { accept, min: min.unwrap_or(0), max, names };
    Some((
        Field {
            key: key.to_owned(),
            label: title.unwrap_or_else(|| key.to_owned()),
            tip,
            hint: None,
            required,
            kind,
            font: false,
            listed: false,
            images: Vec::new(),
            swatches: Vec::new(),
            pictures: Vec::new(),
            pictured: false,
            conditions: Default::default(),
            order: 0,
            visible: true,
            enabled: true,
            available: Vec::new(),
            edited: false,
            prefilled: false,
            file_dialog: None,
            grant_read: p.get("x-solidcraft-grant").is_some(),
            folder_chosen: false,
            controls: None,
            hook: None,
            hook_baseline: None,
            layout: Layout::default(),
            length_scale: None,
        },
        Input::Selection(Vec::new()),
    ))
}

/// The pick kinds a [`SELECTION_KEY`] annotation takes: version 1, and a non-empty `accept` list
/// of [`CATEGORIES`] names. `None` for anything else, which this host cannot honour.
fn annotated_accept(annotation: &Value) -> Option<Accept> {
    let annotation = annotation.as_object()?;
    if annotation.keys().any(|k| !matches!(k.as_str(), "version" | "accept")) || annotation.get("version")?.as_u64()? != 1 {
        return None;
    }
    let list = annotation.get("accept")?.as_array()?;
    if list.is_empty() {
        return None;
    }
    list.iter().try_fold(0, |accept, category| {
        let name = category.as_str()?;
        CATEGORIES.iter().find(|(n, _)| *n == name).map(|(_, bit)| accept | bit)
    })
}

/// A choice's values and the titles shown for them, from `enum` (each value shown as it is) or
/// `oneOf` (each option exactly `{"const": value}` plus optional `title`, `description`,
/// `x-solidcraft-when` and package artwork), and the icons when every option names one.
/// `None` for an empty list, a value that is not a string, a repeated value, an image path that is
/// not text, or an option with any other keyword, which this dialog could not check.
fn choices(p: &Map<String, Value>) -> Option<(Vec<String>, Vec<String>, Vec<String>)> {
    let images: Vec<Option<String>> = match p.get("oneOf").and_then(Value::as_array) {
        Some(options) => options
            .iter()
            .map(|option| match option.get(crate::plugin_images::KEY) {
                None => Some(None),
                Some(path) => path.as_str().map(|p| Some(p.to_owned())),
            })
            .collect::<Option<_>>()?,
        None => Vec::new(),
    };
    let images: Vec<String> = images.into_iter().collect::<Option<_>>().unwrap_or_default();
    let (values, titles): (Vec<String>, Vec<String>) = match (p.get("enum"), p.get("oneOf")) {
        (Some(values), None) => values.as_array()?.iter().map(|v| v.as_str().map(|v| (v.to_owned(), v.to_owned()))).collect::<Option<Vec<_>>>()?,
        (None, Some(options)) => options
            .as_array()?
            .iter()
            .map(|option| {
                let option = option.as_object()?;
                if option.keys().any(|k| {
                    !matches!(
                        k.as_str(),
                        "const"
                            | "title"
                            | "description"
                            | "x-solidcraft-when"
                            | crate::plugin_images::KEY
                            | solidcraft_engine::plugin::swatches::KEY
                            | solidcraft_engine::plugin::swatches::IMAGE_KEY
                    )
                }) {
                    return None;
                }
                let value = option.get("const")?.as_str()?.to_owned();
                let title = match option.get("title") {
                    None => value.clone(),
                    Some(title) => Some(title.as_str()?.trim()).filter(|t| !t.is_empty()).map_or_else(|| value.clone(), str::to_owned),
                };
                Some((value, title))
            })
            .collect::<Option<Vec<_>>>()?,
        _ => return None,
    }
    .into_iter()
    .unzip();
    let distinct: std::collections::BTreeSet<&String> = values.iter().collect();
    (!values.is_empty() && distinct.len() == values.len()).then_some((values, titles, images))
}

/// The choices the dialog hook's standing reply lists for a [`Field::listed`] field: each value
/// sent and the title shown for it (the value itself when the hook gives no title). Empty when the
/// field isn't listed or the reply lists none.
fn listed_choices(field: &Field) -> Vec<(String, String)> {
    if !field.listed {
        return Vec::new();
    }
    let choices = field.hook.as_ref().and_then(|patch| patch.get("choices")).and_then(Value::as_array);
    choices
        .into_iter()
        .flatten()
        .filter_map(|choice| {
            let value = solidcraft_engine::plugin::dialog::choice_value(choice).as_str()?;
            let title = choice.get("title").and_then(Value::as_str).unwrap_or(value);
            Some((value.to_owned(), title.to_owned()))
        })
        .collect()
}

/// Whether the hook lists an empty value for this field: then an empty field shows that choice
/// as chosen, and sends it, as a declared `""` const does.
fn lists_empty(field: &Field) -> bool {
    listed_choices(field).iter().any(|(value, _)| value.is_empty())
}

/// A number typed into a field that has none yet: a length in the design's units (millimetres
/// for the plugin), else a plain number.
fn typed_number(field: &Field, text: &str) -> Option<f64> {
    match field.length_scale {
        Some(scale) => crate::prefs::parse_length_mm(text, scale),
        None => ui_kit::parse_number(text).filter(|n| n.is_finite()),
    }
}

/// A scalar's current value, including partially filled forms, for sibling conditions.
fn scalar_value(field: &Field, input: &Input) -> Option<Value> {
    match input {
        Input::Number(n) => Some(json!(n)),
        Input::Integer(n) => Some(json!(n)),
        Input::Boolean(b) => Some(json!(b)),
        Input::Text(s) if !s.is_empty() || field.prefilled || lists_empty(field) => Some(json!(s)),
        Input::Typed(s) => match field.kind {
            Kind::Integer { .. } => s.trim().parse::<i64>().ok().map(|n| json!(n)),
            _ => typed_number(field, s).map(|n| json!(n)),
        },
        Input::Choice(Some(i)) => {
            if let Kind::Choice { values, .. } = &field.kind {
                values.get(*i).map(|v| json!(v))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn default_input(field: &Field, value: &Value) -> Option<Input> {
    match &field.kind {
        Kind::Number { .. } => value.as_f64().map(Input::Number),
        Kind::Integer { .. } => value.as_i64().map(Input::Integer),
        Kind::Boolean => value.as_bool().map(Input::Boolean),
        Kind::Text { .. } => value.as_str().map(|s| Input::Text(s.to_owned())),
        Kind::Choice { values, .. } => value.as_str().and_then(|v| values.iter().position(|s| s == v)).map(|i| Input::Choice(Some(i))),
        Kind::Selection { accept, names, .. } => value
            .as_array()?
            .iter()
            .map(|value| {
                let pick = if *names { Sel::Body { name: value.as_str()?.to_owned() } } else { serde_json::from_value::<Sel>(value.clone()).ok()? };
                crate::dialogs::fits(*accept, &pick).then_some(pick)
            })
            .collect::<Option<Vec<_>>>()
            .map(Input::Selection),
    }
}

/// Controllers are evaluated first, including chains of defaults and hidden controllers.
fn refresh_conditions(fields: &mut [(Field, Input)]) -> bool {
    refresh_with_memory(fields, None)
}

fn fields_with_preview_font(fields: &[(Field, Input)], key: &str, name: &str) -> Option<Vec<(Field, Input)>> {
    let index = fields.iter().position(|(field, input)| {
        field.key == key && field.font && field.enabled && field.visible && matches!(input, Input::Text(text) if text != name)
    })?;
    let mut preview = fields.to_vec();
    let (field, input) = preview.get_mut(index)?;
    field.edited = true;
    *input = Input::Text(name.to_owned());
    refresh_conditions(&mut preview).then_some(preview)
}

/// Apply saved scalars in dependency order so choices validate against the restored controllers.
fn refresh_with_memory(fields: &mut [(Field, Input)], remembered: Option<&Value>) -> bool {
    let mut order: Vec<(usize, usize)> = fields.iter().enumerate().map(|(i, (f, _))| (f.order, i)).collect();
    order.sort_unstable();
    let raw: Map<String, Value> = fields.iter().filter_map(|(f, i)| scalar_value(f, i).map(|v| (f.key.clone(), v))).collect();
    let Ok(mut values) = visible_values(&raw, fields.iter().map(|(f, _)| (f.key.as_str(), &f.conditions))) else { return false };
    for (_, index) in order {
        let Some((field, input)) = fields.get_mut(index) else { continue };
        let controls: Map<String, Value> =
            field.conditions.dependencies().iter().filter_map(|k| values.get(k).map(|v| (k.clone(), v.clone()))).collect();
        let changed = field.controls.as_ref() != Some(&controls);
        field.visible = field.conditions.visible(&values);
        field.enabled = field.conditions.enabled(&values);
        if !field.edited
            && changed
            && field.hook.as_ref().is_none_or(|patch| !patch.contains_key("value") && !patch.contains_key("default"))
            && let Some(default) = field.conditions.default_value(&values).and_then(|v| default_input(field, v))
        {
            *input = default;
        }
        if let Kind::Choice { values: choices, .. } = &field.kind {
            let was_unavailable = field.controls.is_some() && field.available.is_empty();
            field.available = (0..choices.len()).filter(|i| field.conditions.option_available(*i, &values)).collect();
            if let Input::Choice(chosen) = input
                && !field.prefilled
                && (chosen.is_some_and(|i| !field.available.contains(&i)) || (chosen.is_none() && was_unavailable && !field.available.is_empty()))
            {
                let default = field.conditions.default_value(&values).and_then(Value::as_str).and_then(|v| choices.iter().position(|s| s == v));
                *chosen = default.filter(|i| field.available.contains(i)).or_else(|| field.available.first().copied());
            }
        }
        if let Some(value) = remembered.and_then(|saved| saved.get(&field.key))
            && within(&field.kind, value)
            && let Some(saved) = default_input(field, value)
            && !matches!(&saved, Input::Choice(Some(i)) if !field.available.contains(i))
        {
            *input = saved;
            field.edited = true;
        }
        let declared_visible = field.visible;
        if let Some(patch) = &field.hook {
            field.visible &= patch.get("visible") != Some(&Value::Bool(false));
            field.enabled &= patch.get("enabled") != Some(&Value::Bool(false));
            if let Some(choices) = patch.get("choices").and_then(Value::as_array)
                && let Kind::Choice { values, .. } = &field.kind
            {
                field.available.retain(|i| values.get(*i).is_some_and(|v| choices.iter().any(|c| c.as_str() == Some(v))));
            }
        }
        field.controls = Some(controls);
        if declared_visible {
            if let Some(value) = scalar_value(field, input) {
                values.insert(field.key.clone(), value);
            } else {
                values.remove(&field.key);
            }
        } else {
            values.remove(&field.key);
        }
    }
    true
}

/// The parameters the fields make, or why Run stays off. An optional field left empty is left out,
/// so the plugin's own default stands.
pub(crate) fn params(fields: &[(Field, Input)]) -> Result<Value, Problem> {
    let mut out = Map::new();
    for (field, input) in fields {
        if !sends_field(field) {
            continue;
        }
        let missing = || Problem::Missing(field.label.clone());
        let invalid = || Problem::Invalid(field.label.clone());
        if field.file_dialog.is_some() {
            out.insert(field.key.clone(), file_answer(input).ok_or_else(invalid)?);
            continue;
        }
        let value = match (&field.kind, input) {
            (Kind::Number { .. }, Input::Number(n)) => Some(json!(n)),
            (Kind::Integer { .. }, Input::Integer(n)) => Some(json!(n)),
            (Kind::Number { .. }, Input::Typed(text)) => match text.trim() {
                "" => None,
                t => Some(json!(typed_number(field, t).ok_or_else(invalid)?)),
            },
            (Kind::Integer { .. }, Input::Typed(text)) => match text.trim() {
                "" => None,
                t => Some(json!(t.parse::<i64>().map_err(|_| invalid())?)),
            },
            (Kind::Boolean, Input::Boolean(b)) => Some(json!(b)),
            (Kind::Choice { .. }, Input::Choice(None)) => None,
            (Kind::Choice { values, .. }, Input::Choice(Some(index))) => {
                if !field.available.contains(index) {
                    return Err(invalid());
                }
                Some(json!(values.get(*index).ok_or_else(invalid)?))
            }
            (Kind::Text { .. }, Input::Text(text)) if text.is_empty() && !field.prefilled && !lists_empty(field) => None,
            (Kind::Text { .. }, Input::Text(text)) => Some(json!(text)),
            // An optional field with nothing picked is left out; a required one is sent, empty
            // only when `minItems` allows it.
            (Kind::Selection { min, .. }, Input::Selection(picks)) if picks.is_empty() => {
                if (field.required || field.prefilled) && *min > 0 {
                    return Err(missing());
                }
                (field.required || field.prefilled).then(|| json!([]))
            }
            (Kind::Selection { min, max, names, .. }, Input::Selection(picks)) => {
                if picks.len() < *min || max.is_some_and(|m| picks.len() > m) {
                    return Err(invalid());
                }
                let items = if *names {
                    picks
                        .iter()
                        .map(|p| if let Sel::Body { name } = p { Some(json!(name)) } else { None })
                        .collect::<Option<Vec<_>>>()
                        .ok_or_else(invalid)?
                } else {
                    picks.iter().map(|p| serde_json::to_value(p).map_err(|_| invalid())).collect::<Result<Vec<_>, _>>()?
                };
                Some(Value::Array(items))
            }
            _ => return Err(invalid()),
        };
        let Some(value) = value else {
            if field.required {
                return Err(missing());
            }
            continue;
        };
        if !within(&field.kind, &value) {
            return Err(invalid());
        }
        out.insert(field.key.clone(), value);
    }
    Ok(Value::Object(out))
}

/// A hook hides presentation only; declarative visibility decides whether a value is sent.
fn sends_field(field: &Field) -> bool {
    field.visible
        || (field.hook.as_ref().is_some_and(|p| p.get("visible") == Some(&Value::Bool(false)))
            && field.controls.as_ref().is_some_and(|c| field.conditions.visible(c)))
}

/// An integer property's lowest (`lower`) or highest allowed value: `Some(None)` when it has
/// none, `None` when a bound lies outside the 64-bit integers this field holds. `minimum` with
/// the draft-4 boolean `exclusiveMinimum`, and the numeric `exclusiveMinimum`, both apply.
fn integer_bound(p: &Map<String, Value>, lower: bool) -> Option<Option<i64>> {
    let (inclusive, exclusive) = if lower { ("minimum", "exclusiveMinimum") } else { ("maximum", "exclusiveMaximum") };
    // Within i64 before any arithmetic: 2^63 is exactly representable, so `< 2^63` is exact.
    let whole = |v: f64| (v.is_finite() && (-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(&v)).then_some(v as i64);
    let past = |v: f64| if lower { whole(v.floor())?.checked_add(1) } else { whole(v.ceil())?.checked_sub(1) };
    let within = |v: f64| whole(if lower { v.ceil() } else { v.floor() });
    let mut bounds = Vec::new();
    if let Some(v) = p.get(inclusive).and_then(Value::as_f64) {
        bounds.push(if p.get(exclusive) == Some(&Value::Bool(true)) { past(v)? } else { within(v)? });
    }
    if let Some(v) = p.get(exclusive).and_then(Value::as_f64) {
        bounds.push(past(v)?);
    }
    Some(if lower { bounds.into_iter().max() } else { bounds.into_iter().min() })
}

/// Whether `value` is within the limits of `kind`.
fn within(kind: &Kind, value: &Value) -> bool {
    match kind {
        Kind::Number { min, max, exclusive_min, exclusive_max, step, .. } => {
            let Some(n) = value.as_f64() else { return false };
            let above = min.is_none_or(|m| if *exclusive_min { n > m } else { n >= m });
            let below = max.is_none_or(|m| if *exclusive_max { n < m } else { n <= m });
            let stepped = step.is_none_or(|s| ((n / s) - (n / s).round()).abs() < 1e-9);
            above && below && stepped
        }
        Kind::Integer { min, max, .. } => value.as_i64().is_some_and(|n| min.is_none_or(|m| n >= m) && max.is_none_or(|m| n <= m)),
        Kind::Text { min_length, max_length, .. } => value.as_str().is_some_and(|s| {
            let n = s.chars().count();
            min_length.is_none_or(|m| n >= m) && max_length.is_none_or(|m| n <= m)
        }),
        Kind::Boolean | Kind::Choice { .. } | Kind::Selection { .. } => true,
    }
}

/// A plugin command or importer's icon, on its ribbon button, menu rows and dialog's header: the image
/// its schema names with `x-solidcraft-icon` when the package has it and it passed the icon check
/// (`plugin_images`), else the generic plugin icon.
pub(crate) fn command_icon<'a>(plugin: &'a Listed, entry: &solidcraft_engine::plugin::Entry) -> &'a str {
    entry
        .input_schema
        .get(crate::plugin_images::KEY)
        .and_then(Value::as_str)
        .and_then(|rel| plugin.images.get(rel))
        .map_or(crate::plugin_images::GENERIC, String::as_str)
}

/// A plugin command's title: its schema title, its declared label or slot name, then the
/// existing plugin or entry name fallback. The entry id still identifies the command.
pub(crate) fn command_title(plugin: &Listed, entry: &solidcraft_engine::plugin::Entry) -> String {
    schema_text(entry, "title")
        .map(str::to_owned)
        .or_else(|| slot_label_or_name(entry, "menu"))
        .or_else(|| slot_label_or_name(entry, "ribbon"))
        .unwrap_or_else(|| standalone_ribbon_title(plugin, entry))
}

// Standalone ribbon buttons retain their existing label and hover-name fallback, with the
// schema's title before the bare entry id (#29501), so a button never shows a raw id when its
// entry has a title.
fn standalone_ribbon_title(plugin: &Listed, entry: &solidcraft_engine::plugin::Entry) -> String {
    match slot_name(entry, "menu") {
        Some(name) => name,
        None if plugin.entries.len() == 1 => plugin.name.clone(),
        None => schema_text(entry, "title").map_or_else(|| entry.name.clone(), str::to_owned),
    }
}

fn schema_text<'a>(entry: &'a solidcraft_engine::plugin::Entry, key: &str) -> Option<&'a str> {
    entry.input_schema.get(key).and_then(Value::as_str).map(str::trim).filter(|text| !text.is_empty())
}

/// The entry's own description from its schema; none without one (the plugin's description is
/// shown in Preferences › Plugins, not in its dialogs, #23388).
fn command_description<'a>(plugin: &'a Listed, name: &str) -> Option<&'a str> {
    plugin.entries.iter().find(|entry| entry.name == name).and_then(|entry| schema_text(entry, "description"))
}

/// The name of the entry's first slot of `kind` (`menu` or `ribbon`).
fn slot_name(entry: &solidcraft_engine::plugin::Entry, kind: &str) -> Option<String> {
    entry
        .slots
        .iter()
        .filter_map(|slot| serde_json::to_value(slot).ok())
        .find(|slot| slot["kind"] == kind)
        .and_then(|slot| slot["name"].as_str().map(str::trim).filter(|n| !n.is_empty()).map(str::to_owned))
}

fn slot_label_or_name(entry: &solidcraft_engine::plugin::Entry, kind: &str) -> Option<String> {
    for slot in &entry.slots {
        match slot {
            solidcraft_engine::plugin::UiSlot::Ribbon { label: Some(l), .. } if kind == "ribbon" && !l.trim().is_empty() => {
                return Some(l.trim().to_owned());
            }
            solidcraft_engine::plugin::UiSlot::Menu { label: Some(l), .. } if kind == "menu" && !l.trim().is_empty() => {
                return Some(l.trim().to_owned());
            }
            _ => {}
        }
    }
    if !entry.label.trim().is_empty() {
        return Some(entry.label.trim().to_owned());
    }
    slot_name(entry, kind).filter(|name| kind != "ribbon" || crate::plugin_slots::ribbon_name(name).is_none() && !name.eq_ignore_ascii_case("model"))
}

/// Whether this entry appears in the Model tab's Plugins group.
///
/// Existing declarations without an explicit `model_group` setting retain prior
/// inclusion behavior (they continue to appear in the Model tab Plugins group).
/// An explicit `model_group: false` (on the entry or its ribbon slot) opts out.
pub(crate) fn entry_shows_in_model_group(entry: &solidcraft_engine::plugin::Entry) -> bool {
    if let Some(explicit) = entry.model_group {
        return explicit;
    }
    for slot in &entry.slots {
        if let solidcraft_engine::plugin::UiSlot::Ribbon { model_group: Some(explicit), .. } = slot {
            return *explicit;
        }
    }
    true
}

/// Whether the Plugins menu and the Model tab's Plugins group list `entry`. An entry that only a
/// docked panel of the plugin runs (a panel helper) stays out, unless it also declares a `menu` or
/// `ribbon` slot (#22060). An entry that declares `"host_ui": false` (#30268) always stays out (the
/// manifest allows it no slots). Either remains a `<plugin>.<entry>` command for panels, scripts and MCP.
fn listed_in_menus(plugin: &Listed, entry: &solidcraft_engine::plugin::Entry) -> bool {
    entry.host_ui != Some(false)
        && (!plugin.panel_entries.contains(&entry.name) || slot_name(entry, "menu").is_some() || slot_name(entry, "ribbon").is_some())
}

/// Whether the user has `plugin` turned on in Preferences › Plugins (read live, so turning it off
/// hides it at once).
pub(crate) fn shown(app: &SolveApp, plugin: &Listed) -> bool {
    crate::plugins::enabled(app, &plugin.id)
}

/// A command or an explicitly declared menu in the ribbon's Plugins group.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RibbonButton {
    /// `plugin_entry:<plugin id>:<entry name>` or `plugin_group:<plugin id>:<index>`.
    pub(crate) id: String,
    /// The group's declared label, or the entry's `ribbon` slot name, else its [`command_title`].
    pub(crate) label: String,
    /// Its accessible name and hover text: the plugin's name, and the command's when it differs.
    pub(crate) name: String,
    /// The group's package icon, or the command's icon ([`command_icon`]).
    pub(crate) icon: String,
    /// The command's description (its schema's `description`), under its name in the tooltip.
    /// None for a group's or a screen's button.
    pub(crate) description: Option<String>,
}

/// A saved individual pin always keeps the entry accessible as its own button. Toolbar layouts
/// store namespaced command ids; accept the Model Plugins button id too.
fn individually_pinned(app: &SolveApp, plugin: &Listed, entry: &solidcraft_engine::plugin::Entry) -> bool {
    let command = format!("{}.{}", plugin.id, entry.name);
    let button = format!("{RIBBON_PREFIX}{}:{}", plugin.id, entry.name);
    app.toolbar_custom.panels.values().any(|ids| ids.iter().any(|id| *id == command || *id == button))
}

/// Explicit menus replace only their own entries. Without declarations, the menu's original
/// order, labels and individual buttons are preserved. Empty on the web build.
pub(crate) fn ribbon_buttons(app: &SolveApp) -> Vec<RibbonButton> {
    if cfg!(target_arch = "wasm32") {
        return Vec::new();
    }
    let mut buttons = Vec::new();
    for plugin in app.plugin_menu.listed.iter().filter(|p| shown(app, p)) {
        // A live-screen plugin's button opens its screen's menu (on Face, Stop).
        if let Some(spec) = &plugin.screen {
            buttons.push(RibbonButton {
                id: format!("{RIBBON_GROUP_PREFIX}{}:{SCREEN_GROUP}", plugin.id),
                label: spec.title.clone(),
                name: format!("{}: {}", plugin.name, spec.title),
                icon: crate::plugin_images::GENERIC.to_owned(),
                description: None,
            });
        }
        for (index, group) in plugin.ribbon_groups.iter().enumerate() {
            let icon = group.icon.as_ref().and_then(|path| plugin.images.get(path)).map_or(crate::plugin_images::GENERIC, String::as_str);
            buttons.push(RibbonButton {
                id: format!("{RIBBON_GROUP_PREFIX}{}:{index}", plugin.id),
                label: group.label.trim().to_owned(),
                name: format!("{}: {}", plugin.name, group.label.trim()),
                icon: icon.to_owned(),
                description: None,
            });
        }
        for entry in &plugin.entries {
            let grouped = plugin.ribbon_groups.iter().any(|group| group.entries.contains(&entry.name));
            if entry.host_ui == Some(false) {
                continue;
            }
            if (grouped || !entry_shows_in_model_group(entry) || !listed_in_menus(plugin, entry)) && !individually_pinned(app, plugin, entry) {
                continue;
            }
            let title = standalone_ribbon_title(plugin, entry);
            let name = if title == plugin.name { title.clone() } else { format!("{}: {title}", plugin.name) };
            buttons.push(RibbonButton {
                id: format!("{RIBBON_PREFIX}{}:{}", plugin.id, entry.name),
                label: slot_label_or_name(entry, "ribbon").unwrap_or(title),
                name,
                icon: command_icon(plugin, entry).to_owned(),
                description: schema_text(entry, "description").map(str::to_owned),
            });
        }
    }
    buttons
}

/// Resolve a group id against the current inventory, so removed or disabled plugins cannot open.
fn ribbon_group<'a>(app: &'a SolveApp, id: &str) -> Option<(usize, &'a solidcraft_engine::plugin::RibbonGroup)> {
    let (plugin, index) = id.strip_prefix(RIBBON_GROUP_PREFIX)?.split_once(':')?;
    let index = index.parse::<usize>().ok()?;
    let (p, plugin) = app.plugin_menu.listed.iter().enumerate().find(|(_, p)| p.id == plugin && shown(app, p))?;
    Some((p, plugin.ribbon_groups.get(index)?))
}

/// The group id suffix of a live-screen plugin's ribbon button.
const SCREEN_GROUP: &str = "screen";

/// The listed plugin a live-screen group button `id` opens, if it is still there and shown.
fn screen_group(app: &SolveApp, id: &str) -> Option<usize> {
    let (plugin, group) = id.strip_prefix(RIBBON_GROUP_PREFIX)?.split_once(':')?;
    (group == SCREEN_GROUP).then_some(())?;
    app.plugin_menu.listed.iter().position(|p| p.id == plugin && p.screen.is_some() && shown(app, p))
}

/// The group's rows reuse the Plugins menu actions and dialog path, in declared order.
fn ribbon_group_rows(app: &SolveApp, id: &str) -> Vec<crate::ui_kit::Item> {
    if let Some(p) = screen_group(app, id)
        && let Some(plugin) = app.plugin_menu.listed.get(p)
        && let Some(spec) = &plugin.screen
    {
        return crate::plugin_screens::menu_rows(app, p, spec, &plugin.id);
    }
    let Some((p, group)) = ribbon_group(app, id) else { return Vec::new() };
    let Some(plugin) = app.plugin_menu.listed.get(p) else { return Vec::new() };
    group_rows(group, |name| {
        let (e, entry) = plugin.entries.iter().enumerate().find(|(_, entry)| entry.name == *name)?;
        let mut item = crate::ui_kit::Item::action(&format!("entry:{p}:{e}"), &command_title(plugin, entry), command_icon(plugin, entry));
        item.tip = schema_text(entry, "description").map(str::to_owned);
        Some(item)
    })
}

/// A group's rows in declared order, `row` making each entry's (None leaves the entry out). A
/// declared separator is drawn only between two rows that are shown, so leaving entries out never
/// leaves a line first, last or doubled.
fn group_rows(group: &solidcraft_engine::plugin::RibbonGroup, row: impl Fn(&String) -> Option<crate::ui_kit::Item>) -> Vec<crate::ui_kit::Item> {
    let mut rows: Vec<crate::ui_kit::Item> = Vec::new();
    let mut separate = false;
    for name in &group.entries {
        if name == solidcraft_engine::plugin::RibbonGroup::SEPARATOR {
            separate = !rows.is_empty();
        } else if let Some(item) = row(name) {
            if std::mem::take(&mut separate) {
                rows.push(crate::ui_kit::Item::sep());
            }
            rows.push(item);
        }
    }
    rows
}

/// Clicking either half of a declared group button opens only that group's menu, below it.
pub(crate) fn toggle_ribbon_group(app: &mut SolveApp, ctx: &egui::Context, id: &str, rect: egui::Rect) -> bool {
    if !id.starts_with(RIBBON_GROUP_PREFIX) {
        return false;
    }
    if ribbon_group(app, id).is_none() && screen_group(app, id).is_none() {
        return true;
    }
    let state = &mut app.plugin_menu;
    state.open = !state.open || state.ribbon_group.as_deref() != Some(id);
    state.ribbon_group = Some(id.to_owned());
    state.ribbon_group_anchor = Some(rect);
    state.opened_pass = ctx.cumulative_pass_nr();
    state.x = rect.left();
    state.y = Some(rect.bottom());
    ctx.data_mut(|d| {
        d.insert_temp(egui::Id::unique("sc_file_menu"), false);
        d.remove::<egui::Id>(egui::Id::unique("sc_panel_open"));
    });
    true
}

/// Read the installed plugins now when no discovery has listed them since they last changed. For
/// a plugin's own request (a form to open): never from a frame, which waits for the discovery.
pub(crate) fn ensure_listed(app: &mut SolveApp) {
    if !app.plugin_menu.loaded && !cfg!(target_arch = "wasm32") {
        refresh(app);
    }
}

/// Open the dialog of the ribbon button `id` (`plugin_entry:<plugin id>:<entry name>`). Returns
/// whether `id` was a plugin command's.
pub(crate) fn choose_ribbon(app: &mut SolveApp, id: &str) -> bool {
    let Some((plugin, entry)) = id.strip_prefix(RIBBON_PREFIX).and_then(|rest| rest.split_once(':')) else { return false };
    let found = app.plugin_menu.listed.iter().enumerate().find(|(_, p)| p.id == plugin).and_then(|(p, listed)| {
        let e = listed.entries.iter().position(|e| e.name == entry)?;
        Some((p, e))
    });
    if let Some((p, e)) = found {
        open_entry(app, p, e);
    }
    true
}

/// The command groups `plugin` asks for that the user has not granted.
pub(crate) fn missing_groups(app: &SolveApp, plugin: &Listed) -> Vec<String> {
    let granted = app.session.plugin_state.grants.get(&plugin.id);
    plugin.groups.iter().filter(|g| granted.is_none_or(|grants| !grants.command_groups.contains(*g))).cloned().collect()
}

/// The plugins installed in `dir` and those inspected this session, by name. Reading a package
/// runs none of its code.
pub(crate) fn list(app: &SolveApp, dir: Option<&Path>) -> Vec<Listed> {
    let (mut listed, _) = crate::plugins::inventory(dir, app.session.plugin_state.packages.values());
    for plugin in &mut listed {
        plugin.disabled = !crate::plugins::enabled(app, &plugin.id);
    }
    listed
}

/// The menu's rows: Install plugin…, Last import report…, a separator, then each plugin's entries.
pub(crate) fn rows(app: &SolveApp) -> Vec<crate::ui_kit::Item> {
    use crate::ui_kit::Item;
    let mut rows = vec![
        Item::action(INSTALL, tr!(app, "ui.plugin_menu_install"), ""),
        Item::action(LAST_REPORT, tr!(app, "ui.plugin_menu_last_report"), "").on_if(app.import_report.is_some()),
        Item::sep(),
    ];
    if app.plugin_menu.listed.iter().all(|plugin| plugin.entries.is_empty() && plugin.screen.is_none()) {
        rows.push(Item::action("empty", tr!(app, "ui.plugin_menu_empty"), "").on_if(false));
    } else if !app.plugin_menu.listed.iter().any(|p| shown(app, p)) {
        rows.push(Item::action("empty", tr!(app, "ui.plugin_menu_all_off"), "").on_if(false));
    }
    // A plugin turned off in Preferences › Plugins is left out; the others keep their index.
    // Entries only a docked panel runs are left out (`listed_in_menus`), and so is a plugin that
    // has no other entry.
    // A live-screen plugin (`screen@0.1`) has no entries: its rows start and stop its screen.
    for (p, plugin) in app.plugin_menu.listed.iter().enumerate().filter(|(_, p)| shown(app, p)) {
        if let Some(spec) = &plugin.screen {
            rows.push(Item::submenu(&format!("plugin:{p}"), &plugin.name, "", crate::plugin_screens::menu_rows(app, p, spec, &plugin.id)));
        }
    }
    for (p, plugin) in app.plugin_menu.listed.iter().enumerate().filter(|(_, p)| shown(app, p) && !p.entries.is_empty()) {
        let row = |e: usize, entry: &solidcraft_engine::plugin::Entry| {
            // Keep the menu's unillustrated rows for entries without an annotation.
            let icon = if entry.input_schema.get(crate::plugin_images::KEY).is_some() { command_icon(plugin, entry) } else { "" };
            let mut item = Item::action(&format!("entry:{p}:{e}"), &format!("{}…", command_title(plugin, entry)), icon);
            // the command's description, as the ribbon's tooltip shows it
            item.tip = schema_text(entry, "description").map(str::to_owned);
            item
        };
        // Like the ribbon, the declared groups come first, each a nested submenu named after the
        // group with its entries in the group's order; entries in no group follow, flat.
        let mut entries: Vec<Item> = Vec::new();
        for (g, group) in plugin.ribbon_groups.iter().enumerate() {
            let children: Vec<Item> = group_rows(group, |name| {
                let (e, entry) = plugin.entries.iter().enumerate().find(|(_, entry)| entry.name == *name)?;
                listed_in_menus(plugin, entry).then(|| row(e, entry))
            });
            if !children.is_empty() {
                entries.push(Item::submenu(&format!("plugin:{p}:group:{g}"), group.label.trim(), "", children));
            }
        }
        entries.extend(
            plugin
                .entries
                .iter()
                .enumerate()
                .filter(|(_, entry)| !plugin.ribbon_groups.iter().any(|group| group.entries.contains(&entry.name)))
                .filter(|(_, entry)| listed_in_menus(plugin, entry))
                .map(|(e, entry)| row(e, entry)),
        );
        if entries.is_empty() {
            continue;
        }
        match <[Item; 1]>::try_from(entries) {
            Ok([one]) if one.children.is_empty() => rows.push(one),
            Ok([one]) => rows.push(Item::submenu(&format!("plugin:{p}"), &plugin.name, "", vec![one])),
            Err(entries) => rows.push(Item::submenu(&format!("plugin:{p}"), &plugin.name, "", entries)),
        }
    }
    rows
}

/// The Model ribbon menu preserves the ordinary Plugins entries and adds a
/// shared secondary pin toggle to each eligible individual ribbon command.
pub(crate) fn ribbon_pin_rows(app: &SolveApp) -> Vec<ui_kit::Item> {
    let buttons = ribbon_buttons(app);
    fn add_pins(app: &SolveApp, buttons: &[RibbonButton], items: &mut [ui_kit::Item]) {
        for item in items {
            if let Some((p, e)) = item
                .id
                .strip_prefix("entry:")
                .and_then(|id| id.split_once(':'))
                .and_then(|(p, e)| Some((p.parse::<usize>().ok()?, e.parse::<usize>().ok()?)))
                && let Some(plugin) = app.plugin_menu.listed.get(p)
                && let Some(entry) = plugin.entries.get(e)
            {
                let id = format!("{RIBBON_PREFIX}{}:{}", plugin.id, entry.name);
                if buttons.iter().any(|button| button.id == id) {
                    let pinned = app.toolbar_custom.plugin_pinned(&id);
                    let label = if pinned { tr!(app, "ui.removeFromToolbar") } else { tr!(app, "ui.pinToToolbar") };
                    let mut pin = ui_kit::Item::action(&format!("plugin_pin:{id}"), label, if pinned { "status_pin" } else { "plus" })
                        .checked(pinned)
                        .keep_open(true);
                    pin.tip = Some(label.to_owned());
                    item.secondary = Some(Box::new(pin));
                }
            }
            add_pins(app, buttons, &mut item.children);
        }
    }
    let mut items = rows(app);
    add_pins(app, &buttons, &mut items);
    items
}

/// Dispatch a pin without running its plugin command. Recheck that the
/// command is still eligible (the plugin may have changed while open).
pub(crate) fn choose_pin(app: &mut SolveApp, id: &str) -> bool {
    let Some(command) = id.strip_prefix("plugin_pin:") else { return false };
    if ribbon_buttons(app).iter().any(|b| b.id == command && b.id.starts_with(RIBBON_PREFIX)) {
        app.toolbar_custom.toggle_plugin_pin(command);
    }
    true
}

/// The Plugins button was clicked at `rect`: open the menu (reading the installed plugins), or
/// close it.
pub(crate) fn toggle(app: &mut SolveApp, ctx: &egui::Context, rect: egui::Rect) {
    let state = &mut app.plugin_menu;
    state.open = !state.open || state.ribbon_group.is_some();
    state.ribbon_group = None;
    state.ribbon_group_anchor = None;
    state.opened_pass = ctx.cumulative_pass_nr();
    state.x = rect.left();
    state.y = None;
    if state.open {
        // One menu at a time: File closes.
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique("sc_file_menu"), false));
        refresh(app);
    }
}

/// The ribbon's Plugins group label at `rect` was clicked: open the Plugins menu below it, or
/// close it.
pub(crate) fn toggle_below(app: &mut SolveApp, ctx: &egui::Context, rect: egui::Rect) {
    toggle(app, ctx, rect);
    app.plugin_menu.y = Some(rect.bottom());
}

/// Read the installed plugins again, as the menu shows them when it opens.
pub(crate) fn refresh(app: &mut SolveApp) {
    solidcraft_engine::plugin::sync_panels(&mut app.session);
    app.plugin_menu.listed = list(app, app.session.plugin_state.plugins_dir().as_deref());
    app.plugin_menu.loaded = true;
}

#[cfg(not(target_arch = "wasm32"))]
/// Take a background discovery's plugins as the listed ones. No file is read here but the panel
/// declarations of the plugins that have panels, and only when the installed plugins changed.
pub(crate) fn adopt(app: &mut SolveApp, plugins: &[Listed]) {
    solidcraft_engine::plugin::sync_panels(&mut app.session);
    let mut listed = plugins.to_vec();
    for plugin in &mut listed {
        plugin.disabled = !crate::plugins::enabled(app, &plugin.id);
    }
    app.plugin_menu.listed = listed;
    app.plugin_menu.loaded = true;
}

/// Run the Plugins menu's row `id` (from the menu or the File submenu).
pub(crate) fn choose(app: &mut SolveApp, id: &str) {
    if crate::plugin_screens::choose(app, id) {
        return;
    }
    if id == INSTALL {
        install_plugin_action(app);
        return;
    }
    if id == LAST_REPORT {
        crate::import_report::reopen(app);
        return;
    }
    let mut parts = id.strip_prefix("entry:").into_iter().flat_map(|rest| rest.split(':')).map(str::parse::<usize>);
    if let (Some(Ok(p)), Some(Ok(e))) = (parts.next(), parts.next()) {
        open_entry(app, p, e);
    }
}

/// Draw the menu while it is open.
pub(crate) fn menu(app: &mut SolveApp, ctx: &egui::Context) {
    if !app.plugin_menu.open {
        return;
    }
    let rows = match &app.plugin_menu.ribbon_group {
        Some(id) => ribbon_group_rows(app, id),
        None if app.plugin_menu.y.is_some() => ribbon_pin_rows(app),
        None => rows(app),
    };
    if rows.is_empty() {
        app.plugin_menu.open = false;
        return;
    }
    let at = egui::pos2(app.plugin_menu.x, app.plugin_menu.y.unwrap_or(crate::app_bar::HEIGHT));
    let over_group_button =
        app.plugin_menu.ribbon_group_anchor.is_some_and(|rect| ctx.input(|i| i.pointer.hover_pos().is_some_and(|p| rect.contains(p))));
    let just_opened = app.plugin_menu.opened_pass == ctx.cumulative_pass_nr() || over_group_button;
    let out = crate::ui_kit::Menu::popup(ctx, egui::Id::unique("sc_plugins_area"), crate::ui_kit::MenuAnchor::Point(at), &rows, just_opened);
    if out.close {
        app.plugin_menu.open = false;
    }
    if let Some(picked) = out.picked
        && !choose_pin(app, &picked.id)
    {
        choose(app, &picked.id);
    }
}

/// Install plugin…: pick a plugin `.zip`, review what it asks for, then install it.
pub(crate) fn install_plugin_action(app: &mut SolveApp) {
    crate::plugin_install::start(app);
}

/// Bounds also apply to hand-edited preferences and control-channel writes.
pub(crate) fn valid_saved_options(entry: &str, value: &Value) -> bool {
    !entry.is_empty()
        && entry.len() <= 128
        && value.as_object().is_some_and(|options| options.len() <= 1024)
        && serde_json::to_vec(value).is_ok_and(|bytes| bytes.len() <= 64 * 1024)
}

/// What one importer entry keeps between runs, in `plugin_importer_options`: its own
/// **Remember these options** choice and the values of its last run. Bookkeeping, never design data.
///
/// Stored as `{"remember": bool, "values": {..}}`. A plain option map, as the first version of this
/// preference stored it, still loads: its values are kept and remembering stays off.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct ImporterMemory {
    /// The entry's dialog starts from `values`, and File > Open and drop show that dialog.
    pub remember: bool,
    /// The options of the last import started with remembering on.
    pub values: Value,
}

impl ImporterMemory {
    pub fn new(values: Value, remember: bool) -> Self {
        Self { remember, values }
    }
}

impl<'de> serde::Deserialize<'de> for ImporterMemory {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = <Value as serde::Deserialize>::deserialize(deserializer)?;
        if let Some(map) = value.as_object()
            && map.len() == 2
            && let Some(remember) = map.get("remember").and_then(Value::as_bool)
            && let Some(values) = map.get("values").filter(|values| values.is_object())
        {
            return Ok(Self { remember, values: values.clone() });
        }
        Ok(Self { remember: false, values: value })
    }
}

/// The values an entry's dialog starts from: only when that entry's own checkbox was left on.
fn remembered<'a>(app: &'a SolveApp, plugin: &str, entry: &str) -> Option<&'a Value> {
    app.preferences.plugin_importer_options.get(plugin)?.get(entry).filter(|memory| memory.remember).map(|memory| &memory.values)
}

/// Bookkeeping changes only when a user starts an import, never on edits, previews or Cancel.
/// With the dialog's checkbox on the entry keeps these values; with it off the entry forgets them.
fn remember_options(app: &mut SolveApp, plugin: &str, entry: &str, options: &Value, remember: bool) {
    let mut options = options.clone();
    if let Some(declared) = app
        .plugin_menu
        .listed
        .iter()
        .find(|listed| listed.id == plugin)
        .and_then(|listed| listed.entries.iter().find(|declared| declared.name == entry))
        && let Ok(fields) = craft_plugin::file_dialog_fields(&declared.input_schema)
        && let Some(object) = options.as_object_mut()
    {
        for name in fields.keys() {
            object.remove(name);
        }
    }
    let options = &options;
    let saved = &mut app.preferences.plugin_importer_options;
    if !remember {
        if let Some(entries) = saved.get_mut(plugin) {
            entries.remove(entry);
            if entries.is_empty() {
                saved.remove(plugin);
            }
        }
        return;
    }
    if !valid_saved_options(entry, options) || (!saved.contains_key(plugin) && saved.len() >= crate::plugins::MAX_DISABLED) {
        return;
    }
    let entries = saved.entry(plugin.to_owned()).or_default();
    if entries.contains_key(entry) || entries.len() < crate::plugins::MAX_DISABLED {
        entries.insert(entry.to_owned(), ImporterMemory::new(options.clone(), true));
    }
}

/// Removal is irreversible bookkeeping even while Preferences has an older snapshot.
pub(crate) fn forget_options(app: &mut SolveApp, plugin: &str) {
    app.preferences.plugin_importer_options.remove(plugin);
    app.plugin_menu.dialogs.retain(|dialog| dialog.plugin.id != plugin);
}

/// A paused dialog cannot be cancelled from its window. Release it and its
/// picks when the owning tab closes, even if another design is active.
pub(crate) fn document_closing(menu: &mut State, session: u64) {
    // Only a paused picker belongs to this cleanup. Other dialogs keep their runs and replies.
    menu.dialogs.retain(|dialog| dialog.session != session || dialog.sketch_faces.is_none());
}

/// The dialog of one plugin entry.
pub(crate) struct EntryDialog {
    /// Names this dialog's window and its runs; no other open dialog has it.
    pub(crate) id: u64,
    pub(crate) plugin: Listed,
    /// The session (design tab) the dialog was opened on: Run acts on that design only.
    pub(crate) session: u64,
    pub(crate) entry: String,
    pub(crate) label: String,
    submit_label: Option<String>,
    /// The command's icon ([`command_icon`]), in the window's header.
    pub(crate) icon: String,
    pub(crate) read: bool,
    /// A long job: never previewed, since a preview would run it whole on every change.
    pub(crate) job: bool,
    /// The entry's schema says `"x-solidcraft-preview": false`: its result is not in the design,
    /// so the dialog has no Preview box and runs nothing until Run.
    pub(crate) no_preview: bool,
    font_preview: Option<(String, String)>,
    /// The fields, or `None` when the schema needs the agent or the CLI.
    pub(crate) fields: Option<Vec<(Field, Input)>>,
    pub(crate) running: Option<Running>,
    hook: Option<HookState>,
    /// Run was pressed while the dialog hook's values for the form were still to come: it runs
    /// once they are in ([`run_settled`]).
    run_when_settled: bool,
    /// The [`Self::error`] already scrolled into view: a long form can hide the line it is on.
    error_seen: Option<String>,
    pub(crate) error: Option<String>,
    /// A read entry's result, as indented JSON.
    pub(crate) result: Option<String>,
    /// An importer's extensions, used by the initial picker and Change file.
    pub(crate) opens: Option<Vec<String>>,
    /// The importer's **Remember these options** checkbox: Run keeps the values for next time.
    pub(crate) remember: bool,
    /// The selected path stays host-side. A replacement invalidates all earlier hook work.
    pub(crate) source: Option<String>,
    /// The authority of the caller that supplied the file, retained across normal UI frames.
    pub(crate) source_scope: Option<solidcraft_engine::io::vfs::PathScope>,
    pub(crate) file: Option<solidcraft_engine::plugin::dialog::FileFacts>,
    pub(crate) file_generation: u64,
    file_job: Option<FileJob>,
    file_failed: bool,
    has_hook: bool,
    hook_values: Option<Value>,
    /// An export slot's extensions: its button chooses where to save, then exports the design
    /// with these options.
    pub(crate) writes: Option<Vec<String>>,
    /// A multi-file exporter offers a folder and the original zip.
    pub(crate) files_output: bool,
    pub(crate) zip_target: bool,
    /// The folder export's **Replace files** checkbox: the request carries `overwrite: true`.
    pub(crate) replace_existing: bool,
    /// The design the selection fields' picks were made on. A change to it (an edit, an undo, an
    /// update) clears them: a reference into an older model never stands for another item.
    pub(crate) picked_on: Option<Arc<solidcraft_engine::doc::Document>>,
    /// While drawing a new sketch, this dialog waits for its picked faces to be checked.
    sketch_faces: Option<SketchFaces>,
    /// The picks were cleared because the design changed: the dialog says so until the next pick.
    pub(crate) picks_cleared: bool,
    /// The dialog's Preview box: the host draws what Run would change while the fields are filled.
    pub(crate) preview: bool,
    /// The entry has no settings and its schema says `"x-solidcraft-dialog": false`: its button ran
    /// it straight away, and this dialog is never drawn. Its reply is taken as a panel action's
    /// is: a failure goes to the status bar and the dialog closes either way.
    pub(crate) quiet: bool,
    pub(crate) form_guard: Option<solidcraft_engine::schema::plugin::FormGuard>,
    pub(crate) changed: bool,
    /// A stale Apply finished revalidation; only then ask the person to Apply again.
    revalidated: bool,
    /// Field keys in the current viewport picker, independent of changes to raw inputs.
    picker_fields: Vec<String>,
    /// Usable selection fields at the last draw, so only a new availability starts picking.
    available_pick_fields: Vec<String>,
    /// The viewport selection already filled a field, or an explicit form supplied its values.
    selection_used: bool,
    prefill_extra: Option<Value>,
    validation: std::sync::Mutex<Validation>,
    preview_validation: std::sync::Mutex<Validation>,
    #[cfg(test)]
    validation_gate: Option<Arc<std::sync::Mutex<std::sync::mpsc::Receiver<()>>>>,
    /// Its first result has been shown: later previews leave the user's camera alone.
    preview_drawn: bool,
}

struct FileJob {
    generation: u64,
    reply: std::sync::mpsc::Receiver<Result<solidcraft_engine::plugin::ImportDialog, String>>,
}

/// One bounded worker per dialog; generations invalidate replies before any field is touched.
type HookReply = Result<solidcraft_engine::plugin::dialog::Update, String>;
type PendingHook = (u64, std::sync::mpsc::Receiver<HookReply>);

struct HookState {
    schema: Value,
    generation: u64,
    observed: Vec<Input>,
    document: Arc<solidcraft_engine::doc::Document>,
    changed_at: f64,
    submitted: Option<u64>,
    pending: Option<PendingHook>,
    note: bool,
    /// Run was refused once because the hook failed, with a message: the next press runs with the
    /// values shown. An answer resets it.
    told: bool,
}

/// Untouched fields send their value from before the hook, so the hook sees the same inputs while
/// its last reply stays on screen.
fn hook_values(fields: &[(Field, Input)]) -> Value {
    let mut values = Map::new();
    for (field, input) in fields {
        let input = field.hook_baseline.as_ref().filter(|_| !field.edited).unwrap_or(input);
        if let Some(value) = scalar_value(field, input) {
            values.insert(field.key.clone(), value);
        } else if matches!(input, Input::Selection(_)) {
            let mut field = field.clone();
            field.required = false;
            // The shown visibility may come from a hook value; the engine drops what the sent
            // controllers hide.
            field.visible = true;
            if let Ok(value) = params(&[(field, input.clone())])
                && let Some(object) = value.as_object()
            {
                values.extend(object.clone());
            }
        }
    }
    Value::Object(values)
}

fn apply_hook_reply(dialog: &mut EntryDialog, generation: u64, update: solidcraft_engine::plugin::dialog::Update) -> bool {
    let Some(hook) = &mut dialog.hook else { return false };
    if generation != hook.generation {
        return false;
    }
    let Some(fields) = &mut dialog.fields else { return false };
    hook.note = update.warning.is_some();
    hook.told &= hook.note;
    hook.submitted = Some(generation);
    for (field, input) in fields.iter_mut() {
        field.hook = update.fields.get(&field.key).cloned();
        // The hint is the reply's own line under the field; the description stays the tooltip.
        field.hint =
            field.hook.as_ref().and_then(|f| f.get("hint")).and_then(Value::as_str).map(str::trim).filter(|h| !h.is_empty()).map(str::to_owned);
        if field.edited {
            continue;
        }
        // An equal value leaves the field as it is; only a value the reply drops goes back.
        match field
            .hook
            .as_ref()
            .filter(|f| f.contains_key("value") || f.contains_key("default"))
            .and_then(|_| update.values.get(&field.key))
            .and_then(|v| default_input(field, v))
        {
            Some(value) => {
                field.hook_baseline.get_or_insert_with(|| input.clone());
                *input = value;
            }
            None => {
                if let Some(baseline) = field.hook_baseline.take() {
                    *input = baseline;
                    // Let refresh_conditions apply a conditional default that the hook value held back.
                    field.controls = None;
                }
            }
        }
    }
    refresh_conditions(fields);
    hook.observed = fields.iter().map(|(_, i)| i.clone()).collect();
    true
}

/// Polling never waits. The command worker owns package I/O, Wasm compilation and execution.
fn poll_hooks(app: &mut SolveApp, ctx: &egui::Context) {
    let now = crate::now_ms();
    for dialog in &mut app.plugin_menu.dialogs {
        if dialog.sketch_faces.is_some() {
            continue;
        }
        let Some(hook) = &mut dialog.hook else { continue };
        let Some(fields) = &mut dialog.fields else { continue };
        let values: Vec<Input> = fields.iter().map(|(_, i)| i.clone()).collect();
        let document_changed = dialog.session == app.session.uid && !Arc::ptr_eq(&hook.document, &app.session.doc);
        if values != hook.observed || document_changed {
            hook.document = app.session.doc.clone();
            hook.generation = hook.generation.wrapping_add(1);
            hook.changed_at = now;
            hook.observed = values;
            hook.note = false;
            // A value change keeps the last reply on screen until the next one replaces it.
            for (field, input) in fields.iter_mut().filter(|_| document_changed) {
                field.hook = None;
                field.controls = None;
                if let Some(baseline) = field.hook_baseline.take()
                    && !field.edited
                    && !(document_changed && matches!(&baseline, Input::Selection(_)))
                {
                    *input = baseline;
                }
                field.hint = None;
            }
            refresh_conditions(fields);
            hook.observed = fields.iter().map(|(_, i)| i.clone()).collect();
        }
        let completed = hook.pending.as_ref().and_then(|(generation, reply)| match reply.try_recv() {
            Ok(reply) => Some((*generation, reply)),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Some((*generation, Err(String::new()))),
        });
        if let Some((generation, reply)) = completed {
            hook.pending = None;
            match reply {
                Ok(update) => {
                    if apply_hook_reply(dialog, generation, update) {
                        dialog.picked_on = dialog.hook.as_ref().map(|hook| hook.document.clone());
                        if let Some(picker) = app
                            .dialog
                            .as_mut()
                            .filter(|picker| matches!(picker.kind, crate::dialogs::Kind::PluginPick { dialog:id } if id == dialog.id))
                        {
                            picker.inputs = dialog.selection_inputs();
                        }
                    }
                }
                Err(_) => {
                    if let Some(hook) = &mut dialog.hook
                        && generation == hook.generation
                    {
                        hook.note = true;
                    }
                }
            }
        }
        let Some(hook) = &mut dialog.hook else { continue };
        if hook.pending.is_some()
            || hook.submitted == Some(hook.generation)
            || dialog.file_job.is_some()
            || (dialog.source.is_some() && (dialog.file.is_none() || dialog.file_failed))
        {
            if dialog.source.is_some() && dialog.file.is_none() && !dialog.file_failed {
                ctx.request_repaint_after(std::time::Duration::from_millis(25));
            }
            continue;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(25));
        if now - hook.changed_at < 120.0 || dialog.session != app.session.uid {
            continue;
        }
        let Some(fields) = &dialog.fields else { continue };
        let protected = fields.iter().filter(|(f, _)| f.edited).map(|(f, _)| f.key.clone()).collect();
        let values = hook_values(fields);
        let session = app.session.scratch();
        let plugin = dialog.plugin.clone();
        let entry = dialog.entry.clone();
        let generation = hook.generation;
        let schema = hook.schema.clone();
        hook.submitted = Some(generation);
        hook.pending = crate::control_job::spawn(None, Default::default(), move || {
            let result = (|| {
                let mut package =
                    solidcraft_engine::plugin::with_installed(&session, &plugin.path, || solidcraft_engine::plugin::read_package(&plugin.path))?;
                if package.approval != plugin.approval {
                    return Err(solidcraft_engine::EngineError::Other("plugin approval changed".into()));
                }
                // File facts are already bound by the host's importer worker. The guest sees
                // values only, and its patches are checked against those same constraints.
                if let Some(declared) = package.manifest.runtime.as_mut().and_then(|r| r.entries.iter_mut().find(|e| e.name == entry)) {
                    declared.input_schema = schema;
                }
                solidcraft_engine::plugin::update_dialog(&session, &package, &entry, &values, &protected, false)
            })();
            result.map_err(|e| e.to_string())
        })
        .map(|reply| (generation, reply));
        if hook.pending.is_none() {
            hook.note = true;
        }
    }
}

/// A run waiting for its reply.
pub(crate) struct Running {
    request: Value,
    retried: bool,
    consent: Option<solidcraft_engine::plugin::folders::DialogFolders>,
    serial: u64,
    reply: std::sync::mpsc::Receiver<Value>,
    ticket: std::sync::Arc<solidcraft_control::Ticket>,
    /// A successful reply waits here while another design tab is active.
    received: Option<Value>,
    /// The design copied by the worker at dispatch, then the one the run left once its result is in
    /// ([`run_landed`]). Retained with any deferred reply.
    source_guard: Option<solidcraft_engine::schema::plugin::FormGuard>,
}

/// Open the dialog of entry `e` of listed plugin `p`, as its button or menu item does. An entry
/// with no settings whose schema says `"x-solidcraft-dialog": false` runs straight away instead.
pub(crate) fn open_entry(app: &mut SolveApp, p: usize, e: usize) {
    open_entry_as(app, p, e, true);
}

/// `pressed`: the person pressed the entry's button, so an entry that opts out of its dialog runs.
/// A form a plugin or script asks to open always opens.
fn open_entry_as(app: &mut SolveApp, p: usize, e: usize, pressed: bool) {
    let Some(plugin) = app.plugin_menu.listed.get(p).cloned() else { return };
    let Some(entry) = plugin.entries.get(e) else { return };
    if !shown(app, &plugin) {
        return;
    }
    if entry.kind == solidcraft_engine::plugin::EntryKind::Importer && entry.file_first {
        pick_entry_file(app, &plugin, &entry.name, None);
        return;
    }
    open_entry_at(app, p, e, None, pressed);
}

fn pick_entry_file(app: &mut SolveApp, plugin: &Listed, entry_name: &str, dialog: Option<u64>) {
    let Some(entry) = plugin.entries.iter().find(|e| e.name == entry_name) else { return };
    let extensions = entry.extensions.clone();
    let (plugin_id, entry_name, session) = (plugin.id.clone(), entry.name.clone(), app.session.uid);
    let extensions: Vec<&str> = extensions.iter().map(String::as_str).collect();
    app.pick_open_for(&extensions, move |app, path| {
        let Some(path) = path else { return };
        if app.session.uid != session {
            return;
        }
        if let Some(id) = dialog {
            select_file(app, id, path);
            return;
        }
        let Some(p) = app.plugin_menu.listed.iter().position(|p| p.id == plugin_id) else { return };
        let Some(e) = app.plugin_menu.listed.get(p).and_then(|p| p.entries.iter().position(|e| e.name == entry_name)) else { return };
        open_entry_at(app, p, e, Some(path), false);
    });
}

/// The entry's form on the design shown already holds a file that is not `path`.
fn holds_other_file(app: &SolveApp, plugin: &str, entry: &str, path: &str) -> bool {
    app.plugin_menu
        .dialogs
        .iter()
        .any(|d| d.plugin.id == plugin && d.entry == entry && d.session == app.session.uid && d.source.as_deref().is_some_and(|s| s != path))
}

/// An importer's form on the design shown waits with its file: the design must not be replaced
/// under it, which would drop the form and the file unsaid.
pub(crate) fn form_waits_with_file(app: &SolveApp) -> bool {
    app.plugin_menu.dialogs.iter().any(|d| d.session == app.session.uid && d.source.is_some())
}

/// File › Open and drops arrive here with a path. Programmatic requests bypass this UI route.
pub(crate) fn offer_import(app: &mut SolveApp, path: &str) -> bool {
    if !solidcraft_engine::cmd::runs_plugin_importer(&app.session, "doc.open", &json!({"path":path})) {
        return false;
    }
    let importer = match solidcraft_engine::plugin::importer_for(&app.session, path, None) {
        Ok(Some(importer)) => importer,
        Ok(None) => return false,
        Err(error) => {
            app.set_status(error.to_string(), true);
            return true;
        }
    };
    refresh(app);
    let Some(p) = app.plugin_menu.listed.iter().position(|p| p.id == importer.plugin_id) else { return false };
    let Some(e) = app.plugin_menu.listed.get(p).and_then(|p| p.entries.iter().position(|e| e.name == importer.entry)) else { return false };
    // An importer whose manifest says `file_first` asks for the file before its options. Any other
    // importer entry does so only when its **Remember these options** box is on and the form can
    // draw its schema; otherwise the file opens directly, as before.
    let asks = app.plugin_menu.listed.get(p).and_then(|p| p.entries.get(e)).is_some_and(|entry| {
        entry.file_first || (remembered(app, &importer.plugin_id, &importer.entry).is_some() && form(&entry.input_schema).is_some())
    });
    if !asks || (app.plugin_menu.keeps_form_file && holds_other_file(app, &importer.plugin_id, &importer.entry, path)) {
        return false;
    }
    open_entry_at(app, p, e, Some(path.into()), false);
    true
}

fn open_entry_at(app: &mut SolveApp, p: usize, e: usize, source: Option<String>, pressed: bool) {
    let Some(plugin) = app.plugin_menu.listed.get(p).cloned() else { return };
    let Some(entry) = plugin.entries.get(e) else { return };
    if !shown(app, &plugin) {
        return;
    }
    // The entry's dialog is already open on this design: it keeps its values, and stays where it
    // is. Another design's dialog for the same entry belongs to that design.
    let session = app.session.uid;
    if let Some(id) = app.plugin_menu.dialogs.iter().find(|d| d.plugin.id == plugin.id && d.entry == entry.name && d.session == session).map(|d| d.id)
    {
        if let Some(source) = source {
            if let Some(dialog) = app.plugin_menu.dialogs.iter_mut().find(|d| d.id == id) {
                dialog.source_scope = solidcraft_engine::io::vfs::current_scope();
            }
            select_file(app, id, source);
        }
        return;
    }
    let mut fields = form(&entry.input_schema);
    if entry.input_schema.get("x-solidcraft-field-order").and_then(Value::as_str) == Some("declared")
        && let Some(fields) = &mut fields
        && let Some(order) = entry.input_property_order.get("")
    {
        // Stable sorting retains the usual order for keys absent from the recorded list.
        // Condition evaluation uses its own indices and never changes these field positions.
        fields.sort_by_key(|(field, _)| order.iter().position(|key| key == &field.key).unwrap_or(usize::MAX));
    }
    // A command with no settings can leave its dialog out (#27019): its button runs it, as a
    // panel's button runs its entry. The dialog is still made, unseen, to carry the run and its
    // reply through the usual queue, undo step and checks.
    let quiet = pressed
        && source.is_none()
        && entry.kind == solidcraft_engine::plugin::EntryKind::Command
        && !entry.dialog_hook
        && entry.input_schema.get("x-solidcraft-dialog") == Some(&Value::Bool(false))
        && fields.as_ref().is_some_and(Vec::is_empty);
    let opens = (entry.kind == solidcraft_engine::plugin::EntryKind::Importer).then(|| entry.extensions.clone());
    let saved = if opens.is_some() { remembered(app, &plugin.id, &entry.name).cloned() } else { None };
    if let Some(saved) = &saved
        && let Some(fields) = &mut fields
    {
        refresh_with_memory(fields, Some(saved));
    }
    let files_output = entry.output == solidcraft_engine::plugin::ExportOutput::Files;
    let writes = (entry.kind == solidcraft_engine::plugin::EntryKind::Exporter).then(|| entry.extensions.clone());
    let id = app.plugin_menu.next_dialog;
    app.plugin_menu.next_dialog += 1;
    // What is selected fills the first selection field, as far as that field takes it; the
    // other fields start empty, so one selection never fills two fields.
    let mut prefilled = false;
    if let Some((field, Input::Selection(picks))) =
        fields.as_mut().and_then(|f| f.iter_mut().find(|(field, _)| field.visible && field.enabled && matches!(field.kind, Kind::Selection { .. })))
    {
        prefilled = prefill_selection(field, picks, &app.session.selection);
    }
    let available_pick_fields = available_pick_keys(fields.as_deref().unwrap_or_default());
    let hook = entry.dialog_hook.then(|| HookState {
        schema: entry.input_schema.clone(),
        generation: 0,
        observed: fields.iter().flatten().map(|(_, i)| i.clone()).collect(),
        document: app.session.doc.clone(),
        changed_at: crate::now_ms() - 120.0,
        submitted: None,
        pending: None,
        note: false,
        told: false,
    });
    let no_preview = !entry.offers_preview();
    app.plugin_menu.dialogs.push(EntryDialog {
        id,
        label: command_title(&plugin, entry),
        submit_label: entry.submit_label().map(str::to_owned),
        icon: command_icon(&plugin, entry).to_owned(),
        entry: entry.name.clone(),
        read: entry.effect == solidcraft_engine::plugin::Effect::Read,
        job: entry.job,
        no_preview,
        font_preview: None,
        fields,
        plugin,
        session: app.session.uid,
        running: None,
        hook,
        run_when_settled: false,
        error_seen: None,
        error: None,
        result: None,
        opens,
        remember: saved.is_some(),
        source: None,
        source_scope: solidcraft_engine::io::vfs::current_scope(),
        file: None,
        file_generation: 0,
        file_job: None,
        file_failed: false,
        has_hook: false,
        hook_values: None,
        writes,
        files_output,
        zip_target: false,
        replace_existing: false,
        picked_on: prefilled.then(|| app.session.doc.clone()),
        sketch_faces: None,
        picks_cleared: false,
        preview: !no_preview && !quiet,
        quiet,
        form_guard: None,
        changed: false,
        revalidated: false,
        picker_fields: Vec::new(),
        available_pick_fields,
        selection_used: prefilled,
        prefill_extra: None,
        validation: Default::default(),
        preview_validation: Default::default(),
        #[cfg(test)]
        validation_gate: None,
        preview_drawn: false,
    });
    if quiet {
        if let Err(error) = run_dialog(app, id) {
            app.plugin_menu.dialogs.retain(|d| d.id != id);
            app.set_status(error, true);
        }
        return;
    }
    if let Some(source) = source {
        select_file(app, id, source);
    }
    // The new dialog's first selection field takes the viewport's picks, unless another tool is
    // picking: that tool keeps them until a field here is clicked.
    if let Some(dialog) = app.plugin_menu.dialogs.last()
        && let Some(field) = dialog
            .fields
            .iter()
            .flatten()
            .filter(|(_, input)| matches!(input, Input::Selection(_)))
            .position(|(field, _)| field.visible && field.enabled)
        && app.tool.is_none()
        && app.dialog.as_ref().is_none_or(|d| matches!(d.kind, crate::dialogs::Kind::PluginPick { .. }))
    {
        start_picking(app, id, field);
    }
}

/// Open an entry's normal form with stored parameters. Shared by ui.start, deferred guest
/// requests and future panel row actions (#19516); no plugin code runs here.
pub(crate) fn open_form(app: &mut SolveApp, plugin_id: &str, entry_name: &str, values: &Value) -> Result<(), String> {
    let guard =
        solidcraft_engine::schema::plugin::FormGuard { document_id: app.session.document_id.clone(), revision: app.session.design_revision() };
    open_form_with_guard(app, plugin_id, entry_name, values, guard)
}

fn open_form_with_guard(
    app: &mut SolveApp,
    plugin_id: &str,
    entry_name: &str,
    values: &Value,
    guard: solidcraft_engine::schema::plugin::FormGuard,
) -> Result<(), String> {
    ensure_listed(app);
    let (p, e) = app
        .plugin_menu
        .listed
        .iter()
        .enumerate()
        .find_map(|(p, plugin)| {
            (plugin.id == plugin_id && shown(app, plugin))
                .then(|| {
                    plugin
                        .entries
                        .iter()
                        .position(|e| e.name == entry_name && e.kind == solidcraft_engine::plugin::EntryKind::Command)
                        .map(|e| (p, e))
                })
                .flatten()
        })
        .ok_or_else(|| tr!(app, "ui.plugin_edit_unknown").to_owned())?;
    if serde_json::to_vec(values).map_err(|e| e.to_string())?.len() > solidcraft_engine::plugin::MAX_JSON_BYTES {
        return Err(tr!(app, "ui.plugin_edit_unknown").into());
    }
    // An explicit edit request must never overwrite somebody's unsubmitted form.
    if app.plugin_menu.dialogs.iter().any(|d| d.plugin.id == plugin_id && d.entry == entry_name && d.session == app.session.uid) {
        return Err(tr!(app, "ui.plugin_edit_already_open").into());
    }
    open_entry_as(app, p, e, false);
    let changed = guard.document_id != app.session.document_id || guard.revision != app.session.design_revision();
    let Some(dialog) = app.plugin_menu.dialogs.last_mut() else { return Err(tr!(app, "ui.plugin_edit_unknown").into()) };
    dialog.form_guard = Some(guard);
    dialog.changed = changed;
    // Opening a populated form only validates inputs. Preview is an explicit request.
    dialog.preview = false;
    dialog.prefill_extra = match values.as_object() {
        None => Some(values.clone()),
        Some(values) => {
            let extra: Map<String, Value> = values
                .iter()
                .filter(|(key, _)| dialog.fields.as_ref().is_none_or(|fields| !fields.iter().any(|(field, _)| &field.key == *key)))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            (!extra.is_empty()).then_some(Value::Object(extra))
        }
    };
    if let Some(fields) = &mut dialog.fields {
        for (field, input) in fields.iter_mut() {
            // Do not prefill from current viewport selection for an explicit request.
            if let Input::Selection(picks) = input {
                picks.clear();
            }
            if let Some(value) = values.get(&field.key) {
                *input = stored_input(field, value).unwrap_or_else(|| Input::Raw(value.to_string()));
                field.edited = true;
                field.prefilled = true;
            }
        }
        refresh_conditions(fields);
    }
    dialog.picked_on = Some(app.session.doc.clone());
    dialog.selection_used = true;
    // Replace the normal form's initial picker with the stored picks as well.
    if let Some(picker) = app.dialog.as_mut()
        && matches!(picker.kind, crate::dialogs::Kind::PluginPick { dialog: owner } if owner == dialog.id)
    {
        picker.inputs = dialog.selection_inputs();
        picker.active = dialog
            .fields
            .iter()
            .flatten()
            .filter(|(_, input)| matches!(input, Input::Selection(_)))
            .position(|(field, _)| field.visible && field.enabled)
            .unwrap_or(usize::MAX);
    }
    Ok(())
}

fn file_answer(input: &Input) -> Option<Value> {
    let Input::Text(path) = input else { return None };
    Some(if path.is_empty() { json!({"status":"cancelled"}) } else { json!({"status":"selected","path":path}) })
}

fn stored_input(field: &Field, value: &Value) -> Option<Input> {
    if field.file_dialog.is_some() {
        return match value.get("status")?.as_str()? {
            "selected" => Some(Input::Text(value.get("path")?.as_str()?.to_owned())),
            "cancelled" => Some(Input::Text(String::new())),
            _ => None,
        };
    }
    if let Kind::Selection { names, .. } = field.kind {
        let items = value
            .as_array()?
            .iter()
            .map(|v| if names { Some(Sel::Body { name: v.as_str()?.into() }) } else { serde_json::from_value(v.clone()).ok() })
            .collect::<Option<Vec<_>>>()?;
        return Some(Input::Selection(items));
    }
    if matches!(field.kind, Kind::Integer { .. }) && value.is_f64() {
        let number = value.as_f64()?;
        let integer = number as i64;
        if !number.is_finite() || number.fract() != 0.0 || number as i128 != i128::from(integer) {
            return None;
        }
        return Some(if within(&field.kind, &json!(integer)) { Input::Integer(integer) } else { Input::Typed(value.to_string()) });
    }
    if matches!(field.kind, Kind::Number { .. }) {
        let integer = value.as_i64().map(i128::from).or_else(|| value.as_u64().map(i128::from));
        if let Some(integer) = integer
            && value.as_f64().is_none_or(|number| number as i128 != integer)
        {
            return None;
        }
    }
    if matches!(field.kind, Kind::Number { .. } | Kind::Integer { .. }) && !within(&field.kind, value) {
        return Some(Input::Typed(value.to_string()));
    }
    default_input(field, value)
}

fn input_value(field: &Field, input: &Input) -> Option<Value> {
    if field.file_dialog.is_some() {
        return file_answer(input);
    }
    match input {
        Input::Raw(text) => Some(serde_json::from_str(text).unwrap_or_else(|_| json!(text))),
        Input::Selection(picks) => {
            if picks.is_empty() && !field.required && !field.prefilled {
                return None;
            }
            let names = matches!(field.kind, Kind::Selection { names: true, .. });
            Some(Value::Array(
                picks
                    .iter()
                    .map(|p| match p {
                        Sel::Body { name } if names => json!(name),
                        _ => serde_json::to_value(p).unwrap_or(Value::Null),
                    })
                    .collect(),
            ))
        }
        _ => scalar_value(field, input),
    }
}

type FieldErrors = std::collections::BTreeMap<String, solidcraft_engine::schema::plugin::FormFieldError>;

#[derive(Clone)]
struct ValidationKey {
    doc: Arc<solidcraft_engine::doc::Document>,
    state: Arc<solidcraft_engine::doc::ModelState>,
    moves: std::collections::BTreeMap<u64, solidcraft_engine::doc::Mat>,
    values: Value,
}
impl ValidationKey {
    fn matches(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.doc, &other.doc) && Arc::ptr_eq(&self.state, &other.state) && self.moves == other.moves && self.values == other.values
    }
}
struct CachedValidation {
    key: ValidationKey,
    errors: FieldErrors,
}
#[derive(Default)]
struct Validation {
    cached: Option<CachedValidation>,
    running: Option<Checking>,
}
struct Checking {
    key: ValidationKey,
    progress: Arc<solidcraft_engine::doc::progress::Progress>,
    reply: std::sync::mpsc::Receiver<FieldErrors>,
}
impl Drop for Checking {
    fn drop(&mut self) {
        self.progress.cancel();
    }
}
impl Validation {
    fn errors(
        &mut self,
        app: &SolveApp,
        schema: &Value,
        values: Value,
        #[cfg(test)] gate: Option<Arc<std::sync::Mutex<std::sync::mpsc::Receiver<()>>>>,
    ) -> Option<FieldErrors> {
        let key = ValidationKey { doc: app.session.doc.clone(), state: app.session.model.state(), moves: app.session.pending_moves.clone(), values };
        if let Some(running) = &self.running {
            if !running.key.matches(&key) {
                running.progress.cancel();
            }
            match running.reply.try_recv() {
                Ok(errors) => {
                    if !running.progress.is_cancelled() {
                        self.cached = Some(CachedValidation { key: running.key.clone(), errors });
                    }
                    self.running = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return None,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    let failed = !running.progress.is_cancelled();
                    self.running = None;
                    if failed {
                        // Infrastructure failures are transient; the next check retries.
                        return Some(validation_failed());
                    }
                }
            }
        }
        if let Some(cached) = &self.cached
            && cached.key.matches(&key)
        {
            return Some(cached.errors.clone());
        }
        let scratch = app.session.scratch();
        let schema = schema.clone();
        let values = key.values.clone();
        let progress = Arc::new(solidcraft_engine::doc::progress::Progress::default());
        let reply = crate::control_job::spawn(Some(Default::default()), progress.clone(), move || {
            #[cfg(test)]
            if let Some(gate) = gate {
                let _ = gate.lock().ok().and_then(|rx| rx.recv().ok());
            }
            solidcraft_engine::plugin::form_errors(&scratch, &schema, &values)
        });
        match reply {
            Some(reply) => {
                self.running = Some(Checking { key, progress, reply });
                None
            }
            // A worker that could not start must not poison the field-error cache.
            None => Some(validation_failed()),
        }
    }
}
fn validation_failed() -> FieldErrors {
    [("params".into(), solidcraft_engine::schema::plugin::FormFieldError::InvalidValue { reason: "validation worker stopped".into() })].into()
}

impl EntryDialog {
    fn field_errors(&self, app: &SolveApp) -> std::collections::BTreeMap<String, String> {
        if self.session != app.session.uid {
            return Default::default();
        }
        let Some(fields) = &self.fields else { return Default::default() };
        self.errors_for_fields(app, fields, &self.validation)
    }

    fn errors_for_fields(
        &self,
        app: &SolveApp,
        fields: &[(Field, Input)],
        validation: &std::sync::Mutex<Validation>,
    ) -> std::collections::BTreeMap<String, String> {
        let schema = self.plugin.entries.iter().find(|e| e.name == self.entry).map(|e| &e.input_schema).unwrap_or(&Value::Null);
        let mut values =
            Value::Object(fields.iter().filter(|(f, _)| sends_field(f)).filter_map(|(f, i)| input_value(f, i).map(|v| (f.key.clone(), v))).collect());
        if let Some(extra) = &self.prefill_extra {
            match (values.as_object_mut(), extra.as_object()) {
                (Some(values), Some(extra)) => values.extend(extra.clone()),
                _ => values = extra.clone(),
            }
        }
        let checked = validation.lock().ok().and_then(|mut validation| {
            validation.errors(
                app,
                schema,
                values,
                #[cfg(test)]
                self.validation_gate.clone(),
            )
        });
        let Some(checked) = checked else {
            return [("params".into(), tr!(app, "ui.plugin_edit_checking").to_owned())].into();
        };
        let mut errors: std::collections::BTreeMap<String, String> = checked
            .into_iter()
            .map(|(key, error)| {
                let text = match error {
                    solidcraft_engine::schema::plugin::FormFieldError::MissingPick => tr!(app, "ui.plugin_edit_missing_pick").to_owned(),
                    solidcraft_engine::schema::plugin::FormFieldError::InvalidValue { reason } if reason == "validation worker stopped" => {
                        tr!(app, "ui.plugin_start_failed").to_owned()
                    }
                    solidcraft_engine::schema::plugin::FormFieldError::InvalidValue { .. } => {
                        let field = fields.iter().find(|(field, _)| field.key == key);
                        let label = field.map(|(field, _)| field.label.as_str()).unwrap_or(&key);
                        // A required text left empty is refused by its `minLength`: it still
                        // needs filling in, rather than being out of range.
                        if field.is_some_and(|(field, input)| field.required && matches!(input, Input::Text(text) if text.trim().is_empty())) {
                            tr!("ui.plugin_dialog_missing", field = label)
                        } else {
                            tr!("ui.plugin_dialog_invalid", field = label)
                        }
                    }
                };
                (key, text)
            })
            .collect();
        for (field, input) in fields.iter().filter(|(f, _)| sends_field(f)) {
            if params(&[(field.clone(), input.clone())]).is_err() {
                errors.entry(field.key.clone()).or_insert_with(|| tr!("ui.plugin_dialog_invalid", field = &field.label));
            }
        }
        errors
    }
}

/// Only requests created by this form can enable the additive guest form import.
pub(crate) fn take_interactive_run(app: &mut SolveApp, serial: u64) -> bool {
    let Some(at) = app.plugin_menu.pending.iter().position(|(id, _)| *id == serial) else { return false };
    app.plugin_menu.pending.remove(at);
    true
}

/// Advance the file generation before starting its update. Late work cannot mutate the form,
/// even when the user picks the same path again or a hook finishes after the dialog closes.
fn select_file(app: &mut SolveApp, id: u64, source: String) {
    let Some(dialog) = app.plugin_menu.dialogs.iter_mut().find(|d| d.id == id) else { return };
    dialog.file_generation = dialog.file_generation.saturating_add(1);
    dialog.source = Some(source);
    dialog.file = None;
    // Keep at most one worker per dialog; its old generation will be discarded on arrival.
    dialog.error = None;
    dialog.file_failed = false;
    dialog.has_hook = false;
    dialog.hook_values = None;
    if let Some(hook) = &mut dialog.hook {
        hook.generation = hook.generation.wrapping_add(1);
        hook.submitted = None;
        hook.note = false;
    }
    // Remove choices supplied for the old header immediately. User edits remain when they
    // still fit a declared field; the new file's defaults fill untouched fields afterwards.
    if let Some(entry) = dialog.plugin.entries.iter().find(|e| e.name == dialog.entry) {
        let mut fields = form(&entry.input_schema);
        if let Some(fields) = &mut fields {
            retain_edits(fields, dialog.fields.as_deref().unwrap_or_default());
        }
        dialog.fields = fields;
    }
    if let Some(picker) =
        app.dialog.as_mut().filter(|picker| matches!(picker.kind, crate::dialogs::Kind::PluginPick { dialog: picker_id } if picker_id == id))
    {
        picker.inputs = dialog.selection_inputs();
    }
    start_file_job(app, id);
}

fn dialog_values(dialog: &EntryDialog) -> Value {
    Value::Object(
        dialog.fields.iter().flatten().filter(|(f, _)| f.visible).filter_map(|(f, i)| scalar_value(f, i).map(|v| (f.key.clone(), v))).collect(),
    )
}

fn start_file_job(app: &mut SolveApp, id: u64) {
    let Some(dialog) = app.plugin_menu.dialogs.iter_mut().find(|d| d.id == id) else { return };
    let Some(source) = dialog.source.clone() else { return };
    if dialog.file_job.is_some() || dialog.hook.as_ref().is_some_and(|hook| hook.pending.is_some()) {
        return;
    }
    let (folder, approval, entry, generation) =
        (dialog.plugin.path.clone(), dialog.plugin.approval.clone(), dialog.entry.clone(), dialog.file_generation);
    let values = dialog_values(dialog);
    dialog.hook_values = Some(values.clone());
    dialog.file_failed = false;
    dialog.error = None;
    let mut session = solidcraft_engine::Session::default();
    session.plugin_state = app.session.plugin_state.clone();
    session.disabled_plugins = app.session.disabled_plugins.clone();
    session.plugin_limits = app.session.plugin_limits;
    let scope = dialog.source_scope.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    let started = std::thread::Builder::new().name("import-dialog".into()).spawn(move || {
        let result = solidcraft_engine::io::vfs::scoped(scope, || {
            session.plugin_state.refresh_stored();
            solidcraft_engine::plugin::import_dialog(&session, &folder, &approval, &entry, &source, generation, &values)
        })
        .map_err(|e| e.to_string());
        let _ = tx.send(result);
    });
    match started {
        Ok(_) => dialog.file_job = Some(FileJob { generation, reply: rx }),
        Err(error) => {
            dialog.file_failed = true;
            dialog.error = Some(error.to_string());
        }
    }
}

fn retain_edits(fields: &mut [(Field, Input)], previous: &[(Field, Input)]) {
    for (field, input) in fields {
        let Some((old, value)) = previous
            .iter()
            .find(|(old, value)| old.key == field.key && (old.edited || matches!(value, Input::Selection(picks) if !picks.is_empty())))
        else {
            continue;
        };
        let value = if old.edited { value } else { old.hook_baseline.as_ref().unwrap_or(value) };
        let retained = match (&old.kind, &field.kind, value) {
            (Kind::Text { .. }, Kind::Text { .. }, Input::Text(_))
            | (Kind::Number { .. }, Kind::Number { .. }, Input::Typed(_))
            | (Kind::Integer { .. }, Kind::Integer { .. }, Input::Typed(_))
            | (Kind::Selection { .. }, Kind::Selection { .. }, Input::Selection(_)) => Some(value.clone()),
            _ => scalar_value(old, value).and_then(|v| default_input(field, &v)),
        };
        if let Some(value) = retained {
            *input = value;
            field.edited = old.edited;
            field.folder_chosen = old.folder_chosen;
        }
    }
}

fn poll_file(dialog: &mut EntryDialog) {
    let Some(job) = &dialog.file_job else { return };
    let generation = job.generation;
    let reply = match job.reply.try_recv() {
        Ok(reply) => reply,
        Err(std::sync::mpsc::TryRecvError::Empty) => return,
        Err(std::sync::mpsc::TryRecvError::Disconnected) => Err(tr!("ui.plugin_no_result").into()),
    };
    dialog.file_job = None;
    if generation != dialog.file_generation {
        return;
    }
    let result = match reply {
        Ok(result) if result.file.generation == dialog.file_generation => result,
        Ok(_) => return,
        Err(error) => {
            dialog.file_failed = true;
            dialog.error = Some(error);
            return;
        }
    };
    let Some(mut fields) = form(&result.schema) else {
        dialog.file_failed = true;
        dialog.error = Some(tr!("ui.plugin_dialog_unsupported").into());
        return;
    };
    // An edited value survives an update if the new choices still offer it. Header defaults
    // replace untouched fields. Refresh applies declarative rules after this merge.
    retain_edits(&mut fields, dialog.fields.as_deref().unwrap_or_default());
    refresh_conditions(&mut fields);
    if let Some(hook) = &mut dialog.hook {
        hook.schema = result.schema;
        hook.generation = hook.generation.wrapping_add(1);
        hook.observed = fields.iter().map(|(_, input)| input.clone()).collect();
        hook.submitted = None;
        hook.note = false;
    }
    dialog.fields = Some(fields);
    dialog.file = Some(result.file);
    dialog.has_hook = result.hook;
    // Keep the submitted snapshot: defaults or visibility changes in this result may require
    // another update before its choices describe the values currently displayed.
}

/// A selection field's label as the `'static` text a [`SelInput`] carries. Each distinct label is
/// kept once for the life of the process, so dialogs opened again keep no more.
fn static_label(label: &str) -> &'static str {
    static LABELS: std::sync::Mutex<std::collections::BTreeSet<&'static str>> = std::sync::Mutex::new(std::collections::BTreeSet::new());
    let mut labels = LABELS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(known) = labels.get(label) {
        return known;
    }
    let kept: &'static str = Box::leak(label.to_owned().into_boxed_str());
    labels.insert(kept);
    kept
}

/// A selection field as the input of a pick dialog, holding `picks`. Its label is marked when
/// required, as the other fields' are; its description is its tooltip.
fn selection_input(field: &Field, picks: &[Sel]) -> SelInput {
    let Kind::Selection { accept, max, .. } = field.kind else { return SelInput::new("", 0, false) };
    let label = if field.required { format!("{} *", field.label) } else { field.label.clone() };
    let mut input = SelInput::new(static_label(&label), accept, max != Some(1));
    input.tip = field.tip.as_deref().map(static_label);
    input.vertices_only = accept & crate::selection::VERTICES != 0;
    input.items = picks.to_vec();
    input
}

/// The same accepted, bounded selection used when a form first opens.
fn prefill_selection(field: &Field, picks: &mut Vec<Sel>, selected: &[Sel]) -> bool {
    let Kind::Selection { accept, max, .. } = field.kind else { return false };
    // A point on another copy of a part fits snap points, but no plugin category takes it.
    let takes = |s: &&Sel| crate::dialogs::fits(accept, s) && !matches!(s, Sel::PlacedSketchPoint { .. });
    picks.extend(selected.iter().filter(takes).take(max.unwrap_or(usize::MAX)).cloned());
    !picks.is_empty()
}

fn available_pick_keys(fields: &[(Field, Input)]) -> Vec<String> {
    fields
        .iter()
        .filter(|(field, input)| field.visible && field.enabled && matches!(input, Input::Selection(_)))
        .map(|(field, _)| field.key.clone())
        .collect()
}

/// Copy `picker`'s picks into `dialog`'s selection fields. When they changed, they date from the
/// design `doc`.
fn take_picks(dialog: &mut EntryDialog, picker: &crate::dialogs::Dialog, doc: &Arc<solidcraft_engine::doc::Document>) {
    let mut changed = false;
    for (field, value) in dialog.fields.iter_mut().flatten() {
        if let Input::Selection(picks) = value
            && let Some(index) = dialog.picker_fields.iter().position(|key| key == &field.key)
            && let Some(input) = picker.inputs.get(index)
            && *picks != input.items
        {
            picks.clone_from(&input.items);
            field.edited = true;
            changed = true;
        }
    }
    if changed {
        dialog.picked_on = Some(doc.clone());
        dialog.selection_used = true;
        dialog.picks_cleared = false;
    }
}

/// The open dialog whose selection fields the viewport picks into, if one does.
pub(crate) fn picking(app: &SolveApp) -> Option<u64> {
    match app.dialog.as_ref().map(|d| &d.kind) {
        Some(crate::dialogs::Kind::PluginPick { dialog }) => Some(*dialog),
        _ => None,
    }
}

/// Make dialog `id`'s selection field `field` (counted among its selection fields) the one the
/// viewport picks into. Another plugin dialog's picking stops (its picks stay with it); a native
/// tool that is open keeps the viewport, and this returns false.
pub(crate) fn start_picking(app: &mut SolveApp, id: u64, field: usize) -> bool {
    start_picking_listed(app, id, field, false)
}

/// [`start_picking`], with the field's list of picks open when `listed`.
fn start_picking_listed(app: &mut SolveApp, id: u64, field: usize, listed: bool) -> bool {
    // A native tool (a sketch tool) or dialog that is open keeps the viewport's input.
    if app.tool.is_some() || app.dialog.as_ref().is_some_and(|d| !matches!(d.kind, crate::dialogs::Kind::PluginPick { .. })) {
        return false;
    }
    if let Some(d) = app.dialog.take() {
        keep_picks(app, &d);
    }
    let Some(dialog) = app.plugin_menu.dialogs.iter_mut().find(|d| d.id == id) else { return false };
    if dialog.session != app.session.uid || dialog.busy() || dialog.sketch_faces.is_some() {
        return false;
    }
    let mut picker = crate::dialogs::Dialog::new(crate::dialogs::Kind::PluginPick { dialog: id }, dialog.selection_inputs());
    picker.active = field.min(picker.inputs.len().saturating_sub(1));
    if !dialog.pickable(picker.active) {
        return false;
    }
    picker.awaiting_pick = true;
    picker.listed = listed.then_some(picker.active);
    app.dialog = Some(picker);
    true
}

/// Stop picking into a plugin dialog (`d`, taken from `app.dialog`): its picks stay in its fields.
pub(crate) fn stop_picking(app: &mut SolveApp, d: crate::dialogs::Dialog) {
    keep_picks(app, &d);
}

/// Copy the picks of `picker` back into the fields of its dialog, when that dialog is still open
/// on this design. A field whose picks changed dates them to the design as it is now.
fn keep_picks(app: &mut SolveApp, picker: &crate::dialogs::Dialog) {
    let crate::dialogs::Kind::PluginPick { dialog: id } = picker.kind else { return };
    if let Some(panel) = app
        .plugin_menu
        .panel_pick
        .as_mut()
        .filter(|panel| panel.id == id && panel.session == app.session.uid && Arc::ptr_eq(&panel.document, &app.session.doc))
    {
        let selected = picker.inputs.first().and_then(|input| input.items.first()).cloned();
        if selected != panel.previous {
            panel.previous = selected.clone();
            let value = selected
                .and_then(|selected| serde_json::to_string(&selected).ok())
                .map(solidcraft_engine::plugin::ui::UiValue::GeometryRef)
                .unwrap_or(solidcraft_engine::plugin::ui::UiValue::None);
            let mut event = panel.event.clone();
            event.value = Some(value);
            let plugin = panel.plugin.clone();
            let entry = panel.entry.clone();
            let approval = panel.approval.clone();
            crate::panel_runtime::queue_selection(app, plugin, approval, entry, event);
        }
        return;
    }
    let (session, doc) = (app.session.uid, app.session.doc.clone());
    if let Some(dialog) = app.plugin_menu.dialogs.iter_mut().find(|d| d.id == id && d.session == session) {
        take_picks(dialog, picker, &doc);
    }
}

/// A face pick needs both its original geometry and its placement in the world.
/// Weak identities do not keep an old model alive while a sketch is open.
pub(crate) type SketchFaces = std::collections::BTreeMap<String, (solidcraft_kernel::WeakBodyIdentity, solidcraft_engine::doc::SharedMat)>;

/// Only pause dialogs whose picks are all faces on this revision. Other
/// selection kinds still follow the usual invalidation rule on a design edit.
pub(crate) fn before_sketch(app: &mut SolveApp) -> Vec<(u64, SketchFaces)> {
    if app.plugin_menu.dialogs.is_empty() {
        return Vec::new();
    }
    sync_picks(app);
    let world = std::cell::LazyCell::new(|| app.session.world_state().ok());
    app.plugin_menu
        .dialogs
        .iter()
        .filter_map(|dialog| {
            if dialog.session != app.session.uid
                || dialog.busy()
                || dialog.form_guard.is_some()
                || dialog.picked_on.as_ref().is_none_or(|doc| !Arc::ptr_eq(doc, &app.session.doc))
            {
                return None;
            }
            let mut faces = SketchFaces::new();
            for (_, input) in dialog.fields.iter().flatten() {
                let Input::Selection(picks) = input else { continue };
                for pick in picks {
                    let Sel::Face { body, .. } = pick else { return None };
                    let placed = world.as_ref()?.body(body)?;
                    faces.insert(body.clone(), (placed.body.weak_identity(), placed.source_transform.clone()));
                }
            }
            (!faces.is_empty()).then_some((dialog.id, faces))
        })
        .collect()
}

/// Only a successful sketch start takes the viewport away from the picker.
pub(crate) fn pause_for_sketch(app: &mut SolveApp, saved: Vec<(u64, SketchFaces)>) {
    for (id, faces) in saved {
        if picking(app) == Some(id) {
            app.dialog = None;
        }
        if let Some(dialog) = app.plugin_menu.dialogs.iter_mut().find(|d| d.id == id) {
            dialog.sketch_faces = Some(faces);
        }
    }
}

/// Keep the picking and the picks true to the design: take the viewport's picks into their
/// dialog, stop picking for a dialog that closed, ran or belongs to another design, and clear
/// picks made on a design that has changed since.
fn sync_picks(app: &mut SolveApp) {
    if let Some(id) = picking(app) {
        let owner = app.plugin_menu.dialogs.iter().find(|d| d.id == id);
        let panel_owner =
            app.plugin_menu.panel_pick.as_ref().is_some_and(|panel| {
                panel.id == id
                    && panel.session == app.session.uid
                    && Arc::ptr_eq(&panel.document, &app.session.doc)
                    && app.session.plugin_panels().iter().any(|snapshot| {
                        snapshot.plugin == panel.plugin && snapshot.panel.id == panel.event.panel && snapshot.approval == panel.approval
                    })
            });
        if !panel_owner
            && owner.is_none_or(|d| d.session != app.session.uid || d.busy() || app.dialog.as_ref().is_some_and(|picker| !d.pickable(picker.active)))
        {
            if let Some(d) = app.dialog.take() {
                keep_picks(app, &d);
            }
        } else if let Some(d) = app.dialog.take() {
            keep_picks(app, &d);
            app.dialog = Some(d);
        }
    }
    let (session, doc) = (app.session.uid, app.session.doc.clone());
    let picker = picking(app);
    for dialog in &mut app.plugin_menu.dialogs {
        if dialog.session != session {
            continue;
        }
        if dialog.sketch_faces.is_some() && app.session.active_sketch.is_some() {
            continue;
        }
        if let Some(faces) = dialog.sketch_faces.take() {
            // Cancelling a sketch restores the old document, but a pending move
            // can still place its bodies elsewhere. Check the displayed model.
            if let Ok(world) = app.session.world_state()
                && faces
                    .iter()
                    .all(|(name, (old, placement))| world.body(name).is_some_and(|now| old.matches(&now.body) && &now.source_transform == placement))
            {
                dialog.picked_on = Some(doc.clone());
                continue;
            }
        } else if dialog.picked_on.as_ref().is_none_or(|on| Arc::ptr_eq(on, &doc)) {
            continue;
        }
        if dialog.form_guard.is_some() {
            // Keep stored references visible; validation reports missing picks beside their field.
            continue;
        }
        dialog.picked_on = None;
        let mut cleared = false;
        for picks in dialog.selection_picks_mut() {
            cleared |= !picks.is_empty();
            picks.clear();
        }
        dialog.picks_cleared |= cleared;
        if picker == Some(dialog.id)
            && let Some(d) = app.dialog.as_mut()
        {
            for input in &mut d.inputs {
                input.items.clear();
            }
            d.list_hover = None;
        }
    }
}

/// A field newly made usable follows the opening rule, without taking another picker or
/// restarting one the user stopped. A busy viewport consumes this transition, as at opening.
fn start_newly_available_picking(app: &mut SolveApp) {
    let idle = app.tool.is_none() && app.dialog.is_none();
    let mut start = None;
    for dialog in &mut app.plugin_menu.dialogs {
        let available = available_pick_keys(dialog.fields.as_deref().unwrap_or_default());
        let next = available.iter().find(|key| !dialog.available_pick_fields.contains(key)).cloned();
        if !dialog.run_when_settled {
            // A field the hook shows while Run waits can still start picking if that run is refused.
            dialog.available_pick_fields = available;
        }
        if !idle || start.is_some() || dialog.session != app.session.uid || dialog.busy() || dialog.sketch_faces.is_some() {
            continue;
        }
        let Some(key) = next else { continue };
        let Some(index) = dialog.selection_keys().iter().position(|field| field == &key) else { continue };
        // Picks already supplied by the viewport, a hook or an edit form belong to their field.
        let prefill =
            !dialog.selection_used && dialog.fields.iter().flatten().all(|(_, input)| !matches!(input, Input::Selection(picks) if !picks.is_empty()));
        if prefill
            && let Some((field, Input::Selection(picks))) = dialog.fields.iter_mut().flatten().find(|(field, _)| field.key == key)
            && !field.edited
            && prefill_selection(field, picks, &app.session.selection)
        {
            dialog.picked_on = Some(app.session.doc.clone());
            dialog.selection_used = true;
            dialog.picks_cleared = false;
        }
        start = Some((dialog.id, index));
    }
    if let Some((id, field)) = start {
        start_picking(app, id, field);
    }
}

impl EntryDialog {
    fn pickable(&self, index: usize) -> bool {
        self.fields
            .iter()
            .flatten()
            .filter(|(_, input)| matches!(input, Input::Selection(_)))
            .nth(index)
            .is_some_and(|(field, _)| field.visible && field.enabled)
    }

    /// The selection fields as the inputs of a pick dialog, in field order, with their picks.
    pub(crate) fn selection_inputs(&mut self) -> Vec<SelInput> {
        self.picker_fields = self.selection_keys();
        let Some(fields) = &self.fields else { return Vec::new() };
        fields
            .iter()
            .filter_map(|(field, input)| match (&field.kind, input) {
                (Kind::Selection { .. }, Input::Selection(picks)) => Some(selection_input(field, picks)),
                _ => None,
            })
            .collect()
    }

    fn selection_keys(&self) -> Vec<String> {
        self.fields.iter().flatten().filter(|(_, input)| matches!(input, Input::Selection(_))).map(|(field, _)| field.key.clone()).collect()
    }

    /// The selection fields' picks, in field order.
    fn selection_picks_mut(&mut self) -> impl Iterator<Item = &mut Vec<Sel>> {
        self.fields.iter_mut().flatten().filter_map(|(_, input)| match input {
            Input::Selection(picks) => Some(picks),
            _ => None,
        })
    }

    /// Whether the dialog hook still has to answer for the values shown: it has not been asked
    /// yet, is computing, or a field or the design changed since. Its answer can change what Run
    /// sends. A hook that failed has answered.
    fn hook_unsettled(&self) -> bool {
        let (Some(hook), Some(fields)) = (&self.hook, &self.fields) else { return false };
        // Without its file the hook is not asked.
        if self.source.is_some() && (self.file.is_none() || self.file_failed) {
            return false;
        }
        hook.pending.is_some() || hook.submitted != Some(hook.generation) || !fields.iter().map(|(_, input)| input).eq(&hook.observed)
    }

    /// Whether the form's values are being checked in the background: [`Self::ready`] refuses until
    /// the answer is in.
    fn checking(&self) -> bool {
        self.validation.lock().is_ok_and(|validation| validation.running.is_some())
    }

    /// Running, or waiting to run.
    fn busy(&self) -> bool {
        self.running.is_some() || self.run_when_settled
    }

    /// The parameters to run with, or why Run is off (in words for the dialog).
    pub(crate) fn ready(&self, app: &SolveApp) -> Result<Value, String> {
        self.ready_with_font_preview(app, None)
    }

    fn ready_with_font_preview(&self, app: &SolveApp, font_preview: Option<&(String, String)>) -> Result<Value, String> {
        if self.sketch_faces.is_some() {
            return Err(tr!(app, "ui.plugin_dialog_finish_tool").into());
        }
        if self.session != app.session.uid {
            return Err(tr!(app, "ui.plugin_dialog_other_design").into());
        }
        if !shown(app, &self.plugin) {
            return Err(tr!(app, "ui.plugin_dialog_disabled").into());
        }
        let missing = missing_groups(app, &self.plugin);
        if !missing.is_empty() {
            return Err(tr!("ui.plugin_dialog_needs_groups", groups = &missing.join(", ")));
        }
        if self.file_job.is_some()
            || (self.source.is_some()
                && !self.file_failed
                && (self.file.is_none() || (self.has_hook && self.hook_values.as_ref() != Some(&dialog_values(self)))))
        {
            return Err(app.tr_by_id("ui.plugin_dialog_reading_file").into());
        }
        if self.file_failed {
            return Err(self.error.clone().unwrap_or_default());
        }
        let Some(fields) = &self.fields else { return Err(tr!(app, "ui.plugin_dialog_unsupported").into()) };
        let preview = font_preview.and_then(|(key, name)| fields_with_preview_font(fields, key, name));
        if font_preview.is_some()
            && preview.is_none()
            && let Ok(mut validation) = self.preview_validation.lock()
        {
            validation.running = None;
        }
        let (fields, validation) = match &preview {
            Some(fields) => (fields, &self.preview_validation),
            None => (fields, &self.validation),
        };
        if self.form_guard.is_some()
            && let Some(error) = self.errors_for_fields(app, fields, validation).values().next()
        {
            return Err(error.clone());
        }
        let mut values = params(fields).map_err(|problem| match problem {
            Problem::Missing(label) => tr!("ui.plugin_dialog_missing", field = &label),
            Problem::Invalid(label) => tr!("ui.plugin_dialog_invalid", field = &label),
        })?;
        if let (Some(values), Some(extra)) = (values.as_object_mut(), self.prefill_extra.as_ref().and_then(Value::as_object)) {
            values.extend(extra.clone());
        }
        // Only folder paths selected or edited by the person can add consent for this request.
        directories_allowed(app, &self.plugin.id, fields, &values)?;
        Ok(values)
    }

    fn folder_consent(&self) -> Result<solidcraft_engine::plugin::folders::DialogFolders, String> {
        let mut folders = Vec::new();
        let mut files = Vec::new();
        for (field, input) in self.fields.iter().flatten() {
            if let Some(write) = field.file_dialog
                && field.folder_chosen
                && field.visible
                && field.enabled
                && let Input::Text(path) = input
                && !path.is_empty()
            {
                let folder = solidcraft_engine::plugin::folders::run_file(Path::new(path), write).map_err(|error| error.to_string())?;
                files.push(solidcraft_engine::plugin::FileGrant { name: field.key.clone(), folder, read: !write, write });
            }
            if field.grant_read
                && field.folder_chosen
                && field.visible
                && field.enabled
                && let Input::Text(path) = input
                && !path.is_empty()
            {
                let folder = solidcraft_engine::plugin::folders::directory(Path::new(path)).map_err(|e| e.to_string())?;
                folders.push(solidcraft_engine::plugin::FileGrant { name: field.key.clone(), folder, read: true, write: false });
            }
        }
        Ok(solidcraft_engine::plugin::folders::DialogFolders {
            plugin: self.plugin.id.clone(),
            approval: self.plugin.approval.clone(),
            entry: self.entry.clone(),
            folders,
            files,
        })
    }
}

/// Unannotated fields keep their install-grant check; an edited read field grants this run only.
fn directories_allowed(app: &SolveApp, plugin_id: &str, fields: &[(Field, Input)], value: &Value) -> Result<(), String> {
    let grants = app.session.plugin_state.grants.get(plugin_id).map(|grants| grants.folders.as_slice()).unwrap_or(&[]);
    let Some(object) = value.as_object() else { return Ok(()) };
    for (field, _) in fields {
        let Kind::Text { directory: true, .. } = field.kind else { continue };
        let Some(path) = object.get(&field.key).and_then(Value::as_str) else { continue };
        if field.grant_read {
            if path.is_empty() {
                continue;
            }
            solidcraft_engine::plugin::folders::check_directory_path(Path::new(path)).map_err(|e| e.to_string())?;
            if field.folder_chosen && field.enabled {
                continue;
            }
            let read: Vec<_> = grants.iter().filter(|g| g.read).map(|g| solidcraft_engine::plugin::FileGrant { write: false, ..g.clone() }).collect();
            solidcraft_engine::plugin::require_folder_grant(&read, Path::new(path)).map_err(|e| e.to_string())?;
            continue;
        }
        if let Err(error) = solidcraft_engine::plugin::require_folder_grant(grants, Path::new(path)) {
            return Err(error.to_string());
        }
    }
    Ok(())
}

/// Whether a plugin command that edits this design has an open dialog.
pub(crate) fn editing_dialog_open(app: &SolveApp) -> bool {
    app.plugin_menu.dialogs.iter().any(|dialog| dialog.session == app.session.uid && !dialog.read && dialog.opens.is_none())
}

/// The dialog the viewport previews, and the `plugin.run` it previews: the dialog picking in the
/// viewport, else the most recently opened one, when it is a command that edits the design on
/// this design and is not a long job or an entry that says it has no preview, has Preview on, is not running and its fields make parameters. `None` while a
/// native tool is open: its own preview is the one shown.
pub(crate) fn preview_commands(app: &SolveApp) -> Option<(u64, String, Vec<(String, Value)>)> {
    if app.dialog.as_ref().is_some_and(|d| !matches!(d.kind, crate::dialogs::Kind::PluginPick { .. })) {
        return None;
    }
    let dialog = match picking(app) {
        Some(id) => app.plugin_menu.dialogs.iter().find(|d| d.id == id),
        // An unseen run of an entry that skips its dialog leaves the preview to the form shown.
        None => app.plugin_menu.dialogs.iter().rev().find(|d| d.session == app.session.uid && !d.quiet && d.sketch_faces.is_none()),
    }?;
    if dialog.read || dialog.job || dialog.no_preview || dialog.opens.is_some() || !dialog.preview || dialog.running.is_some() {
        return None;
    }
    // Wait for the reset/edit hook before previewing its suggested values.
    if dialog.hook.as_ref().is_some_and(|hook| hook.pending.is_some() || hook.submitted != Some(hook.generation)) {
        return None;
    }
    let params = dialog.ready_with_font_preview(app, dialog.font_preview.as_ref()).ok()?;
    let run = json!({"path": dialog.plugin.path, "approval": dialog.plugin.approval, "entry": dialog.entry, "params": params});
    Some((dialog.id, dialog.plugin.id.clone(), vec![("plugin.run".to_owned(), run)]))
}

/// Why the preview of `dialog` failed: the error of the run for its current inputs, while the
/// viewport previews this dialog and it is not running.
pub(crate) fn preview_error<'a>(app: &'a SolveApp, dialog: &EntryDialog) -> Option<&'a str> {
    let editable = !dialog.busy() && dialog.file_job.is_none();
    (dialog.preview && editable && app.plugin_menu.previewed == Some(dialog.id)).then_some(())?;
    app.preview.error.as_deref()
}

/// The first result drawn by this dialog follows its run's last Fit/Home command, as OK does.
/// Even a run with no view command consumes the first preview: later edits never move the view.
pub(crate) fn preview_drawn(app: &mut SolveApp, id: u64, view: Option<Value>) {
    let Some(dialog) = app.plugin_menu.dialogs.iter_mut().find(|dialog| dialog.id == id) else { return };
    if dialog.preview_drawn {
        return;
    }
    dialog.preview_drawn = true;
    if let Some(view) = view.filter(|view| matches!(view.get("kind").and_then(Value::as_str), Some("fit" | "home"))) {
        // Home also works for an empty result; without preview geometry use the normal view path.
        let bounds = (!app.preview.bounds.is_empty()).then_some(app.preview.bounds);
        app.apply_plugin_view(&json!({"view": view}), bounds);
    }
}

/// Make `scratch` a dry run of plugin `id`: none of its folder or command-group grants, so a
/// previewed run reads and writes no file and reaches nothing past the design. Its changes stay
/// in the scratch session, which is thrown away: nothing is committed or published.
pub(crate) fn dry_run(scratch: &mut solidcraft_engine::Session, id: &str) {
    // Requests stay in the preview reply, which is discarded with the scratch design.
    // No preview reply goes through poll_dialog, the only place that opens requested forms.
    scratch.plugin_forms_interactive = true;
    // The entry can ask (`plugin.preview`) and leave out what the preview does not need.
    scratch.plugin_state.preview = true;
    if let Some(grants) = scratch.plugin_state.grants.get_mut(id) {
        grants.folders.clear();
        grants.command_groups.clear();
        grants.input_folder = false;
    }
    scratch.plugin_state.file_grants.clear();
    scratch.plugin_state.user.dialog_folders = None;
}

/// Run the most recently opened dialog's entry.
#[cfg(test)]
pub(crate) fn run(app: &mut SolveApp) -> Result<(), String> {
    let Some(id) = app.plugin_menu.dialog().map(|d| d.id) else { return Ok(()) };
    run_dialog(app, id)
}

/// Run the entry of dialog `id`: one `plugin.run` request with the package's content hash, queued
/// as the control channel's are, so it computes on its worker and lands as one undo step.
pub(crate) fn run_dialog(app: &mut SolveApp, id: u64) -> Result<(), String> {
    let Some(dialog) = app.plugin_menu.dialogs.iter().find(|d| d.id == id) else { return Ok(()) };
    if dialog.running.is_some() || app.plugin_menu.deferred_dialogs.contains(&id) {
        return Ok(());
    }
    let params = dialog.ready(app)?;
    let consent = dialog.folder_consent()?;
    // The picks are sent as they are now: picking stops while the entry waits or runs.
    if picking(app) == Some(id)
        && let Some(d) = app.dialog.take()
    {
        keep_picks(app, &d);
    }
    // Run must send the values the form is about to show, not those from before the hook's answer.
    let waits = app.plugin_menu.dialogs.iter().any(|d| d.id == id && d.hook_unsettled());
    if let Some(dialog) = app.plugin_menu.dialogs.iter_mut().find(|d| d.id == id) {
        dialog.run_when_settled = waits;
    }
    if waits {
        return Ok(());
    }
    // Without the hook's answer the form still shows the values from before it. Say so instead of
    // using them unseen; pressed again, they are the user's choice.
    if let Some(dialog) = app.plugin_menu.dialogs.iter_mut().find(|d| d.id == id)
        && let Some(hook) = dialog.hook.as_mut().filter(|hook| hook.note && !hook.told)
    {
        hook.told = true;
        let message = tr!(app, "ui.plugin_hook_no_answer").to_owned();
        app.set_status(message.clone(), true);
        return Err(message);
    }
    let Some(dialog) = app.plugin_menu.dialogs.iter().find(|d| d.id == id) else { return Ok(()) };
    // A selected importer file opens with the form's options on the file worker. The legacy
    // options-first dialog asks for its file here instead.
    if let Some(source) = dialog.source.clone() {
        let (plugin, entry, remember) = (dialog.plugin.id.clone(), dialog.entry.clone(), dialog.remember);
        remember_options(app, &plugin, &entry, &params, remember);
        let Some(dialog) = app.plugin_menu.dialogs.iter().find(|d| d.id == id) else { return Ok(()) };
        let mut request = crate::file_load::Request::new(&source, crate::file_load::Kind::Open);
        request.scope = dialog.source_scope.clone();
        request.plugin_import = true;
        request.plugin_folders = Some(Box::new(consent));
        request.options.insert("format".into(), json!(format!("{}.{}", dialog.plugin.id, dialog.entry)));
        request.options.insert("options".into(), params);
        // The form hands its file over here, so it no longer holds the design's tab.
        let held = app.plugin_menu.dialogs.iter_mut().find(|d| d.id == id).and_then(|d| d.source.take());
        if let Err(error) = crate::file_load::begin_request(app, request) {
            if let Some(dialog) = app.plugin_menu.dialogs.iter_mut().find(|d| d.id == id) {
                dialog.source = held;
            }
            return Err(error);
        }
        app.plugin_menu.dialogs.retain(|d| d.id != id);
        return Ok(());
    }
    if let Some(extensions) = dialog.opens.clone() {
        let format = std::format!("{}.{}", dialog.plugin.id, dialog.entry);
        let (plugin, entry, remember) = (dialog.plugin.id.clone(), dialog.entry.clone(), dialog.remember);
        let scope = dialog.source_scope.clone();
        app.plugin_menu.dialogs.retain(|d| d.id != id);
        let extensions: Vec<&str> = extensions.iter().map(String::as_str).collect();
        app.pick_open_for(&extensions, move |app, path| {
            let Some(path) = path else { return };
            // A cancelled file picker keeps what was remembered; a started import keeps these values.
            remember_options(app, &plugin, &entry, &params, remember);
            let mut request = crate::file_load::Request::new(&path, crate::file_load::Kind::Open);
            request.scope = scope;
            request.plugin_import = true;
            request.plugin_folders = Some(Box::new(consent));
            request.options.insert("format".into(), json!(format));
            request.options.insert("options".into(), params);
            if let Err(error) = crate::file_load::begin_request(app, request) {
                app.set_status(error, true);
            }
        });
        return Ok(());
    }
    // An export slot: choose where to save, then export the design on the worker, as a run is,
    // with the options from this dialog. The dialog stays open with any error until it is done.
    if let Some(extensions) = dialog.writes.clone() {
        let format = std::format!("{}.{}", dialog.plugin.id, dialog.entry);
        if dialog.files_output && !dialog.zip_target {
            let overwrite = dialog.replace_existing;
            app.pick_folder("", move |app, path| {
                let Some(path) = path else { return };
                let request = json!({"command":"file.export","params":{"path":path,"format":format,"options":params,"overwrite":overwrite}});
                queue(app, id, request, None);
            });
            return Ok(());
        }
        let extensions = if dialog.files_output { vec!["zip".to_string()] } else { extensions };
        let extension = extensions.first().cloned().unwrap_or_default();
        let name = std::format!("{}.{extension}", crate::export_name::offered(app, None, &app.session.doc.name));
        let extensions: Vec<&str> = extensions.iter().map(String::as_str).collect();
        app.pick_save(&name, &extensions, move |app, path| {
            let Some(path) = path else { return };
            let request = json!({"command":"file.export","params":{"path": path, "format": format, "options": params}});
            queue(app, id, request, None);
        });
        return Ok(());
    }
    let request = json!({"command":"plugin.run","params":{
        "path": dialog.plugin.path, "approval": dialog.plugin.approval, "entry": dialog.entry, "params": params, "form_guard": dialog.form_guard}});
    queue(app, id, request, Some(consent));
    Ok(())
}

/// Run the dialogs whose Run waited for their hook's answer and now have it. The values it gave
/// are checked first, as any change to the form is.
fn run_settled(app: &mut SolveApp) {
    let session = app.session.uid;
    let settled = |d: &&EntryDialog| d.run_when_settled && d.session == session && !d.hook_unsettled() && (d.ready(app).is_ok() || !d.checking());
    let ids: Vec<u64> = app.plugin_menu.dialogs.iter().filter(settled).map(|d| d.id).collect();
    for id in ids {
        if let Err(error) = run_dialog(app, id)
            && let Some(dialog) = app.plugin_menu.dialogs.iter_mut().find(|d| d.id == id)
        {
            dialog.run_when_settled = false;
            dialog.error = Some(error);
        }
    }
}

/// Queue dialog `id`'s request on the control channel's worker, for the design it was opened on.
fn queue(app: &mut SolveApp, id: u64, request: Value, consent: Option<solidcraft_engine::plugin::folders::DialogFolders>) {
    let Some(session) = app.plugin_menu.dialogs.iter().find(|d| d.id == id).map(|d| d.session) else { return };
    let (req, reply) = solidcraft_control::ControlRequest::new("engine.execute", request.clone());
    let ticket = req.ticket.clone();
    let serial = req.serial;
    app.plugin_menu.pending.push((serial, session));
    if let Some(consent) = consent.clone() {
        app.plugin_menu.folder_consents.insert(serial, consent);
    }
    app.control_held.push_back(req);
    if let Some(dialog) = app.plugin_menu.dialogs.iter_mut().find(|d| d.id == id) {
        dialog.running = Some(Running { request, retried: false, consent, serial, reply, ticket, received: None, source_guard: None });
        dialog.revalidated = false;
        dialog.error = None;
        dialog.result = None;
    }
}

/// Give a panel field's newer change to the run still waiting for its last one (#33497): the
/// latest value wins, so quick changes do not line up a run each. Only when that run is the last
/// thing queued, so nothing queued after it, such as a button press, sees a value set later.
fn replace_waiting_change(app: &mut SolveApp, command: &str, params: &Value) -> bool {
    let is_change = |params: &Value| params["ui_event"]["event"] == "change";
    let field = |params: &Value| {
        let event = &params["ui_event"];
        [&params["approval"], &event["panel"], &event["path"], &event["row"]].map(Value::clone)
    };
    let SolveApp { control_held, chat_jobs, plugin_menu, session, .. } = app;
    let Some(waiting) = control_held.back_mut() else { return false };
    let same = plugin_menu.panel_runs.iter().any(|run| run.serial == waiting.serial && run.session == session.uid)
        && !waiting.ticket.is_cancelled()
        && chat_jobs.held.iter().all(|held| held.serial < waiting.serial)
        && waiting.params["command"] == command
        && is_change(params)
        && is_change(&waiting.params["params"])
        && field(&waiting.params["params"]) == field(params);
    if same {
        waiting.params["params"] = params.clone();
        if let Some(run) = plugin_menu.panel_runs.iter_mut().find(|run| run.serial == waiting.serial) {
            run.generation = plugin_menu.panel_generations.get(command).copied().unwrap_or_default();
        }
    }
    same
}

/// Panel actions enter the same namespaced command queue as the control channel.
pub(crate) fn run_panel(app: &mut SolveApp, command: String, params: Value) -> Result<(), String> {
    let generation = app.plugin_menu.panel_generations.entry(command.clone()).or_default();
    *generation = generation.wrapping_add(1);
    run_panel_request(app, command, params, false)
}

fn run_panel_request(app: &mut SolveApp, command: String, params: Value, retried: bool) -> Result<(), String> {
    if !retried && replace_waiting_change(app, &command, &params) {
        return Ok(());
    }
    if app.plugin_menu.panel_runs.len() >= 16 {
        return Err(tr!(app, "prefs.plugin_busy").into());
    }
    let saved = json!({"command":command,"params":params});
    let (request, reply) = solidcraft_control::ControlRequest::new("engine.execute", saved.clone());
    app.plugin_menu.pending.push((request.serial, app.session.uid));
    let generation = app.plugin_menu.panel_generations.get(&command).copied().unwrap_or_default();
    app.plugin_menu.panel_runs.push(PanelRun {
        generation,
        request: saved,
        retried,
        serial: request.serial,
        asked: web_time::Instant::now(),
        session: app.session.uid,
        reply,
        source_guard: None,
        received: None,
    });
    app.control_held.push_back(request);
    Ok(())
}

/// Whether this queued request came from a panel in the active design.
pub(crate) fn is_panel_run(app: &SolveApp, serial: u64) -> bool {
    app.plugin_menu.panel_runs.iter().any(|run| run.serial == serial && run.session == app.session.uid)
}

/// Whether a request is a run the user started from the Plugins menu, not an agent's.
pub(crate) fn is_menu_run(app: &SolveApp, serial: u64) -> bool {
    app.plugin_menu.pending.iter().any(|(s, _)| *s == serial)
}

/// Whether the request with this serial is a panel's run asked for too recently to show as an
/// operation, waiting or running.
pub(crate) fn quiet_panel_run(app: &SolveApp, serial: u64) -> bool {
    app.plugin_menu.panel_runs.iter().any(|run| run.serial == serial && run.asked.elapsed() < PANEL_RUN_SHOWN_AFTER)
}

/// A queued run is for the design its dialog was opened on: refused, when its turn comes, if
/// another design tab is active by then.
pub(crate) fn check_dispatch(app: &mut SolveApp, req: &solidcraft_control::ControlRequest) -> Result<(), String> {
    let Some(at) = app.plugin_menu.pending.iter().position(|(serial, _)| *serial == req.serial) else { return Ok(()) };
    let (_, session) = app.plugin_menu.pending[at];
    if session == app.session.uid {
        // Resolve the lazy design revision before the worker copies this session, so
        // validation and the unchanged live design share the same revision token.
        let guard =
            solidcraft_engine::schema::plugin::FormGuard { document_id: app.session.document_id.clone(), revision: app.session.design_revision() };
        if let Some(run) = app.plugin_menu.panel_runs.iter_mut().find(|run| run.serial == req.serial) {
            run.source_guard = Some(guard.clone());
            run.request = req.params.clone();
        }
        if let Some(running) = app.plugin_menu.dialogs.iter_mut().filter_map(|d| d.running.as_mut()).find(|r| Arc::ptr_eq(&r.ticket, &req.ticket)) {
            running.source_guard = Some(guard);
        }
        Ok(())
    } else {
        app.plugin_menu.pending.remove(at);
        app.plugin_menu.folder_consents.remove(&req.serial);
        Err(tr!(app, "ui.plugin_dialog_other_design").into())
    }
}

/// A menu or panel run's result is in the design: the forms it asked for open against the design
/// it left, not the one it started from (#37179). `before` is the design's revision just before the
/// result went in. When that is not the design the run was computed on, the run keeps its guard, so
/// its forms ask for a review.
pub(crate) fn run_landed(app: &mut SolveApp, serial: u64, before: u64) {
    let State { dialogs, panel_runs, .. } = &mut app.plugin_menu;
    let dialog = dialogs.iter_mut().filter_map(|d| d.running.as_mut()).find(|run| run.serial == serial).map(|run| &mut run.source_guard);
    let panel = panel_runs.iter_mut().find(|run| run.serial == serial).map(|run| &mut run.source_guard);
    if let Some(guard) = dialog.or(panel).and_then(Option::as_mut).filter(|guard| guard.revision == before) {
        guard.revision = app.session.design_revision();
    }
}

/// Only the internal dialog request with this serial can take its consent onto the worker.
pub(crate) fn take_folder_consent(app: &mut SolveApp, serial: u64) -> Option<solidcraft_engine::plugin::folders::DialogFolders> {
    app.plugin_menu.folder_consents.remove(&serial)
}

/// The plugin a run belongs to: its dialog's, or the one its own call names by path or id and by
/// approval. Never found by name, which two plugins can share.
fn run_plugin<'a>(app: &'a SolveApp, dialog: Option<u64>, request: &Value) -> Option<&'a Listed> {
    let State { listed, dialogs, .. } = &app.plugin_menu;
    if let Some(id) = dialog {
        return dialogs.iter().find(|dialog| dialog.id == id).map(|dialog| &dialog.plugin);
    }
    let (path, approval) = (request["params"]["path"].as_str(), request["params"]["approval"].as_str());
    let id = request["command"].as_str()?.split_once('.')?.0;
    listed
        .iter()
        .find(|plugin| path.map_or(plugin.id == id, |path| plugin.path == path) && approval.is_none_or(|approval| plugin.approval == approval))
}

/// The permission `plugin`'s own run was refused for, from the reply's `plugin_error`. A form's run
/// says it with the plugin's name; a run called by the command's name (a panel's action) says which
/// grant is missing, with the plugin's id. A refusal of another plugin that this one ran is not its own.
fn refused_permission<'a>(plugin: &Listed, refusal: &'a Value) -> Option<&'a str> {
    if refusal["kind"] == "permission_denied" {
        return refusal["permission"].as_str().filter(|_| refusal["plugin"] == plugin.name.as_str());
    }
    refusal["grant"].as_str().filter(|_| refusal["plugin"] == plugin.id.as_str())
}

/// The optional folder `plugin`'s run was refused for (`refusal`: the reply's `plugin_error`), when
/// the window can ask for it now.
fn folder_to_ask(app: &SolveApp, plugin: &Listed, refusal: &Value) -> Option<craft_plugin::FilePermission> {
    if app.services.pick_folder.is_none() || app.file_picker_busy() || app.plugin_menu.folder_ask.is_some() {
        return None;
    }
    let (access, name) = refused_permission(plugin, refusal)?.split_once(':')?;
    let folder = plugin.folder_requests.iter().find(|folder| {
        let asked = match access {
            "files.read" => folder.read,
            "files.write" => folder.write,
            _ => false,
        };
        folder.optional && folder.name == name && asked
    })?;
    let granted = app.session.plugin_state.grants.get(&plugin.id).is_some_and(|grants| grants.folders.iter().any(|grant| grant.name == name));
    (!granted).then(|| folder.clone())
}

/// Whether the refused run with this serial is answered with the window that asks for its folder:
/// nothing is reported as failed until the user has answered.
pub(crate) fn asks_for_folder(app: &SolveApp, serial: u64, refusal: &Value) -> bool {
    let session = app.session.uid;
    let State { dialogs, panel_runs, .. } = &app.plugin_menu;
    let dialog = dialogs
        .iter()
        .find(|dialog| dialog.session == session && dialog.running.as_ref().is_some_and(|run| run.serial == serial && !run.retried))
        .map(|dialog| &dialog.plugin);
    let panel = || panel_runs.iter().find(|run| run.serial == serial && run.session == session && !run.retried);
    dialog.or_else(|| run_plugin(app, None, &panel()?.request)).is_some_and(|plugin| folder_to_ask(app, plugin, refusal).is_some())
}

/// Ask for the optional folder a run was refused for. `false`: the refusal stands, and is shown as
/// any other run's is.
fn defer_folder(
    app: &mut SolveApp,
    generation: Option<u64>,
    reply: &Value,
    dialog: Option<u64>,
    request: Value,
    consent: Option<solidcraft_engine::plugin::folders::DialogFolders>,
) -> bool {
    let Some(plugin) = run_plugin(app, dialog, &request).cloned() else { return false };
    let Some(folder) = folder_to_ask(app, &plugin, &reply["plugin_error"]) else { return false };
    let session = app.session.uid;
    let generation = generation.unwrap_or_default();
    if let Some(id) = dialog {
        app.plugin_menu.deferred_dialogs.insert(id);
    }
    app.plugin_menu.folder_ask = Some(FolderAsk { plugin, folder, generation, session, dialog, request, consent, refused: reply.clone() });
    true
}

/// The window before the folder picker: which plugin asks, what for, and that the choice is kept.
fn show_folder_ask(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(ask) = app.plugin_menu.folder_ask.take() else { return };
    if ask.session != app.session.uid {
        if let Some(id) = ask.dialog {
            app.plugin_menu.deferred_dialogs.remove(&id);
        }
        return;
    }
    // Two plugins can share a name: the id then says which one asks.
    let shared = app.plugin_menu.listed.iter().any(|other| other.name == ask.plugin.name && other.id != ask.plugin.id);
    let plugin = if shared { std::format!("{} ({})", ask.plugin.name, ask.plugin.id) } else { ask.plugin.name.clone() };
    let plugin = plugin.as_str();
    let title = tr!("ui.plugin_folder_ask_title", plugin = plugin);
    let access = solidcraft_ui_text::tr_by_id(match (ask.folder.read, ask.folder.write) {
        (true, true) => "prefs.plugin_folder_read_write",
        (false, true) => "prefs.plugin_folder_write",
        _ => "prefs.plugin_folder_read",
    });
    let folder = tr!("prefs.plugin_folder", name = ask.folder.name.as_str(), access = access);
    let purpose = ask.folder.purpose.as_deref().map(|purpose| tr!("ui.plugin_folder_ask_purpose", purpose = purpose));
    let kept = tr!("ui.plugin_folder_ask_kept", plugin = plugin);
    let (closed, action) = ui_kit::Confirm::new(egui::Id::unique("sc_plugin_folder_ask"), "import", &title)
        .actions(tr!("parts_library.choose"), tr!("plugin_install.cancel"), None)
        .show(ctx, true, |ui| {
            let purpose = purpose.as_deref().map(|purpose| ToolField::content("plugin_folder_ask_purpose", Content::Note(purpose)));
            let fields = std::iter::once(ToolField::content("plugin_folder_ask_name", Content::Note(&folder)))
                .chain(purpose)
                .chain(std::iter::once(ToolField::hint("plugin_folder_ask_kept", &kept)));
            render(ui, fields);
        });
    match action {
        ui_kit::Action::Ok => answer_folder_ask(app, ask, true),
        ui_kit::Action::Cancel => answer_folder_ask(app, ask, false),
        _ if closed => answer_folder_ask(app, ask, false),
        _ => app.plugin_menu.folder_ask = Some(ask),
    }
}

/// Open the folder picker, or let the refusal stand when the user chooses no folder.
fn answer_folder_ask(app: &mut SolveApp, ask: FolderAsk, choose: bool) {
    let FolderAsk { plugin, folder, generation, session, dialog, request, consent, refused } = ask;
    if !choose {
        refusal_stands(app, dialog, request, &refused);
        return;
    }
    app.pick_folder("", move |app, path| {
        if session != app.session.uid {
            if let Some(id) = dialog {
                app.plugin_menu.deferred_dialogs.remove(&id);
            }
            return;
        }
        let Some(path) = path else {
            refusal_stands(app, dialog, request, &refused);
            return;
        };
        let params = crate::plugins::folder_grant_params(app, &plugin, &folder, Some(path));
        let (approval, reply) = solidcraft_control::ControlRequest::new("engine.execute", json!({"command":"plugin.approve","params":params}));
        app.control_held.push_back(approval);
        app.plugin_menu.deferred.push(DeferredFolder { generation, reply, session, dialog, request, consent });
    });
}

/// The user chose no folder: the run failed after all, and is reported and kept as any failed run.
fn refusal_stands(app: &mut SolveApp, dialog: Option<u64>, mut request: Value, refused: &Value) {
    // A panel's call names its entry by command; the record goes by the package's path. A call
    // that no longer resolves has no plugin left to keep it for.
    if crate::plugins::normalize_request(&app.session, "engine.execute", &mut request).is_ok() {
        crate::plugin_run_failures::note(&mut app.session, &request, refused);
    }
    deferred_failure(app, dialog, refused);
}

fn deferred_failure(app: &mut SolveApp, id: Option<u64>, reply: &Value) {
    if let Some(id) = id {
        app.plugin_menu.deferred_dialogs.remove(&id);
        if let Some(at) = app.plugin_menu.dialogs.iter().position(|dialog| dialog.id == id) {
            if !app.plugin_menu.dialogs[at].quiet {
                app.plugin_menu.dialogs[at].error = reply["error"].as_str().map(str::to_owned);
                return;
            }
            app.plugin_menu.dialogs.remove(at);
        }
    }
    app.set_status(reply["error"].as_str().unwrap_or_default().to_owned(), true);
}

fn poll_deferred_folders(app: &mut SolveApp) {
    for pending in std::mem::take(&mut app.plugin_menu.deferred) {
        let reply = match pending.reply.try_recv() {
            Ok(reply) => reply,
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                app.plugin_menu.deferred.push(pending);
                continue;
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => json!({"ok":false,"error":tr!("ui.plugin_no_result")}),
        };
        if let Some(id) = pending.dialog {
            app.plugin_menu.deferred_dialogs.remove(&id);
        }
        if pending.session != app.session.uid {
            continue;
        }
        if reply["ok"] != true {
            deferred_failure(app, pending.dialog, &reply);
            continue;
        }
        if let Some(id) = pending.dialog {
            if app.plugin_menu.dialogs.iter().any(|dialog| dialog.id == id && dialog.running.is_some()) {
                continue;
            }
            queue(app, id, pending.request, pending.consent);
            if let Some(running) = app.plugin_menu.dialogs.iter_mut().find(|dialog| dialog.id == id).and_then(|dialog| dialog.running.as_mut()) {
                running.retried = true;
            }
        } else if let Some(command) = pending.request["command"].as_str() {
            if app.plugin_menu.panel_generations.get(command).copied().unwrap_or_default() != pending.generation {
                continue;
            }
            if let Err(error) = run_panel_request(app, command.to_owned(), pending.request["params"].clone(), true) {
                app.set_status(error, true);
            }
        }
    }
}

/// Take the finished runs' replies: an edit closes its dialog, a read shows its result, an error
/// stays in its dialog. A panel action's run opens the forms it asked for, as a dialog's does.
pub(crate) fn poll(app: &mut SolveApp) {
    poll_deferred_folders(app);
    for mut run in std::mem::take(&mut app.plugin_menu.panel_runs) {
        let value = match run.received.take() {
            Some(value) => value,
            None => match run.reply.try_recv() {
                Ok(value) => value,
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    app.plugin_menu.panel_runs.push(run);
                    continue;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    app.set_status(tr!(app, "ui.plugin_no_result").to_owned(), true);
                    continue;
                }
            },
        };
        if value.get("ok") != Some(&Value::Bool(true)) {
            if !run.retried && run.session == app.session.uid && defer_folder(app, Some(run.generation), &value, None, run.request, None) {
                continue;
            }
            if let Some(reason) = panel_refusal_reason(&value) {
                app.set_localized_status(reason, false);
            } else {
                let error = value.get("error").and_then(Value::as_str).unwrap_or_else(|| tr!("ui.plugin_no_result"));
                app.set_status(tr!("ui.plugin_dialog_failed", error = error), true);
            }
            continue;
        }
        // A requested form can hold picks from the action's own design: it opens once that design
        // is in front, and not at all once that design is closed.
        if run.session != app.session.uid {
            if crate::documents::render_owner(app, run.session).is_some() {
                run.received = Some(value);
                app.plugin_menu.panel_runs.push(run);
            }
            continue;
        }
        open_requested_forms(app, &value, run.source_guard.take());
    }
    let ids: Vec<u64> = app.plugin_menu.dialogs.iter().map(|d| d.id).collect();
    for id in ids {
        if let Some(dialog) = app.plugin_menu.dialogs.iter_mut().find(|d| d.id == id) {
            poll_file(dialog);
        }
        let refresh_hook = app.plugin_menu.dialogs.iter().find(|d| d.id == id).is_some_and(|d| {
            d.session == app.session.uid
                && d.source.is_some()
                && d.file_job.is_none()
                && !d.file_failed
                && (d.file.is_none() || (d.has_hook && d.hook_values.as_ref() != Some(&dialog_values(d))))
        });
        if refresh_hook {
            start_file_job(app, id);
        }
        poll_dialog(app, id);
    }
}

/// A normal refusal (`invalid-input` or `unsupported`) from a plugin panel action's entry:
/// its reason is shown as a plain message, not as a failure offering a bug report (#29069).
/// Host-internal wire and package fields stay real failures.
fn panel_refusal_reason(reply: &Value) -> Option<String> {
    let plugin_error = reply.get("plugin_error")?;
    let kind = plugin_error.get("kind").and_then(Value::as_str)?;
    match kind {
        "invalid_input" => {
            if plugin_error.get("field").and_then(Value::as_str).is_some_and(is_host_wire_field) {
                return None;
            }
        }
        "unsupported" => {}
        _ => return None,
    }
    let reason = plugin_error
        .get("reason")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|reason| !reason.is_empty())
        .or_else(|| reply.get("error").and_then(Value::as_str).map(str::trim).filter(|reason| !reason.is_empty()))
        .unwrap_or_else(|| tr!("ui.plugin_no_result"));
    Some(reason.to_owned())
}

/// Host-detected package and wire fields whose `invalid-input` errors indicate a broken plugin
/// protocol exchange rather than a normal user-facing refusal.
fn is_host_wire_field(field: &str) -> bool {
    matches!(field, "component" | "stack_bytes" | "approval" | "result" | "ui" | "ui_event" | "form" | "progress")
        || field.starts_with("ui.")
        || field.starts_with("user-storage")
}

fn poll_dialog(app: &mut SolveApp, id: u64) {
    let Some(at) = app.plugin_menu.dialogs.iter().position(|d| d.id == id) else { return };
    // An unseen run's design was closed: nothing is left to show its reply on, as for a panel's.
    let session = app.plugin_menu.dialogs[at].session;
    let closed = app.plugin_menu.dialogs[at].quiet && crate::documents::render_owner(app, session).is_none();
    let dialog = &mut app.plugin_menu.dialogs[at];
    let Some(running) = &mut dialog.running else { return };
    let reply = match running.received.take() {
        Some(reply) => reply,
        None => match running.reply.try_recv() {
            Ok(reply) => reply,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => json!({"ok":false,"error":tr!("ui.plugin_no_result")}),
        },
    };
    app.plugin_menu.folder_consents.remove(&running.serial);
    if reply["ok"] != true {
        let retry = (!running.retried && session == app.session.uid).then(|| (running.request.clone(), running.consent.clone()));
        dialog.running = None;
        if let Some((request, consent)) = retry
            && defer_folder(app, None, &reply, Some(id), request, consent)
        {
            return;
        }
        let dialog = &mut app.plugin_menu.dialogs[at];
        let error = reply["error"].as_str().unwrap_or_default();
        let error = error.strip_prefix("plugin: ").unwrap_or(error);
        let failed = tr!("ui.plugin_dialog_failed", error = error);
        if !dialog.quiet {
            dialog.error = Some(failed);
            return;
        }
        // No dialog to say it in: a refusal or failure is said as a panel action's is.
        app.plugin_menu.dialogs.remove(at);
        match panel_refusal_reason(&reply) {
            Some(reason) => app.set_localized_status(reason, false),
            None => app.set_status(failed, true),
        }
        return;
    }
    // A successful entry can request forms containing picks from its own design. Hold
    // both those requests and validation replies until that same session is active.
    if dialog.session != app.session.uid {
        if closed {
            app.plugin_menu.dialogs.remove(at);
        } else {
            running.received = Some(reply);
        }
        return;
    }
    let source_guard = running.source_guard.clone();
    dialog.running = None;
    if let Some(validation) = reply.pointer("/result/form_validation") {
        if let Some(revision) = validation.get("revision").and_then(Value::as_u64)
            && let Some(guard) = &mut dialog.form_guard
        {
            guard.revision = revision;
        }
        dialog.revalidated = validation.get("changed") == Some(&Value::Bool(true));
        dialog.changed |= dialog.revalidated;
        return;
    }
    if let Some(messages) = reply.pointer("/result/messages").and_then(Value::as_array) {
        for m in messages {
            let level = m.get("level").and_then(Value::as_str).unwrap_or("info");
            let text = m.get("message").and_then(Value::as_str).unwrap_or_default();
            let is_error = level == "error";
            app.messages.push(text, is_error, crate::now_ms());
        }
    }
    if dialog.writes.is_some() {
        let path = reply.pointer("/result/path").and_then(Value::as_str).unwrap_or_default().to_owned();
        let notes: Vec<String> =
            reply.pointer("/result/warnings").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
        app.plugin_menu.dialogs.remove(at);
        let mut done = tr!("plugin_export.done", path = crate::display_user_path(&path));
        for note in notes {
            done = std::format!("{done} · {}", crate::i18n::tr_diagnostic(&note));
        }
        app.set_localized_status(done, false);
        return;
    }
    if dialog.read && dialog.quiet {
        // A read with no dialog shows its result where the plugin puts it, such as its panel.
        app.plugin_menu.dialogs.remove(at);
        open_requested_forms(app, &reply, source_guard);
        return;
    }
    if dialog.read {
        let result = reply.pointer("/result/result").cloned().unwrap_or(Value::Null);
        dialog.result = Some(serde_json::to_string_pretty(&result).unwrap_or_default());
        let reopen = reply.pointer("/result/forms").and_then(Value::as_array).is_some_and(|forms| {
            forms.iter().any(|f| {
                f.get("plugin").and_then(Value::as_str) == Some(dialog.plugin.id.as_str())
                    && f.get("entry").and_then(Value::as_str) == Some(dialog.entry.as_str())
            })
        });
        if reopen {
            app.plugin_menu.dialogs.remove(at);
        }
        open_requested_forms(app, &reply, source_guard);
        return;
    }
    let mut done = tr!("ui.plugin_dialog_done", entry = &dialog.label);
    if let Some(last_warn) = reply
        .pointer("/result/messages")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .rfind(|m| m.get("level").and_then(Value::as_str) == Some("warn") || m.get("level").and_then(Value::as_str) == Some("error"))
        .and_then(|m| m.get("message").and_then(Value::as_str))
    {
        done = format!("{done} · {last_warn}");
    }
    app.plugin_menu.dialogs.remove(at);
    app.set_status(done, false);
    open_requested_forms(app, &reply, source_guard);
}

fn open_requested_forms(app: &mut SolveApp, reply: &Value, source_guard: Option<solidcraft_engine::schema::plugin::FormGuard>) {
    if let Some(forms) = reply.pointer("/result/forms").and_then(Value::as_array) {
        let Some(guard) = source_guard else {
            if !forms.is_empty() {
                app.set_status(tr!(app, "ui.plugin_no_result").to_owned(), true);
            }
            return;
        };
        for form in forms {
            if let (Some(plugin), Some(entry), Some(params)) =
                (form.get("plugin").and_then(Value::as_str), form.get("entry").and_then(Value::as_str), form.get("params"))
                && let Err(error) = open_form_with_guard(app, plugin, entry, params, guard.clone())
            {
                app.set_status(error, true);
            }
        }
    }
}

/// Draw every open entry dialog, each in its own window.
pub(crate) fn show(app: &mut SolveApp, ctx: &egui::Context) {
    poll(app);
    sync_picks(app);
    poll_hooks(app, ctx);
    run_settled(app);
    app.plugin_menu.previewed = preview_commands(app).map(|(id, _, _)| id);
    // The first dialog takes the docked feature card, like a built-in tool, unless a built-in
    // tool's dialog holds it; any other open dialog floats.
    // Redefine Sketch Plane's card sits there too, outside `app.dialog`.
    let mut dock_free = (app.dialog.is_none() || picking(app).is_some()) && app.tree.redefine.is_none();
    for mut dialog in std::mem::take(&mut app.plugin_menu.dialogs) {
        // An entry that left its dialog out runs unseen and takes no room.
        if dialog.quiet || dialog.sketch_faces.is_some() {
            app.plugin_menu.dialogs.push(dialog);
            continue;
        }
        let id = dialog.id;
        let docked = std::mem::take(&mut dock_free);
        let (stays, run_it, claim) = show_dialog(app, ctx, &mut dialog, docked);
        if !stays {
            continue;
        }
        app.plugin_menu.dialogs.push(dialog);
        // A selection field clicked while the viewport picks for something else.
        if let Some((field, listed)) = claim
            && !start_picking_listed(app, id, field, listed)
        {
            app.set_status(tr!(app, "ui.plugin_dialog_finish_tool").to_owned(), true);
        }
        if run_it
            && let Err(error) = run_dialog(app, id)
            && let Some(dialog) = app.plugin_menu.dialogs.iter_mut().find(|d| d.id == id)
        {
            dialog.error = Some(error);
        }
    }
    show_folder_ask(app, ctx);
    sync_picks(app);
    start_newly_available_picking(app);
}

/// A selection field clicked while another one has the viewport: its index among the dialog's
/// selection fields, and whether its list of picks was opened.
type Claim = Option<(usize, bool)>;

/// An entry keeps its window across reopenings on the same design. A transient dialog serial
/// changes every time, which used to discard the moved position (#18684). The design identity
/// also prevents two documents' dialogs for the same plugin entry from sharing one window.
fn dialog_window_id(dialog: &EntryDialog, remember_position: bool) -> egui::Id {
    let id = egui::Id::unique("sc_plugin_entry");
    if remember_position { id.with((dialog.plugin.id.as_str(), dialog.entry.as_str(), dialog.session)) } else { id.with(dialog.id) }
}

/// The docked feature card a dialog is drawn in, where built-in tools draw theirs: the card, its
/// drag key, how far it was dragged and where it docks. None when the view has no room for one.
/// The drag belongs to the window: with "remember position" a reopened entry keeps it.
fn docked_card<'a>(
    app: &SolveApp,
    ctx: &egui::Context,
    window_id: egui::Id,
    title: &'a str,
) -> Option<(ui_kit::Panel<'a>, String, egui::Vec2, egui::Pos2)> {
    let vp = crate::agent_chat::tool_space(app, crate::shell::content_rect(app, app.viewport.rect.unwrap_or_else(|| ctx.content_rect())));
    if !vp.is_finite() || !vp.is_positive() {
        return None;
    }
    let placement = crate::shell::editor_space(app, vp);
    let side = crate::frame::Side::Right;
    let docked = egui::pos2(side.anchor_x(placement), crate::shell::panel_top(app, placement, placement.bottom(), side));
    let drag_key = format!("sc_plugin_dialog_{:x}", window_id.value());
    let moved = crate::frame::dock_offset_of(ctx, &drag_key, window_id.value());
    let drag_bounds = crate::shell::tool_drag_rect(app, vp);
    let anchor = crate::frame::offset_anchor(docked, moved, drag_bounds, side);
    let t = solidcraft_theme::Tokens::get();
    let grow_key = window_id.with("label_grow");
    let label_grow = ctx.data(|d| d.get_temp::<f32>(grow_key)).unwrap_or(0.0).min((vp.width() - t.space_24 - t.form_card_width).max(0.0));
    // The card also widens so its dropdowns show their longest choice in full, up to twice a
    // card (#30979). The card publishes the absolute width needed from text metrics rather than
    // a per-frame delta, so long labels and fractional display scales settle without oscillating.
    let room = (vp.width() - t.space_24 - t.form_card_width - label_grow).max(0.0);
    let choice_grow = card_choice_growth(ctx, grow_key, t.form_card_width + label_grow, t.form_card_width.min(room));
    let max_width = (docked.x - drag_bounds.left()).max(crate::frame::DIALOG_MIN_W);
    let width = (t.form_card_width + label_grow + choice_grow).min(max_width);
    note_card_grown(ctx, window_id, width - t.form_card_width);
    let panel = ui_kit::Panel::new(title, window_id, anchor, drag_bounds, side, ui_kit::Panel::feature_frame(ctx, app.ui.layout, side))
        .width(width)
        .grow_label(grow_key, t.form_card_width);
    Some((panel, drag_key, moved, docked))
}

/// Where a docked card keeps how much wider than a plain card it was last drawn.
const CARD_GROWN: &str = "card_grown";

/// How much a docked card `width` wide widens this pass for its dropdowns to show their longest
/// choice in full: `most` at most. `grow_key` is the card's [`ui_kit::Panel::grow_label`]. The
/// caller tells [`note_card_grown`] the width it then gives.
pub(crate) fn card_choice_growth(ctx: &egui::Context, grow_key: egui::Id, width: f32, most: f32) -> f32 {
    let choice_width = ctx.data(|d| d.get_temp::<f32>(ui_kit::Panel::choice_width_key(grow_key))).unwrap_or(0.0);
    (choice_width - width).clamp(0.0, most.max(0.0))
}

/// Keep how much wider than a plain card the docked card `card` is drawn this pass.
pub(crate) fn note_card_grown(ctx: &egui::Context, card: egui::Id, grown: f32) {
    ctx.data_mut(|d| d.insert_temp(card.with(CARD_GROWN), grown));
}

/// After a docked card is drawn: ask for another frame while its width or dropdown requirement
/// still changes from frame to frame. Only the pass that is shown counts: one that egui draws
/// again can have another width. `grow_key` is the card's [`ui_kit::Panel::grow_label`].
pub(crate) fn settle_docked_card(ctx: &egui::Context, card: egui::Id, grow_key: egui::Id) {
    if ctx.will_discard() {
        return;
    }
    let t = solidcraft_theme::Tokens::get();
    let shown_key = card.with("card_grown_shown");
    let (grown, choice, shown) = ctx.data(|d| {
        (
            d.get_temp::<f32>(card.with(CARD_GROWN)).unwrap_or(0.0),
            d.get_temp::<f32>(ui_kit::Panel::choice_width_key(grow_key)).unwrap_or(0.0).max(t.form_card_width),
            d.get_temp::<(f32, f32)>(shown_key),
        )
    });
    if shown.is_none_or(|(shown_grown, shown_choice)| (grown - shown_grown).abs() > 0.5 || (choice - shown_choice).abs() > 0.5) {
        ctx.data_mut(|d| d.insert_temp(shown_key, (grown, choice)));
        ctx.request_repaint();
    }
}

/// Draw one dialog. Returns whether it stays open, whether Run was pressed, and a selection field
/// that asks for the viewport's picks.
fn show_dialog(app: &mut SolveApp, ctx: &egui::Context, dialog: &mut EntryDialog, docked: bool) -> (bool, bool, Claim) {
    if dialog.session != app.session.uid
        && let Ok(mut validation) = dialog.validation.lock()
    {
        validation.running = None;
    }
    if (!dialog.preview || dialog.font_preview.is_none() || dialog.session != app.session.uid)
        && let Ok(mut validation) = dialog.preview_validation.lock()
    {
        validation.running = None;
    }
    if let Some(guard) = &dialog.form_guard
        && dialog.session == app.session.uid
    {
        let changed = guard.document_id != app.session.document_id || guard.revision != app.session.design_revision();
        dialog.changed |= changed;
        if changed {
            dialog.revalidated = false;
        }
    }
    if let Some(fields) = &mut dialog.fields {
        refresh_conditions(fields);
    }
    let ready = dialog.ready(app);
    let running = dialog.busy() || dialog.file_job.is_some();
    if dialog.running.as_ref().is_some_and(|running| running.received.is_none())
        || dialog.file_job.is_some()
        || dialog.validation.lock().ok().is_some_and(|v| v.running.is_some())
        || dialog.preview_validation.lock().ok().is_some_and(|v| v.running.is_some())
        || dialog.hook.as_ref().is_some_and(|h| h.pending.is_some())
    {
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
    }
    // Just the command's own title ("Gears"): no plugin or menu name after it.
    let title = dialog.label.clone();
    let run_key = if dialog.opens.is_some() {
        if dialog.source.is_some() { "ui.plugin_dialog_open_file" } else { "ui.plugin_dialog_choose_file" }
    } else if dialog.files_output {
        "plugin_export.folder"
    } else if dialog.writes.is_some() {
        "plugin_export.button"
    } else if dialog.form_guard.is_some() {
        "ui.plugin_edit_apply"
    } else {
        "ui.plugin_dialog_run"
    };
    let run_label =
        dialog.submit_label.as_deref().filter(|_| run_key == "ui.plugin_dialog_run").map_or_else(|| app.tr_by_id(run_key).to_owned(), str::to_owned);
    let close_label = (if dialog.read { tr!(app, "ui.close") } else { tr!(app, "ui.cancel") }).to_owned();
    let mut browse = None;
    let mut choose_file = false;
    // This dialog's picker, when the viewport picks into its fields: drawn here, then put back.
    let mut picker = if picking(app) == Some(dialog.id) { app.dialog.take() } else { None };
    let mut claim = None;
    let icon = dialog.icon.clone();
    let zip_label = tr!(app, "plugin_export.zip").to_owned();
    let header = ToolHeader { icon: &icon, title: &title };
    let actions = ToolActions {
        accept: Some(&run_label),
        cancel: &close_label,
        secondary: dialog.files_output.then_some(SecondaryAction::AlternateAccept(&zip_label)),
        valid: ready.is_ok(),
        applying: running,
    };
    let window_id = dialog_window_id(dialog, app.preferences.plugin_remember_dialog_position);
    let docked_card = docked.then(|| docked_card(app, ctx, window_id, &title)).flatten();
    let mut draw = |ui: &mut egui::Ui| {
        if let Some(source) = &dialog.source {
            let name = dialog
                .file
                .as_ref()
                .map(|f| f.name.as_str())
                .unwrap_or_else(|| Path::new(source).file_name().and_then(|n| n.to_str()).unwrap_or_default());
            render(
                ui,
                [
                    ToolField::content("plugin_file", Content::Note(name)),
                    ToolField::action("change_file", app.tr_by_id("ui.plugin_dialog_change_file"), true, &mut choose_file)
                        .target("plugin_dialog:change_file"),
                ],
            );
            if dialog.file_job.is_some() {
                render(ui, [ToolField::status("reading_file", app.tr_by_id("ui.plugin_dialog_reading_file"))]);
            }
        }
        browse = body(app, ui, dialog, ready.as_ref().err(), &mut picker, &mut claim);
        if dialog.files_output {
            render(
                ui,
                [ToolField::toggle("replace_files", tr!(app, "plugin_export.replace"), &mut dialog.replace_existing)
                    .enabled(!running)
                    .target("plugin_dialog:replace")],
            );
        }
        if dialog.fields.is_some() {
            let mut reset = false;
            render(
                ui,
                [ToolField::action("restore_defaults", tr!(app, "ui.plugin_importer_restore_defaults"), !running, &mut reset)
                    .target("plugin_dialog:defaults")],
            );
            if dialog.opens.is_some() {
                render(
                    ui,
                    [ToolField::toggle("remember_settings", tr!(app, "ui.plugin_importer_remember"), &mut dialog.remember)
                        .enabled(!running)
                        .target("plugin_dialog:remember")],
                );
            }
            if reset {
                restore_defaults(dialog);
                if let Some(picker) = &mut picker {
                    picker.inputs = dialog.selection_inputs();
                }
            }
        }
    };
    let (closed, action) = match docked_card {
        Some((panel, drag_key, moved, docked)) => {
            let host = ToolHost::new(panel, header, actions, &drag_key, moved, docked);
            let mut shown = (false, ui_kit::Action::None);
            let mut open = true;
            let card = host.panel.window(ctx).open(&mut open).show(ctx, |ui| {
                shown = host.show(ui, None, |ui| {
                    draw(ui);
                    ui_kit::ComputeStatus { text: None, busy: false, applying: running }
                });
            });
            settle_docked_card(ctx, window_id, window_id.with("label_grow"));
            // Under the name a built-in tool's docked card goes by.
            if let Some(card) = card {
                crate::scenario::publish_rect("dialog:outer", card.response.rect);
            }
            (shown.0 || !open, shown.1)
        }
        None => ToolHost::window(ctx, window_id, header, actions, draw),
    };
    if let Some(mut picker) = picker {
        take_picks(dialog, &picker, &app.session.doc.clone());
        if dialog.picker_fields != dialog.selection_keys() {
            let active = dialog.picker_fields.get(picker.active).cloned();
            let listed = picker.listed.and_then(|i| dialog.picker_fields.get(i)).cloned();
            picker.inputs = dialog.selection_inputs();
            picker.active = active.and_then(|key| dialog.picker_fields.iter().position(|k| k == &key)).unwrap_or(usize::MAX);
            picker.listed = listed.and_then(|key| dialog.picker_fields.iter().position(|k| k == &key));
            picker.list_hover = None;
        }
        app.dialog = Some(picker);
    }
    for (handle, key) in [("plugin_dialog:run", "dialog:ok"), ("plugin_dialog:cancel", "dialog:cancel")] {
        if let Some(at) = crate::scenario::handle_at(key) {
            crate::scenario::publish_handle(handle, at);
        }
    }
    if closed || action == ui_kit::Action::Cancel {
        // A run still computing is stopped: nothing of it is applied.
        if let Some(running) = &dialog.running {
            running.ticket.stop();
            app.plugin_menu.folder_consents.remove(&running.serial);
        }
        return (false, false, None);
    }
    if choose_file {
        pick_entry_file(app, &dialog.plugin, &dialog.entry, Some(dialog.id));
    }
    if let Some(key) = browse {
        let id = dialog.id;
        let file_dialog =
            dialog.fields.as_ref().and_then(|fields| fields.iter().find(|(field, _)| field.key == key)).and_then(|(field, _)| field.file_dialog);
        match file_dialog {
            Some(true) => app.pick_save("", &[], move |app, path| apply_browsed_run_file(app, id, &key, path)),
            Some(false) => app.pick_file("", &[], move |app, path| apply_browsed_run_file(app, id, &key, path)),
            None => app.pick_folder("", move |app, path| {
                if let Some(path) = path {
                    apply_browsed_folder(app, id, &key, path);
                }
            }),
        }
    }
    let run = action == ui_kit::Action::Ok || (dialog.files_output && action == ui_kit::Action::Apply);
    if run && dialog.files_output {
        dialog.zip_target = action == ui_kit::Action::Apply;
    }
    (true, run, claim)
}

/// Resets the values to the schema's; the **Remember these options** checkbox keeps its state. A
/// dialog that has chosen its file reads that file's defaults again.
fn restore_defaults(dialog: &mut EntryDialog) {
    let Some(entry) = dialog.plugin.entries.iter().find(|entry| entry.name == dialog.entry) else { return };
    let mut defaults = form(&entry.input_schema);
    // Keep declared order and the active picker's field indices stable.
    if let (Some(fields), Some(defaults)) = (&dialog.fields, &mut defaults) {
        defaults.sort_by_key(|(field, _)| fields.iter().position(|(old, _)| old.key == field.key).unwrap_or(usize::MAX));
    }
    dialog.fields = defaults;
    dialog.error = None;
    dialog.prefill_extra = None;
    if let Some(hook) = &mut dialog.hook {
        hook.generation = hook.generation.wrapping_add(1);
        hook.submitted = None;
        // Keep an older worker until it completes; its generation is now stale.
        hook.note = false;
        hook.observed = dialog.fields.iter().flatten().map(|(_, input)| input.clone()).collect();
        hook.changed_at = crate::now_ms() - 120.0;
    }
    if dialog.source.is_some() {
        dialog.file_generation = dialog.file_generation.saturating_add(1);
        dialog.file = None;
        dialog.file_job = None;
        dialog.file_failed = false;
        dialog.has_hook = false;
        dialog.hook_values = None;
    }
}

/// Write a picked folder into that dialog's directory field. A missing picker answers nothing.
fn apply_browsed_run_file(app: &mut SolveApp, id: u64, key: &str, path: Option<String>) {
    let Some(dialog) = app.plugin_menu.dialogs.iter_mut().find(|dialog| dialog.id == id) else { return };
    let Some((field, Input::Text(text))) = dialog.fields.as_mut().and_then(|fields| fields.iter_mut().find(|(field, _)| field.key == key)) else {
        return;
    };
    if field.file_dialog.is_some() {
        *text = path.unwrap_or_default();
        field.edited = true;
        field.folder_chosen = true;
    }
}

fn apply_browsed_folder(app: &mut SolveApp, id: u64, key: &str, path: String) {
    let Some(dialog) = app.plugin_menu.dialogs.iter_mut().find(|dialog| dialog.id == id) else { return };
    let Some(fields) = dialog.fields.as_mut() else { return };
    let Some((field, input)) = fields.iter_mut().find(|(field, _)| field.key == key) else { return };
    if matches!(field.kind, Kind::Text { directory: true, .. })
        && let Input::Text(text) = input
    {
        *text = path;
        field.edited = true;
        field.folder_chosen = true;
    }
}

/// Draws the dialog. Returns the key of a directory field whose Browse button was pressed.
/// Give each field with `x-solidcraft-unit-from` the current value of the choice it names as
/// its unit suffix, or its own unit while that choice has nothing chosen.
fn follow_units(fields: &mut [(Field, Input)]) {
    let chosen: Vec<(String, String)> = fields
        .iter()
        .filter_map(|(field, input)| match (&field.kind, input) {
            (Kind::Choice { values, .. }, Input::Choice(Some(i))) => Some((field.key.clone(), values.get(*i)?.clone())),
            _ => None,
        })
        .collect();
    for (field, _) in fields.iter_mut() {
        let Some(source) = field.layout.unit_from.as_deref() else { continue };
        let value = chosen.iter().find(|(key, _)| key == source).map(|(_, value)| value.clone());
        if let Kind::Number { unit, .. } | Kind::Integer { unit, .. } = &mut field.kind {
            *unit = value.or_else(|| field.layout.unit.clone());
        }
    }
}

/// Give each length field the design's units, which a length typed into it is read in.
fn follow_length_units(fields: &mut [(Field, Input)], units: &str) {
    let (scale, _) = crate::prefs::unit_scale(units);
    for (field, _) in fields.iter_mut() {
        field.length_scale = form_fields::is_length(field).then_some(scale);
    }
}

/// What the host's own checks find wrong in a run form, at the field it is about, as the
/// built-in dialogs say it: every value its schema refuses (`true`: drawn as an error), and the
/// first required field still empty, the one Run waits for (`false`: drawn as a status). Hidden
/// fields send nothing and say nothing.
fn run_field_messages(fields: &[(Field, Input)]) -> std::collections::BTreeMap<String, (String, bool)> {
    let mut messages = std::collections::BTreeMap::new();
    let mut waits = false;
    for (field, input) in fields.iter().filter(|(f, _)| f.visible) {
        match params(&[(field.clone(), input.clone())]) {
            Err(Problem::Invalid(label)) => {
                messages.insert(field.key.clone(), (tr!("ui.plugin_dialog_invalid", field = &label), true));
            }
            Err(Problem::Missing(label)) if !waits => {
                waits = true;
                messages.insert(field.key.clone(), (tr!("ui.plugin_dialog_missing", field = &label), false));
            }
            _ => {}
        }
    }
    messages
}

fn body(
    app: &SolveApp,
    ui: &mut egui::Ui,
    dialog: &mut EntryDialog,
    why_not: Option<&String>,
    picker: &mut Option<crate::dialogs::Dialog>,
    claim: &mut Claim,
) -> Option<String> {
    let field_errors: std::collections::BTreeMap<String, (String, bool)> = match dialog.form_guard {
        Some(_) => dialog.field_errors(app).into_iter().map(|(key, error)| (key, (error, true))).collect(),
        None => dialog.fields.as_deref().map(run_field_messages).unwrap_or_default(),
    };
    let id = dialog.id;
    let plugin = &dialog.plugin;
    // What this command is for, when its schema says so; the plugin's own name, version and
    // description belong in Preferences › Plugins, not above every form (#23388).
    if let Some(purpose) = command_description(plugin, &dialog.entry) {
        render(ui, [ToolField::content("entry_description", Content::Note(purpose))]);
    }
    let missing = missing_groups(app, plugin);
    let other_design = dialog.session != app.session.uid;
    if other_design {
        render(ui, [ToolField::warning("other_design", tr!(app, "ui.plugin_dialog_other_design"))]);
    } else if !shown(app, plugin) {
        render(ui, [ToolField::warning("disabled", tr!(app, "ui.plugin_dialog_disabled"))]);
    } else if !missing.is_empty() {
        let asks = tr!("ui.plugin_dialog_needs_groups", groups = &missing.join(", "));
        render(ui, [ToolField::warning("missing_groups", &asks)]);
    }
    let editable = !dialog.busy() && dialog.file_job.is_none();
    // A failed preview says why at the top, above the fields, where it is seen without scrolling.
    if let Some(error) = preview_error(app, dialog) {
        render(ui, [ToolField::error_status("preview_failed", &tr!("ui.plugin_dialog_preview_failed", error = error))]);
    }
    let mut browse = None;
    dialog.font_preview = None;
    match dialog.fields.as_mut() {
        None => {
            render(ui, [ToolField::warning("unsupported", tr!(app, "ui.plugin_dialog_unsupported"))]);
        }
        Some(fields) if fields.is_empty() => {
            render(ui, [ToolField::content("plugin_no_inputs", Content::Note(tr!(app, "ui.plugin_dialog_no_inputs")))]);
        }
        Some(fields) => {
            follow_units(fields);
            follow_length_units(fields, &app.session.doc.units);
            ui.add_enabled_ui(editable, |ui| {
                let mut picks = 0;
                // Whether the fields under the last collapsible heading are folded away.
                let mut folded = false;
                for (field, input) in fields.iter_mut() {
                    let pick_index = picks;
                    // A heading ends the previous section even while a condition hides it.
                    if let Some(title) = field.layout.section.as_deref() {
                        folded = false;
                        // The heading itself hides with its field.
                        if field.visible && title.is_empty() {
                            render(ui, [ToolField::content(&format!("plugin_dialog:{}", field.key), Content::Divider)]);
                        } else if field.visible && field.layout.collapsible {
                            let default_open = !field.layout.section_folded;
                            let mut open = default_open;
                            render(
                                ui,
                                [ToolField::content(
                                    &format!("section:{}", field.key),
                                    Content::Disclosure { label: title, default_open, expanded: &mut open },
                                )],
                            );
                            folded = !open;
                        } else if field.visible {
                            render(ui, [ToolField::content(&format!("section:{}", field.key), Content::Heading(title))]);
                        }
                    }
                    // A folded field that Run would refuse is still drawn, so its problem is never hidden.
                    let refused = || field_errors.contains_key(&field.key) || params(&[(field.clone(), input.clone())]).is_err();
                    if !field.visible || (folded && !refused()) {
                        if matches!(input, Input::Selection(_)) {
                            picks += 1;
                        }
                        continue;
                    }
                    let before = input.clone();
                    let mut row_edited = false;
                    // A preview error can appear above the row during an edit. Keep its widget
                    // identity tied to the dialog and schema key throughout the edit or drag.
                    let scope = egui::UiBuilder::new().scope_id(egui::Id::unique(("plugin_dialog_field", id, &field.key)));
                    ui.scope_builder(scope, |ui| {
                        if !field.enabled {
                            ui.disable();
                        }
                        if let Input::Selection(items) = input {
                            let slot = picker.as_ref().and_then(|_| dialog.picker_fields.iter().position(|key| key == &field.key));
                            let mut idle = None;
                            let (index, target) = if let Some(index) = slot { (index, &mut *picker) } else { (pick_index, &mut idle) };
                            selection_row(app, ui, id, index, field, items, target, claim);
                        } else {
                            let (browsed, edited, highlighted) = form_fields::field_row(app, ui, plugin, field, input);
                            if let Some(font) = highlighted {
                                dialog.font_preview = Some((field.key.clone(), font));
                            }
                            row_edited |= edited;
                            if browsed {
                                browse = Some(field.key.clone());
                            }
                        }
                    });
                    field.edited |= row_edited || *input != before;
                    field.folder_chosen |= row_edited || *input != before;
                    if matches!(input, Input::Selection(_)) {
                        picks += 1;
                    }
                    if let Some(hint) = &field.hint {
                        render(ui, [ToolField::status(&format!("hint:{}", field.key), hint)]);
                    }
                    if let Some((message, error)) = field_errors.get(&field.key) {
                        let row = format!("error:{}", field.key);
                        render(ui, [if *error { ToolField::error_status(&row, message) } else { ToolField::status(&row, message) }]);
                    }
                    if field.grant_read {
                        render(
                            ui,
                            [ToolField::content(
                                &format!("folder_read_once:{}", field.key),
                                Content::Note(tr!(app, "ui.plugin_dialog_folder_read_once")),
                            )],
                        );
                    }
                    if let Some(url) = field.layout.help.as_deref() {
                        render(
                            ui,
                            [ToolField::content(&format!("help:{}", field.key), Content::Link { label: tr!(app, "ui.plugin_dialog_help"), url })
                                .target(&format!("plugin_dialog:help:{}", field.key))],
                        );
                    }
                }
            });
            refresh_conditions(fields);
        }
    }
    // Preview: a command that edits the design, as the native tools have it.
    if !dialog.read && !dialog.job && !dialog.no_preview && dialog.opens.is_none() && dialog.fields.is_some() {
        render(ui, [ToolField::toggle("plugin_preview", app.tr_label("Preview"), &mut dialog.preview).enabled(editable)]);
        // A slow preview says it is being made (#29076); a fast one shows no line, so the rows
        // under it do not jump.
        if dialog.preview && app.plugin_menu.previewed == Some(dialog.id) && app.preview.plugin_working_for(PREVIEW_WORKING_MS) {
            render(ui, [ToolField::status("plugin_preview_working", tr!(app, "ui.plugin_preview_working"))]);
        }
    }
    if dialog.changed {
        let key = if dialog.revalidated { "ui.plugin_edit_revalidated" } else { "ui.plugin_edit_changed" };
        render(ui, [ToolField::warning("model_changed", app.tr_by_id(key))]);
    }
    if let Some(hook) = &dialog.hook {
        if hook.note {
            render(ui, [ToolField::status("hook_unavailable", tr!(app, "ui.plugin_hook_unavailable"))]);
        } else if hook.pending.is_some() && crate::now_ms() - hook.changed_at >= 500.0 {
            // A fast hook shows no status line, so the rows under the fields do not move.
            render(ui, [ToolField::status("hook_waiting", tr!(app, "ui.plugin_hook_waiting"))]);
        }
    }
    if dialog.picks_cleared {
        render(ui, [ToolField::warning("picks_cleared", tr!(app, "ui.plugin_dialog_picks_cleared"))]);
    }
    if dialog.running.as_ref().is_some_and(|running| running.received.is_none()) {
        render(ui, [ToolField::status("running", tr!(app, "ui.plugin_dialog_running"))]);
    } else if let Some(error) = &dialog.error {
        render(ui, [ToolField::error_status("plugin_error", error)]);
        if dialog.error_seen.as_ref() != Some(error) {
            ui.scroll_to_cursor(Some(egui::Align::Max));
        }
    } else if let Some(why) = why_not
        && dialog.fields.is_some()
        // Said at its field already; a message for no drawn field (an edit form's check of
        // the whole input) still goes here.
        && !field_errors.iter().any(|(key, (message, _))| {
            message == why && dialog.fields.iter().flatten().any(|(field, _)| field.visible && &field.key == key)
        })
        && shown(app, plugin)
        && !other_design
        && missing.is_empty()
    {
        render(ui, [ToolField::status("cannot_run", why)]);
    }
    dialog.error_seen.clone_from(&dialog.error);
    if let Some(result) = &dialog.result {
        render(
            ui,
            [
                ToolField::content("plugin_result", Content::Note(tr!(app, "ui.plugin_dialog_result"))),
                ToolField::content("result_text", Content::ReadOnly(result)),
            ],
        );
    }
    browse
}

/// Selection field `index` (among the dialog's selection fields), drawn by the native dialogs'
/// own pick control: through `picker` while the viewport picks into this dialog, else from its
/// picks, where clearing or removing one still works and a click asks for the viewport.
#[allow(clippy::too_many_arguments)]
fn selection_row(
    app: &SolveApp,
    ui: &mut egui::Ui,
    id: u64,
    index: usize,
    field: &mut Field,
    picks: &mut Vec<Sel>,
    picker: &mut Option<crate::dialogs::Dialog>,
    claim: &mut Claim,
) {
    let names = app.preferences.origin_plane_names.facing(&app.cam);
    // The chip, for scenarios and the agent: the right end of the field's first line.
    let (top, row) = (ui.cursor().top(), solidcraft_theme::Tokens::get().control_height);
    let width = ui.available_width();
    let left = ui.cursor().left();
    crate::scenario::publish_handle(&format!("plugin_dialog:field:{}", field.key), egui::pos2(left + width * 0.8, top + row / 2.0));
    if let Some(picker) = picker.as_mut() {
        crate::dialogs::input_rows_range(picker, ui, &app.session, names, index..index + 1);
    } else {
        let mut idle = crate::dialogs::Dialog::new(crate::dialogs::Kind::PluginPick { dialog: id }, vec![selection_input(field, picks)]);
        idle.active = usize::MAX;
        crate::dialogs::input_rows_range(&mut idle, ui, &app.session, names, 0..1);
        if let Some(input) = idle.inputs.first() {
            picks.clone_from(&input.items);
        }
        if idle.active != usize::MAX || idle.listed.is_some() {
            *claim = Some((index, idle.listed.is_some()));
        }
    }
    if !field.required && field.prefilled {
        let mut unset = false;
        render(
            ui,
            [ToolField::action(&format!("unset:{}", field.key), tr!(app, "ui.plugin_edit_unset"), true, &mut unset)
                .target(&format!("plugin_dialog:unset:{}", field.key))],
        );
        if unset {
            picks.clear();
            field.prefilled = false;
            field.edited = true;
            if let Some(input) = picker.as_mut().and_then(|p| p.inputs.get_mut(index)) {
                input.items.clear();
            }
        }
    }
}

#[cfg(test)]
#[path = "plugin_menu_tests.rs"]
pub(crate) mod tests;
