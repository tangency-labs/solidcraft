//! URDF robot description of a design's components and joints (#719, docs/urdf.md): a link per
//! placement of a component (plus `base_link` for the root and what is grounded), a joint chain
//! per SolidCraft joint, meshes in metres next to the `.urdf`, and each link's mass, centre of
//! mass and inertia from its bodies and their materials.
//!
//! Frames follow the joint kinematics `T_B · F_b = T_A · F_a · M(q) · Flip` (`doc::joints`).
//! Every constant is taken from world transforms at the current state, so `Flip` never appears:
//! with the child on B its link frame is `L = T_A · F_a · M(q)`; with the child on A it is
//! `L = T_A · F_a` and the parent-side joint frame `L · M(q)`, the chain inverted (reversed, axes
//! negated, so each URDF value still equals SolidCraft's).

use cad_geom::det::DetMath;
use cad_geom::simple_shape::{SimpleShape, best_fit};
use solidcraft_geom::prelude::*;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::Arc;

use cad_values::Vec3;
use solidcraft_doc::joints::{self, Assembly, Joint, JointDynamics, JointKind, JointOrigin};
use solidcraft_doc::{
    CollisionShape, DesignLink, Document, FeatureKind, IDENTITY, MAX_PLACEMENT_DEPTH, MAX_PLACEMENTS, Mat, ModelState, Occurrence, PhysicalOverride,
    apply_point, mat_inverse, mat_mul,
};
use solidcraft_geom::Mesh;
use solidcraft_geom::inertia::principal;

use crate::{IoError, Result, export_mesh_noted, prepare_metres_stl, stl_binary, stl_binary_facet_count, weld_body_mesh};

/// Mass (kg) and inertia (kg m²) of a link with no massive body: Gazebo drops massless links.
const TOKEN_MASS: f64 = 1e-6;
const TOKEN_INERTIA: f64 = 1e-12;
/// Travel written for a prismatic step without a limit (mm): URDF requires one.
const UNLIMITED_TRAVEL_MM: f64 = 1e6;
const DEFAULT_EFFORT: f64 = 1000.0;
const DEFAULT_VELOCITY: f64 = 10.0;
/// How far a decal's quad stands off its face on each side (mm): enough for a 24-bit depth
/// buffer (Gazebo Classic, RViz) to keep it in front of the face from 10 m away, too little to
/// see.
pub(crate) const DECAL_LIFT_MM: f64 = 0.2;
/// Thinnest collision primitive (mm): URDF has no use for one of no size, as a flat body's would be.
const MIN_SHAPE: f64 = 1e-3;
/// More triangles than this in a collision mesh gets a warning: simulators slow down a lot.
const COLLISION_TRIANGLE_WARNING: usize = 50_000;
/// Total decal visuals emitted across all links (`placements × decals`): bounds memory and XML
/// output when a heavily decaled component is placed many times (#21468).
const MAX_LINK_DECALS: usize = MAX_PLACEMENTS;

/// Choices for [`urdf`] (`file.export` parameters).
#[derive(Clone, Debug, Default)]
pub struct UrdfOptions {
    /// Put before each mesh file name (`package://robot/meshes/` for RViz; empty: relative).
    pub mesh_prefix: String,
    /// `<limit effort>` (N or N m) and `velocity` (m/s or rad/s); defaults with a warning.
    pub effort: Option<f64>,
    pub velocity: Option<f64>,
    /// Write `<mimic>` for motion links. `file.export` sets it unless told not to.
    pub mimic: bool,
    /// The design's decals, each written as a textured mesh in a visual of its component's links.
    pub decals: Vec<UrdfDecal>,
    /// How closely the link meshes follow curved faces. Default: standard.
    pub quality: crate::MeshQuality,
    /// What the robot formats share beyond the URDF's own choices: the pose and the expansion of
    /// linked designs. The default changes nothing.
    pub robot: RobotOptions,
    /// Give every further placement of a component the joints inside it as joints of its own,
    /// each free to move on its own, as a simulator wants each copy (SDF). False (URDF, MJCF):
    /// the robot moves the first placement only, and holds each further one fixed where it is.
    pub jointed_copies: bool,
    /// Write each decal's quad as an OBJ mesh, the image it shows told to the format (the walk's
    /// `decal_images`) to give as the visual's texture (SDF). False: a COLLADA mesh that names its
    /// image itself.
    pub decal_obj: bool,
    /// Give each closed body whose collision shape is Automatic the box, cylinder or sphere that
    /// fits it best as its collision, instead of its mesh (SDF, #35273). False: its mesh.
    pub simple_collisions: bool,
}

/// The joint values a robot file starts from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pose {
    /// The design as it is now (the default): MJCF and SDF write each joint at its current value.
    #[default]
    Current,
    /// Every joint at its zero (moved into its limits when they leave it out), motion links
    /// applied: the same pose whatever the design's joints are set to now.
    Reference,
}

/// A design a link names, read and evaluated: what [`LinkedDesigns::load`] gives.
#[derive(Clone, Debug)]
pub struct LinkedDesign {
    /// The design, its link paths whole.
    pub doc: Document,
    /// Its bodies in their components' own frames, painted, as [`urdf`] takes them.
    pub state: ModelState,
    /// The file it was read from, whole (`from` of the links it holds, and the cycle guard's key).
    pub file: String,
}

/// Where the designs linked components name are read from, so a robot file can hold their own
/// links, joints and masses. The engine reads them through the folder scope the caller may use;
/// this crate never opens a file for it.
pub trait LinkedDesigns: Send + Sync {
    /// The design `link` names, for a design saved at `from`. `chain` is the files of the designs
    /// being expanded, outermost first: a link back to one of them is refused (a loop). `Err` says
    /// why it cannot be read, and the component stays one welded block.
    fn load(&self, from: Option<&str>, chain: &[String], link: &DesignLink) -> std::result::Result<LinkedDesign, String>;
}

/// Expansion of linked designs into the robot: how they are read and where the design itself
/// is saved.
#[derive(Clone)]
pub struct LinkedExpansion {
    pub loader: Arc<dyn LinkedDesigns>,
    /// The file of the design being exported (`None`: it has none yet).
    pub file: Option<String>,
}

impl std::fmt::Debug for LinkedExpansion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LinkedExpansion").field("file", &self.file).finish_non_exhaustive()
    }
}

/// The choices every robot format ([`urdf`], [`crate::mjcf`], SDF with kinematics) reads.
#[derive(Clone, Debug, Default)]
pub struct RobotOptions {
    /// The joint values MJCF and SDF are written at. A URDF file has no starting pose: its joints
    /// are always at their zero, so both values give the same URDF.
    pub pose: Pose,
    /// Read the designs linked components name and put their links, joints, motion links and
    /// physical overrides into the tree, in place of one welded block. `None`: as before.
    pub expand: Option<LinkedExpansion>,
}

/// Linked designs nested deeper than this stay one welded block.
pub const MAX_EXPANSION_DEPTH: usize = 8;
/// More designs than this read for one export, and the rest stay welded.
pub const MAX_EXPANDED_DESIGNS: usize = 64;
/// More placements of linked designs than this are expanded in one export (each is a tree of its
/// own), and the rest stay welded. Scope numbers stay far below 2^24.
pub const MAX_EXPANDED_PLACEMENTS: usize = 4096;
/// A joint id of an expanded design is its own id under its scope's number in these bits, so ids of
/// different designs never meet. The design itself is scope 0 and keeps its ids as they are.
const SCOPE_SHIFT: u32 = 40;

/// The id a joint of scope `scope` goes by in the whole robot.
pub(crate) fn scoped(scope: usize, id: u64) -> u64 {
    if scope == 0 { id } else { ((scope as u64) << SCOPE_SHIFT) | (id & ((1u64 << SCOPE_SHIFT) - 1)) }
}

/// What a robot export did with linked designs and joints, for the command's reply.
#[derive(Clone, Debug, Default)]
pub struct RobotReport {
    /// The joints that came out of expanded linked designs.
    pub expanded: Vec<ExpandedJoint>,
    /// The joints the robot file does not hold as joints, and why.
    pub skipped: Vec<SkippedJoint>,
    /// What the file holds as one welded block, and why.
    pub welded: Vec<WeldedComponent>,
}

/// A joint of an expanded linked design, as the file names it.
#[derive(Clone, Debug, PartialEq)]
pub struct ExpandedJoint {
    /// The element's name in the file.
    pub name: String,
    /// The joint's own name in its design.
    pub joint: String,
    /// The placement path of the linked design it came from.
    pub occurrence_path: String,
    /// The joint's kind in the design (`revolute`, `rigid`...).
    pub kind: String,
}

/// A joint a robot file leaves out or holds fixed.
#[derive(Clone, Debug, PartialEq)]
pub struct SkippedJoint {
    pub joint: String,
    /// The placement path of the linked design it is in; empty for the design itself.
    pub occurrence_path: String,
    pub reason: String,
    /// The kind of a joint that closes a loop: MJCF holds those it can as constraints.
    pub(crate) loop_kind: Option<JointKind>,
}

/// A component the file holds as one welded block.
#[derive(Clone, Debug, PartialEq)]
pub struct WeldedComponent {
    pub component: String,
    /// The placement path of the design it is in; empty for the design itself.
    pub occurrence_path: String,
    pub reason: String,
}

/// A decal for [`urdf`]: an image on a quad in its component's frame. It becomes a COLLADA mesh
/// with texture coordinates and the image file beside it, in an extra `<visual>` of each link a
/// placement of the component gives, so Gazebo, RViz and other COLLADA readers draw the image.
#[derive(Clone, Debug)]
pub struct UrdfDecal {
    pub name: String,
    /// Its component (0: the root's bodies, on `base_link`).
    pub component: u64,
    /// The image's bottom-left, bottom-right, top-right and top-left corners in the component's
    /// frame (mm).
    pub corners: [Vec3; 4],
    /// The image file, PNG or JPEG, written as it is.
    pub image: Vec<u8>,
}

/// The URDF, its mesh files (name next to the `.urdf`, bytes) and what was approximated.
#[derive(Clone, Debug)]
pub struct UrdfPackage {
    pub xml: String,
    pub meshes: Vec<(String, Vec<u8>)>,
    pub model: UrdfModel,
    pub warnings: Vec<String>,
    /// The expanded joints, the joints left out and the welded components.
    pub report: RobotReport,
}

/// The robot before serialisation (lengths in mm): tests compose it to check the kinematics.
#[derive(Clone, Debug, Default)]
pub struct UrdfModel {
    pub links: Vec<Link>,
    pub joints: Vec<UrdfJoint>,
}

#[derive(Clone, Debug)]
pub struct Link {
    pub name: String,
    /// The placement it is (occurrence ids from the root, as `Document::placements`); empty for
    /// `base_link` and a chain's virtual links.
    pub path: Vec<u64>,
    /// Mesh coordinates (the component's frame) to the link frame.
    pub mesh_origin: Mat,
    pub visual: Option<String>,
    pub collision: Vec<CollisionGeom>,
    /// sRGB and opacity, 0..1.
    pub color: Option<[f32; 4]>,
    pub inertial: Option<Inertial>,
    /// Its component's decals: a textured COLLADA mesh file each, drawn as more visuals at the
    /// same origin as `visual`.
    pub decals: Vec<String>,
}

/// One `<collision>` of a link: `origin` from the link frame, lengths in mm.
#[derive(Clone, Debug, PartialEq)]
pub enum CollisionGeom {
    Mesh {
        file: String,
        origin: Mat,
    },
    Box {
        origin: Mat,
        size: Vec3,
    },
    /// Along the origin's z.
    Cylinder {
        origin: Mat,
        radius: f64,
        length: f64,
    },
    Sphere {
        origin: Mat,
        radius: f64,
    },
}

impl CollisionGeom {
    /// With `origin` read from `to_link` instead of the frame it is in.
    fn in_frame(&self, to_link: &Mat) -> CollisionGeom {
        let mut out = self.clone();
        let (CollisionGeom::Mesh { origin, .. }
        | CollisionGeom::Box { origin, .. }
        | CollisionGeom::Cylinder { origin, .. }
        | CollisionGeom::Sphere { origin, .. }) = &mut out;
        *origin = mat_mul(to_link, origin);
        out
    }
}

pub use solidcraft_geom::inertia::Inertial;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Fixed,
    Revolute,
    Prismatic,
}

#[derive(Clone, Debug)]
pub struct UrdfJoint {
    pub name: String,
    pub parent: usize,
    pub child: usize,
    /// Parent link frame to this joint's frame (mm).
    pub origin: Mat,
    pub step: Step,
    pub axis: Vec3,
    /// (lower, upper): radians or mm; `None` for a revolute without limit (`continuous`).
    pub limit: Option<(f64, f64)>,
    /// The SolidCraft joint and the index of its value this step follows.
    pub source: Option<(u64, usize)>,
    /// What the design saves for that value, without what a hand-edited file could hold.
    pub dynamics: JointDynamics,
    /// The joint whose value sets this one's (a motion link).
    pub mimic: Option<Mimic>,
}

/// `value = multiplier · joints[joint]'s value + offset`, in URDF units (m, rad).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mimic {
    pub joint: usize,
    pub multiplier: f64,
    pub offset: f64,
}

/// What the tree walk met that each format words, or writes, its own way; in the order met.
#[derive(Clone, Debug)]
pub(crate) enum Note {
    /// The same in every format.
    Text(String),
    /// Joint `joint` would close a loop, so the tree leaves it out. `a` and `b` are the links of
    /// its two sides, `frame` its A side's frame in link `a`'s frame (mm), as the design is now.
    Loop { joint: String, kind: JointKind, a: usize, b: usize, frame: Mat },
    /// Joint `joint` is a relation whose turns follow a fixed step: fixed where it is.
    Relation { joint: String, kind: JointKind },
    /// Joint `joint` slides without a limit.
    Unlimited { joint: String },
    /// Link `link` is a copy of a jointed occurrence: fixed where it is.
    JointedCopy { link: String },
}

impl Note {
    fn urdf(self) -> String {
        match self {
            Note::Text(t) => t,
            Note::Loop { joint, .. } => format!("joint `{joint}` closes a loop: skipped (URDF is a tree)"),
            Note::Relation { joint, kind } => format!("joint `{joint}` is a {kind:?} relation, which URDF has no joint for: written fixed as it is"),
            Note::Unlimited { joint } => format!("joint `{joint}` slides without a limit: written as ±1000 m (URDF needs one)"),
            Note::JointedCopy { link } => format!(
                "`{link}` is a copy of a jointed occurrence: fixed where it is (the URDF moves only the first placement; copies would need <mimic>)"
            ),
        }
    }
}

/// The robot as the tree walk builds it, before a format writes it.
pub(crate) struct Walked {
    pub model: UrdfModel,
    pub meshes: Vec<(String, Vec<u8>)>,
    pub notes: Vec<Note>,
    /// The design itself and each expanded linked design: the assembly its joints and motion
    /// links come from, for [`resolve_mimics`].
    pub scopes: Vec<ScopeInfo>,
    /// Every joint's values now and at the reference pose, by [`scoped`] id.
    pub current: BTreeMap<u64, Vec<f64>>,
    pub reference: BTreeMap<u64, Vec<f64>>,
    /// The ball joints, and the (joint, value) pairs with a finite limit, by [`scoped`] id.
    pub balls: BTreeSet<u64>,
    pub limited: BTreeSet<(u64, usize)>,
    pub report: RobotReport,
    /// With [`UrdfOptions::decal_obj`]: each decal's mesh file and the image file it shows.
    pub decal_images: BTreeMap<String, String>,
}

impl Walked {
    /// Every joint's values at `pose`.
    pub(crate) fn values(&self, pose: Pose) -> &BTreeMap<u64, Vec<f64>> {
        match pose {
            Pose::Current => &self.current,
            Pose::Reference => &self.reference,
        }
    }
}

/// One design of the walk: the design itself (index 0) or a linked design expanded in it.
pub(crate) struct ScopeInfo {
    /// Its placement path in the robot, `A/B` for a design linked in `B` in a design linked in `A`;
    /// empty for the design itself.
    pub label: String,
    pub assembly: Assembly,
    /// The id each of its joints goes by in the whole robot ([`scoped`]), and the joint's own.
    pub ids: BTreeMap<u64, u64>,
}

/// Every joint's value with its motion links and limits at the reference pose: all at zero.
fn reference_values(assembly: &Assembly) -> BTreeMap<u64, Vec<f64>> {
    let mut zero = assembly.clone();
    for j in &mut zero.joints {
        j.values.clear();
    }
    joints::joint_values(&zero)
}

/// The placement path `ids` names in `doc`, as `A/B`: each occurrence's name.
fn occurrence_label(doc: &Document, ids: &[u64]) -> String {
    let names: Vec<&str> = ids.iter().map(|id| doc.occurrences.iter().find(|o| o.id == *id).map_or("part", |o| o.name.as_str())).collect();
    names.join("/")
}

impl UrdfModel {
    /// Every link's world frame (mm) for the given value of each step.
    pub fn link_frames(&self, value: impl Fn(&UrdfJoint) -> f64) -> Vec<Mat> {
        let mut frames = vec![IDENTITY; self.links.len()];
        let mut done = vec![false; self.links.len()];
        if let Some(d) = done.get_mut(0) {
            *d = true;
        }
        // Joints are emitted parents first.
        for j in &self.joints {
            let (Some(parent), true) = (frames.get(j.parent).copied(), done.get(j.parent).copied().unwrap_or(false)) else { continue };
            let q = value(j);
            let m = match j.step {
                Step::Fixed => IDENTITY,
                Step::Revolute => rotation(j.axis, q),
                Step::Prismatic => translation(j.axis * q),
            };
            if let (Some(f), Some(d)) = (frames.get_mut(j.child), done.get_mut(j.child)) {
                *f = mat_mul(&mat_mul(&parent, &j.origin), &m);
                *d = true;
            }
        }
        frames
    }
}

pub(crate) fn translation(v: Vec3) -> Mat {
    let mut m = IDENTITY;
    m[3] = [v.x, v.y, v.z, 1.0];
    m
}

/// Rotation by `a` about the unit axis `u` (Rodrigues), column-major like `Mat`.
pub(crate) fn rotation(u: Vec3, a: f64) -> Mat {
    let (s, c) = a.det_sin_cos();
    let t = 1.0 - c;
    let r = [
        [t * u.x * u.x + c, t * u.x * u.y - s * u.z, t * u.x * u.z + s * u.y],
        [t * u.x * u.y + s * u.z, t * u.y * u.y + c, t * u.y * u.z - s * u.x],
        [t * u.x * u.z - s * u.y, t * u.y * u.z + s * u.x, t * u.z * u.z + c],
    ];
    // r[row][col] -> m[col][row]
    let mut m = IDENTITY;
    for (row, cols) in r.iter().enumerate() {
        for (col, v) in cols.iter().enumerate() {
            m[col][row] = *v;
        }
    }
    m
}

/// The joint's motion as URDF steps, in order from A's frame: (kind, axis, index of the value).
/// `None` for a relation whose turns follow a fixed step (a tilt, or the offset off a plane or
/// line): URDF has no fixed step inside a joint's chain.
fn steps(kind: JointKind) -> Option<Vec<(Step, Vec3, usize)>> {
    use Step::{Prismatic as P, Revolute as R};
    Some(match kind {
        JointKind::Rigid => vec![],
        JointKind::Revolute => vec![(R, Vec3::Z, 0)],
        JointKind::Slider => vec![(P, Vec3::Z, 0)],
        JointKind::Cylindrical => vec![(R, Vec3::Z, 0), (P, Vec3::Z, 1)],
        JointKind::PinSlot => vec![(P, Vec3::X, 1), (R, Vec3::Z, 0)],
        JointKind::Planar => vec![(P, Vec3::X, 0), (P, Vec3::Y, 1), (R, Vec3::Z, 2)],
        JointKind::Ball => vec![(R, Vec3::Z, 0), (R, Vec3::Y, 1), (R, Vec3::Z, 2)],
        JointKind::Parallel => vec![(P, Vec3::X, 0), (P, Vec3::Y, 1), (P, Vec3::Z, 2), (R, Vec3::Z, 3)],
        JointKind::Perpendicular | JointKind::Angle | JointKind::PointOnPlane | JointKind::PointOnLine | JointKind::LineOnPlane => return None,
    })
}

/// `raw` with every character but `[A-Za-z0-9_]` replaced by `_`, so it is a valid name in URDF,
/// SDFormat and XML. A file name is taken in Unicode NFC and also keeps `-`, any Unicode letter or
/// digit and combining marks, so parts named in another script keep distinct, readable mesh files
/// (#20409).
pub(crate) fn sanitise(raw: &str, file: bool) -> String {
    use unicode_normalization::{UnicodeNormalization as _, char::is_combining_mark};
    let keep = |c: char| c.is_ascii_alphanumeric() || c == '_' || (file && (c == '-' || c.is_alphanumeric() || is_combining_mark(c)));
    let s: String =
        if file { raw.nfc().map(|c| if keep(c) { c } else { '_' }).collect() } else { raw.chars().map(|c| if keep(c) { c } else { '_' }).collect() };
    if s.is_empty() {
        return "part".into();
    }
    if !file {
        return s;
    }
    // File systems allow 255 bytes a name, and a CJK character takes three in UTF-8: keep the stem
    // to a length that leaves room for a `_N` suffix and the extension, cut on a character.
    let mut end = s.len().min(MAX_FILE_STEM);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

/// Bytes kept of a sanitised file name's stem, well under the common 255-byte limit.
const MAX_FILE_STEM: usize = 200;

/// A file name as file systems compare it: lower case, then NFC, as macOS treats a name in its
/// composed and decomposed Unicode forms as one file.
fn file_key(name: &str) -> String {
    use unicode_normalization::UnicodeNormalization as _;
    name.to_lowercase().nfc().collect()
}

/// Unique names over links, joints and files (SDFormat refuses a joint named like a link).
/// `next` keeps, for each name asked for twice, the suffix to try next, so a thousand joints
/// that sanitise to one name take a thousand steps, not half a million.
#[derive(Default)]
pub(crate) struct Names {
    taken: HashSet<String>,
    next: HashMap<String, usize>,
}

impl Names {
    pub(crate) fn take(&mut self, raw: &str) -> String {
        self.unique(sanitise(raw, false))
    }
    /// A mesh file name, unique without regard to case: Windows and macOS file systems ignore
    /// it, so `t-base` and `t-Base` would be one file.
    fn file(&mut self, raw: &str) -> String {
        let base = sanitise(raw, true);
        format!("{}.stl", self.free(base, true))
    }
    /// A file name with extension `ext` (a decal's mesh or image), unique without regard to case
    /// among the files of that extension. Link and joint names hold no `.`, so they never meet.
    pub(crate) fn file_with(&mut self, raw: &str, ext: &str) -> String {
        let base = sanitise(raw, true);
        let name = format!("{base}.{ext}");
        let key = file_key(&name);
        if self.taken.insert(key.clone()) {
            return name;
        }
        // Include the extension in the key. Earlier suffixes remain taken.
        let k = self.next.entry(key).or_insert(2);
        loop {
            let name = format!("{base}_{k}.{ext}");
            *k += 1;
            if self.taken.insert(file_key(&name)) {
                return name;
            }
        }
    }
    fn unique(&mut self, base: String) -> String {
        self.free(base, false)
    }
    /// `base`, else `base_2`, `base_3`, ... the first one not taken (compared in lower case when
    /// `fold`). Names are never given back, so every suffix below the one kept for `base` is
    /// taken, and the search starts there.
    fn free(&mut self, base: String, fold: bool) -> String {
        let key = |n: &str| if fold { file_key(n) } else { n.to_string() };
        if self.taken.insert(key(&base)) {
            return base;
        }
        let k = self.next.entry(key(&base)).or_insert(2);
        loop {
            let name = format!("{base}_{k}");
            *k += 1;
            if self.taken.insert(key(&name)) {
                return name;
            }
        }
    }
}

/// One body's mass properties in its component's frame: (mass kg, centre mm, inertia kg mm²).
pub(crate) type BodyMass = solidcraft_geom::inertia::BodyMass;

/// Use the same mass properties as the assembly report. Export tessellation only affects
/// visual and collision geometry.
/// `None` for a body that is not a closed solid, or one left out of the mass (`body.mass`).
pub(crate) fn measured_body_mass(doc: &Document, state: &ModelState, b: &solidcraft_doc::ModelBody) -> Result<Option<BodyMass>> {
    if !doc.adds_mass(&b.name) {
        return Ok(None);
    }
    let at = doc.model_body_offset(b).unwrap_or(&IDENTITY);
    weigh_body(state, b, at, doc.density(&b.name))
}

/// The mass, centre of mass and inertia of `b` moved by `at`, at `density` (g/cm³): exact where
/// the body has exact geometry, less the perforation holes `state`'s sheet has and its body does
/// not. `None` for a body that is not a closed solid.
pub(crate) fn weigh_body(state: &ModelState, b: &solidcraft_doc::ModelBody, at: &Mat, density: f64) -> Result<Option<BodyMass>> {
    if !b.is_closed() {
        return Ok(None);
    }
    let Some(mut moments) = crate::inertia_properties(&b.body)? else {
        return Err(IoError::Invalid("inertia mesh does not close".into()));
    };
    let (volume, centroid) =
        if let Some(sheet) = state.surface_sheets.iter().find(|sheet| sheet.body == b.definition_name() && !sheet.perforations.is_empty()) {
            let mut measured = b.measure()?;
            sheet.correct_perforation_properties(&mut measured, &IDENTITY)?;
            sheet.correct_perforation_mass_properties(&mut moments, &IDENTITY)?;
            (measured.volume, measured.centroid)
        } else {
            let measured = solidcraft_kernel::measure_mass(&b.body)?;
            (measured.volume, measured.centroid)
        };
    let gyration = moments.gyration().ok_or_else(|| IoError::Invalid("invalid body gyration".into()))?;
    let l = [0, 1, 2].map(|i| [0, 1, 2].map(|j| at[j][i]));
    let det = l[0][0] * (l[1][1] * l[2][2] - l[1][2] * l[2][1]) - l[0][1] * (l[1][0] * l[2][2] - l[1][2] * l[2][0])
        + l[0][2] * (l[1][0] * l[2][1] - l[1][1] * l[2][0]);
    let mass = volume * det.abs() * density * 1e-6;
    let center = apply_point(at, centroid);
    let tensor = solidcraft_geom::inertia::from_gyration(&solidcraft_geom::inertia::transformed(&gyration, &l), mass);
    if !(mass > 0.0 && mass.is_finite() && center.is_finite() && tensor.iter().flatten().all(|x| x.is_finite())) {
        return Err(IoError::Invalid("non-finite or non-positive body mass properties".into()));
    }
    Ok(Some((mass, center, tensor)))
}

/// A component's meshes and masses.
struct Part {
    visual: Option<String>,
    /// In the component's frame.
    collision: Vec<CollisionGeom>,
    color: Option<[f32; 4]>,
    masses: Vec<BodyMass>,
    decals: Vec<String>,
    physical_override: Option<PhysicalOverride>,
    /// Mass values that come on top of the bodies' (`physical_note.addition`).
    addition: Option<PhysicalOverride>,
}

/// The decals of component `c` (named `label` in file names) as COLLADA meshes, each with its
/// image beside it: the mesh file names. With `obj`, each is an OBJ quad instead, and `images`
/// is told which image file each mesh shows. A decal whose image is neither PNG nor JPEG, or whose
/// corners give no plane, is left out with a warning.
fn decal_files(
    decals: &[UrdfDecal],
    c: u64,
    prefix: &str,
    obj: bool,
    names: &mut Names,
    images: &mut BTreeMap<String, String>,
    total: &mut usize,
    out: &mut UrdfPackage,
) -> Result<Vec<String>> {
    let mut files = Vec::new();
    for d in decals.iter().filter(|d| d.component == c) {
        let Some(ext) = image_kind(&d.image) else {
            out.warnings.push(format!("decal `{}`: its image is neither PNG nor JPEG: left out", d.name));
            continue;
        };
        if *total >= MAX_LINK_DECALS {
            return Err(IoError::Invalid(format!("URDF export has more than {MAX_LINK_DECALS} decals")));
        }
        let image = names.file_with(&format!("{prefix}-{}", d.name), ext);
        let quad = if obj {
            crate::sdf::decal_obj(&sanitise(&d.name, true), &d.corners).map(|q| (q, "obj"))
        } else {
            decal_dae(&d.name, &d.corners, &image).map(|q| (q, "dae"))
        };
        let Some((quad, kind)) = quad else {
            out.warnings.push(format!("decal `{}`: its corners lie on one line or are not finite: left out", d.name));
            continue;
        };
        *total += 1;
        let mesh = names.file_with(&format!("{prefix}-{}", d.name), kind);
        if obj {
            images.insert(mesh.clone(), image.clone());
        }
        out.meshes.push((image, d.image.clone()));
        out.meshes.push((mesh.clone(), quad.into_bytes()));
        files.push(mesh);
    }
    Ok(files)
}

/// A decal image's file extension, from its first bytes.
pub(crate) fn image_kind(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else {
        None
    }
}

/// A linked design read for expansion, with the features of its component that hold its bodies in
/// the design that links it: those bodies are the design's own parts now, and are not written twice.
struct Expanded {
    design: LinkedDesign,
    imported: BTreeSet<u64>,
}

/// The features of component `comp` that hold the bodies of the design `link` names: its Import
/// feature, and the Mesh Import feature of that design's file beside it.
fn imported_features(doc: &Document, comp: u64, link: &DesignLink) -> BTreeSet<u64> {
    let mut features = BTreeSet::from([link.feature]);
    if let Some(name) = std::path::Path::new(&link.path).file_name() {
        for f in doc.features.iter().filter(|f| f.component == comp && f.id != link.feature) {
            if matches!(&f.kind, FeatureKind::MeshImport { file, .. }
                if crate::is_design_path(file) && std::path::Path::new(file).file_name() == Some(name))
            {
                features.insert(f.id);
            }
        }
    }
    features
}

/// What [`parts`] takes of a scope beside the design: its decals, and the components whose linked
/// design is expanded (the bodies it imported are left to its own parts, and an override of the
/// component is not applied over them).
struct Scoped<'a> {
    decals: &'a [UrdfDecal],
    expanded: &'a BTreeMap<u64, Expanded>,
}

/// Mesh files and masses per component (0: the root's bodies, named `base`).
fn parts(
    doc: &Document,
    st: &ModelState,
    stem: &str,
    options: &UrdfOptions,
    scoped_to: &Scoped<'_>,
    names: &mut Names,
    images: &mut BTreeMap<String, String>,
    out: &mut UrdfPackage,
) -> Result<BTreeMap<u64, Part>> {
    let (decals, expanded) = (scoped_to.decals, scoped_to.expanded);
    let mut used: BTreeSet<u64> = doc.occurrences.iter().map(|o| o.component).collect();
    used.insert(0);
    let mut decal_total = 0usize;
    let mut parts = BTreeMap::new();
    for c in used {
        let label = if c == 0 { "base".to_string() } else { doc.components.iter().find(|x| x.id == c).map(|x| x.name.clone()).unwrap_or_default() };
        let (mut visual, mut collision) = (Mesh::default(), Mesh::default());
        let (mut masses, mut color) = (Vec::new(), None);
        // Every body collides as drawn: the collision mesh is the visual one.
        let mut shared = true;
        let mut fitted = Vec::new();
        let imported = expanded.get(&c).map(|e| &e.imported);
        for b in st.bodies.iter().filter(|b| doc.model_body_component(b) == c && !imported.is_some_and(|i| i.contains(&b.feature))) {
            let (mut m, notes) = export_mesh_noted(&b.body, options.quality).map_err(|e| match e {
                IoError::Kernel(k) => IoError::Invalid(format!("{}: {k}", b.name)),
                other => other,
            })?;
            out.warnings.extend(notes.into_iter().map(|n| format!("body `{}`: {n}", b.name)));
            if let Some(o) = doc.model_body_offset(b) {
                for p in &mut m.positions {
                    *p = apply_point(o, *p);
                }
            }
            let (positions, triangles, _) = weld_body_mesh(&b.body, &m.positions, &m.triangles, false);
            let (stl_mesh, has_facets, stl_closed) = prepare_metres_stl(&b.body, &positions, &triangles);
            let welded = Mesh { positions, triangles, ..Mesh::default() };
            let opacity = b.body.paint().map(|p| p.opacity).filter(|o| o.is_finite()).map_or(1.0, |o| o.clamp(0.0, 1.0));
            color = color.or(b.body.color().map(|[r, g, b]| [r, g, b, opacity]));
            if has_facets {
                append(&mut visual, &stl_mesh);
            }
            let closed = b.is_closed() && welded.mass_properties().is_some() && stl_closed;
            let massive = match measured_body_mass(doc, st, b) {
                Ok(Some(mp)) => {
                    masses.push(mp);
                    true
                }
                Ok(None) => false,
                Err(e) => {
                    out.warnings.push(format!("body `{}`: its mass could not be measured: {e}", b.name));
                    false
                }
            };
            let set = doc.collision_shape(&b.name);
            // Asked for, a closed body left Automatic collides as the box, cylinder or sphere that
            // fits its mesh best (#35273), in the frame of its drawn mesh (its offset applied).
            let simple = if options.simple_collisions && set == CollisionShape::Auto && closed { best_fit(&welded) } else { None };
            let shape = match set {
                CollisionShape::Auto => CollisionShape::Mesh,
                shape => shape,
            };
            shared &= !has_facets || (shape == CollisionShape::Mesh && closed && simple.is_none());
            if !has_facets {
                out.warnings.push(format!("body `{}` has no triangles at 32-bit float precision: left out of mesh export", b.name));
            } else if !b.is_closed() {
                let adds = if shape == CollisionShape::Mesh { "adds no mass or collision" } else { "adds no mass" };
                out.warnings.push(format!("body `{}` is not a closed solid: it is drawn but {adds}", b.name));
            } else if !closed && shape == CollisionShape::Mesh {
                let adds = if massive { "adds no mesh collision" } else { "adds no mass or collision" };
                out.warnings.push(format!("body `{}` has no closed solid mesh: it is drawn but {adds}", b.name));
            }
            let fit_failed = |out: &mut UrdfPackage, what: &str| {
                out.warnings.push(format!("body `{}` has no {what} to collide with: it has no collision", b.name))
            };
            match shape {
                CollisionShape::Mesh if closed => match simple {
                    Some(fit) => fitted.push(simple_collision(&fit.shape)),
                    None => append(&mut collision, &stl_mesh),
                },
                CollisionShape::Auto | CollisionShape::Mesh | CollisionShape::None => {}
                CollisionShape::Box | CollisionShape::Cylinder | CollisionShape::Sphere => {
                    // The shape is set in the body's exact bounding box (the kernel's), in the
                    // frame its mesh is in.
                    let offset = doc.model_body_offset(b).copied().unwrap_or(IDENTITY);
                    match b.body.exact_bounds().ok().and_then(|bb| bounded_shape(shape, bb.min, bb.max)) {
                        Some(g) => fitted.push(g.in_frame(&offset)),
                        None => fit_failed(out, shape_word(shape)),
                    }
                }
            }
        }
        let decals = decal_files(decals, c, &format!("{stem}-{label}"), options.decal_obj, names, images, &mut decal_total, out)?;
        let saved = doc.components.iter().find(|x| x.id == c).and_then(|x| x.physical_override);
        let mut physical_override = saved.filter(PhysicalOverride::is_sane);
        if saved.is_some() && physical_override.is_none() {
            out.warnings.push(format!("the physical override of `{label}` is not usable numbers: ignored"));
        }
        // A linked subassembly's parts are weighed on their own: a replacing mass would count them twice.
        if physical_override.is_some() && doc.keeps_linked_components(c) {
            physical_override = None;
            out.warnings.push(format!(
                "the physical override of `{label}` is left out: it keeps the components of its linked design, which are weighed on their own"
            ));
        }
        if expanded.contains_key(&c) && physical_override.is_some() {
            // Its linked design's own parts carry the mass now: the same mass twice would double it.
            out.warnings
                .push(format!("the physical override of `{label}` is not applied: its linked design is expanded, and its own parts carry the mass"));
            physical_override = None;
        }
        if physical_override.is_some_and(|o| o.inertia.is_none()) && masses.is_empty() {
            out.warnings.push(format!("the physical override of `{label}` has no inertia and no closed body to work one out from: ignored"));
        }
        // Mass values that come on top of the bodies' (mode `add`), kept apart from the replacing ones.
        let addition = doc
            .components
            .iter()
            .find(|x| x.id == c)
            .and_then(|x| x.physical_note.as_ref())
            .and_then(|n| n.addition)
            .filter(PhysicalOverride::is_sane);
        if addition.is_some_and(|o| !o.inertia_is_possible()) {
            out.warnings.push(format!("the inertia added to `{label}` is not physically possible: check its mass override"));
        }
        if addition.is_some() && physical_override.is_some() {
            out.warnings.push(format!(
                "the physical override of `{label}` has both a replacement and an addition: using the addition on top of the bodies, as mass reports do"
            ));
            physical_override = None;
        }
        let mut part = Part { visual: None, collision: Vec::new(), color, masses, decals, physical_override, addition };
        if !visual.triangles.is_empty() {
            let bytes = stl_binary(&[visual], &label);
            let written = stl_binary_facet_count(&bytes);
            if written > 0 {
                let file = names.file(&format!("{stem}-{label}"));
                out.meshes.push((file.clone(), bytes));
                part.visual = Some(file.clone());
                if shared {
                    out.warnings.extend(large_collision(written as usize, &label));
                    part.collision.push(CollisionGeom::Mesh { file, origin: IDENTITY });
                }
            }
        }
        if !shared && !collision.triangles.is_empty() {
            let bytes = stl_binary(&[collision], &label);
            let written = stl_binary_facet_count(&bytes);
            if written > 0 {
                out.warnings.extend(large_collision(written as usize, &label));
                let file = names.file(&format!("{stem}-{label}-collision"));
                out.meshes.push((file.clone(), bytes));
                part.collision.push(CollisionGeom::Mesh { file, origin: IDENTITY });
            }
        }
        part.collision.extend(fitted);
        parts.insert(c, part);
    }
    Ok(parts)
}

/// The placement `occurrence_world` resolves for an occurrence: through the first occurrence of
/// each parent component.
pub(crate) fn canonical(doc: &Document, occ: u64) -> Vec<u64> {
    let mut path = Vec::new();
    let mut cur = doc.occurrences.iter().find(|o| o.id == occ);
    for _ in 0..1000 {
        let Some(o) = cur else { break };
        path.push(o.id);
        if o.parent == 0 {
            break;
        }
        cur = doc.occurrence_of(o.parent);
    }
    path.reverse();
    path
}

/// The tree as it grows.
struct Tree<'a> {
    doc: &'a Document,
    st: &'a ModelState,
    parts: BTreeMap<u64, Part>,
    names: Names,
    model: UrdfModel,
    notes: Vec<Note>,
    report: RobotReport,
    /// Occurrence to its link and the link's world frame (0: the scope's root link).
    placed: BTreeMap<u64, (usize, Mat)>,
    /// Each usable joint's name, taken before any link's so it keeps the name the user gave.
    joint_names: BTreeMap<u64, String>,
    /// Which design of the walk this is: 0 for the design itself, else a linked design expanded
    /// in it.
    scope: usize,
    /// The placement path of a linked design (`A/B`), put before every name it gives so they stay
    /// distinct from the design's own; empty for the design itself.
    prefix: String,
    /// The scope's root link: `base_link` (0) for the design itself, a link of the placement the
    /// linked design hangs on otherwise.
    root: usize,
    /// The occurrence ids of the placement the scope hangs on, before those of its own occurrences.
    base_path: Vec<u64>,
    /// Occurrence id -> occurrence, built once per scope so lookups stay O(1).
    occ_by_id: HashMap<u64, &'a Occurrence>,
    /// Component id -> its first occurrence id (matching `Document::occurrence_of`).
    first_occ_of_comp: HashMap<u64, u64>,
    /// Occurrence count and name per component, built once per scope.
    comp_counts: HashMap<u64, usize>,
    comp_names: HashMap<u64, &'a str>,
    /// Decal visual references emitted across links so far.
    decal_visuals: usize,
    /// Occurrences inserted into `placed` since the placement loop last drained them.
    newly_placed: Vec<u64>,
}

impl<'a> Tree<'a> {
    fn world(&self, occ: u64) -> Mat {
        if occ == 0 {
            return IDENTITY;
        }
        if !self.doc.assembly.poses.is_empty() {
            return joints::occurrence_world(self.doc, occ);
        }
        let mut m = IDENTITY;
        let mut cur = self.occurrence(occ);
        for _ in 0..1000 {
            let Some(o) = cur else { break };
            m = mat_mul(&o.transform, &m);
            if o.parent == 0 {
                break;
            }
            cur = self.first_occ_of_comp.get(&o.parent).and_then(|&id| self.occurrence(id));
        }
        m
    }

    fn occurrence(&self, occ: u64) -> Option<&'a Occurrence> {
        self.occ_by_id.get(&occ).copied()
    }

    fn canonical(&self, occ: u64) -> Vec<u64> {
        let mut path = Vec::new();
        let mut cur = self.occurrence(occ);
        for _ in 0..1000 {
            let Some(o) = cur else { break };
            path.push(o.id);
            if o.parent == 0 {
                break;
            }
            cur = self.first_occ_of_comp.get(&o.parent).and_then(|&id| self.occurrence(id));
        }
        path.reverse();
        path
    }

    fn take_decals(decal_visuals: &mut usize, part: Option<&Part>) -> Result<Vec<String>> {
        let Some(p) = part.filter(|p| !p.decals.is_empty()) else {
            return Ok(Vec::new());
        };
        let next = decal_visuals.saturating_add(p.decals.len());
        if next > MAX_LINK_DECALS {
            return Err(IoError::Invalid(format!("URDF export has more than {MAX_LINK_DECALS} decal visuals across links")));
        }
        *decal_visuals = next;
        Ok(p.decals.clone())
    }

    /// A unique name for `raw`, behind the scope's placement path.
    fn take(&mut self, raw: &str) -> String {
        if self.prefix.is_empty() { self.names.take(raw) } else { self.names.take(&format!("{}/{raw}", self.prefix)) }
    }

    /// A joint the file does not hold as one, and why.
    fn skip(&mut self, joint: &str, reason: String, loop_kind: Option<JointKind>) {
        self.report.skipped.push(SkippedJoint { joint: joint.to_string(), occurrence_path: self.prefix.clone(), reason, loop_kind });
    }

    /// A component placement the file holds as one block fixed where it is, and why.
    fn weld(&mut self, link: usize, reason: &str) {
        let component = self.model.links.get(link).map(|l| l.name.clone()).unwrap_or_default();
        self.report.welded.push(WeldedComponent { component, occurrence_path: self.prefix.clone(), reason: reason.to_string() });
    }

    /// A link for placement `path` of `o`: its frame is `frame`, its component's meshes sit at
    /// `at` (both world). Named after the component when it is placed once, else the occurrence.
    fn link(&mut self, o: &Occurrence, path: Vec<u64>, frame: &Mat, at: &Mat) -> Result<Option<usize>> {
        let Some(inv) = mat_inverse(frame) else { return Ok(None) };
        let mesh_origin = mat_mul(&inv, at);
        let single = self.comp_counts.get(&o.component).copied() == Some(1);
        let raw = match self.comp_names.get(&o.component) {
            Some(&c) if single => c,
            _ => o.name.as_str(),
        };
        let path = if self.base_path.is_empty() { path } else { [self.base_path.as_slice(), path.as_slice()].concat() };
        let name = self.take(raw);
        let part = self.parts.get(&o.component);
        let decals = Self::take_decals(&mut self.decal_visuals, part)?;
        let (collision, inertial) = in_link(part, &mesh_origin);
        let link = Link {
            name,
            path,
            mesh_origin,
            visual: part.and_then(|p| p.visual.clone()),
            collision,
            color: part.and_then(|p| p.color),
            inertial,
            decals,
        };
        self.model.links.push(link);
        Ok(Some(self.model.links.len() - 1))
    }

    /// Link `link` of a part of `component` with `frame` (world) as its frame, the component's
    /// meshes at `at` (world): its meshes, collision and mass where they are in it. `None` when
    /// `frame` has no inverse or there is no such link.
    fn reframe(&mut self, link: usize, component: u64, frame: &Mat, at: &Mat) -> Option<()> {
        let mesh_origin = mat_mul(&mat_inverse(frame)?, at);
        let (collision, inertial) = in_link(self.parts.get(&component), &mesh_origin);
        let l = self.model.links.get_mut(link)?;
        l.mesh_origin = mesh_origin;
        l.collision = collision;
        l.inertial = inertial;
        Some(())
    }

    /// `child` hangs on `parent` where it is (`origin`: parent link frame to child link frame).
    fn fixed(&mut self, parent: usize, child: usize, origin: Mat) {
        let n = self.model.links.get(child).map(|l| format!("{}_fixed", l.name)).unwrap_or_default();
        let name = self.names.take(&n);
        self.model.joints.push(UrdfJoint {
            name,
            parent,
            child,
            origin,
            step: Step::Fixed,
            axis: Vec3::Z,
            limit: None,
            source: None,
            dynamics: JointDynamics::default(),
            mimic: None,
        });
    }

    /// Each origin flagged as a frame becomes an empty link fixed on its part's link: `fixed`
    /// keeps it from needing mass of its own.
    fn frames(&mut self) {
        let doc = self.doc;
        let st = self.st;
        for o in doc.assembly.origins.iter().filter(|o| o.export_frame) {
            let occ = o.origin.occurrence;
            let frame = self.placed.get(&occ).copied().and_then(|(parent, at)| {
                let local = joints::resolve_origin(doc, st, &o.origin).ok()?;
                Some((parent, mat_mul(&mat_inverse(&at)?, &mat_mul(&self.world(occ), &local))))
            });
            let Some((parent, origin)) = frame else {
                self.notes.push(Note::Text(format!("frame `{}` is skipped: its origin doesn't resolve", o.name)));
                continue;
            };
            let name = self.take(&o.name);
            let child = self.model.links.len();
            self.model.links.push(Link {
                name,
                path: Vec::new(),
                mesh_origin: IDENTITY,
                visual: None,
                collision: Vec::new(),
                color: None,
                inertial: None,
                decals: Vec::new(),
            });
            self.fixed(parent, child, origin);
        }
    }

    /// The link an occurrence fixed in place hangs on, and its frame: the scope's root link
    /// (`base_link` for the design itself) for the top level (or `to_base`), else its parent
    /// occurrence's link once that is in the tree.
    fn parent_link(&self, o: &Occurrence, to_base: bool) -> Option<(usize, Mat)> {
        if to_base || o.parent == 0 {
            return Some((self.root, IDENTITY));
        }
        let p_id = self.first_occ_of_comp.get(&o.parent)?;
        self.placed.get(p_id).copied()
    }

    /// Fix an occurrence where it is on its parent link.
    fn fix(&mut self, occ: u64, to_base: bool) -> Result<Option<usize>> {
        let Some(o) = self.occurrence(occ) else { return Ok(None) };
        let Some((parent, parent_frame)) = self.parent_link(o, to_base) else { return Ok(None) };
        let w = self.world(occ);
        let Some(inv) = mat_inverse(&parent_frame) else { return Ok(None) };
        let origin = mat_mul(&inv, &w);
        let path = self.canonical(occ);
        let Some(i) = self.link(o, path, &w, &w)? else { return Ok(None) };
        self.fixed(parent, i, origin);
        self.placed.insert(occ, (i, w));
        self.newly_placed.push(occ);
        Ok(Some(i))
    }

    /// Breadth-first over the usable joints from the occurrences in `queue`.
    fn traverse(
        &mut self,
        queue: &mut VecDeque<u64>,
        usable: &[(&Joint, Mat)],
        adj: &HashMap<u64, Vec<usize>>,
        taken: &mut HashSet<u64>,
    ) -> Result<()> {
        let values = joints::joint_values(&self.doc.assembly);
        while let Some(p) = queue.pop_front() {
            let Some(indices) = adj.get(&p) else { continue };
            for &idx in indices {
                let (j, ref fa) = usable[idx];
                if taken.contains(&j.id) {
                    continue;
                }
                taken.insert(j.id);
                let child = if j.a.occurrence == p { j.b.occurrence } else { j.a.occurrence };
                if self.placed.contains_key(&child) {
                    if let (Some(&(a, af)), Some(&(b, _))) = (self.placed.get(&j.a.occurrence), self.placed.get(&j.b.occurrence))
                        && let Some(inv) = mat_inverse(&af)
                    {
                        let frame = mat_mul(&inv, &mat_mul(&self.world(j.a.occurrence), fa));
                        self.notes.push(Note::Loop { joint: j.name.clone(), kind: j.kind, a, b, frame });
                        self.skip(&j.name, "closes a loop, which a robot tree does not hold".to_string(), Some(j.kind));
                    }
                    continue;
                }
                if self.attach(j, fa, p, child, values.get(&j.id).map(Vec::as_slice).unwrap_or(&[]))?.is_some() {
                    queue.push_back(child);
                }
            }
        }
        Ok(())
    }

    /// `child` on joint `j` from `p` (already in the tree): the joint's chain and the child's link.
    fn attach(&mut self, j: &Joint, fa: &Mat, p: u64, child: u64, q: &[f64]) -> Result<Option<()>> {
        // A relation URDF can't write is fixed where it is: the child link's frame is the joint's.
        let (chain, m) = match steps(j.kind) {
            Some(chain) => (chain, joints::motion(j.kind, q)),
            None => {
                self.relation(j);
                (Vec::new(), IDENTITY)
            }
        };
        let child_on_b = j.a.occurrence == p;
        // (parent-side joint frame, child link frame) in the world, from the A side's frame.
        let (jf, lf, chain) = hang_frames(&mat_mul(&self.world(j.a.occurrence), fa), &m, chain, child_on_b);
        let Some((parent_index, parent_frame)) = self.placed.get(&p).copied() else { return Ok(None) };
        let Some(inv) = mat_inverse(&parent_frame) else { return Ok(None) };
        let origin = mat_mul(&inv, &jf);
        let Some(o) = self.occurrence(child) else { return Ok(None) };
        let path = self.canonical(child);
        let Some(child_index) = self.link(o, path, &lf, &self.world(child))? else { return Ok(None) };
        self.placed.insert(child, (child_index, lf));
        self.newly_placed.push(child);
        let joint_name = self.joint_names.get(&j.id).cloned().unwrap_or_else(|| j.name.clone());
        self.chain(j, joint_name, parent_index, child_index, origin, chain);
        Ok(Some(()))
    }

    /// A relation URDF can't write, fixed where it is: said in the notes and the report.
    fn relation(&mut self, j: &Joint) {
        self.notes.push(Note::Relation { joint: j.name.clone(), kind: j.kind });
        self.skip(&j.name, format!("a {:?} relation has no joint in a robot file: written fixed where it is", j.kind), None);
    }

    /// Joint `j` from link `parent_index` to link `child_index`, through its steps `chain` from
    /// the parent's side (none: fixed), the first at `origin` in the parent link's frame, the last
    /// named `joint_name`; between each step and the next, a link with no placement.
    fn chain(&mut self, j: &Joint, joint_name: String, parent_index: usize, child_index: usize, origin: Mat, chain: Vec<(Step, Vec3, usize)>) {
        // A relation is written fixed and reported as skipped: it is not also an expanded joint.
        if steps(j.kind).is_some() {
            self.expanded_joint(j, &joint_name);
        }
        if chain.is_empty() {
            let name = joint_name;
            self.model.joints.push(UrdfJoint {
                name,
                parent: parent_index,
                child: child_index,
                origin,
                step: Step::Fixed,
                axis: Vec3::Z,
                limit: None,
                source: None,
                dynamics: JointDynamics::default(),
                mimic: None,
            });
            return;
        }
        let mut from = parent_index;
        let last = chain.len() - 1;
        for (k, (step, axis, dof)) in chain.into_iter().enumerate() {
            let to = if k == last {
                child_index
            } else {
                let name = self.take(&format!("{}_link{}", j.name, k + 1));
                self.model.links.push(Link {
                    name,
                    path: Vec::new(),
                    mesh_origin: IDENTITY,
                    visual: None,
                    collision: Vec::new(),
                    color: None,
                    inertial: Some(token()),
                    decals: Vec::new(),
                });
                self.model.links.len() - 1
            };
            let limit = match (step, finite_limit(j, dof)) {
                (Step::Prismatic, None) => {
                    self.notes.push(Note::Unlimited { joint: j.name.clone() });
                    Some((-UNLIMITED_TRAVEL_MM, UNLIMITED_TRAVEL_MM))
                }
                (_, l) => l,
            };
            let name = if k == last { joint_name.clone() } else { self.take(&format!("{}_dof{}", j.name, k + 1)) };
            let saved = j.dynamics.get(dof).copied().flatten().unwrap_or_default();
            let dynamics = saved.sane();
            if dynamics != saved {
                self.notes.push(Note::Text(format!("joint `{}`: dynamics that are not usable numbers are ignored", j.name)));
            }
            self.model.joints.push(UrdfJoint {
                name,
                parent: from,
                child: to,
                origin: if k == 0 { origin } else { IDENTITY },
                step,
                axis,
                limit,
                source: Some((scoped(self.scope, j.id), dof)),
                dynamics,
                mimic: None,
            });
            from = to;
        }
    }

    /// Joint `j` of an expanded linked design came out as the file's `name`.
    fn expanded_joint(&mut self, j: &Joint, name: &str) {
        if self.scope != 0 {
            self.report.expanded.push(ExpandedJoint {
                name: name.to_string(),
                joint: j.name.clone(),
                occurrence_path: self.prefix.clone(),
                kind: format!("{:?}", j.kind).to_lowercase(),
            });
        }
    }

    /// Every other placement of a nested occurrence (its parent component is placed several
    /// times): a copy fixed to its parent placement's link.
    fn copies(&mut self, jointed: &HashSet<u64>) -> Result<()> {
        let mut copies: BTreeMap<Vec<u64>, (usize, Mat)> = BTreeMap::new();
        let placements = self.doc.placements();
        if placements.len() > MAX_PLACEMENTS || placements.iter().any(|p| p.1.len() > MAX_PLACEMENT_DEPTH) {
            self.notes.push(Note::Text(format!(
                "the assembly is deeper than {MAX_PLACEMENT_DEPTH} levels or has more than {MAX_PLACEMENTS} placements: copies past that are left out"
            )));
        }
        for (_, path, w) in placements {
            let Some((&occ, parent_path)) = path.split_last() else { continue };
            if path == self.canonical(occ) {
                continue;
            }
            let parent = match parent_path.last() {
                None => Some((self.root, IDENTITY)),
                Some(&p) if parent_path == self.canonical(p).as_slice() => self.placed.get(&p).copied(),
                Some(_) => copies.get(parent_path).copied(),
            };
            let (Some((pi, pf)), Some(o)) = (parent, self.occurrence(occ)) else { continue };
            let Some(origin) = mat_inverse(&pf).map(|inv| mat_mul(&inv, &w)) else { continue };
            let Some(i) = self.link(o, path.clone(), &w, &w)? else { continue };
            self.fixed(pi, i, origin);
            copies.insert(path, (i, w));
            if jointed.contains(&occ)
                && let Some(l) = self.model.links.get(i)
            {
                self.notes.push(Note::JointedCopy { link: l.name.clone() });
                self.weld(i, "a copy of a jointed placement: fixed where it is");
            } else {
                self.weld(i, "another placement of a nested component: fixed on its parent's link");
            }
        }
        Ok(())
    }

    /// [`Self::copies`] for a simulator ([`UrdfOptions::jointed_copies`]): every other placement
    /// of a nested occurrence is a copy of its first placement's link (the same meshes, mass and
    /// decals), hung as the design moves it. A copy inside an occurrence of a linked subassembly
    /// (#5526) that its first placement is not in hangs on that occurrence's own joints when it is
    /// flexible (those of `further`, [`Self::hang_own`]), and is fixed where it stands when it is
    /// rigid, as the design moves it as one. Any other copy hangs on its parent the way the first
    /// placement hangs on its own, through copies of the same joints, so that each copy moves on
    /// its own ([`Self::mirror`]): the parent is the matching link of the same copy of the
    /// sub-assembly when the joint is inside it, else the link the first placement hangs on (a
    /// part outside the sub-assembly), at the copy's own place. A copy whose way back cannot be
    /// followed is fixed on its parent placement's link, as [`Self::copies`] fixes it. Returns the
    /// joints of `further` the model writes or reports (one that closes a loop). A copy's decals
    /// count towards the decal visuals across links, as a link's do.
    fn jointed_copies(&mut self, jointed: &HashSet<u64>, further: &[(Joint, Mat)]) -> Result<HashSet<u64>> {
        let doc = self.doc;
        // The joints of `further`, each with its sides' placements and its A side in the world.
        let mut own = Own { joints: Vec::with_capacity(further.len()), values: joints::joint_values(&doc.assembly) };
        for (j, fa) in further {
            let (a, b, frame) = (self.side_path(&j.a), self.side_path(&j.b), mat_mul(&self.world(j.a.occurrence), fa));
            own.joints.push(OwnJoint { joint: j, a, b, frame });
        }
        let mut used: HashSet<u64> = HashSet::new();
        let placements = doc.placements();
        if placements.len() > MAX_PLACEMENTS || placements.iter().any(|p| p.1.len() > MAX_PLACEMENT_DEPTH) {
            self.notes.push(Note::Text(format!(
                "the assembly is deeper than {MAX_PLACEMENT_DEPTH} levels or has more than {MAX_PLACEMENTS} placements: copies past that are left out"
            )));
        }
        // The links and joints the walk has made so far: every one of them is placed already.
        let (first_new_link, first_new_joint) = (self.model.links.len(), self.model.joints.len());
        // Each placement's link by the path it stores (the scope's base path first), and each
        // link's frame in the scope's world.
        let mut by_path: HashMap<Vec<u64>, usize> = HashMap::new();
        let mut frames: HashMap<usize, Mat> = HashMap::new();
        by_path.insert(self.base_path.clone(), self.root);
        frames.insert(self.root, IDENTITY);
        for (&occ, &(i, f)) in &self.placed {
            if occ != 0
                && let Some(l) = self.model.links.get(i)
            {
                by_path.insert(l.path.clone(), i);
            }
            frames.insert(i, f);
        }
        let mut copies: Vec<CopyLink> = Vec::new();
        for (_, path, w) in placements {
            let Some(&occ) = path.last() else { continue };
            let first_path = canonical(doc, occ);
            if path == first_path {
                continue;
            }
            let Some(&(first, first_frame)) = self.placed.get(&occ) else { continue };
            // The copy's place from the first placement's: the same rigid move takes each link of
            // the first to the copy's.
            let Some(turn) = mat_inverse(&self.world(occ)).map(|inv| mat_mul(&w, &inv)) else { continue };
            let Some(source) = self.model.links.get(first).cloned() else { continue };
            let next = self.decal_visuals.saturating_add(source.decals.len());
            if next > MAX_LINK_DECALS {
                return Err(IoError::Invalid(format!("URDF export has more than {MAX_LINK_DECALS} decal visuals across links")));
            }
            self.decal_visuals = next;
            let full = [self.base_path.as_slice(), path.as_slice()].concat();
            let name = self.take(&occurrence_label(doc, &path));
            self.model.links.push(Link { name, path: full.clone(), ..source });
            let link = self.model.links.len() - 1;
            by_path.insert(full, link);
            frames.insert(link, mat_mul(&turn, &first_frame));
            copies.push(CopyLink { path, first_path, first, turn, link, occ, at: w });
        }
        // A copy hangs once its parent is placed: in passes, so each joint follows its parent's.
        let mut hung: HashSet<usize> = HashSet::new();
        let mut pending = copies;
        loop {
            let before = pending.len();
            let mut waiting = Vec::new();
            for c in pending {
                let made = Made { first_new_link, first_new_joint, by_path: &by_path, frames: &frames, hung: &hung };
                let hang = match self.linked(&c) {
                    Some(Linked::Flexible) => self.hang_own(&c, &made, &own, &mut used),
                    Some(Linked::Rigid) => CopyHang::Fixed,
                    None => self.mirror(&c, &made),
                };
                let held = match hang {
                    CopyHang::Hung(frame) => {
                        if let Some(frame) = frame {
                            frames.insert(c.link, frame);
                        }
                        hung.insert(c.link);
                        continue;
                    }
                    CopyHang::Waiting => {
                        waiting.push(c);
                        continue;
                    }
                    CopyHang::Held(held) => held,
                    CopyHang::Fixed if jointed.contains(&c.occ) => Held::JointedCopy,
                    CopyHang::Fixed => Held::Other,
                };
                // Fixed on its parent placement's link once that is hung, so it moves with it.
                if parent_waits(&c, &self.base_path, first_new_link, &by_path, &hung) {
                    waiting.push(c);
                    continue;
                }
                self.fix_copy(&c, first_new_link, &by_path, &frames, &hung, held);
                hung.insert(c.link);
            }
            if waiting.len() == before || waiting.is_empty() {
                // What still waits waits on itself: fixed where it is on the scope's root.
                for c in waiting {
                    let held = if jointed.contains(&c.occ) { Held::JointedCopy } else { Held::Other };
                    self.fix_on_root(&c, &frames, held);
                    hung.insert(c.link);
                }
                break;
            }
            pending = waiting;
        }
        // A joint of `further` whose two sides hang by other joints closes a loop, as the walk
        // finds one: left out and said so.
        let base = self.base_path.clone();
        let placed = |path: &[u64]| by_path.get(&[base.as_slice(), path].concat()).copied().filter(|&l| l < first_new_link || hung.contains(&l));
        let loops: Vec<(&Joint, usize, usize, Mat)> = own
            .joints
            .iter()
            .filter(|o| !used.contains(&o.joint.id))
            .filter_map(|o| {
                let (a, b) = (placed(o.a.as_slice())?, placed(o.b.as_slice())?);
                let frame = mat_mul(&mat_inverse(frames.get(&a)?)?, &o.frame);
                (a != b).then_some((o.joint, a, b, frame))
            })
            .collect();
        for (j, a, b, frame) in loops {
            self.notes.push(Note::Loop { joint: j.name.clone(), kind: j.kind, a, b, frame });
            self.skip(&j.name, "closes a loop, which a robot tree does not hold".to_string(), Some(j.kind));
            used.insert(j.id);
        }
        Ok(used)
    }

    /// The placement path from the scope of the part a joint side's snap is on.
    fn side_path(&self, side: &JointOrigin) -> Vec<u64> {
        let mut path = self.canonical(side.occurrence);
        path.extend(side.inside.iter().copied());
        path
    }

    /// Whether copy `c` is inside an occurrence of a linked subassembly (#5526) that its first
    /// placement is not in: a flexible one moves its own copies of the linked design's parts by its
    /// own joints, a rigid one moves them as one. `None` for any other copy.
    fn linked(&self, c: &CopyLink) -> Option<Linked> {
        let doc = self.doc;
        let of_link = |occ: u64| self.occurrence(occ).is_some_and(|o| doc.links.get(&o.component).is_some_and(|l| l.tree.is_some()));
        let occ = c.path.iter().copied().find(|&u| !c.first_path.contains(&u) && of_link(u))?;
        Some(if flexible(doc, occ) { Linked::Flexible } else { Linked::Rigid })
    }

    /// Hang copy `c`, inside a flexible occurrence of a linked subassembly ([`Self::linked`]), on
    /// that occurrence's own joints (`own`) as the design moves it: on the first whose other side
    /// is hung, at its own value, under its own name. It waits while it is the B side of one whose
    /// A side is a copy not hung yet, or one whose other side is grounded; else it is the side the
    /// others hang on, fixed where it is, as the walk holds a group nothing grounds by its first
    /// joint's A side. A grounded part stands where it is; a part no joint of its own moves is fixed
    /// as any copy. `used` gains the joint it hangs on.
    fn hang_own(&mut self, c: &CopyLink, made: &Made<'_>, own: &Own<'_>, used: &mut HashSet<u64>) -> CopyHang {
        let Made { first_new_link, by_path, frames, hung, .. } = *made;
        let doc = self.doc;
        let grounded = |occ: u64| doc.occurrences.iter().any(|o| o.id == occ && o.grounded);
        let mine: Vec<&OwnJoint<'_>> =
            own.joints.iter().filter(|o| o.a != o.b && (o.a == c.path || o.b == c.path) && !used.contains(&o.joint.id)).collect();
        if mine.is_empty() {
            return CopyHang::Fixed;
        }
        if grounded(c.occ) {
            return CopyHang::Held(Held::Grounded);
        }
        let mut wait = false;
        for o in mine {
            let child_on_b = o.b == c.path;
            let (other, side) = if child_on_b { (&o.a, &o.joint.a) } else { (&o.b, &o.joint.b) };
            let Some(&parent) = by_path.get(&[self.base_path.as_slice(), other.as_slice()].concat()) else { continue };
            if parent >= first_new_link && !hung.contains(&parent) {
                wait |= child_on_b || grounded(side.part());
                continue;
            }
            let Some(into_parent) = frames.get(&parent).and_then(mat_inverse) else { continue };
            let q = own.values.get(&o.joint.id).map(Vec::as_slice).unwrap_or(&[]);
            let (chain, m) = steps(o.joint.kind).map_or((Vec::new(), IDENTITY), |chain| (chain, joints::motion(o.joint.kind, q)));
            let (jf, lf, chain) = hang_frames(&o.frame, &m, chain, child_on_b);
            // The copy's link takes the joint's frame, its meshes where the design has them.
            let Some(component) = self.occurrence(c.occ).map(|x| x.component) else { return CopyHang::Fixed };
            if self.reframe(c.link, component, &lf, &c.at).is_none() {
                continue;
            }
            if steps(o.joint.kind).is_none() {
                self.relation(o.joint);
            }
            let name = self.take(&o.joint.name);
            self.chain(o.joint, name, parent, c.link, mat_mul(&into_parent, &jf), chain);
            used.insert(o.joint.id);
            return CopyHang::Hung(Some(lf));
        }
        if wait { CopyHang::Waiting } else { CopyHang::Held(Held::Anchor) }
    }

    /// Hang copy `c` as its first placement hangs ([`Self::jointed_copies`]).
    fn mirror(&mut self, c: &CopyLink, made: &Made<'_>) -> CopyHang {
        let Made { first_new_link, first_new_joint, by_path, frames, hung } = *made;
        let doc = self.doc;
        // The joints from the first placement's parent link down to it, through the links a joint
        // of several steps makes on the way (which have no placement), parent first.
        let mut chain: Vec<usize> = Vec::new();
        let mut at = c.first;
        let parent = loop {
            if chain.len() > first_new_joint {
                return CopyHang::Fixed;
            }
            let Some(k) = self.model.joints.iter().take(first_new_joint).position(|j| j.child == at) else { return CopyHang::Fixed };
            chain.push(k);
            let Some(p) = self.model.joints.get(k).map(|j| j.parent) else { return CopyHang::Fixed };
            let placed = p == self.root || self.model.links.get(p).is_some_and(|l| !l.path.is_empty());
            if placed {
                break p;
            }
            at = p;
        };
        chain.reverse();
        let Some(parent_path) = self.model.links.get(parent).and_then(|l| l.path.get(self.base_path.len()..)).map(<[u64]>::to_vec) else {
            return CopyHang::Fixed;
        };
        let Some(copy_parent_path) = self.copy_of(&parent_path, c) else { return CopyHang::Fixed };
        let Some(copy_parent) = by_path.get(&[self.base_path.as_slice(), copy_parent_path.as_slice()].concat()).copied() else {
            return CopyHang::Fixed;
        };
        if copy_parent >= first_new_link && !hung.contains(&copy_parent) {
            return CopyHang::Waiting;
        }
        // The first joint's frame in the copy's parent link. On the same parent as the first
        // placement (a part outside the copied sub-assembly): moved to the copy's place. On the
        // parent's own placement in the copy: where the first joint is on the first parent's
        // placement, as each parent's mesh sits in its link.
        let to_copy: Mat = if copy_parent == parent {
            let Some(parent_frame) = frames.get(&parent).copied() else { return CopyHang::Fixed };
            let Some(into_parent) = mat_inverse(&parent_frame) else { return CopyHang::Fixed };
            mat_mul(&into_parent, &mat_mul(&c.turn, &parent_frame))
        } else {
            let mesh = |l: usize| self.model.links.get(l).map(|l| l.mesh_origin);
            let (Some(copy_mesh), Some(first_mesh)) = (mesh(copy_parent), mesh(parent)) else { return CopyHang::Fixed };
            let Some(from_first_mesh) = mat_inverse(&first_mesh) else { return CopyHang::Fixed };
            mat_mul(&copy_mesh, &from_first_mesh)
        };
        // What tells this copy's joints apart from the first placement's: the copy of the
        // sub-assembly it is in (`Panel_2` of `Panel_2/Switch_1`).
        let differs = c.path.iter().zip(&c.first_path).position(|(a, b)| a != b).unwrap_or(0);
        let label = occurrence_label(doc, c.path.get(..=differs).unwrap_or(&c.path));
        let last = chain.len().saturating_sub(1);
        let mut from = copy_parent;
        for (k, &index) in chain.iter().enumerate() {
            let Some(source) = self.model.joints.get(index).cloned() else { return CopyHang::Fixed };
            let to = if k == last {
                c.link
            } else {
                let Some(virtual_link) = self.model.links.get(source.child).cloned() else { return CopyHang::Fixed };
                let name = self.take(&format!("{label}/{}", virtual_link.name));
                self.model.links.push(Link { name, ..virtual_link });
                self.model.links.len() - 1
            };
            // The first joint from the copy's parent; the rest as they were.
            let origin = if k == 0 { mat_mul(&to_copy, &source.origin) } else { source.origin };
            // The first placement's joint name behind the copy's (`Switch_2_Turn` for `Turn`).
            let name = self.take(&format!("{label}/{}", source.name));
            self.model.joints.push(UrdfJoint { name, parent: from, child: to, origin, ..source });
            from = to;
        }
        CopyHang::Hung(None)
    }

    /// The placement `first` (a path from the scope, inside or beside the first placement
    /// `c.first_path`) names in copy `c`: the copy's own placement of it when it is inside the
    /// same copied sub-assembly, else `first` itself. `None` when the copy's path does not match
    /// the first placement's component by component.
    fn copy_of(&self, first: &[u64], c: &CopyLink) -> Option<Vec<u64>> {
        let component = |id: u64| self.occurrence(id).map(|o| o.component);
        let shared = first.iter().zip(&c.first_path).take_while(|(a, b)| a == b).count();
        let below = c.first_path.len().checked_sub(shared)?;
        let keep = c.path.len().checked_sub(below)?;
        // The levels below the shared part are the same components in the copy.
        for k in 0..below {
            let (copy, original) = (c.path.get(keep + k)?, c.first_path.get(shared + k)?);
            if component(*copy)? != component(*original)? {
                return None;
            }
        }
        match (keep.checked_sub(1), shared.checked_sub(1)) {
            (None, None) => {}
            (Some(a), Some(b)) if component(*c.path.get(a)?)? == component(*c.first_path.get(b)?)? => {}
            _ => return None,
        }
        Some([c.path.get(..keep)?, first.get(shared..)?].concat())
    }

    /// Copy `c` fixed where it is on its parent placement's link (or the scope's root while that
    /// is not placed yet), as [`Self::copies`] holds it.
    fn fix_copy(
        &mut self,
        c: &CopyLink,
        first_new_link: usize,
        by_path: &HashMap<Vec<u64>, usize>,
        frames: &HashMap<usize, Mat>,
        hung: &HashSet<usize>,
        held: Held,
    ) {
        let parent_path = c.path.split_last().map(|(_, p)| [self.base_path.as_slice(), p].concat()).unwrap_or_default();
        let parent = by_path.get(&parent_path).copied().filter(|&p| p < first_new_link || hung.contains(&p));
        let origin = parent.and_then(|p| Some((p, mat_mul(&mat_inverse(frames.get(&p)?)?, frames.get(&c.link)?))));
        if let Some((p, origin)) = origin {
            self.fixed(p, c.link, origin);
            self.copy_welded(c, held);
        } else {
            self.fix_on_root(c, frames, held);
        }
    }

    /// Copy `c` fixed where it is on the scope's root link.
    fn fix_on_root(&mut self, c: &CopyLink, frames: &HashMap<usize, Mat>, held: Held) {
        let frame = frames.get(&c.link).copied().unwrap_or(IDENTITY);
        self.fixed(self.root, c.link, frame);
        self.copy_welded(c, held);
    }

    /// What the report and the notes say of copy `c` held fixed.
    fn copy_welded(&mut self, c: &CopyLink, held: Held) {
        let name = self.model.links.get(c.link).map(|l| l.name.clone()).unwrap_or_default();
        match held {
            Held::JointedCopy => {
                self.notes.push(Note::JointedCopy { link: name });
                self.weld(c.link, "a copy of a jointed placement: fixed where it is");
            }
            Held::Anchor => {
                self.notes.push(Note::Text(format!("`{name}` is not grounded: fixed where it is")));
                self.weld(c.link, "not grounded: fixed where it is");
            }
            Held::Grounded => self.weld(c.link, "grounded: fixed where it is"),
            Held::Other => self.weld(c.link, "another placement of a nested component: fixed on its parent's link"),
        }
    }
}

/// The joint's frames when its child is on its B side or on its A side, from its A side's frame
/// `a` and its motion `m` (world): the joint's frame on the parent's side and the child's link
/// frame, and its steps `chain` from the parent's side (from B: reversed, each the other way).
fn hang_frames(a: &Mat, m: &Mat, mut chain: Vec<(Step, Vec3, usize)>, child_on_b: bool) -> (Mat, Mat, Vec<(Step, Vec3, usize)>) {
    if child_on_b {
        return (*a, mat_mul(a, m), chain);
    }
    chain.reverse();
    for s in &mut chain {
        s.1 = -s.1;
    }
    (mat_mul(a, m), *a, chain)
}

/// Limit `dof` of joint `j` as a robot file writes it: lower first. A limit that is not finite (a
/// hand-edited file) is no limit.
fn finite_limit(j: &Joint, dof: usize) -> Option<(f64, f64)> {
    j.limits.get(dof).copied().flatten().filter(|(lo, hi)| lo.is_finite() && hi.is_finite()).map(|(lo, hi)| (lo.min(hi), lo.max(hi)))
}

/// What [`Tree::jointed_copies`] has made so far, for [`Tree::mirror`] and [`Tree::hang_own`]:
/// where the links and joints it added start, each placement's link by its path, each link's
/// frame, and the copies hung already.
#[derive(Clone, Copy)]
struct Made<'m> {
    first_new_link: usize,
    first_new_joint: usize,
    by_path: &'m HashMap<Vec<u64>, usize>,
    frames: &'m HashMap<usize, Mat>,
    hung: &'m HashSet<usize>,
}

/// The joints on the flexible copies of further placements of linked subassemblies (#5526), the
/// tree's `further`, for [`Tree::hang_own`], and every joint's value.
struct Own<'j> {
    joints: Vec<OwnJoint<'j>>,
    values: BTreeMap<u64, Vec<f64>>,
}

/// A joint of [`Own`]: the placement path from the scope of each side's part, and its A side's
/// frame (offset included) in the scope's world.
struct OwnJoint<'j> {
    joint: &'j Joint,
    a: Vec<u64>,
    b: Vec<u64>,
    frame: Mat,
}

/// The occurrence of a linked subassembly a copy is in ([`Tree::linked`]).
enum Linked {
    /// It moves its own copies of the linked design's parts by its own joints.
    Flexible,
    /// It moves them as one.
    Rigid,
}

/// Why a copy is fixed where it is, as the notes and the report say.
#[derive(Clone, Copy)]
enum Held {
    /// A copy of a jointed placement that the model does not move.
    JointedCopy,
    /// The part its own joints hang their other parts on, which nothing grounds.
    Anchor,
    /// A grounded part.
    Grounded,
    /// Any other placement of a nested component.
    Other,
}

/// Whether copy `c`'s parent placement is a copy too that is not hung yet.
fn parent_waits(c: &CopyLink, base_path: &[u64], first_new_link: usize, by_path: &HashMap<Vec<u64>, usize>, hung: &HashSet<usize>) -> bool {
    let Some((_, parent)) = c.path.split_last() else { return false };
    by_path.get(&[base_path, parent].concat()).is_some_and(|&p| p >= first_new_link && !hung.contains(&p))
}

/// A further placement of a nested occurrence, as [`Tree::jointed_copies`] makes its link.
struct CopyLink {
    /// Its placement path from the scope, and its first placement's ([`canonical`]).
    path: Vec<u64>,
    first_path: Vec<u64>,
    /// The first placement's link, and the copy's.
    first: usize,
    link: usize,
    /// The rigid move from the first placement to the copy (scope world).
    turn: Mat,
    occ: u64,
    /// Where the design has its component's meshes (scope world).
    at: Mat,
}

/// What [`Tree::mirror`] or [`Tree::hang_own`] did with a copy.
enum CopyHang {
    /// Hung on joints: through copies of its first placement's, or on one of its own, with the
    /// link's new frame (scope world).
    Hung(Option<Mat>),
    /// What it hangs on is not hung yet.
    Waiting,
    /// It cannot be hung as its first placement is: fixed where it is.
    Fixed,
    /// Fixed where it is, for the reason given.
    Held(Held),
}

/// Build the URDF of a design: `doc` with its occurrences placed (pending moves applied), `st`
/// with the bodies in their components' own frames, painted. `stem` names the robot and
/// prefixes the mesh files.
pub fn urdf(doc: &Document, st: &ModelState, stem: &str, options: &UrdfOptions) -> Result<UrdfPackage> {
    // XML 1.0 has no way to write these, escaped or not.
    let unwritable = |c: char| (c.is_control() && !matches!(c, '\t' | '\n' | '\r')) || matches!(c, '\u{FFFE}' | '\u{FFFF}');
    if options.mesh_prefix.len() > 4096 {
        return Err(IoError::Invalid("`mesh_prefix` is longer than 4096 bytes".into()));
    }
    if options.mesh_prefix.chars().any(unwritable) {
        return Err(IoError::Invalid("`mesh_prefix` has a character XML cannot hold".into()));
    }
    let active = doc.active_assembly();
    let doc = &*active;
    let Walked { mut model, meshes, notes, scopes, report, .. } = walk(doc, st, stem, options)?;
    let mut warnings: Vec<String> = notes.into_iter().map(Note::urdf).collect();
    if options.mimic {
        resolve_mimics(&mut model, &scopes, "URDF", &mut warnings);
    }

    let on_fallback: Vec<&str> = model
        .joints
        .iter()
        .filter(|j| {
            j.step != Step::Fixed
                && ((j.dynamics.effort.is_none() && options.effort.is_none()) || (j.dynamics.velocity.is_none() && options.velocity.is_none()))
        })
        .map(|j| j.name.as_str())
        .collect();
    if !on_fallback.is_empty() {
        warnings.push(format!(
            "joint effort and velocity limits are not given for {}: written as {DEFAULT_EFFORT} and {DEFAULT_VELOCITY} (use joint.dynamics, or pass effort and velocity)",
            on_fallback.join(", ")
        ));
    }
    let xml = write_xml(&model, &sanitise(stem, false), options);
    Ok(UrdfPackage { xml, meshes, model, warnings, report })
}

/// The tree of links and joints, and the mesh files, that every format writes: `doc` is the
/// active assembly.
pub(crate) fn walk(doc: &Document, st: &ModelState, stem: &str, options: &UrdfOptions) -> Result<Walked> {
    let file = options.robot.expand.as_ref().and_then(|e| e.file.clone());
    let mut run = Run {
        options,
        names: Names::default(),
        model: UrdfModel::default(),
        notes: Vec::new(),
        report: RobotReport::default(),
        meshes: Vec::new(),
        scopes: Vec::new(),
        current: BTreeMap::new(),
        reference: BTreeMap::new(),
        balls: BTreeSet::new(),
        limited: BTreeSet::new(),
        chain: file.iter().cloned().collect(),
        loaded: 0,
        made: 0,
        reserved: 0,
        decal_images: BTreeMap::new(),
        decal_visuals: 0,
    };
    let root_name = run.names.take("base_link");
    let ctx = ScopeCtx { index: 0, prefix: String::new(), depth: 0, file, root_name, hang: None, path: Vec::new() };
    walk_scope(&mut run, doc, st, stem, ctx)?;
    let mut warnings = Vec::new();
    plausibility(&run.model, &mut warnings);
    run.notes.extend(warnings.into_iter().map(Note::Text));
    Ok(Walked {
        model: run.model,
        meshes: run.meshes,
        notes: run.notes,
        scopes: run.scopes,
        current: run.current,
        reference: run.reference,
        balls: run.balls,
        limited: run.limited,
        report: run.report,
        decal_images: run.decal_images,
    })
}

/// What a walk shares between the design and the linked designs it expands.
struct Run<'o> {
    options: &'o UrdfOptions,
    names: Names,
    model: UrdfModel,
    notes: Vec<Note>,
    report: RobotReport,
    meshes: Vec<(String, Vec<u8>)>,
    scopes: Vec<ScopeInfo>,
    current: BTreeMap<u64, Vec<f64>>,
    reference: BTreeMap<u64, Vec<f64>>,
    balls: BTreeSet<u64>,
    limited: BTreeSet<(u64, usize)>,
    /// The files of the designs being expanded, outermost first: a link back to one is a loop.
    chain: Vec<String>,
    /// How many linked designs were asked for, and how many scopes were made (0 is the design).
    loaded: usize,
    made: usize,
    /// How many placements of expanded designs were reserved, grafted or not yet.
    reserved: usize,
    /// Each OBJ decal mesh and the image it shows ([`Walked::decal_images`]).
    decal_images: BTreeMap<String, String>,
    /// Decal visual references emitted across links so far.
    decal_visuals: usize,
}

/// One design of a walk, and where it hangs.
struct ScopeCtx {
    /// 0 for the design itself, else the scope's number.
    index: usize,
    /// Its placement path in the robot (empty for the design itself).
    prefix: String,
    /// How many designs it is nested in.
    depth: usize,
    /// The file the design is saved in.
    file: Option<String>,
    /// The name its root link goes by, already taken.
    root_name: String,
    /// The link it is fixed on and the frame of its own world in that link's, unless it is the
    /// design itself.
    hang: Option<(usize, Mat)>,
    /// The occurrence ids of the placement it hangs on.
    path: Vec<u64>,
}

/// The linked designs of `doc` to expand, by component: each read once through the loader. A
/// design that cannot be read, loops back, is nested too deep or holds no assembly stays one
/// welded block, and the report says why.
fn load_expansions(run: &mut Run<'_>, doc: &Document, ctx: &ScopeCtx) -> BTreeMap<u64, Expanded> {
    let options = run.options;
    let mut out = BTreeMap::new();
    for (&comp, link) in &doc.links {
        if !link.is_design() || link.path.is_empty() || !doc.occurrences.iter().any(|o| o.component == comp) {
            continue;
        }
        let name = doc.components.iter().find(|c| c.id == comp).map_or_else(|| comp.to_string(), |c| c.name.clone());
        // A link that keeps its design's components (a linked subassembly, #5526) has them in this
        // design already, with the joints of its flexible occurrences (`on_copies`): they are
        // exported as this design holds them, and its file is not read again.
        if link.tree.is_some() {
            if options.robot.expand.is_some() {
                run.notes.push(Note::Text(format!(
                    "the linked design of `{name}` keeps its components here as a linked subassembly: they are exported as this design holds them"
                )));
            }
            continue;
        }
        let weld = |run: &mut Run<'_>, reason: String| {
            run.report.welded.push(WeldedComponent { component: name.clone(), occurrence_path: ctx.prefix.clone(), reason });
        };
        let Some(expansion) = options.robot.expand.as_ref() else {
            weld(run, "expand_linked is off: its linked design is one welded block".to_string());
            continue;
        };
        if ctx.depth >= MAX_EXPANSION_DEPTH {
            let why = format!("linked designs nested deeper than {MAX_EXPANSION_DEPTH} levels are not expanded");
            run.notes.push(Note::Text(format!("the linked design of `{name}` is not expanded, and stays one welded block: {why}")));
            weld(run, why);
            continue;
        }
        if run.loaded >= MAX_EXPANDED_DESIGNS {
            let why = format!("more than {MAX_EXPANDED_DESIGNS} linked designs are not expanded");
            run.notes.push(Note::Text(format!("the linked design of `{name}` is not expanded, and stays one welded block: {why}")));
            weld(run, why);
            continue;
        }
        run.loaded += 1;
        match expansion.loader.load(ctx.file.as_deref(), &run.chain, link) {
            Ok(design) if design.doc.occurrences.is_empty() => {
                weld(run, "its linked design holds a single part, with no sub-assembly to expand".to_string());
            }
            Ok(design) => {
                out.insert(comp, Expanded { imported: imported_features(doc, comp, link), design });
            }
            Err(why) => {
                run.notes.push(Note::Text(format!("the linked design of `{name}` is not expanded, and stays one welded block: {why}")));
                weld(run, why);
            }
        }
    }
    out
}

/// Which of `counts` (a component and how many placements it has) fit under `cap` placements
/// when `used` are taken already, taken in order: a component whose placements would not all fit
/// is left out whole, and what comes after it may still fit.
fn within_cap(counts: &[(u64, usize)], used: usize, cap: usize) -> Vec<bool> {
    let mut used = used;
    counts
        .iter()
        .map(|&(_, n)| {
            let fits = used.saturating_add(n) <= cap;
            if fits {
                used += n;
            }
            fits
        })
        .collect()
}

/// Reserve the placements of the components in `expanded` before their bodies are taken: one that
/// would take the export past `cap` placements is removed from `expanded` now, so its bodies and
/// mass stay on its welded link, instead of being found missing once it is too late to keep them.
fn reserve_placements(run: &mut Run<'_>, doc: &Document, ctx: &ScopeCtx, expanded: &mut BTreeMap<u64, Expanded>, cap: usize) {
    if expanded.is_empty() {
        return;
    }
    let mut placed: BTreeMap<u64, usize> = BTreeMap::new();
    for (_, path, _) in doc.placements() {
        if let Some(o) = path.last().and_then(|id| doc.occurrences.iter().find(|o| o.id == *id))
            && expanded.contains_key(&o.component)
        {
            *placed.entry(o.component).or_default() += 1;
        }
    }
    let counts: Vec<(u64, usize)> = expanded.keys().map(|c| (*c, placed.get(c).copied().unwrap_or(0))).collect();
    // `reserved` holds every placement taken so far, those already grafted among them.
    let fits = within_cap(&counts, run.reserved, cap);
    for ((comp, n), fit) in counts.into_iter().zip(fits) {
        if fit {
            run.reserved += n;
            continue;
        }
        expanded.remove(&comp);
        let name = doc.components.iter().find(|c| c.id == comp).map_or_else(|| comp.to_string(), |c| c.name.clone());
        let reason = format!("more than {cap} placements of linked designs are not expanded");
        run.notes.push(Note::Text(format!("the linked design of `{name}` is not expanded, and stays one welded block: {reason}")));
        run.report.welded.push(WeldedComponent { component: name, occurrence_path: ctx.prefix.clone(), reason });
    }
}

/// What [`graft`] needs of the scope it grafts into.
struct Hang<'a> {
    prefix: &'a str,
    depth: usize,
    /// How many occurrence ids lead to the scope's own placements.
    base: usize,
}

/// Expand linked design `e` under the link `at`, the placement `full` of the scope's design: its
/// own tree hangs on that link, fixed at the frame of its world.
fn graft(run: &mut Run<'_>, doc: &Document, stem: &str, h: &Hang<'_>, e: &Expanded, at: usize, full: &[u64]) -> Result<()> {
    let label = occurrence_label(doc, full.get(h.base..).unwrap_or_default());
    let prefix = if h.prefix.is_empty() { label } else { format!("{}/{label}", h.prefix) };
    let Some(origin) = run.model.links.get(at).map(|l| l.mesh_origin) else { return Ok(()) };
    if run.made >= MAX_EXPANDED_PLACEMENTS {
        // A safety net only: [`reserve_placements`] keeps the placements under the cap before the
        // bodies are taken, which also keeps the scope numbers inside the bits they have.
        let reason = format!("more than {MAX_EXPANDED_PLACEMENTS} placements of linked designs are not expanded");
        run.notes.push(Note::Text(format!("`{prefix}` is not expanded, and stays one welded block: {reason}")));
        run.report.welded.push(WeldedComponent { component: prefix, occurrence_path: h.prefix.to_string(), reason });
        return Ok(());
    }
    run.made += 1;
    let index = run.made;
    let root_name = run.names.take(&format!("{prefix}/base_link"));
    let active = e.design.doc.active_assembly();
    run.chain.push(e.design.file.clone());
    let child_stem = format!("{stem}-{prefix}");
    let ctx =
        ScopeCtx { index, prefix, depth: h.depth + 1, file: Some(e.design.file.clone()), root_name, hang: Some((at, origin)), path: full.to_vec() };
    let walked = walk_scope(run, &active, &e.design.state, &child_stem, ctx);
    run.chain.pop();
    walked
}

/// Whether `occ` is a flexible occurrence of a linked subassembly (#5526): its linked design's
/// joints are joints of this design too, on its own copies of the occurrences inside it.
fn flexible(doc: &Document, occ: u64) -> bool {
    doc.links.values().filter_map(|link| link.tree.as_ref()).any(|tree| tree.flexible.contains_key(&occ))
}

/// A joint side on a flexible occurrence's own copy of an occurrence inside it, as a side on
/// that inner occurrence, when the copy is the one the tree has a link for: the inner
/// occurrence's first placement ([`canonical`]), which the world shows in the occurrence's pose
/// (`occurrence_world`). `None` for any other side, and for a copy of another placement of the
/// subassembly, which the tree only has as a fixed copy.
fn on_copy(doc: &Document, side: &JointOrigin) -> Option<JointOrigin> {
    if side.inside.is_empty() || !flexible(doc, side.occurrence) {
        return None;
    }
    let part = side.part();
    let mut path = canonical(doc, side.occurrence);
    path.extend(side.inside.iter().copied());
    (canonical(doc, part) == path).then(|| JointOrigin::new(part, side.snap.clone()))
}

/// Whether a side is on a flexible occurrence's copy that the tree has no links for: the copy
/// of a further placement of the subassembly, or of a flexible unit inside a subassembly placed
/// more than once, which the tree holds as a fixed copy ([`Tree::copies`]).
fn on_further_copy(doc: &Document, side: &JointOrigin) -> bool {
    !side.inside.is_empty() && flexible(doc, side.occurrence) && on_copy(doc, side).is_none()
}

/// Joint `j` with its sides on a flexible occurrence's copies moved onto the inner occurrences
/// ([`on_copy`]), so that the tree joins the links it has for them; `None` when no side moves.
/// Its id, name, kind, values, limits and offset stay the joint's.
fn on_copies(doc: &Document, j: &Joint) -> Option<Joint> {
    let (a, b) = (on_copy(doc, &j.a), on_copy(doc, &j.b));
    if a.is_none() && b.is_none() {
        return None;
    }
    let mut moved = j.clone();
    if let Some(a) = a {
        moved.a = a;
    }
    if let Some(b) = b {
        moved.b = b;
    }
    Some(moved)
}

/// Why a joint on a flexible copy of a further placement is left out of a robot that holds such
/// copies fixed (URDF, MJCF), or whose copy could not be hung on it.
const FURTHER_COPY: &str = "it is on a flexible copy of a further placement: the robot has links for the subassembly's first placement only, and holds this one as a fixed copy";

/// Walk one design: its links and joints are added to `run`'s model, then the linked designs it
/// expands each hang on their placement's link.
fn walk_scope(run: &mut Run<'_>, doc: &Document, st: &ModelState, stem: &str, ctx: ScopeCtx) -> Result<()> {
    let options = run.options;
    let mut expanded = load_expansions(run, doc, &ctx);
    reserve_placements(run, doc, &ctx, &mut expanded, MAX_EXPANDED_PLACEMENTS);
    let decals: &[UrdfDecal] = if ctx.index == 0 { &options.decals } else { &[] };
    let mut out =
        UrdfPackage { xml: String::new(), meshes: Vec::new(), model: UrdfModel::default(), warnings: Vec::new(), report: RobotReport::default() };
    let parts = parts(doc, st, stem, options, &Scoped { decals, expanded: &expanded }, &mut run.names, &mut run.decal_images, &mut out)?;
    for d in decals.iter().filter(|d| !parts.contains_key(&d.component)) {
        out.warnings.push(format!("decal `{}`: its component is placed nowhere in the assembly: left out", d.name));
    }
    run.meshes.append(&mut out.meshes);
    let mut notes = std::mem::take(&mut run.notes);
    notes.extend(std::mem::take(&mut out.warnings).into_iter().map(Note::Text));
    let root = run.model.links.len();
    let mut occ_by_id = HashMap::with_capacity(doc.occurrences.len());
    let mut first_occ_of_comp = HashMap::new();
    let mut comp_counts = HashMap::new();
    for o in &doc.occurrences {
        occ_by_id.insert(o.id, o);
        first_occ_of_comp.entry(o.component).or_insert(o.id);
        *comp_counts.entry(o.component).or_insert(0) += 1;
    }
    let comp_names: HashMap<u64, &str> = doc.components.iter().map(|c| (c.id, c.name.as_str())).collect();
    let mut tree = Tree {
        doc,
        st,
        parts,
        names: std::mem::take(&mut run.names),
        model: std::mem::take(&mut run.model),
        notes,
        report: std::mem::take(&mut run.report),
        placed: BTreeMap::from([(0, (root, IDENTITY))]),
        joint_names: BTreeMap::new(),
        scope: ctx.index,
        prefix: ctx.prefix.clone(),
        root,
        base_path: ctx.path.clone(),
        occ_by_id,
        first_occ_of_comp,
        comp_counts,
        comp_names,
        decal_visuals: run.decal_visuals,
        newly_placed: Vec::new(),
    };
    let root_parts = tree.parts.get(&0);
    let root_decals = Tree::take_decals(&mut tree.decal_visuals, root_parts)?;
    let root_link = Link {
        name: ctx.root_name.clone(),
        path: ctx.path.clone(),
        mesh_origin: IDENTITY,
        visual: root_parts.and_then(|p| p.visual.clone()),
        collision: root_parts.map(|p| p.collision.clone()).unwrap_or_default(),
        color: root_parts.and_then(|p| p.color),
        inertial: root_parts.and_then(|p| solidcraft_geom::inertia::combine(&p.masses, &IDENTITY)),
        decals: root_decals,
    };
    tree.model.links.push(root_link);
    if let Some((parent, origin)) = ctx.hang {
        tree.fixed(parent, root, origin);
    }

    // Usable joints: unsuppressed (as many as the solver reads), both ends placed and distinct,
    // both origins resolving.
    let exists = |occ: u64| occ == 0 || doc.occurrences.iter().any(|o| o.id == occ);
    let mut usable: Vec<(&Joint, Mat)> = Vec::new();
    // A rigid group holds its parts as rigid joints would.
    let all = doc.joints_with_rigid_groups();
    for j in all.iter().filter(|j| j.suppressed) {
        tree.skip(&j.name, "suppressed in the design".to_string(), None);
    }
    // A flexible occurrence's own joints join its copies of the occurrences inside it: on the
    // links the tree has for those, as this design holds them (posed).
    let on_inner: Vec<Option<Joint>> = all.iter().map(|j| on_copies(doc, j)).collect();
    // The joints on further placements' flexible copies, which [`Tree::jointed_copies`] hangs
    // those copies on, each with its A side's frame.
    let mut further: Vec<(Joint, Mat)> = Vec::new();
    for (given, moved) in all.iter().zip(&on_inner).filter(|(j, _)| !j.suppressed).take(joints::MAX_JOINTS) {
        let j = moved.as_ref().unwrap_or(given);
        let fa =
            joints::resolve_origin(doc, st, &j.a).ok().map(|frame| j.offset_frame_a(frame)).filter(|_| joints::resolve_origin(doc, st, &j.b).is_ok());
        let on_further = on_further_copy(doc, &given.a) || on_further_copy(doc, &given.b);
        match fa {
            // A copy hangs on it ([`Tree::jointed_copies`]) when its origins resolve; when they
            // don't, it is skipped below as any joint whose origins don't resolve.
            Some(fa) if on_further && options.jointed_copies => further.push((j.clone(), fa)),
            // A side on a further placement's copy is not usable, however well it resolves: the tree
            // has no link for it, and the joint would move the first placement's.
            _ if on_further && !options.jointed_copies => {
                let why = FURTHER_COPY;
                tree.notes.push(Note::Text(format!("joint `{}` is skipped: {why}", j.name)));
                tree.skip(&j.name, why.to_string(), None);
            }
            Some(fa) if exists(j.a.occurrence) && exists(j.b.occurrence) && j.a.occurrence != j.b.occurrence => usable.push((j, fa)),
            _ => {
                tree.notes.push(Note::Text(format!("joint `{}` is skipped: its origins don't resolve or it joins an occurrence to itself", j.name)));
                tree.skip(&j.name, "its origins don't resolve or it joins an occurrence to itself".to_string(), None);
            }
        }
    }
    // What the formats ask of every joint, by the id the whole robot knows it by.
    for j in all.iter() {
        if j.kind == JointKind::Ball {
            run.balls.insert(scoped(ctx.index, j.id));
        }
        let finite = |l: &Option<(f64, f64)>| l.is_some_and(|(lo, hi)| lo.is_finite() && hi.is_finite());
        run.limited.extend(j.limits.iter().enumerate().filter(|(_, l)| finite(l)).map(|(dof, _)| (scoped(ctx.index, j.id), dof)));
    }
    run.current.extend(joints::joint_values(&doc.assembly).into_iter().map(|(id, q)| (scoped(ctx.index, id), q)));
    run.reference.extend(reference_values(&doc.assembly).into_iter().map(|(id, q)| (scoped(ctx.index, id), q)));
    let ids = all.iter().map(|j| (scoped(ctx.index, j.id), j.id)).collect();
    run.scopes.push(ScopeInfo { label: ctx.prefix.clone(), assembly: doc.assembly.clone(), ids });
    let jointed: HashSet<u64> = usable.iter().flat_map(|(j, _)| [j.a.occurrence, j.b.occurrence]).collect();
    for (j, _) in &usable {
        let name = tree.take(&j.name);
        tree.joint_names.insert(j.id, name);
    }

    // Grounded occurrences stay where they are in the world, nested or not.
    let mut occ_index = HashMap::with_capacity(doc.occurrences.len());
    let mut ready_occs = BTreeSet::new();
    let mut waiting_occs: HashMap<u64, Vec<usize>> = HashMap::new();
    for (idx, o) in doc.occurrences.iter().enumerate() {
        occ_index.entry(o.id).or_insert(idx);
        if o.parent == 0 {
            ready_occs.insert(idx);
        } else if let Some(&p_id) = tree.first_occ_of_comp.get(&o.parent) {
            waiting_occs.entry(p_id).or_default().push(idx);
        }
    }
    let mut adj: HashMap<u64, Vec<usize>> = HashMap::new();
    let mut ready_joints = BTreeSet::new();
    let mut waiting_joints: HashMap<u64, Vec<usize>> = HashMap::new();
    for (idx, (j, _)) in usable.iter().enumerate() {
        adj.entry(j.a.occurrence).or_default().push(idx);
        adj.entry(j.b.occurrence).or_default().push(idx);
        if let Some(o) = tree.occurrence(j.a.occurrence) {
            if o.parent == 0 {
                ready_joints.insert(idx);
            } else if let Some(&p_id) = tree.first_occ_of_comp.get(&o.parent) {
                waiting_joints.entry(p_id).or_default().push(idx);
            }
        }
    }
    let drain_placed = |tree: &mut Tree<'_>,
                        ready_occs: &mut BTreeSet<usize>,
                        waiting_occs: &mut HashMap<u64, Vec<usize>>,
                        ready_joints: &mut BTreeSet<usize>,
                        waiting_joints: &mut HashMap<u64, Vec<usize>>| {
        for occ in tree.newly_placed.drain(..) {
            if let Some(&idx) = occ_index.get(&occ) {
                ready_occs.remove(&idx);
            }
            if let Some(children) = waiting_occs.remove(&occ) {
                ready_occs.extend(children);
            }
            if let Some(joints) = waiting_joints.remove(&occ) {
                ready_joints.extend(joints);
            }
        }
    };
    let mut queue = VecDeque::from([0]);
    // In id order, as the solver's queue, so both keep the same joint where two could reach a part.
    let mut grounded: Vec<u64> = doc.occurrences.iter().filter(|o| o.grounded).map(|o| o.id).collect();
    grounded.sort_unstable();
    for id in grounded {
        if tree.fix(id, true)?.is_some() {
            queue.push_back(id);
        }
    }
    drain_placed(&mut tree, &mut ready_occs, &mut waiting_occs, &mut ready_joints, &mut waiting_joints);
    let mut taken = HashSet::new();
    let mut left_out: HashSet<u64> = HashSet::new();
    let mut fallback_cursor = 0usize;
    loop {
        tree.traverse(&mut queue, &usable, &adj, &mut taken)?;
        drain_placed(&mut tree, &mut ready_occs, &mut waiting_occs, &mut ready_joints, &mut waiting_joints);
        let done = |t: &Tree<'_>, occ: u64| t.placed.contains_key(&occ) || left_out.contains(&occ);
        // A floating group: anchored at its first joint's A side, which is the hold the solver
        // gives one; then what no joint reaches, parents first.
        let next_joint = loop {
            let Some(&idx) = ready_joints.first() else { break None };
            let (j, _) = usable[idx];
            if !done(&tree, j.a.occurrence) && !done(&tree, j.b.occurrence) {
                break Some((j.a.occurrence, false));
            }
            ready_joints.pop_first();
        };
        let next = next_joint
            .or_else(|| {
                while let Some(&idx) = ready_occs.first() {
                    let id = doc.occurrences[idx].id;
                    if !done(&tree, id) {
                        return Some((id, false));
                    }
                    ready_occs.pop_first();
                }
                None
            })
            .or_else(|| {
                while let Some(o) = doc.occurrences.get(fallback_cursor) {
                    if !done(&tree, o.id) {
                        return Some((o.id, true));
                    }
                    fallback_cursor += 1;
                }
                None
            });
        let Some((occ, to_base)) = next else { break };
        let Some(i) = tree.fix(occ, to_base)? else {
            tree.notes.push(Note::Text(format!("occurrence {occ} has a degenerate placement: left out")));
            left_out.insert(occ);
            if let Some(&idx) = occ_index.get(&occ) {
                ready_occs.remove(&idx);
            }
            continue;
        };
        drain_placed(&mut tree, &mut ready_occs, &mut waiting_occs, &mut ready_joints, &mut waiting_joints);
        queue.push_back(occ);
        let nested = tree.occurrence(occ).is_some_and(|o| o.parent != 0);
        let name = tree.model.links.get(i).map(|l| l.name.clone()).unwrap_or_default();
        if jointed.contains(&occ) {
            tree.notes.push(Note::Text(format!("`{name}` is not grounded: fixed where it is")));
            tree.weld(i, "not grounded: fixed where it is");
        } else if !nested || to_base {
            tree.notes.push(Note::Text(format!("`{name}` has no joint: fixed where it is")));
            tree.weld(i, "no joint: fixed where it is");
        }
    }
    if options.jointed_copies {
        let used = tree.jointed_copies(&jointed, &further)?;
        for (j, _) in further.iter().filter(|(j, _)| !used.contains(&j.id)) {
            tree.notes.push(Note::Text(format!("joint `{}` is skipped: {FURTHER_COPY}", j.name)));
            tree.skip(&j.name, FURTHER_COPY.to_string(), None);
        }
    } else {
        tree.copies(&jointed)?;
    }
    tree.frames();
    let Tree { names, model, notes, report, decal_visuals, .. } = tree;
    run.names = names;
    run.model = model;
    run.notes = notes;
    run.report = report;
    run.decal_visuals = decal_visuals;

    // Each placement of a component whose linked design is expanded gets that design's own tree.
    if !expanded.is_empty() {
        let placements: Vec<(usize, Vec<u64>)> = run
            .model
            .links
            .iter()
            .enumerate()
            .skip(root)
            .filter(|(_, l)| l.path.len() > ctx.path.len())
            .map(|(at, l)| (at, l.path.clone()))
            .collect();
        let hang = Hang { prefix: &ctx.prefix, depth: ctx.depth, base: ctx.path.len() };
        for (at, full) in placements {
            let component = full.last().and_then(|id| doc.occurrences.iter().find(|o| o.id == *id)).map(|o| o.component);
            if let Some(e) = component.and_then(|c| expanded.get(&c)) {
                graft(run, doc, stem, &hang, e, at, &full)?;
            }
        }
    }
    Ok(())
}

/// A motion link as `<mimic>` (`format` names the one written in warnings): the follower's URDF joint takes its value from the driver's. Tools
/// accept a mimic only of a joint that is not one itself, so a chain of links is composed down to
/// its first driver. Values stay in stored units (mm, rad) until the last step.
pub(crate) fn resolve_mimics(model: &mut UrdfModel, scopes: &[ScopeInfo], format: &str, warnings: &mut Vec<String>) {
    for scope in scopes {
        resolve_scope_mimics(model, scope, format, warnings);
    }
}

/// [`resolve_mimics`] for the motion links of one design of the walk, which join the joints of
/// that design alone.
fn resolve_scope_mimics(model: &mut UrdfModel, scope: &ScopeInfo, format: &str, warnings: &mut Vec<String>) {
    let assembly = &scope.assembly;
    // A follower in an expanded design is named behind its placement path, as the file names it.
    let name = |id: u64| {
        let own = assembly.joints.iter().find(|j| j.id == id).map_or_else(|| id.to_string(), |j| j.name.clone());
        if scope.label.is_empty() { own } else { format!("{}/{own}", scope.label) }
    };
    let index: BTreeMap<(u64, usize), usize> = model
        .joints
        .iter()
        .enumerate()
        .filter_map(|(i, j)| {
            let (id, dof) = j.source?;
            // The joint's own id from the map of this design's joints, not from the id's bits.
            scope.ids.get(&id).map(|own| ((*own, dof), i))
        })
        .collect();
    let links = &assembly.links;
    let linear: BTreeMap<(u64, usize), &joints::MotionLink> = links.iter().filter(|l| l.coupling_is_linear()).map(|l| ((l.b, l.ib), l)).collect();
    for l in links {
        let follower = name(l.b);
        if !l.coupling_is_linear() {
            warnings.push(format!("the cam driving `{follower}` is not linear: `{follower}` is left free in the {format}"));
            continue;
        }
        let Some(&at) = index.get(&(l.b, l.ib)) else {
            warnings.push(format!("the motion link to `{follower}` is left out: that joint is not in the {format}"));
            continue;
        };
        // value of b = ratio · value of driver + offset, walking back to the first driver.
        // The farthest driver in the URDF is free there: every link past it ends outside the URDF.
        let (mut driver, mut ratio, mut offset) = ((l.a, l.ia), l.ratio, l.offset);
        let mut found = index.get(&driver).map(|&i| (i, ratio, offset));
        let mut seen = BTreeSet::from([(l.b, l.ib)]);
        let mut cycle = false;
        while let Some(prev) = linear.get(&driver) {
            if !seen.insert(driver) {
                cycle = true;
                break;
            }
            offset += ratio * prev.offset;
            ratio *= prev.ratio;
            driver = (prev.a, prev.ia);
            if let Some(&i) = index.get(&driver) {
                found = Some((i, ratio, offset));
            }
        }
        if cycle {
            warnings.push(format!("motion links form a cycle through `{follower}`: it is left free in the {format}"));
            continue;
        }
        let Some((from, ratio, offset)) = found else {
            warnings.push(format!("the joint driving `{follower}` is not in the {format}: `{follower}` is left free"));
            continue;
        };
        if !ratio.is_finite() || !offset.is_finite() {
            warnings.push(format!("the motion link to `{follower}` is not usable numbers: `{follower}` is left free in the {format}"));
            continue;
        }
        let (Some(d), Some(f)) = (model.joints.get(from), model.joints.get(at)) else { continue };
        let unit = |step| if step == Step::Prismatic { 1e-3 } else { 1.0 };
        let mimic = Mimic { joint: from, multiplier: ratio * unit(f.step) / unit(d.step), offset: offset * unit(f.step) };
        if let Some((lo, hi)) = f.limit {
            let reach = d.limit.map(|(a, b)| (ratio * a + offset, ratio * b + offset));
            if !reach.is_some_and(|(a, b)| a.min(b) >= lo - 1e-9 && a.max(b) <= hi + 1e-9) {
                warnings.push(format!("the range of `{}` can exceed the limit of `{follower}` it drives", d.name));
            }
        }
        if let Some(f) = model.joints.get_mut(at) {
            f.mimic = Some(mimic);
        }
    }
}

/// Whether link `at` only groups others that carry mass: a link fixed on it has some, or has none
/// of its own and groups others that do (the root link of an expanded linked design).
fn groups_mass(model: &UrdfModel, at: usize, depth: usize) -> bool {
    depth < MAX_EXPANSION_DEPTH * 8
        && model.joints.iter().any(|j| {
            j.parent == at
                && j.step == Step::Fixed
                && model.links.get(j.child).is_some_and(|c| match c.inertial {
                    Some(i) => i.mass > TOKEN_MASS,
                    None => groups_mass(model, j.child, depth + 1),
                })
        })
}

/// Warnings about values a simulator would take but that are unlikely to be meant.
fn plausibility(model: &UrdfModel, warnings: &mut Vec<String>) {
    for (at, l) in model.links.iter().enumerate() {
        // A chain's in-between links and frames have an empty `path`: their values are ours.
        let (false, Some(i)) = (l.path.is_empty(), l.inertial) else { continue };
        if i.mass == TOKEN_MASS {
            // A part with none of its own may only group others, which carry the mass.
            let groups = groups_mass(model, at, 0);
            if !groups && model.joints.iter().any(|j| j.child == at && j.step != Step::Fixed) {
                warnings.push(format!("`{}` moves but has no mass: give it a closed body or a mass override", l.name));
            }
            continue;
        }
        let plausible = principal(&i.inertia, 0.0).is_some_and(|([a, b, c], _)| a > 0.0 && c <= (a + b) * (1.0 + 1e-6));
        if !plausible {
            warnings.push(format!("the inertia of `{}` is not physically possible: check its mass override", l.name));
        }
    }
}

fn large_collision(triangles: usize, name: &str) -> Option<String> {
    (triangles > COLLISION_TRIANGLE_WARNING)
        .then(|| format!("the collision mesh of `{name}` has {triangles} triangles, which slows a simulator: give it a simpler collision shape"))
}

pub(crate) fn token() -> Inertial {
    Inertial { mass: TOKEN_MASS, com: Vec3::ZERO, inertia: [[TOKEN_INERTIA, 0.0, 0.0], [0.0, TOKEN_INERTIA, 0.0], [0.0, 0.0, TOKEN_INERTIA]] }
}

/// What a link holds of `part` with its meshes at `mesh_origin` in the link: its collision shapes
/// and its mass (a token mass when it has none).
fn in_link(part: Option<&Part>, mesh_origin: &Mat) -> (Vec<CollisionGeom>, Option<Inertial>) {
    let collision: Vec<CollisionGeom> = part.map(|p| p.collision.iter().map(|g| g.in_frame(mesh_origin)).collect()).unwrap_or_default();
    (collision, part.and_then(|p| link_inertial(p, mesh_origin)).or(Some(token())))
}

/// What a part's link weighs: its bodies' values, or the override in their place, with an
/// addition (mode `add`) combined on top by the parallel-axis rule. URDF, SDF and MJCF all take
/// their link inertials from here.
fn link_inertial(part: &Part, to_link: &Mat) -> Option<Inertial> {
    let base = replaced_inertial(part, to_link);
    let Some(a) = part.addition else { return base };
    // The addition's centre: the saved one, else the bodies', else the component's origin.
    let at = match (a.com, base) {
        (Some([x, y, z]), _) => apply_point(to_link, Vec3::new(x, y, z)),
        (None, Some(b)) => b.com,
        (None, None) => apply_point(to_link, Vec3::ZERO),
    };
    // Its own tensor (kg m²) turned into the link, or a point mass.
    let own = match a.inertia {
        Some([xx, yy, zz, xy, xz, yz]) => turned([[xx, xy, xz], [xy, yy, yz], [xz, yz, zz]], to_link),
        None => [[0.0; 3]; 3],
    };
    let Some(b) = base else { return Some(Inertial { mass: a.mass, com: at, inertia: own }) };
    let mass = b.mass + a.mass;
    let com = (b.com * b.mass + at * a.mass) * (1.0 / mass);
    // Each part's tensor about the common centre (parallel-axis theorem, the geometry crate's
    // `inertia::shifted`): d in mm, so the mass is scaled by 1e-6 to add kg m².
    let shifted = |inertia: [[f64; 3]; 3], m: f64, from: Vec3| solidcraft_geom::inertia::shifted(&inertia, m * 1e-6, from - com);
    let (x, y) = (shifted(b.inertia, b.mass, b.com), shifted(own, a.mass, at));
    let inertia = [0, 1, 2].map(|i| [0, 1, 2].map(|j| x[i][j] + y[i][j]));
    let finite = mass.is_finite() && [com.x, com.y, com.z].iter().all(|v| v.is_finite()) && inertia.iter().flatten().all(|v| v.is_finite());
    finite.then_some(Inertial { mass, com, inertia })
}

/// What a part's link weighs without an addition: its bodies' values, or the override in their place.
fn replaced_inertial(part: &Part, to_link: &Mat) -> Option<Inertial> {
    let computed = solidcraft_geom::inertia::combine(&part.masses, to_link);
    let Some(o) = part.physical_override else { return computed };
    let com = match (o.com, computed) {
        (Some([x, y, z]), _) => apply_point(to_link, Vec3::new(x, y, z)),
        (None, Some(c)) => c.com,
        (None, None) => apply_point(to_link, Vec3::ZERO),
    };
    let inertia = match (o.inertia, computed) {
        (Some([xx, yy, zz, xy, xz, yz]), _) => turned([[xx, xy, xz], [xy, yy, yz], [xz, yz, zz]], to_link),
        (None, Some(c)) => c.inertia.map(|row| row.map(|x| x * o.mass / c.mass)),
        (None, None) => return None,
    };
    Some(Inertial { mass: o.mass, com, inertia })
}

/// `R I Rᵀ` for the turn of `m`.
fn turned(inertia: [[f64; 3]; 3], m: &Mat) -> [[f64; 3]; 3] {
    let r = |i: usize, j: usize| m.get(j).and_then(|c| c.get(i)).copied().unwrap_or(0.0);
    let mut out = [[0.0; 3]; 3];
    for (i, row_out) in out.iter_mut().enumerate() {
        for (j, cell) in row_out.iter_mut().enumerate() {
            for (a, row) in inertia.iter().enumerate() {
                for (b, x) in row.iter().enumerate() {
                    *cell += r(i, a) * x * r(j, b);
                }
            }
        }
    }
    out
}

fn shape_word(shape: CollisionShape) -> &'static str {
    match shape {
        CollisionShape::Box => "box",
        CollisionShape::Cylinder => "cylinder",
        _ => "sphere",
    }
}

/// A box, cylinder or sphere set in the box `lo`..`hi` (mm): the box itself; the cylinder along
/// whichever side of it gives the smallest one, as wide as the larger of the other two sides; the
/// sphere at its centre, as wide as its largest side. `None` for an empty or non-finite box.
fn bounded_shape(shape: CollisionShape, lo: Vec3, hi: Vec3) -> Option<CollisionGeom> {
    let size = hi - lo;
    let finite = [lo.x, lo.y, lo.z, hi.x, hi.y, hi.z].iter().all(|v| v.is_finite());
    if !finite || size.x < 0.0 || size.y < 0.0 || size.z < 0.0 {
        return None;
    }
    let c = (lo + hi) * 0.5;
    let at = |x: Vec3, y: Vec3, z: Vec3| -> Mat { [[x.x, x.y, x.z, 0.0], [y.x, y.y, y.z, 0.0], [z.x, z.y, z.z, 0.0], [c.x, c.y, c.z, 1.0]] };
    Some(match shape {
        CollisionShape::Box => CollisionGeom::Box {
            origin: at(Vec3::X, Vec3::Y, Vec3::Z),
            size: Vec3::new(size.x.max(MIN_SHAPE), size.y.max(MIN_SHAPE), size.z.max(MIN_SHAPE)),
        },
        CollisionShape::Cylinder => {
            // Along z, x or y, the cylinder's own z turned onto it (each frame right-handed); on a
            // tie the first, so a cube's stands upright.
            let along = [
                (size.x.max(size.y), size.z, at(Vec3::X, Vec3::Y, Vec3::Z)),
                (size.y.max(size.z), size.x, at(Vec3::Y, Vec3::Z, Vec3::X)),
                (size.z.max(size.x), size.y, at(Vec3::Z, Vec3::X, Vec3::Y)),
            ];
            let (width, length, origin) = along.into_iter().min_by(|a, b| (a.0 * a.0 * a.1).total_cmp(&(b.0 * b.0 * b.1)))?;
            CollisionGeom::Cylinder { origin, radius: (width / 2.0).max(MIN_SHAPE), length: length.max(MIN_SHAPE) }
        }
        _ => CollisionGeom::Sphere { origin: at(Vec3::X, Vec3::Y, Vec3::Z), radius: (size.x.max(size.y).max(size.z) / 2.0).max(MIN_SHAPE) },
    })
}

/// The collision of a simple shape fitted to a body's mesh, in the frame the mesh is in (mm).
fn simple_collision(shape: &SimpleShape) -> CollisionGeom {
    let origin = shape.frame();
    let at_least = |x: f64| x.max(MIN_SHAPE);
    match *shape {
        SimpleShape::Box { size: [a, b, c], .. } => CollisionGeom::Box { origin, size: Vec3::new(at_least(a), at_least(b), at_least(c)) },
        SimpleShape::Cylinder { radius, length, .. } => CollisionGeom::Cylinder { origin, radius: at_least(radius), length: at_least(length) },
        SimpleShape::Sphere { radius, .. } => CollisionGeom::Sphere { origin, radius: at_least(radius) },
    }
}

/// Whether a component has a closed body to work a mass out from.
pub fn has_mass(doc: &Document, st: &ModelState, component: u64) -> Result<bool> {
    Ok(st.bodies.iter().filter(|b| doc.model_body_component(b) == component).any(|b| b.is_closed() && b.volume().is_some_and(|v| v > 0.0)))
}

fn append(into: &mut Mesh, m: &Mesh) {
    let base = u32::try_from(into.positions.len()).unwrap_or(u32::MAX);
    into.positions.extend_from_slice(&m.positions);
    into.triangles.extend(m.triangles.iter().map(|t| t.map(|i| i.saturating_add(base))));
}

/// A decal as a COLLADA 1.4.1 document in metres, Z up: its quad on both sides, each lifted
/// [`DECAL_LIFT_MM`] off the face (the back one wound the other way, so one side faces out
/// whichever way the face does), with texture coordinates that lay `image`, a file beside the
/// document, on the corners: its bottom-left at (0, 0), its top-right at (1, 1). `None` when the
/// corners are not finite or give no plane.
///
/// The material is opaque: COLLADA readers disagree on what a `<transparency>` of 1 means, and
/// one that takes it for a clear surface hides an RGBA image (every SVG is drawn into one)
/// altogether.
pub(crate) fn decal_dae(name: &str, corners: &[Vec3; 4], image: &str) -> Option<String> {
    // The quad lifted clear of the face on both sides, from the kernel.
    let (normal, front, back) = solidcraft_kernel::affine::offset_quad(corners.map(|p| [p.x, p.y, p.z]), DECAL_LIFT_MM)?;
    let normal = Vec3::new(normal[0], normal[1], normal[2]);
    let metres = |[x, y, z]: [f64; 3]| Vec3::new(x, y, z) * 1e-3;
    let positions = front.into_iter().chain(back).map(|p| triple(metres(p))).collect::<Vec<_>>().join(" ");
    let normals = format!("{} {}", triple(normal), triple(-normal));
    // Per corner: position, normal, texture coordinate. The front is counter-clockwise about the
    // normal (bottom-left, bottom-right, top-right; bottom-left, top-right, top-left), the back
    // the same corners the other way round.
    let indices = "0 0 0 1 0 1 2 0 2 0 0 0 2 0 2 3 0 3 4 1 0 6 1 2 5 1 1 4 1 0 7 1 3 6 1 2";
    let (name, image) = (attr(name), attr(image));
    Some(format!(
        r##"<?xml version="1.0" encoding="utf-8"?>
<COLLADA xmlns="http://www.collada.org/2005/11/COLLADASchema" version="1.4.1">
  <asset>
    <contributor><authoring_tool>SolidCraft</authoring_tool></contributor>
    <created>1970-01-01T00:00:00Z</created>
    <modified>1970-01-01T00:00:00Z</modified>
    <unit name="meter" meter="1"/>
    <up_axis>Z_UP</up_axis>
  </asset>
  <library_images>
    <image id="decal-image" name="decal-image"><init_from>{image}</init_from></image>
  </library_images>
  <library_effects>
    <effect id="decal-effect">
      <profile_COMMON>
        <newparam sid="decal-surface"><surface type="2D"><init_from>decal-image</init_from></surface></newparam>
        <newparam sid="decal-sampler"><sampler2D><source>decal-surface</source></sampler2D></newparam>
        <technique sid="common">
          <phong>
            <emission><color sid="emission">0 0 0 1</color></emission>
            <ambient><color sid="ambient">1 1 1 1</color></ambient>
            <diffuse><texture texture="decal-sampler" texcoord="UVSET0"/></diffuse>
            <specular><color sid="specular">0 0 0 1</color></specular>
            <shininess><float sid="shininess">0</float></shininess>
          </phong>
        </technique>
      </profile_COMMON>
    </effect>
  </library_effects>
  <library_materials>
    <material id="decal-material" name="{name}"><instance_effect url="#decal-effect"/></material>
  </library_materials>
  <library_geometries>
    <geometry id="decal-mesh" name="{name}">
      <mesh>
        <source id="decal-positions">
          <float_array id="decal-positions-array" count="24">{positions}</float_array>
          <technique_common>
            <accessor source="#decal-positions-array" count="8" stride="3"><param name="X" type="float"/><param name="Y" type="float"/><param name="Z" type="float"/></accessor>
          </technique_common>
        </source>
        <source id="decal-normals">
          <float_array id="decal-normals-array" count="6">{normals}</float_array>
          <technique_common>
            <accessor source="#decal-normals-array" count="2" stride="3"><param name="X" type="float"/><param name="Y" type="float"/><param name="Z" type="float"/></accessor>
          </technique_common>
        </source>
        <source id="decal-uvs">
          <float_array id="decal-uvs-array" count="8">0 0 1 0 1 1 0 1</float_array>
          <technique_common>
            <accessor source="#decal-uvs-array" count="4" stride="2"><param name="S" type="float"/><param name="T" type="float"/></accessor>
          </technique_common>
        </source>
        <vertices id="decal-vertices"><input semantic="POSITION" source="#decal-positions"/></vertices>
        <triangles material="decal-material-symbol" count="4">
          <input semantic="VERTEX" source="#decal-vertices" offset="0"/>
          <input semantic="NORMAL" source="#decal-normals" offset="1"/>
          <input semantic="TEXCOORD" source="#decal-uvs" offset="2" set="0"/>
          <p>{indices}</p>
        </triangles>
      </mesh>
    </geometry>
  </library_geometries>
  <library_visual_scenes>
    <visual_scene id="decal-scene" name="decal-scene">
      <node id="decal-node" name="{name}" type="NODE">
        <instance_geometry url="#decal-mesh" name="{name}">
          <bind_material>
            <technique_common>
              <instance_material symbol="decal-material-symbol" target="#decal-material">
                <bind_vertex_input semantic="UVSET0" input_semantic="TEXCOORD" input_set="0"/>
              </instance_material>
            </technique_common>
          </bind_material>
        </instance_geometry>
      </node>
    </visual_scene>
  </library_visual_scenes>
  <scene><instance_visual_scene url="#decal-scene"/></scene>
</COLLADA>
"##
    ))
}

/// `xyz` (m) and `rpy` (rad, fixed axes: R = Rz(yaw) Ry(pitch) Rx(roll)) of a frame.
pub(crate) fn xyz_rpy(m: &Mat) -> (Vec3, Vec3) {
    let r = |row: usize, col: usize| m.get(col).and_then(|c| c.get(row)).copied().unwrap_or(0.0);
    // atan2 over hypot keeps pitch precise next to +-90 degrees, where asin would not.
    let cos_pitch = r(0, 0).det_hypot(r(1, 0));
    let pitch = (-r(2, 0)).det_atan2(cos_pitch);
    let (roll, yaw) = if cos_pitch > 1e-12 {
        (r(2, 1).det_atan2(r(2, 2)), r(1, 0).det_atan2(r(0, 0)))
    } else {
        // Gimbal lock: yaw carries the whole turn about z.
        (0.0, (-r(0, 1)).det_atan2(r(1, 1)))
    };
    let t = apply_point(m, Vec3::ZERO) * 1e-3;
    (t, Vec3::new(roll, pitch, yaw))
}

pub(crate) fn attr(s: &str) -> String {
    quick_xml::escape::escape(s).into_owned()
}

pub(crate) fn num(x: f64) -> String {
    // No "-0" and no non-finite values in the XML. Shortest round-trip digits either way; very
    // small or large values with an exponent rather than a run of zeros.
    if !x.is_finite() || x == 0.0 {
        "0".into()
    } else if x.abs() < 1e-3 || x.abs() >= 1e7 {
        format!("{x:e}")
    } else {
        format!("{x}")
    }
}

pub(crate) fn triple(v: Vec3) -> String {
    format!("{} {} {}", num(v.x), num(v.y), num(v.z))
}

fn origin_xml(m: &Mat) -> String {
    let (xyz, rpy) = xyz_rpy(m);
    format!("<origin xyz=\"{}\" rpy=\"{}\"/>", triple(xyz), triple(rpy))
}

fn write_xml(model: &UrdfModel, name: &str, options: &UrdfOptions) -> String {
    let fallback_effort = options.effort.filter(|x| x.is_finite() && *x > 0.0).unwrap_or(DEFAULT_EFFORT);
    let fallback_velocity = options.velocity.filter(|x| x.is_finite() && *x > 0.0).unwrap_or(DEFAULT_VELOCITY);
    let prefix = attr(&options.mesh_prefix);
    let mut s = String::from("<?xml version=\"1.0\"?>\n<!-- Exported by SolidCraft; units: m, kg, rad -->\n");
    s += &format!("<robot name=\"{}\">\n", attr(name));
    for l in &model.links {
        s += &format!("  <link name=\"{}\">\n", attr(&l.name));
        if let Some(i) = &l.inertial {
            let c = i.com * 1e-3;
            let t = &i.inertia;
            s += &format!(
                "    <inertial>\n      <origin xyz=\"{}\" rpy=\"0 0 0\"/>\n      <mass value=\"{}\"/>\n      <inertia ixx=\"{}\" ixy=\"{}\" ixz=\"{}\" iyy=\"{}\" iyz=\"{}\" izz=\"{}\"/>\n    </inertial>\n",
                triple(c),
                num(i.mass),
                num(t[0][0]),
                num(t[0][1]),
                num(t[0][2]),
                num(t[1][1]),
                num(t[1][2]),
                num(t[2][2])
            );
        }
        if let Some(file) = &l.visual {
            s += &format!(
                "    <visual>\n      {}\n      <geometry><mesh filename=\"{prefix}{}\"/></geometry>\n",
                origin_xml(&l.mesh_origin),
                attr(file)
            );
            if let Some([r, g, b, a]) = l.color {
                s += &format!(
                    "      <material name=\"{}_color\"><color rgba=\"{} {} {} {}\"/></material>\n",
                    attr(&l.name),
                    num(r as f64),
                    num(g as f64),
                    num(b as f64),
                    num(a as f64)
                );
            }
            s += "    </visual>\n";
        }
        // A decal's mesh carries its own textured material.
        for file in &l.decals {
            s += &format!(
                "    <visual>\n      {}\n      <geometry><mesh filename=\"{prefix}{}\"/></geometry>\n    </visual>\n",
                origin_xml(&l.mesh_origin),
                attr(file)
            );
        }
        for g in &l.collision {
            let (origin, geometry) = match g {
                CollisionGeom::Mesh { file, origin } => (origin, format!("<mesh filename=\"{prefix}{}\"/>", attr(file))),
                CollisionGeom::Box { origin, size } => (origin, format!("<box size=\"{}\"/>", triple(*size * 1e-3))),
                CollisionGeom::Cylinder { origin, radius, length } => {
                    (origin, format!("<cylinder radius=\"{}\" length=\"{}\"/>", num(radius * 1e-3), num(length * 1e-3)))
                }
                CollisionGeom::Sphere { origin, radius } => (origin, format!("<sphere radius=\"{}\"/>", num(radius * 1e-3))),
            };
            s += &format!("    <collision>\n      {}\n      <geometry>{geometry}</geometry>\n    </collision>\n", origin_xml(origin));
        }
        s += "  </link>\n";
    }
    for j in &model.joints {
        let (Some(parent), Some(child)) = (model.links.get(j.parent), model.links.get(j.child)) else { continue };
        let kind = match (j.step, j.limit) {
            (Step::Fixed, _) => "fixed",
            (Step::Revolute, None) => "continuous",
            (Step::Revolute, Some(_)) => "revolute",
            (Step::Prismatic, _) => "prismatic",
        };
        s += &format!("  <joint name=\"{}\" type=\"{kind}\">\n", attr(&j.name));
        s += &format!("    <parent link=\"{}\"/>\n    <child link=\"{}\"/>\n    {}\n", attr(&parent.name), attr(&child.name), origin_xml(&j.origin));
        if j.step != Step::Fixed {
            s += &format!("    <axis xyz=\"{}\"/>\n", triple(j.axis));
            let scale = if j.step == Step::Prismatic { 1e-3 } else { 1.0 };
            let effort = j.dynamics.effort.unwrap_or(fallback_effort);
            let velocity = j.dynamics.velocity.unwrap_or(fallback_velocity);
            match j.limit {
                Some((lo, hi)) => {
                    s += &format!(
                        "    <limit lower=\"{}\" upper=\"{}\" effort=\"{}\" velocity=\"{}\"/>\n",
                        num(lo * scale),
                        num(hi * scale),
                        num(effort),
                        num(velocity)
                    );
                }
                None => s += &format!("    <limit effort=\"{}\" velocity=\"{}\"/>\n", num(effort), num(velocity)),
            }
            if let Some(driver) = j.mimic.and_then(|m| Some((model.joints.get(m.joint)?, m))) {
                s += &format!(
                    "    <mimic joint=\"{}\" multiplier=\"{}\" offset=\"{}\"/>\n",
                    attr(&driver.0.name),
                    num(driver.1.multiplier),
                    num(driver.1.offset)
                );
            }
            if j.dynamics.damping.is_some() || j.dynamics.friction.is_some() {
                s += "    <dynamics";
                if let Some(x) = j.dynamics.damping {
                    s += &format!(" damping=\"{}\"", num(x));
                }
                if let Some(x) = j.dynamics.friction {
                    s += &format!(" friction=\"{}\"", num(x));
                }
                s += "/>\n";
            }
        }
        s += "  </joint>\n";
    }
    s += "</robot>\n";
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::f64::consts::FRAC_PI_2;

    use quick_xml::events::Event;

    /// Rotations that stress the decomposition: general ones, gimbal lock (pitch ±90°, which a
    /// hinge whose axis lies along x gives) and next to it.
    fn hard_rotations() -> Vec<Mat> {
        let r = |axis: Vec3, a: f64| rotation(axis.normalized().unwrap_or(Vec3::Z), a);
        let mut out = vec![r(Vec3::X, 0.3), r(Vec3::Y, -1.1), r(Vec3::Z, 2.5), r(Vec3::new(1.0, 2.0, 3.0), 0.7)];
        for pitch in [FRAC_PI_2, -FRAC_PI_2, FRAC_PI_2 - 1e-7, -FRAC_PI_2 + 1e-9] {
            for (yaw, roll) in [(0.0, 0.0), (0.7, 0.3), (-2.0, 1.4)] {
                out.push(mat_mul(&mat_mul(&r(Vec3::Z, yaw), &r(Vec3::Y, pitch)), &r(Vec3::X, roll)));
            }
        }
        out
    }

    /// The frame an `<origin xyz rpy>` stands for (xyz in m, the frame in mm).
    fn compose(xyz: Vec3, rpy: Vec3) -> Mat {
        mat_mul(&mat_mul(&mat_mul(&translation(xyz * 1e3), &rotation(Vec3::Z, rpy.z)), &rotation(Vec3::Y, rpy.y)), &rotation(Vec3::X, rpy.x))
    }

    fn close(a: &Mat, b: &Mat) -> bool {
        a.iter().flatten().zip(b.iter().flatten()).all(|(x, y)| (x - y).abs() < 1e-9)
    }

    #[test]
    fn rpy_round_trips_a_rotation() {
        for (k, mut m) in hard_rotations().into_iter().enumerate() {
            m[3] = [10.0, -20.0, 30.0, 1.0];
            let (xyz, rpy) = xyz_rpy(&m);
            assert!(close(&compose(xyz, rpy), &m), "{k}: {rpy:?}");
        }
    }

    /// Every `<origin>` in the file parses back to the model's frame, so the forward kinematics
    /// the engine tests check on [`UrdfModel`] are the ones a URDF reader gets.
    #[test]
    fn written_origins_parse_back_to_the_model() {
        let link = |name: String, mesh_origin: Mat| Link {
            name,
            path: Vec::new(),
            mesh_origin,
            visual: Some("m.stl".into()),
            collision: vec![CollisionGeom::Mesh { file: "m.stl".into(), origin: mesh_origin }],
            color: None,
            inertial: None,
            decals: Vec::new(),
        };
        let mut model = UrdfModel { links: vec![link("base_link".into(), IDENTITY)], joints: Vec::new() };
        for (k, mut m) in hard_rotations().into_iter().enumerate() {
            m[3] = [k as f64, 2.0, -3.5, 1.0];
            model.links.push(link(format!("l{k}"), m));
            let step = if k % 2 == 0 { Step::Revolute } else { Step::Prismatic };
            model.joints.push(UrdfJoint {
                name: format!("j{k}"),
                parent: 0,
                child: k + 1,
                origin: m,
                step,
                axis: -Vec3::Y,
                limit: Some((-1.0, 2.0)),
                source: None,
                dynamics: JointDynamics::default(),
                mimic: None,
            });
        }
        let xml = write_xml(&model, "r", &UrdfOptions::default());
        let mut reader = quick_xml::Reader::from_str(&xml);
        let mut origins = Vec::new();
        loop {
            match reader.read_event() {
                Ok(Event::Empty(e)) if e.local_name().as_ref() == b"origin" => {
                    let triple = |key: &[u8]| -> Vec3 {
                        let v: Vec<f64> = e
                            .attributes()
                            .flatten()
                            .find(|a| a.key.local_name().as_ref() == key)
                            .map(|a| String::from_utf8_lossy(&a.value).split_whitespace().filter_map(|x| x.parse().ok()).collect())
                            .unwrap_or_default();
                        Vec3::new(
                            v.first().copied().unwrap_or(f64::NAN),
                            v.get(1).copied().unwrap_or(f64::NAN),
                            v.get(2).copied().unwrap_or(f64::NAN),
                        )
                    };
                    origins.push(compose(triple(b"xyz"), triple(b"rpy")));
                }
                Ok(Event::Eof) => break,
                Err(e) => panic!("{e}"),
                _ => {}
            }
        }
        // Each link writes its visual's and collision's origin, then each joint its own.
        let want: Vec<Mat> = model.links.iter().flat_map(|l| [l.mesh_origin, l.mesh_origin]).chain(model.joints.iter().map(|j| j.origin)).collect();
        assert_eq!(origins.len(), want.len());
        for (k, (got, want)) in origins.iter().zip(&want).enumerate() {
            assert!(close(got, want), "origin {k}: {got:?} vs {want:?}");
        }
    }

    /// XML cannot hold a control character, escaped or not: the prefix is refused here, for
    /// every caller.
    #[test]
    fn a_mesh_prefix_xml_cannot_hold_is_refused() {
        let doc = Document::new("t");
        let st = ModelState::default();
        for (prefix, why) in [("a\u{1}b".to_string(), "character"), ("a".repeat(5000), "longer than")] {
            let options = UrdfOptions { mesh_prefix: prefix, ..UrdfOptions::default() };
            let e = urdf(&doc, &st, "t", &options).err().map(|e| e.to_string()).unwrap_or_default();
            assert!(e.contains("mesh_prefix") && e.contains(why), "{e}");
        }
        assert!(urdf(&doc, &st, "t", &UrdfOptions { mesh_prefix: "package://r/m/".into(), ..UrdfOptions::default() }).is_ok());
    }

    /// A PNG header of `color_type` (6: RGBA, 2: RGB): what [`image_kind`] reads.
    fn png_header(color_type: u8) -> Vec<u8> {
        let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        b.extend(4u32.to_be_bytes());
        b.extend(2u32.to_be_bytes());
        b.extend([8, color_type, 0, 0, 0]);
        b
    }

    /// A decal of the root component becomes an image file and a COLLADA mesh beside the URDF,
    /// and a second visual of `base_link` naming the mesh. The mesh holds the quad on both sides
    /// in metres, lifted off the face along its normal, with texture coordinates on its corners
    /// and the image as its material's texture.
    #[test]
    fn a_decal_is_a_textured_collada_visual_with_its_image_beside_it() {
        let doc = Document::new("t");
        let st = ModelState::default();
        // 40 x 20 mm on the plane z = 10, its normal +z.
        let corners = [Vec3::new(0.0, 0.0, 10.0), Vec3::new(40.0, 0.0, 10.0), Vec3::new(40.0, 20.0, 10.0), Vec3::new(0.0, 20.0, 10.0)];
        let decal = UrdfDecal { name: "Logo 1".into(), component: 0, corners, image: png_header(6) };
        let options = UrdfOptions { mesh_prefix: "package://r/meshes/".into(), decals: vec![decal.clone()], ..UrdfOptions::default() };
        let pkg = urdf(&doc, &st, "robot", &options).unwrap();
        let names: Vec<&str> = pkg.meshes.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["robot-base-Logo_1.png", "robot-base-Logo_1.dae"]);
        assert_eq!(pkg.meshes[0].1, png_header(6), "the image is written as it is");
        assert_eq!(pkg.model.links[0].decals, ["robot-base-Logo_1.dae"]);
        assert!(pkg.xml.contains("<geometry><mesh filename=\"package://r/meshes/robot-base-Logo_1.dae\"/></geometry>"), "{}", pkg.xml);

        let dae = String::from_utf8(pkg.meshes[1].1.clone()).unwrap();
        // Well formed, and every element the textured material needs is there.
        let mut reader = quick_xml::Reader::from_str(&dae);
        let mut elements = Vec::new();
        let mut texts = Vec::new();
        loop {
            match reader.read_event() {
                Ok(Event::Start(e) | Event::Empty(e)) => elements.push(String::from_utf8_lossy(e.local_name().as_ref()).to_string()),
                Ok(Event::Text(t)) => texts.push(String::from_utf8_lossy(&t).trim().to_string()),
                Ok(Event::Eof) => break,
                Err(e) => panic!("{e}"),
                _ => {}
            }
        }
        for element in ["init_from", "sampler2D", "texture", "triangles", "bind_vertex_input", "instance_visual_scene"] {
            assert!(elements.iter().any(|e| e == element), "no <{element}>");
        }
        // Opaque even for an RGBA image: a reader that takes `transparency` 1 for clear drew none.
        assert!(!elements.iter().any(|e| e.starts_with("transparen")), "{elements:?}");
        assert!(texts.iter().any(|t| t == "robot-base-Logo_1.png"), "the image is named beside the mesh");
        assert!(texts.iter().any(|t| t == "0 0 1 0 1 1 0 1"), "texture coordinates on the corners");
        // Front at z = 10.2 mm, back at 9.8 mm, in metres.
        let positions: Vec<f64> = texts
            .iter()
            .find(|t| t.split_whitespace().count() == 24)
            .map(|t| t.split_whitespace().filter_map(|x| x.parse().ok()).collect())
            .unwrap_or_default();
        assert_eq!(positions.len(), 24);
        let z: Vec<f64> = positions.chunks(3).map(|p| p[2]).collect();
        assert!(z[..4].iter().all(|z| (z - 0.0102).abs() < 1e-12) && z[4..].iter().all(|z| (z - 0.0098).abs() < 1e-12), "{z:?}");
        assert!((positions[3] - 0.04).abs() < 1e-12, "bottom-right at x = 40 mm");

        // An image neither PNG nor JPEG, or corners on one line, are left out with a warning.
        assert_eq!(image_kind(&png_header(2)), Some("png"));
        assert_eq!(image_kind(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("jpg"));
        let line = [corners[0], corners[1], corners[1] * 2.0, corners[0]];
        let bad = [UrdfDecal { image: b"GIF89a".to_vec(), ..decal.clone() }, UrdfDecal { corners: line, ..decal.clone() }];
        let pkg = urdf(&doc, &st, "robot", &UrdfOptions { decals: bad.to_vec(), ..UrdfOptions::default() }).unwrap();
        assert!(pkg.meshes.is_empty() && pkg.model.links[0].decals.is_empty());
        assert_eq!(pkg.warnings.iter().filter(|w| w.starts_with("decal `Logo 1`")).count(), 2, "{:?}", pkg.warnings);
        // A decal of a component placed nowhere says so.
        let pkg = urdf(&doc, &st, "robot", &UrdfOptions { decals: vec![UrdfDecal { component: 7, ..decal }], ..UrdfOptions::default() }).unwrap();
        assert!(pkg.warnings.iter().any(|w| w.contains("placed nowhere")), "{:?}", pkg.warnings);
    }

    /// `base_link` and a part with token mass on a joint of the given step.
    fn token_part(step: Step, path: Vec<u64>) -> UrdfModel {
        let link = |name: &str, path: Vec<u64>| Link {
            name: name.into(),
            path,
            mesh_origin: IDENTITY,
            visual: None,
            collision: Vec::new(),
            color: None,
            inertial: Some(token()),
            decals: Vec::new(),
        };
        let joint = UrdfJoint {
            name: "j".into(),
            parent: 0,
            child: 1,
            origin: IDENTITY,
            step,
            axis: Vec3::Z,
            limit: None,
            source: None,
            dynamics: JointDynamics::default(),
            mimic: None,
        };
        UrdfModel { links: vec![link("base_link", Vec::new()), link("Sheet", path)], joints: vec![joint] }
    }

    #[test]
    fn a_moving_link_with_token_mass_warns() {
        let mut warnings = Vec::new();
        plausibility(&token_part(Step::Revolute, vec![1]), &mut warnings);
        assert!(warnings.iter().any(|w| w.contains("Sheet") && w.contains("no mass")), "{warnings:?}");
    }

    #[test]
    fn a_fixed_or_in_between_link_with_token_mass_does_not_warn() {
        let mut warnings = Vec::new();
        plausibility(&token_part(Step::Fixed, vec![1]), &mut warnings);
        plausibility(&token_part(Step::Revolute, Vec::new()), &mut warnings);
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn a_moving_group_with_a_massive_fixed_child_does_not_warn() {
        let mut model = token_part(Step::Revolute, vec![1]);
        let child = Link {
            name: "Motor".into(),
            path: vec![1, 2],
            inertial: Some(Inertial { mass: 1.0, com: Vec3::ZERO, inertia: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] }),
            ..model.links[1].clone()
        };
        model.links.push(child);
        model.joints.push(UrdfJoint { name: "f".into(), parent: 1, child: 2, step: Step::Fixed, ..model.joints[0].clone() });
        let mut warnings = Vec::new();
        plausibility(&model, &mut warnings);
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn a_large_collision_mesh_warns_naming_the_link() {
        assert!(large_collision(COLLISION_TRIANGLE_WARNING, "Arm").is_none());
        assert!(large_collision(COLLISION_TRIANGLE_WARNING + 1, "Arm").is_some_and(|w| w.contains("Arm") && w.contains("triangles")));
    }

    #[test]
    fn numbers_are_short_and_exact() {
        assert_eq!(num(0.01), "0.01");
        assert_eq!(num(-1000.0), "-1000");
        assert_eq!(num(2.1500000000000004e-8), "2.1500000000000004e-8");
        assert_eq!(num(-8.881784197001253e-19), "-8.881784197001253e-19");
        assert_eq!(num(-0.0), "0");
        assert_eq!(num(f64::NAN), "0");
        for x in [0.01, 1e-3, 9.99e-4, 123456.789, 3.0e12, -2.5e-7] {
            assert_eq!(num(x).parse::<f64>().ok(), Some(x), "{x}");
        }
    }

    #[test]
    fn names_are_unique_and_sanitised() {
        let mut n = Names::default();
        assert_eq!(n.take("base_link"), "base_link");
        assert_eq!(n.take("Leaf A:1"), "Leaf_A_1");
        assert_eq!(n.take("Leaf_A_1"), "Leaf_A_1_2");
        assert_eq!(n.take(""), "part");
        // File systems that ignore case would make these one file.
        assert_eq!(n.file("t-base"), "t-base.stl");
        assert_eq!(n.file("t-Base"), "t-Base_2.stl");
        // Parts named in another script keep distinct mesh files (#20409); link names stay ASCII.
        assert_eq!(n.file("demo-红块"), "demo-红块.stl");
        assert_eq!(n.file("demo-蓝块"), "demo-蓝块.stl");
        assert_eq!(n.file("Ärm"), "Ärm.stl");
        assert_eq!(n.file("ärm"), "ärm_2.stl", "case is folded beyond ASCII too");
        assert_eq!(n.take("红块"), "__");
        // One name in its composed and decomposed forms is one file; a combining accent is kept.
        assert_eq!(n.file("café"), "café.stl");
        assert_eq!(n.file("cafe\u{301}"), "café_2.stl");
        assert_eq!(n.file("\u{1100}\u{1161}"), "\u{ac00}.stl");
        assert_eq!(n.file("\u{ac00}"), "\u{ac00}_2.stl");
        // A long name is cut on a character, leaving room for the suffix and extension.
        let long = n.file(&"块".repeat(100));
        assert!(long.len() <= 255 && long.ends_with(".stl") && long.starts_with("块"), "{long}");
    }

    #[test]
    fn repeated_file_names_resume_at_the_next_suffix() {
        let mut n = Names::default();
        assert_eq!(n.file_with("Logo_3", "PNG"), "Logo_3.PNG");
        assert_eq!(n.file_with("Logo", "png"), "Logo.png");
        assert_eq!(n.file_with("logo", "PNG"), "logo_2.PNG");
        assert_eq!(n.file_with("LOGO", "png"), "LOGO_4.png");
        assert_eq!(n.next.get("logo.png"), Some(&5));
        assert_eq!(n.file_with("Logo", "dae"), "Logo.dae");
        assert_eq!(n.file_with("Logo", "dae"), "Logo_2.dae");
        assert_eq!(n.next.get("logo.dae"), Some(&3));
        for k in 5..1005 {
            assert_eq!(n.file_with("Logo", "png"), format!("Logo_{k}.png"));
        }
        assert_eq!(n.next.get("logo.png"), Some(&1005));
        assert_eq!(n.file_with("logo_1004", "PNG"), "logo_1004_2.PNG");
        assert_eq!(n.file_with("café", "png"), "café.png");
        assert_eq!(n.file_with("café", "PNG"), "café_2.PNG");
    }

    #[test]
    fn many_joints_with_one_name_take_one_step_each() {
        // A rigid group's joints can sanitise to one name (`part-a:1`, `part a:1`); each picks
        // up the next suffix instead of trying every taken one again from `_2`.
        let mut n = Names::default();
        assert_eq!(n.take("Joint_3"), "Joint_3");
        assert_eq!(n.take("Joint"), "Joint");
        assert_eq!(n.take("Joint"), "Joint_2");
        assert_eq!(n.take("Joint"), "Joint_4", "a suffix already taken is skipped");
        for _ in 0..20_000 {
            n.take("part-a:1");
        }
        assert_eq!(n.next.get("part_a_1"), Some(&20_001));
        assert_eq!(n.take("part a:1"), "part_a_1_20001");
        assert_eq!(n.take("part_a_1_20001"), "part_a_1_20001_2");
    }

    /// A component whose placements do not all fit under the cap is left out whole (its bodies
    /// stay on its welded link), and a smaller one after it may still fit.
    #[test]
    fn placements_are_reserved_whole_components_at_a_time() {
        let counts = [(1, 3), (2, 5), (3, 2), (4, 0)];
        assert_eq!(within_cap(&counts, 0, 100), [true, true, true, true]);
        assert_eq!(within_cap(&counts, 0, 5), [true, false, true, true], "3, then 5 more is past 5, then 2 fits");
        assert_eq!(within_cap(&counts, 4, 5), [false, false, false, true], "one is free, and a component with no placement costs none");
        assert_eq!(within_cap(&counts, 0, 0), [false, false, false, true]);
        assert_eq!(within_cap(&[(1, usize::MAX)], 1, usize::MAX - 1), [false], "no overflow");
        // A joint's id under a scope is that scope's: scope 0 keeps ids as they are.
        assert_eq!(scoped(0, 7), 7);
        assert_ne!(scoped(1, 7), scoped(2, 7));
    }

    #[test]
    fn decal_visuals_across_links_are_bounded() {
        let mut doc = Document::new("t");
        let comp = doc.add_component(Some("Part"), 0).unwrap();
        for k in 2..=400u64 {
            doc.occurrences.push(Occurrence {
                id: 100 + k,
                component: comp,
                parent: 0,
                name: format!("Part:{k}"),
                transform: IDENTITY,
                base_transform: None,
                grounded: false,
                bom_type: None,
                expressed_moves: Vec::new(),
            });
        }
        let corners = [Vec3::new(0.0, 0.0, 10.0), Vec3::new(40.0, 0.0, 10.0), Vec3::new(40.0, 20.0, 10.0), Vec3::new(0.0, 20.0, 10.0)];
        let image = png_header(6);
        let decals: Vec<UrdfDecal> = (0..251).map(|i| UrdfDecal { name: format!("D{i}"), component: comp, corners, image: image.clone() }).collect();
        let st = ModelState::default();
        assert!(urdf(&doc, &st, "robot", &UrdfOptions { decals: decals[..250].to_vec(), ..UrdfOptions::default() }).is_ok());
        match urdf(&doc, &st, "robot", &UrdfOptions { decals, ..UrdfOptions::default() }) {
            Err(IoError::Invalid(m)) => assert!(m.contains("decal"), "{m}"),
            other => panic!("expected a decal limit error, got {other:?}"),
        }
    }

    #[test]
    fn occurrences_with_missing_parent_do_not_turn_placement_quadratic() {
        let mut doc = Document::new("t");
        let comp = doc.add_component(Some("Part"), 0).unwrap();
        doc.occurrences.clear();
        for i in 1..=5_000u64 {
            doc.occurrences.push(Occurrence {
                id: i,
                component: comp,
                parent: 999_999,
                name: format!("Part:{i}"),
                transform: IDENTITY,
                base_transform: None,
                grounded: false,
                bom_type: None,
                expressed_moves: Vec::new(),
            });
        }
        let pkg = urdf(&doc, &ModelState::default(), "robot", &UrdfOptions::default()).unwrap();
        assert_eq!(pkg.model.links.len(), 5_001);
    }

    #[test]
    fn zero_facet_f32_mesh_is_omitted_from_urdf_visual_and_collision() {
        let base = Vec3::new(1e6, 1e6, 1e6);
        let tiny_pos = [base, base + Vec3::new(0.01, 0.0, 0.0), base + Vec3::new(0.0, 0.01, 0.0), base + Vec3::new(0.0, 0.0, 0.01)];
        let mut obj_tet = String::new();
        for p in tiny_pos {
            obj_tet += &format!("v {} {} {}\n", p.x, p.y, p.z);
        }
        for t in [[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]] {
            obj_tet += &format!("f {} {} {}\n", t[0] + 1, t[1] + 1, t[2] + 1);
        }
        let imp = crate::mesh_import_feature(obj_tet.as_bytes(), "tiny.obj").unwrap();
        let mut doc = Document::new("t");
        let id = doc.add_feature(imp.kind, Some(&imp.name)).unwrap();
        let mut model = solidcraft_doc::Model::new();
        model.evaluate(&doc);
        assert!(model.result(id).unwrap().error.is_none());
        let world = model.state();
        let body_name = world.bodies[0].name.clone();

        let pkg = urdf(&doc, &world, "robot", &UrdfOptions::default()).unwrap();
        assert!(pkg.meshes.is_empty(), "{:?}", pkg.meshes.iter().map(|(f, _)| f).collect::<Vec<_>>());
        assert!(pkg.model.links.iter().all(|l| l.visual.is_none() && l.collision.is_empty()));
        assert!(pkg.warnings.iter().any(|w| w.contains("32-bit float precision")), "{:?}", pkg.warnings);

        // Fitted primitive collision and inertia remain independent of serialized STL collapse.
        doc.collision_shapes.insert(body_name, CollisionShape::Box);
        let pkg_box = urdf(&doc, &world, "robot", &UrdfOptions::default()).unwrap();
        assert!(pkg_box.meshes.is_empty());
        assert!(matches!(pkg_box.model.links[0].collision.as_slice(), [CollisionGeom::Box { .. }]));
    }
}
