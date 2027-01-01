//! What this design reads from a linked design's bodies by name (a projected edge, the face a 3D
//! constraint holds to, a Combine's tool) is read from the same placement of the part when the link
//! starts or stops keeping the design's components (#45635).
//!
//! Kept in one component, each placement of a part is a body of its own, `Block (Plate:2)`. With the
//! components kept it is a placement of the one body `Block`, which the world calls
//! `Block (Unit:1/Plate:2)`. A reference with the old name finds no body, and a projected edge is then
//! looked for on whichever body has an edge of that name (as on one joined into another): the part's
//! first placement. The bodies stand where they were in both forms, so each one that is read is found
//! again by its place, and what reads it is given the name, or the placement, it has now.

use std::collections::{BTreeSet, HashMap, HashSet};

use cad_values::Vec3;
use solidcraft_doc::{Document, Feature, FeatureKind, Mat, ModelBody, ModelState, WorldNames, apply_point, mat_inverse, mat_mul};
use solidcraft_sketch::{Link, LinkPlacement, LinkSource};

use crate::cmd::sketch_project::rename_placed;

/// How far (mm) a point of a solid may lie from the same solid where it is looked for.
const ON_SOLID: f64 = 1e-6;

/// The most edges of a solid whose middles are compared.
const COMPARED_EDGES: usize = 64;

/// The solids of a link that something reads, as they were before the link changed.
pub(super) struct Copies(Vec<Solid>);

/// One solid of the link in one place inside the linked component.
struct Solid {
    body: String,
    /// The way down to it from the linked component, and the frame of its shape from there.
    below: Vec<u64>,
    frame: Mat,
    faces: usize,
    edges: usize,
    /// The middles of its edges, in its shape's frame.
    middles: Vec<Vec3>,
    /// For each placement of the linked component, the way down to that and what the world called
    /// the solid there.
    called: Vec<(Vec<u64>, String)>,
}

/// Where a solid is once the link has changed.
#[derive(Clone)]
pub(super) struct Now {
    /// What the world calls it.
    pub name: String,
    body: String,
    path: Vec<u64>,
    /// From the frame its shape was in to the one it is in now.
    moved: Mat,
}

/// Where the solids of a link that something reads are now.
pub(super) struct Switched {
    /// By the name the world gave them.
    pub names: HashMap<String, Now>,
    /// By their body and the way down to it.
    placed: HashMap<(String, Vec<u64>), Now>,
    /// The names of those that are not where they were, which no body has now.
    gone: HashSet<String>,
}

/// The solids feature `feature` makes, in each place inside the linked component `top`: the way down
/// from there and the frame of the shape.
fn solids<'a>(d: &Document, made: &'a ModelState, top: u64, feature: u64) -> Vec<(&'a ModelBody, Vec<u64>, Mat)> {
    let mut by_component: HashMap<u64, Vec<&ModelBody>> = HashMap::new();
    for b in made.bodies.iter().filter(|b| b.feature == feature && !b.body.is_mesh()) {
        by_component.entry(d.model_body_component(b)).or_default().push(b);
    }
    let mut out = Vec::new();
    for (component, below, placement) in d.placements_within(top) {
        for b in by_component.get(&component).into_iter().flatten().copied() {
            out.push((b, below.clone(), d.placed_body_frame(b, &placement)));
        }
    }
    out
}

fn joined(above: &[u64], below: &[u64]) -> Vec<u64> {
    above.iter().chain(below).copied().collect()
}

/// The bodies `f` reads by the name the world gives them. A sketch's links with a placement of their
/// own are not among them.
pub(super) fn read_by_name(f: &Feature) -> BTreeSet<&str> {
    match &f.kind {
        FeatureKind::Sketch { sketch, .. } => {
            let links = sketch.links.iter().filter(|link| link.placement.is_none()).map(|link| &link.source);
            let planes = sketch.wire_constraints.iter().filter_map(|c| c.kind.model_plane()).map(|plane| &plane.source);
            links.chain(planes).flat_map(|source| source.bodies()).filter(|name| !name.is_empty()).collect()
        }
        FeatureKind::Combine { tools, .. } | FeatureKind::Split { tool_bodies: tools, .. } | FeatureKind::BoundingSolid { bodies: tools, .. } => {
            tools.iter().map(|tool| tool.0.as_str()).collect()
        }
        _ => BTreeSet::new(),
    }
}

/// The links of `f` that have a placement of their own.
fn placed_links(f: &Feature) -> impl Iterator<Item = (&LinkSource, &LinkPlacement)> {
    let links: &[Link] = match &f.kind {
        FeatureKind::Sketch { sketch, .. } => &sketch.links,
        _ => &[],
    };
    links.iter().filter_map(|link| Some((&link.source, link.placement.as_ref()?)))
}

impl Copies {
    pub(super) fn none() -> Self {
        Self(Vec::new())
    }

    /// The solids the Import feature `feature` of linked component `top` makes that `d` reads.
    pub(super) fn of(d: &Document, made: &ModelState, top: u64, feature: u64) -> Self {
        let by_name: HashSet<&str> = d.features.iter().flat_map(read_by_name).collect();
        let by_place: HashSet<(&str, &[u64])> = d
            .features
            .iter()
            .flat_map(placed_links)
            .flat_map(|(source, at)| source.bodies().into_iter().map(move |body| (body, at.source.as_slice())))
            .collect();
        if by_name.is_empty() && by_place.is_empty() {
            return Self::none();
        }
        let names = WorldNames::new(d, made);
        let tops: Vec<Vec<u64>> = d.placements_as_designed().into_iter().filter(|(c, ..)| *c == top).map(|(_, path, _)| path).collect();
        let mut read = Vec::new();
        for (b, below, frame) in solids(d, made, top, feature) {
            let (body, component) = (b.definition_name(), d.model_body_component(b));
            let called: Vec<(Vec<u64>, String)> =
                tops.iter().map(|above| (above.clone(), names.name(body, component, &joined(above, &below)))).collect();
            if !called.iter().any(|(above, name)| by_name.contains(name.as_str()) || by_place.contains(&(body, joined(above, &below).as_slice()))) {
                continue;
            }
            let edges = b.body.edge_count();
            let middles = (0..edges.min(COMPARED_EDGES)).filter_map(|edge| solidcraft_kernel::edge_middle(&b.body, edge).ok().flatten()).collect();
            read.push(Solid { body: body.to_string(), below, frame, faces: b.body.face_count(), edges, middles, called });
        }
        Self(read)
    }

    /// Where they are in `d`, whose components are changed by now, and in `made`, the bodies the
    /// link's Import makes now.
    pub(super) fn now(&self, d: &Document, made: &ModelState, top: u64, feature: u64) -> Switched {
        let mut switched = Switched { names: HashMap::new(), placed: HashMap::new(), gone: HashSet::new() };
        if self.0.is_empty() {
            return switched;
        }
        let names = WorldNames::new(d, made);
        let solids: Vec<_> =
            solids(d, made, top, feature).into_iter().filter_map(|(b, below, frame)| Some((b, below, mat_inverse(&frame)?))).collect();
        for was in &self.0 {
            let same_name = |b: &ModelBody| b.definition_name() == was.body;
            // The body of the same name first: two parts can lie in one place.
            let in_order = solids.iter().filter(|(b, ..)| same_name(b)).chain(solids.iter().filter(|(b, ..)| !same_name(b)));
            let found = in_order.map(|(b, below, inverse)| (*b, below, mat_mul(inverse, &was.frame))).find(|(b, _, moved)| was.is(b, moved));
            let Some((b, below, moved)) = found else {
                let no_body = |name: &&String| !made.bodies.iter().any(|b| b.definition_name() == name.as_str());
                switched.gone.extend(was.called.iter().map(|(_, name)| name).filter(no_body).cloned());
                continue;
            };
            let (body, component) = (b.definition_name(), d.model_body_component(b));
            for (above, called) in &was.called {
                let path = joined(above, below);
                let now = Now { name: names.name(body, component, &path), body: body.to_string(), path, moved };
                switched.placed.insert((was.body.clone(), joined(above, &was.below)), now.clone());
                switched.names.insert(called.clone(), now);
            }
        }
        switched
    }
}

impl Solid {
    /// Whether `b` is this solid, `moved` leading from the frame of its shape to that of `b`'s: it has
    /// as many faces and edges, and the middle of each edge is on it.
    fn is(&self, b: &ModelBody, moved: &Mat) -> bool {
        !self.middles.is_empty()
            && b.body.face_count() == self.faces
            && b.body.edge_count() == self.edges
            && self.middles.iter().all(|middle| b.body.face_at(apply_point(moved, *middle), ON_SOLID).is_some())
    }
}

impl Switched {
    /// Gives what `d` reads from the link the name or the placement it has now. In the sketches
    /// `attached` to the link's faces a name can mean the placement the sketch is on, so their names
    /// are left to [`super::faces`]. Returns what is no longer there to read: the feature and the name.
    pub(super) fn apply(&self, d: &mut Document, attached: &HashSet<u64>) -> Vec<(String, String)> {
        let renames: HashMap<String, String> =
            self.names.iter().filter(|(was, now)| **was != now.name).map(|(was, now)| (was.clone(), now.name.clone())).collect();
        let by_name = |f: &Feature| !attached.contains(&f.id) && read_by_name(f).into_iter().any(|name| renames.contains_key(name));
        let by_place = |f: &Feature| placed_links(f).any(|(source, at)| self.placement_of(source, at).is_some());
        // A reference to change copies the features, so only where there is something to change.
        let reading: Vec<u64> = d.features.iter().filter(|f| by_name(f) || by_place(f)).map(|f| f.id).collect();
        for id in reading {
            let Some(f) = d.feature_mut(id) else { continue };
            if let FeatureKind::Sketch { sketch, .. } = &mut f.kind {
                for link in &mut sketch.links {
                    let Some(at) = &mut link.placement else { continue };
                    let Some(now) = self.placement_of(&link.source, at) else { continue };
                    now.place(&mut link.source, &now.moved);
                    at.source.clone_from(&now.path);
                    at.seen = at.seen.and_then(|seen| Some(mat_mul(&seen, &mat_inverse(&now.moved)?)));
                }
            }
            if !attached.contains(&id) {
                rename_placed(f, &renames);
            }
        }
        if self.gone.is_empty() {
            return Vec::new();
        }
        let gone = |f: &Feature| -> Vec<(String, String)> {
            read_by_name(f).into_iter().filter(|name| self.gone.contains(*name)).map(|name| (f.name.clone(), name.to_string())).collect()
        };
        d.features.iter().filter(|f| !attached.contains(&f.id)).flat_map(gone).collect()
    }

    /// Where the solid is that a link reads as `source` from the placement `at`.
    fn placement_of(&self, source: &LinkSource, at: &LinkPlacement) -> Option<&Now> {
        let body = (*source.bodies().first()?).to_string();
        self.placed.get(&(body, at.source.clone()))
    }
}

impl Now {
    /// Reads `source` from this solid, its point moved by `to_shape` into the frame of the shape.
    /// Returns whether it is a source a link can read from a placement of its own.
    fn place(&self, source: &mut LinkSource, to_shape: &Mat) -> bool {
        match source {
            LinkSource::Edge { body, at } | LinkSource::Face { body, at } | LinkSource::Vertex { body, at } => {
                body.clone_from(&self.body);
                *at = apply_point(to_shape, *at);
                true
            }
            LinkSource::Body { body } => {
                body.clone_from(&self.body);
                true
            }
            _ => false,
        }
    }

    /// `link`, which read this solid by name, with this placement as its own. `seen` leads from the
    /// frame the shape was in to that of the sketch's component, placed through `author`. `None` for a
    /// link that can't have a placement.
    pub(super) fn pinned(&self, link: &Link, seen: &Mat, author: &[u64]) -> Option<Link> {
        let seen = mat_mul(seen, &mat_inverse(&self.moved)?);
        let mut link = link.clone();
        if !self.place(&mut link.source, &mat_inverse(&seen)?) {
            return None;
        }
        link.placement = Some(LinkPlacement { source: self.path.clone(), author: author.to_vec(), seen: Some(seen) });
        Some(link)
    }
}
