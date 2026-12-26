//! The holes a STEP file describes ([`solidcore_step::holes`]), given to the bodies the import
//! made of the parts they are on.

use std::collections::{HashMap, HashSet};

use solidcore_step::holes::{HoleFinding, HoleFindingKind, HolePlacement, StatedHole};
use solidcraft_kernel_api::import::{BodyHoles, ImportHoles};

use super::{M4, Reader, check_class};

/// Most holes the bodies of an import are given together: a part's holes are given to each of the
/// bodies its placements make.
const MAX_PLACED_HOLES: usize = 200_000;
/// Most faces of holes found on the bodies of an import.
const MAX_FACES_FOUND: usize = 5_000_000;
#[cfg(test)]
thread_local! {
    /// [`MAX_FACES_FOUND`], less for a test of what lies beyond it.
    pub(super) static FACES_LOOKED_AT: std::cell::Cell<usize> = const { std::cell::Cell::new(MAX_FACES_FOUND) };
}

/// A part's holes.
#[derive(Default)]
struct Part<'a> {
    holes: Vec<&'a StatedHole>,
    /// The holes each face is of.
    by_face: HashMap<u64, Vec<usize>>,
    /// The holes some body has a face of.
    on_a_body: HashSet<usize>,
    /// Whether the part made a body.
    made: bool,
}

/// A body of a part with holes.
struct Found {
    index: usize,
    part: u64,
    /// Which place of the part it is of.
    place: usize,
    /// The holes it has a face of.
    holes: Vec<usize>,
}

impl Reader {
    /// The holes the file describes, by part.
    pub(super) fn read_holes(&mut self) {
        let read = solidcore_step::holes::read(&self.ex, &mut |part| {
            let own = self.pd_reps.get(&part).map_or(&[][..], Vec::as_slice);
            let mut contexts: Vec<u64> = self.rep_closure(own).iter().filter_map(|rep| self.reps.get(rep)?.1).collect();
            contexts.sort_unstable();
            contexts.dedup();
            contexts
        });
        self.stated_holes = read;
        if !self.stated_holes.holes.is_empty() {
            self.own_representations();
        }
    }

    /// Each body's holes, once the bodies are made. A part's hole is the body's that has its
    /// faces (of each, where several have some), at every place the file puts the part; one
    /// without a face there is the part's first body's. `selected`: the import is one body of the
    /// file: the other parts' holes are none of its business, and its part's holes that are not
    /// its own are named.
    pub(super) fn body_holes(&mut self, selected: bool) -> ImportHoles {
        let stated = std::mem::take(&mut self.stated_holes);
        let mut out = ImportHoles { bodies: Vec::new(), not_read: stated.not_read };
        let mut parts: HashMap<u64, Part> = HashMap::new();
        for (part, hole) in &stated.holes {
            let part = parts.entry(*part).or_default();
            for face in &hole.faces {
                part.by_face.entry(*face).or_default().push(part.holes.len());
            }
            part.holes.push(hole);
        }
        #[cfg(not(test))]
        let most_faces = MAX_FACES_FOUND;
        #[cfg(test)]
        let most_faces = FACES_LOOKED_AT.get();
        let mut faces_left = most_faces;
        let mut found: Vec<Found> = Vec::new();
        // The body from which on none are looked at.
        let mut unread: Option<usize> = None;
        for (index, (body, (owner, place))) in self.bodies.iter().zip(&self.owners).enumerate() {
            let Some((id, part)) = owner.and_then(|id| Some((id, parts.get_mut(&id)?))) else { continue };
            part.made = true;
            if unread.is_some() {
                continue;
            }
            let faces = body.face_origin.iter().filter_map(|face| part.by_face.get(face)).flatten();
            let mut holes: Vec<usize> = faces.copied().take(faces_left.saturating_add(1)).collect();
            if holes.len() > faces_left {
                unread = Some(index);
                continue;
            }
            faces_left -= holes.len();
            holes.sort_unstable();
            holes.dedup();
            part.on_a_body.extend(&holes);
            found.push(Found { index, part: id, place: *place, holes });
        }
        if let Some(index) = unread {
            out.not_read.push(format!(
                "the holes of body {} and the ones after it, and each whose faces are not on the bodies before it: the bodies have over {most_faces} faces of holes",
                index + 1
            ));
        }
        // The holes no body has a face of. Of one that has faces, that is known only where every
        // body was looked at.
        let faceless = |(i, hole): (usize, &&StatedHole), on_a_body: &HashSet<usize>| {
            (!on_a_body.contains(&i) && (unread.is_none() || hole.faces.is_empty())).then_some(i)
        };
        let mut faceless: HashMap<u64, Vec<usize>> =
            parts.iter().map(|(id, part)| (*id, part.holes.iter().enumerate().filter_map(|h| faceless(h, &part.on_a_body)).collect())).collect();
        // Of a part with other bodies than the selected one, those with a face are the others',
        // and those without one the first's.
        if let (true, [before, after], [body]) = (selected, self.beside_selected, found.as_slice())
            && before + after > 0
            && let (Some(part), Some(holes)) = (parts.get(&body.part), faceless.get_mut(&body.part))
        {
            let of_the_part = holes.len();
            holes.retain(|i| before == 0 && part.holes.get(*i).is_some_and(|hole| hole.faces.is_empty()));
            let left_out = of_the_part - holes.len();
            if left_out > 0 {
                let holes = if left_out == 1 { "1 hole".to_string() } else { format!("{left_out} holes") };
                out.not_read.push(format!("{holes} of part \"{}\" not on the one body imported", self.product_name(body.part)));
            }
        }
        let mut placed = 0;
        let mut places: HashSet<(u64, usize)> = HashSet::new();
        for Found { index, part: id, place, mut holes } in found {
            let (Some(body), Some((_, m)), Some(at), Some(part)) =
                (self.bodies.get(index), self.instances.get(index), self.places.get(place), parts.get(&id))
            else {
                continue;
            };
            if places.insert((id, place)) {
                holes.extend(faceless.get(&id).into_iter().flatten().take(MAX_PLACED_HOLES));
                holes.sort_unstable();
            }
            if holes.is_empty() {
                continue;
            }
            placed += holes.len();
            if placed > MAX_PLACED_HOLES {
                out.not_read.push(format!("the holes of body {} and the ones after it: the import has over {MAX_PLACED_HOLES} holes", index + 1));
                break;
            }
            let holes = holes.iter().filter_map(|i| part.holes.get(*i)).map(|hole| hole_at(hole, at, m)).collect();
            out.bodies.push(BodyHoles { index, item: body.source_item, holes });
        }
        if !selected {
            let mut without: Vec<(u64, usize)> = parts.iter().filter(|(_, part)| !part.made).map(|(id, part)| (*id, part.holes.len())).collect();
            without.sort_unstable();
            for (part, n) in without {
                let holes = if n == 1 { "1 hole is".to_string() } else { format!("{n} holes are") };
                out.not_read.push(format!("{holes} on part \"{}\", of which no body was imported", self.product_name(part)));
            }
        }
        out
    }
}

/// `hole` where the file puts its part, `at`, on a body whose solid is placed by `body`: a part's
/// shape may map a solid elsewhere, and the hole is stated in the part's coordinates.
fn hole_at(hole: &StatedHole, at: &M4, body: &M4) -> StatedHole {
    let mut hole = hole.clone();
    let carried = |p: HolePlacement| cad_geom::affine::carried_axis(at, p.point, p.axis);
    hole.placement = hole.placement.and_then(carried).map(|(point, axis)| HolePlacement { point, axis });
    if check_class(at).is_some() {
        let detail = "the file places the part scaled, mirrored or sheared, and the stated sizes are the part's before that";
        hole.findings.push(HoleFinding { kind: HoleFindingKind::ScaledPart, detail: detail.into() });
    } else if check_class(body).is_some() {
        // The part maps the solid scaled: its cylinder was measured before that, and is no more
        // as wide on the part. Whoever has the body compares the one it has.
        hole.findings.retain(|f| f.kind != HoleFindingKind::DiameterDiffers);
    }
    hole
}
