//! What each feature of a design is built on (its parents) and what is built on it (its
//! children), read from the design's records without evaluating it.
//!
//! A feature's own references come from its walks (`crate::walk`), so every feature kind is
//! covered by the roles its fields declare: the sketches, features and bodies it refers to, and
//! every plane and construction reference it holds. On top of those come what the walks do not
//! hold: the faces and edges it picks by persistent name, a sketch's projected geometry, the
//! bodies it changes (`participants`), and which feature last made or changed a body named by
//! name, read in timeline order. Order rules that are not references (a join with no
//! participants comes after each feature that made a body of its component; a lip comes after
//! the shell of its body) are kept as [`RelationKind::Order`].
//!
//! The Parents and Children window (`timeline.relations`) and the 2D Timeline's movable corridor
//! both read this.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use serde::Serialize;

use crate::construct::GeoRef;
use crate::feature_geometry::Geo;
use crate::feature_refs::Ref;
use crate::walk::Walk;
use crate::{Document, Feature, FeatureKind, Operation, PlaneRef, feature_operation, persistent_name};

/// How deep a plane or construction reference is followed into the references it is built on,
/// as the walks cap it.
const MAX_DEPTH: usize = 64;

/// Why a feature is a parent of another.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RelationKind {
    /// The child is built from the sketch: a profile, a path, points, or a reference made on it.
    Sketch,
    /// The child picks a face the parent made.
    Face,
    /// The child picks an edge the parent made (or one of the faces it runs between).
    Edge,
    /// The child is built on the construction plane, axis or point.
    Construction,
    /// The child names the parent itself: a patterned or mirrored feature, a frame member.
    Feature,
    /// The child works on a body the parent made or last changed.
    Body,
    /// The child is a sketch that projects or links geometry of the parent.
    Projection,
    /// No reference: the child must stay after the parent (a join with no bodies given after
    /// what made the bodies it may join, a lip after the shell of its body).
    Order,
}

/// The parents and children of every feature of a design (see the module documentation).
#[derive(Clone, Debug, Default)]
pub struct Relations {
    /// Feature id to its parents, each with why.
    parents: HashMap<u64, BTreeMap<u64, BTreeSet<RelationKind>>>,
    /// Feature id to its children, each with why: `parents` turned round.
    children: HashMap<u64, BTreeMap<u64, BTreeSet<RelationKind>>>,
    /// Feature id to the origin planes, axes and point it uses (`XY`, `X`, `O`).
    origins: HashMap<u64, BTreeSet<String>>,
}

/// The bodies the timeline has made so far, while it is read in order.
#[derive(Default)]
struct Bodies {
    /// Body name to the feature that made or last changed it.
    producer: HashMap<String, u64>,
    /// Feature id to the body it made.
    made_by: HashMap<u64, String>,
    /// Component id to the features that made a body there.
    makers_in: HashMap<u64, BTreeSet<u64>>,
    /// Body name to the shell that last hollowed it.
    shell_of_body: HashMap<String, u64>,
    /// Component id to the last shell made there.
    shell_in: HashMap<u64, u64>,
}

/// One feature's parents while they are found.
struct Found<'d> {
    names: &'d HashMap<&'d str, u64>,
    kinds: &'d HashMap<u64, &'d FeatureKind>,
    parents: BTreeMap<u64, BTreeSet<RelationKind>>,
    origins: BTreeSet<String>,
}

impl Found<'_> {
    fn add(&mut self, id: u64, kind: RelationKind) {
        self.parents.entry(id).or_default().insert(kind);
    }

    /// A feature referred to by id or name: its kind says why.
    fn feature(&mut self, id: u64) {
        let kind = match self.kinds.get(&id) {
            Some(FeatureKind::Sketch { .. }) => RelationKind::Sketch,
            Some(k) if k.is_construction() => RelationKind::Construction,
            _ => RelationKind::Feature,
        };
        self.add(id, kind);
    }

    fn named(&mut self, name: &str) {
        if let Some(&id) = self.names.get(name) {
            self.feature(id);
        }
    }

    fn face(&mut self, name: &str, kind: RelationKind) {
        if let Some(id) = persistent_name::made_by(name) {
            self.add(id, kind);
        }
    }

    /// The features that made the faces an edge name joins (`F13:side:c1|F14:top` is 13 and 14).
    fn edge(&mut self, name: &str, kind: RelationKind) {
        for id in name.split('|').filter_map(persistent_name::made_by) {
            self.add(id, kind);
        }
    }

    fn origin(&mut self, name: &str) {
        if !name.is_empty() {
            self.origins.insert(name.to_string());
        }
    }

    fn plane(&mut self, plane: &PlaneRef, depth: usize) {
        if depth >= MAX_DEPTH {
            return;
        }
        let d = depth + 1;
        match plane {
            PlaneRef::Origin { name } => self.origin(name),
            PlaneRef::Construction { feature, .. } => self.feature(feature.0),
            // A certified face's anchor names the feature that made it, and may come without a
            // persistent name; older references have only the name.
            PlaneRef::Face { anchor: Some(anchor), name, .. } => match self.kinds.contains_key(&anchor.target.origin_feature) {
                true => self.add(anchor.target.origin_feature, RelationKind::Face),
                false => self.face(name.as_deref().unwrap_or(&anchor.target.name), RelationKind::Face),
            },
            PlaneRef::Face { name: Some(name), .. } => self.face(name, RelationKind::Face),
            PlaneRef::Offset { base, .. } | PlaneRef::Flipped { base, .. } => self.plane(base, d),
            PlaneRef::Attached { base, attachment } => {
                self.plane(base, d);
                for g in attachment.refs() {
                    self.geo(g, d);
                }
            }
            PlaneRef::ThroughPoint { base, point } => {
                self.plane(base, d);
                self.geo(point, d);
            }
            PlaneRef::AtAngle { base, line, pivot, .. } => {
                self.plane(base, d);
                for g in [line, pivot].into_iter().flatten() {
                    self.geo(g, d);
                }
            }
            PlaneRef::Midplane { a, b, .. }
            | PlaneRef::TwoEdges { a, b }
            | PlaneRef::AxisPoint { axis: a, point: b }
            | PlaneRef::Perpendicular { plane: a, line: b }
            | PlaneRef::SquareToLine { line: a, point: b, .. } => {
                self.geo(a, d);
                self.geo(b, d);
            }
            PlaneRef::BestFit { points } => {
                for g in points {
                    self.geo(g, d);
                }
            }
            PlaneRef::ThreePoints { a, b, c } => {
                for g in [a, b, c] {
                    self.geo(g, d);
                }
            }
            PlaneRef::Tangent { face, reference, point, .. } => {
                self.geo(face, d);
                for g in [reference, point].into_iter().flatten() {
                    self.geo(g, d);
                }
            }
            PlaneRef::AlongPath { path, .. } => self.geo(path, d),
            PlaneRef::Sketch { sketch } => self.add(sketch.0, RelationKind::Sketch),
            PlaneRef::Face { name: None, anchor: None, .. } | PlaneRef::Custom { .. } | PlaneRef::Datum { .. } | PlaneRef::Placed { .. } => {}
        }
    }

    fn geo(&mut self, geo: &GeoRef, depth: usize) {
        if depth >= MAX_DEPTH {
            return;
        }
        match geo {
            GeoRef::Origin => self.origin("O"),
            GeoRef::World { axis } => self.origin(axis),
            GeoRef::SketchPoint { sketch, .. } | GeoRef::SketchCurve { sketch, .. } | GeoRef::SketchPlane { sketch } => {
                self.add(*sketch, RelationKind::Sketch)
            }
            GeoRef::Axis { feature } | GeoRef::ConstructPoint { feature } => self.feature(feature.0),
            GeoRef::Face { name: Some(name), .. } => self.face(name, RelationKind::Face),
            GeoRef::Edge { name: Some(name), .. } | GeoRef::PlacedEdge { name, .. } => self.edge(name, RelationKind::Edge),
            GeoRef::Vertex { edges: Some(edges), .. } => {
                for name in edges {
                    self.edge(name, RelationKind::Edge);
                }
            }
            GeoRef::Plane { plane } => self.plane(plane, depth + 1),
            GeoRef::Snap { of, .. } => self.geo(of, depth + 1),
            GeoRef::Point { .. }
            | GeoRef::CloudPoint { .. }
            | GeoRef::Datum { .. }
            | GeoRef::Vertex { edges: None, .. }
            | GeoRef::Edge { name: None, .. }
            | GeoRef::Face { name: None, .. } => {}
        }
    }

    fn link_source(&mut self, src: &solidcraft_sketch::LinkSource, bodies: &Bodies, depth: usize) {
        use solidcraft_sketch::LinkSource;
        if depth >= MAX_DEPTH {
            return;
        }
        let body = |found: &mut Self, name: &str| {
            if let Some(&id) = bodies.producer.get(name) {
                found.add(id, RelationKind::Projection);
            }
        };
        match src {
            LinkSource::SketchCurve { sketch, .. } | LinkSource::SketchPoint { sketch, .. } => self.add(*sketch, RelationKind::Projection),
            LinkSource::OnSurface { sketch, body: b, .. } => {
                self.add(*sketch, RelationKind::Projection);
                body(self, b);
            }
            LinkSource::ConstructionPoint { feature }
            | LinkSource::ConstructionAxis { feature }
            | LinkSource::ConstructionPlane { feature }
            | LinkSource::FeatureBodies { feature } => self.add(*feature, RelationKind::Projection),
            // An origin axis, or a component origin's, by its datum key: never a feature's name.
            LinkSource::Axis { name } => self.origin(name),
            // An origin plane or a component origin's, by its datum key.
            LinkSource::Plane { name } => match self.names.get(name.as_str()) {
                Some(&id) => self.add(id, RelationKind::Projection),
                None => self.origin(name),
            },
            LinkSource::Origin => self.origin("O"),
            LinkSource::Edge { body: b, .. }
            | LinkSource::Face { body: b, .. }
            | LinkSource::Body { body: b }
            | LinkSource::Vertex { body: b, .. }
            | LinkSource::Iso { body: b, .. }
            | LinkSource::Helix { body: b, .. }
            | LinkSource::Spun { body: b, .. } => body(self, b),
            LinkSource::Intersection { a, b } => {
                self.link_source(a, bodies, depth + 1);
                self.link_source(b, bodies, depth + 1);
            }
            LinkSource::FaceOffset { body: b, from, .. } => {
                body(self, b);
                self.link_source(from, bodies, depth + 1);
            }
            _ => {}
        }
    }
}

/// Whether a feature kind makes a new body when its feature names none.
fn creates_body(f: &Feature) -> bool {
    matches!(
        f.kind,
        FeatureKind::Extrude { .. }
            | FeatureKind::Revolve { .. }
            | FeatureKind::Sweep { .. }
            | FeatureKind::Loft { .. }
            | FeatureKind::Box { .. }
            | FeatureKind::Cylinder { .. }
            | FeatureKind::Sphere { .. }
            | FeatureKind::Torus { .. }
            | FeatureKind::Cone { .. }
            | FeatureKind::Wedge { .. }
            | FeatureKind::Pipe { .. }
            | FeatureKind::CableBody { .. }
            | FeatureKind::Coil { .. }
            | FeatureKind::Import { .. }
    )
}

/// The body a shell or lip works on: the one it names, else the body of the first face it picks.
fn target_body(f: &Feature, body: Option<&str>, bodies: &Bodies) -> Option<String> {
    body.map(str::to_string).or_else(|| f.face_names.iter().find_map(|name| bodies.made_by.get(&persistent_name::made_by(name)?).cloned()))
}

impl Relations {
    /// Read every feature's parents from the design, in timeline order.
    pub fn of(doc: &Document) -> Relations {
        let names: HashMap<&str, u64> = doc.features.iter().map(|f| (f.name.as_str(), f.id)).collect();
        let kinds: HashMap<u64, &FeatureKind> = doc.features.iter().map(|f| (f.id, &f.kind)).collect();
        let mut bodies = Bodies::default();
        let mut out = Relations::default();
        for f in &doc.features {
            let mut found = Found { names: &names, kinds: &kinds, parents: BTreeMap::new(), origins: BTreeSet::new() };
            // What the feature's fields refer to, for every kind.
            f.kind.walk_refs(&mut |r| match r {
                Ref::Sketch(id) => found.add(id.0, RelationKind::Sketch),
                Ref::Feature(id) => found.feature(id.0),
                Ref::FeatureName(name) => found.named(name.as_ref()),
                Ref::Body(name) => {
                    if let Some(&id) = bodies.producer.get(name.as_ref()) {
                        found.add(id, RelationKind::Body);
                    }
                }
            });
            // Every plane and construction reference it holds.
            f.kind.walk_geometry(&mut |g| match g {
                Geo::Plane(plane) => found.plane(plane, 0),
                Geo::Construct(geo) => found.geo(geo, 0),
                Geo::Profiles(sketch, _) => found.add(sketch, RelationKind::Sketch),
                _ => {}
            });
            for name in &f.face_names {
                found.face(name, RelationKind::Face);
            }
            for name in &f.edge_names {
                found.edge(name, RelationKind::Edge);
            }
            if let FeatureKind::Sketch { sketch, .. } = &f.kind {
                for link in &sketch.links {
                    if let Some(face) = &link.face_name {
                        found.face(face, RelationKind::Projection);
                    }
                    if let Some(edge) = &link.edge_name {
                        found.edge(edge, RelationKind::Projection);
                    }
                    found.link_source(&link.source, &bodies, 0);
                }
            }
            for participant in &f.participants {
                if let Some(&id) = bodies.producer.get(participant.as_str()) {
                    found.add(id, RelationKind::Body);
                }
            }
            // The features whose bodies it works on, picked as features: their bodies are found
            // again on every rebuild, whatever they are called.
            for id in &f.participant_features {
                found.add(id.0, RelationKind::Body);
            }
            // A join, cut or intersect without participants may change every body of its
            // component, so it comes after each feature that made one.
            if matches!(feature_operation(f), Some(Operation::Join | Operation::Cut | Operation::Intersect))
                && f.participants.is_empty()
                && let Some(makers) = bodies.makers_in.get(&f.component)
            {
                for &id in makers {
                    found.add(id, RelationKind::Order);
                }
            }
            match &f.kind {
                FeatureKind::Lip { body, .. } => {
                    let target = target_body(f, body.as_deref(), &bodies);
                    if let Some(b) = &target
                        && let Some(&id) = bodies.producer.get(b)
                    {
                        found.add(id, RelationKind::Body);
                    }
                    let shell = target.as_ref().and_then(|b| bodies.shell_of_body.get(b)).or_else(|| bodies.shell_in.get(&f.component));
                    if let Some(&id) = shell {
                        found.add(id, RelationKind::Order);
                    }
                }
                FeatureKind::Shell { body, .. } => {
                    if let Some(b) = target_body(f, body.as_deref(), &bodies)
                        && let Some(&id) = bodies.producer.get(&b)
                    {
                        found.add(id, RelationKind::Body);
                    }
                }
                _ => {}
            }

            // What it makes and changes, for the features after it.
            for b in &f.body_names {
                let b = b.trim();
                if !b.is_empty() {
                    bodies.producer.insert(b.to_string(), f.id);
                    bodies.made_by.insert(f.id, b.to_string());
                }
            }
            if f.body_names.is_empty() && creates_body(f) {
                bodies.producer.insert(f.name.clone(), f.id);
                bodies.made_by.insert(f.id, f.name.clone());
            }
            if matches!(feature_operation(f), None | Some(Operation::NewBody)) && (!f.body_names.is_empty() || creates_body(f)) {
                bodies.makers_in.entry(f.component).or_default().insert(f.id);
            }
            for participant in &f.participants {
                let p = participant.trim();
                if !p.is_empty() {
                    bodies.producer.insert(p.to_string(), f.id);
                }
            }
            if let FeatureKind::Shell { body, .. } = &f.kind {
                if let Some(b) = target_body(f, body.as_deref(), &bodies) {
                    bodies.shell_of_body.insert(b, f.id);
                }
                bodies.shell_in.insert(f.component, f.id);
            }

            // A feature is never its own parent, and only features of this design count.
            let mut parents = found.parents;
            parents.remove(&f.id);
            parents.retain(|id, _| kinds.contains_key(id));
            for (&p, why) in &parents {
                out.children.entry(p).or_default().insert(f.id, why.clone());
            }
            if !found.origins.is_empty() {
                out.origins.insert(f.id, found.origins);
            }
            out.parents.insert(f.id, parents);
        }
        out
    }

    /// The feature's direct parents, each with why, by id.
    pub fn parents(&self, id: u64) -> impl Iterator<Item = (u64, &BTreeSet<RelationKind>)> + '_ {
        self.parents.get(&id).into_iter().flatten().map(|(k, v)| (*k, v))
    }

    /// The feature's direct children, each with why, by id.
    pub fn children(&self, id: u64) -> impl Iterator<Item = (u64, &BTreeSet<RelationKind>)> + '_ {
        self.children.get(&id).into_iter().flatten().map(|(k, v)| (*k, v))
    }

    /// The origin planes, axes and point the feature uses (`XY`, `X`, `O`).
    pub fn origin_parents(&self, id: u64) -> impl Iterator<Item = &str> + '_ {
        self.origins.get(&id).into_iter().flatten().map(String::as_str)
    }

    /// Every feature the feature is built on, at any depth (or at most `depth` levels up).
    pub fn ancestors(&self, id: u64, depth: Option<usize>) -> BTreeSet<u64> {
        Self::reach(&self.parents, id, depth)
    }

    /// Every feature built on the feature, at any depth (or at most `depth` levels down).
    pub fn descendants(&self, id: u64, depth: Option<usize>) -> BTreeSet<u64> {
        Self::reach(&self.children, id, depth)
    }

    fn reach(links: &HashMap<u64, BTreeMap<u64, BTreeSet<RelationKind>>>, id: u64, depth: Option<usize>) -> BTreeSet<u64> {
        let mut seen = BTreeSet::new();
        let mut queue = VecDeque::from([(id, 0usize)]);
        while let Some((at, level)) = queue.pop_front() {
            if depth.is_some_and(|d| level >= d) {
                continue;
            }
            for &next in links.get(&at).into_iter().flat_map(BTreeMap::keys) {
                if next != id && seen.insert(next) {
                    queue.push_back((next, level + 1));
                }
            }
        }
        seen
    }
}

#[cfg(test)]
#[path = "relations_tests.rs"]
mod tests;
