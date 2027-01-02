//! Threads: the cosmetic thread on a cylindrical face, and the modelled
//! thread's groove cut along a helix. The thread is the kernel's thread service's reading of its
//! designation ([`crate::thread_forms`]): its size, sides, classes, drill and groove. A modelled
//! thread first sets its face to the thread's own size ([`sized_face`]), then cuts its groove. A
//! modelled thread of a design saved before then keeps its face as drawn, cut as it was made, until
//! it is edited ([`ThreadAsk::face_as_drawn`], [`narrowed_bore`]). A Thread of a design saved before
//! threads saved their series, whose designation is a text parameter or expression, takes its series
//! from the words that designation comes to on each rebuild until it is edited (its
//! `series_from_designation`, [`crate::thread_forms::formless_series`]).

use super::*;
use crate::thread_forms::{self as forms, ScrewThread, SteepFlank, ThreadGroove, ThreadGroup, ThreadHand, ThreadItem, ThreadTip};
use cad_geom::det::DetMath;
use solidcraft_kernel::threads::TipStandard;

/// A thread: on which cylinder, its thread, and the threaded part of the axis.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThreadInfo {
    pub feature: u64,
    pub body: String,
    /// The thread's designation: a Unified callout as written, in single spaces and capitals
    /// (`0.25-32 UNEF-3A`); one that gives its lead as written (`Tr40x14(P7)`); else the thread
    /// service's spelling of the size, with the class and hand written after it (`M8x1.25-5g6g`
    /// is `M8-5g6g`), and with none given the service's spelling of the size that fits.
    pub designation: String,
    pub major_diameter: f64,
    /// Radius of the actual cylindrical face when the cosmetic thread is evaluated (0 in a
    /// state saved without it: the cosmetic display then leaves the thread out).
    #[serde(default)]
    pub radius: f64,
    pub pitch: f64,
    pub internal: bool,
    pub axis_point: Vec3,
    pub axis: UnitVec3,
    /// Threaded part along the axis from `axis_point`.
    pub start: f64,
    pub end: f64,
    /// The series the thread stands in, an item of the thread service's catalogue.
    #[serde(default = "crate::thread_forms::default_series")]
    pub series: ThreadItem,
    /// The thread's tolerance class as written (a Thread's `class`, a tapped hole's
    /// `thread_class`); none: no class given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
    #[serde(default)]
    pub hand: ThreadHand,
    #[serde(default = "crate::thread_forms::one_start")]
    pub starts: u32,
}

impl ThreadInfo {
    /// This record carried by a rigid motion `m` of its body (a plain move): its axis moved with the
    /// body, everything else kept. None when `m` does not give a finite axis.
    pub(crate) fn moved(&self, m: &crate::Mat) -> Option<ThreadInfo> {
        let axis = crate::apply_vector(m, *self.axis).unit()?;
        let axis_point = crate::apply_point(m, self.axis_point);
        axis_point.is_finite().then(|| ThreadInfo { axis_point, axis, ..self.clone() })
    }

    /// Whether two cosmetic thread markings agree on every field, bit for bit (distinguishing
    /// `0.0` from `-0.0`). Every field is destructured so a new one cannot be left out.
    pub(crate) fn same_bits(&self, other: &Self) -> bool {
        let numbers = |t: &Self| {
            let ThreadInfo {
                feature: _,
                body: _,
                designation: _,
                major_diameter,
                radius,
                pitch,
                internal: _,
                axis_point,
                axis,
                start,
                end,
                series: _,
                class: _,
                hand: _,
                starts: _,
            } = t;
            [*major_diameter, *radius, *pitch, axis_point.x, axis_point.y, axis_point.z, axis.x, axis.y, axis.z, *start, *end]
        };
        self.feature == other.feature
            && self.body == other.body
            && self.designation == other.designation
            && self.internal == other.internal
            && self.series == other.series
            && self.class == other.class
            && self.hand == other.hand
            && self.starts == other.starts
            && numbers(self).iter().zip(numbers(other).iter()).all(|(x, y)| x.to_bits() == y.to_bits())
    }
}

/// The automatic ISO metric coarse designation for a cylindrical face, using the same fit check
/// as a thread feature without an explicit size. This query does not change the model.
pub fn suggested_thread(st: &ModelState, p: Vec3) -> Result<String> {
    suggested_thread_in(st, p, forms::default_series())
}

/// The size of `series` that fits the cylindrical face at `p` (a shaft its major diameter, a hole
/// its nominal diameter or else its drill), from the series' catalogue sizes, with the same fit
/// check as a thread feature without an explicit size. This query does not change the model.
pub fn suggested_thread_in(st: &ModelState, p: Vec3, series: ThreadItem) -> Result<String> {
    thread_on(st, 0, p, &ThreadAsk { series: Some(series), ..Default::default() }).map(|t| t.info.designation)
}

/// Which thread [`thread_start_in`] is asked about: a Thread feature's fields, evaluated.
#[derive(Clone, Copy, Debug)]
pub struct ThreadStartAsk<'a> {
    pub series: ThreadItem,
    pub designation: Option<&'a str>,
    /// A point near the end of the face it starts at, when one is given.
    pub from: Option<Vec3>,
    /// How far in from that end it starts (mm).
    pub offset: f64,
    pub modeled: bool,
}

/// Where a thread of a given length on the cylindrical face at `p` starts, beside `p` on the
/// face, and the way it runs from there along the axis: the end and the offset the feature's
/// evaluation uses. This query does not change the model.
pub fn thread_start_in(st: &ModelState, p: Vec3, ask: &ThreadStartAsk) -> Result<(Vec3, Vec3)> {
    let whole = ThreadAsk { series: Some(ask.series), designation: ask.designation, from: ask.from, ..Default::default() };
    let face = thread_on(st, 0, p, &whole)?.cyl;
    // A thread shorter than its face starts at one of its ends, whatever its length: half the
    // face's stands for all of them.
    let short = ThreadAsk { extent: Extent::Length((face.end - face.start) / 2.0), offset: ask.offset, ..whole };
    // A modelled thread that can't be cut (its groove goes through the wall) still has its start.
    let on = thread_on(st, 0, p, &ThreadAsk { modeled: ask.modeled, ..short }).or_else(|_| thread_on(st, 0, p, &short))?;
    let (at, into) = if on.from == 0 { (on.info.start, *on.cyl.axis) } else { (on.info.end, -*on.cyl.axis) };
    let beside = Plane::from_normal(on.cyl.axis_point + *on.cyl.axis * at, into).and_then(|end| end.intersect_ray(p, into));
    Ok((beside.ok_or_else(|| DocError::Invalid("the thread's start".into()))?, into))
}

/// Why a Thread's `offset` below zero is refused, by the command (a typed value) and by evaluation
/// (an expression whose parameters made it negative) alike.
pub const THREAD_OFFSET_NEGATIVE: &str = "a thread's offset must be 0 or more: it is how far from the end it starts at (`from`) the thread starts";
/// A Thread's clearance below 0 (or not a number): it moves the thread away from the material.
pub const THREAD_CLEARANCE_NEGATIVE: &str = "a thread's clearance is 0 or more: how far its profile moves away from the material, in mm";
/// A clearance on a cosmetic thread, which cuts nothing it could move.
pub const THREAD_CLEARANCE_COSMETIC: &str = "a clearance moves a modelled thread's profile: set `modeled: true`, or leave the clearance out";
/// A clearance on a taper pipe thread, whose fit is made by its taper, not a clearance.
pub const THREAD_CLEARANCE_TAPER: &str = "a taper pipe thread takes no clearance: it seals along its taper, which a clearance would open";
/// Why a Thread's `offset` is refused with a chamfered tip at its start, by the command and by evaluation.
pub const THREAD_OFFSET_WITH_TIP: &str = "a chamfered tip at the start needs the thread to start at a free end, and with an offset it starts inside the face: leave out the offset, or chamfer only the far end with `tip: end`";

/// How far a thread runs along its face.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum Extent {
    /// The whole face.
    #[default]
    Full,
    /// This long, from the end it starts at.
    Length(f64),
    /// From the end it starts at to where this plane crosses the axis.
    UpTo(Plane),
    /// From the end it starts at to this point's place along the axis.
    UpToPoint(Vec3),
}

/// What a thread feature asks for: its size, how far it runs and from which end.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct ThreadAsk<'a> {
    /// A Thread's series: its designation must name a thread of it, or of another series of its
    /// family ([`forms::family`]), and with no designation the face takes the size of it that fits.
    /// `None` (a tapped hole): the designation's own series.
    pub series: Option<ThreadItem>,
    /// The designation, as the thread service reads it.
    pub designation: Option<&'a str>,
    /// The tolerance class as written, one the service gives the thread on the face's side.
    pub class: Option<&'a str>,
    pub hand: ThreadHand,
    /// Starts; 0 is taken as 1.
    pub starts: u32,
    pub steep: SteepFlank,
    pub extent: Extent,
    /// A point near the end of the face the thread starts at.
    pub from: Option<Vec3>,
    /// How far in from that end the thread starts (mm, 0 or more; 0: at the end). The extent is
    /// measured from there.
    pub offset: f64,
    /// A modelled thread needs to know how each of its ends meets the face's ends.
    pub modeled: bool,
    /// The thread's free ends are chamfered (a Thread's `tip`): a cosmetic thread then needs to
    /// know which of its ends are free too, where its chamfers are cut ([`cut_tip`]).
    pub chamfered: bool,
    /// The runout at the end away from where the thread starts, as (mm, pitches): its length
    /// is mm + pitches x the pitch. The start never fades: it runs off its free end.
    pub ease_out: (f64, f64),
    /// A modelled internal thread runs down to a blind hole's bottom, trimmed at its plane, as an
    /// external thread runs down to a shoulder ([`End::Shoulder`]), rather than stopping clear.
    pub to_bottom: bool,
    /// A modelled thread's clearance (mm, 0 or more): its groove and its face moved that far away
    /// from the material, radially ([`ThreadOn::size`] and its groove), so a printed mate fits.
    pub clearance: f64,
    /// A tapped hole's thread: `designation` names a thread with an internal side
    /// ([`forms::tapped_thread`]).
    pub tapped: bool,
    /// A tapped hole's wall: the number of its body, and its ends on the hole's axis. A wall in
    /// several faces can reach past the one at the point asked, and the thread runs along all of
    /// it. Another body, such as a plate in a slot across the hole, can have a wall at that point
    /// too (#40892).
    pub wall: Option<(usize, Vec3, Vec3)>,
    /// The numbers of the bodies the thread may go on; `None` for any.
    pub among: Option<&'a [usize]>,
    /// A design saved before holes were sized by their nominal diameter: with no designation, a
    /// hole is matched by its drill alone ([`forms::fit`] with `FitRule::DrillOnly`), so it keeps
    /// its size.
    pub old_auto_size: bool,
    /// A modelled thread of a design saved before modelled threads set their face to the thread's
    /// size (its feature's `face_as_drawn`): its face is kept as drawn and cut with the basic
    /// groove, as it was made. A hole as wide as the thread is narrowed to its minor diameter first
    /// ([`ThreadOn::narrow`]), a tapped hole is cut from its drill, and a face too far off the
    /// thread is refused naming the size to make it ([`thread_grooves`]).
    pub face_as_drawn: bool,
    /// A Thread saved with `start_on_face`: a modelled groove starts on the frame the face's
    /// cylinder was built on ([`kernel::cylinder_start_at`]), round the axis on its y axis and along
    /// the axis at the end its own axis starts from, turning with the part; not where the axis
    /// crossed with a world axis points ([`thread_grooves`]). Only on a face whose making the
    /// document knows ([`face_seam`]); any other keeps the world start.
    pub start_on_face: bool,
    /// The document, where [`face_seam`] reads how a face was made. `None`: no face's is known.
    pub doc: Option<&'a Document>,
}

/// How one end of a thread's length meets its face.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    /// At an end of the face past which there is no material in the groove's way: the groove
    /// runs out into the air (or through a chamfer).
    Free,
    /// At (or within half a pitch of) an end of the face where material goes on past it, a
    /// shoulder, a head, a blind hole's bottom: the groove stops short, clear of it.
    Closed,
    /// At an end of an external thread's face where a shoulder starts and stays beyond the face's
    /// end: the groove runs on through the plane of that end and is trimmed there, so the root
    /// reaches the shoulder at every angle, a nut bottoms out on it, and nothing past the plane
    /// is cut.
    Shoulder,
    /// Inside the face: the groove stops square there.
    Inside,
}

/// A thread resolved on its face.
pub(super) struct ThreadOn {
    pub info: ThreadInfo,
    /// The thread as the thread service reads it.
    thread: ScrewThread,
    /// Its groove on the face's side, as the service gives it: a modelled thread's at the middle of
    /// its class's tolerances (the basic groove with no class), a cosmetic one's and one kept as
    /// drawn's ([`ThreadAsk::face_as_drawn`]) the basic groove; none only for a cosmetic thread the
    /// service gives no groove (a knuckle thread's).
    groove: Option<ThreadGroove>,
    /// A taper thread's major diameter where it starts, at its free end.
    taper: Option<f64>,
    cyl: kernel::CylinderFace,
    /// How the thread's start and end meet the face (modelled threads, and a cosmetic one with
    /// chamfered ends, [`ThreadAsk::chamfered`]).
    ends: [End; 2],
    steep: SteepFlank,
    /// Runout lengths (mm) at the thread's start and end along the axis.
    ease: [f64; 2],
    /// The end of the axis (0: its start, 1: its end) the thread starts from.
    from: usize,
    /// A modelled thread's face, set to the thread's own size before the groove is cut
    /// ([`sized_face`]). None for a cosmetic thread, for a taper one on a pipe at least its major
    /// diameter or in a hole no wider than its tap drill or tapped (its face stays as it is), and
    /// for one kept as drawn ([`ThreadAsk::face_as_drawn`]).
    size: Option<FaceSize>,
    /// A modelled internal thread kept as drawn ([`ThreadAsk::face_as_drawn`]) in a hole wider
    /// than it needs: the radius the bore is narrowed to (the thread's minor radius) before the
    /// groove is cut ([`narrowed_bore`]). None for every other thread.
    narrow: Option<f64>,
    /// How far a modelled thread's clearance moves its crest (#4087): out in a hole, in on a shaft
    /// (negative), 0 without one. Its groove is already moved; a shaft's chamfered ends are
    /// measured from the moved crest ([`tip_ends`]).
    pub shift: f64,
    /// A shoulder keeps the square stop because the kernel couldn't check whether it stays beyond
    /// the face's end.
    shoulder_unchecked: bool,
    /// Where a modelled groove starts, round the axis and along it, from the face's own cylinder
    /// ([`ThreadAsk::start_on_face`]); None: on the world axes, from the lower end of its axis, as
    /// older designs' threads do.
    start: Option<kernel::CylinderStart>,
    /// The helix a modelled groove runs on, where it is another piece's of the same hole's wall
    /// ([`on_one_helix`]); None: its own, from where it starts.
    helix: Option<Helix>,
}

/// A helix about a thread's axis: a point of the axis, and the way from there to the groove's
/// middle.
#[derive(Clone, Copy, Debug)]
struct Helix {
    at: Vec3,
    across: Vec3,
}

/// The size a modelled thread sets its face to ([`ThreadOn::size`]): the point the face was picked
/// at, where the kernel's face move takes it, and the radius it is moved to, the thread's crest
/// radius on its side ([`ScrewThread::modelled_crest_diameter`]: a shaft's major, a hole's minor),
/// or a taper thread's hole's tap drill (`drill`, [`ScrewThread::tap_drill`]).
#[derive(Clone, Copy, Debug)]
struct FaceSize {
    at: Vec3,
    radius: f64,
    drill: bool,
}

/// How near a face is to a modelled thread's size to be taken as at it (mm): a face this close is
/// left as it is ([`sized_face`]), well under any tolerance class's band.
const AT_SIZE: f64 = 1e-6;

/// The free-end test of a face's two ends (`side` 0 at its start, 1 at its end), each made
/// once. The groove's one-pitch overrun past a free end reaches 1.5 pitches past it. An end is
/// closed when, within that reach, material lies outside the face's cylinder (inside it, for a
/// hole) at the radii the groove cuts beyond the face: a shoulder, a plate, a head, a blind
/// hole's bottom, however thin, the material stepping out past the face. It is closed too when
/// material lies in the groove's band of radii beyond its first pitch: the face's cylinder going
/// on past a split. A chamfer, a neck, a countersink or a counterbore steps the other way and
/// leaves the end free: the groove runs out through it.
struct FaceEnds<'a> {
    body: &'a Body,
    cyl: &'a kernel::CylinderFace,
    band: (f64, f64),
    /// The radii the groove cuts beyond the face's own: from it out to the groove's outer edge
    /// (external), or in to its inner edge (internal). No wider than its rims where the groove
    /// reaches nothing past the face (a thread with no groove, at its crest).
    beyond: (f64, f64),
    pitch: f64,
    free: [Option<bool>; 2],
}

impl FaceEnds<'_> {
    fn free(&mut self, side: usize) -> Result<bool> {
        if let Some(Some(f)) = self.free.get(side) {
            return Ok(*f);
        }
        let p = self.pitch;
        let past =
            |from: f64, to: f64| if side == 0 { (self.cyl.start - to, self.cyl.start - from) } else { (self.cyl.end + from, self.cyl.end + to) };
        // Material that only touches the band's rims (a counterbore as wide as the thread, the
        // face's own end) is not in the groove's way.
        let e = p * 1e-3;
        let stepped_out =
            self.reaches_beyond(e) && kernel::material_in_ring(self.body, self.cyl, self.beyond.0 + e, self.beyond.1 - e, past(e, 1.5 * p))?;
        let free = !stepped_out && !kernel::material_in_ring(self.body, self.cyl, self.band.0 + e, self.band.1 - e, past(p, 1.5 * p))?;
        if let Some(slot) = self.free.get_mut(side) {
            *slot = Some(free);
        }
        Ok(free)
    }

    /// Does the shoulder at this closed end stay beyond the plane of the face's end? Not where it
    /// rises back along the face (a slanted plate, a boss on a round body), which a groove
    /// running to that plane would cut into: there is material outside the face just inside it.
    /// The caller keeps the square stop, and says so, when the kernel can't make the check.
    fn clear_of_end_plane(&self, side: usize) -> Result<bool> {
        #[cfg(test)]
        if tests::FAIL_CLEARANCE.get() {
            return Err(kernel::KernelError::Failed("clearance refused for the test".into()).into());
        }
        let (p, e) = (self.pitch, self.pitch * 1e-3);
        if !self.reaches_beyond(e) {
            return Ok(true);
        }
        let inside = if side == 0 { (self.cyl.start + e, self.cyl.start + p) } else { (self.cyl.end - p, self.cyl.end - e) };
        // All the radii the groove cuts beyond the face; only touching their rims is not in its
        // way, as in `free`.
        kernel::material_in_ring(self.body, self.cyl, self.beyond.0 + e, self.beyond.1 - e, inside).map(|hit| !hit).map_err(DocError::from)
    }

    /// Whether the groove cuts any radii beyond the face, more than their rims `e` each side: none
    /// where it reaches nothing past the face.
    fn reaches_beyond(&self, e: f64) -> bool {
        self.beyond.1 - self.beyond.0 > 2.0 * e
    }
}

/// The refusal of a thread where no cylindrical face is: [`thread_on`]'s, which a tapped hole
/// whose bore left no wall words for itself (#3130).
pub(super) const NO_CYLINDER: &str = "no cylindrical face there to thread";

/// A thread on the cylindrical face at `p`: its size, and the part of the face it runs over.
pub(super) fn thread_on(st: &ModelState, feature: u64, p: Vec3, ask: &ThreadAsk) -> Result<ThreadOn> {
    thread_on_in(st, feature, None, p, ask)
}

/// The angle the circle a cylindrical face named `name` was made from starts at, round from the x
/// axis of the plane it was made on: the angle its cylinder's record frame is turned by
/// ([`kernel::cylinder_start_at`]). Known for the side of a Cylinder ([`kernel::SEAM_ANGLE`]) and
/// for the side of a sketch circle's Extrude (0: a sketch circle starts on its sketch's x axis).
/// `None` for any other face, such as one imported or revolved, or a hole's wall:
/// its thread starts on the world axes, as before (#16875). A record cylinder's frame alone cannot
/// tell: an imported Cylinder's is turned as a Cylinder's is, an imported sketch circle's is not.
fn face_seam(doc: &Document, name: &str) -> Option<f64> {
    let (id, role) = name.strip_prefix('F')?.split_once(':')?;
    let id: u64 = id.parse().ok()?;
    match &doc.feature(id)?.kind {
        FeatureKind::Cylinder { .. } if role == "side" => Some(kernel::SEAM_ANGLE),
        FeatureKind::Extrude { sketch, thin: None, .. } => {
            let curve = role.strip_prefix("side:")?;
            let sk = doc.sketch(sketch.0).ok()?;
            let circle = sk.curves.get(sk.curve_index(curve)?).is_some_and(|c| matches!(c.kind, solidcraft_sketch::CurveKind::Circle { .. }));
            circle.then_some(0.0)
        }
        _ => None,
    }
}

/// The cylindrical faces at `p` that [`thread_on_in`] chooses from, each with the index of its
/// body: the one of the body a tapped hole's wall names ([`ThreadAsk::wall`]), else those of the
/// bodies of `component`, else those of the others, among the ones the thread may go on.
pub(super) fn cylinders_at(st: &ModelState, component: Option<u64>, p: Vec3, ask: &ThreadAsk) -> Vec<(usize, kernel::CylinderFace)> {
    if let Some((i, ..)) = ask.wall {
        #[cfg(test)]
        super::cost_tests::count(|c| c.cylinder_search += 1);
        return st.bodies.get(i).and_then(|b| kernel::cylinder_face_at(&b.body, p)).map(|c| (i, c)).into_iter().collect();
    }
    // The component's own bodies are searched first; the others only when none of its own has
    // a face there (each body searched uses exact trimmed-face distances).
    let own = |b: &ModelBody| component.is_some_and(|c| b.component == c);
    let search = |want_own: bool| -> Vec<(usize, kernel::CylinderFace)> {
        st.bodies
            .iter()
            .enumerate()
            .filter(|(i, _)| ask.among.is_none_or(|among| among.contains(i)))
            .filter(|(_, b)| own(b) == want_own && !super::more::beyond_cylinder_reach(b, p))
            .filter_map(|(i, b)| {
                #[cfg(test)]
                super::cost_tests::count(|c| c.cylinder_search += 1);
                kernel::cylinder_face_at(&b.body, p).map(|c| (i, c))
            })
            .collect()
    };
    let found = search(true);
    if found.is_empty() { search(false) } else { found }
}

/// [`thread_on`] for a feature of `component`: a cylindrical face of one of that component's own
/// bodies is the one meant, when it has one at `p`. Bodies of other components are in their own
/// coordinates, so two parts built alike (two screws of one size) each have a face at the same
/// point, and without this the second part's thread went on the first part's body.
pub(super) fn thread_on_in(st: &ModelState, feature: u64, component: Option<u64>, p: Vec3, ask: &ThreadAsk) -> Result<ThreadOn> {
    let (bi, cyl) = cylinders_at(st, component, p, ask)
        .into_iter()
        .min_by(|a, b| {
            let dist = |c: &kernel::CylinderFace| ((p - c.axis_point - c.axis * (p - c.axis_point).dot(c.axis)).len() - c.radius).abs();
            dist(&a.1).total_cmp(&dist(&b.1))
        })
        .ok_or_else(|| {
            // Classify the failed pick against exact trimmed faces, not display triangles.
            // A tapped Hole supplies a guessed wall point when no bore remains.
            // Keep its no-cylinder result so Hole can explain its missing wall.
            let flat = !ask.tapped
                && st.bodies.iter().filter(|b| !b.body.is_mesh()).any(|b| {
                    let tol = b.body.tolerance().max(1e-9);
                    (0..b.body.face_count()).any(|fi| {
                        b.body.planar_face(fi).is_some_and(|plane| plane.height(p).abs() <= tol)
                            && matches!(b.body.point_lies_on_face(fi, p, tol), Ok(Some(_)))
                    })
                });
            DocError::Invalid(if flat {
                "Thread needs the round wall of a hole or shaft; for a threaded hole in this face, use Hole with a thread.".into()
            } else {
                NO_CYLINDER.into()
            })
        })?;
    let mb = st.bodies.get(bi).ok_or_else(|| DocError::Invalid("threaded body".into()))?;
    // A bore that a cut across it split (a cross hole) is one cylinder in pieces: a Thread runs
    // along all of them, as it does when it was made before the cut (#23507), and a pick on any
    // piece is the same thread. A tapped hole lists its wall's pieces itself (#13505).
    let joined = if ask.tapped { ask.wall.and_then(|(_, from, to)| wall_span(&cyl, (from, to))) } else { pieces_span(&mb.body, &cyl) };
    let cyl = match joined {
        Some((start, end)) => kernel::CylinderFace { start, end, ..cyl },
        None => cyl,
    };
    let dia = cyl.radius * 2.0;
    let place = if cyl.internal { "hole" } else { "shaft" };
    // The thread: its designation as the thread service reads it (a tapped hole's one a hole
    // takes), or the size of its series that fits the face. A custom thread has no sizes to fit
    // the face from: it is its designation.
    let thread = match (ask.designation, ask.tapped) {
        (Some(text), true) => forms::tapped_thread(text).map_err(DocError::Invalid)?,
        (Some(text), false) => forms::read_thread(text).map_err(DocError::Invalid)?,
        (None, true) => return Err(DocError::Invalid("a tapped hole needs a designation".into())),
        (None, false) => {
            let series = ask.series.unwrap_or_else(forms::default_series);
            if forms::is_custom(series) {
                return Err(DocError::Invalid(forms::CUSTOM_NEEDS_DESIGNATION.into()));
            }
            let rule = if ask.old_auto_size { forms::FitRule::DrillOnly } else { forms::FitRule::Nominal };
            let size = if ask.face_as_drawn && series == forms::ThreadItem::IsoMetricCoarse {
                forms::fit_saved_metric(dia, cyl.internal, rule)
            } else {
                forms::fit(series, dia, cyl.internal, rule)
            };
            size.ok_or_else(|| DocError::Invalid(format!("no {} thread fits a {dia:.2} mm {place}", forms::series_name(series))))?
        }
    };
    let text = ask.designation.map_or_else(|| thread.designation.clone(), |t| t.trim().to_string());
    // A Thread's designation names a thread of its series, or of another series of its family
    // ([`forms::family`]). Between the ISO metric and the Unified families the refusal names the
    // families too, as the older Thread tool's forms named them (`1/4-20 UNC` is a unified
    // designation, not metric).
    if let Some(series) = ask.series {
        let (is, wanted) = (forms::family(thread.series), forms::family(series));
        if series != thread.series && !(wanted.is_some() && wanted == is) {
            let (named, asked) = (forms::series_name(thread.series), forms::series_name(series));
            let word = |family: forms::ThreadFamily| match family {
                forms::ThreadFamily::IsoMetric => "metric",
                forms::ThreadFamily::Unified => "unified",
            };
            let why = match (is, wanted) {
                (Some(was), Some(want)) if was != want => {
                    format!("`{text}` is a {} designation, not {}: it is a {named} thread, not {asked}", word(was), word(want))
                }
                _ => format!("`{text}` is a {named} thread, not {asked}"),
            };
            return Err(DocError::Invalid(why));
        }
    }
    // A thread made for one side only: an R thread is a shaft's (its hole takes Rc), an Rp, Rc or
    // STI thread a hole's.
    thread.check_side(cyl.internal).map_err(DocError::Invalid)?;
    // Its class: the one given, or the one its designation writes (`1/4-20 UNC-2A`), a class the
    // service gives it on the face's side.
    let class = match (ask.class, thread.class.as_deref()) {
        (Some(given), Some(written)) if given != written => {
            return Err(DocError::Invalid(format!("`{text}` writes class {written}, not {given}")));
        }
        (Some(given), _) => Some(given.to_string()),
        (None, written) => written.map(str::to_string),
    };
    if let Some(class) = &class {
        // A tapped hole's refusal is worded as a tapped hole's (`a Unified tapped hole's class is 1B,
        // 2B or 3B`).
        let checked = if ask.tapped && cyl.internal { thread.check_tapped_class(class) } else { thread.check_class(class, cyl.internal) };
        checked.map_err(DocError::Invalid)?;
    }
    // Its hand: the one given, left where its designation ends in `LH`.
    let hand = match (ask.hand, thread.left_hand) {
        (ThreadHand::Both, true) => return Err(DocError::Invalid(format!("`{text}` is a left-hand thread: its hand is left, not both"))),
        (_, true) => ThreadHand::Left,
        (hand, false) => hand,
    };
    // A designation that gives the lead (M16xPh3P1.5, Tr40x14(P7)) gives the starts.
    let given = ask.starts.max(1);
    let starts = match thread.starts {
        named if named <= 1 => given,
        named if given == 1 || given == named => named,
        named => return Err(DocError::Invalid(format!("`{text}` has {named} start(s), not {given}"))),
    };
    if starts > 8 {
        return Err(DocError::Invalid("a thread has 1 to 8 starts".into()));
    }
    // A pipe thread has one start and turns one way.
    if thread.group == ThreadGroup::Pipe {
        if starts > 1 {
            return Err(DocError::Invalid(format!("a pipe thread has one start (`{text}`)")));
        }
        if hand == ThreadHand::Both {
            return Err(DocError::Invalid("a pipe thread turns one way: right or left".into()));
        }
    }
    let (major, pitch) = (thread.major_diameter, thread.pitch);
    // Its groove on the face's side, the service's: a modelled thread's at the middle of its
    // class's tolerances (with no class the basic groove), which it needs; a cosmetic one's the
    // basic groove, which it does without (a knuckle thread's round form has none), spanning its
    // basic diameters then. A modelled thread kept as drawn ([`ThreadAsk::face_as_drawn`]) needs
    // the basic groove, which it was made with whatever its class.
    let groove = if ask.modeled && !ask.face_as_drawn {
        Some(thread.modelled_groove(cyl.internal, class.as_deref()).map_err(DocError::Invalid)?)
    } else if ask.modeled {
        Some(thread.groove(cyl.internal).map_err(DocError::Invalid)?)
    } else {
        thread.groove(cyl.internal).ok()
    };
    // A modelled thread's clearance (#4087) moves its whole groove that far from the material,
    // radially: out in a hole, in on a shaft, every radius alike (the thread service's groove at a
    // major diameter twice the clearance larger or smaller), so pitch and flanks stay as the
    // standard draws them. Its face moves with it ([`FaceSize`] below). Nothing moves without one.
    let shift = if cyl.internal { ask.clearance } else { -ask.clearance };
    let groove = match groove {
        Some(g) if ask.modeled && ask.clearance > 0.0 => {
            if thread.taper.is_some() {
                return Err(DocError::Invalid(THREAD_CLEARANCE_TAPER.into()));
            }
            if ask.clearance >= g.basic_depth {
                return Err(DocError::Invalid(format!(
                    "a clearance of {} mm is as deep as this thread's teeth ({} mm): nothing would be left to engage; give less than {} mm",
                    show_mm(ask.clearance),
                    show_mm(g.basic_depth),
                    show_mm(g.basic_depth)
                )));
            }
            Some(kernel::threads::groove_at_major(&g, 2.0 * (kernel::threads::groove_major_r(&g) + shift)))
        }
        g => g,
    };
    // The radii the groove cuts: from the external thread's minor diameter (a nut's: its minor)
    // to the major (a nut's root), and to the face itself where it lies outside that.
    let (r_lo, r_hi) = match groove {
        Some(g) if cyl.internal => (g.crest_r, g.root_r),
        Some(g) => (g.root_r, g.crest_r),
        None => thread.span(cyl.internal).map_err(DocError::Invalid)?,
    };
    // Whether the face takes the thread, by the thread service's rule ([`ScrewThread::fits`]): the
    // size of its series that fits the face, the thread itself among them, is one of its size.
    if !thread.fits(cyl.internal, dia).map_err(DocError::Invalid)? {
        let other = forms::fit(thread.series, dia, cyl.internal, forms::FitRule::Nominal).map(|t| t.designation).filter(|a| *a != thread.designation);
        // A hole's acceptance runs from the thread's minor diameter less a pitch to its major plus
        // a pitch, so the near refusal is a shaft more than a pitch thinner than the thread's
        // major and no more than the thread's depth below its root (ISO 68-1's basic profile puts
        // an external root at d1 = d - 5H/4): it is told what is wrong and what to make it,
        // as a shaft the thread would barely cut is. Any other face, and a cosmetic thread's, is
        // told the size it takes.
        let (m, shown) = (&thread.designation, show_mm(dia));
        let basic = groove.map_or(r_hi - r_lo, |g| g.basic_depth);
        let thin = (r_lo - basic..r_hi).contains(&(dia / 2.0));
        let why = if ask.modeled && !cyl.internal && thin {
            let cut = format!("it would cut {:.2} mm of the thread's {basic:.2} mm depth", (dia / 2.0 - r_lo).max(0.0));
            let alt = other.map(|a| format!(", or thread this shaft {a}")).unwrap_or_default();
            format!("this {shown} mm shaft is too thin for a modelled {m} thread: {cut}; make the shaft {} mm for {m}{alt}", show_mm(major))
        } else {
            let takes = other.map(|a| format!("; this {place} takes {a}")).unwrap_or_default();
            format!("an {text} thread does not fit a {dia:.2} mm {place}{takes}")
        };
        return Err(DocError::Invalid(why));
    }
    let taper = thread.taper.is_some();
    // A modelled thread sets its face to the thread's own size before its groove is cut
    // ([`sized_face`]): a shaft's to the thread's major diameter, a hole's to its minor, at the
    // middle of its class's limits or with no class the basic size. A taper thread's crests are its
    // crest cone's ([`taper_envelope`]), cut from its small end wherever the cone lies inside the
    // face, so the pipe it is cut on is at least its major diameter (ASME B1.20.1's pipe diameter
    // D, 0.840 in for 1/2 NPT; ISO 7-1's gauge diameter, 20.955 mm for R 1/2): a thinner shaft,
    // whose crests the cone would never reach, is set to it, and a thicker pipe (ISO 65's 21.3 mm
    // for R 1/2) stays as it is, its crests complete further along. Inside, the tap's minor cone
    // cuts the crests wherever it lies outside the hole, so the hole is at most the thread's tap
    // drill, its minor diameter at the small end of its standard length (1/2 NPT: 17.473 mm, L2 in;
    // Rc 1/2: 17.806 mm): a wider hole the thread is not drilled for (the Thread command's on a
    // hole) is set to that drill, as a tapped hole is drilled, and a narrower one stays as it is; a
    // tapped hole keeps the drill it was made with. One kept as drawn keeps its face as it was made
    // ([`ThreadOn::narrow`]).
    let size = if !ask.modeled || ask.face_as_drawn {
        None
    } else if taper && cyl.internal {
        let drill = if ask.tapped { None } else { thread.tap_drill().ok() };
        drill.filter(|d| cyl.radius > d / 2.0).map(|d| FaceSize { at: p, radius: d / 2.0, drill: true })
    } else if taper {
        (cyl.radius < major / 2.0).then_some(FaceSize { at: p, radius: major / 2.0, drill: false })
    } else {
        let d = thread.modelled_crest_diameter(cyl.internal, class.as_deref()).map_err(DocError::Invalid)?;
        Some(FaceSize { at: p, radius: d / 2.0 + shift, drill: false })
    };
    // The radii the face's ends are looked at over: the face's and the groove's, and the size the
    // face is set to where that lies outside them (a taper thread's shaft set to its pipe's, its
    // hole to its drill).
    let sized = size.map_or(cyl.radius, |s| s.radius);
    let band = (cyl.radius.min(r_lo).min(sized), cyl.radius.max(r_hi).max(sized));
    // As far beyond the face as the groove's section reaches ([`thread_grooves`]): by the groove's
    // own reach into the air (`solidcraft_kernel::threads::groove_reach`). A thread with no groove
    // (a cosmetic knuckle thread's) cuts nothing, so nothing of it reaches beyond its face.
    let reach = groove.as_ref().map_or(0.0, kernel::threads::groove_reach);
    let beyond = if cyl.internal {
        ((cyl.radius.min(r_lo).min(sized) - reach).max(0.0), cyl.radius)
    } else {
        (cyl.radius, cyl.radius.max(r_hi).max(sized) + reach)
    };
    let mut ends = FaceEnds { body: &mb.body, cyl: &cyl, band, beyond, pitch, free: [None; 2] };
    let (lo, hi) = (cyl.start, cyl.end);
    let along = |q: Vec3| (q - cyl.axis_point).dot(cyl.axis);
    // The offset start: how far in from the end it starts at the thread starts. Only a thread with
    // an offset changes here: without one, every extent keeps its rule for the end it starts at.
    let offset = ask.offset;
    if !(offset >= 0.0 && offset.is_finite()) {
        return Err(DocError::Invalid(THREAD_OFFSET_NEGATIVE.into()));
    }
    let offset_given = offset > 0.0;
    if offset_given && offset >= hi - lo - pitch * 1e-3 {
        return Err(DocError::Invalid(format!(
            "the thread's offset ({} mm) is as long as the face ({} mm) or longer: it leaves nothing to thread",
            show_mm(offset),
            show_mm(hi - lo)
        )));
    }
    if offset_given && taper {
        return Err(DocError::Invalid(format!(
            "a taper pipe thread starts at the {}, where its standard puts its gauge diameter: it takes no offset",
            if cyl.internal { "hole's mouth" } else { "pipe's end" }
        )));
    }
    let start_of = |side: usize| if side == 0 { lo + offset } else { hi - offset };
    let span = |side: usize, to: f64| -> Result<(f64, f64)> {
        let s = start_of(side);
        let (a, b) = if side == 0 { (s, to.min(hi)) } else { (to.max(lo), s) };
        if !(b - a > pitch * 1e-3) {
            return Err(DocError::Invalid(if offset_given {
                "the thread's limit is not along the face past its offset from the end it starts at".into()
            } else {
                "the thread's limit is not along the face from the end it starts at".into()
            }));
        }
        Ok((a, b))
    };
    let from_side = |ends: &mut FaceEnds| start_side(ends, ask.from.map(along), along(p));
    // An external taper thread runs its standard length (ISO 7-1's useful thread, NPT's
    // effective thread L2) unless told otherwise; an internal one the face, as a tapped hole.
    let extent = match (ask.extent, taper && !cyl.internal) {
        (Extent::Full, true) => groove.and_then(|g| g.thread_length).map_or(Extent::Full, Extent::Length),
        (e, _) => e,
    };
    let (a, b, side) = match extent {
        Extent::Full if offset_given => {
            let side = from_side(&mut ends)?;
            let (a, b) = span(side, if side == 0 { hi } else { lo })?;
            (a, b, side)
        }
        Extent::Full => (lo, hi, ask.from.map(|q| usize::from((along(q) - lo).abs() > (hi - along(q)).abs())).unwrap_or(0)),
        Extent::Length(l) => {
            if !(l > 0.0) {
                return Err(DocError::Invalid("thread length must be positive".into()));
            }
            if offset_given {
                // From the offset start; as long as what is left of the face (or longer): to its far end.
                let side = from_side(&mut ends)?;
                // A far end within a thousandth of a pitch of the face's end is that end.
                let to = match side {
                    0 if start_of(0) + l >= hi - pitch * 1e-3 => hi,
                    0 => start_of(0) + l,
                    _ if start_of(1) - l <= lo + pitch * 1e-3 => lo,
                    _ => start_of(1) - l,
                };
                let (a, b) = span(side, to)?;
                (a, b, side)
            } else if l >= hi - lo - pitch * 1e-3 {
                // As long as the face (or longer): it runs the whole face from either end.
                (lo, hi, ask.from.map(|q| usize::from((along(q) - lo).abs() > (hi - along(q)).abs())).unwrap_or(0))
            } else {
                let side = from_side(&mut ends)?;
                let (a, b) = span(side, if side == 0 { lo + l } else { hi - l })?;
                (a, b, side)
            }
        }
        Extent::UpTo(pl) => {
            let n = pl.normal();
            let k = n.dot(*cyl.axis);
            if k.abs() < 1e-9 {
                return Err(DocError::Invalid("the plane the thread runs up to is parallel to its axis".into()));
            }
            let to = n.dot(pl.origin - cyl.axis_point) / k;
            let side = from_side(&mut ends)?;
            let (a, b) = span(side, to)?;
            (a, b, side)
        }
        Extent::UpToPoint(q) => {
            let side = from_side(&mut ends)?;
            let (a, b) = span(side, along(q))?;
            (a, b, side)
        }
    };
    // The runout at each end of the axis: only at the end away from where it starts.
    let e_out = ask.ease_out.0 + ask.ease_out.1 * pitch;
    let ease = if side == 0 { [0.0, e_out] } else { [e_out, 0.0] };
    if ease.iter().any(|e| !(*e >= 0.0 && e.is_finite())) {
        return Err(DocError::Invalid("a runout length must be positive".into()));
    }
    // How each end of the thread meets the face: at a face end, or within half a pitch (and its
    // runout) of one, where the groove would reach past it, that end's free-end test decides. A
    // cosmetic thread's ends count only where it is chamfered ([`cut_tip`], on its free ends):
    // without a chamfer they are inside the face, and with one a closed end is never a shoulder,
    // which only a modelled groove is trimmed at.
    let near = |at: f64, side: usize| if side == 0 { at - lo } else { hi - at } < pitch / 2.0 + ease.get(side).copied().unwrap_or(0.0);
    // A shoulder whose check the kernel couldn't make keeps the square stop, and the feature says so.
    let mut unchecked = false;
    let mut kind = |at: f64, side: usize| -> Result<End> {
        Ok(if !(ask.modeled || ask.chamfered) || !near(at, side) {
            End::Inside
        } else if !ends.free(side)? {
            let at_end = (if side == 0 { at - lo } else { hi - at }) < pitch * 1e-3;
            let square = ease.get(side).copied().unwrap_or(0.0) == 0.0;
            let clear = ask.modeled && at_end && square && (!cyl.internal || ask.to_bottom) && !taper && {
                let check = ends.clear_of_end_plane(side);
                unchecked |= matches!(check, Err(DocError::Kernel(_)));
                match check {
                    Err(DocError::Kernel(_)) => false,
                    other => other?,
                }
            };
            if clear { End::Shoulder } else { End::Closed }
        } else if (if side == 0 { at - lo } else { hi - at }) < pitch * 1e-3 {
            End::Free
        } else {
            End::Inside
        })
    };
    let ends = [kind(a, 0)?, kind(b, 1)?];
    if taper && ask.modeled && ends.get(side) != Some(&End::Free) {
        return Err(DocError::Invalid(format!(
            "a taper pipe thread starts at a free end, the pipe's end or the {}: start it there (`from`, a point near that end)",
            if cyl.internal { "hole's mouth" } else { "shaft's end" }
        )));
    }
    // A modelled groove deeper than the wall it is cut into cuts through it on every turn, and the
    // part is left a coil (#29912): refused, with the size the wall needs and, in a hole, the
    // largest thread of the series its wall takes. A taper thread's root runs along its taper. A
    // runout at a free end fades the groove inside the face, so its full depth stops short of it.
    let full_depth = (if ends[0] == End::Free { a + ease[0] } else { a }, if ends[1] == End::Free { b - ease[1] } else { b });
    if ask.modeled
        && !taper
        && let Some(wall) = wall_cut_through(&mb.body, &cyl, if cyl.internal { r_hi } else { r_lo }, full_depth)?
    {
        let m = &thread.designation;
        if !cyl.internal {
            return Err(DocError::Invalid(format!(
                "the groove of a modelled {m} thread reaches in to {} mm across, inside this body's {} mm bore, so it would cut through the wall: make the bore less than {} mm across here",
                show_mm(2.0 * r_lo),
                show_mm(2.0 * wall),
                show_mm(2.0 * r_lo)
            )));
        }
        let mut other: Option<ScrewThread> = None;
        for size in forms::series_sizes(thread.series) {
            let Ok(smaller) = forms::read_thread(&size) else { continue };
            // With the class asked for where the smaller size has it, so the advice is not refused in turn.
            let root = smaller.modelled_groove(true, class.as_deref()).or_else(|_| smaller.modelled_groove(true, None)).map(|g| g.root_r);
            let takes = smaller.major_diameter < major && smaller.fits(true, dia) == Ok(true) && root.is_ok_and(|r| r + 1e-6 < wall);
            if takes && other.as_ref().is_none_or(|o| smaller.major_diameter > o.major_diameter) {
                other = Some(smaller);
            }
        }
        let alt = other.map(|o| format!(", or thread the hole {}", o.designation)).unwrap_or_default();
        return Err(DocError::Invalid(format!(
            "the groove of a modelled {m} thread reaches {} mm across, past this body's outer surface at {} mm, so it would cut through the wall: make the body more than {} mm across here{alt}",
            show_mm(2.0 * r_hi),
            show_mm(2.0 * wall),
            show_mm(2.0 * r_hi)
        )));
    }
    // The designation the thread keeps ([`ThreadInfo::designation`]): a Unified callout as given,
    // in capitals; one that gives its lead as given; else the thread service's spelling of the size
    // with the class and hand its designation writes ([`ScrewThread::spelled`]).
    let kept = match ask.designation.map(|given| given.split_whitespace().collect::<Vec<_>>().join(" ")) {
        Some(given) if forms::family(thread.series) == Some(forms::ThreadFamily::Unified) => given.to_ascii_uppercase(),
        Some(given) if thread.starts > 1 => given,
        _ => thread.spelled().map_err(DocError::Invalid)?,
    };
    let info = ThreadInfo {
        feature,
        body: mb.name.clone(),
        designation: kept,
        major_diameter: major,
        radius: cyl.radius,
        pitch,
        internal: cyl.internal,
        axis_point: cyl.axis_point,
        axis: cyl.axis,
        start: a,
        end: b,
        series: thread.series,
        class,
        hand,
        starts,
    };
    // A modelled thread kept as drawn in a hole already as wide as the thread's major diameter (a
    // 12 mm hole for M12) has no wall to cut a groove into: the bore is narrowed to the thread's
    // minor diameter first, as it was made ([`narrowed_bore`]). A tapped hole's is cut from its
    // drill.
    let narrow = groove
        .filter(|g| ask.face_as_drawn && ask.modeled && cyl.internal && !ask.tapped && !taper && !(g.root_r - cyl.radius >= g.basic_depth / 4.0))
        .map(|g| g.crest_r);
    // A taper thread starts at its free end at the major diameter its standard puts there
    // (`solidcraft_kernel::threads::groove_start_major`): an internal one at its gauge diameter, at
    // its face; an external one at its small end's, its gauge length before the gauge plane.
    let taper_start = groove.filter(|_| taper).map(|g| kernel::threads::groove_start_major(&g));
    let start = match ask.doc.filter(|_| ask.start_on_face && ask.modeled) {
        Some(doc) => {
            let names = crate::naming::face_names(mb);
            kernel::cylinder_start_at(&mb.body, p, &cyl, |face| names.get(face).and_then(|name| face_seam(doc, name)))
        }
        None => None,
    };
    Ok(ThreadOn {
        info,
        thread,
        groove,
        taper: taper_start,
        cyl,
        ends,
        steep: ask.steep,
        ease,
        from: side,
        size,
        narrow,
        shift,
        shoulder_unchecked: unchecked,
        start,
        helix: None,
    })
}

/// Puts the modelled grooves of one hole, one on each piece of its wall, on one helix: the one the
/// piece at the start of the axis has, as a thread cut before the wall was cut into pieces runs.
/// Each piece's groove starts at its own end, so left to itself it would be out of step with the
/// next one's, and a screw could not go through both (#40892).
pub(super) fn on_one_helix(ons: &mut [ThreadOn]) -> Result<()> {
    if ons.len() < 2 {
        return Ok(());
    }
    let along = |on: &ThreadOn, axis: Vec3| {
        let start = on.info.axis_point + on.info.axis * on.info.start;
        kernel::affine::distance_along([0.0; 3], axis.into(), start.into())
    };
    let Some(axis) = ons.first().map(|on| *on.info.axis) else { return Ok(()) };
    let Some((lead, _)) = ons.iter().enumerate().min_by(|a, b| along(a.1, axis).total_cmp(&along(b.1, axis))) else { return Ok(()) };
    let Some(on) = ons.get(lead) else { return Ok(()) };
    let radius = on.size.filter(|size| size_move(&on.cyl, *size).is_some()).map_or(on.cyl.radius, |size| size.radius);
    let taper = on.taper.map(|d0| (d0, on.from));
    let drill = on.thread.tap_drill().ok();
    let face = (on.cyl.start, on.cyl.end);
    let grooves = thread_grooves(&on.info, &modelled_groove(on)?, drill, radius, face, on.ends, on.steep, on.ease, taper, on.start, None)?;
    let helix = grooves.first().map(|g| Helix { at: g.base, across: g.plane.x });
    for (i, on) in ons.iter_mut().enumerate() {
        if i != lead {
            on.helix = helix;
        }
    }
    Ok(())
}

/// The extent along `cyl`'s axis of the wall it is a face of, whose `ends` lie on that axis, when
/// the wall reaches past the face; `None` where the face is as long, or the ends are not finite.
fn wall_span(cyl: &kernel::CylinderFace, ends: (Vec3, Vec3)) -> Option<(f64, f64)> {
    let along = |q: Vec3| kernel::affine::distance_along(cyl.axis_point.into(), (*cyl.axis).into(), q.into());
    let (a, b) = (along(ends.0), along(ends.1));
    let (lo, hi) = (a.min(b), a.max(b));
    let tol = (cyl.radius * 1e-6).max(1e-6);
    if !(lo.is_finite() && hi.is_finite()) || (lo >= cyl.start - tol && hi <= cyl.end + tol) {
        return None;
    }
    Some((lo.min(cyl.start), hi.max(cyl.end)))
}

/// The axial extent, in `cyl`'s coordinates, of every face of `body` on `cyl`'s cylinder and side
/// that belongs to the same uninterrupted bore or shaft as `cyl`, when that includes more than one
/// face (for example a bore a cross hole cut into pieces, #23507); `None` for a single face. Pieces
/// separated by solid material inside a bore — or by a proud shoulder or collar outside a shaft —
/// are not bridged (#29561). Each piece's extent is read from its exact outline and mapped onto
/// `cyl`'s axis by the kernel.
fn pieces_span(body: &kernel::Body, cyl: &kernel::CylinderFace) -> Option<(f64, f64)> {
    use kernel::midsurface::{CylinderFace, axial_range_in};
    if body.is_mesh() {
        return None;
    }
    let region = body.exact_bounds().ok()?;
    let tol = (body.size() * 1e-6).max(1e-6);
    let gap_tol = tol * 100.0;
    let picked = kernel::FaceSurface::Cylinder { origin: cyl.axis_point, axis: cyl.axis, radius: cyl.radius };
    let arr = |v: Vec3| [v.x, v.y, v.z];
    let host = CylinderFace { axis_point: arr(cyl.axis_point), axis: arr(*cyl.axis), radius: cyl.radius, material_toward_axis: !cyl.internal };
    let q = solidcraft_feature_sheet_metal::Query::of(body);
    let mut spans: Vec<(f64, f64)> = Vec::new();
    for f in 0..body.face_count() {
        let Some(s @ kernel::FaceSurface::Cylinder { origin, axis, radius }) = kernel::face_surface(body, f) else { continue };
        if !kernel::same_surface(&picked, &s, gap_tol, &region) {
            continue;
        }
        // Only faces on the same side of the cylinder (bore vs shaft) belong to the same thread.
        let (_, material_inward) = crate::sheet_surface_convert::cylinder_chart_with_side(body, &q, f, tol)?;
        if material_inward != !cyl.internal {
            continue;
        }
        // The kernel reads the B-rep boundary, including analytic extrema between vertices.
        let extent = q.cylinder_axial_extent(f, body.tolerance())?;
        let [a, b] = extent.range;
        let own = CylinderFace { axis_point: arr(origin), axis: arr(*axis), radius, material_toward_axis: !cyl.internal };
        let [x0, x1] = axial_range_in(&host, &own, [a, b]).ok()?;
        if x1 > x0 {
            spans.push((x0, x1));
        }
    }
    if spans.len() <= 1 {
        return None;
    }
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    // Only merge overlapping spans or zero-width seams within the body's own tolerance so thin
    // solid webs between separate coaxial bores are still tested by `gap_clear`.
    let touch_tol = body.tolerance().max(1e-6);
    let mut merged: Vec<(f64, f64, usize)> = Vec::new();
    for (x0, x1) in spans {
        if let Some(last) = merged.last_mut()
            && x0 <= last.1 + touch_tol
        {
            last.1 = last.1.max(x1);
            last.2 += 1;
        } else {
            merged.push((x0, x1, 1));
        }
    }
    let picked_idx = merged
        .iter()
        .enumerate()
        .filter(|(_, a)| a.1.min(cyl.end) - a.0.max(cyl.start) >= -gap_tol)
        .max_by(|(_, a), (_, b)| (a.1.min(cyl.end) - a.0.max(cyl.start)).total_cmp(&(b.1.min(cyl.end) - b.0.max(cyl.start))))
        .map(|(i, _)| i)?;
    // A gap between two coaxial pieces belongs to one bore only when no solid material intrudes
    // inside the bore cylinder across the gap (e.g. a cross hole or relief groove is clear; solid
    // between two separate coaxial holes or a narrower pilot bore blocks it, #29561). For an
    // external shaft, the gap must be clear outside the shaft radius (no collar or shoulder) and
    // a single continuous solid core lump must span all the way across the gap (so detached studs
    // with stepped tips facing across an air gap do not bridge).
    let gap_clear = |g0: f64, g1: f64| -> bool {
        let span = g1 - g0;
        let ea = touch_tol.min(0.25 * span);
        let (a0, a1) = (g0 + ea, g1 - ea);
        let gap_len = a1 - a0;
        if !(gap_len > 0.0) {
            return true;
        }
        let er = (cyl.radius * 1e-3).max(tol * 10.0).min(cyl.radius * 0.25);
        if cyl.internal {
            let r_out = cyl.radius - er;
            r_out > 0.0 && matches!(kernel::material_in_ring(body, cyl, 0.0, r_out, (a0, a1)), Ok(false))
        } else {
            let band = (cyl.radius * 0.25).max(0.5);
            let r_core = cyl.radius - er;
            if !(r_core > 0.0 && matches!(kernel::material_in_ring(body, cyl, cyl.radius + er, cyl.radius + band, (a0, a1)), Ok(false))) {
                return false;
            }
            let base = cyl.axis_point + *cyl.axis * a0;
            let Some(cap_plane) = Plane::from_normal(base, *cyl.axis) else {
                return false;
            };
            let Ok(core) = kernel::cylinder(base, *cyl.axis, r_core, gap_len) else {
                return false;
            };
            let Ok(Some(inter)) = kernel::boolean(body, &core, BoolOp::Intersect) else {
                return false;
            };
            let Ok(lumps) = inter.lumps() else {
                return false;
            };
            lumps.iter().any(|lump| kernel::has_cap_at(lump, &cap_plane, 0.0, gap_len) && kernel::has_cap_at(lump, &cap_plane, gap_len, gap_len))
        }
    };
    let (mut first, mut last) = (picked_idx, picked_idx);
    while first > 0 && gap_clear(merged[first - 1].1, merged[first].0) {
        first -= 1;
    }
    while last + 1 < merged.len() && gap_clear(merged[last].1, merged[last + 1].0) {
        last += 1;
    }
    let kept_faces: usize = merged[first..=last].iter().map(|m| m.2).sum();
    let (lo, hi) = (merged[first].0, merged[last].1);
    (kept_faces > 1 && lo < hi).then_some((lo, hi))
}

/// The radius of a round face of `body` on `cyl`'s axis, on the far side of the wall from `cyl`,
/// that a modelled groove cutting to radius `root` over `along` (the thread's run, in `cyl`'s axis
/// coordinate) would cut through: a sleeve's outside nearer the axis than a hole's groove reaches
/// (#29912), a tube's bore wider than a shaft's groove reaches in to. The deepest cut one when
/// several are; `None` when the wall stands clear of the groove wherever it runs. Only faces round
/// the thread's own axis count: a cross hole or a slot the groove opens into leaves the wall round
/// it standing. When the exact extent is unavailable, the chart outline supplies the axial run;
/// an unreadable wall is refused rather than treated as clear.
fn wall_cut_through(body: &kernel::Body, cyl: &kernel::CylinderFace, root: f64, along: (f64, f64)) -> Result<Option<f64>> {
    wall_cut_through_with_extent(body, cyl, root, along, |q, f| q.cylinder_axial_extent(f, body.tolerance()))
}

fn wall_cut_through_with_extent(
    body: &kernel::Body,
    cyl: &kernel::CylinderFace,
    root: f64,
    along: (f64, f64),
    mut extent: impl FnMut(&kernel::query::Query<'_>, usize) -> Option<kernel::query::AxialExtent>,
) -> Result<Option<f64>> {
    use kernel::midsurface::{CylinderFace, axial_range_in};
    if body.is_mesh() {
        return Ok(None);
    }
    let region = body.exact_bounds()?;
    let tol = (body.size() * 1e-6).max(1e-6);
    let gap_tol = tol * 100.0;
    let arr = |v: Vec3| [v.x, v.y, v.z];
    let host = CylinderFace { axis_point: arr(cyl.axis_point), axis: arr(*cyl.axis), radius: cyl.radius, material_toward_axis: !cyl.internal };
    // Read only once a face is in the groove's way: most threads have none.
    let mut q = None;
    let mut cut: Option<f64> = None;
    for f in 0..body.face_count() {
        let Some(s @ kernel::FaceSurface::Cylinder { origin, axis, radius }) = kernel::face_surface(body, f) else { continue };
        // A hole's groove reaches out to `root`, a shaft's in to it; a wall exactly at it is gone
        // too. Past the face only: a post standing in a hole, a pin in a hollow shaft's bore, is
        // not the wall.
        let within = if cyl.internal { cyl.radius < radius && radius < root + tol } else { root - tol < radius && radius < cyl.radius };
        let coaxial = kernel::FaceSurface::Cylinder { origin: cyl.axis_point, axis: cyl.axis, radius };
        if !within || !kernel::same_surface(&coaxial, &s, gap_tol, &region) {
            continue;
        }
        // The far side of the wall: a hole's outside holds its material toward the axis, a
        // shaft's bore away from it.
        let query = q.get_or_insert_with(|| solidcraft_feature_sheet_metal::Query::of(body));
        let unreadable = || DocError::Invalid(format!("cannot measure wall face {} to check whether the groove would cut through it", f + 1));
        let (chart, material_inward) = crate::sheet_surface_convert::cylinder_chart_with_side(body, query, f, tol).ok_or_else(unreadable)?;
        if material_inward != cyl.internal {
            continue;
        }
        // Prefer the same exact boundary query as the picked face: chart sampling can miss
        // extrema. If it cannot read an edge, retain the chart measurement rather than
        // silently treating this wall as clear.
        let [a, b] = if let Some(extent) = extent(query, f) {
            extent.range
        } else {
            let points = chart.outer.polyline(tol);
            let (a, b) = points.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), p| (a.min(p.x), b.max(p.x)));
            if !a.is_finite() || !b.is_finite() || a >= b {
                return Err(unreadable());
            }
            [a, b]
        };
        let own = CylinderFace { axis_point: arr(origin), axis: arr(*axis), radius, material_toward_axis: material_inward };
        let [x0, x1] = axial_range_in(&host, &own, [a, b]).map_err(|_| unreadable())?;
        if x1.min(along.1) - x0.max(along.0) <= gap_tol {
            continue;
        }
        if cut.is_none_or(|c| if cyl.internal { radius < c } else { radius > c }) {
            cut = Some(radius);
        }
    }
    Ok(cut)
}

/// The end of the face (0: its start, 1: its end) a thread of limited length starts at: the end
/// nearest `from` (an axial position) when given, else the face's only free end, else the end the
/// pick `at` lies near (within a third of the face). A pick in the middle of a face whose ends are
/// alike is refused rather than guessed.
fn start_side(ends: &mut FaceEnds, from: Option<f64>, at: f64) -> Result<usize> {
    let (lo, hi) = (ends.cyl.start, ends.cyl.end);
    if let Some(s) = from {
        return match (s - lo).abs().total_cmp(&(hi - s).abs()) {
            std::cmp::Ordering::Less => Ok(0),
            std::cmp::Ordering::Greater => Ok(1),
            std::cmp::Ordering::Equal => Err(DocError::Invalid("`from` is as near one end of the face as the other".into())),
        };
    }
    match (ends.free(0)?, ends.free(1)?) {
        (true, false) => return Ok(0),
        (false, true) => return Ok(1),
        _ => {}
    }
    let third = (hi - lo) / 3.0;
    // Include the boundary: on a 6 mm face, z=2 is exactly one third.
    // Mesh rounding previously put this valid pick just inside the interval.
    if at - lo <= third {
        Ok(0)
    } else if hi - at <= third {
        Ok(1)
    } else {
        let alike = if ends.free(0)? { "both ends of the face are free" } else { "material goes on past both ends of the face" };
        Err(DocError::Invalid(format!("{alike}: say which end the thread starts from (`from`, a point near that end)")))
    }
}

/// A thread's groove as a screw sweep: its `section` in `plane` (an axial plane through `base`),
/// carried `turns` turns about `axis` through `base`, rising `pitch` per turn (negative: a
/// left-handed groove).
struct GrooveShape {
    plane: Plane,
    section: Vec<Vec2>,
    base: Vec3,
    axis: Vec3,
    pitch: f64,
    turns: f64,
    /// The section's move off the axis (turn, mm), piecewise linear: the runouts. Empty: none.
    law: Vec<(f64, f64)>,
}

/// The helical spaces between the teeth of a modelled thread of its `groove`, the thread
/// service's on the thread's side: cut from the shaft (external) or the hole wall (internal),
/// running from `start` to `end` along the axis, one groove per start and hand. `drill` is the
/// service's drill for the thread, for the advice of a refusal. `radius` is the face's radius (a
/// parallel thread's as set to the thread's size, [`sized_face`]; one kept as drawn's as drawn, or
/// as narrowed, [`narrowed_bore`]), `face` its extent along the axis and `ends` how the thread's
/// two ends meet it. A taper thread's
/// `taper` is (its major diameter where it starts, the end of the axis it starts from): its
/// diameters grow by the groove's taper (1 in 16) from there into an external thread's material
/// and shrink into an internal one's. With a `helix` the grooves lie on it, wherever they start.
fn thread_grooves(
    t: &ThreadInfo,
    groove: &ThreadGroove,
    drill: Option<f64>,
    radius: f64,
    face: (f64, f64),
    ends: [End; 2],
    steep: SteepFlank,
    ease: [f64; 2],
    taper: Option<(f64, usize)>,
    start: Option<kernel::CylinderStart>,
    helix: Option<Helix>,
) -> Result<Vec<GrooveShape>> {
    // The groove starts at the end of the face its cylinder's frame starts at: with the frame's
    // axis against `t.axis` (a part turned end over end, #16875), it is built along the reversed
    // axis, every place and end along it read from the other end, so the start lies at the same
    // place on the part, and its phase with it. The steep flank keeps the way it faces.
    if let Some(start) = start.filter(|s| s.reversed) {
        let back = ThreadInfo { axis: -t.axis, start: -t.end, end: -t.start, ..t.clone() };
        let steep = match steep {
            SteepFlank::Start => SteepFlank::End,
            SteepFlank::End => SteepFlank::Start,
        };
        let taper = taper.map(|(d0, from)| (d0, 1 - from.min(1)));
        let start = kernel::CylinderStart { reversed: false, ..start };
        return thread_grooves(
            &back,
            groove,
            drill,
            radius,
            (-face.1, -face.0),
            [ends[1], ends[0]],
            steep,
            [ease[1], ease[0]],
            taper,
            Some(start),
            helix,
        );
    }
    let (p, base) = (t.pitch, 2.0 * kernel::threads::groove_major_r(groove));
    let lead = p * f64::from(t.starts.max(1));
    let len = t.end - t.start;
    if !(p > 1e-3 && len > 1e-6) {
        return Err(DocError::Invalid("thread too short".into()));
    }
    if len / lead > 190.0 {
        return Err(DocError::Invalid(format!(
            "a modelled thread is limited to 190 turns ({:.0} mm at this lead); use a cosmetic one",
            190.0 * lead
        )));
    }
    // The major diameter at axial position z: fixed, or a taper's from where it starts, changing by
    // the groove's taper on the diameter.
    let rate = groove.taper.filter(|r| r.is_finite()).unwrap_or(0.0);
    let major_at = |z: f64| match taper {
        Some((d0, from)) => {
            let (z0, into) = if from == 0 { (t.start, 1.0) } else { (t.end, -1.0) };
            let grow = if t.internal { -1.0 } else { 1.0 };
            d0 + grow * into * (z - z0) * rate
        }
        None => base,
    };
    // The major diameter the section starts at: a taper's where it starts, else the groove's own.
    let d = taper.map_or(base, |(d0, _)| d0);
    let profile = |d: f64| {
        let mut g = kernel::threads::groove_at_major(groove, d);
        if steep == SteepFlank::Start {
            std::mem::swap(&mut g.flank_lo, &mut g.flank_hi);
        }
        g
    };
    let g = profile(d);
    let alt = |dia: f64| forms::fit(t.series, dia, t.internal, forms::FitRule::Nominal).map(|s| s.designation).filter(|a| *a != t.designation);
    // How deep the groove cuts into the material: from the hole wall out to the internal
    // thread's root, or from the shaft's surface in to the external thread's root. Next to
    // nothing (a hole as wide as the thread, #995) is refused: the cut would leave the face
    // unthreaded.
    let basic = g.basic_depth;
    let depth = if t.internal { g.root_r - radius } else { radius - g.root_r };
    let drill_for = drill.map(|drill| format!("; drill {} mm for {}", show_mm(drill), t.designation)).unwrap_or_default();
    if !(depth >= basic / 4.0) {
        let (m, dia) = (&t.designation, 2.0 * radius);
        let cut = format!("it would cut {:.2} mm of the thread's {basic:.2} mm depth", depth.max(0.0));
        let shown = show_mm(dia);
        return Err(DocError::Invalid(if t.internal {
            let alt = alt(dia).map(|a| format!(", or thread this hole {a}")).unwrap_or_default();
            format!("this {shown} mm hole is too wide for a modelled {m} thread: {cut}{drill_for}{alt}")
        } else {
            let alt = alt(dia).map(|a| format!(", or thread this shaft {a}")).unwrap_or_default();
            format!("this {shown} mm shaft is too thin for a modelled {m} thread: {cut}; make the shaft {} mm for {m}{alt}", show_mm(d))
        }));
    }
    // The section, the thread service's (`solidcraft_kernel::threads::groove_section`): from the
    // root out past the surface (external), or from inside the hole wall out to the root
    // (internal), so the cut leaves no skin, its flanks the groove's, reaching past the face (or
    // the crest, whichever lies further out) into the air by the groove's own reach. A taper
    // thread's crests are cut by its major cone (external) or minor cone (internal), as the die or
    // tap cuts them ([`taper_envelope`]): its section reaches past the crest by the reach, its edge
    // following the cone across the section's own width rather than cut square (square, its
    // deeper corner would stop short of the cone and leave a sliver of each flank). The service
    // draws that edge rising one way along the section; where the thread's cone runs the other
    // way along the axis the sweep follows (`major_at`), the section is taken mirrored.
    let cone = taper.map_or(0.0, |_| (major_at(t.start + 1.0) - major_at(t.start)) / 2.0);
    let section_of = |g: &ThreadGroove| -> (Vec<Vec2>, f64) {
        let (pts, wide) = kernel::threads::groove_section(g, radius);
        let pts: Vec<Vec2> = pts.iter().map(|&[r, z]| Vec2::new(r, z)).collect();
        // The section's edge off the root, and which way along the axis it rises.
        let edge: Vec<Vec2> = pts.iter().copied().filter(|v| (v.x - g.root_r).abs() > 1e-9 * (1.0 + g.root_r.abs())).collect();
        let rises = match edge.as_slice() {
            [a, b] => (b.x - a.x) * (b.y - a.y),
            _ => 0.0,
        };
        // Mirrored, in the same turning order.
        if rises * cone < 0.0 { (pts.iter().rev().map(|v| Vec2::new(v.x, -v.y)).collect(), wide) } else { (pts, wide) }
    };
    let (mut section, wide) = section_of(&g);
    let radii = |s: &[Vec2]| s.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(v.x), b.max(v.x)));
    let (r0, r1) = radii(&section);
    if wide >= p {
        // The groove would be a pitch wide or wider, its turns meeting: the face is far inside the
        // thread (a hole narrower than its minor diameter, a shaft thicker than its major one,
        // #2688).
        let (m, dia) = (&t.designation, 2.0 * radius);
        let shown = show_mm(dia);
        return Err(DocError::Invalid(if t.internal {
            let alt = alt(dia).map(|a| format!(", or thread this hole {a}")).unwrap_or_default();
            format!("this {shown} mm hole is too narrow for a modelled {m} thread (its teeth would fill the hole){drill_for}{alt}")
        } else {
            let alt = alt(dia).map(|a| format!(", or thread this shaft {a}")).unwrap_or_default();
            format!("this {shown} mm shaft is too thick for a modelled {m} thread; make the shaft {} mm for {m}{alt}", show_mm(d))
        }));
    }
    if !(r0.is_finite() && r1.is_finite() && r0 > 0.0) {
        return Err(DocError::Invalid("thread dimensions are out of range".into()));
    }
    // Past a free end of the face the groove runs out into the air, a pitch beyond it. Before
    // a closed one it stops with its section clear of the face's end (its centre as far inside
    // as the section reaches that way), so it never cuts into the shoulder there; inside the
    // face it stops square at the threaded length's end. At a shoulder it can be trimmed against
    // ([`End::Shoulder`]) its whole section runs past the plane of the face's end, so every angle
    // of the last turn is cut down to that plane ([`trim_at_shoulders`] takes off the rest).
    //
    // A runout `e` at an end (ISO 3508) fades the groove out over `e`: its section moves out of
    // the material (an external thread's away from the axis, past the surface; an internal
    // one's towards it, into the hole) as it turns. It lies past the full-form length, up to the
    // shoulder's clearance; at a free end, inside the face, the groove reaching nothing there.
    // How far the section reaches each way along the axis.
    let (w_lo, w_hi) = section.iter().fold((0.0_f64, 0.0_f64), |(a, b), v| (a.max(-v.y), b.max(v.y)));
    let s0 = match (ends[0], ease[0] > 0.0) {
        (End::Free, false) => t.start - p,
        (End::Free, true) => t.start,
        (End::Closed, _) => (t.start - ease[0]).max(face.0 + w_lo),
        (End::Shoulder, _) => face.0 - w_hi - 0.1 * p,
        (End::Inside, _) => t.start - ease[0],
    };
    let s1 = match (ends[1], ease[1] > 0.0) {
        (End::Free, false) => t.end + p,
        (End::Free, true) => t.end,
        (End::Closed, _) => (t.end + ease[1]).min(face.1 - w_hi),
        (End::Shoulder, _) => face.1 + w_lo + 0.1 * p,
        (End::Inside, _) => t.end + ease[1],
    };
    if !(s1 - s0 > p * 1e-3) {
        return Err(DocError::Invalid(format!(
            "the thread is too short to model between the shoulders: its groove needs {} mm clear of each",
            show_mm(w_lo.max(w_hi))
        )));
    }
    let turns = (s1 - s0) / lead;
    // A taper thread's section is the profile where the sweep begins, moved off the axis as it
    // turns by half the groove's taper of the axial travel (`major_at`).
    let mut r0 = r0;
    let taper_rate = match taper {
        Some(_) => {
            section = section_of(&profile(major_at(s0))).0;
            r0 = radii(&section).0;
            (major_at(s0 + lead) - major_at(s0)) / 2.0
        }
        None => 0.0,
    };
    // How far the section moves to leave the material, a little past it.
    let out = if t.internal { -(r1 - radius + 0.06 * p) } else { radius - r0 + 0.05 * p };
    if t.internal && r0 + out < 0.1 * p {
        return Err(DocError::Invalid("the hole is too small for this thread's runout".into()));
    }
    let (r_in, r_out) = (ease[0] / lead, ease[1] / lead);
    let mut law = Vec::new();
    if r_in > 0.0 {
        law.extend([(0.0, out), (r_in, 0.0)]);
    }
    if r_out > 0.0 {
        law.extend([(turns - r_out, 0.0), (turns, out)]);
    }
    if r_in > 0.0 && r_out > 0.0 && !(turns - r_out > r_in + 1e-9) || r_in.max(r_out) > turns {
        return Err(DocError::Invalid(format!("the runout ({} mm) is longer than the thread", show_mm(ease[0].max(ease[1])))));
    }
    if taper_rate != 0.0 {
        law = with_taper(&law, turns, taper_rate);
        if t.internal && law.iter().any(|(_, o)| r0 + o < 0.1 * p) {
            return Err(DocError::Invalid("the hole is too small for this taper thread".into()));
        }
    }
    let k = *t.axis;
    // Where the groove starts round the axis: on the y axis of the frame the face's cylinder was
    // built on, which turns with the part (#16875); an older design's thread, saved without
    // `start_on_face`, keeps the axis crossed with world X (world Y for an axis near X).
    let u = helix
        .map(|h| h.across)
        .or(start.map(|s| s.across))
        .unwrap_or_else(|| k.cross(if k.x.abs() < 0.9 { Vec3::new(1.0, 0.0, 0.0) } else { Vec3::new(0.0, 1.0, 0.0) }));
    let u = u.normalized().ok_or_else(|| DocError::Invalid("thread axis".into()))?;
    let base = t.axis_point + k * s0;
    // How far round (turns) a helix it lies on has come by the groove's start.
    let round = helix.map_or(0.0, |h| (kernel::affine::distance_along(h.at.into(), k.into(), base.into()) / lead).fract());
    let hands: &[f64] = match t.hand {
        ThreadHand::Right => &[1.0],
        ThreadHand::Left => &[-1.0],
        ThreadHand::Both => &[1.0, -1.0],
    };
    let n = t.starts.max(1);
    let mut grooves = Vec::new();
    for &h in hands {
        for j in 0..n {
            // Start j is the first turned a j-th of a turn on: the same helix a j-th of the
            // lead along.
            let a = std::f64::consts::TAU * (f64::from(j) / f64::from(n) + h * round);
            let x = u * a.det_cos() + k.cross(u) * a.det_sin();
            // A left-handed groove: turning the same way about the reversed axis while rising
            // along it (the screw motion about −k rising −lead per turn).
            let (axis, pitch) = if h > 0.0 { (k, lead) } else { (-k, -lead) };
            grooves.push(GrooveShape {
                plane: Plane { origin: base, x, y: k },
                section: section.clone(),
                base,
                axis,
                pitch,
                turns,
                law: law.clone(),
            });
        }
    }
    Ok(grooves)
}

/// A radial law (turn, offset) with a taper's `rate` mm per turn added: the law's own points and
/// both ends, each offset the law's (held past its first and last points) plus the taper's.
fn with_taper(law: &[(f64, f64)], turns: f64, rate: f64) -> Vec<(f64, f64)> {
    let at = |t: f64| -> f64 {
        match (law.first(), law.last()) {
            (Some(a), _) if t <= a.0 => a.1,
            (_, Some(b)) if t >= b.0 => b.1,
            _ => law
                .windows(2)
                .find_map(|w| match w {
                    [a, b] if t >= a.0 && t <= b.0 && b.0 > a.0 => Some(a.1 + (b.1 - a.1) * (t - a.0) / (b.0 - a.0)),
                    _ => None,
                })
                .unwrap_or(0.0),
        }
    };
    let mut ts: Vec<f64> = law.iter().map(|(t, _)| *t).chain([0.0, turns]).collect();
    ts.sort_by(f64::total_cmp);
    ts.dedup_by(|a, b| (*a - *b).abs() < 1e-12);
    ts.into_iter().map(|t| (t, at(t) + rate * t)).collect()
}

/// A taper thread's crests, as its die or tap cuts them: the ring of material outside its major
/// cone (external) or inside its minor cone (internal) along the thread, from a pitch past the
/// end it starts at (`from`, a free end; `d0` its major diameter there) to its other end (a pitch
/// past that too when it is free), an external one's no further than where its cone has passed
/// the face (`radius`, the face as the thread sets it) by the groove's reach; `groove` is the
/// thread's, on its side, whose taper the cones follow (half of it in radius along the axis). None
/// when the cone misses the material.
fn taper_envelope(
    t: &ThreadInfo,
    groove: &ThreadGroove,
    radius: f64,
    ends: [End; 2],
    (d0, from): (f64, usize),
    start: Option<Vec3>,
) -> Result<Option<Body>> {
    let p = t.pitch;
    let k = *t.axis;
    // Its seam where the groove starts ([`thread_grooves`]).
    let u = start.unwrap_or_else(|| k.cross(if k.x.abs() < 0.9 { Vec3::new(1.0, 0.0, 0.0) } else { Vec3::new(0.0, 1.0, 0.0) }));
    let u = u.normalized().ok_or_else(|| DocError::Invalid("thread axis".into()))?;
    let (at, into) = if from == 0 { (t.start, k) } else { (t.end, -k) };
    let far = 1 - from.min(1);
    let len = t.end - t.start + if ends.get(far) == Some(&End::Free) { p } else { 0.0 };
    let e = p;
    // How fast the cones' radii change along the axis: half the taper on the diameter.
    let half = groove
        .taper
        .map(|taper| taper / 2.0)
        .filter(|h| h.is_finite() && *h > 0.0)
        .ok_or_else(|| DocError::Invalid(format!("the thread service gives the {} thread no taper", t.designation)))?;
    // In the plane: x radial, y along the axis into the material from the start.
    let plane = Plane { origin: t.axis_point + k * at, x: u, y: into };
    let pts = if t.internal {
        // The minor cone shrinks into the hole: what lies inside it, down to well inside the hole.
        let minor0 = kernel::threads::groove_at_major(groove, d0).crest_r;
        let rm = |y: f64| minor0 - y * half;
        if !(rm(-e) > radius) {
            return Ok(None);
        }
        let r_in = 0.5 * radius.min(rm(len));
        if !(r_in > 0.0) {
            return Err(DocError::Invalid("the hole is too small for this taper thread".into()));
        }
        vec![Vec2::new(r_in, -e), Vec2::new(rm(-e), -e), Vec2::new(rm(len), len), Vec2::new(r_in, len)]
    } else {
        // The major cone grows into the shaft: what lies outside it, along the thread until the
        // cone has passed the surface by the groove's reach (or to the thread's end), and out past
        // the groove's own outer face, which follows the cone by that reach. The groove then lies
        // inside the envelope wherever the two overlap and crosses only its end, steeply: an outer
        // face as near the groove's as the reach would meet it at the cone's slope, 1 in 32, a
        // crossing the kernel cannot join (ladder case 06/023's 1/2 NPT along its L2).
        let reach = kernel::threads::groove_reach(groove);
        let rc = |y: f64| d0 / 2.0 + y * half;
        let past = radius + reach;
        if !(rc(-e) < past) {
            return Ok(None);
        }
        let end = ((past - d0 / 2.0) / half).min(len);
        let r_out = past + 2.0 * reach;
        vec![Vec2::new(rc(-e), -e), Vec2::new(rc(end), end), Vec2::new(r_out, end), Vec2::new(r_out, -e)]
    };
    let region = Region2 { outer: cad_values::Loop2::polygon(&pts), holes: Vec::new() };
    let mut ring = kernel::revolve(&plane, &[region], Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), std::f64::consts::TAU)?;
    Ok(ring.pop())
}

/// The groove with what runs past a shoulder's plane taken off ([`End::Shoulder`]), so cutting it
/// leaves the shoulder whole. Both shoulders' planes are cut in one boolean (the slab between
/// them), not one boolean each.
fn trim_at_shoulders(tool: Body, axis: Vec3, ends: [End; 2], face: (f64, f64), k: UnitVec3) -> Result<Body> {
    // Each plane's normal points away from the side kept: back along the axis at the face's
    // start, on along it at its end.
    let mut planes = Vec::with_capacity(2);
    for (end, at, away) in [(ends[0], face.0, -*k), (ends[1], face.1, *k)] {
        if end != End::Shoulder {
            continue;
        }
        planes.push(Plane::from_normal(axis + k * at, away).ok_or_else(|| DocError::Invalid("thread axis".into()))?);
    }
    if planes.is_empty() {
        return Ok(tool);
    }
    // An error of the cut, like the kernel's own: `cut` then falls back to the square stop.
    let missed = || kernel::KernelError::Failed("the thread's groove misses its face".into());
    let kept = kernel::behind_planes(&tool, &planes)?.0;
    #[cfg(test)]
    let kept = kept.filter(|_| !tests::EMPTY_TRIM.get());
    Ok(kept.ok_or_else(missed)?)
}

/// Evaluate a thread feature: a cosmetic thread is listed in the model's threads, a modelled
/// one cut into its body, or listed too where the design's threads are drawn as symbols
/// ([`list_as_symbol`]).
pub(super) fn eval(doc: &Document, vals: &BTreeMap<String, Value>, f: &Feature, st: &mut ModelState, warning: &mut Option<String>) -> Result<()> {
    let FeatureKind::Thread {
        face,
        designation,
        length,
        offset,
        modeled,
        continuous_flanks,
        cone_tip,
        start_on_face,
        from,
        up_to,
        series,
        class,
        hand,
        starts,
        ease_out,
        to_bottom,
        clearance,
        tip,
        chamfer_angle,
        chamfer_depth,
        steep_flank,
        old_auto_size,
        face_as_drawn,
        series_from_designation,
        additional_faces,
        target_bodies: _,
        single_face_selection: _,
    } = &f.kind
    else {
        return Err(DocError::Invalid("not a thread".into()));
    };
    let targets = super::thread_target_bodies(doc, st, &f.kind)?;
    if additional_faces.len() >= 1024 {
        return Err(DocError::Invalid("a Thread feature takes at most 1024 cylindrical faces".into()));
    }
    if *to_bottom && (!*modeled || ease_out.is_some()) {
        return Err(DocError::Invalid("a thread runs to the bottom only when it is modelled and its end does not fade out".into()));
    }
    let offset = offset.as_deref().map(|e| val(vals, e, Kind::Length)).transpose()?.unwrap_or(0.0);
    let clearance = clearance.as_deref().map(|e| val(vals, e, Kind::Length)).transpose()?.unwrap_or(0.0);
    if !(clearance >= 0.0 && clearance.is_finite()) {
        return Err(DocError::Invalid(THREAD_CLEARANCE_NEGATIVE.into()));
    }
    if clearance > 0.0 && !*modeled {
        return Err(DocError::Invalid(THREAD_CLEARANCE_COSMETIC.into()));
    }
    if !(offset >= 0.0 && offset.is_finite()) {
        return Err(DocError::Invalid(THREAD_OFFSET_NEGATIVE.into()));
    }
    if offset > 0.0 && *tip == ThreadTip::Start {
        return Err(DocError::Invalid(THREAD_OFFSET_WITH_TIP.into()));
    }
    let extent = match (length, up_to) {
        (Some(e), _) => Extent::Length(val(vals, e, Kind::Length)?),
        (None, Some(crate::ThreadLimit::Face(q))) => Extent::UpToPoint(q.0),
        (None, Some(crate::ThreadLimit::Plane(pl))) => Extent::UpTo(doc.resolve_plane_in(vals, pl, 0, f.component, Some(st))?),
        (None, None) => Extent::Full,
    };
    // The thread is its series and its designation as the thread service reads it: the size a
    // text parameter or expression comes to now, evaluated. A Thread of an older design that takes
    // its series from its designation (`series_from_designation`) is of the series of that size, as
    // the last release read its thread from it on each rebuild, never a Unified one.
    let designation = designation.as_deref().map(|text| doc.eval_thread_designation(text, vals));
    let series = if *series_from_designation { forms::formless_series(designation.as_deref()) } else { *series };
    let ask = ThreadAsk {
        series: Some(series),
        designation: designation.as_deref(),
        class: class.as_deref(),
        hand: *hand,
        starts: *starts,
        steep: *steep_flank,
        extent,
        from: from.map(|q| q.0),
        offset,
        modeled: *modeled,
        chamfered: *tip != ThreadTip::None,
        ease_out: (0.0, 0.0),
        to_bottom: *to_bottom,
        clearance,
        tapped: false,
        wall: None,
        among: None,
        old_auto_size: *old_auto_size,
        face_as_drawn: *face_as_drawn,
        start_on_face: *start_on_face,
        doc: Some(doc),
    };
    if ease_out.is_some() && !*modeled {
        return Err(DocError::Invalid("a runout is cut only on a modelled thread".into()));
    }
    let ask = ThreadAsk { ease_out: runout(vals, ease_out)?, ..ask };
    let angle = chamfer_angle.as_deref().map(|e| val(vals, e, Kind::Angle)).transpose()?;
    let depth = chamfer_depth.as_deref().map(|e| val(vals, e, Kind::Length)).transpose()?;
    let mut selected: Vec<ThreadOn> = Vec::new();
    for (index, face) in std::iter::once(face).chain(additional_faces).enumerate() {
        let scoped;
        let input = if let Some(body) = targets.as_ref().and_then(|bodies| bodies.get(index)) {
            scoped = ModelState { bodies: vec![(**body).clone()].into(), ..ModelState::default() };
            &scoped
        } else {
            &*st
        };
        let on = thread_on_in(input, f.id, Some(f.component), face.0, &ask)?;
        // Resolve against the starting model, before a modelled thread removes a picked surface.
        if !selected.iter().any(|old| old.info.body == on.info.body && old.cyl == on.cyl) {
            selected.push(on);
        }
    }
    // Record every selected face's modelled thread before a grouped cut can return early, so the
    // grouped paths list them too (#26387).
    if *modeled && !doc.threads_as_symbols {
        for on in &selected {
            st.modelled_threads.entry(f.id).or_default().push(on.info.clone());
        }
    }
    if *modeled
        && !doc.threads_as_symbols
        && *tip == ThreadTip::None
        && selected.len() > 1
        && super::EVAL_VALIDATION.get() == kernel::Validation::EachFeature
    {
        match cut_grouped(st, &selected, *continuous_flanks) {
            Ok(Some(next)) => {
                *st = next;
                return Ok(());
            }
            Ok(None) => {
                if let Some(next) = cut_apart_taps(st, &selected, *continuous_flanks)? {
                    *st = next;
                    return Ok(());
                }
            }
            Err(DocError::Kernel(_)) => {
                #[cfg(test)]
                super::cost_tests::count(|c| c.grouped_thread_fallbacks += 1);
            }
            Err(error) => return Err(error),
        }
    }
    for on in selected {
        if !*modeled {
            // A cosmetic thread's chamfered ends are cut all the same: the part's ends are what a
            // threaded part has, the thread itself only listed.
            if *tip != ThreadTip::None
                && let Some(note) = cut_tip(st, &on, (*tip, angle, depth), *cone_tip)?
            {
                *warning = Some(match warning.take() {
                    Some(w) => format!("{w}; {note}"),
                    None => note,
                });
            }
            st.threads.push(on.info);
            continue;
        }
        // A hole kept as drawn that is narrowed to the thread first ([`narrowed_bore`]) says so, as
        // it did when it was made.
        if let Some(r) = on.narrow {
            let note = format!(
                "narrowed the {} mm hole to {} mm (the {} thread's minor diameter) so the thread has material to cut into",
                show_mm(2.0 * on.cyl.radius),
                show_mm(2.0 * r),
                on.info.designation
            );
            *warning = Some(match warning.take() {
                Some(w) => format!("{w}; {note}"),
                None => note,
            });
        }
        let note = if doc.threads_as_symbols {
            list_as_symbol(st, &on, (*tip, angle, depth), *cone_tip)?
        } else {
            cut_with_flanks(st, on, (*tip, angle, depth), *continuous_flanks, *cone_tip)?
        };
        if let Some(note) = note {
            *warning = Some(match warning.take() {
                Some(w) => format!("{w}; {note}"),
                None => note,
            });
        }
    }
    Ok(())
}

/// A runout as (mm, pitches): ISO 3508's standard 2.5 P and short 1.25 P, or a length.
pub(super) fn runout(vals: &BTreeMap<String, Value>, e: &Option<crate::ThreadRunout>) -> Result<(f64, f64)> {
    Ok(match e {
        None => (0.0, 0.0),
        Some(crate::ThreadRunout::Standard) => (0.0, 2.5),
        Some(crate::ThreadRunout::Short) => (0.0, 1.25),
        Some(crate::ThreadRunout::Length { length }) => (val(vals, length, Kind::Length)?, 0.0),
    })
}

/// Prepare the existing exact groove tool, including its shoulder trims, without cutting a target.
/// `groove` is the thread service's on the thread's side, `drill` its drill for a refusal's advice.
fn groove_tool(
    t: &ThreadInfo,
    groove: &ThreadGroove,
    drill: Option<f64>,
    cyl: kernel::CylinderFace,
    ends: [End; 2],
    steep: SteepFlank,
    ease: [f64; 2],
    radius: f64,
    taper: Option<(f64, usize)>,
    continuous_flanks: bool,
    start: Option<kernel::CylinderStart>,
    helix: Option<Helix>,
) -> Result<Body> {
    let mut grooves = Vec::new();
    for g in thread_grooves(t, groove, drill, radius, (cyl.start, cyl.end), ends, steep, ease, taper, start, helix)? {
        let section = Region2 { outer: cad_values::Loop2::polygon(&g.section), holes: Vec::new() };
        grooves.push(kernel::sweep_helix_radial(&g.plane, &section, g.base, g.axis, g.pitch, g.turns, &g.law, continuous_flanks)?);
    }
    if let Some(taper) = taper
        && let Some(envelope) = taper_envelope(t, groove, radius, ends, taper, start.map(|s| s.across))?
    {
        grooves.push(envelope);
    }
    let tool = match grooves.as_slice() {
        [one] => one.clone(),
        many => kernel::union_all(&many.iter().collect::<Vec<_>>())?,
    };
    let tool = trim_at_shoulders(tool, t.axis_point, ends, (cyl.start, cyl.end), t.axis)?;
    Ok(tool)
}

/// Separate external grooves on one body can share its cut and its final validity check.
/// Unsupported or overlapping tool sets retain the ordinary per-face cutter.
fn cut_grouped(st: &ModelState, selected: &[ThreadOn], continuous_flanks: bool) -> Result<Option<ModelState>> {
    if selected.iter().any(|on| on.info.internal || on.taper.is_some() || on.shoulder_unchecked) {
        return Ok(None);
    }
    let mut groups: BTreeMap<&str, Vec<&ThreadOn>> = BTreeMap::new();
    for on in selected {
        groups.entry(on.info.body.as_str()).or_default().push(on);
    }
    let mut next = st.clone();
    let mut checked = Vec::new();
    for (name, group) in groups {
        let index = st.bodies.iter().position(|body| body.name == name).ok_or_else(|| DocError::Invalid("threaded body".into()))?;
        let original = st.bodies.get(index).ok_or_else(|| DocError::Invalid("threaded body".into()))?;
        let Some((input, radii)) = sized_faces(original.traced(), &group)? else {
            return Ok(None);
        };
        let tools = group
            .iter()
            .zip(&radii)
            .map(|(on, r)| {
                groove_tool(
                    &on.info,
                    &modelled_groove(on)?,
                    None,
                    on.cyl,
                    on.ends,
                    on.steep,
                    on.ease,
                    *r,
                    None,
                    continuous_flanks,
                    on.start,
                    on.helix,
                )
            })
            .collect::<Result<Vec<_>>>()?;
        let tool = match tools.as_slice() {
            [one] => one.clone(),
            many => match kernel::union_apart(many)? {
                Some(one) => one,
                None => return Ok(None),
            },
        };
        #[cfg(test)]
        super::cost_tests::count(|c| c.thread_cuts += 1);
        let body = kernel::boolean(&input.body, &tool, BoolOp::Cut)?.ok_or_else(|| DocError::Invalid("the threads removed everything".into()))?;
        // The check also keeps a bad shoulder trim on the established per-face fallback path.
        super::check_feature_body(&body)?;
        let faces = crate::lineage::Lineage::groove(&tool);
        let lineage = input.lineage.and_then(|lineage| crate::lineage::Lineage::step(&body, &[&lineage, &faces]));
        checked.push((original.name.clone(), body.clone()));
        if let Some(slot) = next.bodies.get_mut(index) {
            *slot = original.remade(Traced { body, lineage, recipe: None });
        }
    }
    // Nothing enters the live state or its validation scope until every target succeeded.
    for (name, body) in checked {
        super::remember_checked_thread_output(&name, &body);
    }
    Ok(Some(next))
}

/// How far from its axis one tap's groove tool reaches: the major radius, moved out by the
/// thread's clearance (`shift`, #4087), and one pitch more.
fn tap_tool_reach(major_diameter: f64, pitch: f64, shift: f64) -> f64 {
    major_diameter * 0.5 + shift.max(0.0) + pitch
}

/// The box one tap's groove tool lies in: the groove reaches at most the major radius, moved out
/// by the thread's clearance, and overruns a free end by one pitch.
fn tap_tool_box(on: &ThreadOn) -> Option<solidcraft_geom::Aabb3> {
    let pad = on.info.pitch + on.ease[0] + on.ease[1];
    let (lo, hi) = (on.info.start.min(on.info.end) - pad, on.info.start.max(on.info.end) + pad);
    let axis = *on.info.axis;
    let bounds = solidcraft_geom::Aabb3::from_iter([on.info.axis_point + axis * lo, on.info.axis_point + axis * hi]).inflated(tap_tool_reach(
        on.info.major_diameter,
        on.info.pitch,
        on.shift,
    ));
    (bounds.min.is_finite() && bounds.max.is_finite() && !bounds.is_empty()).then_some(bounds)
}

fn tap_tools_apart(group: &[&ThreadOn]) -> bool {
    let mut boxes = Vec::with_capacity(group.len());
    for on in group {
        let Some(bounds) = tap_tool_box(on) else { return false };
        if boxes.iter().any(|other| bounds.meets(other)) {
            return false;
        }
        boxes.push(bounds);
    }
    true
}

/// Plain internal taps lying apart share one cut per body and its one validity check, each wall
/// first set to its thread's size ([`sized_faces`]) as [`cut_with_flanks`] sets it, and each groove
/// made with `continuous_flanks`. `None` leaves the taps to be cut one at a time: an unsupported
/// tap, overlapping tools, a wall the kernel can't set to the size or a refused boolean. Every
/// wall is set before the first groove: a wall set on a grooved body pays for each groove on it
/// (docs/perf.md, "A modelled Thread on holes").
pub(super) fn cut_apart_taps(st: &ModelState, ons: &[ThreadOn], continuous_flanks: bool) -> Result<Option<ModelState>> {
    if ons.len() < 2 || super::EVAL_VALIDATION.get() != kernel::Validation::EachFeature {
        return Ok(None);
    }
    if ons
        .iter()
        .any(|on| !on.info.internal || on.taper.is_some() || on.narrow.is_some() || on.shoulder_unchecked || on.ends.contains(&End::Shoulder))
    {
        return Ok(None);
    }
    let mut groups: BTreeMap<&str, Vec<&ThreadOn>> = BTreeMap::new();
    for on in ons {
        groups.entry(on.info.body.as_str()).or_default().push(on);
    }
    if groups.values().any(|group| !tap_tools_apart(group)) {
        return Ok(None);
    }
    let mut next = st.clone();
    let mut checked = Vec::new();
    for (name, group) in groups {
        let index = st.bodies.iter().position(|body| body.name == name).ok_or_else(|| DocError::Invalid("threaded body".into()))?;
        let original = st.bodies.get(index).ok_or_else(|| DocError::Invalid("threaded body".into()))?;
        // A wall the kernel can't set leaves the taps to `cut`, which refuses it there, or leaves
        // that copy unthreaded.
        let Some((input, radii)) = sized_faces(original.traced(), &group)? else {
            return Ok(None);
        };
        let mut tools = Vec::with_capacity(group.len());
        for (on, radius) in group.iter().zip(radii) {
            // The service's drill, which a refusal of the groove advises, as `cut` gives it.
            let drill = on.thread.tap_drill().ok();
            match groove_tool(
                &on.info,
                &modelled_groove(on)?,
                drill,
                on.cyl,
                on.ends,
                on.steep,
                on.ease,
                radius,
                None,
                continuous_flanks,
                on.start,
                on.helix,
            ) {
                Ok(tool) => tools.push(tool),
                Err(DocError::Kernel(_)) => return Ok(None),
                Err(error) => return Err(error),
            }
        }
        let tool = match tools.as_slice() {
            [one] => one.clone(),
            many => match kernel::join_apart(many) {
                Ok(Some(one)) => one,
                Ok(None) | Err(_) => return Ok(None),
            },
        };
        #[cfg(test)]
        super::cost_tests::count(|c| c.thread_cuts += 1);
        let body = match kernel::boolean(&input.body, &tool, BoolOp::Cut) {
            Ok(Some(body)) => body,
            Ok(None) => return Err(DocError::Invalid("the threads removed everything".into())),
            Err(_) => return Ok(None),
        };
        if super::check_feature_body(&body).is_err() {
            return Ok(None);
        }
        let faces = crate::lineage::Lineage::groove(&tool);
        let lineage = input.lineage.and_then(|lineage| crate::lineage::Lineage::step(&body, &[&lineage, &faces]));
        checked.push((original.name.clone(), body.clone()));
        if let Some(slot) = next.bodies.get_mut(index) {
            *slot = original.remade(Traced { body, lineage, recipe: None });
        }
    }
    // Nothing enters the live state or its validation scope until every body succeeded.
    for (name, body) in &checked {
        super::remember_checked_thread_output(name, body);
    }
    Ok(Some(next))
}

/// The groove a modelled thread is cut with, the thread service's: [`thread_on`] refuses a
/// modelled thread the service gives none, so only a cosmetic one is without it.
fn modelled_groove(on: &ThreadOn) -> Result<ThreadGroove> {
    on.groove.ok_or_else(|| DocError::Invalid(format!("the thread service gives the {} thread no groove to cut", on.info.designation)))
}

/// A modelled thread's face set to the thread's own size before its groove is cut ([`FaceSize`]),
/// with the radius the groove is then cut from. It is moved with the kernel's face move, Offset
/// Face's (`kernel::offset_faces`), which takes the whole cylindrical face (with every face of the
/// body on its cylinder that meets it) onto the cylinder of the thread's crest radius and carries
/// the faces next to it on, or cuts them back, on their own surfaces: what opens in the face (a
/// cross hole, a slot) stays open with its own walls, a chamfer on its end follows, and a shoulder
/// or a hole's bottom meets it at the new size. A face within [`AT_SIZE`] of the size is left as it
/// is. Refused, saying why, where the kernel cannot move the face there (something next to it in
/// the way, a face it cannot carry on) or the face at the pick is not on the thread's cylinder
/// afterwards ([`set_to_size`]).
fn sized_face(input: Traced, t: &ThreadInfo, cyl: &kernel::CylinderFace, size: FaceSize) -> Result<(Traced, f64)> {
    let Some(distance) = size_move(cyl, size) else {
        return Ok((input, cyl.radius));
    };
    let (place, which) = if cyl.internal { ("hole", "minor") } else { ("shaft", "major") };
    let of = match &t.class {
        _ if size.drill => format!("the {} thread's tap drill", t.designation),
        Some(class) => format!("the middle of the {} thread's {which} diameter limits in class {class}", t.designation),
        None => format!("the {} thread's {which} diameter", t.designation),
    };
    let (from, to) = (show_mm(2.0 * cyl.radius), show_mm(2.0 * size.radius));
    let refused = |why: String| {
        DocError::Invalid(format!(
            "a modelled thread sets its face to the thread's size first, and this {from} mm {place} can't be set to {to} mm, {of}: {why}; make the {place} {to} mm where it is made, or make the thread cosmetic"
        ))
    };
    let unmoved = |e: kernel::KernelError| refused(format!("the kernel could not move its face there ({e})"));
    #[cfg(test)]
    super::cost_tests::count(|c| c.thread_face_moves += 1);
    let moved = kernel::offset_faces(&input.body, &[size.at], distance).map_err(unmoved)?;
    if let Err(found) = moved_to_size(&moved, t, cyl, size)? {
        return Err(refused(format!("the face the kernel moved is not the {place}'s round face (where it was picked the body has {found})")));
    }
    Ok((Traced::step(moved, &[&input]), size.radius))
}

/// How far [`sized_face`] moves the face along its outward normal, out of the material: away from
/// the axis on a shaft, towards it in a hole. `None` for a face within [`AT_SIZE`] of the size.
fn size_move(cyl: &kernel::CylinderFace, size: FaceSize) -> Option<f64> {
    let by = size.radius - cyl.radius;
    (by.abs() > AT_SIZE).then_some(if cyl.internal { -by } else { by })
}

/// [`set_to_size`] at the pick moved out from the axis with the face, which lies on the thread's
/// cylinder now.
fn moved_to_size(moved: &Body, t: &ThreadInfo, cyl: &kernel::CylinderFace, size: FaceSize) -> Result<std::result::Result<(), String>> {
    let axis = Plane::from_normal(cyl.axis_point, *cyl.axis).ok_or_else(|| DocError::Invalid("thread axis".into()))?;
    let at = solidcraft_feature_shaft_spline::route::moved_out(&axis, size.at, size.radius - cyl.radius);
    Ok(set_to_size(moved, cyl, size, at, t.pitch, &axis))
}

/// Every face of `group` set to its thread's size as [`sized_face`] sets it, with the radius each
/// groove is cut from. Faces whose moves differ by no more than [`AT_SIZE`] (one thread's holes,
/// each wall's radius measured apart) go in one face move by the first one's distance, which
/// leaves each within [`AT_SIZE`] of its size: a move works on the whole body, so one per face
/// costs the body's size again for each (docs/perf.md, "A modelled Thread on holes"). `None` where
/// a move fails or leaves a face off its size; [`sized_face`], one face at a time, says which and
/// why.
fn sized_faces(input: Traced, group: &[&ThreadOn]) -> Result<Option<(Traced, Vec<f64>)>> {
    let moves: Vec<Option<(FaceSize, f64)>> = group.iter().map(|on| on.size.and_then(|size| Some((size, size_move(&on.cyl, size)?)))).collect();
    let mut left: Vec<(&ThreadOn, FaceSize, f64)> = group.iter().zip(&moves).filter_map(|(on, m)| m.map(|(size, d)| (*on, size, d))).collect();
    let mut input = input;
    while let Some(&(_, _, distance)) = left.first() {
        let (faces, rest): (Vec<_>, Vec<_>) = left.into_iter().partition(|(_, _, d)| (d - distance).abs() <= AT_SIZE);
        left = rest;
        let picks: Vec<Vec3> = faces.iter().map(|(_, size, _)| size.at).collect();
        #[cfg(test)]
        super::cost_tests::count(|c| c.thread_face_moves += 1);
        let Ok(moved) = kernel::offset_faces(&input.body, &picks, distance) else {
            return Ok(None);
        };
        for (on, size, _) in &faces {
            if moved_to_size(&moved, &on.info, &on.cyl, *size)?.is_err() {
                return Ok(None);
            }
        }
        input = Traced::step(moved, &[&input]);
    }
    let radii = group.iter().zip(&moves).map(|(on, m)| m.map_or(on.cyl.radius, |(size, _)| size.radius)).collect();
    Ok(Some((input, radii)))
}

/// Whether the face move left the round face of `moved` at the thread's size where it was
/// picked: `at` is the pick moved out from the axis with the face. Read first on the faces at
/// `at`, by their exact distance from it: one whose exact surface is the thread's cylinder, about
/// the face's axis at the size. Only the faces there are measured: the face nearest the pick over
/// the whole body would measure every face of it (a round on its rim too), and a failure to
/// measure any one of them would leave no face to read. Where the faces there can't be read so, the
/// material itself decides, by the kernel's exact point classification across the size at the
/// pick: a little short of it on the open side (in the hole, outside the shaft) is clear of the
/// material, a little past it is inside. `axis` is the plane square to the axis through its
/// point, which the kernel moves points straight out from. `Err` says what the body has at the
/// pick instead.
fn set_to_size(moved: &Body, cyl: &kernel::CylinderFace, size: FaceSize, at: Vec3, pitch: f64, axis: &Plane) -> std::result::Result<(), String> {
    let tol = moved.tolerance().max(AT_SIZE);
    // How far the pick lies from the axis, the kernel's: the moved pick lies as far off the
    // thread's cylinder as the pick lay off the face's (a pick on the display mesh lies inside it).
    let r_pick = solidcraft_feature_shaft_spline::route::axis_gap(cyl.axis_point, *cyl.axis, size.at, *cyl.axis).off;
    let off = (r_pick - cyl.radius).abs();
    let faces = moved.faces_within(at, off + 10.0 * tol).unwrap_or_default();
    let on_cylinder = |face: usize| match kernel::face_surface(moved, face) {
        Some(kernel::FaceSurface::Cylinder { origin, axis, radius }) => {
            let gap = solidcraft_feature_shaft_spline::route::axis_gap(cyl.axis_point, *cyl.axis, origin, *axis);
            (radius - size.radius).abs() <= AT_SIZE && gap.lean <= 1e-9 && gap.off <= 1e-6 * (1.0 + size.radius)
        }
        _ => false,
    };
    if faces.iter().any(|(face, _)| on_cylinder(*face)) {
        return Ok(());
    }
    // A little: well inside the thread's tolerances, past the body's tolerance, and short of half
    // the move, so the face where it was is on the far side of one of the two points.
    let (hair, by) = ((1e-3 * pitch).max(10.0 * tol), (size.radius - cyl.radius).abs());
    let hair = hair.min(by / 2.0);
    let across = (hair > 2.0 * tol && r_pick > tol).then(|| {
        let (open, solid) = if cyl.internal { (size.radius - hair, size.radius + hair) } else { (size.radius + hair, size.radius - hair) };
        // The point `r` from the axis, straight out through the pick.
        let class = |r: f64| moved.classify_point(solidcraft_feature_shaft_spline::route::moved_out(axis, size.at, r - r_pick)).ok();
        class(open) == Some(kernel::PointClass::Outside) && class(solid) == Some(kernel::PointClass::Inside)
    });
    if across == Some(true) {
        return Ok(());
    }
    let found: Vec<String> = faces
        .iter()
        .map(|(face, _)| match kernel::face_surface(moved, *face) {
            Some(kernel::FaceSurface::Cylinder { radius, .. }) => format!("a {} mm cylinder", show_mm(2.0 * radius)),
            Some(kernel::FaceSurface::Plane { .. }) => "a plane".to_string(),
            Some(_) => "a curved face".to_string(),
            None => "a free-form face".to_string(),
        })
        .collect();
    Err(if found.is_empty() { "no face".to_string() } else { found.join(", ") })
}

/// A modelled thread kept as drawn ([`ThreadAsk::face_as_drawn`]) in a hole wider than it needs,
/// as a design saved before modelled threads set their face to the thread's size made it: the hole
/// filled in to the thread's minor radius `r_min` over the threaded length first, so the groove
/// has the wall to cut into, with the radius the groove is then cut from. `ease` is the runout at
/// each end, `drill` the service's drill for a refusal's advice. The fill goes all the way round:
/// where the hole's wall is open along the thread (a cross hole, a cut through the side, a slanted
/// end) it would close the opening and stand out of the part (#14191), so the part of the fill
/// inside the wall, kept clear of the wall's faces, has to lie wholly in the material; otherwise
/// the hole is refused, as before #11609. Only such a thread comes here: one made now sets its face
/// to the thread's size ([`sized_face`]).
fn narrowed_bore(input: Traced, t: &ThreadInfo, cyl: &kernel::CylinderFace, ease: [f64; 2], drill: Option<f64>, r_min: f64) -> Result<(Traced, f64)> {
    let radius = cyl.radius;
    let (lo, hi) = ((t.start - ease[0]).max(cyl.start), (t.end + ease[1]).min(cyl.end));
    let k = *t.axis;
    // A half-plane through the axis, the ring's: its x square to the axis, as the plane square to
    // the axis gives it.
    let u = Plane::from_normal(t.axis_point, k).ok_or_else(|| DocError::Invalid("thread axis".into()))?.x;
    let plane = Plane { origin: t.axis_point + k * lo, x: u, y: k };
    let r_out = radius + 0.1 * t.pitch;
    // A ring about the axis: radii r0 to r1, from a0 to a1 along it past `lo`.
    let ring = |r0: f64, r1: f64, a0: f64, a1: f64| -> Result<Body> {
        let pts = [Vec2::new(r0, a0), Vec2::new(r1, a0), Vec2::new(r1, a1), Vec2::new(r0, a1)];
        let region = Region2 { outer: cad_values::Loop2::polygon(&pts), holes: Vec::new() };
        kernel::revolve(&plane, &[region], Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), std::f64::consts::TAU)?
            .pop()
            .ok_or_else(|| DocError::Invalid("the narrowed bore".into()))
    };
    let e = t.pitch * 1e-3;
    if kernel::boolean(&ring(radius + e, r_out - e, e, hi - lo - e)?, &input.body, BoolOp::Cut)?.is_some() {
        let m = &t.designation;
        let drill_for = drill.map(|drill| format!("; drill {} mm for {m}", show_mm(drill))).unwrap_or_default();
        return Err(DocError::Invalid(format!(
            "this {} mm hole is too wide for a modelled {m} thread and can't be filled in to fit it: its wall is open along the thread (a cross hole, a cut through the side or a slanted end){drill_for}",
            show_mm(2.0 * radius)
        )));
    }
    let sleeve = ring(r_min, r_out, 0.0, hi - lo)?;
    let filled =
        kernel::boolean(&input.body, &sleeve, BoolOp::Union)?.ok_or_else(|| DocError::Invalid("narrowing the hole removed everything".into()))?;
    let unnamed = crate::lineage::Lineage::unnamed(&sleeve);
    let lineage = input.lineage.and_then(|l| crate::lineage::Lineage::step(&filled, &[&l, &unnamed]));
    Ok((Traced { body: filled, lineage, recipe: None }, r_min))
}

pub(super) fn cut_with_flanks(
    st: &mut ModelState,
    on: ThreadOn,
    (tip, angle, depth): (ThreadTip, Option<f64>, Option<f64>),
    continuous_flanks: bool,
    cone_tip: bool,
) -> Result<Option<String>> {
    let groove = modelled_groove(&on)?;
    let ThreadOn {
        info: t,
        thread,
        groove: _,
        taper: taper_start,
        cyl,
        ends,
        steep,
        ease,
        from: from_side,
        size,
        narrow,
        shift,
        shoulder_unchecked,
        start,
        helix,
    } = on;
    // The service's drill, which a refusal of an internal thread advises.
    let drill = if t.internal { thread.tap_drill().ok() } else { None };
    let i = st.bodies.iter().position(|b| b.name == t.body).ok_or_else(|| DocError::Invalid("threaded body".into()))?;
    let Some(mb) = st.bodies.get(i).cloned() else { return Err(DocError::Invalid("body".into())) };
    // The face set to the thread's own size first ([`sized_face`]); the groove is cut from there.
    // A thread kept as drawn keeps its face as it was made, a hole wider than it needs narrowed
    // first ([`narrowed_bore`]).
    let (mut input, radius) = face_at_size(mb.traced(), &t, &cyl, size, narrow, ease, drill)?;
    // The exact grooves: SMLib's screw sweeps, cut by one B-rep boolean.
    // A taper thread starts at its free end at the major diameter its standard puts there
    // ([`thread_on`]): an internal one's gauge (reference) diameter at its face, an external
    // one's small end's.
    let taper = taper_start.map(|d0| (d0, from_side));
    // The chamfered ends: the cut a Chamfer of the threaded rim after the Thread makes
    // ([`chamfer_ends`]). The cut and the groove's commute, so a parallel thread's ends are cut
    // first, on the face as it was set to size, and the groove's check (at a shoulder) holds the
    // finished result; a taper thread's after its groove has trimmed its crests to the taper. A
    // thread of an older design (no `cone_tip`) keeps the ring it cut its ends with
    // ([`legacy_chamfer_ends`]): before the groove with continuous flanks, after it without, so
    // its faces and the names saved on them stay as they were.
    let tips = if tip == ThreadTip::None {
        Vec::new()
    } else {
        let tips = tip_ends(&t, &groove, (cyl.start, cyl.end), ends, (tip, from_side), angle, depth, taper, shift)?;
        if cone_tip { with_openings(&mb.body, &t, (cyl.start, cyl.end), cyl.radius, tips) } else { tips }
    };
    let mut kept = None;
    let first = continuous_flanks && (taper.is_none() || !cone_tip);
    if first {
        input =
            if cone_tip { chamfer_ends(input, &t, radius, true, &tips, &mut kept)? } else { legacy_chamfer_ends(input, &t, &groove, radius, &tips)? };
    }
    let cut_grooves = |ends: [End; 2]| -> Result<(Option<Body>, Body, Option<Body>)> {
        let tool = groove_tool(&t, &groove, drill, cyl, ends, steep, ease, radius, taper, continuous_flanks, start, helix)?;
        #[cfg(test)]
        super::cost_tests::count(|c| c.thread_cuts += 1);
        let cut = kernel::boolean(&input.body, &tool, BoolOp::Cut)?;
        // Now rather than at the feature's end, where it could only fail the feature.
        let checked = if ends.contains(&End::Shoulder) {
            if let Some(body) = &cut {
                super::check_feature_body(body)?;
                Some(body.clone())
            } else {
                None
            }
        } else {
            None
        };
        Ok((cut, tool, checked))
    };
    // A design that built with the square stop keeps building: where the kernel can't make the
    // trimmed cut, the groove stops clear of the shoulder as it did, and the feature says so.
    let mut made = cut_grooves(ends);
    let mut square_stop = shoulder_unchecked;
    if matches!(made, Err(DocError::Kernel(_))) && ends.contains(&End::Shoulder) {
        made = cut_grooves(ends.map(|e| if e == End::Shoulder { End::Closed } else { e }));
        square_stop = true;
    }
    let note = (square_stop && made.is_ok()).then(|| {
        format!(
            "the {} thread's groove could not be run down to the {} here, so it stops clear of it and its last turn is left uncut",
            t.designation,
            if t.internal { "hole's bottom" } else { "shoulder" }
        )
    });
    let (nb, groove_tool, checked) = made?;
    let nb = nb.ok_or_else(|| DocError::Invalid("the thread removed everything".into()))?;
    // The groove's ends are its sweep's caps; its walls have no role to name them by.
    let named = crate::lineage::Lineage::groove(&groove_tool);
    let lineage = input.lineage.and_then(|l| crate::lineage::Lineage::step(&nb, &[&l, &named]));
    let nb = Traced { body: nb, lineage, recipe: None };
    let nb = if first {
        nb
    } else if cone_tip {
        chamfer_ends(nb, &t, radius, true, &tips, &mut kept)?
    } else {
        legacy_chamfer_ends(nb, &t, &groove, radius, &tips)?
    };
    if let Some(slot) = st.bodies.get_mut(i) {
        // A later tip boolean needs its own check; the unmodified shoulder cut already passed.
        if checked.as_ref().is_some_and(|body| body.same_shape(&nb.body)) {
            super::remember_checked_thread_output(&mb.name, &nb.body);
        }
        *slot = mb.remade(nb);
    }
    Ok(match (note, kept) {
        (Some(a), Some(b)) => Some(format!("{a}; {b}")),
        (a, b) => a.or(b),
    })
}

/// A modelled thread's face as its groove is cut into it, with its radius: set to the thread's own
/// size ([`sized_face`]), a hole kept as drawn narrowed first ([`narrowed_bore`]), any other as it is.
fn face_at_size(
    input: Traced,
    t: &ThreadInfo,
    cyl: &kernel::CylinderFace,
    size: Option<FaceSize>,
    narrow: Option<f64>,
    ease: [f64; 2],
    drill: Option<f64>,
) -> Result<(Traced, f64)> {
    match (size, narrow) {
        (Some(size), _) => sized_face(input, t, cyl, size),
        (None, Some(r_min)) => narrowed_bore(input, t, cyl, ease, drill, r_min),
        (None, None) => Ok((input, cyl.radius)),
    }
}

/// A modelled thread of a design whose threads are drawn as symbols ([`Document::threads_as_symbols`],
/// #30710): all of [`cut_with_flanks`] but the groove. Its face gets the thread's size and its ends
/// their chamfers, so the part is the thread's envelope, and the thread is listed as a cosmetic one is,
/// at the face's new radius.
pub(super) fn list_as_symbol(
    st: &mut ModelState,
    on: &ThreadOn,
    (tip, angle, depth): (ThreadTip, Option<f64>, Option<f64>),
    cone_tip: bool,
) -> Result<Option<String>> {
    let (t, span) = (&on.info, (on.cyl.start, on.cyl.end));
    let i = st.bodies.iter().position(|b| b.name == t.body).ok_or_else(|| DocError::Invalid("threaded body".into()))?;
    let Some(mb) = st.bodies.get(i).cloned() else { return Err(DocError::Invalid("body".into())) };
    let drill = if t.internal { on.thread.tap_drill().ok() } else { None };
    let (mut made, radius) = face_at_size(mb.traced(), t, &on.cyl, on.size, on.narrow, on.ease, drill)?;
    let mut kept = None;
    if tip != ThreadTip::None {
        let groove = modelled_groove(on)?;
        let tips = tip_ends(t, &groove, span, on.ends, (tip, on.from), angle, depth, on.taper.map(|d0| (d0, on.from)), on.shift)?;
        made = if cone_tip {
            chamfer_ends(made, t, radius, true, &with_openings(&mb.body, t, span, on.cyl.radius, tips), &mut kept)?
        } else {
            legacy_chamfer_ends(made, t, &groove, radius, &tips)?
        };
    }
    if let Some(slot) = st.bodies.get_mut(i) {
        *slot = mb.remade(made);
    }
    st.threads.push(ThreadInfo { radius, ..on.info.clone() });
    Ok(kept)
}

/// The chamfered ends of a cosmetic thread ([`tip_ends`]), cut into the stock as a modelled
/// thread's are, the default depth from the thread's basic groove: the thread is only listed, but
/// the part's ends are what a threaded part has.
fn cut_tip(st: &mut ModelState, on: &ThreadOn, (tip, angle, depth): (ThreadTip, Option<f64>, Option<f64>), cone_tip: bool) -> Result<Option<String>> {
    let t = &on.info;
    let groove = match on.groove {
        Some(g) => g,
        None => on.thread.groove(t.internal).map_err(DocError::Invalid)?,
    };
    let i = st.bodies.iter().position(|b| b.name == t.body).ok_or_else(|| DocError::Invalid("threaded body".into()))?;
    let Some(mb) = st.bodies.get(i).cloned() else { return Err(DocError::Invalid("body".into())) };
    let taper = on.taper.map(|d0| (d0, on.from));
    let tips = tip_ends(t, &groove, (on.cyl.start, on.cyl.end), on.ends, (tip, on.from), angle, depth, taper, on.shift)?;
    let tips = if cone_tip { with_openings(&mb.body, t, (on.cyl.start, on.cyl.end), on.cyl.radius, tips) } else { tips };
    let mut kept = None;
    let input = if cone_tip {
        chamfer_ends(mb.traced(), t, on.cyl.radius, false, &tips, &mut kept)?
    } else {
        legacy_chamfer_ends(mb.traced(), t, &groove, on.cyl.radius, &tips)?
    };
    if let Some(slot) = st.bodies.get_mut(i) {
        *slot = mb.remade(input);
    }
    Ok(kept)
}

/// How deep a chamfered end goes where no standard gives its depth, as a share of the thread's
/// depth from crest to root: as far past the root as ISO 4753's default for an ISO metric thread,
/// its root diameter d3 = d - 17H/12 against the basic root d1 = d - 5H/4 (ISO 68-1's profile, H =
/// √3/2 P; ISO 724 prints the factors rounded, 1.226869 P and 1.082532 P): 17/15 of the depth.
const TIP_DEPTH_PER_THREAD_DEPTH: f64 = 17.0 / 15.0;

/// `input` with each of `tips` chamfered, in turn: the cut by the end's cone that a Chamfer of a
/// threaded rim builds ([`kernel::chamfer_end`]), the one construction of a thread's chamfered end
/// and of a chamfer of its rim after it, on a modelled thread's groove and a cosmetic thread's
/// plain stock alike.
fn chamfer_ends(mut input: Traced, t: &ThreadInfo, radius: f64, modelled: bool, tips: &[TipEnd], kept: &mut Option<String>) -> Result<Traced> {
    for tip in tips {
        let end = match tip.entry(t, radius, modelled) {
            Entry::Chamfer(end) => end,
            Entry::Nothing => continue,
            Entry::Kept => {
                kept.get_or_insert_with(|| {
                    format!(
                        "the {} thread's chamfer was not cut at an end that already opens into a cone whose outer rim is not on a flat end: that cone stays as the entry",
                        t.designation
                    )
                });
                continue;
            }
        };
        let cut = kernel::chamfer_end(&input.body, &end)?;
        input = input.then(cut);
    }
    Ok(input)
}

/// `tips` with the cone each end already runs out into (a hole's countersink, a shaft's chamfer
/// made by another feature), where it has one ([`kernel::end_opening`], on the body as it was
/// before the thread, `radius` its face's): a thread of the current design measures its chamfer
/// from that cone's outer rim ([`TipEnd::entry`]).
fn with_openings(body: &Body, t: &ThreadInfo, span: (f64, f64), radius: f64, tips: Vec<TipEnd>) -> Vec<TipEnd> {
    let k = *t.axis;
    tips.into_iter()
        .map(|end| {
            // Asked at the face's own end, where its countersink's lower rim lies: a tip is cut
            // only at a free end, which the thread reaches within a thousandth of a pitch of it,
            // and the query's tolerance can be tighter than that.
            let face_end = if end.at == t.start { span.0 } else { span.1 };
            let opening = kernel::end_opening(body, t.axis_point + k * face_end, end.out_dir, radius, t.internal);
            TipEnd { opening, ..end }
        })
        .collect()
}

/// `input` with each of `tips` cut by its ring ([`tip_cones`]): the ends of a thread of an older
/// design, saved without `cone_tip`.
fn legacy_chamfer_ends(mut input: Traced, t: &ThreadInfo, groove: &ThreadGroove, radius: f64, tips: &[TipEnd]) -> Result<Traced> {
    for cone in tip_cones(t, groove, radius, tips)? {
        let cut = kernel::boolean(&input.body, &cone, BoolOp::Cut)?.ok_or_else(|| DocError::Invalid("the chamfer removed everything".into()))?;
        let unnamed = crate::lineage::Lineage::unnamed(&cone);
        let lineage = input.lineage.and_then(|l| crate::lineage::Lineage::step(&cut, &[&l, &unnamed]));
        input = Traced { body: cut, lineage, recipe: None };
    }
    Ok(input)
}

/// The chamfered ends of a thread at the free ends `tip` names (`Start` at `from`,
/// `End` opposite it, `Both` at each free end), each the chamfer of the end's rim
/// ([`chamfer_ends`]) with its cone `angle` to the axis (default 45°). On a shaft (ISO 4753, chamfered end CH): the material
/// outside the cone that reaches the diameter d_f = d - 2 `depth` at the face's end, so the last
/// teeth taper into it. In a hole: the entry's countersink, the material inside the cone that
/// opens to the minor diameter plus 2 `depth` at the face, so the first teeth taper out of it.
/// ISO 4753 bounds a shaft's d_f by the external thread's minor diameter; for an ISO metric
/// thread (the series whose tip standard the thread service names as ISO 4753) the default is that
/// bound, the external thread's root diameter d3 = d - 17H/12 of ISO 724's design profile (H =
/// √3/2 P), built from the exact profile as the groove is (ISO 724 prints it rounded, d - 1.226869
/// P, as the thread service gives it). It lies below the modelled basic root d1,
/// so the cone crosses the root cylinder and leaves a whole ring on the end; one ending on the
/// root itself would pinch to nothing wherever the groove reaches the end. Every other thread's
/// default goes as far past its root in proportion to its depth ([`TIP_DEPTH_PER_THREAD_DEPTH`]):
/// a shaft's below its root, a hole's countersink past its major diameter. A taper thread's
/// `taper` (its major diameter where it starts, the end it starts from) puts each end's diameters
/// where the groove's taper has them there, and `depth` is measured from those. `groove` is the
/// thread's groove on its side. A hole's countersink that stays inside its wall (its foot on the
/// face inside the wall's radius) takes nothing and is left out.
/// A hole's minor radius at an end of its thread where the nominal major diameter is `major_here`
/// (a taper thread's changes along it): the internal groove's crest (`crest_r`, at the nominal
/// major diameter `nominal`), moved with the major. It is measured from the crest, not from the
/// root: a trapezoidal, Acme or inch buttress nut's root lies its crest clearance outside the
/// nominal major (ISO 2904's D4 = d + 2 ac), so its root less the thread's depth would fall that
/// clearance inside the minor diameter.
fn internal_minor_r(groove: &ThreadGroove, nominal: f64, major_here: f64) -> f64 {
    groove.crest_r + (major_here - nominal) / 2.0
}

fn tip_ends(
    t: &ThreadInfo,
    groove: &ThreadGroove,
    span: (f64, f64),
    ends: [End; 2],
    (tip, from): (ThreadTip, usize),
    angle: Option<f64>,
    depth: Option<f64>,
    taper: Option<(f64, usize)>,
    shift: f64,
) -> Result<Vec<TipEnd>> {
    let a = angle.unwrap_or(std::f64::consts::FRAC_PI_4);
    if !(a > 1f64.to_radians() && a < 89f64.to_radians()) {
        return Err(DocError::Invalid("the chamfer's angle to the axis must be between 1° and 89°".into()));
    }
    // The major diameter at each end of the axis: a taper's changes by the groove's taper from
    // where it starts, growing along a shaft and shrinking into a hole.
    let major = |side: usize| match taper {
        Some((d0, start)) if side == start => d0,
        Some((d0, _)) if t.internal => d0 - (t.end - t.start) * groove.taper.unwrap_or(0.0),
        Some((d0, _)) => d0 + (t.end - t.start) * groove.taper.unwrap_or(0.0),
        None => t.major_diameter,
    };
    // A shaft's crest where its clearance moved it in (#4087; `shift` is 0 without one): its
    // chamfer's foot is measured from there, else a shallow chamfer's foot would lie above the
    // crest and cut nothing. A hole's countersink is measured from its minor radius, which the
    // moved groove already gives.
    let crest = |side: usize| if t.internal { major(side) } else { major(side) + 2.0 * shift };
    // The thread's depth, from its crest to its root.
    let thread_depth = (groove.root_r - groove.crest_r).abs();
    let iso_4753 = !t.internal && matches!(kernel::threads::item(t.series).tip, Some(TipStandard::Iso4753));
    let depth = match depth {
        Some(d) => d,
        // ISO 724's d3 = d - 17H/12 from the exact profile: 17H/24 deep.
        None if iso_4753 => 17.0 / 24.0 * t.pitch * 3f64.sqrt() / 2.0,
        None => thread_depth * TIP_DEPTH_PER_THREAD_DEPTH,
    };
    let smallest = crest(0).min(crest(1)) / 2.0;
    if !(depth > 0.0 && (t.internal || smallest - depth > 1e-3)) {
        return Err(DocError::Invalid(if t.internal {
            "the chamfer's depth must be above 0 mm".to_string()
        } else {
            format!("the chamfer's depth must be between 0 and {} mm", show_mm(smallest))
        }));
    }
    let k = *t.axis;
    let length = t.end - t.start;
    let mut out = Vec::new();
    let mut any_free = false;
    let free = |side: usize| ends.get(side) == Some(&End::Free);
    if tip == ThreadTip::Start && !free(from) {
        return Err(DocError::Invalid("the end the thread starts from is not a free end (material goes on past it, or the thread stops inside the face): chamfer it with `tip: both`, or start the thread from its free end".into()));
    }
    for (side, at, out_dir) in [(0usize, t.start, -k), (1, t.end, k)] {
        if !free(side) || (tip == ThreadTip::Start && side != from) || (tip == ThreadTip::End && side == from) {
            continue;
        }
        any_free = true;
        let here = major(side);
        // A hole's countersink opens from its minor diameter here to `depth` past it; a shaft's
        // tip reaches in to d_f = d - 2 `depth` from its major diameter here.
        let minor = internal_minor_r(groove, t.major_diameter, here);
        out.push(TipEnd {
            at,
            out_dir,
            // Axial room along the threaded cylindrical face from this free end to its far end.
            room: if side == 0 { (span.1 - at).max(0.0) } else { (at - span.0).max(0.0) },
            foot: if t.internal { minor + depth } else { crest(side) / 2.0 - depth },
            major: crest(side),
            minor,
            // How the crest's radius changes going in from this end: a taper's, half its
            // diameter's change along the thread.
            crest_slope: if length > 0.0 { (major(1 - side) - here) / (2.0 * length) } else { 0.0 },
            slope: a.det_tan(),
            opening: None,
        });
    }
    if !any_free {
        if tip == ThreadTip::End {
            return Err(DocError::Invalid(
                "the far end of the thread is not a free end: the thread stops inside the face or meets material beyond it".into(),
            ));
        }
        return Err(DocError::Invalid("a chamfered tip needs a free end of the thread (one with no material past it)".into()));
    }
    Ok(out)
}

/// One chamfered end of a thread ([`tip_ends`]): where it is and the chamfer's cone there.
struct TipEnd {
    /// The end's place along the thread's axis.
    at: f64,
    /// The way out of the part along the axis there.
    out_dir: Vec3,
    /// How far the threaded face runs on from the end.
    room: f64,
    /// The radius of the chamfer's foot on the end face: d_f / 2 on a shaft, the countersink's
    /// radius in a hole.
    foot: f64,
    /// The thread's major diameter at the end, a shaft's moved in by its clearance.
    major: f64,
    /// A hole's minor radius at the end.
    minor: f64,
    /// How fast the crest's radius changes going in from the end (a taper's; 0 for a parallel
    /// thread).
    crest_slope: f64,
    /// The tangent of the cone's angle to the axis.
    slope: f64,
    /// The cone the end already runs out into, where the model has one ([`with_openings`]).
    opening: Option<kernel::EndOpening>,
}

/// What a chamfered end comes to ([`TipEnd::entry`]).
enum Entry {
    /// The chamfer to cut.
    Chamfer(kernel::EndChamfer),
    /// Nothing to cut: the chamfer misses the part, or the cone the end runs out into is already
    /// as wide.
    Nothing,
    /// The cone the end runs out into stays as it is: the chamfer could not be measured from
    /// where the cone's outer rim lies.
    Kept,
}

impl TipEnd {
    /// The end's chamfer, measured from the cone the end already runs out into where it has one:
    /// from the cone's outer rim plane, so the chamfer's cone and the existing one both open out
    /// of that plane and the profile is the wider of the two at each depth, with no step. Where
    /// the chamfer is nowhere wider (a hole) or narrower (a shaft) than the existing cone it cuts
    /// nothing. The outer rim must lie on a flat face with air beyond it, flat as far as the
    /// chamfer's foot (and its margin) reaches by the coaxial circles on that face (a straight edge
    /// or a step wall nearer the axis is not seen); otherwise (the part goes on past the rim, a
    /// slanted or curved face, another cone) the existing cone is kept as it is. The wall's
    /// length and a taper's crest are taken at that plane.
    fn entry(&self, t: &ThreadInfo, radius: f64, modelled: bool) -> Entry {
        let Some(open) = self.opening else { return self.shared(t, radius, modelled).map_or(Entry::Nothing, Entry::Chamfer) };
        // the outer rim's plane out from the end the chamfer is measured from
        let out = open.rise;
        let along = if modelled { self.crest_slope * out } else { 0.0 };
        let moved = TipEnd {
            at: self.at,
            out_dir: self.out_dir,
            room: (self.room + out).max(0.0),
            foot: self.foot - along,
            major: self.major - 2.0 * along,
            minor: self.minor - along,
            crest_slope: self.crest_slope,
            slope: self.slope,
            opening: None,
        };
        let Some(mut chamfer) = moved.shared(t, radius, modelled) else { return Entry::Nothing };
        let (side, wide) = if t.internal { (1.0, chamfer.radius + chamfer.distance) } else { (-1.0, chamfer.radius - chamfer.distance) };
        // the chamfer's cone and the existing one by their height above the end's plane
        let own = |h: f64| wide - side * self.slope * (open.rise - h);
        let existing = |h: f64| if h >= 0.0 { open.rim_radius - side * open.slope * (open.rise - h) } else { radius };
        let eps = 1e-6 * (1.0 + radius);
        // the straight sections compared at the outer rim and where the chamfer's cone ends (or at
        // the end's plane, where it goes on past it)
        let lowest = (open.rise - chamfer.depth).max(0.0);
        let cuts = [open.rise, lowest].into_iter().any(|h| side * (own(h) - existing(h)) > eps);
        if !cuts {
            return Entry::Nothing;
        }
        // the section's margin past the foot is a share of the chamfer's distance
        match open.flat_to {
            Some(reach) if !t.internal || wide + 0.25 * chamfer.distance <= reach => {
                chamfer.centre += self.out_dir * out;
                Entry::Chamfer(chamfer)
            }
            _ => Entry::Kept,
        }
    }

    /// The end's chamfer as the chamfer of its rim ([`kernel::EndChamfer`]): the crest the
    /// threaded part has at the end (`radius` the face as the thread left it; a modelled
    /// thread's crest is its major or minor diameter there, following its taper, a cosmetic
    /// thread's the face's own), and the chamfer down to where its cone meets that crest.
    /// `None` where the cone misses the part: a countersink inside the hole's wall, a tip
    /// outside the shaft.
    fn shared(&self, t: &ThreadInfo, radius: f64, modelled: bool) -> Option<kernel::EndChamfer> {
        let crest_slope = if modelled { self.crest_slope } else { 0.0 };
        let (gap, closing) = if t.internal {
            let crest = if modelled { radius.max(self.minor) } else { radius };
            (self.foot - crest, self.slope + crest_slope)
        } else {
            let crest = if modelled { radius.min(self.major / 2.0) } else { radius };
            (crest - self.foot, self.slope - crest_slope)
        };
        if !(gap > 0.0 && closing > 0.0) {
            return None;
        }
        // where the cone meets the crest, going in from the end
        let depth = gap / closing;
        let distance = depth * self.slope;
        let k = *t.axis;
        Some(kernel::EndChamfer {
            centre: t.axis_point + k * self.at,
            axis: self.out_dir,
            radius: if t.internal { self.foot - distance } else { self.foot + distance },
            distance,
            depth,
            bore: t.internal,
            wall: self.room,
        })
    }
}

/// The rings a thread of an older design (saved without `cone_tip`) cuts its ends with: kept so
/// those designs keep their faces and the names saved on them. `radius` is the threaded face's, `groove` the thread's. A countersink
/// inside the hole's wall takes nothing and has none.
fn tip_cones(t: &ThreadInfo, groove: &ThreadGroove, radius: f64, tips: &[TipEnd]) -> Result<Vec<Body>> {
    let k = *t.axis;
    let u = k.cross(if k.x.abs() < 0.9 { Vec3::new(1.0, 0.0, 0.0) } else { Vec3::new(0.0, 1.0, 0.0) });
    let u = u.normalized().ok_or_else(|| DocError::Invalid("thread axis".into()))?;
    // Past the end only the radii the groove's overrun already reaches (r >= d_f / 2), so
    // nothing past a free end beyond the thread is touched.
    let e = 0.5 * t.pitch;
    let reach = kernel::threads::groove_reach(groove);
    let mut out = Vec::new();
    for end in tips {
        if t.internal && end.foot <= radius {
            continue;
        }
        let (slope, room, r_f) = (end.slope, end.room, end.foot);
        // In the plane: x radial, y outward along the axis from the end.
        let plane = Plane { origin: t.axis_point + k * end.at, x: u, y: end.out_dir };
        let pts = if t.internal {
            // A hole's countersink, stepping only `reach` inside the bore wall (and less when
            // needed so the tool stays strictly clear of a shallow hole's bottom or far end,
            // #25509).
            let h_chamfer = (r_f - radius) / slope;
            let mut dr = reach.min(0.5 * radius);
            if h_chamfer < room {
                let max_dr = 0.5 * (room - h_chamfer) * slope;
                if max_dr > 1e-5 {
                    dr = dr.min(max_dr);
                }
            }
            let r_in = radius - dr;
            [Vec2::new(r_f, 0.0), Vec2::new(r_in, -(r_f - r_in) / slope), Vec2::new(r_in, e), Vec2::new(r_f, e)]
        } else {
            let r_wall = radius.max(end.major / 2.0);
            let h_chamfer = (r_wall - r_f).max(0.0) / slope;
            let mut dr = reach;
            if h_chamfer < room {
                let max_dr = 0.5 * (room - h_chamfer) * slope;
                if max_dr > 1e-5 {
                    dr = dr.min(max_dr);
                }
            }
            let r_out = r_wall + dr;
            [Vec2::new(r_f, 0.0), Vec2::new(r_f, e), Vec2::new(r_out, e), Vec2::new(r_out, -(r_out - r_f) / slope)]
        };
        let region = Region2 { outer: cad_values::Loop2::polygon(&pts), holes: Vec::new() };
        let mut ring = kernel::revolve(&plane, &[region], Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), std::f64::consts::TAU)?;
        out.push(ring.pop().ok_or_else(|| DocError::Invalid("chamfer".into()))?);
    }
    Ok(out)
}

/// Replace the existing shoulder-trim failure hook for document orchestration tests.
#[cfg(test)]
pub(super) fn replace_empty_trim_for_test(value: bool) -> bool {
    tests::EMPTY_TRIM.replace(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #28937 review: the box that tells two taps' groove tools apart, before they are joined
    /// without a check, reaches past the groove's root once a clearance moved it out (#4087). A
    /// custom 10 x 1 thread with a 20° flank is 1.772 mm deep, so a clearance of 1.1 mm is allowed,
    /// and its groove's root lies at 5 + 1.1 = 6.1 mm from the axis. Before, the box reached the
    /// major radius plus one pitch, 6 mm, short of that root, so two such holes 12.1 mm apart
    /// were taken as apart while their roots could meet. A shaft's clearance moves its groove in
    /// and leaves the reach as it was.
    #[test]
    fn a_tap_tools_reach_covers_the_root_its_clearance_moved_out() {
        let root = 5.0 + 1.1;
        assert!(tap_tool_reach(10.0, 1.0, 1.1) >= root, "the box stops short of the moved root");
        assert!((tap_tool_reach(10.0, 1.0, 0.0) - 6.0).abs() < 1e-12, "no clearance: as before");
        assert!((tap_tool_reach(10.0, 1.0, -0.2) - 6.0).abs() < 1e-12, "a shaft's clearance moves in");
    }
    use cad_geom::det::DetMath;
    use std::cell::Cell;

    thread_local! {
        /// Make [`trim_at_shoulders`] find nothing of the groove left.
        pub(super) static EMPTY_TRIM: Cell<bool> = const { Cell::new(false) };
        /// Make the rising-shoulder check fail as the kernel would.
        pub(super) static FAIL_CLEARANCE: Cell<bool> = const { Cell::new(false) };
    }

    fn ask() -> ThreadAsk<'static> {
        ThreadAsk {
            series: None,
            designation: Some("M10"),
            class: None,
            hand: ThreadHand::Right,
            starts: 1,
            steep: SteepFlank::default(),
            extent: Extent::Full,
            from: None,
            offset: 0.0,
            modeled: true,
            chamfered: false,
            ease_out: (0.0, 0.0),
            to_bottom: false,
            clearance: 0.0,
            tapped: false,
            wall: None,
            among: None,
            old_auto_size: false,
            face_as_drawn: false,
            start_on_face: false,
            doc: None,
        }
    }

    /// How a thread's ends meet the face at (5, 0, z) of `body`.
    fn ends_of(body: Body, z: f64) -> [End; 2] {
        let mut st = ModelState::default();
        st.bodies.push(ModelBody::new("Part".into(), body, 1));
        thread_on(&st, 1, Vec3::new(5.0, 0.0, z), &ask()).unwrap().ends
    }

    /// Three parts built alike, each with its bore in the same place. A thread that says nothing of its
    /// body goes on its own part's. One whose wall names a body (#40892) goes on that one, whatever part
    /// asks. The faces a kept cut is known by (#33792) are the ones it chooses from: that body alone.
    #[test]
    fn a_wall_that_names_its_body_is_the_only_one_a_thread_chooses_from() {
        let mut st = ModelState::default();
        for component in 1..=3 {
            let block = kernel::box_solid(Vec3::new(-10.0, -10.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap();
            let bore = kernel::cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 2.5, 12.0).unwrap();
            let mut part = ModelBody::new(format!("Part{component}"), kernel::boolean(&block, &bore, BoolOp::Cut).unwrap().unwrap(), component);
            part.component = component;
            st.bodies.push(part);
        }
        let (p, ends) = (Vec3::new(2.5, 0.0, 5.0), (Vec3::ZERO, Vec3::new(0.0, 0.0, 10.0)));
        let tapped = ThreadAsk { designation: Some("M6"), tapped: true, ..ThreadAsk::default() };
        for own in 0..3 {
            let component = Some(own as u64 + 1);
            for (wall, want) in [(None, own), (Some(0), 0), (Some(1), 1), (Some(2), 2)] {
                let ask = ThreadAsk { wall: wall.map(|i| (i, ends.0, ends.1)), ..tapped };
                let among: Vec<usize> = cylinders_at(&st, component, p, &ask).into_iter().map(|(i, _)| i).collect();
                assert_eq!(among, [want], "part {own}, wall {wall:?}");
                let on = thread_on_in(&st, 9, component, p, &ask).unwrap();
                assert_eq!(on.info.body, st.bodies.as_slice()[want].name, "part {own}, wall {wall:?}");
            }
        }
        // A body with no bore there is no reason to take another's.
        let plain = kernel::box_solid(Vec3::new(-10.0, -10.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap();
        st.bodies.push(ModelBody::new("Plain".into(), plain, 4));
        let ask = ThreadAsk { wall: Some((3, ends.0, ends.1)), ..tapped };
        assert!(cylinders_at(&st, Some(1), p, &ask).is_empty());
        assert!(thread_on_in(&st, 9, Some(1), p, &ask).is_err());
    }

    /// A shoulder that stays beyond the face's end takes the trim. One rising back along the face
    /// (a slanted plate, a boss on a round body) keeps the square stop.
    #[test]
    fn only_a_shoulder_that_stays_beyond_the_faces_end_takes_the_trim() {
        let z = Vec3::new(0.0, 0.0, 1.0);
        let join = |a: &Body, b: &Body| kernel::boolean(a, b, BoolOp::Union).unwrap().unwrap();
        let boss = kernel::cylinder(Vec3::new(0.0, 0.0, 2.0), z, 5.0, 26.0).unwrap();
        let plate = kernel::box_solid(Vec3::new(-20.0, -20.0, -6.0), Vec3::new(20.0, 20.0, 2.0)).unwrap();
        let flat = ends_of(join(&plate, &boss), 20.0);
        assert!(flat.contains(&End::Shoulder), "{flat:?}");
        let tilted = kernel::cylinder(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.2, 0.0, 1.0), 20.0, 6.0).unwrap();
        let slanted = ends_of(join(&tilted, &boss), 20.0);
        assert!(slanted.contains(&End::Closed) && !slanted.contains(&End::Shoulder), "{slanted:?}");
        let round = kernel::cylinder(Vec3::new(0.0, -20.0, 0.0), Vec3::new(0.0, 1.0, 0.0), 10.0, 40.0).unwrap();
        let on_round = ends_of(join(&round, &boss), 20.0);
        assert!(on_round.contains(&End::Closed) && !on_round.contains(&End::Shoulder), "{on_round:?}");
    }

    /// Where the kernel can't check the shoulder, the thread still builds with the square stop, and
    /// the feature says its last turn is left uncut.
    #[test]
    fn a_shoulder_the_kernel_cannot_check_keeps_the_square_stop_and_says_so() {
        let plate = kernel::box_solid(Vec3::new(-20.0, -20.0, 0.0), Vec3::new(20.0, 20.0, 6.0)).unwrap();
        let boss = kernel::cylinder(Vec3::new(0.0, 0.0, 6.0), Vec3::new(0.0, 0.0, 1.0), 5.0, 16.0).unwrap();
        let body = kernel::boolean(&plate, &boss, BoolOp::Union).unwrap().unwrap();
        let mut st = ModelState::default();
        st.bodies.push(ModelBody::new("Part".into(), body, 1));
        FAIL_CLEARANCE.set(true);
        let on = thread_on(&st, 1, Vec3::new(5.0, 0.0, 14.0), &ask());
        FAIL_CLEARANCE.set(false);
        let on = on.unwrap();
        assert!(on.ends.contains(&End::Closed) && !on.ends.contains(&End::Shoulder), "{:?}", on.ends);
        let note = cut_with_flanks(&mut st, on, (ThreadTip::None, None, None), false, false).unwrap();
        assert!(note.is_some_and(|n| n.contains("M10") && n.contains("left uncut")));
    }

    /// Where the trim leaves nothing of the groove, a thread at a shoulder that built with the
    /// square stop still builds with it, and the feature says its last turn is left uncut.
    #[test]
    fn a_shoulder_cut_the_kernel_refuses_falls_back_to_the_square_stop_and_says_so() {
        let plate = kernel::box_solid(Vec3::new(-20.0, -20.0, 0.0), Vec3::new(20.0, 20.0, 6.0)).unwrap();
        let boss = kernel::cylinder(Vec3::new(0.0, 0.0, 6.0), Vec3::new(0.0, 0.0, 1.0), 5.0, 16.0).unwrap();
        let body = kernel::boolean(&plate, &boss, BoolOp::Union).unwrap().unwrap();
        let build = |fail: bool| {
            let mut st = ModelState::default();
            st.bodies.push(ModelBody::new("Part".into(), body.clone(), 1));
            let on = thread_on(&st, 1, Vec3::new(5.0, 0.0, 14.0), &ask()).unwrap();
            EMPTY_TRIM.set(fail);
            let note = cut_with_flanks(&mut st, on, (ThreadTip::None, None, None), false, false);
            EMPTY_TRIM.set(false);
            (note.unwrap(), kernel::measure(&st.bodies[0].body).unwrap().volume)
        };
        let (none, trimmed) = build(false);
        assert_eq!(none, None);
        let (note, square) = build(true);
        assert!(note.is_some_and(|n| n.contains("M10") && n.contains("left uncut")));
        // The square stop leaves about half a pitch's worth of groove uncut: well over a mm³.
        assert!(square > trimmed + 1.0, "{square} vs {trimmed}");
    }

    /// #22616: asked to, a modelled internal thread runs down to a blind hole's bottom, trimmed at
    /// the bottom's plane as a thread at a shoulder is: more of the wall is cut than when it stops
    /// clear of the bottom, and nothing past the bottom. Not asked, it stops clear, as before.
    #[test]
    fn an_internal_thread_asked_to_runs_down_to_a_blind_holes_bottom() {
        // A 40 x 40 x 20 mm block with an 8.5 mm hole (M10's tap drill) 12 mm deep from the top.
        let block = kernel::box_solid(Vec3::new(-20.0, -20.0, 0.0), Vec3::new(20.0, 20.0, 20.0)).unwrap();
        let drill = kernel::cylinder(Vec3::new(0.0, 0.0, 8.0), Vec3::new(0.0, 0.0, 1.0), 4.25, 13.0).unwrap();
        let body = kernel::boolean(&block, &drill, BoolOp::Cut).unwrap().unwrap();
        let build = |to_bottom: bool| {
            let mut st = ModelState::default();
            st.bodies.push(ModelBody::new("Part".into(), body.clone(), 1));
            let on = thread_on(&st, 1, Vec3::new(4.25, 0.0, 14.0), &ThreadAsk { to_bottom, ..ask() }).unwrap();
            let ends = on.ends;
            let note = cut_with_flanks(&mut st, on, (ThreadTip::None, None, None), false, false).unwrap();
            (ends, note, kernel::measure(&st.bodies[0].body).unwrap().volume)
        };
        let (clear, _, stops_clear) = build(false);
        assert!(clear.contains(&End::Closed) && !clear.contains(&End::Shoulder), "{clear:?}");
        let (ends, note, to_bottom) = build(true);
        assert!(ends.contains(&End::Shoulder), "{ends:?}");
        assert_eq!(note, None, "the groove reaches the bottom");
        // The last turn or two of the groove more: at most the groove's ring (out to M10's major
        // radius) over two pitches, so nothing is cut under the bottom.
        let ring = std::f64::consts::PI * (5.0_f64.det_powi(2) - 4.25_f64.det_powi(2)) * 2.0 * 1.5;
        let more = stops_clear - to_bottom;
        assert!(more > 1e-3 && more < ring, "{more} mm³ more cut (at most {ring})");
    }

    /// A modelled thread on one hole leaves the other hole's wall a cylinder to thread: the
    /// second hole still takes its thread (#11367).
    ///
    /// The modelled thread cuts the body, and the cut must not take the body's other cylinders
    /// with it: the second hole's wall is still a cylinder, so it still takes a thread, modelled
    /// or cosmetic.
    #[test]
    fn a_modelled_thread_leaves_the_next_hole_a_cylinder_to_thread() {
        // An 80 x 80 x 20 mm block with two 5 mm holes.
        let block = kernel::box_solid(Vec3::new(-40.0, -40.0, 0.0), Vec3::new(40.0, 40.0, 20.0)).unwrap();
        let hole = |x: f64| kernel::cylinder(Vec3::new(x, 0.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 2.5, 22.0).unwrap();
        let mut body = kernel::boolean(&block, &hole(-20.0), BoolOp::Cut).unwrap().unwrap();
        body = kernel::boolean(&body, &hole(20.0), BoolOp::Cut).unwrap().unwrap();
        let mut st = ModelState::default();
        st.bodies.push(ModelBody::new("Part".into(), body, 1));
        let ask = ThreadAsk { designation: Some("M6"), ..ask() };
        // The first hole takes a modelled M6 thread.
        let on = thread_on(&st, 1, Vec3::new(-17.5, 0.0, 10.0), &ask).unwrap();
        cut_with_flanks(&mut st, on, (ThreadTip::None, None, None), false, false).unwrap();
        // The second hole's wall is still a cylinder: it takes a thread too.
        let on = thread_on(&st, 1, Vec3::new(22.5, 0.0, 10.0), &ask);
        assert!(on.is_ok(), "the second hole still has a cylinder to thread: {:?}", on.err());
        // And a modelled one cuts there as well.
        let on = thread_on(&st, 1, Vec3::new(22.5, 0.0, 10.0), &ask).unwrap();
        assert!(cut_with_flanks(&mut st, on, (ThreadTip::None, None, None), false, false).is_ok());
    }

    /// A sleeve's outer radius is 2.9 mm and the groove reaches 3 mm. Losing the
    /// exact edge curve must still find that wall using its readable chart outline.
    #[test]
    fn wall_cut_through_finds_wall_without_an_exact_extent() {
        let z = Vec3::new(0.0, 0.0, 1.0);
        let outer = kernel::cylinder(Vec3::ZERO, z, 2.9, 10.0).unwrap();
        let bore = kernel::cylinder(Vec3::new(0.0, 0.0, -1.0), z, 2.46, 12.0).unwrap();
        let body = kernel::boolean(&outer, &bore, BoolOp::Cut).unwrap().unwrap();
        let cyl = kernel::cylinder_face_at(&body, Vec3::new(2.46, 0.0, 5.0)).unwrap();
        // An empty spline cannot be converted to an exact query curve (None),
        // while the body's chart retains the boundary available to the fallback.
        let mut record = kernel::query::Query::of(&body).record().clone();
        for edge in &mut record.edges {
            edge.curve = cad_values::brep::Curve::Spline { knots: Vec::new(), points: Vec::new() };
            edge.nurbs = None;
        }
        let unreadable = kernel::query::Query::new(&record);
        let mut checked = false;
        let wall = wall_cut_through_with_extent(&body, &cyl, 3.0, (1.0, 9.0), |_, f| {
            let extent = unreadable.cylinder_axial_extent(f, body.tolerance());
            assert!(extent.is_none());
            checked = true;
            extent
        })
        .unwrap();
        assert!(checked, "the coaxial wall must be measured");
        assert_eq!(wall, Some(2.9));
        assert_eq!(wall_cut_through(&body, &cyl, 3.0, (1.0, 9.0)).unwrap(), wall);
    }

    /// A modelled thread whose groove reaches through the wall it is cut into is refused, with the
    /// wall's size and what fits, instead of leaving the part a coil (#29912). An M6 hole in a
    /// sleeve 5.8 mm across: M6's groove reaches out to its root, at least the 6 mm major, so it
    /// cuts through on every turn; the largest coarse thread the 4.92 mm hole takes whose root
    /// stays inside 5.8 mm is M5 (its root at 5 mm). An M6 shaft on a tube with a 5 mm bore: the
    /// groove reaches in to M6's basic minor, 4.917 mm, inside the bore. With wall to spare, and with a
    /// cross hole the groove opens into, both take the thread.
    #[test]
    fn a_modelled_groove_deeper_than_its_wall_is_refused_not_cut_through() {
        let z = Vec3::new(0.0, 0.0, 1.0);
        let tube = |r_out: f64, r_in: f64| {
            let outer = kernel::cylinder(Vec3::new(0.0, 0.0, 0.0), z, r_out, 10.0).unwrap();
            let bore = kernel::cylinder(Vec3::new(0.0, 0.0, -1.0), z, r_in, 12.0).unwrap();
            kernel::boolean(&outer, &bore, BoolOp::Cut).unwrap().unwrap()
        };
        let thread = |body: Body, x: f64| {
            let mut st = ModelState::default();
            st.bodies.push(ModelBody::new("Part".into(), body, 1));
            thread_on(&st, 1, Vec3::new(x, 0.0, 5.0), &ThreadAsk { designation: Some("M6"), ..ask() }).map(|_| ())
        };
        let m6 = crate::thread_forms::read_thread("M6").unwrap();
        let reach = 2.0 * m6.modelled_groove(true, None).unwrap().root_r;
        assert!(reach >= 6.0 - 1e-9, "M6's groove reaches {reach} mm across");
        let Err(DocError::Invalid(nut)) = thread(tube(2.9, 2.46), 2.46) else { panic!("the M6 thread cut through the 5.8 mm sleeve") };
        let said = format!("reaches {} mm across, past this body's outer surface at 5.8 mm", show_mm(reach));
        assert!(nut.contains(&said) && nut.ends_with("or thread the hole M5"), "{nut}");
        // ISO 68-1's basic profile: the external root at the major less 5H/4, H = √3/2 P.
        let inner = 2.0 * m6.modelled_groove(false, None).unwrap().root_r;
        let basic_minor = 6.0 - 1.25 * 3f64.sqrt() / 2.0;
        assert!((inner - basic_minor).abs() < 1e-6, "M6's groove reaches in to {inner} mm across, not {basic_minor}");
        let Err(DocError::Invalid(shaft)) = thread(tube(3.0, 2.5), 3.0) else { panic!("the M6 thread cut through the tube's 5 mm bore") };
        assert!(shaft.contains(&format!("reaches in to {} mm across, inside this body's 5 mm bore", show_mm(inner))), "{shaft}");
        // Wall to spare: an 8 mm nut, a tube with a 4 mm bore.
        assert!(thread(tube(4.0, 2.46), 2.46).is_ok());
        assert!(thread(tube(3.0, 2.0), 3.0).is_ok());
        // A 2 mm cross hole through the side of the 8 mm nut: the groove opens into it, the wall
        // round it stands.
        let cross = kernel::cylinder(Vec3::new(0.0, -5.0, 5.0), Vec3::new(0.0, 1.0, 0.0), 1.0, 10.0).unwrap();
        let drilled = kernel::boolean(&tube(4.0, 2.46), &cross, BoolOp::Cut).unwrap().unwrap();
        assert!(thread(drilled, 2.46).is_ok());
    }

    /// A tapped hole of a Unified size of the thread catalogue is the thread service's thread of
    /// its series, whatever spelling named it: a hyphenated size, half a thread per inch, and a
    /// special thread UNS; it keeps its callout as written, in capitals. Each is in a hole drilled
    /// with the service's drill.
    #[test]
    fn a_tapped_hole_takes_any_unified_size_of_the_catalogue() {
        for (text, designation, series) in [
            ("1-1/8-7 unc", "1-1/8-7 UNC", ThreadItem::Unc),
            ("2-4 1/2 UNC", "2-4 1/2 UNC", ThreadItem::Unc),
            ("0.390-27 UNS", "0.390-27 UNS", ThreadItem::Uns),
        ] {
            let size = crate::tapped_thread(text).unwrap();
            let r = size.tap_drill().unwrap() / 2.0;
            let block = kernel::box_solid(Vec3::new(-40.0, -40.0, 0.0), Vec3::new(40.0, 40.0, 20.0)).unwrap();
            let hole = kernel::cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::new(0.0, 0.0, 1.0), r, 22.0).unwrap();
            let mut st = ModelState::default();
            st.bodies.push(ModelBody::new("Part".into(), kernel::boolean(&block, &hole, BoolOp::Cut).unwrap().unwrap(), 1));
            let tapped = ThreadAsk { designation: Some(text), tapped: true, modeled: false, ..ask() };
            let on = thread_on(&st, 1, Vec3::new(r, 0.0, 10.0), &tapped).unwrap();
            assert_eq!((on.info.series, on.info.designation.as_str()), (series, designation), "{text}");
            assert!(on.info.internal && on.info.major_diameter == size.major_diameter && on.info.pitch == size.pitch, "{text}");
        }
    }

    /// A Thread's designation names a thread of its series or of another of its family (a UNC
    /// Thread takes 1/4-28 UNF, a Unified size; no trapezoidal Thread takes a Unified one), and
    /// stands in the thread as written; its class, the one given or the one its designation writes,
    /// is one the thread service gives the thread on the face's side; a designation ending in LH is
    /// left-handed. A 6.35 mm shaft takes 1/4-20 UNC and 1/4-28 UNF, both 1/4 in.
    #[test]
    fn a_threads_series_class_and_hand_are_its_designations_reading() {
        let mut st = ModelState::default();
        let shaft = kernel::cylinder(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), 3.175, 20.0).unwrap();
        st.bodies.push(ModelBody::new("Part".into(), shaft, 1));
        let on = |series, designation: &'static str, class: Option<&'static str>| {
            let ask = ThreadAsk { series: Some(series), designation: Some(designation), class, modeled: false, ..ask() };
            thread_on(&st, 1, Vec3::new(3.175, 0.0, 10.0), &ask)
        };
        let refused = |series, designation: &'static str, class: Option<&'static str>| on(series, designation, class).err().map(|e| e.to_string());
        let quarter = on(ThreadItem::Unc, "1/4-20 UNC-2A", None).unwrap();
        assert_eq!((quarter.info.designation.as_str(), quarter.info.class.as_deref()), ("1/4-20 UNC-2A", Some("2A")));
        assert_eq!((quarter.info.series, quarter.info.hand), (ThreadItem::Unc, ThreadHand::Right));
        let given = on(ThreadItem::Unc, "1/4-20 UNC", Some("3A")).unwrap();
        assert_eq!(given.info.class.as_deref(), Some("3A"));
        let wrong_side = refused(ThreadItem::Unc, "1/4-20 UNC", Some("2B")).unwrap_or_default();
        assert!(wrong_side.contains("on a shaft takes class 1A, 2A or 3A, not 2B"), "{wrong_side}");
        let both = refused(ThreadItem::Unc, "1/4-20 UNC-2A", Some("3A")).unwrap_or_default();
        assert!(both.contains("writes class 2A, not 3A"), "{both}");
        let other = refused(ThreadItem::IsoMetricCoarse, "1/4-20 UNC", None).unwrap_or_default();
        assert!(other.contains("is a UNC thread, not ISO metric coarse (M)"), "{other}");
        assert!(other.contains("`1/4-20 UNC` is a unified designation, not metric: "), "{other}");
        assert_eq!(on(ThreadItem::Unc, "1/4-28 UNF", None).unwrap().info.series, ThreadItem::Unf);
        let no_family = refused(ThreadItem::Trapezoidal, "1/4-20 UNC", None).unwrap_or_default();
        assert!(no_family.contains("`1/4-20 UNC` is a UNC thread, not Trapezoidal (Tr)") && !no_family.contains("designation, not"), "{no_family}");
        let left = on(ThreadItem::Unc, "1/4-20 UNC-LH", None).unwrap();
        assert_eq!((left.info.designation.as_str(), left.info.hand), ("1/4-20 UNC-LH", ThreadHand::Left));
    }

    /// The radii of the cylindrical faces about the z axis of the one body of `st`, from their exact
    /// surfaces: a threaded shaft's crests are the largest, a threaded hole's the smallest.
    fn radii_about_z(st: &ModelState) -> Vec<f64> {
        let body = &st.bodies[0].body;
        (0..body.face_count())
            .filter_map(|f| match kernel::face_surface(body, f) {
                Some(kernel::FaceSurface::Cylinder { axis, radius, .. }) if axis.z.abs() > 1.0 - 1e-9 => Some(radius),
                _ => None,
            })
            .collect()
    }

    /// A modelled thread sets its face to the thread's own size before it cuts the groove: a 6.2 mm
    /// shaft threaded M6 is an M6 shaft, 6 mm over its crests with no class, and in class 6g the
    /// middle of the class's major diameter limits as the thread service gives them (5.794 and
    /// 5.974 mm: 5.884 mm). A 5 mm hole (M6's drill) tapped M6 in class 6H has its crests at the
    /// middle of 6H's minor diameter limits. A cosmetic thread and a taper one leave their faces as
    /// they are, and 6H, a hole's class, is refused on the shaft.
    #[test]
    fn a_modelled_thread_sets_its_face_to_the_threads_size() {
        let z = Vec3::new(0.0, 0.0, 1.0);
        let shaft = |radius: f64, height: f64| {
            let mut st = ModelState::default();
            st.bodies.push(ModelBody::new("Part".into(), kernel::cylinder(Vec3::new(0.0, 0.0, 0.0), z, radius, height).unwrap(), 1));
            st
        };
        let at = Vec3::new(3.1, 0.0, 5.0);
        let g6 = forms::class_limits_mm("M6", "6g", false).unwrap();
        let (least, most) = (g6.major_min.unwrap(), g6.major_max.unwrap());
        assert!((least - 5.794).abs() < 1e-9 && (most - 5.974).abs() < 1e-9, "{g6:?}");
        assert!(((least + most) / 2.0 - 5.884).abs() < 1e-9);
        for (class, crest) in [(None, 6.0), (Some("6g"), (least + most) / 2.0)] {
            let mut st = shaft(3.1, 10.0);
            let on = thread_on(&st, 1, at, &ThreadAsk { designation: Some("M6"), class, ..ask() }).unwrap();
            cut_with_flanks(&mut st, on, (ThreadTip::None, None, None), false, false).unwrap();
            assert!(st.bodies[0].body.validity().is_empty(), "{class:?}");
            let over = 2.0 * radii_about_z(&st).into_iter().fold(0.0, f64::max);
            assert!((over - crest).abs() < 1e-6, "{class:?}: {over} mm over the crests, not {crest}");
        }
        // A hole drilled 5 mm through a 20 x 20 x 10 mm block, tapped M6 in class 6H.
        let block = kernel::box_solid(Vec3::new(-10.0, -10.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let drill = kernel::cylinder(Vec3::new(0.0, 0.0, -1.0), z, 2.5, 12.0).unwrap();
        let mut st = ModelState::default();
        st.bodies.push(ModelBody::new("Part".into(), kernel::boolean(&block, &drill, BoolOp::Cut).unwrap().unwrap(), 1));
        let h6 = forms::class_limits_mm("M6", "6H", true).unwrap();
        let middle = (h6.minor_min.unwrap() + h6.minor_max.unwrap()) / 2.0;
        let tapped = ThreadAsk { designation: Some("M6"), class: Some("6H"), tapped: true, ..ask() };
        let on = thread_on(&st, 1, Vec3::new(2.5, 0.0, 5.0), &tapped).unwrap();
        cut_with_flanks(&mut st, on, (ThreadTip::None, None, None), false, false).unwrap();
        assert!(st.bodies[0].body.validity().is_empty());
        let across = 2.0 * radii_about_z(&st).into_iter().fold(f64::INFINITY, f64::min);
        assert!((across - middle).abs() < 1e-6, "{across} mm across the crests, not the middle of 6H's minor diameter {middle} ({h6:?})");
        // A cosmetic thread, and a taper one cut from its free end on a pipe thicker than its major
        // diameter (ISO 65's 21.3 mm for R 1/2), leave the face as it is.
        let st = shaft(3.1, 10.0);
        let cosmetic = thread_on(&st, 1, at, &ThreadAsk { designation: Some("M6"), modeled: false, ..ask() }).unwrap();
        assert!(cosmetic.size.is_none() && cosmetic.info.radius == 3.1);
        let pipe = shaft(10.65, 25.0);
        let taper = ThreadAsk { designation: Some("R 1/2"), from: Some(Vec3::new(10.65, 0.0, 25.0)), ..ask() };
        assert!(thread_on(&pipe, 1, Vec3::new(10.65, 0.0, 12.5), &taper).unwrap().size.is_none());
        // 6H is a hole's class.
        let refused = thread_on(&st, 1, at, &ThreadAsk { designation: Some("M6"), class: Some("6H"), ..ask() }).err().map(|e| e.to_string());
        let refused = refused.unwrap_or_default();
        assert!(refused.contains("`M6` on a shaft takes class") && refused.contains("not 6H"), "{refused}");
    }

    /// The radius about the z axis at height `z` along the ray at `angle`, from point
    /// classification: of the void going out from the axis through a hole (the first material),
    /// of the material going out through a shaft (the first air).
    fn edge_radius(body: &Body, z: f64, angle: f64, shaft: bool) -> f64 {
        let (cos, sin) = (angle.det_cos(), angle.det_sin());
        let inside = |r: f64| matches!(body.classify_point(Vec3::new(r * cos, r * sin, z)), Ok(solidcraft_kernel::PointClass::Inside));
        let step = 0.05;
        let mut hi = if shaft { 0.5 } else { 2.0 };
        while hi < 9.0 && inside(hi) == shaft {
            hi += step;
        }
        let mut lo = hi - step;
        for _ in 0..14 {
            let mid = 0.5 * (lo + hi);
            if inside(mid) == shaft {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        hi
    }

    fn void_radius(body: &Body, z: f64, angle: f64) -> f64 {
        edge_radius(body, z, angle, false)
    }

    fn solid_radius(body: &Body, z: f64, angle: f64) -> f64 {
        edge_radius(body, z, angle, true)
    }

    /// A box `length` long (its end at x = `length` - 10), 20 mm wide, 12 mm high (top at z = 12)
    /// with a 5 mm hole along z at the origin whose wall is continued up by `profile`, the
    /// points (radius, z) of its section from the wall's top to z = 13.
    fn holed_block(profile: &[(f64, f64)], length: f64) -> ModelState {
        let block = kernel::box_solid(Vec3::new(-10.0, -10.0, 0.0), Vec3::new(length - 10.0, 10.0, 12.0)).unwrap();
        let mut pts = vec![Vec2::new(0.0, -1.0), Vec2::new(2.5, -1.0)];
        pts.extend(profile.iter().map(|&(r, z)| Vec2::new(r, z)));
        pts.push(Vec2::new(0.0, 13.0));
        let tool = turned(&pts);
        let mut st = ModelState::default();
        st.bodies.push(ModelBody::new("Part".into(), kernel::boolean(&block, &tool, BoolOp::Cut).unwrap().unwrap(), 1));
        st
    }

    /// A shaft of 5 mm radius from z = 0 whose side is continued up by `profile`, the points
    /// (radius, z) of its section, the last on its top.
    fn shaft_with_end(profile: &[(f64, f64)]) -> ModelState {
        let mut pts = vec![Vec2::new(0.0, 0.0), Vec2::new(5.0, 0.0)];
        pts.extend(profile.iter().map(|&(r, z)| Vec2::new(r, z)));
        pts.push(Vec2::new(0.0, profile.last().map_or(1.0, |p| p.1)));
        let mut st = ModelState::default();
        st.bodies.push(ModelBody::new("Part".into(), turned(&pts), 1));
        st
    }

    /// The solid of revolution of the section `pts` (radius, z) about the z axis.
    fn turned(pts: &[Vec2]) -> Body {
        let plane = Plane { origin: Vec3::new(0.0, 0.0, 0.0), x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
        let region = Region2 { outer: cad_values::Loop2::polygon(pts), holes: Vec::new() };
        kernel::revolve(&plane, &[region], Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), std::f64::consts::TAU).unwrap().pop().unwrap()
    }

    /// How a thread is cut in these tests.
    #[derive(Clone, Copy)]
    struct Cut {
        designation: &'static str,
        tip: ThreadTip,
        modelled: bool,
        cone_tip: bool,
        angle: Option<f64>,
        depth: f64,
        from: Option<Vec3>,
    }

    impl Cut {
        /// A cosmetic M6 thread, 1 mm deep chamfers at both ends of the current design.
        fn cosmetic() -> Cut {
            Cut { designation: "M6", tip: ThreadTip::Both, modelled: false, cone_tip: true, angle: None, depth: 1.0, from: None }
        }

        fn from(self, at: Vec3) -> Cut {
            Cut { from: Some(at), ..self }
        }

        fn designation(self, designation: &'static str) -> Cut {
            Cut { designation, ..self }
        }

        fn modelled(self) -> Cut {
            Cut { modelled: true, ..self }
        }

        fn without_tips(self) -> Cut {
            Cut { tip: ThreadTip::None, ..self }
        }

        fn legacy(self) -> Cut {
            Cut { cone_tip: false, ..self }
        }

        fn angle(self, degrees: f64) -> Cut {
            Cut { angle: Some(degrees.to_radians()), ..self }
        }

        fn depth(self, depth: f64) -> Cut {
            Cut { depth, ..self }
        }

        /// `st` threaded on its cylindrical face at `at`; the body and the feature's note.
        fn on(self, mut st: ModelState, at: Vec3, hole: bool) -> (Body, Option<String>) {
            let ask = ThreadAsk {
                designation: Some(self.designation),
                tapped: self.modelled && hole,
                modeled: self.modelled,
                chamfered: self.tip != ThreadTip::None,
                from: self.from,
                ..ask()
            };
            let on = thread_on(&st, 1, at, &ask).unwrap();
            let tip = (self.tip, self.angle, Some(self.depth));
            let note = if self.modelled {
                cut_with_flanks(&mut st, on, tip, true, self.cone_tip).unwrap()
            } else if self.tip != ThreadTip::None {
                cut_tip(&mut st, &on, tip, self.cone_tip).unwrap()
            } else {
                None
            };
            (st.bodies[0].body.clone(), note)
        }
    }

    const ANGLES: [f64; 3] = [0.0, 1.0, 3.5];

    /// The minor radius a hole's countersink opens from.
    fn minor_of(designation: &str) -> f64 {
        let major = if designation == "M5" { 5.0 } else { 6.0 };
        internal_minor_r(&crate::thread_forms::groove(designation, true).unwrap(), major, major)
    }

    /// The countersink 90 degrees across to `rim` at the top face (z = 12).
    fn countersink(rim: f64) -> Vec<(f64, f64)> {
        vec![(2.5, 12.0 - (rim - 2.5)), (rim, 12.0), (rim + 1.0, 13.0)]
    }

    /// A thread's chamfered end on a hole already opened by a countersink adds no second cone
    /// inside it (#33713): the countersink is the entry, so the profile runs from it into the
    /// thread, as with no chamfer at all. Cosmetic, the radius is the countersink's closed form
    /// (5 - depth, then the bore's 2.5) at every depth; modelled, the same as the thread cut
    /// without chamfered ends.
    #[test]
    fn a_chamfered_end_adds_no_cone_inside_the_holes_countersink() {
        let at = Vec3::new(2.5, 0.0, 5.0);
        let csk = || holed_block(&countersink(5.0), 20.0);
        let plain = csk().bodies[0].body.clone();
        let (cosmetic, note) = Cut::cosmetic().on(csk(), at, true);
        assert!(note.is_none(), "{note:?}");
        for depth in [0.5, 2.0, 2.4, 2.55, 2.8, 3.1, 6.0] {
            let want = (5.0_f64 - depth).max(2.5);
            for angle in ANGLES {
                let got = void_radius(&cosmetic, 12.0 - depth, angle);
                assert!((got - want).abs() < 2e-3, "cosmetic, depth {depth}: radius {got}, the countersink alone {want}");
                assert!((void_radius(&plain, 12.0 - depth, angle) - want).abs() < 2e-3);
            }
        }
        let (with, _) = Cut::cosmetic().modelled().on(csk(), at, true);
        let (without, _) = Cut::cosmetic().modelled().without_tips().on(csk(), at, true);
        for depth in [1.0, 2.4, 2.55, 2.8, 3.5] {
            for angle in ANGLES {
                let (got, base) = (void_radius(&with, 12.0 - depth, angle), void_radius(&without, 12.0 - depth, angle));
                assert!((got - base).abs() < 2e-3, "modelled, depth {depth}, angle {angle}: radius {got}, without chamfered ends {base}");
            }
        }
    }

    /// The reversed end: a hole opened by a countersink at the bottom face (z = 0) takes the same
    /// rule, the thread's chamfer there measured from the cone's outer rim, cosmetic and modelled.
    #[test]
    fn a_chamfered_end_adds_no_cone_inside_a_countersink_at_the_start_of_the_axis() {
        let block = kernel::box_solid(Vec3::new(-10.0, -10.0, 0.0), Vec3::new(10.0, 10.0, 12.0)).unwrap();
        let pts = [Vec2::new(0.0, -1.0), Vec2::new(6.0, -1.0), Vec2::new(2.5, 2.5), Vec2::new(2.5, 13.0), Vec2::new(0.0, 13.0)];
        let start = || {
            let mut st = ModelState::default();
            st.bodies.push(ModelBody::new("Part".into(), kernel::boolean(&block, &turned(&pts), BoolOp::Cut).unwrap().unwrap(), 1));
            st
        };
        let at = Vec3::new(2.5, 0.0, 5.0);
        let (cosmetic, note) = Cut::cosmetic().designation("M5").on(start(), at, true);
        assert!(note.is_none(), "{note:?}");
        let (with, _) = Cut::cosmetic().designation("M5").modelled().on(start(), at, true);
        let (without, _) = Cut::cosmetic().designation("M5").modelled().without_tips().on(start(), at, true);
        for depth in [0.5, 2.0, 2.4, 2.55, 2.8, 3.1] {
            let want = (5.0_f64 - depth).max(2.5);
            for angle in ANGLES {
                let got = void_radius(&cosmetic, depth, angle);
                assert!((got - want).abs() < 2e-3, "cosmetic, depth {depth}: radius {got}, the countersink alone {want}");
                let (got, base) = (void_radius(&with, depth, angle), void_radius(&without, depth, angle));
                assert!((got - base).abs() < 2e-3, "modelled, depth {depth}, angle {angle}: radius {got}, without chamfered ends {base}");
            }
        }
    }

    /// A thread whose end is not the face's own end (a taper thread started from the countersunk
    /// face's top edge, z = 20, while the bore's face ends at the cone's lower rim, z = 18) asks
    /// for the cone at the face's end: the thread's end plane there is not where the rim is, and
    /// a chamfered end adds no second cone inside the countersink, cosmetic and modelled.
    #[test]
    fn a_thread_started_outside_the_faces_own_end_still_finds_its_countersink() {
        let block = kernel::box_solid(Vec3::new(-20.0, -20.0, 0.0), Vec3::new(20.0, 20.0, 20.0)).unwrap();
        let pts = [Vec2::new(0.0, -1.0), Vec2::new(9.0, -1.0), Vec2::new(9.0, 18.0), Vec2::new(12.0, 21.0), Vec2::new(0.0, 21.0)];
        let start = || {
            let mut st = ModelState::default();
            st.bodies.push(ModelBody::new("Part".into(), kernel::boolean(&block, &turned(&pts), BoolOp::Cut).unwrap().unwrap(), 1));
            st
        };
        let (at, from) = (Vec3::new(9.0, 0.0, 10.0), Vec3::new(9.0, 0.0, 20.0));
        for modelled in [false, true] {
            let cut = |c: Cut| {
                let c = c.designation("1/2-14 NPT").depth(1.5).from(from);
                (if modelled { c.modelled() } else { c }).on(start(), at, true).0
            };
            let (with, without) = (cut(Cut::cosmetic()), cut(Cut::cosmetic().without_tips()));
            for depth in [0.5, 1.5, 1.9] {
                for angle in ANGLES {
                    let (got, base) = (void_radius(&with, 20.0 - depth, angle), void_radius(&without, 20.0 - depth, angle));
                    assert!(
                        (got - base).abs() < 2e-3,
                        "modelled {modelled}, depth {depth}, angle {angle}: radius {got}, without chamfered ends {base}"
                    );
                }
            }
        }
    }

    /// A countersink cut by a cone primitive (its rim left in pieces a few 1e-5 mm off their
    /// circle by the boolean, not a revolved void's exact one) is found all the same, at either
    /// end of the axis: the chamfered end adds no cone inside it, cosmetic and modelled.
    #[test]
    fn a_countersink_cut_by_a_cone_primitive_is_found_with_its_rim_in_pieces() {
        let block = kernel::box_solid(Vec3::new(-10.0, -10.0, 0.0), Vec3::new(10.0, 10.0, 12.0)).unwrap();
        let bore = kernel::cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 2.5, 14.0).unwrap();
        let drilled = kernel::boolean(&block, &bore, BoolOp::Cut).unwrap().unwrap();
        let cone = super::super::more::cone(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 6.0, 0.0, 6.0).unwrap();
        let body = kernel::boolean(&drilled, &cone.body, BoolOp::Cut).unwrap().unwrap();
        let start = || {
            let mut st = ModelState::default();
            st.bodies.push(ModelBody::new("Part".into(), body.clone(), 1));
            st
        };
        let at = Vec3::new(2.5, 0.0, 6.0);
        let (cosmetic, note) = Cut::cosmetic().designation("M5").on(start(), at, true);
        assert!(note.is_none(), "{note:?}");
        let (with, _) = Cut::cosmetic().designation("M5").modelled().on(start(), at, true);
        let (without, _) = Cut::cosmetic().designation("M5").modelled().without_tips().on(start(), at, true);
        for depth in [0.5, 2.0, 2.4, 2.55, 2.8, 3.1] {
            let want = (5.0_f64 - depth).max(2.5);
            for angle in ANGLES {
                let got = void_radius(&cosmetic, depth, angle);
                assert!((got - want).abs() < 2e-3, "cosmetic, depth {depth}: radius {got}, the countersink alone {want}");
                let (got, base) = (void_radius(&with, depth, angle), void_radius(&without, depth, angle));
                assert!((got - base).abs() < 2e-3, "modelled, depth {depth}, angle {angle}: radius {got}, without chamfered ends {base}");
            }
        }
    }

    /// An existing cone that is only a small edge break (a 5.4 or 5.6 mm countersink on the hole,
    /// a 0.2 mm chamfer on the shaft) does not swallow the chamfer asked for: the chamfer is
    /// measured from the edge break's outer rim, so the requested size is what results, the
    /// foot of 1 mm depth on the end face. On a bar 4000 mm long as on a short block. A cone that
    /// is wider than the chamfer (a 3 mm chamfer on the shaft) is left as it is.
    #[test]
    fn an_edge_break_does_not_swallow_the_requested_chamfer() {
        let at = Vec3::new(2.5, 0.0, 5.0);
        let foot = minor_of("M5") + 1.0;
        for (length, rim) in [(20.0, 2.7), (20.0, 2.8), (4000.0, 2.8)] {
            let (body, note) = Cut::cosmetic().designation("M5").on(holed_block(&countersink(rim), length), at, true);
            assert!(note.is_none(), "{note:?}");
            for depth in [0.1, 0.25, 0.5, 0.6, 1.0, 3.0] {
                let want = (foot - depth).max(2.5);
                let got = void_radius(&body, 12.0 - depth, 0.0);
                assert!((got - want).abs() < 3e-3, "{length} mm bar, rim {rim}: radius {got} at depth {depth}, the requested chamfer {want}");
            }
        }
        let shaft_at = Vec3::new(5.0, 0.0, 10.0);
        let (body, note) = Cut::cosmetic().designation("M10").on(shaft_with_end(&[(5.0, 19.8), (4.8, 20.0)]), shaft_at, false);
        assert!(note.is_none(), "{note:?}");
        for (z, want) in [(19.95, 4.05), (19.7, 4.3), (19.5, 4.5), (19.2, 4.8), (18.5, 5.0)] {
            let got = solid_radius(&body, z, 0.0);
            assert!((got - want).abs() < 3e-3, "shaft with a 0.2 mm chamfer: radius {got} at z {z}, the requested chamfer {want}");
        }
        let (body, note) = Cut::cosmetic().designation("M10").on(shaft_with_end(&[(5.0, 18.5), (3.5, 20.0)]), shaft_at, false);
        assert!(note.is_none(), "{note:?}");
        for z in [19.9, 19.5, 19.0, 18.7] {
            let got = solid_radius(&body, z, 0.0);
            assert!((got - (3.5 + (20.0 - z))).abs() < 3e-3, "shaft with a 1.5 mm chamfer: radius {got} at z {z}, as it was made");
        }
    }

    /// Two cones of different angles open out of one plane, and the profile is the wider of them
    /// at each depth, never stepping: the thread's chamfer at 30 degrees to the axis crosses the
    /// countersink's 45 degrees, at 60 it stays inside it.
    #[test]
    fn a_chamfer_and_a_countersink_of_different_angles_make_the_wider_profile() {
        let at = Vec3::new(2.5, 0.0, 5.0);
        let foot = minor_of("M5") + 1.5;
        for degrees in [30.0_f64, 60.0] {
            let slope = degrees.to_radians().det_tan();
            let (body, note) =
                Cut::cosmetic().designation("M5").angle(degrees).depth(1.5).on(holed_block(&[(2.5, 10.5), (4.0, 12.0), (5.0, 13.0)], 20.0), at, true);
            assert!(note.is_none(), "{note:?}");
            let mut last = f64::INFINITY;
            for i in 1..=24 {
                let depth = 0.1 * f64::from(i);
                let want = (4.0_f64 - depth).max(foot - slope * depth).max(2.5);
                let got = void_radius(&body, 12.0 - depth, 0.0);
                assert!((got - want).abs() < 3e-3, "{degrees} degrees: radius {got} at depth {depth}, the wider of the two {want}");
                assert!(got <= last + 1e-3, "{degrees} degrees: the radius grows at depth {depth}: {got} after {last}");
                last = got;
            }
        }
    }

    /// Where the part goes on past the cone's outer rim, the chamfer cannot be measured from it
    /// without a new ledge or a notch in the next wall: the cone stays the entry, nothing is cut,
    /// and the feature says so. A shaft with a pilot, a bore opened to a wider cylinder and a
    /// two-stage countersink; and a flat shoulder too narrow for the chamfer's foot. A shoulder it
    /// fits on takes the chamfer from the shoulder's plane. (A shaft's pilot past the cone leaves
    /// the end closed: no chamfer there, as before.)
    #[test]
    fn a_cone_the_part_goes_on_past_stays_the_entry_and_a_shoulder_that_fits_takes_the_chamfer() {
        let at = Vec3::new(2.5, 0.0, 5.0);
        let says = |note: &Option<String>| note.as_deref().is_some_and(|n| n.contains("already opens into a cone"));
        let (kept, note) =
            Cut::cosmetic().designation("M10").on(shaft_with_end(&[(5.0, 19.0), (4.5, 19.5), (4.5, 22.0)]), Vec3::new(5.0, 0.0, 10.0), false);
        let (bare, _) = Cut::cosmetic().designation("M10").without_tips().on(
            shaft_with_end(&[(5.0, 19.0), (4.5, 19.5), (4.5, 22.0)]),
            Vec3::new(5.0, 0.0, 10.0),
            false,
        );
        // the pilot's material past the cone leaves that end closed, not free: no chamfer there
        assert!(note.is_none(), "{note:?}");
        for z in [19.1, 19.3, 19.45, 19.7, 21.0] {
            assert!((solid_radius(&kept, z, 0.0) - solid_radius(&bare, z, 0.0)).abs() < 2e-3, "pilot at z {z}");
        }
        let cases: [(&str, Vec<(f64, f64)>, Vec<f64>); 3] = [
            ("a bore opened to a wider cylinder", vec![(2.5, 9.8), (2.7, 10.0), (2.7, 13.0)], vec![9.85, 9.95, 10.5]),
            ("a two-stage countersink", vec![(2.5, 9.5), (3.0, 10.5), (5.0, 12.0), (6.0, 13.0)], vec![9.6, 10.0, 10.4, 11.0]),
            ("a shoulder too narrow", vec![(2.5, 8.5), (2.8, 8.8), (3.1, 8.8), (3.1, 13.0)], vec![8.6, 8.75, 9.0]),
        ];
        for (what, profile, heights) in cases {
            let (kept, note) = Cut::cosmetic().designation("M5").on(holed_block(&profile, 20.0), at, true);
            let (bare, _) = Cut::cosmetic().designation("M5").without_tips().on(holed_block(&profile, 20.0), at, true);
            assert!(says(&note), "{what}: {note:?}");
            for z in &heights {
                assert!((void_radius(&kept, *z, 0.0) - void_radius(&bare, *z, 0.0)).abs() < 2e-3, "{what}: radius differs at z {z}");
            }
        }
        // a shoulder (the counterbore's floor at z = 8.8, out to 4.5) the foot fits on
        let foot = minor_of("M5") + 1.0;
        let (body, note) = Cut::cosmetic().designation("M5").on(holed_block(&[(2.5, 8.5), (2.8, 8.8), (4.5, 8.8), (4.5, 13.0)], 20.0), at, true);
        assert!(note.is_none(), "{note:?}");
        for below in [0.05, 0.3, 0.5, 0.7] {
            let want = (foot - below).max(2.5);
            let got = void_radius(&body, 8.8 - below, 0.0);
            assert!((got - want).abs() < 3e-3, "shoulder: radius {got} at {below} mm below it, the chamfer from its plane {want}");
        }
        assert!((void_radius(&body, 9.5, 0.0) - 4.5).abs() < 2e-3);
    }

    /// A thread saved without `cone_tip` cuts its ends as it always did, countersink or not: its
    /// ring stays (the step the countersink's own bore leaves), and its faces and names with it.
    #[test]
    fn a_thread_of_an_older_design_cuts_its_end_ring_as_before_on_a_countersunk_hole() {
        let at = Vec3::new(2.5, 0.0, 5.0);
        let (body, note) = Cut::cosmetic().legacy().on(holed_block(&countersink(5.0), 20.0), at, true);
        assert!(note.is_none(), "{note:?}");
        // 0.05 mm below the countersink's end, the chamfer's cone from its foot there
        let want = minor_of("M6") + 1.0 - 0.05;
        let got = void_radius(&body, 9.5 - 0.05, 0.0);
        assert!((got - want).abs() < 3e-3, "legacy ring: radius {got}, the old ring {want}");
    }

    /// Controls: a plain hole keeps its entry chamfer, and so does a hole with a counterbore (a
    /// flat shoulder, no cone to run out into), the chamfer on the shoulder.
    #[test]
    fn a_chamfered_end_keeps_its_cone_on_a_plain_hole_and_a_counterbore() {
        let at = Vec3::new(2.5, 0.0, 5.0);
        for modelled in [false, true] {
            let cut = if modelled { Cut::cosmetic().modelled() } else { Cut::cosmetic() };
            let (plain, _) = cut.on(holed_block(&[(2.5, 13.0)], 20.0), at, true);
            let (bare, _) = cut.without_tips().on(holed_block(&[(2.5, 13.0)], 20.0), at, true);
            let (counterbored, _) = cut.on(holed_block(&[(2.5, 10.0), (4.5, 10.0), (4.5, 13.0)], 20.0), at, true);
            for angle in ANGLES {
                // The cone opens to the minor radius plus the 1 mm depth at the face, 45 degrees.
                let (cone, wall) = (void_radius(&plain, 11.95, angle), void_radius(&bare, 11.95, angle));
                assert!(
                    cone > wall + 0.3 && (3.3..3.5).contains(&cone),
                    "modelled {modelled}: plain hole {cone} mm at 0.05 mm depth, {wall} without"
                );
                let shoulder = void_radius(&counterbored, 9.95, angle);
                assert!((3.3..3.5).contains(&shoulder), "modelled {modelled}: counterbore's shoulder {shoulder} mm at 0.05 mm below it");
                assert!((void_radius(&counterbored, 10.5, angle) - 4.5).abs() < 2e-3);
            }
        }
    }

    /// A hole's countersink opens from the internal thread's minor diameter, its groove's crest
    /// ([`internal_minor_r`]). For M10 that is also the root less the thread's depth; for a Tr20x4
    /// nut it is not: its root lies the crest clearance ac = 0.25 mm (ISO 2904, a 4 mm pitch) past
    /// the nominal major, D4 = 20.5 mm, so the minor is D1 = d - P = 16 mm, where the root less the
    /// depth (10.25 - 2.25 = 7.75 mm) would be a quarter of a millimetre inside the bore. Along a
    /// taper the minor follows the major.
    #[test]
    fn a_holes_countersink_opens_from_its_minor_diameter() {
        for (designation, d1) in [("M10", 10.0 - 5.0 * 3f64.sqrt() / 8.0 * 1.5), ("Tr20x4", 16.0)] {
            let groove = crate::thread_forms::groove(designation, true).unwrap();
            let major = if designation == "M10" { 10.0 } else { 20.0 };
            let minor = internal_minor_r(&groove, major, major);
            assert!((2.0 * minor - d1).abs() < 1e-6, "{designation}: the countersink opens at {} mm, D1 is {d1} mm", 2.0 * minor);
            assert!((internal_minor_r(&groove, major, major - 1.0) - (minor - 0.5)).abs() < 1e-12, "{designation}");
        }
        let tr = crate::thread_forms::groove("Tr20x4", true).unwrap();
        assert!((tr.root_r - 10.25).abs() < 1e-6 && (10.0 - (tr.root_r - tr.crest_r) - 7.75).abs() < 1e-6, "{tr:?}");
    }

    /// A default-length thread spans coaxial pieces of one bore split by a cross hole (#23507),
    /// but must stop before solid material instead of reaching a separate coaxial hole of the same
    /// diameter (#29561) or jumping across a narrower coaxial pilot bore or an external collar.
    #[test]
    fn default_thread_length_stops_at_solid_between_coaxial_holes() {
        let z = Vec3::new(0.0, 0.0, 1.0);
        let y = Vec3::new(0.0, 1.0, 0.0);
        let z_span = |on: &ThreadOn| {
            let a = (on.info.axis_point + on.info.axis * on.info.start).z;
            let b = (on.info.axis_point + on.info.axis * on.info.end).z;
            (a.min(b), a.max(b))
        };
        let cosmetic_m8 = ThreadAsk { designation: Some("M8x1.25"), modeled: false, ..ask() };

        // 1. Exact repro from #29561: 60 x 60 x 80 mm box with blind Ø8 holes from top (15 mm)
        //    and bottom (20 mm) on the same axis. Each thread must stay in its own bore.
        let box_body = kernel::box_solid(Vec3::new(-30.0, -30.0, 0.0), Vec3::new(30.0, 30.0, 80.0)).unwrap();
        let top_hole = kernel::cylinder(Vec3::new(0.0, 0.0, 65.0), z, 4.0, 20.0).unwrap();
        let bot_hole = kernel::cylinder(Vec3::new(0.0, 0.0, -5.0), z, 4.0, 25.0).unwrap();
        let part = kernel::boolean(&box_body, &top_hole, BoolOp::Cut).unwrap().unwrap();
        let part = kernel::boolean(&part, &bot_hole, BoolOp::Cut).unwrap().unwrap();
        let mut st = ModelState::default();
        st.bodies.push(ModelBody::new("Part".into(), part.clone(), 1));
        let bot_on = thread_on(&st, 2, Vec3::new(4.0, 0.0, 10.0), &cosmetic_m8).unwrap();
        let (lo, hi) = z_span(&bot_on);
        assert!(lo.abs() < 1e-6 && (hi - 20.0).abs() < 1e-6, "bottom bore should span 0..20, got {lo}..{hi}");
        let top_on = thread_on(&st, 3, Vec3::new(4.0, 0.0, 72.0), &cosmetic_m8).unwrap();
        let (lo, hi) = z_span(&top_on);
        assert!((lo - 65.0).abs() < 1e-6 && (hi - 80.0).abs() < 1e-6, "top bore should span 65..80, got {lo}..{hi}");

        // 2. Two coaxial Ø8 holes joined by a narrower Ø4 pilot bore: solid shoulder in r in [2, 4]
        //    must still keep each Ø8 thread in its own bore.
        let pilot = kernel::cylinder(Vec3::new(0.0, 0.0, -1.0), z, 2.0, 82.0).unwrap();
        let with_pilot = kernel::boolean(&part, &pilot, BoolOp::Cut).unwrap().unwrap();
        let mut st_pilot = ModelState::default();
        st_pilot.bodies.push(ModelBody::new("Part".into(), with_pilot, 1));
        let pilot_on = thread_on(&st_pilot, 2, Vec3::new(4.0, 0.0, 10.0), &cosmetic_m8).unwrap();
        let (lo, hi) = z_span(&pilot_on);
        assert!(lo.abs() < 1e-6 && (hi - 20.0).abs() < 1e-6, "stepped pilot bore must not bridge, got {lo}..{hi}");

        // 3. Bottom bore (0..30) split by a Ø10 cross hole at z = 15, plus a separate top blind
        //    hole (65..80): thread on z = 5 must span 0..30 across its cross hole, yet stop before
        //    the solid wall at z = 30..65.
        let deep_bot = kernel::cylinder(Vec3::new(0.0, 0.0, -5.0), z, 4.0, 35.0).unwrap();
        let cross = kernel::cylinder(Vec3::new(0.0, -35.0, 15.0), y, 5.0, 70.0).unwrap();
        let split_part = kernel::boolean(&box_body, &top_hole, BoolOp::Cut).unwrap().unwrap();
        let split_part = kernel::boolean(&split_part, &deep_bot, BoolOp::Cut).unwrap().unwrap();
        let split_part = kernel::boolean(&split_part, &cross, BoolOp::Cut).unwrap().unwrap();
        let mut st_split = ModelState::default();
        st_split.bodies.push(ModelBody::new("Part".into(), split_part, 1));
        let split_on = thread_on(&st_split, 2, Vec3::new(4.0, 0.0, 5.0), &cosmetic_m8).unwrap();
        let (lo, hi) = z_span(&split_on);
        assert!(lo.abs() < 1e-6 && (hi - 30.0).abs() < 1e-6, "split bore should span 0..30 only, got {lo}..{hi}");

        // 4. External shafts: two coaxial Ø8 shafts separated by a Ø20 collar must not bridge,
        //    whereas one Ø8 shaft split by a narrower Ø6 relief groove spans the full shaft.
        let shaft = kernel::cylinder(Vec3::new(0.0, 0.0, 0.0), z, 4.0, 40.0).unwrap();
        let collar = kernel::cylinder(Vec3::new(0.0, 0.0, 15.0), z, 10.0, 10.0).unwrap();
        let collared = kernel::boolean(&shaft, &collar, BoolOp::Union).unwrap().unwrap();
        let mut st_collar = ModelState::default();
        st_collar.bodies.push(ModelBody::new("Shaft".into(), collared, 1));
        let collar_on = thread_on(&st_collar, 2, Vec3::new(4.0, 0.0, 7.0), &cosmetic_m8).unwrap();
        let (lo, hi) = z_span(&collar_on);
        assert!(lo.abs() < 1e-6 && (hi - 15.0).abs() < 1e-6, "shaft thread must stop at collar, got {lo}..{hi}");

        let outer_cut = kernel::cylinder(Vec3::new(0.0, 0.0, 14.0), z, 6.0, 4.0).unwrap();
        let inner_keep = kernel::cylinder(Vec3::new(0.0, 0.0, 13.0), z, 3.0, 6.0).unwrap();
        let groove = kernel::boolean(&outer_cut, &inner_keep, BoolOp::Cut).unwrap().unwrap();
        let grooved = kernel::boolean(&shaft, &groove, BoolOp::Cut).unwrap().unwrap();
        let mut st_groove = ModelState::default();
        st_groove.bodies.push(ModelBody::new("Shaft".into(), grooved, 1));
        let groove_on = thread_on(&st_groove, 2, Vec3::new(4.0, 0.0, 7.0), &cosmetic_m8).unwrap();
        let (lo, hi) = z_span(&groove_on);
        assert!(lo.abs() < 1e-6 && (hi - 40.0).abs() < 1e-6, "grooved shaft should span 0..40, got {lo}..{hi}");

        // 5. Two separate coaxial studs on a C-frame facing across empty air must not bridge.
        let spine = kernel::box_solid(Vec3::new(10.0, -6.0, -4.0), Vec3::new(20.0, 6.0, 44.0)).unwrap();
        let bot_arm = kernel::box_solid(Vec3::new(-6.0, -6.0, -4.0), Vec3::new(10.0, 6.0, 0.0)).unwrap();
        let top_arm = kernel::box_solid(Vec3::new(-6.0, -6.0, 40.0), Vec3::new(10.0, 6.0, 44.0)).unwrap();
        let bot_stud = kernel::cylinder(Vec3::new(0.0, 0.0, 0.0), z, 4.0, 12.0).unwrap();
        let top_stud = kernel::cylinder(Vec3::new(0.0, 0.0, 28.0), z, 4.0, 12.0).unwrap();
        let frame = kernel::boolean(&spine, &bot_arm, BoolOp::Union).unwrap().unwrap();
        let frame = kernel::boolean(&frame, &top_arm, BoolOp::Union).unwrap().unwrap();
        let frame = kernel::boolean(&frame, &bot_stud, BoolOp::Union).unwrap().unwrap();
        let frame = kernel::boolean(&frame, &top_stud, BoolOp::Union).unwrap().unwrap();
        let mut st_frame = ModelState::default();
        st_frame.bodies.push(ModelBody::new("Frame".into(), frame, 1));
        let stud_on = thread_on(&st_frame, 2, Vec3::new(4.0, 0.0, 6.0), &cosmetic_m8).unwrap();
        let (lo, hi) = z_span(&stud_on);
        assert!(lo.abs() < 1e-6 && (hi - 12.0).abs() < 1e-6, "detached coaxial studs must not bridge across air, got {lo}..{hi}");

        // 6. Detached coaxial studs with reduced-radius tips (r = 3 at z = 12..18 and 22..28) still
        //    have an air gap at z = 18..22 and must not bridge.
        let bot_tip = kernel::cylinder(Vec3::new(0.0, 0.0, 12.0), z, 3.0, 6.0).unwrap();
        let top_tip = kernel::cylinder(Vec3::new(0.0, 0.0, 22.0), z, 3.0, 6.0).unwrap();
        let tipped = kernel::boolean(&st_frame.bodies[0].body, &bot_tip, BoolOp::Union).unwrap().unwrap();
        let tipped = kernel::boolean(&tipped, &top_tip, BoolOp::Union).unwrap().unwrap();
        let mut st_tipped = ModelState::default();
        st_tipped.bodies.push(ModelBody::new("Frame".into(), tipped, 1));
        let tipped_on = thread_on(&st_tipped, 2, Vec3::new(4.0, 0.0, 6.0), &cosmetic_m8).unwrap();
        let (lo, hi) = z_span(&tipped_on);
        assert!(lo.abs() < 1e-6 && (hi - 12.0).abs() < 1e-6, "detached studs with stepped tips must not bridge, got {lo}..{hi}");

        // 7. Thin solid web (0.005 mm, narrower than tol * 100) between two coaxial bores must
        //    still stop the thread inside its own bore.
        let low_bore = kernel::cylinder(Vec3::new(0.0, 0.0, -5.0), z, 4.0, 45.0).unwrap();
        let high_bore = kernel::cylinder(Vec3::new(0.0, 0.0, 40.005), z, 4.0, 45.0).unwrap();
        let thin_web = kernel::boolean(&box_body, &low_bore, BoolOp::Cut).unwrap().unwrap();
        let thin_web = kernel::boolean(&thin_web, &high_bore, BoolOp::Cut).unwrap().unwrap();
        let mut st_web = ModelState::default();
        st_web.bodies.push(ModelBody::new("Part".into(), thin_web, 1));
        let web_on = thread_on(&st_web, 2, Vec3::new(4.0, 0.0, 20.0), &cosmetic_m8).unwrap();
        let (lo, hi) = z_span(&web_on);
        assert!(lo.abs() < 1e-6 && (hi - 40.0).abs() < 1e-6, "0.005 mm solid web must not bridge, got {lo}..{hi}");
    }
}
