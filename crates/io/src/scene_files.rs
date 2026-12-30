//! FBX files and SolidCraft's designs: what such a file brings into a design, and a design's bodies
//! as such a file.
//!
//! The format itself is `solidcraft-scene-files`', which reads and writes plain [`Scene`]s. A design
//! has no place for texture coordinates, images or shape keys, so an import says what it leaves out.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cad_geom::affine;
use cad_geom::polygon_shell::{group_areas, is_closed};
use cad_geom::polygon_tube::tube;
use solidcraft_doc::{Document, ModelState};
use solidcraft_scene_files::{Channel, Map, Material, Mesh, Node, Pick, Texture, UvLayer, fbx, inside};

pub use solidcraft_scene_files::Scene;
pub use solidcraft_scene_files::fbx::{Options as FbxOptions, Target as FbxTarget};

use crate::glb::{GlbBody, GlbMaterial, GlbNode, GlbOptions};
use crate::urdf::DECAL_LIFT_MM;
use crate::{GltfImport, IoError, Loader, Result};

mod as_gltf;

impl From<solidcraft_scene_files::Error> for IoError {
    fn from(e: solidcraft_scene_files::Error) -> Self {
        Self::Invalid(e.to_string())
    }
}

/// Reads an FBX file at `path`. `load` reads the files beside it, and is asked for none outside
/// their folder: the file may be anyone's.
///
/// # Errors
/// Why the file can't be read, in words for its user.
pub fn read_fbx(bytes: &[u8], path: &str, load: Loader<'_>) -> Result<Scene> {
    let mut beside = |name: &str| load(&inside("", name).ok_or("it is outside the folder of the file")?);
    let mut scene = fbx::read(bytes, &mut beside)?;
    if scene.name.trim().is_empty() {
        scene.name = crate::mesh_stem(path);
    }
    Ok(scene)
}

/// A scene as an FBX file, with what the file can't hold in words for its user.
///
/// # Errors
/// Why the format can't hold the scene.
pub fn write_fbx(scene: &Scene, options: &FbxOptions) -> Result<(Vec<u8>, Vec<String>)> {
    Ok(fbx::write(scene, options)?)
}

/// A scene's visible objects as an import: each object a component placed as the file has it, with
/// a mesh body for each of its materials, its shape keys at the weights the file shows. The
/// coordinates have Z up.
///
/// # Errors
/// Nothing in it is visible, or its meshes are over the size limits.
pub fn import(mut scene: Scene, file: &str) -> Result<GltfImport> {
    let shown = scene.shown();
    let hidden = scene.nodes.iter().zip(&shown).filter(|(n, shown)| n.mesh.is_some() && !**shown).count();
    for (node, shown) in scene.nodes.iter_mut().zip(shown) {
        if !shown {
            node.mesh = None;
        }
    }
    let mut left = std::mem::take(&mut scene.notes);
    if hidden > 0 {
        left.push(format!("{hidden} hidden object{} left out", if hidden == 1 { " was" } else { "s were" }));
    }
    let (images, keys) = (scene.textures.len(), scene.meshes.iter().map(|m| m.keys.len()).sum::<usize>());
    if images > 0 {
        let some = if images == 1 { "1 image was".to_string() } else { format!("{images} images were") };
        left.push(format!("{some} left out: a design has no place for images on a mesh"));
    }
    if scene.meshes.iter().any(|m| !m.colors.is_empty()) {
        left.push("colours painted on the points of a mesh were left out: a body has the colour of its material".into());
    }
    let glowing: Vec<&str> = scene.materials.iter().filter(|m| m.emission.iter().any(|v| *v > 0.0)).map(|m| m.name.as_str()).collect();
    if !glowing.is_empty() {
        left.push(format!("the glow of {} was left out", glowing.join(", ")));
    }
    if keys > 0 {
        left.push("shape keys are built into the shape at the weights the file shows".into());
    }
    let mut scene = scene.without_empty_nodes();
    for mesh in &mut scene.meshes {
        mesh.points = mesh.posed(|k| k.weight);
        mesh.keys.clear();
        mesh.uvs.clear();
        mesh.colors.clear();
    }
    for material in &mut scene.materials {
        material.maps.clear();
        // A look has an opacity, and no share of light it bends.
        (material.opacity, material.transmission) = (material.faded(), 0.0);
    }
    let whole = keep_whole(&mut scene);
    if whole > 0 {
        let some = if whole == 1 { "1 mesh with several materials is".to_string() } else { format!("{whole} meshes with several materials are") };
        left.push(format!("{some} kept whole, to stay closed, in the look that covers most of it: a body cut up by material would be open"));
    }
    scene.textures.clear();
    if !scene.nodes.iter().any(|n| n.mesh.is_some()) {
        return Err(IoError::Invalid(format!("{file}: it shows no mesh{}", left.first().map(|n| format!(" ({n})")).unwrap_or_default())));
    }
    // Through the glTF reader, which makes components of placed, shared and scaled objects.
    let bytes = as_gltf::glb(scene)?;
    let mut import = crate::read_gltf(&bytes, file, &mut |name| Err(name.to_string()))?;
    import.feature.warnings.extend(left);
    Ok(import)
}

/// Gives each mesh that is closed, but would not be when cut up by material, one material: the one
/// that covers most of it. A body holds one look, and one that is open can't be printed or made
/// solid. Returns how many meshes it changed.
fn keep_whole(scene: &mut Scene) -> usize {
    let mut chosen: BTreeMap<usize, usize> = BTreeMap::new();
    for (at, mesh) in scene.meshes.iter_mut().enumerate() {
        let areas = group_areas(&mesh.points, &mesh.starts, &mesh.corners, |f| mesh.slot(f));
        let closed = |faces: &dyn Fn(usize) -> bool| is_closed(&mesh.points, &mesh.starts, &mesh.corners, faces);
        if areas.len() < 2 || areas.keys().all(|slot| closed(&|f| mesh.slot(f) == *slot)) || !closed(&|_| true) {
            continue;
        }
        let Some((most, _)) = areas.into_iter().max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0))) else { continue };
        mesh.face_slots.clear();
        chosen.insert(at, most as usize);
    }
    for node in &mut scene.nodes {
        if let Some(slot) = node.mesh.and_then(|m| chosen.get(&m)) {
            node.slots = vec![node.slots.get(*slot).copied().flatten()];
        }
    }
    chosen.len()
}

/// A sketch the view shows: its curves as the points they are drawn through, in the world.
#[derive(Clone, Debug)]
pub struct DrawnSketch {
    pub name: String,
    pub curves: Vec<Vec<[f64; 3]>>,
}

/// An image shown on the model: its corners from the lower left, anticlockwise, in a component's
/// frame, and each placement of that component it shows at.
#[derive(Clone, Debug)]
pub struct Picture {
    pub name: String,
    pub corners: [[f64; 3]; 4],
    pub places: Vec<solidcraft_doc::Mat>,
    pub image: Vec<u8>,
}

/// What a design shows beside its bodies as a GLB export has them, for a scene that holds all of
/// it.
#[derive(Clone, Debug, Default)]
pub struct Shown {
    /// The bodies the view hides, by their names in the world: they are written hidden.
    pub hidden: BTreeSet<String>,
    pub sketches: Vec<DrawnSketch>,
    pub pictures: Vec<Picture>,
}

/// The bodies of a design as a scene, as a GLB export has them: each occurrence an object that
/// holds its component's bodies, each body with the looks the design shows. `world` is the model
/// placed, as for [`crate::export_glb`]. With `shown` the scene has the rest of what the design
/// shows too, and the folders of the bodies as objects.
///
/// # Errors
/// There is nothing to export, or the bodies' meshes are over the size limits.
pub fn from_design(
    doc: &Document,
    model: &ModelState,
    world: &ModelState,
    bodies: &[String],
    name: &str,
    options: &GlbOptions,
    shown: Option<&Shown>,
) -> Result<Scene> {
    let (tree, parts, materials) = crate::glb::design_parts(doc, model, world, bodies, options)?;
    // The parts are the chosen bodies, in the model's order.
    let placed = crate::selected(world, bodies)?;
    let mut builder = Builder::new(name, &tree, &materials);
    for (part, body) in parts.into_iter().zip(placed) {
        let folder = if shown.is_some() { doc.model_body_folder(body) } else { None };
        let parent = builder.folder(part.parent, folder.as_deref());
        builder.body(part, parent, !shown.is_some_and(|s| s.hidden.contains(&body.name)))?;
    }
    if let Some(shown) = shown {
        builder.sketches(&shown.sketches);
        builder.pictures(&shown.pictures);
    }
    builder.finish()
}

/// A design's scene in the making.
struct Builder {
    scene: Scene,
    /// The meshes made of the bodies of each name: the placements of one part share its mesh.
    known: HashMap<String, Vec<usize>>,
    folders: HashMap<(Option<usize>, String), usize>,
}

impl Builder {
    fn new(name: &str, tree: &[GlbNode], materials: &[GlbMaterial]) -> Self {
        let scene = Scene {
            name: name.into(),
            materials: materials.iter().map(look).collect(),
            nodes: tree.iter().map(|n| Node { parent: n.parent, local: n.matrix, ..Node::new(n.name.clone()) }).collect(),
            ..Default::default()
        };
        Self { scene, known: HashMap::new(), folders: HashMap::new() }
    }

    fn add(&mut self, node: Node) -> usize {
        self.scene.nodes.push(node);
        self.scene.nodes.len() - 1
    }

    /// The object for the folder `path` (`Frame/Rails`) of the object `parent`.
    fn folder(&mut self, parent: Option<usize>, path: Option<&str>) -> Option<usize> {
        path.into_iter().flat_map(|p| p.split('/')).fold(parent, |parent, name| {
            let key = (parent, name.to_string());
            let at = self.folders.get(&key).copied().unwrap_or_else(|| self.add(Node { parent, ..Node::new(name) }));
            self.folders.insert(key, at);
            Some(at)
        })
    }

    fn body(&mut self, body: GlbBody, parent: Option<usize>, visible: bool) -> Result<()> {
        let (mesh, slots) = welded(&body)?;
        if mesh.face_count() == 0 {
            return Ok(());
        }
        let same = self.known.entry(body.name.clone()).or_default();
        let at = match same.iter().find(|&&at| self.scene.meshes.get(at) == Some(&mesh)) {
            Some(at) => *at,
            None => {
                self.scene.meshes.push(mesh);
                same.push(self.scene.meshes.len() - 1);
                self.scene.meshes.len() - 1
            }
        };
        self.add(Node { parent, mesh: Some(at), slots: slots.into_iter().map(Some).collect(), visible, ..Node::new(body.name) });
        Ok(())
    }

    /// Each sketch as thin tubes along its curves: the other programs show surfaces only.
    fn sketches(&mut self, sketches: &[DrawnSketch]) {
        const SIDES: u32 = 6;
        if sketches.is_empty() {
            return;
        }
        let points = || sketches.iter().flat_map(|s| s.curves.iter().flatten().copied());
        let bodies =
            self.scene.worlds().into_iter().zip(&self.scene.nodes).filter_map(|(world, node)| Some((world, self.scene.meshes.get(node.mesh?)?)));
        let bodies = bodies.flat_map(|(world, mesh)| mesh.points.iter().map(move |p| affine::apply_point(&world, *p)));
        let radius = (extent(points().chain(bodies)) * 5e-4).clamp(0.02, 5.0);
        let mut names = Vec::new();
        let material = self.scene.materials.len();
        for sketch in sketches {
            let mut mesh = Mesh { name: sketch.name.clone(), starts: vec![0], ..Default::default() };
            for (points, faces) in sketch.curves.iter().filter_map(|path| tube(path, radius, SIDES)) {
                let from = mesh.points.len() as u32;
                mesh.points.extend(points);
                for face in faces {
                    mesh.corners.extend(face.iter().map(|c| c + from));
                    mesh.starts.push(mesh.corners.len() as u32);
                }
            }
            if mesh.face_count() > 0 {
                mesh.smooth = vec![false; mesh.face_count()];
                self.scene.meshes.push(mesh);
                let mesh = Some(self.scene.meshes.len() - 1);
                self.add(Node { mesh, slots: vec![Some(material)], ..Node::new(sketch.name.clone()) });
                names.push(sketch.name.as_str());
            }
        }
        if !names.is_empty() {
            self.scene.materials.push(Material { color: [0.02, 0.02, 0.02], roughness: 0.8, ..Material::new("Sketch curves") });
            self.scene.notes.push(format!("the curves of {} are written as tubes {} mm across", names.join(", "), round(radius * 2.0)));
        }
    }

    /// Each image as a sheet on both sides of where the design has it, clear of the face it is on.
    fn pictures(&mut self, pictures: &[Picture]) {
        for picture in pictures {
            let normal = cad_geom::vector::unit_or_z(cad_geom::polygon_normals::area_vector(&picture.corners));
            let lifted = |by: f64| picture.corners.map(|p| cad_geom::vector::add(p, cad_geom::vector::scaled(normal, by)));
            let coords = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
            let mesh = Mesh {
                name: picture.name.clone(),
                points: [lifted(DECAL_LIFT_MM), lifted(-DECAL_LIFT_MM)].concat(),
                starts: vec![0, 4, 8],
                corners: vec![0, 1, 2, 3, 7, 6, 5, 4],
                uvs: vec![UvLayer { name: "UVMap".into(), coords: coords.into_iter().chain(coords.into_iter().rev()).collect() }],
                ..Default::default()
            };
            let extension = if picture.image.starts_with(b"\x89PNG") { "png" } else { "jpg" };
            let texture =
                Texture { name: picture.name.clone(), file: format!("{}.{extension}", picture.name), bytes: picture.image.as_slice().into() };
            let mut material = Material { color: [1.0; 3], roughness: 0.8, ..Material::new(picture.name.clone()) };
            material.maps.insert(Channel::Color, Map::new(self.scene.textures.len()));
            if extension == "png" {
                material.maps.insert(Channel::Opacity, Map { pick: Pick::Alpha, ..Map::new(self.scene.textures.len()) });
            }
            let slots = vec![Some(self.scene.materials.len())];
            self.scene.textures.push(texture);
            self.scene.materials.push(material);
            self.scene.meshes.push(mesh);
            let mesh = Some(self.scene.meshes.len() - 1);
            for place in &picture.places {
                self.add(Node { local: *place, mesh, slots: slots.clone(), ..Node::new(picture.name.clone()) });
            }
        }
    }

    fn finish(self) -> Result<Scene> {
        if self.scene.meshes.is_empty() {
            return Err(IoError::Empty);
        }
        self.scene.check()?;
        Ok(self.scene)
    }
}

/// The longest side of the box round these points.
fn extent(points: impl Iterator<Item = [f64; 3]>) -> f64 {
    let mut span = [(f64::INFINITY, f64::NEG_INFINITY); 3];
    for point in points {
        for ((low, high), v) in span.iter_mut().zip(point) {
            (*low, *high) = (low.min(v), high.max(v));
        }
    }
    span.iter().map(|(low, high)| high - low).fold(0.0, f64::max)
}

/// A length to two figures, for a message.
fn round(length: f64) -> f64 {
    (length * 100.0).round() / 100.0
}

fn look(m: &GlbMaterial) -> Material {
    let linear = m.color.map(solidcraft_color::srgb::decode8);
    let (color, opacity, transmission) = m.glass.as_ref().map_or((linear, m.alpha, 0.0), |g| (g.tint, 1.0, 1.0));
    let emission = m.emissive.map_or([0.0; 3], |glow| glow.color().map(|c| solidcraft_color::srgb::decode8(c) * glow.strength()));
    Material {
        color,
        opacity,
        transmission,
        emission,
        metallic: m.metallic,
        roughness: m.roughness,
        ior: m.ior.max(1.0),
        ..Material::new(m.name.clone())
    }
}

/// A body's mesh with one point where its faces meet, each corner keeping its face's normal, and
/// the materials its faces' slots name.
fn welded(body: &GlbBody) -> Result<(Mesh, Vec<usize>)> {
    let source = &body.mesh;
    let mut mesh = Mesh { name: body.name.clone(), starts: vec![0], ..Default::default() };
    let mut places: HashMap<[u64; 3], u32> = HashMap::new();
    let to: Vec<u32> = source
        .positions
        .iter()
        .map(|p| {
            let p = [p.x, p.y, p.z];
            let next = mesh.points.len() as u32;
            *places.entry(p.map(|v| (v + 0.0).to_bits())).or_insert_with(|| {
                mesh.points.push(p);
                next
            })
        })
        .collect();
    let shaded = source.normals.len() == source.positions.len();
    let mut slots: Vec<usize> = Vec::new();
    let mut slot_of: BTreeMap<usize, u32> = BTreeMap::new();
    for (t, triangle) in source.triangle_indices().iter().enumerate() {
        let corner = |i: u32| to.get(i as usize).copied();
        let [Some(a), Some(b), Some(c)] = triangle.map(corner) else {
            return Err(IoError::Invalid(format!("{}: its mesh names a point that is not there", body.name)));
        };
        if a == b || b == c || c == a {
            continue;
        }
        mesh.corners.extend([a, b, c]);
        mesh.starts.push(mesh.corners.len() as u32);
        if shaded {
            mesh.normals.extend(triangle.iter().filter_map(|&i| source.normals.get(i as usize)).map(|n| [n.x, n.y, n.z]));
        }
        let material = source.tri_face.get(t).and_then(|f| body.faces.get(f)).copied().unwrap_or(body.material);
        let next = slots.len() as u32;
        mesh.face_slots.push(*slot_of.entry(material).or_insert_with(|| {
            slots.push(material);
            next
        }));
    }
    mesh.smooth = vec![shaded; mesh.face_count()];
    if slots.len() < 2 {
        mesh.face_slots.clear();
    }
    Ok((mesh, slots))
}

#[cfg(test)]
#[path = "scene_files_tests.rs"]
mod tests;
