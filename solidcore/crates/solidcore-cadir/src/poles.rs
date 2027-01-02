//! A model's vertices beside a pole of a face they bound, put on it.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::LoopBoundary;
use cadmpeg_ir::units::FinitePoint3;
use solidcore_record::brep::{Curve, Surface};
use solidcore_step::assembly::{closed_edge_stays_by, periodic_edge, pole_stood_for};

use crate::{Model, geometry};

/// The distance (mm) within which a point is at a pole, and two faces' poles are one: the rounding
/// of a written coordinate, not an offset.
const ROUNDING: f64 = 1e-9;

/// The vertices of `ir` that stand for a pole of a sphere, cone or revolution they bound
/// by the tolerance stated for the vertex alone ([`pole_stood_for`]), their points moved onto it:
/// for a writer whose format states one accuracy for the whole part and has no place for a
/// vertex's own. Where a dome's top point lay beside its pole by no more than its own tolerance,
/// such a file held a point farther from the pole than all it stated.
///
/// A vertex stays where an edge would be left without length, its other end beside the same pole,
/// where a closed edge at it lies all beside the pole (the rim of a cone's tip cut flat),
/// and where its point is also another vertex's that does not stand for the same pole.
pub fn seat_vertices_on_poles(ir: &mut CadIr) {
    let moved = seats(ir);
    for point in &mut ir.geometry.points {
        if let Some(pole) = moved.get(point.id.as_str()) {
            point.set_position(*pole);
        }
    }
}

/// The points to move, by id, each with the pole it goes to.
fn seats(ir: &CadIr) -> BTreeMap<String, FinitePoint3> {
    let model = Model::of(ir);
    let mut seats: HashMap<&str, (f64, [f64; 3])> = HashMap::new();
    for face in &ir.geometry.faces {
        let Some(surface) = model.surfaces.get(face.surface.as_str()) else {
            continue;
        };
        let Ok(Some((geometry::FaceSurface::Record(surface), _))) =
            geometry::surface(&surface.geometry, model.fit)
        else {
            continue;
        };
        if matches!(surface, Surface::Plane { .. } | Surface::Cylinder { .. }) {
            continue;
        }
        for v in vertices_of(&model, face) {
            let Some((at, own)) = at(&model, v) else {
                continue;
            };
            let Some(pole) = pole_stood_for(&surface, at, ROUNDING, own) else {
                continue;
            };
            let gap = distance(at, pole);
            if seats.get(v).is_none_or(|(g, _)| gap < *g) {
                seats.insert(v, (gap, pole));
            }
        }
    }
    let mut stay: HashSet<&str> = HashSet::new();
    for edge in &ir.geometry.edges {
        let ends: Vec<&str> = edge.vertices().map(|v| v.as_str()).collect();
        if let [a, b] = ends.as_slice()
            && a != b
            && let (Some((_, p)), Some((_, q))) = (seats.get(a), seats.get(b))
            && let (Some((_, own)), Some((_, other))) = (at(&model, a), at(&model, b))
            && distance(*p, *q) <= own.max(other).max(ROUNDING)
        {
            stay.extend([a, b]);
        }
        // A closed edge has one vertex, at both its ends.
        if let [a, b] = ends.as_slice()
            && a == b
            && let (Some((_, pole)), Some((_, own))) = (seats.get(a), at(&model, a))
            && let Some((curve, interval)) = closed_curve(&model, edge)
            && closed_edge_stays_by(*pole, &curve, interval, ROUNDING, own)
        {
            stay.insert(a);
        }
    }
    let mut moved: BTreeMap<&str, [f64; 3]> = BTreeMap::new();
    let mut kept: HashSet<&str> = HashSet::new();
    for vertex in &ir.geometry.vertices {
        let id = vertex.id.as_str();
        let pole = seats
            .get(id)
            .filter(|(gap, _)| *gap > ROUNDING && !stay.contains(id))
            .map(|(_, pole)| *pole);
        match pole {
            Some(pole) => {
                let point = vertex.point.as_str();
                if distance(*moved.entry(point).or_insert(pole), pole) > ROUNDING {
                    kept.insert(point);
                }
            }
            None => {
                kept.insert(vertex.point.as_str());
            }
        }
    }
    let moved = moved.into_iter().filter(|(point, _)| !kept.contains(point));
    moved
        .filter_map(|(point, [x, y, z])| {
            Some((point.to_string(), FinitePoint3::new(Point3::new(x, y, z))?))
        })
        .collect()
}

/// The curve of a closed `edge` and the edge's interval on it; `None` for an edge without one (a
/// pole's own, of no length).
fn closed_curve(model: &Model<'_>, edge: &cadmpeg_ir::topology::Edge) -> Option<(Curve, [f64; 2])> {
    let carrier = model.curves.get(edge.carrier.curve()?.as_str())?;
    let interval = edge.param_range()?.get();
    match geometry::curve(&carrier.geometry, model.fit).ok()?? {
        geometry::Carrier::Curve { curve, periodic } if periodic => {
            periodic_edge(curve, interval).ok()
        }
        geometry::Carrier::Curve { curve, .. } => Some((curve, interval)),
        geometry::Carrier::Stretched {
            frame,
            radii,
            ahead,
        } => Some((Curve::Ellipse { frame, radii }, interval.map(|t| t - ahead))),
        // Neither closes.
        geometry::Carrier::Parabola { .. } | geometry::Carrier::Hyperbola { .. } => None,
    }
}

/// The vertices that bound `face`.
fn vertices_of<'a>(model: &Model<'a>, face: &'a cadmpeg_ir::topology::Face) -> Vec<&'a str> {
    let mut out = Vec::new();
    for l in face.loops.stated() {
        let Some(l) = model.loops.get(l.as_str()) else {
            continue;
        };
        match &l.boundary {
            LoopBoundary::Vertex { vertex, .. } => out.push(vertex.as_str()),
            LoopBoundary::Ring(ring) => {
                let edges = ring
                    .coedges()
                    .iter()
                    .filter_map(|c| model.coedges.get(c.as_str()))
                    .filter_map(|c| model.edges.get(c.edge.as_str()));
                out.extend(edges.flat_map(|e| e.vertices()).map(|v| v.as_str()));
            }
        }
    }
    out
}

/// Where vertex `v` is, and the tolerance stated for it alone (0 where there is none).
fn at(model: &Model<'_>, v: &str) -> Option<([f64; 3], f64)> {
    let vertex = model.vertices.get(v)?;
    let p = model.points.get(vertex.point.as_str())?.position().get();
    Some(([p.x, p.y, p.z], vertex.tolerance.map_or(0.0, |t| t.get())))
}

fn distance([x, y, z]: [f64; 3], [a, b, c]: [f64; 3]) -> f64 {
    let d = solidcore::Vec3::new(x - a, y - b, z - c);
    d.length()
}
