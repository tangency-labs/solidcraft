//! The checked definition of the Prism window (see `tools::REGISTRATIONS`): each row it shows, and
//! which of the command's inputs the row fills. The sizes, angles and place also say how they act on
//! the prism, so that a handle in the view can set them.

use solidcraft_engine::doc::Document;
use solidcraft_engine::doc::expr::Kind;
use solidcraft_ui_intent::form::registration::{Input, Mode, Registration, Route, Visit};
use solidcraft_ui_intent::form::{Accessory, Field, GeometryPick, PickOutcome, Quantity};
use solidcraft_ui_intent::manipulation::{Binding, Datum, Frame, ManipulationSet, Motion, Operation, TurnDomain};
use solidcraft_ui_intent::{Availability, CommitPolicy, GroupPurpose, Hints, Node, NodeId, NodeKind, Text, ValueData, ValueNode, ValueType};

/// How a row's value acts: a length along a direction, or an angle round an axis.
#[derive(Clone, Copy)]
enum Acts {
    Along([f64; 3]),
    Round([f64; 3]),
}

const X: [f64; 3] = [1.0, 0.0, 0.0];
const Y: [f64; 3] = [0.0, 1.0, 0.0];
const Z: [f64; 3] = [0.0, 0.0, 1.0];

/// The window's size rows after Sides and Diameter or Radius, with the command's input of the same
/// name, a text each can hold, and how it acts.
const SIZES: [(&str, &str, Acts); 5] = [
    ("height", "20 mm", Acts::Along(Z)),
    ("taper", "0 deg", Acts::Round(Y)),
    ("twist", "0 deg", Acts::Round(Z)),
    ("tilt", "0 deg", Acts::Round(Y)),
    ("tilt_direction", "0 deg", Acts::Round(Z)),
];

/// The place of the base's centre.
const PLACE: [(&str, &str, Acts); 3] =
    [("center.x", "center_x", Acts::Along(X)), ("center.y", "center_y", Acts::Along(Y)), ("center.z", "center_z", Acts::Along(Z))];

/// The Prism window, sized by its diameter or by its radius.
pub(crate) fn prism() -> Result<Registration, String> {
    let boundary = id("solid.prism")?;
    let modes = vec![mode(&boundary, "diameter", "radius")?, mode(&boundary, "radius", "diameter")?];
    Ok(Registration::Interactive { command: "solid.prism", boundary, modes, inventory: None })
}

/// The size rows of the window by the name of their field, in their order.
#[cfg(test)]
pub(crate) fn size_rows(size: &'static str) -> Vec<&'static str> {
    ["sides", size].into_iter().chain(SIZES.iter().map(|(key, ..)| *key)).collect()
}

fn mode(boundary: &NodeId, size: &str, other: &str) -> Result<Mode, String> {
    let child = |name: &str| boundary.child(name).map_err(|e| format!("solid.prism: {name}: {e}"));
    let (point, targets) = (pick("Point"), pick("Target Bodies"));
    let mut sides = "6".to_owned();
    let (mut sized_by, mut operation, mut keep) = (0, 0, false);
    let (mut body_name, mut component_name) = (String::new(), String::new());
    let mut visit = Visit::new(boundary.clone()).batch(&[
        Field::accessory("pick_0", Accessory::GeometryPick(&point, &mut PickOutcome::default())),
        Field::segments("size", "Size", &mut sized_by, &["Diameter", "Radius"], &[]),
        Field::expr("sides", "ui.cell_grid.sides", &mut sides, ""),
        Field::choice("pr_op", "Operation", &mut operation, &crate::dialogs_new_component::LABELS),
        Field::accessory("targets", Accessory::GeometryPick(&targets, &mut PickOutcome::default())),
        Field::toggle("keep_removed", "ui.cut_keep_removed", &mut keep),
        Field::text("body_name", "ui.body_name", &mut body_name, ""),
        Field::text(crate::dialogs_new_component::NAME, "ui.component_name", &mut component_name, ""),
    ])?;
    let system = |parameter, reason| Input { parameter: Some(parameter), route: Route::System { reason } };
    let mut inputs = vec![
        Input { parameter: None, route: Route::Pick(child("pick_0")?) },
        Input { parameter: None, route: Route::Panel(child("size")?) },
        Input { parameter: Some("sides"), route: Route::NonSpatial { field: child("sides")?, reason: "a whole number of sides" } },
        Input { parameter: Some("operation"), route: Route::Panel(child("pr_op")?) },
        Input {
            parameter: None,
            route: Route::PickGroup {
                field: child("targets")?,
                role: child("targets")?,
                parameters: &["targets", "targets[]", "all_bodies_touched"],
            },
        },
        Input { parameter: Some("keep_removed"), route: Route::Panel(child("keep_removed")?) },
        Input { parameter: Some("body_name"), route: Route::Panel(child("body_name")?) },
        Input { parameter: Some("component_name"), route: Route::Panel(child(crate::dialogs_new_component::NAME)?) },
        system(other, "the size is given the other way"),
        system("center[]", "the X, Y and Z rows give the point's coordinates"),
        system("new_component", "the operation New Component"),
        system("body_names", "for programs: the window makes one body"),
        system("body_names[]", "for programs: the window makes one body"),
        system("name", "features are named in the timeline"),
        system("participants", "for programs: the window sends its targets"),
        system("participants[]", "for programs: the window sends its targets"),
        system("target_features", "for programs: the window picks bodies"),
        system("target_features[]", "for programs: the window picks bodies"),
        system("touching", "for programs: pieces that share no face stay separate"),
    ];

    let sizes = std::iter::once((size, size, "20 mm", Acts::Along(X))).chain(SIZES.map(|(key, text, acts)| (key, key, text, acts)));
    let place = PLACE.map(|(parameter, field, acts)| (parameter, field, "0 mm", acts));
    let doc = Document::default();
    let (mut bindings, mut operations, mut values) = (Vec::new(), Vec::new(), Vec::new());
    for (parameter, name, text, acts) in sizes.chain(place) {
        let field = child(name)?;
        let (kind, quantity, binding, motion, ty) = match acts {
            Acts::Along(direction) => {
                let motion = Motion::Span { length: field.clone(), direction };
                (Kind::Length, Quantity::Length, Binding::length(field.clone()), motion, ValueType::Length)
            }
            Acts::Round(axis) => {
                let motion = Motion::Turn { angle: field.clone(), axis, domain: TurnDomain::Orientation };
                (Kind::Angle, Quantity::Angle, Binding::angle(field.clone()), motion, ValueType::Angle)
            }
        };
        let mut source = text.to_owned();
        visit = visit.batch(&[Field::expr(name, name, &mut source, "").with_quantity(quantity)])?;
        let mut amount = 0.0;
        visit = visit.evaluate(binding.clone(), |source| {
            amount = crate::length_input::eval(&doc, source, kind).map_err(|e| e.to_string())?;
            Ok(amount)
        })?;
        let datum = Datum { reference: child("pick_0")?, frame: Frame::World, origin_mm: [0.0; 3] };
        operations.push(Operation { id: child(&format!("{name}_handle"))?, datum, motion });
        bindings.push(binding);
        let value = if matches!(acts, Acts::Along(_)) { ValueData::Length(amount) } else { ValueData::Angle(amount) };
        values.push(node(
            field.clone(),
            NodeKind::Value(ValueNode {
                label: Some(Text::User(name.to_owned())),
                ty,
                value,
                revision: 0,
                availability: Availability::Enabled,
                commit: CommitPolicy::OnSubmit,
                help: None,
            }),
        ));
        inputs.push(Input { parameter: Some(parameter), route: Route::Driver(field) });
    }
    let rows = node(child("rows")?, NodeKind::Group { purpose: GroupPurpose::Inline, label: None, children: values });
    let canvas = node(child("handles")?, ManipulationSet::new(bindings, operations).canvas(rows)?);
    visit.finish(id(size)?, &inputs, Some(&canvas))
}

fn id(name: &str) -> Result<NodeId, String> {
    NodeId::new(name).map_err(|e| format!("solid.prism: {name}: {e}"))
}

fn pick(label: &'static str) -> GeometryPick<'static> {
    GeometryPick {
        label,
        prompt: "",
        help: "",
        active: true,
        filled: false,
        available: true,
        clearable: false,
        expanded: None,
        chain: None,
        listed: None,
        colour: None,
    }
}

fn node(id: NodeId, kind: NodeKind) -> Node {
    Node { id, kind, hints: Hints::default() }
}
