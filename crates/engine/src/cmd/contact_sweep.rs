//! Bounded, chronological checks of a joint trajectory. The motion is sampled, so this is not
//! continuous collision detection. A joint drive decides on the exact bodies whether they pass
//! into each other at a sample ([`ContactGeometry::overlaps`]) and closes in on where they first
//! touch through placements known to be clear ([`ContactGeometry::gap`]), flat parts such as plates
//! and pins on their outlines, and other parts of planes, cylinders, cones, spheres and tori on their
//! faces ([`solidcraft_feature_contact`]). Interference depth reads the exact bodies. Gap queries use
//! the contact triangles if the solid search runs out of work.
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::body_values::{BodyGap, Penetration};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, OnceLock};

use solidcraft_doc::joints::{self, Joint, JointKind};
use solidcraft_doc::{Document, IDENTITY, Mat, ModelState, apply_point, mat_inverse, mat_mul, occurrence_mirror};
use solidcraft_feature_contact::{Curved, CurvedContact, Directions, FlatPair, MetLayers, Part, curved};
use solidcraft_geom::{Aabb3, Bvh, Mesh};
use solidcraft_kernel::api::record::Vec3;

use crate::params::bad;
use crate::{Result, Session};

pub(super) const MAX_SAMPLES: usize = 4096;
const MAX_PLACEMENTS: usize = 4096;
const MAX_BODIES: usize = 256;
const MAX_TRIANGLES: usize = 50_000;
const MAX_WORK: usize = 50_000_000;
/// Give each pair at a placement a short solid search. Keep this allowance
/// separate from the triangle work so it cannot use up main's sweep budget.
/// The existing cylinder, bore and box queries use up to about 1,100 polls in
/// the regression cases. Leave room for placement and trim work.
const SOLID_GAP_POLLS: usize = 1_536;
/// Bound the sum of those searches across the sweep, independently of mesh work.
const SWEEP_SOLID_GAP_POLLS: usize = 256 * 1024;
/// Most exact intersections one joint drive works out: one per pair of bodies whose exact boxes
/// meet, at each sample and bisection step.
pub(super) const MAX_INTERSECTIONS: usize = 2048;
/// Most pairs of outline segments one joint drive compares; flat parts past it are intersected as the
/// others are.
const MAX_COMPARED: usize = 500_000_000;
/// Most checks of curved parts on their faces one joint drive makes (each bounded in its own steps);
/// pairs past it are intersected as the others are.
const MAX_CURVED: usize = 16_384;
/// Most searches of one pair on its curved faces that may run out of steps in one drive, the one to tell
/// whether it overlaps included; closing in then leaves the pair to rest where it is.
const MAX_CUT_SHORT: usize = 4;

/// What [`ContactGeometry::samples_within`] reads of the design a drive ends at
/// ([`ContactGeometry::drive_end`]).
pub(super) struct DriveEnd {
    /// The joints' values at the start it was read against: they say whose pivots were read.
    from: BTreeMap<u64, Vec<f64>>,
    /// The joints' values.
    values: BTreeMap<u64, Vec<f64>>,
    /// The pivots of each joint the drive turns on its two parts, by its place among the design's
    /// joints, up to the first whose frames could not be read.
    pivots: Vec<(usize, Result<[Vec3; 2]>)>,
    /// Where each body stands, up to the first whose frame could not be read.
    frames: Vec<Result<Mat>>,
    /// The occurrences placed after another one, each with that one ([`followed`]).
    follows: BTreeMap<u64, u64>,
    /// Those of them a body goes with, one after another.
    followed: BTreeMap<u64, Followed>,
}

/// How a move takes the joints from its start to its end, as [`ContactGeometry::samples_within`] reads it.
struct JointsMove {
    /// How far they slide, together.
    linear: f64,
    /// How far they turn, together.
    angular: f64,
    /// How far the one that turns least does; infinite where none turns.
    least: f64,
    /// Where those that turn have their origins, at the start and at the end.
    pivots: Vec<Vec3>,
    /// Those with another value at the end.
    changed: BTreeSet<u64>,
}

/// The joints' values a drive starting from `s` reads to read its end ([`ContactGeometry::drive_end`]).
pub(super) fn start_values(s: &Session) -> BTreeMap<u64, Vec<f64>> {
    joints::joint_values(&s.doc.active_assembly().assembly)
}

/// Whether `a` and `b` hold the same joints' values, to the last bit.
fn same_values(a: &BTreeMap<u64, Vec<f64>>, b: &BTreeMap<u64, Vec<f64>>) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|((i, p), (j, q))| i == j && p.len() == q.len() && p.iter().zip(q).all(|(x, y)| x.to_bits() == y.to_bits()))
}

#[cfg(test)]
thread_local! {
    /// Off, [`ContactGeometry::samples_to`] takes no end as covering its start, so that a drive reads its
    /// end again: the tests compare that with the kept end.
    pub(super) static END_KEPT_COVERS: Cell<bool> = const { Cell::new(true) };
    /// The drives that read their end again since the last take.
    pub(super) static ENDS_READ_AGAIN: Cell<usize> = const { Cell::new(0) };
}

/// How far value `index` of joint `id` moves from `a` to `b` (a value left out is 0).
fn moved(a: &BTreeMap<u64, Vec<f64>>, b: &BTreeMap<u64, Vec<f64>>, id: u64, index: usize) -> f64 {
    (a.get(&id).and_then(|q| q.get(index)).copied().unwrap_or(0.0) - b.get(&id).and_then(|q| q.get(index)).copied().unwrap_or(0.0)).abs()
}

fn limit(message: &str) -> crate::EngineError {
    bad("contact.sweep", message)
}

const OUT_OF_SAMPLES: &str = "motion exceeds contact sweep sampling budget; drive the joint in smaller increments";
const OUT_OF_TRANSFORMS: &str = "motion exceeds contact sweep transform budget; simplify the contact set or use smaller increments";
const OUT_OF_INTERSECTIONS: &str = "motion exceeds contact sweep intersection budget; simplify the contact set or use smaller increments";
/// The drive's cap on exact intersections ran out, or one failed: what [`ran_out`] names `intersections`.
pub(super) fn out_of_intersections() -> crate::EngineError {
    limit(OUT_OF_INTERSECTIONS)
}
const OUT_OF_COLLISION_WORK: &str = "motion exceeds contact sweep collision budget; simplify the contact set or use smaller increments";
const OUT_OF_GAP_WORK: &str = "gaps exceed the work budget; check fewer parts or leave out report_gaps";
/// A drive whose closed loops took more work to follow than one solve may spend (the budget grows
/// with how far the driven values travel, up to a cap): the loops were not followed to the end.
pub(super) const OUT_OF_LOOP_WORK: &str = "motion exceeds the loop solver's work budget; drive the joint in smaller increments";

/// The most the joints of a design may turn in one stretch of a drive between two positions checked (the
/// sum of how far each angle value goes): a full turn ends where it starts, and over a turn this size a
/// path is its chord to a thousandth.
pub(super) const STRETCH_TURN: f64 = 10.0 * std::f64::consts::PI / 180.0;

/// The error of a drive that needs more positions checked than the budgets allow: of samples where
/// `allowed` is [`MAX_SAMPLES`], else of transforms.
pub(super) fn over_budget(allowed: usize) -> crate::EngineError {
    limit(if allowed < MAX_SAMPLES { OUT_OF_TRANSFORMS } else { OUT_OF_SAMPLES })
}

/// Which work cap an error is, for the checks that stop there with what they found instead of
/// failing (#5963): `samples`, `intersections` or `work`; `None`: another error.
pub(super) fn ran_out(e: &crate::EngineError) -> Option<&'static str> {
    let crate::EngineError::BadParams { msg, .. } = e else { return None };
    // A command's own wrapping may add to the message.
    [
        (OUT_OF_SAMPLES, "samples"),
        (OUT_OF_TRANSFORMS, "work"),
        (OUT_OF_INTERSECTIONS, "intersections"),
        (OUT_OF_COLLISION_WORK, "work"),
        (OUT_OF_GAP_WORK, "work"),
        (OUT_OF_LOOP_WORK, "work"),
    ]
    .into_iter()
    .find(|(m, _)| msg.starts_with(m))
    .map(|(_, budget)| budget)
}

#[derive(Clone)]
struct CachedBody {
    name: String,
    path: Vec<u64>,
    offset: Mat,
    /// The body itself, for the exact checks, and its exact box in its own frame.
    body: solidcraft_kernel::Body,
    exact_box: Aabb3,
    mesh: Arc<Mesh>,
    size: f64,
    /// How far its mesh may stray from its faces: 0 when every face is flat (the mesh is the
    /// shape), else the chord tolerance it was tessellated to.
    chord: f64,
    outlines: Outlines,
    curved: CurvedPart,
    /// What it is round about, read when first asked for.
    round: Arc<OnceLock<Option<Round>>>,
}

/// What a body is round about, in its own frame: turning it about that leaves the space it fills as
/// it was.
#[derive(Clone, Copy)]
enum Round {
    /// A whole solid of revolution: a point on its axis and the axis's unit direction.
    Axis([f64; 3], [f64; 3]),
    /// A ball: its centre, and so every line through it.
    Centre([f64; 3]),
}

/// Most faces read to find what a body is round about.
const MAX_AXIS_FACES: usize = 4096;

impl CachedBody {
    /// The body with the directions it may be a flat part along, its outline along each read when a pair
    /// first needs it.
    fn part(&self) -> Part<'_> {
        let part = Part { body: &self.body, directions: self.outlines.get_or_init(|| Directions::of(&self.body)) };
        #[cfg(test)]
        if counts::every_direction() {
            part.outlines().count();
        }
        part
    }

    fn curved(&self) -> Option<&Curved> {
        self.curved.get_or_init(|| curved(&self.body)).as_ref()
    }

    /// What it is round about: its axis of revolution ([`solidcraft_kernel::revolution_axis`]), given by
    /// its point nearest the body, or its centre when it is a ball. `None` for any other body, a half
    /// cylinder or a cam among them.
    fn round(&self) -> Option<Round> {
        *self.round.get_or_init(|| {
            let faces = self.body.face_count();
            if faces == 0 || faces > MAX_AXIS_FACES {
                return None;
            }
            if let Some((on, dir)) = solidcraft_kernel::revolution_axis(&self.body).ok().flatten() {
                // A cone's axis comes with its apex, which can lie far off the body: how far the
                // axis moved is told where the body is.
                let (low, high) = (self.exact_box.min, self.exact_box.max);
                let [_, on, _] = cad_geom::affine::line_covering_box(on, dir, [low.x, low.y, low.z], [high.x, high.y, high.z])?;
                return Some(Round::Axis(on, dir));
            }
            // A closed body whose one face is on a sphere is the whole ball.
            match solidcraft_kernel::face_surface(&self.body, 0) {
                Some(solidcraft_kernel::FaceSurface::Sphere { center, .. }) if faces == 1 && !self.body.is_surface() => {
                    Some(Round::Centre([center.x, center.y, center.z]))
                }
                _ => None,
            }
        })
    }
}

/// A body's outlines as a flat part (none when it is not flat), its directions looked for when first asked
/// for, and its outline along each read when a pair first needs it.
type Outlines = Arc<OnceLock<Directions>>;

/// A body read as a curved part (`None` when it cannot be), read the first time a pair that is not flat
/// along one direction asks for it.
type CurvedPart = Arc<OnceLock<Option<Curved>>>;

/// Bodies [`ContactMeshes`] keeps; it starts over when full.
const MAX_CACHED_MESHES: usize = 4 * MAX_BODIES;

/// A body's contact mesh, what is measured on it, its exact box, its outlines and its curved faces, made
/// once per body content.
#[derive(Clone)]
pub(crate) struct ContactMesh {
    mesh: Arc<Mesh>,
    chord: f64,
    /// Its thinnest width across its facet directions (the sweep's step is a quarter of it).
    thickness: f64,
    /// Its exact box in its own frame. Each drive of a drag asked every body for it again.
    exact_box: Aabb3,
    outlines: Outlines,
    curved: CurvedPart,
}

/// Contact meshes by the body's geometry ([`solidcraft_doc::ModelBody::geometry_key`]), shared
/// by a session and its scratch copies: driving a joint again meshes no body that did not change.
/// Everything in an entry is in the body's own frame and read from its geometry alone, which the key
/// stands for: where the body is placed, which contact sets it is in, and whether they are on, play no
/// part. A body whose geometry changes has another key and is read anew; one without a key is read on
/// every drive.
#[derive(Default)]
pub(crate) struct ContactMeshes(HashMap<u64, ContactMesh>);

/// Most members listed in a "too many bodies" refusal; any further ones are summarised.
const MAX_COUNTED_MEMBERS: usize = 5;

/// The callers of shared body setup give its refusals different command contexts and advice.
#[derive(Clone, Copy)]
enum BodySetup {
    Sweep,
    Route,
}

impl BodySetup {
    fn refused(self, sweep: &str, route: &str) -> crate::EngineError {
        match self {
            Self::Sweep => limit(sweep),
            Self::Route => bad("route.check", route),
        }
    }

    fn too_many_bodies(self, total: usize, mut counts: Vec<(String, usize)>) -> crate::EngineError {
        let prefix = match self {
            Self::Sweep => "too many bodies for a contact sweep",
            Self::Route => "too many bodies for a route check",
        };
        counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let msg = if counts.is_empty() {
            format!("{prefix}: {total}, at most {MAX_BODIES}")
        } else {
            let mut parts: Vec<String> = counts.iter().take(MAX_COUNTED_MEMBERS).map(|(name, n)| format!("{name}: {n}")).collect();
            if counts.len() > MAX_COUNTED_MEMBERS {
                parts.push(format!("... (+{} more)", counts.len() - MAX_COUNTED_MEMBERS));
            }
            format!("{prefix}: {total} ({}), at most {MAX_BODIES}", parts.join(", "))
        };
        match self {
            Self::Sweep => limit(&msg),
            Self::Route => bad(
                "route.check",
                format!("{msg}, everything under the parts listed counted: list the parts near the cable, not the assemblies holding them"),
            ),
        }
    }

    fn mesh_refused(self, name: &str) -> crate::EngineError {
        match self {
            Self::Sweep => limit("contact sweep does not support mesh bodies; disable their contact set to move them"),
            Self::Route => bad(
                "route.check",
                format!("route check does not measure against mesh body `{name}`; remove the part that contains it from `against`"),
            ),
        }
    }
}

/// Most vertices plus four per triangle in one body's contact mesh.
const MAX_MESH_SIZE: usize = 200_000;

/// Words every refusal of a body too finely meshed to check starts its reason with, after the
/// body's name and place; the callers that add their own advice leave these alone, since the
/// message already says what to change on that body.
pub(super) const TOO_FINELY_MESHED: &str = "is too finely meshed for a ";

#[cfg(test)]
thread_local! {
    /// The triangle limit, lowered by tests to refuse a small body.
    static TRIANGLE_LIMIT: Cell<usize> = const { Cell::new(MAX_TRIANGLES) };
}

/// Lowers the triangle limit on this thread for `f`.
#[cfg(test)]
pub(super) fn with_triangle_limit<T>(limit: usize, f: impl FnOnce() -> T) -> T {
    let old = TRIANGLE_LIMIT.with(|l| l.replace(limit));
    let out = f();
    TRIANGLE_LIMIT.with(|l| l.set(old));
    out
}

fn triangle_limit() -> usize {
    #[cfg(test)]
    return TRIANGLE_LIMIT.with(Cell::get);
    #[cfg(not(test))]
    MAX_TRIANGLES
}

/// Most faces a too-finely-meshed refusal names.
const NAMED_FACES: usize = 3;

/// A body's contact mesh past the limits: its triangle and vertex counts, and its faces with
/// the most triangles (face index, triangles), most first.
struct MeshCounts {
    triangles: usize,
    vertices: usize,
    faces: Vec<(u32, usize)>,
}

/// Why body `name` (placed at `place`), meshed to `chord`, is too big to check, naming its
/// counts, the limits and the faces with the most triangles.
fn too_finely_meshed(setup: BodySetup, name: &str, place: &str, counts: &MeshCounts, chord: f64, limit: usize) -> crate::EngineError {
    let MeshCounts { triangles, vertices, faces } = counts;
    let size = vertices.saturating_add(triangles.saturating_mul(4));
    let faces = faces.iter().map(|(face, n)| format!("face {face}: {n}")).collect::<Vec<_>>().join(", ");
    let faces = if faces.is_empty() { String::new() } else { format!("; most triangles on {faces}") };
    let what = match setup {
        BodySetup::Sweep => "contact sweep",
        BodySetup::Route => "route check",
    };
    let msg = format!(
        "body `{name}` in {place} {TOO_FINELY_MESHED}{what}: meshed to a chord of {chord:.4} mm it has {triangles} triangles (at most {limit}) and {vertices} vertices (vertices plus 4 per triangle: {size}, at most {MAX_MESH_SIZE}){faces}. A sliver or very small feature on this body is the usual cause, such as a part poking a fraction of a millimetre through a face: make it flush or cut it back, or leave this part out of the {what}"
    );
    setup.refused(&msg, &msg)
}

/// Tessellate `body` (placed at `place`, for messages) for contact checks and measure how thin
/// it is.
fn contact_mesh(body: &solidcraft_doc::ModelBody, setup: BodySetup, place: &dyn Fn() -> String) -> Result<ContactMesh> {
    let tolerance = (body.body.size() * 1e-3).max(1e-3);
    let mesh = body.body.mesh(&solidcraft_kernel::MeshTolerance::chord(tolerance))?;
    let limit = triangle_limit();
    let (triangles, vertices) = (mesh.triangles.len(), mesh.positions.len());
    if triangles > limit || vertices.saturating_add(triangles.saturating_mul(4)) > MAX_MESH_SIZE {
        let mut per_face: BTreeMap<u32, usize> = BTreeMap::new();
        for face in &mesh.tri_face {
            *per_face.entry(*face).or_default() += 1;
        }
        let mut faces: Vec<(u32, usize)> = per_face.into_iter().collect();
        faces.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        faces.truncate(NAMED_FACES);
        let counts = MeshCounts { triangles, vertices, faces };
        return Err(too_finely_meshed(setup, &body.name, &place(), &counts, tolerance, limit));
    }
    let extent = mesh.bounds().size();
    // Whole-body widths along bounded distinct facet normals catch tilted
    // plates without interpreting skinny mesh triangles as thin material.
    // Local thin walls of a wider body remain a sampling limitation.
    let mut thickness = extent.x.min(extent.y).min(extent.z);
    let mut directions: Vec<Vec3> = Vec::new();
    for triangle in &mesh.triangles {
        let Some([a, b, c]) = mesh.tri(triangle) else {
            return Err(setup.refused("invalid contact tessellation", "invalid tessellation for the route check"));
        };
        let Some(direction) = (b - a).cross(c - a).normalized() else { continue };
        if directions.len() < 32 && !directions.iter().any(|d| d.dot(direction).abs() > 1.0 - 1e-6) {
            directions.push(direction);
        }
    }
    for direction in directions {
        let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
        for point in &mesh.positions {
            let projected = point.dot(direction);
            low = low.min(projected);
            high = high.max(projected);
        }
        thickness = thickness.min(high - low);
    }
    if !thickness.is_finite() || thickness <= 1e-9 {
        return Err(setup.refused("body is too thin for a bounded contact sweep", "body is too thin for a bounded route check"));
    }
    // Flat faces tessellate exactly; only planes known from how the face was
    // made count (an unknown face is taken as curved).
    let faces = body.body.face_count();
    let flat = faces <= 1024 && (0..faces).all(|i| body.body.face_plane(i).is_some());
    let chord = if flat { 0.0 } else { tolerance };
    let exact_box = body.body.exact_bounds()?;
    Ok(ContactMesh { mesh: Arc::new(mesh), chord, thickness, exact_box, outlines: Outlines::default(), curved: CurvedPart::default() })
}

/// Most steps a joint drive takes closing in on a contact. Each moves the pair by up to half its
/// gap; past the last, the drive stops at the last clear placement, short of the touch.
const MAX_ADVANCES: usize = 200;

/// Most placements a joint drive looks at between the last clear sample and the contact found, for
/// another layer of the flat parts that met on the way there. They go where the gaps leave most room
/// for one, so only what is passed within a hundredth of a sample's move, next to a gap narrower than
/// that, can be missed.
const MAX_LOOKS: usize = 128;

/// Where a drive stands at a fraction of its way.
struct Stand {
    t: f64,
    frames: Vec<Mat>,
}

/// A stretch of a drive's way, from one placement to a later one.
type Stretch = (Arc<Stand>, Arc<Stand>);

/// One member of a checked set: either an occurrence (all bodies placed through it) or a single
/// body belonging directly to the root component.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum MemberKey {
    Occurrence(u64),
    RootBody(String),
}

/// One side of a pair to skip. An occurrence includes its descendants, while a body
/// index identifies just one placement in this check, even for a repeated component.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Exclude {
    Occurrence(u64),
    Body(usize),
}

/// A member of a checked set: (key, display name).
pub(super) type Member = (MemberKey, String);

/// Two bodies (indices in [`ContactGeometry`]) under different members of a set, and those members. A set
/// of many bodies has thousands of pairs for each: all the pairs of a member hold the one.
type Pair = (usize, usize, Arc<Member>, Arc<Member>);

pub(super) fn member_pair(a: &MemberKey, b: &MemberKey) -> (MemberKey, MemberKey) {
    if a <= b { (a.clone(), b.clone()) } else { (b.clone(), a.clone()) }
}

/// Two set members whose bodies pass into each other: their names, and the bodies (indices in
/// [`ContactGeometry`]) that do.
pub(super) struct Overlap {
    pub(super) a: String,
    pub(super) b: String,
    bodies: (usize, usize),
    /// Which layers do, for flat parts decided on their outlines.
    met: Option<MetLayers>,
    /// Whether the two were not flat along one direction there: their gap is measured on their curved
    /// faces, where both have them.
    not_flat: bool,
}

impl Overlap {
    /// Whether it was decided on the outlines of flat parts.
    pub(super) fn is_flat(&self) -> bool {
        self.met.is_some()
    }
}

/// What a joint drive has used of its budgets for exact checks.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Spent {
    intersections: usize,
    compared: usize,
    curved: usize,
    /// Pairs of curved parts whose search on their faces ran out of steps, once for each time: not
    /// asked again to tell whether they overlap ([`ContactGeometry::curved_contact`]), and for their gap
    /// only until there are [`MAX_CUT_SHORT`].
    cut_short: Vec<(usize, usize)>,
}

#[derive(Clone)]
pub(super) struct ContactGeometry {
    bodies: Vec<CachedBody>,
    /// Body indices, and the set members (occurrence id, name) they are under.
    pairs: Vec<Pair>,
    step: f64,
    /// What [`ContactGeometry::depth`] last measured for each pair of bodies, and where.
    measured: Measured,
    /// Where [`ContactGeometry::overlaps`] last decided each pair of bodies and found it clear.
    cleared: Cleared,
}

/// How deep two bodies (by index) were last measured passing into each other, with the frames
/// that placed them then. A geometry's bodies never change, so the same frames, to the bit, place
/// the same solids and give the same answer again.
type Measured = RefCell<HashMap<(usize, usize), (Mat, Mat, ContactDepth, usize)>>;

/// For pairs of bodies (by index) decided and found clear, where they were last.
type Cleared = RefCell<HashMap<(usize, usize), ClearAt>>;

/// Where a pair of bodies was decided and found clear.
#[derive(Clone)]
struct ClearAt {
    /// The frames that placed the two bodies.
    frames: (Mat, Mat),
    /// What deciding it took of the drive's budgets, with the pair in `cut_short` where its search on
    /// curved faces ran out of steps.
    took: Spent,
}

/// The pairs of bodies a session's drives last found clear, kept from one drive to the next
/// ([`ContactGeometry::recall`]), with what they are known by.
#[derive(Default)]
pub(crate) struct ClearPairs {
    /// The undo and redo steps the session had taken.
    traversals: u64,
    /// The bodies of the drive's contact sets, in its order: the pairs' indices are into these.
    bodies: Vec<solidcraft_kernel::WeakBodyIdentity>,
    pairs: HashMap<(usize, usize), ClearAt>,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct ContactDepth {
    pub(super) lower: f64,
    pub(super) upper: f64,
    tolerance: f64,
}

/// The member pairs found passing into each other, with their certified depth, and whether every
/// pair was decided (an exact intersection that failed leaves a pair undecided).
pub(super) type ContactHits = (Vec<(Member, Member, f64)>, bool);

/// The bodies of a geometry where one placement puts them. A body's mesh is placed the first time
/// a pair asks for it: most pairs are apart by their boxes alone, and their meshes are not placed.
struct Placed<'g> {
    bodies: &'g [CachedBody],
    frames: &'g [Mat],
    /// For each body a box that holds its placed mesh ([`reach_box`]).
    reach: Vec<Aabb3>,
    meshes: Vec<OnceCell<(Mesh, Aabb3)>>,
}

impl<'g> Placed<'g> {
    fn new(bodies: &'g [CachedBody], frames: &'g [Mat]) -> Self {
        let reach = bodies.iter().zip(frames).map(|(body, frame)| reach_box(body, frame)).collect();
        Placed { bodies, reach, meshes: frames.iter().map(|_| OnceCell::new()).collect(), frames }
    }

    /// Body `i`'s mesh placed, and its box.
    fn mesh(&self, i: usize) -> Option<&(Mesh, Aabb3)> {
        let (body, frame) = (self.bodies.get(i)?, self.frames.get(i)?);
        Some(self.meshes.get(i)?.get_or_init(|| ContactGeometry::placed(body, frame)))
    }
}

/// Pairs that passed into each other, where one placement has their bodies, with the flat parts among
/// them made there ([`ContactGeometry::flats_at`]). Closing in asks of a placement both its gap and
/// whether a move from it keeps the levels flat parts share, again at each step: the flat parts were
/// made anew for each question. They depend only on the two bodies' outlines, which a geometry never
/// changes, and on `frames`, which this holds with them; it lives no longer than the check that made
/// it, so it never answers for another placement.
struct FlatsAt<'g, 'p> {
    frames: &'p [Mat],
    pairs: &'p [Overlap],
    /// For each pair, its two bodies as flat parts where `frames` has them; `None` for a pair decided
    /// on its solids, or not flat along one direction there.
    flats: Vec<Option<FlatPair<'g>>>,
}

/// A box that holds `body`'s contact mesh placed by `frame`: its exact box placed there, grown by how
/// far the mesh may be off it: twice the record's tolerance, as [`solidcraft_kernel::apart`] grows
/// it, the mesh's chord, and for rounding a quarter of the least tolerance a pair's boxes are tested
/// to. Where two such boxes are apart, so are the meshes'.
/// The whole space where that cannot be told (a box that is empty or not finite).
fn reach_box(body: &CachedBody, frame: &Mat) -> Aabb3 {
    let off = 2.0 * body.body.tolerance() + body.chord + 0.25 * 1e-4 * body.size.max(1.0);
    let reach = placed_box(&body.exact_box, frame).inflated(off);
    if !body.exact_box.is_empty() && reach.min.is_finite() && reach.max.is_finite() {
        reach
    } else {
        let all = f64::INFINITY;
        Aabb3 { min: Vec3::new(-all, -all, -all), max: Vec3::new(all, all, all) }
    }
}

/// Whether two frames are the same to the bit: a NaN matches only the same NaN, and 0 does not
/// match -0, so a depth cached at one placement is used only there.
fn same_bits(x: &Mat, y: &Mat) -> bool {
    x.iter().flatten().zip(y.iter().flatten()).all(|(p, q)| p.to_bits() == q.to_bits())
}

/// Whether two placements of one body relative to another differ. The same placement gives the same
/// frames to rounding. An absolute tolerance (unitless for the axes, mm for the offset), so rounding
/// far from the origin errs towards checking a pair (an intersection more), never towards skipping one.
fn placed_otherwise(p: &Mat, q: &Mat) -> bool {
    p.iter().flatten().zip(q.iter().flatten()).any(|(x, y)| (x - y).abs() > 1e-9)
}

/// Where the bodies of a contact geometry reach at the two ends of a drive: the box around them all, around
/// those the drive moves, and around those and what stands still near them.
struct Reach {
    all: Aabb3,
    moving: Aabb3,
    near: Aabb3,
}

impl Reach {
    /// Of bodies in the boxes `moving`, which the drive moves, and `still`.
    ///
    /// A still body counts when it is no further from the box around those that move than that is long, and only
    /// as far as it is within that reach: a floor counts as the piece of it under the mechanism.
    fn new(moving: &[Aabb3], still: &[Aabb3]) -> Reach {
        let around = |boxes: &[Aabb3]| boxes.iter().fold(Aabb3::EMPTY, |all, own| all.union(own));
        let (all, moving) = (around(moving).union(&around(still)), around(moving));
        if moving.is_empty() {
            return Reach { all, moving, near: moving };
        }
        let reach = moving.diagonal();
        let within = moving.inflated(reach);
        let near = still.iter().filter(|own| moving.distance_to_box(own) <= reach).fold(moving, |near, own| near.union(&own.intersection(&within)));
        Reach { all, moving, near }
    }

    /// How far the furthest corner of what is near is from a joint that turns, or any point that moves may be
    /// from it, less `linear`, anywhere on the way between the two ends; no more than the furthest corner of
    /// the box around all the bodies is, and zero where none of them moves.
    /// `pivots`: where the joints that turn have their origins, those at the start and as many at the end.
    /// `linear`: how far the joints slide, together. `turn`: how far they turn together, less the one that
    /// turns least. `far`: how far the furthest corner of a box is from a point.
    ///
    /// The distance of a point that moves from a joint's origin changes with the other joints alone, which
    /// turn by `turn` together at most. The furthest any gets, `m`, is bounded in two ways by `ends`, the
    /// furthest at the two ends:
    /// - Seen from that joint, the point's path leaves the straight line between its ends by no more than an
    ///   eighth of how much it bends, which is no more than `turn`² `m` + 2 `linear` `turn`; on the line it is no
    ///   further than at one of the ends. So `m` is at most `ends` + (`turn`² `m` + 2 `linear` `turn`) / 8.
    /// - The way from the point to that joint goes from joint to joint, each a constant distance from the next
    ///   but for what slides: at most `ends`, and as many times the box around the pivots as there are
    ///   more of them, and `linear`.
    fn radius(&self, pivots: &[Vec3], linear: f64, turn: f64, far: impl Fn(&Aabb3, Vec3) -> f64) -> f64 {
        if pivots.is_empty() || self.moving.is_empty() {
            return 0.0;
        }
        let furthest = |bounds: &Aabb3| pivots.iter().map(|&pivot| far(bounds, pivot)).fold(0.0, f64::max);
        let ends = furthest(&self.moving);
        let straight = 1.0 - turn * turn / 8.0;
        let bent = if straight > 0.0 { (ends + linear * turn / 4.0) / straight - linear } else { f64::INFINITY };
        let around = pivots.iter().copied().collect::<Aabb3>();
        let linked = ends + (pivots.len() / 2).saturating_sub(1) as f64 * around.diagonal();
        furthest(&self.near).max(bent.min(linked)).min(furthest(&self.all))
    }
}

/// The occurrences of `doc` placed after another one, as its mirror image or its pattern's copy, each with that one.
fn followed(doc: &Document) -> BTreeMap<u64, u64> {
    let patterned =
        |f: &solidcraft_doc::Feature| matches!(&f.kind, solidcraft_doc::FeatureKind::Pattern { occurrences, .. } if !occurrences.is_empty());
    if doc.assembly.mirrors.is_empty() && !doc.features.iter().any(patterned) {
        return BTreeMap::new();
    }
    doc.followed_occurrences().into_iter().map(|(id, (source, _))| (id, source)).collect()
}

/// An occurrence placed after another one, its source, in the design at one end of a drive.
struct Followed {
    /// The map that takes it to where its source stands; `None` when that is not sure: one inside a
    /// component, one with a joint of its own, a mirror plane of a component.
    onto: Option<Mat>,
    /// Where it stands.
    stands: Mat,
}

impl Followed {
    /// Of occurrence `id`, placed after `source`, in `doc`.
    fn read(doc: &Document, state: &ModelState, id: u64, source: u64) -> Followed {
        let stands = joints::occurrence_world(doc, id);
        let onto = || {
            let top = |id: u64| doc.occurrences.iter().any(|o| o.id == id && o.parent == 0);
            let jointed = doc.assembly.joints.iter().filter(|j| !j.suppressed).any(|j| j.a.occurrences().chain(j.b.occurrences()).any(|o| o == id));
            if !top(id) || !top(source) || jointed {
                return None;
            }
            match doc.assembly.mirrors.iter().find(|m| m.occurrence == id) {
                Some(m) if m.frame != 0 => None,
                Some(m) => Some(occurrence_mirror::reflection(&occurrence_mirror::world_plane(doc, Some(state), &m.plane, 0).ok()?)),
                None => Some(mat_mul(&joints::occurrence_world(doc, source), &mat_inverse(&stands)?)),
            }
        };
        Followed { onto: onto(), stands }
    }
}

/// The maps that take an occurrence placed after another one to where that one stands at each end of a
/// drive, `from` and `to`, when it goes no further than its source does: when they are the same, or it
/// stands still while the drive goes on, as a pattern's copy does that is only placed again after it. `None`
/// when that is not sure.
fn onto_source(from: &Followed, to: &Followed) -> Option<[Mat; 2]> {
    let maps = [from.onto?, to.onto?];
    // To rounding: the placements are a drive's, thousands of mm from the origin.
    let same = |p: &Mat, q: &Mat| p.iter().flatten().zip(q.iter().flatten()).all(|(x, y)| (x - y).abs() <= 1e-6);
    (same(&maps[0], &maps[1]) || same(&from.stands, &to.stands)).then_some(maps)
}

/// The occurrences a drive of `doc` (its model `state`) may move, at its ends or between them. `changed`: the
/// joints with another value at its end than at its start. `moved`: the paths of the bodies that stand
/// elsewhere there.
///
/// What is grounded, and what is fixed to that with no freedom, stands still, and passes no motion on. The
/// other occurrences go together where a joint, a motion link, a rigid group or a weld connects them, where
/// one follows another as its pattern's copy or its mirror image, and with the component they sit in. All
/// those that go together with one that moves may move: a rocker can turn back to the value it started from.
/// `follows`: the occurrences placed after another one ([`followed`]).
fn carried(doc: &Document, state: &ModelState, follows: &BTreeMap<u64, u64>, changed: &BTreeSet<u64>, moved: &[&[u64]]) -> BTreeSet<u64> {
    let welds = doc.weld_joints(state, &[]);
    let joints = || doc.assembly.joints.iter().filter(|j| !j.suppressed).chain(&welds);
    let ends = |j: &Joint| j.a.occurrences().chain(j.b.occurrences()).filter(|&id| id != 0).collect::<Vec<u64>>();
    let mut together: Vec<Vec<u64>> = joints().map(ends).collect();
    if !doc.assembly.links.is_empty() {
        let by_id: HashMap<u64, Vec<u64>> = doc.assembly.joints.iter().map(|j| (j.id, ends(j))).collect();
        let of = |id: &u64| by_id.get(id).into_iter().flatten().copied();
        together.extend(doc.assembly.links.iter().map(|link| of(&link.a).chain(of(&link.b)).collect()));
    }
    together.extend(follows.iter().map(|(&id, &source)| vec![id, source]));
    let grouped = || doc.assembly.rigid_groups.iter().flat_map(|group| group.members.iter().copied());

    // The component an occurrence sits in, by its first placement, as a solve reads it; 0 for the design.
    let parents: HashMap<u64, u64> = doc.occurrences.iter().map(|o| (o.id, o.parent)).collect();
    let mut first: HashMap<u64, u64> = HashMap::from([(0, 0)]);
    for o in &doc.occurrences {
        first.entry(o.component).or_insert(o.id);
    }
    let within = |id: u64| parents.get(&id).and_then(|parent| first.get(parent)).copied();
    let mut named: Vec<u64> = together.iter().flatten().copied().chain(grouped()).collect();
    let mut seen = BTreeSet::new();
    while let Some(id) = named.pop() {
        if seen.insert(id)
            && let Some(outer) = within(id).filter(|&outer| outer != 0)
        {
            together.push(vec![id, outer]);
            named.push(outer);
        }
    }

    // What stands still: from the design itself, over what is fixed to it. An occurrence inside a component is
    // shown wherever that is placed, so it stands still only where the component does.
    let mut fixed: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    let held = grouped().filter(|id| parents.get(id).is_some_and(|&parent| parent != 0));
    for id in doc.occurrences.iter().filter(|o| o.grounded).map(|o| o.id).chain(held) {
        fixed.entry(within(id).unwrap_or(id)).or_default().push(id);
    }
    for j in joints().filter(|j| j.kind == JointKind::Rigid && j.a.inside.is_empty() && j.b.inside.is_empty()) {
        fixed.entry(j.a.occurrence).or_default().push(j.b.occurrence);
        fixed.entry(j.b.occurrence).or_default().push(j.a.occurrence);
    }
    let mut still = BTreeSet::from([0]);
    let mut todo = vec![0];
    while let Some(id) = todo.pop() {
        for &next in fixed.get(&id).into_iter().flatten() {
            if !follows.contains_key(&next) && within(next).is_some_and(|outer| still.contains(&outer)) && still.insert(next) {
                todo.push(next);
            }
        }
    }

    let everything = || together.iter().flatten().copied().chain(moved.iter().flat_map(|path| path.iter().copied())).collect();
    let mut todo: Vec<u64> = Vec::new();
    for ids in joints().filter(|j| changed.contains(&j.id)).map(ends).chain(moved.iter().map(|path| path.to_vec())) {
        let before = todo.len();
        todo.extend(ids.into_iter().filter(|id| !still.contains(id)));
        // One of those taken to stand still moved: a joint a solve could not hold, so nothing is known of the others.
        if todo.len() == before {
            return everything();
        }
    }
    let mut next: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for ids in &together {
        let mut free = ids.iter().copied().filter(|id| !still.contains(id));
        let Some(one) = free.next() else { continue };
        for other in free {
            next.entry(one).or_default().push(other);
            next.entry(other).or_default().push(one);
        }
    }
    let mut out = BTreeSet::new();
    while let Some(id) = todo.pop() {
        if out.insert(id) {
            todo.extend(next.get(&id).into_iter().flatten());
        }
    }
    out
}

/// The components that place one of `members` (occurrence ids) somewhere inside them, the design
/// (0) included when any is placed: the way down from the design to the parts a check is given.
fn components_toward(doc: &Document, members: &BTreeSet<u64>) -> BTreeSet<u64> {
    let mut placed_in: HashMap<u64, Vec<u64>> = HashMap::new();
    for o in &doc.occurrences {
        placed_in.entry(o.component).or_default().push(o.parent);
    }
    let mut toward = BTreeSet::new();
    let mut todo: Vec<u64> = doc.occurrences.iter().filter(|o| members.contains(&o.id)).map(|o| o.parent).collect();
    while let Some(c) = todo.pop() {
        if toward.insert(c) {
            todo.extend(placed_in.get(&c).into_iter().flatten().copied());
        }
    }
    toward
}

/// The bodies under `members` (occurrence ids, each with everything below it), each with its
/// tessellation (made once per body content through the session's mesh cache), its offset in
/// its component and the path placing it. `step` shrinks to a quarter of the thinnest body
/// found, as a sweep's step. Mesh bodies are refused, as a contact sweep refuses them.
fn bodies_under(s: &Session, members: &BTreeSet<u64>, step: &mut f64, setup: BodySetup) -> Result<Vec<CachedBody>> {
    let state = s.model.state();
    let doc = s.doc.active_assembly();
    // The budget counts only the placements walked: the members, everything under them and the
    // way down to them. Parts the design places elsewhere do not use it up (#27045).
    let toward = components_toward(&doc, members);
    // The occurrences placed in each component and the bodies made in each, in the design's order,
    // found once: the walk below asks for the occurrences at every placement it passes, and the
    // design's lookup for all bodies at once searches its features once, not once per body.
    let mut placed_in: HashMap<u64, Vec<&solidcraft_doc::Occurrence>> = HashMap::new();
    for occurrence in &doc.occurrences {
        placed_in.entry(occurrence.parent).or_default().push(occurrence);
    }
    #[cfg(test)]
    OCCURRENCES_READ.with(|c| c.set(c.get() + doc.occurrences.len()));
    let mut bodies_by_component: HashMap<u64, Vec<&solidcraft_doc::ModelBody>> = HashMap::new();
    for (body, component) in state.bodies.iter().zip(s.doc.model_body_components(&state)) {
        bodies_by_component.entry(component).or_default().push(body);
    }
    let mut kept_placements: Vec<(u64, Vec<u64>)> = Vec::new();
    let mut per_member: BTreeMap<u64, usize> = BTreeMap::new();
    let mut total_bodies: usize = 0;
    let mut stack = vec![(0, Vec::<u64>::new())];
    let mut count = 0;
    while let Some((component, path)) = stack.pop() {
        count += 1;
        if count > MAX_PLACEMENTS || path.len() > 64 {
            return Err(setup.refused("assembly exceeds contact sweep placement budget", "assembly exceeds the route check placement budget"));
        }
        let owner = path.iter().copied().find(|id| *id != 0 && members.contains(id));
        let kept = owner.is_some();
        for occurrence in placed_in.get(&component).into_iter().flatten() {
            if !kept && !members.contains(&occurrence.id) && !toward.contains(&occurrence.component) {
                continue;
            }
            let mut child = path.clone();
            child.push(occurrence.id);
            stack.push((occurrence.component, child));
            if stack.len() > MAX_PLACEMENTS {
                return Err(setup.refused("assembly exceeds contact sweep placement budget", "assembly exceeds the route check placement budget"));
            }
        }
        let member = match owner {
            Some(id) => id,
            None if component == 0 && members.contains(&0) => 0,
            None => continue,
        };
        let n = bodies_by_component.get(&component).map_or(0, Vec::len);
        if n > 0 {
            total_bodies = total_bodies.saturating_add(n);
            *per_member.entry(member).or_insert(0) += n;
            kept_placements.push((component, path));
        }
    }
    if total_bodies > MAX_BODIES {
        let member_name = |id: u64| {
            if id == 0 {
                "root".to_string()
            } else {
                doc.occurrences.iter().find(|o| o.id == id).map_or_else(|| format!("#{id}"), |o| o.name.clone())
            }
        };
        let counts: Vec<(String, usize)> = per_member.into_iter().map(|(id, n)| (member_name(id), n)).collect();
        return Err(setup.too_many_bodies(total_bodies, counts));
    }
    let mut bodies = Vec::with_capacity(total_bodies);
    let mut meshes: HashMap<String, (Arc<Mesh>, f64, Outlines, CurvedPart, Aabb3)> = HashMap::new();
    for (component, path) in kept_placements {
        let Some(component_bodies) = bodies_by_component.get(&component) else {
            continue;
        };
        for body in component_bodies {
            if body.body.is_mesh() {
                return Err(setup.mesh_refused(&body.name));
            }
            let (mesh, chord, outlines, curved, exact_box) = if let Some(cached) = meshes.get(&body.name) {
                cached.clone()
            } else {
                let key = body.geometry_key();
                let known = key.and_then(|k| s.contact_meshes.lock().ok().and_then(|c| c.0.get(&k).cloned()));
                let made = match known {
                    Some(made) => made,
                    None => {
                        let place = || match path.as_slice() {
                            [] => "the root component".to_string(),
                            path => format!("`{}`", solidcraft_doc::project::path_label(&doc, path)),
                        };
                        let made = contact_mesh(body, setup, &place)?;
                        if let (Some(k), Ok(mut cache)) = (key, s.contact_meshes.lock()) {
                            if cache.0.len() >= MAX_CACHED_MESHES {
                                cache.0.clear();
                            }
                            cache.0.insert(k, made.clone());
                        }
                        made
                    }
                };
                *step = step.min(made.thickness * 0.25);
                let made = (made.mesh, made.chord, made.outlines, made.curved, made.exact_box);
                meshes.insert(body.name.clone(), made.clone());
                made
            };
            bodies.push(CachedBody {
                name: body.name.clone(),
                path: path.clone(),
                offset: s.doc.model_body_offset(body).copied().unwrap_or(IDENTITY),
                body: body.body.clone(),
                exact_box,
                mesh,
                size: body.body.size(),
                chord,
                outlines,
                curved,
                round: Arc::default(),
            });
        }
    }
    Ok(bodies)
}

/// One body a route check measures its route's tube against: the body's tessellation in its own
/// coordinates (with its chord tolerance), its offset in its component, the occurrence path
/// placing it, and that occurrence's name. The body itself and its exact box are kept for the
/// checks that decide on the exact geometry, not the tessellation.
pub(super) struct AgainstBody {
    pub(super) name: String,
    /// The body's own name, on the part `name` names.
    pub(super) body_name: String,
    pub(super) mesh: Arc<Mesh>,
    pub(super) chord: f64,
    pub(super) path: Vec<u64>,
    pub(super) offset: Mat,
    /// The body itself, for the exact checks.
    pub(super) body: solidcraft_kernel::Body,
    /// Its exact box in its own frame.
    pub(super) exact_box: Aabb3,
}

/// The bodies under `occurrences` (each with everything below it), for a check that measures
/// against chosen parts without contact sets: `route.check` measures its tube against these.
pub(super) fn against_bodies(s: &Session, occurrences: &[u64]) -> Result<Vec<AgainstBody>> {
    let mut step = f64::INFINITY;
    let bodies = bodies_under(s, &occurrences.iter().copied().collect(), &mut step, BodySetup::Route)?;
    let name = |path: &[u64]| {
        path.last().and_then(|id| s.doc.occurrences.iter().find(|o| o.id == *id)).map_or_else(|| "root".to_string(), |o| o.name.clone())
    };
    Ok(bodies
        .into_iter()
        .map(|b| AgainstBody {
            name: name(&b.path),
            body_name: b.name.clone(),
            mesh: b.mesh,
            chord: b.chord,
            path: b.path,
            offset: b.offset,
            body: b.body.clone(),
            exact_box: b.exact_box,
        })
        .collect())
}

/// The exact volume bodies `a` and `b` share, each placed by its frame: one intersection, 0 when
/// they share none.
pub(super) fn intersection_volume(
    (a, fa): (&solidcraft_kernel::Body, Mat),
    (b, fb): (&solidcraft_kernel::Body, Mat),
) -> solidcraft_kernel::Result<f64> {
    let (pa, pb) = (solidcraft_kernel::transform_matrix(a, fa)?, solidcraft_kernel::transform_matrix(b, fb)?);
    // SMLib's check of the shared part runs here: a part it refuses is not measured.
    let shared = solidcraft_kernel::validating(solidcraft_kernel::Validation::EachStep, || {
        solidcraft_kernel::boolean(&pa, &pb, solidcraft_kernel::BoolOp::Intersect)
    })
    .0;
    match shared? {
        Some(shared) => Ok(solidcraft_kernel::measure(&shared)?.volume),
        None => Ok(0.0),
    }
}

/// A body's exact box where `frame` places it: its eight corners carried there, the least box
/// around them. One implementation for the checks that prefilter pairs by exact boxes apart.
pub(super) fn world_box(local: Aabb3, frame: &Mat) -> Aabb3 {
    let mut world = Aabb3::EMPTY;
    for c in 0..8 {
        let pick = |bit: usize, lo: f64, hi: f64| if c & bit == 0 { lo } else { hi };
        let corner = Vec3::new(pick(1, local.min.x, local.max.x), pick(2, local.min.y, local.max.y), pick(4, local.min.z, local.max.z));
        world.add(solidcraft_doc::apply_point(frame, corner));
    }
    world
}

/// Where a body stands in the world of `doc`: the occurrences of its path, one after the other,
/// then the body's offset.
pub(super) fn path_frame(doc: &Document, path: &[u64], offset: &Mat) -> Result<Mat> {
    let mut frame = IDENTITY;
    for (k, id) in path.iter().enumerate() {
        let occurrence = doc.occurrences.iter().find(|o| o.id == *id).ok_or_else(|| limit("contact occurrence disappeared"))?;
        // Where the world shows it: inside a flexible occurrence of a linked subassembly,
        // where that occurrence has its own copy.
        frame = mat_mul(&frame, &doc.posed_local(path.get(..=k).unwrap_or_default(), occurrence));
    }
    Ok(mat_mul(&frame, offset))
}

impl ContactGeometry {
    pub(super) fn new(s: &Session) -> Result<Self> {
        let assembly = &s.doc.assembly;
        let sets: Vec<Vec<u64>> = if assembly.contact_all {
            vec![s.doc.active_occurrences().map(|o| o.id).collect()]
        } else {
            assembly.contact_sets.iter().filter(|set| !set.suppressed).map(|set| set.occurrences.clone()).collect()
        };
        Self::of_sets(s, &sets)
    }

    /// The geometry of the bodies under `sets` (occurrence ids), paired as contact sets pair
    /// them: bodies under different members of one set.
    pub(super) fn of_sets(s: &Session, sets: &[Vec<u64>]) -> Result<Self> {
        if sets.is_empty() {
            return Ok(Self {
                bodies: Vec::new(),
                pairs: Vec::new(),
                step: f64::INFINITY,
                measured: Measured::default(),
                cleared: Cleared::default(),
            });
        }
        let mut step = f64::INFINITY;
        let bodies = bodies_under(s, &sets.iter().flatten().copied().collect(), &mut step, BodySetup::Sweep)?;
        let mut out = Self { bodies, pairs: Vec::new(), step, measured: Measured::default(), cleared: Cleared::default() };
        let name = |id| s.doc.occurrences.iter().find(|o| o.id == id).map(|o| o.name.clone()).unwrap_or_default();
        let mut pairs: Vec<Pair> = Vec::new();
        for set in sets {
            let has_root = set.contains(&0);
            let tagged: Vec<(usize, Arc<Member>)> = out
                .bodies
                .iter()
                .enumerate()
                .filter_map(|(i, b)| {
                    if b.path.is_empty() {
                        has_root.then(|| (i, Arc::new((MemberKey::RootBody(b.name.clone()), b.name.clone()))))
                    } else {
                        b.path.iter().rev().find(|id| **id != 0 && set.contains(id)).map(|id| (i, Arc::new((MemberKey::Occurrence(*id), name(*id)))))
                    }
                })
                .collect();
            for (i, (a, ma)) in tagged.iter().enumerate() {
                for (b, mb) in tagged.iter().skip(i + 1) {
                    if ma.0 != mb.0 {
                        pairs.push((*a, *b, ma.clone(), mb.clone()));
                    }
                }
            }
        }
        // In order, each once: two sets can hold the same pair.
        pairs.sort_unstable();
        pairs.dedup();
        out.pairs = pairs;
        Ok(out)
    }

    pub(super) fn has_pairs(&self) -> bool {
        !self.pairs.is_empty()
    }

    /// Keeps only the pairs of set members `keep` takes.
    pub(super) fn keep_pairs(&mut self, keep: impl Fn(&MemberKey, &MemberKey) -> bool) {
        self.pairs.retain(|(_, _, a, b)| keep(&a.0, &b.0));
    }

    /// The same placed names as inspection uses, limited to bodies in this check.
    pub(super) fn body_indices(&self, s: &Session) -> HashMap<String, usize> {
        let state = s.model.state();
        let names = solidcraft_doc::WorldNames::new(&s.doc, &state);
        self.bodies
            .iter()
            .enumerate()
            .filter_map(|(i, b)| {
                let component = s.doc.model_body_component(state.body(&b.name)?);
                Some((names.name(&b.name, component, &b.path), i))
            })
            .collect()
    }

    /// Leaves out the pairs of bodies one of `excluded` names, either way round.
    pub(super) fn exclude(&mut self, excluded: &[(Exclude, Exclude)]) {
        if excluded.is_empty() {
            return;
        }
        let bodies = &self.bodies;
        let under = |i: usize, side: Exclude| match side {
            Exclude::Body(index) => i == index,
            Exclude::Occurrence(o) => bodies.get(i).is_some_and(|b| if o == 0 { b.path.is_empty() } else { b.path.contains(&o) }),
        };
        self.pairs.retain(|(a, b, _, _)| !excluded.iter().any(|&(x, y)| (under(*a, x) && under(*b, y)) || (under(*a, y) && under(*b, x))));
    }

    /// Leaves out the pairs of bodies `intended` gives a reason for (declared intended: for the
    /// session, or saved in the design, #32248), and returns each with the reason. `intended`
    /// takes each body as its name in its component and the occurrence path it is placed
    /// through, and answers with the two bodies' world names and the reason.
    pub(super) fn set_aside(
        &mut self,
        intended: impl Fn((&str, &[u64]), (&str, &[u64])) -> Option<(String, String, String)>,
    ) -> Vec<(String, String, String)> {
        let bodies = &self.bodies;
        let mut out = Vec::new();
        self.pairs.retain(|(a, b, _, _)| {
            let (Some(x), Some(y)) = (bodies.get(*a), bodies.get(*b)) else { return true };
            match intended((&x.name, &x.path), (&y.name, &y.path)) {
                Some(found) => {
                    out.push(found);
                    false
                }
                None => true,
            }
        });
        out
    }

    /// The occurrence path (ids, from the top) body `i` is placed through.
    pub(super) fn body_path(&self, i: usize) -> &[u64] {
        self.bodies.get(i).map_or(&[], |b| b.path.as_slice())
    }

    /// The bodies pair `i` is between.
    pub(super) fn pair_bodies(&self, i: usize) -> Option<(usize, usize)> {
        self.pairs.get(i).map(|(a, b, _, _)| (*a, *b))
    }

    /// The size of the smaller body of pair `i`, which bounds where the two can meet (at least 1,
    /// as [`ContactGeometry::scale`]).
    pub(super) fn pair_size(&self, i: usize) -> f64 {
        let size = |b: usize| self.bodies.get(b).map_or(0.0, |b| b.size);
        self.pairs.get(i).map_or(1.0, |(a, b, _, _)| size(*a).min(size(*b)).max(1.0))
    }

    /// Move the pairs of set members `take` picks into a geometry of their own (with the same
    /// bodies), leaving the rest here.
    pub(super) fn take_pairs(&mut self, take: impl Fn(&MemberKey, &MemberKey) -> bool) -> ContactGeometry {
        let (taken, kept) = std::mem::take(&mut self.pairs).into_iter().partition(|(_, _, a, b)| take(&a.0, &b.0));
        self.pairs = kept;
        ContactGeometry { bodies: self.bodies.clone(), pairs: taken, step: self.step, measured: Measured::default(), cleared: Cleared::default() }
    }

    /// The diagonal of the box the bodies fill in `s`: past it, a part moving in a straight
    /// line meets nothing it has not met.
    pub(super) fn reach(&self, s: &Session) -> Result<f64> {
        Ok(self.bounds(&s.doc)?.size().len())
    }

    /// The frame placements and broad-phase pair checks at a motion sample.
    pub(super) fn placement_work(&self) -> usize {
        self.bodies.len().saturating_add(self.pairs.len())
    }

    /// How many pairs of set members are checked against each other.
    pub(super) fn pair_count(&self) -> usize {
        self.pairs.iter().map(|(_, _, a, b)| member_pair(&a.0, &b.0)).collect::<BTreeSet<_>>().len()
    }

    /// Where `body` stands in the world of `doc`: [`path_frame`] of its path and offset. It
    /// takes a design and not the session because `travel` compares two.
    fn frame_in(body: &CachedBody, doc: &Document) -> Result<Mat> {
        path_frame(doc, &body.path, &body.offset)
    }

    /// Whether the two bodies of pair `i` sit otherwise relative to each other in `to` than in
    /// `from`, read from their placements (no mesh): a pair that kept its relative placement
    /// (parts fixed to each other, or both still) cannot have gone further into each other.
    /// `true` when it can't be told.
    pub(super) fn pair_moved(&self, i: usize, from: &Document, to: &Document) -> bool {
        let Some((a, b)) = self.pair_bodies(i) else { return true };
        let (Some(a), Some(b)) = (self.bodies.get(a), self.bodies.get(b)) else { return true };
        let relative = |doc: &Document| Some(mat_mul(&solidcraft_doc::mat_inverse(&Self::frame_in(a, doc).ok()?)?, &Self::frame_in(b, doc).ok()?));
        let (Some(p), Some(q)) = (relative(from), relative(to)) else { return true };
        placed_otherwise(&p, &q)
    }

    /// [`ContactGeometry::pair_moved`] of bodies `a` and `b`, where `from` and `to` place them.
    fn moved_between((a, b): (usize, usize), from: &[Mat], to: &[Mat]) -> bool {
        let relative = |f: &[Mat]| Some(mat_mul(&mat_inverse(f.get(a)?)?, f.get(b)?));
        let (Some(p), Some(q)) = (relative(from), relative(to)) else { return true };
        placed_otherwise(&p, &q)
    }

    /// Takes up the pairs the session's last drive found clear, where these are the very bodies it had,
    /// with no undo or redo since. Whether a pair is clear follows from the bodies and the frames that
    /// place its two ([`ContactGeometry::still_clear`] compares those): a body made anew, added or taken
    /// away leaves all of them behind. [`ContactGeometry::keep`] puts this drive's back; a drive that
    /// fails in its contact checks keeps none.
    pub(super) fn recall(&self, s: &Session) {
        let Some(kept) = s.contact_clear.lock().ok().map(|mut kept| std::mem::take(&mut *kept)) else { return };
        if kept.traversals == s.history_traversals()
            && kept.bodies.len() == self.bodies.len()
            && kept.bodies.iter().zip(&self.bodies).all(|(was, is)| was.matches(&is.body))
        {
            *self.cleared.borrow_mut() = kept.pairs;
        }
    }

    /// Keeps the pairs found clear for the session's next drive ([`ContactGeometry::recall`]).
    pub(super) fn keep(&self, s: &Session) {
        if let Ok(mut kept) = s.contact_clear.lock() {
            *kept = ClearPairs {
                traversals: s.history_traversals(),
                bodies: self.bodies.iter().map(|b| b.body.weak_identity()).collect(),
                pairs: self.cleared.take(),
            };
        }
    }

    /// Whether the pair of bodies was last decided and found clear with both where `frames` has them, to
    /// the bit: deciding it again would find the same. `spent` counts what that would take, so a drive runs
    /// out of its budgets where it would without what was kept; `false` where it would run out here, or
    /// where a search of the pair on its curved faces already did.
    fn still_clear(&self, (a, b): (usize, usize), frames: &[Mat], spent: &mut Spent) -> bool {
        let (Some(fa), Some(fb)) = (frames.get(a), frames.get(b)) else { return false };
        let cleared = self.cleared.borrow();
        let Some(at) = cleared.get(&(a, b)).filter(|at| same_bits(&at.frames.0, fa) && same_bits(&at.frames.1, fb)) else {
            return false;
        };
        let intersections = spent.intersections.saturating_add(at.took.intersections);
        let compared = spent.compared.saturating_add(at.took.compared);
        let curved = spent.curved.saturating_add(at.took.curved);
        if intersections > MAX_INTERSECTIONS || compared > MAX_COMPARED || curved > MAX_CURVED || spent.cut_short.contains(&(a, b)) {
            return false;
        }
        (spent.intersections, spent.compared, spent.curved) = (intersections, compared, curved);
        spent.cut_short.extend_from_slice(&at.took.cut_short);
        true
    }

    /// Notes that the pair of bodies was decided and found clear where `frames` has them, which took the
    /// drive's budgets from `before` to `spent`. Not where the pair was left to the solids for want of
    /// budget, which within it is decided on its outlines or its curved faces: past the outlines' or the
    /// curved faces' budget, or after a search of it that ran out of steps.
    fn found_clear(&self, (a, b): (usize, usize), frames: &[Mat], before: &Spent, spent: &Spent) {
        if let (Some(fa), Some(fb)) = (frames.get(a), frames.get(b))
            && spent.compared <= MAX_COMPARED
            && before.curved < MAX_CURVED
            && !before.cut_short.contains(&(a, b))
        {
            let took = Spent {
                intersections: spent.intersections.saturating_sub(before.intersections),
                compared: spent.compared.saturating_sub(before.compared),
                curved: spent.curved.saturating_sub(before.curved),
                cut_short: spent.cut_short.get(before.cut_short.len()..).unwrap_or_default().to_vec(),
            };
            self.cleared.borrow_mut().insert((a, b), ClearAt { frames: (*fa, *fb), took });
        }
    }

    fn bounds(&self, doc: &Document) -> Result<Aabb3> {
        self.bodies.iter().try_fold(Aabb3::EMPTY, |bounds, body| Ok(bounds.union(&Self::bounds_at(body, &Self::frame_in(body, doc)?))))
    }

    /// The box around `body`'s mesh where `frame` places it.
    fn bounds_at(body: &CachedBody, frame: &Mat) -> Aabb3 {
        body.mesh.positions.iter().map(|point| apply_point(frame, *point)).collect()
    }

    /// Which of the bodies the drive from `start` to `end` may move ([`carried`]). `changed`: the joints
    /// with another value at its end. `frames`: where each body is at the two ends.
    fn moving(
        &self,
        start: &Document,
        state: &ModelState,
        follows: &BTreeMap<u64, u64>,
        changed: &BTreeSet<u64>,
        frames: &[(Mat, Mat)],
    ) -> Vec<bool> {
        let moved = self.bodies.iter().zip(frames).filter(|(_, (from, to))| placed_otherwise(from, to));
        let moved: Vec<&[u64]> = moved.map(|(body, _)| body.path.as_slice()).collect();
        let carried = carried(start, state, follows, changed, &moved);
        self.bodies.iter().map(|body| body.path.iter().any(|id| carried.contains(id))).collect()
    }

    /// How many samples the motion from `start` to `end` needs at most, spaced evenly (no part passes
    /// through another between two, however far its joints carry it), and how many the sampling and
    /// transform budgets allow. A drive spaces its positions by how far the pairs really move
    /// ([`ContactGeometry::stretch_share`]), never closer than this. A drive reads it in two halves
    /// ([`ContactGeometry::drive_end`], [`ContactGeometry::samples_to`]), so that it need not keep the
    /// design it ends at; every test that drives with contact sets on checks the halves give this.
    pub(super) fn samples_within(&self, start: &Session, end: &Document) -> Result<(usize, usize)> {
        let start_doc = start.doc.active_assembly();
        let end_doc = end.active_assembly();
        let a = joints::joint_values(&start_doc.assembly);
        let b = joints::joint_values(&end_doc.assembly);
        let state = start.model.state();
        let (mut linear, mut angular, mut least, mut pivots) = (0.0, 0.0, f64::INFINITY, Vec::new());
        let mut changed = BTreeSet::new();
        for joint in start_doc.assembly.joints.iter().filter(|j| !j.suppressed) {
            for (index, _) in joint.kind.dofs().iter().enumerate() {
                let delta = (a.get(&joint.id).and_then(|q| q.get(index)).copied().unwrap_or(0.0)
                    - b.get(&joint.id).and_then(|q| q.get(index)).copied().unwrap_or(0.0))
                .abs();
                if delta != 0.0 {
                    changed.insert(joint.id);
                }
                if joint.kind.is_angle(index) {
                    angular += delta;
                    if delta == 0.0 {
                        continue;
                    }
                    least = least.min(delta);
                    for doc in [&*start_doc, &*end_doc] {
                        for (side, origin) in [&joint.a, &joint.b].into_iter().enumerate() {
                            let frame = doc.origin_world(&state, origin)?;
                            let frame = if side == 0 { joint.offset_frame_a(frame) } else { frame };
                            pivots.push(apply_point(&frame, Vec3::ZERO));
                        }
                    }
                } else {
                    linear += delta;
                }
            }
        }
        let frames =
            self.bodies.iter().map(|body| Ok((Self::frame_in(body, &start.doc)?, Self::frame_in(body, end)?))).collect::<Result<Vec<_>>>()?;
        let joints = JointsMove { linear, angular, least, pivots, changed };
        self.samples_of(start, &joints, &frames, &followed(&start_doc), |id, source| Some(Followed::read(end, &state, id, source)))
    }

    /// The samples [`ContactGeometry::samples_within`] gives for a move of the `joints` from `start` that takes
    /// the bodies between `frames`. `follows`: the occurrences placed after another one ([`followed`]);
    /// `end_of`: one of them, with the one it is placed after, at the end of the move.
    fn samples_of<F: std::borrow::Borrow<Followed>>(
        &self,
        start: &Session,
        joints: &JointsMove,
        frames: &[(Mat, Mat)],
        follows: &BTreeMap<u64, u64>,
        end_of: impl Fn(u64, u64) -> Option<F>,
    ) -> Result<(usize, usize)> {
        let JointsMove { linear, angular, least, pivots, changed } = joints;
        let (linear, angular) = (*linear, *angular);
        let state = start.model.state();
        // Only what moves, and what is near it, bounds how far a turn carries anything: a part that stands
        // still far away asks for no more samples (#42845), whatever joint or rigid group names it (#43398).
        let moving = self.moving(&start.doc.active_assembly(), &state, follows, changed, frames);
        let (mut carried, mut still) = (Vec::new(), Vec::new());
        for ((body, (from, to)), moving) in self.bodies.iter().zip(frames).zip(moving) {
            let own = Self::bounds_at(body, from).union(&Self::bounds_at(body, to));
            if !moving {
                still.push(own);
                continue;
            }
            // A mirror image or a pattern's copy goes as far as what it follows: it is measured there.
            let (mut own, mut at) = (own, body.path.first().copied());
            let (mut at_start, mut at_end) = (*from, *to);
            for _ in 0..follows.len() {
                let Some((id, &source)) = at.and_then(|id| Some((id, follows.get(&id)?))) else { break };
                let Some(end) = end_of(id, source) else { break };
                let Some([start_map, end_map]) = onto_source(&Followed::read(&start.doc, &state, id, source), end.borrow()) else { break };
                (at_start, at_end) = (mat_mul(&start_map, &at_start), mat_mul(&end_map, &at_end));
                own = Self::bounds_at(body, &at_start).union(&Self::bounds_at(body, &at_end));
                at = Some(source);
            }
            carried.push(own);
        }
        let radius = Reach::new(&carried, &still).radius(pivots, linear, angular - least, Aabb3::farthest_from);
        let required = ((linear + angular * (radius + linear)) / self.step).max(angular / 1_f64.to_radians()).ceil().max(1.0);
        if !required.is_finite() {
            return Err(limit(OUT_OF_SAMPLES));
        }
        let vertices: usize = self.bodies.iter().map(|body| body.mesh.positions.len()).sum();
        let allowed = MAX_SAMPLES.min(MAX_WORK / vertices.saturating_add(self.pairs.len()).max(1));
        Ok((required.min(usize::MAX as f64) as usize, allowed))
    }

    /// What [`ContactGeometry::samples_within`] reads of the design `end` a drive ends at, with the
    /// model `state` of its start: a drive keeps this, not the design, so that the design it puts back
    /// at the start is not shared and copied. `start`: the joints' values at the start
    /// ([`start_values`]), which say which joints turn and so whose pivots are read.
    pub(super) fn drive_end(&self, end: &Document, state: &ModelState, start: BTreeMap<u64, Vec<f64>>) -> DriveEnd {
        let end_doc = end.active_assembly();
        let values = joints::joint_values(&end_doc.assembly);
        let mut pivots = Vec::new();
        'joints: for (at, joint) in end_doc.assembly.joints.iter().enumerate().filter(|(_, j)| !j.suppressed) {
            if !(0..joint.kind.dofs().len()).any(|index| joint.kind.is_angle(index) && moved(&start, &values, joint.id, index) != 0.0) {
                continue;
            }
            let mut ends = [Vec3::ZERO; 2];
            for (side, origin) in [&joint.a, &joint.b].into_iter().enumerate() {
                match end_doc.origin_world(state, origin) {
                    Ok(frame) => ends[side] = apply_point(&if side == 0 { joint.offset_frame_a(frame) } else { frame }, Vec3::ZERO),
                    Err(e) => {
                        pivots.push((at, Err(e.into())));
                        break 'joints;
                    }
                }
            }
            pivots.push((at, Ok(ends)));
        }
        let mut frames = Vec::with_capacity(self.bodies.len());
        for body in &self.bodies {
            let frame = Self::frame_in(body, end);
            let read = frame.is_ok();
            frames.push(frame);
            if !read {
                break;
            }
        }
        let follows = followed(&end_doc);
        let mut read = BTreeMap::new();
        for body in &self.bodies {
            let mut at = body.path.first().copied();
            while let Some((id, &source)) = at.and_then(|id| Some((id, follows.get(&id)?)))
                && !read.contains_key(&id)
            {
                read.insert(id, Followed::read(end, state, id, source));
                at = Some(source);
            }
        }
        DriveEnd { from: start, values, pivots, frames, follows, followed: read }
    }

    /// [`ContactGeometry::samples_within`] of the move from `start` to the design `end` was read from, to the
    /// last bit, failing where it fails. `None` where what `end` kept need not be what the move needs, as the
    /// joints' values at `start` are not the ones it was read against, or other occurrences follow another
    /// one: the caller reads the move at once instead.
    pub(super) fn samples_to(&self, start: &Session, end: DriveEnd) -> Result<Option<(usize, usize)>> {
        let DriveEnd { from, values: b, pivots: mut end_pivots, frames: end_frames, follows, followed: end_followed } = end;
        let start_doc = start.doc.active_assembly();
        let a = joints::joint_values(&start_doc.assembly);
        #[cfg(test)]
        let covers = END_KEPT_COVERS.with(Cell::get);
        #[cfg(not(test))]
        let covers = true;
        if !covers || !same_values(&a, &from) || followed(&start_doc) != follows {
            return Ok(None);
        }
        let state = start.model.state();
        let (mut linear, mut angular, mut least, mut pivots) = (0.0, 0.0, f64::INFINITY, Vec::new());
        let mut changed = BTreeSet::new();
        for (at, joint) in start_doc.assembly.joints.iter().enumerate().filter(|(_, j)| !j.suppressed) {
            for (index, _) in joint.kind.dofs().iter().enumerate() {
                let delta = moved(&a, &b, joint.id, index);
                if delta != 0.0 {
                    changed.insert(joint.id);
                }
                if joint.kind.is_angle(index) {
                    angular += delta;
                    if delta == 0.0 {
                        continue;
                    }
                    least = least.min(delta);
                    for (side, origin) in [&joint.a, &joint.b].into_iter().enumerate() {
                        let frame = start_doc.origin_world(&state, origin)?;
                        let frame = if side == 0 { joint.offset_frame_a(frame) } else { frame };
                        pivots.push(apply_point(&frame, Vec3::ZERO));
                    }
                    // The values `end` was read against are these: its pivots are the ones read here.
                    let Some(i) = end_pivots.iter().position(|(j, _)| *j == at) else { return Ok(None) };
                    match &end_pivots[i].1 {
                        Ok(ends) => pivots.extend(ends),
                        Err(_) => return end_pivots.swap_remove(i).1.map(|_| None),
                    }
                } else {
                    linear += delta;
                }
            }
        }
        let frames =
            self.bodies.iter().zip(end_frames).map(|(body, end)| Ok((Self::frame_in(body, &start.doc)?, end?))).collect::<Result<Vec<_>>>()?;
        let joints = JointsMove { linear, angular, least, pivots, changed };
        self.samples_of(start, &joints, &frames, &follows, |id, _| end_followed.get(&id)).map(Some)
    }

    /// How much of what one stretch of a drive may move its pairs the move through the frames of `path`
    /// (its start, its end and any placements between, in order) takes: at most 1 for a stretch the
    /// checks at its two ends cover. `spacings`: how many of the drive's even spacings the stretch spans.
    /// Of each pair, how far one body moves against the other ([`ContactGeometry::relative_travel`],
    /// summed over the legs of the path), longer by `arc` for the turn on the way, over the gap between
    /// their exact boxes at the start plus the pair's travel in one even spacing, at most a step.
    /// Starting that gap apart, the two can pass into each other only in the stretch's last even
    /// spacing: a pair that passes in and out again between the two checks does so within one even
    /// spacing, which checking every even position can miss too, wherever they fall; and no point of
    /// one gets more than a step into the other, so none passes through a body four steps thick. That
    /// holds where the pair moves at an even pace through the stretch, as where one joint slides or
    /// turns one part against another; elsewhere the stretch is taken as smooth. A pair that does not
    /// move against the other takes nothing.
    pub(super) fn stretch_share(&self, path: &[&[Mat]], arc: f64, spacings: f64) -> f64 {
        let Some(from) = path.first() else { return 0.0 };
        #[cfg(test)]
        counts::stretch();
        // Two bodies that each stand where `from` has them all the way (a's frame there invertible) do not
        // move against each other: their travel is nought without measuring it. Of a set of many bodies
        // only a few of which move, only the pairs those few are in are measured.
        let still: Vec<bool> = (0..self.bodies.len())
            .map(|i| from.get(i).is_some_and(|f| path.iter().all(|p| p.get(i) == Some(f)) && mat_inverse(f).is_some()))
            .collect();
        let still = |i: &usize| still.get(*i).copied().unwrap_or(false);
        let mut most = 0.0_f64;
        for (a, b, ..) in self.pairs.iter().filter(|(a, b, ..)| !(still(a) && still(b))) {
            #[cfg(test)]
            counts::travelled();
            let mut travel = 0.0;
            for leg in path.windows(2) {
                let Some(t) = self.relative_travel((*a, *b), leg[0], leg[1]) else { return f64::INFINITY };
                travel += t;
            }
            if travel > 0.0 {
                let travel = travel * arc;
                let spacing = self.step.min(travel / spacings.max(1.0));
                most = most.max(travel / (spacing + self.box_gap((*a, *b), from)));
            }
        }
        most
    }

    /// The furthest a corner of the exact box of body `b` moves in the frame of body `a` from where
    /// `from` has the two to where `to` has them: as far as any point of `b` moves against `a`, for
    /// the two moved rigidly.
    pub(super) fn relative_travel(&self, (a, b): (usize, usize), from: &[Mat], to: &[Mat]) -> Option<f64> {
        let into_a = |f: &[Mat]| Some(mat_mul(&solidcraft_doc::mat_inverse(f.get(a)?)?, f.get(b)?));
        let (r0, r1) = (into_a(from)?, into_a(to)?);
        let local = &self.bodies.get(b)?.exact_box;
        let mut most = 0.0_f64;
        for c in 0..8 {
            let pick = |bit: usize, lo: f64, hi: f64| if c & bit == 0 { lo } else { hi };
            let corner = Vec3::new(pick(1, local.min.x, local.max.x), pick(2, local.min.y, local.max.y), pick(4, local.min.z, local.max.z));
            most = most.max(apply_point(&r0, corner).dist(apply_point(&r1, corner)));
        }
        Some(most)
    }

    /// The gap between the exact boxes of bodies `a` and `b` where `frames` has them, b's placed in a's
    /// frame: no point of either is nearer the other.
    fn box_gap(&self, (a, b): (usize, usize), frames: &[Mat]) -> f64 {
        let (Some(fa), Some(fb), Some(ba), Some(bb)) = (frames.get(a), frames.get(b), self.bodies.get(a), self.bodies.get(b)) else { return 0.0 };
        let Some(into_a) = solidcraft_doc::mat_inverse(fa) else { return 0.0 };
        box_distance(&ba.exact_box, &placed_box(&bb.exact_box, &mat_mul(&into_a, fb)))
    }

    /// The mesh of `body` placed by `frame`, and its box.
    fn placed(body: &CachedBody, frame: &Mat) -> (Mesh, Aabb3) {
        let positions = body.mesh.positions.iter().map(|p| apply_point(frame, *p)).collect();
        let mesh = Mesh { positions, triangles: body.mesh.triangles.clone(), ..Mesh::default() };
        let bounds = mesh.bounds();
        (mesh, bounds)
    }

    /// The pairs of bodies of set members that pass into each other in `s` (every pair, or the
    /// first found when `all` is false), decided on the exact bodies: their intersection holds
    /// volume. Bodies that only touch, such as a cam and its follower, share none. Only bodies
    /// whose exact boxes meet are looked at: two flat along one direction on their outlines, others on
    /// their curved faces, and what either leaves undecided, or cannot read, intersected; `spent` counts
    /// all three, and intersections are refused past the drive's budget. A pair whose two bodies stand where
    /// it was last decided and found clear, in this drive or the session's last one
    /// ([`ContactGeometry::recall`]), is not decided again.
    pub(super) fn overlaps(&self, s: &Session, spent: &mut Spent, all: bool) -> Result<Vec<Overlap>> {
        self.overlaps_among(&self.frames(s)?, None, spent, all, |_| true)
    }

    /// [`ContactGeometry::overlaps`] past `clear`, the frames of a placement where every pair was decided
    /// and found clear: a pair that stands as it stood there (parts fixed to each other, both still, or
    /// carried together) is as clear as it was there, and costs nothing. A pair left out is never more
    /// than the tolerance of [`placed_otherwise`] from where it was decided, however many checks leave it out.
    pub(super) fn overlaps_past(&self, s: &Session, clear: &[Mat], spent: &mut Spent, all: bool) -> Result<Vec<Overlap>> {
        self.overlaps_among(&self.frames(s)?, Some(clear), spent, all, |_| true)
    }

    /// [`ContactGeometry::overlaps`] of the pairs of bodies `among` takes, where `frames` has them.
    fn overlaps_among(
        &self,
        frames: &[Mat],
        clear: Option<&[Mat]>,
        spent: &mut Spent,
        all: bool,
        among: impl Fn((usize, usize)) -> bool,
    ) -> Result<Vec<Overlap>> {
        let boxes: Vec<Aabb3> = self.bodies.iter().zip(frames).map(|(b, f)| placed_box(&b.exact_box, f)).collect();
        let mut placed: Vec<Option<solidcraft_kernel::Body>> = vec![None; self.bodies.len()];
        let mut out = Vec::new();
        for pair in self.pairs.iter().filter(|(a, b, ..)| among((*a, *b))) {
            let (a, b, ..) = pair;
            let (Some(xa), Some(xb)) = (boxes.get(*a), boxes.get(*b)) else {
                return Err(limit("invalid contact geometry pair"));
            };
            if !xa.meets(xb) {
                continue;
            }
            if clear.is_some_and(|clear| !Self::moved_between((*a, *b), clear, frames)) {
                continue;
            }
            let before = spent.clone();
            if self.still_clear((*a, *b), frames, spent) {
                #[cfg(test)]
                self.check_still_clear(pair, frames, before, spent);
                continue;
            }
            #[cfg(test)]
            DECIDED.with(|c| c.set(c.get() + 1));
            match self.decide(pair, frames, spent, &mut placed)? {
                None => self.found_clear((*a, *b), frames, &before, spent),
                Some(overlap) => {
                    out.push(overlap);
                    if !all {
                        break;
                    }
                }
            }
        }
        Ok(out)
    }

    /// How a pair of bodies passes into each other where `frames` has them, as
    /// [`ContactGeometry::overlaps`] decides it; `None` when it is clear.
    fn decide(
        &self,
        (a, b, oa, ob): &Pair,
        frames: &[Mat],
        spent: &mut Spent,
        placed: &mut [Option<solidcraft_kernel::Body>],
    ) -> Result<Option<Overlap>> {
        let flat = self.flat_pair((*a, *b), frames);
        let not_flat = flat.is_none();
        let overlap = |met| Overlap { a: oa.1.clone(), b: ob.1.clone(), bodies: (*a, *b), met, not_flat };
        // Whether they do and in which layers, `None` where it is not told without the solids.
        let told = match &flat {
            Some(flat) => self.flat_overlap(flat, spent).map(|met| (!met.is_empty()).then_some(Some(met))),
            None => match self.curved_contact((*a, *b), frames, spent) {
                Some(CurvedContact::Clear { .. }) => Some(None),
                Some(CurvedContact::Overlap { .. }) => Some(Some(None)),
                Some(CurvedContact::Undecided) | None => None,
            },
        };
        if let Some(found) = told {
            return Ok(found.map(overlap));
        }
        spent.intersections = spent.intersections.saturating_add(1);
        if spent.intersections > MAX_INTERSECTIONS {
            return Err(limit(OUT_OF_INTERSECTIONS));
        }
        let undecided = |e: &dyn std::fmt::Display| {
            bad("contact.sweep", format!("whether {} and {} pass into each other could not be decided ({e})", oa.1, ob.1))
        };
        let (pa, pb) = (self.placed_body(*a, frames, placed)?, self.placed_body(*b, frames, placed)?);
        // SMLib's check of the shared part runs here: a part it refuses leaves the pair undecided.
        let Some(shared) = solidcraft_kernel::validating(solidcraft_kernel::Validation::EachStep, || {
            solidcraft_kernel::boolean(&pa, &pb, solidcraft_kernel::BoolOp::Intersect)
        })
        .0
        .map_err(|e| undecided(&e))?
        else {
            return Ok(None);
        };
        let volume = solidcraft_kernel::measure_mass(&shared).map_err(|e| undecided(&e))?.volume;
        Ok((volume > 0.0).then(|| overlap(None)))
    }

    /// Decides a pair [`ContactGeometry::still_clear`] leaves out all the same: it must be clear, and take of
    /// the budgets, from `before`, what was counted for it. The tests' own counts stay as they were.
    #[cfg(test)]
    fn check_still_clear(&self, pair: &Pair, frames: &[Mat], before: Spent, counted: &Spent) {
        let flat_pairs = FLAT_PAIRS.with(Cell::get);
        let mut spent = before;
        let found = self.decide(pair, frames, &mut spent, &mut vec![None; self.bodies.len()]);
        FLAT_PAIRS.with(|c| c.set(flat_pairs));
        LEFT_OUT.with(|c| c.set(c.get() + 1));
        let (a, b) = (&pair.2.1, &pair.3.1);
        assert!(matches!(found, Ok(None)), "{a} and {b} were left out as clear");
        assert_eq!(&spent, counted, "{a} and {b}");
    }

    /// How near outlines are taken as touching (mm): a millionth of the largest body, and no more than
    /// a thousandth of a millimetre, so that one large body does not keep the others apart.
    pub(super) fn touch_band(&self) -> f64 {
        (1e-6 * self.scale()).min(1e-3)
    }

    /// Two bodies as flat parts where `frames` has them; `None` when they are not both flat along one
    /// direction there.
    fn flat_pair(&self, (a, b): (usize, usize), frames: &[Mat]) -> Option<FlatPair<'_>> {
        #[cfg(test)]
        FLAT_PAIRS.with(|c| c.set(c.get() + 1));
        let (a, fa, b, fb) = (self.bodies.get(a)?, frames.get(a)?, self.bodies.get(b)?, frames.get(b)?);
        let pair = FlatPair::between(a.part(), fa, b.part(), fb);
        // Every test checks that it is the pair compared with every direction read.
        #[cfg(test)]
        counts::same_with_every_direction_read(pair.as_ref(), (a, fa), (b, fb));
        pair
    }

    /// The layers in which two flat parts pass into each other; `None` leaves it to the solids.
    fn flat_overlap(&self, pair: &FlatPair<'_>, spent: &mut Spent) -> Option<MetLayers> {
        spent.compared = spent.compared.saturating_add(pair.compared());
        if spent.compared > MAX_COMPARED { None } else { pair.overlap(self.touch_band()) }
    }

    /// Two bodies read as curved parts (the second only when the first is one); `None` when either is
    /// not.
    fn curved_pair(&self, (a, b): (usize, usize)) -> Option<(&Curved, &Curved)> {
        Some((self.bodies.get(a)?.curved()?, self.bodies.get(b)?.curved()?))
    }

    /// Two curved parts to be checked on their faces, one check more of the drive's ([`MAX_CURVED`]);
    /// `None` when they are not both curved parts, or past that budget.
    fn curved_check(&self, bodies: (usize, usize), spent: &mut Spent) -> Option<(&Curved, &Curved)> {
        if spent.curved >= MAX_CURVED {
            return None;
        }
        let pair = self.curved_pair(bodies)?;
        spent.curved += 1;
        Some(pair)
    }

    /// Two curved parts compared on their faces where `frames` has them; `None` (and undecided) leaves
    /// it to the solids, as do checks past the drive's budget, and those after a search of the pair that ran
    /// out of steps: the next, near there, would cost as much again and then be left to the solids too.
    fn curved_contact(&self, (a, b): (usize, usize), frames: &[Mat], spent: &mut Spent) -> Option<CurvedContact> {
        if spent.cut_short.contains(&(a, b)) {
            return None;
        }
        let (ca, cb) = self.curved_check((a, b), spent)?;
        let (found, through) = ca.contact_searched(frames.get(a)?, cb, frames.get(b)?, self.touch_band());
        #[cfg(test)]
        let through = through && !CUT_SHORT.with(Cell::get);
        if !through {
            spent.cut_short.push((a, b));
        }
        Some(found)
    }

    /// The gap between two curved parts where `frames` has them clear of each other, or a lower bound of
    /// it: where they are within the touch band, or their search ran out of steps. 0, so that the pair
    /// rests where it is, when the drive's checks are spent or the pair's search ran out too often.
    /// `None` when they are not both curved parts.
    ///
    /// Never the solids' distance: between nested or nearly matching round faces the kernel's can come
    /// out above the true one, and a step by it goes past the contact.
    fn curved_gap(&self, (a, b): (usize, usize), frames: &[Mat], spent: &mut Spent) -> Option<f64> {
        self.curved_pair((a, b))?;
        if spent.cut_short.iter().filter(|pair| **pair == (a, b)).count() >= MAX_CUT_SHORT {
            return Some(0.0);
        }
        let Some((ca, cb)) = self.curved_check((a, b), spent) else { return Some(0.0) };
        let (gap, through) = ca.gap_at_least(frames.get(a)?, cb, frames.get(b)?, self.touch_band()).unwrap_or((0.0, true));
        #[cfg(test)]
        let (gap, through) = if CUT_SHORT.with(Cell::get) { (0.5 * gap, false) } else { (gap, through) };
        if !through {
            spent.cut_short.push((a, b));
        }
        Some(gap)
    }

    /// Whether the bodies of `watched` stay clear of each other all the way from where `from` places
    /// them to where `to` does, where they are clear too. Flat parts only: the layers `hits` names, and
    /// bodies that are not flat at either end, are measured by [`ContactGeometry::gap`].
    fn clear_until(&self, from: &[Mat], to: &[Mat], watched: &[(usize, usize)], hits: &[Overlap]) -> Result<bool> {
        let none = MetLayers::default();
        for pair in watched {
            let (Some(a), Some(b)) = (self.flat_pair(*pair, from), self.flat_pair(*pair, to)) else { continue };
            let met = hits.iter().filter(|h| h.bodies == *pair).find_map(|h| h.met.as_ref()).unwrap_or(&none);
            if !a.apart_until(&b, met, self.travel_of(*pair, from, to)?) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The pairs `pairs` where `frames` has them, each found overlapping on outlines with its two bodies
    /// as flat parts there ([`ContactGeometry::flat_pair`]): made once for a placement whose gap and
    /// whether a move keeps its levels are both asked ([`ContactGeometry::at_rest`],
    /// [`ContactGeometry::close_in`]).
    fn flats_at<'p>(&self, frames: &'p [Mat], pairs: &'p [Overlap]) -> FlatsAt<'_, 'p> {
        FlatsAt { frames, pairs, flats: pairs.iter().map(|pair| pair.met.as_ref().and_then(|_| self.flat_pair(pair.bodies, frames))).collect() }
    }

    /// The gap between the bodies of `pair` where `frames` has them clear of each other: of flat parts
    /// (`flat`) between the layers that were found overlapping, where their outlines give it, of curved
    /// parts between their faces alone ([`ContactGeometry::curved_gap`]), else their exact distance
    /// ([`solidcraft_kernel::body_distance`]), less the meshes' chord tolerances where it could only be
    /// measured on the meshes, so the gap is never more than the bodies'.
    /// Between bodies that pass into each other it means nothing (a distance does not tell them
    /// from touching ones): it is asked only of placements known to be clear. With `levels_kept`, of
    /// moves that keep the levels flat parts share ([`ContactGeometry::keeps_levels`]): a gap no move
    /// of those comes nearer than, which another may ([`FlatPair::gap`]). With it, whether the pair keeps
    /// a stand-off ([`ContactGeometry::rest_band`]): flat parts, and those read on their curved faces.
    fn gap(
        &self,
        pair: &Overlap,
        flat: Option<&FlatPair<'_>>,
        frames: &[Mat],
        levels_kept: bool,
        placed: &mut [Option<solidcraft_kernel::Body>],
        spent: &mut Spent,
    ) -> Result<(f64, bool)> {
        let (a, b) = pair.bodies;
        let (Some(ca), Some(cb), Some(fa), Some(fb)) = (self.bodies.get(a), self.bodies.get(b), frames.get(a), frames.get(b)) else {
            return Err(limit("invalid contact geometry pair"));
        };
        if let Some(met) = &pair.met
            && let Some(flat) = flat
            && let Some(gap) = flat.gap(met, levels_kept)
        {
            return Ok((gap, true));
        }
        if pair.not_flat
            && let Some(gap) = self.curved_gap(pair.bodies, frames, spent)
        {
            return Ok((gap, true));
        }
        let (pa, pb) = (self.placed_body(a, frames, placed)?, self.placed_body(b, frames, placed)?);
        let mesh = |c: &CachedBody, f: &Mat| Mesh {
            positions: c.mesh.positions.iter().map(|p| apply_point(f, *p)).collect(),
            triangles: c.mesh.triangles.clone(),
            ..Mesh::default()
        };
        let (ma, mb) = (mesh(ca, fa), mesh(cb, fb));
        let (sa, sb) = (solidcraft_kernel::DistanceShape::new(&pa, &ma, ca.chord), solidcraft_kernel::DistanceShape::new(&pb, &mb, cb.chord));
        let Some(d) = solidcraft_kernel::body_distance(&sa, &sb, f64::INFINITY)? else {
            return Err(limit("invalid contact geometry pair"));
        };
        let gap = if d.exact { d.distance } else { d.distance - ca.chord - cb.chord };
        Ok((gap.max(0.0), pair.is_flat()))
    }

    /// Whether the flat parts of the pairs of `from` whose gap where it has them is taken between the
    /// levels they share ([`FlatPair::is_narrowed`]) stand between the same levels where `to` has them
    /// ([`FlatPair::keeps_levels`]).
    fn keeps_levels(&self, from: &FlatsAt<'_, '_>, to: &[Mat]) -> bool {
        from.pairs.iter().zip(&from.flats).filter(|(pair, _)| pair.met.is_some()).all(|(pair, here)| match here {
            Some(here) if here.is_narrowed() => self.flat_pair(pair.bodies, to).is_some_and(|there| here.keeps_levels(&there)),
            _ => true,
        })
    }

    /// The furthest a point of the bodies of `pairs` moves toward the other body of its pair
    /// from where `from` ([`ContactGeometry::frames`]) placed them to where `to` does
    /// (bounded by the two bodies' own furthest moves, each by the corners of its exact box,
    /// which a rigid move takes furthest).
    pub(super) fn pair_travel(&self, from: &[Mat], to: &[Mat], pairs: &[Overlap]) -> Result<f64> {
        pairs.iter().try_fold(0.0_f64, |most, pair| Ok(most.max(self.travel_of(pair.bodies, from, to)?)))
    }

    /// [`ContactGeometry::pair_travel`] of two bodies.
    fn travel_of(&self, (a, b): (usize, usize), from: &[Mat], to: &[Mat]) -> Result<f64> {
        let moved = |i: usize| -> Result<f64> {
            let (Some(body), Some(fa), Some(fb)) = (self.bodies.get(i), from.get(i), to.get(i)) else {
                return Err(limit("invalid contact geometry pair"));
            };
            let local = &body.exact_box;
            let mut most = 0.0_f64;
            for c in 0..8 {
                let pick = |bit: usize, lo: f64, hi: f64| if c & bit == 0 { lo } else { hi };
                let corner = Vec3::new(pick(1, local.min.x, local.max.x), pick(2, local.min.y, local.max.y), pick(4, local.min.z, local.max.z));
                most = most.max(apply_point(fa, corner).dist(apply_point(fb, corner)));
            }
            Ok(most)
        };
        Ok(moved(a)? + moved(b)?)
    }

    /// Where `s` places each body.
    pub(super) fn frames(&self, s: &Session) -> Result<Vec<Mat>> {
        self.frames_in(&s.doc)
    }

    /// Where the design `doc` places each body.
    pub(super) fn frames_in(&self, doc: &Document) -> Result<Vec<Mat>> {
        self.bodies.iter().map(|b| Self::frame_in(b, doc)).collect()
    }

    /// Body `i` placed by `frames`, made once per check.
    fn placed_body(&self, i: usize, frames: &[Mat], placed: &mut [Option<solidcraft_kernel::Body>]) -> Result<solidcraft_kernel::Body> {
        if let Some(Some(done)) = placed.get(i) {
            return Ok(done.clone());
        }
        let (Some(body), Some(frame)) = (self.bodies.get(i), frames.get(i)) else {
            return Err(limit("invalid contact geometry pair"));
        };
        let moved = solidcraft_kernel::transform_matrix(&body.body, *frame)?;
        if let Some(slot) = placed.get_mut(i) {
            *slot = Some(moved.clone());
        }
        Ok(moved)
    }

    /// The pairs of set members whose bodies pass through each other in `s`, with how deep the
    /// first two bodies found go (every pair, or the first found when `all` is false). `work`
    /// adds up the cost, refused past `budget`.
    pub(super) fn hits(&self, s: &Session, work: &mut usize, budget: usize, all: bool) -> Result<ContactHits> {
        let mut out: Vec<(Member, Member, f64)> = Vec::new();
        // The member pairs found so far (ordered key first).
        let mut found: BTreeSet<(MemberKey, MemberKey)> = BTreeSet::new();
        let mut undecided = BTreeSet::new();
        let mut booleans = MAX_INTERSECTIONS;
        let frames = self.frames(s)?;
        for (i, (_, _, oa, ob)) in self.pairs.iter().enumerate() {
            // Members already found colliding need no more of their bodies tested.
            let key = member_pair(&oa.0, &ob.0);
            if found.contains(&key) {
                continue;
            }
            let depth = self.depth(i, &frames, work, budget, None)?;
            // A bracket that does not decide (a face without a depth enclosure, or a depth at the
            // tolerance) leaves the pair to the exact test the drive uses: shared volume.
            let hit = if depth.lower > depth.tolerance {
                true
            } else if depth.upper <= depth.tolerance {
                false
            } else {
                match self.pair_volume(i, &s.doc, &mut booleans) {
                    Ok(volume) if volume.is_finite() => volume > 0.0,
                    _ => {
                        undecided.insert(key);
                        continue;
                    }
                }
            };
            if hit {
                undecided.remove(&key);
                found.insert(key);
                out.push(((**oa).clone(), (**ob).clone(), depth.lower));
                if !all {
                    break;
                }
            }
        }
        Ok((out, undecided.is_empty()))
    }

    /// Enclose each pair's starting depth, in pair order, at the sweep's resolution.
    pub(super) fn depths(&self, s: &Session, work: &mut usize, budget: usize, tolerance: Option<f64>) -> Result<Vec<ContactDepth>> {
        let frames = self.frames(s)?;
        (0..self.pairs.len()).map(|i| self.depth(i, &frames, work, budget, tolerance)).collect()
    }

    /// Enclose the depths of pairs the sweep still needs. Skipped pairs cost nothing.
    pub(super) fn depths_but(
        &self,
        s: &Session,
        work: &mut usize,
        budget: usize,
        tolerance: f64,
        skip: impl Fn(usize) -> bool,
    ) -> Result<Vec<Option<ContactDepth>>> {
        let frames = self.frames(s)?;
        (0..self.pairs.len()).map(|i| if skip(i) { Ok(None) } else { self.depth(i, &frames, work, budget, Some(tolerance)).map(Some) }).collect()
    }

    /// Whether the bodies of pair `i` stand in `to` as they stood in `from` but for a turn of one
    /// of them in its place ([`ContactGeometry::turned_between`]).
    pub(super) fn turned_in_place(&self, i: usize, from: &Document, to: &Document, tol: f64) -> bool {
        let Some((a, b, _, _)) = self.pairs.get(i) else { return false };
        let (Some(ba), Some(bb)) = (self.bodies.get(*a), self.bodies.get(*b)) else { return false };
        let placed = |doc: &Document| Some((Self::frame_in(ba, doc).ok()?, Self::frame_in(bb, doc).ok()?));
        let (Some(from), Some(to)) = (placed(from), placed(to)) else { return false };
        Self::turned_between((ba, bb), &from, &to, tol)
    }

    /// Whether two bodies stand where `to` has them as they stood where `from` had them, but for a
    /// turn of one of them about what it is round about (a shaft in its bearing, a ball in its
    /// socket): seen from the other body, its axis or its centre has not moved by more than `tol`,
    /// and a point off the axis is as far from it and as far along it. Such a turn leaves the pair's
    /// shape as it was, so it takes the bodies no nearer to each other and no further into each other.
    fn turned_between((a, b): (&CachedBody, &CachedBody), from: &(Mat, Mat), to: &(Mat, Mat), tol: f64) -> bool {
        // Where `mine` stands in the frame `theirs`.
        let seen = |mine: &Mat, theirs: &Mat| Some(mat_mul(&mat_inverse(theirs)?, mine));
        let turned = |body: &CachedBody, from: Option<Mat>, to: Option<Mat>| {
            let (Some(round), Some(x), Some(y)) = (body.round(), from, to) else { return false };
            match round {
                Round::Axis(on, dir) => cad_geom::affine::turned_about_axis(&x, &y, on, dir, body.size.max(1.0), tol),
                Round::Centre(c) => cad_geom::affine::turned_about_point(&x, &y, c, tol),
            }
        };
        turned(a, seen(&from.0, &from.1), seen(&to.0, &to.1)) || turned(b, seen(&from.1, &from.0), seen(&to.1, &to.0))
    }

    /// The set members pair `i` is between.
    pub(super) fn members(&self, i: usize) -> Option<(Member, Member)> {
        self.pairs.get(i).map(|(_, _, a, b)| ((**a).clone(), (**b).clone()))
    }

    /// How far the meshes of pair `i` may stray from their faces (see [`ContactGeometry::chord`]).
    pub(super) fn pair_chord(&self, i: usize) -> f64 {
        let chord = |b: usize| self.bodies.get(b).map_or(0.0, |b| b.chord);
        self.pairs.get(i).map_or(0.0, |(a, b, _, _)| chord(*a).max(chord(*b)))
    }

    /// Pair `i` alone (with the same bodies).
    pub(super) fn only(&self, i: usize) -> ContactGeometry {
        ContactGeometry {
            bodies: self.bodies.clone(),
            pairs: self.pairs.get(i).cloned().into_iter().collect(),
            step: self.step,
            measured: Measured::default(),
            cleared: Cleared::default(),
        }
    }

    /// Exact shared volume between the checked body pairs belonging to members `a` and `b`,
    /// placed as in `doc`, or why it was not worked out. Only bodies whose boxes overlap are
    /// intersected, at most `booleans` of them.
    pub(super) fn shared_volume(
        &self,
        doc: &Document,
        a: &MemberKey,
        b: &MemberKey,
        booleans: &mut usize,
        max_booleans: usize,
    ) -> std::result::Result<f64, String> {
        let target = member_pair(a, b);
        let mut total = 0.0;
        for (ia, ib, ma, mb) in &self.pairs {
            if member_pair(&ma.0, &mb.0) == target {
                total += self.bodies_volume((*ia, *ib), doc, booleans, max_booleans)?;
            }
        }
        Ok(total)
    }

    /// [`ContactGeometry::shared_volume`] of the bodies of pair `i` alone, counted against
    /// [`MAX_INTERSECTIONS`]: the exact test for a pair whose depth bracket does not decide.
    pub(super) fn pair_volume(&self, i: usize, doc: &Document, booleans: &mut usize) -> std::result::Result<f64, String> {
        let Some((a, b, _, _)) = self.pairs.get(i) else { return Err("invalid contact geometry pair".into()) };
        self.bodies_volume((*a, *b), doc, booleans, MAX_INTERSECTIONS)
    }

    /// The exact shared volume of bodies `ia` and `ib` placed as in `doc`: 0 when their boxes
    /// are apart, else one intersection taken from `booleans`.
    fn bodies_volume(&self, (ia, ib): (usize, usize), doc: &Document, booleans: &mut usize, max_booleans: usize) -> std::result::Result<f64, String> {
        let (Some(ba), Some(bb)) = (self.bodies.get(ia), self.bodies.get(ib)) else {
            return Ok(0.0);
        };
        let (Ok(fa), Ok(fb)) = (Self::frame_in(ba, doc), Self::frame_in(bb, doc)) else {
            return Ok(0.0);
        };
        let (xa, xb) = (world_box(ba.exact_box, &fa), world_box(bb.exact_box, &fb));
        if xa.max.x < xb.min.x || xb.max.x < xa.min.x || xa.max.y < xb.min.y || xb.max.y < xa.min.y || xa.max.z < xb.min.z || xb.max.z < xa.min.z {
            return Ok(0.0);
        }
        *booleans = booleans.checked_sub(1).ok_or_else(|| format!("the check's {max_booleans} body intersections ran out"))?;
        intersection_volume((&ba.body, fa), (&bb.body, fb))
            .map_err(|e| format!("the intersection of {} and {} could not be made ({e})", ba.name, bb.name))
    }

    /// Bracket the depth of the bodies of pair `i` in the given placement. A
    /// pair whose bodies stand where they stood when it was last measured, to the bit, is answered
    /// as it was then (a part held still while another moves): its work is counted all the same.
    fn depth(&self, i: usize, frames: &[Mat], work: &mut usize, budget: usize, tolerance: Option<f64>) -> Result<ContactDepth> {
        let Some((a, b, _, _)) = self.pairs.get(i) else { return Err(limit("invalid contact geometry pair")) };
        let (Some(ba), Some(bb), Some(fa), Some(fb)) = (self.bodies.get(*a), self.bodies.get(*b), frames.get(*a), frames.get(*b)) else {
            return Err(limit("invalid contact geometry pair"));
        };
        let tol = tolerance.unwrap_or(1e-4 * ba.size.max(bb.size).max(1.0));
        if let Some((depth, cost)) = self.measured.try_borrow().ok().and_then(|m| {
            m.get(&(*a, *b))
                .filter(|(xa, xb, depth, _)| same_bits(xa, fa) && same_bits(xb, fb) && depth.tolerance.to_bits() == tol.to_bits())
                .map(|k| (k.2, k.3))
        }) {
            if cost > budget.saturating_sub(*work) {
                *work = budget.saturating_add(1);
                return Err(limit(OUT_OF_COLLISION_WORK));
            }
            *work += cost;
            return Ok(depth);
        }
        let allowed = budget.saturating_sub(*work);
        let mut remaining = allowed;
        let depth = solidcraft_kernel::penetration_at(&ba.body, fa, &bb.body, fb, tol, &mut remaining);
        let cost = allowed.saturating_sub(remaining);
        #[cfg(test)]
        MEASURED.with(|c| c.set(c.get() + usize::from(cost > 0)));
        *work += cost;
        let depth = match depth? {
            Penetration::Bracket([lower, upper]) => ContactDepth { lower, upper, tolerance: tol },
            // No depth can be ruled in or out from this pair's geometry.
            Penetration::Undecided => ContactDepth { lower: 0.0, upper: f64::INFINITY, tolerance: tol },
            Penetration::WorkLimit => {
                *work = budget.saturating_add(1);
                return Err(limit(OUT_OF_COLLISION_WORK));
            }
            _ => return Err(limit("unsupported contact depth result")),
        };
        if let Ok(mut m) = self.measured.try_borrow_mut() {
            m.insert((*a, *b), (*fa, *fb, depth, cost));
        }
        Ok(depth)
    }
}

/// How near two set members come: the bodies under them nearest each other.
pub(super) struct Gap {
    pub(super) a: Member,
    pub(super) b: Member,
    /// Zero where they overlap or the gap is within the measurement's precision of zero.
    pub(super) mm: f64,
    /// The nearest points (world), on a's body and on b's.
    pub(super) at: (Vec3, Vec3),
    /// The bodies (indices in [`ContactGeometry`]) those points are on.
    pub(super) bodies: (usize, usize),
}

#[derive(Clone, Copy, Default)]
pub(super) struct GapAccuracy {
    used_mesh: bool,
    pub(super) error: f64,
}

impl GapAccuracy {
    pub(super) fn method(self) -> &'static str {
        if self.used_mesh { "mesh" } else { "brep" }
    }

    pub(super) fn include(&mut self, other: Self) {
        self.used_mesh |= other.used_mesh;
        self.error = self.error.max(other.error);
    }
}

pub(super) struct GapWork {
    /// Main's shared triangle and depth budget. Solid-gap polls are separate.
    pub(super) spent: usize,
    pub(super) accuracy: GapAccuracy,
    budget: usize,
    solid_polls: usize,
    solid_remaining: usize,
    /// Pairs of bodies (by index) whose solid search ran out: their triangles measure them for the
    /// rest of the sweep, which searching again at every position would only make slower.
    pub(super) given_up: GivenUp,
    /// Where a pair of bodies was last measured and found further apart than a cutoff: the frames
    /// that placed the two, and that cutoff. While one of them only turns in its place, the pair is
    /// as far apart as it was there and is not measured again.
    clear: BTreeMap<(usize, usize), ((Mat, Mat), f64)>,
}

/// Pairs of bodies, by their indices in a [`ContactGeometry`]. The geometries made from one
/// ([`ContactGeometry::take_pairs`], [`ContactGeometry::only`]) keep its indices.
pub(super) type GivenUp = BTreeSet<(usize, usize)>;

impl GapWork {
    pub(super) fn new(budget: usize) -> Self {
        Self {
            spent: 0,
            accuracy: GapAccuracy::default(),
            budget,
            solid_polls: SOLID_GAP_POLLS,
            solid_remaining: SWEEP_SOLID_GAP_POLLS,
            given_up: GivenUp::new(),
            clear: BTreeMap::new(),
        }
    }

    /// The same, with the pairs an earlier search over the same bodies gave up on.
    pub(super) fn after(given_up: GivenUp, budget: usize) -> Self {
        Self { given_up, ..Self::new(budget) }
    }
}

impl ContactGeometry {
    /// The gap between the nearest bodies of each pair of set members in `s`, up to
    /// `cutoff`, nearest first. The mesh traversal charges its work to the sweep budget.
    pub(super) fn gaps_within(&self, s: &Session, cutoff: f64, work: &mut GapWork) -> Result<Vec<Gap>> {
        self.gaps(s, cutoff, self.gap_precision(), false, work)
    }

    /// Find a contact for a stop. A single proved contact is sufficient.
    pub(super) fn contact_gap(&self, s: &Session, cutoff: f64, work: &mut GapWork) -> Result<Option<Gap>> {
        Ok(self.gaps(s, cutoff, self.gap_precision(), true, work)?.into_iter().next())
    }

    /// Report clearances with a target width of 10 µm per metre of body size.
    pub(super) fn reported_gaps(&self, s: &Session, work: &mut GapWork) -> Result<Vec<Gap>> {
        self.gaps(s, f64::INFINITY, self.scale() * 1e-5, false, work)
    }

    fn gaps(&self, s: &Session, cutoff: f64, precision: f64, any_contact: bool, work: &mut GapWork) -> Result<Vec<Gap>> {
        let frames = self.frames(s)?;
        let fallback = OnceCell::new();
        let mut nearest: BTreeMap<(MemberKey, MemberKey), Gap> = BTreeMap::new();
        let mut undecided = false;
        for (a, b, oa, ob) in &self.pairs {
            let key = member_pair(&oa.0, &ob.0);
            let closest = nearest.get(&key);
            if closest.is_some_and(|g| g.mm == 0.0) {
                continue;
            }
            let reach = closest.map_or(cutoff, |g| g.mm.min(cutoff));
            let (Some(ba), Some(bb), Some(fa), Some(fb)) = (self.bodies.get(*a), self.bodies.get(*b), frames.get(*a), frames.get(*b)) else {
                return Err(limit("invalid contact geometry pair"));
            };
            if let Some((from, beyond)) = work.clear.get(&(*a, *b))
                && *beyond >= reach
                && Self::turned_between((ba, bb), from, &(*fa, *fb), precision)
            {
                continue;
            }
            #[cfg(test)]
            counts::gap_measured();
            let searched = work.spent < work.budget && !work.given_up.contains(&(*a, *b));
            let allowance = if searched { work.solid_polls.min(work.solid_remaining) } else { 0 };
            let mut remaining = allowance;
            let solid_gap = solidcraft_kernel::solid_gap_at((&ba.body, fa), (&bb.body, fb), precision, reach, &mut remaining)?;
            // Count at least one poll for setting up a pair that had an allowance.
            if allowance > 0 {
                work.solid_remaining = work.solid_remaining.saturating_sub(allowance.saturating_sub(remaining).max(1));
            }
            let measured = match solid_gap {
                BodyGap::Within { distance, error, at: [pa, pb] } => {
                    work.accuracy.error = work.accuracy.error.max(error);
                    Some((distance, pa, pb))
                }
                BodyGap::Apart => None,
                BodyGap::WorkLimit => {
                    if allowance > 0 {
                        work.given_up.insert((*a, *b));
                        #[cfg(test)]
                        counts::solid_run_out();
                    }
                    let (placed, tris, trees) = fallback.get_or_init(|| {
                        let tris: Vec<OnceCell<Vec<[Vec3; 3]>>> = self.bodies.iter().map(|_| OnceCell::new()).collect();
                        let trees: Vec<OnceCell<Bvh>> = self.bodies.iter().map(|_| OnceCell::new()).collect();
                        (Placed::new(&self.bodies, &frames), tris, trees)
                    });
                    let (Some(ra), Some(rb)) = (placed.reach.get(*a), placed.reach.get(*b)) else {
                        return Err(limit("invalid contact geometry pair"));
                    };
                    if box_distance(ra, rb) > reach {
                        continue;
                    }
                    work.accuracy.include(GapAccuracy { used_mesh: true, error: ba.chord + bb.chord + precision });
                    let (Some((ma, bounds_a)), Some((mb, bounds_b))) = (placed.mesh(*a), placed.mesh(*b)) else {
                        return Err(limit("invalid contact geometry pair"));
                    };
                    if box_distance(bounds_a, bounds_b) > reach {
                        continue;
                    }
                    let tris_of =
                        |i: usize, mesh: &Mesh| Some(tris.get(i)?.get_or_init(|| mesh.triangles.iter().filter_map(|t| mesh.tri(t)).collect()));
                    let (Some(ta), Some(tb), Some(tree)) = (tris_of(*a, ma), tris_of(*b, mb), trees.get(*b)) else {
                        return Err(limit("invalid contact geometry pair"));
                    };
                    let tree = tree.get_or_init(|| {
                        work.spent = work.spent.saturating_add(tb.len());
                        Bvh::new(&tb.iter().map(tri_box).collect::<Vec<_>>())
                    });
                    match mesh_gap(ta, tb, tree, bounds_a, bounds_b, reach, &mut work.spent, work.budget) {
                        Err(e) if any_contact && ran_out(&e).is_some() => {
                            undecided = true;
                            if !nearest.is_empty() {
                                break;
                            }
                            continue;
                        }
                        gap => gap?,
                    }
                }
                _ => return Err(limit("unsupported body gap result")),
            };
            let Some((mm, pa, pb)) = measured else {
                work.clear.insert((*a, *b), ((*fa, *fb), reach));
                continue;
            };
            if closest.is_none_or(|g| mm <= g.mm) {
                nearest.insert(key, Gap { a: (**oa).clone(), b: (**ob).clone(), mm, at: (pa, pb), bodies: (*a, *b) });
            }
        }
        if undecided && nearest.is_empty() {
            return Err(limit(OUT_OF_GAP_WORK));
        }
        let mut out: Vec<Gap> = nearest.into_values().collect();
        out.sort_by(|x, y| x.mm.total_cmp(&y.mm));
        Ok(out)
    }

    /// Absolute gap accuracy, one eighth of the contact band used by the sweep.
    pub(super) fn gap_precision(&self) -> f64 {
        self.scale() * (1e-6 / 8.0)
    }

    /// The size of the largest body (at least 1 mm): what tolerances scale with.
    pub(super) fn scale(&self) -> f64 {
        self.bodies.iter().map(|b| b.size).fold(1.0, f64::max)
    }

    /// The furthest any point of the bodies moves between `from` and `to` (bounded by the
    /// corners of each body's box, which a rigid move takes furthest).
    pub(super) fn travel(&self, from: &Document, to: &Document) -> Result<f64> {
        let mut most = 0.0_f64;
        for body in &self.bodies {
            let (fa, fb) = (Self::frame_in(body, from)?, Self::frame_in(body, to)?);
            let local = body.mesh.bounds();
            for c in 0..8 {
                let pick = |bit: usize, lo: f64, hi: f64| if c & bit == 0 { lo } else { hi };
                let corner = Vec3::new(pick(1, local.min.x, local.max.x), pick(2, local.min.y, local.max.y), pick(4, local.min.z, local.max.z));
                most = most.max(apply_point(&fa, corner).dist(apply_point(&fb, corner)));
            }
        }
        Ok(most)
    }
}

/// A drive known clear at `lo`, whose bodies `hits` pass into each other at `hi`.
pub(super) struct Bracket {
    pub(super) lo: f64,
    pub(super) hi: f64,
    pub(super) hits: Vec<Overlap>,
}

impl ContactGeometry {
    /// Where the bodies a drive found passing into each other first touch, as a fraction of its way,
    /// and the pairs that do, closed in on from the clear side (conservative advancement): from a clear
    /// placement, a move in which no point of a pair goes further than the pair's gap keeps it clear.
    /// Only clear placements are measured, so no intersection is asked to tell touching bodies from
    /// overlapping ones within its tolerance. `place` puts `s` at a fraction; `s` stands at `bracket.hi`.
    /// A budget that runs out is an error ([`ran_out`]): of the way, only `bracket.lo` is known clear.
    ///
    /// Of flat parts only the layers that met are measured (a part lying on another has no gap to it,
    /// and still a way to go), so the way there is searched for others that met before.
    pub(super) fn first_contact(
        &self,
        s: &mut Session,
        place: &mut impl FnMut(&mut Session, f64),
        bracket: Bracket,
        spent: &mut Spent,
    ) -> Result<(f64, Vec<Overlap>)> {
        let Bracket { lo, hi, mut hits } = bracket;
        let mut hi = Arc::new(Stand { t: hi, frames: self.frames(s)? });
        let mut stand = |t: f64| -> Result<Arc<Stand>> {
            place(s, t);
            Ok(Arc::new(Stand { t, frames: self.frames(s)? }))
        };
        let mut lo = stand(lo)?;
        let watched: Vec<(usize, usize)> = hits.iter().filter(|h| h.is_flat()).map(|h| h.bodies).collect();
        let (mut advances, mut looks) = (MAX_ADVANCES, MAX_LOOKS);
        loop {
            let rest = self.close_in(&mut stand, lo.clone(), &hi, &hits, &mut advances, spent)?;
            if rest.t <= lo.t || watched.is_empty() {
                return Ok((rest.t, hits));
            }
            match self.met_before(&mut stand, (lo.clone(), rest.clone()), &watched, &hits, &mut looks, spent) {
                Ok(None) => return Ok((rest.t, hits)),
                Ok(Some((way, met))) => ((lo, hi), hits) = (way, met),
                // Out of a budget: the drive's to report, as at a sample.
                Err(e) if ran_out(&e).is_some() => return Err(e),
                // A pair could not be decided: nothing past `lo` is known clear.
                Err(_) => return Ok((lo.t, hits)),
            }
        }
    }

    /// How far from its contact a pair comes to rest when closed in on: the stand-off and the band within
    /// which closing in stops. Flat parts and those read on their curved faces (`stands_off`,
    /// [`ContactGeometry::gap`]) come to rest just out of the touch band, where the next drive finds them
    /// clear by their distance alone. A curved pair keeps the stand-off also where its gap is a lower bound
    /// only; else it would leave its rest for the band.
    fn rest_band(&self, stands_off: bool) -> (f64, f64) {
        let touch = self.touch_band();
        if stands_off { (1.5 * touch, 0.5 * touch) } else { (0.0, 1e-9 * self.scale()) }
    }

    /// How far the pairs of `at` still have to go until the first of them comes to rest: the least of
    /// what each has, its own gap less its own stand-off. `None` where one is there: no move toward the
    /// contact is left, whatever the others have.
    fn room(&self, at: &FlatsAt<'_, '_>, levels_kept: bool, spent: &mut Spent) -> Result<Option<f64>> {
        let mut placed: Vec<Option<solidcraft_kernel::Body>> = vec![None; self.bodies.len()];
        let (mut least, mut resting) = (f64::INFINITY, false);
        for (pair, flat) in at.pairs.iter().zip(&at.flats) {
            let (gap, stands_off) = self.gap(pair, flat.as_ref(), at.frames, levels_kept, &mut placed, spent)?;
            let (stand_off, near) = self.rest_band(stands_off);
            let room = gap - stand_off;
            resting |= room <= near;
            least = least.min(room);
        }
        Ok((!resting).then_some(least))
    }

    /// Whether `hits` are at rest at `frames`, as near their contact as closing in toward `to` brings them:
    /// closing in from there does not advance. The gap is taken as closing in takes it at its start.
    pub(super) fn at_rest(&self, frames: &[Mat], to: &[Mat], hits: &[Overlap], spent: &mut Spent) -> Result<bool> {
        #[cfg(test)]
        counts::rest();
        let here = self.flats_at(frames, hits);
        let kept = self.keeps_levels(&here, to);
        Ok(self.room(&here, kept, spent)?.is_none())
    }

    /// The last placement from `at` toward `hi` at which `hits` are known clear, next to their contact.
    fn close_in(
        &self,
        stand: &mut impl FnMut(f64) -> Result<Arc<Stand>>,
        mut at: Arc<Stand>,
        hi: &Stand,
        hits: &[Overlap],
        advances: &mut usize,
        spent: &mut Spent,
    ) -> Result<Arc<Stand>> {
        while *advances > 0 {
            *advances -= 1;
            // The flat parts where `at` has them, made once for every measure of them below.
            let here = self.flats_at(&at.frames, hits);
            // A gap taken between the levels flat parts share holds for moves that keep them, so for a
            // step only where both its ends do (a drive can curve: `hi` keeping them does not tell).
            let mut kept = self.keeps_levels(&here, &hi.frames);
            let Some(mut gap) = self.room(&here, kept, spent)? else { break };
            // The furthest step whose move stays within the gap: guessed from the move to `hi` (nearly
            // proportional over a sample), then halved until it does.
            let whole = self.pair_travel(&at.frames, &hi.frames, hits)?;
            let mut step = if whole > 0.0 { (hi.t - at.t) * (0.5 * gap / whole).min(1.0) } else { hi.t - at.t };
            let mut next = None;
            for _ in 0..64 {
                let there = stand(at.t + step)?;
                if kept && !self.keeps_levels(&here, &there.frames) {
                    kept = false;
                    match self.room(&here, false, spent)? {
                        Some(room) => gap = room,
                        None => break,
                    }
                }
                if self.pair_travel(&at.frames, &there.frames, hits)? < gap {
                    next = Some(there);
                    break;
                }
                step *= 0.5;
            }
            drop(here);
            match next {
                Some(there) if there.t > at.t => at = there,
                _ => break,
            }
        }
        Ok(at)
    }

    /// Where bodies of `watched` pass into each other on `way`, clear at its start: the stretch from a
    /// clear placement before that to one where they do, and the pairs. Looks at the middle of the widest
    /// stretch in which the gaps at its ends leave room for it, until there is none or `looks` run out.
    fn met_before(
        &self,
        stand: &mut impl FnMut(f64) -> Result<Arc<Stand>>,
        way: Stretch,
        watched: &[(usize, usize)],
        hits: &[Overlap],
        looks: &mut usize,
        spent: &mut Spent,
    ) -> Result<Option<(Stretch, Vec<Overlap>)>> {
        let mut found = |at: &Stand| self.overlaps_among(&at.frames, None, spent, true, |pair| watched.contains(&pair));
        let met = found(&way.1)?;
        if !met.is_empty() {
            return Ok(Some((way, met)));
        }
        // The stretches not known clear, in order along the way.
        let mut open: Vec<Stretch> = Vec::new();
        let (mut at, mut halves) = (0, vec![way]);
        loop {
            for (a, b) in halves {
                if !self.clear_until(&a.frames, &b.frames, watched, hits)? {
                    open.insert(at, (a, b));
                    at += 1;
                }
            }
            let wider = |i: usize, j: usize| if open.get(j).map(|(a, b)| b.t - a.t) > open.get(i).map(|(a, b)| b.t - a.t) { j } else { i };
            let Some(widest) = (0..open.len()).reduce(wider).filter(|_| *looks > 0) else { return Ok(None) };
            *looks -= 1;
            let first = open.first().map(|(a, _)| a.clone());
            let (a, b) = open.remove(widest);
            let middle = stand(0.5 * (a.t + b.t))?;
            let met = found(&middle)?;
            if !met.is_empty() {
                return Ok(Some(((first.unwrap_or(a), middle), met)));
            }
            (at, halves) = (widest, vec![(a, middle.clone()), (middle, b)]);
        }
    }
}

/// The box holding `local` placed by `frame` (its corners' box: a rigid motion keeps the box's
/// contents inside it).
fn placed_box(local: &Aabb3, frame: &Mat) -> Aabb3 {
    let mut world = Aabb3::EMPTY;
    for c in 0..8 {
        let pick = |bit: usize, lo: f64, hi: f64| if c & bit == 0 { lo } else { hi };
        world.add(apply_point(
            frame,
            Vec3::new(pick(1, local.min.x, local.max.x), pick(2, local.min.y, local.max.y), pick(4, local.min.z, local.max.z)),
        ));
    }
    world
}

fn tri_box(t: &[Vec3; 3]) -> Aabb3 {
    let mut b = Aabb3::EMPTY;
    for p in t {
        b.add(*p);
    }
    b
}

/// The distance between two boxes (0 where they overlap).
fn box_distance(a: &Aabb3, b: &Aabb3) -> f64 {
    let axis = |a0: f64, a1: f64, b0: f64, b1: f64| (b0 - a1).max(a0 - b1).max(0.0);
    let (x, y, z) = (axis(a.min.x, a.max.x, b.min.x, b.max.x), axis(a.min.y, a.max.y, b.min.y, b.max.y), axis(a.min.z, a.max.z, b.min.z, b.max.z));
    (x * x + y * y + z * z).sqrt()
}

/// The gap between meshes `a` and `b` (their triangles; `tree` over b's) and their nearest
/// points, when within `cutoff` (None: farther). 0 where their surfaces cross, and where one
/// lies wholly inside the other.
#[allow(clippy::too_many_arguments)]
fn mesh_gap(
    a: &[[Vec3; 3]],
    b: &[[Vec3; 3]],
    tree: &Bvh,
    ba: &Aabb3,
    bb: &Aabb3,
    cutoff: f64,
    work: &mut usize,
    budget: usize,
) -> Result<Option<(f64, Vec3, Vec3)>> {
    let mut best: Option<(f64, Vec3, Vec3)> = None;
    // An upper bound to prune with when there is no limit: a vertex of each near the other.
    let mut bound = cutoff;
    if !bound.is_finite() {
        let centre = bb.center();
        let near = |list: &[[Vec3; 3]], to: Vec3| list.iter().map(|t| t[0]).min_by(|p, q| p.dist(to).total_cmp(&q.dist(to)));
        if let Some(pa) = near(a, centre)
            && let Some(pb) = near(b, pa)
        {
            *work = work.saturating_add(a.len() + b.len());
            bound = pa.dist(pb);
            best = Some((bound, pa, pb));
        }
    }
    for ta in a {
        let box_a = tri_box(ta);
        if box_distance(&box_a, bb) > bound {
            continue;
        }
        // Both callbacks read the bound the other tightens.
        let (visits, shared) = (Cell::new(0usize), Cell::new(bound));
        tree.visit(
            |node| {
                visits.set(visits.get() + 1);
                box_distance(node, &box_a) <= shared.get()
            },
            |j| {
                let Some(tb) = b.get(j as usize) else { return };
                visits.set(visits.get() + 8);
                let (d, pa, pb) = tri_distance(ta, tb);
                if d <= shared.get() && best.is_none_or(|(x, _, _)| d < x) {
                    shared.set(d);
                    best = Some((d, pa, pb));
                }
            },
        );
        bound = shared.get();
        let visits = visits.get();
        *work = work.saturating_add(visits);
        if *work > budget {
            return Err(limit(OUT_OF_GAP_WORK));
        }
        if bound <= 0.0 {
            return Ok(best);
        }
    }
    // Wholly inside, no surface crossing: a vertex of one inside the other.
    let overlap =
        ba.min.x <= bb.max.x && bb.min.x <= ba.max.x && ba.min.y <= bb.max.y && bb.min.y <= ba.max.y && ba.min.z <= bb.max.z && bb.min.z <= ba.max.z;
    if overlap {
        *work = work.saturating_add(a.len() + b.len());
        for (p, other) in [(a.first().map(|t| t[0]), b), (b.first().map(|t| t[0]), a)] {
            if let Some(p) = p
                && super::inside(p, other)
            {
                return Ok(Some((0.0, p, p)));
            }
        }
    }
    Ok(best.filter(|(d, _, _)| *d <= cutoff))
}

/// The distance between triangles `a` and `b`, with their nearest points (0 where they cross).
fn tri_distance(a: &[Vec3; 3], b: &[Vec3; 3]) -> (f64, Vec3, Vec3) {
    for (x, y) in [(a, b), (b, a)] {
        for i in 0..3 {
            if let (Some(p), Some(q)) = (x.get(i), x.get((i + 1) % 3))
                && let Some(hit) = segment_hits_triangle(*p, *q, y)
            {
                return (0.0, hit, hit);
            }
        }
    }
    let mut best = (f64::INFINITY, a[0], b[0]);
    let mut keep = |pa: Vec3, pb: Vec3| {
        let d = pa.dist(pb);
        if d < best.0 {
            best = (d, pa, pb);
        }
    };
    for p in a {
        keep(*p, super::closest(*p, b[0], b[1], b[2]));
    }
    for q in b {
        keep(super::closest(*q, a[0], a[1], a[2]), *q);
    }
    for i in 0..3 {
        for j in 0..3 {
            let (pa, pb) = segment_closest(a[i], a[(i + 1) % 3], b[j], b[(j + 1) % 3]);
            keep(pa, pb);
        }
    }
    best
}

/// Where the segment `p`→`q` hits triangle `t` (endpoints count), if it crosses its plane.
pub(super) fn segment_hits_triangle(p: Vec3, q: Vec3, t: &[Vec3; 3]) -> Option<Vec3> {
    let d = q - p;
    let (e1, e2) = (t[1] - t[0], t[2] - t[0]);
    let h = d.cross(e2);
    let det = e1.dot(h);
    // Parallel (or degenerate): the vertex and edge distances answer it.
    if det.abs() < 1e-12 * e1.len().max(1e-300) * e2.len().max(1e-300) * d.len().max(1e-300) {
        return None;
    }
    let f = 1.0 / det;
    let sv = p - t[0];
    let u = f * sv.dot(h);
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let qv = sv.cross(e1);
    let v = f * d.dot(qv);
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let along = f * e2.dot(qv);
    (0.0..=1.0).contains(&along).then(|| p + d * along)
}

/// The nearest points of segments p1q1 and p2q2.
fn segment_closest(p1: Vec3, q1: Vec3, p2: Vec3, q2: Vec3) -> (Vec3, Vec3) {
    let (d1, d2, r) = (q1 - p1, q2 - p2, p1 - p2);
    let (a, e, f) = (d1.dot(d1), d2.dot(d2), d2.dot(r));
    let eps = 1e-24;
    let (s, t) = if a <= eps && e <= eps {
        (0.0, 0.0)
    } else if a <= eps {
        (0.0, (f / e).clamp(0.0, 1.0))
    } else {
        let c = d1.dot(r);
        if e <= eps {
            ((-c / a).clamp(0.0, 1.0), 0.0)
        } else {
            let b = d1.dot(d2);
            let denom = a * e - b * b;
            let mut s = if denom > eps * a * e { ((b * f - c * e) / denom).clamp(0.0, 1.0) } else { 0.0 };
            let mut t = (b * s + f) / e;
            if t < 0.0 {
                t = 0.0;
                s = (-c / a).clamp(0.0, 1.0);
            } else if t > 1.0 {
                t = 1.0;
                s = ((b - c) / a).clamp(0.0, 1.0);
            }
            (s, t)
        }
    };
    (p1 + d1 * s, p2 + d2 * t)
}

#[cfg(test)]
thread_local! {
    /// How many occurrences [`bodies_under`] read to find those placed in each component (tests).
    static OCCURRENCES_READ: Cell<usize> = const { Cell::new(0) };
}

#[cfg(test)]
thread_local! {
    /// Pairs [`ContactGeometry::depth`] measured on the exact bodies (tests).
    static MEASURED: Cell<usize> = const { Cell::new(0) };
    /// Pairs of bodies [`ContactGeometry::flat_pair`] made flat parts of where they stand (tests).
    static FLAT_PAIRS: Cell<usize> = const { Cell::new(0) };
    /// Whether every search on curved faces is taken as out of steps, with half the gap found (tests).
    static CUT_SHORT: Cell<bool> = const { Cell::new(false) };
    /// Pairs [`ContactGeometry::overlaps`] decided on their outlines or solids (tests).
    static DECIDED: Cell<usize> = const { Cell::new(0) };
    /// Pairs [`ContactGeometry::overlaps`] left out where they were found clear before (tests).
    static LEFT_OUT: Cell<usize> = const { Cell::new(0) };
}

/// Counts for tests: positions drives checked and placed, and a smaller check budget a test sets.
#[cfg(test)]
pub(crate) mod counts {
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;
    use std::sync::{Arc, OnceLock};

    use solidcraft_feature_contact::{Directions, FlatPair, Part};

    use super::{CachedBody, Mat, Outlines};

    /// Bodies' directions, all read, by where what a geometry has read of the body is held (with it, so that
    /// it stays there).
    type ReadWhole = HashMap<*const OnceLock<Directions>, (Outlines, Arc<Directions>)>;

    thread_local! {
        /// Whether every direction of a body is read with the first.
        static EVERY: Cell<bool> = const { Cell::new(false) };
        static READ_WHOLE: RefCell<ReadWhole> = RefCell::default();
        /// Where drives placed their joints, while a test asks for it ([`way_of`]).
        static WAY: RefCell<Option<Vec<u64>>> = const { RefCell::new(None) };
        /// What each drive used of its budgets ([`take_spent`]).
        static SPENT: RefCell<Vec<(usize, usize, usize, usize)>> = const { RefCell::new(Vec::new()) };
        /// Positions drives checked for contact.
        static CHECKED: Cell<usize> = const { Cell::new(0) };
        /// The most positions one drive may check for this test's thread: what the budgets allow
        /// unless a test sets fewer.
        static CHECKS: Cell<Option<usize>> = const { Cell::new(None) };
        /// Middles of stretches drives placed (and did not check).
        static MIDDLES: Cell<usize> = const { Cell::new(0) };
        /// Positions drives checked between a clear position and one found passing in.
        static NARROWED: Cell<usize> = const { Cell::new(0) };
        /// Stretches of drives judged by how far their pairs move, and the pairs whose travel was measured
        /// for them.
        static STRETCHES: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
        /// Gaps measured to tell whether pairs are at rest.
        static RESTS: Cell<usize> = const { Cell::new(0) };
        /// Solid gap searches that used up their allowance and left the pair to its triangles.
        static SOLID_RUN_OUTS: Cell<usize> = const { Cell::new(0) };
        /// Pairs of bodies whose gap was measured, on their solids or their triangles.
        static GAPS_MEASURED: Cell<usize> = const { Cell::new(0) };
    }

    /// Has every direction of a body read with the first, or each when a pair first needs it.
    pub(crate) fn read_every_direction(on: bool) {
        EVERY.with(|c| c.set(on));
    }

    pub(crate) fn every_direction() -> bool {
        EVERY.with(Cell::get)
    }

    /// Asserts that `pair` is of the directions the two are compared along with every direction of both read.
    pub(super) fn same_with_every_direction_read(pair: Option<&FlatPair>, (a, fa): (&CachedBody, &Mat), (b, fb): (&CachedBody, &Mat)) {
        let every = |body: &CachedBody| {
            READ_WHOLE.with(|kept| {
                let mut kept = kept.borrow_mut();
                let (_, every) = kept.entry(Arc::as_ptr(&body.outlines)).or_insert_with(|| {
                    let every = Directions::of(&body.body);
                    Part { body: &body.body, directions: &every }.outlines().count();
                    (body.outlines.clone(), Arc::new(every))
                });
                every.clone()
            })
        };
        let (da, db) = (every(a), every(b));
        let whole = FlatPair::between(Part { body: &a.body, directions: &da }, fa, Part { body: &b.body, directions: &db }, fb);
        match (pair, &whole) {
            (None, None) => {}
            (Some(pair), Some(whole)) => assert!(pair.keeps_levels(whole), "{} and {}", a.name, b.name),
            _ => panic!("{} and {}: compared {}, with every direction read {}", a.name, b.name, pair.is_some(), whole.is_some()),
        }
    }

    /// A drive places its joints at `t` of its way.
    pub(crate) fn placed_at(t: f64) {
        WAY.with_borrow_mut(|way| way.iter_mut().for_each(|way| way.push(t.to_bits())));
    }

    /// Where the drives `f` makes place their joints, in turn, to the bit, and what it gives.
    pub(crate) fn way_of<T>(f: impl FnOnce() -> T) -> (Vec<u64>, T) {
        WAY.set(Some(Vec::new()));
        let out = f();
        (WAY.take().unwrap_or_default(), out)
    }

    pub(in crate::cmd::motion) fn spent(checked: usize, spent: &super::Spent) {
        SPENT.with_borrow_mut(|all| all.push((checked, spent.intersections, spent.compared, spent.curved)));
    }

    /// What each drive since the last call used of its budgets: positions checked, intersections, segments
    /// compared, checks on curved faces.
    pub(crate) fn take_spent() -> Vec<(usize, usize, usize, usize)> {
        SPENT.take()
    }

    pub(crate) fn solid_run_out() {
        SOLID_RUN_OUTS.with(|c| c.set(c.get() + 1));
    }

    /// Solid gap searches that used up their allowance since the last call.
    pub(crate) fn take_solid_run_outs() -> usize {
        SOLID_RUN_OUTS.with(|c| c.replace(0))
    }

    pub(crate) fn gap_measured() {
        GAPS_MEASURED.with(|c| c.set(c.get() + 1));
    }

    /// Pairs of bodies whose gap was measured since the last call.
    pub(crate) fn take_gaps_measured() -> usize {
        GAPS_MEASURED.with(|c| c.replace(0))
    }

    pub(crate) fn stretch() {
        STRETCHES.with(|c| c.set((c.get().0 + 1, c.get().1)));
    }

    pub(crate) fn travelled() {
        STRETCHES.with(|c| c.set((c.get().0, c.get().1 + 1)));
    }

    /// Stretches judged, and the pairs measured for them, since the last call.
    pub(crate) fn take_stretches() -> (usize, usize) {
        STRETCHES.with(|c| c.replace((0, 0)))
    }

    pub(crate) fn rest() {
        RESTS.with(|c| c.set(c.get() + 1));
    }

    /// Gaps measured to tell whether pairs are at rest since the last call.
    pub(crate) fn take_rests() -> usize {
        RESTS.with(|c| c.replace(0))
    }

    pub(crate) fn checked() {
        CHECKED.with(|c| c.set(c.get() + 1));
    }

    /// Positions drives checked for contact since the last call.
    pub(crate) fn take_checked() -> usize {
        CHECKED.with(|c| c.replace(0))
    }

    pub(crate) fn narrowed() {
        NARROWED.with(|c| c.set(c.get() + 1));
    }

    /// Positions drives checked between a clear position and one found passing in since the last call.
    pub(crate) fn take_narrowed() -> usize {
        NARROWED.with(|c| c.replace(0))
    }

    pub(crate) fn middle() {
        MIDDLES.with(|c| c.set(c.get() + 1));
    }

    /// Middles of stretches drives placed since the last call.
    pub(crate) fn take_middles() -> usize {
        MIDDLES.with(|c| c.replace(0))
    }

    /// Lets a drive check at most `n` positions (`None`: what the budgets allow).
    pub(crate) fn checks(n: Option<usize>) {
        CHECKS.with(|c| c.set(n));
    }

    /// `allowed`, or fewer where a test set fewer.
    pub(crate) fn checks_allowed(allowed: usize) -> usize {
        CHECKS.with(|c| c.get()).map_or(allowed, |n| n.min(allowed))
    }
}

#[cfg(test)]
#[path = "contact_sweep_tests.rs"]
mod tests;
