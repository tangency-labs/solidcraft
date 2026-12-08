//! A CADIR document's product structure as an import's product tree: each occurrence a node
//! placed in its parent, and each body of the definition an occurrence uses placed where that
//! occurrence puts it, as SolidCraft's STEP reader places an assembly's bodies (one body per
//! placed use, in world coordinates; each node's transform relative to its parent).
//!
//! A part used twice is two bodies, at its two placements: the second a copy of the first
//! ([`RecordBody::copy_of`]), so the design knows them as one part and the record is kept once. A body no occurrence reaches stays where
//! it is, under a root named after the file. An occurrence that mirrors or scales is left out with
//! the reason, as a body whose own placement does is ([`solidcore_cadir::read_bodies`]), and so are the bodies
//! of its part and of everything under it: they do not come in where the file defines them.

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::transform::Transform;
use solidcraft_kernel::{IMPORT_MAX_BODIES, IMPORT_MAX_DEPTH, IMPORT_MAX_VISITS, RecordBody, StepNode};

use crate::validation::Origin;

type M4 = [[f64; 4]; 4];

const IDENTITY: M4 = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

/// One body as read, before it is placed: its CADIR body and its record, placed by the body's own
/// placement alone.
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
    warnings: &mut Vec<String>,
) -> (Vec<RecordBody>, Vec<StepNode>, Vec<Origin>) {
    // What each definition holds: its bodies, then its meshes (a mesh of a definition is read
    // as a part keyed by the mesh's id, [`crate::records`]).
    let mut members: HashMap<&str, Vec<&str>> = HashMap::new();
    for d in &ir.model.product_definitions {
        members.entry(d.id.as_str()).or_default().extend(d.bodies.iter().map(|b| b.as_str()));
    }
    for t in &ir.model.tessellations {
        use cadmpeg_ir::tessellation::Meshed;
        if let Meshed::Definition { definition, .. } | Meshed::Display { definition } = &t.of {
            members.entry(definition.as_str()).or_default().push(t.id.as_str());
        }
    }
    let mut walk = Walk {
        definitions: ir.model.product_definitions.iter().map(|d| (d.id.as_str(), d)).collect(),
        members,
        children: HashMap::new(),
        by_body: HashMap::new(),
        read: &read,
        bodies: Vec::new(),
        origins: Vec::new(),
        first: HashMap::new(),
        layers,
        visits: 0,
        full: false,
        warnings,
    };
    for (i, u) in read.iter().enumerate() {
        walk.by_body.entry(u.body.as_str()).or_default().push(i);
    }
    // A definition lists the occurrences it owns, in their order: the root definition's are the
    // tree's roots, and the occurrences an occurrence's part owns are its children. An occurrence
    // no definition lists is a root too, after those.
    //
    // A root definition that is a product of the file (one with a name: a STEP file's one top
    // product) is placed once, where the file is, as the occurrence that placed it did before
    // CADIR 11 made it the root; a root the reader made for the document (no name) is not a node.
    let products: Vec<Occurrence> = ir
        .model
        .product_definitions
        .iter()
        .filter(|d| d.is_root() && !product_name(d).is_empty())
        .enumerate()
        .filter_map(|(i, d)| {
            let id = cadmpeg_ir::ids::OccurrenceId::try_from(format!("solidcraft:import:root-placement#{i}")).ok()?;
            Some(Occurrence::new(id, d.id.clone(), None))
        })
        .collect();
    let placed_roots: HashSet<&str> = products.iter().map(|o| o.prototype.as_str()).collect();
    let occurrences: HashMap<&str, &Occurrence> = ir.model.occurrences.iter().map(|o| (o.id.as_str(), o)).collect();
    let mut listed: HashSet<&str> = HashSet::new();
    let mut roots: Vec<&Occurrence> = products.iter().collect();
    for d in &ir.model.product_definitions {
        let owned: Vec<&Occurrence> = d.occurrences.iter().filter_map(|o| occurrences.get(o.as_str()).copied()).collect();
        listed.extend(owned.iter().map(|o| o.id.as_str()));
        if d.is_root() && !placed_roots.contains(d.id.as_str()) {
            roots.extend(owned.iter().copied());
        }
        walk.children.insert(d.id.as_str(), owned);
    }
    roots.extend(ir.model.occurrences.iter().filter(|o| !listed.contains(o.id.as_str())));
    let reached = reached(&roots, &walk.children, &walk.members);
    let mut tree: Vec<StepNode> = Vec::with_capacity(roots.len() + 1);
    for o in roots {
        let mut stack = Vec::new();
        tree.push(walk.node(o, &Transform::identity(), &[], false, 0, &mut stack));
    }
    // Bodies no occurrence reaches stay where they are, under a root named after the file. Those
    // of an occurrence left out (and of everything under it) stay out, as its warning says.
    let loose: Vec<usize> = (0..read.len()).filter(|&i| read.get(i).is_some_and(|u| !reached.contains(u.body.as_str()))).collect();
    if !loose.is_empty() {
        let mut node = StepNode {
            name: product.to_string(),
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
        }
        tree.push(node);
    }
    (walk.bodies, tree, walk.origins)
}

/// The bodies of the parts every occurrence under `roots` uses (through `children`, each part's
/// own occurrences), whether or not it could be placed: each occurrence once, so a cycle ends.
fn reached<'a>(
    roots: &[&'a Occurrence],
    children: &HashMap<&'a str, Vec<&'a Occurrence>>,
    members: &HashMap<&'a str, Vec<&'a str>>,
) -> HashSet<&'a str> {
    let (mut seen, mut bodies) = (HashSet::new(), HashSet::new());
    let mut stack: Vec<&Occurrence> = roots.to_vec();
    while let Some(o) = stack.pop() {
        if !seen.insert(o.id.as_str()) {
            continue;
        }
        bodies.extend(members.get(o.prototype.as_str()).into_iter().flatten().copied());
        stack.extend(children.get(o.prototype.as_str()).into_iter().flatten().copied());
    }
    bodies
}

struct Walk<'a, 'w> {
    definitions: HashMap<&'a str, &'a ProductDefinition>,
    /// What each definition holds, by id: its bodies, then its meshes.
    members: HashMap<&'a str, Vec<&'a str>>,
    /// Each definition's occurrences, in their order: the children of an occurrence of it.
    children: HashMap<&'a str, Vec<&'a Occurrence>>,
    /// The read bodies (indices into `read`) of each CADIR body.
    by_body: HashMap<&'a str, Vec<usize>>,
    read: &'a [Unplaced],
    bodies: Vec<RecordBody>,
    /// Where each of `bodies` came from: its neutral-model body and its occurrence's placement.
    origins: Vec<Origin>,
    /// What the file's hidden layers hide.
    layers: &'a crate::records::HiddenLayers,
    /// The read bodies some occurrence placed, each with the body its first placement is: later
    /// placements are copies of that one.
    first: HashMap<usize, usize>,
    visits: usize,
    /// The body limit was reached and said so.
    full: bool,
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

    /// The node of occurrence `o` under a parent placed by `parent` (`path`: the products above),
    /// its bodies placed in world coordinates, and its children's nodes.
    fn node(&mut self, o: &Occurrence, parent: &Transform, path: &[String], hidden: bool, depth: usize, stack: &mut Vec<String>) -> StepNode {
        let definition = self.definitions.get(o.prototype.as_str()).copied().filter(|d| !matches!(d.storage, Storage::External(_)));
        let external = self.definitions.get(o.prototype.as_str()).is_some_and(|d| matches!(d.storage, Storage::External(_)));
        let name = definition.map_or_else(|| o.name.as_deref().unwrap_or_default().trim().to_string(), product_name);
        let mut node = StepNode {
            name: name.clone(),
            transform: IDENTITY,
            metadata: Default::default(),
            bodies: Vec::new(),
            items: Vec::new(),
            left_out: Vec::new(),
            children: Vec::new(),
        };
        let label = if name.is_empty() { o.id.as_str().to_string() } else { name.clone() };
        if depth > IMPORT_MAX_DEPTH || stack.iter().any(|s| s == o.id.as_str()) {
            self.warnings.push("assembly nested too deeply or recursive: some components were left out".into());
            return node;
        }
        self.visits += 1;
        if self.visits > IMPORT_MAX_VISITS {
            if self.visits == IMPORT_MAX_VISITS + 1 {
                self.warnings.push(format!("more than {IMPORT_MAX_VISITS} component instances: the rest are left out"));
            }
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
        match (external, definition) {
            (_, Some(d)) => {
                let world = column_major(&world);
                let members = self.members.get(d.id.as_str()).cloned().unwrap_or_default();
                for body in members {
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
                            },
                            None => {
                                self.first.insert(i, at);
                                u.record.clone()
                            }
                        };
                        let placed = RecordBody {
                            name: if u.record.name.is_empty() { name.clone() } else { u.record.name.clone() },
                            path: path.clone(),
                            instance: o.name.as_deref().map(str::trim).filter(|n| !n.is_empty()).map(str::to_string),
                            hidden: hidden || u.record.hidden,
                            placement: (placement != IDENTITY).then_some(placement),
                            ..part
                        };
                        self.bodies.push(placed);
                        self.origins.push(Origin { body: u.body.clone(), world });
                    }
                }
            }
            (true, None) => self.warnings.push(format!("{label}: not imported: it is a part in another file")),
            (false, None) => self.warnings.push(format!("{label}: not imported: the file does not say which part it is")),
        }
        stack.push(o.id.as_str().to_string());
        let children = self.children.get(o.prototype.as_str()).cloned().unwrap_or_default();
        for c in children {
            let child = self.node(c, &world, &path, hidden, depth + 1, stack);
            node.children.push(child);
        }
        stack.pop();
        node
    }
}

/// A definition's name: its label, else its name in the file, else its part number.
fn product_name(d: &ProductDefinition) -> String {
    // Trimmed, as SolidCraft's STEP reader trims a product's name ("Guma NR 60ShA černá " is
    // "Guma NR 60ShA černá").
    [&d.label, &d.source_name, &d.part_number].into_iter().flatten().map(|n| n.trim()).find(|n| !n.is_empty()).unwrap_or_default().to_string()
}

/// Occurrence `o`'s placement in its parent (none stated: where its parent is), when rigid: one
/// that scales or mirrors is refused.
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
