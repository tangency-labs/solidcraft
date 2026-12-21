//! Plugin panels drawn from the kit's own controls (docs/design/plugin-ui.md).
//!
//! A plugin sends a tree of nodes, `{"control": name, "id": id, <props>..., "children": [...]}`.
//! [`check`] refuses any control, prop or value the vocabulary doesn't have, and [`draw`] draws each
//! node with the one kit function its entry in [`CONTROLS`] calls. Only the controls listed there
//! can be named, so growing plugin UI is a diff to `controls.rs`.
//!
//! The tree is plain `serde_json` data, so this module needs nothing from the plugin host. The host
//! gives a [`Host`]: the handle prefix, the panel's bound data and the plugin's declared entries.

use serde_json::{Map, Value};

mod controls;
#[cfg(test)]
mod generate;
#[cfg(test)]
#[path = "plugin_ui_tests.rs"]
mod tests;

pub use controls::CONTROLS;

/// The vocabulary's version: the plugin UI version the newest control or prop arrived in.
pub const VERSION: u32 = 4;
/// The most extensions a `file` control's `extensions` lists, and the longest one.
pub const MAX_EXTENSIONS: usize = 32;
pub const MAX_EXTENSION_LEN: usize = 16;
pub const MAX_NODES: usize = 512;
pub const MAX_DEPTH: usize = 16;
pub const MAX_PROPS: usize = 32;
pub const MAX_TEXT: usize = 4096;

/// What a prop holds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Text,
    Flag,
    Number,
    /// One of the listed values.
    Choice(&'static [&'static str]),
    /// File extensions, comma-separated without dots: `stl,obj`.
    Extensions,
}

/// A prop's value when the node leaves it out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fallback {
    Flag(bool),
    Number(f64),
    Text(&'static str),
}

/// One prop of a control.
#[derive(Clone, Copy, Debug)]
pub struct Prop {
    pub name: &'static str,
    pub kind: Kind,
    pub doc: &'static str,
    pub required: bool,
    pub fallback: Fallback,
    /// The prop may be `{"bind": "/path"}` into the panel's data.
    pub bindable: bool,
    pub since: u32,
}

impl Prop {
    const fn new(name: &'static str, kind: Kind, fallback: Fallback, doc: &'static str) -> Self {
        Self { name, kind, doc, required: false, fallback, bindable: true, since: 2 }
    }
    pub const fn text(name: &'static str, doc: &'static str) -> Self {
        Self::new(name, Kind::Text, Fallback::Text(""), doc)
    }
    pub const fn flag(name: &'static str, doc: &'static str) -> Self {
        Self::new(name, Kind::Flag, Fallback::Flag(false), doc)
    }
    pub const fn number(name: &'static str, doc: &'static str) -> Self {
        Self::new(name, Kind::Number, Fallback::Number(0.0), doc)
    }
    /// A choice; its first value is the default.
    pub const fn extensions(name: &'static str, doc: &'static str) -> Self {
        Self::new(name, Kind::Extensions, Fallback::Text(""), doc)
    }
    pub const fn choice(name: &'static str, values: &'static [&'static str], doc: &'static str) -> Self {
        let first = match values {
            [first, ..] => *first,
            [] => "",
        };
        Self::new(name, Kind::Choice(values), Fallback::Text(first), doc)
    }
    pub const fn required(self) -> Self {
        Self { required: true, ..self }
    }
    pub const fn or(self, fallback: Fallback) -> Self {
        Self { fallback, ..self }
    }
    /// Only a literal value: the prop shapes the control, so it is not read from data.
    pub const fn fixed(self) -> Self {
        Self { bindable: false, ..self }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventKind {
    Press,
    Change,
}

/// An event a control sends, and the prop that names its entry.
#[derive(Clone, Copy, Debug)]
pub struct Event {
    pub kind: EventKind,
    pub prop: &'static str,
    pub doc: &'static str,
}

impl Event {
    pub const PRESS: Self = Self { kind: EventKind::Press, prop: "on_press", doc: "The entry run when it is pressed." };
    pub const CHANGE: Self =
        Self { kind: EventKind::Change, prop: "on_change", doc: "The entry run with the new value, once per change the user makes." };
}

/// A kit control a plugin may name: its marker.
pub struct Control {
    pub name: &'static str,
    pub since: u32,
    pub summary: &'static str,
    /// It holds child nodes.
    pub children: bool,
    pub props: &'static [Prop],
    pub events: &'static [Event],
    pub draw: fn(&mut egui::Ui, &Node<'_>, &mut Out<'_>),
}

impl Control {
    fn prop(&self, name: &str) -> Option<&'static Prop> {
        self.props.iter().find(|prop| prop.name == name)
    }
}

/// The control a name means, if the vocabulary has it.
pub fn control(name: &str) -> Option<&'static Control> {
    CONTROLS.iter().find(|control| control.name == name)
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
    UnknownValue {
        control: String,
        prop: String,
        value: String,
    },
    BadValue {
        id: String,
        prop: String,
        expected: &'static str,
    },
    MissingProp {
        id: String,
        prop: String,
    },
    /// Only containers have children.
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
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotANode => write!(f, "ui.not-a-node: each node is an object with a control and an id"),
            Self::UnknownControl { control } => write!(f, "ui.unknown-control: `{control}`"),
            Self::UnknownProp { control, prop } => write!(f, "ui.unknown-prop: `{control}` has no `{prop}`"),
            Self::UnknownValue { control, prop, value } => write!(f, "ui.unknown-value: `{control}.{prop}` can't be `{value}`"),
            Self::BadValue { id, prop, expected } => write!(f, "ui.bad-value: `{id}.{prop}` must be {expected}"),
            Self::MissingProp { id, prop } => write!(f, "ui.missing-prop: `{id}` needs `{prop}`"),
            Self::NoChildren { control } => write!(f, "ui.no-children: `{control}` holds no other controls"),
            Self::DuplicateId { id } => write!(f, "ui.duplicate-id: `{id}`"),
            Self::UnknownEntry { id, entry } => write!(f, "ui.unknown-entry: `{id}` names `{entry}`, which the plugin doesn't declare"),
            Self::TooMany => write!(f, "limit-exceeded: at most {MAX_NODES} nodes"),
            Self::TooDeep => write!(f, "limit-exceeded: at most {MAX_DEPTH} levels"),
        }
    }
}

/// Check a whole tree against the vocabulary, before it is drawn. `entry` says whether the plugin
/// declares a command entry of that name.
pub fn check(root: &Value, entry: &dyn Fn(&str) -> bool) -> Result<(), Refusal> {
    let mut ids = std::collections::BTreeSet::new();
    let mut count = 0;
    check_node(root, 0, &mut ids, &mut count, entry)
}

fn check_node<'a>(
    node: &'a Value,
    depth: usize,
    ids: &mut std::collections::BTreeSet<&'a str>,
    count: &mut usize,
    entry: &dyn Fn(&str) -> bool,
) -> Result<(), Refusal> {
    if depth >= MAX_DEPTH {
        return Err(Refusal::TooDeep);
    }
    *count += 1;
    if *count > MAX_NODES {
        return Err(Refusal::TooMany);
    }
    let object = node.as_object().ok_or(Refusal::NotANode)?;
    let name = object.get("control").and_then(Value::as_str).ok_or(Refusal::NotANode)?;
    let id = object.get("id").and_then(Value::as_str).ok_or(Refusal::NotANode)?;
    let control = control(name).ok_or_else(|| Refusal::UnknownControl { control: name.into() })?;
    if !ids.insert(id) {
        return Err(Refusal::DuplicateId { id: id.into() });
    }
    if object.len() > MAX_PROPS + 3 {
        return Err(Refusal::TooMany);
    }
    for (key, value) in object {
        match key.as_str() {
            "control" | "id" => {}
            "children" if control.children => {
                for child in value.as_array().ok_or(Refusal::BadValue { id: id.into(), prop: key.clone(), expected: "a list of nodes" })? {
                    check_node(child, depth + 1, ids, count, entry)?;
                }
            }
            "children" => return Err(Refusal::NoChildren { control: name.into() }),
            key => {
                if let Some(event) = control.events.iter().find(|event| event.prop == key) {
                    let named = value.as_str().unwrap_or_default();
                    if !entry(named) {
                        return Err(Refusal::UnknownEntry { id: id.into(), entry: format!("{}={named}", event.prop) });
                    }
                    continue;
                }
                let prop = control.prop(key).ok_or_else(|| Refusal::UnknownProp { control: name.into(), prop: key.into() })?;
                check_value(control, prop, id, value)?;
            }
        }
    }
    for prop in control.props.iter().filter(|prop| prop.required) {
        if !object.contains_key(prop.name) {
            return Err(Refusal::MissingProp { id: id.into(), prop: prop.name.into() });
        }
    }
    Ok(())
}

fn bind_path(value: &Value) -> Option<&str> {
    let object = value.as_object()?;
    if object.len() != 1 {
        return None;
    }
    object.get("bind")?.as_str().filter(|path| path.starts_with('/') && path.len() <= 1024)
}

/// A `file` control's extensions, lower case: 1 to [`MAX_EXTENSIONS`] names of 1 to
/// [`MAX_EXTENSION_LEN`] letters or digits, comma-separated, without dots.
pub fn extensions(text: &str) -> Option<Vec<String>> {
    let list: Vec<String> = text.split(',').map(str::to_ascii_lowercase).collect();
    let name = |name: &String| (1..=MAX_EXTENSION_LEN).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric());
    (list.len() <= MAX_EXTENSIONS && list.iter().all(name)).then_some(list)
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

/// Text a prop may show: at most [`MAX_TEXT`] characters, none of them control characters.
pub fn printable(text: &str) -> bool {
    text.chars().count() <= MAX_TEXT && !text.chars().any(char::is_control)
}

fn check_value(control: &Control, prop: &Prop, id: &str, value: &Value) -> Result<(), Refusal> {
    if prop.bindable && bind_path(value).is_some() {
        return Ok(());
    }
    let bad = |expected| Refusal::BadValue { id: id.into(), prop: prop.name.into(), expected };
    match prop.kind {
        Kind::Text => value.as_str().filter(|text| printable(text)).map(|_| ()).ok_or(bad("text")),
        Kind::Flag => value.as_bool().map(|_| ()).ok_or(bad("true or false")),
        Kind::Number => value.as_f64().filter(|number| number.is_finite()).map(|_| ()).ok_or(bad("a number")),
        Kind::Extensions => {
            value.as_str().and_then(extensions).map(|_| ()).ok_or(bad("1 to 32 extensions of 1 to 16 letters or digits, comma-separated"))
        }
        Kind::Choice(values) => {
            let text = value.as_str().ok_or(bad("one of its choices"))?;
            if values.contains(&text) {
                Ok(())
            } else {
                Err(Refusal::UnknownValue { control: control.name.into(), prop: prop.name.into(), value: text.into() })
            }
        }
    }
}

/// What the host gives a drawn tree.
pub struct Host<'a> {
    /// Handles are `<prefix>:<id>`, for example `plugin-panel:<plugin>:<panel>`.
    pub prefix: &'a str,
    /// The panel's data at a slash path, as JSON.
    pub data: &'a dyn Fn(&str) -> Option<Value>,
    /// The words of a `file` control's Browse… button, when the host has a file dialog; the browser
    /// build has none, so its `file` controls have no Browse. The host reads them from its catalogs.
    pub browse: Option<&'a str>,
    /// The note under a `file` control with `grant: "read"`, from the host's catalogs.
    pub read_once: &'a str,
}

/// An event a drawn tree sent: the node, the kind, the entry its prop names and the new value.
#[derive(Clone, Debug, PartialEq)]
pub struct Fired {
    pub id: String,
    pub kind: EventKind,
    pub entry: String,
    pub value: Option<Value>,
}

/// A `file` control's Browse was pressed: the host opens its file dialog with the control's label
/// and extensions, and sends the chosen path as the control's change.
#[derive(Clone, Debug, PartialEq)]
pub struct Browse {
    pub id: String,
    pub label: String,
    /// Lower case, without dots; empty offers any file.
    pub extensions: Vec<String>,
}

/// What one drawn frame of a tree asks of the host.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drawn {
    pub fired: Vec<Fired>,
    pub browse: Option<Browse>,
}

/// One node while it is drawn: its props, read through the control's marker.
pub struct Node<'a> {
    control: &'static Control,
    object: &'a Map<String, Value>,
    id: &'a str,
    depth: usize,
}

impl<'a> Node<'a> {
    pub fn id(&self) -> &str {
        self.id
    }

    fn value(&self, name: &str, out: &Out<'_>) -> Option<Value> {
        let value = self.object.get(name)?;
        match bind_path(value) {
            Some(path) => (out.host.data)(path),
            None => Some(value.clone()),
        }
    }

    fn fallback(&self, name: &str) -> Option<Fallback> {
        self.control.prop(name).map(|prop| prop.fallback)
    }

    pub fn text(&self, name: &str, out: &Out<'_>) -> String {
        match self.value(name, out) {
            // Bound text is checked as it is drawn, like a literal is before.
            Some(Value::String(text)) if printable(&text) => text,
            Some(Value::Number(number)) => number.to_string(),
            _ => match self.fallback(name) {
                Some(Fallback::Text(text)) => text.into(),
                _ => String::new(),
            },
        }
    }

    pub fn flag(&self, name: &str, out: &Out<'_>) -> bool {
        let fallback = matches!(self.fallback(name), Some(Fallback::Flag(true)));
        resolve_flag(self.object.get(name), out.host.data, fallback, fallback)
    }

    pub fn number(&self, name: &str, out: &Out<'_>) -> f64 {
        match self.value(name, out).as_ref().and_then(Value::as_f64).filter(|number| number.is_finite()) {
            Some(number) => number,
            None => match self.fallback(name) {
                Some(Fallback::Number(number)) => number,
                _ => 0.0,
            },
        }
    }

    /// Draw the node's children, one after the other in the current layout.
    pub fn children(&self, ui: &mut egui::Ui, out: &mut Out<'_>) {
        for child in self.object.get("children").and_then(Value::as_array).into_iter().flatten() {
            draw_node(ui, child, self.depth + 1, out);
        }
    }
}

/// Collects a tree's events and holds the host's drafts while it draws.
pub struct Out<'a> {
    host: &'a Host<'a>,
    fired: Vec<Fired>,
    browse: Option<Browse>,
}

/// A value the user is editing, kept until the plugin's value changes or, if the plugin keeps
/// its old value, [`DRAFT_SECONDS`] after the user last touched it.
#[derive(Clone)]
struct Draft {
    source: Value,
    value: Value,
    at: f64,
}

/// How long a draft the plugin didn't take stays on screen.
const DRAFT_SECONDS: f64 = 1.0;

impl<'a> Out<'a> {
    fn draft_id(ui: &egui::Ui, node: &Node<'_>) -> egui::Id {
        ui.scope_id().with(("plugin-ui-draft", node.id))
    }

    /// The value to show: the user's draft while the plugin still has `source`, else `source`.
    pub fn shown(&self, ui: &egui::Ui, node: &Node<'_>, source: Value) -> Value {
        let id = Self::draft_id(ui, node);
        let now = ui.input(|input| input.time);
        match ui.ctx().data_mut(|data| data.get_temp::<Draft>(id)) {
            Some(draft) if draft.source == source && now - draft.at < DRAFT_SECONDS => draft.value,
            Some(_) => {
                ui.ctx().data_mut(|data| data.remove::<Draft>(id));
                source
            }
            None => source,
        }
    }

    /// Keep the user's `value` on screen until the plugin's value moves from `source`.
    pub fn hold(&self, ui: &egui::Ui, node: &Node<'_>, source: Value, value: Value) {
        let at = ui.input(|input| input.time);
        ui.ctx().data_mut(|data| data.insert_temp(Self::draft_id(ui, node), Draft { source, value, at }));
        // Draw again when the draft runs out, so a value the plugin refused goes back.
        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(DRAFT_SECONDS));
    }

    /// The node's plugin-scoped handle, `<prefix>:<id>`.
    pub fn handle(&self, node: &Node<'_>) -> String {
        format!("{}:{}", self.host.prefix, node.id)
    }

    /// Publish the node's plugin-scoped handle.
    pub fn publish(&self, node: &Node<'_>, response: &egui::Response) {
        solidcraft_ui_registry::publish_rect(&self.handle(node), response.rect);
    }

    fn fire(&mut self, node: &Node<'_>, kind: EventKind, value: Option<Value>) {
        let Some(event) = node.control.events.iter().find(|event| event.kind == kind) else { return };
        if let Some(entry) = node.object.get(event.prop).and_then(Value::as_str) {
            self.fired.push(Fired { id: node.id.into(), kind, entry: entry.into(), value });
        }
    }

    pub fn press(&mut self, node: &Node<'_>) {
        self.fire(node, EventKind::Press, None);
    }

    pub fn change(&mut self, node: &Node<'_>, value: Value) {
        self.fire(node, EventKind::Change, Some(value));
    }

    /// The Browse… button's words, when the host can open a file dialog.
    pub fn browse_words(&self) -> Option<&'a str> {
        self.host.browse
    }

    /// The note under a `file` control that grants read access.
    pub fn read_once_words(&self) -> &'a str {
        self.host.read_once
    }

    /// Ask the host for its file dialog, for this node's change.
    pub fn browse(&mut self, node: &Node<'_>) {
        let extensions = extensions(&node.text("extensions", self)).unwrap_or_default();
        self.browse = Some(Browse { id: node.id.into(), label: node.text("label", self), extensions });
    }
}

fn draw_node(ui: &mut egui::Ui, value: &Value, depth: usize, out: &mut Out<'_>) {
    let Some(object) = value.as_object() else { return };
    let (Some(name), Some(id)) = (object.get("control").and_then(Value::as_str), object.get("id").and_then(Value::as_str)) else { return };
    let Some(control) = control(name) else { return };
    if depth >= MAX_DEPTH {
        return;
    }
    let node = Node { control, object, id, depth };
    ui.push_id(id, |ui| (control.draw)(ui, &node, out));
}

/// Check `root` and draw it, returning the events the user sent this frame. A refused tree draws
/// the refusal instead, in the panel's note style, and sends nothing.
pub fn draw(ui: &mut egui::Ui, root: &Value, host: &Host<'_>, entry: &dyn Fn(&str) -> bool) -> Result<Drawn, Refusal> {
    check(root, entry)?;
    let mut out = Out { host, fired: Vec::new(), browse: None };
    draw_node(ui, root, 0, &mut out);
    Ok(Drawn { fired: out.fired, browse: out.browse })
}

/// Register or remove a package picture decoded and bounded by the host.
/// The prefix is the same plugin-and-panel prefix supplied to [`Host`].
pub fn set_image(ctx: &egui::Context, prefix: &str, file: &str, texture: Option<egui::load::SizedTexture>) {
    let id = egui::Id::unique(("plugin-ui-image", prefix, file));
    ctx.data_mut(|data| {
        if let Some(texture) = texture {
            data.insert_temp(id, texture);
        } else {
            data.remove::<egui::load::SizedTexture>(id);
        }
    });
}
