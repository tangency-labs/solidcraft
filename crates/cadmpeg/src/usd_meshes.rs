//! OpenUSD read as meshes: each mesh a mesh body, the prim tree a component plan and the
//! materials the bodies' looks, from cadmpeg's decoded model. The file is untrusted: cadmpeg's
//! service caps bound the decode, and the vertices, triangles, placements, nesting and
//! components read here are capped.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

use cad_values::Vec3;
use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::tessellation::{Meshed, Tessellation};
use cadmpeg_ir::topology::Color;
use solidcraft_doc::MeshData;
use solidcraft_doc::appearance::Look;

use crate::{MeshPlace, MeshScene};

/// cadmpeg's id for its USD codec.
const CODEC: &str = "usd";

/// Most vertices and triangles read, over all meshes (as for glTF).
const MAX_VERTICES: usize = 20_000_000;
const MAX_TRIANGLES: usize = 20_000_000;
/// Most prim placements followed.
const MAX_PLACEMENTS: usize = 100_000;
/// Deepest nesting followed.
const MAX_DEPTH: usize = 64;
/// Deepest nesting kept as components; deeper prims are baked into their parent's.
const MAX_COMPONENT_DEPTH: usize = 32;
/// Most components one file makes.
const MAX_COMPONENTS: usize = 5_000;

/// A definition's name: its label, else its name in the file, else its part number.
fn product_name(d: &ProductDefinition) -> Option<String> {
    [&d.label, &d.source_name, &d.part_number].into_iter().flatten().find(|n| !n.trim().is_empty()).map(|n| clean_name(n))
}

fn clean_name(s: &str) -> String {
    s.trim().chars().filter(|c| !c.is_control()).take(128).collect()
}

/// An OpenUSD file (`file` names it) read as mesh bodies and a component plan, decoded as a file
/// of at most `max_bytes` is.
pub(crate) fn read_usd_meshes(bytes: &[u8], file: &str, max_bytes: u64) -> Result<MeshScene, String> {
    let name = std::path::Path::new(file).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| file.to_string());
    let ext = std::path::Path::new(&name).extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    // cadmpeg checks each layer's encoding from its first bytes; the extension only decides when
    // they say nothing.
    let ext = if ext == "usd" { String::from("usdc") } else { ext };
    let (_, decoded) = crate::decode::decode(&name, &ext, bytes, &[CODEC], max_bytes).map_err(|e| e.to_string())?;
    let (mut ir, report, _) = decoded.into_parts();
    crate::usd_names::show_display_names(&mut ir);
    let y_up = crate::decode::says_y_up(&ir);
    let stem = std::path::Path::new(&name)
        .file_stem()
        .map(|s| clean_name(&s.to_string_lossy()))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "OpenUSD".into());
    let mut r = Reader::new(&ir, stem.clone());
    r.walk_all();
    let mut warnings: Vec<String> = report.losses.iter().map(|l| format!("{}: {}", l.code, l.message)).collect();
    warnings.append(&mut r.warnings);
    if r.meshes.is_empty() {
        let why = warnings.first().map(|w| format!(" ({w})")).unwrap_or_default();
        return Err(format!("{name}: this OpenUSD file has no meshes that can be imported{why}"));
    }
    let places = r.plan_places.into_iter().map(|(slot, parent, transform)| MeshPlace { slot, parent, transform }).collect();
    Ok(MeshScene { meshes: r.meshes, looks: r.body_looks, slots: r.slots, places, bodies: r.plan_bodies, warnings, y_up, stem })
}

type M4 = [[f64; 4]; 4];

const IDENTITY: M4 = solidcraft_doc::IDENTITY;

/// Occurrence `o`'s whole placement in its parent (none stated is none), column-major, when
/// finite.
fn placement(o: &Occurrence) -> Option<M4> {
    let r = o.transform.unwrap_or_else(cadmpeg_ir::transform::Transform::identity).rows();
    let mut m = IDENTITY;
    for (c, col) in m.iter_mut().enumerate() {
        for (row, v) in col.iter_mut().enumerate() {
            *v = r.get(row).and_then(|x| x.get(c)).copied().unwrap_or(0.0);
        }
    }
    m.iter().flatten().all(|v| v.is_finite()).then_some(m)
}

/// Whether `m` places without scaling or mirroring (to within rounding).
fn is_rigid(m: &M4) -> bool {
    let col = |c: usize| [m[c][0], m[c][1], m[c][2]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let (x, y, z) = (col(0), col(1), col(2));
    let unit = |v: [f64; 3]| (dot(v, v) - 1.0).abs() < 1e-9;
    unit(x) && unit(y) && unit(z) && dot(x, y).abs() < 1e-9 && dot(y, z).abs() < 1e-9 && dot(z, x).abs() < 1e-9 && det3(m) > 0.0
}

fn det3(m: &M4) -> f64 {
    let a = |r: usize, c: usize| m[c][r];
    a(0, 0) * (a(1, 1) * a(2, 2) - a(1, 2) * a(2, 1)) - a(0, 1) * (a(1, 0) * a(2, 2) - a(1, 2) * a(2, 0))
        + a(0, 2) * (a(1, 0) * a(2, 1) - a(1, 1) * a(2, 0))
}

fn hash_mat(m: &M4, h: &mut impl Hasher) {
    for v in m.iter().flatten() {
        // Equal to within rounding is equal.
        ((v * 1e6).round() as i64).hash(h);
    }
}

/// sRGB bytes of a CADIR colour (sRGB-encoded: cadmpeg converts USD's linear values).
fn srgb(c: Color) -> [u8; 3] {
    [c.r(), c.g(), c.b()].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
}

struct Reader<'a> {
    ir: &'a CadIr,
    definitions: HashMap<&'a str, &'a ProductDefinition>,
    /// Each definition's occurrences, in their order: an occurrence's children are its part's.
    children: HashMap<&'a str, Vec<&'a Occurrence>>,
    roots: Vec<&'a Occurrence>,
    /// The meshes that show each body.
    tessellations: HashMap<&'a str, Vec<&'a Tessellation>>,
    /// The meshes that are each definition's own mesh bodies (a mesh prim's).
    definition_meshes: HashMap<&'a str, Vec<&'a Tessellation>>,
    /// The look of each body and each definition's mesh (by CADIR body or tessellation id), from
    /// its material or its display colour.
    looks: HashMap<&'a str, Look>,
    /// The meshes (by tessellation id) with a part that looks unlike the rest of its mesh body, and
    /// how many of them are imported.
    two_looks: HashSet<&'a str>,
    two_looks_imported: usize,
    meshes: Vec<MeshData>,
    body_looks: Vec<Option<Look>>,
    slots: Vec<String>,
    plan_places: Vec<(usize, Option<usize>, M4)>,
    plan_bodies: Vec<Option<usize>>,
    /// Components made, by what makes two placements the same component.
    keys: HashMap<u64, usize>,
    /// The components being filled (the current prim's ancestors).
    open: Vec<usize>,
    placements: usize,
    vertices: usize,
    triangles: usize,
    cut_off: bool,
    /// Bodies with exact surfaces but no mesh, left out.
    no_mesh: usize,
    hidden: usize,
    stem: String,
    warnings: Vec<String>,
    /// The bodies and definitions some occurrence places, whether or not it is imported (an
    /// invisible prim's, or one past the limits): none of them is imported where it is defined.
    reached: HashSet<&'a str>,
    /// Each definition's key ([`Reader::definition_key`]), and those being keyed.
    definition_keys: HashMap<&'a str, u64>,
    keying: HashSet<&'a str>,
}

impl<'a> Reader<'a> {
    fn new(ir: &'a CadIr, stem: String) -> Self {
        // A definition lists the occurrences it places, in their order; the root definitions'
        // are the top of the prim tree.
        let occurrences: HashMap<&str, &Occurrence> = ir.model.occurrences.iter().map(|o| (o.id.as_str(), o)).collect();
        let mut children: HashMap<&str, Vec<&Occurrence>> = HashMap::new();
        let mut roots = Vec::new();
        for d in &ir.model.product_definitions {
            let placed: Vec<&Occurrence> = d.occurrences.iter().filter_map(|o| occurrences.get(o.as_str()).copied()).collect();
            if d.is_root() {
                roots.extend(placed.iter().copied());
            }
            children.insert(d.id.as_str(), placed);
        }
        let mut tessellations: HashMap<&str, Vec<&Tessellation>> = HashMap::new();
        let mut definition_meshes: HashMap<&str, Vec<&Tessellation>> = HashMap::new();
        for t in &ir.model.tessellations {
            match &t.of {
                Meshed::Body { body, .. } => tessellations.entry(body.as_str()).or_default().push(t),
                Meshed::Definition { definition, .. } => definition_meshes.entry(definition.as_str()).or_default().push(t),
                _ => {}
            }
        }
        let mut r = Reader {
            ir,
            definitions: ir.model.product_definitions.iter().map(|d| (d.id.as_str(), d)).collect(),
            children,
            roots,
            tessellations,
            definition_meshes,
            looks: HashMap::new(),
            two_looks: HashSet::new(),
            two_looks_imported: 0,
            meshes: Vec::new(),
            body_looks: Vec::new(),
            slots: Vec::new(),
            plan_places: Vec::new(),
            plan_bodies: Vec::new(),
            keys: HashMap::new(),
            open: Vec::new(),
            placements: 0,
            vertices: 0,
            triangles: 0,
            cut_off: false,
            no_mesh: 0,
            hidden: 0,
            stem,
            warnings: Vec::new(),
            reached: HashSet::new(),
            definition_keys: HashMap::new(),
            keying: HashSet::new(),
        };
        // Everything the prim tree places, each definition once.
        let mut stack: Vec<&Occurrence> = r.roots.clone();
        while let Some(o) = stack.pop() {
            let d = o.prototype.as_str();
            if !r.reached.insert(d) {
                continue;
            }
            if let Some(def) = r.definitions.get(d) {
                r.reached.extend(def.bodies.iter().map(|b| b.as_str()));
            }
            stack.extend(r.children.get(d).into_iter().flatten().copied());
        }
        r.read_looks();
        r
    }

    /// Each body's look: the material bound to the body or to its mesh, or to the definition that
    /// holds them or the one placement of that definition (cadmpeg 0.7.3 binds a mesh prim's
    /// material to its occurrence), else its display colour.
    fn read_looks(&mut self) {
        let ir = self.ir;
        let appearances: HashMap<&str, &cadmpeg_ir::appearance::Appearance> = ir.model.appearances.iter().map(|a| (a.id.as_str(), a)).collect();
        // A body's mesh takes the body's look; a definition's own mesh has a look of its own.
        let owner_of_tessellation: HashMap<&str, &str> =
            ir.model.tessellations.iter().map(|t| (t.id.as_str(), t.of.body().map_or(t.id.as_str(), |b| b.as_str()))).collect();
        for b in &ir.geometry.bodies {
            if let Some(c) = b.color {
                self.looks.insert(b.id.as_str(), Look::imported(srgb(c), c.a(), None));
            }
        }
        for t in &ir.model.tessellations {
            if let Meshed::Definition { color: Some(c), .. } = &t.of {
                self.looks.insert(t.id.as_str(), Look::imported(srgb(*c), c.a(), None));
            }
        }
        // What a definition shows: its own meshes and its bodies.
        let mut shown_by: HashMap<&str, Vec<&str>> = HashMap::new();
        for t in &ir.model.tessellations {
            if let Meshed::Definition { definition, .. } = &t.of {
                shown_by.entry(definition.as_str()).or_default().push(t.id.as_str());
            }
        }
        for d in &ir.model.product_definitions {
            shown_by.entry(d.id.as_str()).or_default().extend(d.bodies.iter().map(|b| b.as_str()));
        }
        let mut placements: HashMap<&str, usize> = HashMap::new();
        for o in &ir.model.occurrences {
            *placements.entry(o.prototype.as_str()).or_default() += 1;
        }
        let prototype_of: HashMap<&str, &str> = ir.model.occurrences.iter().map(|o| (o.id.as_str(), o.prototype.as_str())).collect();
        // The looks of parts of a mesh (the material of a `GeomSubset`).
        let mut parts: Vec<(&str, Look)> = Vec::new();
        for binding in &ir.model.appearance_bindings {
            // A binding to one placed instance is not taken: its look is that placement's alone.
            if binding.target.path.is_some() {
                continue;
            }
            let definition = |d: &str| shown_by.get(d).cloned().unwrap_or_default();
            let mut part_of = None;
            let targets: Vec<&str> = match &binding.target.entity {
                AppearanceTarget::Body(b) => vec![b.as_str()],
                AppearanceTarget::Tessellation(t) => owner_of_tessellation.get(t.as_str()).copied().into_iter().collect(),
                AppearanceTarget::Definition(d) => definition(d.as_str()),
                // An occurrence's look is its definition's only where nothing else places it.
                AppearanceTarget::Occurrence(o) => match prototype_of.get(o.as_str()) {
                    Some(d) if placements.get(d) == Some(&1) => definition(d),
                    _ => Vec::new(),
                },
                AppearanceTarget::TriangleGroup { tessellation, .. } => {
                    part_of = Some(tessellation.as_str());
                    Vec::new()
                }
                _ => Vec::new(),
            };
            let Some(a) = appearances.get(binding.appearance.as_str()) else { continue };
            let Some(c) = a.base_color else { continue };
            let opacity = c.a();
            let mut look = Look::imported(srgb(c), opacity, a.name.as_deref().map(clean_name).filter(|n| !n.is_empty()).as_deref());
            let scalar = |k: &str| a.properties.iter().find(|(key, _)| key.as_str() == k).map(|(_, v)| v.get().clamp(0.0, 1.0));
            if opacity >= 1.0
                && let (Some(metallic), Some(roughness)) = (scalar("metallic").or(Some(0.0)), scalar("roughness").or(Some(0.5)))
                && (scalar("metallic").is_some() || scalar("roughness").is_some())
            {
                look.pbr = solidcraft_doc::pbr_appearance::PbrParameters::new(metallic, roughness, 1.5).ok();
            }
            if let Some(mesh) = part_of {
                parts.push((mesh, look.clone()));
            }
            for target in targets {
                self.looks.insert(target, look.clone());
            }
        }
        // Once every mesh body's own look is known.
        for (mesh, part) in parts {
            let Some(owner) = owner_of_tessellation.get(mesh) else { continue };
            let shows = |l: &Look| l.color == part.color && l.opacity == part.opacity && l.pbr == part.pbr;
            if !self.looks.get(owner).is_some_and(shows) {
                self.two_looks.insert(mesh);
            }
        }
    }

    fn walk_all(&mut self) {
        let roots = self.roots.clone();
        for o in roots {
            self.walk(o, None, None, 0);
        }
        // Bodies no prim placement reaches stay where the file defines them.
        let ir = self.ir;
        for d in &ir.model.product_definitions {
            let owner = product_name(d).unwrap_or_else(|| self.stem.clone());
            for b in &d.bodies {
                if !self.reached.contains(b.as_str()) {
                    self.body_meshes(b.as_str(), &owner, None, &IDENTITY);
                }
            }
            if !self.reached.contains(d.id.as_str()) {
                self.definition_meshes(d.id.as_str(), &owner, None, &IDENTITY);
            }
        }
        if self.two_looks_imported > 0 {
            let which = if self.two_looks_imported == 1 { "1 mesh has".to_string() } else { format!("{} meshes have", self.two_looks_imported) };
            self.warnings.push(format!("{which} parts with a colour or material of their own, which were not imported: a mesh body has one look"));
        }
        if self.cut_off {
            self.warnings.push("the prim tree is too large or too deep: the rest was left out".into());
        }
        if self.no_mesh > 0 {
            self.warnings.push(format!(
                "{} bodies have exact surfaces but no mesh, and were left out: only meshes are imported from OpenUSD so far",
                self.no_mesh
            ));
        }
        if self.hidden > 0 {
            self.warnings.push(format!("{} invisible prims were left out", self.hidden));
        }
    }

    fn budget(&mut self, depth: usize) -> bool {
        self.placements += 1;
        if self.placements > MAX_PLACEMENTS || depth > MAX_DEPTH {
            self.cut_off = true;
            return false;
        }
        true
    }

    /// The definition occurrence `o` places, when the file holds it (not one in a file that was
    /// not read).
    fn definition(&self, o: &Occurrence) -> Option<&'a ProductDefinition> {
        self.definitions.get(o.prototype.as_str()).copied().filter(|d| !matches!(d.storage, Storage::External(_)))
    }

    /// The name of occurrence `o`: its own, else its part's.
    fn name(&self, o: &Occurrence) -> String {
        o.name
            .as_deref()
            .map(clean_name)
            .filter(|n| !n.is_empty())
            .or_else(|| self.definition(o).and_then(product_name))
            .unwrap_or_else(|| format!("Prim {}", self.slots.len() + 1))
    }

    /// Occurrence `o` under component `parent` (`None`: the import's own). With `bake`, `o` and
    /// everything below it are built in `parent`'s frame, `bake` being the frame `o`'s parent
    /// prim has there.
    fn walk(&mut self, o: &'a Occurrence, parent: Option<usize>, bake: Option<&M4>, depth: usize) {
        if !self.budget(depth) {
            return;
        }
        let label = self.name(o);
        if let Some(d) = self.definition(o) {
            self.reached.extend(d.bodies.iter().map(|b| b.as_str()));
            self.reached.insert(d.id.as_str());
        }
        if o.visible == Some(false) {
            self.hidden += 1;
            return;
        }
        let Some(local) = placement(o) else {
            self.warnings.push(format!("{label}: not imported: its placement is not finite"));
            return;
        };
        if self.definitions.get(o.prototype.as_str()).is_some_and(|d| matches!(d.storage, Storage::External(_))) {
            self.warnings.push(format!("{label}: not imported: it is a reference to another file"));
            return;
        }
        let definition = self.definition(o);
        let kids = self.children.get(o.prototype.as_str()).cloned().unwrap_or_default();
        let component = bake.is_none() && is_rigid(&local) && depth < MAX_COMPONENT_DEPTH && self.slots.len() < MAX_COMPONENTS;
        if !component {
            let frame = solidcraft_doc::mat_mul(bake.unwrap_or(&IDENTITY), &local);
            if let Some(d) = definition {
                for b in &d.bodies {
                    self.body_meshes(b.as_str(), &label, parent, &frame);
                }
                self.definition_meshes(d.id.as_str(), &label, parent, &frame);
            }
            for c in kids {
                self.walk(c, parent, Some(&frame), depth + 1);
            }
            return;
        }
        let key = self.key(o);
        if let Some(&slot) = self.keys.get(&key) {
            if self.open.contains(&slot) {
                // A prim inside itself: not followed.
                self.cut_off = true;
                return;
            }
            self.plan_places.push((slot, parent, local));
            return;
        }
        let slot = self.slots.len();
        self.slots.push(label.clone());
        self.plan_places.push((slot, parent, local));
        self.keys.insert(key, slot);
        if let Some(d) = definition {
            for b in &d.bodies {
                self.body_meshes(b.as_str(), &label, Some(slot), &IDENTITY);
            }
            self.definition_meshes(d.id.as_str(), &label, Some(slot), &IDENTITY);
        }
        self.open.push(slot);
        for c in kids {
            self.walk(c, Some(slot), None, depth + 1);
        }
        self.open.pop();
    }

    /// What makes two placements the same component: the part, and the same prims placed the
    /// same way below it.
    fn key(&mut self, o: &'a Occurrence) -> u64 {
        self.definition_key(o.prototype.as_str(), 0)
    }

    /// The key of definition `d`: it, and its children's placements, visibility and keys. Each
    /// definition's key is found once, so a definition placed many times on every level is not
    /// walked once a path; one inside itself, or too deep to compare, is only itself.
    fn definition_key(&mut self, d: &'a str, depth: usize) -> u64 {
        if let Some(k) = self.definition_keys.get(d) {
            return *k;
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        d.hash(&mut h);
        if depth < MAX_DEPTH && self.keying.insert(d) {
            let children = self.children.get(d).cloned().unwrap_or_default();
            for c in children {
                if let Some(m) = placement(c) {
                    hash_mat(&m, &mut h);
                }
                (c.visible == Some(false)).hash(&mut h);
                self.definition_key(c.prototype.as_str(), depth + 1).hash(&mut h);
            }
            self.keying.remove(d);
        }
        let k = h.finish();
        self.definition_keys.insert(d, k);
        k
    }

    /// The meshes of CADIR body `body` as mesh bodies in component `slot`, placed there by `bake`.
    fn body_meshes(&mut self, body: &str, owner: &str, slot: Option<usize>, bake: &M4) {
        let ir = self.ir;
        let Some(b) = ir.geometry.bodies.iter().find(|b| b.id.as_str() == body) else { return };
        if b.visible == Some(false) {
            self.hidden += 1;
            return;
        }
        let tessellations = self.tessellations.get(body).cloned().unwrap_or_default();
        if tessellations.is_empty() {
            if ir.geometry.regions.iter().any(|r| r.body == b.id) {
                self.no_mesh += 1;
            }
            return;
        }
        let base = b.name.as_deref().map(clean_name).filter(|n| !n.is_empty()).unwrap_or_else(|| owner.to_string());
        let look = self.looks.get(body).cloned();
        let several = tessellations.len() > 1;
        for (k, t) in tessellations.into_iter().enumerate() {
            let name = if several { format!("{base} ({})", k + 1) } else { base.clone() };
            if !self.mesh(t, name, look.clone(), owner, slot, bake) {
                return;
            }
        }
    }

    /// The mesh bodies definition `definition` holds itself (a mesh prim's), each with its own
    /// name, look and visibility, in component `slot`, placed there by `bake`.
    fn definition_meshes(&mut self, definition: &str, owner: &str, slot: Option<usize>, bake: &M4) {
        let meshes = self.definition_meshes.get(definition).cloned().unwrap_or_default();
        let several = meshes.len() > 1;
        for (k, t) in meshes.into_iter().enumerate() {
            let Meshed::Definition { name, visible, .. } = &t.of else { continue };
            if *visible == Some(false) {
                self.hidden += 1;
                continue;
            }
            let base = name.as_ref().map(|n| clean_name(n.as_str())).filter(|n| !n.is_empty()).unwrap_or_else(|| owner.to_string());
            let name = if several && name.is_none() { format!("{base} ({})", k + 1) } else { base };
            let look = self.looks.get(t.id.as_str()).cloned();
            if !self.mesh(t, name, look, owner, slot, bake) {
                return;
            }
        }
    }

    /// Mesh `t` as mesh body `name` with `look` in component `slot`, placed there by `bake`;
    /// `false` once the import's vertex or triangle limit is reached (the rest are left out).
    fn mesh(&mut self, t: &Tessellation, name: String, look: Option<Look>, owner: &str, slot: Option<usize>, bake: &M4) -> bool {
        if det3(bake).abs() < 1e-18 {
            self.warnings.push(format!("{owner}: not imported: its placement scales it to nothing"));
            return true;
        }
        let flip = det3(bake) < 0.0;
        // Normals follow a rigid placement; a scaled one is shaded flat.
        let turn_normals = is_rigid(bake) || *bake == IDENTITY;
        {
            let vertices = t.vertices();
            let triangles = t.triangles();
            if self.vertices + vertices.len() > MAX_VERTICES || self.triangles + triangles.len() > MAX_TRIANGLES {
                self.cut_off = true;
                return false;
            }
            self.vertices += vertices.len();
            self.triangles += triangles.len();
            let positions: Vec<Vec3> = vertices
                .iter()
                .map(|p| {
                    let p = p.get();
                    solidcraft_doc::apply_point(bake, Vec3::new(p.x, p.y, p.z))
                })
                .collect();
            let triangles: Vec<[u32; 3]> = triangles.into_iter().map(|t| if flip { [t[0], t[2], t[1]] } else { t }).collect();
            if let Err(e) = solidcraft_kernel::mesh_body(&positions, &triangles) {
                self.warnings.push(format!("mesh `{name}`: not imported: {e}"));
                return true;
            }
            // Normals per triangle corner, or per vertex spread to each corner that uses it.
            let mut normals = t.per_corner_normals();
            if normals.is_empty() {
                let per_vertex = t.vertex_normals();
                if per_vertex.len() == vertices.len() {
                    normals = triangles.iter().flatten().filter_map(|&i| per_vertex.get(i as usize).copied()).collect();
                }
            }
            let corner_normals: Vec<f64> = if turn_normals && !flip && normals.len() == triangles.len() * 3 {
                normals
                    .iter()
                    .flat_map(|n| {
                        let n = n.get();
                        let v = solidcraft_doc::apply_vector(bake, Vec3::new(n.x, n.y, n.z));
                        [v.x, v.y, v.z]
                    })
                    .collect()
            } else {
                Vec::new()
            };
            self.meshes.push(MeshData {
                name,
                positions: positions.iter().flat_map(|p| [p.x, p.y, p.z]).collect(),
                triangles: triangles.iter().flatten().copied().collect(),
                corner_normals: corner_normals.into(),
                fan_diagonals: Default::default(),
                color: None,
                placement: None,
            });
            self.body_looks.push(look);
            self.two_looks_imported += usize::from(self.two_looks.contains(t.id.as_str()));
            self.plan_bodies.push(slot);
        }
        true
    }
}
