//! Input to the sufficiency pass, gathered using existing read-only headless commands.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde_json::{Value, json};

use super::{Point, close, distance};
use crate::drawing_standards::{McpSession, ModelInspection};

#[derive(Debug, Default, Deserialize)]
pub(in crate::drawing_standards) struct Input {
    pub views: BTreeSet<String>,
    pub(super) bodies: BTreeMap<String, Body>,
    pub(super) dimensions: BTreeMap<String, Dimension>,
    #[serde(default)]
    pub(super) unchecked: BTreeMap<String, String>,
    #[serde(skip)]
    edge_indices: BTreeMap<String, BTreeMap<String, usize>>,
    #[serde(skip)]
    placed_names: BTreeMap<(String, Vec<u64>), String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct Body {
    #[serde(default)]
    pub definition: Option<String>,
    #[serde(default)]
    pub path: Vec<u64>,
    pub bbox: Bounds,
    pub edges: BTreeMap<String, Edge>,
    pub planes: BTreeMap<String, Plane>,
    pub cylinders: Vec<Cylinder>,
    pub holes: Vec<Hole>,
}

#[derive(Debug, Deserialize)]
pub(super) struct Bounds {
    pub min: Point,
    pub max: Point,
}

#[derive(Debug, Deserialize)]
pub(super) struct Edge {
    pub start: Option<Point>,
    pub end: Option<Point>,
    pub length: f64,
    #[serde(default)]
    pub round: Option<Round>,
}

#[derive(Debug, Deserialize)]
pub(super) struct Plane {
    #[serde(rename = "centroid")]
    pub point: Point,
    #[serde(rename = "plane_normal")]
    pub normal: Point,
}

#[derive(Debug, Deserialize)]
pub(super) struct Cylinder {
    pub names: Vec<String>,
    pub round: Round,
}

#[derive(Clone, Copy, Debug, Deserialize)]
pub(super) struct Round {
    pub center: Point,
    pub axis: Point,
    pub diameter: f64,
}

#[derive(Debug, Deserialize)]
pub(super) struct Hole {
    #[serde(flatten)]
    pub round: Round,
    pub depth: f64,
}

#[derive(Debug, Deserialize)]
pub(super) struct Dimension {
    pub record: Record,
    pub value: Option<f64>,
    pub text: Option<String>,
    #[serde(default)]
    pub members: Vec<Member>,
}

#[derive(Debug, Deserialize)]
pub(super) struct Record {
    pub kind: Kind,
}

#[derive(Debug, Deserialize)]
pub(super) struct Member {
    pub value: f64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Kind {
    Linear {
        a: PointRef,
        b: PointRef,
        direction: Direction,
        reading: Reading,
    },
    Length {
        edge: NamedRef,
        direction: Direction,
        reading: Reading,
    },
    Faces {
        a: NamedRef,
        b: NamedRef,
        direction: Direction,
    },
    Chain {
        points: Vec<PointRef>,
        direction: Direction,
    },
    Baseline {
        origin: PointRef,
        targets: Vec<PointRef>,
        direction: Direction,
    },
    Ordinate {
        origin: PointRef,
        targets: Vec<PointRef>,
        direction: Direction,
    },
    Radial {
        edge: NamedRef,
        #[serde(default)]
        diameter: bool,
    },
    Cylinder {
        face: NamedRef,
    },
    Angle {},
    Sphere {},
    Cone {},
    Silhouettes {},
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Direction {
    Horizontal,
    Vertical,
    Aligned,
    Along([f64; 2]),
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Reading {
    Projected,
    True,
}

#[derive(Debug, Deserialize)]
pub(super) struct NamedRef {
    pub body: String,
    pub name: String,
    #[serde(default)]
    pub path: Vec<u64>,
}

#[derive(Debug, Deserialize)]
pub(super) struct PointRef {
    pub body: String,
    pub edges: Vec<String>,
    #[serde(default)]
    pub centre: bool,
    #[serde(default)]
    pub path: Vec<u64>,
}

impl Kind {
    /// Only refs which might require an exact circle lookup. Most dimensions use named corners.
    fn round_edges(&self) -> Vec<(&str, &[u64], &str)> {
        let mut points = Vec::new();
        match self {
            Self::Linear { a, b, .. } => points.extend([a, b]),
            Self::Chain { points: chain, .. } => points.extend(chain),
            Self::Baseline { origin, targets, .. } | Self::Ordinate { origin, targets, .. } => {
                points.push(origin);
                points.extend(targets);
            }
            Self::Length { edge, .. } | Self::Radial { edge, .. } => {
                return vec![(&edge.body, &edge.path, &edge.name)];
            }
            _ => {}
        }
        points
            .into_iter()
            .filter_map(|point| match point.edges.as_slice() {
                [name] if point.centre => Some((point.body.as_str(), point.path.as_slice(), name.as_str())),
                _ => None,
            })
            .collect()
    }
}

#[derive(Deserialize)]
struct Inspected<T> {
    index: usize,
    name: Option<String>,
    #[serde(flatten)]
    data: T,
}

#[derive(Deserialize)]
struct Faces {
    faces: Vec<Inspected<Face>>,
}

#[derive(Deserialize)]
struct Face {
    surface_type: String,
    centroid: Point,
    plane_normal: Option<Point>,
}

#[derive(Deserialize)]
struct Edges {
    edges: Vec<Inspected<Edge>>,
}

#[derive(Deserialize)]
struct Measurement {
    bodies: Vec<MeasuredBody>,
}

#[derive(Deserialize)]
struct MeasuredBody {
    name: String,
    bbox: Option<Bounds>,
    measured_by: Option<String>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct Holes {
    holes: Vec<Hole>,
    unchecked: Vec<Unchecked>,
}

#[derive(Deserialize)]
struct Unchecked {
    reason: String,
}

#[derive(Deserialize)]
struct Drawing {
    sources: Vec<Source>,
}

#[derive(Deserialize)]
struct Source {
    id: String,
    path: Option<String>,
}

#[derive(Deserialize)]
struct View {
    source: String,
    kind: String,
    settings: ViewSettings,
    bodies: Vec<ViewBody>,
}

#[derive(Deserialize)]
struct ViewSettings {
    configuration: Setting,
    exploded: Setting,
    pose: Setting,
}

#[derive(Deserialize)]
struct Setting {
    value: Value,
}

#[derive(Deserialize)]
struct ViewBody {
    body: String,
    path: Vec<u64>,
    drawn: bool,
}

impl View {
    fn supported(&self, drawing: &Drawing) -> bool {
        drawing.sources.iter().any(|source| source.id == self.source && source.path.is_none())
            && self.kind != "flat"
            && self.settings.configuration.value == "active"
            && self.settings.exploded.value == "assembled"
            && self.settings.pose.value == "designed"
    }
}

pub(in crate::drawing_standards) fn gather_model(
    session: &mut McpSession,
    models: &mut ModelInspection,
    drawing: &Value,
    views: &BTreeMap<String, Value>,
    input: &mut Input,
) -> Result<(), String> {
    let drawing: Drawing = parse("drawing.inspect", drawing.clone())?;
    let mut bodies = BTreeSet::new();
    for (id, view) in views {
        let view: View = parse("drawing.view.inspect", view.clone())?;
        if !view.supported(&drawing) {
            input.unchecked.insert(id.clone(), "The view uses a different source, configuration, pose or model representation.".into());
            continue;
        }
        input.views.insert(id.clone());
        bodies.extend(view.bodies.into_iter().filter(|body| body.drawn).map(|body| (body.body, body.path)));
    }
    if bodies.is_empty() {
        return Ok(());
    }

    // The view names a body by its definition and occurrence path. The inspection commands
    // take the placed body's name.
    let mut placed = BTreeMap::new();
    for (definition, path) in bodies {
        if let Some(name) = models.placed_name(session, &definition, &path)? {
            if !path.is_empty() {
                input.placed_names.insert((definition.clone(), path.clone()), name.clone());
            }
            placed.insert(name, (definition, path));
        } else {
            input.unchecked.insert(format!("{definition} {path:?}"), "The model lookup did not identify this placed body.".into());
        }
    }
    if placed.is_empty() {
        return Ok(());
    }
    let measured: Measurement = request(session, "inspect.measure", json!({"bodies": placed.keys().collect::<Vec<_>>()}))?;
    let mut measured: BTreeMap<_, _> = measured.bodies.into_iter().map(|body| (body.name.clone(), body)).collect();
    for (name, (definition, path)) in placed {
        let Some(body) = measured.remove(&name) else {
            input.unchecked.insert(name, "The body is absent from the model measurements.".into());
            continue;
        };
        let Some(bbox) = body.bbox.filter(|_| body.measured_by.as_deref() == Some("smlib")) else {
            input.unchecked.insert(name, body.error.unwrap_or_else(|| "The body has no exact model bounds.".into()));
            continue;
        };
        let faces: Faces = parse("model.faces", models.read(session, "model.faces", &name)?)?;
        let edges: Edges = parse("model.edges", models.read(session, "model.edges", &name)?)?;
        let holes: Holes = request(session, "inspect.holes", json!({"body": name}))?;
        if let Some(error) = holes.unchecked.first() {
            input.unchecked.insert(name.clone(), error.reason.clone());
        }

        input.edge_indices.insert(name.clone(), edges.edges.iter().filter_map(|edge| Some((edge.name.clone()?, edge.index))).collect());
        let mut model = Body {
            definition: Some(definition),
            path,
            bbox,
            edges: edges.edges.into_iter().filter_map(|edge| Some((edge.name?, edge.data))).collect(),
            planes: BTreeMap::new(),
            cylinders: Vec::new(),
            holes: holes.holes,
        };
        for face in faces.faces {
            let label = face.name.unwrap_or_else(|| format!("face {}", face.index));
            match face.data.surface_type.as_str() {
                "plane" => {
                    if let Some(normal) = face.data.plane_normal {
                        model.planes.insert(label, Plane { point: face.data.centroid, normal });
                    }
                }
                "cylinder" => {
                    let item = measure_item(session, &name, "face", face.index)?;
                    if item.get("circumference").is_some() {
                        let round: Round = parse("inspect.measure cylinder", item)?;
                        // One measured surface patch may be listed under several names.
                        if let Some(found) = model.cylinders.iter_mut().find(|c| {
                            close(c.round.diameter, round.diameter)
                                && close(distance(c.round.center, round.center), 0.0)
                                && close(super::dot(c.round.axis, round.axis).abs(), 1.0)
                        }) {
                            found.names.push(label);
                        } else {
                            model.cylinders.push(Cylinder { names: vec![label], round });
                        }
                    }
                }
                _ => {}
            }
        }
        input.bodies.insert(name, model);
    }
    Ok(())
}

pub(in crate::drawing_standards) fn gather_dimension(session: &mut McpSession, id: &str, reply: &Value, input: &mut Input) -> Result<(), String> {
    let dimension: Dimension = parse("drawing.dimension.inspect", reply.clone())?;
    for (definition, path, edge) in dimension.record.kind.round_edges() {
        let body = if path.is_empty() {
            definition
        } else if let Some(name) = input.placed_names.get(&(definition.to_string(), path.to_vec())) {
            name
        } else {
            continue;
        };
        let Some(data) = input.bodies.get_mut(body).and_then(|body| body.edges.get_mut(edge)) else {
            continue;
        };
        // Length picks only need curve inspection when the endpoints don't form a straight edge.
        if data.round.is_some() || data.start.zip(data.end).is_some_and(|(a, b)| close(distance(a, b), data.length)) {
            continue;
        }
        // Use the named edge's index so a nearby rim or a coincident edge cannot be substituted.
        // Names alone aren't accepted by inspect.measure.
        if let Some(index) = input.edge_indices.get(body).and_then(|edges| edges.get(edge)) {
            let item = measure_item(session, body, "edge", *index)?;
            if item.get("round").is_some() {
                data.round = Some(parse("inspect.measure circular edge", item)?);
            }
        }
    }
    input.dimensions.insert(id.to_string(), dimension);
    Ok(())
}

fn measure_item(session: &mut McpSession, body: &str, kind: &str, index: usize) -> Result<Value, String> {
    let answer = session.cmd("inspect.measure", json!({"items": [{"type": kind, "body": body, "index": index}]}))?;
    answer.get("items").and_then(|items| items.get(0)).cloned().ok_or_else(|| format!("inspect.measure returned no {kind} {index} for {body}"))
}

pub(in crate::drawing_standards) fn supports_view(drawing: &Value, view: &Value) -> Result<bool, String> {
    let drawing: Drawing = parse("drawing.inspect", drawing.clone())?;
    let view: View = parse("drawing.view.inspect", view.clone())?;
    Ok(view.supported(&drawing))
}

fn parse<T: serde::de::DeserializeOwned>(command: &str, value: Value) -> Result<T, String> {
    serde_json::from_value(value).map_err(|error| format!("{command}: {error}"))
}

fn request<T: serde::de::DeserializeOwned>(session: &mut McpSession, command: &str, params: Value) -> Result<T, String> {
    parse(command, session.cmd(command, params)?)
}
