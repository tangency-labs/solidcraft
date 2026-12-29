//! The parts a STEP file gives several shapes of (the CAx-IF practice for alternative shapes), and
//! which of them come in at each place of the part. scx keeps the shapes apart and never puts one in
//! the place of another ([`scx_step::ProductTree`]); which one stands for a part is chosen here: the
//! main shape, an exact alternative before a main shape of triangles only, and the next best one
//! where those give no body. A design keeps the shapes it holds ([`Kept`]).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use super::{M4, Slot, StepImport, StepNode, mat_mul, matrix_of, part_name, placement_inverse};

/// One shape of a part the file gives several shapes of, such as its exact solid and a mesh of it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartShape {
    /// The part's `PRODUCT_DEFINITION` (entity id): the same for each of its shapes.
    pub definition: u64,
    /// The part's name in the file.
    pub part: String,
    /// The shape's own name in the file (`LOD_1`); empty when it has none.
    pub name: String,
    /// It holds triangles only, no exact geometry.
    pub tessellated: bool,
    /// The part's bodies were read from it; `false`: it was left out.
    pub used: bool,
    /// The STEP items its bodies are read from.
    pub items: Vec<u64>,
}

/// Every node of the product tree `tree`, level by level.
pub(super) fn nodes(tree: &[StepNode]) -> Vec<&StepNode> {
    let mut out: Vec<&StepNode> = tree.iter().collect();
    let mut at = 0;
    while let Some(node) = out.get(at) {
        out.extend(&node.children);
        at += 1;
    }
    out
}

impl StepImport {
    /// Whether a design that kept the product tree `saved` of its import of the same file holds the
    /// parts the file gives several shapes of in other shapes than this import: a body for each
    /// shape, as before alternatives were read, or a mesh whose exact shape could not be read then.
    /// A tree from before [`StepNode::items`] does not say, and a design that kept no tree is older
    /// still, so both count as other shapes.
    pub fn chose_other_shapes_than(&self, saved: &[StepNode]) -> bool {
        if self.representations.is_empty() {
            return false;
        }
        let shown = shown(&self.representations);
        let held = |tree: &[StepNode]| -> Vec<Vec<u64>> {
            let mut held: Vec<Vec<u64>> = nodes(tree).iter().map(|n| n.items.iter().copied().filter(|item| shown.contains(item)).collect()).collect();
            held.iter_mut().for_each(|items| items.sort_unstable());
            held.retain(|items| !items.is_empty());
            held
        };
        !lists_items(saved) || held(saved) != held(&self.tree)
    }
}

/// The items of all of `shapes`.
fn shown(shapes: &[PartShape]) -> BTreeSet<u64> {
    shapes.iter().flat_map(|s| s.items.iter().copied()).collect()
}

/// Whether the saved tree `saved` says which item each of its bodies was read from.
pub(super) fn lists_items(saved: &[StepNode]) -> bool {
    !saved.is_empty() && nodes(saved).iter().all(|n| n.items.len() == n.bodies.len())
}

/// The shapes a design holds its import's parts in, where a new import would choose others: the
/// items by the name of the part they are at.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize)]
pub(super) struct Kept {
    /// The items it holds, of the parts with several shapes.
    held: BTreeSet<(String, u64)>,
    /// Those it does not hold though the reading that made it gives them.
    out: BTreeSet<(String, u64)>,
}

impl Kept {
    /// What the design with the product tree `saved` holds of `shapes`; `then`: the tree the version
    /// that made it reads from the file, for a design from before alternatives were known.
    pub(super) fn new(shapes: &[PartShape], saved: &[StepNode], then: &[StepNode]) -> Kept {
        let shown = shown(shapes);
        let of = |tree: &[StepNode]| -> BTreeSet<(String, u64)> {
            let at = |n: &StepNode| n.items.iter().filter(|i| shown.contains(i)).map(|i| (n.name.clone(), *i)).collect::<Vec<_>>();
            nodes(tree).into_iter().flat_map(at).collect()
        };
        let held = of(saved);
        let out = of(then).difference(&held).cloned().collect();
        Kept { held, out }
    }

    /// Whether the reading that made the design gives bodies it does not hold.
    pub(super) fn leaves_out(&self) -> bool {
        !self.out.is_empty()
    }

    /// Whether item `item` at a part called `part` is one of those.
    pub(super) fn is_out(&self, part: &str, item: u64) -> bool {
        self.out.contains(&(part.to_string(), item))
    }
}

/// A body or mesh of a shape, at one place.
struct Place {
    item: u64,
    instance: usize,
    /// Its shape: the part and the representation the file gives it by.
    shape: (usize, u64),
    /// The mapped items it is reached through, outermost first.
    mapped_by: Vec<u64>,
    mesh: bool,
    m: M4,
}

/// One shape of a part with several.
struct Shape {
    root: u64,
    name: String,
    alternative: bool,
    tessellated: bool,
    /// It stands for the part, if it gives a body.
    used: bool,
    items: Vec<u64>,
}

/// The shapes of the file's parts, and every place of a body of one.
pub(super) struct Shapes<'a> {
    products: &'a scx_step::ProductTree,
    places: Vec<Place>,
    /// The places of each item.
    of_item: HashMap<u64, Vec<usize>>,
    /// The parts with alternatives (indices into the products' parts), each one's best shape first.
    parts: BTreeMap<usize, Vec<Shape>>,
}

impl<'a> Shapes<'a> {
    /// `None` for a file that names no alternatives. `pieces`: the items of each surface model read as
    /// several bodies; `is_mesh`: whether an item is a mesh that is a body of its own.
    pub(super) fn read(products: &'a scx_step::ProductTree, pieces: &HashMap<u64, Vec<u64>>, is_mesh: impl Fn(u64) -> bool) -> Option<Shapes<'a>> {
        if !products.shapes.iter().any(|s| s.alternative) {
            return None;
        }
        let shape = |at: usize| products.shapes.get(at).map(|s| (s.part, s.root));
        let mut places = Vec::new();
        for p in products.placed.iter().chain(&products.alternatives) {
            // One the file does not place is said where the import places it.
            let (Some(shape), Some(at)) = (shape(p.shape), p.world.placed()) else { continue };
            let one = [p.body];
            for item in pieces.get(&p.body).map_or(&one[..], Vec::as_slice) {
                places.push(Place { item: *item, instance: p.instance, shape, mapped_by: p.mapped_by.clone(), mesh: false, m: matrix_of(at) });
            }
        }
        for p in products.meshes.iter().filter(|p| !p.construction && is_mesh(p.mesh)) {
            let (Some(shape), Some(at)) = (shape(p.shape), p.world.placed()) else { continue };
            places.push(Place { item: p.mesh, instance: p.instance, shape, mapped_by: p.mapped_by.clone(), mesh: true, m: matrix_of(at) });
        }
        let with_alternatives: BTreeSet<usize> = products.shapes.iter().filter(|s| s.alternative).map(|s| s.part).collect();
        let mut parts: BTreeMap<usize, Vec<Shape>> = BTreeMap::new();
        for s in products.shapes.iter().filter(|s| with_alternatives.contains(&s.part)) {
            let shapes = parts.entry(s.part).or_default();
            if !shapes.iter().any(|g| g.root == s.root) {
                let name = products.shapes.iter().find(|o| (o.part, o.representation) == (s.part, s.root)).unwrap_or(s).name.trim().to_string();
                shapes.push(Shape { root: s.root, name, alternative: s.alternative, tessellated: true, used: false, items: Vec::new() });
            }
        }
        let mut of_item: HashMap<u64, Vec<usize>> = HashMap::new();
        for (at, p) in places.iter().enumerate() {
            of_item.entry(p.item).or_default().push(at);
            if let Some(s) = parts.get_mut(&p.shape.0).and_then(|shapes| shapes.iter_mut().find(|s| s.root == p.shape.1)) {
                s.tessellated &= p.mesh;
                if !s.items.contains(&p.item) {
                    s.items.push(p.item);
                }
            }
        }
        for shapes in parts.values_mut() {
            shapes.retain(|s| !s.items.is_empty());
            choose(shapes);
        }
        parts.retain(|_, shapes| shapes.len() > 1 && shapes.iter().any(|s| s.alternative));
        Some(Shapes { products, places, of_item, parts })
    }

    /// The items of every shape of the parts with alternatives.
    pub(super) fn items(&self) -> impl Iterator<Item = u64> {
        self.parts.values().flatten().flat_map(|s| s.items.iter().copied())
    }

    fn part_of(&self, instance: usize) -> Option<usize> {
        self.products.instances.get(instance).map(|i| i.part)
    }

    /// The places at `instance` of its part's shape `root`.
    fn at(&self, instance: usize, root: u64) -> impl Iterator<Item = &Place> {
        self.places.iter().filter(move |p| p.instance == instance && p.shape.1 == root)
    }

    /// The place `p` copies of another part's own shape: the same item there, reached through the
    /// inner ones of `p`'s mapped items.
    fn copied(&self, p: &Place) -> Option<&Place> {
        self.of_item
            .get(&p.item)
            .into_iter()
            .flatten()
            .filter_map(|at| self.places.get(*at))
            .filter(|q| q.instance != p.instance && q.mapped_by.len() < p.mapped_by.len() && p.mapped_by.ends_with(&q.mapped_by))
            .max_by_key(|q| q.mapped_by.len())
    }

    fn slot(&self, p: &Place) -> Slot {
        let mut shapes = vec![p.shape];
        if !p.mapped_by.is_empty() {
            shapes.extend(self.copied(p).map(|q| q.shape));
        }
        Slot { item: p.item, instance: Some(p.instance), m: p.m, shapes }
    }

    /// The import's `slots`, those of the main shapes, as the shapes chosen at each place give them.
    /// `template`: an instance whose bodies are only there to be copied by others; `gives`: whether an
    /// item gives a body; `kept`: the shapes a design holds.
    pub(super) fn choose(&self, slots: Vec<Slot>, template: impl Fn(usize) -> bool, gives: impl Fn(u64) -> bool, kept: Option<&Kept>) -> Vec<Slot> {
        // The main shape's meshes are placed here: another part can have one as its alternative.
        let placed: HashSet<u64> = self.places.iter().filter(|p| p.mesh).map(|p| p.item).collect();
        let mut order: Vec<u64> = Vec::new();
        for s in &slots {
            if placed.contains(&s.item) && !order.contains(&s.item) {
                order.push(s.item);
            }
        }
        order.extend(placed.iter().copied().filter(|m| !slots.iter().any(|s| s.item == *m)).collect::<BTreeSet<u64>>());
        let mut out: Vec<Slot> = slots.into_iter().filter(|s| !placed.contains(&s.item)).collect();
        for s in &mut out {
            let Some(i) = s.instance else { continue };
            let same = |p: &&Place| p.item == s.item && p.instance == i && p.m == s.m;
            if let Some(p) = self.of_item.get(&s.item).into_iter().flatten().filter_map(|at| self.places.get(*at)).find(same) {
                s.shapes = self.slot(p).shapes;
            }
        }
        let main = |p: &Place| self.products.shapes.iter().any(|s| (s.part, s.root) == p.shape && !s.alternative);
        for item in order {
            let of = self.of_item.get(&item).into_iter().flatten().filter_map(|at| self.places.get(*at));
            let mut seen = HashSet::new();
            let of = of.filter(|p| p.mesh && main(p) && !template(p.instance) && seen.insert((p.instance, bits(&p.m))));
            out.extend(of.map(|p| self.slot(p)));
        }
        let mut added = Vec::new();
        for i in (0..self.products.instances.len()).filter(|i| !template(*i)) {
            let shapes = self.part_of(i).and_then(|part| self.parts.get(&part)).map(Vec::as_slice).unwrap_or_default();
            let mut used: Vec<u64> = shapes.iter().filter(|s| s.used).map(|s| s.root).collect();
            if let (Some(kept), Some(part)) = (kept, self.part_of(i).and_then(|p| self.products.parts.get(p))) {
                let name = part_name(part);
                let holds = |s: &Shape| s.items.iter().any(|item| kept.held.contains(&(name.clone(), *item)));
                // The main shapes belong together.
                let with_main = shapes.iter().any(|s| s.used && holds(s));
                let held: Vec<u64> = shapes.iter().filter(|s| holds(s) || (with_main && s.used)).map(|s| s.root).collect();
                if !held.is_empty() {
                    used = held;
                }
            }
            if !shapes.is_empty() {
                let is_used = |s: &Slot| s.shapes.first().is_none_or(|(_, root)| used.contains(root) || !shapes.iter().any(|s| s.root == *root));
                out.retain(|s| s.instance != Some(i) || is_used(s));
                for root in shapes.iter().filter(|s| s.alternative && used.contains(&s.root)).map(|s| s.root) {
                    self.bring_in(i, root, &mut added);
                }
            }
            let own = |s: &&Slot| s.instance == Some(i);
            let stand_ins = self.of_copied_parts(out.iter().chain(&added).filter(own), &gives);
            added.extend(stand_ins);
            if out.iter().chain(&added).filter(own).any(|s| gives(s.item)) {
                continue;
            }
            // The next best shape that gives a body, where none in use does.
            let next = shapes.iter().filter(|s| !used.contains(&s.root)).find(|s| self.at(i, s.root).any(|p| gives(p.item)));
            if let Some(next) = next {
                self.bring_in(i, next.root, &mut added);
            }
        }
        out.extend(added);
        out
    }

    /// Add the bodies of the shape `root` at `instance`, each place once.
    fn bring_in(&self, instance: usize, root: u64, slots: &mut Vec<Slot>) {
        let mut seen = HashSet::new();
        slots.extend(self.at(instance, root).filter(|p| seen.insert((p.item, bits(&p.m)))).map(|p| self.slot(p)));
    }

    /// What stands in for the bodies of `slots` that are copies of another part's shape and cannot be
    /// read: that part's next best shape that gives a body, where the copy is. None for a part one of
    /// whose main shapes gives a body: it is at the part's own place.
    fn of_copied_parts<'s>(&self, slots: impl Iterator<Item = &'s Slot>, gives: &impl Fn(u64) -> bool) -> Vec<Slot> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for s in slots.filter(|s| !gives(s.item)) {
            let same = |p: &&Place| Some(p.instance) == s.instance && p.m == s.m;
            let at = self.of_item.get(&s.item).into_iter().flatten().filter_map(|at| self.places.get(*at)).find(same);
            let Some(q) = at.and_then(|p| self.copied(p)) else { continue };
            let Some(shapes) = self.part_of(q.instance).and_then(|part| self.parts.get(&part)) else { continue };
            let works = |shape: &&Shape| self.at(q.instance, shape.root).any(|p| gives(p.item));
            if shapes.iter().filter(|s| s.used).any(|s| works(&s)) {
                continue;
            }
            let Some(next) = shapes.iter().filter(|s| !s.used).find(works) else { continue };
            // From the part's own place to the copy's.
            let to = mat_mul(&s.m, &placement_inverse(&q.m));
            if seen.insert((q.instance, bits(&to))) {
                let copies =
                    self.at(q.instance, next.root).map(|p| Slot { item: p.item, instance: s.instance, m: mat_mul(&to, &p.m), shapes: vec![p.shape] });
                out.extend(copies);
            }
        }
        out
    }

    /// The shapes of each part with alternatives, and which of them `came` in (each as the part and the
    /// representation the file gives it by). `selected`: only the parts one came in of.
    pub(super) fn listed(&self, came: &HashSet<(usize, u64)>, selected: bool) -> Vec<PartShape> {
        let mut out = Vec::new();
        for (at, shapes) in &self.parts {
            let Some(part) = self.products.parts.get(*at) else { continue };
            if selected && !shapes.iter().any(|s| came.contains(&(*at, s.root))) {
                continue;
            }
            out.extend(shapes.iter().map(|s| PartShape {
                definition: part.definition,
                part: part_name(part),
                name: s.name.clone(),
                tessellated: s.tessellated,
                used: came.contains(&(*at, s.root)),
                items: s.items.clone(),
            }));
        }
        out
    }

    /// The parts that came in as an exact shape though the file calls a mesh the main one.
    pub(super) fn exact_for_a_mesh(&self, came: &HashSet<(usize, u64)>) -> Vec<String> {
        let exact = |(at, shapes): &(&usize, &Vec<Shape>)| {
            shapes.iter().any(|s| s.alternative && !s.tessellated && came.contains(&(**at, s.root)))
                && shapes.iter().any(|s| !s.alternative && s.tessellated && !came.contains(&(**at, s.root)))
        };
        self.parts.iter().filter(exact).filter_map(|(at, _)| self.products.parts.get(*at)).map(part_name).collect()
    }
}

/// Mark the shapes to read, and sort them best first: exact geometry stands before a mesh, and the
/// main shapes (a part may have several, which belong together) before the alternatives.
fn choose(shapes: &mut [Shape]) {
    let exact_main = shapes.iter().any(|s| !s.alternative && !s.tessellated);
    let exact = shapes.iter().any(|s| !s.tessellated);
    if exact_main || (!exact && shapes.iter().any(|s| !s.alternative)) {
        shapes.iter_mut().for_each(|s| s.used = !s.alternative);
    } else if let Some(best) = shapes.iter_mut().find(|s| s.tessellated != exact) {
        best.used = true;
    }
    shapes.sort_by_key(|s| (!s.used, s.tessellated, s.alternative));
}

fn bits(m: &M4) -> [[u64; 4]; 4] {
    m.map(|c| c.map(f64::to_bits))
}
