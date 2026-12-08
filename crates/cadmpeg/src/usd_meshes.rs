//! OpenUSD read as meshes: each mesh a mesh body, the prim tree a component plan and the
//! materials the bodies' looks, from cadmpeg's decoded model. cadmpeg states a mesh prim as a
//! mesh of the definition its prim is (`Meshed::Definition`), and a `BrepArray`'s fallback mesh
//! as the mesh of its body (`Meshed::Body`): both are a definition's meshes here. The file is untrusted: cadmpeg's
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
    let (ir, report, _) = decoded.into_parts();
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

/// Occurrence `o`'s whole placement in its parent (scale included: CADIR's transform is the
/// prim's whole affine one), column-major, when finite.
fn placement(o: &Occurrence) -> Option<M4> {
    let Some(t) = o.transform else { return Some(IDENTITY) };
    let r = t.rows();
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

/// sRGB bytes of a colour (CADIR 11 holds sRGB; cadmpeg's USD reader converts USD's linear).
fn srgb(c: Color) -> [u8; 3] {
    [c.r(), c.g(), c.b()].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
}

struct Reader<'a> {
    ir: &'a CadIr,
    definitions: HashMap<&'a str, &'a ProductDefinition>,
    /// Each definition's occurrences, in its order: the children of a prim of it.
    children: HashMap<&'a str, Vec<&'a Occurrence>>,
    roots: Vec<&'a Occurrence>,
    /// The meshes of each body, by CADIR body id.
    tessellations: HashMap<&'a str, Vec<&'a Tessellation>>,
    /// The meshes of each definition that are its own (a mesh prim's), by definition id.
    definition_meshes: HashMap<&'a str, Vec<&'a Tessellation>>,
    /// The look of each body (by CADIR body id) and each definition's mesh (by tessellation
    /// id), from its material or its display colour.
    looks: HashMap<&'a str, Look>,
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
    /// The definitions reached through some occurrence.
    reached: HashSet<&'a str>,
}

impl<'a> Reader<'a> {
    fn new(ir: &'a CadIr, stem: String) -> Self {
        // A definition lists the occurrences it owns, in their order: the root definition's are
        // the prim tree's roots. An occurrence no definition lists is a root too, after those.
        let by_id: HashMap<&str, &Occurrence> = ir.model.occurrences.iter().map(|o| (o.id.as_str(), o)).collect();
        let mut children: HashMap<&str, Vec<&Occurrence>> = HashMap::new();
        let mut listed: HashSet<&str> = HashSet::new();
        let mut roots = Vec::new();
        for d in &ir.model.product_definitions {
            let owned: Vec<&Occurrence> = d.occurrences.iter().filter_map(|o| by_id.get(o.as_str()).copied()).collect();
            listed.extend(owned.iter().map(|o| o.id.as_str()));
            if d.is_root() {
                roots.extend(owned.iter().copied());
            }
            children.insert(d.id.as_str(), owned);
        }
        roots.extend(ir.model.occurrences.iter().filter(|o| !listed.contains(o.id.as_str())));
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
        };
        r.read_looks();
        r
    }

    /// Each body's look: the material bound to the body or to its mesh, else its display colour;
    /// and each definition's mesh's: the material bound to it, else its display colour.
    fn read_looks(&mut self) {
        let ir = self.ir;
        let appearances: HashMap<&str, &cadmpeg_ir::appearance::Appearance> = ir.model.appearances.iter().map(|a| (a.id.as_str(), a)).collect();
        // A body's mesh's look is the body's; a definition's mesh's is the mesh's own.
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
        for binding in &ir.model.appearance_bindings {
            let owner = match &binding.target.entity {
                AppearanceTarget::Body(b) => Some(b.as_str()),
                AppearanceTarget::Tessellation(t) => owner_of_tessellation.get(t.as_str()).copied(),
                _ => None,
            };
            let (Some(owner), Some(a)) = (owner, appearances.get(binding.appearance.as_str())) else { continue };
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
            self.looks.insert(owner, look);
        }
    }

    fn walk_all(&mut self) {
        let roots = self.roots.clone();
        for o in roots {
            self.walk(o, None, None, 0);
        }
        // Definitions no prim placement reaches (the root's own meshes among them) stay where the
        // file defines them.
        let ir = self.ir;
        for d in &ir.model.product_definitions {
            if !self.reached.contains(d.id.as_str()) {
                self.definition_meshes(d, &product_name(d).unwrap_or_else(|| self.stem.clone()), None, &IDENTITY);
            }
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
                self.definition_meshes(d, &label, parent, &frame);
            }
            for c in kids {
                self.walk(c, parent, Some(&frame), depth + 1);
            }
            return;
        }
        let key = self.key(o, 0);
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
            self.definition_meshes(d, &label, Some(slot), &IDENTITY);
        }
        self.open.push(slot);
        for c in kids {
            self.walk(c, Some(slot), None, depth + 1);
        }
        self.open.pop();
    }

    /// What makes two placements the same component: the part, and the same prims placed the
    /// same way below it.
    fn key(&self, o: &Occurrence, depth: usize) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        o.prototype.as_str().hash(&mut h);
        if depth < 8 {
            for c in self.children.get(o.prototype.as_str()).into_iter().flatten() {
                if let Some(m) = placement(c) {
                    hash_mat(&m, &mut h);
                }
                (c.visible == Some(false)).hash(&mut h);
                self.key(c, depth + 1).hash(&mut h);
            }
        } else {
            // Too deep to compare: only the very same prim is the same.
            o.id.as_str().hash(&mut h);
        }
        h.finish()
    }

    /// The meshes of definition `d` (its bodies' and its own) as mesh bodies in component
    /// `slot`, placed there by `bake`, named after their body or mesh, else `owner`.
    fn definition_meshes(&mut self, d: &'a ProductDefinition, owner: &str, slot: Option<usize>, bake: &M4) {
        let ir = self.ir;
        for body in &d.bodies {
            let Some(b) = ir.geometry.bodies.iter().find(|b| b.id == *body) else { continue };
            if b.visible == Some(false) {
                self.hidden += 1;
                continue;
            }
            let tessellations = self.tessellations.get(body.as_str()).cloned().unwrap_or_default();
            if tessellations.is_empty() {
                if ir.geometry.stated_body_regions(body).next().is_some() {
                    self.no_mesh += 1;
                }
                continue;
            }
            let base = b.name.as_deref().map(clean_name).filter(|n| !n.is_empty()).unwrap_or_else(|| owner.to_string());
            let look = self.looks.get(body.as_str()).cloned();
            self.meshes_of(&tessellations, &base, look.as_ref(), owner, slot, bake);
        }
        for t in self.definition_meshes.get(d.id.as_str()).cloned().unwrap_or_default() {
            let Meshed::Definition { name, visible, .. } = &t.of else { continue };
            if *visible == Some(false) {
                self.hidden += 1;
                continue;
            }
            let base = name.as_ref().map(|n| clean_name(n.as_str())).filter(|n| !n.is_empty()).unwrap_or_else(|| owner.to_string());
            let look = self.looks.get(t.id.as_str()).cloned();
            self.meshes_of(&[t], &base, look.as_ref(), owner, slot, bake);
        }
    }

    /// `tessellations` (one body's, or one mesh of a definition) as mesh bodies named `base` (with
    /// a number each when there are several) in component `slot`, placed there by `bake`.
    fn meshes_of(&mut self, tessellations: &[&'a Tessellation], base: &str, look: Option<&Look>, owner: &str, slot: Option<usize>, bake: &M4) {
        if det3(bake).abs() < 1e-18 {
            self.warnings.push(format!("{owner}: not imported: its placement scales it to nothing"));
            return;
        }
        let flip = det3(bake) < 0.0;
        // Normals follow a rigid placement; a scaled one is shaded flat.
        let turn_normals = is_rigid(bake) || *bake == IDENTITY;
        let several = tessellations.len() > 1;
        for (k, t) in tessellations.iter().enumerate() {
            let vertices = t.vertices();
            let triangles = t.triangles();
            if self.vertices + vertices.len() > MAX_VERTICES || self.triangles + triangles.len() > MAX_TRIANGLES {
                self.cut_off = true;
                return;
            }
            self.vertices += vertices.len();
            self.triangles += triangles.len();
            let name = if several { format!("{base} ({})", k + 1) } else { base.to_string() };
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
                continue;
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
            });
            self.body_looks.push(look.cloned());
            self.plan_bodies.push(slot);
        }
    }
}
