//! The looks a STEP file gives a single placement of a part: a colour or transparency of its own,
//! and whether it is hidden. The import reads the looks of bodies and faces only, so it says that
//! it did not use these ([`super::not_used`]).
//!
//! They are over-riding styles that hold in a context, the placements from the top of the assembly
//! down to the one they mean (chapter 5 of the CAx-IF recommended practices for model styling and
//! organization). In another context, such as a saved view, they are part of that view.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::p21::{Exchange, Param};
use super::{NotUsedKind, SurfaceLook};

const STYLE: &str = "CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM";
const HIDDEN: &str = "INVISIBILITY";
/// Hidden in one view only.
const HIDDEN_IN_VIEW: &str = "CONTEXT_DEPENDENT_INVISIBILITY";

/// The placements `ex` gives a look of their own, each once for its colour and once for its
/// visibility, however many styles say so (a body's and its faces'), with the record that says so
/// and the style's id. A placement that ends with the look the part has anyway is none, nor is one
/// the file does not have.
pub(super) fn find(ex: &Exchange) -> Vec<(NotUsedKind, &'static str, u64)> {
    let written: Vec<(u64, &[Param])> = ex.entities.iter().filter(|(_, e)| e.name() == STYLE).map(|(&id, e)| (id, e.params())).collect();
    if written.is_empty() {
        return Vec::new();
    }
    let marks = Marks::new(ex);
    let styles: BTreeMap<u64, Style> = written.into_iter().map(|(id, params)| (id, Style::new(ex, &marks, id, params))).collect();
    let mut left: HashMap<u64, Left> = HashMap::new();
    let mut replaced: HashSet<u64> = HashSet::new();
    let order = bottom_up(&styles);
    for (id, style) in order.iter().filter_map(|id| styles.get_key_value(id)) {
        let below = style.over.and_then(|over| Some((over, styles.get(&over)?, left.get(&over)?)));
        let part = match below {
            Some((_, _, below)) => below.part,
            // One that over-rides itself down its chain is over none of the part's.
            None => style.over.filter(|over| !styles.contains_key(over)),
        };
        // It takes the place of a style for the same item at the same placement.
        let same = below.filter(|(_, below, _)| style.place.is_some() && (&below.place, below.item) == (&style.place, style.item));
        replaced.extend(same.map(|(over, ..)| over));
        let look = style.look.or(same.and_then(|(_, _, below)| below.look));
        left.insert(*id, Left { part, look });
    }
    let mut found = Vec::new();
    let mut coloured: HashSet<&[u64]> = HashSet::new();
    let mut shown: HashSet<&[u64]> = HashSet::new();
    for (&id, style) in styles.iter().filter(|(id, _)| !replaced.contains(id)) {
        let (Some(place), Some(left)) = (style.place.as_deref(), left.get(&id)) else { continue };
        let part_look = || look(ex, ex.get(left.part?)?.params().get(1));
        if left.look.is_some() && left.look != part_look() && coloured.insert(place) {
            found.push((NotUsedKind::PlacementColor, STYLE, id));
        }
        // An over-riding style shows what the style it names hides, unless it is hidden too.
        let hidden = marks.hidden.get(&id).copied();
        let part_hidden = left.part.is_some_and(|part| marks.hidden.get(&part) == Some(&HIDDEN));
        if hidden.is_some() != part_hidden && shown.insert(place) {
            found.push((NotUsedKind::PlacementVisibility, hidden.unwrap_or(STYLE), id));
        }
    }
    found
}

/// A surface colour and how opaque it is.
type Look = ([f32; 3], f32);

/// What the style list `styles` says of a surface; none without a surface colour.
fn look(ex: &Exchange, styles: Option<&Param>) -> Option<Look> {
    SurfaceLook::read(ex, 0, 0, styles).map(|look| (look.color, look.opacity.unwrap_or(1.0)))
}

/// An over-riding style that holds in a context.
struct Style {
    look: Option<Look>,
    /// The item it styles.
    item: Option<u64>,
    /// The style it over-rides, when that is another one.
    over: Option<u64>,
    /// The placement it is for, when its context is one the file has.
    place: Option<Vec<u64>>,
}

impl Style {
    fn new(ex: &Exchange, marks: &Marks, id: u64, params: &[Param]) -> Self {
        let ref_at = |at: usize| params.get(at).and_then(Param::as_ref_id);
        Style { look: look(ex, params.get(1)), item: ref_at(2), over: ref_at(3).filter(|over| *over != id), place: marks.place(ex, params.get(4)) }
    }
}

/// What holds where a style does, with the ones it over-rides there.
struct Left {
    /// The first style down its chain that holds in no context: the one the import shows.
    part: Option<u64>,
    /// Its own look, else the one of the style whose place it takes.
    look: Option<Look>,
}

/// The ids of `styles`, each after the one it over-rides, but where they over-ride each other in
/// a ring.
fn bottom_up(styles: &BTreeMap<u64, Style>) -> Vec<u64> {
    let mut seen: HashSet<u64> = HashSet::new();
    let mut order: Vec<u64> = Vec::with_capacity(styles.len());
    for &id in styles.keys() {
        let mut chain = Vec::new();
        let mut next = Some(id);
        while let Some(id) = next
            && let Some(style) = styles.get(&id)
            && seen.insert(id)
        {
            chain.push(id);
            next = style.over;
        }
        order.extend(chain.into_iter().rev());
    }
    order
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
                let relationship = e.params().first()?.as_ref_id()?;
                ex.get(relationship)?;
                place.push(relationship);
            } else if self.placing.contains(&id) || e.has("REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION") || e.has("MAPPED_ITEM") {
                place.push(id);
            }
        }
        (!place.is_empty()).then_some(place)
    }
}
