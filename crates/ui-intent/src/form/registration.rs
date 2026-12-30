//! Registration for new tools. A checked mode accounts for the command's
//! inputs and the actual borrowed fields, including children hidden by reflow.
//! The existing form adapter remains the only writer to those fields.
mod contract;

use super::{Accessory, Content, Control, Element, Field, Numeric, Quantity};
use crate::manipulation::{Authority, Binding, ManipulationSet, Motion, Unit};
use crate::{CanvasKind, Node, NodeId, NodeKind};
use contract::Contract;
use std::collections::{BTreeMap, BTreeSet};

/// One use of a command parameter or a draft-only field. Classify inactive
/// command parameters explicitly in modes that do not show them.
pub struct Input<'a> {
    pub parameter: Option<&'a str>,
    pub route: Route<'a>,
}

pub enum Route<'a> {
    Driver(NodeId),
    Pick(NodeId),
    /// A single semantic pick can produce several command properties.
    PickGroup {
        field: NodeId,
        role: NodeId,
        parameters: &'a [&'a str],
    },
    Panel(NodeId),
    /// A step, pair or generic number carries no spatial semantics. Classify
    /// its purpose at the declaration site rather than guessing from units.
    NonSpatial {
        field: NodeId,
        reason: &'a str,
    },
    PanelOnly {
        field: NodeId,
        reason: &'a str,
        reviewer: &'a str,
    },
    Derived(NodeId),
    System {
        reason: &'a str,
    },
}

#[derive(Debug)]
pub struct Mode {
    key: NodeId,
    parameters: BTreeSet<String>,
    notes: Vec<String>,
    boundary: NodeId,
    expressions: BTreeMap<NodeId, Evaluated>,
    picks: BTreeMap<NodeId, NodeId>,
}

#[derive(PartialEq)]
enum Slot {
    Expression { source: String, unit: Option<Unit>, enabled: bool },
    BoundedLength { value: f64, min: f64, max: f64, enabled: bool },
    Pick,
    Ordinary,
    UnspecifiedQuantity,
    Derived,
}

// New declarations must use valid NodeId segments. The adapter's compatibility
// hash for legacy labels is deliberately not available to new registrations.
fn slots(parent: &NodeId, enabled: bool, fields: &[Field<'_>], out: &mut BTreeMap<NodeId, Slot>) -> Result<(), String> {
    for field in fields {
        let id = parent.child(field.id).map_err(|e| format!("{}: {e}", field.id))?;
        let enabled = enabled && field.enabled && !matches!(&field.element, Element::Accessory(Accessory::Managed { locked: true, .. }));
        let slot = match &field.element {
            Element::Section { .. }
            | Element::Reference { .. }
            | Element::Group { .. }
            | Element::Accessory(Accessory::Scroll { .. } | Accessory::CountedSection { .. } | Accessory::Managed { .. }) => {
                slots(&id, enabled, field.children(), out)?;
                continue;
            }
            Element::Action { .. }
            | Element::Hint(_)
            | Element::Status(..)
            | Element::Content(
                Content::Caption(_) | Content::Note(_) | Content::Error(_) | Content::Divider | Content::Heading(_) | Content::Link { .. },
            ) => continue,
            Element::Value(..) | Element::Content(Content::ReadOnly(_) | Content::Report(_) | Content::ReportSection { .. }) => Slot::Derived,
            Element::Accessory(Accessory::GeometryPick(..)) | Element::Control(Control::Pick { .. }) => Slot::Pick,
            Element::Control(Control::Pair { .. } | Control::TextPair { .. }) => {
                // #31874 exposes both components whether rendered side by side or stacked.
                for component in ["0", "1"] {
                    let part = id.child(component).map_err(|e| e.to_string())?;
                    if out.insert(part.clone(), Slot::UnspecifiedQuantity).is_some() {
                        return Err(format!("duplicate pair component {part}"));
                    }
                }
                continue;
            }
            Element::Numeric(Numeric::BoundedLength(_, current, _, _, limits, _)) => {
                Slot::BoundedLength { value: **current, min: *limits.start(), max: *limits.end(), enabled }
            }
            Element::Expression { value, quantity: Some(quantity @ (Quantity::Length | Quantity::Angle)), .. } => Slot::Expression {
                source: value.to_string(),
                unit: Some(if *quantity == Quantity::Length { Unit::Millimetres } else { Unit::Radians }),
                enabled,
            },
            Element::Expression { value, quantity: None, .. } | Element::Step { value, .. } => {
                Slot::Expression { source: value.to_string(), unit: None, enabled }
            }
            Element::Numeric(Numeric::Number(..) | Numeric::Resettable(..) | Numeric::Continuous(..)) => Slot::UnspecifiedQuantity,
            Element::Expression { quantity: Some(Quantity::Unitless), .. }
            | Element::Text { .. }
            | Element::Choice { .. }
            | Element::Binary { .. }
            | Element::Toggle(..)
            | Element::Numeric(Numeric::Integer(..) | Numeric::Unsigned(..))
            | Element::Content(_) => Slot::Ordinary,
            Element::Accessory(_) | Element::Control(_) => return Err(format!("{id}: declare the component bindings of this control")),
        };
        if out.insert(id.clone(), slot).is_some() {
            return Err(format!("duplicate field {id}"));
        }
    }
    Ok(())
}

/// A single visit can include several field batches separated by updates to
/// the draft. Carry only owned snapshots across those borrow boundaries.
pub struct Visit {
    boundary: NodeId,
    roots: BTreeSet<NodeId>,
    slots: BTreeMap<NodeId, Slot>,
    expressions: BTreeMap<NodeId, Evaluated>,
}

/// The controller owns expression parsing and unit conversion. The original
/// spelling is kept even for a blank inherited value or a named expression.
#[derive(Debug)]
pub struct Evaluated {
    pub source: String,
    pub binding: Binding,
    pub value: f64,
}

impl Visit {
    pub fn new(boundary: NodeId) -> Self {
        Self { boundary, roots: BTreeSet::new(), slots: BTreeMap::new(), expressions: BTreeMap::new() }
    }

    pub fn batch(mut self, fields: &[Field<'_>]) -> Result<Self, String> {
        super::validate(fields)?;
        for field in fields {
            let id = self.boundary.child(field.id).map_err(|e| e.to_string())?;
            if !self.roots.insert(id.clone()) {
                return Err(format!("repeated field batch root {id}"));
            }
        }
        slots(&self.boundary, true, fields, &mut self.slots)?;
        Ok(self)
    }

    /// The bridge already assigned this legacy pick a canonical path. Reuse
    /// that path without interpreting the localized caption or its hash.
    pub fn resolved_pick(mut self, id: NodeId, field: &Field<'_>) -> Result<Self, String> {
        if !matches!(field.element, Element::Accessory(Accessory::GeometryPick(..)) | Element::Control(Control::Pick { .. }))
            || !id.as_str().strip_prefix(self.boundary.as_str()).is_some_and(|s| s.starts_with('/'))
            || !self.roots.insert(id.clone())
            || self.slots.insert(id.clone(), Slot::Pick).is_some()
        {
            return Err(format!("invalid or repeated pick {id}"));
        }
        Ok(self)
    }

    /// Declare the quantity explicitly for legacy expressions and steps. The
    /// supplied evaluator must return canonical millimetres or radians.
    pub fn evaluate(mut self, binding: Binding, evaluate: impl FnOnce(&str) -> Result<f64, String>) -> Result<Self, String> {
        let id = &binding.field;
        let Some(Slot::Expression { source, unit, enabled }) = self.slots.get_mut(id) else {
            return Err(format!("{id}: expected an expression field"));
        };
        if unit.is_some_and(|u| u != binding.unit) || *enabled != (binding.authority == Authority::Input) || self.expressions.contains_key(id) {
            return Err(format!("{id}: incompatible or repeated expression binding"));
        }
        let value = evaluate(source)?;
        if !value.is_finite()
            || binding.min.is_some_and(|min| !min.is_finite() || value < min)
            || binding.max.is_some_and(|max| !max.is_finite() || value > max)
        {
            return Err(format!("{id}: invalid evaluated value or limits"));
        }
        self.expressions.insert(id.clone(), Evaluated { source: std::mem::take(source), value, binding });
        Ok(self)
    }

    pub fn finish(self, key: NodeId, inputs: &[Input<'_>], canvas: Option<&Node>) -> Result<Mode, String> {
        let Self { boundary, slots: mut pending, expressions, .. } = self;
        let mut drivers = BTreeMap::new();
        if let Some(node) = canvas {
            crate::validate(node).map_err(|e| format!("{key}: {e:?}"))?;
            let NodeKind::Canvas { kind: CanvasKind::ManipulationSet, data, fallback } = &node.kind else {
                return Err(format!("{key}: expected a manipulation set"));
            };
            let set = ManipulationSet::decode(data, fallback)?;
            for op in set.operations {
                match op.motion {
                    Motion::Span { length, .. } => {
                        drivers.insert(length, Unit::Millimetres);
                    }
                    Motion::Turn { angle, .. } => {
                        drivers.insert(angle, Unit::Radians);
                    }
                    Motion::Translate { offsets, .. } => drivers.extend(offsets.map(|id| (id, Unit::Millimetres))),
                }
            }
            let NodeKind::Group { children, .. } = &fallback.kind else {
                return Err(format!("{key}: missing field group"));
            };
            for id in expressions.keys() {
                if !set.bindings.iter().any(|b| b.field == *id) {
                    return Err(format!("{key}: missing expression binding {id}"));
                }
            }
            for b in set.bindings {
                let canonical = children.iter().find(|child| child.id == b.field).map(|child| &child.kind);
                if let Some(expr) = expressions.get(&b.field) {
                    let expected = match b.unit {
                        Unit::Millimetres => crate::ValueData::Length(expr.value),
                        Unit::Radians => crate::ValueData::Angle(expr.value),
                    };
                    if b != expr.binding || !matches!(canonical, Some(NodeKind::Value(v)) if v.value == expected) {
                        return Err(format!("{key}: {} disagrees with the evaluated expression or limits", b.field));
                    }
                } else if let Some(Slot::BoundedLength { value, min, max, .. }) = pending.get(&b.field)
                    && (b.unit != Unit::Millimetres
                        || !matches!(canonical, Some(NodeKind::Value(v)) if v.value == crate::ValueData::Length(*value))
                        || b.min != Some(*min)
                        || b.max != Some(*max))
                {
                    return Err(format!("{key}: {} disagrees with the borrowed value or limits", b.field));
                }
                if b.authority != Authority::Input
                    && !expressions.contains_key(&b.field)
                    && !matches!(pending.get(&b.field), Some(Slot::Derived | Slot::BoundedLength { enabled: false, .. }))
                {
                    return Err(format!("{key}: writable draft for dependent field {}", b.field));
                }
                if b.authority == Authority::Input && !drivers.contains_key(&b.field) {
                    return Err(format!("{key}: no operation for {}", b.field));
                }
                if !pending.contains_key(&b.field) {
                    return Err(format!("{key}: no draft field for {}", b.field));
                }
            }
        }
        if canvas.is_none() && !expressions.is_empty() {
            return Err(format!("{key}: expression bindings need a manipulation set"));
        }
        let mut has_omission = false;
        let panel_only = drivers.is_empty();
        if pending.is_empty() {
            return Err(format!("{key}: interactive mode needs a declared field or pick"));
        }
        let mut mode = Mode { key, boundary, parameters: BTreeSet::new(), notes: Vec::new(), expressions, picks: BTreeMap::new() };
        for input in inputs {
            if let Some(parameter) = input.parameter
                && (parameter.trim().is_empty() || !mode.parameters.insert(parameter.to_owned()))
            {
                return Err(format!("{}: invalid or repeated input {parameter}", mode.key));
            }
            let field = match &input.route {
                Route::System { reason } if !reason.trim().is_empty() => {
                    let parameter = input.parameter.ok_or_else(|| format!("{}: system input needs a parameter", mode.key))?;
                    mode.notes.push(format!("{}: system input {parameter} ({reason})", mode.key));
                    continue;
                }
                Route::System { .. } => return Err(format!("{}: system input needs a parameter and reason", mode.key)),
                Route::PickGroup { field, role, parameters } => {
                    if input.parameter.is_some() || parameters.is_empty() || mode.picks.insert(role.clone(), field.clone()).is_some() {
                        return Err(format!("{}: invalid or repeated pick role {role}", mode.key));
                    }
                    for parameter in *parameters {
                        if parameter.trim().is_empty() || !mode.parameters.insert((*parameter).to_owned()) {
                            return Err(format!("{}: invalid or repeated input {parameter}", mode.key));
                        }
                    }
                    field
                }
                Route::Driver(id)
                | Route::Pick(id)
                | Route::Panel(id)
                | Route::Derived(id)
                | Route::NonSpatial { field: id, .. }
                | Route::PanelOnly { field: id, .. } => id,
            };
            let slot = pending.remove(field).ok_or_else(|| format!("{}: unknown or repeated field {field}", mode.key))?;
            match (&input.route, slot) {
                (Route::Driver(_), Slot::BoundedLength { enabled: true, .. }) if drivers.remove(field) == Some(Unit::Millimetres) => {}
                (Route::Driver(_), Slot::Expression { enabled: true, .. })
                    if mode.expressions.get(field).is_some_and(|expr| drivers.remove(field) == Some(expr.binding.unit)) => {}
                (Route::Derived(_), Slot::Expression { enabled: false, .. } | Slot::BoundedLength { enabled: false, .. }) => {}
                (Route::Pick(_) | Route::PickGroup { .. }, Slot::Pick) | (Route::Panel(_), Slot::Ordinary) | (Route::Derived(_), Slot::Derived) => {}
                (Route::NonSpatial { reason, .. }, Slot::UnspecifiedQuantity | Slot::Expression { unit: None, .. })
                    if !reason.trim().is_empty() && !mode.expressions.contains_key(field) =>
                {
                    mode.notes.push(format!("{}: non-spatial field {field} ({reason})", mode.key));
                }
                (
                    Route::PanelOnly { reason, reviewer, .. },
                    Slot::Expression { .. } | Slot::BoundedLength { enabled: true, .. } | Slot::UnspecifiedQuantity,
                ) if !reason.trim().is_empty() && !reviewer.trim().is_empty() && !mode.expressions.contains_key(field) => {
                    has_omission = true;
                    mode.notes.push(format!("{}: panel-only field {field} ({reason}, reviewed by {reviewer})", mode.key));
                }
                _ => return Err(format!("{}: incompatible or unreviewed route for {field}", mode.key)),
            }
        }
        if !pending.is_empty() || !drivers.is_empty() {
            return Err(format!("{}: unclassified fields {:?}, unused drivers {:?}", mode.key, pending.keys(), drivers.keys()));
        }
        if panel_only && has_omission {
            mode.notes.push(format!("{}: all spatial inputs are panel-only", mode.key));
        }
        Ok(mode)
    }
}

impl Mode {
    /// Single-batch convenience for tools that borrow all fields at once.
    pub fn bind(key: NodeId, parent: &NodeId, fields: &[Field<'_>], inputs: &[Input<'_>], canvas: Option<&Node>) -> Result<Self, String> {
        Visit::new(parent.clone()).batch(fields)?.finish(key, inputs, canvas)
    }

    pub fn expression(&self, field: &NodeId) -> Option<&Evaluated> {
        self.expressions.get(field)
    }

    pub fn pick(&self, role: &NodeId) -> Option<&NodeId> {
        self.picks.get(role)
    }
}

/// A tool that has no command schema supplies the authoritative inventory
/// explicitly. With a schema, the registry checks the keys against the engine.
pub enum Registration {
    Interactive {
        command: &'static str,
        boundary: NodeId,
        modes: Vec<Mode>,
        inventory: Option<&'static [&'static str]>,
    },
    NonInteractive {
        command: &'static str,
        reason: &'static str,
    },
    /// A command that does nothing but open the window of `opens`, an exempt command (one of
    /// `xtask/viewport-legacy.txt`), with some of its choices made. It takes exactly the inputs of
    /// `opens`: a command with an input of its own needs its own definition. It counts as defined
    /// only while `opens` is exempt, so the definition of `opens` brings this one's with it.
    OpensWindowOf {
        command: &'static str,
        opens: &'static str,
    },
}

pub type Definition = fn() -> Result<Registration, String>;

/// What to add for a new command that has no definition: for one that never opens a tool, the line
/// to copy.
fn missing(command: &str, interactive: bool) -> String {
    let list = "REGISTRATIONS in crates/ui-egui/src/tools.rs";
    if interactive {
        return format!(
            "{command} can open a tool and has no definition. Add one to {list}: \"Registering a command\" in docs/design/ui-architecture.md says how."
        );
    }
    format!(
        "{command} has no definition. It opens no tool, so add this line to {list}, with your reason:\n    || Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {{ command: \"{command}\", reason: \"why it never opens a tool\" }}),"
    )
}

/// Check each live command once. The caller supplies engine contracts and
/// observed starts without introducing an engine dependency into ui-intent.
pub fn audit<'a>(
    commands: impl IntoIterator<Item = &'a str>,
    legacy: &str,
    definitions: &[Definition],
    schema: impl Fn(&str) -> Option<serde_json::Value>,
    interactive: impl Fn(&str) -> bool,
) -> Result<Vec<String>, String> {
    let mut remaining = BTreeSet::new();
    for command in commands {
        if command.trim().is_empty() || !remaining.insert(command) {
            return Err(format!("invalid or duplicate command {command}"));
        }
    }
    for id in legacy.lines() {
        if !remaining.remove(id) {
            return Err(format!(
                "{id} is in xtask/viewport-legacy.txt, but no command has that name any more, or it is listed twice. Remove its line there. A renamed command needs a definition under its new name."
            ));
        }
    }
    let mut report = Vec::new();
    for definition in definitions {
        let entry = definition()?;
        let &command = match &entry {
            Registration::Interactive { command, .. }
            | Registration::NonInteractive { command, .. }
            | Registration::OpensWindowOf { command, .. } => command,
        };
        if !remaining.remove(command) {
            return Err(format!("unknown or repeated registration {command}"));
        }
        match entry {
            Registration::NonInteractive { reason, .. } => {
                if reason.trim().is_empty() || interactive(command) {
                    return Err(format!("{command}: invalid non-interactive classification"));
                }
                report.push(format!("{command}: non-interactive ({reason})"));
            }
            Registration::OpensWindowOf { opens, .. } => {
                if !legacy.lines().any(|id| id == opens) {
                    return Err(format!("{command}: {opens} is not exempt, so {command} needs a definition of its own"));
                }
                if !interactive(command) || !interactive(opens) {
                    return Err(format!("{command}: it and {opens} must both open a tool"));
                }
                if schema(command).is_none_or(|inputs| schema(opens) != Some(inputs)) {
                    return Err(format!("{command}: its inputs are not those of {opens}, so it needs a definition of its own"));
                }
                report.push(format!("{command}: opens the window of {opens}"));
            }
            Registration::Interactive { modes, inventory, boundary, .. } => {
                if modes.is_empty() {
                    return Err(format!("{command}: no declared modes"));
                }
                let contract = match (schema(command), inventory) {
                    (Some(schema), None) => Contract::from_schema(&schema).map_err(|e| format!("{command}: {e}"))?,
                    (None, Some(keys)) => {
                        let unique: BTreeSet<_> = keys.iter().map(|s| (*s).to_owned()).collect();
                        if unique.len() != keys.len() || unique.iter().any(|key| key.trim().is_empty()) {
                            return Err(format!("{command}: invalid or duplicate inventory slot"));
                        }
                        report.push(format!("{command}: review the explicit input inventory. No command schema is available."));
                        Contract { parameters: unique, modes: BTreeSet::new() }
                    }
                    _ => return Err(format!("{command}: use its schema or supply an input inventory if absent")),
                };
                if contract.parameters.contains("mode") && contract.modes.is_empty() {
                    report.push(format!("{command}: review the mode list against the tool. Its schema has no finite discriminator."));
                }
                let keys = contract.parameters;
                let mut names = BTreeSet::new();
                for mode in modes {
                    if mode.boundary != boundary || !names.insert(mode.key.clone()) || mode.parameters != keys {
                        return Err(format!(
                            "{command}: wrong boundary, duplicate mode or incomplete inputs for {} (expected {keys:?}, got {:?})",
                            mode.key, mode.parameters
                        ));
                    }
                    report.extend(mode.notes.into_iter().map(|line| format!("{command}: {line}")));
                }
                if let Some(missing) = contract.modes.difference(&names).next() {
                    return Err(format!("{command}: unclassified mode {missing}"));
                }
            }
        }
    }
    if !remaining.is_empty() {
        return Err(remaining.into_iter().map(|command| missing(command, interactive(command))).collect::<Vec<_>>().join("\n"));
    }
    Ok(report)
}
