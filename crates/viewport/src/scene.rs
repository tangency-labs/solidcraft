//! What a picture of the model shows, independent of how it is drawn: meshes in colours, lines,
//! the background, a section cut and a surface analysis. The GPU draws it with the viewport's
//! pipelines (`solidcraft_viewport_gpu::capture`).

use std::collections::HashMap;
use std::sync::Arc;

use cad_mesh::Mesh;
use cad_values::Vec3;

pub use cad_geom::edge_sides::EdgeSides;

use crate::SceneAnalysis;
use crate::hatch::{HATCH_COLOURS, Hatch};
use crate::surface::OpaqueSurface;
use crate::vec::Vec3Ops;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    /// The colour as 0..1 per channel.
    pub fn f(self) -> [f64; 3] {
        [self.0 as f64 / 255.0, self.1 as f64 / 255.0, self.2 as f64 / 255.0]
    }
}

pub struct SceneMesh {
    pub mesh: Arc<Mesh>,
    pub color: Rgb,
    /// Faces in colours of their own: (B-rep face index, colour, the finish the face is drawn
    /// with, if its look has one). A face without a look of its own takes the body's colour and
    /// finish.
    pub face_colors: Vec<(u32, Rgb, Option<OpaqueSurface>)>,
    /// Faces with an opacity of their own, which counts instead of the body's: (B-rep face index,
    /// how opaque its look is, as [`SceneMesh::opacity`]).
    pub face_opacity: Vec<(u32, f32)>,
    /// The body's finish (metallic, roughness, IOR), if its appearance has one: the picture
    /// shades the body with it, as the modelling viewport does.
    pub finish: Option<OpaqueSurface>,
    /// The axes brushed faces are turned about, by B-rep face index: their grooves run around
    /// them. A brushed face without one takes a world axis.
    pub turns: Vec<(u32, Turn)>,
    /// The cones faces lie on, by B-rep face index: the outline is drawn on them only where the
    /// cone really turns away from the eye. A face without one takes the renderer's guess.
    pub cones: Vec<(u32, Cone)>,
    /// How opaque the body is (an appearance's opacity): 1 is solid, below [`SEE_THROUGH`] it is
    /// drawn see-through, so what lies inside it shows, as the viewport draws glass. A body
    /// without an appearance of its own is solid.
    pub opacity: f32,
    /// How much of that opacity the view draws the body with (the body's display opacity): 1 all
    /// of it, 0 none.
    pub shown: f32,
    /// The body encloses a volume (a solid, a closed mesh); an open one (a surface body, a solid
    /// with faces left out) has no inside, so a section gives it no cap.
    pub closed: bool,
    /// The hatch of its cut face when the scene hatches by part ([`Scene::part_hatch`]).
    pub hatch: Hatch,
    /// A value at each of the mesh's positions, in order (a measured curvature, say), that
    /// [`crate::AnalysisMode::Values`] colours the body by; `None` for a body without.
    pub values: Option<Arc<Vec<f32>>>,
    /// Motion-table slot (`0` when unmoved; `1..` for GPU rigid transforms in a sequence).
    pub motion_slot: u32,
}

/// The axis a brushed face is turned about, as a lathe leaves it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Turn {
    /// A point on the axis, in the scene's frame.
    pub at: Vec3,
    pub along: Vec3,
    /// The face is a sphere about `at`: its grooves are rings of latitude about the axis.
    pub sphere: bool,
}

/// The cone a face lies on, as far as its outline needs it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cone {
    /// Its axis's direction, either way, in the scene's frame.
    pub along: Vec3,
    /// The angle between its axis and its side, in radians.
    pub half_angle: f64,
}

impl SceneMesh {
    /// A solid body in `color`, with no face of its own look.
    pub fn solid(mesh: Arc<Mesh>, color: Rgb) -> SceneMesh {
        SceneMesh {
            mesh,
            color,
            face_colors: Vec::new(),
            face_opacity: Vec::new(),
            finish: None,
            turns: Vec::new(),
            cones: Vec::new(),
            opacity: 1.0,
            shown: 1.0,
            closed: true,
            hatch: Hatch(0),
            values: None,
            motion_slot: 0,
        }
    }

    /// An open sheet in `color` (not [`SceneMesh::closed`]).
    pub fn sheet(mesh: Arc<Mesh>, color: Rgb) -> SceneMesh {
        SceneMesh { closed: false, ..SceneMesh::solid(mesh, color) }
    }

    /// Is the body drawn see-through? (What it shows of its opacity is below [`SEE_THROUGH`].)
    /// A face with an opacity of its own may differ ([`SceneMesh::face_alphas`]).
    pub fn glass(&self) -> bool {
        self.is_glass(self.opacity)
    }

    /// The alpha the body is blended with: its opacity, never so low that it vanishes
    /// altogether ([`glass_alpha`]), and 1 when it is solid.
    pub fn alpha(&self) -> f64 {
        self.alpha_at(self.opacity)
    }

    fn is_glass(&self, opacity: f32) -> bool {
        opacity * self.shown < SEE_THROUGH
    }

    fn alpha_at(&self, opacity: f32) -> f64 {
        if self.is_glass(opacity) { glass_alpha(f64::from(opacity), f64::from(self.shown)) } else { 1.0 }
    }

    /// The faces with an opacity of their own: whether each is drawn see-through, and its alpha.
    /// Every other face is as the body ([`SceneMesh::glass`], [`SceneMesh::alpha`]).
    pub fn face_alphas(&self) -> HashMap<u32, (bool, f64)> {
        self.face_opacity.iter().map(|(f, o)| (*f, (self.is_glass(*o), self.alpha_at(*o)))).collect()
    }

    /// Is anything of the body drawn see-through (`true`), or solid (`false`)?
    pub(crate) fn has(&self, glass: bool) -> bool {
        self.glass() == glass || self.face_opacity.iter().any(|(_, o)| self.is_glass(*o) == glass)
    }
}

/// A see-through body's or face's alpha: an appearance's `opacity`, of which a trace is always
/// left ([`MIN_ALPHA`]), as far as the view shows it (`shown`, the display opacity, which may
/// take it to nothing).
pub fn glass_alpha(opacity: f64, shown: f64) -> f64 {
    opacity.clamp(MIN_ALPHA, 1.0) * shown.clamp(0.0, 1.0)
}

/// At or above this opacity a body is drawn solid: an appearance a hair under 1 is not worth a
/// see-through pass, and the viewport draws the same bodies as glass.
pub const SEE_THROUGH: f32 = 0.999;

/// The lowest alpha a see-through body is drawn with, so opacity 0 still leaves a trace of the
/// body rather than an invisible one (as the viewport clamps it).
pub const MIN_ALPHA: f64 = 0.05;

pub struct SceneLine {
    pub points: Vec<Vec3>,
    pub color: Rgb,
    /// How opaque the line is: 1 is solid, below 1 it is blended with what is under it (the
    /// grid fades out with the distance, #4214).
    pub alpha: f32,
    /// Width in output pixels.
    pub width: f64,
    /// Draw over everything (sketch geometry being edited).
    pub on_top: bool,
    /// Motion-table slot (`0` when unmoved; `1..` for GPU rigid transforms in a sequence).
    pub motion_slot: u32,
    /// An edge of a closed body drawn opaque, 1.2 pixels wide: the faces beside it, which tell
    /// where the body hides it. `None` for any other line and where they can't tell.
    pub sides: Option<EdgeSides>,
}

#[derive(Default)]
pub struct Scene {
    pub meshes: Vec<SceneMesh>,
    pub lines: Vec<SceneLine>,
    /// The ground grid: drawn under everything (the model hides it; it never hides the model).
    pub grid: Vec<SceneLine>,
    /// Background gradient top → bottom.
    pub background: Option<(Rgb, Rgb)>,
    /// A colour halfway down the background gradient (#9230): top → middle → bottom.
    pub background_middle: Option<Rgb>,
    /// No background at all: a picture drawn over transparent pixels (the parts library's cards,
    /// whose tile shows through).
    pub transparent: bool,
    /// Scene radius for clipping planes.
    pub radius: f64,
    /// A section cut by up to [`MAX_SECTION_PLANES`] planes, each (normal, d): what lies where
    /// normal·p > d for any one of them is cut away, and the inside shows as a hatched cap.
    pub clip: Vec<(Vec3, f64)>,
    /// Each clip plane's hatch, an index into [`SECTION_HATCH_ANGLES`] ([`section_hatch_of`]);
    /// one missing: its place in `clip`.
    pub clip_hatch: Vec<usize>,
    /// The colour the section cap is tinted toward (default: [`SECTION_CAP`]).
    pub cap: Option<Rgb>,
    /// The section cap without its hatch: plain, in the body's own colour.
    pub plain_cap: bool,
    /// Each cut body hatched its own way ([`SceneMesh::hatch`]), in these colours (the first
    /// the cap's own); `None`: every cut face in [`Scene::cap`] at 45 degrees.
    pub part_hatch: Option<[Rgb; HATCH_COLOURS]>,
    /// A surface analysis shading the meshes (zebra, draft, curvature map, ...).
    pub analysis: Option<SceneAnalysis>,
    /// How many times the picture's pixels each way a GPU picture is drawn before it is filtered
    /// down (the viewport's Supersampling): 1 (off) or 2; `None`: the renderer's default (2 on a
    /// hardware GPU, 1 on a software one). The CPU rasterizer ignores it.
    pub supersample: Option<u32>,
}

/// The most planes a section cuts with: the viewport shader's fixed array of clip planes.
pub const MAX_SECTION_PLANES: usize = 6;

/// The section cap's default tint, as in the viewport.
pub const SECTION_CAP: Rgb = Rgb(214, 128, 72);

/// The section hatch's other colours by default, as in the viewport: a steel and a sage that tint
/// a cut face about as strongly as the cap does, so the cut stays calm.
pub const SECTION_HATCH: [Rgb; HATCH_COLOURS - 1] = [Rgb(84, 138, 168), Rgb(108, 180, 126)];

/// The angle (degrees) each plane's cut faces are hatched at, by the plane's id
/// ([`section_hatch_of`]), in the plane's own frame ([`section_hatch_line`]).
pub const SECTION_HATCH_ANGLES: [f64; MAX_SECTION_PLANES] = [45.0, 135.0, 30.0, 60.0, 120.0, 150.0];

/// The hatch of the section plane with id `id` (from 1): an index into [`SECTION_HATCH_ANGLES`],
/// the same whichever other planes are on show.
pub fn section_hatch_of(id: u64) -> usize {
    (id.saturating_sub(1) % MAX_SECTION_PLANES as u64) as usize
}

/// The section plane's own frame (right, up) as seen from the side its normal `n` points to,
/// world Z up: fixed by the plane alone, so its hatch keeps its direction as the camera moves.
pub fn section_plane_frame(n: Vec3) -> (Vec3, Vec3) {
    let n = n.normalized().unwrap_or(Vec3::Z);
    let right = if n.z.abs() < 0.9 { Vec3::Z.cross(n) } else { Vec3::X - n * n.x };
    let right = right.normalized().unwrap_or_else(|| n.any_perp());
    (right, n.cross(right))
}

/// The direction of the hatch lines on the `index`-th plane (normal `n`) of a section.
pub fn section_hatch_line(n: Vec3, index: usize) -> Vec3 {
    let (right, up) = section_plane_frame(n);
    let a = SECTION_HATCH_ANGLES[index % MAX_SECTION_PLANES].to_radians();
    right * a.cos() + up * a.sin()
}

/// The `index`-th section plane's hatch on a `w × h` picture through `view_proj`: the stripe
/// phase is `x·s[0] + y·s[1]` (pixels, y down), a stripe every 9/√2 pixels, the lines running
/// as the plane's hatch line looks at the centre of the picture. Face on, the first plane's
/// hatch is the 45 degree stripes of old: `(x + y) / 9`.
pub fn section_hatch(view_proj: &crate::Mat4, n: Vec3, index: usize, w: f64, h: f64) -> [f64; 2] {
    let (l, o) = (view_proj.apply(section_hatch_line(n, index)), view_proj.apply(Vec3::ZERO));
    let (dx, dy) = ((l[0] - o[0]) * w, (o[1] - l[1]) * h);
    let len = dx.hypot(dy);
    let across = if len > 1e-12 && len.is_finite() { [-dy / len, dx / len] } else { [std::f64::consts::FRAC_1_SQRT_2; 2] };
    across.map(|c| c * std::f64::consts::SQRT_2 / 9.0)
}

/// RGBA pixels (`w × h`) to PNG bytes.
pub fn png(w: usize, h: usize, rgba: Vec<u8>) -> Option<Vec<u8>> {
    let img = image::RgbaImage::from_raw(u32::try_from(w).ok()?, u32::try_from(h).ok()?, rgba)?;
    let mut buf = std::io::Cursor::new(Vec::new());
    img.write_to(&mut buf, image::ImageFormat::Png).ok()?;
    Some(buf.into_inner())
}
