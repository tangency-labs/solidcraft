//! The [`Kernel`] value: tolerances, deterministic RNG and caches, passed explicitly to
//! operations in place of upstream's process-global context.
//!
//! Upstream: `source/SMLib/inc/SmContext.h` (`SmContext`), `SmTol.h` (`SmTol`,
//! `SmTol3d`), the tolerance defaults of `SmMath.h`, the `SmCacheMgr*` classes, and
//! `SM_API`'s `SmApiGetOrCreateContext()`.
//!
//! | Rust                                   | Upstream                                  |
//! |----------------------------------------|-------------------------------------------|
//! | [`Kernel`]                             | `SmContext`                               |
//! | [`Kernel::context`]                    | `SmContext` marks, flags and own tolerance (see [`crate::geom::context`]) |
//! | [`Tolerances::zone_tol_3d`]            | `SmContext::m_sThisZoneTol3d`, `SM_ZONE_TOL_3D` |
//! | [`Tolerances::xsect_tol_3d`]           | `SM_XSECT_TOL_3D`                         |
//! | [`Tolerances::approx_tol_3d`]          | `SM_APPROX_TOL_3D`                        |
//! | [`Tolerances::ang_tol_deg`]            | `SM_ANG_TOL_DEG`                          |
//! | [`Tolerances::tol_gap_gain`]           | `SM_TOL_GAP_GAIN`                         |
//! | [`Tolerances::model_size_estimate`]    | `SmContext::m_dThisModelSizeEstimate`, `SM_MODEL_SIZE_ESTIMATE` |
//! | [`Tolerances::large_small_size_ratio`] | `SM_LARGE_SMALL_SIZE_RATIO`               |
//! | [`Rng`], [`Kernel::seed`], [`Kernel::seeded_rng`] | C `rand()` / `srand(time(NULL))` (e.g. `SmShell.cpp`) |
//! | [`Caches`]                             | `SmCacheMgr`, `SmCacheMgrCrv/Srf/TSrf/Brep` |
//! | [`Kernel::upstream_ub_passed`], [`Kernel::note_upstream_ub`] | (none: upstream undefined behaviour the port went past) |
//! | [`CancelToken`], [`Kernel::cancel`], [`Kernel::set_cancel_token`], [`Kernel::check_cancelled`] | (none: cooperative cancellation for worker-thread jobs) |
//! | [`CancelToken::with_fuel`], [`CancelToken::out_of_fuel`] | (none: a deterministic work budget, [`SolidError::OutOfFuel`]) |
//! | [`WorkCounters`], [`Kernel::work_counters`] | the SolidCraft fork's `SmWorkCounters` (process-wide there) |
//!
//! Upstream seeds `rand()` from the clock in a few places; the port replaces that with an
//! [`Rng`] each such call makes for itself from [`KernelOptions::seed`]
//! ([`Kernel::seeded_rng`]), so a call's draws are the same whatever ran before it. Results
//! that depend on random draws therefore cannot match the C++ bit for bit; difftests of such
//! code must compare outcomes that are invariant to the draw.
//!
//! Upstream also keeps a few process-global function statics whose first use fixes
//! their value for the rest of the process. The kernel keeps no such state: a value
//! upstream fixes on first use is chosen here from the call's own input (the
//! finite-difference step of `SmFilletSolver::ComputePointValues`, `sdStaticStep`, is
//! chosen for each point), so a result never depends on the calls before it.

use core::cell::{Cell, RefCell};
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use crate::error::SolidError;
use crate::geom::context::Context;

/// Geometric tolerances in model units (upstream defaults from `SmMath.h`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tolerances {
    /// Local-neighbourhood size: points closer than this are coincident
    /// (`SM_ZONE_TOL_3D` = `1e-5`).
    pub zone_tol_3d: f64,
    /// Default gap / intersection tolerance (`SM_XSECT_TOL_3D` = `2 * zone`).
    pub xsect_tol_3d: f64,
    /// Default approximation tolerance (`SM_APPROX_TOL_3D` = `zone / 2`).
    pub approx_tol_3d: f64,
    /// Maximum angle between parallel vectors, degrees (`SM_ANG_TOL_DEG` = `0.5`).
    pub ang_tol_deg: f64,
    /// Over-size factor applied above an object's max gap (`SM_TOL_GAP_GAIN` = `1.1`).
    pub tol_gap_gain: f64,
    /// Expected model size used to pick tolerances
    /// (`SM_MODEL_SIZE_ESTIMATE` = `50.0`).
    pub model_size_estimate: f64,
    /// Ratio of largest to smallest feature size
    /// (`SM_LARGE_SMALL_SIZE_RATIO` = `1000`).
    pub large_small_size_ratio: f64,
}

impl Default for Tolerances {
    fn default() -> Self {
        let zone = 1.0e-5;
        Self {
            zone_tol_3d: zone,
            xsect_tol_3d: 2.0 * zone,
            approx_tol_3d: zone / 2.0,
            ang_tol_deg: 0.5,
            tol_gap_gain: 1.1,
            model_size_estimate: 50.0,
            large_small_size_ratio: 1000.0,
        }
    }
}

impl Tolerances {
    /// [`Tolerances::ang_tol_deg`] in radians (`SM_ANG_TOL_RAD`).
    #[must_use]
    pub fn ang_tol_rad(&self) -> f64 {
        self.ang_tol_deg * crate::math::PI / 180.0
    }
}

/// Deterministic pseudo-random generator: `SplitMix64` (Steele, Lea & Flood,
/// "Fast splittable pseudorandom number generators", OOPSLA 2014).
///
/// Chosen because it is tiny, has no dependencies, passes `BigCrush`, behaves the same
/// on every target (including wasm32) and is `Send`. It is not cryptographic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rng {
    state: u64,
}

impl Rng {
    /// Default seed used by [`KernelOptions::default`].
    pub const DEFAULT_SEED: u64 = 0x5EED_5EED_5EED_5EED;

    /// Creates a generator from a seed. Equal seeds give equal sequences.
    #[must_use]
    pub const fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    /// Next 64 random bits.
    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform `f64` in `[0, 1)` built from the top 53 bits.
    pub fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 * (1.0 / (1u64 << 53) as f64)
    }

    /// Uniform `f64` in `[-1, 1)`; the port of upstream's
    /// `2.0*((double)rand()/RAND_MAX) - 1.0` idiom.
    pub fn next_signed_unit(&mut self) -> f64 {
        2.0 * self.next_f64() - 1.0
    }
}

/// How an intersection reads a contact at which two surfaces stay within the tolerance of each
/// other around a point and part beyond it on both sides (not upstream,
/// tangency-labs/solidcraft#36480): `z = x^4` on a plane touches it along a line, and a spline
/// that lies in the plane for one span and then leaves it coincides with it over a strip. Near
/// the tolerance the two cannot always be told apart, and a boolean may build from one reading
/// and not from the other.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ContactReading {
    /// By how the gap between the surfaces grows from the point.
    #[default]
    Measured,
    /// Each such contact is a region where the surfaces coincide.
    Coincident,
    /// Each such contact is a line along which the surfaces touch.
    Touching,
    /// Contacts as [`ContactReading::Measured`], and two walls crossing at an angle a hair into
    /// each other give their patches the class of the material inside the other wall
    /// (`boolean::wall_strips`, tangency-labs/solidcraft#31835). The other readings leave such a
    /// patch to the radial sector.
    CrossedStrips,
    /// As [`ContactReading::Measured`], and a screw-swept wall that only touches a cylinder on its
    /// axis meets it along the one exact helix (`surface::procedural_sweep::cylinder_section`,
    /// tangency-labs/solidcraft#36481), where the general intersection traces hundreds of short
    /// curves. For an operation that is done again by [`ContactReading::Measured`] where its
    /// result is refused.
    Exact,
    /// As [`ContactReading::Measured`], and where an edge meets a face at two points a hair apart
    /// and a third lies between them, the third takes the place of both
    /// (tangency-labs/solidcraft#38419). The other readings join it to the nearer of the two.
    Between,
}

/// How an intersection draws the last span of a crossing curve into a node, a point where the two
/// surfaces touch and crossing curves meet (not upstream, tangency-labs/solidcraft#36869). An
/// offset joins the pieces of a branch that runs through a node by their directions there. Where
/// patches of a surface join at the node, a traced piece bends onto its branch's line in its last
/// step, and drawn without that step it can arrive tens of degrees off it: a shell may build from
/// one drawing and not from the other.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum NodeEnds {
    /// Along the direction the curve has clear of the node.
    #[default]
    Straight,
    /// As traced where drawing it straight would turn two pieces that run on into each other
    /// apart, or a third onto their line; straight elsewhere.
    Paired,
}

/// Which points near a pole of a surface a dropped curve takes for the pole (not upstream,
/// tangency-labs/solidcraft#29854). The singularity test reads a point as singular by the
/// surface's derivatives, in a band that grows with the surface: 1.5e-4 from the pole of a sphere
/// of radius 100. On the pole the drop gives the point the parameter of its curve's tangent, which
/// off the pole moves it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PoleReading {
    /// Those within reach of the pole: the drop's and the intersection's tolerance.
    #[default]
    ByDistance,
    /// All that the singularity test reads as singular, as upstream. For an operation that is done
    /// again where its result by [`PoleReading::ByDistance`] is refused.
    ByDerivatives,
}

/// The [`PoleReading`] a thread's drops use, and how often [`PoleReading::ByDistance`] took a
/// point off a pole that [`PoleReading::ByDerivatives`] puts on it. A clone counts into the same
/// record ([`ContactReadings`]).
#[derive(Clone, Debug, Default)]
pub struct PoleReadings {
    reading: PoleReading,
    beside: Arc<AtomicU64>,
}

impl PoleReadings {
    /// Readings by `reading`, with none counted yet.
    #[must_use]
    pub fn by(reading: PoleReading) -> Self {
        Self {
            reading,
            ..Self::default()
        }
    }

    /// How points near a pole are read.
    #[must_use]
    pub const fn reading(&self) -> PoleReading {
        self.reading
    }

    /// Counts a drop that took a point near a pole as off it.
    pub(crate) fn note_beside(&self) {
        self.beside.fetch_add(1, Ordering::Relaxed);
    }

    /// How many drops took a point near a pole as off it.
    #[must_use]
    pub fn beside(&self) -> u64 {
        self.beside.load(Ordering::Relaxed)
    }
}

/// What [`ContactReadings`] can have noted, each by a bit of its own. Two notes with one number do
/// not compile, nor does a number that is not a single bit ([`Note::ALL`]). Notes last as long as
/// one operation and are saved nowhere.
///
/// Changes under way have taken numbers up to `1 << 28`: a new note takes `1 << 29` or above.
#[derive(Clone, Copy, Debug)]
#[repr(u32)]
enum Note {
    /// A contact was measured as a region where the surfaces coincide.
    Coincident = 1 << 0,
    /// A contact was measured as a line along which the surfaces touch.
    Touching = 1 << 1,
    /// A contact was given its exact helix ([`ContactReading::Exact`]).
    Exact = 1 << 2,
    /// An end was drawn straight that [`NodeEnds::Paired`] leaves as traced.
    PairTurned = 1 << 3,
    /// A run two curves share was kept (#40519).
    SharedRunKept = 1 << 4,
    /// A loose end of a curve was dropped (#40519).
    LooseEndDropped = 1 << 5,
    /// A loose end of a curve was kept (#40519).
    LooseEndKept = 1 << 6,
    /// An edge was split at a vertex exactly the tolerance off it
    /// ([`ContactReadings::strict`]).
    SplitAtTolerance = 1 << 7,
    /// The two [`HookTurns`] turned an end differently.
    HookInDoubt = 1 << 8,
    /// Two walls cross at an angle a hair into each other (#36870).
    Crossed = 1 << 9,
    /// A short line leaving an edge was taken as running along it (#39060).
    ShortLine = 1 << 10,
    /// Two curves pass a near miss on either side (#39609).
    PassedBeside = 1 << 11,
    /// A near miss with a thin gap was taken as a touch (#39609).
    ThinTouched = 1 << 12,
    /// An edge was copied onto a face farther off it than the tolerance (#38386).
    CopiedOff = 1 << 13,
    /// An edge's offset was taken from another crossing (#37882).
    CrossingChanged = 1 << 14,
    /// Two crossings one vertex may stand for were each given one (#37966).
    Apart = 1 << 15,
    /// Two corners of a curve were made one (#38325).
    CornersMerged = 1 << 16,
    /// A vertex that splits an edge beside a seam was put on it (#39218).
    PutOnSeam = 1 << 17,
    /// A curve had a thin dip through a plane (#39024).
    ThinDip = 1 << 18,
    /// A step onto a near crossing of two branches was refused (#40934).
    KeptApart = 1 << 19,
    /// A step onto a near crossing of two branches was taken (#40934).
    SteppedThrough = 1 << 20,
    /// An offset's edge was kept whole ([`ContactReadings::keeping_edges_whole`], #37302).
    EdgeKeptWhole = 1 << 21,
    /// A plane and a cylinder were taken as coincident where neither of the two faces lies along
    /// the other's surface all over ([`ContactReadings::along_all_over`]).
    AlongInPart = 1 << 22,
    /// Two flat faces could be one patch ([`ContactReadings::one_patch`], #40612).
    ThinStrip = 1 << 23,
    /// A line of two faces beside an edge both bodies share was kept
    /// ([`ContactReadings::without_lines_beside`]).
    LineBeside = 1 << 24,
    /// The section of a wall turned off level was taken as the wall's own curve
    /// ([`ContactReadings::tracing_turned_walls`]).
    WallsOwnCurve = 1 << 25,
    /// A piece of a thin band was read by its proof ([`ContactReadings::by_sectors`]).
    BandPiece = 1 << 26,
    /// Two points were a little farther apart than their tolerances, or one farther off a surface
    /// than its own ([`ContactReadings::points_by_tolerance`]).
    PointPastTolerance = 1 << 27,
    /// A point between two crossings could take the place of both ([`ContactReading::Between`]).
    Between = 1 << 28,
    /// A thin strip of two flat faces lacked edges ([`ContactReadings::with_strip_edges`], #43110).
    StripEdges = 1 << 29,
}

impl Note {
    /// Every note, for the check below: a new one is listed here too.
    const ALL: [Self; 30] = [
        Self::Coincident,
        Self::Touching,
        Self::Exact,
        Self::PairTurned,
        Self::SharedRunKept,
        Self::LooseEndDropped,
        Self::LooseEndKept,
        Self::SplitAtTolerance,
        Self::HookInDoubt,
        Self::Crossed,
        Self::ShortLine,
        Self::PassedBeside,
        Self::ThinTouched,
        Self::CopiedOff,
        Self::CrossingChanged,
        Self::Apart,
        Self::CornersMerged,
        Self::PutOnSeam,
        Self::ThinDip,
        Self::KeptApart,
        Self::SteppedThrough,
        Self::EdgeKeptWhole,
        Self::AlongInPart,
        Self::ThinStrip,
        Self::LineBeside,
        Self::WallsOwnCurve,
        Self::BandPiece,
        Self::PointPastTolerance,
        Self::Between,
        Self::StripEdges,
    ];
}

const _: () = {
    let mut rest: &[Note] = &Note::ALL;
    let mut taken = 0;
    while let [note, others @ ..] = rest {
        let bit = *note as u32;
        assert!(bit.is_power_of_two(), "a note is a single bit");
        assert!(taken & bit == 0, "two notes share a bit");
        taken |= bit;
        rest = others;
    }
};

/// Whether a trace that stops just short of the boundary point it was to end on is closed onto
/// it (not upstream, tangency-labs/solidcraft#36057), and whether one was left short that could
/// be. A clone notes into the same record, so what an operation's worker threads trace is known
/// to the caller that made it.
#[derive(Clone, Debug, Default)]
pub(crate) struct TraceEnds {
    /// Such a trace is closed onto its end point; else it is left as it is, and noted.
    pub(crate) closed: bool,
    left_short: Arc<AtomicBool>,
}

impl TraceEnds {
    /// Notes that a trace was left short of the end point it could be closed onto.
    pub(crate) fn note_left_short(&self) {
        self.left_short.store(true, Ordering::Relaxed);
    }
}

/// How an intersection leaves the pieces a domain side, such as a seam, cuts the crossing of two
/// nearly touching surfaces into (not upstream, tangency-labs/solidcraft#39711): as they were
/// traced, or joined where they meet at the side. A boolean asks for the second only after the
/// first gave a result in doubt ([`Kernel::with_side_pieces`]). A clone notes into the same
/// record, as [`TraceEnds`]'s does.
#[derive(Clone, Debug, Default)]
pub(crate) struct SidePieces {
    joined: bool,
    /// Whether pieces were left as traced that would be joined; `None` where nobody asks.
    left: Option<Arc<AtomicBool>>,
    /// Points along the crossings that the surfaces last intersected are proved to have, and that
    /// could not be followed. Only the faces tell whether one runs in them.
    lost: RefCell<Vec<crate::math::Point3>>,
}

impl SidePieces {
    /// Whether anything is to be looked for: they are joined, or somebody asks.
    pub(crate) fn wanted(&self) -> bool {
        self.joined || self.left.is_some()
    }

    /// Whether they are joined.
    pub(crate) const fn are_joined(&self) -> bool {
        self.joined
    }

    /// Notes points along a crossing that could not be followed.
    pub(crate) fn lose(&self, points: Vec<crate::math::Point3>) {
        self.lost.borrow_mut().extend(points);
    }

    /// The points noted since the last call.
    pub(crate) fn take_lost(&self) -> Vec<crate::math::Point3> {
        self.lost.take()
    }

    /// Whether pieces that `differ` once joined are joined. Notes them where they are not.
    pub(crate) fn join(&self, differ: bool) -> bool {
        if let (false, true, Some(left)) = (self.joined, differ, &self.left) {
            left.store(true, Ordering::Relaxed);
        }
        self.joined
    }
}

/// Whether a trimmed offset is carried on where the hair of it left past a knot closes to a point
/// (not upstream, tangency-labs/solidcraft#40953), and whether one was left as it is that could be.
/// A clone notes into the same record, as with [`TraceEnds`].
#[derive(Clone, Debug, Default)]
pub(crate) struct ClosingHairs {
    carried_on: bool,
    left: Arc<AtomicBool>,
}

/// Which ends of a cut crossing curve an intersection turns onto its branch where the curve was
/// split at a point the two surfaces touch in, and how its UV curves follow (not upstream,
/// tangency-labs/solidcraft#30928, #40041). Some joins of a torus and a cylinder that touches it
/// need the one, and some shells whose offsets meet beside a loft's corner the other.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum HookTurns {
    /// An end whose curve moves by no more than the trace's tolerance; a UV curve whose end span
    /// is not the 3D curve's gets its end leg from the turned 3D one.
    #[default]
    ByCurve,
    /// An end whose control point moves by no more than that; every UV curve moves by the drop
    /// of the 3D control point's move.
    ByControlPoint,
}

/// Whether the end of a face pair's curve on two coincident edges, which it meets at a clear
/// angle, is a crossing that gets its own vertex (not upstream, tangency-labs/solidcraft#38274;
/// `topology::proto_topology::p3::crosses_edges_clear`). Beside a corner of an edge, on a curve
/// a few tolerances long, the crossing and the corner cannot always be told apart, and a boolean
/// may build from one reading and not from the other.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CornerEnds {
    /// By the curve's length: one that only cuts off a corner has no crossing.
    #[default]
    Measured,
    /// Each such end is a crossing.
    Crossing,
    /// No such end is a crossing.
    Corner,
}

/// The [`ContactReading`], [`NodeEnds`], [`PoleReadings`], [`HookTurns`] and [`CornerEnds`] an
/// operation's intersections use, whether a dip of a curve through a plane that is as thin as the
/// tolerance is two crossings or one contact ([`ContactReadings::taking_thin_dips`]), and what was
/// in doubt: which readings [`ContactReading::Measured`] and [`CornerEnds::Measured`] gave, whether
/// [`NodeEnds::Straight`] drew an end that [`NodeEnds::Paired`] leaves as traced, whether the two
/// [`HookTurns`] differed, and whether there was such a dip. A clone notes into the same record, so
/// what an operation's worker threads read is known to the caller that made it.
#[derive(Clone, Debug, Default)]
#[allow(clippy::struct_excessive_bools)] // independent readings, not exclusive states
pub struct ContactReadings {
    reading: ContactReading,
    /// ([`Self::crossing_short_lines`])
    short_lines: bool,
    node_ends: NodeEnds,
    poles: PoleReadings,
    thin_dips: bool,
    hook_turns: HookTurns,
    given: Arc<AtomicU32>,
    /// Whether an edge is split only at a vertex strictly within the tolerance of it
    /// ([`Self::strict`]).
    strict: bool,
    /// Where a blend's stations take a spline face's derivatives from the differences of its
    /// control points ([`DifferencedSpans`]); `None` where no blend has said so.
    differenced: Option<DifferencedSpans>,
    /// Whether one of them was on a sliver span.
    on_sliver: Arc<AtomicBool>,
    /// Whether an offset keeps its edges whole where two faces touch
    /// ([`Self::keeping_edges_whole`]).
    edges_whole: bool,
    /// Whether two flat faces that touch along a thin strip are one patch ([`Self::one_patch`]).
    one_patch: bool,
    /// Whether such a strip gets the edges it lacks ([`Self::with_strip_edges`]).
    strip_edges: bool,
    crossings: AddedCrossings,
    far_planes: FarPlanes,
    /// Whether an end beside a corner is read as a crossing ([`Self::with_corner_ends`]).
    corner_ends: CornerEnds,
    /// What [`CornerEnds::Measured`] gave ([`Self::other_corner_ends`]), apart from `given`:
    /// other readings of the corners start with none of it.
    corners_given: Arc<AtomicU8>,
    /// Whether a face was kept short of a pole ([`Self::kept_short`]).
    kept_short: KeptShort,
    /// Where a vertex beside a seam goes ([`Self::on_loose_edges`]).
    loose_edges: LooseEdges,
    /// Whether a plane and a cylinder coincide only where one of the two faces lies along the
    /// other's surface all over ([`Self::along_all_over`]).
    all_over: bool,
    /// ([`Self::points_by_tolerance`])
    by_tolerance: bool,
    grazes: Grazes,
    meetings: Meetings,
    /// ([`Self::without_lines_beside`])
    drops_lines_beside: bool,
    /// ([`Self::tracing_turned_walls`])
    traces_turned_walls: bool,
    /// Whether the pieces of a thin band are left to the radial sectors ([`Self::by_sectors`]).
    by_sectors: bool,
    /// The corner identifications of this Boolean, observed without a geometry query.
    glue_corners: GlueCorners,
}

/// The corners of one Boolean: the first try glues them as usual and only notes groups of
/// definitions. After a refusal, a later try may keep an inconsistent group separate. The
/// consistency query belongs to that later try, so it cannot spend the first try's budget or
/// populate its geometry caches. A clone shares the observations with the Boolean's workers.
#[derive(Clone, Debug, Default)]
pub struct GlueCorners {
    separate: bool,
    met: Arc<AtomicU8>,
}

impl GlueCorners {
    const GROUP: u8 = 1;
    const SEPARATE: u8 = 2;

    /// A later try, keeping only inconsistent groups with proved separate walls apart.
    #[must_use]
    pub fn separating() -> Self {
        Self {
            separate: true,
            ..Self::default()
        }
    }

    /// Whether the first try met a group worth examining after a refusal. This is not a
    /// geometric finding: only the later try asks whether its continuations are inconsistent.
    #[must_use]
    pub fn had_group(&self) -> bool {
        self.met.load(Ordering::Relaxed) & Self::GROUP != 0
    }

    /// Whether the later try kept corners with proved separate wall supports apart.
    #[must_use]
    pub fn kept_separate(&self) -> bool {
        self.met.load(Ordering::Relaxed) & Self::SEPARATE != 0
    }

    pub(crate) const fn separates(&self) -> bool {
        self.separate
    }

    pub(crate) fn note_group(&self) {
        self.met.fetch_or(Self::GROUP, Ordering::Relaxed);
    }

    pub(crate) fn note_separate(&self) {
        self.met.fetch_or(Self::SEPARATE, Ordering::Relaxed);
    }
}

impl ContactReadings {
    /// These readings, observing the corner identifications of this Boolean in `corners`.
    #[must_use]
    pub fn with_glue_corners(self, corners: GlueCorners) -> Self {
        Self {
            glue_corners: corners,
            ..self
        }
    }

    /// The corner identifications of this Boolean.
    #[must_use]
    pub const fn glue_corners(&self) -> &GlueCorners {
        &self.glue_corners
    }
}

/// Whether two parallel planes a hair apart, of faces that are far from each other, are left out of
/// the features a boolean's tolerance is to resolve (`boolean::operand_tolerances`, not upstream),
/// and whether some such pair was met. They bound no thin piece, but most operations stand at the
/// finer tolerance they give, so they count at first; an operation refused then is done again with
/// them left out, at the operands' own tolerances. A clone notes into the same record.
#[derive(Clone, Debug, Default)]
pub struct FarPlanes {
    left_out: bool,
    met: Arc<AtomicBool>,
}

impl FarPlanes {
    /// Such planes are left out.
    #[must_use]
    pub fn leaving_out() -> Self {
        Self {
            left_out: true,
            ..Self::default()
        }
    }

    /// Whether such planes are left out.
    #[must_use]
    pub const fn left_out(&self) -> bool {
        self.left_out
    }

    /// Notes that some such pair was met.
    pub fn note_met(&self) {
        self.met.store(true, Ordering::Relaxed);
    }

    /// Whether some such pair was met.
    #[must_use]
    pub fn any_met(&self) -> bool {
        self.met.load(Ordering::Relaxed)
    }
}

/// Whether an edge's two crossings of a face it grazes share a vertex wherever one vertex can hold
/// both, by how far apart the edge's angles to the face show them to be, or only where the points
/// are within half of that (not upstream, tangency-labs/solidcraft#37299 and #39190). Either can be
/// the way that builds: kept apart they can leave an edge shorter than its tolerance, and one
/// vertex for both can swallow the piece of the edge between them. So an operation that is refused
/// with them apart, and kept some apart, is done again with them shared. A clone notes into the
/// same record.
#[derive(Clone, Debug, Default)]
pub struct Grazes {
    shared: bool,
    kept_apart: Arc<AtomicBool>,
}

impl Grazes {
    /// The two crossings share a vertex wherever one can hold both.
    #[must_use]
    pub fn shared() -> Self {
        Self {
            shared: true,
            ..Self::default()
        }
    }

    /// Whether these are [`Self::shared`].
    #[must_use]
    pub const fn are_shared(&self) -> bool {
        self.shared
    }

    /// Whether two crossings that one vertex can hold are to share it; notes that they were kept
    /// apart where they are not.
    pub(crate) fn share_a_vertex(&self) -> bool {
        if !self.shared {
            self.note_kept_apart();
        }
        self.shared
    }

    /// Notes that two crossings one vertex could hold were kept apart.
    pub fn note_kept_apart(&self) {
        self.kept_apart.store(true, Ordering::Relaxed);
    }

    /// Whether two crossings one vertex could hold were kept apart.
    #[must_use]
    pub fn kept_apart(&self) -> bool {
        self.kept_apart.load(Ordering::Relaxed)
    }
}

/// Whether the march along a crossing curve goes on over a point where another branch of the
/// crossing meets its own (not upstream, tangency-labs/solidcraft#41868), or takes that point, as it
/// does by default, for a step onto the branch beside it and comes to it in ever smaller steps
/// (`TangentTracer::march`). Either can be the way that builds: the many points of the small steps
/// can bend the curve, and some shells close only with them. So a shell that is refused after some
/// march turned aside so is made again with the marches going on. A clone notes into the same
/// record.
#[derive(Clone, Debug, Default)]
pub struct Meetings {
    stepped_over: bool,
    turned_aside: Arc<AtomicBool>,
}

impl Meetings {
    /// The march goes on over such a point.
    #[must_use]
    pub fn stepped_over() -> Self {
        Self {
            stepped_over: true,
            ..Self::default()
        }
    }

    /// Whether these are [`Self::stepped_over`].
    #[must_use]
    pub const fn are_stepped_over(&self) -> bool {
        self.stepped_over
    }

    /// Notes that a march turned aside at such a point.
    pub fn note_turned_aside(&self) {
        self.turned_aside.store(true, Ordering::Relaxed);
    }

    /// Whether a march turned aside at such a point.
    #[must_use]
    pub fn turned_aside(&self) -> bool {
        self.turned_aside.load(Ordering::Relaxed)
    }
}

/// Whether an operation kept a face on a sphere short of a pole, where a sphere that takes its poles
/// in ([`crate::surface::sphere::Sphere::set_poles_in`]) grows the face up to it. That is the one
/// place such a sphere is read otherwise: an operation that never came there does the same again
/// with its poles taken in. A clone notes into the same record ([`ContactReadings`]).
#[derive(Clone, Debug, Default)]
pub struct KeptShort(Arc<AtomicBool>);

impl KeptShort {
    /// Notes that a face was kept short of a pole.
    pub fn note(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    /// Whether a face was kept short of a pole.
    #[must_use]
    pub fn any(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// Where a boolean puts the vertex that splits an edge beside a seam of the other body, when the
/// edge's own tolerance covers the seam's point (not upstream, tangency-labs/solidcraft#36678): an
/// edge read from a file can lie 0.04 beside its face; or when the seam's point is more than a tenth
/// of that tolerance away: two walls can run a hair apart. The vertex goes to the seam, off the edge;
/// a boolean may build only so, or only with the vertex on the edge. A clone notes into the same
/// record.
#[derive(Clone, Debug, Default)]
struct LooseEdges {
    /// The vertex is merged as without the seam ([`ContactReadings::on_loose_edges`]).
    kept: bool,
    /// Whether some vertex was put on the seam that would have been merged otherwise.
    left: Arc<AtomicBool>,
}

/// The crossings of a plane that a curve's solve left out and that are read from the curve's
/// control points instead (`surface::surface::plane_crossings`, not upstream,
/// tangency-labs/solidcraft#36862): whether an operation's intersections add them, and whether
/// they added any. An operation whose result is refused with them is done again without. A clone
/// notes into the same record.
#[derive(Clone, Debug, Default)]
pub struct AddedCrossings {
    left_out: bool,
    every_dip: bool,
    shallow: Shallow,
    added: Arc<AtomicBool>,
    dips: Arc<Mutex<Vec<Dip>>>,
    withheld: Arc<Mutex<Vec<Dip>>>,
    walls: Arc<AtomicBool>,
}

/// How a curve that runs close to a plane is solved against it
/// (tangency-labs/solidcraft#41551), each taking more of it than the one before.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Shallow {
    /// As before: without its lost crossings where one of them is thin, and as on the plane all
    /// along where it only touches it at places. Both are noted ([`AddedCrossings::withheld`]).
    #[default]
    Noted,
    /// With its thin crossings ([`AddedCrossings::with_thin`]).
    Crossings,
    /// With those, and with its touches in place of the whole ([`AddedCrossings::with_touches`]).
    Touches,
}

/// A place where a curve of one body that goes through a plane of the other, by a crossing that was
/// added, is farthest from that plane between two crossings: the pieces of the bodies there are to
/// lie on the side it is on ([`AddedCrossings::dips`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dip {
    /// The point of the curve.
    pub at: [f64; 3],
    /// The point halfway from there to the plane, in the gap or the material between the two: a
    /// body that lost the dip can still have `at` on an edge of its own.
    pub middle: [f64; 3],
    /// How many times the tolerance of the solve it is away from the plane.
    pub tolerances: f64,
}

impl AddedCrossings {
    /// Such crossings stay left out, as the solve left them.
    #[must_use]
    pub fn left_out() -> Self {
        Self {
            left_out: true,
            ..Self::default()
        }
    }

    /// Such crossings are added, and [`AddedCrossings::dips`] holds those of every curve solved
    /// against a plane, also where no crossing was added to it: for an answer that is not to be
    /// trusted on its check alone.
    #[must_use]
    pub fn noting_every_dip() -> Self {
        Self {
            every_dip: true,
            ..Self::default()
        }
    }

    /// Such crossings are added, thin ones too: those with the curve close to the plane on both
    /// sides, and those the solve misses even close by, which are else left out
    /// ([`AddedCrossings::withheld`]).
    #[must_use]
    pub fn with_thin() -> Self {
        Self {
            shallow: Shallow::Crossings,
            ..Self::default()
        }
    }

    /// Whether thin crossings are added too ([`AddedCrossings::with_thin`]).
    pub(crate) fn takes_thin(&self) -> bool {
        self.shallow != Shallow::Noted
    }

    /// Such crossings are added, thin ones too, and a curve that only touches a plane at places, with
    /// no whole span of it on the plane, is solved for those places. It is else taken for on the
    /// plane all along, waves between two touches too ([`AddedCrossings::withheld`]).
    #[must_use]
    pub fn with_touches() -> Self {
        Self {
            shallow: Shallow::Touches,
            ..Self::default()
        }
    }

    /// Whether a curve that only touches a plane at places is solved for those
    /// ([`AddedCrossings::with_touches`]).
    pub(crate) fn takes_touches(&self) -> bool {
        self.shallow == Shallow::Touches
    }

    /// Notes where a curve whose crossings were left out for a thin one among them, or that was
    /// taken for on the plane all along, is farthest from the plane.
    pub fn note_withheld(&self, dips: &[Dip]) {
        self.withheld
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(dips);
    }

    /// Where the curves whose crossings were left out for a thin one among them, or that were taken
    /// for on the plane all along where they only touch it at places
    /// (tangency-labs/solidcraft#41551), are farthest from the plane, between each two of their
    /// crossings: none where there is no such curve.
    #[must_use]
    pub fn withheld(&self) -> Vec<Dip> {
        self.withheld
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Whether the dips of every curve are noted ([`AddedCrossings::noting_every_dip`]).
    pub(crate) const fn notes_every_dip(&self) -> bool {
        self.every_dip
    }

    /// As these, with a record of its own.
    #[must_use]
    pub fn watched(&self) -> Self {
        Self {
            left_out: self.left_out,
            every_dip: self.every_dip,
            shallow: self.shallow,
            ..Self::default()
        }
    }

    /// Notes that some crossing was added.
    pub fn note(&self) {
        self.added.store(true, Ordering::Relaxed);
    }

    /// Whether some crossing was added.
    #[must_use]
    pub fn any(&self) -> bool {
        self.added.load(Ordering::Relaxed)
    }

    /// Notes that some crossing was added to where a wall and a plane meet, not to where a curve
    /// meets one (tangency-labs/solidcraft#38047).
    pub fn note_wall(&self) {
        self.note();
        self.walls.store(true, Ordering::Relaxed);
    }

    /// Whether some crossing was added to where a wall and a plane meet.
    #[must_use]
    pub fn of_a_wall(&self) -> bool {
        self.walls.load(Ordering::Relaxed)
    }

    /// Notes where the curves a crossing was added to are farthest from the plane.
    pub fn note_dips(&self, dips: &[Dip]) {
        self.dips
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(dips);
    }

    /// Where the curves a crossing was added to (or every curve,
    /// [`AddedCrossings::noting_every_dip`]) are farthest from the plane, between each two of their
    /// crossings.
    #[must_use]
    pub fn dips(&self) -> Vec<Dip> {
        self.dips
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl ContactReadings {
    const CROSSING: u8 = 1;
    const CORNER: u8 = 2;

    /// Readings by `reading`, with none given yet.
    #[must_use]
    pub fn by(reading: ContactReading) -> Self {
        Self {
            reading,
            ..Self::default()
        }
    }

    /// These readings, adding crossings as `crossings` says and noting them there.
    #[must_use]
    pub fn with_crossings(self, crossings: &AddedCrossings) -> Self {
        Self {
            crossings: crossings.clone(),
            ..self
        }
    }

    /// These readings, counting far planes or not as `far_planes` says and noting those met there.
    #[must_use]
    pub fn with_far_planes(self, far_planes: &FarPlanes) -> Self {
        Self {
            far_planes: far_planes.clone(),
            ..self
        }
    }

    /// What these do with parallel planes a hair apart of faces far from each other.
    #[must_use]
    pub const fn far_planes(&self) -> &FarPlanes {
        &self.far_planes
    }

    /// These readings, with an edge's two crossings of a face it grazes held as `grazes` says and
    /// noted there.
    #[must_use]
    pub fn with_grazes(self, grazes: &Grazes) -> Self {
        Self {
            grazes: grazes.clone(),
            ..self
        }
    }

    /// How an edge's two crossings of a face it grazes are held.
    pub(crate) const fn grazes(&self) -> &Grazes {
        &self.grazes
    }

    /// These readings, with the marches over points where two branches meet as `meetings` says and
    /// noted there.
    #[must_use]
    pub fn with_meetings(self, meetings: Meetings) -> Self {
        Self { meetings, ..self }
    }

    /// How the marches take points where two branches meet.
    #[must_use]
    pub const fn meetings(&self) -> &Meetings {
        &self.meetings
    }

    /// What these do with the crossings a curve's solve left out.
    #[must_use]
    pub const fn crossings(&self) -> &AddedCrossings {
        &self.crossings
    }

    /// Whether a plane's crossings that a curve's solve left out are added ([`AddedCrossings`]).
    pub(crate) const fn adds_crossings(&self) -> bool {
        !self.crossings.left_out
    }

    /// Readings with the ends at nodes drawn by `node_ends`, with none given yet.
    #[must_use]
    pub fn drawing(node_ends: NodeEnds) -> Self {
        Self {
            node_ends,
            ..Self::default()
        }
    }

    /// These readings with the points near poles read, and counted, by `poles`.
    #[must_use]
    pub fn with_poles(self, poles: PoleReadings) -> Self {
        Self { poles, ..self }
    }

    /// These readings, noting in `kept_short` the faces kept short of a pole.
    #[must_use]
    pub fn with_kept_short(self, kept_short: KeptShort) -> Self {
        Self { kept_short, ..self }
    }

    /// Where the faces kept short of a pole are noted.
    #[must_use]
    pub const fn kept_short(&self) -> &KeptShort {
        &self.kept_short
    }

    /// How points near poles are read.
    #[must_use]
    pub const fn poles(&self) -> &PoleReadings {
        &self.poles
    }

    /// How ends at nodes are drawn.
    #[must_use]
    pub const fn node_ends(&self) -> NodeEnds {
        self.node_ends
    }

    /// These readings with the ends of cut curves turned by `hook_turns`. They note into the same
    /// record.
    #[must_use]
    pub fn turning(self, hook_turns: HookTurns) -> Self {
        Self { hook_turns, ..self }
    }

    /// How the ends of cut curves are turned.
    #[must_use]
    pub const fn hook_turns(&self) -> HookTurns {
        self.hook_turns
    }

    /// Notes that the two [`HookTurns`] turn an end differently.
    pub(crate) fn note_hook_in_doubt(&self) {
        self.keep(Note::HookInDoubt);
    }

    /// Whether the two [`HookTurns`] turned some end differently, so an operation that failed
    /// with these may succeed with the other.
    #[must_use]
    pub fn hook_in_doubt(&self) -> bool {
        self.has(Note::HookInDoubt)
    }

    /// Notes that an end was drawn straight that [`NodeEnds::Paired`] leaves as traced.
    pub(crate) fn note_pair_turned(&self) {
        self.keep(Note::PairTurned);
    }

    /// These readings, with the pieces of a thin band between two walls left to the radial sectors
    /// at their edges (not upstream, tangency-labs/solidcraft#31836), and none given yet. Without
    /// this they are read by their proof (`boolean::band_pieces`), which can meet other faces that
    /// the sectors read another way.
    #[must_use]
    pub fn by_sectors(self) -> Self {
        Self {
            by_sectors: true,
            given: Arc::default(),
            ..self
        }
    }

    /// Whether the pieces of a thin band are left to the radial sectors ([`Self::by_sectors`]).
    pub(crate) const fn reads_by_sectors(&self) -> bool {
        self.by_sectors
    }

    /// Notes that a piece of a thin band was read by its proof.
    pub(crate) fn note_band_piece(&self) {
        self.keep(Note::BandPiece);
    }

    /// Whether some piece of a thin band was read by its proof, so an operation that failed with
    /// these may succeed with [`Self::by_sectors`].
    #[must_use]
    pub fn proved_a_band_piece(&self) -> bool {
        self.has(Note::BandPiece)
    }

    /// Keeps `note`.
    fn keep(&self, note: Note) {
        self.given.fetch_or(note as u32, Ordering::Relaxed);
    }

    /// Whether `note` was kept.
    fn has(&self, note: Note) -> bool {
        self.given.load(Ordering::Relaxed) & note as u32 != 0
    }

    /// These readings, with a curve's dip through a plane read as two crossings also where it is
    /// past the tolerance only over part of the way between them (not upstream,
    /// tangency-labs/solidcraft#31834), and none given yet. Without this such a dip is one contact.
    #[must_use]
    pub fn taking_thin_dips(self) -> Self {
        Self {
            thin_dips: true,
            given: Arc::default(),
            ..self
        }
    }

    /// Whether a thin dip is two crossings ([`Self::taking_thin_dips`]).
    pub(crate) const fn takes_thin_dips(&self) -> bool {
        self.thin_dips
    }

    /// Notes that a curve had a thin dip ([`Self::taking_thin_dips`]).
    pub(crate) fn note_thin_dip(&self) {
        self.keep(Note::ThinDip);
    }

    /// Whether some curve had a thin dip, so an operation that failed with these may succeed with
    /// [`Self::taking_thin_dips`].
    #[must_use]
    pub fn had_thin_dip(&self) -> bool {
        self.has(Note::ThinDip)
    }

    /// How contacts are read.
    #[must_use]
    pub const fn reading(&self) -> ContactReading {
        self.reading
    }

    /// These readings with ends beside corners read by `corner_ends`, none of those given yet.
    /// What else is in doubt is noted into the same record as before.
    #[must_use]
    pub fn with_corner_ends(&self, corner_ends: CornerEnds) -> Self {
        Self {
            corner_ends,
            corners_given: Arc::default(),
            ..self.clone()
        }
    }

    /// Whether the end of a curve measured as a crossing (`crossing`) or as a corner is one, as
    /// [`CornerEnds`] says. Notes what was measured.
    pub(crate) fn is_crossing(&self, crossing: bool) -> bool {
        match self.corner_ends {
            CornerEnds::Measured => {
                let given = if crossing {
                    Self::CROSSING
                } else {
                    Self::CORNER
                };
                self.corners_given.fetch_or(given, Ordering::Relaxed);
                crossing
            }
            CornerEnds::Crossing => true,
            CornerEnds::Corner => false,
        }
    }

    /// The readings that would have read some end otherwise than it was measured: none where no
    /// curve ended on two coincident edges at a clear angle.
    pub fn other_corner_ends(&self) -> impl Iterator<Item = CornerEnds> {
        let given = self.corners_given.load(Ordering::Relaxed);
        [
            (Self::CORNER, CornerEnds::Crossing),
            (Self::CROSSING, CornerEnds::Corner),
        ]
        .into_iter()
        .filter(move |(bit, _)| given & bit != 0)
        .map(|(_, other)| other)
    }

    /// Notes that a contact was measured as a touching line (`touching`) or a coincident region.
    pub(crate) fn note(&self, touching: bool) {
        self.keep(if touching {
            Note::Touching
        } else {
            Note::Coincident
        });
    }

    /// Notes two walls that cross at an angle a hair into each other, left unread.
    pub(crate) fn note_crossed_strips(&self) {
        self.keep(Note::Crossed);
    }

    /// Whether a screw-swept wall that only touches a cylinder is to be given its exact helix.
    pub(crate) fn takes_exact(&self) -> bool {
        self.reading == ContactReading::Exact
    }

    /// Notes that a contact was given its exact helix ([`ContactReading::Exact`]).
    pub(crate) fn note_exact(&self) {
        self.keep(Note::Exact);
    }

    /// Whether some contact was given its exact helix ([`ContactReading::Exact`]).
    #[must_use]
    pub fn gave_exact(&self) -> bool {
        self.has(Note::Exact)
    }

    /// Whether a point between two crossings takes the place of both
    /// ([`ContactReading::Between`]).
    pub(crate) fn takes_between(&self) -> bool {
        self.reading == ContactReading::Between
    }

    /// Notes that a point between two crossings could take the place of both.
    pub(crate) fn note_between(&self) {
        self.keep(Note::Between);
    }

    /// The readings that would have read some contact otherwise than it was measured: none where
    /// no contact was in doubt and no walls crossed so.
    pub fn others(&self) -> impl Iterator<Item = ContactReading> {
        [
            (Note::Touching, ContactReading::Coincident),
            (Note::Coincident, ContactReading::Touching),
            (Note::Between, ContactReading::Between),
            (Note::Crossed, ContactReading::CrossedStrips),
        ]
        .map(|(note, other)| self.has(note).then_some(other))
        .into_iter()
        .flatten()
    }

    /// Whether an end was drawn straight that [`NodeEnds::Paired`] leaves as traced, so an
    /// operation that failed with these may succeed with that drawing.
    #[must_use]
    pub fn turned_a_pair(&self) -> bool {
        self.has(Note::PairTurned)
    }
}

/// Whether an offset keeps an edge whole through a point where its two faces' offsets touch (not
/// upstream, tangency-labs/solidcraft#37302), and whether that made a difference.
impl ContactReadings {
    /// These readings with an edge kept whole there: a half of it that was traced twice is taken
    /// once, so its halves are joined, and a neighbour that crosses it more than once ends where
    /// it does. For an operation that is done again without where its result is refused. They
    /// note into the same record.
    #[must_use]
    pub fn keeping_edges_whole(self) -> Self {
        Self {
            edges_whole: true,
            ..self
        }
    }

    /// Whether edges are kept whole there ([`Self::keeping_edges_whole`]).
    #[must_use]
    pub const fn keeps_edges_whole(&self) -> bool {
        self.edges_whole
    }

    /// Notes that [`Self::keeping_edges_whole`] made a difference.
    pub fn note_edge_kept_whole(&self) {
        self.keep(Note::EdgeKeptWhole);
    }

    /// Whether it did, so an operation that failed with these may succeed without.
    #[must_use]
    pub fn kept_an_edge_whole(&self) -> bool {
        self.has(Note::EdgeKeptWhole)
    }
}

/// Whether a line no longer than twice an edge's reach that leaves the edge crosses it, though the
/// whole of it lies within that reach, and so counts as running along it (not upstream,
/// tangency-labs/solidcraft#29806), and whether there was such a line.
impl ContactReadings {
    /// These readings with such a line crossing the edge. They note into the same record.
    #[must_use]
    pub fn crossing_short_lines(&self) -> Self {
        Self {
            short_lines: true,
            ..self.clone()
        }
    }

    /// Whether such a line crosses the edge ([`Self::crossing_short_lines`]).
    #[must_use]
    pub const fn crosses_short_lines(&self) -> bool {
        self.short_lines
    }

    /// Notes that such a line was taken as running along its edge.
    pub fn note_short_line(&self) {
        self.keep(Note::ShortLine);
    }

    /// Forgets such lines, for the next operation that notes into the same record.
    pub fn forget_short_lines(&self) {
        self.given
            .fetch_and(!(Note::ShortLine as u32), Ordering::Relaxed);
    }

    /// Whether such a line was taken as running along its edge, so an operation that failed
    /// may succeed with it crossing the edge.
    #[must_use]
    pub fn had_short_line(&self) -> bool {
        self.has(Note::ShortLine)
    }
}

/// Whether a vertex of one body exactly the tolerance off an edge of the other may split that
/// edge (not upstream, tangency-labs/solidcraft#27209), and whether one did.
impl ContactReadings {
    /// These readings with an edge split only at a vertex of the other body strictly within
    /// the tolerance of it, never at one exactly the tolerance off. They note into the same
    /// record.
    #[must_use]
    pub fn strict(&self) -> Self {
        Self {
            strict: true,
            ..self.clone()
        }
    }

    /// Whether an edge is split only at a vertex strictly within the tolerance of it
    /// ([`Self::strict`]).
    #[must_use]
    pub const fn is_strict(&self) -> bool {
        self.strict
    }

    /// Notes that an edge was split at a vertex exactly the tolerance off it, which
    /// [`Self::strict`] readings would have left whole.
    pub(crate) fn note_split_at_tolerance(&self) {
        self.keep(Note::SplitAtTolerance);
    }

    /// Whether an edge was split at a vertex exactly the tolerance off it.
    #[must_use]
    pub fn split_at_tolerance(&self) -> bool {
        self.has(Note::SplitAtTolerance)
    }
}

/// Whether two flat faces that touch along a thin strip are one patch (not upstream,
/// tangency-labs/solidcraft#40612), and whether two did.
impl ContactReadings {
    /// These readings with two flat faces as one patch where they have the same edges and no point
    /// of either is farther than the intersection tolerance from the other's plane
    /// (`boolean::wall_strips::touching_strip`). Otherwise the angles at its edges give each face's
    /// side. They note into the same record.
    #[must_use]
    pub fn one_patch(&self) -> Self {
        Self {
            one_patch: true,
            ..self.clone()
        }
    }

    /// Whether two such faces are one patch ([`Self::one_patch`]). Notes that there were two, where
    /// they are not.
    pub(crate) fn takes_one_patch(&self) -> bool {
        if !self.one_patch {
            self.keep(Note::ThinStrip);
        }
        self.one_patch
    }

    /// Whether there were two such faces that [`Self::one_patch`] would have taken as one patch.
    #[must_use]
    pub fn touched_along_a_strip(&self) -> bool {
        self.has(Note::ThinStrip)
    }

    /// These readings with two flat faces along a thin strip as one patch ([`Self::one_patch`]),
    /// and with the edges of such a strip that no curve of the faces beside it gives
    /// (`boolean::topology_intersector::coincident_strip::missing_strip_edges`,
    /// tangency-labs/solidcraft#43110). They note into the same record.
    #[must_use]
    pub fn with_strip_edges(&self) -> Self {
        Self {
            strip_edges: true,
            ..self.one_patch()
        }
    }

    /// Whether a strip gets such edges ([`Self::with_strip_edges`]). Notes that one lacked them,
    /// where it does not.
    pub(crate) fn takes_strip_edges(&self) -> bool {
        if !self.strip_edges {
            self.keep(Note::StripEdges);
        }
        self.strip_edges
    }

    /// Whether there was a strip without edges that [`Self::with_strip_edges`] would have given it.
    #[must_use]
    pub fn lacked_strip_edges(&self) -> bool {
        self.has(Note::StripEdges)
    }
}

impl ContactReadings {
    /// These readings with the vertex that splits an edge beside a seam of the other body not
    /// moved to the seam in two cases: where the edge's own tolerance covers the seam's point it
    /// stays on the edge, and where that point is more than a tenth of the tolerance away it goes
    /// between the two, as it does with no seam there.
    /// They note into the same record.
    #[must_use]
    pub fn on_loose_edges(&self) -> Self {
        let mut readings = self.clone();
        readings.loose_edges.kept = true;
        readings
    }

    /// Whether such a vertex is merged as without the seam ([`Self::on_loose_edges`]); where it does not, that
    /// is noted ([`Self::left_a_loose_edge`]).
    pub(crate) fn keeps_on_loose_edge(&self) -> bool {
        if !self.loose_edges.kept {
            self.loose_edges.left.store(true, Ordering::Relaxed);
        }
        self.loose_edges.kept
    }

    /// Whether a vertex was moved to a seam that [`Self::on_loose_edges`] does not move there, so
    /// an operation that failed with these may succeed with those.
    #[must_use]
    pub fn left_a_loose_edge(&self) -> bool {
        self.loose_edges.left.load(Ordering::Relaxed)
    }
}

/// Whether the crossing of two faces that runs beside an edge the two bodies share, within the
/// tolerance taken twice, is left out as saying the same as the edge (not upstream,
/// tangency-labs/solidcraft#41733), and whether there was such a line.
impl ContactReadings {
    /// These readings with such a line left out. They note into the same record.
    #[must_use]
    pub fn without_lines_beside(&self) -> Self {
        Self {
            drops_lines_beside: true,
            ..self.clone()
        }
    }

    /// Whether such a line is left out ([`Self::without_lines_beside`]).
    pub(crate) const fn drops_lines_beside(&self) -> bool {
        self.drops_lines_beside
    }

    /// Notes that such a line was kept.
    pub(crate) fn note_line_beside(&self) {
        self.keep(Note::LineBeside);
    }

    /// Whether such a line was kept, so an operation that failed may succeed without it.
    #[must_use]
    pub fn had_line_beside(&self) -> bool {
        self.has(Note::LineBeside)
    }
}

/// Whether the section of a spline wall turned off level, whose net is one curve and its translates
/// but for rounding, is traced as any other or taken as the wall's own curve (not upstream,
/// tangency-labs/solidcraft#41915), and whether one was so taken. Where another face runs along the
/// wall, which of the two an operation comes out with hangs on the rounding.
impl ContactReadings {
    /// These readings with such a section traced. They note into the same record.
    #[must_use]
    pub fn tracing_turned_walls(&self) -> Self {
        Self {
            traces_turned_walls: true,
            ..self.clone()
        }
    }

    /// Whether such a section is traced ([`Self::tracing_turned_walls`]).
    pub(crate) const fn traces_turned_walls(&self) -> bool {
        self.traces_turned_walls
    }

    /// Notes that such a section was taken as the wall's own curve.
    pub(crate) fn note_walls_own_curve(&self) {
        self.keep(Note::WallsOwnCurve);
    }

    /// Whether one was, so an operation that failed may succeed with it traced.
    #[must_use]
    pub fn took_a_walls_own_curve(&self) -> bool {
        self.has(Note::WallsOwnCurve)
    }
}

/// Whether a flat face and a cylinder's face that run together along a narrow strip coincide (not
/// upstream, tangency-labs/solidcraft#41541), and whether some pair was in doubt.
impl ContactReadings {
    /// These readings with such a pair coincident only where one of the two faces lies within the
    /// tolerance of the other's surface all over. They note into the same record.
    #[must_use]
    pub fn along_all_over(&self) -> Self {
        Self {
            all_over: true,
            ..self.clone()
        }
    }

    /// Whether such a pair, of which neither face lies along the other's surface all over,
    /// coincides. Notes that it was in doubt.
    pub(crate) fn coincides_in_part(&self) -> bool {
        self.keep(Note::AlongInPart);
        !self.all_over
    }

    /// `ask`, a question whose answer places no face: that such a pair was in doubt in it is not
    /// noted, as the operation comes out the same with [`Self::along_all_over`] (#42255).
    pub(crate) fn only_asking<R>(&self, ask: impl FnOnce() -> R) -> R {
        let noted = self.along_in_part();
        let answer = ask();
        if !noted {
            self.given
                .fetch_and(!(Note::AlongInPart as u32), Ordering::Relaxed);
        }
        answer
    }

    /// Whether some such pair was in doubt, so an operation that failed with these may succeed
    /// with [`Self::along_all_over`].
    #[must_use]
    pub fn along_in_part(&self) -> bool {
        self.has(Note::AlongInPart)
    }
}

/// Whether two points of the intersection on connected topology are one up to five times their
/// summed tolerances apart, as upstream has it, or only within them, and whether a point farther
/// off a split face's surface than its tolerance is on neither half, as upstream has it, or read
/// at its foot (not upstream, tangency-labs/solidcraft#42578).
impl ContactReadings {
    /// These readings with two such points kept two and one off its surface read at its foot. They
    /// note into the same record.
    #[must_use]
    pub fn points_by_tolerance(&self) -> Self {
        Self {
            by_tolerance: true,
            ..self.clone()
        }
    }

    /// Whether to read such points so ([`Self::points_by_tolerance`]). Asked only where there
    /// may be one, and notes it.
    pub(crate) fn reads_points_by_tolerance(&self) -> bool {
        if !self.by_tolerance {
            self.keep(Note::PointPastTolerance);
        }
        self.by_tolerance
    }

    /// Whether there was such a point, so an operation that failed with these may succeed with
    /// [`Self::points_by_tolerance`].
    #[must_use]
    pub fn point_past_tolerance(&self) -> bool {
        self.has(Note::PointPastTolerance)
    }
}

/// On which knot spans a blend's stations take a spline face's derivatives from the differences
/// of its control points, and not from the basis functions' derivatives (not upstream,
/// tangency-labs/solidcraft#40024). The two differ in their last digits, and some blends build
/// only with the one or the other.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DifferencedSpans {
    /// On a sliver span alone, where the basis functions' derivatives lose the difference of
    /// nearly equal control points.
    #[default]
    Slivers,
    /// On every span.
    Every,
    /// On none.
    None,
}

impl ContactReadings {
    /// These readings with those derivatives from differences on the spans `spans`, noting into a
    /// record of their own whether a station was on a sliver span ([`Self::met_sliver`]).
    #[must_use]
    pub fn differencing(&self, spans: DifferencedSpans) -> Self {
        Self {
            differenced: Some(spans),
            on_sliver: Arc::default(),
            ..self.clone()
        }
    }

    /// The spans those derivatives are from differences on.
    #[must_use]
    pub fn differenced(&self) -> DifferencedSpans {
        self.differenced.unwrap_or_default()
    }

    /// Whether these are from [`Self::differencing`]: a blend tried so, or one it is made of.
    #[must_use]
    pub const fn says_differenced(&self) -> bool {
        self.differenced.is_some()
    }

    /// Notes that a station was on a sliver span.
    pub fn note_sliver(&self) {
        self.on_sliver.store(true, Ordering::Relaxed);
    }

    /// Whether a station was on a sliver span.
    #[must_use]
    pub fn met_sliver(&self) -> bool {
        self.on_sliver.load(Ordering::Relaxed)
    }
}

/// A memo a higher layer keeps through the kernel, typed by that layer: this one cannot name it.
type LayerMemo = Arc<Mutex<Option<Box<dyn std::any::Any + Send>>>>;

/// Memoisation caches owned by a [`Kernel`] (upstream `SmCacheMgr*`).
///
/// Clearing must never change results, only speed.
#[derive(Debug)]
#[non_exhaustive]
pub struct Caches {
    /// Not upstream (#2568): the results of `SmBSplineCurve::AssertValid`'s global
    /// property analyses by the exact content of their inputs, so a curve checked again
    /// is not solved again. Behind a [`Mutex`] so the check can fill it through the
    /// `&Kernel` it takes, and in an [`Arc`] so kernels may share it ([`SharedMemos`]): a
    /// hit is what the analysis computes, on any kernel.
    pub(crate) curve_analysis: Arc<Mutex<crate::nurbs::b_spline_curve::analysis::AnalysisMemo>>,
    /// Not upstream (#20158): content-keyed memo of [`crate::topology::edgeuse::p3::fit_tolerance`]'s
    /// uncached edge/face gap measurements (`topology::edgeuse::p3::FitGapMemo`). Shared through
    /// an [`Arc`] so boolean worker cache kernels reuse gaps already measured by their parent
    /// (a hit returns the exact same gap, so sharing changes no result). Off when
    /// [`Kernel::memoize_curve_caches`] is false; clearing it changes no result, only speed.
    pub fit_gap_memo: Arc<Mutex<crate::topology::edgeuse::p3::FitGapMemo>>,
    /// Not upstream: content-keyed memo of the UV trims `CreateUVTrimCurve` drops in one
    /// piece (`topology::edgeuse::p3::UvDropMemo`), so a trim the import dropped is not
    /// fitted again for every feature. Shared as [`Self::fit_gap_memo`] is. Off when
    /// [`Kernel::memoize_curve_caches`] is false; clearing it changes no result, only speed.
    pub(crate) uv_drop_memo: Arc<Mutex<crate::topology::edgeuse::p3::UvDropMemo>>,
    /// Not upstream (#25037): content-keyed memo of per-face tight bounding boxes
    /// (`query::face::bounds_memo::FaceBoxMemo`), so unchanged faces after a local boolean reuse
    /// their exact tight box instead of re-measuring every face from scratch. Shared as
    /// [`Self::uv_drop_memo`] is. Off when [`Kernel::memoize_curve_caches`] is false; clearing it
    /// changes no result, only speed.
    pub(crate) face_box_memo: Arc<Mutex<crate::query::face::bounds_memo::FaceBoxMemo>>,
    /// Not upstream: content-keyed memo of the stations a blend's definition was solved at
    /// (`blend::fillet_section::station_memo`), so a boolean made again on a copy of its operands
    /// solves none twice. Shared as [`Self::face_box_memo`] is. Off when
    /// [`Kernel::memoize_curve_caches`] is false; clearing it changes no result, only speed.
    /// Typed by that layer, as [`Self::layer_memo`].
    pub(crate) station_memo: LayerMemo,
    /// Not upstream (tangency-labs/solidcraft#42712): what the search for two faces of one body
    /// that cross found, by the exact content of the body
    /// (`query::self_intersection::CrossingMemo`), so the tries of a refused boolean ask it once.
    /// Shared as [`Self::face_box_memo`] is. Off when [`Kernel::memoize_curve_caches`] is false;
    /// clearing it changes no result, only speed. Typed by that layer, as [`Self::layer_memo`].
    pub(crate) crossing_memo: LayerMemo,
    /// Not upstream: the outlines of faces with many edges, kept while their B-rep is not
    /// written to (`query::face::outline_memo`). Off when [`Kernel::memoize_curve_caches`] is
    /// false; clearing it changes no result, only speed. A [`RefCell`] and not shared: it
    /// is of the B-reps this kernel is working on. Typed by that layer, as [`Self::layer_memo`].
    pub(crate) face_outline_memo: RefCell<Option<Box<dyn std::any::Any + Send>>>,
    /// Not upstream (tangency-labs/solidcraft#35333): the points that place the inner loops of a
    /// face at each split of it (`topology::brep::loop_samples::LoopSamples`), in a slot of its
    /// own as [`Self::face_outline_memo`]. Off when [`Kernel::memoize_curve_caches`] is false;
    /// clearing it changes no result, only speed.
    pub(crate) loop_samples_memo: RefCell<Option<Box<dyn std::any::Any + Send>>>,
    /// Not upstream (#33805): a memo a higher layer keeps through the kernel, typed by that
    /// layer (the offset's sampled nets, `offset::construction::sheets::SampledNetMemo`, which
    /// this base layer cannot name). Clearing it changes no result, only speed.
    pub(crate) layer_memo: LayerMemo,
    /// Not upstream (#18166): whether a lazily built UV trim raises its edge's tolerance by
    /// the trim's proved distance from the edge (`topology::edgeuse::p3::trim_raise_distance`),
    /// as it does by default, or by upstream's sampled distance, as a file's translation asks
    /// through [`Kernel::with_sampled_trim_raise`]. Crate-private: this is not a kernel
    /// option, only the import's narrow seam. (tangency-labs/solidcore#3368 makes the proved
    /// raise fast enough for import and removes the sampled path.)
    pub(crate) prove_lazy_trim_raise: bool,
    /// Not upstream (tangency-labs/solidcraft#37409): whether such a trim of a long edge
    /// (`topology::edgeuse::p3`'s `SEWN_EDGE_KNOTS`) raises it by its sampled distance, as a
    /// file's import asks while it sews the faces it read
    /// ([`Kernel::with_long_trims_sampled`]). Crate-private: not a kernel option.
    pub(crate) sample_long_trim_raise: bool,
    /// Not upstream (#21105): whether a UV trim built now leaves its edge's tolerance as
    /// it is, as `SetUVTrimCurve` does on a B-rep marked `m_bValidateOnly`. Set only for
    /// the duration of a validate-only tolerance pass ([`Kernel::with_held_trim_raise`]),
    /// which so takes `bValidateOnly` as its argument instead of setting and restoring the
    /// flag on the body it checks. Crate-private: not a kernel option.
    pub(crate) hold_trim_raise: Cell<bool>,
    /// Magnitude of the temporary world-coordinate origin shift currently active during a
    /// boolean (`TemporaryBrepTransform::shift_scale`), or `0.0` when operands were not
    /// shifted. Coordinates shifted from distance `S` back to the origin still carry
    /// quantization rounding proportional to `S`; parallel-cylinder tangent membership
    /// accounts for that rounding rather than testing solely against shifted magnitude.
    pub(crate) origin_shift_scale: Cell<f64>,
    /// Not upstream (tangency-labs/solidcraft#40674): where the origin of the frame a boolean
    /// has moved its operands to lies in the model (the centre they were moved from;
    /// `TemporaryBrepTransform::inverse_placement`), zero when they were not moved. What is
    /// decided inside the boolean by a point's size is decided by its size in the model
    /// ([`Kernel::size_in_model`]), as the check of the result reads it.
    pub(crate) origin_shift_back: Cell<[f64; 3]>,
    /// Not upstream (tangency-labs/solidcore#3399): whether a UV trim built now that would
    /// raise its edge's tolerance is fitted again, tighter, before it does
    /// (`topology::edgeuse::p3::refit_raising_trim`). Set only while a boolean's cleanup tests
    /// whether two faces cover each other without growing a tolerance
    /// (`topology::edge::is_topological_without_growth`), and builds their trims to measure
    /// their domains. A [`Cell`] so that test can set it through the `&Kernel` it takes.
    /// Crate-private: not a kernel option.
    pub(crate) refit_raising_trims: Cell<bool>,
    /// Not upstream (tangency-labs/solidcraft#26422): whether a UV trim built now on an edge
    /// looser than `topology::edgeuse::p3`'s `LOOSE_EDGE` that would raise the edge is fitted
    /// again, tighter, as in a cover test ([`Self::refit_raising_trims`]). Set while a boolean
    /// runs ([`Kernel::with_loose_trim_refit`]), which refits the trims of the edges it splits:
    /// each refit of a loose edge's trim at the edge's own tolerance raised it again. Elsewhere
    /// a trim is fitted once, as before. A [`Cell`] as [`Self::refit_raising_trims`].
    pub(crate) refit_loose_trims: Cell<bool>,
    /// Not upstream (tangency-labs/solidcraft#38397): whether two UV trims that miss each other at
    /// a vertex always meet at the vertex's UV point, their edges' tolerances raised for it, as
    /// every release up to 0.70.0 did, and not at the end of one of them where that raises
    /// nothing (`topology::face::p2::meet_at_an_end`). Set by [`Kernel::set_trims_meet_at_vertex`].
    pub(crate) trims_meet_at_vertex: bool,
    /// Not upstream (#34865): whether a UV curve lifted onto a plane is mapped there exactly,
    /// control point by control point, and an offset face's trim may pass its extended surface
    /// by the rounding of a domain of that size. Set only while
    /// [`Kernel::with_exact_plane_lift`] runs an operation again that was refused; elsewhere
    /// the lift is fitted, as before. A [`Cell`] as [`Self::refit_raising_trims`].
    pub(crate) exact_plane_lift: Cell<bool>,
    /// Not upstream (tangency-labs/solidcraft#21194): whether a boolean works at a finer zone
    /// where a cylinder is sunk a hair into a flat face. Set by
    /// [`Kernel::set_sunk_cylinders_apart`]. A [`Cell`] as [`Self::refit_raising_trims`].
    pub(crate) sunk_cylinders_apart: Cell<bool>,
    /// Not upstream (#23441): whether two faces on one cone, torus or surface of revolution
    /// with a planar generator cover each other past their own sweeps
    /// (`surface::surface::p3::sweep_turn_window`): a face of the same surface beyond the
    /// covering face's part of the turn, as two halves of a split cone are. Set only while
    /// [`crate::topology::brep::p5::remove_splits_of_one_sweep`] takes such splits out; every
    /// other cover keeps upstream's, within the covering surface's own sweep. A [`Cell`] as
    /// [`Self::refit_raising_trims`]. Crate-private: not a kernel option.
    pub(crate) cover_across_sweeps: Cell<bool>,
    /// Not upstream (tangency-labs/solidcraft#23831): whether a face whose surface is not
    /// analytic (a cove refitted as a B-spline) may be taken out by an analytic face it lies
    /// on, the analytic surface covering it (`topology::edge::is_topological`); the analytic
    /// face is then the only one that may cover. Set only while
    /// [`crate::topology::brep::p5::remove_splits_of_one_surface`] takes out the splits a blend
    /// asks for; every other removal keeps upstream's, both faces analytic. A [`Cell`] as
    /// [`Self::refit_raising_trims`]. Crate-private: not a kernel option.
    pub(crate) cover_spline_by_analytic: Cell<bool>,
    /// Not upstream (T349): whether the proof of a new UV trim's distance from its edge
    /// (`topology::edgeuse::p3::trim_raise_distance`) closes every bisection piece whose bound
    /// is at most the largest gap it has evaluated, instead of cutting each piece along the
    /// whole trim until its second-order term is a thousandth of the fit tolerance. Both are
    /// proved bounds; they differ in their last digits, so the raised tolerance can too. Set
    /// only while a fillet bead's own faces are stitched into its body
    /// ([`Kernel::with_trim_proofs_closed_at_largest_gap`]), where each proof took about a
    /// second; every other trim keeps the bound it had. A [`Cell`] as
    /// [`Self::refit_raising_trims`]. Crate-private: not a kernel option.
    pub(crate) close_trim_proofs_at_largest_gap: Cell<bool>,
    /// Not upstream (tangency-labs/solidcraft#24694): whether a curve meets a loose vertex
    /// (one whose edges end more than a quarter of its tolerance from its point) only
    /// within half its tolerance of those ends as well
    /// (`intersect::curve_class::p5::loose_vertex_end_gap`). Set only for a boolean's second
    /// try after the first was refused with
    /// [`crate::error::boolean::BooleanFailure::MergedVertexReaches`]
    /// ([`Kernel::with_loose_vertex_reach`]); every boolean that builds today keeps
    /// upstream's contact. A [`Cell`] as [`Self::refit_raising_trims`]. Crate-private: not a
    /// kernel option.
    pub(crate) loose_vertex_reach: Cell<bool>,
    /// Not upstream (tangency-labs/solidcraft#36787): whether two round walls that lean apart by
    /// a hair stay two walls (`query::face::p1::faces_share_one_wall` answers `false`). Set
    /// only for a boolean's second try, after the first was refused with such walls taken as
    /// one ([`Kernel::with_leaning_walls_apart`]). A [`Cell`] as [`Self::refit_raising_trims`].
    /// Crate-private: not a kernel option.
    pub(crate) leaning_walls_apart: Cell<bool>,
    /// Not upstream (tangency-labs/solidcore#3776): whether an offset takes its rules for a
    /// curved wall that touches its neighbours at a corner of four faces: how the corner opens
    /// (`curved_corner_split`), what closes the gap it leaves (`close_loop_gap`), and which way
    /// two walls' section runs on through the point where they touch (`run_through_contacts`).
    /// Set only for a shell's second try after the first was refused
    /// ([`Kernel::with_touching_wall_rules`]); every shell that builds without them keeps its
    /// result. A [`Cell`] as [`Self::refit_raising_trims`]. Crate-private: not a kernel option.
    pub(crate) touching_wall_rules: Cell<bool>,
    /// Not upstream (tangency-labs/solidcraft#38310): whether a round is run on past an end
    /// where a curved side comes back, and whether one was ([`Kernel::with_rim_reach`]).
    /// [`Cell`]s as [`Self::refit_raising_trims`]. Crate-private: not a kernel option.
    pub(crate) no_rim_reach: Cell<bool>,
    pub(crate) took_rim_reach: Cell<bool>,
    /// Not upstream (tangency-labs/solidcraft#38194): whether a loft's wall was made again because
    /// it ran through itself ([`Kernel::with_loft_walls_noted`]). A [`Cell`] as
    /// [`Self::refit_raising_trims`]. Crate-private: not a kernel option.
    pub(crate) loft_walls_remade: Cell<bool>,
    /// Not upstream (tangency-labs/solidcraft#38194): what becomes of a loft whose wall runs
    /// through itself ([`Kernel::with_loft_walls_noted`]).
    pub(crate) loft_walls: Cell<crate::sweep::skin_through_stack::LoftWalls>,
    /// Not upstream (tangency-labs/solidcraft#36057): whether a trace is closed onto the boundary
    /// end point it stops just short of, and whether one was left short
    /// ([`Kernel::with_trace_ends_closed`]). Crate-private: not a kernel option.
    pub(crate) trace_ends: TraceEnds,
    /// Not upstream (tangency-labs/solidcraft#39711): whether the pieces a seam cuts a crossing
    /// into are joined ([`Kernel::with_side_pieces`]). Crate-private: not a kernel option.
    pub(crate) side_pieces: SidePieces,
    /// Not upstream (tangency-labs/solidcraft#40953): whether a hair of an offset that closes to a
    /// point is carried on, and whether one was left ([`Kernel::with_closing_hairs`]).
    /// Crate-private: not a kernel option.
    pub(crate) closing_hairs: ClosingHairs,
    /// Not upstream (tangency-labs/solidcraft#36480): how the intersections read a contact that
    /// could be a touching line or a narrow coincident strip, and what they read
    /// ([`Kernel::set_contact_readings`]).
    pub(crate) contacts: ContactReadings,
}

impl Default for Caches {
    fn default() -> Self {
        Self {
            curve_analysis: Arc::default(),
            fit_gap_memo: Arc::default(),
            uv_drop_memo: Arc::default(),
            face_box_memo: Arc::default(),
            station_memo: Arc::default(),
            crossing_memo: Arc::default(),
            face_outline_memo: RefCell::default(),
            loop_samples_memo: RefCell::default(),
            layer_memo: Arc::default(),
            prove_lazy_trim_raise: true,
            sample_long_trim_raise: false,
            hold_trim_raise: Cell::new(false),
            origin_shift_scale: Cell::new(0.0),
            origin_shift_back: Cell::new([0.0; 3]),
            refit_raising_trims: Cell::new(false),
            refit_loose_trims: Cell::new(false),
            trims_meet_at_vertex: false,
            exact_plane_lift: Cell::new(false),
            sunk_cylinders_apart: Cell::new(false),
            cover_across_sweeps: Cell::new(false),
            cover_spline_by_analytic: Cell::new(false),
            close_trim_proofs_at_largest_gap: Cell::new(false),
            loose_vertex_reach: Cell::new(false),
            leaning_walls_apart: Cell::new(false),
            touching_wall_rules: Cell::new(false),
            no_rim_reach: Cell::new(false),
            took_rim_reach: Cell::new(false),
            loft_walls_remade: Cell::new(false),
            loft_walls: Cell::default(),
            trace_ends: TraceEnds::default(),
            side_pieces: SidePieces::default(),
            closing_hairs: ClosingHairs::default(),
            contacts: ContactReadings::default(),
        }
    }
}

impl Caches {
    /// Drops all cached data. The trim raise's modes stay: clearing a kernel's caches must
    /// change no result.
    pub fn clear(&mut self) {
        *self = Self {
            prove_lazy_trim_raise: self.prove_lazy_trim_raise,
            sample_long_trim_raise: self.sample_long_trim_raise,
            hold_trim_raise: Cell::new(self.hold_trim_raise.get()),
            origin_shift_scale: Cell::new(self.origin_shift_scale.get()),
            origin_shift_back: Cell::new(self.origin_shift_back.get()),
            refit_raising_trims: Cell::new(self.refit_raising_trims.get()),
            refit_loose_trims: Cell::new(self.refit_loose_trims.get()),
            trims_meet_at_vertex: self.trims_meet_at_vertex,
            exact_plane_lift: Cell::new(self.exact_plane_lift.get()),
            sunk_cylinders_apart: Cell::new(self.sunk_cylinders_apart.get()),
            cover_across_sweeps: Cell::new(self.cover_across_sweeps.get()),
            cover_spline_by_analytic: Cell::new(self.cover_spline_by_analytic.get()),
            close_trim_proofs_at_largest_gap: Cell::new(
                self.close_trim_proofs_at_largest_gap.get(),
            ),
            loose_vertex_reach: Cell::new(self.loose_vertex_reach.get()),
            leaning_walls_apart: Cell::new(self.leaning_walls_apart.get()),
            touching_wall_rules: Cell::new(self.touching_wall_rules.get()),
            no_rim_reach: Cell::new(self.no_rim_reach.get()),
            trace_ends: self.trace_ends.clone(),
            side_pieces: self.side_pieces.clone(),
            closing_hairs: self.closing_hairs.clone(),
            contacts: self.contacts.clone(),
            ..Self::default()
        };
    }
}

/// How many counters [`WorkCounters`] holds: its size over the 8 bytes of one, as it holds
/// nothing but `Cell<u64>`s. A written count was raised to the same number by two changes that
/// each added a counter, and the two merged without a conflict into code that did not compile.
/// [`WorkCounters::cells`] lists every counter by name, so it compiles only where this is right.
const COUNTERS: usize = size_of::<WorkCounters>() / 8;

/// Counts taken from a kernel's [`WorkCounters`] ([`WorkCounters::take_counted`]): each
/// counter that was not zero, by its place in the struct, with its count. Kept per answer
/// worked out beside the caller (`crate::beside`), so it holds only what that work counted.
#[derive(Debug, Default)]
pub(crate) struct Counted(Vec<(u8, u64)>);

/// Not upstream (tangency-labs/solidcraft#37129): whether the insets of two plane faces that share
/// an edge are cut where they cross again further along its line, and whether any were. Only a
/// shell asks for it: one that cut some and is refused is made again without those cuts.
#[derive(Debug, Default)]
pub struct InsetCrossings {
    cut: Cell<bool>,
    met: Cell<bool>,
}

impl InsetCrossings {
    /// Whether such crossings are cut.
    #[must_use]
    pub fn cut(&self) -> bool {
        self.cut.get()
    }

    /// Notes that one was cut.
    pub fn note(&self) {
        self.met.set(true);
    }

    /// Cuts them from here on, or not. Whether one was cut since this was last called.
    pub fn set_cut(&self, cut: bool) -> bool {
        self.cut.set(cut);
        self.met.replace(false)
    }
}

/// Not upstream (tangency-labs/solidcraft#37233): whether an inset leaves alone the short walls
/// that close up between a corner of the void and one of the material, and whether it met any
/// that it did not. Only a shell asks for it: one that was refused after such a wall was taken
/// out is made again with those walls left to the merge.
#[derive(Debug, Default)]
pub struct ShortWalls {
    left_alone: Cell<bool>,
    met: Cell<bool>,
    stayed: Cell<bool>,
    none_stay: Cell<bool>,
}

impl ShortWalls {
    /// Whether such walls are left alone.
    #[must_use]
    pub fn left_alone(&self) -> bool {
        self.left_alone.get()
    }

    /// Notes that one was taken out.
    pub fn note(&self) {
        self.met.set(true);
    }

    /// Notes that one stayed because a wall beside it goes first (solidcraft#38534).
    pub fn note_stayed(&self) {
        self.stayed.set(true);
    }

    /// Whether one stayed so since this was last asked.
    pub fn take_stayed(&self) -> bool {
        self.stayed.replace(false)
    }

    /// Whether such a wall is taken out although a wall beside it goes first.
    #[must_use]
    pub fn none_stay(&self) -> bool {
        self.none_stay.get()
    }

    /// Takes them out whatever goes first beside them from here on, or not.
    pub fn set_none_stay(&self, none: bool) {
        self.none_stay.set(none);
    }

    /// Leaves them alone from here on, or not. Whether one was taken out since this was last
    /// called.
    pub fn leave_alone(&self, leave: bool) -> bool {
        self.left_alone.set(leave);
        self.met.replace(false)
    }
}

/// Not upstream (tangency-labs/solidcraft#33240): whether an inset takes out the corner patch of a
/// boss's foot round whose tube passes its axis, its two foot cylinders mated across it. The caller
/// that asks for it puts the part of the patch short of the axis back into the result; nobody else
/// may ask, as the wall under a corner without it is thinner than asked.
#[derive(Debug, Default)]
pub struct FootCorners {
    mitred: Cell<bool>,
}

impl FootCorners {
    /// Whether such patches are taken out.
    #[must_use]
    pub fn mitred(&self) -> bool {
        self.mitred.get()
    }

    /// Takes them out from here on, or not. What it was before.
    pub fn set_mitred(&self, mitred: bool) -> bool {
        self.mitred.replace(mitred)
    }
}

/// Not upstream (tangency-labs/solidcraft#40879): whether an inset leaves out the parts of a flat
/// that close to no width between an open face and a side that moves up to it, and whether it met
/// any that it left in. Only a shell asks for it: one that was refused with such a part left in is
/// made again without it.
#[derive(Debug, Default)]
pub struct ClosedLedges {
    left_out: Cell<bool>,
    met: Cell<bool>,
}

impl ClosedLedges {
    /// Whether such parts are left out.
    #[must_use]
    pub fn left_out(&self) -> bool {
        self.left_out.get()
    }

    /// Notes that one was left in.
    pub fn note(&self) {
        self.met.set(true);
    }

    /// Leaves them out from here on, or not. Whether one was left in since this was last called.
    pub fn leave_out(&self, leave: bool) -> bool {
        self.left_out.set(leave);
        self.met.replace(false)
    }
}

/// Not upstream (tangency-labs/solidcraft#36820): whether a shell takes the pieces of an open dome's
/// rim that goes all the way round for one rim, and joins the pieces of the dome on a sphere made
/// exact to its poles, and whether either changed what it did. Only a shell asks for it: one that is
/// refused where one did is made again without them.
#[derive(Debug, Default)]
pub struct WholeRims {
    taken: Cell<bool>,
    met: Cell<bool>,
}

impl WholeRims {
    /// Whether such rims are taken whole.
    #[must_use]
    pub fn taken(&self) -> bool {
        self.taken.get()
    }

    /// Notes that one was, where it would not have been otherwise.
    pub fn note(&self) {
        self.met.set(true);
    }

    /// Takes them whole from here on, or not. Whether one was since this was last called.
    pub fn take(&self, whole: bool) -> bool {
        self.taken.set(whole);
        self.met.replace(false)
    }
}

/// Not upstream (tangency-labs/solidcraft#46125): how an inward shell takes the rim of an open dome
/// where a split ends it, past which the dome goes on, closed or open. In the order they are tried,
/// the last first.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SplitRim {
    /// The split is an edge in the rim's way, as before any such rim was kept.
    #[default]
    InTheWay,
    /// As [`Self::Placed`], after a shell that met no split in a rim's way: that one was made as
    /// before any such rim was kept, and what came of it stands where this does not.
    PlacedLast,
    /// The rim is kept up to its splits, and the dome's pieces are placed about the axis of the
    /// wall below first: on a pin that does not stand along Z the ball's poles are elsewhere.
    Placed,
    /// The rim is kept up to its splits, on the dome as it lies.
    AsItLies,
    /// The split is in the rim's way, and a try at the shell that would cut the rim off for it is
    /// refused. What another try makes, with its seams elsewhere, was made so before any such rim
    /// was kept, and has the same faces and names.
    Unneeded,
}

/// How this kernel's shells take such rims ([`SplitRim`]), and how to make the last one where it
/// does not stand. Only a caller that makes the shell again so asks for anything but
/// [`SplitRim::InTheWay`] (`solidcore_ops::session::settling_split_rims`): what was made before such
/// rims were kept is then made as it was.
#[derive(Debug, Default)]
pub struct SplitRims {
    way: Cell<SplitRim>,
    met: Cell<bool>,
    kept: Cell<bool>,
    joined: Cell<bool>,
    leans: Cell<bool>,
    next: Cell<Option<SplitRim>>,
}

impl SplitRims {
    /// How they are taken.
    #[must_use]
    pub fn way(&self) -> SplitRim {
        self.way.get()
    }

    /// Whether they are looked for, kept or not.
    #[must_use]
    pub fn sought(&self) -> bool {
        self.way.get() != SplitRim::InTheWay
    }

    /// Whether they are kept up to their splits.
    #[must_use]
    pub fn taken(&self) -> bool {
        self.sought() && self.way.get() != SplitRim::Unneeded
    }

    /// Whether the dome's pieces are placed about the axis of the wall below.
    #[must_use]
    pub fn placed(&self) -> bool {
        matches!(self.way.get(), SplitRim::Placed | SplitRim::PlacedLast)
    }

    /// Takes them by `way` from here on, in a shell begun now.
    pub fn begin(&self, way: SplitRim) {
        self.way.set(way);
        self.met.set(false);
        self.kept.set(false);
        self.joined.set(false);
        self.leans.set(false);
    }

    /// Notes that the body has one that the way the shell is made hangs on, whatever becomes of it.
    pub fn meet(&self) {
        self.met.set(true);
    }

    /// Whether it has one.
    #[must_use]
    pub fn met(&self) -> bool {
        self.met.get()
    }

    /// Notes that one is kept, in the try at hand.
    pub fn keep(&self) {
        self.met.set(true);
        self.kept.set(true);
    }

    /// Notes that the body has a rim beside splits, one of these or one that no split is in the way
    /// of, on a dome that is not placed about its wall's axis.
    pub fn lean(&self) {
        self.leans.set(true);
    }

    /// Starts the next try at the shell.
    pub fn next_try(&self) {
        self.kept.set(self.joined.get());
    }

    /// Whether the tries from here on are at a body whose open pieces were made one face before its
    /// seams were turned (solidcraft#46240). The rim that join kept, noted just before this
    /// ([`Self::keep`]), then goes for kept in each of them, as no try joins the pieces again: see
    /// [`Self::kept_by_join`].
    pub fn joined_first(&self, joined: bool) {
        self.joined.set(joined && self.kept.get());
    }

    /// Whether the try at hand goes for one that keeps a rim only as a join before it kept one
    /// ([`Self::joined_first`]). The seams turned since can have cut that rim off.
    #[must_use]
    pub fn kept_by_join(&self) -> bool {
        self.taken() && self.joined.get()
    }

    /// Whether the try at hand keeps none, where the shell is made to keep one. What it makes is no
    /// answer: without the rim the shell is made by the ways that keep none.
    #[must_use]
    pub fn given_up(&self) -> bool {
        self.taken() && !self.kept.get()
    }

    /// The way to make the shell begun last by, where it does not stand; `None` where no other way
    /// makes another shell. It is always a later one than the shell's own.
    #[must_use]
    pub fn next_way(&self) -> Option<SplitRim> {
        match self.way.get() {
            SplitRim::Unneeded if self.met.get() => Some(SplitRim::AsItLies),
            SplitRim::Unneeded => self.leans.get().then_some(SplitRim::PlacedLast),
            SplitRim::AsItLies if self.leans.get() => Some(SplitRim::Placed),
            SplitRim::AsItLies | SplitRim::Placed => Some(SplitRim::InTheWay),
            SplitRim::PlacedLast | SplitRim::InTheWay => None,
        }
    }

    /// Ends a shell that `next` is the next way of; the shells after it are taken by `way`.
    pub fn end(&self, way: SplitRim, next: Option<SplitRim>) {
        self.begin(way);
        self.next.set(self.next.get().max(next));
    }

    /// The next way to make the shells that ended since this was last called by, the first to try
    /// where they have several.
    pub fn take_next(&self) -> Option<SplitRim> {
        self.next.take()
    }
}

/// Not upstream (tangency-labs/solidcraft#43041): whether the merge of a closed shell's inset left
/// it open: a face at an edge of more than two faces with an edge of its own that no other face
/// has. A shell made of such an inset can still close, and be refused by the body check only.
#[derive(Debug, Default)]
pub struct OpenInsets {
    met: Cell<bool>,
}

impl OpenInsets {
    /// Notes that one was left open.
    pub fn note(&self) {
        self.met.set(true);
    }

    /// Whether one was left open since this was last called.
    pub fn take(&self) -> bool {
        self.met.replace(false)
    }
}

/// Not upstream (tangency-labs/solidcraft#37182): when a shell refused because a merged vertex
/// reaches another one closes the narrow gaps in its offset faces' loops.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GapClosing {
    /// At once, by a second offset.
    #[default]
    AfterRefusal,
    /// Not at all: the caller has other ways to make the shell, and closes them after those.
    Never,
    /// In the first offset already, the only one: the shell was refused with them left open.
    First,
}

/// Not upstream (tangency-labs/solidcraft#37182): how a shell takes the narrow gaps in its offset
/// faces' loops, and whether one was refused with them left open where closing them may build it.
#[derive(Debug, Default)]
pub struct NarrowGaps {
    closing: Cell<GapClosing>,
    met: Cell<bool>,
}

impl NarrowGaps {
    /// When they are closed.
    #[must_use]
    pub fn closing(&self) -> GapClosing {
        self.closing.get()
    }

    /// Closes them so from here on, with no refusal noted yet.
    pub fn close(&self, closing: GapClosing) {
        self.closing.set(closing);
        self.met.set(false);
    }

    /// Notes that a shell was refused with them left open.
    pub fn note(&self) {
        self.met.set(true);
    }

    /// Whether one was refused so.
    #[must_use]
    pub fn met(&self) -> bool {
        self.met.get()
    }
}

/// Not upstream (tangency-labs/solidcraft#39735): whether an inset closes an inside edge whose two
/// faces' insets part (no longer cross, or only touch) with the round a ball of the wall's radius
/// leaves there, and whether it met such an edge. Only a shell asks for it: one refused after
/// such an edge was met is made again with those edges round.
#[derive(Debug, Default)]
pub struct PartedEdges {
    rounded: Cell<bool>,
    met: Cell<bool>,
}

impl PartedEdges {
    /// Whether such edges are closed with a round.
    #[must_use]
    pub fn rounded(&self) -> bool {
        self.rounded.get()
    }

    /// Notes that one was met.
    pub fn note(&self) {
        self.met.set(true);
    }

    /// Closes them with a round from here on, or not. Whether one was met since this was last
    /// called.
    pub fn set_rounded(&self, rounded: bool) -> bool {
        self.rounded.set(rounded);
        self.met.replace(false)
    }
}

/// Not upstream (tangency-labs/solidcraft#35983): whether an inset cuts a ball's zone, at a dip in
/// a round's radius, with every face through the zone's end that is not tangent to the ball, and
/// whether it met any that it took for one that only touches. Only a shell asks for it: one that
/// was refused with such a face left uncut is made again with it cut.
#[derive(Debug, Default)]
pub struct ZoneCrossings {
    cut: Cell<bool>,
    met: Cell<bool>,
}

impl ZoneCrossings {
    /// Whether such faces are cut with the zone.
    #[must_use]
    pub fn cut(&self) -> bool {
        self.cut.get()
    }

    /// Notes that one was left uncut.
    pub fn note(&self) {
        self.met.set(true);
    }

    /// Cuts them from here on, or not. Whether one was left uncut since this was last called.
    pub fn set_cut(&self, cut: bool) -> bool {
        self.cut.set(cut);
        self.met.replace(false)
    }
}

/// Not upstream (tangency-labs/solidcraft#46115): whether a shell ended a wall square where it runs
/// smoothly into an open face, though the wall's inset is proved to cross that face further in: an
/// edge of the face may run into the crossing. Only a shell asks for it: it then makes the hollow
/// without the hole or cut in the way, and takes that out of it after.
#[derive(Debug, Default)]
pub struct FlatRims {
    met: Cell<bool>,
}

impl FlatRims {
    /// Notes that a wall was ended so.
    pub fn note(&self) {
        self.met.set(true);
    }

    /// Whether one was since this was last called.
    pub fn take(&self) -> bool {
        self.met.replace(false)
    }
}

/// Not upstream (tangency-labs/solidcraft#38322): whether an inset takes out the chamfers beside
/// curved faces that close up in it, and whether it took any out. Only a shell asks for it: one
/// that was refused after such a chamfer was taken out is made again with them left in.
#[derive(Debug, Default)]
pub struct CurvedStrips {
    taken_out: Cell<bool>,
    met: Cell<bool>,
}

impl CurvedStrips {
    /// Whether such chamfers are taken out.
    #[must_use]
    pub fn taken_out(&self) -> bool {
        self.taken_out.get()
    }

    /// Notes that one was taken out.
    pub fn note(&self) {
        self.met.set(true);
    }

    /// Takes them out from here on, or not. Whether one was taken out since this was last called.
    pub fn take_out(&self, take: bool) -> bool {
        self.taken_out.set(take);
        self.met.replace(false)
    }
}

/// Counts of the work done by the steps of a boolean, a blend or a tight box whose cost once
/// grew with the square of the body's size, so a test can check how that work grows: the same
/// on every machine, where a ratio of times is not (the SolidCraft fork's `SmWorkCounters`,
/// tangency-labs/smlib@2e9e6b2 and @edf7414).
///
/// Each count is added where its work is done; counting changes no result. The fork's
/// counters are process-wide atomics; these belong to their [`Kernel`] (no global state)
/// and are [`Cell`]s, so operations that take `&Kernel` can add to them and the kernel
/// stays `Send`. Only [`WorkCounters::reset`] zeroes them.
#[derive(Debug, Default)]
#[non_exhaustive]
pub struct WorkCounters {
    face_pairs: Cell<u64>,
    ssi_leaf_pairs_apart: Cell<u64>,
    ssi_apart_pieces: Cell<u64>,
    ssi_starts_skipped: Cell<u64>,
    ssi_starts_solved: Cell<u64>,
    loops_classified: Cell<u64>,
    loop_samples: Cell<u64>,
    wall_body_copies: Cell<u64>,
    keep_feature_creases: Cell<u64>,
    keep_feature_edge_drops: Cell<u64>,
    proto_edge_intersections: Cell<u64>,
    shell_traversal_faces: Cell<u64>,
    proto_vertex_point_solves: Cell<u64>,
    merge_record_visits: Cell<u64>,
    infinite_region_searches: Cell<u64>,
    face_extreme_control_points: Cell<u64>,
    feet_tm_coefficients: Cell<u64>,
    mass_iso_evaluations: Cell<u64>,
    mass_iso_surface_reads: Cell<u64>,
    mass_closure_evaluations: Cell<u64>,
    mass_turned_passes: Cell<u64>,
    coincident_curves_classified: Cell<u64>,
    coincidence_direction_tests: Cell<u64>,
    containment_edge_drops: Cell<u64>,
    loop_walks: Cell<u64>,
    loop_walk_edge_uses: Cell<u64>,
    loop_walk_candidates: Cell<u64>,
    target_record_seedings: Cell<u64>,
    classification_snapshots: Cell<u64>,
    orient_boxes: Cell<u64>,
    ball_certified_roots: Cell<u64>,
    curved_edge_runs: Cell<u64>,
    blends_recertified: Cell<u64>,
    vertex_drops: Cell<u64>,
    seam_tests: Cell<u64>,
    boundary_vertices_classified: Cell<u64>,
    face_boundary_searches: Cell<u64>,
    line_scratch_boxes: Cell<u64>,
    line_roots_added: Cell<u64>,
    line_leaves_not_run: Cell<u64>,
    line_leaves_finished: Cell<u64>,
    line_leaves_at_limit: Cell<u64>,
    line_roots_unshown: Cell<u64>,
    line_exclusion_boxes: Cell<u64>,
    line_exclusions_out_of_budget: Cell<u64>,
    line_solves: Cell<u64>,
    line_solves_at_limit: Cell<u64>,
    line_searches_reused: Cell<u64>,
    edge_source_caches_built: Cell<u64>,
    line_components: Cell<u64>,
    line_strips: Cell<u64>,
    line_strip_boxes: Cell<u64>,
    line_strips_at_limit: Cell<u64>,
    line_drop_enclosures: Cell<u64>,
    line_boxes_dropped: Cell<u64>,
    line_boxes_dropped_across: Cell<u64>,
    contact_stretch_certifications: Cell<u64>,
    uv_trim_builds: Cell<u64>,
    moved_edges_unproved: Cell<u64>,
    trim_deviation_bounds: Cell<u64>,
    split_face_classifications: Cell<u64>,
    split_child_classifications: Cell<u64>,
    split_face_definitions: Cell<u64>,
    strip_face_pairs: Cell<u64>,
    fillet_split_face_classifications: Cell<u64>,
    face_intersections: Cell<u64>,
    same_parameter_bisections: Cell<u64>,
    fitted_trim_bisections: Cell<u64>,
    cone_net_residuals: Cell<u64>,
    cone_residual_pieces: Cell<u64>,
    cone_residual_evaluations: Cell<u64>,
    band_face_solves: Cell<u64>,
    band_edge_solves: Cell<u64>,
    band_pairs_sampled: Cell<u64>,
    tangent_rollover_tests: Cell<u64>,
    fillet_record_visits: Cell<u64>,
    rollover_edge_visits: Cell<u64>,
    crease_turn_stations: Cell<u64>,
    rollover_body_copies: Cell<u64>,
    band_middles_classified: Cell<u64>,
    band_meet_searches: Cell<u64>,
    meeting_target_reads: Cell<u64>,
    shells: Cell<u64>,
    booleans: Cell<u64>,
    crossings_outside_a_face: Cell<u64>,
    cylinder_rings: Cell<u64>,
    mates_worked_ahead: Cell<u64>,
    apart_unions: Cell<u64>,
    volume_sign_decisions: Cell<u64>,
    move_trim_bisection_pieces: Cell<u64>,
    trim_bisection_pieces: Cell<u64>,
    moved_trims_proved: Cell<u64>,
    intersection_trims_carried: Cell<u64>,
    edge_tight_box_solves: Cell<u64>,
    fit_gap_calcs: Cell<u64>,
    edge_face_gap_samples: Cell<u64>,
    ball_sections: Cell<u64>,
    geometry_owner_visits: Cell<u64>,
    blend_knot_line_checks: Cell<u64>,
    surface_control_net_weight_passes: Cell<u64>,
    rational_surface_approximation_rounds: Cell<u64>,
    boundary_solve_cache_copies: Cell<u64>,
    derived_cache_tree_builds: Cell<u64>,
    face_trim_domains: Cell<u64>,
    flat_wall_snapshots: Cell<u64>,
    heal_candidate_snapshots: Cell<u64>,
    heal_undo_records: Cell<u64>,
    heal_candidate_checks: Cell<u64>,
    trim_pole_cut_plans: Cell<u64>,
    inner_shell_ray_solves: Cell<u64>,
    reach_net_sections: Cell<u64>,
    cap_enclosure_collapsed: Cell<u64>,
    cap_enclosure_proved_crossing: Cell<u64>,
    cap_enclosure_undecided: Cell<u64>,
}

impl WorkCounters {
    /// Pairs of faces of the two B-reps examined for intersection
    /// (`SmWorkCounters::eFacePairs`): each pair the face loop of
    /// `TopologyIntersector::intersect_topology` visits.
    #[must_use]
    pub fn face_pairs(&self) -> u64 {
        self.face_pairs.get()
    }

    /// Leaf pairs of a surface intersection whose pseudo boxes meet but whose patches the
    /// hull test proves farther apart than its margin (`AdvSurfaceIntersector::patches_apart`).
    /// It stops at the first pair it cannot prove apart.
    #[must_use]
    pub fn ssi_leaf_pairs_apart(&self) -> u64 {
        self.ssi_leaf_pairs_apart.get()
    }

    /// The pieces that hull test measured, over every pair it was asked about: its work.
    #[must_use]
    pub fn ssi_apart_pieces(&self) -> u64 {
        self.ssi_apart_pieces.get()
    }

    /// Start points of surface intersections not solved because every leaf pair was proved
    /// apart (`AdvSurfaceIntersector::find_interior_curves`).
    #[must_use]
    pub fn ssi_starts_skipped(&self) -> u64 {
        self.ssi_starts_skipped.get()
    }

    /// Start points of surface intersections that `AdvSurfaceIntersector::find_interior_curves`
    /// goes on to solve: with [`Self::ssi_starts_skipped`], every start point its tree search
    /// found.
    #[must_use]
    pub fn ssi_starts_solved(&self) -> u64 {
        self.ssi_starts_solved.get()
    }

    /// Inner loops of a face classified against the new face that a closed loop
    /// imprinted in it makes (`SmWorkCounters::eLoopsClassified`): each inner loop
    /// `make_edge_in_face_with_vu` goes on to classify after its box test (WR-527).
    #[must_use]
    pub fn loops_classified(&self) -> u64 {
        self.loops_classified.get()
    }

    /// Points worked out on the edges of inner loops, to tell which side of a face split each
    /// loop lies on (tangency-labs/solidcraft#35333). Not the fork's.
    #[must_use]
    pub fn loop_samples(&self) -> u64 {
        self.loop_samples.get()
    }

    /// Copies keep features makes of the body a feature's walls lie in (the sheet of
    /// rounds for a boss, the target for a cut) to read the walls' boxes and creases from.
    /// Not the fork's.
    #[must_use]
    pub fn wall_body_copies(&self) -> u64 {
        self.wall_body_copies.get()
    }

    /// Creases keep features computes, each the section of a sheet face of rounds by a
    /// feature's wall (a planar section, or a surface intersection). Not the fork's.
    #[must_use]
    pub fn keep_feature_creases(&self) -> u64 {
        self.keep_feature_creases.get()
    }

    /// Points keep features drops on a crease or rim curve to find whether an edge lies along
    /// it (`edge_along`). Not the fork's.
    #[must_use]
    pub fn keep_feature_edge_drops(&self) -> u64 {
        self.keep_feature_edge_drops.get()
    }

    /// Curve intersections a boolean ran to split its proto edges where they cross
    /// (`SplitIntersectingProtoEdges`): pairs of lines whose boxes are apart are not
    /// counted, as no intersection runs for them (#14329). Not the fork's.
    #[must_use]
    pub fn proto_edge_intersections(&self) -> u64 {
        self.proto_edge_intersections.get()
    }

    /// Faces marked by shell traversals (`SmTopologyTraverser::ShellTraversal`): each
    /// face a walk over what a shell joins to a vertex reaches. Deleting a face starts
    /// one to learn whether the face's vertices are still joined to the shell. Not the
    /// fork's.
    #[must_use]
    pub fn shell_traversal_faces(&self) -> u64 {
        self.shell_traversal_faces.get()
    }

    /// Point solves a boolean ran to learn whether a proto vertex lies on a proto edge
    /// (`RemoveCoincidentNoEdgeProtoVertex`): each solve of a proto vertex's position
    /// against a proto edge's curve. A proto vertex found on a proto edge is removed
    /// only when it has no proto edges of its own. Not the fork's.
    #[must_use]
    pub fn proto_vertex_point_solves(&self) -> u64 {
        self.proto_vertex_point_solves.get()
    }

    /// The work done on the notification records of the B-reps merged into one list operand
    /// (`BooleanLists`' `MergeBrep` of each B-rep after the first,
    /// `boolean::merge::p3::combine_brep`): one for each arena slot, key or record a pass
    /// touches in the reserved-key check, the seeding of default records and the reset of a
    /// kept store, for the operand and for the B-rep merged into it
    /// (`NotifyRecords::note_visits` says what a pass is and what is outside the count). Not
    /// the fork's.
    #[must_use]
    pub fn merge_record_visits(&self) -> u64 {
        self.merge_record_visits.get()
    }

    /// Searches for a B-rep's infinite region (`FindInfiniteRegion`): each time a B-rep
    /// of more than one region goes on to choose a ray and classify it. Not the fork's.
    #[must_use]
    pub fn infinite_region_searches(&self) -> u64 {
        self.infinite_region_searches.get()
    }

    /// Control points of the B-spline nets the trimmed-face tight box's directed solves
    /// ran on (`face_directed_max`, WR-588), summed over its solves: a solve's control-net
    /// guesses read every control point of the surface it is given. Each cell of a
    /// B-spline face is solved on its own subpatch, so the count grows with the cells'
    /// spans, not with the cells times the whole net. Not the fork's.
    #[must_use]
    pub fn face_extreme_control_points(&self) -> u64 {
        self.face_extreme_control_points.get()
    }

    /// Series coefficients of G the G^n certificate's feet Taylor models compute
    /// (`blend::fillet_section::feet_tm::gn_enclose_tm`): each position `(sigma^i, eps^k)`
    /// of the system's series that an evaluation computes, its order-by-order solve's and
    /// its last. Not the fork's.
    #[must_use]
    pub fn feet_tm_coefficients(&self) -> u64 {
        self.feet_tm_coefficients.get()
    }

    /// Integrand evaluations of the precise mass properties' iso-curve integrals
    /// (`OdeIsoCurveLength::evaluate`): each point of a surface line the face integration
    /// samples. A face's bands between its v knots are integrated each on its own, so the
    /// count grows with the knot spans a face crosses, not with their square. Not the
    /// fork's.
    #[must_use]
    pub fn mass_iso_evaluations(&self) -> u64 {
        self.mass_iso_evaluations.get()
    }

    /// Times the precise mass properties' iso-curve integrals read a surface: once for each
    /// piece of a surface line whose knot span serves all its points
    /// (`OdeIsoCurveLength::knot_span`), twice for a straight one (its two ends), and
    /// once for each point of [`WorkCounters::mass_iso_evaluations`] evaluated without
    /// either (twice on a face with a thickness: its two offset surfaces). Not the fork's.
    #[must_use]
    pub fn mass_iso_surface_reads(&self) -> u64 {
        self.mass_iso_surface_reads.get()
    }

    /// Integrand evaluations of the ruled strips the precise mass properties close a face
    /// onto its edges' curves with (`gap_closure`): each point of a strip's trim the
    /// strip's integration samples. Not the fork's.
    #[must_use]
    pub fn mass_closure_evaluations(&self) -> u64 {
        self.mass_closure_evaluations.get()
    }

    /// Bodies the precise mass properties measured a second time, turned so that the one
    /// direction they are thin along is z (`turned_pass`). Not the fork's.
    #[must_use]
    pub fn mass_turned_passes(&self) -> u64 {
        self.mass_turned_passes.get()
    }

    /// Edge curves of two coincident faces that `FaceIntersect` classifies on both: those
    /// of each face within reach of the other face's box. Not upstream (the fork's counters
    /// have none).
    #[must_use]
    pub fn coincident_curves_classified(&self) -> u64 {
        self.coincident_curves_classified.get()
    }

    /// Directions the exact B-spline coincidence proof tested against others to show that two
    /// surfaces fold over nowhere (`surface::bspline_coincide`), for the coincidence checks.
    /// Not upstream.
    #[must_use]
    pub fn coincidence_direction_tests(&self) -> u64 {
        self.coincidence_direction_tests.get()
    }

    /// Edge curves the loop containment test (`query::loop::contains_uv_point`) drops the
    /// test point onto: those whose box, grown by the edge's tolerance, reaches the point.
    /// Not upstream (upstream drops it onto every edge of the loop it walks).
    #[must_use]
    pub fn containment_edge_drops(&self) -> u64 {
        self.containment_edge_drops.get()
    }

    /// Walks of a loop's UV trim curves around a point to classify it against that loop
    /// (`SmLoop::ContainsUVPoint`, [`crate::query::r#loop::contains_uv_point`]): each one
    /// drops the point's surface point on every edge curve of the loop and steps along
    /// every trim. Not the fork's.
    #[must_use]
    pub fn loop_walks(&self) -> u64 {
        self.loop_walks.get()
    }

    /// Edge uses the loop walks ([`Self::loop_walks`]) step along. Not the fork's.
    #[must_use]
    pub fn loop_walk_edge_uses(&self) -> u64 {
        self.loop_walk_edge_uses.get()
    }

    /// Edge uses the loop walks ([`Self::loop_walks`]) look at: each is asked whether its
    /// edge curve's box reaches the point and whether its trim lies off the point's axes,
    /// and only the few that do not pass are dropped onto or stepped along. Not the
    /// fork's.
    #[must_use]
    pub fn loop_walk_candidates(&self) -> u64 {
        self.loop_walk_candidates.get()
    }

    /// Seedings of a fillet session's notification records over every entity of its target
    /// (`seed_records` on the target, in the merge's tail): each one walks the whole target.
    /// Not the fork's.
    #[must_use]
    pub fn target_record_seedings(&self) -> u64 {
        self.target_record_seedings.get()
    }

    /// Copies of a whole B-rep that curve-on-face classifications run on
    /// ([`crate::query::face::p2::curve_on_classify`]'s snapshot), and that the seam checks
    /// and loop bisectors before them run on: one for each start without a shared snapshot. Each copy walks every entity of the B-rep.
    /// Not the fork's.
    #[must_use]
    pub fn classification_snapshots(&self) -> u64 {
        self.classification_snapshots.get()
    }

    /// Bounding boxes of a whole B-rep the orientation of its faces computes for its ray
    /// votes (`orient_trimmed_surfaces`): each one walks every vertex of the B-rep, and one
    /// pass needs one, not one per face. Not the fork's.
    #[must_use]
    pub fn orient_boxes(&self) -> u64 {
        self.orient_boxes.get()
    }

    /// Ball corners whose centre a certified root proves
    /// (`blend::blend_corner::ball`'s `ball_certified_root`, `sm_BallCertifiedRoot`): a corner
    /// of three equal rounds with fewer than two planes among its faces, whose centre has no
    /// closed form. Not the fork's (a test's witness that a body reaches the solve, #15140).
    #[must_use]
    pub fn ball_certified_roots(&self) -> u64 {
        self.ball_certified_roots.get()
    }

    /// Parameter boxes the certified pass of the line/surface leaf solve enclosed
    /// (`surface::surface::certified_line`), over all leaves. Not the fork's.
    #[must_use]
    pub fn line_scratch_boxes(&self) -> u64 {
        self.line_scratch_boxes.get()
    }

    /// Crossings the certified pass of the line/surface leaf solve added: certified
    /// roots that the leaf solve's guesses had not found. Not the fork's.
    #[must_use]
    pub fn line_roots_added(&self) -> u64 {
        self.line_roots_added.get()
    }

    /// Leaves whose certified pass did not run: nothing could be proved of the line or the
    /// leaf's domain (`certified_line::Stop::NotRun`). Not the fork's.
    #[must_use]
    pub fn line_leaves_not_run(&self) -> u64 {
        self.line_leaves_not_run.get()
    }

    /// Leaves whose certified pass decided, excluded or left every box
    /// (`certified_line::Stop::Finished`). Not the fork's.
    #[must_use]
    pub fn line_leaves_finished(&self) -> u64 {
        self.line_leaves_finished.get()
    }

    /// Leaves whose certified pass stopped at its bound on boxes
    /// (`certified_line::MAX_SCRATCH_BOXES`) with boxes still to visit
    /// (`certified_line::Stop::AtLimit`). Not the fork's.
    #[must_use]
    pub fn line_leaves_at_limit(&self) -> u64 {
        self.line_leaves_at_limit.get()
    }

    /// Certified roots the pass did not report because the gap at the point to report
    /// was not enclosed within the tolerance. Not the fork's.
    #[must_use]
    pub fn line_roots_unshown(&self) -> u64 {
        self.line_roots_unshown.get()
    }

    /// Enclosures the exclusion phases of the certified line pass made, over all leaves
    /// (`certified_line`, "The exclusion phase"). Not the fork's.
    #[must_use]
    pub fn line_exclusion_boxes(&self) -> u64 {
        self.line_exclusion_boxes.get()
    }

    /// Exclusion phases that stopped at their budget, keeping what they had not decided.
    /// Not the fork's.
    #[must_use]
    pub fn line_exclusions_out_of_budget(&self) -> u64 {
        self.line_exclusions_out_of_budget.get()
    }

    /// Line/surface solves the certified pass searched (a solve of a kind whose net is the
    /// surface, its line not of zero length). Not the fork's.
    #[must_use]
    pub fn line_solves(&self) -> u64 {
        self.line_solves.get()
    }

    /// Of [`WorkCounters::line_solves`], those with a leaf whose pass stopped at its bound.
    /// Not the fork's.
    #[must_use]
    pub fn line_solves_at_limit(&self) -> u64 {
        self.line_solves_at_limit.get()
    }

    /// Line/surface solves that took the certified pass's search their operation had made
    /// on the same inputs (`certified_line::LinePasses`) instead of searching: not counted
    /// in [`WorkCounters::line_solves`]. Not the fork's.
    #[must_use]
    pub fn line_searches_reused(&self) -> u64 {
        self.line_searches_reused.get()
    }

    /// Caches of the source curve that the edge loops of a curve classification built
    /// (`CurveClassification::intersect_edges` and `intersect_edges_mut`): one for a loop
    /// whose insertions left the curve as it was, one more after each insertion that
    /// could have edited it. Not the fork's.
    #[must_use]
    pub fn edge_source_caches_built(&self) -> u64 {
        self.edge_source_caches_built.get()
    }

    /// Components of what the certified passes of a solve kept (`certified_line`,
    /// "Components"), over all solves. Not the fork's.
    #[must_use]
    pub fn line_components(&self) -> u64 {
        self.line_components.get()
    }

    /// Culled strips the certified line pass enclosed: leaves and subtrees the traversal
    /// culled by the line's distance or parameter (`certified_line`, "Culled strips"). Not
    /// the fork's.
    #[must_use]
    pub fn line_strips(&self) -> u64 {
        self.line_strips.get()
    }

    /// Enclosures the culled strips made, over all strips. Not the fork's.
    #[must_use]
    pub fn line_strip_boxes(&self) -> u64 {
        self.line_strip_boxes.get()
    }

    /// Culled strips that ran out of their budget, keeping what they left undecided. Not the
    /// fork's.
    #[must_use]
    pub fn line_strips_at_limit(&self) -> u64 {
        self.line_strips_at_limit.get()
    }

    /// Side enclosures the solves' drops made (`certified_line`, "The drop"). Not the
    /// fork's.
    #[must_use]
    pub fn line_drop_enclosures(&self) -> u64 {
        self.line_drop_enclosures.get()
    }

    /// Boxes with no root the solves' drops proved farther than the tolerance and dropped.
    /// Not the fork's.
    #[must_use]
    pub fn line_boxes_dropped(&self) -> u64 {
        self.line_boxes_dropped.get()
    }

    /// Of [`WorkCounters::line_boxes_dropped`], those in sets that read another leaf's
    /// records across a leaf's border. Not the fork's.
    #[must_use]
    pub fn line_boxes_dropped_across(&self) -> u64 {
        self.line_boxes_dropped_across.get()
    }

    /// Curved intersection pieces classified as running along a face edge
    /// (`CurveClassification::classify_edge_interval`, WR-305): each one certified within the
    /// intersection tolerance of it as a whole (`curve_runs_along`, or the worst-first bound of
    /// #18065). Not the fork's (a test's witness that a body reaches the
    /// certificate).
    #[must_use]
    pub fn curved_edge_runs(&self) -> u64 {
        self.curved_edge_runs.get()
    }

    /// Procedural blends recertified as a record's faces got their definitions back
    /// (`surface::procedural_blend::convert::definition_surface`): each certificate that
    /// ran, not each blend [`Kernel::certificates`] answered. Not the fork's (a test's
    /// witness that an unchanged blend is certified once, #17640).
    #[must_use]
    pub fn blends_recertified(&self) -> u64 {
        self.blends_recertified.get()
    }

    /// Face vertices a curve being classified on a face is solved against (the drops of
    /// `CurveClassification::intersect_vertices_in`): each vertex not passed over as out of
    /// the curve's reach. Not the fork's.
    #[must_use]
    pub fn vertex_drops(&self) -> u64 {
        self.vertex_drops.get()
    }

    /// Edges and vertices of a face asked whether they are a seam or a pole of it while a
    /// face intersection classifies its curves on the face (docs/booleans.md, "Seams and
    /// poles"): each edge [`crate::topology::edge::face_on_both_sides`] is asked about and
    /// each vertex [`crate::topology::vertex::inside_face`] is asked about, for a curve's
    /// boundary edges and vertices, its reach and the face's own seam. A face without a
    /// seam has no pole either, so once its edges are found to hold none, its curves skip
    /// both questions until the B-rep changes. Not the fork's (#18705).
    #[must_use]
    pub fn seam_tests(&self) -> u64 {
        self.seam_tests.get()
    }

    /// Vertices of a face that a curve classified on it is tried against: every one of the
    /// face's, or those near the curve where a search of the face's boundary is kept from one
    /// curve to the next ([`crate::query::face::p2::FaceClassifyCaches`]). Not the fork's
    /// (#36542).
    #[must_use]
    pub fn boundary_vertices_classified(&self) -> u64 {
        self.boundary_vertices_classified.get()
    }

    /// Searches built over the vertices and edges of a face with many of them, for the curves
    /// classified on it (`query::face::p2::FaceBoundaryIndex`). Not the fork's (#36542).
    #[must_use]
    pub fn face_boundary_searches(&self) -> u64 {
        self.face_boundary_searches.get()
    }

    /// Stretches a curve intersection certified to keep its two curves within the
    /// tolerance, from a point solution to an end of either curve, to learn whether the
    /// solution moves to that end (`move_contacts_to_curve_ends`): each certificate
    /// subdivides the stretch. The count grows with the point solutions near an end, so
    /// two curves that coincide within the tolerance along many turns, crossing at
    /// thousands of points, show here. Not the fork's.
    #[must_use]
    pub fn contact_stretch_certifications(&self) -> u64 {
        self.contact_stretch_certifications.get()
    }

    /// UV trim curves built for an edge use
    /// (`topology::edgeuse::p3::create_uv_trim_curve`): each build, whether it
    /// attaches its curve or fails. Not the fork's (#21105).
    #[must_use]
    pub fn uv_trim_builds(&self) -> u64 {
        self.uv_trim_builds.get()
    }

    /// Moved edges a curved trim extension took on its measured gaps alone
    /// (`topology::brep::trim_extend::curved`): their distance from the surface could not be
    /// enclosed (a procedural blend's net only approximates the surface; a surface with no
    /// net), so nothing bounds it between the points measured. Not the fork's.
    #[must_use]
    pub fn moved_edges_unproved(&self) -> u64 {
        self.moved_edges_unproved.get()
    }

    /// Certified bounds on a new UV trim's distance from its edge
    /// (`topology::edgeuse::p3::trim_deviation_bound`, and its same-parameter form
    /// `trim_same_parameter_deviation_bound` that gates a boolean's carried trims): each
    /// bisection the bound starts, the costly part of building a trim. Not the fork's (#21105).
    #[must_use]
    pub fn trim_deviation_bounds(&self) -> u64 {
        self.trim_deviation_bounds.get()
    }

    /// Points a boolean's imprint classifies on the two faces a face was just split into,
    /// to tell which of them a definition still to be imprinted lies on
    /// (`ProtoTopologyManager::update_faces`): one for each classification past the faces'
    /// domain boxes. Upstream's `UpdateFaces` also classified every coincident proto edge
    /// of every proto face on the split face, at every split of it, which grew with the
    /// cube of the coincident edges of a union of crossing strips on one plane. Not the
    /// fork's.
    #[must_use]
    pub fn split_face_classifications(&self) -> u64 {
        self.split_face_classifications.get()
    }

    /// Those of [`Self::split_face_classifications`] made against every loop of one of the two
    /// faces: a point on the edge between them needs that on the small one alone, not on a plate
    /// with a thousand holes the small one was split off. Not the fork's.
    #[must_use]
    pub fn split_child_classifications(&self) -> u64 {
        self.split_child_classifications.get()
    }

    /// Definitions still to be imprinted, or imprinted already, that a boolean's imprint
    /// looks at to tell which of the two faces a face was just split into they lie on
    /// (`ProtoTopologyManager::update_faces`): the ones that split can move, not every one of
    /// the boolean (tangency-labs/solidcraft#35333). Not the fork's.
    #[must_use]
    pub fn split_face_definitions(&self) -> u64 {
        self.split_face_definitions.get()
    }

    /// Pairs of faces, one of each operand, a boolean compares to tell whether the one is a
    /// hairline strip or band of the other (`boolean::wall_strips`): neither the pairs that the
    /// kinds and directions of their surfaces rule out, nor two cylinders, which their axes and
    /// radii alone tell apart (tangency-labs/solidcraft#35333). Not the fork's.
    #[must_use]
    pub fn strip_face_pairs(&self) -> u64 {
        self.strip_face_pairs.get()
    }

    /// Points a fillet's split-face update classifies on the two faces a target face was
    /// split into (`SmFilletVertex::UpdateSplitFace`, `SmFilletEdge::ShouldSwapFaces`): one
    /// for each vertex or rail the update reaches that is not proved apart from the
    /// split-off face (#2811). Not the fork's.
    #[must_use]
    pub fn fillet_split_face_classifications(&self) -> u64 {
        self.fillet_split_face_classifications.get()
    }

    /// Pairs of faces of the two B-reps a boolean intersected (`FaceIntersect`): the
    /// pairs of [`WorkCounters::face_pairs`] that neither the box test nor the exact tests
    /// of `intersect_topology` showed apart: a planar face's plane, the edges of two planar
    /// faces near each other's plane, the spans of a curved face's control net. Not the
    /// fork's.
    #[must_use]
    pub fn face_intersections(&self) -> u64 {
        self.face_intersections.get()
    }

    /// Same-parameter bounds on a carried trim's distance from its edge
    /// (`query::curve_surface_gap::trim_same_parameter_gap_bound_within`, which gates a
    /// boolean's carried trims) that the trim's structure did not answer at once, so that its
    /// bisection ran: the costly ones. Not the fork's (#22034).
    #[must_use]
    pub fn same_parameter_bisections(&self) -> u64 {
        self.same_parameter_bisections.get()
    }

    /// Bounds on a trim's distance from its edge as sets
    /// (`query::curve_surface_gap::trim_image_gap_bound_within`, which the stitch's and a
    /// move's trim covers take) that the trim's structure did not answer at once, so that
    /// their bisection ran: the costly ones. Not the fork's.
    #[must_use]
    pub fn fitted_trim_bisections(&self) -> u64 {
        self.fitted_trim_bisections.get()
    }

    /// Enclosures of a cone's (or cylinder's) net against the cone as it evaluates its points
    /// (`query::curve_surface_gap::cone_residual::cone_net_residual_within`, the residual every
    /// bound of a trim or curve on the face adds): the sweeps actually run, not the answers the
    /// kernel's certificates gave back. Not the fork's (#21609).
    #[must_use]
    pub fn cone_net_residuals(&self) -> u64 {
        self.cone_net_residuals.get()
    }

    /// Pieces of a cone net's sweep partition bounded by bisection inside those enclosures:
    /// the pieces actually bisected, not the ones whose kept bound was read back. Not the
    /// fork's.
    #[must_use]
    pub fn cone_residual_pieces(&self) -> u64 {
        self.cone_residual_pieces.get()
    }

    /// Bounds of single pieces taken in those bisections (each piece and each half bounded).
    /// Not the fork's.
    #[must_use]
    pub fn cone_residual_evaluations(&self) -> u64 {
        self.cone_residual_evaluations.get()
    }

    /// Intersections of a convex blend's section with a face of the part, run to learn whether
    /// the blend cuts the part or breaks through it
    /// (`blend::fillet_executive::session::band_cuts`). Not the fork's (#21434).
    #[must_use]
    pub fn band_face_solves(&self) -> u64 {
        self.band_face_solves.get()
    }

    /// Intersections of an edge of the part with a station's plane, run to learn whether a
    /// convex blend cuts the part (`blend::fillet_executive::session::band_cuts`). Not the
    /// fork's (#21434).
    #[must_use]
    pub fn band_edge_solves(&self) -> u64 {
        self.band_edge_solves.get()
    }

    /// Pairs of rails of two blends on one face whose points the band check samples to learn
    /// whether one rail lies in the other's band
    /// (`blend::fillet_executive::session::SessionObjects::geometry_bands_clear_other_rails`):
    /// those its boxes do not prove apart. Not the fork's (#13611).
    #[must_use]
    pub fn band_pairs_sampled(&self) -> u64 {
        self.band_pairs_sampled.get()
    }

    /// Edges asked whether the faces beside them meet tangentially, for a blend's rail to
    /// roll over them (`blend::fillet_solver::test_manifold_tangent_rollover`). Not the
    /// fork's (#6478).
    #[must_use]
    pub fn tangent_rollover_tests(&self) -> u64 {
        self.tangent_rollover_tests.get()
    }

    /// Records a blend's face shrinks and solver faces visited to give every object of the
    /// fillet body a notification record before their edits (`seed_records`). Not the fork's
    /// (#6478).
    #[must_use]
    pub fn fillet_record_visits(&self) -> u64 {
        self.fillet_record_visits.get()
    }

    /// Edges of the faces beside a blend's rounds that its roll-over pass listed to find the
    /// smooth edges a rail may roll over. Not the fork's (#6478).
    #[must_use]
    pub fn rollover_edge_visits(&self) -> u64 {
        self.rollover_edge_visits.get()
    }

    /// Points at which a blend measured how far the faces beside an edge turn, to find the
    /// creases a contact may roll past before any round is built. Not the fork's.
    #[must_use]
    pub fn crease_turn_stations(&self) -> u64 {
        self.crease_turn_stations.get()
    }

    /// Copies of the whole body a blend's roll-over pass made for its concavity tests. Not the fork's.
    #[must_use]
    pub fn rollover_body_copies(&self) -> u64 {
        self.rollover_body_copies.get()
    }

    /// Middles of a blend's sections classified against the part, to tell whether the blend
    /// takes all of it. Not the fork's.
    #[must_use]
    pub fn band_middles_classified(&self) -> u64 {
        self.band_middles_classified.get()
    }

    /// Pairs of bands on one face searched along their edges for the size at which they meet. Not the fork's.
    #[must_use]
    pub fn band_meet_searches(&self) -> u64 {
        self.band_meet_searches.get()
    }

    /// Asked vertices a shell's meeting walk read to know whether every one is joined to its
    /// start (`topology_traverser::shell_meeting_walk`). Not the fork's (#6478).
    #[must_use]
    pub fn meeting_target_reads(&self) -> u64 {
        self.meeting_target_reads.get()
    }

    /// Shells made of a whole body (`offset::offset_executive::p2::shell_brep_simple`), built
    /// or refused: an inward shell refused for a thin feature makes one more for each step
    /// that takes features off (`offset::thin_features`), each as costly as the first. Not
    /// the fork's (solidcore#3353).
    #[must_use]
    pub fn shells(&self) -> u64 {
        self.shells.get()
    }

    /// Booleans of two B-reps run (`boolean::api_brep`'s `merge_boolean_by`, under every
    /// two-B-rep entry point): a union of many bodies runs one for each pair of operands it
    /// intersects. Not the fork's.
    #[must_use]
    pub fn booleans(&self) -> u64 {
        self.booleans.get()
    }

    /// Stretches of a crossing a face's classification left out because they run outside the
    /// face, though one end read as inside
    /// (`intersect::curve_class::p7`'s `classify_face_interval`, #37969). A difference or an
    /// intersection that left one out is asked for slivers. Not the fork's.
    #[must_use]
    pub fn crossings_outside_a_face(&self) -> u64 {
        self.crossings_outside_a_face.get()
    }

    /// Whole cylinder walls moved by a ring and committed
    /// (`topology::brep::local_operation::offset_complete_cylinder`, #27064): the ring's
    /// Boolean ran and its result passed the local operation's final gate; a call that is then
    /// not kept (cancelled, out of fuel, refused) puts the count back
    /// ([`WorkCounters::set_cylinder_rings`]). Not the fork's.
    #[must_use]
    pub fn cylinder_rings(&self) -> u64 {
        self.cylinder_rings.get()
    }

    /// Offset mates an offset lists for the work ahead on the kept workers
    /// (`work_out_mates_ahead`, #27064): each one an intersection its mate may take, so one its
    /// mate never makes is work for nothing. Counted as listed, before the machine decides
    /// whether any worker takes them (none where the kernel works alone, or no worker is
    /// spare), so the count is the offset's and the same on any machine, as every work counter
    /// is. Not the fork's.
    #[must_use]
    pub fn mates_worked_ahead(&self) -> u64 {
        self.mates_worked_ahead.get()
    }

    /// Unions of two solids proved apart made side by side, without a boolean
    /// (`boolean::apart::union_apart`). Not the fork's.
    #[must_use]
    pub fn apart_unions(&self) -> u64 {
        self.apart_unions.get()
    }

    /// Signs of a closed body's volume decided from its enclosure: the calls of
    /// `mass::enclosure::volume_sign`, the step that ends a proof that a body is valid and
    /// faces out (`topology::brep::valid_and_outward_failure`), its `volume_sign_within_cells`,
    /// and `faces_volume_sign` (a closed shell's part, as a record's cavities are read). Not
    /// the fork's.
    #[must_use]
    pub fn volume_sign_decisions(&self) -> u64 {
        self.volume_sign_decisions.get()
    }

    /// Calls that test whether a support's knot line turns while placing a blend's
    /// crossing stations.
    #[must_use]
    pub fn blend_knot_line_checks(&self) -> u64 {
        self.blend_knot_line_checks.get()
    }

    /// Bisection pieces evaluated while certifying trim-image gaps across rigid moves
    /// (`topology::edgeuse::p3::cover_moved_trims`, through `query::curve_surface_gap`),
    /// so a far-origin boolean test can catch regressions back to `MAX_PIECES` pole-trim
    /// bisections or repeated `reparametrisation` work (#22467). Not the fork's.
    #[must_use]
    pub fn move_trim_bisection_pieces(&self) -> u64 {
        self.move_trim_bisection_pieces.get()
    }

    /// Bisection pieces evaluated by the bounds of a trim's distance from its edge
    /// (`query::curve_surface_gap`'s `bound_trim_pair`: a boolean's carried trims, a moved
    /// trim's cover, a raised tolerance), so a test can check that a trim along a join of
    /// its surface's net closes in as many pieces as one beside it
    /// (tangency-labs/solidcraft#25065). Not the fork's.
    #[must_use]
    pub fn trim_bisection_pieces(&self) -> u64 {
        self.trim_bisection_pieces.get()
    }

    /// Trims a rigid move proved covered again (`topology::edgeuse::p3::cover_moved_trims`),
    /// counted per trim whose proof ran, whether its bound settled at once or bisected, so a
    /// far-origin boolean test can check that a cut proves only the trims it makes, not those
    /// of every earlier cut (#22596). Not the fork's.
    #[must_use]
    pub fn moved_trims_proved(&self) -> u64 {
        self.moved_trims_proved.get()
    }

    /// Trims a boolean carried onto an edge its intersection made on a cylinder or a torus
    /// (`boolean::merge::p2`'s `copy_uv_trim_curves_of_other_face`), each after its gap from
    /// the edge at equal parameters was proved within the edge's tolerance, so a test can
    /// check that the carry happens. Not the fork's.
    #[must_use]
    pub fn intersection_trims_carried(&self) -> u64 {
        self.intersection_trims_carried.get()
    }

    /// Tight boxes of edge curves solved
    /// (`query::edge::calculate_tight_bounding_box`, for an edge whose curve's loose box
    /// is not already inside its vertices' box), so a test can check that a B-rep's tight
    /// box does not solve an edge again for each planar face on it. Not the fork's.
    #[must_use]
    pub fn edge_tight_box_solves(&self) -> u64 {
        self.edge_tight_box_solves.get()
    }

    /// Uncached edge/face gap evaluations (`topology::edgeuse::p1::calc_max_edge_face_gap`)
    /// performed by `topology::edgeuse::p3::fit_tolerance` (#20158). Not the fork's.
    #[must_use]
    pub fn fit_gap_calcs(&self) -> u64 {
        self.fit_gap_calcs.get()
    }

    /// Largest edge/face gap samples taken anew (not read from the kernel's fit-gap memo), by
    /// the walk of a check or tolerance update or by its prewarm beside it, so a test can check
    /// that each is taken once.
    #[must_use]
    pub fn edge_face_gap_samples(&self) -> u64 {
        self.edge_face_gap_samples.get()
    }

    /// Ball sections solved square to a blended edge
    /// (`blend::fillet_executive::session::ball_regular::ball_section_at`), so a test can
    /// check how many the refusals before a blend's construction solve per edge. Not the
    /// fork's (#21435).
    #[must_use]
    pub fn ball_sections(&self) -> u64 {
        self.ball_sections.get()
    }

    /// Edges, edge uses and faces asked whether an edit bound their geometry under its
    /// kernel identities, at its end (`topology::brep::p3::kernel_named_edit`): those
    /// written since the B-rep's last such rebind, or all of a B-rep without that log, so a
    /// stitch's glues each ask what they wrote, not the whole body (#13844). Not the fork's.
    #[must_use]
    pub fn geometry_owner_visits(&self) -> u64 {
        self.geometry_owner_visits.get()
    }

    /// Full passes to give missing weights a value in measured surface control-point edits.
    #[must_use]
    pub fn surface_control_net_weight_passes(&self) -> u64 {
        self.surface_control_net_weight_passes.get()
    }

    /// Rounds that fit Bézier patches to a rational starter surface.
    #[must_use]
    pub fn rational_surface_approximation_rounds(&self) -> u64 {
        self.rational_surface_approximation_rounds.get()
    }

    /// Whole copies of a surface cache (its tree, patches and surface) made for the solves
    /// of a surface/surface intersection's boundary start points
    /// (`SurfaceIntersector::find_boundary_start_points`), which upstream runs on the
    /// surface's one cache: each a pass over the surface's whole decomposition. Not the
    /// fork's (#26359).
    #[must_use]
    pub fn boundary_solve_cache_copies(&self) -> u64 {
        self.boundary_solve_cache_copies.get()
    }

    /// Builds of the surface decomposition a trimmed surface cache starts from
    /// (`SmSurfaceCache::BuildTree` for a derived cache): each a pass over the surface's
    /// whole net, before any face boundary is implanted. One the surface's memo answers
    /// (`BaseTreeMemo`) is not counted. Not the fork's (#26359).
    #[must_use]
    pub fn derived_cache_tree_builds(&self) -> u64 {
        self.derived_cache_tree_builds.get()
    }

    /// Face trim domains a fillet's split worked out from the face's trim curves, to classify
    /// points on the two faces of a split (#6478): a split keeps each face's domain for all
    /// its classifications, so this grows with the faces split, not with the points.
    #[must_use]
    pub fn face_trim_domains(&self) -> u64 {
        self.face_trim_domains.get()
    }

    /// Snapshots of a skin's B-rep that its pass making flat walls planes took
    /// (`flat_walls_as_planes`, #32999): one for the pass when every flat wall is replaced, so
    /// this grows with the skins made, not with their walls. Not the fork's.
    #[must_use]
    pub fn flat_wall_snapshots(&self) -> u64 {
        self.flat_wall_snapshots.get()
    }

    /// Candidate edits the partial-coincidence heal tried so that it could roll them back if
    /// refused (`heal::partial_coincidence`'s rollback guard). A candidate its certification
    /// refuses is not tried (#32995): with a copy of the B-rep each, the heal grew with the
    /// candidates times the body's size. Not the fork's.
    #[must_use]
    pub fn heal_candidate_snapshots(&self) -> u64 {
        self.heal_candidate_snapshots.get()
    }

    /// Records (topology and its geometry, and the notification records) copied so that a
    /// refused heal edit could be put back (`Brep::with_undo_log`): those the edit wrote.
    /// With a copy of the whole B-rep for each edit, the heal grew with its edits times the
    /// body's size (#36256). Not the fork's.
    #[must_use]
    pub fn heal_undo_records(&self) -> u64 {
        self.heal_undo_records.get()
    }

    /// Checks of a B-rep as it was before a candidate edit of the partial-coincidence heal
    /// (its local check, loop crossings and seams), made only for an edit that is kept up to
    /// them (#32995). Not the fork's.
    #[must_use]
    pub fn heal_candidate_checks(&self) -> u64 {
        self.heal_candidate_checks.get()
    }

    /// UV trims the partial-coincidence heal went to plan a cut of degenerate spans for. The
    /// plan of a trim of a single span ends at once; one that finds a span to cut costs its
    /// certified bounds. Not the fork's.
    #[must_use]
    pub fn trim_pole_cut_plans(&self) -> u64 {
        self.trim_pole_cut_plans.get()
    }

    /// Lines intersected with a face to tell which side of a shell is its inside
    /// ([`is_inner_shell`](crate::topology::topology_traverser::is_inner_shell),
    /// SolidCraft#36481). Not the fork's.
    #[must_use]
    pub fn inner_shell_ray_solves(&self) -> u64 {
        self.inner_shell_ray_solves.get()
    }

    /// Edge pieces a local operation's reach proof bounded where a quadric meets a net
    /// (`offset_executive::reach::quadric_net_piece`): each one a section proof against the
    /// net, so a test can check how finely such an edge was halved (#34959). Not the fork's.
    #[must_use]
    pub fn reach_net_sections(&self) -> u64 {
        self.reach_net_sections.get()
    }

    /// Crossing curves collapsed to a touch by the proved `#2412` cap enclosure
    /// (`topology::face::cap_enclosure`).
    #[must_use]
    pub fn cap_enclosure_collapsed(&self) -> u64 {
        self.cap_enclosure_collapsed.get()
    }

    /// Crossing curves proved to remain crossings (or cut by a trim boundary) by the `#2412`
    /// cap enclosure (`topology::face::cap_enclosure`).
    #[must_use]
    pub fn cap_enclosure_proved_crossing(&self) -> u64 {
        self.cap_enclosure_proved_crossing.get()
    }

    /// Supported-pair crossing curves where the `#2412` cap enclosure could neither prove
    /// collapse nor prove crossing (budget exhausted, straddling tolerance band, or failed
    /// geometric query; kept as crossings).
    #[must_use]
    pub fn cap_enclosure_undecided(&self) -> u64 {
        self.cap_enclosure_undecided.get()
    }

    /// Zeroes every count (`SmWorkCounters::Reset`).
    pub fn reset(&self) {
        self.face_pairs.set(0);
        self.ssi_leaf_pairs_apart.set(0);
        self.ssi_apart_pieces.set(0);
        self.ssi_starts_skipped.set(0);
        self.ssi_starts_solved.set(0);
        self.loops_classified.set(0);
        self.loop_samples.set(0);
        self.wall_body_copies.set(0);
        self.keep_feature_creases.set(0);
        self.keep_feature_edge_drops.set(0);
        self.proto_edge_intersections.set(0);
        self.shell_traversal_faces.set(0);
        self.proto_vertex_point_solves.set(0);
        self.merge_record_visits.set(0);
        self.infinite_region_searches.set(0);
        self.face_extreme_control_points.set(0);
        self.feet_tm_coefficients.set(0);
        self.mass_iso_evaluations.set(0);
        self.mass_iso_surface_reads.set(0);
        self.mass_closure_evaluations.set(0);
        self.mass_turned_passes.set(0);
        self.coincident_curves_classified.set(0);
        self.coincidence_direction_tests.set(0);
        self.containment_edge_drops.set(0);
        self.loop_walks.set(0);
        self.loop_walk_edge_uses.set(0);
        self.loop_walk_candidates.set(0);
        self.target_record_seedings.set(0);
        self.classification_snapshots.set(0);
        self.orient_boxes.set(0);
        self.ball_certified_roots.set(0);
        self.line_scratch_boxes.set(0);
        self.line_roots_added.set(0);
        self.line_leaves_not_run.set(0);
        self.line_leaves_finished.set(0);
        self.line_leaves_at_limit.set(0);
        self.line_roots_unshown.set(0);
        self.line_exclusion_boxes.set(0);
        self.line_exclusions_out_of_budget.set(0);
        self.line_solves.set(0);
        self.line_solves_at_limit.set(0);
        self.line_searches_reused.set(0);
        self.edge_source_caches_built.set(0);
        self.line_components.set(0);
        self.line_strips.set(0);
        self.line_strip_boxes.set(0);
        self.line_strips_at_limit.set(0);
        self.line_drop_enclosures.set(0);
        self.line_boxes_dropped.set(0);
        self.line_boxes_dropped_across.set(0);
        self.curved_edge_runs.set(0);
        self.blends_recertified.set(0);
        self.vertex_drops.set(0);
        self.seam_tests.set(0);
        self.boundary_vertices_classified.set(0);
        self.face_boundary_searches.set(0);
        self.contact_stretch_certifications.set(0);
        self.uv_trim_builds.set(0);
        self.moved_edges_unproved.set(0);
        self.trim_deviation_bounds.set(0);
        self.split_face_classifications.set(0);
        self.split_child_classifications.set(0);
        self.split_face_definitions.set(0);
        self.strip_face_pairs.set(0);
        self.fillet_split_face_classifications.set(0);
        self.face_intersections.set(0);
        self.same_parameter_bisections.set(0);
        self.fitted_trim_bisections.set(0);
        self.cone_net_residuals.set(0);
        self.cone_residual_pieces.set(0);
        self.cone_residual_evaluations.set(0);
        self.band_face_solves.set(0);
        self.band_edge_solves.set(0);
        self.band_pairs_sampled.set(0);
        self.tangent_rollover_tests.set(0);
        self.fillet_record_visits.set(0);
        self.rollover_edge_visits.set(0);
        self.crease_turn_stations.set(0);
        self.rollover_body_copies.set(0);
        self.band_middles_classified.set(0);
        self.band_meet_searches.set(0);
        self.meeting_target_reads.set(0);
        self.shells.set(0);
        self.booleans.set(0);
        self.crossings_outside_a_face.set(0);
        self.cylinder_rings.set(0);
        self.mates_worked_ahead.set(0);
        self.apart_unions.set(0);
        self.volume_sign_decisions.set(0);
        self.move_trim_bisection_pieces.set(0);
        self.trim_bisection_pieces.set(0);
        self.moved_trims_proved.set(0);
        self.intersection_trims_carried.set(0);
        self.edge_tight_box_solves.set(0);
        self.fit_gap_calcs.set(0);
        self.edge_face_gap_samples.set(0);
        self.ball_sections.set(0);
        self.geometry_owner_visits.set(0);
        self.blend_knot_line_checks.set(0);
        self.surface_control_net_weight_passes.set(0);
        self.rational_surface_approximation_rounds.set(0);
        self.boundary_solve_cache_copies.set(0);
        self.derived_cache_tree_builds.set(0);
        self.face_trim_domains.set(0);
        self.flat_wall_snapshots.set(0);
        self.heal_candidate_snapshots.set(0);
        self.heal_undo_records.set(0);
        self.heal_candidate_checks.set(0);
        self.trim_pole_cut_plans.set(0);
        self.inner_shell_ray_solves.set(0);
        self.reach_net_sections.set(0);
        self.cap_enclosure_collapsed.set(0);
        self.cap_enclosure_proved_crossing.set(0);
        self.cap_enclosure_undecided.set(0);
    }

    /// Counts one solve of an edge curve's tight box.
    pub(crate) fn add_edge_tight_box_solve(&self) {
        self.edge_tight_box_solves
            .set(self.edge_tight_box_solves.get().saturating_add(1));
    }

    /// Counts one trim a rigid move proved covered again.
    pub(crate) fn add_moved_trim_proved(&self) {
        self.moved_trims_proved
            .set(self.moved_trims_proved.get().saturating_add(1));
    }

    /// Counts one trim carried onto an intersection edge on a cylinder or a torus.
    pub(crate) fn add_intersection_trim_carried(&self) {
        self.intersection_trims_carried
            .set(self.intersection_trims_carried.get().saturating_add(1));
    }

    /// Counts `pieces` bisection pieces evaluated while certifying a moved trim's gap.
    pub(crate) fn add_move_trim_bisection_pieces(&self, pieces: u64) {
        self.move_trim_bisection_pieces
            .set(self.move_trim_bisection_pieces.get().saturating_add(pieces));
    }

    /// Counts `pieces` bisection pieces evaluated while bounding a trim's distance from its
    /// edge.
    pub(crate) fn add_trim_bisection_pieces(&self, pieces: u64) {
        self.trim_bisection_pieces
            .set(self.trim_bisection_pieces.get().saturating_add(pieces));
    }

    /// Counts one ball section solved square to a blended edge.
    pub fn add_ball_section(&self) {
        self.ball_sections
            .set(self.ball_sections.get().saturating_add(1));
    }

    /// Counts one cap collapsed to a touch by `topology::face::cap_enclosure`.
    pub(crate) fn add_cap_enclosure_collapsed(&self) {
        self.cap_enclosure_collapsed
            .set(self.cap_enclosure_collapsed.get().saturating_add(1));
    }

    /// Counts one cap proved to stay a crossing by `topology::face::cap_enclosure`.
    pub(crate) fn add_cap_enclosure_proved_crossing(&self) {
        self.cap_enclosure_proved_crossing
            .set(self.cap_enclosure_proved_crossing.get().saturating_add(1));
    }

    /// Counts one supported-pair cap that `topology::face::cap_enclosure` could not decide.
    pub(crate) fn add_cap_enclosure_undecided(&self) {
        self.cap_enclosure_undecided
            .set(self.cap_enclosure_undecided.get().saturating_add(1));
    }

    /// Counts one uncached edge/face gap calculation inside `fit_tolerance`.
    pub(crate) fn add_fit_gap_calc(&self) {
        self.fit_gap_calcs
            .set(self.fit_gap_calcs.get().saturating_add(1));
    }

    /// Counts one largest edge/face gap sample taken anew.
    pub(crate) fn add_edge_face_gap_sample(&self) {
        self.edge_face_gap_samples
            .set(self.edge_face_gap_samples.get().saturating_add(1));
    }

    /// Counts one intersection of a blend's section with a face.
    pub fn add_band_face_solve(&self) {
        self.band_face_solves
            .set(self.band_face_solves.get().saturating_add(1));
    }

    /// Counts one intersection of an edge with a station's plane.
    pub fn add_band_edge_solve(&self) {
        self.band_edge_solves
            .set(self.band_edge_solves.get().saturating_add(1));
    }

    /// Counts one pair of rails the band check samples.
    pub fn add_band_pair_sampled(&self) {
        self.band_pairs_sampled
            .set(self.band_pairs_sampled.get().saturating_add(1));
    }

    /// Counts one edge asked whether a rail may roll over it.
    pub fn add_tangent_rollover_test(&self) {
        self.tangent_rollover_tests
            .set(self.tangent_rollover_tests.get().saturating_add(1));
    }

    /// Counts `visits` records a blend's seeding before an edit visited.
    pub fn add_fillet_record_visits(&self, visits: u64) {
        self.fillet_record_visits
            .set(self.fillet_record_visits.get().saturating_add(visits));
    }

    /// Counts `edges` listed by a blend's roll-over pass.
    pub fn add_rollover_edge_visits(&self, edges: u64) {
        self.rollover_edge_visits
            .set(self.rollover_edge_visits.get().saturating_add(edges));
    }

    /// Counts one point of a crease measured by a blend.
    pub fn add_crease_turn_station(&self) {
        self.crease_turn_stations
            .set(self.crease_turn_stations.get().saturating_add(1));
    }

    /// Counts one copy of the body by a blend's roll-over pass.
    pub fn add_rollover_body_copy(&self) {
        self.rollover_body_copies
            .set(self.rollover_body_copies.get().saturating_add(1));
    }

    /// Counts one section's middle classified against the part.
    pub fn add_band_middle_classified(&self) {
        self.band_middles_classified
            .set(self.band_middles_classified.get().saturating_add(1));
    }

    /// Counts one pair of bands searched for the size at which they meet.
    pub fn add_band_meet_search(&self) {
        self.band_meet_searches
            .set(self.band_meet_searches.get().saturating_add(1));
    }

    /// Counts `reads` of asked vertices by a meeting walk.
    pub(crate) fn add_meeting_target_reads(&self, reads: usize) {
        self.meeting_target_reads.set(
            self.meeting_target_reads
                .get()
                .saturating_add(u64::try_from(reads).unwrap_or(u64::MAX)),
        );
    }

    /// Counts one shell of a whole body.
    pub fn add_shell(&self) {
        self.shells.set(self.shells.get().saturating_add(1));
    }

    /// Counts one boolean of two B-reps.
    pub(crate) fn add_boolean(&self) {
        self.booleans.set(self.booleans.get().saturating_add(1));
    }

    /// Counts one stretch of a crossing left out for running outside a face
    /// ([`WorkCounters::crossings_outside_a_face`]).
    pub(crate) fn add_crossing_outside_a_face(&self) {
        self.crossings_outside_a_face
            .set(self.crossings_outside_a_face.get().saturating_add(1));
    }

    /// Counts one cylinder wall moved by a ring and committed.
    pub fn add_cylinder_ring(&self) {
        self.cylinder_rings
            .set(self.cylinder_rings.get().saturating_add(1));
    }

    /// Puts the count of [`WorkCounters::cylinder_rings`] back to `n`, taken before a call
    /// whose edit was then not kept: its ring was rolled back with the body.
    pub fn set_cylinder_rings(&self, n: u64) {
        self.cylinder_rings.set(n);
    }

    /// Counts `n` offset mates worked out ahead.
    pub fn add_mates_worked_ahead(&self, n: usize) {
        let n = u64::try_from(n).unwrap_or(u64::MAX);
        self.mates_worked_ahead
            .set(self.mates_worked_ahead.get().saturating_add(n));
    }

    /// Counts one union of two solids made side by side.
    pub(crate) fn add_apart_union(&self) {
        self.apart_unions
            .set(self.apart_unions.get().saturating_add(1));
    }

    /// Counts one sign of a closed body's volume decided.
    pub(crate) fn add_volume_sign_decision(&self) {
        self.volume_sign_decisions
            .set(self.volume_sign_decisions.get().saturating_add(1));
    }

    /// Counts one support knot-line check in the blend's crossing-station walk.
    pub(crate) fn add_blend_knot_line_check(&self) {
        self.blend_knot_line_checks
            .set(self.blend_knot_line_checks.get().saturating_add(1));
    }

    /// Counts one UV trim curve built.
    pub(crate) fn add_uv_trim_build(&self) {
        self.uv_trim_builds
            .set(self.uv_trim_builds.get().saturating_add(1));
    }

    /// Counts one moved edge taken on its measured gaps alone.
    pub(crate) fn add_moved_edge_unproved(&self) {
        self.moved_edges_unproved
            .set(self.moved_edges_unproved.get().saturating_add(1));
    }

    /// Counts one certified bound on a trim's distance from its edge.
    pub(crate) fn add_trim_deviation_bound(&self) {
        self.trim_deviation_bounds
            .set(self.trim_deviation_bounds.get().saturating_add(1));
    }

    /// Counts one point classified on the two faces a face was split into.
    pub(crate) fn add_split_face_classification(&self) {
        self.split_face_classifications
            .set(self.split_face_classifications.get().saturating_add(1));
    }

    /// Counts one point classified by every loop of one of the faces a face was split into.
    pub(crate) fn add_split_child_classification(&self) {
        self.split_child_classifications
            .set(self.split_child_classifications.get().saturating_add(1));
    }

    /// Counts one definition looked at after a face was split into two.
    pub(crate) fn add_split_face_definition(&self) {
        self.split_face_definitions
            .set(self.split_face_definitions.get().saturating_add(1));
    }

    /// Counts one pair of faces compared by the hairline strip check.
    pub(crate) fn add_strip_face_pair(&self) {
        self.strip_face_pairs
            .set(self.strip_face_pairs.get().saturating_add(1));
    }

    /// Counts one point a fillet's split-face update classifies on the two faces a
    /// target face was split into.
    pub fn add_fillet_split_face_classification(&self) {
        self.fillet_split_face_classifications.set(
            self.fillet_split_face_classifications
                .get()
                .saturating_add(1),
        );
    }

    /// Counts one pair of faces intersected.
    pub(crate) fn add_face_intersection(&self) {
        self.face_intersections
            .set(self.face_intersections.get().saturating_add(1));
    }

    /// Counts one same-parameter bound that runs its bisection.
    pub(crate) fn add_same_parameter_bisection(&self) {
        self.same_parameter_bisections
            .set(self.same_parameter_bisections.get().saturating_add(1));
    }

    /// Counts one trim bound as sets that runs its bisection.
    pub(crate) fn add_fitted_trim_bisection(&self) {
        self.fitted_trim_bisections
            .set(self.fitted_trim_bisections.get().saturating_add(1));
    }

    /// Counts one enclosure of a cone's net against the cone that runs its sweep.
    pub(crate) fn add_cone_net_residual(&self) {
        self.cone_net_residuals
            .set(self.cone_net_residuals.get().saturating_add(1));
    }

    /// Counts one piece of a cone net's sweep partition bisected.
    pub(crate) fn add_cone_residual_piece(&self) {
        self.cone_residual_pieces
            .set(self.cone_residual_pieces.get().saturating_add(1));
    }

    /// Counts one piece bound taken in a cone net's bisection.
    pub(crate) fn add_cone_residual_evaluation(&self) {
        self.cone_residual_evaluations
            .set(self.cone_residual_evaluations.get().saturating_add(1));
    }

    /// Counts one edge or vertex asked whether it is a seam or a pole of a face.
    pub(crate) fn add_seam_test(&self) {
        self.seam_tests.set(self.seam_tests.get().saturating_add(1));
    }

    /// Counts the `n` vertices of a face that a curve is classified against.
    pub(crate) fn add_boundary_vertices_classified(&self, n: usize) {
        let n = u64::try_from(n).unwrap_or(u64::MAX);
        let sum = self.boundary_vertices_classified.get().saturating_add(n);
        self.boundary_vertices_classified.set(sum);
    }

    /// Counts one search built over the vertices and edges of a face.
    pub(crate) fn add_face_boundary_search(&self) {
        self.face_boundary_searches
            .set(self.face_boundary_searches.get().saturating_add(1));
    }

    /// Counts one stretch certified for a contact's move to a curve end.
    pub(crate) fn add_contact_stretch_certification(&self) {
        self.contact_stretch_certifications
            .set(self.contact_stretch_certifications.get().saturating_add(1));
    }

    /// Counts one vertex a classified curve is solved against.
    pub(crate) fn add_vertex_drop(&self) {
        self.vertex_drops
            .set(self.vertex_drops.get().saturating_add(1));
    }

    /// Counts one face pair examined for intersection.
    pub(crate) fn add_face_pair(&self) {
        self.face_pairs.set(self.face_pairs.get().saturating_add(1));
    }

    /// Counts one leaf pair proved apart.
    pub(crate) fn add_ssi_leaf_pair_apart(&self) {
        self.ssi_leaf_pairs_apart
            .set(self.ssi_leaf_pairs_apart.get().saturating_add(1));
    }

    /// Counts `n` pieces measured by the leaf pair hull test.
    pub(crate) fn add_ssi_apart_pieces(&self, n: u64) {
        self.ssi_apart_pieces
            .set(self.ssi_apart_pieces.get().saturating_add(n));
    }

    /// Counts `n` start points not solved.
    pub(crate) fn add_ssi_starts_skipped(&self, n: u64) {
        self.ssi_starts_skipped
            .set(self.ssi_starts_skipped.get().saturating_add(n));
    }

    /// Counts `n` start points solved.
    pub(crate) fn add_ssi_starts_solved(&self, n: u64) {
        self.ssi_starts_solved
            .set(self.ssi_starts_solved.get().saturating_add(n));
    }

    /// Counts one inner loop classified against a new face.
    pub(crate) fn add_loop_classified(&self) {
        self.loops_classified
            .set(self.loops_classified.get().saturating_add(1));
    }

    /// Counts one point worked out on an inner loop's edge.
    pub(crate) fn add_loop_sample(&self) {
        self.loop_samples
            .set(self.loop_samples.get().saturating_add(1));
    }

    /// Counts one copy of a body keep features reads feature walls from.
    pub fn add_wall_body_copy(&self) {
        self.wall_body_copies
            .set(self.wall_body_copies.get().saturating_add(1));
    }

    /// Counts one crease keep features computes between a sheet face and a wall.
    pub fn add_keep_feature_crease(&self) {
        self.keep_feature_creases
            .set(self.keep_feature_creases.get().saturating_add(1));
    }

    /// Counts one point keep features drops on a curve to find whether an edge lies along it.
    pub fn add_keep_feature_edge_drop(&self) {
        self.keep_feature_edge_drops
            .set(self.keep_feature_edge_drops.get().saturating_add(1));
    }

    /// Counts one curve intersection of two proto edges.
    pub(crate) fn add_proto_edge_intersection(&self) {
        self.proto_edge_intersections
            .set(self.proto_edge_intersections.get().saturating_add(1));
    }

    /// Counts one face marked by a shell traversal.
    pub(crate) fn add_shell_traversal_face(&self) {
        self.shell_traversal_faces
            .set(self.shell_traversal_faces.get().saturating_add(1));
    }

    /// Counts one point solve of a proto vertex against a proto edge.
    pub(crate) fn add_proto_vertex_point_solve(&self) {
        self.proto_vertex_point_solves
            .set(self.proto_vertex_point_solves.get().saturating_add(1));
    }

    /// Counts `visits` entities an edit's geometry owner rebind asked.
    pub(crate) fn add_geometry_owner_visits(&self, visits: u64) {
        self.geometry_owner_visits
            .set(self.geometry_owner_visits.get().saturating_add(visits));
    }

    pub(crate) fn add_surface_control_net_weight_pass(&self) {
        self.surface_control_net_weight_passes.set(
            self.surface_control_net_weight_passes
                .get()
                .saturating_add(1),
        );
    }

    pub(crate) fn add_rational_surface_approximation_round(&self) {
        self.rational_surface_approximation_rounds.set(
            self.rational_surface_approximation_rounds
                .get()
                .saturating_add(1),
        );
    }

    /// Counts one whole copy of a surface cache made for a boundary start-point solve.
    pub(crate) fn add_boundary_solve_cache_copy(&self) {
        self.boundary_solve_cache_copies
            .set(self.boundary_solve_cache_copies.get().saturating_add(1));
    }

    /// Counts one build of the surface decomposition a trimmed surface cache starts from.
    pub(crate) fn add_derived_cache_tree_build(&self) {
        self.derived_cache_tree_builds
            .set(self.derived_cache_tree_builds.get().saturating_add(1));
    }

    /// Counts `visits` slots and keys visited for a list operand merge's records.
    pub(crate) fn add_merge_record_visits(&self, visits: u64) {
        self.merge_record_visits
            .set(self.merge_record_visits.get().saturating_add(visits));
    }

    /// Counts one search for a B-rep's infinite region.
    pub(crate) fn add_infinite_region_search(&self) {
        self.infinite_region_searches
            .set(self.infinite_region_searches.get().saturating_add(1));
    }

    /// Counts the control points of the net one trimmed-face extreme solve ran on.
    pub(crate) fn add_face_extreme_control_points(&self, n: u64) {
        self.face_extreme_control_points
            .set(self.face_extreme_control_points.get().saturating_add(n));
    }

    /// Counts one face trim domain worked out for a split's classifications.
    pub fn add_face_trim_domain(&self) {
        self.face_trim_domains
            .set(self.face_trim_domains.get().saturating_add(1));
    }

    /// Counts one snapshot a pass making a skin's flat walls planes took.
    pub fn add_flat_wall_snapshot(&self) {
        self.flat_wall_snapshots
            .set(self.flat_wall_snapshots.get().saturating_add(1));
    }

    /// Counts one partial-coincidence heal candidate tried under the rollback guard.
    pub(crate) fn add_heal_candidate_snapshot(&self) {
        self.heal_candidate_snapshots
            .set(self.heal_candidate_snapshots.get().saturating_add(1));
    }

    /// Counts `records` copied to be able to put back a heal edit.
    pub(crate) fn add_heal_undo_records(&self, records: usize) {
        let records = u64::try_from(records).unwrap_or(u64::MAX);
        self.heal_undo_records
            .set(self.heal_undo_records.get().saturating_add(records));
    }

    /// Counts one check of a B-rep as it was before a partial-coincidence heal candidate.
    pub(crate) fn add_heal_candidate_check(&self) {
        self.heal_candidate_checks
            .set(self.heal_candidate_checks.get().saturating_add(1));
    }

    /// Counts one plan to cut degenerate spans out of a UV trim.
    pub(crate) fn add_trim_pole_cut_plan(&self) {
        self.trim_pole_cut_plans
            .set(self.trim_pole_cut_plans.get().saturating_add(1));
    }

    /// Counts one line intersected with a face to tell which side of a shell is its inside.
    pub(crate) fn add_inner_shell_ray_solve(&self) {
        self.inner_shell_ray_solves
            .set(self.inner_shell_ray_solves.get().saturating_add(1));
    }

    /// Counts one edge piece of a local operation's reach proved where a quadric meets a net.
    pub fn add_reach_net_section(&self) {
        self.reach_net_sections
            .set(self.reach_net_sections.get().saturating_add(1));
    }

    /// Counts one evaluation of a mass-property iso-curve integrand.
    pub(crate) fn add_mass_iso_evaluation(&self) {
        self.mass_iso_evaluations
            .set(self.mass_iso_evaluations.get().saturating_add(1));
    }

    /// Counts one reading of the surface by a mass-property iso-curve integral.
    pub(crate) fn add_mass_iso_surface_read(&self) {
        self.mass_iso_surface_reads
            .set(self.mass_iso_surface_reads.get().saturating_add(1));
    }

    /// Counts one evaluation of a mass-property closure strip's integrand.
    pub(crate) fn add_mass_closure_evaluation(&self) {
        self.mass_closure_evaluations
            .set(self.mass_closure_evaluations.get().saturating_add(1));
    }

    /// Counts one body measured again turned ([`WorkCounters::mass_turned_passes`]).
    pub(crate) fn add_mass_turned_pass(&self) {
        self.mass_turned_passes
            .set(self.mass_turned_passes.get().saturating_add(1));
    }

    /// Every counter, in the order the struct declares them ([`Counted`] names them by it).
    fn cells(&self) -> [&Cell<u64>; COUNTERS] {
        // every counter, by name: a new counter must be added here to compile
        let Self {
            face_pairs,
            ssi_leaf_pairs_apart,
            ssi_apart_pieces,
            ssi_starts_skipped,
            ssi_starts_solved,
            loops_classified,
            loop_samples,
            wall_body_copies,
            keep_feature_creases,
            keep_feature_edge_drops,
            proto_edge_intersections,
            shell_traversal_faces,
            proto_vertex_point_solves,
            merge_record_visits,
            infinite_region_searches,
            face_extreme_control_points,
            feet_tm_coefficients,
            mass_iso_evaluations,
            mass_iso_surface_reads,
            mass_closure_evaluations,
            mass_turned_passes,
            coincident_curves_classified,
            coincidence_direction_tests,
            containment_edge_drops,
            loop_walks,
            loop_walk_edge_uses,
            loop_walk_candidates,
            target_record_seedings,
            classification_snapshots,
            orient_boxes,
            ball_certified_roots,
            curved_edge_runs,
            blends_recertified,
            vertex_drops,
            seam_tests,
            boundary_vertices_classified,
            face_boundary_searches,
            line_scratch_boxes,
            line_roots_added,
            line_leaves_not_run,
            line_leaves_finished,
            line_leaves_at_limit,
            line_roots_unshown,
            line_exclusion_boxes,
            line_exclusions_out_of_budget,
            line_solves,
            line_solves_at_limit,
            line_searches_reused,
            edge_source_caches_built,
            line_components,
            line_strips,
            line_strip_boxes,
            line_strips_at_limit,
            line_drop_enclosures,
            line_boxes_dropped,
            line_boxes_dropped_across,
            contact_stretch_certifications,
            uv_trim_builds,
            moved_edges_unproved,
            trim_deviation_bounds,
            split_face_classifications,
            split_child_classifications,
            split_face_definitions,
            strip_face_pairs,
            fillet_split_face_classifications,
            face_intersections,
            same_parameter_bisections,
            fitted_trim_bisections,
            cone_net_residuals,
            cone_residual_pieces,
            cone_residual_evaluations,
            band_face_solves,
            band_edge_solves,
            band_pairs_sampled,
            tangent_rollover_tests,
            fillet_record_visits,
            rollover_edge_visits,
            crease_turn_stations,
            rollover_body_copies,
            band_middles_classified,
            band_meet_searches,
            meeting_target_reads,
            shells,
            booleans,
            crossings_outside_a_face,
            cylinder_rings,
            mates_worked_ahead,
            apart_unions,
            volume_sign_decisions,
            move_trim_bisection_pieces,
            trim_bisection_pieces,
            moved_trims_proved,
            intersection_trims_carried,
            edge_tight_box_solves,
            fit_gap_calcs,
            edge_face_gap_samples,
            ball_sections,
            geometry_owner_visits,
            blend_knot_line_checks,
            surface_control_net_weight_passes,
            rational_surface_approximation_rounds,
            boundary_solve_cache_copies,
            derived_cache_tree_builds,
            face_trim_domains,
            flat_wall_snapshots,
            heal_candidate_snapshots,
            heal_undo_records,
            heal_candidate_checks,
            trim_pole_cut_plans,
            inner_shell_ray_solves,
            reach_net_sections,
            cap_enclosure_collapsed,
            cap_enclosure_proved_crossing,
            cap_enclosure_undecided,
        } = self;
        [
            face_pairs,
            ssi_leaf_pairs_apart,
            ssi_apart_pieces,
            ssi_starts_skipped,
            ssi_starts_solved,
            loops_classified,
            loop_samples,
            wall_body_copies,
            keep_feature_creases,
            keep_feature_edge_drops,
            proto_edge_intersections,
            shell_traversal_faces,
            proto_vertex_point_solves,
            merge_record_visits,
            infinite_region_searches,
            face_extreme_control_points,
            feet_tm_coefficients,
            mass_iso_evaluations,
            mass_iso_surface_reads,
            mass_closure_evaluations,
            mass_turned_passes,
            coincident_curves_classified,
            coincidence_direction_tests,
            containment_edge_drops,
            loop_walks,
            loop_walk_edge_uses,
            loop_walk_candidates,
            target_record_seedings,
            classification_snapshots,
            orient_boxes,
            ball_certified_roots,
            curved_edge_runs,
            blends_recertified,
            vertex_drops,
            seam_tests,
            boundary_vertices_classified,
            face_boundary_searches,
            line_scratch_boxes,
            line_roots_added,
            line_leaves_not_run,
            line_leaves_finished,
            line_leaves_at_limit,
            line_roots_unshown,
            line_exclusion_boxes,
            line_exclusions_out_of_budget,
            line_solves,
            line_solves_at_limit,
            line_searches_reused,
            edge_source_caches_built,
            line_components,
            line_strips,
            line_strip_boxes,
            line_strips_at_limit,
            line_drop_enclosures,
            line_boxes_dropped,
            line_boxes_dropped_across,
            contact_stretch_certifications,
            uv_trim_builds,
            moved_edges_unproved,
            trim_deviation_bounds,
            split_face_classifications,
            split_child_classifications,
            split_face_definitions,
            strip_face_pairs,
            fillet_split_face_classifications,
            face_intersections,
            same_parameter_bisections,
            fitted_trim_bisections,
            cone_net_residuals,
            cone_residual_pieces,
            cone_residual_evaluations,
            band_face_solves,
            band_edge_solves,
            band_pairs_sampled,
            tangent_rollover_tests,
            fillet_record_visits,
            rollover_edge_visits,
            crease_turn_stations,
            rollover_body_copies,
            band_middles_classified,
            band_meet_searches,
            meeting_target_reads,
            shells,
            booleans,
            crossings_outside_a_face,
            cylinder_rings,
            mates_worked_ahead,
            apart_unions,
            volume_sign_decisions,
            move_trim_bisection_pieces,
            trim_bisection_pieces,
            moved_trims_proved,
            intersection_trims_carried,
            edge_tight_box_solves,
            fit_gap_calcs,
            edge_face_gap_samples,
            ball_sections,
            geometry_owner_visits,
            blend_knot_line_checks,
            surface_control_net_weight_passes,
            rational_surface_approximation_rounds,
            boundary_solve_cache_copies,
            derived_cache_tree_builds,
            face_trim_domains,
            flat_wall_snapshots,
            heal_candidate_snapshots,
            heal_undo_records,
            heal_candidate_checks,
            trim_pole_cut_plans,
            inner_shell_ray_solves,
            reach_net_sections,
            cap_enclosure_collapsed,
            cap_enclosure_proved_crossing,
            cap_enclosure_undecided,
        ]
    }

    /// The counts this kernel holds, taken from it (each counter left at zero): those that
    /// are not zero, by counter, for work done beside the caller's kernel that the caller may
    /// take as its own ([`Self::add_counted`]).
    pub(crate) fn take_counted(&self) -> Counted {
        let mut taken = Vec::new();
        for (i, cell) in (0u8..).zip(self.cells()) {
            let n = cell.replace(0);
            if n != 0 {
                taken.push((i, n));
            }
        }
        Counted(taken)
    }

    /// Adds `counted` (taken by [`Self::take_counted`] from a worker's kernel) to this
    /// kernel's counts.
    pub(crate) fn add_counted(&self, counted: &Counted) {
        let cells = self.cells();
        for &(i, n) in &counted.0 {
            if let Some(cell) = cells.get(usize::from(i)) {
                cell.set(cell.get().saturating_add(n));
            }
        }
    }

    /// Counts `n` series coefficients a feet Taylor model computed.
    pub(crate) fn add_feet_tm_coefficients(&self, n: u64) {
        self.feet_tm_coefficients
            .set(self.feet_tm_coefficients.get().saturating_add(n));
    }

    /// Counts one edge curve of coincident faces classified on both.
    pub(crate) fn add_coincident_curve_classified(&self) {
        self.coincident_curves_classified
            .set(self.coincident_curves_classified.get().saturating_add(1));
    }

    /// Counts `n` directions the exact coincidence proof tested against others.
    pub(crate) fn add_coincidence_direction_tests(&self, n: u64) {
        self.coincidence_direction_tests
            .set(self.coincidence_direction_tests.get().saturating_add(n));
    }

    /// Counts one drop of a containment test's point onto an edge curve.
    pub(crate) fn add_containment_edge_drop(&self) {
        self.containment_edge_drops
            .set(self.containment_edge_drops.get().saturating_add(1));
    }

    /// Counts one walk of a loop around a point.
    pub(crate) fn add_loop_walk(&self) {
        self.loop_walks.set(self.loop_walks.get().saturating_add(1));
    }

    /// Counts one edge use a loop walk steps along.
    pub(crate) fn add_loop_walk_edge_use(&self) {
        self.loop_walk_edge_uses
            .set(self.loop_walk_edge_uses.get().saturating_add(1));
    }

    /// Counts one edge use a loop walk looks at.
    pub(crate) fn add_loop_walk_candidate(&self) {
        self.loop_walk_candidates
            .set(self.loop_walk_candidates.get().saturating_add(1));
    }

    /// Counts one seeding of a fillet session's records over its whole target.
    pub fn add_target_record_seeding(&self) {
        self.target_record_seedings
            .set(self.target_record_seedings.get().saturating_add(1));
    }

    /// Counts one copy of a B-rep made for a curve-on-face classification.
    pub(crate) fn add_classification_snapshot(&self) {
        self.classification_snapshots
            .set(self.classification_snapshots.get().saturating_add(1));
    }

    /// Counts one whole-B-rep box computed for orienting its faces.
    pub(crate) fn add_orient_box(&self) {
        self.orient_boxes
            .set(self.orient_boxes.get().saturating_add(1));
    }

    /// Counts one ball corner's certified root.
    pub fn add_ball_certified_root(&self) {
        self.ball_certified_roots
            .set(self.ball_certified_roots.get().saturating_add(1));
    }

    /// Counts one leaf's certified line pass: the boxes it enclosed, the roots it left
    /// unreported, and how it ended.
    pub(crate) fn add_line_pass(
        &self,
        boxes: u64,
        unshown: u64,
        stop: crate::surface::surface::certified_line::Stop,
    ) {
        use crate::surface::surface::certified_line::Stop;
        self.line_scratch_boxes
            .set(self.line_scratch_boxes.get().saturating_add(boxes));
        self.line_roots_unshown
            .set(self.line_roots_unshown.get().saturating_add(unshown));
        let leaves = match stop {
            Stop::NotRun => &self.line_leaves_not_run,
            Stop::Finished => &self.line_leaves_finished,
            Stop::AtLimit => &self.line_leaves_at_limit,
        };
        leaves.set(leaves.get().saturating_add(1));
    }

    /// Counts one leaf's exclusion phase: the enclosures it made, and whether it stopped
    /// at its budget.
    pub(crate) fn add_line_exclusion(&self, boxes: u64, out_of_budget: bool) {
        self.line_exclusion_boxes
            .set(self.line_exclusion_boxes.get().saturating_add(boxes));
        if out_of_budget {
            self.line_exclusions_out_of_budget
                .set(self.line_exclusions_out_of_budget.get().saturating_add(1));
        }
    }

    /// Counts one culled strip: the enclosures it made, and whether it ran out of its
    /// budget.
    pub(crate) fn add_line_strip(
        &self,
        boxes: u64,
        stop: crate::surface::surface::certified_line::Stop,
    ) {
        use crate::surface::surface::certified_line::Stop;
        self.line_strips
            .set(self.line_strips.get().saturating_add(1));
        self.line_strip_boxes
            .set(self.line_strip_boxes.get().saturating_add(boxes));
        if stop == Stop::AtLimit {
            self.line_strips_at_limit
                .set(self.line_strips_at_limit.get().saturating_add(1));
        }
    }

    /// Counts one solve's drop: its side enclosures and the boxes it dropped.
    pub(crate) fn add_line_drops(&self, drops: &crate::surface::surface::certified_line::Drops) {
        let n = |x: usize| u64::try_from(x).unwrap_or(u64::MAX);
        self.line_drop_enclosures.set(
            self.line_drop_enclosures
                .get()
                .saturating_add(n(drops.enclosures)),
        );
        self.line_boxes_dropped.set(
            self.line_boxes_dropped
                .get()
                .saturating_add(n(drops.no_root.saturating_add(drops.edge))),
        );
        self.line_boxes_dropped_across.set(
            self.line_boxes_dropped_across
                .get()
                .saturating_add(n(drops.across)),
        );
    }

    /// Counts one solve the certified line pass searched: its components, and whether a
    /// leaf of it stopped at its bound.
    pub(crate) fn add_line_solve(&self, components: u64, at_limit: bool) {
        self.line_solves
            .set(self.line_solves.get().saturating_add(1));
        self.line_components
            .set(self.line_components.get().saturating_add(components));
        if at_limit {
            self.line_solves_at_limit
                .set(self.line_solves_at_limit.get().saturating_add(1));
        }
    }

    /// Counts one solve that took a kept search of the certified line pass.
    pub(crate) fn add_line_search_reused(&self) {
        self.line_searches_reused
            .set(self.line_searches_reused.get().saturating_add(1));
    }

    /// Counts one source curve cache an edge loop of a curve classification built.
    pub(crate) fn add_edge_source_cache_built(&self) {
        self.edge_source_caches_built
            .set(self.edge_source_caches_built.get().saturating_add(1));
    }

    /// Counts one crossing the certified line pass added.
    pub(crate) fn add_line_root(&self) {
        self.line_roots_added
            .set(self.line_roots_added.get().saturating_add(1));
    }

    /// Counts one curved piece certified to run along a face edge.
    pub(crate) fn add_curved_edge_run(&self) {
        self.curved_edge_runs
            .set(self.curved_edge_runs.get().saturating_add(1));
    }

    /// Counts one procedural blend recertified as its record's face got it back.
    pub(crate) fn add_blend_recertified(&self) {
        self.blends_recertified
            .set(self.blends_recertified.get().saturating_add(1));
    }
}

/// Emits the [`UpstreamFixes`] definition it wraps unchanged, plus
/// [`UpstreamFixes::NAMES`], [`UpstreamFixes::flags`], [`UpstreamFixes::all`] and
/// [`UpstreamFixes::flag_mut`]
/// read from that same field list, so a field is listed by name with no second
/// place to edit (#2014). It
/// accepts only `pub <name>: bool` fields (each with its doc comment), so a field of
/// another type fails to compile instead of being left out of the list.
///
/// The field list itself is generated: `build.rs` reads `src/kernel/fixes/`, one file per
/// field (`<field>.md`, holding the field's doc), and writes `upstream_fix_fields!`, which
/// passes the struct's attributes and name given to it here with every field, sorted by
/// name. So adding or retiring a flag adds or deletes its own file, and no line that
/// another flag's change touches.
macro_rules! upstream_fixes {
    (
        $(#[$meta:meta])*
        pub struct $name:ident {
            $(
                $(#[$field_meta:meta])*
                pub $field:ident: bool
            ),* $(,)?
        }
    ) => {
        $(#[$meta])*
        pub struct $name {
            $(
                $(#[$field_meta])*
                pub $field: bool,
            )*
        }

        impl $name {
            /// The name of every flag (its field name), sorted by name (the fields'
            /// declaration order).
            pub const NAMES: &'static [&'static str] = &[$(stringify!($field)),*];

            /// Every flag as `(name, on)`, sorted by name: the names of
            /// [`Self::NAMES`], each with its field's value.
            pub fn flags(&self) -> impl Iterator<Item = (&'static str, bool)> {
                Self::NAMES.iter().copied().zip([$(self.$field),*])
            }

            /// Every flag on: all the opt-in fixes, none of upstream's behaviour where
            /// a fix exists. Unlike [`Default`] (every flag off, the pinned C++), this
            /// includes fixes that are known not to combine cleanly or to be
            /// incomplete; each field's doc says
            /// which.
            pub fn all() -> Self {
                Self {
                    $($field: true,)*
                }
            }

            /// The flag whose field name is `name` (one of [`Self::NAMES`]), to set
            /// or read by name; `None` for any other name.
            pub fn flag_mut(&mut self, name: &str) -> Option<&mut bool> {
                match name {
                    $(stringify!($field) => Some(&mut self.$field),)*
                    _ => None,
                }
            }

            /// Calls `emit` for each 64-bit word of packed flag bits (in the sorted field
            /// order of [`Self::NAMES`]) and returns the total number of flags.
            pub(crate) fn for_each_flag_word(&self, mut emit: impl FnMut(u64)) -> usize {
                let flags = [$(self.$field),*];
                let mut word = 0u64;
                let mut bit = 0u32;
                for on in flags {
                    if on {
                        word |= 1u64 << bit;
                    }
                    bit += 1;
                    if bit == 64 {
                        emit(word);
                        word = 0;
                        bit = 0;
                    }
                }
                if bit > 0 {
                    emit(word);
                }
                flags.len()
            }
        }
    };
}

// `upstream_fix_fields!`: the field list, one file per flag in `src/kernel/fixes/`
// (generated by build.rs; see `upstream_fixes!`).
include!(concat!(env!("OUT_DIR"), "/upstream_fixes.rs"));

upstream_fix_fields! {
/// Opt-in fixes of upstream SMLib defects, all off by default
/// (upstream behaviour). Set them on [`Kernel::fixes`] before running operations; each
/// field names its record (`WR-…`) and the `tangency-labs/solidcore` issue.
///
/// [`UpstreamFixes::flags`] lists every field with its value and
/// [`UpstreamFixes::NAMES`] every field name, both sorted by name;
/// [`UpstreamFixes::flag_mut`] finds a field by its name; [`UpstreamFixes::all`] turns
/// every field on. `upstream_fixes!` generates
/// them from this definition. Each field is its own file, `src/kernel/fixes/<field>.md`
/// holding its doc, so adding or retiring a flag adds or deletes that file and edits no
/// shared list.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)]
#[non_exhaustive]
pub struct UpstreamFixes
}

/// Options for [`Kernel::new`].
#[derive(Debug, Clone, PartialEq)]
pub struct KernelOptions {
    /// Tolerances to use.
    pub tolerances: Tolerances,
    /// Seed of the generators the kernel's sampling calls make ([`Kernel::seeded_rng`]).
    pub seed: u64,
}

impl Default for KernelOptions {
    fn default() -> Self {
        Self {
            tolerances: Tolerances::default(),
            seed: Rng::DEFAULT_SEED,
        }
    }
}

/// The error of a token found stopped in `operation`: out of fuel, unless it was cancelled.
#[cold]
#[inline(never)]
fn stopped_error(token: &CancelToken, operation: &'static str) -> SolidError {
    match token.out_of_fuel() {
        Some((spent, limit)) if !token.is_explicitly_cancelled() => SolidError::OutOfFuel {
            operation,
            spent,
            limit,
        },
        _ => SolidError::cancelled(operation),
    }
}

/// Shared cooperative cancellation flag for cancelling a [`Kernel`] operation from
/// another thread.
///
/// Cloning a `CancelToken` shares the underlying `AtomicBool`: calling [`Self::cancel`]
/// on any clone signals every [`Kernel`] configured with [`Kernel::set_cancel_token`], so
/// one token can also cancel a group of jobs. [`Self::either`] makes a token that also fires
/// with another one, for work started under two (a dialog's job of a design that may close).
///
/// Not upstream: a token made by [`Self::after_polls`] counts the times it is polled
/// ([`Self::is_cancelled`], [`Self::check`], and so [`Kernel::is_cancelled`] and
/// [`Kernel::check_cancelled`]) and turns cancelled at a given poll. That stops an operation
/// at a point fixed by its own work, not by a clock: for deterministic tests that an
/// operation stops where it is cancelled, and for an application's progress or abort UI
/// (SolidCraft's), which can read how far an operation got ([`Self::polls`]) or stop it after
/// a budget of work. A token made by [`Self::new`] counts nothing and pays nothing for it.
///
/// Not upstream: a token made by [`Self::with_fuel`] is a *fuel* budget. It counts its polls
/// as [`Self::after_polls`] does and stops the operation after `limit` of them, but the stop
/// is [`SolidError::OutOfFuel`] (the operation spent the work it was given), not
/// [`SolidError::Cancelled`] (someone asked it to stop). A poll is one unit of work: the
/// checks sit at the kernel's outer loops (intersection marching and tracing, the fillet
/// solver and its corners, the boolean's classification and merge, offset, stitch and heal,
/// integration), so the count is a function of the input and never of the clock: the same
/// call spends the same fuel on every machine. Polling changes nothing an operation computes.
#[derive(Clone, Debug, Default)]
pub struct CancelToken {
    flag: Arc<AtomicBool>,
    /// Not upstream: the token this one also fires with ([`Self::either`]).
    also: Option<Arc<CancelToken>>,
    /// Not upstream: the polls counted, and the one it turns cancelled at
    /// ([`Self::after_polls`]); `None` for a token that counts nothing.
    polls: Option<Arc<PollCount>>,
    /// Optional work observes the caller's stop without advancing its poll count.
    observer: Option<CancelObserver>,
}

#[derive(Clone, Debug)]
enum CancelObserver {
    Diagnostic,
    Proof(crate::geom::context::ProofWork),
}

/// The polls a [`CancelToken::after_polls`] or [`CancelToken::with_fuel`] token counts.
#[derive(Debug)]
struct PollCount {
    /// The poll the token is cancelled from (1: the first).
    from: u64,
    /// The polls made so far.
    made: AtomicU64,
    /// Whether the count is a fuel budget ([`CancelToken::with_fuel`]): its stop is
    /// [`SolidError::OutOfFuel`].
    fuel: bool,
}

impl PollCount {
    /// Counts one poll: whether the token is cancelled from it on.
    fn poll(&self) -> bool {
        let made = self.made.fetch_add(1, Ordering::Relaxed).saturating_add(1);
        made >= self.from
    }
}

impl CancelToken {
    /// Creates an uncancelled token (`false`).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Signals cancellation (`true`) to every clone of this token.
    pub fn cancel(&self) {
        self.flag.store(true, Ordering::Relaxed);
    }

    /// Clears the cancellation signal (`false`) so the token can be reused. A token made by
    /// [`Self::after_polls`] starts counting its polls again from 0.
    pub fn reset(&self) {
        self.flag.store(false, Ordering::Relaxed);
        if let Some(p) = &self.polls {
            p.made.store(0, Ordering::Relaxed);
        }
    }

    /// Not upstream: an uncancelled token that counts its polls and is cancelled from its
    /// `n`-th on (`n` = 0 or 1: from the first). [`Self::cancel`] cancels it at once as any
    /// token's; `after_polls(u64::MAX)` only counts. Clones share the count.
    #[must_use]
    pub fn after_polls(n: u64) -> Self {
        Self {
            polls: Some(Arc::new(PollCount {
                from: n,
                made: AtomicU64::new(0),
                fuel: false,
            })),
            ..Self::default()
        }
    }

    /// Not upstream: an uncancelled token with `limit` units of fuel. Each poll spends one;
    /// the poll after the `limit`-th finds it empty, and from then on the token is cancelled
    /// and [`Self::check`] returns [`SolidError::OutOfFuel`]. [`Self::cancel`] still stops it
    /// at once, as [`SolidError::Cancelled`]. Clones share the tank; [`Self::reset`] fills it.
    #[must_use]
    pub fn with_fuel(limit: u64) -> Self {
        Self {
            polls: Some(Arc::new(PollCount {
                from: limit.saturating_add(1),
                made: AtomicU64::new(0),
                fuel: true,
            })),
            ..Self::default()
        }
    }

    /// Not upstream: `(spent, limit)` when the fuel of this token, or of a token it was
    /// joined with ([`Self::either`]), has run out ([`Self::with_fuel`]); `None` while every
    /// tank in the chain has fuel left, or none is one. Reading it spends nothing.
    #[must_use]
    pub fn out_of_fuel(&self) -> Option<(u64, u64)> {
        let own = self.polls.as_deref().and_then(|p| {
            let made = p.made.load(Ordering::Relaxed);
            (p.fuel && made >= p.from).then(|| (made, p.from.saturating_sub(1)))
        });
        own.or_else(|| self.also.as_deref().and_then(CancelToken::out_of_fuel))
    }

    /// Whether a poll of this token is counted or observed (a poll count or a fuel tank,
    /// [`Self::after_polls`], [`Self::with_fuel`], or a proof observer), here or in a token
    /// it was joined with: work polled on several threads at once would count its polls in
    /// another order, so such work runs on one thread.
    #[must_use]
    pub fn counts_polls(&self) -> bool {
        std::iter::successors(Some(self), |token| token.also.as_deref())
            .any(|token| token.polls.is_some() || token.observer.is_some())
    }

    /// Not upstream: how many times this token has been polled since it was made or last
    /// [`Self::reset`], for a token made by [`Self::after_polls`]; `None` for one made by
    /// [`Self::new`], which counts nothing. A token made by [`Self::either`] counts as the
    /// token it was made from (`self`): a poll of it is a poll of `self` and of the token it
    /// was joined with, and is counted by each of them that counts.
    #[must_use]
    pub fn polls(&self) -> Option<u64> {
        self.polls
            .as_deref()
            .map(|p| p.made.load(Ordering::Relaxed))
    }

    /// Whether a skipped geometric query could conceal a pending stop or
    /// change a counted work budget, including either component of a token.
    pub(crate) fn requires_work_polls(&self) -> bool {
        std::iter::successors(Some(self), |token| token.also.as_deref()).any(|token| {
            token.flag.load(Ordering::Relaxed) || token.polls.is_some() || token.observer.is_some()
        })
    }

    /// Not upstream: a token that is cancelled when `self` or `other` is. Cancelling it
    /// cancels `self` and not `other`.
    #[must_use]
    pub fn either(&self, other: &CancelToken) -> CancelToken {
        CancelToken {
            flag: Arc::clone(&self.flag),
            also: Some(Arc::new(match &self.also {
                // keep the chain flat in the token's own flag order: self's others, then other
                Some(more) => more.either(other),
                None => other.clone(),
            })),
            // a poll of the joined token is a poll of self: counted, and cancelling, as self's
            polls: self.polls.clone(),
            observer: self.observer.clone(),
        }
    }

    /// A query-only view of the same real cancellation signals, without polls.
    /// Its optional allowance is independent of actual geometry's fuel counter.
    pub(crate) fn observation_only(&self, work: &crate::geom::context::ProofWork) -> Option<Self> {
        if !work.charge(Some(64)) {
            return None;
        }
        Some(Self {
            flag: Arc::clone(&self.flag),
            also: self.also.clone(),
            polls: self.polls.clone(),
            observer: Some(CancelObserver::Proof(work.clone())),
        })
    }

    // Visit the original flat chain without incrementing any PollCount. Real
    // cancellation dominates already-spent fuel, as stopped_error does normally.
    fn observed_stop(&self, operation: &'static str) -> Option<SolidError> {
        let work = match self.observer.as_ref()? {
            CancelObserver::Diagnostic => None,
            CancelObserver::Proof(work) => Some(work),
        };
        let mut token = Some(self);
        let mut fuel = None;
        let mut counted_stop = false;
        while let Some(current) = token {
            if current.flag.load(Ordering::Relaxed) {
                return Some(SolidError::Cancelled { operation });
            }
            if let Some(work) = work.filter(|work| !work.charge(Some(1))) {
                // Real stop signals remain observable after optional analysis stops.
                return Some(if current.is_explicitly_cancelled() {
                    SolidError::Cancelled { operation }
                } else {
                    work.stopped(operation)
                });
            }
            if let Some(polls) = &current.polls {
                let made = polls.made.load(Ordering::Relaxed);
                if made >= polls.from {
                    if polls.fuel && fuel.is_none() {
                        fuel = Some((made, polls.from.saturating_sub(1)));
                    } else if !polls.fuel {
                        counted_stop = true;
                    }
                }
            }
            token = current.also.as_deref();
        }
        match fuel {
            Some((spent, limit)) => Some(SolidError::OutOfFuel {
                operation,
                spent,
                limit,
            }),
            None if counted_stop => Some(SolidError::Cancelled { operation }),
            None => None,
        }
    }

    /// Whether [`Self::cancel`] was signalled on this token or one it was joined with.
    /// Reading the flag does not spend fuel or advance a poll count.
    #[must_use]
    pub fn is_explicitly_cancelled(&self) -> bool {
        self.flag.load(Ordering::Relaxed)
            || self
                .also
                .as_deref()
                .is_some_and(CancelToken::is_explicitly_cancelled)
    }

    /// Whether [`Self::cancel`] has been called since construction or the last
    /// [`Self::reset`] (on this token, or on a token it was joined with by [`Self::either`]),
    /// or, for a token made by [`Self::after_polls`], this is its `n`-th poll or a later one
    /// (for one made by [`Self::with_fuel`], a poll past its `limit`).
    /// Every call is one poll of each counting token in the chain: none is skipped because
    /// an earlier one is already cancelled.
    #[must_use]
    #[inline]
    pub fn is_cancelled(&self) -> bool {
        if self.observer.is_some() {
            return self.observed_stop("kernel::optional_proof_poll").is_some();
        }
        let counted = self.polls.as_deref().is_some_and(PollCount::poll);
        let also = self.also.as_deref().is_some_and(CancelToken::is_cancelled);
        counted || also || self.flag.load(Ordering::Relaxed)
    }

    /// Returns `Err(SolidError::Cancelled { operation })` when [`Self::is_cancelled`] is
    /// `true`, else `Ok(())`; `Err(SolidError::OutOfFuel { .. })` instead when what stopped it
    /// is a fuel budget that ran out ([`Self::with_fuel`]) and no [`Self::cancel`].
    ///
    /// # Errors
    ///
    /// [`SolidError::Cancelled`] when [`Self::cancel`] has been signalled;
    /// [`SolidError::OutOfFuel`] when the token's fuel ran out.
    #[inline]
    pub fn check(&self, operation: &'static str) -> crate::Result<()> {
        if self.observer.is_some() {
            return self.observed_stop(operation).map_or(Ok(()), Err);
        }
        if self.is_cancelled() {
            return Err(stopped_error(self, operation));
        }
        Ok(())
    }
}

/// Not upstream: legacy holder retained for public [`Kernel::memo_key_text`] compatibility;
/// curve memo keys now hash their fields directly in structured binary form.
#[derive(Debug, Default)]
pub struct MemoKeyText(
    #[allow(dead_code)] pub(crate) RefCell<Option<(Box<dyn core::any::Any + Send>, String)>>,
);

/// Per-session kernel state passed to operations (upstream `SmContext`).
///
/// A `Kernel` is `Send` (it can move between threads) and holds no global state, so
/// independent kernels never interfere.
#[derive(Debug)]
pub struct Kernel {
    /// Geometric tolerances.
    pub tolerances: Tolerances,
    /// The seed of every generator a call makes for its random draws
    /// ([`Kernel::seeded_rng`]; from [`KernelOptions::seed`]). Configuration only: no call
    /// changes it, so the kernel holds no position in a random sequence.
    pub seed: u64,
    /// Memoisation caches.
    pub caches: Caches,
    /// The session's modeling context (marks, Boolean flag, callbacks, its own
    /// model size estimate); created with the defaults, as `SmApiGetOrCreateContext`.
    pub context: Context,
    /// The upstream undefined-behaviour conditions (their record
    /// ids, e.g. `"UB-175"`) that operations on this kernel met and went past with the
    /// port's defined semantics, each listed once in the order first met. Upstream's
    /// result for such an input is undefined, so a comparison against the C++ (the
    /// difftest) reads this to classify the case; no operation reads it.
    pub upstream_ub_passed: Vec<&'static str>,
    /// Not upstream: whether `make_curve_cache` keeps a memo of each curve cache in the
    /// curve value, and `CoincidenceCheck` a memo of each surface's boundary curves in
    /// the surface value (`true` by default; a caller sets it), and whether
    /// the check's other result-invariant shortcuts are taken (the B-spline curve
    /// analyses' bounds and memo, #2568; face test 37's winding hulls), and whether a
    /// line solve takes the certified pass's search its operation kept on the same inputs
    /// (`surface::surface::certified_line::LinePasses`). The memos and
    /// shortcuts never change a result, only the time; `false` builds and runs
    /// everything in full, to check that.
    pub memoize_curve_caches: bool,
    /// Not upstream: "Certify geometry" (`true` by default, every proof as before). Off, the
    /// operations that build approximations of a definition (a blend's net, a corner patch, an
    /// offset sheet) decide their refinement by sampling the definition instead of proving the
    /// bound, mark what they build uncertified, and a record's stated bound is taken as it is
    /// when it is read back (docs/definitions-and-certificates.md §4.7). A caller sets it per
    /// call; the kernel never changes it.
    pub certify_geometry: bool,
    /// Not upstream: this call only tries whether a size builds, and what it builds is thrown
    /// away (`false` by default). A chamfer's distance and angle held at every station, proved
    /// whatever [`Self::certify_geometry`], is sampled then. A caller sets it per call.
    pub trying_size: bool,
    /// Opt-in fixes of upstream defects (all off: upstream behaviour).
    pub fixes: UpstreamFixes,
    /// Optional cooperative cancellation token polled at outer solver, trace, cache,
    /// stitch, heal, integration, fillet, and boolean loops (`None` by default).
    ///
    /// When cancellation fires, operations unwind through normal `Result` paths with
    /// [`SolidError::Cancelled`]; never a partial or altered `Ok` result. Values borrowed
    /// mutably by the cancelled call (such as mutable `Brep` operands or `Kernel` caches
    /// and RNG state) may have been partly modified, as on any other error return.
    pub cancel: Option<CancelToken>,
    /// Not upstream: the default-record map of the last `kernel_named_edit`
    /// (`topology::brep::p3`), kept only to reuse its allocation; every edit resets it
    /// to the records of a fresh seeding, so it never carries state between edits.
    #[doc(hidden)]
    pub notify_records: crate::topology::topology::NotifyRecords,
    /// Not upstream: the tolerance the innermost
    /// [`crate::surface::procedural_blend::NetScope`] asks for (the fork's
    /// `SmBlendNetScope` depth, a `thread_local` there, with the caller's tolerance,
    /// #2510): a procedural blend whose net's certified bound is at most it evaluates as
    /// its net. 0 outside every scope (every blend is its definition), infinite in a scope
    /// that takes every net. A [`Cell`]: the scope is entered and read on paths that hold
    /// `&Kernel` (every surface evaluation).
    pub blend_net_tolerance: Cell<f64>,
    /// Not upstream: the fork's process-wide `SmBlendCounts` (diagnostics only, no
    /// result reads them). A [`Cell`]: the definition's evaluators count through `&Kernel`.
    pub blend_counts: Cell<crate::surface::procedural_blend::BlendCounts>,
    /// Not upstream: the fork's `thread_local` station memo (`t_asMemo`), the stations
    /// the definitions of procedural blends solved last
    /// ([`crate::blend::fillet_section::definition::StationMemo`]). A [`RefCell`]: the
    /// definition is evaluated through `&Kernel`; it is never borrowed across a solve, and
    /// a hit returns what a fresh solve from the same seeds gives.
    pub blend_station_memo: RefCell<crate::blend::fillet_section::definition::StationMemo>,
    /// Not upstream: the NURBS data of the B-spline surfaces the station solves read last
    /// ([`crate::blend::fillet_section::station::NurbsMemo`]), so that a support's knots and
    /// net are gathered once, not at every Newton step of every station. A hit is the data the
    /// surface's NURB holds now (each is kept with the NURB's own cell, which an edit never
    /// changes in place while it is shared), so it changes no answer, only the work.
    pub station_nurbs: RefCell<crate::blend::fillet_section::station::NurbsMemo>,
    /// Not upstream: the arena-identity record map of the last stitch glue or split
    /// (`heal::stitch::p1`) and the B-rep value it was kept for (its progress tag, held
    /// weakly), kept only to reuse its allocation. An edit of another B-rep value starts
    /// on an empty map instead, and every edit resets it to a default record for every
    /// object of its B-rep, so it never carries state between edits.
    #[doc(hidden)]
    pub arena_notify_records: (
        std::sync::Weak<()>,
        crate::topology::topology::NotifyRecords,
    ),
    /// Not upstream: the fork's `thread_local` memo of equal area thumbweights
    /// (`t_sWMemo`, b8ec238, smlib#109;
    /// [`crate::blend::fillet_section::section::ThumbweightMemo`]). A [`RefCell`]: the
    /// stations and the definition solve through `&Kernel`; it is never borrowed across a
    /// solve, and a hit returns what a fresh solve of the same order and u gives.
    pub blend_w_memo: RefCell<crate::blend::fillet_section::section::ThumbweightMemo>,
    /// Not upstream: the memo of the loop area signs this kernel certified, or the kernels
    /// it shares it with ([`SharedMemos`]; [`crate::mass::loop_area::LoopAreaMemo`]), on
    /// with [`Kernel::memoize_curve_caches`].
    /// A [`RefCell`]: the certificate runs through `&Kernel`; it is never borrowed across a
    /// certificate, and a hit returns what certifying the loop again returns.
    pub loop_area_memo: RefCell<crate::mass::loop_area::LoopAreaMemo>,
    /// Not upstream: the memo of the neighbourhoods a check found clean (its own, or a set
    /// it shares: [`SharedMemos`]) and of the body its check is running on
    /// ([`crate::geom::check_memo::CheckMemo`]), on with [`Kernel::memoize_curve_caches`]. A [`RefCell`]: it is never borrowed across a
    /// computation, and a hit returns what working it out again returns.
    pub check_memo: RefCell<crate::geom::check_memo::CheckMemo>,
    /// Not upstream: the derived (`Debug`) text of the last curve memo key a memo digest
    /// wrote, with that key ([`crate::curve::curve::p5::CurveMemoKey::write_debug`]): the
    /// model check digests the same key for every edge. A [`RefCell`]: it is never borrowed
    /// across a computation, and the text is reused only for a key equal to it bit for bit,
    /// so a digest is the same bytes as formatting the key again.
    pub memo_key_text: MemoKeyText,
    /// Not upstream (check-once): the kernel's certificates, one store for every proof whose
    /// answer is a fact about content ([`crate::geom::certificates`]): a blend or offset face's
    /// record recertified, an offset net's distance from its offset. Each answer is kept by the
    /// digest of everything its proof reads, so the proof runs once and the record's writer, its
    /// reader and the next operation read the answer. On with [`Kernel::memoize_curve_caches`].
    /// Shared through an [`Arc`] (a kernel a boolean copies for its workers keeps the
    /// certificates the parent finished: a hit returns what proving the same numbers again
    /// returns, so sharing it changes no answer), and a [`Mutex`], as the copies run on their
    /// own threads.
    pub certificates: crate::geom::certificates::SharedCertificates,
    /// Not upstream: the fork's `thread_local` count of open blend operation scopes
    /// (`t_lOperationScopes`; [`crate::blend::fillet_section::section::OperationScope`]).
    /// Shared, so that a scope can outlive a borrow of the kernel (a fillet session holds
    /// one while it takes `&mut Kernel`); an atomic keeps the kernel `Send`. Its updates are
    /// `Relaxed`: a kernel runs on one thread at a time (it is `Send`, not shared), so the
    /// count orders nothing between threads; a copy of the kernel (`cache_kernel`) takes its
    /// own count, never this one.
    pub blend_operation_scopes: Arc<AtomicU32>,
    /// Not upstream: how many blends of a concave knife edge run
    /// ([`crate::topology::edgeuse::p2::CuspScope`]). While any does, the sector of a knife edge is
    /// read from how its faces curve away from each other; else as upstream, from their directions
    /// alone, which are the same there. Shared as [`Self::blend_operation_scopes`] is.
    pub cusp_scopes: Arc<AtomicU32>,
    /// Not upstream (the SolidCraft fork's `SmWorkCounters`): counts of the work done by
    /// the steps of a boolean or a blend whose cost once grew with the square of the body's
    /// size, for tests and profiling. They change no result.
    pub work_counters: WorkCounters,
    /// Not upstream (tangency-labs/solidcraft#37129): how a shell's insets of two plane faces
    /// that share an edge are taken where they cross again further along it.
    pub inset_crossings: InsetCrossings,
    /// Not upstream (tangency-labs/solidcraft#37233): how a shell takes a short wall that closes
    /// up beside a corner of the void.
    pub short_walls: ShortWalls,
    /// Not upstream (tangency-labs/solidcraft#33240): how an inset takes the corner patches of a
    /// boss's foot round whose tube passes its axis.
    pub foot_corners: FootCorners,
    /// Not upstream (tangency-labs/solidcraft#37182): how a shell takes the narrow gaps in its
    /// offset faces' loops.
    pub narrow_gaps: NarrowGaps,
    /// Whether an inset closes the inside edges its faces' insets part along with a round.
    pub parted_edges: PartedEdges,
    /// Not upstream (tangency-labs/solidcraft#35983): how a shell's inset takes the faces through
    /// the end of a ball's zone that are not tangent to the ball.
    pub zone_crossings: ZoneCrossings,
    /// Not upstream (tangency-labs/solidcraft#46115): whether a shell ended a wall square at an open
    /// face that its inset crosses further in.
    pub flat_rims: FlatRims,
    /// Not upstream (tangency-labs/solidcraft#40879): how a shell takes a flat beside an open face
    /// that is as wide as its wall is thick.
    pub closed_ledges: ClosedLedges,
    /// Not upstream (tangency-labs/solidcraft#36820): how a shell takes the rim of an open dome that
    /// seams and splits cut in pieces.
    pub whole_rims: WholeRims,
    /// Not upstream (tangency-labs/solidcraft#46125): how a shell takes the rim of an open dome that
    /// ends at a split past which the dome goes on.
    pub split_rims: SplitRims,
    /// Not upstream (tangency-labs/solidcraft#43041): whether the merge left a closed shell's inset
    /// open.
    pub open_insets: OpenInsets,
    /// Not upstream (tangency-labs/solidcraft#38322): how a shell takes a chamfer beside curved
    /// faces whose inset closes up.
    pub curved_strips: CurvedStrips,
    /// Not upstream (tangency-labs/solidcore#2489): while `Some`, each fillet session that
    /// finishes filleting appends the faces it made in its target, each with what made it
    /// ([`crate::blend::definition_check`]), for the check that every blend face is a
    /// definition. `None` (the default) marks and keeps nothing; it changes no result.
    pub blend_face_log: Option<crate::blend::definition_check::BlendFaceLog>,
    /// Not upstream: while a round's seam split pass runs (`blend::contact_crossings`), the
    /// creases of the round's faces that the ball's contacts lie past, each edge with its turn
    /// (radians) as the roll-over's tangency test measures it. That test takes such an edge as
    /// tangent where the faces turn by no more than that ([`crate::blend::fillet_solver::p1`]);
    /// the corners at the rolled rails' ends ask the same test, so they take these creases as
    /// tangent too, as the rails that end there do. Every other edge keeps its tolerance. Empty
    /// (the default) changes nothing.
    pub rolled_creases: Vec<(crate::topology::EdgeId, f64)>,
    /// Not upstream; diagnostic, tests only: while `Some`, each Coons corner patch made
    /// tangent to its sides appends the record of its refinement (every candidate, its
    /// stations and side angles, and the one kept), for tests that replay the choice.
    /// No library code reads it. `None` (the default)
    /// keeps nothing; it changes no result. A [`RefCell`] so the corner blend can append
    /// through the `&Kernel` it takes (the kernel stays `Send`).
    pub coons_tangency_log:
        RefCell<Option<Vec<crate::nurbs::b_spline_surface_n_lib::p2::CoonsTangencyLog>>>,
    /// Not upstream: the profiler of the operations run on this kernel (feature
    /// `profile`; [`crate::profile`]). It only observes: no result reads it. Shared with
    /// the kernel copies an operation makes for its caches, which record into the same
    /// tree.
    #[cfg(feature = "profile")]
    pub profiler: crate::profile::Profiler,
    /// Test-only seam of the curved coincident strip's drop ([`StripProbe`]); shared with
    /// the kernel copies an operation makes.
    #[cfg(test)]
    pub(crate) strip_probe: Arc<Mutex<StripProbe>>,
}

/// Test-only seam of `boolean::topology_intersector::curved_strip`
/// (tangency-labs/solidcraft#18166): where an operation's topology intersector drops the
/// curves over curved coincident strips, each run in `runs` is made first on a copy of the
/// operation's real intersection list, and the number of intervals it drops appended to
/// `dropped`. `active` is the run being made; its perturbations are read by the drop's
/// checks.
#[cfg(test)]
#[derive(Debug, Default)]
pub(crate) struct StripProbe {
    /// The runs still to make (taken by the first drop reached).
    pub(crate) runs: Vec<StripProbeRun>,
    /// The intervals each run dropped, in order.
    pub(crate) dropped: Vec<usize>,
    /// The run being made.
    pub(crate) active: Option<StripProbeRun>,
}

/// One run of [`StripProbe`]: the drop at tolerance `tol`, with `extra` added to the
/// strip's enclosure, the dropped curve's gap and N's piece's gap (in that order), and,
/// with `event_on_n`, a synthetic interval end on N at the middle of its piece.
#[cfg(test)]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct StripProbeRun {
    /// The tolerance the drop is called with.
    pub(crate) tol: f64,
    /// Added to the strip's bound, the curve's gap and N's piece's gap.
    pub(crate) extra: [f64; 3],
    /// A synthetic interval end on N inside its piece.
    pub(crate) event_on_n: bool,
}

impl Default for Kernel {
    fn default() -> Self {
        Self::new(&KernelOptions::default())
    }
}

/// Not upstream: the memos whose entries are facts about content, true on any kernel, so
/// that kernels may share them: the certificates ([`Kernel::certificates`]: the records
/// recertified, the offset nets proved and the trim gap bounds), the loop area signs certified
/// ([`crate::mass::loop_area::LoopAreaMemo`]), the neighbourhoods a check found clean
/// ([`crate::geom::check_memo`]), and of [`Caches`] the curves' property analyses and the
/// edge/face fit gaps. Each entry is keyed by every bit of what its answer reads: the content it
/// answers for, and the kernel inputs where it reads any (the trim gap bounds evaluate their pure
/// NURBS pair only, and so carry none). A hit on a kernel that did
/// not make it so returns what working it out again there returns. An application whose work moves between the kernels
/// of a pool (an operation on one, the check of its result on another) gives each kernel
/// the same [`SharedMemos`] ([`Kernel::share_memos`]); otherwise each kernel meets only what
/// it happened to work out itself. A kernel's per-call state (the body its check is on, the
/// stations a blend solved last) stays its own.
#[derive(Debug, Default)]
pub struct SharedMemos {
    certificates: crate::geom::certificates::SharedCertificates,
    loop_area: crate::mass::loop_area::LoopAreaMemo,
    check_clean: crate::geom::check_memo::CleanDigests,
    curve_analysis: Arc<Mutex<crate::nurbs::b_spline_curve::analysis::AnalysisMemo>>,
    fit_gap_memo: Arc<Mutex<crate::topology::edgeuse::p3::FitGapMemo>>,
    uv_drop_memo: Arc<Mutex<crate::topology::edgeuse::p3::UvDropMemo>>,
    face_box_memo: Arc<Mutex<crate::query::face::bounds_memo::FaceBoxMemo>>,
    station_memo: LayerMemo,
    crossing_memo: LayerMemo,
}

impl Clone for SharedMemos {
    /// The same memos: what a kernel holding either works out, both answer.
    fn clone(&self) -> Self {
        SharedMemos {
            certificates: Arc::clone(&self.certificates),
            loop_area: self.loop_area.shared(),
            check_clean: Arc::clone(&self.check_clean),
            curve_analysis: Arc::clone(&self.curve_analysis),
            fit_gap_memo: Arc::clone(&self.fit_gap_memo),
            uv_drop_memo: Arc::clone(&self.uv_drop_memo),
            face_box_memo: Arc::clone(&self.face_box_memo),
            station_memo: Arc::clone(&self.station_memo),
            crossing_memo: Arc::clone(&self.crossing_memo),
        }
    }
}

impl Kernel {
    /// The memos this kernel shares or could share ([`SharedMemos`]): handing them to
    /// another kernel ([`Kernel::share_memos`]) makes the two answer from the same entries.
    #[must_use]
    pub fn shared_memos(&self) -> SharedMemos {
        SharedMemos {
            certificates: Arc::clone(&self.certificates),
            loop_area: self.loop_area_memo.borrow().shared(),
            check_clean: self.check_memo.borrow().clean_digests(),
            curve_analysis: Arc::clone(&self.caches.curve_analysis),
            fit_gap_memo: Arc::clone(&self.caches.fit_gap_memo),
            uv_drop_memo: Arc::clone(&self.caches.uv_drop_memo),
            face_box_memo: Arc::clone(&self.caches.face_box_memo),
            station_memo: Arc::clone(&self.caches.station_memo),
            crossing_memo: Arc::clone(&self.caches.crossing_memo),
        }
    }

    /// Reads and keeps the entries of `memos` from now on, in place of this kernel's own
    /// ([`SharedMemos`]). Its per-call state is untouched.
    pub fn share_memos(&mut self, memos: &SharedMemos) {
        self.certificates = Arc::clone(&memos.certificates);
        *self.loop_area_memo.get_mut() = memos.loop_area.shared();
        self.check_memo.get_mut().share_clean(&memos.check_clean);
        self.caches.curve_analysis = Arc::clone(&memos.curve_analysis);
        self.caches.fit_gap_memo = Arc::clone(&memos.fit_gap_memo);
        self.caches.uv_drop_memo = Arc::clone(&memos.uv_drop_memo);
        self.caches.face_box_memo = Arc::clone(&memos.face_box_memo);
        self.caches.station_memo = Arc::clone(&memos.station_memo);
        self.caches.crossing_memo = Arc::clone(&memos.crossing_memo);
    }

    /// Diagnostic `(entries, hits, misses)` of the per-face tight bounding-box memo (#25037).
    #[must_use]
    pub fn face_box_memo_stats(&self) -> (usize, u64, u64) {
        crate::query::face::bounds_memo::stats(self)
    }

    /// Diagnostic `(entries, hits, misses)` of the per-curve tight bounding-box memo (#25037).
    #[must_use]
    pub fn curve_box_memo_stats(&self) -> (usize, u64, u64) {
        crate::query::face::bounds_memo::curve_stats(self)
    }
}

impl Kernel {
    /// The existing read-only cache snapshot, preserving caller settings/seed.
    /// Notification records, traversal identities and owned caches are local.
    pub(crate) fn metadata_view(&self, context: &Context) -> Self {
        let k = self;
        Kernel {
            tolerances: k.tolerances,
            seed: k.seed,
            caches: Caches {
                fit_gap_memo: Arc::clone(&k.caches.fit_gap_memo),
                uv_drop_memo: Arc::clone(&k.caches.uv_drop_memo),
                face_box_memo: Arc::clone(&k.caches.face_box_memo),
                station_memo: Arc::clone(&k.caches.station_memo),
                crossing_memo: Arc::clone(&k.caches.crossing_memo),
                // (shared with the parent, as the fit gaps: a hit is what working it out gives)
                curve_analysis: Arc::clone(&k.caches.curve_analysis),
                prove_lazy_trim_raise: k.caches.prove_lazy_trim_raise,
                sample_long_trim_raise: k.caches.sample_long_trim_raise,
                // (a boolean's workers build trims as the boolean does)
                refit_loose_trims: Cell::new(k.caches.refit_loose_trims.get()),
                // (and trims meet at a vertex as the caller's do)
                trims_meet_at_vertex: k.caches.trims_meet_at_vertex,
                exact_plane_lift: Cell::new(k.caches.exact_plane_lift.get()),
                sunk_cylinders_apart: Cell::new(k.caches.sunk_cylinders_apart.get()),
                close_trim_proofs_at_largest_gap: Cell::new(
                    k.caches.close_trim_proofs_at_largest_gap.get(),
                ),
                // (a boolean's workers classify as the boolean does)
                loose_vertex_reach: Cell::new(k.caches.loose_vertex_reach.get()),
                leaning_walls_apart: Cell::new(k.caches.leaning_walls_apart.get()),
                // (an offset's workers offset as the offset does)
                touching_wall_rules: Cell::new(k.caches.touching_wall_rules.get()),
                no_rim_reach: Cell::new(k.caches.no_rim_reach.get()),
                // (its workers' traces end as its own do, and note into its record)
                trace_ends: k.caches.trace_ends.clone(),
                // (and so do the pieces a seam cuts a crossing into)
                side_pieces: k.caches.side_pieces.clone(),
                closing_hairs: k.caches.closing_hairs.clone(),
                // (a boolean's workers read contacts as the boolean does, into its record)
                contacts: k.caches.contacts.clone(),
                ..Caches::default()
            },
            context: context.metadata_copy(),
            upstream_ub_passed: Vec::new(),
            memoize_curve_caches: k.memoize_curve_caches,
            certify_geometry: k.certify_geometry,
            trying_size: k.trying_size,
            fixes: k.fixes,
            cancel: k.cancel.clone(),
            notify_records: crate::topology::topology::NotifyRecords::new(),
            blend_net_tolerance: Cell::new(k.blend_net_tolerance.get()),
            blend_counts: Cell::new(k.blend_counts.get()),
            // (the memo is the kernel's own: a copy starts empty and solves afresh)
            blend_station_memo: RefCell::default(),
            // (a cache of the surfaces' own data: a copy starts empty)
            station_nurbs: RefCell::default(),
            arena_notify_records: (
                std::sync::Weak::new(),
                crate::topology::topology::NotifyRecords::new(),
            ),
            blend_w_memo: RefCell::default(),
            // (shared with the parent, as the recertify memo below: a hit returns what
            // certifying the loop again, or testing the clean neighbourhood again, returns)
            loop_area_memo: RefCell::new(k.loop_area_memo.borrow().shared()),
            check_memo: RefCell::new(crate::geom::check_memo::CheckMemo::sharing(
                &k.check_memo.borrow().clean_digests(),
            )),
            memo_key_text: MemoKeyText::default(),
            // (shared with the parent: a hit returns what recertifying the same blend again
            // returns, so the certificates the parent finished serve the copy's workers too)
            certificates: Arc::clone(&k.certificates),
            // (inside the caller's operation: a scope opened on the copy keeps its memo)
            blend_operation_scopes: Arc::new(AtomicU32::new(
                k.blend_operation_scopes.load(Ordering::Relaxed),
            )),
            cusp_scopes: Arc::new(AtomicU32::new(k.cusp_scopes.load(Ordering::Relaxed))),
            // (building cache trees does none of the counted work)
            work_counters: WorkCounters::default(),
            // (building cache trees insets no face)
            inset_crossings: InsetCrossings::default(),
            short_walls: ShortWalls::default(),
            foot_corners: FootCorners::default(),
            narrow_gaps: NarrowGaps::default(),
            parted_edges: PartedEdges::default(),
            zone_crossings: ZoneCrossings::default(),
            flat_rims: FlatRims::default(),
            closed_ledges: ClosedLedges::default(),
            whole_rims: WholeRims::default(),
            split_rims: SplitRims::default(),
            open_insets: OpenInsets::default(),
            curved_strips: CurvedStrips::default(),
            // (building cache trees makes no blend faces)
            blend_face_log: None,
            // (building cache trees rolls no round)
            rolled_creases: Vec::new(),
            // (building cache trees makes no corner patches)
            coons_tangency_log: RefCell::new(None),
            // (the caller's profiler: the copy's scopes record into its tree)
            #[cfg(feature = "profile")]
            profiler: k.profiler.clone(),
            // (the test seam is shared: the copy's drops are the operation's)
            #[cfg(test)]
            strip_probe: k.strip_probe.clone(),
        }
    }

    /// A metered query snapshot observes cancellation without spending geometry fuel.
    pub(crate) fn optional_proof_view(
        &self,
        work: &crate::geom::context::ProofWork,
    ) -> Option<Self> {
        // A fixed canonical envelope for this existing snapshot's initialized
        // records and local Arc allocations; no input-sized cache is copied.
        if !work.charge(Some(4096)) {
            return None;
        }
        let cancel = match &self.cancel {
            Some(token) => Some(token.observation_only(work)?),
            None => None,
        };
        let mut view = self.metadata_view(&self.context);
        view.cancel = cancel;
        view.context.set_proof_work(Some(work.clone()));
        Some(view)
    }

    /// This kernel for a question about one body alone, asked to word a refusal
    /// (`query::self_intersection::find_non_adjacent_crossing`), with the
    /// settings the answer may depend on: the origin shift, and those that are on or off. It reads contacts the same way whichever try of an
    /// operation asks ([`ContactReading::Exact`], an operation's first), and notes what was in
    /// doubt into records of its own: the operation's say which tries may help it, and a doubt
    /// about how two faces of one operand meet is none of the operation's
    /// (tangency-labs/solidcraft#42712).
    pub(crate) fn asking_of_one_body(&self) -> (Self, f64, [bool; 17]) {
        let mut view = self.metadata_view(&self.context);
        let own = &self.caches;
        view.caches.contacts = ContactReadings::by(ContactReading::Exact);
        view.caches.trace_ends = TraceEnds {
            closed: own.trace_ends.closed,
            ..TraceEnds::default()
        };
        view.caches.closing_hairs = ClosingHairs {
            carried_on: own.closing_hairs.carried_on,
            ..ClosingHairs::default()
        };
        // (what a view for a worker leaves at its default)
        let shift = own.origin_shift_scale.get();
        view.caches.origin_shift_scale.set(shift);
        for (to, from) in [
            (&view.caches.hold_trim_raise, &own.hold_trim_raise),
            (&view.caches.refit_raising_trims, &own.refit_raising_trims),
            (&view.caches.cover_across_sweeps, &own.cover_across_sweeps),
            (
                &view.caches.cover_spline_by_analytic,
                &own.cover_spline_by_analytic,
            ),
        ] {
            to.set(from.get());
        }
        let on = [
            own.hold_trim_raise.get(),
            own.refit_raising_trims.get(),
            own.cover_across_sweeps.get(),
            own.cover_spline_by_analytic.get(),
            own.prove_lazy_trim_raise,
            own.sample_long_trim_raise,
            own.refit_loose_trims.get(),
            own.trims_meet_at_vertex,
            own.exact_plane_lift.get(),
            own.close_trim_proofs_at_largest_gap.get(),
            own.loose_vertex_reach.get(),
            own.touching_wall_rules.get(),
            own.no_rim_reach.get(),
            own.trace_ends.closed,
            own.closing_hairs.carried_on,
            self.certify_geometry,
            self.trying_size,
        ];
        (view, shift, on)
    }

    /// Runs a bounded diagnostic query with the caller's cancellation signals and spent
    /// budget visible. Polls inside the diagnostic do not spend the operation's fuel.
    pub fn with_diagnostic_query<T>(&self, query: impl FnOnce(&Self) -> T) -> T {
        let Some(token) = self
            .cancel
            .as_ref()
            .filter(|token| token.observer.is_none() && token.counts_polls())
        else {
            return query(self);
        };
        let mut view = self.metadata_view(&self.context);
        let mut observer = token.clone();
        observer.observer = Some(CancelObserver::Diagnostic);
        view.cancel = Some(observer);
        query(&view)
    }
}

impl Kernel {
    /// `work` started on a worker thread with its own view of this kernel
    /// ([`Kernel::metadata_view`]: the shared memos, whose hits are what working them out
    /// gives, and local records), as the setback search's attempts run
    /// (`blend_setback::scale`). Its polls are this kernel's token's polls; dropping the
    /// [`Beside`] unjoined also stops it at its next poll, and it finishes unread. Callers
    /// keep their results the same whichever thread runs what, and run the work themselves
    /// where [`Beside::join`] has none.
    pub fn spawn_beside<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Kernel) -> T + Send + 'static,
    ) -> Beside<T> {
        /// The worker's stack, as the setback search's.
        const STACK: usize = 16 << 20;
        let stop = CancelToken::new();
        let mut view = self.metadata_view(&self.context);
        view.cancel = Some(match &self.cancel {
            Some(token) => token.either(&stop),
            None => stop.clone(),
        });
        let worker = std::thread::Builder::new()
            .stack_size(STACK)
            .spawn(move || work(&view))
            .ok();
        Beside { worker, stop }
    }
}

/// Work running beside the caller ([`Kernel::spawn_beside`]).
#[derive(Debug)]
pub struct Beside<T> {
    worker: Option<std::thread::JoinHandle<T>>,
    stop: CancelToken,
}

impl<T> Beside<T> {
    /// The work's answer; `None` where its thread did not start or did not finish.
    #[must_use]
    pub fn join(mut self) -> Option<T> {
        self.worker.take().and_then(|w| w.join().ok())
    }
}

impl<T> Drop for Beside<T> {
    /// Unjoined: the work is not wanted; it stops at its next poll.
    fn drop(&mut self) {
        if self.worker.is_some() {
            self.stop.cancel();
        }
    }
}

impl Kernel {
    /// Whether this kernel skips the build-time proofs ("Certify geometry" off): the negation of
    /// [`Kernel::certify_geometry`].
    #[must_use]
    pub const fn uncertified(&self) -> bool {
        !self.certify_geometry
    }

    /// Creates a kernel from options.
    #[must_use]
    pub fn new(options: &KernelOptions) -> Self {
        Self {
            tolerances: options.tolerances,
            seed: options.seed,
            caches: Caches::default(),
            context: Context::default(),
            upstream_ub_passed: Vec::new(),
            memoize_curve_caches: true,
            certify_geometry: true,
            trying_size: false,
            fixes: UpstreamFixes::default(),
            cancel: None,
            notify_records: crate::topology::topology::NotifyRecords::new(),
            blend_net_tolerance: Cell::new(0.0),
            blend_counts: Cell::new(crate::surface::procedural_blend::BlendCounts::default()),
            blend_station_memo: RefCell::new(
                crate::blend::fillet_section::definition::StationMemo::default(),
            ),
            station_nurbs: RefCell::default(),
            arena_notify_records: (
                std::sync::Weak::new(),
                crate::topology::topology::NotifyRecords::new(),
            ),
            blend_w_memo: RefCell::default(),
            loop_area_memo: RefCell::default(),
            check_memo: RefCell::default(),
            memo_key_text: MemoKeyText::default(),
            certificates: Arc::default(),
            blend_operation_scopes: Arc::default(),
            cusp_scopes: Arc::default(),
            work_counters: WorkCounters::default(),
            inset_crossings: InsetCrossings::default(),
            short_walls: ShortWalls::default(),
            foot_corners: FootCorners::default(),
            narrow_gaps: NarrowGaps::default(),
            parted_edges: PartedEdges::default(),
            zone_crossings: ZoneCrossings::default(),
            flat_rims: FlatRims::default(),
            closed_ledges: ClosedLedges::default(),
            whole_rims: WholeRims::default(),
            split_rims: SplitRims::default(),
            open_insets: OpenInsets::default(),
            curved_strips: CurvedStrips::default(),
            blend_face_log: None,
            rolled_creases: Vec::new(),
            coons_tangency_log: RefCell::new(None),
            #[cfg(feature = "profile")]
            profiler: crate::profile::Profiler::default(),
            #[cfg(test)]
            strip_probe: Arc::default(),
        }
    }

    /// Internal to file import, not a kernel option: runs `f` with lazily built UV trims
    /// raised by upstream's sampled distance instead of #18166's proved one, then restores
    /// the proved raise, whether `f` returns a value or an error.
    ///
    /// A file's translation builds every trim of every face it reads, and proving each one
    /// cost many times the translation (a 561-part assembly opened in 126 s instead of
    /// 20 s). Its trims are then raised as before #18166. A panic instead drops the kernel
    /// (solidcraft-smlib's `call_on` never reuses a kernel a panic interrupted), so no
    /// kernel keeps sampled trims past the import.
    ///
    /// Do not call this outside file import: https://github.com/tangency-labs/solidcore/issues/3368
    /// makes the proved raise fast enough for import and then removes this path, so one
    /// implementation remains.
    #[doc(hidden)]
    pub fn with_sampled_trim_raise<T>(&mut self, f: impl FnOnce(&mut Kernel) -> T) -> T {
        let proved = self.caches.prove_lazy_trim_raise;
        self.caches.prove_lazy_trim_raise = false;
        let out = f(self);
        self.caches.prove_lazy_trim_raise = proved;
        out
    }

    /// Internal to file import, not a kernel option: runs `f` with the UV trims built on long
    /// edges (more than 256 knots) raised by their sampled distance, as with "Certify
    /// geometry" off, or by the drop's own distance where that declines, instead of the proved
    /// one, then restores the proved raise. Every other edge is raised as without it.
    ///
    /// Sewing the faces of a file proves each trim again for every place it is asked at, and
    /// one proof cuts the edge at each of its knots first: a part with a thread's edges of
    /// 8,192 arcs took most of an hour to open (tangency-labs/solidcraft#37409). For a part that
    /// `topology::edgeuse::p3::has_very_long_edges` says it of. The result's
    /// check is the one every stitch has. As with [`Kernel::with_sampled_trim_raise`], a faster
    /// proof is what removes this path.
    #[doc(hidden)]
    pub fn with_long_trims_sampled<T>(&mut self, f: impl FnOnce(&mut Kernel) -> T) -> T {
        let held = std::mem::replace(&mut self.caches.sample_long_trim_raise, true);
        let out = f(self);
        self.caches.sample_long_trim_raise = held;
        out
    }

    /// Runs `f` as a boolean runs, with a UV trim built on an edge looser than
    /// `topology::edgeuse::p3`'s `LOOSE_EDGE` that would raise the edge fitted again, tighter
    /// ([`Caches::refit_loose_trims`]), then restores the previous mode, whether `f` returns a
    /// value or an error (tangency-labs/solidcraft#26422).
    pub fn with_loose_trim_refit<T>(&mut self, f: impl FnOnce(&mut Kernel) -> T) -> T {
        let held = self.caches.refit_loose_trims.replace(true);
        let out = f(self);
        self.caches.refit_loose_trims.set(held);
        out
    }

    /// Runs `f` with UV curves lifted onto planes exactly, then restores the previous mode,
    /// whether `f` returns a value or an error (tangency-labs/solidcraft#34865). A fitted lift is
    /// off by up to its tolerance, which on a sheet tens of metres wide can leave a gap the
    /// checks refuse. An exact one gives other faces (a round wall in one piece, not two), so a
    /// caller asks for it only where the operation was refused without it: what builds with the
    /// fitted lift keeps its faces, and the designs that refer to them.
    pub fn with_exact_plane_lift<T>(&mut self, f: impl FnOnce(&mut Kernel) -> T) -> T {
        let held = self.caches.exact_plane_lift.replace(true);
        let out = f(self);
        self.caches.exact_plane_lift.set(held);
        out
    }

    /// Whether [`Self::with_exact_plane_lift`] is running.
    #[must_use]
    pub fn lifts_exactly_onto_planes(&self) -> bool {
        self.caches.exact_plane_lift.get()
    }

    /// Runs `f` with a curve meeting a loose vertex only within half its tolerance of its
    /// edges' ends as well ([`Caches::loose_vertex_reach`]), then restores the previous mode,
    /// whether `f` returns a value or an error (tangency-labs/solidcraft#24694).
    pub(crate) fn with_loose_vertex_reach<T>(&mut self, f: impl FnOnce(&mut Kernel) -> T) -> T {
        let held = self.caches.loose_vertex_reach.replace(true);
        let out = f(self);
        self.caches.loose_vertex_reach.set(held);
        out
    }

    /// Runs `f` with round walls that lean apart by a hair kept as two walls
    /// ([`Caches::leaning_walls_apart`]), then restores the previous mode, whether `f` returns
    /// a value or an error (tangency-labs/solidcraft#36787).
    pub fn with_leaning_walls_apart<T>(&mut self, f: impl FnOnce(&mut Kernel) -> T) -> T {
        let held = self.caches.leaning_walls_apart.replace(true);
        let out = f(self);
        self.caches.leaning_walls_apart.set(held);
        out
    }

    /// Runs `f` with the offsets' rules for a curved wall that touches its neighbours at a corner
    /// of four faces ([`Caches::touching_wall_rules`]), then restores the previous mode, whether
    /// `f` returns a result or an error.
    pub fn with_touching_wall_rules<T>(&mut self, f: impl FnOnce(&mut Kernel) -> T) -> T {
        let held = self.caches.touching_wall_rules.replace(true);
        let r = f(self);
        self.caches.touching_wall_rules.set(held);
        r
    }

    /// Whether an offset takes the rules of [`Kernel::with_touching_wall_rules`].
    #[must_use]
    pub fn touching_wall_rules(&self) -> bool {
        self.caches.touching_wall_rules.get()
    }

    /// Runs `f` with rounds run on past an end where a curved side comes back (`on`) or not,
    /// and gives with its result whether one was; then restores the previous mode
    /// (tangency-labs/solidcraft#38310).
    pub fn with_rim_reach<T>(&mut self, on: bool, f: impl FnOnce(&mut Kernel) -> T) -> (T, bool) {
        let held = self.caches.no_rim_reach.replace(!on);
        let taken = self.caches.took_rim_reach.replace(false);
        let out = f(self);
        self.caches.no_rim_reach.set(held);
        (out, self.caches.took_rim_reach.replace(taken))
    }

    /// Runs `f`, with `walls` saying what becomes of a loft whose wall runs through itself, and
    /// gives with its result whether it made a loft whose wall had to be made again
    /// (tangency-labs/solidcraft#38194): where the body of such a loft then fails, its sections are
    /// the reason.
    pub fn with_loft_walls_noted<T>(
        &mut self,
        walls: crate::sweep::skin_through_stack::LoftWalls,
        f: impl FnOnce(&mut Kernel) -> T,
    ) -> (T, bool) {
        let held = self.caches.loft_walls_remade.replace(false);
        let before = self.caches.loft_walls.replace(walls);
        let out = f(self);
        self.caches.loft_walls.set(before);
        (out, self.caches.loft_walls_remade.replace(held))
    }

    /// Notes that a loft's wall was made again ([`Self::with_loft_walls_noted`]).
    pub(crate) fn note_loft_walls_remade(&self) {
        self.caches.loft_walls_remade.set(true);
    }

    /// Whether rounds are run on past an end where a curved side comes back
    /// ([`Self::with_rim_reach`]).
    #[must_use]
    pub fn runs_on_to_rims(&self) -> bool {
        !self.caches.no_rim_reach.get()
    }

    /// Notes that a round is run on so ([`Self::with_rim_reach`]).
    pub fn note_rim_reach(&self) {
        self.caches.took_rim_reach.set(true);
    }

    /// Runs `f` with every trace that stops just short of the boundary point it was to end on
    /// closed onto it (`closed`) or left as it is, and gives with its result whether one was left
    /// short; then restores the previous mode (tangency-labs/solidcraft#36057).
    pub fn with_trace_ends_closed<T>(
        &mut self,
        closed: bool,
        f: impl FnOnce(&mut Kernel) -> T,
    ) -> (T, bool) {
        let ends = TraceEnds {
            closed,
            left_short: Arc::default(),
        };
        let left_short = Arc::clone(&ends.left_short);
        let held = std::mem::replace(&mut self.caches.trace_ends, ends);
        let out = f(self);
        self.caches.trace_ends = held;
        (out, left_short.load(Ordering::Relaxed))
    }

    /// Runs `f` with the pieces a seam cuts the crossing of two nearly touching surfaces into
    /// `joined`, or left as they were traced, and gives with its result whether any were left that
    /// would be joined; then restores the previous mode (tangency-labs/solidcraft#39711).
    pub fn with_side_pieces<T>(
        &mut self,
        joined: bool,
        f: impl FnOnce(&mut Kernel) -> T,
    ) -> (T, bool) {
        let left = Arc::default();
        let pieces = SidePieces {
            joined,
            left: Some(Arc::clone(&left)),
            lost: RefCell::default(),
        };
        let held = std::mem::replace(&mut self.caches.side_pieces, pieces);
        let out = f(self);
        self.caches.side_pieces = held;
        (out, left.load(Ordering::Relaxed))
    }

    /// Runs `f` with every hair of a trimmed offset that closes to a point carried on until it does
    /// not (`carried_on`) or left as it is, and gives with its result whether one was left; then
    /// restores the previous mode (tangency-labs/solidcraft#40953). Carrying one on moves where the
    /// walls beside it meet, so it is for a shell refused without it.
    pub fn with_closing_hairs<T>(
        &mut self,
        carried_on: bool,
        f: impl FnOnce(&mut Kernel) -> T,
    ) -> (T, bool) {
        let hairs = ClosingHairs {
            carried_on,
            left: Arc::default(),
        };
        let left = Arc::clone(&hairs.left);
        let held = std::mem::replace(&mut self.caches.closing_hairs, hairs);
        let out = f(self);
        self.caches.closing_hairs = held;
        (out, left.load(Ordering::Relaxed))
    }

    /// Whether a hair of an offset that closes to a point is to be carried on
    /// ([`Self::with_closing_hairs`]); else it is noted as left.
    pub(crate) fn carries_closing_hair_on(&self) -> bool {
        let hairs = &self.caches.closing_hairs;
        if !hairs.carried_on {
            hairs.left.store(true, Ordering::Relaxed);
        }
        hairs.carried_on
    }

    /// Whether this kernel runs a refused round's second try ([`Self::with_trace_ends_closed`]).
    #[must_use]
    pub fn trace_ends_closed(&self) -> bool {
        self.caches.trace_ends.closed
    }

    /// Notes for [`Self::with_trace_ends_closed`]'s caller that something was left as traced
    /// which the second try does: there, a round's corner whose tolerance was not grown.
    pub fn note_left_short(&self) {
        self.caches.trace_ends.note_left_short();
    }

    /// How this kernel's intersections read a contact that could be a touching line or a
    /// narrow coincident strip, and where they note what they read ([`ContactReadings`]).
    #[must_use]
    pub const fn contact_readings(&self) -> &ContactReadings {
        &self.caches.contacts
    }

    /// Reads such contacts by `readings` from now on ([`Kernel::contact_readings`]).
    pub fn set_contact_readings(&mut self, readings: ContactReadings) {
        self.caches.contacts = readings;
    }

    /// Not upstream (tangency-labs/solidcraft#38397): with `always`, two UV trims that miss each
    /// other at a vertex meet at the vertex's UV point even where that raises an edge's tolerance
    /// and the end of one of them would not. Off by default. A caller sets it for a whole
    /// operation: a blend's try at a looser tolerance, which builds as it always has.
    pub fn set_trims_meet_at_vertex(&mut self, always: bool) {
        self.caches.trims_meet_at_vertex = always;
    }

    /// Not upstream: what [`Self::set_trims_meet_at_vertex`] set.
    #[must_use]
    pub fn trims_meet_at_vertex(&self) -> bool {
        self.caches.trims_meet_at_vertex
    }

    /// Not upstream (tangency-labs/solidcraft#21194): with `apart`, a boolean whose operands meet
    /// where a cylinder lies along a flat face, sunk into it by more than the coincidence
    /// tolerance and no more than the sum of their zones, works at a finer zone that tells the
    /// two apart (`boolean::operand_tolerances`). Off by default. A caller sets it for the second
    /// try at a boolean refused without it, so every boolean that builds keeps its result.
    pub fn set_sunk_cylinders_apart(&mut self, apart: bool) {
        self.caches.sunk_cylinders_apart.set(apart);
    }

    /// Not upstream: what [`Self::set_sunk_cylinders_apart`] set.
    #[must_use]
    pub fn sunk_cylinders_apart(&self) -> bool {
        self.caches.sunk_cylinders_apart.get()
    }

    /// Runs `f` with each new UV trim's distance proof closing its pieces at the largest gap
    /// it has evaluated ([`Caches::close_trim_proofs_at_largest_gap`]), then restores the
    /// previous mode, whether `f` returns a value or an error (T349).
    pub(crate) fn with_trim_proofs_closed_at_largest_gap<T>(
        &mut self,
        f: impl FnOnce(&mut Kernel) -> T,
    ) -> T {
        let held = self.caches.close_trim_proofs_at_largest_gap.replace(true);
        let out = f(self);
        self.caches.close_trim_proofs_at_largest_gap.set(held);
        out
    }

    /// Runs `f` with every UV trim it builds leaving its edge's tolerance as it is (see
    /// [`Caches::hold_trim_raise`]), then restores the previous mode, whether `f` returns a
    /// value or an error: the validate-only tolerance pass's `bValidateOnly`, carried for the
    /// pass instead of written to the B-rep it checks (#21105).
    pub(crate) fn with_held_trim_raise<T>(&mut self, f: impl FnOnce(&mut Kernel) -> T) -> T {
        let held = self.caches.hold_trim_raise.replace(true);
        let out = f(self);
        self.caches.hold_trim_raise.set(held);
        out
    }

    /// Runs `f` with [`Caches::hold_trim_raise`] set through `&Kernel`, restoring the
    /// previous mode on return or unwind (#21105).
    pub(crate) fn with_held_trim_raise_ref<T>(&self, f: impl FnOnce(&Kernel) -> T) -> T {
        struct Guard<'a>(&'a Cell<bool>, bool);
        impl Drop for Guard<'_> {
            fn drop(&mut self) {
                self.0.set(self.1);
            }
        }
        let held = self.caches.hold_trim_raise.replace(true);
        let _guard = Guard(&self.caches.hold_trim_raise, held);
        f(self)
    }

    /// Magnitude of the temporary origin shift currently active on this kernel (`0.0` when
    /// none).
    #[must_use]
    pub(crate) fn origin_shift_scale(&self) -> f64 {
        self.caches.origin_shift_scale.get()
    }

    /// Not upstream (tangency-labs/solidcraft#40674): the size (largest coordinate) of
    /// `point` where it lies in the model: `point` itself, or, while a boolean has its
    /// operands moved to the origin, the point moved back.
    #[must_use]
    pub(crate) fn size_in_model(&self, point: crate::geom::vector3d::Vec3) -> f64 {
        let [x, y, z] = self.caches.origin_shift_back.get();
        (point + crate::geom::vector3d::Vec3::new(x, y, z)).max_dimension()
    }

    /// What the profiler recorded since the last call (feature `profile`;
    /// [`crate::profile::Profiler::take`]); the records then start afresh.
    #[cfg(feature = "profile")]
    #[must_use]
    pub fn take_profile(&self) -> crate::profile::Profile {
        self.profiler.take()
    }

    /// Installs `token` as this kernel's cooperative cancellation token.
    ///
    /// Inputs borrowed mutably by an operation when `token.cancel()` is observed may be
    /// left partially modified, as on any other error return.
    pub fn set_cancel_token(&mut self, token: CancelToken) {
        self.cancel = Some(token);
    }

    /// Removes any configured cooperative cancellation token (`None`).
    pub fn clear_cancel_token(&mut self) {
        self.cancel = None;
    }

    /// The configured [`CancelToken`], if any.
    #[must_use]
    #[inline]
    pub const fn cancel_token(&self) -> Option<&CancelToken> {
        self.cancel.as_ref()
    }

    /// Polls [`Self::cancel`] (`false` when unset).
    #[must_use]
    #[inline]
    pub fn is_cancelled(&self) -> bool {
        match &self.cancel {
            Some(token) => token.is_cancelled(),
            None => false,
        }
    }

    /// Polls [`Self::cancel`] and returns `Err(SolidError::Cancelled { operation })` when
    /// cancellation has been signalled.
    ///
    /// # Errors
    ///
    /// [`SolidError::Cancelled`] when [`Self::cancel`] is `Some` and cancelled.
    #[inline]
    pub fn check_cancelled(&self, operation: &'static str) -> crate::Result<()> {
        if let Some(token) = &self.cancel {
            return token.check(operation);
        }
        Ok(())
    }

    /// Observes real cancellation flags without spending geometry fuel or optional work.
    ///
    /// # Errors
    /// [`SolidError::Cancelled`] when a real cancellation flag has been set.
    pub(crate) fn check_real_cancelled(&self, operation: &'static str) -> crate::Result<()> {
        if self
            .cancel
            .as_ref()
            .is_some_and(CancelToken::is_explicitly_cancelled)
        {
            return Err(SolidError::Cancelled { operation });
        }
        Ok(())
    }

    /// A generator at the start of the sequence of the kernel's [seed](Self::seed).
    ///
    /// A call that draws random numbers makes one for itself and draws from it, so what it
    /// draws is a function of the seed and of its own inputs, never of what ran on the
    /// kernel before: the same call on the same input draws the same numbers.
    #[must_use]
    pub const fn seeded_rng(&self) -> Rng {
        Rng::new(self.seed)
    }

    /// Records that an operation went past upstream undefined behaviour `id` (see
    /// [`Kernel::upstream_ub_passed`]).
    pub fn note_upstream_ub(&mut self, id: &'static str) {
        if !self.upstream_ub_passed.contains(&id) {
            self.upstream_ub_passed.push(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_turns_every_flag_on_and_default_none() {
        assert!(UpstreamFixes::all().flags().all(|(_, on)| on));
        assert!(UpstreamFixes::default().flags().all(|(_, on)| !on));
        assert_eq!(
            UpstreamFixes::all().flags().count(),
            UpstreamFixes::NAMES.len()
        );
    }

    /// Each note is read back as itself alone, and a clone keeps into the same record.
    #[test]
    fn a_note_is_read_as_no_other() {
        type Take = fn(&ContactReadings);
        let read = |take: Take| {
            let readings = ContactReadings::default();
            take(&readings.clone());
            (
                readings.others().collect::<Vec<_>>(),
                [
                    readings.gave_exact(),
                    readings.turned_a_pair(),
                    readings.hook_in_doubt(),
                    readings.split_at_tolerance(),
                    readings.touched_along_a_strip(),
                    readings.along_in_part(),
                    readings.had_line_beside(),
                    readings.took_a_walls_own_curve(),
                    readings.lacked_strip_edges(),
                ],
            )
        };
        let none = [false; 9];
        assert_eq!(read(|_| ()), (vec![], none));
        assert_eq!(
            read(|r| r.note(true)),
            (vec![ContactReading::Coincident], none)
        );
        assert_eq!(
            read(|r| r.note(false)),
            (vec![ContactReading::Touching], none)
        );
        assert_eq!(
            read(ContactReadings::note_between),
            (vec![ContactReading::Between], none)
        );
        let one_patch = ContactReadings::default().one_patch();
        assert!(one_patch.takes_one_patch() && !one_patch.touched_along_a_strip());
        let with_edges = ContactReadings::default().with_strip_edges();
        assert!(with_edges.takes_one_patch() && with_edges.takes_strip_edges());
        assert!(!with_edges.touched_along_a_strip() && !with_edges.lacked_strip_edges());
        assert!(!one_patch.takes_strip_edges());
        let taken: [Take; 9] = [
            ContactReadings::note_exact,
            ContactReadings::note_pair_turned,
            ContactReadings::note_hook_in_doubt,
            ContactReadings::note_split_at_tolerance,
            |r| assert!(!r.takes_one_patch()),
            |r| {
                assert!(r.coincides_in_part());
                assert!(!r.along_all_over().coincides_in_part());
            },
            ContactReadings::note_line_beside,
            ContactReadings::note_walls_own_curve,
            |r| assert!(!r.takes_strip_edges()),
        ];
        for (at, take) in taken.into_iter().enumerate() {
            let mut alone = none;
            alone[at] = true;
            assert_eq!(read(take), (vec![], alone));
        }
    }

    /// Only the first reading notes a point past its tolerance: a later try that reads such points
    /// by their tolerances has nothing more to try.
    #[test]
    fn a_point_past_its_tolerance_is_noted_until_read_so() {
        let first = ContactReadings::default();
        assert!(first.points_by_tolerance().reads_points_by_tolerance());
        assert!(!first.point_past_tolerance());
        assert!(!first.reads_points_by_tolerance());
        assert!(first.point_past_tolerance());
    }

    /// #42255: a doubt met while only asking is no doubt of the operation; one met before stays.
    #[test]
    fn a_doubt_met_while_only_asking_is_not_noted() {
        let readings = ContactReadings::default();
        assert!(readings.only_asking(|| readings.coincides_in_part()));
        assert!(!readings.along_in_part());
        assert!(readings.coincides_in_part());
        assert!(readings.only_asking(|| readings.coincides_in_part()));
        assert!(readings.along_in_part());
    }

    #[test]
    fn kernel_is_send() {
        fn assert_send<T: Send + core::fmt::Debug>() {}
        fn assert_send_sync<T: Send + Sync + Clone + core::fmt::Debug + Default>() {}
        assert_send::<Kernel>();
        assert_send_sync::<CancelToken>();
    }

    #[test]
    fn either_token_fires_with_each_and_cancels_only_its_own() {
        let (a, b, c) = (CancelToken::new(), CancelToken::new(), CancelToken::new());
        let ab = a.either(&b);
        let abc = ab.either(&c);
        assert!(!ab.is_cancelled() && !abc.is_cancelled());
        c.cancel();
        assert!(abc.is_cancelled() && !ab.is_cancelled());
        c.reset();
        b.cancel();
        assert!(ab.is_cancelled() && abc.is_cancelled() && !a.is_cancelled());
        b.reset();
        ab.cancel();
        assert!(a.is_cancelled() && !b.is_cancelled() && abc.is_cancelled());
    }

    #[test]
    fn fuel_runs_out_after_its_limit_as_out_of_fuel_and_cancel_stays_cancel() {
        let t = CancelToken::with_fuel(2);
        assert_eq!(t.out_of_fuel(), None);
        assert_eq!(t.check("kernel::a"), Ok(()));
        assert_eq!(t.check("kernel::b"), Ok(()));
        assert_eq!(
            t.check("kernel::c"),
            Err(SolidError::OutOfFuel {
                operation: "kernel::c",
                spent: 3,
                limit: 2,
            })
        );
        assert!(t.is_cancelled() && t.check("kernel::d").is_err_and(|e| e.is_out_of_fuel()));
        assert_eq!(t.out_of_fuel(), Some((5, 2)), "reading spends nothing");
        // sub-kernels share the tank through clones and joined tokens
        t.reset();
        let app = CancelToken::new();
        let joined = t.either(&app);
        let mut k = Kernel::default();
        k.set_cancel_token(joined.clone());
        assert_eq!(k.check_cancelled("kernel::e"), Ok(()));
        assert!(!k.is_cancelled());
        assert!(k
            .check_cancelled("kernel::f")
            .is_err_and(|e| e.is_out_of_fuel() && e.is_cancelled()));
        assert_eq!(joined.out_of_fuel(), Some((3, 2)));
        // the application's cancel is a cancel, even with the tank empty
        app.cancel();
        assert_eq!(
            k.check_cancelled("kernel::g"),
            Err(SolidError::cancelled("kernel::g"))
        );
        // an after_polls token is no fuel: its stop stays a cancel
        let p = CancelToken::after_polls(1);
        assert_eq!(p.out_of_fuel(), None);
        assert_eq!(
            p.check("kernel::h"),
            Err(SolidError::cancelled("kernel::h"))
        );
        assert_eq!(
            CancelToken::with_fuel(0)
                .check("kernel::i")
                .map_err(|e| e.kind()),
            Err(crate::error::ErrorKind::OutOfFuel)
        );
    }

    #[test]
    fn after_polls_cancels_from_its_nth_poll_and_counts_every_poll() {
        assert_eq!(CancelToken::new().polls(), None);
        let t = CancelToken::after_polls(3);
        assert_eq!(t.polls(), Some(0));
        assert!(!t.is_cancelled());
        assert_eq!(t.check("kernel::test"), Ok(()));
        assert_eq!(
            t.check("kernel::test"),
            Err(SolidError::cancelled("kernel::test"))
        );
        // cancelled from the third poll on, and every poll counted
        assert!(t.is_cancelled());
        assert_eq!(t.polls(), Some(4));
        // a clone shares the count; a kernel's polls are the token's
        let mut k = Kernel::default();
        k.set_cancel_token(t.clone());
        t.reset();
        assert_eq!(t.polls(), Some(0));
        assert!(!k.is_cancelled());
        assert_eq!(k.check_cancelled("kernel::test"), Ok(()));
        assert!(k.is_cancelled());
        assert_eq!(t.polls(), Some(3));
        // from the first poll for 0 and 1; cancel() at once
        assert!(CancelToken::after_polls(0).is_cancelled());
        assert!(CancelToken::after_polls(1).is_cancelled());
        let c = CancelToken::after_polls(u64::MAX);
        assert!(!c.is_cancelled());
        c.cancel();
        assert!(c.is_cancelled());
        assert_eq!(c.polls(), Some(2));
    }

    #[test]
    fn either_counts_a_poll_on_each_counting_token_of_its_chain() {
        let (a, b) = (
            CancelToken::after_polls(u64::MAX),
            CancelToken::after_polls(2),
        );
        let ab = a.either(&b);
        assert!(!ab.is_cancelled());
        // the joined token counts as a, and its poll is one of a and one of b
        assert_eq!(
            (ab.polls(), a.polls(), b.polls()),
            (Some(1), Some(1), Some(1))
        );
        // b's second poll cancels b and the joined token, not a
        assert!(ab.is_cancelled());
        assert!(b.is_cancelled() && !a.is_cancelled());
        assert_eq!((a.polls(), b.polls()), (Some(3), Some(3)));
        // a token that counts nothing, joined with b: b counts the poll, the joined token none
        let plain = CancelToken::new().either(&b);
        assert!(plain.is_cancelled());
        assert_eq!((plain.polls(), b.polls()), (None, Some(4)));
        // a's countdown is the joined token's too, and an earlier cancel skips no count
        let (c, d) = (
            CancelToken::after_polls(1),
            CancelToken::after_polls(u64::MAX),
        );
        let cd = c.either(&d);
        assert!(cd.is_cancelled() && cd.is_cancelled());
        assert_eq!((c.polls(), d.polls()), (Some(2), Some(2)));
    }

    /// Work beside the caller answers through `join`, counts its polls on the caller's token,
    /// and, dropped unjoined, stops at its next poll without the caller's token firing.
    #[test]
    fn work_beside_answers_counts_its_polls_and_stops_when_dropped() {
        let mut k = Kernel::default();
        assert_eq!(k.spawn_beside(|_| 7).join(), Some(7));

        let counted = CancelToken::after_polls(u64::MAX);
        k.set_cancel_token(counted.clone());
        let polled = k.spawn_beside(|view| view.check_cancelled("kernel::test"));
        assert_eq!(polled.join(), Some(Ok(())));
        assert_eq!(counted.polls(), Some(1));

        let (started, ready) = std::sync::mpsc::channel();
        let (stopped, done) = std::sync::mpsc::channel();
        let beside = k.spawn_beside(move |view| {
            let _ = started.send(());
            while view.check_cancelled("kernel::test").is_ok() {
                std::thread::yield_now();
            }
            let _ = stopped.send(());
        });
        ready.recv().unwrap();
        drop(beside);
        done.recv_timeout(std::time::Duration::from_secs(30))
            .unwrap();
        assert!(!k.is_cancelled());
    }

    #[test]
    fn cancel_token_round_trip() {
        let mut k = Kernel::default();
        assert!(k.cancel.is_none());
        assert!(k.cancel_token().is_none());
        assert!(!k.is_cancelled());
        assert_eq!(k.check_cancelled("kernel::test"), Ok(()));

        let token = CancelToken::new();
        k.set_cancel_token(token.clone());
        assert!(k.cancel_token().is_some());
        assert!(!k.is_cancelled());
        assert!(format!("{token:?}").contains("false"));
        assert_eq!(k.check_cancelled("kernel::test"), Ok(()));

        token.cancel();
        assert!(k.is_cancelled());
        assert!(format!("{token:?}").contains("true"));
        assert_eq!(
            k.check_cancelled("kernel::test"),
            Err(SolidError::cancelled("kernel::test"))
        );

        token.reset();
        assert!(!k.is_cancelled());
        assert_eq!(k.check_cancelled("kernel::test"), Ok(()));

        k.clear_cancel_token();
        assert!(k.cancel.is_none());
        assert_eq!(k.check_cancelled("kernel::test"), Ok(()));
    }

    #[test]
    fn work_counters_count_until_reset() {
        let k = Kernel::default();
        let w = &k.work_counters;
        let counts = |w: &WorkCounters| {
            (
                w.face_pairs(),
                w.loops_classified(),
                w.wall_body_copies(),
                w.proto_edge_intersections(),
                w.loop_walks(),
                w.ball_certified_roots(),
                w.shell_traversal_faces(),
                w.proto_vertex_point_solves(),
                w.merge_record_visits(),
                w.infinite_region_searches(),
                w.curved_edge_runs(),
            )
        };
        assert_eq!(counts(w), (0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0));
        w.add_face_pair();
        w.add_face_pair();
        w.add_loop_classified();
        w.add_wall_body_copy();
        w.add_proto_edge_intersection();
        w.add_loop_walk();
        w.add_loop_walk();
        w.add_loop_walk();
        w.add_ball_certified_root();
        w.add_shell_traversal_face();
        w.add_proto_vertex_point_solve();
        w.add_merge_record_visits(3);
        w.add_infinite_region_search();
        w.add_infinite_region_search();
        w.add_curved_edge_run();
        assert_eq!(counts(w), (2, 1, 1, 1, 3, 1, 1, 1, 3, 2, 1));
        // each kernel counts its own work
        assert_eq!(Kernel::default().work_counters.face_pairs(), 0);
        w.reset();
        assert_eq!(counts(w), (0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0));
    }

    #[test]
    fn default_tolerances_match_smmath() {
        let t = Tolerances::default();
        assert_eq!(t.zone_tol_3d, 1.0e-5);
        assert_eq!(t.xsect_tol_3d, 2.0e-5);
        assert_eq!(t.approx_tol_3d, 5.0e-6);
        assert_eq!(t.ang_tol_rad(), 0.5 * crate::math::PI / 180.0);
    }

    #[test]
    fn splitmix64_reference_sequence() {
        // Reference values of SplitMix64 seeded with 0 (Vigna's splitmix64.c).
        let mut r = Rng::new(0);
        assert_eq!(r.next_u64(), 0xE220_A839_7B1D_CDAF);
        assert_eq!(r.next_u64(), 0x6E78_9E6A_A1B9_65F4);
        assert_eq!(r.next_u64(), 0x06C4_5D18_8009_454F);
    }

    #[test]
    fn rng_is_deterministic_and_in_range() {
        let mut k1 = Kernel::default();
        let k2 = Kernel::new(&KernelOptions::default());
        let (mut r1, mut r2) = (k1.seeded_rng(), k2.seeded_rng());
        for _ in 0..1000 {
            let a = r1.next_f64();
            assert_eq!(a, r2.next_f64());
            assert!((0.0..1.0).contains(&a));
            let s = r1.next_signed_unit();
            assert_eq!(s, r2.next_signed_unit());
            assert!((-1.0..1.0).contains(&s));
        }
        k1.caches.clear();
    }

    /// Every generator a kernel hands out starts at its seed, however many were handed out
    /// and drawn from before; another seed gives another sequence.
    #[test]
    fn every_seeded_rng_starts_at_the_kernels_seed() {
        let k = Kernel::new(&KernelOptions {
            seed: 12_345,
            ..KernelOptions::default()
        });
        assert_eq!(k.seed, 12_345);
        let mut first = k.seeded_rng();
        let drawn: Vec<u64> = (0..5).map(|_| first.next_u64()).collect();
        let mut second = k.seeded_rng();
        assert_eq!(second, Rng::new(12_345));
        assert_eq!((0..5).map(|_| second.next_u64()).collect::<Vec<_>>(), drawn);
        assert_eq!(Kernel::default().seed, Rng::DEFAULT_SEED);
        assert_ne!(Kernel::default().seeded_rng().next_u64(), drawn[0]);
    }
    #[test]
    fn optional_query_observes_cancellation_without_spending_geometry_fuel() {
        let original = CancelToken::with_fuel(3);
        let work = crate::geom::context::ProofWork::new(crate::prism::sheet::READ_WORK);
        let query = original.observation_only(&work).unwrap();
        for _ in 0..100 {
            assert!(query.check("query").is_ok());
        }
        assert_eq!(original.polls(), Some(0));
        assert_eq!(original.out_of_fuel(), None);
        assert!(original.check("geometry").is_ok());
        assert_eq!(original.polls(), Some(1));
        assert!(query.check("query").is_ok());
        assert_eq!(original.polls(), Some(1));
        original.cancel();
        assert!(query
            .check("query")
            .is_err_and(|e| matches!(e, SolidError::Cancelled { .. })));
        assert_eq!(original.polls(), Some(1));
    }

    #[test]
    fn optional_query_preserves_joined_real_stop_reasons_without_counting() {
        let fuel = CancelToken::with_fuel(1);
        let other = CancelToken::after_polls(2);
        let original = fuel.either(&other);
        let work = crate::geom::context::ProofWork::new(crate::prism::sheet::READ_WORK);
        let query = original.observation_only(&work).unwrap();
        assert!(query.check("query").is_ok());
        assert_eq!(fuel.polls(), Some(0));
        assert_eq!(other.polls(), Some(0));
        assert!(fuel.check("geometry").is_ok());
        assert!(fuel.check("geometry").is_err_and(|e| e.is_out_of_fuel()));
        assert!(matches!(
            query.check("query"),
            Err(SolidError::OutOfFuel {
                spent: 2,
                limit: 1,
                ..
            })
        ));
        other.cancel();
        assert!(query
            .check("query")
            .is_err_and(|e| matches!(e, SolidError::Cancelled { .. })));
        assert_eq!(fuel.polls(), Some(2));
        assert_eq!(other.polls(), Some(0));
    }

    #[test]
    fn optional_query_work_stop_does_not_cancel_or_spend_original_token() {
        let original = CancelToken::with_fuel(3);
        let work = crate::geom::context::ProofWork::new(crate::prism::sheet::READ_WORK);
        let query = original.observation_only(&work).unwrap();
        assert!(!work.charge(None));
        assert!(query
            .check("optional proof")
            .is_err_and(|e| e.is_out_of_fuel()));
        assert_eq!(original.polls(), Some(0));
        assert_eq!(original.out_of_fuel(), None);
        assert!(original.check("geometry").is_ok());
        assert!(original.observation_only(&work).is_none());
    }
    #[test]
    fn proof_kernel_view_observes_without_spending_original_fuel() {
        let token = CancelToken::with_fuel(3);
        let mut original = Kernel::default();
        original.set_cancel_token(token.clone());
        let work = crate::geom::context::ProofWork::new(crate::prism::sheet::READ_WORK);
        let view = original.optional_proof_view(&work).unwrap();
        assert_eq!(view.seed, original.seed);
        assert_eq!(view.memoize_curve_caches, original.memoize_curve_caches);
        for _ in 0..100 {
            assert!(view.check_cancelled("query").is_ok());
        }
        assert_eq!(token.polls(), Some(0));
        token.cancel();
        assert!(view
            .check_cancelled("query")
            .is_err_and(|e| matches!(e, SolidError::Cancelled { .. })));
        assert_eq!(token.polls(), Some(0));
    }

    #[test]
    fn diagnostic_query_observes_external_cancel_without_spending_fuel() {
        let fuel = CancelToken::with_fuel(1);
        let stop = CancelToken::new();
        let mut kernel = Kernel::default();
        kernel.set_cancel_token(fuel.either(&stop));
        kernel.with_diagnostic_query(|query| {
            for _ in 0..3 {
                assert!(query.check_cancelled("diagnostic").is_ok());
            }
            assert!(kernel.check_cancelled("geometry").is_ok());
            assert!(kernel
                .check_cancelled("geometry")
                .is_err_and(|e| e.is_out_of_fuel()));
            assert!(query
                .check_cancelled("diagnostic")
                .is_err_and(|e| e.is_out_of_fuel()));
            stop.cancel();
            assert!(matches!(
                query.check_cancelled("diagnostic"),
                Err(SolidError::Cancelled { .. })
            ));
        });
        assert_eq!(fuel.polls(), Some(2));
    }

    #[test]
    fn extracted_ordinary_metadata_view_keeps_its_existing_polling_behavior() {
        let token = CancelToken::with_fuel(3);
        let mut original = Kernel::default();
        original.set_cancel_token(token.clone());
        let view = original.metadata_view(&original.context);
        assert!(view.check_cancelled("ordinary cache").is_ok());
        assert_eq!(token.polls(), Some(1));
    }

    #[test]
    fn a_later_real_flag_dominates_a_spent_optional_poll_allowance() {
        // Owner64 + observation token64 leave exactly0 or1 optional poll unit.
        for allowance in [128, 129] {
            let fuel = CancelToken::with_fuel(0);
            assert!(fuel.check("geometry").unwrap_err().is_out_of_fuel());
            let flag = CancelToken::new();
            let joined = fuel.either(&flag);
            let work = crate::geom::context::ProofWork::new(allowance);
            let observed = joined.observation_only(&work).unwrap();
            flag.cancel();
            let error = observed.check("optional pair").unwrap_err();
            assert!(matches!(error, SolidError::Cancelled { .. }));
            assert_eq!(fuel.polls(), Some(1));
        }
    }
}
