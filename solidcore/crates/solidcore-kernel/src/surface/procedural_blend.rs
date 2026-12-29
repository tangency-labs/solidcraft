//! A blend surface stored as its definition (opt-in, not upstream): the two surfaces the
//! ball rolls on, its radius or radius law, the section's order and thumbweight rule and
//! the leader that fixes its parameter. Its net, a certified B-spline approximation, is
//! what bounds, seeds, the surface cache and tessellation use.
//!
//! Not in the pinned upstream: the SolidCraft fork's `source/SMLib/inc/SmProceduralBlend.h`,
//! `source/SMLib/src/SmProceduralBlend.cpp` and `source/SMLib/inc/SmBlendNetScope.h`
//! (tangency-labs/smlib@014f66f, c6d9b9a and bb9f45e, smlib#79, merged at 5e8c9c1).
//!
//! | Rust                                         | Fork                                         |
//! |----------------------------------------------|----------------------------------------------|
//! | [`ProceduralBlend`]                          | `SmProceduralBlend`                          |
//! | [`BlendDefinition`]                          | its definition members (`m_apSupport` .. `m_bSwapped`) |
//! | [`ProceduralBlend::create`]                  | `SmProceduralBlend::Create`                  |
//! | [`ProceduralBlend::net`]                     | the `SmBSplineSurface` base (its evaluators called explicitly) |
//! | [`ProceduralBlend::depth`]                   | `GetDepth`                                   |
//! | [`ProceduralBlend::definition_parameters`]   | `DefinitionParameters`                       |
//! | `reparametrize_map` (private)                | `ReparametrizeMap`                           |
//! | [`ProceduralBlend::toggle_swap_uv_bit`]      | `ToggleSwapUVBit`                            |
//! | [`ProceduralBlend::same_definition`]         | `operator==` (past the net's)                |
//! | [`ProceduralBlend::read_from_db`], `read_curve` (private) | `ReadFromDB`, `sm_ReadCurve`     |
//! | [`ProceduralBlend::evaluate_definition`]     | `EvaluateDefinition` ([`crate::blend::fillet_section::definition`]) |
//! | [`PROCEDURAL_BLEND_TYPE`], [`BLEND_MAX_DEPTH`] | `SmProceduralBlend_TYPE`, `SM_BLEND_MAX_DEPTH` |
//! | [`NetScope`], [`NetScope::is_active`]        | `SmBlendNetScope`, `IsActive` (#2510: with the caller's tolerance, [`NetScope::within`]) |
//! | [`ProceduralBlend::recertify`], [`recertify_faces`] | not in the fork (#2388; the Ball's `SmBallPatch::IsOnSphere` is its counterpart) |
//! | [`record`], [`convert`]                      | not in the fork (#2388: the definition as plain data) |
//! | [`chamfer`], order 0                         | not in the fork (#2486: a chamfer, the chord, its sizes kept) |
//! | [`BlendCounts`]                              | `SmBlendCounts` (`GetCounts`, `ResetCounts` on [`crate::kernel::Kernel`]) |
//!
//! Deviations:
//! - **Kernel state.** The fork's `thread_local` net-scope depth and its process-wide
//!   evaluation counts are fields of [`crate::kernel::Kernel`] (`blend_net_tolerance`,
//!   `blend_counts`). They are `Cell`s: the evaluators that read the scope and count their
//!   work take `&Kernel` (every surface evaluation does), so they cannot take
//!   `&mut Kernel`. A `Cell` keeps the kernel `Send`, and the values are deterministic
//!   (one kernel, one thread at a time).
//! - **The scope's tolerance (#2510).** The fork's scope is a depth: inside it every blend
//!   is its net. Here a scope carries the tolerance its caller needs, and a blend is its
//!   net where its certified bound is at most that tolerance ([`ProceduralBlend::net_answers`]),
//!   its definition elsewhere; [`NetScope::new`] is the fork's scope (any bound). A
//!   definition's station solve evaluates its supports as their definitions
//!   ([`NetScope::exact`]), so S stays exact to rounding inside any scope.
//! - **Identity.** The fork's serial (`m_lSerial`, from the process-wide `s_lLastSerial`)
//!   is a [`DefinitionIdentity`] the definition holds, compared by identity: unique
//!   among every definition alive in any kernel, so the station memo of one kernel never
//!   takes the station of a definition another kernel (another thread) made (#2388).
//! - **Ownership.** The supports, the leader, the seeds and the law are owned values, not
//!   pointers; a copy is a deep copy, as the fork's `CopyDefinition`.
//! - **Sides at the domain's ends.** The fork takes the partials on the side of s its
//!   caller's flags name everywhere. At an end of the domain the side is the one inside
//!   it here, as a B-spline's end is its end span's: an end station on a support's knot
//!   line (the old boundary of a support's extension, only G1 there) took the support's
//!   partials past it, and the round's tangent along s at its end was the extension's.
//! - **Nesting.** A support may itself be a procedural blend, at most
//!   [`BLEND_MAX_DEPTH`] deep (the fork's cap, checked at [`ProceduralBlend::create`]),
//!   so every walk over the supports is bounded by 3.

pub mod bead;
pub mod chamfer;
pub mod convert;
pub mod corner;
pub mod exact;
pub mod offset;
pub mod record;

use crate::math::det;
use std::cell::Cell;
use std::sync::Arc;

use crate::blend::fillet_section::section::GnSectionFsg;
use crate::blend::fillet_section::shared_profile::SharedProfile;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::surface::SurfaceFailure;
use crate::error::{Failure, Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent2d::Extent2d;
use crate::geom::tol::are_same;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::{Point2, EFF_ZERO};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::p2::EditNotify;
use crate::nurbs::b_spline_surface::{
    BSplineSurface, BoundingBoxRequest, BoundingBoxes, SurfParamType,
};
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::nurbs::knots::Side;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::database_io::{DatabaseReader, FileType, InputStream};
use chamfer::{ChamferDefinition, ChamferSize, StationSize};
use record::{ChamferKindRecord, ChamferRecord, ChamferSizeRecord};

const OP_CREATE: &str = "surface::procedural_blend::ProceduralBlend::create";
const OP_EVAL: &str = "surface::procedural_blend::ProceduralBlend::evaluate";
const OP_EVAL_SIMPLE: &str = "surface::procedural_blend::ProceduralBlend::evaluate_simple";
const OP_REPARAM: &str = "surface::procedural_blend::ProceduralBlend::reparameterize";
const OP_TRANSFORM: &str = "surface::procedural_blend::ProceduralBlend::transform";
const OP_READ: &str = "surface::procedural_blend::ProceduralBlend::read_from_db";
const OP_RECERTIFY: &str = "surface::procedural_blend::recertify_faces";

/// `SURF_BASE_TYPE` (`SmTypes.h`).
const SURF_BASE_TYPE: i64 = 15000;

/// `SmProceduralBlend_TYPE` (`SURF_BASE_TYPE + 41`, the fork's `SmSurfTypes.h`).
pub const PROCEDURAL_BLEND_TYPE: i64 = SURF_BASE_TYPE + 41;

/// `SM_BLEND_MAX_DEPTH`: the most definitions a blend's supports may nest (a round on a
/// round on a round).
pub const BLEND_MAX_DEPTH: u32 = 3;

/// `SM_GN_MAX_ORDER`: the highest section order of a definition.
const MAX_ORDER: u32 = 4;

/// Validates a section order and thumbweight for a definition: the chord (0, not the
/// fork's, #2486), the ball's circle (1), or a G^n section (2 to 4) whose thumbweight
/// [`GnSectionFsg::is_valid`] takes.
#[must_use]
pub fn order_is_valid(order: u32, thumbweight: f64) -> bool {
    order <= 1 || GnSectionFsg::is_valid(order as usize, thumbweight)
}

/// `SmBlendCounts`: the work the definitions of a kernel's procedural blends did, machine
/// independent (unlike timings). Diagnostics only: no result reads them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BlendCounts {
    /// `lEvaluations`: points evaluated on a definition.
    pub evaluations: u64,
    /// `lSolves`: station solves (the spine point and the feet).
    pub solves: u64,
    /// `lNewtonSteps`: the Newton steps of those solves.
    pub newton_steps: u64,
    /// `lMostNewtonSteps`: the most one solve took.
    pub most_newton_steps: u64,
    /// `lAreaSums`: the equal area thumbweight's area sums I(w) a G^n certificate summed
    /// outside its cells (at a point of w, or over an interval of w off the cells' grid;
    /// b64eb30, smlib#109).
    pub area_sums: u64,
    /// `lAreaRoots`: the equal area thumbweights solved for (each bisects
    /// `I(w) = target(u)` on the kernel's first meeting of that order and u in an
    /// operation; fbba0e2, smlib#109).
    pub area_roots: u64,
    /// Not the fork's (#2510): evaluations a blend's net answered for its definition
    /// ([`ProceduralBlend::net_answers`]), each a B-spline evaluation.
    pub net_evaluations: u64,
}

/// `SmBlendNetScope`, with the tolerance its caller asks for (#2510), for every definition
/// with a certified net (a blend's, and a swept wall's through
/// [`crate::surface::procedural_sweep::SweepRef`], #2572): while one lives, a
/// procedural blend's `Evaluate`, `EvaluateSimple` and `EvaluatePoint` on the kernel are
/// its net's wherever the net's certified bound is at most that tolerance
/// ([`ProceduralBlend::net_answers`]), the definition's elsewhere. The net is within its
/// bound of the definition, so it answers a request at or above the bound; a request
/// below it is answered by S, at the points asked for only. [`NetScope::new`] asks for no
/// accuracy (meshing, display, the surface cache and a solver's first guess take the net
/// whatever its bound); [`NetScope::within`] asks for a tolerance; [`NetScope::exact`]
/// asks for S. Scopes nest, the innermost deciding, and a scope's end restores the one
/// around it.
#[derive(Debug)]
pub struct NetScope<'k> {
    tolerance: &'k Cell<f64>,
    outer: f64,
}

impl<'k> NetScope<'k> {
    /// Enters a scope on `k` that takes every blend's net (`SmBlendNetScope()`).
    #[must_use]
    pub fn new(k: &'k Kernel) -> Self {
        Self::within(k, f64::INFINITY)
    }

    /// Enters a scope on `k` whose evaluations are needed to `tolerance` (a length at
    /// part scale): a blend whose net's bound is at most `tolerance` evaluates as its
    /// net. A tolerance that is not a positive number asks for S.
    #[must_use]
    pub fn within(k: &'k Kernel, tolerance: f64) -> Self {
        let cell = &k.blend_net_tolerance;
        let outer = cell.replace(requested(tolerance));
        Self {
            tolerance: cell,
            outer,
        }
    }

    /// Enters a scope on `k` in which every blend evaluates as its definition, S, inside
    /// any scope around it (a definition's own station solve on its supports).
    #[must_use]
    pub fn exact(k: &'k Kernel) -> Self {
        Self::within(k, 0.0)
    }

    /// `f` run inside [`NetScope::new`] on `k`.
    pub fn with_net<R>(k: &Kernel, f: impl FnOnce() -> R) -> R {
        let _scope = NetScope::new(k);
        f()
    }

    /// `f` run inside [`NetScope::within`] `tolerance` on `k`.
    pub fn with_tolerance<R>(k: &Kernel, tolerance: f64, f: impl FnOnce() -> R) -> R {
        let _scope = NetScope::within(k, tolerance);
        f()
    }

    /// `f` run on `k` with the tolerance of [`NetScope::within`], for an operation that
    /// changes the kernel (a scope holds the kernel borrowed). The scope around it is
    /// restored when `f` returns.
    pub fn within_mut<R>(k: &mut Kernel, tolerance: f64, f: impl FnOnce(&mut Kernel) -> R) -> R {
        let outer = k.blend_net_tolerance.replace(requested(tolerance));
        let r = f(k);
        k.blend_net_tolerance.set(outer);
        r
    }

    /// `IsActive`: whether `k` is inside a scope that takes some blend's net.
    #[must_use]
    pub fn is_active(k: &Kernel) -> bool {
        k.blend_net_tolerance.get() > 0.0
    }

    /// The tolerance the innermost scope on `k` asks for: 0 outside every scope (S),
    /// infinite inside [`NetScope::new`].
    #[must_use]
    pub fn tolerance(k: &Kernel) -> f64 {
        k.blend_net_tolerance.get()
    }
}

/// The tolerance a scope asks for: NaN, zero and a negative number ask for S (0).
fn requested(tolerance: f64) -> f64 {
    if tolerance > 0.0 {
        tolerance
    } else {
        0.0
    }
}

impl Drop for NetScope<'_> {
    fn drop(&mut self) {
        self.tolerance.set(self.outer);
    }
}

/// The identity of a definition for the station memo (the fork's `m_lSerial`): a
/// definition made, copied or moved takes a new one, and two are the same only when they
/// are one allocation ([`Arc::ptr_eq`]). The memo holds one while it keeps a station, so
/// an identity is never reused while a station is kept for it.
///
/// Not upstream: it also keeps what a station reads of the definition's leader, law and
/// first seed that is the same at every station, their distinct knots, multiplicities and
/// degree ([`DefinitionIdentity::knots`], [`DefinitionIdentity::seed_knots`]): a definition
/// whose leader or law changes is made anew or renewed, which gives it a new identity, as
/// the memo's stations need. The seeds' knots are the stations' and stay with the
/// identity: moving the seeds rewrites their control points only, a definition carried to
/// other supports keeps its seeds, and a continued definition is renewed.
#[derive(Default)]
pub struct DefinitionIdentity {
    /// The leader's knots, multiplicities and degree, once read.
    leader_knots: std::sync::OnceLock<CurveKnots>,
    /// The law's, once read.
    law_knots: std::sync::OnceLock<CurveKnots>,
    /// The first seed's (the seeds share the stations' knots), once read.
    seeds: std::sync::OnceLock<CurveKnots>,
    /// The digest of what a station's solve reads of the definition, once worked out
    /// (`blend::fillet_section::station_memo`); None where a support has none.
    station: std::sync::OnceLock<Option<crate::geom::content::ContentId>>,
}

/// A curve's distinct knots, their multiplicities and its degree
/// ([`BSplineCurve::knots`], [`BSplineCurve::degree`]).
pub(crate) type CurveKnots = (Vec<f64>, Vec<usize>, usize);

/// Written as the identity alone, as before it kept the knots: what it keeps is read from the
/// definition, not part of it, and a definition's debug text (which tests compare) stays the
/// same whether a station has read the knots yet or not.
impl std::fmt::Debug for DefinitionIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DefinitionIdentity")
    }
}

impl DefinitionIdentity {
    /// The knots, multiplicities and degree of the definition's leader (`law` false) or its
    /// law, read from `curve` (that curve) the first time and kept. A read that fails is not
    /// kept: the next asks again.
    ///
    /// # Errors
    ///
    /// Those of [`BSplineCurve::knots`] and [`BSplineCurve::degree`].
    pub(crate) fn knots(&self, curve: &BSplineCurve, law: bool) -> Result<&CurveKnots> {
        Self::kept(
            curve,
            if law {
                &self.law_knots
            } else {
                &self.leader_knots
            },
        )
    }

    /// The digest of what a station's solve reads of the definition, worked out by `of` the first
    /// time and kept.
    pub(crate) fn station_content(
        &self,
        of: impl FnOnce() -> Option<crate::geom::content::ContentId>,
    ) -> Option<crate::geom::content::ContentId> {
        *self.station.get_or_init(of)
    }

    /// [`DefinitionIdentity::knots`] of the definition's first seed, `curve`.
    ///
    /// # Errors
    ///
    /// Those of [`BSplineCurve::knots`] and [`BSplineCurve::degree`].
    pub(crate) fn seed_knots(&self, curve: &BSplineCurve) -> Result<&CurveKnots> {
        Self::kept(curve, &self.seeds)
    }

    fn kept<'a>(
        curve: &BSplineCurve,
        cell: &'a std::sync::OnceLock<CurveKnots>,
    ) -> Result<&'a CurveKnots> {
        if let Some(kept) = cell.get() {
            return Ok(kept);
        }
        let (knots, mult) = curve.knots(None)?;
        let deg = curve.degree()?;
        Ok(cell.get_or_init(|| (knots, mult, deg)))
    }
}

/// A blend's definition (the members of `SmProceduralBlend` past its net). A clone
/// keeps the identity: it is the same definition (the fork's copy constructor renews it,
/// which only matters once one of the two moves, and every move here renews).
#[derive(Clone)]
pub struct BlendDefinition {
    /// `m_apSupport`: the surfaces S1, S2 the ball rolls on (owned copies).
    pub supports: [Box<Surface>; 2],
    /// `m_adSide`: the ball's side of each support, +-1 along its normal.
    pub(crate) sides: [f64; 2],
    /// `m_adR`: the ball's offsets from S1 and S2 (its radius, both), when there is no law.
    pub offsets: [f64; 2],
    /// `m_pLaw`: the radius r(s) as the x of a curve over the leader's parameter, or none.
    pub law: Option<BSplineCurve>,
    /// `m_lOrder`: the section's order n, 0 to 4 (0 the chord, a chamfer: not the fork's,
    /// #2486).
    pub order: u32,
    /// `m_dThumbweight`: n >= 2, the G^n section's thumbweight rule (0 for n = 1).
    pub(crate) thumbweight: f64,
    /// `m_pLeader`: the leader L(s).
    pub(crate) leader: BSplineCurve,
    /// `m_apSeed`: the feet's uv on each support, over s.
    pub(crate) seeds: [BSplineCurve; 2],
    /// `m_dBound`: the net's certified distance from the definition, > 0.
    pub bound: f64,
    /// A chamfer's sizes (order 0 only; not the fork's, #2486): what its offsets were
    /// asked as.
    pub chamfer: Option<ChamferDefinition>,
    /// `m_adA`: `(s, t) = (a[0] + b[0] p, a[1] + b[1] q)`.
    pub(crate) map_a: [f64; 2],
    /// `m_adB`.
    pub(crate) map_b: [f64; 2],
    /// `m_bSwapped`: `(p, q)` is `(v, u)`.
    pub swapped: bool,
    /// `m_lSerial`: the definition's identity for the station memo, new whenever the
    /// definition is made or moved (`Renew`), never reused while it is held.
    pub(crate) identity: Arc<DefinitionIdentity>,
    /// Not the fork's: built with "Certify geometry" off ([`Kernel::certify_geometry`]),
    /// `bound` is the construction's sampled estimate, not proved. [`ProceduralBlend::recertify`]
    /// proves it on a certifying kernel and never refuses it (docs/definitions-and-certificates.md
    /// §4.7).
    pub(crate) uncertified: bool,
    /// Not the fork's: `bound` was proved where the net was made, and with room: every span from
    /// its own pieces, and none at the certificate's last level. A reader's proof of the same net
    /// makes the same pieces, so it need not run (#38239). A net without this mark is proved again
    /// where its record is read. Not part of the definition: its debug text and digest leave it out.
    pub proved_with_room: bool,
    /// Not the fork's: the height profile both supports share, read from them where the
    /// definition is made and carried with its motions: its stations close on it
    /// ([`crate::blend::fillet_section::shared_profile`]).
    pub(crate) shared: Option<SharedProfile>,
}

/// As derived, but `uncertified` is written only when set: a certified definition prints as it
/// did before the mark (its text is what tests and digests of a surface read), and so is
/// `shared`, which only supports of one height profile have. `proved_with_room` is never written:
/// it says how the bound was proved, and tests and digests read this text.
#[allow(clippy::missing_fields_in_debug)]
impl std::fmt::Debug for BlendDefinition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut d = f.debug_struct("BlendDefinition");
        d.field("supports", &self.supports)
            .field("sides", &self.sides)
            .field("offsets", &self.offsets)
            .field("law", &self.law)
            .field("order", &self.order)
            .field("thumbweight", &self.thumbweight)
            .field("leader", &self.leader)
            .field("seeds", &self.seeds)
            .field("bound", &self.bound)
            .field("chamfer", &self.chamfer)
            .field("map_a", &self.map_a)
            .field("map_b", &self.map_b)
            .field("swapped", &self.swapped)
            .field("identity", &self.identity);
        if self.uncertified {
            d.field("uncertified", &self.uncertified);
        }
        if self.shared.is_some() {
            d.field("shared", &self.shared);
        }
        d.finish()
    }
}

/// The inputs of [`ProceduralBlend::create`] (`SmProceduralBlend::Create`'s arguments).
#[derive(Debug, Clone, Copy)]
pub struct BlendDefinitionInput<'a> {
    /// `apSupport`.
    pub supports: [&'a Surface; 2],
    /// `crSide`.
    pub sides: [f64; 2],
    /// `crOffset`: radius lengths for a round and signed normal offsets for a chamfer.
    pub offsets: [f64; 2],
    /// `cpLaw`.
    pub law: Option<&'a BSplineCurve>,
    /// `lOrder`.
    pub order: u32,
    /// `dThumbweight`.
    pub thumbweight: f64,
    /// `crLeader`.
    pub leader: &'a BSplineCurve,
    /// `apSeed`.
    pub seeds: [&'a BSplineCurve; 2],
    /// `dBound`.
    pub bound: f64,
    /// A chamfer's sizes: present exactly for order 0, its offsets `offsets` (#2486).
    pub chamfer: Option<ChamferDefinition>,
}

/// `SmProceduralBlend`: a blend of order n between two surfaces, by its definition, on
/// its net (the `SmBSplineSurface` it derives from).
#[derive(Debug, Clone)]
pub struct ProceduralBlend {
    /// The net: the certified B-spline approximation (the base class).
    pub net: BSplineSurface,
    /// The definition.
    pub def: BlendDefinition,
}

impl ProceduralBlend {
    /// Not upstream (#20158): writes this blend's net and non-support definition fields into
    /// `d` (its two support surfaces are pushed onto the caller's iterative stack so digesting
    /// nested blends uses no recursion). `identity` is a station-memo key only and is omitted.
    pub(crate) fn eval_content_head(&self, d: &mut crate::geom::content::Digest) -> Option<()> {
        use crate::geom::content::Content;
        let Self { net, def } = self;
        let BlendDefinition {
            supports: _,
            sides,
            offsets,
            law,
            order,
            thumbweight,
            leader,
            seeds,
            bound,
            chamfer,
            map_a,
            map_b,
            swapped,
            identity: _,
            uncertified,
            // (how the bound was proved, not what the surface is)
            proved_with_room: _,
            // (the supports and the seeds give it)
            shared: _,
        } = def;
        d.tag(0xB1E4);
        net.content(d)?;
        d.f64(sides[0]);
        d.f64(sides[1]);
        d.f64(offsets[0]);
        d.f64(offsets[1]);
        match law {
            Some(c) => {
                d.bool(true);
                c.content(d)?;
            }
            None => d.bool(false),
        }
        d.u64(u64::from(*order));
        d.f64(*thumbweight);
        leader.content(d)?;
        seeds[0].content(d)?;
        seeds[1].content(d)?;
        d.f64(*bound);
        match chamfer {
            Some(ch) => {
                d.bool(true);
                ch.content(d);
            }
            None => d.bool(false),
        }
        d.f64(map_a[0]);
        d.f64(map_a[1]);
        d.f64(map_b[0]);
        d.f64(map_b[1]);
        d.bool(*swapped);
        // (a certified definition's content is as it was before the mark)
        if *uncertified {
            d.tag(0xB1E5);
        }
        Some(())
    }
}

/// Whether `interval` runs from one breakpoint of `knots` to another with at least `spans`
/// spans of non-zero length between them: no part of a span at either end.
fn whole_spans_at_least(knots: &[f64], interval: [f64; 2], spans: usize) -> bool {
    let [t0, t1] = interval;
    let mut breaks: Vec<f64> = Vec::new();
    for &t in knots {
        if breaks.last() != Some(&t) {
            breaks.push(t);
        }
    }
    let (Some(i0), Some(i1)) = (
        breaks.iter().position(|&b| b == t0),
        breaks.iter().position(|&b| b == t1),
    ) else {
        return false;
    };
    i1.checked_sub(i0).is_some_and(|n| n >= spans)
}

/// `sm_ReadCurve`: a curve of a definition (its type header with its dimension, then its
/// record), which must be a B-spline; it evaluates past its ends.
fn read_curve(k: &Kernel, db: &mut DatabaseReader, version: u64) -> Result<BSplineCurve> {
    let header = db.read_type(true)?;
    let ty = header
        .type_code
        .ok_or_else(|| SolidError::invalid_input(OP_READ, "curve type not read"))?;
    let curve = Curve::read_from_db(k, ty, db, header.dim.unwrap_or(0), version)?;
    match curve.into_kind() {
        CurveKind::BSpline(mut b) => {
            b.set_out_of_bounds_enabled(true);
            Ok(b)
        }
        // "a curve of its definition is not a B-spline"
        _ => Err(SolidError::surface(
            OP_READ,
            SurfaceFailure::BlendCurveNotBSpline,
        )),
    }
}

/// `sm_CopyCurve`: a copy of a curve that evaluates past its ends on its end spans.
fn copy_curve(curve: &BSplineCurve) -> BSplineCurve {
    let mut copy = curve.copy();
    copy.set_out_of_bounds_enabled(true);
    copy
}

/// A chamfer's sizes as the database holds them (#2486): its code, then three numbers.
///
/// | code | kind | numbers |
/// |---|---|---|
/// | 0 | offsets, two distances | `d_1`, `d_2`, the wedge |
/// | 1 | offsets, a distance and an angle | the distance, the angle, the wedge |
/// | 2 | offsets, a chord | the chord, 0, the wedge |
/// | 3 | offsets, an equal setback in the local wedge at every station | `d`, 0, the wedge |
/// | 7 | offsets, two setbacks in the local wedge at every station (T-7073) | `d_1`, `d_2`, the wedge |
/// | 4 | setbacks held at every station, two distances | `d_1`, `d_2`, 0 |
/// | 5 | setbacks, a distance and an angle: reserved, refused (not defined yet) | |
/// | 6 | setbacks, a chord | the chord, 0, 0 |
///
/// Code 3's record is a chamfer of offsets `[d, d]`: that it follows the local wedge is its
/// definition's radius ([`record::RadiusRecord::EqualSetback`]), so [`chamfer_record_to_db`]
/// writes such a record as code 0 and [`chamfer_to_db`] writes the definition as 3. A chamfer
/// of setbacks (codes 4 and 6) has no ball: the row's two offsets are written 0 and it has no
/// law; its leader is the edge, extended past its ends, and its seeds the feet. A reader that
/// knows only codes 0 to 3 refuses 4 to 6. Nothing builds a chamfer of setbacks yet, so
/// reading one is refused ([`convert::chamfer_of`]).
///
/// # Errors
///
/// `InvalidInput` for an unknown code, code 5, or a chamfer of setbacks whose wedge or
/// unused size is not 0.
pub fn chamfer_record_of_db(code: i64, sizes: [f64; 3]) -> Result<ChamferRecord> {
    let [a, b, wedge] = sizes;
    let (size, kind) = match code {
        // 7: two setbacks that differ, held at every station (T-7073); its record is a chamfer
        // of offsets `[d_1, d_2]`, as code 3's
        0 | 7 => (
            ChamferSizeRecord::Distances([a, b]),
            ChamferKindRecord::Offsets,
        ),
        1 => (
            ChamferSizeRecord::DistanceAngle {
                distance: a,
                angle: b,
            },
            ChamferKindRecord::Offsets,
        ),
        2 => (ChamferSizeRecord::Chord(a), ChamferKindRecord::Offsets),
        3 => (
            ChamferSizeRecord::Distances([a; 2]),
            ChamferKindRecord::Offsets,
        ),
        4 => (
            ChamferSizeRecord::Distances([a, b]),
            ChamferKindRecord::Setbacks,
        ),
        6 if b == 0.0 => (ChamferSizeRecord::Chord(a), ChamferKindRecord::Setbacks),
        6 => {
            return Err(SolidError::invalid_input(
                OP_READ,
                "a chamfer of setbacks by a chord has one size",
            ))
        }
        5 => {
            return Err(SolidError::invalid_input(
                OP_READ,
                "a chamfer of setbacks by a distance and an angle is not defined yet",
            ))
        }
        _ => {
            return Err(SolidError::invalid_input(
                OP_READ,
                "a chamfer's sizes are two distances, a distance and an angle, or a chord",
            ))
        }
    };
    let record = ChamferRecord { size, wedge, kind };
    // (a chamfer of offsets is checked by `ChamferDefinition::new`, as before the kind)
    if record.is_setbacks() {
        record
            .validate("chamfer")
            .map_err(|e| SolidError::invalid_input(OP_READ, e.reason))?;
    }
    Ok(record)
}

/// The database's code and numbers of a chamfer's record ([`chamfer_record_of_db`]'s
/// inverse).
#[must_use]
pub fn chamfer_record_to_db(c: &ChamferRecord) -> (i64, [f64; 3]) {
    let shift = if c.is_setbacks() { 4 } else { 0 };
    match c.size {
        ChamferSizeRecord::Distances([a, b]) => (shift, [a, b, c.wedge]),
        ChamferSizeRecord::DistanceAngle { distance, angle } => {
            (1 + shift, [distance, angle, c.wedge])
        }
        ChamferSizeRecord::Chord(l) => (2 + shift, [l, 0.0, c.wedge]),
    }
}

/// A chamfer's sizes as the database holds them ([`chamfer_record_of_db`]), checked: a
/// chamfer of setbacks is refused as not built yet, and code 3's equal setback is held in the
/// local wedge at every station.
fn chamfer_of_db(kind: i64, sizes: [f64; 3]) -> Result<ChamferDefinition> {
    let c = convert::chamfer_of(&chamfer_record_of_db(kind, sizes)?)?;
    if kind == 3 || kind == 7 {
        c.at_every_station()
    } else {
        Ok(c)
    }
}

/// The database's numbers of a chamfer's sizes ([`chamfer_of_db`]'s inverse).
#[must_use]
pub fn chamfer_to_db(c: &ChamferDefinition) -> (i64, [f64; 3]) {
    if let Some(d) = c.constant_setback() {
        return (3, [d, 0.0, c.wedge]);
    }
    if let Some([a, b]) = c.station_setbacks() {
        return (7, [a, b, c.wedge]);
    }
    // a distance and an angle held at every station: no definition stored holds one (its face is
    // its net), and code 5, reserved for it, is refused by every reader rather than misread
    if let Some(StationSize::Angle(held)) = c.station_size() {
        return (5, [held.distance, held.angle, c.wedge]);
    }
    match c.size {
        ChamferSize::Distances([a, b]) => (0, [a, b, c.wedge]),
        ChamferSize::DistanceAngle { distance, angle } => (1, [distance, angle, c.wedge]),
        ChamferSize::Chord(l) => (2, [l, 0.0, c.wedge]),
    }
}

/// `GetDepth` of a support: 1 more than a procedural support's depth, else 0.
fn support_depth(surface: &Surface) -> u32 {
    match surface.kind() {
        SurfaceKind::ProceduralBlend(p) => p.depth(),
        _ => 0,
    }
}

/// `CountEvaluation`: one point evaluated on a definition.
pub(crate) fn count_evaluation(k: &Kernel) {
    let mut c = k.blend_counts.get();
    c.evaluations = c.evaluations.wrapping_add(1);
    k.blend_counts.set(c);
    crate::profile::profile_count!(k, Evaluations, 1);
}

/// One evaluation the net answered (#2510).
fn count_net_evaluation(k: &Kernel) {
    let mut c = k.blend_counts.get();
    c.net_evaluations = c.net_evaluations.wrapping_add(1);
    k.blend_counts.set(c);
    crate::profile::profile_count!(k, NetEvaluations, 1);
}

/// `CountSolve`: one station solve of `newton_steps` Newton steps.
pub(crate) fn count_solve(k: &Kernel, newton_steps: u32) {
    let mut c = k.blend_counts.get();
    c.solves = c.solves.wrapping_add(1);
    c.newton_steps = c.newton_steps.wrapping_add(u64::from(newton_steps));
    if u64::from(newton_steps) > c.most_newton_steps {
        c.most_newton_steps = u64::from(newton_steps);
    }
    k.blend_counts.set(c);
    crate::profile::profile_count!(k, Solves, 1);
    crate::profile::profile_count!(k, NewtonSteps, u64::from(newton_steps));
}

/// `CountAreaSum`: one area sum a certificate summed outside its cells.
pub(crate) fn count_area_sum(k: &Kernel) {
    let mut c = k.blend_counts.get();
    c.area_sums = c.area_sums.wrapping_add(1);
    k.blend_counts.set(c);
}

/// `CountAreaRoot`: one equal area thumbweight solved for.
pub(crate) fn count_area_root(k: &Kernel) {
    let mut c = k.blend_counts.get();
    c.area_roots = c.area_roots.wrapping_add(1);
    k.blend_counts.set(c);
}

/// `++s_lLastSerial`: a new identity.
/// The profile both `supports` share for a ball of one radius (`round`), the seeds' feet
/// running at equal parameters of it within `bound`
/// ([`crate::blend::fillet_section::shared_profile`]); `None` for any other definition.
fn shared_profile_of(
    k: &Kernel,
    supports: [&Surface; 2],
    sides: [f64; 2],
    seeds: [&BSplineCurve; 2],
    round: bool,
    bound: f64,
) -> Result<Option<SharedProfile>> {
    if !round {
        return Ok(None);
    }
    let [seed0, seed1] = seeds;
    let mut feet = Vec::new();
    for s in seed0.knots(None)?.0 {
        let (w0, w1) = (seed0.evaluate_point(s)?, seed1.evaluate_point(s)?);
        feet.push([w0.x, w0.y, w1.x, w1.y]);
    }
    SharedProfile::of(k, supports, sides, &feet, bound)
}

fn new_identity() -> Arc<DefinitionIdentity> {
    Arc::new(DefinitionIdentity::default())
}

/// What proving a blend's net gave ([`ProceduralBlend::prove`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Proof {
    /// Proved within its stated bound: the distance proved.
    Proved(f64),
    /// Not within its stated bound, but within [`UNCERTIFIED_CEILING`] times it: the bound
    /// proved.
    Rebounded(f64),
    /// Not proved.
    NotProved,
}

/// How far past its stated bound a net built with "Certify geometry" off is proved before it
/// is called not proved ([`ProceduralBlend::prove`]): the construction aims its bound at a tenth
/// of the blend's tolerance, so ten times it is about the tolerance itself.
pub const UNCERTIFIED_CEILING: f64 = 10.0;

impl ProceduralBlend {
    /// `SmProceduralBlend::Create`: a blend by its definition on the net `net`, every
    /// input copied.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] (`SM_ERR_INVALID_INPUT`, named) for an order out of
    /// 0 to 4, inconsistent chamfer sizes or reference offsets, n >= 2 with a law or
    /// an invalid thumbweight, sides other than +-1, a constant round's offsets or
    /// the bound not finite and positive, a circle's offsets that differ, and supports
    /// nested deeper than [`BLEND_MAX_DEPTH`]; those of copying a support.
    pub fn create(
        k: &Kernel,
        net: &BSplineSurface,
        input: &BlendDefinitionInput<'_>,
        thumbweight_is_valid: impl Fn(u32, f64) -> bool,
    ) -> Result<Self> {
        let order = input.order;
        if order > MAX_ORDER {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "a section's order is 0 to 4",
            ));
        }
        // The chord's sizes and reference wedge must agree with its offsets.
        let chamfer_held = match (&input.chamfer, order, input.law) {
            (Some(c), 0, None) => {
                c.validate()?;
                c.holds_signed(input.offsets)
            }
            (None, 1..=MAX_ORDER, _) => true,
            _ => false,
        };
        if !chamfer_held {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "a chord is a chamfer of two offsets its sizes give, and only a chord is",
            ));
        }
        if order >= 2 && (input.law.is_some() || !thumbweight_is_valid(order, input.thumbweight)) {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "a G^n section needs a ball of one radius and a thumbweight below 1 or the equal area rule",
            ));
        }
        for side in input.sides {
            if side != 1.0 && side != -1.0 {
                return Err(SolidError::invalid_input(
                    OP_CREATE,
                    "a support's side is +1 or -1",
                ));
            }
        }
        let lengths = if order == 0 {
            input.offsets.map(f64::abs)
        } else {
            input.offsets
        };
        // The chamfer's signed offsets were already checked against its setbacks.
        if order != 0 && input.law.is_none() {
            for offset in lengths {
                if !(offset.is_finite() && offset > 0.0) {
                    return Err(SolidError::invalid_input(
                        OP_CREATE,
                        "the ball's radius is finite and positive",
                    ));
                }
            }
            if order == 1 && input.offsets[0] != input.offsets[1] {
                return Err(SolidError::invalid_input(
                    OP_CREATE,
                    "a circle's ball has one radius",
                ));
            }
        }
        if !(input.bound.is_finite() && input.bound > 0.0) {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "the net's bound is finite and positive",
            ));
        }
        let mut depth = 1;
        for support in input.supports {
            let inner = support_depth(support);
            if inner > 0 {
                depth = depth.max(inner + 1);
            }
        }
        if depth > BLEND_MAX_DEPTH {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "blends nest at most 3 definitions deep",
            ));
        }
        let [s0, s1] = input.supports;
        let supports = [Box::new(s0.copy(k)?), Box::new(s1.copy(k)?)];
        let [seed0, seed1] = input.seeds;
        let shared = shared_profile_of(
            k,
            input.supports,
            input.sides,
            input.seeds,
            order == 1 && input.law.is_none(),
            input.bound,
        )?;
        let def = BlendDefinition {
            supports,
            sides: input.sides,
            offsets: if input.law.is_none() {
                lengths
            } else {
                [0.0, 0.0]
            },
            law: input.law.map(copy_curve),
            order,
            thumbweight: if order >= 2 { input.thumbweight } else { 0.0 },
            leader: copy_curve(input.leader),
            seeds: [copy_curve(seed0), copy_curve(seed1)],
            bound: input.bound,
            chamfer: input.chamfer,
            map_a: [0.0, 0.0],
            map_b: [1.0, 1.0],
            swapped: false,
            identity: new_identity(),
            uncertified: false,
            proved_with_room: false,
            shared,
        };
        Ok(Self {
            net: net.copy(),
            def,
        })
    }

    /// The net (the `SmBSplineSurface` base, whose evaluators the fork calls explicitly).
    #[must_use]
    pub const fn net(&self) -> &BSplineSurface {
        &self.net
    }

    /// The net, mutably.
    pub fn net_mut(&mut self) -> &mut BSplineSurface {
        &mut self.net
    }

    /// The definition.
    #[must_use]
    pub const fn definition(&self) -> &BlendDefinition {
        &self.def
    }

    /// `GetDepth`: how deep definitions nest here, 1 or one more than the deepest
    /// procedural support (bounded by [`BLEND_MAX_DEPTH`], checked at creation).
    #[must_use]
    pub fn depth(&self) -> u32 {
        let mut depth = 1;
        for support in &self.def.supports {
            let inner = support_depth(support);
            if inner > 0 {
                depth = depth.max(inner + 1);
            }
        }
        depth
    }

    /// `GetBound`: the net's certified distance from the definition.
    #[must_use]
    pub const fn bound(&self) -> f64 {
        self.def.bound
    }

    /// `GetOrder`: the section's order n, 0 (the chord, #2486) to 4.
    #[must_use]
    pub const fn order(&self) -> u32 {
        self.def.order
    }

    /// A chamfer's sizes (order 0, #2486): how its offsets were asked for.
    #[must_use]
    pub const fn chamfer(&self) -> Option<&ChamferDefinition> {
        self.def.chamfer.as_ref()
    }

    /// Not the fork's (#16651): the knots of a chamfer's net (order 0, the chord) across
    /// which the chamfer may crease, as `(u, v)`, the one of them along its rails holding
    /// them. Each station of the chord's net is a full-multiplicity knot whose row is the
    /// chord between the feet there. Where a foot sits on a knot line of a face that is
    /// only G1 (the old boundary of a face's extension) its s-derivative jumps with the
    /// face's curvature, and the chord's normal `C x ((1 - w) A_1 + w A_2)` (`C` along the
    /// chord, `A_i` the feet's tangents, `w` across) turns with it; the ball's circle does
    /// not (its normal is `(P - c) / r`, continuous with the point and the centre).
    ///
    /// At each such knot the two sides' normals, from the net's rows either side of it,
    /// are linear in `w`: their dot and cross products are quadratics bounded by their
    /// Bernstein coefficients, and each normal is at least its segment's distance from the
    /// origin. That bounds the sine of the turn over the whole chord, of the normals of
    /// the net's control points as stored: the rounding of the normals and of the bound
    /// is counted (`normal_turn_sine`, PROVEN). A knot is listed where the bound exceeds
    /// a lower bound on the sine
    /// of [`crate::geom::tol::ANG_TOL_DEG`] (`SM_CONTINUITY_ANGLE`, the G1 angle
    /// `CalculateContinuities` and `check_brep`'s Test #4 judge knots by), or where it is
    /// no bound (a dot coefficient that is not positive, a value that is not finite):
    /// splitting at a knot that is G1 after all only adds an edge between faces that meet
    /// smoothly; so is every full-multiplicity knot of a net that is not clamped (whose
    /// rows are not read). Nothing for a blend of another order, or a net that is not the chord's
    /// (not of degree 1 and two control points across, or rational with unequal weights).
    ///
    /// # Errors
    ///
    /// Those of the net's knots and control points.
    pub fn chord_creases(&self) -> Result<(Vec<f64>, Vec<f64>)> {
        let mut out = (Vec::new(), Vec::new());
        if self.def.order != 0 || self.def.chamfer.is_none() {
            return Ok(out);
        }
        let net = &self.net;
        let cpn = net.control_point_net()?;
        if let Some(&w0) = cpn.weights.first() {
            if cpn.weights.iter().any(|&w| w != w0) {
                return Ok(out);
            }
        }
        // the direction along the rails: the other is the chord's, degree 1, two points
        let (along, rows, across) = if net.degree(SurfParamType::V) == 1 && cpn.v_count == 2 {
            (SurfParamType::U, cpn.u_count, false)
        } else if net.degree(SurfParamType::U) == 1 && cpn.u_count == 2 {
            (SurfParamType::V, cpn.v_count, true)
        } else {
            return Ok(out);
        };
        let at = |i: usize, j: usize| -> Option<Vec3> {
            let index = if across {
                j.checked_mul(cpn.v_count)?.checked_add(i)?
            } else {
                i.checked_mul(cpn.v_count)?.checked_add(j)?
            };
            cpn.points.get(index).copied()
        };
        let p = net.degree(along);
        let (knots, mults) = net.knots(along, None)?;
        let sin_turn = sin_turn_lower();
        let last = knots.len().saturating_sub(1);
        // the rows below are those of a clamped net (its first knot p + 1 times, as the
        // Hermite nets are); another lists every full-multiplicity knot, unbounded
        let clamped = p.checked_add(1).is_some_and(|q| mults.first() == Some(&q));
        let mut first = mults.first().copied().unwrap_or(0);
        for (kk, (&u, &m)) in knots.iter().zip(&mults).enumerate() {
            if kk == 0 || kk >= last {
                continue;
            }
            // the knot's row: its first place in the full knot vector, less one
            let i = first.checked_sub(1);
            first = first.saturating_add(m);
            if m < p {
                continue; // G1 or better by its multiplicity
            }
            let rows_at = i.filter(|_| clamped).and_then(|i| {
                let (b, c, d) = (i.checked_sub(1)?, i, i.checked_add(1)?);
                if d >= rows {
                    return None;
                }
                Some([
                    at(b, 0)?,
                    at(b, 1)?,
                    at(c, 0)?,
                    at(c, 1)?,
                    at(d, 0)?,
                    at(d, 1)?,
                ])
            });
            let creases = match rows_at {
                Some([b0, b1, c0, c1, d0, d1]) => {
                    let chord = c1 - c0;
                    let (before, before_err) = rounded_normals(chord, [c0 - b0, c1 - b1]);
                    let (after, after_err) = rounded_normals(chord, [d0 - c0, d1 - c1]);
                    normal_turn_sine(before, before_err, after, after_err)
                        .is_none_or(|sine| sine > sin_turn)
                }
                None => true,
            };
            if creases {
                if across {
                    out.1.push(u);
                } else {
                    out.0.push(u);
                }
            }
        }
        Ok(out)
    }

    /// Not the fork's (tangency-labs/solidcraft#39433): this chamfer with its net carried straight on
    /// from its crease at `knot` to the end of the net beyond it: the last end of `along` with
    /// `toward_end`, else the first. For a crease so close to the face's end that no edge fits
    /// between the two: the face keeps its trims and its surface no longer turns before them.
    ///
    /// Only the net's rows past the crease move. They take the points of the polynomial of the span
    /// on the crease's other side, continued (its blossoms), so the two spans are one polynomial and
    /// the net does not turn there. The definition still does: the bound grows by the farthest a
    /// control point moves, which no point of the net moves farther than (both nets have the same
    /// knots and one weight), so it holds as the old one did. Where that passes `within`, the net's
    /// distance from the definition is proved again, as for a net a join edits (#17015).
    ///
    /// `None` where neither bound is within `within`, for a blend that is no chamfer, where another
    /// knot lies between the crease and that end or the crease's row or the one before it is not a
    /// station's (a knot of full multiplicity), and for a net that is not clamped there or whose
    /// weights differ.
    ///
    /// # Errors
    ///
    /// Those of the net's knots and control points; a cancel and an empty fuel tank in the proof.
    pub fn carried_past_crease(
        &self,
        k: &Kernel,
        along: SurfParamType,
        knot: f64,
        toward_end: bool,
        within: f64,
    ) -> Result<Option<Self>> {
        use crate::nurbs::math::{CPoint, NOW};
        if self.def.order != 0 || self.def.chamfer.is_none() {
            return Ok(None);
        }
        let p = self.net.degree(along);
        let (mut knots, mut mults) = self.net.knots(along, None)?;
        // from the end past the crease inwards: that end, the crease, the station before it
        if toward_end {
            knots.reverse();
            mults.reverse();
        }
        let (Some(&[end, crease, before]), Some(&[at_end, at_crease, at_before])) =
            (knots.first_chunk::<3>(), mults.first_chunk::<3>())
        else {
            return Ok(None);
        };
        if crease != knot || p == 0 || at_end != p + 1 || at_crease < p || at_before < p {
            return Ok(None);
        }
        let mut carried = self.clone();
        let nurb = carried.net.get_or_create_gw_nurb()?;
        let along_u = along == SurfParamType::U;
        let (last_row, last_column) = if along_u {
            (nurb.n(), nurb.m())
        } else {
            (nurb.m(), nurb.n())
        };
        if last_row < 2 * p {
            return Ok(None);
        }
        // the row `i` rows from that end, and its place in the net
        let place = |i: usize, column: usize| {
            let row = if toward_end { last_row - i } else { i };
            if along_u {
                (row, column)
            } else {
                (column, row)
            }
        };
        let weight = nurb.cpt(0, 0)?.w;
        // the end's place on the span before the crease, that span from 0 to the crease at 1
        let beyond = (end - before) / (crease - before);
        let mut moved = 0.0_f64;
        for column in 0..=last_column {
            let mut span = Vec::new();
            for i in (p..=2 * p).rev() {
                let (u, v) = place(i, column);
                let point = nurb.cpt(u, v)?;
                if point.w != weight {
                    return Ok(None);
                }
                span.push(point);
            }
            // (the crease's row stays: it is the first of the rows past it)
            for i in 0..p {
                let mut points = span.clone();
                for step in 0..p {
                    let t = if step < i { 1.0 } else { beyond };
                    points = points
                        .iter()
                        .zip(points.iter().skip(1))
                        .map(|(a, b)| {
                            let at = |a: f64, b: f64| (1.0 - t) * a + t * b;
                            CPoint::new(at(a.x, b.x), at(a.y, b.y), at(a.z, b.z), weight)
                        })
                        .collect();
                }
                let (u, v) = place(i, column);
                let old = nurb.cpt(u, v)?;
                let Some(&new) = points.first() else {
                    return Ok(None);
                };
                if old.w != weight {
                    return Ok(None);
                }
                let off = Vec3::new(new.x - old.x, new.y - old.y, new.z - old.z).length();
                moved = moved.max(if weight == NOW { off } else { off / weight });
                *nurb.cpt_mut(u, v)? = new;
            }
        }
        // (the sums above are each rounded a few times)
        let bound = (self.def.bound + moved) * (1.0 + 16.0 * f64::EPSILON);
        carried.def.bound = if bound <= within {
            bound
        } else {
            // the two at their largest are seldom on one span: the net's distance proved again
            match crate::blend::fillet_section::recertify::rebound(k, &carried, within) {
                Ok(Some(proved)) if proved.max(self.def.bound) <= within => {
                    proved.max(self.def.bound)
                }
                Err(e) if e.is_cancelled() || e.is_out_of_fuel() => return Err(e),
                Ok(_) | Err(_) => return Ok(None),
            }
        };
        carried.renew();
        Ok(Some(carried))
    }

    /// Not the fork's: the knots of a round's net (order 1 and up, not a chamfer) at which
    /// one of its rails turns, as `(u, v)`, the one of them along its rails holding them.
    /// A Hermite net's stations are knots of full multiplicity, so the net is only C0
    /// there, and where the round runs over a tangent chain whose edges meet at a small
    /// angle (a lofted face's arc continuing into a line at 1.6 degrees) its spine, and so
    /// each rail, turns at the station of the chain's vertex. The rails are the round's
    /// boundary edges: the check refuses an edge curve that turns at an interior knot
    /// (`SmBSplineCurve` Test #7 and #8, "Kink at interior knot", judged at
    /// [`crate::geom::tol::ANG_TOL_DEG`]), so a face in a body refused for
    /// that alone is split there, each side a face of its own and each rail two edges meeting
    /// at a vertex.
    ///
    /// At a clamped knot of full multiplicity the net's row is on the surface, and a rail's
    /// tangent leaves it backwards along the row before and forwards along the row after it,
    /// whatever the (positive) weights. The sine of the angle between those two differences,
    /// of the control points as stored, is bounded with their rounding counted
    /// ([`normal_turn_sine`] on constant vectors, PROVEN). A knot is listed where the bound
    /// exceeds a lower bound on the sine of `ANG_TOL_DEG`, or where it is no bound (a
    /// difference too short to bound, or a rail turning back): splitting at a knot where the
    /// rails turn less only adds an edge between faces that meet smoothly. Nothing for a
    /// chamfer ([`Self::chord_creases`]) or a net that is not clamped.
    ///
    /// # Errors
    ///
    /// Those of the net's knots and control points.
    pub fn rail_creases(&self) -> Result<(Vec<f64>, Vec<f64>)> {
        let mut out = (Vec::new(), Vec::new());
        if self.def.order == 0 || self.def.chamfer.is_some() {
            return Ok(out);
        }
        let net = &self.net;
        let cpn = net.control_point_net()?;
        // the direction along the rails is the one of more than one span: the section is
        // one span across (a rational quadratic for the circle, degree n + 1 for Gn)
        let (along, rows, across, count) = if net.knots(SurfParamType::V, None)?.0.len() == 2 {
            (SurfParamType::U, cpn.u_count, false, cpn.v_count)
        } else if net.knots(SurfParamType::U, None)?.0.len() == 2 {
            (SurfParamType::V, cpn.v_count, true, cpn.u_count)
        } else {
            return Ok(out);
        };
        let Some(last_across) = count.checked_sub(1) else {
            return Ok(out);
        };
        let at = |i: usize, j: usize| -> Option<Vec3> {
            let index = if across {
                j.checked_mul(cpn.v_count)?.checked_add(i)?
            } else {
                i.checked_mul(cpn.v_count)?.checked_add(j)?
            };
            cpn.points.get(index).copied()
        };
        let p = net.degree(along);
        let (knots, mults) = net.knots(along, None)?;
        let clamped = p.checked_add(1).is_some_and(|q| mults.first() == Some(&q));
        if !clamped {
            return Ok(out);
        }
        let sin_turn = sin_turn_lower();
        let last = knots.len().saturating_sub(1);
        let mut first = mults.first().copied().unwrap_or(0);
        for (kk, (&u, &m)) in knots.iter().zip(&mults).enumerate() {
            if kk == 0 || kk >= last {
                continue;
            }
            // the knot's row: its first place in the full knot vector, less one
            let i = first.checked_sub(1);
            first = first.saturating_add(m);
            if m < p {
                continue; // G1 or better by its multiplicity
            }
            let turns = |j: usize| -> bool {
                let rows_at = i.and_then(|i| {
                    let (b, c, d) = (i.checked_sub(1)?, i, i.checked_add(1)?);
                    if d >= rows {
                        return None;
                    }
                    Some([at(b, j)?, at(c, j)?, at(d, j)?])
                });
                let Some([b, c, d]) = rows_at else {
                    return true;
                };
                let (before, after) = (c - b, d - c);
                // each difference within 1.5 γ_2 of its length of the exact one
                let eb = up(1.5 * up(gamma_up(2) * before.length()));
                let ea = up(1.5 * up(gamma_up(2) * after.length()));
                normal_turn_sine([before, before], eb, [after, after], ea)
                    .is_none_or(|sine| sine > sin_turn)
            };
            if turns(0) || turns(last_across) {
                if across {
                    out.1.push(u);
                } else {
                    out.0.push(u);
                }
            }
        }
        Ok(out)
    }

    /// `GetSupport(i)`: the surface S1 (0) or S2 (1) the ball rolls on.
    #[must_use]
    pub fn support(&self, i: usize) -> Option<&Surface> {
        self.def.supports.get(i).map(AsRef::as_ref)
    }

    /// `GetSeed(i)`: the feet's uv on support `i` over s.
    #[must_use]
    pub fn seed(&self, i: usize) -> Option<&BSplineCurve> {
        self.def.seeds.get(i)
    }

    /// `GetLeader`: the leader L(s).
    #[must_use]
    pub const fn leader(&self) -> &BSplineCurve {
        &self.def.leader
    }

    /// `GetLaw`: the radius law r(s) when prescribed as a curve on the leader.
    #[must_use]
    pub const fn law(&self) -> Option<&BSplineCurve> {
        self.def.law.as_ref()
    }

    /// `GetOffset(i)`: the ball's offset from support `i` at the reference wedge
    /// (0 when the radius is prescribed as a curve on the leader).
    #[must_use]
    pub fn offset(&self, i: usize) -> Option<f64> {
        self.def.offsets.get(i).copied()
    }

    /// `GetSide(i)`: the ball's side of support `i`, +-1 along its normal.
    #[must_use]
    pub fn side(&self, i: usize) -> Option<f64> {
        self.def.sides.get(i).copied()
    }

    /// `DefinitionParameters`: the definition's (s, t) at the surface's (u, v).
    #[must_use]
    pub fn definition_parameters(&self, uv: Point2) -> Point2 {
        let d = &self.def;
        let (p, q) = if d.swapped {
            (uv.y, uv.x)
        } else {
            (uv.x, uv.y)
        };
        Point2::new(d.map_a[0] + d.map_b[0] * p, d.map_a[1] + d.map_b[1] * q)
    }

    /// `ReparametrizeMap`: `u = alpha + beta u'` (`u`) or the same in v, the map's terms
    /// after the net's reparametrization.
    pub(crate) fn reparametrize_map(&mut self, u: bool, alpha: f64, beta: f64) {
        // u drives s unless swapped
        let idx = usize::from(u == self.def.swapped);
        if let (Some(a), Some(b)) = (
            self.def.map_a.get_mut(idx),
            self.def.map_b.get(idx).copied(),
        ) {
            *a += b * alpha;
        }
        if let Some(b) = self.def.map_b.get_mut(idx) {
            *b *= beta;
        }
    }

    /// `ToggleSwapUVBit`: `SwapUV` calls this once per swap of the net's parameters.
    pub fn toggle_swap_uv_bit(&mut self) {
        self.def.swapped = !self.def.swapped;
    }

    /// `operator==` past the net's comparison (`SmBSplineSurface::operator==`, which the
    /// caller makes): the same supports, seeds, leader, law, sides, offsets, map, order,
    /// thumbweight rule and bound (`sm_SameCurve`: both missing or equal curves).
    ///
    /// # Errors
    ///
    /// Those of comparing the supports ([`Surface::approx_eq`]).
    pub fn same_definition(&self, k: &Kernel, other: &Self) -> Result<bool> {
        let (a, b) = (&self.def, &other.def);
        for i in 0..2 {
            let (Some(sa), Some(sb)) = (a.supports.get(i), b.supports.get(i)) else {
                return Ok(false);
            };
            if !sa.approx_eq(k, sb)? {
                return Ok(false);
            }
            let same_seed = match (a.seeds.get(i), b.seeds.get(i)) {
                (Some(x), Some(y)) => x.approx_eq(y),
                _ => false,
            };
            if !same_seed
                || a.sides.get(i) != b.sides.get(i)
                || a.offsets.get(i) != b.offsets.get(i)
                || a.map_a.get(i) != b.map_a.get(i)
                || a.map_b.get(i) != b.map_b.get(i)
            {
                return Ok(false);
            }
        }
        let same_law = match (&a.law, &b.law) {
            (None, None) => true,
            (Some(x), Some(y)) => x.approx_eq(y),
            _ => false,
        };
        Ok(a.leader.approx_eq(&b.leader)
            && same_law
            && a.order == b.order
            && a.thumbweight == b.thumbweight
            && a.bound == b.bound
            && a.chamfer == b.chamfer
            && a.swapped == b.swapped)
    }

    /// `SmProceduralBlend_TYPE`.
    #[must_use]
    pub const fn type_code(&self) -> i64 {
        PROCEDURAL_BLEND_TYPE
    }

    /// `"SmProceduralBlend_TYPE"` (`GetTypeString`).
    #[must_use]
    pub const fn type_string(&self) -> &'static str {
        "SmProceduralBlend_TYPE"
    }

    /// `"SmProceduralBlend"` (`GetClassString`).
    #[must_use]
    pub const fn class_string(&self) -> &'static str {
        "SmProceduralBlend"
    }

    /// `IsKindOf`: this type, or the net's (`SmBSplineSurface` and its bases).
    ///
    /// # Errors
    ///
    /// Those of the net's `IsKindOf`.
    pub fn is_kind_of(&self, t: i64) -> Result<bool> {
        if t == PROCEDURAL_BLEND_TYPE {
            return Ok(true);
        }
        self.net.is_kind_of(t)
    }

    /// `Renew`: a new identity, so the station memo never takes another definition's.
    pub(crate) fn renew(&mut self) {
        self.def.identity = new_identity();
    }

    /// `Copy` (the copy constructor and `CopyDefinition`): a deep copy whose definition
    /// takes a new identity (the kernel, which the surfaces' copies take, is not needed).
    #[must_use]
    pub fn copy(&self, _k: &Kernel) -> Self {
        let mut c = Self {
            net: self.net.copy(),
            def: self.def.clone(),
        };
        c.renew();
        c
    }

    /// An evaluation copy (the supports copied as evaluation copies, one level deeper).
    ///
    /// # Errors
    ///
    /// Those of the supports' evaluation copies (nesting past
    /// [`crate::surface::surface::MAX_GEOMETRY_NESTING`]).
    pub(crate) fn clone_for_evaluation(&self, depth: usize) -> Result<Self> {
        let [a, b] = &self.def.supports;
        let supports = [
            Box::new(a.clone_for_evaluation_depth(depth)?),
            Box::new(b.clone_for_evaluation_depth(depth)?),
        ];
        Ok(Self {
            net: self.net.clone_exact(),
            def: self.def.with_supports(supports),
        })
    }

    /// An exact copy after the caller validated the geometry graph.
    pub(crate) fn clone_exact_bounded(&self) -> Self {
        let [a, b] = &self.def.supports;
        Self {
            net: self.net.clone_exact(),
            def: self.def.with_supports([
                Box::new(a.clone_exact_bounded()),
                Box::new(b.clone_exact_bounded()),
            ]),
        }
    }

    /// The supports (for walks over the owned geometry).
    pub(crate) fn supports(&self) -> [&Surface; 2] {
        let [a, b] = &self.def.supports;
        [a, b]
    }

    /// The supports, mutably.
    pub(crate) fn supports_mut(&mut self) -> Vec<&mut Surface> {
        let [a, b] = &mut self.def.supports;
        vec![a.as_mut(), b.as_mut()]
    }

    /// `EvaluateDefinition`: the definition's partials at `(s, t)`,
    /// `d[i][j] = d^(i+j) S / ds^i dt^j`, `i <= highest_s`, `j <= highest_t`
    /// ([`crate::blend::fillet_section::definition::evaluate_definition`]), on the side
    /// after s where s is one of its stations (`bBefore` FALSE).
    ///
    /// # Errors
    ///
    /// Those of [`crate::blend::fillet_section::definition::evaluate_definition`].
    pub fn evaluate_definition(
        &self,
        k: &Kernel,
        s: f64,
        t: f64,
        highest_s: usize,
        highest_t: usize,
    ) -> Result<Vec<Vec<Vec3>>> {
        self.evaluate_definition_sided(k, s, t, highest_s, highest_t, false)
    }

    /// `EvaluateDefinition` with its `bBefore` (c5b6bb7): where s is one of its stations
    /// (a support's knot line under a foot, a knot of the leader or the law) the
    /// definition is only as smooth as they are there, its partials on the side after s,
    /// or with `before` on the side before it.
    ///
    /// # Errors
    ///
    /// Those of [`crate::blend::fillet_section::definition::evaluate_definition`].
    pub fn evaluate_definition_sided(
        &self,
        k: &Kernel,
        s: f64,
        t: f64,
        highest_s: usize,
        highest_t: usize,
        before: bool,
    ) -> Result<Vec<Vec<Vec3>>> {
        crate::blend::fillet_section::definition::evaluate_definition(
            k, self, s, t, highest_s, highest_t, before,
        )
    }

    /// `GetDefinitionMap` (c5b6bb7): the map's terms, `(s, t) = (a[0] + b[0] p,
    /// a[1] + b[1] q)`, `(p, q)` the surface's `(u, v)`, or `(v, u)` when swapped.
    #[must_use]
    pub const fn definition_map(&self) -> ([f64; 2], [f64; 2], bool) {
        (self.def.map_a, self.def.map_b, self.def.swapped)
    }

    /// `ReadFromDB`: a blend's definition and net, as [`crate::topology::geometry_write`]
    /// writes them (the fork's `SmProceduralBlend::WriteToDB`). A hostile record (an order
    /// out of range, a side other than +-1, a radius or bound not positive, a number not
    /// finite, a singular map, a depth past the cap) is refused as `Create` refuses it.
    /// The supports are read through [`Surface::read_from_db`], which bounds the nesting
    /// ([`DatabaseReader::enter_nested`]); nothing is allocated from a count in the file.
    ///
    /// # Errors
    ///
    /// `SM_ERR` where the ASCII record cannot be read or a curve of the definition is not
    /// a B-spline; `SM_ERR_INVALID_INPUT` for a negative order, a number not finite, a
    /// singular map and those of [`ProceduralBlend::create`]; those of the readers.
    pub fn read_from_db(k: &Kernel, db: &mut DatabaseReader, version: u64) -> Result<Self> {
        let ascii = db.file_type() == FileType::Ascii;
        let (order, swapped, has_law, values) = if ascii {
            let st = db
                .in_stream_mut()
                .ok_or_else(|| SolidError::surface(OP_READ, SurfaceFailure::NoInputStream))?;
            let order = st.extract_ulong();
            let swapped = st.extract_int();
            let has_law = st.extract_int();
            db.go_to_next_line();
            let mut values = [0.0_f64; 10];
            let st = db
                .in_stream_mut()
                .ok_or_else(|| SolidError::surface(OP_READ, SurfaceFailure::NoInputStream))?;
            let mut read = true;
            for v in &mut values {
                match st.extract_double() {
                    Some(x) => *v = x,
                    None => read = false,
                }
            }
            db.go_to_next_line();
            let failed = db.in_stream().is_none_or(InputStream::fail);
            match (order, swapped, has_law) {
                (Some(o), Some(s), Some(h)) if read && !failed => (o, s != 0, h != 0, values),
                // "its definition could not be read"
                _ => {
                    return Err(SolidError::surface(
                        OP_READ,
                        SurfaceFailure::BlendDefinitionUnreadable,
                    ))
                }
            }
        } else {
            let order = db.read_long()?;
            if order < 0 {
                return Err(SolidError::invalid_input(
                    OP_READ,
                    "a section's order is 1 to 4",
                ));
            }
            let swapped = db.read_boolean()? != 0;
            let has_law = db.read_boolean()? != 0;
            let v = db.read_doubles(10)?;
            let mut values = [0.0_f64; 10];
            for (x, &y) in values.iter_mut().zip(&v) {
                *x = y;
            }
            (order as u64, swapped, has_law, values)
        };
        // a chord's sizes (order 0, not the fork's, #2486): its kind, two sizes and wedge
        let chamfer = if order == 0 {
            let (kind, sizes) = if ascii {
                let st = db
                    .in_stream_mut()
                    .ok_or_else(|| SolidError::surface(OP_READ, SurfaceFailure::NoInputStream))?;
                let kind = st.extract_int();
                let mut sizes = [0.0_f64; 3];
                let mut read = true;
                for v in &mut sizes {
                    match st.extract_double() {
                        Some(x) => *v = x,
                        None => read = false,
                    }
                }
                db.go_to_next_line();
                let failed = db.in_stream().is_none_or(InputStream::fail);
                match kind {
                    Some(kd) if read && !failed => (i64::from(kd), sizes),
                    // "its definition could not be read"
                    _ => {
                        return Err(SolidError::surface(
                            OP_READ,
                            SurfaceFailure::BlendDefinitionUnreadable,
                        ))
                    }
                }
            } else {
                let kind = db.read_long()?;
                let v = db.read_doubles(3)?;
                let mut sizes = [0.0_f64; 3];
                for (x, &y) in sizes.iter_mut().zip(&v) {
                    *x = y;
                }
                (kind, sizes)
            };
            Some(chamfer_of_db(kind, sizes)?)
        } else {
            None
        };
        // the two supports, then the leader and the two seeds, in the file's order
        let read_support = |db: &mut DatabaseReader| -> Result<Surface> {
            if ascii {
                db.go_to_next_line();
            }
            let ty = db
                .read_type(false)?
                .type_code
                .ok_or_else(|| SolidError::invalid_input(OP_READ, "surface type not read"))?;
            Surface::read_from_db(k, ty, db, version)
        };
        let s0 = read_support(db)?;
        let s1 = read_support(db)?;
        if ascii {
            db.go_to_next_line();
        }
        let leader = read_curve(k, db, version)?;
        let read_seed = |db: &mut DatabaseReader| -> Result<BSplineCurve> {
            if ascii {
                db.go_to_next_line();
            }
            read_curve(k, db, version)
        };
        let seed0 = read_seed(db)?;
        let seed1 = read_seed(db)?;
        let law = if has_law {
            if ascii {
                db.go_to_next_line();
            }
            Some(read_curve(k, db, version)?)
        } else {
            None
        };
        let net = BSplineSurface::read_from_db(db, version)?;
        if values.iter().any(|v| !v.is_finite()) {
            return Err(SolidError::invalid_input(
                OP_READ,
                "its definition holds a number that is not finite",
            ));
        }
        let [side0, side1, r0, r1, thumbweight, bound, a0, b0, a1, b1] = values;
        if !(b0 != 0.0 && b1 != 0.0) {
            return Err(SolidError::invalid_input(
                OP_READ,
                "its parametrization is singular",
            ));
        }
        let input = BlendDefinitionInput {
            supports: [&s0, &s1],
            sides: [side0, side1],
            offsets: [r0, r1],
            law: law.as_ref(),
            // (a ULONG past u32 is no order: Create refuses it)
            order: u32::try_from(order).unwrap_or(u32::MAX),
            thumbweight,
            leader: &leader,
            seeds: [&seed0, &seed1],
            bound,
            chamfer,
        };
        let mut blend = Self::create(k, &net, &input, |n, w| {
            GnSectionFsg::is_valid(n as usize, w)
        })?;
        blend.def.map_a = [a0, a1];
        blend.def.map_b = [b0, b1];
        blend.def.swapped = swapped;
        Ok(blend)
    }

    /// Re-certifies the net against the definition (#2388): proves the net within the
    /// definition's bound of S again, as a blend rebuilt from a record must be before it
    /// is an operand ([`crate::blend::fillet_section::recertify`]). Returns the distance
    /// proved, at most the bound.
    ///
    /// With "Certify geometry" off ([`Kernel::uncertified`]) the bound is taken as it is
    /// stated, and so is the bound of a net built with it off
    /// ([`ProceduralBlend::is_uncertified`]), which is never refused: it is proved only when
    /// something asks for the proof ([`ProceduralBlend::prove`];
    /// docs/definitions-and-certificates.md §4.7).
    ///
    /// # Errors
    ///
    /// Those of [`crate::blend::fillet_section::recertify::recertify`]: a certified net not
    /// proved within the bound, or not a net of its definition's stations, is refused.
    pub fn recertify(&self, k: &Kernel) -> Result<f64> {
        if k.uncertified() || self.def.uncertified {
            return Ok(self.def.bound);
        }
        crate::blend::fillet_section::recertify::recertify(k, self)
    }

    /// Whether the net was built with "Certify geometry" off: its bound is a sampled
    /// estimate, not proved ([`ProceduralBlend::prove`] proves it).
    #[must_use]
    pub const fn is_uncertified(&self) -> bool {
        self.def.uncertified
    }

    /// Marks the net as built with "Certify geometry" off (its bound is the construction's
    /// sampled estimate).
    pub(crate) fn mark_uncertified(&mut self) {
        self.def.uncertified = true;
    }

    /// Proves a net built with "Certify geometry" off, on a certifying kernel: within its
    /// stated bound ([`Proof::Proved`]); failing that within [`UNCERTIFIED_CEILING`] times it,
    /// the bound then the one proved ([`Proof::Rebounded`], as a net edited after it was built
    /// is bounded again, #17015); or neither ([`Proof::NotProved`]). A certified net is proved
    /// as [`ProceduralBlend::recertify`] proves it, and a net the proof refuses is
    /// [`Proof::NotProved`] too. Nothing is refused: the caller decides.
    ///
    /// # Errors
    ///
    /// A cancel and an empty fuel tank; every other failure of the proof is
    /// [`Proof::NotProved`].
    pub fn prove(&self, k: &Kernel) -> Result<Proof> {
        let passes = |e: &SolidError| e.is_cancelled() || e.is_out_of_fuel();
        // (the proof runs certified whatever the caller's setting: it is what is asked for)
        let view;
        let k = if k.uncertified() {
            view = Kernel {
                certify_geometry: true,
                ..k.metadata_view(&k.context)
            };
            &view
        } else {
            k
        };
        match crate::blend::fillet_section::recertify::recertify(k, self) {
            Ok(b) => return Ok(Proof::Proved(b)),
            Err(e) if passes(&e) => return Err(e),
            Err(_) => {}
        }
        let ceiling = UNCERTIFIED_CEILING * self.def.bound;
        match crate::blend::fillet_section::recertify::rebound(k, self, ceiling) {
            Ok(Some(b)) => Ok(Proof::Rebounded(b)),
            Err(e) if passes(&e) => Err(e),
            Ok(None) | Err(_) => Ok(Proof::NotProved),
        }
    }

    /// [`ProceduralBlend::prove`], and the blend certified by what it proved: its bound the
    /// one proved and its mark cleared. A net not proved keeps its bound and its mark.
    ///
    /// # Errors
    ///
    /// Those of [`ProceduralBlend::prove`].
    pub fn prove_in_place(&mut self, k: &Kernel) -> Result<Proof> {
        let proof = self.prove(k)?;
        match proof {
            Proof::Proved(_) => self.def.uncertified = false,
            Proof::Rebounded(b) => {
                self.def.bound = b;
                self.def.uncertified = false;
                self.def.proved_with_room = false;
            }
            Proof::NotProved => {}
        }
        Ok(proof)
    }

    /// The floor of the bound (#2388): a forward error bound, at part scale at rounding
    /// level, of how S and the net are computed
    /// ([`crate::blend::fillet_section::recertify::precision_floor`]).
    ///
    /// # Errors
    ///
    /// Those of the supports' and the net's NURBS data.
    pub fn precision_floor(&self, k: &Kernel) -> Result<f64> {
        crate::blend::fillet_section::recertify::precision_floor(
            k,
            self.supports(),
            self.def.order,
            &self.net,
        )
    }

    /// Not the fork's: a bound of how far every point of `curve` over `interval` lies from S,
    /// where the curve runs along one of the net's boundary rows (a round's rail: the build
    /// makes each rail the net's row of its foot, on the net's own parameter). `constant` and
    /// `at` name the row as the iso line of an edge use's trim names it: [`SurfParamType::V`]
    /// for the row at `v = at`, run along u, and `at` must be an end of the net's domain in
    /// that parameter, where the row is the net's own control points.
    ///
    /// The bound is `bound + h`: every point of the curve is within `h` of a point of the row
    /// (their Hausdorff distance over `interval`, [`crv_deviation::certified_hausdorff`],
    /// which pairs equal parameters, so a curve on the row's parameter gives rounding), that
    /// point is the net's `B(uv)`, and `|B(uv) - S(uv)| <= bound`. A row of one weight is
    /// divided by it first (each coordinate rounded once, added). Every rounding is included.
    ///
    /// The bound is the one the kernel holds the net to ([`ProceduralBlend::recertify`]): proved
    /// for a net built certified; for one built with "Certify geometry" off, the bound it states,
    /// which every reader takes for it until something asks for the proof
    /// ([`ProceduralBlend::prove`]).
    ///
    /// `None` where nothing is bounded this way: a row that is not a boundary row, a rational
    /// or 2D curve, a row whose weights differ, an interval outside either curve's domain, or,
    /// for a net whose bound is stated (measured at the quarters of each span, not proved), an
    /// interval of fewer than five whole spans of the net or with part of a span at an end,
    /// where the gap function samples points that bound never measured. The caller measures
    /// those as before.
    ///
    /// # Errors
    ///
    /// A cancel and an empty fuel tank; every other failure is `None`.
    pub fn rail_distance(
        &self,
        curve: &BSplineCurve,
        interval: [f64; 2],
        constant: SurfParamType,
        at: f64,
    ) -> Result<Option<f64>> {
        use crate::nurbs::crv_deviation;
        use crate::nurbs::math::{gamma, CPoint, NOW, NOZ};
        use crate::nurbs::srf_basic::Direction;
        let domain = self.net.natural_uv_domain();
        let (lo, hi, dir) = match constant {
            SurfParamType::V => (domain.min().y, domain.max().y, Direction::U),
            SurfParamType::U => (domain.min().x, domain.max().x, Direction::V),
            _ => return Ok(None),
        };
        if at != lo && at != hi {
            return Ok(None);
        }
        let Some(net) = self.net.gw_nurb() else {
            return Ok(None);
        };
        let Ok(c) = curve.nurb_ref() else {
            return Ok(None);
        };
        if c.cpts().iter().any(|p| p.w != NOW || p.z == NOZ) {
            return Ok(None);
        }
        let passes = |e: &SolidError| e.is_unported_or_cancelled() || e.is_out_of_fuel();
        let row = match crate::nurbs::srf_tool::p1::extract_iso_crv(net, at, dir) {
            Ok(row) => row,
            Err(e) if passes(&e) => return Err(e),
            Err(_) => return Ok(None),
        };
        // A stated bound (a net built with "Certify geometry" off) was measured at a quarter, half
        // and three quarters of each of the net's spans. It holds every sample the gap function
        // takes only over whole spans, five or more: over n >= 10 spans that function samples the
        // middle and end of each, over 5 to 9 the quarters, all points the bound measured; over
        // fewer, or with part of a span at an end, it samples points the bound never measured.
        if self.def.uncertified && !whole_spans_at_least(row.knots(), interval, 5) {
            return Ok(None);
        }
        // the row's own points: a rational row of one weight is the plain curve of its points
        // divided by that weight, each coordinate rounded once
        let mut divided = 0.0_f64;
        let row = match row.cpts().first().map(|p| p.w) {
            Some(w) if w != NOW => {
                if w <= 0.0 || !w.is_finite() || row.cpts().iter().any(|p| p.w != w) {
                    return Ok(None);
                }
                let mut pw = Vec::new();
                for p in row.cpts() {
                    let q = CPoint::new(p.x / w, p.y / w, p.z / w, NOW);
                    divided = divided.max(q.x.abs()).max(q.y.abs()).max(q.z.abs());
                    pw.push(q);
                }
                match crate::nurbs::crv_basic::Curve::new(pw, row.degree(), row.knots().to_vec()) {
                    Ok(c) => c,
                    Err(e) if passes(&e) => return Err(e),
                    Err(_) => return Ok(None),
                }
            }
            _ => row,
        };
        // a curve on the row's own knots and weights: the largest distance of their control
        // points ([`shared_knot_distance`]); otherwise their certified Hausdorff distance, whose
        // rounding terms grow with the degree and the knots' size (a quintic rail 45 mm long:
        // 3.5e-11 for points 1.8e-15 apart)
        let h = match shared_knot_distance(c, &row) {
            Some(h) => h,
            None => match crv_deviation::certified_hausdorff(c, interval, &row, interval) {
                Ok(h) => h,
                Err(e) if passes(&e) => return Err(e),
                Err(_) => return Ok(None),
            },
        };
        if !h.is_finite() {
            return Ok(None);
        }
        // a coordinate rounded once moves its point by at most sqrt(3) gamma_1 of the largest
        let rounding = 2.0 * gamma(1) * divided;
        let d = (self.def.bound + h + rounding) * (1.0 + gamma(3));
        Ok(d.is_finite().then_some(d))
    }

    /// Whether the net answers an evaluation on `k` (#2510): the innermost [`NetScope`]
    /// asks for a tolerance at or above the net's certified bound, `|B - S| <= bound`.
    /// Outside every scope, or where the scope asks for less than the bound, S answers.
    #[must_use]
    pub fn net_answers(&self, k: &Kernel) -> bool {
        NetScope::tolerance(k) >= self.def.bound
    }

    /// [`ProceduralBlend::net_answers`] for one evaluation, counted when it does.
    fn evaluated_by_net(&self, k: &Kernel) -> bool {
        let answers = self.net_answers(k);
        if answers {
            count_net_evaluation(k);
        }
        answers
    }

    /// The net when it answers the current [`NetScope`] (counted as an evaluation).
    pub(crate) fn net_if_answers(&self, k: &Kernel) -> Option<&BSplineSurface> {
        self.evaluated_by_net(k).then_some(&self.net)
    }

    /// Not upstream (#29960): the domain [`ProceduralBlend::evaluate`] clamps `uv` into:
    /// the net's ([`BSplineSurface::evaluation_domain`]) where the net answers the
    /// [`NetScope`], else the definition's ([`ProceduralBlend::definition_evaluation_domain`]).
    #[must_use]
    pub fn evaluation_domain(&self, k: &Kernel) -> Option<Extent2d> {
        if self.net_answers(k) {
            self.net.evaluation_domain()
        } else {
            Some(self.definition_evaluation_domain())
        }
    }

    /// The domain the definition's evaluation clamps `uv` into
    /// ([`ProceduralBlend::evaluate_simple_definition`]): the net's natural domain, whether or
    /// not the net itself evaluates out of bounds.
    fn definition_evaluation_domain(&self) -> Extent2d {
        self.net.natural_uv_domain()
    }

    /// `Evaluate`: the definition's partials at `uv` in the surface's parameters (the
    /// net's where it answers the [`NetScope`], [`ProceduralBlend::net_answers`]). `uv`
    /// is clamped to the domain as the net's evaluation clamps it; with
    /// `non_zero_tangents`, a first partial that vanishes (a degenerate section) is
    /// replaced by the net's.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for `only_upper_half` with different orders; those of the
    /// definition's and the net's evaluations.
    pub fn evaluate(
        &self,
        k: &Kernel,
        uv: Point2,
        highest_u_deriv: usize,
        highest_v_deriv: usize,
        flags: EvaluateFlags,
    ) -> Result<Vec<Vec<Vec3>>> {
        // the net, within its bound of S, where the caller's scope asks for no more (#2510)
        if self.evaluated_by_net(k) {
            return self
                .net
                .evaluate(uv, highest_u_deriv, highest_v_deriv, flags);
        }
        if flags.only_upper_half && highest_u_deriv != highest_v_deriv {
            return Err(SolidError::invalid_input(
                OP_EVAL,
                "only the upper half needs equal orders",
            ));
        }
        let mut s_uv = uv;
        let domain = self.net.natural_uv_domain();
        if !domain.contains_point(s_uv, 0.0) && !self.net.is_out_of_bounds_enabled() {
            s_uv = domain.clamp_point(s_uv);
        }
        let simple = EvaluateFlags {
            only_upper_half: false,
            ..flags
        };
        let mut d =
            self.evaluate_simple_definition(k, s_uv, highest_u_deriv, highest_v_deriv, simple)?;
        if flags.non_zero_tangents && (highest_u_deriv >= 1 || highest_v_deriv >= 1) {
            let zero = EFF_ZERO * (1.0 + entry(&d, 0, 0).max_dimension());
            let u = highest_u_deriv >= 1 && entry(&d, 1, 0).length() < zero;
            let v = highest_v_deriv >= 1 && entry(&d, 0, 1).length() < zero;
            if u || v {
                let net_flags = EvaluateFlags {
                    only_upper_half: false,
                    non_zero_tangents: true,
                    ..flags
                };
                let net = self.net.evaluate(s_uv, 1, 1, net_flags)?;
                if u {
                    set_entry(&mut d, 1, 0, entry(&net, 1, 0));
                }
                if v {
                    set_entry(&mut d, 0, 1, entry(&net, 0, 1));
                }
            }
        }
        Ok(d)
    }

    /// `EvaluateSimple`: the definition's partials at `uv` (the net's where it answers
    /// the [`NetScope`]), `uv` clamped to the natural domain.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for `only_upper_half` with different orders; those of the
    /// definition's and the net's evaluations.
    pub fn evaluate_simple(
        &self,
        k: &Kernel,
        uv: Point2,
        highest_u_deriv: usize,
        highest_v_deriv: usize,
        flags: EvaluateFlags,
    ) -> Result<Vec<Vec<Vec3>>> {
        if self.evaluated_by_net(k) {
            return self.net.evaluate_simple(
                uv,
                highest_u_deriv,
                highest_v_deriv,
                flags.u_side == Side::Left,
                flags.v_side == Side::Left,
                flags.only_upper_half,
            );
        }
        self.evaluate_simple_definition(k, uv, highest_u_deriv, highest_v_deriv, flags)
    }

    /// The body of `EvaluateSimple` past its net-scope test.
    fn evaluate_simple_definition(
        &self,
        k: &Kernel,
        uv: Point2,
        highest_u_deriv: usize,
        highest_v_deriv: usize,
        flags: EvaluateFlags,
    ) -> Result<Vec<Vec<Vec3>>> {
        if flags.only_upper_half && highest_u_deriv != highest_v_deriv {
            return Err(SolidError::invalid_input(
                OP_EVAL_SIMPLE,
                "only the upper half needs equal orders",
            ));
        }
        let domain = self.net.natural_uv_domain();
        let s_uv = self.definition_evaluation_domain().clamp_point(uv);
        let st = self.definition_parameters(s_uv);
        let swapped = self.def.swapped;
        let (ls, lt) = if swapped {
            (highest_v_deriv, highest_u_deriv)
        } else {
            (highest_u_deriv, highest_v_deriv)
        };
        // the side of s the partials are taken on: the upper interval of the parameter
        // driving s (FromLeft TRUE) is the side after s where s grows with it (c5b6bb7);
        // at an end of the domain, the side inside it (not the fork's)
        let (along, lo, hi) = if swapped {
            (s_uv.y, domain.min().y, domain.max().y)
        } else {
            (s_uv.x, domain.min().x, domain.max().x)
        };
        let upper = if along >= hi {
            false
        } else if along <= lo {
            true
        } else if swapped {
            flags.v_side == Side::Left
        } else {
            flags.u_side == Side::Left
        };
        let before = upper != (self.def.map_b[0] > 0.0);
        let sd = self.evaluate_definition_sided(k, st.x, st.y, ls, lt, before)?;
        let [b0, b1] = self.def.map_b;
        let mut out = vec![vec![Vec3::ZERO; highest_v_deriv + 1]; highest_u_deriv + 1];
        for (i, row) in out.iter_mut().enumerate() {
            for (j, slot) in row.iter_mut().enumerate() {
                // d/du = b_s d/ds (b_t d/dt when swapped), d/dv the other
                let (a, b) = if swapped { (j, i) } else { (i, j) };
                let scale = pow_index(b0, a) * pow_index(b1, b);
                *slot = entry(&sd, a, b) * scale;
            }
        }
        Ok(out)
    }

    /// `EvaluatePoint`: the definition's point at `uv` (the net's where it answers the
    /// [`NetScope`]).
    ///
    /// # Errors
    ///
    /// Those of the definition's and the net's evaluations.
    pub fn evaluate_point(&self, k: &Kernel, uv: Point2) -> Result<Point3> {
        if self.evaluated_by_net(k) {
            return self.net.evaluate_point(uv);
        }
        let st = self.definition_parameters(uv);
        let d = self.evaluate_definition(k, st.x, st.y, 0, 0)?;
        Ok(entry(&d, 0, 0))
    }

    /// `CalculateBoundingBox`: the net's boxes (`SmBSplineSurface::CalculateBoundingBox`
    /// run for `this`, the surface holding the blend, whose virtual `IsKindOf` and
    /// `EvaluateNormal` the polar box takes) grown by the bound, so the normal and pseudo
    /// boxes hold the definition's points.
    ///
    /// # Errors
    ///
    /// Those of the net's boxes.
    pub fn calculate_bounding_box(
        &self,
        k: &Kernel,
        uv_domain: &Extent2d,
        req: &BoundingBoxRequest<'_>,
        this: &Surface,
    ) -> Result<BoundingBoxes> {
        let mut r = self
            .net
            .calculate_bounding_box_of(k, uv_domain, req, Some(this))?;
        if let Some(b) = r.normal.as_mut() {
            b.expand_absolute(self.def.bound);
        }
        if let Some(b) = r.pseudo.as_mut() {
            b.expand_absolute(self.def.bound);
        }
        Ok(r)
    }

    /// `Reparameterize`: the net's, the map following it.
    ///
    /// # Errors
    ///
    /// Those of the net's; `InvalidInput` for a new domain of zero width.
    pub fn reparameterize(&mut self, new_domain: &Extent2d) -> Result<()> {
        let old = self.net.natural_uv_domain();
        self.net.reparameterize(new_domain)?;
        for c in 0..2 {
            let (o0, o1) = if c == 0 {
                (old.min().x, old.max().x)
            } else {
                (old.min().y, old.max().y)
            };
            let (n0, n1) = if c == 0 {
                (new_domain.min().x, new_domain.max().x)
            } else {
                (new_domain.min().y, new_domain.max().y)
            };
            if !(n1 != n0) {
                return Err(SolidError::invalid_input(
                    OP_REPARAM,
                    "a domain of zero width",
                ));
            }
            // old = o0 + (new - n0) (o1 - o0) / (n1 - n0)
            let beta = (o1 - o0) / (n1 - n0);
            self.reparametrize_map(c == 0, o0 - n0 * beta, beta);
        }
        Ok(())
    }

    /// `Reverse`: the net's, the map following it.
    ///
    /// # Errors
    ///
    /// Those of the net's.
    pub fn reverse(&mut self, param: SurfParamType) -> Result<()> {
        let domain = self.net.natural_uv_domain();
        self.net.reverse(param)?;
        // old = min + max - new
        let u = param == SurfParamType::U;
        let sum = if u {
            domain.min().x + domain.max().x
        } else {
            domain.min().y + domain.max().y
        };
        self.reparametrize_map(u, sum, -1.0);
        Ok(())
    }

    /// `SplitAt`: the net's pieces, each with this definition and map (a new identity; the
    /// kernel, which the surfaces' splits take, is not needed).
    ///
    /// # Errors
    ///
    /// Those of the net's.
    pub fn split_at(
        &self,
        _k: &Kernel,
        param: f64,
        surf_param: SurfParamType,
    ) -> Result<(Self, Self)> {
        let (l, r) = self.net.split_at(param, surf_param)?;
        let mut left = Self {
            net: l,
            def: self.def.clone(),
        };
        left.renew();
        let mut right = Self {
            net: r,
            def: self.def.clone(),
        };
        right.renew();
        Ok((left, right))
    }

    /// The blend moved by `by` (its supports, leader and net), its bound as it is: the
    /// blend in another frame ([`crate::blend::fillet_section::recertify`]).
    ///
    /// # Errors
    ///
    /// Those of the supports', the leader's and the net's transforms.
    pub(crate) fn translated(&self, k: &Kernel, by: Vec3) -> Result<Self> {
        self.placed_by(k, &Axis2Placement::from_stored(by, Vec3::X, Vec3::Y))
    }

    /// [`ProceduralBlend::translated`] for any rigid motion, `place`.
    ///
    /// # Errors
    ///
    /// Those of [`ProceduralBlend::translated`].
    pub(crate) fn placed_by(&self, k: &Kernel, place: &Axis2Placement) -> Result<Self> {
        let mut moved = self.clone();
        for support in &mut moved.def.supports {
            support.transform_at_depth(k, place, None, 1)?;
        }
        moved.def.leader.transform(place, None)?;
        moved.net.transform(place, None)?;
        moved.def.shared = moved.def.shared_again(k)?;
        moved.renew();
        Ok(moved)
    }

    /// `Transform`: a rigid motion with a uniform scale; the supports, the leader and
    /// the net move alike, the radius and the bound scale, and the bound takes in the
    /// motion's rounding where the round now lies (#2388; the bound is of the round's own
    /// frame, which moves with it).
    ///
    /// # Errors
    ///
    /// `SM_ERR` for a scale that is not uniform and positive; those of the supports',
    /// the leader's, the law's and the net's transforms.
    pub fn transform_at_depth(
        &mut self,
        k: &Kernel,
        rotate_n_move: &Axis2Placement,
        scale: Option<Vec3>,
        depth: usize,
    ) -> Result<()> {
        self.transform_notifying_at_depth(k, rotate_n_move, scale, depth, &mut |_| Ok(()))
    }

    /// [`ProceduralBlend::transform_at_depth`] with the edit notifications of the net's
    /// transform ([`BSplineSurface::transform_notifying`]) sent through `notify`.
    ///
    /// # Errors
    ///
    /// Those of [`ProceduralBlend::transform_at_depth`] and of `notify`.
    pub(crate) fn transform_notifying_at_depth(
        &mut self,
        k: &Kernel,
        rotate_n_move: &Axis2Placement,
        scale: Option<Vec3>,
        depth: usize,
        notify: &mut EditNotify<'_>,
    ) -> Result<()> {
        let mut factor = 1.0;
        if let Some(sc) = scale {
            #[allow(clippy::neg_cmp_op_on_partial_ord)] // the fork's NaN-refusing test
            if !are_same(sc.x, sc.y) || !are_same(sc.x, sc.z) || !(sc.x > EFF_ZERO) {
                return Err(SolidError::surface(
                    OP_TRANSFORM,
                    SurfaceFailure::ScaleNotUniform,
                ));
            }
            factor = sc.x;
        }
        for support in &mut self.def.supports {
            support.transform_at_depth(k, rotate_n_move, scale, depth + 1)?;
        }
        self.def.leader.transform(rotate_n_move, scale)?;
        if factor != 1.0 {
            if let Some(law) = self.def.law.as_mut() {
                law.transform(&Axis2Placement::default(), scale)?;
            }
        }
        for r in &mut self.def.offsets {
            *r *= factor;
        }
        self.def.chamfer = self.def.chamfer.map(|c| c.scaled(factor));
        self.renew();
        self.net.transform_notifying(rotate_n_move, scale, notify)?;
        // (#2388) the bound is taken in the round's own frame, which moves with it: it
        // scales, and takes in the motion's own rounding where the round now lies
        self.def.bound = self.def.bound * factor
            + crate::blend::fillet_section::recertify::transform_rounding(&self.net)?;
        self.def.proved_with_room = false;
        // (the old rule's plane is the unmoved supports': where deriving it again fails, as
        // on a cancel, the moved definition keeps the general system)
        match self.def.shared_again(k) {
            Ok(shared) => self.def.shared = shared,
            Err(error) => {
                self.def.shared = None;
                return Err(error);
            }
        }
        Ok(())
    }
}

/// Re-certifies every face of `b` whose surface is a blend by its definition
/// ([`ProceduralBlend::recertify`]), as a body rebuilt from a record must be before its
/// faces are operands.
///
/// # Errors
///
/// `SM_ERR` naming the first face whose net is not proved within its bound of its
/// definition (or is not a net of its definition's stations); those of the face lookups.
pub fn recertify_faces(k: &Kernel, b: &crate::topology::Brep) -> Result<()> {
    for &f in b.face_list() {
        let Some(surface) = b.face(f)?.surface.as_ref() else {
            continue;
        };
        if let Some(blend) = surface.procedural_blend() {
            blend.recertify(k).map_err(|e| {
                // (a cancel ends the operation; it is no refusal of the face)
                if e.is_cancelled() {
                    return e;
                }
                Failure::new(OP_RECERTIFY, SurfaceFailure::NetNotCertified)
                    .at(crate::error::EntityRef::Face(f))
                    .caused_by(e)
                    .into_error()
            })?;
        }
    }
    Ok(())
}

/// A blend face's net (#2485): a certified B-spline approximation of its definition, or
/// its exact surface.
#[derive(Debug, Clone, Copy)]
pub enum BlendNet<'a> {
    /// A procedural blend's net, within its bound of the definition.
    Approx(&'a BSplineSurface),
    /// An exact round's surface, which is its definition (bound 0).
    Exact(&'a Surface),
}

/// A blend face by its definition (#2485), whatever its surface's kind: a procedural blend
/// ([`SurfaceKind::ProceduralBlend`]), or a round of an exact class, which keeps its
/// analytic kind and carries its definition ([`exact::ExactRound`]). Every blend face is
/// reached through [`Surface::procedural_blend`], not by matching its kind.
#[derive(Debug, Clone, Copy)]
pub enum BlendRef<'a> {
    /// A procedural blend.
    Procedural(&'a ProceduralBlend),
    /// An exact round and its surface.
    Exact {
        /// The definition.
        round: &'a exact::ExactRound,
        /// The surface, its net.
        net: &'a Surface,
    },
    /// A blend corner's face (#2488) and its surface.
    Corner {
        /// The definition.
        corner: &'a corner::CornerDefinition,
        /// The surface, its net.
        net: &'a Surface,
    },
    /// A drafted face's surface ([`crate::offset::draft`]) and its definition.
    Draft {
        /// The definition.
        draft: &'a crate::offset::draft::definition::DraftDefinition,
        /// The surface, its net.
        net: &'a Surface,
    },
    /// A multi-section blend's surface ([`crate::sweep::section_blend`], #3140) and its
    /// definition.
    SectionBlend {
        /// The definition.
        blend: &'a crate::sweep::section_blend::SectionBlendDefinition,
        /// The surface, its net.
        net: &'a Surface,
    },
    /// A foot blend's section face ([`crate::blend::foot_blend`], a weld bead's, #15129) and
    /// its definition.
    FootBlend {
        /// The definition.
        blend: &'a crate::blend::foot_blend::FootBlendDefinition,
        /// The surface, its net.
        net: &'a Surface,
    },
}

/// The definition a surface keeps beside its kind ([`Surface::procedural_blend`],
/// [`Surface::procedural_sweep`]): a round of an exact class (#2485), a blend corner's face
/// (#2488), a screw-swept wall (#2572), a drafted face's or a multi-section blend's (#3140).
#[derive(Debug, Clone)]
pub enum KeptDefinition {
    /// An exact round's.
    Round(exact::ExactRound),
    /// A blend corner face's.
    Corner(corner::CornerDefinition),
    /// A swept wall's.
    Sweep(crate::surface::procedural_sweep::ProceduralSweep),
    /// A drafted face's ([`crate::offset::draft`]).
    Draft(crate::offset::draft::definition::DraftDefinition),
    /// A multi-section blend's ([`crate::sweep::section_blend`], #3140).
    SectionBlend(crate::sweep::section_blend::SectionBlendDefinition),
    /// A foot blend's section face's ([`crate::blend::foot_blend`], a weld bead's, #15129).
    FootBlend(Box<crate::blend::foot_blend::FootBlendDefinition>),
    /// A certified offset sheet's definition `S + d n` ([`crate::surface::offset_definition`]).
    Offset(crate::surface::offset_definition::OffsetDefinition),
}

impl KeptDefinition {
    /// Whether the definition follows a motion of its net by `scale`: a sweep's only
    /// under a uniform one ([`crate::surface::procedural_sweep::ProceduralSweep::follows`]);
    /// a round's, a corner's and a drafted face's always (their own transforms refuse what
    /// they cannot follow: a draft, a scale that is not uniform); a section blend's always (it
    /// keeps the motion); a foot blend's only under a rigid one (no scale, or 1 on every
    /// axis within rounding, [`crate::blend::foot_blend::FootBlendDefinition::follows`]): its
    /// legs, sagitta and bound are lengths it does not scale, and a mirror turns
    /// its sides, so a mirrored or scaled bead face is left behind as a sweep's is.
    #[must_use]
    pub fn follows(&self, scale: Option<Vec3>) -> bool {
        match self {
            Self::Sweep(_) => crate::surface::procedural_sweep::ProceduralSweep::follows(scale),
            Self::FootBlend(_) => crate::blend::foot_blend::FootBlendDefinition::follows(scale),
            Self::Offset(_) => crate::surface::offset_definition::OffsetDefinition::follows(scale),
            Self::Round(_) | Self::Corner(_) | Self::Draft(_) | Self::SectionBlend(_) => true,
        }
    }

    /// Moves the definition with its net ([`exact::ExactRound::transform`],
    /// [`corner::CornerDefinition::transform`],
    /// [`crate::surface::procedural_sweep::ProceduralSweep::transform`],
    /// [`crate::offset::draft::definition::DraftDefinition::transform`],
    /// [`crate::sweep::section_blend::SectionBlendDefinition::transform`]).
    ///
    /// # Errors
    ///
    /// Those of the motions.
    pub fn transform(
        &mut self,
        k: &Kernel,
        rotate_n_move: &Axis2Placement,
        scale: Option<Vec3>,
        depth: usize,
    ) -> Result<()> {
        match self {
            Self::Round(r) => r.transform(k, rotate_n_move, scale, depth),
            Self::Corner(c) => c.transform(k, rotate_n_move, scale, depth),
            Self::Sweep(s) => s.transform(rotate_n_move, scale),
            Self::Draft(d) => d.transform(k, rotate_n_move, scale, depth),
            Self::SectionBlend(b) => {
                b.transform(rotate_n_move, scale);
                Ok(())
            }
            Self::FootBlend(b) => b.transform(rotate_n_move, scale),
            Self::Offset(o) => o.transform(k, rotate_n_move, scale, depth),
        }
    }

    /// Whether the definition is read through a map of the net's parameters, which the
    /// net's reversals, reparametrisations and swaps move: an exact round's leader map, a
    /// sweep's map. A corner's definition is a set's, and a drafted face's is in model space
    /// (its net is the drafted plane or cone itself): neither has one. A section blend's is
    /// its net's own parametrisation, compared in any orientation: it has none.
    #[must_use]
    pub const fn has_parameter_map(&self) -> bool {
        matches!(self, Self::Round(_) | Self::Sweep(_) | Self::Offset(_))
    }

    /// The net's parameter in `u` (or v) became `w'` with `w = alpha + beta w'`: the map
    /// follows ([`KeptDefinition::has_parameter_map`]).
    pub(crate) fn reparametrize_map(&mut self, u: bool, alpha: f64, beta: f64) {
        match self {
            Self::Round(r) => r.reparametrize_map(u, alpha, beta),
            Self::Sweep(s) => s.reparametrize_map(u, alpha, beta),
            Self::Offset(o) => o.reparametrize_map(u, alpha, beta),
            Self::Corner(_) | Self::Draft(_) | Self::SectionBlend(_) | Self::FootBlend(_) => {}
        }
    }

    /// The net's u and v swapped: the map follows.
    pub(crate) fn swap_map(&mut self) {
        match self {
            Self::Round(r) => r.swap_map(),
            Self::Sweep(s) => s.swap_map(),
            Self::Offset(o) => o.swap_map(),
            Self::Corner(_) | Self::Draft(_) | Self::SectionBlend(_) | Self::FootBlend(_) => {}
        }
    }
}

impl<'a> BlendRef<'a> {
    /// The net.
    #[must_use]
    pub fn net(&self) -> BlendNet<'a> {
        match *self {
            Self::Procedural(p) => BlendNet::Approx(&p.net),
            Self::Exact { net, .. } | Self::Draft { net, .. } | Self::SectionBlend { net, .. } => {
                BlendNet::Exact(net)
            }
            Self::Corner { corner, net } => match (corner.is_exact(), net.kind()) {
                (false, SurfaceKind::BSpline(b)) => BlendNet::Approx(b),
                _ => BlendNet::Exact(net),
            },
            Self::FootBlend { net, .. } => match net.kind() {
                SurfaceKind::BSpline(b) => BlendNet::Approx(b),
                _ => BlendNet::Exact(net),
            },
        }
    }

    /// The net's certified distance from the definition (0 for an exact round).
    #[must_use]
    pub fn bound(&self) -> f64 {
        match *self {
            Self::Procedural(p) => p.def.bound,
            Self::Exact { round, .. } => round.bound(),
            Self::Corner { corner, .. } => corner.bound(),
            Self::Draft { draft, .. } => draft.bound(),
            Self::SectionBlend { blend, .. } => blend.bound(),
            Self::FootBlend { blend, .. } => blend.bound(),
        }
    }

    /// The section's order; for a corner's face, the order it meets its neighbours to (1: G1).
    #[must_use]
    pub fn order(&self) -> u32 {
        match *self {
            Self::Procedural(p) => p.def.order,
            Self::Exact { round, .. } => round.order(),
            Self::Corner { corner, .. } => corner.order(),
            // (a drafted face meets its neighbours where they are cut to it; a foot blend's
            // section is the chord or its arc at a sagitta, order 0)
            Self::Draft { .. } | Self::FootBlend { .. } => 0,
            // the least of the orders its two ends hold their frames to
            Self::SectionBlend { blend, .. } => {
                let [a, b] = blend.orders();
                let c = a.conditions().min(b.conditions());
                u32::try_from(c.saturating_sub(1)).unwrap_or(0)
            }
        }
    }

    /// The surface S1 (0) or S2 (1) the ball rolls on.
    #[must_use]
    pub fn support(&self, i: usize) -> Option<&'a Surface> {
        match *self {
            Self::Procedural(p) => p.support(i),
            Self::Exact { round, .. } => round.support(i),
            Self::Corner { corner, .. } => corner.support(i),
            Self::Draft { draft, .. } => (i == 0).then(|| draft.source()),
            // (a section blend runs through its sections; it rolls on no surface. A foot
            // blend's supports stay where the bead was made, before its motions: not the moved
            // face's)
            Self::SectionBlend { .. } | Self::FootBlend { .. } => None,
        }
    }

    /// The exact round's definition, for an exact round.
    #[must_use]
    pub const fn exact(&self) -> Option<&'a exact::ExactRound> {
        match *self {
            Self::Exact { round, .. } => Some(round),
            Self::Procedural(_)
            | Self::Corner { .. }
            | Self::Draft { .. }
            | Self::SectionBlend { .. }
            | Self::FootBlend { .. } => None,
        }
    }

    /// The corner face's definition, for a blend corner's face (#2488).
    #[must_use]
    pub const fn corner(&self) -> Option<&'a corner::CornerDefinition> {
        match *self {
            Self::Corner { corner, .. } => Some(corner),
            Self::Procedural(_)
            | Self::Exact { .. }
            | Self::Draft { .. }
            | Self::SectionBlend { .. }
            | Self::FootBlend { .. } => None,
        }
    }

    /// The drafted face's definition, for a drafted face.
    #[must_use]
    pub const fn draft(&self) -> Option<&'a crate::offset::draft::definition::DraftDefinition> {
        match *self {
            Self::Draft { draft, .. } => Some(draft),
            Self::Procedural(_)
            | Self::Exact { .. }
            | Self::Corner { .. }
            | Self::SectionBlend { .. }
            | Self::FootBlend { .. } => None,
        }
    }

    /// The multi-section blend's definition, for a section blend's face (#3140).
    #[must_use]
    pub const fn section_blend(
        &self,
    ) -> Option<&'a crate::sweep::section_blend::SectionBlendDefinition> {
        match *self {
            Self::SectionBlend { blend, .. } => Some(blend),
            Self::Procedural(_)
            | Self::Exact { .. }
            | Self::Corner { .. }
            | Self::Draft { .. }
            | Self::FootBlend { .. } => None,
        }
    }

    /// The foot blend's definition, for a foot blend's section face (a weld bead's, #15129).
    #[must_use]
    pub const fn foot_blend(&self) -> Option<&'a crate::blend::foot_blend::FootBlendDefinition> {
        match *self {
            Self::FootBlend { blend, .. } => Some(blend),
            Self::Procedural(_)
            | Self::Exact { .. }
            | Self::Corner { .. }
            | Self::Draft { .. }
            | Self::SectionBlend { .. } => None,
        }
    }

    /// Re-certifies the net against the definition ([`ProceduralBlend::recertify`],
    /// [`exact::ExactRound::recertify`]): the distance proved.
    ///
    /// # Errors
    ///
    /// Those of the two re-certifications.
    pub fn recertify(&self, k: &Kernel) -> Result<f64> {
        match *self {
            Self::Procedural(p) => p.recertify(k),
            Self::Exact { round, net } => round.recertify(k, net),
            Self::Corner { corner, net } => corner.recertify(k, net),
            Self::Draft { draft, net } => draft.recertify(k, net),
            Self::SectionBlend { blend, net } => blend.recertify(net),
            Self::FootBlend { blend, net } => blend.recertify(k, net),
        }
    }
}

impl BlendDefinition {
    /// The shared profile of the definition's supports as they now stand, derived as
    /// [`ProceduralBlend::create`] derives it, so as a read of the definition's record does: a
    /// motion derives it again rather than move it, and the moved definition evaluates bit for
    /// bit as its record read back (docs/definitions-and-certificates.md §7, invariant 9).
    fn shared_again(&self, k: &Kernel) -> Result<Option<SharedProfile>> {
        let [s0, s1] = &self.supports;
        let [seed0, seed1] = &self.seeds;
        shared_profile_of(
            k,
            [&**s0, &**s1],
            self.sides,
            [seed0, seed1],
            self.order == 1 && self.law.is_none(),
            self.bound,
        )
    }

    /// The wire formats keep a chamfer's signed normal offsets to distinguish cuts whose
    /// centres lie on opposite sides of a support but stand equally far from it.
    pub(crate) fn stored_offsets(&self) -> Result<[f64; 2]> {
        match self.chamfer {
            Some(c) => c.signed_lengths(self.offsets),
            None => Ok(self.offsets),
        }
    }

    /// This definition on the given supports (copies that copy the supports their own
    /// way), the identity kept.
    fn with_supports(&self, supports: [Box<Surface>; 2]) -> Self {
        Self {
            supports,
            sides: self.sides,
            offsets: self.offsets,
            law: self.law.clone(),
            order: self.order,
            thumbweight: self.thumbweight,
            leader: self.leader.clone(),
            seeds: self.seeds.clone(),
            bound: self.bound,
            chamfer: self.chamfer,
            map_a: self.map_a,
            map_b: self.map_b,
            swapped: self.swapped,
            identity: Arc::clone(&self.identity),
            uncertified: self.uncertified,
            proved_with_room: self.proved_with_room,
            shared: self.shared,
        }
    }
}

/// `d[i][j]`, zero outside.
fn entry(d: &[Vec<Vec3>], i: usize, j: usize) -> Vec3 {
    d.get(i)
        .and_then(|row| row.get(j))
        .copied()
        .unwrap_or(Vec3::ZERO)
}

/// Sets `d[i][j]` when it is inside.
fn set_entry(d: &mut [Vec<Vec3>], i: usize, j: usize, v: Vec3) {
    if let Some(slot) = d.get_mut(i).and_then(|row| row.get_mut(j)) {
        *slot = v;
    }
}

/// `smos_Pow(x, (double)n)`.
fn pow_index(x: f64, n: usize) -> f64 {
    #[allow(clippy::cast_precision_loss)]
    let e = n as f64;
    det::powf(x, e)
}

// Rounding in the chord's crease test (PROVEN). `u` is `UNIT` (2^-53), `γ_n` is
// `gamma(n)`, `L(v)` is `v.length()` as computed and `|v|` the exact length of the vector
// `v` as stored. Every operation of the bound's own arithmetic below is a rounded-to-nearest
// operation on finite values followed by `up` or `down` (one place outward), so its result
// encloses the exact one; `gamma_up(n)` is at least the exact `γ_n`. The error counts are
// those of the standard model, `fl(x op y) = (x op y)(1 + δ)`, `|δ| <= u`:
// - a length: three squares and two sums give the sum of squares within `γ_3`, the square
//   root halves that and adds its own `u`, so `|v| <= (1 + γ_5) L(v)` and
//   `|v| >= (1 - γ_4) L(v)` (`len_up`, `len_down`);
// - a dot product: `|fl(x . y) - x . y| <= γ_3 Σ|x_i y_i| <= γ_3 |x| |y|`;
// - a cross product: each component is two products and a difference, so
//   `|fl(x × y) - x × y| <= γ_2 sqrt(2) |x| |y|` (each component within
//   `γ_2 (|x_j y_k| + |x_k y_j|)`; the squares of those sum to at most `2 |x|^2 |y|^2`).
// Underflow: the lengths of the chord, of the rows' steps and of the normals are refused
// below `TINY` (1e-60, above 2^-200), so the absolute error of an underflowing product
// (at most 2^-1075) is far inside the margin each count keeps (`γ_{n+1}` for `γ_n`, 1.5 or
// 2 for `sqrt(2)`); the two lengths that can underflow, of `q - p` and of a cross product
// of normals, carry an explicit absolute term or margin (`segment_distance_lower`,
// `normal_turn_sine`).

/// The smallest length of a chord, a row's step or a normal the crease test bounds
/// (above 2^-200; see the rounding note above). Below it the test gives no bound and
/// the knot is listed.
const TINY: f64 = 1.0e-60;

/// `x`, moved one place up: at least the exact result of the rounded-to-nearest
/// operation that produced a finite `x`.
fn up(x: f64) -> f64 {
    crate::geom::certified::next_up(x)
}

/// `x`, moved one place down: at most the exact result of the rounded-to-nearest
/// operation that produced a finite `x`.
fn down(x: f64) -> f64 {
    -crate::geom::certified::next_up(-x)
}

/// At least the exact `γ_n`: `n u` and `1 - n u` are exact, the quotient is rounded once.
fn gamma_up(n: usize) -> f64 {
    up(crate::nurbs::math::gamma(n))
}

/// At least `|v|`, from `l = L(v)`: `(1 + γ_5) l`.
fn len_up(l: f64) -> f64 {
    up(l * up(1.0 + gamma_up(5)))
}

/// At most `|v|`, from `l = L(v)`: `(1 - γ_4) l`.
fn len_down(l: f64) -> f64 {
    down(l * down(1.0 - gamma_up(4)))
}

/// A lower bound on the sine of [`crate::geom::tol::ANG_TOL_DEG`]: the angle in radians
/// as computed is within `γ_3` of the exact one (the rounded `π`, the division and the
/// product), and `sin x >= x - x^3 / 6` for `x >= 0`, increasing in `x` below `sqrt(2)`.
/// PROVEN; no library sine (its rounding is not specified).
fn sin_turn_lower() -> f64 {
    let x = crate::geom::tol::ANG_TOL_DEG * (std::f64::consts::PI / 180.0);
    let x = down(x * down(1.0 - gamma_up(3)));
    let cube = up(up(x * x) * x);
    down(x - up(cube / 6.0))
}

/// The normals `chord × v_i` of one side of a knot's row, as computed, and a radius
/// `e` with `|n_i - ñ_i| <= e`, `ñ_i = (c_1 - c_0) × v~_i` the exact normal of the stored
/// control points (`chord = fl(c_1 - c_0)`, `v_i` a rounded difference of two of them).
/// Each component of `n_i` is two products of rounded differences and their difference,
/// four roundings on each term, so `|n_i - ñ_i| <= γ_4 sqrt(2) |C~| |V~|`; with
/// `|C~| <= |C| / (1 - u) <= (1 + γ_5) L(C) / (1 - u)` (and so for `V`),
/// `sqrt(2) (1 + γ_5)^2 / (1 - u)^2 < 1.5` gives `e = 1.5 γ_4 L(C) max L(V_i)`. PROVEN.
/// Infinite where a length is not finite or is below `TINY`.
fn rounded_normals(chord: Vec3, v: [Vec3; 2]) -> ([Vec3; 2], f64) {
    let [v0, v1] = v;
    let normals = [chord.cross(v0), chord.cross(v1)];
    let lc = chord.length();
    let lv = [v0.length(), v1.length()];
    if !std::iter::once(&lc)
        .chain(&lv)
        .all(|&l| l.is_finite() && l >= TINY)
    {
        return (normals, f64::INFINITY);
    }
    let [lv0, lv1] = lv;
    let e = up(up(up(1.5 * gamma_up(4)) * lc) * lv0.max(lv1));
    (normals, e)
}

/// A bound on the sine of the angle between the exact normals `ñ_a(w) = (1 - w) ã_0 +
/// w ã_1` and `ñ_b(w)` over `w` in `[0, 1]` ([`ProceduralBlend::chord_creases`]), from the
/// computed normals `a`, `b` and radii `ea`, `eb` with `|a_i - ã_i| <= ea`,
/// `|b_i - b~_i| <= eb` ([`rounded_normals`]). PROVEN:
/// - for the computed normals, `n_a(w) . n_b(w)` and `n_a(w) × n_b(w)` are quadratics in
///   `w` whose Bernstein coefficients are the three `dots` and `crosses` below, exactly;
///   each dot coefficient is computed within `γ_5 M` (`M` at least every `|a_i| |b_j|`;
///   the middle one is two dots, a sum and an exact halving), so all three above `γ_5 M`
///   make the angle `θ(w)` between `n_a(w)` and `n_b(w)` less than a quarter turn; each
///   cross coefficient is within `sqrt(2) γ_3 M` of its computed value, which `2 γ_3 M`
///   covers with the underflow of its length; and `|n_a(w)| >= D_a`, a lower bound on the
///   distance from the origin to the segment `a_0 a_1` ([`segment_distance_lower`]), so
///   `sin θ(w) <= s = T / (D_a D_b)`, `T` the largest cross coefficient's length;
/// - `|n_a(w) - ñ_a(w)| <= ea` (a convex combination of the endpoints' errors), so the
///   angle `α` between them has `sin α <= ra = ea / D_a`, and so `β`, `rb` for `b`;
/// - the exact angle is at most `θ + α + β`; with `S = s + ra + rb < 1` each of the three
///   is at most `π/2` times its sine bound (`asin x <= π x / 2` on `[0, 1]`), so their sum
///   is below a quarter turn and `sin(θ + α + β) <= sin θ + sin α + sin β <= S`.
///
/// Returns `S`. `None` where that is no bound: a dot coefficient not above its rounding,
/// a length not finite or below `TINY`, a distance bound not positive, or `S >= 1`.
fn normal_turn_sine(a: [Vec3; 2], ea: f64, b: [Vec3; 2], eb: f64) -> Option<f64> {
    let [a0, a1] = a;
    let [b0, b1] = b;
    let la = a0.length().max(a1.length());
    let lb = b0.length().max(b1.length());
    if ![a0, a1, b0, b1]
        .iter()
        .all(|v| v.length().is_finite() && v.length() >= TINY)
    {
        return None;
    }
    let m = up(len_up(la) * len_up(lb));
    let dots = [a0.dot(b0), 0.5 * (a0.dot(b1) + a1.dot(b0)), a1.dot(b1)];
    let dot_slack = up(gamma_up(5) * m);
    if !dots.iter().all(|&x| x > dot_slack) {
        return None;
    }
    let crosses = [
        a0.cross(b0),
        (a0.cross(b1) + a1.cross(b0)) * 0.5,
        a1.cross(b1),
    ];
    let mut top = 0.0_f64;
    for x in crosses {
        let l = x.length();
        if !l.is_finite() {
            return None;
        }
        top = top.max(len_up(l));
    }
    let top = up(top + up(up(2.0 * gamma_up(3)) * m));
    let da = segment_distance_lower(a0, a1);
    let db = segment_distance_lower(b0, b1);
    if da.is_nan() || db.is_nan() || da <= 0.0 || db <= 0.0 {
        return None;
    }
    let s = up(top / down(da * db));
    let total = up(up(s + up(ea / da)) + up(eb / db));
    (total < 1.0).then_some(total)
}

/// A lower bound on the distance from the origin to the segment from `p` to `q` (finite,
/// each at least `TINY` long; checked by [`normal_turn_sine`]). PROVEN: the distance is
/// `|p|` where the foot of the perpendicular falls before `p` (`p . (q - p) > 0`), `|q|`
/// where it falls past `q` (`q . (q - p) < 0`), and at least the line's distance
/// `|p × q| / |q - p|` always; it is also at least `|p| - |q - p|` and `|q| - |q - p|`
/// (the triangle inequality). The two sides' tests are computed as `p.q - p.p` and
/// `q.q - p.q`, each within `γ_4 (|p| |q| + |p|^2)` (so for `q`): two dots within `γ_3`
/// and a difference; a side is taken only beyond that. `|p × q|` is within
/// `sqrt(2) γ_2 |p| |q|` (1.5 covers the underflow of its length), and
/// `|q - p| <= (1 + γ_1) |fl(q - p)|`, plus 1e-150 for the underflow of a short
/// difference's length (above 2^-536, the most it can lose).
fn segment_distance_lower(p: Vec3, q: Vec3) -> f64 {
    let (lp, lq) = (len_down(p.length()), len_down(q.length()));
    if p == q {
        return lp;
    }
    let (pu, qu) = (len_up(p.length()), len_up(q.length()));
    let eu = up(up(len_up((q - p).length()) * up(1.0 + gamma_up(1))) + 1.0e-150);
    let pq = up(pu * qu);
    if p.dot(q) - p.dot(p) > up(gamma_up(4) * up(pq + up(pu * pu))) {
        return lp; // the foot falls before p
    }
    if q.dot(q) - p.dot(q) < -up(gamma_up(4) * up(pq + up(qu * qu))) {
        return lq; // the foot falls past q
    }
    let cross = down(len_down(p.cross(q).length()) - up(up(1.5 * gamma_up(2)) * pq));
    down(lp - eu).max(down(lq - eu)).max(down(cross / eu))
}

/// A bound of `|C(t) - R(t)|` at every parameter for two polynomial 3D curves of one degree on
/// one knot vector: the largest distance of their control points, `C - R = sum N_i (P_i - Q_i)`
/// with the basis functions nonnegative and summing to one. Each distance is formed from
/// coordinate differences, squares, a sum and a root, so within `gamma(4)` of itself. `None` for
/// curves of different degrees, knots or numbers of points, a rational or 2D curve (weights
/// other than none: the identity needs both polynomial), or a distance not finite.
fn shared_knot_distance(
    c: &crate::nurbs::crv_basic::Curve,
    row: &crate::nurbs::crv_basic::Curve,
) -> Option<f64> {
    use crate::nurbs::math::{gamma, NOW, NOZ};
    let polynomial =
        |x: &crate::nurbs::crv_basic::Curve| x.cpts().iter().all(|p| p.w == NOW && p.z != NOZ);
    if c.degree() != row.degree()
        || c.knots() != row.knots()
        || c.cpts().len() != row.cpts().len()
        || !polynomial(c)
        || !polynomial(row)
    {
        return None;
    }
    let mut most = 0.0_f64;
    for (a, b) in c.cpts().iter().zip(row.cpts()) {
        let (dx, dy, dz) = (a.x - b.x, a.y - b.y, a.z - b.z);
        let d = det::sqrt(dx * dx + dy * dy + dz * dz);
        if !d.is_finite() {
            return None;
        }
        most = most.max(d);
    }
    Some(most * (1.0 + gamma(4)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The control-point bound of a rail on its row's knots holds only for two polynomial curves
    /// of one degree on one knot vector: a rational row, other knots or a 2D curve get none (the
    /// caller then takes the certified Hausdorff distance).
    #[test]
    fn a_rail_is_bounded_by_its_points_only_on_its_rows_knots_and_weights() {
        use crate::nurbs::crv_basic::Curve as NlCurve;
        use crate::nurbs::math::{CPoint, NOW, NOZ};
        let cubic = |pts: &[[f64; 4]], knots: &[f64]| {
            NlCurve::new(
                pts.iter()
                    .map(|p| CPoint::new(p[0], p[1], p[2], p[3]))
                    .collect(),
                3,
                knots.to_vec(),
            )
            .unwrap()
        };
        let knots = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let rail = cubic(
            &[
                [0.0, 0.0, 0.0, NOW],
                [1.0, 1.0, 0.0, NOW],
                [2.0, 1.0, 0.0, NOW],
                [3.0, 0.0, 0.0, NOW],
            ],
            &knots,
        );
        let near = cubic(
            &[
                [0.0, 0.0, 0.0, NOW],
                [1.0, 1.0, 1e-9, NOW],
                [2.0, 1.0, 0.0, NOW],
                [3.0, 0.0, 0.0, NOW],
            ],
            &knots,
        );
        let h = shared_knot_distance(&rail, &near).unwrap();
        assert!((1e-9..1.1e-9).contains(&h), "{h}");
        assert_eq!(shared_knot_distance(&rail, &rail), Some(0.0));
        // a rational row of the same points: weights other than none, no such bound
        let rational = cubic(
            &[
                [0.0, 0.0, 0.0, 1.0],
                [2.0, 2.0, 0.0, 2.0],
                [2.0, 1.0, 0.0, 1.0],
                [3.0, 0.0, 0.0, 1.0],
            ],
            &knots,
        );
        assert_eq!(shared_knot_distance(&rail, &rational), None);
        assert_eq!(shared_knot_distance(&rational, &rail), None);
        // other knots, and a 2D curve
        let split = NlCurve::new(
            rail.cpts().to_vec(),
            3,
            vec![0.0, 0.0, 0.0, 0.0, 2.0, 2.0, 2.0, 2.0],
        )
        .unwrap();
        assert_eq!(shared_knot_distance(&rail, &split), None);
        let flat: Vec<CPoint> = rail
            .cpts()
            .iter()
            .map(|p| CPoint::new(p.x, p.y, NOZ, NOW))
            .collect();
        let flat = NlCurve::new(flat, 3, knots.to_vec()).unwrap();
        assert_eq!(shared_knot_distance(&flat, &flat), None);
    }

    fn square(z: f64) -> BSplineSurface {
        BSplineSurface::create_bilinear_surface(
            Point3::new(0.0, 0.0, z),
            Point3::new(10.0, 0.0, z),
            Point3::new(0.0, 10.0, z),
            Point3::new(10.0, 10.0, z),
        )
        .unwrap()
    }

    fn line() -> BSplineCurve {
        BSplineCurve::create_line_segment(3, Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0))
            .unwrap()
    }

    fn blend(
        k: &Kernel,
        order: u32,
        sides: [f64; 2],
        offsets: [f64; 2],
        bound: f64,
    ) -> Result<ProceduralBlend> {
        let s0 = Surface::from(square(0.0));
        let s1 = Surface::from(square(1.0));
        let (leader, seed0, seed1) = (line(), line(), line());
        let input = BlendDefinitionInput {
            supports: [&s0, &s1],
            sides,
            offsets,
            law: None,
            order,
            thumbweight: 0.0,
            leader: &leader,
            seeds: [&seed0, &seed1],
            bound,
            chamfer: None,
        };
        ProceduralBlend::create(k, &square(0.5), &input, |_, w| w < 1.0)
    }

    #[test]
    fn create_refuses_hostile_definitions() {
        let k = Kernel::default();
        assert!(blend(&k, 1, [1.0, -1.0], [2.0, 2.0], 1e-6).is_ok());
        assert!(blend(&k, 0, [1.0, 1.0], [2.0, 2.0], 1e-6).is_err());
        assert!(blend(&k, 5, [1.0, 1.0], [2.0, 2.0], 1e-6).is_err());
        assert!(blend(&k, 1, [1.0, 0.5], [2.0, 2.0], 1e-6).is_err());
        assert!(blend(&k, 1, [1.0, 1.0], [2.0, 3.0], 1e-6).is_err());
        assert!(blend(&k, 2, [1.0, 1.0], [2.0, 3.0], 1e-6).is_ok());
        assert!(blend(&k, 1, [1.0, 1.0], [f64::NAN, f64::NAN], 1e-6).is_err());
        assert!(blend(&k, 1, [1.0, 1.0], [2.0, 2.0], 0.0).is_err());
        assert!(blend(&k, 1, [1.0, 1.0], [2.0, 2.0], f64::INFINITY).is_err());
    }

    fn chord(
        k: &Kernel,
        order: u32,
        offsets: [f64; 2],
        chamfer: Option<ChamferDefinition>,
    ) -> Result<ProceduralBlend> {
        let s0 = Surface::from(square(0.0));
        let s1 = Surface::from(square(1.0));
        let (leader, seed0, seed1) = (line(), line(), line());
        let input = BlendDefinitionInput {
            supports: [&s0, &s1],
            sides: [1.0, 1.0],
            offsets,
            law: None,
            order,
            thumbweight: 0.0,
            leader: &leader,
            seeds: [&seed0, &seed1],
            bound: 1e-6,
            chamfer,
        };
        ProceduralBlend::create(k, &square(0.5), &input, |_, w| w < 1.0)
    }

    /// The chord (#2486) is a chamfer, its sizes those of its offsets; nothing else is.
    #[test]
    fn a_chord_is_a_chamfer_of_its_offsets() {
        let k = Kernel::default();
        let right = 0.5 * crate::math::PI;
        let c = ChamferDefinition::new(ChamferSize::Distances([1.0, 2.0]), right).ok();
        let pb = chord(&k, 0, [2.0, 1.0], c).unwrap();
        assert_eq!(pb.order(), 0);
        assert_eq!(pb.chamfer(), c.as_ref());
        // its sizes kept through a scale
        let mut scaled = pb.clone();
        scaled
            .transform_at_depth(
                &k,
                &Axis2Placement::default(),
                Some(Vec3::new(2.0, 2.0, 2.0)),
                0,
            )
            .unwrap();
        let sc = scaled.chamfer().copied();
        assert_eq!(sc.map(|c| c.size), Some(ChamferSize::Distances([2.0, 4.0])));
        assert!(sc.is_some_and(|c| c.holds(scaled.def.offsets)));
        // a chord without sizes, sizes off its offsets, a chamfer of another order
        assert!(chord(&k, 0, [2.0, 1.0], None).is_err());
        assert!(chord(&k, 0, [1.0, 2.0], c).is_err());
        assert!(chord(&k, 1, [2.0, 1.0], c).is_err());
        assert!(chord(&k, 2, [2.0, 1.0], c).is_err());
    }

    #[test]
    fn a_chamfer_with_a_zero_normal_offset_round_trips() {
        let k = Kernel::default();
        let wedge = 35_f64.to_radians();
        let (sin, cos) = det::sin_cos(wedge);
        // The second foot is the projection of the first onto the second support's
        // setback ray, so the centre is the first foot and its first offset is zero.
        let chamfer =
            ChamferDefinition::new(ChamferSize::Distances([0.5, 0.5 * cos]), wedge).unwrap();
        let offsets = chamfer.offsets().unwrap();
        assert_eq!(offsets[0], 0.0);
        assert!((offsets[1] - 0.5 * sin).abs() <= 1e-14);

        let blend = chord(&k, 0, offsets, Some(chamfer)).unwrap();
        let record = convert::to_record(&k, &blend).unwrap();
        assert_eq!(
            record.definition.radius,
            record::RadiusRecord::Constant { offsets }
        );
        let read = convert::from_record(&Kernel::default(), &record).unwrap();
        assert_eq!(read.chamfer(), Some(&chamfer));
        assert_eq!(read.definition().offsets, offsets);
    }

    #[test]
    fn a_stored_chamfer_distinguishes_centres_on_opposite_sides_of_a_support() {
        let k = Kernel::default();
        let wedge = 35_f64.to_radians();
        let exterior = ChamferDefinition::new(ChamferSize::Distances([0.5, 0.2]), wedge).unwrap();
        let signed = exterior.offsets().unwrap();
        let lengths = signed.map(f64::abs);
        let interior = ChamferDefinition::of_offsets(lengths, wedge).unwrap();
        assert!(signed[0] < 0.0 && signed[1] > 0.0);
        for (original, offsets, substitute) in
            [(exterior, signed, interior), (interior, lengths, exterior)]
        {
            let blend = chord(&k, 0, offsets, Some(original)).unwrap();
            let mut record = convert::to_record(&k, &blend).unwrap();
            assert_eq!(
                record.definition.radius,
                record::RadiusRecord::Constant { offsets }
            );
            let cold = Kernel::default();
            let read = convert::from_record(&cold, &record).unwrap();
            assert_eq!(read.chamfer(), Some(&original));
            assert_eq!(read.definition().offsets, offsets.map(f64::abs));
            record.definition.chamfer.as_mut().unwrap().size =
                ChamferSizeRecord::Distances(substitute.setbacks());
            assert!(convert::from_record(&Kernel::default(), &record).is_err());
        }
    }

    /// The database's chamfer codes: 0 to 3 read as before; a chamfer of setbacks (4, 6) is
    /// refused by name as not built yet (the ASCII and binary readers both decode through
    /// `chamfer_of_db`); the reserved 5 and an unknown code are refused.
    #[test]
    fn the_database_refuses_a_chamfer_of_setbacks() {
        let right = 0.5 * crate::math::PI;
        let c = chamfer_of_db(0, [1.0, 2.0, right]).unwrap();
        assert_eq!(c.size, ChamferSize::Distances([1.0, 2.0]));
        assert_eq!(chamfer_to_db(&c), (0, [1.0, 2.0, right]));
        for (code, sizes) in [(4, [1.0, 2.0, 0.0]), (6, [1.5, 0.0, 0.0])] {
            let r = chamfer_of_db(code, sizes);
            assert!(
                matches!(r, Err(SolidError::Unsupported { .. })),
                "{code}: {r:?}"
            );
        }
        for code in [5, 7, -1] {
            let r = chamfer_of_db(code, [1.0, 0.5, 0.0]);
            assert!(
                matches!(r, Err(SolidError::InvalidInput { .. })),
                "{code}: {r:?}"
            );
        }
    }

    #[test]
    fn the_database_preserves_which_chamfer_dimension_is_constant() {
        let wedge = 0.4 * crate::math::PI;
        let size = ChamferDefinition::new(ChamferSize::Distances([0.2; 2]), wedge).unwrap();
        let local = size.at_every_station().unwrap();
        for (c, tag) in [(size, 0), (local, 3)] {
            let (kind, sizes) = chamfer_to_db(&c);
            assert_eq!(kind, tag);
            assert_eq!(chamfer_of_db(kind, sizes).unwrap(), c);
        }
        assert_eq!(local.scaled(3.0).constant_setback(), Some(3.0 * 0.2));
        // two setbacks that differ are held at every station too (T-7073): code 7, kept
        let two = ChamferDefinition::new(ChamferSize::Distances([0.2, 0.3]), wedge)
            .unwrap()
            .at_every_station()
            .unwrap();
        assert_eq!(two.constant_setback(), None);
        assert_eq!(two.station_setbacks(), Some([0.2, 0.3]));
        let (kind, sizes) = chamfer_to_db(&two);
        assert_eq!((kind, sizes), (7, [0.2, 0.3, wedge]));
        assert_eq!(chamfer_of_db(kind, sizes).unwrap(), two);
        // a chord or a distance and an angle is not held station by station
        for size in [
            ChamferSize::Chord(0.2),
            ChamferSize::DistanceAngle {
                distance: 0.2,
                angle: 0.25 * crate::math::PI,
            },
        ] {
            assert!(ChamferDefinition::new(size, wedge)
                .unwrap()
                .at_every_station()
                .is_err());
        }
    }

    #[test]
    fn create_rechecks_the_size_of_a_stationwise_chamfer() {
        let k = Kernel::default();
        let wedge = 0.5 * crate::math::PI;
        let local = ChamferDefinition::new(ChamferSize::Distances([0.2; 2]), wedge)
            .unwrap()
            .at_every_station()
            .unwrap();
        let blend = chord(&k, 0, local.offsets().unwrap(), Some(local)).unwrap();
        // two setbacks that differ are a station-by-station chamfer too (T-7073): changed to
        // them, it is still one, and taken with their offsets (refused with the old ones)
        let mut two = *blend.chamfer().unwrap();
        two.size = ChamferSize::Distances([0.2, 0.3]);
        assert!(chord(&k, 0, two.offsets().unwrap(), Some(two)).is_ok());
        assert!(matches!(
            chord(&k, 0, local.offsets().unwrap(), Some(two)),
            Err(SolidError::InvalidInput { .. })
        ));
        for size in [
            ChamferSize::Chord(0.2),
            ChamferSize::DistanceAngle {
                distance: 0.2,
                angle: 0.25 * crate::math::PI,
            },
        ] {
            let ordinary = ChamferDefinition::new(size, wedge).unwrap();
            let offsets = ordinary.offsets().unwrap();
            assert!(chord(&k, 0, offsets, Some(ordinary)).is_ok());
            let mut changed = *blend.chamfer().unwrap();
            changed.size = size;
            assert!(matches!(
                chord(&k, 0, offsets, Some(changed)),
                Err(SolidError::InvalidInput { .. })
            ));
        }
    }

    #[test]
    fn supports_nest_at_most_three_deep() {
        let k = Kernel::default();
        let mut support = Surface::from(blend(&k, 1, [1.0, 1.0], [2.0, 2.0], 1e-6).unwrap());
        for depth in 2..=4 {
            let other = Surface::from(square(2.0));
            let (leader, seed0, seed1) = (line(), line(), line());
            let input = BlendDefinitionInput {
                supports: [&support, &other],
                sides: [1.0, 1.0],
                offsets: [1.0, 1.0],
                law: None,
                order: 1,
                thumbweight: 0.0,
                leader: &leader,
                seeds: [&seed0, &seed1],
                bound: 1e-6,
                chamfer: None,
            };
            let made = ProceduralBlend::create(&k, &square(0.5), &input, |_, w| w < 1.0);
            if depth <= 3 {
                let made = made.unwrap();
                assert_eq!(made.depth(), depth);
                support = Surface::from(made);
            } else {
                assert!(made.is_err());
            }
        }
    }

    #[test]
    fn the_map_follows_reverse_reparameterize_and_swap() {
        let k = Kernel::default();
        let mut b = blend(&k, 1, [1.0, 1.0], [2.0, 2.0], 1e-6).unwrap();
        // the net's domain is [0, 1]^2; (s, t) = (u, v)
        let at = Point2::new(0.25, 0.75);
        assert_eq!(b.definition_parameters(at), at);
        b.reverse(SurfParamType::U).unwrap();
        assert_eq!(b.definition_parameters(Point2::new(0.75, 0.75)), at);
        b.reparameterize(&Extent2d::from_points(
            Point2::new(0.0, 0.0),
            Point2::new(2.0, 4.0),
        ))
        .unwrap();
        assert_eq!(b.definition_parameters(Point2::new(1.5, 3.0)), at);
        b.toggle_swap_uv_bit();
        assert_eq!(b.definition_parameters(Point2::new(3.0, 1.5)), at);
    }

    #[test]
    fn net_scopes_nest() {
        let k = Kernel::default();
        assert!(!NetScope::is_active(&k));
        {
            let _outer = NetScope::new(&k);
            {
                let _inner = NetScope::new(&k);
                assert!(NetScope::is_active(&k));
            }
            assert!(NetScope::is_active(&k));
        }
        assert!(!NetScope::is_active(&k));
    }

    #[test]
    fn a_copy_takes_a_new_serial_and_a_split_keeps_the_map() {
        let k = Kernel::default();
        let b = blend(&k, 1, [1.0, 1.0], [2.0, 2.0], 1e-6).unwrap();
        let c = b.copy(&k);
        assert!(!Arc::ptr_eq(&b.def.identity, &c.def.identity));
        assert!(b.same_definition(&k, &c).unwrap());
        let (l, r) = b.split_at(&k, 0.5, SurfParamType::U).unwrap();
        assert_eq!(
            l.definition_parameters(Point2::new(0.25, 0.5)),
            Point2::new(0.25, 0.5)
        );
        assert_eq!(
            r.definition_parameters(Point2::new(0.75, 0.5)),
            Point2::new(0.75, 0.5)
        );
    }

    #[test]
    fn ssi_derivative_order_bitwise_equality() {
        let k = Kernel::default();
        let s0 = Surface::from(
            BSplineSurface::create_bilinear_surface(
                Point3::ZERO,
                Point3::new(0.0, 10.0, 0.0),
                Point3::new(0.0, 0.0, 10.0),
                Point3::new(0.0, 10.0, 10.0),
            )
            .unwrap(),
        );
        let s1 = Surface::from(
            BSplineSurface::create_bilinear_surface(
                Point3::ZERO,
                Point3::new(0.0, 0.0, 10.0),
                Point3::new(10.0, 0.0, 0.0),
                Point3::new(10.0, 0.0, 10.0),
            )
            .unwrap(),
        );
        let leader = BSplineCurve::create_line_segment(
            3,
            Point3::new(2.0, 2.0, 0.0),
            Point3::new(2.0, 2.0, 10.0),
        )
        .unwrap();
        let seed0 = BSplineCurve::create_line_segment(
            3,
            Point3::new(0.2, 0.0, 0.0),
            Point3::new(0.2, 1.0, 0.0),
        )
        .unwrap();
        let seed1 = BSplineCurve::create_line_segment(
            3,
            Point3::new(0.0, 0.2, 0.0),
            Point3::new(1.0, 0.2, 0.0),
        )
        .unwrap();
        let input = BlendDefinitionInput {
            supports: [&s0, &s1],
            sides: [1.0, 1.0],
            offsets: [2.0, 2.0],
            law: None,
            order: 1,
            thumbweight: 0.0,
            leader: &leader,
            seeds: [&seed0, &seed1],
            bound: 1e-6,
            chamfer: None,
        };
        let blend = ProceduralBlend::create(&k, &square(0.5), &input, |_, w| w < 1.0).unwrap();
        for u in [0.0, 0.25, 0.37, 0.75, 1.0] {
            for v in [0.0, 0.25, 0.61, 0.75, 1.0] {
                let uv = Point2::new(u, v);
                let flags = EvaluateFlags {
                    only_upper_half: true,
                    ..EvaluateFlags::default()
                };
                let a = blend.evaluate(&k, uv, 1, 1, flags).unwrap();
                let b = blend.evaluate(&k, uv, 2, 2, flags).unwrap();
                for (i, j) in [(0, 0), (1, 0), (0, 1)] {
                    let a = a[i][j];
                    let b = b[i][j];
                    assert_eq!(
                        [a.x.to_bits(), a.y.to_bits(), a.z.to_bits()],
                        [b.x.to_bits(), b.y.to_bits(), b.z.to_bits()],
                        "blend uv={uv:?}, entry=({i},{j})"
                    );
                }
            }
        }
    }

    #[test]
    fn inside_a_net_scope_it_evaluates_as_its_net() {
        let k = Kernel::default();
        let b = Surface::from(blend(&k, 1, [1.0, 1.0], [2.0, 2.0], 1e-6).unwrap());
        let uv = Point2::new(0.5, 0.5);
        // outside a scope the definition is solved: two parallel planes 1 apart hold no
        // ball of radius 2, so its station does not solve
        assert!(b.evaluate_point(&k, uv).is_err());
        let _scope = NetScope::new(&k);
        let p = b.evaluate_point(&k, uv).unwrap();
        assert!((p.z - 0.5).abs() < 1e-12);
    }

    /// #2510: a scope's tolerance decides. Two parallel planes 1 apart hold no ball of
    /// radius 2, so the definition's station does not solve: an evaluation that goes to S
    /// fails, one the net answers is the net's point. A request at or above the bound is
    /// the net's, one below it S's; the innermost scope decides and its end restores the
    /// one around it; an exact scope takes S inside any.
    #[test]
    fn the_scope_s_tolerance_against_the_bound_picks_the_net_or_s() {
        let k = Kernel::default();
        let bound = 1e-6;
        let b = Surface::from(blend(&k, 1, [1.0, 1.0], [2.0, 2.0], bound).unwrap());
        let uv = Point2::new(0.5, 0.5);
        let on_net = |k: &Kernel| b.evaluate_point(k, uv).is_ok();
        assert!(!on_net(&k), "outside every scope: S");
        k.blend_counts.set(BlendCounts::default());
        {
            let _at = NetScope::within(&k, bound);
            assert!(on_net(&k), "a request at the bound: the net");
            {
                let _below = NetScope::within(&k, 0.5 * bound);
                assert!(!on_net(&k), "a request below the bound: S");
                let _above = NetScope::within(&k, 2.0 * bound);
                assert!(on_net(&k), "the innermost decides");
            }
            assert!(on_net(&k), "an inner scope's end restores the outer");
            let _exact = NetScope::exact(&k);
            assert!(!on_net(&k), "exact: S");
        }
        assert!(!on_net(&k), "every scope ended: S");
        let c = k.blend_counts.get();
        assert_eq!((c.net_evaluations, c.evaluations), (3, 3));
        // a tolerance that is no positive number asks for S
        for t in [0.0, -1.0, f64::NAN] {
            let _s = NetScope::within(&k, t);
            assert!(!on_net(&k), "{t}");
        }
        // the kernel-changing form restores the scope around it
        let mut k = k;
        let inside = NetScope::within_mut(&mut k, bound, |k| {
            (NetScope::tolerance(k), b.evaluate_point(k, uv).is_ok())
        });
        assert_eq!(inside, (bound, true));
        assert_eq!(NetScope::tolerance(&k), 0.0);
        assert!(NetScope::with_net(&k, || on_net(&k)));
        assert!(!NetScope::with_tolerance(&k, 0.5 * bound, || on_net(&k)));
    }

    /// `TurnToNURBS`'s `new SmBSplineSurface(*pBSS)` slices a blend to its net (fork
    /// 0136260: type 15002, the net's point), and the offset surface's NURB of a blend
    /// base is the net's; before, a blend face was kept and an offset of one refused.
    #[test]
    fn turn_to_nurbs_takes_the_net() {
        let k = Kernel::default();
        let pb = blend(&k, 1, [1.0, -1.0], [2.0, 2.0], 1e-6).unwrap();
        let net = pb.net().clone();
        let s = Surface::from(pb);
        let got = crate::topology::brep::p3::with_nurb(&k, &s)
            .unwrap()
            .unwrap();
        assert!(matches!(got, std::borrow::Cow::Borrowed(_)));
        let uv = Point2::new(0.3, 0.4);
        assert_eq!(
            got.evaluate_point(uv).unwrap(),
            net.evaluate_point(uv).unwrap()
        );
    }

    #[test]
    fn certified_net_bound_rejects_uncertified_blend_and_covering_scope() {
        let k = Kernel::default();
        let mut pb = blend(&k, 1, [1.0, -1.0], [2.0, 2.0], 1e-6).unwrap();
        let bound = pb.bound();
        let certified_surf = Surface::from(pb.clone());
        assert_eq!(
            crate::heal::gap::certified_net_bound(&k, &certified_surf),
            Some(bound)
        );
        // When the active NetScope already answers from the net, return None so callers
        // do not re-enter NetScope redundantly.
        assert_eq!(
            NetScope::with_net(&k, || crate::heal::gap::certified_net_bound(
                &k,
                &certified_surf
            )),
            None
        );
        // An uncertified blend holds only an estimated bound and must fall through to exact S.
        pb.mark_uncertified();
        let uncertified_surf = Surface::from(pb);
        assert_eq!(
            crate::heal::gap::certified_net_bound(&k, &uncertified_surf),
            None
        );
    }

    #[test]
    fn the_crease_threshold_is_a_lower_bound_on_the_g1_sine() {
        let library = det::sin(crate::geom::tol::ANG_TOL_DEG * (std::f64::consts::PI / 180.0));
        let lower = sin_turn_lower();
        assert!(lower < library, "{lower} {library}");
        assert!(lower > library * (1.0 - 1e-10), "{lower} {library}");
    }

    /// The bound of the chord's normal turn before the rounding was counted, for two
    /// constant normals (`p == q`, so each distance was the normal's length).
    fn uncounted_sine(a: Vec3, b: Vec3) -> f64 {
        a.cross(b).length() / (a.length() * b.length())
    }

    #[test]
    fn a_knot_at_the_crease_threshold_is_listed() {
        // normals (0, 0, 1) before and (x, 0, 1) after: the largest x whose uncounted
        // bound was at most the library sine of the G1 angle skipped the split; the counted
        // bound must list it
        let library = det::sin(crate::geom::tol::ANG_TOL_DEG * (std::f64::consts::PI / 180.0));
        let a = Vec3::new(0.0, 0.0, 1.0);
        let mut x = det::tan(crate::geom::tol::ANG_TOL_DEG * (std::f64::consts::PI / 180.0));
        for _ in 0..200 {
            x = down(x);
        }
        let mut last = None;
        for _ in 0..400 {
            if uncounted_sine(a, Vec3::new(x, 0.0, 1.0)) <= library {
                last = Some(x);
            }
            x = up(x);
        }
        let x = last.unwrap();
        let b = Vec3::new(x, 0.0, 1.0);
        assert!(uncounted_sine(a, b) <= library);
        let counted = normal_turn_sine([a, a], 0.0, [b, b], 0.0).unwrap();
        assert!(counted > sin_turn_lower(), "{counted}");
        // and a clearly smooth knot (a quarter of the angle) is still skipped
        let smooth = Vec3::new(x * 0.25, 0.0, 1.0);
        let counted = normal_turn_sine([a, a], 0.0, [smooth, smooth], 0.0).unwrap();
        assert!(counted < sin_turn_lower(), "{counted}");
    }

    #[test]
    fn the_normals_rounding_radius_widens_the_bound() {
        let chord = Vec3::new(2.0, 0.0, 0.0);
        let (normals, e) = rounded_normals(chord, [Vec3::new(0.0, 3.0, 0.0); 2]);
        assert_eq!(normals, [Vec3::new(0.0, 0.0, 6.0); 2]);
        // 1.5 γ_4 L(C) L(V), rounded outward
        let want = 1.5 * crate::nurbs::math::gamma(4) * 6.0;
        assert!(e >= want && e < want * (1.0 + 1e-14), "{e} {want}");
        // a step shorter than TINY gives no radius
        let (_, e) = rounded_normals(chord, [Vec3::new(0.0, 1e-61, 0.0); 2]);
        assert_eq!(e, f64::INFINITY);
        // a smooth knot is skipped with a radius of rounding size, listed with one that
        // could turn the normals past the angle
        let a = Vec3::new(0.0, 0.0, 1.0);
        let b = Vec3::new(1e-3, 0.0, 1.0);
        let tight = normal_turn_sine([a, a], 1e-15, [b, b], 1e-15).unwrap();
        assert!(tight < sin_turn_lower(), "{tight}");
        let wide = normal_turn_sine([a, a], 1e-2, [b, b], 0.0).unwrap();
        assert!(wide > sin_turn_lower(), "{wide}");
    }

    #[test]
    fn the_segment_distance_bound_is_below_and_near_the_distance() {
        let sqrt2 = 2.0_f64.sqrt();
        for (p, q, d) in [
            // the foot inside, before p, past q; one point
            (Vec3::new(-1.0, 1.0, 0.0), Vec3::new(1.0, 1.0, 0.0), 1.0),
            (Vec3::new(1.0, 1.0, 0.0), Vec3::new(3.0, 1.0, 0.0), sqrt2),
            (Vec3::new(-3.0, 1.0, 0.0), Vec3::new(-1.0, 1.0, 0.0), sqrt2),
            (Vec3::new(0.0, 0.0, 2.0), Vec3::new(0.0, 0.0, 2.0), 2.0),
            // normals of one direction, lengths 1 and 2: the line passes the origin
            (Vec3::new(1.0, 0.0, 0.0), Vec3::new(2.0, 0.0, 0.0), 1.0),
            // nearly equal: the triangle inequality holds it up
            (Vec3::new(0.0, 0.0, 1.0), Vec3::new(1e-17, 0.0, 1.0), 1.0),
        ] {
            let low = segment_distance_lower(p, q);
            assert!(low <= d && low > d * (1.0 - 1e-14), "{p:?} {q:?} {low} {d}");
        }
    }

    /// How high the second rail of [`creased_chord`] runs up to its crease, and on from it where
    /// the crease is taken out.
    fn rise(s: f64) -> f64 {
        0.01 * s * s + 0.001 * s * s * s
    }

    /// A chamfer's net on three stations, 0, 2 and 2.001, cubic along its rails: the points
    /// `(s, t, t * rise(s))` up to the second station, where the second rail turns by 0.05 (#39433).
    /// `reversed` runs it the other way, its short span first.
    fn creased_chord(k: &Kernel, reversed: bool) -> ProceduralBlend {
        use crate::nurbs::math::{CPoint, NOW};
        use crate::nurbs::srf_basic::Surface as NlSurface;
        let (at, end) = (2.0, 2.001);
        let slope = |s: f64| 0.02 * s + 0.003 * s * s;
        let mut rows: Vec<Vec<CPoint>> = (0..7_i32)
            .map(|i| {
                // the cubic Hermite rows of each span: its ends, and a third of its length in
                // from each along the rail there
                let (first, last) = (at / 3.0, (end - at) / 3.0);
                let (s, height) = match i {
                    0 => (0.0, 0.0),
                    1 => (first, 0.0),
                    2 => (at - first, rise(at) - slope(at) * first),
                    _ => {
                        let on = last * f64::from(i - 3);
                        (at + on, rise(at) + (slope(at) - 0.05) * on)
                    }
                };
                [0.0, 1.0]
                    .map(|side| CPoint::new(s, side, side * height, NOW))
                    .to_vec()
            })
            .collect();
        let mut knots = vec![0.0, 0.0, 0.0, 0.0, at, at, at, end, end, end, end];
        if reversed {
            rows.reverse();
            knots.reverse();
            for t in &mut knots {
                *t = end - *t;
            }
        }
        let net = NlSurface::new(rows, 3, 1, knots, vec![0.0, 0.0, 1.0, 1.0]).unwrap();
        let sizes = ChamferSize::Distances([1.0, 1.0]);
        let sizes = ChamferDefinition::new(sizes, std::f64::consts::FRAC_PI_2).unwrap();
        let mut blend = chord(k, 0, sizes.offsets().unwrap(), Some(sizes)).unwrap();
        blend.net = BSplineSurface::from_gw_nurb(&net);
        blend
    }

    /// #39433: a chamfer that turns at a station 0.001 before its end, from either end, is carried
    /// straight on: every point past the crease is on the cubic before it, none before it moves,
    /// and the bound grows by what the end moved, 0.05 x 0.001 less what the cubic bends there. Not
    /// where that passes what is allowed, nor from a knot that is no crease next to an end.
    #[test]
    fn a_chamfer_is_carried_past_a_crease_just_before_its_end() {
        let k = Kernel::default();
        for reversed in [false, true] {
            let blend = creased_chord(&k, reversed);
            let (creases, _) = blend.chord_creases().unwrap();
            let &[crease] = creases.as_slice() else {
                panic!("{creases:?}");
            };
            let place = |s: f64| if reversed { 2.001 - s } else { s };
            assert!((crease - place(2.0)).abs() < 1e-15, "{crease}");
            let carry = |knot: f64, toward_end: bool, within: f64| {
                blend
                    .carried_past_crease(&k, SurfParamType::U, knot, toward_end, within)
                    .unwrap()
            };
            let carried = carry(crease, !reversed, 1e-4).unwrap();
            assert_eq!(carried.chord_creases().unwrap().0, Vec::<f64>::new());
            for s in [0.0, 0.7, 1.9, 2.0, 2.0003, 2.0009, 2.001] {
                for t in [0.0, 0.4, 1.0] {
                    let p = carried
                        .net()
                        .evaluate_point(Point2::new(place(s), t))
                        .unwrap();
                    let want = Point3::new(s, t, t * rise(s));
                    assert!(p.distance(want) < 1e-12, "{s} {t}: {p:?} for {want:?}");
                }
            }
            let grown = carried.bound() - blend.bound();
            assert!((grown - 5e-5).abs() < 1e-7, "{grown}");
            assert!(
                carry(crease, !reversed, 4e-5).is_none(),
                "past what is allowed"
            );
            assert!(
                carry(crease, reversed, 1e-4).is_none(),
                "the long span from the short one"
            );
            assert!(
                carry(place(1.0), !reversed, 1e-4).is_none(),
                "no knot there"
            );
        }
    }

    /// A round's net bent at a station, its rails turning there: degree 1 along the rails,
    /// so each interior knot is a C0 station. The knot is listed where the rails turn by
    /// more than the check's [`crate::geom::tol::ANG_TOL_DEG`] (the 1.6 degrees of the arch
    /// running into its leaning sides), and not where they run straight on or turn by less.
    #[test]
    fn a_round_is_split_where_its_rails_turn_past_the_checks_angle() {
        use crate::nurbs::crv_basic::Curve as NlCurve;
        use crate::nurbs::math::{CPoint, NOW};
        let k = Kernel::default();
        let net = |degrees: f64| {
            let (s, c) = det::sin_cos(degrees.to_radians());
            let rail = NlCurve::new(
                vec![
                    CPoint::new(0.0, 0.0, 0.0, NOW),
                    CPoint::new(5.0, 0.0, 0.0, NOW),
                    CPoint::new(5.0 + 5.0 * c, 5.0 * s, 0.0, NOW),
                ],
                1,
                vec![0.0, 0.0, 0.5, 1.0, 1.0],
            )
            .unwrap();
            let mut rail = BSplineCurve::from_gw_nurb(3, &rail);
            BSplineSurface::create_linear_sweep(&mut rail, Vec3::new(0.0, 0.0, 1.0)).unwrap()
        };
        let creases = |degrees: f64| {
            let s0 = Surface::from(square(0.0));
            let s1 = Surface::from(square(1.0));
            let (leader, seed0, seed1) = (line(), line(), line());
            let input = BlendDefinitionInput {
                supports: [&s0, &s1],
                sides: [1.0, 1.0],
                offsets: [2.0, 2.0],
                law: None,
                order: 1,
                thumbweight: 0.0,
                leader: &leader,
                seeds: [&seed0, &seed1],
                bound: 1e-6,
                chamfer: None,
            };
            let pb = ProceduralBlend::create(&k, &net(degrees), &input, |_, w| w < 1.0).unwrap();
            let (u, v) = pb.rail_creases().unwrap();
            u.into_iter().chain(v).collect::<Vec<f64>>()
        };
        assert_eq!(creases(1.6), [0.5]);
        assert_eq!(creases(-1.6), [0.5]);
        assert_eq!(creases(20.0), [0.5]);
        assert_eq!(creases(0.0), Vec::<f64>::new());
        assert_eq!(creases(0.1), Vec::<f64>::new());
    }
}
