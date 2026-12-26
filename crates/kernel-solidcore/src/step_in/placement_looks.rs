//! The looks a STEP file gives a single placement of a part: a colour or transparency of its own,
//! and whether it is hidden. The import reads the looks of bodies and faces only, so it says that
//! it did not use these ([`super::not_used`]).
//!
//! They are over-riding styles that hold in a context, the placements from the top of the assembly
//! down to the one they mean (chapter 5 of the CAx-IF recommended practices for model styling and
//! organization). In another context, such as a saved view, they are part of that view.

use std::collections::{HashMap, HashSet};

use super::p21::{Exchange, Param};
use super::{NotUsedKind, SurfaceLook};

const STYLE: &str = "CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM";
const HIDDEN: &str = "INVISIBILITY";
/// Hidden in one view only.
const HIDDEN_IN_VIEW: &str = "CONTEXT_DEPENDENT_INVISIBILITY";

/// The placements `ex` gives a look of their own, each once for its colour and once for its
/// visibility, however many styles say so (a body's and its faces'), with the record that says so
/// and the style's id. A style that changes nothing of the one it over-rides is none, nor is one
/// for a placement the file does not have.
pub(super) fn find(ex: &Exchange) -> Vec<(NotUsedKind, &'static str, u64)> {
    let styles: Vec<(u64, &[Param])> = ex.entities.iter().filter(|(_, e)| e.name() == STYLE).map(|(&id, e)| (id, e.params())).collect();
    if styles.is_empty() {
        return Vec::new();
    }
    let marks = Marks::new(ex);
    let look = |styles: Option<&Param>| SurfaceLook::read(ex, 0, 0, styles).map(|look| (look.color, look.opacity.unwrap_or(1.0)));
    let mut found = Vec::new();
    let mut coloured: HashSet<Vec<u64>> = HashSet::new();
    let mut shown: HashSet<Vec<u64>> = HashSet::new();
    for (id, params) in styles {
        let Some(place) = marks.place(ex, params.get(4)) else { continue };
        let replaced = params.get(3).and_then(Param::as_ref_id).filter(|replaced| *replaced != id);
        let own = look(params.get(1));
        if own.is_some() && own != replaced.and_then(|id| look(ex.get(id)?.params().get(1))) && coloured.insert(place.clone()) {
            found.push((NotUsedKind::PlacementColor, STYLE, id));
        }
        // An over-riding style shows what the style it names hides, unless it is hidden too.
        let hidden = marks.hidden.get(&id).copied();
        let part_hidden = replaced.is_some_and(|id| marks.hidden.get(&id) == Some(&HIDDEN));
        if hidden.is_some() != part_hidden && shown.insert(place) {
            found.push((NotUsedKind::PlacementVisibility, hidden.unwrap_or(STYLE), id));
        }
    }
    found
}

/// What the other records of a file say of its styles and placements.
struct Marks {
    /// The styles that are hidden, with the record that hides them.
    hidden: HashMap<u64, &'static str>,
    /// The representation relationships that place a part.
    placing: HashSet<u64>,
}

impl Marks {
    fn new(ex: &Exchange) -> Self {
        let mut marks = Marks { hidden: HashMap::new(), placing: HashSet::new() };
        for e in ex.entities.values() {
            let first = e.params().first();
            let listed = first.and_then(Param::as_list).into_iter().flatten().filter_map(Param::as_ref_id);
            match e.name() {
                HIDDEN => marks.hidden.extend(listed.map(|id| (id, HIDDEN))),
                HIDDEN_IN_VIEW => listed.for_each(|id| {
                    marks.hidden.entry(id).or_insert(HIDDEN_IN_VIEW);
                }),
                "CONTEXT_DEPENDENT_SHAPE_REPRESENTATION" => marks.placing.extend(first.and_then(Param::as_ref_id)),
                _ => {}
            }
        }
        marks
    }

    /// The placement a style's `context` leads to: the relationships and mapped items that place
    /// it, from the top down. None in a context without one, or with a record the file does not
    /// have.
    fn place(&self, ex: &Exchange, context: Option<&Param>) -> Option<Vec<u64>> {
        let mut place = Vec::new();
        for id in context?.as_list()?.iter().filter_map(Param::as_ref_id) {
            let e = ex.get(id)?;
            if e.name() == "CONTEXT_DEPENDENT_SHAPE_REPRESENTATION" {
                place.extend(e.params().first().and_then(Param::as_ref_id));
            } else if self.placing.contains(&id) || e.has("REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION") || e.has("MAPPED_ITEM") {
                place.push(id);
            }
        }
        (!place.is_empty()).then_some(place)
    }
}
