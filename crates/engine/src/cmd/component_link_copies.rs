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

use solidcraft_doc::{Document, Feature, FeatureKind, Mat, ModelBody, ModelState, WorldNames, apply_point, mat_inverse, mat_mul};
use solidcraft_geom::Aabb3;
use solidcraft_kernel::Body;
use solidcraft_sketch::{Link, LinkPlacement, LinkSource};

use crate::cmd::sketch::face::anchor;
use crate::cmd::sketch_project::rename_placed;

/// How far (mm) a point of a solid may lie from the same solid where it is looked for.
const ON_SOLID: f64 = 1e-6;

/// The most edges of a solid whose middles are compared.
const COMPARED_EDGES: usize = 64;

/// The solids of a link that something reads, as they were before the link changed.
pub(super) struct Copies(Vec<Read>);

/// One solid of a link in one place inside the linked component.
#[derive(Clone)]
struct Solid {
    body: ModelBody,
    /// The way down to it from the linked component, and the frame of its shape from there.
    below: Vec<u64>,
    frame: Mat,
    /// A box that holds it there, when it has an exact one.
    around: Option<Aabb3>,
}

/// A solid that something reads.
struct Read {
    solid: Solid,
    /// How many copies of it come before it in the very same place. Both forms of a link list them in
    /// the linked design's order, and nothing else tells them apart.
    before: usize,
    /// For each placement of the linked component, the way down to that and what the world called
    /// the solid there.
    called: Vec<(Vec<u64>, String)>,
}

/// Where a solid is once the link has changed.
#[derive(Clone)]
pub(super) struct Now {
    /// What the world calls it.
    name: String,
    body: String,
    path: Vec<u64>,
    /// From the frame its shape was in to the one it is in now.
    pub moved: Mat,
}

/// Where the solids of a link that something reads are now.
pub(super) struct Switched {
    /// The linked component.
    top: u64,
    /// By the name the world gave them.
    names: HashMap<String, Now>,
    /// By their body and the way down to it.
    placed: HashMap<(String, Vec<u64>), Now>,
    /// The names of those that are not where they were, which no body has now.
    gone: HashSet<String>,
}

/// The solids feature `feature` makes, in each place inside the linked component `top`.
fn solids(d: &Document, made: &ModelState, top: u64, feature: u64) -> Vec<Solid> {
    let mut by_component: HashMap<u64, Vec<&ModelBody>> = HashMap::new();
    for b in made.bodies.iter().filter(|b| b.feature == feature && !b.body.is_mesh()) {
        by_component.entry(d.model_body_component(b)).or_default().push(b);
    }
    let mut out = Vec::new();
    for (component, below, placement) in d.placements_within(top) {
        for b in by_component.get(&component).into_iter().flatten().copied() {
            let frame = d.placed_body_frame(b, &placement);
            let around = b.body.exact_bounds().ok().map(|bounds| bounds.image_bounds(|p| apply_point(&frame, p)));
            out.push(Solid { body: b.clone(), below: below.clone(), frame, around });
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
        let solids = solids(d, made, top, feature);
        let mut read = Vec::new();
        for (at, solid) in solids.iter().enumerate() {
            let (body, component) = (solid.body.definition_name(), d.model_body_component(&solid.body));
            let called: Vec<(Vec<u64>, String)> =
                tops.iter().map(|above| (above.clone(), names.name(body, component, &joined(above, &solid.below)))).collect();
            let by_path = |above: &[u64]| by_place.contains(&(body, joined(above, &solid.below).as_slice()));
            if called.iter().any(|(above, name)| by_name.contains(name.as_str()) || by_path(above)) {
                let before = solids.iter().take(at).filter(|other| solid.same(other).is_some()).count();
                read.push(Read { solid: solid.clone(), before, called });
            }
        }
        Self(read)
    }

    /// Where they are in `d`, whose components are changed by now, and in `made`, the bodies the
    /// link's Import makes now.
    pub(super) fn now(&self, d: &Document, made: &ModelState, top: u64, feature: u64) -> Switched {
        let mut switched = Switched { top, names: HashMap::new(), placed: HashMap::new(), gone: HashSet::new() };
        if self.0.is_empty() {
            return switched;
        }
        let names = WorldNames::new(d, made);
        let solids = solids(d, made, top, feature);
        for was in &self.0 {
            let found = solids.iter().filter_map(|now| Some((now, was.solid.same(now)?))).nth(was.before);
            let Some((now, moved)) = found else {
                let no_body = |name: &&String| !made.bodies.iter().any(|b| b.definition_name() == name.as_str());
                switched.gone.extend(was.called.iter().map(|(_, name)| name).filter(no_body).cloned());
                continue;
            };
            let (body, component) = (now.body.definition_name(), d.model_body_component(&now.body));
            for (above, called) in &was.called {
                let path = joined(above, &now.below);
                let now = Now { name: names.name(body, component, &path), body: body.to_string(), path, moved };
                let place = (was.solid.body.definition_name().to_string(), joined(above, &was.solid.below));
                switched.placed.insert(place, now.clone());
                switched.names.insert(called.clone(), now);
            }
        }
        switched
    }
}

impl Solid {
    /// What leads from the frame of this solid's shape to that of `other`'s when the two are one solid
    /// in one place: they have as many faces and edges, and the edges of each lie on the other.
    fn same(&self, other: &Self) -> Option<Mat> {
        let (a, b) = (&self.body.body, &other.body.body);
        // Most copies of a part are told apart by their boxes, without asking for a face.
        if let (Some(here), Some(there)) = (&self.around, &other.around)
            && !here.may_penetrate(there, -ON_SOLID)
        {
            return None;
        }
        if a.face_count() != b.face_count() || a.edge_count() != b.edge_count() {
            return None;
        }
        let moved = mat_mul(&mat_inverse(&other.frame)?, &self.frame);
        (edges_lie_on(a, b, &moved) && edges_lie_on(b, a, &mat_inverse(&moved)?)).then_some(moved)
    }
}

/// Whether the middle of each edge of `a` is on `b`, `moved` leading from the one's frame to the
/// other's. `false` when `a` has no edge to tell by.
fn edges_lie_on(a: &Body, b: &Body, moved: &Mat) -> bool {
    let mut middles = (0..a.edge_count().min(COMPARED_EDGES)).filter_map(|edge| solidcraft_kernel::edge_middle(a, edge).ok().flatten()).peekable();
    middles.peek().is_some() && middles.all(|middle| b.face_at(apply_point(moved, middle), ON_SOLID).is_some())
}

impl Switched {
    /// Gives what `d` reads from the link the name or the placement it has now. In the sketches
    /// `attached` to the link's faces a name can mean the placement the sketch is on, so their names
    /// are left to [`super::faces`]. Returns what is no longer there to read: the feature and the name.
    pub(super) fn apply(&self, d: &mut Document, attached: &HashSet<u64>) -> Vec<(String, String)> {
        let first = d.first_path(self.top);
        let renames = |f: &Feature| -> HashMap<String, String> {
            if attached.contains(&f.id) {
                return HashMap::new();
            }
            // A sketch on a face sees the model from the placement of its component it was made in.
            let on = match &f.kind {
                FeatureKind::Sketch { plane, .. } => anchor(plane).map(|on| on.author_path.as_slice()),
                _ => None,
            };
            let read = |name: &str| Some((name.to_string(), self.read(name, f.component, on.unwrap_or(&first))?.1));
            read_by_name(f).into_iter().filter_map(read).filter(|(was, now)| was != now).collect()
        };
        let by_place = |f: &Feature| placed_links(f).any(|(source, at)| self.placement_of(source, at).is_some());
        // A reference to change copies the features, so only where there is something to change.
        let reading: Vec<(u64, HashMap<String, String>)> =
            d.features.iter().map(|f| (f, renames(f))).filter(|(f, renames)| !renames.is_empty() || by_place(f)).map(|(f, r)| (f.id, r)).collect();
        for (id, renames) in reading {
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
            rename_placed(f, &renames);
        }
        if self.gone.is_empty() {
            return Vec::new();
        }
        let gone = |f: &Feature| -> Vec<(String, String)> {
            read_by_name(f).into_iter().filter(|name| self.gone.contains(*name)).map(|name| (f.name.clone(), name.to_string())).collect()
        };
        d.features.iter().filter(|f| !attached.contains(&f.id)).flat_map(gone).collect()
    }

    /// The solid that a feature of component `author`, seen from the placement `at` of it, calls `name`,
    /// and what it is to call it now. To a feature of the linked component itself, the names of its own
    /// bodies mean those of the placement it is seen from, not of the first one.
    pub(super) fn read(&self, name: &str, author: u64, at: &[u64]) -> Option<(&Now, String)> {
        let inside = author == self.top;
        let own = inside.then(|| self.placed.get(&(name.to_string(), at.to_vec()))).flatten();
        let now = own.or_else(|| self.names.get(name))?;
        Some((now, if inside && now.path == at { now.body.clone() } else { now.name.clone() }))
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
