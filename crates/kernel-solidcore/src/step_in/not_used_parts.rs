//! Which part of a STEP file the information no import uses belongs to ([`super::not_used`]).
//!
//! The file says it in its references. A hole feature or a tolerance points to its part itself,
//! over any number of records; a requirement or a ply table is tied to it by a record that points
//! to both. So each thing is of the part its own references lead to or, when they lead to none,
//! of the part the records tying it to something ([`is_link`]) lead to. What then still leads to
//! no part, but to a thing or a record that was tied to one, is of the same part: a note on a
//! document is where the document is. What leads to several parts, or to none, is of the file: nothing is guessed from names or from the order of the
//! records, and a list the thing shares with others (an approval, a layer, a category) ties it to
//! none of them.
//!
//! Every record keeps the least of four values, nothing, one part's faces or the whole of it, or
//! several parts, and only ever moves up, all within one step: a later one leaves alone what an
//! earlier one gave a value. So a reference is followed a few times at most, whatever the file
//! holds, cycles included.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use solidcore_step::{tessellated, topology};

use super::not_used::{Counted, assigned_requirement, counted, is_of_a_kind, list};
use super::p21::{self, Entity, Exchange, Param};
use super::{NotUsedByPart, NotUsedOfPart, Reader, pmi};
use crate::{KernelError, Result};

/// What the STEP file `text` holds that an import does not use, by the part it belongs to: the
/// same things [`super::StepImport::not_used`] counts, each once.
///
/// # Errors
/// When the text does not parse.
pub fn step_not_used_by_part(text: &str) -> Result<NotUsedByPart> {
    let _span = solidcraft_profile::span("kernel", "step_not_used_by_part");
    let ex = Arc::new(p21::parse(text).map_err(|e| KernelError::Invalid(format!("the STEP text does not read: {e}")))?);
    let counted = counted(&ex);
    let drawn = pmi::notes_and_drawn(&ex);
    if counted.is_empty() {
        return Ok(NotUsedByPart { parts: Vec::new(), file: list([], drawn) });
    }
    let mut reader = Reader::new(ex.clone(), 1);
    reader.index();
    if crate::watch::cancelled() {
        return Err(crate::watch::cancelled_error("STEP"));
    }
    let shapes = shapes(&reader);
    let owners = owners(&ex, &shapes, &counted);
    // Part → what belongs to it as a whole, and to faces of it.
    let mut parts: BTreeMap<u64, [Vec<&Counted>; 2]> = BTreeMap::new();
    let mut file: Vec<&Counted> = Vec::new();
    for one in &counted {
        match owners.get(&one.id).or_else(|| shapes.get(&one.id)) {
            Some(Of::Part { part, faces }) => {
                let [whole, on_faces] = parts.entry(*part).or_default();
                if *faces { on_faces } else { whole }.push(one);
            }
            _ => file.push(one),
        }
    }
    let mut items: BTreeMap<u64, BTreeSet<u64>> = BTreeMap::new();
    for (id, of) in &shapes {
        if let Of::Part { part, .. } = of
            && parts.contains_key(part)
            && ex.get(*id).is_some_and(is_body)
        {
            // By the items the import reads as a body each: some of a surface model's shells are.
            items.entry(*part).or_default().extend(topology::items(&ex, *id));
        }
    }
    let parts = parts
        .into_iter()
        .map(|(part, [whole, faces])| {
            let items = items.remove(&part).unwrap_or_default().into_iter().collect();
            NotUsedOfPart { name: reader.product_name(part), items, whole: list(whole, 0), faces: list(faces, 0) }
        })
        .collect();
    Ok(NotUsedByPart { parts, file: list(file, drawn) })
}

/// What a record belongs to. A record that belongs to nothing has no value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Of {
    /// A part (its product definition): to faces, edges or corners of it, or to the whole of it.
    Part { part: u64, faces: bool },
    /// Several parts.
    Several,
}

type Owners = HashMap<u64, Of>;

/// Note that `id` belongs to `of` too. Whether that changes what it belongs to.
fn join(owners: &mut Owners, id: u64, of: Of) -> bool {
    let Some(old) = owners.get_mut(&id) else {
        owners.insert(id, of);
        return true;
    };
    let new = match (*old, of) {
        (Of::Part { part, faces }, Of::Part { part: other, faces: also }) if part == other => Of::Part { part, faces: faces || also },
        _ => Of::Several,
    };
    std::mem::replace(old, new) != new
}

/// The records `params` point to.
fn refs<'a>(params: impl IntoIterator<Item = &'a Param>) -> Vec<u64> {
    fn collect(p: &Param, out: &mut Vec<u64>) {
        match p {
            Param::Ref(id) => out.push(*id),
            // The parser limits how deep these go.
            Param::List(items) | Param::Typed(_, items) => items.iter().for_each(|p| collect(p, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    params.into_iter().for_each(|p| collect(p, &mut out));
    out
}

/// The records `e` points to.
fn refs_of(e: &Entity) -> Vec<u64> {
    refs(e.records.iter().flat_map(|r| &r.params))
}

/// Whether `e` is a body, exact or tessellated.
fn is_body(e: &Entity) -> bool {
    topology::is_solid_item(e.name()) || (tessellated::is_item(e) && !tessellated::is_piece(e))
}

/// Whether `e` is part of a body's shape: of its faces, edges and corners (true), or the body
/// itself or a shell of it (false).
fn is_piece(e: &Entity) -> Option<bool> {
    let on_faces = |name: &str| {
        matches!(
            name,
            "ADVANCED_FACE"
                | "EDGE_CURVE"
                | "EDGE_LOOP"
                | "FACE"
                | "FACE_BOUND"
                | "FACE_OUTER_BOUND"
                | "FACE_SURFACE"
                | "ORIENTED_EDGE"
                | "ORIENTED_FACE"
                | "POLY_LOOP"
                | "VERTEX_LOOP"
                | "VERTEX_POINT"
        )
    };
    if tessellated::is_piece(e) || e.records.iter().any(|r| on_faces(&r.name)) {
        return Some(true);
    }
    (is_body(e) || topology::is_body_item(e.name()) || e.has("CONNECTED_FACE_SET")).then_some(false)
}

/// The parts of the file: each one's product definition and what stands for the part alone, its
/// product, its shape representations and the bodies, faces, edges and corners in them.
fn shapes(reader: &Reader) -> Owners {
    let ex = &reader.ex;
    let ref_at = |id: u64, at: usize| ex.get(id)?.params().get(at)?.as_ref_id();
    let used = reader.children.values().flatten().filter_map(|usage| ref_at(*usage, 4));
    let parts: BTreeSet<u64> = reader.pd_reps.keys().chain(reader.children.keys()).copied().chain(used).collect();
    let linked = |rep: u64| reader.rep_links.get(&rep).into_iter().flatten().copied();
    let mut owners = Owners::new();
    let mut queue: Vec<u64> = Vec::new();
    for &part in &parts {
        let of = Of::Part { part, faces: false };
        let version = ref_at(part, 2);
        let product = version.and_then(|version| ref_at(version, 2));
        for id in [Some(part), version, product].into_iter().flatten() {
            join(&mut owners, id, of);
        }
        queue.extend(reader.pd_reps.get(&part).into_iter().flatten().filter(|rep| join(&mut owners, **rep, of)));
    }
    // The representations a part has as its own, with those they are linked to: another part that
    // places one of them does not own it.
    let mut own: BTreeSet<u64> = BTreeSet::new();
    while let Some(rep) = queue.pop() {
        own.insert(rep);
        let Some(&of) = owners.get(&rep) else { continue };
        queue.extend(linked(rep).filter(|to| join(&mut owners, *to, of)));
    }
    queue.extend(&own);
    while let Some(id) = queue.pop() {
        let (Some(e), Some(&of)) = (ex.get(id), owners.get(&id)) else { continue };
        let targets = match (reader.mapped_item(id), reader.reps.get(&id)) {
            (Some(map), _) => vec![map.rep],
            (None, Some((items, _))) => items.iter().copied().chain(linked(id)).collect(),
            (None, None) => refs_of(e),
        };
        for to in targets {
            let Some(piece) = ex.get(to).filter(|_| !own.contains(&to)) else { continue };
            let faces = match is_piece(piece) {
                Some(faces) => faces,
                None if reader.reps.contains_key(&to) || piece.has("MAPPED_ITEM") => false,
                None => continue,
            };
            let of = match of {
                Of::Part { part, .. } => Of::Part { part, faces },
                Of::Several => Of::Several,
            };
            if join(&mut owners, to, of) {
                queue.push(to);
            }
        }
    }
    owners
}

/// Whether `e` ties the things it points to to each other, so that one of them is of the part
/// another one leads to: a representation and its items, a property and what it is of, a
/// requirement and what has to meet it, a document and what it is about.
fn is_link(e: &Entity) -> bool {
    e.records.iter().any(|r| {
        let name = r.name.as_str();
        matches!(
            name,
            "APPLIED_DOCUMENT_REFERENCE"
                | "ASSIGNED_REQUIREMENT"
                | "DOCUMENT_PRODUCT_ASSOCIATION"
                | "DOCUMENT_PRODUCT_EQUIVALENCE"
                | "DRAUGHTING_MODEL"
                | "KINEMATIC_TOPOLOGY_DIRECTED_STRUCTURE"
                | "KINEMATIC_TOPOLOGY_NETWORK_STRUCTURE"
                | "KINEMATIC_TOPOLOGY_STRUCTURE"
                | "MECHANICAL_DESIGN_AND_DRAUGHTING_RELATIONSHIP"
                | "PROCESS_PRODUCT_ASSOCIATION"
                | "PRODUCT_DEFINITION"
                | "PRODUCT_DEFINITION_FORMATION"
                | "PRODUCT_DEFINITION_FORMATION_WITH_SPECIFIED_SOURCE"
                | "PRODUCT_DEFINITION_RELATIONSHIP"
                | "PRODUCT_DEFINITION_SHAPE"
                | "PRODUCT_DEFINITION_WITH_ASSOCIATED_DOCUMENTS"
                | "PROPERTY_DEFINITION"
                | "REQUIREMENT_ASSIGNED_OBJECT"
                | "REQUIREMENT_ASSIGNMENT"
        ) || name.ends_with("REPRESENTATION_RELATIONSHIP")
            // How a model is shown lists the bodies of every part.
            || (name.ends_with("REPRESENTATION") && !name.ends_with("PRESENTATION_REPRESENTATION"))
    })
}

/// What each of the records `counted` belongs to that `shapes`, the parts of the file, do not hold.
fn owners(ex: &Exchange, shapes: &Owners, counted: &[Counted]) -> Owners {
    // What a record leads to besides its own references: the faces a shape aspect is said to be
    // on, and the shape aspects one is made of.
    let mut more: HashMap<u64, Vec<u64>> = HashMap::new();
    // The requirements each assignment assigns.
    let mut assigned: HashMap<u64, Vec<u64>> = HashMap::new();
    let mut links: Vec<u64> = Vec::new();
    for (&id, e) in &ex.entities {
        if is_link(e) {
            links.push(id);
        }
        for r in &e.records {
            let at = |i: usize| r.params.get(i).and_then(Param::as_ref_id);
            match r.name.as_str() {
                "GEOMETRIC_ITEM_SPECIFIC_USAGE" | "ITEM_IDENTIFIED_REPRESENTATION_USAGE" => {
                    if let Some(aspect) = at(2) {
                        let on = refs(r.params.get(4)).into_iter().filter(|item| ex.get(*item).is_some_and(|e| is_piece(e).is_some()));
                        more.entry(aspect).or_default().extend(on);
                    }
                }
                "SHAPE_ASPECT_RELATIONSHIP" | "SHAPE_ASPECT_DERIVING_RELATIONSHIP" => {
                    if let (Some(relating), Some(related)) = (at(2), at(3)) {
                        more.entry(relating).or_default().push(related);
                        // A datum is on the faces of its datum feature, which relates itself to it.
                        if ex.get(related).is_some_and(|e| e.has("DATUM")) {
                            more.entry(related).or_default().push(relating);
                        }
                    }
                }
                _ => {}
            }
        }
        if let Some((assignment, _)) = assigned_requirement(e) {
            assigned.entry(assignment).or_default().push(id);
        }
    }
    // The references that can lead to a part, each from its end: (to, from).
    let mut edges: Vec<(u64, u64)> = Vec::new();
    let mut seen: HashSet<u64> = HashSet::new();
    let mut ends: Vec<u64> = Vec::new();
    let mut queue: Vec<u64> = counted.iter().map(|one| one.id).chain(links.iter().copied()).collect();
    while let Some(id) = queue.pop() {
        let Some(e) = ex.get(id).filter(|_| seen.insert(id)) else { continue };
        if shapes.contains_key(&id) {
            ends.push(id);
            continue;
        }
        for to in refs_of(e).into_iter().chain(more.get(&id).into_iter().flatten().copied()) {
            edges.push((to, id));
            queue.push(to);
        }
    }
    edges.sort_unstable();
    edges.dedup();
    // First what the references themselves lead to…
    let mut owners = Owners::new();
    let mut led: HashSet<u64> = shapes.keys().copied().collect();
    let mut new = lead(&edges, &mut owners, shapes, &led, ends);
    // …then, for what they lead nowhere, what ties it to something, and what leads to that: by
    // turns, as another record can tie the last one to a thing in its turn.
    let things: HashSet<u64> = counted.iter().map(|one| one.id).collect();
    let links: HashSet<u64> = links.into_iter().collect();
    new.extend(shapes.keys());
    loop {
        led.extend(&new);
        let mut tied: Vec<u64> = Vec::new();
        let mut queue: Vec<u64> = new.into_iter().filter(|id| links.contains(id)).collect();
        while let Some(link) = queue.pop() {
            let (Some(e), Some(&of)) = (ex.get(link), owners.get(&link).or_else(|| shapes.get(&link))) else { continue };
            for to in refs_of(e).into_iter().chain(assigned.get(&link).into_iter().flatten().copied()) {
                if !led.contains(&to) && join(&mut owners, to, of) {
                    tied.push(to);
                    if links.contains(&to) {
                        queue.push(to);
                    }
                }
            }
        }
        led.extend(&tied);
        // What a context or a person is tied to says nothing of the others that share it.
        tied.retain(|id| things.contains(id) || links.contains(id) || ex.get(*id).is_some_and(is_of_a_kind));
        new = lead(&edges, &mut owners, shapes, &led, tied);
        if new.is_empty() {
            return owners;
        }
    }
}

/// Give what leads to `ends`, over `edges` (to, from) in order, what they belong to, but for the
/// records in `led`. The records that got something, some more than once.
fn lead(edges: &[(u64, u64)], owners: &mut Owners, shapes: &Owners, led: &HashSet<u64>, mut ends: Vec<u64>) -> Vec<u64> {
    let mut new: Vec<u64> = Vec::new();
    while let Some(to) = ends.pop() {
        let Some(&of) = owners.get(&to).or_else(|| shapes.get(&to)) else { continue };
        let start = edges.partition_point(|(end, _)| *end < to);
        for (_, from) in edges.get(start..).unwrap_or(&[]).iter().take_while(|(end, _)| *end == to) {
            if !led.contains(from) && join(owners, *from, of) {
                new.push(*from);
                ends.push(*from);
            }
        }
    }
    new
}

#[cfg(test)]
#[path = "not_used_parts_tests.rs"]
mod tests;
