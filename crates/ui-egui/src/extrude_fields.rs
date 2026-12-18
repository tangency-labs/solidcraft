//! Extrude's existing panel fields projected into one typed manipulation
//! canvas. The dialog owns the authored spelling, including inherited blanks.
use crate::SolveApp;
use crate::dialogs::{self, Dialog, Kind};
use crate::dialogs_surface::{self, Surf};
use crate::ui_intent::form::registration::{Input, Route, Visit};
use crate::ui_intent::manipulation::{Authority, Binding, Datum, Frame, ManipulationSet, Motion, Operation, TurnDomain};
use crate::ui_intent::{Availability, CommitPolicy, GroupPurpose, Node, NodeId, NodeKind, Text, ValueData, ValueNode, ValueType};
use solidcraft_engine::doc::expr::Kind as Quantity;

pub(crate) const MODULE: &str = "tool";
type Geometry = (Datum, [f64; 3], Option<(f64, f64)>);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Slot {
    Distance,
    Distance2,
    ToOffset,
    ToOffset2,
    StartOffset,
    Taper,
    Taper2,
}

fn id(path: &str) -> Result<NodeId, String> {
    NodeId::new(path).map_err(|error| error.to_string())
}

pub(crate) fn datum(origin_mm: [f64; 3]) -> Result<Datum, String> {
    Ok(Datum { reference: id("tool/profile")?, frame: Frame::World, origin_mm })
}

impl Slot {
    const ALL: [Self; 7] = [Self::Distance, Self::ToOffset, Self::Distance2, Self::ToOffset2, Self::StartOffset, Self::Taper, Self::Taper2];

    fn key(self) -> &'static str {
        match self {
            Self::Distance => "distance",
            Self::Distance2 => "distance2",
            Self::ToOffset => "to_offset",
            Self::ToOffset2 => "to_offset2",
            Self::StartOffset => "start_offset",
            Self::Taper => "taper",
            Self::Taper2 => "taper2",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Distance => "Distance",
            Self::Distance2 => "Distance 2",
            Self::ToOffset => "To Offset",
            Self::ToOffset2 => "ui.extrude_to_offset_2",
            Self::StartOffset => "Offset",
            Self::Taper => "Taper Angle",
            Self::Taper2 => "ui.taper_angle_2",
        }
    }

    pub(crate) fn field(self, surface: bool) -> Result<NodeId, String> {
        let parent = if !surface && matches!(self, Self::StartOffset | Self::Taper | Self::Taper2) { "tool/extrude_advanced" } else { MODULE };
        id(parent)?.child(self.key()).map_err(|e| e.to_string())
    }

    pub(crate) fn from_field(field: &NodeId) -> Option<Self> {
        if field.as_str() == "tool/taper" {
            return Some(Self::Taper);
        }
        Self::ALL.into_iter().find(|slot| slot.field(false).as_ref() == Ok(field))
    }

    pub(crate) fn operation(self) -> Result<NodeId, String> {
        id("tool/handles")?.child(self.key()).map_err(|e| e.to_string())
    }

    pub(crate) fn source(self, d: &Dialog) -> Option<&str> {
        match &d.kind {
            Kind::Extrude {
                distance,
                distance2,
                direction,
                all,
                all2,
                thin,
                offset_start,
                symmetric_offset,
                start,
                to_offset,
                to_offset2,
                taper,
                taper2,
                ..
            } => {
                let both = dialogs::two_sided(*direction);
                let object = dialogs::to_object_on(&d.inputs);
                let object2 = dialogs::object_on(&d.inputs, dialogs::TO_OBJECT2);
                let next = d.extra.get("to_next").and_then(serde_json::Value::as_bool).unwrap_or(false);
                let from = dialogs::object_on(&d.inputs, dialogs::FROM_OBJECT);
                let draft = dialogs::extrude_taper_shown(*direction, *thin, !from && *offset_start && *symmetric_offset);
                match self {
                    Self::Distance if !object && !next && !all => Some(distance),
                    Self::ToOffset if object => Some(to_offset),
                    Self::Distance2 if both && !object2 && !all2 => Some(distance2),
                    Self::ToOffset2 if both && object2 => Some(to_offset2),
                    Self::StartOffset if from || *offset_start => Some(start),
                    Self::Taper if draft => Some(taper),
                    Self::Taper2 if draft && both && !object2 && !all2 => Some(taper2),
                    _ => None,
                }
            }
            Kind::Surface(Surf::Extrude { distance, direction, to_object, to_next, to_offset, taper, .. }) => match self {
                Self::ToOffset if *to_object => Some(to_offset),
                Self::Distance if !to_object && !to_next => Some(distance),
                Self::Taper if !to_object && !to_next && dialogs_surface::extrude_tapers(*direction) => Some(taper),
                _ => None,
            },
            _ => None,
        }
    }

    pub(crate) fn value(self, d: &Dialog, app: &SolveApp) -> Result<f64, String> {
        let source = self.source(d).ok_or_else(|| format!("inactive Extrude field {}", self.key()))?;
        if self == Self::Taper2 && source.trim().is_empty() {
            return Self::Taper.value(d, app);
        }
        self.evaluate(app, source)
    }

    pub(crate) fn evaluate(self, app: &SolveApp, source: &str) -> Result<f64, String> {
        let doc = &app.session.doc;
        let result = match self {
            Self::Distance | Self::Distance2 => crate::length_input::eval(doc, source, Quantity::Length),
            Self::StartOffset | Self::ToOffset | Self::ToOffset2 => crate::length_input::eval_or_zero(doc, source, Quantity::Length),
            Self::Taper | Self::Taper2 => crate::length_input::eval_or_zero(doc, source, Quantity::Angle),
        };
        result.map_err(|error| error.to_string())
    }
}

/// A direct pull has no authored distance until the existing selection
/// arbiter accepts it. Its zero origin is local to this capture.
pub(crate) fn direct(revision: u64, datum: Datum, direction: [f64; 3]) -> Result<Node, String> {
    project(revision, false, |slot| (slot == Slot::Distance).then_some(("0 mm", 0.0)), |_| Some((datum.clone(), direction, None)))
}

#[cfg(test)]
pub(crate) fn declare(
    app: &SolveApp,
    d: &Dialog,
    revision: u64,
    mut geometry: impl FnMut(Slot) -> Option<(Datum, [f64; 3])>,
) -> Result<Node, String> {
    declare_with_limits(app, d, revision, |slot| geometry(slot).map(|(datum, axis)| (datum, axis, None)))
}

/// Missing support geometry or incomplete user input leaves that field in
/// the ordinary panel. Never synthesize a model value for a failed expression.
pub(crate) fn declare_with_limits(app: &SolveApp, d: &Dialog, revision: u64, geometry: impl FnMut(Slot) -> Option<Geometry>) -> Result<Node, String> {
    let surface = matches!(d.kind, Kind::Surface(_));
    project(revision, surface, |slot| Some((slot.source(d)?, slot.value(d, app).ok()?)), geometry)
}

fn project<'a>(
    revision: u64,
    surface: bool,
    mut source: impl FnMut(Slot) -> Option<(&'a str, f64)>,
    mut geometry: impl FnMut(Slot) -> Option<Geometry>,
) -> Result<Node, String> {
    let mut visit = Visit::new(id(MODULE)?);
    let mut inputs = Vec::new();
    let mut bindings: Vec<Binding> = Vec::new();
    let mut operations = Vec::new();
    let mut children = Vec::new();
    let mut projected_taper = None;
    for slot in Slot::ALL {
        let Some((raw, mut value)) = source(slot) else { continue };
        let field = slot.field(surface)?;
        let angle = matches!(slot, Slot::Taper | Slot::Taper2);
        let mut binding = if angle { Binding::angle(field.clone()) } else { Binding::length(field.clone()) };
        let linked = slot == Slot::Taper2 && raw.trim().is_empty();
        let (route, availability) = if linked {
            let driver = Slot::Taper.field(false)?;
            let Some(recovery) = projected_taper else { continue };
            value = recovery;
            binding.authority = Authority::Linked { driver };
            (Route::Derived(field.clone()), Availability::Disabled(Text::User(solidcraft_ui_text::tr_by_id("ui.extrude_inherited_taper").to_owned())))
        } else {
            let Some((datum, axis, limits)) = geometry(slot) else { continue };
            if let Some((min, max)) = limits {
                if !min.is_finite() || !max.is_finite() || min > max {
                    continue;
                }
                binding.min = Some(min);
                binding.max = Some(max);
                // Keep the grip at the nearest reachable stop so an
                // out-of-range taper can be dragged back. Only the
                // projection changes. The dialog still owns the formula.
                if angle && value.is_finite() {
                    value = value.clamp(min, max);
                }
            }
            if !binding.accepts(value) {
                continue;
            }
            if slot == Slot::Taper {
                projected_taper = Some(value);
            }
            let motion = if angle {
                Motion::Turn { angle: field.clone(), axis, domain: TurnDomain::Sweep }
            } else {
                Motion::Span { length: field.clone(), direction: axis }
            };
            operations.push(Operation { id: slot.operation()?, datum, motion });
            (Route::Driver(field.clone()), Availability::Enabled)
        };
        visit = visit.resolved_expression(field.clone(), raw, !linked)?.evaluate(binding.clone(), |_| Ok(value))?;
        let (ty, value) = if angle { (ValueType::Angle, ValueData::Angle(value)) } else { (ValueType::Length, ValueData::Length(value)) };
        let node = ValueNode {
            label: Some(Text::User(solidcraft_ui_text::tr_label(slot.label()).to_owned())),
            ty,
            value,
            revision,
            availability,
            commit: CommitPolicy::OnRelease,
            help: None,
        };
        children.push(Node { id: field, kind: NodeKind::Value(node), hints: Default::default() });
        bindings.push(binding);
        inputs.push(Input { parameter: Some(slot.key()), route });
    }
    let fallback =
        Node { id: id("tool/fields")?, kind: NodeKind::Group { purpose: GroupPurpose::Section, label: None, children }, hints: Default::default() };
    let kind = ManipulationSet::new(bindings, operations).canvas(fallback)?;
    let canvas = Node { id: id("tool/handles")?, kind, hints: Default::default() };
    visit.finish(id(if surface { "surface" } else { "solid" })?, &inputs, Some(&canvas))?;
    Ok(canvas)
}
