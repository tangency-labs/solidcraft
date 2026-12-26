//! Check which model features the sheet's dimension references define.

mod input;

use std::collections::{BTreeMap, BTreeSet};

use input::{Body, Direction, Kind, NamedRef, PointRef, Reading, Round};
pub(super) use input::{Input, gather_dimension, gather_model, supports_view};

use super::rules::Finding;
use super::scene::{SheetBundle, Standard, ViewDirection};

type Point = [f64; 3];

// Model-space tolerances. Paper scale and the number of displayed decimals do not merge levels.
const LEVEL_MM: f64 = 1e-5;
const AXIS_TOL: f64 = 1e-7;
const AXES: [&str; 3] = ["X", "Y", "Z"];
const EXTENTS: [&str; 3] = ["width", "depth", "height"];

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= LEVEL_MM
}

fn sub(a: Point, b: Point) -> Point {
    std::array::from_fn(|i| a[i] - b[i])
}

fn dot(a: Point, b: Point) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn distance(a: Point, b: Point) -> f64 {
    let delta = sub(a, b);
    dot(delta, delta).sqrt()
}

fn principal_axis(direction: Point) -> Option<usize> {
    let len = dot(direction, direction).sqrt();
    (len > AXIS_TOL).then_some(())?;
    (0..3).find(|&axis| direction.iter().enumerate().all(|(i, component)| i == axis || component.abs() <= len * AXIS_TOL))
}

fn on_axis(point: Point, round: Round) -> bool {
    let delta = sub(point, round.center);
    let along = dot(delta, round.axis);
    close(distance(delta, round.axis.map(|x| x * along)), 0.0)
}

#[derive(Clone, Copy)]
struct Pick {
    point: Point,
    hole: Option<(usize, Point)>,
}

impl Pick {
    fn corner(point: Point) -> Self {
        Self { point, hole: None }
    }

    fn node(self, direction: Point) -> Node {
        if let Some((hole, along)) = self.hole
            && dot(along, direction).abs() <= AXIS_TOL
        {
            Node::Hole(hole)
        } else {
            Node::Level(dot(self.point, direction))
        }
    }
}

#[derive(Clone, Copy)]
enum Node {
    Level(f64),
    Hole(usize),
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Axis {
    World(usize),
    Projected([i64; 3]),
}

impl Axis {
    // Canonicalize signs so opposite views contribute to the same dimension graph.
    // Keep the exact direction for projecting references.
    const DIRECTION_SCALE: f64 = 1e10;

    fn of(vector: Point) -> Option<(Self, Point)> {
        if let Some(axis) = principal_axis(vector) {
            let axis = Self::World(axis);
            return Some((axis, axis.vector()));
        }
        let length = dot(vector, vector).sqrt();
        if !length.is_finite() || length <= AXIS_TOL {
            return None;
        }
        let first = vector.into_iter().find(|v| v.abs() > length * AXIS_TOL)?;
        let direction = vector.map(|v| v / length * first.signum());
        let key = direction.map(|v| (v * Self::DIRECTION_SCALE).round() as i64);
        Some((Self::Projected(key), direction))
    }

    fn vector(self) -> Point {
        match self {
            Self::World(axis) => std::array::from_fn(|i| if i == axis { 1.0 } else { 0.0 }),
            Self::Projected(axis) => axis.map(|v| v as f64 / Self::DIRECTION_SCALE),
        }
    }

    fn label(self) -> String {
        match self {
            Self::World(axis) => AXES[axis].into(),
            Self::Projected(_) => {
                let [x, y, z] = self.vector();
                format!("[{x:.3}, {y:.3}, {z:.3}]")
            }
        }
    }
}

struct Distance {
    axis: Axis,
    a: Node,
    b: Node,
    member: Option<usize>,
}

enum Constraint {
    Distance(Distance),
    Diameter(usize),
}

struct Axes {
    x: Point,
    y: Point,
}

impl Axes {
    fn from_view(view: &ViewDirection) -> Option<Self> {
        Some(Self { x: view.x?, y: view.y? })
    }

    fn group_direction(&self, direction: Direction, endpoints: Option<[Pick; 2]>) -> Option<Direction> {
        if matches!(direction, Direction::Aligned) {
            let [a, b] = endpoints?;
            let delta = sub(b.point, a.point);
            Some(Direction::Along([dot(delta, self.x), dot(delta, self.y)]))
        } else {
            Some(direction)
        }
    }

    fn axis(&self, direction: Direction, delta: Point, true_length: bool) -> Option<(Axis, Point)> {
        let world = match direction {
            Direction::Horizontal => self.x,
            Direction::Vertical => self.y,
            Direction::Along([x, y]) => std::array::from_fn(|i| self.x[i] * x + self.y[i] * y),
            Direction::Aligned if true_length => delta,
            Direction::Aligned => std::array::from_fn(|i| self.x[i] * dot(delta, self.x) + self.y[i] * dot(delta, self.y)),
        };
        Axis::of(world)
    }
}

struct Part<'a> {
    name: &'a str,
    model: &'a Body,
}

impl Part<'_> {
    fn owns(&self, body: &str, path: &[u64]) -> bool {
        body == self.model.definition.as_deref().unwrap_or(self.name) && path == self.model.path
    }

    fn edge(&self, reference: &NamedRef) -> Option<&input::Edge> {
        self.owns(&reference.body, &reference.path).then_some(())?;
        self.model.edges.get(&reference.name)
    }

    fn plane(&self, reference: &NamedRef) -> Option<&input::Plane> {
        self.owns(&reference.body, &reference.path).then_some(())?;
        self.model.planes.get(&reference.name)
    }

    fn point(&self, reference: &PointRef) -> Option<Pick> {
        self.owns(&reference.body, &reference.path).then_some(())?;
        if reference.centre {
            let [name] = reference.edges.as_slice() else { return None };
            let round = self.model.edges.get(name)?.round?;
            let mut matches = self.model.holes.iter().enumerate().filter(|(_, hole)| {
                let from_entry = dot(sub(round.center, hole.round.center), hole.round.axis);
                on_axis(round.center, hole.round)
                    && (dot(round.axis, hole.round.axis).abs() - 1.0).abs() <= AXIS_TOL
                    && from_entry >= -LEVEL_MM
                    && from_entry <= hole.depth + LEVEL_MM
            });
            let hole = matches.next().map(|(index, hole)| (index, hole.round.axis));
            // A shared rim is ambiguous without a named wall for the hole stack.
            if matches.next().is_some() {
                return None;
            }
            return Some(Pick { point: round.center, hole });
        }

        let mut edges = reference.edges.iter().map(|name| self.model.edges.get(name));
        let first = edges.next()??;
        let mut candidates = [first.start?, first.end?].map(Some);
        for edge in edges {
            let edge = edge?;
            for candidate in &mut candidates {
                if candidate.is_some_and(|point| ![edge.start, edge.end].into_iter().flatten().any(|end| close(distance(point, end), 0.0))) {
                    *candidate = None;
                }
            }
        }
        match candidates {
            [Some(a), Some(b)] if close(distance(a, b), 0.0) => Some(Pick::corner(a)),
            [Some(point), None] | [None, Some(point)] => Some(Pick::corner(point)),
            _ => None,
        }
    }

    fn length(&self, edge: &NamedRef, axes: &Axes) -> Option<[Pick; 2]> {
        let edge = self.edge(edge)?;
        if let Some((a, b)) = edge.start.zip(edge.end)
            && close(distance(a, b), edge.length)
        {
            return Some([Pick::corner(a), Pick::corner(b)]);
        }
        // A whole round edge viewed edge-on is also a valid linear diameter.
        let round = edge.round?;
        if !close(edge.length, std::f64::consts::PI * round.diameter) || dot(round.axis, cross(axes.x, axes.y)).abs() > AXIS_TOL {
            return None;
        }
        let along = cross(round.axis, cross(axes.x, axes.y));
        Some([-0.5, 0.5].map(|sign| Pick::corner(std::array::from_fn(|i| round.center[i] + sign * round.diameter * along[i]))))
    }

    fn cylinder(&self, face: &NamedRef) -> Option<usize> {
        self.owns(&face.body, &face.path).then_some(())?;
        self.model.cylinders.iter().position(|cylinder| cylinder.names.contains(&face.name))
    }

    fn radial(&self, edge: &NamedRef) -> Option<usize> {
        let round = self.edge(edge)?.round?;
        // Check both geometry and ownership. Coaxial cylinders can have the same diameter in
        // different places along their axis.
        self.model.cylinders.iter().position(|cylinder| {
            close(cylinder.round.diameter, round.diameter)
                && on_axis(round.center, cylinder.round)
                && (dot(round.axis, cylinder.round.axis).abs() - 1.0).abs() <= AXIS_TOL
                && cylinder.names.iter().any(|face| borders_face(&edge.name, face))
        })
    }

    fn constraints(&self, dimension: &input::Dimension, axes: &Axes) -> Vec<Constraint> {
        let mut constraints = Vec::new();
        if dimension.text.as_deref().is_some_and(|text| {
            let text = text.trim();
            text.starts_with('(') && text.ends_with(')')
        }) {
            return constraints;
        }
        let mut add = |picks: Option<[Pick; 2]>, direction, true_length, value: Option<f64>, member| {
            let Some([a, b]) = picks else { return };
            let delta = sub(b.point, a.point);
            let Some((axis, along)) = axes.axis(direction, delta, true_length) else { return };
            if value.is_some_and(|n: f64| close(n.abs(), dot(delta, along).abs())) {
                constraints.push(Constraint::Distance(Distance { axis, a: a.node(along), b: b.node(along), member }));
            }
        };
        let pair = |a, b| self.point(a).zip(self.point(b)).map(|(a, b)| [a, b]);
        match &dimension.record.kind {
            Kind::Linear { a, b, direction, reading } => {
                add(pair(a, b), *direction, matches!(reading, Reading::True), dimension.value, None);
            }
            Kind::Length { edge, direction, reading } => {
                add(self.length(edge, axes), *direction, matches!(reading, Reading::True), dimension.value, None);
            }
            Kind::Faces { a, b, direction } => {
                if let (Some(a), Some(b)) = (self.plane(a), self.plane(b))
                    && let Some(axis) = principal_axis(a.normal)
                    && principal_axis(b.normal) == Some(axis)
                {
                    let mut p = a.point;
                    p[axis] = b.point[axis];
                    add(Some([Pick::corner(a.point), Pick::corner(p)]), *direction, false, dimension.value, None);
                }
            }
            Kind::Chain { points, direction } => {
                let endpoints = points.first().zip(points.last()).and_then(|(a, b)| pair(a, b));
                let Some(direction) = axes.group_direction(*direction, endpoints) else { return constraints };
                for (index, (points, value)) in points.windows(2).zip(&dimension.members).enumerate() {
                    if let [a, b] = points {
                        add(pair(a, b), direction, false, Some(value.value), Some(index + 1));
                    }
                }
            }
            Kind::Baseline { origin, targets, direction } | Kind::Ordinate { origin, targets, direction } => {
                let endpoints = targets.last().and_then(|target| pair(origin, target));
                let Some(direction) = axes.group_direction(*direction, endpoints) else { return constraints };
                for (index, (target, value)) in targets.iter().zip(&dimension.members).enumerate() {
                    add(pair(origin, target), direction, false, Some(value.value), Some(index + 1));
                }
            }
            Kind::Radial { edge, diameter: true } => constraints.extend(self.radial(edge).map(Constraint::Diameter)),
            Kind::Cylinder { face } => constraints.extend(self.cylinder(face).map(Constraint::Diameter)),
            _ => {}
        }
        constraints
    }
}

fn cross(a: Point, b: Point) -> Point {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn borders_face(edge: &str, face: &str) -> bool {
    let bare = edge.rsplit_once('~').filter(|(_, n)| n.bytes().all(|c| c.is_ascii_digit())).map_or(edge, |(name, _)| name);
    bare.strip_prefix(face).is_some_and(|rest| rest.starts_with('|')) || bare.strip_suffix(face).is_some_and(|rest| rest.ends_with('|'))
}

/// One graph per dimension direction, for each body. The sorted representatives keep roundoff
/// from splitting a shared plane into two levels without merging a chain of nearby planes.
struct LevelGraph {
    levels: Vec<f64>,
    parents: Vec<usize>,
    ranks: Vec<u8>,
    direct: BTreeSet<(usize, usize)>,
}

impl LevelGraph {
    fn new(mut coordinates: Vec<f64>, holes: usize) -> Self {
        coordinates.sort_by(f64::total_cmp);
        let mut levels = Vec::new();
        for v in coordinates {
            if levels.last().is_none_or(|last| !close(*last, v)) {
                levels.push(v);
            }
        }
        let n = levels.len() + holes;
        Self { levels, parents: (0..n).collect(), ranks: vec![0; n], direct: BTreeSet::new() }
    }

    fn index(&self, node: Node) -> usize {
        match node {
            Node::Hole(hole) => self.levels.len() + hole,
            // Every level queried was included in the inputs to new().
            Node::Level(value) => self.levels.partition_point(|&level| level <= value).saturating_sub(1),
        }
    }

    fn root(&mut self, mut i: usize) -> usize {
        while self.parents[i] != i {
            self.parents[i] = self.parents[self.parents[i]];
            i = self.parents[i];
        }
        i
    }

    fn connected(&mut self, a: Node, b: Node) -> bool {
        self.root(self.index(a)) == self.root(self.index(b))
    }

    fn add(&mut self, a: Node, b: Node) -> Option<Redundancy> {
        let (a, b) = (self.index(a), self.index(b));
        if a == b {
            return None;
        }
        if !self.direct.insert((a.min(b), a.max(b))) {
            return Some(Redundancy::Duplicate);
        }
        let (mut a, mut b) = (self.root(a), self.root(b));
        if a == b {
            return Some(Redundancy::Implied);
        }
        if self.ranks[a] < self.ranks[b] {
            std::mem::swap(&mut a, &mut b);
        }
        self.parents[b] = a;
        if self.ranks[a] == self.ranks[b] {
            self.ranks[a] += 1;
        }
        None
    }
}

enum Redundancy {
    Duplicate,
    Implied,
}

pub(super) fn evaluate(bundle: &SheetBundle, input: &Input, standard: Standard) -> Vec<Finding> {
    let mut out = Vec::new();
    for (object, reason) in &input.unchecked {
        unchecked(&mut out, standard, object, reason.clone());
    }
    for view in &bundle.views {
        if !input.views.contains(&view.view) && !input.unchecked.contains_key(&view.view) {
            unchecked(&mut out, standard, &view.view, "The bundle has no model inspection for this view.".into());
        }
    }
    let mut dimensions = Vec::new();
    for scene in bundle.dimensions.iter().filter(|d| d.usable() && input.views.contains(&d.view)) {
        let Some(dimension) = input.dimensions.get(&scene.dimension) else {
            unchecked(&mut out, standard, &scene.dimension, "The bundle has no inspection record for this drawn dimension.".into());
            continue;
        };
        let Some(axes) = bundle.view_info.get(&scene.view).and_then(|v| v.direction.as_ref()).and_then(Axes::from_view) else {
            unchecked(&mut out, standard, &scene.view, "The bundle has no model axes for this view.".into());
            continue;
        };
        dimensions.push((&scene.dimension, dimension, axes));
    }

    for (name, model) in &input.bodies {
        let part = Part { name, model };
        let constraints: Vec<_> = dimensions
            .iter()
            .flat_map(|(id, dimension, axes)| part.constraints(dimension, axes).into_iter().map(move |constraint| (id.as_str(), constraint)))
            .collect();
        check_part(&part, &constraints, standard, &mut out);
    }
    out
}

fn check_part(part: &Part<'_>, constraints: &[(&str, Constraint)], standard: Standard, out: &mut Vec<Finding>) {
    let model = part.model;
    let mut planes: [Vec<f64>; 3] = std::array::from_fn(|_| Vec::new());
    for plane in model.planes.values() {
        if let Some(axis) = principal_axis(plane.normal) {
            planes[axis].push(plane.point[axis]);
        }
    }
    let mut levels = BTreeMap::new();
    for (axis, planes) in planes.iter().enumerate() {
        let mut coordinates = planes.clone();
        coordinates.extend([model.bbox.min[axis], model.bbox.max[axis]]);
        levels.insert(Axis::World(axis), coordinates);
    }
    for (_, constraint) in constraints {
        if let Constraint::Distance(distance) = constraint {
            let coordinates = levels.entry(distance.axis).or_default();
            for node in [distance.a, distance.b] {
                if let Node::Level(value) = node {
                    coordinates.push(value);
                }
            }
        }
    }
    let mut graphs: BTreeMap<_, _> = levels.into_iter().map(|(axis, coordinates)| (axis, LevelGraph::new(coordinates, model.holes.len()))).collect();

    let mut diameters = BTreeSet::new();
    for (id, constraint) in constraints {
        match constraint {
            Constraint::Diameter(index) if !diameters.insert(*index) => finding(
                out,
                standard,
                ("duplicate_diameter", "35"),
                id,
                format!("This diameter already defines the same cylinder on {}.", part.name),
                "Keep one defining diameter for the cylinder.",
            ),
            Constraint::Distance(distance) => {
                let Some(redundant) = graphs.get_mut(&distance.axis).and_then(|graph| graph.add(distance.a, distance.b)) else { continue };
                let member = distance.member.map_or_else(|| "This dimension".to_string(), |n| format!("Member {n}"));
                let axis = distance.axis.label();
                let (rule, message) = match redundant {
                    Redundancy::Duplicate => (("duplicate_distance", "35"), format!("{member} repeats a distance along {axis} on {}.", part.name)),
                    Redundancy::Implied => {
                        (("implied_distance", "36,45"), format!("{member} is already defined by other {axis} dimensions on {}.", part.name))
                    }
                };
                finding(out, standard, rule, id, message, "Keep one dimension path between these levels.");
            }
            Constraint::Diameter(_) => {}
        }
    }

    for axis in 0..3 {
        let Some(graph) = graphs.get_mut(&Axis::World(axis)) else { continue };
        let (lo, hi) = (model.bbox.min[axis], model.bbox.max[axis]);
        let (min, max) = (Node::Level(lo), Node::Level(hi));
        let covered_by_diameter = diameters.iter().any(|&index| {
            let round = model.cylinders[index].round;
            let r = 0.5 * round.diameter;
            round.axis[axis].abs() <= AXIS_TOL && close(round.center[axis] - r, lo) && close(round.center[axis] + r, hi)
        });
        if !close(lo, hi) && !graph.connected(min, max) && !covered_by_diameter {
            finding(
                out,
                standard,
                ("missing_overall", "38"),
                part.name,
                format!("The overall {} along {} ({:.6} mm) is undefined.", EXTENTS[axis], AXES[axis], hi - lo),
                "Dimension between the two outer levels, or connect them through other dimensions.",
            );
        }
        let mut checked = BTreeSet::new();
        for &level in &planes[axis] {
            let node = Node::Level(level);
            if !close(level, lo) && !close(level, hi) && checked.insert(graph.index(node)) && !anchored(graph, node, min, max) {
                finding(
                    out,
                    standard,
                    ("unconnected_step", "38"),
                    part.name,
                    format!("The {} step at {:.6} mm is unconnected to an outer level.", AXES[axis], level),
                    "Locate the step from an outer level or a dimensioned step.",
                );
            }
        }
    }

    let projected_datums: BTreeMap<_, _> = graphs
        .iter_mut()
        .filter_map(|(axis, graph)| {
            if matches!(axis, Axis::Projected(_)) {
                let roots: BTreeSet<_> = (0..graph.levels.len()).map(|i| graph.root(i)).collect();
                Some((*axis, roots))
            } else {
                None
            }
        })
        .collect();
    for (index, hole) in model.holes.iter().enumerate() {
        let mut located = Vec::new();
        let mut missing = Vec::new();
        for (axis, graph) in &mut graphs {
            let vector = axis.vector();
            if dot(vector, hole.round.axis).abs() > AXIS_TOL {
                continue;
            }
            let node = Node::Hole(index);
            let defined = match *axis {
                Axis::World(axis) => {
                    let min = Node::Level(model.bbox.min[axis]);
                    let max = Node::Level(model.bbox.max[axis]);
                    let defined = anchored(graph, node, min, max);
                    if !defined {
                        missing.push(AXES[axis]);
                    }
                    defined
                }
                Axis::Projected(_) => {
                    let root = graph.root(graph.index(node));
                    projected_datums.get(axis).is_some_and(|datums| datums.contains(&root))
                }
            };
            if defined {
                located.push(vector);
            }
        }
        let first = located.first();
        if first.is_some_and(|&first| located.iter().any(|&a| distance(cross(a, first), [0.0; 3]) > AXIS_TOL)) {
            continue;
        }
        let [x, y, z] = hole.round.center;
        let label = format!("Hole at ({x:.6}, {y:.6}, {z:.6}) mm on {}", part.name);
        let message = if principal_axis(hole.round.axis).is_some() && located.len() + missing.len() == 2 {
            format!("{label} has no dimensioned location along {}.", missing.join(" and "))
        } else if first.is_some() {
            format!("{label} needs a second independent location dimension across the bore.")
        } else {
            format!("{label} needs two independent location dimensions across the bore.")
        };
        finding(
            out,
            standard,
            ("missing_hole_location", "38"),
            part.name,
            message,
            "Locate the hole centre from a dimensioned feature in both directions across the bore.",
        );
    }

    for (index, cylinder) in model.cylinders.iter().enumerate() {
        if !diameters.contains(&index) {
            let name = cylinder.names.first().map_or("unnamed face", String::as_str);
            finding(
                out,
                standard,
                ("missing_diameter", "38"),
                part.name,
                format!("Cylinder {name} ({:.6} mm diameter) has no diameter dimension.", cylinder.round.diameter),
                "Dimension the cylinder in a side view or give one of its rims a diameter dimension.",
            );
        }
    }
}

fn anchored(graph: &mut LevelGraph, node: Node, min: Node, max: Node) -> bool {
    graph.connected(node, min) || graph.connected(node, max)
}

fn unchecked(out: &mut Vec<Finding>, standard: Standard, object: &str, message: String) {
    finding(out, standard, ("unchecked", "38"), object, message, "Review the unchecked geometry or dimension manually.");
}

fn finding(out: &mut Vec<Finding>, standard: Standard, (rule, checklist): (&str, &str), object: &str, message: String, fix_hint: &str) {
    let clause = if standard.is_asme() { "ASME Y14.5-2018 §1.4" } else { "ISO 129-1:2018" };
    out.push(Finding {
        rule_id: format!("sufficiency.{rule}"),
        checklist: checklist.into(),
        clause: clause.into(),
        object: Some(object.into()),
        message,
        fix_hint: fix_hint.into(),
    });
}

#[cfg(test)]
mod tests;
