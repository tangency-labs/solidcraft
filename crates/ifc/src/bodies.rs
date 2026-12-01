//! An element's shapes as the bodies a CAD shows: triangles, with the
//! element's openings taken out of them, a body for each look.
//!
//! Nothing here knows a CAD. Whoever builds the bodies (an adapter that
//! drives a CAD from outside, or an importer inside one) asks here what
//! the bodies are.

use std::collections::{HashMap, HashSet};

use crate::{Extrusion, IfcModel, Look, Mesh};

use crate::import::{ImportedElement, ImportedGeometry};
use crate::watch::{Unwatched, Watch, check};

/// Solids as one mesh: joined where they touch, closed where they are ([`crate::mend`]).
pub fn mesh_of(solids: &[ImportedGeometry], name: &str, issues: &mut Vec<String>) -> Mesh {
    mesh_of_parts(solids, name, issues, false)
}

fn mesh_of_parts(solids: &[ImportedGeometry], name: &str, issues: &mut Vec<String>, cut_parts: bool) -> Mesh {
    let parts: Vec<Mesh> = solids
        .iter()
        .filter_map(|solid| match solid {
            ImportedGeometry::Extrusion(extrusion) => {
                extrusion.to_mesh().inspect_err(|why| issues.push(format!("{name}: extrusion not meshed: {why}"))).ok()
            }
            ImportedGeometry::Mesh(mesh) => Some(mesh.clone()),
            ImportedGeometry::CutPieces(parts) if cut_parts || !solid.owns_voids() => Some(mesh_of_parts(parts, name, issues, true)),
            ImportedGeometry::WithVoids(mesh) if cut_parts => Some(mesh.clone()),
            ImportedGeometry::CutPieces(_) | ImportedGeometry::WithVoids(_) | ImportedGeometry::Surface(_) => None,
        })
        .collect();
    let mut joined = if cut_parts { crate::mend::join_cut_parts(&parts) } else { crate::mend::join(&parts) };
    for solid in solids {
        match solid {
            ImportedGeometry::Surface(mesh) => joined.append(mesh),
            ImportedGeometry::WithVoids(mesh) if !cut_parts => joined.append(mesh),
            ImportedGeometry::CutPieces(parts) if !cut_parts && solid.owns_voids() => joined.append(&mesh_of_parts(parts, name, issues, true)),
            _ => {}
        }
    }
    joined
}

/// Solids as one mesh, the openings taken out of them. A plain opening in
/// a plain solid leaves clean pieces ([`crate::pierce`]); any other is
/// taken away from the solid's mesh ([`crate::csg`]). What is too heavy
/// for that stays whole, and is said.
pub fn mesh_with_openings(solids: &[ImportedGeometry], openings: &[Extrusion], name: &str, issues: &mut Vec<String>) -> Mesh {
    mesh_with_cutters(solids, openings, &[], name, issues)
}

/// [`mesh_with_openings`] with openings that are meshes besides: each is taken away, from the
/// pieces the others leave, where it reaches them.
pub fn mesh_with_cutters(solids: &[ImportedGeometry], openings: &[Extrusion], cutters: &[Mesh], name: &str, issues: &mut Vec<String>) -> Mesh {
    mesh_with_cutters_watched(solids, openings, cutters, name, issues, &Unwatched)
}

fn mesh_with_cutters_watched(
    solids: &[ImportedGeometry],
    openings: &[Extrusion],
    cutters: &[Mesh],
    name: &str,
    issues: &mut Vec<String>,
    watch: &dyn Watch,
) -> Mesh {
    if openings.is_empty() && cutters.is_empty() {
        return mesh_of(solids, name, issues);
    }
    let mut left = parts_with_openings(solids, openings, name, issues, watch);
    if !cutters.is_empty() {
        left = cut_by(left, cutters, name, issues);
    }
    mesh_of(&left, name, issues)
}

fn parts_with_openings(
    solids: &[ImportedGeometry],
    openings: &[Extrusion],
    name: &str,
    issues: &mut Vec<String>,
    watch: &dyn Watch,
) -> Vec<ImportedGeometry> {
    let mut left = Vec::new();
    for solid in solids {
        if watch.cancelled() {
            break;
        }
        if let ImportedGeometry::Surface(_) = solid {
            issues.push(format!("{name}: openings cannot be subtracted from an explicitly open surface; surface retained"));
            left.push(solid.clone());
            continue;
        }
        let mut mesh = match solid {
            ImportedGeometry::Extrusion(extrusion) => match crate::pierce::try_pierce_watched(extrusion, openings, watch) {
                Ok(pieces) => {
                    left.extend(ImportedGeometry::from_cut_parts(pieces.into_iter().map(ImportedGeometry::Extrusion).collect()));
                    continue;
                }
                Err(why) => {
                    if why.contains("limit") {
                        issues.push(format!("{name}: {why}; falling back to bounded mesh subtraction"));
                    }
                    match extrusion.to_mesh() {
                        Ok(mesh) => mesh,
                        Err(why) => {
                            issues.push(format!("{name}: extrusion not meshed: {why}"));
                            continue;
                        }
                    }
                }
            },
            ImportedGeometry::CutPieces(parts) => {
                left.extend(ImportedGeometry::from_cut_parts(parts_with_openings(parts, openings, name, issues, watch)));
                continue;
            }
            ImportedGeometry::Mesh(mesh) | ImportedGeometry::WithVoids(mesh) | ImportedGeometry::Surface(mesh) => mesh.clone(),
        };
        for opening in openings {
            if watch.cancelled() {
                break;
            }
            match opening.to_mesh().and_then(|tool| crate::csg::subtract(&mesh, &tool)) {
                Ok(rest) => mesh = rest,
                Err(why) => issues.push(format!("{name}: opening not cut: {why}")),
            }
        }
        left.push(if solid.owns_voids() { ImportedGeometry::WithVoids(mesh) } else { ImportedGeometry::Mesh(mesh) });
    }
    left
}

/// The parts with each cutter taken away from those it reaches.
fn cut_by(parts: Vec<ImportedGeometry>, cutters: &[Mesh], name: &str, issues: &mut Vec<String>) -> Vec<ImportedGeometry> {
    parts
        .into_iter()
        .filter_map(|part| {
            let mesh = match &part {
                ImportedGeometry::Extrusion(extrusion) => match extrusion.to_mesh() {
                    Ok(mesh) => mesh,
                    Err(why) => {
                        issues.push(format!("{name}: extrusion not meshed: {why}"));
                        return None;
                    }
                },
                ImportedGeometry::Mesh(mesh) | ImportedGeometry::WithVoids(mesh) => mesh.clone(),
                ImportedGeometry::CutPieces(parts) => return ImportedGeometry::from_cut_parts(cut_by(parts.clone(), cutters, name, issues)),
                ImportedGeometry::Surface(_) => return Some(part),
            };
            let Some(bounds) = mesh.bounds() else { return Some(part) };
            let near: Vec<&Mesh> = cutters.iter().filter(|cutter| cutter.bounds().is_some_and(|other| overlap(bounds, other))).collect();
            if near.is_empty() {
                return Some(part);
            }
            let mut mesh = mesh;
            for cutter in near {
                match crate::csg::subtract(&mesh, cutter) {
                    Ok(rest) => mesh = rest,
                    Err(why) => issues.push(format!("{name}: opening not cut: {why}")),
                }
            }
            Some(if part.owns_voids() { ImportedGeometry::WithVoids(mesh) } else { ImportedGeometry::Mesh(mesh) })
        })
        .collect()
}

/// An element's shapes by how they look, in the file's order: what looks
/// the same is one body, and an element of several looks (a window's
/// frame and its glass) is a body for each. A CAD gives a look to a body,
/// not to a part of one.
pub fn by_look(shapes: &ImportedElement) -> Vec<(Option<Look>, Vec<ImportedGeometry>)> {
    let mut parts: Vec<(Option<Look>, Vec<ImportedGeometry>)> = Vec::new();
    for (at, solid) in shapes.geometry.iter().enumerate() {
        let look = shapes.looks.get(at).cloned().flatten();
        let same = |known: &Option<Look>| match (known, &look) {
            (Some(known), Some(look)) => known.same_as(look),
            (None, None) => true,
            _ => false,
        };
        if solid.owns_voids() {
            parts.push((look, vec![solid.clone()]));
            continue;
        }
        match parts.iter_mut().find(|(known, solids)| !solids.first().is_some_and(ImportedGeometry::owns_voids) && same(known)) {
            Some((_, solids)) => solids.push(solid.clone()),
            None => parts.push((look, vec![solid.clone()])),
        }
    }
    parts
}

/// A place in the tree a CAD keeps bodies in (a component, a group): a
/// building, a storey, or an element that holds others.
#[derive(Debug, Clone, PartialEq)]
pub struct Slot {
    pub name: String,
    /// The slot it lies in, which stands before it in the list; `None`
    /// for one that lies in the import itself.
    pub parent: Option<usize>,
}

/// What a body is made of.
#[derive(Debug, Clone)]
pub enum Shape {
    Mesh(Mesh),
    /// One straight extrusion and the openings that reach it: what a CAD
    /// can build as an exact solid. [`Shape::mesh`] is the same in
    /// triangles, for a CAD that cannot (or whose kernel refuses it).
    Solid {
        extrusion: Extrusion,
        openings: Vec<Extrusion>,
    },
}

impl Shape {
    /// The shape as triangles, its openings taken out.
    pub fn mesh(&self, name: &str, issues: &mut Vec<String>) -> Mesh {
        match self {
            Shape::Mesh(mesh) => mesh.clone(),
            Shape::Solid { extrusion, openings } => mesh_with_openings(&[ImportedGeometry::Extrusion(extrusion.clone())], openings, name, issues),
        }
    }
}

/// A body to make in a CAD.
#[derive(Debug, Clone)]
pub struct Body {
    /// Its name, which no other body of the file has.
    pub name: String,
    /// The element it shows, by its place in the model.
    pub element: usize,
    /// Where it lies; `None` for the import itself.
    pub slot: Option<usize>,
    /// How it looks: its own look, or else its material's.
    pub look: Option<Look>,
    pub shape: Shape,
}

/// An IFC file as a CAD is to build it.
#[derive(Debug, Clone)]
pub struct Built {
    /// The model, each element knowing its bodies by their names.
    pub model: IfcModel,
    pub slots: Vec<Slot>,
    pub bodies: Vec<Body>,
    /// What was left out or done another way than the file says.
    pub issues: Vec<String>,
}

/// Most slots made; a file that would need more keeps only its storeys.
const MAX_SLOTS: usize = 5_000;
/// Deepest nesting of parts followed.
const MAX_DEPTH: usize = 16;

/// Read an IFC file into the bodies a CAD is to make and the tree they
/// lie in. An element is one body, or one for each of its looks; storeys
/// are slots, and so is an element that has parts or several bodies.
/// What is a single straight extrusion (a wall, a slab, a beam) is given
/// as such, with its openings, for a CAD that builds exact solids
/// ([`Shape::mesh`] is the same in triangles); everything else is
/// triangles with the openings cut.
pub fn build(text: &str) -> Result<Built, String> {
    build_watched(text, &Unwatched)
}

/// [`build`], told to its `watch` as it goes and stopped when the watch asks
/// ([`crate::CANCELLED`] is the error then).
pub fn build_watched(text: &str, watch: &dyn Watch) -> Result<Built, String> {
    let read = crate::import::import_ifc_watched(text, watch)?;
    let mut model = read.model;
    let mut issues = read.issues;

    // What each element is shown as.
    let total = model.elements.len();
    let mut shown = Vec::with_capacity(total);
    for (at, (element, shapes)) in model.elements.iter().zip(&read.elements).enumerate() {
        check(watch, "shapes", at, total)?;
        let mut own = Vec::new();
        if shapes.incomplete && !shapes.geometry.is_empty() {
            issues.push(format!("{}: its geometry could not be read completely; imported without geometry", element.name));
        } else {
            for (look, parts) in by_look(shapes) {
                let shape = match &parts[..] {
                    [ImportedGeometry::Extrusion(extrusion)] if extrusion.is_straight().is_some() && !reached_by(extrusion, &shapes.cutters) => {
                        Shape::Solid { extrusion: extrusion.clone(), openings: reaching(extrusion, &shapes.openings) }
                    }
                    _ => Shape::Mesh(mesh_with_cutters_watched(&parts, &shapes.openings, &shapes.cutters, &element.name, &mut issues, watch)),
                };
                if !matches!(&shape, Shape::Mesh(mesh) if mesh.is_empty()) {
                    own.push((look, shape, parts.iter().any(ImportedGeometry::owns_voids)));
                }
            }
            if own.is_empty() && !shapes.geometry.is_empty() {
                issues.push(format!("{}: its openings left nothing of it", element.name));
            }
        }
        shown.push(own);
        crate::watch::stopped(watch)?;
    }

    // The element each one is a part of, by its place in the model.
    let place_of: HashMap<String, usize> = model.elements.iter().enumerate().map(|(at, e)| (e.global_id.as_str().to_string(), at)).collect();
    let whole: Vec<Option<usize>> = model
        .elements
        .iter()
        .enumerate()
        .map(|(at, e)| e.parent.as_ref().and_then(|id| place_of.get(id.as_str()).copied()).filter(|whole| *whole != at))
        .collect();
    // Elements that are slots: those with parts that have bodies, or
    // with several bodies of their own.
    let mut holds = vec![false; model.elements.len()];
    for at in 0..shown.len() {
        if shown[at].is_empty() {
            continue;
        }
        let mut up = whole[at];
        for _ in 0..MAX_DEPTH {
            let Some(of) = up else { break };
            holds[of] = true;
            up = whole[of];
        }
    }
    let nested: Vec<bool> = (0..shown.len()).map(|at| shown[at].len() > 1 || holds[at]).collect();
    let depth = |at: usize| {
        let (mut depth, mut up) = (0, whole[at]);
        while let Some(of) = up.filter(|_| depth < MAX_DEPTH) {
            depth += 1;
            up = whole[of];
        }
        depth
    };
    let many = nested.iter().filter(|n| **n).count() + model.storeys.len() + model.buildings.len() > MAX_SLOTS;
    if many {
        issues.push(format!("more than {MAX_SLOTS} components: only the storeys are components, elements' parts lie in their storey"));
    }

    // Buildings (when there are several), their storeys, then the
    // elements that hold others, each after what it lies in.
    let mut slots: Vec<Slot> = Vec::new();
    let used: HashSet<&str> = model.elements.iter().zip(&shown).filter(|(_, own)| !own.is_empty()).filter_map(|(e, _)| e.storey.as_deref()).collect();
    let mut building_slot: Vec<Option<usize>> = vec![None; model.buildings.len()];
    if model.buildings.len() > 1 {
        for (at, building) in model.buildings.iter().enumerate() {
            if model.storeys.iter().any(|s| s.building == at && used.contains(s.name.as_str())) {
                building_slot[at] = Some(slots.len());
                slots.push(Slot { name: building.name.clone(), parent: None });
            }
        }
    }
    let mut storey_slot: HashMap<String, usize> = HashMap::new();
    for storey in model.storeys.iter().filter(|s| used.contains(s.name.as_str())) {
        storey_slot.insert(storey.name.clone(), slots.len());
        slots.push(Slot { name: storey.name.clone(), parent: building_slot.get(storey.building).copied().flatten() });
    }
    let mut element_slot: HashMap<usize, usize> = HashMap::new();
    let lies_in = |at: usize, element_slot: &HashMap<usize, usize>| -> Option<usize> {
        whole[at]
            .and_then(|of| element_slot.get(&of).copied())
            .or_else(|| model.elements[at].storey.as_deref().and_then(|name| storey_slot.get(name).copied()))
    };
    if !many {
        let mut order: Vec<usize> = (0..shown.len()).filter(|at| nested[*at]).collect();
        order.sort_by_key(|at| (depth(*at), *at));
        for at in order {
            let parent = lies_in(at, &element_slot);
            element_slot.insert(at, slots.len());
            slots.push(Slot { name: model.elements[at].name.clone(), parent });
        }
    }

    // The bodies, in the model's order, each under a name of its own. Many elements can share a
    // name ("Wall"), so each name remembers the next number to try rather than counting from 2.
    let mut taken: HashSet<String> = HashSet::new();
    let mut next: HashMap<String, usize> = HashMap::new();
    let mut free = |base: &str| {
        if taken.insert(base.to_string()) {
            return base.to_string();
        }
        let mut n = next.get(base).copied().unwrap_or(2);
        let mut name = format!("{base} ({n})");
        while !taken.insert(name.clone()) {
            n += 1;
            name = format!("{base} ({n})");
        }
        next.insert(base.to_string(), n + 1);
        name
    };
    let mut bodies = Vec::new();
    let mut named = Vec::new();
    for (at, own) in shown.into_iter().enumerate() {
        if own.is_empty() {
            continue;
        }
        let slot = element_slot.get(&at).copied().or_else(|| lies_in(at, &element_slot));
        let follows = model.material_look(&model.elements[at]).cloned();
        let base = model.elements[at].name.clone();
        let (mut names, mut looks, mut cavity_bodies) = (Vec::new(), Vec::new(), Vec::new());
        for (k, (look, shape, owns_voids)) in own.into_iter().enumerate() {
            // The first under the element's name, the others telling
            // which part of it they are.
            let name = match (k, look.as_ref().map(|look| look.name.as_str()).filter(|name| !name.is_empty())) {
                (0, _) => free(&base),
                (_, Some(called)) => free(&format!("{base} ({called})")),
                (_, None) => free(&format!("{base} ({})", k + 1)),
            };
            names.push(name.clone());
            looks.push(look.clone());
            if owns_voids {
                cavity_bodies.push(name.clone());
            }
            bodies.push(Body { name, element: at, slot, look: look.or_else(|| follows.clone()), shape });
        }
        named.push((at, names, looks, cavity_bodies));
    }
    // An element without a body is bound to none: the name it was read
    // under may be the name of another element's body.
    let with_bodies: HashSet<usize> = named.iter().map(|(at, ..)| *at).collect();
    for (at, element) in model.elements.iter_mut().enumerate() {
        if !with_bodies.contains(&at) {
            element.source.clear();
            element.bodies.clear();
        }
    }
    for (at, names, looks, cavity_bodies) in named {
        let element = &mut model.elements[at];
        element.cavity_bodies = cavity_bodies;
        element.source = names[0].clone();
        // One body under the element's own name needs no list, and looks
        // that are all the material's need none either.
        element.bodies = if names.len() == 1 { Vec::new() } else { names };
        element.looks = if looks.iter().all(Option::is_none) { Vec::new() } else { looks };
    }
    crate::watch::stopped(watch)?;
    Ok(Built { model, slots, bodies, issues })
}

/// Whether two boxes, each by its low and its high corner, overlap.
fn overlap((low, high): ([f64; 3], [f64; 3]), (other_low, other_high): ([f64; 3], [f64; 3])) -> bool {
    solidcraft_kernel::services::faceted_exchange::geometry::boxes_overlap((low, high), (other_low, other_high), 1e-6)
}

/// The openings whose boxes meet the extrusion's: a part is given every
/// opening of its whole, and most of them are nowhere near it.
fn reaching(extrusion: &Extrusion, openings: &[Extrusion]) -> Vec<Extrusion> {
    let Some(bounds) = extrusion.as_profile().bounds() else { return Vec::new() };
    openings.iter().filter(|opening| opening.as_profile().bounds().is_some_and(|other| overlap(bounds, other))).cloned().collect()
}

/// Whether any of the meshes meets the extrusion's box.
fn reached_by(extrusion: &Extrusion, cutters: &[Mesh]) -> bool {
    let Some(bounds) = extrusion.as_profile().bounds() else { return false };
    cutters.iter().any(|cutter| cutter.bounds().is_some_and(|other| overlap(bounds, other)))
}
