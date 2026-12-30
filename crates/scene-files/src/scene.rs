//! The scene every format is read into and written from: plain data, in millimetres with Z up,
//! X to the right and Y away from the viewer (right-handed).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use cad_geom::affine::{self, IDENTITY, Matrix};
use cad_geom::uv_frame::UvFrame;
use cad_geom::{polygon_normals, trs, vector};

use crate::{Error, Result, limits};

/// Two axes of a node closer to square than this cosine are square: single-precision files
/// round a turned scale by less.
const SQUARE: f64 = 1e-5;

/// A file's objects, what they are made of and how they are grouped.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene {
    pub name: String,
    /// The objects; each comes after its parent.
    pub nodes: Vec<Node>,
    pub meshes: Vec<Mesh>,
    pub materials: Vec<Material>,
    pub textures: Vec<Texture>,
    pub layers: Vec<Layer>,
    /// What the file has that this scene does not hold, in words for its user.
    pub notes: Vec<String>,
}

/// An object: a placement in its parent, and the mesh it shows if any.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub name: String,
    pub parent: Option<usize>,
    /// The placement in the parent, as [`cad_geom::affine`] writes maps.
    pub local: Matrix,
    pub mesh: Option<usize>,
    /// The material of each slot the mesh's faces name.
    pub slots: Vec<Option<usize>>,
    /// The layers it is in.
    pub layers: Vec<usize>,
    /// Whether it and the objects below it are shown.
    pub visible: bool,
    /// Whether its own mesh is; the objects below it are shown all the same.
    pub drawn: bool,
}

impl Node {
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into(), parent: None, local: IDENTITY, mesh: None, slots: Vec::new(), layers: Vec::new(), visible: true, drawn: true }
    }
}

/// A polygon mesh. What it holds per corner follows the order of `corners`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesh {
    pub name: String,
    pub points: Vec<[f64; 3]>,
    /// Where each face's corners start in `corners`, then where the last one's end.
    pub starts: Vec<u32>,
    /// The point at each corner, anticlockwise seen from outside.
    pub corners: Vec<u32>,
    /// A shading normal per corner; empty when the file has none.
    pub normals: Vec<[f64; 3]>,
    /// Whether each face is shaded smoothly; empty when every face is flat.
    pub smooth: Vec<bool>,
    pub uvs: Vec<UvLayer>,
    pub colors: Vec<ColorLayer>,
    /// The material slot of each face; empty when all are in the first.
    pub face_slots: Vec<u32>,
    pub keys: Vec<ShapeKey>,
}

/// A named set of texture coordinates, one per corner, with V up.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UvLayer {
    pub name: String,
    pub coords: Vec<[f64; 2]>,
}

/// A named set of linear RGBA colours, one per corner.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ColorLayer {
    pub name: String,
    pub colors: Vec<[f64; 4]>,
}

/// A shape key (FBX and Unity: blend shape): how far it moves points from the mesh's own shape.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShapeKey {
    pub name: String,
    /// The points it moves, in order, each with its displacement at full weight.
    pub offsets: Vec<(u32, [f64; 3])>,
    /// The weight the file shows it at: 1 is full.
    pub weight: f64,
}

/// What a texture drives in a material.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Channel {
    Color,
    Opacity,
    Metallic,
    Roughness,
    Normal,
    Emission,
    Occlusion,
}

/// Which part of a texture's colour a channel reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pick {
    /// The colour, or its brightness for a channel that is one number.
    #[default]
    Color,
    Red,
    Green,
    Blue,
    Alpha,
}

/// A texture put on a channel.
#[derive(Clone, Debug, PartialEq)]
pub struct Map {
    pub texture: usize,
    pub pick: Pick,
    /// The channel is one minus what the texture says (a smoothness map read as roughness).
    pub invert: bool,
    /// The UV layer by name; `None`: the first.
    pub uv: Option<String>,
    /// Texture coordinates are turned by `turn` (radians), after `scale` and before `offset`.
    pub offset: [f64; 2],
    pub scale: [f64; 2],
    pub turn: f64,
    /// How strongly a normal map bends the surface; 1 for other channels.
    pub strength: f64,
}

impl Map {
    pub fn new(texture: usize) -> Self {
        Self { texture, pick: Pick::Color, invert: false, uv: None, offset: [0.0; 2], scale: [1.0; 2], turn: 0.0, strength: 1.0 }
    }

    /// Puts the texture coordinates where `frame` says.
    pub fn place(&mut self, frame: UvFrame) {
        (self.scale, self.turn, self.offset) = (frame.scale, frame.turn, frame.offset);
    }
}

/// A metallic and roughness material. Colours are linear.
#[derive(Clone, Debug, PartialEq)]
pub struct Material {
    pub name: String,
    pub color: [f64; 3],
    pub opacity: f64,
    /// The share of the light that goes through it, bent by `ior`, as through glass.
    pub transmission: f64,
    pub metallic: f64,
    pub roughness: f64,
    pub ior: f64,
    /// The light it gives off: its colour times its strength.
    pub emission: [f64; 3],
    pub maps: BTreeMap<Channel, Map>,
}

impl Material {
    /// How opaque it is for a program that can't bend light: glass is mostly seen through.
    pub fn faded(&self) -> f64 {
        self.opacity * (1.0 - 0.75 * self.transmission)
    }

    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            color: [0.8; 3],
            opacity: 1.0,
            transmission: 0.0,
            metallic: 0.0,
            roughness: 0.5,
            ior: 1.5,
            emission: [0.0; 3],
            maps: BTreeMap::new(),
        }
    }
}

/// An image file.
#[derive(Clone, Debug, PartialEq)]
pub struct Texture {
    pub name: String,
    /// Its file name with its extension.
    pub file: String,
    /// The image file's bytes; empty when it was not found.
    pub bytes: Arc<[u8]>,
}

/// A group of objects (FBX: a display layer).
#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub name: String,
    pub parent: Option<usize>,
    pub visible: bool,
}

impl Mesh {
    pub fn face_count(&self) -> usize {
        self.starts.len().saturating_sub(1)
    }

    /// The corners of each face, as places in `corners`.
    pub fn faces(&self) -> impl Iterator<Item = std::ops::Range<usize>> + '_ {
        self.starts.windows(2).map(|w| w[0] as usize..w[1] as usize)
    }

    /// The points of the face with these corners.
    pub fn face_points(&self, face: std::ops::Range<usize>) -> impl Iterator<Item = [f64; 3]> + '_ {
        self.corners.get(face).unwrap_or_default().iter().filter_map(|&p| self.points.get(p as usize).copied())
    }

    /// The material slot of face `face`.
    pub fn slot(&self, face: usize) -> u32 {
        self.face_slots.get(face).copied().unwrap_or(0)
    }

    /// The shading normals the mesh shows: its own, else worked out from its smooth and flat faces.
    pub fn shown_normals(&self) -> Vec<[f64; 3]> {
        if !self.normals.is_empty() {
            return self.normals.clone();
        }
        polygon_normals::corner_normals(&self.points, &self.starts, &self.corners, &self.smooth)
    }

    /// The points with every shape key at `weight(key)`.
    pub fn posed(&self, weight: impl Fn(&ShapeKey) -> f64) -> Vec<[f64; 3]> {
        let mut points = self.points.clone();
        for key in &self.keys {
            let w = weight(key);
            if w == 0.0 || !w.is_finite() {
                continue;
            }
            for (at, offset) in &key.offsets {
                if let Some(p) = points.get_mut(*at as usize) {
                    *p = affine::translated_point(*p, vector::scaled(*offset, w));
                }
            }
        }
        points
    }

    /// Whether every index and count fits, so a writer may rely on them.
    fn check(&self) -> std::result::Result<(), &'static str> {
        let corners = self.corners.len();
        if self.points.len() > limits::MAX_POINTS || corners > limits::MAX_CORNERS {
            return Err("is too large");
        }
        if self.starts.is_empty() {
            if corners != 0 {
                return Err("has corners in no face");
            }
        } else if self.starts.first() != Some(&0)
            || self.starts.last().map(|&n| n as usize) != Some(corners)
            || self.starts.windows(2).any(|w| w[1] < w[0].saturating_add(3))
        {
            return Err("has a face with fewer than three corners");
        }
        if self.corners.iter().any(|&p| p as usize >= self.points.len()) {
            return Err("has a face corner at no point");
        }
        if self.points.iter().flatten().chain(self.normals.iter().flatten()).any(|v| !v.is_finite()) {
            return Err("has a coordinate that is not a number");
        }
        let faces = self.face_count();
        let per = |n: usize, of: usize| n == 0 || n == of;
        if !per(self.normals.len(), corners)
            || !per(self.smooth.len(), faces)
            || !per(self.face_slots.len(), faces)
            || self.uvs.iter().any(|l| l.coords.len() != corners)
            || self.colors.iter().any(|l| l.colors.len() != corners)
        {
            return Err("has a layer of another length than its corners or faces");
        }
        let finite = self.uvs.iter().flat_map(|l| l.coords.iter().flatten()).chain(self.colors.iter().flat_map(|l| l.colors.iter().flatten()));
        if finite.chain(self.keys.iter().flat_map(|k| k.offsets.iter().flat_map(|(_, o)| o))).any(|v| !v.is_finite()) {
            return Err("has a layer value that is not a number");
        }
        if self.keys.iter().any(|k| !k.weight.is_finite() || k.offsets.iter().any(|(p, _)| *p as usize >= self.points.len())) {
            return Err("has a shape key that moves no point of it");
        }
        Ok(())
    }

    /// Every face turned over, with what its corners hold.
    fn reverse(&mut self) {
        let faces: Vec<_> = self.faces().collect();
        fn turn<T>(faces: &[std::ops::Range<usize>], values: &mut [T]) {
            for face in faces {
                if let Some(face) = values.get_mut(face.clone()) {
                    face.reverse();
                }
            }
        }
        turn(&faces, &mut self.corners);
        turn(&faces, &mut self.normals);
        for layer in &mut self.uvs {
            turn(&faces, &mut layer.coords);
        }
        for layer in &mut self.colors {
            turn(&faces, &mut layer.colors);
        }
    }

    /// Puts every shape key into the shape at its weight, the normals with it.
    pub fn pose(&mut self) {
        let points = self.posed(|key| key.weight);
        if points != self.points && !self.normals.is_empty() {
            self.normals = polygon_normals::moved_normals(&self.points, &points, &self.starts, &self.corners, &self.normals);
        }
        self.points = points;
        self.keys.clear();
    }

    /// The mesh moved by `m`: its points, shape keys and normals, turned over when `m` mirrors.
    pub(crate) fn moved(&mut self, m: &Matrix) {
        let mut turn = *m;
        turn[3] = [0.0, 0.0, 0.0, 1.0];
        for p in &mut self.points {
            *p = affine::apply_point(m, *p);
        }
        for (_, offset) in self.keys.iter_mut().flat_map(|k| &mut k.offsets) {
            *offset = affine::apply_point(&turn, *offset);
        }
        let axes = [0, 1, 2].map(|i| [m[i][0], m[i][1], m[i][2]]);
        let normal = affine::normal_matrix(axes);
        for n in &mut self.normals {
            *n = vector::unit_or_z(affine::apply_point(&normal, *n));
        }
        if affine::linear_determinant(m) < 0.0 {
            self.reverse();
        }
    }
}

impl Scene {
    /// Each node's placement in the world.
    pub fn worlds(&self) -> Vec<Matrix> {
        let mut out: Vec<Matrix> = Vec::with_capacity(self.nodes.len());
        for node in &self.nodes {
            let above = node.parent.and_then(|p| out.get(p)).unwrap_or(&IDENTITY);
            out.push(affine::concat(&node.local, above));
        }
        out
    }

    /// Whether each node is visible: it and every node above it.
    pub(crate) fn reached(&self) -> Vec<bool> {
        let mut out: Vec<bool> = Vec::with_capacity(self.nodes.len());
        for node in &self.nodes {
            out.push(node.visible && node.parent.and_then(|p| out.get(p)).copied().unwrap_or(true));
        }
        out
    }

    /// Whether each node is in a shown layer, or in none.
    pub(crate) fn in_shown_layers(&self) -> Vec<bool> {
        let mut layers = Vec::with_capacity(self.layers.len());
        for layer in &self.layers {
            layers.push(layer.visible && layer.parent.and_then(|p| layers.get(p)).copied().unwrap_or(true));
        }
        let shown = |n: &Node| n.layers.is_empty() || n.layers.iter().any(|&l| layers.get(l).copied().unwrap_or(true));
        self.nodes.iter().map(shown).collect()
    }

    /// Whether each node's own mesh is seen: it is drawn, no node above it is hidden, and one of its
    /// layers is shown if it has any.
    pub fn shown(&self) -> Vec<bool> {
        self.nodes.iter().zip(self.reached()).zip(self.in_shown_layers()).map(|((n, reached), layer)| n.drawn && reached && layer).collect()
    }

    /// The scene for a program whose layers hide nothing: what a layer hides here is not drawn.
    pub(crate) fn hidden_without_layers(mut self) -> Self {
        let layers = self.in_shown_layers();
        for (node, layer) in self.nodes.iter_mut().zip(layers) {
            node.drawn &= layer;
        }
        self
    }

    /// The scene in another frame: `change` takes a point of this one to the other.
    ///
    /// # Errors
    /// `change` flattens space, or a placement or a point is too large to hold.
    pub fn in_frame(mut self, change: &Matrix) -> Result<Self> {
        for node in &mut self.nodes {
            node.local = trs::in_frame(&node.local, change)
                .filter(|m| m.as_flattened().iter().all(|v| v.is_finite()))
                .ok_or_else(|| Error::Invalid(format!("{}: its placement can't be worked out", node.name)))?;
        }
        for mesh in &mut self.meshes {
            mesh.moved(change);
        }
        self.check()?;
        Ok(self)
    }

    /// The scene with each top object that is only enlarged or reduced for its file's unit (100 or
    /// 1/100 along every axis) at its true size instead: its meshes and the objects below it are
    /// that much larger, and nothing moves.
    ///
    /// # Errors
    /// Its meshes would be over the size limits.
    pub(crate) fn without_unit_scale(mut self) -> Result<Self> {
        let mut room = Room::beside(&self.meshes)?;
        let mut factors: Vec<f64> = Vec::with_capacity(self.nodes.len());
        let mut sized: BTreeMap<(usize, u64), usize> = BTreeMap::new();
        for node in &mut self.nodes {
            let factor = match node.parent {
                Some(parent) => factors.get(parent).copied().unwrap_or(1.0),
                None => trs::Trs::of(&node.local, SQUARE).map_or(1.0, |parts| {
                    let whole = |unit: f64| parts.scale.iter().all(|s| (s.abs() / unit - 1.0).abs() < SQUARE);
                    [100.0, 0.01].into_iter().find(|unit| whole(*unit)).unwrap_or(1.0)
                }),
            };
            factors.push(factor);
            if factor == 1.0 {
                continue;
            }
            // A top object gives its size up; one below keeps its own and moves with its parent's.
            let [grow, shrink] = [factor, 1.0 / factor].map(|f| trs::scale_matrix([f; 3]));
            node.local = affine::concat(&shrink, &node.local);
            if node.parent.is_some() {
                node.local = affine::concat(&node.local, &grow);
            }
            if let Some(at) = node.mesh {
                let place = match sized.get(&(at, factor.to_bits())) {
                    Some(done) => *done,
                    None => room.copy(&mut self.meshes, at, |mesh| mesh.moved(&grow))?,
                };
                sized.insert((at, factor.to_bits()), place);
                node.mesh = Some(place);
            }
        }
        Ok(self.without_unused_meshes())
    }

    /// The scene with only the meshes its nodes show.
    fn without_unused_meshes(mut self) -> Self {
        let used: BTreeSet<usize> = self.nodes.iter().filter_map(|n| n.mesh).collect();
        let places: BTreeMap<usize, usize> = used.iter().enumerate().map(|(to, from)| (*from, to)).collect();
        for node in &mut self.nodes {
            node.mesh = node.mesh.and_then(|m| places.get(&m).copied());
        }
        let mut at = 0;
        self.meshes.retain(|_| {
            at += 1;
            used.contains(&(at - 1))
        });
        self
    }

    /// The scene with no sheared node, for a `program` that keeps a position, a rotation and a
    /// scale: such a node goes to the top with its shape as it is seen. Returns what it says of
    /// each.
    ///
    /// # Errors
    /// Its meshes would be over the size limits.
    pub(crate) fn without_shear(mut self, program: &str) -> Result<(Self, Vec<String>)> {
        let mut room = Room::beside(&self.meshes)?;
        let (worlds, reached) = (self.worlds(), self.reached());
        let mut notes = Vec::new();
        let mut flat = BTreeSet::new();
        for i in 0..self.nodes.len() {
            let Some(node) = self.nodes.get_mut(i) else { break };
            let world = worlds.get(i).copied().unwrap_or(IDENTITY);
            // Under a node that went to the top with no placement of its own, the world is the local one.
            if node.parent.is_some_and(|p| flat.contains(&p)) {
                node.local = world;
            }
            if trs::Trs::of(&node.local, SQUARE).is_some() {
                continue;
            }
            flat.insert(i);
            notes.push(format!("\"{}\" is skewed, which {program} can't place: it is written at the top with its shape as seen", node.name));
            node.parent = None;
            node.local = IDENTITY;
            // Nothing above it hides it any more.
            node.visible = reached.get(i).copied().unwrap_or(true);
            if let Some(at) = node.mesh {
                node.mesh = Some(room.copy(&mut self.meshes, at, |mesh| mesh.moved(&world))?);
            }
        }
        Ok((self, notes))
    }

    /// The parts of a node's placement; [`Scene::without_shear`] makes sure there are some.
    pub(crate) fn parts(node: &Node) -> trs::Trs {
        trs::Trs::of(&node.local, 1.0).unwrap_or(trs::Trs::IDENTITY)
    }

    /// Checks every index, count and number, so that writers and importers may rely on them.
    ///
    /// # Errors
    /// Which object is wrong and how.
    pub fn check(&self) -> Result<()> {
        let bad = |name: &str, why: &str| Error::Invalid(format!("\"{name}\" {why}"));
        if self.nodes.len() > limits::MAX_NODES || self.materials.len() > limits::MAX_NODES || self.layers.len() > limits::MAX_NODES {
            return Err(Error::Limit(format!("more than {} objects", limits::MAX_NODES)));
        }
        for mesh in &self.meshes {
            mesh.check().map_err(|why| bad(&mesh.name, why))?;
        }
        Room::beside(&self.meshes)?;
        let mut depth: Vec<usize> = Vec::with_capacity(self.nodes.len());
        for (i, node) in self.nodes.iter().enumerate() {
            if node.parent.is_some_and(|p| p >= i) {
                return Err(bad(&node.name, "comes before its parent"));
            }
            let level = node.parent.and_then(|p| depth.get(p)).map_or(0, |d| d + 1);
            if level > limits::MAX_DEPTH {
                return Err(Error::Limit(format!("objects nested more than {} deep", limits::MAX_DEPTH)));
            }
            depth.push(level);
            if !node.local.as_flattened().iter().all(|v| v.is_finite()) {
                return Err(bad(&node.name, "has a placement that is not a number"));
            }
            if node.mesh.is_some_and(|m| m >= self.meshes.len())
                || node.slots.iter().flatten().any(|&m| m >= self.materials.len())
                || node.layers.iter().any(|&l| l >= self.layers.len())
            {
                return Err(bad(&node.name, "names a mesh, material or layer that is not there"));
            }
        }
        if self.layers.iter().enumerate().any(|(i, l)| l.parent.is_some_and(|p| p >= i)) {
            return Err(Error::Invalid("a layer comes before its parent".into()));
        }
        for m in &self.materials {
            let numbers = [m.opacity, m.transmission, m.metallic, m.roughness, m.ior].into_iter().chain(m.color).chain(m.emission);
            let maps = m.maps.values().flat_map(|t| [t.offset[0], t.offset[1], t.scale[0], t.scale[1], t.turn, t.strength]);
            if numbers.chain(maps).any(|v| !v.is_finite()) || m.maps.values().any(|t| t.texture >= self.textures.len()) {
                return Err(bad(&m.name, "is a material with a value that is not a number or a texture that is not there"));
            }
        }
        Ok(())
    }

    /// The scene with only its nodes that show a mesh and the nodes above them.
    pub fn without_empty_nodes(mut self) -> Self {
        let mut keep = vec![false; self.nodes.len()];
        for (i, node) in self.nodes.iter().enumerate().rev() {
            if node.mesh.is_some()
                && let Some(k) = keep.get_mut(i)
            {
                *k = true;
            }
            if keep.get(i) == Some(&true)
                && let Some(k) = node.parent.and_then(|p| keep.get_mut(p))
            {
                *k = true;
            }
        }
        let mut place = Vec::with_capacity(keep.len());
        let mut next = 0;
        for &k in &keep {
            place.push(k.then_some(next));
            next += usize::from(k);
        }
        let mut kept = keep.iter();
        self.nodes.retain(|_| kept.next() == Some(&true));
        for node in &mut self.nodes {
            node.parent = node.parent.and_then(|p| place.get(p).copied().flatten());
        }
        self
    }
}

/// What a layer of texture coordinates or colours counts as beside its values, and a shape key beside
/// its points. Very many that say nothing are large too: this is a million layers, and 200,000 keys.
pub(crate) const LAYER_COST: usize = 160;
pub(crate) const KEY_COST: usize = 450;

/// What a scene's meshes may still hold. A file can show one mesh many times in ways that each need
/// a copy, so room is taken before a copy is made.
#[derive(Debug, PartialEq)]
pub struct Room {
    pub points: usize,
    pub corners: usize,
    pub layer_corners: usize,
    pub key_points: usize,
}

impl Default for Room {
    fn default() -> Self {
        Self {
            points: limits::MAX_POINTS,
            corners: limits::MAX_CORNERS,
            layer_corners: limits::MAX_LAYER_CORNERS,
            key_points: limits::MAX_KEY_POINTS,
        }
    }
}

impl Room {
    /// What is left beside `meshes`.
    ///
    /// # Errors
    /// They are over the size limits.
    pub fn beside(meshes: &[Mesh]) -> Result<Self> {
        let mut room = Self::default();
        meshes.iter().try_for_each(|mesh| room.take(mesh))?;
        Ok(room)
    }

    /// Takes room for all a mesh holds.
    ///
    /// # Errors
    /// There is not as much.
    pub fn take(&mut self, mesh: &Mesh) -> Result<()> {
        self.take_shape(mesh.points.len(), mesh.corners.len())?;
        (0..mesh.uvs.len() + mesh.colors.len()).try_for_each(|_| self.take_layer(mesh.corners.len()))?;
        mesh.keys.iter().try_for_each(|key| self.take_key(key.offsets.len()))
    }

    /// Takes room for a mesh with this many points and face corners.
    ///
    /// # Errors
    /// There is not as much.
    pub fn take_shape(&mut self, points: usize, corners: usize) -> Result<()> {
        let left = self.points.checked_sub(points).zip(self.corners.checked_sub(corners));
        (self.points, self.corners) = left.ok_or_else(|| Error::Limit("its meshes together are too large".into()))?;
        Ok(())
    }

    /// Takes room for texture coordinates or colours at this many corners.
    ///
    /// # Errors
    /// There is not as much.
    pub fn take_layer(&mut self, corners: usize) -> Result<()> {
        let left = self.layer_corners.checked_sub(corners.saturating_add(LAYER_COST));
        self.layer_corners = left.ok_or_else(|| Error::Limit("its texture coordinates and colours together are too large".into()))?;
        Ok(())
    }

    /// Takes room for a shape key that says where this many points go.
    ///
    /// # Errors
    /// There is not as much.
    pub fn take_key(&mut self, points: usize) -> Result<()> {
        let left = self.key_points.checked_sub(points.saturating_add(KEY_COST));
        self.key_points = left.ok_or_else(|| Error::Limit("its shape keys together are too large".into()))?;
        Ok(())
    }

    /// Adds a copy of the mesh at `at`, changed by `change`; gives its place.
    ///
    /// # Errors
    /// It is not there, or there is no room for another.
    pub fn copy(&mut self, meshes: &mut Vec<Mesh>, at: usize, change: impl FnOnce(&mut Mesh)) -> Result<usize> {
        let mesh = meshes.get(at).ok_or_else(|| Error::Invalid("an object shows a mesh that is not there".into()))?;
        self.take(mesh)?;
        let mut mesh = mesh.clone();
        change(&mut mesh);
        meshes.push(mesh);
        Ok(meshes.len() - 1)
    }
}

/// Names that differ from each other: the first of a name keeps it, later ones get a number
/// (`Bolt.001`).
pub(crate) struct Names {
    taken: HashSet<String>,
    /// The last number each name was given.
    numbers: HashMap<String, u32>,
    /// The longest name, in bytes.
    longest: usize,
    /// Whether capitals make a name another.
    cased: bool,
}

impl Default for Names {
    /// Names that can be files' too: of any length, and no two alike but for capitals.
    fn default() -> Self {
        Self { taken: HashSet::new(), numbers: HashMap::new(), longest: usize::MAX, cased: false }
    }
}

impl Names {
    /// Names of at most `longest` bytes, which capitals make differ.
    pub fn up_to(longest: usize) -> Self {
        Self { longest, cased: true, ..Self::default() }
    }

    /// `name` (or `fallback` when it is blank), shortened to fit and numbered when it is taken.
    pub fn unique(&mut self, name: &str, fallback: &str) -> String {
        self.with_end(if name.trim().is_empty() { fallback } else { name }, "")
    }

    /// The name of the image file `file` beside others.
    pub fn image(&mut self, file: &str) -> String {
        let (stem, extension) = file.rsplit_once('.').unwrap_or((file, "png"));
        self.with_end(&file_name(stem, "Texture"), &format!(".{}", file_name(cut(extension, 16), "png")))
    }

    /// `name` before `end`, with a number between them when that is taken.
    pub fn with_end(&mut self, name: &str, end: &str) -> String {
        let cased = self.cased;
        let told = |name: &str| if cased { name.to_string() } else { name.to_lowercase() };
        let fitted = |end: &str| format!("{}{end}", cut(name, self.longest.saturating_sub(end.len())));
        let mut out = fitted(end);
        if self.taken.insert(told(&out)) {
            return out;
        }
        // On from the last number, so that many of one name are not all tried again.
        let number = self.numbers.entry(told(&fitted(&format!(".000{end}")))).or_default();
        while !self.taken.insert(told(&out)) {
            *number += 1;
            out = fitted(&format!(".{number:03}{end}"));
        }
        out
    }
}

/// The start of `text` that is at most `bytes` long.
pub(crate) fn cut(text: &str, bytes: usize) -> &str {
    let mut end = bytes.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.get(..end).unwrap_or(text)
}

/// The longest name a file gets, in bytes, which leaves room for a number and an extension: file
/// systems take 255 in all.
const LONGEST_FILE_NAME: usize = 200;

/// `name` as a file's: without what file systems refuse, never blank or a device's name.
pub(crate) fn file_name(name: &str, fallback: &str) -> String {
    let clean: String = cut(name, LONGEST_FILE_NAME)
        .chars()
        .map(|c| if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c })
        .collect();
    let clean = clean.trim().trim_matches('.').trim();
    let stem = clean.split('.').next().unwrap_or(clean).to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.ends_with(|c: char| c.is_ascii_digit()));
    if clean.is_empty() || device { fallback.to_string() } else { clean.to_string() }
}

/// The last part of a path written on any system.
pub(crate) fn last_part(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}
