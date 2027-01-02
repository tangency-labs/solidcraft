//! Plugin panels drawn with the kit itself (docs/design/plugin-ui.md).
//!
//! A plugin sends a tree of nodes, `{"control": name, "id": id, <args>..., "children": [...]}`.
//! `control` names a kit function marked `#[plugin]`, and the args are that function's own
//! parameters, by name, read by the kit's own types. There is no second list of controls, props or
//! schemas: [`KIT`] is the functions, and [`schema`] is generated from their signatures. A control
//! added to the kit with `#[plugin]` is a plugin control too, drawn by the same code as the
//! built-in dialogs.
//!
//! Every node may also have `enabled` (a flag, or bound), and `on_press` / `on_change` naming a
//! declared command entry. Any arg may be `{"bind": "/path"}` into the panel's data.
//!
//! Trees of UI version 2 (the old hand-written vocabulary) are rewritten into kit calls by
//! [`legacy`] before they are drawn.

use std::borrow::Cow;

use serde::Deserialize;
use serde_json::{Map, Value};

pub mod legacy;
#[cfg(test)]
#[path = "plugin_ui_tests.rs"]
mod tests;

/// The plugin UI version a kit tree has. Version 2 trees go through [`legacy`].
pub const VERSION: u32 = 3;
pub const MAX_NODES: usize = 512;
pub const MAX_DEPTH: usize = 16;
pub const MAX_TEXT: usize = 4096;

/// Every kit function a plugin may call: the ones marked `#[plugin]`.
pub static KIT: &[&Export] = &[
    &crate::layout::__plugin_column,
    &crate::layout::__plugin_line,
    &crate::layout::__plugin_row,
    &crate::layout::__plugin_section,
    &crate::layout::__plugin_text,
    &crate::layout::__plugin_image,
    &crate::actions::__plugin_button,
    &crate::checks::__plugin_checkbox,
    &crate::fields::__plugin_slider,
    &crate::fields::__plugin_text_area,
    &crate::fields::__plugin_file,
];

/// What a parameter of a kit function is to a node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// An arg of its name.
    Prop,
    /// The control's value: an arg of its name, sent back with `on_change`.
    Value,
    /// The node's `children`.
    Children,
    /// Filled with the node's id.
    Id,
}

pub type SchemaFn = fn(&mut schemars::SchemaGenerator) -> schemars::Schema;

/// One parameter of a `#[plugin]` kit function, read from its signature.
pub struct Param {
    pub name: &'static str,
    pub kind: Kind,
    pub schema: Option<SchemaFn>,
    /// The node may leave it out (its type reads `null` or `{}`).
    pub optional: fn() -> bool,
}

/// A `#[plugin]` kit function: made by the attribute, never by hand.
pub struct Export {
    pub name: &'static str,
    pub doc: &'static str,
    pub params: &'static [Param],
    pub call: fn(&mut egui::Ui, &mut Call<'_, '_>) -> Result<(), Refusal>,
}

impl Export {
    fn param(&self, name: &str) -> Option<&Param> {
        self.params.iter().find(|param| param.name == name && matches!(param.kind, Kind::Prop | Kind::Value))
    }
    fn holds_children(&self) -> bool {
        self.params.iter().any(|param| param.kind == Kind::Children)
    }
}

/// The kit function a node names.
pub fn export(name: &str) -> Option<&'static Export> {
    KIT.iter().copied().find(|export| export.name == name)
}

/// Why a tree is refused. The host shows it in place of the panel and logs it.
#[derive(Clone, Debug, PartialEq)]
pub enum Refusal {
    NotANode,
    UnknownControl {
        control: String,
    },
    UnknownProp {
        control: String,
        prop: String,
    },
    BadValue {
        control: String,
        prop: String,
        why: String,
    },
    MissingProp {
        control: String,
        prop: String,
    },
    NoChildren {
        control: String,
    },
    DuplicateId {
        id: String,
    },
    UnknownEntry {
        id: String,
        entry: String,
    },
    TooMany,
    TooDeep,
    /// A version 2 tree outside version 2's own vocabulary.
    Version2(legacy::Refusal),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotANode => write!(f, "ui.not-a-node: each node is an object with a control and an id"),
            Self::UnknownControl { control } => write!(f, "ui.unknown-control: `{control}` is not a kit control"),
            Self::UnknownProp { control, prop } => write!(f, "ui.unknown-prop: `{control}` has no `{prop}`"),
            Self::BadValue { control, prop, why } => write!(f, "ui.bad-value: `{control}.{prop}`: {why}"),
            Self::MissingProp { control, prop } => write!(f, "ui.missing-prop: `{control}` needs `{prop}`"),
            Self::NoChildren { control } => write!(f, "ui.no-children: `{control}` holds no other controls"),
            Self::DuplicateId { id } => write!(f, "ui.duplicate-id: `{id}`"),
            Self::UnknownEntry { id, entry } => write!(f, "ui.unknown-entry: `{id}` names `{entry}`, which the plugin doesn't declare"),
            Self::TooMany => write!(f, "limit-exceeded: at most {MAX_NODES} nodes"),
            Self::TooDeep => write!(f, "limit-exceeded: at most {MAX_DEPTH} levels"),
            Self::Version2(refusal) => refusal.fmt(f),
        }
    }
}

/// Args a node gives as written, never as a `{"bind"}`: what a control may read isn't the plugin's
/// data to change, and the app grants it from the approved manifest.
const FIXED: &[(&str, &str)] = &[("file", "extensions"), ("file", "grant")];

fn fixed(control: &str, prop: &str) -> bool {
    FIXED.contains(&(control, prop))
}

/// Props every node may have, whatever its control.
const NODE_KEYS: &[&str] = &["control", "id", "children", "enabled"];

/// Check a tree's size: at most [`MAX_NODES`] nodes and [`MAX_DEPTH`] levels. It is the tree as the
/// plugin wrote it, before [`legacy`] rewrites it, so the rows added there never make a panel too
/// large. Everything that walks a tree does so after this.
fn check_size(node: &Value, depth: usize, count: &mut usize) -> Result<(), Refusal> {
    if depth >= MAX_DEPTH {
        return Err(Refusal::TooDeep);
    }
    *count += 1;
    if *count > MAX_NODES {
        return Err(Refusal::TooMany);
    }
    let children = node.get("children").and_then(Value::as_array);
    children.into_iter().flatten().try_for_each(|child| check_size(child, depth + 1, count))
}

/// Check a tree's shape before it is drawn: each control is a kit function, each prop one of its
/// parameters, every required parameter given and every `on_*` a declared entry. The values
/// themselves are read by the kit's own types as the node is drawn.
fn check(root: &Value, entry: &dyn Fn(&str) -> bool) -> Result<(), Refusal> {
    check_node(root, &mut std::collections::BTreeSet::new(), entry)
}

fn check_node<'a>(node: &'a Value, ids: &mut std::collections::BTreeSet<&'a str>, entry: &dyn Fn(&str) -> bool) -> Result<(), Refusal> {
    let object = node.as_object().ok_or(Refusal::NotANode)?;
    let name = object.get("control").and_then(Value::as_str).ok_or(Refusal::NotANode)?;
    let id = object.get("id").and_then(Value::as_str).ok_or(Refusal::NotANode)?;
    let export = export(name).ok_or_else(|| Refusal::UnknownControl { control: name.into() })?;
    if !ids.insert(id) {
        return Err(Refusal::DuplicateId { id: id.into() });
    }
    for (key, value) in object {
        match key.as_str() {
            "children" if export.holds_children() => {
                let bad = || Refusal::BadValue { control: name.into(), prop: key.clone(), why: "a list of nodes".into() };
                for child in value.as_array().ok_or_else(bad)? {
                    check_node(child, ids, entry)?;
                }
            }
            "children" => return Err(Refusal::NoChildren { control: name.into() }),
            key if NODE_KEYS.contains(&key) => {}
            key if key.starts_with("on_") => {
                let named = value.as_str().unwrap_or_default();
                if !entry(named) {
                    return Err(Refusal::UnknownEntry { id: id.into(), entry: format!("{key}={named}") });
                }
            }
            key if fixed(name, key) && bind_path(value).is_some() => {
                return Err(Refusal::BadValue { control: name.into(), prop: key.into(), why: "written in the node, not bound to data".into() });
            }
            key if export.param(key).is_some() => {}
            key => return Err(Refusal::UnknownProp { control: name.into(), prop: key.into() }),
        }
    }
    for param in export.params.iter().filter(|param| matches!(param.kind, Kind::Prop)) {
        if !object.contains_key(param.name) && !(param.optional)() {
            return Err(Refusal::MissingProp { control: name.into(), prop: param.name.into() });
        }
    }
    Ok(())
}

fn bind_path(value: &Value) -> Option<&str> {
    let object = value.as_object()?;
    if object.len() != 1 {
        return None;
    }
    object.get("bind")?.as_str().filter(|path| path.starts_with('/'))
}

/// Text a node may show: at most [`MAX_TEXT`] characters, none of them control characters.
pub fn printable(text: &str) -> bool {
    text.chars().count() <= MAX_TEXT && !text.chars().any(char::is_control)
}

/// Resolve a literal or bound flag. An absent prop uses the default; an unresolved
/// binding uses the caller's fallback for missing data.
pub fn resolve_flag(value: Option<&Value>, data: &dyn Fn(&str) -> Option<Value>, default: bool, missing: bool) -> bool {
    let Some(value) = value else { return default };
    let resolved = match bind_path(value) {
        Some(path) => data(path),
        None => Some(value.clone()),
    };
    resolved.and_then(|value| value.as_bool()).unwrap_or(missing)
}

/// Read an arg with the kit parameter's own type. `json` is the arg as JSON text, empty when
/// the node leaves it out; then the type's `null` (an `Option`) or `{}` (a struct whose fields all
/// default) stands in.
pub fn decode<'de, T: Deserialize<'de>>(json: &'de str, control: &str, prop: &str) -> Result<T, Refusal> {
    if json.is_empty() {
        return serde_json::from_str("null")
            .or_else(|_| serde_json::from_str("{}"))
            .map_err(|_| Refusal::MissingProp { control: control.into(), prop: prop.into() });
    }
    serde_json::from_str(json).map_err(|error| Refusal::BadValue { control: control.into(), prop: prop.into(), why: error.to_string() })
}

/// Whether a parameter of type `T` may be left out.
pub fn optional<T: Deserialize<'static>>() -> bool {
    serde_json::from_str::<T>("null").is_ok() || serde_json::from_str::<T>("{}").is_ok()
}

pub fn schema_of<T: schemars::JsonSchema>(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
    generator.subschema_for::<T>()
}

pub fn to_json<T: serde::Serialize + ?Sized>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

/// What a kit function's return says happened.
#[derive(Clone, Copy, Debug, Default)]
pub struct Outcome {
    pub rect: Option<egui::Rect>,
    /// Pressed, for `on_press`.
    pub pressed: bool,
    /// The user changed the value this frame (a click, a drag step, a key).
    pub changed: bool,
    /// The user is still dragging: the value is held as a draft until it is let go.
    pub dragging: bool,
    /// The control has the keyboard. Typed text is held as a draft until it is left; any other
    /// value (a checkbox, a slider's step) is a whole edit at each key.
    pub focused: bool,
    /// A Browse… button beside the value, and whether it was pressed.
    pub browse: Option<(egui::Rect, bool)>,
    /// The note that the chosen file is read once.
    pub read_once: Option<egui::Rect>,
}

/// Turns a kit function's return into an [`Outcome`].
pub trait IntoOutcome {
    fn outcome(&self) -> Outcome;
}

impl IntoOutcome for egui::Response {
    fn outcome(&self) -> Outcome {
        // egui also marks a change it made itself (a slider clamping a value outside its range,
        // every frame): only a change under the user's pointer or keys counts, and having the
        // keyboard is not using it. A screen reader sets a control without giving it the keyboard.
        let asked =
            |event: &egui::Event| matches!(event, egui::Event::AccessKitActionRequest(request) if request.target_node == self.id.accesskit_id());
        let used = || {
            self.is_pointer_button_down_on()
                || self.ctx.input(|input| input.events.iter().any(asked))
                || self.clicked()
                || self.drag_stopped()
                || ((self.has_focus() || self.lost_focus()) && !self.gained_focus() && self.ctx.input(|input| input.events.iter().any(is_edit)))
        };
        Outcome {
            rect: Some(self.rect),
            pressed: self.clicked(),
            changed: self.changed() && used(),
            dragging: self.dragged(),
            focused: self.has_focus() && !self.lost_focus(),
            ..Outcome::default()
        }
    }
}

/// Input that can edit the control with the keyboard: a key, typed or pasted text.
fn is_edit(event: &egui::Event) -> bool {
    use egui::Event;
    matches!(event, Event::Key { pressed: true, .. } | Event::Text(_) | Event::Paste(_) | Event::Cut | Event::Ime(_))
}

impl IntoOutcome for bool {
    fn outcome(&self) -> Outcome {
        Outcome { pressed: *self, ..Outcome::default() }
    }
}

impl IntoOutcome for () {
    fn outcome(&self) -> Outcome {
        Outcome::default()
    }
}

impl<T: IntoOutcome> IntoOutcome for Option<T> {
    fn outcome(&self) -> Outcome {
        self.as_ref().map(IntoOutcome::outcome).unwrap_or_default()
    }
}

/// A picture of a plugin's package by its path in the package, ready to draw. `None` while it is
/// read and when it can't be. Called for every frame a picture is drawn in, on the window's
/// thread: the host reads and decodes elsewhere, and checks the path.
pub type Pictures = std::sync::Arc<dyn Fn(&egui::Context, &str) -> Option<egui::TextureHandle> + Send + Sync>;

/// The words a `file` control shows, from the host's catalogs.
#[derive(Clone, Debug, Default)]
pub struct FileWords {
    /// The Browse… button. `None` when the host has no file dialog (the browser build): no button.
    pub browse: Option<String>,
    /// The note under a control with `grant: "read"`.
    pub read_once: String,
}

/// What the host gives a drawn tree.
pub struct Host<'a> {
    /// Handles are `<prefix>:<id>`, for example `plugin-panel:<plugin>:<panel>`.
    pub prefix: &'a str,
    /// The panel's data at a slash path, as JSON.
    pub data: &'a dyn Fn(&str) -> Option<Value>,
    /// The plugin package's pictures, for kit controls that show one (`image`).
    pub pictures: Option<Pictures>,
    pub files: FileWords,
}

/// An event a drawn tree sent: the node, the kind, the entry its prop names and the new value.
/// A `file` control's Browse… is a change without a value: the host asks the user for the file and
/// sends its path as the change.
#[derive(Clone, Debug, PartialEq)]
pub struct Fired {
    pub id: String,
    pub kind: EventKind,
    pub entry: String,
    pub value: Option<Value>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventKind {
    Press,
    Change,
}

/// One node while its kit function runs.
pub struct Call<'a, 'h> {
    export: &'static Export,
    object: &'a Map<String, Value>,
    id: &'a str,
    out: &'a mut Out<'h>,
    /// The value's source and what was shown, once the function read it.
    value: Option<(Value, Value)>,
}

impl Call<'_, '_> {
    pub fn id(&self) -> &str {
        self.id
    }

    fn resolved(&self, key: &str) -> Option<Value> {
        let value = self.object.get(key)?;
        match bind_path(value) {
            Some(path) => (self.out.host.data)(path),
            None => Some(value.clone()),
        }
    }

    /// An arg as JSON text, empty when left out.
    pub fn json(&self, key: &str) -> String {
        self.resolved(key).map(|value| value.to_string()).unwrap_or_default()
    }

    /// A text arg. A literal must be printable text. Bound data shows as UI version 2 showed it:
    /// a number as written, and data that is missing, not text or not printable as nothing, so a
    /// panel keeps drawing while the plugin's data arrives.
    pub fn text(&self, key: &str) -> Result<String, Refusal> {
        let Some(raw) = self.object.get(key) else { return Ok(String::new()) };
        let Some(path) = bind_path(raw) else {
            return match raw {
                Value::String(text) if printable(text) => Ok(text.clone()),
                _ => Err(Refusal::BadValue { control: self.export.name.into(), prop: key.into(), why: "printable text".into() }),
            };
        };
        Ok(match (self.out.host.data)(path) {
            Some(Value::String(text)) if printable(&text) => text,
            Some(Value::Number(number)) => number.to_string(),
            _ => String::new(),
        })
    }

    /// The control's value: the user's draft while the plugin still has the old one. Left out,
    /// or bound to data that is missing or of another kind, it is the type's zero (`false`, `0`,
    /// empty), as in UI version 2; a literal of the wrong kind is refused.
    pub fn value<T: serde::de::DeserializeOwned + Default>(&mut self, ui: &egui::Ui, key: &str) -> Result<T, Refusal> {
        let bound = self.object.get(key).is_some_and(|raw| bind_path(raw).is_some());
        let source = self.resolved(key).unwrap_or(Value::Null);
        let shown = self.out.shown(ui, self.id, &source);
        let value = match T::deserialize(&shown) {
            Ok(value) => value,
            Err(_) if bound || shown.is_null() => T::default(),
            Err(error) => return Err(Refusal::BadValue { control: self.export.name.into(), prop: key.into(), why: error.to_string() }),
        };
        self.value = Some((source, shown));
        Ok(value)
    }

    /// Draw the node's children in the layout the kit function opened.
    pub fn children(&mut self, ui: &mut egui::Ui) {
        for child in self.object.get("children").and_then(Value::as_array).into_iter().flatten() {
            draw_node(ui, child, self.out);
        }
    }

    /// After the kit function: publish the handle, hold a draft, send the events.
    pub fn finish(&mut self, ui: &egui::Ui, outcome: &Outcome, value: Option<Value>) {
        if let Some(rect) = outcome.rect {
            solidcraft_ui_registry::publish_rect(&format!("{}:{}", self.out.host.prefix, self.id), rect);
        }
        for (part, rect) in [("browse", outcome.browse.map(|(rect, _)| rect)), ("read-once", outcome.read_once)] {
            if let Some(rect) = rect {
                solidcraft_ui_registry::publish_rect(&format!("{}:{}:{part}", self.out.host.prefix, self.id), rect);
            }
        }
        if outcome.browse.is_some_and(|(_, clicked)| clicked) {
            self.fire(EventKind::Change, "on_change", None);
        }
        if outcome.pressed && self.value.is_none() {
            self.fire(EventKind::Press, "on_press", None);
        }
        let (Some(value), Some((source, shown))) = (value, self.value.take()) else { return };
        // Only the user's own edits become drafts. A value the kit adjusts on its own (a slider
        // clamping to its range, `2` read back as `2.0`, a left-out value read as `false`) is
        // shown but never sent, as in UI version 2.
        let editing = outcome.dragging || (outcome.focused && value.is_string());
        if (outcome.changed || editing) && value != shown {
            self.out.hold(ui, self.id, source.clone(), value);
        }
        // One change per user action: when the edit ends (a click or a key on a checkbox or
        // slider at once, a drag when let go, typing when the field is left), never per frame.
        if !editing
            && let Some(draft) = Out::draft(ui, self.id)
            && !draft.sent
            && draft.value != *draft.last_sent.as_ref().unwrap_or(&source)
        {
            self.out.settle(ui, self.id);
            self.fire(EventKind::Change, "on_change", Some(draft.value));
        }
    }

    fn fire(&mut self, kind: EventKind, prop: &str, value: Option<Value>) {
        if let Some(entry) = self.object.get(prop).and_then(Value::as_str) {
            self.out.fired.push(Fired { id: self.id.into(), kind, entry: entry.into(), value });
        }
    }
}

/// Collects a tree's events and holds the host's drafts while it draws.
pub struct Out<'a> {
    host: &'a Host<'a>,
    fired: Vec<Fired>,
    refused: Option<Refusal>,
}

/// A value the user is editing, kept until the plugin's value changes or, if the plugin keeps
/// its old value, [`DRAFT_SECONDS`] after the user last touched it. `sent` once its change went out.
/// `last_sent` is the value last sent while the plugin has kept `source`: going back to `source`
/// is then a change too (a checkbox turned on and off again before the plugin answers).
#[derive(Clone)]
struct Draft {
    source: Value,
    value: Value,
    at: f64,
    sent: bool,
    last_sent: Option<Value>,
}

/// How long a draft the plugin didn't take stays on screen.
const DRAFT_SECONDS: f64 = 1.0;

impl Out<'_> {
    fn draft_id(ui: &egui::Ui, id: &str) -> egui::Id {
        egui::Id::unique(("plugin-ui-draft", self_prefix(ui), id))
    }

    fn draft(ui: &egui::Ui, id: &str) -> Option<Draft> {
        let key = Self::draft_id(ui, id);
        ui.ctx().data_mut(|data| data.get_temp::<Draft>(key))
    }

    fn shown(&self, ui: &egui::Ui, id: &str, source: &Value) -> Value {
        let now = ui.input(|input| input.time);
        match Self::draft(ui, id) {
            Some(draft) if &draft.source == source && (!draft.sent || now - draft.at < DRAFT_SECONDS) => draft.value,
            Some(_) => {
                let key = Self::draft_id(ui, id);
                ui.ctx().data_mut(|data| data.remove::<Draft>(key));
                source.clone()
            }
            None => source.clone(),
        }
    }

    fn hold(&self, ui: &egui::Ui, id: &str, source: Value, value: Value) {
        let (at, key) = (ui.input(|input| input.time), Self::draft_id(ui, id));
        ui.ctx().data_mut(|data| {
            let last_sent = data.get_temp::<Draft>(key).filter(|draft| draft.source == source).and_then(|draft| draft.last_sent);
            data.insert_temp(key, Draft { source, value, at, sent: false, last_sent });
        });
    }

    fn settle(&self, ui: &egui::Ui, id: &str) {
        let (at, key) = (ui.input(|input| input.time), Self::draft_id(ui, id));
        ui.ctx().data_mut(|data| {
            if let Some(mut draft) = data.get_temp::<Draft>(key) {
                draft.sent = true;
                draft.last_sent = Some(draft.value.clone());
                draft.at = at;
                data.insert_temp(key, draft);
            }
        });
        // Draw again when the draft runs out, so a value the plugin refused goes back.
        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(DRAFT_SECONDS));
    }
}

/// The panel a draft belongs to: drafts are kept per plugin panel and node id.
fn self_prefix(ui: &egui::Ui) -> egui::Id {
    ui.ctx().data(|data| data.get_temp::<egui::Id>(egui::Id::unique("plugin-ui-panel"))).unwrap_or(egui::Id::NULL)
}

fn draw_node(ui: &mut egui::Ui, value: &Value, out: &mut Out<'_>) {
    let Some(object) = value.as_object() else { return };
    let (Some(name), Some(id)) = (object.get("control").and_then(Value::as_str), object.get("id").and_then(Value::as_str)) else { return };
    let Some(export) = export(name) else { return };
    let enabled = resolve_flag(object.get("enabled"), out.host.data, true, true);
    ui.push_id(id, |ui| {
        ui.add_enabled_ui(enabled, |ui| {
            let mut call = Call { export, object, id, out, value: None };
            if let Err(refusal) = (export.call)(ui, &mut call) {
                crate::text(ui, &refusal.to_string(), crate::Text::Hint(id));
                out.refused.get_or_insert(refusal);
            }
        });
    });
}

/// A picture of the plugin package being drawn, for a kit control that shows one (`image`). `None`
/// outside a plugin panel, while it is read, or when the package has no such picture.
pub fn package_picture(ui: &egui::Ui, path: &str) -> Option<egui::TextureHandle> {
    let key = egui::Id::unique(("plugin-ui-pictures", self_prefix(ui)));
    let pictures = ui.ctx().data(|data| data.get_temp::<Option<Pictures>>(key))??;
    pictures(ui.ctx(), path)
}

/// The words of the plugin panel being drawn, for the kit's `file` control. Outside a plugin panel
/// there are none: no Browse… and an empty note.
pub fn file_words(ui: &egui::Ui) -> FileWords {
    let key = egui::Id::unique(("plugin-ui-files", self_prefix(ui)));
    ui.ctx().data(|data| data.get_temp::<FileWords>(key)).unwrap_or_default()
}

/// The tree [`draw`] draws for `root`. A panel of UI version 2 is checked against version 2's own
/// vocabulary and then rewritten by [`legacy`]. The size is that of the tree the plugin wrote.
pub fn checked<'a>(root: &'a Value, version: u32, prefix: &str, entry: &dyn Fn(&str) -> bool) -> Result<Cow<'a, Value>, Refusal> {
    let root = if version < VERSION {
        legacy::check(root, entry).map_err(Refusal::Version2)?;
        Cow::Owned(legacy::upgrade(root, prefix))
    } else {
        check_size(root, 0, &mut 0)?;
        Cow::Borrowed(root)
    };
    check(&root, entry)?;
    Ok(root)
}

/// Check `root` and draw it with the kit, returning the events the user sent this frame. A refused
/// tree draws the refusal instead, in the panel's hint style, and sends nothing. `version` is the
/// panel's UI version: version 2 trees are rewritten by [`legacy`] first.
pub fn draw(ui: &mut egui::Ui, root: &Value, version: u32, host: &Host<'_>, entry: &dyn Fn(&str) -> bool) -> Result<Vec<Fired>, Refusal> {
    let root = &*checked(root, version, host.prefix, entry)?;
    let panel = egui::Id::unique(("plugin-ui-panel", host.prefix));
    ui.ctx().data_mut(|data| data.insert_temp(egui::Id::unique("plugin-ui-panel"), panel));
    ui.ctx().data_mut(|data| data.insert_temp(egui::Id::unique(("plugin-ui-pictures", panel)), host.pictures.clone()));
    ui.ctx().data_mut(|data| data.insert_temp(egui::Id::unique(("plugin-ui-files", panel)), host.files.clone()));
    let mut out = Out { host, fired: Vec::new(), refused: None };
    draw_node(ui, root, &mut out);
    match out.refused {
        Some(refusal) => Err(refusal),
        None => Ok(out.fired),
    }
}

/// The JSON Schema of a plugin node: one branch per kit function in [`KIT`], generated from its
/// signature. `cargo xtask plugin-ui` writes it to `plugin-ui/solidcraft-ui.schema.json`.
pub fn schema() -> Value {
    let mut generator = schemars::generate::SchemaSettings::draft2020_12().into_generator();
    let bind = serde_json::json!({"type": "object", "properties": {"bind": {"type": "string", "pattern": "^/"}}, "required": ["bind"], "additionalProperties": false});
    let branches: Vec<Value> = KIT
        .iter()
        .map(|export| {
            let mut properties = Map::new();
            properties.insert("control".into(), serde_json::json!({"const": export.name}));
            properties.insert("id".into(), serde_json::json!({"type": "string", "pattern": "^[a-z0-9]([a-z0-9-]{0,62}[a-z0-9])?$"}));
            properties.insert("enabled".into(), serde_json::json!({"anyOf": [{"type": "boolean"}, {"$ref": "#/$defs/Bind"}]}));
            let mut required = vec![Value::from("control"), Value::from("id")];
            for param in export.params {
                match param.kind {
                    Kind::Children => {
                        properties.insert("children".into(), serde_json::json!({"type": "array", "items": {"$ref": "#"}}));
                    }
                    Kind::Id => {}
                    Kind::Prop | Kind::Value => {
                        let schema = param.schema.map(|schema| schema(&mut generator).to_value()).unwrap_or(Value::Bool(true));
                        let schema =
                            if fixed(export.name, param.name) { schema } else { serde_json::json!({"anyOf": [schema, {"$ref": "#/$defs/Bind"}]}) };
                        properties.insert(param.name.into(), schema);
                        if param.kind == Kind::Prop && !(param.optional)() {
                            required.push(param.name.into());
                        }
                        if param.kind == Kind::Value {
                            properties.insert(
                                "on_change".into(),
                                serde_json::json!({"type": "string", "description": "The entry run with the new value, once per change."}),
                            );
                        }
                    }
                }
            }
            properties.insert("on_press".into(), serde_json::json!({"type": "string", "description": "The entry run when it is pressed."}));
            serde_json::json!({
                "description": export.doc,
                "type": "object",
                "properties": properties,
                "required": required,
                "additionalProperties": false,
            })
        })
        .collect();
    let mut defs: Map<String, Value> = generator.take_definitions(true).into_iter().collect();
    defs.insert("Bind".into(), bind);
    serde_json::json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$id": "https://solidcraft.app/schemas/solidcraft-ui.schema.json",
        "title": "A SolidCraft plugin panel node: a UI kit function and its args",
        "oneOf": branches,
        "$defs": defs,
    })
}
