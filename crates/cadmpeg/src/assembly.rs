//! A CADIR document's product structure as an import's product tree: each occurrence a node
//! placed in its parent, and each body of the definition an occurrence uses (and each mesh that is
//! the definition's own geometry) placed where that occurrence puts it, as SolidCraft's STEP reader places an assembly's bodies (one body per
//! placed use, in world coordinates; each node's transform relative to its parent).
//!
//! A part used twice is two bodies, at its two placements: the second a copy of the first
//! ([`RecordBody::copy_of`]), so the design knows them as one part and the record is kept once. A body no occurrence reaches stays where
//! it is, under a root named after the file. An occurrence that mirrors or scales is left out with
//! the reason, as a body whose own placement does is ([`solidcore_cadir::read_bodies`]), and so are the bodies
//! of its part and of everything under it: they do not come in where the file defines them.
//!
//! A part in another file (a Creo assembly's components) is read from that file where the import
//! can ([`crate::creo::Externals`]): its bodies are placed where the occurrence puts it, and its
//! own tree hangs under the occurrence's node. Each file is read once over the whole import, and
//! its later placements are copies, whichever assemblies place it.

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::transform::Transform;
use solidcraft_kernel::{IMPORT_MAX_BODIES, IMPORT_MAX_DEPTH, IMPORT_MAX_VISITS, RecordBody, StepNode};

use crate::validation::Origin;

type M4 = [[f64; 4]; 4];

const IDENTITY: M4 = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

/// One body as read, before it is placed: its CADIR body (or, for a mesh that is a definition's
/// own geometry, its tessellation) and its record, placed by the body's own placement alone.
pub(crate) struct Unplaced {
    pub body: String,
    pub record: RecordBody,
}

/// The bodies and product tree of `ir`'s occurrences, from `read` (each body as read), with what
/// could not be placed in `warnings`. `product` names the root that holds the bodies no
/// occurrence reaches.
pub(crate) fn placed(
    ir: &CadIr,
    product: &str,
    read: Vec<Unplaced>,
    layers: &crate::records::HiddenLayers,
    externals: Option<&crate::creo::Externals>,
    warnings: &mut Vec<String>,
) -> (Vec<RecordBody>, Vec<StepNode>, Vec<Origin>) {
    // A root definition the file names (a STEP assembly's top product) is a node of its own, as
    // an occurrence of it at no placement would be; an unnamed one is the file itself, and its
    // occurrences are the top of the tree.
    let named_roots: Vec<Occurrence> = ir
        .model
        .product_definitions
        .iter()
        .filter(|d| d.is_root() && !d.is_document_root())
        .filter_map(|d| Some(Occurrence::new(OccurrenceId::try_from(format!("{}:root", d.id)).ok()?, d.id.clone(), None)))
        .collect();
    let mut walk = Walk {
        definitions: ir.model.product_definitions.iter().map(|d| (d.id.as_str(), d)).collect(),
        children: HashMap::new(),
        meshes: HashMap::new(),
        by_body: HashMap::new(),
        read: &read,
        bodies: Vec::new(),
        origins: Vec::new(),
        sources: Vec::new(),
        first: HashMap::new(),
        grafted: HashMap::new(),
        said: HashSet::new(),
        externals,
        layers,
        visits: 0,
        level: 0,
        full: false,
        named_copies: ir.native.namespace("fcstd").is_some(),
        warnings,
    };
    for (i, u) in read.iter().enumerate() {
        walk.by_body.entry(u.body.as_str()).or_default().push(i);
    }
    for t in &ir.model.tessellations {
        if let cadmpeg_ir::tessellation::Meshed::Definition { definition, .. } = &t.of {
            walk.meshes.entry(definition.as_str()).or_default().push(t.id.as_str());
        }
    }
    // A definition lists the occurrences it places, in their order; the root definitions' are
    // the top of the tree.
    let occurrences: HashMap<&str, &Occurrence> = ir.model.occurrences.iter().map(|o| (o.id.as_str(), o)).collect();
    let mut roots = Vec::new();
    for d in &ir.model.product_definitions {
        let placed: Vec<&Occurrence> = d.occurrences.iter().filter_map(|o| occurrences.get(o.as_str()).copied()).collect();
        match named_roots.iter().find(|o| o.prototype == d.id) {
            Some(root) => roots.push(root),
            None if d.is_root() => roots.extend(placed.iter().copied()),
            None => {}
        }
        walk.children.insert(d.id.as_str(), placed);
    }
    let reached = reached(&roots, &walk.children, &walk.definitions, &walk.meshes);
    // Bodies no occurrence reaches stay where they are, under a root named after the file. Those
    // of an occurrence left out (and of everything under it) stay out, as its warning says.
    let loose: Vec<usize> = (0..read.len()).filter(|&i| read.get(i).is_some_and(|u| !reached.contains(u.body.as_str()))).collect();
    let mut tree: Vec<StepNode> = Vec::with_capacity(roots.len() + 1);
    walk.level = externals.map_or(0, |e| e.level(roots.len() + usize::from(!loose.is_empty())));
    if walk.fits(0) {
        for o in roots {
            let mut stack = Vec::new();
            tree.push(walk.node(o, &Transform::identity(), &[], false, 0, &mut stack));
        }
    }
    if !loose.is_empty() && walk.level < IMPORT_MAX_DEPTH {
        let mut node = StepNode {
            name: product.to_string(),
            occurrence: None,
            transform: IDENTITY,
            metadata: Default::default(),
            bodies: Vec::new(),
            items: Vec::new(),
            left_out: Vec::new(),
            children: Vec::new(),
        };
        for i in loose {
            let Some(u) = read.get(i) else { continue };
            if !walk.room() {
                break;
            }
            node.bodies.push(walk.bodies.len());
            walk.bodies.push(RecordBody { path: vec![product.to_string()], ..u.record.clone() });
            walk.origins.push(Origin { body: u.body.clone(), world: IDENTITY });
            walk.source(i);
        }
        tree.push(node);
    }
    if let Some(externals) = externals {
        externals.set_sources(walk.sources);
    }
    (walk.bodies, tree, walk.origins)
}

/// The bodies of the parts every occurrence under `roots` uses (through `children`), whether or
/// not it could be placed: each occurrence once, so a cycle ends.
fn reached<'a>(
    roots: &[&'a Occurrence],
    children: &HashMap<&'a str, Vec<&'a Occurrence>>,
    definitions: &HashMap<&'a str, &'a ProductDefinition>,
    meshes: &HashMap<&'a str, Vec<&'a str>>,
) -> HashSet<&'a str> {
    let (mut seen, mut bodies) = (HashSet::new(), HashSet::new());
    let mut stack: Vec<&Occurrence> = roots.to_vec();
    while let Some(o) = stack.pop() {
        if !seen.insert(o.id.as_str()) {
            continue;
        }
        if let Some(d) = definitions.get(o.prototype.as_str()).copied() {
            bodies.extend(d.bodies.iter().map(|b| b.as_str()));
        }
        bodies.extend(meshes.get(o.prototype.as_str()).into_iter().flatten().copied());
        stack.extend(children.get(o.prototype.as_str()).into_iter().flatten().copied());
    }
    bodies
}

struct Walk<'a, 'w> {
    definitions: HashMap<&'a str, &'a ProductDefinition>,
    /// Each definition's occurrences, in their order: an occurrence's children are its part's.
    children: HashMap<&'a str, Vec<&'a Occurrence>>,
    /// Each definition's meshes that are its own geometry (tessellation ids).
    meshes: HashMap<&'a str, Vec<&'a str>>,
    /// The read bodies (indices into `read`) of each CADIR body.
    by_body: HashMap<&'a str, Vec<usize>>,
    read: &'a [Unplaced],
    bodies: Vec<RecordBody>,
    /// Where each of `bodies` came from: its neutral-model body and its occurrence's placement.
    origins: Vec<Origin>,
    /// The part each of `bodies` is over a whole Creo import; empty for other formats.
    sources: Vec<crate::creo::Source>,
    /// What the file's hidden layers hide.
    layers: &'a crate::records::HiddenLayers,
    /// The read bodies some occurrence placed, each with the body its first placement is: later
    /// placements are copies of that one.
    first: HashMap<usize, usize>,
    /// The same for the bodies of parts read from other files, by the part's file and its index
    /// there: a part two subassemblies place is one part here.
    grafted: HashMap<crate::creo::Source, usize>,
    /// The warnings taken from those files: a part's are said once, not once per subassembly.
    said: HashSet<String>,
    /// Where parts in other files are read from, when they can be.
    externals: Option<&'a crate::creo::Externals>,
    visits: usize,
    /// How many products are above this file's own in the import's tree.
    level: usize,
    /// The body limit was reached and said so.
    full: bool,
    /// The file's occurrences have names people gave them ([`crate::copy_names`]), which the
    /// design shows; other formats' are numbered after their part.
    named_copies: bool,
    warnings: &'w mut Vec<String>,
}

impl Walk<'_, '_> {
    /// Whether another body fits under the import's limit; says so once when not.
    fn room(&mut self) -> bool {
        if self.bodies.len() < IMPORT_MAX_BODIES {
            return true;
        }
        if !self.full {
            self.full = true;
            self.warnings.push(format!("more than {IMPORT_MAX_BODIES} bodies: the rest are left out"));
        }
        false
    }

    /// Whether a product `depth` levels below this file's own fits the levels an import's tree
    /// takes; says so when not.
    fn fits(&mut self, depth: usize) -> bool {
        if self.level + depth < IMPORT_MAX_DEPTH {
            return true;
        }
        let why = match self.externals {
            Some(externals) => externals.too_deep(),
            None => "assembly nested too deeply: some components were left out".into(),
        };
        if self.said.insert(why.clone()) {
            self.warnings.push(why);
        }
        false
    }

    /// Whether `n` more component instances fit under the import's limit; says so once when not.
    fn visit(&mut self, n: usize) -> bool {
        let before = self.visits;
        self.visits = before.saturating_add(n);
        if self.visits <= IMPORT_MAX_VISITS {
            return true;
        }
        if before <= IMPORT_MAX_VISITS {
            self.warnings.push(format!("more than {IMPORT_MAX_VISITS} component instances: the rest are left out"));
        }
        false
    }

    /// The body just placed is this file's own read body `i`.
    fn source(&mut self, i: usize) {
        if let Some(externals) = self.externals {
            self.sources.push((externals.key().to_string(), i));
        }
    }

    /// The node of occurrence `o` under a parent placed by `parent` (`path`: the products above),
    /// its bodies placed in world coordinates, and its children's nodes.
    fn node(&mut self, o: &Occurrence, parent: &Transform, path: &[String], hidden: bool, depth: usize, stack: &mut Vec<String>) -> StepNode {
        // A definition in a file that was not read has no bodies to place.
        let stored = self.definitions.get(o.prototype.as_str()).copied();
        let external = stored.is_some_and(|d| matches!(d.storage, Storage::External(_)));
        let definition = stored.filter(|_| !external);
        let name = definition.map_or_else(|| o.name.as_deref().unwrap_or_default().trim().to_string(), product_name);
        let given = o.name.as_deref().map(str::trim).filter(|n| !n.is_empty());
        let shown = given.filter(|_| self.named_copies).and_then(crate::copy_names::shown_name);
        let instance = if self.named_copies { shown.clone() } else { given.map(str::to_string) };
        let mut node = StepNode {
            name: name.clone(),
            occurrence: shown,
            transform: IDENTITY,
            metadata: Default::default(),
            bodies: Vec::new(),
            items: Vec::new(),
            left_out: Vec::new(),
            children: Vec::new(),
        };
        let label = if name.is_empty() { o.id.as_str().to_string() } else { name.clone() };
        if stack.iter().any(|s| s == o.id.as_str()) {
            self.warnings.push("assembly recursive: some components were left out".into());
            return node;
        }
        if !self.visit(1) {
            return node;
        }
        let local = match local(o) {
            Ok(t) => t,
            Err(why) => {
                self.warnings.push(format!("{label}: not imported: {why}"));
                return node;
            }
        };
        let Ok(world) = parent.compose(local) else {
            self.warnings.push(format!("{label}: not imported: its placement in the assembly is not finite"));
            return node;
        };
        node.transform = column_major(&local);
        // Hidden by the file: the occurrence itself, or a hidden layer it or its part is on.
        let on_hidden_layer = self.layers.occurrences.contains(o.id.as_str()) || self.layers.definitions.contains(o.prototype.as_str());
        let hidden = hidden || o.visible == Some(false) || on_hidden_layer;
        let mut path = path.to_vec();
        path.push(name.clone());
        match definition {
            Some(d) => {
                let world = column_major(&world);
                let meshes = self.meshes.get(d.id.as_str()).cloned().unwrap_or_default();
                for body in d.bodies.iter().map(|b| b.as_str()).chain(meshes) {
                    let indices = self.by_body.get(body).cloned().unwrap_or_default();
                    for i in indices {
                        let Some(u) = self.read.get(i) else { continue };
                        if !self.room() {
                            break;
                        }
                        let at = self.bodies.len();
                        node.bodies.push(at);
                        let placement = solidcraft_doc::mat_mul(&world, &u.record.placement.unwrap_or(IDENTITY));
                        // The part's first placement keeps the record; each later one is a copy
                        // of it, so the design knows them as one part placed again, and holds none
                        // of its geometry (no record, faces or triangles), not even for a moment.
                        let part = match self.first.get(&i) {
                            Some(&original) => RecordBody {
                                name: u.record.name.clone(),
                                path: Vec::new(),
                                instance: None,
                                color: u.record.color,
                                paint: u.record.paint.clone(),
                                hidden: u.record.hidden,
                                placement: None,
                                brep: None,
                                face_origin: Vec::new(),
                                mesh: None,
                                copy_of: Some(original),
                                sheet: u.record.sheet,
                                unchecked_faces: Vec::new(),
                                own_form: None,
                            },
                            None => {
                                self.first.insert(i, at);
                                u.record.clone()
                            }
                        };
                        let placed = RecordBody {
                            name: if u.record.name.is_empty() { name.clone() } else { u.record.name.clone() },
                            path: path.clone(),
                            instance: instance.clone(),
                            hidden: hidden || u.record.hidden,
                            placement: (placement != IDENTITY).then_some(placement),
                            ..part
                        };
                        self.bodies.push(placed);
                        self.origins.push(Origin { body: u.body.clone(), world });
                        self.source(i);
                    }
                }
            }
            None if external => match (self.externals, stored) {
                (Some(externals), Some(d)) => match externals.read(d, self.level + depth) {
                    // The file's own components count as this file's do: a few files that place
                    // each other twice a level can stand for more of them than memory holds.
                    Ok(child) => {
                        if self.visit(child.nodes) {
                            self.graft(&mut node, &child, &column_major(&world), &path, hidden, o);
                        }
                    }
                    Err(why) => self.warnings.push(format!("{label}: not imported: {why}")),
                },
                _ => self.warnings.push(format!("{label}: not imported: it is a part in another file")),
            },
            None => self.warnings.push(format!("{label}: not imported: the file does not say which part it is")),
        }
        stack.push(o.id.as_str().to_string());
        let children = self.children.get(o.prototype.as_str()).cloned().unwrap_or_default();
        let deeper = children.is_empty() || self.fits(depth + 1);
        for c in children.into_iter().filter(|_| deeper) {
            let child = self.node(c, &world, &path, hidden, depth + 1, stack);
            node.children.push(child);
        }
        stack.pop();
        node
    }
}

impl Walk<'_, '_> {
    /// Place `file`, a part or assembly read from another file, where occurrence `o` puts it
    /// (`world`), under `node`: each body placed in world coordinates (a part's first placement
    /// keeps the records, later ones are copies), and the file's tree under the node, its bodies
    /// numbered as placed here.
    fn graft(&mut self, node: &mut StepNode, file: &crate::creo::ReadFile, world: &M4, path: &[String], hidden: bool, o: &Occurrence) {
        let child = &file.records;
        let instance = o.name.as_deref().map(str::trim).filter(|n| !n.is_empty()).map(str::to_string);
        let single = child.tree.len() == 1;
        for w in &child.warnings {
            if self.said.insert(w.clone()) {
                self.warnings.push(w.clone());
            }
        }
        let mut at: HashMap<usize, usize> = HashMap::new();
        for (j, (b, source)) in child.bodies.iter().zip(&file.sources).enumerate() {
            if !self.room() {
                break;
            }
            let placement = solidcraft_doc::mat_mul(world, &b.placement.unwrap_or(IDENTITY));
            let part = match self.grafted.get(source) {
                Some(&first) => {
                    RecordBody { brep: None, face_origin: Vec::new(), mesh: None, copy_of: Some(first), unchecked_faces: Vec::new(), ..b.clone() }
                }
                // A copy whose original did not fit is left out with it.
                None if b.copy_of.is_some() => continue,
                None => {
                    self.grafted.insert(source.clone(), self.bodies.len());
                    b.clone()
                }
            };
            // The file's own root is this node: its name is not repeated in the path.
            let below = b.path.iter().skip(usize::from(single)).cloned();
            let placed = RecordBody {
                name: if b.name.is_empty() { node.name.clone() } else { b.name.clone() },
                path: path.iter().cloned().chain(below).collect(),
                instance: b.instance.clone().or_else(|| instance.clone()),
                hidden: hidden || b.hidden,
                placement: (placement != IDENTITY).then_some(placement),
                ..part
            };
            at.insert(j, self.bodies.len());
            self.bodies.push(placed);
            // No body of this file's model: the file's own figures were checked when it was read.
            self.origins.push(Origin { body: String::new(), world: *world });
            self.sources.push(source.clone());
        }
        let renumber = |n: &StepNode| renumbered(n, &at);
        match child.tree.as_slice() {
            [root] => {
                let root = renumber(root);
                node.bodies.extend(root.bodies);
                node.children.extend(root.children);
            }
            roots => node.children.extend(roots.iter().map(renumber)),
        }
    }
}

/// `n` and the nodes under it with their bodies numbered by `at` (a body not in it left out).
fn renumbered(n: &StepNode, at: &HashMap<usize, usize>) -> StepNode {
    let (bodies, items): (Vec<usize>, Vec<u64>) =
        n.bodies.iter().enumerate().filter_map(|(k, b)| Some((*at.get(b)?, n.items.get(k).copied().unwrap_or_default()))).unzip();
    StepNode {
        bodies,
        items: if n.items.is_empty() { Vec::new() } else { items },
        children: n.children.iter().map(|c| renumbered(c, at)).collect(),
        ..n.clone()
    }
}

/// A definition's name: its label, else its name in the file, else its part number.
fn product_name(d: &ProductDefinition) -> String {
    // Trimmed, as SolidCraft's STEP reader trims a product's name ("Guma NR 60ShA černá " is
    // "Guma NR 60ShA černá").
    [&d.label, &d.source_name, &d.part_number].into_iter().flatten().map(|n| n.trim()).find(|n| !n.is_empty()).unwrap_or_default().to_string()
}

/// Occurrence `o`'s placement in its parent (none stated is none), when rigid: one that scales or
/// mirrors is refused.
fn local(o: &Occurrence) -> Result<Transform, &'static str> {
    let t = o.transform.unwrap_or_else(Transform::identity);
    if !t.is_proper_rigid() {
        return Err("not supported yet: a component placement that mirrors or scales");
    }
    Ok(t)
}

/// `t` as SolidCraft's column-major 4 × 4.
pub(crate) fn column_major(t: &Transform) -> M4 {
    let r = t.rows();
    let mut m = IDENTITY;
    for (c, col) in m.iter_mut().enumerate() {
        for (row, v) in col.iter_mut().enumerate() {
            *v = r.get(row).and_then(|x| x.get(c)).copied().unwrap_or(0.0);
        }
    }
    m
}
