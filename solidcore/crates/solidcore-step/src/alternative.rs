//! The shapes a STEP file gives for one part (the CAx-IF recommended practices for alternative
//! shapes, their section 5): its main shape and those the file names as another view of it, such
//! as a mesh beside the exact solid. [`read`] takes them from the parsed [`Exchange`] and says
//! which one stands for the part, so that a reader makes one body of them and not one of each.
//!
//! Every shape of a part is a `SHAPE_DEFINITION_REPRESENTATION` of the part's
//! `PRODUCT_DEFINITION_SHAPE`. The main shape's has no name; each other one's has a
//! `NAME_ATTRIBUTE` called `alternative shape representation`. The name to show (`LOD_1`) is the
//! representation's own.
//!
//! Alternative *parts* (the practice's section 6: a sheet metal part folded and flat) are product
//! definitions of their own, not views of one shape: [`crate::state`] reads them. An attribute that
//! names nothing usable is not read. Nothing here fails.

use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet};

use crate::p21::{Exchange, Param};
use crate::{tessellated, topology};

/// The name attribute of every shape of a part but its main one.
const NAME: &str = "alternative shape representation";

/// Most shapes of one part. A part with more is read as if the file named no alternatives of it.
pub(crate) const MAX_SHAPES: usize = 64;
/// Most representations followed for one shape, through links and mapped items. A part with a shape
/// of more is read as if the file named no alternatives of it: what the shape holds is not known.
const MAX_REPRESENTATIONS: usize = 1024;
/// Most representations and items looked at in all. A file that needs more (its parts share shapes
/// in a way no writer makes) is read as if it named no alternatives.
const MAX_WORK: usize = 1 << 22;

/// One shape of a part.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shape {
    /// The shape's own name in the file, trimmed; empty when it has none.
    pub name: String,
    /// The file names it as an alternative, not as the part's main shape.
    pub alternative: bool,
    /// It holds triangles only, no solid or surface model.
    pub tessellated: bool,
    /// It stands for the part: exact geometry before a mesh, then the main shape.
    pub used: bool,
    /// Its representations (entity ids): the one the file gives the part and those linked to it.
    pub representations: Vec<u64>,
    /// The items (entity ids) its bodies are read from, those of mapped representations too.
    pub items: Vec<u64>,
}

/// A part the file gives several shapes of, at least one of them named as an alternative.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    /// Its `PRODUCT_DEFINITION` (entity id).
    pub definition: u64,
    /// Its shapes that hold bodies, the best one to read first.
    pub shapes: Vec<Shape>,
}

impl Part {
    /// The items (entity ids) that only show this part once more where a reader uses the shapes
    /// `is_used` says, each by its place in `shapes`: those of the other shapes, but for the ones
    /// that a used shape holds too. Another part may hold them as its own.
    pub fn left_out(&self, is_used: impl Fn(usize) -> bool) -> Vec<u64> {
        let (used, others): (Vec<_>, Vec<_>) = self.shapes.iter().enumerate().partition(|(i, _)| is_used(*i));
        let items = |shapes: Vec<(usize, &Shape)>| shapes.into_iter().flat_map(|(_, s)| s.items.clone()).collect::<Vec<u64>>();
        let mut seen: HashSet<u64> = items(used).into_iter().collect();
        items(others).into_iter().filter(|item| seen.insert(*item)).collect()
    }
}

/// Each part's representations (by its product definition), and whether the file names each only as
/// an alternative: one that is the main shape too is the main shape.
pub(crate) type Given = BTreeMap<u64, BTreeMap<u64, bool>>;

/// The `SHAPE_DEFINITION_REPRESENTATION`s the file names as alternatives.
pub(crate) fn named(ex: &Exchange) -> HashSet<u64> {
    ex.entities
        .values()
        .filter_map(|e| e.record("NAME_ATTRIBUTE"))
        .filter(|p| p.first().and_then(Param::as_str).is_some_and(|n| n.trim().eq_ignore_ascii_case(NAME)))
        .filter_map(|p| p.get(1)?.as_ref_id())
        .collect()
}

/// The shapes the file gives its parts, `named` being those it names as alternatives.
pub(crate) fn given(ex: &Exchange, named: &HashSet<u64>) -> Given {
    let mut given = Given::new();
    for (id, e) in &ex.entities {
        let Some(link) = e.record("SHAPE_DEFINITION_REPRESENTATION") else { continue };
        let refer = |i: usize| link.get(i).and_then(Param::as_ref_id);
        let (Some(definition), Some(rep)) = (refer(0).and_then(|shape| part(ex, shape)), refer(1)) else { continue };
        *given.entry(definition).or_default().entry(rep).or_insert(true) &= named.contains(id);
    }
    given
}

/// The parts the file gives alternative shapes of, in id order.
pub fn read(ex: &Exchange) -> Vec<Part> {
    let named = named(ex);
    if named.is_empty() {
        return Vec::new();
    }
    let given = given(ex, &named);
    let walk = Walk::new(ex, &given);
    let mut parts = Vec::new();
    for (definition, given) in given {
        let mut shapes = Vec::new();
        if (2..=MAX_SHAPES).contains(&given.len()) && given.values().any(|alternative| *alternative) {
            shapes = given.iter().map(|(rep, alternative)| walk.shape(*rep, *alternative)).collect::<Option<Vec<Shape>>>().unwrap_or_default();
            shapes.retain(|s| !s.items.is_empty());
        }
        if shapes.len() > 1 && shapes.iter().any(|s| s.alternative) {
            choose(&mut shapes);
            parts.push(Part { definition, shapes });
        }
    }
    if !walk.goes_on(0) {
        return Vec::new();
    }
    parts
}

/// Mark the shapes to read, and sort them best first: exact geometry stands before a mesh, and
/// the main shapes (a part may have several, which belong together) before the alternatives.
pub(crate) fn choose(shapes: &mut [Shape]) {
    let exact_main = shapes.iter().any(|s| !s.alternative && !s.tessellated);
    let exact = shapes.iter().any(|s| !s.tessellated);
    if exact_main || (!exact && shapes.iter().any(|s| !s.alternative)) {
        shapes.iter_mut().for_each(|s| s.used = !s.alternative);
    } else if let Some(best) = shapes.iter_mut().find(|s| s.tessellated != exact) {
        best.used = true;
    }
    shapes.sort_by_key(|s| (!s.used, s.tessellated, s.alternative));
}

/// The product definition whose shape `#id` is: a `PRODUCT_DEFINITION_SHAPE` of a
/// `PRODUCT_DEFINITION` (not of an occurrence). `None` for anything else.
fn part(ex: &Exchange, id: u64) -> Option<u64> {
    let definition = ex.get(id)?.record("PRODUCT_DEFINITION_SHAPE")?.get(2)?.as_ref_id()?;
    let d = ex.get(definition)?;
    (d.has("PRODUCT_DEFINITION") || d.has("PRODUCT_DEFINITION_WITH_ASSOCIATED_DOCUMENTS")).then_some(definition)
}

/// The file's representations, as a shape is followed through them.
pub(crate) struct Walk<'a> {
    ex: &'a Exchange,
    /// Plain relationships between representations, both ways.
    links: HashMap<u64, Vec<u64>>,
    /// The representations given as shapes of parts: a link from one to another joins two shapes,
    /// not one shape's representations.
    given: HashSet<u64>,
    /// Representations and items looked at so far ([`MAX_WORK`]).
    work: Cell<usize>,
}

impl<'a> Walk<'a> {
    pub(crate) fn new(ex: &'a Exchange, given: &Given) -> Self {
        let given = given.values().flat_map(|shapes| shapes.keys().copied()).collect();
        let mut links: HashMap<u64, Vec<u64>> = HashMap::new();
        for e in ex.entities.values().filter(|e| matches!(e.name(), "SHAPE_REPRESENTATION_RELATIONSHIP" | "REPRESENTATION_RELATIONSHIP")) {
            let refer = |i: usize| e.params().get(i).and_then(Param::as_ref_id);
            if let (false, Some(a), Some(b)) = (e.is_complex(), refer(2), refer(3)) {
                links.entry(a).or_default().push(b);
                links.entry(b).or_default().push(a);
            }
        }
        Self { ex, links, given, work: Cell::new(0) }
    }

    /// Count `n` more representations or items; whether there is work left.
    pub(crate) fn goes_on(&self, n: usize) -> bool {
        self.work.set(self.work.get().saturating_add(n));
        self.work.get() <= MAX_WORK
    }

    /// `roots` and the representations linked to them, but no other shape of a part. `None` for
    /// more than are followed.
    fn linked(&self, roots: &[u64]) -> Option<Vec<u64>> {
        let (mut out, mut seen) = (Vec::new(), HashSet::new());
        let mut queue = roots.to_vec();
        while let Some(rep) = queue.pop() {
            if !seen.insert(rep) {
                continue;
            }
            out.push(rep);
            let links = self.links.get(&rep).map(Vec::as_slice).unwrap_or_default();
            if out.len() > MAX_REPRESENTATIONS || !self.goes_on(1 + links.len()) {
                return None;
            }
            queue.extend(links.iter().filter(|r| !self.given.contains(r)));
        }
        Some(out)
    }

    /// The items the bodies of `representations` are read from, through mapped items too. `None`
    /// where these lead to more representations than are followed.
    fn items(&self, representations: Vec<u64>) -> Option<Vec<u64>> {
        let (mut out, mut listed) = (Vec::new(), HashSet::new());
        let mut seen: HashSet<u64> = representations.iter().copied().collect();
        let mut queue = representations;
        while let Some(rep) = queue.pop() {
            let items = self.ex.get(rep).and_then(topology::representation).map(|(items, _)| items).unwrap_or_default();
            if !self.goes_on(items.len()) {
                return None;
            }
            for item in items {
                let Some(e) = self.ex.get(item) else { continue };
                if topology::is_solid_item(e.name()) || tessellated::is_name(e.name()) {
                    out.extend(topology::items(self.ex, item).into_iter().filter(|i| listed.insert(*i)));
                } else if e.name() == "MAPPED_ITEM"
                    && let Some(map) = e.params().get(1).and_then(Param::as_ref_id).and_then(|map| self.ex.get(map))
                    && let Some(source) = map.params().get(1).and_then(Param::as_ref_id)
                    && !seen.contains(&source)
                {
                    queue.extend(self.linked(&[source])?.into_iter().filter(|r| seen.insert(*r)));
                    if seen.len() > MAX_REPRESENTATIONS {
                        return None;
                    }
                }
            }
        }
        Some(out)
    }

    /// The shape given by representation `rep`; `None` where not all of it was followed.
    pub(crate) fn shape(&self, rep: u64, alternative: bool) -> Option<Shape> {
        let e = self.ex.get(rep);
        // A complex representation keeps its name in the REPRESENTATION record.
        let name = e.and_then(|e| e.record("REPRESENTATION").unwrap_or(e.params()).first()).and_then(Param::as_str);
        let representations = self.linked(&[rep])?;
        let items = self.items(representations.clone())?;
        let tessellated = !items.iter().any(|item| self.ex.get(*item).is_some_and(|e| !tessellated::is_name(e.name())));
        Some(Shape { name: name.unwrap_or_default().trim().to_string(), alternative, tessellated, used: false, representations, items })
    }
}

#[cfg(test)]
#[path = "alternative_tests.rs"]
mod tests;
