// Frozen: the UI version 2 builders, as `cargo xtask plugin-ui` last wrote them. Do not edit. Plugins
// built with them keep working: the app reads version 2 trees through src/plugin_ui/legacy.rs.
// SolidCraft plugin UI, version 2: builders for the nodes of a `controls` panel.
// Needs only `serde_json`. Each builder's `into_json` gives the node as the manifest holds it.

use serde_json::{Map, Value};

/// The value at a slash path in the panel's data.
pub struct Bind<'a>(pub &'a str);

/// What a prop can be set to.
pub trait PropValue {
    fn into_value(self) -> Value;
}
impl PropValue for &str {
    fn into_value(self) -> Value {
        Value::from(self)
    }
}
impl PropValue for String {
    fn into_value(self) -> Value {
        Value::from(self)
    }
}
impl PropValue for bool {
    fn into_value(self) -> Value {
        Value::from(self)
    }
}
impl PropValue for f64 {
    fn into_value(self) -> Value {
        Value::from(self)
    }
}
impl PropValue for i64 {
    fn into_value(self) -> Value {
        Value::from(self)
    }
}
impl PropValue for i32 {
    fn into_value(self) -> Value {
        Value::from(self)
    }
}
impl PropValue for Bind<'_> {
    fn into_value(self) -> Value {
        let mut bind = Map::new();
        bind.insert("bind".into(), Value::from(self.0));
        Value::Object(bind)
    }
}

fn node(control: &str, id: &str) -> Map<String, Value> {
    let mut node = Map::new();
    node.insert("control".into(), Value::from(control));
    node.insert("id".into(), Value::from(id));
    node
}

/// Its children, one under the other.
pub struct Column(Map<String, Value>);

impl Column {
    pub fn new(id: &str) -> Self {
        Self(node("column", id))
    }
    pub fn child(mut self, child: Value) -> Self {
        if let Value::Array(children) = self.0.entry("children").or_insert_with(|| Value::Array(Vec::new())) {
            children.push(child);
        }
        self
    }
    pub fn into_json(self) -> Value {
        Value::Object(self.0)
    }
}

/// Its children side by side, wrapping when the panel is narrow.
pub struct Line(Map<String, Value>);

impl Line {
    pub fn new(id: &str) -> Self {
        Self(node("line", id))
    }
    pub fn child(mut self, child: Value) -> Self {
        if let Value::Array(children) = self.0.entry("children").or_insert_with(|| Value::Array(Vec::new())) {
            children.push(child);
        }
        self
    }
    pub fn into_json(self) -> Value {
        Value::Object(self.0)
    }
}

/// A line of text.
pub struct Label(Map<String, Value>);

impl Label {
    pub fn new(id: &str) -> Self {
        Self(node("label", id))
    }
    /// The text.
    pub fn text(mut self, value: impl PropValue) -> Self {
        self.0.insert("text".into(), value.into_value());
        self
    }
    /// `hint` for dim help text, `heading` above a group.
    pub fn role(mut self, value: impl PropValue) -> Self {
        self.0.insert("role".into(), value.into_value());
        self
    }
    pub fn into_json(self) -> Value {
        Value::Object(self.0)
    }
}

/// A push button. Runs its entry when pressed.
pub struct Button(Map<String, Value>);

impl Button {
    pub fn new(id: &str) -> Self {
        Self(node("button", id))
    }
    /// What the button says.
    pub fn label(mut self, value: impl PropValue) -> Self {
        self.0.insert("label".into(), value.into_value());
        self
    }
    /// `primary` for the panel's main action.
    pub fn tone(mut self, value: impl PropValue) -> Self {
        self.0.insert("tone".into(), value.into_value());
        self
    }
    /// Off greys the button out.
    pub fn enabled(mut self, value: impl PropValue) -> Self {
        self.0.insert("enabled".into(), value.into_value());
        self
    }
    /// The entry run when it is pressed.
    pub fn on_press(mut self, entry: &str) -> Self {
        self.0.insert("on_press".into(), Value::from(entry));
        self
    }
    pub fn into_json(self) -> Value {
        Value::Object(self.0)
    }
}

/// An on/off box with its label. Sends the new state when clicked.
pub struct Checkbox(Map<String, Value>);

impl Checkbox {
    pub fn new(id: &str) -> Self {
        Self(node("checkbox", id))
    }
    /// What it turns on.
    pub fn label(mut self, value: impl PropValue) -> Self {
        self.0.insert("label".into(), value.into_value());
        self
    }
    /// On or off.
    pub fn value(mut self, value: impl PropValue) -> Self {
        self.0.insert("value".into(), value.into_value());
        self
    }
    /// The entry run with the new value, once per change the user makes.
    pub fn on_change(mut self, entry: &str) -> Self {
        self.0.insert("on_change".into(), Value::from(entry));
        self
    }
    pub fn into_json(self) -> Value {
        Value::Object(self.0)
    }
}

/// A number picked on a track, in a labelled row. Sends the value when let go.
pub struct Slider(Map<String, Value>);

impl Slider {
    pub fn new(id: &str) -> Self {
        Self(node("slider", id))
    }
    /// The row's label.
    pub fn label(mut self, value: impl PropValue) -> Self {
        self.0.insert("label".into(), value.into_value());
        self
    }
    /// The value.
    pub fn value(mut self, value: impl PropValue) -> Self {
        self.0.insert("value".into(), value.into_value());
        self
    }
    /// The lowest value.
    pub fn min(mut self, value: impl PropValue) -> Self {
        self.0.insert("min".into(), value.into_value());
        self
    }
    /// The highest value.
    pub fn max(mut self, value: impl PropValue) -> Self {
        self.0.insert("max".into(), value.into_value());
        self
    }
    /// The step between values; 0 for any value.
    pub fn step(mut self, value: impl PropValue) -> Self {
        self.0.insert("step".into(), value.into_value());
        self
    }
    /// The entry run with the new value, once per change the user makes.
    pub fn on_change(mut self, entry: &str) -> Self {
        self.0.insert("on_change".into(), Value::from(entry));
        self
    }
    pub fn into_json(self) -> Value {
        Value::Object(self.0)
    }
}

/// Build a panel tree: `panel! { column(id = "a") { label(id = "b", text = "Hi") } }`.
/// Each node is `control(id = ..., prop = value, ...)`, followed by `{ children }` for containers.
/// It gives the one root node as a `serde_json::Value`. Each sibling is one step of macro
/// recursion, so a container holds up to about 100 direct children before the compiler's
/// recursion limit (`#![recursion_limit]` raises it).
#[allow(unused_macros)]
macro_rules! panel {
    (@nodes $nodes:ident) => {};
    (@nodes $nodes:ident $control:ident (id = $id:expr $(, $prop:ident = $value:expr)* $(,)?) { $($inner:tt)* } $($rest:tt)*) => {
        $nodes.push(panel!(@container $control, $id, [$($prop = $value),*], { $($inner)* }));
        panel!(@nodes $nodes $($rest)*);
    };
    (@nodes $nodes:ident $control:ident (id = $id:expr $(, $prop:ident = $value:expr)* $(,)?) $($rest:tt)*) => {
        $nodes.push(panel!(@leaf $control, $id, [$($prop = $value),*]));
        panel!(@nodes $nodes $($rest)*);
    };
    (@container column, $id:expr, [$($prop:ident = $value:expr),*], { $($inner:tt)* }) => {{
        let mut children: Vec<Value> = Vec::new();
        panel!(@nodes children $($inner)*);
        children.into_iter().fold(Column::new($id)$(.$prop($value))*, Column::child).into_json()
    }};
    (@container line, $id:expr, [$($prop:ident = $value:expr),*], { $($inner:tt)* }) => {{
        let mut children: Vec<Value> = Vec::new();
        panel!(@nodes children $($inner)*);
        children.into_iter().fold(Line::new($id)$(.$prop($value))*, Line::child).into_json()
    }};
    (@leaf label, $id:expr, [$($prop:ident = $value:expr),*]) => { Label::new($id)$(.$prop($value))*.into_json() };
    (@leaf button, $id:expr, [$($prop:ident = $value:expr),*]) => { Button::new($id)$(.$prop($value))*.into_json() };
    (@leaf checkbox, $id:expr, [$($prop:ident = $value:expr),*]) => { Checkbox::new($id)$(.$prop($value))*.into_json() };
    (@leaf slider, $id:expr, [$($prop:ident = $value:expr),*]) => { Slider::new($id)$(.$prop($value))*.into_json() };
    (@leaf $control:ident, $($rest:tt)*) => {
        compile_error!(concat!("`", stringify!($control), "` is not a plugin control, or it holds children"))
    };
    (@container $control:ident, $($rest:tt)*) => {
        compile_error!(concat!("`", stringify!($control), "` is not a plugin control that holds children"))
    };
    (@ $($rest:tt)*) => {
        compile_error!("panel!: each node is `control(id = ..., prop = value, ...)`, then `{ children }` for a container")
    };
    ($control:ident ($($args:tt)*) $({ $($inner:tt)* })?) => {{
        let mut nodes: Vec<Value> = Vec::new();
        panel!(@nodes nodes $control ($($args)*) $({ $($inner)* })?);
        nodes.into_iter().next().unwrap_or(Value::Null)
    }};
}
