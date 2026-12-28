//! The G^n section generator: the blend surface of the order-n section between the rails,
//! on stations at the knots of the rails and the centre line (and where a foot crosses a
//! face's knot line), certified span by span, and the section's order of contact with a
//! face at a rail.
//!
//! Fork: `SmGnSectionFSG` (`SM_GN_MAX_ORDER`, `SM_GN_DEFAULT_THUMBWEIGHT`, the constructor,
//! `IsValid`, `CreateSurface`, `CreateSurfaceFromCurves`, `Build`, `ContactOrderAt`,
//! `GetOrder`, `GetThumbweight`, `GetCertifiedBound`, `GetCertifiedSpans`) in
//! `source/SMLib/inc/SmFilletSolver.h` and `source/SMLib/src/SmFilletSection.cpp`
//! (tangency-labs/smlib@11ea2d9; the equal area thumbweight resolved at every station
//! 7102bc5, any thumbweight below 1 b9d6a72; a ball whose radius varies, `SmGnLawRound`
//! = [`GnLawRound`], 0d43b4c); see [`super`] for the table.
//!
//! Deviations (0d43b4c): the law round's leader is the edge's curve as a B-spline curve;
//! a line edge's is its NURB, where the fork's copy of an `SmLine` evaluates by the
//! line's own `Evaluate` (a rounding-level difference, not compared). `std::sort` of
//! the solver's stations by t is the stable `sort_by` with `<`'s order (they differ only
//! for equal t). A certificate halves at most [`GN_HALVINGS_PER_SPAN`] spans per first
//! span plus [`GN_HALVING_BUDGET`] and is refused past it (the fork stops only past 4096
//! stations). A traced round's rails and uv curves hold a station's knot twice where they are
//! C1 there ([`c1_at`], #30754), the net's rows the same curves to rounding; the fork's
//! `sm_HermiteKnots` holds every inner one three times, as the net and the seeds still do.

use super::certificate::{
    arc_rows, gn_certify_span_reusing, law_series, CertifiedLevel, GnLaw, GnVarying, NurbsCurve,
    SpanReuse, SPAN_MAX_LEVEL,
};
use super::definition_box::{definition_enclosable, gn_def_face_of, GnDefs};
use super::form::{
    c1_at, gn_form, gn_form_normalized, hermite_knots, hermite_knots_held, hermite_points_sided,
    without_double,
};
use super::series::{Ser, Trunc, VSer, STORE_E};
use super::shared_profile::SharedProfile;
use super::station::{
    feet_on_knots, gn_solve_station_with, knot_line_turns, may_kink, smax, surface_partials, vec3,
    GnStation, Nurbs, StationOptions,
};
use super::tay::{
    acos_clamped, gn_area_at, gn_area_series_at, gn_half_angle, gn_invert, gn_target, gn_wedge_cos,
    GnAreaCells, Ring, Tay,
};
use crate::error::blend::{BlendFailure, SectionDegeneracy, SectionInput, SectionLimit};
use crate::error::{Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::tol::ZONE_TOL_3D;
use crate::intersect::surface_intersector::p1::TsectPnt;
use crate::kernel::{Counted, Kernel, PointSpan};
use crate::math::det;
use crate::math::{Point2, Point3, Vec2, Vec3, BIG_DOUBLE, PI};
use crate::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};
use crate::nurbs::b_spline_surface::p1::CanonicalSurfaceData;
use crate::nurbs::b_spline_surface::{BSplineSurface, BSplineSurfaceForm};
use crate::nurbs::knots::Side;
use crate::surface::offset_surface::OffsetSurface;
use crate::surface::procedural_blend::chamfer::{ChamferDefinition, StationSize};
use crate::surface::procedural_blend::{
    count_area_root, BlendCounts, BlendDefinitionInput, ProceduralBlend,
};
use crate::surface::surface::{Surface, SurfaceKind};
use core::sync::atomic::{AtomicU32, Ordering};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;

/// How many halvings in a row of a span may leave its proved bound no better than half its
/// parent's proved bound before the certificate stops (#16768). Only halvings between two
/// finite bounds count; a span still unproved (its feet's enclosure failing on every piece)
/// is left to the cap of 4096 stations, since how many halvings Krawczyk's proof needs
/// depends on how far its contraction starts from one, which no order bounds. Derived from
/// the order of the bound on a smooth span of length h: it is the Hermite remainder
/// `h^4 / 384` times the jets' fourth s-derivative bounded over the span's pieces
/// (`gn_certify_span`), order 4 in h. A halving divides `h^4` by 2^4 = 16, and the half
/// starts from its parent's pieces, whose bounds hold over it, so its fourth-derivative
/// bound is no larger: a proved smooth span's bound falls about 16-fold with each halving.
/// The test asks only 2-fold (order 1), the slack being the row terms taken again about the
/// half's own first station. Four halvings in a row that each fall short of order 1 have
/// together gained less than 2^4 = 16, what one halving of the order-4 bound gains: the
/// bound is then not following its order, so the section is degenerate there (an offset
/// nearly collapsing to a curve, as where a ball's radius is close to a face's own radius
/// of curvature), and halving further only multiplies the work, the stations doubling
/// each round to the cap.
const MAX_STALLED_HALVINGS: u32 = 4;
const OP: &str = "blend::fillet_section::GnSectionFsg";
const OP_BUILD: &str = "blend::fillet_section::GnSectionFsg::build";
const OP_CERTIFY: &str = "blend::fillet_section::GnSectionFsg::certify";

/// The work one G^n section certificate may do past its first spans: at most
/// [`GN_HALVINGS_PER_SPAN`] halvings per first span plus this many (a halving: a span over its
/// target split at its middle, a station solved there and its two halves certified again).
/// The first spans (one per pair of the solver's stations and knot-line crossings) cost one
/// certification each and are never refused, so the budget grows with the rails. A round
/// whose halvings would take the certificate past the budget is refused before it starts, as
/// not certified within its tolerance ([`crate::error::blend::BlendFailure::NotCertified`]);
/// no size is named. Not upstream (the fork stops only past 4096 stations, which stays, typed
/// the same).
///
/// Measured basis (2026-11-13, every solidcore workspace test and kernel rig case: 579
/// certificates, 576 certified; the goldens reach no G^n certificate): halvings at most 152
/// on at most 113 first spans, and at most 20 past three per first span. The tightest
/// certificates against the budget take 98 halvings on 28 first spans (a budget of 212, 2.16
/// times), a hole's top rim 139 on 61 (311, 2.24 times) and the boss-root section 152 on 75
/// (353, 2.32 times). Scaled with the tolerance held, the solver places more first spans,
/// and the last two take 96 to 211 halvings against budgets of 503 to 857 (4.1 to 5.2 times).
/// The round that motivated it, a 2.99 round whose ball's offset tube is 0.01 across (fuzz
/// body `b27`), needed 1,271 halvings without a budget (about 450 s, measured 2026-11-11), and
/// the budget refused it (123 halvings at 165 stations, end to end). That was before the
/// certificate kept the offset's cancellation near a focal distance (#16652): its enclosures
/// are now tight enough that the round certifies within its budget and builds, and no real
/// round is known to be refused. The boss plate's 0.99 round along a 1 mm arc round (a ball
/// just under the round's tube, the case the stall stop above was added for; measured
/// 2026-11-15, release build) is not refused either: its two certificates take 23 halvings
/// of 209 and 19 of 188, and it builds the same body, to every printed digit, with the budget
/// lifted. The longest measured round, a curvature-continuous fillet along a car body's 6.4 m
/// shoulder (`solidcore-ops/tests/fillet_sheets_long_run.rs`, measured 2026-12-09 with the
/// budget lifted), certifies after 928 halvings on 130 first spans, 7.1 per first span, in six
/// rounds, and builds (G2 with both sheets). Under two levels per first span its budget was
/// 518 and it was refused at 301 halvings; four levels give it 2,078 (2.24 times). A budget
/// predicted from each span's own bound (a halving
/// divides a proved span's bound by 16, the Hermite remainder's `h^4`) was tried before #16652
/// and did not refuse that round: once proved, its spans converge at that rate, so the
/// prediction allowed its whole cost. Counted, not timed: the kernel has no clock, and a count
/// is deterministic.
pub const GN_HALVING_BUDGET: usize = 128;

/// The halvings a G^n section certificate may make per first span, beyond
/// [`GN_HALVING_BUDGET`]: fifteen, four full levels of halving (1 + 2 + 4 + 8: a span halved,
/// then its halves, its quarters and its eighths), so a long round that needs four levels on
/// every first span builds on the per-span part alone, however many first spans it has. Four,
/// not two: the 6.4 m shoulder round (see [`GN_HALVING_BUDGET`]) needs 7.1 halvings per first
/// span, more than the 3 of two levels; with three levels (7) it would fit only through the
/// fixed part, by 1.12 times. Each level divides a proved span's bound by 16 or more in the
/// typical case (the Hermite remainder's `h^4`), so four levels cover a first span up to
/// 16^4 = 65,536 times over its target.
pub const GN_HALVINGS_PER_SPAN: usize = 15;

/// The spans the halving rounds of a radius law's certificate leave unproved (without a finite
/// bound: the feet's enclosure failing on every piece), round by round. Not upstream.
///
/// Where the enclosure holds once a span is short enough, each round leaves fewer. At a place it
/// never holds, near a knife edge, the unproved spans around it are halved for minutes until the
/// budget stops them, so the proof is given up once the rounds show it is not closing in
/// ([`Self::stuck_after`]). How many the first round leaves says nothing: on 123 variable rounds
/// on rims, half bores and knife edges (2026-12-23) it was up to 64 for the proofs that close,
/// and from 5 for those that do not. Counted, not timed, so the same on every machine.
#[derive(Default)]
struct UnprovedRounds(Vec<usize>);

impl UnprovedRounds {
    /// So few unproved spans are left to their halvings: each costs little beside the round.
    const FEW: usize = 8;

    /// Takes a round that left `now` spans unproved: whether the proof is given up. It is where
    /// - two rounds in a row proved fewer than a quarter of the halves of the spans the round
    ///   before left (over 1.5 times as many unproved), or
    /// - three rounds of halving left no fewer spans unproved than there were.
    ///
    /// Of the proofs that close, none measured had two such rounds, and all left fewer three
    /// rounds on.
    fn stuck_after(&mut self, now: usize) -> bool {
        self.0.push(now);
        let ago = |n: usize| self.0.iter().rev().nth(n).copied();
        let grew = |n: usize| {
            ago(n)
                .zip(ago(n + 1))
                .is_some_and(|(after, before)| after > Self::FEW && 2 * after > 3 * before)
        };
        now > Self::FEW && ((grew(0) && grew(1)) || ago(3).is_some_and(|before| now >= before))
    }
}

/// When a chamfer's spans its direct proof leaves open take the certificate's levels too
/// ([`SpanReuse::levels_too`]), judged between two rounds of halving. Not upstream.
///
/// A level encloses up to 127 pieces of a span, each at the cost of several direct proofs, and
/// closes on spans about as short as the direct proof does. So a span is halved on while that closes
/// in: where a chamfer runs on past its edge to where its walls run together, it takes a few halvings
/// more than elsewhere. The levels are for a proof that does not close in: the centre line of a
/// chamfer nearly as wide as its rim is hardly longer than its accuracy (0.01 mm in radius for 9.99
/// on 10), and the wall's offset moves a thousandth as fast there as the wall, so the direct proof
/// would need more spans than the budget; the levels keep that cancellation.
#[derive(Default)]
struct LevelsToo {
    /// The spans the round before left unproved.
    before: usize,
    /// Whether the direct proof was seen not to close in: the levels are taken from there on.
    stuck: bool,
}

impl LevelsToo {
    /// The halvings before the levels are thought of.
    const WAIT: u32 = 3;
    /// The halvings after which the few spans still open take the levels once: 256 times shorter
    /// than they were, they are at a place no halving proves, if the levels do not.
    const ONCE_AT: u32 = 8;
    /// The halvings it takes to bring one span, no part of which is proved on the way, down to the
    /// pieces its finest level looked at: 1 + 2 + 4 + 8 + 16 + 32.
    const TO_ITS_PIECES: usize = (1 << SPAN_MAX_LEVEL) - 1;

    /// Whether a round that takes the levels, `unproved` spans into it unproved so far, gives the
    /// proof up, with `left` halvings of the budget left before the round. The levels do not close
    /// in either: over three quarters of the halves of the spans the round before left are
    /// unproved, though each was looked at in pieces 64 times shorter, and the budget ends before
    /// halving comes down to those pieces. It is the budget's refusal, only sooner.
    ///
    /// Where a chamfer of two different setbacks runs on past its edge, its walls come close to
    /// running together without doing so, and its centre line turns back: no contact turns back
    /// there, so nothing else stops the proof, and it spent its whole budget (8,723 certificates,
    /// 87,622 enclosures, 20 s on a loft's long edge).
    fn given_up(&self, unproved: usize, left: usize) -> bool {
        self.stuck
            && unproved > UnprovedRounds::FEW
            && unproved > self.before.saturating_add(self.before / 2)
            && unproved.saturating_mul(Self::TO_ITS_PIECES) > left
    }

    /// After `rounds` rounds of halving, the last of which left `unproved` spans unproved, with
    /// `halvings` of the `budget` spent: whether the next round takes the levels too.
    fn after(&mut self, rounds: u32, unproved: usize, halvings: usize, budget: usize) -> bool {
        let grew = unproved > UnprovedRounds::FEW
            && unproved > self.before.saturating_add(self.before / 2);
        self.before = unproved;
        self.stuck |= rounds >= Self::WAIT && (grew || halvings > budget / 2);
        self.stuck || rounds == Self::ONCE_AT
    }
}

/// The finest level a short proof ([`GnSectionFsg::proving_shortly`]) cuts a span to: 2^2 = 4
/// pieces, not the certificate's own 64 ([`super::certificate::SPAN_MAX_LEVEL`]). A span four
/// pieces do not prove is halved, and its halves start from those pieces. Measured with
/// 8,000 pieces a proof and [`GN_SHORT_WAIT`] on 503 variable rounds on knife edges, half bores
/// and rims (#32976, 2026-12-23): a sixth of level 6's time on the refused ones, and every round
/// level 6 builds, to the same volumes, but one that took it three minutes. Level 0 lost two more.
pub const GN_SHORT_FINEST: u32 = 2;

/// The pieces the short proofs ([`GnSectionFsg::proving_shortly`]) of one fillet enclose before
/// they are given up, all its edges and tries together ([`crate::blend::fillet_law::ProofWork`]).
/// The three-edge chain #32976 reports needs 2,262, its hardest single edge 1,870. Of the 165
/// rounds in a set of 688 that build since #32976 and were refused before (2026-12-23), 2,000 and
/// 3,000 both lose the same one, a knife edge asked for with and without its proof. It counts the
/// proofs' work, not their spans: a long rim starts from many spans, each proved at once, and is no
/// harder for it. Counted, not timed, so the same on every machine.
pub const GN_SHORT_PIECES: usize = 2500;

/// The first rounds of a short proof ([`GnSectionFsg::proving_shortly`]) that [`UnprovedRounds`]
/// does not judge. Its pieces start 16 times longer than the certificate's own, on which that rule
/// was measured, so its first rounds may leave more spans unproved and still close in: 0.2 to
/// 0.05 mm on the knife edge of crossing R = 18 cylinders builds with one round's wait and is
/// refused with none. Two, one to spare.
const GN_SHORT_WAIT: u32 = 2;

/// The fork's stop: a certificate past this many stations is refused
/// ([`crate::error::blend::BlendFailure::NotCertified`]), whatever its halvings.
const GN_MAX_STATIONS: usize = 4096;

/// `SM_GN_MAX_ORDER`: the highest order of a G^n section.
pub const GN_MAX_ORDER: usize = 4;
/// `SM_GN_THUMBWEIGHT_EQUAL_AREA` (the fork's 6148773 = d01d7b0's 1947a45; 2, outside the
/// thumbweights below 1, since b9d6a72): a value outside the thumbweights' range that a
/// generator resolves at every station, from that station's wedge, to the w at which its
/// section, on the same rails, takes off the area the ball's circle does
/// ([`GnSectionFsg::equal_area_thumbweight`]; 7102bc5): w varies along the blend.
pub const GN_THUMBWEIGHT_EQUAL_AREA: f64 = 2.0;
/// `SM_GN_DEFAULT_THUMBWEIGHT`: the equal area one, [`GN_THUMBWEIGHT_EQUAL_AREA`] (0, the
/// section with no thumbweight, before 6148773).
pub const GN_DEFAULT_THUMBWEIGHT: f64 = GN_THUMBWEIGHT_EQUAL_AREA;

/// `SmGnSectionFSG`: a blend's cross-section of contact order n with its faces along the
/// rails, `n = 2..=GN_MAX_ORDER`, with thumbweight w. It needs a ball of one radius
/// (constant offsets).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GnSectionFsg {
    /// `m_lOrder`: n.
    pub order: usize,
    /// `m_dThumbweight`: w, `w < 1`, or [`GN_THUMBWEIGHT_EQUAL_AREA`] (resolved per
    /// station, not here).
    pub thumbweight: f64,
    /// `m_dCertifiedBound`: the last surface built: its certified distance from the blend
    /// (-1: none yet).
    pub certified_bound: f64,
    /// `m_lCertifiedSpans`: and its number of spans along the rails.
    pub certified_spans: usize,
    /// The span certifications its certificate made (`sm_GnCertifySpan` calls, the
    /// halves' included). Not upstream.
    pub certifications: usize,
    /// The spans its certificate halved: the work counted against its budget
    /// ([`GN_HALVING_BUDGET`]). Not upstream.
    pub halvings: usize,
    /// The certificate's budget of halvings beyond [`GN_HALVINGS_PER_SPAN`] per first span:
    /// [`GN_HALVING_BUDGET`] (lowered only by this module's tests).
    halving_budget: usize,
    /// The pieces its certificate enclosed, refused or not ([`SpanReuse::pieces`]). Not upstream.
    pub pieces: usize,
    /// The pieces enclosed at most, where the proof is a short one ([`Self::proving_shortly`]).
    /// Not upstream.
    short: Option<usize>,
    /// `m_sArcs` (3aae1c4): order 1, how the ball's circles are built.
    pub arcs: ArcSection,
}

/// `SmArcSection` (the fork's 3aae1c4): how the order-1 section, the ball's circle, is
/// built: with circular arcs as far as the rails allow (`approximate_arcs`, within
/// `tol_percent_radius` of the radius) or exactly; mirrored about the rails' chord; or the
/// larger arc (`complement`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArcSection {
    /// `bApproximateArcs`.
    pub approximate_arcs: bool,
    /// `dTolPercentRadius`.
    pub tol_percent_radius: f64,
    /// `bMirror`.
    pub mirror: bool,
    /// `bComplement`.
    pub complement: bool,
}

impl Default for ArcSection {
    /// `SmArcSection()`: `TRUE, 0.05, FALSE, FALSE`.
    fn default() -> Self {
        Self {
            approximate_arcs: true,
            tol_percent_radius: 0.05,
            mirror: false,
            complement: false,
        }
    }
}

impl ArcSection {
    /// The ball's exact circle: not approximated, mirrored or the larger arc, the order-1
    /// section `Build` takes (cc08236).
    #[must_use]
    pub const fn is_exact_circle(&self) -> bool {
        !self.approximate_arcs && !self.mirror && !self.complement
    }
}

/// The faces' surfaces under a generator's rails and their uv curves.
#[derive(Clone, Copy, Debug)]
pub struct GnFaces<'a> {
    /// The faces' surfaces (`pSurf1`, `pSurf2`).
    pub surfaces: [&'a Surface; 2],
    /// The rails' uv curves on them (`pUV1`, `pUV2`).
    pub uv: [&'a BSplineCurve; 2],
}

/// `SmGnLawRound` (0d43b4c): a round whose ball's radius varies, as the variable radius
/// solver rolls it: the ball's centre in the plane square to `leader` (the edge's curve)
/// at t, at the distance `law(t)` (its x) from both faces; `points` the solver's stations
/// (their t in `user_doubles[0]`, their feet in `curve_parameter` on the uv curves), which
/// seed `Build`'s.
#[derive(Clone, Copy, Debug)]
pub struct GnLawRound<'a> {
    /// `pLeader`.
    pub leader: &'a BSplineCurve,
    /// `pLaw`.
    pub law: &'a BSplineCurve,
    /// `pPoints`.
    pub points: &'a [TsectPnt],
    /// Not the fork's (#430): the t the round runs over, within the points' (`None`: the
    /// points', as the fork's); the points about its ends seed its end stations there.
    pub range: Option<Extent1d>,
}

/// What `Build` makes: the surface, and with a law and `bReplaceRails` the centre line it
/// sets (the balls' centres at the stations, over t; 0d43b4c).
type Built = (Surface, Option<BSplineCurve>);

/// Not the fork's: the face a ball rolls on, for a section by its definition (the round's
/// circle, [`crate::blend::fillet_standard_solver::p2`], and a section of any order, the
/// curvature-continuous round's): the surface the trace rolled the ball on. Past its domain
/// the offset of a B-spline, surface of revolution or surface of extrusion is evaluated on
/// its extended base (`m_pExtendedSurface`: the base's tangent extension, or a surface of
/// revolution of a circle's arc carried on as its circle), while the base itself continues
/// otherwise (a B-spline's end spans carried on, a revolved generator's extrapolation). A
/// section whose rails run on past the face (an edge's round run on past the edge's ends,
/// or out to an End round a tube) had no foot on the plain base there: its first station
/// missed the rails (by more than 1 on a twisted wall; by 93 at the open end of a long
/// shoulder between two lofted sheets, where the curvature-continuous round was refused).
/// So where the offset holds an extension (the one it holds now, pending or stored, which
/// contains every point the trace evaluated), the section rolls on it. A plane, cylinder,
/// cone, sphere or torus continues as itself and keeps its analytic kind, and a blend by its
/// definition keeps its definition.
pub fn rolled_on(offset: &OffsetSurface) -> Cow<'_, Surface> {
    let base = offset.base_surface();
    let extends = matches!(
        base.kind(),
        SurfaceKind::BSpline(_)
            | SurfaceKind::SurfOfRevolution(_)
            | SurfaceKind::SurfOfExtrusion(_)
    );
    let extended = if extends {
        offset.with_extended_base_surface(|e| e.map(Surface::clone_keeping_owner))
    } else {
        None
    };
    extended.map_or(Cow::Borrowed(base), Cow::Owned)
}

/// The face `s` stands for: under an offset surface, the surface its ball rolls on
/// ([`rolled_on`]); any other surface, itself.
fn face_of(s: &Surface) -> Cow<'_, Surface> {
    match s.kind() {
        SurfaceKind::OffsetSurface(o) => rolled_on(o),
        _ => Cow::Borrowed(s),
    }
}

/// `sm_GnSolveStation(apFace, rLeader, s, seed, adR, adSide, sTr, tol, rStation, pR,
/// n, pSides, NULL, NULL, bBefore)` as `Build` calls it since 3bc54a4: the section's jets
/// of order n and up are the face curves' normal parts (`pR`: a radius law's series,
/// 0d43b4c).
#[allow(clippy::too_many_arguments)]
fn solve_top(
    k: &Kernel,
    faces: [&Surface; 2],
    center: &BSplineCurve,
    s: f64,
    seed: [f64; 4],
    r: [f64; 2],
    side: [f64; 2],
    tr: Trunc,
    tol: f64,
    n: usize,
    sides: Option<[i32; 4]>,
    before: bool,
    law: Option<&GnLaw<'_>>,
) -> Result<GnStation> {
    let series = law_series(law, s, tr.s(), before)?;
    let opts = StationOptions {
        law: series.as_ref(),
        rule: law.and_then(GnLaw::rule),
        top: n,
        sides,
        pin: None,
        before,
    };
    gn_solve_station_with(k, faces, center, s, seed, r, side, tr, tol, opts)
        .0
        .map(|(st, _)| st)
}

/// The radius, or how the station closes, as the point solve and the enclosure of the same
/// station take it.
pub(crate) fn section_law(
    curve: Option<&BSplineCurve>,
    chamfer: Option<ChamferDefinition>,
    shared: Option<SharedProfile>,
) -> Result<Option<GnLaw<'_>>> {
    match curve {
        Some(curve) => Ok(Some(GnLaw::of(curve)?)),
        None => Ok(chamfer
            .and_then(ChamferDefinition::station_size)
            .map(GnLaw::from)
            .or_else(|| shared.map(GnLaw::SharedProfile))),
    }
}

/// `GetNaturalInterval` as `(min, max)`.
fn interval(c: &BSplineCurve) -> (f64, f64) {
    let i = c.natural_interval();
    (i.min(), i.max())
}

/// `EvaluateNormal(uv, TRUE, TRUE, sN)` then `Unitize` (both `SER`).
fn unit_normal(k: &Kernel, s: &Surface, uv: Point2) -> Result<Vec3> {
    s.evaluate_normal(k, uv, Side::Left, Side::Left)?.unitize()
}

/// A station's foot on face f at sigma^i eps^e.
fn foot(st: &GnStation, f: usize, i: usize, e: usize) -> Vec3 {
    let [a, b] = &st.f;
    let fs = if f == 0 { a } else { b };
    let [x, y, z] = &fs.a;
    Vec3::new(x.at(i, e), y.at(i, e), z.at(i, e))
}

/// [`foot`] as the span ending at the station takes it (`sm_InF`, 3bc54a4).
fn foot_in(st: &GnStation, f: usize, i: usize, e: usize) -> Vec3 {
    st.in_f(f)
        .map_or(Vec3::new(f64::NAN, f64::NAN, f64::NAN), |fs| {
            let [x, y, z] = &fs.a;
            Vec3::new(x.at(i, e), y.at(i, e), z.at(i, e))
        })
}

/// [`param`] as the span ending at the station takes it (`sm_InX`, 3bc54a4).
pub(crate) fn param_in(st: &GnStation, q: usize, i: usize, e: usize) -> f64 {
    st.in_x(q).map_or(f64::NAN, |x| x.at(i, e))
}

/// Coordinate q (x, y, z) of a vector.
fn vec3_at(v: Vec3, q: usize) -> f64 {
    match q {
        0 => v.x,
        1 => v.y,
        2 => v.z,
        _ => f64::NAN,
    }
}

/// A station's foot parameter q (u1, v1, u2, v2) at sigma^i eps^e.
pub(crate) fn param(st: &GnStation, q: usize, i: usize, e: usize) -> f64 {
    st.x.get(q).map_or(f64::NAN, |x| x.at(i, e))
}

/// `smos_Min(a, b)`: `(a < b) ? a : b`.
#[inline]
fn smin(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else {
        b
    }
}

/// `SM_GN_W_MEMO`: the most equal area thumbweights [`ThumbweightMemo`] keeps before it
/// starts again. A guard on memory only: no case reaches it (one operation solved 9 at most
/// here, on the boss root; the fork's largest gate, the twisted wedge with its definition's
/// grading, 12150), and clearing it changes no result.
const GN_W_MEMO: usize = 65536;

/// `t_sWMemo` (b8ec238, smlib#109): the equal area thumbweights [`gn_equal_area_w`]
/// solved, by order and u's bits (the same u, the same root). Emptied as the outermost
/// [`OperationScope`] opens, and when it grows past [`GN_W_MEMO`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThumbweightMemo {
    roots: BTreeMap<(usize, u64), f64>,
    /// The area integral's series in w at a thumbweight ([`gn_area_series`]), by order and
    /// w's bits: not the fork's, which sums it again at every station.
    series: BTreeMap<(usize, u64), Tay<f64>>,
}

impl ThumbweightMemo {
    /// The memo's thumbweights.
    #[must_use]
    pub fn len(&self) -> usize {
        self.roots.len()
    }

    /// Whether it keeps none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.roots.is_empty()
    }
}

/// `SmGnSectionFSG::OperationScope` (b8ec238, smlib#109): the scope of a blend operation,
/// a fillet session's life. The kernel's memo of equal area thumbweights is emptied as
/// the outermost scope opens, so no operation reads another's; nested scopes keep it. The
/// depth is the kernel's shared counter (the fork's `thread_local` one), so a scope holds
/// no borrow of the kernel.
#[derive(Debug)]
pub struct OperationScope {
    depth: Arc<AtomicU32>,
}

impl OperationScope {
    /// Opens a scope on `k`.
    #[must_use]
    pub fn new(k: &Kernel) -> Self {
        let depth = Arc::clone(&k.blend_operation_scopes);
        if depth.fetch_add(1, Ordering::Relaxed) == 0 {
            *k.blend_w_memo.borrow_mut() = ThumbweightMemo::default();
        }
        Self { depth }
    }
}

impl Drop for OperationScope {
    fn drop(&mut self) {
        self.depth.fetch_sub(1, Ordering::Relaxed);
    }
}

/// `sm_GnEqualAreaW` (b8ec238): [`gn_equal_area_w_solve`], each order and u solved once
/// in an operation, kept in the kernel's [`ThumbweightMemo`]. A solve that fails is not
/// kept. The solve is a pure function of exactly the key (the order and u), so a w kept for
/// one round or definition is the w every other round or definition of the operation would
/// solve for the same order and u: sharing the memo between them cannot change a result.
pub(crate) fn gn_equal_area_w(k: &Kernel, order: usize, u: f64) -> Result<f64> {
    let key = (order, u.to_bits());
    if let Some(&w) = k.blend_w_memo.borrow().roots.get(&key) {
        return Ok(w);
    }
    count_area_root(k);
    let w = gn_equal_area_w_solve(order, u)?;
    let mut memo = k.blend_w_memo.borrow_mut();
    if memo.roots.len() >= GN_W_MEMO {
        memo.roots.clear();
    }
    memo.roots.insert(key, w);
    Ok(w)
}

/// `sm_GnAreaSum(n, sm_TayOf(w, 1))`: `I(w + x)`'s Taylor series in x (`d_m = I^(m)(w) / m!`),
/// each order and w summed once in an operation and kept in the kernel's
/// [`ThumbweightMemo`] (the fork sums it again at every station). The sum is a pure
/// function of exactly the key (the order and w's bits), so a kept series is the series a
/// new sum gives: the memo cannot change a result. A station's w is a root the memo keeps
/// ([`gn_equal_area_w`]), so stations on a wedge of one angle (a boss's or a hole's rim)
/// share one sum.
pub(crate) fn gn_area_series(k: &Kernel, order: usize, w: f64) -> Tay<f64> {
    let key = (order, w.to_bits());
    if let Some(&d) = k.blend_w_memo.borrow().series.get(&key) {
        return d;
    }
    let d = gn_area_series_at(order, w);
    let mut memo = k.blend_w_memo.borrow_mut();
    if memo.series.len() >= GN_W_MEMO {
        memo.series.clear();
    }
    memo.series.insert(key, d);
    d
}

/// `sm_GnEqualAreaWSolve`: the thumbweight at which the order-n section takes off what
/// the ball's circle does, for half the angle u between the ball's radii
/// ([`GnSectionFsg::equal_area_thumbweight`]): the root of `I(w) = target(u)`.
fn gn_equal_area_w_solve(order: usize, u: f64) -> Result<f64> {
    const OP_EA: &str = "blend::fillet_section::GnSectionFsg::equal_area_thumbweight";
    if !((2..=GN_MAX_ORDER).contains(&order) && u > 0.0 && u < 0.5 * PI) {
        return Err(SolidError::invalid_input(OP_EA, "order or wedge angle"));
    }
    let target = gn_target(&Tay::<f64>::lift(u)).at(0);
    let mut lo = -1.0_f64;
    let mut hi = 1.0 - 1.0e-9;
    let mut held = target >= gn_area_at(order, hi);
    while held && gn_area_at(order, lo) < target {
        hi = lo;
        lo = 2.0 * lo - 1.0;
        held = lo >= -1.0e3;
    }
    if !held {
        return Err(SolidError::invalid_input(
            OP_EA,
            "no thumbweight gives this wedge's section the ball's circle's area",
        ));
    }
    let mut it = 0;
    let mut sure = None;
    while it < 200 && hi - lo > 1.0e-15 * (1.0 - lo) {
        if sure.is_none() && hi <= 0.0 && lo >= -64.0 {
            sure = Some(area_sides(order, target, lo, hi));
        }
        let [over, under] = sure.unwrap_or([f64::NEG_INFINITY, f64::INFINITY]);
        let mid = 0.5 * (lo + hi);
        if mid <= over || (mid < under && gn_area_at(order, mid) > target) {
            lo = mid;
        } else {
            hi = mid;
        }
        it += 1;
    }
    Ok(0.5 * (lo + hi))
}

/// Two thumbweights close about the root of `I(w) = target` in `[lo, hi]`, `-64 <= lo < hi <=
/// 0`: at every w up to the first the computed sum is over the target, at every w from the
/// second on it is not (infinite where that is not shown). Not the fork's: the bisection for the
/// root takes the same halves with them, bit for bit, and forms half as many sums.
///
/// There every term of the sum falls as w rises, and what w adds to the sum's relative rounding
/// error is under `2^-41` (48 additions of positive terms, and at most about 600 roundings'
/// worth in a term). So a sum over the target by `2^-39` of it at one w is over it, as computed,
/// at every lower w, and one under it by as much is under it at every higher w.
fn area_sides(order: usize, target: f64, lo: f64, hi: f64) -> [f64; 2] {
    const MARGIN: f64 = f64::EPSILON * 8192.0;
    // the secant's root, from the two ends
    let (mut w0, mut w1) = (lo, hi);
    let (mut i0, mut i1) = (gn_area_at(order, w0), gn_area_at(order, w1));
    let mut slope = f64::NAN;
    for _ in 0..8 {
        slope = (i1 - i0) / (w1 - w0);
        let w = w1 - (i1 - target) / slope;
        let inside = w >= lo && w <= hi;
        if !inside {
            break;
        }
        let near = (w - w1).abs() < 1.0e-8 * (1.0 - lo);
        (w0, i0, w1) = (w1, i1, w);
        if near {
            break;
        }
        i1 = gn_area_at(order, w1);
    }
    let off = 2.0 * MARGIN * target / slope.abs();
    let (a, b) = (w1 - off, w1 + off);
    let mut sides = [f64::NEG_INFINITY, f64::INFINITY];
    if a > lo && a < hi && gn_area_at(order, a) > target * (1.0 + MARGIN) {
        sides[0] = a;
    }
    if b > lo && b < hi && gn_area_at(order, b) < target * (1.0 - MARGIN) {
        sides[1] = b;
    }
    sides
}

/// `sm_GnStationThumbweight`: a station's equal area thumbweight and its s-derivative: x
/// from the station's feet and V to first order in s, w the root at its u,
/// `dw/ds = target' / I'(w)`.
fn gn_station_thumbweight(k: &Kernel, n: usize, rr: f64, st: &mut GnStation) -> Result<()> {
    let u = gn_half_angle(&gn_wedge_cos::<f64>(&st.f, &st.v, rr, 1));
    let w = gn_equal_area_w(k, n, u.at(0))?;
    let d = gn_area_series(k, n, w);
    let falls = d.at(1) < 0.0;
    if !falls {
        // "the section's area does not fall with its thumbweight"
        return Err(SolidError::blend(
            OP,
            BlendFailure::SectionDegenerate(SectionDegeneracy::AreaDoesNotFall),
        ));
    }
    let sw = gn_invert(&gn_target(&u), &d, w);
    st.w = w;
    st.wds = sw.at(1);
    Ok(())
}

/// The faces' NURBS data for the certificate (`Build`'s): every face a NURBS surface (an
/// analytic one by its net), and the faces that are blends by their definitions enclosed
/// over the certificate's boxes (WR-714, c5b6bb7).
///
/// # Errors
///
/// `SM_ERR` for a face that is not a NURBS surface, or a blend by its definition the
/// certificate does not enclose (only a round of one radius, on a round of one radius
/// between NURBS faces, with WR-714); those of [`Nurbs::of`] and of the enclosure.
pub(crate) fn certificate_faces<'a>(
    k: &Kernel,
    faces: [&'a Surface; 2],
    order: usize,
    has_law: bool,
) -> Result<([Nurbs; 2], GnDefs<'a>)> {
    let mut nurbs = Vec::new();
    // a face that is a blend by its definition: its definition enclosed over the
    // certificate's boxes (definition_partials_over_box), on the faces under it and its
    // leader, whatever its net (c5b6bb7, WR-714, #2570). A face that keeps an exact round's
    // definition (`Surface::set_exact_round`, #2485) is not one of these: its kind is its
    // net's, and that net is S at bound 0, re-certified as lying on the class's surface
    // derived from its supports (`ExactRound::recertify`), so enclosing its NURBS form
    // encloses its definition
    let mut defs = GnDefs::default();
    for (f, face) in faces.into_iter().enumerate() {
        let Some(bs) = super::station::as_b_spline(k, face)? else {
            // "a face that is not a NURBS surface: its blend of order 2 and up cannot
            // be certified"
            return Err(SolidError::blend(
                OP,
                BlendFailure::SectionUnsupported(SectionLimit::FaceNotNurbs),
            ));
        };
        if matches!(face.kind(), SurfaceKind::ProceduralBlend(_)) {
            // the certificate takes the face's partials to total order 7 in a round of
            // one radius (its fourth s-derivatives' Taylor form, gn_fourth_over), which
            // the definition's feet's series hold (SM_GN_MAXS); a law's touch circle,
            // or a G^n section, takes more: "a face that is a blend by its definition:
            // only a round of one radius is certified on it, and only on a round of one
            // radius between NURBS faces" (WR-714)
            let enclosed = order == 1 && !has_law && definition_enclosable(face);
            if !enclosed {
                return Err(SolidError::blend(
                    OP,
                    BlendFailure::SectionUnsupported(SectionLimit::DefinitionFaceNotOneRadius),
                ));
            }
            if let Some(slot) = defs.faces.get_mut(f) {
                *slot = Some(gn_def_face_of(k, face)?);
            }
        }
        nurbs.push(Nurbs::of(&bs)?);
    }
    let mut it = nurbs.into_iter();
    let (Some(n0), Some(n1)) = (it.next(), it.next()) else {
        return Err(SolidError::blend(
            OP,
            BlendFailure::Defect {
                why: "the faces' NURBS data hold fewer than two faces: one is pushed for each \
                      of the two faces",
            },
        ));
    };
    Ok(([n0, n1], defs))
}

/// A face's inner knots in u (`c = 0`) or v, each once.
pub(crate) fn inner_knots(nf: &Nurbs, c: usize) -> Vec<f64> {
    let (kv, deg) = if c == 0 { (&nf.u, nf.p) } else { (&nf.v, nf.q) };
    let mut inner: Vec<f64> = Vec::new();
    let mut m = deg + 1;
    while m + deg + 1 < kv.len() {
        let km = kv.get(m).copied().unwrap_or(f64::NAN);
        if inner.last().is_none_or(|&b| km > b) {
            inner.push(km);
        }
        m += 1;
    }
    inner
}

/// Whether a foot's parameter crosses the knot `dk` between two stations, `xa` to `xb`.
pub(crate) fn crosses_knot(xa: f64, xb: f64, dk: f64) -> bool {
    let margin = 1.0e-9 * (1.0 + dk.abs());
    (xa < dk - margin && xb > dk + margin) || (xa > dk + margin && xb < dk - margin)
}

/// The varying thumbweight's certificate data: I's enclosures on a grid over the
/// stations' equal area thumbweights (a little wider: stations put in later lie between
/// these); empty cells without the equal area thumbweight.
pub(crate) fn varying(
    n: usize,
    r: [f64; 2],
    stations: &[GnStation],
    equal_area: bool,
) -> GnVarying {
    let mut vary = GnVarying {
        n,
        r,
        cells: GnAreaCells::default(),
        w: [f64::INFINITY, f64::NEG_INFINITY],
    };
    if equal_area {
        let mut w_lo = f64::INFINITY;
        let mut w_hi = f64::NEG_INFINITY;
        for st in stations {
            w_lo = smin(w_lo, st.w);
            w_hi = smax(w_hi, st.w);
        }
        let pad = 0.05 * (w_hi - w_lo) + 1.0e-6 * (1.0 + smax(w_lo.abs(), w_hi.abs()));
        vary.cells
            .init(n, w_lo - pad, smin(w_hi + pad, 0.5 * (1.0 + w_hi)), 64);
    }
    vary
}

/// A blend's station system as `Build` solves it: the faces, the leader, the ball's
/// offsets and sides, the series' truncation, the section's order, whether the equal area
/// thumbweight is resolved at each station, and the radius law.
#[derive(Clone, Copy)]
pub(crate) struct StationSystem<'a> {
    /// The faces.
    pub(crate) faces: [&'a Surface; 2],
    /// The leader.
    pub(crate) leader: &'a BSplineCurve,
    /// The offsets.
    pub(crate) r: [f64; 2],
    /// The sides.
    pub(crate) side: [f64; 2],
    /// The truncation.
    pub(crate) tr: Trunc,
    /// n.
    pub(crate) n: usize,
    /// The equal area thumbweight, resolved per station.
    pub(crate) equal_area: bool,
    /// The radius law.
    pub(crate) law: Option<&'a GnLaw<'a>>,
}

impl StationSystem<'_> {
    /// The station at `s` from the feet `seed`, on the pieces after it along s (`sides`:
    /// a face's side where a foot is on one of its knot lines), its equal area thumbweight
    /// resolved.
    pub(crate) fn solve_after(
        &self,
        k: &Kernel,
        s: f64,
        seed: [f64; 4],
        sides: Option<[i32; 4]>,
    ) -> Result<GnStation> {
        let m = self.leader.evaluate_point(s)?;
        let mut st = solve_top(
            k,
            self.faces,
            self.leader,
            s,
            seed,
            self.r,
            self.side,
            self.tr,
            1.0e-9 * smax(1.0, m.length()),
            self.n,
            sides,
            false,
            self.law,
        )?;
        if self.equal_area {
            gn_station_thumbweight(k, self.n, self.r[0] * self.r[1], &mut st)?;
        }
        Ok(st)
    }

    /// The station's series on the pieces before it, for the span ending there: a Hermite
    /// span interpolates the values and s-derivatives of its own pieces, which the
    /// certificate bounds (3bc54a4).
    pub(crate) fn solve_before(&self, k: &Kernel, st: &mut GnStation) -> Result<()> {
        let on = [0, 1, 2, 3].map(|q| param(st, q, 0, 0));
        let m = self.leader.evaluate_point(st.s)?;
        let mut before = solve_top(
            k,
            self.faces,
            self.leader,
            st.s,
            on,
            self.r,
            self.side,
            self.tr,
            1.0e-9 * smax(1.0, m.length()),
            self.n,
            Some(st.before),
            true,
            self.law,
        )?;
        if self.equal_area {
            gn_station_thumbweight(k, self.n, self.r[0] * self.r[1], &mut before)?;
            st.wdsl = before.wds;
        }
        st.xl = before.x;
        st.fl = before.f;
        st.vl = before.v;
        st.sided = true;
        Ok(())
    }
}

/// The runs of stations, given by their feet, that are one point: on both faces each foot is
/// within the pole tolerance of `SmBSplineCurve::Test #15` of the one before, so that each span
/// between them would give both rails coincident control points. As the first and last of each.
fn point_runs(feet: &[[Point3; 2]]) -> Vec<(usize, usize)> {
    let pole_tol = ZONE_TOL_3D / 10.0;
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for (i, pair) in feet.windows(2).enumerate() {
        let [a, b] = pair else { continue };
        if !a.iter().zip(b).all(|(p, q)| p.closer_than(pole_tol, *q)) {
            continue;
        }
        match runs.last_mut() {
            Some((_, last)) if *last == i => *last = i + 1,
            _ => runs.push((i, i + 1)),
        }
    }
    runs
}

/// How far the stations of `run` are at most from the straight line the span beside the run is
/// carried on along, on a face or, as a length, in its parameters, where the run becomes its first
/// station `head` (its last, `tail`: `at_end`). Infinite where that is no number.
fn run_off(run: &[GnStation], head: &GnStation, tail: &GnStation, at_end: bool) -> f64 {
    let at = if at_end { tail } else { head };
    let mut worst = 0.0_f64;
    for st in run {
        let ds = st.s - at.s;
        for f in 0..2 {
            let along = if at_end {
                foot_in(head, f, 1, 0)
            } else {
                foot(tail, f, 1, 0)
            };
            let near = (foot(at, f, 0, 0) + along * ds).distance(foot(st, f, 0, 0));
            let speed = [2 * f, 2 * f + 1].map(|q| {
                if at_end {
                    param_in(head, q, 1, 0)
                } else {
                    param(tail, q, 1, 0)
                }
            });
            // (a step in the parameters as long as the foot's step for it)
            let pace = Vec2::new(speed[0], speed[1]).length();
            let [u, v] = [(speed[0], 2 * f), (speed[1], 2 * f + 1)].map(|(speed, q)| {
                let off = param(at, q, 0, 0) + speed * ds - param(st, q, 0, 0);
                if off == 0.0 {
                    0.0
                } else {
                    off.abs() * along.length() / pace
                }
            });
            for off in [near, u, v] {
                if off.is_nan() {
                    return f64::INFINITY;
                }
                worst = worst.max(off);
            }
        }
    }
    worst
}

/// The one station a run of them that is a point ([`point_runs`]) becomes, as the surface
/// intersector joins the corners of its curve there: the values of its first station `head` (of
/// its last, `tail`: `at_end`), the series `head` comes in with and those `tail` goes out with.
/// `None` where a station of the run is farther than `target` from the line beside it
/// ([`run_off`]): the run is no plain point then.
fn joined_station(
    run: &[GnStation],
    head: &GnStation,
    tail: &GnStation,
    at_end: bool,
    target: f64,
) -> Option<GnStation> {
    if run_off(run, head, tail, at_end) > target {
        return None;
    }
    let at = if at_end { tail } else { head };
    let values = |series: &mut Ser<f64>, from: &Ser<f64>| {
        for e in 0..=STORE_E {
            series.set(0, e, from.at(0, e));
        }
    };
    let mut one = GnStation {
        s: at.s,
        w: at.w,
        before: head.before,
        sided: head.sided,
        xl: head.xl,
        fl: head.fl,
        vl: head.vl,
        wdsl: head.wdsl,
        ..*tail
    };
    for (out, back, from) in one
        .x
        .iter_mut()
        .zip(&mut one.xl)
        .zip(&at.x)
        .map(|((out, back), from)| (out, back, from))
    {
        values(out, from);
        values(back, from);
    }
    for (out, from) in one
        .f
        .iter_mut()
        .chain(&mut one.fl)
        .zip(at.f.iter().chain(&at.f))
    {
        for (series, value) in out.a.iter_mut().zip(&from.a) {
            values(series, value);
        }
    }
    for out in [&mut one.v, &mut one.vl] {
        for (series, value) in out.a.iter_mut().zip(&at.v.a) {
            values(series, value);
        }
    }
    Some(one)
}

/// The stations with the runs joined, and of them the joined ones that a span ends at, by the bits
/// of their parameter ([`one_station_a_point`]).
type JoinedStations = (Vec<GnStation>, Vec<(u64, GnStation)>);

/// "Certify geometry" off: `stations` with each run of them that is one point ([`point_runs`])
/// made one ([`joined_station`]). A wall whose knot lines lie less than the pole tolerance apart
/// (an imported one can end in several) has a station on each, and the rails, which are the
/// Hermite curves through the stations, then hold spans the body check refuses whatever the
/// tolerance (`Bad Repeated CPts`). A run that is not joined, and a round that is a run as a
/// whole, stay. With them the joined stations with their series on the pieces before them,
/// as [`sampled_span_error`] keeps them. `None` where no run is joined. Certified, the stations stay: the proof of a span takes
/// one knot line in it at most.
///
/// # Errors
///
/// A cancel or an empty fuel tank; where the pieces before a run do not solve, the run stays.
fn one_station_a_point(
    k: &Kernel,
    sys: &StationSystem<'_>,
    stations: &[GnStation],
    target: f64,
) -> Result<Option<JoinedStations>> {
    let feet: Vec<[Point3; 2]> = stations
        .iter()
        .map(|st| [foot(st, 0, 0, 0), foot(st, 1, 0, 0)])
        .collect();
    let end = stations.len().saturating_sub(1);
    let mut before = Vec::new();
    let mut kept = Vec::new();
    let mut from = 0;
    for (first, last) in point_runs(&feet) {
        k.check_cancelled(OP_CERTIFY)?;
        let (Some(run), Some(&(mut head)), Some(tail)) = (
            stations.get(first..=last),
            stations.get(first),
            stations.get(last),
        ) else {
            continue;
        };
        if first == 0 && last == end {
            continue;
        }
        if first > 0 {
            match sys.solve_before(k, &mut head) {
                Ok(()) => {}
                Err(e @ (SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => {
                    return Err(e)
                }
                Err(_) => continue,
            }
        }
        // A run bends where one of its stations does, most often at one end of it (a wall's own
        // edge, past which its extension is straight): the station that bend is on leaves both
        // spans on their lines. From the other end the whole run is off the line, by up to
        // `target`, and no halving brings that under the certificate's share of it.
        let at_end = last == end
            || (first > 0 && run_off(run, &head, tail, true) < run_off(run, &head, tail, false));
        let Some(one) = joined_station(run, &head, tail, at_end, target) else {
            continue;
        };
        if one.sided {
            before.push((one.s.to_bits(), one));
        }
        kept.extend_from_slice(stations.get(from..first).unwrap_or_default());
        kept.push(one);
        from = last + 1;
    }
    if from == 0 {
        return Ok(None);
    }
    kept.extend_from_slice(stations.get(from..).unwrap_or_default());
    Ok(Some((kept, before)))
}

/// The spans between `stations` that are one point ([`point_runs`]) and that `joined`, the
/// stations with their runs made one ([`one_station_a_point`]), leaves out.
fn spans_left_out(stations: &[GnStation], joined: &[GnStation]) -> Vec<PointSpan> {
    let pole_tol = ZONE_TOL_3D / 10.0;
    let held: std::collections::HashSet<u64> = joined.iter().map(|st| st.s.to_bits()).collect();
    let mut out = Vec::new();
    for pair in stations.windows(2) {
        let [a, b] = pair else { continue };
        let feet = [a, b].map(|st| [foot(st, 0, 0, 0), foot(st, 1, 0, 0)]);
        let [at_a, at_b] = &feet;
        if at_a
            .iter()
            .zip(at_b)
            .all(|(p, q)| p.closer_than(pole_tol, *q))
            && !(held.contains(&a.s.to_bits()) && held.contains(&b.s.to_bits()))
        {
            out.push(PointSpan {
                at: [a.s, b.s],
                feet,
            });
        }
    }
    out
}

/// Notes whether `rail`, a round's rail as trimmed, keeps a span between two stations that
/// were made one. With those stations left the rail has that span, its control points one
/// point to `SmBSplineCurve::Test #15`, and so has the edge made of it. A span nearer an end
/// of the rail than `zone_tol`, by which a trim may move that end onto a knot, and the pole
/// tolerance of that test together does not count.
///
/// # Errors
///
/// Those of the rail's points.
pub fn note_rail_keeping_a_run(
    k: &Kernel,
    rail: &crate::curve::curve::Curve,
    zone_tol: f64,
) -> Result<()> {
    let pole_tol = ZONE_TOL_3D / 10.0;
    let within = rail.natural_interval();
    let [first, last] = [
        rail.evaluate_point(k, within.min())?,
        rail.evaluate_point(k, within.max())?,
    ];
    for span in k.joined_runs() {
        let [from, to] = span.at;
        if !(within.min() < from && from < to && to < within.max()) {
            continue;
        }
        let [a, b] = [rail.evaluate_point(k, from)?, rail.evaluate_point(k, to)?];
        let [at_a, at_b] = span.feet;
        let is_this_rail = at_a
            .iter()
            .zip(&at_b)
            .any(|(p, q)| p.closer_than(pole_tol, a) && q.closer_than(pole_tol, b));
        if is_this_rail
            && a.distance(first) > zone_tol + pole_tol
            && b.distance(last) > zone_tol + pole_tol
        {
            k.note_run_kept();
            return Ok(());
        }
    }
    Ok(())
}

/// The factor a span's sampled error is taken at as its bound with "Certify geometry" off
/// ([`sampled_span_error`]). A cubic Hermite span's error is at most `h^4 / 384` times its
/// largest fourth derivative, reached at its middle where that derivative is constant, and the
/// samples include the middle: the factor covers a fourth derivative that varies along the
/// span. Measured on the benchmark designs and the fillet rig, the net's largest distance from
/// its definition on a dense grid was at most 0.50 of the bound so taken.
const SAMPLED_SAFETY: f64 = 2.0;

/// "Certify geometry" off ([`Kernel::uncertified`]): a span's error estimated by sampling, in
/// place of [`gn_certify_span_reusing`]'s proof. At a quarter, half and three quarters of the
/// span the station is solved from the definition, and the span's Hermite rows (as the net
/// builds them: the end station's rows on the pieces before it) are compared, as rational
/// sections, with the station's own section at nine points across; the feet's uv Hermite
/// curves are compared on the forms the station solve evaluates the same way. Returns the
/// largest distance times [`SAMPLED_SAFETY`], or infinity where a sample is not solved (the
/// caller then halves the span). `before_memo` keeps each end station's series on the pieces
/// before it, solved once. `sampled` holds the stations solved here by the spans of the rounds
/// before, by the bits of their parameter: a halved span's quarters are its halves' middles, and
/// are read, not solved again. The stations this span solves go into `solved`.
///
/// # Errors
///
/// A cancel or an empty fuel tank; every other failure is an infinite estimate.
#[allow(clippy::too_many_arguments)]
fn sampled_span_error(
    k: &Kernel,
    sys: &StationSystem<'_>,
    nf: &NetForm,
    a: &GnStation,
    b: &GnStation,
    before_memo: &mut std::collections::HashMap<u64, GnStation>,
    sampled: &std::collections::HashMap<u64, GnStation>,
    solved: &mut Vec<GnStation>,
) -> Result<f64> {
    let ld = nf.width();
    // the end station with its series on the pieces before it (as `build` solves it)
    let bb = if let Some(st) = before_memo.get(&b.s.to_bits()) {
        *st
    } else {
        let mut st = *b;
        match sys.solve_before(k, &mut st) {
            Ok(()) => {}
            Err(e @ (SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => {
                return Err(e)
            }
            Err(_) => return Ok(f64::INFINITY),
        }
        before_memo.insert(b.s.to_bits(), st);
        st
    };
    let (Ok(ra), Ok(rb)) = (nf.station_rows(a), nf.station_rows(&bb)) else {
        return Ok(f64::INFINITY);
    };
    let mut before = bb;
    if bb.sided {
        before.x = bb.xl;
        before.f = bb.fl;
        before.v = bb.vl;
        before.wds = bb.wdsl;
    }
    let Ok(own) = nf.station_rows(&before) else {
        return Ok(f64::INFINITY);
    };
    let mut rb_own = rb.clone();
    rb_own.v = own.v;
    rb_own.w = own.w;
    let (hh, hw) = nf.span(a, &ra, &bb, &rb_own);
    let h = bb.s - a.s;
    // a rational section of homogeneous points and weights at u (de Casteljau)
    let section_at = |pts: &[Vec3], ws: &[f64], u: f64| -> Vec3 {
        let mut c: Vec<(Vec3, f64)> = pts.iter().copied().zip(ws.iter().copied()).collect();
        while c.len() > 1 {
            c = c
                .windows(2)
                .map(|w| match w {
                    [(p, a), (q, b)] => (*p * (1.0 - u) + *q * u, (1.0 - u) * a + u * b),
                    _ => (Vec3::new(f64::NAN, f64::NAN, f64::NAN), f64::NAN),
                })
                .collect();
        }
        c.first()
            .map_or(Vec3::new(f64::NAN, f64::NAN, f64::NAN), |(p, w)| {
                *p * (1.0 / w)
            })
    };
    let mut err = 0.0_f64;
    for t in [0.25, 0.5, 0.75] {
        k.check_cancelled(OP_CERTIFY)?;
        let s = a.s + t * h;
        let mut seed = [0.0_f64; 4];
        for (c, sc) in seed.iter_mut().enumerate() {
            *sc = (1.0 - t) * param(a, c, 0, 0) + t * param(&bb, c, 0, 0);
        }
        let st = if let Some(st) = sampled.get(&s.to_bits()) {
            *st
        } else {
            let st = match sys.solve_after(k, s, seed, None) {
                Ok(st) => st,
                Err(e @ (SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => {
                    return Err(e)
                }
                Err(_) => return Ok(f64::INFINITY),
            };
            solved.push(st);
            st
        };
        let Ok(rs) = nf.station_rows(&st) else {
            return Ok(f64::INFINITY);
        };
        // the station's own section: its rows as a span of no length
        let (eh, ew) = nf.span(&st, &rs, &st, &rs);
        // the Hermite rows at t, row by row across (de Casteljau along s)
        let b3 = [
            det::powi(1.0 - t, 3),
            3.0 * t * det::powi(1.0 - t, 2),
            3.0 * t * t * (1.0 - t),
            det::powi(t, 3),
        ];
        let mut hp = Vec::new();
        let mut hwv = Vec::new();
        for j in 0..ld {
            let mut p = Vec3::new(0.0, 0.0, 0.0);
            let mut w = 0.0;
            for (i, bi) in b3.iter().enumerate() {
                p += hh
                    .get(i * ld + j)
                    .copied()
                    .unwrap_or(Vec3::new(f64::NAN, 0.0, 0.0))
                    * *bi;
                w += hw.get(i * ld + j).copied().unwrap_or(f64::NAN) * *bi;
            }
            hp.push(p);
            hwv.push(w);
        }
        let ep: Vec<Vec3> = eh.iter().take(ld).copied().collect();
        let ewv: Vec<f64> = ew.iter().take(ld).copied().collect();
        if ep.len() != ld || ewv.len() != ld {
            return Ok(f64::INFINITY);
        }
        for iu in 0..=8 {
            let u = f64::from(iu) / 8.0;
            let d = (section_at(&hp, &hwv, u) - section_at(&ep, &ewv, u)).length();
            if !d.is_finite() {
                return Ok(f64::INFINITY);
            }
            err = smax(err, d);
        }
        // the feet's uv Hermite curves, on their faces
        for f in 0..2 {
            let mut uv = [0.0_f64; 2];
            for (c, x) in uv.iter_mut().enumerate() {
                let q = 2 * f + c;
                let v0 = param(a, q, 0, 0);
                let v1 = param(&bb, q, 0, 0);
                let d0 = param(a, q, 1, 0) * h;
                let d1 = param_in(&bb, q, 1, 0) * h;
                let h00 = 2.0 * t * t * t - 3.0 * t * t + 1.0;
                let h10 = t * t * t - 2.0 * t * t + t;
                let h01 = -2.0 * t * t * t + 3.0 * t * t;
                let h11 = t * t * t - t * t;
                *x = h00 * v0 + h10 * d0 + h01 * v1 + h11 * d1;
            }
            let Some(face) = sys.faces.get(f) else {
                continue;
            };
            // (on the form the station solve evaluates: a support's NURBS form, a blend's
            // definition)
            let [u, v] = uv;
            let at = Point2::new(u, v);
            let p = if matches!(face.kind(), SurfaceKind::ProceduralBlend(_)) {
                face.evaluate_point(k, at)
            } else {
                match super::station::as_b_spline(k, face) {
                    Ok(Some(bs)) => bs.evaluate_point(at),
                    _ => face.evaluate_point(k, at),
                }
            };
            let Ok(p) = p else {
                continue;
            };
            let d = (p - foot(&st, f, 0, 0)).length();
            if !d.is_finite() {
                return Ok(f64::INFINITY);
            }
            err = smax(err, d);
        }
    }
    Ok(err * SAMPLED_SAFETY)
}

/// The failure of a build that returned no surface where it does not check the solver's
/// feet: only a build with the feet check returns none.
fn no_surface_built() -> SolidError {
    SolidError::blend(
        OP,
        BlendFailure::Defect {
            why: "the build returned no surface without its feet check, the only path that \
                  returns none",
        },
    )
}

/// The order-n section's control points across: `3 n + 2`, 3 for the ball's circle, 2 for
/// the chord (#2486).
pub(crate) const fn section_width(n: usize) -> usize {
    match n {
        0 => 2,
        1 => 3,
        _ => 3 * n + 2,
    }
}

/// The net of a blend's Hermite spans (`Build`'s): the spans' homogeneous rows joined
/// along s (a span's first row is the one before's last) on the stations `ss`, cubic along
/// s, of `ld` control points across, its control points the rows divided by their weights
/// and its weights scaled by `1 / sqrt(w_min w_max)`.
///
/// # Errors
///
/// `SM_ERR` for spans that are not the stations' (their number or size) or a weight that is
/// not positive; those of the canonical surface.
pub(crate) fn net_of_spans(
    ss: &[f64],
    spans: &[(Vec<Vec3>, Vec<f64>)],
    ld: usize,
) -> Result<BSplineSurface> {
    let (u_knots, u_mult) = hermite_knots(ss);
    let lnu = 3 * spans.len() + 1;
    if spans.len() + 1 != ss.len() {
        return Err(SolidError::blend(
            OP,
            BlendFailure::Defect {
                why: "the section's spans do not number its stations less one: its callers \
                      build one span between each two stations",
            },
        ));
    }
    let mut homog: Vec<Vec3> = Vec::new();
    let mut wv: Vec<f64> = Vec::new();
    for (j, (h, w)) in spans.iter().enumerate() {
        let skip = if j == 0 { 0 } else { ld };
        homog.extend(h.iter().copied().skip(skip));
        wv.extend(w.iter().copied().skip(skip));
    }
    if homog.len() != lnu * ld || wv.len() != lnu * ld {
        return Err(SolidError::blend(
            OP,
            BlendFailure::Defect {
                why: "the section's rows are not the size of its spans: each span is built \
                      four rows of the section's width",
            },
        ));
    }
    let mut w_min = BIG_DOUBLE;
    let mut w_max = 0.0_f64;
    for &w in &wv {
        w_min = if w_min < w { w_min } else { w }; // smos_Min
        w_max = smax(w_max, w);
    }
    let positive = w_min > 0.0;
    if !positive {
        // "a weight of the section's rows is not positive"
        return Err(SolidError::blend(
            OP,
            BlendFailure::SectionDegenerate(SectionDegeneracy::WeightOrLengthZero),
        ));
    }
    let w_scale = 1.0 / crate::geom::vector3d::sqrt(w_min * w_max);
    let mut cps: Vec<Point3> = Vec::new();
    let mut wts: Vec<f64> = Vec::new();
    for (&h, &w) in homog.iter().zip(&wv) {
        cps.push(h * (1.0 / w));
        wts.push(w * w_scale);
    }
    BSplineSurface::create_canonical(&CanonicalSurfaceData {
        u_degree: 3,
        v_degree: ld - 1,
        control_points: &cps,
        form: BSplineSurfaceForm::Unspecified,
        u_multiplicities: &u_mult,
        v_multiplicities: &[ld, ld],
        u_knots: &u_knots,
        v_knots: &[0.0, 1.0],
        knot_type: KnotType::Unspecified,
        weights: Some(&wts),
        uv_domain: None,
    })
}

/// How a blend's net follows its stations: the section's order, its thumbweight (the
/// equal area one resolved per station), and whether the ball's radius follows a law. The
/// net is the Hermite interpolant along s of the section's rows at the stations: the arc's
/// rows (n = 1), each station's own form's rows (the equal area thumbweight), or the jets
/// themselves, which one form's rows are linear in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct NetForm {
    /// n.
    pub(crate) n: usize,
    /// w, or [`GN_THUMBWEIGHT_EQUAL_AREA`].
    pub(crate) thumbweight: f64,
    /// The thumbweight is the equal area one, resolved per station.
    pub(crate) equal_area: bool,
    /// The ball's radius follows a law (n = 1).
    pub(crate) law: bool,
}

/// What a station gives the net's Hermite curves: per curve its value, its s-derivative
/// as the span starting there takes it (`d`) and as the one ending there does (`d_in`).
/// The curves are the rows `W_j P_j` with their weights `W_j` in `w*` (in x), or for one
/// fixed form the jets `c_ik` (index `f (n + 1) + k`, `w*` empty).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct StationRows {
    v: Vec<Vec3>,
    d: Vec<Vec3>,
    d_in: Vec<Vec3>,
    w: Vec<Vec3>,
    wd: Vec<Vec3>,
    wd_in: Vec<Vec3>,
}

impl NetForm {
    /// The section's control points across ([`section_width`]).
    pub(crate) const fn width(&self) -> usize {
        section_width(self.n)
    }

    /// A station's values and s-derivatives of the curves the net interpolates.
    pub(crate) fn station_rows(&self, st: &GnStation) -> Result<StationRows> {
        let n = self.n;
        let ld = self.width();
        let mut out = StationRows::default();
        if n == 1 {
            // the ball's circle: the station's arc rows (sm_ArcRows) and their
            // s-derivatives, as the span starting there and the one ending there take them
            let o = [0.0_f64; 3];
            for l_in in [false, true] {
                let mut rho = [[Tay::<f64>::zero(); 3]; 2];
                let mut mc = [Tay::<f64>::zero(); 3];
                for q in 0..3 {
                    for (f, rf) in rho.iter_mut().enumerate() {
                        let value = foot(st, f, 0, 0);
                        let d = if l_in {
                            foot_in(st, f, 1, 0)
                        } else {
                            foot(st, f, 1, 0)
                        };
                        if let Some(x) = rf.get_mut(q) {
                            *x = Tay::of_terms(vec3_at(value, q), vec3_at(d, q));
                        }
                    }
                    // the centre's s-derivatives, as the span the rows are for takes them
                    let cv = st.v.a.get(q).map_or(f64::NAN, |c| c.at(0, 0));
                    let from = if l_in && st.sided { &st.vl } else { &st.v };
                    let cd = from.a.get(q).map_or(f64::NAN, |c| c.at(1, 0));
                    if let Some(x) = mc.get_mut(q) {
                        *x = Tay::of_terms(cv, cd);
                        if self.law {
                            x.c[2] = from.a.get(q).map_or(f64::NAN, |c| c.at(2, 0));
                        }
                    }
                }
                if self.law {
                    // a varying ball: the circle it touches the envelope along, about
                    // m + k m', k = (rho1 - m) . m' / m' . m' (0d43b4c)
                    let mut dm = [Tay::<f64>::zero(); 3];
                    for (dq, mq) in dm.iter_mut().zip(mc.iter_mut()) {
                        *dq = Tay::of_terms(mq.c[1], 2.0 * mq.c[2]);
                        mq.c[2] = 0.0;
                    }
                    let mut dd = Tay::<f64>::zero();
                    let mut bd = Tay::<f64>::zero();
                    for ((&dq, &mq), &r0q) in dm.iter().zip(&mc).zip(&rho[0]) {
                        dd = dd + dq * dq;
                        bd = bd + (r0q - mq) * dq;
                    }
                    let moving = dd.c[0] > 0.0;
                    if !moving {
                        // "the balls' centres stand still"
                        return Err(SolidError::blend(
                            OP,
                            BlendFailure::SectionDegenerate(SectionDegeneracy::CentresStandStill),
                        ));
                    }
                    let kk = bd / dd;
                    for (mq, &dq) in mc.iter_mut().zip(&dm) {
                        *mq = *mq + kk * dq;
                        for c in mq.c.iter_mut().skip(2) {
                            *c = 0.0;
                        }
                    }
                }
                let [rho0, rho1] = &rho;
                let Some((h, w)) = arc_rows(rho0, rho1, &mc, o) else {
                    // "a section of the ball's circle is a half turn or more"
                    return Err(SolidError::blend(
                        OP,
                        BlendFailure::SectionDegenerate(SectionDegeneracy::ArcHalfTurn),
                    ));
                };
                for (hj, wj) in h.iter().zip(&w).take(ld) {
                    let sd = Vec3::new(hj[0].at(1), hj[1].at(1), hj[2].at(1));
                    if l_in {
                        out.d_in.push(sd);
                        out.wd_in.push(Vec3::new(wj.at(1), 0.0, 0.0));
                        continue;
                    }
                    out.v.push(Vec3::new(hj[0].at(0), hj[1].at(0), hj[2].at(0)));
                    out.d.push(sd);
                    out.w.push(Vec3::new(wj.at(0), 0.0, 0.0));
                    out.wd.push(Vec3::new(wj.at(1), 0.0, 0.0));
                }
            }
        } else if self.equal_area {
            // the station's own form (over W_0): every row W_j P_j and weight W_j, their
            // values and s-derivatives there (the form's in w(s) and the jets'), as the span
            // starting here takes them, then as the one ending here (3bc54a4)
            for l_in in [false, true] {
                let wds = if l_in { st.in_wds() } else { st.wds };
                let sf = gn_form_normalized(n, Tay::of_terms(st.w, wds));
                for j in 0..ld {
                    let mut sv = Vec3::new(0.0, 0.0, 0.0);
                    let mut sd = Vec3::new(0.0, 0.0, 0.0);
                    for (f, gf) in sf.g.iter().enumerate() {
                        for (kk, gk) in gf.iter().enumerate().take(n + 1) {
                            let c = foot(st, f, 0, kk);
                            let c1 = if l_in {
                                foot_in(st, f, 1, kk)
                            } else {
                                foot(st, f, 1, kk)
                            };
                            let g = gk.get(j).copied().unwrap_or_else(|| Tay::lift(f64::NAN));
                            sv += c * g.at(0);
                            sd = sd + c * g.at(1) + c1 * g.at(0);
                        }
                    }
                    let wj = sf.w.get(j).copied().unwrap_or_else(|| Tay::lift(f64::NAN));
                    if l_in {
                        out.d_in.push(sd);
                        out.wd_in.push(Vec3::new(wj.at(1), 0.0, 0.0));
                        continue;
                    }
                    out.v.push(sv);
                    out.d.push(sd);
                    out.w.push(Vec3::new(wj.at(0), 0.0, 0.0));
                    out.wd.push(Vec3::new(wj.at(1), 0.0, 0.0));
                }
            }
        } else {
            // one section's form: its rows are linear in the jets, so the jets carry them
            for f in 0..2 {
                for kk in 0..=n {
                    out.v.push(foot(st, f, 0, kk));
                    out.d.push(foot(st, f, 1, kk));
                    out.d_in.push(foot_in(st, f, 1, kk));
                }
            }
        }
        Ok(out)
    }

    /// The net's span between stations `a` and `b` (`ra`, `rb` their
    /// [`NetForm::station_rows`]): its homogeneous control points `W P` and weights `W`,
    /// 4 along s by [`NetForm::width`] across, `[i * width + j]`.
    pub(crate) fn span(
        &self,
        a: &GnStation,
        ra: &StationRows,
        b: &GnStation,
        rb: &StationRows,
    ) -> (Vec<Vec3>, Vec<f64>) {
        let ld = self.width();
        let ss = [a.s, b.s];
        let hermite = |va: &[Vec3], da: &[Vec3], vb: &[Vec3], db: &[Vec3], dib: &[Vec3], q| {
            let at = |x: &[Vec3]| {
                x.get(q)
                    .copied()
                    .unwrap_or(Vec3::new(f64::NAN, f64::NAN, f64::NAN))
            };
            hermite_points_sided(
                &ss,
                &[at(va), at(vb)],
                &[at(da), at(db)],
                &[at(&ra.d_in), at(dib)],
            )
        };
        let mut homog = vec![Vec3::new(0.0, 0.0, 0.0); 4 * ld];
        let mut wv = vec![0.0_f64; 4 * ld];
        if self.n == 1 || self.equal_area {
            for j in 0..ld {
                let hp = hermite(&ra.v, &ra.d, &rb.v, &rb.d, &rb.d_in, j);
                let wp = {
                    let at = |x: &[Vec3]| {
                        x.get(j)
                            .copied()
                            .unwrap_or(Vec3::new(f64::NAN, f64::NAN, f64::NAN))
                    };
                    hermite_points_sided(
                        &ss,
                        &[at(&ra.w), at(&rb.w)],
                        &[at(&ra.wd), at(&rb.wd)],
                        &[at(&ra.wd_in), at(&rb.wd_in)],
                    )
                };
                for i in 0..4 {
                    if let (Some(h), Some(w), Some(&p), Some(q)) = (
                        homog.get_mut(i * ld + j),
                        wv.get_mut(i * ld + j),
                        hp.get(i),
                        wp.get(i),
                    ) {
                        *h = p;
                        *w = q.x;
                    }
                }
            }
        } else if self.n == 0 {
            // the chord (#2486): its rows are the feet, weights 1
            for j in 0..ld {
                let hp = hermite(&ra.v, &ra.d, &rb.v, &rb.d, &rb.d_in, j);
                for i in 0..4 {
                    if let (Some(h), Some(w), Some(&p)) =
                        (homog.get_mut(i * ld + j), wv.get_mut(i * ld + j), hp.get(i))
                    {
                        *h = p;
                        *w = 1.0;
                    }
                }
            }
        } else {
            // the jets' Hermite curves, then one form's rows of them
            let n = self.n;
            let form = gn_form(n, self.thumbweight);
            let jets: Vec<Vec<Vec3>> = (0..2 * (n + 1))
                .map(|q| hermite(&ra.v, &ra.d, &rb.v, &rb.d, &rb.d_in, q))
                .collect();
            let jet = |f: usize, kk: usize, i: usize| -> Vec3 {
                jets.get(f * (n + 1) + kk)
                    .and_then(|j| j.get(i))
                    .copied()
                    .unwrap_or(Vec3::new(f64::NAN, f64::NAN, f64::NAN))
            };
            for i in 0..4 {
                for j in 0..ld {
                    let mut p = Vec3::new(0.0, 0.0, 0.0);
                    for (f, gf) in form.g.iter().enumerate() {
                        for (kk, g) in gf.iter().enumerate().take(n + 1) {
                            p += jet(f, kk, i) * g.get(j).copied().unwrap_or(f64::NAN);
                        }
                    }
                    if let (Some(h), Some(w)) = (homog.get_mut(i * ld + j), wv.get_mut(i * ld + j))
                    {
                        *h = p;
                        *w = form.w.get(j).copied().unwrap_or(f64::NAN);
                    }
                }
            }
        }
        (homog, wv)
    }
}

impl GnSectionFsg {
    /// `SmGnSectionFSG(lOrder, dThumbweight)`.
    #[must_use]
    pub const fn new(order: usize, thumbweight: f64) -> Self {
        Self {
            order,
            thumbweight,
            certified_bound: -1.0,
            certified_spans: 0,
            certifications: 0,
            halvings: 0,
            halving_budget: GN_HALVING_BUDGET,
            pieces: 0,
            short: None,
            arcs: ArcSection {
                approximate_arcs: true,
                tol_percent_radius: 0.05,
                mirror: false,
                complement: false,
            },
        }
    }

    /// The chord, order 0 (a chamfer; solidcore's, #2486): the straight section between
    /// the feet.
    #[must_use]
    pub const fn chord() -> Self {
        Self {
            order: 0,
            thumbweight: 0.0,
            certified_bound: -1.0,
            certified_spans: 0,
            certifications: 0,
            halvings: 0,
            halving_budget: GN_HALVING_BUDGET,
            pieces: 0,
            short: None,
            arcs: ArcSection {
                approximate_arcs: true,
                tol_percent_radius: 0.05,
                mirror: false,
                complement: false,
            },
        }
    }

    /// `SmGnSectionFSG(const SmArcSection & crArcs)` (3aae1c4): the order-1 section, the
    /// ball's circle, built as `arcs` says (thumbweight 0).
    #[must_use]
    pub const fn circle(arcs: ArcSection) -> Self {
        Self {
            order: 1,
            thumbweight: 0.0,
            certified_bound: -1.0,
            certified_spans: 0,
            certifications: 0,
            halvings: 0,
            halving_budget: GN_HALVING_BUDGET,
            pieces: 0,
            short: None,
            arcs,
        }
    }

    /// `IsValid`: whether an order and a thumbweight make a G^n section:
    /// `2 <= n <= GN_MAX_ORDER`, and `w < 1` (the section's weights `1 - w + w t` and
    /// `1 - w t` stay positive on [0, 1] and its reparametrizations monotone; b9d6a72) or
    /// the equal area default.
    #[must_use]
    pub fn is_valid(order: usize, thumbweight: f64) -> bool {
        (2..=GN_MAX_ORDER).contains(&order)
            && (thumbweight == GN_THUMBWEIGHT_EQUAL_AREA
                || (thumbweight.is_finite() && thumbweight < 1.0))
    }

    /// `EqualAreaThumbweight`: the w at which the order-n section between two planes
    /// meeting at the angle `alpha` (radians, the angle of the wedge the ball sits in,
    /// `0 < alpha < pi`) takes off, on the same rails, the area the ball's circle does:
    /// `r^2 (cot(alpha/2) - (pi - alpha)/2)`.
    ///
    /// With `e1`, `e2` the rails' points from the edge (`|e_i| = d = r cot(alpha/2)`), the
    /// section takes off `(1/2) d^2 sin(alpha) I(w)`, `I` the integral of `a b' - a' b`
    /// (`sm_GnAreaSum`), so `I(w) = (cot(alpha/2) - (pi - alpha)/2) / (cot(alpha/2)
    /// cos^2(alpha/2))`: with `u = (pi - alpha)/2`, half the angle between the ball's radii
    /// to its contacts, `(sin u - u cos u) / sin^3 u`. `I` falls as w rises (to 0 as w
    /// nears 1) and nears the chord's 1 as w falls, so the root is bisected on a bracket
    /// whose lower end steps down from -1 until it holds it (b9d6a72): a sharp wedge's w is
    /// well below that.
    ///
    /// # Errors
    ///
    /// `SM_ERR_INVALID_INPUT` for an order past 2..=4, an angle outside (0, pi), or a
    /// target the bracket does not reach by w = -1000 (a wedge so open or so shut that the
    /// circle takes off next to nothing, or all but the chord's area).
    ///
    /// Deviation (b8ec238): the fork's goes through the thread's memo and counts its
    /// solve; this takes no kernel, so it solves afresh and counts nothing (the same w:
    /// the memo keeps what the solve gives). No blend operation calls it.
    pub fn equal_area_thumbweight(order: usize, alpha: f64) -> Result<f64> {
        if !(alpha > 0.0 && alpha < PI) {
            return Err(SolidError::invalid_input(
                "blend::fillet_section::GnSectionFsg::equal_area_thumbweight",
                "wedge angle",
            ));
        }
        gn_equal_area_w_solve(order, 0.5 * (PI - alpha))
    }

    /// `ThumbweightAt`: the thumbweight at a station whose ball's radii to its contacts
    /// meet at the angle whose cosine is `cos_radii`: the one given, or the equal area one
    /// of the wedge `alpha = pi - (that angle)`, kept in `k`'s memo. Exact for two planes;
    /// elsewhere the section of the station's own wedge (7102bc5).
    ///
    /// # Errors
    ///
    /// Those of [`GnSectionFsg::equal_area_thumbweight`].
    pub fn thumbweight_at(&self, k: &Kernel, cos_radii: f64) -> Result<f64> {
        if self.thumbweight != GN_THUMBWEIGHT_EQUAL_AREA {
            return Ok(self.thumbweight);
        }
        gn_equal_area_w(k, self.order, 0.5 * acos_clamped(cos_radii))
    }

    /// `CreateSurface`: the blend surface between the solver's rails. The solver's faces
    /// are its offset surfaces; the section is built on the faces under them (an offset
    /// surface's base, else the surface itself). The rails and their uv curves are rebuilt
    /// on the section's stations from the same exact feet, so that the surface's
    /// boundaries are the rails.
    ///
    /// # Errors
    ///
    /// Those of `Build`.
    pub fn create_surface(
        &mut self,
        k: &Kernel,
        approx_tol_3d: f64,
        center_line: &BSplineCurve,
        rails: [&mut BSplineCurve; 2],
        surfaces: [&Surface; 2],
        uvs: [&mut BSplineCurve; 2],
    ) -> Result<Surface> {
        let [s1, s2] = surfaces;
        let (f1, f2) = (face_of(s1), face_of(s2));
        let faces = [f1.as_ref(), f2.as_ref()];
        self.build(
            k,
            center_line,
            rails,
            approx_tol_3d,
            faces,
            uvs,
            true,
            [0.0, 0.0],
            false,
            None,
            None,
        )?
        .map(|(s, _)| s)
        .ok_or_else(no_surface_built)
    }

    /// `CreateSurfaceFromCurves`: the blend surface between two rails on the faces'
    /// surfaces, about the centre line. The rails and uv curves are not changed.
    ///
    /// # Errors
    ///
    /// Those of `Build`.
    pub fn create_surface_from_curves(
        &mut self,
        k: &Kernel,
        center_line: &BSplineCurve,
        rails: [&mut BSplineCurve; 2],
        approx_tol_3d: f64,
        faces: GnFaces<'_>,
    ) -> Result<Surface> {
        let [u1, u2] = faces.uv;
        let mut uv1 = u1.clone();
        let mut uv2 = u2.clone();
        self.build(
            k,
            center_line,
            rails,
            approx_tol_3d,
            faces.surfaces,
            [&mut uv1, &mut uv2],
            false,
            [0.0, 0.0],
            false,
            None,
            None,
        )?
        .map(|(s, _)| s)
        .ok_or_else(no_surface_built)
    }

    /// `Build(..., bReplaceRails, rpFilletSurface, dRadius)` (cc08236): [`Self::build`]
    /// with the ball's radius given (`radius > 0`: the solver's offsets; 0: as the rails
    /// stand off the centre line), on the faces themselves (not offset surfaces). The
    /// order-1 section, the ball's exact circle, is built only here (the fork's circle
    /// generator calls it, cc08236).
    ///
    /// # Errors
    ///
    /// Those of `Build`.
    #[allow(clippy::too_many_arguments)]
    pub fn build_with_radius(
        &mut self,
        k: &Kernel,
        center: &BSplineCurve,
        rails: [&mut BSplineCurve; 2],
        tol: f64,
        faces: [&Surface; 2],
        uvs: [&mut BSplineCurve; 2],
        replace_rails: bool,
        radius: f64,
    ) -> Result<Surface> {
        self.build(
            k,
            center,
            rails,
            tol,
            faces,
            uvs,
            replace_rails,
            [radius, radius],
            false,
            None,
            None,
        )?
        .map(|(s, _)| s)
        .ok_or_else(no_surface_built)
    }

    /// `Build(..., TRUE, rpFilletSurface, dRadius, &bNotTheFeet)` as the fork's circle
    /// generator calls it (cc08236, 308cc40, c596548): the rails and uv curves replaced,
    /// the ball's radius given; `None` (nothing built, the rails and uv curves unchanged)
    /// where the solver's rails are not that ball's feet on the two faces: a station that
    /// does not solve from them (Newton from within the tolerance of a regular root
    /// converges), or a foot farther than `tol` from its rail (a rail held on a face's
    /// boundary while the ball rolls on its edge).
    ///
    /// # Errors
    ///
    /// Those of `Build`.
    ///
    /// `law` (0d43b4c): a ball whose radius varies, its law and leader (`radius` unused);
    /// the stations are then the solver's own and the leader's and law's knots between,
    /// and the centre line becomes the balls' centres over t with the rails.
    #[allow(clippy::too_many_arguments)]
    pub fn build_given_ball(
        &mut self,
        k: &Kernel,
        center: &mut BSplineCurve,
        rails: [&mut BSplineCurve; 2],
        tol: f64,
        faces: [&Surface; 2],
        uvs: [&mut BSplineCurve; 2],
        radius: f64,
        law: Option<&GnLawRound<'_>>,
    ) -> Result<Option<Surface>> {
        let built = self.build(
            k,
            center,
            rails,
            tol,
            faces,
            uvs,
            true,
            [radius, radius],
            true,
            law,
            None,
        )?;
        Ok(built.map(|(s, c)| {
            if let Some(c) = c {
                *center = c;
            }
            s
        }))
    }

    /// This generator proving its surface shortly: spans cut to [`GN_SHORT_FINEST`] at the
    /// finest, and the proof given up past `most` pieces enclosed.
    #[must_use]
    pub const fn proving_shortly(mut self, most: usize) -> Self {
        self.short = Some(most);
        self
    }

    /// The chord (order 0, a chamfer; solidcore's, #2486) between the feet of the point at
    /// `offsets` off the two faces, as [`Self::build_given_ball`] builds the ball's circle:
    /// the rails and uv curves replaced by the stations' feet, the surface the chamfer by
    /// its definition, `chamfer` its sizes. `None` (nothing built, the rails and uv curves
    /// unchanged) where the solver's rails are not those feet.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a generator that is not the chord; those of `Build`.
    #[allow(clippy::too_many_arguments)]
    pub fn build_chord(
        &mut self,
        k: &Kernel,
        center: &BSplineCurve,
        rails: [&mut BSplineCurve; 2],
        tol: f64,
        faces: [&Surface; 2],
        uvs: [&mut BSplineCurve; 2],
        offsets: [f64; 2],
        chamfer: ChamferDefinition,
    ) -> Result<Option<Surface>> {
        if self.order != 0 {
            return Err(SolidError::invalid_input(
                OP,
                "a chamfer is the chord, order 0",
            ));
        }
        let built = self.build(
            k,
            center,
            rails,
            tol,
            faces,
            uvs,
            true,
            offsets,
            true,
            None,
            Some(chamfer),
        )?;
        Ok(built.map(|(s, _)| s))
    }

    /// `Build`: the G^n blend surface between the rails, its stations the knots of the
    /// rails and the centre line. `replace_rails`: the rails and uv curves become the
    /// jets' own order-0 curves (the surface's boundaries). The surface's u is the rails'
    /// parameter, v the section's t, from the first rail (v = 0) to the second (v = 1).
    /// `radius` (cc08236): the ball's radius where the solver gives it (its offsets'), 0
    /// for as the rails stand off the centre line. Order 1, the ball's exact circle
    /// ([`ArcSection::is_exact_circle`]), is the rational quadratic arc between the rails
    /// (cc08236).
    #[allow(clippy::too_many_arguments)]
    fn build(
        &mut self,
        k: &Kernel,
        center: &BSplineCurve,
        rails: [&mut BSplineCurve; 2],
        tol: f64,
        faces: [&Surface; 2],
        uvs: [&mut BSplineCurve; 2],
        replace_rails: bool,
        radii: [f64; 2],
        feet_check: bool,
        law_round: Option<&GnLawRound<'_>>,
        chamfer: Option<ChamferDefinition>,
    ) -> Result<Option<Built>> {
        // a ball whose radius varies (the ball's circle only): its law r(t) and the curve
        // whose planes square to it at t hold the ball's centre (the solver's), t the
        // stations' parameter (0d43b4c)
        if law_round.is_some() && self.order != 1 {
            return Err(SolidError::invalid_input(
                OP,
                "a radius law is for the ball's circle",
            ));
        }
        let leader: &BSplineCurve = law_round.map_or(center, |l| l.leader);
        let n = self.order;
        let exact_circle = n == 1 && self.arcs.is_exact_circle();
        // the chord (#2486): a chamfer, its sizes given
        let chord = n == 0 && chamfer.is_some() && law_round.is_none();
        if !chord && !exact_circle && !Self::is_valid(n, self.thumbweight) {
            return Err(SolidError::invalid_input(
                OP,
                "the order must be 1 (the ball's circle) or 2 to 4 with a thumbweight below 1",
            ));
        }
        let [rail1, rail2] = rails;
        let (c_min, c_max) = interval(center);
        // the stations: the unique knots of the rails and the centre line; with a law, the
        // solver's own stations' t (their feet the seeds) and the leader's and the law's
        // knots between
        let mut ss: Vec<f64> = Vec::new();
        let mut law_seeds: Vec<[f64; 4]> = Vec::new(); // with a law: each station's seed
        let mut law_foot: Vec<bool> = Vec::new(); // and whether it is one of the solver's
        let mut law_cp: Vec<f64> = Vec::new(); // and then its parameter on the rails
        let (mut i_min, mut i_max) = (c_min, c_max);
        if let Some(lr) = law_round {
            // each solver's station: its t, and its feet as the solver's uv curves hold
            // them at its curve parameter (the rails' and uv curves' own, which is not t)
            let mut pts: Vec<(f64, [f64; 5])> = Vec::new();
            for p in lr.points {
                let cp = p.curve_parameter;
                let w0 = uvs[0].evaluate_point(cp)?;
                let w1 = uvs[1].evaluate_point(cp)?;
                let Some(&t) = p.user_doubles.first().filter(|t| t.is_finite()) else {
                    return Err(SolidError::blend(
                        OP,
                        BlendFailure::SectionDegenerate(SectionDegeneracy::NoLength),
                    ));
                };
                pts.push((t, [w0.x, w0.y, w1.x, w1.y, cp]));
            }
            // (std::sort by `<`)
            pts.sort_by(|a, b| a.0.total_cmp(&b.0));
            let (Some(&(t_front, _)), Some(&(t_back, _))) = (pts.first(), pts.last()) else {
                // "the round's stations have no length"
                return Err(SolidError::blend(
                    OP,
                    BlendFailure::SectionDegenerate(SectionDegeneracy::NoLength),
                ));
            };
            let has_length = t_back > t_front;
            if pts.len() < 2 || !has_length {
                // "the round's stations have no length"
                return Err(SolidError::blend(
                    OP,
                    BlendFailure::SectionDegenerate(SectionDegeneracy::NoLength),
                ));
            }
            i_min = t_front;
            i_max = t_back;
            if let Some(r) = lr.range {
                let inside = r.min() >= t_front && r.max() <= t_back && r.max() > r.min();
                if !inside {
                    // "the round's range is not within its stations"
                    return Err(SolidError::blend(
                        OP,
                        BlendFailure::SectionInputInvalid(SectionInput::RangeOutsideStations),
                    ));
                }
                i_min = r.min();
                i_max = r.max();
            }
            let law_scale = smax(1.0, i_max - i_min);
            let mut at: Vec<f64> = if lr.range.is_none() {
                pts.iter().map(|p| p.0).collect()
            } else {
                let mut at = vec![i_min, i_max];
                for p in &pts {
                    if p.0 > i_min && p.0 < i_max {
                        at.push(p.0);
                    }
                }
                at
            };
            for c in [lr.leader, lr.law] {
                for kn in c.knots(None)?.0 {
                    if kn > i_min + 1.0e-9 * law_scale && kn < i_max - 1.0e-9 * law_scale {
                        at.push(kn);
                    }
                }
            }
            at.sort_by(f64::total_cmp);
            for &aj in &at {
                if ss.last().is_some_and(|&b| aj - b <= 1.0e-9 * law_scale) {
                    continue;
                }
                // the seed: the solver's station at t, or between the two about it
                let mut kk = 0;
                while pts.get(kk + 1).is_some_and(|p| p.0 <= aj) {
                    kk += 1;
                }
                let (Some(&(tk, xk)), next) = (pts.get(kk), pts.get(kk + 1)) else {
                    return Err(SolidError::blend(
                        OP,
                        BlendFailure::Defect {
                            why: "the round has no solver's station at the parameter: there \
                                  are at least two, and the search stops on one",
                        },
                    ));
                };
                let mut x = xk;
                let foot = (tk - aj).abs() <= 1.0e-9 * law_scale;
                if let (false, Some(&(tk1, xk1))) = (foot, next) {
                    let w = (aj - tk) / (tk1 - tk);
                    for (xq, (&a, &b)) in x.iter_mut().zip(xk.iter().zip(&xk1)) {
                        *xq = (1.0 - w) * a + w * b;
                    }
                }
                ss.push(aj);
                law_seeds.push([x[0], x[1], x[2], x[3]]);
                law_foot.push(foot);
                law_cp.push(x[4]);
            }
        }
        let scale = smax(1.0, i_max - i_min);
        // the equal area thumbweight is resolved per station, from its own wedge
        let equal_area = self.thumbweight == GN_THUMBWEIGHT_EQUAL_AREA;
        for c in [center, &*rail1, &*rail2] {
            if law_round.is_some() {
                break;
            }
            let (lo, hi) = interval(c);
            if (lo - c_min).abs() > 1.0e-9 * scale || (hi - c_max).abs() > 1.0e-9 * scale {
                // "the rails and the centre line run over different intervals"
                return Err(SolidError::blend(
                    OP,
                    BlendFailure::SectionInputInvalid(SectionInput::IntervalsDiffer),
                ));
            }
            ss.extend(c.knots(None)?.0);
        }
        if law_round.is_none() {
            ss.sort_by(f64::total_cmp);
            let mut unique: Vec<f64> = Vec::new();
            for &s in &ss {
                if unique.last().is_none_or(|&b| s - b > 1.0e-9 * scale) {
                    unique.push(s);
                }
            }
            if let Some(f) = unique.first_mut() {
                *f = c_min;
            }
            if let Some(l) = unique.last_mut() {
                *l = c_max;
            }
            ss = unique;
        }
        if ss.len() < 2 {
            // "the rails have no length"
            return Err(SolidError::blend(
                OP,
                BlendFailure::SectionDegenerate(SectionDegeneracy::NoLength),
            ));
        }
        // (on the curves' own parameter: with a law it is not t, and the first station is the
        // round's start, i_min, at its parameter on the rails; a piece of a law-cornered
        // round starts inside them, where the rails' own start may be past its ball's
        // fading to a point)
        let s_first = match law_cp.first() {
            Some(&cp) if law_round.is_some() => cp,
            _ => c_min,
        };

        // the offsets and the sides, at the first station: the centre line there is the
        // ball's centre
        let mut r = [0.0_f64; 2];
        let mut side = [0.0_f64; 2];
        {
            let m = center.evaluate_point(s_first)?;
            let law_r = match law_round {
                Some(l) => l.law.evaluate_point(i_min)?.x,
                None => 0.0,
            };
            let rl: [&BSplineCurve; 2] = [&*rail1, &*rail2];
            // a held distance and angle: the centre may lie on or behind the distance's face
            // (`HeldAngle`), so a face's side is the other foot's, and its offset may be 0
            let on_angle = matches!(
                chamfer.and_then(ChamferDefinition::station_size),
                Some(StationSize::Angle(_))
            );
            let across = [
                rail2.evaluate_point(s_first)?,
                rail1.evaluate_point(s_first)?,
            ];
            let rows = r
                .iter_mut()
                .zip(side.iter_mut())
                .zip(rl)
                .zip(uvs.iter())
                .zip(faces)
                .zip(radii)
                .zip(across);
            for ((((((rf, sf), rail), uv), face), radius), across) in rows {
                let rho = rail.evaluate_point(s_first)?;
                let w = uv.evaluate_point(s_first)?;
                let nrm = unit_normal(k, face, Point2::new(w.x, w.y))?;
                if on_angle {
                    *rf = radius.abs();
                    *sf = if (across - rho).dot(nrm) >= 0.0 {
                        1.0
                    } else {
                        -1.0
                    };
                    continue;
                }
                let off = m - rho;
                // the ball's radius where the solver gives it (its offsets'), else as the
                // rails stand off
                *rf = if law_round.is_some() {
                    law_r
                } else if radius > 0.0 {
                    radius
                } else {
                    off.length()
                };
                *sf = if off.dot(nrm) >= 0.0 { 1.0 } else { -1.0 };
                let has_radius = *rf > tol;
                if !has_radius {
                    // "the ball has no radius at the rails' start"
                    return Err(SolidError::blend(
                        OP,
                        BlendFailure::SectionDegenerate(SectionDegeneracy::BallHasNoRadius),
                    ));
                }
            }
        }

        // a ball of one radius on supports of one height profile closes on the profiles'
        // parameters, so that its stations solve up to where its rails meet (with offsets
        // read from the rails' standoff the two can differ, and then the heights do not agree)
        let shared = if n == 1 && law_round.is_none() && r[0] == r[1] {
            let mut feet = Vec::new();
            for &s in &ss {
                let (w0, w1) = (uvs[0].evaluate_point(s)?, uvs[1].evaluate_point(s)?);
                feet.push([w0.x, w0.y, w1.x, w1.y]);
            }
            SharedProfile::of(k, faces, side, &feet, tol)?
        } else {
            None
        };
        let gn_law = section_law(law_round.map(|l| l.law), chamfer, shared)?;
        let gn_law = gn_law.as_ref();

        // every station's feet and their series: values and s-derivatives (sigma order
        // 1), jets to order n (the ball's circle takes the rails and the centre only;
        // with a law the centre to one order more, for the touch circle's m')
        let tr = Trunc::new(
            if law_round.is_some() { 2 } else { 1 },
            if n >= 2 { n } else { 0 },
        )?;
        let mut stations: Vec<GnStation> = Vec::new();
        for (j, &s) in ss.iter().enumerate() {
            k.check_cancelled(OP_BUILD)?;
            let seed = if law_round.is_some() {
                law_seeds.get(j).copied().ok_or_else(|| {
                    SolidError::blend(
                        OP,
                        BlendFailure::Defect {
                            why: "a station has no seed: with a law, each station's seed is \
                                  pushed with the station",
                        },
                    )
                })?
            } else {
                let w0 = uvs[0].evaluate_point(s)?;
                let w1 = uvs[1].evaluate_point(s)?;
                [w0.x, w0.y, w1.x, w1.y]
            };
            // a constant ball: the station's centre on the centre line at the same offsets
            let m = leader.evaluate_point(s)?;
            let solve_tol = 1.0e-9 * smax(1.0, m.length());
            // with a ball of a given radius or law (feet_check), a station that does not
            // solve from the solver's rails (Newton from within the tolerance of a regular
            // root converges) says the rails are not that ball's feet there (c596548)
            let series = law_series(gn_law, s, tr.s(), false)?;
            let opts = StationOptions {
                law: series.as_ref(),
                rule: gn_law.and_then(GnLaw::rule),
                top: n,
                sides: None,
                pin: None,
                before: false,
            };
            let solved =
                gn_solve_station_with(k, faces, leader, s, seed, r, side, tr, solve_tol, opts);
            let st = match solved.0 {
                Ok((st, _)) => st,
                // a cancel (#2136) is not a refused ball: it ends the operation
                Err(e @ (SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => {
                    return Err(e)
                }
                Err(_) if feet_check => return Ok(None),
                Err(e) => return Err(e),
            };
            for (f, &rf) in r.iter().enumerate() {
                let rho = foot(&st, f, 0, 0);
                // the ball's circle of a given radius: the solver's rails are this ball's
                // feet on the two faces, or the round is not their ball's (a rail held on
                // a face's boundary, the ball rolling on its edge), which the caller
                // builds otherwise (308cc40)
                if feet_check {
                    // with a law, the solver's stations' feet are (0d43b4c)
                    if law_round.is_some() && !law_foot.get(j).copied().unwrap_or(false) {
                        continue;
                    }
                    let at = if law_round.is_some() {
                        law_cp.get(j).copied().unwrap_or(f64::NAN)
                    } else {
                        s
                    };
                    let rail: &BSplineCurve = if f == 0 { rail1 } else { rail2 };
                    if rail.evaluate_point(at)?.distance(rho) > tol {
                        return Ok(None);
                    }
                    continue;
                }
                if (m.distance(rho) - rf).abs() > smax(tol, 1.0e-6 * rf) {
                    return Err(SolidError::invalid_input(
                        OP,
                        "a section of order 2 and up is built for a ball of one radius only",
                    ));
                }
            }
            stations.push(st);
        }

        // the certificate
        let mut pieces = 0;
        let mut prove = |stations, as_before| {
            self.certify(
                k,
                faces,
                leader,
                stations,
                r,
                side,
                tr,
                tol,
                equal_area,
                gn_law,
                law_round.is_some(),
                &mut pieces,
                as_before,
            )
        };
        // A chamfer on one pair of offsets that its direct proof refuses is proved by the levels
        // alone, as before there was one: what those prove is never refused. (Not one held at
        // every station: refused, it is built on one pair of offsets.)
        let again = n == 0 && gn_law.is_none() && self.short.is_none() && !k.uncertified_unnoted();
        let certified = if again {
            match prove(stations.clone(), false) {
                made @ (Ok(_)
                | Err(SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => made,
                Err(_) => prove(stations, true),
            }
        } else {
            prove(stations, false)
        };
        self.pieces = pieces;
        let (mut stations, bound, spans, [certifications, halvings]) = certified?;
        self.certified_bound = bound;
        self.certified_spans = spans;
        self.certifications = certifications;
        self.halvings = halvings;
        let ss: Vec<f64> = stations.iter().map(|st| st.s).collect();

        // each station's series on the pieces before it, for the span ending there: a
        // Hermite span interpolates the values and s-derivatives of its own pieces, which
        // the certificate bounds (3bc54a4)
        let system = StationSystem {
            faces,
            leader,
            r,
            side,
            tr,
            n,
            equal_area,
            law: gn_law,
        };
        for st in stations.iter_mut().skip(1) {
            k.check_cancelled(OP_BUILD)?;
            if !st.sided {
                system.solve_before(k, st)?;
            }
        }
        // a blend that closes on itself has one station at its seam, solved at the leader's
        // start on the pieces after it and at its end on the pieces before it. A span
        // ending at a station takes the station's values, so the end takes the start's:
        // where a support's normal differs across a knot line at the seam, the two solves
        // differ by that jump, and the net's end rows would stand apart by it
        if let [first, .., last] = stations.as_mut_slice() {
            let at = |st: &GnStation, q: usize| st.v.a.get(q).map_or(f64::NAN, |c| c.at(0, 0));
            let m0 = Vec3::new(at(first, 0), at(first, 1), at(first, 2));
            let m1 = Vec3::new(at(last, 0), at(last, 1), at(last, 2));
            // (the station solve's tolerance: within it two stations are one point)
            let same = 1.0e-9 * smax(1.0, m0.length());
            let closes = m0.distance(m1) <= same
                && (0..2).all(|f| foot(first, f, 0, 0).distance(foot(last, f, 0, 0)) <= same);
            if closes {
                for (lf, ff) in last.f.iter_mut().zip(&first.f) {
                    for (lq, fq) in lf.a.iter_mut().zip(&ff.a) {
                        for kk in 0..=n {
                            lq.set(0, kk, fq.at(0, kk));
                        }
                    }
                }
                for (lq, fq) in last.v.a.iter_mut().zip(&first.v.a) {
                    lq.set(0, 0, fq.at(0, 0));
                }
            }
        }

        let ld = section_width(n); // the section's control points across

        // the jets' Hermite curves along s, all on the stations' knots
        let (u_knots, u_mult) = hermite_knots(&ss);
        let mut jets: [Vec<Vec<Vec3>>; 2] = [Vec::new(), Vec::new()];
        for (f, jf) in jets.iter_mut().enumerate() {
            for kk in 0..=n {
                let v: Vec<Vec3> = stations.iter().map(|st| foot(st, f, 0, kk)).collect();
                let d: Vec<Vec3> = stations.iter().map(|st| foot(st, f, 1, kk)).collect();
                let d_in: Vec<Vec3> = stations.iter().map(|st| foot_in(st, f, 1, kk)).collect();
                jf.push(hermite_points_sided(&ss, &v, &d, &d_in));
            }
        }
        let jet = |f: usize, kk: usize, i: usize| -> Vec3 {
            jets.get(f)
                .and_then(|j| j.get(kk))
                .and_then(|j| j.get(i))
                .copied()
                .unwrap_or(Vec3::new(f64::NAN, f64::NAN, f64::NAN))
        };
        let lnu = jets[0].first().map_or(0, Vec::len);

        // the homogeneous control points W P and weights W, [i along s][j across], span by
        // span (a span's first row is the one before's last)
        let net_form = NetForm {
            n,
            thumbweight: self.thumbweight,
            equal_area,
            law: law_round.is_some(),
        };
        let mut rows = Vec::new();
        for st in &stations {
            k.check_cancelled(OP_BUILD)?;
            rows.push(net_form.station_rows(st)?);
        }
        let mut spans: Vec<(Vec<Vec3>, Vec<f64>)> = Vec::new();
        let ends = stations.iter().zip(&rows);
        for ((a, ra), (b, rb)) in ends.clone().zip(ends.skip(1)) {
            k.check_cancelled(OP_BUILD)?;
            spans.push(net_form.span(a, ra, b, rb));
        }
        // the feet's uv curves, the definition's seeds (below): the Hermite interpolants of
        // the stations' feet
        let uv_rows: Vec<Vec<Vec3>> = (0..2)
            .map(|f| {
                let at = |o: usize, p: &dyn Fn(&GnStation, usize, usize, usize) -> f64| {
                    stations
                        .iter()
                        .map(|st| Vec3::new(p(st, 2 * f, o, 0), p(st, 2 * f + 1, o, 0), 0.0))
                        .collect::<Vec<Vec3>>()
                };
                hermite_points_sided(&ss, &at(0, &param), &at(1, &param), &at(1, &param_in))
            })
            .collect();
        // the stations where the rails and the uv curves are all C1: there each holds the
        // knot twice, a row fewer for the same curve, the net's row to rounding (#30754); the
        // net and its certificate keep the stations' rows
        let mut double = vec![true; ss.len()];
        for cps in jets.iter().filter_map(|j| j.first()).chain(&uv_rows) {
            let row = |i: usize| cps.get(i).map(|p| [p.x, p.y, p.z, 1.0]);
            for (j, dj) in double.iter_mut().enumerate() {
                *dj = *dj && c1_at(&ss, j, &row);
            }
        }
        let (held_knots, held_mult) = hermite_knots_held(&ss, &double);
        let surface = net_of_spans(&ss, &spans, ld)?;
        // each span's own Hermite rows, which its certificate bounds against the
        // definition: at the station ending it, the values of the pieces before the
        // station, where the net's row there holds the values of the pieces after it. The
        // two differ where a support's normal differs across a knot line under a foot (by
        // about the ball's radius times that angle), and at the seam of a blend that
        // closes on itself; they are the same rows everywhere else
        let mut own_spans: Vec<(Vec<Vec3>, Vec<f64>)> = Vec::new();
        let ending = stations.iter().zip(&rows).skip(1);
        for ((a, ra), (b, rb)) in stations.iter().zip(&rows).zip(ending) {
            k.check_cancelled(OP_BUILD)?;
            let mut before = *b;
            if b.sided {
                before.x = b.xl;
                before.f = b.fl;
                before.v = b.vl;
                before.wds = b.wdsl;
            }
            let own = net_form.station_rows(&before)?;
            let mut rb_own = rb.clone();
            rb_own.v = own.v;
            rb_own.w = own.w;
            own_spans.push(net_form.span(a, ra, b, &rb_own));
        }

        // the feet's uv curves (`uv_rows`): the definition's seeds (4a10ed8), on the net's
        // knots; the rails and uv curves become them with `replace_rails`, on the held ones
        let mut seeds: Vec<BSplineCurve> = Vec::new();
        for (f, (rail, uv)) in [rail1, rail2].into_iter().zip(uvs).enumerate() {
            let uv_full = uv_rows.get(f).map_or(&[][..], Vec::as_slice);
            let uv_cps = without_double(uv_full, 1, &double);
            let dim = uv.dim;
            let seed_data = CanonicalData {
                dim,
                degree: 3,
                control_points: uv_full,
                form: BSplineCurveForm::Unspecified,
                knot_multiplicities: &u_mult,
                knots: &u_knots,
                knot_type: KnotType::Unspecified,
                weights: None,
                trim: None,
            };
            let uv_data = CanonicalData {
                control_points: &uv_cps,
                knot_multiplicities: &held_mult,
                knots: &held_knots,
                ..seed_data
            };
            // (apUV[f]->Copy, then SetCanonical on the copy)
            let mut seed = uv.clone();
            seed.set_canonical(&seed_data)?;
            seeds.push(seed);
            if replace_rails {
                let rail_cps: Vec<Point3> = (0..lnu).map(|i| jet(f, 0, i)).collect();
                let rail_cps = without_double(&rail_cps, 1, &double);
                rail.set_canonical(&CanonicalData {
                    dim: 3,
                    degree: 3,
                    control_points: &rail_cps,
                    form: BSplineCurveForm::Unspecified,
                    knot_multiplicities: &held_mult,
                    knots: &held_knots,
                    knot_type: KnotType::Unspecified,
                    weights: None,
                    trim: None,
                })?;
                uv.set_canonical(&uv_data)?;
            }
        }
        // with a law the rails now run over t: the centre line too, the balls' centres at
        // the stations (0d43b4c)
        let mut new_center: Option<BSplineCurve> = None;
        if replace_rails && law_round.is_some() {
            let mut v = Vec::new();
            let mut d = Vec::new();
            let mut d_in = Vec::new();
            for st in &stations {
                let vin = if st.sided { &st.vl } else { &st.v };
                let [x, y, z] = &st.v.a;
                let [xi, yi, zi] = &vin.a;
                v.push(Vec3::new(x.at(0, 0), y.at(0, 0), z.at(0, 0)));
                d.push(Vec3::new(x.at(1, 0), y.at(1, 0), z.at(1, 0)));
                d_in.push(Vec3::new(xi.at(1, 0), yi.at(1, 0), zi.at(1, 0)));
            }
            let cps = hermite_points_sided(&ss, &v, &d, &d_in);
            let mut c = center.clone();
            c.set_canonical(&CanonicalData {
                dim: 3,
                degree: 3,
                control_points: &cps,
                form: BSplineCurveForm::Unspecified,
                knot_multiplicities: &u_mult,
                knots: &u_knots,
                knot_type: KnotType::Unspecified,
                weights: None,
                trim: None,
            })?;
            new_center = Some(c);
        }
        // the blend by its definition on this net (4a10ed8): the faces, the ball's offsets
        // and sides, the section, the centre line as the leader the stations were solved
        // in, the seeds, the certified bound
        let (Some(seed0), Some(seed1)) = (seeds.first(), seeds.get(1)) else {
            return Err(SolidError::blend(
                OP,
                BlendFailure::Defect {
                    why: "the definition has fewer than two seeds: one is built for each of \
                          the two rails",
                },
            ));
        };
        // its bound: the certificate's, of the Hermite rows; how far the net stored (its
        // control points divided out of the rows and its weights scaled, each rounded) is
        // from them; and three floors, how far rows computed again may be (#2388)
        // (measured to each span's own rows: the certificate's bound is from those)
        let rounding = super::recertify::stored_net_distance(&surface, &own_spans, ld)?
            + 3.0 * super::recertify::precision_floor(k, faces, n as u32, &surface)?;
        let input = BlendDefinitionInput {
            supports: faces,
            sides: side,
            offsets: match chamfer {
                Some(c) => c.signed_lengths(r)?,
                None => r,
            },
            law: law_round.map(|l| l.law),
            order: n as u32,
            thumbweight: self.thumbweight,
            leader,
            seeds: [seed0, seed1],
            bound: self.certified_bound + rounding,
            chamfer,
        };
        let mut blend = ProceduralBlend::create(k, &surface, &input, |order, w| {
            Self::is_valid(order as usize, w)
        })?;
        // its bound sampled, not proved ("Certify geometry" off): marked so a reader proves it.
        // A chamfer held at every station is proved either way (T-7073): its stations are
        // solved from the feet's normals, which sampling the rails does not check
        // (a size only tried is sampled: [`Kernel::trying_size`])
        let sampled = match chamfer.and_then(ChamferDefinition::station_size) {
            None => k.uncertified(),
            Some(StationSize::Angle(_)) => k.trying_size,
            Some(StationSize::Setbacks(_)) => false,
        };
        if sampled {
            blend.mark_uncertified();
        }
        Ok(Some((Surface::from(blend), new_center)))
    }

    /// The certificate block of `Build`: a station wherever a foot crosses a knot line of
    /// its face, then each span's bound (`sm_GnCertifySpan`) at most a tenth of the
    /// tolerance, a span over it halved (a station solved at its middle) until none is.
    /// Returns the stations, the largest bound, the number of spans, and the span
    /// certifications made and spans halved. A round of halvings that would pass the budget
    /// ([`GN_HALVINGS_PER_SPAN`] per first span plus `self.halving_budget`,
    /// [`GN_HALVING_BUDGET`]), or a certificate past
    /// [`GN_MAX_STATIONS`], is refused: [`BlendFailure::NotCertified`].
    ///
    /// `as_before`: by the certificate's levels alone, without a chamfer's direct proof, what
    /// gives that up early, or the further knot lines looked for at a crossing station.
    #[allow(clippy::too_many_arguments)]
    fn certify(
        &self,
        k: &Kernel,
        faces: [&Surface; 2],
        center: &BSplineCurve,
        mut stations: Vec<GnStation>,
        r: [f64; 2],
        side: [f64; 2],
        tr: Trunc,
        tol: f64,
        equal_area: bool,
        law: Option<&GnLaw<'_>>,
        net_law: bool,
        pieces: &mut usize,
        as_before: bool,
    ) -> Result<(Vec<GnStation>, f64, usize, [usize; 2])> {
        crate::profile::profile_scope!(k, "blend::section::certify");
        // "Certify geometry" off: each span is decided by its sampled error, not proved
        // "Certify geometry" off does not skip the proof of a chamfer held at every station
        // (T-7073): sampled, its section can stand off its feet's setbacks unseen
        // An angle's is sampled where the size is only tried ([`Kernel::trying_size`]): near the
        // largest that fits one setback grows without bound, and the proof takes seconds a strip.
        let uncertified = match law {
            Some(GnLaw::EqualSetback(_)) => false,
            Some(GnLaw::HeldAngle(_)) => k.trying_size,
            _ => k.uncertified(),
        };
        let sampled_sys = StationSystem {
            faces,
            leader: center,
            r,
            side,
            tr,
            n: self.order,
            equal_area,
            law,
        };
        let sampled_form = NetForm {
            n: self.order,
            thumbweight: self.thumbweight,
            equal_area,
            law: net_law,
        };
        let mut sampled_before: std::collections::HashMap<u64, GnStation> =
            std::collections::HashMap::new();
        // the stations solved inside the spans sampled so far, by their parameter's bits
        let mut sampled_at: std::collections::HashMap<u64, GnStation> =
            std::collections::HashMap::new();
        let ([n0, n1], mut defs) = certificate_faces(k, faces, self.order, law.is_some())?;
        let any_defs = defs.faces.iter().any(Option::is_some);
        let face_n = [&n0, &n1];
        let leader = NurbsCurve::of(center)?;
        let target = 0.1 * tol;
        let solve_tol = |s: f64| -> Result<f64> {
            let m = center.evaluate_point(s)?;
            Ok(1.0e-9 * smax(1.0, m.length()))
        };
        // a station wherever a foot crosses a knot line of its face: the face is only as
        // smooth there as the knot allows, and a span's enclosures are taken on one side
        for (f, nf) in face_n.iter().enumerate() {
            let turns = faces.get(f).copied().is_some_and(may_kink);
            for c in 0..2 {
                let inner = inner_knots(nf, c);
                let mut next: Vec<GnStation> = Vec::new();
                for pair in stations.windows(2) {
                    k.check_cancelled(OP_CERTIFY)?;
                    let [a, b] = pair else { continue };
                    next.push(*a);
                    for &dk in &inner {
                        let q = 2 * f + c;
                        let xa = param(a, q, 0, 0);
                        let xb = param(b, q, 0, 0);
                        if !crosses_knot(xa, xb, dk) {
                            continue;
                        }

                        // Only a crossing station needs the interval turn test.
                        // (on the line's spans the feet's other parameter is in at either station)
                        let other = q ^ 1;
                        let turns_at = |station| {
                            k.work_counters.add_blend_knot_line_check();
                            knot_line_turns(nf, c, dk, param(station, other, 0, 0))
                        };
                        let kinks = turns && (turns_at(a) || turns_at(b));
                        // the parameter where that foot is on the knot line: the secant,
                        // kept in its bracket. Every trial station is solved on the piece
                        // the foot moves into (xb's side of the line), carried back past the
                        // line: the face is only as smooth across the line as its knot
                        // allows, so a solve that takes the piece each iterate's value is
                        // in has no fixed point once the trial is within the jump of the
                        // face's normal of the line (each piece's foot lies on the other's
                        // side), while the one piece's foot is smooth in s through it. It
                        // is that piece's foot the station keeps, the value the feet's uv
                        // curves (the definition's seeds, the rails' trims) take there: on
                        // the line to the secant's 1e-12 (1 + |k|), so that they cross it
                        // at the station and not inside a span beside it, the kink's step
                        // from it. (A curve on the face merges a crossing with its knots
                        // within 1e-12 of the face's domain size: a face whose domain lies
                        // far from 0 next to its size could still split a few 1e-12 off)
                        let after = if xb > xa { 1 } else { -1 };
                        let mut ai_after = [0_i32; 4];
                        let mut ai_before = [0_i32; 4];
                        if let (Some(x), Some(y)) = (ai_after.get_mut(q), ai_before.get_mut(q)) {
                            *x = after;
                            *y = -after;
                        }
                        if !kinks {
                            // a line the face does not turn across here (a kind smooth by
                            // type, [`may_kink`]; a knot under its degree's multiplicity,
                            // or a net G1 across it, [`knot_line_turns`]): the pieces'
                            // feet are one, and the crossing is placed as before
                            let (mut s0, mut s1, mut x0, mut x1) = (a.s, b.s, xa - dk, xb - dk);
                            let mut at: Option<GnStation> = None;
                            for _ in 0..60 {
                                k.check_cancelled(OP_CERTIFY)?;
                                let mut ds = s0 - x0 * (s1 - s0) / (x1 - x0);
                                let inside = ds > s0 && ds < s1;
                                if !inside {
                                    ds = 0.5 * (s0 + s1);
                                }
                                let t = (ds - a.s) / (b.s - a.s);
                                let mut seed = [0.0_f64; 4];
                                for (q2, sq) in seed.iter_mut().enumerate() {
                                    *sq = (1.0 - t) * param(a, q2, 0, 0) + t * param(b, q2, 0, 0);
                                }
                                // (the seed names the piece: kept on xa's side of the line)
                                if let Some(sq) = seed.get_mut(q) {
                                    *sq = if after > 0 {
                                        smin(*sq, dk)
                                    } else {
                                        smax(*sq, dk)
                                    };
                                }
                                let tol_ds = solve_tol(ds)?;
                                let st = solve_top(
                                    k,
                                    faces,
                                    center,
                                    ds,
                                    seed,
                                    r,
                                    side,
                                    tr,
                                    tol_ds,
                                    self.order,
                                    Some(ai_before),
                                    false,
                                    law,
                                )?;
                                let x = param(&st, q, 0, 0) - dk;
                                at = Some(st);
                                if x.abs() <= 1.0e-12 * (1.0 + dk.abs()) {
                                    break;
                                }
                                if (x < 0.0) == (x0 < 0.0) {
                                    s0 = ds;
                                    x0 = x;
                                } else {
                                    s1 = ds;
                                    x1 = x;
                                }
                            }
                            if let Some(st) = at {
                                // on the knot line the face's derivatives of order n + 1
                                // differ on its two sides, and with them the jets'
                                // s-derivatives: the station is solved on the piece after it
                                // (the foot moves on to xb's side) and on the piece before,
                                // for the span ending there (3bc54a4)
                                let on = [0, 1, 2, 3].map(|q2| param(&st, q2, 0, 0));
                                let tol_on = solve_tol(st.s)?;
                                let mut st = solve_top(
                                    k,
                                    faces,
                                    center,
                                    st.s,
                                    on,
                                    r,
                                    side,
                                    tr,
                                    tol_on,
                                    self.order,
                                    Some(ai_after),
                                    false,
                                    law,
                                )?;
                                st.before = ai_before;
                                next.push(st);
                            }
                            continue;
                        }
                        // (the bracket's start on that piece too: at a.s its foot is
                        // still on xa's side unless the piece crosses the line before a,
                        // a kink's step before it, which leaves no bracket. A station an
                        // earlier coordinate's pass placed keeps the pieces it was solved
                        // on, the ones after its own line)
                        let mut start = [0, 1, 2, 3].map(|q2| param(a, q2, 0, 0));
                        let mut from_sides = a.before.map(|x| -x);
                        if let (Some(sq), Some(fq)) = (start.get_mut(q), from_sides.get_mut(q)) {
                            *sq = dk;
                            *fq = after;
                        }
                        let from = solve_top(
                            k,
                            faces,
                            center,
                            a.s,
                            start,
                            r,
                            side,
                            tr,
                            solve_tol(a.s)?,
                            self.order,
                            Some(from_sides),
                            false,
                            law,
                        )?;
                        let xa_after = param(&from, q, 0, 0) - dk;
                        if (xa_after < 0.0) != (xa < dk) {
                            return Err(SolidError::blend(
                                OP_CERTIFY,
                                BlendFailure::Defect {
                                    why: "a foot's piece after a knot line crosses it before \
                                          the station before the crossing: no bracket to place \
                                          the crossing station in",
                                },
                            ));
                        }
                        let (mut s0, mut s1, mut x0, mut x1) = (a.s, b.s, xa_after, xb - dk);
                        let mut at: Option<GnStation> = None;
                        let mut placed = false;
                        for _ in 0..60 {
                            k.check_cancelled(OP_CERTIFY)?;
                            let mut ds = s0 - x0 * (s1 - s0) / (x1 - x0);
                            let inside = ds > s0 && ds < s1;
                            if !inside {
                                ds = 0.5 * (s0 + s1);
                            }
                            let t = (ds - a.s) / (b.s - a.s);
                            let mut seed = [0.0_f64; 4];
                            for (q2, sq) in seed.iter_mut().enumerate() {
                                *sq = (1.0 - t) * param(a, q2, 0, 0) + t * param(b, q2, 0, 0);
                            }
                            // (the seed names the piece: kept on xb's side of the line)
                            if let Some(sq) = seed.get_mut(q) {
                                *sq = if after > 0 {
                                    smax(*sq, dk)
                                } else {
                                    smin(*sq, dk)
                                };
                            }
                            let tol_ds = solve_tol(ds)?;
                            let st = solve_top(
                                k,
                                faces,
                                center,
                                ds,
                                seed,
                                r,
                                side,
                                tr,
                                tol_ds,
                                self.order,
                                Some(ai_after),
                                false,
                                law,
                            )?;
                            let x = param(&st, q, 0, 0) - dk;
                            at = Some(st);
                            if x.abs() <= 1.0e-12 * (1.0 + dk.abs()) {
                                placed = true;
                                break;
                            }
                            if (x < 0.0) == (x0 < 0.0) {
                                s0 = ds;
                                x0 = x;
                            } else {
                                s1 = ds;
                                x1 = x;
                            }
                        }
                        if !placed {
                            return Err(SolidError::blend(
                                OP_CERTIFY,
                                BlendFailure::Defect {
                                    why: "the secant placing a station where a foot crosses a \
                                          knot line did not reach the line in its 60 rounds",
                                },
                            ));
                        }
                        if let Some(mut st) = at {
                            // on the knot line the face's derivatives of order n + 1
                            // differ on its two sides, and with them the jets'
                            // s-derivatives: the station is the piece after's (the foot
                            // moves on to xb's side), and the span ending there takes the
                            // piece before's (`solve_before`, 3bc54a4)
                            st.before = ai_before;
                            next.push(st);
                        }
                    }
                }
                if let Some(last) = stations.last() {
                    next.push(*last);
                }
                next.sort_by(|a, b| a.s.total_cmp(&b.s));
                stations = next;
            }
        }
        // a station given on a knot line of a face (the solver's station where the trace
        // met the face's edge: the old boundary of a face's extension, which is only G1
        // there), which no pair of stations straddles, takes its sides as a crossing station
        // does, and as the definition evaluates it (`sm_FeetOnKnots`): the pieces its feet
        // move into as s grows for the span after it, solved again where they are not the
        // pieces a solve without sides took, and the pieces they come from for the span
        // ending there. Without them both spans took one side's series, and the net left the
        // definition by the jump in the face's partials across the line (2e-3 along a
        // twisted wall's side round)
        let partials = tr.s() + tr.e() + 1;
        for st in &mut stations {
            k.check_cancelled(OP_CERTIFY)?;
            if as_before && st.before.iter().any(|&q| q != 0) {
                continue;
            }
            let on = [0, 1, 2, 3].map(|q| param(st, q, 0, 0));
            let dir = [0, 1, 2, 3].map(|q| param(st, q, 1, 0));
            let (mut after, other) = feet_on_knots(k, faces, on, dir, false, partials)?;
            let (mut before, _) = feet_on_knots(k, faces, on, dir, true, partials)?;
            // (a station placed on a crossing keeps the pieces of its line, and takes those of
            // the other lines its feet are on: two faces that mirror each other are crossed at
            // the same station, and the second one's pieces were left to rounding)
            for ((a, b), &own) in after.iter_mut().zip(&mut before).zip(&st.before) {
                if own != 0 {
                    *a = -own;
                    *b = own;
                }
            }
            if before == st.before {
                continue;
            }
            if other {
                let tol_on = solve_tol(st.s)?;
                *st = solve_top(
                    k,
                    faces,
                    center,
                    st.s,
                    on,
                    r,
                    side,
                    tr,
                    tol_on,
                    self.order,
                    Some(after),
                    false,
                    law,
                )?;
            }
            st.before = before;
        }
        // the equal area thumbweight at every station, and I's enclosures on a grid over
        // their range (a little wider: the stations put in later lie between these)
        let n = self.order;
        let rr = r[0] * r[1];
        if equal_area {
            for st in &mut stations {
                gn_station_thumbweight(k, n, rr, st)?;
            }
        }
        // (made only where the round as it is would be refused, so what builds so stays)
        if uncertified {
            if let Some((joined, before)) = one_station_a_point(k, &sampled_sys, &stations, target)?
            {
                if k.joins_point_runs() {
                    k.note_joined_runs(spans_left_out(&stations, &joined));
                    stations = joined;
                    sampled_before.extend(before);
                } else {
                    k.note_point_run();
                }
            }
        }
        let mut vary = varying(n, r, &stations, equal_area);
        // a span's certificate worked out ahead ([`SpanAhead`]): without definitions to
        // enclose (whose faces keep what they solved, as the pieces worked out ahead)
        let ahead_on = !uncertified && !any_defs;
        // whether a chamfer's spans take the levels after their direct proof ([`LevelsToo`])
        let levels_too = std::sync::atomic::AtomicBool::new(false);
        let certify_ahead = |wk: &Kernel, a: &GnStation, b: &GnStation, item: &AheadItem<'_>| {
            let before = wk.blend_counts.get();
            let mut copy = equal_area.then(|| item.vary.clone());
            let mut reuse = SpanReuse {
                inherit: item.inherit,
                start: item.start,
                levels_only: as_before,
                levels_too: levels_too.load(Ordering::Relaxed),
                over_is_halved: true,
                finest: self.short.map(|_| GN_SHORT_FINEST),
                ..SpanReuse::default()
            };
            let bound = gn_certify_span_reusing(
                wk,
                face_n,
                &leader,
                faces,
                center,
                a,
                b,
                r,
                side,
                n,
                target,
                copy.as_mut(),
                law,
                None,
                &mut reuse,
            );
            SpanAhead {
                start: item.start,
                bound,
                first: reuse.first,
                never: reuse.never,
                kept: reuse.kept,
                pieces: reuse.pieces,
                vary: copy,
                counts: counts_since(before, wk.blend_counts.get()),
            }
        };
        let mut bounds = vec![-1.0_f64; stations.len().saturating_sub(1)];
        // a span's finest proved level, kept while it is over the target: its halves start
        // from its pieces (not the fork's, which certifies each half afresh)
        let mut levels: Vec<Option<Arc<CertifiedLevel>>> = vec![None; bounds.len()];
        // the certified spans each round left without a finite bound
        let mut unproved_rounds = UnprovedRounds::default();
        // the span certifications made, and the spans halved (against the budget)
        let (mut certifications, mut halvings) = (0_usize, 0_usize);
        let budget = bounds
            .len()
            .saturating_mul(GN_HALVINGS_PER_SPAN)
            .saturating_add(self.halving_budget);
        // for each span: its parent's bound (none for a span not halved from another) and how
        // many halvings in a row, itself included once certified, left a bound no better than
        // half the parent's
        let mut parents: Vec<Option<f64>> = vec![None; bounds.len()];
        let mut stalled: Vec<u32> = vec![0; bounds.len()];
        let mut levels_after = LevelsToo::default();
        // the halving rounds taken so far
        let mut rounds = 0_u32;
        loop {
            let mut all = true;
            let mut unproved = 0_usize;
            // the spans found over the target so far this round: a chamfer's proof is refused as
            // soon as they are more than the budget has halvings left for, as it would be after
            // the round
            let mut over_now = 0_usize;
            // a span's first level tried, where it inherits none (not the fork's, which
            // tries every level from 0): one coarser than the span before first proved
            let mut hint = 0_u32;
            // this round's spans to certify, with the levels they inherit, and their
            // certificates worked out ahead, beside each other
            let todo: Vec<(usize, Option<Arc<CertifiedLevel>>)> = if ahead_on {
                bounds
                    .iter()
                    .zip(&levels)
                    .enumerate()
                    .filter(|&(_, (&bj, _))| bj < 0.0)
                    .map(|(j, (_, lj))| (j, lj.clone()))
                    .collect()
            } else {
                Vec::new()
            };
            let mut ahead: BTreeMap<usize, Vec<(SpanAhead, Counted)>> = BTreeMap::new();
            let mut ahead_here = ahead_on;
            // "Certify geometry" off: this round's sampled errors worked out ahead, beside
            // each other ([`sampled_errors_ahead`])
            let mut sampled_ahead = if uncertified {
                sampled_errors_ahead(
                    k,
                    &sampled_sys,
                    &sampled_form,
                    &stations,
                    &bounds,
                    &sampled_before,
                    &sampled_at,
                )
            } else {
                BTreeMap::new()
            };
            for (j, (bj, lj)) in bounds.iter_mut().zip(levels.iter_mut()).enumerate() {
                k.check_cancelled(OP_CERTIFY)?;
                if *bj < 0.0 {
                    certifications += 1;
                    let (Some(a), Some(b)) = (stations.get(j), stations.get(j + 1)) else {
                        return Err(SolidError::blend(
                            OP,
                            BlendFailure::Defect {
                                why: "a span to certify has no station at an end: there is one \
                                      bound for each two stations",
                            },
                        ));
                    };
                    if uncertified {
                        *bj = if let Some(made) = sampled_ahead.remove(&j) {
                            k.work_counters.add_counted(&made.counted);
                            add_counts(k, &made.counts);
                            sampled_before.extend(made.before);
                            sampled_at.extend(made.solved.iter().map(|st| (st.s.to_bits(), *st)));
                            made.error?
                        } else {
                            let mut solved = Vec::new();
                            let error = sampled_span_error(
                                k,
                                &sampled_sys,
                                &sampled_form,
                                a,
                                b,
                                &mut sampled_before,
                                &sampled_at,
                                &mut solved,
                            )?;
                            sampled_at.extend(solved.iter().map(|st| (st.s.to_bits(), *st)));
                            error
                        };
                        *lj = None;
                        if let (Some(&parent), Some(count)) = (parents.get(j), stalled.get_mut(j)) {
                            let stalled_here = match parent {
                                Some(p) if p.is_finite() && bj.is_finite() => *bj > 0.5 * p,
                                _ => false,
                            };
                            *count = if stalled_here { *count + 1 } else { 0 };
                            if *bj > target && *count >= MAX_STALLED_HALVINGS {
                                return Err(SolidError::NotConverged {
                                    operation: OP_CERTIFY,
                                    iterations: rounds,
                                });
                            }
                        }
                        if *bj > target {
                            all = false;
                        }
                        continue;
                    }
                    // a bound over the target is only ever halved below, never read
                    let mut reuse = SpanReuse {
                        inherit: lj.as_deref(),
                        start: hint,
                        levels_only: as_before,
                        levels_too: levels_too.load(Ordering::Relaxed),
                        over_is_halved: true,
                        finest: self.short.map(|_| GN_SHORT_FINEST),
                        ..SpanReuse::default()
                    };
                    let reads = reuse.reads_start(a.s, b.s);
                    if ahead_here && !has_ahead(&ahead, j, hint, reads) {
                        // (with the levels on, a chamfer's spans no further ahead than may be
                        // needed to refuse it)
                        let most = if self.order == 0 && levels_too.load(Ordering::Relaxed) {
                            budget
                                .saturating_sub(halvings.saturating_add(over_now))
                                .saturating_add(1)
                                .max(crate::beside::one_round())
                        } else {
                            usize::MAX
                        };
                        ahead_here = work_ahead(
                            k,
                            &mut ahead,
                            j,
                            hint,
                            &todo,
                            most,
                            &stations,
                            &vary,
                            &certify_ahead,
                        );
                    }
                    // the span's certificate worked out ahead where it is this call's (the
                    // same start, or one the span does not read), else made here
                    let made = take_ahead(&mut ahead, j, hint, reads);
                    let first = if let Some((made, counted)) = made {
                        k.work_counters.add_counted(&counted);
                        if let Some(copy) = made.vary {
                            vary.absorb(&copy);
                        }
                        *bj = made.bound?;
                        reuse.kept = made.kept;
                        reuse.pieces = made.pieces;
                        reuse.never = made.never;
                        made.first
                    } else {
                        *bj = gn_certify_span_reusing(
                            k,
                            face_n,
                            &leader,
                            faces,
                            center,
                            a,
                            b,
                            r,
                            side,
                            self.order,
                            target,
                            if equal_area { Some(&mut vary) } else { None },
                            law,
                            if any_defs { Some(&mut defs) } else { None },
                            &mut reuse,
                        )?;
                        reuse.first
                    };
                    *pieces = pieces.saturating_add(reuse.pieces);
                    // no halving proves a span over which a contact turns back: the budget's
                    // refusal, without spending it
                    if reuse.never || self.short.is_some_and(|most| *pieces > most) {
                        return Err(SolidError::blend(
                            OP_CERTIFY,
                            BlendFailure::NotCertified {
                                halvings,
                                stations: stations.len(),
                            },
                        ));
                    }
                    if !bj.is_finite() {
                        unproved += 1;
                        let chamfer = self.order == 0 && !any_defs && self.short.is_none();
                        if chamfer
                            && levels_after.given_up(unproved, budget.saturating_sub(halvings))
                        {
                            return Err(SolidError::blend(
                                OP_CERTIFY,
                                BlendFailure::NotCertified {
                                    halvings,
                                    stations: stations.len(),
                                },
                            ));
                        }
                    }
                    // the next span's first level: one coarser than this one's first proved
                    hint = start_after(first);
                    if let (Some(&parent), Some(count)) = (parents.get(j), stalled.get_mut(j)) {
                        // only a halving between proved (finite) bounds counts: an unproved span
                        // is left to the cap on the stations, since how many halvings its proof
                        // takes is not bounded by the bound's order
                        let stalled_here = match parent {
                            Some(p) if p.is_finite() && bj.is_finite() => *bj > 0.5 * p,
                            _ => false,
                        };
                        *count = if stalled_here { *count + 1 } else { 0 };
                        if *bj > target && *count >= MAX_STALLED_HALVINGS {
                            // the halving did not converge: a typed failure, the rounds it took
                            return Err(SolidError::NotConverged {
                                operation: OP_CERTIFY,
                                iterations: rounds,
                            });
                        }
                    }
                    let within = *bj <= target;
                    *lj = if within {
                        None
                    } else {
                        reuse.kept.map(Arc::new)
                    };
                }
                let within = *bj <= target;
                if !within {
                    all = false;
                    over_now += 1;
                    if self.order == 0 && halvings.saturating_add(over_now) > budget {
                        return Err(SolidError::blend(
                            OP_CERTIFY,
                            BlendFailure::NotCertified {
                                halvings,
                                stations: stations.len(),
                            },
                        ));
                    }
                }
            }
            if all {
                break;
            }
            let judged = self.short.is_none() || rounds >= GN_SHORT_WAIT;
            if net_law && judged && unproved_rounds.stuck_after(unproved) {
                // the budget's refusal, only earlier, so a caller acts on it the same
                return Err(SolidError::blend(
                    OP_CERTIFY,
                    BlendFailure::NotCertified {
                        halvings,
                        stations: stations.len(),
                    },
                ));
            }
            // the spans this round halves (a bound that is no number is over the target)
            let over = bounds
                .iter()
                .filter(|&&bj| {
                    !matches!(
                        bj.partial_cmp(&target),
                        Some(core::cmp::Ordering::Less | core::cmp::Ordering::Equal)
                    )
                })
                .count();
            // the certificate's work budget, or the fork's stop: refused, not certified
            // ("the blend could not be certified within its tolerance")
            if halvings + over > budget || stations.len() > GN_MAX_STATIONS {
                return Err(SolidError::blend(
                    OP_CERTIFY,
                    BlendFailure::NotCertified {
                        halvings,
                        stations: stations.len(),
                    },
                ));
            }
            halvings += over;
            let mut next: Vec<GnStation> = Vec::new();
            let mut next_bounds: Vec<f64> = Vec::new();
            let mut next_levels: Vec<Option<Arc<CertifiedLevel>>> = Vec::new();
            let mut next_parents: Vec<Option<f64>> = Vec::new();
            let mut next_stalled: Vec<u32> = Vec::new();
            for (((pair, &bj), lj), &uj) in
                stations.windows(2).zip(&bounds).zip(&levels).zip(&stalled)
            {
                k.check_cancelled(OP_CERTIFY)?;
                let [a, b] = pair else { continue };
                next.push(*a);
                if bj <= target {
                    next_bounds.push(bj);
                    next_levels.push(None);
                    next_parents.push(None);
                    next_stalled.push(0);
                    continue;
                }
                let mid = 0.5 * (a.s + b.s);
                let inside = mid > a.s && mid < b.s;
                if !inside {
                    return Err(SolidError::blend(
                        OP,
                        BlendFailure::SectionDegenerate(SectionDegeneracy::SpanCannotSplit),
                    ));
                }
                // (sampled, the span's middle is solved already: the same equations from the
                // same seed)
                if let Some(st) = sampled_at.get(&mid.to_bits()) {
                    next.push(*st);
                } else {
                    let mut seed = [0.0_f64; 4];
                    for (c, sc) in seed.iter_mut().enumerate() {
                        *sc = 0.5 * (param(a, c, 0, 0) + param(b, c, 0, 0));
                    }
                    let tol_mid = solve_tol(mid)?;
                    let mut st = solve_top(
                        k, faces, center, mid, seed, r, side, tr, tol_mid, n, None, false, law,
                    )?;
                    if equal_area {
                        gn_station_thumbweight(k, n, rr, &mut st)?;
                    }
                    next.push(st);
                }
                next_bounds.push(-1.0);
                next_bounds.push(-1.0);
                next_levels.push(lj.clone());
                next_levels.push(lj.clone());
                next_parents.push(Some(bj));
                next_parents.push(Some(bj));
                next_stalled.push(uj);
                next_stalled.push(uj);
            }
            if let Some(last) = stations.last() {
                next.push(*last);
            }
            stations = next;
            bounds = next_bounds;
            levels = next_levels;
            parents = next_parents;
            stalled = next_stalled;
            rounds = rounds.saturating_add(1);
            // (set between two rounds, so every span of a round is certified alike)
            let too = !as_before && levels_after.after(rounds, unproved, halvings, budget);
            levels_too.store(too, Ordering::Relaxed);
        }
        // (sampled, each end station's series on the pieces before it are solved already:
        // `build` does not solve them again)
        for st in stations.iter_mut().skip(1) {
            if let Some(kept) = sampled_before.get(&st.s.to_bits()) {
                *st = *kept;
            }
        }
        let mut bound = 0.0_f64;
        for &b in &bounds {
            bound = smax(bound, b);
        }
        // (the fork's SM_ERR_MESSAGE report of the spans and the bound is not logged)
        let spans = bounds.len();
        Ok((stations, bound, spans, [certifications, halvings]))
    }

    /// `ContactOrderAt`: the order of contact k of this section with face `rail` (0 or 1)
    /// at the station of the centre line's parameter `s`: the power at which the section
    /// stands off the face, `c s^k`. The coefficient of `t^(n+1)` in the standoff along the
    /// face's normal `N_i` is `[(T_o(0) - rho_i) - c_i,n+1 (-1/(1 - w))^(n+1)] . N_i`:
    /// `k = n + 1` where it is not zero, `n + 2` where it is (two planes).
    ///
    /// # Errors
    ///
    /// `SM_ERR_INVALID_INPUT` for a rail past 1 or an invalid generator; those of the
    /// station solve and the evaluations.
    #[allow(clippy::too_many_arguments)]
    pub fn contact_order_at(
        &self,
        k: &Kernel,
        faces: [&Surface; 2],
        center: &BSplineCurve,
        s: f64,
        seed: [f64; 4],
        rail_points: [Point3; 2],
        rail: usize,
    ) -> Result<usize> {
        if rail > 1 || !Self::is_valid(self.order, self.thumbweight) {
            return Err(SolidError::invalid_input(OP, "ContactOrderAt"));
        }
        let n = self.order;
        let m = center.evaluate_point(s)?;
        let mut r = [0.0_f64; 2];
        let mut side = [0.0_f64; 2];
        let [u0, v0, u1, v1] = seed;
        let rows = r
            .iter_mut()
            .zip(side.iter_mut())
            .zip(faces)
            .zip(rail_points)
            .zip([[u0, v0], [u1, v1]]);
        for ((((rf, sf), face), rho), [u, v]) in rows {
            let nrm = unit_normal(k, face, Point2::new(u, v))?;
            let off = m - rho;
            *rf = off.length();
            *sf = if off.dot(nrm) >= 0.0 { 1.0 } else { -1.0 };
        }
        let tr = Trunc::new(0, n + 1)?;
        let opts = StationOptions {
            law: None,
            rule: None,
            top: n,
            sides: None,
            pin: None,
            before: false,
        };
        let (at, curves) = gn_solve_station_with(
            k,
            faces,
            center,
            s,
            seed,
            r,
            side,
            tr,
            1.0e-9 * smax(1.0, m.length()),
            opts,
        )
        .0?;
        // the thumbweight of the station's own wedge: the ball's radii to its contacts from V
        let v = Vec3::new(at.v.a[0].at(0, 0), at.v.a[1].at(0, 0), at.v.a[2].at(0, 0));
        let w = self.thumbweight_at(
            k,
            (foot(&at, 0, 0, 0) - v).dot(foot(&at, 1, 0, 0) - v) / (r[0] * r[1]),
        )?;
        let (i, o) = (rail, 1 - rail);
        let mut t_o = Vec3::new(0.0, 0.0, 0.0);
        for kk in 0..=n {
            t_o += foot(&at, o, 0, kk) * if kk % 2 == 0 { 1.0 } else { -1.0 };
        }
        let p = surface_partials(
            k,
            if i == 0 { faces[0] } else { faces[1] },
            Point2::new(param(&at, 2 * i, 0, 0), param(&at, 2 * i + 1, 0, 0)),
            1,
        )?;
        let ni = vec3(p.at(1, 0)).cross(vec3(p.at(0, 1))).unitize()?;
        let scale = det::powf(-1.0 / (1.0 - w), (n + 1) as f64);
        // the jet's n-th coefficient leaves out the face curve's tangent part tau_n: the
        // section is off the curve by -tau_n (u - 1)^n in the tangent plane at the rail,
        // which the face's normal, turning by N_1 (u - 1) along the curve, sees at order
        // n + 1 (3bc54a4)
        let at_vs =
            |v: &VSer<f64>, e: usize| Vec3::new(v.a[0].at(0, e), v.a[1].at(0, e), v.a[2].at(0, e));
        let ci = if i == 0 { &curves.c[0] } else { &curves.c[1] };
        let nci = if i == 0 { &curves.n[0] } else { &curves.n[1] };
        let cn = at_vs(ci, n);
        let tau = cn - ni * cn.dot(ni);
        let n1 = at_vs(nci, 1);
        let coef = ((t_o - foot(&at, i, 0, 0)) - foot(&at, i, 0, n + 1) * scale).dot(ni)
            - tau.dot(n1) * scale;
        let size = foot(&at, 0, 0, 0).distance(foot(&at, 1, 0, 0));
        Ok(if coef.abs() > 1.0e-9 * smax(1.0, size) {
            n + 1
        } else {
            n + 2
        })
    }
}

/// The first level a span's certificate tries after a span whose first proved level was
/// `first` (none proved: 0): one coarser, so the span is certified at the same level as the
/// one before or one coarser without the levels below.
fn start_after(first: Option<u32>) -> u32 {
    first.map_or(0, |f| f.saturating_sub(1))
}

/// A span's certificate ([`gn_certify_span_reusing`]) worked out ahead of the section
/// build's walk over a round's spans, beside the other spans', from a guess at the start
/// level the walk will give it (the walk's start for a span comes from the span before's
/// first proved level). The walk takes it only where its own call would be the same: the
/// same start, or a start the span does not read ([`SpanReuse::reads_start`]: it inherits
/// a level that covers it). Everything else the call reads is the walk's: the span's
/// stations and inherited level as the round began, and the varying thumbweight's
/// enclosures of I as a copy ([`GnVarying::absorb`] takes back what it computed; each is a
/// function of its cell alone). So the bounds, levels and failures the walk takes are those
/// it would have made itself, one span after another, whatever the threads did.
struct SpanAhead {
    /// The start level it was worked out from.
    start: u32,
    /// The span's bound, or the certificate's failure.
    bound: Result<f64>,
    /// [`SpanReuse::first`].
    first: Option<u32>,
    /// [`SpanReuse::never`].
    never: bool,
    /// [`SpanReuse::kept`].
    kept: Option<CertifiedLevel>,
    /// [`SpanReuse::pieces`].
    pieces: usize,
    /// Its copy of the varying thumbweight, where the section's varies.
    vary: Option<GnVarying>,
    /// The blend counts its worker's kernel added while working it out ([`BlendCounts`]).
    counts: BlendCounts,
}

/// One span to work out ahead: the level it inherits, the start guessed and the
/// thumbweight's enclosures of I to copy.
struct AheadItem<'a> {
    inherit: Option<&'a CertifiedLevel>,
    start: u32,
    vary: &'a GnVarying,
}

/// Whether the walk takes `made` for a span it certifies from `start` (`reads`: whether
/// the span reads its start, [`SpanReuse::reads_start`]): worked out from that start, or
/// from any where the span does not read it. Any other is not the walk's call.
fn takes(made: &SpanAhead, start: u32, reads: bool) -> bool {
    !reads || made.start == start
}

/// Span `j`'s certificate worked out ahead that the walk takes from `start` ([`takes`]);
/// the span's others are dropped (the walk passes each span once a round).
fn take_ahead(
    ahead: &mut BTreeMap<usize, Vec<(SpanAhead, Counted)>>,
    j: usize,
    start: u32,
    reads: bool,
) -> Option<(SpanAhead, Counted)> {
    ahead
        .remove(&j)?
        .into_iter()
        .find(|(made, _)| takes(made, start, reads))
}

/// Whether span `j` has a certificate worked out ahead that the walk takes from `start`
/// ([`takes`]).
fn has_ahead(
    ahead: &BTreeMap<usize, Vec<(SpanAhead, Counted)>>,
    j: usize,
    start: u32,
    reads: bool,
) -> bool {
    ahead
        .get(&j)
        .is_some_and(|m| m.iter().any(|(made, _)| takes(made, start, reads)))
}

/// Works out ahead, beside each other, span `j` from the walk's start `hint` and every
/// later span of the round (`todo`) that has no certificate worked out from its guess: the
/// walk's rule ([`start_after`]) on the span before's latest certificate, or the guess
/// before where it has none. Whether to go on working spans out ahead this round: not
/// where the helper declined ([`crate::beside::work_beside`]), which leaves the spans to
/// the walk. Each span's pieces are shared over the same workers once more, taken by those
/// with no span left ([`crate::beside::work_beside_nesting`]): a round of a few long spans no
/// longer certifies each one on a single thread. At most `most` spans at a time: the walk asks
/// again where it comes to one not worked out.
#[allow(clippy::too_many_arguments)]
fn work_ahead(
    k: &Kernel,
    ahead: &mut BTreeMap<usize, Vec<(SpanAhead, Counted)>>,
    j: usize,
    hint: u32,
    todo: &[(usize, Option<Arc<CertifiedLevel>>)],
    most: usize,
    stations: &[GnStation],
    vary: &GnVarying,
    certify: &(impl Fn(&Kernel, &GnStation, &GnStation, &AheadItem<'_>) -> SpanAhead + Sync),
) -> bool {
    let mut items: Vec<(usize, &GnStation, &GnStation, AheadItem<'_>)> = Vec::new();
    let mut guess = hint;
    for (i, inherit) in todo.iter().filter(|(i, _)| *i >= j) {
        let (Some(a), Some(b)) = (stations.get(*i), stations.get(i + 1)) else {
            continue;
        };
        let inherit = inherit.as_deref();
        let reads = SpanReuse {
            inherit,
            ..SpanReuse::default()
        }
        .reads_start(a.s, b.s);
        let made = ahead.get(i).map_or(&[][..], Vec::as_slice);
        let fits = made.iter().find(|(s, _)| takes(s, guess, reads));
        if fits.is_none() {
            if items.len() >= most {
                break;
            }
            items.push((
                *i,
                a,
                b,
                AheadItem {
                    inherit,
                    start: guess,
                    vary,
                },
            ));
        }
        if let Some((s, _)) = fits.or_else(|| made.last()) {
            guess = start_after(s.first);
        }
    }
    // (one span alone is the walk's own: made there, its pieces beside each other)
    if items.len() < 2 {
        return true;
    }
    let Some(worked) =
        crate::beside::work_beside_nesting(k, items.len(), |wk, x| match items.get(x) {
            Some((_, a, b, item)) => certify(wk, a, b, item),
            None => SpanAhead {
                start: 0,
                bound: Err(SolidError::invalid_input(
                    OP_CERTIFY,
                    "a span worked out ahead past the round's",
                )),
                first: None,
                never: false,
                kept: None,
                pieces: 0,
                vary: None,
                counts: BlendCounts::default(),
            },
        })
    else {
        return false;
    };
    // the blend counts of every span worked out, taken or not: they count the work the
    // operation did (each area sum is worked out once, in the store its copies share, by
    // whichever span asked first), as the walk's own kernel counts the spans it certifies
    for ((i, ..), made) in items.iter().zip(worked) {
        add_counts(k, &made.0.counts);
        ahead.entry(*i).or_default().push(made);
    }
    true
}

/// A span's sampled error worked out ahead ([`sampled_errors_ahead`]): what
/// [`sampled_span_error`] gave, the end station it solved for its memo, and the work it
/// counted on its worker's kernel.
struct SampledAhead {
    /// The span's sampled error, or the cancel or empty fuel tank that stopped it.
    error: Result<f64>,
    /// The memo's entries the span added (its end station's series on the pieces before it).
    before: std::collections::HashMap<u64, GnStation>,
    /// The stations it solved inside the span.
    solved: Vec<GnStation>,
    /// The kernel's work counts the span made.
    counted: Counted,
    /// The blend counts the span made.
    counts: BlendCounts,
}

/// "Certify geometry" off: the sampled errors ([`sampled_span_error`]) of a round's spans
/// still to decide (`bounds` below 0), worked out ahead on threads beside each other
/// ([`crate::beside::work_beside`]), by span. Not upstream. A span's error reads only its
/// two stations, the station system (whose memos cannot change a result) and the memo of
/// end stations solved before, which a worker is given its span's entry of, and the stations
/// the rounds before solved (`sampled`, not added to within a round): so each is the error the walk would make, bit for bit, and the walk takes them in span order, adding
/// the work of exactly those it takes. Empty where the spans are not shared (fewer than
/// two, or the helper declines): the walk then works them out itself.
fn sampled_errors_ahead(
    k: &Kernel,
    sys: &StationSystem<'_>,
    nf: &NetForm,
    stations: &[GnStation],
    bounds: &[f64],
    memo: &std::collections::HashMap<u64, GnStation>,
    sampled: &std::collections::HashMap<u64, GnStation>,
) -> BTreeMap<usize, SampledAhead> {
    let todo: Vec<usize> = bounds
        .iter()
        .enumerate()
        .filter(|&(_, &bj)| bj < 0.0)
        .map(|(j, _)| j)
        .collect();
    if todo.len() < 2 {
        return BTreeMap::new();
    }
    let worked = crate::beside::work_beside(k, todo.len(), |wk, x| {
        let start = wk.blend_counts.get();
        let mut before = std::collections::HashMap::new();
        let mut solved = Vec::new();
        let ends = todo
            .get(x)
            .and_then(|&j| Some((stations.get(j)?, stations.get(j + 1)?)));
        let error = match ends {
            Some((a, b)) => {
                let key = b.s.to_bits();
                if let Some(&st) = memo.get(&key) {
                    before.insert(key, st);
                }
                sampled_span_error(wk, sys, nf, a, b, &mut before, sampled, &mut solved)
            }
            None => Err(SolidError::invalid_input(
                OP_CERTIFY,
                "a span sampled ahead past the round's",
            )),
        };
        (
            error,
            before,
            solved,
            counts_since(start, wk.blend_counts.get()),
        )
    });
    let Some(worked) = worked else {
        return BTreeMap::new();
    };
    todo.into_iter()
        .zip(worked)
        .map(|(j, ((error, before, solved, counts), counted))| {
            (
                j,
                SampledAhead {
                    error,
                    before,
                    solved,
                    counted,
                    counts,
                },
            )
        })
        .collect()
}

/// The blend counts a worker's kernel added from `before` (its copy of the caller's, as
/// [`Kernel::metadata_view`] starts it) to `after`; the most Newton steps of one solve is
/// `after`'s.
fn counts_since(before: BlendCounts, after: BlendCounts) -> BlendCounts {
    BlendCounts {
        evaluations: after.evaluations.wrapping_sub(before.evaluations),
        solves: after.solves.wrapping_sub(before.solves),
        newton_steps: after.newton_steps.wrapping_sub(before.newton_steps),
        most_newton_steps: after.most_newton_steps,
        area_sums: after.area_sums.wrapping_sub(before.area_sums),
        area_roots: after.area_roots.wrapping_sub(before.area_roots),
        net_evaluations: after.net_evaluations.wrapping_sub(before.net_evaluations),
    }
}

/// Adds `more`, a worker's blend counts ([`counts_since`]), to `k`'s.
fn add_counts(k: &Kernel, more: &BlendCounts) {
    let mut c = k.blend_counts.get();
    c.evaluations = c.evaluations.wrapping_add(more.evaluations);
    c.solves = c.solves.wrapping_add(more.solves);
    c.newton_steps = c.newton_steps.wrapping_add(more.newton_steps);
    c.most_newton_steps = c.most_newton_steps.max(more.most_newton_steps);
    c.area_sums = c.area_sums.wrapping_add(more.area_sums);
    c.area_roots = c.area_roots.wrapping_add(more.area_roots);
    c.net_evaluations = c.net_evaluations.wrapping_add(more.net_evaluations);
    k.blend_counts.set(c);
}

#[cfg(test)]
mod tests {
    use super::super::tay::gn_area_sum;
    use super::*;
    use crate::geom::extent2d::Extent2d;
    use crate::surface::plane::Plane;

    /// The levels wait while the direct proof closes in, and are taken where it does not.
    #[test]
    fn a_chamfer_s_levels_wait_while_its_direct_proof_closes_in() {
        let taken = |unproved: &[usize], first: usize| {
            let budget = first * GN_HALVINGS_PER_SPAN + GN_HALVING_BUDGET;
            let (mut levels, mut halvings) = (LevelsToo::default(), 0);
            unproved
                .iter()
                .zip(1_u32..)
                .filter_map(|(&n, round)| {
                    halvings += n;
                    levels.after(round, n, halvings, budget).then_some(round)
                })
                .collect::<Vec<_>>()
        };
        // the run-on of a chamfer along two pipes, whose walls run together (counted on a model)
        assert_eq!(taken(&[36, 26, 28, 13], 41), [0_u32; 0]);
        // no span is proved: each round leaves twice as many, and the levels are taken from the
        // third on
        assert_eq!(taken(&[16, 32, 64, 128, 256], 16), [3, 4, 5]);
        // as many are left each round, but half the budget is spent
        assert_eq!(taken(&[20; 5], 1), [4, 5]);
        // a place no halving proves: once
        assert_eq!(taken(&[2, 1, 1, 2, 2, 1, 1, 2, 2, 2], 40), [8]);
    }

    /// The proof is given up where the levels leave over three quarters of the halves unproved too
    /// and the budget ends before halving comes down to the pieces they looked at.
    #[test]
    fn a_chamfer_s_proof_is_given_up_where_its_levels_do_not_close_in() {
        let mut levels = LevelsToo::default();
        for (round, unproved, halvings) in [(1, 16, 16), (2, 32, 48)] {
            assert!(!levels.after(round, unproved, halvings, 4000));
            assert!(!levels.given_up(2 * unproved, 0), "no levels were taken");
        }
        assert!(levels.after(3, 64, 112, 4000));
        // a quarter of the 128 halves proved: it closes in
        assert!(!levels.given_up(96, 0));
        assert!(levels.given_up(97, 3888));
        // the budget comes down to the pieces
        assert!(!levels.given_up(97, 97 * 63));
        // few spans are left to their halvings
        let few = LevelsToo {
            before: 4,
            stuck: true,
        };
        assert!(!few.given_up(8, 0));
    }

    /// #32976: the spans left unproved round by round, as measured on variable rounds. A proof
    /// that does not close in is given up after three rounds of halving that did not help, or
    /// two that nearly doubled them; one that closes is not, however many it starts from.
    #[test]
    fn a_proof_that_does_not_close_in_is_given_up() {
        let stops_after = |rounds: &[usize]| {
            let mut seen = UnprovedRounds::default();
            rounds.iter().position(|&now| seen.stuck_after(now))
        };
        for (stuck, at) in [
            // knife edges between two bars
            (&[38, 67, 133, 265, 529][..], 2),
            (&[36, 65, 116, 230, 460], 2),
            (&[33, 46, 87, 172, 344], 3),
            (&[34, 62, 89, 138, 261], 3),
            (&[5, 6, 7, 13, 25, 48], 3),
            (&[15, 2, 3, 4, 6, 9, 17, 30], 5),
            (&[23, 35, 24, 19, 12, 12, 12, 14, 19], 7),
        ] {
            assert_eq!(stops_after(stuck), Some(at), "{stuck:?}");
        }
        for closes in [
            // rims cut by notches
            &[64, 0][..],
            &[48, 0],
            // half bores and knife edges
            &[10, 0, 0, 0],
            &[22, 28, 30, 0, 0],
            &[15, 22, 14, 5, 4, 2],
            &[14, 22, 14, 10, 8, 5],
            &[17, 14, 14, 6, 4, 2, 0],
            &[22, 18, 13, 5, 2, 1, 1, 1, 1, 1],
            &[21, 16, 13, 9, 5, 4, 1, 0],
        ] {
            assert_eq!(stops_after(closes), None, "{closes:?}");
        }
    }

    /// A station at `s` whose feet run along x at `speed` (its parameters with them), 1 apart in y.
    fn station_along_x(s: f64, x: f64, speed: f64) -> GnStation {
        let line = |at: f64, by: f64| {
            let mut series = Ser::constant(at);
            series.set(1, 0, by);
            series
        };
        let still = Ser::constant(0.0);
        let foot_at = |y: f64| VSer {
            a: [line(x, speed), Ser::constant(y), still],
        };
        let feet = [foot_at(0.0), foot_at(1.0)];
        let params = [line(x, speed), still, line(x, speed), still];
        GnStation {
            s,
            x: params,
            f: feet,
            v: foot_at(0.5),
            w: f64::NAN,
            wds: f64::NAN,
            steps: 0,
            before: [0; 4],
            sided: true,
            xl: params,
            fl: feet,
            vl: foot_at(0.5),
            wdsl: f64::NAN,
        }
    }

    /// Stations on knot lines closer together than the check's pole tolerance are one point: the
    /// wall of shell-close-knot-wall.step ends in five of them, 7.7e-7 apart. They become the
    /// round's end, which comes in as the first of them does; in the middle of a round the one
    /// station also goes out as the last does. Lines farther apart than that keep their stations,
    /// and so does a run the span beside it does not carry on through.
    #[test]
    fn stations_on_lines_that_are_one_point_become_one() {
        let step = 7.7e-7;
        let xs: Vec<f64> = [0.0, 1.0, 2.0]
            .into_iter()
            .chain((1..=5).map(|i| 2.0 + f64::from(i) * step))
            .collect();
        let feet: Vec<[Point3; 2]> = xs
            .iter()
            .map(|&x| [Vec3::new(x, 0.0, 0.0), Vec3::new(x, 1.0, 0.0)])
            .collect();
        assert_eq!(point_runs(&feet), [(2, 7)]);
        let apart: Vec<[Point3; 2]> = feet.iter().map(|f| f.map(|p| p * 1.4)).collect();
        assert!(point_runs(&apart).is_empty());

        let run: Vec<GnStation> = xs
            .iter()
            .skip(2)
            .map(|&x| station_along_x(x, x, 1.0))
            .collect();
        let (head, tail) = (run[0], station_along_x(xs[7], xs[7], 1.01));
        let target = 2e-7;
        let one = joined_station(&run, &head, &tail, true, target).expect("the end");
        assert_eq!((one.s, foot(&one, 0, 0, 0).x), (xs[7], xs[7]));
        assert_eq!(foot_in(&one, 1, 0, 0).x, xs[7]);
        assert_eq!(
            (foot_in(&one, 0, 1, 0).x, param_in(&one, 2, 1, 0)),
            (1.0, 1.0)
        );
        let one = joined_station(&run, &head, &tail, false, target).expect("the middle");
        assert_eq!((one.s, foot(&one, 0, 0, 0).x), (xs[2], xs[2]));
        assert_eq!(
            (foot_in(&one, 0, 1, 0).x, foot(&one, 0, 1, 0).x),
            (1.0, 1.01)
        );

        // a round that slows by 4 percent where the wall ends: the run is on the line that comes
        // in to its last station, and 1.5e-7 off the one that goes out of its first
        let slower = station_along_x(xs[7], xs[7], 0.96);
        assert!(run_off(&run, &head, &slower, true) < 1e-12);
        let off = run_off(&run, &head, &slower, false);
        assert!((off - 0.04 * 5.0 * step).abs() < 1e-12, "{off}");

        let mut jump = run.clone();
        jump[3] = station_along_x(xs[5], xs[5] + 3e-7, 1.0);
        assert!(joined_station(&jump, &head, &tail, true, target).is_none());

        // the five spans left out; a rail cut at the wall's end keeps the first of them, one cut
        // where the run starts keeps none
        let stations: Vec<GnStation> = xs.iter().map(|&x| station_along_x(x, x, 1.0)).collect();
        let joined = vec![stations[0], stations[1], stations[7]];
        let left_out = spans_left_out(&stations, &joined);
        assert_eq!(left_out.len(), 5);
        assert_eq!(left_out[0].at, [xs[2], xs[3]]);
        for (cut, keeps) in [(xs[7], true), (xs[3], false), (xs[2], false)] {
            let mut k = Kernel::default();
            let ((), found) = k.with_point_runs_joined(true, true, |k| {
                k.note_joined_runs(left_out.clone());
                assert!(k.joined_runs_cut_off());
                let rail = BSplineCurve::create_canonical(&CanonicalData {
                    dim: 3,
                    degree: 1,
                    control_points: &[Vec3::ZERO, Vec3::new(cut, 0.0, 0.0)],
                    form: BSplineCurveForm::Unspecified,
                    knot_multiplicities: &[2, 2],
                    knots: &[0.0, cut],
                    knot_type: KnotType::Unspecified,
                    weights: None,
                    trim: None,
                })
                .unwrap();
                let rail = crate::curve::curve::Curve::from(rail);
                note_rail_keeping_a_run(k, &rail, 5e-7).unwrap();
                assert_eq!(k.joined_runs_cut_off(), !keeps);
                assert_eq!(k.stops_where_cut_off(), !keeps);
            });
            assert!(found.any);
            assert_eq!(found.kept, keeps, "cut at {cut}");
        }
        // a run that no other follows goes on without them
        let mut k = Kernel::default();
        let (stops, _) = k.with_point_runs_joined(true, false, |k| {
            k.note_joined_runs(left_out.clone());
            assert!(k.joined_runs_cut_off());
            k.stops_where_cut_off()
        });
        assert!(!stops);
    }

    /// A curved patch: one bicubic span over [0, 1] x [0, 1].
    fn dome() -> Surface {
        use crate::nurbs::math::{CPoint, NOW};
        let net: Vec<Vec<CPoint>> = (0..4_u32)
            .map(|i| {
                (0..4_u32)
                    .map(|j| {
                        let (x, y) = (f64::from(i) / 3.0, f64::from(j) / 3.0);
                        let z = 0.5 * (det::powi(x - 0.5, 2) + det::powi(y - 0.5, 2)) + 0.3 * x * y;
                        CPoint::new(x, y, z, NOW)
                    })
                    .collect()
            })
            .collect();
        let knots = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        Surface::from(BSplineSurface::from_data(3, 3, 3, 3, 7, 7, &net, &knots, &knots).unwrap())
    }

    /// Past its face's domain a section's station is solved on the surface the trace rolled
    /// the ball on: the offset's extension of its base. There the face's point with the
    /// offset distance along its normal is the ball's centre the offset gives; the base's
    /// own end span carried on is another surface, whose foot misses that centre (a
    /// curvature-continuous round run on past the open ends of two lofted sheets was refused
    /// for it).
    #[test]
    fn past_its_face_a_section_rolls_on_the_offset_s_extension() {
        let k = Kernel::default();
        let d = 0.25;
        let mut offset =
            OffsetSurface::new(&k, d, dome(), true, crate::geom::extent2d::SS_NONE).unwrap();
        offset.set_allow_extension(true);
        let past = Point2::new(1.6, 0.4);
        // the trace's ball centre there, on the offset, which extends its base to reach it
        let centre = offset.evaluate_point(&k, past).unwrap();
        let miss = |s: &Surface| -> f64 {
            let p = surface_partials(&k, s, past, 1).unwrap();
            let foot = vec3(p.at(0, 0));
            let n = vec3(p.at(1, 0)).cross(vec3(p.at(0, 1))).unitize().unwrap();
            (foot + n * d)
                .distance(centre)
                .min((foot - n * d).distance(centre))
        };
        let faced = Surface::from(offset.clone());
        let face = face_of(&faced);
        assert!(miss(&face) < 1e-9, "the extension's foot: {}", miss(&face));
        assert!(
            miss(&dome()) > 1e-2,
            "the base carried on: {}",
            miss(&dome())
        );
    }

    fn plane(x_axis: Vec3, y_axis: Vec3) -> Surface {
        Surface::from(Plane::new(
            Vec3::ZERO,
            x_axis,
            y_axis,
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(-10.0, -10.0, 10.0, 10.0),
        ))
    }

    /// `EqualAreaThumbweight` for orders 2 to 4 over wedges from 0.05 to 3.1 radians. At a square
    /// corner the section takes off what the circle does, `(1 - pi/4) r^2` (closed form).
    /// The fork's `EqualAreaThumbweight` at 7102bc5 (b9d6a72's bracket below -1, the
    /// closed-form integrand and the `sin`/`cos` target; built locally, `SMLib` and `SM_API`
    /// only, and run on these inputs): every value within 1e-12 of `1 - w`, but at order 2 on
    /// the sharpest wedge, 1.7e-11, which is its own Simpson sum's error there: the sums here are
    /// over Gauss's nodes ([`super::super::tay::AREA_NODES`]). Before b9d6a72 the sharp wedges
    /// (0.05, 0.3, 1.0) had none.
    #[test]
    fn equal_area_thumbweights_are_the_fork_s() {
        let al = [
            0.05,
            0.3,
            1.0,
            core::f64::consts::FRAC_PI_2,
            2.0,
            2.5,
            3.0,
            3.1,
        ];
        let fork: [[f64; 8]; 3] = [
            [
                -40.158432198687606,
                -5.9593132523273784,
                -1.2200674332497643,
                -0.52521240458755813,
                -0.29072725674815347,
                -0.1505880430432826,
                -0.097163726970223796,
                -0.094769962349426001,
            ],
            [
                -41.536688806991449,
                -6.1966199386802323,
                -1.299175030152564,
                -0.58094928730219575,
                -0.3385247245324452,
                -0.19361792885821072,
                -0.13837023281846145,
                -0.13589468192029808,
            ],
            [
                -42.664956195284432,
                -6.3873279899518245,
                -1.3609708400917411,
                -0.62397886337619157,
                -0.37522338561877655,
                -0.22652960634299257,
                -0.16983693311526854,
                -0.16729661577416338,
            ],
        ];
        for (n, row) in (2..=4).zip(fork) {
            for (&alpha, want) in al.iter().zip(row) {
                let got = GnSectionFsg::equal_area_thumbweight(n, alpha).unwrap();
                let near = if n == 2 && alpha < 0.1 { 3e-11 } else { 1e-12 };
                let off = (got - want).abs();
                assert!(off < near * (1.0 - want), "n {n} alpha {alpha}: {got}");
            }
        }
        for alpha in al {
            assert!(GnSectionFsg::equal_area_thumbweight(1, alpha).is_err());
            assert!(GnSectionFsg::equal_area_thumbweight(5, alpha).is_err());
        }
        assert!(GnSectionFsg::equal_area_thumbweight(2, 0.0).is_err());
        assert!(GnSectionFsg::equal_area_thumbweight(2, PI).is_err());

        // a square corner: half the integral is the area over r^2, 1 - pi/4 (closed form)
        for n in 2..=GN_MAX_ORDER {
            let w = GnSectionFsg::equal_area_thumbweight(n, core::f64::consts::FRAC_PI_2).unwrap();
            let area = 0.5 * gn_area_sum(n, w);
            assert!((area - (1.0 - PI / 4.0)).abs() < 1e-12, "n {n}: {area}");
        }

        // at a station: the radii at a right angle (cos 0) give the square corner's w; a
        // thumbweight given is kept
        let k = Kernel::default();
        let g = GnSectionFsg::new(2, GN_DEFAULT_THUMBWEIGHT);
        assert!((g.thumbweight_at(&k, 0.0).unwrap() + 0.52521240458755813_f64).abs() < 1e-12);
        assert_eq!(g.thumbweight, GN_THUMBWEIGHT_EQUAL_AREA);
        assert_eq!(
            GnSectionFsg::new(2, 0.3).thumbweight_at(&k, 0.7).unwrap(),
            0.3
        );
        // radii that coincide or oppose: no wedge
        assert!(g.thumbweight_at(&k, 1.0).is_err());
        assert!(g.thumbweight_at(&k, -1.0).is_err());
    }

    /// The marker, passed by name, selects the equal area section: its thumbweight is
    /// resolved from each station's wedge. A caller still passing the marker's value from
    /// before b9d6a72 (-2) gets an ordinary section of that fixed thumbweight instead.
    #[test]
    fn the_equal_area_marker_selects_the_equal_area_section() {
        let k = Kernel::default();
        let marked = GnSectionFsg::new(2, GN_THUMBWEIGHT_EQUAL_AREA);
        let square = GnSectionFsg::equal_area_thumbweight(2, core::f64::consts::FRAC_PI_2).unwrap();
        let sixty = GnSectionFsg::equal_area_thumbweight(2, PI / 3.0).unwrap();
        // radii at a right angle (cos 0): the square corner's; at 120 degrees: the 60 degree wedge's
        assert_eq!(
            marked.thumbweight_at(&k, 0.0).unwrap().to_bits(),
            square.to_bits()
        );
        assert!((marked.thumbweight_at(&k, -0.5).unwrap() - sixty).abs() < 1e-12);
        assert!((square - sixty).abs() > 0.1);
        assert_eq!(
            GN_DEFAULT_THUMBWEIGHT.to_bits(),
            GN_THUMBWEIGHT_EQUAL_AREA.to_bits()
        );
        // the stale value is an ordinary thumbweight, kept at every station
        let stale_marker = -2.0;
        let stale = GnSectionFsg::new(2, stale_marker);
        assert!(GnSectionFsg::is_valid(2, stale_marker));
        assert_eq!(stale.thumbweight_at(&k, 0.0).unwrap(), stale_marker);
        assert_eq!(stale.thumbweight_at(&k, -0.5).unwrap(), stale_marker);
    }

    /// The thumbweight solve gives the plain bisection's root, bit for bit, or fails with it, from
    /// walls nearly in line to walls nearly folded together.
    #[test]
    fn an_equal_area_thumbweight_is_the_plain_bisection_s() {
        let plain = |n: usize, u: f64| -> Option<f64> {
            let target = gn_target(&Tay::<f64>::lift(u)).at(0);
            let (mut lo, mut hi) = (-1.0_f64, 1.0 - 1.0e-9);
            while gn_area_sum::<f64>(n, lo) < target {
                (lo, hi) = (2.0 * lo - 1.0, lo);
                if lo < -1.0e3 {
                    return None;
                }
            }
            while hi - lo > 1.0e-15 * (1.0 - lo) {
                let mid = 0.5 * (lo + hi);
                if gn_area_sum::<f64>(n, mid) > target {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            Some(0.5 * (lo + hi))
        };
        for n in 2..=GN_MAX_ORDER {
            for u in [0.01, 0.2, 0.51, 0.8, 1.1, 1.3, 1.45, 1.53, 1.56, 1.5705] {
                assert_eq!(
                    gn_equal_area_w_solve(n, u).ok().map(f64::to_bits),
                    plain(n, u).map(f64::to_bits),
                    "order {n}, u {u}"
                );
            }
            let series = gn_area_sum(n, Tay::of_terms(-0.7, 1.0));
            assert_eq!(gn_area_series_at(n, -0.7), series);
        }
    }

    /// b8ec238 (smlib#109): each order and u is solved once, and a kept thumbweight is
    /// the solve's, bit for bit. A solve that fails is not kept.
    #[test]
    fn equal_area_thumbweights_are_solved_once_each() {
        let k = Kernel::default();
        let us = [0.3, core::f64::consts::FRAC_PI_4, 1.2];
        for _ in 0..3 {
            for n in 2..=GN_MAX_ORDER {
                for u in us {
                    let w = gn_equal_area_w(&k, n, u).unwrap();
                    assert_eq!(w.to_bits(), gn_equal_area_w_solve(n, u).unwrap().to_bits());
                }
            }
        }
        assert_eq!(k.blend_counts.get().area_roots, 9);
        assert_eq!(k.blend_w_memo.borrow().len(), 9);
        // the next u up is another root
        let next = f64::from_bits(0.3_f64.to_bits() + 1);
        let _ = gn_equal_area_w(&k, 2, next).unwrap();
        assert_eq!(k.blend_counts.get().area_roots, 10);
        // no wedge: an error each time, solved each time
        assert!(gn_equal_area_w(&k, 2, 0.0).is_err());
        assert!(gn_equal_area_w(&k, 2, 0.0).is_err());
        assert_eq!(k.blend_counts.get().area_roots, 12);
        assert_eq!(k.blend_w_memo.borrow().len(), 10);
    }

    /// b8ec238: the outermost operation scope empties the memo as it opens; a nested one
    /// keeps it, and so does the end of a scope.
    #[test]
    fn an_operation_scope_starts_the_memo_afresh() {
        let k = Kernel::default();
        let _ = gn_equal_area_w(&k, 2, 0.5).unwrap();
        {
            let _outer = OperationScope::new(&k);
            assert!(k.blend_w_memo.borrow().is_empty());
            let _ = gn_equal_area_w(&k, 2, 0.5).unwrap();
            {
                let _inner = OperationScope::new(&k);
                assert_eq!(k.blend_w_memo.borrow().len(), 1);
                let _ = gn_equal_area_w(&k, 2, 0.5).unwrap();
            }
            assert_eq!(k.blend_w_memo.borrow().len(), 1);
        }
        assert_eq!(k.blend_w_memo.borrow().len(), 1);
        assert_eq!(k.blend_counts.get().area_roots, 2);
        let _again = OperationScope::new(&k);
        assert!(k.blend_w_memo.borrow().is_empty());
    }

    #[test]
    fn valid_orders_and_thumbweights() {
        assert!(GnSectionFsg::is_valid(2, 0.0));
        assert!(GnSectionFsg::is_valid(4, 0.999));
        assert!(!GnSectionFsg::is_valid(1, 0.0));
        assert!(!GnSectionFsg::is_valid(5, 0.0));
        assert!(!GnSectionFsg::is_valid(2, 1.0));
        // the fork's b9d6a72 (its IsValid at 7102bc5, run): any finite w below 1, and the
        // equal area default 2
        assert!(GnSectionFsg::is_valid(2, -0.1));
        assert!(GnSectionFsg::is_valid(2, -1.0));
        assert!(GnSectionFsg::is_valid(2, -5.0));
        assert!(GnSectionFsg::is_valid(2, -1e300));
        assert!(GnSectionFsg::is_valid(2, -2.0));
        assert!(GnSectionFsg::is_valid(2, GN_THUMBWEIGHT_EQUAL_AREA));
        assert!(!GnSectionFsg::is_valid(2, f64::NEG_INFINITY));
        assert!(!GnSectionFsg::is_valid(2, f64::NAN));
        let g = GnSectionFsg::new(3, 0.25);
        assert_eq!(g.certified_bound, -1.0);
        assert_eq!(g.certified_spans, 0);
    }

    /// Two planes: the feet are linear in tau, so `c_i,n+1 = 0` and `T_o(0)` is the edge's
    /// point, on face i: the `t^(n+1)` coefficient vanishes and the contact is of order
    /// n + 2 on both faces (the fork's `ContactOrderAt` note), at a square corner and at
    /// 60 degrees, for every order and a thumbweight.
    #[test]
    fn two_planes_meet_the_section_at_order_n_plus_2() {
        let k = Kernel::default();
        let r = 1.5;
        let (c, s60) = (0.5_f64, 3.0_f64.sqrt() / 2.0);
        // face 1: z = 0 (normal +z); face 2: the plane through the y axis at angle a to it
        for (dir2, center) in [
            (Vec3::Z, Vec3::new(r, 0.0, r)),
            // the second face along (c, 0, s60): the ball's centre on the bisector at
            // distance r from both
            (
                Vec3::new(c, 0.0, s60),
                Vec3::new(r / det::tan(30.0_f64.to_radians()), 0.0, r),
            ),
        ] {
            let f1 = plane(Vec3::X, Vec3::Y);
            let f2 = plane(Vec3::Y, dir2);
            let leader =
                BSplineCurve::create_line_segment(3, center, center + Vec3::new(0.0, 4.0, 0.0))
                    .unwrap();
            let s = 0.5;
            let m = center + Vec3::new(0.0, 2.0, 0.0);
            let rho1 = Vec3::new(m.x, m.y, 0.0);
            // the foot on face 2 along its direction, at the centre's projection
            let t2 = m.x * dir2.x + m.z * dir2.z;
            let rho2 = Vec3::new(t2 * dir2.x, m.y, t2 * dir2.z);
            assert!(((m - rho1).length() - r).abs() < 1e-12);
            assert!(((m - rho2).length() - r).abs() < 1e-12);
            let seed = [rho1.x, rho1.y, m.y, t2];
            for n in 2..=GN_MAX_ORDER {
                for w in [0.0, 0.3] {
                    let g = GnSectionFsg::new(n, w);
                    for rail in 0..2 {
                        let order = g
                            .contact_order_at(&k, [&f1, &f2], &leader, s, seed, [rho1, rho2], rail)
                            .unwrap();
                        assert_eq!(order, n + 2, "n {n} w {w} rail {rail}");
                    }
                }
            }
        }
    }

    #[test]
    fn spans_that_are_not_the_stations_are_a_typed_failure() {
        let error = net_of_spans(&[0.0], &[(Vec::new(), Vec::new())], 3).unwrap_err();
        assert!(
            matches!(error.blend_failure(), Some(BlendFailure::Defect { .. })),
            "{error:?}"
        );
        assert_eq!(error.upstream_status(), Some(crate::error::SM_ERR));
    }

    /// The certificate's work budget ([`GN_HALVING_BUDGET`], [`GN_HALVINGS_PER_SPAN`]): the
    /// ball of radius 2 at the root of a cylinder of radius 8 standing on a plane (as in
    /// `tests/issue_2690_uv_bound_stretched_face.rs`), certified at 1e-4 after halving `h` = 29
    /// spans of its one first span (measured). With a budget of exactly `h` (`h - 15` beyond the
    /// per-span allowance) it builds the same certificate; with one less the round that would
    /// pass it is refused as not certified ([`BlendFailure::NotCertified`], status `SM_ERR`),
    /// and no fallback may swallow the refusal. On its own thread with a larger stack: the
    /// build's frames are deep for the 2 MiB of a plain `cargo test` thread.
    #[test]
    fn a_certificate_past_its_work_budget_is_refused_not_certified() {
        std::thread::Builder::new()
            .stack_size(64 << 20)
            .spawn(|| work_budget_case(1, 1e-4))
            .unwrap()
            .join()
            .unwrap();
    }

    /// #32976: a short proof builds the round to the same target, and is refused as not certified
    /// once it has enclosed more pieces than it may.
    #[test]
    fn a_short_proof_builds_the_round_or_stops_at_its_pieces() {
        std::thread::Builder::new()
            .stack_size(64 << 20)
            .spawn(|| {
                let k = Kernel::default();
                let round = |short: Option<usize>| {
                    let budget = GN_HALVING_BUDGET;
                    round_at_cylinder_root_proved(&k, 1, 1e-4, 1.0, budget, &[0.0, 1.0], short)
                };
                let shortly =
                    GnSectionFsg::circle(ArcSection::default()).proving_shortly(GN_SHORT_PIECES);
                assert_eq!(shortly.short, Some(GN_SHORT_PIECES));
                let (built, g) = round(shortly.short);
                built.unwrap();
                assert!(g.certified_bound <= 0.1 * 1e-4);
                let needed = g.pieces;
                assert!(needed > 4 && needed <= GN_SHORT_PIECES, "{needed}");
                assert!(round(Some(needed)).0.is_ok());
                let (refused, g) = round(Some(needed - 1));
                assert!(g.pieces >= needed);
                let error = refused.unwrap_err();
                assert!(
                    matches!(
                        error.blend_failure(),
                        Some(BlendFailure::NotCertified { .. })
                    ),
                    "{error:?}"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// A round that halves every first span through two full levels builds on the per-span
    /// part of the budget alone ([`GN_HALVINGS_PER_SPAN`], fifteen halvings per first span): the
    /// same ball with 15 knots inserted in its centre line (16 first spans, the same geometry)
    /// at 1e-6 halves each first span and then both its halves, 48 halvings, and builds with
    /// the fixed part [`GN_HALVING_BUDGET`] set to 0. That is the budget a round on many first
    /// spans gets past its fixed 128, so a long round needing two levels everywhere is not
    /// refused however many first spans it has (two halvings per first span would refuse it
    /// once it has more than 128).
    #[test]
    fn a_round_halving_every_first_span_twice_builds_on_the_per_span_part_alone() {
        std::thread::Builder::new()
            .stack_size(64 << 20)
            .spawn(|| {
                let (built, g) = budget_round(16, 1e-6, 1.0, 0);
                built.unwrap();
                let first = g.certified_spans - g.halvings;
                assert_eq!((first, g.halvings), (16, 3 * 16));
                assert_eq!(GN_HALVINGS_PER_SPAN, 15);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// The same round with the model and its tolerance scaled by 8 (exact in binary): the
    /// same first spans and halvings, so the budget, which counts them, does not depend on
    /// the model's size.
    #[test]
    fn a_certificate_s_work_is_the_same_for_a_model_scaled_with_its_tolerance() {
        std::thread::Builder::new()
            .stack_size(64 << 20)
            .spawn(|| {
                let (a, ga) = budget_round(1, 1e-3, 1.0, GN_HALVING_BUDGET);
                let (b, gb) = budget_round(1, 1e-3, 8.0, GN_HALVING_BUDGET);
                a.unwrap();
                b.unwrap();
                assert!(ga.halvings > 0);
                assert_eq!(
                    (ga.halvings, ga.certifications, ga.certified_spans),
                    (gb.halvings, gb.certifications, gb.certified_spans)
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// The fillet foot stays at z = 2 on the cylinder. Its knot at z = 5 is never crossed.
    #[test]
    fn a_fillet_foot_skips_the_turn_test_for_a_knot_line_it_never_crosses() {
        std::thread::Builder::new()
            .stack_size(64 << 20)
            .spawn(|| {
                let k = Kernel::default();
                let tol = 1e-3;
                let (built, section) =
                    round_at_cylinder_root(&k, 4, tol, 1.0, GN_HALVING_BUDGET, &[0.0, 0.5, 1.0]);
                assert!(built.unwrap().procedural_blend().is_some());
                assert!(section.certified_bound <= 0.1 * tol);
                assert_eq!(k.work_counters.blend_knot_line_checks(), 0);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    fn budget_round(
        knots: usize,
        tol: f64,
        scale: f64,
        budget: usize,
    ) -> (Result<Surface>, GnSectionFsg) {
        round_at_cylinder_root(&Kernel::default(), knots, tol, scale, budget, &[0.0, 1.0])
    }

    /// The ball of radius 2 on the plane z = 0 and outside a cylinder of radius 8 about the z
    /// axis, over a quarter turn, its centre line with `knots - 1` knots inserted, the model
    /// and its tolerance scaled by `scale`, certified with a fixed part `budget`.
    fn round_at_cylinder_root(
        k: &Kernel,
        knots: usize,
        tol: f64,
        scale: f64,
        budget: usize,
        wall_knots: &[f64],
    ) -> (Result<Surface>, GnSectionFsg) {
        round_at_cylinder_root_proved(k, knots, tol, scale, budget, wall_knots, None)
    }

    /// [`round_at_cylinder_root`] with the short proof's pieces.
    fn round_at_cylinder_root_proved(
        k: &Kernel,
        knots: usize,
        tol: f64,
        scale: f64,
        budget: usize,
        wall_knots: &[f64],
        short: Option<usize>,
    ) -> (Result<Surface>, GnSectionFsg) {
        use crate::geom::vector3d::Point3;
        use crate::nurbs::b_spline_curve::{BSplineCurveForm, CanonicalData, KnotType};
        use crate::nurbs::b_spline_surface::{
            BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData,
        };
        let quarter = |dim: u64, r: f64, z: f64, [ax, bx]: [f64; 2], [ay, by]: [f64; 2]| {
            let p = |x: f64, y: f64| Point3::new(ax * x + bx, ay * y + by, z);
            let w = 0.5_f64.sqrt();
            BSplineCurve::create_canonical(&CanonicalData {
                dim,
                degree: 2,
                control_points: &[p(r, 0.0), p(r, r), p(0.0, r)],
                form: BSplineCurveForm::Unspecified,
                knot_multiplicities: &[3, 3],
                knots: &[0.0, 1.0],
                knot_type: KnotType::Unspecified,
                weights: Some(&[1.0, w, 1.0]),
                trim: None,
            })
            .unwrap()
        };
        let surface = |du: usize, v_knots: &[f64], cps: &[Point3], weights: Option<&[f64]>| {
            let mut v_multiplicities = vec![1; v_knots.len()];
            v_multiplicities[0] = 2;
            *v_multiplicities.last_mut().unwrap() = 2;
            Surface::from(
                BSplineSurface::create_canonical(&CanonicalSurfaceData {
                    u_degree: du,
                    v_degree: 1,
                    control_points: cps,
                    form: BSplineSurfaceForm::Unspecified,
                    u_multiplicities: &[du + 1, du + 1],
                    v_multiplicities: &v_multiplicities,
                    u_knots: &[0.0, 1.0],
                    v_knots,
                    knot_type: KnotType::Unspecified,
                    weights,
                    uv_domain: None,
                })
                .unwrap(),
            )
        };
        let c = scale;
        let (wall, rc) = (8.0, 10.0);
        let w = 20.0 * c;
        let plate = surface(
            1,
            &[0.0, 1.0],
            &[
                Point3::new(-w, -w, 0.0),
                Point3::new(-w, w, 0.0),
                Point3::new(w, -w, 0.0),
                Point3::new(w, w, 0.0),
            ],
            None,
        );
        let (mut cps, mut ws) = (Vec::new(), Vec::new());
        let h = 0.5_f64.sqrt();
        for (p, wi) in [(wall, 0.0), (wall, wall), (0.0, wall)]
            .into_iter()
            .zip([1.0, h, 1.0])
        {
            for &v in wall_knots {
                cps.push(Point3::new(c * p.0, c * p.1, c * (10.0 * v)));
                ws.push(wi);
            }
        }
        let cylinder = surface(2, wall_knots, &cps, Some(&ws));
        let id = [1.0, 0.0];
        let mut center = quarter(3, rc * c, 2.0 * c, id, id);
        let inner: Vec<f64> = (1..knots).map(|i| i as f64 / knots as f64).collect();
        center.insert_knots(&inner).unwrap();
        let mut rail1 = quarter(3, rc * c, 0.0, id, id);
        let mut rail2 = quarter(3, wall * c, 2.0 * c, id, id);
        let mut uv1 = quarter(2, rc * c, 0.0, [0.5 / w, 0.5], [0.5 / w, 0.5]);
        let mut uv2 = BSplineCurve::create_line_segment(
            2,
            Point3::new(0.0, 0.2, 0.0),
            Point3::new(1.0, 0.2, 0.0),
        )
        .unwrap();
        let mut g = GnSectionFsg::circle(ArcSection {
            approximate_arcs: false,
            ..ArcSection::default()
        });
        assert_eq!(g.halving_budget, GN_HALVING_BUDGET);
        g.halving_budget = budget;
        g.short = short;
        let built = g.build_with_radius(
            k,
            &center,
            [&mut rail1, &mut rail2],
            tol * c,
            [&plate, &cylinder],
            [&mut uv1, &mut uv2],
            false,
            2.0 * c,
        );
        (built, g)
    }

    /// The walk takes a span's certificate worked out ahead only from the start it gives
    /// the span, where the span reads its start, and from any start where it does not
    /// (it inherits a level that covers it); the span's other certificates are dropped.
    #[test]
    fn the_walk_takes_a_span_worked_out_ahead_only_from_its_own_start() {
        let made = |start: u32, bound: f64| {
            (
                SpanAhead {
                    start,
                    bound: Ok(bound),
                    first: Some(start + 1),
                    never: false,
                    kept: None,
                    pieces: 0,
                    vary: None,
                    counts: BlendCounts::default(),
                },
                Counted::default(),
            )
        };
        let two = || BTreeMap::from([(3_usize, vec![made(0, 1.0), made(2, 2.0)])]);
        let bound = |m: Option<(SpanAhead, Counted)>| m.map(|(s, _)| s.bound.unwrap());
        let ahead = two();
        assert!(has_ahead(&ahead, 3, 2, true));
        assert!(!has_ahead(&ahead, 3, 1, true));
        assert!(has_ahead(&ahead, 3, 1, false));
        assert!(!has_ahead(&ahead, 4, 0, false));
        // its own start: that one, the others dropped
        let mut ahead = two();
        assert_eq!(bound(take_ahead(&mut ahead, 3, 2, true)), Some(2.0));
        assert!(ahead.is_empty());
        // another start: none (the walk certifies the span itself)
        let mut ahead = two();
        assert_eq!(bound(take_ahead(&mut ahead, 3, 1, true)), None);
        assert!(ahead.is_empty());
        // a span that does not read its start: the first worked out
        let mut ahead = two();
        assert_eq!(bound(take_ahead(&mut ahead, 3, 1, false)), Some(1.0));
        // another span's are not this one's
        let mut ahead = two();
        assert_eq!(bound(take_ahead(&mut ahead, 4, 0, false)), None);
        assert_eq!(ahead.len(), 1);
    }

    /// "Certify geometry" off: a round's sampled span errors worked out ahead, beside each
    /// other ([`sampled_errors_ahead`]), build what the walk builds sampling them one after
    /// another: the same stations (the surface), or the same refusal, the same largest error
    /// to the bit, the same spans, samplings and halvings, for rounds that build after
    /// halving their spans and for one the budget refuses (16 first spans at 1e-6). The walk
    /// alone is a kernel whose cancel token counts its polls, for which the helper works
    /// nothing out beside ([`crate::beside::declines`]).
    #[test]
    fn sampled_spans_worked_out_ahead_build_as_the_walk_does() {
        std::thread::Builder::new()
            .stack_size(64 << 20)
            .spawn(|| {
                let mut alone = Kernel {
                    certify_geometry: false,
                    ..Kernel::default()
                };
                alone.set_cancel_token(crate::kernel::CancelToken::after_polls(u64::MAX));
                assert!(crate::beside::declines(&alone) && alone.uncertified());
                let beside = Kernel {
                    certify_geometry: false,
                    ..Kernel::default()
                };
                if solidcore_par::threads() >= 2 {
                    assert!(!crate::beside::declines(&beside));
                }
                let mut built_halved = 0;
                for (knots, tol) in [(16, 1e-6), (3, 1e-7), (16, 1e-5), (16, 1e-4)] {
                    let walk = round_at_cylinder_root(
                        &alone,
                        knots,
                        tol,
                        1.0,
                        GN_HALVING_BUDGET,
                        &[0.0, 1.0],
                    );
                    let ahead = round_at_cylinder_root(
                        &beside,
                        knots,
                        tol,
                        1.0,
                        GN_HALVING_BUDGET,
                        &[0.0, 1.0],
                    );
                    let (sw, gw) = walk;
                    let (sa, ga) = ahead;
                    if sw.is_ok() && gw.halvings > 0 {
                        built_halved += 1;
                    }
                    assert_eq!(
                        (
                            ga.halvings,
                            ga.certifications,
                            ga.certified_spans,
                            ga.certified_bound.to_bits()
                        ),
                        (
                            gw.halvings,
                            gw.certifications,
                            gw.certified_spans,
                            gw.certified_bound.to_bits()
                        ),
                        "{knots} {tol}"
                    );
                    assert_eq!(format!("{sa:?}"), format!("{sw:?}"), "{knots} {tol}");
                }
                assert!(built_halved > 0, "no round built after halving its spans");
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// A round's spans worked out ahead, beside each other ([`SpanAhead`]), build what the
    /// walk builds certifying them one after another: the same stations (the surface), the
    /// same bound to the bit, the same spans, certifications and halvings. The walk alone is
    /// a kernel whose cancel token counts its polls, for which the helper works nothing out
    /// beside ([`crate::beside::declines`]). The ball at the root of the cylinder with 16
    /// first spans at 1e-6 halves every first span through two levels (as
    /// `a_round_halving_every_first_span_twice_builds_on_the_per_span_part_alone`): its later
    /// rounds' spans inherit their parents' levels, its first round's take their start
    /// levels from the span before.
    #[test]
    fn spans_worked_out_ahead_certify_as_the_walk_does() {
        std::thread::Builder::new()
            .stack_size(64 << 20)
            .spawn(|| {
                let mut alone = Kernel::default();
                alone.set_cancel_token(crate::kernel::CancelToken::after_polls(u64::MAX));
                assert!(crate::beside::declines(&alone));
                let beside = Kernel::default();
                if solidcore_par::threads() >= 2 {
                    assert!(!crate::beside::declines(&beside));
                }
                for (knots, tol) in [(16, 1e-6), (3, 1e-7)] {
                    let walk = round_at_cylinder_root(
                        &alone,
                        knots,
                        tol,
                        1.0,
                        GN_HALVING_BUDGET,
                        &[0.0, 1.0],
                    );
                    let ahead = round_at_cylinder_root(
                        &beside,
                        knots,
                        tol,
                        1.0,
                        GN_HALVING_BUDGET,
                        &[0.0, 1.0],
                    );
                    let (sw, gw) = (walk.0.unwrap(), walk.1);
                    let (sa, ga) = (ahead.0.unwrap(), ahead.1);
                    assert!(gw.halvings > 0, "{knots} {tol}");
                    assert_eq!(
                        (
                            ga.halvings,
                            ga.certifications,
                            ga.certified_spans,
                            ga.certified_bound.to_bits()
                        ),
                        (
                            gw.halvings,
                            gw.certifications,
                            gw.certified_spans,
                            gw.certified_bound.to_bits()
                        ),
                        "{knots} {tol}"
                    );
                    assert_eq!(format!("{sa:?}"), format!("{sw:?}"), "{knots} {tol}");
                }
            })
            .unwrap()
            .join()
            .unwrap();
    }

    fn work_budget_case(knots: usize, tol: f64) {
        let (built, g) = budget_round(knots, tol, 1.0, GN_HALVING_BUDGET);
        built.unwrap();
        let h = g.halvings;
        // some spans were halved, every final span certified once at least
        assert!(
            h > 0 && g.certifications > g.certified_spans,
            "{h} {}",
            g.certifications
        );
        // its first spans (each halving made one span more), and the fixed part of a budget
        // of exactly `h`: more halvings than the per-span allowance, so it decides
        let first = g.certified_spans - h;
        assert!(first >= knots, "{first} first spans for {knots}");
        assert!(h > GN_HALVINGS_PER_SPAN * first, "{h} on {first}");
        let exact = h - GN_HALVINGS_PER_SPAN * first;
        // the budget met exactly: the same certificate
        let (again, g2) = budget_round(knots, tol, 1.0, exact);
        again.unwrap();
        assert_eq!(
            (
                g2.halvings,
                g2.certifications,
                g2.certified_spans,
                g2.certified_bound.to_bits()
            ),
            (
                h,
                g.certifications,
                g.certified_spans,
                g.certified_bound.to_bits()
            )
        );
        // one short: the last round is refused before it starts, not certified
        let (refused, _) = budget_round(knots, tol, 1.0, exact - 1);
        let e = refused.unwrap_err();
        match e.blend_failure() {
            Some(&BlendFailure::NotCertified { halvings, stations }) => {
                assert!(halvings < h && stations > 1, "{halvings} {stations}");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR));
        assert!(e.is_unported_or_cancelled());
    }
}
