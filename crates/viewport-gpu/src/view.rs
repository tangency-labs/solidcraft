//! The viewport's drawing: shaded triangles and screen-space wide lines with a depth buffer,
//! the section cap, surface analysis, reference images and supersampling, as render pipelines on
//! any wgpu device. The desktop and web viewport draws through it (an `egui_wgpu` paint callback
//! hands it the device and the pass); headless pictures draw through it offscreen
//! ([`crate::capture`]). Geometry is uploaded when a scene changes; each frame only the camera
//! uniform changes. A frame that would draw the same picture as the last is blitted from that
//! picture's texture instead, so a still view costs nothing to show again. Where the device runs
//! compute shaders, opaque bodies are drawn straight from their display plans: the plan is
//! evaluated on the GPU into the vertex buffer the pass draws (see [`PlannedBody`]), with nothing
//! built or read back on the CPU.

use solidcraft_viewport::vec::Vec3Ops;
use std::sync::{Arc, Mutex};

use cad_values::Vec3;
pub use solidcraft_viewport::MAX_SECTION_PLANES;

use crate::environment::Environment;
pub use crate::environment::expect_classic;
use crate::pbr;

mod ao;
pub mod bead_texture;
pub use ao::GroundAo;
mod cell_occlusion;
mod clouds;
mod edges;
mod gl_shader;
mod gpu_cull;
mod hiz;
mod indirect;
pub use clouds::{CELL_SIZE, Cell, CloudFilter, CloudStyle, ColorMode, FILTERS, GpuCloud, cloud_cell};
pub mod ground_shadow;
mod motions;
use motions::MotionTable;
pub use motions::{MAX_MOTIONS, MOTIONS_PER_ROW, MotionRows, Motions, UNMOVED, UNMOVED_SLOT};
#[cfg(not(target_arch = "wasm32"))]
mod msaa_check;
mod oit;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod opaque_overdraw_measurement;
mod pass_times;
pub use pass_times::PassTimes;
mod product_highlights;
mod slope_bias;
#[cfg(not(target_arch = "wasm32"))]
pub use msaa_check::MsaaCheck;

/// Triangle vertex: position (3 × f32), normal (3 × f32), palette index (u32) at
/// [`TRI_COLOR_AT`], and a value at [`TRI_VALUE_AT`] (an `f32`'s bits, or [`NO_VALUE`]) that
/// [`solidcraft_viewport::AnalysisMode::Values`] colours by.
pub const TRI_SIZE: usize = 32;
/// Where a triangle vertex keeps its palette index.
pub const TRI_COLOR_AT: usize = 24;
/// Where a triangle vertex keeps its value.
pub const TRI_VALUE_AT: usize = 28;
/// A triangle vertex's value word when it has no value (a NaN's bits no producer writes).
pub const NO_VALUE: u32 = u32::MAX;
pub const PBR_SIZE: usize = pbr::VERTEX_SIZE;
/// Line instance: a, b (3 × f32 each), palette index (u32), width in pixels (f32).
pub const LINE_SIZE: usize = 32;
/// Placement of an [`InstancedMesh`]: the rows of its rigid move (3 × 4 f32; a point's x, y and z
/// are each row's dot product with (p, 1)), then its palette index (u32), then its edges' and its
/// hidden edges' palette indices (u32 each; drawn from [`InstancedMesh::edges`]), then the slot of
/// the motion it is drawn moved by (u32, at [`INSTANCE_MOTION_AT`]).
pub const INSTANCE_SIZE: usize = 64;
/// Where a placement keeps its motion slot ([`UNMOVED_SLOT`]: the one its palette entry names).
/// Copies of a part placed many times share their palette entries, so each copy's own motion is
/// named here.
pub const INSTANCE_MOTION_AT: usize = 60;
/// Model edges drawn this wide (pixels), as a body's edges in its block are. The shader knows a
/// model edge by this exact width (`MODEL_EDGE`) and draws it lighter where the studio lights the faces.
pub const EDGE_WIDTH: f32 = 1.3;
/// Hidden model edges drawn this wide (pixels).
pub const HIDDEN_EDGE_WIDTH: f32 = 1.0;

/// An index into a scene's [`Palette`]. Deliberately not convertible from a colour: every
/// producer must go through a palette, and the compiler should say so.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(transparent)]
pub struct PaletteIndex(pub u32);

/// How many palette entries fit on one texel row: the shader reads `x = i & 2047`,
/// `y = i >> 11`. A power of two keeps the lookup a shift and a mask.
pub const PALETTE_WIDTH: u32 = 2048;
/// Most palette entries a scene may carry (2048 × 512): the palette is an `Rgba32Uint` texture
/// (`downlevel_defaults`/WebGL2 have no storage buffers in the vertex stage).
pub const MAX_PALETTE: usize = 1 << 20;
/// Set in a placement's palette index word (never a real index: [`MAX_PALETTE`] is far below
/// it) for the one placement a whole-body hover lights in the model's own draw: the instanced
/// shaders take the entry without it and add the hover tint ([`Frame::hover_tint`]) to its
/// colour, so the body is lit and occluded like the rest and no copy of it is drawn.
pub const HOVER_FLAG: u32 = 1 << 31;

/// sRGB RGBA bytes, looked up in the shader by [`PaletteIndex`].
///
/// The first [`Palette::stable_len`] entries are stable for a scene: cached block bytes keep
/// referring to them, so appearance edits only change their values. Entries after that are
/// interned per build for ephemeral geometry (grids, highlights, sketch, previews).
///
/// A stable entry also carries the section hatch of the body it colours
/// (`solidcraft_viewport::hatch`): none, the cap's own hatch, unless the scene hatches by part.
/// An entry that colours part of a body apart from it (a painted face) carries the body's colour
/// too, so a section cuts the whole body in one colour ([`Palette::set_cut`]).
#[derive(Clone, Debug, Default)]
pub struct Palette {
    entries: Vec<[u8; 4]>,
    /// The interned entries by colour and motion slot.
    lookup: std::collections::HashMap<([u8; 4], u32), u32, std::hash::BuildHasherDefault<PaletteHasher>>,
    stable_len: usize,
    /// Per entry, 1 + its body's hatch, or 0 for the cap's own (empty: 0 for every entry).
    hatches: Vec<u8>,
    /// Per entry, the colour a section cuts its body in, alpha 255; `[0; 4]` or past the end:
    /// the entry's own.
    cuts: Vec<[u8; 4]>,
    /// Per entry, the slot of the motion its body is drawn moved by ([`Motions`]); entries past
    /// its end have none ([`UNMOVED_SLOT`]).
    motions: Vec<u32>,
    /// PBR materials by palette index ([`Material`]); entries past its end, or with no
    /// material, are not PBR. Only the product preview has any.
    materials: Vec<Material>,
    /// Per entry, whether it draws the edges of a solid body ([`Palette::set_solid`]); entries past
    /// its end do not.
    solid: Vec<bool>,
}

/// An opaque PBR surface for the entry of the same index: its linear base colour, metallic
/// fraction, roughness and dielectric IOR, as `fs_pbr` reads them. `pbr` false: none.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Material {
    pub base: [f32; 3],
    pub metallic: f32,
    pub roughness: f32,
    pub ior: f32,
    pub pbr: bool,
    /// Lit on both sides: where the eye sees the face's back, it is lit as its front (an open
    /// sheet's back would otherwise be black). Off for solids, which never show their back.
    pub two_sided: bool,
    /// The axis a turned face was cut about, as a lathe leaves it: a point on it and its
    /// direction, in the scene's frame. Brushed metal's grooves run around it (rings on a round
    /// face, circles on a flat face across it). `None`: the shader picks a world axis.
    pub turn: Option<[[f32; 3]; 2]>,
    /// The face is a sphere about `turn`'s point: its grooves are rings of latitude about the axis.
    pub sphere: bool,
    /// The cone the face lies on: its axis's direction (either way) in the scene's frame and the
    /// angle between axis and side in radians. Its outline is drawn only where the cone turns
    /// away from the eye. Kept without a finish too (`pbr` false). `None`: the shader guesses.
    pub cone: Option<([f32; 3], f32)>,
}

/// Texel rows a palette row of materials takes in the material texture ([`Material::texels`]).
const MATERIAL_TEXEL_ROWS: u32 = 4;

impl Material {
    /// The surface `s` as the shader takes it.
    pub fn of(s: &solidcraft_viewport::surface::OpaqueSurface) -> Material {
        let base = s.base_color().to_f32();
        Material {
            base,
            metallic: s.metallic() as f32,
            roughness: s.roughness() as f32,
            ior: s.dielectric_ior() as f32,
            pbr: true,
            two_sided: false,
            turn: None,
            sphere: false,
            cone: None,
        }
    }

    /// Its texels in the material texture: base and flag, the optical parameters, then the turn
    /// axis's point (w 1 when there is one) and direction, which is a cone's axis too (w its
    /// half-angle, 0 for no cone).
    fn texels(&self) -> [[f32; 4]; MATERIAL_TEXEL_ROWS as usize] {
        let (axis, half_angle) = self.cone.unwrap_or_default();
        // A cone's face is turned about the cone's axis: one direction serves both.
        let [at, along] = self.turn.unwrap_or([[0.0; 3], axis]);
        [
            [self.base[0], self.base[1], self.base[2], if self.pbr { 1.0 } else { 0.0 }],
            [self.metallic, self.roughness, self.ior, if self.two_sided { 1.0 } else { 0.0 }],
            [
                at[0],
                at[1],
                at[2],
                match (self.turn.is_some(), self.sphere) {
                    (false, _) => 0.0,
                    (true, false) => 1.0,
                    (true, true) => 2.0,
                },
            ],
            [along[0], along[1], along[2], half_angle],
        ]
    }
}

impl Palette {
    /// A palette whose entries are all stable (the model scene's body/face slots).
    pub fn with_stable(entries: Vec<[u8; 4]>) -> Palette {
        Palette {
            stable_len: entries.len(),
            entries,
            lookup: Default::default(),
            hatches: Vec::new(),
            cuts: Vec::new(),
            motions: Vec::new(),
            materials: Vec::new(),
            solid: Vec::new(),
        }
    }

    /// This palette with each entry's motion slot by index (entries past `motions` have none).
    /// A slot the table does not have counts as none.
    pub fn with_motions(mut self, mut motions: Vec<u32>) -> Palette {
        motions.truncate(self.entries.len());
        motions.iter_mut().filter(|slot| **slot >= MAX_MOTIONS).for_each(|slot| *slot = UNMOVED_SLOT);
        self.motions = motions;
        // Interned colours are looked up by their slot too: keyed by the slots they now have.
        let slots = &self.motions;
        self.lookup = self
            .lookup
            .values()
            .filter_map(|i| Some(((*self.entries.get(*i as usize)?, slots.get(*i as usize).copied().unwrap_or(UNMOVED_SLOT)), *i)))
            .collect();
        self
    }

    /// The slot of the motion entry `i`'s body is drawn moved by ([`UNMOVED_SLOT`]: none).
    pub fn motion(&self, i: PaletteIndex) -> u32 {
        self.motions.get(i.0 as usize).copied().unwrap_or(UNMOVED_SLOT)
    }

    /// Draw what entry `i` colours moved by the motion in `slot`; `false` when the palette has
    /// no such entry or the table no such slot.
    pub fn set_motion(&mut self, i: PaletteIndex, slot: u32) -> bool {
        let at = i.0 as usize;
        if at >= self.entries.len() || slot >= MAX_MOTIONS {
            return false;
        }
        let was = self.motion(i);
        if was == slot {
            return true;
        }
        if self.motions.len() <= at {
            self.motions.resize(at + 1, UNMOVED_SLOT);
        }
        let Some(held) = self.motions.get_mut(at) else { return false };
        *held = slot;
        // An interned entry is found again under the slot it now names, not the one it had.
        if at >= self.stable_len
            && let Some(rgba) = self.entries.get(at).copied()
            && self.lookup.get(&(rgba, was)) == Some(&i.0)
        {
            self.lookup.remove(&(rgba, was));
            self.lookup.insert((rgba, slot), i.0);
        }
        true
    }

    /// This palette with PBR `materials` by index.
    pub fn with_materials(mut self, materials: Vec<Material>) -> Palette {
        self.materials = materials;
        self
    }

    /// An entry of its own for `rgba`: a colour that already has an entry gets another one, so
    /// two bodies of the same colour with different finishes do not share one. The palette looks
    /// its entries up by colour, so this entry is not found by one: a colour interned later gets
    /// an entry of its own.
    ///
    /// `None` at [`MAX_PALETTE`]: the palette is full, so no entry is given and none is written.
    /// The caller then draws the colour with the entry it already has, as [`Palette::intern`]
    /// does, and leaves every entry's finish as it is.
    pub fn own_entry(&mut self, rgba: [u8; 4]) -> Option<PaletteIndex> {
        if self.entries.len() >= MAX_PALETTE {
            return None;
        }
        let i = u32::try_from(self.entries.len()).unwrap_or(0);
        self.entries.push(rgba);
        Some(PaletteIndex(i))
    }

    /// An entry's PBR finish (`Material::default()`: none). The list grows to reach the entry, so
    /// the entries before it have none.
    pub fn set_material(&mut self, i: PaletteIndex, material: Material) {
        let at = i.0 as usize;
        if self.materials.len() <= at {
            self.materials.resize(at + 1, Material::default());
        }
        if let Some(slot) = self.materials.get_mut(at) {
            *slot = material;
        }
    }

    /// The PBR materials by palette index.
    pub fn materials(&self) -> &[Material] {
        &self.materials
    }

    /// Where the stable entries end and the per-build interned ones begin.
    pub fn stable_len(&self) -> usize {
        self.stable_len
    }

    pub fn entries(&self) -> &[[u8; 4]] {
        &self.entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The colour at `i`, if the palette has it.
    pub fn get(&self, i: PaletteIndex) -> Option<[u8; 4]> {
        self.entries.get(i.0 as usize).copied()
    }

    /// Set an entry's colour; `false` when the index is out of range. Stable entries are updated
    /// in place (what appearance and theme edits do); interned entries keep their lookup current.
    pub fn set(&mut self, i: PaletteIndex, rgba: [u8; 4]) -> bool {
        let at = i.0 as usize;
        let ephemeral = at >= self.stable_len;
        let motion = self.motion(i);
        let Some(slot) = self.entries.get_mut(at) else { return false };
        if ephemeral {
            self.lookup.remove(&(*slot, motion));
        }
        *slot = rgba;
        if ephemeral {
            self.lookup.insert((rgba, motion), i.0);
        }
        true
    }

    /// A colour's index in the per-build section, appended when it is new. At [`MAX_PALETTE`]
    /// the first entry stands in: far past what any real scene interns, and never a panic.
    pub fn intern(&mut self, rgba: [u8; 4]) -> PaletteIndex {
        self.intern_moved(rgba, UNMOVED_SLOT)
    }

    /// [`Palette::intern`] for geometry that belongs to a body drawn moved by the motion in
    /// `slot` (a face or an edge lit on it): the colour's entry for that slot, so what it colours
    /// moves with the body. A slot the table does not have counts as none. At [`MAX_PALETTE`]
    /// the first entry stands in, as for `intern`: its geometry is then drawn as that entry's is
    /// (a palette whose first entry names no slot, as the model's is, draws it unmoved).
    pub fn intern_moved(&mut self, rgba: [u8; 4], slot: u32) -> PaletteIndex {
        let slot = if slot < MAX_MOTIONS { slot } else { UNMOVED_SLOT };
        if let Some(&i) = self.lookup.get(&(rgba, slot)) {
            return PaletteIndex(i);
        }
        if self.entries.len() >= MAX_PALETTE {
            return PaletteIndex(0);
        }
        let i = u32::try_from(self.entries.len()).unwrap_or(0);
        self.entries.push(rgba);
        self.lookup.insert((rgba, slot), i);
        self.set_motion(PaletteIndex(i), slot);
        PaletteIndex(i)
    }

    /// Give stable entry `i` (a body's colour) that body's section hatch; `false` when `i` is not
    /// a stable entry.
    pub fn set_hatch(&mut self, i: PaletteIndex, hatch: solidcraft_viewport::hatch::Hatch) -> bool {
        let at = i.0 as usize;
        if at >= self.stable_len {
            return false;
        }
        if self.hatches.len() < self.stable_len {
            self.hatches.resize(self.stable_len, 0);
        }
        match self.hatches.get_mut(at) {
            Some(slot) => {
                *slot = hatch.0.saturating_add(1);
                true
            }
            None => false,
        }
    }

    /// The section hatch entry `i` was given ([`Palette::set_hatch`]), if any.
    pub fn hatch(&self, i: PaletteIndex) -> Option<solidcraft_viewport::hatch::Hatch> {
        self.hatches.get(i.0 as usize).and_then(|h| h.checked_sub(1)).map(solidcraft_viewport::hatch::Hatch)
    }

    /// Cut what entry `i` colours in the colour `body` where a section cuts it open; `false` when
    /// the palette has no such entry.
    pub fn set_cut(&mut self, i: PaletteIndex, body: [u8; 4]) -> bool {
        let at = i.0 as usize;
        if at >= self.entries.len() {
            return false;
        }
        if self.cuts.len() <= at {
            self.cuts.resize(at + 1, [0; 4]);
        }
        let Some(held) = self.cuts.get_mut(at) else { return false };
        let [r, g, b, _] = body;
        *held = [r, g, b, 255];
        true
    }

    /// Say whether entry `i` draws the edges of a closed body whose faces are all drawn and opaque:
    /// the shader then leaves out the edges the body itself hides ([`sided_width`]). Entry 0 stays
    /// as it is: every body shares it once the palette is full, so it speaks for none of them.
    pub fn set_solid(&mut self, i: PaletteIndex, solid: bool) {
        let at = i.0 as usize;
        if at == 0 || at >= self.entries.len() || (!solid && at >= self.solid.len()) {
            return;
        }
        if self.solid.len() <= at {
            self.solid.resize(at + 1, false);
        }
        if let Some(held) = self.solid.get_mut(at) {
            *held = solid;
        }
    }

    /// Whether entry `i` draws a solid body's edges ([`Palette::set_solid`]).
    pub fn is_solid(&self, i: PaletteIndex) -> bool {
        self.solid.get(i.0 as usize).copied().unwrap_or(false)
    }

    /// Entry `i` as the shader's `Rgba32Uint` texel: the rgba bytes packed little-endian, then
    /// 1 + its hatch (0: the cap's own) in the low byte with its motion slot above it and
    /// the top bit for a solid body's edges ([`Palette::set_solid`]), then its
    /// cut colour's bytes (0: its own), then 0.
    fn texel(&self, i: usize) -> [u32; 4] {
        let colour = self.entries.get(i).map_or(0, |[r, g, b, a]| u32::from_le_bytes([*r, *g, *b, *a]));
        let motion = self.motions.get(i).copied().unwrap_or(UNMOVED_SLOT);
        let solid = u32::from(self.solid.get(i).copied().unwrap_or(false)) << 31;
        let cut = self.cuts.get(i).copied().map_or(0, u32::from_le_bytes);
        [colour, u32::from(self.hatches.get(i).copied().unwrap_or(0)) | (motion << 8) | solid, cut, 0]
    }
}

/// The width slot of a lifted line ([`GpuScene::lifted_line`]): the top bit set (a plain line's
/// width is a positive `f32`, whose top bit is clear), the width in eighths of a pixel (7 bits,
/// up to 15.9 px), and the two faces' normals in octahedral form (6 bits a component). The
/// shader reads the slot as `u32` so the bits arrive as they are.
pub fn lifted_width(width: f32, normals: [[f32; 3]; 2]) -> u32 {
    let w = if width.is_finite() { (width * 8.0).round().clamp(1.0, 127.0) as u32 } else { 8 };
    let [a, b] = normals.map(octahedral6);
    0x8000_0000 | (w << 24) | (b << 12) | a
}

/// The width slot of a model edge that says which faces lie beside it (`sides`), so the shader
/// can leave it out where its body hides it: the top bits 0111 (as no plain width has them, and a
/// [`hatch_width`] has 0110), bit 25 set for the thinner edges of a headless picture (1.2 px; else
/// [`EDGE_WIDTH`]), bit 24 for an inner corner, then the two normals as in [`lifted_width`].
pub fn sided_width(sides: &solidcraft_viewport::EdgeSides, thin: bool) -> u32 {
    let [a, b] = sides.normals.map(|n| octahedral6(n.to_f32()));
    0x7000_0000 | (u32::from(thin) << 25) | (u32::from(sides.inner) << 24) | (b << 12) | a
}

/// The width word of a cosmetic thread's stroke ([`GpuScene::hatch_line`]): the top bits 0110 (no line
/// is 2^65 pixels wide, so no plain width has them), then in 14 bits each the diameter of the thread
/// and how far apart its strokes are, in millimetres. Each is an `f32` from 2^-14 up to 2^18 cut to
/// its last 5 exponent bits and its first 9 fraction bits (`hatch_mm` in the shader).
fn hatch_width(apart: f32, diameter: f32) -> u32 {
    let bits = |mm: f32| ((mm.clamp(HATCH_MM[0], HATCH_MM[1]).to_bits() >> 14) - (HATCH_MM[0].to_bits() >> 14)) & 0x3fff;
    0x6000_0000 | (bits(diameter) << 14) | bits(apart)
}
/// The least and the greatest length a [`hatch_width`] holds: 2^-14 mm, and just under 2^18 mm.
const HATCH_MM: [f32; 2] = [1.0 / 16384.0, 262_143.0];

/// A unit normal in octahedral form, 6 bits a component (12 bits); a zero or non-finite
/// normal is 0, which reads back as "unknown".
fn octahedral6(n: [f32; 3]) -> u32 {
    let l1 = n[0].abs() + n[1].abs() + n[2].abs();
    if !(l1.is_finite() && l1 > 1e-6) {
        return 0;
    }
    let (mut x, mut y) = (n[0] / l1, n[1] / l1);
    if n[2] < 0.0 {
        let (ox, oy) = (x, y);
        x = (1.0 - oy.abs()) * ox.signum();
        y = (1.0 - ox.abs()) * oy.signum();
    }
    // 1..=63 (0 kept for "unknown"): -1 → 1, 1 → 63.
    let q = |v: f32| ((v.clamp(-1.0, 1.0) + 1.0) * 31.0).round() as u32 + 1;
    (q(y).min(63) << 6) | q(x).min(63)
}
/// The shader's `U`: the view-projection matrix, 3 `vec4`s, the section's
/// [`MAX_SECTION_PLANES`] planes, 6 more `vec4`s (the last carries the ambient occlusion
/// radius), the 10 analysis colours, their flags, the depth direction, the model matrix, the two
/// whole-body highlight colours, the section hatch colours, the product lights (a flag and
/// count, then 21 lights of 4 `vec4`s), the inverse of the view-projection matrix, each section
/// plane's hatch and the sky (`uniform_bytes`).
const UNIFORM_SIZE: u64 =
    512 + 16 * (2 * MAX_SECTION_PLANES as u64 - 1) + 16 * solidcraft_viewport::hatch::HATCH_COLOURS as u64 + 16 + 21 * 64 + 16 + 64;

/// The identity, column-major: a scene drawn where it was built.
const IDENTITY: [[f32; 4]; 4] = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

/// A body drawn from its display plan, evaluated on the GPU: the plan, and a palette index per
/// face (the plan's face numbering; faces past the end take the last index).
#[derive(Clone)]
pub struct PlannedBody {
    pub plan: Arc<dyn cad_mesh::DisplayPlan>,
    pub face_colors: Vec<PaletteIndex>,
    /// How the whole body is drawn: opaque with the model, or faded or see-through blended
    /// order-independently (only on a renderer that does that: [`GpuTarget::oit`]).
    pub class: TriClass,
    /// The body encloses a volume (a solid, a closed mesh). Only closed bodies take part in a
    /// section's crossing count ([`Cut`]): an open one has no inside, so it neither gets a cap
    /// nor takes one from the body it lies in.
    pub closed: bool,
}

/// What the viewport's last frame drew, counted as it was drawn (the performance overlay, #2548).
/// Triangles and line segments count every pass that draws them, so a section's stencil passes
/// count once each; that is the work the GPU did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DrawStats {
    pub draw_calls: u32,
    pub triangles: u64,
    pub line_segments: u64,
    /// The frame was drawn supersampled and filtered down.
    pub supersampled: bool,
    /// The device refused the memory for a frame (#7296): the view is drawn at a lower
    /// resolution, or with its see-through surfaces sorted.
    pub lowered: bool,
    /// Asked by the UI: time the view's render passes on the GPU (the frame-rate readout is on).
    /// Kept as it is when a frame publishes what it drew.
    pub time_passes: bool,
    /// The GPU time of the view's passes in a recent frame, while `time_passes` and where the
    /// device has timestamp queries.
    pub gpu: Option<PassTimes>,
}

/// What the last scene change uploaded to the GPU, in bytes: what an edit costs beyond the CPU
/// work of building the scene. Counted per scene ([`Renderer::uploads`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UploadStats {
    /// Triangle vertices, index lists and lines: of the blocks and of the scene's own lists, and
    /// the triangles shared by instanced meshes.
    pub geometry: u64,
    /// Placements of instanced meshes.
    pub placements: u64,
    /// Palette rows written.
    pub palette: u64,
    /// Planned bodies' per-vertex palette indices.
    pub planned: u64,
    /// Vertices of planned bodies evaluated again on the GPU (chunks whose plans changed).
    pub evaluated: u64,
}

/// The renderer's last [`DrawStats`], shared with the UI that shows them.
pub type DrawStatsHandle = Arc<Mutex<DrawStats>>;

/// Counts a frame's draw calls as they are made (shared by the drawing closures, hence the cells).
#[derive(Default)]
pub(crate) struct Tally {
    calls: std::cell::Cell<u32>,
    triangles: std::cell::Cell<u64>,
    segments: std::cell::Cell<u64>,
}

impl Tally {
    /// A draw call of `vertices` triangle corners (or indices), `instances` times.
    fn triangles(&self, vertices: u32, instances: u32) {
        self.call();
        self.triangles.set(self.triangles.get().saturating_add(u64::from(vertices / 3) * u64::from(instances)));
    }

    /// Triangles an indirect draw drew (its call counted on its own, [`Tally::call`]).
    fn add_triangles(&self, n: u64) {
        self.triangles.set(self.triangles.get().saturating_add(n));
    }

    /// A draw call of `n` line segments.
    fn segments(&self, n: u32) {
        self.call();
        self.segments.set(self.segments.get().saturating_add(u64::from(n)));
    }

    /// A draw call that counts neither (a full-screen pass).
    fn call(&self) {
        self.calls.set(self.calls.get().saturating_add(1));
    }

    fn stats(&self) -> DrawStats {
        DrawStats { draw_calls: self.calls.get(), triangles: self.triangles.get(), line_segments: self.segments.get(), ..DrawStats::default() }
    }
}

/// A quick hasher for welding (the keys are coordinates' bits, from the design, not chosen to
/// collide): the standard one made welding a 2 M-triangle scan take half a second.
#[derive(Default)]
struct WeldHasher(u64);

impl std::hash::Hasher for WeldHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.write_u32(u32::from(*b));
        }
    }

    fn write_u32(&mut self, x: u32) {
        self.0 = (self.0.rotate_left(5) ^ u64::from(x)).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
}

/// A multiply-and-rotate hasher for [`Palette`]'s lookup, whose keys are four colour bytes and a
/// slot: the standard SipHash cost about 2% of a frame on a busy design, since every face and
/// edge is interned each build. The table is never iterated for output (only rekeyed), so the
/// hash order cannot reach the picture.
#[derive(Default)]
pub(crate) struct PaletteHasher(u64);

impl PaletteHasher {
    const K: u64 = 0x51_7c_c1_b7_27_22_0a_95;

    fn add(&mut self, x: u64) {
        self.0 = (self.0.rotate_left(5) ^ x).wrapping_mul(Self::K);
    }
}

impl std::hash::Hasher for PaletteHasher {
    fn finish(&self) -> u64 {
        // The multiply leaves its entropy in the high bits; the table reads the low ones too.
        self.0.rotate_left(26)
    }

    fn write(&mut self, bytes: &[u8]) {
        let (chunks, rest) = bytes.as_chunks::<8>();
        for c in chunks {
            self.add(u64::from_le_bytes(*c));
        }
        for b in rest {
            self.add(u64::from(*b));
        }
    }

    fn write_u32(&mut self, x: u32) {
        self.add(u64::from(x));
    }

    fn write_usize(&mut self, x: usize) {
        self.add(x as u64);
    }
}

/// A vertex of [`SharedTris`]: position and normal (3 × f32 each).
pub const SHARED_SIZE: usize = 24;

/// A mesh's triangles as an [`InstancedMesh`] draws them: each vertex once, shared by the
/// triangles that meet there, and the triangles as indices into them, so the GPU transforms each
/// vertex once rather than once per triangle corner.
#[derive(Default)]
pub struct SharedTris {
    /// [`SHARED_SIZE`] bytes per vertex, in the part's own frame.
    pub vertices: Vec<u8>,
    /// Three per triangle.
    pub indices: Vec<u32>,
    /// Every triangle is flat (its corners share one normal, as an STL's facets do): vertices
    /// are shared by position alone, and each fragment takes its triangle's own normal.
    pub flat: bool,
    /// The box around the vertices (min, max), in the part's own frame: a placement whose box
    /// is out of the view is not drawn.
    pub bounds: [[f32; 3]; 2],
}

impl SharedTris {
    /// `mesh`'s triangles with their vertices shared: by position and normal, or by position
    /// alone when every triangle is flat.
    pub fn new(mesh: &cad_mesh::Mesh) -> SharedTris {
        let corner = |i: u32| Some((mesh.positions.get(i as usize)?.to_f32(), mesh.normals.get(i as usize)?.to_f32()));
        let bits = |v: [f32; 3]| v.map(|x| (x + 0.0).to_bits());
        let flat = mesh.triangles.iter().all(|t| {
            let [a, b, c] = t.map(|i| corner(i).map(|(_, n)| bits(n)));
            a == b && b == c
        });
        let mut out = SharedTris { flat, ..Default::default() };
        out.indices.reserve_exact(mesh.triangles.len() * 3);
        let mut seen: std::collections::HashMap<[u32; 6], u32, std::hash::BuildHasherDefault<WeldHasher>> =
            std::collections::HashMap::with_capacity_and_hasher(mesh.positions.len() / 2, Default::default());
        for t in &mesh.triangles {
            let [Some(a), Some(b), Some(c)] = t.map(corner) else { continue };
            for (p, n) in [a, b, c] {
                let [x, y, z] = bits(p);
                let [a, b, c] = if flat { [0; 3] } else { bits(n) };
                let next = u32::try_from(out.vertices.len() / SHARED_SIZE).unwrap_or(u32::MAX);
                let index = *seen.entry([x, y, z, a, b, c]).or_insert_with(|| {
                    for v in p.iter().chain(&n) {
                        out.vertices.extend_from_slice(&v.to_le_bytes());
                    }
                    next
                });
                out.indices.push(index);
            }
        }
        out.vertices.shrink_to_fit();
        let mut lo = [f32::INFINITY; 3];
        let mut hi = [f32::NEG_INFINITY; 3];
        for v in 0..out.vertices.len() / SHARED_SIZE {
            let (p, _) = out.vertex(v as u32);
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        out.bounds = [lo, hi];
        out
    }

    /// An indexed mesh whose facets are lit by their own normals. Reuse its existing vertex
    /// sharing. Vertices referenced only by discarded facets cannot enlarge its draw bounds.
    pub fn from_flat_indexed(positions: &[Vec3], triangles: &[[u32; 3]]) -> Option<SharedTris> {
        let mut remap = Vec::new();
        remap.try_reserve_exact(positions.len()).ok()?;
        remap.resize(positions.len(), u32::MAX);
        let source = triangles.as_flattened();
        let mut used = 0;
        for &index in source {
            let slot = remap.get_mut(index as usize)?;
            if *slot == u32::MAX {
                *slot = 0;
                used += 1;
            }
        }

        let mut out = SharedTris { flat: true, ..Default::default() };
        out.vertices.try_reserve_exact(SHARED_SIZE.checked_mul(used)?).ok()?;
        out.indices.try_reserve_exact(source.len()).ok()?;
        let mut lo = [f32::INFINITY; 3];
        let mut hi = [f32::NEG_INFINITY; 3];
        for (p, index) in positions.iter().zip(&mut remap).filter(|(_, i)| **i != u32::MAX) {
            *index = u32::try_from(out.vertices.len() / SHARED_SIZE).ok()?;
            let p = p.to_f32();
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
            for v in p.iter().chain(&[0.0f32; 3]) {
                out.vertices.extend_from_slice(&v.to_le_bytes());
            }
        }
        if used == positions.len() {
            out.indices.extend_from_slice(source);
        } else {
            out.indices.extend(source.iter().map(|&i| remap[i as usize]));
        }
        out.bounds = [lo, hi];
        Some(out)
    }

    /// A simplified copy of a mesh (the kernel's simplified levels): its `positions` already
    /// shared, its `triangles` indexing them, lit flat (each fragment with its triangle's own
    /// normal).
    pub fn from_level(positions: &[Vec3], triangles: &[[u32; 3]]) -> SharedTris {
        let mut out = SharedTris { flat: true, ..Default::default() };
        out.vertices.reserve_exact(positions.len() * SHARED_SIZE);
        let mut lo = [f32::INFINITY; 3];
        let mut hi = [f32::NEG_INFINITY; 3];
        for p in positions {
            let p = p.to_f32();
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
            for v in p.iter().chain(&[0.0f32; 3]) {
                out.vertices.extend_from_slice(&v.to_le_bytes());
            }
        }
        let n = u32::try_from(positions.len()).unwrap_or(u32::MAX);
        out.indices = triangles.iter().filter(|t| t.iter().all(|i| *i < n)).flatten().copied().collect();
        out.bounds = [lo, hi];
        out
    }

    /// Vertex `i`: position and normal.
    fn vertex(&self, i: u32) -> ([f32; 3], [f32; 3]) {
        let at = i as usize * SHARED_SIZE;
        let f = |k: usize| self.vertices.get(at + 4 * k..at + 4 * k + 4).and_then(|x| x.try_into().ok()).map_or(0.0, f32::from_le_bytes);
        ([f(0), f(1), f(2)], [f(3), f(4), f(5)])
    }

    /// Each triangle's corners (position, and the normal they are lit with: a flat triangle's
    /// own), in the part's frame.
    pub fn corners(&self) -> impl Iterator<Item = [([f32; 3], [f32; 3]); 3]> + '_ {
        self.indices.as_chunks::<3>().0.iter().map(move |t| {
            let c = t.map(|i| self.vertex(i));
            if !self.flat {
                return c;
            }
            let [a, b, d] = c.map(|(p, _)| p);
            let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [d[0] - a[0], d[1] - a[1], d[2] - a[2]]);
            let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
            let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            let n = if len > 0.0 { n.map(|x| x / len) } else { [0.0; 3] };
            c.map(|(p, _)| (p, n))
        })
    }

    /// The triangles unshared ([`SHARED_SIZE`] bytes per corner, three per triangle): for a mesh
    /// too large for one buffer.
    fn unshared(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.indices.len() * SHARED_SIZE);
        for t in self.corners() {
            for (p, n) in t {
                for v in p.iter().chain(&n) {
                    out.extend_from_slice(&v.to_le_bytes());
                }
            }
        }
        out
    }
}

/// How an [`InstancedMesh`]'s placements are drawn: opaque, or see-through (their colour's alpha)
/// as faded context (another component active) or as glass (an appearance's opacity).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum InstanceLook {
    #[default]
    Opaque,
    /// With the translucent triangles ([`GpuScene::trans`]): no depth written.
    Faded,
    /// With the see-through bodies ([`GpuScene::glass`]): far sides, then near sides.
    Glass,
    /// An opaque PBR surface (the product preview's), its placement's palette entry naming its
    /// material ([`Palette::materials`]). Smooth meshes only.
    Pbr,
}

/// Triangles drawn at several places: a part placed by many occurrences keeps one copy of its
/// triangles on the GPU, drawn once per placement, however often it is placed.
#[derive(Clone)]
pub struct InstancedMesh {
    /// Names exactly these triangles: while it comes back with the same triangles, their buffers
    /// are kept and only the placements are uploaded again.
    pub key: u64,
    /// The opaque triangles, in the part's own frame.
    pub tris: Arc<SharedTris>,
    /// The placements, [`INSTANCE_SIZE`] bytes each ([`InstancedMesh::place`]).
    pub instances: Vec<u8>,
    /// How its placements are drawn (see-through ones are drawn back to front).
    pub look: InstanceLook,
    /// Coarser copies of the triangles, finest first, each with how far it strays from them (mm,
    /// in the part's frame): a placement small on screen is drawn from the coarsest whose error
    /// stays under [`LOD_PX`] there ([`Batches::cull`]).
    pub levels: Vec<(Arc<SharedTris>, f32)>,
    /// The triangles enclose a volume (see [`PlannedBody::closed`]).
    pub closed: bool,
    /// The part's model edges, drawn at every placement in each placement's edge colours (where
    /// the renderer draws edges this way, [`GpuTarget::edges`]); `None` when its edges are drawn
    /// from the scene's blocks.
    pub edges: Option<Arc<SharedEdges>>,
}

impl InstancedMesh {
    /// Add a placement: `rows` of its rigid move (see [`INSTANCE_SIZE`]) and its palette index,
    /// drawn moved by the motion its palette entry names.
    pub fn place(&mut self, rows: [[f32; 4]; 3], color: PaletteIndex) {
        self.place_edged(rows, color, PaletteIndex(0), PaletteIndex(0));
    }

    /// [`InstancedMesh::place`], with the palette indices its edges and hidden edges are drawn in.
    pub fn place_edged(&mut self, rows: [[f32; 4]; 3], color: PaletteIndex, edge: PaletteIndex, hidden: PaletteIndex) {
        self.place_moved(rows, color, edge, hidden, UNMOVED_SLOT);
    }

    /// [`Self::place_edged`], drawn moved by the motion in `slot` ([`UNMOVED_SLOT`]: the one its
    /// palette entry names): a copy of a part placed many times, whose entries the other copies
    /// share.
    pub fn place_moved(&mut self, rows: [[f32; 4]; 3], color: PaletteIndex, edge: PaletteIndex, hidden: PaletteIndex, slot: u32) {
        for v in rows.iter().flatten() {
            self.instances.extend_from_slice(&v.to_le_bytes());
        }
        for index in [color, edge, hidden] {
            self.instances.extend_from_slice(&index.0.to_le_bytes());
        }
        let slot = if slot < MAX_MOTIONS { slot } else { UNMOVED_SLOT };
        self.instances.extend_from_slice(&slot.to_le_bytes());
    }

    /// Its edges at every placement as line records ([`LINE_SIZE`]), in the placement's edge
    /// colour, appended to `lines` (and to `hidden`, in its hidden edge colour, when `hidden`
    /// is given): the lines the GPU draws from [`InstancedMesh::edges`], at full detail.
    pub fn expand_edges_into(&self, lines: &mut Vec<u8>, mut hidden: Option<&mut Vec<u8>>) {
        self.each_edge_segment(|[edge, hide], a, b| {
            lines.extend_from_slice(&line_record(a, b, PaletteIndex(edge), EDGE_WIDTH.to_bits()));
            if let Some(h) = hidden.as_deref_mut() {
                h.extend_from_slice(&line_record(a, b, PaletteIndex(hide), HIDDEN_EDGE_WIDTH.to_bits()));
            }
        });
    }

    /// A lit mesh's edges ([`GpuScene::lit_instanced_edges`]) at every placement as line
    /// records, in the placement's first lit style (its edge index: the halo, or the hidden
    /// edges' style) or, with `second`, its second (its hidden edge index: the line over the
    /// halo), appended to `out`: the lines the GPU draws from them (`edge_lit`), at full detail.
    pub fn expand_lit_edges_into(&self, out: &mut Vec<u8>, second: bool) {
        self.each_edge_segment(|[first, other], a, b| {
            let (c, width) = lit_style_line(if second { other } else { first });
            out.extend_from_slice(&line_record(a, b, c, width));
        });
    }

    /// Each segment of its edges' full detail at each placement: the placement's edge and hidden
    /// edge indices, and the segment's ends moved there.
    fn each_edge_segment(&self, mut f: impl FnMut([u32; 2], [f32; 3], [f32; 3])) {
        let Some((records, _)) = self.edges.as_ref().and_then(|e| e.levels.first()) else { return };
        let fl = |b: &[u8], i: usize| b.get(i..i + 4).and_then(|x| x.try_into().ok()).map_or(0.0, f32::from_le_bytes);
        let u = |b: &[u8], i: usize| b.get(i..i + 4).and_then(|x| x.try_into().ok()).map_or(0, u32::from_le_bytes);
        for inst in self.instances.as_chunks::<INSTANCE_SIZE>().0 {
            let rows = [0, 1, 2].map(|r| [fl(inst, 16 * r), fl(inst, 16 * r + 4), fl(inst, 16 * r + 8), fl(inst, 16 * r + 12)]);
            let moved = |p: [f32; 3]| rows.map(|r| r[0] * p[0] + r[1] * p[1] + r[2] * p[2] + r[3]);
            let indices = [u(inst, 52), u(inst, 56)];
            for seg in records.as_chunks::<EDGE_SEG_SIZE>().0 {
                f(indices, moved([fl(seg, 0), fl(seg, 4), fl(seg, 8)]), moved([fl(seg, 16), fl(seg, 20), fl(seg, 24)]));
            }
        }
    }

    /// Its triangles at every placement, as the GPU draws them, appended to `out` (laid out as
    /// [`GpuScene::tris`]).
    pub fn expand_into(&self, out: &mut Vec<u8>) {
        let f = |b: &[u8], i: usize| b.get(i..i + 4).and_then(|x| x.try_into().ok()).map_or(0.0, f32::from_le_bytes);
        for inst in self.instances.as_chunks::<INSTANCE_SIZE>().0 {
            let row = |r: usize| [f(inst, 16 * r), f(inst, 16 * r + 4), f(inst, 16 * r + 8), f(inst, 16 * r + 12)];
            let rows = [row(0), row(1), row(2)];
            let index = inst.get(48..52).and_then(|b| b.try_into().ok()).map_or(0, u32::from_le_bytes);
            for (p, n) in self.tris.corners().flatten() {
                let moved = rows.map(|r| r[0] * p[0] + r[1] * p[1] + r[2] * p[2] + r[3]);
                let turned = rows.map(|r| r[0] * n[0] + r[1] * n[1] + r[2] * n[2]);
                for x in moved.iter().chain(&turned) {
                    out.extend_from_slice(&x.to_le_bytes());
                }
                out.extend_from_slice(&index.to_le_bytes());
                out.extend_from_slice(&NO_VALUE.to_le_bytes());
            }
        }
    }

    /// How many placements it is drawn at.
    pub fn count(&self) -> usize {
        self.instances.len() / INSTANCE_SIZE
    }
}

/// Bytes of one model edge segment of [`SharedEdges`], in the part's own frame:
///
/// | bytes | field |
/// |---|---|
/// | 0..12 | `a`: one end (3 × f32) |
/// | 12..16 | `flags` (u32): bit 0, a vertex marker (a = b); the rest are free (hover, selection, visibility) |
/// | 16..28 | `b`: the other end (3 × f32) |
/// | 28..32 | `edge` (u32): the B-rep edge's index in its mesh's `edges` (`u32::MAX` in a coarser level) |
pub const EDGE_SEG_SIZE: usize = 32;

/// A part's model edges for drawing at each of its placements ([`InstancedMesh::edges`]):
/// segment records ([`EDGE_SEG_SIZE`]) in the part's frame, full detail first, then coarser
/// copies, each with how far it strays from the edges (mm, in the part's frame). A placement is
/// drawn from the coarsest whose deviation stays under [`EDGE_PX`] where it is drawn.
#[derive(Clone, Debug, Default)]
pub struct SharedEdges {
    pub levels: Vec<(Vec<u8>, f32)>,
    /// The box round the edges, in the part's frame; `None` when they are none. They can go with a
    /// part of the mesh's triangles only ([`InstancedMesh::edges`]), whose own box is smaller.
    pub bounds: Option<[[f32; 3]; 2]>,
}

/// A level's simplified edges, each with the index of its edge in the mesh ([`SharedEdges::sided`]).
pub type EdgePolylines = Vec<(usize, Vec<[f32; 3]>)>;

/// How far (pixels) a coarser level of a placement's edges may stray from its edges: as far as a
/// body's edges in its block are simplified (`edge_detail::TOLERANCE_PX` in the UI).
pub const EDGE_PX: f32 = 0.25;

/// How far (pixels) a placement's edges may stray while the view moves ([`Frame::edge_px`]):
/// orbiting a large assembly at [`EDGE_PX`] drew three times the segments, for a difference no
/// moving picture shows; the fine edges come back once the view holds still.
pub const EDGE_PX_MOVING: f32 = 1.0;

impl SharedEdges {
    /// The edges of `mesh` (`shown`: which of its `edges` are drawn), each polyline's segments
    /// with the B-rep edge they are on, and `levels` coarser copies: `(tolerance, simplified
    /// polylines)` from a caller that knows how it simplifies.
    pub fn new(mesh: &cad_mesh::Mesh, shown: impl Fn(usize) -> bool, levels: Vec<(f32, Vec<Vec<[f32; 3]>>)>) -> SharedEdges {
        let unknown = |polylines: Vec<Vec<[f32; 3]>>| polylines.into_iter().map(|p| (usize::MAX, p)).collect();
        SharedEdges::sided(mesh, shown, levels.into_iter().map(|(t, polylines)| (t, unknown(polylines))).collect(), &[])
    }

    /// [`SharedEdges::new`] with the faces beside each edge (`sides`, by edge; none past its end),
    /// so a solid body's hidden edges are left out. Each level's polylines name their edge.
    pub fn sided(
        mesh: &cad_mesh::Mesh,
        shown: impl Fn(usize) -> bool,
        levels: Vec<(f32, EdgePolylines)>,
        sides: &[Option<solidcraft_viewport::EdgeSides>],
    ) -> SharedEdges {
        let word = |i: usize| sides.get(i).and_then(Option::as_ref).map_or(0, |s| sided_width(s, false));
        let mut full = Vec::new();
        let mut bounds: Option<[[f32; 3]; 2]> = None;
        for (i, polyline) in mesh.edges.iter().enumerate().filter(|(i, _)| shown(*i)) {
            for w in polyline.windows(2) {
                let (a, b) = (w[0].to_f32(), w[1].to_f32());
                push_edge_seg(&mut full, a, b, word(i), u32::try_from(i).unwrap_or(u32::MAX));
                bounds = Some(round_both(round_both([a, a], Some([b, b])), bounds));
            }
        }
        let mut out = SharedEdges { levels: vec![(full, 0.0)], bounds };
        for (tolerance, polylines) in levels {
            let mut records = Vec::new();
            for (i, polyline) in &polylines {
                for w in polyline.windows(2) {
                    push_edge_seg(&mut records, w[0], w[1], word(*i), u32::MAX);
                }
            }
            out.levels.push((records, tolerance));
        }
        out
    }

    /// Segments at full detail.
    pub fn segments(&self) -> usize {
        self.levels.first().map_or(0, |(r, _)| r.len() / EDGE_SEG_SIZE)
    }
}

/// One [`EDGE_SEG_SIZE`] record onto `out`.
fn push_edge_seg(out: &mut Vec<u8>, a: [f32; 3], b: [f32; 3], flags: u32, edge: u32) {
    let words = a.into_iter().map(f32::to_bits).chain([flags]).chain(b.into_iter().map(f32::to_bits)).chain([edge]);
    for w in words {
        out.extend_from_slice(&w.to_le_bytes());
    }
}

/// CPU-side geometry waiting to be uploaded. The model scene changes with the design; the
/// highlight scene (hover, selection, the origin widget) changes often and is small.
#[derive(Default, Clone)]
pub struct GpuScene {
    /// Every block line outlines a shaded face. Adaptive motion can defer those outlines
    /// without losing wire bodies, markers or other geometry drawn only as lines.
    pub defer_block_edges: bool,
    /// The colours every vertex, line and instance index into.
    pub palette: Arc<Palette>,
    /// The highlight scene's whole hovered body that the model draws lit in place (see
    /// [`Frame::hover_body`]) rather than this scene drawing it again.
    pub hover_body: Option<String>,
    /// The model scene's bodies drawn as one whole opaque placement each: the index in
    /// `instanced` of its mesh and its row among that mesh's placements, by body name. A
    /// whole-body hover ([`Frame::hover_body`]) finds its placement here.
    pub instance_rows: Arc<std::collections::HashMap<String, (u32, u32)>>,
    /// Non-selectable virtual ground receiving viewport AO, separate from model triangles.
    pub ground_ao: Option<GroundAo>,
    pub projected_shadow: Option<Arc<ground_shadow::Projection>>,
    /// Opaque triangles. A zero normal draws the colour flat (unlit).
    pub tris: Vec<u8>,
    /// Opaque triangles of open bodies, drawn as `tris` but left out of a section's crossing
    /// count (see [`PlannedBody::closed`]).
    pub open_tris: Vec<u8>,
    /// Opaque product PBR vertices; linear base color and explicit optical parameters.
    pub pbr: Vec<u8>,
    /// Translucent triangles (alpha from the colour), drawn after the opaque ones without
    /// writing depth.
    pub trans: Vec<u8>,
    /// Ground-plane shadow: alpha-blended after opaque geometry, without writing depth.
    /// It does not require order-independent transparency.
    pub shadow: Vec<u8>,
    /// See-through bodies and faces (appearance opacity below 1), closed and outward-wound:
    /// their far sides are drawn first, then their near sides, so they read like glass.
    pub glass: Vec<u8>,
    /// The triangles of `glass` that belong to closed bodies, again: drawn only in a section's
    /// crossing count, fill and cap ([`Cut`]), so a see-through body's cut is material, opaque
    /// and hatched like any closed body's (#20870), while `glass` draws its faces see-through.
    pub cut_glass: Vec<u8>,
    /// Depth-tested lines.
    pub lines: Vec<u8>,
    /// Sketch ink capsules. Fully covered pixels write depth, and partial coverage blends over them.
    pub ink: Vec<u8>,
    /// Lines drawn only where the model hides them (hidden edges).
    pub hidden: Vec<u8>,
    /// Lines drawn over everything (active sketch, highlights).
    pub overlay: Vec<u8>,
    /// Translucent triangles pushed slightly back in depth, so they only show where nothing
    /// coincides with them (removed material in a preview).
    pub ghost: Vec<u8>,
    /// Translucent triangles drawn through everything (a cut's tool body).
    pub xray: Vec<u8>,
    /// Lines drawn first, under everything (the ground grid: the model hides it, it never
    /// hides the model).
    pub under: Vec<u8>,
    /// Origin and construction planes (translucent, like `trans`) and their axes (lines, like
    /// `lines`): reference geometry, never cut away by a section (#1229).
    pub guide_trans: Vec<u8>,
    pub guide_lines: Vec<u8>,
    /// Opaque bodies drawn from their plans on the GPU, like `tris`.
    pub planned: Vec<PlannedBody>,
    /// Opaque bodies drawn as placements of shared triangles, like `tris`.
    pub instanced: Vec<InstancedMesh>,
    /// Whole hovered bodies the model draws from their plans on the GPU: lit again over the
    /// model in the hover colour from the model's own evaluated triangles, so a whole assembly
    /// under the pointer costs a draw per body, not a copy of every triangle on the CPU.
    pub hover_planned: Vec<Arc<dyn cad_mesh::DisplayPlan>>,
    /// Whole selected bodies, as `hover_planned`, in the selection colour.
    pub selected_planned: Vec<Arc<dyn cad_mesh::DisplayPlan>>,
    /// Whole hovered bodies the model builds on the CPU (no display plan): their triangles in
    /// the model scene's own blocks, drawn again tinted.
    pub hover_blocks: Vec<BlockTris>,
    /// Whole selected bodies, as `hover_blocks`, in the selection colour.
    pub selected_blocks: Vec<BlockTris>,
    /// Hovered faces of opaque bodies in their own palette slots (the model's colour and
    /// finish for each face): lit over the model like a whole hovered body, tinted by the hover.
    pub hover_faces: Vec<u8>,
    /// An opaque imported mesh's single display face, tinted using the model's indexed buffers.
    pub hover_face_instanced: Vec<InstancedMesh>,
    /// Selected imported mesh faces using the model's indexed buffers and the selection colour.
    pub selected_face_instanced: Vec<InstancedMesh>,
    /// Whole highlighted bodies the model builds in its blocks but does not draw opaque (faded
    /// context, see-through): every one of their vertices drawn again, in this scene's palette,
    /// whose entries for their faces hold the highlight colour. No triangle is copied.
    pub recoloured: Vec<BlockTris>,
    /// Whole highlighted bodies' edges: the model's own edge lines, drawn again from its blocks
    /// in the highlight's colours and widths. Nothing is copied: lighting a whole assembly built
    /// and uploaded every edge again (tens of megabytes) at each change of the hovered row.
    pub lit_edges: Vec<LitEdges>,
    /// Whole hovered bodies the model draws as placements of shared triangles: those meshes with
    /// the body's highlight colour on each placement.
    pub hover_instanced: Vec<InstancedMesh>,
    /// Whole selected bodies, as `hover_instanced`, in the selection colour.
    pub selected_instanced: Vec<InstancedMesh>,
    /// The instanced meshes' edges are drawn hidden too, faint, where the model hides them
    /// (Shaded with Hidden Edges), as the blocks' `hidden` lines are.
    pub instanced_hidden_edges: bool,
    /// Whole lit bodies' edges drawn again from their parts' shared edges (a highlight scene's;
    /// the model draws those bodies' edges that way): each placement's edge palette index holds
    /// the halo's style and its hidden edge index the line's over it ([`lit_line_style`]).
    pub lit_instanced_edges: Vec<InstancedMesh>,
    /// Whole selected bodies' hidden edges drawn again from their parts' shared edges, each
    /// placement's edge palette index holding their style.
    pub lit_instanced_hidden: Vec<InstancedMesh>,
    /// The model's bodies, a few at a time, drawn before the loose geometry above (`tris`,
    /// `trans`, `lines` and `hidden` of each block, in order, then the scene's own). A block
    /// that comes back unchanged keeps its buffers: a design changing one body at a time (an
    /// agent adding bodies over MCP) uploads only the blocks that changed, not the whole model.
    pub blocks: Vec<SceneBlock>,
    /// Pictures laid on this scene's faces the way reference images are, placed with the scene
    /// (a dragged layer's move with it): the weld beads' process textures ([`bead_texture`]).
    /// Uploaded with the scene, so drawing a frame costs no upload.
    pub images: Vec<GpuImage>,
}

impl GpuScene {
    /// A scene whose palette starts with `palette`'s stable entries (the model scene).
    pub fn with_palette(palette: Palette) -> GpuScene {
        GpuScene { palette: Arc::new(palette), ..Default::default() }
    }

    /// The sizes of the lists a sketch scene fills (`lines`, `overlay`, `under`, `trans`), for
    /// [`GpuScene::reserve_lists`] on the next one.
    pub fn capacity_hint(&self) -> [usize; 4] {
        [self.lines.len(), self.overlay.len(), self.under.len(), self.trans.len()]
    }

    /// Room for the sizes [`GpuScene::capacity_hint`] gave. Only capacity: no byte changes.
    pub fn reserve_lists(&mut self, sizes: [usize; 4]) {
        self.lines.reserve(sizes[0]);
        self.overlay.reserve(sizes[1]);
        self.under.reserve(sizes[2]);
        self.trans.reserve(sizes[3]);
    }

    /// Intern an ephemeral colour (grid, highlight, sketch, preview) into this scene's palette.
    pub fn color(&mut self, rgba: [u8; 4]) -> PaletteIndex {
        Arc::make_mut(&mut self.palette).intern(rgba)
    }

    /// Another entry in `colour`'s colour, cut by a section in `body`'s: for geometry tinted
    /// apart from the body it belongs to. `colour` itself where no entry can be made.
    pub fn color_cut_as(&mut self, colour: PaletteIndex, body: PaletteIndex) -> PaletteIndex {
        let palette = Arc::make_mut(&mut self.palette);
        let (Some(rgba), Some(cut)) = (palette.get(colour), palette.get(body)) else { return colour };
        let Some(i) = palette.own_entry(rgba) else { return colour };
        palette.set_cut(i, cut);
        i
    }

    /// The blocks' geometry moved into the scene's own lists, in drawing order (for tests that
    /// count what the scene holds).
    pub fn merged(mut self) -> GpuScene {
        let palette = self.palette.clone();
        let mut out = GpuScene { glass: std::mem::take(&mut self.glass), palette: palette.clone(), ..Default::default() };
        for block in std::mem::take(&mut self.blocks) {
            append_runs(&block.bytes.vertices, &block.bytes.opaque, &mut out.tris);
            // PBR built triangles are opaque too (their materials are in the palette).
            append_runs(&block.bytes.vertices, &block.bytes.pbr, &mut out.tris);
            append_runs(&block.bytes.vertices, &block.bytes.glass, &mut out.glass);
            append_runs(&block.bytes.vertices, &block.bytes.faded, &mut out.trans);
            out.lines.extend_from_slice(&block.bytes.lines);
            out.hidden.extend_from_slice(&block.bytes.hidden);
        }
        for m in std::mem::take(&mut self.instanced) {
            m.expand_edges_into(&mut out.lines, self.instanced_hidden_edges.then_some(&mut out.hidden));
            match m.look {
                InstanceLook::Opaque | InstanceLook::Pbr => m.expand_into(&mut out.tris),
                InstanceLook::Faded => m.expand_into(&mut out.trans),
                InstanceLook::Glass => m.expand_into(&mut out.glass),
            }
        }
        out.tris.append(&mut self.tris);
        out.tris.append(&mut self.open_tris);
        out.trans.append(&mut self.trans);
        out.lines.append(&mut self.lines);
        out.hidden.append(&mut self.hidden);
        let palette = std::mem::replace(&mut self.palette, palette);
        GpuScene { palette, tris: out.tris, trans: out.trans, glass: out.glass, lines: out.lines, hidden: out.hidden, ..self }
    }
}

/// One triangle vertex record ([`TRI_SIZE`]) onto `out`.
fn push_tri(out: &mut Vec<u8>, p: [f32; 3], n: [f32; 3], c: PaletteIndex, value: u32) {
    for v in p.iter().chain(&n) {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&c.0.to_le_bytes());
    out.extend_from_slice(&value.to_le_bytes());
}

/// A class's triangles as `TRI_SIZE` vertex records: its runs of the block's vertices, in order.
fn append_runs(vertices: &[u8], runs: &[std::ops::Range<u32>], out: &mut Vec<u8>) {
    for r in runs {
        let (a, b) = (r.start as usize * TRI_SIZE, r.end as usize * TRI_SIZE);
        if let Some(v) = vertices.get(a..b) {
            out.extend_from_slice(v);
        }
    }
}

/// The part of `runs` (sorted, not overlapping) inside `within`.
pub fn runs_within(runs: &[std::ops::Range<u32>], within: std::ops::Range<u32>) -> Vec<std::ops::Range<u32>> {
    let first = runs.partition_point(|r| r.end <= within.start);
    runs[first..]
        .iter()
        .take_while(|r| r.start < within.end)
        .map(|r| r.start.max(within.start)..r.end.min(within.end))
        .filter(|r| !r.is_empty())
        .collect()
}

/// A run of the model's bodies in the scene: their triangles and edges, and a key that names
/// exactly this content (the viewport keeps the bytes while the key comes back).
#[derive(Clone)]
pub struct SceneBlock {
    pub key: u64,
    pub bytes: Arc<BlockBytes>,
}

/// A whole highlighted body the model builds on the CPU: its triangles in a model scene block.
#[derive(Clone, Debug)]
pub struct BlockTris {
    /// The block's key ([`SceneBlock::key`]).
    pub block: u64,
    /// The body's opaque triangles: runs of the block's vertices (a block too large for one
    /// vertex buffer draws from copies instead; its highlights are then skipped).
    pub tris: Vec<std::ops::Range<u32>>,
    /// All of the body's vertices in the block's canonical vertex stream.
    pub vertices: std::ops::Range<u32>,
}

/// A body's edge lines in a model scene block ([`BlockBytes::lines`], by line), drawn again in
/// up to three styles ([`lit_line_style`]): a halo, the line over it, and where the model hides
/// the edge, a dimmed line. A style left out (`None`) is not drawn: a hovered body has no dimmed
/// line, a selected body's hidden edges (a preference) only that one.
#[derive(Clone, Debug, PartialEq)]
pub struct LitEdges {
    /// The block's key ([`SceneBlock::key`]).
    pub block: u64,
    pub lines: std::ops::Range<u32>,
    pub halo: Option<u32>,
    pub core: Option<u32>,
    pub hidden: Option<u32>,
}

/// The largest palette index a lit line can name: its style rides in the draw's first vertex,
/// six vertices a style, within a `u32`.
const LIT_LINE_MAX_PALETTE: u32 = (u32::MAX / 6) >> 8;

/// How a lit line is drawn (`vs_line_lit`): its palette index, whether it is lifted toward the
/// eye over the faces beside it (as [`GpuScene::lifted_line`] with no normals), and its width
/// (eighths of a pixel, 1 to 127). `None` for a palette index too large to carry.
pub fn lit_line_style(c: PaletteIndex, width: f32, lifted: bool) -> Option<u32> {
    if c.0 > LIT_LINE_MAX_PALETTE {
        return None;
    }
    let eighths = if width.is_finite() { (width * 8.0).round().clamp(1.0, 127.0) as u32 } else { 8 };
    Some((c.0 << 8) | (u32::from(lifted) << 7) | eighths)
}

/// A lit line style ([`lit_line_style`]) as a line record's palette index and width word, as
/// `vs_line_lit` and `edge_lit` read it: a lifted line's width is [`lifted_width`]'s with the
/// faces beside it unknown.
fn lit_style_line(style: u32) -> (PaletteIndex, u32) {
    let eighths = style & 127;
    let width = if style & 128 != 0 { 0x8000_0000 | (eighths << 24) } else { (eighths as f32 / 8.0).to_bits() };
    (PaletteIndex(style >> 8), width)
}

/// How a built triangle is drawn: opaque, see-through (glass), faded context, or (in the
/// product preview) an opaque PBR surface whose material its palette entry names.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TriClass {
    Opaque,
    Glass,
    Faded,
    Pbr,
}

/// A block's geometry: one canonical triangle vertex stream (`TRI_SIZE` bytes a vertex, three a
/// triangle) and, per draw class, the runs of that stream the class draws. A colour or opacity
/// edit changes no vertex; an opacity class change changes only the runs, which are drawn
/// straight from the vertex buffer (no index buffer to upload).
#[derive(Default, Clone)]
pub struct BlockBytes {
    pub vertices: Arc<Vec<u8>>,
    /// Each body's share of `vertices` and the box around it: a body out of the view is left
    /// out of the draws ([`Batches::cull`]). Vertices outside every span are always drawn.
    pub bodies: Arc<Vec<BodySpan>>,
    pub opaque: Arc<Vec<std::ops::Range<u32>>>,
    /// The opaque and see-through runs of closed bodies: what a section's crossing count, fill
    /// and cap draw (see [`PlannedBody::closed`]).
    pub closed: Arc<Vec<std::ops::Range<u32>>>,
    pub glass: Arc<Vec<std::ops::Range<u32>>>,
    pub faded: Arc<Vec<std::ops::Range<u32>>>,
    /// Opaque PBR triangles (the product preview's), drawn with their palette entries' materials.
    pub pbr: Arc<Vec<std::ops::Range<u32>>>,
    pub lines: Arc<Vec<u8>>,
    pub hidden: Arc<Vec<u8>>,
}

impl BlockBytes {
    /// The runs of `class`.
    pub fn runs(&self, class: TriClass) -> &Arc<Vec<std::ops::Range<u32>>> {
        match class {
            TriClass::Opaque => &self.opaque,
            TriClass::Glass => &self.glass,
            TriClass::Faded => &self.faded,
            TriClass::Pbr => &self.pbr,
        }
    }
}

/// A body's vertices in a block and the box around them.
#[derive(Clone, Debug, PartialEq)]
pub struct BodySpan {
    pub vertices: std::ops::Range<u32>,
    pub bounds: [[f32; 3]; 2],
    /// The slot of the motion the body is drawn moved by ([`Motions`]; [`UNMOVED_SLOT`]: none):
    /// the one its palette entries name, so it is kept in a view it is moved into.
    pub motion: u32,
}

/// `runs` without the vertices in `hidden` (both sorted and disjoint).
fn runs_without(runs: &[std::ops::Range<u32>], hidden: &[std::ops::Range<u32>]) -> Vec<std::ops::Range<u32>> {
    let mut out = Vec::with_capacity(runs.len());
    let mut h = hidden.iter().peekable();
    for r in runs {
        let mut start = r.start;
        while let Some(x) = h.peek() {
            if x.end <= start {
                h.next();
                continue;
            }
            if x.start >= r.end {
                break;
            }
            if x.start > start {
                out.push(start..x.start);
            }
            start = start.max(x.end);
            if x.end >= r.end {
                break;
            }
            h.next();
        }
        if start < r.end {
            out.push(start..r.end);
        }
    }
    out
}

/// Add a triangle starting at vertex `at` to `runs`, extending the last run when it ends there.
pub fn extend_runs(runs: &mut Vec<std::ops::Range<u32>>, at: u32) {
    let end = at.saturating_add(3);
    match runs.last_mut() {
        Some(last) if last.end == at => last.end = end,
        _ => runs.push(at..end),
    }
}

/// Builds a [`BlockBytes`], writing each triangle's vertices once and filing it by class.
#[derive(Default)]
pub struct BlockBuilder {
    vertices: Vec<u8>,
    opaque: Vec<std::ops::Range<u32>>,
    closed: Vec<std::ops::Range<u32>>,
    /// The triangles being added belong to an open body ([`BlockBuilder::open_body`]).
    open: bool,
    glass: Vec<std::ops::Range<u32>>,
    faded: Vec<std::ops::Range<u32>>,
    pbr: Vec<std::ops::Range<u32>>,
    lines: Vec<u8>,
    hidden: Vec<u8>,
    bodies: Vec<BodySpan>,
    /// The body being written: its first vertex and the box so far.
    spanning: Option<(u32, [[f32; 3]; 2])>,
    /// The motion slot of the body being written ([`BlockBuilder::moved_by`]).
    motion: u32,
    /// Where the body being written ended its edge lines ([`BlockBuilder::end_edges`]).
    edges_end: Option<u32>,
}

impl BlockBuilder {
    /// How many lines the block has so far (a body's lines are those added while it was built).
    pub fn lines_len(&self) -> u32 {
        u32::try_from(self.lines.len() / LINE_SIZE).unwrap_or(u32::MAX)
    }

    /// The body being written has added all its edge lines: what follows (its vertex markers)
    /// is not an edge.
    pub fn end_edges(&mut self) {
        self.edges_end = Some(self.lines_len());
    }

    /// Where the body being written ended its edge lines, when it said so
    /// ([`BlockBuilder::end_edges`]).
    pub fn edges_end(&self) -> Option<u32> {
        self.edges_end
    }

    /// The triangles from here to [`BlockBuilder::end_body`] are one body's (its box is kept, so
    /// it can be left out of a view it is not in).
    pub fn begin_body(&mut self) {
        self.edges_end = None;
        let at = u32::try_from(self.vertices.len() / TRI_SIZE).unwrap_or(u32::MAX);
        self.spanning = Some((at, [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]]));
        self.motion = UNMOVED_SLOT;
    }

    /// The body being written is drawn moved by the motion in `slot`: the slot its palette
    /// entries name ([`Palette::set_motion`]).
    pub fn moved_by(&mut self, slot: u32) {
        self.motion = if slot < MAX_MOTIONS { slot } else { UNMOVED_SLOT };
    }

    /// End the body [`BlockBuilder::begin_body`] began.
    pub fn end_body(&mut self) {
        let Some((start, bounds)) = self.spanning.take() else { return };
        let end = u32::try_from(self.vertices.len() / TRI_SIZE).unwrap_or(u32::MAX);
        if end > start && bounds.iter().flatten().all(|x| x.is_finite()) {
            self.bodies.push(BodySpan { vertices: start..end, bounds, motion: self.motion });
        }
    }

    /// Room for `triangles` more triangles, so a block of large bodies is written without
    /// reallocating (and copying) its vertex stream as it grows.
    pub fn reserve_triangles(&mut self, triangles: usize) {
        let _ = self.vertices.try_reserve_exact(triangles.saturating_mul(3 * TRI_SIZE));
    }

    /// Add a triangle (three positions and normals, one palette index) under `class`.
    pub fn triangle(&mut self, p: [[f32; 3]; 3], n: [[f32; 3]; 3], c: PaletteIndex, class: TriClass) {
        self.triangle_words(p, n, [NO_VALUE; 3], c, class);
    }

    /// [`BlockBuilder::triangle`] with a value at each vertex, interpolated across it: what
    /// [`solidcraft_viewport::AnalysisMode::Values`] colours by.
    pub fn triangle_values(&mut self, p: [[f32; 3]; 3], n: [[f32; 3]; 3], values: [f32; 3], c: PaletteIndex, class: TriClass) {
        self.triangle_words(p, n, values.map(f32::to_bits), c, class);
    }

    fn triangle_words(&mut self, p: [[f32; 3]; 3], n: [[f32; 3]; 3], values: [u32; 3], c: PaletteIndex, class: TriClass) {
        let at = u32::try_from(self.vertices.len() / TRI_SIZE).unwrap_or(u32::MAX);
        let mut record = [0u8; 3 * TRI_SIZE];
        for (((out, p), n), value) in record.as_chunks_mut::<TRI_SIZE>().0.iter_mut().zip(p).zip(n).zip(values) {
            let words = [p[0].to_bits(), p[1].to_bits(), p[2].to_bits(), n[0].to_bits(), n[1].to_bits(), n[2].to_bits(), c.0, value];
            for (w, slot) in words.iter().zip(out.as_chunks_mut::<4>().0) {
                *slot = w.to_le_bytes();
            }
        }
        self.vertices.extend_from_slice(&record);
        if let Some((_, [lo, hi])) = &mut self.spanning {
            for v in p {
                for k in 0..3 {
                    lo[k] = lo[k].min(v[k]);
                    hi[k] = hi[k].max(v[k]);
                }
            }
        }
        let runs = match class {
            TriClass::Opaque => &mut self.opaque,
            TriClass::Glass => &mut self.glass,
            TriClass::Faded => &mut self.faded,
            TriClass::Pbr => &mut self.pbr,
        };
        extend_runs(runs, at);
        // A closed body's see-through faces count too: its cut is capped whatever its look
        // (#20870), and its faces of both classes together are what close it.
        if matches!(class, TriClass::Opaque | TriClass::Glass) && !self.open {
            extend_runs(&mut self.closed, at);
        }
    }

    /// Whether the triangles added from now on belong to an open body (a surface body, a mesh
    /// that does not close): those are left out of a section's crossing count. Closed until
    /// said otherwise.
    pub fn open_body(&mut self, open: bool) {
        self.open = open;
    }

    /// The runs of `class` that fall within `vertices` (a body's share of the block).
    pub fn runs_within(&self, class: TriClass, vertices: std::ops::Range<u32>) -> Vec<std::ops::Range<u32>> {
        let runs = match class {
            TriClass::Opaque => &self.opaque,
            TriClass::Glass => &self.glass,
            TriClass::Faded => &self.faded,
            TriClass::Pbr => &self.pbr,
        };
        runs_within(runs, vertices)
    }

    /// A depth-tested line, or one only shown where the model hides it.
    pub fn line(&mut self, a: [f32; 3], b: [f32; 3], c: PaletteIndex, width: f32) {
        self.lines.extend_from_slice(&line_record(a, b, c, width.to_bits()));
    }

    /// A model edge with its width word already worked out ([`sided_width`]).
    pub fn sided_line(&mut self, a: [f32; 3], b: [f32; 3], c: PaletteIndex, word: u32) {
        self.lines.extend_from_slice(&line_record(a, b, c, word));
    }

    pub fn hidden_line(&mut self, a: [f32; 3], b: [f32; 3], c: PaletteIndex, width: f32) {
        self.hidden.extend_from_slice(&line_record(a, b, c, width.to_bits()));
    }

    /// A vertex marker: a square `size` pixels across at `p`, the same size at every zoom. It is a
    /// line from `p` to itself (the line shader caps each end by half its width), lifted toward
    /// the eye by half its size so a face through the vertex seen at a slant does not bury half of
    /// it; `hidden` draws it only where the model hides it, as a hidden edge.
    pub fn marker(&mut self, p: [f32; 3], c: PaletteIndex, size: f32, hidden: bool) {
        let out = if hidden { &mut self.hidden } else { &mut self.lines };
        out.extend_from_slice(&line_record(p, p, c, lifted_width(size, [[0.0; 3]; 2])));
    }

    /// How many vertices the block holds so far.
    pub fn vertices_len(&self) -> usize {
        self.vertices.len() / TRI_SIZE
    }

    /// The block, frozen for the scene and the GPU cache.
    pub fn freeze(self) -> Arc<BlockBytes> {
        Arc::new(BlockBytes {
            vertices: Arc::new(self.vertices),
            bodies: Arc::new(self.bodies),
            opaque: Arc::new(self.opaque),
            closed: Arc::new(self.closed),
            glass: Arc::new(self.glass),
            faded: Arc::new(self.faded),
            pbr: Arc::new(self.pbr),
            lines: Arc::new(self.lines),
            hidden: Arc::new(self.hidden),
        })
    }
}

impl GpuScene {
    pub fn pbr_tri(&mut self, p: [f32; 3], n: [f32; 3], surface: solidcraft_viewport::surface::OpaqueSurface) {
        let base = surface.base_color().to_f32();
        let parameters = [surface.metallic() as f32, surface.roughness() as f32, surface.dielectric_ior() as f32];
        for value in p.into_iter().chain(n).chain(base).chain(parameters) {
            self.pbr.extend_from_slice(&value.to_le_bytes());
        }
    }
    pub fn tri(&mut self, p: [f32; 3], n: [f32; 3], c: PaletteIndex) {
        for v in p.iter().chain(&n) {
            self.tris.extend_from_slice(&v.to_le_bytes());
        }
        self.tris.extend_from_slice(&c.0.to_le_bytes());
        self.tris.extend_from_slice(&NO_VALUE.to_le_bytes());
    }
    /// [`GpuScene::tri`] with a value ([`TRI_VALUE_AT`]), for a mesh coloured by its values.
    pub fn tri_value(&mut self, p: [f32; 3], n: [f32; 3], c: PaletteIndex, value: f32) {
        push_tri(&mut self.tris, p, n, c, value.to_bits());
    }
    /// [`GpuScene::open_tri`] with a value.
    pub fn open_tri_value(&mut self, p: [f32; 3], n: [f32; 3], c: PaletteIndex, value: f32) {
        push_tri(&mut self.open_tris, p, n, c, value.to_bits());
    }
    /// [`GpuScene::glass_tri`] with a value.
    pub fn glass_tri_value(&mut self, p: [f32; 3], n: [f32; 3], c: PaletteIndex, value: f32) {
        push_tri(&mut self.glass, p, n, c, value.to_bits());
    }
    /// A vertex of an open body's opaque triangle (see [`GpuScene::open_tris`]).
    pub fn open_tri(&mut self, p: [f32; 3], n: [f32; 3], c: PaletteIndex) {
        for v in p.iter().chain(&n) {
            self.open_tris.extend_from_slice(&v.to_le_bytes());
        }
        self.open_tris.extend_from_slice(&c.0.to_le_bytes());
        self.open_tris.extend_from_slice(&NO_VALUE.to_le_bytes());
    }
    /// A vertex of a hovered face (see [`GpuScene::hover_faces`]).
    pub fn hover_face_tri(&mut self, p: [f32; 3], n: [f32; 3], c: PaletteIndex) {
        push_tri(&mut self.hover_faces, p, n, c, NO_VALUE);
    }
    /// A vertex of the ground-plane shadow (see [`GpuScene::shadow`]).
    pub fn shadow_tri(&mut self, p: [f32; 3], c: PaletteIndex) {
        for v in p.iter().chain(&[0.0; 3]) {
            self.shadow.extend_from_slice(&v.to_le_bytes());
        }
        self.shadow.extend_from_slice(&c.0.to_le_bytes());
        self.shadow.extend_from_slice(&NO_VALUE.to_le_bytes());
    }
    pub fn trans_tri(&mut self, p: [f32; 3], n: [f32; 3], c: PaletteIndex) {
        // The same bytes as a line record: position, normal, palette index, no value.
        self.trans.extend_from_slice(&line_record(p, n, c, NO_VALUE));
    }
    /// A line shown only where the model hides it.
    pub fn hidden_line(&mut self, a: [f32; 3], b: [f32; 3], c: PaletteIndex, width: f32) {
        self.hidden.extend_from_slice(&line_record(a, b, c, width.to_bits()));
    }

    /// Room for `lines` more lines and `hidden` more hidden lines, so a highlight of many edges
    /// is written without growing its buffers line by line.
    pub fn reserve_lines(&mut self, lines: usize, hidden: usize) {
        let _ = self.lines.try_reserve(lines.saturating_mul(LINE_SIZE));
        let _ = self.hidden.try_reserve(hidden.saturating_mul(LINE_SIZE));
    }
    /// A vertex of a closed see-through body: into `glass`, and into `cut_glass` for a section's
    /// cap ([`GpuScene::cut_glass`]); `value` as [`GpuScene::glass_tri_value`] takes it.
    pub fn closed_glass_tri(&mut self, p: [f32; 3], n: [f32; 3], c: PaletteIndex, value: Option<f32>) {
        let value = value.map_or(NO_VALUE, f32::to_bits);
        push_tri(&mut self.glass, p, n, c, value);
        push_tri(&mut self.cut_glass, p, n, c, value);
    }
    pub fn glass_tri(&mut self, p: [f32; 3], n: [f32; 3], c: PaletteIndex) {
        for v in p.iter().chain(&n) {
            self.glass.extend_from_slice(&v.to_le_bytes());
        }
        self.glass.extend_from_slice(&c.0.to_le_bytes());
        self.glass.extend_from_slice(&NO_VALUE.to_le_bytes());
    }
    pub fn ghost_tri(&mut self, p: [f32; 3], n: [f32; 3], c: PaletteIndex) {
        for v in p.iter().chain(&n) {
            self.ghost.extend_from_slice(&v.to_le_bytes());
        }
        self.ghost.extend_from_slice(&c.0.to_le_bytes());
        self.ghost.extend_from_slice(&NO_VALUE.to_le_bytes());
    }
    pub fn xray_tri(&mut self, p: [f32; 3], n: [f32; 3], c: PaletteIndex) {
        for v in p.iter().chain(&n) {
            self.xray.extend_from_slice(&v.to_le_bytes());
        }
        self.xray.extend_from_slice(&c.0.to_le_bytes());
        self.xray.extend_from_slice(&NO_VALUE.to_le_bytes());
    }
    /// A line under everything (see [`GpuScene::under`]).
    pub fn under_line(&mut self, a: [f32; 3], b: [f32; 3], c: PaletteIndex, width: f32) {
        self.under.extend_from_slice(&line_record(a, b, c, width.to_bits()));
    }
    /// A translucent triangle of a plane a section does not cut (see [`GpuScene::guide_trans`]).
    pub fn guide_tri(&mut self, p: [f32; 3], c: PaletteIndex) {
        for v in p.iter().chain(&[0.0; 3]) {
            self.guide_trans.extend_from_slice(&v.to_le_bytes());
        }
        self.guide_trans.extend_from_slice(&c.0.to_le_bytes());
        self.guide_trans.extend_from_slice(&NO_VALUE.to_le_bytes());
    }
    /// A depth-tested line a section does not cut (see [`GpuScene::guide_lines`]).
    pub fn guide_line(&mut self, a: [f32; 3], b: [f32; 3], c: PaletteIndex, width: f32) {
        for v in a.iter().chain(&b) {
            self.guide_lines.extend_from_slice(&v.to_le_bytes());
        }
        self.guide_lines.extend_from_slice(&c.0.to_le_bytes());
        self.guide_lines.extend_from_slice(&width.to_le_bytes());
    }
    /// A thick highlight along an edge (a selected or hovered edge with its halo), lit like a
    /// thin cylinder around it: its depth is pulled toward the eye by its half width times how
    /// steeply the faces beside it are seen (`normals`: theirs along the segment; zero when
    /// unknown), so a face seen at a grazing angle no longer buries part of the band (it showed as
    /// a thin wedge instead of a line). See [`lifted_width`] for how this travels.
    pub fn lifted_line(&mut self, a: [f32; 3], b: [f32; 3], c: PaletteIndex, width: f32, normals: [[f32; 3]; 2]) {
        self.lifted_line_word(a, b, c, lifted_width(width, normals));
    }
    /// [`GpuScene::lifted_line`] with its width word already worked out ([`lifted_width`]), for
    /// many segments that share it.
    pub fn lifted_line_word(&mut self, a: [f32; 3], b: [f32; 3], c: PaletteIndex, word: u32) {
        self.lines.extend_from_slice(&line_record(a, b, c, word));
    }
    /// A stroke of a cosmetic thread, whose neighbours are `apart` millimetres away on a wall of this
    /// `diameter`. The shader fades it where either is small on the screen (`hatch_fade`), so the
    /// scene stays as it is while the view zooms.
    pub fn hatch_line(&mut self, a: [f32; 3], b: [f32; 3], c: PaletteIndex, [apart, diameter]: [f32; 2]) {
        self.lines.extend_from_slice(&line_record(a, b, c, hatch_width(apart, diameter)));
    }
    pub fn line(&mut self, a: [f32; 3], b: [f32; 3], c: PaletteIndex, width: f32, on_top: bool) {
        let out = if on_top { &mut self.overlay } else { &mut self.lines };
        out.extend_from_slice(&line_record(a, b, c, width.to_bits()));
    }

    /// A round stroke path. Positive width is in pixels, negative width is projected at unit eye depth.
    pub fn ink_path(&mut self, points: impl Iterator<Item = [f32; 3]>, color: PaletteIndex, width: f32) {
        let word = width.to_bits();
        let mut points = points;
        let Some(mut a) = points.next() else { return };
        for b in points {
            self.ink.extend_from_slice(&line_record(a, b, color, word));
            a = b;
        }
    }
}

/// One line's [`LINE_SIZE`] bytes: its ends, its palette index and its width word (an `f32`'s
/// bits, [`lifted_width`]'s or [`hatch_width`]'s).
fn line_record(a: [f32; 3], b: [f32; 3], c: PaletteIndex, width: u32) -> [u8; LINE_SIZE] {
    let mut out = [0u8; LINE_SIZE];
    let words = a.into_iter().chain(b).map(f32::to_bits).chain([c.0, width]);
    for (chunk, word) in out.as_chunks_mut::<4>().0.iter_mut().zip(words) {
        *chunk = word.to_le_bytes();
    }
    out
}

pub type SceneSlot = Arc<Mutex<Option<GpuScene>>>;

/// Where the product preview's geometry upload reports a GPU error it caught (out of memory, a
/// buffer the device refused): the preview shows it instead of drawing.
pub type UploadError = Arc<Mutex<Option<String>>>;

/// A reference image (canvas or decal): a textured quad, depth-tested against the model.
#[derive(Clone)]
pub struct GpuImage {
    pub id: u64,
    /// Changes when the pixels change (the texture is re-uploaded).
    pub version: u64,
    pub size: [u32; 2],
    /// Straight RGBA8, `size[0] * size[1] * 4` bytes.
    pub rgba: Arc<Vec<u8>>,
    /// Bottom-left, bottom-right, top-right, top-left of the image.
    pub corners: [[f32; 3]; 4],
    pub opacity: f32,
    /// The part of the image drawn, as triangles whose corners are `[x, y, z, s, t]`: a point on
    /// the image and its image coordinates (0 to 1 from the bottom-left corner along the bottom
    /// and up the left edge). A decal's face, without a hole cut after it (#25562). `None`: the
    /// whole quad.
    pub region: Option<Arc<Vec<[[f32; 5]; 3]>>>,
    /// The motion slot of the body under each triangle of `region`, in their order: a picture on a
    /// body the frame draws moved ([`Frame::motions`]) moves with it. Empty: none of it moves.
    pub moved_by: Vec<u32>,
    /// The picture repeats along its width past `s` 0 to 1 (a weld bead's texture,
    /// [`bead_texture`]), drawn with mip levels so it fades, not shimmers, as it gets smaller.
    /// Off: a reference image, clamped to its edges.
    pub tiled: bool,
}

/// Texture dimensions are adapter limits, independently of the source image's tracing grid.
fn canvas_image_bytes_fit([w, h]: [u32; 2], bytes: usize, limit: u32) -> bool {
    w != 0 && h != 0 && w <= limit && h <= limit && (w as usize).checked_mul(h as usize).and_then(|pixels| pixels.checked_mul(4)) == Some(bytes)
}

/// Image vertex: position (3 × f32), uv (2 × f32), opacity (f32), motion slot (u32).
const IMG_SIZE: usize = 28;

/// An image's triangles as vertices ([`IMG_SIZE`] bytes each): its whole quad on its four
/// corners as given (a plugin screen's tile on a curved face need not be flat), or the triangles
/// of its region, each corner at its point and showing the picture's pixel at its `[s, t]`.
fn image_vertices(img: &GpuImage) -> Vec<u8> {
    let Some(tris) = img.region.as_deref() else {
        let c = img.corners;
        let uv = [[0.0_f32, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];
        let mut bytes = Vec::with_capacity(6 * IMG_SIZE);
        for k in [0, 1, 2, 0, 2, 3] {
            for v in c[k].iter().chain(&uv[k]).chain(std::iter::once(&img.opacity)) {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            bytes.extend_from_slice(&UNMOVED_SLOT.to_le_bytes());
        }
        return bytes;
    };
    let mut bytes = Vec::with_capacity(tris.len() * 3 * IMG_SIZE);
    for (i, tri) in tris.iter().enumerate() {
        let motion = img.moved_by.get(i).copied().unwrap_or(UNMOVED_SLOT);
        for [x, y, z, s, t] in tri {
            for v in [*x, *y, *z, *s, 1.0 - t, img.opacity] {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            bytes.extend_from_slice(&motion.to_le_bytes());
        }
    }
    bytes
}

/// Ambient occlusion samples per shaded pixel in a still picture (the shader's most).
pub const AO_SAMPLES: u32 = 32;

/// Ambient occlusion samples per shaded pixel while the view moves (#7165): a quarter of the
/// still picture's, on the same turned pattern, so orbiting costs less and shows no copies of
/// nearby parts (#4167).
pub const AO_SAMPLES_MOVING: u32 = 8;

/// Per-frame parameters.
pub struct Frame {
    /// Bounded unshadowed product-light preview. None retains the fixed studio.
    pub product_lights: Option<Vec<[f32; 16]>>,
    /// Product preview uses its own batches, retaining the Design viewport's uploads.
    pub product: bool,
    /// Product preview only: receives a GPU error raised by its geometry upload.
    pub upload_error: Option<UploadError>,
    pub key: u64,
    pub slot: SceneSlot,
    pub sketch_key: u64,
    pub sketch_slot: SceneSlot,
    /// The ground or sketch grid ([`GpuScene::under`] alone), a scene of its own: it follows the
    /// view exactly, also while the sketch scene is kept.
    pub grid_key: u64,
    pub grid_slot: SceneSlot,
    /// The highlight scene and its key.
    pub hl_key: u64,
    pub hl_slot: SceneSlot,
    /// The whole hovered body the model's own draw lights: its placement (found in the model
    /// scene the renderer holds, [`GpuScene::instance_rows`]) is drawn with [`HOVER_FLAG`], so
    /// the shaders add [`Frame::hover_tint`] to its colour and it keeps the model's lighting and
    /// occlusion. A name the model scene does not place lights nothing.
    pub hover_body: Option<String>,
    /// The live preview scene and its key.
    pub pv_key: u64,
    pub pv_slot: SceneSlot,
    /// Preview reselect: skip drawing the preview while Primary rolls it back.
    pub pv_hide: bool,
    /// World bounds of the active preview. Ground effects update their small receiver without
    /// changing the model scene's key or re-uploading model geometry/colours.
    pub preview_bounds: Option<solidcraft_viewport::vec::Bounds>,
    /// Column-major view-projection.
    pub view_proj: [[f32; 4]; 4],
    /// Each column's depth turned round (w - z) for a reversed depth buffer, worked out in f64
    /// (`Mat4::turned_depth_f32`). None: taken from `view_proj`, which is exact enough while the
    /// near plane is not tiny beside the scene.
    pub turned_depth: Option<[f32; 4]>,
    /// Direction toward the eye (for lighting).
    pub back: [f32; 3],
    /// Viewport size in physical pixels.
    pub size_px: [f32; 2],
    /// Section cut: up to [`MAX_SECTION_PLANES`] planes (normal, d), the first ones; fragments
    /// with normal·p > d for any one are hidden. A zero normal: no plane (the first: no section).
    pub clip: [[f32; 4]; MAX_SECTION_PLANES],
    /// Each clip plane's hatch, an index into `solidcraft_viewport::SECTION_HATCH_ANGLES`.
    pub clip_hatch: [usize; MAX_SECTION_PLANES],
    /// Every shown body is selected (a whole-body `select.all`): `fs_solid` colours each body
    /// with [`Frame::selection_tint`] instead of its own, so one uniform covers the whole model
    /// without a highlight entry per body.
    ///
    /// It matches one body's selection tint to a mean of 5.6 of 255 (`6ed8b279a4`), with the
    /// residual on the silhouette: about half of the differing pixels lie within 2 px of it,
    /// where the highlight pass biases toward the eye (`highlight_depth`) while the model pass
    /// biases away by `FACE_BIAS`, so the two win slightly different samples. Making them
    /// identical would mean drawing the selection as a second biased pass, which is the per-body
    /// geometry this flag exists to avoid.
    pub selection_all: bool,
    /// Colour of the inside of cut bodies (straight sRGB, 0..1); alpha 1 hatches it, 0 leaves it plain in the body's colour.
    pub cap: [f32; 4],
    /// Canvases and decals.
    pub images: Vec<GpuImage>,
    /// Point clouds and their cells.
    pub clouds: Vec<GpuCloud>,
    /// Surface analysis: (mode: 0 none, 1 zebra, 2 draft, 3 curvature, 4 environment,
    /// 5 accessibility, 6 values; parameter; scale, the zebra's white share or the values'
    /// high end; size, or 1 for a zebra of isophotes) and the pull / access / zebra bar direction,
    /// or the isophotes' light.
    pub analysis: [f32; 8],
    /// The analysis colours and the stripe flag ([`analysis_colors`]).
    pub analysis_colors: [f32; 44],
    /// Accessibility: the depth map seen from the access direction.
    pub access: Option<AccessMap>,
    /// Draw silhouette outlines around the model (visual styles with edges).
    pub outline: bool,
    /// Eye position and 1 for a perspective camera (0: orthographic), for the section cap's depth
    /// and the depth bias.
    pub eye: [f32; 4],
    /// World-space occlusion radius; zero skips the depth prepass and all AO sampling.
    pub ao_radius: f32,
    /// Occlusion samples per shaded pixel: [`AO_SAMPLES`] for a still picture,
    /// [`AO_SAMPLES_MOVING`] while the view moves (#7165).
    pub ao_samples: u32,
    /// How far (pixels) an instanced part's edges may stray where drawn: [`EDGE_PX`] for a still
    /// picture, [`EDGE_PX_MOVING`] while the view moves.
    pub edge_px: f32,
    /// Optional triangle error in physical pixels for spatial culling and adaptive detail.
    pub coarse_lod_px: Option<f32>,
    /// The view is moving: the GPU cull leaves out the placements the last frame's depth hides
    /// ([`hiz`]). A part that comes into view may be missing for a frame; a still view (false)
    /// draws every placement in view.
    pub occlusion: bool,
    /// Supersampling (#1288): draw the frame this many times the viewport's pixels in each
    /// direction and filter it down (1: off). Under 1 the frame is drawn smaller and filtered up
    /// (the product preview past its pixel budget, #1464).
    pub ssaa: f32,
    /// Whole-body hover highlight: added to the body's own colour before lighting (sRGB 0..1).
    pub hover_tint: [f32; 3],
    /// Whole-body selection highlight: a selected body's colour before lighting (sRGB 0..1).
    pub selection_tint: [f32; 3],
    /// The section hatch colours by part (straight sRGB, 0..1; the first the cap's own): what a
    /// cut body whose palette entries carry a hatch ([`Palette::set_hatch`]) is tinted toward.
    pub hatch: [[f32; 3]; solidcraft_viewport::hatch::HATCH_COLOURS],
    /// The world's up direction and 1 to shade in linear light with a sky fill that follows it
    /// (#7974); 0 shades as before. Plus 2: opaque faces get their material finish (a palette
    /// entry's PBR material, else a satin one) in a studio around that up direction; plus 8: in the
    /// classic look. Zero (the product preview, captures): lit as before.
    pub sky: [f32; 4],
    /// Bodies being dragged (a component's Move triad), drawn moved; `None`: none.
    pub moving: Option<MovingLayer>,
    /// Bodies drawn moved where they are, each by the motion in the slot its palette entries
    /// name ([`Palette::set_motion`]); empty: none. Nothing is built or uploaded for them.
    pub motions: Motions,
    /// The ground the ambient occlusion darkens, when it is not the one the model scene was
    /// built with ([`GpuScene::ground_ao`]): under bodies drawn moved, where they are drawn.
    /// `None`: the model scene's.
    pub ground: Option<GroundAo>,
}

/// The bodies a component's Move triad drags: a scene of their own, built once where the drag
/// found them and drawn moved by `transform` at every frame, so a frame of the drag builds,
/// uploads and evaluates nothing (the model scene leaves them out meanwhile).
#[derive(Clone)]
pub struct MovingLayer {
    pub key: u64,
    pub slot: SceneSlot,
    /// Column-major: from where the scene was built to where it is drawn (a rigid motion).
    pub transform: [[f32; 4]; 4],
}

/// Heights of the model seen from a direction (an orthographic depth map): a point is reachable
/// from that direction when nothing lies above it.
#[derive(Clone)]
pub struct AccessMap {
    pub version: u64,
    pub size: u32,
    /// Row-major heights along the direction (−∞ where nothing is).
    pub depth: Arc<Vec<f32>>,
    /// Map axes: pixel = (p·u + u.w, p·v + v.w) × scale.
    pub u: [f32; 4],
    pub v: [f32; 4],
    pub scale: f32,
}

/// The accessibility depth map's resolution (pixels per side).
pub const ACCESS_SIZE: u32 = 1024;

impl AccessMap {
    /// The depth map of `meshes` seen along `dir` (`version`: what the GPU uploads it by):
    /// rasterise the triangles seen along `dir` (orthographic), keeping the highest point per pixel.
    pub fn build(meshes: &[&cad_mesh::Mesh], dir: Vec3, version: u64) -> Option<AccessMap> {
        let d = dir.normalized()?;
        let u = d.cross(if d.x.abs() < 0.9 { Vec3::X } else { Vec3::Y }).normalized()?;
        let v = d.cross(u);
        let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for m in meshes {
            for p in &m.positions {
                let (a, b) = (p.dot(u), p.dot(v));
                lo = [lo[0].min(a), lo[1].min(b)];
                hi = [hi[0].max(a), hi[1].max(b)];
            }
        }
        let ext = (hi[0] - lo[0]).max(hi[1] - lo[1]);
        if !(ext.is_finite() && ext > 1e-9) {
            return None;
        }
        let n = ACCESS_SIZE as usize;
        let scale = (ACCESS_SIZE - 2) as f64 / ext;
        // One pixel of margin on each side.
        let (ou, ov) = (-lo[0] + 1.0 / scale, -lo[1] + 1.0 / scale);
        let mut depth = vec![f32::NEG_INFINITY; n * n];
        for m in meshes {
            for t in &m.triangles {
                let q: Vec<(f64, f64, f64)> = t
                    .iter()
                    .filter_map(|i| m.positions.get(*i as usize))
                    .map(|p| ((p.dot(u) + ou) * scale, (p.dot(v) + ov) * scale, p.dot(d)))
                    .collect();
                let [a, b, c] = q[..] else { continue };
                let area = (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
                let (x0, x1) = (a.0.min(b.0).min(c.0).floor().max(0.0) as usize, (a.0.max(b.0).max(c.0).ceil() as usize).min(n - 1));
                let (y0, y1) = (a.1.min(b.1).min(c.1).floor().max(0.0) as usize, (a.1.max(b.1).max(c.1).ceil() as usize).min(n - 1));
                // Edge-on triangles: their vertices still count.
                if area.abs() < 1e-12 {
                    for p in [a, b, c] {
                        let (x, y) = (p.0 as usize, p.1 as usize);
                        if let Some(z) = depth.get_mut(y * n + x) {
                            *z = z.max(p.2 as f32);
                        }
                    }
                    continue;
                }
                for y in y0..=y1 {
                    for x in x0..=x1 {
                        let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
                        let w0 = ((b.0 - px) * (c.1 - py) - (b.1 - py) * (c.0 - px)) / area;
                        let w1 = ((c.0 - px) * (a.1 - py) - (c.1 - py) * (a.0 - px)) / area;
                        let w2 = 1.0 - w0 - w1;
                        if w0 < -1e-9 || w1 < -1e-9 || w2 < -1e-9 {
                            continue;
                        }
                        let z = (w0 * a.2 + w1 * b.2 + w2 * c.2) as f32;
                        if let Some(cell) = depth.get_mut(y * n + x) {
                            *cell = cell.max(z);
                        }
                    }
                }
            }
        }
        Some(AccessMap {
            version,
            size: ACCESS_SIZE,
            depth: Arc::new(depth),
            u: [u.x as f32, u.y as f32, u.z as f32, ou as f32],
            v: [v.x as f32, v.y as f32, v.z as f32, ov as f32],
            scale: scale as f32,
        })
    }
}

/// The shader's surface analysis uniform (see [`Frame::analysis`]) for `mode`; Accessibility
/// reads its depth map's scale and size from `access`.
pub fn analysis_uniform(mode: Option<solidcraft_viewport::AnalysisMode>, access: Option<&AccessMap>) -> [f32; 8] {
    use solidcraft_viewport::AnalysisMode as A;
    match mode {
        Some(A::Zebra { stripes, direction, width }) => {
            [1.0, stripes as f32, width.clamp(0.05, 0.95) as f32, 0.0, direction.x as f32, direction.y as f32, direction.z as f32, 0.0]
        }
        Some(A::Isophotes { stripes, light }) => [1.0, stripes as f32, 0.5, 1.0, light.x as f32, light.y as f32, light.z as f32, 0.0],
        Some(A::Draft { pull, angle }) => [2.0, angle as f32, 0.0, 0.0, pull.x as f32, pull.y as f32, pull.z as f32, 0.0],
        Some(A::Overhang { direction, angle, plate_level: Some(level) }) => {
            let (sine, cosine) = angle.to_radians().sin_cos();
            let uniform = [7.0, sine as f32, cosine as f32, level as f32, direction.x as f32, direction.y as f32, direction.z as f32, 0.0];
            if uniform.iter().all(|v| v.is_finite()) { uniform } else { [0.0; 8] }
        }
        Some(A::Curvature { radius }) => [3.0, radius as f32, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        Some(A::Environment) => [4.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        Some(A::Values { low, high }) => [6.0, low as f32, high as f32, 0.0, 0.0, 0.0, 1.0, 0.0],
        Some(A::Thickness { low, high, clip_low, focus }) => {
            [8.0, low as f32, high as f32, 0.0, if clip_low { 1.0 } else { 0.0 }, if focus { 1.0 } else { 0.0 }, 1.0, 0.0]
        }
        Some(A::Access { dir }) => {
            let (scale, size, eps) = access.map(|m| (m.scale, m.size as f32, 1.5 / m.scale.max(1e-9))).unwrap_or((0.0, 0.0, 0.0));
            [5.0, eps, scale, size, dir.x as f32, dir.y as f32, dir.z as f32, 0.0]
        }
        Some(A::Overhang { plate_level: None, .. }) | None => [0.0; 8],
    }
}

/// Vertices (or line instances) on the GPU, in as many buffers as the device's buffer size
/// limit needs: a large import's triangles can exceed one buffer (#883).
#[derive(Clone)]
struct Batch {
    /// Each buffer and its vertex (instance) count.
    parts: Vec<(wgpu::Buffer, u32)>,
    /// Bytes per buffer (all but the last are full).
    chunk: usize,
}

/// A chunk of planned bodies on the GPU: their evaluated mesh and a colour per vertex.
#[derive(Clone)]
struct PlannedDraw {
    mesh: Arc<crate::GpuMesh>,
    colors: wgpu::Buffer,
    /// Its bodies' class and whether they are closed: a chunk holds bodies of one class, all
    /// closed or all open.
    class: TriClass,
    closed: bool,
    /// The address of each plan in the chunk, in `mesh.parts` order: a whole-body highlight
    /// finds the evaluated triangles of the body it lights.
    plans: Vec<usize>,
}

impl PlannedDraw {
    /// The part drawn from the plan at `address`, if this chunk holds it.
    fn part_of(&self, address: usize) -> Option<&crate::Part> {
        self.plans.iter().position(|p| *p == address).and_then(|i| self.mesh.parts.get(i))
    }
}

/// An [`InstancedMesh`]'s triangles on the GPU (kept while its key comes back).
#[derive(Clone)]
enum SharedGpu {
    /// Shared vertices and their indices.
    Indexed { vertices: wgpu::Buffer, indices: wgpu::Buffer, count: u32 },
    /// Too large for one buffer: unshared, in as many buffers as it takes.
    Unshared(Batch),
    /// In the indirect draws' arena ([`indirect::Arena`]), `count` indices from `first_index`,
    /// not uploaded a second time.
    InArena { vertices: wgpu::Buffer, indices: wgpu::Buffer, first_index: u32, count: u32, base_vertex: i32 },
}

impl SharedGpu {
    fn new(device: &wgpu::Device, tris: &SharedTris) -> Option<SharedGpu> {
        let limit = device.limits().max_buffer_size;
        let index_bytes = (tris.indices.len() * 4) as u64;
        if tris.vertices.is_empty() || tris.indices.is_empty() || upload_refused() {
            return None;
        }
        if tris.vertices.len() as u64 > limit || index_bytes > limit {
            return upload(device, "sc_instanced_unshared", &tris.unshared(), SHARED_SIZE).map(SharedGpu::Unshared);
        }
        let buffer = |label: &str, contents: &[u8], usage: wgpu::BufferUsages| buffer_init(device, label, contents, usage);
        let indices: Vec<u8> = tris.indices.iter().flat_map(|i| i.to_le_bytes()).collect();
        Some(SharedGpu::Indexed {
            vertices: buffer("sc_instanced_vertices", &tris.vertices, wgpu::BufferUsages::VERTEX)?,
            indices: buffer("sc_instanced_indices", &indices, wgpu::BufferUsages::INDEX)?,
            count: u32::try_from(tris.indices.len()).unwrap_or(u32::MAX),
        })
    }
}

/// How far (pixels) a level of detail may stray from the full triangles where a placement is
/// drawn from it.
pub const LOD_PX: f32 = 0.75;

/// Pixels per millimetre where a placement (`rows`, see [`INSTANCE_SIZE`]) of a box (`bounds`)
/// is nearest the eye, along whichever of its axes shows largest, in the view `vp` (columns) of
/// `size` pixels. Infinite when a corner of it is at or behind the eye, or for a box that is not
/// finite: such a placement is drawn in full.
pub fn placement_scale(rows: &[[f32; 4]; 3], bounds: &[[f32; 3]; 2], vp: &[[f32; 4]; 4], size: [f32; 2]) -> f32 {
    PlacedBox::new(*rows, bounds, vp).scale(size)
}

/// [`placement_scale`] along whichever direction shows largest, not only the box's axes: the
/// most pixels a millimetre of the part covers there (a step across the axes, seen from along
/// a diagonal, shows larger than any one axis). Infinite where [`placement_scale`] is.
pub fn placement_stretch(rows: &[[f32; 4]; 3], bounds: &[[f32; 3]; 2], vp: &[[f32; 4]; 4], size: [f32; 2]) -> f32 {
    PlacedBox::new(*rows, bounds, vp).stretch(size)
}

/// The coarsest level whose error (mm; level 0, the full triangles, has none) stays under
/// [`LOD_PX`] at `scale` pixels per millimetre.
pub fn level_for(errors: &[f32], scale: f32) -> usize {
    level_for_error(errors, scale, LOD_PX)
}

fn level_for_error(errors: &[f32], scale: f32, tolerance: f32) -> usize {
    errors.iter().rposition(|e| *e * scale <= tolerance).unwrap_or(0)
}

/// Whether a box (`bounds`, min and max) moved by a placement (`rows`, see [`INSTANCE_SIZE`])
/// may be seen in the view `vp` (the view-projection, columns, depth 0 near and 1 far): `false`
/// only when all its corners lie beyond the same side of the view (left, right, top, bottom,
/// before the near plane or past the far one). Tested on the clip-space corners, so it holds for
/// corners behind the eye too.
pub fn placed_box_in_view(rows: &[[f32; 4]; 3], bounds: &[[f32; 3]; 2], vp: &[[f32; 4]; 4]) -> bool {
    PlacedBox::new(*rows, bounds, vp).in_view()
}

/// A placement (`rows`, see [`INSTANCE_SIZE`]) of a box (`bounds`) in the view `vp`, with its
/// corners taken to clip space once: whether it is in view ([`placed_box_in_view`]) and how
/// finely to draw it ([`placement_scale`], [`placement_stretch`]) all read the same corners, so
/// a frame's cull takes each placement's corners through the view once, not once per question.
pub(crate) struct PlacedBox<'a> {
    rows: [[f32; 4]; 3],
    bounds: &'a [[f32; 3]; 2],
    vp: &'a [[f32; 4]; 4],
    /// The corners in clip space (corner `i` takes the high end along axis `k` where bit `k` of
    /// `i` is set); `None` for a box that is not finite.
    corners: Option<[[f32; 4]; 8]>,
}

impl<'a> PlacedBox<'a> {
    pub(crate) fn new(rows: [[f32; 4]; 3], bounds: &'a [[f32; 3]; 2], vp: &'a [[f32; 4]; 4]) -> Self {
        let [lo, hi] = bounds;
        let finite = lo.iter().chain(hi).all(|x| x.is_finite());
        let mut placed = PlacedBox { rows, bounds, vp, corners: None };
        if finite {
            placed.corners = Some(std::array::from_fn(|i| placed.clip(placed.corner(i))));
        }
        placed
    }

    /// Corner `i` of the box, in the part's millimetres.
    fn corner(&self, i: usize) -> [f32; 3] {
        let [lo, hi] = self.bounds;
        [if i & 1 == 0 { lo[0] } else { hi[0] }, if i & 2 == 0 { lo[1] } else { hi[1] }, if i & 4 == 0 { lo[2] } else { hi[2] }]
    }

    /// A point of the part (millimetres) in clip space.
    fn clip(&self, p: [f32; 3]) -> [f32; 4] {
        let (rows, vp) = (&self.rows, self.vp);
        let w = rows.map(|r| r[0] * p[0] + r[1] * p[1] + r[2] * p[2] + r[3]);
        std::array::from_fn(|k| vp[0][k] * w[0] + vp[1][k] * w[1] + vp[2][k] * w[2] + vp[3][k])
    }

    /// See [`placed_box_in_view`]: a box that is not finite is always in view.
    pub(crate) fn in_view(&self) -> bool {
        let Some(corners) = &self.corners else { return true };
        // Per plane, whether every corner so far is outside it: x > w, -x > w, y > w, -y > w, z < 0, z > w.
        let mut out = [true; 6];
        for c in corners {
            let outside = [c[0] > c[3], -c[0] > c[3], c[1] > c[3], -c[1] > c[3], c[2] < 0.0, c[2] > c[3]];
            for (o, x) in out.iter_mut().zip(outside) {
                *o &= x;
            }
        }
        !out.iter().any(|o| *o)
    }

    fn subpixel(&self, size: [f32; 2]) -> bool {
        let Some(corners) = self.corners.as_ref() else { return false };
        let mut lo = [f32::INFINITY; 2];
        let mut hi = [f32::NEG_INFINITY; 2];
        for p in corners {
            if !p.iter().all(|v| v.is_finite()) || p[3] <= 1e-6 || p[2] < 0.0 {
                return false;
            }
            for axis in 0..2 {
                let x = p[axis] / p[3] * size[axis] * 0.5;
                lo[axis] = lo[axis].min(x);
                hi[axis] = hi[axis].max(x);
            }
        }
        (0..2).all(|i| hi[i] - lo[i] < 1.0)
    }

    /// Pixels a millimetre along each axis of the box covers where it is nearest the eye, in a
    /// view of `size` pixels (see [`placement_scale`]); `None` when it is drawn in full.
    pub(crate) fn axes(&self, size: [f32; 2]) -> Option<[[f32; 2]; 3]> {
        let corners = self.corners.as_ref()?;
        let mut nearest = (f32::INFINITY, 0);
        for (i, c) in corners.iter().enumerate() {
            let w = c[3];
            if !(w > 1e-6) {
                return None;
            }
            if w < nearest.0 {
                nearest = (w, i);
            }
        }
        let screen = |c: [f32; 4]| [c[0] / c[3] * size[0] * 0.5, c[1] / c[3] * size[1] * 0.5];
        let [lo, hi] = self.bounds;
        let c = self.corner(nearest.1);
        let at = screen(corners[nearest.1]);
        let mut axes = [[0.0f32; 2]; 3];
        for (k, axis) in axes.iter_mut().enumerate() {
            // A step of a hundredth of the box (at least a micrometre) along each axis.
            let step = ((hi[k] - lo[k]) * 0.01).max(1e-3);
            let mut q = c;
            q[k] += step;
            let qc = self.clip(q);
            if !(qc[3] > 1e-6) {
                return None;
            }
            let s = screen(qc);
            *axis = [(s[0] - at[0]) / step, (s[1] - at[1]) / step];
        }
        Some(axes)
    }

    /// See [`placement_scale`].
    pub(crate) fn scale(&self, size: [f32; 2]) -> f32 {
        Self::scale_of(self.axes(size))
    }

    /// See [`placement_stretch`].
    pub(crate) fn stretch(&self, size: [f32; 2]) -> f32 {
        Self::stretch_of(self.axes(size))
    }

    /// [`placement_scale`] from the box's [`axes`](Self::axes).
    pub(crate) fn scale_of(axes: Option<[[f32; 2]; 3]>) -> f32 {
        let Some(axes) = axes else { return f32::INFINITY };
        let scale = axes.iter().map(|[x, y]| (x * x + y * y).sqrt()).fold(0.0f32, f32::max);
        if scale.is_finite() { scale } else { f32::INFINITY }
    }

    /// [`placement_stretch`] from the box's [`axes`](Self::axes).
    pub(crate) fn stretch_of(axes: Option<[[f32; 2]; 3]>) -> f32 {
        let Some(axes) = axes else { return f32::INFINITY };
        // The largest singular value of the map from the part's millimetres to pixels: the square
        // root of the larger eigenvalue of its 2 × 2 Gram matrix.
        let (mut a, mut b, mut c) = (0.0f32, 0.0f32, 0.0f32);
        for [x, y] in axes {
            a += x * x;
            b += x * y;
            c += y * y;
        }
        let half = (a - c) * 0.5;
        let stretch = ((a + c) * 0.5 + (half * half + b * b).sqrt()).sqrt();
        if stretch.is_finite() { stretch } else { f32::INFINITY }
    }
}

/// One level of an [`InstancedDraw`]: its triangles and the placements drawn from it.
#[derive(Clone)]
struct LevelDraw {
    tris: Arc<SharedGpu>,
    /// The triangles `tris` were uploaded from (the indirect arena's, [`indirect`]).
    src: Arc<SharedTris>,
    flat: bool,
    /// How far it strays from the full triangles (mm; 0 for them).
    error: f32,
    /// The placements drawn from it, first `count` of them ([`Batches::cull`]).
    instances: wgpu::Buffer,
    count: u32,
}

/// An [`InstancedMesh`] on the GPU: its triangles and coarser levels (shared with the next scene
/// while they come back), and the placements in view, each drawn from its level.
#[derive(Clone)]
struct InstancedDraw {
    /// Its mesh's index in the scene's `instanced` ([`GpuScene::instance_rows`] names it): empty
    /// meshes are left out here, so it is not the draw's own index.
    mesh: u32,
    look: InstanceLook,
    /// Its triangles enclose a volume ([`InstancedMesh::closed`]).
    closed: bool,
    /// The full triangles first, then coarser ones.
    levels: Vec<LevelDraw>,
    bounds: [[f32; 3]; 2],
    /// Every placement ([`INSTANCE_SIZE`] bytes each), as the scene has them.
    placements: Vec<u8>,
    /// Which placements the levels hold now, with their level (none drawn yet: `None`).
    shown: Option<Vec<(u32, u8)>>,
    /// The part's edges ([`InstancedMesh::edges`]), drawn at its placements ([`edges`]).
    edges: Option<Arc<SharedEdges>>,
    /// Which placements' edges are drawn now, with their edge level (`None`: all, in full).
    edges_shown: Option<Vec<(u32, u8)>>,
}

/// The box round `tris` and `edges`, the triangles and the edges drawn at one placement: whether
/// it is in view is asked once for both (#42956 review).
fn round_both([lo, hi]: [[f32; 3]; 2], edges: Option<[[f32; 3]; 2]>) -> [[f32; 3]; 2] {
    match edges {
        // Not `f32::min`, which drops a NaN: triangles of no finite box are never left out.
        Some([l, h]) => {
            [std::array::from_fn(|i| if l[i] < lo[i] { l[i] } else { lo[i] }), std::array::from_fn(|i| if h[i] > hi[i] { h[i] } else { hi[i] })]
        }
        None => [lo, hi],
    }
}

impl InstancedDraw {
    /// Draw every placement in view, from its level, with `smooth` or `flat` as the level's
    /// triangles are lit.
    pub(crate) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, smooth: &wgpu::RenderPipeline, flat: &wgpu::RenderPipeline, tally: &Tally) {
        for level in &self.levels {
            pass.set_pipeline(if level.flat { flat } else { smooth });
            level.draw(pass, tally);
        }
    }
}

/// Where a whole-body hover's placement `at` (its mesh's index in the scene's `instanced`, its
/// row there: [`GpuScene::instance_rows`]) is among `draws` (each draw's mesh index, look and
/// placement count): the draw and the row. `None` when no draw holds that mesh, the row is past
/// its placements, or the draw is not opaque: the hover then lights nothing rather than another
/// body.
fn hover_row(draws: impl IntoIterator<Item = (u32, InstanceLook, usize)>, at: (u32, u32)) -> Option<(usize, usize)> {
    let (n, (_, look, count)) = draws.into_iter().enumerate().find(|(_, (mesh, _, _))| *mesh == at.0)?;
    let row = usize::try_from(at.1).ok()?;
    (look == InstanceLook::Opaque && row < count).then_some((n, row))
}

/// Set or clear [`HOVER_FLAG`] in the palette word of placement `row` of draw `d`.
fn set_hover_flag(draws: &mut [InstancedDraw], d: usize, row: usize, on: bool) {
    let at = row * INSTANCE_SIZE + 48;
    if let Some(word) = draws.get_mut(d).and_then(|x| x.placements.get_mut(at..at + 4)) {
        let Ok(bytes) = <[u8; 4]>::try_from(&*word) else { return };
        let w = u32::from_le_bytes(bytes);
        word.copy_from_slice(&(if on { w | HOVER_FLAG } else { w & !HOVER_FLAG }).to_le_bytes());
    }
}

impl LevelDraw {
    /// Draw its placements (in vertex buffer 1).
    fn draw(&self, pass: &mut wgpu::RenderPass<'_>, tally: &Tally) {
        if self.count == 0 {
            return;
        }
        pass.set_vertex_buffer(1, self.instances.slice(..));
        match &*self.tris {
            SharedGpu::Indexed { vertices, indices, count } => {
                pass.set_vertex_buffer(0, vertices.slice(..));
                pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..*count, 0, 0..self.count);
                tally.triangles(*count, self.count);
            }
            SharedGpu::InArena { vertices, indices, first_index, count, base_vertex } => {
                pass.set_vertex_buffer(0, vertices.slice(..));
                pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(*first_index..first_index.saturating_add(*count), *base_vertex, 0..self.count);
                tally.triangles(*count, self.count);
            }
            SharedGpu::Unshared(batch) => {
                for (buffer, count) in &batch.parts {
                    pass.set_vertex_buffer(0, buffer.slice(..));
                    pass.draw(0..*count, 0..self.count);
                    tally.triangles(*count, self.count);
                }
            }
        }
    }
}

/// Most runs a class draws one by one; a class broken into more (faces of their own opacity all
/// over a body) is drawn through an index buffer instead, in one call.
const MAX_RUNS: usize = 64;

/// One class's triangles on the GPU: runs of the block's vertex buffer (no buffer of their own),
/// an index buffer for a fragmented class, or copies of its triangles when the block is too large
/// for one vertex buffer.
#[derive(Clone)]
enum ClassGpu {
    Runs(Arc<Vec<std::ops::Range<u32>>>),
    Indexed { indices: wgpu::Buffer, count: u32 },
    Unindexed(Batch),
}

/// A leaf of the display-only spatial partition. Members share a motion transform.
#[derive(Clone)]
struct SpatialCell {
    bounds: [[f32; 3]; 2],
    motion: u32,
    members: Vec<usize>,
}

fn spatial_cells(bodies: &[BodySpan]) -> Vec<SpatialCell> {
    let mut groups = std::collections::BTreeMap::<u32, Vec<usize>>::new();
    for (i, body) in bodies.iter().enumerate() {
        groups.entry(body.motion).or_default().push(i);
    }
    let mut cells = Vec::new();
    for (motion, members) in groups {
        let mut pending = vec![members];
        while let Some(mut members) = pending.pop() {
            let mut bounds = [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]];
            for b in members.iter().filter_map(|&i| bodies.get(i)) {
                // An unknown bound must stay visible, just as in the per-body frustum test.
                if (0..3).any(|i| !b.bounds[0][i].is_finite() || !b.bounds[1][i].is_finite() || b.bounds[0][i] > b.bounds[1][i]) {
                    bounds = [[f32::NAN; 3]; 2];
                    break;
                }
                let [lower, upper] = &mut bounds;
                for (edge, value) in lower.iter_mut().zip(b.bounds[0]) {
                    *edge = edge.min(value);
                }
                for (edge, value) in upper.iter_mut().zip(b.bounds[1]) {
                    *edge = edge.max(value);
                }
            }
            if members.len() <= 16 {
                cells.push(SpatialCell { bounds, motion, members });
            } else {
                let extent = |i: usize| bounds[1][i] - bounds[0][i];
                let axis = (0..3).max_by(|&a, &b| extent(a).total_cmp(&extent(b))).unwrap_or(0);
                let center = |i: usize| bodies.get(i).map_or(0.0, |b| b.bounds[0][axis] + b.bounds[1][axis]);
                let mid = members.len() / 2;
                members.select_nth_unstable_by(mid, |a, b| center(*a).total_cmp(&center(*b)));
                pending.push(members.split_off(mid));
                pending.push(members);
            }
        }
    }
    cells
}

/// A scene block on the GPU, with the bytes it was uploaded from. Each artifact is kept while
/// its `Arc` comes back, so an opacity class change uploads nothing for a class drawn by runs.
#[derive(Clone)]
struct BlockGpu {
    cells: std::sync::OnceLock<Vec<SpatialCell>>,
    bytes: Arc<BlockBytes>,
    vertices: Option<wgpu::Buffer>,
    opaque: Option<ClassGpu>,
    /// The opaque runs of closed bodies ([`BlockBytes::closed`]): `opaque`'s own when they are
    /// all of them.
    closed: Option<ClassGpu>,
    glass: Option<ClassGpu>,
    faded: Option<ClassGpu>,
    pbr: Option<ClassGpu>,
    lines: Option<Batch>,
    hidden: Option<Batch>,
    /// The runs of each class (opaque, glass, faded, PBR) without the bodies out of the view, while
    /// some are ([`Batches::cull`]); `None`: every body is drawn.
    culled: Option<[Vec<std::ops::Range<u32>>; 4]>,
    /// One indexed draw for the currently visible opaque runs, shared while their ranges match.
    visible_opaque: Option<ClassGpu>,
}

fn class_gpu(
    device: &wgpu::Device,
    fits: bool,
    vertices: &[u8],
    runs: &Arc<Vec<std::ops::Range<u32>>>,
    old: Option<(&ClassGpu, &Arc<Vec<std::ops::Range<u32>>>)>,
    same_vertices: bool,
    uploaded: &mut u64,
) -> Option<ClassGpu> {
    if runs.is_empty() || upload_refused() {
        return None;
    }
    let same_runs = old.is_some_and(|(_, old_runs)| Arc::ptr_eq(old_runs, runs));
    if !fits {
        if let (Some((ClassGpu::Unindexed(batch), _)), true) = (old, same_vertices && same_runs) {
            return Some(ClassGpu::Unindexed(batch.clone()));
        }
        let mut bytes = Vec::new();
        append_runs(vertices, runs, &mut bytes);
        *uploaded += bytes.len() as u64;
        return upload(device, "sc_block_class", &bytes, TRI_SIZE).map(ClassGpu::Unindexed);
    }
    if runs.len() <= MAX_RUNS {
        return Some(ClassGpu::Runs(runs.clone()));
    }
    if let (Some((ClassGpu::Indexed { indices, count }, _)), true) = (old, same_runs) {
        return Some(ClassGpu::Indexed { indices: indices.clone(), count: *count });
    }
    let bytes: Vec<u8> = runs.iter().flat_map(|r| r.clone()).flat_map(|i| i.to_le_bytes()).collect();
    *uploaded += bytes.len() as u64;
    let count = u32::try_from(bytes.len() / 4).unwrap_or(u32::MAX);
    let indices = buffer_init(device, "sc_block_indices", &bytes, wgpu::BufferUsages::INDEX)?;
    Some(ClassGpu::Indexed { indices, count })
}

/// Pack visible vertex indices in their original draw order. Limit the upload on a moving
/// camera to 64 KiB per draw eliminated, and at most 1 MiB for a block.
fn visible_indices(runs: &[std::ops::Range<u32>]) -> Option<Vec<u8>> {
    let saved_draws = runs.len().checked_sub(1)?;
    let budget = saved_draws.min(16) * (64 << 10);
    let count = runs.iter().try_fold(0usize, |n, run| n.checked_add(run.len()))?;
    let bytes = count.checked_mul(4)?;
    if bytes == 0 || bytes > budget {
        return None;
    }
    let mut indices = Vec::with_capacity(bytes);
    for i in runs.iter().cloned().flatten() {
        indices.extend_from_slice(&i.to_le_bytes());
    }
    Some(indices)
}

impl BlockGpu {
    fn update(device: &wgpu::Device, queue: &wgpu::Queue, old: Option<BlockGpu>, bytes: Arc<BlockBytes>, uploaded: &mut u64) -> BlockGpu {
        let fits = bytes.vertices.len() as u64 <= device.limits().max_buffer_size;
        let same_vertices = old.as_ref().is_some_and(|o| Arc::ptr_eq(&o.bytes.vertices, &bytes.vertices));
        let vertices = if !fits || bytes.vertices.is_empty() {
            None
        } else if same_vertices && old.as_ref().is_some_and(|o| o.vertices.is_some()) {
            // Only reuse a buffer that exists: a previous upload the device refused stays `None`,
            // so this retries it rather than leaving the block undrawn for good.
            old.as_ref().and_then(|o| o.vertices.clone())
        } else {
            *uploaded += bytes.vertices.len() as u64;
            // A buffer the device refuses (the product preview's upload error scope reports it)
            // leaves the block undrawn rather than panicking.
            buffer_write(device, queue, "sc_block_vertices", &bytes.vertices, wgpu::BufferUsages::VERTEX)
        };
        let mut class = |class: TriClass| {
            let old_pair = old.as_ref().and_then(|o| o.class(class).map(|c| (c, o.bytes.runs(class))));
            class_gpu(device, fits, &bytes.vertices, bytes.runs(class), old_pair, same_vertices, uploaded)
        };
        let (opaque, glass, faded, pbr) = (class(TriClass::Opaque), class(TriClass::Glass), class(TriClass::Faded), class(TriClass::Pbr));
        let closed = if bytes.closed == bytes.opaque {
            opaque.clone()
        } else {
            let old_pair = old.as_ref().and_then(|o| o.closed.as_ref().map(|c| (c, &o.bytes.closed)));
            class_gpu(device, fits, &bytes.vertices, &bytes.closed, old_pair, same_vertices, uploaded)
        };
        let keep = |old: Option<&BlockGpu>, pick: fn(&BlockBytes) -> &Arc<Vec<u8>>, old_lines: fn(&BlockGpu) -> Option<&Batch>| {
            old.filter(|o| Arc::ptr_eq(pick(&o.bytes), pick(&bytes))).and_then(old_lines).cloned()
        };
        let mut fresh = |data: &[u8], label: &str| {
            *uploaded += data.len() as u64;
            upload_write(device, queue, label, data, LINE_SIZE)
        };
        let lines = keep(old.as_ref(), |b| &b.lines, |b| b.lines.as_ref()).or_else(|| fresh(&bytes.lines, "sc_block_lines"));
        let hidden = keep(old.as_ref(), |b| &b.hidden, |b| b.hidden.as_ref()).or_else(|| fresh(&bytes.hidden, "sc_block_hidden"));
        BlockGpu { cells: Default::default(), bytes, vertices, opaque, closed, glass, faded, pbr, lines, hidden, culled: None, visible_opaque: None }
    }

    fn class(&self, class: TriClass) -> Option<&ClassGpu> {
        match class {
            TriClass::Opaque => self.opaque.as_ref(),
            TriClass::Glass => self.glass.as_ref(),
            TriClass::Faded => self.faded.as_ref(),
            TriClass::Pbr => self.pbr.as_ref(),
        }
    }

    /// Draw `class`'s triangles with the pipeline already set (`tally`: what is counted).
    fn draw(&self, pass: &mut wgpu::RenderPass<'_>, class: TriClass, tally: &Tally) {
        let draw = if class == TriClass::Opaque { self.visible_opaque.as_ref().or(self.opaque.as_ref()) } else { self.class(class) };
        self.draw_runs(pass, draw, self.culled.as_ref().and_then(|c| c.get(class as usize)), tally);
    }

    /// Draw the closed bodies' opaque and see-through triangles ([`BlockBytes::closed`]), as
    /// [`BlockGpu::draw`].
    fn draw_closed(&self, pass: &mut wgpu::RenderPass<'_>, tally: &Tally) {
        self.draw_runs(pass, self.closed.as_ref(), None, tally);
    }

    fn draw_runs(&self, pass: &mut wgpu::RenderPass<'_>, runs: Option<&ClassGpu>, culled: Option<&Vec<std::ops::Range<u32>>>, tally: &Tally) {
        // Even an indexed or split buffer needs no draw when its entire class was culled.
        if culled.is_some_and(Vec::is_empty) {
            return;
        }
        match runs {
            Some(ClassGpu::Runs(runs)) => {
                let Some(vertices) = &self.vertices else { return };
                pass.set_vertex_buffer(0, vertices.slice(..));
                let runs = culled.map_or(&runs[..], |c| &c[..]);
                for r in runs.iter() {
                    pass.draw(r.clone(), 0..1);
                    tally.triangles(r.len() as u32, 1);
                }
            }
            Some(ClassGpu::Indexed { indices, count }) => {
                let Some(vertices) = &self.vertices else { return };
                pass.set_vertex_buffer(0, vertices.slice(..));
                // A single remaining run costs the same draw as the packed index buffer.
                // Address it directly to avoid processing the culled vertices.
                if let Some([run]) = culled.map(Vec::as_slice) {
                    pass.draw(run.clone(), 0..1);
                    tally.triangles(run.len() as u32, 1);
                } else {
                    pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..*count, 0, 0..1);
                    tally.triangles(*count, 1);
                }
            }
            Some(ClassGpu::Unindexed(batch)) => {
                for (buffer, count) in &batch.parts {
                    pass.set_vertex_buffer(0, buffer.slice(..));
                    pass.draw(0..*count, 0..1);
                    tally.triangles(*count, 1);
                }
            }
            None => {}
        }
    }
}

/// The group 0 bind of the scene that owns the data being drawn: its palette (and the shared
/// uniform), or the one-entry stand-in for draws that read no colours.
fn scene_bind<'a>(scene: &'a Batches, fallback: &'a wgpu::BindGroup) -> &'a wgpu::BindGroup {
    scene.palette.as_ref().map_or(fallback, |p| &p.bind)
}

/// Draw each of `edges`' lines from the model block they are in, in the style `style` picks
/// ([`lit_line_style`]): it rides in the first vertex (`vs_line_lit`). A block not on the GPU
/// any more (the model changed since the highlight was built) draws nothing.
fn lit_lines(
    pass: &mut wgpu::RenderPass<'static>,
    p: &wgpu::RenderPipeline,
    blocks: &std::collections::HashMap<u64, BlockGpu>,
    edges: &[LitEdges],
    style: fn(&LitEdges) -> Option<u32>,
    tally: &Tally,
) {
    if edges.iter().all(|e| style(e).is_none()) {
        return;
    }
    pass.set_pipeline(p);
    for e in edges {
        let Some(style) = style(e) else { continue };
        let Some(batch) = blocks.get(&e.block).and_then(|b| b.lines.as_ref()) else { continue };
        let first = style.saturating_mul(6);
        // The block's lines may span several buffers: each draws its share of the range.
        let mut at = 0u32;
        for (buffer, count) in &batch.parts {
            let end = at.saturating_add(*count);
            let (from, to) = (e.lines.start.max(at), e.lines.end.min(end));
            if from < to {
                pass.set_vertex_buffer(0, buffer.slice(..));
                pass.draw(first..first + 6, from - at..to - at);
                tally.segments(to - from);
            }
            at = end;
        }
    }
}

/// The blocks' buffers, then the scene's own, as one batch (the blocks' buffers are shared,
/// not copied).
fn joined<'a>(blocks: impl Iterator<Item = &'a Option<Batch>>, own: Option<Batch>) -> Option<Batch> {
    let mut parts: Vec<(wgpu::Buffer, u32)> = blocks.flatten().flat_map(|b| b.parts.iter().cloned()).collect();
    let chunk = own.as_ref().map(|b| b.chunk).unwrap_or(0);
    parts.extend(own.into_iter().flat_map(|b| b.parts));
    (!parts.is_empty()).then_some(Batch { parts, chunk })
}

/// A scene's palette on the GPU: an `Rgba32Uint` texture (colour, hatch, cut colour),
/// [`PALETTE_WIDTH`] entries to a row.
#[derive(Clone)]
struct PaletteGpu {
    palette: Arc<Palette>,
    /// Viewed by the bind group, and bound by the GPU cull, which reads the entries' motion slots.
    texture: wgpu::Texture,
    /// The PBR materials ([`Material`]): `MATERIAL_TEXEL_ROWS` texel rows for each palette row that has any.
    materials: wgpu::Texture,
    material_rows: u32,
    bind: wgpu::BindGroup,
    rows: u32,
}

/// Bytes of one palette texel.
const PALETTE_TEXEL: u32 = 16;

/// The material texture for `rows` palette rows of materials (`MATERIAL_TEXEL_ROWS` texel rows each).
fn material_texture(device: &wgpu::Device, rows: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("sc_materials"),
        size: wgpu::Extent3d { width: PALETTE_WIDTH, height: MATERIAL_TEXEL_ROWS * rows.max(1), depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba32Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

/// Palette rows `first..last` of `materials` as the material texture's texels: for each palette
/// row, one texel row per entry of [`Material::texels`].
fn material_bytes(materials: &[Material], first: u32, last: u32) -> Vec<u8> {
    let width = PALETTE_WIDTH as usize;
    let mut out = Vec::with_capacity((last - first) as usize * MATERIAL_TEXEL_ROWS as usize * width * 16);
    for row in first..last {
        for half in 0..MATERIAL_TEXEL_ROWS as usize {
            for col in 0..width {
                let texels = materials.get(row as usize * width + col).map_or(Default::default(), Material::texels);
                for v in texels[half] {
                    out.extend_from_slice(&v.to_le_bytes());
                }
            }
        }
    }
    out
}

/// Palette rows that hold materials (at least one, for the texture's sake).
fn material_rows(materials: &[Material]) -> u32 {
    u32::try_from(materials.len().div_ceil(PALETTE_WIDTH as usize)).unwrap_or(1).max(1)
}

/// Write palette rows `first..last` of `materials` into `texture`.
fn write_materials(queue: &wgpu::Queue, texture: &wgpu::Texture, materials: &[Material], first: u32, last: u32, written: &mut u64) {
    let bytes = material_bytes(materials, first, last);
    *written += bytes.len() as u64;
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d { x: 0, y: MATERIAL_TEXEL_ROWS * first, z: 0 },
            aspect: wgpu::TextureAspect::All,
        },
        &bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(PALETTE_WIDTH * 16),
            rows_per_image: Some(MATERIAL_TEXEL_ROWS * (last - first)),
        },
        wgpu::Extent3d { width: PALETTE_WIDTH, height: MATERIAL_TEXEL_ROWS * (last - first), depth_or_array_layers: 1 },
    );
}

fn palette_texture(device: &wgpu::Device, rows: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("sc_palette"),
        size: wgpu::Extent3d { width: PALETTE_WIDTH, height: rows.max(1), depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba32Uint,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

/// Rows `first..last` of `palette` as the texture's texels (zero past the end).
fn palette_bytes(palette: &Palette, first: u32, last: u32) -> Vec<u8> {
    let width = PALETTE_WIDTH as usize;
    let mut out = Vec::with_capacity((last - first) as usize * width * PALETTE_TEXEL as usize);
    for row in first..last {
        for col in 0..PALETTE_WIDTH {
            for word in palette.texel(row as usize * width + col as usize) {
                out.extend_from_slice(&word.to_le_bytes());
            }
        }
    }
    out
}

fn palette_rows(palette: &Palette) -> u32 {
    u32::try_from(palette.len().div_ceil(PALETTE_WIDTH as usize)).unwrap_or(1).max(1)
}

impl PaletteGpu {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, uniform: &wgpu::Buffer, bgl: &Group0, palette: Arc<Palette>, written: &mut u64) -> PaletteGpu {
        let rows = palette_rows(&palette);
        let texture = palette_texture(device, rows);
        let bytes = palette_bytes(&palette, 0, rows);
        *written += bytes.len() as u64;
        queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            &bytes,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(PALETTE_WIDTH * PALETTE_TEXEL), rows_per_image: Some(rows) },
            wgpu::Extent3d { width: PALETTE_WIDTH, height: rows, depth_or_array_layers: 1 },
        );
        let view = texture.create_view(&Default::default());
        let material_rows = material_rows(palette.materials());
        let materials = material_texture(device, material_rows);
        write_materials(queue, &materials, palette.materials(), 0, material_rows, written);
        let material_view = materials.create_view(&Default::default());
        let [e3, e4, e5, e6] = bgl.environment.entries();
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sc_palette"),
            layout: &bgl.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&material_view) },
                e3,
                e4,
                e5,
                e6,
                bgl.motions_entry(),
            ],
        });
        PaletteGpu { palette, texture, materials, material_rows, bind, rows }
    }

    /// Bring the texture up to `palette`, writing only the rows whose entries changed (or the
    /// whole texture when it must grow). The bind group is rebuilt only then.
    fn update(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, uniform: &wgpu::Buffer, bgl: &Group0, palette: Arc<Palette>, written: &mut u64) {
        if Arc::ptr_eq(&self.palette, &palette) {
            return;
        }
        let rows = palette_rows(&palette);
        if rows != self.rows || material_rows(palette.materials()) != self.material_rows {
            *self = PaletteGpu::new(device, queue, uniform, bgl, palette, written);
            return;
        }
        // The material rows that changed.
        let (old, new) = (self.palette.materials(), palette.materials());
        let width = PALETTE_WIDTH as usize;
        for row in 0..self.material_rows {
            let start = row as usize * width;
            let end = (row as usize + 1) * width;
            let old_row = &old[start.min(old.len())..end.min(old.len())];
            let new_row = &new[start.min(new.len())..end.min(new.len())];
            if old_row != new_row {
                write_materials(queue, &self.materials, new, row, row + 1, written);
            }
        }
        let width = PALETTE_WIDTH as usize;
        let same = |row: u32| {
            let base = row as usize * width;
            (0..width).all(|c| self.palette.texel(base + c) == palette.texel(base + c))
        };
        let mut row = 0u32;
        while row < rows {
            if same(row) {
                row += 1;
                continue;
            }
            let first = row;
            while row < rows && !same(row) {
                row += 1;
            }
            let bytes = palette_bytes(&palette, first, row);
            *written += bytes.len() as u64;
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d { x: 0, y: first, z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                &bytes,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(PALETTE_WIDTH * PALETTE_TEXEL), rows_per_image: Some(row - first) },
                wgpu::Extent3d { width: PALETTE_WIDTH, height: row - first, depth_or_array_layers: 1 },
            );
        }
        self.palette = palette;
    }
}

/// Planned bodies end a GPU chunk one time in this many (by their plan's address), and a chunk
/// holds at most [`MAX_CHUNK_BODIES`]: a scene of a thousand bodies takes a few hundred
/// dispatches once, and a changed body re-evaluates a few bodies, not all of them. (At 32, a
/// refinement that finished while a 194-body assembly was orbited re-evaluated about 10 bodies
/// for each one that changed, 12 ms a chunk.)
const CHUNK_SPLIT: u64 = 4;
const MAX_CHUNK_BODIES: usize = 128;

/// A block's see-through triangles as the global glass stream took them ([`Batches::glass_from`]).
#[derive(Clone)]
struct GlassSource {
    vertices: Arc<Vec<u8>>,
    glass: Arc<Vec<std::ops::Range<u32>>>,
}

#[derive(Default, Clone)]
struct Batches {
    /// The scene's own images ([`GpuScene::images`]).
    images: Vec<SceneImage>,
    projection: Option<Arc<ground_shadow::Projection>>,
    /// The scene key whose last upload was refused by the device, and why: the same key is not
    /// retried on every repaint frame (preventing a tight-loop GPU OOM storm), and a later failure
    /// is not logged again until an upload succeeds.
    failed_upload: Option<(u64, String)>,
    /// What the last scene taken uploaded.
    uploads: UploadStats,
    /// The blocks' see-through triangles the global glass stream was assembled from (block key,
    /// vertices and glass runs, held so their addresses cannot be reused), when it holds nothing
    /// else: an edit that changes neither leaves the sorted stream as it is.
    glass_from: Option<Vec<GlassSource>>,
    /// The scene's palette texture and its group 0 bind (uniform + palette).
    palette: Option<PaletteGpu>,
    /// The scene blocks on the GPU, by key, and their drawing order.
    blocks: std::collections::HashMap<u64, BlockGpu>,
    block_order: Vec<u64>,
    key: Option<u64>,
    tris: Option<Batch>,
    /// [`GpuScene::open_tris`].
    open_tris: Option<Batch>,
    /// [`GpuScene::cut_glass`].
    cut_glass: Option<Batch>,
    /// [`GpuScene::hover_faces`].
    hover_faces: Option<Batch>,
    hover_face_instanced: Vec<InstancedDraw>,
    selected_face_instanced: Vec<InstancedDraw>,
    ground_ao: Option<Batch>,
    ground_input: Option<GroundAo>,
    shadow_fallback: Option<Batch>,
    pbr: Option<Batch>,
    trans: Option<Batch>,
    shadow: Option<Batch>,
    glass: Option<Batch>,
    /// The glass triangles as built, and the view direction they were last sorted for.
    glass_cpu: Vec<u8>,
    glass_sorted_for: Option<[f32; 3]>,
    /// The view the blocks' bodies were last culled for ([`Batches::cull`]).
    blocks_culled_for: Option<([[f32; 4]; 4], u64, Option<[f32; 2]>, Option<cell_occlusion::View>)>,
    /// The scene's own lines, without the shaded blocks' edges, when they can be deferred.
    /// An empty batch means all lines are edges. Shares buffers with `lines`.
    motion_lines: Option<Batch>,
    lines: Option<Batch>,
    hidden: Option<Batch>,
    overlays: Option<Batch>,
    ink: Option<Batch>,
    ghost: Option<Batch>,
    xray: Option<Batch>,
    under: Option<Batch>,
    guide_trans: Option<Batch>,
    guide_lines: Option<Batch>,
    planned: Vec<PlannedDraw>,
    instanced: Vec<InstancedDraw>,
    /// `instanced` drawn by indirect draws, where the device can ([`indirect`]).
    indirect: Option<indirect::Indirect>,
    /// The instanced meshes' triangles in one pair of buffers, where the device draws them
    /// indirectly: each mesh uploaded once, kept from scene to scene ([`indirect::Arena`]).
    arena: Option<Arc<indirect::Arena>>,
    /// `instanced`'s edges, drawn from the parts' shared edges ([`edges`]).
    edges: Option<edges::Edges>,
    /// `instanced` culled on the GPU ([`gpu_cull`]), where the device can: made at the first
    /// cull after the scene changes (`gpu_cull_stale`), from the pipelines kept across scenes.
    gpu_cull: Option<gpu_cull::GpuCull>,
    gpu_cull_stale: bool,
    /// The scene's whole-body placements by body name ([`GpuScene::instance_rows`]).
    instance_rows: Arc<std::collections::HashMap<String, (u32, u32)>>,
    /// The placement (draw, row) whose palette word holds [`HOVER_FLAG`] in `placements`, for a
    /// draw the CPU writes: set for the frame's cull and cleared at the next.
    hover_cpu: Option<(usize, usize)>,
    cull_kernel: Option<Arc<gpu_cull::Kernel>>,
    /// The device cannot build the pipelines: the CPU culls.
    cull_kernel_failed: bool,
    /// [`GpuScene::instanced_hidden_edges`].
    hidden_edges: bool,
    /// [`GpuScene::lit_instanced_edges`] and [`GpuScene::lit_instanced_hidden`].
    lit_shared_edges: Option<edges::Edges>,
    lit_shared_hidden: Option<edges::Edges>,
    /// Whole highlighted bodies redrawn from `planned` (the scene's own plans are not used).
    hover_planned: Vec<Arc<dyn cad_mesh::DisplayPlan>>,
    selected_planned: Vec<Arc<dyn cad_mesh::DisplayPlan>>,
    /// Whole highlighted bodies redrawn from the scene's blocks, by block key and vertex range.
    hover_blocks: Vec<BlockTris>,
    selected_blocks: Vec<BlockTris>,
    /// Whole faded or see-through bodies redrawn from the model's blocks in this scene's palette.
    recoloured: Vec<BlockTris>,
    /// Whole highlighted bodies' edges redrawn from the model's blocks in this scene's palette.
    lit_edges: Vec<LitEdges>,
    /// Whole highlighted bodies drawn as placements of the scene's shared triangles.
    hover_instanced: Vec<InstancedDraw>,
    selected_instanced: Vec<InstancedDraw>,
    /// The instanced meshes' triangles (and their levels) on the GPU, by the address of the
    /// triangles they were uploaded from (held, so it stays theirs).
    instanced_tris: std::collections::HashMap<usize, (Arc<SharedTris>, Arc<SharedGpu>)>,
    /// Evaluated chunks by their plans' addresses, holding the plans so the addresses stay
    /// theirs: a chunk whose plans are unchanged is not evaluated again when the scene is rebuilt.
    resident: std::collections::HashMap<Vec<usize>, (Vec<Arc<dyn cad_mesh::DisplayPlan>>, Arc<crate::GpuMesh>)>,
    /// Each resident chunk's colour buffer by the same key, with what it was built from (the
    /// chunk's mesh and its bodies' face colours): a scene rebuilt for a change that leaves the
    /// colours alone keeps it, instead of filling a colour for every vertex of every chunk again.
    chunk_colors: std::collections::HashMap<Vec<usize>, (u64, wgpu::Buffer)>,
}

impl Batches {
    /// Upload a new scene. Planned bodies not yet on the GPU are evaluated there: their
    /// dispatches go into `encoder`, ahead of this frame's render pass. The new scene is built
    /// into a copy and swapped in only when every buffer uploaded: when the device refuses one
    /// (out of memory), the previous picture stays, the scene is put back (unless a newer one was
    /// published meanwhile), the same failing key is not retried on every repaint frame, the
    /// failure is logged once, and the reason returned.
    fn take(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        uniform: &wgpu::Buffer,
        bgl: &Group0,
        key: u64,
        slot: &SceneSlot,
        tess: Option<(&crate::TessGpu, &mut wgpu::CommandEncoder)>,
        oit_available: bool,
    ) -> Result<(), String> {
        self.take_sharing(device, queue, uniform, bgl, key, slot, tess, oit_available, None, None)
    }

    /// [`Batches::take`], taking over the blocks, evaluated chunks and instanced triangles the
    /// scene shares with `donor` (another scene drawn in the same frame) instead of uploading and
    /// evaluating them again: a dragged component's bodies move between the model scene and the
    /// moving layer. `uniform` is the one the scene's palette is bound with (the layer has its
    /// own). The donor gives them up only when the upload succeeded. Instanced hover faces and
    /// lit edges can also share the model's triangle and segment buffers.
    fn take_sharing(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        uniform: &wgpu::Buffer,
        bgl: &Group0,
        key: u64,
        slot: &SceneSlot,
        tess: Option<(&crate::TessGpu, &mut wgpu::CommandEncoder)>,
        oit_available: bool,
        donor: Option<&mut Batches>,
        model: Option<&Batches>,
    ) -> Result<(), String> {
        if self.key == Some(key) {
            return Ok(());
        }
        if let Some((failed_key, reason)) = &self.failed_upload
            && *failed_key == key
        {
            return Err(reason.clone());
        }
        let Some(sc) = slot.lock().ok().and_then(|mut s| s.take()) else { return Ok(()) };
        let _ = take_upload_failure();
        let mut next = self.clone();
        let mut taken = donor.as_deref().cloned();
        next.upload_scene(device, queue, uniform, bgl, key, &sc, tess, oit_available, taken.as_mut(), model);
        match take_upload_failure() {
            None => {
                next.failed_upload = None;
                *self = next;
                if let (Some(d), Some(t)) = (donor, taken) {
                    *d = t;
                }
                Ok(())
            }
            Some(reason) => {
                if self.failed_upload.is_none() {
                    log::error!("scene upload failed, keeping the previous picture: {reason}");
                }
                self.failed_upload = Some((key, reason.clone()));
                if let Ok(mut pending) = slot.lock()
                    && pending.is_none()
                {
                    *pending = Some(sc);
                }
                Err(reason)
            }
        }
    }

    fn upload_scene(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        uniform: &wgpu::Buffer,
        bgl: &Group0,
        key: u64,
        sc: &GpuScene,
        tess: Option<(&crate::TessGpu, &mut wgpu::CommandEncoder)>,
        oit_available: bool,
        mut donor: Option<&mut Batches>,
        model: Option<&Batches>,
    ) {
        {
            self.uploads = UploadStats::default();
            self.projection = sc.projected_shadow.clone();
            // A picture that comes back with its id and version keeps its texture.
            let before = std::mem::take(&mut self.images);
            for img in &sc.images {
                let kept = before.iter().find(|i| i.id == img.id && i.version == img.version).map(|i| i.bind.clone());
                let Some(bind) = kept.or_else(|| bgl.image.bind(device, queue, img)) else { continue };
                let bytes = image_vertices(img);
                if let Some(quad) = (!bytes.is_empty()).then(|| upload(device, "sc_scene_image", &bytes, IMG_SIZE)).flatten() {
                    self.images.push(SceneImage { id: img.id, version: img.version, bind, quad });
                }
            }
            if upload_refused() {
                return;
            }
            self.shadow_fallback = sc.projected_shadow.as_ref().and_then(|p| upload(device, "sc_shadow_fallback", &p.fallback, TRI_SIZE));
            if upload_refused() {
                return;
            }
            self.planned = match tess {
                Some((tess, encoder)) => self.planned(device, queue, tess, encoder, &sc.planned, donor.as_deref_mut()),
                None => Vec::new(),
            };
            if upload_refused() {
                return;
            }
            // On a device that draws them indirectly, the meshes go into the arena (only those it
            // lacks are uploaded) and are drawn from it, even one at a time: none is uploaded twice.
            self.arena = if indirect::supported(device) {
                let meshes: Vec<Arc<SharedTris>> = sc
                    .instanced
                    .iter()
                    .filter(|m| m.count() > 0)
                    .flat_map(|m| std::iter::once(&m.tris).chain(m.levels.iter().map(|(t, _)| t)))
                    .cloned()
                    .collect();
                indirect::Arena::holding(device, queue, &meshes, self.arena.as_ref()).map(|(arena, uploaded)| {
                    self.uploads.geometry += uploaded;
                    arena
                })
            } else {
                None
            };
            if upload_refused() {
                return;
            }
            let arena = self.arena.clone();
            // Take the previous standalone triangle cache once for all instanced lists in this
            // scene update. Taking it inside `self.instanced` wiped the model's cache whenever
            // `hover_instanced` / `selected_instanced` were empty (or differed), forcing a full
            // re-upload on every streaming tick on adapters without `INDIRECT_FIRST_INSTANCE`.
            let mut prev_instanced_tris = std::mem::take(&mut self.instanced_tris);
            self.instanced = self.instanced(device, &sc.instanced, donor.as_deref(), arena.as_deref(), &mut prev_instanced_tris);
            if upload_refused() {
                return;
            }
            self.instance_rows = sc.instance_rows.clone();
            self.hover_cpu = None;
            self.indirect = arena.clone().and_then(|a| indirect::Indirect::new(device, &self.instanced, a));
            if upload_refused() {
                return;
            }
            // The instanced edges, and the lit ones drawn again over them, from one segment
            // buffer: a lit part's edges are the model's (this scene's, or the model scene's for
            // the highlight), uploaded once.
            let mut uploaded = 0;
            let mut shared_edges = |parts: &[edges::Part<'_>], before: Option<&edges::Edges>| {
                if upload_refused() {
                    return None;
                }
                let (e, up) = edges::Edges::new(device, queue, bgl.edges.as_ref()?, parts, before)?;
                uploaded += up;
                Some(e)
            };
            let parts = edges::Part::of_draws(&self.instanced);
            self.edges = shared_edges(&parts, self.edges.as_ref());
            // The new draws are culled on the GPU from the next cull, by a cull made for them.
            if let Some(g) = self.gpu_cull.take() {
                self.cull_kernel = Some(g.kernel());
            }
            self.gpu_cull_stale = true;
            let lit_from = self.edges.as_ref().or_else(|| model.and_then(|scene| scene.edges.as_ref()));
            let lit_parts = edges::Part::of_meshes(&sc.lit_instanced_edges);
            self.lit_shared_edges = shared_edges(&lit_parts, lit_from);
            let lit_hidden_parts = edges::Part::of_meshes(&sc.lit_instanced_hidden);
            self.lit_shared_hidden = shared_edges(&lit_hidden_parts, lit_from);
            if upload_refused() {
                return;
            }
            let spill = Spill {
                instanced: self.edges.is_none() && !parts.is_empty(),
                lit: self.lit_shared_edges.is_none() && !lit_parts.is_empty(),
                lit_hidden: self.lit_shared_hidden.is_none() && !lit_hidden_parts.is_empty(),
            };
            let spilled = spilled_lines(sc, spill);
            self.uploads.geometry += uploaded;
            self.hidden_edges = sc.instanced_hidden_edges;
            self.hover_planned = sc.hover_planned.clone();
            self.selected_planned = sc.selected_planned.clone();
            self.hover_blocks = sc.hover_blocks.clone();
            self.selected_blocks = sc.selected_blocks.clone();
            self.recoloured = sc.recoloured.clone();
            self.lit_edges = sc.lit_edges.clone();
            self.hover_instanced = self.instanced(device, &sc.hover_instanced, donor.as_deref(), arena.as_deref(), &mut prev_instanced_tris);
            self.selected_instanced = self.instanced(device, &sc.selected_instanced, donor.as_deref(), arena.as_deref(), &mut prev_instanced_tris);
            self.hover_face_instanced = if sc.hover_face_instanced.is_empty() {
                Vec::new()
            } else {
                self.instanced(device, &sc.hover_face_instanced, model, arena.as_deref(), &mut prev_instanced_tris)
            };
            self.selected_face_instanced = if sc.selected_face_instanced.is_empty() {
                Vec::new()
            } else {
                self.instanced(device, &sc.selected_face_instanced, model, arena.as_deref(), &mut prev_instanced_tris)
            };
            drop(prev_instanced_tris);
            if upload_refused() {
                return;
            }
            let mut kept = std::mem::take(&mut self.blocks);
            let mut order = Vec::with_capacity(sc.blocks.len());
            let mut geometry = 0;
            for block in &sc.blocks {
                if upload_refused() {
                    return;
                }
                // A block the other scene drawn in this frame holds with the same bytes (a dragged
                // component's bodies moving between the model scene and the layer) is taken over
                // rather than uploaded again.
                let same = |g: &BlockGpu| Arc::ptr_eq(&g.bytes, &block.bytes);
                let mine = kept.remove(&block.key);
                let old = match mine {
                    Some(g) if same(&g) => Some(g),
                    mine => {
                        let shared = donor.as_deref_mut().and_then(|d| {
                            d.blocks.get(&block.key).filter(|g| same(g))?;
                            d.blocks.remove(&block.key)
                        });
                        shared.or(mine)
                    }
                };
                self.blocks.insert(block.key, BlockGpu::update(device, queue, old, block.bytes.clone(), &mut geometry));
                order.push(block.key);
            }
            if upload_refused() {
                return;
            }
            self.block_order = order;
            let mut own = |label: &str, data: &[u8], stride: usize| {
                if upload_refused() {
                    return None;
                }
                geometry += data.len() as u64;
                upload(device, label, data, stride)
            };
            self.ground_input = sc.ground_ao;
            self.tris = own("sc_tris", &sc.tris, TRI_SIZE);
            self.open_tris = own("sc_open_tris", &sc.open_tris, TRI_SIZE);
            self.cut_glass = own("sc_cut_glass", &sc.cut_glass, TRI_SIZE);
            self.hover_faces = own("sc_hover_faces", &sc.hover_faces, TRI_SIZE);
            self.pbr = own("sc_pbr", &sc.pbr, PBR_SIZE);
            self.trans = own("sc_trans", &sc.trans, TRI_SIZE);
            self.shadow = own("sc_shadow", &sc.shadow, TRI_SIZE);
            let own_lines = own("sc_lines", spilled.as_ref().map_or(&sc.lines, |(l, _)| l), LINE_SIZE);
            let own_hidden = own("sc_hidden", spilled.as_ref().map_or(&sc.hidden, |(_, h)| h), LINE_SIZE);
            self.overlays = own("sc_overlay", &sc.overlay, LINE_SIZE);
            self.ink = own("sc_ink", &sc.ink, LINE_SIZE);
            self.ghost = own("sc_ghost", &sc.ghost, TRI_SIZE);
            self.xray = own("sc_xray", &sc.xray, TRI_SIZE);
            self.under = own("sc_under", &sc.under, LINE_SIZE);
            self.guide_trans = own("sc_guide_trans", &sc.guide_trans, TRI_SIZE);
            self.guide_lines = own("sc_guide_lines", &sc.guide_lines, LINE_SIZE);
            if upload_refused() {
                return;
            }
            let blocks: Vec<&BlockGpu> = self.block_order.iter().filter_map(|k| self.blocks.get(k)).collect();
            self.motion_lines = sc.defer_block_edges.then(|| own_lines.clone().unwrap_or_else(|| Batch { parts: Vec::new(), chunk: 0 }));
            self.lines = joined(blocks.iter().map(|b| &b.lines), own_lines);
            self.hidden = joined(blocks.iter().map(|b| &b.hidden), own_hidden);
            // Without order-independent transparency one global glass stream is sorted per view,
            // so cross-body blend order is kept; the blocks' glass triangles join it here. With
            // OIT the blocks draw their own runs and nothing is sorted. A stream made of the same
            // blocks' glass as before (a colour or opacity edit, a selection) is kept as sorted.
            let from: Vec<GlassSource> = if oit_available {
                Vec::new()
            } else {
                sc.blocks
                    .iter()
                    .filter(|b| !b.bytes.glass.is_empty())
                    .map(|b| GlassSource { vertices: b.bytes.vertices.clone(), glass: b.bytes.glass.clone() })
                    .collect()
            };
            let same_glass = sc.glass.is_empty()
                && self.glass_from.as_ref().is_some_and(|was| {
                    was.len() == from.len()
                        && was.iter().zip(&from).all(|(a, b)| Arc::ptr_eq(&a.vertices, &b.vertices) && Arc::ptr_eq(&a.glass, &b.glass))
                });
            if !same_glass {
                self.glass_cpu.clear();
                self.glass_cpu.extend_from_slice(&sc.glass);
                if !oit_available {
                    for block in &sc.blocks {
                        append_runs(&block.bytes.vertices, &block.bytes.glass, &mut self.glass_cpu);
                    }
                }
                geometry += self.glass_cpu.len() as u64;
                self.glass = upload_with(device, "sc_glass", &self.glass_cpu, TRI_SIZE, wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST);
                self.glass_sorted_for = None;
                self.glass_from = sc.glass.is_empty().then_some(from);
            }
            self.uploads.geometry += geometry;
            self.blocks_culled_for = None;
            // Last: the palette texture is shared with the picture on screen, which a refused
            // upload above must leave as it was.
            if upload_refused() {
                return;
            }
            let mut written = 0;
            match self.palette.take() {
                Some(mut p) => {
                    p.update(device, queue, uniform, bgl, sc.palette.clone(), &mut written);
                    self.palette = Some(p);
                }
                None => self.palette = Some(PaletteGpu::new(device, queue, uniform, bgl, sc.palette.clone(), &mut written)),
            }
            self.uploads.palette = written;
            self.key = Some(key);
        }
    }

    /// The instanced meshes on the GPU: triangles drawn from `arena` where it holds them, else
    /// uploaded once per key (kept while the key comes back with the same bytes); placements
    /// every time.
    fn instanced(
        &mut self,
        device: &wgpu::Device,
        meshes: &[InstancedMesh],
        donor: Option<&Batches>,
        arena: Option<&indirect::Arena>,
        prev: &mut std::collections::HashMap<usize, (Arc<SharedTris>, Arc<SharedGpu>)>,
    ) -> Vec<InstancedDraw> {
        if meshes.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(meshes.len());
        for (mesh, m) in meshes.iter().enumerate() {
            if upload_refused() {
                break;
            }
            let count = u32::try_from(m.count()).unwrap_or(u32::MAX);
            if count == 0 {
                continue;
            }
            let placements = m.instances.get(..count as usize * INSTANCE_SIZE).unwrap_or_default().to_vec();
            let mut levels = Vec::with_capacity(1 + m.levels.len());
            for (i, (tris, error)) in std::iter::once((&m.tris, 0.0f32)).chain(m.levels.iter().map(|(t, e)| (t, *e))).enumerate() {
                if upload_refused() {
                    break;
                }
                let key = Arc::as_ptr(tris) as usize;
                let shared = || {
                    let scene = donor?;
                    scene.instanced_tris.get(&key).filter(|(b, _)| Arc::ptr_eq(b, tris)).cloned().or_else(|| {
                        // An arena draw holds the uploaded mesh in its level, and may have no
                        // entry in the standalone buffer cache.
                        let level = scene.instanced.iter().flat_map(|draw| &draw.levels).find(|level| Arc::ptr_eq(&level.src, tris))?;
                        Some((tris.clone(), level.tris.clone()))
                    })
                };
                let in_arena = arena.and_then(|a| a.place(tris));
                let gpu = match in_arena {
                    Some(g) => (tris.clone(), Arc::new(g)),
                    None => {
                        match self
                            .instanced_tris
                            .get(&key)
                            .filter(|(b, _)| Arc::ptr_eq(b, tris))
                            .cloned()
                            .or_else(|| prev.remove(&key).filter(|(b, _)| Arc::ptr_eq(b, tris)))
                            .or_else(shared)
                        {
                            Some(t) => t,
                            None => match SharedGpu::new(device, tris) {
                                Some(g) => {
                                    self.uploads.geometry += (tris.vertices.len() + tris.indices.len() * 4) as u64;
                                    (tris.clone(), Arc::new(g))
                                }
                                None => continue,
                            },
                        }
                    }
                };
                // Until the first cull, every placement is drawn in full.
                let Some(instances) = buffer_init(device, "sc_instances", &placements, wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST)
                else {
                    continue;
                };
                self.uploads.placements += placements.len() as u64;
                let count = if i == 0 { count } else { 0 };
                levels.push(LevelDraw { tris: gpu.1.clone(), src: tris.clone(), flat: tris.flat, error, instances, count });
                // A mesh in the arena is drawn from there: it keeps no buffers of its own.
                if !matches!(*gpu.1, SharedGpu::InArena { .. }) {
                    self.instanced_tris.insert(key, gpu);
                }
            }
            if !levels.is_empty() {
                out.push(InstancedDraw {
                    mesh: u32::try_from(mesh).unwrap_or(u32::MAX),
                    look: m.look,
                    closed: m.closed,
                    levels,
                    bounds: round_both(m.tris.bounds, m.edges.as_ref().and_then(|e| e.bounds)),
                    placements,
                    shown: None,
                    edges: m.edges.clone(),
                    edges_shown: None,
                });
            }
        }
        out
    }

    /// Leave the blocks' bodies that are out of the view `vp` out of their draws: each class's
    /// runs without those bodies' vertices. Worked out again only when the view changes; a block
    /// with every body in view draws its runs as they are.
    fn cull_blocks(
        &mut self,
        device: &wgpu::Device,
        vp: &[[f32; 4]; 4],
        motions: &Motions,
        coarse_size: Option<[f32; 2]>,
        occlusion: Option<cell_occlusion::View>,
    ) {
        let culled_for = (*vp, motions.key(), coarse_size, occlusion);
        if self.blocks_culled_for == Some(culled_for) {
            return;
        }
        self.blocks_culled_for = Some(culled_for);
        let faces = occlusion.zip(coarse_size).map(|(v, s)| cell_occlusion::faces(self, v, s)).unwrap_or_default();
        for block in self.blocks.values_mut() {
            // Each body where its motion draws it.
            let hidden = if let Some(size) = coarse_size {
                let cells = block.cells.get_or_init(|| spatial_cells(&block.bytes.bodies));
                let mut hidden = Vec::new();
                for cell in cells {
                    let rows = motions.of(cell.motion);
                    let bounds = PlacedBox::new(rows, &cell.bounds, vp);
                    let skip = !bounds.in_view()
                        || bounds.subpixel(size)
                        || occlusion.is_some_and(|v| {
                            !faces.is_empty() && cell_occlusion::hidden(&faces, v, &PlacedBox::new(rows, &cell.bounds, &v.vp), size)
                        });
                    for &index in &cell.members {
                        if let Some(body) = block.bytes.bodies.get(index)
                            && (skip || !placed_box_in_view(&rows, &body.bounds, vp))
                        {
                            hidden.push(body.vertices.clone());
                        }
                    }
                }
                hidden.sort_unstable_by_key(|r| r.start);
                hidden
            } else {
                block.bytes.bodies.iter().filter(|b| !placed_box_in_view(&motions.of(b.motion), &b.bounds, vp)).map(|b| b.vertices.clone()).collect()
            };
            let culled = (!hidden.is_empty()).then(|| {
                [TriClass::Opaque, TriClass::Glass, TriClass::Faded, TriClass::Pbr].map(|class| runs_without(block.bytes.runs(class), &hidden))
            });
            let opaque = culled.as_ref().map(|classes| &classes[TriClass::Opaque as usize]);
            if coarse_size.is_none() || opaque.is_none() {
                block.visible_opaque = None;
            } else if opaque != block.culled.as_ref().map(|classes| &classes[TriClass::Opaque as usize]) || block.visible_opaque.is_none() {
                block.visible_opaque = opaque.and_then(|runs| {
                    let ClassGpu::Runs(original) = block.opaque.as_ref()? else { return None };
                    if runs.len() <= original.len() {
                        return None;
                    }
                    let bytes = visible_indices(runs)?;
                    let count = u32::try_from(bytes.len() / 4).ok()?;
                    let indices = optional_buffer_init(device, "sc_visible_opaque", &bytes, wgpu::BufferUsages::INDEX)?;
                    Some(ClassGpu::Indexed { indices, count })
                });
            }
            block.culled = culled;
        }
    }

    /// Keep only the placements of the instanced meshes that may be seen in the view `vp` (see
    /// [`placed_box_in_view`]): a part placed many times, most of it out of the view, draws
    /// only what is in it. The placements are written again only when that set changes.
    /// Each placement's level of detail is chosen here too: the coarsest whose error stays under
    /// [`LOD_PX`] where it is drawn ([`placement_scale`], [`level_for`]), in a view of `size`
    /// pixels.
    /// Where the device can, the GPU culls instead ([`gpu_cull`]), in `encoder` before the
    /// frame's passes: here only the see-through looks' placements are, to sort them. Each
    /// placement is culled where the frame's motions (`table`, set for this frame) put it, on the
    /// GPU as here. With `hidden` (the last frame's depth pyramid, and whether the depth buffer is
    /// 1 at the near plane), it also leaves out the placements that frame's depth hides, in a
    /// frame that moves nothing: a body moved since that frame may no longer hide what it hid.
    fn cull(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        vp: &[[f32; 4]; 4],
        size: [f32; 2],
        table: &MotionTable,
        edge_px: f32,
        coarse_lod_px: Option<f32>,
        hidden: Option<(&hiz::Hiz, bool)>,
        hover: Option<&str>,
    ) {
        let motions = table.held();
        let hidden = hidden.filter(|_| motions.is_empty());
        // The last frame's hover flag out of the placements first, so a GPU cull made below reads
        // them as the scene has them.
        let flagged = self.hover_cpu.take();
        if let Some((d, row)) = flagged {
            set_hover_flag(&mut self.instanced, d, row, false);
        }
        let lod_px = match coarse_lod_px {
            Some(0.0) if cfg!(target_arch = "wasm32") => 0.0,
            other => other.unwrap_or(LOD_PX).clamp(LOD_PX, 8.0),
        };
        if std::mem::take(&mut self.gpu_cull_stale) {
            self.gpu_cull = None;
            if self.cull_kernel.is_none() && !self.cull_kernel_failed && !self.instanced.is_empty() {
                self.cull_kernel = gpu_cull::Kernel::new(device).map(Arc::new);
                self.cull_kernel_failed = self.cull_kernel.is_none();
            }
            if let (Some(kernel), Some(indirect)) = (self.cull_kernel.clone(), self.indirect.as_mut()) {
                self.gpu_cull = gpu_cull::GpuCull::new(device, kernel, &self.instanced, indirect, self.edges.as_mut());
            }
        }
        // The whole-body hover's placement in this scene: flagged in the GPU cull's output when
        // the GPU culls its draw, else in the placements the CPU writes (a draw whose placements
        // change is written again, as is the one that held the flag before).
        let target = hover.and_then(|name| {
            let at = self.instance_rows.get(name)?;
            hover_row(self.instanced.iter().map(|d| (d.mesh, d.look, d.placements.len() / INSTANCE_SIZE)), *at)
        });
        let gpu_culls = |d: usize| self.gpu_cull.as_ref().is_some_and(|g| self.instanced.get(d).is_some_and(|x| g.culls(x)));
        let (on_gpu, on_cpu) = match target {
            Some((d, _)) if gpu_culls(d) => (target, None),
            _ => (None, target),
        };
        if let Some((d, row)) = on_cpu {
            set_hover_flag(&mut self.instanced, d, row, true);
        }
        if on_cpu != flagged {
            for (d, _) in flagged.into_iter().chain(on_cpu) {
                if let Some(x) = self.instanced.get_mut(d) {
                    x.shown = None;
                }
            }
        }
        self.hover_cpu = on_cpu;
        let (changed, edges_changed) = self.cull_placements(queue, vp, size, motions, edge_px, lod_px);
        // The GPU cull's scene holds every draw's placements in order: the hovered one is the
        // count before its draw plus its row.
        let hover = on_gpu.and_then(|(d, row)| {
            let before: usize = self.instanced.get(..d)?.iter().map(|x| x.placements.len() / INSTANCE_SIZE).sum();
            u32::try_from(before + row).ok()
        });
        if let (Some(g), Some(indirect)) = (self.gpu_cull.as_mut(), self.indirect.as_mut()) {
            let palette = self.palette.as_ref().map(|p| &p.texture);
            g.run(
                device,
                queue,
                encoder,
                vp,
                size,
                hidden,
                changed,
                &self.instanced,
                indirect,
                self.edges.as_mut(),
                hover,
                table,
                palette,
                edge_px,
                lod_px,
            );
            return;
        }
        if let Some(indirect) = self.indirect.as_mut()
            && (changed || indirect.args_missing())
        {
            indirect.write(device, queue, &self.instanced);
        }
        if let Some(edges) = self.edges.as_mut()
            && (edges_changed || edges.args_missing())
        {
            edges.write(device, queue, &edges::Part::of_draws(&self.instanced));
        }
    }

    /// Move the GPU cull's statistics along on a frame that draws no scene ([`Batches::cull`
    /// runs none when the picture is reused): what an earlier frame copied is read, and the last
    /// cull's counts are copied if the readback was busy when it made them, so a still view's
    /// counts are the last cull's rather than an older frame's.
    fn advance_cull_stats(&mut self, encoder: &mut wgpu::CommandEncoder) {
        if let (Some(g), Some(indirect)) = (self.gpu_cull.as_mut(), self.indirect.as_mut()) {
            g.advance_stats(encoder, indirect, self.edges.as_mut());
        }
    }

    /// [`Batches::cull`] on the CPU: the placements of each instanced draw in view, with their
    /// levels (`shown`, `edges_shown`), those not drawn indirectly written to their levels'
    /// buffers. With a GPU cull, only the draws it leaves (see-through), and no edges. Whether
    /// the placements and the edges' placements changed.
    fn cull_placements(
        &mut self,
        queue: &wgpu::Queue,
        vp: &[[f32; 4]; 4],
        size: [f32; 2],
        motions: &Motions,
        edge_px: f32,
        lod_px: f32,
    ) -> (bool, bool) {
        let gpu = self.gpu_cull.as_ref();
        let mut changed = false;
        let f = |b: &[u8], i: usize| b.get(i..i + 4).and_then(|x| x.try_into().ok()).map_or(0.0, f32::from_le_bytes);
        // A placement where its motion draws it: its rows, then the motion its own word names,
        // else the one its palette entry (the word after the rows) names.
        let palette = self.palette.as_ref().map(|p| p.palette.clone());
        let placed = |p: &[u8]| {
            let rows = [0, 1, 2].map(|r| [f(p, 16 * r), f(p, 16 * r + 4), f(p, 16 * r + 8), f(p, 16 * r + 12)]);
            if motions.is_empty() {
                return rows;
            }
            let word = |at: usize| p.get(at..at + 4).and_then(|x| x.try_into().ok()).map_or(0, u32::from_le_bytes);
            let slot = match word(INSTANCE_MOTION_AT) {
                UNMOVED_SLOT => palette.as_ref().map_or(UNMOVED_SLOT, |pal| pal.motion(PaletteIndex(word(48) & !HOVER_FLAG))),
                own => own,
            };
            if slot == UNMOVED_SLOT { rows } else { motions::after(&motions.of(slot), &rows) }
        };
        let mut edges_changed = false;
        for (n, d) in self.instanced.iter_mut().enumerate() {
            if gpu.is_some_and(|g| g.culls(d)) {
                continue;
            }
            let edge_levels = if self.edges.is_some() && gpu.is_none() { d.edges.clone() } else { None };
            let batched = self.indirect.as_ref().is_some_and(|x| x.batches(n));
            let errors: Vec<f32> = d.levels.iter().map(|l| l.error).collect();
            // Each placement's corners go through the view once, for whether it is in view and
            // for both its triangles' and its edges' level.
            let finer = errors.len() > 1 || edge_levels.as_ref().is_some_and(|e| e.levels.len() > 1);
            let mut shown: Vec<(u32, u8)> = Vec::new();
            let mut edges_shown: Option<Vec<(u32, u8)>> = edge_levels.as_ref().map(|_| Vec::new());
            for (i, p) in d.placements.as_chunks::<INSTANCE_SIZE>().0.iter().enumerate() {
                let placed = PlacedBox::new(placed(&p[..]), &d.bounds, vp);
                if !placed.in_view() {
                    continue;
                }
                let axes = if finer { placed.axes(size) } else { None };
                if let (Some(list), Some(e)) = (edges_shown.as_mut(), edge_levels.as_ref()) {
                    list.push((i as u32, edges::level_for(e, PlacedBox::stretch_of(axes), edge_px)));
                }
                let level = if lod_px > 0.0 && errors.len() > 1 { level_for_error(&errors, PlacedBox::scale_of(axes), lod_px) } else { 0 };
                shown.push((i as u32, u8::try_from(level).unwrap_or(0)));
            }
            if let Some(list) = edges_shown
                && d.edges_shown.as_ref() != Some(&list)
            {
                d.edges_shown = Some(list);
                edges_changed = true;
            }
            // See-through placements back to front (by their box's centre), so each blends over
            // what lies behind it.
            if d.look != InstanceLook::Opaque {
                let depth = |i: u32| {
                    let p = d.placements.get(i as usize * INSTANCE_SIZE..(i as usize + 1) * INSTANCE_SIZE).unwrap_or_default();
                    let rows = placed(p);
                    let [lo, hi] = d.bounds;
                    let c = [0, 1, 2].map(|k| (lo[k] + hi[k]) * 0.5);
                    let w = rows.map(|r| r[0] * c[0] + r[1] * c[1] + r[2] * c[2] + r[3]);
                    let clip: [f32; 4] = std::array::from_fn(|k| vp[0][k] * w[0] + vp[1][k] * w[1] + vp[2][k] * w[2] + vp[3][k]);
                    if clip[3].abs() > 1e-12 { clip[2] / clip[3] } else { f32::INFINITY }
                };
                shown.sort_by(|a, b| depth(b.0).total_cmp(&depth(a.0)).then(a.0.cmp(&b.0)));
            }
            if d.shown.as_ref() == Some(&shown) {
                continue;
            }
            changed = true;
            if batched {
                // Its placements go to the indirect draws' one buffer, written below.
                d.shown = Some(shown);
                continue;
            }
            for (k, level) in d.levels.iter_mut().enumerate() {
                let bytes: Vec<u8> = shown
                    .iter()
                    .filter(|(_, l)| usize::from(*l) == k)
                    .filter_map(|(i, _)| d.placements.get(*i as usize * INSTANCE_SIZE..(*i as usize + 1) * INSTANCE_SIZE))
                    .flatten()
                    .copied()
                    .collect();
                if !bytes.is_empty() {
                    queue.write_buffer(&level.instances, 0, &bytes);
                }
                level.count = u32::try_from(bytes.len() / INSTANCE_SIZE).unwrap_or(u32::MAX);
            }
            d.shown = Some(shown);
        }
        (changed, edges_changed)
    }

    /// Draw the instanced placements of look `look` (only closed bodies' when `closed_only`):
    /// indirectly, a call per pipeline, where the device can; the rest one mesh and level at a
    /// time.
    fn draw_instanced(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        look: InstanceLook,
        closed_only: bool,
        smooth: &wgpu::RenderPipeline,
        flat: &wgpu::RenderPipeline,
        tally: &Tally,
    ) {
        if let Some(indirect) = &self.indirect {
            indirect.draw(pass, look, closed_only, smooth, flat, tally);
        }
        for (n, d) in self.instanced.iter().enumerate() {
            if d.look == look && (d.closed || !closed_only) && !self.indirect.as_ref().is_some_and(|x| x.batches(n)) {
                d.draw(pass, smooth, flat, tally);
            }
        }
    }

    /// The planned bodies on the GPU: in chunks of at most `MAX_BATCH` vertices (one for any
    /// ordinary scene), each uploaded and evaluated in one dispatch and drawn in one call. A
    /// chunk whose plans are unchanged is not evaluated again; colours are rebuilt each time.
    fn planned(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        tess: &crate::TessGpu,
        encoder: &mut wgpu::CommandEncoder,
        bodies: &[PlannedBody],
        mut donor: Option<&mut Batches>,
    ) -> Vec<PlannedDraw> {
        // Chunks end where a body's own plan says (or when full), so a body whose plan changes
        // (an edit, or a refinement as the view zooms in, #1320) re-evaluates only its own
        // chunk, not the whole scene.
        let mut chunks: Vec<Vec<&PlannedBody>> = Vec::new();
        let mut filled = 0usize;
        let mut open = false;
        for b in bodies {
            let n = b.plan.vertex_count();
            match chunks.last_mut() {
                Some(c) if open && filled + n <= crate::MAX_BATCH && c.first().is_some_and(|f| (f.class, f.closed) == (b.class, b.closed)) => {
                    c.push(b)
                }
                _ => {
                    chunks.push(vec![b]);
                    filled = 0;
                }
            }
            filled += n;
            let mut h = std::collections::hash_map::DefaultHasher::new();
            std::hash::Hash::hash(&(Arc::as_ptr(&b.plan).cast::<()>() as usize), &mut h);
            open = !std::hash::Hasher::finish(&h).is_multiple_of(CHUNK_SPLIT) && chunks.last().is_some_and(|c| c.len() < MAX_CHUNK_BODIES);
        }
        // Looked up, not searched for: a large model has thousands of chunks.
        let chunk_keys: Vec<Vec<usize>> = chunks.iter().map(|c| c.iter().map(|b| Arc::as_ptr(&b.plan).cast::<()>() as usize).collect()).collect();
        let live: std::collections::HashSet<&[usize]> = chunk_keys.iter().map(Vec::as_slice).collect();
        self.resident.retain(|k, _| live.contains(k.as_slice()));
        self.chunk_colors.retain(|k, _| live.contains(k.as_slice()));
        let mut out = Vec::with_capacity(chunks.len());
        for (chunk, k) in chunks.iter().zip(chunk_keys) {
            if upload_refused() {
                break;
            }
            if !self.resident.contains_key(&k)
                && let Some(shared) = donor.as_deref_mut().and_then(|d| d.resident.remove(&k))
            {
                self.resident.insert(k.clone(), shared);
            }
            let mesh = match self.resident.get(&k) {
                Some((_, m)) => m.clone(),
                None => {
                    let plans: Vec<&dyn cad_mesh::DisplayPlan> = chunk.iter().map(|b| &*b.plan).collect();
                    match tess.prepare_many(&plans) {
                        Ok(m) => {
                            self.uploads.evaluated += plans.iter().map(|p| p.vertex_count() as u64).sum::<u64>();
                            tess.record(encoder, &m);
                            let m = Arc::new(m);
                            self.resident.insert(k.clone(), (chunk.iter().map(|b| b.plan.clone()).collect(), m.clone()));
                            m
                        }
                        Err(e) => {
                            log::warn!("bodies are not drawn on the GPU: {e}");
                            continue;
                        }
                    }
                }
            };
            let looks = {
                let mut h = std::collections::hash_map::DefaultHasher::new();
                std::hash::Hash::hash(&(Arc::as_ptr(&mesh) as usize), &mut h);
                for b in chunk {
                    std::hash::Hash::hash(&b.face_colors, &mut h);
                }
                std::hash::Hasher::finish(&h)
            };
            if let Some((_, colors)) = self.chunk_colors.get(&k).filter(|(l, _)| *l == looks) {
                let (class, closed) = chunk.first().map_or((TriClass::Opaque, true), |b| (b.class, b.closed));
                out.push(PlannedDraw { mesh, colors: colors.clone(), class, closed, plans: k });
                continue;
            }
            let mut bytes = Vec::with_capacity(mesh.vertex_face.len() * 4);
            for (part, b) in mesh.parts.iter().zip(chunk) {
                let last = b.face_colors.last().copied().unwrap_or(PaletteIndex(0));
                let faces = mesh.vertex_face.get(part.vertices.start as usize..part.vertices.end as usize).unwrap_or_default();
                for f in faces {
                    bytes.extend_from_slice(&b.face_colors.get(*f as usize).copied().unwrap_or(last).0.to_le_bytes());
                }
            }
            self.uploads.planned += bytes.len() as u64;
            if let Some((colors, _)) = upload_write(device, queue, "sc_planned_colors", &bytes, 4).and_then(|c| c.parts.into_iter().next()) {
                let (class, closed) = chunk.first().map_or((TriClass::Opaque, true), |b| (b.class, b.closed));
                self.chunk_colors.insert(k.clone(), (looks, colors.clone()));
                out.push(PlannedDraw { mesh, colors, class, closed, plans: k });
            }
        }
        out
    }
}

/// Where a section's crossing count starts (`Cut::count`): half the stencil's range, so a count
/// that goes below it (more faces entered than left: an open sheet's front) stays apart from one
/// above it.
const STENCIL_BASE: u32 = 128;

/// The section's pipelines (see `Renderer::tri_cut`), drawn in this order. The cap shows where
/// the view ray comes into what the section keeps (inside every plane) inside a body: where the
/// faces past that point, on the view ray through the pixel, are left by the ray more often than
/// entered. The stencil counts them, so
/// no depth is compared where bodies touch: a cut body's far wall and the face of the body it
/// rests on lie at one depth, and settling that by depth let the other body show through the
/// cap in specks, stripes and triangles. The display meshes are watertight, so the count is
/// exact for closed bodies; an open one (a surface body, a solid with faces left out) gets no
/// cap.
struct Cut {
    /// Counts the crossings in the stencil from [`STENCIL_BASE`]: a back face past where the view
    /// ray comes into what the section keeps adds one, a front face takes one away. No colour, no depth. Above the base, the plane is
    /// inside a body; at or below it, outside (an open sheet seen from its front counts below).
    count: wgpu::RenderPipeline,
    /// Where the count is above the base, the nearest closed body's back face past that point,
    /// by its true depth, in its body's cut colour (the body the cut lies inside: the ray leaves
    /// it there), hidden itself where the body reaches past another plane first. An open body
    /// is left out: its back face is no cut face, and a sheet inside a cut solid painted the
    /// cap in its colour from one side only (#4258); `rest` leaves it out there too.
    fill: wgpu::RenderPipeline,
    /// The cap again, only there, at the section plane's depth (pushed as faces are), so what
    /// lies on the cut face draws over it: depth only, as `fill` drew its colour (#6728), from
    /// the same closed bodies.
    cap: wgpu::RenderPipeline,
    /// Elsewhere, the faces as they are drawn without a section, pushed back by
    /// `FACE_BIAS` so their edges draw over them (#1434); a back face there is an open body's
    /// inside, lit, not hatched.
    rest: wgpu::RenderPipeline,
    /// `rest` with the Thickness code, for Thickness Analysis, where the section trial
    /// ([`section_trial`]) leaves it out of `rest` and the bodies can carry thickness values.
    rest_measured: Option<wgpu::RenderPipeline>,
}

/// The viewport's pipelines and the scenes uploaded to one device, for one kind of target.
pub struct Renderer {
    slope_bias: slope_bias::Pipelines,
    /// Lazily created depth-only pipelines for feedback over a live product image.
    product_depth: Option<product_highlights::DepthPipelines>,
    /// Why the last `prepare` could not upload a scene (the device refused a buffer), if so.
    refused_upload: Option<String>,
    /// What the last frame drew ([`Renderer::stats`]).
    stats: DrawStatsHandle,
    /// The picture of the view being drawn ([`Picture`]); [`Renderer::activate`] swaps in
    /// another view's, which waits in `parked` meanwhile.
    pic: Picture,
    /// The view `pic` belongs to (0 for the one viewport an app without tiles has).
    pic_slot: u64,
    /// The other views' pictures, by view slot.
    parked: std::collections::HashMap<u64, Picture>,
    /// The AO depth prepass resources (a 1 × 1 stand-in while ambient occlusion is off).
    ao: ao::Resources,
    ground_ao: wgpu::RenderPipeline,
    tri: wgpu::RenderPipeline,
    /// `tri` and `tri_cut` for planned bodies (positions and normals from the GPU evaluation,
    /// colours per vertex, indexed).
    tri_planned: wgpu::RenderPipeline,
    tri_cut_planned: Option<Cut>,
    /// `tri` and `tri_cut` for instanced meshes (shared triangles, a move and colour per
    /// placement).
    tri_instanced: wgpu::RenderPipeline,
    tri_cut_instanced: Option<Cut>,
    /// `tri_instanced` and `tri_cut_instanced` for flat triangles.
    tri_instanced_flat: wgpu::RenderPipeline,
    /// `tri`, `tri_planned`, `tri_instanced` and `tri_instanced_flat` while no section is shown,
    /// with nothing to cut away (`fs_solid_whole`: no `discard`, so the GPU may skip what nearer
    /// faces hide).
    tri_whole: [wgpu::RenderPipeline; 4],
    /// `glass_far`, `glass_near` and `trans` for instanced meshes, smooth and flat.
    glass_far_instanced: (wgpu::RenderPipeline, wgpu::RenderPipeline),
    glass_near_instanced: (wgpu::RenderPipeline, wgpu::RenderPipeline),
    trans_instanced: (wgpu::RenderPipeline, wgpu::RenderPipeline),
    tri_cut_instanced_flat: Option<Cut>,
    /// The tessellation compute pipeline, where the device runs compute shaders.
    tess: Option<crate::TessGpu>,
    /// The tessellation compute pipeline while it compiles beside the window ([`TessLater`]):
    /// `tess` once it is ready.
    #[cfg(not(target_arch = "wasm32"))]
    tess_later: Option<TessLater>,
    /// While a section is shown (when the depth buffer has a stencil), in place of `tri`: the
    /// faces behind the plane counted where the cap shows, the cap in its colour and at the
    /// section plane's depth, so it hides the inside, then the other faces ([`Cut`]).
    tri_cut: Option<Cut>,
    /// Highlight triangles over the model (depth test ≤, no depth write).
    tri_hl: wgpu::RenderPipeline,
    /// Whole highlighted bodies, redrawn from the model's planned chunks in the hover and the
    /// selection colour (depth test ≤, no depth write).
    tri_hl_hover: wgpu::RenderPipeline,
    tri_hl_selected: wgpu::RenderPipeline,
    /// The same for bodies the model builds on the CPU, from its blocks' triangle buffers.
    tri_hl_hover_built: wgpu::RenderPipeline,
    tri_hl_hover_instanced: wgpu::RenderPipeline,
    tri_hl_hover_instanced_flat: wgpu::RenderPipeline,
    tri_hl_selected_built: wgpu::RenderPipeline,
    /// The same for bodies drawn as placements of shared triangles (the placement's colour is
    /// the highlight's), smooth and flat.
    tri_hl_instanced: wgpu::RenderPipeline,
    tri_hl_instanced_flat: wgpu::RenderPipeline,
    /// The highlight scene's own bodies drawn from their plans ([`GpuScene::planned`] of the
    /// highlight, evaluated on the GPU), in their palette colours, as `tri_hl` draws built ones.
    tri_hl_planned: wgpu::RenderPipeline,
    pbr: wgpu::RenderPipeline,
    /// `pbr` for built triangles whose palette entries name their materials (the product
    /// preview's blocks, [`TriClass::Pbr`]).
    pbr_palette: wgpu::RenderPipeline,
    /// `pbr_palette` for placements of a shared smooth mesh ([`InstanceLook::Pbr`]).
    pbr_instanced: wgpu::RenderPipeline,
    /// Unbiased translucent overlays (sketch fills and highlights) drawn over opaque faces.
    trans: wgpu::RenderPipeline,
    /// Faded model faces (non-OIT fallback), pushed back by [`SEE_THROUGH_BIAS`].
    faded: wgpu::RenderPipeline,
    /// Glass: far sides (front faces culled), then near sides (back faces culled).
    glass_far: wgpu::RenderPipeline,
    glass_near: wgpu::RenderPipeline,
    ghost: wgpu::RenderPipeline,
    xray: wgpu::RenderPipeline,
    /// A preview's opaque faces again, over the x-ray highlights, where they are nearest (depth
    /// test ≤ against their own depth, no depth write).
    preview_over: wgpu::RenderPipeline,
    line: wgpu::RenderPipeline,
    /// Lines behind the model (depth test >).
    line_hidden: wgpu::RenderPipeline,
    /// Instanced edges, where the device draws them ([`edges`]).
    edge_pipes: Option<edges::Pipelines>,
    /// The scene's own lines in another colour and width ([`LitEdges`], `vs_line_lit`), where
    /// they are seen and where the model hides them.
    line_lit: wgpu::RenderPipeline,
    line_lit_hidden: wgpu::RenderPipeline,
    /// The model's edges' depth alone, before its see-through faces: a faded or see-through face
    /// behind an edge then leaves it alone instead of blending over it ([`EDGE_DEPTH_BIAS`]).
    line_depth: wgpu::RenderPipeline,
    overlay: wgpu::RenderPipeline,
    ink: wgpu::RenderPipeline,
    ink_fractional: Option<wgpu::RenderPipeline>,
    /// Reference planes and axes: as `trans` and `line`, but not cut by a section.
    guide_trans: wgpu::RenderPipeline,
    guide_line: wgpu::RenderPipeline,
    /// The ground shadow's ellipse: as `guide_trans`, pushed back by [`GROUND_BIAS`].
    ground_shadow: wgpu::RenderPipeline,
    /// The projected ground shadow: as `image`, pushed back by [`GROUND_BIAS`].
    ground_shadow_image: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    /// The layout of group 0 (the uniform and a palette), for per-scene bind groups.
    uniform_bgl: Group0,
    /// The motions bodies are drawn moved by, on the GPU.
    motions: MotionTable,
    /// Group 0 with a one-entry palette: draws that do not read colours (images, AO, depth).
    bind: wgpu::BindGroup,
    linear_out: bool,
    /// [`slope_gain`] of the device's backend, which the shaders' own slope pushes take as well.
    slope_gain: f32,
    moving_uniform: wgpu::Buffer,
    moving_bind: wgpu::BindGroup,
    product: Batches,
    empty: Batches,
    preview: Batches,
    image: wgpu::RenderPipeline,
    image_bgl: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    /// Textures by image id: (version, bind group).
    textures: std::collections::HashMap<u64, (u64, wgpu::BindGroup)>,
    /// This frame's quads: (image id, vertices).
    quads: Vec<(u64, Batch)>,
    cloud_pipes: clouds::CloudPipes,
    clouds: clouds::CloudDraws,
    access_bgl: wgpu::BindGroupLayout,
    /// The accessibility depth map (a 1 × 1 stand-in when there is none) and its version.
    access_bind: wgpu::BindGroup,
    access_version: u64,
    /// The target the pipelines draw into (format, depth, samples): a supersampled frame is
    /// drawn into textures of the same kind.
    target: GpuTarget,
    /// The pass the picture is shown in (egui's): its samples and depth. Equal to [`Self::target`]
    /// unless the scene is drawn offscreen and blitted ([`Self::window_differs`]).
    window: GpuTarget,
    /// The device's largest 2D texture side (#869).
    max_texture: u32,
    /// Supersampling (#1288): the filter that draws the supersampled frame into the viewport.
    ss_blit: wgpu::RenderPipeline,
    /// The same filter into an offscreen texture of its own (no depth, one sample): the picture
    /// [`Renderer::cached`] keeps for still frames.
    ss_filter: wgpu::RenderPipeline,
    /// The frame drawn offscreen at the viewport's own size (for the see-through surfaces' order-
    /// independent transparency), copied as it is.
    copy_blit: wgpu::RenderPipeline,
    /// Order-independent transparency for the model's see-through surfaces (`None` where the
    /// device cannot blend into float targets: they are sorted instead).
    oit: Option<oit::Pipelines>,
    /// Timestamps of the view's passes ([`DrawStats::time_passes`]), made the first time they are
    /// asked for; `timer_tried` once that was tried (the device may have no timestamp queries).
    timer: Option<pass_times::PassTimer>,
    timer_tried: bool,
    /// The last frame asked for the passes' times ([`DrawStats::time_passes`]).
    timing: bool,
    ss_bgl: wgpu::BindGroupLayout,
    /// The device refused the cached picture's texture: still frames are filtered every time.
    no_cache: bool,
    /// Most memory (bytes) an offscreen frame may take ([`frame_bytes`]): [`SS_BUDGET`], halved
    /// below each frame the device refused (out of video memory, #7296).
    frame_budget: u64,
    /// The depth pyramid's pipelines (made the first time a frame can use them; `None` with
    /// `hiz_failed` where the device cannot build them or refused its memory), the pyramid of the
    /// last frame drawn, how many pyramids have been made, the picture it belongs to, and how
    /// many frames drawn.
    hiz_kernel: Option<hiz::Kernel>,
    hiz_failed: bool,
    hiz: Option<hiz::Hiz>,
    hiz_generation: u64,
    /// The picture slot the pyramid was built for (a pyramid is one picture's depth).
    hiz_slot: u64,
    frames: u64,
    /// The device refused memory for a frame or its see-through targets ([`DrawStats::lowered`]).
    lowered: bool,
    /// Reversed depth drawn into the window's pass: egui clears its depth to 1, which is the near
    /// plane then, so the viewport first sets its rectangle to the far plane (0).
    depth_reset: Option<wgpu::RenderPipeline>,
    /// The scene target's stencil set to [`STENCIL_BASE`] before a section's crossing count
    /// ([`Cut`]); depth and colour untouched.
    section_stencil: Option<wgpu::RenderPipeline>,
    /// The new resolve textures [`clear_resolve_targets`] has cleared (tests count them).
    #[cfg(test)]
    resolve_clears: u32,
}

/// A triangle over the whole viewport at the far plane's depth (`FAR`), writing no colour:
/// [`depth_reset_pipeline`].
const DEPTH_RESET_SHADER: &str = r#"
@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    return vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, FAR, 1.0);
}
@fragment
fn fs() -> @location(0) vec4<f32> {
    return vec4<f32>(0.0);
}
"#;

/// One view's retained scenes and offscreen picture. A redraw can reuse its uploads after
/// another tile has been prepared. Pipelines and uniforms are still shared by the renderer.
#[derive(Default)]
struct Picture {
    /// The cached picture contains only transparent product highlights.
    product_highlights: bool,
    model: Batches,
    /// The dragged bodies use a separate scene so they can share uploads with this view's model.
    moving: Batches,
    moving_on: bool,
    sketch: Batches,
    grid: Batches,
    highlight: Batches,
    ground_ao_key: Option<(u64, u64, bool, u32, bool)>,
    /// The frame's own ground ([`Frame::ground`]) the receiver was last built for.
    ground_ao_for: Option<GroundAo>,
    /// This view's cached projected coverage, independent of its viewing camera.
    shadow: Option<ground_shadow::Resources>,
    shadow_key: Option<u64>,
    /// What the frame `prepare` drew offscreen (supersampled, or for see-through surfaces),
    /// published when `paint` copies it into the view.
    ss_stats: DrawStats,
    /// The offscreen frame is not at the viewport's size: filtered ([`Renderer::ss_blit`]).
    ss_scaled: bool,
    /// The see-through surfaces' order-independent transparency targets.
    oit_targets: Option<oit::Targets>,
    /// The supersampled frame's textures, kept while its size stays.
    ss: Option<Supersampled>,
    /// This frame was drawn supersampled (in `prepare`): `paint` only filters it down.
    ss_ready: bool,
    /// What the picture in `ss` shows ([`frame_key`]): a frame whose key matches is blitted, not
    /// drawn again.
    ss_key: Option<u64>,
    /// The filtered picture at the viewport's own size, made on the first still frame and blitted
    /// as it is until the content changes: a still view does not pay for the filter every frame.
    cached: Option<CachedPicture>,
    /// Drawn for a tile ([`Renderer::prepare_view`]): only ever shown from the offscreen frame.
    isolated: bool,
}

/// A supersampled frame: the scene drawn at a multiple of the viewport's pixels.
struct Supersampled {
    size: [u32; 2],
    /// Drawn into (multisampled with the viewport's MSAA).
    color: wgpu::TextureView,
    /// The resolved colour (when `color` is multisampled).
    resolve: Option<wgpu::TextureView>,
    depth: Option<wgpu::TextureView>,
    /// Its depth aspect, read by the depth pyramid ([`hiz`]).
    depth_read: Option<wgpu::TextureView>,
    /// The single-sampled colour, for the filter.
    bind: wgpu::BindGroup,
}

/// A frame filtered down to the viewport's own pixels, for a still view to blit as it is.
struct CachedPicture {
    /// Kept for the bind group, which samples it.
    _view: wgpu::TextureView,
    bind: wgpu::BindGroup,
}

/// Most memory (bytes) a supersampled frame's colour and depth may take.
const SS_BUDGET: u64 = 384 << 20;

/// The least [`Renderer::frame_budget`] falls to after refused frames: about 256 × 256 pixels at
/// 4× MSAA.
const MIN_FRAME_BUDGET: u64 = 2 << 20;

/// How many smaller frames one frame asks for after the device refuses one.
const FRAME_TRIES: usize = 8;

/// The size (px) to draw a `size` viewport supersampled `factor` times in each direction:
/// within the device's largest texture side (#869) and the memory budget (at `samples` per pixel,
/// four bytes of colour and four of depth each). `None` when that leaves under 1.25×: the frame
/// is drawn as usual. A `factor` under 1 draws it that much smaller, to be filtered up.
pub fn supersampled_size(size: [f32; 2], factor: f32, max_side: u32, samples: u32) -> Option<[u32; 2]> {
    supersampled_within(size, factor, max_side, samples, SS_BUDGET)
}

/// [`supersampled_size`] within `budget` bytes instead of [`SS_BUDGET`].
fn supersampled_within(size: [f32; 2], factor: f32, max_side: u32, samples: u32, budget: u64) -> Option<[u32; 2]> {
    let [w, h] = size;
    if w >= 1.0 && h >= 1.0 && factor > 0.0 && factor < 1.0 {
        let size = [w, h].map(|side| ((side * factor).floor() as u32).clamp(1, max_side.max(1)));
        return Some(fitted_size(size, samples, budget));
    }
    if !(w >= 1.0 && h >= 1.0 && factor.is_finite() && factor > 1.0) {
        return None;
    }
    let side = max_side as f32;
    let bytes_per_px = 8.0 * samples.max(1) as f32;
    let by_memory = (budget as f32 / (w * h * bytes_per_px)).sqrt();
    let f = factor.min(side / w).min(side / h).min(by_memory);
    (f >= 1.25).then(|| [((w * f).floor() as u32).clamp(1, max_side), ((h * f).floor() as u32).clamp(1, max_side)])
}

/// The memory (bytes) a frame of `size` pixels at `samples` per pixel takes by the measure of
/// the budgets: four bytes of colour and four of depth per sample.
fn frame_bytes(size: [u32; 2], samples: u32) -> u64 {
    u64::from(size[0]) * u64::from(size[1]) * 8 * u64::from(samples.max(1))
}

/// `size` made smaller, keeping its shape, until its frame ([`frame_bytes`]) fits `budget`: a
/// device that refused a frame of the viewport's own size draws it smaller, filtered up (#7296).
/// At least 1 × 1.
fn fitted_size(size: [u32; 2], samples: u32, budget: u64) -> [u32; 2] {
    let bytes = frame_bytes(size, samples);
    if bytes <= budget {
        return size;
    }
    let f = (budget as f64 / bytes as f64).sqrt();
    size.map(|side| ((f64::from(side) * f).floor() as u32).max(1))
}

/// `make`'s value, or the error the device raised while it ran. A texture the device has no
/// memory for (#7296) would otherwise reach the uncaptured-error handler (a panic by default)
/// and be drawn into, invalid, every frame. A browser answers later and is not waited for (no
/// error is assumed).
fn allocated<T>(device: &wgpu::Device, make: impl FnOnce() -> T) -> Result<T, wgpu::Error> {
    let scopes = [wgpu::ErrorFilter::OutOfMemory, wgpu::ErrorFilter::Internal, wgpu::ErrorFilter::Validation].map(|f| device.push_error_scope(f));
    let value = make();
    let mut failed = None;
    for scope in scopes.into_iter().rev() {
        if let Some(e) = crate::popped(scope.pop()) {
            failed.get_or_insert(e);
        }
    }
    failed.map_or(Ok(value), Err)
}

/// The filter: each viewport pixel the mean of the supersampled pixels under it (four bilinear
/// taps a quarter of its footprint from its centre: exactly the 2 × 2 box at 2×).
const SS_SHADER: &str = r#"
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var smp: sampler;
struct O { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> };
@vertex
fn vs(@builtin(vertex_index) i: u32) -> O {
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    var o: O;
    o.pos = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    o.uv = vec2<f32>(x, y);
    return o;
}
/// The frame as it is (drawn at the viewport's own size).
@fragment
fn fs_copy(i: O) -> @location(0) vec4<f32> {
    return textureSampleLevel(src, smp, i.uv, 0.0);
}
@fragment
fn fs(i: O) -> @location(0) vec4<f32> {
    let d = vec2<f32>(dpdx(i.uv.x), dpdy(i.uv.y)) * 0.25;
    let a = textureSampleLevel(src, smp, i.uv + vec2<f32>(-d.x, -d.y), 0.0);
    let b = textureSampleLevel(src, smp, i.uv + vec2<f32>(d.x, -d.y), 0.0);
    let c = textureSampleLevel(src, smp, i.uv + vec2<f32>(-d.x, d.y), 0.0);
    let e = textureSampleLevel(src, smp, i.uv + vec2<f32>(d.x, d.y), 0.0);
    return (a + b + c + e) * 0.25;
}
"#;

fn access_texture(device: &wgpu::Device, queue: Option<&wgpu::Queue>, bgl: &wgpu::BindGroupLayout, size: u32, depth: &[f32]) -> wgpu::BindGroup {
    let extent = wgpu::Extent3d { width: size.max(1), height: size.max(1), depth_or_array_layers: 1 };
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("sc_access"),
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R32Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    if let Some(q) = queue
        && depth.len() == (size as usize) * (size as usize)
    {
        let bytes: Vec<u8> = depth.iter().flat_map(|x| x.to_le_bytes()).collect();
        q.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            &bytes,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * size), rows_per_image: Some(size) },
            extent,
        );
    }
    let view = tex.create_view(&Default::default());
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sc_access"),
        layout: bgl,
        entries: &[wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&view) }],
    })
}

pub const SHADER: &str = include_str!("../shaders/viewport.wgsl");

/// The layout of group 0 (the uniform, a palette and its materials, the studio, the motions)
/// with the studio and the motion table every group-0 bind group carries.
pub(crate) struct Group0 {
    pub layout: wgpu::BindGroupLayout,
    pub environment: Environment,
    /// The motion table's view ([`MotionTable`]).
    pub motions: wgpu::TextureView,
    /// Group 3 of the instanced edge pipelines (their segments), where the renderer draws
    /// instanced edges ([`edges`]).
    pub edges: Option<wgpu::BindGroupLayout>,
    /// Group 1 of the image pipeline and its samplers (clamped, repeating along): what a scene's
    /// own images ([`GpuScene::images`]) are bound with.
    pub image: ImageBinding,
}

/// How an image's picture is bound for the image pipeline: its group's layout, the sampler of a
/// reference image (clamped to its edges) and that of a tiled one (repeating along, mip mapped).
#[derive(Clone)]
pub(crate) struct ImageBinding {
    pub layout: wgpu::BindGroupLayout,
    pub clamped: wgpu::Sampler,
    pub tiled: wgpu::Sampler,
}

impl ImageBinding {
    /// `img`'s picture uploaded, bound with its sampler; `None` when the device can't take it.
    /// A tiled picture gets its mip levels ([`bead_texture::mip_levels`]).
    fn bind(&self, device: &wgpu::Device, queue: &wgpu::Queue, img: &GpuImage) -> Option<wgpu::BindGroup> {
        let [w, h] = img.size;
        if !canvas_image_bytes_fit(img.size, img.rgba.len(), device.limits().max_texture_dimension_2d) {
            return None;
        }
        let levels = if img.tiled { bead_texture::mip_levels(img.size, &img.rgba) } else { Vec::new() };
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sc_image"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: u32::try_from(levels.len()).unwrap_or(1).max(1),
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let first = [(img.size, img.rgba.as_slice())];
        let all: Vec<([u32; 2], &[u8])> = if levels.is_empty() { first.to_vec() } else { levels.iter().map(|(s, p)| (*s, p.as_slice())).collect() };
        for (mip, ([lw, lh], pixels)) in all.into_iter().enumerate() {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &tex,
                    mip_level: u32::try_from(mip).unwrap_or(0),
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                pixels,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * lw), rows_per_image: Some(lh) },
                wgpu::Extent3d { width: lw, height: lh, depth_or_array_layers: 1 },
            );
        }
        let view = tex.create_view(&Default::default());
        let sampler = if img.tiled { &self.tiled } else { &self.clamped };
        Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sc_image"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(sampler) },
            ],
        }))
    }
}

/// A scene's own image on the GPU ([`GpuScene::images`]): its picture's bind (kept while its id
/// and version stay) and its triangles.
#[derive(Clone)]
struct SceneImage {
    id: u64,
    version: u64,
    bind: wgpu::BindGroup,
    quad: Batch,
}

impl Group0 {
    /// The motion table's entry in a group-0 bind group.
    fn motions_entry(&self) -> wgpu::BindGroupEntry<'_> {
        wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::TextureView(&self.motions) }
    }
}

fn tri_layout() -> wgpu::VertexBufferLayout<'static> {
    const A: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Uint32, 3 => Uint32];
    wgpu::VertexBufferLayout { array_stride: TRI_SIZE as u64, step_mode: wgpu::VertexStepMode::Vertex, attributes: &A }
}

/// A planned body's vertices as the GPU evaluation writes them: the position, then the normal
/// at [`crate::NORMAL_OFFSET`] (each padded to four floats).
fn pbr_layout() -> wgpu::VertexBufferLayout<'static> {
    const A: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x3, 3 => Float32x3];
    wgpu::VertexBufferLayout { array_stride: PBR_SIZE as u64, step_mode: wgpu::VertexStepMode::Vertex, attributes: &A }
}

fn planned_layout() -> wgpu::VertexBufferLayout<'static> {
    const A: [wgpu::VertexAttribute; 2] = [
        wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x3, offset: 0, shader_location: 0 },
        wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x3, offset: crate::NORMAL_OFFSET, shader_location: 1 },
    ];
    wgpu::VertexBufferLayout { array_stride: crate::VERTEX_STRIDE, step_mode: wgpu::VertexStepMode::Vertex, attributes: &A }
}

/// An instanced mesh's vertices ([`SHARED_SIZE`]).
fn shared_layout() -> wgpu::VertexBufferLayout<'static> {
    const A: [wgpu::VertexAttribute; 2] = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3];
    wgpu::VertexBufferLayout { array_stride: SHARED_SIZE as u64, step_mode: wgpu::VertexStepMode::Vertex, attributes: &A }
}

/// An instanced mesh's placements ([`INSTANCE_SIZE`]), one per instance.
fn instance_layout() -> wgpu::VertexBufferLayout<'static> {
    // The edge indices (52 and 56) are the edge shaders' (`edges::instance_layout`); the motion
    // slot after them, at location 9 there too.
    const A: [wgpu::VertexAttribute; 5] = [
        wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 0, shader_location: 3 },
        wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 16, shader_location: 4 },
        wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 32, shader_location: 5 },
        wgpu::VertexAttribute { format: wgpu::VertexFormat::Uint32, offset: 48, shader_location: 6 },
        wgpu::VertexAttribute { format: wgpu::VertexFormat::Uint32, offset: INSTANCE_MOTION_AT as u64, shader_location: 9 },
    ];
    wgpu::VertexBufferLayout { array_stride: INSTANCE_SIZE as u64, step_mode: wgpu::VertexStepMode::Instance, attributes: &A }
}

/// Where an opaque triangle pipeline reads its vertices from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TriSource {
    /// Built on the CPU ([`tri_layout`]).
    Built,
    /// Evaluated from display plans on the GPU ([`planned_layout`], [`color_layout`]), indexed.
    Planned,
    /// Shared vertices ([`shared_layout`]) drawn at each placement ([`instance_layout`]).
    Instanced,
    /// [`TriSource::Instanced`] for flat triangles: each fragment takes its triangle's normal.
    InstancedFlat,
}

impl TriSource {
    /// The vertex shader entry point.
    fn entry(self) -> &'static str {
        match self {
            TriSource::Instanced => "vs_tri_inst",
            TriSource::InstancedFlat => "vs_tri_inst_flat",
            TriSource::Built => "vs_tri",
            TriSource::Planned => "vs_tri_planned",
        }
    }

    /// The fragment shader entry point standing for `fs` (written for [`TriSource::Built`]).
    fn fragment(self, fs: &str) -> String {
        match self {
            TriSource::InstancedFlat => format!("{fs}_flat"),
            _ => fs.to_string(),
        }
    }

    /// Whether the section trial ([`section_trial`]) draws these bodies with the pass that has no
    /// Thickness code. Planned triangles never carry thickness values; built ones can, and keep
    /// the regular pass for Thickness Analysis ([`Cut::rest_measured`]).
    fn isolates_section(self) -> bool {
        matches!(self, Self::Planned | Self::Built)
    }
}

/// Whether sections are drawn with the trial shaders: on an Intel Mac with an AMD card under
/// Metal, where a section can reset the graphics card (#36939, #33869). The cause is not known.
fn section_trial(adapter: &wgpu::AdapterInfo) -> bool {
    amd_in_intel_mac(cfg!(all(target_os = "macos", target_arch = "x86_64")), adapter.backend, &adapter.name)
}

fn amd_in_intel_mac(intel_mac: bool, backend: wgpu::Backend, name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    intel_mac && backend == wgpu::Backend::Metal && ["amd", "radeon", "firepro"].iter().any(|maker| name.contains(maker))
}

/// The viewport's shaders for `backend`, with the section trial's loops if it is on.
fn viewport_source(backend: wgpu::Backend, trial: bool) -> std::borrow::Cow<'static, str> {
    let viewport = gl_shader::viewport_shader(backend);
    if !trial {
        return viewport;
    }
    section_while_loops(&viewport).map_or(viewport, Into::into)
}

/// `viewport` with the two loops over the section planes (`clipped`, `kept_span`) as `while`
/// loops: older AMD cards in Macs froze on `for` loops in the tessellation shader (#10108).
fn section_while_loops(viewport: &str) -> Option<String> {
    const FOR: &str = "for (var k = 0u; k < 6u; k++) {";
    // Counted up before the body, which can `continue`.
    const WHILE: &str = "var next = 0u; while (next < 6u) { let k = next; next += 1u;";
    if viewport.matches(FOR).count() != 2 {
        log::error!("The section loops in the viewport shader are not the two expected, using them as they are");
        return None;
    }
    Some(viewport.replace(FOR, WHILE))
}

/// `viewport` without the Thickness code: both the test in `solid_shaded` and the colours in
/// `analysis`. The mode 8 branch itself stays, so unmeasured faces still get body shading.
fn without_thickness(viewport: &str) -> Option<String> {
    let mut shader = String::with_capacity(viewport.len() + pbr::SOURCE.len() + 1);
    let mut rest = viewport;
    for _ in 0..2 {
        let Some((before, after)) = rest.split_once("// BEGIN THICKNESS").and_then(|(before, block)| {
            let (_, after) = block.split_once("// END THICKNESS")?;
            Some((before, after))
        }) else {
            log::error!("Missing thickness markers in viewport shader, using the regular section pass");
            return None;
        };
        shader.push_str(before);
        rest = after;
    }
    shader.push_str(rest);
    shader.push('\n');
    shader.push_str(pbr::SOURCE);
    Some(shader)
}

/// A planned body's colours, one per vertex.
fn color_layout() -> wgpu::VertexBufferLayout<'static> {
    const A: [wgpu::VertexAttribute; 1] = wgpu::vertex_attr_array![2 => Uint32];
    wgpu::VertexBufferLayout { array_stride: 4, step_mode: wgpu::VertexStepMode::Vertex, attributes: &A }
}

fn line_layout() -> wgpu::VertexBufferLayout<'static> {
    const A: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Uint32, 3 => Uint32];
    wgpu::VertexBufferLayout { array_stride: LINE_SIZE as u64, step_mode: wgpu::VertexStepMode::Instance, attributes: &A }
}

/// The target configuration: colour format, depth format and MSAA sample count of the app.
#[derive(Clone, Copy, Debug)]
pub struct GpuTarget {
    pub format: wgpu::TextureFormat,
    pub depth: Option<wgpu::TextureFormat>,
    pub samples: u32,
    /// The device evaluates display plans (compute shaders): bodies may be drawn from them.
    pub tess: bool,
    /// The renderer blends see-through surfaces order-independently: faded and see-through
    /// bodies may be drawn from their plans too (they need no sorting on the CPU). Set by the
    /// renderer ([`Renderer::target`]); asking for it does not make it so.
    pub oit: bool,
    /// The renderer draws instanced meshes' edges from each part's shared edges
    /// ([`InstancedMesh::edges`]), at every placement, in one draw: a scene leaves those bodies'
    /// edges out of its blocks. Set by the renderer, as `oit` is.
    pub edges: bool,
}

impl GpuTarget {
    /// Depth runs from 1 at the near plane to 0 at the far one: see [`reversed_depth`].
    pub fn reversed_depth(&self) -> bool {
        reversed_depth(self.depth)
    }
}

/// Is depth reversed (1 at the near plane, 0 at the far one) in a buffer of `format`? It is with a
/// 32-bit float buffer: a float's steps grow with its value, so with depth falling away from the
/// eye they follow the distance, about 2⁻²⁴ of it everywhere, instead of piling up at the near
/// plane (#1434: a face 0.3 mm in front of another speckled at 10 m). Other formats keep 0 near.
pub fn reversed_depth(format: Option<wgpu::TextureFormat>) -> bool {
    matches!(format, Some(wgpu::TextureFormat::Depth32Float | wgpu::TextureFormat::Depth32FloatStencil8))
}

/// The depth test `compare`, written for depth growing away from the eye, for a buffer whose depth
/// may run the other way ([`reversed_depth`]). Every pass drawn with the viewport's depth takes
/// its tests from here, so it agrees with the viewport whichever way depth runs.
pub fn depth_compare(reversed: bool, compare: wgpu::CompareFunction) -> wgpu::CompareFunction {
    use wgpu::CompareFunction::{Greater, GreaterEqual, Less, LessEqual};
    match compare {
        Less if reversed => Greater,
        LessEqual if reversed => GreaterEqual,
        Greater if reversed => Less,
        GreaterEqual if reversed => LessEqual,
        c => c,
    }
}

/// A depth bias written for depth growing away from the eye (negative: toward it), turned round
/// for reversed depth.
pub fn depth_bias(reversed: bool, b: wgpu::DepthBiasState) -> wgpu::DepthBiasState {
    if reversed { wgpu::DepthBiasState { constant: -b.constant, slope_scale: -b.slope_scale, clamp: -b.clamp } } else { b }
}

/// How much more slope a pipeline on `backend` pushes faces back by: the GPU's slope scale and the
/// slope the section cap's shader pushes its own depth by (`pushed` in viewport.wgsl). On an Apple
/// GPU (Metal) the same values pushed less than on D3D12 and Vulkan: an edge lying on a face
/// turned 60° kept 1 pixel row of its 2, the hidden copy of a visible edge showed through the face
/// beside it, and an edge on a section's cut face lost a tenth of its pixels to the cap
/// (`crates/gpu/tests/depth.rs`). Twice the slope draws what the other backends draw, with the
/// washers and edges that lie behind a face still hidden.
pub fn slope_gain(backend: wgpu::Backend) -> f32 {
    if backend == wgpu::Backend::Metal { 2.0 } else { 1.0 }
}

/// `b` with its slope scale multiplied by `gain` ([`slope_gain`]); the constant steps and the clamp
/// stay as they are.
pub fn with_slope_gain(b: wgpu::DepthBiasState, gain: f32) -> wgpu::DepthBiasState {
    wgpu::DepthBiasState { slope_scale: b.slope_scale * gain, ..b }
}

/// `ds` with its constant depth bias taken off for the vertex shader to apply (`FACE_PUSH` in
/// viewport.wgsl), and those steps (positive: away from the eye), where depth is reversed. A
/// float buffer's constant bias counts steps at the triangle's largest depth, so a triangle
/// reaching from near the eye (or cut by the near plane) to far away went back by a share of the
/// depth range where it was near: about half a millimetre 20 mm from the eye, and the face behind
/// it showed through (#21024). The shader takes the steps of each vertex's own depth instead.
/// Other formats count steps evenly and keep the GPU's bias (0 steps).
pub fn split_push(ds: Option<wgpu::DepthStencilState>) -> (Option<wgpu::DepthStencilState>, f64) {
    match ds {
        Some(d) if reversed_depth(Some(d.format)) && d.bias.constant != 0 => {
            let steps = -f64::from(d.bias.constant);
            (Some(wgpu::DepthStencilState { bias: wgpu::DepthBiasState { constant: 0, ..d.bias }, ..d }), steps)
        }
        ds => (ds, 0.0),
    }
}

/// The vertex stage's options for a pipeline pushed `push[0].1` steps ([`split_push`]): the
/// `FACE_PUSH` constant, or none at 0 (so a module without it can take them too).
pub fn push_options<'a>(push: &'a [(&'static str, f64); 1]) -> wgpu::PipelineCompilationOptions<'a> {
    let constants: &[(&str, f64)] = if push[0].1 == 0.0 { &[] } else { push };
    wgpu::PipelineCompilationOptions { constants, ..Default::default() }
}

/// The `FACE_PUSH` constant for [`push_options`].
pub fn face_push(steps: f64) -> [(&'static str, f64); 1] {
    [("FACE_PUSH", steps)]
}

/// The depth of the far plane, which a depth buffer is cleared to.
pub fn far_depth(reversed: bool) -> f32 {
    if reversed { 0.0 } else { 1.0 }
}

/// The view-projection the GPU draws with: `vp` (depth 0 near, 1 far, as the CPU uses it), with
/// depth turned round (z' = w - z) for reversed depth. Columns, as `Mat4::to_f32` gives them.
pub fn gpu_view_proj(vp: [[f32; 4]; 4], reversed: bool) -> [[f32; 4]; 4] {
    gpu_view_proj_turned(vp, None, reversed)
}

/// [`gpu_view_proj`] with the turned depth of each column given where the caller worked it out
/// in f64 ([`Frame::turned_depth`]).
pub fn gpu_view_proj_turned(vp: [[f32; 4]; 4], turned: Option<[f32; 4]>, reversed: bool) -> [[f32; 4]; 4] {
    if !reversed {
        return vp;
    }
    let mut out = vp.map(|c| [c[0], c[1], c[3] - c[2], c[3]]);
    if let Some(t) = turned {
        out.iter_mut().zip(t).for_each(|(c, z)| c[2] = z);
    }
    out
}

impl Renderer {
    /// The pipelines for target `t` on `device`; `tess` evaluates planned bodies on the GPU. The
    /// frame is drawn into `t` and shown in a pass of the same kind (one target).
    pub fn new(device: &wgpu::Device, t: GpuTarget, tess: Option<crate::TessGpu>) -> Self {
        Self::with_window_target(device, t, t, tess)
    }

    /// The pipelines for a frame drawn into `t` (the scene target) and shown in a pass of `window`'s
    /// kind. When the two differ (a 1× window pass with no depth, say, and a multisampled scene
    /// target), the scene is always drawn offscreen and blitted into the window's pass.
    pub fn with_window_target(device: &wgpu::Device, t: GpuTarget, window: GpuTarget, tess: Option<crate::TessGpu>) -> Self {
        Self::build(device, t, window, tess, section_trial(&device.adapter_info()))
    }

    /// [`Renderer::with_window_target`], with the section trial ([`section_trial`]) on or off.
    fn build(device: &wgpu::Device, t: GpuTarget, window: GpuTarget, tess: Option<crate::TessGpu>, trial: bool) -> Self {
        let adapter = device.adapter_info();
        let viewport = viewport_source(adapter.backend, trial);
        let source = format!("{viewport}\n{}", pbr::SOURCE);
        let module =
            device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("sc_viewport"), source: wgpu::ShaderSource::Wgsl(source.into()) });
        let studio_layout = Environment::layout_entries();
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sc_viewport"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
                // The palette: a texture (not a storage buffer), so WebGL2 can draw it.
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Uint,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                // The palette's PBR materials (read with `textureLoad`, never filtered).
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                // The studio finished faces are lit by (`Environment`).
                studio_layout[0],
                studio_layout[1],
                studio_layout[2],
                studio_layout[3],
                // The motions bodies are drawn moved by (`MotionTable`).
                MotionTable::layout_entry(),
            ],
        });
        let motions = MotionTable::new(device);
        let environment = Environment::new(device);
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sc_viewport"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sc_viewport_u"),
            size: UNIFORM_SIZE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let dummy_palette = palette_texture(device, 1);
        let dummy_view = dummy_palette.create_view(&Default::default());
        let dummy_materials = material_texture(device, 1);
        let dummy_material_view = dummy_materials.create_view(&Default::default());
        let [e3, e4, e5, e6] = environment.entries();
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sc_viewport"),
            layout: &bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&dummy_view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&dummy_material_view) },
                e3,
                e4,
                e5,
                e6,
                wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::TextureView(motions.view()) },
            ],
        });
        let moving_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sc_viewport_moving_u"),
            size: UNIFORM_SIZE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // The layer's stand-in for draws that read no colours, like `bind` (a scene with a palette
        // binds its own, with `moving_uniform`).
        let [e3, e4, e5, e6] = environment.entries();
        let moving_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sc_viewport_moving"),
            layout: &bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: moving_uniform.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&dummy_view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&dummy_material_view) },
                e3,
                e4,
                e5,
                e6,
                wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::TextureView(motions.view()) },
            ],
        });
        let slope_bias = slope_bias::Pipelines::default();
        let create_pipeline = |desc: &wgpu::RenderPipelineDescriptor<'_>| slope_bias.create(device, desc);
        let reversed = t.reversed_depth();
        let gain = slope_gain(adapter.backend);
        let depth = |compare: wgpu::CompareFunction, write: bool| -> Option<wgpu::DepthStencilState> {
            t.depth.map(|format| wgpu::DepthStencilState {
                format,
                depth_write_enabled: Some(write),
                depth_compare: Some(depth_compare(reversed, compare)),
                stencil: Default::default(),
                bias: Default::default(),
            })
        };
        // The pass the picture is shown in, which may have no depth and one sample.
        let window_depth = |compare: wgpu::CompareFunction| -> Option<wgpu::DepthStencilState> {
            window.depth.map(|format| wgpu::DepthStencilState {
                format,
                depth_write_enabled: Some(false),
                depth_compare: Some(depth_compare(window.reversed_depth(), compare)),
                stencil: Default::default(),
                bias: Default::default(),
            })
        };
        // Opaque faces pushed back by their own slope (FACE_BIAS); ghosts twice as far.
        let pushed = |compare: wgpu::CompareFunction, write: bool, bias: wgpu::DepthBiasState| -> Option<wgpu::DepthStencilState> {
            depth(compare, write).map(|d| wgpu::DepthStencilState { bias: depth_bias(reversed, with_slope_gain(bias, gain)), ..d })
        };
        let pipeline = |label: &str,
                        vs: &str,
                        fs: &str,
                        buf: wgpu::VertexBufferLayout<'static>,
                        ds: Option<wgpu::DepthStencilState>,
                        blend: Option<wgpu::BlendState>| {
            let (ds, push) = split_push(ds);
            let push = face_push(push);
            create_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState { module: &module, entry_point: Some(vs), buffers: &[Some(buf)], compilation_options: push_options(&push) },
                primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, ..Default::default() },
                depth_stencil: ds,
                multisample: wgpu::MultisampleState { count: t.samples.max(1), mask: !0, alpha_to_coverage_enabled: false },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(fs),
                    targets: &[Some(wgpu::ColorTargetState { format: t.format, blend, write_mask: wgpu::ColorWrites::ALL })],
                    compilation_options: Default::default(),
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let alpha = Some(wgpu::BlendState::ALPHA_BLENDING);
        let see_through_depth = || split_push(pushed(wgpu::CompareFunction::LessEqual, false, SEE_THROUGH_BIAS));
        let glass = |label: &str, cull: wgpu::Face| {
            let (ds, push) = see_through_depth();
            let push = face_push(push);
            create_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_tri"),
                    buffers: &[Some(tri_layout())],
                    compilation_options: push_options(&push),
                },
                primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, cull_mode: Some(cull), ..Default::default() },
                depth_stencil: ds,
                multisample: wgpu::MultisampleState { count: t.samples.max(1), mask: !0, alpha_to_coverage_enabled: false },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs_tri"),
                    targets: &[Some(wgpu::ColorTargetState { format: t.format, blend: alpha, write_mask: wgpu::ColorWrites::ALL })],
                    compilation_options: Default::default(),
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        // See-through instanced meshes: blended, depth tested, not written; `cull` for glass.
        let placed_see_through = [Some(shared_layout()), Some(instance_layout())];
        let see_through = |label: &str, source: TriSource, cull: Option<wgpu::Face>| {
            let (ds, push) = see_through_depth();
            let push = face_push(push);
            create_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(source.entry()),
                    buffers: &placed_see_through,
                    compilation_options: push_options(&push),
                },
                primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, cull_mode: cull, ..Default::default() },
                depth_stencil: ds,
                multisample: wgpu::MultisampleState { count: t.samples.max(1), mask: !0, alpha_to_coverage_enabled: false },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(&source.fragment("fs_tri")),
                    targets: &[Some(wgpu::ColorTargetState { format: t.format, blend: alpha, write_mask: wgpu::ColorWrites::ALL })],
                    compilation_options: Default::default(),
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let image_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sc_image"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let image_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sc_image"),
            bind_group_layouts: &[Some(&bgl), Some(&image_bgl)],
            immediate_size: 0,
        });
        const IA: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Float32, 3 => Uint32];
        let image_pipeline = |label: &str, ds: Option<wgpu::DepthStencilState>| {
            let (ds, push) = split_push(ds);
            let push = face_push(push);
            create_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&image_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_img"),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: IMG_SIZE as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &IA,
                    })],
                    compilation_options: push_options(&push),
                },
                primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, ..Default::default() },
                depth_stencil: ds,
                multisample: wgpu::MultisampleState { count: t.samples.max(1), mask: !0, alpha_to_coverage_enabled: false },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs_img"),
                    targets: &[Some(wgpu::ColorTargetState { format: t.format, blend: alpha, write_mask: wgpu::ColorWrites::ALL })],
                    compilation_options: Default::default(),
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let image = || image_pipeline("sc_image", depth(wgpu::CompareFunction::LessEqual, false));
        let ground_shadow_image = || image_pipeline("sc_ground_shadow_image", pushed(wgpu::CompareFunction::LessEqual, false, GROUND_BIAS));
        let access_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sc_access"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let ao_layout = ao::Resources::layout(device);
        let ao = || ao::Resources::new(device, &ao_layout, &bgl, &module, reversed);
        let solid_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sc_solid"),
            bind_group_layouts: &[Some(&bgl), Some(&access_bgl), Some(&ao_layout)],
            immediate_size: 0,
        });
        let ground_ao = || {
            let (ds, push) = split_push(pushed(wgpu::CompareFunction::LessEqual, false, GROUND_BIAS));
            let push = face_push(push);
            create_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("sc_ground_ao"),
                layout: Some(&solid_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_tri"),
                    buffers: &[Some(tri_layout())],
                    compilation_options: push_options(&push),
                },
                primitive: wgpu::PrimitiveState { cull_mode: Some(wgpu::Face::Back), ..Default::default() },
                depth_stencil: ds,
                multisample: wgpu::MultisampleState { count: t.samples.max(1), ..Default::default() },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs_ground_ao"),
                    targets: &[Some(wgpu::ColorTargetState { format: t.format, blend: alpha, write_mask: wgpu::ColorWrites::ALL })],
                    compilation_options: Default::default(),
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let built = [Some(tri_layout())];
        let evaluated = [Some(planned_layout()), Some(color_layout())];
        let placed = [Some(shared_layout()), Some(instance_layout())];
        // The section trial's fragment shaders, for the passes that leave out the Thickness code.
        let isolated = trial.then(|| without_thickness(&viewport)).flatten().map(|code| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("sc_section_isolated"),
                source: wgpu::ShaderSource::Wgsl(code.into()),
            })
        });
        // `colour`: whether the pipeline writes colour (the cap's depth pass writes none).
        let solid_from = |fragments: &wgpu::ShaderModule,
                          label: &str,
                          fs: &str,
                          cull: Option<wgpu::Face>,
                          ds: Option<wgpu::DepthStencilState>,
                          source: TriSource,
                          colour: bool| {
            let fs = source.fragment(fs);
            let (ds, push) = split_push(ds);
            let push = face_push(push);
            create_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&solid_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(source.entry()),
                    buffers: match source {
                        TriSource::Built => &built[..],
                        TriSource::Planned => &evaluated[..],
                        TriSource::Instanced | TriSource::InstancedFlat => &placed[..],
                    },
                    compilation_options: push_options(&push),
                },
                primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, cull_mode: cull, ..Default::default() },
                depth_stencil: ds,
                multisample: wgpu::MultisampleState { count: t.samples.max(1), mask: !0, alpha_to_coverage_enabled: false },
                fragment: Some(wgpu::FragmentState {
                    module: fragments,
                    entry_point: Some(&fs),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: t.format,
                        blend: None,
                        write_mask: if colour { wgpu::ColorWrites::ALL } else { wgpu::ColorWrites::empty() },
                    })],
                    compilation_options: Default::default(),
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let solid_writes = |label: &str, fs: &str, cull: Option<wgpu::Face>, ds: Option<wgpu::DepthStencilState>, source: TriSource, colour: bool| {
            solid_from(&module, label, fs, cull, ds, source, colour)
        };
        let solid = |label: &str, fs: &str, cull: Option<wgpu::Face>, ds: Option<wgpu::DepthStencilState>, source: TriSource| {
            solid_writes(label, fs, cull, ds, source, true)
        };
        // While a section is shown, the depth states of the crossing count and the cap (see `Cut`,
        // drawn with the stencil reference `STENCIL_BASE`), where the depth buffer has a stencil.
        let cut_states = t.depth.filter(|f| f.has_stencil_aspect()).map(|format| {
            use wgpu::CompareFunction::{Always, GreaterEqual, Less};
            use wgpu::StencilOperation::{DecrementWrap, IncrementWrap, Keep};
            let face = |compare, pass_op| wgpu::StencilFaceState { compare, fail_op: Keep, depth_fail_op: Keep, pass_op };
            let stencil = |front, back, write_mask| wgpu::StencilState { front, back, read_mask: 0xff, write_mask };
            let count = wgpu::DepthStencilState {
                format,
                depth_write_enabled: Some(false),
                depth_compare: Some(Always),
                stencil: stencil(face(Always, DecrementWrap), face(Always, IncrementWrap), 0xff),
                bias: Default::default(),
            };
            // The reference (`STENCIL_BASE`) below the count: the plane is inside a body.
            let inside = stencil(face(Less, Keep), face(Less, Keep), 0);
            let fill = wgpu::DepthStencilState {
                depth_write_enabled: Some(true),
                depth_compare: Some(depth_compare(reversed, wgpu::CompareFunction::Less)),
                stencil: inside.clone(),
                ..count.clone()
            };
            let cap = wgpu::DepthStencilState { depth_write_enabled: Some(true), stencil: inside, ..count.clone() };
            let outside = stencil(face(GreaterEqual, Keep), face(GreaterEqual, Keep), 0);
            let rest = pushed(wgpu::CompareFunction::Less, true, FACE_BIAS).map(|d| wgpu::DepthStencilState { stencil: outside, ..d });
            (count, fill, rest, cap)
        });
        // `Cut::count`, `Cut::fill` and `Cut::rest`; `Cut::cap` has a fragment shader of its own.
        let marks = |source: TriSource| {
            cut_states.as_ref().map(|(count, fill, rest, _)| {
                let isolated = isolated.as_ref().filter(|_| source.isolates_section());
                let regular = |label: &str| solid(label, "fs_solid_open", None, rest.clone(), source);
                (
                    solid_writes("sc_tris_count", "fs_section_count", None, Some(count.clone()), source, false),
                    solid("sc_tris_fill", "fs_section_fill", Some(wgpu::Face::Front), Some(fill.clone()), source),
                    match isolated {
                        Some(fragments) => solid_from(fragments, "sc_tris_rest", "fs_solid_open", None, rest.clone(), source, true),
                        None => regular("sc_tris_rest"),
                    },
                    (isolated.is_some() && source == TriSource::Built).then(|| regular("sc_tris_rest_measured")),
                )
            })
        };
        // Depth only: every back face behind a cap pixel draws here, so writing colour let the last
        // one drawn paint the cut, other bodies behind it included (their colours and outlines
        // showed through it, #6328).
        let cap = |source: TriSource| {
            cut_states
                .as_ref()
                .map(|(_, _, _, cap)| solid_writes("sc_tris_cap", "fs_solid_cut", Some(wgpu::Face::Front), Some(cap.clone()), source, false))
        };
        type Marks = (wgpu::RenderPipeline, wgpu::RenderPipeline, wgpu::RenderPipeline, Option<wgpu::RenderPipeline>);
        let cut = |marks: Option<Marks>, cap: Option<wgpu::RenderPipeline>| {
            marks.zip(cap).map(|((count, fill, rest, rest_measured), cap)| Cut { count, fill, cap, rest, rest_measured })
        };
        let access_bind = access_texture(device, None, &access_bgl, 1, &[]);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("sc_image"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        // A weld bead's picture repeats along the bead and is mip mapped ([`GpuImage::tiled`]).
        let tile_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("sc_image_tiled"),
            address_mode_u: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let ss_module =
            device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("sc_ssaa"), source: wgpu::ShaderSource::Wgsl(SS_SHADER.into()) });
        let ss_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sc_ssaa"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let ss_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sc_ssaa"),
            bind_group_layouts: &[Some(&ss_bgl)],
            immediate_size: 0,
        });
        // The frame is premultiplied (drawn over transparent black), so it goes over the
        // viewport's background premultiplied; the viewport's depth is left as it is.
        let blit = |entry: &str, samples: u32, depth_stencil: Option<wgpu::DepthStencilState>| {
            create_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("sc_ssaa"),
                layout: Some(&ss_layout),
                vertex: wgpu::VertexState { module: &ss_module, entry_point: Some("vs"), buffers: &[], compilation_options: Default::default() },
                primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, ..Default::default() },
                depth_stencil,
                multisample: wgpu::MultisampleState { count: samples, mask: !0, alpha_to_coverage_enabled: false },
                fragment: Some(wgpu::FragmentState {
                    module: &ss_module,
                    entry_point: Some(entry),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: t.format,
                        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let pass_depth = window_depth(wgpu::CompareFunction::Always);
        let blits = || {
            (
                blit("fs", window.samples.max(1), pass_depth.clone()),
                blit("fs_copy", window.samples.max(1), pass_depth.clone()),
                // Into the cached picture's own texture: no depth, one sample.
                blit("fs", 1, None),
            )
        };
        let oit = || oit::Pipelines::new(device, &module, &layout, t.format, t.depth, t.samples, &slope_bias);
        let resets = || (window.reversed_depth().then(|| depth_reset_pipeline(device, window)).flatten(), stencil_set_pipeline(device, t));
        let opaque = || pushed(wgpu::CompareFunction::Less, true, FACE_BIAS);
        // One job per fragment shader, the costly part: wgpu compiles a shader for the first
        // pipeline that uses it and reuses it for the next, so each is still compiled once. A
        // vertex shader two jobs share may be compiled by both; those are small.
        let tris = || {
            (
                solid("sc_tris", "fs_solid", None, opaque(), TriSource::Built),
                marks(TriSource::Built),
                solid("sc_tris_planned", "fs_solid", None, opaque(), TriSource::Planned),
                marks(TriSource::Planned),
                solid("sc_tris_instanced", "fs_solid", None, opaque(), TriSource::Instanced),
                marks(TriSource::Instanced),
                solid("sc_preview_over", "fs_solid", None, pushed(wgpu::CompareFunction::LessEqual, false, FACE_BIAS), TriSource::Built),
            )
        };
        let caps = || (cap(TriSource::Built), cap(TriSource::Planned), cap(TriSource::Instanced));
        let flat = || (solid("sc_tris_instanced_flat", "fs_solid", None, opaque(), TriSource::InstancedFlat), marks(TriSource::InstancedFlat));
        let flat_cap = || cap(TriSource::InstancedFlat);
        let wholes = || {
            [
                solid("sc_tris_whole", "fs_solid_whole", None, opaque(), TriSource::Built),
                solid("sc_tris_planned_whole", "fs_solid_whole", None, opaque(), TriSource::Planned),
                solid("sc_tris_instanced_whole", "fs_solid_whole", None, opaque(), TriSource::Instanced),
                solid("sc_tris_instanced_flat_whole", "fs_solid_whole", None, opaque(), TriSource::InstancedFlat),
            ]
        };
        let hover = || {
            (
                solid("sc_tris_hl_hover", "fs_hl_hover", None, highlight_depth(t.depth), TriSource::Planned),
                solid("sc_tris_hl_hover_built", "fs_hl_hover", None, highlight_depth(t.depth), TriSource::Built),
                solid("sc_tris_hl_hover_instanced", "fs_hl_hover", None, highlight_depth(t.depth), TriSource::Instanced),
                solid("sc_tris_hl_hover_instanced_flat", "fs_hl_hover", None, highlight_depth(t.depth), TriSource::InstancedFlat),
            )
        };
        let selected = || {
            (
                solid("sc_tris_hl_selected", "fs_hl_selected", None, highlight_depth(t.depth), TriSource::Planned),
                solid("sc_tris_hl_selected_built", "fs_hl_selected", None, highlight_depth(t.depth), TriSource::Built),
            )
        };
        // `glass_far_instanced`, `glass_near_instanced` and `trans_instanced`, smooth or flat.
        let see_through_instanced = |source: TriSource, suffix: &str| {
            (
                see_through(&format!("sc_glass_far_instanced{suffix}"), source, Some(wgpu::Face::Front)),
                see_through(&format!("sc_glass_near_instanced{suffix}"), source, Some(wgpu::Face::Back)),
                see_through(&format!("sc_trans_instanced{suffix}"), source, None),
            )
        };
        let see_through_tris = || {
            (
                pipeline("sc_tris_hl", "vs_tri", "fs_tri", tri_layout(), highlight_depth(t.depth), alpha),
                pipeline("sc_trans", "vs_tri", "fs_tri", tri_layout(), depth(wgpu::CompareFunction::LessEqual, false), alpha),
                pipeline("sc_faded", "vs_tri", "fs_tri", tri_layout(), pushed(wgpu::CompareFunction::LessEqual, false, SEE_THROUGH_BIAS), alpha),
                glass("sc_glass_far", wgpu::Face::Front),
                glass("sc_glass_near", wgpu::Face::Back),
                pipeline("sc_ghost", "vs_tri", "fs_tri", tri_layout(), pushed(wgpu::CompareFunction::LessEqual, false, GHOST_BIAS), alpha),
                pipeline("sc_xray", "vs_tri", "fs_tri", tri_layout(), depth(wgpu::CompareFunction::Always, false), alpha),
                see_through_instanced(TriSource::Instanced, ""),
                solid("sc_tris_hl_instanced", "fs_tri", None, highlight_depth(t.depth), TriSource::Instanced),
                solid("sc_tris_hl_planned", "fs_tri", None, highlight_depth(t.depth), TriSource::Planned),
            )
        };
        let see_through_flat = || {
            (
                see_through_instanced(TriSource::InstancedFlat, "_flat"),
                solid("sc_tris_hl_instanced_flat", "fs_tri", None, highlight_depth(t.depth), TriSource::InstancedFlat),
            )
        };
        let pbr = || {
            let (instanced_depth, push) = split_push(opaque());
            let push = face_push(push);
            (
                pipeline("sc_pbr", "vs_pbr", "fs_pbr", pbr_layout(), opaque(), None),
                pipeline("sc_pbr_palette", "vs_pbr_palette", "fs_pbr", tri_layout(), opaque(), None),
                create_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("sc_pbr_instanced"),
                    layout: Some(&layout),
                    vertex: wgpu::VertexState {
                        module: &module,
                        entry_point: Some("vs_pbr_inst"),
                        buffers: &[Some(shared_layout()), Some(instance_layout())],
                        compilation_options: push_options(&push),
                    },
                    primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, ..Default::default() },
                    depth_stencil: instanced_depth,
                    multisample: wgpu::MultisampleState { count: t.samples.max(1), mask: !0, alpha_to_coverage_enabled: false },
                    fragment: Some(wgpu::FragmentState {
                        module: &module,
                        entry_point: Some("fs_pbr"),
                        targets: &[Some(wgpu::ColorTargetState { format: t.format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                        compilation_options: Default::default(),
                    }),
                    multiview_mask: None,
                    cache: None,
                }),
            )
        };
        let lines = || {
            (
                pipeline("sc_lines", "vs_line", "fs_line", line_layout(), depth(wgpu::CompareFunction::LessEqual, false), alpha),
                pipeline("sc_lines_hidden", "vs_line", "fs_line", line_layout(), depth(wgpu::CompareFunction::Greater, false), alpha),
                pipeline("sc_lines_lit", "vs_line_lit", "fs_line", line_layout(), depth(wgpu::CompareFunction::LessEqual, false), alpha),
                pipeline("sc_lines_lit_hidden", "vs_line_lit", "fs_line", line_layout(), depth(wgpu::CompareFunction::Greater, false), alpha),
                // Depth only: the colour stays as it is.
                pipeline(
                    "sc_lines_depth",
                    "vs_line",
                    "fs_line_depth",
                    line_layout(),
                    pushed(wgpu::CompareFunction::LessEqual, true, EDGE_DEPTH_BIAS),
                    Some(wgpu::BlendState { color: KEEP, alpha: KEEP }),
                ),
            )
        };
        let lines_all = || {
            let ink = if t.depth.is_some() { "fs_ink" } else { "fs_ink_no_depth" };
            (
                pipeline("sc_ink", "vs_ink", ink, line_layout(), depth(wgpu::CompareFunction::LessEqual, true), alpha),
                t.depth.map(|_| {
                    pipeline("sc_ink_fractional", "vs_ink", "fs_ink_fractional", line_layout(), depth(wgpu::CompareFunction::LessEqual, false), alpha)
                }),
                pipeline("sc_overlay", "vs_line", "fs_line_all", line_layout(), depth(wgpu::CompareFunction::Always, false), alpha),
                pipeline("sc_guide_lines", "vs_line", "fs_line_all", line_layout(), depth(wgpu::CompareFunction::LessEqual, false), alpha),
            )
        };
        let cloud_pipes = || clouds::CloudPipes::new(device, &module, &bgl, t, depth(wgpu::CompareFunction::Less, true));
        let guide_trans = || pipeline("sc_guide_trans", "vs_tri", "fs_tri_all", tri_layout(), depth(wgpu::CompareFunction::LessEqual, false), alpha);
        let ground_shadow = || {
            let behind = pushed(wgpu::CompareFunction::LessEqual, false, GROUND_BIAS);
            pipeline("sc_ground_shadow", "vs_tri", "fs_tri_all", tri_layout(), behind, alpha)
        };
        // Each job on a thread of its own where the device allows it: D3D12 compiles every shader
        // as its pipeline is made, which took seconds one after another (#4860).
        let mut renderer = crate::concurrent::scope(device, |jobs| {
            let tris = jobs.spawn(tris);
            let caps = jobs.spawn(caps);
            let flat = jobs.spawn(flat);
            let flat_cap = jobs.spawn(flat_cap);
            let wholes = jobs.spawn(wholes);
            let hover = jobs.spawn(hover);
            let selected = jobs.spawn(selected);
            let see_through_tris = jobs.spawn(see_through_tris);
            let see_through_flat = jobs.spawn(see_through_flat);
            let pbr = jobs.spawn(pbr);
            let lines = jobs.spawn(lines);
            let lines_all = jobs.spawn(lines_all);
            let guide_trans = jobs.spawn(guide_trans);
            let ground_shadow = jobs.spawn(ground_shadow);
            let ground_shadow_image = jobs.spawn(ground_shadow_image);
            let cloud_pipes = jobs.spawn(cloud_pipes);
            let image = jobs.spawn(image);
            let ao = jobs.spawn(ao);
            let ground_ao = jobs.spawn(ground_ao);
            let oit = jobs.spawn(oit);
            let blits = jobs.spawn(blits);
            let resets = jobs.spawn(resets);
            let studio = jobs.spawn(crate::environment::tables);
            let (tri, tri_marks, tri_planned, planned_marks, tri_instanced, instanced_marks, preview_over) = tris.join();
            let (tri_cap, planned_cap, instanced_cap) = caps.join();
            let (tri_instanced_flat, flat_marks) = flat.join();
            let (tri_hl_hover, tri_hl_hover_built, tri_hl_hover_instanced, tri_hl_hover_instanced_flat) = hover.join();
            let (tri_hl_selected, tri_hl_selected_built) = selected.join();
            let (
                tri_hl,
                trans,
                faded,
                glass_far,
                glass_near,
                ghost,
                xray,
                (glass_far_smooth, glass_near_smooth, trans_smooth),
                tri_hl_instanced,
                tri_hl_planned,
            ) = see_through_tris.join();
            let ((glass_far_flat, glass_near_flat, trans_flat), tri_hl_instanced_flat) = see_through_flat.join();
            let (line, line_hidden, line_lit, line_lit_hidden, line_depth) = lines.join();
            // Instanced edges: their own module (the viewport's shaders and the edge shaders,
            // which read a storage buffer in the vertex stage), only where the device can.
            let edge_layout = edges::supported(device).then(|| edges::bind_layout(device));
            let edge_pipes = edge_layout.as_ref().map(|edge_bgl| {
                let source = format!("{viewport}\n{}\n{}", pbr::SOURCE, edges::SHADER);
                let module = device
                    .create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("sc_edges"), source: wgpu::ShaderSource::Wgsl(source.into()) });
                let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("sc_edges"),
                    bind_group_layouts: &[Some(&bgl), None, None, Some(edge_bgl)],
                    immediate_size: 0,
                });
                let pipe_with = |label: &str, vs: &str, fs: &str, depth_stencil: Option<wgpu::DepthStencilState>, blend: Option<wgpu::BlendState>| {
                    let (depth_stencil, push) = split_push(depth_stencil);
                    let push = face_push(push);
                    create_pipeline(&wgpu::RenderPipelineDescriptor {
                        label: Some(label),
                        layout: Some(&layout),
                        vertex: wgpu::VertexState {
                            module: &module,
                            entry_point: Some(vs),
                            buffers: &[Some(edges::instance_layout())],
                            compilation_options: push_options(&push),
                        },
                        primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, ..Default::default() },
                        depth_stencil,
                        multisample: wgpu::MultisampleState { count: t.samples.max(1), mask: !0, alpha_to_coverage_enabled: false },
                        fragment: Some(wgpu::FragmentState {
                            module: &module,
                            entry_point: Some(fs),
                            targets: &[Some(wgpu::ColorTargetState { format: t.format, blend, write_mask: wgpu::ColorWrites::ALL })],
                            compilation_options: Default::default(),
                        }),
                        multiview_mask: None,
                        cache: None,
                    })
                };
                let pipe = |label: &str, vs: &str, compare: wgpu::CompareFunction| pipe_with(label, vs, "fs_line", depth(compare, false), alpha);
                edges::Pipelines {
                    depth: pipe_with(
                        "sc_edges_inst_depth",
                        "vs_edge_inst",
                        "fs_line_depth",
                        pushed(wgpu::CompareFunction::LessEqual, true, EDGE_DEPTH_BIAS),
                        Some(wgpu::BlendState { color: KEEP, alpha: KEEP }),
                    ),
                    visible: pipe("sc_edges_inst", "vs_edge_inst", wgpu::CompareFunction::LessEqual),
                    hidden: pipe("sc_edges_inst_hidden", "vs_edge_inst_hidden", wgpu::CompareFunction::Greater),
                    lit_a: pipe("sc_edges_inst_lit_a", "vs_edge_inst_lit_a", wgpu::CompareFunction::LessEqual),
                    lit_b: pipe("sc_edges_inst_lit_b", "vs_edge_inst_lit_b", wgpu::CompareFunction::LessEqual),
                    lit_hidden: pipe("sc_edges_inst_lit_hidden", "vs_edge_inst_lit_a", wgpu::CompareFunction::Greater),
                }
            });
            let (ink, ink_fractional, overlay, guide_line) = lines_all.join();
            let (ss_blit, copy_blit, ss_filter) = blits.join();
            let (depth_reset, section_stencil) = resets.join();
            let (pbr, pbr_palette, pbr_instanced) = pbr.join();
            let oit = oit.join();
            environment.set(studio.join());
            Renderer {
                product_depth: None,
                slope_bias: slope_bias::Pipelines::default(),
                refused_upload: None,
                ao: ao.join(),
                ground_ao: ground_ao.join(),
                depth_reset,
                section_stencil,
                #[cfg(test)]
                resolve_clears: 0,
                target: GpuTarget { oit: oit.is_some(), edges: edge_pipes.is_some(), ..t },
                window,
                max_texture: device.limits().max_texture_dimension_2d,
                ss_blit,
                ss_filter,
                copy_blit,
                oit,
                timer: None,
                timer_tried: false,
                timing: false,
                ss_bgl,
                pic: Picture::default(),
                pic_slot: 0,
                parked: Default::default(),
                stats: DrawStatsHandle::default(),
                no_cache: false,
                frame_budget: SS_BUDGET,
                hiz_kernel: None,
                hiz_failed: false,
                hiz: None,
                hiz_generation: 0,
                hiz_slot: 0,
                frames: 0,
                lowered: false,
                image: image.join(),
                image_bgl: image_bgl.clone(),
                sampler: sampler.clone(),
                textures: Default::default(),
                quads: Vec::new(),
                cloud_pipes: cloud_pipes.join(),
                clouds: Default::default(),
                tri,
                tri_cut: cut(tri_marks, tri_cap),
                tri_planned,
                tri_cut_planned: cut(planned_marks, planned_cap),
                tri_instanced,
                tri_cut_instanced: cut(instanced_marks, instanced_cap),
                tri_instanced_flat,
                tri_cut_instanced_flat: cut(flat_marks, flat_cap.join()),
                tri_whole: wholes.join(),
                glass_far_instanced: (glass_far_smooth, glass_far_flat),
                glass_near_instanced: (glass_near_smooth, glass_near_flat),
                trans_instanced: (trans_smooth, trans_flat),
                tess,
                #[cfg(not(target_arch = "wasm32"))]
                tess_later: None,
                access_bgl,
                access_bind,
                access_version: 0,
                tri_hl,
                tri_hl_hover,
                tri_hl_selected,
                tri_hl_hover_built,
                tri_hl_hover_instanced,
                tri_hl_hover_instanced_flat,
                tri_hl_selected_built,
                tri_hl_instanced,
                tri_hl_instanced_flat,
                tri_hl_planned,
                pbr,
                pbr_palette,
                pbr_instanced,
                trans,
                faded,
                glass_far,
                glass_near,
                ghost,
                xray,
                preview_over,
                line,
                line_hidden,
                edge_pipes,
                line_lit,
                line_lit_hidden,
                line_depth,
                overlay,
                ink,
                ink_fractional,
                guide_trans: guide_trans.join(),
                guide_line,
                ground_shadow: ground_shadow.join(),
                ground_shadow_image: ground_shadow_image.join(),
                uniform,
                uniform_bgl: Group0 {
                    layout: bgl.clone(),
                    environment: environment.clone(),
                    motions: motions.view().clone(),
                    edges: edge_layout.clone(),
                    image: ImageBinding { layout: image_bgl.clone(), clamped: sampler.clone(), tiled: tile_sampler },
                },
                motions,
                bind,
                linear_out: t.format.is_srgb(),
                slope_gain: gain,
                moving_uniform,
                moving_bind,
                product: Batches::default(),
                empty: Batches::default(),
                preview: Batches::default(),
            }
        });
        renderer.slope_bias = slope_bias;
        renderer
    }
}

/// Depth state of faces lit over the model (hover, selection): tested, not written, and pulled a
/// little toward the eye. They lie on the model's own faces, but the GPU evaluates a body's plan
/// in f32 while the highlight's copy of the same triangles is evaluated on the CPU, so the two
/// depths differ by rounding and an unbiased equal test lights the face in speckles and wedges.
/// The bias is a few depth steps plus the face's own slope: far less than any real gap.
fn highlight_depth(format: Option<wgpu::TextureFormat>) -> Option<wgpu::DepthStencilState> {
    let reversed = reversed_depth(format);
    format.map(|format| wgpu::DepthStencilState {
        format,
        depth_write_enabled: Some(false),
        depth_compare: Some(depth_compare(reversed, wgpu::CompareFunction::LessEqual)),
        stencil: Default::default(),
        bias: depth_bias(reversed, HIGHLIGHT_BIAS),
    })
}

/// See [`highlight_depth`]. Negative: toward the eye (depth grows away from it).
const HIGHLIGHT_BIAS: wgpu::DepthBiasState = wgpu::DepthBiasState { constant: -8, slope_scale: -1.0, clamp: 0.0 };

/// Opaque faces are drawn pushed back from the eye by a few depth steps and by their own depth
/// slope over [`FACE_SLOPE`] pixels, so whatever lies on a face (its edges, an origin plane, a
/// sketch, a decal) is drawn over it at any angle, and an edge behind it stays hidden however
/// large the scene (#1434, #1739). The CPU renderer has the same rule (`raster.rs`, #983).
/// Lines used to be pulled toward the eye by a share of the depth range instead, which on a large
/// design reached tens of millimetres. Positive: away from the eye.
pub const FACE_BIAS: wgpu::DepthBiasState = wgpu::DepthBiasState { constant: FACE_STEPS, slope_scale: FACE_SLOPE, clamp: 0.0 };
/// The depth steps of [`FACE_BIAS`]: f32 rounding between a face and what lies on it (the GPU
/// evaluates planned bodies in f32; edges and overlays come from the CPU).
pub const FACE_STEPS: i32 = 8;
/// The logical viewport pixels of [`FACE_BIAS`]: half a 2 px line, so edges (1.2 px) draw whole on a steep face.
/// It is also how far behind a face an edge may show, in that face's own depth per pixel: at 10 m
/// a pixel is about 9 mm, and a face turned 25° gains 4 mm of depth across it, so a larger value
/// let a washer 12 mm behind a plate show through it (#1434). A thicker line (a selected edge,
/// 3.5 px) may lose its outer edge on one side where it lies on a steep face. The section cap,
/// which writes its own depth, adds the same in the shader.
pub const FACE_SLOPE: f32 = 1.0;
/// Offset of U.depth.z, the section cap's slope bias (see `uniform_bytes_placing`).
const DEPTH_SLOPE_OFFSET: u64 = 4 * (98 + 4 * MAX_SECTION_PLANES as u64);
/// The model's edges' depth, written before its see-through faces are drawn (`line_depth`): pushed
/// back as [`FACE_BIAS`] pushes an opaque face, so a see-through face at or behind an edge fails
/// and leaves the edge crisp, while a see-through face in front of an edge still passes and tints
/// it.
const EDGE_DEPTH_BIAS: wgpu::DepthBiasState = FACE_BIAS;
/// See-through model faces (glass and faded bodies): pushed back by the same slope as
/// [`FACE_BIAS`], and one [`FACE_STEPS`] further, so an opaque face lying flush on or coplanar
/// with a see-through face stays in front of it at any viewing angle, while a thin see-through
/// face in front of an opaque one still shows over it (#23422).
pub(super) const SEE_THROUGH_BIAS: wgpu::DepthBiasState = wgpu::DepthBiasState { constant: 2 * FACE_STEPS, slope_scale: FACE_SLOPE, clamp: 0.0 };
/// A blend that leaves the target's colour as it is.
const KEEP: wgpu::BlendComponent =
    wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
/// The removed material of a preview, drawn translucent: behind the faces it shares with the new
/// shape, so twice [`FACE_BIAS`].
const GHOST_BIAS: wgpu::DepthBiasState = wgpu::DepthBiasState { constant: 2 * FACE_STEPS, slope_scale: 2.0 * FACE_SLOPE, clamp: 0.0 };

/// What is drawn on the ground (its shadow and its contact shading): the ground lies just under
/// the lowest body, closer than [`FACE_BIAS`] pushes that body's faces back, so it goes back
/// twice as far. That keeps it behind faces that lie along it, such as a sheet or the bottom of a
/// bowl (#44977). A face much steeper to the view than the ground can still be covered along the
/// edge where the two meet, for about a pixel: the face itself goes back by a pixel of its slope.
const GROUND_BIAS: wgpu::DepthBiasState = wgpu::DepthBiasState { constant: 2 * FACE_STEPS, slope_scale: 2.0 * FACE_SLOPE, clamp: 0.0 };

/// A pipeline that sets the depth of the viewport in a pass of `t`'s kind back to the far plane,
/// leaving colour and stencil as they are. None without a depth buffer.
fn depth_reset_pipeline(device: &wgpu::Device, t: GpuTarget) -> Option<wgpu::RenderPipeline> {
    let format = t.depth?;
    let reset = wgpu::DepthStencilState {
        format,
        depth_write_enabled: Some(true),
        depth_compare: Some(wgpu::CompareFunction::Always),
        stencil: Default::default(),
        bias: Default::default(),
    };
    Some(viewport_pipeline(device, t, "sc_depth_reset", reset))
}

/// A pipeline that sets the stencil of the viewport in a pass of `t`'s kind to the reference,
/// leaving colour and depth as they are: a section's crossing count starts from it ([`Cut`]).
/// None without a stencil.
fn stencil_set_pipeline(device: &wgpu::Device, t: GpuTarget) -> Option<wgpu::RenderPipeline> {
    let format = t.depth.filter(|f| f.has_stencil_aspect())?;
    let replace = wgpu::StencilFaceState {
        compare: wgpu::CompareFunction::Always,
        fail_op: wgpu::StencilOperation::Keep,
        depth_fail_op: wgpu::StencilOperation::Keep,
        pass_op: wgpu::StencilOperation::Replace,
    };
    let set = wgpu::DepthStencilState {
        format,
        depth_write_enabled: Some(false),
        depth_compare: Some(wgpu::CompareFunction::Always),
        stencil: wgpu::StencilState { front: replace, back: replace, read_mask: 0xff, write_mask: 0xff },
        bias: Default::default(),
    };
    Some(viewport_pipeline(device, t, "sc_stencil_set", set))
}

/// A triangle over the whole viewport in a pass of `t`'s kind, writing no colour, with `ds`.
fn viewport_pipeline(device: &wgpu::Device, t: GpuTarget, label: &str, ds: wgpu::DepthStencilState) -> wgpu::RenderPipeline {
    let far = if t.reversed_depth() { "0.0" } else { "1.0" };
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(DEPTH_RESET_SHADER.replace("FAR", far).into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some(label), bind_group_layouts: &[], immediate_size: 0 });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&layout),
        vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), buffers: &[], compilation_options: Default::default() },
        primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, ..Default::default() },
        depth_stencil: Some(ds),
        multisample: wgpu::MultisampleState { count: t.samples.max(1), mask: !0, alpha_to_coverage_enabled: false },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs"),
            targets: &[Some(wgpu::ColorTargetState { format: t.format, blend: None, write_mask: wgpu::ColorWrites::empty() })],
            compilation_options: Default::default(),
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn upload(device: &wgpu::Device, label: &str, bytes: &[u8], stride: usize) -> Option<Batch> {
    upload_with(device, label, bytes, stride, wgpu::BufferUsages::VERTEX)
}

fn upload_with(device: &wgpu::Device, label: &str, bytes: &[u8], stride: usize, usage: wgpu::BufferUsages) -> Option<Batch> {
    batch(device, bytes, stride, |part| buffer_init(device, label, part, usage))
}

/// As [`upload`], written through `queue` ([`buffer_write`]): for what a scene uploads again and
/// again as the view changes.
fn upload_write(device: &wgpu::Device, queue: &wgpu::Queue, label: &str, bytes: &[u8], stride: usize) -> Option<Batch> {
    batch(device, bytes, stride, |part| buffer_write(device, queue, label, part, wgpu::BufferUsages::VERTEX))
}

/// `bytes` of `stride` in as many buffers made by `buffer` as the device's limit takes.
fn batch(device: &wgpu::Device, bytes: &[u8], stride: usize, buffer: impl Fn(&[u8]) -> Option<wgpu::Buffer>) -> Option<Batch> {
    if bytes.len() < stride || stride == 0 || upload_refused() {
        return None;
    }
    let chunk = buffer_chunk(stride, device.limits().max_buffer_size);
    let parts = bytes
        .chunks(chunk)
        .filter(|part| part.len() >= stride)
        .map(|part| Some((buffer(part)?, u32::try_from(part.len() / stride).unwrap_or(0))))
        .collect::<Option<Vec<_>>>()?;
    Some(Batch { parts, chunk })
}

thread_local! {
    /// The first buffer the device refused during the scene upload under way on this thread.
    static UPLOAD_FAILURE: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// The uploads' failure since the last call, if the device refused a buffer.
fn take_upload_failure() -> Option<String> {
    UPLOAD_FAILURE.with(|f| f.borrow_mut().take())
}

/// Whether the device refused a buffer of the scene upload under way: the upload fails and the
/// previous picture stays ([`Batches::take`]).
fn upload_refused() -> bool {
    UPLOAD_FAILURE.with(|f| f.borrow().is_some())
}

/// Which of a scene's instanced edges have no segment buffer to be drawn from: more than the
/// device binds at once, or a device that cannot draw them that way.
#[derive(Clone, Copy, Debug, Default)]
struct Spill {
    /// The model's ([`GpuScene::instanced`]).
    instanced: bool,
    /// The lit ones ([`GpuScene::lit_instanced_edges`]).
    lit: bool,
    /// The lit hidden ones ([`GpuScene::lit_instanced_hidden`]).
    lit_hidden: bool,
}

/// The scene's own lines and hidden lines with `spill`'s edges added, every placement's, as they
/// were drawn before there was a segment buffer: the model's in their edge colours, the lit ones
/// in their styles (all halos, then the lines over them, as the GPU draws them). `None` when
/// nothing spills, or when the device refused a buffer of this upload: the upload fails and keeps
/// the previous picture, so expanding every placement's edges (hundreds of megabytes for a large
/// assembly) would only be thrown away.
fn spilled_lines(sc: &GpuScene, spill: Spill) -> Option<(Vec<u8>, Vec<u8>)> {
    if !(spill.instanced || spill.lit || spill.lit_hidden) || upload_refused() {
        return None;
    }
    let (mut lines, mut hidden) = (sc.lines.clone(), sc.hidden.clone());
    if spill.instanced {
        for m in &sc.instanced {
            m.expand_edges_into(&mut lines, sc.instanced_hidden_edges.then_some(&mut hidden));
        }
    }
    if spill.lit {
        for second in [false, true] {
            for m in &sc.lit_instanced_edges {
                m.expand_lit_edges_into(&mut lines, second);
            }
        }
    }
    if spill.lit_hidden {
        for m in &sc.lit_instanced_hidden {
            m.expand_lit_edges_into(&mut hidden, false);
        }
    }
    Some((lines, hidden))
}

/// [`crate::buffer_init`] for the scene uploads: `None` (as an empty upload) when the device
/// refused the buffer (or already refused an earlier buffer in this upload), with the reason kept
/// for [`take_upload_failure`] so the whole scene's upload can fail and leave the previous picture
/// in place without cascading invalid-buffer errors.
fn buffer_init(device: &wgpu::Device, label: &str, contents: &[u8], usage: wgpu::BufferUsages) -> Option<wgpu::Buffer> {
    if upload_refused() {
        return None;
    }
    match crate::buffer_init(device, label, contents, usage) {
        Ok(buffer) => Some(buffer),
        Err(error) => {
            refused(error.to_string());
            None
        }
    }
}

/// An optional batch can fall back to the original runs. Respect an earlier
/// scene failure, but do not record a new one for a refused optimization.
fn optional_buffer_init(device: &wgpu::Device, label: &str, contents: &[u8], usage: wgpu::BufferUsages) -> Option<wgpu::Buffer> {
    if upload_refused() {
        return None;
    }
    crate::buffer_init(device, label, contents, usage).ok()
}

/// As [`buffer_init`], written through `queue` ([`crate::buffer_write`]).
fn buffer_write(device: &wgpu::Device, queue: &wgpu::Queue, label: &str, contents: &[u8], usage: wgpu::BufferUsages) -> Option<wgpu::Buffer> {
    if upload_refused() {
        return None;
    }
    match crate::buffer_write(device, queue, label, contents, usage) {
        Ok(buffer) => Some(buffer),
        Err(error) => {
            refused(error.to_string());
            None
        }
    }
}

/// Note that the device refused a buffer (or a bind group) of the scene upload under way, for
/// [`take_upload_failure`]: the first reason is kept.
fn refused(reason: String) {
    UPLOAD_FAILURE.with(|f| {
        f.borrow_mut().get_or_insert(reason);
    });
}

/// Bytes per GPU buffer for vertices of `stride` bytes: within the device's limit and a
/// whole number of triangles and line pairs, so no primitive straddles two buffers.
fn buffer_chunk(stride: usize, max_buffer_size: u64) -> usize {
    let unit = stride.max(1) * 6;
    let max = usize::try_from(max_buffer_size).unwrap_or(usize::MAX).min(1 << 30);
    (max / unit).max(1) * unit
}

/// Triangles (3 vertices of `TRI_SIZE` bytes each, position first) ordered far to near along
/// the view direction `back` (toward the eye), so blended glass draws back to front.
pub fn sort_back_to_front(bytes: &[u8], back: [f32; 3]) -> Vec<u8> {
    let tri = TRI_SIZE * 3;
    let depth = |t: &[u8]| -> f32 {
        let f = |o: usize| t.get(o..o + 4).and_then(|b| b.try_into().ok()).map_or(0.0, f32::from_le_bytes);
        (0..3).map(|v| (0..3).map(|k| f(v * TRI_SIZE + k * 4) * back[k]).sum::<f32>()).sum::<f32>()
    };
    let mut tris: Vec<(f32, &[u8])> = bytes.chunks_exact(tri).map(|t| (depth(t), t)).collect();
    tris.sort_by(|a, b| a.0.total_cmp(&b.0));
    tris.into_iter().flat_map(|(_, t)| t.iter().copied()).collect()
}

impl Batches {
    /// Whether it has see-through surfaces (glass or faded, instanced or not).
    fn see_through(&self) -> bool {
        self.glass.is_some()
            || self.trans.is_some()
            || self.planned.iter().any(|d| d.class != TriClass::Opaque)
            || self.instanced.iter().any(|d| d.look != InstanceLook::Opaque)
            || self.block_order.iter().any(|k| self.blocks.get(k).is_some_and(|b| b.glass.is_some() || b.faded.is_some()))
    }

    /// Re-sort the glass for a new view direction (when it turned more than about 2 degrees).
    fn sort_glass(&mut self, queue: &wgpu::Queue, back: [f32; 3]) {
        let (Some(g), false) = (&self.glass, self.glass_cpu.is_empty()) else { return };
        let turned = self.glass_sorted_for.is_none_or(|s| s[0] * back[0] + s[1] * back[1] + s[2] * back[2] < 0.9994);
        if turned {
            let sorted = sort_back_to_front(&self.glass_cpu, back);
            for ((buffer, _), bytes) in g.parts.iter().zip(sorted.chunks(g.chunk.max(1))) {
                queue.write_buffer(buffer, 0, bytes);
            }
            self.glass_sorted_for = Some(back);
        }
    }
}

/// The tessellation pipeline (`shader`: its source), where display plans are evaluated: on a
/// device that runs compute shaders with the storage buffers the evaluation binds (not WebGL2)
/// and builds the pipeline. Elsewhere `None`, and bodies are built on the CPU: a device whose
/// shader compiler rejects the shader (D3D12's FXC once did) only loses GPU evaluation. With
/// `force_cpu` (the host's choice) bodies are built on the CPU on any device.
pub fn tessellation(adapter: &wgpu::Adapter, device: &wgpu::Device, queue: &wgpu::Queue, shader: &str, force_cpu: bool) -> Option<crate::TessGpu> {
    let compute = adapter.get_downlevel_capabilities().flags.contains(wgpu::DownlevelFlags::COMPUTE_SHADERS)
        && device.limits().max_storage_buffers_per_shader_stage >= 4;
    if !compute {
        return None;
    }
    let info = adapter.get_info();
    if hangs_on_gpu_tessellation(info.backend, &info.name) || force_cpu {
        log::warn!("bodies are built on the CPU on {} ({:?})", info.name, info.backend);
        return None;
    }
    match crate::TessGpu::with_shader(info.name.clone(), device.clone(), queue.clone(), shader) {
        Ok(t) => Some(t),
        Err(e) => {
            log::warn!("bodies are built on the CPU on {} ({:?}): {e}", info.name, info.backend);
            None
        }
    }
}

/// The plan evaluation ([`tessellation`]) compiled on a thread of its own, so the window does not
/// wait for it: D3D12 compiles the evaluation shader in seconds, most of the viewport's start
/// (#4860). Bodies are built on the CPU until [`TessLater::ready`] holds it, and stay so where it
/// never does (a device that cannot build it), as they are where [`tessellation`] gives `None`.
#[cfg(not(target_arch = "wasm32"))]
pub struct TessLater {
    ready: Arc<std::sync::OnceLock<crate::TessGpu>>,
    /// Joined when dropped, so the app does not exit in the middle of the driver's compile.
    worker: Option<std::thread::JoinHandle<()>>,
}

#[cfg(not(target_arch = "wasm32"))]
impl TessLater {
    /// Start compiling [`tessellation`]'s pipeline (`shader`, `force_cpu`) for `device`.
    pub fn start(adapter: &wgpu::Adapter, device: &wgpu::Device, queue: &wgpu::Queue, shader: &'static str, force_cpu: bool) -> TessLater {
        let ready = Arc::new(std::sync::OnceLock::new());
        let threaded = crate::concurrent::threads_allowed(device);
        let (adapter, device, queue, slot) = (adapter.clone(), device.clone(), queue.clone(), ready.clone());
        let compile = move || {
            if let Some(tess) = tessellation(&adapter, &device, &queue, shader, force_cpu) {
                let _ = slot.set(tess);
            }
        };
        // Where the device may not make pipelines on two threads at once (DXC, OpenGL), or no
        // thread starts, it compiles now, as before.
        let worker = threaded.then(|| std::thread::Builder::new().name("viewport tessellation".into()).spawn(compile.clone()).ok()).flatten();
        if worker.is_none() {
            compile();
        }
        TessLater { ready, worker }
    }

    /// The evaluation, there once it has compiled.
    pub fn ready(&self) -> Arc<std::sync::OnceLock<crate::TessGpu>> {
        self.ready.clone()
    }

    /// Wait up to `within` for the compile to end; whether it did. One that did not goes on,
    /// with nothing waiting for it any more.
    pub fn finish(mut self, within: std::time::Duration) -> bool {
        let Some(worker) = self.worker.take() else { return true };
        let start = std::time::Instant::now();
        while !worker.is_finished() {
            if start.elapsed() >= within {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        true
    }

    /// Wait for the compile to end.
    #[cfg(test)]
    fn wait(&mut self) {
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for TessLater {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// A device whose driver hangs on the evaluation shader, so bodies are built on the CPU there:
/// the AMD FirePro D300/D500/D700 (Mac Pro 2013, Tahiti) under Metal, where macOS resets the GPU
/// and the whole desktop freezes. [`tessellation`]'s `force_cpu` forces CPU evaluation on any device.
pub fn hangs_on_gpu_tessellation(backend: wgpu::Backend, name: &str) -> bool {
    backend == wgpu::Backend::Metal && name.contains("FirePro")
}

/// Whether [`Renderer::prepare`] may blit the picture it drew last instead of drawing the frame
/// again: the content is the same and that picture is a texture frame (the direct path has none
/// to blit).
fn can_reuse(ss_ready: bool, cached: Option<u64>, key: u64) -> bool {
    ss_ready && cached == Some(key)
}

/// Everything the drawn picture depends on: the scene keys and camera, the viewport's size, the
/// section, images, analysis, accessibility map, ambient occlusion and the theme's hover and
/// selection tints. The same key draws the same picture (pipelines and shaders are fixed for the
/// renderer).
pub fn frame_key(cb: &Frame) -> u64 {
    picture_key(cb, cb.occlusion)
}

// WebGL restores full detail at rest even if the requested budget stays
// fixed. The picture cache and the instance draw must agree on that switch.
fn effective_lod_px(cb: &Frame, browser: bool) -> Option<f32> {
    if browser && (!cb.occlusion || cb.coarse_lod_px.is_none() || cb.product) { Some(0.0) } else { cb.coarse_lod_px }
}

fn picture_key(cb: &Frame, temporal_occlusion: bool) -> u64 {
    use std::hash::Hash as _;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    cb.product.hash(&mut h);
    cb.product_lights.as_ref().map(|lights| lights.iter().take(21).map(|light| light.map(f32::to_bits)).collect::<Vec<_>>()).hash(&mut h);
    cb.key.hash(&mut h);
    cb.sketch_key.hash(&mut h);
    cb.grid_key.hash(&mut h);
    cb.hl_key.hash(&mut h);
    cb.pv_key.hash(&mut h);
    cb.pv_hide.hash(&mut h);
    cb.view_proj.iter().flatten().for_each(|v| v.to_bits().hash(&mut h));
    cb.turned_depth.iter().flatten().for_each(|v| v.to_bits().hash(&mut h));
    cb.back.map(f32::to_bits).hash(&mut h);
    cb.eye.map(f32::to_bits).hash(&mut h);
    cb.size_px.map(f32::to_bits).hash(&mut h);
    cb.clip.iter().flatten().for_each(|v| v.to_bits().hash(&mut h));
    cb.cap.map(f32::to_bits).hash(&mut h);
    cb.analysis.map(f32::to_bits).hash(&mut h);
    cb.analysis_colors.map(f32::to_bits).hash(&mut h);
    // The theme's hover and selection tints: a theme change draws the frame again, so the
    // picture cached under the previous theme's colours is not shown (#5802).
    cb.hover_tint.map(f32::to_bits).hash(&mut h);
    cb.hover_body.hash(&mut h);
    cb.selection_tint.map(f32::to_bits).hash(&mut h);
    // Selecting every body tints them through the uniform alone: the picture must be drawn again
    // when that toggles, or a cached untinted frame would be shown.
    cb.selection_all.hash(&mut h);
    cb.hatch.iter().flatten().for_each(|v| v.to_bits().hash(&mut h));
    cb.sky.map(f32::to_bits).hash(&mut h);
    cb.outline.hash(&mut h);
    cb.ao_radius.to_bits().hash(&mut h);
    cb.ao_samples.hash(&mut h);
    cb.ssaa.to_bits().hash(&mut h);
    // The bodies drawn moved, and how, and the ground under them.
    cb.motions.key().hash(&mut h);
    // Formatted only while a frame brings its own ground (a drag), not on every still frame.
    if let Some(ground) = &cb.ground {
        format!("{ground:?}").hash(&mut h);
    }
    cb.coarse_lod_px.map(f32::to_bits).hash(&mut h);
    effective_lod_px(cb, cfg!(target_arch = "wasm32")).map(f32::to_bits).hash(&mut h);
    cb.edge_px.to_bits().hash(&mut h);
    temporal_occlusion.hash(&mut h);
    // A drag's layer: the scene it holds and where it is drawn.
    match &cb.moving {
        Some(m) => {
            true.hash(&mut h);
            m.key.hash(&mut h);
            m.transform.iter().flatten().for_each(|v| v.to_bits().hash(&mut h));
        }
        None => false.hash(&mut h),
    }
    for img in &cb.images {
        img.id.hash(&mut h);
        img.version.hash(&mut h);
        img.size.hash(&mut h);
        img.corners.iter().flatten().for_each(|v| v.to_bits().hash(&mut h));
        img.opacity.to_bits().hash(&mut h);
        img.tiled.hash(&mut h);
        match &img.region {
            Some(r) => {
                r.len().hash(&mut h);
                r.iter().flatten().flatten().for_each(|v| v.to_bits().hash(&mut h));
            }
            None => usize::MAX.hash(&mut h),
        }
    }
    clouds::hash_clouds(&cb.clouds, &mut h);
    match &cb.access {
        Some(a) => {
            true.hash(&mut h);
            a.version.hash(&mut h);
            a.size.hash(&mut h);
            a.u.map(f32::to_bits).hash(&mut h);
            a.v.map(f32::to_bits).hash(&mut h);
            a.scale.to_bits().hash(&mut h);
        }
        None => false.hash(&mut h),
    }
    std::hash::Hasher::finish(&h)
}

impl Renderer {
    /// The scene can't be drawn straight into the window's pass (a different sample count, depth
    /// or format): it is drawn offscreen and blitted.
    fn window_differs(&self) -> bool {
        self.target.samples != self.window.samples || self.target.depth != self.window.depth || self.target.format != self.window.format
    }

    /// Why the last [`Renderer::prepare`] left a scene out (the device refused a buffer for it),
    /// taken: the picture it prepared shows the previous scene.
    pub(crate) fn take_refused_upload(&mut self) -> Option<String> {
        self.refused_upload.take()
    }

    /// Before the frame's render pass: upload the scenes that changed (planned bodies not yet on
    /// the GPU are evaluated by dispatches recorded into `encoder`), the uniform, the images and
    /// the accessibility map, and draw the frame supersampled when it asks for that. A frame whose
    /// content is the same as the picture drawn last is not drawn again: that picture is blitted
    /// instead, so pointer moves and UI animations over a still view cost no scene work.
    pub fn prepare(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, frame: &Frame) {
        self.activate(0);
        self.prepare_timed(device, queue, encoder, frame, false);
    }

    /// [`Renderer::prepare`] into an explicit retained view `slot` so capture sequences keep their
    /// uploaded geometry separate from view `0` and from each other.
    pub(crate) fn prepare_slot(&mut self, slot: u64, device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, frame: &Frame) {
        self.activate(slot);
        self.prepare_timed(device, queue, encoder, frame, false);
    }

    /// [`Renderer::prepare`] for one of several views drawn in the same window (tiles): `slot`
    /// names the view, and its picture is kept apart from the others'. The view is drawn
    /// offscreen in a submission of its own, because the uniform, the culling and the glass
    /// order are written to buffers all the views share, and a write reaches the GPU in front of
    /// the commands submitted after it: one submission per view keeps each view's writes with
    /// its own draws. [`Renderer::paint_view`] then shows the picture.
    pub fn prepare_view(&mut self, slot: u64, device: &wgpu::Device, queue: &wgpu::Queue, frame: &Frame) {
        self.activate(slot);
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("sc_view") });
        self.prepare_timed(device, queue, &mut encoder, frame, true);
        queue.submit(std::iter::once(encoder.finish()));
    }

    /// Make `slot` the view the renderer draws: its picture comes in, and the one that was in
    /// goes to wait for its next frame.
    fn activate(&mut self, slot: u64) {
        if slot == self.pic_slot {
            return;
        }
        let next = self.parked.remove(&slot).unwrap_or_default();
        let before = std::mem::replace(&mut self.pic, next);
        self.parked.insert(self.pic_slot, before);
        self.pic_slot = slot;
    }

    /// The picture last drawn for `slot`.
    fn picture(&self, slot: u64) -> Option<&Picture> {
        if slot == self.pic_slot { Some(&self.pic) } else { self.parked.get(&slot) }
    }

    /// Forget every picture whose slot is no longer live, including the active picture.
    /// Shared product uploads and pipelines remain available to the surviving views.
    pub fn retain_views(&mut self, slots: &[u64]) {
        let live: std::collections::HashSet<u64> = slots.iter().copied().collect();
        if !live.contains(&self.pic_slot) {
            self.activate(0);
            if !live.contains(&0) {
                self.pic = Picture::default();
            }
        }
        self.parked.retain(|slot, _| live.contains(slot));
    }

    fn prepare_timed(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, frame: &Frame, isolated: bool) {
        let time = self.stats.lock().is_ok_and(|s| s.time_passes);
        if time && !self.timer_tried {
            self.timer = pass_times::PassTimer::new(device, queue);
            self.timer_tried = true;
        }
        // Timing just asked for over a still view: draw this frame instead of showing the cached
        // picture, which records no passes, so the times come without waiting for the view to
        // change. Later still frames reuse the picture as before.
        if time && !self.timing && self.timer.is_some() {
            self.pic.ss_key = None;
        }
        self.timing = time;
        // A timed frame whose timestamps came back without times (a new query set's first frame
        // on Apple's GPUs) is drawn and timed once more: a still view times no other frame.
        if self.timer.as_mut().is_some_and(|timer| timer.begin(device, time)) {
            self.pic.ss_key = None;
        }
        self.prepare_frame(device, queue, encoder, frame, isolated);
        // The times cover the passes recorded here, in `prepare`. A frame drawn straight into the
        // window's pass (`paint`, where it needs no offscreen picture) is not timed: that pass is
        // the window's, which takes no timestamp writes from here. The app's window pass has one
        // sample and no depth, so its view is always drawn offscreen, in passes timed here.
        if let Some(timer) = &mut self.timer {
            timer.finish(encoder);
        }
    }

    /// Release the GPU resources of a closed native window.
    pub fn discard_views(&mut self, slots: &[u64]) {
        if slots.contains(&self.pic_slot) {
            self.activate(0);
        }
        self.parked.retain(|slot, _| !slots.contains(slot));
    }

    fn prepare_frame(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, frame: &Frame, isolated: bool) {
        let res = self;
        let cb = frame;
        res.pic.isolated = isolated;
        if res.pic.product_highlights {
            res.pic.product_highlights = false;
            res.pic.ss_key = None;
            res.pic.cached = None;
        }
        res.refused_upload = None;
        // WebGL and scenes without GPU placement culling draw from the current camera alone.
        // The motion timer expiring need not invalidate such a picture.
        let key = picture_key(cb, cb.occlusion && res.pic.model.gpu_cull.is_some());
        if can_reuse(res.pic.ss_ready && res.pic.ss.is_some(), res.pic.ss_key, key) {
            // A still frame shows the picture as it is; the first one filters it down once.
            let filter = res.pic.ss_scaled && res.pic.cached.is_none();
            if filter {
                res.cache_picture(device, encoder, cb.size_px);
            }
            // The scene isn't drawn again: `paint`'s blit (and that filter) is all this frame draws.
            res.pic.ss_stats = DrawStats { draw_calls: u32::from(filter), ..DrawStats::default() };
            // No cull runs, so its statistics would wait for the next one: bring back what an
            // earlier frame copied, and copy the last cull's if the readback was busy then.
            res.pic.model.advance_cull_stats(encoder);
            return;
        }
        res.pic.cached = None;
        if cb.product {
            let _ = res.prepare_product_geometry(device, queue, cb);
            res.product.sort_glass(queue, cb.back);
            res.prepare_images(device, queue, cb);
            // The product picture goes through the window's pass too: offscreen when the targets
            // differ or it is drawn smaller, else straight into the window's pass.
            res.pic.ss_ready = (isolated || res.window_differs() || cb.ssaa != 1.0) && res.supersample(device, queue, encoder, cb, false);
            res.pic.ss_key = (res.pic.ss_ready && res.refused_upload.is_none()).then_some(key);
            return;
        }
        res.take_ready_tessellation();
        // The moving layer first: a drag starting takes the dragged bodies' buffers over from
        // the model scene before the model scene without them lets them go (and the model scene
        // takes them back when the drag ends). The layer's palette is bound with its own uniform.
        let oit = res.oit.is_some();
        let mut uploads = Vec::with_capacity(5);
        if let Some(mv) = &cb.moving {
            let tess = res.tess.as_ref().map(|t| (t, &mut *encoder));
            uploads.push(res.pic.moving.take_sharing(
                device,
                queue,
                &res.moving_uniform,
                &res.uniform_bgl,
                mv.key,
                &mv.slot,
                tess,
                oit,
                Some(&mut res.pic.model),
                None,
            ));
        }
        if let Some(light) = crate::environment::Light::of(cb.sky[3]) {
            res.uniform_bgl.environment.upload(queue, light);
        }
        res.motions.set(queue, &cb.motions);
        let tess = res.tess.as_ref().map(|t| (t, &mut *encoder));
        uploads.push(res.pic.model.take_sharing(
            device,
            queue,
            &res.uniform,
            &res.uniform_bgl,
            cb.key,
            &cb.slot,
            tess,
            oit,
            Some(&mut res.pic.moving),
            None,
        ));

        match &cb.moving {
            Some(mv) => {
                res.pic.moving.sort_glass(queue, local_direction(&mv.transform, cb.back));
                res.pic.moving_on = true;
            }
            // The drag is over: its buffers go.
            None if res.pic.moving_on => {
                res.pic.moving = Batches::default();
                res.pic.moving_on = false;
            }
            None => {}
        }
        uploads.push(res.pic.sketch.take(device, queue, &res.uniform, &res.uniform_bgl, cb.sketch_key, &cb.sketch_slot, None, oit));
        uploads.push(res.pic.grid.take(device, queue, &res.uniform, &res.uniform_bgl, cb.grid_key, &cb.grid_slot, None, oit));
        // The highlight evaluates plans of its own where the model has none to draw again (in
        // Wireframe, a whole lit body's faces).
        let tess = res.tess.as_ref().map(|t| (t, &mut *encoder));
        // Lit edges and a mesh body's highlighted face reuse the model's buffers.
        uploads.push(res.pic.highlight.take_sharing(
            device,
            queue,
            &res.uniform,
            &res.uniform_bgl,
            cb.hl_key,
            &cb.hl_slot,
            tess,
            oit,
            None,
            Some(&res.pic.model),
        ));

        uploads.push(res.preview.take(device, queue, &res.uniform, &res.uniform_bgl, cb.pv_key, &cb.pv_slot, None, oit));
        // A refused scene leaves the previous picture; a capture must not pass it off as the new one.
        res.refused_upload = uploads.into_iter().find_map(Result::err);
        // See-through surfaces are drawn without sorting where the device can (order-independent
        // transparency, in an offscreen frame); else their triangles are sorted for the view.
        // The dragged bodies' own (their blocks' glass is drawn only there with it) count too.
        let preview_glass = !cb.pv_hide && res.preview.glass.is_some();
        let see_through = res.oit.is_some() && (res.pic.model.see_through() || (res.pic.moving_on && res.pic.moving.see_through()) || preview_glass);
        if !see_through {
            res.pic.model.sort_glass(queue, cb.back);
            if preview_glass {
                res.preview.sort_glass(queue, cb.back);
            }
        }
        // The frame of its own this one is drawn into, made before the cull: only a frame drawn
        // into one may leave out what the last frame hid, and whether one can be made (a
        // supersampling gain too small, or the device's refusal) is known only once it is asked
        // for. A frame drawn straight into the window's pass leaves nothing out.
        let own = res.own_frame(device, encoder, cb, see_through);
        // Written once the frame's size is known: a refused one is asked for again smaller.
        let scale = screen_scale(cb.size_px, own);
        if let Some(mv) = &cb.moving {
            queue.write_buffer(
                &res.moving_uniform,
                0,
                &uniform_bytes_moved(cb, res.linear_out, res.target.reversed_depth(), res.slope_gain, mv.transform, scale),
            );
        }
        // While the view moves, the placements the last frame drawn hid are left out: only with
        // the pyramid that frame built (`frames` counts the frames drawn so far), for the picture
        // it was built from, and by a frame drawn into a frame of its own.
        let reversed = res.target.reversed_depth();
        let hidden = res
            .hiz
            .as_ref()
            .filter(|h| cb.occlusion && own.is_some() && h.vp.is_some() && h.built_in == res.frames && res.hiz_slot == res.pic_slot)
            .map(|h| (h, reversed));
        let used_history = hidden.is_some() && res.pic.model.gpu_cull.is_some();
        // Coverage margins must be at least one raster pixel, including a moving frame
        // drawn below the viewport resolution. Keep the logical size for supersampling.
        let coarse_size = cb.coarse_lod_px.map(|_| own.map_or(cb.size_px, |[w, h]| [cb.size_px[0].min(w as f32), cb.size_px[1].min(h as f32)]));
        let occlusion = (coarse_size.is_some()
            && !cb.product
            && res.target.depth.is_some()
            && cb.clip.iter().all(|p| p[..3] == [0.0; 3])
            && res.motions.held().is_empty()
            && !res.pic.moving_on
            && cb.size_px.iter().all(|s| s.is_finite() && *s >= 1.0))
        .then(|| cell_occlusion::View { vp: gpu_view_proj_turned(cb.view_proj, cb.turned_depth, reversed), reversed });
        res.pic.model.cull_blocks(device, &cb.view_proj, res.motions.held(), coarse_size, occlusion);
        res.pic.model.cull(
            device,
            queue,
            encoder,
            &cb.view_proj,
            cb.size_px,
            &res.motions,
            cb.edge_px,
            // Browser levels are new and only for adaptive movement. Retain the
            // complete shared mesh for the settled frame and for captures.
            effective_lod_px(cb, cfg!(target_arch = "wasm32")),
            hidden,
            cb.hover_body.as_deref(),
        );
        // The frame's own ground (under bodies drawn moved) before the model scene's.
        let ground = cb.ground.or(res.pic.model.ground_input);
        let ground_visible = ground.is_some_and(|ground| ground.visible_from(cb.back));

        let ground_key = (cb.key, cb.pv_key, cb.pv_hide, cb.ao_radius.to_bits(), ground_visible);
        if res.pic.ground_ao_key != Some(ground_key) || res.pic.ground_ao_for != cb.ground {
            let preview = if cb.pv_hide { None } else { cb.preview_bounds };
            res.pic.model.ground_ao = ground
                .filter(|_| ground_visible)
                .and_then(|ground| upload(device, "sc_ground_ao", &ground.vertices_with_radius(preview, cb.ao_radius), TRI_SIZE));
            res.pic.ground_ao_key = Some(ground_key);
            res.pic.ground_ao_for = cb.ground;
        }
        res.prepare_shadow(device, queue, encoder, cb);
        queue.write_buffer(
            &res.uniform,
            0,
            &uniform_bytes_placing(cb, cb.size_px[0], cb.size_px[1], res.linear_out, res.target.reversed_depth(), res.slope_gain, IDENTITY, scale),
        );
        if let Some(a) = &cb.access
            && a.version != res.access_version
        {
            res.access_bind = access_texture(device, Some(queue), &res.access_bgl, a.size, &a.depth);
            res.access_version = a.version;
        }
        let preview = if cb.pv_hide { &res.empty } else { &res.preview };
        // Each scene with its own palette's bind (the layer's carries its own uniform too).
        let moving = res.pic.moving_on.then(|| (scene_bind(&res.pic.moving, &res.moving_bind), &res.pic.moving));
        let layers: Vec<(&wgpu::BindGroup, &Batches)> =
            [Some((scene_bind(&res.pic.model, &res.bind), &res.pic.model)), moving, Some((scene_bind(preview, &res.bind), preview))]
                .into_iter()
                .flatten()
                .collect();
        res.ao.prepare(device, encoder, cb.ao_radius, cb.size_px, res.target.reversed_depth(), &layers, res.timer.as_ref());
        // Images: upload new or changed textures, drop removed ones, rebuild the quads.
        res.prepare_images(device, queue, cb);
        res.clouds.prepare(device, queue, &res.cloud_pipes, &cb.clouds);
        res.pic.ss_ready = own.is_some();
        if let Some(size) = own {
            res.draw_own_frame(device, queue, encoder, cb, size, see_through);
        }
        res.frames += 1;
        res.build_depth_pyramid(device, queue, encoder, cb);
        // A picture drawn with occlusion is not cached: an identical frame would reuse it before
        // the cull could draw a placement the previous pyramid hid.
        res.pic.ss_key = (res.pic.ss_ready && res.refused_upload.is_none() && !used_history).then_some(key);
    }

    /// Upload new or changed `cb.images` textures, drop removed ones, and rebuild the quads.
    fn prepare_images(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, cb: &Frame) {
        self.textures.retain(|id, _| cb.images.iter().any(|i| i.id == *id));
        self.quads.clear();
        for img in &cb.images {
            if self.textures.get(&img.id).is_none_or(|t| t.0 != img.version) {
                let Some(bind) = self.uniform_bgl.image.bind(device, queue, img) else { continue };
                self.textures.insert(img.id, (img.version, bind));
            }
            let bytes = image_vertices(img);
            if bytes.is_empty() {
                continue;
            }
            if let Some(b) = upload(device, "sc_image_quad", &bytes, IMG_SIZE) {
                self.quads.push((img.id, b));
            }
        }
    }

    /// Draw the frame into `pass` within `viewport` (x, y, width, height in physical pixels):
    /// filtered down from the supersampled frame [`Renderer::prepare`] drew, or drawn directly.
    pub fn paint(&self, frame: &Frame, pass: &mut wgpu::RenderPass<'static>, viewport: [f32; 4]) {
        self.paint_view(0, frame, pass, viewport);
    }

    /// [`Renderer::paint`] for the view `slot` ([`Renderer::prepare_view`]).
    pub fn paint_view(&self, slot: u64, frame: &Frame, pass: &mut wgpu::RenderPass<'static>, viewport: [f32; 4]) {
        let [x, y, w, h] = viewport;
        if !(w > 0.0 && h > 0.0) {
            return;
        }
        let Some(pic) = self.picture(slot) else {
            self.publish(DrawStats::default());
            return;
        };
        pass.set_viewport(x, y, w, h, 0.0, 1.0);
        if pic.ss_ready
            && let Some(ss) = &pic.ss
        {
            // A still view's picture is already at the viewport's size: blit it as it is.
            if let Some(cached) = &pic.cached {
                pass.set_pipeline(&self.copy_blit);
                pass.set_bind_group(0, &cached.bind, &[]);
            } else {
                pass.set_pipeline(if pic.ss_scaled { &self.ss_blit } else { &self.copy_blit });
                pass.set_bind_group(0, &ss.bind, &[]);
            }
            pass.draw(0..3, 0..1);
            self.publish(DrawStats { draw_calls: pic.ss_stats.draw_calls + 1, supersampled: pic.ss_scaled, ..pic.ss_stats });
            return;
        }
        // The pipelines draw into the scene's kind of target, not the window's pass: with no
        // offscreen frame (the device had no memory for one, #7296) nothing can be drawn. A
        // tile is never drawn straight into the pass: the uniform is another view's by now.
        if pic.isolated || self.window_differs() {
            self.publish(DrawStats::default());
            return;
        }
        let tally = Tally::default();
        if let Some(reset) = &self.depth_reset {
            pass.set_pipeline(reset);
            pass.draw(0..3, 0..1);
            tally.call();
        }
        self.draw(frame, pass, Phase::All, &tally);
        self.publish(tally.stats());
    }

    /// What the last frame drew; the handle stays current as later frames are drawn.
    pub fn stats(&self) -> DrawStatsHandle {
        self.stats.clone()
    }

    /// What the model scene's last change uploaded ([`UploadStats`]).
    pub fn uploads(&self) -> UploadStats {
        self.pic.model.uploads
    }

    /// What the highlight scene's last change uploaded.
    pub fn highlight_uploads(&self) -> UploadStats {
        self.pic.highlight.uploads
    }

    fn publish(&self, drawn: DrawStats) {
        if let Ok(mut s) = self.stats.lock() {
            let gpu = if s.time_passes { self.timer.as_ref().and_then(|t| t.last) } else { None };
            *s = DrawStats { lowered: self.lowered, time_passes: s.time_passes, gpu, ..drawn };
        }
    }

    /// Refresh the camera-independent coverage only when its casters change.
    fn prepare_shadow(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, cb: &Frame) {
        use std::hash::{Hash, Hasher};
        let Some(original) = self.pic.sketch.projection.clone().or_else(|| self.pic.model.projection.clone()) else {
            self.pic.shadow = None;
            self.pic.shadow_key = None;
            return;
        };
        let motion = cb.moving.as_ref().map(|moving| (moving.key, moving.transform.map(|column| column.map(f32::to_bits))));
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        (cb.key, cb.pv_key, cb.pv_hide, cb.clip.map(|p| p.map(f32::to_bits)), Arc::as_ptr(&original) as usize, motion, cb.motions.key())
            .hash(&mut hash);
        let key = hash.finish();
        if self.pic.shadow_key == Some(key) {
            return;
        }
        if self.pic.shadow.is_none() {
            self.pic.shadow = ground_shadow::Resources::new(device, &self.image_bgl, &self.uniform_bgl.layout);
        }
        let projection = original.with_preview(if cb.pv_hide { None } else { cb.preview_bounds });
        let projection = projection.as_ref().unwrap_or(&original);
        let preview = if cb.pv_hide { &self.empty } else { &self.preview };
        if let Some(shadow) = &mut self.pic.shadow {
            let moving = cb.moving.as_ref().map(|moving| (&self.pic.moving, moving.transform));
            shadow.prepare(device, queue, encoder, projection, cb.clip, [&self.pic.model, preview], moving, &self.bind, &cb.motions);
        }
        self.pic.shadow_key = Some(key);
    }

    /// The target the pipelines draw into.
    pub fn target(&self) -> GpuTarget {
        self.target
    }

    /// Evaluate planned bodies with `later`'s pipeline once it has compiled (#4860).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn tessellate_later(&mut self, later: TessLater) {
        self.tess_later = Some(later);
    }

    /// The compile [`Renderer::tessellate_later`] was given, if it still waits for it.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn take_tessellation(&mut self) -> Option<TessLater> {
        self.tess_later.take()
    }

    /// [`Renderer::tess`] from [`Renderer::tess_later`] once that has compiled.
    fn take_ready_tessellation(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(tess) = self.tess_later.as_ref().and_then(|later| later.ready.get()) {
            self.tess = Some(tess.clone());
            self.tess_later = None;
        }
    }
}

impl Renderer {
    /// Draw the frame's scenes into `pass` (its viewport already set), counting what it draws.
    fn draw(&self, cb: &Frame, pass: &mut wgpu::RenderPass<'static>, phase: Phase, tally: &Tally) {
        let res = self;
        pass.set_bind_group(0, &res.bind, &[]);
        let tris = |pass: &mut wgpu::RenderPass<'static>, p: &wgpu::RenderPipeline, b: &Option<Batch>| {
            if let Some(b) = b {
                pass.set_pipeline(p);
                for (buffer, count) in &b.parts {
                    pass.set_vertex_buffer(0, buffer.slice(..));
                    pass.draw(0..*count, 0..1);
                    tally.triangles(*count, 1);
                }
            }
        };
        let lines = |pass: &mut wgpu::RenderPass<'static>, p: &wgpu::RenderPipeline, b: &Option<Batch>| {
            if let Some(b) = b {
                pass.set_pipeline(p);
                for (buffer, count) in &b.parts {
                    pass.set_vertex_buffer(0, buffer.slice(..));
                    pass.draw(0..6, 0..*count);
                    tally.segments(*count);
                }
            }
        };
        let (m, sk, h, pv) = if cb.product {
            (&res.product, &res.empty, &res.pic.highlight, &res.empty)
        } else if cb.pv_hide {
            (&res.pic.model, &res.pic.sketch, &res.pic.highlight, &res.empty)
        } else {
            (&res.pic.model, &res.pic.sketch, &res.pic.highlight, &res.preview)
        };
        // A scene's block triangles of one class, drawn from each block's canonical vertex buffer.
        let blocks_of = |pass: &mut wgpu::RenderPass<'static>, p: &wgpu::RenderPipeline, class: TriClass, b: &Batches| {
            for key in &b.block_order {
                let Some(block) = b.blocks.get(key) else { continue };
                if block.class(class).is_some() {
                    pass.set_pipeline(p);
                    block.draw(pass, class, tally);
                }
            }
        };
        let block_class = |pass: &mut wgpu::RenderPass<'static>, p: &wgpu::RenderPipeline, class: TriClass| blocks_of(pass, p, class, m);
        // The dragged bodies ([`MovingLayer`]): drawn after the model's part of each step, with
        // their own palette and uniform. The model's bind is set again after them.
        let moving = (res.pic.moving_on && !cb.product).then_some(&res.pic.moving);
        let in_moving = |pass: &mut wgpu::RenderPass<'static>, draw: &dyn Fn(&mut wgpu::RenderPass<'static>, &Batches)| {
            if let Some(mv) = moving {
                pass.set_bind_group(0, scene_bind(mv, &res.moving_bind), &[]);
                draw(pass, mv);
                pass.set_bind_group(0, scene_bind(m, &res.bind), &[]);
            }
        };
        if phase == Phase::AfterSeeThrough {
            pass.set_bind_group(1, &res.access_bind, &[]);
            pass.set_bind_group(2, &res.ao.maps.bind, &[]);
            Self::draw_over(res, pass, sk, h, pv, m, moving, &tris, &lines);
            return;
        }
        pass.set_bind_group(0, scene_bind(m, &res.bind), &[]);
        lines(pass, &res.overlay, &m.under);
        in_moving(pass, &|pass, mv| lines(pass, &res.overlay, &mv.under));
        if !cb.product {
            pass.set_bind_group(0, scene_bind(&res.pic.grid, &res.bind), &[]);
            lines(pass, &res.overlay, &res.pic.grid.under);
        }
        pass.set_bind_group(0, scene_bind(sk, &res.bind), &[]);
        lines(pass, &res.overlay, &sk.under);
        pass.set_bind_group(1, &res.access_bind, &[]);
        pass.set_bind_group(2, &res.ao.maps.bind, &[]);
        pass.set_bind_group(0, scene_bind(m, &res.bind), &[]);
        // `counting`: only closed bodies, for a section's crossing count, fill and cap ([`Cut`]),
        // the see-through ones too: their cut is material, capped and hatched (#20870).
        let planned = |pass: &mut wgpu::RenderPass<'static>, p: &wgpu::RenderPipeline, b: &Batches, counting: bool| {
            let drawn = |d: &&PlannedDraw| {
                if counting { d.closed && matches!(d.class, TriClass::Opaque | TriClass::Glass) } else { d.class == TriClass::Opaque }
            };
            for d in b.planned.iter().filter(drawn) {
                pass.set_pipeline(p);
                pass.set_vertex_buffer(0, d.mesh.vertices.slice(..));
                pass.set_vertex_buffer(1, d.colors.slice(..));
                pass.set_index_buffer(d.mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..d.mesh.index_count, 0, 0..1);
                tally.triangles(d.mesh.index_count, 1);
            }
        };
        // Instanced meshes, with the pipeline for smooth and for flat triangles.
        let instanced =
            |pass: &mut wgpu::RenderPass<'static>, smooth: &wgpu::RenderPipeline, flat: &wgpu::RenderPipeline, b: &Batches, counting: bool| {
                b.draw_instanced(pass, InstanceLook::Opaque, counting, smooth, flat, tally);
                if counting {
                    b.draw_instanced(pass, InstanceLook::Glass, true, smooth, flat, tally);
                }
            };
        // Whole highlighted bodies: the model's own evaluated plan triangles, drawn again in a
        // highlight colour (the pipeline adds or replaces the vertex colour).
        let tinted = |pass: &mut wgpu::RenderPass<'static>, p: &wgpu::RenderPipeline, plans: &[Arc<dyn cad_mesh::DisplayPlan>]| {
            for plan in plans {
                let address = Arc::as_ptr(plan).cast::<()>() as usize;
                for d in &m.planned {
                    let Some(part) = d.part_of(address) else { continue };
                    pass.set_pipeline(p);
                    pass.set_vertex_buffer(0, d.mesh.vertices.slice(..));
                    pass.set_vertex_buffer(1, d.colors.slice(..));
                    pass.set_index_buffer(d.mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(part.indices.clone(), 0, 0..1);
                }
            }
        };
        // Whole highlighted bodies the model builds on the CPU: their runs of a block's vertex
        // buffer (a block too large for one vertex buffer has its highlight skipped).
        let tinted_blocks = |pass: &mut wgpu::RenderPass<'static>, p: &wgpu::RenderPipeline, refs: &[BlockTris]| {
            for r in refs {
                let Some(block) = m.blocks.get(&r.block) else { continue };
                let Some(vertices) = &block.vertices else { continue };
                pass.set_pipeline(p);
                pass.set_vertex_buffer(0, vertices.slice(..));
                for run in &r.tris {
                    pass.draw(run.clone(), 0..1);
                    tally.triangles(run.len() as u32, 1);
                }
            }
        };
        // Whole highlighted bodies the model draws as placements of shared triangles: the same
        // placements, with the highlight colour on each.
        let tinted_instanced =
            |pass: &mut wgpu::RenderPass<'static>, smooth: &wgpu::RenderPipeline, flat: &wgpu::RenderPipeline, list: &[InstancedDraw]| {
                for d in list.iter().filter(|d| d.look == InstanceLook::Opaque) {
                    d.draw(pass, smooth, flat, tally);
                }
            };
        let sectioned = cb.clip[0][..3].iter().map(|c| c * c).sum::<f32>() > 0.25;
        match (
            res.tri_cut.as_ref().filter(|_| sectioned),
            res.tri_cut_planned.as_ref(),
            res.tri_cut_instanced.as_ref(),
            res.tri_cut_instanced_flat.as_ref(),
            res.section_stencil.as_ref(),
        ) {
            (Some(cut), Some(cut_planned), Some(cut_instanced), Some(cut_flat), Some(base)) => {
                // The model's own triangles, blocks, plans and instances with its palette, then the
                // preview's with its own.
                // `closed_only`: the crossing count, the fill and the cap, which leave open bodies
                // out (an open body has no inside, so its back face is no cut face, #4258).
                let all = |pass: &mut wgpu::RenderPass<'static>, pick: fn(&Cut) -> &wgpu::RenderPipeline, closed_only: bool| {
                    pass.set_bind_group(0, scene_bind(m, &res.bind), &[]);
                    tris(pass, pick(cut), &m.tris);
                    if closed_only {
                        tris(pass, pick(cut), &m.cut_glass);
                        for block in m.block_order.iter().filter_map(|k| m.blocks.get(k)).filter(|b| b.closed.is_some()) {
                            pass.set_pipeline(pick(cut));
                            block.draw_closed(pass, tally);
                        }
                    } else {
                        tris(pass, pick(cut), &m.open_tris);
                        block_class(pass, pick(cut), TriClass::Opaque);
                    }
                    planned(pass, pick(cut_planned), m, closed_only);
                    instanced(pass, pick(cut_instanced), pick(cut_flat), m, closed_only);
                    in_moving(pass, &|pass, mv| {
                        tris(pass, pick(cut), &mv.tris);
                        if closed_only {
                            tris(pass, pick(cut), &mv.cut_glass);
                            for block in mv.block_order.iter().filter_map(|k| mv.blocks.get(k)).filter(|b| b.closed.is_some()) {
                                pass.set_pipeline(pick(cut));
                                block.draw_closed(pass, tally);
                            }
                        } else {
                            tris(pass, pick(cut), &mv.open_tris);
                            blocks_of(pass, pick(cut), TriClass::Opaque, mv);
                        }
                        planned(pass, pick(cut_planned), mv, closed_only);
                        instanced(pass, pick(cut_instanced), pick(cut_flat), mv, closed_only);
                    });
                    pass.set_bind_group(0, scene_bind(pv, &res.bind), &[]);
                    tris(pass, pick(cut), &pv.tris);
                    if closed_only {
                        tris(pass, pick(cut), &pv.cut_glass);
                    } else {
                        tris(pass, pick(cut), &pv.open_tris);
                    }
                };
                pass.set_stencil_reference(STENCIL_BASE);
                pass.set_pipeline(base);
                pass.draw(0..3, 0..1);
                tally.call();
                all(pass, |c| &c.count, true);
                all(pass, |c| &c.fill, true);
                all(pass, |c| &c.cap, true);
                // Mode 8: Thickness Analysis ([`analysis_uniform`]).
                if cb.analysis[0] > 7.5 {
                    all(pass, |c| c.rest_measured.as_ref().unwrap_or(&c.rest), false);
                } else {
                    all(pass, |c| &c.rest, false);
                }
            }
            _ => {
                // With no section shown nothing is cut away: the pipelines that can't discard.
                // (A section drawn without a stencil keeps the ones that cut.)
                let [tri, tri_planned, tri_instanced, tri_instanced_flat] = if sectioned {
                    [&res.tri, &res.tri_planned, &res.tri_instanced, &res.tri_instanced_flat]
                } else {
                    let [a, b, c, d] = &res.tri_whole;
                    [a, b, c, d]
                };
                pass.set_bind_group(0, scene_bind(m, &res.bind), &[]);
                tris(pass, tri, &m.tris);
                tris(pass, tri, &m.open_tris);
                block_class(pass, tri, TriClass::Opaque);
                planned(pass, tri_planned, m, false);
                instanced(pass, tri_instanced, tri_instanced_flat, m, false);
                in_moving(pass, &|pass, mv| {
                    tris(pass, tri, &mv.tris);
                    tris(pass, tri, &mv.open_tris);
                    blocks_of(pass, tri, TriClass::Opaque, mv);
                    planned(pass, tri_planned, mv, false);
                    instanced(pass, tri_instanced, tri_instanced_flat, mv, false);
                });
                pass.set_bind_group(0, scene_bind(pv, &res.bind), &[]);
                tris(pass, tri, &pv.tris);
                tris(pass, tri, &pv.open_tris);
            }
        }
        pass.set_bind_group(0, scene_bind(m, &res.bind), &[]);
        tris(pass, &res.pbr, &m.pbr);
        if !cb.product {
            res.clouds.paint(pass, &res.cloud_pipes, tally);
            // Clouds use a pipeline layout with only 2 bind groups, which invalidates groups 1 and 2
            // for the lit pipeline that follows. Rebind access and AO maps so later triangles read
            // valid data (#16048).
            pass.set_bind_group(1, &res.access_bind, &[]);
            pass.set_bind_group(2, &res.ao.maps.bind, &[]);
        }
        in_moving(pass, &|pass, mv| tris(pass, &res.pbr, &mv.pbr));
        block_class(pass, &res.pbr_palette, TriClass::Pbr);
        m.draw_instanced(pass, InstanceLook::Pbr, false, &res.pbr_instanced, &res.pbr_instanced, tally);
        // Whole-body tints first, so a face or an edge highlighted over the body (in `h.tris`
        // and `h.lines`) keeps its own colour, as it did when the body's triangles were built
        // into the same list before them.
        // The model's own data (blocks, plans, instanced meshes) uses the model palette; the
        // highlight scene's own geometry uses the highlight palette.
        tinted(pass, &res.tri_hl_hover, &h.hover_planned);
        tinted(pass, &res.tri_hl_selected, &h.selected_planned);
        tinted_blocks(pass, &res.tri_hl_hover_built, &h.hover_blocks);
        tinted_blocks(pass, &res.tri_hl_selected_built, &h.selected_blocks);
        pass.set_bind_group(0, scene_bind(h, &res.bind), &[]);
        tinted_instanced(pass, &res.tri_hl_instanced, &res.tri_hl_instanced_flat, &h.hover_instanced);
        tinted_instanced(pass, &res.tri_hl_instanced, &res.tri_hl_instanced_flat, &h.selected_instanced);
        // Whole faded or see-through bodies: the model's block vertices, in this palette.
        for r in &h.recoloured {
            let Some(block) = m.blocks.get(&r.block) else { continue };
            let Some(vertices) = &block.vertices else { continue };
            pass.set_pipeline(&res.tri_hl);
            pass.set_vertex_buffer(0, vertices.slice(..));
            pass.draw(r.vertices.clone(), 0..1);
            tally.triangles(r.vertices.len() as u32, 1);
        }
        // Whole lit bodies the highlight evaluates from their plans itself (the model draws no
        // faces of them to draw again: Wireframe). With the other whole bodies, before the
        // copied triangles: a face lit over the body keeps its own colour, as above. A whole body
        // still copied (no plan, or a plan too large for one batch) now comes after an evaluated
        // one it overlaps, where the old copy order could put it before.
        for d in &h.planned {
            pass.set_pipeline(&res.tri_hl_planned);
            pass.set_vertex_buffer(0, d.mesh.vertices.slice(..));
            pass.set_vertex_buffer(1, d.colors.slice(..));
            pass.set_index_buffer(d.mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..d.mesh.index_count, 0, 0..1);
            tally.triangles(d.mesh.index_count, 1);
        }
        // The highlight's own feedback triangles: its blocks' (kept while it is unchanged), then
        // the loose ones.
        for key in &h.block_order {
            if let Some(block) = h.blocks.get(key).filter(|b| b.class(TriClass::Opaque).is_some()) {
                pass.set_pipeline(&res.tri_hl);
                block.draw(pass, TriClass::Opaque, tally);
            }
        }
        tinted_instanced(pass, &res.tri_hl_instanced, &res.tri_hl_instanced_flat, &h.selected_face_instanced);
        tris(pass, &res.tri_hl, &h.tris);
        // Hovered faces of opaque bodies: their own colour and finish, tinted as a whole hovered
        // body is.
        tris(pass, &res.tri_hl_hover_built, &h.hover_faces);
        tinted_instanced(pass, &res.tri_hl_hover_instanced, &res.tri_hl_hover_instanced_flat, &h.hover_face_instanced);
        // Hidden edges before the visible ones, so a visible edge is drawn over them. An edge
        // within a pixel of a nearer face's outline (a face seen edge on beside it) is hidden
        // under part of its own width; drawn after, its light hidden copy covered the visible
        // edge beside it there with a light line.
        pass.set_bind_group(0, scene_bind(m, &res.bind), &[]);
        lines(pass, &res.line_hidden, &m.hidden);
        in_moving(pass, &|pass, mv| lines(pass, &res.line_hidden, &mv.hidden));
        // Instanced bodies' hidden edges, from their parts' shared edges.
        let instanced_edges = |pass: &mut wgpu::RenderPass<'static>, b: &Batches, hidden: bool| {
            if let (Some(e), Some(p)) = (&b.edges, &res.edge_pipes)
                && (!hidden || b.hidden_edges)
            {
                e.draw(pass, if hidden { &p.hidden } else { &p.visible }, tally);
            }
        };
        instanced_edges(pass, m, true);
        in_moving(pass, &|pass, mv| instanced_edges(pass, mv, true));
        pass.set_bind_group(0, scene_bind(h, &res.bind), &[]);
        lit_lines(pass, &res.line_lit_hidden, &m.blocks, &h.lit_edges, |e| e.hidden, tally);
        if let (Some(e), Some(p)) = (&h.lit_shared_hidden, &res.edge_pipes) {
            e.draw(pass, &p.lit_hidden, tally);
        }
        lines(pass, &res.line_hidden, &h.hidden);
        // A preview's edges behind the model: a part a joint poses in Shaded with Hidden Edges
        // (#32861).
        pass.set_bind_group(0, scene_bind(pv, &res.bind), &[]);
        lines(pass, &res.line_hidden, &pv.hidden);
        pass.set_bind_group(0, scene_bind(m, &res.bind), &[]);
        // On devices without shared edge draws, each segment costs six vertex shader
        // invocations even if its face hides it. The adaptive downscaled frame keeps the
        // shaded faces and feedback. The full-size frame reuses every original line.
        let defer = !cb.product && cb.coarse_lod_px.is_some() && cb.ssaa < 1.0;
        let model_lines = if defer && m.motion_lines.is_some() { &m.motion_lines } else { &m.lines };
        lines(pass, &res.line, model_lines);
        in_moving(pass, &|pass, mv| lines(pass, &res.line, &mv.lines));
        pass.set_bind_group(0, scene_bind(m, &res.bind), &[]);
        instanced_edges(pass, m, false);
        in_moving(pass, &|pass, mv| instanced_edges(pass, mv, false));
        // The open sketch's grid on the face it lies on (#6799), under the sketch's own lines.
        if !cb.product {
            pass.set_bind_group(0, scene_bind(&res.pic.grid, &res.bind), &[]);
            lines(pass, &res.guide_line, &res.pic.grid.guide_lines);
        }
        pass.set_bind_group(0, scene_bind(sk, &res.bind), &[]);
        lines(pass, &res.line, &sk.lines);
        lines(pass, &res.ink, &sk.ink);
        pass.set_bind_group(0, scene_bind(h, &res.bind), &[]);
        // Whole bodies' edges first, so an edge or a face's outline lit over them keeps its own.
        lit_lines(pass, &res.line_lit, &m.blocks, &h.lit_edges, |e| e.halo, tally);
        lit_lines(pass, &res.line_lit, &m.blocks, &h.lit_edges, |e| e.core, tally);
        if let (Some(e), Some(p)) = (&h.lit_shared_edges, &res.edge_pipes) {
            e.draw(pass, &p.lit_a, tally);
            e.draw(pass, &p.lit_b, tally);
        }
        lines(pass, &res.ink, &h.ink);
        // Blend subpixel coverage after both opaque ink batches. A closer thin stroke then
        // shows the depth-tested color beneath it, regardless of which stroke was submitted first.
        if let Some(ink_fractional) = &res.ink_fractional {
            if sk.ink.is_some() {
                pass.set_bind_group(0, scene_bind(sk, &res.bind), &[]);
                lines(pass, ink_fractional, &sk.ink);
                pass.set_bind_group(0, scene_bind(h, &res.bind), &[]);
            }
            lines(pass, ink_fractional, &h.ink);
        }
        lines(pass, &res.line, &h.lines);
        lines(pass, &res.guide_line, &h.guide_lines);
        pass.set_bind_group(0, scene_bind(pv, &res.bind), &[]);
        lines(pass, &res.line, &pv.lines);
        pass.set_bind_group(0, scene_bind(m, &res.bind), &[]);
        if !cb.product && cb.ao_radius > 0.0 {
            tris(pass, &res.ground_ao, &m.ground_ao);
        }
        for (id, q) in &res.quads {
            if let Some((_, bind)) = res.textures.get(id) {
                pass.set_pipeline(&res.image);
                pass.set_bind_group(1, bind, &[]);
                for (buffer, count) in &q.parts {
                    pass.set_vertex_buffer(0, buffer.slice(..));
                    pass.draw(0..*count, 0..1);
                    tally.triangles(*count, 1);
                }
            }
        }
        // The scenes' own images (weld beads' textures), each with its scene's bind: a dragged
        // layer's are placed with it. In a product picture too: they are the beads' look.
        let moved = res.pic.moving_on.then(|| (&res.pic.moving, scene_bind(&res.pic.moving, &res.moving_bind)));
        for (scene, bind) in [Some((m, scene_bind(m, &res.bind))), moved, Some((pv, scene_bind(pv, &res.bind)))].into_iter().flatten() {
            // (a surface analysis colours the faces itself: nothing lies over its colours)
            if scene.images.is_empty() || cb.analysis[0] != 0.0 {
                continue;
            }
            pass.set_pipeline(&res.image);
            pass.set_bind_group(0, bind, &[]);
            for img in &scene.images {
                pass.set_bind_group(1, &img.bind, &[]);
                for (buffer, count) in &img.quad.parts {
                    pass.set_vertex_buffer(0, buffer.slice(..));
                    pass.draw(0..*count, 0..1);
                    tally.triangles(*count, 1);
                }
            }
        }
        pass.set_bind_group(0, scene_bind(pv, &res.bind), &[]);
        tris(pass, &res.ghost, &pv.ghost);
        pass.set_bind_group(0, scene_bind(m, &res.bind), &[]);
        tris(pass, &res.ghost, &m.ghost);
        // The ground shadow is never cut by a section, like the reference planes (#10708).
        tris(pass, &res.ground_shadow, &m.shadow);
        pass.set_bind_group(0, scene_bind(sk, &res.bind), &[]);
        tris(pass, &res.ground_shadow, &sk.shadow);
        pass.set_bind_group(0, scene_bind(m, &res.bind), &[]);
        let shadow_source = if sk.projection.is_some() { sk } else { m };
        pass.set_bind_group(0, scene_bind(shadow_source, &res.bind), &[]);
        if shadow_source.projection.as_ref().is_some_and(|p| p.visible(cb.back)) {
            if let Some(shadow) = &res.pic.shadow {
                pass.set_pipeline(&res.ground_shadow_image);
                pass.set_bind_group(1, &shadow.bind, &[]);
                if let Some(quad) = &shadow.quad {
                    for (buffer, count) in &quad.parts {
                        pass.set_vertex_buffer(0, buffer.slice(..));
                        pass.draw(0..*count, 0..1);
                        tally.triangles(*count, 1);
                    }
                }
            } else {
                tris(pass, &res.ground_shadow, &shadow_source.shadow_fallback);
            }
        }
        pass.set_bind_group(0, scene_bind(m, &res.bind), &[]);
        // The model's edges' depth, so the see-through faces drawn next do not blend over an edge
        // in front of them (they write no depth, and the edges were drawn before them). Only
        // where there are any: the edges are drawn a second time.
        let see_through =
            m.see_through() || moving.is_some_and(|mv| mv.see_through()) || pv.glass.is_some() || sk.trans.is_some() || h.trans.is_some();
        if see_through {
            lines(pass, &res.line_depth, model_lines);
            in_moving(pass, &|pass, mv| lines(pass, &res.line_depth, &mv.lines));
            if pv.glass.is_some() {
                pass.set_bind_group(0, scene_bind(pv, &res.bind), &[]);
                lines(pass, &res.line_depth, &pv.lines);
                pass.set_bind_group(0, scene_bind(m, &res.bind), &[]);
            }
            // And the instanced bodies' edges.
            let edge_depth = |pass: &mut wgpu::RenderPass<'static>, b: &Batches| {
                if let (Some(e), Some(p)) = (&b.edges, &res.edge_pipes) {
                    e.draw_uncounted(pass, &p.depth);
                }
            };
            edge_depth(pass, m);
            in_moving(pass, &|pass, mv| edge_depth(pass, mv));
        }
        if phase == Phase::BeforeSeeThrough {
            return;
        }
        // See-through instanced meshes (placements back to front) with the rest of their kind.
        let see_through =
            |pass: &mut wgpu::RenderPass<'static>, look: InstanceLook, (smooth, flat): &(wgpu::RenderPipeline, wgpu::RenderPipeline), b: &Batches| {
                b.draw_instanced(pass, look, false, smooth, flat, tally);
            };
        // The preview has its own palette, including each new body's opacity.
        let preview_glass = |pass: &mut wgpu::RenderPass<'static>, pipeline: &wgpu::RenderPipeline| {
            if pv.glass.is_some() {
                pass.set_bind_group(0, scene_bind(pv, &res.bind), &[]);
                tris(pass, pipeline, &pv.glass);
                pass.set_bind_group(0, scene_bind(m, &res.bind), &[]);
            }
        };
        tris(pass, &res.glass_far, &m.glass);
        see_through(pass, InstanceLook::Glass, &res.glass_far_instanced, m);
        in_moving(pass, &|pass, mv| {
            tris(pass, &res.glass_far, &mv.glass);
            see_through(pass, InstanceLook::Glass, &res.glass_far_instanced, mv);
        });
        preview_glass(pass, &res.glass_far);
        tris(pass, &res.glass_near, &m.glass);
        see_through(pass, InstanceLook::Glass, &res.glass_near_instanced, m);
        preview_glass(pass, &res.glass_near);
        in_moving(pass, &|pass, mv| {
            tris(pass, &res.glass_near, &mv.glass);
            see_through(pass, InstanceLook::Glass, &res.glass_near_instanced, mv);
            tris(pass, &res.faded, &mv.trans);
            blocks_of(pass, &res.faded, TriClass::Faded, mv);
            see_through(pass, InstanceLook::Faded, &res.trans_instanced, mv);
        });
        tris(pass, &res.faded, &m.trans);
        block_class(pass, &res.faded, TriClass::Faded);
        see_through(pass, InstanceLook::Faded, &res.trans_instanced, m);
        Self::draw_over(res, pass, sk, h, pv, m, moving, &tris, &lines);
    }

    /// What is drawn over the model's see-through surfaces.
    #[allow(clippy::too_many_arguments)]
    fn draw_over(
        res: &Renderer,
        pass: &mut wgpu::RenderPass<'static>,
        sk: &Batches,
        h: &Batches,
        pv: &Batches,
        m: &Batches,
        moving: Option<&Batches>,
        tris: &dyn Fn(&mut wgpu::RenderPass<'static>, &wgpu::RenderPipeline, &Option<Batch>),
        lines: &dyn Fn(&mut wgpu::RenderPass<'static>, &wgpu::RenderPipeline, &Option<Batch>),
    ) {
        pass.set_bind_group(0, scene_bind(sk, &res.bind), &[]);
        tris(pass, &res.trans, &sk.trans);
        pass.set_bind_group(0, scene_bind(h, &res.bind), &[]);
        tris(pass, &res.trans, &h.trans);
        tris(pass, &res.guide_trans, &h.guide_trans);
        tris(pass, &res.xray, &h.xray);
        pass.set_bind_group(0, scene_bind(pv, &res.bind), &[]);
        tris(pass, &res.xray, &pv.xray);
        pass.set_bind_group(0, scene_bind(m, &res.bind), &[]);
        lines(pass, &res.overlay, &m.overlays);
        if let Some(mv) = moving {
            pass.set_bind_group(0, scene_bind(mv, &res.moving_bind), &[]);
            lines(pass, &res.overlay, &mv.overlays);
        }
        // A picked profile or face x-rayed through the bodies covering it is not drawn over the
        // preview grown from it: the preview's faces again where they are nearest, then its edges.
        // Before the sketch's and the highlight's lines on top: those stay over everything, the
        // preview too. Drawn after them, the preview's faces covered the sketch an Extrude grows
        // from as soon as its window opened (owner, 0.67).
        if h.xray.is_some() && (pv.tris.is_some() || pv.open_tris.is_some()) {
            // Their pipeline's groups again: the ground shadow and the images drawn before leave
            // their own image in group 1, and wgpu refuses the whole frame for that (#27428).
            pass.set_bind_group(1, &res.access_bind, &[]);
            pass.set_bind_group(2, &res.ao.maps.bind, &[]);
            pass.set_bind_group(0, scene_bind(pv, &res.bind), &[]);
            tris(pass, &res.preview_over, &pv.tris);
            tris(pass, &res.preview_over, &pv.open_tris);
            lines(pass, &res.line, &pv.lines);
        }
        pass.set_bind_group(0, scene_bind(sk, &res.bind), &[]);
        lines(pass, &res.overlay, &sk.overlays);
        pass.set_bind_group(0, scene_bind(h, &res.bind), &[]);
        lines(pass, &res.overlay, &h.overlays);
    }

    /// Each visible layer's see-through surfaces in the order-independent transparency
    /// targets, with that layer's palette and uniform.
    fn draw_see_through(&self, cb: &Frame, pass: &mut wgpu::RenderPass<'static>, p: &oit::Pipelines, tally: &Tally) {
        Self::see_through_of(&self.pic.model, scene_bind(&self.pic.model, &self.bind), pass, p, tally);
        if self.pic.moving_on {
            Self::see_through_of(&self.pic.moving, scene_bind(&self.pic.moving, &self.moving_bind), pass, p, tally);
        }
        // The live preview's see-through bodies: its glass alone, which is all the sorted path
        // draws of it too, so both paths show the same preview.
        if !cb.pv_hide
            && let Some(glass) = &self.preview.glass
        {
            pass.set_bind_group(0, scene_bind(&self.preview, &self.bind), &[]);
            pass.set_pipeline(&p.built);
            for (buffer, count) in &glass.parts {
                pass.set_vertex_buffer(0, buffer.slice(..));
                pass.draw(0..*count, 0..1);
                tally.triangles(*count, 1);
            }
        }
    }

    /// One scene's see-through surfaces, drawn with `bind` (see [`Renderer::draw_see_through`]).
    fn see_through_of(m: &Batches, bind: &wgpu::BindGroup, pass: &mut wgpu::RenderPass<'static>, p: &oit::Pipelines, tally: &Tally) {
        pass.set_bind_group(0, bind, &[]);
        pass.set_pipeline(&p.built);
        for batch in [&m.glass, &m.trans].into_iter().flatten() {
            for (buffer, count) in &batch.parts {
                pass.set_vertex_buffer(0, buffer.slice(..));
                pass.draw(0..*count, 0..1);
                tally.triangles(*count, 1);
            }
        }
        // The blocks' see-through triangles, straight from their vertex buffers (nothing sorted).
        for class in [TriClass::Glass, TriClass::Faded] {
            for key in &m.block_order {
                if let Some(block) = m.blocks.get(key) {
                    block.draw(pass, class, tally);
                }
            }
        }
        // Faded and see-through bodies drawn from their plans.
        let mut planned = m.planned.iter().filter(|d| d.class != TriClass::Opaque).peekable();
        if planned.peek().is_some() {
            pass.set_pipeline(&p.planned);
            for d in planned {
                pass.set_vertex_buffer(0, d.mesh.vertices.slice(..));
                pass.set_vertex_buffer(1, d.colors.slice(..));
                pass.set_index_buffer(d.mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..d.mesh.index_count, 0, 0..1);
                tally.triangles(d.mesh.index_count, 1);
            }
        }
        for look in [InstanceLook::Pbr, InstanceLook::Faded, InstanceLook::Glass] {
            m.draw_instanced(pass, look, false, &p.instanced, &p.instanced_flat, tally);
        }
    }
}

impl Renderer {
    /// Filter the supersampled picture down to the viewport's own pixels once, into the texture
    /// [`Renderer::cached`] keeps: still frames then blit it as it is instead of filtering it every
    /// time.
    fn cache_picture(&mut self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, size_px: [f32; 2]) {
        let Some(ss) = &self.pic.ss else { return };
        let [w, h] = size_px;
        if !(w >= 1.0 && h >= 1.0) || self.no_cache {
            return;
        }
        let max = self.max_texture.max(1);
        let size = [(w.round() as u32).clamp(1, max), (h.round() as u32).clamp(1, max)];
        let made = allocated(device, || {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("sc_ssaa_cached"),
                size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.target.format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
        });
        let texture = match made {
            Ok(texture) => texture,
            Err(e) => {
                log::warn!("still frames are filtered every time: the GPU refused a {} × {} picture: {e}", size[0], size[1]);
                self.no_cache = true;
                self.lowered = true;
                return;
            }
        };
        let view = texture.create_view(&Default::default());
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sc_ssaa_cached"),
            layout: &self.ss_bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            ],
        });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("sc_ssaa_cached"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.ss_filter);
            pass.set_bind_group(0, &ss.bind, &[]);
            pass.set_viewport(0.0, 0.0, size[0] as f32, size[1] as f32, 0.0, 1.0);
            pass.draw(0..3, 0..1);
        }
        self.pic.cached = Some(CachedPicture { _view: view, bind });
    }

    /// Build the depth pyramid ([`hiz`]) from the frame just drawn into its own frame, for the
    /// next frame's cull to leave out what it hides while the view moves: only for a model
    /// culled on the GPU, and where the device builds the pyramid.
    fn build_depth_pyramid(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, cb: &Frame) {
        if !self.pic.ss_ready || cb.product || self.hiz_failed || self.pic.model.gpu_cull.is_none() {
            return;
        }
        let Some((size, depth)) = self.pic.ss.as_ref().and_then(|ss| Some((ss.size, ss.depth_read.clone()?))) else { return };
        let samples = self.target.samples.max(1);
        let made = self.hiz_kernel.as_ref().is_none_or(|k| k.samples() != samples);
        if made {
            self.hiz_kernel = hiz::Kernel::new(device, samples);
            self.hiz_failed = self.hiz_kernel.is_none();
            self.hiz = None;
        }
        let Some(kernel) = &self.hiz_kernel else { return };
        // The frame just drawn had no kernel when it chose its store operation
        // (`draw_own_frame` discards depth without one), so its depth is gone: build from the
        // next frame's stored depth instead.
        if made {
            return;
        }
        // A pyramid per frame size; a new frame of the same size is a new depth texture.
        if self.hiz.as_ref().is_none_or(|h| h.frame != size || !h.reads(&depth)) {
            self.hiz_generation += 1;
            match allocated(device, || hiz::Hiz::new(device, kernel, &depth, size, self.hiz_generation)) {
                Ok(hiz) => self.hiz = Some(hiz),
                Err(e) => {
                    log::warn!("hidden placements are drawn while the view moves: the GPU refused the depth pyramid: {e}");
                    self.hiz = None;
                    self.hiz_failed = true;
                    return;
                }
            }
        }
        let reversed = self.target.reversed_depth();
        // The matrix the frame was drawn with, not the one before the turn: the cull passes this
        // view to the shader as `prev_vp` and converts each corner's depth with the same
        // reversed-depth flag the pyramid stored its depths with. The plain `view_proj` here put
        // the two the other way round on a reversed depth buffer (every frame drawn on Metal),
        // and `hidden` compared a turned depth with an unturned one: placements in the near half
        // of the depth range were left out, and the set oscillated as the pyramid changed.
        let drawn_with = gpu_view_proj_turned(cb.view_proj, cb.turned_depth, reversed);
        if let Some(h) = self.hiz.as_mut() {
            h.build(queue, kernel, encoder, drawn_with, reversed, self.frames);
        }
        self.hiz_slot = self.pic_slot;
    }

    /// The frame of its own this one is drawn into, made ready and cleared, if it needs one:
    /// supersampled (`cb.ssaa` times the viewport's pixels each way, within the device's texture
    /// limit and the memory budget), for the see-through surfaces' order-independent transparency,
    /// or for a window pass of another kind ([`Self::window_differs`]). Its size in pixels.
    /// `None` when the frame is drawn straight into the window's pass: it needs no frame of its
    /// own, gains too little from supersampling to be worth one, or the device refused it.
    ///
    /// Made before the cull, which must know whether the frame has one of its own: a frame drawn
    /// straight into the window's pass leaves nothing out ([`hiz`]).
    fn own_frame(&mut self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, cb: &Frame, see_through: bool) -> Option<[u32; 2]> {
        // Supersampled when asked (and worth it); else, for order-independent transparency, at
        // the viewport's own size.
        let max = self.max_texture.max(1);
        let own = || {
            let [w, h] = cb.size_px;
            (w >= 1.0 && h >= 1.0).then(|| [(w.round() as u32).clamp(1, max), (h.round() as u32).clamp(1, max)])
        };
        // See-through surfaces (order-independent transparency) and a window pass of another kind
        // (samples, depth) need a frame of their own, even at the viewport's own size.
        let needs_own = see_through || self.pic.isolated || self.window_differs() || self.pic.product_highlights;
        let samples = self.target.samples;
        let mut drawn = None;
        for _ in 0..FRAME_TRIES {
            let budget = self.frame_budget;
            let scaled = if cb.ssaa != 1.0 { supersampled_within(cb.size_px, cb.ssaa, self.max_texture, samples, budget) } else { None };
            // After refused frames, one of the viewport's own size may not fit either: it is drawn
            // smaller and filtered up.
            let frame = scaled.map(|s| (s, true)).or_else(|| {
                needs_own.then(own).flatten().map(|s| {
                    let fitted = fitted_size(s, samples, budget);
                    (fitted, fitted != s)
                })
            });
            let Some((size, filtered)) = frame else {
                self.pic.ss = None;
                return None;
            };
            if self.pic.ss.as_ref().is_some_and(|ss| ss.size == size) {
                drawn = Some((size, filtered));
                break;
            }
            // The old frame goes before the new one is asked for.
            self.pic.ss = None;
            match allocated(device, || self.supersampled(device, size)) {
                Ok(ss) => {
                    let _cleared = clear_resolve_targets(encoder, ss.resolve.as_ref());
                    #[cfg(test)]
                    {
                        self.resolve_clears += _cleared;
                    }
                    self.pic.ss = Some(ss);
                    drawn = Some((size, filtered));
                    break;
                }
                Err(e) => {
                    let before = self.frame_budget;
                    self.refused(size, &e);
                    // Already at the least budget: no smaller frame to ask for.
                    if self.frame_budget == before {
                        break;
                    }
                }
            }
        }
        let (size, filtered) = drawn?;
        self.pic.ss_scaled = filtered;
        if see_through && self.pic.oit_targets.as_ref().is_none_or(|t| t.size != size) {
            self.pic.oit_targets = None;
            match self.oit.as_ref().map(|p| allocated(device, || p.targets(device, size, samples))) {
                Some(Ok(targets)) => {
                    let _cleared = clear_resolve_targets(encoder, targets.resolves());
                    #[cfg(test)]
                    {
                        self.resolve_clears += _cleared;
                    }
                    self.pic.oit_targets = Some(targets);
                }
                Some(Err(e)) => {
                    log::warn!("see-through surfaces are sorted: the GPU refused their {} × {} targets: {e}", size[0], size[1]);
                    self.oit = None;
                    self.lowered = true;
                }
                None => {}
            }
        }
        self.pic.ss.as_ref()?;
        Some(size)
    }

    /// Select the depth bias for the actual offscreen raster, including a fitted frame.
    fn select_slope_bias(&mut self, device: &wgpu::Device, scale: slope_bias::Scale) {
        let mut pipelines = vec![
            &mut self.tri,
            &mut self.tri_planned,
            &mut self.tri_instanced,
            &mut self.tri_instanced_flat,
            &mut self.tri_hl,
            &mut self.tri_hl_hover,
            &mut self.tri_hl_selected,
            &mut self.tri_hl_hover_built,
            &mut self.tri_hl_hover_instanced,
            &mut self.tri_hl_hover_instanced_flat,
            &mut self.tri_hl_selected_built,
            &mut self.tri_hl_instanced,
            &mut self.tri_hl_instanced_flat,
            &mut self.tri_hl_planned,
            &mut self.pbr,
            &mut self.pbr_palette,
            &mut self.pbr_instanced,
            &mut self.faded,
            &mut self.glass_far,
            &mut self.glass_near,
            &mut self.ghost,
            &mut self.ground_shadow,
            &mut self.ground_shadow_image,
            &mut self.ground_ao,
            &mut self.preview_over,
            &mut self.line_depth,
            &mut self.glass_far_instanced.0,
            &mut self.glass_far_instanced.1,
            &mut self.glass_near_instanced.0,
            &mut self.glass_near_instanced.1,
            &mut self.trans_instanced.0,
            &mut self.trans_instanced.1,
        ];
        pipelines.extend(&mut self.tri_whole);
        for cut in [&mut self.tri_cut, &mut self.tri_cut_planned, &mut self.tri_cut_instanced, &mut self.tri_cut_instanced_flat].into_iter().flatten()
        {
            pipelines.push(&mut cut.rest);
        }
        if let Some(edges) = &mut self.edge_pipes {
            pipelines.push(&mut edges.depth);
        }
        if let Some(oit) = &mut self.oit {
            pipelines.extend([&mut oit.built, &mut oit.planned, &mut oit.instanced, &mut oit.instanced_flat]);
        }
        if let Some(depth) = &mut self.product_depth {
            pipelines.extend(depth.slope_pipelines());
        }
        self.slope_bias.select(device, &mut pipelines, scale);
    }

    fn draw_own_frame(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        cb: &Frame,
        size: [u32; 2],
        see_through: bool,
    ) {
        let scale = slope_bias::Scale::for_raster(device.adapter_info().backend, cb.size_px, size);
        if scale == slope_bias::Scale::ONE {
            self.draw_own_frame_inner(encoder, cb, size, see_through);
            return;
        }
        self.select_slope_bias(device, scale);
        // The cap computes the same depth slope with fragment derivatives. Its uniform still
        // carries the logical viewport size for line expansion and section hatching.
        let slope = (FACE_SLOPE * self.slope_gain * scale.factor()).to_le_bytes();
        queue.write_buffer(&self.uniform, DEPTH_SLOPE_OFFSET, &slope);
        if self.pic.moving_on {
            queue.write_buffer(&self.moving_uniform, DEPTH_SLOPE_OFFSET, &slope);
        }
        self.draw_own_frame_inner(encoder, cb, size, see_through);
        // A subsequent direct draw, including the fallback after an allocation refusal, uses
        // the original hardware pipelines. Offscreen commands retain their selected pipelines.
        self.select_slope_bias(device, slope_bias::Scale::ONE);
    }

    /// Draw `cb` into the frame [`Renderer::own_frame`] made, of `size` pixels: the model with its
    /// see-through surfaces (order-independent transparency, where the device takes it), and what
    /// is drawn over them.
    fn draw_own_frame_inner(&mut self, encoder: &mut wgpu::CommandEncoder, cb: &Frame, size: [u32; 2], see_through: bool) {
        let Some(ss) = &self.pic.ss else { return };
        let depth_format = self.target.depth;
        let stencil = depth_format.is_some_and(|f| f.has_stencil_aspect());
        // The depth is kept for the passes after the first when there are see-through surfaces.
        // And for the depth pyramid built from it ([`hiz`]).
        let keep = if see_through || self.hiz_kernel.is_some() { wgpu::StoreOp::Store } else { wgpu::StoreOp::Discard };
        let pass = |encoder: &mut wgpu::CommandEncoder, first: bool| {
            let load = |clear| if first { wgpu::LoadOp::Clear(clear) } else { wgpu::LoadOp::Load };
            encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("sc_ssaa"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &ss.color,
                        depth_slice: None,
                        resolve_target: ss.resolve.as_ref(),
                        ops: wgpu::Operations { load: load(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                    })],
                    depth_stencil_attachment: ss.depth.as_ref().map(|view| wgpu::RenderPassDepthStencilAttachment {
                        view,
                        depth_ops: Some(wgpu::Operations { load: load_depth(first, far_depth(self.target.reversed_depth())), store: keep }),
                        stencil_ops: stencil.then_some(wgpu::Operations { load: load_depth(first, 0), store: keep }),
                    }),
                    timestamp_writes: self.timer.as_ref().and_then(|t| t.writes(if first { "sc_ssaa" } else { "sc_ssaa_over" })),
                    occlusion_query_set: None,
                    multiview_mask: None,
                })
                .forget_lifetime()
        };
        let tally = Tally::default();
        let (Some(p), Some(t), true) = (&self.oit, &self.pic.oit_targets, see_through) else {
            let mut first = pass(encoder, true);
            first.set_viewport(0.0, 0.0, size[0] as f32, size[1] as f32, 0.0, 1.0);
            if self.pic.product_highlights {
                self.draw_product_highlights(&mut first, &tally);
            } else {
                self.draw(cb, &mut first, Phase::All, &tally);
            }
            drop(first);
            self.pic.ss_stats = tally.stats();
            return;
        };
        {
            let mut first = pass(encoder, true);
            first.set_viewport(0.0, 0.0, size[0] as f32, size[1] as f32, 0.0, 1.0);
            self.draw(cb, &mut first, Phase::BeforeSeeThrough, &tally);
        }
        let timer = self.timer.as_ref();
        p.accumulate(encoder, t, ss.depth.as_ref(), stencil, timer.and_then(|t| t.writes("sc_oit")), |pass| {
            self.draw_see_through(cb, pass, p, &tally)
        });
        p.composite(encoder, t, &ss.color, ss.resolve.as_ref(), timer.and_then(|t| t.writes("sc_oit_composite")));
        tally.call();
        {
            let mut over = pass(encoder, false);
            over.set_viewport(0.0, 0.0, size[0] as f32, size[1] as f32, 0.0, 1.0);
            self.draw(cb, &mut over, Phase::AfterSeeThrough, &tally);
        }
        self.pic.ss_stats = tally.stats();
    }

    /// [`Renderer::own_frame`] and [`Renderer::draw_own_frame`] in one go: `false` when the frame
    /// cannot be drawn into one of its own (too small a gain, a zero-sized viewport, a refusal),
    /// and is drawn as usual.
    fn supersample(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, cb: &Frame, see_through: bool) -> bool {
        let Some(size) = self.own_frame(device, encoder, cb, see_through) else { return false };
        self.draw_own_frame(device, queue, encoder, cb, size, see_through);
        true
    }

    /// The device refused a frame of `size` pixels (out of video memory, #7296): the next one
    /// asked for takes at most half its memory.
    fn refused(&mut self, size: [u32; 2], e: &wgpu::Error) {
        self.frame_budget = (self.frame_budget.min(frame_bytes(size, self.target.samples)) / 2).max(MIN_FRAME_BUDGET);
        self.lowered = true;
        log::warn!("the view is drawn at a lower resolution: the GPU refused a {} × {} frame: {e}", size[0], size[1]);
    }

    /// Textures for a supersampled frame of `size` pixels.
    fn supersampled(&self, device: &wgpu::Device, size: [u32; 2]) -> Supersampled {
        let t = self.target;
        let texture = |label: &str, format: wgpu::TextureFormat, samples: u32, usage: wgpu::TextureUsages| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: samples,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        let samples = t.samples.max(1);
        let sampled = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let (color, resolve) = if samples > 1 {
            (texture("sc_ssaa_ms", t.format, samples, wgpu::TextureUsages::RENDER_ATTACHMENT), Some(texture("sc_ssaa", t.format, 1, sampled)))
        } else {
            (texture("sc_ssaa", t.format, 1, sampled), None)
        };
        // Its depth is read too, for the depth pyramid ([`hiz`]): through a view of its depth aspect.
        let depth_texture = t.depth.map(|f| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("sc_ssaa_depth"),
                size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: samples,
                dimension: wgpu::TextureDimension::D2,
                format: f,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
        });
        let depth = depth_texture.as_ref().map(|d| d.create_view(&Default::default()));
        let depth_read = depth_texture
            .as_ref()
            .map(|d| d.create_view(&wgpu::TextureViewDescriptor { aspect: wgpu::TextureAspect::DepthOnly, ..Default::default() }));
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sc_ssaa"),
            layout: &self.ss_bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(resolve.as_ref().unwrap_or(&color)) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            ],
        });
        Supersampled { size, color, resolve, depth, depth_read, bind }
    }
}

/// Clear new textures that only a multisample resolve writes (the frame's resolved colour, the
/// see-through surfaces' resolved sums), once, before their first resolve; how many it cleared.
/// Direct3D 12 requires a render target placed in reused memory to be cleared, discarded or
/// copied over before anything else uses it. A resolve is none of these, but wgpu counts it as
/// the texture's first write and never clears it. Some AMD Radeon drivers then kept that memory's
/// old compression state, and the multisampled scene showed as nothing at all (no grid, origin
/// planes or bodies), a flat colour or speckles (#6828, #7157, #6613, #7052). At 1x the scene is
/// drawn into a texture its own pass clears, which is why 1x anti-aliasing showed it. Headless
/// pictures (`ui.render`, the MCP screenshot, thumbnails) resolve into a new texture each time
/// and clear it here too ([`crate::capture`], #10140).
pub(crate) fn clear_resolve_targets<'a>(encoder: &mut wgpu::CommandEncoder, views: impl IntoIterator<Item = &'a wgpu::TextureView>) -> u32 {
    let mut cleared = 0;
    for view in views {
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sc_resolve_clear"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
            })],
            ..Default::default()
        });
        cleared += 1;
    }
    cleared
}

/// Which part of a frame [`Renderer::draw`] draws.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    /// All of it, the model's see-through surfaces sorted.
    All,
    /// Up to the model's see-through surfaces, which order-independent transparency draws.
    BeforeSeeThrough,
    /// What is drawn over them (sketch fills, highlights, X-ray, overlays).
    AfterSeeThrough,
}

/// A depth (or stencil) attachment's load: cleared to `clear` for the first pass, else kept.
fn load_depth<T>(first: bool, clear: T) -> wgpu::LoadOp<T> {
    if first { wgpu::LoadOp::Clear(clear) } else { wgpu::LoadOp::Load }
}

/// A section's planes (normal, d) as [`Frame::clip`]: the first [`MAX_SECTION_PLANES`], the
/// rest of the slots unused.
pub fn clip_planes(planes: &[(Vec3, f64)]) -> [[f32; 4]; MAX_SECTION_PLANES] {
    let mut clip = [[0.0; 4]; MAX_SECTION_PLANES];
    for (slot, (n, d)) in clip.iter_mut().zip(planes) {
        *slot = [n.x as f32, n.y as f32, n.z as f32, *d as f32];
    }
    clip
}

/// A section's planes' hatches as [`Frame::clip_hatch`], beside [`clip_planes`].
pub fn clip_hatches(hatch: &[usize]) -> [usize; MAX_SECTION_PLANES] {
    let mut out = [0; MAX_SECTION_PLANES];
    for (slot, h) in out.iter_mut().zip(hatch) {
        *slot = *h;
    }
    out
}

/// Viewport pixels per drawn pixel, for a viewport of `size` drawn into a frame of its own of `own`
/// pixels ([`Renderer::own_frame`]): below 1 where that is larger, above 1 where it is smaller, and
/// 1 where there is none and it is drawn straight into the window's pass.
fn screen_scale(size: [f32; 2], own: Option<[u32; 2]>) -> f32 {
    match own {
        Some([w, _]) if w >= 1 && w != size[0].round() as u32 => size[0] / w as f32,
        _ => 1.0,
    }
}

/// Uniform bytes for a frame.
pub fn uniform_bytes(cb: &Frame, w: f32, h: f32, linear: bool, reversed: bool, slope_gain: f32) -> Vec<u8> {
    uniform_bytes_placing(cb, w, h, linear, reversed, slope_gain, IDENTITY, 1.0)
}

/// Uniform bytes for the frame's moving layer: its scene drawn moved by `model`.
fn uniform_bytes_moved(cb: &Frame, linear: bool, reversed: bool, slope_gain: f32, model: [[f32; 4]; 4], screen_scale: f32) -> Vec<u8> {
    uniform_bytes_placing(cb, cb.size_px[0], cb.size_px[1], linear, reversed, slope_gain, model, screen_scale)
}

/// The world direction `d` in the frame a rigid `model` moves from (its rotation turned back).
fn local_direction(model: &[[f32; 4]; 4], d: [f32; 3]) -> [f32; 3] {
    let column = |c: usize| model.get(c).map_or(0.0, |col| col[0] * d[0] + col[1] * d[1] + col[2] * d[2]);
    [column(0), column(1), column(2)]
}

#[allow(clippy::too_many_arguments)]
fn uniform_bytes_placing(
    cb: &Frame,
    w: f32,
    h: f32,
    linear: bool,
    reversed: bool,
    slope_gain: f32,
    model: [[f32; 4]; 4],
    screen_scale: f32,
) -> Vec<u8> {
    let gpu_vp = gpu_view_proj_turned(cb.view_proj, cb.turned_depth, reversed);
    let mut v: Vec<f32> = gpu_vp.iter().flatten().copied().collect();
    v.extend([cb.back[0], cb.back[1], cb.back[2], if linear { 1.0 } else { 0.0 }]);
    // The third: one past the last motion slot that moves (0: none does), and `depth`'s fourth
    // the first: the vertex stages read the motion table only for a body's slot between them.
    let [first_moved, past_moved] = cb.motions.range();
    v.extend([w.max(1.0), h.max(1.0), past_moved, if cb.outline { 1.0 } else { 0.0 }]);
    v.extend(cb.clip.iter().flatten());
    v.extend(cb.cap);
    v.extend(cb.analysis);
    match &cb.access {
        Some(a) => {
            v.extend(a.u);
            v.extend(a.v);
        }
        None => v.extend([0.0; 8]),
    }
    v.extend(cb.eye);
    v.extend([cb.ao_radius, cb.ao_samples.clamp(1, AO_SAMPLES) as f32, screen_scale, 0.0]);
    v.extend(cb.analysis_colors);
    v.extend([if reversed { 1.0 } else { 0.0 }, FACE_STEPS as f32, FACE_SLOPE * slope_gain, first_moved]);
    v.extend(model.iter().flatten());
    v.extend([cb.hover_tint[0], cb.hover_tint[1], cb.hover_tint[2], 0.0]);
    // The fourth: 1 when every shown body is selected, so the solid shaders take the selection
    // colour as the body's own (`u.sel.w`), with no per-body geometry.
    v.extend([cb.selection_tint[0], cb.selection_tint[1], cb.selection_tint[2], if cb.selection_all { 1.0 } else { 0.0 }]);
    for [r, g, b] in cb.hatch {
        v.extend([r, g, b, 1.0]);
    }
    v.extend([
        if cb.product_lights.is_some() { 1.0 } else { 0.0 },
        cb.product_lights.as_ref().map_or(0, |lights| lights.len().min(21)) as f32,
        0.0,
        0.0,
    ]);
    for index in 0..21 {
        let light = cb.product_lights.as_ref().and_then(|lights| lights.get(index)).copied().unwrap_or([0.0; 16]);
        v.extend(light.map(|value| if value.is_finite() { value } else { 0.0 }));
    }
    // The view-projection's inverse, to find a pixel's point in the world from its depth
    // (`fs_ao_term_screen`).
    v.extend(inverse(gpu_vp).iter().flatten());
    let vp = solidcraft_viewport::Mat4(cb.view_proj.map(|c| c.map(f64::from)));
    for (c, hatch) in cb.clip.iter().zip(cb.clip_hatch) {
        let n = Vec3::new(f64::from(c[0]), f64::from(c[1]), f64::from(c[2]));
        let [x, y] = solidcraft_viewport::section_hatch(&vp, n, hatch, f64::from(w.max(1.0)), f64::from(h.max(1.0)));
        v.extend([x as f32, y as f32, 0.0, 0.0]);
    }
    v.extend(cb.sky.map(|value| if value.is_finite() { value } else { 0.0 }));
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// The inverse of a 4 × 4 matrix (by columns), worked out in `f64`; zero where it has none.
fn inverse(m: [[f32; 4]; 4]) -> [[f32; 4]; 4] {
    // A matrix's columns read as rows are its transpose, whose inverse read back as rows is the
    // inverse's columns: rows or columns, the same steps give the answer laid out as given.
    let mut a: [[f64; 8]; 4] = std::array::from_fn(|r| {
        std::array::from_fn(|c| {
            if c < 4 {
                f64::from(m[r][c])
            } else if c - 4 == r {
                1.0
            } else {
                0.0
            }
        })
    });
    for col in 0..4 {
        let Some(pivot) = (col..4).max_by(|&x, &y| a[x][col].abs().total_cmp(&a[y][col].abs())) else { return [[0.0; 4]; 4] };
        if !a[pivot][col].is_normal() {
            return [[0.0; 4]; 4];
        }
        a.swap(col, pivot);
        let p = a[col][col];
        a[col].iter_mut().for_each(|x| *x /= p);
        let row = a[col];
        for (_, other) in a.iter_mut().enumerate().filter(|(r, _)| *r != col) {
            let f = other[col];
            other.iter_mut().zip(row).for_each(|(x, y)| *x -= f * y);
        }
    }
    std::array::from_fn(|r| std::array::from_fn(|c| a[r][c + 4] as f32))
}

/// The shader's analysis colours (`ana_c`: draft positive, between, negative; reachable,
/// blocked; curvature flat, middle, tight; thickness clip below-min, above-max; alpha 1) and
/// flags (`ana_f.x`: 1 to stripe the bad faces).
pub fn analysis_colors(c: &solidcraft_color::AnalysisColors) -> [f32; 44] {
    let mut v = [0.0; 44];
    let colors = c.draft.iter().chain(&c.access).chain(&c.curvature).chain(&c.thickness_clip).flat_map(|rgb| [rgb[0], rgb[1], rgb[2], 1.0]);
    for (slot, x) in v.iter_mut().zip(colors) {
        *slot = x;
    }
    v[40] = if c.hatch { 1.0 } else { 0.0 };
    v
}

#[cfg(test)]
mod tests {
    /// The (colour, slot) -> index lookups of a fixed pseudo-random stream: the new hasher must
    /// intern exactly what the standard one does. Also the timing the PR quotes
    /// (`cargo test -p solidcraft-viewport-gpu --release palette_hasher -- --nocapture --ignored`).
    fn stream() -> Vec<([u8; 4], u32)> {
        let mut x = 0x2545_f491_4f6c_dd1du64;
        (0..400_000)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                let c = (x % 600) as u32;
                ([(c * 7) as u8, ((c * 13) >> 2) as u8, (c % 251) as u8, 255], (x >> 40) as u32 % 3)
            })
            .collect()
    }

    #[test]
    fn palette_lookup_interns_the_same_entries_as_the_standard_hasher() {
        use super::*;
        let mut reference: std::collections::HashMap<([u8; 4], u32), u32> = Default::default();
        let mut entries: Vec<[u8; 4]> = Vec::new();
        let mut palette = Palette::default();
        for (rgba, slot) in stream() {
            let want = *reference.entry((rgba, slot)).or_insert_with(|| {
                entries.push(rgba);
                entries.len() as u32 - 1
            });
            assert_eq!(palette.intern_moved(rgba, slot).0, want);
        }
        assert_eq!(palette.entries(), entries.as_slice());
    }

    /// A palette at its cap gives no entry of its own: the colour is drawn with the entry it
    /// already has, and no other entry's finish is written.
    #[test]
    fn a_full_palette_gives_no_entry_of_its_own() {
        use super::*;
        let mut palette = Palette::with_stable(vec![[10, 20, 30, 255]]);
        // The finish entry 0 already has: the face's own finish is another one.
        let held = Material { base: [0.1, 0.1, 0.1], metallic: 0.0, roughness: 0.5, ior: 1.5, pbr: true, ..Material::default() };
        let finish = Material { base: [0.2, 0.3, 0.4], metallic: 1.0, roughness: 0.1, ior: 1.5, pbr: true, ..Material::default() };
        palette.set_material(PaletteIndex(0), held);
        let before = palette.materials()[0];
        assert_ne!(before, finish, "the test writes another finish");
        // Every entry is taken: the palette is at its cap.
        palette.entries = vec![[0, 0, 0, 255]; MAX_PALETTE];
        let rgba = [200, 100, 50, 255];
        // What the capture does with a colour and a finish.
        let got = palette.own_entry(rgba);
        if let Some(i) = got {
            palette.set_material(i, finish);
        }
        assert!(got.is_none(), "a full palette gives no entry of its own");
        assert_eq!(palette.len(), MAX_PALETTE, "the palette did not grow");
        assert_eq!(palette.materials()[0], before, "entry 0 keeps the finish it had");
    }

    #[test]
    #[ignore = "timing"]
    fn palette_hasher_timing() {
        use super::*;
        let keys = stream();
        let mut std_map: std::collections::HashMap<([u8; 4], u32), u32> = Default::default();
        let mut fast: std::collections::HashMap<([u8; 4], u32), u32, std::hash::BuildHasherDefault<PaletteHasher>> = Default::default();
        for (i, k) in keys.iter().enumerate() {
            std_map.insert(*k, i as u32);
            fast.insert(*k, i as u32);
        }
        for _ in 0..3 {
            let t = std::time::Instant::now();
            let mut sum = 0u64;
            for _ in 0..20 {
                for k in &keys {
                    sum += u64::from(*std_map.get(k).unwrap_or(&0));
                }
            }
            let a = t.elapsed();
            let t = std::time::Instant::now();
            let mut sum2 = 0u64;
            for _ in 0..20 {
                for k in &keys {
                    sum2 += u64::from(*fast.get(k).unwrap_or(&0));
                }
            }
            let b = t.elapsed();
            assert_eq!(sum, sum2);
            println!("lookups: {} ; siphash {:?} ; palette hasher {:?}", keys.len() * 20, a, b);
        }
    }

    /// A whole-body hover names its placement by the scene's mesh index, not the draw's: a scene
    /// whose empty meshes have no draw still finds the right one, and a placement that does not
    /// resolve (no such mesh, a row past its placements, a see-through draw) lights nothing
    /// rather than another body.
    #[test]
    fn a_hovered_placement_is_found_by_its_scene_mesh() {
        use super::{InstanceLook, hover_row};
        // Mesh 1 was empty: the draws hold meshes 0, 2 and 3.
        let draws = [(0, InstanceLook::Opaque, 3), (2, InstanceLook::Opaque, 2), (3, InstanceLook::Faded, 4)];
        assert_eq!(hover_row(draws, (2, 1)), Some((1, 1)), "mesh 2 is the second draw");
        assert_eq!(hover_row(draws, (0, 2)), Some((0, 2)));
        assert_eq!(hover_row(draws, (1, 0)), None, "no draw holds an empty mesh");
        assert_eq!(hover_row(draws, (2, 2)), None, "a row past the placements");
        assert_eq!(hover_row(draws, (3, 0)), None, "a see-through draw is not lit in place");
    }

    #[test]
    fn retaining_live_picture_slots_releases_closed_active_and_parked_uploads() {
        use super::*;
        let (_, device, _) = match crate::open_headless(crate::test_env::policy()) {
            Ok(opened) => opened,
            Err(error) if crate::test_env::skip_unless_required(crate::test_env::required(), &error) => return,
            Err(error) => panic!("required GPU unavailable: {error}"),
        };
        let target = GpuTarget { format: wgpu::TextureFormat::Rgba8Unorm, depth: None, samples: 1, tess: false, oit: false, edges: false };
        let mut renderer = Renderer::new(&device, target, None);
        renderer.product.key = Some(90);
        for slot in [11, 22, 33] {
            renderer.activate(slot);
            renderer.pic.model.key = Some(slot);
            renderer.pic.ss_key = Some(slot + 100);
        }
        renderer.retain_views(&[0, 22]);
        assert_eq!(renderer.pic_slot, 0);
        assert!(renderer.picture(11).is_none() && renderer.picture(33).is_none());
        assert_eq!(renderer.picture(22).unwrap().model.key, Some(22));
        assert_eq!(renderer.picture(22).unwrap().ss_key, Some(122));
        assert_eq!(renderer.product.key, Some(90), "shared product uploads are not per-view pictures");
        renderer.activate(22);
        renderer.retain_views(&[0, 22]);
        assert_eq!(renderer.pic.model.key, Some(22), "a live active picture retains its consumed upload");
        renderer.retain_views(&[]);
        assert_eq!(renderer.pic_slot, 0);
        assert!(renderer.pic.model.key.is_none() && renderer.pic.ss_key.is_none() && renderer.parked.is_empty());
        assert_eq!(renderer.product.key, Some(90));
    }

    #[test]
    fn screen_scale_follows_the_frame_that_was_made() {
        use super::screen_scale;
        assert_eq!(screen_scale([64.0, 64.0], Some([128, 128])), 0.5);
        // A refused frame asked for again at a smaller size.
        assert_eq!(screen_scale([64.0, 64.0], Some([96, 96])), 64.0 / 96.0);
        // No frame of its own: drawn straight into the window's pass.
        assert_eq!(screen_scale([64.0, 64.0], None), 1.0);
        assert_eq!(screen_scale([64.4, 64.0], Some([64, 64])), 1.0);
    }

    /// The device refuses a block's index buffer (past its buffer size limit, standing in for a
    /// GPU out of memory): the scene is not swapped in, the previous picture stays, and the scene
    /// is kept for a retry (#4791).
    #[test]
    fn refused_scene_upload_keeps_the_previous_picture_and_retries() {
        use super::*;
        // An adapter of its own, not the shared device's: on OpenGL the devices of one adapter share
        // its EGL context, and this one beside the shared device left the other tests' pictures
        // blank (#10232).
        let Some((adapter, _)) = crate::select::pick(crate::test_env::policy()) else { return };
        // Above the renderer's own buffers (its viewport uniform is 2080 bytes), below the index buffer refused.
        let limits = wgpu::Limits { max_buffer_size: 3072, ..wgpu::Limits::downlevel_defaults() };
        let Ok((device, queue)) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor { required_limits: limits, ..Default::default() }))
        else {
            return;
        };
        let block = |runs: usize| SceneBlock {
            key: 7,
            bytes: Arc::new(BlockBytes { vertices: Arc::new(vec![0; 3 * TRI_SIZE]), opaque: Arc::new(vec![0..1; runs]), ..BlockBytes::default() }),
        };
        let scene = |block: &SceneBlock| GpuScene {
            blocks: vec![block.clone()],
            palette: Arc::new(Palette::with_stable(vec![if block.bytes.opaque.len() == 1024 { [9, 9, 9, 255] } else { [1, 2, 3, 255] }])),
            ..GpuScene::default()
        };
        // The first texel of the palette texture, as the GPU holds it.
        let first_texel = |batches: &Batches| -> [u8; 4] {
            let texture = &batches.palette.as_ref().unwrap().texture;
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("test palette read"),
                size: u64::from(PALETTE_TEXEL),
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let mut encoder = device.create_command_encoder(&Default::default());
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo { texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: None, rows_per_image: None },
                },
                wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
            );
            queue.submit([encoder.finish()]);
            buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
            device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            let mapped = buffer.slice(..).get_mapped_range().unwrap();
            [mapped[0], mapped[1], mapped[2], mapped[3]]
        };
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let r = Renderer::new(&device, GpuTarget { format, depth: None, samples: 1, tess: false, oit: false, edges: false }, None);
        let mut batches = Batches::default();
        let previous = block(1);
        let slot: SceneSlot = Arc::new(Mutex::new(Some(scene(&previous))));
        batches.take(&device, &queue, &r.uniform, &r.uniform_bgl, 1, &slot, None, false).unwrap();
        assert_eq!(batches.key, Some(1));
        // So many runs need an index buffer, and its 4 KiB is over the 3 KiB limit.
        let refused = block(1024);
        *slot.lock().unwrap() = Some(scene(&refused));
        for _ in 0..2 {
            assert!(batches.take(&device, &queue, &r.uniform, &r.uniform_bgl, 2, &slot, None, false).is_err());
            assert_eq!(batches.key, Some(1), "the previous picture stays");
            assert!(Arc::ptr_eq(&batches.blocks[&7].bytes, &previous.bytes));
            assert_eq!(first_texel(&batches), [1, 2, 3, 255], "the refused scene's colours are not written over the picture's");
            let pending = slot.lock().unwrap();
            assert!(Arc::ptr_eq(&pending.as_ref().unwrap().blocks[0].bytes, &refused.bytes), "kept for a retry");
        }
        // A newer scene published meanwhile is not overwritten by the one put back.
        let newer = block(2);
        *slot.lock().unwrap() = Some(scene(&newer));
        batches.take(&device, &queue, &r.uniform, &r.uniform_bgl, 3, &slot, None, false).unwrap();
        assert_eq!(batches.key, Some(3));
        assert!(Arc::ptr_eq(&batches.blocks[&7].bytes, &newer.bytes));
        assert!(slot.lock().unwrap().is_none());
    }

    /// Once a scene upload has been refused, subsequent buffer uploads short-circuit without
    /// calling into the device (no cascading invalid-buffer errors), and `Batches::take` does not
    /// tight-loop retrying the same refused scene key on every repaint frame (#23651).
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn upload_short_circuits_after_refusal_and_skips_same_failed_key() {
        use super::*;
        let Ok((_, device, queue)) = crate::open_headless(crate::test_env::policy()) else {
            eprintln!("skipping: no GPU adapter");
            return;
        };
        let _ = take_upload_failure();
        refused("GPU out of memory".to_string());
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let bad_usage = wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::VERTEX;
        assert!(buffer_init(&device, "sc_short_circuit_init", &[0; 64], bad_usage).is_none());
        assert!(buffer_write(&device, &queue, "sc_short_circuit_write", &[0; 64], bad_usage).is_none());
        assert!(upload_with(&device, "sc_short_circuit_upload", &[0; 288], PBR_SIZE, bad_usage).is_none());
        assert!(upload_write(&device, &queue, "sc_short_circuit_upload_write", &[0; 288], TRI_SIZE).is_none());
        assert!(pollster::block_on(scope.pop()).is_none(), "short-circuited uploads must not call device.create_buffer");
        assert!(optional_buffer_init(&device, "sc_optional_skipped", &[0; 64], wgpu::BufferUsages::INDEX).is_none());
        assert_eq!(take_upload_failure().as_deref(), Some("GPU out of memory"));
        assert!(optional_buffer_init(&device, "sc_optional_refused", &[0; 64], bad_usage).is_none());
        assert!(!upload_refused(), "the fallback runs and later uploads remain usable");

        // Verify `upload_scene` skips trailing buffers and `glass_cpu`, and `Batches::take` does
        // not re-attempt the same failed scene key until a different key arrives.
        let Some((adapter, _)) = crate::select::pick(crate::test_env::policy()) else { return };
        let limits = wgpu::Limits { max_buffer_size: 3072, ..wgpu::Limits::downlevel_defaults() };
        let Ok((small_device, small_queue)) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor { required_limits: limits, ..Default::default() }))
        else {
            return;
        };
        let block = |runs: usize| SceneBlock {
            key: 7,
            bytes: Arc::new(BlockBytes { vertices: Arc::new(vec![0; 3 * TRI_SIZE]), opaque: Arc::new(vec![0..1; runs]), ..BlockBytes::default() }),
        };
        let oversized = GpuScene {
            blocks: vec![block(1024)],
            tris: vec![0; 3 * TRI_SIZE],
            shadow: vec![0; 3 * TRI_SIZE],
            guide_trans: vec![0; 3 * TRI_SIZE],
            glass: vec![0; 3 * TRI_SIZE],
            palette: Arc::new(Palette::with_stable(vec![[9, 9, 9, 255]])),
            ..GpuScene::default()
        };
        let valid = GpuScene { blocks: vec![block(1)], palette: Arc::new(Palette::with_stable(vec![[1, 2, 3, 255]])), ..GpuScene::default() };
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let r = Renderer::new(&small_device, GpuTarget { format, depth: None, samples: 1, tess: false, oit: false, edges: false }, None);

        let _ = take_upload_failure();
        let mut probe = Batches::default();
        probe.upload_scene(&small_device, &small_queue, &r.uniform, &r.uniform_bgl, 2, &oversized, None, false, None, None);
        assert!(upload_refused());
        assert!(probe.tris.is_none(), "trailing sc_tris must be skipped after refusal");
        assert!(probe.shadow.is_none(), "trailing sc_shadow must be skipped after refusal");
        assert!(probe.guide_trans.is_none(), "trailing sc_guide_trans must be skipped after refusal");
        assert!(probe.glass.is_none(), "trailing sc_glass must be skipped after refusal");
        assert!(probe.glass_cpu.is_empty(), "glass_cpu copy must be skipped after refusal");
        assert!(probe.palette.is_none(), "palette update must be skipped after refusal");
        assert!(take_upload_failure().is_some());

        let mut batches = Batches::default();
        let slot: SceneSlot = Arc::new(Mutex::new(Some(valid.clone())));
        batches.take(&small_device, &small_queue, &r.uniform, &r.uniform_bgl, 1, &slot, None, false).unwrap();
        assert_eq!(batches.key, Some(1));

        *slot.lock().unwrap() = Some(oversized);
        let first_err = batches.take(&small_device, &small_queue, &r.uniform, &r.uniform_bgl, 2, &slot, None, false).unwrap_err();
        assert_eq!(batches.key, Some(1));

        // Even if the slot now holds a small valid scene, repeating the exact same refused key
        // must short-circuit without consuming the slot or re-running `upload_scene`.
        *slot.lock().unwrap() = Some(valid);
        let second_err = batches.take(&small_device, &small_queue, &r.uniform, &r.uniform_bgl, 2, &slot, None, false).unwrap_err();
        assert_eq!(second_err, first_err);
        assert_eq!(batches.key, Some(1));
        assert!(slot.lock().unwrap().is_some(), "same failed key must not retry or take from slot");

        // A newer key clears the failure and uploads normally.
        batches.take(&small_device, &small_queue, &r.uniform, &r.uniform_bgl, 3, &slot, None, false).unwrap();
        assert_eq!(batches.key, Some(3));
        assert!(slot.lock().unwrap().is_none());
    }

    /// On an adapter without `INDIRECT_FIRST_INSTANCE`, unchanged `InstancedMesh` buffers stay in
    /// `Batches::instanced_tris` across streaming updates and empty/non-empty hover/selection
    /// lists instead of being wiped and re-uploaded every tick.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn instanced_tris_retained_incrementally_without_indirect_first_instance() {
        use super::*;
        let Some((adapter, _)) = crate::select::pick(crate::test_env::policy()) else {
            eprintln!("skipping: no GPU adapter");
            return;
        };
        let Ok((device, queue)) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::downlevel_defaults(),
            ..Default::default()
        })) else {
            return;
        };
        assert!(!indirect::supported(&device), "test exercises standalone instanced_tris path");
        let make_mesh = |seed: u8| {
            let tris =
                Arc::new(SharedTris { vertices: vec![seed; 3 * SHARED_SIZE], indices: vec![0, 1, 2], flat: false, bounds: [[0.0; 3], [1.0; 3]] });
            InstancedMesh {
                key: u64::from(seed),
                tris,
                levels: Vec::new(),
                instances: vec![0u8; INSTANCE_SIZE],
                look: InstanceLook::Opaque,
                closed: true,
                edges: None,
            }
        };
        let mesh_a = make_mesh(1);
        let mesh_b = make_mesh(2);
        let mesh_bytes = (mesh_a.tris.vertices.len() + mesh_a.tris.indices.len() * 4) as u64;
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let r = Renderer::new(&device, GpuTarget { format, depth: None, samples: 1, tess: false, oit: false, edges: false }, None);
        let mut batches = Batches::default();

        let sc1 = GpuScene { instanced: vec![mesh_a.clone()], ..GpuScene::default() };
        let slot: SceneSlot = Arc::new(Mutex::new(Some(sc1)));
        batches.take(&device, &queue, &r.uniform, &r.uniform_bgl, 1, &slot, None, false).unwrap();
        assert_eq!(batches.instanced_tris.len(), 1, "mesh_a must survive empty hover/selected lists");
        assert_eq!(batches.uploads.geometry, mesh_bytes);

        let sc2 = GpuScene { instanced: vec![mesh_a.clone(), mesh_b.clone()], ..GpuScene::default() };
        *slot.lock().unwrap() = Some(sc2);
        batches.take(&device, &queue, &r.uniform, &r.uniform_bgl, 2, &slot, None, false).unwrap();
        assert_eq!(batches.instanced_tris.len(), 2);
        assert_eq!(batches.uploads.geometry, mesh_bytes, "only newly added mesh_b should upload");

        let sc3 = GpuScene { instanced: vec![mesh_a.clone(), mesh_b.clone()], hover_instanced: vec![mesh_a], ..GpuScene::default() };
        *slot.lock().unwrap() = Some(sc3);
        batches.take(&device, &queue, &r.uniform, &r.uniform_bgl, 3, &slot, None, false).unwrap();
        assert_eq!(batches.instanced_tris.len(), 2);
        assert_eq!(batches.uploads.geometry, 0, "hovering an existing mesh must not re-upload geometry");
    }

    /// A placed box is kept while any of it may be in view, and left out only when it lies
    /// wholly past one side of the view: in an orthographic view and a perspective one, behind
    /// the eye too.
    #[test]
    fn placed_boxes_out_of_view_are_left_out() {
        use super::placed_box_in_view;
        let unit = [[0.0f32, 0.0, 0.0], [1.0, 1.0, 1.0]];
        let at = |x: f32, y: f32, z: f32| [[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, z]];
        // Orthographic: x and y from -10 to 10 on screen, depth z from 0 (near) to 1 (far) over
        // -100..100 (columns).
        let ortho = [[0.1, 0.0, 0.0, 0.0], [0.0, 0.1, 0.0, 0.0], [0.0, 0.0, 0.005, 0.0], [0.0, 0.0, 0.5, 1.0]];
        assert!(placed_box_in_view(&at(0.0, 0.0, 0.0), &unit, &ortho));
        assert!(placed_box_in_view(&at(9.5, 9.5, 0.0), &unit, &ortho), "partly in view");
        for (x, y, z) in [(11.0, 0.0, 0.0), (-12.0, 0.0, 0.0), (0.0, 11.0, 0.0), (0.0, -12.0, 0.0), (0.0, 0.0, -120.0), (0.0, 0.0, 120.0)] {
            assert!(!placed_box_in_view(&at(x, y, z), &unit, &ortho), "{x} {y} {z}");
        }
        // Turned a quarter about z, the box at x 10.5 reaches back into view (x from 9.5).
        let turned = [[0.0, -1.0, 0.0, 10.5], [1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        assert!(placed_box_in_view(&turned, &unit, &ortho));
        // Perspective, looking down -z from the origin (w = -z, 90° field of view, near 1).
        let persp = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, -1.0, -1.0], [0.0, 0.0, -1.0, 0.0]];
        assert!(placed_box_in_view(&at(-0.5, -0.5, -10.0), &unit, &persp));
        assert!(!placed_box_in_view(&at(-0.5, -0.5, 10.0), &unit, &persp), "behind the eye");
        assert!(!placed_box_in_view(&at(30.0, -0.5, -10.0), &unit, &persp), "beside the view");
        assert!(placed_box_in_view(&at(-0.5, -0.5, -20.0), &[[0.0, 0.0, 0.0], [1.0, 1.0, 21.0]], &persp), "from in front of the eye to behind it");
        // A box that is not finite is drawn (never culled by mistake).
        assert!(placed_box_in_view(&at(30.0, 0.0, -10.0), &[[f32::NAN; 3], [1.0; 3]], &persp));
    }

    #[test]
    fn spatial_cell_occlusion_requires_full_coverage_current_camera_and_separated_depth() {
        use super::{cell_occlusion::*, *};
        let screen = [800.0, 600.0];
        let triangle = [[-0.9, -0.9, 0.2], [0.9, -0.9, 0.2], [0.0, 0.9, 0.2]];
        for reversed in [false, true] {
            let occluded = |matrix, bounds| {
                let view = View { vp: gpu_view_proj(matrix, reversed), reversed };
                let face = Face::new(view, triangle, screen).unwrap();
                hidden(&[face], view, &PlacedBox::new(motions::UNMOVED, &bounds, &view.vp), screen)
            };
            let behind = [[-0.1, -0.1, 0.7], [0.1, 0.1, 0.8]];
            assert!(occluded(IDENTITY, behind));
            assert!(!occluded(IDENTITY, [[0.0, 0.0, 0.7], [0.6, 0.6, 0.8]]));
            assert!(!occluded(IDENTITY, [[-0.1, -0.1, 0.1], [0.1, 0.1, 0.8]]));
            assert!(!occluded(IDENTITY, [[-0.1, -0.1, -0.2], [0.1, 0.1, 0.8]]));
            assert!(!occluded(IDENTITY, [[f32::NAN; 3]; 2]));
            let mut side_view = IDENTITY;
            side_view[2][0] = 2.0;
            assert!(!occluded(side_view, behind));
        }
    }

    #[test]
    fn spatial_cells_cover_every_body_and_share_its_motion() {
        let bodies: Vec<_> = (0..128)
            .map(|i| super::BodySpan { vertices: i * 3..i * 3 + 3, bounds: [[i as f32, 1.0, 2.0], [i as f32 + 0.5, 2.0, 3.0]], motion: i % 2 })
            .collect();
        let cells = super::spatial_cells(&bodies);
        let mut seen = Vec::new();
        for cell in cells {
            assert!(cell.members.len() <= 16);
            for i in cell.members {
                let body = &bodies[i];
                assert_eq!(body.motion, cell.motion);
                for axis in 0..3 {
                    assert!(cell.bounds[0][axis] <= body.bounds[0][axis] && cell.bounds[1][axis] >= body.bounds[1][axis]);
                }
                seen.push(i);
            }
        }
        seen.sort_unstable();
        assert_eq!(seen, (0..bodies.len()).collect::<Vec<_>>());
    }

    #[test]
    fn coarse_view_culls_subpixel_cells_only_wholly_in_front_of_the_near_plane() {
        let camera = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let pose = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        let small = [[0.0, 0.0, 0.4], [0.002, 0.002, 0.5]];
        let cell = super::PlacedBox::new(pose, &small, &camera);
        assert!(cell.in_view() && cell.subpixel([640.0, 480.0]));
        assert!(!cell.subpixel([1600.0, 1200.0]));
        let near = [[0.0, 0.0, -0.1], small[1]];
        assert!(!super::PlacedBox::new(pose, &near, &camera).subpixel([640.0, 480.0]));
    }

    /// A placement's pixels per millimetre: in an orthographic view the same anywhere, along the
    /// axis that shows largest (a turned box too); in perspective, larger nearer the eye, and
    /// infinite (drawn in full) with a corner behind it. The level chosen is the coarsest whose
    /// error stays under `LOD_PX` there.
    #[test]
    fn levels_of_detail_follow_the_size_on_screen() {
        use super::{LOD_PX, level_for, placement_scale};
        let unit = [[0.0f32, 0.0, 0.0], [1.0, 1.0, 1.0]];
        let at = |x: f32, y: f32, z: f32| [[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, z]];
        // Orthographic over x, y in -10..10 on a 200 × 200 view: 10 px a millimetre.
        let ortho = [[0.1, 0.0, 0.0, 0.0], [0.0, 0.1, 0.0, 0.0], [0.0, 0.0, 0.005, 0.0], [0.0, 0.0, 0.5, 1.0]];
        let size = [200.0, 200.0];
        assert!((placement_scale(&at(0.0, 0.0, 0.0), &unit, &ortho, size) - 10.0).abs() < 1e-3);
        assert!((placement_scale(&at(5.0, -3.0, 0.0), &unit, &ortho, size) - 10.0).abs() < 1e-3);
        let (c, s) = (0.6f32.cos(), 0.6f32.sin());
        let turned = [[c, -s, 0.0, 0.0], [s, c, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        assert!((placement_scale(&turned, &unit, &ortho, size) - 10.0).abs() < 1e-2);
        // Perspective looking down -z from the origin (w = -z), 90° over 200 px.
        let persp = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, -1.0, -1.0], [0.0, 0.0, -1.0, 0.0]];
        let near = placement_scale(&at(0.0, 0.0, -10.0), &unit, &persp, size);
        let far = placement_scale(&at(0.0, 0.0, -100.0), &unit, &persp, size);
        assert!((near - 100.0 / 9.0).abs() < 0.2, "nearest corner at depth 9: {near}");
        assert!(far < near / 9.0 && far > 0.0, "{far} vs {near}");
        assert!(placement_scale(&at(0.0, 0.0, 0.5), &unit, &persp, size).is_infinite(), "a corner behind the eye");
        assert!(placement_scale(&at(0.0, 0.0, -10.0), &[[f32::NAN; 3], [1.0; 3]], &persp, size).is_infinite());
        // Seen along the part's (1, 1, 1): each axis shows at 0.816 of the view's 10 px/mm, a step
        // across them, in the picture's plane, at the whole 10.
        let diagonal = [
            [std::f32::consts::FRAC_1_SQRT_2, -std::f32::consts::FRAC_1_SQRT_2, 0.0, 0.0],
            [1.0 / 6f32.sqrt(), 1.0 / 6f32.sqrt(), -2.0 / 6f32.sqrt(), 0.0],
            [1.0 / 3f32.sqrt(), 1.0 / 3f32.sqrt(), 1.0 / 3f32.sqrt(), 0.0],
        ];
        let axis = placement_scale(&diagonal, &unit, &ortho, size);
        assert!((axis - 10.0 * (2.0f32 / 3.0).sqrt()).abs() < 1e-2, "{axis}");
        let stretch = super::placement_stretch(&diagonal, &unit, &ortho, size);
        assert!((stretch - 10.0).abs() < 1e-2, "{stretch}");
        assert!((super::placement_stretch(&at(5.0, -3.0, 0.0), &unit, &ortho, size) - 10.0).abs() < 1e-3, "an axis in the picture");
        assert!(super::placement_stretch(&at(0.0, 0.0, 0.5), &unit, &persp, size).is_infinite(), "a corner behind the eye");
        // The coarsest level within LOD_PX: errors 0 (full), 0.05, 0.2, 1.0 mm.
        let errors = [0.0, 0.05, 0.2, 1.0];
        assert_eq!(level_for(&errors, f32::INFINITY), 0);
        assert_eq!(level_for(&errors, 100.0), 0, "5 px for the first level");
        assert_eq!(level_for(&errors, 10.0), 1);
        assert_eq!(level_for(&errors, LOD_PX / 0.2), 2);
        assert_eq!(level_for(&errors, 0.5), 3);
        assert_eq!(level_for(&[0.0], 0.001), 0);
    }

    /// The cull takes each placement's corners through the view once and asks them everything
    /// (in view, pixels per millimetre along the axes and in any direction): the answers are the
    /// very ones taking the corners through the view again for each question gives, bit for bit,
    /// for turned, stretched, near, far, behind-the-eye and not finite placements, in
    /// perspective and orthographic views.
    #[test]
    fn a_placements_corners_go_through_the_view_once_for_every_answer() {
        use super::PlacedBox;
        fn clip(rows: &[[f32; 4]; 3], vp: &[[f32; 4]; 4], p: [f32; 3]) -> [f32; 4] {
            let w = rows.map(|r| r[0] * p[0] + r[1] * p[1] + r[2] * p[2] + r[3]);
            std::array::from_fn(|k| vp[0][k] * w[0] + vp[1][k] * w[1] + vp[2][k] * w[2] + vp[3][k])
        }
        fn corners(b: &[[f32; 3]; 2]) -> [[f32; 3]; 8] {
            let [lo, hi] = b;
            std::array::from_fn(|i| {
                [if i & 1 == 0 { lo[0] } else { hi[0] }, if i & 2 == 0 { lo[1] } else { hi[1] }, if i & 4 == 0 { lo[2] } else { hi[2] }]
            })
        }
        // Each question asked on its own, every corner through the view each time.
        fn in_view(rows: &[[f32; 4]; 3], b: &[[f32; 3]; 2], vp: &[[f32; 4]; 4]) -> bool {
            if !b.iter().flatten().all(|x| x.is_finite()) {
                return true;
            }
            let mut out = [true; 6];
            for p in corners(b) {
                let c = clip(rows, vp, p);
                for (o, x) in out.iter_mut().zip([c[0] > c[3], -c[0] > c[3], c[1] > c[3], -c[1] > c[3], c[2] < 0.0, c[2] > c[3]]) {
                    *o &= x;
                }
            }
            !out.iter().any(|o| *o)
        }
        fn axes(rows: &[[f32; 4]; 3], b: &[[f32; 3]; 2], vp: &[[f32; 4]; 4], size: [f32; 2]) -> Option<[[f32; 2]; 3]> {
            if !b.iter().flatten().all(|x| x.is_finite()) {
                return None;
            }
            let mut nearest = (f32::INFINITY, [0.0; 3]);
            for p in corners(b) {
                let w = clip(rows, vp, p)[3];
                if !(w > 1e-6) {
                    return None;
                }
                if w < nearest.0 {
                    nearest = (w, p);
                }
            }
            let screen = |c: [f32; 4]| [c[0] / c[3] * size[0] * 0.5, c[1] / c[3] * size[1] * 0.5];
            let at = screen(clip(rows, vp, nearest.1));
            let mut out = [[0.0f32; 2]; 3];
            for (k, axis) in out.iter_mut().enumerate() {
                let step = ((b[1][k] - b[0][k]) * 0.01).max(1e-3);
                let mut q = nearest.1;
                q[k] += step;
                let qc = clip(rows, vp, q);
                if !(qc[3] > 1e-6) {
                    return None;
                }
                let s = screen(qc);
                *axis = [(s[0] - at[0]) / step, (s[1] - at[1]) / step];
            }
            Some(out)
        }
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut r = move |lo: f32, hi: f32| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            lo + (hi - lo) * ((seed >> 40) as f32 / (1u64 << 24) as f32)
        };
        let persp = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, -1.0, -1.0], [0.0, 0.0, -1.0, 0.0]];
        let ortho = [[0.1, 0.0, 0.0, 0.0], [0.0, 0.1, 0.0, 0.0], [0.0, 0.0, 0.005, 0.0], [0.0, 0.0, 0.5, 1.0]];
        let size = [1600.0, 1000.0];
        let (mut seen, mut hidden, mut full) = (0, 0, 0);
        for i in 0..4000 {
            let vp = if i % 2 == 0 { &persp } else { &ortho };
            let (a, t) = (r(0.0, 6.3), r(-1.0, 1.0));
            let (c, s) = (a.cos(), a.sin());
            let k = r(0.2, 3.0);
            let rows = [[k * c, -s, t, r(-40.0, 40.0)], [s, k * c, 0.0, r(-40.0, 40.0)], [0.0, t, k, r(-120.0, 5.0)]];
            let lo = [r(-5.0, 5.0), r(-5.0, 5.0), r(-5.0, 5.0)];
            let mut b = [lo, [lo[0] + r(0.0, 9.0), lo[1] + r(0.0, 9.0), lo[2] + r(0.0, 9.0)]];
            if i % 97 == 0 {
                b[1][i % 3] = f32::NAN;
            }
            let placed = PlacedBox::new(rows, &b, vp);
            assert_eq!(placed.in_view(), in_view(&rows, &b, vp), "{rows:?} {b:?}");
            let want = axes(&rows, &b, vp, size);
            assert_eq!(placed.axes(size).map(|a| a.map(|x| x.map(f32::to_bits))), want.map(|a| a.map(|x| x.map(f32::to_bits))));
            seen += usize::from(placed.in_view());
            hidden += usize::from(!placed.in_view());
            full += usize::from(want.is_none());
        }
        assert!(seen > 400 && hidden > 400 && full > 100, "every case met: {seen} {hidden} {full}");
    }

    /// Shared vertices: a flat mesh's by position alone (an STL's facets: one normal per
    /// triangle), a smooth mesh's by position and normal; corners that differ in either stay
    /// apart. The corners come back as they went in, a flat triangle's lit with its own normal.
    #[test]
    fn shared_tris_share_each_vertex_once() {
        use super::{SHARED_SIZE, SharedTris};
        use cad_mesh::Mesh;
        use cad_values::Vec3;
        let p = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 0.0), Vec3::new(0.0, 1.0, 0.0)];
        // Two triangles of a square, each corner its own vertex (as an STL is read).
        let mut flat = Mesh::default();
        for t in [[0, 1, 2], [0, 2, 3]] {
            let base = flat.positions.len() as u32;
            flat.positions.extend(t.map(|i| p[i]));
            flat.normals.extend([Vec3::Z; 3]);
            flat.triangles.push([base, base + 1, base + 2]);
        }
        let shared = SharedTris::new(&flat);
        assert!(shared.flat);
        assert_eq!(shared.vertices.len() / SHARED_SIZE, 4, "the diagonal's ends are shared");
        assert_eq!(shared.indices.len(), 6);
        let corners: Vec<_> = shared.corners().flatten().collect();
        for (k, (q, n)) in corners.iter().enumerate() {
            assert_eq!(*q, flat.positions[k].to_f32());
            assert!((n[2] - 1.0).abs() < 1e-6, "{n:?}");
        }
        // Canonical indexed imports already share vertices. Keep triangle order and lighting
        // and exclude a vertex left unused by a discarded facet, even if it is far away.
        let source = [p[2], Vec3::new(100.0, 100.0, 100.0), p[0], p[3], p[1]];
        let indexed = SharedTris::from_flat_indexed(&source, &[[2, 4, 0], [2, 0, 3]]).unwrap();
        assert!(indexed.flat);
        assert_eq!(indexed.vertices.len() / SHARED_SIZE, 4);
        assert_eq!(indexed.indices, [1, 3, 0, 1, 0, 2]);
        assert_eq!(indexed.bounds, shared.bounds);
        assert_eq!(indexed.corners().flatten().collect::<Vec<_>>(), corners);
        assert!(SharedTris::from_flat_indexed(&source, &[[2, 4, 5]]).is_none());
        // Smooth: the same corners with different normals stay apart.
        let mut smooth = flat.clone();
        smooth.normals = vec![Vec3::Z, Vec3::Z, Vec3::new(0.0, 0.6, 0.8), Vec3::Z, Vec3::X, Vec3::new(0.0, 0.6, 0.8)];
        let shared = SharedTris::new(&smooth);
        assert!(!shared.flat);
        assert_eq!(shared.vertices.len() / SHARED_SIZE, 5, "corner 0 differs in normal only");
        let back: Vec<_> = shared.corners().flatten().map(|(_, n)| n).collect();
        assert_eq!(back, smooth.normals.iter().map(|n| n.to_f32()).collect::<Vec<_>>());
        // Indices past the vertices: the triangle is left out, nothing panics.
        smooth.triangles.push([0, 1, 99]);
        assert_eq!(SharedTris::new(&smooth).indices.len(), 6);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn rejected_geometry_allocation_returns_without_panicking() {
        let Ok((_, device, _)) = crate::open_headless(crate::test_env::policy()) else {
            eprintln!("skipping: no GPU adapter");
            return;
        };
        // Invalid mapping usage provides a deterministic failed allocation without exhausting memory.
        let result =
            super::upload_with(&device, "rejected geometry", &[0; 288], super::PBR_SIZE, wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::VERTEX);
        assert!(result.is_none());
        // The refusal is caught by the upload's own scopes and kept for the scene upload to fail on.
        assert!(super::take_upload_failure().is_some());
    }

    /// Only the FirePro under Metal skips GPU evaluation; the same card under another backend
    /// and other Metal GPUs keep it.
    #[test]
    fn firepro_under_metal_builds_bodies_on_the_cpu() {
        assert!(super::hangs_on_gpu_tessellation(wgpu::Backend::Metal, "AMD FirePro D500"));
        assert!(super::hangs_on_gpu_tessellation(wgpu::Backend::Metal, "AMD FirePro D700"));
        assert!(!super::hangs_on_gpu_tessellation(wgpu::Backend::Metal, "Apple M2"));
        assert!(!super::hangs_on_gpu_tessellation(wgpu::Backend::Metal, "AMD Radeon Pro 560X"));
        assert!(!super::hangs_on_gpu_tessellation(wgpu::Backend::Vulkan, "AMD FirePro W5100"));
    }

    /// The plan evaluation compiled beside the window reaches the renderer once it is ready; one
    /// that does not compile never does, and bodies stay built on the CPU (#4860).
    #[test]
    fn a_renderer_takes_the_plan_evaluation_once_it_has_compiled() {
        let Ok((adapter, device, queue)) = crate::open_headless(crate::test_env::policy()) else {
            eprintln!("skipped: no GPU adapter");
            return;
        };
        let depth = crate::depth_format(&device, true);
        let target =
            super::GpuTarget { format: wgpu::TextureFormat::Rgba8Unorm, depth: Some(depth), samples: 1, tess: false, oit: false, edges: false };
        let compiles = super::tessellation(&adapter, &device, &queue, crate::SHADER, false).is_some();
        for (shader, expected) in [(crate::SHADER, compiles), ("not a shader", false)] {
            let mut later = super::TessLater::start(&adapter, &device, &queue, shader, false);
            later.wait();
            let mut renderer = super::Renderer::new(&device, target, None);
            renderer.take_ready_tessellation();
            assert!(renderer.tess.is_none(), "no evaluation before one is handed over");
            renderer.tessellate_later(later);
            renderer.take_ready_tessellation();
            assert_eq!(renderer.tess.is_some(), expected, "shader {shader:.12}");
        }
    }

    /// An app that ends waits for the plan evaluation's compile, but not for one that hangs.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn ending_waits_for_the_plan_evaluation_only_so_long() {
        let compiling = |worker| super::TessLater { ready: Default::default(), worker };
        let (hang, hung) = std::sync::mpsc::channel::<()>();
        let stuck = std::thread::spawn(move || {
            let _ = hung.recv();
        });
        assert!(!compiling(Some(stuck)).finish(std::time::Duration::ZERO), "it goes on without it");
        drop(hang);
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let set = done.clone();
        let slow = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(50));
            set.store(true, std::sync::atomic::Ordering::SeqCst);
        });
        assert!(compiling(Some(slow)).finish(std::time::Duration::from_secs(60)));
        assert!(done.load(std::sync::atomic::Ordering::SeqCst), "it waited for the compile");
        assert!(compiling(None).finish(std::time::Duration::ZERO), "nothing to wait for");
    }

    /// The host's `force_cpu` builds bodies on the CPU on a device that would evaluate them.
    #[test]
    fn force_cpu_leaves_the_evaluation_out() {
        let Ok((adapter, device, queue)) = crate::open_headless(crate::test_env::policy()) else {
            eprintln!("skipped: no GPU adapter");
            return;
        };
        if super::tessellation(&adapter, &device, &queue, crate::SHADER, false).is_none() {
            eprintln!("skipped: this device builds bodies on the CPU");
            return;
        }
        assert!(super::tessellation(&adapter, &device, &queue, crate::SHADER, true).is_none());
    }

    /// The viewport shader parses and validates (a bad shader would only fail at run time).
    #[test]
    fn shader_is_valid() {
        let module = naga::front::wgsl::parse_str(super::SHADER).unwrap_or_else(|e| panic!("{}", e.emit_to_string(super::SHADER)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty()).validate(&module).unwrap();
    }

    #[test]
    fn the_section_trial_is_for_amd_cards_in_intel_macs_under_metal() {
        use super::{TriSource, amd_in_intel_mac};
        use wgpu::Backend::{Metal, Vulkan};

        for name in [
            "AMD Radeon Pro 455",
            "AMD Radeon Pro 560",
            "AMD Radeon Pro 560X",
            "AMD Radeon Pro 580X",
            "AMD Radeon RX 6800 XT",
            "AMD FirePro D500",
            "Radeon Pro 580",
        ] {
            assert!(amd_in_intel_mac(true, Metal, name), "{name}");
            assert!(!amd_in_intel_mac(false, Metal, name), "{name}");
            assert!(!amd_in_intel_mac(true, Vulkan, name), "{name}");
        }
        for name in ["Apple M2", "Intel(R) Iris(TM) Plus Graphics", "NVIDIA GeForce GT 750M", ""] {
            assert!(!amd_in_intel_mac(true, Metal, name), "{name}");
        }
        for (source, isolated) in
            [(TriSource::Planned, true), (TriSource::Built, true), (TriSource::Instanced, false), (TriSource::InstancedFlat, false)]
        {
            assert_eq!(source.isolates_section(), isolated, "{source:?}");
        }
    }

    /// Without the trial the shaders are the same bytes as ever. With it, the loops over the
    /// section planes have no `continuing` block: what a `for` loop has and a `while` loop does not.
    #[test]
    fn the_section_trial_goes_over_the_planes_in_while_loops() {
        fn continuing(block: &naga::Block) -> Vec<bool> {
            block
                .iter()
                .flat_map(|s| match s {
                    naga::Statement::Loop { body, continuing: after, .. } => {
                        let mut out = vec![!after.is_empty()];
                        out.extend(continuing(body));
                        out
                    }
                    naga::Statement::Block(b) => continuing(b),
                    naga::Statement::If { accept, reject, .. } => [continuing(accept), continuing(reject)].concat(),
                    _ => Vec::new(),
                })
                .collect()
        }
        let metal = wgpu::Backend::Metal;
        assert_eq!(&*super::viewport_source(metal, false), super::SHADER);
        for (trial, for_loop) in [(false, true), (true, false)] {
            let source = super::viewport_source(metal, trial);
            let module = naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty()).validate(&module).unwrap();
            for name in ["clipped", "kept_span"] {
                let (_, f) = module.functions.iter().find(|(_, f)| f.name.as_deref() == Some(name)).unwrap();
                assert_eq!(continuing(&f.body), [for_loop], "{name}, trial: {trial}");
            }
        }
    }

    /// The trial's pipelines build on a device. Only built bodies keep a second pass, for
    /// Thickness Analysis, and without the trial none do.
    #[test]
    fn the_section_trial_keeps_the_regular_pass_for_measured_bodies() {
        use super::{Cut, GpuTarget, Renderer};
        use crate::test_env::{policy, required, skip_unless_required};

        let device = match crate::open_headless(policy()) {
            Ok((_, device, _)) => device,
            Err(e) if skip_unless_required(required(), &e) => return,
            Err(e) => panic!("{e}"),
        };
        let depth = crate::depth_format(&device, true);
        let target = GpuTarget { format: wgpu::TextureFormat::Rgba8Unorm, depth: Some(depth), samples: 1, tess: false, oit: false, edges: false };
        for trial in [false, true] {
            let r = Renderer::build(&device, target, target, None, trial);
            let measured = |cut: &Option<Cut>| cut.as_ref().map(|c| c.rest_measured.is_some());
            assert_eq!(measured(&r.tri_cut), Some(trial));
            for cut in [&r.tri_cut_planned, &r.tri_cut_instanced, &r.tri_cut_instanced_flat] {
                assert_eq!(measured(cut), Some(false));
            }
        }
    }

    /// The planned pass can omit Thickness only while the vertex shader leaves
    /// TOut.hv at its zero initial value. Built triangles do supply it, which is why they keep
    /// the regular pass for Thickness Analysis.
    #[test]
    fn section_rest_planned_vertices_do_not_supply_values() {
        use super::TriSource::{Built, Planned};
        use naga::{Expression, ShaderStage, TypeInner};

        let module = naga::front::wgsl::parse_str(super::SHADER).unwrap();
        let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty()).validate(&module).unwrap();
        for (source, measured) in [(Planned, false), (Built, true)] {
            let (pass, types) =
                naga::back::pipeline_constants::process_overrides(&module, &info, Some((ShaderStage::Vertex, source.entry())), &Default::default())
                    .unwrap();
            let vertex = &pass.entry_points[0].function;
            let output = vertex.result.as_ref().unwrap().ty;
            let TypeInner::Struct { members, .. } = &pass.types[output].inner else { panic!("expected TOut") };
            let hv = members.iter().position(|m| m.name.as_deref() == Some("hv")).unwrap();
            let sets_value = |f: &naga::Function, types: &naga::valid::FunctionInfo| {
                f.expressions.iter().any(|(_, expr)| match *expr {
                    Expression::AccessIndex { base, index } if index as usize == hv => {
                        matches!(types[base].ty.inner_with(&pass.types), TypeInner::Pointer { base, .. } if *base == output)
                    }
                    // A whole new TOut could supply hv without writing its field separately.
                    Expression::Compose { ty, .. } => ty == output,
                    _ => false,
                })
            };
            let assigns = sets_value(vertex, types.get_entry_point(0)) || pass.functions.iter().any(|(h, f)| sets_value(f, &types[h]));
            assert_eq!(assigns, measured, "{}", source.entry());
        }
    }

    /// Naga compacts to the functions reachable from one entry point. Check the four
    /// passes in the 0.72.1 reset log (#36939) without opening a graphics device.
    #[test]
    fn section_rest_only_removes_thickness_from_the_call_graph() {
        use wgpu::Backend::Metal;

        let validate = |source: &str| {
            let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
            let info =
                naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty()).validate(&module).unwrap();
            (module, info)
        };
        let open = "fs_solid_open";
        let regular = validate(&format!("{}\n{}", super::gl_shader::viewport_shader(Metal), crate::pbr::SOURCE));
        let isolated = validate(&super::without_thickness(&super::viewport_source(Metal, true)).unwrap());
        let calls = |(module, info): &(naga::Module, naga::valid::ModuleInfo), entry: &str| {
            let (pass, _) =
                naga::back::pipeline_constants::process_overrides(module, info, Some((naga::ShaderStage::Fragment, entry)), &Default::default())
                    .unwrap();
            assert_eq!(pass.entry_points.len(), 1, "{entry}");
            pass.functions.iter().filter_map(|(_, f)| f.name.clone()).collect::<std::collections::BTreeSet<_>>()
        };
        let mut expected = calls(&regular, open);
        for helper in ["thickness_shaded", "clip_hatch"] {
            assert!(expected.remove(helper), "measured triangles still need {helper}");
        }
        let planned = calls(&isolated, open);
        assert_eq!(planned, expected);
        for helper in ["clipped", "curvature", "analysis", "overhanging", "lit", "occlusion"] {
            assert!(planned.contains(helper), "missing {helper}");
        }
        for (fs, helper) in [("fs_section_count", "kept_span"), ("fs_section_fill", "cap_color"), ("fs_solid_cut", "cap_depth")] {
            let pass = calls(&regular, fs);
            assert!(pass.contains(helper), "{fs} needs {helper}");
            assert!(!pass.contains("thickness_shaded") && !pass.contains("clip_hatch"), "{fs}");
        }
    }

    /// Every render shader sent to OpenGL compiles to desktop GLSL without `invariant gl_FragCoord`
    /// in its fragment shaders (rejected by GLSL < 4.20 and TeraScale OpenGL drivers, #11357),
    /// while vertex outputs keep `invariant gl_Position`.
    #[test]
    fn opengl_fragment_shaders_omit_invariant_frag_coord() {
        use naga::back::glsl;
        let gl_viewport = super::gl_shader::viewport_shader(wgpu::Backend::Gl);
        assert!(matches!(gl_viewport, std::borrow::Cow::Owned(_)), "OpenGL backend must apply the fragment-input rewrite");
        let gl_viewport_pbr = format!("{gl_viewport}\n{}", crate::pbr::SOURCE);
        let gl_combined = format!("{gl_viewport}\n{}\n{}", crate::pbr::SOURCE, super::edges::SHADER);
        let depth_reset = super::DEPTH_RESET_SHADER.replace("FAR", "1.0");
        let shadow_mask = super::ground_shadow::MASK_SHADER.replace("CLIP_PLANES", &super::MAX_SECTION_PLANES.to_string());
        let shaders = [
            ("viewport", gl_viewport.as_ref(), 330),
            ("viewport+pbr", gl_viewport_pbr.as_str(), 330),
            ("viewport+pbr+edges", gl_combined.as_str(), 410),
            ("depth_reset", depth_reset.as_str(), 330),
            ("ss_blit", super::SS_SHADER, 330),
            ("oit_composite", super::oit::COMPOSITE, 330),
            ("ground_shadow_mask", shadow_mask.as_str(), 330),
            ("ground_shadow_blur", super::ground_shadow::BLUR_SHADER, 330),
            ("product_highlights_depth", super::product_highlights::DEPTH_SHADER, 330),
            ("capture_background", crate::capture::BACKGROUND_SHADER, 330),
        ];
        let mut saw_invariant_vertex = 0usize;
        let mut saw_line_vertex = 0usize;
        let mut saw_fragment = 0usize;
        for (name, source, version) in shaders {
            let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(source)));
            let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
                .validate(&module)
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            let options = glsl::Options { version: glsl::Version::Desktop(version), ..Default::default() };
            let policies = naga::proc::BoundsCheckPolicies::default();
            for ep in &module.entry_points {
                if !matches!(ep.stage, naga::ShaderStage::Vertex | naga::ShaderStage::Fragment) {
                    continue;
                }
                let (m, i) = naga::back::pipeline_constants::process_overrides(&module, &info, Some((ep.stage, &ep.name)), &Default::default())
                    .unwrap_or_else(|e| panic!("{name}::{}: {e}", ep.name));
                let pipeline = glsl::PipelineOptions { shader_stage: ep.stage, entry_point: ep.name.clone(), multiview: None };
                let mut glsl_out = String::new();
                let mut writer =
                    glsl::Writer::new(&mut glsl_out, &m, &i, &options, &pipeline, policies).unwrap_or_else(|e| panic!("{name}::{}: {e}", ep.name));
                writer.write().unwrap_or_else(|e| panic!("{name}::{}: {e}", ep.name));
                if ep.stage == naga::ShaderStage::Fragment {
                    assert!(!glsl_out.contains("invariant gl_FragCoord"), "{name}::{} emitted `invariant gl_FragCoord`:\n{glsl_out}", ep.name);
                    saw_fragment += 1;
                } else if name == "viewport" && matches!(ep.name.as_str(), "vs_tri" | "vs_tri_planned" | "vs_tri_inst" | "vs_tri_inst_flat") {
                    assert!(glsl_out.contains("invariant gl_Position"), "{name}::{} lost `invariant gl_Position`:\n{glsl_out}", ep.name);
                    saw_invariant_vertex += 1;
                }
                // Intel Ivy Bridge OpenGL 4.0 drivers (`ig7icd64.dll`) crash in `glLinkProgram`
                // (null deref) when a `const vecN` is subscripted dynamically.
                for line in glsl_out.lines() {
                    let trimmed = line.trim_start();
                    let Some(rest) = trimmed.strip_prefix("const ") else { continue };
                    let mut parts = rest.split_whitespace();
                    let Some(ty) = parts.next() else { continue };
                    if !matches!(
                        ty,
                        "vec2" | "vec3" | "vec4" | "ivec2" | "ivec3" | "ivec4" | "uvec2" | "uvec3" | "uvec4" | "bvec2" | "bvec3" | "bvec4"
                    ) {
                        continue;
                    }
                    let Some(ident) = parts.next() else { continue };
                    let subscript = format!("{ident}[");
                    assert!(
                        !glsl_out.contains(&subscript),
                        "{name}::{} subscripts const vector `{ident}` (crashes Intel Ivy Bridge GL 4.0 linker):\n{glsl_out}",
                        ep.name
                    );
                }
                // Intel Ivy Bridge OpenGL 4.0 (`ig7icd64.dll`) corrupts subsequent UI draws when
                // `vs_line` / `vs_line_lit` spills registers via local stack arrays (`float[6]`).
                if name == "viewport" && matches!(ep.name.as_str(), "vs_line" | "vs_line_lit") {
                    assert!(
                        !glsl_out.contains("float[6]"),
                        "{name}::{} allocates a local `float[6]` stack array (triggers Intel Ivy Bridge GL 4.0 spill bug):\n{glsl_out}",
                        ep.name
                    );
                    saw_line_vertex += 1;
                }
            }
        }
        let line =
            super::SHADER.split("fn line_vertex_as(").nth(1).and_then(|rest| rest.split("\n}").next()).expect("line_vertex_as in viewport shader");
        assert_eq!(line.matches("octahedral(").count(), 2, "decode both normals once: Intel HD 4000 spills otherwise");
        assert_eq!(line.matches("turned_by(").count(), 2, "turn both normals once: Intel HD 4000 spills otherwise");
        assert_eq!(saw_invariant_vertex, 4);
        assert_eq!(saw_line_vertex, 2);
        assert!(saw_fragment > 0);
    }

    /// The zebra's reflection sends what it did before the isophotes, whose switch is the fourth
    /// value and whose light takes the bars' place.
    #[test]
    fn isophotes_are_a_switch_in_the_zebra_uniform() {
        use super::Vec3;
        use solidcraft_viewport::AnalysisMode as A;
        let zebra = A::Zebra { stripes: 12.0, direction: Vec3::new(0.0, 0.0, 1.0), width: 0.5 };
        assert_eq!(super::analysis_uniform(Some(zebra), None), [1.0, 12.0, 0.5, 0.0, 0.0, 0.0, 1.0, 0.0]);
        let isophotes = A::Isophotes { stripes: 12.0, light: Vec3::new(0.0, -0.5, 0.25) };
        assert_eq!(super::analysis_uniform(Some(isophotes), None), [1.0, 12.0, 0.5, 1.0, 0.0, -0.5, 0.25, 0.0]);
    }

    /// The ambient occlusion sample count rides in the uniform's `ao.y`, beside the radius, kept
    /// within the 1 to 32 samples the shader draws (#7165).
    #[test]
    fn ambient_occlusion_samples_follow_the_radius_in_the_uniform() {
        let samples_sent = |samples: u32| {
            let mut f = cached_frame();
            f.ao_radius = 123.5;
            f.ao_samples = samples;
            let bytes = super::uniform_bytes(&f, 64.0, 64.0, false, false, 1.0);
            let v: Vec<f32> = bytes.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect();
            let radius = v.iter().position(|&x| x == 123.5).unwrap();
            v[radius + 1]
        };
        assert_eq!(samples_sent(super::AO_SAMPLES), 32.0);
        assert_eq!(samples_sent(super::AO_SAMPLES_MOVING), 8.0);
        assert_eq!(samples_sent(0), 1.0, "at least one sample");
        assert_eq!(samples_sent(1000), 32.0, "at most the shader's 32");
    }

    /// The sky (#7974) is the uniform's last `vec4`: the world's up direction and the switch, with
    /// anything not finite sent as zero (shaded as before).
    #[test]
    fn the_sky_rides_at_the_end_of_the_uniform() {
        let last = |sky: [f32; 4]| {
            let mut f = cached_frame();
            f.sky = sky;
            let bytes = super::uniform_bytes(&f, 64.0, 64.0, false, false, 1.0);
            assert_eq!(bytes.len() as u64, super::UNIFORM_SIZE);
            let v: Vec<f32> = bytes.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect();
            v[v.len() - 4..].to_vec()
        };
        assert_eq!(last([0.0, 0.0, 1.0, 1.0]), [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(last([0.0; 4]), [0.0; 4]);
        assert_eq!(last([f32::NAN, 1.0, f32::INFINITY, 1.0]), [0.0, 1.0, 0.0, 1.0]);
        // Turning it on draws the frame again.
        let mut f = cached_frame();
        let off = super::frame_key(&f);
        f.sky = [0.0, 0.0, 1.0, 1.0];
        assert_ne!(super::frame_key(&f), off);
    }

    #[test]
    fn render_lights_preview_shader_uniform_and_frame_cache_include_light_state() {
        let source = format!("{}\n{}", super::SHADER, crate::pbr::SOURCE);
        let module = naga::front::wgsl::parse_str(&source).unwrap_or_else(|error| panic!("{}", error.emit_to_string(&source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty()).validate(&module).unwrap();
        let uniform = module.types.iter().find(|(_, ty)| ty.name.as_deref() == Some("U")).unwrap().1;
        let naga::TypeInner::Struct { span, members } = &uniform.inner else { panic!("U is a uniform struct") };
        assert_eq!(u64::from(*span), super::UNIFORM_SIZE);
        let depth = members.iter().find(|member| member.name.as_deref() == Some("depth")).unwrap();
        assert_eq!(u64::from(depth.offset) + 8, super::DEPTH_SLOPE_OFFSET);
        let mut frame = cached_frame();
        let previous = super::frame_key(&frame);
        frame.product_lights = Some(vec![[0.0; 16]]);
        assert_ne!(super::frame_key(&frame), previous);
        assert_eq!(super::uniform_bytes(&frame, 800.0, 600.0, false, false, 1.0).len() as u64, super::UNIFORM_SIZE);
        let previous = super::frame_key(&frame);
        frame.product_lights = Some(Vec::new());
        assert_ne!(super::frame_key(&frame), previous);
    }

    /// The uniform carries the inverse of the view-projection it carries, just before the planes'
    /// hatch: the ambient occlusion finds a pixel's point in the world from its depth with it.
    #[test]
    fn the_uniform_carries_the_inverse_of_its_view_projection() {
        let mut f = cached_frame();
        f.view_proj = solidcraft_viewport::Camera::default().view_proj(1.5, 40.0).to_f32();
        for reversed in [false, true] {
            let bytes = super::uniform_bytes(&f, 64.0, 64.0, false, reversed, 1.0);
            let v: Vec<f32> = bytes.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect();
            let at = v.len() - 4 - 4 * super::MAX_SECTION_PLANES - 16;
            let vp: [[f32; 4]; 4] = std::array::from_fn(|c| std::array::from_fn(|r| v[4 * c + r]));
            let inv: [[f32; 4]; 4] = std::array::from_fn(|c| std::array::from_fn(|r| v[at + 4 * c + r]));
            for (c, column) in inv.iter().enumerate() {
                for r in 0..4 {
                    let product: f32 = vp.iter().zip(column).map(|(vp_column, x)| vp_column[r] * x).sum();
                    let want = if r == c { 1.0 } else { 0.0 };
                    assert!((product - want).abs() < 1e-4, "reversed {reversed}: (vp · inv)[{r}][{c}] = {product}");
                }
            }
        }
        // A matrix with no inverse gives zeros, never infinities.
        assert_eq!(super::inverse([[0.0; 4]; 4]), [[0.0; 4]; 4]);
        assert_eq!(super::inverse([[1.0, 0.0, 0.0, 0.0], [2.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]), [[0.0; 4]; 4]);
    }

    /// The uniform fills the shader's `U` exactly, the section's planes and their hatch included.
    #[test]
    fn the_uniform_matches_the_shader_layout() {
        let mut f = cached_frame();
        f.clip = super::clip_planes(&[(super::Vec3::X, 1.0); super::MAX_SECTION_PLANES]);
        f.clip[super::MAX_SECTION_PLANES - 1] = [0.0, 0.0, 1.0, 7.25];
        f.clip_hatch = super::clip_hatches(&[0, 1, 2, 3, 4, 5]);
        f.view_proj = solidcraft_viewport::Camera::default().view_proj(1.0, 40.0).to_f32();
        let bytes = super::uniform_bytes(&f, 64.0, 64.0, false, false, 1.0);
        assert_eq!(bytes.len() as u64, super::UNIFORM_SIZE);
        let v: Vec<f32> = bytes.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect();
        assert_eq!(v[24..28], [1.0, 0.0, 0.0, 1.0], "the first plane follows the screen");
        let last = 16 + 8 + 4 * super::MAX_SECTION_PLANES;
        assert_eq!(v[last - 2..last], [1.0, 7.25], "the last plane sits before the cap colour");
        // Each plane's hatch comes just before the sky, as the shared `section_hatch` has it.
        let vp = solidcraft_viewport::Mat4(f.view_proj.map(|c| c.map(f64::from)));
        let hatches = |v: &[f32]| v[v.len() - 4 - 4 * super::MAX_SECTION_PLANES..v.len() - 4].to_vec();
        let hatch = &hatches(&v);
        for (k, (h, c)) in hatch.as_chunks::<4>().0.iter().zip(&f.clip).enumerate() {
            let n = super::Vec3::new(f64::from(c[0]), f64::from(c[1]), f64::from(c[2]));
            let [x, y] = solidcraft_viewport::section_hatch(&vp, n, k, 64.0, 64.0);
            assert_eq!(h, &[x as f32, y as f32, 0.0, 0.0], "plane {k}'s hatch");
        }
        assert_ne!(hatch[..2], hatch[4..6], "the first two planes, alike but for their hatch, hatch differently");
        // The hatch goes with the plane, not its slot: the second plane alone keeps its own.
        f.clip_hatch = super::clip_hatches(&[1]);
        let bytes = super::uniform_bytes(&f, 64.0, 64.0, false, false, 1.0);
        let v: Vec<f32> = bytes.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect();
        let [x, y] = solidcraft_viewport::section_hatch(&vp, super::Vec3::X, 1, 64.0, 64.0);
        assert_eq!(hatches(&v)[..2], [x as f32, y as f32]);
    }

    /// A frame with a fixed picture, and a key that names everything it shows.
    fn cached_frame() -> super::Frame {
        use std::sync::{Arc, Mutex};
        let slot = || Arc::new(Mutex::new(None));
        super::Frame {
            hover_body: None,
            product_lights: None,
            product: false,
            upload_error: None,
            key: 1,
            slot: slot(),
            sketch_key: 2,
            sketch_slot: slot(),
            grid_key: 0,
            grid_slot: Default::default(),
            hl_key: 3,
            hl_slot: slot(),
            pv_key: 4,
            pv_slot: slot(),
            pv_hide: false,
            preview_bounds: None,
            view_proj: [[0.0; 4]; 4],
            turned_depth: None,
            back: [0.0; 3],
            size_px: [800.0, 600.0],
            clip: [[0.0; 4]; super::MAX_SECTION_PLANES],
            clip_hatch: [0; super::MAX_SECTION_PLANES],
            cap: [0.0; 4],
            images: Vec::new(),
            clouds: Vec::new(),
            analysis: [0.0; 8],
            analysis_colors: [0.0; 44],
            access: None,
            hover_tint: [0.0; 3],
            selection_all: false,
            selection_tint: [0.0; 3],
            hatch: Default::default(),
            moving: None,
            motions: Default::default(),
            ground: None,
            outline: false,
            eye: [0.0; 4],
            ao_radius: 0.0,
            ao_samples: crate::view::AO_SAMPLES,
            coarse_lod_px: None,
            edge_px: crate::view::EDGE_PX,
            occlusion: false,
            sky: [0.0; 4],
            ssaa: 1.0,
        }
    }

    /// A drag's layer is part of what a frame draws: a still frame is not blitted from the
    /// picture drawn before the layer moved, changed scene or went away.
    #[test]
    fn a_frame_is_redrawn_when_its_drag_layer_changes() {
        use std::sync::{Arc, Mutex};
        let layer = |key: u64, x: f32| super::MovingLayer {
            key,
            slot: Arc::new(Mutex::new(None)),
            transform: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [x, 0.0, 0.0, 1.0]],
        };
        let key = |moving: Option<super::MovingLayer>| {
            let mut f = cached_frame();
            f.moving = moving;
            super::frame_key(&f)
        };
        let base = key(Some(layer(5, 0.0)));
        assert_eq!(base, key(Some(layer(5, 0.0))), "the same layer draws the same picture");
        for (what, changed) in [("no layer", key(None)), ("layer moved", key(Some(layer(5, 1.0)))), ("layer scene", key(Some(layer(6, 0.0))))] {
            assert_ne!(base, changed, "{what} must draw again");
        }
    }

    /// The motions bodies are drawn moved by are part of what a frame draws: a still frame is
    /// not blitted from the picture drawn before a body moved, moved otherwise or went back.
    #[test]
    fn a_frame_is_redrawn_when_a_bodys_motion_changes() {
        let shift = |x: f32| [[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        let key = |motions: super::Motions| {
            let mut f = cached_frame();
            f.motions = motions;
            super::frame_key(&f)
        };
        let base = key(super::Motions::new([(3, shift(1.0))]));
        assert_eq!(base, key(super::Motions::new([(3, shift(1.0))])), "the same motion draws the same picture");
        for (what, changed) in [
            ("no motion", key(super::Motions::default())),
            ("another motion", key(super::Motions::new([(3, shift(2.0))]))),
            ("another body", key(super::Motions::new([(4, shift(1.0))]))),
        ] {
            assert_ne!(base, changed, "{what} must draw again");
        }
        // The uniform carries the range of slots that move (`screen.z` one past the last,
        // `depth.w` the first): the vertex stages read the table only for a slot within it.
        let range = |motions: super::Motions| {
            let mut f = cached_frame();
            f.motions = motions;
            let bytes = super::uniform_bytes(&f, 64.0, 64.0, false, false, 1.0);
            let at = |i: usize| bytes.get(i..i + 4).and_then(|b| b.try_into().ok()).map(f32::from_le_bytes);
            // `depth` is the uniform's floats 120 to 123, `screen` its floats 20 to 23.
            (at(4 * 123), at(4 * 22))
        };
        assert_eq!(range(super::Motions::default()), (Some(0.0), Some(0.0)));
        assert_eq!(range(super::Motions::new([(3, shift(1.0)), (9, shift(1.0))])), (Some(3.0), Some(10.0)));
    }

    /// A palette entry names its body's motion slot above the hatch byte of its second word; a
    /// colour interned for a moved body is another entry than the same colour unmoved; a slot
    /// the table does not have is none.
    #[test]
    fn a_palette_entry_names_its_motion_slot() {
        use super::{MAX_MOTIONS, Palette, PaletteIndex, UNMOVED_SLOT};
        let mut p = Palette::with_stable(vec![[1, 2, 3, 255], [4, 5, 6, 255]]).with_motions(vec![0, 9, 77]);
        assert_eq!((p.motion(PaletteIndex(0)), p.motion(PaletteIndex(1)), p.motion(PaletteIndex(2))), (UNMOVED_SLOT, 9, UNMOVED_SLOT));
        assert!(p.set_hatch(PaletteIndex(1), solidcraft_viewport::hatch::Hatch(2)));
        assert_eq!(p.texel(1)[1], 3 | (9 << 8), "the hatch byte, the slot above it");
        assert_eq!(p.texel(0)[1], 0);
        // A painted face's entry carries its body's colour for the section's cut; others none.
        assert!(p.set_cut(PaletteIndex(1), [1, 2, 3, 255]));
        assert_eq!((p.texel(1)[2], p.texel(0)[2]), (u32::from_le_bytes([1, 2, 3, 255]), 0));
        assert!(!p.set_cut(PaletteIndex(2), [1, 2, 3, 255]), "no such entry");
        p.set_solid(PaletteIndex(1), true);
        assert_eq!(p.texel(1)[1], 3 | (9 << 8) | (1 << 31), "a solid body's edges, above the slot");
        p.set_solid(PaletteIndex(1), false);
        p.set_solid(PaletteIndex(0), true);
        assert!(!p.is_solid(PaletteIndex(0)), "the entry bodies share when the palette is full");
        let plain = p.intern([9, 9, 9, 255]);
        let moved = p.intern_moved([9, 9, 9, 255], 12);
        assert_ne!(plain, moved);
        assert_eq!(p.intern_moved([9, 9, 9, 255], 12), moved, "found again");
        assert_eq!((p.motion(plain), p.motion(moved)), (UNMOVED_SLOT, 12));
        assert_eq!(p.intern_moved([9, 9, 9, 255], MAX_MOTIONS), plain, "a slot past the table is none");
        assert!(!p.set_motion(PaletteIndex(0), MAX_MOTIONS) && !p.set_motion(PaletteIndex(99), 1));
        assert!(p.set_motion(PaletteIndex(0), 5));
        assert_eq!(p.motion(PaletteIndex(0)), 5);
        // A changed colour of a moved entry is still found under its slot.
        assert!(p.set(moved, [8, 8, 8, 255]));
        assert_eq!(p.intern_moved([8, 8, 8, 255], 12), moved);
        assert_eq!(Palette::with_stable(vec![[0; 4]]).with_motions(vec![MAX_MOTIONS]).motion(PaletteIndex(0)), UNMOVED_SLOT);
        // An interned entry given another slot is found under that slot, and the colour unmoved
        // gets an entry of its own again.
        let mut q = Palette::default();
        let entry = q.intern([7, 7, 7, 255]);
        assert!(q.set_motion(entry, 4));
        assert_eq!(q.intern_moved([7, 7, 7, 255], 4), entry);
        assert_ne!(q.intern([7, 7, 7, 255]), entry, "the unmoved colour is not the entry that now moves");
        // `with_motions` on a palette that has interned colours keys them by their new slots too.
        let mut r = Palette::default();
        let red = r.intern([9, 9, 9, 255]);
        let mut slots = vec![UNMOVED_SLOT; red.0 as usize + 1];
        slots[red.0 as usize] = 6;
        let mut r = r.with_motions(slots);
        assert_eq!(r.intern_moved([9, 9, 9, 255], 6), red, "found under the slot it now has");
        assert_ne!(r.intern([9, 9, 9, 255]), red, "and no longer as the unmoved colour");
    }

    /// A body's box is tested for the view where its motion draws it, and a placement's where the
    /// motion draws the placement: built outside the view and moved into it, both are in view;
    /// built in view and moved out of it, neither is. On the CPU, so it runs without a GPU.
    #[test]
    fn a_box_is_in_view_where_its_motion_draws_it() {
        use super::{Motions, placed_box_in_view};
        // Clip space is the world here: the view is the unit box around the origin.
        let vp = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let shift = |x: f32| [[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        let far = [[40.0, -0.2, 0.2], [40.4, 0.2, 0.6]];
        let near = [[-0.2, -0.2, 0.2], [0.2, 0.2, 0.6]];
        let motions = Motions::new([(3, shift(-40.2)), (4, shift(40.0))]);
        assert!(!placed_box_in_view(&motions.of(0), &far, &vp), "built outside the view, unmoved");
        assert!(placed_box_in_view(&motions.of(3), &far, &vp), "moved into the view");
        assert!(placed_box_in_view(&motions.of(0), &near, &vp), "built in the view, unmoved");
        assert!(!placed_box_in_view(&motions.of(4), &near, &vp), "moved out of the view");
        // A placement at `far`'s place of a part around its own origin, then the body's motion.
        let placement = shift(40.2);
        assert!(!placed_box_in_view(&placement, &near, &vp));
        assert!(placed_box_in_view(&super::motions::after(&motions.of(3), &placement), &near, &vp), "the placement moved into the view");
    }

    #[test]
    fn canvas_images_obey_device_dimensions_and_checked_byte_counts() {
        assert!(super::canvas_image_bytes_fit([4, 2], 32, 4));
        assert!(!super::canvas_image_bytes_fit([5, 1], 20, 4));
        assert!(!super::canvas_image_bytes_fit([1, 5], 20, 4));
        assert!(!super::canvas_image_bytes_fit([0, 1], 0, 4));
        assert!(!super::canvas_image_bytes_fit([4, 2], 31, 4));
        assert!(!super::canvas_image_bytes_fit([u32::MAX, u32::MAX], usize::MAX, u32::MAX));
    }

    fn image(version: u64) -> super::GpuImage {
        super::GpuImage {
            id: 1,
            version,
            size: [2, 2],
            rgba: std::sync::Arc::new(vec![0; 16]),
            corners: [[0.0; 3]; 4],
            opacity: 1.0,
            region: None,
            moved_by: Vec::new(),
            tiled: false,
        }
    }

    /// An image draws its whole quad, or only the triangles of its region, each corner at its
    /// point and showing the picture's pixel at its `[s, t]` (#25562).
    #[test]
    fn an_image_draws_its_quad_or_only_its_region() {
        let floats = |bytes: Vec<u8>| -> Vec<[f32; 6]> {
            let (vertices, rest) = bytes.as_chunks::<{ super::IMG_SIZE }>();
            assert!(rest.is_empty(), "whole vertices only");
            assert!(vertices.iter().all(|v| v[24..] == [0; 4]), "a picture on no moving body names no motion");
            vertices.iter().map(|v| std::array::from_fn(|k| f32::from_le_bytes([v[4 * k], v[4 * k + 1], v[4 * k + 2], v[4 * k + 3]]))).collect()
        };
        let mut img = image(1);
        img.corners = [[0.0, 0.0, 5.0], [20.0, 0.0, 5.0], [20.0, 10.0, 5.0], [0.0, 10.0, 5.0]];
        let quad = floats(super::image_vertices(&img));
        assert_eq!(quad.len(), 6, "two triangles");
        assert!(quad.contains(&[20.0, 10.0, 5.0, 1.0, 0.0, 1.0]), "the top-right corner shows the picture's top-right pixel");
        // A whole quad keeps its four corners as given, flat or not (a plugin screen's tile).
        img.corners[2] = [21.0, 12.0, 6.0];
        let bent = floats(super::image_vertices(&img));
        assert!(bent.contains(&[21.0, 12.0, 6.0, 1.0, 0.0, 1.0]), "the top-right corner stays where it was given: {bent:?}");
        img.corners[2] = [20.0, 10.0, 5.0];

        img.region = Some(std::sync::Arc::new(vec![[[10.0, 5.0, 5.0, 0.5, 0.5], [20.0, 5.0, 5.0, 1.0, 0.5], [10.0, 10.0, 5.0, 0.5, 1.0]]]));
        img.opacity = 0.5;
        assert_eq!(
            floats(super::image_vertices(&img)),
            [[10.0, 5.0, 5.0, 0.5, 0.5, 0.5], [20.0, 5.0, 5.0, 1.0, 0.5, 0.5], [10.0, 10.0, 5.0, 0.5, 0.0, 0.5]]
        );
        img.region = Some(std::sync::Arc::new(Vec::new()));
        assert!(super::image_vertices(&img).is_empty(), "a decal whose face is gone from under it draws nothing");
    }

    fn access(version: u64) -> super::AccessMap {
        super::AccessMap { version, size: 2, depth: std::sync::Arc::new(vec![0.0; 4]), u: [1.0, 0.0, 0.0, 0.0], v: [0.0, 1.0, 0.0, 0.0], scale: 1.0 }
    }

    /// A picture is drawn again when anything in it changes; only an identical frame reuses it.
    #[test]
    fn a_frame_is_redrawn_when_anything_it_shows_changes() {
        let key = |change: fn(&mut super::Frame)| {
            let mut f = cached_frame();
            change(&mut f);
            super::frame_key(&f)
        };
        let base = key(|_| {});
        assert_eq!(base, key(|_| {}), "the same frame draws the same picture");
        for (what, changed) in [
            ("product", key(|f| f.product = true)),
            ("model", key(|f| f.key += 1)),
            ("sketch", key(|f| f.sketch_key += 1)),
            ("grid", key(|f| f.grid_key += 1)),
            ("highlight", key(|f| f.hl_key += 1)),
            ("preview", key(|f| f.pv_key += 1)),
            ("preview hidden", key(|f| f.pv_hide = true)),
            ("camera", key(|f| f.view_proj[0][0] += 1.0)),
            ("lighting", key(|f| f.back[0] += 1.0)),
            ("eye", key(|f| f.eye[0] += 1.0)),
            ("size", key(|f| f.size_px[0] += 1.0)),
            ("section", key(|f| f.clip[0][0] = 1.0)),
            ("second section plane", key(|f| f.clip[1][0] = 1.0)),
            ("section cap", key(|f| f.cap[0] = 0.5)),
            ("analysis", key(|f| f.analysis[0] = 1.0)),
            ("analysis colours", key(|f| f.analysis_colors[0] = 1.0)),
            // The theme's hover and selection tints: a theme change draws the frame again, so
            // the picture cached under the previous theme's colours is not shown (#5802).
            ("hover tint", key(|f| f.hover_tint = [0.1, 0.2, 0.3])),
            ("selection tint", key(|f| f.selection_tint = [0.4, 0.5, 0.6])),
            ("outline", key(|f| f.outline = true)),
            ("ambient occlusion", key(|f| f.ao_radius = 1.0)),
            // The settled view's full count replaces the moving view's picture (#7165).
            ("ambient occlusion samples", key(|f| f.ao_samples = super::AO_SAMPLES_MOVING)),
            ("supersampling", key(|f| f.ssaa = 2.0)),
            ("image", key(|f| f.images.push(image(1)))),
            ("image pixels", key(|f| f.images.push(image(2)))),
            (
                "image opacity",
                key(|f| {
                    f.images.push(image(1));
                    if let Some(i) = f.images.first_mut() {
                        i.opacity = 0.5;
                    }
                }),
            ),
            ("accessibility", key(|f| f.access = Some(access(1)))),
            ("accessibility map", key(|f| f.access = Some(access(2)))),
        ] {
            assert_ne!(base, changed, "{what} must draw again");
        }
        // A decal's part drawn changes when a hole is cut in its face (#25562).
        let one = key(|f| f.images.push(image(1)));
        let cut = key(|f| {
            let mut i = image(1);
            i.region = Some(std::sync::Arc::new(vec![[[0.0, 0.0, 0.0, 0.0, 0.0], [1.0, 0.0, 0.0, 1.0, 0.0], [0.0, 1.0, 0.0, 0.0, 1.0]]]));
            f.images.push(i);
        });
        assert_ne!(one, cut, "image region must draw again");
        // The comparison a frame makes: only a frame drawn into a texture has a picture to blit,
        // and only the picture with the same content is shown again.
        assert!(super::can_reuse(true, Some(base), base));
        assert!(!super::can_reuse(true, Some(base), base + 1));
        assert!(!super::can_reuse(false, Some(base), base));
        assert!(!super::can_reuse(true, None, base));
    }

    /// Derivatives and implicit-lod sampling run only in uniform control flow: browsers' WGSL
    /// compilers (Tint) reject them after a branch, and the whole viewport shader then fails,
    /// a black screen on the web (naga accepts it). Every fragment entry point makes such calls
    /// (directly or through a helper) before its first branch or return.
    #[test]
    fn derivatives_only_in_uniform_control_flow() {
        // Without comments (their words are not code).
        let src: String = super::SHADER.lines().map(|l| l.split("//").next().unwrap_or("")).collect::<Vec<_>>().join("\n");
        let src = src.as_str();
        let derivs = ["dpdx(", "dpdy(", "fwidth(", "textureSample("];
        // Functions: name -> body.
        let mut fns: Vec<(String, String, bool)> = Vec::new();
        let mut rest = src;
        let mut fragment = false;
        while let Some(at) = rest.find("fn ") {
            let before = &rest[..at];
            if before.contains("@fragment") {
                fragment = true;
            }
            let Some(open) = rest[at..].find('{') else { break };
            let name = rest[at + 3..].split('(').next().unwrap_or("").trim().to_string();
            let start = at + open;
            let mut depth = 0;
            let mut end = start;
            for (k, ch) in rest[start..].char_indices() {
                match ch {
                    '{' => depth += 1,
                    '}' => {
                        depth -= 1;
                        if depth == 0 {
                            end = start + k;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            fns.push((name, rest[start..=end].to_string(), fragment));
            fragment = false;
            rest = &rest[end + 1..];
        }
        // Helpers that take derivatives (directly or through another helper).
        let mut uses: Vec<String> = Vec::new();
        for _ in 0..8 {
            for (n, body, _) in &fns {
                if !uses.contains(n) && (derivs.iter().any(|d| body.contains(d)) || uses.iter().any(|u| body.contains(&format!("{u}(")))) {
                    uses.push(n.clone());
                }
            }
        }
        for (n, body, frag) in &fns {
            let calls: Vec<usize> = derivs
                .iter()
                .map(|d| d.to_string())
                .chain(uses.iter().map(|u| format!("{u}(")))
                .flat_map(|c| body.match_indices(&c).map(|(i, _)| i).collect::<Vec<_>>())
                .collect();
            if calls.is_empty() {
                continue;
            }
            if !*frag {
                // A helper: its own derivatives must come before any branch or return in it.
                let first = ["if (", "return", "discard"].iter().filter_map(|k| body.find(k)).min().unwrap_or(usize::MAX);
                for d in derivs {
                    if let Some(i) = body.find(d) {
                        assert!(i < first, "{n}: {d} after a branch");
                    }
                }
                continue;
            }
            let first = ["if (", "return", "discard"].iter().filter_map(|k| body.find(k)).min().unwrap_or(usize::MAX);
            for c in calls {
                assert!(c < first, "fragment {n}: a derivative after a branch or return: {}", &body[c..(c + 40).min(body.len())]);
            }
        }
    }
}

#[cfg(test)]
mod glass_tests {
    use super::*;

    /// Intel UHD 620 OpenGL collapsed long line quads or expanded short ones across the
    /// viewport with vector/scalar direction division (#8053). Exercise the actual
    /// OpenGL shader rather than the native headless selector, which skips GL on Windows.
    #[test]
    fn opengl_draws_grid_lines_in_every_direction_and_at_a_point() {
        let mut descriptor = crate::instance_descriptor_from_env();
        descriptor.backends = wgpu::Backends::GL;
        // As in `crates/gpu/tests/capture.rs` (#5101): NVIDIA's GL answers wgpu's request for 3.3
        // with exactly 3.3 yet lists GL_ARB_compute_shader, so wgpu builds its indirect-call
        // validation pipeline, naga cannot emit compute GLSL below 4.30, and request_device fails
        // as Device(Lost) (#15410). The test draws nothing indirect.
        descriptor.flags.remove(wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL);
        let instance = crate::select::start_instance(descriptor);
        // Never dropped: NVIDIA's driver deadlocks when one thread drops an EGL context while
        // another test's thread destroys a Vulkan device (#10232).
        std::mem::forget(instance.clone());
        let policy = crate::test_env::policy();
        let Some((adapter, _)) = crate::select::pick_among(pollster::block_on(instance.enumerate_adapters(wgpu::Backends::GL)), policy) else {
            eprintln!("skipped: no OpenGL adapter qualifies under {}", policy.name());
            return;
        };
        eprintln!("OpenGL regression adapter: {:?}", adapter.get_info());
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .expect("the OpenGL adapter opens a device");
        let window = GpuTarget { format: wgpu::TextureFormat::Rgba8Unorm, depth: None, samples: 1, tess: false, oit: false, edges: false };
        // Ten world units span 32 pixels here; a four-pixel line covers over 100 pixels.
        // A point or a very short line stays a small cap, never a fill over the viewport.
        let cases = [
            ([-5.0, 0.0, 0.0], [5.0, 0.0, 0.0], 100..=256),
            ([5.0, 0.0, 0.0], [-5.0, 0.0, 0.0], 100..=256),
            ([0.0, -5.0, 0.0], [0.0, 5.0, 0.0], 100..=256),
            ([0.0, 5.0, 0.0], [0.0, -5.0, 0.0], 100..=256),
            ([-5.0, -5.0, 0.0], [5.0, 5.0, 0.0], 120..=256),
            ([5.0, 5.0, 0.0], [-5.0, -5.0, 0.0], 120..=256),
            ([-5.0, 5.0, 0.0], [5.0, -5.0, 0.0], 120..=256),
            ([0.0; 3], [0.0; 3], 10..=64),
            ([0.0; 3], [0.0001, 0.0001, 0.0], 10..=64),
        ];
        for offscreen in [false, true] {
            let target = if offscreen { GpuTarget { depth: Some(wgpu::TextureFormat::Depth24PlusStencil8), ..window } } else { window };
            let mut renderer = Renderer::with_window_target(&device, target, window, None);
            for (index, (a, b, expected)) in cases.iter().enumerate() {
                let mut scene = GpuScene::default();
                let red = scene.color([255, 0, 0, 255]);
                scene.under_line(*a, *b, red, 4.0);
                let mut frame = test_frame(scene, 1.0);
                frame.key = index as u64 + 1;
                let pixels = render_frame(&mut renderer, &device, &queue, &frame, false);
                let coloured = pixels.as_chunks::<4>().0.iter().filter(|p| p[0] > 240 && p[1] < 30 && p[2] < 30).count();
                assert!(expected.contains(&coloured), "{a:?} to {b:?}, offscreen {offscreen}: {coloured} line pixels, expected {expected:?}");
            }
        }
    }

    #[test]
    fn ground_shadow_does_not_require_order_independent_transparency() {
        let batch = || Some(Batch { parts: Vec::new(), chunk: TRI_SIZE * 6 });
        let mut batches = Batches { shadow: batch(), ..Default::default() };
        assert!(!batches.see_through());
        batches.glass = batch();
        assert!(batches.see_through(), "glass still requires transparency with a shadow");
        batches.glass = None;
        batches.trans = batch();
        assert!(batches.see_through(), "faded bodies still require transparency with a shadow");
    }

    #[test]
    fn ground_shadow_blends_and_stays_behind_opaque_geometry() {
        let mut scene = GpuScene::default();
        let square = [[-5.0, -5.0, -5.0], [5.0, -5.0, -5.0], [5.0, 5.0, -5.0], [-5.0, -5.0, -5.0], [5.0, 5.0, -5.0], [-5.0, 5.0, -5.0]];
        let shadow_color = scene.color([0, 0, 0, 128]);
        for p in square {
            scene.shadow_tri(p, shadow_color);
        }
        for samples in [1, 4] {
            for view_dependent in [false, true] {
                let draw = |mut scene: GpuScene| {
                    let sketch = if view_dependent {
                        GpuScene { shadow: std::mem::take(&mut scene.shadow), palette: scene.palette.clone(), ..Default::default() }
                    } else {
                        GpuScene::default()
                    };
                    if view_dependent {
                        // The shadow must use its own palette, not the model's same-numbered slot.
                        assert!(Arc::make_mut(&mut scene.palette).set(shadow_color, [255, 0, 0, 255]));
                    }
                    middle_pixel_in_slots_with_samples(scene, sketch, true, samples)
                };
                let Some(shadow) = draw(scene.clone()) else {
                    eprintln!("skipping: no GPU adapter");
                    return;
                };
                assert!(
                    shadow[..3].iter().all(|c| (125..=129).contains(c)),
                    "{samples}x view-dependent={view_dependent} alpha-blended shadow: {shadow:?}"
                );
                let mut occluded = scene.clone();
                let green = occluded.color([0, 255, 0, 255]);
                for mut p in square {
                    p[2] = 5.0;
                    occluded.tri(p, [0.0; 3], green);
                }
                assert_eq!(draw(occluded), Some([0, 255, 0, 255]), "opaque geometry hides the ground shadow");
            }
        }
    }

    /// With Section Analysis on, the ground shadow stays whole: the section plane hides cut bodies,
    /// not the soft shadow under them, which a cut ended in a hard straight line (#10708).
    #[test]
    fn ground_shadow_is_not_cut_by_the_section_plane() {
        let mut scene = GpuScene::default();
        let square = [[-5.0, -5.0, -5.0], [5.0, -5.0, -5.0], [5.0, 5.0, -5.0], [-5.0, -5.0, -5.0], [5.0, 5.0, -5.0], [-5.0, 5.0, -5.0]];
        let shadow_color = scene.color([0, 0, 0, 128]);
        for p in square {
            scene.shadow_tri(p, shadow_color);
        }
        // Hides everything with x > -1, the middle pixel among it.
        let cut = [1.0, 0.0, 0.0, -1.0];
        for view_dependent in [false, true] {
            let (model, sketch) = if view_dependent { (GpuScene::default(), scene.clone()) } else { (scene.clone(), GpuScene::default()) };
            let Some(shadow) = middle_pixel_cut(model, sketch, true, 1, cut) else {
                eprintln!("skipping: no GPU adapter");
                return;
            };
            assert!(shadow[..3].iter().all(|c| (125..=129).contains(c)), "view-dependent={view_dependent} shadow under a section: {shadow:?}");
        }
    }

    /// The ground of [`over_the_ground`], in mm: just under a sheet at Z = 0.
    const GROUND: f32 = -0.05;

    /// The six corners of a square's two triangles, `half` to each side of the origin.
    fn ground_square(half: f32) -> [[f32; 2]; 6] {
        [[-half, -half], [half, -half], [half, half], [-half, -half], [half, half], [-half, half]]
    }

    /// The box of a flat body on Z = 0, `half` to each side of the origin.
    fn ground_bounds(half: f64) -> solidcraft_viewport::vec::Bounds {
        solidcraft_viewport::vec::Bounds { min: Vec3::new(-half, -half, 0.0), max: Vec3::new(half, half, 0.0) }
    }

    /// A green sheet at Z = 0, 4 mm to each side of the origin.
    fn sheet_on_the_ground() -> GpuScene {
        let mut sc = GpuScene::default();
        let green = sc.color([0, 200, 0, 255]);
        for [x, y] in ground_square(4.0) {
            sc.tri([x, y, 0.0], [0.0, 0.0, 1.0], green);
        }
        sc
    }

    /// Each scene drawn with its ambient occlusion radius, looking down at the ground at an angle:
    /// the pixel in the middle of the sheet, and the one 6 mm beside its middle, past its edge. Once
    /// with reversed float depth and once with the 24-bit fallback; empty without a GPU adapter.
    ///
    /// A pixel is 0.3125 mm and the view looks down at a sine of 0.6 (about 37°), so the sheet goes
    /// back by 0.3125 * 0.8 / 0.6 = 0.42 mm ([`FACE_BIAS`]), past the 0.05 / 0.6 = 0.08 mm between
    /// it and the ground along the view.
    fn over_the_ground(scenes: &[(GpuScene, f32)]) -> Vec<(wgpu::TextureFormat, Vec<[[u8; 4]; 2]>)> {
        let Ok((_, device, queue)) = crate::open_headless(crate::test_env::policy()) else {
            crate::test_env::skip_unless_required(crate::test_env::required(), &"no GPU adapter");
            return Vec::new();
        };
        let (sin, cos) = (0.6f32, 0.8f32);
        // Drawn as the app draws: offscreen, into a window with no depth of its own.
        let window = GpuTarget { format: wgpu::TextureFormat::Rgba8Unorm, depth: None, samples: 1, tess: false, oit: false, edges: false };
        let formats = [wgpu::TextureFormat::Depth32Float, wgpu::TextureFormat::Depth24Plus];
        let drawn = formats.map(|format| {
            let mut renderer = Renderer::with_window_target(&device, GpuTarget { depth: Some(format), ..window }, window, None);
            let pixels = scenes.iter().zip(1u64..).map(|((scene, ao_radius), key)| {
                let frame = Frame {
                    key,
                    ao_radius: *ao_radius,
                    view_proj: [[0.1, 0.0, 0.0, 0.0], [0.0, 0.1 * sin, 0.01 * cos, 0.0], [0.0, 0.1 * cos, -0.01 * sin, 0.0], [0.0, 0.0, 0.5, 1.0]],
                    back: [0.0, -cos, sin],
                    ..test_frame(scene.clone(), 1.0)
                };
                let picture = render_frame(&mut renderer, &device, &queue, &frame, false);
                [32usize, 51].map(|x| picture.as_chunks::<4>().0[32 * 64 + x])
            });
            (format, pixels.collect())
        });
        drawn.into()
    }

    /// The sheet's colour stays as it is with the shadow of `shadowed` on the ground under it, and
    /// the shadow shows beside the sheet.
    fn assert_shadow_stays_under_the_sheet(shadowed: GpuScene) {
        for (format, pixels) in over_the_ground(&[(sheet_on_the_ground(), 0.0), (shadowed, 0.0)]) {
            let [[sheet, background], [over, beside]] = pixels[..] else { panic!("two pictures") };
            assert_eq!(background, [255; 4], "{format:?}: nothing beside the sheet without a shadow");
            assert_eq!(over, sheet, "{format:?}: the shadow is not drawn over the sheet");
            assert!(beside[..3].iter().all(|c| *c < 200), "{format:?}: the shadow shows beside the sheet: {beside:?}");
        }
    }

    /// A sheet lying just above the ground keeps its colour, seen at an angle: opaque faces are
    /// pushed back by their slope ([`FACE_BIAS`]) and the ground shadow was not, so it showed over a
    /// surface where that touched Z = 0 (#44977).
    #[test]
    fn the_ground_shadow_stays_under_a_sheet_lying_on_the_ground() {
        let mut sc = sheet_on_the_ground();
        let dark = sc.color([0, 0, 0, 128]);
        for [x, y] in ground_square(8.0) {
            sc.shadow_tri([x, y, GROUND], dark);
        }
        assert_shadow_stays_under_the_sheet(sc);
    }

    /// As the ellipse does, for the projected shadow (#44977).
    #[test]
    fn the_projected_shadow_stays_under_a_sheet_lying_on_the_ground() {
        let mut sc = sheet_on_the_ground();
        // Wider than the sheet and far above the view: only its shadow is in the picture.
        let grey = sc.color([128, 128, 128, 255]);
        for [x, y] in ground_square(8.0) {
            sc.tri([x, y, 40.0], [0.0, 0.0, 1.0], grey);
        }
        let camera = solidcraft_viewport::Camera::default();
        let projection = ground_shadow::Projection::new(ground_bounds(8.0), f64::from(GROUND), &camera, 0.5, Vec::new());
        sc.projected_shadow = Some(Arc::new(projection.expect("the shadow's projection")));
        assert_shadow_stays_under_the_sheet(sc);
    }

    /// A wall standing on the sheet just behind its middle, and reaching past it, darkens the sheet
    /// at its foot once, not again for the ground under the sheet (#44977). Beside the sheet it
    /// darkens the ground.
    #[test]
    fn the_grounds_contact_shading_stays_under_a_sheet_lying_on_the_ground() {
        let mut walled = sheet_on_the_ground();
        let grey = walled.color([128, 128, 128, 255]);
        for [x, z] in [[-8.0, 0.0], [8.0, 0.0], [8.0, 3.0], [-8.0, 0.0], [8.0, 3.0], [-8.0, 3.0]] {
            walled.tri([x, 0.3, z], [0.0, -1.0, 0.0], grey);
        }
        let mut grounded = walled.clone();
        let up = solidcraft_viewport::Camera::default().up;
        grounded.ground_ao = GroundAo::new(ground_bounds(4.0), f64::from(GROUND), up, 2.0);
        assert!(grounded.ground_ao.is_some(), "the ground the shading falls on");
        for (format, pixels) in over_the_ground(&[(walled.clone(), 0.0), (walled, 2.0), (grounded, 2.0)]) {
            let [[unshaded, _], [shaded, background], [over_ground, beside]] = pixels[..] else { panic!("three pictures") };
            assert!(shaded[1] < unshaded[1], "{format:?}: the wall's foot is shaded: {shaded:?} against {unshaded:?}");
            assert_eq!(over_ground, shaded, "{format:?}: the ground's shading is not drawn over the sheet");
            assert_eq!(background, [255; 4], "{format:?}: nothing beside the sheet without the ground");
            assert!(beside[0] < 250, "{format:?}: the wall's foot is shaded on the ground beside the sheet: {beside:?}");
        }
    }

    /// The open sketch's grid on the face it lies on (#6799): over that face, behind a body in front
    /// of it, and whole where a section takes the body away.
    #[test]
    fn a_sketchs_guide_line_shows_on_its_face_and_is_not_cut_by_the_section_plane() {
        let red = [255, 0, 0, 255];
        let pixel = |face_z: f32, cut: [f32; 4]| {
            let mut model = GpuScene::default();
            let grey = model.color([128, 128, 128, 255]);
            let at = |x: f32, y: f32| [x, y, face_z];
            for p in [at(-9.0, -9.0), at(9.0, -9.0), at(9.0, 9.0), at(-9.0, -9.0), at(9.0, 9.0), at(-9.0, 9.0)] {
                model.tri(p, [0.0, 0.0, 1.0], grey);
            }
            let mut grid = GpuScene::default();
            let c = grid.color(red);
            grid.guide_line([-9.0, 0.0, 0.0], [9.0, 0.0, 0.0], c, 6.0);
            let format = wgpu::TextureFormat::Rgba8Unorm;
            middle_pixel_with_grid(format, None, model, GpuScene::default(), Some(grid), [None, None], false, 1, cut)
        };
        // Hides everything with x > -1, the middle pixel among it.
        let cut = [1.0, 0.0, 0.0, -1.0];
        let Some(on_face) = pixel(0.0, [0.0; 4]) else {
            eprintln!("skipping: no GPU adapter");
            return;
        };
        assert_eq!(on_face, red, "on the face it lies on");
        assert_ne!(pixel(5.0, [0.0; 4]), Some(red), "a body in front hides it");
        assert_eq!(pixel(0.0, cut), Some(red), "whole where the section takes the body away");
    }

    /// A large import's triangles once went into one buffer past the device's limit (524 MB
    /// against 256 MB) and the app crashed (#883): they are split into whole triangles.
    #[test]
    fn large_scenes_are_split_into_buffers_within_the_device_limit() {
        let limit = 256u64 << 20;
        for stride in [TRI_SIZE, LINE_SIZE, 4] {
            let chunk = buffer_chunk(stride, limit);
            assert!(chunk as u64 <= limit && chunk > limit as usize / 2);
            assert_eq!(chunk % (stride * 3), 0, "whole triangles");
            assert_eq!(chunk % (stride * 2), 0, "whole line pairs");
        }
        let scene = 524_434_680usize;
        assert_eq!(scene.div_ceil(buffer_chunk(TRI_SIZE, limit)), 2);
        assert!(buffer_chunk(TRI_SIZE, 1) >= TRI_SIZE * 6, "a tiny limit still holds one unit");
    }

    /// Bodies out of the view are cut out of a class's runs, wherever they fall in them: inside
    /// a run, over its ends, across two runs, or not at all.
    #[test]
    fn batching_preserves_visible_triangle_order_and_bounds_uploads() {
        let expected: Vec<_> = [3u32, 4, 5, 12, 13, 14, 15, 16, 17].into_iter().flat_map(u32::to_le_bytes).collect();
        assert_eq!(super::visible_indices(&[3..6, 12..18]).unwrap(), expected);
        assert!(super::visible_indices(&[]).is_none());
        assert!(super::visible_indices(&[0..60000, 90000..90003]).is_none());
    }

    #[test]
    fn runs_without_hidden_bodies() {
        let r = |v: &[(u32, u32)]| v.iter().map(|&(a, b)| a..b).collect::<Vec<_>>();
        let cut = |runs: &[(u32, u32)], hidden: &[(u32, u32)]| runs_without(&r(runs), &r(hidden));
        assert_eq!(cut(&[(0, 30)], &[(9, 18)]), r(&[(0, 9), (18, 30)]));
        assert_eq!(cut(&[(0, 9), (12, 30)], &[(6, 15)]), r(&[(0, 6), (15, 30)]));
        assert_eq!(cut(&[(0, 9), (12, 30)], &[(0, 9), (27, 30)]), r(&[(12, 27)]));
        assert_eq!(cut(&[(3, 6)], &[(0, 3), (6, 9)]), r(&[(3, 6)]));
        assert_eq!(cut(&[(0, 30)], &[(0, 30)]), r(&[]));
        assert_eq!(cut(&[(0, 12), (15, 24)], &[]), r(&[(0, 12), (15, 24)]));
    }

    /// A thread stroke's width word holds its two lengths to a 512th, reads back in the shader's way,
    /// and is told from every other line's; lengths past what it holds are the nearest it does.
    #[test]
    fn a_thread_strokes_width_word_holds_its_sizes() {
        let is_hatch = |word: u32| word & 0xe000_0000 == 0x6000_0000;
        let read = |bits: u32| f32::from_bits(((bits & 16383) + 57856) << 14);
        for apart in [0.000_1f32, 0.2, 0.5, 1.75, 3.5, 100.0] {
            for diameter in [0.3f32, 3.0, 12.0, 47.9, 200_000.0] {
                let word = hatch_width(apart, diameter);
                assert!(is_hatch(word) && word & 0x1000_0000 == 0, "{word:x}");
                let near = |got: f32, want: f32| got <= want && got > want * (1.0 - 1.0 / 512.0);
                assert!(near(read(word), apart) && near(read(word >> 14), diameter), "{apart} {diameter}: {word:x}");
            }
        }
        for odd in [f32::NAN, -1.0, 0.0, f32::INFINITY, f32::MAX] {
            let got = read(hatch_width(odd, odd));
            assert!(is_hatch(hatch_width(odd, odd)) && (HATCH_MM[0]..=HATCH_MM[1]).contains(&got), "{odd}: {got}");
        }
        for width in [0.0f32, 0.85, EDGE_WIDTH, 2.0, 6.0, 64.0, 10_000.0, -1.0] {
            assert!(!is_hatch(width.to_bits()), "{width}");
            assert!(!is_hatch(lifted_width(width, [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0]])), "{width}");
        }
        let mut sc = GpuScene::default();
        sc.hatch_line([1.0; 3], [2.0; 3], PaletteIndex(7), [0.5, 3.0]);
        assert_eq!(sc.lines, line_record([1.0; 3], [2.0; 3], PaletteIndex(7), hatch_width(0.5, 3.0)));
    }

    /// The shader tells a model edge with the faces beside it from a thread's stroke by the top four
    /// bits of the width word, whatever the two hold below them.
    #[test]
    fn a_sided_edges_width_word_is_no_thread_strokes() {
        for normals in [[Vec3::Z, Vec3::X], [-Vec3::Z, -Vec3::X]] {
            for (thin, inner) in [(false, false), (true, false), (false, true), (true, true)] {
                let word = sided_width(&solidcraft_viewport::EdgeSides { normals, inner }, thin);
                assert_eq!(word >> 28, 0b0111, "{word:x}");
            }
        }
        for length in [0.0, 0.5, 12.0, f32::MAX] {
            assert_eq!(hatch_width(length, length) >> 28, 0b0110, "{length}");
        }
    }

    /// A line is written as one record: its ends, its palette index and its width word, each
    /// four little-endian bytes, as the shader reads them; a lifted line's word is
    /// [`lifted_width`]'s, whether worked out per segment or once for many.
    #[test]
    fn lines_are_written_as_one_record() {
        let (a, b, c): ([f32; 3], [f32; 3], _) = ([1.0, -2.0, 3.5], [4.0, 5.0, -6.25], PaletteIndex(7));
        let mut expected = Vec::new();
        for v in a.iter().chain(&b) {
            expected.extend_from_slice(&v.to_le_bytes());
        }
        expected.extend_from_slice(&7u32.to_le_bytes());
        expected.extend_from_slice(&1.5f32.to_le_bytes());
        let mut sc = GpuScene::default();
        sc.line(a, b, c, 1.5, false);
        sc.hidden_line(a, b, c, 1.5);
        assert_eq!(sc.lines, expected);
        assert_eq!(sc.hidden, expected);
        let normals = [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0]];
        let (mut per_segment, mut shared) = (GpuScene::default(), GpuScene::default());
        per_segment.lifted_line(a, b, c, 2.0, normals);
        shared.lifted_line_word(a, b, c, lifted_width(2.0, normals));
        assert_eq!(per_segment.lines, shared.lines);
        assert_eq!(per_segment.lines.get(28..32), Some(&lifted_width(2.0, normals).to_le_bytes()[..]));
        let mut block = BlockBuilder::default();
        block.line(a, b, c, 1.5);
        assert_eq!(*block.freeze().lines, expected);
    }

    /// A vertex marker (#7834) is a lifted line from the vertex to itself, among the block's
    /// lines or, hidden, among its hidden lines.
    #[test]
    fn a_marker_is_a_lifted_line_to_itself() {
        let (p, c) = ([1.0f32, -2.0, 3.5], PaletteIndex(4));
        let mut block = BlockBuilder::default();
        block.marker(p, c, 4.0, false);
        block.marker(p, c, 4.0, true);
        let bytes = block.freeze();
        let mut sc = GpuScene::default();
        sc.lifted_line(p, p, c, 4.0, [[0.0; 3]; 2]);
        assert_eq!(*bytes.lines, sc.lines);
        assert_eq!(*bytes.hidden, sc.lines);
    }

    /// A marker shows as a square of its size at its vertex, over a face through the vertex even
    /// where the face rises toward the eye beside it (lifted, as a highlight band), and not
    /// through a face in front of it; a hidden marker shows only there. Skipped without a GPU.
    #[test]
    fn a_marker_shows_over_a_slanted_face_and_hides_behind_one() {
        let face = |sc: &mut GpuScene, slope: f32, z: f32, x0: f32| {
            let grey = sc.color([128, 128, 128, 255]);
            // A plane through (x0, 0, z), rising toward the eye (+z) along +x.
            let at = |x: f32, y: f32| [x, y, z + slope * (x - x0)];
            let n = [-slope, 0.0, 1.0];
            for t in [[at(-9.0, -9.0), at(9.0, -9.0), at(9.0, 9.0)], [at(-9.0, -9.0), at(9.0, 9.0), at(-9.0, 9.0)]] {
                for p in t {
                    sc.tri(p, n, grey);
                }
            }
        };
        // The middle pixel's centre is 0.16 mm right of the view's centre (0.31 mm a pixel): a
        // marker 0.3 mm left of it still covers that pixel, where the face stands 0.69 mm nearer
        // the eye than the vertex.
        let x0 = -0.3;
        let marker = |hidden: bool| {
            let mut b = BlockBuilder::default();
            b.marker([x0, 0.0, 0.0], PaletteIndex(0), 4.0, hidden);
            SceneBlock { key: u64::from(hidden), bytes: b.freeze() }
        };
        let scene = |slope: f32, z: f32, hidden: bool| {
            let mut sc = GpuScene::with_palette(Palette::with_stable(vec![[255, 0, 0, 255]]));
            face(&mut sc, slope, z, x0);
            sc.blocks.push(marker(hidden));
            sc
        };
        let red = [255, 0, 0, 255];
        let Some(slanted) = middle_pixel(scene(1.5, 0.0, false), false) else {
            eprintln!("skipping: no GPU adapter");
            return;
        };
        assert_eq!(slanted, red, "on a slanted face through the vertex");
        assert_ne!(middle_pixel(scene(0.0, 5.0, false), false), Some(red), "behind a face in front");
        assert_eq!(middle_pixel(scene(0.0, 5.0, true), false), Some(red), "a hidden marker behind a face in front");
        assert_ne!(middle_pixel(scene(1.5, 0.0, true), false), Some(red), "no hidden marker where it is seen");
    }

    /// #32861: a preview's hidden lines (a part a joint poses, in Shaded with Hidden Edges) show
    /// where a body of the model hides them, as the model's own hidden edges do. The renderer
    /// drew only the preview's visible lines. Skipped without a GPU.
    #[test]
    fn a_previews_hidden_line_shows_behind_a_body() {
        let red = [255, 0, 0, 255];
        // A body covering the middle at z 10 (the eye looks down from +z).
        let model = || {
            let mut sc = GpuScene::default();
            let c = sc.color([128, 128, 128, 255]);
            let at = |x: f32, y: f32| [x, y, 10.0];
            for t in [[at(-9.0, -9.0), at(9.0, -9.0), at(9.0, 9.0)], [at(-9.0, -9.0), at(9.0, 9.0), at(-9.0, 9.0)]] {
                for p in t {
                    sc.tri(p, [0.0, 0.0, 1.0], c);
                }
            }
            sc
        };
        // The preview's edge across the middle, under the body.
        let preview = |hidden: bool| {
            let mut sc = GpuScene::default();
            let c = sc.color(red);
            if hidden {
                sc.hidden_line([-9.0, 0.0, 0.0], [9.0, 0.0, 0.0], c, 6.0);
            } else {
                sc.line([-9.0, 0.0, 0.0], [9.0, 0.0, 0.0], c, 6.0, false);
            }
            Some(sc)
        };
        let pixel = |pv: Option<GpuScene>| {
            middle_pixel_with_layers(wgpu::TextureFormat::Rgba8Unorm, None, model(), GpuScene::default(), [None, pv], false, 1, [0.0; 4])
        };
        let Some(hidden) = pixel(preview(true)) else {
            eprintln!("skipping: no GPU adapter");
            return;
        };
        assert_eq!(hidden, red, "the preview's hidden line shows through the body");
        assert_ne!(pixel(preview(false)), Some(red), "its visible line does not");
        assert_eq!(pixel(None), pixel(preview(false)), "the body alone looks the same");
    }

    /// A picked profile drawn through the bodies covering it (x-ray) shows over a body in front
    /// of it, but not over the preview of the feature grown from it: there the preview's own
    /// face is drawn, as it is with nothing picked. Skipped without a GPU.
    #[test]
    fn an_x_rayed_pick_shows_through_a_body_but_not_over_the_preview() {
        let square = |sc: &mut GpuScene, z: f32, colour: [u8; 4], xray: bool| {
            let c = sc.color(colour);
            let at = |x: f32, y: f32| [x, y, z];
            for t in [[at(-9.0, -9.0), at(9.0, -9.0), at(9.0, 9.0)], [at(-9.0, -9.0), at(9.0, 9.0), at(-9.0, 9.0)]] {
                for p in t {
                    if xray {
                        sc.xray_tri(p, [0.0, 0.0, 1.0], c);
                    } else {
                        sc.tri(p, [0.0, 0.0, 1.0], c);
                    }
                }
            }
        };
        // The body the profile lies on, at z 0 (the eye looks down from +z), and a body covering
        // everything at z 10. With `shadow`, the projected ground shadow under them is on: its
        // image was left bound in group 1 for the preview's faces drawn over the pick, which
        // wgpu refused, dropping the whole frame (#27428).
        let model = |cover: bool, shadow: bool| {
            let mut sc = GpuScene::default();
            square(&mut sc, 0.0, [128, 128, 128, 255], false);
            if cover {
                square(&mut sc, 10.0, [128, 128, 128, 255], false);
            }
            if shadow {
                let bounds = solidcraft_viewport::vec::Bounds { min: Vec3::new(-9.0, -9.0, 0.0), max: Vec3::new(9.0, 9.0, 10.0) };
                let projection = ground_shadow::Projection::new(bounds, -1.0, &solidcraft_viewport::Camera::default(), 0.3, Vec::new());
                sc.projected_shadow = Some(Arc::new(projection.expect("the shadow's projection")));
            }
            sc
        };
        // The picked profile, x-rayed, just above the face it lies on.
        let pick = || {
            let mut sc = GpuScene::default();
            square(&mut sc, 0.1, [255, 128, 0, 160], true);
            Some(sc)
        };
        // The preview's top face, 5 mm up.
        let preview = || {
            let mut sc = GpuScene::default();
            square(&mut sc, 5.0, [0, 0, 255, 255], false);
            Some(sc)
        };
        let Ok((_, device, _)) = crate::open_headless(crate::test_env::policy()) else {
            crate::test_env::skip_unless_required(crate::test_env::required(), &"no GPU adapter");
            return;
        };
        // With order-independent transparency and without, with the ground shadow and without.
        for (oit, shadow) in [(false, false), (true, false), (false, true), (true, true)] {
            let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
            let pixel = |cover: bool, [highlight, pv]: [Option<GpuScene>; 2]| {
                let model = model(cover, shadow);
                middle_pixel_with_layers(wgpu::TextureFormat::Rgba8Unorm, None, model, GpuScene::default(), [highlight, pv], oit, 1, [0.0; 4])
            };
            let Some(preview_alone) = pixel(false, [None, preview()]) else {
                eprintln!("skipping: no GPU adapter");
                return;
            };
            let over = pixel(false, [pick(), preview()]);
            let covered = [pixel(true, [pick(), preview()]), pixel(true, [None, preview()])];
            let no_preview = [pixel(false, [pick(), None]), pixel(false, [None, None])];
            let at = format!("oit {oit}, shadow {shadow}");
            let error = pollster::block_on(scope.pop());
            assert!(error.is_none(), "the frames are drawn without a validation error ({at}): {error:?}");
            assert_eq!(over, Some(preview_alone), "the preview covers the pick it grows from ({at})");
            assert_ne!(covered[0], covered[1], "a body in front of both still shows the pick through it ({at})");
            assert_ne!(no_preview[0], no_preview[1], "with no preview the pick shows as before ({at})");
        }
    }

    /// A selected profile's fill is drawn twice (#36849): most of it behind the bodies (`trans`) and a
    /// quarter of it through them (`xray`). With nothing in front, the two make the whole colour; under a
    /// body, only the quarter shows. Skipped without a GPU.
    #[test]
    fn a_fill_drawn_behind_and_through_is_faint_only_under_a_body() {
        let square = |sc: &mut GpuScene, z: f32, colour: [u8; 4], add: fn(&mut GpuScene, [f32; 3], PaletteIndex)| {
            let c = sc.color(colour);
            let at = |x: f32, y: f32| [x, y, z];
            for p in [at(-9.0, -9.0), at(9.0, -9.0), at(9.0, 9.0), at(-9.0, -9.0), at(9.0, 9.0), at(-9.0, 9.0)] {
                add(sc, p, c);
            }
        };
        // The eye looks down from +z: the face the profile lies on at z 0, and a body over it at z 10.
        let model = |cover: bool| {
            let mut sc = GpuScene::default();
            for z in if cover { [0.0, 10.0].as_slice() } else { &[0.0] } {
                square(&mut sc, *z, [128, 128, 128, 255], |sc, p, c| sc.tri(p, [0.0, 0.0, 1.0], c));
            }
            sc
        };
        // The whole fill drawn once, over everything.
        let once = || {
            let mut sc = GpuScene::default();
            square(&mut sc, 0.1, [26, 84, 167, 255], |sc, p, c| sc.xray_tri(p, [0.0, 0.0, 1.0], c));
            Some(sc)
        };
        let pick = || {
            let mut sc = GpuScene::default();
            square(&mut sc, 0.1, [26, 84, 167, 255], |sc, p, c| sc.trans_tri(p, [0.0, 0.0, 1.0], c));
            square(&mut sc, 0.1, [26, 84, 167, 64], |sc, p, c| sc.xray_tri(p, [0.0, 0.0, 1.0], c));
            Some(sc)
        };
        for oit in [false, true] {
            let pixel = |cover: bool, highlight: Option<GpuScene>| {
                let layers = [highlight, None];
                middle_pixel_with_layers(wgpu::TextureFormat::Rgba8Unorm, None, model(cover), GpuScene::default(), layers, oit, 1, [0.0; 4])
            };
            let [Some(whole), Some(open), Some(covered), Some(body)] =
                [pixel(false, once()), pixel(false, pick()), pixel(true, pick()), pixel(true, None)]
            else {
                crate::test_env::skip_unless_required(crate::test_env::required(), &"no GPU adapter");
                return;
            };
            assert!(whole[0].abs_diff(body[0]) > 40, "the fill and the body differ: {whole:?}, {body:?}");
            for i in 0..3 {
                let [whole, open, covered, body] = [whole, open, covered, body].map(|p| f64::from(p[i]));
                assert!((open - whole).abs() <= 2.0, "whole in the open (oit {oit}, channel {i}): {open}, expected {whole}");
                let quarter = body + (whole - body) * 64.0 / 255.0;
                assert!((covered - quarter).abs() <= 2.0, "faint under a body (oit {oit}, channel {i}): {covered}, expected {quarter}");
            }
        }
    }

    /// The sketch an Extrude grows from, drawn on top (its lines in `overlay`), stays over the
    /// preview of the extrude while its profile is picked and x-rayed: the preview's faces drawn
    /// again over the pick came after the sketch's lines and covered them, so the sketch went as
    /// soon as the window opened (owner, 0.67). The preview still covers the x-rayed fill itself.
    /// Skipped without a GPU.
    #[test]
    fn a_sketch_drawn_on_top_stays_over_the_preview_of_its_x_rayed_profile() {
        let square = |sc: &mut GpuScene, z: f32, colour: [u8; 4], xray: bool| {
            let c = sc.color(colour);
            let at = |x: f32, y: f32| [x, y, z];
            for t in [[at(-9.0, -9.0), at(9.0, -9.0), at(9.0, 9.0)], [at(-9.0, -9.0), at(9.0, 9.0), at(-9.0, 9.0)]] {
                for p in t {
                    if xray {
                        sc.xray_tri(p, [0.0, 0.0, 1.0], c);
                    } else {
                        sc.tri(p, [0.0, 0.0, 1.0], c);
                    }
                }
            }
        };
        // The face the sketch lies on, at z 0 (the eye looks down from +z).
        let model = || {
            let mut sc = GpuScene::default();
            square(&mut sc, 0.0, [128, 128, 128, 255], false);
            sc
        };
        // The sketch: a thick red line across the middle, on the face, drawn on top.
        let sketch = |line: bool| {
            let mut sc = GpuScene::default();
            if line {
                let red = sc.color([255, 0, 0, 255]);
                sc.line([-9.0, 0.0, 0.0], [9.0, 0.0, 0.0], red, 6.0, true);
            }
            sc
        };
        // The picked profile, x-rayed, just above the face, and the preview's top face 5 mm up.
        let pick = || {
            let mut sc = GpuScene::default();
            square(&mut sc, 0.1, [255, 128, 0, 160], true);
            Some(sc)
        };
        let preview = || {
            let mut sc = GpuScene::default();
            square(&mut sc, 5.0, [0, 0, 255, 255], false);
            Some(sc)
        };
        let Ok(_) = crate::open_headless(crate::test_env::policy()) else {
            crate::test_env::skip_unless_required(crate::test_env::required(), &"no GPU adapter");
            return;
        };
        for oit in [false, true] {
            let pixel = |line: bool, layers: [Option<GpuScene>; 2]| {
                middle_pixel_with_layers(wgpu::TextureFormat::Rgba8Unorm, None, model(), sketch(line), layers, oit, 1, [0.0; 4])
            };
            let Some(preview_alone) = pixel(false, [pick(), preview()]) else {
                eprintln!("skipping: no GPU adapter");
                return;
            };
            let unpicked = pixel(true, [None, preview()]).expect("drawn");
            let picked = pixel(true, [pick(), preview()]).expect("drawn");
            assert_ne!(unpicked, preview_alone, "oit {oit}: the sketch on top shows over the preview: {unpicked:?}");
            assert_eq!(picked, unpicked, "oit {oit}: picking its profile leaves the sketch on top of the preview: {picked:?} vs {unpicked:?}");
            assert!(picked[0] > 200 && picked[2] < 60, "oit {oit}: the middle pixel is the sketch's red: {picked:?}");
        }
    }

    /// #32073: the ground shadow keeps its GPU buffers from frame to frame. A part placed twice
    /// casts it; the coverage is worked out again for each new section plane, and every time it
    /// writes into the buffers it has (the quad's and the placements'), so a software WebGPU
    /// adapter never runs out of them. Skipped without a GPU.
    #[test]
    fn the_ground_shadow_keeps_its_buffers_from_frame_to_frame() {
        let Ok((_, device, queue)) = crate::open_headless(crate::test_env::policy()) else {
            crate::test_env::skip_unless_required(crate::test_env::required(), &"no GPU adapter");
            return;
        };
        let mesh = cad_mesh::Mesh {
            positions: vec![Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0), Vec3::new(0.0, 10.0, 0.0), Vec3::new(0.0, 0.0, 10.0)],
            normals: vec![Vec3::Z; 4],
            triangles: vec![[0, 1, 2], [0, 1, 3], [0, 2, 3], [1, 2, 3]],
            tri_face: vec![0; 4],
            ..Default::default()
        };
        // One part placed once at each x, as one instanced draw.
        let placed = |xs: &[f32]| {
            let mut part = InstancedMesh {
                key: 1,
                tris: Arc::new(SharedTris::new(&mesh)),
                instances: Vec::new(),
                look: InstanceLook::Opaque,
                levels: Vec::new(),
                closed: true,
                edges: None,
            };
            let mut scene = GpuScene::default();
            let color = scene.color([150, 150, 150, 255]);
            for x in xs {
                part.place([[1.0, 0.0, 0.0, *x], [0.0, 1.0, 0.0, -5.0], [0.0, 0.0, 1.0, 1.0]], color);
            }
            scene.instanced.push(part);
            let bounds = solidcraft_viewport::vec::Bounds { min: Vec3::new(-15.0, -5.0, 1.0), max: Vec3::new(15.0, 5.0, 11.0) };
            let projection = ground_shadow::Projection::new(bounds, 0.0, &solidcraft_viewport::Camera::default(), 0.3, Vec::new());
            scene.projected_shadow = Some(Arc::new(projection.expect("the shadow's projection")));
            scene
        };
        let target = GpuTarget { format: wgpu::TextureFormat::Rgba8Unorm, depth: None, samples: 1, tess: false, oit: false, edges: false };
        let mut renderer = Renderer::new(&device, target, None);
        let mut frame = test_frame(placed(&[-15.0, 5.0]), 1.0);
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut made = Vec::new();
        for x in [0.0, 0.2, 0.4, 0.6, 0.8] {
            frame.clip[0] = [1.0, 0.0, 0.0, x];
            render_frame(&mut renderer, &device, &queue, &frame, false);
            made.push(renderer.pic.shadow.as_ref().map(|s| s.kept.made));
        }
        let error = pollster::block_on(scope.pop());
        assert!(error.is_none(), "the frames are drawn without a validation error: {error:?}");
        // A kept buffer may be made again once, larger, as the first frames fill it; after that
        // each frame writes into the buffers it has (before #32073, two more each frame).
        assert!(made.iter().all(|m| m.is_some_and(|m| (2..=3).contains(&m))), "{made:?}");
        assert!(made[1..].windows(2).all(|w| w[0] == w[1]), "no buffer made once settled: {made:?}");

        // #32530: a part placed three times has a placements buffer (192 bytes) large enough for
        // the quad (144). On the first frame of a fresh shadow the quad was written into that
        // draw's buffer, so the mask pass took the quad's corners as placements.
        let mut renderer = Renderer::new(&device, target, None);
        render_frame(&mut renderer, &device, &queue, &test_frame(placed(&[-15.0, -5.0, 5.0]), 1.0), false);
        let shadow = renderer.pic.shadow.as_ref().expect("the ground shadow is drawn");
        assert!(!shadow.kept.first_is_shared(), "the quad has a buffer of its own on a fresh shadow");
        assert_eq!(shadow.kept.made, 2, "one buffer for the quad, one for the placements");
    }

    /// #42956 review: a mesh drawn in several looks has its edges drawn with one of its parts. That
    /// part's placement is in view where any of the edges are, not only where its own triangles are.
    #[test]
    fn a_placement_is_in_view_where_its_edges_reach() {
        let (a, b, c) = (Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        let far = Vec3::new(40.0, -2.0, 7.0);
        let mesh = cad_mesh::Mesh {
            positions: vec![a, b, c],
            normals: vec![Vec3::Z; 3],
            triangles: vec![[0, 1, 2]],
            tri_face: vec![0],
            edges: vec![vec![a, b], vec![b, far], vec![a, Vec3::new(0.0, 0.0, 900.0)]],
            ..Default::default()
        };
        let tris = SharedTris::new(&mesh).bounds;
        let edges = SharedEdges::new(&mesh, |i| i < 2, Vec::new()).bounds;
        assert_eq!(edges, Some([[0.0, -2.0, 0.0], [40.0, 0.0, 7.0]]), "the shown edges alone");
        assert_eq!(round_both(tris, edges), [[0.0, -2.0, 0.0], [40.0, 1.0, 7.0]]);
        assert_eq!(round_both(tris, SharedEdges::new(&mesh, |_| false, Vec::new()).bounds), tris);
        let unknown = round_both([[f32::NAN; 3]; 2], edges);
        assert!(unknown.iter().flatten().all(|x| x.is_nan()), "a box of no finite size stays one: {unknown:?}");
    }

    /// #25519: the eye looks down on an edge at an inner corner of a face that looks down, as where
    /// a boss meets the underside of a plate. Its body hides it, so it is not drawn, from a block
    /// and from a part's shared edges alike. It is where the edge's colour does not say the body is
    /// drawn solid, where a section may open the body, and where the part is placed mirrored, its
    /// face looking up. Skipped without a GPU, unless one is required.
    #[test]
    fn an_edge_its_solid_body_hides_is_not_drawn() {
        let (_, device, queue) = match crate::open_headless(crate::test_env::policy()) {
            Ok(opened) => opened,
            Err(e @ crate::GpuError::NoAdapter(_)) if crate::test_env::skip_unless_required(crate::test_env::required(), &e) => return,
            Err(e) => panic!("the edge check needs a GPU: {e}"),
        };
        let edges = edges::supported(&device);
        let sides = solidcraft_viewport::EdgeSides { normals: [Vec3::new(0.0, 0.0, -1.0), Vec3::ZERO], inner: true };
        let (a, b) = (Vec3::new(-3.0, 0.0, 0.0), Vec3::new(3.0, 0.0, 0.0));
        let palette = |solid: bool| {
            let mut p = Palette::with_stable(vec![[0, 0, 255, 255], [255, 0, 0, 255]]);
            p.set_solid(PaletteIndex(1), solid);
            p
        };
        let block = |solid: bool| {
            let mut sc = GpuScene::with_palette(palette(solid));
            let mut out = BlockBuilder::default();
            out.sided_line(a.to_f32(), b.to_f32(), PaletteIndex(1), sided_width(&sides, false));
            sc.blocks.push(SceneBlock { key: 1, bytes: out.freeze() });
            sc
        };
        let mesh = cad_mesh::Mesh {
            positions: vec![a, b, Vec3::Y],
            normals: vec![Vec3::Z; 3],
            triangles: vec![[0, 1, 2]],
            tri_face: vec![0],
            edges: vec![vec![a, b]],
            edge_faces: vec![vec![0]],
            ..Default::default()
        };
        let placed = |solid: bool, up: f32| {
            let mut part = InstancedMesh {
                key: 1,
                tris: Arc::new(SharedTris::new(&mesh)),
                instances: Vec::new(),
                look: InstanceLook::Opaque,
                levels: Vec::new(),
                closed: true,
                edges: Some(Arc::new(SharedEdges::sided(&mesh, |_| true, Vec::new(), &[Some(sides)]))),
            };
            let rows = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, up, 0.0]];
            part.place_edged(rows, PaletteIndex(0), PaletteIndex(1), PaletteIndex(1));
            let mut sc = GpuScene::with_palette(palette(solid));
            sc.instanced.push(part);
            sc
        };
        let target = GpuTarget { format: wgpu::TextureFormat::Rgba8Unorm, depth: None, samples: 1, tess: false, oit: false, edges };
        let drawn = |scene: GpuScene, cut: bool| {
            let mut r = Renderer::new(&device, target, None);
            let mut frame = test_frame(scene, 1.0);
            if cut {
                frame.clip[0] = [0.0, 0.0, 1.0, 50.0];
            }
            render_frame(&mut r, &device, &queue, &frame, false).as_chunks::<4>().0.iter().any(|p| p[0] > 200 && p[1] < 200)
        };
        assert!(!drawn(block(true), false), "hidden by its body");
        assert!(drawn(block(false), false), "a body not drawn solid");
        assert!(drawn(block(true), true), "with a section");
        if !edges {
            eprintln!("skipping the shared edges: this device does not draw them");
            return;
        }
        assert!(!drawn(placed(true, 1.0), false), "a placement's edge hidden by its body");
        assert!(drawn(placed(false, 1.0), false), "a placement not drawn solid");
        assert!(drawn(placed(true, 1.0), true), "a placement with a section");
        assert!(drawn(placed(true, -1.0), false), "mirrored, its face looks up");
    }

    /// A flat colour comes out as the same bytes whether the window's surface is sRGB or not,
    /// near black too: the shader decodes for an sRGB surface with sRGB's straight segment, which
    /// the surface's encoding then undoes. Without that segment, 1/255 showed as 13/255.
    /// Skipped without a GPU.
    #[test]
    fn a_dark_colour_shows_the_same_on_an_srgb_surface() {
        let marker = |grey: u8| {
            let mut sc = GpuScene::with_palette(Palette::with_stable(vec![[grey, grey, grey, 255]]));
            let mut b = BlockBuilder::default();
            b.marker([0.0, 0.0, 0.0], PaletteIndex(0), 8.0, false);
            sc.blocks.push(SceneBlock { key: 1, bytes: b.freeze() });
            sc
        };
        for grey in [1u8, 3, 8, 10, 11, 64, 128, 250] {
            let on = |format| middle_pixel_on(format, marker(grey), GpuScene::default(), false, 1, [0.0; 4]);
            let Some(plain) = on(wgpu::TextureFormat::Rgba8Unorm) else {
                eprintln!("skipping: no GPU adapter");
                return;
            };
            let srgb = on(wgpu::TextureFormat::Rgba8UnormSrgb).unwrap_or_default();
            assert_eq!(plain[..3], [grey; 3], "the plain surface shows the colour as given");
            for (s, p) in srgb.iter().zip(&plain).take(3) {
                assert!(s.abs_diff(*p) <= 1, "{grey}/255 on an sRGB surface: {srgb:?}, on a plain one: {plain:?}");
            }
        }
    }

    /// A PBR triangle seen from its back: black with a one-sided material (no light reaches the
    /// side its normal turns from), lit as its front with a two-sided one (an open sheet's back).
    #[test]
    fn a_two_sided_material_lights_the_back_of_a_face() {
        let scene = |two_sided: bool| {
            let mut b = BlockBuilder::default();
            // In z = 0, its normal away from the eye at +Z.
            b.triangle([[-20.0, -20.0, 0.0], [20.0, -20.0, 0.0], [0.0, 20.0, 0.0]], [[0.0, 0.0, -1.0]; 3], PaletteIndex(0), TriClass::Pbr);
            let material = Material { base: [0.6, 0.6, 0.6], metallic: 0.0, roughness: 0.6, ior: 1.5, pbr: true, two_sided, ..Material::default() };
            GpuScene {
                palette: Arc::new(Palette::with_stable(vec![[150, 150, 150, 255]]).with_materials(vec![material])),
                blocks: vec![SceneBlock { key: 3, bytes: b.freeze() }],
                ..GpuScene::default()
            }
        };
        let Some(one_sided) = middle_pixel(scene(false), false) else {
            eprintln!("skipping: no GPU adapter");
            return;
        };
        let lit = |p: [u8; 4]| p[0].max(p[1]).max(p[2]);
        assert!(lit(one_sided) < 8, "a one-sided back is unlit: {one_sided:?}");
        let two_sided = middle_pixel(scene(true), false).unwrap_or_default();
        assert!(lit(two_sided) > 40, "a two-sided back is lit as its front: {two_sided:?}");
    }

    /// A triangle with values writes them after its palette index, and one without writes
    /// `NO_VALUE` there; the stride stays `TRI_SIZE`.
    #[test]
    fn a_triangle_keeps_its_values_after_its_colour() {
        let mut b = BlockBuilder::default();
        let p = [[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        b.triangle_values(p, [[0.0, 0.0, 1.0]; 3], [-1.0, 0.0, 1.0], PaletteIndex(5), TriClass::Opaque);
        b.triangle(p, [[0.0, 0.0, 1.0]; 3], PaletteIndex(6), TriClass::Opaque);
        let bytes = b.freeze();
        let v = &bytes.vertices;
        assert_eq!(v.len(), 6 * TRI_SIZE);
        let word = |vertex: usize, at: usize| u32::from_le_bytes(v[vertex * TRI_SIZE + at..vertex * TRI_SIZE + at + 4].try_into().unwrap());
        assert_eq!((word(0, TRI_COLOR_AT), word(3, TRI_COLOR_AT)), (5, 6));
        assert_eq!([0, 1, 2].map(|k| f32::from_bits(word(k, TRI_VALUE_AT))), [-1.0, 0.0, 1.0]);
        assert_eq!([3, 4, 5].map(|k| word(k, TRI_VALUE_AT)), [NO_VALUE; 3]);
    }

    /// W73: a weld bead's texture is a picture laid over its face the way a decal is
    /// ([`GpuScene::images`], [`bead_texture`]): darker on a ripple's stop line, in its bands'
    /// colour with bands; a face without it is drawn plain; a see-through face (a ghost preview)
    /// shows it too. Skipped without a GPU.
    ///
    /// The same numbers and the same point as when every face shader drew the texture: the middle
    /// of the picture at 98.4 mm along, 0.92 of the way through a 20 mm ripple, where the stop
    /// line is inked fully (`smoothstep(0.74, 0.89, f) * (1 - smoothstep(0.95, 1, f))` is 1).
    /// The line covers 0.62 of the face in black (the face's brightness 0.39 is past 0.28), so
    /// the blue channel loses about 0.62 of itself, well over 20 of 255 (`bead_texture`'s own
    /// test pins the coverage). The bands' red covers 0.8 of the face's blue. Without the image
    /// nothing changes, as without places before.
    #[test]
    fn a_bead_s_texture_is_drawn_as_a_picture_over_its_face() {
        let p = [[-20.0_f32, -20.0, 0.0], [20.0, -20.0, 0.0], [0.0, 20.0, 0.0]];
        let along = [78.4_f32, 118.4, 98.4];
        let image = |numbers: [f32; 12], face: [u8; 3]| {
            let tile = bead_texture::bake(&numbers, face);
            let tri = [0, 1, 2].map(|k| {
                let [s, t] = tile.uv([along[k], 0.0]);
                [p[k][0], p[k][1], p[k][2], s, t]
            });
            GpuImage {
                id: bead_texture::tile_key(&numbers, face),
                version: 1,
                size: tile.size,
                rgba: tile.rgba,
                corners: [[0.0; 3]; 4],
                opacity: 1.0,
                region: Some(Arc::new(vec![tri])),
                moved_by: Vec::new(),
                tiled: true,
            }
        };
        let scene = |numbers: Option<[f32; 12]>, rgba: [u8; 4], class: TriClass| {
            let mut b = BlockBuilder::default();
            b.triangle(p, [[0.0, 0.0, 1.0]; 3], PaletteIndex(0), class);
            GpuScene {
                palette: Arc::new(Palette::with_stable(vec![rgba])),
                blocks: vec![SceneBlock { key: 3, bytes: b.freeze() }],
                images: numbers.map(|n| image(n, [rgba[0], rgba[1], rgba[2]])).into_iter().collect(),
                ..GpuScene::default()
            }
        };
        let blue = [47, 111, 191, 255];
        let Some(plain) = middle_pixel(scene(None, blue, TriClass::Opaque), false) else {
            eprintln!("skipping: no GPU adapter");
            return;
        };
        let pixel = |numbers: [f32; 12]| middle_pixel(scene(Some(numbers), blue, TriClass::Opaque), false).unwrap_or_default();
        let ripple = [1.0, 20.0, 0.0, 0.0, 0.0, 3.0, 1.0, 0.0, 0.0, 0.0, 0.35, 10.0];
        let line = pixel(ripple);
        assert!(line[2] + 20 < plain[2], "the stop line is darker: {line:?}, plain {plain:?}");
        let red = 0xE0_20_20 as f32;
        let banded = pixel([7.0, red, red, red, red, red, red, red, 0.0, 0.0, 0.35, 10.0]);
        assert!(banded[0] > banded[2], "the middle takes the bands' colour: {banded:?}");
        // a ghost preview's see-through bead shows it too
        let ghost = [255, 214, 10, 150];
        let see_through = |numbers: Option<[f32; 12]>| middle_pixel(scene(numbers, ghost, TriClass::Glass), false).unwrap_or_default();
        let (with, without) = (see_through(Some(ripple)), see_through(None));
        assert!(with[0] + 20 < without[0], "the stop line shows on a see-through bead: {with:?}, without {without:?}");
    }

    /// A tiled picture repeats along: a point a whole picture further along the bead reads the
    /// same place on it.
    #[test]
    fn a_bead_tile_repeats_along_the_bead() {
        let tile = bead_texture::bake(&[1.0, 2.0, 0.1, 0.5, 0.2, 2.0, 0.8, 0.0, 0.0, 0.0, 0.35, 4.0], [120, 120, 120]);
        let [s0, t0] = tile.uv([3.0, 0.25]);
        let [s1, t1] = tile.uv([3.0 + tile.length_mm, 0.25]);
        assert!((s1 - s0 - 1.0).abs() < 1e-5 && t0 == t1, "{s0} {s1}");
        assert!((t0 - 0.625).abs() < 1e-6);
    }

    /// A product preview frame (`Frame::product == true`) draws `Frame::images` quads (such as
    /// face decals and live plugin screens) over product faces, rather than filtering them out.
    #[test]
    fn product_frame_draws_frame_images_over_product_faces() {
        const SIZE: u32 = 64;
        let Ok((_, device, queue)) = crate::open_headless(crate::test_env::policy()) else {
            eprintln!("skipping: no GPU adapter");
            return;
        };
        let depth = crate::depth_format(&device, true);
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let render = |images: Vec<GpuImage>| {
            let mut r = Renderer::new(&device, GpuTarget { format, depth: Some(depth), samples: 1, tess: false, oit: false, edges: false }, None);
            let mut b = BlockBuilder::default();
            let p = [[-20.0_f32, -20.0, 0.0], [20.0, -20.0, 0.0], [0.0, 20.0, 0.0]];
            b.triangle(p, [[0.0, 0.0, 1.0]; 3], PaletteIndex(0), TriClass::Opaque);
            let scene = GpuScene {
                palette: Arc::new(Palette::with_stable(vec![[40, 80, 210, 255]])),
                blocks: vec![SceneBlock { key: 7, bytes: b.freeze() }],
                ..GpuScene::default()
            };
            let frame = Frame {
                hover_body: None,
                product_lights: None,
                product: true,
                upload_error: None,
                key: 1,
                slot: Arc::new(Mutex::new(Some(scene))),
                sketch_key: 0,
                sketch_slot: Default::default(),
                grid_key: 0,
                grid_slot: Default::default(),
                hl_key: 0,
                hl_slot: Default::default(),
                pv_key: 0,
                pv_slot: Default::default(),
                pv_hide: false,
                preview_bounds: None,
                view_proj: [[0.1, 0.0, 0.0, 0.0], [0.0, 0.1, 0.0, 0.0], [0.0, 0.0, -0.01, 0.0], [0.0, 0.0, 0.5, 1.0]],
                turned_depth: None,
                back: [0.0, 0.0, 1.0],
                size_px: [SIZE as f32; 2],
                clip: [[0.0; 4]; super::MAX_SECTION_PLANES],
                clip_hatch: [0; super::MAX_SECTION_PLANES],
                cap: [0.0; 4],
                images,
                clouds: Vec::new(),
                analysis: [0.0; 8],
                analysis_colors: [0.0; 44],
                access: None,
                outline: false,
                eye: [0.0, 0.0, 100.0, 0.0],
                ao_radius: 0.0,
                ao_samples: crate::view::AO_SAMPLES,
                coarse_lod_px: None,
                edge_px: crate::view::EDGE_PX,
                occlusion: false,
                sky: [0.0; 4],
                ssaa: 1.0,
                hover_tint: [0.0; 3],
                selection_all: false,
                selection_tint: [0.0; 3],
                hatch: Default::default(),
                moving: None,
                motions: Default::default(),
                ground: None,
            };
            let bytes = render_frame(&mut r, &device, &queue, &frame, true);
            let i = ((SIZE / 2) * SIZE + (SIZE / 2)) as usize * 4;
            [bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]
        };
        let plain = render(Vec::new());
        assert!(plain[2] > plain[0], "plain product face should be blue, got {plain:?}");
        let decal = GpuImage {
            id: 42,
            version: 1,
            size: [2, 2],
            rgba: Arc::new([230, 30, 30, 255].repeat(4)),
            corners: [[-10.0, -10.0, 0.0], [10.0, -10.0, 0.0], [10.0, 10.0, 0.0], [-10.0, 10.0, 0.0]],
            opacity: 1.0,
            region: None,
            moved_by: Vec::new(),
            tiled: false,
        };
        let with_decal = render(vec![decal]);
        assert!(
            u16::from(with_decal[0]) > u16::from(with_decal[2]) + 80,
            "product frame must draw decal quad pixels: plain={plain:?}, with_decal={with_decal:?}"
        );
    }

    /// A product scene whose PBR material changes (the same blocks, another material table)
    /// uploads the changed material rows and no geometry.
    #[test]
    fn a_material_edit_uploads_material_rows_only() {
        let Ok((_, device, queue)) = crate::open_headless(crate::test_env::policy()) else { return };
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let mut r = Renderer::new(
            &device,
            GpuTarget { format, depth: Some(crate::depth_format(&device, true)), samples: 1, tess: false, oit: false, edges: false },
            None,
        );
        let mut b = BlockBuilder::default();
        b.triangle([[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], [[0.0, 0.0, 1.0]; 3], PaletteIndex(0), TriClass::Pbr);
        let bytes = b.freeze();
        let material = |roughness: f32| Material {
            base: [0.5, 0.3, 0.2],
            metallic: 1.0,
            roughness,
            ior: 1.5,
            pbr: true,
            two_sided: false,
            turn: None,
            sphere: false,
            cone: None,
        };
        let scene = |m: Material| GpuScene {
            palette: Arc::new(Palette::with_stable(vec![[180, 120, 70, 255]]).with_materials(vec![m])),
            blocks: vec![SceneBlock { key: 3, bytes: bytes.clone() }],
            ..GpuScene::default()
        };
        let take = |r: &mut Renderer, key: u64, sc: GpuScene| {
            let slot: SceneSlot = Arc::new(Mutex::new(Some(sc)));
            let uploaded = r.product.take(&device, &queue, &r.uniform, &r.uniform_bgl, key, &slot, None, false);
            assert!(uploaded.is_ok(), "the scene uploads: {uploaded:?}");
            r.product.uploads
        };
        let first = take(&mut r, 1, scene(material(0.2)));
        assert!(first.geometry > 0 && first.palette > 0, "the first scene uploads its block and tables: {first:?}");
        let edited = take(&mut r, 2, scene(material(0.6)));
        assert_eq!(edited.geometry, 0, "a material edit uploads no geometry: {edited:?}");
        assert_eq!(edited.palette, u64::from(MATERIAL_TEXEL_ROWS * PALETTE_WIDTH * 16), "one row of materials (its texel rows): {edited:?}");
    }

    /// A PBR face takes its own material whatever row of the palette its entry is in: past the
    /// first row (2048 entries) it is drawn as it is in the first, as built triangles and as a
    /// placement of shared ones, and not as the entry in the same column of the first row.
    #[test]
    fn a_material_past_the_palettes_first_row_is_the_entry_s_own() {
        let p = [[-20.0_f32, -20.0, 0.0], [20.0, -20.0, 0.0], [0.0, 20.0, 0.0]];
        let mesh = cad_mesh::Mesh {
            positions: p.map(|[x, y, z]| Vec3::new(f64::from(x), f64::from(y), f64::from(z))).to_vec(),
            normals: vec![Vec3::new(0.0, 0.0, 1.0); 3],
            triangles: vec![[0, 1, 2]],
            tri_face: vec![0],
            ..Default::default()
        };
        let tris = Arc::new(SharedTris::new(&mesh));
        let finish = |base: [f32; 3]| Material { base, metallic: 0.0, roughness: 0.6, ior: 1.5, pbr: true, ..Default::default() };
        let (blue, red) = (finish([0.05, 0.1, 0.8]), finish([0.8, 0.05, 0.05]));
        // Entry `at` is blue and every other one red.
        let scene = |at: u32, placed: bool| {
            let entries = 2 * PALETTE_WIDTH as usize;
            let mut materials = vec![red; entries];
            materials[at as usize] = blue;
            let mut sc = GpuScene {
                palette: Arc::new(Palette::with_stable(vec![[128, 128, 128, 255]; entries]).with_materials(materials)),
                ..GpuScene::default()
            };
            if placed {
                let mut inst = InstancedMesh {
                    key: 1,
                    tris: tris.clone(),
                    instances: Vec::new(),
                    look: InstanceLook::Pbr,
                    levels: Vec::new(),
                    closed: true,
                    edges: None,
                };
                inst.place([[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]], PaletteIndex(at));
                sc.instanced = vec![inst];
            } else {
                let mut b = BlockBuilder::default();
                b.triangle(p, [[0.0, 0.0, 1.0]; 3], PaletteIndex(at), TriClass::Pbr);
                sc.blocks = vec![SceneBlock { key: 3, bytes: b.freeze() }];
            }
            sc
        };
        for placed in [false, true] {
            let Some(first) = middle_pixel(scene(5, placed), false) else {
                eprintln!("skipping: no GPU adapter");
                return;
            };
            assert!(first[2] > first[0].saturating_add(60), "placed {placed}: blue in the first row: {first:?}");
            let past = middle_pixel(scene(PALETTE_WIDTH + 5, placed), false);
            assert_eq!(past, Some(first), "placed {placed}: and past it");
        }
    }

    /// #20870: what a section's crossing count, fill and cap draw of a block
    /// ([`BlockBytes::closed`]) is every opaque and see-through triangle of its closed bodies,
    /// so a see-through body's cut is capped and a body with faces of both kinds still closes;
    /// faded triangles and open bodies' triangles stay out.
    #[test]
    fn a_blocks_closed_runs_hold_its_closed_bodies_see_through_triangles_too() {
        let tri = [[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let mut b = BlockBuilder::default();
        for class in [TriClass::Opaque, TriClass::Glass, TriClass::Faded, TriClass::Glass] {
            b.triangle(tri, [[0.0, 0.0, 1.0]; 3], PaletteIndex(0), class);
        }
        b.open_body(true);
        for class in [TriClass::Opaque, TriClass::Glass] {
            b.triangle(tri, [[0.0, 0.0, 1.0]; 3], PaletteIndex(0), class);
        }
        let bytes = b.freeze();
        assert_eq!(*bytes.closed, vec![0..6, 9..12], "the closed body's opaque and see-through triangles");
        assert_eq!(*bytes.glass, vec![3..6, 9..12, 15..18]);
    }

    /// Without order-independent transparency, the sorted glass stream is kept while the blocks'
    /// see-through triangles stay the same: a colour edit (a new palette) uploads palette rows
    /// and no geometry; a class change rebuilds the stream.
    #[test]
    fn a_colour_edit_keeps_the_sorted_glass_stream() {
        let Ok((_, device, queue)) = crate::open_headless(crate::test_env::policy()) else { return };
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let mut r = Renderer::new(
            &device,
            GpuTarget { format, depth: Some(crate::depth_format(&device, true)), samples: 1, tess: false, oit: false, edges: false },
            None,
        );
        let mut palette = Palette::with_stable(vec![[200, 0, 0, 128]]);
        let mut b = BlockBuilder::default();
        b.triangle([[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], [[0.0, 0.0, 1.0]; 3], PaletteIndex(0), TriClass::Glass);
        let bytes = b.freeze();
        let scene = |palette: &Palette, bytes: &Arc<BlockBytes>| GpuScene {
            palette: Arc::new(palette.clone()),
            blocks: vec![SceneBlock { key: 7, bytes: bytes.clone() }],
            ..GpuScene::default()
        };
        let take = |r: &mut Renderer, key: u64, sc: GpuScene| {
            let slot: SceneSlot = Arc::new(Mutex::new(Some(sc)));
            r.pic.model.take(&device, &queue, &r.uniform, &r.uniform_bgl, key, &slot, None, false).unwrap();
            r.pic.model.uploads
        };
        let first = take(&mut r, 1, scene(&palette, &bytes));
        assert_eq!(first.geometry, (2 * 3 * TRI_SIZE) as u64, "the block's vertices and the sorted stream: {first:?}");
        palette.set(PaletteIndex(0), [0, 0, 200, 128]);
        let colour = take(&mut r, 2, scene(&palette, &bytes));
        assert_eq!(colour.geometry, 0, "a colour edit keeps the stream: {colour:?}");
        assert!(colour.palette > 0, "and writes the palette: {colour:?}");
        let mut b = BlockBuilder::default();
        b.triangle([[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], [[0.0, 0.0, 1.0]; 3], PaletteIndex(0), TriClass::Opaque);
        let opaque = take(&mut r, 3, scene(&palette, &b.freeze()));
        assert!(opaque.geometry > 0, "new block geometry is uploaded: {opaque:?}");
        let back = take(&mut r, 4, scene(&palette, &bytes));
        assert!(back.geometry >= (3 * TRI_SIZE) as u64, "the stream is rebuilt when the see-through set changes: {back:?}");
    }

    /// The middle pixel of `scene` drawn looking down -Z (x, y in -10..10) into a 64 × 64 frame,
    /// with order-independent transparency (`oit`) or with the see-through triangles sorted.
    /// `None` without a GPU adapter.
    fn middle_pixel(scene: GpuScene, oit: bool) -> Option<[u8; 4]> {
        middle_pixel_with_samples(scene, oit, 1)
    }

    fn middle_pixel_with_samples(scene: GpuScene, oit: bool, samples: u32) -> Option<[u8; 4]> {
        middle_pixel_in_slots_with_samples(scene, GpuScene::default(), oit, samples)
    }

    fn middle_pixel_in_slots_with_samples(scene: GpuScene, sketch: GpuScene, oit: bool, samples: u32) -> Option<[u8; 4]> {
        middle_pixel_cut(scene, sketch, oit, samples, [0.0; 4])
    }

    /// [`middle_pixel_in_slots_with_samples`] with a section cut (`Frame::clip`).
    fn middle_pixel_cut(scene: GpuScene, sketch: GpuScene, oit: bool, samples: u32, clip: [f32; 4]) -> Option<[u8; 4]> {
        middle_pixel_on(wgpu::TextureFormat::Rgba8Unorm, scene, sketch, oit, samples, clip)
    }

    /// [`middle_pixel_cut`] into a target of `format`.
    fn middle_pixel_on(format: wgpu::TextureFormat, scene: GpuScene, sketch: GpuScene, oit: bool, samples: u32, clip: [f32; 4]) -> Option<[u8; 4]> {
        middle_pixel_on_depth(format, None, scene, sketch, oit, samples, clip)
    }

    /// [`middle_pixel_on`] with an optional explicit depth format (to test both reversed and
    /// standard depth buffers).
    fn middle_pixel_on_depth(
        format: wgpu::TextureFormat,
        depth_override: Option<wgpu::TextureFormat>,
        scene: GpuScene,
        sketch: GpuScene,
        oit: bool,
        samples: u32,
        clip: [f32; 4],
    ) -> Option<[u8; 4]> {
        middle_pixel_with_layers(format, depth_override, scene, sketch, [None, None], oit, samples, clip)
    }

    /// [`middle_pixel_on_depth`] with a highlight scene and a preview scene (`[highlight, preview]`).
    #[allow(clippy::too_many_arguments)]
    fn middle_pixel_with_layers(
        format: wgpu::TextureFormat,
        depth_override: Option<wgpu::TextureFormat>,
        scene: GpuScene,
        sketch: GpuScene,
        layers: [Option<GpuScene>; 2],
        oit: bool,
        samples: u32,
        clip: [f32; 4],
    ) -> Option<[u8; 4]> {
        middle_pixel_with_grid(format, depth_override, scene, sketch, None, layers, oit, samples, clip)
    }

    /// [`middle_pixel_with_layers`] with a grid scene.
    #[allow(clippy::too_many_arguments)]
    fn middle_pixel_with_grid(
        format: wgpu::TextureFormat,
        depth_override: Option<wgpu::TextureFormat>,
        scene: GpuScene,
        sketch: GpuScene,
        grid: Option<GpuScene>,
        [highlight, preview]: [Option<GpuScene>; 2],
        oit: bool,
        samples: u32,
        clip: [f32; 4],
    ) -> Option<[u8; 4]> {
        const SIZE: u32 = 64;
        let (_, device, queue) = crate::open_headless(crate::test_env::policy()).ok()?;
        let depth = depth_override.unwrap_or_else(|| crate::depth_format(&device, true));
        let mut r = Renderer::new(&device, GpuTarget { format, depth: Some(depth), samples, tess: false, oit: false, edges: false }, None);
        assert!(r.oit.is_some(), "this device does order-independent transparency");
        if !oit {
            r.oit = None;
        }
        let frame = Frame {
            hover_body: None,
            product_lights: None,
            product: false,
            upload_error: None,
            key: 1,
            slot: Arc::new(Mutex::new(Some(scene))),
            sketch_key: 2,
            sketch_slot: Arc::new(Mutex::new(Some(sketch))),
            grid_key: if grid.is_some() { 5 } else { 0 },
            grid_slot: Arc::new(Mutex::new(grid)),
            hl_key: if highlight.is_some() { 3 } else { 0 },
            hl_slot: Arc::new(Mutex::new(highlight)),
            pv_key: if preview.is_some() { 4 } else { 0 },
            pv_slot: Arc::new(Mutex::new(preview)),
            pv_hide: false,
            preview_bounds: None,
            view_proj: [[0.1, 0.0, 0.0, 0.0], [0.0, 0.1, 0.0, 0.0], [0.0, 0.0, -0.01, 0.0], [0.0, 0.0, 0.5, 1.0]],
            turned_depth: None,
            back: [0.0, 0.0, 1.0],
            size_px: [SIZE as f32; 2],
            clip: {
                let mut planes = [[0.0; 4]; super::MAX_SECTION_PLANES];
                planes[0] = clip;
                planes
            },
            clip_hatch: [0; super::MAX_SECTION_PLANES],
            cap: [0.0; 4],
            images: Vec::new(),
            clouds: Vec::new(),
            analysis: [0.0; 8],
            analysis_colors: [0.0; 44],
            access: None,
            outline: false,
            eye: [0.0, 0.0, 100.0, 0.0],
            ao_radius: 0.0,
            ao_samples: crate::view::AO_SAMPLES,
            coarse_lod_px: None,
            edge_px: crate::view::EDGE_PX,
            occlusion: false,
            sky: [0.0; 4],
            ssaa: 1.0,
            hover_tint: [0.0; 3],
            selection_all: false,
            selection_tint: [0.0; 3],
            hatch: Default::default(),
            moving: None,
            motions: Default::default(),
            ground: None,
        };
        let texture = |format, usage, sample_count| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d { width: SIZE, height: SIZE, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let color = texture(format, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC, 1);
        let msaa = (samples > 1).then(|| texture(format, wgpu::TextureUsages::RENDER_ATTACHMENT, samples).create_view(&Default::default()));
        let depth_tex = texture(depth, wgpu::TextureUsages::RENDER_ATTACHMENT, samples);
        let (color_view, depth_view) = (color.create_view(&Default::default()), depth_tex.create_view(&Default::default()));
        let mut encoder = device.create_command_encoder(&Default::default());
        r.prepare(&device, &queue, &mut encoder, &frame);
        if !r.pic.model.see_through() && r.preview.glass.is_none() {
            assert!(r.pic.ss.is_none(), "opaque geometry and the ground shadow use the direct path");
        }
        {
            let mut pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: None,
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: msaa.as_ref().unwrap_or(&color_view),
                        depth_slice: None,
                        resolve_target: msaa.as_ref().map(|_| &color_view),
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::WHITE), store: wgpu::StoreOp::Store },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &depth_view,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(far_depth(reversed_depth(Some(depth)))),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: depth
                            .has_stencil_aspect()
                            .then_some(wgpu::Operations { load: wgpu::LoadOp::Clear(0), store: wgpu::StoreOp::Store }),
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                })
                .forget_lifetime();
            r.paint(&frame, &mut pass, [0.0, 0.0, SIZE as f32, SIZE as f32]);
        }
        let read = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(SIZE * SIZE * 4),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            color.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &read,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(SIZE * 4), rows_per_image: Some(SIZE) },
            },
            wgpu::Extent3d { width: SIZE, height: SIZE, depth_or_array_layers: 1 },
        );
        queue.submit([encoder.finish()]);
        read.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
        let bytes = read.slice(..).get_mapped_range().ok()?.to_vec();
        let at = ((SIZE / 2 * SIZE + SIZE / 2) * 4) as usize;
        bytes.get(at..at + 4).and_then(|p| p.try_into().ok())
    }

    /// Render `frame` through `r` into a fresh 64 × 64 target and read the pixels back.
    fn render_frame(r: &mut Renderer, device: &wgpu::Device, queue: &wgpu::Queue, frame: &Frame, with_depth: bool) -> Vec<u8> {
        render_frame_kind(r, device, queue, frame, with_depth, false, wgpu::Color::WHITE)
    }

    fn render_frame_kind(
        r: &mut Renderer,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &Frame,
        with_depth: bool,
        highlights: bool,
        background: wgpu::Color,
    ) -> Vec<u8> {
        const SIZE: u32 = 64;
        let depth = crate::depth_format(device, true);
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let texture = |format, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d { width: SIZE, height: SIZE, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let color = texture(format, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
        let color_view = color.create_view(&Default::default());
        let depth_tex = with_depth.then(|| texture(depth, wgpu::TextureUsages::RENDER_ATTACHMENT));
        let depth_view = depth_tex.as_ref().map(|t| t.create_view(&Default::default()));
        let mut encoder = device.create_command_encoder(&Default::default());
        if highlights {
            r.prepare_product_highlights(device, queue, &mut encoder, frame);
        } else {
            r.prepare(device, queue, &mut encoder, frame);
        }
        {
            let mut pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: None,
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &color_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(background), store: wgpu::StoreOp::Store },
                    })],
                    depth_stencil_attachment: depth_view.as_ref().map(|view| wgpu::RenderPassDepthStencilAttachment {
                        view,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(far_depth(reversed_depth(Some(depth)))),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: depth
                            .has_stencil_aspect()
                            .then_some(wgpu::Operations { load: wgpu::LoadOp::Clear(0), store: wgpu::StoreOp::Store }),
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                })
                .forget_lifetime();
            if highlights {
                r.paint_product_highlights(frame, &mut pass, [0.0, 0.0, SIZE as f32, SIZE as f32]);
            } else {
                r.paint(frame, &mut pass, [0.0, 0.0, SIZE as f32, SIZE as f32]);
            }
        }
        let read = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(SIZE * SIZE * 4),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            color.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &read,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(SIZE * 4), rows_per_image: Some(SIZE) },
            },
            wgpu::Extent3d { width: SIZE, height: SIZE, depth_or_array_layers: 1 },
        );
        queue.submit([encoder.finish()]);
        read.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        device.poll(wgpu::PollType::wait_indefinitely()).ok();
        read.slice(..).get_mapped_range().map(|b| b.to_vec()).unwrap_or_default()
    }

    /// A frame showing `scene` at a fixed view, `ssaa` times the viewport's pixels each way.
    fn test_frame(scene: GpuScene, ssaa: f32) -> Frame {
        const SIZE: u32 = 64;
        let none = || Arc::new(Mutex::new(None));
        Frame {
            hover_body: None,
            product_lights: None,
            product: false,
            upload_error: None,
            key: 1,
            slot: Arc::new(Mutex::new(Some(scene))),
            sketch_key: 0,
            sketch_slot: none(),
            grid_key: 0,
            grid_slot: Default::default(),
            hl_key: 0,
            hl_slot: none(),
            pv_key: 0,
            pv_slot: none(),
            pv_hide: false,
            preview_bounds: None,
            view_proj: [[0.1, 0.0, 0.0, 0.0], [0.0, 0.1, 0.0, 0.0], [0.0, 0.0, -0.01, 0.0], [0.0, 0.0, 0.5, 1.0]],
            turned_depth: None,
            back: [0.0, 0.0, 1.0],
            size_px: [SIZE as f32; 2],
            clip: [[0.0; 4]; super::MAX_SECTION_PLANES],
            clip_hatch: [0; super::MAX_SECTION_PLANES],
            cap: [0.0; 4],
            images: Vec::new(),
            clouds: Vec::new(),
            analysis: [0.0; 8],
            analysis_colors: [0.0; 44],
            access: None,
            hover_tint: [0.0; 3],
            selection_all: false,
            selection_tint: [0.0; 3],
            hatch: Default::default(),
            moving: None,
            motions: Default::default(),
            ground: None,
            outline: false,
            eye: [0.0, 0.0, 100.0, 0.0],
            ao_radius: 0.0,
            ao_samples: crate::view::AO_SAMPLES,
            coarse_lod_px: None,
            edge_px: crate::view::EDGE_PX,
            occlusion: false,
            sky: [0.0; 4],
            ssaa,
        }
    }

    #[test]
    fn ink_blends_fractional_coverage_and_clips_at_the_far_plane() {
        let (_, device, queue) = match crate::open_headless(crate::test_env::policy()) {
            Ok(opened) => opened,
            Err(error) if crate::test_env::skip_unless_required(crate::test_env::required(), &error) => return,
            Err(error) => panic!("required GPU unavailable: {error}"),
        };
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let depth = Some(crate::depth_format(&device, true));
        let mut renderer = Renderer::new(&device, GpuTarget { format, depth, samples: 1, tess: false, oit: false, edges: false }, None);
        let render = |renderer: &mut Renderer, key, strokes: &[([f32; 2], f32, [u8; 4])], with_depth| {
            let mut sketch = GpuScene::default();
            // The middle pixel's centre in the fixed 64 × 64 view.
            let y = -0.15625;
            for &([a, b], width, rgba) in strokes {
                let color = sketch.color(rgba);
                sketch.ink_path([[-2.0, y, a], [2.0, y, b]].into_iter(), color, width);
            }
            let mut frame = test_frame(GpuScene::default(), 1.0);
            frame.sketch_key = key;
            frame.sketch_slot = Arc::new(Mutex::new(Some(sketch)));
            render_frame(renderer, &device, &queue, &frame, with_depth)
        };
        let pixel = |bytes: &[u8], x: usize| {
            let at = (32 * 64 + x) * 4;
            <[u8; 4]>::try_from(&bytes[at..at + 4]).unwrap()
        };
        let red = [255, 0, 0, 255];
        let blue = [0, 0, 255, 255];
        let near_thin = ([20.0; 2], 0.25, red);
        let near_opaque = ([20.0; 2], 3.0, red);
        let far_opaque = ([-20.0; 2], 3.0, blue);
        let far_thin = ([-20.0; 2], 0.25, blue);
        let first = pixel(&render(&mut renderer, 1, &[near_thin, far_opaque], true), 32);
        assert!(first[0] > 50 && first[0] < 80 && first[1] < 5 && first[2] > 180, "red ink blends over blue: {first:?}");
        assert_eq!(first, pixel(&render(&mut renderer, 2, &[far_opaque, near_thin], true), 32));
        assert_eq!(pixel(&render(&mut renderer, 3, &[near_opaque, far_thin], true), 32), red);
        let both_thin = pixel(&render(&mut renderer, 4, &[near_thin, far_thin], true), 32);
        assert!(both_thin[0] < 220 && both_thin[2] < 220, "both thin strokes contribute: {both_thin:?}");

        let white = [255; 4];
        assert_eq!(pixel(&render(&mut renderer, 5, &[([-80.0; 2], 3.0, red)], true), 32), white);
        let crossing = render(&mut renderer, 6, &[([-80.0, 0.0], 3.0, red)], true);
        assert_eq!(pixel(&crossing, 26), white);
        assert_eq!(pixel(&crossing, 32), red);

        let mut renderer = Renderer::new(&device, GpuTarget { format, depth: None, samples: 1, tess: false, oit: false, edges: false }, None);
        assert_eq!(pixel(&render(&mut renderer, 7, &[far_opaque, near_thin], false), 32), first);
    }

    /// A raised line lying on a sloping face shows its whole width however finely the frame is
    /// supersampled. Face bias covers ordinary edges, but a thick highlight still needs its
    /// own lift on steep faces. Keep both the narrow Form line and the thick highlight covered.
    #[test]
    fn a_raised_line_on_a_sloping_face_stays_whole_when_supersampled() {
        let (_, device, queue) = match crate::open_headless(crate::test_env::policy()) {
            Ok(opened) => opened,
            Err(error) if crate::test_env::skip_unless_required(crate::test_env::required(), &error) => return,
            Err(error) => panic!("required GPU unavailable: {error}"),
        };
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let depth = Some(crate::depth_format(&device, true));
        let mut renderer = Renderer::new(&device, GpuTarget { format, depth, samples: 1, tess: false, oit: false, edges: false }, None);
        #[derive(Clone, Copy, Debug)]
        enum Line {
            None,
            Plain,
            Raised,
            OnTop,
        }
        let mut key = 0;
        let mut drawn = |tilt: f32, ssaa: f32, width: f32, line: Line| -> i64 {
            let slope = tilt.to_radians().tan();
            let normal = [0.0, -tilt.to_radians().sin(), tilt.to_radians().cos()];
            let mut scene = GpuScene::default();
            let (white, black) = (scene.color([255; 4]), scene.color([0, 0, 0, 255]));
            for [x, y] in [[-5.0_f32, -5.0_f32], [5.0, -5.0], [5.0, 5.0], [-5.0, -5.0], [5.0, 5.0], [-5.0, 5.0]] {
                scene.tri([x, y, y * slope], normal, white);
            }
            let ends = [[-4.0, 0.4, 0.4 * slope], [4.0, 0.7, 0.7 * slope]];
            match line {
                Line::None => {}
                Line::Plain => scene.line(ends[0], ends[1], black, width, false),
                Line::Raised => {
                    let normals = if width > 2.0 { [normal; 2] } else { [[0.0; 3]; 2] };
                    scene.lifted_line(ends[0], ends[1], black, width, normals)
                }
                Line::OnTop => scene.line(ends[0], ends[1], black, width, true),
            }
            key += 1;
            let mut frame = test_frame(scene, ssaa);
            frame.key = key;
            render_frame(&mut renderer, &device, &queue, &frame, true).as_chunks::<4>().0.iter().map(|p| i64::from(p[0])).sum()
        };
        for tilt in [0.0, 45.0, 70.0, 80.0] {
            for ssaa in [1.0, 2.0] {
                for width in [1.4, 3.5] {
                    let bare = drawn(tilt, ssaa, width, Line::None);
                    let whole = bare - drawn(tilt, ssaa, width, Line::OnTop);
                    assert!(whole > 1000, "tilt {tilt}, {ssaa}x, {width} px: the line itself ({whole})");
                    let raised = bare - drawn(tilt, ssaa, width, Line::Raised);
                    assert!(raised * 10 >= whole * 9, "tilt {tilt}, {ssaa}x, {width} px: {raised} of {whole} drawn");
                    if tilt > 60.0 && ssaa > 1.0 {
                        let plain = bare - drawn(tilt, ssaa, width, Line::Plain);
                        if width > 2.0 {
                            assert!(plain * 10 < whole * 9, "tilt {tilt}, {ssaa}x: the thick line needs a lift: {plain} of {whole}");
                        } else {
                            assert!(plain * 10 >= whole * 9, "tilt {tilt}, {ssaa}x: the ordinary line draws whole: {plain} of {whole}");
                        }
                    }
                }
            }
        }
    }

    /// A frame of opaque triangles at the fixed view.
    fn test_scene() -> GpuScene {
        test_scene_with_color([255, 0, 0, 255])
    }

    fn test_scene_with_color(rgba: [u8; 4]) -> GpuScene {
        let mut scene = GpuScene::default();
        let color = scene.color(rgba);
        scene.tri([-5.0, -5.0, 0.0], [0.0, 0.0, 1.0], color);
        scene.tri([5.0, -5.0, 0.0], [0.0, 0.0, 1.0], color);
        scene.tri([0.0, 5.0, 0.0], [0.0, 0.0, 1.0], color);
        scene
    }

    #[test]
    fn perspective_floor_lighting_stays_stable_across_level_view() {
        let (_, device, queue) = match crate::open_headless(crate::test_env::policy()) {
            Ok(opened) => opened,
            Err(error) if crate::test_env::skip_unless_required(crate::test_env::required(), &error) => return,
            Err(error) => panic!("required GPU unavailable: {error}"),
        };
        let target = GpuTarget {
            format: wgpu::TextureFormat::Rgba8Unorm,
            depth: Some(crate::depth_format(&device, true)),
            samples: 1,
            tess: false,
            oit: false,
            edges: false,
        };
        // The eye stays above this Z-up face for every camera pitch.
        let mut scene = GpuScene::default();
        let ink = scene.color([195, 155, 105, 255]);
        let corners = [[-2.0, 2.0, -1.0], [2.0, 2.0, -1.0], [2.0, 6.0, -1.0], [-2.0, 6.0, -1.0]];
        for i in [0, 1, 2, 0, 2, 3] {
            scene.tri(corners[i], [0.0, 0.0, 1.0], ink);
        }
        let mut renderer = Renderer::new(&device, target, None);
        let mut frame = test_frame(scene, 1.0);
        frame.eye = [0.0, 0.0, 0.0, 1.0];
        let (near, far) = (0.1f32, 1000.0f32);
        let (a, b) = (-far / (far - near), -far * near / (far - near));
        for ao_radius in [0.0, 0.4] {
            frame.ao_radius = ao_radius;
            let mut reference: Option<f32> = None;
            for pitch in [-0.025f32, 0.025] {
                let (s, c) = pitch.sin_cos();
                frame.back = [0.0, -c, s];
                frame.view_proj = [[1.0, 0.0, 0.0, 0.0], [0.0, s, -a * c, c], [0.0, c, a * s, -s], [0.0, 0.0, b, 0.0]];
                let pixels = render_frame(&mut renderer, &device, &queue, &frame, true);
                let mut sum = 0.0;
                for y in 40..44 {
                    for x in 29..35 {
                        let at = (y * 64 + x) * 4;
                        assert_ne!(&pixels[at..at + 3], &[255; 3]);
                        sum += f32::from(pixels[at]);
                    }
                }
                let mean = sum / 24.0;
                assert!(mean > 100.0, "AO={ao_radius}, pitch={pitch}, mean red={mean}");
                if let Some(first) = reference {
                    assert!((mean - first).abs() < 15.0, "AO={ao_radius}, pitch={pitch}, mean={mean}, first={first}");
                } else {
                    reference = Some(mean);
                }
            }
        }
    }

    #[test]
    fn perspective_bore_has_no_false_silhouette_stripes() {
        let (_, device, queue) = match crate::open_headless(crate::test_env::policy()) {
            Ok(opened) => opened,
            Err(error) if crate::test_env::skip_unless_required(crate::test_env::required(), &error) => return,
            Err(error) => panic!("required GPU unavailable: {error}"),
        };
        let target = GpuTarget {
            format: wgpu::TextureFormat::Rgba8Unorm,
            depth: Some(crate::depth_format(&device, true)),
            samples: 1,
            tess: false,
            oit: false,
            edges: false,
        };
        // A smooth, inward-facing cylindrical wall, viewed from a point on its axis.
        // No point on that wall is tangent to the perspective ray from the eye.
        let mut scene = GpuScene::default();
        let ink = scene.color([195, 155, 105, 255]);
        let vertex = |segment: u32, z: f32| {
            let angle = segment as f32 * std::f32::consts::TAU / 64.0;
            let (s, c) = angle.sin_cos();
            ([c, s, z], [-c, -s, 0.0])
        };
        for segment in 0..64 {
            let a = vertex(segment, -6.0);
            let b = vertex(segment + 1, -6.0);
            let c = vertex(segment + 1, -2.0);
            let d = vertex(segment, -2.0);
            for (p, n) in [a, c, b, a, d, c] {
                scene.tri(p, n, ink);
            }
        }
        let mut renderer = Renderer::new(&device, target, None);
        let mut frame = test_frame(scene, 1.0);
        frame.eye = [0.0, 0.0, 0.0, 1.0];
        let (near, far) = (0.1f32, 1000.0f32);
        let (a, b) = (-far / (far - near), -far * near / (far - near));
        let (s, c) = 0.1f32.sin_cos();
        frame.back = [s, 0.0, c];
        frame.view_proj = [[c, 0.0, a * s, -s], [0.0, 1.0, 0.0, 0.0], [-s, 0.0, a * c, -c], [0.0, 0.0, b, 0.0]];

        let plain = render_frame(&mut renderer, &device, &queue, &frame, true);
        frame.outline = true;
        let outlined = render_frame(&mut renderer, &device, &queue, &frame, true);
        // Points inside the wall's projection, near the two false silhouettes
        // produced by the old centre-ray test; away from either open end.
        for y in [21, 22, 23, 40, 41, 42] {
            let at = (y * 64 + 35) * 4;
            assert_ne!(&plain[at..at + 3], &[255; 3]);
            assert!(
                plain[at..at + 3].iter().zip(&outlined[at..at + 3]).all(|(a, b)| a.abs_diff(*b) <= 2),
                "false silhouette at (35, {y}): plain={:?}, outlined={:?}",
                &plain[at..at + 3],
                &outlined[at..at + 3],
            );
        }
    }

    #[test]
    fn selected_mesh_face_draws_as_the_copied_triangles_and_uploads_no_geometry() {
        let (_, device, queue) = match crate::open_headless(crate::test_env::policy()) {
            Ok(opened) => opened,
            Err(error) if crate::test_env::skip_unless_required(crate::test_env::required(), &error) => return,
            Err(error) => panic!("required GPU unavailable: {error}"),
        };
        let target = GpuTarget {
            format: wgpu::TextureFormat::Rgba8Unorm,
            depth: Some(crate::depth_format(&device, true)),
            samples: 1,
            tess: false,
            oit: false,
            edges: false,
        };
        let mut renderer = Renderer::new(&device, target, None);
        for flat in [false, true] {
            let mesh = cad_mesh::Mesh {
                positions: vec![Vec3::new(-8.0, -8.0, 0.0), Vec3::new(8.0, -8.0, 0.0), Vec3::new(0.0, 8.0, 0.0)],
                normals: if flat { vec![Vec3::Z; 3] } else { vec![Vec3::Z, Vec3::new(0.6, 0.0, 0.8), Vec3::new(-0.6, 0.0, 0.8)] },
                triangles: vec![[0, 1, 2]],
                ..Default::default()
            };
            let mut instance = InstancedMesh {
                key: 1,
                tris: Arc::new(SharedTris::new(&mesh)),
                instances: Vec::new(),
                look: InstanceLook::Opaque,
                levels: Vec::new(),
                closed: false,
                edges: None,
            };
            let rows = [[1.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
            let mut scene = GpuScene::default();
            instance.place(rows, scene.color([210, 120, 80, 255]));
            scene.instanced.push(instance.clone());
            let mut frame = test_frame(scene, 1.0);
            frame.key += u64::from(flat);
            frame.clip[0] = [1.0, 0.0, 0.0, 0.0];
            frame.hl_key = 10 + 3 * u64::from(flat);
            frame.hl_slot = Arc::new(Mutex::new(Some(GpuScene::default())));
            let unselected = render_frame(&mut renderer, &device, &queue, &frame, true);

            let mut copied = GpuScene::default();
            let color = copied.color([76, 127, 203, 255]);
            for (p, n) in mesh.positions.iter().zip(&mesh.normals) {
                copied.tri((*p + Vec3::X).to_f32(), n.to_f32(), color);
            }
            frame.hl_key += 1;
            frame.hl_slot = Arc::new(Mutex::new(Some(copied)));
            let expected = render_frame(&mut renderer, &device, &queue, &frame, true);
            assert_ne!(unselected, expected, "the selected face visibly tints the model");

            let mut shared = GpuScene::default();
            instance.instances.clear();
            instance.place(rows, shared.color([76, 127, 203, 255]));
            shared.selected_face_instanced.push(instance);
            frame.hl_key += 1;
            frame.hl_slot = Arc::new(Mutex::new(Some(shared)));
            let actual = render_frame(&mut renderer, &device, &queue, &frame, true);
            assert_eq!(renderer.highlight_uploads().geometry, 0);
            assert_eq!(renderer.highlight_uploads().placements, INSTANCE_SIZE as u64);
            assert_eq!(actual.len(), expected.len());
            let error = actual.iter().zip(&expected).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or_default();
            assert!(error <= 1, "shared and copied feedback match for flat={flat}, max channel difference {error}");
        }
    }

    #[test]
    fn product_highlights_keep_live_colour_and_occlude_faces_with_both_product_vertex_layouts_and_msaa() {
        let (_, device, queue) = match crate::open_headless(crate::test_env::policy()) {
            Ok(opened) => opened,
            Err(error) if crate::test_env::skip_unless_required(crate::test_env::required(), &error) => return,
            Err(error) => panic!("required GPU unavailable: {error}"),
        };
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let background = wgpu::Color { r: 17.0 / 255.0, g: 33.0 / 255.0, b: 65.0 / 255.0, a: 1.0 };
        let surface = solidcraft_viewport::surface::OpaqueSurface::new(Vec3::new(0.8, 0.1, 0.1), 0.0, 0.6, 1.5).unwrap();
        for depth in [wgpu::TextureFormat::Depth24PlusStencil8, crate::depth_format(&device, true)] {
            for samples in [1, 4] {
                let target = GpuTarget { format, depth: Some(depth), samples, tess: false, oit: false, edges: false };
                let window = GpuTarget { format, depth: None, samples: 1, tess: false, oit: false, edges: false };
                let mut renderer = Renderer::with_window_target(&device, target, window, None);
                // Preserve the original built/PBR cases, and exercise the new
                // upstream open-body batch with the same independent pixels.
                for layout in 0_u64..3 {
                    let pbr = layout == 1;
                    let open = layout == 2;
                    let mut scene = GpuScene::default();
                    let red = scene.color([255, 0, 0, 255]);
                    for p in [[-10.0, -10.0, 0.0], [10.0, -10.0, 0.0], [10.0, 10.0, 0.0], [-10.0, -10.0, 0.0], [10.0, 10.0, 0.0], [-10.0, 10.0, 0.0]]
                    {
                        if pbr {
                            scene.pbr_tri(p, [0.0, 0.0, 1.0], surface);
                        } else if open {
                            scene.open_tri(p, [0.0; 3], red);
                        } else {
                            scene.tri(p, [0.0; 3], red);
                        }
                    }
                    let mut highlight = GpuScene::default();
                    let green = highlight.color([0, 255, 0, 128]);
                    let red = highlight.color([255, 0, 0, 255]);
                    for p in [[-8.0, -4.0, 1.0], [-1.0, -4.0, 1.0], [-4.5, 4.0, 1.0]] {
                        if open {
                            highlight.open_tri(p, [0.0; 3], green);
                        } else {
                            highlight.tri(p, [0.0; 3], green);
                        }
                    }
                    for p in [[1.0, -4.0, -1.0], [8.0, -4.0, -1.0], [4.5, 4.0, -1.0]] {
                        if open {
                            highlight.open_tri(p, [0.0; 3], red);
                        } else {
                            highlight.tri(p, [0.0; 3], red);
                        }
                    }
                    let mut frame = test_frame(scene, 1.0);
                    frame.product = true;
                    frame.key = 1 + layout;
                    frame.hl_key = 1 + layout;
                    frame.hl_slot = Arc::new(Mutex::new(Some(highlight)));
                    let normal = render_frame_kind(&mut renderer, &device, &queue, &frame, false, false, background);
                    let overlay = render_frame_kind(&mut renderer, &device, &queue, &frame, false, true, background);
                    let pixel =
                        |bytes: &[u8], x: usize, y: usize| -> [u8; 4] { bytes[((y * 64 + x) * 4)..((y * 64 + x) * 4 + 4)].try_into().unwrap() };
                    let unchanged = [17, 33, 65, 255];
                    assert_eq!(
                        pixel(&overlay, 32, 32),
                        unchanged,
                        "depth-only product colour must not replace live pixels: {depth:?}, {samples}x, layout={layout}"
                    );
                    assert_eq!(
                        pixel(&overlay, 46, 32),
                        unchanged,
                        "the rear target is hidden by actual product depth: {depth:?}, {samples}x, layout={layout}"
                    );
                    assert_eq!(pixel(&overlay, 3, 3), unchanged, "unselected product pixels remain exactly the live image colour");
                    let selected = pixel(&overlay, 18, 32);
                    assert!(
                        selected[1] > 120 && selected[0] < 17 && selected[2] < 65,
                        "the visible target is transparently composited: {selected:?}"
                    );
                    let again = render_frame_kind(&mut renderer, &device, &queue, &frame, false, true, background);
                    assert_eq!(overlay, again, "a cached overlay preserves its transparency");
                    assert_eq!(
                        normal,
                        render_frame_kind(&mut renderer, &device, &queue, &frame, false, false, background),
                        "returning to ordinary product rendering cannot reuse the transparent overlay"
                    );
                    assert_ne!(normal, overlay);
                }
                // Real imported-body feedback uses shared triangles and placements,
                // not the loose triangle lists above. Compare both streams with a
                // separately submitted face control over the same product depth.
                for selected in [false, true] {
                    for flat in [false, true] {
                        let mut scene = GpuScene::default();
                        let product_color = scene.color([255, 0, 0, 255]);
                        for p in
                            [[-10.0, -10.0, 0.0], [10.0, -10.0, 0.0], [10.0, 10.0, 0.0], [-10.0, -10.0, 0.0], [10.0, 10.0, 0.0], [-10.0, 10.0, 0.0]]
                        {
                            scene.tri(p, [0.0; 3], product_color);
                        }
                        let mesh = cad_mesh::Mesh {
                            positions: vec![Vec3::new(-3.5, -4.0, 0.0), Vec3::new(3.5, -4.0, 0.0), Vec3::new(0.0, 4.0, 0.0)],
                            normals: if flat { vec![Vec3::Z; 3] } else { vec![Vec3::Z, Vec3::new(0.6, 0.0, 0.8), Vec3::new(-0.6, 0.0, 0.8)] },
                            triangles: vec![[0, 1, 2]],
                            ..Default::default()
                        };
                        let shared = Arc::new(SharedTris::new(&mesh));
                        assert_eq!(shared.flat, flat, "exercise both actual shared-triangle vertex layouts");
                        let mut control = GpuScene::default();
                        let front = control.color([0, 255, 0, 128]);
                        let rear = control.color([255, 0, 0, 255]);
                        let ignored_color = control.color([0, 0, 255, 255]);
                        let mut instances = InstancedMesh {
                            key: 1,
                            tris: shared,
                            instances: Vec::new(),
                            look: InstanceLook::Opaque,
                            levels: Vec::new(),
                            closed: false,
                            edges: None,
                        };
                        for (x, z, color) in [(-4.5, 1.0, front), (4.5, -1.0, rear)] {
                            let rows = [[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, z]];
                            instances.place(rows, color);
                            for (p, n) in mesh.positions.iter().zip(&mesh.normals) {
                                control.tri((*p + Vec3::new(f64::from(x), 0.0, f64::from(z))).to_f32(), n.to_f32(), color);
                            }
                        }
                        assert_eq!(instances.instances.len(), 2 * INSTANCE_SIZE, "front and occluded rear targets are actual placements");
                        let mut ignored = instances.clone();
                        ignored.look = InstanceLook::Faded;
                        ignored.instances.clear();
                        ignored.place([[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 2.0]], ignored_color);
                        let mut highlight = GpuScene { palette: control.palette.clone(), ..Default::default() };
                        if selected {
                            highlight.selected_instanced = vec![instances, ignored];
                        } else {
                            highlight.hover_instanced = vec![instances, ignored];
                        }
                        let mut frame = test_frame(scene, 1.0);
                        frame.product = true;
                        frame.key = 100 + 2 * u64::from(selected) + u64::from(flat);
                        frame.hl_key = frame.key;
                        frame.hl_slot = Arc::new(Mutex::new(Some(control)));
                        let reference = render_frame_kind(&mut renderer, &device, &queue, &frame, false, true, background);
                        frame.hl_key += 1000;
                        frame.hl_slot = Arc::new(Mutex::new(Some(highlight)));
                        let overlay = render_frame_kind(&mut renderer, &device, &queue, &frame, false, true, background);
                        let pixel =
                            |bytes: &[u8], x: usize, y: usize| -> [u8; 4] { bytes[((y * 64 + x) * 4)..((y * 64 + x) * 4 + 4)].try_into().unwrap() };
                        let unchanged = [17, 33, 65, 255];
                        assert_eq!(pixel(&overlay, 3, 3), unchanged, "instanced feedback must not repaint the live image");
                        assert_eq!(pixel(&overlay, 46, 32), unchanged, "product depth must hide the rear placement");
                        assert_eq!(pixel(&overlay, 32, 32), unchanged, "non-opaque feedback placements are not part of this pass");
                        let expected = pixel(&reference, 18, 32);
                        assert_ne!(expected, unchanged, "the independent face control must visibly composite its translucent front target");
                        let actual = pixel(&overlay, 18, 32);
                        // Derivative flat normals and interpolated face normals can
                        // straddle one RGBA8 rounding step; alpha compositing must
                        // otherwise match the independently submitted face control.
                        assert!(
                            actual.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 1),
                            "instanced feedback must draw and alpha-blend its visible target: selected={selected}, flat={flat}, {depth:?}, {samples}x: {actual:?} vs {expected:?}"
                        );
                        assert_eq!(
                            overlay,
                            render_frame_kind(&mut renderer, &device, &queue, &frame, false, true, background),
                            "cached instanced feedback must retain identical pixels"
                        );
                        frame.hl_key += 1;
                        frame.hl_slot = Arc::new(Mutex::new(Some(GpuScene::default())));
                        let cleared = render_frame_kind(&mut renderer, &device, &queue, &frame, false, true, background);
                        assert!(
                            cleared.as_chunks::<4>().0.iter().all(|pixel| *pixel == unchanged),
                            "clearing the target restores every original live-image pixel"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_cached_cloud_picture_follows_its_style_without_uploading_again() {
        let Some((_, device, queue)) = crate::open_headless(crate::test_env::policy()).ok() else { return };
        let depth = crate::depth_format(&device, true);
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let mut renderer = Renderer::new(&device, GpuTarget { format, depth: Some(depth), samples: 1, tess: false, oit: false, edges: false }, None);
        let mut frame = test_frame(GpuScene::default(), 2.0);
        // A dot (labelled 2, red in the palette) and a bead across the view, filtered by 5 (a
        // range) and the label 2 (a set).
        let mut dots = Vec::new();
        cloud_cell(&mut dots, &Cell { corners: [[5.0, 5.0, 0.0]; 3], rgb: [0, 0, 255], value: [2.0; 3], has: 16, ..Default::default() });
        let mut segments = Vec::new();
        let ends = [[-3.0, -3.0, 0.0], [3.0, -3.0, 0.0], [3.0, -3.0, 0.0]];
        let bead = Cell {
            corners: ends,
            value: [1.0; 3],
            filtered: [[5.0; 3], [2.0; 3], [0.0; 3], [0.0; 3]],
            size: [0.2, 0.2],
            rgb: [0, 255, 0],
            has: 0b10011,
            ..Default::default()
        };
        cloud_cell(&mut segments, &bead);
        let style = CloudStyle { mode: ColorMode::Own, range: [0.0, 1.0], filters: Default::default(), point_size: 20.0 };
        let empty = Arc::new(Vec::new());
        frame.clouds.push(GpuCloud { id: 1, version: 1, dots: Arc::new(dots), segments: Arc::new(segments), triangles: empty, style });
        let has = |img: &[u8], f: &dyn Fn(&[u8; 4]) -> bool| img.as_chunks::<4>().0.iter().any(f);
        let green = |p: &[u8; 4]| p[1] > 120 && p[0] < 30 && p[2] < 30;
        let own = render_frame(&mut renderer, &device, &queue, &frame, true);
        assert!(has(&own, &|p| p[2] > 200 && p[0] < 30), "the dot in its own colour");
        assert!(has(&own, &green), "the bead in its own colour");
        // Values from -1: bit 3 is the label 2, bit 2 the label 1.
        frame.clouds[0].style.filters[1] = CloudFilter::Values { offset: -1, mask: 0b1000 };
        assert!(has(&render_frame(&mut renderer, &device, &queue, &frame, true), &green), "label 2 kept");
        frame.clouds[0].style.filters[1] = CloudFilter::Values { offset: -1, mask: 0b0100 };
        assert!(!has(&render_frame(&mut renderer, &device, &queue, &frame, true), &green), "label 2 left out");
        frame.clouds[0].style.filters[1] = CloudFilter::Off;
        frame.clouds[0].style.filters[0] = CloudFilter::Range([0.0, 4.0]);
        frame.clouds[0].style.mode = ColorMode::Palette;
        let filtered = render_frame(&mut renderer, &device, &queue, &frame, true);
        assert!(!has(&filtered, &green), "the bead's 5 lies outside the range");
        assert!(has(&filtered, &|p| p[0] > 200 && p[1] < 90 && p[2] < 90), "the dot, without that value, in the palette's red");
        frame.clouds.clear();
        let hidden = render_frame(&mut renderer, &device, &queue, &frame, true);
        assert!(!has(&hidden, &|p| p[0] > 200 && p[1] < 90 && p[2] < 90), "hiding the cloud removes it");
    }

    /// A set of values keeps the part of a bead where its rounded value is kept, as the range
    /// tracks measure it, whichever end holds the kept value: the first end's value alone does
    /// not decide for the whole bead.
    #[test]
    fn a_set_filter_keeps_the_part_of_a_bead_whose_ends_differ() {
        let Some((_, device, queue)) = crate::open_headless(crate::test_env::policy()).ok() else { return };
        let depth = crate::depth_format(&device, true);
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let target = GpuTarget { format, depth: Some(depth), samples: 1, tess: false, oit: false, edges: false };
        let mut renderer = Renderer::new(&device, target, None);
        let mut draw = |version: u64, at_start: f32, at_end: f32, mask: u32| {
            let mut frame = test_frame(GpuScene::default(), 1.0);
            let ends = [[-3.0, -3.0, 0.0], [3.0, -3.0, 0.0], [3.0, -3.0, 0.0]];
            let bead = Cell {
                corners: ends,
                neighbours: [ends[0], ends[1]],
                filtered: [[at_start, at_end, at_end], [0.0; 3], [0.0; 3], [0.0; 3]],
                size: [0.5, 0.5],
                rgb: [0, 255, 0],
                has: 1,
                ..Default::default()
            };
            let mut segments = Vec::new();
            cloud_cell(&mut segments, &bead);
            let mut filters: [CloudFilter; 4] = Default::default();
            filters[0] = CloudFilter::Values { offset: 0, mask };
            let style = CloudStyle { mode: ColorMode::Own, range: [0.0, 1.0], filters, point_size: 1.0 };
            let empty = Arc::new(Vec::new());
            frame.clouds.push(GpuCloud { id: 1, version, dots: empty.clone(), segments: Arc::new(segments), triangles: empty, style });
            let img = render_frame(&mut renderer, &device, &queue, &frame, true);
            // The 64 by 64 picture, split down the middle.
            let side =
                |left: bool| img.as_chunks::<4>().0.iter().enumerate().any(|(i, p)| (i % 64 < 32) == left && p[1] > 60 && p[0] < 30 && p[2] < 30);
            (side(true), side(false))
        };
        assert_eq!(draw(1, 0.0, 1.0, 0b10), (false, true), "1 is kept at the end only: the half towards the end");
        assert_eq!(draw(2, 1.0, 0.0, 0b10), (true, false), "1 is kept at the start only: the half towards the start");
        assert_eq!(draw(3, 0.0, 1.0, 0b11), (true, true), "both kept: the whole bead");
        assert_eq!(draw(4, 0.0, 1.0, 0b100), (false, false), "neither kept: nothing");
        assert_eq!(draw(5, 1.0, 1.0, 0b01), (false, false), "the same value at both ends, not kept: nothing");
    }

    /// A floor and a bead on it, one end far off to the side behind the eye: each is cut exactly at
    /// the near plane. So what lies ahead shows where the perspective puts it, and nothing is
    /// drawn straight below the eye, where an end moved to a made-up place would pull a wedge.
    #[test]
    fn a_cloud_element_crossing_the_near_plane_is_cut_there() {
        let Some((_, device, queue)) = crate::open_headless(crate::test_env::policy()).ok() else { return };
        let depth = crate::depth_format(&device, true);
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let target = GpuTarget { format, depth: Some(depth), samples: 1, tess: false, oit: false, edges: false };
        let mut renderer = Renderer::new(&device, target, None);
        // Looking along -z from the origin: a point shows at x/d, y/d at distance d = -z.
        let (near, far) = (0.1f32, 1000.0f32);
        let (a, b) = (-far / (far - near), -far * near / (far - near));
        let view_proj = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, a, -1.0], [0.0, 0.0, b, 0.0]];
        let mut draw = |version: u64, segments: Vec<u8>, triangles: Vec<u8>| {
            let mut frame = test_frame(GpuScene::default(), 1.0);
            frame.view_proj = view_proj;
            let style = CloudStyle { mode: ColorMode::Own, range: [0.0, 1.0], filters: Default::default(), point_size: 1.0 };
            let dots = Arc::new(Vec::new());
            frame.clouds.push(GpuCloud { id: 1, version, dots, segments: Arc::new(segments), triangles: Arc::new(triangles), style });
            render_frame(&mut renderer, &device, &queue, &frame, true)
        };
        // Green at pixel `x` of row `y`, counted from the top of the 64 by 64 picture.
        let green =
            |img: &[u8], x: usize, y: usize| img.get((y * 64 + x) * 4..(y * 64 + x) * 4 + 3).is_some_and(|p| p[1] > 60 && p[0] < 30 && p[2] < 30);
        // Pixel 47 of row 43 is (0.48, -0.36). On y = -1 that is 2.78 away, where the path from
        // (0, -1, -3) to (40, -1, 3) has come to x = 1.47: x/d = 0.53, within the floor (0.18 to
        // 0.87 there) and the bead. Pixel 32 of row 56 is (0.0, -0.77): by that distance both have
        // gone far off to the right.
        let (ahead, below) = ((47, 43), (32, 56));

        let mut triangles = Vec::new();
        let floor = [[-1.0, -1.0, -3.0], [1.0, -1.0, -3.0], [40.0, -1.0, 3.0]];
        cloud_cell(&mut triangles, &Cell { corners: floor, rgb: [0, 255, 0], ..Default::default() });
        let img = draw(1, Vec::new(), triangles);
        assert!(green(&img, ahead.0, ahead.1), "the floor ahead");
        assert!(!green(&img, below.0, below.1), "no wedge of floor below the eye");

        let (start, end) = ([40.0, -1.0, 3.0], [0.0, -1.0, -3.0]);
        let mut segments = Vec::new();
        let bead = Cell { corners: [start, end, end], neighbours: [start, end], size: [0.5, 0.5], rgb: [0, 255, 0], ..Default::default() };
        cloud_cell(&mut segments, &bead);
        let img = draw(2, segments, Vec::new());
        assert!(green(&img, ahead.0, ahead.1), "the bead ahead");
        assert!(!green(&img, below.0, below.1), "no wedge of bead below the eye");
    }

    /// An opaque face that reaches behind the eye still hides a face just behind it (#21024).
    /// With reversed float depth the GPU counted a face's constant bias in steps of its largest
    /// depth, which the near plane makes 1 for a face it cuts; a millimetre-near view (the near
    /// plane at 1 µm) then pushed such a face back by a share of the depth range, and the face
    /// behind (a box's bottom, seen from above, along its front's lower edge) showed through. The
    /// push now follows each point's own depth.
    #[test]
    fn a_face_reaching_behind_the_eye_still_hides_the_face_behind_it() {
        let Some((_, device, queue)) = crate::open_headless(crate::test_env::policy()).ok() else { return };
        let depth = crate::depth_format(&device, true);
        if !reversed_depth(Some(depth)) {
            eprintln!("skipping: no float depth with stencil, so depth is not reversed here");
            return;
        }
        let format = wgpu::TextureFormat::Rgba8Unorm;
        // Looking along -z from the origin, the near plane at 1 µm as `Camera::clip_bounds` puts
        // it when the model reaches past the eye.
        let (near, far) = (0.001f32, 1000.0f32);
        let (a, b) = (-far / (far - near), -far * near / (far - near));
        let green_surface = solidcraft_viewport::surface::OpaqueSurface::new(Vec3::new(0.1, 0.8, 0.1), 0.0, 0.6, 1.5).unwrap();
        // The near floor drawn as a plain triangle and as a material (PBR) one: each kind of
        // opaque face takes the push in its own vertex shader.
        for pbr in [false, true] {
            // A renderer of its own: one that drew the first scene keeps it (same frame key).
            let mut renderer =
                Renderer::new(&device, GpuTarget { format, depth: Some(depth), samples: 1, tess: false, oit: false, edges: false }, None);
            let mut sc = GpuScene::default();
            let (green, red) = (sc.color([0, 200, 0, 255]), sc.color([200, 0, 0, 255]));
            // A floor at y = -1 running from ahead of the eye to behind it, and another 0.1%
            // further along the view (y = -1.001) that stays ahead of it.
            for p in [[-4.0, -1.0, -6.0], [4.0, -1.0, -6.0], [0.0, -1.0, 5.0]] {
                if pbr {
                    sc.pbr_tri(p, [0.0, 1.0, 0.0], green_surface);
                } else {
                    sc.tri(p, [0.0, 1.0, 0.0], green);
                }
            }
            for p in [[-4.0, -1.001, -6.0], [4.0, -1.001, -6.0], [0.0, -1.001, -0.5]] {
                sc.tri(p, [0.0, 1.0, 0.0], red);
            }
            let mut frame = test_frame(sc, 1.0);
            frame.view_proj = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, a, -1.0], [0.0, 0.0, b, 0.0]];
            frame.eye = [0.0, 0.0, 0.0, 1.0];
            let img = render_frame(&mut renderer, &device, &queue, &frame, true);
            // Row 42 of the 64 by 64 picture, its middle column: the floor 3 units ahead.
            let at = (42 * 64 + 32) * 4;
            let p = img.get(at..at + 3).unwrap_or_default();
            // The far floor is red; the near one green (a material floor shades dark here, the
            // frame giving it no lights) and the background white: no red, and something drawn.
            assert!(p.len() == 3 && p[0] < 40, "the near floor (pbr: {pbr}) hides the one behind it: {p:?}");
        }
    }

    /// A window device (`window_device_request`) asks for 32-bit float depth with stencil so
    /// close perspective views of large assemblies (`near = 0.001`, `far = 1000.0`) use reversed
    /// depth and do not let hidden edges behind a solid face bleed through.
    #[test]
    fn window_device_hides_edges_behind_faces_at_close_zoom() {
        let Some((adapter, _)) = crate::select::pick(crate::test_env::policy()) else { return };
        if !adapter.features().contains(crate::FLOAT_DEPTH_STENCIL) {
            eprintln!("skipping: adapter does not offer FLOAT_DEPTH_STENCIL");
            return;
        }
        let base_limits =
            if adapter.get_info().backend == wgpu::Backend::Gl { wgpu::Limits::downlevel_webgl2_defaults() } else { wgpu::Limits::default() };
        let stock = wgpu::Limits { max_texture_dimension_2d: 8192, ..base_limits };
        let base = wgpu::DeviceDescriptor { label: Some("egui wgpu device"), required_limits: stock, ..Default::default() };
        let request = crate::window_device_request(&adapter, base);
        let (device, queue) = match pollster::block_on(adapter.request_device(&request)) {
            Ok(opened) => opened,
            Err(error) => panic!("window device failed: {error}"),
        };
        let depth = crate::depth_format(&device, true);
        assert_eq!(depth, wgpu::TextureFormat::Depth32FloatStencil8);
        assert!(reversed_depth(Some(depth)));

        let format = wgpu::TextureFormat::Rgba8Unorm;
        let (near, far) = (0.001f32, 1000.0f32);
        let (a, b) = (-far / (far - near), -far * near / (far - near));
        let mut renderer = Renderer::new(&device, GpuTarget { format, depth: Some(depth), samples: 1, tess: false, oit: false, edges: false }, None);
        let mut sc = GpuScene::default();
        let (green, black) = (sc.color([0, 200, 0, 255]), sc.color([0, 0, 0, 255]));
        for p in [
            [-300.0, -300.0, -200.0],
            [300.0, -300.0, -200.0],
            [300.0, 300.0, -200.0],
            [-300.0, -300.0, -200.0],
            [300.0, 300.0, -200.0],
            [-300.0, 300.0, -200.0],
        ] {
            sc.tri(p, [0.0, 0.0, 1.0], green);
        }
        sc.line([-300.0, 0.0, -205.0], [300.0, 0.0, -205.0], black, 2.0, false);
        let mut frame = test_frame(sc, 1.0);
        frame.view_proj = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, a, -1.0], [0.0, 0.0, b, 0.0]];
        frame.eye = [0.0, 0.0, 0.0, 1.0];
        let img = render_frame(&mut renderer, &device, &queue, &frame, true);
        let at = (32 * 64 + 32) * 4;
        let p = img.get(at..at + 3).unwrap_or_default();
        assert!(
            p.len() == 3 && p[1] > p[0].saturating_add(50) && p[1] > p[2].saturating_add(50),
            "hidden edge behind solid face bled through at close zoom: {p:?}"
        );
    }

    /// A still view shows the picture it drew last: a reused frame (whose filtered picture is
    /// cached once) draws the same pixels as the frame before it, and changing the camera draws
    /// again rather than keeping the cached picture.
    #[test]
    fn a_still_frame_blits_the_cached_picture() {
        let Some((_, device, queue)) = crate::open_headless(crate::test_env::policy()).ok() else { return };
        let depth = crate::depth_format(&device, true);
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let mut r = Renderer::new(&device, GpuTarget { format, depth: Some(depth), samples: 1, tess: false, oit: false, edges: false }, None);
        // Supersampled: the picture is drawn into a texture, so it can be cached.
        let mut frame = test_frame(test_scene(), 2.0);
        frame.occlusion = true;
        let first = render_frame(&mut r, &device, &queue, &frame, true);
        assert!(r.pic.ss_ready && r.pic.ss_scaled, "the first frame is drawn supersampled");
        let again = render_frame(&mut r, &device, &queue, &frame, true);
        assert!(r.pic.cached.is_some(), "the still frame's filtered picture is cached");
        // The cached picture goes through one more 8-bit texture than the direct filter.
        assert!(first.iter().zip(&again).all(|(a, b)| a.abs_diff(*b) <= 1), "a reused frame draws the same picture");
        assert_eq!(r.pic.ss_stats.triangles, 0, "a repeated moving pose only blits");
        frame.occlusion = false;
        let settled = render_frame(&mut r, &device, &queue, &frame, true);
        assert_eq!(settled, again);
        assert_eq!(r.pic.ss_stats.triangles, 0, "settling without a detail change only blits");
        // A moved camera is a new picture: the cache is dropped and the scene drawn again.
        frame.view_proj[3][0] += 0.5;
        let moved = render_frame(&mut r, &device, &queue, &frame, true);
        assert!(r.pic.cached.is_none(), "a changed view cannot show the cached picture");
        assert_ne!(first, moved, "the changed view is drawn");
    }

    /// Two views in one window pass each show their own camera: the picture of the view drawn
    /// first is not overwritten by the one drawn after it (tiles).
    #[test]
    fn two_tiles_in_one_pass_each_show_their_own_view() {
        let (_, device, queue) = match crate::open_headless(crate::test_env::policy()) {
            Ok(opened) => opened,
            Err(error) if crate::test_env::skip_unless_required(crate::test_env::required(), &error) => return,
            Err(error) => panic!("required GPU unavailable: {error}"),
        };
        let depth = crate::depth_format(&device, true);
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let target = GpuTarget { format, depth: Some(depth), samples: 1, tess: false, oit: false, edges: false };
        let mut r = Renderer::new(&device, target, None);
        // Saved view ids remain distinct above the old 32-bit picture-slot boundary.
        const FIRST: u64 = (1 << 40) + 1;
        const SECOND: u64 = (1 << 40) + 2;
        let mut a = test_frame(test_scene(), 1.0);
        let mut b = test_frame(test_scene_with_color([0, 0, 255, 255]), 1.0);
        b.key = 2;
        a.view_proj[3][0] = -0.6;
        b.view_proj[3][0] = 0.6;
        const SIZE: u32 = 64;
        let texture = |format, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d { width: 2 * SIZE, height: SIZE, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let color = texture(format, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
        let color_view = color.create_view(&Default::default());
        let depth_view = texture(depth, wgpu::TextureUsages::RENDER_ATTACHMENT).create_view(&Default::default());
        // Both tiles are prepared before either is painted, as egui does for one frame.
        r.prepare_view(FIRST, &device, &queue, &a);
        r.prepare_view(SECOND, &device, &queue, &b);
        assert!(a.slot.lock().unwrap().is_none() && b.slot.lock().unwrap().is_none());
        // Focus swaps the draw order and changes which view bleeds into the window.
        // Both frames must redraw using the uploads that were already consumed.
        a.view_proj[3][1] += 0.02;
        b.view_proj[3][1] -= 0.02;
        r.prepare_view(SECOND, &device, &queue, &b);
        r.prepare_view(FIRST, &device, &queue, &a);
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: None,
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &color_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::WHITE), store: wgpu::StoreOp::Store },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &depth_view,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(far_depth(reversed_depth(Some(depth)))),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: depth
                            .has_stencil_aspect()
                            .then_some(wgpu::Operations { load: wgpu::LoadOp::Clear(0), store: wgpu::StoreOp::Store }),
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                })
                .forget_lifetime();
            r.paint_view(FIRST, &a, &mut pass, [0.0, 0.0, SIZE as f32, SIZE as f32]);
            r.paint_view(SECOND, &b, &mut pass, [SIZE as f32, 0.0, SIZE as f32, SIZE as f32]);
        }
        let read = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(2 * SIZE * SIZE * 4),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            color.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &read,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(2 * SIZE * 4), rows_per_image: Some(SIZE) },
            },
            wgpu::Extent3d { width: 2 * SIZE, height: SIZE, depth_or_array_layers: 1 },
        );
        queue.submit([encoder.finish()]);
        read.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        device.poll(wgpu::PollType::wait_indefinitely()).ok();
        let pixels = read.slice(..).get_mapped_range().map(|m| m.to_vec()).unwrap_or_default();
        let has_color = |x: u32, y: u32, channel: usize| {
            let i = ((y * 2 * SIZE + x) * 4) as usize;
            pixels[i + channel] > 200 && pixels[i + 1] < 80
        };
        // The triangle is drawn left of the centre in the first tile and right of it in the second.
        let (mid, quarter) = (SIZE / 2, SIZE / 4);
        assert!(has_color(quarter, mid + quarter / 2, 0), "the first tile draws its own camera's triangle at the left");
        assert!(!has_color(SIZE - 4, mid + quarter / 2, 0), "the first tile does not show the second camera's picture");
        assert!(has_color(2 * SIZE - quarter, mid + quarter / 2, 2), "the second tile draws its own camera's triangle at the right");
        assert!(!has_color(SIZE + 4, mid + quarter / 2, 2), "the second tile does not show the first camera's picture");
    }

    /// A window pass of another kind (one sample, no depth) shows the same picture: the scene is
    /// drawn offscreen with its own depth and MSAA, then blitted into the window's pass.
    #[test]
    fn a_split_window_target_blits_the_offscreen_scene() {
        let Some((_, device, queue)) = crate::open_headless(crate::test_env::policy()).ok() else { return };
        let depth = crate::depth_format(&device, true);
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let scene_target = GpuTarget { format, depth: Some(depth), samples: 1, tess: false, oit: false, edges: false };
        let window_target = GpuTarget { format, depth: None, samples: 1, tess: false, oit: false, edges: false };
        let mut direct = Renderer::new(&device, scene_target, None);
        let mut split = Renderer::with_window_target(&device, scene_target, window_target, None);
        // Each renderer takes the scene out of its slot: a frame of its own for each.
        let drawn = render_frame(&mut direct, &device, &queue, &test_frame(test_scene(), 1.0), true);
        let shown = render_frame(&mut split, &device, &queue, &test_frame(test_scene(), 1.0), false);
        assert!(split.pic.ss_ready, "the split frame is drawn offscreen");
        let max = drawn.iter().zip(&shown).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
        assert!(max <= 1, "the blitted picture matches the direct one (max difference {max})");
    }

    #[test]
    fn browser_restores_full_detail_even_with_a_fixed_coarse_budget() {
        let mut frame = test_frame(test_scene(), 1.0);
        frame.coarse_lod_px = Some(2.0);
        frame.occlusion = true;
        assert_eq!(effective_lod_px(&frame, true), Some(2.0));
        frame.occlusion = false;
        assert_eq!(effective_lod_px(&frame, true), Some(0.0));
        assert_eq!(effective_lod_px(&frame, false), Some(2.0));
    }

    #[test]
    fn adaptive_motion_defers_only_shaded_block_edges_and_restores_them_at_rest() {
        let Ok((_, device, queue)) = crate::open_headless(crate::test_env::policy()) else { return };
        let target = GpuTarget {
            format: wgpu::TextureFormat::Rgba8Unorm,
            depth: Some(crate::depth_format(&device, true)),
            samples: 1,
            tess: false,
            oit: false,
            edges: false,
        };
        let mut r = Renderer::new(&device, target, None);
        let mut scene = test_scene();
        let glass = scene.color([0, 0, 255, 128]);
        for p in [[-5., -5., 0.5], [5., -5., 0.5], [0., 5., 0.5]] {
            scene.glass_tri(p, [0., 0., 1.], glass);
        }
        let color = scene.color([0, 255, 0, 255]);
        let mut block = BlockBuilder::default();
        block.line([-4.0, 0.0, 1.0], [4.0, 0.0, 1.0], color, 2.0);
        scene.blocks.push(SceneBlock { key: 1, bytes: block.freeze() });
        scene.line([-4.0, 3.0, 1.0], [4.0, 3.0, 1.0], color, 2.0, false);
        scene.defer_block_edges = true;
        let mut frame = test_frame(scene.clone(), 1.0);
        frame.coarse_lod_px = Some(2.0);
        let original = render_frame(&mut r, &device, &queue, &frame, true);
        let stats = r.stats();
        // With glass, each visible line is submitted for both color and depth.
        assert_eq!(stats.lock().unwrap().line_segments, 4);
        frame.ssaa = 0.75;
        let moving = render_frame(&mut r, &device, &queue, &frame, true);
        assert_eq!(stats.lock().unwrap().line_segments, 2);
        frame.ssaa = 1.0;
        assert_eq!(render_frame(&mut r, &device, &queue, &frame, true), original);
        // A deferred edge must leave no depth trace on the glass behind it.
        let mut without_block = scene.clone();
        without_block.blocks.clear();
        frame.ssaa = 0.75;
        frame.key += 1;
        *frame.slot.lock().unwrap() = Some(without_block);
        assert_eq!(render_frame(&mut r, &device, &queue, &frame, true), moving);
        scene.defer_block_edges = false;
        frame.key += 1;
        *frame.slot.lock().unwrap() = Some(scene);
        frame.ssaa = 0.75;
        render_frame(&mut r, &device, &queue, &frame, true);
        assert_eq!(stats.lock().unwrap().line_segments, 4);
    }

    #[test]
    fn one_visible_body_in_an_indexed_class_draws_only_its_triangles() {
        let Ok((_, device, queue)) = crate::open_headless(crate::test_env::policy()) else { return };
        let target = GpuTarget {
            format: wgpu::TextureFormat::Rgba8Unorm,
            depth: Some(crate::depth_format(&device, true)),
            samples: 1,
            tess: false,
            oit: false,
            edges: false,
        };
        let scene = |bodies| {
            let mut b = BlockBuilder::default();
            for i in 0..bodies {
                let x = if i == 0 { 0.0 } else { 10.0 };
                let tri = [[x - 0.5, -0.5, 0.5], [x + 0.5, -0.5, 0.5], [x, 0.5, 0.5]];
                b.begin_body();
                for class in [TriClass::Opaque, TriClass::Faded] {
                    b.triangle(tri, [[0.0, 0.0, 1.0]; 3], PaletteIndex(0), class);
                }
                b.end_body();
            }
            let mut frame = test_frame(
                GpuScene {
                    blocks: vec![SceneBlock { key: bodies as u64, bytes: b.freeze() }],
                    palette: Arc::new(Palette::with_stable(vec![[255, 0, 0, 255]])),
                    ..Default::default()
                },
                1.0,
            );
            frame.view_proj = IDENTITY;
            frame.key = bodies as u64;
            frame
        };
        let mut r = Renderer::new(&device, target, None);
        let reference = render_frame(&mut r, &device, &queue, &scene(1), true);
        let before = *r.stats().lock().unwrap();
        assert!(before.triangles > 0);
        assert_eq!(render_frame(&mut r, &device, &queue, &scene(MAX_RUNS + 1), true), reference);
        let after = *r.stats().lock().unwrap();
        assert_eq!((after.draw_calls, after.triangles), (before.draw_calls, before.triangles));
    }

    #[test]
    fn occluded_cell_saves_a_draw_with_identical_pixels_and_reappears_on_camera_move() {
        let Ok((_, device, queue)) = crate::open_headless(crate::test_env::policy()) else { return };
        let target = GpuTarget {
            format: wgpu::TextureFormat::Rgba8Unorm,
            depth: Some(crate::depth_format(&device, true)),
            samples: 1,
            tess: false,
            oit: false,
            edges: false,
        };
        let block = |key, radius: f32, z, color| {
            let mut b = BlockBuilder::default();
            b.begin_body();
            b.triangle([[-radius, -radius, z], [radius, -radius, z], [0.0, radius, z]], [[0.0, 0.0, 1.0]; 3], PaletteIndex(color), TriClass::Opaque);
            b.end_body();
            SceneBlock { key, bytes: b.freeze() }
        };
        let mut frame = test_frame(
            GpuScene {
                blocks: vec![block(1, 0.9, 0.2, 0), block(2, 0.1, 0.8, 1)],
                palette: Arc::new(Palette::with_stable(vec![[255, 0, 0, 255], [0, 0, 255, 255]])),
                ..Default::default()
            },
            1.0,
        );
        frame.view_proj = IDENTITY;
        let mut r = Renderer::new(&device, target, None);
        let reference = render_frame(&mut r, &device, &queue, &frame, true);
        let before = *r.stats().lock().unwrap();
        frame.coarse_lod_px = Some(2.0);
        assert_eq!(render_frame(&mut r, &device, &queue, &frame, true), reference);
        let after = *r.stats().lock().unwrap();
        assert_eq!(after.triangles + 1, before.triangles);
        assert_eq!(after.draw_calls + 1, before.draw_calls);
        frame.view_proj[2][0] = 1.0;
        let revealed = render_frame(&mut r, &device, &queue, &frame, true);
        assert_eq!(r.stats().lock().unwrap().triangles, before.triangles);
        frame.coarse_lod_px = None;
        assert_eq!(render_frame(&mut r, &device, &queue, &frame, true), revealed);
    }

    /// A GT 740 had no video memory left for the viewport's frame, and the app closed with "wgpu
    /// error: Out of Memory" (#7296). A frame the device refuses is drawn smaller instead, and the
    /// device's refusals are reported. A texture past the device's largest side stands in for
    /// one past its memory: the renderer is told the device takes larger textures than it does,
    /// and the device refuses them the same way. An error that escaped would panic here (the
    /// test device keeps wgpu's default handler).
    #[test]
    fn a_frame_the_device_refuses_is_drawn_smaller() {
        let Some((_, device, queue)) = crate::open_headless(crate::test_env::policy()).ok() else { return };
        let depth = crate::depth_format(&device, true);
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let scene_target = GpuTarget { format, depth: Some(depth), samples: 1, tess: false, oit: false, edges: false };
        let window_target = GpuTarget { format, depth: None, samples: 1, tess: false, oit: false, edges: false };
        let limit = device.limits().max_texture_dimension_2d;
        let red = |pixels: &[u8]| pixels.get((32 * 64 + 32) * 4..(32 * 64 + 32) * 4 + 4).is_some_and(|p| p[0] > 200 && p[1] < 60 && p[2] < 60);
        // Supersampled 4× (a wide, flat viewport) and at the viewport's own size: each frame is
        // refused at first, so drawn smaller, and the view still shows the model.
        for (width, ssaa) in [(limit / 2 + 64, 4.0), (limit * 2, 1.0)] {
            let mut r = Renderer::with_window_target(&device, scene_target, window_target, None);
            r.max_texture = limit.saturating_mul(4);
            let mut frame = test_frame(test_scene(), ssaa);
            frame.size_px = [width as f32, 64.0];
            let shown = render_frame(&mut r, &device, &queue, &frame, false);
            let size = r.pic.ss.as_ref().map(|ss| ss.size);
            assert!(r.pic.ss_ready && size.is_some_and(|[w, _]| w <= limit), "{width} px at {ssaa}×: drawn within the device ({size:?})");
            assert!(red(&shown), "{width} px at {ssaa}×: the view shows the model");
            let stats = r.stats().lock().map(|s| *s).unwrap_or_default();
            assert!(stats.lowered, "{width} px at {ssaa}×: the lower quality is reported");
            // The next frame asks for no more than the device gave.
            let budget = r.frame_budget;
            frame.view_proj[3][0] += 0.01;
            assert!(
                red(&render_frame(&mut r, &device, &queue, &frame, false)) && r.frame_budget == budget && r.pic.ss.as_ref().map(|ss| ss.size) == size
            );
        }
    }

    /// A frame drawn straight into the window's pass — a supersampling gain too small for a frame
    /// of its own (1.1×) — leaves nothing out even though the frames before it built the depth
    /// pyramid: no pyramid is bound for it. The offscreen frame before it does bind one.
    #[test]
    fn a_frame_drawn_straight_into_the_window_binds_no_depth_pyramid() {
        use super::*;
        use cad_values::Vec3;
        use std::sync::Arc;
        let Ok((_, device, queue)) = crate::open_headless(crate::test_env::policy()) else { return };
        if !gpu_cull::supported(&device) || hiz::Kernel::new(&device, 1).is_none() {
            return;
        }
        let depth = crate::depth_format(&device, true);
        let target = GpuTarget { format: wgpu::TextureFormat::Rgba8Unorm, depth: Some(depth), samples: 1, tess: false, oit: false, edges: false };
        let mut r = Renderer::new(&device, target, None);
        let scene = || {
            let mesh = cad_mesh::Mesh {
                positions: vec![Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0), Vec3::new(0.0, 10.0, 0.0), Vec3::new(0.0, 0.0, 10.0)],
                normals: vec![Vec3::Z; 4],
                triangles: vec![[0, 1, 2], [0, 1, 3], [0, 2, 3], [1, 2, 3]],
                tri_face: vec![0; 4],
                ..Default::default()
            };
            let mut part = InstancedMesh {
                key: 1,
                tris: Arc::new(SharedTris::new(&mesh)),
                instances: Vec::new(),
                look: InstanceLook::Opaque,
                levels: Vec::new(),
                closed: true,
                edges: None,
            };
            // One placement behind the other, so the last frame's depth has something to hide.
            for z in [-30.0, -210.0] {
                part.place([[1.0, 0.0, 0.0, -5.0], [0.0, 1.0, 0.0, -5.0], [0.0, 0.0, 1.0, z]], PaletteIndex(0));
            }
            GpuScene { instanced: vec![part], ..GpuScene::default() }
        };
        // The view frame's own projection and its turned depth, as the frame that built the
        // pyramid had them.
        let moving = |r: &mut Renderer, ssaa: f32, turn: f32| -> ([[f32; 4]; 4], Option<[f32; 4]>) {
            let mut frame = test_frame(scene(), ssaa);
            frame.occlusion = true;
            frame.view_proj[3][0] += turn;
            let (vp, turned) = (frame.view_proj, frame.turned_depth);
            render_frame(r, &device, &queue, &frame, true);
            (vp, turned)
        };
        let bound = |r: &Renderer| r.pic.model.gpu_cull.as_ref().is_some_and(|g| g.pyramid_bound());
        // The first frame makes the pyramid's pipelines, the second stores its depth and builds
        // the pyramid from it, and the third culls against it.
        moving(&mut r, 2.0, 0.0);
        moving(&mut r, 2.0, 0.05);
        let (built_with, turned) = moving(&mut r, 2.0, 0.1);
        assert!(r.hiz.as_ref().is_some_and(|h| h.vp.is_some()), "the moving frames built the pyramid");
        // The pyramid stores the view its frame was drawn with — the turned one on a reversed
        // depth buffer — because the cull turns the box's depths back with that same flag. Stored
        // unturned, near and far came out in opposite conventions and near geometry popped.
        let reversed = r.target.reversed_depth();
        let drawn_with = gpu_view_proj_turned(built_with, turned, reversed);
        assert_eq!(r.hiz.as_ref().and_then(|h| h.vp), Some(drawn_with), "the pyramid stores the view the frame was drawn with");
        if reversed {
            assert_ne!(drawn_with, built_with, "on a reversed buffer the drawn view is not the plain one, so this test means something");
        }
        assert!(bound(&r), "a frame drawn into a frame of its own culls against the pyramid");
        // 1.1× is under the 1.25× worth supersampling: drawn straight into the window's pass,
        // where the pyramid must leave nothing out.
        moving(&mut r, 1.1, 0.15);
        assert!(!r.pic.ss_ready, "1.1× makes no frame of its own");
        assert!(!bound(&r), "a frame drawn straight into the window's pass binds no depth pyramid");
    }

    /// A multisampled scene is resolved into textures nothing else writes. Direct3D 12 needs such a
    /// texture cleared before its first use, and on some AMD Radeon cards an uncleared one showed
    /// the scene as nothing at all: no grid, origin planes or bodies (#6828, #7157). Each new
    /// resolve texture is cleared once when it is made (not every frame), and the picture shows.
    #[test]
    fn new_resolve_targets_are_cleared_before_their_first_resolve() {
        let Some((adapter, device, queue)) = crate::open_headless(crate::test_env::policy()).ok() else { return };
        let depth = crate::depth_format(&device, true);
        let format = wgpu::TextureFormat::Rgba8Unorm;
        if ![format, depth].iter().all(|f| adapter.get_texture_format_features(*f).flags.sample_count_supported(4)) {
            return;
        }
        let window = GpuTarget { format, depth: None, samples: 1, tess: false, oit: false, edges: false };
        let mut r = Renderer::with_window_target(&device, GpuTarget { depth: Some(depth), samples: 4, ..window }, window, None);
        let middle = |pixels: &[u8]| -> [i32; 4] {
            let at = (32 * 64 + 32) * 4;
            std::array::from_fn(|i| pixels.get(at + i).map_or(-1, |v| i32::from(*v)))
        };
        let mut frame = test_frame(test_scene(), 1.0);
        let shown = middle(&render_frame(&mut r, &device, &queue, &frame, false));
        assert!(shown[0] > 200 && shown[1] < 60, "the multisampled scene shows its red triangle: {shown:?}");
        assert_eq!(r.resolve_clears, 1, "the new frame's resolved colour is cleared first");
        frame.view_proj[3][0] += 0.25;
        render_frame(&mut r, &device, &queue, &frame, false);
        assert_eq!(r.resolve_clears, 1, "a frame of the same size keeps its textures and clears nothing");
        // Supersampled: a larger frame, so new textures, cleared again.
        render_frame(&mut r, &device, &queue, &test_frame(test_scene(), 2.0), false);
        assert_eq!(r.resolve_clears, 2, "the supersampled frame's new resolved colour is cleared first");
        // See-through surfaces: the order-independent transparency's resolved sums too.
        if r.oit.is_some() {
            // A new scene key, so the renderer takes the see-through scene instead of keeping its own.
            let glass = Frame { key: 2, ..test_frame(two_layers([220, 40, 40, 128], [40, 40, 220, 128], true), 1.0) };
            render_frame(&mut r, &device, &queue, &glass, false);
            assert!(r.pic.model.see_through() && r.pic.oit_targets.is_some(), "the see-through frame is drawn with order-independent transparency");
            assert_eq!(r.resolve_clears, 5, "the frame's colour and both see-through sums are cleared first");
        }
        // One sample: the scene's own pass clears the texture it draws into, and nothing is resolved.
        let mut single = Renderer::with_window_target(&device, GpuTarget { depth: Some(depth), samples: 1, ..window }, window, None);
        render_frame(&mut single, &device, &queue, &test_frame(test_scene(), 1.0), false);
        assert!(single.pic.ss_ready, "the 1x scene is drawn offscreen too");
        assert_eq!(single.resolve_clears, 0, "at one sample no texture is resolved into");
    }

    /// The frame-rate readout's GPU time: while it asks, the view's passes are timed and a frame's
    /// times arrive a few frames later, without waiting; while it does not, nothing is timed.
    #[test]
    fn the_views_passes_are_timed_only_while_the_readout_asks() {
        let Some((adapter, _)) = crate::select::pick(crate::test_env::policy()) else { return };
        if !adapter.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
            return;
        }
        let Ok((device, queue)) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: crate::depth_features(&adapter) | wgpu::Features::TIMESTAMP_QUERY,
            required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
            ..Default::default()
        })) else {
            return;
        };
        let depth = crate::depth_format(&device, true);
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let target = GpuTarget { format, depth: Some(depth), samples: 1, tess: false, oit: false, edges: false };
        let frames = |r: &mut Renderer| {
            for i in 0..6 {
                // A new camera each frame: the picture is drawn again, not blitted.
                let mut frame = test_frame(two_layers([220, 40, 40, 128], [40, 40, 220, 128], true), 1.0);
                frame.view_proj[3][0] += 0.01 * i as f32;
                render_frame(r, &device, &queue, &frame, true);
            }
            r.stats().lock().map(|s| s.gpu).ok().flatten()
        };
        let mut idle = Renderer::new(&device, target, None);
        assert_eq!(frames(&mut idle), None, "nothing is timed unless the readout asks");
        assert!(idle.timer.is_none(), "no query set is made unless the readout asks");
        let mut timed = Renderer::new(&device, target, None);
        if let Ok(mut s) = timed.stats().lock() {
            s.time_passes = true;
        }
        let gpu = frames(&mut timed).expect("a timed frame's passes are read back within a few frames");
        assert!(gpu.passes >= 1 && gpu.slowest.starts_with("sc_"), "the view's own passes are timed: {gpu:?}");
        assert!(gpu.slowest_us <= gpu.span_us, "no pass outlasts the span of them all: {gpu:?}");
        if let Ok(mut s) = timed.stats().lock() {
            s.time_passes = false;
        }
        assert_eq!(frames(&mut timed), None, "the times go once the readout stops asking");
        // A still view: the same frame again shows the picture already drawn, which records no
        // passes. Timing asked for over it draws a frame once, so its times come all the same; and
        // once more where that frame's timestamps read back empty (a new query set's on Metal).
        let mut still = Renderer::new(&device, target, None);
        let frame = test_frame(two_layers([220, 40, 40, 128], [40, 40, 220, 128], true), 1.0);
        render_frame(&mut still, &device, &queue, &frame, true);
        if let Ok(mut s) = still.stats().lock() {
            s.time_passes = true;
        }
        for _ in 0..6 {
            render_frame(&mut still, &device, &queue, &frame, true);
        }
        assert!(still.stats().lock().ok().and_then(|s| s.gpu).is_some(), "a still view's passes are timed once timing is asked for");
    }

    /// The Render workspace's preview once painted the modelling viewport's last frame instead of
    /// its own (#5119): after a frame with see-through surfaces, drawn offscreen for
    /// order-independent transparency, it stayed frozen on that frame whatever the camera did.
    #[test]
    fn product_preview_never_paints_the_last_modelling_frame() {
        let Some((_, device, queue)) = crate::open_headless(crate::test_env::policy()).ok() else { return };
        let depth = crate::depth_format(&device, true);
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let mut r = Renderer::new(&device, GpuTarget { format, depth: Some(depth), samples: 1, tess: false, oit: false, edges: false }, None);
        let middle = |pixels: &[u8]| -> [i32; 4] {
            let at = (32 * 64 + 32) * 4;
            std::array::from_fn(|i| pixels.get(at + i).map_or(-1, |v| i32::from(*v)))
        };
        let red = [220, 40, 40, 128];
        let model = middle(&render_frame(&mut r, &device, &queue, &test_frame(two_layers(red, red, true), 1.0), true));
        assert!(r.pic.ss_ready, "the see-through modelling frame is drawn offscreen");
        assert!(model[0] > model[2] + 60, "the modelling frame shows its red layers: {model:?}");
        let mut product = GpuScene::default();
        let blue = product.color([40, 80, 220, 255]);
        for p in [[-5.0, -5.0], [5.0, -5.0], [5.0, 5.0], [-5.0, -5.0], [5.0, 5.0], [-5.0, 5.0]] {
            product.tri([p[0], p[1], 0.0], [0.0, 0.0, 1.0], blue);
        }
        let mut frame = test_frame(product, 1.0);
        frame.product = true;
        let preview = middle(&render_frame(&mut r, &device, &queue, &frame, true));
        assert!(preview[2] > preview[0] + 60, "the preview shows its own blue square: {preview:?}");
    }

    /// A device lost before or during the startup check ends it with `DeviceLost` instead of
    /// waiting on the lost device, which panics inside wgpu (#35617).
    #[test]
    fn startup_msaa_check_on_a_lost_device_returns_an_error() {
        let (_adapter, device, queue) = match crate::open_headless(crate::test_env::policy()) {
            Ok(d) => d,
            Err(e @ crate::GpuError::NoAdapter(_)) if crate::test_env::skip_unless_required(crate::test_env::required(), &e) => return,
            Err(e) => panic!("the startup check needs a GPU: {e}"),
        };
        let depth = crate::depth_format(&device, true);
        let window = GpuTarget { format: wgpu::TextureFormat::Rgba8Unorm, depth: None, samples: 1, tess: false, oit: false, edges: false };
        let mut renderer = Renderer::with_window_target(&device, GpuTarget { depth: Some(depth), ..window }, window, None);
        let lost = crate::DeviceLost::default();
        lost.mark("test: device lost");
        assert!(matches!(renderer.check_msaa_watching(&device, &queue, &lost), Err(crate::GpuError::DeviceLost)));
    }

    /// The startup check that picks the viewport's anti-aliasing: it passes where the device
    /// draws the multisampled view, and a blank 1x resolve is detected. A machine with no
    /// software adapter has nothing to check, so the check is skipped there instead of failing
    /// the build (`VIEWPORT_TEST_REQUIRE_GPU=1` makes a missing adapter a failure, as in CI).
    #[test]
    fn startup_msaa_check_passes_and_detects_a_blank_resolve() {
        let (adapter, device, queue) = match crate::open_headless(crate::test_env::policy()) {
            Ok(d) => d,
            Err(e @ crate::GpuError::NoAdapter(_)) if crate::test_env::skip_unless_required(crate::test_env::required(), &e) => return,
            Err(e) => panic!("the startup check needs a GPU: {e}"),
        };
        let depth = crate::depth_format(&device, true);
        for format in [wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureFormat::Bgra8Unorm, wgpu::TextureFormat::Bgra8UnormSrgb] {
            let window = GpuTarget { format, depth: None, samples: 1, tess: false, oit: false, edges: false };
            for samples in [1, 4] {
                if ![format, depth].iter().all(|f| adapter.get_texture_format_features(*f).flags.sample_count_supported(samples)) {
                    continue;
                }
                let target = GpuTarget { depth: Some(depth), samples, ..window };
                let mut renderer = Renderer::with_window_target(&device, target, window, None);
                let start = std::time::Instant::now();
                assert_eq!(renderer.check_msaa(&device, &queue).unwrap(), super::MsaaCheck::Passed);
                eprintln!("startup check: {} {format:?} {samples}x: {:?}", adapter.get_info().name, start.elapsed());
                assert!(
                    renderer.pic.model.key.is_none() && renderer.pic.highlight.key.is_none() && renderer.pic.ss.is_none(),
                    "probe uploads must not replace the first real frame"
                );
                assert_eq!(renderer.target().samples, samples);
                assert_eq!(renderer.check_msaa_with(&device, &queue, 1).unwrap(), super::MsaaCheck::FailedAtOne);
                assert_eq!(renderer.target().samples, samples, "a blank 1x result must preserve the selected count");
                assert_eq!(
                    renderer.check_msaa_with(&device, &queue, 4).unwrap(),
                    if samples > 1 { super::MsaaCheck::Fallback } else { super::MsaaCheck::Passed }
                );
                assert_eq!(renderer.target().samples, 1);
                assert_eq!(renderer.check_msaa(&device, &queue).unwrap(), super::MsaaCheck::Passed);
            }
        }
    }

    /// An OpenGL adapter under the tests' policy, with the window's device as egui-wgpu asks for it
    /// (WebGL2 limits, textures up to 8192). `None` where no OpenGL adapter qualifies; on Linux with
    /// `VIEWPORT_TEST_REQUIRE_GPU=1`, as in CI (Mesa's llvmpipe), a missing one fails.
    fn opengl_window_device() -> Option<(wgpu::Adapter, wgpu::Device, wgpu::Queue)> {
        let mut descriptor = crate::instance_descriptor_from_env();
        descriptor.backends = wgpu::Backends::GL;
        // As in `opengl_draws_grid_lines_in_every_direction_and_at_a_point` (#15410).
        descriptor.flags.remove(wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL);
        let instance = crate::select::start_instance(descriptor);
        // Never dropped, as in that test (#10232).
        std::mem::forget(instance.clone());
        let policy = crate::test_env::policy();
        let Some((adapter, _)) = crate::select::pick_among(pollster::block_on(instance.enumerate_adapters(wgpu::Backends::GL)), policy) else {
            let why = format!("no OpenGL adapter qualifies under {}", policy.name());
            assert!(!(cfg!(target_os = "linux") && crate::test_env::required()), "{why}");
            eprintln!("skipped: {why}");
            return None;
        };
        assert_eq!(adapter.get_info().backend, wgpu::Backend::Gl);
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits:
                wgpu::Limits { max_texture_dimension_2d: 8192, ..wgpu::Limits::downlevel_webgl2_defaults() }.using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .expect("the OpenGL adapter opens a device");
        Some((adapter, device, queue))
    }

    /// The window formats `adapter` multisamples 4x together with `depth`, as viewport targets.
    fn opengl_4x_windows(adapter: &wgpu::Adapter, depth: wgpu::TextureFormat) -> Vec<GpuTarget> {
        [wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureFormat::Bgra8Unorm, wgpu::TextureFormat::Bgra8UnormSrgb]
            .into_iter()
            .filter(|format| [*format, depth].iter().all(|f| adapter.get_texture_format_features(*f).flags.sample_count_supported(4)))
            .map(|format| GpuTarget { format, depth: None, samples: 1, tess: false, oit: false, edges: false })
            .collect()
    }

    /// Desktop OpenGL draws the scene at the saved anti-aliasing count where the startup check
    /// shows it draws, and 1x where it doesn't; either way, what the check keeps keeps drawing.
    /// Each format is drawn again five times at the count the check kept: a driver whose 4x passed
    /// the check once and came out black afterwards would fail here. Mesa's llvmpipe OpenGL (CI's
    /// software adapter) has given both answers at 4x: 4x on Mesa 26.0, and a black 4x resolve
    /// that the check turned into 1x on Mesa 25.2 in CI.
    #[test]
    fn opengl_startup_msaa_check_decides_from_what_it_draws() {
        let Some((adapter, device, queue)) = opengl_window_device() else { return };
        let depth = crate::depth_format(&device, true);
        let windows = opengl_4x_windows(&adapter, depth);
        for window in &windows {
            let mut renderer = Renderer::with_window_target(&device, GpuTarget { depth: Some(depth), samples: 4, ..*window }, *window, None);
            let decided = renderer.check_msaa(&device, &queue).unwrap();
            let kept = renderer.target().samples;
            match decided {
                super::MsaaCheck::Passed => assert_eq!(kept, 4, "{:?}: 4x kept where it draws", window.format),
                super::MsaaCheck::Fallback => assert_eq!(kept, 1, "{:?}: 1x where 4x came out blank", window.format),
                super::MsaaCheck::FailedAtOne => panic!("{:?}: OpenGL drew nothing at 1x either", window.format),
            }
            for again in 0..5 {
                assert_eq!(
                    renderer.check_msaa(&device, &queue).unwrap(),
                    super::MsaaCheck::Passed,
                    "{:?}: the kept {kept}x stops drawing (draw {again})",
                    window.format
                );
            }
            eprintln!("OpenGL anti-aliasing check: {} {:?} at 4x: {decided:?}, keeps {kept}x", adapter.get_info().name, window.format);
        }
        assert!(!windows.is_empty() || !cfg!(target_os = "linux"), "llvmpipe's OpenGL multisamples every window format");
    }

    /// The black frames OpenGL multisampling once gave (#5605): a driver whose 4x resolve comes out
    /// black. The check's test seam (`check_msaa_with`'s blank count) clears the multisampled
    /// resolve to black after the scene is drawn, as such a driver leaves it, on a real OpenGL
    /// device. The check must see the blank picture and replace the renderer with a 1x one that
    /// draws; the app then runs at 1x for the session (`build_wgpu`'s `MsaaCheck::Fallback`).
    #[test]
    fn opengl_a_black_multisampled_resolve_falls_back_to_1x() {
        let Some((adapter, device, queue)) = opengl_window_device() else { return };
        let depth = crate::depth_format(&device, true);
        let windows = opengl_4x_windows(&adapter, depth);
        for window in &windows {
            let mut renderer = Renderer::with_window_target(&device, GpuTarget { depth: Some(depth), samples: 4, ..*window }, *window, None);
            assert_eq!(
                renderer.check_msaa_with(&device, &queue, 4).unwrap(),
                super::MsaaCheck::Fallback,
                "{:?}: a black 4x resolve is caught",
                window.format
            );
            assert_eq!(renderer.target().samples, 1, "{:?}: the session draws 1x", window.format);
            // The 1x replacement really draws.
            assert_eq!(renderer.check_msaa(&device, &queue).unwrap(), super::MsaaCheck::Passed, "{:?}: 1x draws", window.format);
            assert_eq!(renderer.target().samples, 1);
            // Black at 1x too: nothing proves another count, so the check changes nothing.
            let mut both = Renderer::with_window_target(&device, GpuTarget { depth: Some(depth), samples: 4, ..*window }, *window, None);
            assert_eq!(both.check_msaa_with(&device, &queue, 1).unwrap(), super::MsaaCheck::FailedAtOne);
        }
        assert!(!windows.is_empty() || !cfg!(target_os = "linux"), "llvmpipe's OpenGL multisamples every window format");
    }

    /// Ambient occlusion draws its own depth map before the scene. On OpenGL ES (Android's emulator)
    /// that map stayed attached when the scene's depth texture took its place, and the view came out
    /// empty (#39089). Drawn as the app draws: offscreen, into a window with one sample and no depth.
    #[test]
    fn opengl_draws_the_model_with_ambient_occlusion_on() {
        let Some((adapter, device, queue)) = opengl_window_device() else { return };
        let window = GpuTarget { format: wgpu::TextureFormat::Rgba8Unorm, depth: None, samples: 1, tess: false, oit: false, edges: false };
        let depth = Some(crate::depth_format(&device, true));
        let mut renderer = Renderer::with_window_target(&device, GpuTarget { depth, ..window }, window, None);
        for (key, ao_radius) in [(1, 0.0), (2, 1.0), (3, 1.0)] {
            let mut scene = GpuScene::default();
            let blue = scene.color([40, 80, 220, 255]);
            for [x, y] in [[-5.0, -5.0], [5.0, -5.0], [5.0, 5.0], [-5.0, -5.0], [5.0, 5.0], [-5.0, 5.0]] {
                scene.tri([x, y, 0.0], [0.0, 0.0, 1.0], blue);
            }
            let frame = Frame { key, ao_radius, ..test_frame(scene, 1.0) };
            let picture = render_frame(&mut renderer, &device, &queue, &frame, false);
            let drawn = picture.as_chunks::<4>().0.iter().filter(|p| p[2] > p[0].saturating_add(40)).count();
            // The square covers half the 64 x 64 view each way.
            assert!((900..=1150).contains(&drawn), "{}: radius {ao_radius} draws {drawn} pixels of the square", adapter.get_info().name);
        }
    }

    /// Two see-through squares, one at z = 5 (near) and one at z = -5, in `near` and `far`
    /// colours, given near first or far first.
    fn two_layers(near: [u8; 4], far: [u8; 4], near_first: bool) -> GpuScene {
        let mut sc = GpuScene::default();
        let mut layers = [(5.0f32, near), (-5.0, far)];
        if !near_first {
            layers.reverse();
        }
        for (z, c) in layers {
            let c = sc.color(c);
            for p in [[-5.0, -5.0], [5.0, -5.0], [5.0, 5.0], [-5.0, -5.0], [5.0, 5.0], [-5.0, 5.0]] {
                sc.glass_tri([p[0], p[1], z], [0.0, 0.0, 1.0], c);
            }
        }
        sc
    }

    /// An opaque part seen through translucent stock has the same colour in the
    /// live preview as after applying it, with either transparency path.
    #[test]
    fn preview_glass_blends_over_the_model_as_after_apply() {
        let part = || {
            let mut sc = GpuScene::default();
            let blue = sc.color([40, 80, 220, 255]);
            for [x, y] in [[-8.0, -8.0], [8.0, -8.0], [0.0, 8.0]] {
                sc.tri([x, y, 0.0], [0.0, 0.0, 1.0], blue);
            }
            sc
        };
        let stock = |sc: &mut GpuScene| {
            let amber = sc.color([245, 158, 11, 89]);
            for [x, y] in [[-9.0, -9.0], [9.0, -9.0], [0.0, 9.0]] {
                sc.glass_tri([x, y, 5.0], [0.0, 0.0, 1.0], amber);
            }
        };
        for oit in [true, false] {
            let Some(bare) = middle_pixel(part(), oit) else {
                crate::test_env::skip_unless_required(crate::test_env::required(), &"no GPU adapter");
                return;
            };
            let mut applied = part();
            stock(&mut applied);
            let expected = middle_pixel(applied, oit).unwrap();
            assert_ne!(expected, bare, "the stock tints the part");
            let mut preview = GpuScene::default();
            stock(&mut preview);
            let pixel =
                middle_pixel_with_layers(wgpu::TextureFormat::Rgba8Unorm, None, part(), GpuScene::default(), [None, Some(preview)], oit, 1, [0.0; 4]);
            assert_eq!(pixel, Some(expected), "preview and applied stock, OIT {oit}");
            // A preview hidden while it is rolled back for a pick (`pv_hide`) takes its stock along.
            let Ok((_, device, queue)) = crate::open_headless(crate::test_env::policy()) else { return };
            let target = GpuTarget {
                format: wgpu::TextureFormat::Rgba8Unorm,
                depth: Some(crate::depth_format(&device, true)),
                samples: 1,
                tess: false,
                oit: false,
                edges: false,
            };
            let mut r = Renderer::new(&device, target, None);
            if !oit {
                r.oit = None;
            }
            let middle = |pixels: Vec<u8>| -> Option<[u8; 4]> { pixels.get((32 * 64 + 32) * 4..)?.get(..4)?.try_into().ok() };
            let mut preview = GpuScene::default();
            stock(&mut preview);
            let mut frame = test_frame(part(), 1.0);
            frame.pv_key = 4;
            frame.pv_slot = Arc::new(Mutex::new(Some(preview)));
            assert_eq!(middle(render_frame(&mut r, &device, &queue, &frame, true)), Some(expected), "the same renderer shows it, OIT {oit}");
            frame.pv_hide = true;
            assert_eq!(middle(render_frame(&mut r, &device, &queue, &frame, true)), Some(bare), "a hidden preview's stock is not drawn, OIT {oit}");
        }
    }

    /// A section caps the cut of a closed see-through body the live preview draws as it caps the
    /// applied body's (#20870): the preview's `cut_glass` is in the crossing count, the fill and
    /// the cap. Left out of it, as an open body is, the cut shows the far wall see-through.
    #[test]
    fn a_section_caps_closed_preview_glass_as_after_apply() {
        // The wall of a body towards the eye (z = 5) and the one away from it (z = -5), both
        // wound outwards, seen down -Z.
        let walls = |closed: bool| {
            let mut sc = GpuScene::default();
            let amber = sc.color([245, 158, 11, 89]);
            let near = ([[-9.0, -9.0, 5.0], [9.0, -9.0, 5.0], [0.0, 9.0, 5.0]], [0.0, 0.0, 1.0]);
            let far = ([[-9.0, -9.0, -5.0], [0.0, 9.0, -5.0], [9.0, -9.0, -5.0]], [0.0, 0.0, -1.0]);
            for (corners, normal) in [near, far] {
                for p in corners {
                    if closed {
                        sc.closed_glass_tri(p, normal, amber, None);
                    } else {
                        sc.glass_tri(p, normal, amber);
                    }
                }
            }
            sc
        };
        // Hides everything with z > 0, the near wall with it: the middle pixel looks into the body.
        let cut = [0.0, 0.0, 1.0, 0.0];
        for oit in [true, false] {
            let pixel = |model: GpuScene, preview: Option<GpuScene>| {
                middle_pixel_with_layers(wgpu::TextureFormat::Rgba8Unorm, None, model, GpuScene::default(), [None, preview], oit, 1, cut)
            };
            let Some(applied) = pixel(walls(true), None) else {
                crate::test_env::skip_unless_required(crate::test_env::required(), &"no GPU adapter");
                return;
            };
            let uncapped = pixel(GpuScene::default(), Some(walls(false)));
            assert_ne!(uncapped, Some(applied), "the cap is not what a see-through wall shows, OIT {oit}");
            assert_eq!(pixel(GpuScene::default(), Some(walls(true))), Some(applied), "preview and applied cut, OIT {oit}");
        }
    }

    /// Two bodies' far walls in one plane, seen through a section: the cut takes one body's
    /// colour, the earlier hatch's, whichever body is drawn first. Skipped without a GPU adapter.
    #[test]
    fn a_section_colours_coincident_far_walls_by_hatch_not_drawing_order() {
        let walls = |order: [u8; 2]| {
            let mut palette = Palette::with_stable(vec![[40, 80, 220, 255], [220, 40, 40, 255]]);
            for hatch in [0, 1] {
                assert!(palette.set_hatch(PaletteIndex(hatch.into()), solidcraft_viewport::hatch::Hatch(hatch)));
            }
            let mut sc = GpuScene::with_palette(palette);
            for hatch in order {
                for p in [[-9.0, -9.0, -5.0], [0.0, 9.0, -5.0], [9.0, -9.0, -5.0]] {
                    sc.tri(p, [0.0, 0.0, -1.0], PaletteIndex(hatch.into()));
                }
            }
            sc
        };
        let cut = [0.0, 0.0, 1.0, 0.0];
        let pixel = |order| middle_pixel_cut(walls(order), GpuScene::default(), false, 1, cut);
        let Some(first) = pixel([0, 1]) else {
            crate::test_env::skip_unless_required(crate::test_env::required(), &"no GPU adapter");
            return;
        };
        assert!(first[2] > first[0], "the earlier hatch's body colours the cut: {first:?}");
        assert_eq!(pixel([1, 0]), Some(first), "drawn the other way round");
    }

    /// Order-independent transparency: the same see-through layers give the same picture in
    /// whichever order they come, the same as sorting them where they share a colour, and close to
    /// it where they do not (the weighted average of their colours, by how much they cover).
    /// Skipped without a GPU adapter.
    #[test]
    fn see_through_layers_blend_in_any_order() {
        let (blue, red) = ([40, 80, 220, 128], [220, 40, 40, 128]);
        let Some(either) = middle_pixel(two_layers(blue, red, true), true) else {
            eprintln!("skipping: no GPU adapter");
            return;
        };
        let other = middle_pixel(two_layers(blue, red, false), true).unwrap();
        assert!(either.iter().zip(other).all(|(a, b)| a.abs_diff(b) <= 1), "{either:?} vs {other:?}");
        let near = |a: [u8; 4], b: [u8; 4], by: u8| a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= by);
        let same = middle_pixel(two_layers(blue, blue, false), true).unwrap();
        let sorted = middle_pixel(two_layers(blue, blue, false), false).unwrap();
        assert!(near(same, sorted, 3), "one colour: {same:?} vs sorted {sorted:?}");
        let sorted = middle_pixel(two_layers(blue, red, false), false).unwrap();
        assert!(near(either, sorted, 48), "two colours: {either:?} vs sorted {sorted:?}");
        assert!(either[0] > 100 && either[2] > 100, "both colours show: {either:?}");
    }

    /// An edge of a see-through body in front was washed out wherever a faded or see-through face
    /// lay behind it: neither those faces nor the edges write depth, and the faces were drawn
    /// after the edges, so they blended over them as if the edge were behind. An edge now hides
    /// the see-through faces behind it, sorted or not, and one behind a see-through face is still
    /// seen through it. A line thinner than a pixel covers only part of it, so the faces behind
    /// still show in the rest.
    #[test]
    fn see_through_faces_behind_an_edge_do_not_wash_it_out() {
        let (blue, red, black) = ([40, 80, 220, 128], [220, 40, 40, 128], [0, 0, 0, 255]);
        // A see-through square at z = 5 with an edge across it at `edge_z`, and `behind` (a faded
        // or see-through square at z = -5, or nothing).
        let scene = |edge_z: f32, behind: Option<bool>, width: f32| {
            let mut sc = GpuScene::default();
            let front = sc.color(blue);
            let back = sc.color(red);
            let square = [[-5.0, -5.0], [5.0, -5.0], [5.0, 5.0], [-5.0, -5.0], [5.0, 5.0], [-5.0, 5.0]];
            for p in square {
                sc.glass_tri([p[0], p[1], 5.0], [0.0, 0.0, 1.0], front);
            }
            for p in square {
                match behind {
                    Some(true) => sc.trans_tri([p[0], p[1], -5.0], [0.0, 0.0, 1.0], back),
                    Some(false) => sc.glass_tri([p[0], p[1], -5.0], [0.0, 0.0, 1.0], back),
                    None => {}
                }
            }
            let edge = sc.color(black);
            // Through the middle pixel's centre (64 pixels over 20 units), which a line thinner
            // than a pixel, drawn a pixel wide, must cover to be seen there.
            let y = -10.0 / 64.0;
            sc.line([-5.0, y, edge_z], [5.0, y, edge_z], edge, width, false);
            sc
        };
        let near = |a: [u8; 4], b: [u8; 4]| a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 3);
        for oit in [true, false] {
            let Some(alone) = middle_pixel(scene(5.0, None, 4.0), oit) else {
                eprintln!("skipping: no GPU adapter");
                return;
            };
            for faded in [true, false] {
                let shown = middle_pixel(scene(5.0, Some(faded), 4.0), oit).unwrap();
                assert!(near(shown, alone), "oit {oit}, faded {faded}: the front edge looks as it does with nothing behind: {shown:?} vs {alone:?}");
            }
            // An edge behind the front square is still seen through it.
            let behind = middle_pixel(scene(-5.0, Some(true), 4.0), oit).unwrap();
            assert!(behind[2] > 60, "oit {oit}: an edge behind a see-through face is tinted by it: {behind:?}");
            // A line narrower than a pixel leaves part of it to the face behind.
            let thin_alone = middle_pixel(scene(5.0, None, 0.75), oit).unwrap();
            let thin = middle_pixel(scene(5.0, Some(true), 0.75), oit).unwrap();
            assert!(!near(thin, thin_alone), "oit {oit}: the faded face behind still shows past a thin line: {thin:?} vs {thin_alone:?}");
        }
    }

    /// Regression test for #23422: at an oblique angle, opaque faces pushed back by [`FACE_BIAS`]
    /// must still beat flush or coplanar see-through model faces (glass or faded), while a thin
    /// see-through face in front of an opaque face and a sketch overlay coplanar with an opaque
    /// face still show over it. Tested with both OIT and sorted fallback, on both reversed and
    /// standard depth buffers.
    #[test]
    fn opaque_face_flush_on_see_through_face_stays_in_front_at_oblique_angle() {
        let white = [250, 250, 250, 255];
        let green = [32, 128, 64, 191];
        let n = [0.0, -std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2];
        let add_tilted = |sc: &mut GpuScene, half: f32, z_off: f32, col: PaletteIndex, kind: u8| {
            let pts = [[-half, -half], [half, -half], [half, half], [-half, -half], [half, half], [-half, half]];
            for [x, y] in pts {
                let p = [x, y, y + z_off];
                match kind {
                    0 => sc.tri(p, n, col),
                    1 => sc.glass_tri(p, n, col),
                    _ => sc.trans_tri(p, n, col),
                }
            }
        };
        let near = |a: [u8; 4], b: [u8; 4]| a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 2);

        for (depth_fmt, oit) in
            [(wgpu::TextureFormat::Depth32Float, true), (wgpu::TextureFormat::Depth32Float, false), (wgpu::TextureFormat::Depth24Plus, false)]
        {
            let run_px =
                |sc: GpuScene, sk: GpuScene| middle_pixel_on_depth(wgpu::TextureFormat::Rgba8Unorm, Some(depth_fmt), sc, sk, oit, 1, [0.0; 4]);

            // Baseline: opaque white tilted quad alone at z = y + 0.01.
            let mut solo = GpuScene::default();
            let cw = solo.color(white);
            add_tilted(&mut solo, 4.0, 0.01, cw, 0);
            let Some(opaque_alone) = run_px(solo, GpuScene::default()) else {
                eprintln!("skipping: no GPU adapter");
                return;
            };
            assert!(opaque_alone[0] > 180 && opaque_alone[0].abs_diff(opaque_alone[1]) <= 2, "baseline should be neutral white: {opaque_alone:?}");

            // 1. Thin (0.01 mm) opaque white face lying flush on a tilted glass green face (z = y):
            // 1 px of slope is 0.3125 mm >> 0.01 mm, so without SEE_THROUGH_BIAS the glass covers it.
            let mut flush_glass = GpuScene::default();
            let (cw, cg) = (flush_glass.color(white), flush_glass.color(green));
            add_tilted(&mut flush_glass, 8.0, 0.0, cg, 1);
            add_tilted(&mut flush_glass, 4.0, 0.01, cw, 0);
            let px = run_px(flush_glass, GpuScene::default()).unwrap();
            assert!(near(px, opaque_alone), "{depth_fmt:?} oit={oit}: flush opaque on glass covered by glass: {px:?} vs {opaque_alone:?}");

            // 2. Exactly coplanar opaque face (z = y, half=4) on glass face (z = y, half=8):
            // opaque must win without z-fighting despite different triangle extents.
            let mut coplanar = GpuScene::default();
            let (cw, cg) = (coplanar.color(white), coplanar.color(green));
            add_tilted(&mut coplanar, 8.0, 0.0, cg, 1);
            add_tilted(&mut coplanar, 4.0, 0.0, cw, 0);
            let px = run_px(coplanar, GpuScene::default()).unwrap();
            assert!(near(px, opaque_alone), "{depth_fmt:?} oit={oit}: coplanar opaque on glass covered by glass: {px:?} vs {opaque_alone:?}");

            // 3. Reverse: thin (0.01 mm) glass green face IN FRONT OF opaque white face must still
            // show over it at the same oblique angle.
            let mut glass_on_opaque = GpuScene::default();
            let (cw, cg) = (glass_on_opaque.color(white), glass_on_opaque.color(green));
            add_tilted(&mut glass_on_opaque, 8.0, 0.0, cw, 0);
            add_tilted(&mut glass_on_opaque, 4.0, 0.01, cg, 1);
            let px = run_px(glass_on_opaque, GpuScene::default()).unwrap();
            assert!(px[1] > px[0] + 20, "{depth_fmt:?} oit={oit}: thin glass in front of opaque must tint it green: {px:?}");

            // 4. Flush opaque white face on faded model face (m.trans) must also stay in front.
            let mut flush_faded = GpuScene::default();
            let (cw, cg) = (flush_faded.color(white), flush_faded.color(green));
            add_tilted(&mut flush_faded, 8.0, 0.0, cg, 2);
            add_tilted(&mut flush_faded, 4.0, 0.01, cw, 0);
            let px = run_px(flush_faded, GpuScene::default()).unwrap();
            assert!(near(px, opaque_alone), "{depth_fmt:?} oit={oit}: flush opaque on faded covered: {px:?} vs {opaque_alone:?}");

            // 5. Sketch translucent fill (sk.trans) coplanar with an opaque face stays in front.
            let mut base = GpuScene::default();
            let cw = base.color(white);
            add_tilted(&mut base, 8.0, 0.0, cw, 0);
            let mut sk = GpuScene::default();
            let cg = sk.color(green);
            add_tilted(&mut sk, 4.0, 0.0, cg, 2);
            let px = run_px(base, sk).unwrap();
            assert!(px[1] > px[0] + 20, "{depth_fmt:?} oit={oit}: coplanar sketch fill must still tint opaque face: {px:?}");
        }
    }

    #[test]
    fn glass_is_drawn_far_to_near() {
        // Two triangles at z = 5 and z = -5, given near first; looking down from +Z.
        let mut sc = GpuScene::default();
        let red = sc.color([255, 0, 0, 100]);
        for z in [5.0f32, -5.0] {
            for p in [[0.0, 0.0, z], [1.0, 0.0, z], [0.0, 1.0, z]] {
                sc.glass_tri(p, [0.0, 0.0, 1.0], red);
            }
        }
        let sorted = sort_back_to_front(&sc.glass, [0.0, 0.0, 1.0]);
        let z0 = f32::from_le_bytes(sorted[8..12].try_into().unwrap());
        assert_eq!(z0, -5.0, "the far triangle first");
        assert_eq!(sorted.len(), sc.glass.len());
        // Seen from below, the order flips.
        let sorted = sort_back_to_front(&sc.glass, [0.0, 0.0, -1.0]);
        assert_eq!(f32::from_le_bytes(sorted[8..12].try_into().unwrap()), 5.0);
    }

    /// A model edge's segment record holds its two ends in the part's frame and the B-rep edge
    /// it is on, one record per segment of each edge drawn.
    #[test]
    fn an_edge_segment_records_its_ends_and_its_edge() {
        let mesh = cad_mesh::Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::new(0.0, 2.0, 0.0), Vec3::new(0.0, 0.0, 3.0)],
            normals: vec![Vec3::Z; 4],
            triangles: vec![[0, 1, 2], [0, 3, 1]],
            tri_face: vec![4, 7],
            edges: vec![vec![Vec3::ZERO, Vec3::X], vec![Vec3::X, Vec3::new(0.0, 2.0, 0.0)]],
            edge_faces: vec![vec![4, 7], vec![4]],
            ..Default::default()
        };
        let e = SharedEdges::new(&mesh, |_| true, Vec::new());
        assert_eq!(e.segments(), 2);
        let (records, _) = &e.levels[0];
        assert_eq!(records.len(), 2 * EDGE_SEG_SIZE);
        let f = |at: usize| f32::from_le_bytes(records[at..at + 4].try_into().unwrap());
        let u = |at: usize| u32::from_le_bytes(records[at..at + 4].try_into().unwrap());
        assert_eq!([f(0), f(4), f(8), f(16), f(20), f(24)], [0.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
        assert_eq!([u(12), u(28)], [0, 0], "no flags; the first B-rep edge");
        let second = EDGE_SEG_SIZE;
        assert_eq!([f(second), f(second + 16), f(second + 20)], [1.0, 0.0, 2.0]);
        assert_eq!(u(second + 28), 1, "the second B-rep edge");
    }

    /// `GpuScene::merged` keeps every triangle the scene holds: the blocks' PBR runs as well as
    /// their opaque ones, and the PBR placements' triangles.
    #[test]
    fn merged_keeps_block_pbr_runs_and_pbr_placements() {
        let mut b = BlockBuilder::default();
        b.triangle([[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], [[0.0, 0.0, 1.0]; 3], PaletteIndex(0), TriClass::Opaque);
        b.triangle([[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], [[0.0, 0.0, 1.0]; 3], PaletteIndex(0), TriClass::Pbr);
        let mesh = Arc::new(cad_mesh::Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y],
            normals: vec![Vec3::Z; 3],
            triangles: vec![[0, 1, 2]],
            ..Default::default()
        });
        let mut instanced = InstancedMesh {
            key: 7,
            tris: Arc::new(SharedTris::new(&mesh)),
            instances: Vec::new(),
            look: InstanceLook::Pbr,
            levels: Vec::new(),
            closed: true,
            edges: None,
        };
        instanced.place([[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]], PaletteIndex(1));
        let scene = GpuScene { blocks: vec![SceneBlock { key: 3, bytes: b.freeze() }], instanced: vec![instanced], ..GpuScene::default() };
        let merged = scene.merged();
        // The opaque and PBR block triangles, then the PBR placement's one triangle.
        assert_eq!(merged.tris.len(), 2 * 3 * TRI_SIZE + 3 * TRI_SIZE, "merged drops no triangle the scene holds");
    }

    /// A part with one edge segment (0,0,0)-(1,0,0), placed at x = 0 and x = 10 with edge and
    /// hidden edge indices `a` and `b`.
    fn two_placed_edges(a: u32, b: u32) -> InstancedMesh {
        let mesh = cad_mesh::Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y],
            normals: vec![Vec3::Z; 3],
            triangles: vec![[0, 1, 2]],
            tri_face: vec![0],
            edges: vec![vec![Vec3::ZERO, Vec3::X]],
            edge_faces: vec![vec![0]],
            ..Default::default()
        };
        let mut m = InstancedMesh {
            key: 1,
            tris: Arc::new(SharedTris::default()),
            instances: Vec::new(),
            look: InstanceLook::Opaque,
            levels: Vec::new(),
            closed: true,
            edges: Some(Arc::new(SharedEdges::new(&mesh, |_| true, Vec::new()))),
        };
        for x in [0.0, 10.0] {
            m.place_edged([[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]], PaletteIndex(0), PaletteIndex(a), PaletteIndex(b));
        }
        m
    }

    /// Each line record's start x, palette index and width word.
    fn line_words(bytes: &[u8]) -> Vec<(f32, u32, u32)> {
        let u = |l: &[u8], at: usize| u32::from_le_bytes([l[at], l[at + 1], l[at + 2], l[at + 3]]);
        bytes.as_chunks::<LINE_SIZE>().0.iter().map(|l| (f32::from_bits(u(l, 0)), u(l, 24), u(l, 28))).collect()
    }

    /// Instanced edges with no segment buffer are drawn as the scene's own lines, every
    /// placement's; but after the device refused a buffer of the same upload (which fails and
    /// keeps the previous picture) they are not expanded at all: for a large assembly that was
    /// hundreds of megabytes thrown away with the upload.
    #[test]
    fn a_refused_upload_does_not_expand_instanced_edges() {
        let _ = take_upload_failure();
        let sc = GpuScene { instanced: vec![two_placed_edges(3, 4)], instanced_hidden_edges: true, ..GpuScene::default() };
        let spill = Spill { instanced: true, ..Spill::default() };
        let (lines, hidden) = spilled_lines(&sc, spill).expect("an overflow draws them as lines");
        assert_eq!(line_words(&lines), vec![(0.0, 3, EDGE_WIDTH.to_bits()), (10.0, 3, EDGE_WIDTH.to_bits())]);
        assert_eq!(line_words(&hidden), vec![(0.0, 4, HIDDEN_EDGE_WIDTH.to_bits()), (10.0, 4, HIDDEN_EDGE_WIDTH.to_bits())]);
        assert!(spilled_lines(&sc, Spill::default()).is_none(), "nothing spills");
        refused("out of memory".to_string());
        assert!(spilled_lines(&sc, spill).is_none(), "a refused upload expands nothing");
        assert_eq!(take_upload_failure().as_deref(), Some("out of memory"));
    }

    /// A highlight's lit instanced edges that do not fit a segment buffer (a whole large assembly
    /// lit) are drawn as the highlight's own lines in their styles, as the GPU draws them from
    /// the segments: every halo, then every line over one, and the lit hidden edges in their
    /// style among the hidden lines. Without this they vanished.
    #[test]
    fn lit_instanced_edges_past_the_segment_buffer_keep_their_styles() {
        let _ = take_upload_failure();
        let halo = lit_line_style(PaletteIndex(5), 6.0, true).expect("a small palette index");
        let core = lit_line_style(PaletteIndex(6), 2.0, false).expect("a small palette index");
        let dim = lit_line_style(PaletteIndex(7), 1.0, false).expect("a small palette index");
        let sc = GpuScene {
            lines: vec![0; LINE_SIZE],
            lit_instanced_edges: vec![two_placed_edges(halo, core)],
            lit_instanced_hidden: vec![two_placed_edges(dim, 0)],
            ..GpuScene::default()
        };
        let (lines, hidden) = spilled_lines(&sc, Spill { lit: true, lit_hidden: true, ..Spill::default() }).expect("they spill");
        let (h, c) = (0x8000_0000 | (48 << 24), 2.0f32.to_bits());
        assert_eq!(
            line_words(&lines),
            vec![(0.0, 0, 0), (0.0, 5, h), (10.0, 5, h), (0.0, 6, c), (10.0, 6, c)],
            "the scene's own line, the halos, then the lines over them"
        );
        assert_eq!(line_words(&hidden), vec![(0.0, 7, 1.0f32.to_bits()), (10.0, 7, 1.0f32.to_bits())]);
        assert_eq!(lit_style_line(halo), (PaletteIndex(5), lifted_width(6.0, [[0.0; 3]; 2])), "a lifted halo, faces unknown");
        let only_lit = spilled_lines(&sc, Spill { lit: true, ..Spill::default() }).expect("they spill");
        assert!(only_lit.1.is_empty(), "lit hidden edges that fit stay in their segment buffer");
    }
}
