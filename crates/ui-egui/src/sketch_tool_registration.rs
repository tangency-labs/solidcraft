//! Checked definitions of the sketch tools that draw a shape from clicked points and value boxes
//! (see `tools::REGISTRATIONS`). The fields are the boxes the tool shows beside the pointer
//! (`sketch_dims::boxes_for`), so a box added there without a route here fails the registry test.

use solidcraft_engine::doc::Document;
use solidcraft_engine::doc::expr::Kind;
use solidcraft_ui_intent::form::registration::{Input, Mode, Registration, Route, Visit};
use solidcraft_ui_intent::form::{Accessory, Field, GeometryPick, PickOutcome, Quantity};
use solidcraft_ui_intent::manipulation::{Binding, Datum, Frame, ManipulationSet, Motion, Operation, TurnDomain};
use solidcraft_ui_intent::{Availability, CommitPolicy, GroupPurpose, Hints, Node, NodeId, NodeKind, Text, ValueData, ValueNode, ValueType};

/// A point the tool asks for, with the command's inputs that the click fills.
type Click = (&'static str, &'static [&'static str]);

/// One value box: its label in `sketch_dims::boxes_for`, its field, a text it can hold, the click
/// it is measured from, the way it grows in the sketch's plane (an angle: the axis it turns
/// round), and the command's input it sends. `None`: it only moves the point being placed.
struct ValueBox {
    label: &'static str,
    field: &'static str,
    text: &'static str,
    from: &'static str,
    direction: [f64; 3],
    parameter: Option<&'static str>,
}

const X: [f64; 3] = [1.0, 0.0, 0.0];
const Y: [f64; 3] = [0.0, 1.0, 0.0];
const Z: [f64; 3] = [0.0, 0.0, 1.0];

/// Rounded Center Rectangle: the centre, then a corner with its Width, Height and Radius boxes.
pub(crate) fn rounded_center() -> Result<Registration, String> {
    let sized = |label, field, text, direction| ValueBox { label, field, text, from: "center", direction, parameter: None };
    register(
        "sketch.rectangle.rounded_center",
        &[("center", &["center[]", "center.x", "center.y"]), ("corner", &["corner[]", "corner.x", "corner.y"])],
        &[
            sized("Width", "width", "40 mm", X),
            sized("Height", "height", "20 mm", Y),
            ValueBox { label: "Radius", field: "radius", text: "4 mm", from: "corner", direction: X, parameter: Some("radius") },
        ],
    )
}

/// Rounded 3-Point Rectangle: the first edge with its Length and Angle boxes, then a point on the
/// opposite edge with its Width and Radius boxes.
pub(crate) fn rounded_three_point() -> Result<Registration, String> {
    let sized = |label, field, text, direction| ValueBox { label, field, text, from: "p0", direction, parameter: None };
    register(
        "sketch.rectangle.rounded_three_point",
        &[("p0", &["p0[]", "p0.x", "p0.y"]), ("p1", &["p1[]", "p1.x", "p1.y"]), ("p2", &["p2[]", "p2.x", "p2.y"])],
        &[
            sized("Length", "length", "30 mm", X),
            sized("Angle", "angle", "0 deg", Z),
            sized("Width", "width", "20 mm", Y),
            ValueBox { parameter: Some("radius"), ..sized("Radius", "radius", "4 mm", X) },
        ],
    )
}

fn register(command: &'static str, clicks: &[Click], boxes: &[ValueBox]) -> Result<Registration, String> {
    let shown: Vec<&str> = (0..clicks.len()).flat_map(|placed| crate::sketch_dims::boxes_for(command, placed)).map(|b| b.label).collect();
    let declared: Vec<&str> = boxes.iter().map(|b| b.label).collect();
    if shown != declared {
        return Err(format!("{command}: the tool shows the boxes {shown:?}, and its definition has {declared:?}"));
    }
    let boundary = NodeId::new(command).map_err(|e| format!("{command}: {e}"))?;
    let id = |name: &str| boundary.child(name).map_err(|e| format!("{command}: {name}: {e}"));

    let mut visit = Visit::new(boundary.clone());
    let mut inputs = Vec::new();
    for (name, parameters) in clicks {
        let pick = GeometryPick {
            label: name,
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
        };
        visit = visit.batch(&[Field::accessory(name, Accessory::GeometryPick(&pick, &mut PickOutcome::default()))])?;
        inputs.push(Input { parameter: None, route: Route::PickGroup { field: id(name)?, role: id(name)?, parameters } });
    }

    let doc = Document::default();
    let (mut bindings, mut operations, mut values) = (Vec::new(), Vec::new(), Vec::new());
    for b in boxes {
        let field = id(b.field)?;
        let turns = b.label == "Angle";
        let (kind, quantity, binding) = if turns {
            (Kind::Angle, Quantity::Angle, Binding::angle(field.clone()))
        } else {
            (Kind::Length, Quantity::Length, Binding::length(field.clone()))
        };
        let mut text = b.text.to_owned();
        visit = visit.batch(&[Field::expr(b.field, b.label, &mut text, "").with_quantity(quantity)])?;
        let mut size = 0.0;
        visit = visit.evaluate(binding.clone(), |source| {
            size = crate::length_input::eval(&doc, source, kind).map_err(|e| e.to_string())?;
            Ok(size)
        })?;
        let motion = if turns {
            Motion::Turn { angle: field.clone(), axis: b.direction, domain: TurnDomain::Orientation }
        } else {
            Motion::Span { length: field.clone(), direction: b.direction }
        };
        let datum = Datum { reference: id(b.from)?, frame: Frame::Support(id("sketch")?), origin_mm: [0.0; 3] };
        operations.push(Operation { id: id(&format!("{}_handle", b.field))?, datum, motion });
        bindings.push(binding);
        values.push(node(
            field.clone(),
            NodeKind::Value(ValueNode {
                label: Some(Text::User(b.label.to_owned())),
                ty: if turns { ValueType::Angle } else { ValueType::Length },
                value: if turns { ValueData::Angle(size) } else { ValueData::Length(size) },
                revision: 0,
                availability: Availability::Enabled,
                commit: CommitPolicy::OnSubmit,
                help: None,
            }),
        ));
        inputs.push(Input { parameter: b.parameter, route: Route::Driver(field) });
    }
    let fields = NodeKind::Group { purpose: GroupPurpose::Inline, label: None, children: values };
    let canvas = node(id("handles")?, ManipulationSet::new(bindings, operations).canvas(node(id("boxes")?, fields))?);

    for (parameter, reason) in [
        ("sketch", "the sketch being edited"),
        ("equal", "the square modifier key held at the click"),
        ("construction", "the Sketch Palette's construction switch"),
        ("connect", "clicked points always join the points they land on"),
    ] {
        inputs.push(Input { parameter: Some(parameter), route: Route::System { reason } });
    }
    let mode: Mode = visit.finish(id("points")?, &inputs, Some(&canvas))?;
    Ok(Registration::Interactive { command, boundary, modes: vec![mode], inventory: None })
}

fn node(id: NodeId, kind: NodeKind) -> Node {
    Node { id, kind, hints: Hints::default() }
}
