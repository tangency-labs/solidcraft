//! Which part of the file each drawing is on: its coordinates are in that part's axes.
//!
//! A drawing is in the context of the draughting model that holds it, and a part's shape is in one
//! too. Where one part's shape shares the drawing's context, the drawing is on that part. Where
//! several do, it is on the one that has the shape aspects the file links it to.

use std::collections::{BTreeSet, HashMap, HashSet};

use solidcore_record::step::drawing::DrawnPart;

use super::{ITEM_STEPS, own};
use crate::material;
use crate::p21::{Entity, Exchange, Param};
use crate::read::R;
use crate::{tessellated, topology};

/// Parts a drawing could be on.
#[derive(Default)]
struct Near {
    parts: BTreeSet<u64>,
    /// An assembly of the file places one of them.
    placed: bool,
}

/// The file's parts by product definition, and those a drawing was found on.
#[derive(Default)]
pub(super) struct Parts {
    /// Part → the representations of its shape, as the file gives them.
    shapes: HashMap<u64, Vec<u64>>,
    /// Representations that are the same shape.
    same: HashMap<u64, Vec<u64>>,
    /// Parts an assembly of the file places.
    placed: HashSet<u64>,
    /// Context → the parts whose shape is in it.
    in_context: HashMap<u64, Near>,
    all: Near,
    /// Part → its solids.
    solids: HashMap<u64, Vec<u64>>,
    /// Part (`None`: the file as a whole) → its place in `found`.
    at: HashMap<Option<u64>, usize>,
    pub(super) found: Vec<DrawnPart>,
}

impl Parts {
    /// Takes in entity `e` when it says what shape a part has or where a part is placed.
    pub(super) fn take(&mut self, ex: &Exchange, e: &Entity) {
        let pair = |p: &[Param], a: usize, b: usize| p.get(a).and_then(Param::as_ref_id).zip(p.get(b).and_then(Param::as_ref_id));
        match e.name() {
            "SHAPE_DEFINITION_REPRESENTATION" => {
                if let Some((shape, representation)) = pair(e.params(), 0, 1)
                    && let Some(part) = material::part(ex, shape)
                {
                    self.shapes.entry(part).or_default().push(representation);
                }
            }
            "SHAPE_REPRESENTATION_RELATIONSHIP" | "REPRESENTATION_RELATIONSHIP" if !e.is_complex() => {
                if let Some((a, b)) = pair(e.params(), 2, 3) {
                    self.same.entry(a).or_default().push(b);
                    self.same.entry(b).or_default().push(a);
                }
            }
            "NEXT_ASSEMBLY_USAGE_OCCURRENCE" | "ASSEMBLY_COMPONENT_USAGE" | "SPECIFIED_HIGHER_USAGE_OCCURRENCE" => {
                self.placed.extend(e.params().get(4).and_then(Param::as_ref_id));
            }
            _ => {}
        }
    }

    /// Finds each part's contexts and solids. `step` takes the work of it.
    pub(super) fn follow(&mut self, ex: &Exchange, mut step: impl FnMut(usize) -> R<()>) -> R<()> {
        // What a part's shape lists as solids → the part, `None` once a second one lists it too.
        let mut listed: HashMap<u64, Option<u64>> = HashMap::new();
        for (&part, shapes) in &self.shapes {
            let placed = self.placed.contains(&part);
            self.all.parts.insert(part);
            self.all.placed |= placed;
            let mut seen: HashSet<u64> = HashSet::new();
            // The part's shape itself, and what is mapped into it.
            let (mut own_shape, mut mapped) = (shapes.clone(), Vec::new());
            while let Some((id, is_own)) = own_shape.pop().map(|id| (id, true)).or_else(|| mapped.pop().map(|id| (id, false))) {
                if !seen.insert(id) {
                    continue;
                }
                let Some((items, context)) = ex.get(id).and_then(topology::representation) else { continue };
                let same = self.same.get(&id).map_or(&[][..], Vec::as_slice);
                step((1 + items.len() + same.len()).saturating_mul(ITEM_STEPS))?;
                if is_own { &mut own_shape } else { &mut mapped }.extend(same);
                if let Some(context) = context.filter(|_| is_own) {
                    let near = self.in_context.entry(context).or_default();
                    near.parts.insert(part);
                    near.placed |= placed;
                }
                for item in items {
                    let Some(e) = ex.get(item) else { continue };
                    if e.name() == "MAPPED_ITEM" {
                        // (name, the map (origin, representation), where to)
                        let map = e.params().get(1).and_then(Param::as_ref_id).and_then(|m| ex.get(m));
                        mapped.extend(map.and_then(|m| m.params().get(1)).and_then(Param::as_ref_id));
                    } else if topology::is_solid_item(e.name()) || tessellated::is_name(e.name()) {
                        listed.entry(item).and_modify(|o| *o = o.filter(|o| *o == part)).or_insert(Some(part));
                    }
                }
            }
        }
        // A surface model is as many solids as it has shells, and many parts can share one: each is
        // taken apart once, whoever lists it.
        let mut owner: HashMap<u64, Option<u64>> = HashMap::new();
        for (item, part) in listed {
            let model = ex.get(item).filter(|e| e.name() == "SHELL_BASED_SURFACE_MODEL");
            let shells = model.and_then(|e| e.params().get(1)).and_then(Param::as_list).map_or(0, <[Param]>::len);
            step((1 + shells).saturating_mul(ITEM_STEPS))?;
            for solid in topology::items(ex, item) {
                owner.entry(solid).and_modify(|o| *o = o.filter(|o| Some(*o) == part)).or_insert(part);
            }
        }
        for (solid, part) in owner {
            if let Some(part) = part {
                self.solids.entry(part).or_default().push(solid);
            }
        }
        Ok(())
    }

    /// The part a drawing in `context` is on, whose links lead to shape aspects of the parts
    /// `linked`.
    pub(super) fn of(&mut self, context: Option<u64>, linked: &BTreeSet<u64>) -> Option<usize> {
        let near = context.and_then(|c| self.in_context.get(&c)).unwrap_or(&self.all);
        let only = |parts: &BTreeSet<u64>| if parts.len() == 1 { parts.first().copied() } else { None };
        let named: BTreeSet<u64> = linked.iter().filter(|p| near.parts.contains(p)).copied().collect();
        let part = only(&near.parts).or_else(|| only(&named)).or_else(|| only(linked));
        // Parts no assembly places all have the file's axes.
        if part.is_none() && near.placed {
            return None;
        }
        if let Some(at) = self.at.get(&part) {
            return Some(*at);
        }
        let at = self.found.len();
        let mut solids = part.and_then(|p| self.solids.remove(&p)).unwrap_or_default();
        solids.sort_unstable();
        self.found.push(DrawnPart { solids, is_root: part.is_none_or(|p| !self.placed.contains(&p)) });
        self.at.insert(part, at);
        Some(at)
    }
}

/// The part that has shape aspect `e`.
pub(super) fn part_of(ex: &Exchange, e: &Entity) -> Option<u64> {
    // (name, description, the shape it is of, ...)
    material::part(ex, own(e, "SHAPE_ASPECT", 0).get(2)?.as_ref_id()?)
}
