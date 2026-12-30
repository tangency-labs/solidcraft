//! How an import reads what an earlier version read otherwise: a design saved then keeps the bodies
//! it had, in their places.

use serde::{Deserialize, Serialize};

use super::p21::{Exchange, Param};

/// How a STEP file's bodies are read. A new import reads as [`StepReadAs::NEW`]; one of a saved
/// design as the version read that made it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct StepReadAs {
    /// A `SHELL_BASED_SURFACE_MODEL` of closed shells SolidCraft wrote is a closed surface body
    /// (`false`: the solid it encloses, for designs saved before #35269).
    pub closed_surface_models: bool,
    /// The layers of composite parts (plies, cores, stock materials) and the alternative shapes of
    /// parts are no bodies (`false`: they are, each in its place among the others, for designs
    /// saved before behaviour decision 177).
    pub main_shapes_only: bool,
    /// The solids and surfaces of construction geometry (datum surfaces, sketches) are no bodies
    /// (`false`: they are, each in its place among the others, for designs saved before behaviour
    /// decision 186). Independent of `main_shapes_only`: some designs were saved between the two.
    pub construction_left_out: bool,
}

impl StepReadAs {
    /// As a new import reads.
    pub const NEW: StepReadAs = StepReadAs { closed_surface_models: true, main_shapes_only: true, construction_left_out: true };
}

impl Default for StepReadAs {
    fn default() -> Self {
        Self::NEW
    }
}

/// The bodies the version `read_as` is of had in `products`' list of them: its bodies, and those of
/// construction geometry in their places among these where they were bodies then. The two lists
/// go by instance, and in an instance by scx's numbers of the old places (PF8881).
pub(super) fn listed_as(read_as: StepReadAs, products: &scx_step::ProductTree) -> Vec<&scx_step::PlacedBody> {
    if read_as.construction_left_out {
        return products.placed.iter().collect();
    }
    let mut sketched = products.placed_construction.iter().peekable();
    let mut listed = Vec::with_capacity(products.placed.len() + products.placed_construction.len());
    for p in &products.placed {
        while let Some(s) = sketched.next_if(|s| (s.instance, s.number) < (p.instance, p.number)) {
            listed.push(s);
        }
        listed.push(p);
    }
    listed.extend(sketched);
    // A part that only construction geometry copies had no place of its own then: its bodies have
    // numbers past the list's end. In a file with layers or alternative shapes those numbers are
    // also what a body has that the older list, of all shapes together, did not count.
    if let scx_step::OldPlaces::Counted(places) = products.old_places
        && products.alternatives.is_empty()
        && products.placed_layers.is_empty()
    {
        listed.retain(|p| p.number < places);
    }
    listed
}

/// The bodies `products` places, in the order the version `read_as` is of placed them. An import of a
/// saved design counts its bodies along the list as it was, by scx's own numbers of its places
/// (PF9229): that list ended after 10,000 bodies, one that two representations of a shape list
/// counted twice. A body past its end is not in it, and comes after all others, as it did.
pub(super) fn placed_as(read_as: StepReadAs, products: &scx_step::ProductTree) -> Vec<&scx_step::PlacedBody> {
    let mut placed = listed_as(read_as, products);
    if !read_as.main_shapes_only {
        let places = match products.old_places {
            scx_step::OldPlaces::Counted(places) => places,
            // Those the count came to have their places all the same.
            scx_step::OldPlaces::Unknown => scx_step::MAX_PLACED,
        };
        placed.retain(|p| p.number < places);
        placed.sort_by_key(|p| p.number);
    }
    placed
}

/// The laminate tables scx reads, and the names they had in AP209's first edition, which it only
/// lists: the plies of those are parts still.
const TABLES: [(&str, &str); 4] = [
    ("PLY_LAMINATE_TABLE", "PLY_LAMINATE_DEFINITION"),
    ("COMPOSITE_ASSEMBLY_TABLE", "COMPOSITE_ASSEMBLY_DEFINITION"),
    ("THICKNESS_LAMINATE_TABLE", "THICKNESS_LAMINATE_DEFINITION"),
    ("PERCENTAGE_LAMINATE_TABLE", "PERCENTAGE_LAMINATE_DEFINITION"),
];

/// What marks a part's shape an alternative (CAx-IF's practice for alternative shapes, section 5).
const ALTERNATIVE: &str = "alternative shape representation";

/// Whether `text` may mark shapes as alternatives.
pub(super) fn names_alternatives(text: &str) -> bool {
    // The record's name first: a search for it is quick, and most files have none.
    let name = ALTERNATIVE.as_bytes();
    text.contains("NAME_ATTRIBUTE") && text.as_bytes().windows(name.len()).any(|w| w.eq_ignore_ascii_case(name))
}

/// Take from `ex` what says that a body is a layer's or an alternative shape's, so that scx reads
/// each as the part's body it was before it knew those (a141f51a92 and older): the products and
/// placements, the bodies and their order are then the ones a design was saved with. Nothing
/// else reads these records.
pub(super) fn forget_layers_and_alternatives(ex: &mut Exchange) {
    let old_name = |name: &str| TABLES.iter().find(|(table, _)| *table == name).map(|(_, old)| *old);
    let marks = |r: &super::p21::Record| {
        r.name == "NAME_ATTRIBUTE" && r.params.first().and_then(Param::as_str).is_some_and(|s| s.trim().eq_ignore_ascii_case(ALTERNATIVE))
    };
    for section in ex.sections.iter_mut() {
        if !section.instances().iter().flat_map(|(_, e)| e.records()).any(|r| marks(r) || old_name(&r.name).is_some()) {
            continue;
        }
        let instances = section.instances().iter().map(|(id, e)| {
            let mut e = e.clone();
            let records = match &mut e {
                super::p21::Instance::Simple(r) => std::slice::from_mut(r),
                super::p21::Instance::Complex(all) => all.as_mut_slice(),
            };
            for r in records {
                if marks(r) {
                    r.params.clear();
                } else if let Some(old) = old_name(&r.name) {
                    r.name = old.to_string();
                }
            }
            (*id, e)
        });
        *section = scx_p21::DataSection::new(section.params.clone(), instances.collect()).0;
    }
}

#[cfg(test)]
mod tests {
    use super::{StepReadAs, placed_as};

    /// Bodies 1 to 4 with the old places 2, 0, 5 and 1 of a list of 3: a saved import takes them in the
    /// old order without the one past the list's end, a new one as they are.
    #[test]
    fn a_saved_import_takes_the_placed_bodies_in_their_old_places() {
        let body = |body: u64, number: usize| scx_step::PlacedBody {
            body,
            kind: scx_p21::product::BodyKind::ManifoldSolidBrep,
            representation: 10,
            instance: 0,
            shape: 0,
            mapped_by: Vec::new(),
            world: scx_step::World::Unplaced(scx_step::Unplaced::NoTransformation { link: 1 }),
            number,
            through: scx_step::Through::default(),
        };
        let tree =
            |old_places| scx_step::ProductTree { placed: vec![body(1, 2), body(2, 0), body(3, 5), body(4, 1)], old_places, ..Default::default() };
        let order = |read_as, tree: &scx_step::ProductTree| placed_as(read_as, tree).iter().map(|p| p.body).collect::<Vec<_>>();
        let saved = StepReadAs { main_shapes_only: false, ..StepReadAs::NEW };
        let counted = tree(scx_step::OldPlaces::Counted(3));
        assert_eq!(order(saved, &counted), [2, 4, 1]);
        assert_eq!(order(StepReadAs::NEW, &counted), [1, 2, 3, 4]);
        assert_eq!(order(saved, &tree(scx_step::OldPlaces::Unknown)), [2, 4, 1, 3]);
    }

    /// Bodies 1, 3 and 6 of the parts and 2, 5 and 7 of construction geometry, in two instances, with
    /// the old places 0, 2, 4 and 1, 3, 5 of a list of 6; body 8, of a part that only construction
    /// geometry copies, had none. A design saved before takes the six in their old places, whether or
    /// not it was saved when plies still were bodies; a new import takes the parts' alone.
    #[test]
    fn a_saved_import_takes_construction_bodies_in_their_old_places() {
        let body = |body: u64, instance: usize, number: usize| scx_step::PlacedBody {
            body,
            kind: scx_p21::product::BodyKind::ManifoldSolidBrep,
            representation: 10,
            instance,
            shape: 0,
            mapped_by: Vec::new(),
            world: scx_step::World::Unplaced(scx_step::Unplaced::NoTransformation { link: 1 }),
            number,
            through: scx_step::Through::default(),
        };
        let tree = scx_step::ProductTree {
            placed: vec![body(1, 0, 0), body(3, 0, 2), body(6, 1, 4), body(8, 2, 6)],
            placed_construction: vec![body(2, 0, 1), body(5, 1, 3), body(7, 1, 5)],
            old_places: scx_step::OldPlaces::Counted(6),
            ..Default::default()
        };
        let order = |read_as| placed_as(read_as, &tree).iter().map(|p| p.body).collect::<Vec<_>>();
        let saved = StepReadAs { construction_left_out: false, ..StepReadAs::NEW };
        assert_eq!(order(saved), [1, 2, 3, 5, 6, 7]);
        assert_eq!(order(StepReadAs { main_shapes_only: false, ..saved }), [1, 2, 3, 5, 6, 7]);
        assert_eq!(order(StepReadAs::NEW), [1, 3, 6, 8]);
    }
}
