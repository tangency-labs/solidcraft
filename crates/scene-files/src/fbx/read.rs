//! An FBX file's objects and their connections as a [`Scene`].

use std::collections::{BTreeMap, HashMap};

use cad_geom::affine::{self, IDENTITY, Matrix};
use cad_geom::trs::{self, ScaleKept, TurnOrder, WorldScale};
use cad_geom::uv_frame::UvFrame;

use solidcraft_color::srgb;

use super::material::{ALPHA_FROM_BRIGHTNESS, PHYSICAL, parameter, physical_channel};
use super::tree::{self, Element, Value};
use crate::scene::{Room, cut, file_name, last_part};
use crate::{Channel, ColorLayer, Error, Layer, Map, Material, Mesh, Node, Result, Scene, ShapeKey, Texture, UvLayer, limits};

/// Longest name kept, in bytes: many objects may be named after one.
const LONGEST_NAME: usize = 512;
/// Most links followed. A few links to shared objects can stand for very many ways through a file.
const MAX_FOLLOWED: usize = 20_000_000;
/// Most things a file is said to leave out.
const MAX_NOTES: usize = 100;

/// `Properties70`, by name.
type Settings<'a> = HashMap<&'a str, &'a [Value]>;

struct Object<'a> {
    element: &'a Element,
    name: String,
    /// The kind within its class (`Mesh`, `Shape`, `BlendShapeChannel`).
    kind: String,
    settings: Settings<'a>,
    /// What a file of this version means when a setting is left out.
    defaults: Option<&'a Settings<'a>>,
}

impl Object<'_> {
    fn setting(&self, name: &str) -> Option<&[Value]> {
        self.settings.get(name).or_else(|| self.defaults?.get(name)).copied()
    }

    fn real(&self, name: &str) -> Option<f64> {
        self.setting(name)?.first()?.real().filter(|x| x.is_finite())
    }

    fn vector(&self, name: &str) -> Option<[f64; 3]> {
        match self.setting(name)? {
            [x, y, z, ..] => Some([x.real()?, y.real()?, z.real()?]).filter(|v| v.iter().all(|x| x.is_finite())),
            _ => None,
        }
    }

    fn radians(&self, name: &str) -> [f64; 3] {
        self.vector(name).unwrap_or([0.0; 3]).map(f64::to_radians)
    }
}

fn settings(element: &Element) -> Settings<'_> {
    let Some(list) = element.child("Properties70") else { return HashMap::new() };
    list.all("P")
        .filter_map(|p| match p.values.as_slice() {
            [Value::Text(name), _, _, _, rest @ ..] => Some((std::str::from_utf8(name).ok()?, rest)),
            _ => None,
        })
        .collect()
}

/// An object's name without its class, which the binary form writes after it and the text form
/// before.
fn plain_name(value: Option<&Value>) -> String {
    let text = value.and_then(Value::text).unwrap_or_default();
    let name = match text.split_once("\0\u{1}") {
        Some((name, _)) => name,
        None => text.split_once("::").map_or(text.as_str(), |(_, name)| name),
    };
    cut(name, LONGEST_NAME).to_string()
}

/// The name of a mesh's layer, which a texture names it by.
fn layer_name(text: Option<String>) -> String {
    text.map(|name| cut(&name, LONGEST_NAME).to_string()).unwrap_or_default()
}

/// Links from a child object to its parent, by id, each with the parent's setting it drives.
#[derive(Default)]
struct Links {
    below: HashMap<i64, Vec<(i64, Option<String>)>>,
    above: HashMap<i64, Vec<i64>>,
}

impl Links {
    fn read(top: &Element) -> Self {
        let mut out = Self::default();
        for c in top.child("Connections").into_iter().flat_map(|c| c.all("C")) {
            let id = |at| c.value(at).and_then(Value::int);
            let (Some(child), Some(parent)) = (id(1), id(2)) else { continue };
            out.below.entry(parent).or_default().push((child, c.value(3).and_then(Value::text)));
            out.above.entry(child).or_default().push(parent);
        }
        out
    }

    fn below(&self, id: i64) -> &[(i64, Option<String>)] {
        self.below.get(&id).map_or(&[], Vec::as_slice)
    }
}

struct Reader<'a> {
    objects: BTreeMap<i64, Object<'a>>,
    /// Ids in the order of the file.
    order: Vec<i64>,
    links: Links,
    /// Links that may still be followed.
    follow: usize,
    scene: Scene,
    /// What its meshes may still hold.
    room: Room,
    meshes: HashMap<i64, Option<usize>>,
    materials: HashMap<i64, usize>,
    textures: HashMap<i64, usize>,
    /// Each node's place in the scene.
    places: HashMap<i64, usize>,
    /// The file says what Blender's do: a material's reflection is how metallic it is, and a
    /// texture's shift is the one of the texture coordinates.
    blender: bool,
}

/// Reads an FBX file. Of an image that is not in the file the scene has only the name.
///
/// # Errors
/// The file is not an FBX one of version 7, is damaged, or is over the size limits.
pub fn read(bytes: &[u8]) -> Result<Scene> {
    if bytes.len() > super::MAX_FBX_BYTES {
        return Err(Error::Limit("the FBX file is over 1 GB".into()));
    }
    let (_, top) = tree::read(bytes)?;
    let templates: HashMap<String, Settings<'_>> = top
        .child("Definitions")
        .into_iter()
        .flat_map(|d| d.all("ObjectType"))
        .filter_map(|t| Some((t.value(0)?.text()?, settings(t.child("PropertyTemplate")?))))
        .collect();
    let mut objects = BTreeMap::new();
    let mut order = Vec::new();
    for element in top.child("Objects").map(|o| o.children.as_slice()).unwrap_or_default() {
        let Some(id) = element.value(0).and_then(Value::int) else { continue };
        let object = Object {
            element,
            name: plain_name(element.value(1)),
            kind: element.value(2).and_then(Value::text).unwrap_or_default(),
            settings: settings(element),
            defaults: templates.get(&element.name),
        };
        if objects.insert(id, object).is_none() {
            order.push(id);
        }
    }
    let mut r = Reader {
        objects,
        order,
        links: Links::read(&top),
        follow: MAX_FOLLOWED,
        scene: Scene::default(),
        room: Room::default(),
        meshes: HashMap::new(),
        materials: HashMap::new(),
        textures: HashMap::new(),
        places: HashMap::new(),
        blender: [top.child_text("Creator"), top.child("FBXHeaderExtension").and_then(|h| h.child_text("Creator"))]
            .into_iter()
            .flatten()
            .any(|c| c.starts_with("Blender") || c.starts_with("SolidCraft")),
    };
    let alone = r.nodes()?;
    r.layers(&alone);
    let global = top.child("GlobalSettings").map(settings).unwrap_or_default();
    let scene = r.scene.in_frame(&frame(&global)?)?.without_unit_scale()?;
    scene.check()?;
    Ok(scene)
}

/// The change from the file's frame, which says what axis is up, to the front and to the side, to
/// the scene's.
fn frame(global: &Settings<'_>) -> Result<Matrix> {
    let number = |name: &str| global.get(name).and_then(|v| v.first()).and_then(Value::real);
    let unit = number("UnitScaleFactor").filter(|u| *u > 0.0 && u.is_finite()).unwrap_or(1.0);
    let axis = |name: &str, default: usize| match number(name) {
        Some(n) if n == 0.0 || n == 1.0 || n == 2.0 => n as usize,
        _ => default,
    };
    let sign = |name: &str| if number(name).is_some_and(|s| s < 0.0) { -1.0 } else { 1.0 };
    let (up, front, side) = (axis("UpAxis", 1), axis("FrontAxis", 2), axis("CoordAxis", 0));
    if up == front || front == side || side == up {
        return Err(Error::Invalid("the FBX file names one axis twice".into()));
    }
    // Where each of the file's axes goes: X is to the side, Z up, and the viewer on the front, -Y.
    let mut rows = [[0.0; 3]; 3];
    for (at, target, s) in
        [(side, [1.0, 0.0, 0.0], sign("CoordAxisSign")), (up, [0.0, 0.0, 1.0], sign("UpAxisSign")), (front, [0.0, -1.0, 0.0], sign("FrontAxisSign"))]
    {
        if let Some(row) = rows.get_mut(at) {
            *row = target.map(|v: f64| v * s);
        }
    }
    // The file gives its unit in centimetres.
    Ok(affine::concat(&affine::from_axes(rows, [0.0; 3]), &trs::scale_matrix([unit * 10.0; 3])))
}

/// A node's own placement, as the FBX SDK's help gives it, read right to left:
/// T · Roff · Rp · Rpre · R · Rpost⁻¹ · Rp⁻¹ · Soff · Sp · S · Sp⁻¹; and the turn in it.
fn placement(o: &Object<'_>) -> (Matrix, Matrix) {
    let vector = |name: &str| o.vector(name).unwrap_or([0.0; 3]);
    let back = |name: &str| vector(name).map(|v| -v);
    // The FBX SDK takes a file that does not say for one that has no turns beside its own; but one
    // that writes such turns and does not say means them, as ufbx reads it too.
    let turned = o.real("RotationActive") != Some(0.0);
    let order = match o.real("RotationOrder").map(|n| n as i64) {
        Some(1) => TurnOrder::Xzy,
        Some(2) => TurnOrder::Yzx,
        Some(3) => TurnOrder::Yxz,
        Some(4) => TurnOrder::Zxy,
        Some(5) => TurnOrder::Zyx,
        _ => TurnOrder::Xyz,
    };
    let turn = trs::turns_matrix(o.radians("Lcl Rotation"), if turned { order } else { TurnOrder::Xyz });
    let (before, after) = if turned {
        let post = trs::turns_matrix(o.radians("PostRotation"), TurnOrder::Xyz);
        (trs::inverse(&post).unwrap_or(IDENTITY), trs::turns_matrix(o.radians("PreRotation"), TurnOrder::Xyz))
    } else {
        (IDENTITY, IDENTITY)
    };
    let whole = [
        affine::translation_of(back("ScalingPivot")),
        trs::scale_matrix(scaling(o)),
        affine::translation_of(vector("ScalingPivot")),
        affine::translation_of(vector("ScalingOffset")),
        affine::translation_of(back("RotationPivot")),
        before,
        turn,
        after,
        affine::translation_of(vector("RotationPivot")),
        affine::translation_of(vector("RotationOffset")),
        affine::translation_of(vector("Lcl Translation")),
    ]
    .iter()
    .fold(IDENTITY, |m, next| affine::concat(&m, next));
    (whole, affine::concat(&affine::concat(&before, &turn), &after))
}

fn scaling(o: &Object<'_>) -> [f64; 3] {
    o.vector("Lcl Scaling").unwrap_or([1.0; 3])
}

/// How a node takes its parent's scale; `None` when it does as every other format has it, turned
/// with the parent.
fn kept_scale(o: &Object<'_>) -> Option<ScaleKept> {
    match o.real("InheritType")? as i64 {
        0 => Some(ScaleKept::BeforeTurn),
        2 => Some(ScaleKept::WithoutParents),
        _ => None,
    }
}

/// Where a node's mesh sits in it, which its children do not follow.
fn mesh_placement(o: &Object<'_>) -> Option<Matrix> {
    let parts = [o.vector("GeometricScaling"), o.vector("GeometricRotation"), o.vector("GeometricTranslation")];
    let m = affine::concat(
        &affine::concat(&trs::scale_matrix(parts[0].unwrap_or([1.0; 3])), &trs::turns_matrix(o.radians("GeometricRotation"), TurnOrder::Xyz)),
        &affine::translation_of(parts[2].unwrap_or([0.0; 3])),
    );
    (parts.iter().any(Option::is_some) && m != IDENTITY).then_some(m)
}

impl Reader<'_> {
    fn note(&mut self, text: &str) {
        if self.scene.notes.len() < MAX_NOTES && !self.scene.notes.iter().any(|note| note == text) {
            self.scene.notes.push(text.to_string());
        }
    }

    fn is(&self, id: i64, class: &str, kind: &str) -> bool {
        self.objects.get(&id).is_some_and(|o| o.element.name == class && (kind.is_empty() || o.kind == kind))
    }

    /// The objects of a class linked below `id`, in the order of the file, each with the setting it
    /// drives.
    fn driving(&mut self, id: i64, class: &str, kind: &str) -> Result<Vec<(i64, Option<String>)>> {
        let below = self.links.below(id);
        let left = self.follow.checked_sub(below.len());
        self.follow = left.ok_or_else(|| Error::Limit("the FBX file links its objects in too many ways".into()))?;
        Ok(below.iter().filter(|(child, _)| self.is(*child, class, kind)).cloned().collect())
    }

    /// The objects of a class linked below `id`, in the order of the file.
    fn linked(&mut self, id: i64, class: &str, kind: &str) -> Result<Vec<i64>> {
        Ok(self.driving(id, class, kind)?.into_iter().map(|(child, _)| child).collect())
    }

    /// The nodes, each after its parent; gives whether each is shown whatever is above it.
    fn nodes(&mut self) -> Result<Vec<bool>> {
        let mut alone = Vec::new();
        let models: Vec<i64> = self.order.iter().copied().filter(|id| self.is(*id, "Model", "")).collect();
        if models.len() > limits::MAX_NODES {
            return Err(Error::Limit(format!("more than {} objects", limits::MAX_NODES)));
        }
        // A node hangs from the first node it is linked to, and from the scene without one.
        let parent_of: HashMap<i64, i64> =
            models.iter().filter_map(|id| Some((*id, *self.links.above.get(id)?.iter().find(|p| self.is(**p, "Model", ""))?))).collect();
        let mut children: HashMap<i64, Vec<i64>> = HashMap::new();
        for id in &models {
            if let Some(parent) = parent_of.get(id) {
                children.entry(*parent).or_default().push(*id);
            }
        }
        let mut waiting: Vec<i64> = models.iter().rev().copied().filter(|id| !parent_of.contains_key(id)).collect();
        let (mut bones, mut views) = (false, false);
        let mut scales: Vec<WorldScale> = Vec::new();
        while let Some(id) = waiting.pop() {
            let Some(object) = self.objects.get(&id) else { continue };
            let ((mut local, turn), kind) = (placement(object), object.kind.clone());
            let parent = parent_of.get(&id).and_then(|p| self.places.get(p)).copied();
            let above = parent.and_then(|p| scales.get(p)).copied().unwrap_or(WorldScale::NONE);
            // One below a parent with no size has no size either way.
            if let Some(placed) = kept_scale(object).filter(|_| parent.is_some()).and_then(|kept| above.placed(&local, &turn, kept)) {
                local = placed;
            }
            scales.push(above.below(&local, &turn, scaling(object)));
            let mut node = Node { local, parent, ..Node::new(object.name.clone()) };
            node.visible = object.real("Visibility").is_none_or(|v| v > 0.0);
            alone.push(object.real("Visibility Inheritance") == Some(0.0));
            let offset = mesh_placement(object);
            bones |= matches!(kind.as_str(), "LimbNode" | "Limb" | "Root");
            views |= matches!(kind.as_str(), "Camera" | "CameraStereo" | "CameraSwitcher" | "Light");
            for material in self.linked(id, "Material", "")? {
                let at = self.material(material)?;
                node.slots.push(Some(at));
            }
            if let Some(geometry) = self.linked(id, "Geometry", "Mesh")?.first() {
                node.mesh = self.mesh(*geometry)?;
                if let (Some(mesh), Some(m)) = (node.mesh, offset) {
                    node.mesh = Some(self.room.copy(&mut self.scene.meshes, mesh, |mesh| mesh.moved(&m))?);
                }
            } else if !self.linked(id, "Geometry", "")?.is_empty() {
                self.note("curves and surfaces in the FBX file are not read, only its meshes");
            }
            self.places.insert(id, self.scene.nodes.len());
            self.scene.nodes.push(node);
            waiting.extend(children.get(&id).into_iter().flatten().rev());
        }
        if self.places.len() < models.len() {
            self.note("some objects of the FBX file are their own parents and were left out");
        }
        if bones {
            self.note("bones are not read: a mesh they bend is in its rest shape");
        }
        if views {
            self.note("cameras and lights are not read");
        }
        if self.order.iter().any(|id| self.is(*id, "AnimationCurve", "")) {
            self.note("animation is not read");
        }
        Ok(alone)
    }

    fn mesh(&mut self, id: i64) -> Result<Option<usize>> {
        if let Some(done) = self.meshes.get(&id) {
            return Ok(*done);
        }
        let Some(object) = self.objects.get(&id) else { return Ok(None) };
        let name = if object.name.is_empty() {
            let above = self.links.above.get(&id).into_iter().flatten().find_map(|p| self.objects.get(p));
            above.map(|o| o.name.clone()).unwrap_or_default()
        } else {
            object.name.clone()
        };
        let mut mesh = shape(object.element, &name, &mut self.room)?;
        if let Some(mesh) = &mut mesh {
            self.keys(id, mesh)?;
        }
        if !self.linked(id, "Deformer", "Skin")?.is_empty() {
            self.note("bone weights are not read");
        }
        let at = mesh.map(|mesh| {
            self.scene.meshes.push(mesh);
            self.scene.meshes.len() - 1
        });
        self.meshes.insert(id, at);
        Ok(at)
    }

    /// The mesh's blend shapes as shape keys.
    fn keys(&mut self, mesh_id: i64, mesh: &mut Mesh) -> Result<()> {
        for deformer in self.linked(mesh_id, "Deformer", "BlendShape")? {
            for channel in self.linked(deformer, "Deformer", "BlendShapeChannel")? {
                let shapes = self.linked(channel, "Geometry", "Shape")?;
                let Some(object) = self.objects.get(&channel) else { continue };
                // The last shape of a channel is the one at full weight.
                let Some(shape) = shapes.last().and_then(|id| self.objects.get(id)) else { continue };
                let percent = object.real("DeformPercent").or_else(|| object.element.reals("DeformPercent").first().copied()).unwrap_or(0.0);
                let (points, moved) = (shape.element.ints("Indexes"), shape.element.reals("Vertices"));
                // Several channels may name one shape.
                self.room.take_key(points.len().max(moved.len() / 3))?;
                let offsets = points
                    .into_iter()
                    .zip(moved.as_chunks::<3>().0)
                    .filter_map(|(at, offset)| Some((u32::try_from(at).ok()?, *offset)))
                    .filter(|(at, offset)| (*at as usize) < mesh.points.len() && *offset != [0.0; 3])
                    .collect();
                mesh.keys.push(ShapeKey { name: object.name.clone(), offsets, weight: percent / 100.0 });
                if shapes.len() > 1 {
                    self.note("a blend shape with steps between its ends is read as its last step");
                }
            }
        }
        Ok(())
    }

    fn material(&mut self, id: i64) -> Result<usize> {
        if let Some(done) = self.materials.get(&id) {
            return Ok(*done);
        }
        let mut material = Material::new("");
        if let Some(o) = self.objects.get(&id) {
            material = look(o, self.blender);
        }
        for (texture, drives) in self.driving(id, "Texture", "")? {
            let Some(drives) = drives else { continue };
            let channel = match drives.as_str() {
                "DiffuseColor" | "DiffuseFactor" | "Maya|baseColor" | "Maya|TEX_color_map" => Some(Channel::Color),
                "NormalMap" | "Bump" | "BumpFactor" | "Maya|normalCamera" | "Maya|TEX_normal_map" => Some(Channel::Normal),
                "EmissiveColor" | "EmissiveFactor" | "Maya|emissionColor" | "Maya|TEX_emissive_map" => Some(Channel::Emission),
                "TransparentColor" | "TransparencyFactor" | "Opacity" | "Maya|opacity" => Some(Channel::Opacity),
                "ReflectionFactor" | "ReflectionColor" | "Maya|metalness" | "Maya|TEX_metallic_map" => Some(Channel::Metallic),
                "Shininess" | "ShininessExponent" | "Maya|specularRoughness" | "Maya|TEX_roughness_map" => Some(Channel::Roughness),
                "AmbientColor" | "AmbientFactor" | "Maya|TEX_ao_map" => Some(Channel::Occlusion),
                // A physical material's, which it has beside FBX's own or in their place.
                other => physical_channel(other),
            };
            let Some(channel) = channel else {
                let text = format!("a texture on \"{}\" ({}) is not read", material.name, cut(&drives, LONGEST_NAME));
                self.note(&text);
                continue;
            };
            if let Some(map) = self.map(texture, channel)? {
                material.maps.entry(channel).or_insert(map);
            }
        }
        if let Some(o) = self.objects.get(&id)
            && let Some(map) = material.maps.get_mut(&Channel::Normal)
        {
            map.strength = o.real("BumpFactor").filter(|v| *v >= 0.0).unwrap_or(1.0);
        }
        self.scene.materials.push(material);
        self.materials.insert(id, self.scene.materials.len() - 1);
        Ok(self.scene.materials.len() - 1)
    }

    fn map(&mut self, id: i64, channel: Channel) -> Result<Option<Map>> {
        let videos = self.linked(id, "Video", "")?;
        let Some(o) = self.objects.get(&id) else { return Ok(None) };
        let mut map = Map::new(0);
        // The file places the texture on the coordinates; a map places the coordinates on the texture.
        let [width, height, _] = o.vector("Scaling").unwrap_or([1.0; 3]).map(|v| if v == 0.0 { 1.0 } else { v });
        let [across, up, _] = o.vector("Translation").unwrap_or([0.0; 3]);
        let turn = o.radians("Rotation")[2];
        let placed = if self.blender {
            Some(UvFrame { scale: [1.0 / width, 1.0 / height], turn, offset: [across, up] })
        } else {
            UvFrame { scale: [width, height], turn, offset: [across, up] }.inverse()
        }
        .filter(UvFrame::is_finite);
        map.place(placed.unwrap_or(UvFrame::IDENTITY));
        map.uv = o.setting("UVSet").and_then(|v| v.first()).map(|v| layer_name(v.text())).filter(|s| !s.is_empty() && s != "default");
        // A material has one alpha: its colour texture's own, unless a separate image is given,
        // whose brightness it is when the file says so.
        let brightness = o.setting("AlphaSource").and_then(|v| v.first()).and_then(Value::int) == Some(ALPHA_FROM_BRIGHTNESS)
            || o.element.child_text("Texture_Alpha_Source").is_some_and(|s| s.ends_with("Intensity"));
        if channel == Channel::Opacity && !brightness {
            map.pick = crate::Pick::Alpha;
        }
        let name = o.name.clone();
        let mut paths: Vec<String> = ["RelativeFilename", "FileName"].iter().filter_map(|n| o.element.child_text(n)).collect();
        if placed.is_none() {
            self.note(&format!("the image \"{name}\" is turned and stretched in a way that is not read"));
        }
        // Several textures may show one image.
        let key = videos.first().copied().unwrap_or(id);
        if let Some(done) = self.textures.get(&key) {
            map.texture = *done;
            return Ok(Some(map));
        }
        let mut bytes = Vec::new();
        if let Some(video) = self.objects.get(&key).filter(|_| !videos.is_empty()) {
            if let Some(Value::Raw(raw)) = video.element.child("Content").and_then(|c| c.value(0)) {
                bytes = raw.clone();
            }
            paths.extend(["RelativeFilename", "Filename", "FileName"].iter().filter_map(|n| video.element.child_text(n)));
        }
        let shown = paths.iter().find(|p| !p.is_empty()).map(|p| last_part(p)).unwrap_or_default();
        let file = file_name(shown, "Texture.png");
        map.texture = self.scene.textures.len();
        self.scene.textures.push(Texture { name: if name.is_empty() { file.clone() } else { name }, file, bytes: bytes.into() });
        self.textures.insert(key, map.texture);
        Ok(Some(map))
    }

    /// Display layers, by the objects linked to them. Of a node in `alone`, what is above it hides
    /// nothing.
    fn layers(&mut self, alone: &[bool]) {
        for id in self.order.clone() {
            if !self.is(id, "CollectionExclusive", "DisplayLayer") {
                continue;
            }
            let Some(o) = self.objects.get(&id) else { continue };
            let shown = o.real("Show").is_none_or(|v| v != 0.0);
            let at = self.scene.layers.len();
            self.scene.layers.push(Layer { name: o.name.clone(), parent: None, visible: shown });
            for (member, _) in self.links.below(id) {
                if let Some(node) = self.places.get(member).and_then(|i| self.scene.nodes.get_mut(*i)) {
                    node.layers.push(at);
                }
            }
        }
        // Here a layer hides what is below its objects too.
        let of_layers = self.scene.in_shown_layers();
        let (mut layers, mut shown) = (Vec::with_capacity(alone.len()), Vec::with_capacity(alone.len()));
        for ((node, alone), of_layers) in self.scene.nodes.iter().zip(alone).zip(of_layers) {
            let above = node.parent.filter(|_| !alone);
            let of = |list: &[bool]| above.and_then(|p| list.get(p)).copied().unwrap_or(true);
            layers.push(of_layers && (!node.layers.is_empty() || of(&layers)));
            shown.push(node.visible && of(&shown));
        }
        let some_alone = alone.contains(&true);
        for ((node, layer), shown) in self.scene.nodes.iter_mut().zip(layers).zip(shown) {
            node.drawn = layer || !node.layers.is_empty();
            if some_alone {
                (node.visible, node.drawn) = (true, node.drawn && shown);
            }
        }
    }
}

/// A material's colours and numbers, from its Phong or Lambert ones or the PBR ones a program adds.
fn look(o: &Object<'_>, blender: bool) -> Material {
    let mut m = Material::new(o.name.clone());
    let first = |names: &[&str]| names.iter().find_map(|n| o.real(n));
    let factor = |name: &str| o.real(name).unwrap_or(1.0);
    let unit = |x: f64| x.clamp(0.0, 1.0);
    if let Some(c) = ["Maya|base_color", "Maya|baseColor", "DiffuseColor"].iter().find_map(|n| o.vector(n)) {
        m.color = c.map(|v| unit(v * unit(factor("DiffuseFactor"))));
    }
    if let Some(c) = o.vector("EmissiveColor") {
        m.emission = c.map(|v| (v * factor("EmissiveFactor")).max(0.0));
    }
    m.opacity = match (o.real("Opacity"), o.real("TransparencyFactor"), o.vector("TransparentColor")) {
        (Some(opacity), _, _) => unit(opacity),
        // Blender writes the base colour here, and how transparent in the factor.
        (None, Some(t), _) if blender => 1.0 - unit(t),
        (None, Some(t), Some(c)) => 1.0 - unit(t * (c[0] + c[1] + c[2]) / 3.0),
        (None, Some(t), None) => 1.0 - unit(t),
        _ => 1.0,
    };
    // A Phong exponent as a roughness: 100 (1 - r)², as Blender's files have it.
    let shine = first(&["ShininessExponent", "Shininess"]).filter(|s| *s >= 0.0).map(|s| 1.0 - unit((s / 100.0).sqrt()));
    if let Some(roughness) = first(&["Maya|roughness", "Maya|specularRoughness"]).map(unit).or(shine) {
        m.roughness = roughness;
    }
    let metal = first(&["Maya|metallic", "Maya|metalness"]).or_else(|| o.real("ReflectionFactor").filter(|_| blender));
    m.metallic = metal.map_or(0.0, unit);
    if [o.real("3dsMax|ClassIDa"), o.real("3dsMax|ClassIDb")] == PHYSICAL.map(|id| Some(id as f64)) {
        physical(o, &mut m);
    }
    m
}

/// The numbers of a 3ds Max Physical Material, which it has beside FBX's own.
fn physical(o: &Object<'_>, m: &mut Material) {
    let real = |name: &str| o.real(&parameter(name));
    let unit = |x: f64| x.clamp(0.0, 1.0);
    if let Some(c) = o.vector(&parameter("base_color")) {
        m.color = c.map(|v| unit(v * unit(real("base_weight").unwrap_or(1.0))));
    }
    let inverse = real("roughness_inv").is_some_and(|v| v != 0.0);
    m.roughness = real("roughness").map_or(m.roughness, |r| if inverse { 1.0 - unit(r) } else { unit(r) });
    m.metallic = real("metalness").map_or(m.metallic, unit);
    m.ior = real("trans_ior").filter(|v| *v >= 1.0).unwrap_or(m.ior);
    // A file for Unity says how faded a surface is in both ways.
    if real("cutout").is_some() || o.real("Opacity").is_none() {
        m.opacity = real("cutout").map_or(1.0, unit);
        m.transmission = real("transparency").map_or(0.0, unit);
    }
}

/// The values of one layer of a mesh, one per corner.
struct PerCorner<'a> {
    layer: &'a Element,
    by: String,
    indices: Option<Vec<i64>>,
}

impl<'a> PerCorner<'a> {
    fn new(layer: &'a Element, index: &str) -> Self {
        let direct = layer.child_text("ReferenceInformationType").is_none_or(|r| r == "Direct");
        Self { layer, by: layer.child_text("MappingInformationType").unwrap_or_default(), indices: (!direct).then(|| layer.ints(index)) }
    }

    /// The value of each corner by its place, its point and its face; `None` when the layer is
    /// mapped in a way that has none, or an index leads nowhere.
    fn values<const N: usize>(&self, name: &str, mesh: &Mesh) -> Option<Vec<[f64; N]>> {
        let numbers = self.layer.reals(name);
        let values = numbers.as_chunks::<N>().0;
        let mut out = Vec::with_capacity(mesh.corners.len());
        for (face, corners) in mesh.faces().enumerate() {
            for corner in corners {
                let at = match self.by.as_str() {
                    "ByPolygonVertex" => corner,
                    "ByVertice" | "ByVertex" => *mesh.corners.get(corner)? as usize,
                    "ByPolygon" => face,
                    "AllSame" => 0,
                    _ => return None,
                };
                let at = match &self.indices {
                    Some(indices) => usize::try_from(*indices.get(at)?).ok()?,
                    None => at,
                };
                out.push(*values.get(at)?);
            }
        }
        Some(out)
    }
}

/// A mesh from its `Geometry` element; `None` when it has no faces.
fn shape(element: &Element, name: &str, room: &mut Room) -> Result<Option<Mesh>> {
    let points = element.reals("Vertices").as_chunks::<3>().0.to_vec();
    let indices = element.ints("PolygonVertexIndex");
    room.take_shape(points.len(), indices.len())?;
    // A layer that says one thing for all corners is small in the file, and as large as others here.
    for _ in element.all("LayerElementUV").chain(element.all("LayerElementColor")) {
        room.take_layer(indices.len())?;
    }
    let mut mesh = Mesh { name: name.into(), points, starts: vec![0], ..Default::default() };
    // The corners each kept corner and face had in the file, whose layers count them all.
    let (mut kept, mut kept_faces, mut face, mut file_face) = (Vec::new(), Vec::new(), Vec::new(), 0usize);
    for (at, &index) in indices.iter().enumerate() {
        // A face's last corner is written as its complement.
        let point = if index < 0 { !index } else { index };
        let point = u32::try_from(point).ok().filter(|p| (*p as usize) < mesh.points.len());
        face.push((at, point.ok_or_else(|| Error::Invalid(format!("\"{name}\" has a face corner at no point")))?));
        if index < 0 {
            if face.len() >= 3 {
                kept.extend(face.iter().map(|(at, _)| *at));
                mesh.corners.extend(face.iter().map(|(_, p)| *p));
                mesh.starts.push(mesh.corners.len() as u32);
                kept_faces.push(file_face);
            }
            face.clear();
            file_face += 1;
        }
    }
    if mesh.corners.is_empty() {
        return Ok(None);
    }
    layers(element, &mut mesh, indices.len(), &kept, &kept_faces);
    Ok(Some(mesh))
}

/// Normals, texture coordinates, colours, smoothing and material slots. The layers count every
/// corner and face of the file, `kept` and `kept_faces` those of the mesh.
fn layers(element: &Element, mesh: &mut Mesh, corners: usize, kept: &[usize], kept_faces: &[usize]) {
    // A mesh of all the file's corners and faces, to look the layers up in.
    let whole = kept.len() == corners;
    let file = if whole { None } else { Some(all_corners(element)) };
    let shape = file.as_ref().unwrap_or(mesh);
    fn pick<T: Copy>(values: Option<Vec<T>>, kept: &[usize]) -> Option<Vec<T>> {
        let values = values?;
        if values.len() == kept.len() { Some(values) } else { kept.iter().map(|&k| values.get(k).copied()).collect() }
    }
    let normals = element.child("LayerElementNormal").and_then(|l| pick(PerCorner::new(l, "NormalsIndex").values::<3>("Normals", shape), kept));
    let uvs: Vec<UvLayer> = element
        .all("LayerElementUV")
        .filter_map(|l| {
            let coords = pick(PerCorner::new(l, "UVIndex").values::<2>("UV", shape), kept)?;
            Some(UvLayer { name: layer_name(l.child_text("Name")), coords })
        })
        .collect();
    let colors: Vec<ColorLayer> = element
        .all("LayerElementColor")
        .filter_map(|l| {
            let colors = pick(PerCorner::new(l, "ColorIndex").values::<4>("Colors", shape), kept)?;
            // Colours are as a picker shows them (sRGB).
            let linear = |[r, g, b, a]: [f64; 4]| [srgb::decode(r), srgb::decode(g), srgb::decode(b), a];
            Some(ColorLayer { name: layer_name(l.child_text("Name")), colors: colors.into_iter().map(linear).collect() })
        })
        .collect();
    let mut slots = Vec::new();
    if let Some(l) = element.child("LayerElementMaterial") {
        let of = l.ints("Materials");
        let same = l.child_text("MappingInformationType").as_deref() == Some("AllSame");
        slots = kept_faces.iter().map(|&f| of.get(if same { 0 } else { f }).and_then(|&n| u32::try_from(n).ok()).unwrap_or(0)).collect();
        if slots.iter().all(|&s| s == 0) {
            slots.clear();
        }
    }
    let mut smooth = Vec::new();
    if let Some(l) = element.child("LayerElementSmoothing") {
        let of = l.ints("Smoothing");
        let by_face = l.child_text("MappingInformationType").as_deref() == Some("ByPolygon");
        smooth = kept_faces.iter().map(|&f| if by_face { of.get(f).is_some_and(|&s| s != 0) } else { true }).collect();
    }
    mesh.normals = normals
        .map(|n| n.into_iter().map(|n| cad_geom::vector::length_and_unit(n).map_or([0.0, 0.0, 1.0], |(_, unit)| unit)).collect())
        .unwrap_or_default();
    if smooth.is_empty() && !mesh.normals.is_empty() {
        smooth = vec![true; kept_faces.len()];
    }
    (mesh.uvs, mesh.colors, mesh.face_slots, mesh.smooth) = (uvs, colors, slots, smooth);
}

/// The corners of a mesh with every face the file writes, the ones with fewer than three corners
/// too, for looking its layers up.
fn all_corners(element: &Element) -> Mesh {
    let mut mesh = Mesh { starts: vec![0], ..Default::default() };
    for index in element.ints("PolygonVertexIndex") {
        mesh.corners.push(u32::try_from(if index < 0 { !index } else { index }).unwrap_or(0));
        if index < 0 {
            mesh.starts.push(mesh.corners.len() as u32);
        }
    }
    mesh
}
