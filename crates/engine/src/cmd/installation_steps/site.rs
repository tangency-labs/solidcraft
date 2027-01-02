//! What an installation happens among: the placed parts with their masses, what the design joins,
//! and where they touch. Contacts are read off the exact flat faces that lie on each other
//! ([`solidcraft_kernel::planar_faces_on`]); a touch that is not flat is noticed, not measured.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use cad_geom::facing::opposed;
use cad_geom::standing::{Effort, Patch};
use cad_geom::vec_geom::span_along;
use solidcraft_doc::joints::{JointKind, MAX_JOINTS};
use solidcraft_doc::{ModelBody, ModelState};
use solidcraft_geom::Aabb3;
use solidcraft_geom::mesh_distance::box_gap;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::{Plane, Vec3};
use solidcraft_kernel::{self as kernel, Body, BoolOp};

use super::{CMD, MAX_BODIES, cancelled};
use crate::cmd::envelopes::Envelopes;
use crate::cmd::mass_properties;
use crate::cmd::sweep_clearance::gap;
use crate::params::bad;
use crate::schema::installation_steps::PartAt;
use crate::schema::mass_properties::AssemblyMassResult;
use crate::{Result, Session};

/// Most faces of two bodies looked at one by one for a touch that is not flat.
const MAX_TOUCH_FACES: usize = 400;

/// The parts of the design that hold bodies of their own: one per occurrence path.
pub(super) struct Atom {
    pub path: Vec<u64>,
    /// Its name in the reply.
    pub label: String,
    pub bodies: Vec<usize>,
    /// Its mass (kg) and centre of mass (world mm): none when it is not known, or not all of it.
    pub mass: Option<(f64, [f64; 3])>,
    pub grounded: bool,
    /// The rigid group the design holds it in ([`crate::cmd::mass_properties`]).
    group: usize,
}

pub(super) struct SiteBody {
    /// Its index among the world's bodies.
    at: usize,
    pub atom: usize,
    pub bounds: Aabb3,
    /// Why it can't be measured exactly, if it can't.
    pub inexact: Option<&'static str>,
}

/// What is known of the contact of two bodies. `Err`: it could not be read, with why.
type Flat = std::result::Result<Arc<Vec<Patch>>, String>;

pub(super) struct Site {
    world: Arc<ModelState>,
    pub atoms: Vec<Atom>,
    pub bodies: Vec<SiteBody>,
    /// Pairs of parts the design holds rigidly together.
    pub rigid: Vec<(usize, usize)>,
    /// Pairs of parts under a joint that moves, with its name.
    pub moving: Vec<(usize, usize, String)>,
    pub tolerance: f64,
    pub warnings: Vec<String>,
    /// What all the steps together may take to weigh up their contacts.
    pub effort: Effort<'static>,
    flat: HashMap<(usize, usize), Flat>,
    other: HashMap<(usize, usize), std::result::Result<bool, String>>,
}

/// The masses of the parts where [`Session::world_state`] shows them: a preview's poses, moves not
/// captured yet and a drag's frame included, as the bodies checked have them.
fn shown_masses(s: &Session) -> Result<AssemblyMassResult> {
    let mut shown = s.placed_document();
    if !s.drag_moves().is_empty() {
        let doc = shown.to_mut();
        let placed = doc.occurrences.iter_mut().map(|o| (o.id, &mut o.transform));
        for (id, at) in placed.chain(doc.assembly.poses.iter_mut().map(|p| (p.inner, &mut p.transform))) {
            if let Some(dragged) = s.drag_moves().get(&id) {
                *at = *dragged;
            }
        }
    }
    mass_properties::assembly(&shown.active_assembly(), &s.model.state(), true)
}

impl Site {
    pub fn of(s: &Session, tolerance: f64) -> Result<Site> {
        let world = s.world_state()?;
        if !s.doc.placements_complete() {
            return Err(bad(CMD, "the design places more parts, or deeper ones, than can be listed: check a smaller assembly"));
        }
        let envelopes = Envelopes::of(s, &world);
        let mut paths: HashMap<String, Vec<u64>> = s.doc.body_frames(&s.model.state()).into_iter().map(|(name, _, path, _)| (name, path)).collect();
        let masses = shown_masses(s)?;
        let mut warnings: Vec<String> = masses.warnings.iter().filter(|w| w.contains("could not be measured")).cloned().collect();
        if s.model.results.iter().any(|r| r.error.is_some()) {
            warnings.push("a feature of the design has an error: the shapes checked may miss what it would make".into());
        }
        let mut atoms: Vec<Atom> = Vec::new();
        let mut of_path: HashMap<Vec<u64>, usize> = HashMap::new();
        // In a grounded subassembly, what is rigid in it is grounded too.
        let grounded: Vec<_> = masses.occurrences.iter().filter(|o| o.fixed).collect();
        for (row, o) in masses.occurrences.iter().enumerate() {
            of_path.insert(o.path.clone(), row);
            atoms.push(Atom {
                path: o.path.clone(),
                label: o.name.clone(),
                bodies: Vec::new(),
                // Bodies left out of the mass (`body.mass`) are not listed: they add none.
                mass: o.mass.as_ref().map(|m| (m.mass_kg, m.center_of_mass_mm)).or_else(|| o.bodies.is_empty().then_some((0.0, [0.0; 3]))),
                grounded: grounded.iter().any(|up| up.group == o.group && o.path.starts_with(&up.path) && (!up.path.is_empty() || o.path.is_empty())),
                group: o.group,
            });
        }
        let mut bodies: Vec<SiteBody> = Vec::new();
        for (at, b) in world.bodies.iter().enumerate() {
            if !envelopes.by_default(&b.name, false) {
                continue;
            }
            let Some(atom) = paths.remove(&b.name).and_then(|path| of_path.get(&path).copied()) else { continue };
            // A closed body that could not be measured: what the others weigh is not the part's mass.
            let listed = masses.occurrences.get(atom).and_then(|o| o.bodies.iter().find(|x| x.name == b.name));
            let unweighed = b.is_closed() && listed.is_some_and(|x| x.mass_kg.is_none());
            let bounds = b.body.exact_bounds();
            let inexact = if b.body.is_mesh() {
                Some("a mesh body has no exact faces")
            } else if !b.is_closed() {
                Some("an open body holds no volume")
            } else {
                bounds.is_err().then_some("its exact size could not be read")
            };
            if let Some(a) = atoms.get_mut(atom) {
                a.bodies.push(bodies.len());
                a.mass = a.mass.filter(|_| !unweighed);
            }
            bodies.push(SiteBody { at, atom, bounds: bounds.unwrap_or_else(|_| b.outline_bounds()), inexact });
        }
        if bodies.len() > MAX_BODIES {
            return Err(bad(CMD, format!("at most {MAX_BODIES} bodies")));
        }
        // Only parts with bodies matter, and the design itself, which joints can hold a part to
        // without a body of its own.
        let mut new_at: Vec<Option<usize>> = Vec::with_capacity(atoms.len());
        let mut kept: Vec<Atom> = Vec::new();
        for a in atoms {
            let keep = !a.bodies.is_empty() || a.path.is_empty();
            new_at.push(keep.then_some(kept.len()));
            if keep {
                kept.push(a);
            }
        }
        for b in &mut bodies {
            b.atom = new_at.get(b.atom).copied().flatten().unwrap_or(0);
        }
        name_apart(&mut kept);
        let mut site = Site {
            world,
            atoms: kept,
            bodies,
            rigid: Vec::new(),
            moving: Vec::new(),
            tolerance,
            warnings,
            effort: Effort::new(&cancelled),
            flat: HashMap::new(),
            other: HashMap::new(),
        };
        site.read_joints(s);
        Ok(site)
    }

    /// What the design's joints and rigid groups hold together.
    fn read_joints(&mut self, s: &Session) {
        // Occurrence 0 is the design itself.
        let is_under = |a: &Atom, id: u64| if id == 0 { a.path.is_empty() } else { a.path.contains(&id) };
        let under = |id: u64| -> Vec<usize> { (0..self.atoms.len()).filter(|i| self.atoms.get(*i).is_some_and(|a| is_under(a, id))).collect() };
        let group = |i: usize| self.atoms.get(i).map(|a| a.group);
        let (mut rigid, mut moving) = (Vec::new(), Vec::new());
        for j in s.doc.joints_with_rigid_groups().iter().filter(|j| !j.suppressed).take(MAX_JOINTS) {
            let (a, b) = (under(j.a.occurrence), under(j.b.occurrence));
            for (x, y) in a.iter().flat_map(|x| b.iter().map(move |y| (*x, *y))).filter(|(x, y)| x != y) {
                if j.kind != JointKind::Rigid {
                    moving.push((x, y, j.name.clone()));
                } else if group(x) == group(y) {
                    rigid.push((x, y));
                }
            }
        }
        // What the design holds together by more than a joint of its own (parts of one
        // subassembly, copies): tied to the group's first part.
        let all: Vec<bool> = vec![true; self.atoms.len()];
        let mut first: HashMap<usize, usize> = HashMap::new();
        for piece in pieces(&all, &rigid) {
            let (Some(at), Some(g)) = (piece.first().copied(), piece.first().and_then(|i| group(*i))) else { continue };
            match first.get(&g) {
                Some(to) => rigid.push((*to, at)),
                None => {
                    first.insert(g, at);
                }
            }
        }
        moving.retain(|(x, y, _)| group(*x) != group(*y));
        (self.rigid, self.moving) = (rigid, moving);
    }

    pub fn body(&self, i: usize) -> Option<&ModelBody> {
        self.world.bodies.get(self.bodies.get(i)?.at)
    }

    pub fn label(&self, atom: usize) -> String {
        self.atoms.get(atom).map(|a| a.label.clone()).unwrap_or_default()
    }

    /// The parts `part` means: the occurrence and everything inside it.
    pub fn resolve(&self, s: &Session, part: &PartAt, what: &str) -> Result<Vec<usize>> {
        // The parts whose path `test` finds the occurrence in, and where it is placed.
        let within = |test: &dyn Fn(&[u64]) -> Option<Vec<u64>>| -> (Vec<usize>, BTreeSet<Vec<u64>>) {
            self.atoms.iter().enumerate().filter_map(|(i, a)| Some((i, test(&a.path)?))).unzip()
        };
        let named = |id: u64| {
            within(&move |path: &[u64]| {
                let end = path.iter().position(|p| *p == id)?;
                Some(path.get(..=end)?.to_vec())
            })
        };
        let (found, placements) = match part {
            PartAt::Path(at) if at.is_empty() => return Err(bad(CMD, format!("{what}: an occurrence path can't be empty"))),
            PartAt::Path(at) => within(&|path: &[u64]| path.starts_with(at).then(|| at.clone())),
            PartAt::Id(id) => named(crate::cmd::joints::occurrence_id(s, Some(&(*id).into()), CMD)?),
            PartAt::Name(name) => named(crate::cmd::joints::occurrence_id(s, Some(&name.as_str().into()), CMD)?),
        };
        match placements.len() {
            0 => Err(bad(CMD, format!("{what}: no part of the assembly with a body is there"))),
            1 => Ok(found),
            _ => Err(bad(CMD, format!("{what}: it is placed more than once: give the ids of its occurrences from the outermost in"))),
        }
    }

    /// The pairs of bodies of two parts whose boxes come within the tolerance.
    pub fn near(&self, a: usize, b: usize) -> Vec<(usize, usize)> {
        let of = |atom: usize| self.atoms.get(atom).map(|a| a.bodies.as_slice()).unwrap_or_default();
        let bounds = |i: &usize| self.bodies.get(*i).map(|b| b.bounds);
        let meet = |x: &usize, y: &usize| bounds(x).zip(bounds(y)).is_some_and(|(x, y)| box_gap(&x, &y) <= self.tolerance);
        of(a).iter().flat_map(|x| of(b).iter().map(move |y| (*x, *y))).filter(|(x, y)| meet(x, y)).collect()
    }

    /// Why one of two bodies can't be measured exactly, if one can't.
    pub fn inexact(&self, a: usize, b: usize) -> Option<&'static str> {
        [a, b].iter().find_map(|i| self.bodies.get(*i)?.inexact)
    }

    /// The flat contacts of bodies `a` and `b`, pushing `a`.
    pub fn flat(&mut self, a: usize, b: usize) -> Flat {
        if let Some(known) = self.flat.get(&(a, b)) {
            return known.clone();
        }
        let read = match (self.inexact(a, b), self.body(a), self.body(b)) {
            (Some(why), _, _) => Err(why.to_string()),
            (None, Some(x), Some(y)) => flat_patches(&x.body, &y.body, self.tolerance).map(Arc::new).map_err(|e| e.to_string()),
            _ => Ok(Arc::default()),
        };
        self.flat.insert((a, b), read.clone());
        read
    }

    /// Whether bodies `a` and `b` touch anywhere but on their flat contacts.
    pub fn touches_otherwise(&mut self, a: usize, b: usize) -> std::result::Result<bool, String> {
        let key = (a.min(b), a.max(b));
        if let Some(known) = self.other.get(&key) {
            return known.clone();
        }
        let flat = self.flat(key.0, key.1)?;
        let told = match (self.body(key.0), self.body(key.1)) {
            (Some(x), Some(y)) => touch_beside(&x.body, &y.body, &flat, self.tolerance),
            _ => Ok(false),
        };
        self.other.insert(key, told.clone());
        told
    }
}

/// `atoms`' names made to differ: the ones two share get their path.
fn name_apart(atoms: &mut [Atom]) {
    let mut count: HashMap<String, usize> = HashMap::new();
    for a in atoms.iter() {
        *count.entry(a.label.clone()).or_default() += 1;
    }
    for a in atoms.iter_mut() {
        if a.path.is_empty() {
            a.label = GROUND.into();
        } else if a.label == GROUND || count.get(&a.label).is_some_and(|n| *n > 1) {
            let path: Vec<String> = a.path.iter().map(u64::to_string).collect();
            a.label = format!("{} [{}]", a.label, path.join("/"));
        }
    }
}

/// The reply's name for what is always there: the design's own bodies, and the ground under the
/// contacts given by hand.
pub(super) const GROUND: &str = "the ground";

/// The parts `here`, split into those `ties` hold together, each piece in rising order.
pub(super) fn pieces(here: &[bool], ties: &[(usize, usize)]) -> Vec<Vec<usize>> {
    let there = |i: usize| here.get(i) == Some(&true);
    let mut of: Vec<usize> = (0..here.len()).collect();
    let find = |of: &[usize], mut i: usize| {
        while let Some(up) = of.get(i).copied()
            && up != i
        {
            i = up;
        }
        i
    };
    for (a, b) in ties.iter().filter(|(a, b)| there(*a) && there(*b)) {
        let (a, b) = (find(&of, *a), find(&of, *b));
        if let Some(root) = of.get_mut(a.max(b)) {
            *root = a.min(b);
        }
    }
    let mut out: Vec<(usize, Vec<usize>)> = Vec::new();
    for i in (0..here.len()).filter(|i| there(*i)) {
        let root = find(&of, i);
        match out.iter_mut().find(|(r, _)| *r == root) {
            Some((_, piece)) => piece.push(i),
            None => out.push((root, vec![i])),
        }
    }
    out.into_iter().map(|(_, piece)| piece).collect()
}

/// The areas flat faces of `a` and `b` share, pushing `a`.
fn flat_patches(a: &Body, b: &Body, tolerance: f64) -> kernel::Result<Vec<Patch>> {
    let bounds = b.exact_bounds()?;
    let sag = round(a, b, tolerance);
    let (mut out, mut seen) = (Vec::new(), Vec::<Plane>::new());
    for i in 0..a.face_count() {
        let Some(plane) = a.planar_face(i) else { continue };
        let [low, high] = span_along(bounds.min, bounds.max, plane.origin, plane.normal());
        if low > tolerance || high < -tolerance || seen.iter().any(|p| kernel::planar::same_plane(p, &plane)) {
            continue;
        }
        seen.push(plane);
        let theirs = kernel::planar_faces_on(b, &plane, tolerance)?;
        if theirs.is_empty() {
            continue;
        }
        for mine in kernel::planar_faces_on(a, &plane, tolerance)? {
            for other in theirs.iter().filter(|o| opposed(o.outward, mine.outward)) {
                let shared = kernel::planar_regions_boolean(&mine.regions, &other.regions, BoolOp::Intersect, tolerance)?;
                out.extend(Patch::of_regions(&plane, &shared, other.outward.into(), sag, tolerance * tolerance));
            }
        }
    }
    Ok(out)
}

/// How far inside a round contact its corners may stay, mm: a small share of the smaller body.
fn round(a: &Body, b: &Body, tolerance: f64) -> f64 {
    tolerance.max(a.size().min(b.size()) * 2e-4)
}

/// Whether a face of `a` comes within `tolerance` of `b` anywhere but on the `flat` contacts.
fn touch_beside(a: &Body, b: &Body, flat: &[Patch], tolerance: f64) -> std::result::Result<bool, String> {
    if flat.is_empty() {
        return Ok(gap(a, b)? <= tolerance);
    }
    if a.face_count() + b.face_count() > MAX_TOUCH_FACES {
        return Err("they have too many faces to tell whether they touch beside their flat contact".into());
    }
    let sag = round(a, b, tolerance);
    for (x, y) in [(a, b), (b, a)] {
        let to: Vec<usize> = (0..y.face_count()).collect();
        for f in 0..x.face_count() {
            let near = kernel::faces_closest(x, &[f], y, &to).map_err(|e| e.to_string())?;
            let beside = |at: Vec3| !flat.iter().any(|p| p.holds(at.into(), 2.0 * tolerance, sag));
            if near.is_some_and(|n| n.distance <= tolerance && beside(n.from)) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}
