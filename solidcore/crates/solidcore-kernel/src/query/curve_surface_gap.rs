//! A proved bound on how far a curve lies from a face's surface, over the whole curve (not
//! upstream, tangency-labs/solidcraft#16508): what a construction that fits a surface to its
//! input curves records as its edges' tolerance, so the B-rep states its real construction
//! error (a sampled distance is a lower estimate of the largest one,
//! `docs/validity-and-tolerances.md` section 8).
//!
//! The curve `C(t)` is a B-spline, the surface `S` a NURBS net, and `W(t)` a B-spline of
//! parameters `(u, v, 0)` on that net, a correspondence chosen only to be close to the nearest
//! point (it is built through the nearest points of the curve's own samples). Whatever `W` is,
//! `dist(C(t), S) <= |g(t)|` for `g = C - S(W)`, because `S(W(t))` is a point of `S`. On a
//! piece `[a, b]` of the curve, `g` is within `h^2 / 8 * sup |g''|` of the chord between its two
//! end values (`h = b - a`), so
//!
//! `max over [a, b] of dist(C, S) <= max(|g(a)|, |g(b)|) + h^2 / 8 * sup |g''|`.
//!
//! The end values and `sup |g''|` are enclosed in outward-rounded interval arithmetic: the
//! curve's and `W`'s derivatives over the piece ([`curve_derivs_over`]), the surface's partials
//! over the box `W` sweeps there (`NetSurface::partials`, which cuts the box at the knot lines
//! it crosses, each part on its own polynomial piece, and refuses one crossed where the surface
//! is not continuous enough for the order asked). Because
//! `C` and `S(W)` nearly coincide, `g''` is small and the second term shrinks with the fourth
//! power of the piece, so the pieces are bisected until it no longer matters. A piece whose box
//! crosses a knot line the surface is only C^0 across (a patch corner the curve ends on) has no
//! second derivative to bound; there `g` is Lipschitz, and the piece is bounded by its larger
//! end value plus `h * sup |g'|` over the one-sided partials, bisected the same way.
//!
//! A surface that is not a NURBS net (or an analytic surface's exact net), a net whose
//! parameters are not the surface's, a box past the net's end where the surface does not
//! continue, and a piece the bisection cannot close all give `None`: the gap is then not
//! enclosed.

use crate::math::det;
use core::cell::{Cell, RefCell};
use std::collections::{btree_map::Entry, BTreeMap};

use crate::blend::fillet_section::certificate::{
    below_continuity, curve_derivs_over, curve_derivs_over_about, curve_derivs_over_centred,
    knot_cuts, partials_hull, past_one_low_line, EndContinuation, NurbsCurve,
};
use crate::blend::fillet_section::interval::Ivl;
use crate::blend::fillet_section::offset_box::{
    offset_and_base_partials_over_piece, offset_and_base_partials_over_piece_shifted,
    pw_is_far_from_origin,
};
use crate::blend::fillet_section::series::V3;
use crate::blend::fillet_section::station::{
    as_b_spline, knot, nurbs_partials, span, Nurbs, Partials,
};
use crate::curve::curve::Curve;
use crate::curve::line::Line;
use crate::geom::certificates::{lock as certificates, Certificate, Rigor};
use crate::geom::nurbs_enclosure::{
    nurbs_partials_over_piece, partials_over_piece_memo, MiddleMemo, Shift,
};
use crate::kernel::Kernel;
use crate::math::Point2;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::surface::surface::composed_trim_gap::{
    bernstein_product, bezier_part, clamped, composed_gap_bound, distinct_knots, ComposedGap,
    Refine, NEAR_RATIO_PIECES,
};
use crate::surface::surface::trim_row_gap::{
    bezier_chain, end_row, minus, norm_lower, norm_upper, point_of, psi_shift, row_lipschitz,
    row_piece_trim_gap_bound, swapped_uv,
};
use crate::surface::surface::Surface;
use crate::{Result, SolidError};

mod cone_residual;
pub(crate) mod polynomial_pieces;
mod screw_cylinder_section;

/// A direction's knot samples (parameter, spacing, span index) and its slack.
/// A direction's pieces of a box, its overshoot, and the part past a knot line taken as an
/// overshoot with the span the surface truly has there (`NetSurface::partials`).
type KnotSamples = (Vec<(f64, f64, usize)>, f64, Option<(f64, f64, usize)>);

const OP: &str = "query::curve_surface_gap";

/// The most pieces the bisection may make before the gap is called not enclosed.
pub(crate) const MAX_PIECES: usize = 1 << 15;
/// The deepest bisection of one piece.
const MAX_DEPTH: u32 = 30;

#[cfg(test)]
std::thread_local! {
    /// A test's lower depth limit for [`bisected_surface_gap_bound`] ([`with_depth_cap`]).
    static DEPTH_CAP: Cell<Option<u32>> = const { Cell::new(None) };
}

/// The deepest bisection of one piece in [`bisected_surface_gap_bound`]: [`MAX_DEPTH`], or a
/// test's cap ([`with_depth_cap`]), which stops a bisection open as the budget would.
fn surface_bisection_depth() -> u32 {
    #[cfg(test)]
    if let Some(cap) = DEPTH_CAP.with(Cell::get) {
        return cap;
    }
    MAX_DEPTH
}

/// `f` run with [`bisected_surface_gap_bound`]'s pieces stopped at depth `cap` (a test forcing
/// the stop that [`MAX_DEPTH`] and [`MAX_PIECES`] make on real input).
#[cfg(test)]
pub(crate) fn with_depth_cap<T>(cap: u32, f: impl FnOnce() -> T) -> T {
    DEPTH_CAP.with(|c| c.set(Some(cap)));
    let out = f();
    DEPTH_CAP.with(|c| c.set(None));
    out
}
/// A piece is closed once its second-order term is at most this fraction of its end values.
pub(crate) const CLOSE_RELATIVE: f64 = 1.0e-3;
/// ... or at most this absolute amount, whatever the caller's floor: below any tolerance a
/// model carries.
const CLOSE_ABSOLUTE: f64 = 1.0e-13;
/// Points of the curve the correspondence `W` passes through (their nearest points on the
/// surface): only how close `W` stays to the nearest point, so how tight the bound is, depends
/// on it, never whether it holds.
const CORRESPONDENCE_POINTS: usize = 257;
/// Pieces the bisection starts from.
const FIRST_PIECES: usize = 32;
/// The most pieces the identity-correspondence fast path in [`bound_trim_pair`] may spend
/// before falling back to [`reparametrisation`]: two full halvings of [`FIRST_PIECES`]
/// (`32 + 64 + 128 = 224`) fit within `256`.
const IDENTITY_FAST_PIECES: usize = 256;
/// Outcome of a certified trim-image gap bound ([`MovedTrimPair::bound_before`],
/// [`MovedTrimPair::bound_after`]): distinguishes a budget-stopped bisection whose evaluated
/// endpoints stayed within `enough` from a gap proved past `over` or structurally unenclosed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum TrimBoundOutcome {
    /// A proved finite upper bound at most `over`.
    Proved(f64),
    /// Proved to exceed `over`.
    ExceedsOver,
    /// Stopped by the caller's piece `budget` while every evaluated endpoint stayed within
    /// `enough`: the true gap may still lie within `over`.
    BudgetStopped,
    /// Not enclosed (not due to the piece `budget`).
    Unproved,
}

impl TrimBoundOutcome {
    /// The outcome as the kernel's certificates keep it ([`crate::geom::certificates`]): a proved
    /// bound as itself (never negative), the other outcomes as `-1`, `-2` and `-3`.
    fn to_certificate(self) -> f64 {
        match self {
            Self::Proved(bound) => bound,
            Self::ExceedsOver => -1.0,
            Self::BudgetStopped => -2.0,
            Self::Unproved => -3.0,
        }
    }

    /// The outcome [`Self::to_certificate`] kept as `value`.
    #[allow(clippy::float_cmp)] // the three codes are exact
    fn from_certificate(value: f64) -> Self {
        if value == -1.0 {
            Self::ExceedsOver
        } else if value == -2.0 {
            Self::BudgetStopped
        } else if value == -3.0 {
            Self::Unproved
        } else {
            Self::Proved(value)
        }
    }
}

/// Returns packed evaluation flags when `(surface, curve, uv)` all evaluate directly from the
/// exact NURBS data carried in [`TrimPair`], so [`bound_trim_pair`] depends on nothing outside
/// [`trim_bound_key`].
fn pure_nurbs_flags(surface: &Surface, curve: &Curve, uv: &Curve) -> Option<u64> {
    use crate::curve::curve::CurveKind;
    use crate::nurbs::b_spline_surface::BSplineSurfaceForm;
    use crate::surface::surface::SurfaceKind;

    let s_base = match surface.kind() {
        SurfaceKind::BSpline(s) => s,
        SurfaceKind::BallPatch(s) => s.net(),
        SurfaceKind::Sphere(s) => s.base().base(),
        SurfaceKind::Torus(s) => s.base().base(),
        SurfaceKind::SurfOfRevolution(s) => s.base(),
        SurfaceKind::SurfOfExtrusion(s) => s.base(),
        _ => return None,
    };
    s_base.gw_nurb()?;
    let curve_oob = |c: &Curve| match c.kind() {
        CurveKind::BSpline(b) => Some(b.is_out_of_bounds_enabled()),
        CurveKind::Ellipse(e) => Some(e.base().is_out_of_bounds_enabled()),
        CurveKind::Hyperbola(h) => Some(h.base().is_out_of_bounds_enabled()),
        CurveKind::Parabola(p) => Some(p.base().is_out_of_bounds_enabled()),
        _ => None,
    };
    let c_oob = curve_oob(curve)?;
    let w_oob = curve_oob(uv)?;
    let s_poly = s_base.form() == BSplineSurfaceForm::Polynomial;
    Some(
        u64::from(s_base.is_out_of_bounds_enabled())
            | (u64::from(c_oob) << 1)
            | (u64::from(w_oob) << 2)
            | (u64::from(s_poly) << 3),
    )
}

/// What decides how a [`bound_trim_pair`] call evaluates its surface, curve and trim, besides
/// the [`TrimPair`] data its key holds bit for bit ([`trim_bound_key`]).
#[derive(Clone, Copy)]
enum PairEvaluation {
    /// All three evaluate from the pair's own NURBS data, with these flags
    /// ([`pure_nurbs_flags`], below `2^4`).
    Nurbs(u64),
    /// Not upstream (#22596): the content digests ([`crate::geom::content`]) of the surface,
    /// the curve and the trim, for a pair whose surface or curves evaluate from more than
    /// that data (a cone's or a cylinder's analytic definition): the bound evaluates them
    /// when it fits its reparametrisation ([`reparametrisation`]), and two pairs with equal
    /// data and equal digests evaluate alike bit for bit.
    Content([crate::geom::content::ContentId; 3]),
}

impl PairEvaluation {
    /// The pair's evaluation as [`trim_bound_key`] keys it: [`pure_nurbs_flags`] where they
    /// apply, otherwise the three content digests, `None` where one has none (the bound is
    /// then not kept).
    fn of(surface: &Surface, curve: &Curve, uv: &Curve) -> Option<Self> {
        if let Some(flags) = pure_nurbs_flags(surface, curve, uv) {
            return Some(Self::Nurbs(flags));
        }
        Some(Self::Content([
            surface.content_id()?,
            curve.content_id()?,
            uv.content_id()?,
        ]))
    }
}

/// The key a [`bound_trim_pair`] call over `range` with net-to-surface residual `residual` is
/// kept under in the kernel's certificates ([`crate::geom::certificates::Proof::TrimImageGap`]):
/// the digest of every bit the bound reads (the pair's data, the bound's parameters, how the
/// parameters correspond, and the evaluation's flags or digests; the net by its digest,
/// [`TrimPair::net_digest`]). `end_row` is whether the surface may take the end-row proof
/// ([`trim_on_exact_end_row`]): the net is the one [`Nurbs::of`] gives, with nearby knots
/// grouped, so two surfaces whose stored knots group alike share it, and only the one stored
/// with the net's own knots takes that proof. `None` for a net carrying a cone apex, a failed
/// fallible reservation, or a kernel that keeps no memo.
#[allow(clippy::too_many_arguments, clippy::fn_params_excessive_bools)]
fn trim_bound_key(
    k: &Kernel,
    correspondence: Correspondence,
    pair: &TrimPair,
    [r0, r1]: [f64; 2],
    residual: f64,
    floor: f64,
    [enough, over]: [f64; 2],
    budget: Option<usize>,
    collapse_unproved: bool,
    any_within_enough: bool,
    leap: bool,
    verdict: bool,
    end_row: bool,
    evaluation: PairEvaluation,
) -> Option<crate::geom::content::ContentId> {
    if pair.net.ends.apex.is_some() {
        return None;
    }
    let cn = &pair.cn;
    let wn = &pair.wn;
    let floats =
        cn.u.len()
            .checked_add(cn.pw.len())?
            .checked_add(wn.u.len())?
            .checked_add(wn.pw.len())?;
    // (the digests' words, and a flag bit above the NURBS flags' four that tells the two kinds
    // of key apart)
    let (eval_flags, digests) = match evaluation {
        PairEvaluation::Nurbs(flags) => (flags, None),
        PairEvaluation::Content(ids) => (1 << 4, Some(ids)),
    };
    let mut header = if pair.net.offset.is_some() { 21 } else { 19 };
    if digests.is_some() {
        header += 6;
    }
    let cap = floats.checked_add(header)?;
    let mut bits = Vec::new();
    bits.try_reserve_exact(cap).ok()?;
    let flags = u64::from(pair.net.ends.u)
        | (u64::from(pair.net.ends.v) << 1)
        | (u64::from(pair.net.offset.is_some()) << 2)
        | (u64::from(budget.is_some()) << 3)
        | (u64::from(collapse_unproved) << 4)
        | (u64::from(any_within_enough) << 5)
        | (u64::from(correspondence == Correspondence::SameParameter) << 6)
        | (eval_flags << 7)
        | (u64::from(leap) << 12)
        | (u64::from(verdict) << 13)
        | (u64::from(end_row) << 14)
        // (a moved pair's outcome past the cutoffs is not its bound: [`bound_trim_pair`])
        | (u64::from(pair.grid_residual.is_some()) << 15);
    bits.extend([
        r0.to_bits(),
        r1.to_bits(),
        pair.c_slack.to_bits(),
        residual.to_bits(),
        floor.to_bits(),
        enough.to_bits(),
        over.to_bits(),
        u64::try_from(budget.unwrap_or(0)).ok()?,
        flags,
    ]);
    if let Some(off) = pair.net.offset {
        bits.extend([off.lo.to_bits(), off.hi.to_bits()]);
    }
    if let Some(ids) = digests {
        for id in ids {
            // (a `u128` as its low and high words: the casts keep each half's bits)
            bits.extend([id as u64, (id >> 64) as u64]);
        }
    }
    let push_curve = |bits: &mut Vec<u64>, c: &NurbsCurve| -> Option<()> {
        bits.extend([
            u64::try_from(c.p).ok()?,
            u64::try_from(c.n).ok()?,
            u64::try_from(c.u.len()).ok()?,
            u64::try_from(c.pw.len()).ok()?,
        ]);
        bits.extend(c.u.iter().copied().map(f64::to_bits));
        bits.extend(c.pw.iter().copied().map(f64::to_bits));
        Some(())
    };
    push_curve(&mut bits, cn)?;
    push_curve(&mut bits, wn)?;
    // (the net by its digest, every word of it, made once per surface: a helix trim's flank
    // net holds every turn, and each trim on it wrote all of them)
    let net_id = pair.net_digest?;
    bits.extend([net_id as u64, (net_id >> 64) as u64]);
    crate::geom::certificates::key(
        k,
        crate::geom::certificates::Proof::TrimImageGap,
        false,
        |d| {
            for &word in &bits {
                d.u64(word);
            }
            Some(())
        },
    )
}

/// The digest of every word of `net` (its degrees, counts, knots and homogeneous control
/// points, bit for bit) that [`trim_bound_key`] keys a bound by.
fn net_digest(net: &Nurbs) -> crate::geom::content::ContentId {
    let mut d = crate::geom::content::Digest::new();
    d.tag(0x7E7D);
    d.usize(net.p);
    d.usize(net.q);
    d.usize(net.nu);
    d.usize(net.nv);
    d.f64s(&net.u);
    d.f64s(&net.v);
    d.f64s(&net.pw);
    d.finish()
}

/// The identity reparametrisation `ψ(s) = s` over `[r0, r1]` (degree 1, two control points,
/// no interior knots).
fn identity_psi([r0, r1]: [f64; 2]) -> NurbsCurve {
    NurbsCurve {
        p: 1,
        n: 2,
        u: vec![r0, r0, r1, r1],
        pw: vec![r0, 0.0, 0.0, 1.0, r1, 0.0, 0.0, 1.0],
    }
}

/// Whether `psi` is the identity over its domain `[lo, hi]`: of degree 1 with two control
/// points of weight 1 whose values are `lo` and `hi` ([`identity_psi`]). Then
/// `ψ(s) = ((hi - s) lo + (s - lo) hi) / (hi - lo) = s` exactly, whatever built it.
fn is_identity(psi: &NurbsCurve) -> bool {
    let (&[lo, lo_again, hi_again, hi], &[first, _, _, w0, last, _, _, w1]) =
        (psi.u.as_slice(), psi.pw.as_slice())
    else {
        return false;
    };
    psi.p == 1
        && psi.n == 2
        && lo == lo_again
        && hi_again == hi
        && lo < hi
        && first == lo
        && last == hi
        && w0 == 1.0
        && w1 == 1.0
}

fn is_far_from_origin(net: &Nurbs) -> bool {
    pw_is_far_from_origin(&net.pw)
}

fn curve_is_far_from_origin(cn: &NurbsCurve) -> bool {
    pw_is_far_from_origin(&cn.pw)
}

fn curve_derivs_for_gap(cn: &NurbsCurve, s: Ivl, ld: usize) -> Result<Vec<V3<Ivl>>> {
    if curve_is_far_from_origin(cn) {
        curve_derivs_over_centred(cn, s, ld, None)
    } else {
        curve_derivs_over(cn, s, ld, None)
    }
}

/// A surface prepared for enclosure: its net and the directions it continues past the net.
///
/// With `offset` the surface is the offset `Q = S + d (S_u x S_v) / |S_u x S_v|` of the net
/// `S` by `d` ([`NetSurface::of_exact`]): its partials are enclosed from the net's one order
/// higher ([`offset_and_base_partials_over_piece`]).
///
/// `memo` keeps the net's point derivatives at the middles of the boxes enclosed
/// ([`MiddleMemo`]): the seam bound encloses many boxes about one middle (a piece's gap, its
/// foot bound, its cones and its children's ends), and an enclosure through the memo is the
/// one computed afresh, bit for bit.
///
/// With `def` (#20432, [`NetSurface::of_definition_offset`]) the surface is the offset of a
/// blend that evaluates by its definition: the base's partials come from the definition
/// ([`DefinitionBase`]), and `net` is the blend's net, which only names the pieces and seeds
/// the definition's stations.
pub(crate) struct NetSurface<'d> {
    net: Nurbs,
    ends: EndContinuation,
    offset: Option<Ivl>,
    far_from_origin: bool,
    memo: Box<MiddleMemo>,
    def: Option<Box<DefinitionBase<'d>>>,
}

/// Not upstream (#20432): a blend's definition as the base of an offset [`NetSurface`]: the
/// kernel its stations are solved on and the face it is enclosed through
/// ([`crate::blend::fillet_section::definition_box::GnDefFace`], which keeps the stations it
/// solves).
pub(crate) struct DefinitionBase<'d> {
    k: &'d Kernel,
    face: RefCell<crate::blend::fillet_section::definition_box::GnDefFace<'d>>,
}

/// Not upstream: a [`NetSurface`]'s data for [`Ahead`]'s workers, without its memo (which
/// is the caller's thread's alone). Taken on the caller's thread before the workers start
/// ([`NetCopies::prime`]); each worker builds its own net from it once, its memo empty: an
/// enclosure through a memo is the one worked out afresh, bit for bit ([`NetSurface`]).
struct NetCopies {
    seed: std::sync::OnceLock<NetSeed>,
}

/// [`NetCopies`]'s data, with a number no other seed has (a worker's net is kept by it).
struct NetSeed {
    id: u64,
    net: Nurbs,
    ends: EndContinuation,
    offset: Option<Ivl>,
    far_from_origin: bool,
}

#[cfg(not(target_arch = "wasm32"))]
std::thread_local! {
    /// The net a worker built last ([`NetCopies::with`]), by its seed's number.
    static WORKER_NET: Cell<Option<(u64, NetSurface<'static>)>> =
        const { Cell::new(None) };
}

impl NetCopies {
    fn new() -> Self {
        Self {
            seed: std::sync::OnceLock::new(),
        }
    }

    /// Takes `net`'s data for the workers; none for a surface enclosed from a blend's definition
    /// (its stations are solved on the caller's kernel), whose pieces stay on the caller's thread.
    fn prime(&self, net: &NetSurface<'_>) {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        if net.def.is_some() {
            return;
        }
        let _ = self.seed.get_or_init(|| NetSeed {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            net: net.net.clone(),
            ends: net.ends,
            offset: net.offset,
            far_from_origin: net.far_from_origin,
        });
    }

    /// `f` on this worker's net; `None` before [`NetCopies::prime`] (and in the browser
    /// build, which has no workers).
    fn with<T>(&self, f: impl FnOnce(&NetSurface<'_>) -> T) -> Option<T> {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = f;
            None
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let seed = self.seed.get()?;
            let net = match WORKER_NET.with(Cell::take) {
                Some((id, net)) if id == seed.id => net,
                _ => NetSurface {
                    net: seed.net.clone(),
                    ends: seed.ends,
                    offset: seed.offset,
                    far_from_origin: seed.far_from_origin,
                    memo: Box::default(),
                    def: None,
                },
            };
            let answer = f(&net);
            WORKER_NET.with(|w| w.set(Some((seed.id, net))));
            Some(answer)
        }
    }
}

impl<'d> NetSurface<'d> {
    /// The net of `surface`, or `None` when it has none (an offset, a step surface, a surface
    /// in a volume, a curve-bounded one) or its net's parameters are not the surface's: the
    /// net and the surface must give one point at the parameters `probe`.
    ///
    /// The bounds built on it take the net as the surface. That holds by construction for
    /// the kinds [`as_b_spline`] returns whose evaluation is their own net (a B-spline
    /// surface, and the analytic kinds through their exact base B-spline); the probe checks
    /// the agreement only at `probe` (to `1e-9` relative), so it catches a parameterisation
    /// mismatch but is no proof of agreement between the probes. A procedural blend's net
    /// only approximates its definition, by which it evaluates: not exact by construction
    /// (`query::seam_bound` refuses it). A cone (or cylinder) evaluates by its formula, not
    /// its net: the plane, structured-trim and bisection bounds count the distance between
    /// the two over the net's box ([`net_to_surface_bound`]), so its net is not continued past
    /// its ends, and so do [`curve_face_gap_bound`], the kept-trim cover's
    /// `trim_distance_bound`, [`curve_uv_gap_bound`], [`curve_uv_gap_lower_bound`] and
    /// [`curve_piece_gap_bound`] ([`cone_net_offset`]).
    pub(crate) fn of(k: &Kernel, surface: &Surface, probe: &[Point2]) -> Result<Option<Self>> {
        let Some(bs) = as_b_spline(k, surface)? else {
            return Ok(None);
        };
        let Ok(net) = Nurbs::of(&bs) else {
            return Ok(None);
        };
        // A cone's (or cylinder's) net is bounded against the cone only over its own box
        // (`cone_residual`): a box run past its end is refused, not continued.
        let ends = EndContinuation::of(surface);
        let cone = matches!(
            surface.kind(),
            crate::surface::surface::SurfaceKind::Cone(_)
        );
        let ends = if cone || ends.apex.is_some() {
            EndContinuation::default()
        } else {
            ends
        };
        let far_from_origin = is_far_from_origin(&net);
        Self {
            net,
            ends,
            offset: None,
            far_from_origin,
            memo: Box::default(),
            def: None,
        }
        .probed(k, surface, probe)
    }

    /// Not upstream (#18219): [`Self::of`] for a surface with an exact net
    /// ([`exact_nurbs_surface`]), and for an offset surface of such a surface by a distance
    /// `d`: the net of its base with the offset `Q = S + d (S_u x S_v) / |S_u x S_v|`, as the
    /// offset surface evaluates (`EvaluatePlainOrSimple`), its partials enclosed from the
    /// base's ([`offset_and_base_partials_over_piece`]). `None` for any other surface, and for
    /// an offset that may evaluate otherwise than by that formula: one whose base is an offset
    /// itself or a surface without an exact net, one that extends its base past the base's
    /// domain or holds an extension of it (there the surface is the extension's offset, not
    /// the net's continued), or one whose net and evaluation disagree at `probe`. Where the
    /// base's first partials are too small for the evaluation to take them as they are (a
    /// pole it steps off), [`Self::partials`] refuses the box.
    ///
    /// The offset continues past its net's ends in no direction: a box past them is bounded
    /// with the slack of the offset's first partials ([`Self::partials`]).
    pub(crate) fn of_exact(
        k: &Kernel,
        surface: &Surface,
        probe: &[Point2],
    ) -> Result<Option<Self>> {
        use crate::surface::surface::exact_pieces::exact_nurbs_surface;
        use crate::surface::surface::SurfaceKind;

        let SurfaceKind::OffsetSurface(off) = surface.kind() else {
            if exact_nurbs_surface(k, surface)?.is_none() {
                return Ok(None);
            }
            return Self::of(k, surface, probe);
        };
        let base = off.base_surface();
        if matches!(base.kind(), SurfaceKind::OffsetSurface(_))
            || off.allow_extension()
            || off.with_extended_base_surface(|e| e.is_some())
        {
            return Ok(None);
        }
        let d = off.offset_distance();
        if !d.is_finite() {
            return Ok(None);
        }
        match Self::offset_of_exact(k, base, d)? {
            Some(net) => net.probed(k, surface, probe),
            None => Ok(None),
        }
    }

    /// The net of `base` offset by `d`, for a base with an exact net.
    fn offset_of_exact(k: &Kernel, base: &Surface, d: f64) -> Result<Option<Self>> {
        use crate::surface::surface::exact_pieces::exact_nurbs_surface;

        let Some(bs) = exact_nurbs_surface(k, base)? else {
            return Ok(None);
        };
        let Ok(net) = Nurbs::of(&bs) else {
            return Ok(None);
        };
        let far_from_origin = is_far_from_origin(&net);
        Ok(Some(Self {
            net,
            ends: EndContinuation::default(),
            offset: Some(Ivl::from(d)),
            far_from_origin,
            memo: Box::default(),
            def: None,
        }))
    }

    /// Not upstream (#20432): the offset `Q = S + d (S_u x S_v) / |S_u x S_v|` of a blend `S`
    /// that evaluates by its definition, for the bisection of [`curve_surface_gap_bound_within`]:
    /// a chamfer's chord or a ball's circle between NURBS faces
    /// ([`crate::blend::fillet_section::definition_box::definition_enclosable_chord_or_arc`]).
    /// [`Self::of_exact`] refuses such an offset, its base having no exact net: the blend's net
    /// only approximates its definition, by a bound on positions that says nothing of its
    /// normals, which the offset's points move with. Here the base's partials are the
    /// definition's own, enclosed over each box
    /// ([`crate::blend::fillet_section::definition_box::definition_partials_naive`]), so the
    /// enclosure is of the surface the offset evaluates. `None` for any other surface, for an
    /// offset that may evaluate otherwise than by that formula (as [`Self::of_exact`]), for a
    /// blend whose net answers its evaluations on `k` (a [`crate::surface::procedural_blend::NetScope`]
    /// at or past its bound: the surface is then the net's offset, not the definition's), and
    /// where the net and the surface disagree at `probe`.
    ///
    /// The definition is enclosed only inside its blend's net's domain, never continued past it,
    /// and to the first order across the boxes a bound takes ([`Self::partials`]).
    pub(crate) fn of_definition_offset(
        k: &'d Kernel,
        surface: &'d Surface,
        probe: &[Point2],
    ) -> Result<Option<Self>> {
        use crate::blend::fillet_section::definition_box::{
            definition_enclosable_chord_or_arc, gn_chord_or_arc_face_of,
        };
        use crate::surface::surface::SurfaceKind;

        let SurfaceKind::OffsetSurface(off) = surface.kind() else {
            return Ok(None);
        };
        let base = off.base_surface();
        let SurfaceKind::ProceduralBlend(blend) = base.kind() else {
            return Ok(None);
        };
        if off.allow_extension()
            || off.with_extended_base_surface(|e| e.is_some())
            || blend.net_answers(k)
            || !definition_enclosable_chord_or_arc(base)
        {
            return Ok(None);
        }
        let d = off.offset_distance();
        if !d.is_finite() || d == 0.0 {
            return Ok(None);
        }
        let face = match gn_chord_or_arc_face_of(k, base) {
            Ok(face) => face,
            Err(e) if e.is_cancelled() => return Err(e),
            Err(_) => return Ok(None),
        };
        let Ok(net) = Nurbs::of(blend.net()) else {
            return Ok(None);
        };
        let far_from_origin = is_far_from_origin(&net);
        Self {
            net,
            ends: EndContinuation::default(),
            offset: Some(Ivl::from(d)),
            far_from_origin,
            memo: Box::default(),
            def: Some(Box::new(DefinitionBase {
                k,
                face: RefCell::new(face),
            })),
        }
        .probed(k, surface, probe)
    }

    /// The offset's partials up to order `lk` over the box `[a0, a1] x [b0, b1]` from the
    /// definition's up to `lk + 1` ([`offset_of_base`]), with the base's, as
    /// [`offset_and_base_partials_over_piece`] gives a net's; `(ku, kv)` the blend's net's piece
    /// whose middle station seeds the definition's feet. Any failure but a cancellation is a
    /// refusal of the box (`Unsupported`), which a bisection takes as a box to cut, never as a
    /// failure of the bound's caller.
    #[allow(clippy::too_many_arguments)]
    fn definition_offset_partials(
        &self,
        def: &DefinitionBase<'_>,
        ku: usize,
        kv: usize,
        a0: f64,
        a1: f64,
        b0: f64,
        b1: f64,
        lk: usize,
    ) -> Result<(Partials<Ivl>, Partials<Ivl>)> {
        use crate::blend::fillet_section::definition_box::definition_partials_naive;
        use crate::blend::fillet_section::offset_box::offset_of_base;
        let refused = || SolidError::Unsupported {
            operation: OP,
            reason: "an offset's box its blend's definition does not enclose",
        };
        let Some(d) = self.offset else {
            return Err(refused());
        };
        let Ok(mut face) = def.face.try_borrow_mut() else {
            return Err(refused());
        };
        let b = match definition_partials_naive(
            def.k,
            &mut face,
            &self.net,
            ku,
            kv,
            a0,
            a1,
            b0,
            b1,
            lk + 1,
        ) {
            Ok(b) => b,
            Err(e) if e.is_cancelled() => return Err(e),
            Err(_) => return Err(refused()),
        };
        Ok((offset_of_base(&b, d, lk), b))
    }

    /// `self` where its point and `surface`'s agree at every parameter of `probe` (to `1e-9`
    /// relative), else `None` ([`Self::of`]).
    fn probed(self, k: &Kernel, surface: &Surface, probe: &[Point2]) -> Result<Option<Self>> {
        Ok(self.agrees(k, surface, probe)?.then_some(self))
    }

    /// Whether this net's point and `surface`'s agree at every parameter of `probe` (to `1e-9`
    /// relative).
    fn agrees(&self, k: &Kernel, surface: &Surface, probe: &[Point2]) -> Result<bool> {
        for &uv in probe {
            let Some(on_net) = self.point(uv) else {
                return Ok(false);
            };
            let flags = crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags {
                u_side: crate::nurbs::knots::Side::Left,
                v_side: crate::nurbs::knots::Side::Left,
                only_upper_half: true,
                non_zero_tangents: true,
            };
            let Some(on_surface) = crate::error::ignored(surface.evaluate(k, uv, 0, 0, flags))?
                .and_then(|d| d.into_iter().next().and_then(|row| row.into_iter().next()))
            else {
                return Ok(false);
            };
            let scale = 1.0 + on_surface.x.abs() + on_surface.y.abs() + on_surface.z.abs();
            if on_net.distance(on_surface) > 1.0e-9 * scale {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Not upstream (#18166): the net moved by `-t` ([`translated_pw`]), with the slack no
    /// moved control point is farther than from the exact moved one. The continuations are
    /// directions only ([`Self::of`] keeps no apex), so they move unchanged. `None` for an
    /// offset (#18219): the slack bounds how far each moved point of the net is from its exact
    /// place, not how far the moved net's normals turn, which the offset's points move with.
    fn translated(&self, t: [f64; 3]) -> Option<(Self, f64)> {
        if self.offset.is_some() {
            return None;
        }
        let (pw, slack) = translated_pw(&self.net.pw, t)?;
        let net = Nurbs {
            pw,
            ..self.net.clone()
        };
        let far_from_origin = is_far_from_origin(&net);
        Some((
            Self {
                net,
                ends: self.ends,
                offset: None,
                far_from_origin,
                memo: Box::default(),
                def: None,
            },
            slack,
        ))
    }

    /// The knot lines strictly inside `u x v` across which the surface is not C^1 (a knot of
    /// the net of multiplicity at least the degree; for an offset, which is one order less
    /// continuous than its net, at least the degree less one, and at least one): the `u`
    /// values, then the `v` values, each sorted and once. A box cut at them has each part's
    /// second partials enclosed by [`Self::partials`].
    pub(crate) fn low_lines(&self, u: Ivl, v: Ivl) -> (Vec<f64>, Vec<f64>) {
        let n = &self.net;
        let lowered = self.offset.is_some();
        let lines = |knots: &[f64], p: usize, lo: f64, hi: f64| {
            let p = if lowered {
                p.saturating_sub(1).max(1)
            } else {
                p
            };
            let mut out: Vec<f64> = Vec::new();
            for &x in knots {
                if x > lo && x < hi && out.last() != Some(&x) {
                    let m = knots.iter().filter(|&&y| y == x).count();
                    if m >= p {
                        out.push(x);
                    }
                }
            }
            out.sort_by(f64::total_cmp);
            out.dedup();
            out
        };
        (lines(&n.u, n.p, u.lo, u.hi), lines(&n.v, n.q, v.lo, v.hi))
    }

    /// The net's domain: `([u_lo, u_hi], [v_lo, v_hi])`.
    pub(crate) fn domain(&self) -> (Ivl, Ivl) {
        let n = &self.net;
        (
            Ivl::new(knot(&n.u, n.p as isize), knot(&n.u, n.nu as isize)),
            Ivl::new(knot(&n.v, n.q as isize), knot(&n.v, n.nv as isize)),
        )
    }

    /// The net's sides collapsed to a point: those whose clamped row/column of control
    /// points represents one 3D point identically in real arithmetic (coordinate equality on
    /// equal weights, exact projective proportionality `x_i * w_0 == x_0 * w_i` across
    /// varying weights via [`crate::nurbs::srf_basic::clamped_collapsed_side_cpoint`] with
    /// [`crate::nurbs::srf_basic::CollapseBound::ExactReal`]), so `S(s, t_e) == A` and
    /// `S_s(s, t_e) == 0` identically all along the side. Each is `(across_u, at_max,
    /// apex)`: `across_u` for a side at constant u (the first or last column), `at_max`
    /// for the last row or column, and the outward-rounded interval enclosure of `A`. Only
    /// an end whose knots are clamped (the first or last `degree + 1` equal) is a side.
    /// None for an offset: its normal is not defined at its net's collapsed side.
    pub(crate) fn collapsed_sides(&self) -> Vec<(bool, bool, V3<Ivl>)> {
        use crate::nurbs::math::CPoint;
        use crate::nurbs::srf_basic::{clamped_collapsed_side_cpoint, CollapseBound};

        if self.offset.is_some() {
            return Vec::new();
        }
        let n = &self.net;
        let (Some(lu), Some(lv)) = (n.nu.checked_sub(1), n.nv.checked_sub(1)) else {
            return Vec::new();
        };
        let at = |i: usize, j: usize| -> Option<CPoint> {
            let k = (i.checked_mul(n.nv)?.checked_add(j)?).checked_mul(4)?;
            let s = n.pw.get(k..k.checked_add(4)?)?;
            Some(CPoint::new(*s.first()?, *s.get(1)?, *s.get(2)?, *s.get(3)?))
        };
        let mut out = Vec::new();
        let sides: [(bool, bool, &[f64], usize, usize); 4] = [
            (true, false, &n.u, n.p, n.nv),
            (true, true, &n.u, n.p, n.nv),
            (false, false, &n.v, n.q, n.nu),
            (false, true, &n.v, n.q, n.nu),
        ];
        for (across_u, at_max, knots, deg, count) in sides {
            let Some(first) = clamped_collapsed_side_cpoint(
                knots,
                deg,
                at_max,
                None,
                count,
                |idx| match (across_u, at_max) {
                    (true, false) => at(0, idx),
                    (true, true) => at(lu, idx),
                    (false, false) => at(idx, 0),
                    (false, true) => at(idx, lv),
                },
                true,
                CollapseBound::ExactReal,
            ) else {
                continue;
            };
            let w = Ivl::from(first.w);
            let apex = V3 {
                x: Ivl::from(first.x) / w,
                y: Ivl::from(first.y) / w,
                z: Ivl::from(first.z) / w,
            };
            if apex.x.lo.is_finite()
                && apex.x.hi.is_finite()
                && apex.y.lo.is_finite()
                && apex.y.hi.is_finite()
                && apex.z.lo.is_finite()
                && apex.z.hi.is_finite()
            {
                out.push((across_u, at_max, apex));
            }
        }
        out
    }

    /// The net's point at `uv` (double arithmetic, a sanity probe only); an offset's, the
    /// middle of its enclosure there.
    fn point(&self, uv: Point2) -> Option<crate::math::Vec3> {
        let n = &self.net;
        let ku = span(&n.u, n.p, n.nu, uv.x);
        let kv = span(&n.v, n.q, n.nv, uv.y);
        let v = match self.offset {
            None => nurbs_partials(n, ku, kv, uv.x, uv.y, 0).at(0, 0),
            Some(d) => {
                let (q, _) = match &self.def {
                    Some(def) => self
                        .definition_offset_partials(def, ku, kv, uv.x, uv.x, uv.y, uv.y, 0)
                        .ok()?,
                    None => {
                        offset_and_base_partials_over_piece(n, d, ku, kv, uv.x, uv.x, uv.y, uv.y, 0)
                            .ok()?
                    }
                };
                let q = q.at(0, 0);
                V3 {
                    x: 0.5 * (q.x.lo + q.x.hi),
                    y: 0.5 * (q.y.lo + q.y.hi),
                    z: 0.5 * (q.z.lo + q.z.hi),
                }
            }
        };
        let v = crate::math::Vec3::new(v.x, v.y, v.z);
        (v.x.is_finite() && v.y.is_finite() && v.z.is_finite()).then_some(v)
    }

    /// The partials up to order `lk` of the surface on the polynomial piece `(ku, kv)` of the
    /// net over `[a0, a1] x [b0, b1]`: the net's, or an offset's from the net's
    /// ([`offset_and_base_partials_over_piece`]). An offset's box is refused where a first
    /// partial of the net is not proved larger than a thousand times the size below which
    /// the offset surface's evaluation steps off it as a pole (`10 EFF_ZERO (1 + |S|)`,
    /// `EvaluatePlainOrSimple`) and evaluates otherwise than by the offset's formula: the
    /// margin covers that evaluation's own rounding of the partial, which is relative to the
    /// net's size, many orders below it.
    #[allow(clippy::too_many_arguments)]
    fn piece_partials(
        &self,
        ku: usize,
        kv: usize,
        a0: f64,
        a1: f64,
        b0: f64,
        b1: f64,
        lk: usize,
        centre: bool,
        about: Option<[f64; 3]>,
    ) -> Result<Partials<Ivl>> {
        let n = &self.net;
        let shift = if let Some(o) = about {
            Shift::ControlAbout(o)
        } else if centre && !(a0 == a1 && b0 == b1) {
            Shift::Middle
        } else {
            Shift::None
        };
        // (an offset of exactly zero is its base, and evaluates as it, with no step-off)
        let Some(d) = self.offset.filter(|d| !(d.lo == 0.0 && d.hi == 0.0)) else {
            return partials_over_piece_memo(
                n,
                ku,
                kv,
                a0,
                a1,
                b0,
                b1,
                lk,
                None,
                shift,
                Some(&*self.memo),
                true,
            );
        };
        if let Some(def) = &self.def {
            // (the definition's partials are of `S` itself, not of `S - about`: the point is
            // moved after, and the pole test reads it as it is)
            let (mut q, s) = self.definition_offset_partials(def, ku, kv, a0, a1, b0, b1, lk)?;
            Self::clear_of_poles(&s, s.at(0, 0))?;
            if let Some(o) = about {
                let p = q.at(0, 0);
                q.set(
                    0,
                    0,
                    V3 {
                        x: p.x - Ivl::from(o[0]),
                        y: p.y - Ivl::from(o[1]),
                        z: p.z - Ivl::from(o[2]),
                    },
                );
            }
            return Ok(q);
        }
        let (q, s) =
            offset_and_base_partials_over_piece_shifted(n, d, ku, kv, a0, a1, b0, b1, lk, shift)?;
        let p = match about {
            Some(o) => {
                let rel = s.at(0, 0);
                V3 {
                    x: rel.x + Ivl::from(o[0]),
                    y: rel.y + Ivl::from(o[1]),
                    z: rel.z + Ivl::from(o[2]),
                }
            }
            None => s.at(0, 0),
        };
        Self::clear_of_poles(&s, p)?;
        Ok(q)
    }

    /// Refuses an offset's box where the base's first partials `S_u`, `S_v` (in `s`, the base
    /// at `p`) are not proved larger than a thousand times the size below which the offset
    /// surface's evaluation steps off them as a pole, or their cross product than a thousand
    /// times `EFF_ZERO` ([`Self::piece_partials`]).
    fn clear_of_poles(s: &Partials<Ivl>, p: V3<Ivl>) -> Result<()> {
        let size = Ivl::from(p.x.mag().max(p.y.mag()).max(p.z.mag()));
        let pole = (Ivl::from(1.0) + size) * Ivl::from(10.0 * crate::math::EFF_ZERO * 1.0e3);
        let clear = |v: V3<Ivl>| norm_lower(v).is_some_and(|l| l > pole.hi);
        // (the evaluation also steps off where `|S_u x S_v| < EFF_ZERO`)
        let (su, sv) = (s.at(1, 0), s.at(0, 1));
        let normal = V3 {
            x: su.y * sv.z - su.z * sv.y,
            y: su.z * sv.x - su.x * sv.z,
            z: su.x * sv.y - su.y * sv.x,
        };
        let flat = Ivl::from(crate::math::EFF_ZERO * 1.0e3);
        let crossing = norm_lower(normal).is_some_and(|l| l > flat.hi);
        if !(clear(su) && clear(sv) && crossing) {
            return Err(SolidError::Unsupported {
                operation: OP,
                reason: "an offset's box where its base's first partials may be a pole's",
            });
        }
        Ok(())
    }

    /// The surface's partials up to order `lk` over the box `w[0]` sweeps, with the slack the
    /// box's overshoot past the net needs (zero for a box inside it).
    ///
    /// The surface in the box is the net's polynomial pieces, the end span's polynomial
    /// continued past an end of the net: a surface that is a line in that direction continues
    /// (a plane, a cylinder's generator), and it is then the surface itself. Elsewhere only
    /// rounding overshoots a net's end (a seam on the face's boundary, its parameters a ulp
    /// out): the continued polynomial `S~` differs from the surface at the clamped point by at
    /// most the first partials' size times the overshoot, which is the slack, added to the
    /// bound: `dist(C, S) <= |C - S~(W)| + |S~(W) - S(clamp W)|`.
    pub(crate) fn partials(
        &self,
        w: &[V3<Ivl>],
        lk: usize,
        continuity: usize,
    ) -> Result<(Partials<Ivl>, f64)> {
        self.partials_with(w, lk, continuity, false)
    }

    /// [`NetSurface::partials`] of `S − about`, shifting the net's control points before
    /// summing the basis products so a point enclosure far from the origin does not incur
    /// `O(|P| * eps)` rounding bloat.
    pub(crate) fn partials_about(
        &self,
        w: &[V3<Ivl>],
        lk: usize,
        continuity: usize,
        about: [f64; 3],
    ) -> Result<(Partials<Ivl>, f64)> {
        self.partials_across(w, lk, continuity, false, false, Some(about))
    }

    fn partials_with(
        &self,
        w: &[V3<Ivl>],
        lk: usize,
        continuity: usize,
        centre: bool,
    ) -> Result<(Partials<Ivl>, f64)> {
        self.partials_across(w, lk, continuity, centre, false, None)
    }

    /// [`NetSurface::partials`] to the second order of a plain net (not an offset) over a
    /// box that crosses one knot line below `C^1` by a sliver: on the other side's
    /// polynomial `S~` continued over the sliver, as an offset's box across such a line is
    /// enclosed ([`past_one_low_line`]), with twice the net's jump `sup |S - S~|` there in
    /// the slack. The net is continuous across the line, so `S - S~` is zero on it and at
    /// most the sliver's width times the two sides' first partials' difference off it
    /// ([`NetSurface::continuous_jump`]): however long the box runs along the line, the
    /// slack is of the size of the sliver.
    ///
    /// A trim along a face's boundary that is a join of its net (the line where a shell
    /// extended a round's net past its end, tangency-labs/solidcraft#25065) crosses the
    /// join by rounding in every piece of its bound's bisection. [`NetSurface::partials`]
    /// refuses such a box at the second order, and the first-order bound its callers then
    /// take (`h sup |g'|`, the two sides' partials hulled) closes a piece only once it is
    /// short enough for the hull's width: 26,430 pieces for one trim 7.6e-7 from its edge
    /// at a tolerance of 4e-5.
    ///
    /// # Errors
    ///
    /// `Unsupported` for an offset (its own boxes take this path already), and those of
    /// [`NetSurface::partials`] for every other box.
    fn partials_along_line(&self, w: &[V3<Ivl>], centre: bool) -> Result<(Partials<Ivl>, f64)> {
        if self.offset.is_some() {
            return Err(SolidError::Unsupported {
                operation: OP,
                reason: "an offset's box across a knot line is enclosed as it stands",
            });
        }
        self.partials_across(w, 2, 1, centre, true, None)
    }

    /// [`NetSurface::partials`]; with `along`, a plain net's box may cross one knot line
    /// below the continuity asked for by a sliver ([`NetSurface::partials_along_line`]).
    fn partials_across(
        &self,
        w: &[V3<Ivl>],
        lk: usize,
        continuity: usize,
        centre: bool,
        along: bool,
        about: Option<[f64; 3]>,
    ) -> Result<(Partials<Ivl>, f64)> {
        let refused = |reason| SolidError::Unsupported {
            operation: OP,
            reason,
        };
        let Some(w0) = w.first() else {
            return Err(refused("no parameter box"));
        };
        let n = &self.net;
        // (an offset is one order less continuous than its net: its partials up to an order
        // need the net's one higher. Point values (`lk` 0) need none: the hull of each
        // piece's values encloses the surface's however its pieces meet)
        let lift = usize::from(self.offset.is_some() && lk >= 1);
        // (#20432) An offset of a blend's definition is enclosed from the definition over each
        // part: the blend's net's knot lines are not the surface's and cut the box only into
        // parts. The definition is as smooth as its faces and its leader, so a bound that
        // needs the surface C^1 across the box (the second-order term) is refused for it, and
        // the first-order (Lipschitz) form needs the offset continuous, so its base C^1:
        // the faces' knot lines are refused below C^2 by the definition's enclosure itself
        // (`FEET_BOX_CONTINUITY`, for the base's second partials), and the leader's here
        // below C^2, the definition being one order less smooth in `s` than its leader.
        if let Some(def) = &self.def {
            if lk >= 1 && continuity >= 1 {
                return Err(refused(
                    "a definition's box takes only the first-order bound",
                ));
            }
            if lk >= 1 {
                let Ok(face) = def.face.try_borrow() else {
                    return Err(refused("a definition's face in use"));
                };
                let smooth = crate::blend::fillet_section::definition_box::leader_continuous_over(
                    &face,
                    n,
                    [w0.x.lo, w0.x.hi, w0.y.lo, w0.y.hi],
                    2,
                )
                .unwrap_or(false);
                if !smooth {
                    return Err(refused(
                        "a definition's box across its leader's knot below C^2",
                    ));
                }
            }
        }
        let by_definition = self.def.is_some();
        let dir = |knots: &[f64],
                   p: usize,
                   count: usize,
                   lo: f64,
                   hi: f64,
                   continues: bool|
         -> Result<KnotSamples> {
            let (d0, d1) = (knot(knots, p as isize), knot(knots, count as isize));
            if !(lo <= hi && lo.is_finite() && hi.is_finite()) {
                return Err(refused("an unordered parameter box"));
            }
            let slack_range = 0.05 * (d1 - d0).abs();
            let over = (d0 - lo).max(hi - d1).max(0.0);
            let continues = continues && p == 1;
            if over > 0.0 && !continues && over > slack_range {
                return Err(refused("a box past the net's end"));
            }
            let mut out = Vec::new();
            // (a part past an end runs on to the end, so the way back to the clamped point is
            // inside the box the first partials are enclosed over)
            if lo < d0 {
                out.push((lo, d0, span(knots, p, count, d0)));
            }
            let (a, b) = (lo.max(d0), hi.min(d1));
            let mut line_over = 0.0_f64;
            let mut past = None;
            let need = if by_definition { 0 } else { continuity + lift };
            if a <= b {
                match knot_cuts(knots, p, count, a, b, need) {
                    Ok(cuts) => out.extend(cuts),
                    // (an offset's net's joins below the continuity asked for are the
                    // extension's, which a trim along the face's boundary crosses by
                    // rounding; a plain net's box is refused, and its caller takes a lower
                    // order, unless it asks for the box along the line, `along`)
                    Err(e) if lift > 0 || along => {
                        let (cuts, sliver, lower) =
                            past_one_low_line(knots, p, count, a, b, need, slack_range).ok_or(e)?;
                        // (a part past the net's end next to the short part would continue
                        // the short side's polynomial while the short part continues the
                        // kept side's: the continued surface would jump at the end)
                        if (lower && lo < d0) || (!lower && hi > d1) {
                            return Err(refused(
                                "a part past a knot line next to a part past the net's end",
                            ));
                        }
                        // the short part, on the span the surface truly has there
                        let short = if lower { cuts.first() } else { cuts.last() }
                            .map(|c| (c.0, c.1, span(knots, p, count, c.0)));
                        past = Some(short.ok_or_else(|| refused("no part past a knot line"))?);
                        out.extend(cuts);
                        line_over = sliver;
                    }
                    Err(e) => return Err(e),
                }
            }
            // An offset's box ending on an inner knot line (`knot_cuts` cuts only at lines
            // strictly inside it): the surface's value at that end is the next span's (the
            // evaluator takes the span a knot starts), which differs from the last part's
            // where the base is not C^1 there (#20544 review). Point values (`lk` 0) take the
            // end on the next span into the hull. With partials, the box is the last part's
            // polynomial `S~` up to the end, and the end itself a part past the line of width
            // zero: its jump `|S - S~|` there is added to the slack as for one
            // (`past_one_low_line`), where the line is below the continuity asked for.
            // (A box's lower end on a knot line is already the next span's: its part starts
            // there.)
            if self.offset.is_some()
                && !by_definition
                && a < b
                && b == hi
                && hi < d1
                && knots.contains(&hi)
            {
                let next = span(knots, p, count, hi);
                if let Some(&(_, _, last)) = out.last().filter(|c| c.2 != next) {
                    if lift == 0 {
                        out.push((hi, hi, next));
                    } else if below_continuity(knots, p, hi, need) {
                        if past.is_some() {
                            return Err(refused(
                                "a box past a knot line and ending on another below its continuity",
                            ));
                        }
                        out.push((hi, hi, last));
                        past = Some((hi, hi, next));
                    }
                }
            }
            if hi > d1 {
                out.push((d1, hi, span(knots, p, count, d1)));
            }
            Ok((
                out,
                (if continues { 0.0 } else { over }).max(line_over),
                past,
            ))
        };
        let (us, over_u, past_u) = dir(&n.u, n.p, n.nu, w0.x.lo, w0.x.hi, self.ends.u)?;
        let (vs, over_v, past_v) = dir(&n.v, n.q, n.nv, w0.y.lo, w0.y.hi, self.ends.v)?;
        if past_u.is_some() && past_v.is_some() {
            return Err(refused("a box past knot lines in both directions"));
        }
        // (a definition is not continued past its blend's net, and has no parts past a line)
        if by_definition && (over_u > 0.0 || over_v > 0.0 || past_u.is_some() || past_v.is_some()) {
            return Err(refused("a definition's box past its net's end"));
        }
        let mut out: Option<Partials<Ivl>> = None;
        for &(a0, a1, ku) in &us {
            for &(b0, b1, kv) in &vs {
                let p = self.piece_partials(ku, kv, a0, a1, b0, b1, lk, centre, about)?;
                out = Some(match out {
                    None => p,
                    Some(h) => partials_hull(h, &p, lk),
                });
            }
        }
        let Some(out) = out else {
            return Err(refused("no piece encloses the box"));
        };
        // (the point values of an end are of the continued polynomial itself; only a span's
        // bound needs the slack, and it has the first partials)
        let mut slack = 0.0_f64;
        if lk >= 1 && (over_u > 0.0 || over_v > 0.0) {
            slack = Self::slack(&out, over_u, over_v)?;
        }
        // A part past a knot line (`past_one_low_line`) is enclosed on the kept side's
        // polynomial `S~` continued, while point values (`lk` 0, the pieces' ends) are the
        // surface's own `S`. Along a piece, with `J = sup |S - S~|` over that part (for an
        // offset across a join where its base is not C^1, the offset's jump there),
        // `g = C - S(W)` is `g~ - e`, `g~ = C - S~(W)` and `e = S(W) - S~(W)`, `|e| <= J`
        // (0 off the part). The term bounds `g~` against its ends' chord `ℓ~`, and
        // `ℓ~ = ℓ + ℓe` (the chords of `g` and of `e`), so
        // `|g(t)| <= |ℓ(t)| + |g~(t) - ℓ~(t)| + |e(t) - ℓe(t)| <= ends + term + 2 J`,
        // `|ℓ(t)|` at most the ends' gap and `|e - ℓe|` at most `J + J` (the Lipschitz and
        // corner paths alike: `|g(t)| <= |g(a)| + |g~(t) - g~(a)| + |e(t)| + |e(a)|`). That
        // is the gap to the image point `S(W(t))` itself, on the face's own sheet, as
        // `trim_image_gap_bound` promises, so `2 J` is added (#18219 review; one `J` bounds
        // only the distance to the surface's closure, which may be the kept side's sheet).
        if lk >= 1 {
            let mut jump = 0.0_f64;
            // (a mean-value form about the part's middle `m`: `S - S~` over the part lies in
            // `(S - S~)(m) + (S_u - S~_u)(u - m_u) + (S_v - S~_v)(v - m_v)`, each side one
            // polynomial piece over the part, so the jump itself is not widened by the
            // part's width in the other direction)
            let mut gap = |ku: usize, kv: usize, kt: usize, across_u: bool, a: [f64; 4]| {
                // (#23139: from the net's control points where its pieces are polynomials,
                // which does not grow with the part's length along the line)
                if let Some(from_net) = self.net_jump([ku, kv], kt, across_u, a)? {
                    jump = jump.max(from_net);
                    return Ok(());
                }
                // (a plain net that is continuous across the line: from the part's width)
                if let Some(across) = self.continuous_jump([ku, kv], kt, across_u, a, centre)? {
                    jump = jump.max(across);
                    return Ok(());
                }
                let (tu, tv) = if across_u { (kt, kv) } else { (ku, kt) };
                let mid = |lo: f64, hi: f64| (lo + 0.5 * (hi - lo)).max(lo).min(hi);
                let (mu, mv) = (mid(a[0], a[1]), mid(a[2], a[3]));
                let own_m = self
                    .piece_partials(tu, tv, mu, mu, mv, mv, 0, false, about)?
                    .at(0, 0);
                let cont_m = self
                    .piece_partials(ku, kv, mu, mu, mv, mv, 0, false, about)?
                    .at(0, 0);
                let own = self.piece_partials(tu, tv, a[0], a[1], a[2], a[3], 1, centre, about)?;
                let cont = self.piece_partials(ku, kv, a[0], a[1], a[2], a[3], 1, centre, about)?;
                let du = Ivl::new(a[0], a[1]) - Ivl::from(mu);
                let dv = Ivl::new(a[2], a[3]) - Ivl::from(mv);
                let (ou, ov, cu, cv) = (own.at(1, 0), own.at(0, 1), cont.at(1, 0), cont.at(0, 1));
                let d = V3 {
                    x: own_m.x - cont_m.x + (ou.x - cu.x) * du + (ov.x - cv.x) * dv,
                    y: own_m.y - cont_m.y + (ou.y - cu.y) * du + (ov.y - cv.y) * dv,
                    z: own_m.z - cont_m.z + (ou.z - cu.z) * du + (ov.z - cv.z) * dv,
                };
                let Some(g) = norm_upper(d) else {
                    return Err(refused("a part past a knot line is not enclosed"));
                };
                jump = jump.max(g);
                Ok(())
            };
            if let Some((s0, s1, kt)) = past_u {
                for &(a0, a1, ku) in us.iter().filter(|c| c.0 == s0 && c.1 == s1) {
                    for &(b0, b1, kv) in &vs {
                        gap(ku, kv, kt, true, [a0, a1, b0, b1])?;
                    }
                }
            }
            if let Some((s0, s1, kt)) = past_v {
                for &(b0, b1, kv) in vs.iter().filter(|c| c.0 == s0 && c.1 == s1) {
                    for &(a0, a1, ku) in &us {
                        gap(ku, kv, kt, false, [a0, a1, b0, b1])?;
                    }
                }
            }
            // (only with a part past a knot line: the rounded sum would make a slack of
            // exactly 0, which callers take as none, a subnormal)
            if jump > 0.0 {
                slack = (Ivl::from(slack) + Ivl::from(2.0) * Ivl::from(jump)).hi;
            }
        }
        Ok((out, slack))
    }

    /// Not upstream (#23139): `sup |S - S~|` over the part `[a0, a1] x [b0, b1]` past a knot
    /// line, from the net's control points: `S` the surface on the part's own span (`kt`
    /// across the line, the other direction's span as `kept`'s) and `S~` the polynomial of
    /// the spans `kept` continued over it. `None` where this bound does not apply (the
    /// caller then encloses the two sides apart): a weight other than 1 among the control
    /// points of either piece, a line where the net itself is not continuous, a part that
    /// does not touch the line or runs past its span in the other direction, or a normal
    /// not proved away from zero.
    ///
    /// With `t` the parameter across the line `t = x`, `r` the one along it, and `P`, `P~`
    /// the net's two polynomials, `D = P - P~` is zero on the line (a knot of multiplicity at
    /// most the degree: both pieces end on the same row of control points there). Its
    /// derivative across the line there is the jump of the net's own, `E(r) = P_t - P~_t`: a
    /// B-spline in `r` on the net's basis whose control points are
    /// `q (R[j+1] - R[j]) / (x[j+q+1] - x[j+1]) - q (R[j] - R[j-1]) / (x[j+q] - x[j])`, `R[j]`
    /// the row on the line, so `|E| <= e`, the largest of those over the columns of the
    /// part's span (the basis is non-negative and sums to 1 there); `e = 0` below full
    /// multiplicity, where the net is `C^1`. Over a part of width `s`:
    /// `|D_t| <= e + s sup |D_tt|`, `|D_r| <= s sup |D_rt|` and `|D| <= s sup |D_t|`, the
    /// second partials each at most the two pieces' own bounds added. That is the net's jump.
    /// An offset's is `D + d (n - n~)`, and for the normals `N = P_r x P_t`,
    /// `N - N~ = D_r x P_t + P~_r x D_t` and `|n - n~| <= 2 |N - N~| / |N~|`
    /// (`a/|a| - b/|b| = (a - b)/|b| + a (|b| - |a|) / (|a| |b|)`, each term at most
    /// `|a - b| / |b|`).
    ///
    /// A net that is smooth across the line (a loft through sections of Bézier pieces: a
    /// knot of full multiplicity at every joint of a section that is `C^2` there) has an
    /// `e` of the size of its control points' rounding, whatever the part's length along
    /// the line. The two sides enclosed apart differ by their enclosures' widths, which
    /// grow with that length, and held a trim along such a line open at every depth
    /// (#23139: 45,000 pieces a trim, each bisection ending at [`MAX_PIECES`]).
    fn net_jump(
        &self,
        kept: [usize; 2],
        kt: usize,
        across_u: bool,
        a: [f64; 4],
    ) -> Result<Option<f64>> {
        let n = &self.net;
        let [ku, kv] = kept;
        // (`t` across the line, `r` along it)
        let (knots_t, q, count_t, k_kept, knots_r, p, count_r, k_r) = if across_u {
            (&n.u, n.p, n.nu, ku, &n.v, n.q, n.nv, kv)
        } else {
            (&n.v, n.q, n.nv, kv, &n.u, n.p, n.nu, ku)
        };
        let ([r0, r1], [t0, t1]) = if across_u {
            ([a[2], a[3]], [a[0], a[1]])
        } else {
            ([a[0], a[1]], [a[2], a[3]])
        };
        if kt == k_kept || k_r < p || k_r >= count_r || kt < q || kt >= count_t {
            return Ok(None);
        }
        // the line: the own span's end towards the kept one
        let x = if kt > k_kept {
            knot(knots_t, kt as isize)
        } else {
            knot(knots_t, kt as isize + 1)
        };
        if !(t0 <= x && x <= t1 && t0.is_finite() && t1.is_finite()) {
            return Ok(None);
        }
        // (the columns of the part's span carry it only inside that span)
        if !(knot(knots_r, k_r as isize) <= r0 && r1 <= knot(knots_r, k_r as isize + 1)) {
            return Ok(None);
        }
        let Some(first) = knots_t.iter().position(|&y| y == x) else {
            return Ok(None);
        };
        let m = knots_t.iter().filter(|&&y| y == x).count();
        if m > q || first == 0 {
            return Ok(None);
        }
        // the control point of column `i` (along the line) and row `j` (across it)
        let point = |i: usize, j: usize| -> Option<V3<Ivl>> {
            let at = if across_u {
                j.checked_mul(n.nv)?.checked_add(i)?
            } else {
                i.checked_mul(n.nv)?.checked_add(j)?
            };
            let c = n.pw.get(at.checked_mul(4)?..)?;
            let (&x, &y, &z, &w) = (c.first()?, c.get(1)?, c.get(2)?, c.get(3)?);
            (w == 1.0).then_some(V3 {
                x: Ivl::from(x),
                y: Ivl::from(y),
                z: Ivl::from(z),
            })
        };
        // (every control point of either piece is a plain point: the pieces are polynomials)
        let (rows_lo, rows_hi) = (kt.min(k_kept) - q, kt.max(k_kept));
        for i in (k_r - p)..=k_r {
            for j in rows_lo..=rows_hi {
                if point(i, j).is_none() {
                    return Ok(None);
                }
            }
        }
        let mut e = 0.0_f64;
        if m == q {
            // (the row on the line: the knots `first .. first + q` are the line's)
            let j = first - 1;
            if j == 0 || j + 1 >= count_t {
                return Ok(None);
            }
            let above = Ivl::from(knot(knots_t, (j + q + 1) as isize))
                - Ivl::from(knot(knots_t, (j + 1) as isize));
            let below =
                Ivl::from(knot(knots_t, (j + q) as isize)) - Ivl::from(knot(knots_t, j as isize));
            if !(above.lo > 0.0 && below.lo > 0.0) {
                return Ok(None);
            }
            let deg = Ivl::from(q as f64);
            for i in (k_r - p)..=k_r {
                let (Some(lower), Some(on), Some(upper)) =
                    (point(i, j - 1), point(i, j), point(i, j + 1))
                else {
                    return Ok(None);
                };
                let d = minus(
                    scaled(minus(upper, on), deg / above),
                    scaled(minus(on, lower), deg / below),
                );
                let Some(size) = norm_upper(d) else {
                    return Ok(None);
                };
                e = e.max(size);
            }
        }
        let (tu, tv) = if across_u { (kt, kv) } else { (ku, kt) };
        // (an offset's own side is its formula's only away from a pole: refused there as
        // the two sides enclosed apart are)
        self.piece_partials(tu, tv, a[0], a[1], a[2], a[3], 0, false, None)?;
        let own = nurbs_partials_over_piece(n, tu, tv, a[0], a[1], a[2], a[3], 2)?;
        let cont = nurbs_partials_over_piece(n, ku, kv, a[0], a[1], a[2], a[3], 2)?;
        // (a partial of order `i` along the line and `j` across it)
        let at = |part: &Partials<Ivl>, i: usize, j: usize| {
            if across_u {
                part.at(j, i)
            } else {
                part.at(i, j)
            }
        };
        let size = |v: V3<Ivl>| norm_upper(v).map(Ivl::from);
        let (Some(own_tt), Some(cont_tt), Some(own_rt), Some(cont_rt), Some(own_t), Some(cont_r)) = (
            size(at(&own, 0, 2)),
            size(at(&cont, 0, 2)),
            size(at(&own, 1, 1)),
            size(at(&cont, 1, 1)),
            size(at(&own, 0, 1)),
            size(at(&cont, 1, 0)),
        ) else {
            return Ok(None);
        };
        let width = (Ivl::from(t1) - Ivl::from(x))
            .mag()
            .max((Ivl::from(x) - Ivl::from(t0)).mag());
        let s = Ivl::from(width);
        let d_t = Ivl::from(e) + s * (own_tt + cont_tt);
        let d_r = s * (own_rt + cont_rt);
        let mut jump = s * d_t;
        if let Some(d) = self.offset.filter(|d| !(d.lo == 0.0 && d.hi == 0.0)) {
            let Some(normal) = norm_lower(cross(at(&cont, 1, 0), at(&cont, 0, 1))) else {
                return Ok(None);
            };
            // (`norm_lower` gives a finite value)
            if normal <= 0.0 {
                return Ok(None);
            }
            let turned = d_r * own_t + cont_r * d_t;
            jump = jump + Ivl::from(d.mag()) * Ivl::from(2.0) * turned / Ivl::from(normal);
        }
        Ok(jump.hi.is_finite().then_some(jump.hi))
    }

    /// Not upstream (tangency-labs/solidcraft#25065): `sup |S - S~|` over the part
    /// `[a0, a1] x [b0, b1]` past a knot line of a plain net (not an offset) that is
    /// continuous across it, `S` and `S~` as in [`NetSurface::net_jump`]. `None` where it
    /// does not apply (the caller then encloses the two sides apart): an offset, a line
    /// with more knots than the degree (the net itself jumps there), or a part that does
    /// not reach from the line, between the kept span and its own.
    ///
    /// With `t` across the line `t = x` and `r` along it, `D = S - S~` is zero on the line:
    /// at a knot of multiplicity at most the degree the two pieces end on the same row of
    /// control points, weights included, so they are one curve there. For every `r`, by the
    /// mean value theorem in `t` alone, each component of `D(r, t)` is `(t - x)` times that
    /// component of `D_t(r, xi)`, `xi` between `x` and `t`, so in the part; hence
    /// `|D| <= s sup |S_t - S~_t|` over the part, `s` its width across the line. The two
    /// first partials are enclosed apart, so their difference is at most their sizes
    /// added, whatever the net's weights; the bound is of the size of `s` however long the
    /// part runs along the line. The two sides enclosed about the part's middle differ by
    /// their enclosures' widths, which grow with that length (2.3 times its square on a
    /// round's net of degree 6, 8e-5 for a part 6e-3 long and 2e-11 wide).
    fn continuous_jump(
        &self,
        kept: [usize; 2],
        kt: usize,
        across_u: bool,
        a: [f64; 4],
        centre: bool,
    ) -> Result<Option<f64>> {
        if self.offset.is_some() {
            return Ok(None);
        }
        let n = &self.net;
        let [ku, kv] = kept;
        let (knots_t, q, count_t, k_kept) = if across_u {
            (&n.u, n.p, n.nu, ku)
        } else {
            (&n.v, n.q, n.nv, kv)
        };
        let [t0, t1] = if across_u { [a[0], a[1]] } else { [a[2], a[3]] };
        if kt == k_kept || kt < q || kt >= count_t || k_kept < q || k_kept >= count_t {
            return Ok(None);
        }
        // the line: the own span's end towards the kept one, where the kept span ends too
        let (x, kept_end) = if kt > k_kept {
            (
                knot(knots_t, kt as isize),
                knot(knots_t, k_kept as isize + 1),
            )
        } else {
            (
                knot(knots_t, kt as isize + 1),
                knot(knots_t, k_kept as isize),
            )
        };
        if !(x == kept_end && t0 <= x && x <= t1 && t0.is_finite() && t1.is_finite()) {
            return Ok(None);
        }
        if knots_t.iter().filter(|&&y| y == x).count() > q {
            return Ok(None);
        }
        let (tu, tv) = if across_u { (kt, kv) } else { (ku, kt) };
        let own = self.piece_partials(tu, tv, a[0], a[1], a[2], a[3], 1, centre, None)?;
        let cont = self.piece_partials(ku, kv, a[0], a[1], a[2], a[3], 1, centre, None)?;
        let (own_t, cont_t) = if across_u {
            (own.at(1, 0), cont.at(1, 0))
        } else {
            (own.at(0, 1), cont.at(0, 1))
        };
        let Some(d_t) = norm_upper(minus(own_t, cont_t)) else {
            return Ok(None);
        };
        let width = (Ivl::from(t1) - Ivl::from(x))
            .mag()
            .max((Ivl::from(x) - Ivl::from(t0)).mag());
        let jump = (Ivl::from(width) * Ivl::from(d_t)).hi;
        Ok(jump.is_finite().then_some(jump))
    }

    fn slack(p: &Partials<Ivl>, over_u: f64, over_v: f64) -> Result<f64> {
        let (Some(su), Some(sv)) = (norm_upper(p.at(1, 0)), norm_upper(p.at(0, 1))) else {
            return Err(SolidError::Unsupported {
                operation: OP,
                reason: "the surface's first partials are not enclosed",
            });
        };
        Ok((Ivl::from(su) * Ivl::from(over_u) + Ivl::from(sv) * Ivl::from(over_v)).hi)
    }
}

fn scaled(v: V3<Ivl>, a: Ivl) -> V3<Ivl> {
    V3 {
        x: v.x * a,
        y: v.y * a,
        z: v.z * a,
    }
}

fn plus(a: V3<Ivl>, b: V3<Ivl>) -> V3<Ivl> {
    V3 {
        x: a.x + b.x,
        y: a.y + b.y,
        z: a.z + b.z,
    }
}

/// A cut that keeps at least this share of its piece's slack has stopped shrinking it: the
/// slack is the overshoot of the piece's UV box past its net's end, which a shorter piece
/// halves while the box is wider than the trim's own overshoot, and keeps once it is not
/// ([`PieceBound::closes`]).
const SLACK_KEPT: f64 = 0.75;

/// The bound of one piece of a bisection: its end values, its second-order term, the
/// surface's slack past its net, and the term with the slack added (`h² / 8 sup |g''| +
/// slack`, rounded up), the piece's bound being the end values plus the last.
#[derive(Clone, Copy)]
struct PieceBound {
    ends: f64,
    term: f64,
    slack: f64,
    with_slack: f64,
}

impl PieceBound {
    /// A piece of no slack (`with_slack` the term itself).
    fn exact(ends: f64, term: f64) -> Self {
        Self {
            ends,
            term,
            slack: 0.0,
            with_slack: term,
        }
    }

    /// `term` (an enclosure, rounded up here) with `slack` added.
    fn with(ends: f64, term: Ivl, slack: f64) -> Option<Self> {
        let b = Self {
            ends,
            term: term.hi,
            slack,
            with_slack: (term + Ivl::from(slack)).hi,
        };
        (b.term.is_finite() && b.with_slack.is_finite()).then_some(b)
    }

    /// Whether the piece closes: its second term with the slack is at most a `relative` of
    /// its end values or `floor`; or its second term alone is and the cut that made it kept
    /// at least [`SLACK_KEPT`] of its parent's slack `parent` (infinite for a first piece):
    /// cutting it further would leave the slack as it is, so a piece held open by it would be
    /// cut down to [`MAX_DEPTH`] all along its stretch and spend the [`MAX_PIECES`] the other
    /// pieces need (#18166, `single_face_fillet1019_8`: a trim running past its surface's
    /// net, the slack 1.3e-6, held the bound at 0.098 for a gap of 2.2e-4). Closing decides
    /// only how tight the bound is, never whether it holds.
    fn closes(&self, parent: f64, relative: f64, floor: f64) -> bool {
        let at_most = (relative * self.ends).max(floor).max(CLOSE_ABSOLUTE);
        self.with_slack <= at_most
            || (self.term <= at_most && self.slack > 0.0 && self.slack >= SLACK_KEPT * parent)
    }
}

/// The bound of one piece as `(end values, second-order term with the slack)`: the gap over
/// `[a, b]` is at most their sum ([`piece`]).
///
/// # Errors
///
/// Those of [`piece`].
pub(crate) fn piece_bound(
    cn: &NurbsCurve,
    wn: &NurbsCurve,
    s: &NetSurface,
    a: f64,
    b: f64,
) -> Result<Option<(f64, f64)>> {
    Ok(piece(cn, wn, s, a, b)?.map(|p| (p.ends, p.with_slack)))
}

/// The bound of one piece ([`second_term`]).
fn piece(
    cn: &NurbsCurve,
    wn: &NurbsCurve,
    s: &NetSurface,
    a: f64,
    b: f64,
) -> Result<Option<PieceBound>> {
    piece_with_ends(cn, wn, s, a, b, &mut std::collections::HashMap::new())
}

/// The distance, rounded up, between the curve's point at `t` and the surface's at the
/// correspondence's: a piece's end value. `None` where either is not enclosed.
fn end_value(cn: &NurbsCurve, wn: &NurbsCurve, s: &NetSurface, t: f64) -> Result<Option<f64>> {
    let at = Ivl::from(t);
    let c = curve_derivs_over(cn, at, 0, None)?;
    let w = curve_derivs_over(wn, at, 0, None)?;
    let (Some(c0), Some(_)) = (c.first().copied(), w.first()) else {
        return Ok(None);
    };
    let surf = s.partials(&w, 0, 0)?.0.at(0, 0);
    Ok(norm_upper(minus(c0, surf)))
}

/// [`piece`], the end values taken from `ends` (the value at a parameter, by its bits) where
/// the piece before or after this one has evaluated it, and kept there: a bisection cuts a
/// piece at its middle, and the two halves, like two pieces side by side, evaluate the same
/// end value at the parameter they share, which is the same number each time.
fn piece_with_ends(
    cn: &NurbsCurve,
    wn: &NurbsCurve,
    s: &NetSurface,
    a: f64,
    b: f64,
    ends: &mut std::collections::HashMap<u64, Option<f64>>,
) -> Result<Option<PieceBound>> {
    let mut largest = 0.0_f64;
    for t in [a, b] {
        let g = if let Some(g) = ends.get(&t.to_bits()) {
            *g
        } else {
            let g = end_value(cn, wn, s, t)?;
            ends.insert(t.to_bits(), g);
            g
        };
        let Some(g) = g else {
            return Ok(None);
        };
        largest = largest.max(g);
    }
    let span = Ivl::new(a, b);
    let cd = curve_derivs_over(cn, span, 2, None)?;
    let wd = uv_derivs_over(wn, span, 2)?;
    let (Some(c1), Some(c2)) = (cd.get(1), cd.get(2)) else {
        return Ok(None);
    };
    let h = Ivl::from(b) - Ivl::from(a);
    let term = second_term(s, &wd, *c1, *c2, h, false)?;
    Ok(term.and_then(|(term, slack)| PieceBound::with(largest, term, slack)))
}

/// `ψ`'s value and derivatives up to `ld` over `t`, its value clamped to `range`: `ψ` is a
/// non-rational B-spline whose control values lie in `range` ([`reparametrisation`]), so by the
/// convex hull property its values do as well. `None` when they are not enclosed.
fn psi_over(psi: &NurbsCurve, t: Ivl, ld: usize, [lo, hi]: [f64; 2]) -> Result<Option<Vec<Ivl>>> {
    let mut out: Vec<Ivl> = curve_derivs_over(psi, t, ld, None)?
        .iter()
        .map(|d| d.x)
        .collect();
    let Some(r) = out.first_mut() else {
        return Ok(None);
    };
    let (a, b) = (r.lo.max(lo), r.hi.min(hi));
    if !(a <= b && out.iter().all(|d| d.is_finite())) {
        return Ok(None);
    }
    if let Some(r) = out.first_mut() {
        *r = Ivl::new(a, b);
    }
    Ok(Some(out))
}

/// Not upstream (#22037): a UV curve's value and derivatives up to `ld` over `s`, each
/// enclosed both as [`curve_derivs_over`] gives it and about the curve's point at the middle
/// of `s` ([`curve_derivs_over_about`], that point added back to the value), and the two
/// intersected: each holds the curve's, so their intersection does.
///
/// The value is the box the surface's partials are enclosed over, and its overshoot past the
/// net's end is the slack the bisection adds ([`NetSurface::partials`]). Enclosed from the
/// origin, a rational curve's quotient by its weight widens the box by the weights' change
/// times the curve's distance from the origin, to first order in the piece: a circle trim
/// tangent to its patch's side runs past it by about `0.76 h` at `(0, -10)` (`cylinder.smb`'s
/// cap, a piece `h = 1.9e-3` long past by `1.4e-3`), so the slack shrank only as fast as the
/// pieces, and the bisection ran out of pieces about each tangency with the bound at `0.097`.
/// About the middle the quotient carries the curve's distance from that point instead, of the
/// order of the piece: the box is within a second-order term of the curve's range, and its
/// overshoot past a side the curve is tangent to is of the order of `h^2` (#22037).
fn uv_derivs_over(wn: &NurbsCurve, s: Ivl, ld: usize) -> Result<Vec<V3<Ivl>>> {
    let plain = curve_derivs_over(wn, s, ld, None)?;
    if s.lo >= s.hi {
        return Ok(plain);
    }
    let middle = curve_derivs_over(wn, Ivl::from(s.mid()), 0, None)?;
    let Some(c) = middle.first().map(|p| [p.x.mid(), p.y.mid(), p.z.mid()]) else {
        return Ok(plain);
    };
    if !c.iter().all(|x| x.is_finite()) {
        return Ok(plain);
    }
    let about = curve_derivs_over_about(wn, s, ld, None, c)?;
    let meet = |a: Ivl, b: Ivl| {
        let m = Ivl::new(a.lo.max(b.lo), a.hi.min(b.hi));
        // (each holds the curve's: they meet, but where either is not finite, or not an
        // interval, the one from the origin stands)
        if a.is_finite() && b.is_finite() && m.lo <= m.hi {
            m
        } else {
            a
        }
    };
    let [cx, cy, cz] = c;
    Ok(plain
        .iter()
        .zip(&about)
        .enumerate()
        .map(|(d, (p, q))| {
            let q = if d == 0 {
                V3 {
                    x: q.x + Ivl::from(cx),
                    y: q.y + Ivl::from(cy),
                    z: q.z + Ivl::from(cz),
                }
            } else {
                *q
            };
            V3 {
                x: meet(p.x, q.x),
                y: meet(p.y, q.y),
                z: meet(p.z, q.z),
            }
        })
        .collect())
}

/// The curve, the trim and the reparametrisation [`trim_image_gap_bound`] compares, with
/// the knots each may have a corner at ([`kinks`]) and those each may jump at ([`jumps`]).
struct Sides<'a> {
    curve: &'a NurbsCurve,
    trim: &'a NurbsCurve,
    psi: &'a NurbsCurve,
    curve_kinks: Vec<f64>,
    trim_kinks: Vec<f64>,
    curve_jumps: Vec<f64>,
    trim_jumps: Vec<f64>,
    range: [f64; 2],
}

/// The enclosure of the gap at one trim parameter.
fn reparametrised_endpoint(sides: &Sides<'_>, s: &NetSurface, t: f64) -> Result<Option<f64>> {
    let Some(r) = psi_over(sides.psi, Ivl::from(t), 0, sides.range)? else {
        return Ok(None);
    };
    let Some(&r0) = r.first() else {
        return Ok(None);
    };
    gap_at(sides, s, r0, t)
}

/// The enclosure of the gap at the trim parameter `t`, the curve taken over `at`: the
/// enclosure of `ψ(t)` ([`reparametrised_endpoint`]), or one parameter of the curve alone.
fn gap_at(sides: &Sides<'_>, s: &NetSurface, at: Ivl, t: f64) -> Result<Option<f64>> {
    let c = curve_derivs_over(sides.curve, at, 0, None)?;
    let w = curve_derivs_over(sides.trim, Ivl::from(t), 0, None)?;
    let (Some(c0), Some(_)) = (c.first().copied(), w.first()) else {
        return Ok(None);
    };
    let surf = s.partials(&w, 0, 0)?.0.at(0, 0);
    Ok(norm_upper(minus(c0, surf)))
}

/// Not upstream: how many equal pieces of the range [`gap_shown_past`] looks at the ends of:
/// each end of the bisection's first pieces ([`FIRST_PIECES`]) is one.
const SHOWN_PAST_PIECES: usize = 4 * FIRST_PIECES;

/// Not upstream: how many equal pieces of each knot span of the trim, and of the curve with its
/// knots taken as trim parameters, inside the range [`gap_shown_past`] looks at the ends of
/// besides: a fitted trim's gap swings once or twice a span. Only where the parameters are
/// looked at changes; each one still gives a proved lower bound.
const SHOWN_PAST_SPAN_PIECES: usize = 4;

/// Not upstream: the most parameters [`gap_shown_past`] looks at (the spans' pieces are left
/// out past it).
const SHOWN_PAST_MOST: usize = 4096;

/// Not upstream: whether the gap at one of the parameters looked at, rounded down, and `slack`
/// with it, is past `over`: the ends of [`SHOWN_PAST_PIECES`] equal pieces of the range, then
/// of [`SHOWN_PAST_SPAN_PIECES`] equal pieces of each knot span of the trim and of the curve.
/// Every bound of the gap over the range is then past `over` too. A parameter whose gap is not
/// enclosed, or whose evaluation fails, shows nothing. The kernel's cancel token is polled
/// before each parameter.
///
/// # Errors
///
/// The kernel's unported and cancelled statuses.
fn gap_shown_past(
    k: &Kernel,
    sides: &Sides<'_>,
    s: &NetSurface,
    slack: f64,
    over: f64,
) -> Result<bool> {
    let [lo, hi] = sides.range;
    let mut ts: Vec<f64> = (0..=SHOWN_PAST_PIECES)
        .map(|j| {
            if j == SHOWN_PAST_PIECES {
                hi
            } else {
                lo + (hi - lo) * (j as f64) / (SHOWN_PAST_PIECES as f64)
            }
        })
        .collect();
    for knots in [&sides.trim.u, &sides.curve.u] {
        let mut breaks = vec![lo];
        breaks.extend(knots.iter().copied().filter(|&x| lo < x && x < hi));
        breaks.push(hi);
        breaks.dedup();
        if ts.len() + breaks.len() * SHOWN_PAST_SPAN_PIECES > SHOWN_PAST_MOST {
            continue;
        }
        for w in breaks.windows(2) {
            let &[a, b] = w else {
                continue;
            };
            ts.extend(
                (1..SHOWN_PAST_SPAN_PIECES)
                    .map(|j| a + (b - a) * (j as f64) / (SHOWN_PAST_SPAN_PIECES as f64)),
            );
        }
    }
    let at_least = |t: f64| -> Result<Option<f64>> {
        let Some(r) = psi_over(sides.psi, Ivl::from(t), 0, sides.range)? else {
            return Ok(None);
        };
        let Some(&at) = r.first() else {
            return Ok(None);
        };
        let c = curve_derivs_over(sides.curve, at, 0, None)?;
        let w = curve_derivs_over(sides.trim, Ivl::from(t), 0, None)?;
        let (Some(c0), Some(_)) = (c.first().copied(), w.first()) else {
            return Ok(None);
        };
        Ok(norm_lower(minus(c0, s.partials(&w, 0, 0)?.0.at(0, 0))))
    };
    for t in ts {
        k.check_cancelled(OP)?;
        let g = match at_least(t) {
            Ok(g) => g,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => None,
        };
        if g.is_some_and(|g| (Ivl::from(g) + Ivl::from(slack)).lo > over) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The values of the increasing list `at` strictly between `lo` and `hi`.
fn between(at: &[f64], lo: f64, hi: f64) -> &[f64] {
    at.get(at.partition_point(|&x| x <= lo)..at.partition_point(|&x| x < hi))
        .unwrap_or(&[])
}

/// The values of the increasing list `at` from `lo` to `hi`, both taken in.
fn from_to(at: &[f64], lo: f64, hi: f64) -> &[f64] {
    at.get(at.partition_point(|&x| x < lo)..at.partition_point(|&x| x <= hi))
        .unwrap_or(&[])
}

/// How far the curve `cn` jumps at its knot `y` ([`jumps`]), rounded up: from its points
/// over the last units in the last place before `y`, which are the span's that ends there
/// and hold that span's limit at `y` (an interval that ends on a knot is the span it lies
/// in, [`curve_derivs_over`]), to its point at `y`, the span's that starts there. `None`
/// when it is not enclosed.
fn jump_size(cn: &NurbsCurve, y: f64) -> Result<Option<f64>> {
    step_at_knot(cn, y, 0)
}

/// How far the curve `cn`'s first derivative steps at its knot `y` ([`kinks`]), rounded up:
/// [`jump_size`] of `C'`, the one-sided derivatives taken as that takes the one-sided
/// points. A joint of two spans that is smooth in fact (a curve cut into Bézier pieces)
/// steps by the rounding of its control points only.
fn turn_size(cn: &NurbsCurve, y: f64) -> Result<Option<f64>> {
    step_at_knot(cn, y, 1)
}

/// The size, rounded up, of the step of the curve `cn`'s derivative of order `d` at its
/// knot `y`: from its enclosure over the last units in the last place before `y` (the
/// span's that ends there, which holds that span's limit at `y`) to its value at `y` (the
/// span's that starts there). `None` when it is not enclosed.
fn step_at_knot(cn: &NurbsCurve, y: f64, d: usize) -> Result<Option<f64>> {
    let before = y - (y.abs() * f64::EPSILON).max(f64::MIN_POSITIVE);
    if !(before.is_finite() && before < y) {
        return Ok(None);
    }
    let after = curve_derivs_over(cn, Ivl::from(y), d, None)?;
    let limit = curve_derivs_over(cn, Ivl::new(before, y), d, None)?;
    let (Some(&after), Some(&limit)) = (after.get(d), limit.get(d)) else {
        return Ok(None);
    };
    Ok(norm_upper(minus(after, limit)))
}

/// The times `ψ` may cross one parameter of the curve in the piece `[a, b]`, `p1` its
/// derivative there: once where it does not turn there (the identity, or `ψ'` of one
/// sign), else as often as a polynomial of its degree may on each of its spans the piece
/// meets.
fn crossings(sides: &Sides<'_>, [a, b]: [f64; 2], p1: Ivl) -> usize {
    if is_identity(sides.psi) || p1.lo >= 0.0 || p1.hi <= 0.0 {
        return 1;
    }
    let knots = sides
        .psi
        .u
        .chunk_by(|x, y| x == y)
        .filter(|run| run.first().is_some_and(|&x| a < x && x < b))
        .count();
    sides.psi.p.max(1).saturating_mul(knots + 1)
}

/// The end values and the first-order term of a piece `[a, b]` that `g` jumps in
/// ([`piece_reparametrised`], which has the argument): `ends` and `term` are what the
/// piece's two ends and its slope give, `r0` the range `ψ` sweeps over the piece and `p1`
/// its derivative there. They come back as they are where `g` jumps once at most in the
/// piece. For more, the gap at each jump whose parameter is known joins the end values,
/// and the size of each jump of the curve that `ψ` crosses at a parameter nothing gives
/// joins the term, once more than the times `ψ` may cross it. `None` when one of them is
/// not enclosed.
fn across_jumps(
    sides: &Sides<'_>,
    s: &NetSurface,
    [a, b]: [f64; 2],
    [r0, p1]: [Ivl; 2],
    (mut ends, mut term): (f64, Ivl),
    mut endpoint: impl FnMut(f64) -> Result<Option<f64>>,
) -> Result<Option<(f64, Ivl)>> {
    let identity = is_identity(sides.psi);
    let of_trim: Vec<f64> = sides
        .trim_jumps
        .iter()
        .copied()
        .filter(|&x| a <= x && x <= b)
        .collect();
    let of_curve: Vec<f64> = sides
        .curve_jumps
        .iter()
        .copied()
        .filter(|&y| r0.lo <= y && y <= r0.hi)
        .collect();
    let crossings = crossings(sides, [a, b], p1);
    if of_trim.len() + crossings.saturating_mul(of_curve.len()) < 2 {
        return Ok(Some((ends, term)));
    }
    for &x in of_trim.iter().filter(|&&x| a < x && x < b) {
        let Some(g) = endpoint(x)? else {
            return Ok(None);
        };
        ends = ends.max(g);
    }
    for &y in &of_curve {
        if !identity {
            let Some(size) = jump_size(sides.curve, y)? else {
                return Ok(None);
            };
            term = term + Ivl::from(crossings as f64 + 1.0) * Ivl::from(size);
        } else if y < b {
            let Some(g) = gap_at(sides, s, Ivl::from(y), y)? else {
                return Ok(None);
            };
            ends = ends.max(g);
        }
    }
    Ok(Some((ends, term)))
}

/// A split adds one new endpoint. The original endpoints are also used by its children, and
/// neighbouring pieces share an endpoint. The rounded enclosure depends only on the parameter
/// bits and the geometry and correspondence fixed for this cache.
fn cached_trim_endpoint(
    bounds: &mut BTreeMap<u64, f64>,
    t: f64,
    evaluate: impl FnOnce() -> Result<Option<f64>>,
) -> Result<Option<f64>> {
    match bounds.entry(t.to_bits()) {
        Entry::Occupied(entry) => Ok(Some(*entry.get())),
        Entry::Vacant(entry) => {
            let bound = evaluate()?;
            if let Some(value) = bound {
                entry.insert(value);
            }
            Ok(bound)
        }
    }
}

/// The bound of one piece `[a, b]` of the trim's parameter `s` of `g = C(ψ(s)) - S(W(s))`:
/// `(end values, second-order term)`, with `(C o ψ)' = C'(ψ) ψ'` and
/// `(C o ψ)'' = C''(ψ) ψ'^2 + C'(ψ) ψ''`, `C`'s derivatives enclosed over the range `ψ` sweeps.
/// Where the trim has a knot inside the piece, or `ψ` sweeps over one of the curve's, that it
/// may not be C^1 across, `g` is only Lipschitz there: the term is `h sup |g'|`, with the
/// one-sided derivatives hulled (as for a C^0 knot line of the surface).
///
/// Where `ψ` is the identity ([`is_identity`]: the gap at equal parameters, and the identity
/// tried before a fitted `ψ`), the range it sweeps over the piece is the piece itself, and
/// its derivatives are 1 and 0. They are taken so, not from `ψ`'s evaluation, whose
/// enclosure of the range is a few units in the last place wider at either end: that
/// enclosure ran past a knot the piece ends on, so a piece that ends on a corner of the
/// curve was bounded as one across it, to the first order, and so were the halves of it
/// that end there, at every depth (tangency-labs/solidcraft#25065: a tenth of the pieces
/// of one shell's trim bounds).
///
/// A piece that ends on a corner the curve is continuous at (a knot of multiplicity its
/// degree) has none inside it, and the second-order term holds for it. The term bounds
/// `|g - ℓ|` (`ℓ` the chord of the end values) by `h² / 8 sup |g''|` where `g` is C^1 on
/// the closed piece and `g''` is bounded on the open parts between its knots, and both are
/// asked of `g` on `[a, b]` alone. There the curve is, up to the corner and at it, the
/// polynomial of the span that ends on it, and its derivatives at the corner are that
/// span's, the one-sided ones. They are the ones enclosed: [`curve_derivs_over`] over an
/// interval that ends on a knot takes the span the interval lies in and not the next one's
/// end point, and over one that starts on a knot the span that starts there. (The trim's
/// side is taken so too, and so are [`certified_gap`]'s pieces, which are cut at the
/// corners.)
///
/// A knot the curve or the trim may jump at (of multiplicity above its degree, [`jumps`])
/// is no such corner. The value at it is the span's that starts there, so a piece that
/// ends on it has there an end value of the far side: the chord of its end values says
/// nothing of the piece, and the second-order term proves nothing. (A trim that covers
/// less of the way than its curve up to such a knot and jumps to its place at it has no
/// gap at the knot and none in its second derivative.) Such a knot counts on a piece's end
/// as it does inside it, for the trim and, under either `ψ`, for the curve, and the piece
/// takes the first-order term, which holds for one such knot: each side of the jump is
/// reached from the piece's end on that side, `|g(s)| <= |g(end)| + h sup |g'|`.
///
/// More than one jump in a piece leaves a stretch between two of them that neither end of
/// the piece reaches: `g` is continuous along a stretch, with the slope enclosed, and not
/// across a jump. (A trim that jumps away from its curve and back inside one piece has no
/// gap at either end of it and no slope.) [`across_jumps`] counts the jumps in the piece,
/// the trim's in it and the curve's in the range `ψ` sweeps, each of the curve's as often
/// as `ψ` may cross it there: once under the identity and where `ψ'` keeps one sign over
/// the piece, and else at most `ψ`'s degree times on each of its spans the piece meets.
/// For two or more:
///
/// - A jump at a known parameter starts a stretch with the value `g` has at it, the far
///   side's, so that value joins the end values and each stretch is reached from its own
///   start, the piece's or such a jump: `|g(s)| <= |g(start)| + h sup |g'|`. The trim's
///   jumps are at their knots, and `endpoint` there takes the trim at the knot itself.
///   Under the identity the curve's are at theirs, and the curve is taken at the knot
///   alone ([`gap_at`]): `endpoint`'s enclosure of `ψ` at it is a few units in the last
///   place wide and may end on the knot, which is the span before the jump. A jump of the
///   curve on the piece's end `b` starts no stretch of this piece but the next one's
///   first (at the range's end the curve is the one before the jump, as `ψ`'s clamped
///   enclosure has it). These are values of `g`, as the two ends' are.
/// - Under a fitted `ψ` nothing gives the parameter where it crosses a jump of the curve.
///   `g` changes there by the curve's jump ([`jump_size`]) and by nothing else, so from
///   the last known start before `s` the bound above holds with the sizes of the curve's
///   jumps crossed between the two added, each as often as `ψ` may cross it; and once
///   more, for a start that `ψ` takes to such a knot exactly, where its enclosure may end
///   on the knot and give the curve's point before the jump. That sum joins the term and
///   not the end values: it is no value of `g`, and it holds the piece open until a cut
///   parts the jumps, where the bound is the one of a single jump again.
///
/// A fitted `ψ` has no such range: its control values are rounded, it takes a corner's
/// parameter at no piece's end, and only its enclosure says what the piece sweeps. A corner
/// inside the enclosure, were it only by the enclosure's rounding, is taken as crossed: the
/// first-order term holds either way.
///
/// The first-order term falls only with the piece's length, so a piece across a corner of
/// the curve is cut until that term closes it, and so is each half that still holds the
/// corner. Where the corner is a joint that is smooth in fact, the second-order term with
/// the joint's own step added ([`across_joints`]) is far smaller. It is tried where the
/// first-order bound is above `enough`, the bound the caller needs, and taken only where it
/// is at most `enough`: a piece then closes where it would have been cut, with a bound the
/// caller accepts as it is, and every other piece is bounded as before.
fn piece_reparametrised(
    sides: &Sides<'_>,
    s: &NetSurface,
    a: f64,
    b: f64,
    centre: bool,
    endpoint: impl FnMut(f64) -> Result<Option<f64>>,
) -> Result<Option<PieceBound>> {
    piece_reparametrised_within(sides, s, a, b, centre, f64::NEG_INFINITY, endpoint)
}

/// [`piece_reparametrised`] for a caller that needs a bound of at most `enough`
/// ([`bisect_core`] closes such a piece as it stands).
fn piece_reparametrised_within(
    sides: &Sides<'_>,
    s: &NetSurface,
    a: f64,
    b: f64,
    centre: bool,
    enough: f64,
    mut endpoint: impl FnMut(f64) -> Result<Option<f64>>,
) -> Result<Option<PieceBound>> {
    let Sides {
        curve: cn,
        trim: wn,
        psi,
        range,
        ..
    } = *sides;
    let mut ends = 0.0_f64;
    for t in [a, b] {
        let Some(g) = endpoint(t)? else {
            return Ok(None);
        };
        ends = ends.max(g);
    }
    let span = Ivl::new(a, b);
    // (`ψ`'s range and first two derivatives over the piece)
    let (r0, p1, p2) = if is_identity(psi) {
        (span, Ivl::from(1.0), Ivl::from(0.0))
    } else {
        let Some(r) = psi_over(psi, span, 2, range)? else {
            return Ok(None);
        };
        let (Some(&r0), Some(&p1), Some(&p2)) = (r.first(), r.get(1), r.get(2)) else {
            return Ok(None);
        };
        (r0, p1, p2)
    };
    let cd = if centre {
        curve_derivs_for_gap(cn, r0, 2)?
    } else {
        curve_derivs_over(cn, r0, 2, None)?
    };
    let wd = uv_derivs_over(wn, span, 2)?;
    let (Some(c1), Some(c2), Some(w1)) = (cd.get(1), cd.get(2), wd.get(1)) else {
        return Ok(None);
    };
    let cp = scaled(*c1, p1);
    let h = Ivl::from(b) - Ivl::from(a);
    let surf_centre = centre && s.far_from_origin;
    let corner = !(between(&sides.trim_kinks, a, b).is_empty()
        && between(&sides.curve_kinks, r0.lo, r0.hi).is_empty()
        && from_to(&sides.trim_jumps, a, b).is_empty()
        && from_to(&sides.curve_jumps, r0.lo, r0.hi).is_empty());
    if corner {
        let (p, slack) = s.partials_with(&wd, 1, 0, surf_centre)?;
        let sw = plus(scaled(p.at(1, 0), w1.x), scaled(p.at(0, 1), w1.y));
        let Some(m) = norm_upper(minus(cp, sw)) else {
            return Ok(None);
        };
        let first_order = (ends, h * Ivl::from(m));
        let Some((first_ends, term)) =
            across_jumps(sides, s, [a, b], [r0, p1], first_order, endpoint)?
        else {
            return Ok(None);
        };
        let first = PieceBound::with(first_ends, term, slack);
        let within = |p: &PieceBound| (Ivl::from(p.ends) + Ivl::from(p.with_slack)).hi <= enough;
        if ends <= enough && !first.as_ref().is_some_and(within) {
            let cpp = plus(scaled(*c2, p1 * p1), scaled(*c1, p2));
            let second = across_joints(sides, s, [a, b], [r0, p1], &wd, cpp, surf_centre)?;
            let second = second.and_then(|(term, slack)| PieceBound::with(ends, term, slack));
            if second.as_ref().is_some_and(within) {
                return Ok(second);
            }
        }
        return Ok(first);
    }
    let cpp = plus(scaled(*c2, p1 * p1), scaled(*c1, p2));
    let term = second_term(s, &wd, cp, cpp, h, surf_centre)?;
    Ok(term.and_then(|(term, slack)| PieceBound::with(ends, term, slack)))
}

/// The second-order term, with the surface's slack, of a piece `[a, b]` that holds corners
/// of the curve and no other ([`piece_reparametrised`]): `h² / 8 sup |g''| + h / 4 Σ |e_i|`,
/// the `e_i` the steps of `g'` at the corners. `r0` is the range `ψ` sweeps over the piece
/// and `p1` its derivative there, `wd` the trim's derivatives, `cpp` the second of `C o ψ`
/// with `C`'s hulled over the spans `r0` meets. `None` where the piece has a
/// corner of the trim, a jump of either, or a knot line the surface is not C¹ across, or
/// the term is not enclosed.
///
/// `g` is continuous on the piece, and C¹ apart from the parameters `s_i` where `ψ` crosses
/// a corner `y` of the curve: the trim has no corner inside the piece, `ψ` has none at all
/// ([`bound_trim_pair`] refuses one that has), the surface is C¹ over the trim's box, and
/// the curve is continuous at a corner. Between those parameters `g'` is Lipschitz with
/// `g''` in the enclosure `cpp - (S o W)''` where it exists (the spans' second derivatives
/// hulled, as the second-order term has them). With `ℓ` the chord of the end values,
/// `d = g - ℓ` vanishes at both ends, has `d'' = g''`, and `d'` steps by `e_i` at `s_i`, so
///
/// `d(t) = -∫ G(t, s) g''(s) ds - Σ G(t, s_i) e_i`,
///
/// with `G(t, s) = (min(t, s) - a)(b - max(t, s)) / h` the Green's function of `-d''` with
/// zero ends: `0 <= G <= h / 4` and `∫ G(t, s) ds = (t - a)(b - t) / 2 <= h² / 8`. Hence
/// `|g| <= |ℓ| + h² / 8 sup |g''| + h / 4 Σ |e_i|`, and `|ℓ|` is at most the larger end
/// value.
///
/// At `s_i` the step is `e_i = (C'(y+) - C'(y-)) ψ'(s_i)`: `S o W` and `ψ` are C¹ there.
/// Its size is at most the curve's own step ([`turn_size`]) times the largest `|ψ'|` over
/// the piece. Each corner in `r0` is counted as often as `ψ` may cross it
/// ([`crossings`]); where `ψ` only touches it, or stays on it, `ψ' = 0` there and `g'` does
/// not step. A corner that is in `r0` by the enclosure's rounding alone is counted too,
/// which only adds to the bound.
fn across_joints(
    sides: &Sides<'_>,
    s: &NetSurface,
    [a, b]: [f64; 2],
    [r0, p1]: [Ivl; 2],
    wd: &[V3<Ivl>],
    cpp: V3<Ivl>,
    centre: bool,
) -> Result<Option<(Ivl, f64)>> {
    if !(between(&sides.trim_kinks, a, b).is_empty()
        && from_to(&sides.trim_jumps, a, b).is_empty()
        && from_to(&sides.curve_jumps, r0.lo, r0.hi).is_empty())
    {
        return Ok(None);
    }
    let mut steps = Ivl::from(0.0);
    for &y in between(&sides.curve_kinks, r0.lo, r0.hi) {
        let Some(size) = turn_size(sides.curve, y)? else {
            return Ok(None);
        };
        steps = steps + Ivl::from(size);
    }
    let speed = p1.lo.abs().max(p1.hi.abs());
    let times = crossings(sides, [a, b], p1) as f64;
    let h = Ivl::from(b) - Ivl::from(a);
    let partials = match s.partials_with(wd, 2, 1, centre) {
        Ok(p) => p,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    let Some((second, slack)) = second_order_term(partials, wd, cpp, h) else {
        return Ok(None);
    };
    let joints = h * Ivl::from(0.25) * Ivl::from(times) * Ivl::from(speed) * steps;
    Ok(Some((second + joints, slack)))
}

/// `h² / 8 sup |c2 - (S o W)''|` with the surface's slack, where the surface is C¹ across
/// every knot line the trim's box crosses and `p` are its partials there:
/// `(S o W)'' = S_uu u'^2 + 2 S_uv u'v' + S_vv v'^2 + S_u u'' + S_v v''`. `None` when it is
/// not enclosed.
fn second_order_term(
    (p, slack): (Partials<Ivl>, f64),
    wd: &[V3<Ivl>],
    c2: V3<Ivl>,
    h: Ivl,
) -> Option<(Ivl, f64)> {
    let (w1, w2) = (wd.get(1)?, wd.get(2)?);
    let (u1, v1) = (w1.x, w1.y);
    let (u2, v2) = (w2.x, w2.y);
    let mut swpp = scaled(p.at(2, 0), u1 * u1);
    swpp = plus(swpp, scaled(p.at(1, 1), Ivl::from(2.0) * u1 * v1));
    swpp = plus(swpp, scaled(p.at(0, 2), v1 * v1));
    swpp = plus(swpp, scaled(p.at(1, 0), u2));
    swpp = plus(swpp, scaled(p.at(0, 1), v2));
    norm_upper(minus(c2, swpp)).map(|m| (h * h * Ivl::from(m) * Ivl::from(0.125), slack))
}

/// The second-order term of a piece of length `h` of `g = C~ - S(W)`, where `wd` are `W`'s
/// derivatives over the piece and `c1`, `c2` the first two derivatives of the curve side `C~`
/// there: `h^2 / 8 * sup |g''|`, or `h * sup |g'|` across a knot line the surface is only C^0
/// across (or, where that is smaller, the second order on one side's polynomial continued
/// over the box's sliver past the line, [`NetSurface::partials_along_line`]), enclosed; and
/// apart from it the surface's slack past its net (the box's overshoot past the net's end
/// times the first partials, [`NetSurface::partials`]). `None` when it is not enclosed.
fn second_term(
    s: &NetSurface,
    wd: &[V3<Ivl>],
    c1: V3<Ivl>,
    c2: V3<Ivl>,
    h: Ivl,
    centre: bool,
) -> Result<Option<(Ivl, f64)>> {
    let (Some(w1), Some(_)) = (wd.get(1), wd.get(2)) else {
        return Ok(None);
    };
    let (u1, v1) = (w1.x, w1.y);
    // The second order, where the surface is C^1 across every knot line the box crosses
    let second_order = |p: (Partials<Ivl>, f64)| second_order_term(p, wd, c2, h);
    let term = match s.partials_with(wd, 2, 1, centre) {
        Ok(p) => {
            let Some(term) = second_order(p) else {
                return Ok(None);
            };
            term
        }
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        // a knot line the surface is only C^0 across (a patch corner the curve ends on):
        // g is Lipschitz there, |g(t) - g(a)| <= h sup |g'| with the one-sided partials hulled
        Err(_) => {
            let (p, slack) = s.partials_with(wd, 1, 0, centre)?;
            let sw = plus(scaled(p.at(1, 0), u1), scaled(p.at(0, 1), v1));
            let Some(m) = norm_upper(minus(c1, sw)) else {
                return Ok(None);
            };
            let lipschitz = h * Ivl::from(m);
            // A trim along the line crosses it by a sliver in every piece, and the hull of
            // the two sides' partials is as wide as the piece is long, so that term falls
            // only with the square of the piece's length, at the size of the curve's own
            // second derivative. On the other side's polynomial continued over the sliver
            // the piece is C^2 (`NetSurface::partials_along_line`). Both bounds hold, and
            // the smaller is taken. The slack reported stays the Lipschitz bound's (the
            // box's overshoot past the net's end, which `PieceBound::closes` reads as what
            // a cut may leave as it is); what the bound along the line has above it, the
            // sliver's, is counted in the term. So a piece's term is never larger than
            // before and its slack is the same: a piece closes by the rule it closed by
            // before, or earlier.
            let along = match s.partials_along_line(wd, centre) {
                Ok(p) => second_order(p).map(|(term, along_slack)| {
                    term + Ivl::from((Ivl::from(along_slack) - Ivl::from(slack)).hi.max(0.0))
                }),
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(_) => None,
            };
            match along {
                Some(along) if along.hi < lipschitz.hi => (along, slack),
                _ => (lipschitz, slack),
            }
        }
    };
    Ok(Some(term))
}

/// A proved upper bound on the distance from the curve `curve` to the surface `surface`
/// over its parameters `[lo, hi]` (within its domain), where `uv` is a B-spline of parameters `(u, v, 0)` (the correspondence
/// `W`, on the curve's own parameter). A piece closes once its second term is at most a
/// thousandth of its end values or `floor` (the caller's scale: a hundredth of the gap it
/// expects, below which an excess in the bound changes nothing; a nearest point is found only
/// to some 1e-8 of a parameter, which the bound carries as well). A piece that cannot be cut
/// further is bounded as it stands, so the result is a bound however the pieces ended; `None`
/// when some piece has no bound at all.
///
/// The first pieces are also cut at every [`kinks`] of `C` and of `W` inside `[lo, hi]`:
/// the second-order term bounds `|g − ℓ|` (`ℓ` the chord of the end values) by `h² / 8 sup
/// |g''|` only where `g` is C¹, and the spans' second derivatives, hulled over a piece,
/// know nothing of a jump in the first (a corner of `C` between two pieces' ends would be
/// missed). No piece then has a corner of either inside it: it ends on the corner instead.
///
/// # Errors
///
/// Cancellation (polled at every piece), and the unported statuses of the evaluations.
fn certified_gap(
    k: &Kernel,
    curve: &BSplineCurve,
    uv: &BSplineCurve,
    surface: &NetSurface,
    range: [f64; 2],
    first_pieces: usize,
    floor: f64,
) -> Result<Option<f64>> {
    certified_gap_within(
        k,
        curve,
        uv,
        surface,
        range,
        first_pieces,
        floor,
        f64::NEG_INFINITY,
        None,
    )
}

/// [`certified_gap`] for a caller that only needs the bound where it is above `enough`: a piece
/// whose bound is at most `enough` closes as it stands ([`bisect`]), so the bound is `None`
/// where [`certified_gap`]'s is (but for the pieces it did not cut), at most `enough` where
/// every piece's is, and otherwise the bound of the pieces as they closed. An `enough` of
/// `f64::NEG_INFINITY` is [`certified_gap`].
///
/// With `unbounded`, the flag is set when some piece the bisection evaluated had no bound (and
/// was cut further): the caller can tell a bound from pieces that all had one.
#[allow(clippy::too_many_arguments)]
fn certified_gap_within(
    k: &Kernel,
    curve: &BSplineCurve,
    uv: &BSplineCurve,
    surface: &NetSurface,
    [lo, hi]: [f64; 2],
    first_pieces: usize,
    floor: f64,
    enough: f64,
    unbounded: Option<&Cell<bool>>,
) -> Result<Option<f64>> {
    let (Ok(cn), Ok(wn)) = (NurbsCurve::of(curve), NurbsCurve::of(uv)) else {
        return Ok(None);
    };
    let (Some(&d0), Some(&d1)) = (cn.u.get(cn.p), cn.u.get(cn.n)) else {
        return Ok(None);
    };
    if !(lo.is_finite() && hi.is_finite() && d0 <= lo && lo < hi && hi <= d1) {
        return Ok(None);
    }
    let mut corners = kinks(&cn, lo, hi);
    corners.extend(kinks(&wn, lo, hi));
    corners.sort_by(f64::total_cmp);
    corners.dedup();
    // (the end value at a parameter, which the pieces on either side of it both evaluate)
    let mut ends: std::collections::HashMap<u64, Option<f64>> = std::collections::HashMap::new();
    bisect(
        [lo, hi],
        first_pieces,
        &corners,
        CLOSE_RELATIVE,
        floor,
        [enough, f64::INFINITY],
        None,
        |a, b| {
            k.check_cancelled(OP)?;
            let bound = piece_with_ends(&cn, &wn, surface, a, b, &mut ends);
            if let Some(flag) = unbounded {
                if !matches!(bound, Ok(Some(_))) {
                    flag.set(true);
                }
            }
            bound
        },
    )
}

/// The bisection of `[lo, hi]` that bounds a gap `max |g|` from `piece`'s [`PieceBound`] of
/// each piece (the piece's bound its end values plus its second term with the slack): a piece
/// closes as [`PieceBound::closes`] says (its second term small against its end values or
/// `floor`, and its slack too unless the cut that made it no longer shrank it), and one that
/// cannot be cut further is bounded as it stands. `None` when some piece has no bound at all. Once a closed piece's bound is above
/// `over`, so is the whole bound, and the bisection stops there with an infinite bound (an
/// `over` of `f64::INFINITY` never stops it): the pieces before it are cut exactly as without
/// it, so the comparison of the bound with `over` is the same.
///
/// A piece whose bound is at most `enough` closes as it stands (an `enough` of
/// `f64::NEG_INFINITY` never closes one): for a caller that only asks whether the bound is at
/// most `enough`, the pieces cut further would only tighten what already answers it.
///
/// The first pieces are also cut at every point of `corners` (sorted, distinct) inside
/// `(lo, hi)`, so no first piece has one inside it ([`certified_gap`] passes the curves'
/// [`kinks`]).
///
/// `budget` is the most pieces the bisection may make while it may still show the bound at most
/// `enough`, [`MAX_PIECES`] when `None`. Without one a piece left open when the pieces run out
/// is bounded as it stands, as one cut to the deepest; with one, the gap is then not enclosed
/// (`None`): a caller that only acts on a bound at most a few times its tolerance can afford
/// neither the whole budget nor the looser bound for a gap just within `enough`, which only
/// fine pieces close below it.
///
/// With a budget, the pieces already proved are not cut further. Every end value a piece
/// evaluates is part of the bound of a piece that closes, and no cut lowers it (a cut piece's
/// halves evaluate the same ends), so the bound is at least the largest end value `seen` so far:
/// - a piece whose bound is at most `seen` closes as it stands, since cutting it cannot lower
///   the bound, and closing it keeps the bound's value;
/// - once `seen` is above `over`, so is the bound: it is infinite at once;
/// - once `seen` is above `enough`, the bound is not at most `enough` whatever the cuts, and
///   the pieces still open bound a gap the caller acts on: they get the whole [`MAX_PIECES`],
///   not the budget, which only stops the search for a bound at most `enough`. The pieces the
///   budget stopped before (whatever the order the pieces were reached in) are set aside, and
///   cut on once the other pieces are done if `seen` is then above `enough`; if it is not,
///   the gap is not enclosed.
fn bisect(
    range: [f64; 2],
    first_pieces: usize,
    corners: &[f64],
    relative: f64,
    floor: f64,
    limits: [f64; 2],
    budget: Option<usize>,
    piece: impl FnMut(f64, f64) -> Result<Option<PieceBound>>,
) -> Result<Option<f64>> {
    bisect_with_ends(
        range,
        first_pieces,
        corners,
        relative,
        floor,
        limits,
        budget,
        piece,
        None,
    )
}

/// Outcome of [`bisect_core`], distinguishing a budget-stopped run whose evaluated endpoints
/// stayed within `enough` from an unenclosed gap or one proved past `over`.
#[derive(Debug, Clone, Copy, PartialEq)]
enum BisectOutcome {
    /// A proved finite bound at most `over`.
    Proved(f64),
    /// Proved to exceed `over`.
    ExceedsOver,
    /// Stopped by the piece `budget` while every evaluated endpoint stayed at most `enough`.
    BudgetStopped,
    /// Not enclosed (not due to the piece `budget`).
    Unproved,
    /// Past `enough`, and the caller does not need the bound ([`bisect_core_with`]'s `needed`).
    NotNeeded,
}

/// Not upstream (#19889): [`bisect`], with `ends` (where given) the end value at a parameter
/// that `piece` takes as the end value there: `Some(g)` where `piece` evaluates `g` there
/// (its piece's end values are then the largest of its two and `0`), `None` (or an error
/// other than a cancellation) where it bounds no piece ending there.
///
/// With `ends`, a budget, `over` infinite and `enough` at least `0`, the bisection stops at
/// once with no bound (`None`) where [`bisect`] is sure to: once the budget stops a piece
/// while the bound may still be at most `enough`, no piece is cut further until the largest
/// end value `seen` is above `enough` (each piece still on the stack is bounded or set aside
/// as it stands); where no end value of those pieces is above `enough`, `seen` stays at most
/// `enough`, the pieces set aside stay so, and the gap is not enclosed whatever the pieces'
/// bounds (`over` infinite: no bound stops it first). Only the end values are evaluated for
/// that, not the pieces' second terms: a trim the budget stops on pieces cut at every knot of
/// its reparametrisation (thousands of first pieces) evaluates one piece, not all (the
/// `crashes/2992` union bounds 510 such cut passes, 666k pieces, 50 s of its 58 s). Where an
/// end value is above `enough`, the bisection goes on as [`bisect`]'s.
///
/// # Errors
///
/// Those of `piece`, and a cancellation from `ends`.
fn bisect_with_ends(
    range: [f64; 2],
    first_pieces: usize,
    corners: &[f64],
    relative: f64,
    floor: f64,
    limits: [f64; 2],
    budget: Option<usize>,
    piece: impl FnMut(f64, f64) -> Result<Option<PieceBound>>,
    ends: Option<&mut dyn FnMut(f64) -> Result<Option<f64>>>,
) -> Result<Option<f64>> {
    let (outcome, _) = bisect_core(
        range,
        first_pieces,
        corners,
        relative,
        floor,
        limits,
        budget,
        false,
        false,
        piece,
        ends,
    )?;
    Ok(match outcome {
        BisectOutcome::Proved(bound) => Some(bound),
        BisectOutcome::ExceedsOver => Some(f64::INFINITY),
        BisectOutcome::BudgetStopped | BisectOutcome::Unproved | BisectOutcome::NotNeeded => None,
    })
}

/// [`bisect_with_ends`], with `collapse_unproved` allowing the endpoint look-ahead
/// ([`look_ends`]) even when `over` is finite: a caller that only needs to distinguish
/// `Proved`, `ExceedsOver`, and `BudgetStopped`/`Unproved` does not need to evaluate second
/// partials on every remaining piece once the budget has parked a piece and no remaining
/// endpoint exceeds `enough`. Returns the outcome together with the number of pieces popped.
///
/// With `leap`, a piece that does not close is cut into as many as [`LEAP_LEVELS`] levels of
/// halves at once, as many as its second term says it needs: the term of a piece whose
/// second derivative is enclosed over the piece falls about with the cube of its length (the
/// square of the length times the enclosure's width, which grows with the length), so the
/// halves `j` levels down have a term about `8^-j` of it, and the levels between are not
/// bounded. Where that guess is short, the halves are cut on as without it. The halves are
/// the ones the bisection would reach, so their end values are the same numbers; the bound,
/// the largest over other pieces, is a bound all the same but not the same number: only for a
/// caller that takes every bound at most `enough` alike.
#[allow(clippy::too_many_arguments)]
fn bisect_core(
    range: [f64; 2],
    first_pieces: usize,
    corners: &[f64],
    relative: f64,
    floor: f64,
    limits: [f64; 2],
    budget: Option<usize>,
    collapse_unproved: bool,
    leap: bool,
    piece: impl FnMut(f64, f64) -> Result<Option<PieceBound>>,
    ends: Option<&mut dyn FnMut(f64) -> Result<Option<f64>>>,
) -> Result<(BisectOutcome, u64)> {
    bisect_core_with(
        range,
        first_pieces,
        corners,
        relative,
        floor,
        limits,
        budget,
        collapse_unproved,
        leap,
        piece,
        ends,
        None,
        None,
        None,
    )
}

/// Not upstream: the bounds a caller has no use for ([`bisect_core_with`]): those above `past`.
#[derive(Debug, Clone, Copy)]
struct NoUse {
    /// A bound above it changes nothing the caller does.
    past: f64,
    /// Whether the end values of all the first pieces are looked at before any is bounded: for
    /// a gap that may well be past `past`, which one of them then mostly shows. The pieces take
    /// the same values again.
    look_first: bool,
}

/// Not upstream: asks a caller whether it needs a bound past its `enough` ([`bisect_core_with`]).
pub(crate) type Needed<'n> = &'n dyn Fn() -> Result<bool>;

/// [`bisect_core`], with `ahead` (where given) working pieces out on worker threads before
/// the bisection reaches them ([`Ahead`]): the bisection takes each piece's bound from there
/// where it was worked out, and is otherwise [`bisect_core`]'s, step for step.
///
/// With a budget and `needed`, the bisection asks it once the largest end value is above
/// `enough`, before it cuts the gap to the whole depth: where the caller has no use for a bound
/// past `enough`, it stops there ([`BisectOutcome::NotNeeded`]).
///
/// With `no_use`, the bisection stops ([`BisectOutcome::ExceedsOver`]) once its bound is sure to
/// be above [`NoUse::past`]: at an end value above it (it is part of the bound of a piece that
/// closes, and no cut lowers it, [`bisect`]), or once a closed piece's bound is. A bound at most
/// `past` meets neither, so it is the same number, over the same pieces.
#[allow(clippy::too_many_arguments)]
fn bisect_core_with(
    [lo, hi]: [f64; 2],
    first_pieces: usize,
    corners: &[f64],
    relative: f64,
    floor: f64,
    [enough, over]: [f64; 2],
    budget: Option<usize>,
    collapse_unproved: bool,
    leap: bool,
    mut piece: impl FnMut(f64, f64) -> Result<Option<PieceBound>>,
    mut ends: Option<&mut dyn FnMut(f64) -> Result<Option<f64>>>,
    mut ahead: Option<&mut Ahead<'_>>,
    mut needed: Option<Needed<'_>>,
    no_use: Option<NoUse>,
) -> Result<(BisectOutcome, u64)> {
    if !(lo.is_finite() && hi.is_finite() && lo < hi) || first_pieces == 0 {
        return Ok((BisectOutcome::Unproved, 0));
    }
    let f = |j: usize| {
        if j == first_pieces {
            hi
        } else {
            lo + (hi - lo) * (j as f64) / (first_pieces as f64)
        }
    };
    // (each piece with its parent's slack, infinite for a first piece)
    let mut stack: Vec<(f64, f64, u32, f64)> = Vec::new();
    for i in 0..first_pieces {
        let (mut a, b) = (f(i), f(i + 1));
        let start = a;
        for &x in corners.iter().filter(|&&x| start < x && x < b) {
            stack.push((a, x, 0, f64::INFINITY));
            a = x;
        }
        stack.push((a, b, 0, f64::INFINITY));
    }
    let of_no_use = |bound: f64| no_use.is_some_and(|n| bound > n.past);
    if let (Some(NoUse { past, .. }), Some(end)) = (no_use.filter(|n| n.look_first), ends.as_mut())
    {
        if matches!(
            look_ends(&stack, &mut **end, past, past)?,
            EndsLook::ExceedsOver
        ) {
            return Ok((BisectOutcome::ExceedsOver, 0));
        }
    }
    stack.reverse();
    let mut worst = 0.0_f64;
    let mut made = stack.len();
    let mut evaluated = 0_u64;
    // (the largest end value evaluated, with a budget: the bound is at least it)
    let mut seen = f64::NEG_INFINITY;
    // (the open pieces the budget stopped, in the order they were reached)
    let mut parked: Vec<(f64, f64, u32, f64)> = Vec::new();
    // (whether the end values of the pieces left were looked at, once the budget first stopped
    // a piece: [`bisect_with_ends`])
    let mut ends_looked = ends.is_none()
        || (!collapse_unproved && over != f64::INFINITY)
        || enough.is_nan()
        || enough < 0.0;
    loop {
        while let Some((a, b, depth, parent)) = stack.pop() {
            evaluated = evaluated.saturating_add(1);
            let mid = 0.5 * (a + b);
            let bottom = depth >= MAX_DEPTH || !(a < mid && mid < b);
            // (the budget holds while the bound may still be at most `enough`; a piece that
            // cannot be cut further is bounded as it is: the bound holds whether or not the
            // second term has shrunk, closing only makes it tight)
            let out_of = |seen: f64| {
                let capped = budget.filter(|_| seen <= enough);
                (capped.is_some(), made + 2 > capped.unwrap_or(MAX_PIECES))
            };
            let mut slack = f64::INFINITY;
            let mut levels = 1_u32;
            let got = match ahead.as_deref_mut() {
                Some(ahead) => ahead.take(a, b, depth, &stack, &mut piece),
                None => piece(a, b),
            };
            match got {
                Ok(Some(p)) => {
                    let bound = (Ivl::from(p.ends) + Ivl::from(p.with_slack)).hi;
                    if p.ends > over || of_no_use(p.ends) {
                        return Ok((BisectOutcome::ExceedsOver, evaluated));
                    }
                    if budget.is_some() {
                        seen = seen.max(p.ends);
                    }
                    if seen > enough {
                        if let Some(needed) = needed.take() {
                            if !needed()? {
                                return Ok((BisectOutcome::NotNeeded, evaluated));
                            }
                        }
                    }
                    let (capped, out_of_pieces) = out_of(seen);
                    let proved = budget.is_some() && bound <= seen;
                    let closed = bound <= enough || proved || p.closes(parent, relative, floor);
                    // (an open piece the budget stopped is not bounded as it stands)
                    if !closed && capped && out_of_pieces {
                        parked.push((a, b, depth, parent));
                        if !ends_looked {
                            ends_looked = true;
                            if let Some(end) = ends.as_mut() {
                                match look_ends(&stack, &mut **end, enough, over)? {
                                    EndsLook::AllWithin => {
                                        return Ok((BisectOutcome::BudgetStopped, evaluated));
                                    }
                                    EndsLook::ExceedsOver => {
                                        return Ok((BisectOutcome::ExceedsOver, evaluated));
                                    }
                                    EndsLook::ExceedsEnough => {}
                                }
                            }
                        }
                        continue;
                    }
                    if bottom || out_of_pieces || closed {
                        if bound > over || of_no_use(bound) {
                            return Ok((BisectOutcome::ExceedsOver, evaluated));
                        }
                        worst = worst.max(bound);
                        continue;
                    }
                    slack = p.slack;
                    if leap {
                        levels = leap_levels(p.term, enough - p.ends - p.slack);
                    }
                }
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                // a box past the net, on a knot line of too low a continuity: a smaller piece
                // may clear it; at the bottom the gap is not enclosed
                Ok(None) | Err(_) => {
                    let (capped, out_of_pieces) = out_of(seen);
                    if capped && out_of_pieces {
                        parked.push((a, b, depth, parent));
                        if !ends_looked {
                            ends_looked = true;
                            if let Some(end) = ends.as_mut() {
                                match look_ends(&stack, &mut **end, enough, over)? {
                                    EndsLook::AllWithin => {
                                        return Ok((BisectOutcome::BudgetStopped, evaluated));
                                    }
                                    EndsLook::ExceedsOver => {
                                        return Ok((BisectOutcome::ExceedsOver, evaluated));
                                    }
                                    EndsLook::ExceedsEnough => {}
                                }
                            }
                        }
                        continue;
                    }
                    if bottom || out_of_pieces {
                        return Ok((BisectOutcome::Unproved, evaluated));
                    }
                }
            }
            // (a leap: halves `levels` down at once, while the depth, the budget and the
            // halving allow; one level as before otherwise)
            if levels > 1 {
                let cap = budget
                    .filter(|_| seen <= enough)
                    .unwrap_or(MAX_PIECES)
                    .min(MAX_PIECES);
                let mut halves = vec![(a, mid), (mid, b)];
                let mut down = 1_u32;
                while down < levels && depth + down < MAX_DEPTH && made + 2 * halves.len() <= cap {
                    let mut next = Vec::new();
                    for &(x, y) in &halves {
                        let m = 0.5 * (x + y);
                        if !(x < m && m < y) {
                            break;
                        }
                        next.push((x, m));
                        next.push((m, y));
                    }
                    if next.len() != 2 * halves.len() {
                        break;
                    }
                    halves = next;
                    down += 1;
                }
                made += halves.len();
                for &(x, y) in halves.iter().rev() {
                    stack.push((x, y, depth + down, slack));
                }
                continue;
            }
            made += 2;
            stack.push((mid, b, depth + 1, slack));
            stack.push((a, mid, depth + 1, slack));
        }
        // (a gap the budget stopped while it may still be at most `enough` is not enclosed;
        // past `enough`, the stopped pieces are cut on without it)
        if parked.is_empty() {
            break;
        }
        if seen <= enough {
            return Ok((BisectOutcome::BudgetStopped, evaluated));
        }
        parked.reverse();
        stack.append(&mut parked);
    }
    let outcome = if worst.is_finite() {
        BisectOutcome::Proved(worst)
    } else {
        BisectOutcome::Unproved
    };
    Ok((outcome, evaluated))
}

/// Not upstream: the pieces [`bisect_core_with`] reaches next, worked out ahead on worker
/// threads beside each other ([`crate::beside::work_beside`]). A piece's bound is a function
/// of its two ends alone (its end values and its second term, from the pair's data), so the
/// bound a worker works out is the one the bisection would work out itself, bit for bit: the
/// bisection takes it in its own order, decides every cut, close, park and stop as before,
/// and counts the piece as before. Pieces worked out ahead that the bisection never reaches
/// (it stops early, or a piece closes whose halves were worked out) are dropped.
///
/// The pieces worked out together are the one the bisection needs now, those next on its
/// stack not yet worked out, and, while that is fewer than [`ahead_least`], the halves of
/// those (the pieces it reaches next where they do not close). Halves are only a guess: they
/// are added while at least a third of those worked out so far were taken, as a bisection
/// that closes most of its pieces would only wait for halves it throws away. The first
/// [`AHEAD_AFTER`] pieces are worked out one after another: most bisections end within them,
/// and there handing pieces to the workers costs more than it saves.
pub(crate) struct Ahead<'a> {
    k: &'a Kernel,
    /// A piece's bound on a worker's kernel (the cancel poll included); `None` where the
    /// worker could not work it out (the bisection then works it out itself).
    piece: &'a AheadPiece<'a>,
    /// Made ready before the workers start (their copies of the net).
    prime: &'a dyn Fn(),
    /// Bounds worked out ahead, by the piece's ends' bits, with the work each counted.
    #[allow(clippy::type_complexity)]
    ready: std::collections::HashMap<
        (u64, u64),
        (Option<Result<Option<PieceBound>>>, crate::kernel::Counted),
    >,
    /// Whether pieces are worked out ahead: `None` while the first pieces are worked out
    /// one after another ([`Ahead::serial`] of them so far).
    on: Option<bool>,
    /// The pieces worked out one after another before `on` is decided.
    serial: usize,
    /// The halves worked out ahead (by their ends' bits) that the bisection has not taken
    /// yet, and how many halves were worked out ahead and taken so far.
    guessed: std::collections::HashSet<(u64, u64)>,
    guesses: usize,
    guessed_taken: usize,
}

/// [`Ahead`]'s bound of a piece on a worker's kernel.
type AheadPiece<'p> = dyn Fn(&Kernel, f64, f64) -> Option<Result<Option<PieceBound>>> + Sync + 'p;

/// The fewest pieces [`Ahead`] works out together where the stack holds fewer (halves added):
/// one piece for each of the side-by-side workers, so a batch is one round of them
/// ([`crate::beside::one_round`]), at most [`AHEAD_MOST`].
fn ahead_least() -> usize {
    crate::beside::one_round().min(AHEAD_MOST)
}

/// The most pieces [`Ahead`] works out together.
const AHEAD_MOST: usize = 64;

/// The pieces a bisection works out one after another before [`Ahead`] works pieces out
/// beside it.
const AHEAD_AFTER: usize = 32;

impl<'a> Ahead<'a> {
    fn new(k: &'a Kernel, piece: &'a AheadPiece<'a>, prime: &'a dyn Fn()) -> Self {
        Self {
            k,
            piece,
            prime,
            ready: std::collections::HashMap::new(),
            // (nothing is worked out beside each other here: no net copies, no lists)
            on: crate::beside::declines(k).then_some(false),
            serial: 0,
            guessed: std::collections::HashSet::new(),
            guesses: 0,
            guessed_taken: 0,
        }
    }

    /// The bound of the piece `[a, b]` at `depth`: worked out ahead, or by `piece` itself
    /// (which polls the cancel token, as the kernel's poll here does for a piece worked out
    /// ahead).
    fn take(
        &mut self,
        a: f64,
        b: f64,
        depth: u32,
        stack: &[(f64, f64, u32, f64)],
        piece: &mut impl FnMut(f64, f64) -> Result<Option<PieceBound>>,
    ) -> Result<Option<PieceBound>> {
        if let Some(found) = self.taken(a, b) {
            return found;
        }
        match self.on {
            Some(true) => {}
            Some(false) => return piece(a, b),
            None if self.serial < AHEAD_AFTER => {
                self.serial += 1;
                return piece(a, b);
            }
            None => self.on = Some(true),
        }
        let key = |x: f64, y: f64| (x.to_bits(), y.to_bits());
        let mut batch = vec![(a, b, depth)];
        for &(x, y, d, _) in stack.iter().rev() {
            if batch.len() >= AHEAD_MOST {
                break;
            }
            if !self.ready.contains_key(&key(x, y)) {
                batch.push((x, y, d));
            }
        }
        let needed = batch.len();
        let mut next = 0;
        // (halves only while at least a third of the halves worked out ahead were taken:
        // where the bisection closes most pieces, their halves are work thrown away that it
        // waits for)
        let least = ahead_least();
        let guess = self.guesses < least || 3 * self.guessed_taken >= self.guesses;
        while guess && batch.len() < least {
            let Some(&(x, y, d)) = batch.get(next) else {
                break;
            };
            next += 1;
            let m = 0.5 * (x + y);
            if d < MAX_DEPTH && x < m && m < y {
                batch.push((x, m, d + 1));
                batch.push((m, y, d + 1));
            }
        }
        (self.prime)();
        let piece_on = self.piece;
        let made = crate::beside::work_beside(self.k, batch.len(), |wk, j| {
            let &(x, y, _) = batch.get(j)?;
            piece_on(wk, x, y)
        });
        let Some(made) = made else {
            self.on = Some(false);
            return piece(a, b);
        };
        for (j, (&(x, y, _), answer)) in batch.iter().zip(made).enumerate() {
            if j >= needed {
                self.guesses += 1;
                self.guessed.insert(key(x, y));
            }
            self.ready.insert(key(x, y), answer);
        }
        self.taken(a, b).unwrap_or_else(|| piece(a, b))
    }

    /// The bound of `[a, b]` worked out ahead, its work added to the kernel's counts, after
    /// the kernel's cancel poll.
    fn taken(&mut self, a: f64, b: f64) -> Option<Result<Option<PieceBound>>> {
        let (bound, counted) = self.ready.remove(&(a.to_bits(), b.to_bits()))?;
        if self.guessed.remove(&(a.to_bits(), b.to_bits())) {
            self.guessed_taken += 1;
        }
        let bound = bound?;
        if let Err(e) = self.k.check_cancelled(OP) {
            return Some(Err(e));
        }
        self.k.work_counters.add_counted(&counted);
        Some(bound)
    }
}

/// Not upstream: the pieces on [`bisected_surface_gap_bound`]'s stack worked out ahead on
/// worker threads beside each other ([`crate::beside::work_beside`]), as [`Ahead`] does for
/// [`bisect_core_with`]. A piece's bound ([`surface_piece`]) is a function of its two ends and
/// their nearest points alone, read from the curve and the net (no kernel, no counts), and a
/// worker reads its own copy of the net ([`NetCopies`]), whose memo gives the enclosure worked
/// out afresh: so a bound worked out ahead is the one the bisection would work out itself, bit
/// for bit. The bisection takes them in its own order and decides every cut and close as before.
/// A piece's halves are not guessed: their ends' nearest points are dropped by the bisection
/// when it cuts the piece. The first [`AHEAD_AFTER`] pieces are worked out one after another,
/// as most bisections end within them.
struct StackAhead {
    /// Bounds worked out ahead, by the piece's ends and their nearest points' bits.
    ready: std::collections::HashMap<[u64; 6], Result<Option<PieceBound>>>,
    /// Whether pieces are worked out ahead (not where [`crate::beside::work_beside`]
    /// declines).
    on: bool,
    /// The pieces worked out one after another so far.
    serial: usize,
}

/// A piece of [`StackAhead`]: its ends and their nearest points.
type StackPiece = (f64, f64, [Point2; 2]);

/// [`StackAhead`]'s bound of a piece against a net (the caller's, or a worker's copy).
type StackPieceOn<'p> =
    dyn Fn(&NetSurface, f64, f64, [Point2; 2]) -> Result<Option<PieceBound>> + Sync + 'p;

impl StackAhead {
    fn new(k: &Kernel) -> Self {
        Self {
            ready: std::collections::HashMap::new(),
            on: !crate::beside::declines(k),
            serial: 0,
        }
    }

    fn key((a, b, [wa, wb]): StackPiece) -> [u64; 6] {
        [a, b, wa.x, wa.y, wb.x, wb.y].map(f64::to_bits)
    }

    /// The bound of `piece` against `net`: worked out ahead, or by `piece_on` itself. With it,
    /// the pieces next on `stack` (top last) not worked out yet, at most [`AHEAD_MOST`].
    fn take(
        &mut self,
        k: &Kernel,
        piece: StackPiece,
        stack: &[(f64, f64, [Point2; 2], u32, f64)],
        net: &NetSurface,
        copies: &NetCopies,
        piece_on: &StackPieceOn<'_>,
    ) -> Result<Option<PieceBound>> {
        let (a, b, ends) = piece;
        if let Some(found) = self.ready.remove(&Self::key(piece)) {
            #[cfg(test)]
            STACK_AHEAD_TAKEN.with(|t| t.set(t.get() + 1));
            return found;
        }
        if !self.on || self.serial < AHEAD_AFTER {
            self.serial += 1;
            return piece_on(net, a, b, ends);
        }
        let mut batch = vec![piece];
        for &(x, y, e, _, _) in stack.iter().rev() {
            if batch.len() >= AHEAD_MOST {
                break;
            }
            if !self.ready.contains_key(&Self::key((x, y, e))) {
                batch.push((x, y, e));
            }
        }
        if batch.len() < 2 {
            return piece_on(net, a, b, ends);
        }
        copies.prime(net);
        // (`surface_piece` reads no kernel: the workers' counts are empty)
        let made = crate::beside::work_beside(k, batch.len(), |_, j| {
            let &(x, y, e) = batch.get(j)?;
            copies.with(|net| piece_on(net, x, y, e))
        });
        let Some(made) = made else {
            self.on = false;
            return piece_on(net, a, b, ends);
        };
        for (&p, (answer, _)) in batch.iter().zip(made) {
            if let Some(answer) = answer {
                self.ready.insert(Self::key(p), answer);
            }
        }
        self.ready
            .remove(&Self::key(piece))
            .unwrap_or_else(|| piece_on(net, a, b, ends))
    }
}

#[cfg(test)]
std::thread_local! {
    /// The pieces [`StackAhead`] took worked out ahead, on this thread.
    static STACK_AHEAD_TAKEN: Cell<usize> = const { Cell::new(0) };
}

/// The most levels of halves [`bisect_core`] cuts a piece into at once with `leap` (16
/// pieces).
const LEAP_LEVELS: u32 = 4;

/// The levels of halves a piece whose second term is `term` needs for each to close under
/// `room` (the cutoff less its end values and its slack, which no cut shrinks), the term taken
/// to fall eight times a level ([`bisect_core`]'s `leap`): at least 1, at most
/// [`LEAP_LEVELS`]; 1 where `room` is not positive (the end values and the slack are at the
/// cutoff: the halves are looked at one level down, as without the leap).
fn leap_levels(term: f64, room: f64) -> u32 {
    if !(room > 0.0 && term.is_finite()) {
        return 1;
    }
    let mut levels = 1;
    let mut left = term / 8.0;
    while left > room && levels < LEAP_LEVELS {
        left /= 8.0;
        levels += 1;
    }
    levels
}

/// Not upstream (#19889): `end` for the look at the end values of [`bisect_with_ends`],
/// polling the kernel's cancel token before each value, cached or not, as the pieces it
/// stands in for poll before each piece: a cancellation that arrives during the look
/// cancels the bound instead of letting it finish as "not within".
fn polled_end<'a>(
    k: &'a Kernel,
    mut end: impl FnMut(f64) -> Result<Option<f64>> + 'a,
) -> impl FnMut(f64) -> Result<Option<f64>> + 'a {
    move |t| {
        k.check_cancelled(OP)?;
        end(t)
    }
}

/// Outcome of scanning the remaining stack endpoints in [`bisect_core`].
enum EndsLook {
    /// No endpoint exceeded `enough`.
    AllWithin,
    /// At least one endpoint exceeded `enough`, none exceeded `over` yet.
    ExceedsEnough,
    /// At least one endpoint exceeded `over`.
    ExceedsOver,
}

/// Not upstream (#19889): scans the end values `end` gives at the ends of the pieces `stack`
/// against `enough` and `over` ([`bisect_core`]).
///
/// # Errors
///
/// A cancellation from `end` (any other error is no end value, as `piece` takes it).
fn look_ends<'a>(
    stack: &[(f64, f64, u32, f64)],
    end: &mut (dyn FnMut(f64) -> Result<Option<f64>> + 'a),
    enough: f64,
    over: f64,
) -> Result<EndsLook> {
    for &(a, b, ..) in stack {
        for t in [a, b] {
            match end(t) {
                Ok(Some(g)) if g > over => return Ok(EndsLook::ExceedsOver),
                Ok(Some(g)) if g > enough => return Ok(EndsLook::ExceedsEnough),
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Ok(_) | Err(_) => {}
            }
        }
    }
    Ok(EndsLook::AllWithin)
}

/// The parameters strictly inside `(lo, hi)` where the curve `cn` may not be C¹: its
/// interior knots of multiplicity at least its degree (a span's polynomial meets the next
/// only in its value there), in increasing order.
fn kinks(cn: &NurbsCurve, lo: f64, hi: f64) -> Vec<f64> {
    repeated_knots(cn, lo, hi, cn.p.max(1))
}

/// The parameters strictly inside `(lo, hi)` where the curve `cn` may not be C²: its interior
/// knots of multiplicity at least its degree less one (at a knot of multiplicity `m` a curve of
/// degree `p` is C^(p−m), *The NURBS Book* P3.2), [`kinks`] among them, in increasing order.
fn bends(cn: &NurbsCurve, lo: f64, hi: f64) -> Vec<f64> {
    repeated_knots(cn, lo, hi, cn.p.saturating_sub(1).max(1))
}

/// The interior knots of `cn` strictly inside `(lo, hi)` of multiplicity `least` or more, in
/// increasing order.
fn repeated_knots(cn: &NurbsCurve, lo: f64, hi: f64, least: usize) -> Vec<f64> {
    let Some(knots) = cn.u.get(cn.p..=cn.n) else {
        return Vec::new();
    };
    knots
        .chunk_by(|a, b| a == b)
        .filter(|run| run.len() >= least)
        .filter_map(|run| run.first().copied())
        .filter(|&x| lo < x && x < hi)
        .collect()
}

/// The parameters in `[lo, hi]` where the curve `cn` may jump: the knots of its domain of
/// multiplicity above its degree (the span that ends there and the one that starts there
/// share no control point, so not even the value), in increasing order. An end of the
/// domain, clamped, is one knot of the domain and not among them.
fn jumps(cn: &NurbsCurve, lo: f64, hi: f64) -> Vec<f64> {
    let Some(knots) = cn.u.get(cn.p..=cn.n) else {
        return Vec::new();
    };
    knots
        .chunk_by(|a, b| a == b)
        .filter(|run| run.len() > cn.p.max(1))
        .filter_map(|run| run.first().copied())
        .filter(|&x| lo <= x && x <= hi)
        .collect()
}

/// A proved upper bound on `sup |C(t) − S(W(t))|` over `t` in `range`, for the 3D curve
/// `curve` (`C`), a B-spline `uv` of parameters `(u, v, 0)` on the same parameter (`W`: a
/// UV curve or trim of `C` on the surface), and `surface` (`S`): how far the curve strays
/// from the surface's image of its UV curve — the bound [`certified_gap`] encloses on the
/// surface's net, plus, for a cone (or cylinder), the distance from the net to the point the
/// formula gives over `W`'s box ([`cone_net_offset`], rounded up), so the bound is on the
/// surface and not only its net (not upstream, tangency-labs/solidcraft#18166, #21600). For
/// a surface kept as the net of a definition (a blend's or a sweep's), `S` is the net: the
/// caller adds the net's own bound. `floor` is the caller's scale, as for
/// [`curve_face_gap_bound`].
///
/// `None` when the gap is not enclosed: an empty, unordered or not finite `range`, a
/// surface that is not a NURBS net or whose net's parameters are not the surface's
/// ([`NetSurface::of`], probed at `W`'s ends and middle), a `W` that cannot be evaluated,
/// or a piece the bisection cannot bound.
///
/// # Errors
///
/// The kernel's unported and cancelled statuses.
pub fn curve_uv_gap_bound(
    k: &Kernel,
    curve: &BSplineCurve,
    uv: &BSplineCurve,
    surface: &Surface,
    range: [f64; 2],
    floor: f64,
) -> Result<Option<f64>> {
    let [lo, hi] = range;
    if !(lo.is_finite() && hi.is_finite() && lo < hi && floor.is_finite() && floor >= 0.0) {
        return Ok(None);
    }
    let mut probe = Vec::new();
    for t in [lo, 0.5 * (lo + hi), hi] {
        let Ok(w) = uv.evaluate_point(t) else {
            return Ok(None);
        };
        probe.push(Point2::new(w.x, w.y));
    }
    let surface = surface.clone_for_evaluation()?;
    let Some(net) = NetSurface::of(k, &surface, &probe)? else {
        return Ok(None);
    };
    // (#21600 review: the bound is on the net's image; a cone's distance off its net added)
    let Some(off) = cone_net_offset(k, &surface, &net, Some(uv))? else {
        return Ok(None);
    };
    let gap = certified_gap(k, curve, uv, &net, range, FIRST_PIECES, floor)?;
    Ok(gap.and_then(|g| plus_net_offset(g, off)))
}

/// A proved bound on how far `curve` and `other`, which run side by side from end to end (the
/// `same_way`, or opposite ways), stray from each other.
///
/// It is the bound [`certified_gap`] encloses of `|C(t) − O(v(t))|`, with `other` (`O`) taken as a
/// net that does not change across: `v` runs from one end of `other` to the other through its
/// points nearest to points of `curve` ([`parameters_alongside`]). `v` is continuous and stays on
/// `other`, so it passes every parameter of it: every point of either curve lies within the bound
/// of the other curve. The nearest points decide only how tight the bound is. A piece within
/// `enough` closes as it stands, so a bound at most `enough` can be loose up to it.
///
/// `None` where the gap is not enclosed: an `enough` not finite and positive, a weight not
/// positive, a nearest point not found, or a piece the bisection cannot bound.
///
/// # Errors
///
/// The kernel's unported and cancelled statuses.
pub fn curves_alongside_gap_bound(
    k: &Kernel,
    curve: &BSplineCurve,
    other: &BSplineCurve,
    same_way: bool,
    enough: f64,
) -> Result<Option<f64>> {
    let (Some(cn), Some(on)) = (
        polynomial_pieces::stored_nurbs(curve),
        polynomial_pieces::stored_nurbs(other),
    ) else {
        return Ok(None);
    };
    let domain = |n: &NurbsCurve| match (n.u.get(n.p), n.u.get(n.n)) {
        (Some(&a), Some(&b)) if a.is_finite() && b.is_finite() && a < b => Some([a, b]),
        _ => None,
    };
    let (Some(span), Some([first, last])) = (domain(&cn), domain(&on)) else {
        return Ok(None);
    };
    if !(enough.is_finite() && enough > 0.0) {
        return Ok(None);
    }
    let ends = if same_way {
        [first, last]
    } else {
        [last, first]
    };
    let Some(uv) = parameters_alongside(k, (curve, &cn, span), (other, &on), ends)? else {
        return Ok(None);
    };
    // `other` as a net of two equal rows: its point at any `u`
    let mut pw = on.pw.clone();
    pw.extend_from_slice(&on.pw);
    let net = Nurbs {
        p: 1,
        q: on.p,
        nu: 2,
        nv: on.n,
        u: vec![0.0, 0.0, 1.0, 1.0],
        v: on.u.clone(),
        pw,
    };
    let far_from_origin = is_far_from_origin(&net);
    let net = NetSurface {
        net,
        ends: EndContinuation::default(),
        offset: None,
        far_from_origin,
        memo: Box::default(),
        def: None,
    };
    certified_gap_within(
        k,
        curve,
        &uv,
        &net,
        span,
        FIRST_PIECES,
        ALONGSIDE_FLOOR * enough,
        enough,
        None,
    )
}

/// The fraction of what is asked below which [`curves_alongside_gap_bound`] stops tightening.
const ALONGSIDE_FLOOR: f64 = 1.0e-2;

/// The parts each span of the curve is cut into for [`parameters_alongside`]: the cubic between
/// two stations leaves the nearest points by the fourth power of their distance.
const ALONGSIDE_PARTS: u32 = 4;

/// The two stations of [`parameters_alongside`] nearer than this fraction of the curve's interval
/// are one.
const ALONGSIDE_NEAR: f64 = 1.0e-9;

/// The parameters of `other` beside `curve` (over its interval `[a, b]`), as a B-spline of
/// parameters `(1/2, v, 0)` on `curve`'s own: from `from` at its start to `to` at its end, never
/// outside them, through the nearest points at the ends and [`ALONGSIDE_PARTS`] parts of each of
/// `curve`'s spans, and through each knot of `other` between, at the point of `curve` nearest to
/// it. Between two of them it is a cubic that runs at the nearest points' own rates at both ends,
/// each read on its own side: at a knot of either curve the rate or its change may jump.
///
/// `None` where a nearest point is not found or `other` stands still at one.
///
/// # Errors
///
/// The kernel's unported and cancelled statuses.
fn parameters_alongside(
    k: &Kernel,
    (curve, cn, [a, b]): (&BSplineCurve, &NurbsCurve, [f64; 2]),
    (other, on): (&BSplineCurve, &NurbsCurve),
    [from, to]: [f64; 2],
) -> Result<Option<BSplineCurve>> {
    use crate::curve::proximity::foot_on;
    use crate::error::ignored;
    use crate::geom::extent1d::Extent1d;
    use crate::nurbs::math::{CPoint, NOW};

    let (lo, hi) = (from.min(to), from.max(to));
    let forward = to > from;
    let near = ALONGSIDE_NEAR * (b - a);
    let (along, beside) = (
        Curve::from(curve.clone_exact()),
        Curve::from(other.clone_exact()),
    );
    let (whole, between) = (Extent1d::from_min_max(a, b), Extent1d::from_min_max(lo, hi));
    // each station with `other`'s parameter there, where it is known
    let mut stations: Vec<(f64, Option<f64>)> = vec![(a, Some(from)), (b, Some(to))];
    for knot in repeated_knots(on, lo, hi, 1) {
        k.check_cancelled(OP)?;
        let Some(p) = ignored(other.evaluate_point(knot))? else {
            return Ok(None);
        };
        if let Some((t, _)) = foot_on(k, &along, &whole, p)? {
            if t - a > 2.0 * near && b - t > 2.0 * near {
                stations.push((t, Some(knot)));
            }
        }
    }
    let mut joints = vec![a];
    joints.extend(repeated_knots(cn, a, b, 1));
    joints.push(b);
    for w in joints.windows(2) {
        let &[x, y] = w else { continue };
        for i in 0..ALONGSIDE_PARTS {
            let t = x + (y - x) * f64::from(i) / f64::from(ALONGSIDE_PARTS);
            if t > a {
                stations.push((t, None));
            }
        }
    }
    stations.sort_by(|x, y| x.0.total_cmp(&y.0));
    let mut kept: Vec<(f64, Option<f64>)> = Vec::new();
    for s in stations {
        match kept.last_mut() {
            Some(last) if s.0 - last.0 <= near => {
                if last.1.is_none() {
                    *last = s;
                }
            }
            _ => kept.push(s),
        }
    }
    let mut beside_at: Vec<(f64, f64)> = Vec::new();
    for (t, known) in kept {
        k.check_cancelled(OP)?;
        let v = if let Some(v) = known {
            v
        } else {
            let Some(p) = ignored(curve.evaluate_point(t))? else {
                return Ok(None);
            };
            let Some((v, _)) = foot_on(k, &beside, &between, p)? else {
                return Ok(None);
            };
            v
        };
        beside_at.push((t, v));
    }
    // how fast the nearest point runs along `other`, before a station or after it
    let rate = |t: f64, v: f64, before: bool| -> Result<Option<f64>> {
        let c = ignored(curve.evaluate(t, 1, before, true))?;
        let o = ignored(other.evaluate(v, 1, before == forward, true))?;
        let first = |d: Option<Vec<crate::math::Vec3>>| d.and_then(|d| d.get(1).copied());
        let (Some(c), Some(o)) = (first(c), first(o)) else {
            return Ok(None);
        };
        let r = c.dot(o) / o.dot(o);
        Ok(r.is_finite().then_some(r))
    };
    let point = |v: f64| CPoint {
        x: 0.5,
        y: v.max(lo).min(hi),
        z: 0.0,
        w: NOW,
    };
    let mut knots = vec![a; 4];
    let mut points = vec![point(from)];
    for w in beside_at.windows(2) {
        let &[(t0, v0), (t1, v1)] = w else { continue };
        let (Some(r0), Some(r1)) = (rate(t0, v0, false)?, rate(t1, v1, true)?) else {
            return Ok(None);
        };
        let third = (t1 - t0) / 3.0;
        points.extend([point(v0 + third * r0), point(v1 - third * r1), point(v1)]);
        knots.extend([t1; 3]);
    }
    knots.push(b);
    let (n, m) = (
        points.len().saturating_sub(1),
        knots.len().saturating_sub(1),
    );
    ignored(BSplineCurve::from_data(3, n, m, 3, &points, &knots))
}

/// A proved lower bound on `|C(t) − S(W(t))|` at the one parameter `t`, for the curves and
/// surface of [`curve_uv_gap_bound`]: the same enclosures of `C(t)`, `W(t)` and the net's
/// point over the box `W(t)` encloses, every rounding included, and the norm's lower end,
/// less, for a cone (or cylinder), the distance from the net to the formula over that box
/// ([`cone_net_offset`], rounded down). It bounds the supremum [`curve_uv_gap_bound`]
/// encloses of the surface from below (not upstream, tangency-labs/solidcraft#18195, #21600,
/// a witness for ranking two gaps).
///
/// `None` when the gap at `t` is not enclosed: `t` outside either curve's domain or not
/// finite, a surface that is not a NURBS net or whose net's parameters are not the
/// surface's (probed at `W(t)`), or a box `W(t)` too far past the net's end. A box past the
/// end by rounding has the continued polynomial's slack taken off.
///
/// # Errors
///
/// The kernel's unported and cancelled statuses.
pub fn curve_uv_gap_lower_bound(
    k: &Kernel,
    curve: &BSplineCurve,
    uv: &BSplineCurve,
    surface: &Surface,
    t: f64,
) -> Result<Option<f64>> {
    // (the homogeneous points as stored, so the curves enclosed are the ones evaluated: a
    // rebuild from the Euclidean points rounds a rational point's `x w`)
    let (Some(cn), Some(wn)) = (
        polynomial_pieces::stored_nurbs(curve),
        polynomial_pieces::stored_nurbs(uv),
    ) else {
        return Ok(None);
    };
    let inside = |n: &NurbsCurve| matches!((n.u.get(n.p), n.u.get(n.n)), (Some(&d0), Some(&d1)) if d0 <= t && t <= d1);
    if !(t.is_finite() && inside(&cn) && inside(&wn)) {
        return Ok(None);
    }
    let Ok(w) = uv.evaluate_point(t) else {
        return Ok(None);
    };
    let surface = surface.clone_for_evaluation()?;
    let Some(net) = NetSurface::of(k, &surface, &[Point2::new(w.x, w.y)])? else {
        return Ok(None);
    };
    let at = Ivl::from(t);
    let c = curve_derivs_over(&cn, at, 0, None)?;
    let w = curve_derivs_over(&wn, at, 0, None)?;
    let Some(c0) = c.first().copied() else {
        return Ok(None);
    };
    // a box past the net's end (rounding of a parameter on the boundary) is the continued
    // polynomial `S~` there: `|C - S(clamp W)| >= |C - S~(W)| - slack`, the slack of
    // [`NetSurface::partials`] bounding `|S~(W) - S(clamp W)|`
    let (surf, slack) = match net.partials(&w, 1, 0) {
        Ok((p, slack)) => (p.at(0, 0), slack),
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    // (#21600 review: the bound is on the net's image; a cone's distance off its net taken off)
    let Some(off) = cone_net_offset(k, &surface, &net, Some(uv))? else {
        return Ok(None);
    };
    let lower = norm_lower(minus(c0, surf)).map(|d| (Ivl::from(d) - Ivl::from(slack)).lo.max(0.0));
    Ok(lower.and_then(|d| minus_net_offset(d, off)))
}

/// A proved upper bound on the distance from every point of `curve` over its parameters
/// `range` to the surface of face `face` over that surface's parameter box: no point of the
/// curve there is farther from the surface. `floor` is the caller's scale (a hundredth of the
/// tolerance the bound is held to, below which a tighter bound changes nothing). Where an end
/// of the curve lies on a side of the surface collapsed to a point, the bound is the smaller of
/// those over the correspondence as dropped and with that end slid back ([`slid_ends`]).
///
/// `None` when the gap is not enclosed: a face without a surface or whose surface is not a
/// NURBS net ([`NetSurface::of`]), a curve point the surface cannot be dropped from, an empty
/// or unordered `range` or one past the curve's domain, or a piece of the curve the bisection
/// cannot bound.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling face; the kernel's unported and cancelled statuses.
pub fn curve_face_gap_bound(
    k: &Kernel,
    brep: &crate::topology::Brep,
    face: crate::topology::FaceId,
    curve: &BSplineCurve,
    range: [f64; 2],
    floor: f64,
) -> Result<Option<f64>> {
    curve_face_gap_bound_capped(k, brep, face, curve, range, floor, None)
}

/// [`curve_face_gap_bound`] for a curve on a face that may be closed round, as a tube's rim:
/// the same bound, but with every nearest point read on one side of the seam
/// ([`on_one_side_of_the_seam`]) before the correspondence is drawn through them.
///
/// A piece of such a curve that ends at the seam, or a hair past it, has points whose nearest
/// point is at either end of the closed parameter; a correspondence through a point at each end
/// runs round the whole face between them, and [`curve_face_gap_bound`] then answers the tube's
/// width. Here a piece that runs `h` past the seam is bounded by its distance from the face plus
/// at most `h`.
///
/// On a closed face the curve is also bounded in parts, cut where it may not be C² ([`bends`]),
/// and the largest bound is the answer. The nearest point's parameter runs at the curve's own
/// pace, so it bends where the curve's parameter does (a circle's at each quarter turn, between
/// the arcs its rational form is made of), and one cubic through points either side cuts that
/// corner: about 1e-5 of the radius for a whole circle's 257 points. That is no distance from
/// the face, only a poorer witness along it, but it grows with the ring, and past a radius of
/// 1 m it was more than a tube's sides are allowed (tangency-labs/solidcraft#35147 review).
///
/// On a face that is not closed the answer is [`curve_face_gap_bound`]'s exactly.
///
/// (A curve that runs on across the seam is still a caller's to cut there: its points past the
/// seam are all read at it.)
///
/// # Errors
///
/// As [`curve_face_gap_bound`].
pub fn curve_closed_face_gap_bound(
    k: &Kernel,
    brep: &crate::topology::Brep,
    face: crate::topology::FaceId,
    curve: &BSplineCurve,
    range: [f64; 2],
    floor: f64,
) -> Result<Option<f64>> {
    let [lo, hi] = range;
    if !(lo.is_finite() && hi.is_finite() && lo < hi && floor.is_finite() && floor >= 0.0) {
        return Ok(None);
    }
    let rec = brep.face(face)?;
    let Some(surface) = rec.surface.as_ref() else {
        return Ok(None);
    };
    let surface = surface.clone_for_evaluation()?;
    let domain = &rec.uv_domain;
    let mut cuts = vec![lo];
    if let Ok(cn) = NurbsCurve::of(curve) {
        let bends = bends(&cn, lo, hi);
        if !bends.is_empty() && is_closed_round(k, &surface, domain)? {
            // a part too short for its points to be told apart has no bound, and what a cubic
            // misses beside a bend that near an end is as short
            let whole = match (cn.u.get(cn.p), cn.u.get(cn.n)) {
                (Some(a), Some(b)) => b - a,
                _ => hi - lo,
            };
            let margin = BEND_MARGIN * whole;
            for t in bends {
                if cuts.last().is_some_and(|last| t - last > margin) && hi - t > margin {
                    cuts.push(t);
                }
            }
        }
    }
    cuts.push(hi);
    let mut worst = 0.0_f64;
    for w in cuts.windows(2) {
        let &[a, b] = w else {
            continue;
        };
        let part = [a, b];
        let Some((params, mut uvs)) = correspondence_samples(k, &surface, domain, curve, part)?
        else {
            return Ok(None);
        };
        on_one_side_of_the_seam(k, &surface, domain, &mut uvs)?;
        let gap = gap_over_samples_or_slid(k, &surface, curve, &params, &uvs, part, floor)?;
        let Some(gap) = gap else {
            return Ok(None);
        };
        worst = worst.max(gap);
    }
    Ok(Some(worst))
}

/// How near an end of the range (a fraction of the curve's whole parameter) a bend may be and
/// not cut it in [`curve_closed_face_gap_bound`].
const BEND_MARGIN: f64 = 1.0e-9;

/// Whether `surface` closes on itself over `domain` in either parameter.
///
/// # Errors
///
/// The kernel's unported and cancelled statuses.
fn is_closed_round(
    k: &Kernel,
    surface: &Surface,
    domain: &crate::geom::extent2d::Extent2d,
) -> Result<bool> {
    use crate::nurbs::b_spline_surface::SurfParamType;
    for param in [SurfParamType::U, SurfParamType::V] {
        if crate::error::ignored(surface.is_closed(k, domain, param, None, false))?
            .is_some_and(|(closed, _)| closed)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// [`curve_face_gap_bound`] for a caller that takes the bound only through a maximum with `cap`
/// (a width the caller needs for other reasons). `None` is the bound exactly. With a `cap`
/// the answer is `None` where [`curve_face_gap_bound`]'s is and the same bound where that is
/// above `cap`; otherwise it is a bound at most `cap`, not always the smallest one, so the
/// maximum with `cap` is the same either way. It is found in less work, in three steps:
///
/// - A bound at most half of `cap` over the correspondence, the bisection closing each piece
///   as soon as its own bound is at most that ([`certified_gap_within`]), the slid
///   correspondence ([`slid_ends`]) first. It answers only where every piece the bisection
///   evaluated had a bound: a piece with none (cut further, so that [`curve_face_gap_bound`]
///   could end on `None` below it) sends the call on to the exact steps. The halves of a
///   piece that closed are not evaluated, which is the margin: they lie in the box the piece
///   was bounded over, so a failure there would be a failure to evaluate inside a box the
///   piece already enclosed: not proved, and not met by the fixtures or the tests. The bound [`curve_face_gap_bound`] cuts the pieces
///   to is under the gap by no more than the closing rule leaves (a thousandth of the end
///   values and `floor`, a hundredth of the tolerance `cap` is under) and the pieces it
///   closes at are inside the ones this closes, so a bound at most half of `cap` is far from
///   the one that is above it.
/// - Else the bound over the slid correspondence, as [`curve_face_gap_bound`]'s, and where
///   that is at most `cap` it is the answer: the smaller of the two bounds is no larger.
/// - Else both bounds, as [`curve_face_gap_bound`]'s.
///
/// # Errors
///
/// As [`curve_face_gap_bound`].
pub fn curve_face_gap_bound_capped(
    k: &Kernel,
    brep: &crate::topology::Brep,
    face: crate::topology::FaceId,
    curve: &BSplineCurve,
    range: [f64; 2],
    floor: f64,
    cap: Option<f64>,
) -> Result<Option<f64>> {
    let [lo, hi] = range;
    if !(lo.is_finite() && hi.is_finite() && lo < hi && floor.is_finite() && floor >= 0.0) {
        return Ok(None);
    }
    let rec = brep.face(face)?;
    let Some(surface) = rec.surface.as_ref() else {
        return Ok(None);
    };
    let surface = surface.clone_for_evaluation()?;
    let Some((params, uvs)) = correspondence_samples(k, &surface, &rec.uv_domain, curve, range)?
    else {
        return Ok(None);
    };
    let bound_over =
        |uvs: &[Point2]| gap_over_samples(k, &surface, curve, &params, uvs, range, floor);
    let Some(cap) = cap else {
        return gap_over_samples_or_slid(k, &surface, curve, &params, &uvs, range, floor);
    };
    let slid = slid_ends(k, &surface, &uvs, floor)?;
    let enough = 0.5 * cap;
    if enough.is_finite() && enough > 0.0 {
        for uvs in slid.iter().chain(std::iter::once(&uvs)) {
            let unbounded = Cell::new(false);
            let g = gap_over_samples_within(
                k,
                &surface,
                curve,
                &params,
                uvs,
                range,
                floor,
                enough,
                Some(&unbounded),
            )?;
            // (a piece with no bound, cut further, may be one the bound below it would not
            // enclose either: only a bisection whose pieces all had one answers)
            if let Some(g) = g.filter(|g| *g <= enough && !unbounded.get()) {
                return Ok(Some(g));
            }
        }
    }
    let Some(slid) = slid else {
        return bound_over(&uvs);
    };
    // (on a face with a collapsed side the bound over the ends as dropped is often the looser
    // by orders of magnitude and the costlier: the slid one first)
    let other = bound_over(&slid)?;
    if let Some(g) = other.filter(|g| *g <= cap) {
        return Ok(Some(g));
    }
    let gap = bound_over(&uvs)?;
    Ok(match (gap, other) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    })
}

/// The samples along each side of a face's domain that [`curve_face_side_gap_bound`] starts its
/// search for a nearest point from.
const SIDE_SAMPLES: usize = 1025;

/// Golden-section steps [`curve_face_side_gap_bound`] takes between a nearest sample's
/// neighbours: past the resolution of a distance's flat minimum.
const SIDE_STEPS: usize = 40;

/// An upper bound on the distance from `curve` over `range` to one side of the domain of `face`'s
/// surface: the side (`u` or `v` at either end of the face's domain) nearest the curve, each
/// curve point corresponding to its nearest point along that side. For a curve the surface was
/// built to run along.
///
/// The side is part of the surface, so the bound holds for [`curve_face_gap_bound`]'s question
/// too. That one takes the nearest point anywhere on the face: where the face turns back and
/// passes by its own side, the nearest points jump between the side and the other sheet, the
/// curve through them runs across the face in between, and the bound is far larger than the
/// gap. `None` where the bound is not enclosed.
///
/// # Errors
///
/// As [`curve_face_gap_bound`].
pub fn curve_face_side_gap_bound(
    k: &Kernel,
    brep: &crate::topology::Brep,
    face: crate::topology::FaceId,
    curve: &BSplineCurve,
    range: [f64; 2],
    floor: f64,
) -> Result<Option<f64>> {
    const GOLDEN: f64 = 0.618_033_988_749_894_8;
    use crate::curve::curve::Curve;
    use crate::error::ignored;

    let [lo, hi] = range;
    if !(lo.is_finite() && hi.is_finite() && lo < hi && floor.is_finite() && floor >= 0.0) {
        return Ok(None);
    }
    let rec = brep.face(face)?;
    let Some(surface) = rec.surface.as_ref() else {
        return Ok(None);
    };
    let surface = surface.clone_for_evaluation()?;
    let domain = &rec.uv_domain;
    let (min, max) = (domain.min(), domain.max());
    if !(min.x.is_finite() && min.y.is_finite() && max.x.is_finite() && max.y.is_finite()) {
        return Ok(None);
    }
    let params = correspondence_params(range);
    let evaluated = Curve::from(curve.clone_exact());
    let mut points = Vec::new();
    for &t in &params {
        k.check_cancelled(OP)?;
        let Some(p) =
            ignored(evaluated.evaluate(k, t, 0, true, false))?.and_then(|d| d.into_iter().next())
        else {
            return Ok(None);
        };
        points.push(p);
    }
    // each side from one corner of the domain to another
    let sides = [
        (min, Point2::new(max.x, min.y)),
        (Point2::new(min.x, max.y), max),
        (min, Point2::new(min.x, max.y)),
        (Point2::new(max.x, min.y), max),
    ];
    let along = |(a, b): (Point2, Point2), s: f64| {
        Point2::new(a.x + (b.x - a.x) * s, a.y + (b.y - a.y) * s)
    };
    let step = 1.0 / ((SIDE_SAMPLES - 1) as f64);
    // the side whose samples come nearest the curve's ends and points between them
    let mut best: Option<(f64, (Point2, Point2), Vec<crate::math::Point3>)> = None;
    for side in sides {
        k.check_cancelled(OP)?;
        let mut samples = Vec::new();
        for i in 0..SIDE_SAMPLES {
            let Some(q) = ignored(surface.evaluate_point(k, along(side, i as f64 * step)))? else {
                return Ok(None);
            };
            samples.push(q);
        }
        let far = points
            .iter()
            .step_by(32)
            .map(|&p| {
                samples
                    .iter()
                    .map(|&q| (q - p).length())
                    .fold(f64::INFINITY, f64::min)
            })
            .fold(0.0, f64::max);
        if best.as_ref().is_none_or(|(d, ..)| far < *d) {
            best = Some((far, side, samples));
        }
    }
    let Some((_, side, samples)) = best else {
        return Ok(None);
    };
    let mut uvs = Vec::new();
    for &p in &points {
        k.check_cancelled(OP)?;
        let (mut at, mut near) = (0.0, f64::INFINITY);
        for (i, &q) in samples.iter().enumerate() {
            let d = (q - p).length();
            if d < near {
                (at, near) = (i as f64 * step, d);
            }
        }
        let distance = |s: f64| -> Result<Option<f64>> {
            Ok(ignored(surface.evaluate_point(k, along(side, s)))?.map(|q| (q - p).length()))
        };
        let (mut a, mut b) = ((at - step).max(0.0), (at + step).min(1.0));
        for _ in 0..SIDE_STEPS {
            let (c, d) = (b - GOLDEN * (b - a), a + GOLDEN * (b - a));
            let (Some(at_c), Some(at_d)) = (distance(c)?, distance(d)?) else {
                return Ok(None);
            };
            if at_c < at_d {
                b = d;
            } else {
                a = c;
            }
        }
        // (an end of the side is the nearest sample itself, which the search only nears)
        let found = 0.5 * (a + b);
        if distance(found)?.is_some_and(|d| d < near) {
            at = found;
        }
        uvs.push(along(side, at));
    }
    on_one_side_of_the_seam(k, &surface, domain, &mut uvs)?;
    gap_over_samples(k, &surface, curve, &params, &uvs, range, floor)
}

/// [`curve_face_gap_bound`]'s bound over the correspondence through the samples `uvs` at the
/// curve parameters `params` ([`correspondence`]); `None` where the surface has no net for
/// them, the interpolation fails or the gap is not enclosed.
///
/// # Errors
///
/// The kernel's unported and cancelled statuses.
fn gap_over_samples(
    k: &Kernel,
    surface: &Surface,
    curve: &BSplineCurve,
    params: &[f64],
    uvs: &[Point2],
    range: [f64; 2],
    floor: f64,
) -> Result<Option<f64>> {
    gap_over_samples_within(
        k,
        surface,
        curve,
        params,
        uvs,
        range,
        floor,
        f64::NEG_INFINITY,
        None,
    )
}

/// [`gap_over_samples`] over the samples as given and, where an end lies on a collapsed side,
/// with that end slid back to its neighbour's parameter: either correspondence is a witness,
/// so the smaller bound holds ([`slid_ends`]).
///
/// # Errors
///
/// The kernel's unported and cancelled statuses.
fn gap_over_samples_or_slid(
    k: &Kernel,
    surface: &Surface,
    curve: &BSplineCurve,
    params: &[f64],
    uvs: &[Point2],
    range: [f64; 2],
    floor: f64,
) -> Result<Option<f64>> {
    let gap = gap_over_samples(k, surface, curve, params, uvs, range, floor)?;
    let Some(slid) = slid_ends(k, surface, uvs, floor)? else {
        return Ok(gap);
    };
    let other = gap_over_samples(k, surface, curve, params, &slid, range, floor)?;
    Ok(match (gap, other) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    })
}

/// [`gap_over_samples`] with the bisection closing a piece whose bound is at most `enough`
/// ([`certified_gap_within`], which sets `unbounded` when a piece it evaluated had no bound).
///
/// # Errors
///
/// The kernel's unported and cancelled statuses.
#[allow(clippy::too_many_arguments)]
fn gap_over_samples_within(
    k: &Kernel,
    surface: &Surface,
    curve: &BSplineCurve,
    params: &[f64],
    uvs: &[Point2],
    range: [f64; 2],
    floor: f64,
    enough: f64,
    unbounded: Option<&Cell<bool>>,
) -> Result<Option<f64>> {
    let Some(net) = NetSurface::of(k, surface, uvs)? else {
        return Ok(None);
    };
    let Some(correspondence) = interpolated_correspondence(params, uvs) else {
        return Ok(None);
    };
    // (#20643 review: the bound is on the net's image; a cone's distance off its net added)
    let Some(off) = cone_net_offset(k, surface, &net, Some(&correspondence))? else {
        return Ok(None);
    };
    let gap = certified_gap_within(
        k,
        curve,
        &correspondence,
        &net,
        range,
        FIRST_PIECES,
        floor,
        enough,
        unbounded,
    )?;
    Ok(gap.and_then(|g| plus_net_offset(g, off)))
}

/// Outward-rounded upper bound on the distance from `point` to the surface of `face`,
/// witnessed at `uv_hint` clamped into the face's `uv_domain`.
///
/// For any parameter `(u, v)` inside the face's surface domain, `dist(point, S_face) <=
/// |point - S_face(u, v)|`. Here `S_face(u, v)` is enclosed by the surface's NURBS net
/// (`NetSurface::of` or `NetSurface::of_exact`) plus any continuation slack and cone/cylinder
/// net-to-surface residual (`cone_net_residual_within`). Returns `None` when the inputs are
/// non-finite, the face has no surface or defined domain, or the surface cannot be enclosed.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling face; the kernel's unported and cancelled statuses.
pub fn point_face_gap_bound(
    k: &Kernel,
    brep: &crate::topology::Brep,
    face: crate::topology::FaceId,
    point: crate::math::Point3,
    uv_hint: Point2,
) -> Result<Option<f64>> {
    k.check_cancelled(OP)?;
    if !(point.x.is_finite()
        && point.y.is_finite()
        && point.z.is_finite()
        && uv_hint.x.is_finite()
        && uv_hint.y.is_finite())
    {
        return Ok(None);
    }
    let rec = brep.face(face)?;
    let (u_dom, v_dom) = (rec.uv_domain.u_interval(), rec.uv_domain.v_interval());
    let (u0, u1) = (u_dom.min(), u_dom.max());
    let (v0, v1) = (v_dom.min(), v_dom.max());
    if !(u0.is_finite()
        && u1.is_finite()
        && v0.is_finite()
        && v1.is_finite()
        && u0 <= u1
        && v0 <= v1)
    {
        return Ok(None);
    }
    let Some(surface) = rec.surface.as_ref() else {
        return Ok(None);
    };
    let surface = surface.clone_for_evaluation()?;
    let uv_dom = Point2::new(uv_hint.x.max(u0).min(u1), uv_hint.y.max(v0).min(v1));
    let mut net = match NetSurface::of(k, &surface, &[uv_dom])? {
        Some(n) => n,
        None => match NetSurface::of_exact(k, &surface, &[uv_dom])? {
            Some(n) => n,
            None => return Ok(None),
        },
    };
    let (nu, nv) = net.domain();
    let mut uv = uv_dom;
    let in_net = nu.lo <= uv.x && uv.x <= nu.hi && nv.lo <= uv.y && uv.y <= nv.hi;
    if !in_net {
        let (iu0, iu1) = (u0.max(nu.lo), u1.min(nu.hi));
        let (iv0, iv1) = (v0.max(nv.lo), v1.min(nv.hi));
        if iu0 <= iu1 && iv0 <= iv1 {
            uv = Point2::new(uv.x.max(iu0).min(iu1), uv.y.max(iv0).min(iv1));
            let Some(reprobed) = net.probed(k, &surface, &[uv])? else {
                return Ok(None);
            };
            net = reprobed;
        }
    }
    let (nu, nv) = net.domain();
    let outside_net = !(nu.lo <= uv.x && uv.x <= nu.hi && nv.lo <= uv.y && uv.y <= nv.hi);
    let lk = usize::from(outside_net);
    let box_uv = [V3 {
        x: Ivl::from(uv.x),
        y: Ivl::from(uv.y),
        z: Ivl::from(0.0),
    }];
    let (partials, slack) = match net.partials_about(&box_uv, lk, 0, [point.x, point.y, point.z]) {
        Ok(res) => res,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    if !slack.is_finite() {
        return Ok(None);
    }
    let diff = partials.at(0, 0);
    let Some(dist) = norm_upper(diff) else {
        return Ok(None);
    };
    let base = if slack > 0.0 {
        (Ivl::from(dist) + Ivl::from(slack)).hi
    } else {
        dist
    };
    if !base.is_finite() {
        return Ok(None);
    }
    let off = if net.offset.is_none() {
        let box_opt = Some([[uv.x, uv.x], [uv.y, uv.y]]);
        let Some(o) = net_to_surface_bound_within(k, &surface, &net.net, box_opt)? else {
            return Ok(None);
        };
        o
    } else {
        0.0
    };
    Ok(plus_net_offset(base, off))
}

/// Not upstream (#20643, #21600): the distance from the net `net` of a cone (or cylinder)
/// `surface` to the point the cone evaluates ([`net_to_surface_bound`]), for a bound taken on
/// a net [`NetSurface::of`] gives to hold for the surface; `0` for any other surface (whose
/// net is its evaluation, or whose caller adds the net's own bound), and for an offset's net
/// ([`bisection_residual`] bounds those). `uv` is the UV curve whose box the trim's image
/// lies over ([`uv_box`]), so the seam's tear counts only where the trim reaches it; `None`
/// takes the whole net (for a caller holding no UV curve, as [`curve_piece_gap_bound`] has
/// only the two ends). `None` where a cone's is not enclosed.
///
/// # Errors
///
/// The kernel's cancelled status.
pub(super) fn cone_net_offset(
    k: &Kernel,
    surface: &Surface,
    net: &NetSurface,
    uv: Option<&BSplineCurve>,
) -> Result<Option<f64>> {
    use crate::surface::surface::SurfaceKind;
    match surface.kind() {
        SurfaceKind::Cone(c) if net.offset.is_none() => {
            cone_residual::cone_net_residual_within(k, c, &net.net, uv.and_then(uv_box))
        }
        _ => Ok(Some(0.0)),
    }
}

/// Not upstream (#20643): a box `[[u0, u1], [v0, v1]]` holding every point of the UV curve
/// `uv`: the hull of its control points (each point of a NURB with positive weights is a
/// convex combination of them), each coordinate's quotient by its weight enclosed outward and
/// the box padded by `2^-40` of its largest coordinate (plus `2^-1000`) for the rounding of
/// the curve's evaluation. `None` (no box: the residual is then taken over the whole net)
/// where a control point is not finite or a weight is not positive.
fn uv_box(uv: &BSplineCurve) -> Option<[[f64; 2]; 2]> {
    nurbs_uv_box(&polynomial_pieces::stored_nurbs(uv)?)
}

/// [`uv_box`] of a UV curve's homogeneous data `n` (`(x w, y w, z w, w)` per control point).
fn nurbs_uv_box(n: &NurbsCurve) -> Option<[[f64; 2]; 2]> {
    let mut b = [[f64::INFINITY, f64::NEG_INFINITY]; 2];
    for c in n.pw.chunks_exact(4) {
        let (&x, &y, &w) = (c.first()?, c.get(1)?, c.get(3)?);
        if !(x.is_finite() && y.is_finite() && w.is_finite() && w > 0.0) {
            return None;
        }
        for ([lo, hi], a) in b.iter_mut().zip([x, y]) {
            let q = Ivl::from(a) / Ivl::from(w);
            *lo = lo.min(q.lo);
            *hi = hi.max(q.hi);
        }
    }
    let big = b.iter().flatten().fold(0.0_f64, |m, x| m.max(x.abs()));
    let pad =
        (Ivl::from(big) * Ivl::from(det::powi(2f64, -40)) + Ivl::from(det::powi(2f64, -1000))).hi;
    for [lo, hi] in &mut b {
        *lo = (Ivl::from(*lo) - Ivl::from(pad)).lo;
        *hi = (Ivl::from(*hi) + Ivl::from(pad)).hi;
    }
    b.iter().flatten().all(|x| x.is_finite()).then_some(b)
}

/// Not upstream (#20643): `bound` plus `off` ([`cone_net_offset`]) rounded up, `bound` as it
/// is for an `off` of `0` (an interval sum rounds outward, so adding `0` would move it an
/// ulp); `None` where it is not finite.
pub(super) fn plus_net_offset(bound: f64, off: f64) -> Option<f64> {
    let b = if off > 0.0 {
        (Ivl::from(bound) + Ivl::from(off)).hi
    } else {
        bound
    };
    b.is_finite().then_some(b)
}

/// Not upstream (#21600): `bound` less `off` ([`cone_net_offset`]) rounded down, at `0` where
/// it would go under (a distance is not negative), and `bound` as it is for an `off` of `0`
/// (an interval difference rounds outward, so taking `0` off would move it an ulp); `None`
/// where it is not finite.
pub(super) fn minus_net_offset(bound: f64, off: f64) -> Option<f64> {
    let b = if off > 0.0 {
        (Ivl::from(bound) - Ivl::from(off)).lo.max(0.0)
    } else {
        bound
    };
    b.is_finite().then_some(b)
}

/// Not upstream (#18166): a proved upper bound on the distance from every point of `curve`
/// over its parameters `range` to the surface of face `face` over that surface's parameter
/// box, as [`curve_face_gap_bound`], but one that tends to the largest distance itself as the
/// pieces shrink. [`curve_face_gap_bound`] matches the curve to the surface by one fixed
/// correspondence through the nearest points of [`CORRESPONDENCE_POINTS`] samples, so its
/// bound stops at that correspondence's own error between the samples (a curve lying in a
/// plane face, 3e-14 from it, was bounded at 4.9e-5: `primitive.api_primitives` gen0083).
/// Here every piece's two ends are matched to their own nearest points on the surface, and
/// the piece to the straight map between them in the surface's parameters ([`surface_piece`]):
/// each end value is then the end's distance to the surface, a cut drops the curve's point at
/// the cut afresh, and the second-order term shrinks with the piece.
///
/// A piece whose bound is at most `enough` closes as it stands, and so does one within the
/// largest end value `seen` so far (the bound is at least that, and no cut lowers it but by
/// rounding: the halves keep their ends' nearest points). While `seen` is at most `enough` a
/// piece above it is cut until it closes below `enough`, at [`CLOSE_ABSOLUTE`] or at the
/// bottom, so a gap just within `enough` is shown within it; once `seen` is above `enough`
/// the pieces close at a thousandth of their end values or `floor`, as
/// [`curve_face_gap_bound`]'s. Once `seen` is above `over`, so is the bound: it is infinite at
/// once. An `enough` of `f64::NEG_INFINITY` and an `over` of `f64::INFINITY` give the bound to
/// the tightness `floor` asks.
///
/// Each nearest point is a witness only (`dist(C(t), S) <= |C(t) - S(w)|` for any `w` in the
/// parameter box): where the surface's point is not dropped at a cut, the straight map's
/// middle stands for it, and the bound holds either way.
///
/// On a face whose surface is a plane (its net bilinear, [`plane_gap_bound`]) the curve's
/// control points bound the gap at once (#20373): where that bound is at most `enough` (and
/// `over`) it is the answer, and no piece is cut. Otherwise the bisection runs as without it.
///
/// `None` when the gap is not enclosed: as [`curve_face_gap_bound`], and where the nearest
/// point of one of the first pieces' ends is not found.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling face; the kernel's unported and cancelled statuses.
pub fn curve_face_gap_bound_within(
    k: &Kernel,
    brep: &crate::topology::Brep,
    face: crate::topology::FaceId,
    curve: &BSplineCurve,
    range: [f64; 2],
    floor: f64,
    within: [f64; 2],
) -> Result<Option<f64>> {
    Ok(curve_face_gap_bound_within_counted(k, brep, face, curve, range, floor, within)?.0)
}

/// [`curve_face_gap_bound_within`] with the number of pieces its bisection bounded (none
/// where the plane bound answers).
///
/// # Errors
///
/// Those of [`curve_face_gap_bound_within`].
pub fn curve_face_gap_bound_within_counted(
    k: &Kernel,
    brep: &crate::topology::Brep,
    face: crate::topology::FaceId,
    curve: &BSplineCurve,
    range: [f64; 2],
    floor: f64,
    [enough, over]: [f64; 2],
) -> Result<(Option<f64>, usize)> {
    let [lo, hi] = range;
    // (only where the bisection would bound the gap: a valid range and floor, inside the
    // curve's domain)
    let valid = lo.is_finite() && hi.is_finite() && lo < hi && floor.is_finite() && floor >= 0.0;
    if valid && enough.is_finite() {
        // (a cancelled run stops here, as the bisection would: no bound under a cancel)
        k.check_cancelled(OP)?;
        let rec = brep.face(face)?;
        if let (Some(surface), Ok(cn)) = (rec.surface.as_ref(), NurbsCurve::of(curve)) {
            let inside = matches!(
                (cn.u.get(cn.p), cn.u.get(cn.n)),
                (Some(&d0), Some(&d1)) if d0 <= lo && hi <= d1
            );
            if inside {
                let surface = surface.clone_for_evaluation()?;
                if let Some(g) = plane_face_gap_bound(k, &surface, &cn, range)? {
                    if g <= enough && g <= over {
                        return Ok((Some(g), 0));
                    }
                }
            }
        }
    }
    let pieces = Cell::new(0_usize);
    let gap = bisected_face_gap_bound(k, brep, face, curve, range, floor, [enough, over], &pieces)?;
    Ok((gap, pieces.get()))
}

/// Encloses a retained cubic screw rail's gap to the extended cylinder.
fn cubic_rail_cylinder_gap(
    k: &Kernel,
    cone: &crate::surface::cone::Cone,
    curve: &BSplineCurve,
) -> Result<Option<f64>> {
    let interval = curve.natural_interval();
    let Ok(curve) = NurbsCurve::of(curve) else {
        return Ok(None);
    };
    cone_residual::cone_curve_gap_bound(k, cone, &curve, [interval.min(), interval.max()])
}

/// Not upstream (tangency-labs/solidcraft#21215 review): [`curve_face_gap_bound_within`]
/// against a surface held by no face, `surface` with its nearest points dropped in `domain`
/// (a face's surface as extended past its boundary, which no B-rep face carries yet): the
/// same plane bound first, then the same bisection, with the same meaning of `floor`,
/// `enough` and `over`. `None` where the gap is not enclosed, as there, and also where the
/// bisection's depth or piece budget stops a piece open with its loose bound past `over` while
/// no end value is (there [`curve_face_gap_bound_within`] says infinite): infinite only where an
/// end value, or a piece closed tight, is past `over`. With `exact_offset`
/// (tangency-labs/solidcraft#29124), an offset of a surface with an exact net, which
/// [`NetSurface::of`] does not take, is bounded through that net ([`NetSurface::of_exact`]).
///
/// # Errors
///
/// The kernel's unported and cancelled statuses.
#[allow(clippy::too_many_arguments)]
pub fn curve_surface_gap_bound_within(
    k: &Kernel,
    surface: &Surface,
    domain: &crate::geom::extent2d::Extent2d,
    curve: &BSplineCurve,
    range: [f64; 2],
    floor: f64,
    within: [f64; 2],
    exact_offset: bool,
) -> Result<Option<f64>> {
    surface_gap_bound(
        k,
        surface,
        domain,
        curve,
        range,
        floor,
        within,
        exact_offset,
        false,
    )
}

/// [`curve_surface_gap_bound_within`] for a curve that may cross the seam of a surface closed on
/// itself: it is cut there first ([`cut_at_the_seam`]). A piece across the seam has its ends'
/// nearest points at either end of the closed parameter, and the other bound, which maps it
/// straight between them, comes out infinite. That one is left as it is: the tolerances of trims and
/// the choices of blends, offsets and healing in saved results rest on it.
///
/// # Errors
///
/// Those of [`curve_surface_gap_bound_within`].
#[allow(clippy::too_many_arguments)]
pub fn curve_surface_gap_bound_over_seams(
    k: &Kernel,
    surface: &Surface,
    domain: &crate::geom::extent2d::Extent2d,
    curve: &BSplineCurve,
    range: [f64; 2],
    floor: f64,
    within: [f64; 2],
    exact_offset: bool,
) -> Result<Option<f64>> {
    surface_gap_bound(
        k,
        surface,
        domain,
        curve,
        range,
        floor,
        within,
        exact_offset,
        true,
    )
}

/// [`curve_surface_gap_bound_within`], or with `over_seams`
/// [`curve_surface_gap_bound_over_seams`].
///
/// # Errors
///
/// Those of [`curve_surface_gap_bound_within`].
#[allow(clippy::too_many_arguments)]
fn surface_gap_bound(
    k: &Kernel,
    surface: &Surface,
    domain: &crate::geom::extent2d::Extent2d,
    curve: &BSplineCurve,
    range: [f64; 2],
    floor: f64,
    [enough, over]: [f64; 2],
    exact_offset: bool,
    over_seams: bool,
) -> Result<Option<f64>> {
    let [lo, hi] = range;
    let valid = lo.is_finite() && hi.is_finite() && lo < hi && floor.is_finite() && floor >= 0.0;
    if !valid {
        return Ok(None);
    }
    k.check_cancelled(OP)?;
    let surface = surface.clone_for_evaluation()?;
    if enough.is_finite() {
        if let Ok(cn) = NurbsCurve::of(curve) {
            let inside = matches!(
                (cn.u.get(cn.p), cn.u.get(cn.n)),
                (Some(&d0), Some(&d1)) if d0 <= lo && hi <= d1
            );
            if inside {
                if let Some(g) = plane_face_gap_bound(k, &surface, &cn, range)? {
                    if g <= enough && g <= over {
                        return Ok(Some(g));
                    }
                }
            }
        }
    }
    let pieces = Cell::new(0_usize);
    bisected_surface_gap_bound(
        k,
        &surface,
        domain,
        curve,
        range,
        floor,
        [enough, over],
        &pieces,
        exact_offset,
        true,
        over_seams,
    )
}

/// Not upstream (#37063): whether every point of the short `curve` lies within `tol` of the offset
/// surface `surface`, shown by covering it: the curve is cut into pieces shorter than a quarter
/// of `tol`, and each piece's enclosure lies within `tol` of one enclosed point of the surface,
/// at the parameters nearest the piece's middle or a neighbouring piece's.
///
/// It proves less than [`curve_surface_gap_bound_within`] (no bound tighter than about a piece),
/// but asks less of the surface. A point of an offset is its base's point moved along its base's
/// normal wherever that one point is, so the surface may be carried past its base's domain by an
/// extension of its own, where [`NetSurface::of_exact`] takes no one net for both, and may run to
/// a point, where a normal is lost and no box of parameters is enclosed: a corner patch between
/// three rounds is both.
///
/// `false` where it is not shown: for any other surface, a base or extension without an exact
/// net, and a curve of more than [`MAX_COVER_PIECES`] pieces.
///
/// # Errors
///
/// The kernel's unported and cancelled statuses.
pub fn offset_surface_points_cover_curve(
    k: &Kernel,
    surface: &Surface,
    domain: &crate::geom::extent2d::Extent2d,
    curve: &BSplineCurve,
    tol: f64,
) -> Result<bool> {
    use crate::error::ignored;
    use crate::surface::surface::p4::NoObject;
    use crate::surface::surface::p5::DropPointOptions;
    use crate::surface::surface::SurfaceKind;

    let surface = surface.clone_for_evaluation()?;
    let SurfaceKind::OffsetSurface(off) = surface.kind() else {
        return Ok(false);
    };
    let base = off.base_surface();
    if matches!(base.kind(), SurfaceKind::OffsetSurface(_)) || !(tol.is_finite() && tol > 0.0) {
        return Ok(false);
    }
    let d = off.offset_distance();
    let base_net = NetSurface::offset_of_exact(k, base, d)?;
    let extended = off.with_extended_base_surface(|e| -> Result<_> {
        let Some(e) = e else { return Ok(None) };
        Ok(NetSurface::offset_of_exact(k, e, d)?.zip(Some(e.natural_uv_domain_with_nurb(k)?)))
    })?;
    let base_domain = base.natural_uv_domain_with_nurb(k)?;
    // (the net the offset evaluates by at `uv`: its base's inside the base's domain, else its
    // extension's inside that one's)
    let net_at = |uv: Point2| {
        if base_domain.contains_point(uv, 0.0) {
            return base_net.as_ref();
        }
        let (net, over) = extended.as_ref()?;
        over.contains_point(uv, 0.0).then_some(net)
    };
    let Ok(cn) = NurbsCurve::of(curve) else {
        return Ok(false);
    };
    let (Some(&lo), Some(&hi)) = (cn.u.get(cn.p), cn.u.get(cn.n)) else {
        return Ok(false);
    };
    let speed = ignored(curve_derivs_over(&cn, Ivl::new(lo, hi), 1, None))?;
    let Some(length) = speed
        .and_then(|c| c.get(1).copied())
        .and_then(norm_upper)
        .map(|v| v * (hi - lo))
    else {
        return Ok(false);
    };
    let pieces = (4.0 * length / tol).ceil().max(1.0);
    if !pieces.is_finite() || pieces > MAX_COVER_PIECES {
        return Ok(false);
    }
    let count = pieces as usize;
    let at = |i: usize| {
        if i == count {
            hi
        } else {
            lo + (hi - lo) * (i as f64 / pieces)
        }
    };
    // (an enclosed point of the surface near the middle of each piece, where there is one)
    let mut near: Vec<Option<V3<Ivl>>> = Vec::new();
    let mut guess = None;
    for i in 0..count {
        k.check_cancelled(OP)?;
        let point = curve.evaluate_point(0.5 * (at(i) + at(i + 1)))?;
        let opts = DropPointOptions {
            guess_uv: guess,
            ..DropPointOptions::default()
        };
        let foot = ignored(surface.drop_point::<NoObject>(k, point, domain, &opts))?
            .filter(|d| d.success)
            .map(|d| d.result_uv);
        guess = foot.or(guess);
        let Some((uv, net)) = foot.and_then(|uv| Some((uv, net_at(uv)?))) else {
            near.push(None);
            continue;
        };
        if !net.agrees(k, &surface, &[uv])? {
            return Ok(false);
        }
        let w = V3 {
            x: Ivl::from(uv.x),
            y: Ivl::from(uv.y),
            z: Ivl::from(0.0),
        };
        near.push(match net.partials(&[w], 0, 0) {
            Ok((p, _)) => Some(p.at(0, 0)),
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            // a point where the normal is lost: a neighbouring piece's stands for it
            Err(_) => None,
        });
    }
    for i in 0..count {
        let piece = ignored(curve_derivs_over(&cn, Ivl::new(at(i), at(i + 1)), 0, None))?;
        let Some(piece) = piece.and_then(|c| c.first().copied()) else {
            return Ok(false);
        };
        let covered = [Some(i), i.checked_sub(1), i.checked_add(1)]
            .into_iter()
            .flatten()
            .filter_map(|j| near.get(j).copied().flatten())
            .any(|q| norm_upper(minus(piece, q)).is_some_and(|far| far <= tol));
        if !covered {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The most pieces [`offset_surface_points_cover_curve`] covers a curve by.
const MAX_COVER_PIECES: f64 = 1024.0;

/// Not upstream (#20373): [`plane_gap_bound`] of the curve data `cn` over `range` against the
/// net of `surface`, for a plane or a B-spline surface (whose net is the surface, as
/// [`NetSurface::of`] takes it) whose net agrees with the surface at its four corners. `None`
/// for other kinds, a net that is not bilinear, and where [`plane_gap_bound`] gives none. A cone
/// or cylinder takes [`cone_residual::cone_curve_gap_bound`] instead (its STEP domain for the
/// box).
///
/// It bounds the distance to the surface over its whole parameter box (the net's), not over
/// the face's `uv_domain`. That is sound: it is the quantity [`curve_face_gap_bound_within`]
/// bounds, whose bisection takes each nearest point as a witness anywhere in the box
/// (`dist(C(t), S) <= |C(t) - S(w)|` for any `w` there), so a bound over the box is an upper
/// bound on that same distance; the face's extent within the surface is its trims', which the
/// trim bounds cover ([`trim_image_gap_bound_within`]).
///
/// # Errors
///
/// The kernel's unported and cancelled statuses.
fn plane_face_gap_bound(
    k: &Kernel,
    surface: &Surface,
    cn: &NurbsCurve,
    range: [f64; 2],
) -> Result<Option<f64>> {
    use crate::surface::surface::SurfaceKind;
    // (not upstream, tangency-labs/solidcraft#23213: a cone's or cylinder's in closed form)
    if let SurfaceKind::Cone(cone) = surface.kind() {
        return cone_residual::cone_curve_gap_bound(k, cone, cn, range);
    }
    if !matches!(
        surface.kind(),
        SurfaceKind::Plane(_) | SurfaceKind::BSpline(_)
    ) {
        return Ok(None);
    }
    let Some(net) = NetSurface::of(k, surface, &[])? else {
        return Ok(None);
    };
    let (u, v) = net.domain();
    let corners = [
        Point2::new(u.lo, v.lo),
        Point2::new(u.hi, v.lo),
        Point2::new(u.lo, v.hi),
        Point2::new(u.hi, v.hi),
    ];
    let Some(net) = NetSurface::of(k, surface, &corners)? else {
        return Ok(None);
    };
    // (the bound is on the distance to the net: the net's own distance to the surface added)
    let (Some(g), Some(off)) = (
        plane_gap_bound(cn, &net.net, range),
        net_to_surface_bound(k, surface, &net.net)?,
    ) else {
        return Ok(None);
    };
    let bound = (Ivl::from(g) + Ivl::from(off)).hi;
    Ok(bound.is_finite().then_some(bound))
}

/// Not upstream (#20373): an upper bound on the distance from each point of the net `net`
/// (the net [`NetSurface::of`] takes for `surface`) over its parameter box to `surface` at the
/// same parameters, for a bound taken on the net ([`plane_gap_bound`],
/// [`structured_trim_gap_bound`]) to hold for the surface: `0` for a surface that evaluates by
/// that net (a B-spline, a ball patch, a sphere, a torus, a surface of revolution or of
/// extrusion: [`Surface::evaluate`] and `as_b_spline` take the same net); for a plane, which
/// evaluates by its analytic formula `O + u s_u X + v s_v Y`, the largest distance at the
/// net's four corners, each held exactly and enclosed within a few ulps
/// ([`exact_corner_offset`]; in outward-rounded interval arithmetic where that gives none). The net bilinear
/// (degree 1 by 1, two by two points of one weight, clamped knots: [`bilinear_net`]), the
/// difference of net and plane is bilinear in `(u, v)` over the box, so each of its values is
/// a convex combination of its corner values and its length is at most the largest corner
/// length. A cone (and cylinder) evaluates its point by its STEP formula at the parameters
/// converted from its net's (#20643): the distance from its net to that point over the whole
/// net is enclosed in closed form ([`cone_residual::cone_net_residual`]: the net's distance to
/// the cone's axis and height against the formula's, the polar conversion's angle against the
/// net's, and the rounding of the evaluation). `None` for any other
/// surface, any other net of a plane, and a plane whose box is not inside its analytic domain
/// while it clamps its parameters there (the plane then not affine over the box).
/// `Err` only for a cancelled kernel (the cone's enclosure polls it per piece).
fn net_to_surface_bound(k: &Kernel, surface: &Surface, net: &Nurbs) -> Result<Option<f64>> {
    net_to_surface_bound_within(k, surface, net, None)
}

/// [`net_to_surface_bound`] over the net's parameters in `window` (`[[u0, u1], [v0, v1]]`,
/// the whole net where `None`): a cone's residual taken over that box only
/// ([`cone_residual::cone_net_residual_within`]), every other surface's as over the whole net
/// (#20643: a trim's image lies over the box of its UV curve, [`nurbs_uv_box`], so the seam's
/// tear of a full-turn cone counts only for a trim that reaches the seam).
fn net_to_surface_bound_within(
    k: &Kernel,
    surface: &Surface,
    net: &Nurbs,
    window: Option<[[f64; 2]; 2]>,
) -> Result<Option<f64>> {
    use crate::surface::surface::SurfaceKind;
    Ok(match surface.kind() {
        SurfaceKind::BSpline(_)
        | SurfaceKind::BallPatch(_)
        | SurfaceKind::Sphere(_)
        | SurfaceKind::Torus(_)
        | SurfaceKind::SurfOfRevolution(_)
        | SurfaceKind::SurfOfExtrusion(_) => Some(0.0),
        SurfaceKind::Cone(c) => return cone_residual::cone_net_residual_within(k, c, net, window),
        SurfaceKind::Plane(plane) => plane_net_to_surface_bound(plane, net),
        _ => None,
    })
}

/// [`net_to_surface_bound`] of a plane: the largest distance at the net's four corners.
fn plane_net_to_surface_bound(plane: &crate::surface::plane::Plane, net: &Nurbs) -> Option<f64> {
    bilinear_net(net)?;
    let (&u0, &u1, &v0, &v1) = (net.u.get(1)?, net.u.get(2)?, net.v.get(1)?, net.v.get(2)?);
    let ivl3 = |p: crate::math::Vec3| V3 {
        x: Ivl::from(p.x),
        y: Ivl::from(p.y),
        z: Ivl::from(p.z),
    };
    let position = plane.position();
    let (o, x, y) = (
        ivl3(position.origin()),
        ivl3(position.x_axis()),
        ivl3(position.y_axis()),
    );
    let scale = plane.uv_scale();
    let mut worst = 0.0_f64;
    // (the net's control points: u-major, `P_ij` at `(i nv + j) 4`)
    for (i, u) in [u0, u1].into_iter().enumerate() {
        for (j, v) in [v0, v1].into_iter().enumerate() {
            if !plane.is_out_of_bounds_enabled()
                && !plane
                    .step_uv_domain()
                    .contains_point(Point2::new(u, v), 0.0)
            {
                return None;
            }
            let s = net.pw.get(4 * (2 * i + j)..4 * (2 * i + j) + 4)?;
            let p = [*s.first()?, *s.get(1)?, *s.get(2)?, *s.get(3)?];
            let exact = exact_corner_offset(p, position, [u, v], [scale.x, scale.y]);
            let corner = if let Some(d) = exact {
                d
            } else {
                let on_net = point_of(p)?;
                let on_plane = plus(
                    o,
                    plus(
                        scaled(x, Ivl::from(u) * Ivl::from(scale.x)),
                        scaled(y, Ivl::from(v) * Ivl::from(scale.y)),
                    ),
                );
                minus(on_net, on_plane)
            };
            worst = worst.max(norm_upper(corner)?);
        }
    }
    worst.is_finite().then_some(worst)
}

/// Not upstream (#20373 review r4): the difference `P - (O + (u s_u) X + (v s_v) Y)` of a net
/// corner `P` of unit weight (`p`, homogeneous) from the plane `position` at the corner's
/// parameters, each coordinate held exactly as an expansion ([`crate::geom::expansion`]: the
/// products `u s_u`, their products with the axes and the sums are error-free) and enclosed by
/// summing its components outward, least significant first, so that the enclosure is within a
/// few ulps of the exact coordinate (an interval evaluation of the formula widens by an ulp of
/// the corner's size at each step: at `|u| = 1.2e6` about `2e-9`, 12 to 21 times the distance).
/// `None` for another weight and where an expansion product is out of range (then the caller
/// encloses the formula in intervals).
fn exact_corner_offset(
    p: [f64; 4],
    position: &crate::geom::axis2_placement::Axis2Placement,
    [u, v]: [f64; 2],
    [su, sv]: [f64; 2],
) -> Option<V3<Ivl>> {
    use crate::geom::expansion::{product, scale, sub};
    let [px, py, pz, w] = p;
    if w != 1.0 || !(px.is_finite() && py.is_finite() && pz.is_finite()) {
        return None;
    }
    let (o, x, y) = (position.origin(), position.x_axis(), position.y_axis());
    let (us, vs) = (product(u, su)?, product(v, sv)?);
    let coordinate = |pk: f64, ok: f64, xk: f64, yk: f64| -> Option<Ivl> {
        let d = sub(&sub(&sub(&[pk], &[ok]), &scale(&us, xk)?), &scale(&vs, yk)?);
        let mut parts = d.iter().copied();
        let first = Ivl::from(parts.next().unwrap_or(0.0));
        let sum = parts.fold(first, |acc, c| acc + Ivl::from(c));
        sum.is_finite().then_some(sum)
    };
    Some(V3 {
        x: coordinate(px, o.x, x.x, y.x)?,
        y: coordinate(py, o.y, x.y, y.y)?,
        z: coordinate(pz, o.z, x.z, y.z)?,
    })
}

/// Not upstream (#20373 review r4): the net's own distance to the surface the bisections
/// ([`trim_image_gap_bound_within`], [`curve_face_gap_bound_within`]) add to the bound they
/// take on `net`: [`net_to_surface_bound`] of `surface`, and for an offset (whose net is its
/// base's, moved by the offset along the net's normals) `0` where the base evaluates by that
/// net; `None` where it is not enclosed (the bisection then gives no bound): a surface or
/// net [`net_to_surface_bound`] does not bound, and an offset of a base whose net is off it
/// (the offset's normals are then the base's, not the net's, which no residual of points
/// bounds). `window` limits a cone's residual to the net's parameters in that box
/// ([`net_to_surface_bound_within`]: a trim's UV box, [`nurbs_uv_box`]); the whole net where
/// `None`.
fn bisection_residual(
    k: &Kernel,
    surface: &Surface,
    net: &NetSurface,
    window: Option<[[f64; 2]; 2]>,
) -> Result<Option<f64>> {
    use crate::surface::surface::SurfaceKind;
    // (#20432: an offset enclosed from its blend's definition, which the offset evaluates by
    // ([`NetSurface::of_definition_offset`]), is enclosed as the surface itself)
    if net.def.is_some() {
        return Ok(Some(0.0));
    }
    Ok(match (net.offset, surface.kind()) {
        (None, _) => return net_to_surface_bound_within(k, surface, &net.net, window),
        (Some(_), SurfaceKind::OffsetSurface(off)) => {
            let base_surface = off.base_surface();
            if matches!(base_surface.kind(), SurfaceKind::Cone(_)) {
                // (#20643 review) An offset of a cone evaluates its point (`point_with`) as the
                // cone's point plus the distance along the normal of the net's first
                // partials, and the cone's point is its formula's (`Cone::evaluate_rows`),
                // the partials its net's: the offset is off the net's offset by exactly the
                // base's distance off its net, at any distance. (The step to the formula's
                // normal where `|S_u × S_v|² < EFF_ZERO_SQ` is never reached on a box
                // [`NetSurface::partials`] bounds: it refuses one whose cross product may be
                // under `1e3 EFF_ZERO`.) Not counted here, as for every offset base: the
                // rounding of that step's normal and of its product with the distance.
                return net_to_surface_bound_within(k, base_surface, &net.net, window);
            }
            match net_to_surface_bound(k, base_surface, &net.net)? {
                Some(base) => (base == 0.0).then_some(0.0),
                None => None,
            }
        }
        (Some(_), _) => None,
    })
}

/// Not upstream (#20373): a proved bound on the distance from every point of the curve `cn`
/// over `range` to the net `net` over its parameter box, for a net of degree 1 by 1 with two by
/// two control points of one positive weight: the bilinear `S(a, b) = P00 + a E1 + b E2 + a b T`
/// over `a, b` in `[0, 1]` (`E1 = P10 - P00`, `E2 = P01 - P00`, `T` the twist `P11 - P10 - P01 +
/// P00`; a plane's net has `T` zero up to the rounding of its corners).
///
/// A rational curve of positive weights is at each parameter a convex combination of the
/// control points whose basis functions do not vanish there: over `range`, of those `P_i`
/// whose knot span `[u_i, u_{i+p+1}]` meets it. The orthogonal projection onto the plane
/// through `P00` spanned by `E1, E2` is affine, so the projection `F(t)` of the curve's point
/// `C(t)` has the same convex combination of the control points' projections' parameters
/// `(a_i, b_i)`, and lies in `[0, 1]^2` when each of those does. `S(a(t), b(t))` is then a
/// point of the net over its box, and
///
/// `dist(C(t), S) <= |C(t) - F(t)| + |a b| |T| <= max_i |N . (P_i - P00)| / |N| + |T|`
///
/// (`N = E1 x E2`; `|N . (C - P00)|` is the convex combination of the control points' values,
/// at most the largest). Every quantity is enclosed in outward-rounded interval arithmetic
/// from the stored homogeneous data (the points `P = (x w, y w, z w) / w`), so the bound counts
/// the rounding; the parameters `(a_i, b_i)` are `((d x E2) . N, (E1 x d) . N) / |N|^2` for
/// `d = P_i - P00`.
///
/// `None` (the caller bisects instead) for any other net, an empty, unordered or not finite
/// `range`, a weight of the curve's that is not positive or not finite, a degenerate net (`|N|^2`
/// not positive), a projected control point not inside the box, or a bound that is not finite.
pub(crate) fn plane_gap_bound(cn: &NurbsCurve, net: &Nurbs, [lo, hi]: [f64; 2]) -> Option<f64> {
    if !(lo.is_finite() && hi.is_finite() && lo < hi) {
        return None;
    }
    let ([p00, e1, e2], twist) = bilinear_net(net)?;
    let normal = cross(e1, e2);
    let nn = dot(normal, normal);
    if !nn.is_positive() {
        return None;
    }
    let length = nn.sqrt();
    let inside = |x: Ivl| x.lo >= 0.0 && x.hi <= 1.0;
    let mut worst = 0.0_f64;
    let mut any = false;
    for i in 0..cn.n {
        let (Some(&a), Some(&b)) = (cn.u.get(i), cn.u.get(i + cn.p + 1)) else {
            return None;
        };
        // (only control points whose basis function may not vanish somewhere in `range`)
        if !(a <= hi && b >= lo) {
            continue;
        }
        let s = cn.pw.get(4 * i..4 * i + 4)?;
        let q = point_of([*s.first()?, *s.get(1)?, *s.get(2)?, *s.get(3)?])?;
        let d = minus(q, p00);
        let alpha = dot(cross(d, e2), normal) / nn;
        let beta = dot(cross(e1, d), normal) / nn;
        if !(inside(alpha) && inside(beta)) {
            return None;
        }
        let height = Ivl::from(dot(normal, d).mag()) / length;
        if !height.is_finite() {
            return None;
        }
        worst = worst.max(height.hi);
        any = true;
    }
    let bound = (Ivl::from(worst) + Ivl::from(twist)).hi;
    (any && bound.is_finite()).then_some(bound)
}

/// Not upstream (#20373): a proved bound on the trim image gap of [`trim_image_gap_bound_within`]
/// (`max |C(ψ(s)) - S(W(s))|` over `range` for a continuous `ψ` of `range` onto itself with
/// its ends fixed) of the curve data `cn` against the trim data `wn` on the net `net`, where
/// the image `S(W)` is, up to a plane net's twist, a curve with the same rational structure as
/// the curve: then each of its points is the same convex combination of its control points
/// `D_i` as the curve's corresponding point is of the curve's `C_i`, and the gap is at most
/// `max_i |C_i - D_i|`. Two cases, each with every weight positive:
///
/// - **A trim on a plane with the curve's knots and weights** (bit for bit): the net bilinear
///   as [`plane_gap_bound`] takes it, `S(a, b) = F(a, b) + a b T` with `F` affine. `F(W)` is
///   the rational curve with control points `F(q_i)` and the trim's weights, the curve's, over
///   the curve's knots, so `C(t) - F(W(t)) = Σ R_i(t) (C_i - F(q_i))` with `R_i >= 0`
///   summing to 1, and `|a b T| <= |T|` where every `q_i` (the trim's points in the net's box
///   fractions) is in `[0, 1]^2`, so the trim is (convex hull). `ψ` is the identity; only
///   the control points whose span meets `range` count.
/// - **A trim of degree 1 along the whole `u` side of a net of degree 1 in `v`** (or along the
///   `v` side of a net of degree 1 in `u`, taken on the net with `u` and `v` swapped,
///   `swapped_uv`: an extrude's side as the stitch's orientation leaves it, #20373): `W(s)` runs
///   from `(u_a, v)` to `(u_b, v)` at a constant `v` (the trim's weights 1, so `u(s)` is linear
///   and the `v` exact), `[u_a, u_b]` within the net's `u` domain `[u_0, u_1]` in either
///   direction (one running from `u_1`'s end compared with the row backwards), and `range`
///   the whole domain of both the trim and the curve. Where `[u_a, u_b]` falls short of `[u_0, u_1]`
///   the bound adds the row's speed times the shortfall (`row_lipschitz`). The net's row at `v` has control points `D_i = (1 - β)
///   P_i0 + β P_i1` (`β` the fraction of `v` in the net's `v` domain), weights `w_i0 = w_i1`,
///   those of the curve (bit for bit), and the curve's degree and number of points. Both
///   knot vectors clamped, with every interior knot of multiplicity the degree, each is a
///   chain of rational Bézier segments, the `j`-th of the row's and the curve's with the same
///   weights; `ψ` takes `s` to the curve's parameter at the same fraction of the `j`-th
///   segment as `u(s)` is of the row's (continuous and increasing, its ends fixed), and each
///   segment's points are the same Bernstein combination of their control points.
/// - **A trim that is its curve taken back through the net** (#22930): the curve and the
///   trim chains of rational Bézier segments over the same range, on a net of rational
///   Bézier patches; the net's patch composed with each segment of the trim is a rational
///   polynomial, and its difference with the curve's segment is bounded by its Bernstein
///   coefficients ([`composed_trim_gap_bound`]). `ψ` is the identity, so the bound is also
///   one at equal parameters.
///
/// Every quantity is enclosed in outward-rounded interval arithmetic from the stored data, so
/// the bound counts the rounding. `None` (the caller bisects) for any other structure.
/// (On a kernel that is never cancelled, so its only error does not arise.)
#[cfg(test)]
pub(crate) fn structured_trim_gap_bound(
    cn: &NurbsCurve,
    wn: &NurbsCurve,
    net: &Nurbs,
    range: [f64; 2],
) -> Option<f64> {
    structured_trim_gap_bound_as(&Kernel::default(), cn, wn, net, range, false)
        .ok()
        .flatten()
}

/// [`structured_trim_gap_bound`], or with `same_parameter` (#22034) a bound on the gap at
/// equal parameters, `max |C(s) - S(W(s))|` over `range` (the gap
/// [`trim_same_parameter_gap_bound_within`] bounds): the first case's `ψ` is the identity, so
/// its bound is that gap's already; the second case adds how far its `ψ` moves the curve's
/// parameter ([`iso_row_gap_bound`]).
///
/// # Errors
///
/// The kernel's cancelled status (the third case polls it on each span).
fn structured_trim_gap_bound_as(
    k: &Kernel,
    cn: &NurbsCurve,
    wn: &NurbsCurve,
    net: &Nurbs,
    [lo, hi]: [f64; 2],
    same_parameter: bool,
) -> Result<Option<f64>> {
    if !(lo.is_finite() && hi.is_finite() && lo < hi) {
        return Ok(None);
    }
    if cn.pw.len() != 4 * cn.n || wn.pw.len() != 4 * wn.n {
        return Ok(None);
    }
    // (a plane net: the curve's own structure; where that does not apply, the iso case below
    // may)
    if let Some(bound) = bilinear_trim_gap_bound(cn, wn, net, [lo, hi]) {
        return Ok(Some(bound));
    }
    // (an iso line along the `u` side of a net of degree 1 in `v`, or along a linear
    // ruling of one of degree 1 in `v`, or along the `v` side / ruling of one of degree 1
    // in `u`: the same line on the net with `u` and `v` swapped; at equal parameters also
    // one along the net's first or last row or column, whatever its degree across it,
    // [`end_row`])
    if net.q == 1 || same_parameter {
        if let Some(bound) = iso_row_gap_bound(cn, wn, net, [lo, hi], same_parameter) {
            return Ok(Some(bound));
        }
        if net.q == 1 {
            if let Some(bound) = iso_ruling_gap_bound(cn, wn, net, [lo, hi]) {
                return Ok(Some(bound));
            }
        }
    }
    if net.p == 1 || same_parameter {
        if let Some((swapped, sw)) = swapped_uv(k, net, wn)? {
            if let Some(bound) = iso_row_gap_bound(cn, &sw, &swapped, [lo, hi], same_parameter) {
                return Ok(Some(bound));
            }
            if swapped.q == 1 {
                if let Some(bound) = iso_ruling_gap_bound(cn, &sw, &swapped, [lo, hi]) {
                    return Ok(Some(bound));
                }
            }
        }
    }
    // (#22930: a trim that is its curve taken back through the net, a Bézier chain over the
    // curve's range, at equal parameters, so for either question)
    composed_trim_gap_bound(k, cn, wn, net, [lo, hi])
}

/// Not upstream (#20373): an enclosure `(lo, hi)` of the exact product `a w`: the rounded
/// product twice where it is exact, the outward-rounded interval product otherwise. The
/// product `r = fl(a w)` is exact where `a` is zero, or where the fused residual
/// `fma(a, w, -r)` (the exact `a w - r` rounded once) is zero and the residual cannot have
/// rounded to zero: with `|r| >= 2^-969` the exact product's lowest bit is at least
/// `2^-1074`, the smallest subnormal, so the residual is representable and the fused one is
/// it. Below that (`|r|` in `[2^-970, 2^-969)` has a lowest bit down to `2^-1075`) a
/// residual of `2^-1075` ties to the even `0` (#20373 review r4: `a = w 2^971 = 2 - 2^-52`,
/// `r = (2 - 2^-51) 2^-970`, `a w - r = 2^-1075`, the fused residual `0`).
fn product_enclosure(a: f64, w: f64) -> (f64, f64) {
    let r = a * w;
    let exact = a == 0.0
        || (r.is_finite()
            && r.abs() >= 2.0 * f64::MIN_POSITIVE / f64::EPSILON
            && a.mul_add(w, -r) == 0.0);
    if exact {
        (r, r)
    } else {
        let enclosed = Ivl::from(a) * Ivl::from(w);
        (enclosed.lo, enclosed.hi)
    }
}

/// The first case of [`structured_trim_gap_bound`]: a trim on a bilinear net with the curve's
/// knots and weights. Every trim point `q_i = (x_i, y_i) / w_i` must lie in the net's box
/// `[u_0, u_1] x [v_0, v_1]` (the convex hull, so `|a b T| <= |T|`); that is decided from the
/// stored data, `u_0 w_i <= x_i <= u_1 w_i` (and so in `v`, `w_i > 0`): exactly for `w_i = 1`
/// and for a product that rounds to itself (a zero factor, or a zero fused residual),
/// otherwise with the product enclosed (outward-rounded, so a point is taken as inside only
/// where it is). A point on the box's edge (an extrude's side, whose trims run along its net's
/// edges: #20373) is inside; an enclosure of its fraction `(x_i / w_i - u_0) / (u_1 - u_0)`
/// rounds past `[0, 1]`, so the fractions only enclose `F(q_i)`. `None` where it does not apply.
fn bilinear_trim_gap_bound(
    cn: &NurbsCurve,
    wn: &NurbsCurve,
    net: &Nurbs,
    [lo, hi]: [f64; 2],
) -> Option<f64> {
    let point = |pw: &[f64], i: usize| -> Option<(V3<Ivl>, f64)> {
        let s = pw.get(4 * i..4 * i + 4)?;
        let [x, y, z, w] = [*s.first()?, *s.get(1)?, *s.get(2)?, *s.get(3)?];
        Some((point_of([x, y, z, w])?, w))
    };
    {
        let (corners, twist) = bilinear_net(net)?;
        if !(wn.p == cn.p && wn.n == cn.n && wn.u == cn.u) {
            return None;
        }
        let [p00, e1, e2] = corners;
        let (Some(&u0), Some(&u1), Some(&v0), Some(&v1)) =
            (net.u.first(), net.u.last(), net.v.first(), net.v.last())
        else {
            return None;
        };
        let (du, dv) = (Ivl::from(u1) - Ivl::from(u0), Ivl::from(v1) - Ivl::from(v0));
        if !(du.is_positive() && dv.is_positive()) {
            return None;
        }
        // (`x / w` in `[a, b]` for `w > 0`, from the stored `x` and `w`: `a w <= x <= b w`,
        // each product compared exactly where it rounds to itself, enclosed otherwise)
        let within = |x: f64, w: f64, a: f64, b: f64| {
            if !(w > 0.0 && w.is_finite()) {
                return false;
            }
            if w == 1.0 {
                return a <= x && x <= b;
            }
            product_enclosure(a, w).1 <= x && x <= product_enclosure(b, w).0
        };
        let mut worst = 0.0_f64;
        let mut any = false;
        for i in 0..cn.n {
            let (Some(&a), Some(&b)) = (cn.u.get(i), cn.u.get(i + cn.p + 1)) else {
                return None;
            };
            let (c, wc) = point(&cn.pw, i)?;
            let (q, wq) = point(&wn.pw, i)?;
            if wc.to_bits() != wq.to_bits() {
                return None;
            }
            // (every point of the trim: the hull's, so the twist term is at most `|T|`)
            let s = wn.pw.get(4 * i..4 * i + 2)?;
            if !(within(*s.first()?, wq, u0, u1) && within(*s.get(1)?, wq, v0, v1)) {
                return None;
            }
            let alpha = (q.x - Ivl::from(u0)) / du;
            let beta = (q.y - Ivl::from(v0)) / dv;
            if !(a <= hi && b >= lo) {
                continue;
            }
            let f = plus(plus(p00, scaled(e1, alpha)), scaled(e2, beta));
            worst = worst.max(norm_upper(minus(c, f))?);
            any = true;
        }
        let bound = (Ivl::from(worst) + Ivl::from(twist)).hi;
        (any && bound.is_finite()).then_some(bound)
    }
}

/// The second case of [`structured_trim_gap_bound`]: a trim of degree 1 along the `u` side of
/// the net `net`, of degree 1 in `v`.
///
/// With `same_parameter` (#22034), a bound at equal parameters instead:
/// `|C(s) - S(W(s))| <= |C(s) - C(ψ(s))| + |C(ψ(s)) - S(W(s))|`, the second term the bound
/// above. `τ(u(s))` (the trim's `u` mapped linearly onto the whole side, as the slip below
/// takes it) is linear in `s`, from one end of the side at `lo` to the other at `hi`, and `ψ`
/// maps each row segment's fraction linearly onto the curve segment's, so `s - ψ(s)` is linear
/// over each segment and largest in size at one of their ends: at the curve's knot `t_j`,
/// `ψ(s_j) = t_j` for the `s_j` at which `τ(u(s))` reaches the row's knot facing it
/// ([`psi_shift`]). With `L` a bound on the curve's speed ([`row_lipschitz`] of the curve's
/// own points), the first term is at most `L max_j |s_j - t_j|`.
fn iso_row_gap_bound(
    cn: &NurbsCurve,
    wn: &NurbsCurve,
    net: &Nurbs,
    [lo, hi]: [f64; 2],
    same_parameter: bool,
) -> Option<f64> {
    let point = |pw: &[f64], i: usize| -> Option<(V3<Ivl>, f64)> {
        let s = pw.get(4 * i..4 * i + 4)?;
        let [x, y, z, w] = [*s.first()?, *s.get(1)?, *s.get(2)?, *s.get(3)?];
        Some((point_of([x, y, z, w])?, w))
    };
    if cn.pw.len() != 4 * cn.n || wn.pw.len() != 4 * wn.n {
        return None;
    }
    // (at equal parameters, a trim along the net's first or last row is taken whatever the
    // net's degree in `v` ([`end_row`]); the bound of [`structured_trim_gap_bound`] keeps
    // the nets of degree 1 in `v` it always took, so the bounds it gives are unchanged)
    let two_rows = net.q == 1 && net.nv == 2;
    if !(wn.p == 1 && wn.n == 2 && net.p == cn.p && net.nu == cn.n && (two_rows || same_parameter))
    {
        return None;
    }
    if net.pw.len() != 4 * net.nu * net.nv {
        return None;
    }
    let ends =
        |k: &[f64], p: usize, n: usize| -> Option<[f64; 2]> { Some([*k.get(p)?, *k.get(n)?]) };
    if ends(&wn.u, wn.p, wn.n)? != [lo, hi] {
        return None;
    }
    // (the curve's points and knots over `[lo, hi]`: its own where its domain is `[lo, hi]`,
    // and at equal parameters a line's piece over `[lo, hi]` of a longer domain, [`line_piece`])
    let (curve, knots) = if ends(&cn.u, cn.p, cn.n)? == [lo, hi] {
        let points = (0..cn.n)
            .map(|i| point(&cn.pw, i))
            .collect::<Option<Vec<_>>>()?;
        (points, cn.u.clone())
    } else if same_parameter {
        line_piece(cn, [lo, hi])?
    } else {
        return None;
    };
    let raw = |i: usize| -> Option<[f64; 4]> {
        let s = wn.pw.get(4 * i..4 * i + 4)?;
        Some([*s.first()?, *s.get(1)?, *s.get(2)?, *s.get(3)?])
    };
    let ([u_a, v_a, _, w_a], [u_b, v_b, _, w_b]) = (raw(0)?, raw(1)?);
    let (Some(&nu0), Some(&nu1), Some(&nv0), Some(&nv1)) =
        (net.u.first(), net.u.last(), net.v.first(), net.v.last())
    else {
        return None;
    };
    // (a trim running against the side's `u`, from `u_1`'s end to `u_0`'s, runs the row
    // backwards: the curve's `i`-th point then faces the row's `n - 1 - i`-th, the row's
    // segments taken in the reverse order)
    let rev = u_a > u_b;
    let (u_lo, u_hi) = if rev { (u_b, u_a) } else { (u_a, u_b) };
    if !(w_a == 1.0 && w_b == 1.0 && nu0 <= u_lo && u_lo < u_hi && u_hi <= nu1) {
        return None;
    }
    // (at equal parameters, a trim along the row at about the row's own parameter, on a curve
    // with the row's knots: `S(W(s))` is the row at `s` but for how far the trim's parameter
    // and its `v` stand off it, which the row's speed and the net's spread across its rows
    // bound, so no Bézier chain is needed ([`row_parameter_shift`]); taken only where the
    // chains are not, so the bounds the chains give stay as they were)
    let chains = bezier_chain(&knots, cn.p, cn.n) && bezier_chain(&net.u, net.p, net.nu);
    let own_parameter = if chains || !same_parameter {
        None
    } else {
        row_parameter_shift(&knots, &net.u, [lo, hi], [u_a, u_b], rev)
    };
    // (a trim whose `v` drifts along it: only on a net of two rows, whose `v` is linear)
    let drift = v_a != v_b;
    if !((chains && !drift) || own_parameter.is_some_and(|_| !drift || two_rows)) {
        return None;
    }
    let mut worst = 0.0_f64;
    let row = if two_rows {
        let clamped_v = matches!(net.v.as_slice(), [a, b, c, d] if a == b && b < c && c == d);
        if !(clamped_v && nv0 <= v_a && v_a <= nv1 && nv0 <= v_b && v_b <= nv1) {
            return None;
        }
        // (`nv0 <= v_a <= nv1` exactly, so the true `beta` is in `[0, 1]` as well as in the
        // enclosure, whose outward rounding can pass an end by an ulp: the trim at the side's
        // top, `v_a == nv1`, encloses `beta` as `[1 - ulp, 1 + ulp]`)
        let beta = (Ivl::from(v_a) - Ivl::from(nv0)) / (Ivl::from(nv1) - Ivl::from(nv0));
        let beta = Ivl::new(beta.lo.max(0.0), beta.hi.min(1.0));
        if beta.lo.is_nan() || beta.hi.is_nan() || beta.lo > beta.hi {
            return None;
        }
        let one_less = Ivl::from(1.0) - beta;
        let mut row = Vec::new();
        for j in 0..net.nu {
            let (p0, w0) = point(&net.pw, 2 * j)?;
            let (p1, w1) = point(&net.pw, 2 * j + 1)?;
            if w0.to_bits() != w1.to_bits() {
                return None;
            }
            row.push((plus(scaled(p0, one_less), scaled(p1, beta)), w0));
        }
        row
    } else {
        end_row(net, v_a)?
            .into_iter()
            .map(|i| point(&net.pw, i))
            .collect::<Option<Vec<_>>>()?
    };
    for (i, &(c, wc)) in curve.iter().enumerate() {
        let &(d, w) = row.get(if rev { cn.n.checked_sub(1 + i)? } else { i })?;
        if w.to_bits() != wc.to_bits() {
            return None;
        }
        worst = worst.max(norm_upper(minus(c, d))?);
    }
    // (a trim whose ends fall short of the side's, by `slip` in `u` at most, an ulp in the
    // extrudes of #20373: its image is the row over `[u_a, u_b]`, and the row at `u` is
    // within `L |u - τ(u)| <= L slip` of the row at `τ(u)`, `τ` the linear map of
    // `[u_a, u_b]` onto the whole side keeping its direction, which the bound above holds
    // for)
    if let Some(shift) = own_parameter {
        // (about the row's own parameter: the row at the trim's `u(s)` is within the row's
        // speed times `shift` of the row at `s` (or `lo + hi - s`), the point the curve's is
        // compared with above; `ψ` is the identity)
        if shift > 0.0 {
            let speed = spline_speed(&row, &net.u, net.p)?;
            worst = (Ivl::from(worst) + Ivl::from(speed) * Ivl::from(shift)).hi;
        }
        // (a `v` that drifts from `v_a` to `v_b`: on two rows of equal weights the net at `v` is
        // `(1 - β) R_0 + β R_1` at every `u`, so moving `β` moves the point by `|Δβ|` times
        // `|R_1 - R_0| = |Σ R_j (P_j1 - P_j0)| <= max_j |P_j1 - P_j0|`)
        if drift {
            let mut spread = 0.0_f64;
            for j in 0..net.nu {
                let (p0, _) = point(&net.pw, 2 * j)?;
                let (p1, _) = point(&net.pw, 2 * j + 1)?;
                spread = spread.max(norm_upper(minus(p1, p0))?);
            }
            let moved =
                ((Ivl::from(v_b) - Ivl::from(v_a)) / (Ivl::from(nv1) - Ivl::from(nv0))).mag();
            worst = (Ivl::from(worst) + Ivl::from(spread) * Ivl::from(moved)).hi;
        }
        return worst.is_finite().then_some(worst);
    }
    let slip = (Ivl::from(u_lo) - Ivl::from(nu0))
        .hi
        .max((Ivl::from(nu1) - Ivl::from(u_hi)).hi);
    if slip > 0.0 {
        let lip = row_lipschitz(&row, &net.u, net.p)?;
        worst = (Ivl::from(worst) + Ivl::from(lip) * Ivl::from(slip)).hi;
    }
    if same_parameter {
        let shift = psi_shift(&knots, &net.u, [nu0, nu1], [lo, hi], rev)?;
        if shift > 0.0 {
            let lip = row_lipschitz(&curve, &knots, cn.p)?;
            worst = (Ivl::from(worst) + Ivl::from(lip) * Ivl::from(shift)).hi;
        }
    }
    worst.is_finite().then_some(worst)
}

/// A degree-one trim on an end row of a net with its original knots.
/// `Nurbs::of` can group nearby knots. A row proof uses the stored basis, so that grouped
/// net cannot stand in for the surface even if their probe points nearly agree.
fn trim_on_exact_end_row(
    k: &Kernel,
    surface: &Surface,
    wn: &NurbsCurve,
    net: &Nurbs,
) -> Result<bool> {
    let [u0, v0, _, w0, u1, v1, _, w1] = wn.pw.as_slice() else {
        return Ok(false);
    };
    let at_end = |a: &f64, b: &f64, knots: &[f64]| {
        a == b && (knots.first() == Some(a) || knots.last() == Some(a))
    };
    let on_end =
        wn.p == 1 && *w0 == 1.0 && *w1 == 1.0 && (at_end(v0, v1, &net.v) || at_end(u0, u1, &net.u));
    if !on_end {
        return Ok(false);
    }
    // (an error making the stored spline is no reason to fail the bound: the pair goes on to
    // the existing bisection as on main, and only a cancellation passes up)
    let spline = match crate::surface::surface::exact_pieces::exact_nurbs_surface(k, surface) {
        Ok(spline) => spline,
        Err(e) if e.is_cancelled() => return Err(e),
        Err(_) => return Ok(false),
    };
    Ok(spline
        .as_deref()
        .and_then(|surface| surface.gw_nurb())
        .is_some_and(|stored| {
            stored.u_knots() == net.u.as_slice() && stored.v_knots() == net.v.as_slice()
        }))
}

/// An upper bound on the speed `|r'|` of the polynomial B-spline with the control points `row`
/// (every weight 1) of degree `p` over the knots `k`, whatever the knots' multiplicities, for
/// [`iso_row_gap_bound`]: `r'` is the B-spline of degree `p - 1` with the control points
/// `Q_i = p (D_(i+1) - D_i) / (k_(i+p+1) - k_(i+1))` (a span of zero length gives none), so
/// `|r'| <= max_i |Q_i|` (its basis is non-negative and sums to 1). `None` for a weight other
/// than 1, data not of that shape or a bound that is not finite.
fn spline_speed(row: &[(V3<Ivl>, f64)], k: &[f64], p: usize) -> Option<f64> {
    if p == 0 || k.len() != row.len().checked_add(p + 1)? {
        return None;
    }
    if row.iter().any(|&(_, w)| w.to_bits() != 1.0_f64.to_bits()) {
        return None;
    }
    let mut most = 0.0_f64;
    for (i, pair) in row.windows(2).enumerate() {
        let (Some(&(d0, _)), Some(&(d1, _))) = (pair.first(), pair.get(1)) else {
            return None;
        };
        let span = Ivl::from(*k.get(i + p + 1)?) - Ivl::from(*k.get(i + 1)?);
        if span.hi <= 0.0 {
            continue;
        }
        if !span.is_positive() {
            return None;
        }
        let q = Ivl::from(p as f64) * Ivl::from(norm_upper(minus(d1, d0))?) / span;
        most = most.max(q.hi);
    }
    most.is_finite().then_some(most)
}

/// How far the degree-1 trim from `u_a` to `u_b` over `[lo, hi]` (weights 1) stands off a
/// row of knots `row` at the row's own parameter, on a curve of knots `curve`, for
/// [`iso_row_gap_bound`] at equal parameters: a proved bound on `|u(s) - τ(s)|` over `[lo, hi]`,
/// with `τ(s) = s` where the two knot vectors are equal bit for bit, or `τ(s) = lo + hi - s` for
/// a trim running the row backwards (`rev`) where the curve's knots are the row's reflected,
/// `c_j = lo + hi - r_(m - j)`, each computed exactly. `0` where the trim's ends are `τ`'s,
/// bit for bit. `None` for knots that do not match, or a `u` that leaves `[lo, hi]`.
///
/// The trim's `u` is `((hi - s) u_a + (s - lo) u_b) / (hi - lo)` and `τ` is affine, so
/// `u(s) - τ(s)` is affine and largest in size at an end: the bound is the larger of the two
/// ends' offsets. The row at `τ(s)` is a B-spline in `s` on the curve's own knots (the row
/// reflected: its points reversed), of the curve's degree and number of points, so
/// `C(s) - S(u(s), v) = Σ R_i(s) (C_i - D_i) + (R(τ(s)) - R(u(s)))` with the basis `R_i >= 0`
/// summing to 1 where the weights agree (bit for bit, as the caller checks): at most
/// `max_i |C_i - D_i|` plus the row's speed times this bound, whatever the knots'
/// multiplicities. A loft's rails (cubic, C2 through its sections) are rows of their walls'
/// nets on the nets' own knots, no Bézier chain, and the trims a boolean drops onto them stand
/// about 1e-10 off: a joined circular pattern of a lofted pleat bisected every copy of such a
/// trim each union carries down to just under its tolerance (30 to 50 ms each, 4.5e-6 proved of
/// a gap under 1e-13).
fn row_parameter_shift(
    curve: &[f64],
    row: &[f64],
    [lo, hi]: [f64; 2],
    [u_a, u_b]: [f64; 2],
    rev: bool,
) -> Option<f64> {
    if curve.len() != row.len() || lo.partial_cmp(&hi) != Some(std::cmp::Ordering::Less) {
        return None;
    }
    let bits = |a: f64, b: f64| a.to_bits() == b.to_bits();
    let (u_lo, u_hi) = if rev { (u_b, u_a) } else { (u_a, u_b) };
    if !(lo <= u_lo && u_hi <= hi) {
        return None;
    }
    let matched = if rev {
        // `a + b` where it is exact (the rounding error of the sum, Knuth's two-sum, is zero)
        let exact_sum = |a: f64, b: f64| -> Option<f64> {
            let s = a + b;
            let bb = s - a;
            let err = (a - (s - bb)) + (b - bb);
            (s.is_finite() && err == 0.0).then_some(s)
        };
        let ends = exact_sum(lo, hi)?;
        curve
            .iter()
            .zip(row.iter().rev())
            .all(|(&c, &r)| exact_sum(ends, -r).is_some_and(|m| bits(m, c)))
    } else {
        curve.iter().zip(row).all(|(&c, &r)| bits(c, r))
    };
    if !matched {
        return None;
    }
    // (`τ(lo)` and `τ(hi)`: the row's ends, in the trim's direction)
    let (t_a, t_b) = if rev { (hi, lo) } else { (lo, hi) };
    if bits(u_a, t_a) && bits(u_b, t_b) {
        return Some(0.0);
    }
    let off = |a: f64, b: f64| (Ivl::from(a) - Ivl::from(b)).mag();
    let shift = off(u_a, t_a).max(off(u_b, t_b));
    shift.is_finite().then_some(shift)
}

/// An analytic bound for a degree-1 trim along a constant-`u` ruling of a net of degree 1
/// in `v` (`net.q == 1`, `net.nv == 2`, equal weights along `v`) paired with a degree-1 3D
/// curve (e.g. cylinder, cone, or linear extrusion seam/tangency edges). Because the two `v`
/// rows share weights `w(i, 0) == w(i, 1)`, the rational denominator `W(u)` is independent of
/// `v`, so `S(u_a, v)` is affine in `v`; both `C(s)` and `S(W(s))` are affine in `s` on
/// `[lo, hi]`, and by convexity of the Euclidean norm
/// `|C(s) - S(W(s))| <= max(|C(lo) - S(u_a, v(lo))|, |C(hi) - S(u_a, v(hi))|)`.
#[allow(clippy::float_cmp)] // exact bit equality of clamped knots, unit weights, constant u
fn iso_ruling_gap_bound(
    cn: &NurbsCurve,
    wn: &NurbsCurve,
    net: &Nurbs,
    [lo, hi]: [f64; 2],
) -> Option<f64> {
    if !(cn.p == 1 && cn.n == 2 && wn.p == 1 && wn.n == 2 && net.q == 1 && net.nv == 2) {
        return None;
    }
    if net.p == 0 || net.nu == 0 || net.u.len() != net.nu + net.p + 1 {
        return None;
    }
    if cn.pw.len() != 8 || wn.pw.len() != 8 || net.pw.len() != 4 * net.nu * 2 {
        return None;
    }
    let clamped_containing = |k: &[f64]| -> Option<[f64; 2]> {
        match k {
            [a, b, c, d] if *a == *b && *c == *d && *a <= lo && hi <= *d && *a < *d => {
                Some([*a, *d])
            }
            _ => None,
        }
    };
    let [c_lo, c_hi] = clamped_containing(&cn.u)?;
    let [w_lo, w_hi] = clamped_containing(&wn.u)?;
    let clamped_v = matches!(net.v.as_slice(), [a, b, c, d] if a == b && b < c && c == d);
    if !clamped_v {
        return None;
    }
    let (&nu0, &nu1, &nv0, &nv1) = (
        net.u.get(net.p)?,
        net.u.get(net.nu)?,
        net.v.first()?,
        net.v.last()?,
    );
    let raw = |pw: &[f64], i: usize| -> Option<[f64; 4]> {
        let s = pw.get(4 * i..4 * i + 4)?;
        Some([*s.first()?, *s.get(1)?, *s.get(2)?, *s.get(3)?])
    };
    let (c0_raw, c1_raw) = (raw(&cn.pw, 0)?, raw(&cn.pw, 1)?);
    let ([_, _, _, w_c0], [_, _, _, w_c1]) = (c0_raw, c1_raw);
    let ([u_a, v_a, _, w_a], [u_b, v_b, _, w_b]) = (raw(&wn.pw, 0)?, raw(&wn.pw, 1)?);
    if !(w_c0 == 1.0 && w_c1 == 1.0 && w_a == 1.0 && w_b == 1.0) {
        return None;
    }
    if !(u_a == u_b
        && nu0 <= u_a
        && u_a <= nu1
        && nv0 <= v_a
        && v_a <= nv1
        && nv0 <= v_b
        && v_b <= nv1)
    {
        return None;
    }
    // Equal weights along `v` guarantee `S(u_a, v)` is affine in `v`.
    let mut row0_pw = Vec::new();
    let _ = row0_pw.try_reserve(4 * net.nu);
    let mut row1_pw = Vec::new();
    let _ = row1_pw.try_reserve(4 * net.nu);
    for i in 0..net.nu {
        let p0 = net.pw.get(4 * (2 * i)..4 * (2 * i) + 4)?;
        let p1 = net.pw.get(4 * (2 * i + 1)..4 * (2 * i + 1) + 4)?;
        let (&w0, &w1) = (p0.get(3)?, p1.get(3)?);
        if !(w0.is_finite() && w0 > 0.0 && w0.to_bits() == w1.to_bits()) {
            return None;
        }
        row0_pw.extend_from_slice(p0);
        row1_pw.extend_from_slice(p1);
    }
    let row0 = NurbsCurve {
        p: net.p,
        n: net.nu,
        u: net.u.clone(),
        pw: row0_pw,
    };
    let row1 = NurbsCurve {
        p: net.p,
        n: net.nu,
        u: net.u.clone(),
        pw: row1_pw,
    };
    let at_u = Ivl::from(u_a);
    let s0 = *curve_derivs_over(&row0, at_u, 0, None).ok()?.first()?;
    let s1 = *curve_derivs_over(&row1, at_u, 0, None).ok()?.first()?;
    let dv = Ivl::from(nv1) - Ivl::from(nv0);
    if !dv.is_positive() {
        return None;
    }
    let frac = |s: f64, a: f64, b: f64| -> Option<Ivl> {
        if s == a {
            return Some(Ivl::from(0.0));
        }
        if s == b {
            return Some(Ivl::from(1.0));
        }
        let span = Ivl::from(b) - Ivl::from(a);
        if !span.is_positive() {
            return None;
        }
        let t = (Ivl::from(s) - Ivl::from(a)) / span;
        let t = Ivl::new(t.lo.max(0.0), t.hi.min(1.0));
        (!t.lo.is_nan() && !t.hi.is_nan() && t.lo <= t.hi).then_some(t)
    };
    let lerp_v3 = |p0: V3<Ivl>, p1: V3<Ivl>, t: Ivl| {
        let one_less = Ivl::from(1.0) - t;
        plus(scaled(p0, one_less), scaled(p1, t))
    };
    let lerp_ivl = |a: f64, b: f64, t: Ivl| {
        let one_less = Ivl::from(1.0) - t;
        one_less * Ivl::from(a) + t * Ivl::from(b)
    };
    let blend = |v: Ivl| -> Option<V3<Ivl>> {
        let b = (v - Ivl::from(nv0)) / dv;
        let b = Ivl::new(b.lo.max(0.0), b.hi.min(1.0));
        if b.lo.is_nan() || b.hi.is_nan() || b.lo > b.hi {
            return None;
        }
        Some(lerp_v3(s0, s1, b))
    };
    let (v_lo, v_hi) = if [w_lo, w_hi] == [lo, hi] {
        (Ivl::from(v_a), Ivl::from(v_b))
    } else {
        (
            lerp_ivl(v_a, v_b, frac(lo, w_lo, w_hi)?),
            lerp_ivl(v_a, v_b, frac(hi, w_lo, w_hi)?),
        )
    };
    let sa = blend(v_lo)?;
    let sb = blend(v_hi)?;
    let (c0_pt, c1_pt) = (point_of(c0_raw)?, point_of(c1_raw)?);
    let (ca, cb) = if [c_lo, c_hi] == [lo, hi] {
        (c0_pt, c1_pt)
    } else {
        (
            lerp_v3(c0_pt, c1_pt, frac(lo, c_lo, c_hi)?),
            lerp_v3(c0_pt, c1_pt, frac(hi, c_lo, c_hi)?),
        )
    };
    let d0 = norm_upper(minus(ca, sa))?;
    let d1 = norm_upper(minus(cb, sb))?;
    let worst = d0.max(d1);
    worst.is_finite().then_some(worst)
}

/// A curve's control points (enclosed) with their weights, and its knots.
type WeightedPiece = (Vec<(V3<Ivl>, f64)>, Vec<f64>);

/// Not upstream (#22034): the piece over `[lo, hi]` of the curve `cn` of degree 1 with two
/// control points of one positive weight (a line's data, whose domain may be far longer than
/// the edge's interval), as its two control points, enclosed, with that weight, and its knots
/// `[lo, lo, hi, hi]`. With equal weights the curve is affine in its parameter,
/// `C(t) = P_0 + (t - a) / (b - a) (P_1 - P_0)` over its domain `[a, b]`, so the piece is the
/// curve of degree 1 from `C(lo)` to `C(hi)` over `[lo, hi]`, at the same parameters. `None`
/// for any other curve, or `[lo, hi]` not within its domain.
fn line_piece(cn: &NurbsCurve, [lo, hi]: [f64; 2]) -> Option<WeightedPiece> {
    if !(cn.p == 1 && cn.n == 2 && cn.pw.len() == 8) {
        return None;
    }
    let (Some(&a), Some(&b)) = (cn.u.get(1), cn.u.get(2)) else {
        return None;
    };
    if !(a < b && a <= lo && lo < hi && hi <= b) {
        return None;
    }
    let at = |i: usize| -> Option<(V3<Ivl>, f64)> {
        let s = cn.pw.get(4 * i..4 * i + 4)?;
        let w = *s.get(3)?;
        Some((point_of([*s.first()?, *s.get(1)?, *s.get(2)?, w])?, w))
    };
    let ((p0, w0), (p1, w1)) = (at(0)?, at(1)?);
    if w0.to_bits() != w1.to_bits() {
        return None;
    }
    let span = Ivl::from(b) - Ivl::from(a);
    let on = |t: f64| {
        plus(
            p0,
            scaled(minus(p1, p0), (Ivl::from(t) - Ivl::from(a)) / span),
        )
    };
    Some((vec![(on(lo), w0), (on(hi), w0)], vec![lo, lo, hi, hi]))
}

/// The corner `P00`, the sides `E1 = P10 - P00`, `E2 = P01 - P00` and an upper bound on the
/// twist `|P11 - P10 - P01 + P00|` of a net of degree 1 by 1 with two by two control points of
/// one positive weight over clamped knots, enclosed; `None` for any other net.
fn bilinear_net(net: &Nurbs) -> Option<([V3<Ivl>; 3], f64)> {
    if !(net.p == 1 && net.q == 1 && net.nu == 2 && net.nv == 2 && net.pw.len() == 16) {
        return None;
    }
    let clamped = |k: &[f64]| matches!(k, [a, b, c, d] if a == b && b < c && c == d);
    if !(clamped(&net.u) && clamped(&net.v)) {
        return None;
    }
    // (the net's control points: u-major, `P_ij` at `(i nv + j) 4`)
    let corner = |i: usize| -> Option<(V3<Ivl>, f64)> {
        let s = net.pw.get(4 * i..4 * i + 4)?;
        let [x, y, z, w] = [*s.first()?, *s.get(1)?, *s.get(2)?, *s.get(3)?];
        Some((point_of([x, y, z, w])?, w))
    };
    let (p00, w00) = corner(0)?;
    let (p01, w01) = corner(1)?;
    let (p10, w10) = corner(2)?;
    let (p11, w11) = corner(3)?;
    if !(w00 == w01 && w00 == w10 && w00 == w11) {
        return None;
    }
    let twist = plus(minus(minus(p11, p10), p01), p00);
    Some(([p00, minus(p10, p00), minus(p01, p00)], norm_upper(twist)?))
}

/// Not upstream (#22930): the composed bound at equal parameters of a curve and a trim that are
/// chains of rational Bézier segments on a net of rational Bézier patches
/// ([`composed_gap_bound`], with its proof), polled on the kernel's cancel token, with the
/// surface past the net's end read as the bisection reads it ([`net_past_end_slack`]).
/// `Ok(None)` (the caller bisects) where it does not apply or does not enclose the gap.
///
/// # Errors
///
/// The kernel's cancelled status, polled on each span.
fn composed_trim_gap_bound(
    k: &Kernel,
    cn: &NurbsCurve,
    wn: &NurbsCurve,
    net: &Nurbs,
    range: [f64; 2],
) -> Result<Option<f64>> {
    Ok(composed_trim_gap_bound_with(k, cn, wn, net, range, None)?.map(|g| g.bound))
}

/// [`composed_trim_gap_bound`], with `refine` each piece's ratio cut down
/// and the largest gap the cuts show kept beside the bound ([`composed_gap_bound`]); `None` is [`composed_trim_gap_bound`] bit for bit.
///
/// # Errors
///
/// The kernel's cancelled status, polled on each span.
pub(crate) fn composed_trim_gap_bound_with(
    k: &Kernel,
    cn: &NurbsCurve,
    wn: &NurbsCurve,
    net: &Nurbs,
    range: [f64; 2],
    refine: Option<Refine>,
) -> Result<Option<ComposedGap>> {
    composed_gap_bound(
        k.cancel_token(),
        cn,
        wn,
        net,
        range,
        refine,
        net_past_end_slack,
    )
}

/// Not upstream (#24801): for [`composed_gap_bound`], how far the surface past the net's end,
/// over the parameter box `u` by `v`, can be from the surface at the clamped point: the end
/// span's polynomial run on (`S~`) against the clamped point `W^`, `sup |S~(W) - S(W^)|` from
/// the first partials of `S~` enclosed over the box, the slack the bisection adds for the same
/// box ([`NetSurface::partials`]). `None` where it is not enclosed (a weight running to zero
/// past the end: no bound).
fn net_past_end_slack(net: &Nurbs, u: Ivl, v: Ivl) -> Option<f64> {
    let surface = NetSurface {
        net: net.clone(),
        ends: EndContinuation::default(),
        offset: None,
        far_from_origin: is_far_from_origin(net),
        memo: Box::default(),
        def: None,
    };
    let w = V3 {
        x: u,
        y: v,
        z: Ivl::from(0.0),
    };
    let (_, slack) = surface.partials(&[w], 1, 0).ok()?;
    slack.is_finite().then_some(slack)
}

fn dot(a: V3<Ivl>, b: V3<Ivl>) -> Ivl {
    a.x * b.x + a.y * b.y + a.z * b.z
}

fn cross(a: V3<Ivl>, b: V3<Ivl>) -> V3<Ivl> {
    V3 {
        x: a.y * b.z - a.z * b.y,
        y: a.z * b.x - a.x * b.z,
        z: a.x * b.y - a.y * b.x,
    }
}

/// The bisection of [`curve_face_gap_bound_within`], counting in `pieces` the pieces it
/// bounds.
///
/// # Errors
///
/// Those of [`curve_face_gap_bound_within`].
fn bisected_face_gap_bound(
    k: &Kernel,
    brep: &crate::topology::Brep,
    face: crate::topology::FaceId,
    curve: &BSplineCurve,
    range: [f64; 2],
    floor: f64,
    [enough, over]: [f64; 2],
    pieces: &Cell<usize>,
) -> Result<Option<f64>> {
    let [lo, hi] = range;
    if !(lo.is_finite() && hi.is_finite() && lo < hi && floor.is_finite() && floor >= 0.0) {
        return Ok(None);
    }
    let rec = brep.face(face)?;
    let Some(surface) = rec.surface.as_ref() else {
        return Ok(None);
    };
    let surface = surface.clone_for_evaluation()?;
    bisected_surface_gap_bound(
        k,
        &surface,
        &rec.uv_domain,
        curve,
        range,
        floor,
        [enough, over],
        pieces,
        false,
        false,
        false,
    )
}

/// The bisection of [`bisected_face_gap_bound`] against `surface` (a copy for evaluation)
/// with its nearest points dropped in `domain`; with `exact_offset`, through
/// [`NetSurface::of_exact`] where [`NetSurface::of`] gives no net. With `stopped_unenclosed`, a
/// piece the depth or piece budget stops open with its bound past `over` (no end value past it)
/// gives `None`, not infinite ([`curve_surface_gap_bound_within`]). With `over_seams`, a piece
/// across the seam of a surface closed on itself is cut there
/// ([`curve_surface_gap_bound_over_seams`]).
///
/// # Errors
///
/// Those of [`curve_face_gap_bound_within`] but for the face lookup.
#[allow(clippy::too_many_arguments)]
fn bisected_surface_gap_bound(
    k: &Kernel,
    surface: &Surface,
    domain: &crate::geom::extent2d::Extent2d,
    curve: &BSplineCurve,
    range: [f64; 2],
    floor: f64,
    [enough, over]: [f64; 2],
    pieces: &Cell<usize>,
    exact_offset: bool,
    stopped_unenclosed: bool,
    over_seams: bool,
) -> Result<Option<f64>> {
    use crate::error::ignored;
    use crate::surface::surface::p4::NoObject;
    use crate::surface::surface::p5::DropPointOptions;

    let [lo, hi] = range;
    if !(lo.is_finite() && hi.is_finite() && lo < hi && floor.is_finite() && floor >= 0.0) {
        return Ok(None);
    }
    let Ok(cn) = NurbsCurve::of(curve) else {
        return Ok(None);
    };
    let (Some(&d0), Some(&d1)) = (cn.u.get(cn.p), cn.u.get(cn.n)) else {
        return Ok(None);
    };
    if !(d0 <= lo && hi <= d1) {
        return Ok(None);
    }
    let evaluated = Curve::from(curve.clone_exact());
    let point_at = |t: f64| -> Result<Option<crate::math::Vec3>> {
        Ok(ignored(evaluated.evaluate(k, t, 0, true, false))?.and_then(|d| d.into_iter().next()))
    };
    // (the nearest point of the curve's point at `t`, from `guess`; `None` where it is not found)
    let drop_at = |t: f64, guess: Option<Point2>| -> Result<Option<Point2>> {
        let Some(point) = point_at(t)? else {
            return Ok(None);
        };
        let opts = DropPointOptions {
            guess_uv: guess,
            ..DropPointOptions::default()
        };
        let drop = ignored(surface.drop_point::<NoObject>(k, point, domain, &opts))?;
        Ok(drop.filter(|d| d.success).map(|d| d.result_uv))
    };
    // (not upstream, tangency-labs/solidcraft#23213) a straight curve on a ruled net is bounded
    // by one piece between its ends' nearest points first, as the plane bound is taken first
    // ([`ruled_line_gap_bound`]): taken where it is within `enough`, else the bisection below
    // (only where the caller asks whether it is within a finite `enough`, as for the plane bound)
    if enough.is_finite() && line_on_ruled_net(k, surface, &cn, lo, hi)? {
        if let (Some(a), Some(b)) = (drop_at(lo, None)?, drop_at(hi, None)?) {
            if let Some(g) = ruled_line_gap_bound(k, surface, &cn, [lo, hi], [a, b])? {
                if g <= enough && g <= over {
                    pieces.set(pieces.get() + 1);
                    return Ok(Some(g));
                }
            }
        }
    }
    // The first pieces' ends: equally spaced, and every kink of the curve, so no first piece
    // has a corner inside it ([`certified_gap`]); their nearest points are followed from the
    // middle out to each end, each drop started from its neighbour's ([`correspondence`]).
    let mut cuts: Vec<f64> = (0..=FIRST_PIECES)
        .map(|j| {
            if j == FIRST_PIECES {
                hi
            } else {
                lo + (hi - lo) * (j as f64) / (FIRST_PIECES as f64)
            }
        })
        .collect();
    cuts.extend(kinks(&cn, lo, hi));
    cuts.sort_by(f64::total_cmp);
    cuts.dedup();
    let n = cuts.len();
    let mid = n / 2;
    let mut feet: Vec<Option<Point2>> = vec![None; n];
    let order = (mid..n)
        .map(|i| (i, (i > mid).then(|| i - 1)))
        .chain((0..mid).rev().map(|i| (i, Some(i + 1))));
    for (i, from) in order {
        let Some(&t) = cuts.get(i) else {
            return Ok(None);
        };
        let guess = from.and_then(|j| feet.get(j).copied().flatten());
        let Some(uv) = drop_at(t, guess)? else {
            return Ok(None);
        };
        if let Some(slot) = feet.get_mut(i) {
            *slot = Some(uv);
        }
    }
    let mut feet: Vec<Point2> = feet.into_iter().flatten().collect();
    // (tangency-labs/solidcraft#29124) an offset of a surface with an exact net is bounded
    // through that net, as [`point_face_gap_bound`] bounds a point against it
    let net = match NetSurface::of(k, surface, &feet)? {
        Some(net) => Some(net),
        None if exact_offset => match NetSurface::of_exact(k, surface, &feet)? {
            Some(net) => Some(net),
            // (#20432) an offset of a chamfer or a round evaluated by its definition
            None => NetSurface::of_definition_offset(k, surface, &feet)?,
        },
        None => None,
    };
    let Some(net) = net else {
        return Ok(None);
    };
    // over seams, a drop beside a seam is put on the side its point is on ([`beside_the_seam`])
    let closed = if over_seams {
        closed_ranges(k, surface, domain)?
    } else {
        Vec::new()
    };
    let foot_at = |t: f64, guess: Option<Point2>| -> Result<Option<Point2>> {
        let Some(uv) = drop_at(t, guess)? else {
            return Ok(None);
        };
        if closed.is_empty() {
            return Ok(Some(uv));
        }
        Ok(Some(match point_at(t)? {
            Some(point) => beside_the_seam(&net, domain, &closed, point, uv),
            None => uv,
        }))
    };
    if !closed.is_empty() {
        for (&t, uv) in cuts.iter().zip(&mut feet) {
            if let Some(point) = point_at(t)? {
                *uv = beside_the_seam(&net, domain, &closed, point, *uv);
            }
        }
    }
    // the first pieces with their ends' nearest points, over seams one across a seam cut there
    let mut starts: Vec<(f64, f64, [Point2; 2])> = Vec::new();
    for (ts, ws) in cuts.windows(2).zip(feet.windows(2)) {
        if let (&[a, b], &[wa, wb]) = (ts, ws) {
            let piece = (a, b, [wa, wb]);
            if over_seams {
                starts.extend(cut_at_the_seam(&closed, piece, &foot_at)?);
            } else {
                starts.push(piece);
            }
        }
    }
    // (the ends the pieces cut at a seam were given on it are in the box as well: the net of a
    // cone is off it most there, and that is part of the bound)
    let ends: Vec<Point2> = starts.iter().flat_map(|&(_, _, ends)| ends).collect();
    let feet_box = uv_window(&ends);
    // (the bound of the curve data `cn` against the net `net`, with the pieces closing at
    // `enough`; infinite past `over_limit`, paired with the UV box of all endpoints visited)
    let run = |cn: &NurbsCurve,
               net: &NetSurface,
               enough: f64,
               over_limit: f64,
               centre: bool|
     -> Result<Option<(f64, Option<UvBox>)>> {
        // (each piece with its ends' nearest points, its depth and its parent's slack, infinite
        // for a first piece)
        let mut stack: Vec<(f64, f64, [Point2; 2], u32, f64)> = Vec::new();
        let mut used_box: Option<UvBox> = feet_box;
        for &(a, b, [wa, wb]) in &starts {
            stack.push((a, b, [wa, wb], 0, f64::INFINITY));
            uv_box_add(&mut used_box, wa);
            uv_box_add(&mut used_box, wb);
        }
        stack.reverse();
        let mut worst = 0.0_f64;
        let mut made = stack.len();
        let mut seen = f64::NEG_INFINITY;
        // (the pieces on the stack worked out ahead beside each other, on copies of the net:
        // the same bounds, bit for bit, [`StackAhead`])
        let copies = NetCopies::new();
        let mut ahead = StackAhead::new(k);
        let piece_on = |net: &NetSurface, a: f64, b: f64, ends: [Point2; 2]| {
            surface_piece(cn, [a, b], net, ends, a, b, centre)
        };
        while let Some((a, b, ends, depth, parent)) = stack.pop() {
            k.check_cancelled(OP)?;
            let mid = 0.5 * (a + b);
            let last = depth >= surface_bisection_depth()
                || !(a < mid && mid < b)
                || made + 2 > MAX_PIECES;
            let mut slack = f64::INFINITY;
            pieces.set(pieces.get() + 1);
            match ahead.take(k, (a, b, ends), &stack, net, &copies, &piece_on) {
                Ok(Some(p)) => {
                    let bound = (Ivl::from(p.ends) + Ivl::from(p.with_slack)).hi;
                    seen = seen.max(p.ends);
                    if seen > over_limit {
                        return Ok(Some((f64::INFINITY, used_box)));
                    }
                    // (while the bound may still be at most `enough`, a piece above it is cut on)
                    let (relative, at_least) = if seen <= enough {
                        (0.0, 0.0)
                    } else {
                        (CLOSE_RELATIVE, floor)
                    };
                    let closed =
                        bound <= enough || bound <= seen || p.closes(parent, relative, at_least);
                    if last || closed {
                        if bound > over_limit {
                            // a piece the depth or piece budget stopped open, no end value
                            // past `over_limit`: its bound is loose, not the gap's; with
                            // `stopped_unenclosed` the gap is not enclosed rather than shown
                            // past `over`
                            if stopped_unenclosed && !closed {
                                return Ok(None);
                            }
                            return Ok(Some((f64::INFINITY, used_box)));
                        }
                        worst = worst.max(bound);
                        continue;
                    }
                    slack = p.slack;
                }
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                // a box past the net, on a knot line of too low a continuity: a smaller piece may
                // clear it; at the bottom the gap is not enclosed
                Ok(None) | Err(_) => {
                    if last {
                        return Ok(None);
                    }
                }
            }
            let [wa, wb] = ends;
            let straight = Point2::new(0.5 * (wa.x + wb.x), 0.5 * (wa.y + wb.y));
            let wm = foot_at(mid, Some(straight))?.unwrap_or(straight);
            let wm = on_the_side_of(&closed, wm, straight);
            uv_box_add(&mut used_box, wm);
            made += 2;
            stack.push((mid, b, [wm, wb], depth + 1, slack));
            stack.push((a, mid, [wa, wm], depth + 1, slack));
        }
        Ok(worst.is_finite().then_some((worst, used_box)))
    };
    // (#20373 review r4: the pieces bound the net's image; the net's own distance to the
    // surface ([`bisection_residual`]) is taken off `enough` and added to the bound, rounded
    // up, so a bound past the net's is not taken for the surface's. Limit a cone's residual to
    // the UV box the pieces actually visit, recomputed if intermediate drops widen it.)
    let Some(at_first) = bisection_residual(k, surface, &net, feet_box)? else {
        return Ok(None);
    };
    // (the largest residual a finite bound was given)
    let widest = Cell::new(at_first);
    let with_surface_residual = |b: f64, used_box: Option<UvBox>| -> Result<Option<f64>> {
        if b == f64::INFINITY {
            return Ok(Some(f64::INFINITY));
        }
        let res = if used_box == feet_box {
            at_first
        } else {
            let Some(r) = bisection_residual(k, surface, &net, used_box)? else {
                return Ok(None);
            };
            r
        };
        widest.set(widest.get().max(res));
        if res == 0.0 {
            return Ok(Some(if b > over || !b.is_finite() {
                f64::INFINITY
            } else {
                b
            }));
        }
        let bound = (Ivl::from(b) + Ivl::from(res)).hi;
        Ok(Some(if bound > over || !bound.is_finite() {
            f64::INFINITY
        } else {
            bound
        }))
    };
    let bounded = |to_surface: f64| -> Result<Option<f64>> {
        let net_enough = if to_surface > 0.0 {
            (Ivl::from(enough) - Ivl::from(to_surface)).lo
        } else {
            enough
        };
        let net_over = if to_surface > 0.0 {
            (Ivl::from(over) - Ivl::from(to_surface)).lo
        } else {
            over
        };
        // (#22467: when the caller only needs to prove the gap is within a finite `enough` and the
        // pair is far from the origin, try a centred pass capped at `target` first so exact
        // far-origin curves close without exhausting `MAX_PIECES` before `recentred_retry`. Any
        // curve whose true gap exceeds `enough` aborts on the endpoint check and falls through to
        // the uncentred pass, keeping exact raised tolerances bit-exact.)
        let target = net_enough.min(net_over);
        if net_enough.is_finite()
            && target > 0.0
            && (net.far_from_origin || curve_is_far_from_origin(&cn))
        {
            if let Some((b, used_box)) = run(&cn, &net, net_enough, target, true)? {
                if b.is_finite() && b <= target {
                    if let Some(bound) = with_surface_residual(b, used_box)? {
                        if bound.is_finite() && bound <= enough && bound <= over {
                            return Ok(Some(bound));
                        }
                    }
                }
            }
        }
        let first = match run(&cn, &net, net_enough, over, false)? {
            Some((b, used_box)) => with_surface_residual(b, used_box)?,
            None => None,
        };
        if first.is_some_and(|g| g <= enough) {
            return Ok(first);
        }
        recentred_retry(first, [enough, over], &cn, &net, |cn, net, moved_enough| {
            let moved_net_enough = if to_surface > 0.0 {
                (Ivl::from(moved_enough) - Ivl::from(to_surface)).lo
            } else {
                moved_enough
            };
            let Some((b, used_box)) = run(cn, net, moved_net_enough, over, false)? else {
                return Ok(None);
            };
            with_surface_residual(b, used_box)
        })
    };
    let mut to_surface = at_first;
    let mut bound = bounded(to_surface)?;
    if over_seams {
        // a piece whose curve only touches the seam between its ends takes the box to it, and the
        // residual there may carry a bound closed just under `enough` past it: the pieces are cut
        // again to close with that residual counted
        for _ in 0..RESIDUAL_ROUNDS {
            if bound.is_some_and(|g| g <= enough) || widest.get() <= to_surface {
                break;
            }
            to_surface = widest.get();
            bound = bounded(to_surface)?;
        }
    }
    Ok(bound)
}

/// How often [`bisected_surface_gap_bound`] cuts its pieces again at most, over seams, for a net's
/// distance from its surface found larger than counted.
const RESIDUAL_ROUNDS: usize = 3;

/// A parameter of a surface with its range.
type ParamRange = (crate::nurbs::b_spline_surface::SurfParamType, f64, f64);

/// The parameters `surface` is closed on itself in over `domain`.
///
/// # Errors
///
/// The kernel's unported and cancelled statuses.
fn closed_ranges(
    k: &Kernel,
    surface: &Surface,
    domain: &crate::geom::extent2d::Extent2d,
) -> Result<Vec<ParamRange>> {
    let mut closed = Vec::new();
    for range in param_ranges(domain) {
        if crate::error::ignored(surface.is_closed(k, domain, range.0, None, false))?
            .is_some_and(|(round, _)| round)
        {
            closed.push(range);
        }
    }
    Ok(closed)
}

/// The two parameters of a surface, each with its range over `domain`.
fn param_ranges(domain: &crate::geom::extent2d::Extent2d) -> [ParamRange; 2] {
    use crate::nurbs::b_spline_surface::SurfParamType;
    let (min, max) = (domain.min(), domain.max());
    [
        (SurfParamType::U, min.x, max.x),
        (SurfParamType::V, min.y, max.y),
    ]
}

/// `uv`'s parameter `param`.
fn param_of(param: crate::nurbs::b_spline_surface::SurfParamType, uv: Point2) -> f64 {
    if param == crate::nurbs::b_spline_surface::SurfParamType::U {
        uv.x
    } else {
        uv.y
    }
}

/// `uv` with its parameter `param` put `at`.
fn with_param(param: crate::nurbs::b_spline_surface::SurfParamType, uv: Point2, at: f64) -> Point2 {
    if param == crate::nurbs::b_spline_surface::SurfParamType::U {
        Point2::new(at, uv.y)
    } else {
        Point2::new(uv.x, at)
    }
}

/// The halvings [`cut_at_the_seam`] takes at most to close on a crossing: past the bits of a
/// double.
const SEAM_HALVINGS: usize = 64;

/// How near the ends of the closed parameter (a fraction of its range) a curve's nearest points
/// either side of a jump lie for the jump to be a crossing of the seam: a curve past the pole of a
/// sphere jumps elsewhere.
const SEAM_NEAR: f64 = 1.0e-6;

/// How near an end of a closed parameter (a fraction of its range) a nearest point is checked
/// against the seam's other side ([`beside_the_seam`]). A drop takes a point within its tolerance
/// (2e-5 mm) of the seam for one on it: this fraction of the way round a cylinder is longer than
/// that for any radius over 3e-4 mm.
const SEAM_BESIDE: f64 = 1.0e-2;

/// The steps [`beside_the_seam`] takes from the seam: a drop's tolerance away, each leaves about a
/// millionth of the error before it.
const SEAM_STEPS: usize = 3;

/// The nearest point `uv` of `point` on `net`, on the side of the seam that `point` is on. A drop
/// takes a point within its tolerance of the seam for one on it, at either end of the closed
/// parameter: the wrong end puts the nearest point on the seam, off by as much as `point` is past
/// it, which may be more than the bound asked for. So where `uv` lies beside a seam of the `closed`
/// parameters, the feet a few steps from the seam at either end give ([`step_from`]) are tried too,
/// and the nearest to `point` on the net is kept (`uv` itself unless one is nearer by more than
/// rounding). Any point of the net is a witness, so the bound holds whichever is taken.
fn beside_the_seam(
    net: &NetSurface<'_>,
    domain: &crate::geom::extent2d::Extent2d,
    closed: &[ParamRange],
    point: crate::math::Vec3,
    uv: Point2,
) -> Point2 {
    let rounding = crate::math::EFF_ZERO * (1.0 + point.x.abs() + point.y.abs() + point.z.abs());
    let mut best = uv;
    for &(param, lo, hi) in closed {
        let at = param_of(param, best);
        if (at - lo).min(hi - at) > SEAM_BESIDE * (hi - lo) {
            continue;
        }
        let Some(mut gap) = net.point(best).map(|p| p.distance(point)) else {
            continue;
        };
        let from = best;
        for end in [lo, hi] {
            let mut foot = with_param(param, from, end);
            for _ in 0..SEAM_STEPS {
                let Some(to) = step_from(net, domain, foot, point) else {
                    break;
                };
                foot = to;
            }
            let Some(g) = net.point(foot).map(|p| p.distance(point)) else {
                continue;
            };
            if g + rounding < gap {
                (best, gap) = (foot, g);
            }
        }
    }
    best
}

/// One Gauss-Newton step from `from` toward the nearest point of `point` on `net`, its tangents
/// taken as chords a millionth of `domain` long, into it, and stopped at `domain`'s sides. `None`
/// where they span no plane (a pole).
fn step_from(
    net: &NetSurface<'_>,
    domain: &crate::geom::extent2d::Extent2d,
    from: Point2,
    point: crate::math::Vec3,
) -> Option<Point2> {
    let start = net.point(from)?;
    // (a chord's length in the parameter, into the domain)
    let into = |at: f64, lo: f64, hi: f64| {
        let h = SEAM_NEAR * (hi - lo);
        if at - lo < hi - at {
            h
        } else {
            -h
        }
    };
    let (min, max) = (domain.min(), domain.max());
    let (hu, hv) = (into(from.x, min.x, max.x), into(from.y, min.y, max.y));
    let du = net.point(Point2::new(from.x + hu, from.y))? - start;
    let dv = net.point(Point2::new(from.x, from.y + hv))? - start;
    let off = point - start;
    let (uu, uv, vv) = (du.dot(du), du.dot(dv), dv.dot(dv));
    let (ou, ov) = (off.dot(du), off.dot(dv));
    let det = uu * vv - uv * uv;
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
    if !(det > 0.0) {
        return None;
    }
    let u = from.x + hu * ((ou * vv - ov * uv) / det);
    let v = from.y + hv * ((ov * uu - ou * uv) / det);
    Some(Point2::new(
        u.max(min.x).min(max.x),
        v.max(min.y).min(max.y),
    ))
}

/// The piece `[a, b]` of a curve with its ends' nearest points `wa` and `wb` on `surface`, in two
/// where it crosses the seam of the surface in one of its `closed` parameters (its ends more than
/// half the range apart): each with the seam at its own end of the parameter; one part alone
/// where an end lies on the seam itself, read at its other side. `foot_at` gives the
/// curve's nearest point at a parameter, from a guess, on the side of the seam it is on
/// ([`beside_the_seam`]). Any correspondence inside the domain is a
/// witness, so the bound over the parts holds whatever is cut. A piece that crosses none is given
/// back whole.
///
/// # Errors
///
/// The kernel's unported and cancelled statuses.
fn cut_at_the_seam(
    closed: &[ParamRange],
    piece: (f64, f64, [Point2; 2]),
    foot_at: &dyn Fn(f64, Option<Point2>) -> Result<Option<Point2>>,
) -> Result<Vec<(f64, f64, [Point2; 2])>> {
    let (a, b, [wa, wb]) = piece;
    for &(param, lo, hi) in closed {
        let half = 0.5 * (hi - lo);
        let across = |p: Point2, q: Point2| (param_of(param, p) - param_of(param, q)).abs() > half;
        if !across(wa, wb) {
            continue;
        }
        let (mut before, mut after) = ((a, wa), (b, wb));
        for _ in 0..SEAM_HALVINGS {
            let mid = 0.5 * (before.0 + after.0);
            if !(before.0 < mid && mid < after.0) {
                break;
            }
            // (from no guess: beside the seam a point has a foot on either side of it, and a drop
            // from a guess takes the one nearest the guess, not the point)
            let Some(w) = foot_at(mid, None)? else {
                return Ok(vec![piece]);
            };
            if across(w, before.1) {
                after = (mid, w);
            } else {
                before = (mid, w);
            }
        }
        // the end of the parameter each side is at
        let end = |w: Point2| {
            let at = param_of(param, w);
            let end = if at - lo < hi - at { lo } else { hi };
            ((at - end).abs() <= SEAM_NEAR * (hi - lo)).then_some(end)
        };
        let (Some(ends_at), Some(starts_at)) = (end(before.1), end(after.1)) else {
            continue;
        };
        let t = if before.0 > a { after.0 } else { a };
        let mut parts = Vec::new();
        if t > a {
            parts.push((a, t, [wa, with_param(param, before.1, ends_at)]));
        }
        if t < b {
            parts.push((t, b, [with_param(param, after.1, starts_at), wb]));
        }
        return Ok(parts);
    }
    Ok(vec![piece])
}

/// The nearest point `w` kept on the side of the seam of the `closed` parameters that `beside` is
/// on: across the seam from it (more than half the parameter's range away), it is put on the seam at
/// `beside`'s end, as [`on_one_side_of_the_seam`] puts a sample.
fn on_the_side_of(closed: &[ParamRange], w: Point2, beside: Point2) -> Point2 {
    let mut w = w;
    for &(param, lo, hi) in closed {
        let near = param_of(param, beside);
        if (param_of(param, w) - near).abs() > 0.5 * (hi - lo) {
            w = with_param(param, w, if near - lo < hi - near { lo } else { hi });
        }
    }
    w
}

/// Not upstream (tangency-labs/solidcraft#23213): whether `cn` over `[lo, hi]` is one
/// polynomial span (no knot inside the range) and straight there ([`straight_over`]: a line,
/// of whatever degree its B-spline has) and `surface`'s net is of
/// degree 1 in `u` or in `v`: a ruled net, each of whose iso lines in that direction is a
/// straight segment (a plane's, a cylinder's or a cone's rulings, an extrusion's). There
/// [`bisected_surface_gap_bound`] first takes the one piece between the curve's ends
/// ([`ruled_line_gap_bound`]). Only whether that is tried depends on it, never the bound's
/// soundness: `dist(C, S) <= |C - S(W)|` for any `W`.
///
/// For a line lying along a ruling, its ends' nearest points `(u, v0)` and `(u, v1)` are on
/// that ruling and the straight map between them runs along it: `S(W)` is then the ruling
/// itself (the net's points along a degree-1 direction are affine in its parameter where the
/// two rows' weights agree), `g = C - S(W)` is linear where the line's parameter is (its
/// control points evenly spaced, as a line's B-spline has them), its second derivative
/// vanishes up to rounding, and the one piece is bounded by its ends. The bisection's start
/// (thirty-two pieces, each end's nearest point dropped) costs thirty-three drops and as many
/// piece bounds on an edge whose bound already holds from its two ends.
///
/// # Errors
///
/// The kernel's unported and cancelled statuses.
fn line_on_ruled_net(
    k: &Kernel,
    surface: &Surface,
    cn: &NurbsCurve,
    lo: f64,
    hi: f64,
) -> Result<bool> {
    // (one polynomial span only: no knot strictly inside the range, of any multiplicity, since
    // across one the curve's derivatives may jump, which the one piece's second-order term does
    // not see; such a curve is bisected as before)
    if cn.u.iter().any(|&x| lo < x && x < hi) || !straight_over(cn, lo, hi) {
        return Ok(false);
    }
    Ok(NetSurface::of(k, surface, &[])?.is_some_and(|s| s.net.p == 1 || s.net.q == 1))
}

/// Not upstream (tangency-labs/solidcraft#23213): the bound of the one piece `range` of the
/// curve data `cn` against `surface`'s net, matched to it by the straight map between the
/// nearest points `feet` of its ends ([`surface_piece`]: the larger end value plus the
/// second-order term), with the net's own distance to the surface added
/// ([`bisection_residual`]), rounded up: the bisection's bound of that piece, so proved as it
/// is. For a straight curve along a ruling of a ruled net ([`line_on_ruled_net`]) the second
/// term vanishes up to rounding and the bound is the ends'. `None` where the net or a piece
/// enclosure is not had.
///
/// # Errors
///
/// The kernel's unported and cancelled statuses.
fn ruled_line_gap_bound(
    k: &Kernel,
    surface: &Surface,
    cn: &NurbsCurve,
    range: [f64; 2],
    feet: [Point2; 2],
) -> Result<Option<f64>> {
    let [lo, hi] = range;
    let Some(net) = NetSurface::of(k, surface, &feet)? else {
        return Ok(None);
    };
    let piece = match surface_piece(cn, range, &net, feet, lo, hi, true) {
        Ok(Some(p)) => p,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Ok(None) | Err(_) => return Ok(None),
    };
    let Some(to_surface) = bisection_residual(k, surface, &net, uv_window(&feet))? else {
        return Ok(None);
    };
    let bound = (Ivl::from(piece.ends) + Ivl::from(piece.with_slack) + Ivl::from(to_surface)).hi;
    Ok(bound.is_finite().then_some(bound))
}

/// 2D UV axis-aligned window `[[u_min, u_max], [v_min, v_max]]`.
type UvBox = [[f64; 2]; 2];

/// UV bounding box of `pts` (`None` if empty or no coordinates are finite).
fn uv_window(pts: &[Point2]) -> Option<UvBox> {
    let mut window = None;
    for &pt in pts {
        uv_box_add(&mut window, pt);
    }
    window
}

/// Widens the 2D UV bounding box `window` to include finite `pt`.
fn uv_box_add(window: &mut Option<UvBox>, pt: Point2) {
    if !(pt.x.is_finite() && pt.y.is_finite()) {
        return;
    }
    *window = Some(match *window {
        Some([[u0, u1], [v0, v1]]) => [[u0.min(pt.x), u1.max(pt.x)], [v0.min(pt.y), v1.max(pt.y)]],
        None => [[pt.x, pt.x], [pt.y, pt.y]],
    });
}

/// Not upstream (tangency-labs/solidcraft#23213): whether the control points of `cn` whose
/// basis functions may not vanish in `[lo, hi]` have one weight and lie on the line through
/// the first and the last of them, each within `1e-9` of that segment's length (the relative
/// scale [`NetSurface::of`] probes to): the curve is then that line there. A choice of the
/// bisection's first pieces only ([`line_on_ruled_net`]), so a rounding either way costs time,
/// never the bound.
fn straight_over(cn: &NurbsCurve, lo: f64, hi: f64) -> bool {
    let mut points: Vec<[f64; 4]> = Vec::new();
    for i in 0..cn.n {
        let (Some(&a), Some(&b)) = (cn.u.get(i), cn.u.get(i + cn.p + 1)) else {
            return false;
        };
        if !(a <= hi && b >= lo) {
            continue;
        }
        let Some(s) = cn.pw.get(4 * i..4 * i + 4) else {
            return false;
        };
        let (Some(&x), Some(&y), Some(&z), Some(&w)) = (s.first(), s.get(1), s.get(2), s.get(3))
        else {
            return false;
        };
        points.push([x, y, z, w]);
    }
    let (Some(&first), Some(&last)) = (points.first(), points.last()) else {
        return false;
    };
    let w = first[3];
    if !(w.is_finite() && w > 0.0) || points.iter().any(|q| q[3] != w) {
        return false;
    }
    let at = |q: [f64; 4]| crate::math::Vec3::new(q[0] / w, q[1] / w, q[2] / w);
    let (a, b) = (at(first), at(last));
    let along = b - a;
    let length = along.length();
    if !(length.is_finite() && length > 0.0) {
        return false;
    }
    points
        .iter()
        .all(|&q| (at(q) - a).cross(along).length() <= 1e-9 * length * length)
}

/// The correspondence `W` of `curve` over `[lo, hi]` on `surface` (module docs): a cubic
/// B-spline of parameters `(u, v, 0)` on the curve's own parameter, through the nearest points
/// in `domain` of [`CORRESPONDENCE_POINTS`] equally spaced points of the curve
/// ([`correspondence_samples`]), with the surface's net. `None` where a nearest point is not
/// found or the surface has no net whose parameters are the surface's ([`NetSurface::of`]).
///
/// # Errors
///
/// The kernel's unported and cancelled statuses; those of the curve's evaluation.
pub(crate) fn correspondence(
    k: &Kernel,
    surface: &Surface,
    domain: &crate::geom::extent2d::Extent2d,
    curve: &BSplineCurve,
    range: [f64; 2],
) -> Result<Option<(NetSurface<'static>, BSplineCurve)>> {
    let Some((params, uvs)) = correspondence_samples(k, surface, domain, curve, range)? else {
        return Ok(None);
    };
    let Some(net) = NetSurface::of(k, surface, &uvs)? else {
        return Ok(None);
    };
    Ok(interpolated_correspondence(&params, &uvs).map(|w| (net, w)))
}

/// The cubic B-spline of parameters `(u, v, 0)` through `uvs` at the curve parameters
/// `params` (a correspondence, [`correspondence`]); `None` where the interpolation fails.
fn interpolated_correspondence(params: &[f64], uvs: &[Point2]) -> Option<BSplineCurve> {
    use crate::nurbs::crv_fit::p1::ParamMethod;
    let flat: Vec<crate::math::Vec3> = uvs
        .iter()
        .map(|uv| crate::math::Vec3::new(uv.x, uv.y, 0.0))
        .collect();
    BSplineCurve::interpolate_points(
        &flat,
        Some(params),
        3,
        None,
        None,
        false,
        ParamMethod::ChordLength,
    )
    .ok()
}

/// The [`CORRESPONDENCE_POINTS`] equally spaced parameters of `[lo, hi]`.
fn correspondence_params([lo, hi]: [f64; 2]) -> Vec<f64> {
    (0..CORRESPONDENCE_POINTS)
        .map(|i| {
            if i + 1 == CORRESPONDENCE_POINTS {
                hi
            } else {
                lo + (hi - lo) * (i as f64) / ((CORRESPONDENCE_POINTS - 1) as f64)
            }
        })
        .collect()
}

/// The [`CORRESPONDENCE_POINTS`] equally spaced parameters of `curve` over `[lo, hi]` and the
/// parameters in `domain` of their nearest points on `surface`; `None` where a nearest point is
/// not found.
///
/// # Errors
///
/// The kernel's unported and cancelled statuses; those of the curve's evaluation.
fn correspondence_samples(
    k: &Kernel,
    surface: &Surface,
    domain: &crate::geom::extent2d::Extent2d,
    curve: &BSplineCurve,
    [lo, hi]: [f64; 2],
) -> Result<Option<(Vec<f64>, Vec<Point2>)>> {
    use crate::curve::curve::Curve;
    use crate::error::ignored;
    use crate::surface::surface::p4::NoObject;
    use crate::surface::surface::p5::DropPointOptions;

    let evaluated = Curve::from(curve.clone_exact());
    let params = correspondence_params([lo, hi]);
    // The nearest points are followed from the middle of the curve out to each end, each drop
    // started from its neighbour's: an end on a side of the net collapsed to one point (the apex
    // of a loft between curves that meet there) has every parameter of that side for its nearest
    // point, and a drop with nothing to start from takes any of them, so `W` would jump there
    // and run past the net. Continued from its neighbour it mostly takes the neighbour's, though
    // not always: the drop at such an end can still leave the neighbour's parameter.
    // [`curve_face_gap_bound`] then also bounds over the end slid back to it ([`slid_ends`]);
    // `seam_bound`, the other user of [`correspondence`], takes the samples as dropped. The
    // bound holds for any `W`, only whether the bisection closes depends on this.
    let n = params.len();
    let mid = n / 2;
    let order: Vec<(usize, Option<usize>)> = (mid..n)
        .map(|i| (i, (i > mid).then(|| i - 1)))
        .chain((0..mid).rev().map(|i| (i, Some(i + 1))))
        .collect();
    let mut found: Vec<Option<Point2>> = vec![None; n];
    for (i, from) in order {
        let Some(&t) = params.get(i) else {
            return Ok(None);
        };
        let guess = from.and_then(|j| found.get(j).copied().flatten());
        let Some(point) =
            ignored(evaluated.evaluate(k, t, 0, true, false))?.and_then(|d| d.into_iter().next())
        else {
            return Ok(None);
        };
        let opts = DropPointOptions {
            guess_uv: guess,
            ..DropPointOptions::default()
        };
        let Some(drop) = ignored(surface.drop_point::<NoObject>(k, point, domain, &opts))? else {
            return Ok(None);
        };
        if !drop.success {
            return Ok(None);
        }
        if let Some(slot) = found.get_mut(i) {
            *slot = Some(drop.result_uv);
        }
    }
    let uvs: Vec<Point2> = found.into_iter().flatten().collect();
    Ok(Some((params, uvs)))
}

/// Puts the correspondence samples `uvs` of a curve piece on one side of the seam of a closed
/// `surface`. The two ends of a closed parameter are one curve of the surface, so the points of
/// a piece that runs a hair past the seam drop at the other end of the parameter from the rest
/// (and one at the seam may drop at either); a cubic through neighbours read at opposite ends
/// runs across the whole parameter between them.
///
/// Followed out both ways from the sample farthest from the seam (the one whose side is surest),
/// a sample more than half the parameter's range from its neighbour is across the seam from it,
/// and is moved to the end of the range its neighbour is nearer: the seam itself, on the
/// neighbour's side. (Neighbouring samples on the same side are never that far apart: a piece
/// round the whole face steps by 1/256 of it.) Any correspondence inside the domain is a
/// witness, so the bound over the moved samples holds whatever was moved.
///
/// # Errors
///
/// The kernel's unported and cancelled statuses.
fn on_one_side_of_the_seam(
    k: &Kernel,
    surface: &Surface,
    domain: &crate::geom::extent2d::Extent2d,
    uvs: &mut [Point2],
) -> Result<()> {
    use crate::nurbs::b_spline_surface::SurfParamType;
    let (min, max) = (domain.min(), domain.max());
    for (param, lo, hi) in [
        (SurfParamType::U, min.x, max.x),
        (SurfParamType::V, min.y, max.y),
    ] {
        let along = |uv: &Point2| {
            if param == SurfParamType::U {
                uv.x
            } else {
                uv.y
            }
        };
        let half = 0.5 * (hi - lo);
        let jumps = |w: &[Point2]| matches!(w, [a, b] if (along(a) - along(b)).abs() > half);
        if !uvs.windows(2).any(jumps)
            || !crate::error::ignored(surface.is_closed(k, domain, param, None, false))?
                .is_some_and(|(closed, _)| closed)
        {
            continue;
        }
        let from_seam = |uv: &Point2| (along(uv) - lo).min(hi - along(uv));
        let surest = uvs
            .iter()
            .enumerate()
            .max_by(|a, b| from_seam(a.1).total_cmp(&from_seam(b.1)))
            .map_or(0, |(i, _)| i);
        let follow = |uvs: &mut dyn Iterator<Item = &mut Point2>| {
            let mut last: Option<f64> = None;
            for uv in uvs {
                let mut at = along(uv);
                if let Some(l) = last.filter(|l| (at - l).abs() > half) {
                    at = if l - lo < hi - l { lo } else { hi };
                    if param == SurfParamType::U {
                        uv.x = at;
                    } else {
                        uv.y = at;
                    }
                }
                last = Some(at);
            }
        };
        follow(&mut uvs.iter_mut().skip(surest));
        follow(&mut uvs.iter_mut().take(surest + 1).rev());
    }
    Ok(())
}

/// The correspondence samples `uvs` with each end slid back to its neighbour's parameter where
/// the surface moves by at most `floor` between the end's own parameters and the slid ones;
/// `None` where no end slides. An end on a side of the net collapsed to one point (the apex of
/// a loft between curves that meet there) has every parameter of that side for its nearest
/// point. A drop there can take another one than its neighbour's, and the cubic through the
/// samples then swings across the net between the last two: a line lying on its surface to
/// 1e-12, a side of a Boundary Surface triangle 6000 wide whose other side is collapsed, was
/// bounded at 11.6. The end slid keeps one of its own parameters and takes its neighbour's
/// other one. Any correspondence inside the net's box is a witness, so a bound over the slid
/// samples holds as well, and the caller keeps the smaller of the two; `floor` (the caller's
/// scale) only picks the ends worth that second bound: those where the surface stays put, as
/// on a collapsed side. ([`NetSurface::collapsed_sides`] names only a side whose control
/// points are one point exactly; a fitted net, a Gordon surface's sum of three, need not be.)
/// An end the surface cannot be evaluated at does not slide.
///
/// # Errors
///
/// The kernel's unported and cancelled statuses.
fn slid_ends(
    k: &Kernel,
    surface: &Surface,
    uvs: &[Point2],
    floor: f64,
) -> Result<Option<Vec<Point2>>> {
    use crate::error::ignored;
    let n = uvs.len();
    if n < 2 {
        return Ok(None);
    }
    let mut slid = uvs.to_vec();
    let mut any = false;
    for (end, next) in [(0, 1), (n - 1, n - 2)] {
        let (Some(&r), Some(&g)) = (uvs.get(end), uvs.get(next)) else {
            return Ok(None);
        };
        let Some(at) = ignored(surface.evaluate_point(k, r))? else {
            continue;
        };
        // along v at the end's own u (a side at constant u), else along u at its own v
        for c in [Point2::new(r.x, g.y), Point2::new(g.x, r.y)] {
            if c == r {
                continue;
            }
            let Some(p) = ignored(surface.evaluate_point(k, c))? else {
                continue;
            };
            if (p - at).length() <= floor {
                if let Some(slot) = slid.get_mut(end) {
                    *slot = c;
                }
                any = true;
                break;
            }
        }
    }
    Ok(any.then_some(slid))
}

// ---- a curve piece against a point, a surface or a curve ------------------------------------

/// What [`curve_piece_gap_bound`] bounds a curve piece's distance to: a point, a surface
/// with the parameters of its points that correspond to the piece's two ends, or a curve
/// with the parameters of those points.
#[derive(Clone, Copy, Debug)]
pub(crate) enum PieceTarget<'a> {
    /// A fixed point.
    Point(crate::math::Point3),
    /// A surface and its parameters at the points matching the piece's first and last end.
    Surface(&'a Surface, [Point2; 2]),
    /// A curve and its parameters at the points matching the piece's first and last end.
    Curve(&'a Curve, [f64; 2]),
}

/// The NURBS data a curve evaluates over `[lo, hi]`, with the error bound of its points
/// against the curve's own: the B-spline a B-spline, ellipse, circle, hyperbola or parabola
/// evaluates (no error: it is that B-spline), and for a line the segment between its two
/// computed end points, within the bound of [`Line::segment_gap_over`] of the line at equal
/// parameters. `None` for other kinds, a NURB that is not
/// well formed, and a range outside the curve's domain.
fn piece_nurbs(curve: &Curve, [lo, hi]: [f64; 2]) -> Option<(NurbsCurve, f64)> {
    use crate::curve::curve::p2::CurveKind;
    let (cn, err) = match curve.kind() {
        CurveKind::Line(l) => {
            let ([p0, p1], err) =
                l.segment_gap_over(&crate::geom::extent1d::Extent1d::from_min_max(lo, hi))?;
            (
                NurbsCurve {
                    p: 1,
                    n: 2,
                    u: vec![lo, lo, hi, hi],
                    pw: vec![p0.x, p0.y, p0.z, 1.0, p1.x, p1.y, p1.z, 1.0],
                },
                err,
            )
        }
        CurveKind::BSpline(_)
        | CurveKind::Ellipse(_)
        | CurveKind::Hyperbola(_)
        | CurveKind::Parabola(_) => (NurbsCurve::of(curve.b_spline_base()?).ok()?, 0.0),
        _ => return None,
    };
    let (d0, d1) = (*cn.u.get(cn.p)?, *cn.u.get(cn.n)?);
    (lo.is_finite() && hi.is_finite() && d0 <= lo && lo <= hi && hi <= d1 && err.is_finite())
        .then_some((cn, err))
}

/// The distinct knots of `cn` strictly inside `(lo, hi)`, in order.
fn interior_knots(cn: &NurbsCurve, lo: f64, hi: f64) -> Vec<f64> {
    let mut out: Vec<f64> = cn.u.iter().copied().filter(|&u| lo < u && u < hi).collect();
    out.dedup();
    out
}

/// The target of one piece, prepared: its NURBS data, the parameter map from the piece's
/// curve parameter and the error bound of its points.
enum Prepared {
    Point(V3<Ivl>),
    Surface(NetSurface<'static>, [Point2; 2]),
    Curve(NurbsCurve, [f64; 2]),
}

/// `w(t)` of the straight map from `[lo, hi]` onto `[w0, w1]`, enclosed for every `t` in `t`.
fn along(t: Ivl, [lo, hi]: [f64; 2], [w0, w1]: [f64; 2]) -> Ivl {
    let slope = (Ivl::from(w1) - Ivl::from(w0)) / (Ivl::from(hi) - Ivl::from(lo));
    Ivl::from(w0) + (t - Ivl::from(lo)) * slope
}

/// [`along`]'s slope, enclosed.
fn slope([lo, hi]: [f64; 2], [w0, w1]: [f64; 2]) -> Ivl {
    (Ivl::from(w1) - Ivl::from(w0)) / (Ivl::from(hi) - Ivl::from(lo))
}

/// `x` cut to `[a, b]` (both ends of `x` past it become its ends): the map's exact values lie
/// between its exact ends, which lie in `[a, b]`, so cutting the enclosure keeps them.
fn clamp_ivl(x: Ivl, a: f64, b: f64) -> Ivl {
    let (lo, hi) = (a.min(b), a.max(b));
    Ivl::new(x.lo.max(lo).min(hi), x.hi.min(hi).max(lo))
}

/// The bound of one piece `[a, b]` of the curve against the surface `s`, matched to it by the
/// straight map from `range` onto `[w0, w1]` ([`target_piece`]'s surface target): the larger
/// end value plus `h^2 / 8 sup |g''|` with the surface's slack past its net, or the Lipschitz
/// form `h sup |g'|` where the box crosses a knot line the surface is only C^0 across. `None`
/// when some enclosure is not finite.
fn surface_piece(
    cn: &NurbsCurve,
    range: [f64; 2],
    s: &NetSurface,
    [w0, w1]: [Point2; 2],
    a: f64,
    b: f64,
    centre: bool,
) -> Result<Option<PieceBound>> {
    let mut ends = 0.0_f64;
    for t in [a, b] {
        let at = Ivl::from(t);
        let Some(c0) = curve_derivs_over(cn, at, 0, None)?.first().copied() else {
            return Ok(None);
        };
        let w = V3 {
            x: clamp_ivl(along(at, range, [w0.x, w1.x]), w0.x, w1.x),
            y: clamp_ivl(along(at, range, [w0.y, w1.y]), w0.y, w1.y),
            z: Ivl::from(0.0),
        };
        let q = s.partials(&[w], 0, 0)?.0.at(0, 0);
        let Some(g) = norm_upper(minus(c0, q)) else {
            return Ok(None);
        };
        ends = ends.max(g);
    }
    let span = Ivl::new(a, b);
    let h = Ivl::from(b) - Ivl::from(a);
    let cd = if centre {
        curve_derivs_for_gap(cn, span, 2)?
    } else {
        curve_derivs_over(cn, span, 2, None)?
    };
    let (Some(c1), Some(c2)) = (cd.get(1).copied(), cd.get(2).copied()) else {
        return Ok(None);
    };
    let (u1, v1) = (slope(range, [w0.x, w1.x]), slope(range, [w0.y, w1.y]));
    let w = V3 {
        x: clamp_ivl(along(span, range, [w0.x, w1.x]), w0.x, w1.x),
        y: clamp_ivl(along(span, range, [w0.y, w1.y]), w0.y, w1.y),
        z: Ivl::from(0.0),
    };
    let surf_centre = centre && s.far_from_origin;
    // (S o w)'' = S_uu u'^2 + 2 S_uv u'v' + S_vv v'^2 where the surface is C^1
    // across every knot line the box crosses; else g is Lipschitz, with the
    // one-sided first partials hulled
    let term = match s.partials_with(&[w], 2, 1, surf_centre) {
        Ok((p, slack)) => {
            let mut swpp = scaled(p.at(2, 0), u1 * u1);
            swpp = plus(swpp, scaled(p.at(1, 1), Ivl::from(2.0) * u1 * v1));
            swpp = plus(swpp, scaled(p.at(0, 2), v1 * v1));
            let Some(m) = norm_upper(minus(c2, swpp)) else {
                return Ok(None);
            };
            (h * h * Ivl::from(m) * Ivl::from(0.125), slack)
        }
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => {
            let (p, slack) = s.partials_with(&[w], 1, 0, surf_centre)?;
            let sw = plus(scaled(p.at(1, 0), u1), scaled(p.at(0, 1), v1));
            let Some(m) = norm_upper(minus(c1, sw)) else {
                return Ok(None);
            };
            (h * Ivl::from(m), slack)
        }
    };
    Ok(PieceBound::with(ends, term.0, term.1))
}

/// The bound of one piece `[a, b]` of the curve against the target (a surface's with its slack
/// past its net, as [`second_term`]), `None` when some enclosure is not finite (module docs; the same chord bound as [`piece`] with the straight map in place of the
/// correspondence `W`). A target curve whose
/// knot lies inside the piece's image, or a surface only C^0 across a knot line the box
/// crosses, is bounded by the Lipschitz form, `h sup |g'|`.
fn target_piece(
    cn: &NurbsCurve,
    range: [f64; 2],
    target: &Prepared,
    a: f64,
    b: f64,
) -> Result<Option<PieceBound>> {
    if let Prepared::Surface(s, w) = target {
        return surface_piece(cn, range, s, *w, a, b, true);
    }
    let mut ends = 0.0_f64;
    for t in [a, b] {
        let at = Ivl::from(t);
        let Some(c0) = curve_derivs_over(cn, at, 0, None)?.first().copied() else {
            return Ok(None);
        };
        let q = match target {
            Prepared::Point(p) => *p,
            // (bounded by `surface_piece` above)
            Prepared::Surface(..) => return Ok(None),
            Prepared::Curve(dn, [s0, s1]) => {
                let s = clamp_ivl(along(at, range, [*s0, *s1]), *s0, *s1);
                let Some(d0) = curve_derivs_over(dn, s, 0, None)?.first().copied() else {
                    return Ok(None);
                };
                d0
            }
        };
        let Some(g) = norm_upper(minus(c0, q)) else {
            return Ok(None);
        };
        ends = ends.max(g);
    }
    let span = Ivl::new(a, b);
    let h = Ivl::from(b) - Ivl::from(a);
    let cd = curve_derivs_over(cn, span, 2, None)?;
    let (Some(c1), Some(c2)) = (cd.get(1).copied(), cd.get(2).copied()) else {
        return Ok(None);
    };
    // (g', g'') of g = c - target(w), the map straight (w'' = 0); `None` for the second
    // where it is not defined over the piece
    let (g1, g2) = match target {
        Prepared::Point(_) => (c1, Some(c2)),
        // (bounded by `surface_piece` above)
        Prepared::Surface(..) => return Ok(None),
        Prepared::Curve(dn, [s0, s1]) => {
            let w1 = slope(range, [*s0, *s1]);
            let s = clamp_ivl(along(span, range, [*s0, *s1]), *s0, *s1);
            let dd = curve_derivs_over(dn, s, 2, None)?;
            let (Some(d1), Some(d2)) = (dd.get(1).copied(), dd.get(2).copied()) else {
                return Ok(None);
            };
            // a knot of the target inside the image: its derivatives are hulled over two
            // pieces, the second-order bound needs one
            let kinked = !interior_knots(dn, s.lo, s.hi).is_empty();
            let g1 = minus(c1, scaled(d1, w1));
            let g2 = (!kinked).then(|| minus(c2, scaled(d2, w1 * w1)));
            (g1, g2)
        }
    };
    let term = if let Some(gpp) = g2 {
        let Some(m) = norm_upper(gpp) else {
            return Ok(None);
        };
        (h * h * Ivl::from(m) * Ivl::from(0.125)).hi
    } else {
        let Some(m) = norm_upper(g1) else {
            return Ok(None);
        };
        (h * Ivl::from(m)).hi
    };
    Ok(term.is_finite().then(|| PieceBound::exact(ends, term)))
}

/// Not upstream (WR-410): a proved upper bound on the distance from every point of `curve`
/// between its parameters `t[0]` and `t[1]` (either order) to `target`: no point of that
/// piece is farther from the target. A surface or curve target is matched to the piece by
/// the straight map from `t` onto its own parameters at the two ends (a witness only:
/// `dist(c(t), S) <= |c(t) - S(w(t))|` for any `w`, so the map decides how tight the bound
/// is, never whether it holds), and the bound is that of [`certified_gap`]'s module docs: the
/// larger end value plus `h^2 / 8 sup |g''|` per piece, the pieces cut at the curve's knots
/// and bisected, every value enclosed in outward-rounded intervals. Bisection stops once the
/// bound passes `limit` (it is then returned) or closes below `floor`. Against a cone (or
/// cylinder) the piece is bounded to the target's net, and the distance from the whole net to
/// the formula ([`cone_net_offset`], rounded up) is added, so the bound is the surface's
/// (#21600).
///
/// `None` when no bound is made: a curve kind without NURBS data ([`piece_nurbs`]), a range
/// or target range outside its curve's domain, a surface without a net matching it at the
/// two parameters (`NetSurface::of`), or a piece the bisection cannot bound.
///
/// # Errors
///
/// The kernel's unported and cancelled statuses.
pub(crate) fn curve_piece_gap_bound(
    k: &Kernel,
    curve: &Curve,
    t: [f64; 2],
    target: PieceTarget<'_>,
    floor: f64,
    limit: f64,
) -> Result<Option<f64>> {
    let [t0, t1] = t;
    if !(t0.is_finite() && t1.is_finite() && t0 != t1 && floor >= 0.0) {
        return Ok(None);
    }
    // the piece runs from lo to hi; the target's ends follow it
    let (lo, hi, flip) = if t0 < t1 {
        (t0, t1, false)
    } else {
        (t1, t0, true)
    };
    let Some((cn, err)) = piece_nurbs(curve, [lo, hi]) else {
        return Ok(None);
    };
    let (prepared, target_err, net_off) = match target {
        PieceTarget::Point(p) => {
            let p = V3 {
                x: Ivl::from(p.x),
                y: Ivl::from(p.y),
                z: Ivl::from(p.z),
            };
            (Prepared::Point(p), 0.0, 0.0)
        }
        PieceTarget::Surface(s, [w0, w1]) => {
            let ends = if flip { [w1, w0] } else { [w0, w1] };
            let Some(net) = NetSurface::of(k, s, &ends)? else {
                return Ok(None);
            };
            // (#21600 review: the bound is to the net's image; a cone's distance off its net
            // over the whole net added, the two ends giving no box to hold the trim in)
            let Some(off) = cone_net_offset(k, s, &net, None)? else {
                return Ok(None);
            };
            (Prepared::Surface(net, ends), 0.0, off)
        }
        PieceTarget::Curve(c, [s0, s1]) => {
            let ends = if flip { [s1, s0] } else { [s0, s1] };
            let Some((dn, derr)) = piece_nurbs(c, [ends[0].min(ends[1]), ends[0].max(ends[1])])
            else {
                return Ok(None);
            };
            (Prepared::Curve(dn, ends), derr, 0.0)
        }
    };
    let range = [lo, hi];
    let mut cuts = vec![lo];
    cuts.extend(interior_knots(&cn, lo, hi));
    cuts.push(hi);
    // (each piece with its parent's slack, infinite for a first piece)
    let mut stack: Vec<(f64, f64, u32, f64)> = cuts
        .windows(2)
        .rev()
        .filter_map(|w| match *w {
            [a, b] => Some((a, b, 0, f64::INFINITY)),
            _ => None,
        })
        .collect();
    // (a target's own rounding first, then a cone's residual, each rounded up; a target that
    // adds neither gives the bound it gave before)
    let Some(extra) = plus_net_offset(err + target_err, net_off) else {
        return Ok(None);
    };
    let mut worst = 0.0_f64;
    let mut made = stack.len();
    while let Some((a, b, depth, parent)) = stack.pop() {
        let mid = 0.5 * (a + b);
        let last = depth >= MAX_DEPTH || !(a < mid && mid < b) || made + 2 > MAX_PIECES;
        let mut slack = f64::INFINITY;
        match target_piece(&cn, range, &prepared, a, b) {
            Ok(Some(p)) => {
                let bound = (Ivl::from(p.ends) + Ivl::from(p.with_slack) + Ivl::from(extra)).hi;
                if !bound.is_finite() {
                    return Ok(None);
                }
                // (past the limit at an end: no cut can bring it back)
                if (Ivl::from(p.ends) + Ivl::from(extra)).hi > limit {
                    return Ok(Some(bound));
                }
                if last || p.closes(parent, CLOSE_RELATIVE, floor) {
                    worst = worst.max(bound);
                    continue;
                }
                slack = p.slack;
            }
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Ok(None) | Err(_) => {
                if last {
                    return Ok(None);
                }
            }
        }
        made += 2;
        stack.push((mid, b, depth + 1, slack));
        stack.push((a, mid, depth + 1, slack));
    }
    Ok(worst.is_finite().then_some(worst))
}

/// Points of a UV trim at which its surface's net is checked to give the surface's point
/// ([`NetSurface::of`]): a sanity probe that the net is parameterised as the surface, never
/// part of the bound.
const TRIM_PROBES: usize = 9;

/// The exact NURBS data of `c` as the kernel evaluates it, with the rounding by which its
/// points can differ from that data's: a B-spline or an ellipse is its NURB (the kernel
/// evaluates it there, so the slack is zero); a line is evaluated analytically, `P + s V`,
/// and its NURB is the segment through its two control points, the slack how far the two can
/// be apart ([`line_nurb_slack`]).
/// `None` for any other kind, or data that is not a valid NURBS net.
fn exact_curve_data(c: &Curve, is_2d: bool) -> Result<Option<(NurbsCurve, f64)>> {
    use crate::curve::curve::CurveKind;
    use crate::surface::surface::exact_pieces::exact_nurbs_curve_data;
    let line_base;
    let (bs, line) = match c.kind() {
        CurveKind::BSpline(bs) => (bs, None),
        CurveKind::Ellipse(e) => (e.base(), None),
        CurveKind::Line(l) => {
            line_base = l.base_with_nurb()?;
            (&*line_base, Some(l))
        }
        _ => return Ok(None),
    };
    let Ok((cn, _, _, _, _)) = exact_nurbs_curve_data(bs, is_2d) else {
        return Ok(None);
    };
    let Some(l) = line else {
        return Ok(Some((cn, 0.0)));
    };
    Ok(line_nurb_slack(l, &cn, is_2d).map(|slack| (cn, slack)))
}

/// A bound `L` with `|S(p) - S(q)| <= L d` for the plane `s` and UV points `p`, `q` within `d`
/// of each other in each coordinate, both within `d` of the segment between the UV points
/// `ends` (a UV line's NURB): `None` unless `s` is a plane whose NURB is a polynomial bilinear
/// patch. Over its domain `[u0, u1] x [v0, v1]` with corners `P_ij`, `S_u` at the `v` fraction
/// `β` is `((1 - β)(P_10 - P_00) + β (P_11 - P_01)) / (u1 - u0)`, whose norm is convex in `β`,
/// so over any `β` range it is at most the larger of its values at the range's ends; the range
/// taken is the segment's box widened by `d`, joined with `[0, 1]`. Likewise `S_v`, and
/// `|S(p) - S(q)| <= (max |S_u| + max |S_v|) d`. A difference of two floats rounds by at most
/// `ε` of itself, a quotient, product or square root likewise; each is covered by a factor
/// `1 + 16 ε` (and an absolute `8 ε` of the box's coordinates for its fractions).
///
/// Not upstream (#18166): it carries a UV line's evaluation slack ([`line_evaluation_slack`])
/// to the plane, for a trim that is a line.
#[must_use]
pub fn plane_uv_lipschitz(s: &Surface, ends: &[crate::nurbs::math::CPoint], d: f64) -> Option<f64> {
    use crate::nurbs::math::{CPoint, NOW};
    use crate::surface::surface::SurfaceKind;
    let SurfaceKind::Plane(plane) = s.kind() else {
        return None;
    };
    let base = plane.base_with_nurb().ok()?;
    let net = base.gw_nurb()?;
    let [u0, _, _, u1] = <[f64; 4]>::try_from(net.u_knots()).ok()?;
    let [v0, _, _, v1] = <[f64; 4]>::try_from(net.v_knots()).ok()?;
    let rows = net.cpts();
    if net.degrees() != (1, 1)
        || !(u1 > u0 && v1 > v0)
        || rows.len() != 2
        || rows.iter().any(|r| r.len() != 2)
    {
        return None;
    }
    let polynomial = |c: &CPoint| c.w == NOW || c.w == 1.0;
    let pt = |i: usize, j: usize| -> Option<[f64; 3]> {
        let c = rows.get(i)?.get(j)?;
        polynomial(c).then_some([c.x, c.y, c.z])
    };
    let (p00, p10, p01, p11) = (pt(0, 0)?, pt(1, 0)?, pt(0, 1)?, pt(1, 1)?);
    let grow = 1.0 + 16.0 * f64::EPSILON;
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for c in ends {
        if !polynomial(c) {
            return None;
        }
        for ((l, h), x) in lo.iter_mut().zip(hi.iter_mut()).zip([c.x, c.y]) {
            *l = l.min(x - d);
            *h = h.max(x + d);
        }
    }
    // the fraction of `x` in `[a, b]`, moved out by its rounding (`lower` toward -inf)
    let frac = |x: f64, a: f64, b: f64, lower: bool| {
        let r = (x - a) / (b - a);
        let e = (r.abs() * 16.0 + (x.abs() + a.abs()) / (b - a) * 8.0) * f64::EPSILON;
        if lower {
            (r - e).min(0.0)
        } else {
            (r + e).max(1.0)
        }
    };
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    // `|(1 - t) a + t b|` rounded up: each term within `(|a| + |b|)(1 + |t|) 4 ε` of exact
    let norm_at = |a: [f64; 3], b: [f64; 3], t: f64| {
        let [a0, a1, a2] = a;
        let [b0, b1, b2] = b;
        let v = [
            (1.0 - t) * a0 + t * b0,
            (1.0 - t) * a1 + t * b1,
            (1.0 - t) * a2 + t * b2,
        ];
        let m = a.iter().chain(&b).fold(0.0_f64, |m, x| m.max(x.abs()));
        ((v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
            + m * (1.0 + t.abs()) * 16.0 * f64::EPSILON)
            * grow
    };
    let su = |t: f64| norm_at(sub(p10, p00), sub(p11, p01), t) * grow;
    let sv = |t: f64| norm_at(sub(p01, p00), sub(p11, p10), t) * grow;
    let (b_lo, b_hi) = (frac(lo[1], v0, v1, true), frac(hi[1], v0, v1, false));
    let (a_lo, a_hi) = (frac(lo[0], u0, u1, true), frac(hi[0], u0, u1, false));
    let lu = su(b_lo).max(su(b_hi)) / ((u1 - u0) / grow);
    let lv = sv(a_lo).max(sv(a_hi)) / ((v1 - v0) / grow);
    let l = (lu + lv) * grow;
    l.is_finite().then_some(l)
}

/// A bound on `|S(p) - S(q)|` for the surface `s` and UV points `p`, `q` within `d` of each
/// other in each coordinate, both within `d` of the segment between the UV points `ends` (a UV
/// line's NURB, so `d` its [`line_evaluation_slack`]): what a UV line's analytic evaluation
/// adds to the bound [`trim_image_gap_bound`] gives for its NURB. On a plane it is
/// [`plane_uv_lipschitz`] times `d`. On another surface with an exact net
/// ([`NetSurface::of_exact`], probed at `ends`), the net's first partials are enclosed in
/// interval arithmetic over the segment's box widened by `d` ([`NetSurface::partials`]),
/// which holds `p`, `q` and the segment between them: the net is continuous and piecewise
/// polynomial there, so `|S~(p) - S~(q)| <= (sup |S_u| + sup |S_v|) d` along that segment,
/// `S~` the net with its end spans continued past the net. Where the box overshoots the net
/// (a seam on the domain's boundary, its parameters a rounding out), the surface is taken at
/// the clamped point as the gap bound takes it, within the partials' slack of `S~` at each of
/// `p` and `q`: twice the slack is added. `None` for a surface without an exact net, `ends`
/// that are not polynomial points, a box the partials refuse, or numbers not finite.
///
/// Not upstream (#18923): the WR-450 certificate of the UV lines a copied analytic face keeps.
///
/// # Errors
///
/// The kernel's unported and cancelled statuses.
pub fn uv_line_slack_on_surface(
    k: &Kernel,
    s: &Surface,
    ends: &[crate::nurbs::math::CPoint],
    d: f64,
) -> Result<Option<f64>> {
    use crate::nurbs::math::NOW;
    use crate::surface::surface::SurfaceKind;
    if matches!(s.kind(), SurfaceKind::Plane(_)) {
        return Ok(plane_uv_lipschitz(s, ends, d)
            .map(|l| l * d * (1.0 + 4.0 * f64::EPSILON))
            .filter(|x| x.is_finite()));
    }
    if !(d.is_finite() && d >= 0.0) || ends.is_empty() {
        return Ok(None);
    }
    let mut u = Ivl::new(f64::INFINITY, f64::NEG_INFINITY);
    let mut v = u;
    let mut probes = Vec::new();
    for c in ends {
        if !(c.w == NOW || c.w == 1.0) || !(c.x.is_finite() && c.y.is_finite()) {
            return Ok(None);
        }
        let du = Ivl::from(c.x) - Ivl::from(d);
        let dv = Ivl::from(c.y) - Ivl::from(d);
        let eu = Ivl::from(c.x) + Ivl::from(d);
        let ev = Ivl::from(c.y) + Ivl::from(d);
        u = Ivl::new(u.lo.min(du.lo), u.hi.max(eu.hi));
        v = Ivl::new(v.lo.min(dv.lo), v.hi.max(ev.hi));
        probes.push(Point2::new(c.x, c.y));
    }
    let Some(net) = NetSurface::of_exact(k, s, &probes)? else {
        return Ok(None);
    };
    let w = V3 {
        x: u,
        y: v,
        z: Ivl::from(0.0),
    };
    let Ok((p, slack)) = net.partials(&[w], 1, 0) else {
        return Ok(None);
    };
    let (Some(su), Some(sv)) = (norm_upper(p.at(1, 0)), norm_upper(p.at(0, 1))) else {
        return Ok(None);
    };
    let bound =
        ((Ivl::from(su) + Ivl::from(sv)) * Ivl::from(d) + Ivl::from(2.0) * Ivl::from(slack)).hi;
    Ok(bound.is_finite().then_some(bound))
}

/// Not upstream: [`line_nurb_slack`] of the line `l` and its NURB (made on a copy when it has
/// none), a UV line when `is_2d`: how far its analytic point can be from its NURB's exact point
/// at the same parameter. `None` where that NURB's data is not two control points of weight
/// one, or a number is not finite.
#[must_use]
pub fn line_evaluation_slack(l: &Line, is_2d: bool) -> Option<f64> {
    use crate::surface::surface::exact_pieces::exact_nurbs_curve_data;
    let base = l.base_with_nurb().ok()?;
    let (cn, _, _, _, _) = exact_nurbs_curve_data(&base, is_2d).ok()?;
    line_nurb_slack(l, &cn, is_2d)
}

/// Not upstream: a bound on the distance between a line's analytic point (`P + s scale V`,
/// [`Line::evaluate_point`]) at a NURB parameter `t` of the domain of `cn`, the line's NURB
/// data (two control points `Q_0`, `Q_1` of weight one), and the exact point of that NURB at
/// `t`. With `E(t)` the line's exact point (affine in `t`): the analytic point is within
/// `e(t)` ([`Curve::point_error_bound`]) of `E(t)` in each coordinate, and `e` grows with `|s|`,
/// affine in `t`, so it is at most its larger value at the domain's ends `t_0`, `t_1`. Each
/// `Q_i` is within `|Q_i - A(t_i)| + e(t_i)` of `E(t_i)` in each coordinate (`A` the analytic
/// point, the difference measured and rounded up), so the NURB's point, the blend of the `Q_i`
/// by `1 - λ` and `λ` with `E` affine, is within the larger of those of `E(t)`. The sum of the
/// two, per coordinate, times `√3` for the distance, rounded up. Unlike a bound in the size of
/// the NURB's own points, this holds for a piece of a line far from its point `P`, and for a
/// NURB that is not the line's (the difference is counted). `None` for data of another shape or
/// numbers not finite.
fn line_nurb_slack(l: &Line, cn: &NurbsCurve, is_2d: bool) -> Option<f64> {
    if cn.p != 1 || cn.n != 2 {
        return None;
    }
    let (t0, t1) = (*cn.u.get(1)?, *cn.u.get(2)?);
    let up = |x: f64| x * (1.0 + 4.0 * f64::EPSILON);
    let dims = if is_2d { 2 } else { 3 };
    let mut e_max = 0.0_f64;
    let mut q_max = 0.0_f64;
    for (i, t) in [t0, t1].into_iter().enumerate() {
        let q = cn.pw.get(4 * i..4 * i + 4)?;
        if q.get(3) != Some(&1.0) {
            return None;
        }
        let e = l.point_error(t)?;
        let a = l.evaluate_point(t);
        let off = [a.x, a.y, a.z]
            .iter()
            .zip(q)
            .take(dims)
            .fold(0.0_f64, |m, (a, q)| m.max(up((a - q).abs())));
        e_max = e_max.max(e);
        q_max = q_max.max(up(off + e));
    }
    let slack = up(up(e_max + q_max) * up(3.0_f64.sqrt()));
    slack.is_finite().then_some(slack)
}

/// Newton steps toward the nearest curve parameter of each trim image point ([`reparametrisation`]):
/// only how tight the bound is depends on them, never whether it holds.
const NEAREST_STEPS: usize = 6;
/// The most points `ψ` passes through, and the deepest it halves a gap between two of them
/// ([`reparametrisation`]).
const PSI_MAX_POINTS: usize = 4097;
const PSI_MAX_DEPTH: u32 = 16;
/// The narrowest gap between two points of `ψ` that halving makes: a piece of the bisection
/// this many halvings above its deepest ([`MAX_DEPTH`]), so a steep stretch of `ψ` spans
/// pieces the bisection can still split (`ψ` steep over a narrower gap leaves its second-order
/// term large in the deepest piece that holds it).
const PSI_MIN_GAP_LEVELS: u32 = 10;
/// The pieces each knot span of the curve and of the trim is cut into for `ψ`'s first points.
const PSI_PER_SPAN: usize = 4;

/// The curve parameter near `guess` (within `[lo, hi]`) of the curve point nearest `target`,
/// by a few Newton steps, with the curve's speed there; the guess itself where a step fails.
/// The parameter returned is the one of the steps' points (the guess included) nearest
/// `target`: where the curve is slow, a step can overshoot to a far stretch of it, and a
/// point of `ψ` there pulls `C(ψ)` off the image (#18166, `brep_mirror` `mat0094`).
fn nearest_param(
    k: &Kernel,
    curve: &Curve,
    target: crate::math::Point3,
    guess: f64,
    [lo, hi]: [f64; 2],
) -> Result<(f64, f64)> {
    use crate::error::ignored;
    let mut t = guess;
    // (parameter, distance, speed) of the nearest point so far
    let mut best = (guess, f64::INFINITY, 0.0);
    for step in 0..=NEAREST_STEPS {
        let Some(d) = ignored(curve.evaluate(k, t, 1, true, false))? else {
            break;
        };
        let (Some(&c0), Some(&c1)) = (d.first(), d.get(1)) else {
            break;
        };
        let den = c1.dot(c1);
        let dist = c0.distance(target);
        if dist < best.1 {
            best = (t, dist, den.sqrt());
        }
        let next = t + (target - c0).dot(c1) / den;
        if step == NEAREST_STEPS || !(den > 0.0 && next.is_finite()) {
            break;
        }
        t = next.max(lo).min(hi);
    }
    Ok((best.0, best.2))
}

/// The reparametrisation `ψ` of the curve onto the trim's parameter `s` over `range`: the C^1
/// cubic [`hermite_psi`] through points `(s_i, t_i)`, `t_i` the parameter of the curve point
/// nearest the trim image at `s_i` (a few Newton steps), `ψ(lo) = lo` and `ψ(hi) = hi`. The
/// points are uniform and cut each span between the `knots` (the curve's and the trim's) into
/// [`PSI_PER_SPAN`], and a gap between
/// two is halved where the nearest parameter at its middle is off their mean by more than
/// `refine` along the curve (a trim image that runs ahead or behind the curve over a short
/// stretch), up to [`PSI_MAX_POINTS`] and [`PSI_MAX_DEPTH`]. The built `ψ` is then checked at
/// each gap's middle and refined where `C(ψ)` there is farther from the image than at both of
/// the gap's ends by more than `refine`, in at most [`PSI_MAX_DEPTH`] rounds. Neither halves a
/// gap below twice the piece of [`PSI_MIN_GAP_LEVELS`]: where the nearest parameter jumps (the
/// trim's image leaves one stretch of the curve for another, #18166 `feature_executive`
/// `single_face_fillet1019_8`), halving would chase the jump down to a gap a few units in the
/// last place wide, and `ψ`'s steep step there would hold the bound at 15. Any `ψ` gives a
/// bound; this one keeps `C(ψ(s))` near the image point at `s`, so the bound measures the
/// distance between the two curves, not how far apart their common parameters slip. `None`
/// when it cannot be built.
fn reparametrisation(
    k: &Kernel,
    surface: &Surface,
    curve: &Curve,
    uv: &Curve,
    [lo, hi]: [f64; 2],
    knots: &[f64],
    refine: f64,
) -> Result<Option<NurbsCurve>> {
    use crate::error::ignored;

    let image = |si: f64| -> Result<Option<crate::math::Point3>> {
        let Some(w) = ignored(uv.evaluate_point(k, si))? else {
            return Ok(None);
        };
        ignored(surface.evaluate_point(k, Point2::new(w.x, w.y)))
    };
    // the first points: uniform, and each knot span of the trim and of the curve (on the
    // curve's parameter, close to the trim's) cut into a few, where the image can turn
    let uniform = CORRESPONDENCE_POINTS - 1;
    let mut breaks: Vec<f64> = vec![lo];
    breaks.extend(knots.iter().copied().filter(|&x| lo < x && x < hi));
    breaks.push(hi);
    breaks.sort_by(f64::total_cmp);
    breaks.dedup();
    let mut at: Vec<f64> = (0..uniform)
        .map(|i| lo + (hi - lo) * (i as f64) / (uniform as f64))
        .collect();
    if (breaks.len() - 1) * PSI_PER_SPAN + uniform < PSI_MAX_POINTS {
        for w in breaks.windows(2) {
            if let [a, b] = w {
                at.extend(
                    (0..PSI_PER_SPAN).map(|j| a + (b - a) * (j as f64) / (PSI_PER_SPAN as f64)),
                );
            }
        }
    }
    at.push(hi);
    at.retain(|&x| lo <= x && x <= hi);
    at.sort_by(f64::total_cmp);
    // (a knot at a uniform point, rounded apart by a few units in the last place: two points
    // that close, each with its own nearest parameter, would make `ψ` all but vertical there;
    // the ends stay `lo` and `hi`)
    at.dedup_by(|x, prev| *x - *prev <= 4.0 * f64::EPSILON * x.abs().max(prev.abs()));
    if let Some(last) = at.last_mut() {
        *last = hi;
    }
    if at.len() < 2 {
        at = vec![lo, hi];
    }
    let n = at.len();
    // the narrowest gap halving makes: a bisection piece `PSI_MIN_GAP_LEVELS` above its deepest
    let min_gap =
        (hi - lo) / (FIRST_PIECES as f64) / f64::from(1_u32 << (MAX_DEPTH - PSI_MIN_GAP_LEVELS));
    let mut first: Vec<(f64, f64)> = Vec::new();
    for (i, &si) in at.iter().enumerate() {
        k.check_cancelled(OP)?;
        let Some(p) = image(si)? else {
            return Ok(None);
        };
        let t = if i == 0 {
            lo
        } else if i + 1 == n {
            hi
        } else {
            nearest_param(k, curve, p, si, [lo, hi])?.0
        };
        first.push((si, t));
    }
    let mut points: Vec<(f64, f64)> = first.iter().take(1).copied().collect();
    let mut count = n;
    for pair in first.windows(2) {
        let [a, b] = pair else {
            return Ok(None);
        };
        let mut stack = vec![(*a, *b, 0_u32)];
        while let Some((a, b, depth)) = stack.pop() {
            let m = 0.5 * (a.0 + b.0);
            if depth < PSI_MAX_DEPTH
                && count < PSI_MAX_POINTS
                && b.0 - a.0 >= 2.0 * min_gap
                && a.0 < m
                && m < b.0
            {
                k.check_cancelled(OP)?;
                let guess = 0.5 * (a.1 + b.1);
                let Some(p) = image(m)? else {
                    return Ok(None);
                };
                let (tm, speed) = nearest_param(k, curve, p, guess, [lo, hi])?;
                if (tm - guess).abs() * speed > refine {
                    count += 1;
                    stack.push(((m, tm), b, depth + 1));
                    stack.push((a, (m, tm), depth + 1));
                    continue;
                }
            }
            points.push(b);
        }
    }
    // The halving above compares the nearest parameter at a gap's middle with the mean of its
    // ends, but `ψ` is a cubic whose slopes come from the neighbouring points: a gap whose ends
    // are on the correspondence can still bow off it (a slope set to zero where the points turn
    // back over a sub-micron knot span leaves the next gap lagging by 4/27 of its width, #18166).
    // So the built `ψ` is checked at each gap's middle: where `C(ψ)` there is farther from the
    // image than at both of the gap's ends by more than `refine`, it bows the gap's `g` above
    // what its end values show, and the nearest point found from `ψ` is added. The test is on
    // the distance, not the parameter: where the parameter is off but the distance is not (the
    // last gap, where `ψ(hi) = hi` holds `ψ` to the curve's end while the image's nearest point
    // is short of it), a point would only make `ψ` steeper and its second-order term larger.
    // `ψ` is rebuilt until no middle bows, in at most [`PSI_MAX_DEPTH`] rounds.
    let Some(mut psi) = hermite_psi(&points, [lo, hi]) else {
        return Ok(None);
    };
    // |C(ψ(s)) - S(W(s))| in double arithmetic (only steering), with `ψ(s)` and the image point
    // (`ψ(s)` by `psi_at`, not enclosed: a reparametrisation's checks are a thousand of these
    // per trim, and only which points it gets, never whether its bound holds, depends on them)
    let off = |psi: &NurbsCurve, si: f64| -> Result<Option<(f64, f64, crate::math::Point3)>> {
        let Some(at) = psi_at(psi, si, [lo, hi]) else {
            return Ok(None);
        };
        let (Some(p), Some(c)) = (image(si)?, ignored(curve.evaluate_point(k, at))?) else {
            return Ok(None);
        };
        Ok(Some((c.distance(p), at, p)))
    };
    // (each gap's piece of `ψ` depends only on a few points around it, so a round checks only
    // the gaps a point added in the round before can have changed (`dirty`): the others have
    // the same piece, bit for bit, and did not bow; and a point's own distance, which two
    // gaps share, is found once a round (`ends`))
    let mut dirty = vec![true; points.len().saturating_sub(1)];
    for _ in 0..PSI_MAX_DEPTH {
        let mut extra: Vec<(f64, f64)> = Vec::new();
        let mut ends: Vec<Option<f64>> = vec![None; points.len()];
        let mut end_off = |psi: &NurbsCurve, i: usize, s: f64| -> Result<Option<f64>> {
            if let Some(&Some(d)) = ends.get(i) {
                return Ok(Some(d));
            }
            let d = off(psi, s)?.map(|x| x.0);
            if let (Some(slot), Some(d)) = (ends.get_mut(i), d) {
                *slot = Some(d);
            }
            Ok(d)
        };
        for (i, pair) in points.windows(2).enumerate() {
            let [a, b] = pair else {
                return Ok(None);
            };
            let m = 0.5 * (a.0 + b.0);
            if !(b.0 - a.0 >= 2.0 * min_gap && a.0 < m && m < b.0) {
                continue;
            }
            if count >= PSI_MAX_POINTS {
                break;
            }
            if dirty.get(i) != Some(&true) {
                continue;
            }
            k.check_cancelled(OP)?;
            let (Some(da), Some(db), Some((dm, at, p))) = (
                end_off(&psi, i, a.0)?,
                end_off(&psi, i + 1, b.0)?,
                off(&psi, m)?,
            ) else {
                return Ok(None);
            };
            // (refined only where the middle is farther than both ends by `refine`; a NaN
            // anywhere is no reason to)
            if dm.partial_cmp(&(da.max(db) + refine)) != Some(std::cmp::Ordering::Greater) {
                continue;
            }
            let (tm, _) = nearest_param(k, curve, p, at, [lo, hi])?;
            count += 1;
            extra.push((m, tm));
        }
        if extra.is_empty() {
            break;
        }
        // (points added, flagged, merged in order: each extra point lies inside its own gap)
        let mut merged: Vec<((f64, f64), bool)> = points.iter().map(|&x| (x, false)).collect();
        merged.extend(extra.into_iter().map(|x| (x, true)));
        merged.sort_by(|x, y| x.0 .0.total_cmp(&y.0 .0));
        points = merged.iter().map(|x| x.0).collect();
        // gap `i` (points `i`, `i + 1`) is checked again where a point from `i - 3` to `i + 4`
        // is new: its piece's control values come from the pieces either side of it, whose
        // slopes reach one point further (`i - 2` to `i + 3`), and an end's distance may be
        // taken on the piece before it
        dirty = (0..points.len().saturating_sub(1))
            .map(|i| {
                merged
                    .get(i.saturating_sub(3)..(i + 5).min(merged.len()))
                    .is_some_and(|w| w.iter().any(|x| x.1))
            })
            .collect();
        let Some(rebuilt) = hermite_psi(&points, [lo, hi]) else {
            return Ok(None);
        };
        psi = rebuilt;
    }
    Ok(Some(psi))
}

/// The C^1 piecewise cubic through `points` (`(s_i, t_i)`, `s` increasing from `lo` to `hi`)
/// with Fritsch-Butland slopes (no overshoot where the `t_i` are monotone), as a non-rational
/// B-spline with double interior knots: its control values are the inner Bezier points of each
/// piece, clamped into `[lo, hi]`, its first `lo` and its last `hi`. The double knots make the
/// B-spline C^1 whatever its control values are; the values only decide how close it stays to
/// the points. `None` for fewer than two points or `s` not increasing.
fn hermite_psi(points: &[(f64, f64)], [lo, hi]: [f64; 2]) -> Option<NurbsCurve> {
    let pieces = points.len().saturating_sub(1);
    if pieces == 0 || points.windows(2).any(|w| !matches!(w, [a, b] if a.0 < b.0)) {
        return None;
    }
    let slope = |i: usize| -> f64 {
        match (points.get(i), points.get(i + 1)) {
            (Some(a), Some(b)) => (b.1 - a.1) / (b.0 - a.0),
            _ => 0.0,
        }
    };
    let width = |i: usize| -> f64 {
        match (points.get(i), points.get(i + 1)) {
            (Some(a), Some(b)) => b.0 - a.0,
            _ => 0.0,
        }
    };
    let tangent = |i: usize| -> f64 {
        if i == 0 {
            return slope(0);
        }
        if i == pieces {
            return slope(pieces - 1);
        }
        let (d0, d1) = (slope(i - 1), slope(i));
        if d0 * d1 <= 0.0 {
            return 0.0;
        }
        let (h0, h1) = (width(i - 1), width(i));
        let (w1, w2) = (2.0 * h1 + h0, h1 + 2.0 * h0);
        (w1 + w2) / (w1 / d0 + w2 / d1)
    };
    let mut u = vec![lo; 4];
    let mut pw = vec![lo, 0.0, 0.0, 1.0];
    for i in 0..pieces {
        let (Some(a), Some(b)) = (points.get(i), points.get(i + 1)) else {
            return None;
        };
        let h = b.0 - a.0;
        let inner = [a.1 + h * tangent(i) / 3.0, b.1 - h * tangent(i + 1) / 3.0];
        for x in inner {
            if !x.is_finite() {
                return None;
            }
            pw.extend([x.max(lo).min(hi), 0.0, 0.0, 1.0]);
        }
        if i + 1 < pieces {
            u.extend([b.0, b.0]);
        }
    }
    pw.extend([hi, 0.0, 0.0, 1.0]);
    u.extend([hi; 4]);
    let n = pw.len() / 4;
    if u.len() != n + 4 {
        return None;
    }
    Some(NurbsCurve { p: 3, n, u, pw })
}

/// `ψ(s)` of a reparametrisation [`hermite_psi`] built, in double arithmetic (de Boor's
/// algorithm on its non-rational control values), clamped to `[lo, hi]`: the steering value of
/// [`reparametrisation`]'s checks, not an enclosure. `None` outside `ψ`'s domain or where the
/// value is not finite.
fn psi_at(psi: &NurbsCurve, s: f64, [lo, hi]: [f64; 2]) -> Option<f64> {
    let p = psi.p;
    let (&d0, &d1) = (psi.u.get(p)?, psi.u.get(psi.n)?);
    if !(d0 <= s && s <= d1) {
        return None;
    }
    // the span `[u_k, u_k+1)` holding `s` (the last non-empty one at the domain's end)
    let span = psi.u.get(p..psi.n)?;
    let k = p + span.partition_point(|&x| x <= s).saturating_sub(1);
    let mut d: Vec<f64> = (0..=p)
        .map(|j| psi.pw.get(4 * (k + j - p)).copied())
        .collect::<Option<_>>()?;
    for r in 1..=p {
        for j in (r..=p).rev() {
            let i = k + j - p;
            let (&ui, &uip) = (psi.u.get(i)?, psi.u.get(i + p + 1 - r)?);
            let den = uip - ui;
            let a = if den > 0.0 { (s - ui) / den } else { 0.0 };
            let (&prev, &cur) = (d.get(j - 1)?, d.get(j)?);
            *d.get_mut(j)? = (1.0 - a) * prev + a * cur;
        }
    }
    let at = *d.get(p)?;
    at.is_finite().then(|| at.max(lo).min(hi))
}

/// A proved upper bound on the distance between the curve `curve` (`C`, an edge's curve) over
/// its parameters `range` (`[lo, hi]`) and the image `S(W)` of the UV trim `uv` (`W`, on the
/// same parameters) on `surface` (`S`), in both directions: every point of the image is within
/// the bound of the curve and every point of the curve within it of the image (their Hausdorff
/// distance), so within it of the surface: what an edge's tolerance must cover for that trim.
/// `floor` is the caller's scale (below it a tighter bound changes nothing, as for
/// [`curve_face_gap_bound`]).
///
/// The two curves are compared through a reparametrisation `ψ` of `[lo, hi]` onto itself
/// ([`reparametrisation`]), continuous with `ψ(lo) = lo` and `ψ(hi) = hi`: for each `s`,
/// `dist(S(W(s)), C) <= |C(ψ(s)) - S(W(s))|`, and since `ψ` takes every value of `[lo, hi]`,
/// every `C(t)` is `C(ψ(s))` for some `s`, within the same of the image. The same-parameter
/// gap `|C(t) - S(W(t))|` would bound it too, but it also counts how far the two parameters
/// slip along the curve, which follows the fit's tolerance rather than the geometry.
/// `max |C(ψ) - S(W)|` is enclosed as [`certified_gap`] encloses its gap, with the chain rule
/// for `C o ψ`: the surface's exact NURBS net (an analytic surface's, or the B-spline's own),
/// the curve's, the trim's and `ψ`'s NURBS data, every coefficient in rounded interval
/// arithmetic, plus the rounding of a line's analytic evaluation ([`exact_curve_data`]).
///
/// An offset surface of a surface with an exact net is enclosed as the offset of that net
/// ([`NetSurface::of_exact`]): the trims a thickening or a shell refits while its faces are
/// still offsets are bounded as on any other face (#18219).
///
/// `None` when the bound is not enclosed: a surface without an exact net
/// ([`NetSurface::of_exact`]: a procedural blend or sweep, a step surface, an offset of
/// another kind ...) or whose net is not parameterised as the surface, a curve or trim of another kind than a B-spline,
/// an ellipse or a line, an empty or unordered `range`
/// or one past either curve's domain, a piece of the trim whose box runs past the net, or a
/// piece the bisection cannot bound.
///
/// # Errors
///
/// The kernel's unported and cancelled statuses.
pub fn trim_image_gap_bound(
    k: &Kernel,
    surface: &Surface,
    curve: &Curve,
    uv: &Curve,
    range: [f64; 2],
    floor: f64,
) -> Result<Option<f64>> {
    trim_image_gap_bound_up_to(k, surface, curve, uv, range, floor, f64::INFINITY)
}

/// [`trim_image_gap_bound`] for a caller that only asks whether the bound is above `over`: the
/// same bound where it is at most `over`, and `Some(f64::INFINITY)` as soon as a piece shows it
/// is above it, without bounding the rest. Every piece before that one is cut exactly as in
/// [`trim_image_gap_bound`], so the answer to that question is the same.
///
/// # Errors
///
/// The kernel's unported and cancelled statuses.
pub fn trim_image_gap_bound_up_to(
    k: &Kernel,
    surface: &Surface,
    curve: &Curve,
    uv: &Curve,
    range: [f64; 2],
    floor: f64,
    over: f64,
) -> Result<Option<f64>> {
    trim_image_gap_bound_within(
        k,
        surface,
        curve,
        uv,
        range,
        floor,
        [f64::NEG_INFINITY, over],
        None,
    )
}

/// The exact data [`trim_image_gap_bound_within`] bounds a trim pair from: the curve's data
/// and its slack, the trim's (exactly evaluated), and the surface's net at the trim.
struct TrimPair {
    cn: NurbsCurve,
    c_slack: f64,
    wn: NurbsCurve,
    net: NetSurface<'static>,
    /// The digest of `net`'s net ([`net_digest`]), kept on the surface the net is read from
    /// ([`Surface::exact_net_digest`]); `None` for a kernel that keeps no memo.
    net_digest: Option<crate::geom::content::ContentId>,
    /// For a pair moved onto the grid ([`TrimPair::on_grid`]): the net's distance to the
    /// surface of the pair it was moved from ([`bisection_residual`]), which the moved net no
    /// longer lies on. `None` for a pair read from its surface and curves.
    grid_residual: Option<f64>,
    /// A test's switch: every bisection of the pair runs to its end, where [`bound_trim_pair`]
    /// stops one whose bound has no use any more ([`NoUse`]).
    #[cfg(test)]
    to_the_end: bool,
}

impl TrimPair {
    /// Whether a bisection of the pair may stop where its bound has no use any more: always,
    /// but in a test that compares the bounds with those of the whole bisections.
    #[cfg(not(test))]
    #[allow(clippy::unused_self)] // (the test build reads its switch)
    const fn stops_early(&self) -> bool {
        true
    }

    #[cfg(test)]
    const fn stops_early(&self) -> bool {
        !self.to_the_end
    }

    /// The data of `curve` over `range` against `surface` through the UV trim `uv`; `None`
    /// where `range` is not a finite interval within both curves' domains, the surface has no
    /// exact net ([`NetSurface::of_exact`]: its own, or an offset's base's), a curve no exact
    /// data, or the trim is not evaluated exactly.
    ///
    /// # Errors
    ///
    /// The kernel's unported and cancelled statuses.
    fn of(
        k: &Kernel,
        surface: &Surface,
        curve: &Curve,
        uv: &Curve,
        [lo, hi]: [f64; 2],
    ) -> Result<Option<Self>> {
        use crate::error::ignored;

        if !(lo.is_finite() && hi.is_finite() && lo < hi) {
            return Ok(None);
        }
        k.check_cancelled(OP)?;
        let (Some((cn, c_slack)), Some((wn, w_slack))) =
            (exact_curve_data(curve, false)?, exact_curve_data(uv, true)?)
        else {
            return Ok(None);
        };
        // A trim's own rounding (a line's) moves its parameters, not a point: no bound follows from
        // it, so only an exactly evaluated trim is enclosed.
        if w_slack != 0.0 {
            return Ok(None);
        }
        let within = |n: &NurbsCurve| match (n.u.get(n.p), n.u.get(n.n)) {
            (Some(&d0), Some(&d1)) => d0 <= lo && hi <= d1,
            _ => false,
        };
        if !(within(&cn) && within(&wn)) {
            return Ok(None);
        }
        let mut probes = Vec::new();
        for i in 0..TRIM_PROBES {
            let t = if i + 1 == TRIM_PROBES {
                hi
            } else {
                lo + (hi - lo) * (i as f64) / ((TRIM_PROBES - 1) as f64)
            };
            let Some(p) = ignored(uv.evaluate_point(k, t))? else {
                return Ok(None);
            };
            probes.push(Point2::new(p.x, p.y));
        }
        let Some(net) = NetSurface::of_exact(k, surface, &probes)? else {
            return Ok(None);
        };
        // (the net is the exact net of `surface`, or of an offset's base: the digest is kept
        // on that surface, which reads the same net bits on every call, so the digest of the
        // net read now is the one kept)
        let net_digest = k.memoize_curve_caches.then(|| {
            let owner = match surface.kind() {
                crate::surface::surface::SurfaceKind::OffsetSurface(off) => off.base_surface(),
                _ => surface,
            };
            owner.exact_net_digest(|| net_digest(&net.net))
        });
        Ok(Some(Self {
            cn,
            c_slack,
            wn,
            net,
            net_digest,
            grid_residual: None,
            #[cfg(test)]
            to_the_end: false,
        }))
    }

    /// Not upstream (#29348): this pair moved by minus its curve's first control point and
    /// rounded onto a grid of step `g`, a power of two set by `enough`
    /// ([`trim_grid_step`]), as [`bound_trim_pair`] bounds a same-parameter pair before it
    /// bisects it. The moved pair's slack is `2 g`, and its residual is `residual`, the
    /// net's distance to the surface before the move.
    ///
    /// Why a bound of the moved pair bounds this one: the moved data has this data's degrees,
    /// knots and weights, and the trim is this trim, so at each parameter both share one
    /// rational basis, non-negative with sum `1` for positive weights. A point of the moved
    /// data is then within the largest control point distance (`δc` for the curve, `δs` for
    /// the net, enclosed by [`moved_points_room`] against the translation) of this data's point
    /// moved, and the trim lies within the net's knots ([`trim_within_knots`]), so the net is
    /// evaluated by that basis and not continued past its ends. A translation keeps distances,
    /// so at every parameter `|c(t) - n(w(t))| <= |c'(t) - n'(w(t))| + δc + δs`. The curve lies
    /// within its slack of its data and the surface within `residual` of the net, so the moved
    /// pair's bisection, which adds its slack `2 g >= δc + δs + slack` and `residual`, bounds
    /// this pair's gap. This is [`moved_pair_data`]'s argument, with the move a translation.
    /// For a fitted pair the bisection bounds `|c'(t) - n'(w(ψ(t)))|` over a correspondence `ψ`
    /// it fits on the moved data; the inequality holds at `w(ψ(t))` as at `w(t)` (the trim
    /// and its basis are this pair's), and the gap as sets is at most the distance under any
    /// correspondence, so the moved pair's bound bounds this pair's gap as sets too.
    ///
    /// The grid makes the moved pair's data the same, bit for bit, for each translated copy of
    /// one pair: a translation rounds each control point by an ulp, far below `g`, so the
    /// copies' points land on the same grid points (unless one lies within that rounding of a
    /// grid line), and the moved pair's key ([`trim_bound_key`]) finds the bound an earlier
    /// copy proved. The moved pair depends only on this pair's data, so the bound is the same
    /// whether it was kept or not, and the move is made whether or not the kernel keeps a memo:
    /// the memo changes the work, never the bound.
    ///
    /// `None` for a moved pair, an offset's net or a cone apex's, a trim not within the net's
    /// knots, an `enough` that sets no step, and data whose move is not finite or rounds by
    /// more than `2 g` with the slack.
    fn on_grid(&self, enough: f64, residual: f64) -> Option<Self> {
        if self.grid_residual.is_some()
            || self.net.offset.is_some()
            || self.net.ends.apex.is_some()
            || !trim_within_knots(&self.wn, &self.net.net)
        {
            return None;
        }
        let g = trim_grid_step(enough)?;
        let &[x, y, z, w] = self.cn.pw.get(..4)? else {
            return None;
        };
        if !(w.is_finite() && w > 0.0) {
            return None;
        }
        let origin = [x / w, y / w, z / w];
        let onto = |pw: &[f64]| -> Option<Vec<f64>> {
            let mut out = Vec::new();
            out.try_reserve_exact(pw.len()).ok()?;
            for q in pw.chunks_exact(4) {
                let &[x, y, z, w] = q else {
                    return None;
                };
                if !(w.is_finite() && w > 0.0) {
                    return None;
                }
                for (c, o) in [x, y, z].into_iter().zip(origin) {
                    // (`g` is a power of two, so dividing and multiplying by it is exact; the
                    // product by a weight other than `1` rounds, and `moved_points_room`
                    // below counts it with the rest)
                    let moved = ((c / w - o) / g).round() * g * w;
                    if !moved.is_finite() {
                        return None;
                    }
                    out.push(moved);
                }
                out.push(w);
            }
            (out.len() == pw.len()).then_some(out)
        };
        let cn = NurbsCurve {
            pw: onto(&self.cn.pw)?,
            ..self.cn.clone()
        };
        let net = Nurbs {
            pw: onto(&self.net.net.pw)?,
            ..self.net.net.clone()
        };
        let [ox, oy, oz] = origin;
        let m = [
            [1.0, 0.0, 0.0, -ox],
            [0.0, 1.0, 0.0, -oy],
            [0.0, 0.0, 1.0, -oz],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let points = net.nu.checked_mul(net.nv)?;
        let dc = moved_points_room(&self.cn.pw, &cn.pw, self.cn.n, m)?;
        let ds = moved_points_room(&self.net.net.pw, &net.pw, points, m)?;
        let slack = 2.0 * g;
        let room = Ivl::from(dc) + Ivl::from(ds) + Ivl::from(self.c_slack);
        // (a NaN room is not within the slack either)
        if room
            .hi
            .partial_cmp(&slack)
            .is_none_or(std::cmp::Ordering::is_gt)
        {
            return None;
        }
        let far_from_origin = is_far_from_origin(&net);
        let net_digest = Some(net_digest(&net));
        Some(Self {
            cn,
            c_slack: slack,
            wn: self.wn.clone(),
            net: NetSurface {
                net,
                ends: self.net.ends,
                offset: None,
                far_from_origin,
                memo: Box::default(),
                def: None,
            },
            net_digest,
            grid_residual: Some(residual),
            #[cfg(test)]
            to_the_end: self.to_the_end,
        })
    }
}

/// The surface and curve of a pair moved onto the grid ([`TrimPair::on_grid`]): its net and
/// its curve data as a B-spline surface and curve, for the correspondence a fitted pair's
/// bisection takes ([`reparametrisation`]); `None` where the data make none.
fn grid_geometry(pair: &TrimPair) -> Option<(Surface, Curve)> {
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::nurbs::crv_basic::Curve as NurbCurve;
    use crate::nurbs::math::CPoint;
    use crate::nurbs::srf_basic::Surface as NurbSurface;
    let point = |q: &[f64]| match *q {
        [x, y, z, w] => Some(CPoint::new(x, y, z, w)),
        _ => None,
    };
    let net = &pair.net.net;
    let mut rows = Vec::new();
    for i in 0..net.nu {
        let mut row = Vec::new();
        for j in 0..net.nv {
            let at = i.checked_mul(net.nv)?.checked_add(j)?.checked_mul(4)?;
            row.push(point(net.pw.get(at..at.checked_add(4)?)?)?);
        }
        rows.push(row);
    }
    let surface = NurbSurface::new(rows, net.p, net.q, net.u.clone(), net.v.clone()).ok()?;
    let cn = &pair.cn;
    let points = cn
        .pw
        .chunks_exact(4)
        .map(point)
        .collect::<Option<Vec<_>>>()?;
    let curve = NurbCurve::new(points, cn.p, cn.u.clone()).ok()?;
    Some((
        Surface::from(BSplineSurface::from_nurb(surface, false)),
        Curve::from(BSplineCurve::from_nurb(curve, 3, false)),
    ))
}

/// Not upstream (#29348): the grid step [`TrimPair::on_grid`] rounds a pair onto for a bound
/// asked within `enough`: the largest power of two at most `enough / 2^14`, so the moved
/// pair's slack `2 g` is at most `enough / 8192`; `None` for an `enough` that is not a positive
/// normal float or a step that is not one.
fn trim_grid_step(enough: f64) -> Option<f64> {
    let scaled = enough * TRIM_GRID_FRACTION;
    if !(enough.is_normal() && enough > 0.0 && scaled.is_normal()) {
        return None;
    }
    // (the sign and the exponent alone: the largest power of two at most `scaled`)
    Some(f64::from_bits(scaled.to_bits() & 0xFFF0_0000_0000_0000))
}

/// [`trim_grid_step`]'s fraction of `enough`.
const TRIM_GRID_FRACTION: f64 = 1.0 / 16384.0;

/// Not upstream (#20373): [`structured_trim_gap_bound`] of a pair, the curve's slack added;
/// `None` where it does not apply or is not finite, and for an offset surface's pair (its
/// net is its base's, not the surface's: [`NetSurface::of_exact`]). `off` gives the net's own
/// distance to the surface ([`net_to_surface_bound`]), taken only where the structured bound
/// applies; `same_parameter` bounds the gap at equal parameters
/// ([`structured_trim_gap_bound_as`], #22034).
fn structured_pair_bound(
    k: &Kernel,
    cn: &NurbsCurve,
    c_slack: f64,
    wn: &NurbsCurve,
    net: &NetSurface,
    range: [f64; 2],
    same_parameter: bool,
    off: impl FnOnce() -> Result<Option<f64>>,
) -> Result<Option<f64>> {
    // (an offset's net is its base's, not the surface: no structured bound)
    if net.offset.is_some() {
        return Ok(None);
    }
    let Some(g) = structured_trim_gap_bound_as(k, cn, wn, &net.net, range, same_parameter)? else {
        return Ok(None);
    };
    // (the bound is on the net's image: the net's own distance to the surface added)
    let Some(off) = off()? else {
        return Ok(None);
    };
    Ok(net_bound_on_surface(g, c_slack, off))
}

/// `g`, a bound on a pair's gap to the image on its net, as a bound on its gap to the image
/// on the surface: the curve's slack `c_slack` and the net's own distance `off` to the
/// surface ([`net_to_surface_bound`], [`bisection_residual`]) added. `None` where the sum is
/// not finite.
fn net_bound_on_surface(g: f64, c_slack: f64, off: f64) -> Option<f64> {
    let mut bound = Ivl::from(g) + Ivl::from(c_slack);
    if off > 0.0 {
        bound = bound + Ivl::from(off);
    }
    let bound = bound.hi;
    bound.is_finite().then_some(bound)
}

/// Not upstream (#22273): [`row_piece_trim_gap_bound`] of a pair at equal parameters, with the
/// curve's slack and the net's distance to the surface added as [`structured_pair_bound`] adds
/// them; `Ok(None)` where it does not apply or is not finite, and for an offset surface's
/// pair.
///
/// # Errors
///
/// The kernel's cancelled status.
fn row_piece_pair_bound(
    k: &Kernel,
    to_surface: f64,
    cn: &NurbsCurve,
    c_slack: f64,
    wn: &NurbsCurve,
    net: &NetSurface,
    range: [f64; 2],
) -> Result<Option<f64>> {
    // (an offset's net is its base's, not the surface: no structured bound)
    if net.offset.is_some() {
        return Ok(None);
    }
    let Some(g) = row_piece_trim_gap_bound(k, cn, wn, &net.net, range)? else {
        return Ok(None);
    };
    Ok(net_bound_on_surface(g, c_slack, to_surface))
}

/// Not upstream (#20373): the bound [`trim_image_gap_bound_within`] takes at once for a trim
/// whose image has the curve's own structure ([`structured_trim_gap_bound`], the curve's slack
/// added), whatever the fit: `None` where the pair has no such structure.
///
/// # Errors
///
/// The kernel's unported and cancelled statuses.
pub fn structured_trim_image_gap_bound(
    k: &Kernel,
    surface: &Surface,
    curve: &Curve,
    uv: &Curve,
    range: [f64; 2],
) -> Result<Option<f64>> {
    let Some(p) = TrimPair::of(k, surface, curve, uv, range)? else {
        return Ok(None);
    };
    structured_pair_bound(k, &p.cn, p.c_slack, &p.wn, &p.net, range, false, || {
        net_to_surface_bound_within(k, surface, &p.net.net, nurbs_uv_box(&p.wn))
    })
}

/// Not upstream (#19910): how much farther the image of a UV trim on its surface can lie from
/// its curve after a move than `‖A‖` times the distance [`trim_image_gap_bound_within`] proves
/// before it, where `A x = L x + o` is the affine map of `m` ([`Axis2Placement::matrix`]
/// layout, `L` its upper 3x3 block, `o` its last column) and `‖A‖` is
/// [`affine_linear_norm_upper`] of `m`. `before` and `after` are `(surface, curve, trim)` of
/// the pair before and after the move, both over `range`.
///
/// The bound is `δc + δs + slack + residual`, rounded up:
/// - `δc` is the largest distance from a control point of the curve's data after the move to
///   `A` of the matching one before (enclosed), and `δs` the same for the surface's net;
/// - `slack` is the curve's own slack after the move and `residual` its net's distance to the
///   surface ([`bisection_residual`]).
///
/// Why it holds: the data before and after have the same degrees, knots and weights (checked
/// bit for bit), so at every parameter they share their rational basis, which is non-negative
/// with sum `1` for positive weights. A point of the data after the move is then within the
/// largest control point distance of `A` of the point before (`A` is affine). The trims are
/// the same data and lie within the net's knot range (their control points do), so the net is
/// evaluated by that basis and not continued past its ends. For any correspondence `t -> w(t)`,
/// `|c1(t) - n1(w)| <= δc + ‖A‖ |c0(t) - n0(w)| + δs` and the curve and surface after the
/// move are within `slack` and `residual` of their data. The proof before bounds
/// `|c0(t) - n0(w)|` for its correspondence by its bound, whose other terms are not negative.
///
/// `None` where the pair has no exact data before or after ([`TrimPair::of`]), the data's
/// structure differs, a weight is not positive, the trim changed, the net is an offset's or
/// the trim is not within its knots, or a term is not finite.
///
/// [`Axis2Placement::matrix`]: crate::geom::axis2_placement::Axis2Placement::matrix
///
/// # Errors
///
/// The kernel's unported and cancelled statuses.
#[cfg(test)]
pub(crate) fn moved_pair_room(
    k: &Kernel,
    before: (&Surface, &Curve, &Curve),
    after: (&Surface, &Curve, &Curve),
    range: [f64; 2],
    m: [[f64; 4]; 4],
) -> Result<Option<f64>> {
    Ok(moved_pair_data(k, before, after, range, m)?.map(|p| p.room))
}

/// Not upstream (#22467): the extracted before/after exact data and rounding room of a rigid
/// move's trim pair ([`moved_pair_data`]), so `cover_moved_edge` builds each [`TrimPair`]
/// once and reuses the extracted data for any pre-move or direct post-move bound it runs.
pub(crate) struct MovedTrimPair {
    room: f64,
    range: [f64; 2],
    before: TrimPair,
    after: TrimPair,
}

impl MovedTrimPair {
    /// The rounding room `δc + δs + slack + residual` of [`moved_pair_data`].
    pub(crate) const fn room(&self) -> f64 {
        self.room
    }

    /// Bounds the pair before the move using its already-extracted [`TrimPair`]. With a piece
    /// `budget`, enables endpoint short-circuiting (`collapse_unproved`), returning
    /// [`TrimBoundOutcome::BudgetStopped`] if the cap stops the bisection while all evaluated
    /// endpoints stay within `limits[0]`. `any_within_enough` is true only when the caller
    /// treats every proved bound at most `limits[0]` identically (allowing the same-parameter
    /// structured and identity-correspondence fast paths).
    pub(crate) fn bound_before(
        &self,
        k: &Kernel,
        surface: &Surface,
        curve: &Curve,
        uv: &Curve,
        floor: f64,
        limits: [f64; 2],
        budget: Option<usize>,
        any_within_enough: bool,
    ) -> Result<TrimBoundOutcome> {
        if !(floor.is_finite() && floor >= 0.0) {
            return Ok(TrimBoundOutcome::Unproved);
        }
        bound_trim_pair(
            k,
            surface,
            curve,
            uv,
            self.range,
            floor,
            limits,
            budget,
            Correspondence::Fitted,
            budget.is_some(),
            any_within_enough,
            false,
            true,
            true,
            None,
            &self.before,
        )
    }

    /// Bounds the pair after the move using its already-extracted [`TrimPair`].
    pub(crate) fn bound_after(
        &self,
        k: &Kernel,
        surface: &Surface,
        curve: &Curve,
        uv: &Curve,
        floor: f64,
        limits: [f64; 2],
        budget: Option<usize>,
        any_within_enough: bool,
    ) -> Result<TrimBoundOutcome> {
        if !(floor.is_finite() && floor >= 0.0) {
            return Ok(TrimBoundOutcome::Unproved);
        }
        bound_trim_pair(
            k,
            surface,
            curve,
            uv,
            self.range,
            floor,
            limits,
            budget,
            Correspondence::Fitted,
            budget.is_some(),
            any_within_enough,
            false,
            true,
            false,
            None,
            &self.after,
        )
    }
}

/// Extracts the before/after [`TrimPair`]s and rounding room of a move for reuse in
/// `cover_moved_edge` ([`MovedTrimPair`]).
pub(crate) fn moved_pair_data(
    k: &Kernel,
    before: (&Surface, &Curve, &Curve),
    after: (&Surface, &Curve, &Curve),
    range: [f64; 2],
    m: [[f64; 4]; 4],
) -> Result<Option<MovedTrimPair>> {
    let (s0, c0, w0) = before;
    let (s1, c1, w1) = after;
    let Some(p0) = TrimPair::of(k, s0, c0, w0, range)? else {
        return Ok(None);
    };
    let Some(p1) = TrimPair::of(k, s1, c1, w1, range)? else {
        return Ok(None);
    };
    if p0.wn != p1.wn || p0.net.offset.is_some() || p1.net.offset.is_some() {
        return Ok(None);
    }
    let (a0, a1) = (&p0.cn, &p1.cn);
    if a0.p != a1.p || a0.n != a1.n || a0.u != a1.u {
        return Ok(None);
    }
    let (n0, n1) = (&p0.net.net, &p1.net.net);
    if n0.p != n1.p || n0.q != n1.q || n0.nu != n1.nu || n0.nv != n1.nv || n0.u != n1.u {
        return Ok(None);
    }
    if n0.v != n1.v || !trim_within_knots(&p1.wn, n1) {
        return Ok(None);
    }
    let Some(count) = n0.nu.checked_mul(n0.nv) else {
        return Ok(None);
    };
    let (Some(dc), Some(ds)) = (
        moved_points_room(&a0.pw, &a1.pw, a0.n, m),
        moved_points_room(&n0.pw, &n1.pw, count, m),
    ) else {
        return Ok(None);
    };
    // (#20643: the cone residual windowed to the trim's UV box, as the trim-image bound takes it)
    let Some(residual) = bisection_residual(k, s1, &p1.net, nurbs_uv_box(&p1.wn))? else {
        return Ok(None);
    };
    let room = Ivl::from(dc) + Ivl::from(ds) + Ivl::from(p1.c_slack) + Ivl::from(residual);
    if !room.hi.is_finite() {
        return Ok(None);
    }
    Ok(Some(MovedTrimPair {
        room: room.hi,
        range,
        before: p0,
        after: p1,
    }))
}

/// Not upstream (tangency-labs/solidcraft#34228): a bound, up to rounding, on how far a curve and a
/// surface after a move of matrix `m` lie from the exact image of the ones before it, at equal
/// parameters, over `range` and over the UV trim `uv`, which is on both surfaces: the larger of
/// the curve's and the surface's. `None` where the two have other knots, degrees or weights, or
/// a part is not enclosed.
///
/// Surfaces: with the nets' knots and weights equal, both nets have at each parameter one
/// rational basis, so the net after is within the largest control point distance
/// ([`moved_points_room`]) of the image of the net before. (The trim's own rounding, a line's,
/// moves the point on both nets alike.) Each surface lies within its residual
/// ([`bisection_residual`]) of its net, and both residuals are counted, but for two cylinders,
/// cones, spheres or tori of the same radii and semi-angle ([`same_analytic_shape`]): their
/// point is one function of those numbers and of the net's parametrisation in the frame that
/// the move carries over, so it lies off the net alike before and after, and only what the
/// bound after exceeds the bound before by is counted. Their evaluations round differently in
/// the two frames, by some ulps of the coordinates, and that is not counted: for these surfaces
/// the room says which trims are worth keeping and proves nothing of them. What a kept trim
/// covers is proved on the data after the move (`cover_moved_trims`).
///
/// Curves: the same by their control points, with what each lies off its data. Two lines are
/// taken at the ends of `range` instead, because a line's data may span a domain far longer than
/// its edge, whose ends round by far more than the edge does. The exact lines are affine in the
/// parameter, and so is the difference of one and the image of the other, whose length is then
/// at most the larger of its values at the two ends ([`moved_line_point_room`]).
///
/// # Errors
///
/// The kernel's unported and cancelled statuses.
pub(crate) fn moved_pair_image_room(
    k: &Kernel,
    before: (&Surface, &Curve),
    after: (&Surface, &Curve),
    uv: &Curve,
    range: [f64; 2],
    m: [[f64; 4]; 4],
) -> Result<Option<f64>> {
    use crate::curve::curve::CurveKind;
    let [lo, hi] = range;
    if !(lo.is_finite() && hi.is_finite() && lo < hi) {
        return Ok(None);
    }
    k.check_cancelled(OP)?;
    let ((s0, c0), (s1, c1)) = (before, after);
    let Some(norm) = affine_linear_norm_upper(m).map(Ivl::from) else {
        return Ok(None);
    };
    let curve = if let (CurveKind::Line(_), CurveKind::Line(_)) = (c0.kind(), c1.kind()) {
        let mut worst = 0.0_f64;
        for t in range {
            let Some(room) = moved_line_point_room(k, c0, c1, t, norm, m)? else {
                return Ok(None);
            };
            worst = worst.max(room);
        }
        worst
    } else {
        let (Some((a0, e0)), Some((a1, e1))) =
            (exact_curve_data(c0, false)?, exact_curve_data(c1, false)?)
        else {
            return Ok(None);
        };
        if a0.p != a1.p || a0.n != a1.n || a0.u != a1.u {
            return Ok(None);
        }
        let Some(points) = moved_points_room(&a0.pw, &a1.pw, a0.n, m) else {
            return Ok(None);
        };
        (Ivl::from(points) + norm * Ivl::from(e0) + Ivl::from(e1)).hi
    };
    let Some((wn, _)) = exact_curve_data(uv, true)? else {
        return Ok(None);
    };
    let mut probes = Vec::new();
    for i in 0..TRIM_PROBES {
        let t = if i + 1 == TRIM_PROBES {
            hi
        } else {
            lo + (hi - lo) * (i as f64) / ((TRIM_PROBES - 1) as f64)
        };
        let p = uv.evaluate_point(k, t)?;
        probes.push(Point2::new(p.x, p.y));
    }
    let (Some(net0), Some(net1)) = (
        NetSurface::of_exact(k, s0, &probes)?,
        NetSurface::of_exact(k, s1, &probes)?,
    ) else {
        return Ok(None);
    };
    let (n0, n1) = (&net0.net, &net1.net);
    if net0.offset.is_some()
        || net1.offset.is_some()
        || (n0.p, n0.q, n0.nu, n0.nv) != (n1.p, n1.q, n1.nu, n1.nv)
        || n0.u != n1.u
        || n0.v != n1.v
        || !trim_within_knots(&wn, n1)
    {
        return Ok(None);
    }
    let Some(net) = n0
        .nu
        .checked_mul(n0.nv)
        .and_then(|count| moved_points_room(&n0.pw, &n1.pw, count, m))
    else {
        return Ok(None);
    };
    let window = nurbs_uv_box(&wn);
    let (Some(r0), Some(r1)) = (
        bisection_residual(k, s0, &net0, window)?,
        bisection_residual(k, s1, &net1, window)?,
    ) else {
        return Ok(None);
    };
    let (r0, r1) = (Ivl::from(r0), Ivl::from(r1));
    let off_net = if same_analytic_shape(s0, s1) {
        Ivl::from((r1 - r0).hi.max(0.0))
    } else {
        norm * r0 + r1
    };
    let surface = Ivl::from(net) + off_net;
    let room = surface.hi.max(curve);
    Ok(room.is_finite().then_some(room))
}

/// Whether `a` and `b` are both cylinders, cones, spheres or tori, of the same radii and
/// semi-angle to the last bit. A cone's semi-angle may have the other sign: a mirrored frame's
/// axis runs against the image of the old one.
fn same_analytic_shape(a: &Surface, b: &Surface) -> bool {
    use crate::surface::implicit::AnalyticSupport as Support;
    let same = |x: f64, y: f64| x.to_bits() == y.to_bits();
    match (Support::of(a), Support::of(b)) {
        (Some(Support::Cylinder { radius: x, .. }), Some(Support::Cylinder { radius: y, .. }))
        | (Some(Support::Sphere { radius: x, .. }), Some(Support::Sphere { radius: y, .. })) => {
            same(x, y)
        }
        (
            Some(Support::Cone {
                base_radius: x,
                semi_angle_deg: ax,
                ..
            }),
            Some(Support::Cone {
                base_radius: y,
                semi_angle_deg: ay,
                ..
            }),
        ) => same(x, y) && same(ax.abs(), ay.abs()),
        (
            Some(Support::Torus {
                major_radius: x,
                minor_radius: mx,
                ..
            }),
            Some(Support::Torus {
                major_radius: y,
                minor_radius: my,
                ..
            }),
        ) => same(x, y) && same(mx, my),
        _ => false,
    }
}

/// [`moved_pair_image_room`]'s distance at `t` between the exact line `c1` and the image by `m`
/// (of norm at most `norm`) of the exact line `c0`, enclosed; `None` where an end is not.
fn moved_line_point_room(
    k: &Kernel,
    c0: &Curve,
    c1: &Curve,
    t: f64,
    norm: Ivl,
    m: [[f64; 4]; 4],
) -> Result<Option<f64>> {
    let (q0, q1) = (c0.evaluate_point(k, t)?, c1.evaluate_point(k, t)?);
    let (Some(e0), Some(e1)) = (c0.point_error_bound(t), c1.point_error_bound(t)) else {
        return Ok(None);
    };
    let Some(points) = moved_points_room(&[q0.x, q0.y, q0.z, 1.0], &[q1.x, q1.y, q1.z, 1.0], 1, m)
    else {
        return Ok(None);
    };
    let slack = Ivl::from(3.0).sqrt() * (norm * Ivl::from(e0) + Ivl::from(e1));
    Ok(Some((Ivl::from(points) + slack).hi))
}

/// Not upstream (#19910): an upper bound on the spectral norm of the upper 3x3 block `L` of
/// `m` ([`moved_pair_data`]): `‖L‖² = λmax(LᵀL) <= 1 + ‖LᵀL - I‖`, and the spectral norm of
/// the symmetric `LᵀL - I` is at most its Frobenius norm, enclosed. `None` unless finite.
pub(crate) fn affine_linear_norm_upper(m: [[f64; 4]; 4]) -> Option<f64> {
    let [[a, b, c, _], [d, e, f, _], [g, h, i, _], _] = m;
    let col = |x: f64, y: f64, z: f64| V3 {
        x: Ivl::from(x),
        y: Ivl::from(y),
        z: Ivl::from(z),
    };
    let (x, y, z) = (col(a, d, g), col(b, e, h), col(c, f, i));
    let one = Ivl::from(1.0);
    let sq = |v: Ivl| {
        let m = Ivl::from(v.mag());
        m * m
    };
    let diagonal = sq(dot(x, x) - one) + sq(dot(y, y) - one) + sq(dot(z, z) - one);
    let off = sq(dot(x, y)) + sq(dot(x, z)) + sq(dot(y, z));
    let frobenius = (diagonal + Ivl::from(2.0) * off).sqrt();
    let norm = (one + Ivl::from(frobenius.hi)).sqrt().hi;
    norm.is_finite().then_some(norm)
}

/// The largest distance from a homogeneous control point of `after` to the affine map of `m`
/// ([`moved_pair_data`]) of the matching one of `before`, enclosed; `None` unless both hold
/// `count` points with equal positive weights and every distance is finite.
fn moved_points_room(before: &[f64], after: &[f64], count: usize, m: [[f64; 4]; 4]) -> Option<f64> {
    let [r0, r1, r2, _] = m;
    let row = |r: [f64; 4], p: V3<Ivl>| {
        let [a, b, c, o] = r;
        Ivl::from(a) * p.x + Ivl::from(b) * p.y + Ivl::from(c) * p.z + Ivl::from(o)
    };
    if before.len() != count.checked_mul(4)? || after.len() != before.len() {
        return None;
    }
    let mut worst = 0.0_f64;
    for (q0, q1) in before.chunks_exact(4).zip(after.chunks_exact(4)) {
        let (&[x0, y0, z0, w0], &[x1, y1, z1, w1]) = (q0, q1) else {
            return None;
        };
        // (the same weights give the same rational basis before and after)
        if w0.to_bits() != w1.to_bits() {
            return None;
        }
        let p0 = point_of([x0, y0, z0, w0])?;
        let p1 = point_of([x1, y1, z1, w1])?;
        let moved = V3 {
            x: row(r0, p0),
            y: row(r1, p0),
            z: row(r2, p0),
        };
        worst = worst.max(norm_upper(minus(p1, moved))?);
    }
    Some(worst)
}

/// Whether every control point of the trim data `wn` lies within the knot range of `net` in
/// `u` and `v` (enclosed), so the trim's image is evaluated within the net's knots
/// ([`moved_pair_data`]).
fn trim_within_knots(wn: &NurbsCurve, net: &Nurbs) -> bool {
    let (Some(&u0), Some(&u1), Some(&v0), Some(&v1)) = (
        net.u.get(net.p),
        net.u.get(net.nu),
        net.v.get(net.q),
        net.v.get(net.nv),
    ) else {
        return false;
    };
    // (`lo <= x / w <= hi` for a positive weight `w` is `lo w <= x <= hi w`, decided exactly: a
    // trim on the net's edge, as a sphere's seam trims are, lies on it, where an enclosed
    // quotient may round past it)
    let within = |x: f64, w: f64, lo: f64, hi: f64| {
        use crate::geom::expansion::{product, sign, sub};
        let (Some(l), Some(h)) = (product(lo, w), product(hi, w)) else {
            return false;
        };
        sign(&sub(&[x], &l)) >= 0 && sign(&sub(&h, &[x])) >= 0
    };
    wn.pw.chunks_exact(4).all(|q| {
        let &[x, y, _, w] = q else {
            return false;
        };
        [x, y, w, u0, u1, v0, v1].iter().all(|c| c.is_finite())
            && w > 0.0
            && within(x, w, u0, u1)
            && within(y, w, v0, v1)
    })
}

/// [`trim_image_gap_bound_up_to`] for a caller that also takes any bound at most `enough` as
/// it comes: a piece whose bound (with the curve's slack) is at most `enough` is not cut
/// further. The bound is still a proved bound, but where it is at most `enough` it may be any
/// value up to `enough` rather than the tightest the bisection reaches; whether it is at most
/// `enough` is answered as by [`trim_image_gap_bound_up_to`] wherever that one stays within its
/// piece budget (pruned pieces leave the budget to the others, which can only tighten it).
/// An `enough` of `f64::NEG_INFINITY` is [`trim_image_gap_bound_up_to`].
///
/// `budget` caps the bisection's pieces as for [`bisect`]: `None` is the whole budget, with a
/// piece still open at its end bounded as it stands; with a cap, which holds only while the
/// bound may still be at most `enough`, a gap the cap stops is not enclosed, and pieces within
/// the largest end value close as they stand.
///
/// # Errors
///
/// The kernel's unported and cancelled statuses.
pub fn trim_image_gap_bound_within(
    k: &Kernel,
    surface: &Surface,
    curve: &Curve,
    uv: &Curve,
    range: [f64; 2],
    floor: f64,
    [enough, over]: [f64; 2],
    budget: Option<usize>,
) -> Result<Option<f64>> {
    trim_gap_bound_with(
        k,
        surface,
        curve,
        uv,
        range,
        floor,
        [enough, over],
        budget,
        Correspondence::Fitted,
        false,
        false,
        false,
        None,
    )
}

/// [`trim_image_gap_bound_within`] for internal callers that treat every proved bound at most
/// `enough` identically (such as [`crate::topology::edgeuse::p3::trim_deviation_bound`]): when
/// `enough > 0.0`, enables same-parameter structured proofs (`end_row` / `row_piece_pair_bound`,
/// closing `BallPatch` and iso-curve trims without bisection) and the budgeted identity
/// correspondence before fitting a dense Hermite `ψ`. When `enough <= 0.0`, matches
/// [`trim_image_gap_bound_within`] bit for bit. With `leap`, near the origin too a pass capped
/// at the target runs first and leaps ([`bisect_core`]): its bound is a different number at
/// most `enough`, so only for a caller that never reads such a bound's value (one raising a
/// tolerance only past `enough`), not one that lowers a raise to it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn trim_image_gap_bound_within_any(
    k: &Kernel,
    surface: &Surface,
    curve: &Curve,
    uv: &Curve,
    range: [f64; 2],
    floor: f64,
    [enough, over]: [f64; 2],
    budget: Option<usize>,
    leap: bool,
) -> Result<Option<f64>> {
    trim_gap_bound_with(
        k,
        surface,
        curve,
        uv,
        range,
        floor,
        [enough, over],
        budget,
        Correspondence::Fitted,
        enough.is_finite() && enough > 0.0,
        leap,
        false,
        None,
    )
}

/// Not upstream: [`trim_image_gap_bound_within_any`] for a caller that may have no use for a
/// bound past `enough`: `needed` is asked once the image is seen past it, and where it says no,
/// the image is not bounded further (`None`). Where it says yes, the bound is the same number.
///
/// # Errors
///
/// The kernel's unported and cancelled statuses, and those of `needed`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn trim_image_gap_bound_if_needed(
    k: &Kernel,
    surface: &Surface,
    curve: &Curve,
    uv: &Curve,
    range: [f64; 2],
    floor: f64,
    enough: f64,
    budget: usize,
    needed: Needed<'_>,
) -> Result<Option<f64>> {
    trim_gap_bound_with(
        k,
        surface,
        curve,
        uv,
        range,
        floor,
        [enough, f64::INFINITY],
        Some(budget),
        Correspondence::Fitted,
        enough.is_finite() && enough > 0.0,
        false,
        false,
        Some(needed),
    )
}

/// Not upstream: whether the trim's image is proved within `tol` of the curve, for a caller
/// that asks nothing else of the bound. It is `matches!(b, Some(b) if b <= tol)` for the `b` of
/// [`trim_image_gap_bound_within_any`] with `[tol; 2]` and no budget, without bisecting a trim
/// whose image lies past `tol` at a parameter ([`gap_shown_past`]): no bound of it is within
/// `tol`.
///
/// # Errors
///
/// The kernel's unported and cancelled statuses.
pub(crate) fn trim_image_gap_within(
    k: &Kernel,
    surface: &Surface,
    curve: &Curve,
    uv: &Curve,
    range: [f64; 2],
    floor: f64,
    tol: f64,
) -> Result<bool> {
    let bound = trim_gap_bound_with(
        k,
        surface,
        curve,
        uv,
        range,
        floor,
        [tol, tol],
        None,
        Correspondence::Fitted,
        tol.is_finite() && tol > 0.0,
        false,
        true,
        None,
    )?;
    Ok(bound.is_some_and(|b| b <= tol))
}

/// Not upstream (WR-450, #18923): a proved upper bound on the same-parameter gap
/// `sup |C(t) - S(W(t))|` over `t` in `range`, for the curve `curve` (`C`), its UV trim `uv`
/// (`W`) and `surface` (`S`): how far the trim's image at each parameter is from the curve's
/// point at that same parameter. It is [`trim_image_gap_bound_within`]'s bisection with `ψ`
/// the identity (degree 1 from `(lo, lo)` to `(hi, hi)`, its evaluation enclosed as any `ψ`'s),
/// so it also counts how far the two parameters slip along the curve: the bound for a trim
/// that is to stand where the edge's parameter pairs it with its other trims (both faces'
/// trims evaluated at one edge parameter, as a volume enclosure's strips and a vertex's
/// sectors take them), which a Hausdorff bound does not give (fillet1019's corner round
/// extended for a defeature: a trim within 4.2e-4 of its edge as a curve, 5.9e-3 from it at
/// equal parameters). The gap it bounds is at least the trim's distance from the curve as a
/// set, which [`trim_image_gap_bound_within`] bounds (the two computed bounds need not be
/// ordered). As there, a trim whose image has the curve's own structure is bounded by the
/// control points at once where that bound is at most `enough` (#22034), here at equal
/// parameters (`structured_trim_gap_bound_as`). `floor`,
/// `enough`, `over` and `budget` mean what they mean there. `None` only where the pair has no
/// exact data (a surface with no exact net at the trim, a curve without exact data, a UV
/// line, whose rounding moves its parameters, a range outside either curve's domain) or the
/// floor is not finite; a pair with exact data whose gap it does not enclose (a net whose
/// own distance from the surface is not enclosed among them, a bisection that does not
/// enclose a piece, or a slack that is not finite) gets `Some(f64::INFINITY)`, since nothing
/// proves that gap.
///
/// # Errors
///
/// The kernel's unported and cancelled statuses.
pub fn trim_same_parameter_gap_bound_within(
    k: &Kernel,
    surface: &Surface,
    curve: &Curve,
    uv: &Curve,
    range: [f64; 2],
    floor: f64,
    [enough, over]: [f64; 2],
    budget: Option<usize>,
) -> Result<Option<f64>> {
    trim_gap_bound_with(
        k,
        surface,
        curve,
        uv,
        range,
        floor,
        [enough, over],
        budget,
        Correspondence::SameParameter,
        false,
        false,
        false,
        None,
    )
}

/// Not upstream (#17740): [`trim_same_parameter_gap_bound_within`] for a caller that takes a
/// proved bound within `floor` of the gap as readily as the tightest one: first the composed
/// bound ([`composed_trim_gap_bound`], for a curve, a trim and a net of any clamped knots: an
/// arc and its trim on a turned part's cylinder, cone or plane, an edge on a fitted spline
/// surface), each piece's ratio refined ([`refined_ratio_bound`]) down to
/// `enough` or to within `floor` of the largest gap its parts' ends show, the curve's slack
/// and the net's distance to the surface added as [`structured_pair_bound`] adds them. Where
/// that bound is at most `enough` it is the answer, as [`trim_same_parameter_gap_bound_within`]
/// takes any bound at most `enough`; so is one past it, at most `over`, that is within `floor`
/// of a gap the parts' ends show, less those same slacks (#36256: the bisection
/// stops within the larger of `floor` and [`CLOSE_RELATIVE`] of the gap). The gap shown may be
/// under `enough` then (#37028): a trim is fitted to the zone it is proved against, so its largest
/// gap can lie nearer to `enough` than the roundings of any bound on it (5e-12 mm against 1e-11 on
/// a cone of radius 1200; the bisection left such a rim without a bound after 32,761 pieces). That
/// is for a caller with room for the bound, `over` more than `floor` past `enough`. A gap
/// shown past `over` is infinite, as there. Elsewhere (no such structure, or a bound that has not closed)
/// the answer is [`trim_same_parameter_gap_bound_within`]'s, with [`MAX_PIECES`] as its budget.
/// The composed bound costs a few polynomial products per piece, where the bisection
/// evaluates the pair's derivatives on hundreds of pieces for a gap near `enough`.
///
/// # Errors
///
/// The kernel's unported and cancelled statuses.
pub fn trim_same_parameter_gap_bound_near(
    k: &Kernel,
    surface: &Surface,
    curve: &Curve,
    uv: &Curve,
    range: [f64; 2],
    floor: f64,
    [enough, over]: [f64; 2],
) -> Result<Option<f64>> {
    if floor.is_finite() && floor >= 0.0 && enough.is_finite() && !over.is_nan() {
        if let Some(pair) = TrimPair::of(k, surface, curve, uv, range)? {
            if pair.net.offset.is_none() {
                if let Some(off) =
                    bisection_residual(k, surface, &pair.net, nurbs_uv_box(&pair.wn))?
                {
                    // (the slacks are added to the net's bound and taken off the gap it shows)
                    let slack = Ivl::from(pair.c_slack) + Ivl::from(off);
                    let refine = Refine {
                        target: (Ivl::from(enough) - slack).lo,
                        floor: (Ivl::from(floor) - slack - slack).lo,
                        pieces: NEAR_RATIO_PIECES,
                    };
                    let composed = composed_trim_gap_bound_with(
                        k,
                        &pair.cn,
                        &pair.wn,
                        &pair.net.net,
                        range,
                        Some(refine),
                    )?;
                    let answer = composed
                        .and_then(|g| near_answer(g, [pair.c_slack, off], floor, [enough, over]));
                    if answer.is_some() {
                        return Ok(answer);
                    }
                }
            }
        }
    }
    // (the whole piece limit as a budget: the same bound, but a piece that cannot widen it is not
    // cut on to a thousandth of its own gap)
    trim_same_parameter_gap_bound_within(
        k,
        surface,
        curve,
        uv,
        range,
        floor,
        [enough, over],
        Some(MAX_PIECES),
    )
}

/// Not upstream (#36256): what [`trim_same_parameter_gap_bound_near`] answers from the composed
/// bound of a pair's data, `None` where the bisection has to: the curve's slack and the net's
/// distance to the surface are added to the bound and taken off the gap it shows.
fn near_answer(
    composed: ComposedGap,
    [c_slack, off]: [f64; 2],
    floor: f64,
    [enough, over]: [f64; 2],
) -> Option<f64> {
    let bound = net_bound_on_surface(composed.bound, c_slack, off)?;
    let shown = Ivl::from(composed.shown) - Ivl::from(c_slack) - Ivl::from(off);
    if shown.lo > over {
        return Some(f64::INFINITY);
    }
    // (a bound past `over` is of no use to the caller: the bisection may still prove one under it.
    // Nor is one past `enough` for a gap that may be under it, where `over` leaves it no room: the
    // caller asks yes or no against one limit, with a line's slack taken off one and added to the
    // other, and only the bisection may still say yes)
    let undecided = shown.lo <= enough;
    let room = (Ivl::from(over) - Ivl::from(enough)).lo > floor;
    let closed = bound <= over && (Ivl::from(bound) - shown).hi <= floor && (room || !undecided);
    (bound <= enough || closed).then_some(bound)
}

/// How [`trim_gap_bound_with`] pairs the curve's parameter with the trim's.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Correspondence {
    /// The fitted reparametrisation [`reparametrisation`] (a Hausdorff bound: the parameters
    /// may slip along the curve), with the structured bound tried as well, and the identity
    /// for a pair of degree 1.
    Fitted,
    /// The identity: the gap at equal parameters.
    SameParameter,
}

/// Endpoint enclosure of an affine curve `E(t)` over `[lo, hi]` together with a
/// per-coordinate upper bound `eval_err` on `|E_comp(t) - E(t)|` valid for all `t` in `[lo, hi]`.
#[derive(Clone, Copy)]
pub(super) struct AffineCurveEndpoints {
    pub(super) exact: [V3<Ivl>; 2],
    pub(super) eval_err: [f64; 3],
}

/// Outward-rounded endpoint enclosure of a bounded analytic [`Line`] over `[lo, hi]`.
///
/// On a bounded line with nonzero NURB length, the exact analytic point `E(t) = P + s_exact(t) *
/// scale * V` is strictly affine in `t`. At each endpoint `t_i`, `point_coordinate_errors(t_i)`
/// bounds `|evaluate_point(t_i)_k - E_k(t_i)|`, and for every `t` in `[lo, hi]` the computed STEP
/// parameter satisfies `|s(t)| <= (m + 2 d_m) / (1 - alpha)` where `m = max(|s(lo)|, |s(hi)|)`,
/// `d_m = max(ds(lo), ds(hi))`, and `alpha = gamma_8 * (1 + gamma_2)`. Hence every coordinate's
/// evaluation error over `[lo, hi]` is bounded by `(1 + 32 * EPSILON) * max(e_lo[k], e_hi[k])`.
fn affine_line_endpoints(l: &Line, range: [f64; 2], is_2d: bool) -> Option<AffineCurveEndpoints> {
    if !l.is_bounded() {
        return None;
    }
    affine_any_line_endpoints(l, range, is_2d)
}

/// [`affine_line_endpoints`] of any line, an unbounded one too (an imported straight edge's):
/// its STEP parameter is `t` or `-t`, exactly, so the bound holds with `d_m = 0`.
fn affine_any_line_endpoints(
    l: &Line,
    [lo, hi]: [f64; 2],
    is_2d: bool,
) -> Option<AffineCurveEndpoints> {
    if !(lo.is_finite() && hi.is_finite() && lo < hi) {
        return None;
    }
    let dom = l.natural_interval();
    let dom_len = dom.length();
    if !(dom.min().is_finite()
        && dom.max().is_finite()
        && dom.min() < dom.max()
        && dom_len.is_finite()
        && !crate::geom::tol::is_zero(dom_len)
        && dom.min() <= lo
        && hi <= dom.max())
    {
        return None;
    }
    let anal = l.canonical_unit().domain;
    if !(anal.min().is_finite()
        && anal.max().is_finite()
        && anal.length().is_finite()
        && anal.length() >= 0.0)
    {
        return None;
    }
    let q0 = l.evaluate_point(lo);
    let q1 = l.evaluate_point(hi);
    let mut e0 = l.point_coordinate_errors(lo)?;
    let mut e1 = l.point_coordinate_errors(hi)?;
    if !(q0.x.is_finite()
        && q0.y.is_finite()
        && q0.z.is_finite()
        && q1.x.is_finite()
        && q1.y.is_finite()
        && q1.z.is_finite()
        && e0.iter().all(|&e| e.is_finite() && e >= 0.0)
        && e1.iter().all(|&e| e.is_finite() && e >= 0.0))
    {
        return None;
    }
    if is_2d {
        e0[2] = 0.0;
        e1[2] = 0.0;
    }
    let z0 = if is_2d { 0.0 } else { q0.z };
    let z1 = if is_2d { 0.0 } else { q1.z };
    let end_box = |p: [f64; 3], e: [f64; 3]| -> Option<V3<Ivl>> {
        let v = V3 {
            x: Ivl::from(p[0]) + Ivl::new(-e[0], e[0]),
            y: Ivl::from(p[1]) + Ivl::new(-e[1], e[1]),
            z: Ivl::from(p[2]) + Ivl::new(-e[2], e[2]),
        };
        (v.x.is_finite() && v.y.is_finite() && v.z.is_finite()).then_some(v)
    };
    let exact = [
        end_box([q0.x, q0.y, z0], e0)?,
        end_box([q1.x, q1.y, z1], e1)?,
    ];
    let grow = Ivl::from(1.0 + 32.0 * f64::EPSILON);
    let bound_err = |a: f64, b: f64| -> Option<f64> {
        let m = a.max(b);
        if m == 0.0 {
            return Some(0.0);
        }
        let hi_err = (Ivl::from(m) * grow).hi;
        (hi_err.is_finite() && hi_err >= 0.0).then_some(hi_err)
    };
    let eval_err = [
        bound_err(e0[0], e1[0])?,
        bound_err(e0[1], e1[1])?,
        bound_err(e0[2], e1[2])?,
    ];
    Some(AffineCurveEndpoints { exact, eval_err })
}

/// Outward-rounded endpoint enclosure of a clamped 2-control-point degree-1 polynomial
/// [`BSplineCurve`] over `[lo, hi]`.
fn affine_bspline_endpoints(
    bs: &BSplineCurve,
    [lo, hi]: [f64; 2],
    is_2d: bool,
) -> Option<AffineCurveEndpoints> {
    use crate::nurbs::math::{NOW, NOZ};

    if !(lo.is_finite() && hi.is_finite() && lo < hi) {
        return None;
    }
    let nurb = bs.gw_nurb()?;
    if nurb.degree() != 1 {
        return None;
    }
    let [c0, c1] = nurb.cpts() else {
        return None;
    };
    let [k0, k0b, k1a, k1] = *nurb.knots() else {
        return None;
    };
    if !(k0.is_finite()
        && k1.is_finite()
        && k0 == k0b
        && k1a == k1
        && k0 < k1
        && k0 <= lo
        && hi <= k1)
    {
        return None;
    }
    // Reject knot spans whose interior basis denominator can fall at or below `EFF_ZERO_SQ`
    // (`basis_eval_into` rejects those spans even when endpoints return control points directly).
    let knot_scale = k0.abs().max(k1.abs());
    let min_den = (Ivl::from(crate::math::EFF_ZERO_SQ)
        + Ivl::from(4.0 * f64::EPSILON) * Ivl::from(knot_scale))
    .hi;
    let den = Ivl::from(k1) - Ivl::from(k0);
    if !(min_den.is_finite() && den.lo > min_den && den.hi.is_finite()) {
        return None;
    }
    let rational = nurb.is_rational();
    let extract = |cp: &crate::nurbs::math::CPoint| -> Option<[f64; 3]> {
        if (cp.w != NOW) != rational || (rational && cp.w != 1.0) {
            return None;
        }
        let z = if is_2d || cp.z == NOZ { 0.0 } else { cp.z };
        (cp.x.is_finite() && cp.y.is_finite() && z.is_finite()).then_some([cp.x, cp.y, z])
    };
    let p0 = extract(c0)?;
    let p1 = extract(c1)?;
    let eval_at = |t: f64| -> Option<V3<Ivl>> {
        if t == k0 {
            return Some(V3 {
                x: Ivl::from(p0[0]),
                y: Ivl::from(p0[1]),
                z: Ivl::from(p0[2]),
            });
        }
        if t == k1 {
            return Some(V3 {
                x: Ivl::from(p1[0]),
                y: Ivl::from(p1[1]),
                z: Ivl::from(p1[2]),
            });
        }
        let w0 = (Ivl::from(k1) - Ivl::from(t)) / den;
        let w1 = (Ivl::from(t) - Ivl::from(k0)) / den;
        let lerp = |a: f64, b: f64| {
            if a == b {
                Ivl::from(a)
            } else {
                w0 * Ivl::from(a) + w1 * Ivl::from(b)
            }
        };
        let v = V3 {
            x: lerp(p0[0], p1[0]),
            y: lerp(p0[1], p1[1]),
            z: lerp(p0[2], p1[2]),
        };
        (v.x.is_finite() && v.y.is_finite() && v.z.is_finite()).then_some(v)
    };
    // Per-coordinate rounding bound for degree-1 `crv_eval` (`basis_eval_into` + linear
    // combination):
    // - non-rational: `n0, n1` have relative error <= gamma(4), weighted sum adds <= gamma(2),
    //   total <= gamma(6) * max(|p0_i|, |p1_i|) < 4 * eps * max(|p0_i|, |p1_i|).
    // - rational (`w == 1`): dividing by `fl(n0 + n1)` adds <= gamma(6), total <= gamma(13) <
    //   8 * eps * max(|p0_i|, |p1_i|).
    // Encloses interior rounding (including large-offset and opposite-sign cancellation) while
    // keeping exact endpoint enclosures separate and far-from-origin bounds tight.
    let err_factor = if rational {
        8.0 * f64::EPSILON
    } else {
        4.0 * f64::EPSILON
    };
    let coord_err = |a: f64, b: f64| -> Option<f64> {
        let m = a.abs().max(b.abs());
        if m == 0.0 {
            return Some(0.0);
        }
        let e = (Ivl::from(err_factor) * Ivl::from(m) + Ivl::from(f64::MIN_POSITIVE)).hi;
        (e.is_finite() && e >= 0.0).then_some(e)
    };
    let eval_err = [
        coord_err(p0[0], p1[0])?,
        coord_err(p0[1], p1[1])?,
        if is_2d { 0.0 } else { coord_err(p0[2], p1[2])? },
    ];
    Some(AffineCurveEndpoints {
        exact: [eval_at(lo)?, eval_at(hi)?],
        eval_err,
    })
}

/// A clamped polynomial [`BSplineCurve`] of any degree over `[lo, hi]` as its chord `L`, from its
/// first control point to its last over its whole knot range, and per coordinate how far the
/// computed curve comes off that chord at the same parameter: a straight edge stored as a fitted
/// spline is its chord but for the fit. `None` where that is more than `most` in a coordinate, and
/// for a curve that is rational, not clamped, or has a knot span the evaluation refuses.
///
/// `L` is affine, so it is the spline of `C`'s own knots whose control points are `L(g_i)`, with
/// `g_i` the mean of the `p` knots after the `i`-th (its Greville abscissa). `C - L` is then the
/// spline of the control points `c_i - L(g_i)`. The basis functions are not negative and add up to
/// one, so no coordinate of it is larger than the largest of theirs, anywhere on the range.
///
/// Rounding of `crv_eval` at degree `p`, with `u` half of `EPSILON`: a step of `basis_eval_into`
/// takes two knot differences (`u` each), their sum, a division, a product and a sum of terms that
/// are not negative, at most `6 u` a degree. The products with the control points and their sum add
/// `(p + 2) u`. In all `(7 p + 2) u`, less than the `(8 p + 8) u` taken here, times the largest
/// coordinate of a control point.
fn chord_of_bspline(
    bs: &BSplineCurve,
    [lo, hi]: [f64; 2],
    most: f64,
) -> Option<AffineCurveEndpoints> {
    use crate::nurbs::math::{NOW, NOZ};

    if !(lo.is_finite() && hi.is_finite() && lo < hi) {
        return None;
    }
    let nurb = bs.gw_nurb()?;
    let (p, points, knots) = (nurb.degree(), nurb.cpts(), nurb.knots());
    if p == 0 || nurb.is_rational() || points.len() <= p || knots.len() != points.len() + p + 1 {
        return None;
    }
    let (&a, &b) = (knots.first()?, knots.last()?);
    let clamped = knots.get(..=p)?.iter().all(|&k| k == a)
        && knots.get(points.len()..)?.iter().all(|&k| k == b);
    if !(a.is_finite() && b.is_finite() && a < b && clamped && a <= lo && hi <= b) {
        return None;
    }
    // (the evaluation refuses a knot difference at or below `EFF_ZERO_SQ`; see `affine_bspline_endpoints`)
    let scale = Ivl::from(4.0 * f64::EPSILON) * Ivl::from(a.abs().max(b.abs()));
    let least = (Ivl::from(crate::math::EFF_ZERO_SQ) + scale).hi;
    let spans = knots.windows(2).all(|w| match *w {
        [k, l] => k == l || (Ivl::from(l) - Ivl::from(k)).lo > least,
        _ => false,
    });
    if !(least.is_finite() && spans) {
        return None;
    }
    let point = |c: &crate::nurbs::math::CPoint| -> Option<[f64; 3]> {
        let z = if c.z == NOZ { 0.0 } else { c.z };
        (c.w == NOW && c.x.is_finite() && c.y.is_finite() && z.is_finite()).then_some([c.x, c.y, z])
    };
    let (first, last) = (point(points.first()?)?, point(points.last()?)?);
    let long = Ivl::from(b) - Ivl::from(a);
    let chord = |t: Ivl| -> [Ivl; 3] {
        let (from, to) = ((Ivl::from(b) - t) / long, (t - Ivl::from(a)) / long);
        std::array::from_fn(|i| match (first.get(i), last.get(i)) {
            (Some(&p), Some(&q)) if p == q => Ivl::from(p),
            (Some(&p), Some(&q)) => from * Ivl::from(p) + to * Ivl::from(q),
            _ => Ivl::new(f64::NEG_INFINITY, f64::INFINITY),
        })
    };
    let degree = f64::from(u32::try_from(p).ok()?);
    let mut off = [0.0_f64; 3];
    let mut size = [0.0_f64; 3];
    for (i, c) in points.iter().enumerate() {
        let c = point(c)?;
        let after = knots.get(i + 1..=i + p)?;
        let sum = after
            .iter()
            .fold(Ivl::from(0.0), |sum, &k| sum + Ivl::from(k));
        let on = chord(sum / Ivl::from(degree));
        for (((off, size), &c), on) in off.iter_mut().zip(&mut size).zip(&c).zip(on) {
            let by = Ivl::from(c) - on;
            // (`max` leaves a NaN out)
            if !by.is_finite() {
                return None;
            }
            *off = off.max(by.lo.abs()).max(by.hi.abs());
            *size = size.max(c.abs());
            if *off > most {
                return None;
            }
        }
    }
    let round = Ivl::from(4.0 * (degree + 1.0) * f64::EPSILON);
    let mut eval_err = [0.0_f64; 3];
    for ((err, off), size) in eval_err.iter_mut().zip(off).zip(size) {
        *err = (Ivl::from(off) + round * Ivl::from(size) + Ivl::from(f64::MIN_POSITIVE)).hi;
        if !err.is_finite() {
            return None;
        }
    }
    let end = |t: f64| -> Option<V3<Ivl>> {
        let [x, y, z] = chord(Ivl::from(t));
        (x.is_finite() && y.is_finite() && z.is_finite()).then_some(V3 { x, y, z })
    };
    Some(AffineCurveEndpoints {
        exact: [end(lo)?, end(hi)?],
        eval_err,
    })
}

/// Outward-rounded endpoint enclosure of an affine [`Curve`] (bounded [`Line`] or clamped
/// 2-point degree-1 polynomial [`BSplineCurve`]) over `[lo, hi]`.
fn affine_curve_endpoints(
    curve: &Curve,
    range: [f64; 2],
    is_2d: bool,
) -> Option<AffineCurveEndpoints> {
    use crate::curve::curve::CurveKind;
    match curve.kind() {
        CurveKind::Line(l) => affine_line_endpoints(l, range, is_2d),
        CurveKind::BSpline(bs) => affine_bspline_endpoints(bs, range, is_2d),
        _ => None,
    }
}

/// The size of the numbers' own rounding in a [`GapEnclosure`]: a gap is a difference of
/// points, so what its enclosure leaves open is some units in the last place of their largest
/// coordinate.
pub(crate) const GAP_ROUNDING: f64 = 64.0 * f64::EPSILON;

/// A gap `sup |C(t) - S(W(t))|` known from its closed form, up to the rounding of the numbers
/// it is worked out from ([`GAP_ROUNDING`]): at most `most`, and no bound
/// [`trim_image_gap_bound_within`] can give for the same pair is below `least`. Such a bound
/// is one of `|C(ψ(s)) - S(W(s))|` for a `ψ` that keeps the range's ends
/// ([`reparametrisation`]), so it counts the distance there whatever `ψ` does between them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct GapEnclosure {
    pub(crate) least: f64,
    pub(crate) most: f64,
}

impl GapEnclosure {
    /// The length of a difference enclosed by `v`.
    fn of(v: V3<Ivl>) -> Option<Self> {
        let (least, most) = (norm_lower(v)?, norm_upper(v)?);
        most.is_finite().then_some(Self { least, most })
    }

    /// The larger of the gaps at a range's two ends; `None` where either is not enclosed.
    fn larger(a: Option<Self>, b: Option<Self>) -> Option<Self> {
        let (a, b) = (a?, b?);
        Some(Self {
            least: a.least.max(b.least),
            most: a.most.max(b.most),
        })
    }

    /// This enclosure where all it leaves open is rounding, for points of coordinates up to
    /// `size`: `None` where the gap at the ends and the bound differ by more, as they do for a
    /// circle tilted against its plane.
    fn exact(self, size: f64) -> Option<Self> {
        (self.most - self.least <= GAP_ROUNDING * size).then_some(self)
    }

    /// Whether an edge raised to `2 * distance` keeps that raise whatever bound a bisection
    /// gives: the raise covers the gap, and `distance` is not above it, so there is nothing to
    /// lower it to. Both are floating-point numbers, so "not above" is up to `most`: a bound
    /// below `distance` is then between `least` and `most` as `distance` is, no more than the
    /// rounding of the points apart. A `distance` above `most` by any amount is refused.
    pub(crate) fn keeps_raise(&self, distance: f64) -> bool {
        self.least <= self.most && distance <= self.most && self.most <= 2.0 * distance
    }
}

/// Certified same-parameter (and therefore Hausdorff) gap bound `sup_{t in [lo, hi]}
/// |C_comp(t) - S_exact(W_comp(t))|` for a [`SurfaceKind::Plane`] and affine `C`, `W`.
///
/// Because `S(u, v) = O + (u s_u) X + (v s_v) Y` is affine whenever `W_comp(t)` stays inside
/// the plane's analytic domain (or out-of-bounds evaluation is enabled), the difference
/// `C_comp(t) - S(W_comp(t))` is a convex combination of its two endpoint boxes, so its
/// Euclidean norm is bounded by the larger endpoint norm upper bound. Uses a zero-allocation
/// interval pass first and refines with [`exact_corner_offset`] only when the plain bound
/// exceeds `target` (e.g. far from the origin).
fn plane_affine_gap_from_endpoints(
    surface: &Surface,
    c: AffineCurveEndpoints,
    w: AffineCurveEndpoints,
    target: f64,
) -> Option<GapEnclosure> {
    use crate::nurbs::b_spline_surface::BSplineSurfaceForm;
    use crate::surface::surface::SurfaceKind;

    let SurfaceKind::Plane(plane) = surface.kind() else {
        return None;
    };
    if surface.procedural_sweep().is_some() || plane.base().form() == BSplineSurfaceForm::Polynomial
    {
        return None;
    }
    let dom = plane.step_uv_domain();
    let (dom_min, dom_max) = (dom.min(), dom.max());
    if !(dom_min.x.is_finite()
        && dom_max.x.is_finite()
        && dom_min.y.is_finite()
        && dom_max.y.is_finite()
        && dom_min.x < dom_max.x
        && dom_min.y < dom_max.y)
    {
        return None;
    }
    let pos = plane.position();
    let (orig, x_ax, y_ax) = (pos.origin(), pos.x_axis(), pos.y_axis());
    let scale = plane.uv_scale();
    if !([
        orig.x, orig.y, orig.z, x_ax.x, x_ax.y, x_ax.z, y_ax.x, y_ax.y, y_ax.z, scale.x, scale.y,
    ]
    .iter()
    .all(|v| v.is_finite()))
    {
        return None;
    }
    let mut wu_err = Ivl::new(-w.eval_err[0], w.eval_err[0]);
    let mut wv_err = Ivl::new(-w.eval_err[1], w.eval_err[1]);
    let mut u_comp = [w.exact[0].x + wu_err, w.exact[1].x + wu_err];
    let mut v_comp = [w.exact[0].y + wv_err, w.exact[1].y + wv_err];
    if !(u_comp[0].is_finite()
        && u_comp[1].is_finite()
        && v_comp[0].is_finite()
        && v_comp[1].is_finite())
    {
        return None;
    }
    if !plane.is_out_of_bounds_enabled() {
        // Reject trims that genuinely leave the clamping domain while enclosing tiny boundary
        // rounding overshoot (e.g. a side-wall edge lying right on `dom_min`/`dom_max` whose
        // `±w.eval_err` pokes ~1e-15 past `dom`): by convexity of `W_comp(t)`, clamping into
        // `[dom_min, dom_max]` shifts `(u, v)` by at most `(clamp_u, clamp_v)` everywhere on
        // `[lo, hi]`, so widening `wu_err`/`wv_err` by `±clamp_u`/`±clamp_v` rigorously
        // encloses `S_exact(clamp(W_comp(t), dom))`.
        let u_slack = 1.0e-9 * (1.0 + dom_min.x.abs().max(dom_max.x.abs()));
        let v_slack = 1.0e-9 * (1.0 + dom_min.y.abs().max(dom_max.y.abs()));
        for end in &w.exact {
            if end.x.hi < dom_min.x - u_slack
                || end.x.lo > dom_max.x + u_slack
                || end.y.hi < dom_min.y - v_slack
                || end.y.lo > dom_max.y + v_slack
            {
                return None;
            }
        }
        let overshoot = |ivl: Ivl, lo: f64, hi: f64| -> Option<f64> {
            let below = if ivl.lo < lo {
                (Ivl::from(lo) - Ivl::from(ivl.lo)).hi
            } else {
                0.0
            };
            let above = if ivl.hi > hi {
                (Ivl::from(ivl.hi) - Ivl::from(hi)).hi
            } else {
                0.0
            };
            let over = below.max(above);
            (over.is_finite() && over >= 0.0).then_some(over)
        };
        let clamp_u = overshoot(u_comp[0], dom_min.x, dom_max.x)?
            .max(overshoot(u_comp[1], dom_min.x, dom_max.x)?);
        let clamp_v = overshoot(v_comp[0], dom_min.y, dom_max.y)?
            .max(overshoot(v_comp[1], dom_min.y, dom_max.y)?);
        if clamp_u > 0.0 {
            wu_err = wu_err + Ivl::new(-clamp_u, clamp_u);
            u_comp = [w.exact[0].x + wu_err, w.exact[1].x + wu_err];
        }
        if clamp_v > 0.0 {
            wv_err = wv_err + Ivl::new(-clamp_v, clamp_v);
            v_comp = [w.exact[0].y + wv_err, w.exact[1].y + wv_err];
        }
        if !(wu_err.is_finite()
            && wv_err.is_finite()
            && u_comp[0].is_finite()
            && u_comp[1].is_finite()
            && v_comp[0].is_finite()
            && v_comp[1].is_finite())
        {
            return None;
        }
    }
    let ivl3 = |v: crate::math::Vec3| V3 {
        x: Ivl::from(v.x),
        y: Ivl::from(v.y),
        z: Ivl::from(v.z),
    };
    let (o, x, y) = (ivl3(orig), ivl3(x_ax), ivl3(y_ax));
    let (sx, sy) = (Ivl::from(scale.x), Ivl::from(scale.y));
    let c_err_box = V3 {
        x: Ivl::new(-c.eval_err[0], c.eval_err[0]),
        y: Ivl::new(-c.eval_err[1], c.eval_err[1]),
        z: Ivl::new(-c.eval_err[2], c.eval_err[2]),
    };

    // Fast zero-allocation interval pass.
    let fast_end = |c_ex: V3<Ivl>, u: Ivl, v: Ivl| -> Option<GapEnclosure> {
        let c_comp = plus(c_ex, c_err_box);
        let on_plane = plus(o, plus(scaled(x, u * sx), scaled(y, v * sy)));
        GapEnclosure::of(minus(c_comp, on_plane))
    };
    let fast = GapEnclosure::larger(
        fast_end(c.exact[0], u_comp[0], v_comp[0]),
        fast_end(c.exact[1], u_comp[1], v_comp[1]),
    );
    if let Some(g) = fast {
        if g.most <= target {
            return Some(g);
        }
    }

    // Centered exact-expansion pass for far-from-origin coordinates where plain intervals widen.
    let mid = |a: Ivl| -> f64 {
        if a.lo == a.hi {
            a.lo
        } else {
            let m = 0.5 * a.lo + 0.5 * a.hi;
            if m.is_finite() {
                m
            } else {
                a.lo
            }
        }
    };
    let exact_end = |c_ex: V3<Ivl>, w_ex: V3<Ivl>| -> Option<GapEnclosure> {
        let cm = [mid(c_ex.x), mid(c_ex.y), mid(c_ex.z)];
        let wm = [mid(w_ex.x), mid(w_ex.y)];
        let base = exact_corner_offset([cm[0], cm[1], cm[2], 1.0], pos, wm, [scale.x, scale.y])?;
        let dc = plus(
            minus(
                c_ex,
                V3 {
                    x: Ivl::from(cm[0]),
                    y: Ivl::from(cm[1]),
                    z: Ivl::from(cm[2]),
                },
            ),
            c_err_box,
        );
        let du = (w_ex.x - Ivl::from(wm[0])) + wu_err;
        let dv = (w_ex.y - Ivl::from(wm[1])) + wv_err;
        let diff = minus(plus(base, dc), plus(scaled(x, du * sx), scaled(y, dv * sy)));
        GapEnclosure::of(diff)
    };
    let exact = GapEnclosure::larger(
        exact_end(c.exact[0], w.exact[0]),
        exact_end(c.exact[1], w.exact[1]),
    );
    match (fast, exact) {
        (Some(a), Some(b)) => Some(GapEnclosure {
            least: a.least.max(b.least),
            most: a.most.min(b.most),
        }),
        (a, b) => a.or(b),
    }
}

/// Certified gap bound `sup_{t in range} |C(t) - S(W(t))|` for an analytic `surface`
/// ([`SurfaceKind::Plane`] with affine `C`, `W`, or [`SurfaceKind::Cone`] along a constant-sweep
/// end-snap ruling with affine `C`, `W`), without building a [`NetSurface`] or [`TrimPair`].
pub(crate) fn analytic_affine_trim_gap_bound(
    surface: &Surface,
    curve: &Curve,
    uv: &Curve,
    range: [f64; 2],
    target: f64,
) -> Option<f64> {
    use crate::surface::surface::SurfaceKind;
    match surface.kind() {
        SurfaceKind::Plane(_) => {
            let c = affine_curve_endpoints(curve, range, false)?;
            let w = affine_curve_endpoints(uv, range, true)?;
            plane_affine_gap_from_endpoints(surface, c, w, target).map(|g| g.most)
        }
        SurfaceKind::Cone(_) => {
            let c = affine_curve_endpoints(curve, range, false)?;
            let w = affine_curve_endpoints(uv, range, true)?;
            cone_residual::cone_ruling_affine_gap_from_endpoints(surface, c, w)
        }
        _ => None,
    }
}

/// Certified gap bound `sup_{t in range} |C(t) - S(W(t))|` for a planar `surface` with affine
/// 3D `curve` and affine 2D `uv` trim, without building a [`NetSurface`] or [`TrimPair`].
/// `None` whenever the surface is not a plane, either curve is not affine over `range`, or a
/// clamping plane's analytic domain does not enclose the trim's UV box.
pub(crate) fn plane_affine_trim_gap_bound(
    surface: &Surface,
    curve: &Curve,
    uv: &Curve,
    range: [f64; 2],
    target: f64,
) -> Option<f64> {
    if !matches!(
        surface.kind(),
        crate::surface::surface::SurfaceKind::Plane(_)
    ) {
        return None;
    }
    let c = affine_curve_endpoints(curve, range, false)?;
    let w = affine_curve_endpoints(uv, range, true)?;
    plane_affine_gap_from_endpoints(surface, c, w, target).map(|g| g.most)
}

/// The gap of a straight edge or a circle to its trim's image on a plane, where the gap at an
/// end of `range` is the largest up to rounding ([`GapEnclosure::exact`]):
///
/// - a straight `curve` and a straight trim: the difference of the two is affine in their
///   parameter, so its length is convex ([`plane_affine_gap_from_endpoints`]);
/// - a circle and a trim of its own structure, as a drop makes it: the difference of the two
///   is a combination of the control points' differences ([`closed_circle_gap`]), and on a
///   plane parallel to the circle the first or last of them, at an end, is as long as any.
///
/// `None` for a circle tilted against the plane by more than rounding, for a pair whose data
/// give no such enclosure, and, before anything is worked out, for any other surface or curve.
///
/// # Errors
///
/// The kernel's unported and cancelled statuses.
pub(crate) fn closed_trim_gap(
    k: &Kernel,
    surface: &Surface,
    curve: &Curve,
    uv: &Curve,
    range: [f64; 2],
) -> Result<Option<GapEnclosure>> {
    use crate::curve::curve::CurveKind;
    use crate::surface::surface::SurfaceKind;
    let SurfaceKind::Plane(plane) = surface.kind() else {
        return Ok(None);
    };
    let o = plane.position().origin();
    let origin = o.x.abs().max(o.y.abs()).max(o.z.abs());
    let straight = match curve.kind() {
        CurveKind::Line(l) => affine_any_line_endpoints(l, range, false),
        CurveKind::BSpline(bs) => affine_bspline_endpoints(bs, range, false),
        CurveKind::Ellipse(e) if e.is_circle_class() => {
            return closed_circle_gap(k, surface, curve, uv, range, origin);
        }
        _ => None,
    };
    let (Some(c), Some(w)) = (straight, affine_curve_endpoints(uv, range, true)) else {
        return Ok(None);
    };
    k.check_cancelled(OP)?;
    let size = c
        .exact
        .iter()
        .flat_map(|p| [p.x, p.y, p.z])
        .fold(origin, |m, x| m.max(x.lo.abs()).max(x.hi.abs()));
    Ok(plane_affine_gap_from_endpoints(surface, c, w, 0.0).and_then(|g| g.exact(size)))
}

/// [`closed_trim_gap`] of a circle, `origin` the largest coordinate of the plane's origin.
///
/// The circle `C = Σ R_i P_i` and a trim `W = Σ R_i Q_i` of its degree, knots and weights share
/// the rational basis `R_i`, not negative and of sum 1, and the plane is affine, so
/// `C - S(W) = Σ R_i (P_i - S(Q_i))` is no longer than the longest control point's difference.
/// Over a whole clamped knot vector the first and the last are the gap at the ends. Each is
/// enclosed as a straight pair's end is, with room for the rounding of the circle's evaluation.
///
/// # Errors
///
/// The kernel's unported and cancelled statuses.
fn closed_circle_gap(
    k: &Kernel,
    surface: &Surface,
    curve: &Curve,
    uv: &Curve,
    [lo, hi]: [f64; 2],
    origin: f64,
) -> Result<Option<GapEnclosure>> {
    k.check_cancelled(OP)?;
    let (Some((cn, c_slack)), Some((wn, w_slack))) =
        (exact_curve_data(curve, false)?, exact_curve_data(uv, true)?)
    else {
        return Ok(None);
    };
    let whole = clamped(&cn.u, cn.p, cn.n) && cn.u.first() == Some(&lo) && cn.u.last() == Some(&hi);
    let same = (wn.p, wn.n, &wn.u) == (cn.p, cn.n, &cn.u);
    if c_slack != 0.0 || w_slack != 0.0 || !whole || !same {
        return Ok(None);
    }
    let point = |pw: &[f64]| -> Option<(V3<Ivl>, f64)> {
        let &[x, y, z, w] = pw else {
            return None;
        };
        (w > 0.0).then_some((point_of([x, y, z, w])?, w))
    };
    let mut pairs = Vec::new();
    let mut size = origin;
    for (c, w) in cn.pw.chunks(4).zip(wn.pw.chunks(4)) {
        let (Some((c, c_weight)), Some((w, w_weight))) = (point(c), point(w)) else {
            return Ok(None);
        };
        if c_weight.to_bits() != w_weight.to_bits() {
            return Ok(None);
        }
        size = [c.x, c.y, c.z]
            .iter()
            .fold(size, |m, x| m.max(x.lo.abs()).max(x.hi.abs()));
        pairs.push((c, w));
    }
    let at = |&(c, w): &(V3<Ivl>, V3<Ivl>)| {
        let c = AffineCurveEndpoints {
            exact: [c; 2],
            eval_err: [8.0 * f64::EPSILON * size; 3],
        };
        let w = AffineCurveEndpoints {
            exact: [w; 2],
            eval_err: [0.0; 3],
        };
        plane_affine_gap_from_endpoints(surface, c, w, 0.0)
    };
    let ends = GapEnclosure::larger(pairs.first().and_then(at), pairs.last().and_then(at));
    let most = pairs
        .iter()
        .try_fold(0.0_f64, |m, pair| Some(m.max(at(pair)?.most)));
    Ok(ends.zip(most).and_then(|(ends, most)| {
        GapEnclosure {
            least: ends.least,
            most,
        }
        .exact(size)
    }))
}

/// [`plane_affine_trim_gap_bound`] specialised for a UV [`Line`] trim (`line_trim_bound` /
/// `raised_trim_bound`), avoiding `Line::base_with_nurb`, `plane_uv_lipschitz` and
/// `TrimPair::of`. A straight edge stored as a fitted spline is bounded too, as its chord and how
/// far it comes off that ([`chord_of_bspline`]), where it is within `target` of it: the sides of a
/// swept face are such edges, and each went through the bisection, some 90 pieces of it, to be
/// found within its tolerance (#24180 W225).
pub(crate) fn plane_affine_line_trim_gap_bound(
    surface: &Surface,
    curve: &Curve,
    uv: &Line,
    range: [f64; 2],
    target: f64,
) -> Option<f64> {
    if !matches!(
        surface.kind(),
        crate::surface::surface::SurfaceKind::Plane(_)
    ) {
        return None;
    }
    let w = affine_line_endpoints(uv, range, true)?;
    let c = affine_curve_endpoints(curve, range, false).or_else(|| match curve.kind() {
        crate::curve::curve::CurveKind::BSpline(bs) => chord_of_bspline(bs, range, target),
        _ => None,
    })?;
    plane_affine_gap_from_endpoints(surface, c, w, target).map(|g| g.most)
}

/// [`trim_image_gap_bound_within`] for `cover_moved_edge`'s structure-changed fallback so its
/// bisection pieces are counted in [`crate::kernel::WorkCounters::move_trim_bisection_pieces`].
/// Both fallback call sites treat every proved bound at most `enough` identically (covered /
/// no raise) and lift a piece `budget` to [`MAX_PIECES`] automatically whenever an evaluated
/// endpoint exceeds `enough`.
pub(crate) fn trim_image_gap_bound_for_move(
    k: &Kernel,
    surface: &Surface,
    curve: &Curve,
    uv: &Curve,
    range: [f64; 2],
    floor: f64,
    [enough, over]: [f64; 2],
    budget: Option<usize>,
) -> Result<Option<f64>> {
    if !(floor.is_finite() && floor >= 0.0) {
        return Ok(None);
    }
    if enough.is_finite()
        && enough >= 0.0
        && matches!(uv.kind(), crate::curve::curve::CurveKind::BSpline(_))
    {
        if let Some(bound) =
            plane_affine_trim_gap_bound(surface, curve, uv, range, enough.min(over))
        {
            if bound <= enough && bound <= over {
                k.check_cancelled(OP)?;
                return Ok(Some(bound));
            }
        }
    }
    let Some(pair) = TrimPair::of(k, surface, curve, uv, range)? else {
        return Ok(None);
    };
    let outcome = bound_trim_pair(
        k,
        surface,
        curve,
        uv,
        range,
        floor,
        [enough, over],
        budget,
        Correspondence::Fitted,
        budget.is_some(),
        true,
        false,
        true,
        false,
        None,
        &pair,
    )?;
    Ok(match outcome {
        TrimBoundOutcome::Proved(bound) => Some(bound),
        TrimBoundOutcome::ExceedsOver => Some(f64::INFINITY),
        TrimBoundOutcome::BudgetStopped | TrimBoundOutcome::Unproved => None,
    })
}

/// The bound of [`trim_image_gap_bound_within`] (`Correspondence::Fitted`) or
/// [`trim_same_parameter_gap_bound_within`] (`Correspondence::SameParameter`).
#[allow(clippy::too_many_arguments)]
fn trim_gap_bound_with(
    k: &Kernel,
    surface: &Surface,
    curve: &Curve,
    uv: &Curve,
    range: [f64; 2],
    floor: f64,
    [enough, over]: [f64; 2],
    budget: Option<usize>,
    correspondence: Correspondence,
    any_within_enough: bool,
    leap: bool,
    verdict: bool,
    needed: Option<Needed<'_>>,
) -> Result<Option<f64>> {
    let fitted = correspondence == Correspondence::Fitted;
    if !(floor.is_finite() && floor >= 0.0) {
        return Ok(None);
    }
    // Use the cone-ruling affine shortcut only for `SameParameter` checks (boolean carry,
    // cusp healing, seam shift verification), not for `Fitted` checks (`keep_trim_covered`,
    // `cover_moved_edge`). On a tiny-radius cylinder far from the origin (e.g. r = 1e-4 at
    // scale 1000), `cone_net_residual_within` is much looser than the end-snap ruling bound;
    // proving an unedited ruling via the ruling shortcut while a slightly nudged edited trim
    // falls back to `cone_net_residual_within` would cause `keep_trim_covered` to raise the
    // edge tolerance past the cylinder's width. Planes have zero net-to-surface residual
    // everywhere, so `plane_affine_trim_gap_bound` has no such cliff.
    if enough.is_finite()
        && enough >= 0.0
        && matches!(uv.kind(), crate::curve::curve::CurveKind::BSpline(_))
    {
        let target = enough.min(over);
        let fast = if !fitted {
            analytic_affine_trim_gap_bound(surface, curve, uv, range, target)
        } else if any_within_enough {
            plane_affine_trim_gap_bound(surface, curve, uv, range, target)
        } else {
            None
        };
        if let Some(bound) = fast {
            if bound <= enough && bound <= over {
                k.check_cancelled(OP)?;
                return Ok(Some(bound));
            }
        }
    }
    let Some(pair) = TrimPair::of(k, surface, curve, uv, range)? else {
        return Ok(None);
    };
    let outcome = bound_trim_pair(
        k,
        surface,
        curve,
        uv,
        range,
        floor,
        [enough, over],
        budget,
        correspondence,
        false,
        any_within_enough,
        leap,
        false,
        verdict,
        needed,
        &pair,
    )?;
    let bound = match outcome {
        TrimBoundOutcome::Proved(bound) => Some(bound),
        TrimBoundOutcome::ExceedsOver => Some(f64::INFINITY),
        TrimBoundOutcome::BudgetStopped | TrimBoundOutcome::Unproved => None,
    };
    // (a same-parameter bound is asked of a pair with exact data: one it does not enclose is
    // not proved within any bound, which `Some(INFINITY)` tells from a pair with none)
    Ok(if fitted {
        bound
    } else {
        Some(bound.unwrap_or(f64::INFINITY))
    })
}

/// [`trim_gap_bound_with`] once the pair's exact data are made: `collapse_unproved` forwards
/// to [`bisect_core`], `any_within_enough` enables fast proofs (`structured_pair_bound` at equal
/// parameters and identity-correspondence bisection) that are only valid when the caller treats
/// every proved bound at most `enough` identically, `leap` lets a pass capped at the target run
/// near the origin too, leaping ([`trim_image_gap_bound_within_any`]), `count_move_pieces`
/// adds evaluated pieces to [`crate::kernel::WorkCounters::move_trim_bisection_pieces`], and
/// `verdict` tells that the caller only asks whether a bound is at most `over`
/// ([`trim_image_gap_within`]): a pair that cannot have one is then `ExceedsOver`, where the
/// bisection may call it not enclosed. `needed` is asked before the pair is bounded past `enough`
/// ([`bisect_core_with`]); where it says no, the pair is `Unproved`.
///
/// Of a pair moved onto the grid ([`TrimPair::on_grid`]) only a bound at most `enough` and
/// `over` is asked: it is that number, and any other outcome says only that there is none.
#[allow(clippy::fn_params_excessive_bools)]
fn bound_trim_pair(
    k: &Kernel,
    surface: &Surface,
    curve: &Curve,
    uv: &Curve,
    range: [f64; 2],
    floor: f64,
    [enough, over]: [f64; 2],
    budget: Option<usize>,
    correspondence: Correspondence,
    collapse_unproved: bool,
    any_within_enough: bool,
    leap: bool,
    count_move_pieces: bool,
    verdict: bool,
    needed: Option<Needed<'_>>,
    pair: &TrimPair,
) -> Result<TrimBoundOutcome> {
    let fitted = correspondence == Correspondence::Fitted;
    let cn = &pair.cn;
    let c_slack = pair.c_slack;
    let wn = &pair.wn;
    let net = &pair.net;
    // (#20373: a trim whose image has the curve's own structure is bounded by their control
    // points at once, the curve's slack added ([`structured_pair_bound`]); where that is
    // at most `enough` (and `over`) it is the answer, otherwise the bisection runs as without
    // it. Its second case pairs the parameters by a map of its own, so at equal parameters it
    // also counts how far that map moves them (#22034: a join of many patterned copies
    // bisected each exact copy of a trim a boolean carries, for every union, down to just
    // under its tolerance)
    // (#20373 review r4: the bisection bounds the net's image; the net's own distance to the
    // surface ([`bisection_residual`]) is added to the curve's slack, so a bound past the
    // net's is not taken for the surface's; a net it does not enclose is not bounded. Taken
    // once, before the structured bound, which adds the same distance: #20643)
    // (a pair moved onto the grid carries the residual of the pair it was moved from: its net
    // is not on `surface`)
    let to_surface = if let Some(residual) = pair.grid_residual {
        residual
    } else {
        let Some(r) = bisection_residual(k, surface, net, nurbs_uv_box(wn))? else {
            return Ok(TrimBoundOutcome::Unproved);
        };
        r
    };
    // (#22467: pure exact-input memoisation of `bound_trim_pair` for move pairs. Every input
    // that affects the outcome is encoded in `memo_key`, the pair's data bit for bit and, for
    // a surface or curve evaluated from more than that data, its content digest, so clearing
    // `k.caches` or turning off `k.memoize_curve_caches` never changes any result. #22596:
    // looked up before the structured bounds and keeping their answers too, since a boolean
    // far from the origin moves the whole body there and back, and each move asked again for
    // every trim of every earlier hole: a countersink's cone rims were bisected on both moves
    // of each later boolean, and every other trim's structured bound was worked out again.
    // A bound read back runs no bisection and counts none.)
    // A sweep's boundary row may have the edge's own parameter and simple interior knots.
    // Use the same proof near the origin for the stitch's leaping cover and the capped
    // verdict queries. Keep the existing fitted answer for uncapped callers that compare
    // the sizes of bounds within the cutoff, such as ranking a refitted trim. Whether the
    // surface may take that proof is worked out before the memo is read and is part of its
    // key: a surface whose stored knots [`Nurbs::of`] groups shares its net with the one
    // stored with the grouped knots, and does not read back that surface's end-row proof.
    let far = fitted && any_within_enough && (net.far_from_origin || curve_is_far_from_origin(cn));
    let end_row = enough.is_finite()
        && fitted
        && any_within_enough
        && !far
        && (leap || verdict || enough == over)
        && trim_on_exact_end_row(k, surface, wn, &net.net)?;
    let memo_key = if k.memoize_curve_caches {
        PairEvaluation::of(surface, curve, uv).and_then(|evaluation| {
            trim_bound_key(
                k,
                correspondence,
                pair,
                range,
                to_surface,
                floor,
                [enough, over],
                budget,
                collapse_unproved,
                any_within_enough,
                leap,
                verdict,
                end_row,
                evaluation,
            )
        })
    } else {
        None
    };
    // (the bound proves whatever "Certify geometry" says: kept as proved)
    if let Some(key) = memo_key {
        let cached = certificates(k).get(key, Rigor::Proved);
        if let Some(cached) = cached {
            k.check_cancelled(OP)?;
            return Ok(TrimBoundOutcome::from_certificate(cached));
        }
    }
    let finish = |memo_key: Option<crate::geom::content::ContentId>, outcome: TrimBoundOutcome| {
        if let Some(key) = memo_key {
            certificates(k).keep(
                key,
                Certificate {
                    value: outcome.to_certificate(),
                    rigor: Rigor::Proved,
                },
            );
        }
        Ok(outcome)
    };
    if enough.is_finite() {
        let meets = |bound: f64| bound <= enough && bound <= over;
        let structured = structured_pair_bound(k, cn, c_slack, wn, net, range, !fitted, || {
            Ok(Some(to_surface))
        })?;
        if let Some(bound) = structured {
            if meets(bound) {
                return finish(memo_key, TrimBoundOutcome::Proved(bound));
            }
        }
        // (#22467: a same-parameter structured bound also bounds the Hausdorff distance and
        // covers end rows/columns of higher-degree nets such as ball patches and spheres as
        // well as sub-interval lines; only used when the caller treats all bounds <= `enough`
        // identically so exact bound values for other callers stay bit-for-bit unchanged.)
        // (the end row's proof where `end_row` above allows it)
        let cover_end_row = end_row && structured.is_none();
        if far || cover_end_row {
            if cover_end_row {
                k.check_cancelled(OP)?;
            }
            // (main takes this bound near the origin only for the end row, and an error there
            // goes on to the row piece's bound and the bisection as on main; a cancellation,
            // and every error of the far-from-origin bound main already took, passes up)
            let bound = match structured_pair_bound(k, cn, c_slack, wn, net, range, true, || {
                Ok(Some(to_surface))
            }) {
                Ok(bound) => bound,
                Err(e) if cover_end_row && !e.is_cancelled() => None,
                Err(e) => return Err(e),
            };
            if cover_end_row {
                k.check_cancelled(OP)?;
            }
            if let Some(bound) = bound {
                if meets(bound) {
                    return finish(memo_key, TrimBoundOutcome::Proved(bound));
                }
            }
        }
        // (#22273, #22820: where those cases give no bound or one above the cutoffs, a trim
        // along a piece of a row is bounded on that piece ([`row_piece_pair_bound`], the same
        // slack and residual added): a full row's check of a trim along a piece of it compares
        // the piece's ends with the row's. The smaller of the two certified bounds (`structured`
        // includes #23142's ruling bound) is the answer where it meets the cutoffs. The piece's
        // bound is at equal parameters, and it is a certified bound on the gap as sets too:
        // that gap is taken over the reparametrisations `ψ`, and the identity is one of them
        // where the curve and the trim share `range`, as the piece's bound asks. So it is taken
        // for a fitted trim as for one at equal parameters, whatever `any_within_enough`
        // (#22820 took it for a fitted trim only where that is set, and the stitch cover does
        // not set it, so it bisected every flank trim). For a fitted trim it can be tighter
        // than the bound bisection stops at (`topology.brep_mirror` mat0019, mat0032 and
        // mat0049's edge 42, through the mirror's move cover, which sets `any_within_enough`
        // since #22820). A screw sweep's joined flank holds such a trim, along half a turn of
        // its row, for each cylinder piece beside it, and each was bisected down to just under
        // its tolerance without it: stress corpus S0252, a modelled M100x6 thread, 22 turns)
        if let Some(piece) = row_piece_pair_bound(k, to_surface, cn, c_slack, wn, net, range)? {
            let bound = structured.map_or(piece, |s| s.min(piece));
            if meets(bound) {
                return finish(memo_key, TrimBoundOutcome::Proved(bound));
            }
        }
    }
    // (#29348: a same-parameter pair is bisected moved onto the grid first
    // ([`TrimPair::on_grid`]), so a translated copy of a pair proved before reads the earlier
    // proof back from the moved pair's key. A Join of a moved copy proves each trim the copy
    // carries, and each copy's exact bits are new. The moved pair's bound is taken where it
    // is within `enough` and `over`; elsewhere this pair is bisected as before. Both depend
    // only on this pair's data. The moved pair's bisections stop once their bound is sure to
    // be past `enough` or `over` ([`NoUse`]): a trim that is that far off its edge was
    // bisected whole for a bound nobody read, then whole again as it stands. A fitted pair is
    // moved the same way: the moved pair's bisection bounds `|c'(t) - n'(w(ψ(t)))|` for the
    // correspondence `ψ` it fits, and any correspondence bounds the gap as sets, so the same
    // `ψ` with [`TrimPair::on_grid`]'s pointwise argument bounds this pair's. A screw sweep's
    // turns are translated copies whose flank trims the stitch fits, and each turn bisected
    // its own: a fine thread's 21 turns.)
    if enough.is_finite() {
        if let Some(moved) = pair.on_grid(enough, to_surface) {
            let outcome = bound_trim_pair(
                k,
                surface,
                curve,
                uv,
                range,
                floor,
                [enough, over],
                budget,
                correspondence,
                collapse_unproved,
                any_within_enough,
                leap,
                count_move_pieces,
                verdict,
                needed,
                &moved,
            )?;
            if let TrimBoundOutcome::Proved(bound) = outcome {
                if bound <= enough && bound <= over {
                    return finish(memo_key, outcome);
                }
            }
        }
    }
    if fitted {
        k.work_counters.add_fitted_trim_bisection();
    } else {
        k.work_counters.add_same_parameter_bisection();
    }
    // (only a positive residual is added: an interval sum rounds outward, so adding `0`
    // would move the slack an ulp)
    let c_slack = if to_surface > 0.0 {
        (Ivl::from(c_slack) + Ivl::from(to_surface)).hi
    } else {
        c_slack
    };
    if !c_slack.is_finite() {
        return finish(memo_key, TrimBoundOutcome::Unproved);
    }
    // (the gaps whose bound, the slack added and rounded up, is above `most`: `c_slack` plus a
    // gap above the difference rounded up is above `most` before any rounding)
    let above = |most: f64| (Ivl::from(most) - Ivl::from(c_slack)).hi;
    let grid_no_use = (pair.grid_residual.is_some() && pair.stops_early()).then(|| NoUse {
        past: above(enough.min(over)),
        look_first: true,
    });
    // (a gap is at least 0)
    if grid_no_use.is_some_and(|n| n.past < 0.0) {
        return finish(memo_key, TrimBoundOutcome::ExceedsOver);
    }
    let [r0, r1] = range;
    let curve_kinks = kinks(cn, r0, r1);
    let trim_kinks = kinks(wn, r0, r1);
    let curve_jumps = jumps(cn, r0, r1);
    let trim_jumps = jumps(wn, r0, r1);
    // (#22467: for a caller that accepts any proved bound at most `enough`, try the identity
    // correspondence `ψ(s) = s` first within a small piece budget before fitting a dense
    // Hermite `ψ`. Most UV trims are parameterised on their edge's parameter and close in a
    // few dozen pieces without hundreds of Newton projections or knot cuts. Any correspondence
    // gives a proved upper bound; if the identity does not prove `bound <= enough.min(over)`
    // within the budget, fall through to [`reparametrisation`] unchanged.)
    let target = enough.min(over);
    let id_budget = budget.map_or(IDENTITY_FAST_PIECES, |b| b.min(IDENTITY_FAST_PIECES));
    if fitted
        && any_within_enough
        && enough.is_finite()
        && target > c_slack
        && id_budget >= FIRST_PIECES
        && (net.far_from_origin || curve_is_far_from_origin(cn))
    {
        let enough_gap = (Ivl::from(target) - Ivl::from(c_slack)).lo;
        if enough_gap > 0.0 {
            let id = identity_psi(range);
            let sides = Sides {
                curve: cn,
                trim: wn,
                psi: &id,
                curve_kinks: curve_kinks.clone(),
                trim_kinks: trim_kinks.clone(),
                curve_jumps: curve_jumps.clone(),
                trim_jumps: trim_jumps.clone(),
                range,
            };
            let cache = RefCell::new(BTreeMap::new());
            let end = |t: f64| {
                let mut cache = cache.borrow_mut();
                cached_trim_endpoint(&mut cache, t, || reparametrised_endpoint(&sides, net, t))
            };
            let (id_outcome, evaluated) = {
                let mut look = polled_end(k, end);
                bisect_core(
                    range,
                    FIRST_PIECES,
                    &[],
                    CLOSE_RELATIVE,
                    floor,
                    [enough_gap, enough_gap],
                    Some(id_budget),
                    true,
                    false,
                    |a, b| {
                        k.check_cancelled(OP)?;
                        piece_reparametrised_within(&sides, net, a, b, true, enough_gap, end)
                    },
                    Some(&mut look),
                )?
            };
            k.work_counters.add_trim_bisection_pieces(evaluated);
            if count_move_pieces {
                k.work_counters.add_move_trim_bisection_pieces(evaluated);
            }
            match id_outcome {
                BisectOutcome::Proved(gap) => {
                    let bound = (Ivl::from(gap) + Ivl::from(c_slack)).hi;
                    if bound.is_finite() && bound <= enough && bound <= over {
                        return finish(memo_key, TrimBoundOutcome::Proved(bound));
                    }
                }
                // (#22820: when the caller collapses budget-stopped runs whose endpoints all
                // stayed within `enough` (`enough <= over`, so `enough_gap` matches `run`'s),
                // every evaluated endpoint of `|C(t) - S(W(t))|` — an upper bound on the
                // Hausdorff distance at `t` — stayed within `enough`: skip fitting a dense
                // Hermite `ψ` just to hit `BudgetStopped` again on a pole or C^0 knot row.)
                BisectOutcome::BudgetStopped
                    if collapse_unproved && budget.is_some() && enough <= over =>
                {
                    return finish(memo_key, TrimBoundOutcome::BudgetStopped);
                }
                BisectOutcome::ExceedsOver
                | BisectOutcome::BudgetStopped
                | BisectOutcome::Unproved
                | BisectOutcome::NotNeeded => {}
            }
        }
    }
    let psi = if fitted {
        let knots: Vec<f64> = cn.u.iter().chain(wn.u.iter()).copied().collect();
        // (a pair moved onto the grid fits its correspondence on its own data, so the bound
        // depends on the moved pair alone, as its memo key does: each translated copy then has
        // the bound the first copy proved, kept or not)
        let found = match pair.grid_residual.map(|_| grid_geometry(pair)) {
            Some(Some((moved_surface, moved_curve))) => {
                reparametrisation(k, &moved_surface, &moved_curve, uv, range, &knots, floor)?
            }
            Some(None) => None,
            None => reparametrisation(k, surface, curve, uv, range, &knots, floor)?,
        };
        let Some(psi) = found else {
            return finish(memo_key, TrimBoundOutcome::Unproved);
        };
        psi
    } else {
        identity_psi(range)
    };
    if !kinks(&psi, r0, r1).is_empty() {
        return finish(memo_key, TrimBoundOutcome::Unproved);
    }
    // (every bound below is at least the gap at any one parameter, `ψ` the same: one seen past
    // `over` there has none within it. Two curves of degree 1 have another `ψ` tried below)
    if verdict && !(fitted && cn.p == 1 && wn.p == 1) {
        let sides = Sides {
            curve: cn,
            trim: wn,
            psi: &psi,
            curve_kinks: curve_kinks.clone(),
            trim_kinks: trim_kinks.clone(),
            curve_jumps: curve_jumps.clone(),
            trim_jumps: trim_jumps.clone(),
            range,
        };
        if gap_shown_past(k, &sides, net, c_slack, over)? {
            return finish(memo_key, TrimBoundOutcome::ExceedsOver);
        }
    }
    // (solidcore#3578: every bound below is the bisection's gap, at least 0, plus `c_slack`,
    // rounded up, and the outcome is `ExceedsOver` for one past `over`. Where `c_slack` alone,
    // the curve's slack and the net's own distance to its surface, is past `over`, no gap
    // brings the bound within it, and what is left to tell is whether the gap is enclosed at
    // all (`Unproved` where it is not). The bisection below tells it only after cutting
    // pieces that cannot close at `enough` (its cutoff, `enough` less `c_slack`, is below
    // zero), then again at the knot cuts and recentred: tens of thousands of pieces for each
    // trim of a cylinder read from STEP whose net's seam tears past its edges' tolerance, on
    // every rigid move of every copy. Here the pieces close as soon as they are enclosed,
    // with no cutoff on their bounds, so a gap enclosed on every piece is `ExceedsOver` after
    // the first pieces; one that is not is left to the bisection below, as before.)
    if c_slack > over {
        let sides = Sides {
            curve: cn,
            trim: wn,
            psi: &psi,
            curve_kinks: curve_kinks.clone(),
            trim_kinks: trim_kinks.clone(),
            curve_jumps: curve_jumps.clone(),
            trim_jumps: trim_jumps.clone(),
            range,
        };
        let cache = RefCell::new(BTreeMap::new());
        let end = |t: f64| {
            let mut cache = cache.borrow_mut();
            cached_trim_endpoint(&mut cache, t, || reparametrised_endpoint(&sides, net, t))
        };
        let (enclosed, evaluated) = bisect_core(
            range,
            FIRST_PIECES,
            &[],
            CLOSE_RELATIVE,
            floor,
            [f64::INFINITY, f64::INFINITY],
            None,
            false,
            false,
            |a, b| {
                k.check_cancelled(OP)?;
                piece_reparametrised(&sides, net, a, b, false, end)
            },
            None,
        )?;
        k.work_counters.add_trim_bisection_pieces(evaluated);
        if count_move_pieces {
            k.work_counters.add_move_trim_bisection_pieces(evaluated);
        }
        if matches!(enclosed, BisectOutcome::Proved(_)) {
            return finish(memo_key, TrimBoundOutcome::ExceedsOver);
        }
    }
    let budget_stopped = Cell::new(false);
    let not_needed = Cell::new(false);
    // (the bound of the curve data `cn` against the net `net` through the reparametrisation
    // `psi`, the curve's slack added, with the pieces closing at `enough`)
    let run = |psi: &NurbsCurve,
               cn: &NurbsCurve,
               net: &NetSurface,
               enough: f64,
               over_limit: f64,
               cuts: &[f64],
               collapse: bool,
               centre: bool,
               leap: bool,
               no_use: Option<NoUse>,
               endpoints: &mut BTreeMap<u64, f64>|
     -> Result<Option<f64>> {
        let sides = Sides {
            curve: cn,
            trim: wn,
            psi,
            curve_kinks: curve_kinks.clone(),
            trim_kinks: trim_kinks.clone(),
            curve_jumps: curve_jumps.clone(),
            trim_jumps: trim_jumps.clone(),
            range,
        };
        // (the bound adds the curve's slack, at least 0, to the gap: a gap above `over` is
        // enough; a piece across a corner is bounded to first order by
        // `piece_reparametrised`, so the first pieces need no cut there)
        // (a gap at most `enough` less the curve's slack, rounded down, has a bound at most
        // `enough`: the sum's exact value is at most `enough`, so rounding it up stays there)
        let enough_gap = (Ivl::from(enough) - Ivl::from(c_slack)).lo;
        // (the pieces and the look at the end values share the cache: the same values either
        // way, [`bisect_with_ends`])
        let cache = RefCell::new(core::mem::take(endpoints));
        let end = |t: f64| {
            let mut cache = cache.borrow_mut();
            cached_trim_endpoint(&mut cache, t, || reparametrised_endpoint(&sides, net, t))
        };
        // (the workers' pieces read copies of the net, its memo a cache of their own: an
        // enclosure through the memo is the one worked out afresh, [`NetSurface`])
        let copies = NetCopies::new();
        let prime = || copies.prime(net);
        let beside_piece = |wk: &Kernel, a: f64, b: f64| {
            if let Err(e) = wk.check_cancelled(OP) {
                return Some(Err(e));
            }
            copies.with(|net| {
                piece_reparametrised_within(&sides, net, a, b, centre, enough_gap, |t| {
                    reparametrised_endpoint(&sides, net, t)
                })
            })
        };
        let mut ahead = Ahead::new(k, &beside_piece, &prime);
        let bisect_result = {
            let mut look = polled_end(k, end);
            bisect_core_with(
                range,
                FIRST_PIECES,
                cuts,
                CLOSE_RELATIVE,
                floor,
                [enough_gap, over_limit],
                budget,
                collapse,
                leap,
                |a, b| {
                    k.check_cancelled(OP)?;
                    piece_reparametrised_within(&sides, net, a, b, centre, enough_gap, end)
                },
                Some(&mut look),
                Some(&mut ahead),
                needed,
                no_use,
            )
        };
        *endpoints = cache.into_inner();
        let (outcome, evaluated) = bisect_result?;
        k.work_counters.add_trim_bisection_pieces(evaluated);
        if count_move_pieces {
            k.work_counters.add_move_trim_bisection_pieces(evaluated);
        }
        let gap = match outcome {
            BisectOutcome::Proved(gap) => gap,
            BisectOutcome::ExceedsOver => return Ok(Some(f64::INFINITY)),
            BisectOutcome::BudgetStopped => {
                budget_stopped.set(true);
                return Ok(None);
            }
            BisectOutcome::NotNeeded => {
                not_needed.set(true);
                return Ok(None);
            }
            BisectOutcome::Unproved => return Ok(None),
        };
        let bound = (Ivl::from(gap) + Ivl::from(c_slack)).hi;
        Ok(bound.is_finite().then_some(bound))
    };
    // Where the bound is above `enough` (or not enclosed), the first pieces are cut again at
    // every interior knot of `ψ` and the smaller bound kept: `ψ` is a C^1 cubic spline whose
    // second derivative jumps at its knots, and where its refinement chased a steep step in the
    // correspondence down to spans far narrower than the bisection's deepest piece, a piece
    // across those spans has a second-order term as large as the steepest span's, which no
    // halving shrinks (#18166: `topology.brep_local_operation` fc0000, bounds 0.43 and 8.7e-3
    // from one piece at depth 30, for trims 1.2e-6 and 1.2e-7 from their edges by dense
    // samples). Pieces within one span of `ψ` each have a cubic's bounded second derivative.
    // (The cuts are `ψ`'s distinct interior knots: one per interpolated point, so at most
    // [`PSI_MAX_POINTS`]. The first pieces are then at most [`FIRST_PIECES`] plus the cuts,
    // and no piece is cut further past [`MAX_PIECES`]: the work stays bounded.)
    // Of the cut pass and the recentred one only a bound below the bound found before counts,
    // so each stops once its own is sure to be above it. (Not with a budget: a pass it stops
    // says so to the caller, and `needed` is asked in it.)
    let below = |found: Option<f64>| {
        grid_no_use.or_else(|| {
            found
                .filter(|g| g.is_finite() && budget.is_none() && pair.stops_early())
                .map(|g| NoUse {
                    past: above(g),
                    look_first: false,
                })
        })
    };
    let with_psi = |psi: &NurbsCurve| -> Result<Option<f64>> {
        let mut endpoints = BTreeMap::new();
        // (#22467: when the caller treats every proved bound at most `enough` identically, try a
        // pass capped at `target` first, centred where the pair is far from the origin, so
        // exact far-origin trims close without exhausting `MAX_PIECES` before
        // `recentred_retry`. Any trim whose true gap exceeds `enough` aborts immediately on the
        // endpoint check and falls through to the uncentred pass, keeping exact raised
        // tolerances bit-exact. With `leap`, near the origin the pass runs too and leaps
        // ([`bisect_core`]): its bound only has to be at most `enough`, so the levels a piece's
        // term says it will not close at are not bounded. A screw sweep's flank trims over
        // their last half turn, 7e-6 off their edges against `1e-5`, closed three levels under
        // the first pieces everywhere: 532 pieces each before. Only `cover_raised_trims` asks
        // for it, which reads no bound at most `enough`; `trim_raise_distance` lowers a raise
        // to such a bound, so there the near pass does not run (`topology.brep_mirror`'s
        // endcaps kept 7.4537e-3 that way, not the leap's 7.4463e-3). The far pass is as it
        // was.)
        if any_within_enough && enough.is_finite() && target > c_slack {
            let target_gap = (Ivl::from(target) - Ivl::from(c_slack)).lo;
            let far = net.far_from_origin || curve_is_far_from_origin(cn);
            if target_gap > 0.0 && (far || leap) {
                if let Some(g) = run(
                    psi,
                    cn,
                    net,
                    enough,
                    target_gap,
                    &[],
                    false,
                    far,
                    leap && !far,
                    grid_no_use,
                    &mut endpoints,
                )? {
                    if g.is_finite() && g <= enough && g <= over {
                        return Ok(Some(g));
                    }
                }
                budget_stopped.set(false);
            }
        }
        // A same-parameter pair far from the origin is enclosed centred from the first pass: its
        // caller asks for the gap itself, often past `enough`, and uncentred the pieces' second
        // terms stop at the coordinates' rounding, not at the gap, so the passes run to
        // [`MAX_PIECES`] before `recentred_retry` bounds the pair moved. A fitted pair keeps its
        // uncentred passes, and with them its raised tolerances.
        let centre = !fitted && (net.far_from_origin || curve_is_far_from_origin(cn));
        let mut first = run(
            psi,
            cn,
            net,
            enough,
            over,
            &[],
            collapse_unproved,
            centre,
            false,
            grid_no_use,
            &mut endpoints,
        )?;
        // (#22820: when `collapse_unproved` is enabled and `first` stopped on the piece budget
        // with every evaluated endpoint within `enough`, do not spend thousands of knot cuts or
        // a recentred retry — whose `enough - slack` can also lift the piece cap — on a trim the
        // caller already treats as covered.)
        if collapse_unproved && first.is_none() && budget_stopped.get() {
            return Ok(None);
        }
        if not_needed.get() {
            return Ok(None);
        }
        let mut cuts: Vec<f64> = Vec::new();
        if !first.is_some_and(|g| g <= enough) {
            cuts = psi
                .u
                .iter()
                .copied()
                .filter(|&x| r0 < x && x < r1)
                .collect();
            cuts.dedup();
            if !cuts.is_empty() {
                if let Some(g) = run(
                    psi,
                    cn,
                    net,
                    enough,
                    over,
                    &cuts,
                    collapse_unproved,
                    centre,
                    false,
                    below(first),
                    &mut endpoints,
                )? {
                    first = Some(first.map_or(g, |b| b.min(g)));
                }
            }
        }
        drop(endpoints);
        if not_needed.get() {
            return Ok(None);
        }
        recentred_retry(first, [enough, over], cn, net, |cn, net, enough| {
            // Translation rounds the points in the enclosure, so it gets its own cache.
            run(
                psi,
                cn,
                net,
                enough,
                over,
                &cuts,
                collapse_unproved,
                false,
                false,
                below(first),
                &mut BTreeMap::new(),
            )
        })
    };
    let mut bound = with_psi(&psi)?;
    // Any reparametrisation gives a bound. A line's against a trim of degree 1 corresponds
    // by their common parameter as it stands (on a plane, the image is the line itself), and
    // the fitted `psi` only adds its own steps, each as long as the curve's speed makes it:
    // `primitive.api_primitives` gen1108, a line 5.5e8 long bounded at 1.4e-3 and 1e4 against
    // its trims, 1e-7 by samples. The identity is tried there too, the smaller bound kept.
    if fitted && cn.p == 1 && wn.p == 1 && !not_needed.get() && !bound.is_some_and(|g| g <= enough)
    {
        if let Some(identity) = hermite_psi(&[(r0, r0), (r1, r1)], range) {
            if let Some(g) = with_psi(&identity)? {
                bound = Some(bound.map_or(g, |b| b.min(g)));
            }
        }
    }
    // (not kept: no bound was worked out, and another caller may need one)
    if not_needed.get() {
        return Ok(TrimBoundOutcome::Unproved);
    }
    // (the cutoff applies to the bound returned, the curve's slack included: a gap at most
    // `over` whose slack takes it past `over` is above it too)
    let outcome = match bound {
        Some(b) if b.is_finite() && b <= over => TrimBoundOutcome::Proved(b),
        Some(_) => TrimBoundOutcome::ExceedsOver,
        None if budget_stopped.get() => TrimBoundOutcome::BudgetStopped,
        None => TrimBoundOutcome::Unproved,
    };
    finish(memo_key, outcome)
}

/// Not upstream (WR-450, #18923): [`trim_image_gap_bound`] for an edge curve that is a curve
/// on a surface, `C(r) = S_c(W_c(r))` (`CrvOnSurf`: its UV curve `W_c` on its own surface
/// `S_c`, as it evaluates), against the trim `uv` (`W`) on `surface` (`S`). The same
/// reparametrised bisection: for each piece `[a, b]` of the trim's parameter `s`, the gap
/// `g = C(ψ(s)) - S(W(s))` is at most its end values plus `h^2 / 8 sup |g''|` (or `h sup |g'|`
/// where either side may not be C^1 inside the piece), with the curve side's derivatives
/// lifted by the chain rule from `W_c`'s NURBS data (enclosed over the range `ψ` sweeps) and
/// `S_c`'s exact net's partials over the box `W_c` sweeps there ([`NetSurface::partials`]):
/// `C' = S_u u' + S_v v'`, `C'' = S_uu u'^2 + 2 S_uv u'v' + S_vv v'^2 + S_u u'' + S_v v''`.
/// Each net's slack past its end is added to the piece (and to its end values), and each
/// net's own distance to its surface ([`bisection_residual`]) to the bound. Every
/// coefficient is in outward-rounded interval arithmetic.
///
/// `None` when it is not enclosed: `curve` not a curve on a surface, either UV curve without
/// exact data (or one evaluated with rounding, a UV line's), a surface without an exact net,
/// a range past either UV curve's domain or not finite, or a piece the bisection cannot
/// bound. The work is [`bisect`]'s, bounded by [`MAX_PIECES`].
///
/// # Errors
///
/// The kernel's unported and cancelled statuses.
pub fn crv_on_surf_trim_gap_bound(
    k: &Kernel,
    surface: &Surface,
    curve: &Curve,
    uv: &Curve,
    range: [f64; 2],
    floor: f64,
) -> Result<Option<f64>> {
    use crate::curve::curve::CurveKind;
    use crate::error::ignored;

    let CurveKind::CrvOnSurf(cos) = curve.kind() else {
        return Ok(None);
    };
    let [lo, hi] = range;
    if !(floor.is_finite() && floor >= 0.0 && lo.is_finite() && hi.is_finite() && lo < hi) {
        return Ok(None);
    }
    k.check_cancelled(OP)?;
    let (Some((wc, wc_slack)), Some((wn, w_slack))) = (
        exact_curve_data(cos.uv_curve(), true)?,
        exact_curve_data(uv, true)?,
    ) else {
        return Ok(None);
    };
    // (the trim exact; the curve's UV curve exact, or a UV line enclosed as its NURB with
    // its analytic evaluation's slack, `wc_slack` apart in UV, carried to `S_c`)
    if w_slack != 0.0 {
        return Ok(None);
    }
    let line_slack = if wc_slack == 0.0 {
        0.0
    } else {
        let CurveKind::Line(l) = cos.uv_curve().kind() else {
            return Ok(None);
        };
        let nurb = l.base_with_nurb()?;
        let Ok(ends) = nurb.control_points() else {
            return Ok(None);
        };
        match uv_line_slack_on_surface(k, cos.surface(), ends, wc_slack)? {
            Some(x) => x,
            None => return Ok(None),
        }
    };
    let within = |n: &NurbsCurve| match (n.u.get(n.p), n.u.get(n.n)) {
        (Some(&d0), Some(&d1)) => d0 <= lo && hi <= d1,
        _ => false,
    };
    if !(within(&wc) && within(&wn)) {
        return Ok(None);
    }
    let probes = |c: &Curve| -> Result<Option<Vec<Point2>>> {
        let mut out = Vec::new();
        for i in 0..TRIM_PROBES {
            let t = if i + 1 == TRIM_PROBES {
                hi
            } else {
                lo + (hi - lo) * (i as f64) / ((TRIM_PROBES - 1) as f64)
            };
            let Some(p) = ignored(c.evaluate_point(k, t))? else {
                return Ok(None);
            };
            out.push(Point2::new(p.x, p.y));
        }
        Ok(Some(out))
    };
    let (Some(face_probes), Some(curve_probes)) = (probes(uv)?, probes(cos.uv_curve())?) else {
        return Ok(None);
    };
    let (Some(face_net), Some(curve_net)) = (
        NetSurface::of_exact(k, surface, &face_probes)?,
        NetSurface::of_exact(k, cos.surface(), &curve_probes)?,
    ) else {
        return Ok(None);
    };
    let (Some(r_face), Some(r_curve)) = (
        bisection_residual(k, surface, &face_net, None)?,
        bisection_residual(k, cos.surface(), &curve_net, None)?,
    ) else {
        return Ok(None);
    };
    let residual = (Ivl::from(r_face) + Ivl::from(r_curve)).hi;
    if !residual.is_finite() {
        return Ok(None);
    }
    let knots: Vec<f64> = wc.u.iter().chain(wn.u.iter()).copied().collect();
    let Some(psi) = reparametrisation(k, surface, curve, uv, range, &knots, floor)? else {
        return Ok(None);
    };
    if !kinks(&psi, lo, hi).is_empty() {
        return Ok(None);
    }
    let curve_kinks = kinks(&wc, lo, hi);
    let trim_kinks = kinks(&wn, lo, hi);
    let add = |a: f64, b: f64| (Ivl::from(a) + Ivl::from(b)).hi;
    // (the gap at one trim parameter, both nets' slacks past their ends added)
    let endpoint = |t: f64| -> Result<Option<f64>> {
        let at = Ivl::from(t);
        let Some(r) = psi_over(&psi, at, 0, range)? else {
            return Ok(None);
        };
        let Some(&r0) = r.first() else {
            return Ok(None);
        };
        let wcp = curve_derivs_over(&wc, r0, 0, None)?;
        let w = curve_derivs_over(&wn, at, 0, None)?;
        if wcp.is_empty() || w.is_empty() {
            return Ok(None);
        }
        let (cp, c_slack) = curve_net.partials(&wcp, 0, 0)?;
        let (sp, s_slack) = face_net.partials(&w, 0, 0)?;
        let Some(g) = norm_upper(minus(cp.at(0, 0), sp.at(0, 0))) else {
            return Ok(None);
        };
        let g = add(add(g, c_slack), s_slack);
        Ok(g.is_finite().then_some(g))
    };
    let piece = |a: f64, b: f64| -> Result<Option<PieceBound>> {
        let mut ends = 0.0_f64;
        for t in [a, b] {
            let Some(g) = endpoint(t)? else {
                return Ok(None);
            };
            ends = ends.max(g);
        }
        let span = Ivl::new(a, b);
        let Some(r) = psi_over(&psi, span, 2, range)? else {
            return Ok(None);
        };
        let (Some(&r0), Some(&p1), Some(&p2)) = (r.first(), r.get(1), r.get(2)) else {
            return Ok(None);
        };
        let wcd = uv_derivs_over(&wc, r0, 2)?;
        let wd = uv_derivs_over(&wn, span, 2)?;
        let (Some(c1w), Some(c2w), Some(w1)) = (wcd.get(1), wcd.get(2), wd.get(1)) else {
            return Ok(None);
        };
        let (u1, v1) = (c1w.x, c1w.y);
        let (u2, v2) = (c2w.x, c2w.y);
        // (the curve side's first two derivatives in `r`, where `S_c` is C^1 across every
        // knot line the box crosses; else its first alone, the one-sided partials hulled)
        let lifted = match curve_net.partials(&wcd, 2, 1) {
            Ok((p, slack)) => {
                let c1 = plus(scaled(p.at(1, 0), u1), scaled(p.at(0, 1), v1));
                let mut c2 = scaled(p.at(2, 0), u1 * u1);
                c2 = plus(c2, scaled(p.at(1, 1), Ivl::from(2.0) * u1 * v1));
                c2 = plus(c2, scaled(p.at(0, 2), v1 * v1));
                c2 = plus(c2, scaled(p.at(1, 0), u2));
                c2 = plus(c2, scaled(p.at(0, 1), v2));
                (c1, Some(c2), slack)
            }
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => {
                let (p, slack) = curve_net.partials(&wcd, 1, 0)?;
                let c1 = plus(scaled(p.at(1, 0), u1), scaled(p.at(0, 1), v1));
                (c1, None, slack)
            }
        };
        let (c1, c2, c_slack) = lifted;
        let cp = scaled(c1, p1);
        let h = Ivl::from(b) - Ivl::from(a);
        let corner = trim_kinks.iter().any(|&x| a < x && x < b)
            || curve_kinks.iter().any(|&x| r0.lo < x && x < r0.hi);
        match c2 {
            Some(c2) if !corner => {
                let cpp = plus(scaled(c2, p1 * p1), scaled(c1, p2));
                let Some((term, slack)) = second_term(&face_net, &wd, cp, cpp, h, false)? else {
                    return Ok(None);
                };
                Ok(PieceBound::with(ends, term, add(slack, c_slack)))
            }
            _ => {
                let (p, slack) = face_net.partials(&wd, 1, 0)?;
                let sw = plus(scaled(p.at(1, 0), w1.x), scaled(p.at(0, 1), w1.y));
                let Some(m) = norm_upper(minus(cp, sw)) else {
                    return Ok(None);
                };
                Ok(PieceBound::with(
                    ends,
                    h * Ivl::from(m),
                    add(slack, c_slack),
                ))
            }
        }
    };
    let Some(gap) = bisect(
        range,
        FIRST_PIECES,
        &trim_kinks,
        CLOSE_RELATIVE,
        floor,
        [f64::NEG_INFINITY, f64::INFINITY],
        None,
        |a, b| {
            k.check_cancelled(OP)?;
            piece(a, b)
        },
    )?
    else {
        return Ok(None);
    };
    let bound = add(add(gap, residual), line_slack);
    Ok(bound.is_finite().then_some(bound))
}

/// Not upstream (#18923): [`trim_image_gap_bound`] for a B-spline trim whose domain
/// `[d0, d1]` ends inside `range` while the curve's domain holds all of it. Such a trim is
/// evaluated clamped (out-of-bounds evaluation off: `BSplineCurve::evaluate_point`), so on
/// `[lo, d0]` it is `W(d0)` and on `[d1, hi]` it is `W(d1)`, both points of the image over
/// `[d0', d1'] = [max(lo, d0), min(hi, d1)]`. That inner range is bounded by
/// [`trim_image_gap_bound`] at `B`, its reparametrisation fixing its ends, so
/// `|C(d0') - S(W(d0'))| <= B`; a curve point `C(t)` with `t` in a sliver is then within
/// `|C(t) - C(d0')| + B` of the image, and `|C(t) - C(d0')| <= (d0' - lo) max |C'|` over the
/// sliver ([`curve_derivs_over`], the curve's exact data), plus twice the curve's slack
/// (its evaluation's distance from that data at either point). The bound is `B` plus the
/// larger sliver's term, every step rounded up.
///
/// `None` where the trim is not such a B-spline (out-of-bounds evaluation on, or its domain
/// holds `range`), the curve's exact data or domain does not hold `range`, the inner range
/// is empty, or [`trim_image_gap_bound`] encloses nothing on it.
///
/// # Errors
///
/// The kernel's unported and cancelled statuses.
pub fn clamped_trim_gap_bound(
    k: &Kernel,
    surface: &Surface,
    curve: &Curve,
    uv: &Curve,
    [lo, hi]: [f64; 2],
    floor: f64,
) -> Result<Option<f64>> {
    use crate::curve::curve::CurveKind;

    if !(lo.is_finite() && hi.is_finite() && lo < hi) {
        return Ok(None);
    }
    let CurveKind::BSpline(bs) = uv.kind() else {
        return Ok(None);
    };
    if bs.is_out_of_bounds_enabled() {
        return Ok(None);
    }
    let (Some((cn, c_slack)), Some((wn, _))) =
        (exact_curve_data(curve, false)?, exact_curve_data(uv, true)?)
    else {
        return Ok(None);
    };
    let (Some(&c0), Some(&c1), Some(&d0), Some(&d1)) = (
        cn.u.get(cn.p),
        cn.u.get(cn.n),
        wn.u.get(wn.p),
        wn.u.get(wn.n),
    ) else {
        return Ok(None);
    };
    if !(c0 <= lo && hi <= c1) || (d0 <= lo && hi <= d1) {
        return Ok(None);
    }
    let (a, b) = (lo.max(d0), hi.min(d1));
    if a.partial_cmp(&b) != Some(core::cmp::Ordering::Less) {
        return Ok(None);
    }
    let Some(inner) = trim_image_gap_bound(k, surface, curve, uv, [a, b], floor)? else {
        return Ok(None);
    };
    let mut worst = Ivl::from(0.0);
    for (s0, s1) in [(lo, a), (b, hi)] {
        if s0.partial_cmp(&s1) != Some(core::cmp::Ordering::Less) {
            continue;
        }
        let d = curve_derivs_over(&cn, Ivl::new(s0, s1), 1, None)?;
        let Some(m) = d.get(1).copied().and_then(norm_upper) else {
            return Ok(None);
        };
        let term = (Ivl::from(s1) - Ivl::from(s0)) * Ivl::from(m)
            + Ivl::from(c_slack)
            + Ivl::from(c_slack);
        if term.hi > worst.hi {
            worst = term;
        }
    }
    let bound = (Ivl::from(inner) + worst).hi;
    Ok(bound.is_finite().then_some(bound))
}

/// Not upstream (#18166): the bound `first` of a curve against a surface (`None` where it is
/// not enclosed), tightened where it is above `enough` (or not enclosed) and the curve lies
/// far from the origin for its size ([`recentre`]): `run` bounds the same pair with both moved
/// by `-T`, `T` the middle of the curve's control points, and the smaller bound is kept.
///
/// Far from the origin the interval enclosures widen with the coordinates themselves, not
/// with the geometry: a rational curve's derivative `(A' - w' C) / w` encloses `A'` and
/// `w' C` apart, each as wide as the coordinate `C` is large, so the second-order term of a
/// piece stops shrinking with it, and the bisection runs out of pieces with the bound held
/// there (`primitive.api_primitives` gen0353: an ellipse at `z = 4.5e8`, 1.2e-7 from its
/// faces by samples, bounded at 4.76e4; gen0748: lines at 6e9, 9.5e-7 by samples, bounded
/// at 1.2e-4). A translation keeps every distance, so it only moves the coordinates the
/// enclosures widen with.
///
/// The moved data are rounded ([`translated_pw`]): each control point lands within its
/// slack of the exact moved point, so each moved NURBS (positive weights: its points are
/// convex combinations of the control points) is within its largest slack of the exact
/// moved curve or surface, and the bound of the moved pair plus both slacks bounds the
/// distance of the given pair. `run` is given `enough` less those slacks; a moved bound that
/// is not finite, or past `over`, keeps `first`.
///
/// # Errors
///
/// Those of `run`.
fn recentred_retry(
    first: Option<f64>,
    [enough, over]: [f64; 2],
    cn: &NurbsCurve,
    net: &NetSurface,
    run: impl FnOnce(&NurbsCurve, &NetSurface, f64) -> Result<Option<f64>>,
) -> Result<Option<f64>> {
    if first.is_some_and(|g| g <= enough) {
        return Ok(first);
    }
    let Some(t) = recentre(cn) else {
        return Ok(first);
    };
    let (Some((moved_curve, curve_slack)), Some((moved_net, net_slack))) =
        (translated_curve(cn, t), net.translated(t))
    else {
        return Ok(first);
    };
    let slack = (Ivl::from(curve_slack) + Ivl::from(net_slack)).hi;
    let moved_enough = (Ivl::from(enough) - Ivl::from(slack)).lo;
    let Some(moved) = run(&moved_curve, &moved_net, moved_enough)? else {
        return Ok(first);
    };
    let moved = (Ivl::from(moved) + Ivl::from(slack)).hi;
    if !(moved.is_finite() && moved <= over) {
        return Ok(first);
    }
    Ok(Some(first.map_or(moved, |g| g.min(moved))))
}

/// The middle `T` of the box of `cn`'s control points, where some coordinate of it is larger
/// than the box's diagonal (the curve lies farther from the origin than its size, so its
/// coordinates, not its shape, set the enclosures' width: [`recentred_retry`]); `None` near
/// the origin, or for data that are not finite or a weight that is not positive.
fn recentre(cn: &NurbsCurve) -> Option<[f64; 3]> {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for p in cn.pw.chunks_exact(4) {
        let [x, y, z, w] = [*p.first()?, *p.get(1)?, *p.get(2)?, *p.get(3)?];
        if !(w.is_finite() && w > 0.0) {
            return None;
        }
        for (i, c) in [x, y, z].into_iter().enumerate() {
            let c = c / w;
            if !c.is_finite() {
                return None;
            }
            let (l, h) = (lo.get_mut(i)?, hi.get_mut(i)?);
            *l = l.min(c);
            *h = h.max(c);
        }
    }
    let [l0, l1, l2] = lo;
    let [h0, h1, h2] = hi;
    let t = [0.5 * (l0 + h0), 0.5 * (l1 + h1), 0.5 * (l2 + h2)];
    let size = (det::powi(h0 - l0, 2) + det::powi(h1 - l1, 2) + det::powi(h2 - l2, 2)).sqrt();
    let far = t.iter().fold(0.0_f64, |m, c| m.max(c.abs()));
    (far.is_finite() && size.is_finite() && far > size).then_some(t)
}

/// The homogeneous control points `pw` (`(x w, y w, z w, w)` each) moved by `-t`, rounded,
/// with a slack no moved point is farther than from the exact moved point `x - t`.
///
/// Each moved coordinate is `X' = fl(X - fl(w t))`, so `|X' - (X - w t)| <= u |w t| +
/// u |X'| / (1 - u)` (`u` the unit roundoff), and the moved point's coordinate `X' / w` is
/// within `u (|t| + |X'| / w / (1 - u))` of `x - t`: bounded by `(|t| + fl(|X'| / w)) * 2u`
/// (twice `u` covers the quotient's rounding and the `1 / (1 - u)`), the three coordinates'
/// norm rounded up. `None` for data that are not finite or a weight that is not positive.
fn translated_pw(pw: &[f64], t: [f64; 3]) -> Option<(Vec<f64>, f64)> {
    let mut out = Vec::new();
    let mut slack = 0.0_f64;
    for p in pw.chunks_exact(4) {
        let [x, y, z, w] = [*p.first()?, *p.get(1)?, *p.get(2)?, *p.get(3)?];
        if !(w.is_finite() && w > 0.0) {
            return None;
        }
        let mut sq = Ivl::from(0.0);
        for (c, tc) in [x, y, z].into_iter().zip(t) {
            let moved = c - w * tc;
            if !moved.is_finite() {
                return None;
            }
            out.push(moved);
            let e = (Ivl::from(tc.abs()) + Ivl::from(moved.abs()) / Ivl::from(w))
                * Ivl::from(f64::EPSILON);
            sq = sq + e * e;
        }
        out.push(w);
        slack = slack.max(sq.sqrt().hi);
    }
    (out.len() == pw.len() && slack.is_finite()).then_some((out, slack))
}

/// `cn` moved by `-t` ([`translated_pw`]), with its slack.
fn translated_curve(cn: &NurbsCurve, t: [f64; 3]) -> Option<(NurbsCurve, f64)> {
    let (pw, slack) = translated_pw(&cn.pw, t)?;
    Some((
        NurbsCurve {
            p: cn.p,
            n: cn.n,
            u: cn.u.clone(),
            pw,
        },
        slack,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Point3;
    use crate::nurbs::crv_basic::Curve as NurbCurve;
    use crate::nurbs::math::{CPoint, NOW};
    use crate::surface::surface::trim_row_gap::affine_row_trim_gap_bound;
    use cad_geom::interval::next_down;

    use crate::surface::surface::composed_trim_gap::{
        bezier_segment, binomial, composed_inputs, composed_piece_bound, coordinate, fit_in_span,
        net_patch, refined_ratio_bound, run_on_difference, run_on_slack, split_bezier,
        NEAR_MAX_DEGREE,
    };

    /// A line `lift` above a box's top face, inside it: its gap to the top face's plane is
    /// `lift` everywhere, so the bound is at least `lift` and, the line and the plane being
    /// polynomial, no more than rounding above it; the faces it is far from bound it far.
    #[test]
    fn a_line_above_a_face_is_bounded_by_its_height() {
        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 2.0, 3.0)
            .unwrap();
        let lift = 6.8e-5;
        let z = 3.0 + lift;
        let line = NurbCurve::new(
            vec![CPoint::new(0.2, 0.3, z, NOW), CPoint::new(0.7, 1.6, z, NOW)],
            1,
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        let line = BSplineCurve::from_nurb(line, 3, false);
        let mut bounds = Vec::new();
        for f in crate::query::api_queries::get_faces(&b).unwrap() {
            if let Some(g) = curve_face_gap_bound(&k, &b, f, &line, [0.0, 1.0], 1e-7).unwrap() {
                bounds.push(g);
            }
        }
        let nearest = bounds.iter().copied().fold(f64::INFINITY, f64::min);
        assert!(
            nearest >= lift && nearest <= lift * (1.0 + 1e-6),
            "{nearest:e} against {lift:e}: {bounds:?}"
        );
        // an empty or reversed range encloses nothing
        let top = crate::query::api_queries::get_faces(&b).unwrap();
        assert!(top.iter().all(|f| {
            curve_face_gap_bound(&k, &b, *f, &line, [0.5, 0.5], 1e-7)
                .unwrap()
                .is_none()
        }));
    }

    /// [`curve_face_gap_bound_capped`] answers as [`curve_face_gap_bound`] does wherever the full
    /// bound is above the cap (the same bits), has a bound where it has one, and gives one at
    /// most the cap where the full bound is: a maximum with the cap is the same either way.
    #[test]
    fn a_capped_face_gap_bound_is_the_full_bound_above_its_cap() {
        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 2.0, 3.0)
            .unwrap();
        let lift = 6.8e-5;
        let z = 3.0 + lift;
        let line = NurbCurve::new(
            vec![CPoint::new(0.2, 0.3, z, NOW), CPoint::new(0.7, 1.6, z, NOW)],
            1,
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        let line = BSplineCurve::from_nurb(line, 3, false);
        let mut with_bound = 0;
        for f in crate::query::api_queries::get_faces(&b).unwrap() {
            let full = curve_face_gap_bound(&k, &b, f, &line, [0.0, 1.0], 1e-7).unwrap();
            let none =
                curve_face_gap_bound_capped(&k, &b, f, &line, [0.0, 1.0], 1e-7, None).unwrap();
            assert_eq!(full.map(f64::to_bits), none.map(f64::to_bits));
            for cap in [
                1e-6,
                lift,
                2.0 * lift,
                1e-3,
                1.0,
                100.0,
                f64::INFINITY,
                f64::NAN,
                -1.0,
            ] {
                let capped =
                    curve_face_gap_bound_capped(&k, &b, f, &line, [0.0, 1.0], 1e-7, Some(cap))
                        .unwrap();
                assert_eq!(full.is_some(), capped.is_some(), "face {f:?}, cap {cap:e}");
                if let (Some(full), Some(capped)) = (full, capped) {
                    if full > cap || cap.is_nan() {
                        assert_eq!(full.to_bits(), capped.to_bits(), "face {f:?}, cap {cap:e}");
                    } else {
                        assert!(capped <= cap, "face {f:?}, cap {cap:e}: {capped:e}");
                    }
                }
            }
            with_bound += usize::from(full.is_some());
        }
        assert!(with_bound > 0);
    }

    /// The pieces of a bisection that share a parameter share the end value there: a piece
    /// bounded with the end values the pieces before it kept is the piece bounded alone, to
    /// the bit, whichever order the pieces come in.
    #[test]
    fn a_piece_with_kept_end_values_is_the_piece_alone() {
        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 2.0, 3.0)
            .unwrap();
        let line = NurbCurve::new(
            vec![
                CPoint::new(0.2, 0.3, 3.0, NOW),
                CPoint::new(0.7, 1.6, 3.0, NOW),
            ],
            1,
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        let line = BSplineCurve::from_nurb(line, 3, false);
        let mut checked = 0;
        for f in crate::query::api_queries::get_faces(&b).unwrap() {
            let rec = b.face(f).unwrap();
            let Some(s) = rec.surface.as_ref() else {
                continue;
            };
            let s = s.clone_for_evaluation().unwrap();
            let Some((net, w)) = correspondence(&k, &s, &rec.uv_domain, &line, [0.0, 1.0]).unwrap()
            else {
                continue;
            };
            let (cn, wn) = (NurbsCurve::of(&line).unwrap(), NurbsCurve::of(&w).unwrap());
            let mut kept = std::collections::HashMap::new();
            let bits = |p: Option<PieceBound>| {
                p.map(|p| [p.ends, p.term, p.slack, p.with_slack].map(f64::to_bits))
            };
            // the halves of a piece, the piece, and the pieces either side, in turn
            for (a, c) in [
                (0.0, 0.5),
                (0.5, 1.0),
                (0.0, 1.0),
                (0.25, 0.75),
                (0.5, 0.75),
                (0.25, 0.5),
            ] {
                let alone = piece(&cn, &wn, &net, a, c).unwrap();
                let shared = piece_with_ends(&cn, &wn, &net, a, c, &mut kept).unwrap();
                assert_eq!(bits(alone), bits(shared), "face {f:?}, piece {a}..{c}");
                checked += 1;
            }
        }
        assert!(checked > 0);
    }

    /// A bisection that closes its pieces at `enough` keeps the flag of unbounded pieces clear
    /// where every piece it evaluated had a bound, answers at most `enough` where the full
    /// bound is, and is the full bound to the bit where that is above `enough`.
    #[test]
    fn a_bisection_closed_at_enough_flags_no_unbounded_piece_where_all_are_bounded() {
        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 2.0, 3.0)
            .unwrap();
        let lift = 6.8e-5;
        let z = 3.0 + lift;
        let line = NurbCurve::new(
            vec![CPoint::new(0.2, 0.3, z, NOW), CPoint::new(0.7, 1.6, z, NOW)],
            1,
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        let line = BSplineCurve::from_nurb(line, 3, false);
        let mut checked = 0;
        for f in crate::query::api_queries::get_faces(&b).unwrap() {
            let rec = b.face(f).unwrap();
            let Some(s) = rec.surface.as_ref() else {
                continue;
            };
            let s = s.clone_for_evaluation().unwrap();
            let Some((net, w)) = correspondence(&k, &s, &rec.uv_domain, &line, [0.0, 1.0]).unwrap()
            else {
                continue;
            };
            let full = certified_gap(&k, &line, &w, &net, [0.0, 1.0], FIRST_PIECES, 1e-7).unwrap();
            for enough in [1e-6, lift, 1e-3, 1.0] {
                let unbounded = Cell::new(false);
                let within = certified_gap_within(
                    &k,
                    &line,
                    &w,
                    &net,
                    [0.0, 1.0],
                    FIRST_PIECES,
                    1e-7,
                    enough,
                    Some(&unbounded),
                )
                .unwrap();
                assert_eq!(
                    full.is_some(),
                    within.is_some(),
                    "face {f:?}, enough {enough:e}"
                );
                assert!(!unbounded.get(), "face {f:?}, enough {enough:e}");
                if let (Some(full), Some(within)) = (full, within) {
                    if full > enough {
                        assert_eq!(full.to_bits(), within.to_bits(), "face {f:?}");
                    } else {
                        assert!(within <= full.max(enough), "face {f:?}");
                    }
                }
                checked += 1;
            }
            // a curve whose end values overflow has no piece with a bound: the flag is set and
            // nothing is answered
            let far = NurbCurve::new(
                vec![
                    CPoint::new(1e200, 1e200, 1e200, NOW),
                    CPoint::new(-1e200, 1e200, 1e200, NOW),
                ],
                1,
                vec![0.0, 0.0, 1.0, 1.0],
            )
            .unwrap();
            let far = BSplineCurve::from_nurb(far, 3, false);
            let unbounded = Cell::new(false);
            let none = certified_gap_within(
                &k,
                &far,
                &w,
                &net,
                [0.0, 1.0],
                FIRST_PIECES,
                1e-7,
                1.0,
                Some(&unbounded),
            )
            .unwrap();
            assert!(none.is_none() && unbounded.get(), "face {f:?}: {none:?}");
        }
        assert!(checked > 0);
    }

    /// A cylinder face's bound counts the cone's distance off its net (#20643 review): each
    /// curve is the face net's image of an axial line at `e` before the `u` end, so its gap
    /// to the net is rounding, and the face's point there is the formula's, off it by up to
    /// the residual ([`net_to_surface_bound`]). The bound holds the formula point's distance
    /// from the line and the residual. (Within the seam snap, about 1e-7 before the end, the
    /// curve's nearest points jump across the seam and no bound is given.)
    #[test]
    fn a_cylinder_faces_gap_bound_counts_its_net_residual() {
        use crate::surface::surface::SurfaceKind;
        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_cylinder(&mut k, Point3::ZERO, 12.5, 3.0)
            .unwrap();
        let mut checked = 0;
        for f in crate::query::api_queries::get_faces(&b).unwrap() {
            let rec = b.face(f).unwrap();
            let Some(s) = rec.surface.as_ref() else {
                continue;
            };
            let s = s.clone_for_evaluation().unwrap();
            let SurfaceKind::Cone(c) = s.kind() else {
                continue;
            };
            let d = &rec.uv_domain;
            let (v0, v1) = (d.v_interval().min(), d.v_interval().max());
            for e in [1e-2, 1e-3, 3e-4, 1e-4, 1e-5, 1e-6, 3e-7, 1.5e-7] {
                let u = d.u_interval().max() - e;
                let n0 = c.rev.base.evaluate_point(Point2::new(u, v0)).unwrap();
                let n1 = c.rev.base.evaluate_point(Point2::new(u, v1)).unwrap();
                let line = NurbCurve::new(
                    vec![
                        CPoint::new(n0.x, n0.y, n0.z, NOW),
                        CPoint::new(n1.x, n1.y, n1.z, NOW),
                    ],
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                )
                .unwrap();
                let line = BSplineCurve::from_nurb(line, 3, false);
                let axis = (n1 - n0) * (1.0 / (n1 - n0).length());
                let p = s
                    .evaluate_point(&k, Point2::new(u, 0.5 * (v0 + v1)))
                    .unwrap();
                let off = p - n0;
                let across = (off - axis * off.dot(axis)).length();
                let g = curve_face_gap_bound(&k, &b, f, &line, [0.0, 1.0], 1e-14)
                    .unwrap()
                    .unwrap();
                assert!(g >= across, "{e:e}: {g:e} under {across:e}");
                let (net, w) = correspondence(&k, &s, d, &line, [0.0, 1.0])
                    .unwrap()
                    .unwrap();
                let residual = cone_net_offset(&k, &s, &net, Some(&w)).unwrap().unwrap();
                assert!(
                    g >= residual,
                    "{e:e}: {g:e} under the residual {residual:e}"
                );
                // (the residual is the line's box's: the seam's tear only near the seam)
                let whole = net_to_surface_bound(&k, &s, &net.net).unwrap().unwrap();
                assert!(residual <= whole, "{e:e}: {residual:e} over {whole:e}");
                if e >= 1e-4 {
                    assert!(
                        residual * 100.0 < whole,
                        "{e:e}: {residual:e} not local against {whole:e}"
                    );
                }
            }
            checked += 1;
        }
        assert_eq!(checked, 1);
    }

    /// A trim's bound counts its cone's distance off the net over the trim's UV box only
    /// (#20643): on a full-turn cylinder of radius 12.5 the net is torn from the formula by
    /// up to 1.05e-7 at the seam (`Ellipse::step_inversion`'s snap), which a trim along an
    /// axial line halfway round never reaches. Its edge is the net's image of that line, so
    /// the trim's bound is rounding and the residual over its box; with the whole net's
    /// residual counted it carried the seam's tear (above 1e-8) and the stitch and kept-trim
    /// covers raised edges far from any seam by it.
    #[test]
    fn a_trim_away_from_the_seam_carries_no_seam_tear() {
        use crate::surface::surface::SurfaceKind;
        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_cylinder(&mut k, Point3::ZERO, 12.5, 3.0)
            .unwrap();
        let mut checked = 0;
        for f in crate::query::api_queries::get_faces(&b).unwrap() {
            let rec = b.face(f).unwrap();
            let Some(s) = rec.surface.as_ref() else {
                continue;
            };
            let mut s = s.clone_for_evaluation().unwrap();
            let _ = s.set_owner(None);
            let SurfaceKind::Cone(c) = s.kind() else {
                continue;
            };
            let d = &rec.uv_domain;
            let (u0, u1) = (d.u_interval().min(), d.u_interval().max());
            let (v0, v1) = (d.v_interval().min(), d.v_interval().max());
            let net = NetSurface::of(&k, &s, &[]).unwrap().unwrap();
            let whole = bisection_residual(&k, &s, &net, None).unwrap().unwrap();
            assert!(whole > 1e-8, "the seam tear {whole:e}");
            for at in [0.25, 0.5, 0.75] {
                let u = u0 + (u1 - u0) * at;
                let n0 = c.rev.base.evaluate_point(Point2::new(u, v0)).unwrap();
                let n1 = c.rev.base.evaluate_point(Point2::new(u, v1)).unwrap();
                let line = NurbCurve::new(
                    vec![
                        CPoint::new(n0.x, n0.y, n0.z, NOW),
                        CPoint::new(n1.x, n1.y, n1.z, NOW),
                    ],
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                )
                .unwrap();
                let line = Curve::from(BSplineCurve::from_nurb(line, 3, false));
                let trim = NurbCurve::new(
                    vec![CPoint::new(u, v0, 0.0, 1.0), CPoint::new(u, v1, 0.0, 1.0)],
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                )
                .unwrap();
                let trim = Curve::from(BSplineCurve::from_nurb(trim, 2, false));
                let (wn, _) = exact_curve_data(&trim, true).unwrap().unwrap();
                let local = bisection_residual(&k, &s, &net, nurbs_uv_box(&wn))
                    .unwrap()
                    .unwrap();
                assert!(local * 100.0 < whole, "{at}: {local:e} against {whole:e}");
                let g = trim_image_gap_bound(&k, &s, &line, &trim, [0.0, 1.0], 1e-14)
                    .unwrap()
                    .unwrap();
                assert!(g >= local, "{at}: {g:e} under the residual {local:e}");
                assert!(g < 1e-9, "{at}: {g:e} carries the seam tear {whole:e}");
                let at_once =
                    structured_trim_image_gap_bound(&k, &s, &line, &trim, [0.0, 1.0]).unwrap();
                if let Some(x) = at_once {
                    assert!(x >= local && x < 1e-9, "{at}: structured {x:e}");
                }
            }
            checked += 1;
        }
        assert_eq!(checked, 1);
    }

    /// The full-turn cylinder of radius 12.5 that `create_cylinder` builds about `at`, its
    /// surface, the row of its net at the low `v` lifted `eps` off the axis (`x, y` of every
    /// control point scaled by `1 + eps`, its weights unchanged), the UV line under that row,
    /// and the net's `u` domain.
    ///
    /// At `at` far from the origin the enclosures round far below the seam's tear, and the
    /// net's probe passes at the tear (its scale is the point's coordinate sum), so a bound
    /// that leaves the tear out is seen there.
    fn lifted_row(
        k: &mut Kernel,
        at: Point3,
        eps: f64,
    ) -> (Surface, BSplineCurve, BSplineCurve, [f64; 2]) {
        use crate::surface::surface::SurfaceKind;
        let b = crate::primitive::api_primitives::create_cylinder(k, at, 12.5, 3.0).unwrap();
        for f in crate::query::api_queries::get_faces(&b).unwrap() {
            let Some(s) = b
                .face(f)
                .unwrap()
                .surface
                .as_ref()
                .map(|s| s.clone_for_evaluation().unwrap())
            else {
                continue;
            };
            if !matches!(s.kind(), SurfaceKind::Cone(_)) {
                continue;
            }
            let net = NetSurface::of(k, &s, &[]).unwrap().unwrap().net;
            // (the row at the low `v`, its `x` and `y` scaled by `1 + eps`, its weights kept)
            let cps = (0..net.nu)
                .map(|i| {
                    let c = &net.pw[4 * (i * net.nv)..4 * (i * net.nv) + 4];
                    CPoint::new(c[0] * (1.0 + eps), c[1] * (1.0 + eps), c[2], c[3])
                })
                .collect();
            let row = NurbCurve::new(cps, net.p, net.u.clone()).unwrap();
            let (t0, t1) = (net.u[net.p], net.u[net.nu]);
            let v0 = net.v[net.q];
            let uv = NurbCurve::new(
                vec![CPoint::new(t0, v0, 0.0, 1.0), CPoint::new(t1, v0, 0.0, 1.0)],
                1,
                vec![t0, t0, t1, t1],
            )
            .unwrap();
            return (
                s,
                BSplineCurve::from_nurb(row, 3, false),
                BSplineCurve::from_nurb(uv, 2, false),
                [t0, t1],
            );
        }
        panic!("no cylinder face");
    }

    /// The largest same-parameter gap `|C(t) − S(W(t))|` of the curve `C` from the surface
    /// `S` with the UV curve `W` under it, over `range`, at 4097 parameters.
    fn measured(
        k: &Kernel,
        curve: &BSplineCurve,
        uv: &BSplineCurve,
        surface: &Surface,
        [t0, t1]: [f64; 2],
    ) -> f64 {
        let mut worst = 0.0_f64;
        for i in 0..=4096 {
            let t = t0 + (t1 - t0) * f64::from(i) / 4096.0;
            let w = uv.evaluate_point(t).unwrap();
            let d = (curve.evaluate_point(t).unwrap()
                - surface.evaluate_point(k, Point2::new(w.x, w.y)).unwrap())
            .length();
            worst = worst.max(d);
        }
        worst
    }

    /// [`curve_uv_gap_bound`] counts a cone's own distance off its net (#21600): the row of a
    /// full-turn cylinder's net lifted `eps` off the axis is its own image at the UV line
    /// under it, so its gap to the net is `eps r`; over the last `2e-7` of the net's `u` range
    /// the net's seam snap tears the row from the formula by a hundred times that, and a bound
    /// on the net alone comes in an order below.
    #[test]
    fn a_cylinders_uv_gap_bound_counts_its_net_residual() {
        for eps in [0.0, 1.0e-9] {
            let mut k = Kernel::default();
            let at = Point3::new(1.0e4, 0.0, 0.0);
            let (s, row, uv, [_, t1]) = lifted_row(&mut k, at, eps);
            // (the seam's tear, where the net's probe passes at this distance of the point
            // from the axis and the enclosures round far below it)
            let range = [t1 - 2.0e-7, t1];
            let worst = measured(&k, &row, &uv, &s, range);
            assert!(worst > 1.0e-8, "eps {eps:e}: the tear is {worst:e}");
            let g = curve_uv_gap_bound(&k, &row, &uv, &s, range, 1.0e-14)
                .unwrap()
                .unwrap_or_else(|| panic!("eps {eps:e}: no bound"));
            assert!(g >= worst, "eps {eps:e}: {g:e} under the gap {worst:e}");
        }
    }

    /// tangency-labs/solidcore#3578: a trim's bound is the bisection's gap (at least zero) plus
    /// the curve's slack and the net's own distance off its cone; where that distance is
    /// already past `over`, the bound cannot come within `over`, and the answer is that it
    /// exceeds `over` once the gap is enclosed on the first pieces, none of them cut. The row of a full-turn cylinder's net against the
    /// UV line under it, over its last `2e-7` of `u` (the seam's tear, over `1e-8` there), asked
    /// within `1e-9`: the bisection cut 4179 pieces to find the same answer.
    #[test]
    fn a_trim_whose_net_is_off_its_cone_past_over_is_not_bisected() {
        let mut k = Kernel::default();
        let at = Point3::new(1.0e4, 0.0, 0.0);
        let (s, row, uv, [_, t1]) = lifted_row(&mut k, at, 0.0);
        let range = [t1 - 2.0e-7, t1];
        let worst = measured(&k, &row, &uv, &s, range);
        assert!(worst > 1.0e-8, "the tear is {worst:e}");
        let (curve, uv) = (
            Curve::from(row.clone_exact()),
            Curve::from(uv.clone_exact()),
        );
        k.work_counters.reset();
        let g = trim_image_gap_bound_within(
            &k,
            &s,
            &curve,
            &uv,
            range,
            1.0e-14,
            [1.0e-9, 1.0e-9],
            None,
        )
        .unwrap();
        assert_eq!(
            g,
            Some(f64::INFINITY),
            "a bound within 1e-9 of a gap of {worst:e}"
        );
        // (the first pieces, each enclosed once and not cut: enough to tell the gap is
        // enclosed, not the thousands a bound that cannot be within `over` was cut into)
        let pieces = k.work_counters.trim_bisection_pieces();
        assert!(
            (1..=FIRST_PIECES as u64).contains(&pieces),
            "{pieces} pieces cut for a bound that cannot be within `over`"
        );
    }

    /// [`curve_uv_gap_lower_bound`] takes a cone's own distance off its net off the bound
    /// (#21600): the formula's image of the UV line is on the surface, so its gap there is
    /// zero, and a lower bound that leaves the seam's tear in it is positive.
    #[test]
    fn a_cylinders_uv_gap_lower_bound_takes_its_net_residual_off() {
        let mut k = Kernel::default();
        let at = Point3::new(1.0e4, 0.0, 0.0);
        let (s, _, uv, [_, t1]) = lifted_row(&mut k, at, 0.0);
        let u = t1 - 5.0e-8;
        // the formula's image of the UV line at `u`: a straight generator, on the surface
        let w = uv.evaluate_point(0.0).unwrap();
        let (v0, v1) = (w.y, uv.evaluate_point(1.0).unwrap().y);
        let line = |a: f64, b: f64| {
            let (p, q) = (
                s.evaluate_point(&k, Point2::new(u, a)).unwrap(),
                s.evaluate_point(&k, Point2::new(u, b)).unwrap(),
            );
            BSplineCurve::from_nurb(
                NurbCurve::new(
                    vec![
                        CPoint::new(p.x, p.y, p.z, NOW),
                        CPoint::new(q.x, q.y, q.z, NOW),
                    ],
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                )
                .unwrap(),
                3,
                false,
            )
        };
        let curve = line(v0, v1);
        let uv_line = NurbCurve::new(
            vec![CPoint::new(u, v0, 0.0, 1.0), CPoint::new(u, v1, 0.0, 1.0)],
            1,
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        let uv_line = BSplineCurve::from_nurb(uv_line, 2, false);
        for t in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let lower = curve_uv_gap_lower_bound(&k, &curve, &uv_line, &s, t)
                .unwrap()
                .unwrap_or_else(|| panic!("t {t}: no lower bound"));
            // (the formula's point at `u` is on the surface: the gap there is zero)
            assert!(lower < 1.0e-9, "t {t}: {lower:e} for a gap of zero");
        }
    }

    /// [`curve_piece_gap_bound`] counts a cone target's own distance off its net (#21600), as
    /// [`curve_uv_gap_bound`] does: the same lifted row against the surface.
    #[test]
    fn a_cylinders_piece_gap_bound_counts_its_net_residual() {
        for eps in [0.0, 1.0e-9] {
            let mut k = Kernel::default();
            let at = Point3::new(1.0e4, 0.0, 0.0);
            let (s, row, uv, [_, t1]) = lifted_row(&mut k, at, eps);
            let v0 = uv.evaluate_point(0.0).unwrap().y;
            let range = [t1 - 2.0e-7, t1];
            let (w0, w1) = (Point2::new(range[0], v0), Point2::new(range[1], v0));
            let worst = measured(&k, &row, &uv, &s, range);
            assert!(worst > 1.0e-8, "eps {eps:e}: the tear is {worst:e}");
            let g = curve_piece_gap_bound(
                &k,
                &Curve::from(row.clone_exact()),
                range,
                PieceTarget::Surface(&s, [w0, w1]),
                1.0e-14,
                f64::INFINITY,
            )
            .unwrap()
            .unwrap_or_else(|| panic!("eps {eps:e}: no bound"));
            assert!(g >= worst, "eps {eps:e}: {g:e} under the gap {worst:e}");
        }
    }

    /// A curve bowing within a plane parallel to a box's face is bounded against the face
    /// by its height to within a thousandth, whatever the bow, by the bound that drops every
    /// piece's ends afresh (#18166); one asked whether it is within a hundredth past the
    /// height is shown within it, and a bound past `over` is infinite.
    #[test]
    fn a_curve_bowing_over_a_face_is_bounded_by_its_height_as_the_pieces_shrink() {
        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 2.0, 3.0)
            .unwrap();
        let lift = 6.8e-5;
        let z = 3.0 + lift;
        let bow = NurbCurve::new(
            vec![
                CPoint::new(0.2, 0.3, z, NOW),
                CPoint::new(0.9, 0.5, z, NOW),
                CPoint::new(0.3, 1.7, z, NOW),
            ],
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        )
        .unwrap();
        let bow = BSplineCurve::from_nurb(bow, 3, false);
        let faces = crate::query::api_queries::get_faces(&b).unwrap();
        let run = |f, within: [f64; 2]| {
            curve_face_gap_bound_within(&k, &b, f, &bow, [0.0, 1.0], 1e-9, within).unwrap()
        };
        let tight: Vec<f64> = faces
            .iter()
            .filter_map(|&f| run(f, [f64::NEG_INFINITY, f64::INFINITY]))
            .collect();
        let nearest = tight.iter().copied().fold(f64::INFINITY, f64::min);
        assert!(
            nearest >= lift && nearest <= lift * (1.0 + 1e-3),
            "{nearest:e} against {lift:e}: {tight:?}"
        );
        let top = faces
            .iter()
            .copied()
            .find(|&f| run(f, [f64::NEG_INFINITY, f64::INFINITY]) == Some(nearest))
            .unwrap();
        let within = run(top, [1.01 * lift, f64::INFINITY]);
        assert!(
            within.is_some_and(|g| g >= lift && g <= 1.01 * lift),
            "{within:?}"
        );
        assert_eq!(run(top, [0.5 * lift, 0.5 * lift]), Some(f64::INFINITY));
        // an empty range encloses nothing
        assert!(curve_face_gap_bound_within(
            &k,
            &b,
            top,
            &bow,
            [0.5, 0.5],
            1e-9,
            [f64::NEG_INFINITY, f64::INFINITY]
        )
        .unwrap()
        .is_none());
    }

    /// The top face of a box (its plane `surface`, its UV domain mapped to `[0, 1]^2` by
    /// `uv`), its unit normal, and a curve of `cps` control points (degree `p`, knots
    /// `knots`, each point `at(f)` of fractions `f` of the domain, lifted `lift` along the
    /// normal) as a B-spline of dimension `dim`.
    struct Top {
        k: Kernel,
        surface: Surface,
        lo: Point2,
        size: Point2,
        normal: Point3,
    }

    impl Top {
        fn new() -> Self {
            let mut k = Kernel::default();
            let b =
                crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 2.0, 3.0)
                    .unwrap();
            for f in crate::query::api_queries::get_faces(&b).unwrap() {
                let rec = b.face(f).unwrap();
                let surface = rec.surface.clone().unwrap();
                let d = rec.uv_domain;
                let lo = Point2::new(d.min().x, d.min().y);
                let size = Point2::new(d.max().x - lo.x, d.max().y - lo.y);
                let at = |x: f64, y: f64| {
                    surface
                        .evaluate_point(&k, Point2::new(lo.x + x * size.x, lo.y + y * size.y))
                        .unwrap()
                };
                let (o, a, c) = (at(0.0, 0.0), at(1.0, 0.0), at(0.0, 1.0));
                if (o.z - 3.0).abs() > 1e-12
                    || (a.z - 3.0).abs() > 1e-12
                    || (c.z - 3.0).abs() > 1e-12
                {
                    continue;
                }
                let n = (a - o).cross(c - o);
                let normal = n * (1.0 / n.length());
                return Self {
                    k,
                    surface,
                    lo,
                    size,
                    normal,
                };
            }
            panic!("no top face");
        }

        fn uv(&self, f: [f64; 2]) -> Point3 {
            Point3::new(
                self.lo.x + f[0] * self.size.x,
                self.lo.y + f[1] * self.size.y,
                0.0,
            )
        }

        fn point(&self, f: [f64; 2], lift: f64) -> Point3 {
            let q = self.uv(f);
            self.surface
                .evaluate_point(&self.k, Point2::new(q.x, q.y))
                .unwrap()
                + self.normal * lift
        }

        fn curve(points: &[Point3], p: usize, knots: Vec<f64>, two_d: bool) -> Curve {
            let cps = points
                .iter()
                .map(|q| CPoint::new(q.x, q.y, q.z, NOW))
                .collect();
            let c = NurbCurve::new(cps, p, knots).unwrap();
            let mut c = BSplineCurve::from_nurb(c, 3, false);
            if two_d {
                c.convert_to_2d().unwrap();
            }
            Curve::from(c)
        }

        fn bound(&self, curve: &Curve, trim: &Curve) -> Option<f64> {
            trim_image_gap_bound(&self.k, &self.surface, curve, trim, [0.0, 1.0], 1e-9).unwrap()
        }
    }

    /// [`clamped_trim_gap_bound`] of a line `lift` above the plane patch over `[0, 1]` and
    /// its shadow as a trim over `[0.25, 1]` only (evaluated clamped before 0.25): the
    /// unclamped bound encloses nothing past the trim's domain; the clamped one holds the true
    /// distance of `C(0)` from the image, `sqrt((L / 4)^2 + lift^2)` (`L` the line's length),
    /// and is at most `lift` plus the sliver's `L / 4`, within the bisection's closing fraction.
    #[test]
    fn a_trim_clamped_inside_the_range_is_bounded() {
        let t = Top::new();
        let lift = 1.0 / 4096.0;
        let (a, b) = ([0.2, 0.3], [0.7, 0.6]);
        let mid = [0.325, 0.375];
        let (pa, pb) = (t.point(a, lift), t.point(b, lift));
        let curve = Top::curve(&[pa, pb], 1, vec![0.0, 0.0, 1.0, 1.0], false);
        let trim = Top::curve(&[t.uv(mid), t.uv(b)], 1, vec![0.25, 0.25, 1.0, 1.0], true);
        let unclamped =
            trim_image_gap_bound(&t.k, &t.surface, &curve, &trim, [0.0, 1.0], 1e-9).unwrap();
        assert!(unclamped.is_none());
        let g = clamped_trim_gap_bound(&t.k, &t.surface, &curve, &trim, [0.0, 1.0], 1e-9)
            .unwrap()
            .unwrap();
        let quarter = 0.25 * pa.distance(pb);
        let truth = (quarter * quarter + lift * lift).sqrt();
        assert!(g >= truth, "{g:e} against {truth:e}");
        assert!(
            g <= (lift + quarter) * (1.0 + 2.0 * CLOSE_RELATIVE),
            "{g:e} against {:e}",
            lift + quarter
        );
        // a trim whose domain holds the range is not this case
        let whole = Top::curve(&[t.uv(a), t.uv(b)], 1, vec![0.0, 0.0, 1.0, 1.0], true);
        assert!(
            clamped_trim_gap_bound(&t.k, &t.surface, &curve, &whole, [0.0, 1.0], 1e-9)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn trim_subdivision_reuses_certified_endpoints() {
        let t = Top::new();
        let lift = 1.0 / 4096.0;
        let (a, b) = ([0.2, 0.3], [0.7, 0.6]);
        let knots = vec![0.0, 0.0, 1.0, 1.0];
        let trim = Top::curve(&[t.uv(a), t.uv(b)], 1, knots.clone(), true);
        let curve = Top::curve(&[t.point(a, lift), t.point(b, 2.0 * lift)], 1, knots, false);
        let net = NetSurface::of(&t.k, &t.surface, &[]).unwrap().unwrap();
        let (cn, _) = exact_curve_data(&curve, false).unwrap().unwrap();
        let (wn, _) = exact_curve_data(&trim, true).unwrap().unwrap();
        let range = [0.0, 1.0];
        let psi = hermite_psi(&[(0.0, 0.0), (1.0, 1.0)], range).unwrap();
        let sides = Sides {
            curve: &cn,
            trim: &wn,
            psi: &psi,
            curve_kinks: vec![],
            trim_kinks: vec![],
            curve_jumps: vec![],
            trim_jumps: vec![],
            range,
        };
        let mut endpoints = BTreeMap::new();
        let mut evaluations = 0;
        for [a, b] in [[0.0, 1.0], [0.0, 0.5], [0.5, 1.0], [0.0, 0.5]] {
            let direct = piece_reparametrised(&sides, &net, a, b, false, |at| {
                reparametrised_endpoint(&sides, &net, at)
            })
            .unwrap()
            .unwrap();
            let reused = piece_reparametrised(&sides, &net, a, b, false, |at| {
                cached_trim_endpoint(&mut endpoints, at, || {
                    evaluations += 1;
                    reparametrised_endpoint(&sides, &net, at)
                })
            })
            .unwrap()
            .unwrap();
            assert!(reused.ends >= (1.0 + b) * lift);
            let bits = |p: PieceBound| [p.ends, p.term, p.slack, p.with_slack].map(f64::to_bits);
            assert_eq!(bits(direct), bits(reused));
        }
        // The parent, two children and a repeated visit use only three distinct endpoints.
        assert_eq!(evaluations, 3);
    }

    /// A trim of the edge curve lifted `lift` off the plane, the curve parameterised at another
    /// speed than the trim (a quadratic with its middle point off centre along the line): the
    /// same-parameter gap counts that slip (here about a tenth of the line), but the trim's image
    /// lies `lift` from the curve, so the bound is at least `lift` (it is an upper bound of a
    /// distance at least `lift` at the ends) and within twice the bisection's closing fraction
    /// (`CLOSE_RELATIVE`) above it.
    #[test]
    fn a_trim_is_bounded_by_its_distance_not_its_parameter_slip() {
        let t = Top::new();
        let lift = 3.0e-4;
        let (a, b) = ([0.2, 0.3], [0.7, 0.6]);
        let mid = [0.2 + 0.7 * 0.5, 0.3 + 0.7 * 0.3];
        let trim = Top::curve(&[t.uv(a), t.uv(b)], 1, vec![0.0, 0.0, 1.0, 1.0], true);
        let curve = Top::curve(
            &[t.point(a, lift), t.point(mid, lift), t.point(b, lift)],
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            false,
        );
        let slip = (t.point([0.45, 0.45], 0.0) - curve.evaluate_point(&t.k, 0.5).unwrap()).length();
        assert!(slip > 100.0 * lift, "{slip:e}");
        let g = t.bound(&curve, &trim).unwrap();
        assert!(
            g >= lift && g <= lift * (1.0 + 2.0 * CLOSE_RELATIVE),
            "{g:e} against {lift:e}"
        );
    }

    /// WR-450 (#18923): the slipping trim of the test above, and the same trim with the curve's
    /// middle point at the line's centre (no slip). The same-parameter bound counts the slip
    /// (it is at least the gap at `t = 0.5`, an outward-rounded witness) where the Hausdorff
    /// bound does not, and with `over` below it the bound is turned away as infinite; without
    /// slip it is within the bisection's closing fraction of `lift`, as the Hausdorff bound.
    #[test]
    fn a_same_parameter_bound_counts_the_slip() {
        let t = Top::new();
        let lift = 3.0e-4;
        let (a, b) = ([0.2, 0.3], [0.7, 0.6]);
        let trim = Top::curve(&[t.uv(a), t.uv(b)], 1, vec![0.0, 0.0, 1.0, 1.0], true);
        let quadratic = |mid: [f64; 2]| {
            Top::curve(
                &[t.point(a, lift), t.point(mid, lift), t.point(b, lift)],
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                false,
            )
        };
        let same = |curve: &Curve, over: f64| {
            trim_same_parameter_gap_bound_within(
                &t.k,
                &t.surface,
                curve,
                &trim,
                [0.0, 1.0],
                1e-9,
                [f64::NEG_INFINITY, over],
                None,
            )
            .unwrap()
        };
        let slipping = quadratic([0.2 + 0.7 * 0.5, 0.3 + 0.7 * 0.3]);
        let w = trim.evaluate_point(&t.k, 0.5).unwrap();
        let at_half = (t
            .surface
            .evaluate_point(&t.k, Point2::new(w.x, w.y))
            .unwrap()
            - slipping.evaluate_point(&t.k, 0.5).unwrap())
        .length();
        assert!(at_half > 100.0 * lift, "{at_half:e}");
        let g = same(&slipping, f64::INFINITY).unwrap();
        assert!(g >= at_half, "{g:e} against {at_half:e}");
        assert!(t.bound(&slipping, &trim).unwrap() < 2.0 * lift);
        assert_eq!(same(&slipping, 10.0 * lift), Some(f64::INFINITY));
        let even = quadratic([0.45, 0.45]);
        let g = same(&even, f64::INFINITY).unwrap();
        assert!(
            g >= lift && g <= lift * (1.0 + 2.0 * CLOSE_RELATIVE),
            "{g:e} against {lift:e}"
        );
    }

    /// A trim bowed off its curve (a quadratic whose middle point is pushed across the line in
    /// UV): the bound must cover the image's real distance from the curve, sampled here (a
    /// lower bound of the true maximum), so a trim off its edge is never certified close.
    #[test]
    fn a_trim_off_its_curve_is_not_bounded_close() {
        let t = Top::new();
        let (a, b) = ([0.2, 0.3], [0.7, 0.6]);
        let bow = [0.45 - 0.03, 0.45 + 0.05];
        let trim = Top::curve(
            &[t.uv(a), t.uv(bow), t.uv(b)],
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            true,
        );
        let curve = Top::curve(
            &[t.point(a, 0.0), t.point(b, 0.0)],
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            false,
        );
        let (pa, pb) = (t.point(a, 0.0), t.point(b, 0.0));
        let dir = (pb - pa) * (1.0 / (pb - pa).length());
        let mut seen = 0.0_f64;
        for i in 0..=1000 {
            let w = trim.evaluate_point(&t.k, f64::from(i) / 1000.0).unwrap();
            let q = t
                .surface
                .evaluate_point(&t.k, Point2::new(w.x, w.y))
                .unwrap();
            let off = q - pa;
            seen = seen.max((off - dir * off.dot(dir)).length());
        }
        assert!(seen > 1e-2, "{seen:e}");
        let g = t.bound(&curve, &trim).unwrap();
        assert!(g >= seen && g <= 2.0 * seen, "{g:e} against {seen:e}");
    }

    /// A trim that first steps back by a nanometre over a sub-micron knot span, then runs along
    /// its curve, `lift` off it (#18166, fillet1019's face 0): the nearest parameters on that
    /// span all clamp to the start, so the cubic `ψ` has a zero slope at the span's end, and the
    /// gap after it, whose middle sits on the chord of its ends, lags the image by up to 4/27 of
    /// its width along the curve (some 2e-4 here). `ψ` is checked against the image at each
    /// gap's middle, so the bound stays within the bisection's closing fraction of `lift`.
    #[test]
    fn a_trim_that_turns_back_over_a_tiny_span_is_bounded_by_its_distance() {
        let t = Top::new();
        let lift = 1.0e-4;
        let (a, b) = ([0.2, 0.3], [0.7, 0.6]);
        let eps = 5.0e-7;
        let back = [a[0] - 1.0e-9 * 0.5, a[1] - 1.0e-9 * 0.3];
        let trim = Top::curve(
            &[t.uv(a), t.uv(back), t.uv(b)],
            1,
            vec![0.0, 0.0, eps, 1.0, 1.0],
            true,
        );
        let curve = Top::curve(
            &[t.point(a, lift), t.point(b, lift)],
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            false,
        );
        let g = t.bound(&curve, &trim).unwrap();
        assert!(
            g >= lift && g <= lift * (1.0 + 2.0 * CLOSE_RELATIVE) + 1.0e-8,
            "{g:e} against {lift:e}"
        );
    }

    /// A trim `lift` off its curve whose image stops `short` of the curve's end along it: near
    /// the end the image's nearest curve point is short of the end, while `ψ(hi) = hi` holds
    /// `ψ` to it. The two curves are within `sqrt(lift^2 + short^2)` of each other (the image's
    /// end against the curve's), so the bound is at least that and within the bisection's
    /// closing fraction of it: `ψ` is refined only where it bows `C(ψ)` off the image, not
    /// toward the pinned end, which would make it ever steeper there.
    #[test]
    fn a_trim_that_stops_short_of_its_curve_end_is_bounded_by_its_distance() {
        let t = Top::new();
        let (lift, short) = (1.0e-4, 1.0e-5);
        let (a, b) = ([0.2, 0.3], [0.7, 0.6]);
        let (pa, pb) = (t.point(a, 0.0), t.point(b, 0.0));
        let f = 1.0 - short / (pb - pa).length();
        let end = [a[0] + f * (b[0] - a[0]), a[1] + f * (b[1] - a[1])];
        let trim = Top::curve(&[t.uv(a), t.uv(end)], 1, vec![0.0, 0.0, 1.0, 1.0], true);
        let curve = Top::curve(
            &[t.point(a, lift), t.point(b, lift)],
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            false,
        );
        let d = (lift * lift + short * short).sqrt();
        let g = t.bound(&curve, &trim).unwrap();
        // (the curve's end is `d` from the image, which `d` holds up to the rounding of the
        // construction, well inside a part in 1e9; a bound missing the shortfall along the
        // curve would sit near `lift`, half a per cent below)
        assert!(
            g >= d * (1.0 - 1e-9) && g <= d * (1.0 + 2.0 * CLOSE_RELATIVE) + 1.0e-8,
            "{g:e} against {d:e}"
        );
    }

    /// A trim `h` off its curve where the curve starts with a short drop from near the trim's
    /// image to `h` below it: the image's nearest curve point jumps from the drop's top to the
    /// long stretch below, so the nearest parameters step there, however finely the trim is
    /// cut. `ψ` is not halved past what the bisection can split, so the bound stays near the
    /// distance between the two curves (at least `h`, at the ends) and is not held up by a step
    /// of `ψ` a few units in the last place wide (#18166, `single_face_fillet1019_8`).
    #[test]
    fn a_trim_whose_nearest_curve_point_jumps_is_bounded_by_its_distance() {
        let t = Top::new();
        let h = 2.0e-4;
        let (x0, x1, y) = (0.2, 0.7, 0.3);
        let trim = Top::curve(
            &[t.uv([x0, y + h]), t.uv([x1, y + h])],
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            true,
        );
        let curve = Top::curve(
            &[
                t.point([x0, y + 0.9 * h], 0.0),
                t.point([x0 + 1.0e-6, y], 0.0),
                t.point([x1, y], 0.0),
            ],
            1,
            vec![0.0, 0.0, 1.0e-3, 1.0, 1.0],
            false,
        );
        let d = t.point([x1, y + h], 0.0).distance(t.point([x1, y], 0.0));
        let g = t.bound(&curve, &trim).unwrap();
        assert!(
            g >= d * (1.0 - 1.0e-9) && g <= 2.0 * d,
            "{g:e} against {d:e}"
        );
    }

    /// The bisection of `[0, 1]` (32 first pieces, floor `floor`) of pieces whose end values
    /// are `ends`, whose second term is `0.1 h²` and whose slack is `slack(a, h)`.
    fn bisect_with_slack(ends: f64, floor: f64, slack: impl Fn(f64, f64) -> f64) -> f64 {
        bisect(
            [0.0, 1.0],
            32,
            &[],
            CLOSE_RELATIVE,
            floor,
            [f64::NEG_INFINITY, f64::INFINITY],
            None,
            |a, b| {
                let h = b - a;
                Ok(PieceBound::with(ends, Ivl::from(0.1 * h * h), slack(a, h)))
            },
        )
        .unwrap()
        .unwrap()
    }

    /// `psi_at` is `ψ` where its enclosure is: inside [`psi_over`]'s enclosure of a point (to
    /// a few units in the last place), at the points it passes through and between them.
    #[test]
    fn psi_at_is_within_psi_over() {
        let points = [
            (0.0, 0.0),
            (0.1, 0.13),
            (0.25, 0.24),
            (0.25 + 1e-9, 0.2400001),
            (0.6, 0.55),
            (0.61, 0.62),
            (1.0, 1.0),
        ];
        let psi = hermite_psi(&points, [0.0, 1.0]).unwrap();
        for &(s, t) in &points {
            let at = psi_at(&psi, s, [0.0, 1.0]).unwrap();
            assert!(
                (at - t).abs() <= 4.0 * f64::EPSILON,
                "{s}: {at} against {t}"
            );
        }
        for i in 0..=1000 {
            let s = f64::from(i) / 1000.0;
            let at = psi_at(&psi, s, [0.0, 1.0]).unwrap();
            let r = psi_over(&psi, Ivl::from(s), 0, [0.0, 1.0])
                .unwrap()
                .unwrap()[0];
            let pad = 4.0 * f64::EPSILON;
            assert!(
                r.lo - pad <= at && at <= r.hi + pad,
                "{s}: {at} not in {r:?}"
            );
        }
        assert_eq!(psi_at(&psi, -1e-9, [0.0, 1.0]), None);
        assert_eq!(psi_at(&psi, 1.0 + 1e-9, [0.0, 1.0]), None);
    }

    /// A budget the open pieces outlast leaves a gap just within `enough` not enclosed, where
    /// the whole budget bounds the pieces it stops as they stand (#18166); a budget the pieces
    /// close within gives the bound without one, bit for bit.
    #[test]
    fn a_budget_run_out_is_not_enclosed() {
        let run = |relative: f64, enough: f64, budget: Option<usize>| {
            bisect(
                [0.0, 1.0],
                32,
                &[],
                relative,
                0.0,
                [enough, f64::INFINITY],
                budget,
                |a, b| {
                    let h = b - a;
                    Ok(PieceBound::with(1.0, Ivl::from(0.1 * h * h), 0.0))
                },
            )
            .unwrap()
        };
        // (closing at 0.1 h² <= 5e-14 needs pieces of 7e-7: more than 1 << 11)
        let just_within = 1.0 + 1.0e-13;
        assert_eq!(run(0.0, just_within, Some(1 << 11)), None);
        assert!(run(0.0, just_within, None).is_some_and(|g| g >= 1.0));
        // (closing at 0.1 h² <= 1e-3 needs no cut of the 32 first pieces)
        assert_eq!(
            run(CLOSE_RELATIVE, f64::NEG_INFINITY, Some(1 << 11)).map(f64::to_bits),
            run(CLOSE_RELATIVE, f64::NEG_INFINITY, None).map(f64::to_bits)
        );
    }

    /// A piece whose end values are NaN (a non-finite control point) leaves the gap not
    /// enclosed, with or without a budget: its bound's interval sum is the whole line
    /// (`Ivl::checked`), so it is never dropped by the `max` of the closed pieces' bounds while
    /// the rest pass as the gap's bound (#18166).
    #[test]
    fn a_nan_piece_bound_is_not_enclosed() {
        for budget in [None, Some(64)] {
            let gap = bisect(
                [0.0, 1.0],
                32,
                &[],
                CLOSE_RELATIVE,
                0.0,
                [f64::NEG_INFINITY, f64::INFINITY],
                budget,
                |a, b| {
                    let h = b - a;
                    let ends = if (0.25..0.5).contains(&a) {
                        f64::NAN
                    } else {
                        1.0
                    };
                    Ok(PieceBound::with(ends, Ivl::from(0.1 * h * h), 0.0))
                },
            )
            .unwrap();
            assert_eq!(gap, None, "budget {budget:?}");
        }
    }

    /// With a budget, a gap whose end values pass `enough` is bounded with every piece, not the
    /// budget, whether the end value past it comes before or after the budget runs out (the
    /// budget only stops the search for a bound at most `enough`), a piece whose bound is
    /// within the largest end value closes as it stands, and an end value past `over` gives an
    /// infinite bound at once (#18166).
    /// A leaping bisection ([`bisect_core`]'s `leap`) of a gap whose pieces' terms fall with
    /// the cube of their length proves the same cutoff with the levels between skipped: the
    /// end values 0.7, a term `h^3` that closes under 0.3 at the fourth level below 32 first
    /// pieces. Without the leap 32 + 64 + 128 + 256 + 512 pieces are bounded; with it the
    /// first 32 and the 512 halves. Both bounds are at most the cutoff, and an end value past
    /// it ends the leaping pass as it ends the other.
    #[test]
    fn a_leaping_bisection_proves_the_cutoff_with_fewer_pieces() {
        let k_term = 0.3 * 0.999 * (512.0 * 512.0 * 512.0);
        let piece = |a: f64, b: f64| {
            let h = b - a;
            Ok(Some(PieceBound::exact(0.7, k_term * h * h * h)))
        };
        let run = |leap: bool, enough: f64| {
            bisect_core(
                [0.0, 1.0],
                32,
                &[],
                0.0,
                1.0e-13,
                [enough, enough],
                None,
                false,
                leap,
                piece,
                None,
            )
            .unwrap()
        };
        let (plain, plain_pieces) = run(false, 1.0);
        let (leapt, leapt_pieces) = run(true, 1.0);
        assert!(
            matches!(plain, BisectOutcome::Proved(g) if g <= 1.0),
            "{plain_pieces}"
        );
        assert!(
            matches!(leapt, BisectOutcome::Proved(g) if g <= 1.0),
            "{leapt_pieces}"
        );
        assert_eq!(plain_pieces, 32 + 64 + 128 + 256 + 512);
        assert_eq!(leapt_pieces, 32 + 512);
        assert_eq!(leap_levels(1.0, 0.3), 1);
        assert_eq!(leap_levels(1.0, 0.1), 2);
        assert_eq!(leap_levels(1.0, 0.0), 1);
        assert_eq!(leap_levels(1.0e9, 1.0), LEAP_LEVELS);
        // (end values past the cutoff: both stop at once)
        assert!(matches!(run(true, 0.5).0, BisectOutcome::ExceedsOver));
    }

    #[test]
    fn a_budget_stops_only_the_search_below_enough() {
        // (end values 1 at the middle, 0.5 elsewhere; a term 0.1 h² closes at h of 1e-6)
        let piece = |a: f64, b: f64| {
            let h = b - a;
            let ends = if a <= 0.5 && 0.5 <= b { 1.0 } else { 0.5 };
            Ok(PieceBound::with(ends, Ivl::from(0.1 * h * h), 0.0))
        };
        let run = |[enough, over]: [f64; 2], budget: Option<usize>| {
            bisect(
                [0.0, 1.0],
                32,
                &[],
                0.0,
                1.0e-13,
                [enough, over],
                budget,
                piece,
            )
            .unwrap()
        };
        // (past `enough` = 0.9 at the middle: the budget of 64 does not stop it)
        let g = run([0.9, f64::INFINITY], Some(64));
        assert!(
            g.is_some_and(|g| (1.0..=1.0 + 1.0e-12).contains(&g)),
            "{g:?}"
        );
        // (the first pieces, within 1e-4 of `enough` = 0.5 + 1e-13, spend the budget before the
        // middle shows an end value past it: they are cut on after it, and close within it)
        let g = run([0.5 + 1.0e-13, f64::INFINITY], Some(64));
        assert!(
            g.is_some_and(|g| (1.0..=1.0 + 1.0e-12).contains(&g)),
            "{g:?}"
        );
        // (within `enough` = 1.0 + 1e-13 everywhere: the budget stops it)
        assert_eq!(run([1.0 + 1.0e-13, f64::INFINITY], Some(64)), None);
        // (an end value past `over`)
        assert_eq!(run([0.9, 0.95], Some(64)), Some(f64::INFINITY));
    }

    /// The look at the end values (#19889) changes no bound: over end-value profiles below,
    /// at and above `enough`, pieces left unbounded, cut first pieces (as at the knots of a
    /// reparametrisation), pieces left unbounded between known ends and budgets,
    /// [`bisect_with_ends`] gives [`bisect`]'s answer bit for
    /// bit, and where the budget stops a gap within `enough` on a thousand first pieces it
    /// bounds one of them, not all.
    #[test]
    fn looking_at_the_end_values_changes_no_bound() {
        let profiles: [fn(f64) -> Option<f64>; 6] = [
            |t| Some(0.5 + 0.25 * t),
            |t| Some(if (0.7..=0.71).contains(&t) { 1.0 } else { 0.5 }),
            |t| (!(0.3..0.4).contains(&t)).then_some(0.5),
            |t| (!(0.3..0.4).contains(&t)).then_some(if t > 0.9 { 2.0 } else { 0.5 }),
            |t| Some(0.75 - 1.0e-4 * det::sin(40.0 * t)),
            |_| Some(0.75),
        ];
        let cuts: Vec<f64> = (1..1000).map(|i| f64::from(i) / 1000.0 + 1.0e-7).collect();
        for (n, profile) in profiles.iter().enumerate() {
            for corners in [&[][..], &cuts[..]] {
                for enough in [0.4, 0.75, 0.75 + 1.0e-13, 1.5, 3.0] {
                    for budget in [None, Some(64), Some(1 << 11)] {
                        for (over, lost) in [f64::INFINITY, 1.75]
                            .into_iter()
                            .flat_map(|over| [(over, false), (over, true)])
                        {
                            let mut calls = [0usize; 2];
                            let mut run = |with: bool| {
                                let calls = &mut calls[usize::from(with)];
                                let piece = |a: f64, b: f64| {
                                    *calls += 1;
                                    // (`lost`: pieces left unbounded with both ends known, as
                                    // a second term that cannot be bounded leaves them)
                                    if lost && (0.5..0.6).contains(&a) {
                                        return Ok(None);
                                    }
                                    let (Some(ga), Some(gb)) = (profile(a), profile(b)) else {
                                        return Ok(None);
                                    };
                                    let h = b - a;
                                    let ends = 0.0_f64.max(ga).max(gb);
                                    Ok(PieceBound::with(ends, Ivl::from(0.1 * h * h), 0.0))
                                };
                                let mut end = |t: f64| Ok(profile(t));
                                let ends: Option<&mut dyn FnMut(f64) -> Result<Option<f64>>> =
                                    if with { Some(&mut end) } else { None };
                                bisect_with_ends(
                                    [0.0, 1.0],
                                    32,
                                    corners,
                                    0.0,
                                    1.0e-13,
                                    [enough, over],
                                    budget,
                                    piece,
                                    ends,
                                )
                                .unwrap()
                                .map(f64::to_bits)
                            };
                            let (without, with) = (run(false), run(true));
                            let case = format!(
                                "profile {n}, {} cuts, enough {enough}, budget {budget:?}, \
                                 over {over}, lost {lost}",
                                corners.len()
                            );
                            assert_eq!(with, without, "{case}");
                            assert!(calls[1] <= calls[0], "{case}: {calls:?}");
                            // (a gap of 0.75 throughout, within `enough` = 0.75 + 1e-13 only by
                            // pieces far finer than a thousand first pieces)
                            if n == 5
                                && corners.len() == cuts.len()
                                && enough == 0.75 + 1.0e-13
                                && budget == Some(64)
                                && over == f64::INFINITY
                            {
                                assert_eq!(without, None, "{case}");
                                assert_eq!(calls[1], 1, "{case}: {calls:?}");
                                assert!(calls[0] > 1000, "{case}: {calls:?}");
                            }
                        }
                    }
                }
            }
        }
    }

    /// A cancellation that arrives once the budget has parked the first piece cancels the
    /// look at the end values ([`polled_end`]), as it cancelled the pieces the look stands in
    /// for, instead of the bound finishing as "not within" (Ok(None)).
    #[test]
    fn a_cancellation_during_the_look_at_the_end_values_cancels_it() {
        use crate::kernel::CancelToken;
        let cuts: Vec<f64> = (1..1000).map(|i| f64::from(i) / 1000.0 + 1.0e-7).collect();
        for cancel in [false, true] {
            let mut k = Kernel::default();
            let token = CancelToken::new();
            k.set_cancel_token(token.clone());
            let k = k;
            let piece = |a: f64, b: f64| {
                k.check_cancelled(OP)?;
                // (the cancellation arrives right after the first piece's poll)
                if cancel {
                    token.cancel();
                }
                let h = b - a;
                Ok(PieceBound::with(0.75, Ivl::from(0.1 * h * h), 0.0))
            };
            let mut look = polled_end(&k, |_| Ok(Some(0.75)));
            let gap = bisect_with_ends(
                [0.0, 1.0],
                32,
                &cuts,
                0.0,
                1.0e-13,
                [0.75 + 1.0e-13, f64::INFINITY],
                Some(64),
                piece,
                Some(&mut look),
            );
            if cancel {
                assert!(matches!(gap, Err(SolidError::Cancelled { .. })), "{gap:?}");
            } else {
                assert_eq!(gap.unwrap(), None);
            }
        }
    }

    /// A slack no cut shrinks (a trim past its surface's net, #18166) does not hold a piece
    /// open: over half the range the pieces carry a slack above the closing threshold, and
    /// cutting them down to the deepest level would spend the pieces the other half needs,
    /// whose second-order term then stays at its first pieces' size (1e-4, against a bound of
    /// at most `ends + slack + floor`).
    #[test]
    fn a_slack_no_cut_shrinks_does_not_hold_the_bisection_open() {
        let (ends, slack, floor) = (1.0e-6, 1.0e-6, 1.0e-7);
        let g = bisect_with_slack(ends, floor, |a, _| if a < 0.5 { slack } else { 0.0 });
        assert!(g >= ends + slack && g <= ends + slack + floor, "{g:e}");
    }

    /// A slack that a cut shrinks (a box wider than the trim's own overshoot past the net,
    /// halved with the piece) is cut down as before: closing on the second term alone would
    /// stop with the slack still 1e-6 (at a piece of 1e-3), ten times the floor, where cutting
    /// on brings it below the floor.
    #[test]
    fn a_slack_a_cut_shrinks_is_cut_down() {
        let (ends, floor) = (1.0e-6, 1.0e-7);
        let g = bisect_with_slack(ends, floor, |a, h| if a < 0.5 { 1.0e-3 * h } else { 0.0 });
        assert!(g >= ends && g <= ends + floor, "{g:e}");
    }

    /// Newton's step toward the nearest parameter is `(target - C) . C' / |C'|^2`: on a stretch
    /// where the curve is slow (here its first three control points 1e-9 apart) it overshoots
    /// to a far part of the curve, and the steps after need not come back (#18166, `brep_mirror`
    /// `mat0094`, a `ψ` point 0.011 off along the curve). The parameter returned is never
    /// farther from the target than the guess.
    #[test]
    fn the_nearest_parameter_is_never_farther_than_its_guess() {
        let k = Kernel::default();
        let at = |x: f64, y: f64| Point3::new(x, y, 0.0);
        let curve = Top::curve(
            &[at(0.0, 0.0), at(1.0e-9, 0.0), at(2.0e-9, 0.0), at(1.0, 1.0)],
            3,
            vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            false,
        );
        let target = at(1.0e-6, 1.0e-3);
        let near = |t: f64| curve.evaluate_point(&k, t).unwrap().distance(target);
        for guess in [0.0, 1.0e-4, 1.0e-3] {
            let (t, _) = nearest_param(&k, &curve, target, guess, [0.0, 1.0]).unwrap();
            assert!(
                near(t) <= near(guess),
                "{guess:e}: {t:e} at {:e}, guess at {:e}",
                near(t),
                near(guess)
            );
        }
    }

    /// The bowed trim of [`a_trim_off_its_curve_is_not_bounded_close`] asked only whether it is
    /// above `over`: at or above its full bound the answer is that bound, below it infinity.
    #[test]
    fn a_bound_up_to_a_cutoff_answers_as_the_full_bound() {
        let t = Top::new();
        let (a, b) = ([0.2, 0.3], [0.7, 0.6]);
        let bow = [0.45 - 0.03, 0.45 + 0.05];
        let trim = Top::curve(
            &[t.uv(a), t.uv(bow), t.uv(b)],
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            true,
        );
        let curve = Top::curve(
            &[t.point(a, 0.0), t.point(b, 0.0)],
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            false,
        );
        let up_to = |over: f64| {
            trim_image_gap_bound_up_to(&t.k, &t.surface, &curve, &trim, [0.0, 1.0], 1e-9, over)
                .unwrap()
                .unwrap()
        };
        let g = up_to(f64::INFINITY);
        assert_eq!(g, t.bound(&curve, &trim).unwrap());
        assert_eq!(up_to(g).to_bits(), g.to_bits());
        assert_eq!(up_to(2.0 * g).to_bits(), g.to_bits());
        assert_eq!(up_to(0.5 * g), f64::INFINITY);
    }

    /// A line edge whose point `P` is far from the piece, so its evaluation carries a slack
    /// (`line_evaluation_slack`), over a straight trim `lift` below it: asked whether the bound
    /// is above a cutoff between the bisected gap and the gap plus the slack, the answer is
    /// that it is (infinity), as the full bound says; at the full bound it is that bound.
    #[test]
    fn a_cutoff_counts_a_line_edges_slack() {
        use crate::curve::line::BoundedLineOptions;
        use crate::geom::extent1d::Extent1d;
        let t = Top::new();
        let lift = 2.0e-4;
        let (a, b) = ([0.2, 0.3], [0.7, 0.6]);
        let (pa, pb) = (t.point(a, lift), t.point(b, lift));
        let len = (pb - pa).length();
        let unit = (pb - pa) * (1.0 / len);
        let far = 1e6;
        let mut line = Line::bounded(
            pa - unit * far,
            unit,
            &Extent1d::from_min_max(far, far + len),
            &BoundedLineOptions::default(),
        );
        line.edit_parameterization(&Extent1d::from_min_max(0.0, 1.0))
            .unwrap();
        let slack = line_evaluation_slack(&line, false).unwrap();
        assert!(slack > 0.0, "{slack:e}");
        let curve = Curve::from(line);
        let trim = Top::curve(&[t.uv(a), t.uv(b)], 1, vec![0.0, 0.0, 1.0, 1.0], true);
        let up_to = |over: f64| {
            trim_image_gap_bound_up_to(&t.k, &t.surface, &curve, &trim, [0.0, 1.0], 1e-9, over)
                .unwrap()
                .unwrap()
        };
        let g = up_to(f64::INFINITY);
        assert_eq!(g, t.bound(&curve, &trim).unwrap());
        assert!(
            g >= lift && slack > g - g.next_down(),
            "{g:e}, slack {slack:e}"
        );
        assert_eq!(up_to(g).to_bits(), g.to_bits());
        // (at most the gap plus a part of the slack: the bisection's gap is below it)
        assert_eq!(up_to(g - 0.5 * slack), f64::INFINITY);
        assert_eq!(up_to(g.next_down()), f64::INFINITY);
    }

    /// A curve with a corner (a degree-1 polyline with an interior knot of full multiplicity)
    /// and its trim with the same corner, lifted `lift`: the corner is bounded by the Lipschitz
    /// term, which still closes, so the bound stays at least `lift` and within twice the
    /// bisection's closing fraction above it.
    #[test]
    fn a_trim_with_a_corner_is_bounded() {
        let t = Top::new();
        let lift = 2.0e-4;
        let pts = [[0.2, 0.3], [0.5, 0.7], [0.8, 0.35]];
        let knots = vec![0.0, 0.0, 0.5, 1.0, 1.0];
        let trim = Top::curve(&pts.map(|f| t.uv(f)), 1, knots.clone(), true);
        let curve = Top::curve(&pts.map(|f| t.point(f, lift)), 1, knots, false);
        let g = t.bound(&curve, &trim).unwrap();
        assert!(
            g >= lift && g <= lift * (1.0 + 2.0 * CLOSE_RELATIVE),
            "{g:e} against {lift:e}"
        );
        // a range past the curve's domain encloses nothing
        let past = trim_image_gap_bound(&t.k, &t.surface, &curve, &trim, [0.0, 1.5], 1e-9).unwrap();
        assert!(past.is_none());
    }

    /// The bound of the gap of `curve` from `trim`'s image on `net` at equal parameters over
    /// `range`, and the pieces the bisection evaluates for it, as [`bound_trim_pair`] runs
    /// it with no cutoff and no budget.
    fn same_parameter_pieces(
        curve: &NurbsCurve,
        trim: &NurbsCurve,
        net: &NetSurface,
        range: [f64; 2],
        floor: f64,
    ) -> (f64, usize) {
        let [lo, hi] = range;
        let id = identity_psi(range);
        let sides = Sides {
            curve,
            trim,
            psi: &id,
            curve_kinks: kinks(curve, lo, hi),
            trim_kinks: kinks(trim, lo, hi),
            curve_jumps: jumps(curve, lo, hi),
            trim_jumps: jumps(trim, lo, hi),
            range,
        };
        let mut pieces = 0;
        let bound = bisect(
            range,
            FIRST_PIECES,
            &[],
            CLOSE_RELATIVE,
            floor,
            [f64::NEG_INFINITY, f64::INFINITY],
            None,
            |a, b| {
                pieces += 1;
                piece_reparametrised(&sides, net, a, b, false, |t| {
                    reparametrised_endpoint(&sides, net, t)
                })
            },
        )
        .unwrap()
        .expect("the gap is enclosed");
        (bound, pieces)
    }

    /// [`same_parameter_pieces`] through the reparametrisation `psi` in the identity's place.
    fn reparametrised_pieces(
        curve: &NurbsCurve,
        trim: &NurbsCurve,
        psi: &NurbsCurve,
        net: &NetSurface,
        range: [f64; 2],
        floor: f64,
    ) -> (f64, usize) {
        let [lo, hi] = range;
        let sides = Sides {
            curve,
            trim,
            psi,
            curve_kinks: kinks(curve, lo, hi),
            trim_kinks: kinks(trim, lo, hi),
            curve_jumps: jumps(curve, lo, hi),
            trim_jumps: jumps(trim, lo, hi),
            range,
        };
        let mut pieces = 0;
        let bound = bisect(
            range,
            FIRST_PIECES,
            &[],
            CLOSE_RELATIVE,
            floor,
            [f64::NEG_INFINITY, f64::INFINITY],
            None,
            |a, b| {
                pieces += 1;
                piece_reparametrised(&sides, net, a, b, false, |t| {
                    reparametrised_endpoint(&sides, net, t)
                })
            },
        )
        .unwrap()
        .expect("the gap is enclosed");
        (bound, pieces)
    }

    /// [`reparametrised_pieces`] for a caller that needs a bound of at most `enough`.
    fn reparametrised_pieces_within(
        curve: &NurbsCurve,
        trim: &NurbsCurve,
        psi: &NurbsCurve,
        net: &NetSurface,
        floor: f64,
        enough: f64,
    ) -> (f64, usize) {
        let range = [0.0, 1.0];
        let sides = Sides {
            curve,
            trim,
            psi,
            curve_kinks: kinks(curve, 0.0, 1.0),
            trim_kinks: kinks(trim, 0.0, 1.0),
            curve_jumps: jumps(curve, 0.0, 1.0),
            trim_jumps: jumps(trim, 0.0, 1.0),
            range,
        };
        let mut pieces = 0;
        let bound = bisect(
            range,
            FIRST_PIECES,
            &[],
            CLOSE_RELATIVE,
            floor,
            [enough, f64::INFINITY],
            None,
            |a, b| {
                pieces += 1;
                piece_reparametrised_within(&sides, net, a, b, false, enough, |t| {
                    reparametrised_endpoint(&sides, net, t)
                })
            },
        )
        .unwrap()
        .expect("the gap is enclosed");
        (bound, pieces)
    }

    /// tangency-labs/solidcraft#23139: a joint of the curve that is smooth in fact costs no
    /// piece where the bound needed is within reach of the second order. The curve is one
    /// parabola over a straight trim on a plane, `lift (2 t - t²)` above it, cut into two
    /// Bézier pieces at `0.99` (de Casteljau's points, so its two spans meet with one
    /// tangent up to their rounding). Through a fitted `ψ` the gap rises to `lift` at the
    /// end with `|g''| = 2 lift`: a first piece, `1 / 32` long, has a second-order term of
    /// `lift / 4096`, so each is within `1.001 lift` as it stands, the last one too, whose
    /// larger end value is `lift`. Across the joint that piece was bounded to the first
    /// order, `lift + h sup |g'| = lift (1 + 2 / 32²)`, above `1.001 lift`, and cut.
    ///
    /// A corner that is one keeps its cost: the curve of two straight pieces that meet
    /// `lift` above the trim at `0.51` has, over the first piece `[0.5, 0.53125]`, end
    /// values of `0.9804 lift` and `0.9566 lift` and no second derivative on either side,
    /// and its bound is `lift`, not the `0.99 lift` asked for.
    #[test]
    fn a_smooth_joint_of_the_curve_costs_no_piece_through_psi() {
        let t = Top::new();
        let lift = 2.0e-4;
        let (a, b) = ([0.2, 0.3], [0.8, 0.35]);
        let half = [0.5, 0.325];
        let data = |c: &Curve, two_d: bool| exact_curve_data(c, two_d).unwrap().unwrap().0;
        let probes = [a, half, b].map(|f| Point2::new(t.uv(f).x, t.uv(f).y));
        let net = NetSurface::of_exact(&t.k, &t.surface, &probes)
            .unwrap()
            .unwrap();
        let psi = hermite_psi(&[(0.0, 0.0), (1.0, 1.0)], [0.0, 1.0]).unwrap();
        assert!(!is_identity(&psi));
        let trim = Top::curve(&[t.uv(a), t.uv(b)], 1, vec![0.0, 0.0, 1.0, 1.0], true);
        let wn = data(&trim, true);

        // (the parabola's Bézier points, and de Casteljau's at the joint)
        let y = 0.99;
        let [b0, b1, b2] = [t.point(a, 0.0), t.point(half, lift), t.point(b, lift)];
        let between = |p: Point3, q: Point3| p + (q - p) * y;
        let (l1, r1) = (between(b0, b1), between(b1, b2));
        let joint = between(l1, r1);
        let smooth = Top::curve(
            &[b0, l1, joint, r1, b2],
            2,
            vec![0.0, 0.0, 0.0, y, y, 1.0, 1.0, 1.0],
            false,
        );
        let cn = data(&smooth, false);
        assert_eq!(kinks(&cn, 0.0, 1.0), [y]);
        let (g, pieces) = reparametrised_pieces_within(&cn, &wn, &psi, &net, 1e-9, 1.001 * lift);
        assert_eq!(pieces, FIRST_PIECES, "the pieces of the bisection");
        assert!(
            g >= lift * (1.0 - 1.0e-12) && g <= 1.001 * lift,
            "{g:e} against {lift:e}"
        );

        let corner = 0.51;
        let peak = [0.2 + 0.6 * corner, 0.3 + 0.05 * corner];
        let cornered = Top::curve(
            &[t.point(a, 0.0), t.point(peak, lift), t.point(b, 0.0)],
            1,
            vec![0.0, 0.0, corner, 1.0, 1.0],
            false,
        );
        let cn = data(&cornered, false);
        assert_eq!(kinks(&cn, 0.0, 1.0), [corner]);
        let (g, _) = reparametrised_pieces_within(&cn, &wn, &psi, &net, 1e-9, 0.99 * lift);
        assert!(
            g >= lift * (1.0 - 1.0e-12) && g <= lift * (1.0 + 2.0 * CLOSE_RELATIVE),
            "{g:e} against {lift:e}"
        );
    }

    /// tangency-labs/solidcraft#25065: a corner of the curve at a piece's end, at equal
    /// parameters, costs no piece. The polyline of `a_trim_with_a_corner_is_bounded` has its
    /// corner at `0.5`, the end of the sixteenth of the bisection's 32 first pieces. With
    /// the trim's own corner there, the gap is `lift` along the normal everywhere; with a
    /// straight trim under a curve whose corner alone is lifted, the gap rises straight to
    /// `lift` at the corner and falls straight after it. Either way the gap is linear over
    /// each first piece (a straight piece of the curve over a straight piece of the trim on
    /// a plane), its second derivative is zero, and every first piece closes as it stands:
    /// 32 pieces, and a bound within the closing fraction of `lift`, which the corner's own
    /// end value holds. Before, the two pieces that end on the corner were bounded with the
    /// curve's two directions hulled, and so were their halves that end there, down to the
    /// length that closes the first-order term.
    #[test]
    fn a_corner_of_the_curve_at_a_pieces_end_costs_no_piece_at_equal_parameters() {
        let t = Top::new();
        let lift = 2.0e-4;
        let (a, m, b) = ([0.2, 0.3], [0.5, 0.325], [0.8, 0.35]);
        let knots = vec![0.0, 0.0, 0.5, 1.0, 1.0];
        let data = |c: &Curve, two_d: bool| exact_curve_data(c, two_d).unwrap().unwrap().0;
        let probes = [a, m, b].map(|f| Point2::new(t.uv(f).x, t.uv(f).y));
        let net = NetSurface::of_exact(&t.k, &t.surface, &probes)
            .unwrap()
            .unwrap();
        let cornered = [a, [0.5, 0.7], b];
        let pairs = [
            (
                Top::curve(&cornered.map(|f| t.point(f, lift)), 1, knots.clone(), false),
                Top::curve(&cornered.map(|f| t.uv(f)), 1, knots.clone(), true),
            ),
            (
                Top::curve(
                    &[t.point(a, 0.0), t.point(m, lift), t.point(b, 0.0)],
                    1,
                    knots,
                    false,
                ),
                Top::curve(&[t.uv(a), t.uv(b)], 1, vec![0.0, 0.0, 1.0, 1.0], true),
            ),
        ];
        for (curve, trim) in &pairs {
            let (cn, wn) = (data(curve, false), data(trim, true));
            assert_eq!(kinks(&cn, 0.0, 1.0), [0.5]);
            let (g, pieces) = same_parameter_pieces(&cn, &wn, &net, [0.0, 1.0], 1e-9);
            assert_eq!(pieces, FIRST_PIECES, "the pieces of the bisection");
            assert!(
                g >= lift * (1.0 - 1.0e-12) && g <= lift * (1.0 + 2.0 * CLOSE_RELATIVE),
                "{g:e} against {lift:e}"
            );
            let same = trim_same_parameter_gap_bound_within(
                &t.k,
                &t.surface,
                curve,
                trim,
                [0.0, 1.0],
                1e-9,
                [f64::NEG_INFINITY, f64::INFINITY],
                None,
            )
            .unwrap()
            .unwrap();
            assert!(
                same >= lift * (1.0 - 1.0e-12) && same <= lift * (1.0 + 2.0 * CLOSE_RELATIVE),
                "{same:e} against {lift:e}"
            );
        }
    }

    /// A knot of multiplicity above the degree, where the trim or the curve may jump, on a
    /// piece's end. Along one line of the plane the curve runs from `0.1` of the face's width
    /// to `0.9` and the trim with it, at equal parameters, but for the stretch before `0.5`,
    /// the end of the sixteenth of the bisection's 32 first pieces: there one of the two
    /// covers `0.05` of the width less than the other and jumps to its place at `0.5`. The
    /// gap grows straight to `step`, that `0.05`, just before the jump, and is nothing at
    /// the jump and after it. The end value at the jump is the far side's, so it says
    /// nothing of the piece that ends there, and the gap has no second derivative: only the
    /// first-order term, from the piece's other end, holds the gap before the jump. The
    /// bound is `step`, within the closing fraction.
    ///
    /// The pairs: the trim jumps where the curve has a corner (bounded to the second order,
    /// and so by nothing, once a corner of the curve on a piece's end stopped counting,
    /// tangency-labs/solidcraft#25065); the curve jumps where the trim has a corner; the
    /// trim jumps where the curve has no knot (bounded to the second order before that
    /// too: the bound came out as the gap at the piece's start, `15/16` of `step`).
    #[test]
    fn a_jump_on_a_pieces_end_is_bounded_from_the_pieces_other_end() {
        let t = Top::new();
        let at = |x: f64| [x, 0.5];
        let step = (t.point(at(0.5), 0.0) - t.point(at(0.45), 0.0)).length();
        let data = |c: &Curve, two_d: bool| exact_curve_data(c, two_d).unwrap().unwrap().0;
        let probes = [0.1, 0.5, 0.9].map(|x| Point2::new(t.uv(at(x)).x, t.uv(at(x)).y));
        let net = NetSurface::of_exact(&t.k, &t.surface, &probes)
            .unwrap()
            .unwrap();
        let jumping = (
            [0.1, 0.4, 0.45, 0.5, 0.9],
            vec![0.0, 0.0, 0.46875, 0.5, 0.5, 1.0, 1.0],
        );
        let cornered = ([0.1, 0.4, 0.5, 0.9], vec![0.0, 0.0, 0.46875, 0.5, 1.0, 1.0]);
        let on_curve = |xs: &[f64], knots: &[f64]| {
            let points: Vec<_> = xs.iter().map(|&x| t.point(at(x), 0.0)).collect();
            Top::curve(&points, 1, knots.to_vec(), false)
        };
        let on_trim = |xs: &[f64], knots: &[f64]| {
            let points: Vec<_> = xs.iter().map(|&x| t.uv(at(x))).collect();
            Top::curve(&points, 1, knots.to_vec(), true)
        };
        let pairs = [
            (
                on_curve(&cornered.0, &cornered.1),
                on_trim(&jumping.0, &jumping.1),
            ),
            (
                on_curve(&jumping.0, &jumping.1),
                on_trim(&cornered.0, &cornered.1),
            ),
            (
                on_curve(&[0.1, 0.9], &[0.0, 0.0, 1.0, 1.0]),
                on_trim(&[0.1, 0.45, 0.5, 0.9], &[0.0, 0.0, 0.5, 0.5, 1.0, 1.0]),
            ),
        ];
        for (i, (curve, trim)) in pairs.iter().enumerate() {
            let (cn, wn) = (data(curve, false), data(trim, true));
            let (cj, wj) = (jumps(&cn, 0.0, 1.0), jumps(&wn, 0.0, 1.0));
            assert_eq!([cj, wj].concat(), [0.5], "pair {i}: one jump, at 0.5");
            let (g, _) = same_parameter_pieces(&cn, &wn, &net, [0.0, 1.0], 1e-9);
            assert!(
                g >= step * (1.0 - 1.0e-12) && g <= step * (1.0 + 2.0 * CLOSE_RELATIVE),
                "pair {i}: {g:e} against {step:e}"
            );
            let same = trim_same_parameter_gap_bound_within(
                &t.k,
                &t.surface,
                curve,
                trim,
                [0.0, 1.0],
                1e-9,
                [f64::NEG_INFINITY, f64::INFINITY],
                None,
            )
            .unwrap()
            .unwrap();
            assert!(
                same >= step * (1.0 - 1.0e-12),
                "pair {i}: {same:e} against {step:e}"
            );
        }
    }

    /// Two jumps inside one piece. Along one line of the plane the curve runs from `0.1` of
    /// the face's width to `0.9` and the trim with it, at equal parameters, but for the
    /// stretch between the parameters `0.51` and `0.52`, both inside the seventeenth of the
    /// bisection's 32 first pieces. There the two are `step`, `0.192` of the width, apart:
    /// the trim jumps away at `0.51` and back at `0.52`; or the curve does; or the trim
    /// jumps away at `0.51` and the curve after it at `0.52`. The gap is nothing at both
    /// ends of every piece and `step` all along the stretch, and it has no slope anywhere.
    /// The stretch is reached from neither end of its piece, so the two end values and the
    /// first-order term bound the piece by rounding. It is bounded from the gap at the jump
    /// it starts on. The bound is `step`, within the closing fraction.
    ///
    /// At equal parameters both jumps' parameters are known: the gap at the first is among
    /// the piece's end values and the piece closes as it stands, in 32 pieces. Through a
    /// `ψ` that is not the identity by its structure (the cubic through `(0, 0)` and
    /// `(1, 1)`), a jump of the trim is still at its own parameter (32 pieces), but a jump
    /// of the curve is where `ψ` crosses it, which nothing gives: the piece carries the
    /// sizes of the curve's jumps in its term, and stays open until a cut parts the two
    /// jumps (34 pieces).
    #[test]
    fn a_stretch_between_two_jumps_in_one_piece_is_bounded_from_the_jump_it_starts_on() {
        let t = Top::new();
        let at = |x: f64| [x, 0.5];
        let step = (t.point(at(0.7), 0.0) - t.point(at(0.508), 0.0)).length();
        let data = |c: &Curve, two_d: bool| exact_curve_data(c, two_d).unwrap().unwrap().0;
        let probes = [0.1, 0.5, 0.9].map(|x| Point2::new(t.uv(at(x)).x, t.uv(at(x)).y));
        let net = NetSurface::of_exact(&t.k, &t.surface, &probes)
            .unwrap()
            .unwrap();
        // (the fractions of the width at the control points, and the knots)
        let line: (&[f64], &[f64]) = (&[0.1, 0.9], &[0.0, 0.0, 1.0, 1.0]);
        let away_and_back: (&[f64], &[f64]) = (
            &[0.1, 0.508, 0.7, 0.708, 0.516, 0.9],
            &[0.0, 0.0, 0.51, 0.51, 0.52, 0.52, 1.0, 1.0],
        );
        // (`0.192` of the width back from `0.51` on, and from `0.52` on)
        let back_first: (&[f64], &[f64]) = (
            &[0.1, 0.508, 0.316, 0.708],
            &[0.0, 0.0, 0.51, 0.51, 1.0, 1.0],
        );
        let back_second: (&[f64], &[f64]) = (
            &[0.1, 0.516, 0.324, 0.708],
            &[0.0, 0.0, 0.52, 0.52, 1.0, 1.0],
        );
        let on_curve = |(xs, knots): (&[f64], &[f64])| {
            let points: Vec<_> = xs.iter().map(|&x| t.point(at(x), 0.0)).collect();
            Top::curve(&points, 1, knots.to_vec(), false)
        };
        let on_trim = |(xs, knots): (&[f64], &[f64])| {
            let points: Vec<_> = xs.iter().map(|&x| t.uv(at(x))).collect();
            Top::curve(&points, 1, knots.to_vec(), true)
        };
        // (the pair, and the pieces through `ψ`)
        let pairs = [
            (on_curve(line), on_trim(away_and_back), FIRST_PIECES),
            (on_curve(away_and_back), on_trim(line), FIRST_PIECES + 2),
            (on_curve(back_second), on_trim(back_first), FIRST_PIECES + 2),
        ];
        let psi = hermite_psi(&[(0.0, 0.0), (1.0, 1.0)], [0.0, 1.0]).unwrap();
        assert!(!is_identity(&psi));
        let mut wrong = Vec::new();
        // (a bound of the bisection alone is to be `step` within the closing fraction, in the
        // pieces given; the kernel's own, which adds what else it bounds, is to hold)
        let mut check = |what: &str, g: f64, pieces: Option<[usize; 2]>| {
            let close = pieces.is_none() || g <= step * (1.0 + 2.0 * CLOSE_RELATIVE);
            let held = g >= step * (1.0 - 1.0e-12) && close;
            if !held || pieces.is_some_and(|[got, expected]| got != expected) {
                wrong.push(format!("{what}: {g:e} against {step:e}, pieces {pieces:?}"));
            }
        };
        for (i, (curve, trim, through_psi)) in pairs.iter().enumerate() {
            let (cn, wn) = (data(curve, false), data(trim, true));
            let (cj, wj) = (jumps(&cn, 0.0, 1.0), jumps(&wn, 0.0, 1.0));
            assert_eq!(cj.len() + wj.len(), 2, "pair {i}: two jumps");
            assert!(
                cj.iter().chain(&wj).all(|&x| 0.5 < x && x < 0.53125),
                "pair {i}: both inside one first piece"
            );
            let (g, pieces) = same_parameter_pieces(&cn, &wn, &net, [0.0, 1.0], 1e-9);
            check(
                &format!("pair {i} at equal parameters"),
                g,
                Some([pieces, FIRST_PIECES]),
            );
            let (g, pieces) = reparametrised_pieces(&cn, &wn, &psi, &net, [0.0, 1.0], 1e-9);
            check(
                &format!("pair {i} through ψ"),
                g,
                Some([pieces, *through_psi]),
            );
            let same = trim_same_parameter_gap_bound_within(
                &t.k,
                &t.surface,
                curve,
                trim,
                [0.0, 1.0],
                1e-9,
                [f64::NEG_INFINITY, f64::INFINITY],
                None,
            )
            .unwrap()
            .unwrap();
            check(&format!("pair {i} from the kernel's bound"), same, None);
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// One jump of the curve crossed twice in one piece. `ψ` is one quadratic span that
    /// rises to its largest value at `0.515`, inside the seventeenth of the bisection's 32
    /// first pieces, and falls again. The curve runs along one line of the plane and steps
    /// `0.05` of the face's width aside at a parameter just below that value, which `ψ`
    /// crosses `1e-7` before its turn and again `1e-7` after it. The trim is the curve's
    /// line as it is before the step, taken through `ψ`. So the gap is `step`, that `0.05`,
    /// between the two crossings and nothing anywhere else, at every piece's end too, until
    /// a piece is `1e-7` long; and its slope is nothing but the width of `ψ'`'s enclosure,
    /// which falls with the piece and is under the floor from a piece `1.5e-5` long on. The
    /// first-order term reaches the stretch between the crossings from neither end: it
    /// bounded the gap by the floor. A `ψ` that may turn in a piece may cross a jump of the
    /// curve there as often as its degree, and the piece carries the jump's size for each.
    /// The bound is `step`, within the closing fraction.
    #[test]
    fn a_jump_of_the_curve_crossed_twice_in_one_piece_is_bounded_by_its_size() {
        let t = Top::new();
        let at = |x: f64| [x, 0.5];
        // (the fraction of the width the curve is at, before its step, at the parameter `v`)
        let on = |v: f64| 0.1 + 0.8 * v;
        let values = [0.3, 0.9, 0.335];
        let [c0, c1, c2] = values;
        // (`ψ(s) = top - bend (s - turn)^2`)
        let bend = 2.0 * c1 - c0 - c2;
        let turn = (c1 - c0) / bend;
        let top =
            c0 * (1.0 - turn) * (1.0 - turn) + 2.0 * c1 * turn * (1.0 - turn) + c2 * turn * turn;
        let apart = 1.0e-7;
        let y = top - bend * apart * apart;
        assert!(0.5 < turn - apart && turn + apart < 0.53125 && y < top);
        let psi = NurbsCurve {
            p: 2,
            n: 3,
            u: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            pw: values.iter().flat_map(|&c| [c, 0.0, 0.0, 1.0]).collect(),
        };
        let aside = 0.05;
        let step = (t.point(at(on(y) + aside), 0.0) - t.point(at(on(y)), 0.0)).length();
        let stepped = [on(0.0), on(y), on(y) + aside, on(1.0) + aside];
        let curve = Top::curve(
            &stepped.map(|x| t.point(at(x), 0.0)),
            1,
            vec![0.0, 0.0, y, y, 1.0, 1.0],
            false,
        );
        let trim = Top::curve(
            &values.map(|c| t.uv(at(on(c)))),
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            true,
        );
        let data = |c: &Curve, two_d: bool| exact_curve_data(c, two_d).unwrap().unwrap().0;
        let (cn, wn) = (data(&curve, false), data(&trim, true));
        assert_eq!(jumps(&cn, 0.0, 1.0), [y]);
        assert!(jumps(&wn, 0.0, 1.0).is_empty());
        let probes = [0.1, 0.5, 0.9].map(|x| Point2::new(t.uv(at(x)).x, t.uv(at(x)).y));
        let net = NetSurface::of_exact(&t.k, &t.surface, &probes)
            .unwrap()
            .unwrap();
        let (g, _) = reparametrised_pieces(&cn, &wn, &psi, &net, [0.0, 1.0], 1e-9);
        assert!(
            g >= step * (1.0 - 1.0e-12) && g <= step * (1.0 + 2.0 * CLOSE_RELATIVE),
            "{g:e} against {step:e}"
        );
    }

    /// A quarter circle on a cone with a trim along it: the cone is one rational quadratic
    /// span around (`u` in `[0, 1]`) and straight along (`v` in `[0, 1]`, of radius
    /// `10 + 2.5 v` at height `10 v`); the curve is the cone's circle at `v = 0.5` over
    /// `[0, 1]`, as one span or (`cut`) with a knot of full multiplicity at `0.5`, the same
    /// curve to rounding (the two halves de Casteljau's step at `0.5` makes of its
    /// homogeneous points); the trim is the cubic `u = t` whose `v` control values are
    /// `0.5 - 1e-11` and `0.5 + 1e-11` in turn.
    fn quarter_circle_on_a_cone(cut: bool) -> (Kernel, Surface, Curve, Curve) {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as NurbSurface;
        let k = Kernel::default();
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let around = [[1.0, 0.0, 1.0], [1.0, 1.0, w], [0.0, 1.0, 1.0]];
        let at = |[x, y, w]: [f64; 3], v: f64| {
            let r = 10.0 + 2.5 * v;
            [w * r * x, w * r * y, w * 10.0 * v, w]
        };
        let point = |[x, y, z, w]: [f64; 4]| CPoint::new(x, y, z, w);
        let net: Vec<Vec<CPoint>> = around
            .iter()
            .map(|&c| vec![point(at(c, 0.0)), point(at(c, 1.0))])
            .collect();
        let cone = NurbSurface::new(
            net,
            2,
            1,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        let surface = Surface::from(BSplineSurface::from_nurb(cone, false));
        let [p0, p1, p2] = around.map(|c| at(c, 0.5));
        let mean = |a: [f64; 4], b: [f64; 4]| [0, 1, 2, 3].map(|i| 0.5 * (a[i] + b[i]));
        let (points, knots) = if cut {
            let (before, after) = (mean(p0, p1), mean(p1, p2));
            (
                vec![p0, before, mean(before, after), after, p2],
                vec![0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0],
            )
        } else {
            (vec![p0, p1, p2], vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0])
        };
        let circle = NurbCurve::new(points.into_iter().map(point).collect(), 2, knots).unwrap();
        let curve = Curve::from(BSplineCurve::from_nurb(circle, 3, false));
        let mut knots = vec![0.0; 4];
        knots.extend((1..8).map(|i| 0.125 * f64::from(i)));
        knots.extend([1.0; 4]);
        // (`u` at the knots' averages: the cubic is `u = t`)
        let points: Vec<Point3> = (0..11)
            .map(|i| {
                let u = (knots[i + 1] + knots[i + 2] + knots[i + 3]) / 3.0;
                let side = if i % 2 == 0 { -1.0e-11 } else { 1.0e-11 };
                Point3::new(u, 0.5 + side, 0.0)
            })
            .collect();
        let trim = Top::curve(&points, 3, knots, true);
        (k, surface, curve, trim)
    }

    /// tangency-labs/solidcraft#25065: at equal parameters, a piece that ends on a knot of
    /// full multiplicity of its curve is bounded as that piece of the same curve without
    /// the knot, and the bisection takes as many pieces. The circle of
    /// `quarter_circle_on_a_cone` cut at `0.5` is the uncut one to rounding, so its gap from
    /// the trim's image is the same function and has the same second-order term
    /// `h² / 8 sup |g''|` over any piece; the knot is the end of a first piece of the
    /// bisection of `[0.25, 0.75]`, and of every piece below that ends there. `ψ` is the
    /// identity, so such a piece sweeps `[a, b]` of the curve and no more, and the curve's
    /// derivatives over it are those of the span it lies in ([`piece_reparametrised`]).
    /// Before, the range was the enclosure of `ψ`'s evaluation, a few units in the last
    /// place past the knot, and the piece took the first-order term `h sup |g'|` with the
    /// two spans' derivatives hulled, which falls only with the square of the piece's length
    /// at the size of the circle's own second derivative: the pieces beside the knot were
    /// halved further than any other.
    #[test]
    fn a_piece_that_ends_on_a_knot_of_its_curve_is_bounded_as_one_with_no_knot_there() {
        let (k, surface, plain, trim) = quarter_circle_on_a_cone(false);
        let cut = quarter_circle_on_a_cone(true).2;
        let data = |c: &Curve| NurbsCurve::of(c.b_spline_base().unwrap()).unwrap();
        let (cn, cc, wn) = (data(&plain), data(&cut), data(&trim));
        assert!(kinks(&cn, 0.0, 1.0).is_empty());
        assert_eq!(kinks(&cc, 0.0, 1.0), [0.5]);
        let net = NetSurface::of_exact(&k, &surface, &[Point2::new(0.5, 0.5)])
            .unwrap()
            .unwrap();
        let range = [0.25, 0.75];
        let id = identity_psi(range);
        let term = |curve: &NurbsCurve, a: f64, b: f64| {
            let sides = Sides {
                curve,
                trim: &wn,
                psi: &id,
                curve_kinks: kinks(curve, 0.25, 0.75),
                trim_kinks: vec![],
                curve_jumps: jumps(curve, 0.25, 0.75),
                trim_jumps: vec![],
                range,
            };
            let p = piece_reparametrised(&sides, &net, a, b, false, |t| {
                reparametrised_endpoint(&sides, &net, t)
            })
            .unwrap()
            .expect("the piece is enclosed");
            (p.ends, p.with_slack)
        };
        for cuts in [8_u32, 32, 128, 512] {
            let h = 1.0 / f64::from(cuts);
            for (a, b) in [(0.5 - h, 0.5), (0.5, 0.5 + h)] {
                let (ends, with_knot) = term(&cc, a, b);
                let (_, without) = term(&cn, a, b);
                assert!(
                    with_knot <= without * (1.0 + 1.0e-6) + 1.0e-13,
                    "[{a}, {b}]: {with_knot:e} with the knot against {without:e} without"
                );
                // and the bound holds: the trim's image is within the cone's slope times
                // its wobble of the circle
                let mut sampled = 0.0_f64;
                for j in 0..=16 {
                    let t = a + (b - a) * f64::from(j) / 16.0;
                    let uv = trim.evaluate_point(&k, t).unwrap();
                    let on = surface.evaluate_point(&k, Point2::new(uv.x, uv.y)).unwrap();
                    sampled = sampled.max((on - cut.evaluate_point(&k, t).unwrap()).length());
                }
                assert!(
                    sampled <= ends + with_knot,
                    "{sampled:e} against {ends:e} + {with_knot:e}"
                );
            }
        }
        let (with_knot, pieces) = same_parameter_pieces(&cc, &wn, &net, range, 1.0e-6);
        let (without, plain_pieces) = same_parameter_pieces(&cn, &wn, &net, range, 1.0e-6);
        assert!(
            pieces <= plain_pieces + plain_pieces / 32,
            "{pieces} pieces with the knot against {plain_pieces} without"
        );
        assert!(
            with_knot <= without + 1.0e-9,
            "{with_knot:e} against {without:e}"
        );
    }

    /// [`curve_uv_gap_bound`] of a line `lift` above the bilinear plane patch z = 0 (x, y
    /// in 0..1), at the UV line under it with the same parameters: at least `lift` and no
    /// more than rounding above it. The same line read at the UV line's reversed parameters
    /// (the same image, other points) is bounded by its true gap, which at either end is
    /// the shadow's whole length (about 0.5831); an empty range encloses nothing. A corner of
    /// the curve inside a first piece (a spike to 1e-3 between two ends on the plane) is
    /// seen: the pieces are cut there.
    #[test]
    fn a_line_over_its_uv_line_is_bounded_by_its_height() {
        use crate::nurbs::b_spline_curve::KnotType;
        use crate::nurbs::b_spline_surface::{
            BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData,
        };
        let k = Kernel::default();
        let plane = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 1,
            v_degree: 1,
            control_points: &[
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(0.0, 1.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(1.0, 1.0, 0.0),
            ],
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[2, 2],
            v_multiplicities: &[2, 2],
            u_knots: &[0.0, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: Some(&[1.0; 4]),
            uv_domain: None,
        })
        .unwrap();
        let surface = Surface::from(plane);
        let line = |a: [f64; 3], b: [f64; 3]| {
            let c = NurbCurve::new(
                vec![
                    CPoint::new(a[0], a[1], a[2], NOW),
                    CPoint::new(b[0], b[1], b[2], NOW),
                ],
                1,
                vec![0.0, 0.0, 1.0, 1.0],
            )
            .unwrap();
            BSplineCurve::from_nurb(c, 3, false)
        };
        let lift = 4.2e-7;
        let curve = line([0.2, 0.3, lift], [0.7, 0.6, lift]);
        let uv = line([0.2, 0.3, 0.0], [0.7, 0.6, 0.0]);
        let g = curve_uv_gap_bound(&k, &curve, &uv, &surface, [0.0, 1.0], 1e-9)
            .unwrap()
            .unwrap();
        assert!(g >= lift && g <= lift * (1.0 + 1e-6), "{g:e}");
        let reversed = line([0.7, 0.6, 0.0], [0.2, 0.3, 0.0]);
        let g = curve_uv_gap_bound(&k, &curve, &reversed, &surface, [0.0, 1.0], 1e-9)
            .unwrap()
            .unwrap();
        // (at either end the curve is the shadow's length from its image: the whole gap, not
        // a part of it; its rounding is far below the 1e-12 allowed)
        let full = (0.5_f64 * 0.5 + 0.3 * 0.3 + lift * lift).sqrt();
        assert!(g >= full * (1.0 - 1e-12), "{g:e} against {full:e}");
        let empty = curve_uv_gap_bound(&k, &curve, &uv, &surface, [0.5, 0.5], 1e-9).unwrap();
        assert_eq!(empty, None);
        // (a corner of the curve inside a first piece, `[0, 1/32]`: the line over its UV
        // line but for a spike to 1e-3 at t = 1/64, back at t = 1/32; the piece's ends and
        // the spans' second derivatives are all 0, so only a cut at the corner sees it)
        let at = |t: f64| CPoint::new(0.2 + 0.5 * t, 0.3 + 0.3 * t, 0.0, NOW);
        let mut spike = at(1.0 / 64.0);
        spike.z = 1e-3;
        let c = NurbCurve::new(
            vec![at(0.0), spike, at(1.0 / 32.0), at(1.0)],
            1,
            vec![0.0, 0.0, 1.0 / 64.0, 1.0 / 32.0, 1.0, 1.0],
        )
        .unwrap();
        let spiked = BSplineCurve::from_nurb(c, 3, false);
        let g = curve_uv_gap_bound(&k, &spiked, &uv, &surface, [0.0, 1.0], 1e-9)
            .unwrap()
            .unwrap();
        assert!(g >= 1e-3, "{g:e}");
        // (a cancelled kernel stops the bisection: cancellation, not an unenclosed gap)
        let token = crate::kernel::CancelToken::default();
        token.cancel();
        let cancelled = Kernel {
            cancel: Some(token),
            ..Kernel::default()
        };
        let stopped = curve_uv_gap_bound(&cancelled, &curve, &uv, &surface, [0.0, 1.0], 1e-9);
        assert!(
            matches!(&stopped, Err(e) if e.is_cancelled()),
            "{stopped:?}"
        );
    }

    /// A half-unit piece of a line whose point `P` is `1e8` away: the piece lies near the origin,
    /// so its NURB's control points are small, but the analytic point `P + s V` rounds at the
    /// scale of `P` (its STEP parameter `s` is near `-1e8`), about `1e-8`. The slack is at
    /// least the measured distance between the analytic point and its NURB's point at every
    /// sampled parameter (this shows the measured gap only; the bound itself is derived), and
    /// a bound in the size of the control points alone (`γ_32` of `8 m`) falls short of it.
    #[test]
    fn a_line_piece_far_from_its_point_has_a_slack_at_the_point_scale() {
        use crate::curve::line::BoundedLineOptions;
        use crate::geom::extent1d::Extent1d;
        use crate::math::Vec3;
        let far = 1e8;
        for (dir, lo) in [
            (Vec3::new(1.0, 0.0, 0.0), -far + 0.25),
            (Vec3::new(3.0, 4.0, 12.0), -far + 0.1),
        ] {
            let unit = dir / dir.length();
            let p = Point3::new(far * unit.x, far * unit.y, far * unit.z);
            let mut line = Line::bounded(
                p,
                dir,
                &Extent1d::from_min_max(lo, lo + 0.5),
                &BoundedLineOptions::default(),
            );
            // (its NURB over `[0, 1]`: the STEP parameter is then computed from it, rounding
            // at the scale of `P`; over the STEP interval itself the NURB parameter carries
            // the same rounding and the two agree)
            line.edit_parameterization(&Extent1d::from_min_max(0.0, 1.0))
                .unwrap();
            let slack = line_evaluation_slack(&line, false).unwrap();
            let (cn, curve_slack) = exact_curve_data(&Curve::from(line.clone()), false)
                .unwrap()
                .unwrap();
            assert_eq!(slack.to_bits(), curve_slack.to_bits());
            let (t0, t1) = (cn.u[1], cn.u[2]);
            let q = |i: usize| [cn.pw[4 * i], cn.pw[4 * i + 1], cn.pw[4 * i + 2]];
            let (q0, q1) = (q(0), q(1));
            let m = q0.iter().chain(&q1).fold(0.0_f64, |a, x| a.max(x.abs()));
            assert!(m < 1.0, "the piece is near the origin: {m:e}");
            let old = crate::nurbs::math::gamma(32) * 8.0 * m;
            let mut measured = 0.0_f64;
            for i in 0..=1000 {
                let t = t0 + (t1 - t0) * f64::from(i) / 1000.0;
                let lam = (t - t0) / (t1 - t0);
                let a = line.evaluate_point(t);
                let d = [a.x, a.y, a.z]
                    .iter()
                    .zip(q0.iter().zip(&q1))
                    .map(|(a, (x0, x1))| a - ((1.0 - lam) * x0 + lam * x1))
                    .fold(0.0_f64, |s, d| s + d * d)
                    .sqrt();
                measured = measured.max(d);
            }
            assert!(measured > old, "{measured:e} against the old {old:e}");
            assert!(slack >= measured, "{slack:e} against {measured:e}");
            // and of the order of the point's rounding, not far beyond it
            assert!(slack < 1e-6, "{slack:e}");
        }
    }

    /// Two curves side by side from end to end: a line 10 long and one `3e-4` beside it, either
    /// way, within `3e-4` of each other; a quarter circle of radius 10 and one of `10 + 1e-4`,
    /// within `1e-4`; a line and one that stops 1 short of its end, no less than 1; and a line and
    /// one with a bump of `1e-3` from 10.3 to 10.5, wherever it is, no less than `1e-3`. No bound
    /// for nothing asked.
    #[test]
    fn curves_side_by_side_are_within_their_distance() {
        let k = Kernel::default();
        let straight = |points: &[[f64; 2]]| {
            let net: Vec<CPoint> = points
                .iter()
                .map(|p| CPoint::new(p[0], p[1], 0.0, NOW))
                .collect();
            let mut knots = vec![points[0][0]];
            knots.extend(points.iter().map(|p| p[0]));
            knots.push(points[points.len() - 1][0]);
            BSplineCurve::from_nurb(NurbCurve::new(net, 1, knots).unwrap(), 3, false)
        };
        let gap = |a: &BSplineCurve, b: &BSplineCurve, same_way: bool| {
            curves_alongside_gap_bound(&k, a, b, same_way, 1e-7)
                .unwrap()
                .unwrap()
        };
        let line = straight(&[[0.0, 0.0], [10.0, 0.0]]);
        let beside = straight(&[[0.0, 3e-4], [10.0, 3e-4]]);
        let g = gap(&line, &beside, true);
        assert!((3e-4 - 1e-12..3.01e-4).contains(&g), "{g:e}");
        // (from its other end it is 10 off)
        assert!(gap(&line, &beside, false) >= 10.0);
        let arc = |r: f64| {
            crate::primitive::api_curves::create_arc(Point3::new(0.0, 0.0, 0.0), r, 0.0, 90.0)
                .unwrap()
        };
        let g = gap(&arc(10.0), &arc(10.0 + 1e-4), true);
        assert!((1e-4 - 1e-12..1.01e-4).contains(&g), "{g:e}");
        let short = straight(&[[0.0, 0.0], [9.0, 0.0]]);
        assert!(gap(&line, &short, true) >= 1.0 - 1e-12);
        let long = straight(&[[0.0, 0.0], [20.0, 0.0]]);
        let bump = straight(&[
            [0.0, 0.0],
            [10.3, 0.0],
            [10.4, 1e-3],
            [10.5, 0.0],
            [20.0, 0.0],
        ]);
        for g in [gap(&bump, &long, true), gap(&long, &bump, true)] {
            assert!((1e-3 - 1e-12..1.1e-3).contains(&g), "{g:e}");
        }
        let none = curves_alongside_gap_bound(&k, &line, &beside, true, 0.0).unwrap();
        assert_eq!(none, None);
    }

    /// [`curve_uv_gap_lower_bound`] of a line `lift` above the bilinear plane patch z = 0 (x,
    /// y in 0..1) at its UV line: at every parameter the gap is exactly `lift`, and the lower
    /// bound is at most that (and at most [`curve_uv_gap_bound`]'s upper bound) and below it
    /// by no more than rounding, a UV point on the net's end (`u = 1`) included. Read at the
    /// reversed UV line, at `t = 0` the gap is the shadow's whole length. Nothing is enclosed
    /// at a parameter outside the domain or not finite, nor where the UV line runs far past
    /// the net's end.
    #[test]
    fn a_line_over_its_uv_line_has_its_height_as_lower_bound() {
        use crate::nurbs::b_spline_curve::KnotType;
        use crate::nurbs::b_spline_surface::{
            BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData,
        };
        let k = Kernel::default();
        let plane = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 1,
            v_degree: 1,
            control_points: &[
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(0.0, 1.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(1.0, 1.0, 0.0),
            ],
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[2, 2],
            v_multiplicities: &[2, 2],
            u_knots: &[0.0, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: Some(&[1.0; 4]),
            uv_domain: None,
        })
        .unwrap();
        let surface = Surface::from(plane);
        let line = |a: [f64; 3], b: [f64; 3]| {
            let c = NurbCurve::new(
                vec![
                    CPoint::new(a[0], a[1], a[2], NOW),
                    CPoint::new(b[0], b[1], b[2], NOW),
                ],
                1,
                vec![0.0, 0.0, 1.0, 1.0],
            )
            .unwrap();
            BSplineCurve::from_nurb(c, 3, false)
        };
        let lift = 4.2e-7;
        let lower = |c: &BSplineCurve, w: &BSplineCurve, t: f64| {
            curve_uv_gap_lower_bound(&k, c, w, &surface, t).unwrap()
        };
        // (to the net's end u = 1 at t = 1)
        let curve = line([0.2, 0.3, lift], [1.0, 0.6, lift]);
        let uv = line([0.2, 0.3, 0.0], [1.0, 0.6, 0.0]);
        let upper = curve_uv_gap_bound(&k, &curve, &uv, &surface, [0.0, 1.0], 1e-9)
            .unwrap()
            .unwrap();
        // the bound gives up rounding only: coordinates near 1 cost a few ulps of 1 (at
        // t = 1 the UV box rounds past the net's end, and the continuation's slack, about
        // 6e-15, is taken off)
        for t in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let lo = lower(&curve, &uv, t).unwrap_or_else(|| panic!("t {t}: not enclosed"));
            assert!(
                lo <= lift && lo <= upper && lo >= lift - 1e-13,
                "t {t}: {lo:e} against {lift:e} (upper {upper:e})"
            );
        }
        let reversed = line([1.0, 0.6, 0.0], [0.2, 0.3, 0.0]);
        let full = (0.8_f64 * 0.8 + 0.3 * 0.3 + lift * lift).sqrt();
        let lo = lower(&curve, &reversed, 0.0).unwrap();
        assert!(lo <= full && lo >= full * (1.0 - 1e-12), "{lo:e} {full:e}");
        for t in [-0.5, 1.5, f64::NAN, f64::INFINITY] {
            assert_eq!(lower(&curve, &uv, t), None, "t {t}");
        }
        let far = line([0.2, 0.3, 0.0], [1.5, 0.3, 0.0]);
        let over = line([0.2, 0.3, lift], [1.5, 0.3, lift]);
        assert!(lower(&over, &far, 0.0).is_some());
        assert_eq!(lower(&over, &far, 1.0), None);
    }

    /// The top face (`z = 3`) of a 1 x 2 x 3 box: its surface, a plane with a net.
    fn top_plane(k: &mut Kernel) -> Surface {
        let b =
            crate::primitive::api_primitives::create_box(k, Point3::ZERO, 1.0, 2.0, 3.0).unwrap();
        for f in crate::query::api_queries::get_faces(&b).unwrap() {
            let s = crate::topology::face::p2::surface(&b, f)
                .unwrap()
                .unwrap()
                .clone();
            if let crate::surface::surface::p2::SurfaceKind::Plane(p) = s.kind() {
                let uv = p.project_point_to_uv_domain(Point3::new(0.5, 1.0, 7.0));
                if (s.evaluate_point(k, uv).unwrap().z - 3.0).abs() < 1e-12 {
                    return s;
                }
            }
        }
        panic!("no top face");
    }

    /// The UV of `p` dropped onto the plane `s`.
    fn plane_uv(s: &Surface, p: Point3) -> Point2 {
        match s.kind() {
            crate::surface::surface::p2::SurfaceKind::Plane(pl) => pl.project_point_to_uv_domain(p),
            _ => panic!("not a plane"),
        }
    }

    /// A line piece `lift` above a plane, matched to it at its two feet: every point is
    /// exactly `lift` above it, the line and the plane are polynomial, so the bound is at
    /// least `lift` and no more than rounding above it, either way round the parameters run.
    #[test]
    fn a_line_piece_above_a_plane_is_bounded_by_its_height() {
        let mut k = Kernel::default();
        let s = top_plane(&mut k);
        let lift = 6.8e-5;
        let (a, b) = (
            Point3::new(0.2, 0.3, 3.0 + lift),
            Point3::new(0.7, 1.6, 3.0 + lift),
        );
        let line = Curve::from(
            Line::create_line_segment(
                3,
                a,
                b,
                Some(&crate::geom::extent1d::Extent1d::from_min_max(0.0, 1.0)),
            )
            .unwrap(),
        );
        let (ua, ub) = (plane_uv(&s, a), plane_uv(&s, b));
        for (t, uv) in [([0.0, 1.0], [ua, ub]), ([1.0, 0.0], [ub, ua])] {
            let g = curve_piece_gap_bound(&k, &line, t, PieceTarget::Surface(&s, uv), 0.0, 1.0)
                .unwrap()
                .unwrap();
            assert!(
                g >= lift && g <= lift * (1.0 + 1e-6),
                "{g:e} against {lift:e}"
            );
        }
        // the half piece matched to the wrong half of the plane: the witness is a bound
        // only, so the bound grows with the mismatch, never below the true gap
        let mid = plane_uv(&s, Point3::new(0.45, 0.95, 3.0));
        let g = curve_piece_gap_bound(
            &k,
            &line,
            [0.0, 1.0],
            PieceTarget::Surface(&s, [ua, mid]),
            0.0,
            1.0,
        )
        .unwrap()
        .unwrap();
        assert!(g >= lift, "{g:e}");
    }

    /// A segment against a point off its middle: the farthest point of the segment is an
    /// end, `sqrt(0.25 + d^2)` away (the segment's second derivative is zero, so the bound
    /// is the end values and rounding).
    #[test]
    fn a_segment_against_a_point_is_bounded_by_its_farther_end() {
        let k = Kernel::default();
        let line = Curve::from(
            Line::create_line_segment(
                3,
                Point3::ZERO,
                Point3::new(1.0, 0.0, 0.0),
                Some(&crate::geom::extent1d::Extent1d::from_min_max(0.0, 1.0)),
            )
            .unwrap(),
        );
        let d = 3.0e-3;
        let want = (0.25_f64 + d * d).sqrt();
        let g = curve_piece_gap_bound(
            &k,
            &line,
            [0.0, 1.0],
            PieceTarget::Point(Point3::new(0.5, d, 0.0)),
            0.0,
            10.0,
        )
        .unwrap()
        .unwrap();
        assert!(
            g >= want && g <= want * (1.0 + 1e-9),
            "{g:e} against {want:e}"
        );
    }

    /// An arc of radius `r` over `2 theta` against its chord: the arc's middle is the
    /// sagitta `r (1 - cos theta)` from the chord, and the bound, whatever witness map is
    /// used, is no smaller; at a limit below the sagitta the certificate does not accept.
    #[test]
    fn an_arc_against_its_chord_is_bounded_by_at_least_the_sagitta() {
        let k = Kernel::default();
        let (r, deg) = (2.0_f64, 10.0_f64);
        let arc = Curve::from(
            crate::primitive::api_curves::create_arc(Point3::ZERO, r, -deg, deg).unwrap(),
        );
        let base = NurbsCurve::of(arc.b_spline_base().unwrap()).unwrap();
        let (t0, t1) = (base.u[base.p], base.u[base.n]);
        let th = deg.to_radians();
        let (a, b) = (
            Point3::new(r * det::cos(th), -r * det::sin(th), 0.0),
            Point3::new(r * det::cos(th), r * det::sin(th), 0.0),
        );
        let chord = Curve::from(
            Line::create_line_segment(
                3,
                a,
                b,
                Some(&crate::geom::extent1d::Extent1d::from_min_max(0.0, 1.0)),
            )
            .unwrap(),
        );
        let sagitta = r * (1.0 - det::cos(th));
        let g = curve_piece_gap_bound(
            &k,
            &arc,
            [t0, t1],
            PieceTarget::Curve(&chord, [0.0, 1.0]),
            0.0,
            1.0,
        )
        .unwrap()
        .unwrap();
        assert!(
            g >= sagitta && g < 2.0 * sagitta,
            "{g:e} against {sagitta:e}"
        );
        let tol = 0.5 * sagitta;
        let g = curve_piece_gap_bound(
            &k,
            &arc,
            [t0, t1],
            PieceTarget::Curve(&chord, [0.0, 1.0]),
            0.01 * tol,
            tol,
        )
        .unwrap()
        .unwrap();
        assert!(g > tol, "{g:e} accepted at {tol:e}");
    }

    /// The near-tangent counterexample to a reach argued from the crossing angle: a curve
    /// that touches the plane at both ends, `z = 3 + k u (1 - u)(u^2 + eps)`, nearly
    /// tangent at `u = 0` (slope `k eps`), whose middle bows `k / 8`-ish off it. Both ends
    /// lie on the plane, any reach argued from them accepts the piece; the certificate
    /// bounds the bow and refuses at a tolerance below it.
    #[test]
    fn a_piece_on_the_plane_at_both_ends_that_bows_off_it_is_refused() {
        let mut k = Kernel::default();
        let s = top_plane(&mut k);
        let (kk, eps) = (8.0e-4_f64, 1.0e-6_f64);
        // z - 3 in Bernstein form of degree 4: (0, k eps / 4, k eps / 3, k (eps + 1) / 4, 0)
        let z = [
            0.0,
            kk * eps / 4.0,
            kk * eps / 3.0,
            kk * (eps + 1.0) / 4.0,
            0.0,
        ];
        let pts = (0..5)
            .map(|i| CPoint::new(0.2 + 0.5 * i as f64 / 4.0, 0.5, 3.0 + z[i], NOW))
            .collect();
        let bez = NurbCurve::new(
            pts,
            4,
            vec![0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0],
        )
        .unwrap();
        let bow = Curve::from(BSplineCurve::from_nurb(bez, 3, false));
        // the true largest gap, from the polynomial on a fine grid (a lower bound)
        let peak = (0..=1000)
            .map(|i| {
                let u = f64::from(i) / 1000.0;
                kk * u * (1.0 - u) * (u * u + eps)
            })
            .fold(0.0_f64, f64::max);
        let uv = [
            plane_uv(&s, Point3::new(0.2, 0.5, 3.0)),
            plane_uv(&s, Point3::new(0.7, 0.5, 3.0)),
        ];
        let tol = 0.5 * peak;
        let g = curve_piece_gap_bound(
            &k,
            &bow,
            [0.0, 1.0],
            PieceTarget::Surface(&s, uv),
            0.01 * tol,
            tol,
        )
        .unwrap()
        .unwrap();
        assert!(g > tol, "{g:e} accepted at {tol:e} (peak {peak:e})");
        let g = curve_piece_gap_bound(&k, &bow, [0.0, 1.0], PieceTarget::Surface(&s, uv), 0.0, 1.0)
            .unwrap()
            .unwrap();
        assert!(
            g >= peak && g <= peak * (1.0 + 1e-2),
            "{g:e} against {peak:e}"
        );
    }

    /// A cap circle: its planar face, its curve and the curve's interval.
    type CapCircle = (crate::topology::FaceId, BSplineCurve, [f64; 2]);

    /// A cylinder of radius 12.5 (a round tube's profile, #20373): each of its two cap
    /// circles (an ellipse's B-spline, with its interval) and its planar cap face.
    fn cap_circles() -> (Kernel, crate::topology::Brep, Vec<CapCircle>) {
        use crate::curve::curve::p2::CurveKind;
        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_cylinder(&mut k, Point3::ZERO, 12.5, 50.0)
            .unwrap();
        let mut out = Vec::new();
        for e in crate::query::api_queries::get_edges(&b).unwrap() {
            let rec = b.edge(e).unwrap();
            let Some(CurveKind::Ellipse(el)) = rec.curve.as_ref().map(Curve::kind) else {
                continue;
            };
            for f in crate::topology::edge::faces(&b, e, None).unwrap() {
                let s = b.face(f).unwrap().surface.as_ref().unwrap();
                if matches!(s.kind(), crate::surface::surface::SurfaceKind::Plane(_)) {
                    let ivl = rec.interval;
                    out.push((f, el.base().clone_exact(), [ivl.min(), ivl.max()]));
                }
            }
        }
        (k, b, out)
    }

    /// tangency-labs/solidcraft#23213: a straight degree-1 curve with a knot inside its range,
    /// its speed along the line jumping there, is not taken as one piece by the ruled-net bound (the
    /// piece's second-order term would not see the jump), nor is a quadratic with a simple
    /// interior knot, while the same line as one span is; and a curve 1 off the plane at its
    /// interior knot is bounded by at least 1.
    #[test]
    fn a_line_with_an_interior_knot_is_not_one_ruled_piece() {
        let (k, b, caps) = cap_circles();
        let (f, _, _) = caps.first().unwrap();
        let surface = b.face(*f).unwrap().surface.clone().unwrap();
        let cn = |pw: Vec<f64>, u: Vec<f64>| NurbsCurve {
            p: 1,
            n: pw.len() / 4,
            u,
            pw,
        };
        // along x on the cap's plane (z = 0 or 50), its speed jumping at t = 0.5
        let z = surface.evaluate_point(&k, Point2::new(0.5, 0.5)).unwrap().z;
        let kinked = cn(
            vec![0.0, 0.0, z, 1.0, 1.0, 0.0, z, 1.0, 10.0, 0.0, z, 1.0],
            vec![0.0, 0.0, 0.5, 1.0, 1.0],
        );
        assert!(!line_on_ruled_net(&k, &surface, &kinked, 0.0, 1.0).unwrap());
        let span = cn(
            vec![0.0, 0.0, z, 1.0, 10.0, 0.0, z, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        );
        assert!(line_on_ruled_net(&k, &surface, &span, 0.0, 1.0).unwrap());
        // a simple interior knot of a quadratic (no kink there) counts as well
        let quadratic = NurbsCurve {
            p: 2,
            n: 4,
            u: vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0],
            pw: vec![
                0.0, 0.0, z, 1.0, 1.0, 0.0, z, 1.0, 4.0, 0.0, z, 1.0, 10.0, 0.0, z, 1.0,
            ],
        };
        assert!(!line_on_ruled_net(&k, &surface, &quadratic, 0.0, 1.0).unwrap());
        // and a degree-1 curve 1 off the cap's plane at its interior knot is bounded by at
        // least that gap
        let lifted = NurbCurve::new(
            vec![
                CPoint::new(-2.0, 0.0, z, NOW),
                CPoint::new(0.0, 0.0, z + 1.0, NOW),
                CPoint::new(2.0, 0.0, z, NOW),
            ],
            1,
            vec![0.0, 0.0, 0.5, 1.0, 1.0],
        )
        .unwrap();
        let lifted = BSplineCurve::from_nurb(lifted, 3, false);
        let within = [1e-5, f64::INFINITY];
        let g = curve_face_gap_bound_within(&k, &b, *f, &lifted, [0.0, 1.0], 1e-8, within).unwrap();
        assert!(g.is_none_or(|g| g >= 1.0), "{g:?}");
    }

    /// `cn` rebuilt as a B-spline with each control point moved by `dz` along z.
    fn moved(cn: &NurbsCurve, dz: f64) -> BSplineCurve {
        let cps = cn
            .pw
            .chunks_exact(4)
            .map(|q| CPoint::new(q[0], q[1], (q[2] / q[3] + dz) * q[3], q[3]))
            .collect();
        let c = NurbCurve::new(cps, cn.p, cn.u.clone()).unwrap();
        BSplineCurve::from_nurb(c, 3, false)
    }

    /// #20373: a circle lying in its plane face is shown within `1e-5` by its control points
    /// alone. Before the plane bound the bisection cut each circle into about 8160 pieces (the
    /// straight map between two feet is a chord of the circle's image, its sagitta the
    /// second-order term), about 60 ms each in a release build.
    #[test]
    fn a_circle_in_its_plane_face_is_bounded_without_cutting_it() {
        let (k, b, caps) = cap_circles();
        assert_eq!(caps.len(), 2, "two cap circles, each on its cap");
        for (f, circle, range) in &caps {
            let within = [1e-5, f64::INFINITY];
            let (g, pieces) =
                curve_face_gap_bound_within_counted(&k, &b, *f, circle, *range, 1e-8, within)
                    .unwrap();
            assert!(g.is_some_and(|g| (0.0..=1e-5).contains(&g)), "{g:?}");
            assert!(pieces <= FIRST_PIECES, "{pieces} pieces");
            // the bisection alone shows the same: within `enough` (only the value differs,
            // and the contract leaves any value up to `enough`)
            let cut = Cell::new(0);
            let alone =
                bisected_face_gap_bound(&k, &b, *f, circle, *range, 1e-8, within, &cut).unwrap();
            assert!(alone.is_some_and(|g| g <= 1e-5), "{alone:?}");
            assert!(cut.get() > 1000, "{} pieces", cut.get());
        }
    }

    /// The pieces on the surface bisection's stack worked out ahead beside each other
    /// ([`StackAhead`]) give its bound bit for bit, and its piece count: a circle in its cap's
    /// plane (over 1000 pieces, within `enough`) and one `2e-5` off it (past `enough`), with
    /// and without `over`, each bounded by a kernel that works pieces out ahead and by one that
    /// declines to (its cancel token counts its polls).
    #[test]
    fn surface_pieces_worked_out_ahead_are_the_pieces_one_by_one() {
        let (k, b, caps) = cap_circles();
        let (f, circle, range) = caps.first().unwrap();
        let off = moved(&NurbsCurve::of(circle).unwrap(), 2e-5);
        let mut alone = Kernel::default();
        alone.set_cancel_token(crate::kernel::CancelToken::after_polls(u64::MAX));
        assert!(crate::beside::declines(&alone));
        let bound = |k: &Kernel, curve: &BSplineCurve, within: [f64; 2]| {
            let cut = Cell::new(0);
            STACK_AHEAD_TAKEN.with(|t| t.set(0));
            let g = bisected_face_gap_bound(k, &b, *f, curve, *range, 1e-8, within, &cut).unwrap();
            (
                (g.map(f64::to_bits), cut.get()),
                STACK_AHEAD_TAKEN.with(Cell::get),
            )
        };
        let mut most = 0;
        for (i, curve) in [circle, &off].into_iter().enumerate() {
            for within in [[1e-5, f64::INFINITY], [1e-5, 1e-5]] {
                let (one_by_one, taken) = bound(&alone, curve, within);
                assert_eq!(taken, 0);
                // (again while another test's call holds the kept pool, which leaves the
                // pieces one by one)
                for _ in 0..100 {
                    let (worked_ahead, taken) = bound(&k, curve, within);
                    assert_eq!(worked_ahead, one_by_one, "{within:?}");
                    if taken > 0 || crate::beside::declines(&k) {
                        most = most.max(taken);
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                if i == 0 && within[1].is_infinite() {
                    assert!(one_by_one.1 > 1000, "{} pieces", one_by_one.1);
                }
            }
        }
        assert!(
            crate::beside::declines(&k) || most > 100,
            "{most} pieces worked out ahead"
        );
    }

    /// A circle `2e-5` off its cap's plane is `2e-5` from it everywhere: the plane bound is at
    /// least that, above `enough = 1e-5`, so the bisection decides, exactly as without the
    /// plane bound, and the gap is still caught.
    #[test]
    fn a_circle_off_its_plane_face_is_bisected_as_before() {
        let (k, b, caps) = cap_circles();
        let (f, circle, range) = caps.first().unwrap();
        let cn = NurbsCurve::of(circle).unwrap();
        let lift = 2e-5;
        let off = moved(&cn, lift);
        let surface = b.face(*f).unwrap().surface.clone().unwrap();
        let plane = plane_face_gap_bound(&k, &surface, &NurbsCurve::of(&off).unwrap(), *range)
            .unwrap()
            .unwrap();
        assert!(plane >= lift && plane <= lift * (1.0 + 1e-6), "{plane:e}");
        for within in [[1e-5, f64::INFINITY], [1e-5, 1e-5]] {
            let (g, pieces) =
                curve_face_gap_bound_within_counted(&k, &b, *f, &off, *range, 1e-8, within)
                    .unwrap();
            let cut = Cell::new(0);
            let alone =
                bisected_face_gap_bound(&k, &b, *f, &off, *range, 1e-8, within, &cut).unwrap();
            assert_eq!(g.map(f64::to_bits), alone.map(f64::to_bits));
            assert_eq!(pieces, cut.get());
            assert!(pieces > 0);
            assert!(g.is_some_and(|g| g >= lift), "{g:?}");
        }
    }

    /// A cancelled kernel stops the plane shortcut too: cancellation, never a bound
    /// (a review of #20416).
    #[test]
    fn a_cancelled_kernel_stops_the_plane_shortcut() {
        let (_, b, caps) = cap_circles();
        let (f, circle, range) = caps.first().unwrap();
        let token = crate::kernel::CancelToken::default();
        token.cancel();
        let cancelled = Kernel {
            cancel: Some(token),
            ..Kernel::default()
        };
        let within = [1e-5, f64::INFINITY];
        let stopped =
            curve_face_gap_bound_within_counted(&cancelled, &b, *f, circle, *range, 1e-8, within);
        assert!(
            matches!(&stopped, Err(e) if e.is_cancelled()),
            "{stopped:?}"
        );
    }

    /// A plane whose stored net is moved `1e-6` off its analytic plane (each corner along the
    /// normal): the net is still a plane, so [`plane_gap_bound`] would bound against it, but
    /// the corner probes of [`plane_face_gap_bound`] see the net and the plane disagree and
    /// give no bound; the bisection decides, exactly as without the shortcut.
    #[test]
    fn a_plane_with_its_net_off_the_plane_gets_no_plane_bound() {
        use crate::nurbs::b_spline_curve::p2::ControlPointForm;
        use crate::surface::surface::SurfaceKind;
        let (k, mut b, caps) = cap_circles();
        let (f, circle, range) = caps.first().unwrap();
        let cn = NurbsCurve::of(circle).unwrap();
        let mut surface = b.face(*f).unwrap().surface.clone().unwrap();
        let SurfaceKind::Plane(plane) = surface.kind_mut() else {
            panic!("a cap is a plane");
        };
        let net = plane.base_mut();
        for (i, j) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
            let (p, w) = net
                .control_point(ControlPointForm::NonRational, i, j)
                .unwrap();
            let moved = Point3::new(p.x, p.y, p.z + 1e-6);
            net.set_control_point(ControlPointForm::NonRational, i, j, moved, w)
                .unwrap();
        }
        // the moved net alone still takes the circle as lying in it, 1e-6 off
        let stored = NetSurface::of(&k, &surface, &[]).unwrap().unwrap().net;
        let g = plane_gap_bound(&cn, &stored, *range).unwrap();
        assert!(g >= 0.9e-6, "{g:e}");
        // the face's own surface is probed against the analytic plane at the corners
        assert_eq!(
            plane_face_gap_bound(&k, &surface, &cn, *range).unwrap(),
            None
        );
        b.face_mut(*f).unwrap().surface = Some(surface);
        let within = [1e-5, f64::INFINITY];
        let (g, pieces) =
            curve_face_gap_bound_within_counted(&k, &b, *f, circle, *range, 1e-8, within).unwrap();
        let cut = Cell::new(0);
        let alone =
            bisected_face_gap_bound(&k, &b, *f, circle, *range, 1e-8, within, &cut).unwrap();
        assert_eq!(g.map(f64::to_bits), alone.map(f64::to_bits));
        assert_eq!(pieces, cut.get());
    }

    /// `surface` (a plane) with its stored net moved `dz` along z at each corner.
    fn lifted_plane(surface: &Surface, dz: f64) -> Surface {
        use crate::nurbs::b_spline_curve::p2::ControlPointForm;
        use crate::surface::surface::SurfaceKind;
        let mut surface = surface.clone();
        let SurfaceKind::Plane(plane) = surface.kind_mut() else {
            panic!("a cap is a plane");
        };
        let net = plane.base_mut();
        for (i, j) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
            let (p, w) = net
                .control_point(ControlPointForm::NonRational, i, j)
                .unwrap();
            let moved = Point3::new(p.x, p.y, p.z + dz);
            net.set_control_point(ControlPointForm::NonRational, i, j, moved, w)
                .unwrap();
        }
        surface
    }

    /// #20373 review: a plane whose stored net is `1e-8` off it, within the corner probes'
    /// `1e-9 (1 + |x| + |y| + |z|)` (the net still taken), and a circle moved `1e-8` with it:
    /// the circle lies in the net but `1e-8` off the plane. The plane bound and the structured
    /// trim bound each add the net's distance to the plane ([`net_to_surface_bound`], the
    /// largest at the corners), so both are at least `1e-8`; on the net alone each is a
    /// rounding.
    #[test]
    fn a_plane_net_off_its_plane_within_the_probes_is_counted_in_the_bounds() {
        use crate::surface::surface::SurfaceKind;
        let lift = 1e-8;
        let (k, b, caps) = cap_circles();
        let (f, circle, range) = caps.first().unwrap();
        let cn = NurbsCurve::of(circle).unwrap();
        let off = NurbsCurve::of(&moved(&cn, lift)).unwrap();
        let surface = lifted_plane(b.face(*f).unwrap().surface.as_ref().unwrap(), lift);
        let (u, v) = NetSurface::of(&k, &surface, &[]).unwrap().unwrap().domain();
        let corners = [
            Point2::new(u.lo, v.lo),
            Point2::new(u.hi, v.lo),
            Point2::new(u.lo, v.hi),
            Point2::new(u.hi, v.hi),
        ];
        let net = NetSurface::of(&k, &surface, &corners).unwrap().unwrap().net;
        assert!(plane_gap_bound(&off, &net, *range).unwrap() < 1e-10);
        let to_plane = net_to_surface_bound(&k, &surface, &net).unwrap().unwrap();
        assert!(to_plane >= lift && to_plane <= lift * 1.01, "{to_plane:e}");
        let g = plane_face_gap_bound(&k, &surface, &off, *range)
            .unwrap()
            .unwrap();
        assert!(g >= lift, "{g:e}");
        // the structured trim bound of a cap trim, the circle and the net moved alike
        let (k, trims) = cylinder_trims();
        let mut seen = 0;
        for (s, curve, trim, range) in &trims {
            if !matches!(s.kind(), SurfaceKind::Plane(_)) {
                continue;
            }
            let lifted = lifted_plane(s, lift);
            let crate::curve::curve::CurveKind::Ellipse(el) = curve.kind() else {
                continue;
            };
            let up = Curve::from(moved(&NurbsCurve::of(el.base()).unwrap(), lift));
            let Some(g) = structured_trim_image_gap_bound(&k, &lifted, &up, trim, *range).unwrap()
            else {
                continue;
            };
            assert!(g >= lift, "{g:e}");
            seen += 1;
        }
        assert!(seen >= 2, "{seen} cap trims structured");
    }

    /// #20373 review r4: a plane net's distance to its plane is held exactly at each corner
    /// ([`exact_corner_offset`]) and enclosed within a few ulps of it. The rotated plane of
    /// `topology.brep_local_operation` gen0014 over `[-1234567, 1234567]^2`: its net's corners
    /// are the plane's corners rounded, `1.6e-10` off it at most, where an interval evaluation
    /// of `O + u X + v Y` widens to `2.1e-9` (an ulp of `1.2e6` per step). The bound must be at
    /// least the exact largest corner distance (checked in expansions, [`crate::query::exact`])
    /// and within `1e-9` relative of it.
    #[test]
    fn a_plane_nets_distance_to_its_plane_is_enclosed_tightly() {
        use crate::geom::extent2d::Extent2d;
        use crate::math::{Vec2, Vec3};
        use crate::query::exact::{le, Exact};
        use crate::surface::plane::Plane;
        let k = Kernel::default();
        let a = 1_234_567.0;
        let plane = Plane::new(
            Point3::new(0.0, 2.5000000000000004, 0.055943466315470314),
            Vec3::new(
                -0.07001563037373039,
                0.9697429256825116,
                0.23387276368164822,
            ),
            Vec3::new(-0.9579909515227577, 0.0, -0.28679842538012873),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(-a, -a, a, a),
        );
        let pos = *plane.position();
        let surface = Surface::from(plane);
        let net = NetSurface::of(&k, &surface, &[]).unwrap().unwrap().net;
        let r = net_to_surface_bound(&k, &surface, &net).unwrap().unwrap();
        let (o, x, y) = (pos.origin(), pos.x_axis(), pos.y_axis());
        let mut worst = Exact::of(0.0);
        for (i, u) in [net.u[1], net.u[2]].into_iter().enumerate() {
            for (j, v) in [net.v[1], net.v[2]].into_iter().enumerate() {
                let c = &net.pw[4 * (2 * i + j)..4 * (2 * i + j) + 4];
                assert_eq!(c[3], 1.0);
                let d2 = [
                    (c[0], o.x, x.x, y.x),
                    (c[1], o.y, x.y, y.y),
                    (c[2], o.z, x.z, y.z),
                ]
                .into_iter()
                .fold(Exact::of(0.0), |acc, (p, ok, xk, yk)| {
                    let d = Exact::of(p)
                        .sub(&Exact::of(ok))
                        .sub(&Exact::of(u).scale(xk))
                        .sub(&Exact::of(v).scale(yk));
                    acc.add(&d.square())
                });
                if d2.sub(&worst).sign() == std::cmp::Ordering::Greater {
                    worst = d2;
                }
            }
        }
        assert_ne!(
            worst.sign(),
            std::cmp::Ordering::Equal,
            "the net is off its plane"
        );
        // sound: worst <= r^2; tight: r^2 <= worst (1 + 1e-9)^2
        le(&worst, &Exact::of(r).square());
        le(&Exact::of(r).square(), &worst.scale(1.000_000_002));
        assert!(r < 3e-10, "{r:e}");
    }

    /// #20373 review r4: where the structured bound is above `enough`, the bisection answers,
    /// and it too adds the net's distance to the surface ([`bisection_residual`]). The cap
    /// trims with the plane's net and the circle both lifted `1e-8` (a gap of `1e-8` in z, a
    /// rounding on the net): asked within `5e-9`, the trim bound is at least `1e-8` (it was
    /// `4.7e-9` and `3.2e-9`, the net's alone); so is the face bound, where it is finite.
    #[test]
    fn a_plane_net_off_its_plane_is_counted_in_the_bisections() {
        use crate::surface::surface::SurfaceKind;
        let lift = 1e-8;
        let (k, trims) = cylinder_trims();
        let mut seen = 0;
        for (s, curve, trim, range) in &trims {
            if !matches!(s.kind(), SurfaceKind::Plane(_)) {
                continue;
            }
            let lifted = lifted_plane(s, lift);
            let crate::curve::curve::CurveKind::Ellipse(el) = curve.kind() else {
                continue;
            };
            let up = Curve::from(moved(&NurbsCurve::of(el.base()).unwrap(), lift));
            let structured = structured_trim_image_gap_bound(&k, &lifted, &up, trim, *range)
                .unwrap()
                .unwrap();
            assert!(structured > 5e-9, "{structured:e}");
            let g = trim_image_gap_bound_within(
                &k,
                &lifted,
                &up,
                trim,
                *range,
                1e-12,
                [5e-9, f64::INFINITY],
                None,
            )
            .unwrap()
            .unwrap();
            assert!(g >= lift, "{g:e}");
            seen += 1;
        }
        assert!(seen >= 2, "{seen} cap trims bisected");
        let (k, mut b, caps) = cap_circles();
        let (f, circle, range) = caps.first().unwrap();
        let lifted = lifted_plane(b.face(*f).unwrap().surface.as_ref().unwrap(), lift);
        b.face_mut(*f).unwrap().surface = Some(lifted);
        let up = moved(&NurbsCurve::of(circle).unwrap(), lift);
        let g = curve_face_gap_bound_within(&k, &b, *f, &up, *range, 1e-12, [5e-9, f64::INFINITY])
            .unwrap();
        assert!(g.is_none_or(|g| g >= lift), "{g:?}");
    }

    /// The plane bound holds only for positive weights and control points whose projections
    /// lie in the net's box; otherwise it gives none and the bisection decides.
    #[test]
    fn the_plane_bound_needs_positive_weights_and_projections_inside_the_box() {
        let (k, b, caps) = cap_circles();
        let (f, circle, range) = caps.first().unwrap();
        let surface = b.face(*f).unwrap().surface.clone().unwrap();
        let net = NetSurface::of(&k, &surface, &[]).unwrap().unwrap().net;
        let cn = NurbsCurve::of(circle).unwrap();
        let g = plane_gap_bound(&cn, &net, *range).unwrap();
        assert!(g <= 1e-9, "{g:e}");
        for w in [0.0, -1.0, f64::NAN] {
            let mut bad = cn.clone();
            bad.pw[7] = w;
            assert_eq!(plane_gap_bound(&bad, &net, *range), None, "weight {w}");
        }
        // a circle in the plane, its control polygon reaching past the net's box
        let (u, v) = NetSurface::of(&k, &surface, &[]).unwrap().unwrap().domain();
        let reach = 4.0 * (u.hi - u.lo).max(v.hi - v.lo);
        let mut wide = cn.clone();
        for q in wide.pw.chunks_exact_mut(4) {
            q[0] *= reach;
            q[1] *= reach;
        }
        assert_eq!(plane_gap_bound(&wide, &net, *range), None);
        // an empty or reversed range bounds nothing
        assert_eq!(plane_gap_bound(&cn, &net, [range[0], range[0]]), None);
        assert_eq!(plane_gap_bound(&cn, &net, [range[1], range[0]]), None);
    }

    /// A face's surface, its edge's curve, the edge use's trim and the edge's interval.
    type EdgeTrim = (Surface, Curve, Curve, [f64; 2]);

    /// The UV trims of a cylinder of radius 12.5 (a round tube's profile, #20373): each held
    /// trim with its surface, its edge's curve and the edge's interval.
    fn cylinder_trims() -> (Kernel, Vec<EdgeTrim>) {
        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_cylinder(&mut k, Point3::ZERO, 12.5, 50.0)
            .unwrap();
        let mut out = Vec::new();
        for e in crate::query::api_queries::get_edges(&b).unwrap() {
            let rec = b.edge(e).unwrap();
            let Some(curve) = rec.curve.as_ref() else {
                continue;
            };
            for &eu in &rec.edgeuses {
                let Some(trim) = b.edgeuse(eu).unwrap().uv_trim_curve.as_ref() else {
                    continue;
                };
                let f = crate::topology::edgeuse::p1::face(&b, eu).unwrap().unwrap();
                let s = b.face(f).unwrap().surface.as_ref().unwrap();
                let ivl = rec.interval;
                out.push((
                    s.clone_for_evaluation().unwrap(),
                    curve.clone(),
                    trim.clone(),
                    [ivl.min(), ivl.max()],
                ));
            }
        }
        (k, out)
    }

    /// The net and the curve and trim data [`trim_image_gap_bound_within`] bounds a trim on.
    fn trim_data(
        k: &Kernel,
        s: &Surface,
        curve: &Curve,
        trim: &Curve,
        range: [f64; 2],
    ) -> (NurbsCurve, NurbsCurve, Nurbs) {
        let (cn, _) = exact_curve_data(curve, false).unwrap().unwrap();
        let (wn, _) = exact_curve_data(trim, true).unwrap().unwrap();
        let probes: Vec<Point2> = (0..TRIM_PROBES)
            .map(|i| {
                let t = range[0] + (range[1] - range[0]) * (i as f64) / ((TRIM_PROBES - 1) as f64);
                let p = trim.evaluate_point(k, t).unwrap();
                Point2::new(p.x, p.y)
            })
            .collect();
        let net = NetSurface::of(k, s, &probes).unwrap().unwrap();
        (cn, wn, net.net)
    }

    /// The image of a pair under a mirror is measured only over a proper range: an edge whose
    /// interval is empty, inside out or not a number is not compared, and does not panic.
    #[test]
    fn a_moved_pair_with_a_bad_range_is_not_compared() {
        let (k, trims) = cylinder_trims();
        let (s, curve, trim, range) = &trims[0];
        let same = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let room =
            |range| moved_pair_image_room(&k, (s, curve), (s, curve), trim, range, same).unwrap();
        assert!(room(*range).is_some_and(|room| room < 1e-9));
        for bad in [
            [range[1], range[0]],
            [range[0], range[0]],
            [f64::NAN, range[1]],
            [range[0], f64::INFINITY],
        ] {
            assert!(room(bad).is_none(), "{bad:?}");
        }
    }

    /// #20373: a circle's trims in the UV of its plane caps, with the edge's knots and
    /// weights, and on its cylinder's side, the iso line along the whole side, are bounded by
    /// their control points at once: the bound is the structured one, far below the `1e-5`
    /// the bisection cut each of them for (about 1000 pieces, 17 ms a cap trim and 26 ms a
    /// side trim in a release build, the answer just under `1e-5`).
    #[test]
    fn a_circles_trims_on_its_caps_and_side_are_bounded_without_cutting_them() {
        use crate::surface::surface::SurfaceKind;
        let (k, trims) = cylinder_trims();
        let (mut planes, mut sides) = (0, 0);
        for (s, curve, trim, range) in &trims {
            let (cn, wn, net) = trim_data(&k, s, curve, trim, *range);
            let Some(g) = structured_trim_gap_bound(&cn, &wn, &net, *range) else {
                continue;
            };
            // (the seam's line, along `v` at the side's ends: the composed case bounds its
            // trims too (#22930), their boxes on the seam itself, clear of the circles' seam
            // tear `assert_trim_answered` looks for)
            if matches!(curve.kind(), crate::curve::curve::CurveKind::Line(_)) {
                assert!(
                    matches!(s.kind(), SurfaceKind::Cone(_)) && g <= 1e-9,
                    "{g:e}"
                );
                continue;
            }
            match s.kind() {
                SurfaceKind::Plane(_) => planes += 1,
                SurfaceKind::Cone(_) => sides += 1,
                _ => panic!("a structured trim off a plane or the side"),
            }
            assert_trim_answered(&k, s, curve, trim, *range, g);
        }
        assert!(
            planes >= 2 && sides >= 2,
            "{planes} cap and {sides} side trims structured"
        );
    }

    /// The cap on a structured trim's answer on `s`: `1e-9` off a cone, and on the full-turn
    /// cylinders of radius 12.5 these tests build `1e-9` plus the seam snap's reach
    /// (#20643): `Ellipse::step_inversion` snaps a polar point within `τ = 1e-7` of the
    /// domain's end onto the seam, so the surface is up to `asin(τ / rx) r ≤ (π/3) τ r / rx`
    /// (the map's norm `1` for an orthonormal frame and a round circle; `r = rx = 12.5` here:
    /// 1.05e-7) off its net there (measured 4.5e-8 at 5e-8 before the end, 9e-8 at 1e-7:
    /// `a_full_turn_cones_seam_snap_is_inside_the_bound`), and the bound counts it; 1% over
    /// for the bound's frame factor and margins. Still far below the `1e-5` the bisection was
    /// asked for.
    fn trim_cap(s: &Surface) -> f64 {
        use crate::surface::surface::SurfaceKind;
        match s.kind() {
            SurfaceKind::Cone(_) => 1e-9 + std::f64::consts::FRAC_PI_3 * 1e-7 * 1.01,
            _ => 1e-9,
        }
    }

    /// That [`trim_image_gap_bound_within`] answers `[1e-5, ∞)` with the structured bound `g`
    /// (an edge curve's slack 0 and the net's distance to the surface added, rounded up:
    /// [`structured_trim_image_gap_bound`]) for a trim the bisection bounds at `g` or above.
    fn assert_trim_answered(
        k: &Kernel,
        s: &Surface,
        curve: &Curve,
        trim: &Curve,
        range: [f64; 2],
        g: f64,
    ) {
        assert!((0.0..=1e-9).contains(&g), "{g:e}");
        let within = trim_image_gap_bound_within(
            k,
            s,
            curve,
            trim,
            range,
            1e-8,
            [1e-5, f64::INFINITY],
            None,
        )
        .unwrap();
        let answer = structured_trim_image_gap_bound(k, s, curve, trim, range)
            .unwrap()
            .unwrap();
        assert!(
            answer >= (Ivl::from(g) + Ivl::from(0.0)).hi,
            "{answer:e} against {g:e}"
        );
        assert!(answer <= trim_cap(s), "{answer:e}");
        assert_eq!(within, Some(answer), "the structured bound is the answer");
        let bisected = trim_image_gap_bound_within(
            k,
            s,
            curve,
            trim,
            range,
            1e-8,
            [f64::NEG_INFINITY, f64::INFINITY],
            None,
        )
        .unwrap()
        .unwrap();
        assert!(bisected >= g, "{bisected:e} against {g:e}");
        // (#20643 review: both answers carry the net's own distance to the surface over the
        // trim's UV box, the cone's seam tear on a full-turn cylinder, which every trim here
        // reaches; `0` off a cone; at most the whole net's)
        let net = NetSurface::of(k, s, &[]).unwrap().unwrap();
        let (wn, _) = exact_curve_data(trim, true).unwrap().unwrap();
        let window = nurbs_uv_box(&wn);
        assert!(window.is_some());
        let residual = bisection_residual(k, s, &net, window).unwrap().unwrap();
        let whole = bisection_residual(k, s, &net, None).unwrap().unwrap();
        assert!(
            residual <= whole,
            "{residual:e} over the whole net's {whole:e}"
        );
        if matches!(s.kind(), crate::surface::surface::SurfaceKind::Cone(_))
            && window.is_some_and(|[u, _]| u[1] - u[0] > 1e-6)
        {
            assert!(residual > 1e-8, "the seam tear {residual:e}");
        }
        assert!(
            answer >= residual,
            "{answer:e} under the residual {residual:e}"
        );
        assert!(
            bisected >= residual,
            "{bisected:e} under the residual {residual:e}"
        );
    }

    /// The side of a cylinder of radius 12.5 and its net's row at the top (`v` its domain's
    /// end): the side's surface, its net, and the row as a curve over `[0, 1]` (the net's `u`
    /// knots scaled), as a round tube's extruded circle on its side.
    fn side_row() -> (Kernel, Surface, Nurbs, BSplineCurve) {
        use crate::surface::surface::SurfaceKind;
        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_cylinder(&mut k, Point3::ZERO, 12.5, 50.0)
            .unwrap();
        let s = crate::query::api_queries::get_faces(&b)
            .unwrap()
            .into_iter()
            .map(|f| {
                b.face(f)
                    .unwrap()
                    .surface
                    .as_ref()
                    .unwrap()
                    .clone_for_evaluation()
                    .unwrap()
            })
            .find(|s| matches!(s.kind(), SurfaceKind::Cone(_)))
            .unwrap();
        let net = NetSurface::of(&k, &s, &[]).unwrap().unwrap().net;
        assert!(
            net.q == 1 && net.nv == 2,
            "a cylinder's net is linear along its axis"
        );
        let last = net.u[net.u.len() - 1];
        let knots = net.u.iter().map(|x| x / last).collect();
        let cps = (0..net.nu)
            .map(|i| {
                let q = &net.pw[4 * (2 * i + 1)..4 * (2 * i + 2)];
                CPoint::new(q[0], q[1], q[2], q[3])
            })
            .collect();
        let row = NurbCurve::new(cps, net.p, knots).unwrap();
        (k, s, net, BSplineCurve::from_nurb(row, 3, false))
    }

    /// The largest distance at equal parameters between the curve data `cn` and the image of
    /// the trim data `wn` on `net`, sampled at `n + 1` parameters over `range` (at the
    /// enclosures' middles).
    fn sampled_data_gap(
        cn: &NurbsCurve,
        wn: &NurbsCurve,
        net: &Nurbs,
        [lo, hi]: [f64; 2],
        n: usize,
    ) -> f64 {
        let s = NetSurface {
            net: net.clone(),
            ends: EndContinuation::default(),
            offset: None,
            far_from_origin: is_far_from_origin(net),
            memo: Box::default(),
            def: None,
        };
        let mid = |v: V3<Ivl>| crate::math::Vec3::new(v.x.mid(), v.y.mid(), v.z.mid());
        let mut worst = 0.0_f64;
        for i in 0..=n {
            let t = lo + (hi - lo) * (i as f64) / (n as f64);
            let c = mid(curve_derivs_over(cn, Ivl::from(t), 0, None).unwrap()[0]);
            let w = mid(curve_derivs_over(wn, Ivl::from(t), 0, None).unwrap()[0]);
            let p = s.point(Point2::new(w.x, w.y)).unwrap();
            worst = worst.max(c.distance(p));
        }
        worst
    }

    /// #22930: a trim that is its curve taken back through the net (here a polyline in the
    /// UV of a cylinder's side through the side's knots, at the breakpoints of the row it
    /// runs along, under that row) is bounded at once by the net's patches composed with its
    /// segments, far under `1e-5`, as the third case of the structured bound. Its points a few
    /// roundings past the knots cost only their move into the patch; a curve moved off the
    /// side, or a trim moved along it, still shows its gap; and every bound is at least the
    /// gap sampled at equal parameters.
    #[test]
    fn a_trim_that_is_its_curve_taken_back_through_the_net_is_bounded_by_the_composition() {
        let (k, _, net, row) = side_row();
        let v1 = net.v[net.v.len() - 1];
        let row = Curve::from(row);
        let (cn, _) = exact_curve_data(&row, false).unwrap().unwrap();
        let breaks = distinct_knots(&cn.u);
        let us = distinct_knots(&net.u);
        assert_eq!(breaks.len(), us.len(), "a row's spans are the side's");
        let polyline = |us: &[f64]| {
            let mut u = vec![breaks[0]];
            u.extend_from_slice(&breaks);
            u.push(breaks[breaks.len() - 1]);
            NurbsCurve {
                p: 1,
                n: us.len(),
                u,
                pw: us.iter().flat_map(|&x| [x, v1, 0.0, 1.0]).collect(),
            }
        };
        let range = [0.0, 1.0];
        let composed = |c: &NurbsCurve, w: &NurbsCurve| {
            composed_trim_gap_bound(&k, c, w, &net, range).unwrap()
        };
        let wn = polyline(&us);
        let g = composed(&cn, &wn).unwrap();
        assert!(g <= 1e-9, "{g:e}");
        assert!(g >= sampled_data_gap(&cn, &wn, &net, range, 1000));
        assert_eq!(structured_trim_gap_bound(&cn, &wn, &net, range), Some(g));
        assert_eq!(
            structured_trim_gap_bound_as(&k, &cn, &wn, &net, range, true).unwrap(),
            Some(g)
        );
        // (a cancelled kernel stops it: cancellation, not a trim it cannot bound)
        let token = crate::kernel::CancelToken::default();
        token.cancel();
        let cancelled = Kernel {
            cancel: Some(token),
            ..Kernel::default()
        };
        let stopped = composed_trim_gap_bound(&cancelled, &cn, &wn, &net, range);
        assert!(
            matches!(&stopped, Err(e) if e.is_cancelled()),
            "{stopped:?}"
        );
        // (the inner points 8 roundings past their knots, either way)
        for sign in [1.0, -1.0] {
            let mut past = us.clone();
            let last = past.len() - 1;
            for x in &mut past[1..last] {
                *x += sign * 8.0 * f64::EPSILON * x.abs();
            }
            let h = composed(&cn, &polyline(&past)).unwrap();
            assert!(h <= 1e-9, "{h:e}");
        }
        // (#24801: its end points 8 roundings past the net's ends, as a boolean's trim on a
        // bore's cylinder passes its net's first knot by an ulp: moved into the end spans, at
        // least the gap, and a curve 1e-3 off the side still shows its gap)
        let last = us.len() - 1;
        let mut out = us.clone();
        out[0] -= 8.0 * f64::EPSILON * (us[1] - us[0]).max(us[0].abs());
        out[last] += 8.0 * f64::EPSILON * (us[last] - us[last - 1]).max(us[last].abs());
        assert!(out[0] < us[0] && out[last] > us[last]);
        let ends = polyline(&out);
        let h = composed(&cn, &ends).unwrap();
        assert!(h <= 1e-9, "{h:e}");
        assert!(h >= sampled_data_gap(&cn, &ends, &net, range, 1000));
        assert_eq!(structured_trim_gap_bound(&cn, &ends, &net, range), Some(h));
        let same = structured_trim_gap_bound_as(&k, &cn, &ends, &net, range, true).unwrap();
        assert!(same.is_some_and(|b| b <= 1e-9), "{same:?}");
        let off = moved(&cn, 1e-3);
        let (mn, _) = exact_curve_data(&Curve::from(off), false).unwrap().unwrap();
        let h = composed(&mn, &ends).unwrap();
        let seen = sampled_data_gap(&mn, &ends, &net, range, 1000);
        assert!(seen > 1e-5 && h >= seen, "{h:e} against {seen:e}");
        // (no pass-over: the curve 1e-3 off the side, a trim point 1e-3 of a span along it)
        let off = moved(&cn, 1e-3);
        let (mn, _) = exact_curve_data(&Curve::from(off), false).unwrap().unwrap();
        let mut along = us.clone();
        along[2] += 1e-3 * (us[2] - us[1]);
        for (c, w) in [(&mn, &wn), (&cn, &polyline(&along))] {
            let h = composed(c, w).unwrap();
            let seen = sampled_data_gap(c, w, &net, range, 1000);
            assert!(seen > 1e-5 && h >= seen, "{h:e} against {seen:e}");
        }
        // (#24801: a trim on other breakpoints, its points the same, runs along the side at
        // other speeds: bounded on the union of the breakpoints, at least its gap)
        let mut other = wn.clone();
        other.u = vec![0.0, 0.0, 0.3, 0.5, 0.75, 1.0, 1.0];
        let h = composed(&cn, &other).unwrap();
        let seen = sampled_data_gap(&cn, &other, &net, range, 1000);
        assert!(seen > 1e-5 && h >= seen, "{h:e} against {seen:e}");
        // (other structures are left to the other cases or the bisection: a weight that is
        // not positive, a trim past the net's end)
        let mut weightless = wn.clone();
        weightless.pw[7] = 0.0;
        assert_eq!(composed(&cn, &weightless), None);
        let mut beyond = us.clone();
        let end = beyond.len() - 1;
        beyond[end] += 1e-3;
        assert_eq!(composed(&cn, &polyline(&beyond)), None);
    }

    /// #22930 (review of #23045): a trim whose hull passes its patch's neighbours would be
    /// moved through spans whose speed the bound does not take, so it is not bounded that way.
    /// On a degree 1 net in the plane `x = 0`, `u` knots `0, 1, 2, 3, 10`, `z` rising by 100
    /// over `[0, 1]` and flat after, a trim from `u = 0.25` to `9.75` would be moved into
    /// `[3, 10]`, some 2.75, at the flat spans' speed (a bound near 5.5), where the curve on
    /// the flat part lies 75 from the trim's first point. Cut at the knots it crosses, each
    /// piece in one patch, it is bounded, at least the gap; with no cuts left (a trim crossing
    /// more knots than [`COMPOSED_MAX_CUTS`] allows) it is not. A hull within the neighbours
    /// is bounded, at least the gap.
    #[test]
    fn a_composed_trim_past_its_patchs_neighbours_is_cut_at_the_knots_or_not_bounded() {
        let k = Kernel::default();
        let net = |z: [f64; 5]| {
            let mut pw = Vec::new();
            for z in z {
                for v in [0.0, 1.0] {
                    pw.extend_from_slice(&[0.0, v, z, 1.0]);
                }
            }
            Nurbs {
                p: 1,
                q: 1,
                nu: 5,
                nv: 2,
                u: vec![0.0, 0.0, 1.0, 2.0, 3.0, 10.0, 10.0],
                v: vec![0.0, 0.0, 1.0, 1.0],
                pw,
            }
        };
        let range = [0.0, 1.0];
        let on_flat = segment([[0.0, 0.5, 100.0, 1.0], [0.0, 0.5, 100.0, 1.0]]);
        let rising = net([0.0, 100.0, 100.0, 100.0, 100.0]);
        let far = segment([[0.25, 0.5, 0.0, 1.0], [9.75, 0.5, 0.0, 1.0]]);
        let seen = sampled_data_gap(&on_flat, &far, &rising, range, 1000);
        assert!(seen >= 75.0 - 1e-9, "{seen:e}");
        let g = composed_trim_gap_bound(&k, &on_flat, &far, &rising, range)
            .unwrap()
            .unwrap();
        assert!(g >= seen, "{g:e} under the gap {seen:e}");
        let knots = [distinct_knots(&rising.u), distinct_knots(&rising.v)];
        let ivl = |h: [f64; 4]| h.map(Ivl::from);
        let cw = [ivl([0.0, 0.5, 100.0, 1.0]), ivl([0.0, 0.5, 100.0, 1.0])];
        let tw = vec![
            [Ivl::from(0.25), Ivl::from(0.5), Ivl::from(1.0)],
            [Ivl::from(9.75), Ivl::from(0.5), Ivl::from(1.0)],
        ];
        let reference = [0.0, 0.5, 100.0].map(Ivl::from);
        let mut none = 0;
        let unbounded = composed_piece_bound(
            &cw,
            tw,
            &rising,
            &knots,
            reference,
            &mut none,
            None,
            &mut 0.0,
            net_past_end_slack,
        );
        assert_eq!(
            unbounded, None,
            "a bound {unbounded:?} under the gap {seen:e}"
        );
        // (from `u = 2.5`, in `[3, 10]`'s neighbour, on a net rising over `[2, 3]`: moved
        // through that span, whose speed is taken)
        let late = net([0.0, 0.0, 0.0, 100.0, 100.0]);
        let near = segment([[2.5, 0.5, 0.0, 1.0], [9.75, 0.5, 0.0, 1.0]]);
        let seen = sampled_data_gap(&on_flat, &near, &late, range, 1000);
        assert!(seen >= 50.0 - 1e-9, "{seen:e}");
        let g = composed_trim_gap_bound(&k, &on_flat, &near, &late, range)
            .unwrap()
            .unwrap();
        assert!(g >= seen, "{g:e} under the gap {seen:e}");
    }

    /// #24801: a trim piece's hull a rounding past its net's first or last knot (at most
    /// [`COMPOSED_CUT_PAST`] of the end span) is moved into the end span by at least its
    /// overshoot, at either end, wholly past or past both ends of a single span, and refused
    /// further past; ends exactly on knots far from the origin stay inside. Past the end, the
    /// end span's polynomial run on is counted ([`past_end_slack`]): on a rational quadratic
    /// net whose end weight is 1e-10, the point run on 4.95e-11 below `u = 0` lies some 99 from
    /// the surface's end, and the composed bound is not under that.
    #[test]
    fn a_composed_trim_a_rounding_past_its_nets_ends_is_moved_into_the_end_span() {
        let knots = [0.0, 1.0, 2.0];
        let pt = |u: f64| [Ivl::from(u), Ivl::from(0.5), Ivl::from(1.0)];
        let d = 8.0 * f64::EPSILON;
        let fit = |pts: &[f64], k: &[f64]| {
            let mut tw: Vec<[Ivl; 3]> = pts.iter().map(|&u| pt(u)).collect();
            fit_in_span(&mut tw, 0, k).map(|got| (got, tw))
        };
        let inside = |tw: &[[Ivl; 3]], a: f64, b: f64| {
            tw.iter().all(|t| {
                let x = coordinate(t[0], t[2]);
                a <= x.lo && x.hi <= b
            })
        };
        let ((a, reach, shift), tw) = fit(&[-d, 0.5], &knots).unwrap();
        assert_eq!((a, reach), (0, [0, 0]));
        assert!(shift >= d && inside(&tw, 0.0, 1.0), "{shift:e}");
        let ((a, reach, shift), tw) = fit(&[1.5, 2.0 + 2.0 * d], &knots).unwrap();
        assert_eq!((a, reach), (1, [1, 1]));
        assert!(shift >= 2.0 * d && inside(&tw, 1.0, 2.0), "{shift:e}");
        // (wholly past, at either end)
        let ((a, _, shift), _) = fit(&[-2.0 * d, -d], &knots).unwrap();
        assert!(a == 0 && shift >= 2.0 * d, "{shift:e}");
        let ((a, _, shift), _) = fit(&[2.0 + 2.0 * d, 2.0 + 4.0 * d], &knots).unwrap();
        assert!(a == 1 && shift >= 4.0 * d, "{shift:e}");
        // (the share, at either end)
        for (past, kept) in [(1e-11, true), (1e-9, false), (1e-3, false)] {
            assert_eq!(fit(&[-past, 0.5], &knots).is_some(), kept, "{past:e}");
            assert_eq!(fit(&[1.5, 2.0 + past], &knots).is_some(), kept, "{past:e}");
        }
        // (one span, past both ends)
        let ((a, reach, shift), tw) = fit(&[-d, 1.0 + d], &[0.0, 1.0]).unwrap();
        assert_eq!((a, reach), (0, [0, 0]));
        assert!(shift >= d && inside(&tw, 0.0, 1.0), "{shift:e}");
        // (on the knots exactly, far from the origin: inside, not moved)
        let far = [1.0e6, 1.0e6 + 1.0e-3];
        assert_eq!(fit(&far, &far).map(|(got, _)| got), Some((0, [0, 0], 0.0)));

        // a degree 2 by 1 net on [0, 1]^2, `x` of its rows 0, 1, 1, weights 1e-10, 1, 1
        let k = Kernel::default();
        let w = [1.0e-10, 1.0, 1.0];
        let x = [0.0, 1.0, 1.0];
        let mut pw = Vec::new();
        for (&xi, &wi) in x.iter().zip(&w) {
            for v in [0.0, 1.0] {
                pw.extend_from_slice(&[xi * wi, v * wi, 0.0, wi]);
            }
        }
        let net = Nurbs {
            p: 2,
            q: 1,
            nu: 3,
            nv: 2,
            u: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            v: vec![0.0, 0.0, 1.0, 1.0],
            pw,
        };
        let (u0, u1) = (-4.95e-11, 5.0e-11);
        let trim = segment([[u0, 0.5, 0.0, 1.0], [u1, 0.5, 0.0, 1.0]]);
        let curve = segment([[0.0, 0.5, 0.0, 1.0], [0.0, 0.5, 0.0, 1.0]]);
        // (the end span's polynomial at `u0`, run on: `x = Σ w_i x_i B_i / Σ w_i B_i`)
        let b = [(1.0 - u0) * (1.0 - u0), 2.0 * u0 * (1.0 - u0), u0 * u0];
        let num: f64 = b
            .iter()
            .zip(&w)
            .zip(&x)
            .map(|((bi, wi), xi)| wi * xi * bi)
            .sum();
        let den: f64 = b.iter().zip(&w).map(|(bi, wi)| wi * bi).sum();
        let run_on = (num / den).abs();
        assert!(run_on > 90.0, "{run_on:e}");
        let g = composed_trim_gap_bound(&k, &curve, &trim, &net, [0.0, 1.0]).unwrap();
        assert!(g.is_none_or(|g| g >= run_on), "{g:?} under {run_on:e}");
    }

    /// A trim segment across knots of its net is cut where it crosses them, and the curve's
    /// segment at the same parameter, so each piece is composed with the one patch it lies
    /// in. On a degree 1 net in the plane `x = 0` (`S(u, v) = (0, v, u)`, `u` knots `0, 1, 2,
    /// 3, 10`), a trim from `u = 0.25` to `2.75` under the segment of its own image is bounded
    /// under `1e-9` (the parts' move into their patches, a few roundings each), where scaling
    /// it into `[1, 2]` would add the net's speed times a move of about 0.75; moved `1e-3` off
    /// the plane, the bound is the move. A rational
    /// segment is cut as a polynomial one ([`split_bezier`]: its homogeneous points), and the
    /// parts' points enclose the exact ones.
    #[test]
    fn a_composed_trim_across_knots_is_cut_where_it_crosses_them() {
        let k = Kernel::default();
        let mut pw = Vec::new();
        for z in [0.0, 1.0, 2.0, 3.0, 10.0] {
            for v in [0.0, 1.0] {
                pw.extend_from_slice(&[0.0, v, z, 1.0]);
            }
        }
        let net = Nurbs {
            p: 1,
            q: 1,
            nu: 5,
            nv: 2,
            u: vec![0.0, 0.0, 1.0, 2.0, 3.0, 10.0, 10.0],
            v: vec![0.0, 0.0, 1.0, 1.0],
            pw,
        };
        let range = [0.0, 1.0];
        let trim = segment([[0.25, 0.5, 0.0, 1.0], [2.75, 0.5, 0.0, 1.0]]);
        for (x, low, high) in [(0.0, 0.0, 1e-9), (1e-3, 1e-3, 1e-3 + 1e-9)] {
            let curve = segment([[x, 0.5, 0.25, 1.0], [x, 0.5, 2.75, 1.0]]);
            let g = composed_trim_gap_bound(&k, &curve, &trim, &net, range)
                .unwrap()
                .unwrap();
            let seen = sampled_data_gap(&curve, &trim, &net, range, 1000);
            assert!(g >= seen && g >= low && g <= high, "{g:e} against {seen:e}");
        }
        // (a rational quadratic quarter circle cut at 0.3: each part's points enclose the
        // exact ones, and the parts meet at the circle's point there)
        let h = std::f64::consts::FRAC_1_SQRT_2;
        let quarter = [
            [1.0, 0.0, 0.0, 1.0].map(Ivl::from),
            [h, h, 0.0, h].map(Ivl::from),
            [0.0, 1.0, 0.0, 1.0].map(Ivl::from),
        ];
        let (left, right) = split_bezier(&quarter, 0.3);
        assert_eq!((left.len(), right.len()), (3, 3));
        let point = |p: [Ivl; 4]| (p[0] / p[3], p[1] / p[3]);
        let (x, y) = point(left[2]);
        let (x2, y2) = point(right[0]);
        assert!(x.lo <= x2.hi && x2.lo <= x.hi && y.lo <= y2.hi && y2.lo <= y.hi);
        let radius = (x * x + y * y).sqrt();
        assert!(radius.lo <= 1.0 && 1.0 <= radius.hi && radius.hi - radius.lo < 1e-14);
        // (the parts keep the ends: the first point, then the last, as they were)
        assert_eq!(left[0], quarter[0]);
        assert_eq!(right[2], quarter[2]);
    }

    /// #41474: a coil's flat side is a net of quarter arcs that ends in a very short span, its
    /// knots 78, 79, 80 and a hair past 80, and the edge along its rim has the same knots under
    /// one straight trim. A point at a knot is enclosed to a rounding of 80 there, more than the
    /// share of the short span the bound kept clear at its ends, so the last piece was shown in
    /// no patch and each such edge was bisected. It is bounded under `1e-9` however short the
    /// span is; and a rim moved `1e-3` up still shows its gap. The kernel's surfaces hold no two
    /// knots nearer than about 1.2e-8 (`fixup_knot_vector`): there the net's knot stands before the
    /// curve's, and the piece between them is bounded from its own first point.
    #[test]
    fn a_composed_trim_over_a_net_that_ends_in_a_very_short_span_is_bounded() {
        let k = Kernel::default();
        let quarter = std::f64::consts::FRAC_PI_2;
        for short in [1e-1, 1e-3, 1e-6, 1e-8, 1e-10] {
            let ends = [78.0, 79.0, 80.0, 80.0 + short];
            // (the rows of the arcs' points at radii 5 and 5.6, each arc's height rising evenly)
            let row = |radius: f64, up: f64| {
                let point = |t: f64, w: f64| {
                    let (a, r) = (t * quarter, radius / w);
                    let (x, y) = (r * det::cos(a), r * det::sin(a));
                    [x * w, y * w, (0.225 * t + up) * w, w]
                };
                let mut out = vec![point(ends[0], 1.0)];
                for e in ends.windows(2) {
                    let w = det::cos(0.5 * (e[1] - e[0]) * quarter);
                    out.extend([point(0.5 * (e[0] + e[1]), w), point(e[1], 1.0)]);
                }
                out
            };
            let mut u = vec![ends[0]];
            u.extend(ends.iter().flat_map(|&e| [e, e]));
            u.push(ends[3]);
            let (inner, outer) = (row(5.0, 0.0), row(5.6, 0.0));
            let apart = short.max(1.212e-8);
            let net = Nurbs {
                p: 2,
                q: 1,
                nu: inner.len(),
                nv: 2,
                u: u.iter()
                    .map(|&x| if x == ends[2] { ends[3] - apart } else { x })
                    .collect(),
                v: vec![0.0, 0.0, 1.0, 1.0],
                pw: inner
                    .iter()
                    .zip(&outer)
                    .flat_map(|(a, b)| [*a, *b])
                    .flatten()
                    .collect(),
            };
            let rim = |up: f64| NurbsCurve {
                p: 2,
                n: inner.len(),
                u: u.clone(),
                pw: row(5.0, up).concat(),
            };
            let range = [ends[0], ends[3]];
            let trim = NurbsCurve {
                p: 1,
                n: 2,
                u: vec![range[0], range[0], range[1], range[1]],
                pw: vec![range[0], 0.0, 0.0, 1.0, range[1], 0.0, 0.0, 1.0],
            };
            let refine = Refine {
                target: 5e-6,
                floor: 1e-7,
                pieces: NEAR_RATIO_PIECES,
            };
            let bound = |c: &NurbsCurve| {
                composed_trim_gap_bound_with(&k, c, &trim, &net, range, Some(refine))
                    .unwrap()
                    .map(|g| g.bound)
            };
            let on = bound(&rim(0.0)).unwrap_or_else(|| panic!("{short:e}: not bounded"));
            let limit = if short < apart { 2e-7 } else { 1e-9 };
            assert!(on <= limit, "{short:e}: {on:e}");
            assert!(on >= sampled_data_gap(&rim(0.0), &trim, &net, range, 1000));
            let off = bound(&rim(1e-3)).unwrap_or_else(|| panic!("{short:e}: not bounded"));
            assert!((1e-3 - 1e-12..=1.1e-3).contains(&off), "{short:e}: {off:e}");
        }
    }

    /// #41474: the kernel makes knots within its scaled zero one, so a net that ends 1e-10 past a
    /// knot of 160 holds that knot five times, and two rows of points on no span. Its edges run
    /// 1e-10 past its end. The bound leaves those rows out, adding how far they stand from the
    /// last one kept, and takes the edge's run past the end as a rounding.
    #[test]
    fn a_composed_trim_over_a_net_whose_last_knots_were_made_one_is_bounded() {
        use crate::surface::surface::composed_trim_gap::without_empty_rows;

        let k = Kernel::default();
        let end = 160.0 + 1e-10;
        let line = |t: f64| [0.0, 0.0, t, 1.0];
        let across = |t: f64| [0.0, 1.0, t, 1.0];
        let rows = [159.0, 159.5, 160.0, 0.5 * (160.0 + end), end];
        let net = Nurbs {
            p: 2,
            q: 1,
            nu: 5,
            nv: 2,
            u: vec![159.0, 159.0, 159.0, 160.0, 160.0, 160.0, 160.0, 160.0],
            v: vec![0.0, 0.0, 1.0, 1.0],
            pw: rows
                .iter()
                .flat_map(|&t| [line(t), across(t)])
                .flatten()
                .collect(),
        };
        let (kept, off) = without_empty_rows(&net).unwrap();
        assert_eq!((kept.nu, kept.nv), (3, 2));
        assert_eq!(kept.u, [159.0, 159.0, 159.0, 160.0, 160.0, 160.0]);
        assert_eq!(kept.pw, net.pw[..24]);
        assert!((0.99e-10..1.01e-10).contains(&off), "{off:e}");
        assert!(without_empty_rows(&kept).is_none());

        let curve = NurbsCurve {
            p: 2,
            n: 5,
            u: vec![159.0, 159.0, 159.0, 160.0, 160.0, end, end, end],
            pw: rows.iter().flat_map(|&t| line(t)).collect(),
        };
        let trim = |to: f64| NurbsCurve {
            p: 1,
            n: 2,
            u: vec![159.0, 159.0, to, to],
            pw: vec![159.0, 0.0, 0.0, 1.0, to, 0.0, 0.0, 1.0],
        };
        let refine = Refine {
            target: 5e-6,
            floor: 1e-7,
            pieces: NEAR_RATIO_PIECES,
        };
        let bound = |to: f64| {
            let range = [159.0, to];
            composed_trim_gap_bound_with(&k, &curve, &trim(to), &net, range, Some(refine))
                .unwrap()
                .map(|g| g.bound)
        };
        for to in [159.5, 160.0, end] {
            let g = bound(to).unwrap_or_else(|| panic!("{to}: not bounded"));
            assert!((off..=1e-8).contains(&g), "{to}: {g:e}");
        }
    }

    /// #24801: a curve and a trim that are Bézier chains on different breakpoints (a
    /// boolean's trim on a bore's cylinder has 110 segments against its edge curve's 39) are
    /// bounded span by span on the union of their breakpoints, not left to the bisection. The
    /// cylinder side's row under a polyline trim with a breakpoint added in each span (`t` and
    /// `u` the middles: the same map) is bounded under `1e-9`, at least the gap; moved `1e-3`
    /// off the side it still shows its gap. On the plane `S(u, v) = (0, v, u)`, a straight
    /// curve with a breakpoint at `0.4` against a trim with breakpoints at `0.25` and `0.7`,
    /// each the same line at the same speed, is bounded under `1e-9`; a trim whose breakpoint
    /// at `0.25` is moved `0.1` along `u` shows that gap. A trim on another parameter range is
    /// left to the bisection.
    #[test]
    fn a_composed_trim_on_other_breakpoints_than_its_curve_is_bounded_on_their_union() {
        let (k, _, net, row) = side_row();
        let v1 = net.v[net.v.len() - 1];
        let (cn, _) = exact_curve_data(&Curve::from(row), false).unwrap().unwrap();
        let breaks = distinct_knots(&cn.u);
        let us = distinct_knots(&net.u);
        // (a degree 1 chain through `pts` (homogeneous) at the breakpoints `at`)
        let chain = |at: &[f64], pts: &[[f64; 4]]| {
            let mut u = vec![at[0]];
            u.extend_from_slice(at);
            u.push(at[at.len() - 1]);
            NurbsCurve {
                p: 1,
                n: pts.len(),
                u,
                pw: pts.concat(),
            }
        };
        let (mut at, mut pts) = (Vec::new(), Vec::new());
        for j in 0..breaks.len() - 1 {
            at.extend([breaks[j], 0.5 * (breaks[j] + breaks[j + 1])]);
            pts.extend([
                [us[j], v1, 0.0, 1.0],
                [0.5 * (us[j] + us[j + 1]), v1, 0.0, 1.0],
            ]);
        }
        at.push(breaks[breaks.len() - 1]);
        pts.push([us[us.len() - 1], v1, 0.0, 1.0]);
        let fine = chain(&at, &pts);
        assert_ne!(distinct_knots(&fine.u), breaks);
        let range = [0.0, 1.0];
        let g = composed_trim_gap_bound(&k, &cn, &fine, &net, range)
            .unwrap()
            .unwrap();
        assert!(g <= 1e-9, "{g:e}");
        assert!(g >= sampled_data_gap(&cn, &fine, &net, range, 1000));
        let (mn, _) = exact_curve_data(&Curve::from(moved(&cn, 1e-3)), false)
            .unwrap()
            .unwrap();
        let h = composed_trim_gap_bound(&k, &mn, &fine, &net, range)
            .unwrap()
            .unwrap();
        let seen = sampled_data_gap(&mn, &fine, &net, range, 1000);
        assert!(seen > 1e-5 && h >= seen, "{h:e} against {seen:e}");

        // the plane `x = 0`, `u` knots `0, 1, 2, 3, 10`, degree 1 both ways
        let mut pw = Vec::new();
        for z in [0.0, 1.0, 2.0, 3.0, 10.0] {
            for v in [0.0, 1.0] {
                pw.extend_from_slice(&[0.0, v, z, 1.0]);
            }
        }
        let plane = Nurbs {
            p: 1,
            q: 1,
            nu: 5,
            nv: 2,
            u: vec![0.0, 0.0, 1.0, 2.0, 3.0, 10.0, 10.0],
            v: vec![0.0, 0.0, 1.0, 1.0],
            pw,
        };
        // (`u = z = 0.25 + 2.5 t` on both)
        let line = |t: f64| 0.25 + 2.5 * t;
        let curve = chain(
            &[0.0, 0.4, 1.0],
            &[0.0, 0.4, 1.0].map(|t| [0.0, 0.5, line(t), 1.0]),
        );
        let trim_at = |t: f64, off: f64| [line(t) + off, 0.5, 0.0, 1.0];
        let ts = [0.0, 0.25, 0.7, 1.0];
        let trim = chain(&ts, &ts.map(|t| trim_at(t, 0.0)));
        let g = composed_trim_gap_bound(&k, &curve, &trim, &plane, range)
            .unwrap()
            .unwrap();
        assert!(g <= 1e-9, "{g:e}");
        assert!(g >= sampled_data_gap(&curve, &trim, &plane, range, 1000));
        let bent = chain(
            &ts,
            &ts.map(|t| trim_at(t, if t == 0.25 { 0.1 } else { 0.0 })),
        );
        let g = composed_trim_gap_bound(&k, &curve, &bent, &plane, range)
            .unwrap()
            .unwrap();
        let seen = sampled_data_gap(&curve, &bent, &plane, range, 1000);
        // (the gap is the offset, 0.1 at `t = 0.25` and falling linearly to 0 at the next
        // breakpoints; each span's differences are linear, so their hull reaches no further)
        assert!(
            seen >= 0.1 - 1e-9 && g >= seen && g <= 0.1 + 1e-9,
            "{g:e} against {seen:e}"
        );
        // (another range: `[0, 0.9]` against the curve's `[0, 1]`)
        let short = chain(&[0.0, 0.9], &[trim_at(0.0, 0.0), trim_at(0.9, 0.0)]);
        let g = composed_trim_gap_bound(&k, &curve, &short, &plane, range).unwrap();
        assert_eq!(g, None);
    }

    #[test]
    fn composed_trim_gap_bound_covers_unequal_domains_over_shared_range() {
        let k = Kernel::default();
        let chain = |ts: &[f64], pts: &[[f64; 4]]| {
            let mut u = vec![ts[0]];
            u.extend_from_slice(ts);
            u.push(ts[ts.len() - 1]);
            let mut pw = Vec::with_capacity(4 * pts.len());
            for p in pts {
                pw.extend_from_slice(p);
            }
            NurbsCurve {
                p: 1,
                n: pts.len(),
                u,
                pw,
            }
        };
        let plane = Nurbs {
            p: 1,
            q: 1,
            nu: 2,
            nv: 2,
            u: vec![0.0, 0.0, 10.0, 10.0],
            v: vec![0.0, 0.0, 10.0, 10.0],
            pw: vec![
                0.0, 0.0, 0.0, 1.0, //
                0.0, 10.0, 0.0, 1.0, //
                0.0, 0.0, 10.0, 1.0, //
                0.0, 10.0, 10.0, 1.0, //
            ],
        };
        // Multi-span chains with unequal outer endpoints crossing interior knots, plus a
        // range `[0.15, 0.85]` strictly inside both spans.
        let z_of = |t: f64| 1.0 + 4.0 * t;
        let curve = chain(
            &[0.0, 0.5, 1.0],
            &[
                [0.0, 1.5, z_of(0.0), 1.0], // 0.5 away from trim's v=1.0 outside range
                [0.0, 1.0, z_of(0.5), 1.0],
                [0.0, 1.0, z_of(1.0), 1.0],
            ],
        );
        let trim_exact = chain(
            &[0.1, 0.4, 0.9],
            &[0.1, 0.4, 0.9].map(|t| [z_of(t), 1.0, 0.0, 1.0]),
        );
        let sub = [0.15, 0.85];
        let g = composed_trim_gap_bound(&k, &curve, &trim_exact, &plane, sub)
            .unwrap()
            .expect("both chains cover [0.15, 0.85]");
        let seen = sampled_data_gap(&curve, &trim_exact, &plane, sub, 500);
        // At t = 0.15 the curve's linear y interpolates 1.5 -> 1.0 across [0, 0.5]:
        // y(0.15) = 1.35, so the gap over [0.15, 0.85] is 0.35 (not 0.5 from t = 0).
        assert!(
            g >= seen && (0.35 - 1e-9..=0.35 + 1e-9).contains(&g),
            "{g:e} against {seen:e}"
        );
        // Reject when either chain fails to cover the requested range.
        assert_eq!(
            composed_trim_gap_bound(&k, &curve, &trim_exact, &plane, [0.05, 0.85]).unwrap(),
            None
        );
        assert_eq!(
            composed_trim_gap_bound(&k, &curve, &trim_exact, &plane, [0.15, 0.95]).unwrap(),
            None
        );

        // Partial rational quadratic quarter-circle arc on [0, 1], with its UV trim clipped
        // to [0, 0.7] and exact endpoints matching on `plane` (z = u, y = v).
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let arc_pts = [
            [0.0, 1.0, 2.0, 1.0],
            [0.0, 2.0 * w, 2.0 * w, w],
            [0.0, 2.0, 1.0, 1.0],
        ];
        let arc = NurbsCurve {
            p: 2,
            n: 3,
            u: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            pw: arc_pts.iter().flatten().copied().collect(),
        };
        let s = 0.7;
        let lerp = |a: [f64; 4], b: [f64; 4]| [0, 1, 2, 3].map(|i| (1.0 - s) * a[i] + s * b[i]);
        let q0 = arc_pts[0];
        let q1 = lerp(arc_pts[0], arc_pts[1]);
        let r1 = lerp(arc_pts[1], arc_pts[2]);
        let q2 = lerp(q1, r1);
        let to_uv = |p: [f64; 4]| [p[2], p[1], 0.0, p[3]];
        let trim_arc = NurbsCurve {
            p: 2,
            n: 3,
            u: vec![0.0, 0.0, 0.0, s, s, s],
            pw: [to_uv(q0), to_uv(q1), to_uv(q2)]
                .iter()
                .flatten()
                .copied()
                .collect(),
        };
        let ga = composed_trim_gap_bound(&k, &arc, &trim_arc, &plane, [0.0, s])
            .unwrap()
            .expect("clipped rational arc should be bounded");
        let seen_a = sampled_data_gap(&arc, &trim_arc, &plane, [0.0, s], 500);
        assert!(ga >= seen_a && ga <= 1e-12, "{ga:e} against {seen_a:e}");
    }

    /// #20373: the extrudes' other side trims run against the side's `u` (from its end to an
    /// ulp from its start), with the circle running the row backwards: still bounded by the
    /// control points at once, and a trim backwards against a curve forwards still shows its
    /// gap (the circle's diameter).
    #[test]
    fn a_circles_backward_iso_trim_on_its_cylinder_is_bounded_without_cutting_it() {
        let (k, s, net, row) = side_row();
        let (u0, u1) = (net.u[0], net.u[net.u.len() - 1]);
        let v1 = net.v[net.v.len() - 1];
        let last = net.u[net.u.len() - 1];
        let knots = net.u.iter().rev().map(|x| 1.0 - x / last).collect();
        let cps = (0..net.nu)
            .rev()
            .map(|i| {
                let q = &net.pw[4 * (2 * i + 1)..4 * (2 * i + 2)];
                CPoint::new(q[0], q[1], q[2], q[3])
            })
            .collect();
        let back = Curve::from(BSplineCurve::from_nurb(
            NurbCurve::new(cps, net.p, knots).unwrap(),
            3,
            false,
        ));
        let trim = iso_trim(u1, u0 + 2.842170943040401e-14, v1);
        let (cn, wn, probed) = trim_data(&k, &s, &back, &trim, [0.0, 1.0]);
        let g = structured_trim_gap_bound(&cn, &wn, &probed, [0.0, 1.0]).unwrap();
        assert_trim_answered(&k, &s, &back, &trim, [0.0, 1.0], g);
        let (fwd, _, _) = trim_data(&k, &s, &Curve::from(row), &trim, [0.0, 1.0]);
        let g = structured_trim_gap_bound(&fwd, &wn, &probed, [0.0, 1.0]).unwrap();
        assert!(g >= 25.0, "{g:e}");
    }

    /// The unit square net in `z = 0`, degree 1 by 1, its knots `[0, 0, 1, 1]` both ways.
    fn unit_plane_net() -> Nurbs {
        let mut pw = Vec::new();
        for (x, y) in [(0.0, 0.0), (0.0, 1.0), (1.0, 0.0), (1.0, 1.0)] {
            pw.extend_from_slice(&[x, y, 0.0, 1.0]);
        }
        Nurbs {
            p: 1,
            q: 1,
            nu: 2,
            nv: 2,
            u: vec![0.0, 0.0, 1.0, 1.0],
            v: vec![0.0, 0.0, 1.0, 1.0],
            pw,
        }
    }

    /// A curve of degree 1 over `[0, 1]` through `points`, `(x, y, z, w)` homogeneous.
    fn segment(points: [[f64; 4]; 2]) -> NurbsCurve {
        NurbsCurve {
            p: 1,
            n: 2,
            u: vec![0.0, 0.0, 1.0, 1.0],
            pw: points.concat(),
        }
    }

    /// #20373 review r4: [`product_enclosure`] takes a product as exact only where its fused
    /// residual cannot round to zero (`|r| >= 2^-969`). `a = 2 - 2^-52`, `w = a 2^-971`:
    /// `r = (2 - 2^-51) 2^-970`, the exact product `r + 2^-1075`, whose fused residual ties
    /// to `0`; the enclosure reaches above `r`. At `2^-500 2^-469 = 2^-969` the product is
    /// exact and taken as it is.
    #[test]
    fn a_product_whose_residual_ties_to_zero_is_enclosed() {
        let a = f64::from_bits(0x3fff_ffff_ffff_ffff);
        let w = f64::from_bits(0x034f_ffff_ffff_ffff);
        let r = a * w;
        assert_eq!(r.to_bits(), 0x035f_ffff_ffff_fffe);
        assert_eq!(a.mul_add(w, -r), 0.0, "the residual ties to zero");
        let (lo, hi) = product_enclosure(a, w);
        assert!(lo <= r && hi > r, "[{lo:e}, {hi:e}] around {r:e}");
        let (a, w) = (f64::from_bits(523 << 52), f64::from_bits(554 << 52));
        let r = a * w;
        assert_eq!(r, 2.0 * f64::MIN_POSITIVE / f64::EPSILON);
        assert_eq!(product_enclosure(a, w), (r, r));
    }

    /// #20373 (an extrude's rectangle sides): a trim whose points lie on its plane net's box
    /// edge is in the box, decided from the stored data, so the plane case bounds it (its
    /// fractions' enclosures round past `[0, 1]`, which refused it before). A side
    /// `(0, 0) -> (0, 1)`, a diagonal `(0, 0) -> (1, 1)` (no iso line: only the plane case
    /// takes it) and the diagonal with weights 2 (the box decided with enclosed products) each
    /// get a bound of a rounding, and a trim an ulp past the box gets none from the plane case.
    #[test]
    fn a_trim_on_its_plane_nets_edge_is_in_the_box() {
        let net = unit_plane_net();
        for (a, b, w) in [
            ([0.0, 0.0], [0.0, 1.0], 1.0),
            ([0.0, 0.0], [1.0, 1.0], 1.0),
            ([0.0, 0.0], [1.0, 1.0], 2.0),
        ] {
            let trim = segment([[a[0] * w, a[1] * w, 0.0, w], [b[0] * w, b[1] * w, 0.0, w]]);
            let curve = trim.clone();
            let plane = bilinear_trim_gap_bound(&curve, &trim, &net, [0.0, 1.0]);
            assert!(
                plane.is_some_and(|g| g <= 64.0 * f64::EPSILON),
                "{a:?} {b:?} {w}: {plane:?}"
            );
            let g = structured_trim_gap_bound(&curve, &trim, &net, [0.0, 1.0]);
            assert_eq!(g, plane);
        }
        let past = segment([[0.0, 0.0, 0.0, 1.0], [1.0, f64::EPSILON + 1.0, 0.0, 1.0]]);
        assert_eq!(
            bilinear_trim_gap_bound(&past, &past, &net, [0.0, 1.0]),
            None
        );
    }

    /// #17740: an edge on part of its circle's NURBS (a STEP turned part's arc: the curve's
    /// knots run past the edge's range), its trim the iso line over that part only, as a line
    /// and as a cubic with simple knots along it. The line, a Bézier chain like the curve,
    /// both covering the range, is taken by [`composed_inputs`] as it is; the cubic, not a
    /// chain of Bézier segments, is turned down, so [`trim_same_parameter_gap_bound_within`]
    /// bisects it near `enough`. [`trim_same_parameter_gap_bound_near`] bounds both through the
    /// composed case at once (the cubic cut into its Bézier segments, [`bezier_segment`]),
    /// at most the structured cap and at least the gap sampled at equal parameters. A cubic
    /// trim that runs past the range on both sides and leaves the iso line (its points `δ`
    /// below it, the first and last `3 δ`: a gap at the range's ends, inside its first and
    /// last spans, larger past them) is bounded the same way at most 5 % over that gap: only
    /// the spans cut to the range give it.
    #[test]
    fn an_edge_on_part_of_its_arc_is_bounded_without_bisecting_it() {
        let (k, s, net, _) = side_row();
        let v1 = net.v[net.v.len() - 1];
        // (the net's row at `v1`, on the net's own `u`, so the curve's parameter is the row's)
        let cps = (0..net.nu)
            .map(|i| {
                let q = &net.pw[4 * (2 * i + 1)..4 * (2 * i + 2)];
                CPoint::new(q[0], q[1], q[2], q[3])
            })
            .collect();
        let row = NurbCurve::new(cps, net.p, net.u.clone()).unwrap();
        let row = Curve::from(BSplineCurve::from_nurb(row, 3, false));
        let (u0, u1) = (net.u[0], net.u[net.u.len() - 1]);
        let range = [u0 + 0.3 * (u1 - u0), u0 + 0.8 * (u1 - u0)];
        let [a, b] = range;
        let line = NurbCurve::new(
            vec![CPoint::new(a, v1, 0.0, 1.0), CPoint::new(b, v1, 0.0, 1.0)],
            1,
            vec![a, a, b, b],
        )
        .unwrap();
        // (a cubic along the same line `u = t`: its points at the knots' Greville abscissae)
        let mut knots = vec![a; 4];
        knots.extend((1..8).map(|i| a + (b - a) * f64::from(i) / 8.0));
        knots.extend([b; 4]);
        let cubic: Vec<CPoint> = (0..knots.len() - 4)
            .map(|i| {
                let g = (knots[i + 1] + knots[i + 2] + knots[i + 3]) / 3.0;
                CPoint::new(g, v1, 0.0, 1.0)
            })
            .collect();
        let cubic = NurbCurve::new(cubic, 3, knots).unwrap();
        for (trim, chain) in [(line, true), (cubic, false)] {
            let trim = Curve::from(BSplineCurve::from_nurb(trim, 2, false));
            let (cn, wn, n) = trim_data(&k, &s, &row, &trim, range);
            assert_eq!(composed_inputs(&cn, &wn, &n, range, false).is_some(), chain);
            let before = k.work_counters.same_parameter_bisections();
            let g =
                trim_same_parameter_gap_bound_near(&k, &s, &row, &trim, range, 1e-8, [1e-5, 0.5])
                    .unwrap()
                    .unwrap();
            assert_eq!(
                k.work_counters.same_parameter_bisections(),
                before,
                "bisected"
            );
            assert!(g <= trim_cap(&s), "{g:e}");
            let sampled = sampled_same_parameter_gap(&k, &s, &row, &trim, range);
            assert!(g >= sampled, "{g:e} under the sampled {sampled:e}");
            let within = trim_same_parameter_gap_bound_within(
                &k,
                &s,
                &row,
                &trim,
                range,
                1e-8,
                [1e-5, 0.5],
                None,
            )
            .unwrap()
            .unwrap();
            assert!(within >= sampled && within <= 1e-5, "{within:e}");
            assert_eq!(
                k.work_counters.same_parameter_bisections() > before,
                !chain,
                "{within:e}"
            );
        }
        // (the cubic off the iso line, its knots past the range: the trim's `u` is still `t`,
        // so the gap is the net's height times the trim's distance below `v1` at `t`)
        let (v0, l) = (net.v[0], 0.1 * (b - a));
        let delta = 1e-4 * (v1 - v0);
        let mut knots = vec![a - l; 4];
        knots.extend((1..8).map(|i| a - l + (b - a + 2.0 * l) * f64::from(i) / 8.0));
        knots.extend([b + l; 4]);
        let n = knots.len() - 4;
        let off: Vec<CPoint> = (0..n)
            .map(|i| {
                let g = (knots[i + 1] + knots[i + 2] + knots[i + 3]) / 3.0;
                let below = if i == 0 || i == n - 1 { 3.0 } else { 1.0 };
                CPoint::new(g, v1 - below * delta, 0.0, 1.0)
            })
            .collect();
        let off = NurbCurve::new(off, 3, knots).unwrap();
        let trim = Curve::from(BSplineCurve::from_nurb(off, 2, false));
        let sampled = sampled_same_parameter_gap(&k, &s, &row, &trim, range);
        assert!(sampled > 0.0);
        let enough = 1.05 * sampled;
        let before = k.work_counters.same_parameter_bisections();
        let g =
            trim_same_parameter_gap_bound_near(&k, &s, &row, &trim, range, 1e-12, [enough, 0.5])
                .unwrap()
                .unwrap();
        assert_eq!(
            k.work_counters.same_parameter_bisections(),
            before,
            "bisected: {g:e} for {sampled:e}"
        );
        assert!(sampled <= g && g <= enough, "{g:e} for {sampled:e}");
    }

    /// A patch of degrees `p` by `q` about 70 by 60 mm, waved by 2 mm, with simple interior
    /// knots both ways (as a STEP file's fitted spline surface has), a cubic trim across it with
    /// simple knots of its own, and a cubic edge curve over the same range near the trim's image,
    /// `lift` off it along `z` more at one control point: each edge point is the surface's at the
    /// trim's Greville parameters.
    fn wavy_patch(lift: f64, [p, q]: [usize; 2]) -> (Kernel, Surface, Curve, Curve, [f64; 2]) {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as NurbSurface;
        let k = Kernel::default();
        let clamped_knots = |lo: f64, inner: &[f64], hi: f64, p: usize| {
            let mut u = vec![lo; p + 1];
            u.extend_from_slice(inner);
            u.extend(vec![hi; p + 1]);
            u
        };
        let greville =
            |u: &[f64], i: usize, p: usize| u[i + 1..=i + p].iter().sum::<f64>() / p as f64;
        let u = clamped_knots(0.0, &[1.0, 2.5, 4.0, 5.0], 7.0, p);
        let v = clamped_knots(0.0, &[2.0, 3.0, 4.5], 6.0, q);
        let net = (0..u.len() - p - 1)
            .map(|i| {
                (0..v.len() - q - 1)
                    .map(|j| {
                        let (x, y) = (10.0 * greville(&u, i, p), 10.0 * greville(&v, j, q));
                        let z = if (i + j) % 2 == 0 { 2.0 } else { -2.0 };
                        CPoint::new(x, y, z, 1.0)
                    })
                    .collect()
            })
            .collect();
        let s = NurbSurface::new(net, p, q, u, v).unwrap();
        let s = Surface::from(BSplineSurface::from_nurb(s, false));
        let range = [0.0, 1.0];
        let inner: Vec<f64> = (1..40).map(|i| f64::from(i) / 40.0).collect();
        let t = clamped_knots(0.0, &inner, 1.0, 3);
        let n = t.len() - 4;
        let uv: Vec<Point2> = (0..n)
            .map(|i| {
                let g = greville(&t, i, 3);
                Point2::new(0.5 + 6.0 * g, 0.75 + 4.5 * g * g)
            })
            .collect();
        let trim = uv.iter().map(|p| CPoint::new(p.x, p.y, 0.0, 1.0)).collect();
        let edge = uv
            .iter()
            .enumerate()
            .map(|(i, &p)| {
                let q = s.evaluate_point(&k, p).unwrap();
                let up = if i == n / 3 { lift } else { 0.0 };
                CPoint::new(q.x, q.y, q.z + up, 1.0)
            })
            .collect();
        let made = |points: Vec<CPoint>, dim| {
            let c = NurbCurve::new(points, 3, t.clone()).unwrap();
            Curve::from(BSplineCurve::from_nurb(c, dim, false))
        };
        let (edge, trim) = (made(edge, 3), made(trim, 2));
        (k, s, edge, trim, range)
    }

    /// #36256: an edge on a spline surface whose net has interior knots, neither a chain of
    /// Bézier patches, is bounded by [`trim_same_parameter_gap_bound_near`] without bisecting
    /// it, for a cutoff above its gap (the bound at most that cutoff) and for one below it (the
    /// bound within `floor` of the gap); never under the gap sampled at equal parameters. On a
    /// patch of degrees 6 by 10 too, where the pair composes to degree 51.
    #[test]
    fn an_edge_on_a_spline_surface_with_interior_knots_is_bounded_without_bisecting_it() {
        for (lift, degrees) in [(0.0, [3, 3]), (0.05, [3, 3]), (0.05, [6, 10])] {
            let (k, s, edge, trim, range) = wavy_patch(lift, degrees);
            let (_, _, net) = trim_data(&k, &s, &edge, &trim, range);
            assert!(!bezier_chain(&net.u, net.p, net.nu) && !bezier_chain(&net.v, net.q, net.nv));
            let sampled = sampled_same_parameter_gap(&k, &s, &edge, &trim, range);
            assert!(sampled > 1e-3, "{sampled:e}");
            let floor = 0.01 * sampled;
            for (enough, most) in [
                (1.05 * sampled, 1.05 * sampled),
                // (the samples' own miss of the largest gap is far below a hundredth of `floor`)
                (0.5 * sampled, sampled + 1.01 * floor),
            ] {
                let before = k.work_counters.same_parameter_bisections();
                let cut = [enough, f64::INFINITY];
                let g = trim_same_parameter_gap_bound_near(&k, &s, &edge, &trim, range, floor, cut)
                    .unwrap()
                    .unwrap();
                assert_eq!(
                    k.work_counters.same_parameter_bisections(),
                    before,
                    "bisected: {g:e} for {sampled:e} against {enough:e}"
                );
                assert!(sampled <= g && g <= most, "{g:e} for {sampled:e}");
            }
        }
    }

    /// #37028: [`run_on_slack`] is at least the distance between a patch's polynomial run on past
    /// a knot and the next patch, worked out here from both patches' points: past either end of a
    /// span, along `u` and along `v`, on a rational net with a crease at its knot. On a polynomial
    /// net with one it is that distance but for the roundings: the distance is the step in slope
    /// times the overshoot, a convex function across the knot line, so largest on the first or
    /// the last line of points, which the slack takes. On a polynomial net with one slope across
    /// the knot it is the overshoot squared times the bend, under 1e-18 for the 5e-11 here. A piece inside its patch costs nothing. One further past its span, or past a
    /// knot with its other coordinate past its own span too, is left to be moved.
    #[test]
    fn a_patch_run_on_past_a_knot_is_no_further_from_the_next_than_the_slack() {
        let over = 5e-11;
        let crease = [
            [[0.0, 0.0, 1.0], [0.0, 1.0, 1.0]],
            [[1.0, 1.0, 0.8], [1.2, 2.0, 0.9]],
            [[2.0, 0.5, 1.1], [2.0, 1.0, 1.0]],
            [[2.5, 2.0, 0.9], [3.0, 1.5, 1.3]],
            [[5.0, 1.0, 1.2], [5.0, 0.0, 0.7]],
        ];
        // (spans 1 and 2 long: one slope where the step past the knot is twice the step to it)
        let plain = crease.map(|r| r.map(|[x, z, _]| [x, z, 1.0]));
        let mut smooth = plain;
        smooth[3] = std::array::from_fn(|j| {
            let (at, before) = (plain[2][j], plain[1][j]);
            let past = |d: usize| at[d] + 2.0 * (at[d] - before[d]);
            [past(0), past(1), 1.0]
        });
        let long = vec![0.0, 0.0, 0.0, 1.0, 1.0, 3.0, 3.0, 3.0];
        let short = vec![0.0, 0.0, 1.0, 1.0];
        let origin = [Ivl::from(0.0); 3];
        for (points, creased, rational) in [
            (crease, true, true),
            (plain, true, false),
            (smooth, false, false),
        ] {
            for c in 0..2 {
                let at = |i: usize, j: usize| {
                    let [x, z, w] = points[i][j];
                    [x * w, 3.0 * j as f64 * w, z * w, w]
                };
                let (shape, u, v): ([usize; 4], _, _) = if c == 0 {
                    ([2, 1, 5, 2], long.clone(), short.clone())
                } else {
                    ([1, 2, 2, 5], short.clone(), long.clone())
                };
                let [p, q, nu, nv] = shape;
                let pw = (0..nu)
                    .flat_map(|i| (0..nv).map(move |k| if c == 0 { (i, k) } else { (k, i) }))
                    .flat_map(|(i, j)| at(i, j))
                    .collect();
                let net = Nurbs {
                    p,
                    q,
                    nu,
                    nv,
                    u,
                    v,
                    pw,
                };
                let knots = [distinct_knots(&net.u), distinct_knots(&net.v)];
                // (a patch's polynomial at `t` across the knot and `s` along it)
                let on = |patch: [usize; 2], t: f64, s: f64| {
                    let points = net_patch(&net, &knots, patch[0], patch[1]).unwrap();
                    let [a, b] = [knots[c][patch[c]], knots[c][patch[c] + 1]];
                    let t = (t - a) / (b - a);
                    let across = [(1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t), t * t];
                    let mut h = [0.0; 4];
                    for (i, x) in across.iter().enumerate() {
                        for (j, y) in [1.0 - s, s].iter().enumerate() {
                            let at = if c == 0 { 2 * i + j } else { 3 * j + i };
                            for (h, w) in h.iter_mut().zip(points[at]) {
                                *h += x * y * w.mid();
                            }
                        }
                    }
                    [h[0] / h[3], h[1] / h[3], h[2] / h[3]]
                };
                let piece = |t: [f64; 2], s: [f64; 2]| -> Vec<[Ivl; 3]> {
                    (0..2)
                        .map(|i| {
                            let uv = if c == 0 { [t[i], s[i]] } else { [s[i], t[i]] };
                            [uv[0], uv[1], 1.0].map(Ivl::from)
                        })
                        .collect()
                };
                let slack = |t, s| run_on_slack(&piece(t, s), &net, &knots, origin);
                for (t, from, to, past) in [
                    ([0.5, 1.0 + over], 0, 1, 1.0 + over),
                    ([1.0 - over, 2.5], 1, 0, 1.0 - over),
                ] {
                    let (a, b, slack) = slack(t, [0.0, 1.0]).unwrap();
                    let patch = |j: usize| if c == 0 { [j, 0] } else { [0, j] };
                    assert_eq!([a, b], patch(from));
                    let mut most = 0.0_f64;
                    for i in 0..=20 {
                        let s = f64::from(i) / 20.0;
                        let (x, y) = (on(patch(from), past, s), on(patch(to), past, s));
                        let d: f64 = (0..3).map(|d| (x[d] - y[d]) * (x[d] - y[d])).sum();
                        most = most.max(d.sqrt());
                    }
                    // (the two points' roundings: some units of 5 in the last place)
                    let rounding = 1e-14;
                    if creased {
                        assert!(most > 1e-11, "{most:e}");
                        assert!(most <= slack + rounding, "{slack:e} for {most:e}");
                        assert!(
                            rational || slack <= most + rounding,
                            "{slack:e} for {most:e}"
                        );
                    } else {
                        assert!(most <= rounding && slack <= 1e-18, "{slack:e} for {most:e}");
                    }
                }
                assert_eq!(slack([0.5, 1.0], [0.2, 0.9]).unwrap().2, 0.0);
                assert_eq!(slack([0.5, 1.0 + 1e-9], [0.2, 0.9]), None);
                assert_eq!(slack([0.5, 1.0 + over], [0.2, 1.0 + over]), None);
                // (past the net's own end there is no next patch)
                assert_eq!(slack([0.5, 1.0], [-over, 0.9]).unwrap().2, 0.0);
            }
        }
    }

    /// #37028: [`run_on_difference`] far past a knot, up to a whole span, where every part of it
    /// counts. Each net below has two spans, 1 and 2 long, and is off by more than the bound would
    /// be without one part: the step in slope (`crease`), the bend of the two patches (`smooth`, one
    /// slope across the knot), the weights' step (`weights`, whose homogeneous points have one slope
    /// and only the weights a step), the division by the weight (`light`, the crease with every
    /// weight 0.1), or the growth of a cubic's bend past its own span (`cubic`, whose second
    /// differences change sign, with a straight next patch). From any reference point it holds, and
    /// 100 m from the origin, with the reference there too, it is the same.
    #[test]
    fn every_part_of_a_patchs_run_on_past_a_knot_counts() {
        let crease = vec![
            [0.0, 0.0, 1.0],
            [1.0, 1.0, 1.0],
            [2.0, 0.5, 1.0],
            [2.5, 2.0, 1.0],
            [5.0, 1.0, 1.0],
        ];
        // (the point past the knot at one slope: twice the step before it, the span twice as long)
        let mut smooth = crease.clone();
        smooth[3] = [4.0, -0.5, 1.0];
        let light = crease.iter().map(|p| p.map(|x| 0.1 * x)).collect();
        // (homogeneous: `x w` and `z w` go on at one slope, `w` drops from 1 to a half)
        let weights = vec![
            [8.0, 3.0, 1.0],
            [9.0, 3.5, 1.0],
            [10.0, 4.0, 1.0],
            [12.0, 5.0, 0.5],
            [5.6, 2.4, 0.4],
        ];
        let cubic = vec![
            [0.0, 0.0, 1.0],
            [1.0, 1.0, 1.0],
            [2.0, 1.0, 1.0],
            [3.0, 2.0, 1.0],
            [5.0, 4.0, 1.0],
            [7.0, 6.0, 1.0],
            [9.0, 8.0, 1.0],
        ];
        for (name, points, p, over) in [
            ("crease", crease, 2, 0.2),
            ("smooth", smooth, 2, 0.2),
            ("light", light, 2, 0.2),
            ("weights", weights, 2, 0.1),
            ("cubic", cubic, 3, 1.8),
        ] {
            let made = |away: f64| {
                let mut u = vec![0.0; p + 1];
                u.extend(vec![1.0; p]);
                u.extend(vec![3.0; p + 1]);
                let row = |y: f64| {
                    move |&[x, z, w]: &[f64; 3]| [x + away * w, (y + away) * w, z + away * w, w]
                };
                let net = Nurbs {
                    p,
                    q: 1,
                    nu: points.len(),
                    nv: 2,
                    u,
                    v: vec![0.0, 0.0, 1.0, 1.0],
                    pw: points
                        .iter()
                        .flat_map(|h| [row(0.0)(h), row(3.0)(h)])
                        .flatten()
                        .collect(),
                };
                let knots = [distinct_knots(&net.u), distinct_knots(&net.v)];
                (net, knots)
            };
            let (net, knots) = made(0.0);
            // (a patch's polynomial at `u`, along the first line)
            let on = |a: usize, u: f64| {
                let points = net_patch(&net, &knots, a, 0).unwrap();
                let t = (u - knots[0][a]) / (knots[0][a + 1] - knots[0][a]);
                let mut h = [0.0; 4];
                for i in 0..=p {
                    let power = |x: f64, n: usize| (0..n).fold(1.0, |y, _| y * x);
                    let b = binomial(p, i).unwrap() * power(t, i) * power(1.0 - t, p - i);
                    for (h, x) in h.iter_mut().zip(points[2 * i]) {
                        *h += b * x.mid();
                    }
                }
                [h[0] / h[3], h[1] / h[3], h[2] / h[3]]
            };
            let mut most = 0.0_f64;
            for i in 0..=40 {
                let u = 1.0 + over * f64::from(i) / 40.0;
                let (x, y) = (on(0, u), on(1, u));
                let d: f64 = (0..3).map(|d| (x[d] - y[d]) * (x[d] - y[d])).sum();
                most = most.max(d.sqrt());
            }
            assert!(most > 0.05, "{name}: {most:e}");
            let bound = |away: f64, reference: [f64; 3]| {
                let (net, knots) = made(away);
                let reference = reference.map(|x| Ivl::from(x + away));
                run_on_difference(&net, &knots, reference, [0, 0], (0, true), over).unwrap()
            };
            for reference in [[0.0; 3], [1.5, 1.0, -2.0]] {
                let near = bound(0.0, reference);
                assert!(near >= most, "{name}: {near:e} under {most:e}");
                let far = bound(1e5, reference);
                assert!(
                    (far - near).abs() <= 1e-6 * near,
                    "{name}: {far:e}, {near:e}"
                );
            }
        }
    }

    /// #37028: an edge whose trim crosses a knot of a large spline surface, its gap just under the
    /// cutoff, is bounded at most at the cutoff without bisecting it. The surface is cubic in `u`
    /// with one slope at its knot 1, about 2 m long, and straight in `v`; its rows are `10` apart,
    /// so along the trim `u = t`, `v = 1/4 + t/10` it is the row plus `10 v` in `y`, a cubic on the
    /// row's knots. The edge is that cubic `4.99e-8` mm up in `z`: its gap at every parameter, but
    /// for the rounding of coordinates up to 2000 mm. The trim's own knots lie elsewhere, so its
    /// piece is cut at the surface's knot only to a rounding; moved into its patch by a share of
    /// the span, it cost some `3e-9` mm, thirty times the room left. Against a cutoff of the gap
    /// itself no bound in doubles is on either side for sure (they are some `1e-11` mm wide here),
    /// so the bound within `floor` of the gap is the answer, not a bisection that rounds as much.
    #[test]
    fn a_gap_just_under_the_cutoff_on_a_large_surface_is_bounded_across_its_knot() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as NurbSurface;
        let k = Kernel::default();
        let gap = 4.99e-8;
        let u = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0];
        let greville = |u: &[f64], i: usize| (u[i + 1] + u[i + 2] + u[i + 3]) / 3.0;
        // (`x` even along `u`, `z` waved)
        let row: Vec<[f64; 2]> = [0.0, 90.0, 160.0, 120.0, 30.0, -40.0]
            .iter()
            .enumerate()
            .map(|(i, &z)| [1000.0 * greville(&u, i), z])
            .collect();
        let net = row
            .iter()
            .map(|&[x, z]| [0.0, 10.0].map(|y| CPoint::new(x, y, z, 1.0)).to_vec())
            .collect();
        let s = NurbSurface::new(net, 3, 1, u.clone(), vec![0.0, 0.0, 1.0, 1.0]).unwrap();
        let s = Surface::from(BSplineSurface::from_nurb(s, false));
        let v = |t: f64| 0.25 + 0.1 * t;
        let edge = row
            .iter()
            .enumerate()
            .map(|(i, &[x, z])| CPoint::new(x, 10.0 * v(greville(&u, i)), z + gap, 1.0))
            .collect();
        let edge = NurbCurve::new(edge, 3, u).unwrap();
        let edge = Curve::from(BSplineCurve::from_nurb(edge, 3, false));
        let at = vec![0.0, 0.0, 0.0, 0.0, 0.3, 0.7, 1.1, 1.7, 2.0, 2.0, 2.0, 2.0];
        let trim = (0..at.len() - 4)
            .map(|i| greville(&at, i))
            .map(|t| CPoint::new(t, v(t), 0.0, 1.0))
            .collect();
        let trim = NurbCurve::new(trim, 3, at).unwrap();
        let trim = Curve::from(BSplineCurve::from_nurb(trim, 2, false));
        for (enough, most) in [(5e-8, 5e-8), (gap, gap + 1e-9)] {
            let before = k.work_counters.same_parameter_bisections();
            let cut = [enough, 5e-5];
            let g = trim_same_parameter_gap_bound_near(&k, &s, &edge, &trim, [0.0, 2.0], 1e-9, cut)
                .unwrap()
                .unwrap();
            assert_eq!(
                k.work_counters.same_parameter_bisections(),
                before,
                "bisected: {g:e} for {enough:e}"
            );
            assert!(gap - 1e-12 <= g && g <= most, "{g:e} for {enough:e}");
        }
    }

    /// An edge further off its spline face than `enough`, where no composed bound applies (degree
    /// 57 on a patch of degrees 9 by 9, past [`NEAR_MAX_DEGREE`]), is bisected. The pieces that
    /// cannot widen the bound are not cut, and it is the bound of a bisection without a budget,
    /// bit for bit.
    #[test]
    fn an_edge_past_the_cutoff_is_cut_only_where_that_can_widen_its_bound() {
        for lift in [0.0, 0.05] {
            let (_, s, edge, trim, range) = wavy_patch(lift, [9, 9]);
            let (floor, cut) = (1e-7, [5e-6, f64::INFINITY]);
            let k = Kernel::default();
            let near = trim_same_parameter_gap_bound_near(&k, &s, &edge, &trim, range, floor, cut)
                .unwrap()
                .unwrap();
            let pieces = k.work_counters.trim_bisection_pieces();
            assert!(near > cut[0] && pieces > 0, "{near:e}, {pieces} pieces");
            let k = Kernel::default();
            let whole =
                trim_same_parameter_gap_bound_within(&k, &s, &edge, &trim, range, floor, cut, None)
                    .unwrap()
                    .unwrap();
            let all = k.work_counters.trim_bisection_pieces();
            assert_eq!(near.to_bits(), whole.to_bits(), "{near:e}, {whole:e}");
            assert!(2 * pieces < all, "{pieces} pieces, {all} without a budget");
        }
    }

    /// An arc on a cylinder's side, the net's row at `v1` over half its turn, and its trim, the
    /// cubic along that row with its points `share` of the net's height below it: the trim's
    /// image is `gap`, `share` times that height in mm, off its edge at every parameter, in
    /// closed form. `(kernel, surface, edge, trim, range, gap)`.
    fn trim_below_its_arc(share: f64) -> (Kernel, Surface, Curve, Curve, [f64; 2], f64) {
        let (k, s, net, _) = side_row();
        let (v0, v1) = (net.v[0], net.v[net.v.len() - 1]);
        let row = |j: usize| -> Vec<CPoint> {
            (0..net.nu)
                .map(|i| {
                    let q = &net.pw[4 * (2 * i + j)..4 * (2 * i + j + 1)];
                    CPoint::new(q[0], q[1], q[2], q[3])
                })
                .collect()
        };
        let height = {
            let (a, b) = (&net.pw[..4], &net.pw[4..8]);
            let d: f64 = (0..3)
                .map(|c| det::powi(b[c] / b[3] - a[c] / a[3], 2))
                .sum();
            d.sqrt()
        };
        let curve = NurbCurve::new(row(1), net.p, net.u.clone()).unwrap();
        let curve = Curve::from(BSplineCurve::from_nurb(curve, 3, false));
        let (u0, u1) = (net.u[0], net.u[net.u.len() - 1]);
        let range = [u0 + 0.3 * (u1 - u0), u0 + 0.8 * (u1 - u0)];
        let [a, b] = range;
        let mut knots = vec![a; 4];
        knots.extend((1..8).map(|i| a + (b - a) * f64::from(i) / 8.0));
        knots.extend([b; 4]);
        let below = v1 - share * (v1 - v0);
        let trim: Vec<CPoint> = (0..knots.len() - 4)
            .map(|i| {
                let g = (knots[i + 1] + knots[i + 2] + knots[i + 3]) / 3.0;
                CPoint::new(g, below, 0.0, 1.0)
            })
            .collect();
        let trim = NurbCurve::new(trim, 3, knots).unwrap();
        let trim = Curve::from(BSplineCurve::from_nurb(trim, 2, false));
        (k, s, curve, trim, range, share * height)
    }

    /// #36256: a gap past `enough` on a cylinder's Bézier net, where the composed bound applies
    /// as it is: its answer is taken within `floor` of the gap, not bisected again.
    #[test]
    fn a_gap_past_the_cutoff_is_closed_on_without_bisecting_it() {
        let (k, s, curve, trim, range, gap) = trim_below_its_arc(1e-5);
        let floor = 0.01 * gap;
        let before = k.work_counters.same_parameter_bisections();
        let g = trim_same_parameter_gap_bound_near(
            &k,
            &s,
            &curve,
            &trim,
            range,
            floor,
            [0.5 * gap, 1.0],
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            k.work_counters.same_parameter_bisections(),
            before,
            "bisected: {g:e} for {gap:e}"
        );
        // (a gap shown past `over` is infinite, as the bisection answers it)
        let cut = [0.25 * gap, 0.5 * gap];
        let past = trim_same_parameter_gap_bound_near(&k, &s, &curve, &trim, range, floor, cut);
        assert_eq!(past.unwrap(), Some(f64::INFINITY));
        assert_eq!(k.work_counters.same_parameter_bisections(), before);
        // (the parameters' rounding, a few ulp of 50 mm, under the gap of 5e-4 mm)
        assert!(
            gap - 1e-12 <= g && g <= gap + floor + 1e-12,
            "{g:e} for {gap:e}"
        );
    }

    /// #36256: a composed bound of 4 that shows a gap of 4, for a curve 0.25 off its data and a
    /// net 0.75 off its surface: the gap is between 3 and 5. A bound of 5 is the answer where
    /// `enough` takes it or `floor` covers the 2 between the two (#37028: also for an `enough`
    /// between them, where `over` is more than `floor` past it), infinity where 3 is past `over`, and everything else is left to the
    /// bisection.
    #[test]
    fn the_slacks_of_a_pair_count_against_the_gap_shown() {
        let composed = ComposedGap {
            bound: 4.0,
            shown: 4.0,
        };
        let (five, infinite) = (Some(5.0), Some(f64::INFINITY));
        for (floor, enough, over, want) in [
            (0.1, 5.1, 10.0, five),
            (2.1, 2.9, 10.0, five),
            (1.9, 2.9, 10.0, None),
            (2.1, 3.1, 10.0, five),
            (1.9, 3.1, 10.0, None),
            (2.1, 3.1, 5.1, None),
            (2.1, 1.0, 4.9, None),
            (0.1, 1.0, 3.1, None),
            (0.1, 1.0, 2.9, infinite),
        ] {
            let got = near_answer(composed, [0.25, 0.75], floor, [enough, over]);
            let same = match (got, want) {
                (Some(g), Some(w)) => g == w || (g > w && g < w + 1e-14),
                (g, w) => g == w,
            };
            assert!(same, "{got:?} for {floor} {enough} {over}");
        }
    }

    /// #36256: a trim that runs past a knot inside its net by 1e-11 of the span, on a flat net 1 m
    /// long a span, its edge 1e-7 over the trim's image. Halfway up the net the piece stays where
    /// it is (#37028, [`run_on_slack`]): the two patches are one plane at one speed, so the bound
    /// and the gap shown are the gap. Where it runs past the net's upper end too, by as much, it is
    /// moved into the span, which may move its image by the net's speed bound (2000 mm) times the
    /// overrun: that is added to the bound and taken off the gap shown, so the two hold the gap
    /// between them.
    #[test]
    fn a_piece_moved_into_its_span_shows_no_more_than_the_gap() {
        let k = Kernel::default();
        let pw = [0.0, 1000.0, 2000.0]
            .iter()
            .flat_map(|&x| [[x, 0.0, 0.0, 1.0], [x, 10.0, 0.0, 1.0]])
            .flatten()
            .collect();
        let net = Nurbs {
            p: 1,
            q: 1,
            nu: 3,
            nv: 2,
            u: vec![0.0, 0.0, 1.0, 2.0, 2.0],
            v: vec![0.0, 0.0, 1.0, 1.0],
            pw,
        };
        let (end, gap) = (1.0 + 1e-11, 1e-7);
        let refine = Refine {
            target: 0.0,
            floor: 0.0,
            pieces: 4,
        };
        let at = |v: f64| {
            let trim = segment([[0.5, v, 0.0, 1.0], [end, v, 0.0, 1.0]]);
            let y = 10.0 * v;
            let curve = segment([[500.0, y, gap, 1.0], [1000.0 * end, y, gap, 1.0]]);
            composed_trim_gap_bound_with(&k, &curve, &trim, &net, [0.0, 1.0], Some(refine))
                .unwrap()
                .unwrap()
        };
        // (coordinates up to 1000 mm: a rounding is 1.1e-13)
        let g = at(0.5);
        assert!(
            gap - 1e-12 <= g.shown && g.shown <= gap && gap <= g.bound && g.bound <= gap + 1e-12,
            "{g:?}"
        );
        let g = at(end);
        let moved = 1e-8;
        assert!(
            0.5 * gap <= g.shown && g.shown <= gap - moved && gap + moved <= g.bound,
            "{g:?}"
        );
        assert!(g.bound <= 1.5 * gap, "{g:?}");
    }

    /// #36256: [`net_patch`] of a rational net, cubic along `u` with a simple and a double knot
    /// and quadratic along `v` with a simple one: each patch's points, taken by de Casteljau
    /// both ways at its corners and inside, are the net's points there, within rounding. In a
    /// direction whose knots are a Bézier chain's the patch's points are the net's own, exactly.
    #[test]
    fn net_patches_are_the_nets_pieces() {
        let u = vec![0.0, 0.0, 0.0, 0.0, 0.3, 0.6, 0.6, 1.0, 1.0, 1.0, 1.0];
        let v = vec![2.0, 2.0, 2.0, 2.75, 4.0, 4.0, 4.0];
        let (nu, nv) = (7, 4);
        let mut pw = Vec::new();
        for i in 0..nu {
            for j in 0..nv {
                let (x, y) = (i as f64, 1.5 * j as f64);
                let z = [0.0, 1.0, -0.5][(i + 2 * j) % 3];
                let w = [1.0, 0.8, 1.25, 0.9][(3 * i + j) % 4];
                pw.extend([x * w, y * w, z * w, w]);
            }
        }
        let net = Nurbs {
            p: 3,
            q: 2,
            nu,
            nv,
            u,
            v,
            pw,
        };
        let s = NetSurface {
            net: net.clone(),
            ends: EndContinuation::default(),
            offset: None,
            far_from_origin: is_far_from_origin(&net),
            memo: Box::default(),
            def: None,
        };
        let casteljau = |mut h: Vec<[f64; 4]>, f: f64| {
            for level in 1..h.len() {
                for i in 0..h.len() - level {
                    h[i] = core::array::from_fn(|d| (1.0 - f) * h[i][d] + f * h[i + 1][d]);
                }
            }
            h[0]
        };
        let knots = [distinct_knots(&net.u), distinct_knots(&net.v)];
        for a in 0..3 {
            for b in 0..2 {
                let patch = net_patch(&net, &knots, a, b).unwrap();
                assert_eq!(patch.len(), 12);
                for (f, g) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0), (0.4, 0.7)] {
                    let rows = patch
                        .chunks(3)
                        .map(|r| casteljau(r.iter().map(|x| x.map(Ivl::mid)).collect(), g))
                        .collect();
                    let h = casteljau(rows, f);
                    let at = |k: &[f64], j: usize, f: f64| k[j] + f * (k[j + 1] - k[j]);
                    let want = s
                        .point(Point2::new(at(&knots[0], a, f), at(&knots[1], b, g)))
                        .unwrap();
                    let got = crate::math::Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]);
                    let off = got.distance(want);
                    assert!(off <= 1e-12, "patch {a} {b} at {f} {g}: {off:e}");
                }
            }
        }
        assert!(net_patch(&net, &knots, 3, 0).is_none() && net_patch(&net, &knots, 0, 2).is_none());
        // (a chain both ways: the points as stored)
        let chain = Nurbs {
            u: vec![0.0, 0.0, 0.0, 0.0, 0.5, 0.5, 0.5, 1.0, 1.0, 1.0, 1.0],
            v: vec![2.0, 2.0, 3.0, 4.0, 5.0, 5.0],
            q: 1,
            ..net
        };
        let knots = [distinct_knots(&chain.u), distinct_knots(&chain.v)];
        let patch = net_patch(&chain, &knots, 1, 2).unwrap();
        let own: Vec<[f64; 4]> = (3..7)
            .flat_map(|i| (2..4).map(move |j| 4 * (i * nv + j)))
            .map(|at| core::array::from_fn(|d| chain.pw[at + d]))
            .collect();
        assert_eq!(patch.len(), own.len());
        for (x, y) in patch.iter().zip(&own) {
            assert!(x.iter().zip(y).all(|(x, &y)| x.lo == y && x.hi == y));
        }
    }

    /// #17740: [`bezier_segment`] of a clamped cubic with simple and double knots: each
    /// segment's ends and middle (de Casteljau on the enclosures' middles) are the curve's
    /// points there, within rounding, and a Bézier chain's segments are its own points.
    /// Knots that are not clamped, or that leave a gap in the curve (an interior knot of
    /// multiplicity `p + 1`), are refused.
    #[test]
    fn bezier_segments_are_the_curves_pieces() {
        let u = vec![0.0, 0.0, 0.0, 0.0, 0.2, 0.45, 0.45, 0.7, 1.0, 1.0, 1.0, 1.0];
        let pts = [
            [0.0, 0.0, 0.0, 1.0],
            [1.0, 2.0, 0.5, 0.8],
            [2.0, -1.0, 1.0, 1.2],
            [3.0, 0.5, -0.5, 1.0],
            [4.0, 1.5, 0.25, 0.9],
            [5.0, 0.0, 1.0, 1.1],
            [6.0, 1.0, 0.0, 1.0],
            [7.0, 2.0, 2.0, 1.0],
        ];
        // (homogeneous data: the points times their weights)
        let pw: Vec<f64> = pts
            .iter()
            .flat_map(|&[x, y, z, w]| [x * w, y * w, z * w, w])
            .collect();
        let c = NurbsCurve {
            p: 3,
            n: pts.len(),
            u: u.clone(),
            pw: pw.clone(),
        };
        let breaks = distinct_knots(&u);
        assert!(clamped(&c.u, c.p, c.n) && !bezier_chain(&c.u, c.p, c.n));
        let segments: Vec<Vec<[Ivl; 4]>> = breaks[..breaks.len() - 1]
            .iter()
            .map(|&a| bezier_segment(&c, false, a).unwrap())
            .collect();
        // (no segment past the last knot, nor from a value that is no knot)
        assert!(bezier_segment(&c, false, 1.0).is_none());
        assert!(bezier_segment(&c, false, 0.3).is_none());
        // (the kernel's control points are weighted, as `pw`)
        let cps = pw
            .chunks(4)
            .map(|q| CPoint::new(q[0], q[1], q[2], q[3]))
            .collect();
        let curve = Curve::from(BSplineCurve::from_nurb(
            NurbCurve::new(cps, 3, u).unwrap(),
            3,
            false,
        ));
        let k = Kernel::default();
        for (j, seg) in segments.iter().enumerate() {
            for f in [0.0, 0.5, 1.0] {
                let mut h: Vec<[f64; 4]> = seg.iter().map(|x| x.map(Ivl::mid)).collect();
                for level in 1..h.len() {
                    for i in 0..h.len() - level {
                        h[i] = core::array::from_fn(|d| (1.0 - f) * h[i][d] + f * h[i + 1][d]);
                    }
                }
                let t = breaks[j] + f * (breaks[j + 1] - breaks[j]);
                let want = curve.evaluate_point(&k, t).unwrap();
                let got = [h[0][0] / h[0][3], h[0][1] / h[0][3], h[0][2] / h[0][3]];
                let off =
                    (got[0] - want.x).abs() + (got[1] - want.y).abs() + (got[2] - want.z).abs();
                assert!(off <= 1e-12, "segment {j} at {f}: {off:e}");
            }
        }
        // a chain (every interior knot of multiplicity 3): its own points, exactly
        let chain = NurbsCurve {
            p: 3,
            n: 7,
            u: vec![0.0, 0.0, 0.0, 0.0, 0.5, 0.5, 0.5, 1.0, 1.0, 1.0, 1.0],
            pw: pw[..28].to_vec(),
        };
        assert!(bezier_chain(&chain.u, 3, 7));
        let own: Vec<f64> = [0.0, 0.5]
            .iter()
            .map(|&a| bezier_segment(&chain, true, a).unwrap())
            .enumerate()
            .flat_map(|(j, seg)| seg.into_iter().skip(usize::from(j > 0)))
            .flat_map(|x| {
                x.map(|c| {
                    assert_eq!(c.lo.to_bits(), c.hi.to_bits());
                    c.lo
                })
            })
            .collect();
        assert_eq!(own, pw[..28].to_vec());
        // not clamped: none
        let open = NurbsCurve {
            u: vec![0.0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1.0, 1.1],
            ..c
        };
        assert!(!clamped(&open.u, open.p, open.n));
        // a gap: the interior knot 0.45 four times (three is a corner, taken), and a knot not
        // finite
        let mut gap = c.u.clone();
        gap[4] = 0.45;
        gap[7] = 0.45;
        let mut corner = c.u.clone();
        corner[7] = 0.45;
        assert!(clamped(&corner, 3, 8));
        assert!(clamped(&c.u, 3, 8) && !clamped(&gap, 3, 8));
        let mut nan = c.u.clone();
        nan[5] = f64::NAN;
        assert!(!clamped(&nan, 3, 8));
        // a non-rational cubic of a thousand segments far along its parameter (a long helix's
        // trim): each segment is worked out on its own, so every weight stays exactly 1 and no
        // enclosure grows along the curve (knot insertion along it handed each segment's
        // points on, and at u = 500 they outgrew `fit_in_span`'s margin, 5e-13 of a unit span)
        let (a, b, spans) = (500.0, 516.0, 1000);
        let mut u = vec![a; 4];
        u.extend((1..spans).map(|i| a + (b - a) * f64::from(i) / f64::from(spans)));
        u.extend([b; 4]);
        let n = u.len() - 4;
        let pw: Vec<f64> = (0..n)
            .flat_map(|i| {
                let g = (u[i + 1] + u[i + 2] + u[i + 3]) / 3.0;
                [g, 0.25 * g, 0.0, 1.0]
            })
            .collect();
        let long = NurbsCurve { p: 3, n, u, pw };
        let breaks = distinct_knots(&long.u);
        assert_eq!(breaks.len(), 1001);
        for x in breaks[..1000]
            .iter()
            .flat_map(|&a| bezier_segment(&long, false, a).unwrap())
        {
            assert_eq!((x[3].lo, x[3].hi), (1.0, 1.0));
            // (a few roundings of 516: 1.1e-13 each)
            assert!(x[0].hi - x[0].lo <= 1e-11, "{x:?}");
        }
    }

    /// #17740: [`refined_ratio_bound`] of `G = 2 σ (1 - σ)` (Bernstein coefficients `0, 1, 0`,
    /// largest value `1/2` at `σ = 1/2`) over `D = 1`: uncut, the coefficients bound it by `1`;
    /// cut down to a target of `0.51`, the bound is at most that and still at least `1/2`.
    #[test]
    fn a_refined_ratio_bound_closes_on_the_largest_value() {
        let zero = vec![Ivl::from(0.0); 3];
        let g = vec![
            vec![Ivl::from(0.0), Ivl::from(1.0), Ivl::from(0.0)],
            zero.clone(),
            zero,
        ];
        let d = vec![Ivl::from(1.0); 3];
        let uncut = refined_ratio_bound(
            &g,
            &d,
            Refine {
                target: 0.51,
                floor: 0.0,
                pieces: 1,
            },
            &mut 0.0,
        )
        .unwrap();
        // (the quotient rounded outwards)
        assert!((1.0..=1.0 + 1e-12).contains(&uncut), "{uncut}");
        let cut = refined_ratio_bound(
            &g,
            &d,
            Refine {
                target: 0.51,
                floor: 0.0,
                pieces: 64,
            },
            &mut 0.0,
        )
        .unwrap();
        assert!((0.5..=0.51).contains(&cut), "{cut}");
        // (a floor stops it only once an end shows the gap past the target)
        let stopped = refined_ratio_bound(
            &g,
            &d,
            Refine {
                target: 0.4,
                floor: 0.02,
                pieces: 64,
            },
            &mut 0.0,
        )
        .unwrap();
        assert!((0.5..=0.52).contains(&stopped), "{stopped}");
        // `G = 3 σ (1 - σ)^2` (coefficients `0, 1, 0, 0`), largest `4/9` at `σ = 1/3`, off the
        // first cut: down to a target of `0.45` it takes several cuts; with two parts at most,
        // the cut at `1/2` leaves the left part's coefficients, `0, 1/2, 1/2, 3/8`
        let zero = vec![Ivl::from(0.0); 4];
        let g = vec![
            vec![
                Ivl::from(0.0),
                Ivl::from(1.0),
                Ivl::from(0.0),
                Ivl::from(0.0),
            ],
            zero.clone(),
            zero,
        ];
        let d = vec![Ivl::from(1.0); 4];
        let refine = |pieces| Refine {
            target: 0.45,
            floor: 0.0,
            pieces,
        };
        let cut = refined_ratio_bound(&g, &d, refine(64), &mut 0.0).unwrap();
        assert!((4.0 / 9.0..=0.45).contains(&cut), "{cut}");
        let two = refined_ratio_bound(&g, &d, refine(2), &mut 0.0).unwrap();
        assert!((0.5..=0.5 + 1e-12).contains(&two), "{two}");
        // (#36256: `G = 0.4 D` with `D`'s coefficients `1, 1/4, 1`, a gap the same all along a
        // piece whose weights change: its bound is 0.4 uncut, where the largest `|G_m|` over
        // the least `D_m` is 1.6)
        let d = [1.0, 0.25, 1.0];
        let zero = vec![Ivl::from(0.0); 3];
        let g = [
            d.iter().map(|x| Ivl::from(0.4 * x)).collect(),
            zero.clone(),
            zero,
        ];
        let level = refined_ratio_bound(&g, &d.map(Ivl::from), refine(1), &mut 0.0).unwrap();
        assert!((0.4..=0.4 + 1e-12).contains(&level), "{level}");
    }

    /// #36256: cut in halves again and again as [`refined_ratio_bound`] cuts, a piece of degree
    /// 40, `x = 1 + 2 σ` with its points on a line and 1e-13 wide, encloses the polynomial's own
    /// points on each part and stays that narrow but for the roundings. A level takes
    /// `(1 - s) x0`, `s x1`, their sum and `1 - s`: at a half and up to 3, results of 1.5, 1.5, 3
    /// and 0.5 (times 3), widened on both sides by less than 1.05 ε of their size: under
    /// `2 · 7.5 · 1.05 ε`, 16 ε.
    #[test]
    fn halving_a_piece_of_high_degree_keeps_its_enclosures_narrow() {
        let n: u32 = 40;
        let on_line = |start: f64, i: usize| start + (3.0 - start) * i as f64 / f64::from(n);
        let mut part: Vec<[Ivl; 1]> = (0..=n as usize)
            .map(|i| {
                let x = on_line(1.0, i);
                [Ivl::new(x - 5e-14, x + 5e-14)]
            })
            .collect();
        for cut in 1..=6 {
            part = split_bezier(&part, 0.5).1;
            let start = 3.0 - 2.0 * det::powi(0.5, cut);
            for (i, x) in part.iter().enumerate() {
                let want = on_line(start, i);
                assert!(x[0].lo <= want && want <= x[0].hi, "{want} not in {x:?}");
            }
            let widest = part.iter().map(|x| x[0].hi - x[0].lo).fold(0.0, f64::max);
            let roundings = f64::from(cut) * f64::from(n) * 16.0 * f64::EPSILON;
            assert!(
                widest <= 1.01e-13 + roundings,
                "{widest:e} after {cut} cuts"
            );
        }
    }

    /// #36256: every binomial up to [`NEAR_MAX_DEGREE`] is exact as an `f64`: Pascal's rule
    /// holds in integers, and the largest is below `2^53`.
    #[test]
    fn binomials_are_exact_up_to_the_near_degree() {
        let at = |n: usize, k: usize| {
            let c = binomial(n, k).unwrap();
            assert_eq!(c.fract(), 0.0);
            c as u64
        };
        for n in 1..=NEAR_MAX_DEGREE {
            assert_eq!((at(n, 0), at(n, n)), (1, 1));
            for k in 1..n {
                assert_eq!(at(n, k), at(n - 1, k - 1) + at(n - 1, k), "{n} {k}");
                assert!(at(n, k) < 1 << 53);
            }
        }
        assert_eq!(at(56, 28), 7_648_690_600_760_440);
        assert_eq!(binomial(NEAR_MAX_DEGREE + 1, 1), None);
    }

    /// The trim of degree 1 from `(u0, v)` to `(u1, v)` over `[0, 1]`.
    fn iso_trim(u0: f64, u1: f64, v: f64) -> Curve {
        let c = NurbCurve::new(
            vec![CPoint::new(u0, v, 0.0, 1.0), CPoint::new(u1, v, 0.0, 1.0)],
            1,
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        Curve::from(BSplineCurve::from_nurb(c, 2, false))
    }

    /// #20373: a circle on the side of its cylinder, trimmed by the iso line along the whole
    /// side at its height, is bounded by its control points against the net's row there at
    /// once (a round tube's extruded circle: about 1000 pieces and 26 ms each before).
    #[test]
    fn a_circles_iso_trim_on_its_cylinder_is_bounded_without_cutting_it() {
        let (k, s, net, row) = side_row();
        let (u0, u1) = (net.u[0], net.u[net.u.len() - 1]);
        let v1 = net.v[net.v.len() - 1];
        let curve = Curve::from(row);
        let trim = iso_trim(u0, u1, v1);
        let (cn, wn, probed) = trim_data(&k, &s, &curve, &trim, [0.0, 1.0]);
        let g = structured_trim_gap_bound(&cn, &wn, &probed, [0.0, 1.0]).unwrap();
        assert_trim_answered(&k, &s, &curve, &trim, [0.0, 1.0], g);
        // (a trim an ulp short of the side's end, as the extrudes of #20373 give: bounded with
        // the row's speed times the ulp, still far under `1e-5`)
        let ulp_short = u1 - f64::EPSILON * u1;
        assert!(ulp_short < u1);
        let trim = iso_trim(u0, ulp_short, v1);
        let (_, short, _) = trim_data(&k, &s, &curve, &trim, [0.0, 1.0]);
        let g = structured_trim_gap_bound(&cn, &short, &probed, [0.0, 1.0]).unwrap();
        assert_trim_answered(&k, &s, &curve, &trim, [0.0, 1.0], g);
        // (a trim that stops halfway along the side: its gap, across the circle at the end,
        // is still seen; one with a weight not 1, every homogeneous coordinate doubled, is the
        // same trim, not the iso case but the composition's on the union of its breakpoints
        // and the row's (#24801): at least its gap, under `1e-9`)
        let (_, half, _) = trim_data(&k, &s, &curve, &iso_trim(u0, 0.5 * u1, v1), [0.0, 1.0]);
        let g = structured_trim_gap_bound(&cn, &half, &probed, [0.0, 1.0]).unwrap();
        assert!(g >= 25.0, "{g:e}");
        let mut heavy = wn.clone();
        for x in &mut heavy.pw {
            *x *= 2.0;
        }
        let h = structured_trim_gap_bound(&cn, &heavy, &probed, [0.0, 1.0]).unwrap();
        let seen = sampled_data_gap(&cn, &heavy, &probed, [0.0, 1.0], 1000);
        assert!(h <= 1e-9 && h >= seen, "{h:e} against {seen:e}");
        // (a curve with the row's knots but not its weights: off the row, its gap still seen
        // by the composition (#24801))
        let mut off_weight = cn.clone();
        off_weight.pw[7] *= 0.5;
        let h = structured_trim_gap_bound(&off_weight, &wn, &probed, [0.0, 1.0]).unwrap();
        let seen = sampled_data_gap(&off_weight, &wn, &probed, [0.0, 1.0], 1000);
        assert!(seen > 1e-5 && h >= seen, "{h:e} against {seen:e}");
    }

    /// The net digest a trim pair keys its bound by ([`TrimPair::net_digest`]) is made once
    /// per surface and is the digest of the net read afresh: a second pair on the surface and
    /// a copy of it give the same, and an edit that moves the net gives the new net's.
    #[test]
    fn a_trim_pairs_net_digest_is_its_nets_digest_made_once() {
        use crate::nurbs::b_spline_surface::SurfParamType;
        let (k, mut s, net, row) = side_row();
        assert!(k.memoize_curve_caches);
        let (u0, u1) = (net.u[0], net.u[net.u.len() - 1]);
        let v1 = net.v[net.v.len() - 1];
        let curve = Curve::from(row);
        let trim = iso_trim(u0, u1, v1);
        let fresh = |s: &Surface| net_digest(&NetSurface::of(&k, s, &[]).unwrap().unwrap().net);
        let digest = |s: &Surface| {
            TrimPair::of(&k, s, &curve, &trim, [0.0, 1.0])
                .unwrap()
                .unwrap()
                .net_digest
        };
        let want = fresh(&s);
        assert_eq!(digest(&s), Some(want));
        assert_eq!(digest(&s), Some(want));
        assert_eq!(digest(&s.clone()), Some(want));
        // (kept: a digest asked again is not made; a copy starts without it)
        assert_eq!(s.exact_net_digest(|| 0), want);
        assert_eq!(s.clone().exact_net_digest(|| 0), 0);
        // (an edit drops it: the reversed net's is made)
        s.reverse(&k, SurfParamType::V).unwrap();
        let moved = fresh(&s);
        assert_ne!(moved, want);
        assert_eq!(s.exact_net_digest(|| moved), moved);
        // (a kernel that keeps no memo keeps no digest)
        let off = Kernel {
            memoize_curve_caches: false,
            ..Kernel::default()
        };
        let s = side_row().1;
        assert_eq!(
            TrimPair::of(&off, &s, &curve, &trim, [0.0, 1.0])
                .unwrap()
                .unwrap()
                .net_digest,
            None
        );
    }

    /// The largest distance between `curve` and the image of `trim` on `s` at equal
    /// parameters, sampled at 2001 points of `range`: a lower bound on the same-parameter gap.
    fn sampled_same_parameter_gap(
        k: &Kernel,
        s: &Surface,
        curve: &Curve,
        trim: &Curve,
        [lo, hi]: [f64; 2],
    ) -> f64 {
        (0..=2000)
            .map(|i| {
                let t = lo + (hi - lo) * f64::from(i) / 2000.0;
                let c = curve.evaluate_point(k, t).unwrap();
                let w = trim.evaluate_point(k, t).unwrap();
                let p = s.evaluate_point(k, Point2::new(w.x, w.y)).unwrap();
                (det::powi(c.x - p.x, 2) + det::powi(c.y - p.y, 2) + det::powi(c.z - p.z, 2)).sqrt()
            })
            .fold(0.0, f64::max)
    }

    /// #22034: every trim of a cylinder's edges (the circles on the caps, a trim on a plane
    /// with the circle's knots and weights; the circles on the side, along its net's rows; the
    /// seam line, a piece of a line's long domain along the side's first and last columns) is
    /// proved within `1e-5` of its edge at equal parameters by its control points at once, as
    /// a boolean's carried trims are gated: no bisection runs, and each bound is at least the
    /// gap sampled at equal parameters.
    #[test]
    fn a_cylinders_trims_are_proved_at_equal_parameters_without_bisecting_them() {
        let (k, trims) = cylinder_trims();
        let mut lines = 0;
        for (s, curve, trim, range) in &trims {
            let before = k.work_counters.same_parameter_bisections();
            let g = trim_same_parameter_gap_bound_within(
                &k,
                s,
                curve,
                trim,
                *range,
                1e-8,
                [1e-5, 1e-5],
                Some(MAX_PIECES),
            )
            .unwrap();
            let Some(g) = g else {
                // (a pair with no exact data to bound it from: a UV line's)
                continue;
            };
            let line = matches!(curve.kind(), crate::curve::curve::CurveKind::Line(_));
            assert_eq!(
                k.work_counters.same_parameter_bisections(),
                before,
                "the trim over {range:?} (a line: {line}) was bisected"
            );
            // (on the side, the seam snap's reach: [`trim_cap`], #20643)
            assert!(g <= trim_cap(s), "{g:e}");
            let sampled = sampled_same_parameter_gap(&k, s, curve, trim, *range);
            assert!(g >= sampled, "{g:e} under the sampled {sampled:e}");
            lines += usize::from(line);
        }
        assert!(lines >= 2, "{lines} seam line trims bounded");
    }

    /// #22034: no pass-over at equal parameters. The side's circle with the row's control
    /// points but its knots moved (each knot `t` to `t² (3 − 2t)`, so the arcs run at other
    /// speeds) is the same set as the row: a reparametrisation `ψ` takes one onto the other,
    /// and the structured bound of a trim's image (`ψ` free) is a rounding. At equal parameters
    /// the two are far apart, and the bound there counts it: it is at least the gap sampled at
    /// equal parameters, over `1e-5`, so a carried trim like it is turned away.
    #[test]
    fn a_same_parameter_bound_counts_how_far_the_structured_map_slips() {
        let (k, s, net, _) = side_row();
        let (u0, u1) = (net.u[0], net.u[net.u.len() - 1]);
        let v1 = net.v[net.v.len() - 1];
        // (the row at the top, as `side_row` takes it, over the moved knots)
        let knots = net
            .u
            .iter()
            .map(|x| x / u1)
            .map(|t| t * t * (3.0 - 2.0 * t))
            .collect();
        let cps = (0..net.nu)
            .map(|i| {
                let q = &net.pw[4 * (2 * i + 1)..4 * (2 * i + 2)];
                CPoint::new(q[0], q[1], q[2], q[3])
            })
            .collect();
        let slipped = Curve::from(BSplineCurve::from_nurb(
            NurbCurve::new(cps, net.p, knots).unwrap(),
            3,
            false,
        ));
        let trim = iso_trim(u0, u1, v1);
        let (cn, wn, probed) = trim_data(&k, &s, &slipped, &trim, [0.0, 1.0]);
        let free = structured_trim_gap_bound(&cn, &wn, &probed, [0.0, 1.0]).unwrap();
        assert!(free <= 1e-9, "{free:e}");
        let sampled = sampled_same_parameter_gap(&k, &s, &slipped, &trim, [0.0, 1.0]);
        assert!(sampled > 1e-2, "{sampled:e}");
        let same = structured_trim_gap_bound_as(&k, &cn, &wn, &probed, [0.0, 1.0], true)
            .unwrap()
            .unwrap();
        assert!(same >= sampled, "{same:e} under the sampled {sampled:e}");
        let gate = trim_same_parameter_gap_bound_within(
            &k,
            &s,
            &slipped,
            &trim,
            [0.0, 1.0],
            1e-8,
            [1e-5, 1e-5],
            Some(MAX_PIECES),
        )
        .unwrap();
        assert!(gate.is_some_and(|g| g > 1e-5), "{gate:?}");
    }

    /// A loft's side wall as the skin makes it: cubic up its rails over the interior knots
    /// `knots` (simple, so C2 through the sections: no Bézier chain), linear across between its
    /// two rails, its rows at `v = 4` and `v = 5` (a pleat's sections, in mm). The wall, and its
    /// rail at `v = 5` as an edge curve: the net's row there over the net's own `u` knots.
    fn loft_wall(knots: [f64; 2]) -> (Kernel, Surface, Vec<CPoint>, Vec<f64>) {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as NurbSurface;
        let u = vec![0.0, 0.0, 0.0, 0.0, knots[0], knots[1], 1.0, 1.0, 1.0, 1.0];
        let rail = |y: f64| -> Vec<CPoint> {
            [
                (93.5, 0.0),
                (112.5, 30.0),
                (112.5, 85.0),
                (112.5, 140.0),
                (102.8, 160.0),
                (94.2, 170.0),
            ]
            .iter()
            .map(|&(x, z)| CPoint::new(x, y + 0.01 * x, z, 1.0))
            .collect()
        };
        let (r0, r1) = (rail(0.0), rail(7.0));
        let net: Vec<Vec<CPoint>> = r0.iter().zip(&r1).map(|(a, b)| vec![*a, *b]).collect();
        let s = NurbSurface::new(net, 3, 1, u.clone(), vec![4.0, 4.0, 5.0, 5.0]).unwrap();
        (
            Kernel::default(),
            Surface::from(BSplineSurface::from_nurb(s, false)),
            r1,
            u,
        )
    }

    /// The cubic curve through `points` over the knots `knots`.
    fn cubic(points: Vec<CPoint>, knots: Vec<f64>) -> Curve {
        Curve::from(BSplineCurve::from_nurb(
            NurbCurve::new(points, 3, knots).unwrap(),
            3,
            false,
        ))
    }

    /// The trim of degree 1 from `a` to `b` over `[0, 1]`.
    fn uv_segment(a: [f64; 2], b: [f64; 2]) -> Curve {
        let c = NurbCurve::new(
            vec![
                CPoint::new(a[0], a[1], 0.0, 1.0),
                CPoint::new(b[0], b[1], 0.0, 1.0),
            ],
            1,
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        Curve::from(BSplineCurve::from_nurb(c, 2, false))
    }

    /// A loft's rail trims at equal parameters: the iso line along the wall's end row, on the
    /// rail with the row's own knots (cubic, C2 through its sections, no Bézier chain), is
    /// proved at once from the control points; so are the trims a boolean drops onto the rail,
    /// about `1e-10` off the row's ends and off its `v`, and the trim running the row backwards
    /// on the rail reversed over the reflected knots. No bisection runs (before, each copy of
    /// such a trim a union carried in a joined circular pattern of lofted pleats was bisected
    /// down to just under `1e-5`, 30 to 50 ms each), and each bound is at least the gap sampled
    /// at equal parameters.
    #[test]
    fn a_lofts_rail_trims_are_proved_at_equal_parameters_without_bisecting_them() {
        let proved = |k: &Kernel, s: &Surface, curve: &Curve, trim: &Curve| {
            let before = k.work_counters.same_parameter_bisections();
            let g = trim_same_parameter_gap_bound_within(
                k,
                s,
                curve,
                trim,
                [0.0, 1.0],
                1e-8,
                [1e-5, 1e-5],
                Some(MAX_PIECES),
            )
            .unwrap()
            .unwrap();
            assert_eq!(
                k.work_counters.same_parameter_bisections(),
                before,
                "bisected ({g:e})"
            );
            let sampled = sampled_same_parameter_gap(k, s, curve, trim, [0.0, 1.0]);
            assert!(g >= sampled, "{g:e} under the sampled {sampled:e}");
            g
        };
        let (k, s, row, u) = loft_wall([0.478_668_653_799_649_24, 0.701_414_732_114_373_3]);
        let rail = cubic(row, u);
        let g = proved(&k, &s, &rail, &uv_segment([0.0, 5.0], [1.0, 5.0]));
        assert!(g <= 1e-12, "the iso line itself: {g:e}");
        // (a dropped trim: its ends short of the row's, its `v` drifting just under the row: the
        // row's speed and the wall's spread across times those, about 1e-8 here)
        let dropped = uv_segment([1.4e-13, 5.0 - 1.1e-9], [1.0 - 2.3e-11, 5.0 - 1.2e-9]);
        let g = proved(&k, &s, &rail, &dropped);
        assert!(g <= 1e-6, "a dropped trim: {g:e}");
        // (backwards: the rail reversed over the reflected knots, each reflected exactly)
        let (k, s, row, _) = loft_wall([0.25, 0.625]);
        let reflected = vec![0.0, 0.0, 0.0, 0.0, 0.375, 0.75, 1.0, 1.0, 1.0, 1.0];
        let reversed = cubic(row.into_iter().rev().collect(), reflected);
        let g = proved(&k, &s, &reversed, &uv_segment([1.0, 5.0], [0.0, 5.0]));
        assert!(g <= 1e-12, "the row backwards: {g:e}");
    }

    /// No pass-over for a rail off its row's knots: a rail with the row's points over other
    /// knots is a different curve, and nothing takes it for the row at equal parameters (the
    /// structured bound, where any case gives one, is at least the gap sampled there, and the
    /// gate turns its trim away); a trim whose `v` drifts on a net that is not linear across is
    /// left to the bisection.
    #[test]
    fn a_rail_off_its_rows_knots_is_not_taken_for_the_row() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as NurbSurface;
        let (k, s, row, _) = loft_wall([0.25, 0.625]);
        let moved = cubic(row, vec![0.0, 0.0, 0.0, 0.0, 0.4, 0.7, 1.0, 1.0, 1.0, 1.0]);
        let trim = uv_segment([0.0, 5.0], [1.0, 5.0]);
        let sampled = sampled_same_parameter_gap(&k, &s, &moved, &trim, [0.0, 1.0]);
        assert!(sampled > 1e-2, "{sampled:e}");
        let (cn, wn, net) = trim_data(&k, &s, &moved, &trim, [0.0, 1.0]);
        assert_eq!(iso_row_gap_bound(&cn, &wn, &net, [0.0, 1.0], true), None);
        if let Some(g) = structured_trim_gap_bound_as(&k, &cn, &wn, &net, [0.0, 1.0], true).unwrap()
        {
            assert!(g >= sampled, "{g:e} under the sampled {sampled:e}");
        }
        let gate = trim_same_parameter_gap_bound_within(
            &k,
            &s,
            &moved,
            &trim,
            [0.0, 1.0],
            1e-8,
            [1e-5, 1e-5],
            Some(MAX_PIECES),
        )
        .unwrap();
        assert!(gate.is_some_and(|g| g > 1e-5), "{gate:?}");
        // (three rows, quadratic across: a drifting `v` is not linear in the net there)
        let (k, _, row, u) = loft_wall([0.25, 0.625]);
        let net: Vec<Vec<CPoint>> = row
            .iter()
            .map(|p| {
                (0..3)
                    .map(|j| CPoint::new(p.x, p.y + f64::from(j), p.z + f64::from(j * j), 1.0))
                    .collect()
            })
            .collect();
        let s = NurbSurface::new(net, 3, 2, u.clone(), vec![3.0, 3.0, 3.0, 5.0, 5.0, 5.0]).unwrap();
        let s = Surface::from(BSplineSurface::from_nurb(s, false));
        let top: Vec<CPoint> = row
            .iter()
            .map(|p| CPoint::new(p.x, p.y + 2.0, p.z + 4.0, 1.0))
            .collect();
        let rail = cubic(top, u);
        let drifting = uv_segment([0.0, 5.0], [1.0, 5.0 - 1e-9]);
        let (cn, wn, net) = trim_data(&k, &s, &rail, &drifting, [0.0, 1.0]);
        assert_eq!(iso_row_gap_bound(&cn, &wn, &net, [0.0, 1.0], true), None);
    }

    /// #29348: a translated copy of a trim pair reads back the bound proved for the pair, with
    /// no bisection of its own. The pair is a rail along the top row of a net quadratic across
    /// it, under a trim whose `v` drifts off the row: no structure proves it, so the first
    /// bound bisects. Its copies moved by `(0.1, 46.3, -7.7)` and by `(0, 46, 0)` (each control
    /// point rounded, as a move rounds it) are bounded without bisecting, at the first bound
    /// bit for bit, which is at least the gap sampled at equal parameters on each copy. The
    /// copy's bound is the same on a fresh kernel, with nothing kept, and on one that keeps no
    /// memo. A rail a hundredth off
    /// the row, moved the same way, is still turned away.
    #[test]
    fn a_translated_copy_of_a_trim_reads_back_its_proof_without_bisecting() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as NurbSurface;
        let (_, _, row, u) = loft_wall([0.25, 0.625]);
        let pair = |t: [f64; 3], lift: f64| {
            let net: Vec<Vec<CPoint>> = row
                .iter()
                .map(|p| {
                    (0..3)
                        .map(|j| {
                            let (dy, dz) = (f64::from(j), f64::from(j * j));
                            CPoint::new(p.x + t[0], p.y + dy + t[1], p.z + dz + t[2], 1.0)
                        })
                        .collect()
                })
                .collect();
            let s =
                NurbSurface::new(net, 3, 2, u.clone(), vec![3.0, 3.0, 3.0, 5.0, 5.0, 5.0]).unwrap();
            let s = Surface::from(BSplineSurface::from_nurb(s, false));
            let top: Vec<CPoint> = row
                .iter()
                .map(|p| CPoint::new(p.x + t[0], p.y + 2.0 + t[1], p.z + 4.0 + lift + t[2], 1.0))
                .collect();
            (s, cubic(top, u.clone()))
        };
        let drifting = uv_segment([0.0, 5.0], [1.0, 5.0 - 1e-9]);
        let gate = |k: &Kernel, s: &Surface, rail: &Curve| {
            trim_same_parameter_gap_bound_within(
                k,
                s,
                rail,
                &drifting,
                [0.0, 1.0],
                1e-8,
                [1e-5, 1e-5],
                Some(MAX_PIECES),
            )
            .unwrap()
            .unwrap()
        };
        let k = Kernel::default();
        let (s, rail) = pair([0.0; 3], 0.0);
        let before = k.work_counters.same_parameter_bisections();
        let first = gate(&k, &s, &rail);
        assert!(
            k.work_counters.same_parameter_bisections() > before,
            "the pair was proved without a bisection ({first:e}): the test proves nothing"
        );
        assert!(first <= 1e-5, "{first:e}");
        assert!(first >= sampled_same_parameter_gap(&k, &s, &rail, &drifting, [0.0, 1.0]));
        for t in [[0.1, 46.3, -7.7], [0.0, 46.0, 0.0]] {
            let (s, rail) = pair(t, 0.0);
            let before = k.work_counters.same_parameter_bisections();
            let copy = gate(&k, &s, &rail);
            assert_eq!(
                k.work_counters.same_parameter_bisections(),
                before,
                "the copy moved by {t:?} was bisected ({copy:e})"
            );
            assert_eq!(
                copy.to_bits(),
                first.to_bits(),
                "{t:?}: {copy:e} against {first:e}"
            );
            let sampled = sampled_same_parameter_gap(&k, &s, &rail, &drifting, [0.0, 1.0]);
            assert!(
                copy >= sampled,
                "{t:?}: {copy:e} under the sampled {sampled:e}"
            );
            assert_eq!(
                gate(&Kernel::default(), &s, &rail).to_bits(),
                copy.to_bits()
            );
            // (and on a kernel that keeps no memo: the memo changes the work, not the bound)
            let unkept = Kernel {
                memoize_curve_caches: false,
                ..Kernel::default()
            };
            assert_eq!(
                gate(&unkept, &s, &rail).to_bits(),
                copy.to_bits(),
                "{t:?} with no memo"
            );
        }
        // (a rail a hundredth above the row: as far at equal parameters on every copy)
        for t in [[0.0; 3], [0.1, 46.3, -7.7]] {
            let (s, rail) = pair(t, 1e-2);
            assert!(gate(&k, &s, &rail) > 1e-5, "{t:?}");
        }
    }

    /// A translated copy of a fitted trim pair (a trim that runs along its edge on a
    /// correspondence of its own, as the stitch fits one) reads back the bound proved for the
    /// pair, with no bisection of its own, as a same-parameter pair's copy does (#29348). The
    /// pair is the one above, bounded as a fitted pair: its copies moved by `(0.1, 46.3, -7.7)`
    /// and by `(0, 46, 0)` are bounded at the first bound bit for bit, on a fresh kernel and on
    /// one that keeps no memo alike, and a rail a hundredth off the row is still turned away.
    #[test]
    fn a_translated_copy_of_a_fitted_trim_reads_back_its_proof_without_bisecting() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as NurbSurface;
        let (_, _, row, u) = loft_wall([0.25, 0.625]);
        let pair = |t: [f64; 3], lift: f64| {
            let net: Vec<Vec<CPoint>> = row
                .iter()
                .map(|p| {
                    (0..3)
                        .map(|j| {
                            let (dy, dz) = (f64::from(j), f64::from(j * j));
                            CPoint::new(p.x + t[0], p.y + dy + t[1], p.z + dz + t[2], 1.0)
                        })
                        .collect()
                })
                .collect();
            let s =
                NurbSurface::new(net, 3, 2, u.clone(), vec![3.0, 3.0, 3.0, 5.0, 5.0, 5.0]).unwrap();
            let s = Surface::from(BSplineSurface::from_nurb(s, false));
            let top: Vec<CPoint> = row
                .iter()
                .map(|p| CPoint::new(p.x + t[0], p.y + 2.0 + t[1], p.z + 4.0 + lift + t[2], 1.0))
                .collect();
            (s, cubic(top, u.clone()))
        };
        let drifting = uv_segment([0.0, 5.0], [1.0, 5.0 - 1e-9]);
        let gate = |k: &Kernel, s: &Surface, rail: &Curve| {
            trim_image_gap_bound_within(
                k,
                s,
                rail,
                &drifting,
                [0.0, 1.0],
                1e-8,
                [1e-5, 1e-5],
                Some(MAX_PIECES),
            )
            .unwrap()
            .unwrap()
        };
        let k = Kernel::default();
        let (s, rail) = pair([0.0; 3], 0.0);
        let before = k.work_counters.fitted_trim_bisections();
        let first = gate(&k, &s, &rail);
        assert!(
            k.work_counters.fitted_trim_bisections() > before,
            "the pair was proved without a bisection ({first:e}): the test proves nothing"
        );
        assert!(first <= 1e-5, "{first:e}");
        for t in [[0.1, 46.3, -7.7], [0.0, 46.0, 0.0]] {
            let (s, rail) = pair(t, 0.0);
            let before = k.work_counters.fitted_trim_bisections();
            let copy = gate(&k, &s, &rail);
            assert_eq!(
                k.work_counters.fitted_trim_bisections(),
                before,
                "the copy moved by {t:?} was bisected ({copy:e})"
            );
            assert_eq!(
                copy.to_bits(),
                first.to_bits(),
                "{t:?}: {copy:e} against {first:e}"
            );
            assert_eq!(
                gate(&Kernel::default(), &s, &rail).to_bits(),
                copy.to_bits()
            );
            // (and on a kernel that keeps no memo: the memo changes the work, not the bound)
            let unkept = Kernel {
                memoize_curve_caches: false,
                ..Kernel::default()
            };
            assert_eq!(
                gate(&unkept, &s, &rail).to_bits(),
                copy.to_bits(),
                "{t:?} with no memo"
            );
        }
        // (a rail a hundredth above the row is that far from the surface on every copy)
        for t in [[0.0; 3], [0.1, 46.3, -7.7]] {
            let (s, rail) = pair(t, 1e-2);
            assert!(gate(&k, &s, &rail) > 1e-5, "{t:?}");
        }
    }

    /// #22273: a circle split into pieces, as a boolean splits a cylinder's end circle where it
    /// meets the other operand, keeps the structure of the piece of its cylinder's end row each
    /// piece lies on, not of the whole row. Each piece's trim, the iso line along its piece of
    /// the row, is proved within `1e-5` at equal parameters by the control points of the row's
    /// restriction at once: no bisection runs (before, each was bisected down to just under
    /// `1e-5`, about 8 ms a piece), and each bound is at least the gap sampled at equal
    /// parameters. The same pieces under trims slid along the row by a thousandth of it, or
    /// running against it, are as near as sets but far at equal parameters, and their bounds
    /// count it.
    #[test]
    fn the_pieces_of_a_split_circle_are_proved_on_their_pieces_of_the_row_without_bisecting() {
        let (k, s, net, row) = side_row();
        let (u0, u1) = (net.u[0], net.u[net.u.len() - 1]);
        let v1 = net.v[net.v.len() - 1];
        let trim = |a: f64, b: f64, lo: f64, hi: f64| {
            let c = NurbCurve::new(
                vec![CPoint::new(a, v1, 0.0, 1.0), CPoint::new(b, v1, 0.0, 1.0)],
                1,
                vec![lo, lo, hi, hi],
            )
            .unwrap();
            Curve::from(BSplineCurve::from_nurb(c, 2, false))
        };
        let at = |t: f64| u0 + (u1 - u0) * t;
        let bound = |curve: &Curve, trim: &Curve, range: [f64; 2]| {
            trim_same_parameter_gap_bound_within(
                &k,
                &s,
                curve,
                trim,
                range,
                1e-8,
                [1e-5, 1e-5],
                Some(MAX_PIECES),
            )
            .unwrap()
            .unwrap()
        };
        // (the circle cut at 0.401 and 0.901: a piece over two quarters' parts, one across a
        // quarter's end, one within a quarter)
        let mut first = Curve::from(row);
        let mut middle = first.create_by_split_curve(&k, 0.401).unwrap();
        let last = middle.create_by_split_curve(&k, 0.901).unwrap();
        for (piece, range) in [
            (&first, [0.0, 0.401]),
            (&middle, [0.401, 0.901]),
            (&last, [0.901, 1.0]),
        ] {
            let (lo, hi) = (range[0], range[1]);
            let along = trim(at(lo), at(hi), lo, hi);
            let before = k.work_counters.same_parameter_bisections();
            let g = bound(piece, &along, range);
            assert_eq!(
                k.work_counters.same_parameter_bisections(),
                before,
                "the piece over {range:?} was bisected"
            );
            // (the seam snap's reach: [`trim_cap`], #20643)
            assert!(g <= trim_cap(&s), "{range:?}: {g:e}");
            let sampled = sampled_same_parameter_gap(&k, &s, piece, &along, range);
            assert!(
                g >= sampled,
                "{range:?}: {g:e} under the sampled {sampled:e}"
            );
            // (slid along the row, within it, and run against it)
            let slide = if lo == 0.0 { 1e-3 } else { -1e-3 } * (u1 - u0);
            for wrong in [
                trim(at(lo) + slide, at(hi) + slide, lo, hi),
                trim(at(hi), at(lo), lo, hi),
            ] {
                let sampled = sampled_same_parameter_gap(&k, &s, piece, &wrong, range);
                assert!(sampled > 1e-5, "{range:?}: {sampled:e}");
                let g = bound(piece, &wrong, range);
                assert!(
                    g >= sampled,
                    "{range:?}: {g:e} under the sampled {sampled:e}"
                );
            }
        }
    }

    /// A trim along a piece of a row whose ends are a rounding off the row's knots, as a screw
    /// sweep's flank holds one along each half turn beside a cylinder piece (stress corpus
    /// S0252, a modelled M100x6 thread): the quarter of a cylinder's end circle between two of
    /// its row's knots, under the iso line from an ulp before the first knot to an ulp past
    /// the second. It is proved on that piece of the row by its control points at once, the
    /// ends' move counted: at equal parameters and as sets (where the stitch's and a move's
    /// covers ask), no bisection runs, and the bound at equal parameters is at least the gap
    /// sampled there. Cut at the trim's own ends, the piece began and ended with a segment an
    /// ulp wide, its segments no longer faced the circle's, and each trim was bisected down to
    /// just under its tolerance.
    #[test]
    fn a_trim_along_a_piece_of_a_row_a_rounding_off_its_knots_is_proved_on_the_piece() {
        let (k, s, net, row) = side_row();
        let v1 = net.v[net.v.len() - 1];
        // (the row's first two interior knots, and the circle's parameters there: its knots
        // are the row's over the last)
        let mut knots = net.u.clone();
        knots.dedup();
        let (k1, k2, last) = (knots[1], knots[2], knots[knots.len() - 1]);
        let range = [k1 / last, k2 / last];
        let mut piece = Curve::from(row)
            .create_by_split_curve(&k, range[0])
            .unwrap();
        let _rest = piece.create_by_split_curve(&k, range[1]).unwrap();
        let c = NurbCurve::new(
            vec![
                CPoint::new(k1.next_down(), v1, 0.0, 1.0),
                CPoint::new(k2.next_up(), v1, 0.0, 1.0),
            ],
            1,
            vec![range[0], range[0], range[1], range[1]],
        )
        .unwrap();
        let along = Curve::from(BSplineCurve::from_nurb(c, 2, false));
        let (same, fitted) = (
            k.work_counters.same_parameter_bisections(),
            k.work_counters.fitted_trim_bisections(),
        );
        let at_equal = trim_same_parameter_gap_bound_within(
            &k,
            &s,
            &piece,
            &along,
            range,
            1e-8,
            [1e-5, 1e-5],
            Some(MAX_PIECES),
        )
        .unwrap()
        .unwrap();
        let as_sets = trim_image_gap_bound_within(
            &k,
            &s,
            &piece,
            &along,
            range,
            1e-8,
            [1e-5, f64::INFINITY],
            None,
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            (
                k.work_counters.same_parameter_bisections(),
                k.work_counters.fitted_trim_bisections()
            ),
            (same, fitted),
            "a bound was bisected"
        );
        assert!(
            at_equal <= 1e-9 && as_sets <= 1e-9,
            "{at_equal:e}, {as_sets:e}"
        );
        let sampled = sampled_same_parameter_gap(&k, &s, &piece, &along, range);
        assert!(
            at_equal >= sampled,
            "{at_equal:e} under the sampled {sampled:e}"
        );
    }

    /// #22273 review: a trim along a piece of a row that keeps the whole row's structure. The
    /// net is `S(u, v) = (u, v, u²)` over `u` in `[0, 2]`, a chain of two quadratic spans with
    /// unit weights (degree 1 in `v`). The curve is its row at `v = 0.5` restricted to
    /// `[0.5, 1.5]`: still two quadratic spans with unit weights, so the full row's check
    /// ([`iso_row_gap_bound`]) applies. It compares the piece's ends with the row's
    /// (`u = 1.5` against `u = 2`) and gives a bound over 1, while the gap at equal
    /// parameters is 0. The row piece's certificate is tried as well, and the trim is proved
    /// at a rounding with no bisection. A trim slid along the row is still bounded at least
    /// its sampled gap.
    #[test]
    fn a_trim_along_a_piece_of_a_row_with_the_whole_rows_structure_is_proved_on_the_piece() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as NurbSurface;
        let k = Kernel::default();
        // (the Bézier points of `u²` over `[0, 1]` and `[1, 2]`: `a², a b, b²`)
        let xz = [(0.0, 0.0), (0.5, 0.0), (1.0, 1.0), (1.5, 2.0), (2.0, 4.0)];
        let net: Vec<Vec<CPoint>> = xz
            .iter()
            .map(|&(x, z)| {
                [0.0, 1.0]
                    .iter()
                    .map(|&y| CPoint::new(x, y, z, 1.0))
                    .collect()
            })
            .collect();
        let s = NurbSurface::new(
            net,
            2,
            1,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        let s = Surface::from(BSplineSurface::from_nurb(s, false));
        // (the row at `v = 0.5` over `[0.5, 1.0]` and `[1.0, 1.5]`)
        let xz = [
            (0.5, 0.25),
            (0.75, 0.5),
            (1.0, 1.0),
            (1.25, 1.5),
            (1.5, 2.25),
        ];
        let cps = xz
            .iter()
            .map(|&(x, z)| CPoint::new(x, 0.5, z, 1.0))
            .collect();
        let knots = vec![0.5, 0.5, 0.5, 1.0, 1.0, 1.5, 1.5, 1.5];
        let curve = Curve::from(BSplineCurve::from_nurb(
            NurbCurve::new(cps, 2, knots).unwrap(),
            3,
            false,
        ));
        let range = [0.5, 1.5];
        let trim = |a: f64, b: f64| {
            let c = NurbCurve::new(
                vec![CPoint::new(a, 0.5, 0.0, 1.0), CPoint::new(b, 0.5, 0.0, 1.0)],
                1,
                vec![0.5, 0.5, 1.5, 1.5],
            )
            .unwrap();
            Curve::from(BSplineCurve::from_nurb(c, 2, false))
        };
        let bound = |trim: &Curve| {
            trim_same_parameter_gap_bound_within(
                &k,
                &s,
                &curve,
                trim,
                range,
                1e-8,
                [1e-5, 1e-5],
                Some(MAX_PIECES),
            )
            .unwrap()
            .unwrap()
        };
        let along = trim(0.5, 1.5);
        // (the full row's check applies and misses the cutoff)
        let (cn, wn, probed) = trim_data(&k, &s, &curve, &along, range);
        let full = structured_trim_gap_bound_as(&k, &cn, &wn, &probed, range, true)
            .unwrap()
            .unwrap();
        assert!(full > 1.0, "{full:e}");
        let before = k.work_counters.same_parameter_bisections();
        let g = bound(&along);
        assert_eq!(
            k.work_counters.same_parameter_bisections(),
            before,
            "the trim along the piece was bisected"
        );
        assert!(g <= 1e-9, "{g:e}");
        let sampled = sampled_same_parameter_gap(&k, &s, &curve, &along, range);
        assert!(g >= sampled, "{g:e} under the sampled {sampled:e}");
        // (slid along the row by a hundredth: far at equal parameters, and counted)
        let slid = trim(0.51, 1.51);
        let sampled = sampled_same_parameter_gap(&k, &s, &curve, &slid, range);
        assert!(sampled > 1e-5, "{sampled:e}");
        let g = bound(&slid);
        assert!(g >= sampled, "{g:e} under the sampled {sampled:e}");
    }

    #[test]
    fn a_sweep_end_row_proves_the_trim_image_gap_without_bisection() {
        assert_sweep_end_row_proof(5);
        assert_sweep_end_row_proof(1);
    }

    fn assert_sweep_end_row_proof(transverse_degree: usize) {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as NurbSurface;

        let k = Kernel::default();
        let range = [0.0, 1.0];
        let tol = 1e-5;
        let gap = 1.0 / 1_048_576.0;
        let row = [
            (0.0, 0.0),
            (0.125, 0.5),
            (0.5, 0.75),
            (0.875, 0.5),
            (1.0, 0.0),
        ];
        let knots = vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0];
        let net = row
            .iter()
            .map(|&(x, z)| {
                (0..=transverse_degree)
                    .map(|i| {
                        let y = i as f64 / transverse_degree as f64;
                        CPoint::new(x, y, z + y * y, 1.0)
                    })
                    .collect()
            })
            .collect();
        let order = transverse_degree + 1;
        let transverse_knots = [vec![0.0; order], vec![1.0; order]].concat();
        let surface = Surface::from(BSplineSurface::from_nurb(
            NurbSurface::new(net, 3, transverse_degree, knots.clone(), transverse_knots).unwrap(),
            false,
        ));
        // At v = 0 the row has the edge's own basis. The edge is its translation by
        // (0, gap, 0), so the gap is exactly gap at equal parameters and as sets.
        let edge = Curve::from(BSplineCurve::from_nurb(
            NurbCurve::new(
                row.map(|(x, z)| CPoint::new(x, gap, z, 1.0)).to_vec(),
                3,
                knots,
            )
            .unwrap(),
            3,
            false,
        ));
        let trim = Curve::from(BSplineCurve::from_nurb(
            NurbCurve::new(
                vec![
                    CPoint::new(0.0, 0.0, 0.0, 1.0),
                    CPoint::new(1.0, 0.0, 0.0, 1.0),
                ],
                1,
                vec![0.0, 0.0, 1.0, 1.0],
            )
            .unwrap(),
            2,
            false,
        ));
        // The first stitch cover uses the edge tolerance as its target and can leap over
        // the finer bisection. It can still prove a trim whose gap is above that target.
        let bound = trim_image_gap_bound_within_any(
            &k,
            &surface,
            &edge,
            &trim,
            range,
            1e-8,
            [tol, f64::INFINITY],
            None,
            true,
        )
        .unwrap()
        .unwrap();
        assert_eq!(k.work_counters.fitted_trim_bisections(), 0);
        assert!((gap..=gap + 1e-12).contains(&bound), "{bound:e}");
    }

    /// #35880 review: two surfaces with one control net whose stored `u` knots differ by
    /// `2^-45` at a double interior knot. Both borrow their NURB, so `from_nurb` keeps the
    /// knots as given (an owned NURB has close knots made equal). [`Nurbs::of`] groups knots
    /// within the scaled zero, so both give the same net, but only `exact`, stored with the
    /// net's own knots, may use
    /// the end-row proof ([`trim_on_exact_end_row`]). `grouped` alone is bisected. Asked after
    /// `exact`, it gets the bound it gets on a fresh kernel, bit for bit, and runs the same
    /// bisections.
    #[test]
    fn a_grouped_net_does_not_read_back_its_twins_end_row_proof() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as NurbSurface;

        let range = [0.0, 1.0];
        let gap = 1.0 / 1_048_576.0;
        let row = [
            (0.0, 0.0),
            (0.125, 0.5),
            (0.375, 0.75),
            (0.625, 0.75),
            (0.875, 0.5),
            (1.0, 0.0),
        ];
        let knots = |second: f64| vec![0.0, 0.0, 0.0, 0.0, 0.5, second, 1.0, 1.0, 1.0, 1.0];
        let surface = |second: f64| {
            let net = row
                .iter()
                .map(|&(x, z)| {
                    [0.0, 1.0]
                        .iter()
                        .map(|&y| CPoint::new(x, y, z + y * y, 1.0))
                        .collect()
                })
                .collect();
            BSplineSurface::from_nurb(
                NurbSurface::new(net, 3, 1, knots(second), vec![0.0, 0.0, 1.0, 1.0]).unwrap(),
                true,
            )
        };
        let (exact, grouped) = (surface(0.5), surface(0.5 + 1.0 / 35_184_372_088_832.0));
        let stored = |s: &BSplineSurface| s.gw_nurb().map(|n| n.u_knots().to_vec());
        assert_ne!(stored(&exact), stored(&grouped));
        assert_eq!(Nurbs::of(&exact).unwrap(), Nurbs::of(&grouped).unwrap());
        let (exact, grouped) = (Surface::from(exact), Surface::from(grouped));
        let edge = Curve::from(BSplineCurve::from_nurb(
            NurbCurve::new(
                row.map(|(x, z)| CPoint::new(x, gap, z, 1.0)).to_vec(),
                3,
                knots(0.5),
            )
            .unwrap(),
            3,
            false,
        ));
        let trim = Curve::from(BSplineCurve::from_nurb(
            NurbCurve::new(
                vec![
                    CPoint::new(0.0, 0.0, 0.0, 1.0),
                    CPoint::new(1.0, 0.0, 0.0, 1.0),
                ],
                1,
                vec![0.0, 0.0, 1.0, 1.0],
            )
            .unwrap(),
            2,
            false,
        ));
        let bound = |k: &Kernel, surface: &Surface| {
            let before = k.work_counters.fitted_trim_bisections();
            let bound = trim_image_gap_bound_within_any(
                k,
                surface,
                &edge,
                &trim,
                range,
                1e-8,
                [1e-5, f64::INFINITY],
                None,
                true,
            )
            .unwrap();
            (
                bound.map(f64::to_bits),
                k.work_counters.fitted_trim_bisections() - before,
            )
        };
        let alone = bound(&Kernel::default(), &grouped);
        let k = Kernel::default();
        let proved = bound(&k, &exact);
        assert_eq!(proved.1, 0, "the end-row proof bisected");
        assert!(
            alone.1 > 0,
            "the grouped surface was proved without bisection"
        );
        assert!(
            alone.0.is_some_and(|bits| f64::from_bits(bits) >= gap),
            "{alone:?}"
        );
        assert_eq!(
            bound(&k, &grouped),
            alone,
            "the grouped net read back the twin's proof"
        );
    }

    #[test]
    fn affine_row_bound_uses_the_active_degree_one_span() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as NurbSurface;

        let k = Kernel::default();
        let rows = [0.0, 0.5, 1.0]
            .map(|x| {
                [0.0, 0.25, 1.0]
                    .map(|y| CPoint::new(x, y, x * y, 1.0))
                    .to_vec()
            })
            .to_vec();
        let surface = BSplineSurface::from_nurb(
            NurbSurface::new(
                rows,
                2,
                1,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                vec![0.0, 0.0, 0.25, 1.0, 1.0],
            )
            .unwrap(),
            false,
        );
        let rail = |y| {
            let controls = [0.0, 0.5, 1.0].map(|x| CPoint::new(x, y, x * y, 1.0));
            Curve::from(BSplineCurve::from_nurb(
                NurbCurve::new(controls.to_vec(), 2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).unwrap(),
                3,
                false,
            ))
        };
        for y in [0.125, 0.25, 0.5, 1.0] {
            let ends = [Point2::new(0.0, y), Point2::new(1.0, y)];
            let gap =
                |curve: &Curve| affine_row_trim_gap_bound(&k, &surface, curve, ends, [0.0, 1.0]);
            assert!(gap(&rail(y)).unwrap().is_some_and(|bound| bound < 1e-12));
            assert!(gap(&rail(y + 0.125))
                .unwrap()
                .is_some_and(|bound| bound >= 0.125));
        }
    }

    /// #22273 review: the row piece's certificate polls the kernel's cancel token as it works
    /// through the row, and a cancellation there is the kernel's cancelled status, not a
    /// missing bound. On a piece of a split circle, the certificate alone polls, and a token
    /// cancelled from any of its polls cancels it. The whole same-parameter bound, whose answer
    /// is that certificate, is cancelled from each of its polls too, and answers one poll
    /// later.
    #[test]
    fn a_cancellation_during_the_row_piece_certificate_cancels_the_bound() {
        use crate::kernel::CancelToken;
        let (k0, s, net, row) = side_row();
        let (u0, u1) = (net.u[0], net.u[net.u.len() - 1]);
        let v1 = net.v[net.v.len() - 1];
        let at = |t: f64| u0 + (u1 - u0) * t;
        // (the circle's piece over `[0.401, 0.901]`)
        let mut piece = Curve::from(row).create_by_split_curve(&k0, 0.401).unwrap();
        let _last = piece.create_by_split_curve(&k0, 0.901).unwrap();
        let range = [0.401, 0.901];
        let c = NurbCurve::new(
            vec![
                CPoint::new(at(range[0]), v1, 0.0, 1.0),
                CPoint::new(at(range[1]), v1, 0.0, 1.0),
            ],
            1,
            vec![range[0], range[0], range[1], range[1]],
        )
        .unwrap();
        let along = Curve::from(BSplineCurve::from_nurb(c, 2, false));
        let (cn, wn, probed) = trim_data(&k0, &s, &piece, &along, range);
        let with = |token: CancelToken| {
            let mut k = Kernel::default();
            k.set_cancel_token(token);
            k
        };
        let cancelled = |r: &Result<Option<f64>>| matches!(r, Err(e) if e.is_cancelled());
        // (the certificate on its own)
        let counting = CancelToken::after_polls(u64::MAX);
        let k = with(counting.clone());
        let g = row_piece_trim_gap_bound(&k, &cn, &wn, &probed, range).unwrap();
        assert!(g.is_some_and(|g| g <= 1e-9), "{g:?}");
        let polls = counting.polls().unwrap();
        assert!(polls >= 2, "{polls} polls");
        for n in 1..=polls {
            let k = with(CancelToken::after_polls(n));
            let r = row_piece_trim_gap_bound(&k, &cn, &wn, &probed, range);
            assert!(cancelled(&r), "cancelled from poll {n} of {polls}: {r:?}");
        }
        // (the whole bound, answered by the certificate with no bisection)
        let gate = |k: &Kernel| {
            trim_same_parameter_gap_bound_within(
                k,
                &s,
                &piece,
                &along,
                range,
                1e-8,
                [1e-5, 1e-5],
                Some(MAX_PIECES),
            )
        };
        let counting = CancelToken::after_polls(u64::MAX);
        let k = with(counting.clone());
        let g = gate(&k).unwrap();
        assert!(g.is_some_and(|g| g <= 1e-9), "{g:?}");
        assert_eq!(k.work_counters.same_parameter_bisections(), 0);
        let total = counting.polls().unwrap();
        assert!(total >= polls, "{total} polls, the certificate's {polls}");
        for n in 1..=total {
            let r = gate(&with(CancelToken::after_polls(n)));
            assert!(cancelled(&r), "cancelled from poll {n} of {total}: {r:?}");
        }
        let r = gate(&with(CancelToken::after_polls(total + 1)));
        assert!(
            r.as_ref().is_ok_and(|g| g.is_some_and(|g| g <= 1e-9)),
            "{r:?}"
        );
    }

    /// #20373: the same side with `u` and `v` swapped (as the stitch's orientation leaves an
    /// extrude's side: degree 1 in `u`, the circle along `v`), with the trim's coordinates
    /// swapped, is the same surface under the same trim, and its iso trim gets the same bound
    /// bit for bit, whole and halfway; a trim that is not along the swapped side still shows
    /// its gap where it lies in the swapped net.
    #[test]
    fn a_circles_iso_trim_on_its_swapped_cylinder_gets_the_same_bound() {
        let (k, s, net, row) = side_row();
        let (u0, u1) = (net.u[0], net.u[net.u.len() - 1]);
        let v1 = net.v[net.v.len() - 1];
        let curve = Curve::from(row);
        for end in [u1, 0.5 * u1] {
            let trim = iso_trim(u0, end, v1);
            let (cn, wn, probed) = trim_data(&k, &s, &curve, &trim, [0.0, 1.0]);
            let g = structured_trim_gap_bound(&cn, &wn, &probed, [0.0, 1.0]).unwrap();
            let (swapped, sw) = swapped_uv(&k, &probed, &wn).unwrap().unwrap();
            assert_eq!((swapped.p, swapped.q), (probed.q, probed.p));
            let h = structured_trim_gap_bound(&cn, &sw, &swapped, [0.0, 1.0]).unwrap();
            assert_eq!(g.to_bits(), h.to_bits());
            // (the unswapped trim on the swapped net runs across its circle, not along it. The
            // whole turn ends at `u1`, the circle's length, past the swapped net's `u` end, the
            // side's height 50: left to the bisection. Half the turn lies in the swapped net:
            // the composition bounds it on the union of its breakpoints and the row's
            // (#24801), at least its gap)
            assert!(
                swapped.u[swapped.u.len() - 1] < u1 && 0.5 * u1 < swapped.u[swapped.u.len() - 1]
            );
            let x = structured_trim_gap_bound(&cn, &wn, &swapped, [0.0, 1.0]);
            if end == u1 {
                assert_eq!(x, None);
            } else {
                let x = x.unwrap();
                let seen = sampled_data_gap(&cn, &wn, &swapped, [0.0, 1.0], 1000);
                assert!(seen > 1e-5 && x >= seen, "{x:e} against {seen:e}");
            }
        }
    }

    /// #20373: no pass-over. A curve moved off the cylinder's side (one control point 1e-3
    /// out along z), or a cap trim moved off its circle (one point 1e-3 of the UV domain
    /// along u), still shows its gap through the structured bound, above `1e-5`.
    #[test]
    fn a_structured_trim_bound_still_sees_a_moved_curve_or_trim() {
        use crate::surface::surface::SurfaceKind;
        let (k, s, net, row) = side_row();
        let (u0, u1) = (net.u[0], net.u[net.u.len() - 1]);
        let v1 = net.v[net.v.len() - 1];
        let trim = iso_trim(u0, u1, v1);
        let (cn, wn, probed) = trim_data(&k, &s, &Curve::from(row), &trim, [0.0, 1.0]);
        let moved = Curve::from(moved(&cn, 1e-3));
        let (mn, _, _) = trim_data(&k, &s, &moved, &trim, [0.0, 1.0]);
        let g = structured_trim_gap_bound(&mn, &wn, &probed, [0.0, 1.0]).unwrap();
        assert!(g >= 1e-3, "{g:e}");
        let (k, trims) = cylinder_trims();
        let mut seen = false;
        for (s, curve, trim, range) in &trims {
            if !matches!(s.kind(), SurfaceKind::Plane(_)) {
                continue;
            }
            let (cn, wn, net) = trim_data(&k, s, curve, trim, *range);
            if structured_trim_gap_bound(&cn, &wn, &net, *range).is_none() {
                continue;
            }
            seen = true;
            let du = 1e-3 * (net.u[net.u.len() - 1] - net.u[0]);
            let mut off = wn.clone();
            off.pw[4] += du * off.pw[7];
            let g = structured_trim_gap_bound(&cn, &off, &net, *range);
            assert!(g.is_some_and(|g| g > 1e-5), "{g:?}");
            // (weights not the curve's: not the plane's case; the composed one (#22930)
            // bounds the trim at equal parameters, and sees its gap)
            let mut w = wn.clone();
            let last = w.pw.len() - 1;
            w.pw[last] *= 2.0;
            let g = structured_trim_gap_bound(&cn, &w, &net, *range);
            assert!(g.is_none_or(|g| g > 1e-5), "{g:?}");
            assert_eq!(
                structured_trim_gap_bound(&cn, &wn, &net, [range[0], range[0]]),
                None
            );
        }
        assert!(seen);
    }

    /// An offset face over a net extended past its natural domain (#18219, the hood's
    /// thickened faces): the base is the plane `z = 0.3 x + 0.2 y`, its `u` direction degree
    /// 1 with knots at the extension's joins (`0` and `1`, C^0 by count, straight in fact),
    /// offset by `d`. The trim crosses the join `u = 1` at a slant of `1e-13` (as the hood's
    /// trims run along it, crossing it by rounding), its curve the image lifted `lift` along
    /// the plane's normal, so the gap is `lift` exactly. The bound encloses the offset from
    /// its base's net, takes the part of a box past the join as an overshoot (the join is
    /// crossed at every depth), and closes: at least `lift` and within twice the bisection's
    /// closing fraction of it. Before #18219 an offset face had no bound at all.
    #[test]
    fn an_offset_trim_along_its_nets_join_is_bounded_by_its_distance() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as NurbSurface;
        use crate::surface::offset_surface::OffsetSurface;
        let k = Kernel::default();
        let (e, d, lift) = (0.02, -2.0, 1.0e-4);
        let z = |x: f64, y: f64| 0.3 * x + 0.2 * y;
        let net: Vec<Vec<CPoint>> = [-e, 0.0, 1.0, 1.0 + e]
            .iter()
            .map(|&x| {
                [0.0, 1.0]
                    .iter()
                    .map(|&y| CPoint::new(x, y, z(x, y), NOW))
                    .collect()
            })
            .collect();
        let base = NurbSurface::new(
            net,
            1,
            1,
            vec![-e, -e, 0.0, 1.0, 1.0 + e, 1.0 + e],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        let base = Surface::from(BSplineSurface::from_nurb(base, false));
        let surface = Surface::from(OffsetSurface::new(&k, d, base, true, 0).unwrap());
        let n = Point3::new(-0.3, -0.2, 1.0);
        let n = n * (1.0 / n.length());
        let (a, b) = ([1.0 - 1.0e-13, 0.1], [1.0 + 1.0e-13, 0.9]);
        let on = |f: [f64; 2]| surface.evaluate_point(&k, Point2::new(f[0], f[1])).unwrap();
        // (the offset is a plane parallel to the base: `n` is its normal too)
        let uv = |f: [f64; 2]| Point3::new(f[0], f[1], 0.0);
        let trim = Top::curve(&[uv(a), uv(b)], 1, vec![0.0, 0.0, 1.0, 1.0], true);
        let curve = Top::curve(
            &[on(a) + n * lift, on(b) + n * lift],
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            false,
        );
        let g = trim_image_gap_bound(&k, &surface, &curve, &trim, [0.0, 1.0], 1e-9)
            .unwrap()
            .expect("the offset face's trim is enclosed");
        assert!(
            g >= lift && g <= lift * (1.0 + 2.0 * CLOSE_RELATIVE) + 1.0e-12,
            "{g:e} against {lift:e}"
        );
        // a box whose part past the join `u = 1` runs on past the net's end `1 + e`: the
        // end's part would continue the last span while the part past the join continues
        // the one before it, so the continued surface would jump at the end (#18219 review)
        let probes = [Point2::new(0.5, 0.5)];
        let net = NetSurface::of_exact(&k, &surface, &probes)
            .unwrap()
            .unwrap();
        let box_at = |hi: f64| V3 {
            x: Ivl::new(0.5, hi),
            y: Ivl::new(0.4, 0.6),
            z: Ivl::from(0.0),
        };
        assert!(net.partials(&[box_at(1.0 + 0.5 * e)], 1, 1).is_ok());
        assert!(net.partials(&[box_at(1.0 + 1.5 * e)], 1, 1).is_err());
    }

    /// The bound is to the image `S(W)` itself, not only to the surface's closure (#18219
    /// review), end to end: the base is flat for `u <= 1` and past it (degree 1
    /// in `u`, a C^0 join) tilts by `+10` degrees at `v = 0` and `v = 1` but by `-10`
    /// degrees at `v = 1/2` (its far row quadratic in `v`), offset by `d = 5`. The trim is at
    /// `u = 1.0005`, just past the join, at both ends and at `v* = 1/2` (an interior point of
    /// the one piece), and dips to about `0.97` between. Its curve is the flat sheet's plane
    /// continued, moved so it meets the image at the first end (and nearly at the other):
    /// `C = S~(W) + D`. Over the part past the join `g = C - S(W)` is `D - e` with
    /// `e = S(W) - S~(W)` the offset's jump, `+e` at the ends and nearly `-e` at `v*`, so the
    /// gap there is near `2 |e|` while the ends' gap is near 0: the bound must cover it. (Here the jump's enclosure over the
    /// piece's wide `v` range is loose enough that one `sup |e|` would too; the slack itself
    /// is checked against twice the jump where its enclosure is tight, in
    /// `an_offset_across_its_bases_kink_has_twice_its_jump_in_the_slack`.)
    #[test]
    fn a_trim_past_its_bases_kink_is_bounded_to_its_image_point() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as NurbSurface;
        use crate::surface::offset_surface::OffsetSurface;
        let k = Kernel::default();
        let (tilt, d) = (det::tan(10.0_f64.to_radians()), 5.0);
        let rows = [
            [[0.0, 0.0, 0.0], [0.0, 0.5, 0.0], [0.0, 1.0, 0.0]],
            [[1.0, 0.0, 0.0], [1.0, 0.5, 0.0], [1.0, 1.0, 0.0]],
            [[2.0, 0.0, tilt], [2.0, 0.5, -3.0 * tilt], [2.0, 1.0, tilt]],
        ];
        let net: Vec<Vec<CPoint>> = rows
            .iter()
            .map(|r| {
                r.iter()
                    .map(|&[x, y, z]| CPoint::new(x, y, z, NOW))
                    .collect()
            })
            .collect();
        let base = NurbSurface::new(
            net,
            1,
            2,
            vec![0.0, 0.0, 1.0, 2.0, 2.0],
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        )
        .unwrap();
        let base = Surface::from(BSplineSurface::from_nurb(base, false));
        let surface = Surface::from(OffsetSurface::new(&k, d, base, true, 0).unwrap());
        let s_at = |u: f64, v: f64| surface.evaluate_point(&k, Point2::new(u, v)).unwrap();
        let flat = |u: f64, v: f64| Point3::new(u, v, d);
        // the tilt at v* is the other way: the jump there is nearly opposite the ends'
        let (e_end, e_mid) = (
            s_at(1.0005, 0.0) - flat(1.0005, 0.0),
            s_at(1.0005, 0.5) - flat(1.0005, 0.5),
        );
        assert!(e_end.dot(e_mid) < 0.0, "{e_end:?} {e_mid:?}");
        let us = [1.0005, 1.0005, 0.97, 1.0005, 1.0005, 0.97, 1.0005, 1.0005];
        let vs = [0.0, 0.1, 0.25, 0.45, 0.55, 0.75, 0.9, 1.0];
        let knots = vec![
            0.0,
            0.0,
            0.0,
            1.0 / 6.0,
            2.0 / 6.0,
            0.5,
            4.0 / 6.0,
            5.0 / 6.0,
            1.0,
            1.0,
            1.0,
        ];
        let trim_pts: Vec<Point3> = us
            .iter()
            .zip(vs)
            .map(|(&u, v)| Point3::new(u, v, 0.0))
            .collect();
        let curve_pts: Vec<Point3> = us
            .iter()
            .zip(vs)
            .map(|(&u, v)| flat(u, v) + e_end)
            .collect();
        let trim = Top::curve(&trim_pts, 2, knots.clone(), true);
        let curve = Top::curve(&curve_pts, 2, knots, false);
        let (cn, wn) = (
            NurbsCurve::of(curve.b_spline_base().unwrap()).unwrap(),
            NurbsCurve::of(trim.b_spline_base().unwrap()).unwrap(),
        );
        // the gap to the image point, sampled; at v* it is near twice the jump
        let mut gap = 0.0_f64;
        for i in 0..=1000 {
            let t = f64::from(i) / 1000.0;
            let w = trim.evaluate_point(&k, t).unwrap();
            gap = gap.max((curve.evaluate_point(&k, t).unwrap() - s_at(w.x, w.y)).length());
        }
        let w_mid = trim.evaluate_point(&k, 0.5).unwrap();
        assert!(w_mid.x > 1.0 && (w_mid.y - 0.5).abs() < 1e-12, "{w_mid:?}");
        assert!(
            gap > 1.5 * e_end.length(),
            "{gap:e} against {:e}",
            e_end.length()
        );
        let probes = [Point2::new(0.5, 0.5), Point2::new(1.5, 0.5)];
        let net = NetSurface::of_exact(&k, &surface, &probes)
            .unwrap()
            .unwrap();
        let (ends, rest) = piece_bound(&cn, &wn, &net, 0.0, 1.0)
            .unwrap()
            .expect("the piece is enclosed");
        assert!(ends + rest >= gap, "{ends:e} + {rest:e} against {gap:e}");
    }

    /// A short part past a low knot line holding another knot (#18219 review): a cubic
    /// net with a C^0 line at `1` and a simple knot at `1.01`. The short part `[1, 1.02]`
    /// would be two spans of the surface while its jump is enclosed on one, so it is not
    /// taken; `[1, 1.005]` is one span and is.
    #[test]
    fn a_short_part_past_a_low_line_is_one_span() {
        let knots = [
            0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.01, 1.5, 2.0, 2.0, 2.0, 2.0,
        ];
        let n = knots.len() - 4;
        assert!(past_one_low_line(&knots, 3, n, 0.95, 1.02, 1, 0.1).is_none());
        let (cuts, sliver, lower) = past_one_low_line(&knots, 3, n, 0.95, 1.005, 1, 0.1).unwrap();
        assert!(!lower && (sliver - 0.005).abs() < 1e-15, "{cuts:?}");
    }

    /// An offset across a real kink of its base (#18219 review): the base is flat for
    /// `u <= 1` and at 45 degrees past it (degree 1, a C^0 join), offset by `d = 0.5`, so
    /// the offset's two sheets do not meet at the join. The trim dips twice from
    /// `u = 1.02` to `0.92` and back while `v` runs on; its curve is the flat sheet's
    /// plane continued, `Q~(W)`, moved by `D = Q_tilted(1.02, v) - Q~(1.02, v)`, so it lies
    /// on the tilted sheet where the trim is at 1.02 and runs `0.1` short of it, parallel
    /// to the flat sheet's plane, at each dip. A box across the join with its short part
    /// past it takes the flat sheet's polynomial continued there; were the offset's jump
    /// between the two not added, the bound would come out near the short part's slack
    /// (about 0.02) where the curve's distance to the surface is at least the smaller of
    /// its distances to the two sheets' planes at a dip (about 0.07). Any bound given is at
    /// least that; the slack assertion is the enclosure's proof, the end-to-end check only
    /// applies when a bound is given.
    #[test]
    fn an_offset_across_its_bases_kink_is_never_bounded_below_its_distance() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as NurbSurface;
        use crate::surface::offset_surface::OffsetSurface;
        let k = Kernel::default();
        let (c, sn, d) = (
            std::f64::consts::FRAC_1_SQRT_2,
            std::f64::consts::FRAC_1_SQRT_2,
            0.5,
        );
        let net: Vec<Vec<CPoint>> = [[0.0, 0.0], [1.0, 0.0], [1.0 + c, sn]]
            .iter()
            .map(|&[x, z]| {
                [0.0, 1.0]
                    .iter()
                    .map(|&y| CPoint::new(x, y, z, NOW))
                    .collect()
            })
            .collect();
        let base = NurbSurface::new(
            net,
            1,
            1,
            vec![0.0, 0.0, 1.0, 2.0, 2.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        let base = Surface::from(BSplineSurface::from_nurb(base, false));
        let surface = Surface::from(OffsetSurface::new(&k, d, base, true, 0).unwrap());
        // the tilted sheet at u = 1.02 and the flat sheet's plane continued there
        let tilted = Point3::new(1.0 + 0.02 * c - d * sn, 0.0, 0.02 * sn + d * c);
        let flat = Point3::new(1.02, 0.0, d);
        let shift = tilted - flat;
        assert!(
            (surface.evaluate_point(&k, Point2::new(1.02, 0.0)).unwrap() - tilted).length() < 1e-12
        );
        let us = [1.02, 0.82, 1.02, 0.82, 1.02];
        let vs = [0.1, 0.3, 0.5, 0.7, 0.9];
        let knots = vec![0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0];
        let trim_pts: Vec<Point3> = us
            .iter()
            .zip(vs)
            .map(|(&u, v)| Point3::new(u, v, 0.0))
            .collect();
        let curve_pts: Vec<Point3> = us
            .iter()
            .zip(vs)
            .map(|(&u, v)| Point3::new(u, v, d) + shift)
            .collect();
        let trim = Top::curve(&trim_pts, 2, knots.clone(), true);
        let curve = Top::curve(&curve_pts, 2, knots, false);
        // at the first dip (t = 0.25, u = 0.92): its distances to the two sheets' planes
        let dip = curve.evaluate_point(&k, 0.25).unwrap();
        let n_tilted = Point3::new(-sn, 0.0, c);
        let to_tilted = (dip - tilted).dot(n_tilted).abs();
        let to_flat = (dip.z - d).abs();
        let lower = to_tilted.min(to_flat);
        assert!(lower > 0.06, "{lower:e}");
        // the enclosure itself: a box across the join whose upper part (0.02 of 0.1) is
        // past it takes the flat sheet's polynomial there, and its slack covers the
        // surface's own distance from that polynomial over the part (the sheets' jump), as
        // the bound's argument needs; without the jump it would be the overshoot's alone
        let probes = [Point2::new(0.5, 0.5), Point2::new(1.5, 0.5)];
        let net = NetSurface::of_exact(&k, &surface, &probes)
            .unwrap()
            .unwrap();
        let w = V3 {
            x: Ivl::new(0.92, 1.02),
            y: Ivl::new(0.4, 0.6),
            z: Ivl::from(0.0),
        };
        let (_, slack) = net.partials(&[w], 2, 1).unwrap();
        let jump = (surface.evaluate_point(&k, Point2::new(1.02, 0.5)).unwrap()
            - Point3::new(1.02, 0.5, d))
        .length();
        assert!(slack >= jump && jump > 0.3, "{slack:e} against {jump:e}");
        if let Some(g) =
            trim_image_gap_bound(&k, &surface, &curve, &trim, [0.0, 1.0], 1e-9).unwrap()
        {
            assert!(g >= lower, "{g:e} against at least {lower:e}");
        }
    }

    /// The jump's deviation from its chord along a piece reaches twice its size (#18219
    /// review): one way at a piece's ends, the other way at a point between, as
    /// where the base's kink tilts one way at the ends' `v` and the other at that point's.
    /// The bound to the image point `S(W)` (`g = g~ - e`, `e = S(W) - S~(W)`) needs
    /// `|e - ℓe| <= 2 sup |e|` on top of the ends' gap and the term, so the slack holds twice
    /// the jump: the flat-and-45-degree kink at `u = 1` offset by `0.5`, a box whose upper
    /// part `[1, 1.02]` is past it, where the jump's enclosure is tight (it is the same all
    /// along `v`). Without the second `J` the slack is about `0.41` against `0.77`.
    #[test]
    fn an_offset_across_its_bases_kink_has_twice_its_jump_in_the_slack() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as NurbSurface;
        use crate::surface::offset_surface::OffsetSurface;
        let k = Kernel::default();
        let (c, sn, d) = (
            std::f64::consts::FRAC_1_SQRT_2,
            std::f64::consts::FRAC_1_SQRT_2,
            0.5,
        );
        let net: Vec<Vec<CPoint>> = [[0.0, 0.0], [1.0, 0.0], [1.0 + c, sn]]
            .iter()
            .map(|&[x, z]| {
                [0.0, 1.0]
                    .iter()
                    .map(|&y| CPoint::new(x, y, z, NOW))
                    .collect()
            })
            .collect();
        let base = NurbSurface::new(
            net,
            1,
            1,
            vec![0.0, 0.0, 1.0, 2.0, 2.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        let base = Surface::from(BSplineSurface::from_nurb(base, false));
        let surface = Surface::from(OffsetSurface::new(&k, d, base, true, 0).unwrap());
        let probes = [Point2::new(0.5, 0.5), Point2::new(1.5, 0.5)];
        let net = NetSurface::of_exact(&k, &surface, &probes)
            .unwrap()
            .unwrap();
        let w = V3 {
            x: Ivl::new(0.92, 1.02),
            y: Ivl::new(0.4, 0.6),
            z: Ivl::from(0.0),
        };
        let jump = (0..=20)
            .map(|i| 1.0 + 0.001 * f64::from(i))
            .map(|u| {
                (surface.evaluate_point(&k, Point2::new(u, 0.5)).unwrap() - Point3::new(u, 0.5, d))
                    .length()
            })
            .fold(0.0_f64, f64::max);
        assert!(jump > 0.38, "{jump:e}");
        for (lk, continuity) in [(1, 0), (2, 1)] {
            let (_, slack) = net.partials(&[w], lk, continuity).unwrap();
            assert!(slack >= 2.0 * jump, "{slack:e} against twice {jump:e}");
        }
    }

    /// #23139: a join the net is smooth across has no jump to add. The base is
    /// `z = (x^2 / 4) (1 + y^2)` over `x` in `[0, 2]`, `y` in `[0, 1]`: two cubic Bézier
    /// pieces in `u` (a triple knot at `u = 1`: continuous by count only, one polynomial in
    /// fact), quadratic in `v`, offset by `0.5`. A box across the join with `1e-11` of it
    /// past the line, as a trim along the line crosses it by rounding, has that overshoot
    /// in its slack and nothing else: the overshoot times the offset's first partials,
    /// which are under 2 there (`|S_u| < 1.2`, the offset adding less than `0.5` times a
    /// curvature under 1) and enclosed under 10, so the slack is under `1e-10`, whether the
    /// box is `1/32` long or a half. The two sides enclosed apart differ by their
    /// enclosures' widths over the part's length along the line (`v` in `[0.4, 0.6]`):
    /// that gave a slack of `5e-2` here, and kept every piece of a trim along such a line
    /// open.
    #[test]
    fn an_offset_box_across_a_smooth_join_has_only_its_overshoot_in_the_slack() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as NurbSurface;
        use crate::surface::offset_surface::OffsetSurface;
        let k = Kernel::default();
        let third = 1.0 / 3.0;
        let columns = [
            [0.0, 0.0],
            [third, 0.0],
            [2.0 * third, 1.0 / 12.0],
            [1.0, 0.25],
            [4.0 * third, 5.0 / 12.0],
            [5.0 * third, 2.0 * third],
            [2.0, 1.0],
        ];
        let net: Vec<Vec<CPoint>> = columns
            .iter()
            .map(|&[x, z]| {
                [[0.0, 1.0], [0.5, 1.0], [1.0, 2.0]]
                    .iter()
                    .map(|&[y, g]| CPoint::new(x, y, z * g, NOW))
                    .collect()
            })
            .collect();
        let base = NurbSurface::new(
            net,
            3,
            2,
            vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0],
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        )
        .unwrap();
        let base = Surface::from(BSplineSurface::from_nurb(base, false));
        let surface = Surface::from(OffsetSurface::new(&k, 0.5, base, true, 0).unwrap());
        let probes = [Point2::new(0.5, 0.5), Point2::new(1.5, 0.5)];
        let net = NetSurface::of_exact(&k, &surface, &probes)
            .unwrap()
            .unwrap();
        for length in [1.0 / 32.0, 0.5] {
            let w = V3 {
                x: Ivl::new(1.0 - length, 1.0 + 1.0e-11),
                y: Ivl::new(0.4, 0.6),
                z: Ivl::from(0.0),
            };
            let (_, slack) = net.partials(&[w], 2, 1).unwrap();
            assert!(slack > 0.0 && slack < 1.0e-10, "{slack:e} over {length}");
        }
    }

    /// A quarter of a cone about `z` (radius `10 + 2.5 v`, height `10 v`, `v` in `[0, 2]`):
    /// rational of degree 2 around it (`u` in `[0, 1]`), and of degree 2 along it in two
    /// Bézier pieces, a double knot at `v = 1` (C^0 by count, one polynomial in fact: the
    /// rows are at the knots' averages, so the net is linear along `v`). With it, its
    /// circle at `v = 1` as a curve over `[0, 1]` (the net's row there), and a cubic trim
    /// along that circle, `u = t`, whose `v` control values are `1 + off - 1e-11` and
    /// `1 + off + 1e-11` in turn: with `off = 0` it crosses the join in every span of its
    /// knots, as a trim along a face's boundary crosses the join there by rounding; with
    /// `off = 3e-11` or `-3e-11` it runs beside the join.
    fn cone_with_a_trim_along_its_join(off: f64) -> (Kernel, Surface, Curve, Curve) {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as NurbSurface;
        let k = Kernel::default();
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let around = [[1.0, 0.0, 1.0], [1.0, 1.0, w], [0.0, 1.0, 1.0]];
        let at = |[x, y, w]: [f64; 3], v: f64| {
            let r = 10.0 + 2.5 * v;
            CPoint::new(w * r * x, w * r * y, w * 10.0 * v, w)
        };
        let net: Vec<Vec<CPoint>> = around
            .iter()
            .map(|&c| (0..5).map(|j| at(c, 0.5 * f64::from(j))).collect())
            .collect();
        let cone = NurbSurface::new(
            net,
            2,
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0],
        )
        .unwrap();
        let surface = Surface::from(BSplineSurface::from_nurb(cone, false));
        let circle = NurbCurve::new(
            around.iter().map(|&c| at(c, 1.0)).collect(),
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        )
        .unwrap();
        let curve = Curve::from(BSplineCurve::from_nurb(circle, 3, false));
        let mut knots = vec![0.0; 4];
        knots.extend((1..8).map(|i| 0.125 * f64::from(i)));
        knots.extend([1.0; 4]);
        // (`u` at the knots' averages: the cubic is `u = t`)
        let points: Vec<Point3> = (0..11)
            .map(|i| {
                let u = (knots[i + 1] + knots[i + 2] + knots[i + 3]) / 3.0;
                let side = if i % 2 == 0 { -1.0e-11 } else { 1.0e-11 };
                Point3::new(u, 1.0 + off + side, 0.0)
            })
            .collect();
        let trim = Top::curve(&points, 3, knots, true);
        (k, surface, curve, trim)
    }

    /// tangency-labs/solidcraft#25065: a piece of a trim along a join of a plain net (not
    /// an offset) that is smooth in fact is bounded as a piece beside the join. The cone
    /// of `cone_with_a_trim_along_its_join` is one polynomial across `v = 1`, so the same
    /// trim `3e-11` to either side of the join has the same `g = C - S(W)` to within the
    /// cone's slope (under 11) times the move, and its pieces take the second-order term
    /// `h^2 / 8 sup |g''|`. The trim across the join takes it on one side's polynomial
    /// continued over the sliver past the line, plus the sliver's slack: its width (under
    /// `2.1e-11`) times the first partials, and twice the net's jump there, which is at
    /// most that width times the two sides' partials' difference
    /// ([`NetSurface::continuous_jump`]): under `1e-8` in all, whatever the piece's
    /// length. Before, such a piece took the first-order bound `h sup |g'|` over the two
    /// sides' partials hulled, 27 to 31 times the second-order term here at `h = 1/8` and
    /// 1,800 to 2,000 times it at `h = 1/512`: a trim along a shelled round's end was cut
    /// into 26,430 pieces for a distance of `7.6e-7` at a tolerance of `4e-5`.
    #[test]
    fn a_piece_of_a_trim_along_a_smooth_join_of_a_plain_net_is_bounded_as_one_beside_it() {
        let (k, surface, curve, across) = cone_with_a_trim_along_its_join(0.0);
        let above = cone_with_a_trim_along_its_join(3.0e-11).3;
        let below = cone_with_a_trim_along_its_join(-3.0e-11).3;
        let data = |c: &Curve| NurbsCurve::of(c.b_spline_base().unwrap()).unwrap();
        let (cn, wn) = (data(&curve), data(&across));
        let (wa, wb) = (data(&above), data(&below));
        let probes = [Point2::new(0.5, 0.5), Point2::new(0.5, 1.5)];
        let net = NetSurface::of_exact(&k, &surface, &probes)
            .unwrap()
            .unwrap();
        assert!(net.offset.is_none());
        let mut crossed = 0;
        for cuts in [8_u32, 32, 128, 512] {
            let h = 1.0 / f64::from(cuts);
            for i in (cuts / 8)..(cuts - cuts / 8) {
                let (a, b) = (f64::from(i) * h, f64::from(i + 1) * h);
                let v = uv_derivs_over(&wn, Ivl::new(a, b), 0).unwrap()[0].y;
                if !(v.lo < 1.0 && 1.0 < v.hi) {
                    continue;
                }
                crossed += 1;
                let (ends, rest) = piece_bound(&cn, &wn, &net, a, b)
                    .unwrap()
                    .expect("the piece across the join is enclosed");
                let beside = [&wa, &wb].map(|w| {
                    piece_bound(&cn, w, &net, a, b)
                        .unwrap()
                        .expect("the piece beside the join is enclosed")
                        .1
                });
                let most = beside[0].max(beside[1]);
                assert!(
                    rest <= most * (1.0 + 1.0e-6) + 1.0e-8,
                    "[{a}, {b}]: {rest:e} across the join against {most:e} beside it"
                );
                // and the bound holds: the trim's image is within the cone's slope times
                // its wobble of the circle
                let mut sampled = 0.0_f64;
                for j in 0..=16 {
                    let t = a + (b - a) * f64::from(j) / 16.0;
                    let uv = across.evaluate_point(&k, t).unwrap();
                    let on = surface.evaluate_point(&k, Point2::new(uv.x, uv.y)).unwrap();
                    sampled = sampled.max((on - curve.evaluate_point(&k, t).unwrap()).length());
                }
                assert!(
                    sampled <= ends + rest,
                    "{sampled:e} against {ends:e} + {rest:e}"
                );
            }
        }
        assert!(crossed >= 30, "{crossed} pieces across the join");
        // the box across the join by a sliver, a thirty-second of the range long or half
        // of it: the slack is the sliver's
        for length in [1.0 / 32.0, 0.5] {
            let w = V3 {
                x: Ivl::new(0.25, 0.25 + length),
                y: Ivl::new(1.0 - 1.0e-11, 1.0 + 1.0e-11),
                z: Ivl::from(0.0),
            };
            assert!(net.partials(&[w], 2, 1).is_err());
            let (_, slack) = net.partials_along_line(&[w], false).unwrap();
            assert!(slack > 0.0 && slack < 1.0e-8, "{slack:e} over {length}");
        }
    }

    /// tangency-labs/solidcraft#25065, the bisection: the trim across the join of
    /// `cone_with_a_trim_along_its_join` is proved at equal parameters in as many pieces
    /// as the same trim beside the join, to the same bound: 4,064 pieces each, where the
    /// trim across the join took 5,246. (The counts are the pieces the bisection
    /// evaluates, [`crate::kernel::WorkCounters::trim_bisection_pieces`].)
    #[test]
    fn a_trim_along_a_smooth_join_of_a_plain_net_is_proved_in_the_pieces_of_one_beside_it() {
        let run = |off: f64| {
            let (k, surface, curve, trim) = cone_with_a_trim_along_its_join(off);
            let bound = trim_same_parameter_gap_bound_within(
                &k,
                &surface,
                &curve,
                &trim,
                [0.125, 0.875],
                1.0e-9,
                [f64::NEG_INFINITY, f64::INFINITY],
                None,
            )
            .unwrap()
            .expect("the trim is enclosed");
            // (a pair that is not proved comes back as an infinite bound, not as `None`)
            assert!(
                bound.is_finite(),
                "the trim {off:e} off the join is not proved"
            );
            (bound, k.work_counters.trim_bisection_pieces())
        };
        let (across, pieces) = run(0.0);
        let (beside, beside_pieces) = run(3.0e-11);
        assert!(
            pieces <= beside_pieces + beside_pieces / 8,
            "{pieces} pieces across the join against {beside_pieces} beside it"
        );
        assert!(across <= beside + 1.0e-8, "{across:e} against {beside:e}");
    }

    /// A box whose upper end lies on its base's kink (#20544 review): the surface's value
    /// there is the next span's (the evaluator takes the span the knot starts), the tilted
    /// sheet's, `0.5 / sqrt(2)` high where the flat sheet's is `0.5`. The point values over
    /// `u` in `[31/32, 1]` hold it, and with the first partials (the flat sheet's polynomial
    /// over the box) the slack holds twice the jump at the end, as for a part past the line.
    #[test]
    fn an_offset_box_ending_on_its_bases_kink_holds_the_next_sheets_end() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as NurbSurface;
        use crate::surface::offset_surface::OffsetSurface;
        let k = Kernel::default();
        let (c, sn, d) = (
            std::f64::consts::FRAC_1_SQRT_2,
            std::f64::consts::FRAC_1_SQRT_2,
            0.5,
        );
        let net: Vec<Vec<CPoint>> = [[0.0, 0.0], [1.0, 0.0], [1.0 + c, sn]]
            .iter()
            .map(|&[x, z]| {
                [0.0, 1.0]
                    .iter()
                    .map(|&y| CPoint::new(x, y, z, NOW))
                    .collect()
            })
            .collect();
        let base = NurbSurface::new(
            net,
            1,
            1,
            vec![0.0, 0.0, 1.0, 2.0, 2.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        let base = Surface::from(BSplineSurface::from_nurb(base, false));
        let surface = Surface::from(OffsetSurface::new(&k, d, base, true, 0).unwrap());
        let probes = [Point2::new(0.5, 0.5), Point2::new(1.5, 0.5)];
        let net = NetSurface::of_exact(&k, &surface, &probes)
            .unwrap()
            .unwrap();
        let w = V3 {
            x: Ivl::new(31.0 / 32.0, 1.0),
            y: Ivl::new(0.4, 0.6),
            z: Ivl::from(0.0),
        };
        let end = surface.evaluate_point(&k, Point2::new(1.0, 0.5)).unwrap();
        assert!((end.z - d * c).abs() < 1e-12, "{end:?}");
        let (p, _) = net.partials(&[w], 0, 0).unwrap();
        let v = p.at(0, 0);
        assert!(
            v.x.lo <= end.x && end.x <= v.x.hi && v.z.lo <= end.z && end.z <= v.z.hi,
            "{v:?} against {end:?}"
        );
        let jump = (end - Point3::new(1.0, 0.5, d)).length();
        assert!(jump > 0.38, "{jump:e}");
        for (lk, continuity) in [(1, 0), (2, 1)] {
            let (_, slack) = net.partials(&[w], lk, continuity).unwrap();
            assert!(slack >= 2.0 * jump, "{slack:e} against twice {jump:e}");
        }
    }

    /// Constant-`u` degree-1 ruling trims on a ruled NURBS net (`q == 1` and swapped `p == 1`)
    /// are bounded analytically by [`iso_ruling_gap_bound`] without bisection, on both full
    /// intervals and sub-intervals, and reject unequal `v`-row weights or slanted trims.
    #[test]
    fn iso_ruling_trim_on_cylinder_net_is_bounded_without_bisection() {
        let (_, trims) = cylinder_trims();
        let k = Kernel::default();
        // Extract the exact cylinder net from the cylinder side face.
        let cylinder_net = trims
            .iter()
            .find_map(|(s, curve, trim, range)| {
                matches!(s.kind(), crate::surface::surface::SurfaceKind::Cone(_))
                    .then(|| trim_data(&k, s, curve, trim, *range).2)
            })
            .expect("cylinder side net");
        let (u0, u1) = (
            *cylinder_net.u.get(cylinder_net.p).unwrap(),
            *cylinder_net.u.get(cylinder_net.nu).unwrap(),
        );
        let (v0, v1) = (
            *cylinder_net.v.first().unwrap(),
            *cylinder_net.v.last().unwrap(),
        );
        let u_mid = 0.5 * (u0 + u1);
        // Evaluate exact ruling endpoints via `NetSurface`.
        let cyl_surf = trims
            .iter()
            .find_map(|(s, _, _, _)| {
                matches!(s.kind(), crate::surface::surface::SurfaceKind::Cone(_)).then_some(s)
            })
            .unwrap();
        let p_a = cyl_surf.evaluate_point(&k, Point2::new(u_mid, v0)).unwrap();
        let p_b = cyl_surf.evaluate_point(&k, Point2::new(u_mid, v1)).unwrap();

        let make_line = |a: [f64; 3], b: [f64; 3], t0: f64, t1: f64| NurbsCurve {
            p: 1,
            n: 2,
            u: vec![t0, t0, t1, t1],
            pw: vec![a[0], a[1], a[2], 1.0, b[0], b[1], b[2], 1.0],
        };
        let cn = make_line([p_a.x, p_a.y, p_a.z], [p_b.x, p_b.y, p_b.z], 0.0, 1.0);
        let wn = make_line([u_mid, v0, 0.0], [u_mid, v1, 0.0], 0.0, 1.0);

        // Full interval, exact ruling: near-zero certified bound.
        let g = structured_trim_gap_bound(&cn, &wn, &cylinder_net, [0.0, 1.0]).unwrap();
        assert!(g <= 1.0e-12, "exact cylinder ruling bound too loose: {g:e}");

        // Sub-interval `[0.25, 0.75]` on the same line: still exact.
        let g_sub = structured_trim_gap_bound(&cn, &wn, &cylinder_net, [0.25, 0.75]).unwrap();
        assert!(
            g_sub <= 1.0e-12,
            "sub-interval ruling bound too loose: {g_sub:e}"
        );

        // Perturbed endpoint by `delta = 2e-4` along x: bound covers `delta` tightly.
        let delta = 2.0e-4;
        let cn_off = make_line(
            [p_a.x + delta, p_a.y, p_a.z],
            [p_b.x, p_b.y, p_b.z],
            0.0,
            1.0,
        );
        let g_off = structured_trim_gap_bound(&cn_off, &wn, &cylinder_net, [0.0, 1.0]).unwrap();
        assert!(
            g_off >= delta && g_off <= delta + 1.0e-11,
            "perturbed ruling bound {g_off:e} vs {delta:e}"
        );

        // Swapped `(u, v)` net (`net.p == 1`) with matching swapped trim gives the same bound.
        let (swap_net, swap_wn) = swapped_uv(&Kernel::default(), &cylinder_net, &wn)
            .unwrap()
            .unwrap();
        let g_swap = structured_trim_gap_bound(&cn_off, &swap_wn, &swap_net, [0.0, 1.0]).unwrap();
        assert!(
            g_swap >= delta && g_swap <= delta + 1.0e-11,
            "swapped ruling bound {g_swap:e} vs {delta:e}"
        );

        // Slanted trim (`u_a != u_b`) is not a ruling: the ruling case returns `None`. The
        // composed case (#22930) still bounds it, at least the gap at its first point.
        let wn_slant = make_line([u0, v0, 0.0], [u_mid, v1, 0.0], 0.0, 1.0);
        assert_eq!(
            iso_ruling_gap_bound(&cn, &wn_slant, &cylinder_net, [0.0, 1.0]),
            None
        );
        let first = (p_a - cyl_surf.evaluate_point(&k, Point2::new(u0, v0)).unwrap()).length();
        let g_slant = structured_trim_gap_bound(&cn, &wn_slant, &cylinder_net, [0.0, 1.0]);
        assert!(
            g_slant.is_none_or(|g| g >= first),
            "slanted trim bound {g_slant:?} below its first point's gap {first:e}"
        );

        // Unequal weights along `v` breaks affinity in `v`: the ruling case returns `None`.
        let mut bad_net = cylinder_net.clone();
        bad_net.pw[7] *= 1.5;
        assert_eq!(iso_ruling_gap_bound(&cn, &wn, &bad_net, [0.0, 1.0]), None);
    }

    /// A bisection told the bounds its caller has no use for ([`NoUse`]) gives the caller the
    /// number the whole one gives, bit for bit: the bound where it is at most `past`, and only
    /// that it is above it otherwise, whichever way the gap swings, whether the end values of
    /// the first pieces are looked at beforehand, and with first pieces cut at corners. The
    /// smaller of two passes' bounds is then the same, the second stopped past the first's. It
    /// never bounds more pieces, and one end value past `past` among the first pieces' spares
    /// them all.
    #[test]
    fn a_bisection_stopped_past_the_use_of_its_bound_changes_no_bound_used() {
        let profiles: [fn(f64) -> f64; 4] = [
            |t| 0.5 + 0.25 * t,
            |t| {
                if (0.703..=0.704).contains(&t) {
                    1.0
                } else {
                    0.5
                }
            },
            |t| 0.75 - 1.0e-4 * det::sin(40.0 * t),
            |_| 0.75,
        ];
        let cuts: Vec<f64> = (1..100).map(|i| f64::from(i) / 100.0 + 1.0e-7).collect();
        let (mut stopped, mut same) = (0, 0);
        for profile in profiles {
            // (a term each half has an eighth of, more on the right of the range)
            let run = |corners: &[f64], enough: f64, no_use: Option<NoUse>| {
                let mut end = |t: f64| -> Result<Option<f64>> { Ok(Some(profile(t))) };
                bisect_core_with(
                    [0.0, 1.0],
                    32,
                    corners,
                    1.0e-3,
                    1.0e-6,
                    [enough, f64::INFINITY],
                    None,
                    false,
                    false,
                    |a, b| {
                        let h = b - a;
                        let term = 900.0 * (1.0 + a) * h * h * h;
                        let ends = profile(a).max(profile(b));
                        Ok(Some(PieceBound::exact(ends, term)))
                    },
                    Some(&mut end),
                    None,
                    None,
                    no_use,
                )
                .unwrap()
            };
            for enough in [0.4, 0.6, 0.751, 1.5] {
                let mut found: Option<f64> = None;
                for corners in [&[][..], &cuts[..]] {
                    let (whole, all) = run(corners, enough, None);
                    let BisectOutcome::Proved(whole) = whole else {
                        panic!("{whole:?}");
                    };
                    let pasts = [whole, next_down(whole), enough, 0.6, 2.0];
                    for past in pasts.into_iter().chain(found) {
                        for look_first in [false, true] {
                            let (got, pieces) =
                                run(corners, enough, Some(NoUse { past, look_first }));
                            if whole <= past {
                                same += 1;
                                assert!(
                                    matches!(got, BisectOutcome::Proved(g) if g.to_bits() == whole.to_bits()),
                                    "{got:?} for {whole:e}, {past:e}"
                                );
                                assert_eq!(pieces, all);
                            } else {
                                stopped += 1;
                                assert_eq!(got, BisectOutcome::ExceedsOver, "{whole:e} {past:e}");
                                assert!(pieces <= all, "{pieces} of {all}");
                                if look_first && past < 0.5 {
                                    assert_eq!(pieces, 0);
                                }
                            }
                        }
                    }
                    found = Some(found.map_or(whole, |f| f.min(whole)));
                }
            }
        }
        assert!(stopped > 50 && same > 50, "{stopped} stopped, {same} not");
    }

    /// The bound of a trim off its edge is the one the whole bisections give, bit for bit, where
    /// the pair moved onto the grid is given up once it is past the cutoffs, and the later
    /// passes once they are past the bound found ([`NoUse`]). The trims leave a sphere's
    /// parallel in their middle, by more and by less than the cutoff, on the edge's parameter
    /// and on one of their own, beside the origin and far from it, with and without a budget of
    /// pieces and a finite `over`, bounded as fitted trims and at equal parameters.
    ///
    /// Where the pair is moved onto the grid and its trim is off its edge by more than the
    /// cutoff, none of the moved pair's pieces is made, and no more of the pair's own than
    /// before. A trim within the cutoff may still have no bound (its budget of pieces runs out,
    /// or a piece is not enclosed): nothing shows such a pair past the cutoff, so there is
    /// nothing to stop its bisection at. (Far from the origin the
    /// coordinates round by more than the grid's step allows, so there is no moved pair.)
    #[test]
    fn a_trims_bound_is_that_of_the_whole_bisections() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::math::Vec3;
        use crate::nurbs::b_spline_surface::SurfParamType;
        use crate::surface::sphere::Sphere;

        let (mut past, mut within) = (0, 0);
        let mut spared = 0;
        for (at, budgets) in [
            (Point3::new(0.0, 0.0, 0.0), &[None, Some(512)][..]),
            (Point3::new(540_010.0, 6_580_005.0, 10.0), &[None][..]),
        ] {
            let place = Axis2Placement::new(at, Vec3::X, Vec3::Y);
            let sphere = Sphere::create_canonical(&Kernel::default(), &place, 4.0).unwrap();
            let curve = sphere
                .create_iso_parametric_curve(&Kernel::default(), SurfParamType::V, 0.5, None, true)
                .unwrap()
                .curve;
            let surface = Surface::from(sphere);
            for (middle, off) in [(0.5, 1e-4), (0.48, 1e-4), (0.5, 1e-7), (0.48, 1e-7)] {
                let points = [[0.0, 0.5], [middle, 0.5 + off], [1.0, 0.5]];
                let uv = Curve::from(
                    BSplineCurve::from_data(
                        2,
                        2,
                        5,
                        2,
                        &points.map(|[u, v]| CPoint::new(u, v, 0.0, NOW)),
                        &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                    )
                    .unwrap(),
                );
                for &budget in budgets {
                    for limits in [[1e-5, f64::INFINITY], [1e-5, 1e-3], [1e-5, 1e-5]] {
                        for correspondence in
                            [Correspondence::Fitted, Correspondence::SameParameter]
                        {
                            let run = |to_the_end: bool| {
                                let k = Kernel {
                                    memoize_curve_caches: false,
                                    ..Kernel::default()
                                };
                                let mut pair = TrimPair::of(&k, &surface, &curve, &uv, [0.0, 1.0])
                                    .unwrap()
                                    .unwrap();
                                pair.to_the_end = to_the_end;
                                let window = nurbs_uv_box(&pair.wn);
                                let off = bisection_residual(&k, &surface, &pair.net, window)
                                    .unwrap()
                                    .unwrap();
                                let bound = |pair: &TrimPair| {
                                    let before = k.work_counters.trim_bisection_pieces();
                                    let outcome = bound_trim_pair(
                                        &k,
                                        &surface,
                                        &curve,
                                        &uv,
                                        [0.0, 1.0],
                                        1e-8,
                                        limits,
                                        budget,
                                        correspondence,
                                        false,
                                        true,
                                        false,
                                        false,
                                        false,
                                        None,
                                        pair,
                                    )
                                    .unwrap();
                                    let made = k.work_counters.trim_bisection_pieces() - before;
                                    (outcome, made)
                                };
                                let whole = bound(&pair);
                                // (the moved pair's among them, bounded on its own)
                                (whole, pair.on_grid(limits[0], off).map(|m| bound(&m)))
                            };
                            let ((whole, all), whole_moved) = run(true);
                            let ((got, pieces), got_moved) = run(false);
                            // (more than the cutoff off its edge at the middle of the range, an
                            // end of the first pieces: the trim leaves the parallel by some 4e-4
                            // there, or runs along it, but not at the edge's speed)
                            let fitted = correspondence == Correspondence::Fitted;
                            let off_edge = off > 1e-6 || (!fitted && middle < 0.5);
                            let case = format!(
                                "at {at:?}, middle {middle}, off {off:e}, budget {budget:?}, \
                                 limits {limits:?}, fitted {fitted}, off its edge {off_edge}: \
                                 {got:?} in {pieces} pieces, moved {got_moved:?}; whole \
                                 {whole:?} in {all}, moved {whole_moved:?}"
                            );
                            assert_eq!(
                                got.to_certificate().to_bits(),
                                whole.to_certificate().to_bits(),
                                "{case}"
                            );
                            assert!(pieces <= all, "{case}");
                            if matches!(whole, TrimBoundOutcome::Proved(g) if g <= limits[0]) {
                                assert!(!off_edge, "{case}");
                                within += 1;
                                continue;
                            }
                            past += 1;
                            assert_eq!(whole_moved.is_some(), got_moved.is_some(), "{case}");
                            let (Some((unstopped, all_moved)), Some((_, moved))) =
                                (whole_moved, got_moved)
                            else {
                                continue;
                            };
                            assert!(moved <= all_moved, "{case}");
                            assert!(pieces + (all_moved - moved) <= all, "{case}");
                            if off_edge {
                                spared += 1;
                                assert!(all_moved > 0 && moved == 0, "{case}");
                            } else {
                                assert!(
                                    matches!(
                                        unstopped,
                                        TrimBoundOutcome::BudgetStopped
                                            | TrimBoundOutcome::Unproved
                                    ),
                                    "{case}"
                                );
                            }
                        }
                    }
                }
            }
        }
        assert!(past > 10 && within > 10, "{past} past, {within} within");
        // (beside the origin: the two trims well off it, with two budgets, three limits and both
        // correspondences, and the slower one of the others at equal parameters)
        assert_eq!(spared, 2 * 2 * 3 * 2 + 2 * 3, "{spared} spared of {past}");
    }

    /// Even with `budget == None`, [`bisect`] stops immediately with `Some(INFINITY)` as soon
    /// as any piece's endpoint gap exceeds `over`, without subdividing it further.
    #[test]
    fn bisect_without_budget_stops_at_once_when_ends_exceed_over() {
        let mut evals = 0usize;
        let res = bisect(
            [0.0, 1.0],
            4,
            &[],
            0.0,
            1.0e-13,
            [0.0, 1.0],
            None,
            |_a, _b| {
                evals += 1;
                // Huge unclosed slack so without the early `p.ends > over` cutoff it would
                // bisect deeply before closing.
                Ok(PieceBound::with(2.0, Ivl::from(100.0), 0.0))
            },
        )
        .unwrap();
        assert_eq!(res, Some(f64::INFINITY));
        assert_eq!(
            evals, 1,
            "should return on the very first piece, got {evals}"
        );
    }

    /// #22037: `cylinder.smb`'s cap 1 (a bilinear B-spline patch over the circle's bounding
    /// square, `u` in `[-5, 5]`, `v` in `[-10, 0]`), its edge 0 (a radius-5 circle of four
    /// rational quadratic quarters) and its UV trim, as the file stores them.
    fn flat_bspline_cap() -> (Kernel, Surface, Curve, Curve, [f64; 2]) {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as NurbSurface;
        let k = Kernel::default();
        let net = vec![
            vec![
                CPoint::new(0.0, 4.999999999999999, -5.0, NOW),
                CPoint::new(0.0, 4.999999999999999, 5.0, NOW),
            ],
            vec![
                CPoint::new(0.0, -5.000000000000001, -5.0, NOW),
                CPoint::new(0.0, -5.000000000000001, 5.0, NOW),
            ],
        ];
        let surface = NurbSurface::new(
            net,
            1,
            1,
            vec![-4.999999999999999, -4.999999999999999, 5.0, 5.0],
            vec![-10.0, -10.0, 0.0, 0.0],
        )
        .unwrap();
        let surface = Surface::from(BSplineSurface::from_nurb(surface, false));
        let knots = vec![
            0.0,
            0.0,
            0.0,
            7.653668647301794,
            7.653668647301794,
            15.30733729460359,
            15.30733729460359,
            22.96100594190538,
            22.96100594190538,
            30.61467458920718,
            30.61467458920718,
            30.61467458920718,
        ];
        let c = |x: f64, y: f64, z: f64, w: f64| CPoint::new(x, y, z, w);
        let curve = vec![
            c(0.0, 0.0, 5.0, 1.0),
            c(
                0.0,
                -3.5355339059327373,
                3.5355339059327378,
                std::f64::consts::FRAC_1_SQRT_2,
            ),
            c(0.0, -5.0, 0.0000000000000014, 1.0),
            c(
                0.0,
                -3.5355339059327373,
                -3.535533905932736,
                0.7071067811865475,
            ),
            c(0.0, -0.0000000000000008, -4.999999999999998, 1.0),
            c(
                0.0,
                3.535533905932737,
                -3.535533905932737,
                0.7071067811865475,
            ),
            c(0.0, 4.999999999999999, 0.0000000000000006, 1.0),
            c(
                0.0,
                3.535533905932737,
                3.535533905932737,
                0.7071067811865475,
            ),
            c(0.0, 0.0, 5.0, 1.0),
        ];
        let curve = NurbCurve::new(curve, 2, knots.clone()).unwrap();
        let curve = Curve::from(BSplineCurve::from_nurb(curve, 3, false));
        let trim = vec![
            c(0.0, 0.0, 0.0, 1.0),
            c(
                3.5355339059327373,
                0.0,
                0.0,
                std::f64::consts::FRAC_1_SQRT_2,
            ),
            c(5.0, -4.999999999999998, 0.0, 1.0),
            c(
                3.5355339059327373,
                -7.071067811865474,
                0.0,
                0.7071067811865475,
            ),
            c(0.0000000000000008, -9.999999999999998, 0.0, 1.0),
            c(
                -3.535533905932737,
                -7.071067811865475,
                0.0,
                0.7071067811865475,
            ),
            c(-4.999999999999999, -4.999999999999999, 0.0, 1.0),
            c(
                -3.535533905932737,
                -0.0000000000000006,
                0.0,
                0.7071067811865475,
            ),
            c(0.0, 0.0, 0.0, 1.0),
        ];
        let trim = NurbCurve::new(trim, 2, knots).unwrap();
        let trim = Curve::from(BSplineCurve::from_nurb(trim, 2, false));
        (k, surface, curve, trim, [0.0, 30.61467458920718])
    }

    /// #22037: the circle trims of `cylinder.smb`'s flat B-spline cap are bounded below the
    /// bisection's floor, at least their sampled distance. The trim is tangent to the patch's
    /// four sides; its UV box over a piece, enclosed from the origin, ran past the side at
    /// `(0, -10)` by about `0.76 h` (the rational quotient's widening, first order in the
    /// piece), and that overshoot is the slack the bisection adds: it shrank only as fast as
    /// the pieces, and the pieces about each tangency ran out with the bound at `0.097` for
    /// the whole circle, `7.2e-4` for a quarter and no bound at all at equal parameters. Each
    /// piece closes once its second term with the slack is at most the floor `1e-7`, so the
    /// bound is at most the floor plus the largest end value (about `2e-13` here): `2e-7`.
    #[test]
    fn a_circle_trim_tangent_to_its_patchs_sides_is_bounded_below_the_floor() {
        let (k, s, curve, trim, range) = flat_bspline_cap();
        let knots = [
            range[0],
            7.653668647301794,
            15.30733729460359,
            22.96100594190538,
            range[1],
        ];
        let mut ranges = vec![range];
        ranges.extend(knots.windows(2).map(|w| [w[0], w[1]]));
        for r in ranges {
            let mut sampled = 0.0_f64;
            for i in 0..=1000 {
                let t = r[0] + (r[1] - r[0]) * f64::from(i) / 1000.0;
                let uv = trim.evaluate_point(&k, t).unwrap();
                let on = s.evaluate_point(&k, Point2::new(uv.x, uv.y)).unwrap();
                sampled = sampled.max((on - curve.evaluate_point(&k, t).unwrap()).length());
            }
            let image = trim_image_gap_bound(&k, &s, &curve, &trim, r, 1e-7)
                .unwrap()
                .unwrap();
            let same = trim_same_parameter_gap_bound_within(
                &k,
                &s,
                &curve,
                &trim,
                r,
                1e-7,
                [f64::NEG_INFINITY, f64::INFINITY],
                None,
            )
            .unwrap()
            .unwrap();
            for g in [image, same] {
                assert!(
                    sampled <= g && g <= 2e-7,
                    "{r:?}: {g:e} against {sampled:e}"
                );
            }
        }
    }

    /// #22037: the trim's UV box over a piece `h = 1.9e-3` long from its tangency with the
    /// patch's side `v = -10` (the knot `15.307...`, where `v' = 0`): enclosed from the
    /// origin it runs past the side by more than `0.5 h`; about the piece's middle
    /// ([`uv_derivs_over`]) by at most the curve's second-order term, `|v''| h^2 / 4` with
    /// `|v''|` about `0.2` (the UV circle of radius 5 at about unit speed), below `h^2`. The
    /// true trim stays within the side there (its control points do, and it is their convex
    /// combination), so either box holds it.
    #[test]
    fn a_trims_box_runs_past_the_side_it_touches_by_second_order() {
        let (_, _, _, trim, range) = flat_bspline_cap();
        let (wn, _) = exact_curve_data(&trim, true).unwrap().unwrap();
        let a = 15.30733729460359;
        let h = range[1] / 16384.0;
        let span = Ivl::new(a, a + h);
        let past = |w: &[V3<Ivl>]| (-10.0 - w[0].y.lo).max(0.0);
        let plain = past(&curve_derivs_over(&wn, span, 2, None).unwrap());
        let about = past(&uv_derivs_over(&wn, span, 2).unwrap());
        assert!(plain > 0.5 * h, "{plain:e} at h {h:e}");
        assert!(about <= h * h, "{about:e} at h {h:e}");
    }

    /// #22820: `end_row` recognizes interior `C^0` knot rows of exact multiplicity `q`
    /// (such as a canonical sphere's equator at `v = 0.5`) as well as clamped end rows, while
    /// refusing simple interior knots where the surface does not interpolate a single row.
    #[test]
    fn end_row_finds_interior_c0_equator_of_sphere() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::surface::sphere::Sphere;

        let k = Kernel::default();
        let sphere = Sphere::create_canonical(&k, &Axis2Placement::IDENTITY, 120.0).unwrap();
        let net = Nurbs::of(sphere.base().base()).unwrap();
        assert_eq!(net.q, 2);
        assert_eq!(net.nv, 5);
        // Clamped south pole (v = 0), interior double-knot equator (v = 0.5), clamped north pole (v = 1).
        let south = end_row(&net, 0.0).unwrap();
        let equator = end_row(&net, 0.5).unwrap();
        let north = end_row(&net, 1.0).unwrap();
        assert_eq!(south, (0..net.nu).map(|j| j * net.nv).collect::<Vec<_>>());
        assert_eq!(
            equator,
            (0..net.nu).map(|j| j * net.nv + 2).collect::<Vec<_>>()
        );
        assert_eq!(
            north,
            (0..net.nu).map(|j| j * net.nv + 4).collect::<Vec<_>>()
        );
        assert!(end_row(&net, 0.25).is_none());
        assert!(end_row(&net, 0.75).is_none());

        // Simple interior knot (multiplicity 1 < q = 2): not an interpolated control-point row.
        let simple_v = Nurbs {
            p: 1,
            q: 2,
            nu: 2,
            nv: 4,
            u: vec![0.0, 0.0, 1.0, 1.0],
            v: vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0],
            pw: vec![0.0; 2 * 4 * 4],
        };
        assert!(end_row(&simple_v, 0.5).is_none());
    }

    /// #22820: `pure_nurbs_flags` accepts NURBS-evaluated analytic surfaces (`Sphere`) and
    /// curves (`Ellipse`), so the kernel's certificates keep sphere/ellipse move bounds across moves.
    #[test]
    fn pure_nurbs_flags_accepts_sphere_and_ellipse() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::nurbs::b_spline_surface::SurfParamType;
        use crate::surface::sphere::Sphere;

        let k = Kernel::default();
        let sphere = Sphere::create_canonical(&k, &Axis2Placement::IDENTITY, 120.0).unwrap();
        let iso = sphere
            .create_iso_parametric_curve(&k, SurfParamType::V, 0.5, None, true)
            .unwrap();
        let surface = Surface::from(sphere);
        let curve = iso.curve;
        let uv = Curve::from(
            BSplineCurve::create_line_segment(
                2,
                Point3::new(0.0, 0.5, 0.0),
                Point3::new(1.0, 0.5, 0.0),
            )
            .unwrap(),
        );
        assert!(pure_nurbs_flags(&surface, &curve, &uv).is_some());
    }

    /// #22467: `curve_derivs_over_centred` keeps rational curve derivative enclosures narrow
    /// far from the origin (`x = 2000`), matching `x = 0` instead of inflating by `|x| / r`.
    #[test]
    fn curve_derivs_over_centred_stays_narrow_far_from_origin() {
        use crate::curve::arc::ArcDefinition;
        use crate::curve::ellipse::Ellipse;
        use crate::math::Vec3;

        let k = Kernel::default();
        let make_arc = |x0: f64| {
            let def = ArcDefinition {
                centre: Point3::new(x0, 0.0, 0.0),
                axis: Vec3::Z,
                reference: Vec3::X,
                radius: 4.0,
                start: 0.0,
                end: std::f64::consts::FRAC_PI_2,
            };
            let el = Ellipse::arc(&k, &def).unwrap();
            NurbsCurve::of(el.base()).unwrap()
        };
        let near = make_arc(0.0);
        let far = make_arc(2000.0);
        let s = Ivl::new(0.25, 0.5);

        let d_near = curve_derivs_over_centred(&near, s, 2, None).unwrap();
        let d_far = curve_derivs_over_centred(&far, s, 2, None).unwrap();
        let d_far_plain = curve_derivs_over(&far, s, 2, None).unwrap();

        let width_x = |d: &[V3<Ivl>], order: usize| d[order].x.hi - d[order].x.lo;
        assert!(
            width_x(&d_far, 2) <= width_x(&d_near, 2) * 1.05 + 1e-12,
            "far centred C'' width {} vs near {}",
            width_x(&d_far, 2),
            width_x(&d_near, 2),
        );
        assert!(
            width_x(&d_far_plain, 2) > width_x(&d_far, 2) * 100.0,
            "expected uncentred C'' ({}) to be >100x wider than centred ({})",
            width_x(&d_far_plain, 2),
            width_x(&d_far, 2),
        );

        // Soundness check: centred intervals enclose point evaluations across `s`.
        for i in 0..=8 {
            let t = s.lo + (s.hi - s.lo) * f64::from(i) / 8.0;
            let pt = curve_derivs_over(&far, Ivl::from(t), 2, None).unwrap();
            for order in 0..=2 {
                assert!(d_far[order].x.lo <= pt[order].x.lo && pt[order].x.hi <= d_far[order].x.hi);
                assert!(d_far[order].y.lo <= pt[order].y.lo && pt[order].y.hi <= d_far[order].y.hi);
                assert!(d_far[order].z.lo <= pt[order].z.lo && pt[order].z.hi <= d_far[order].z.hi);
            }
        }
    }

    /// #22467: centred rational partials and curve derivatives let `bisected_surface_gap_bound`
    /// close a far-origin (`x = 2000`) rational arc/cylinder pair in the same piece count as at
    /// `x = 0` without exhausting `MAX_PIECES` before `recentred_retry`, and
    /// `trim_image_gap_bound_within_any` closes a `(p=2, q=2)` sphere end-row/equator trim at
    /// `x = 2000` within `1e-5`.
    #[test]
    fn far_origin_centred_gap_bounds_match_origin_pieces() {
        use crate::curve::arc::ArcDefinition;
        use crate::curve::ellipse::Ellipse;
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::math::Vec3;
        use crate::nurbs::b_spline_surface::SurfParamType;
        use crate::surface::cone::Cone;
        use crate::surface::sphere::Sphere;

        let k = Kernel::default();
        let run_cyl = |x0: f64| -> (f64, usize) {
            let place = Axis2Placement::new(Point3::new(x0, 0.0, 0.0), Vec3::X, Vec3::Y);
            let cyl = Surface::from(Cone::create_canonical_cylinder(&k, &place, 4.0).unwrap());
            let dom = cyl.natural_uv_domain_with_nurb(&k).unwrap();
            let def = ArcDefinition {
                centre: Point3::new(x0, 0.0, 0.5),
                axis: Vec3::Z,
                reference: Vec3::X,
                radius: 4.0,
                start: 0.0,
                end: std::f64::consts::FRAC_PI_2,
            };
            let arc = Ellipse::arc(&k, &def).unwrap();
            let ivl = arc.base().natural_interval();
            let pieces = Cell::new(0);
            let bound = bisected_surface_gap_bound(
                &k,
                &cyl,
                &dom,
                arc.base(),
                [ivl.min(), ivl.max()],
                1e-9,
                [1e-5, f64::INFINITY],
                &pieces,
                false,
                false,
                false,
            )
            .unwrap()
            .unwrap();
            (bound, pieces.get())
        };
        let (b_near, p_near) = run_cyl(0.0);
        let (b_far, p_far) = run_cyl(2000.0);
        assert!(b_near <= 1e-5, "near bound {b_near:e}");
        assert!(b_far <= 1e-5, "far bound {b_far:e}");
        assert!(
            p_far <= p_near + 8,
            "far cylinder gap bound evaluated {p_far} pieces vs near {p_near}",
        );

        // `(p = 2, q = 2)` rational sphere equator trim at `x = 2000` via `trim_image_gap_bound_within_any`.
        let place = Axis2Placement::new(Point3::new(2000.0, 0.0, 0.0), Vec3::X, Vec3::Y);
        let sphere = Sphere::create_canonical(&k, &place, 4.0).unwrap();
        let iso = sphere
            .create_iso_parametric_curve(&k, SurfParamType::V, 0.5, None, true)
            .unwrap();
        let surface = Surface::from(sphere);
        let curve = iso.curve;
        let uv = Curve::from(
            BSplineCurve::create_line_segment(
                2,
                Point3::new(0.0, 0.5, 0.0),
                Point3::new(1.0, 0.5, 0.0),
            )
            .unwrap(),
        );
        let bound = trim_image_gap_bound_within_any(
            &k,
            &surface,
            &curve,
            &uv,
            [0.0, 1.0],
            1e-8,
            [1e-5, f64::INFINITY],
            None,
            false,
        )
        .unwrap()
        .unwrap();
        assert!(bound <= 1e-5, "far sphere iso trim bound {bound:e}");
    }

    /// A same-parameter gap costs about as many pieces a pass at site coordinates as at the
    /// origin: a cylinder's circle against a trim of 48 chords that leaves it by more than
    /// `enough`, so the bisection has to bound the gap itself. Uncentred, the pieces of the far pair stop
    /// closing with their length and the bisection runs to [`MAX_PIECES`].
    #[test]
    fn a_same_parameter_gap_far_from_the_origin_takes_the_pieces_it_takes_beside_it() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::math::Vec3;
        use crate::nurbs::b_spline_surface::SurfParamType;
        use crate::surface::sphere::Sphere;

        let measure = |centre: Point3| -> (f64, f64, u64) {
            let k = Kernel::default();
            let place = Axis2Placement::new(centre, Vec3::X, Vec3::Y);
            let sphere = Sphere::create_canonical(&k, &place, 0.1).unwrap();
            let curve = sphere
                .create_iso_parametric_curve(&k, SurfParamType::V, 0.5, None, true)
                .unwrap()
                .curve;
            let surface = Surface::from(sphere);
            let n = 49_usize;
            let points: Vec<CPoint> = (0..n)
                .map(|i| {
                    let t = i as f64 / (n - 1) as f64;
                    let off = if i % 2 == 0 { 0.0 } else { 5e-6 };
                    CPoint::new(t, 0.5 + off, 0.0, 1.0)
                })
                .collect();
            let mut knots = vec![0.0];
            knots.extend((0..n).map(|i| i as f64 / (n - 1) as f64));
            knots.push(1.0);
            let trim = NurbCurve::new(points, 1, knots).unwrap();
            let trim = Curve::from(BSplineCurve::from_nurb(trim, 2, false));
            let range = [0.0, 1.0];
            let bound = trim_same_parameter_gap_bound_within(
                &k,
                &surface,
                &curve,
                &trim,
                range,
                1e-8,
                [5e-7, 5e-4],
                None,
            )
            .unwrap()
            .unwrap();
            let sampled = sampled_same_parameter_gap(&k, &surface, &curve, &trim, range);
            (bound, sampled, k.work_counters.trim_bisection_pieces())
        };
        let (near, near_sampled, near_pieces) = measure(Point3::new(0.0, 0.0, 0.0));
        let (far, far_sampled, far_pieces) = measure(Point3::new(540_010.0, 6_580_005.0, 10.0));
        assert!(
            near_sampled > 5e-7,
            "the gap is past `enough`: {near_sampled:e}"
        );
        assert!(near_pieces > 0, "bisected");
        // (beside the origin the pair takes one pass; the one moved onto the grid, seen past
        // `enough` at its first pieces' ends, takes none. Far from it the pair takes two, its
        // own and the recentred one, and is not moved onto the grid, whose step is finer than
        // the coordinates' rounding. A far pass may take twice the pieces of the near one.)
        assert!(
            far_pieces <= 2 * (2 * near_pieces),
            "{far_pieces} pieces far from the origin, {near_pieces} beside it",
        );
        assert!(near >= near_sampled, "{near:e} under {near_sampled:e}");
        // (the samples round at the coordinates' own spacing, about 1e-9)
        assert!(far >= far_sampled - 4e-9, "{far:e} under {far_sampled:e}");
        assert!((far - near).abs() <= 5e-8, "{far:e} far, {near:e} near");
    }

    /// [`trim_image_gap_within`] answers as the bound does, whatever the tolerance: a trim that
    /// leaves a sphere's parallel by `4e-4` in its middle, asked about within `1e-8` to `1e-2`.
    /// Where it lies past the tolerance it bisects nothing.
    #[test]
    fn a_trim_past_its_tolerance_is_answered_without_a_bisection() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::math::Vec3;
        use crate::nurbs::b_spline_surface::SurfParamType;
        use crate::surface::sphere::Sphere;

        let k = Kernel::default();
        let place = Axis2Placement::new(Point3::new(0.0, 0.0, 0.0), Vec3::X, Vec3::Y);
        let sphere = Sphere::create_canonical(&k, &place, 4.0).unwrap();
        let curve = sphere
            .create_iso_parametric_curve(&k, SurfParamType::V, 0.5, None, true)
            .unwrap()
            .curve;
        let surface = Surface::from(sphere);
        let points = [[0.0, 0.5], [0.5, 0.5 + 1e-4], [1.0, 0.5]];
        let uv = Curve::from(
            BSplineCurve::from_data(
                2,
                2,
                5,
                2,
                &points.map(|[u, v]| CPoint::new(u, v, 0.0, NOW)),
                &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            )
            .unwrap(),
        );
        let (mut past, mut within, mut pieces) = (0, 0, [0, 0]);
        let mut tol = 1e-8;
        while tol < 1e-2 {
            tol *= 1.7;
            let k = Kernel::default();
            let bound = trim_image_gap_bound_within_any(
                &k,
                &surface,
                &curve,
                &uv,
                [0.0, 1.0],
                1e-9,
                [tol, tol],
                None,
                false,
            )
            .unwrap();
            let old = matches!(bound, Some(b) if b <= tol);
            let old_pieces = k.work_counters.trim_bisection_pieces();
            let k = Kernel::default();
            let new =
                trim_image_gap_within(&k, &surface, &curve, &uv, [0.0, 1.0], 1e-9, tol).unwrap();
            let new_pieces = k.work_counters.trim_bisection_pieces();
            assert_eq!(new, old, "within {tol:e}");
            assert!(
                new_pieces <= old_pieces,
                "{tol:e}: {new_pieces} {old_pieces}"
            );
            if old {
                within += 1;
            } else {
                past += 1;
                pieces = [pieces[0] + old_pieces, pieces[1] + new_pieces];
            }
        }
        assert!(past > 5 && within > 5, "{past} past, {within} within");
        assert_eq!(pieces[1], 0, "pieces before {}", pieces[0]);
        assert!(pieces[0] > 0);
    }

    #[test]
    fn bound_before_past_over_returns_exceeds_without_bisecting() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::math::Vec3;
        use crate::nurbs::b_spline_surface::SurfParamType;
        use crate::surface::sphere::Sphere;

        let k = Kernel::default();
        let place = Axis2Placement::new(Point3::new(0.0, 0.0, 0.0), Vec3::X, Vec3::Y);
        let sphere = Sphere::create_canonical(&k, &place, 4.0).unwrap();
        let curve = sphere
            .create_iso_parametric_curve(&k, SurfParamType::V, 0.5, None, true)
            .unwrap()
            .curve;
        let surface = Surface::from(sphere);
        let points = [[0.0, 0.5], [0.5, 0.5 + 1e-4], [1.0, 0.5]];
        let uv = Curve::from(
            BSplineCurve::from_data(
                2,
                2,
                5,
                2,
                &points.map(|[u, v]| CPoint::new(u, v, 0.0, NOW)),
                &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            )
            .unwrap(),
        );
        let id = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let moved = moved_pair_data(
            &k,
            (&surface, &curve, &uv),
            (&surface, &curve, &uv),
            [0.0, 1.0],
            id,
        )
        .unwrap()
        .expect("sphere iso trim yields moved pair");
        // Strictly past `over = 1e-7`: early-exits with `ExceedsOver` and zero bisection pieces.
        let k_past = Kernel::default();
        let out = moved
            .bound_before(
                &k_past,
                &surface,
                &curve,
                &uv,
                1e-9,
                [1e-7, 1e-7],
                Some(128),
                true,
            )
            .unwrap();
        assert_eq!(out, TrimBoundOutcome::ExceedsOver);
        assert_eq!(k_past.work_counters.move_trim_bisection_pieces(), 0);
        // Well within `over = 1e-2`: still matches `trim_image_gap_bound_within_any`.
        let k_in = Kernel::default();
        let within = moved
            .bound_before(&k_in, &surface, &curve, &uv, 1e-9, [1e-2, 1e-2], None, true)
            .unwrap();
        assert!(
            matches!(within, TrimBoundOutcome::Proved(b) if b <= 1e-2),
            "{within:?}"
        );
    }

    /// [`gap_shown_past`] polls the kernel's cancel token before each parameter it looks at, and
    /// a cancellation there is the kernel's cancelled status, not a gap that shows nothing: a
    /// line lifted `lift` to `2 lift` off its trim's image, looked at end to end against a far
    /// tolerance, is cancelled from any of its polls. Against half `lift` it is past at its first
    /// parameter.
    #[test]
    fn a_cancel_while_looking_for_a_gap_past_the_tolerance_cancels_it() {
        use crate::kernel::CancelToken;
        let t = Top::new();
        let lift = 1.0 / 4096.0;
        let (a, b) = ([0.2, 0.3], [0.7, 0.6]);
        let knots = vec![0.0, 0.0, 1.0, 1.0];
        let trim = Top::curve(&[t.uv(a), t.uv(b)], 1, knots.clone(), true);
        let curve = Top::curve(&[t.point(a, lift), t.point(b, 2.0 * lift)], 1, knots, false);
        let net = NetSurface::of(&t.k, &t.surface, &[]).unwrap().unwrap();
        let (cn, _) = exact_curve_data(&curve, false).unwrap().unwrap();
        let (wn, _) = exact_curve_data(&trim, true).unwrap().unwrap();
        let range = [0.0, 1.0];
        let psi = identity_psi(range);
        let sides = Sides {
            curve: &cn,
            trim: &wn,
            psi: &psi,
            curve_kinks: vec![],
            trim_kinks: vec![],
            curve_jumps: vec![],
            trim_jumps: vec![],
            range,
        };
        let shown = |token: CancelToken, over: f64| {
            let mut k = Kernel::default();
            k.set_cancel_token(token);
            gap_shown_past(&k, &sides, &net, 0.0, over)
        };
        let counting = CancelToken::after_polls(u64::MAX);
        assert!(!shown(counting.clone(), 1.0).unwrap());
        let polls = counting.polls().unwrap();
        assert!(
            polls > u64::try_from(SHOWN_PAST_PIECES).unwrap(),
            "{polls} polls"
        );
        for n in 1..=polls {
            let r = shown(CancelToken::after_polls(n), 1.0);
            assert!(
                matches!(&r, Err(e) if e.is_cancelled()),
                "cancelled from poll {n} of {polls}: {r:?}"
            );
        }
        let counting = CancelToken::after_polls(u64::MAX);
        assert!(shown(counting.clone(), 0.5 * lift).unwrap());
        assert_eq!(counting.polls(), Some(1));
    }

    /// A ruled triangle with one side collapsed to one point: between the curves `a` and `b`,
    /// cubic along them and linear across, both starting at that point (the patch a loft
    /// between two curves that meet at one end gives, as Surface › Boundary builds it, at the
    /// size of tangency-labs/solidcraft#23054: a quarter circle of radius 6 m in `z = 0` and a
    /// line to a corner 5 m up). The curves run along `u`, at `v = 0` and `v = 1`, and the side
    /// `u = 0` is collapsed; `transposed`, they run along `v`, at `u = 0` and `u = 1`, and the
    /// side `v = 0` is. Every control point has `z >= 0`, so the surface (in their hull) has
    /// too.
    fn collapsed_triangle(transposed: bool) -> (Kernel, Surface, [[f64; 3]; 4], [[f64; 3]; 4]) {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as NlSurface;
        let r = 6000.0;
        // a cubic Bezier quarter circle (its own curve: the test needs no circle)
        let k4 = 0.552_284_749_830_793_4 * r;
        let a = [[0.0, -r, 0.0], [k4, -r, 0.0], [r, -k4, 0.0], [r, 0.0, 0.0]];
        let (s, e) = (a[0], [3000.0, -1500.0, 5000.0]);
        let b: [[f64; 3]; 4] = std::array::from_fn(|i| {
            let t = i as f64 / 3.0;
            std::array::from_fn(|c| s[c] + t * (e[c] - s[c]))
        });
        let cp = |p: [f64; 3]| CPoint::new(p[0], p[1], p[2], NOW);
        let cubic = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let linear = vec![0.0, 0.0, 1.0, 1.0];
        let net = if transposed {
            let rows = vec![a.map(cp).to_vec(), b.map(cp).to_vec()];
            NlSurface::new(rows, 1, 3, linear, cubic)
        } else {
            let rows = (0..4).map(|i| vec![cp(a[i]), cp(b[i])]).collect();
            NlSurface::new(rows, 3, 1, cubic, linear)
        }
        .unwrap();
        let surface = Surface::from(BSplineSurface::from_nurb(net, false));
        (Kernel::default(), surface, a, b)
    }

    /// The cubic through the control points `p` on `[0, 1]`.
    fn bezier(p: &[[f64; 3]; 4]) -> BSplineCurve {
        let c = NurbCurve::new(
            p.iter()
                .map(|q| CPoint::new(q[0], q[1], q[2], NOW))
                .collect(),
            3,
            vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        )
        .unwrap();
        BSplineCurve::from_nurb(c, 3, false)
    }

    /// tangency-labs/solidcraft#23054: each side of a triangle with a side collapsed to a
    /// point is bounded by its distance from the face, not by the swing of a correspondence
    /// whose point at that corner took another parameter of the collapsed side than its
    /// neighbour's, with the collapsed side across either parameter. Both sides lie on the
    /// surface (each is a row of its net at a clamped end), so their gap is 0 and a bound closes
    /// at the end values (the drops' distances, rounding of points of size 6000, far under
    /// `floor`) plus `floor`: at most `2 floor`, whichever way the side runs. The quarter circle
    /// moved `d` down has its gap `d` (the surface is in `z >= 0`, and the circle's own points
    /// are on it): its bound is at least `d`, and closes within a [`CLOSE_RELATIVE`] of its end
    /// values (`d`) or `floor` above them.
    #[test]
    fn a_side_from_a_collapsed_corner_is_bounded_by_its_distance() {
        let floor = 1e-6;
        let rev = |p: &[[f64; 3]; 4]| [p[3], p[2], p[1], p[0]];
        for transposed in [false, true] {
            let (mut k, s, a, b) = collapsed_triangle(transposed);
            let (brep, face) = crate::topology::brep::sheet::sheet_on(&mut k, s, 1e-5).unwrap();
            let bound = |side: &[[f64; 3]; 4]| {
                curve_face_gap_bound(&k, &brep, face, &bezier(side), [0.0, 1.0], floor)
                    .unwrap()
                    .unwrap()
            };
            for (name, side) in [
                ("a", a),
                ("b", b),
                ("a reversed", rev(&a)),
                ("b reversed", rev(&b)),
            ] {
                let g = bound(&side);
                assert!(g <= 2.0 * floor, "{name} (transposed {transposed}): {g:e}");
            }
            let d = 0.5;
            for (name, side) in [("a moved", a), ("a moved, reversed", rev(&a))] {
                let g = bound(&side.map(|[x, y, z]| [x, y, z - d]));
                assert!(
                    g >= d && g <= d * (1.0 + 2.0 * CLOSE_RELATIVE) + 2.0 * floor,
                    "{name} (transposed {transposed}): {g:e} against {d:e}"
                );
            }
        }
    }

    /// A side with a kink, and a face that turns back over it: the side is the polyline
    /// (0,0,0), (5,0,0), (10,3,0); across `v` the face runs out to `y = 4`, up to the height
    /// `h(u)` and back over its own side to `y = -4`, with `h` = -0.98, 0.02, 1.02 at the three
    /// points. The curve is the side moved `d` = 0.02 up, on the same parameter, so it is at
    /// most `d` from the face. At the middle the sheet coming back passes through the curve, so
    /// the nearest points are there and not on the side: over them the bound is `|h(u) - d|`,
    /// 1 at the ends, or larger where they jump back to the side. Bounded along the side, each
    /// point has the point `d` below it: the answer is `d`. Moved 2 up, a real gap, it is 2.
    #[test]
    fn a_side_the_face_turns_back_over_is_bounded_along_the_side() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as NlSurface;
        let floor = 1e-6;
        let side = [[0.0, 0.0], [5.0, 0.0], [10.0, 3.0]];
        let heights = [-0.98, 0.02, 1.02];
        let rows = side
            .iter()
            .zip(heights)
            .map(|(&[x, y], h)| {
                [(0.0, 0.0), (4.0, 0.0), (4.0, h), (-4.0, h)]
                    .iter()
                    .map(|&(out, z)| CPoint::new(x, y + out, z, NOW))
                    .collect()
            })
            .collect();
        let along = vec![0.0, 0.0, 0.5, 1.0, 1.0];
        let across = vec![0.0, 0.0, 1.0, 2.0, 3.0, 3.0];
        let net = NlSurface::new(rows, 1, 1, along.clone(), across).unwrap();
        let mut k = Kernel::default();
        let (brep, face) = crate::topology::brep::sheet::sheet_on(
            &mut k,
            Surface::from(BSplineSurface::from_nurb(net, false)),
            1e-5,
        )
        .unwrap();
        let lifted = |d: f64| {
            let points = side
                .iter()
                .map(|&[x, y]| CPoint::new(x, y, d, NOW))
                .collect();
            let c = NurbCurve::new(points, 1, along.clone()).unwrap();
            BSplineCurve::from_nurb(c, 3, false)
        };
        let whole = curve_face_gap_bound(&k, &brep, face, &lifted(0.02), [0.0, 1.0], floor);
        assert!(whole.unwrap().is_none_or(|g| g > 0.5));
        for d in [0.02, 2.0] {
            let g = curve_face_side_gap_bound(&k, &brep, face, &lifted(d), [0.0, 1.0], floor)
                .unwrap()
                .unwrap();
            assert!(
                g >= d && g <= d * (1.0 + 2.0 * CLOSE_RELATIVE) + 2.0 * floor,
                "{g} against {d}"
            );
        }
    }

    /// A tube closed round in `u`: cubic along `u` through four Bezier quarter circles of
    /// radius 10 from 0° (each its own curve: the test needs no circle), linear along `v` from
    /// `z = 0` to `z = 20`, its first and last control columns one point each (the seam at 0°,
    /// `u = 0` and `u = 4`), as a sheet face; and its top row read from 90° (the same control
    /// points, the first quarter last), so that the curve crosses the seam at `t = 3`.
    fn tube_and_rim() -> (
        Kernel,
        crate::topology::Brep,
        crate::topology::FaceId,
        BSplineCurve,
    ) {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as NlSurface;
        let (r, k4) = (10.0, 0.552_284_749_830_793_4);
        let at = |q: usize| {
            // the cosine and sine of `q` quarter turns
            let (c, s) = match q {
                1 => (0.0, 1.0),
                2 => (-1.0, 0.0),
                3 => (0.0, -1.0),
                _ => (1.0, 0.0),
            };
            ([r * c, r * s], [-s, c])
        };
        // 13 control points round the circle, the last the first
        let mut ring: Vec<[f64; 2]> = vec![at(0).0];
        for q in 0..4 {
            let ((p0, t0), (p3, t3)) = (at(q), at(q + 1));
            let p3 = if q == 3 { at(0).0 } else { p3 };
            ring.push([p0[0] + k4 * r * t0[0], p0[1] + k4 * r * t0[1]]);
            ring.push([p3[0] - k4 * r * t3[0], p3[1] - k4 * r * t3[1]]);
            ring.push(p3);
        }
        let knots = vec![
            0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 3.0, 3.0, 3.0, 4.0, 4.0, 4.0, 4.0,
        ];
        let rows = ring
            .iter()
            .map(|p| {
                vec![
                    CPoint::new(p[0], p[1], 0.0, NOW),
                    CPoint::new(p[0], p[1], 20.0, NOW),
                ]
            })
            .collect();
        let net = NlSurface::new(rows, 3, 1, knots.clone(), vec![0.0, 0.0, 1.0, 1.0]).unwrap();
        let mut k = Kernel::default();
        let (brep, face) = crate::topology::brep::sheet::sheet_on(
            &mut k,
            Surface::from(BSplineSurface::from_nurb(net, false)),
            1e-5,
        )
        .unwrap();
        let rim: Vec<CPoint> = ring[3..]
            .iter()
            .chain(&ring[1..4])
            .map(|p| CPoint::new(p[0], p[1], 20.0, NOW))
            .collect();
        let rim = BSplineCurve::from_nurb(NurbCurve::new(rim, 3, knots).unwrap(), 3, false);
        (k, brep, face, rim)
    }

    /// tangency-labs/solidcraft#35147 review: a curve on a tube, proved in pieces cut at the
    /// tube's seam, is bounded by its distance from the face however the cut falls about the
    /// seam: at it, or up to 1e-3 of a quarter to either side, and however short the piece is. The
    /// points of a piece near the seam have their nearest point at either end of `u`, and a
    /// correspondence through one at each end made the bound the tube's width (20).
    ///
    /// The rim lies on the face (its control points are the top row's), so its gap is rounding
    /// and a bound closes at the end values plus `floor`. A piece `h` of the parameter past the
    /// seam is that much of the curve from the seam at most: the cubic's speed at a quarter's end
    /// is three times its first leg, `3 k r` = 16.57 per unit of parameter, and nowhere on the
    /// quarter more than that, so its points are at most `16.6 h` from the seam; the bound is
    /// held to twice that, for the swing of the cubic about the points held at the seam.
    /// [`curve_face_gap_bound`], which reads each point wherever it drops, answers the tube's
    /// width for a piece 1e-5 past the seam: what the reading on one side is for.
    #[test]
    fn a_curve_cut_near_a_tubes_seam_is_bounded_by_its_distance() {
        let floor = 1e-6;
        let (k, brep, face, rim) = tube_and_rim();
        let across = curve_face_gap_bound(&k, &brep, face, &rim, [0.0, 3.0 + 1e-5], floor)
            .unwrap()
            .unwrap();
        assert!(across > 10.0, "{across}");
        for h in [0.0, 1e-13, 1e-11, 1e-9, 1e-7, 1e-5, 1e-3] {
            let mut ranges = vec![
                [0.0, 3.0 + h],
                [3.0 - h, 4.0],
                [2.5, 3.0 + h],
                [3.0 - h, 3.5],
                [3.0 - h, 3.0 + 2.0 * h + 1e-6],
                [3.0 - 2.0 * h - 1e-6, 3.0 + h],
            ];
            // a piece short of the seam, or from just past it, by itself (its 257 points need
            // that many parameters between its ends)
            if h > 1e-10 {
                ranges.extend([[3.0 - h, 3.0], [3.0, 3.0 + h]]);
            }
            for range in ranges {
                let g = curve_closed_face_gap_bound(&k, &brep, face, &rim, range, floor)
                    .unwrap()
                    .unwrap();
                assert!(g <= 3.0 * floor + 33.2 * h, "{range:?}, {h:e}: {g:e}");
            }
        }
    }

    /// tangency-labs/solidcraft#35147 review: a curve that lies on a tube is bounded by its
    /// distance from it whatever pace its parameter runs at. The rim of the tube above, its four
    /// quarters over parameters 1, 2, 1 and 3 long (the same control points, so the same curve):
    /// its speed jumps at each quarter's end, and so does the pace of its nearest point's `u`.
    /// One cubic through points `s` apart cuts a corner of slope change `j` by about `0.09 s j`:
    /// here `s = 3.5/256` and `j = 1/2`, so 6e-4 of `u`, 0.01 along the rim (its speed there is
    /// 16.57 per unit of `u`), and that is about the bound of [`curve_face_gap_bound`], which has
    /// no cut there, though the gap is rounding. Cut there, each part's `u` is linear in the
    /// parameter, and the bound closes at the end values plus `floor`.
    #[test]
    fn a_rim_whose_pace_jumps_is_bounded_by_its_distance() {
        let floor = 1e-6;
        let (k, brep, face, rim) = tube_and_rim();
        let paced = vec![
            0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 3.0, 3.0, 3.0, 4.0, 4.0, 4.0, 7.0, 7.0, 7.0, 7.0,
        ];
        let net = rim.nurb.as_ref().unwrap();
        let rim = BSplineCurve::from_nurb(
            NurbCurve::new(net.cpts().to_vec(), 3, paced).unwrap(),
            3,
            false,
        );
        // to the seam (the end of the third quarter), and past it
        for range in [[0.0, 3.5], [0.5, 4.0], [4.0, 7.0]] {
            let g = curve_closed_face_gap_bound(&k, &brep, face, &rim, range, floor)
                .unwrap()
                .unwrap();
            assert!(g <= 3.0 * floor, "{range:?}: {g:e}");
        }
        let whole = curve_face_gap_bound(&k, &brep, face, &rim, [0.0, 3.5], floor)
            .unwrap()
            .unwrap();
        assert!(whole > 1000.0 * floor, "{whole:e}");
    }

    /// A curve on a cylinder of radius 10 that crosses its seam at a slant, from 30° before it to 30°
    /// past it: the piece across the seam is cut there and the whole shown within 1e-6, whichever
    /// way it runs and wherever in a piece the seam falls. Uncut, the straight map between its ends'
    /// nearest points runs back round the cylinder, and the bound is infinite. The same curve 2e-5
    /// off the cylinder is still past it.
    #[test]
    fn a_curve_across_a_cylinders_seam_is_bounded_by_its_distance() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::geom::extent2d::Extent2d;
        use crate::math::{det, Vec3};
        use crate::nurbs::crv_fit::p1::ParamMethod;
        let k = Kernel::default();
        let frame = Axis2Placement::new(Vec3::new(0.0, 0.0, 0.0), Vec3::X, Vec3::Y);
        let mut round = crate::surface::cone::Cone::create_canonical(
            &k, &frame, 10.0, 10.0, 20.0, false, false,
        )
        .unwrap();
        round
            .adjust_step_uv_domain(&k, &Extent2d::from_bounds(0.0, 0.0, 360.0, 20.0))
            .unwrap();
        let round = Surface::from(round);
        let domain = round.natural_uv_domain_with_nurb(&k).unwrap();
        let bound = |degrees: &dyn Fn(f64) -> f64, off: f64| {
            let params: Vec<f64> = (0..=256).map(|i| f64::from(i) / 256.0).collect();
            let points: Vec<Vec3> = params
                .iter()
                .map(|t| {
                    let at = degrees(*t).to_radians();
                    let r = 10.0 + off;
                    Vec3::new(r * det::cos(at), r * det::sin(at), 8.0 + 4.0 * t)
                })
                .collect();
            let curve = BSplineCurve::create_interpolating_curve_with_params(
                ParamMethod::ChordLength,
                3,
                3,
                &points,
                &[],
                None,
                false,
                Some(&params),
            )
            .unwrap();
            let within = [1e-6, 1e-6];
            curve_surface_gap_bound_over_seams(
                &k,
                &round,
                &domain,
                &curve,
                [0.0, 1.0],
                1e-8,
                within,
                true,
            )
            .unwrap()
        };
        for (from, to) in [
            (-30.0, 30.0),
            (30.0, -30.0),
            (-29.0, 31.7),
            (31.7, -29.0),
            (-0.4, 60.0),
        ] {
            let way = |t: f64| from + (to - from) * t;
            let on = bound(&way, 0.0);
            assert!(on.is_some_and(|g| g <= 1e-6), "{from} to {to}: {on:?}");
            let off = bound(&way, 2e-5);
            assert!(off.is_some_and(|g| g > 1e-6), "{from} to {to}: {off:?}");
        }
        // up to the seam and a millionth of a degree (1.7e-7) past it halfway along a first piece,
        // and back, from either side: no piece's ends are across it
        for side in [1.0, -1.0] {
            let way = |t: f64| side * (30.0 * (t - 0.515_625) * (t - 0.515_625) - 1e-6);
            let on = bound(&way, 0.0);
            assert!(on.is_some_and(|g| g <= 1e-6), "touching, {side}: {on:?}");
            let off = bound(&way, 2e-5);
            assert!(off.is_some_and(|g| g > 1e-6), "touching, {side}: {off:?}");
        }
    }

    /// The same on other closed surfaces, their seams at y = 0, x > 0: thin and wide cylinders,
    /// cones, and a rational B-spline tube over an ellipse, by a cubic through 257 points of a slant
    /// path on it. Its rows are at 257 even parameters, so the cubic is off the surface by about
    /// `(L / 256)^4 / (384 r^3)` for a path `L` long: under 1e-10 of the size. It is held to 1e-7 of
    /// the size and 3e-7 (a cylinder's or cone's net is off it by up to 1.05e-7 at its seam), and the
    /// same curve 1e-5 of the size out along x and y is past that.
    #[test]
    fn a_curve_across_the_seam_of_a_closed_surface_is_bounded_by_its_distance() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::geom::extent2d::Extent2d;
        use crate::math::{det, Vec3};
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::crv_fit::p1::ParamMethod;
        let k = Kernel::default();
        // (radius `r` at the bottom and `grow` times it at `h`)
        let cone = |r: f64, grow: f64, h: f64| {
            let frame = Axis2Placement::new(Vec3::new(0.0, 0.0, 0.0), Vec3::X, Vec3::Y);
            let mut c = crate::surface::cone::Cone::create_canonical(
                &k,
                &frame,
                r,
                r * grow,
                h,
                false,
                false,
            )
            .unwrap();
            c.adjust_step_uv_domain(&k, &Extent2d::from_bounds(0.0, 0.0, 360.0, h))
                .unwrap();
            Surface::from(c)
        };
        let tube = |a: f64, b: f64, h: f64| {
            let circle =
                crate::primitive::api_curves::create_arc(Vec3::ZERO, 1.0, 0.0, 360.0).unwrap();
            let (knots, counts) = circle.knots(None).unwrap();
            let knots: Vec<f64> = knots
                .iter()
                .zip(&counts)
                .flat_map(|(x, m)| (0..*m).map(|_| *x))
                .collect();
            let net: Vec<Vec<CPoint>> = circle
                .control_points()
                .unwrap()
                .iter()
                .map(|p| {
                    [0.0, h]
                        .map(|z| CPoint::new(p.x * a, p.y * b, z * p.w, p.w))
                        .to_vec()
                })
                .collect();
            let (n, m) = (net.len() - 1, knots.len() - 1);
            let up = [0.0, 0.0, 1.0, 1.0];
            Surface::from(BSplineSurface::from_data(n, 1, 2, 1, m, 3, &net, &knots, &up).unwrap())
        };
        for (name, surface, [a, b, grow, h]) in [
            ("thin cylinder", cone(0.1, 1.0, 0.2), [0.1, 0.1, 1.0, 0.2]),
            ("wide cylinder", cone(1e3, 1.0, 2e3), [1e3, 1e3, 1.0, 2e3]),
            ("cone", cone(10.0, 0.5, 20.0), [10.0, 10.0, 0.5, 20.0]),
            ("widening cone", cone(1.0, 3.0, 2.0), [1.0, 1.0, 3.0, 2.0]),
            (
                "elliptical tube",
                tube(12.0, 8.0, 20.0),
                [12.0, 8.0, 1.0, 20.0],
            ),
            ("needle tube", tube(3.0, 12.0, 20.0), [3.0, 12.0, 1.0, 20.0]),
        ] {
            let domain = surface.natural_uv_domain_with_nurb(&k).unwrap();
            let size = f64::max(a, b);
            let limit = 3e-7 + 1e-7 * size;
            for (from, to) in [
                (-30.0, 30.0),
                (30.0, -30.0),
                (-29.0, 31.7),
                (31.7, -29.0),
                (-0.4, 60.0),
                (17.3, -41.1),
            ] {
                let bound = |out: f64| {
                    let params: Vec<f64> = (0..=256).map(|i| f64::from(i) / 256.0).collect();
                    let points: Vec<Vec3> = params
                        .iter()
                        .map(|t| {
                            let at = f64::to_radians(from + (to - from) * t);
                            let up = 0.4 + 0.2 * t;
                            let wide = (1.0 + (grow - 1.0) * up) * (1.0 + out);
                            Vec3::new(a * wide * det::cos(at), b * wide * det::sin(at), h * up)
                        })
                        .collect();
                    let curve = BSplineCurve::create_interpolating_curve_with_params(
                        ParamMethod::ChordLength,
                        3,
                        3,
                        &points,
                        &[],
                        None,
                        false,
                        Some(&params),
                    )
                    .unwrap();
                    let within = [limit, limit];
                    curve_surface_gap_bound_over_seams(
                        &k,
                        &surface,
                        &domain,
                        &curve,
                        [0.0, 1.0],
                        1e-9 * size,
                        within,
                        true,
                    )
                    .unwrap()
                };
                let on = bound(0.0);
                assert!(
                    on.is_some_and(|g| g <= limit),
                    "{name}, {from} to {to}: {on:?}"
                );
                let off = bound(1e-5);
                assert!(
                    off.is_some_and(|g| g > limit),
                    "{name}, {from} to {to}: {off:?}"
                );
            }
        }
    }

    /// A point beside the seam, however little, whichever end of the closed parameter its nearest
    /// point was read at: put on its own side, at its own distance. On a cylinder of radius 10,
    /// points 1e-9 to 1e-3 mm either side; one away from the seam keeps its nearest point as read.
    #[test]
    fn a_nearest_point_read_across_the_seam_is_put_on_its_own_side() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::geom::extent2d::Extent2d;
        use crate::math::{det, Vec3};
        let k = Kernel::default();
        let frame = Axis2Placement::new(Vec3::new(0.0, 0.0, 0.0), Vec3::X, Vec3::Y);
        let mut round = crate::surface::cone::Cone::create_canonical(
            &k, &frame, 10.0, 10.0, 20.0, false, false,
        )
        .unwrap();
        round
            .adjust_step_uv_domain(&k, &Extent2d::from_bounds(0.0, 0.0, 360.0, 20.0))
            .unwrap();
        let round = Surface::from(round);
        let domain = round.natural_uv_domain_with_nurb(&k).unwrap();
        let (lo, hi) = (domain.min(), domain.max());
        let net = NetSurface::of(&k, &round, &[]).unwrap().unwrap();
        let closed = closed_ranges(&k, &round, &domain).unwrap();
        assert_eq!(closed.len(), 1);
        let v = 0.5 * (lo.y + hi.y);
        for along in [1e-9, 1e-7, 1e-6, 2e-5, 1e-3] {
            for side in [1.0, -1.0] {
                let at = side * along / 10.0;
                let z = net.point(Point2::new(lo.x, v)).unwrap().z;
                let point = Vec3::new(10.0 * det::cos(at), 10.0 * det::sin(at), z);
                for read in [lo.x, hi.x] {
                    let foot = beside_the_seam(&net, &domain, &closed, point, Point2::new(read, v));
                    let gap = net.point(foot).unwrap().distance(point);
                    assert!(gap < 1e-10, "{along:e} {side} from {read}: {gap:e}");
                    assert_eq!(
                        foot.x - lo.x < hi.x - foot.x,
                        side > 0.0,
                        "{along:e} {side} from {read}: {foot:?}"
                    );
                }
            }
        }
        let away = Point2::new(lo.x + 0.3 * (hi.x - lo.x), v);
        let point = net.point(away).unwrap();
        assert_eq!(beside_the_seam(&net, &domain, &closed, point, away), away);
    }

    /// The knots a curve may bend at, by its continuity C^(p−m): a cubic's double and triple
    /// knots, not its simple ones; only those inside the range.
    #[test]
    fn a_curve_bends_at_knots_it_is_not_c2_at() {
        let u = vec![
            0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 2.0, 3.0, 3.0, 3.0, 4.0, 4.0, 4.0, 4.0,
        ];
        let points = (0..10)
            .map(|i| CPoint::new(f64::from(i), 0.0, 0.0, NOW))
            .collect();
        let c = BSplineCurve::from_nurb(NurbCurve::new(points, 3, u).unwrap(), 3, false);
        let cn = NurbsCurve::of(&c).unwrap();
        assert_eq!(bends(&cn, 0.0, 4.0), [2.0, 3.0]);
        assert_eq!(bends(&cn, 2.0, 4.0), [3.0]);
        assert_eq!(kinks(&cn, 0.0, 4.0), [3.0]);
    }

    /// What [`on_one_side_of_the_seam`] moves, on the tube above (`u` from 0 to 4, closed): the
    /// samples across the seam from their neighbours go to the end of `u` on the neighbours'
    /// side, wherever in the piece they are, and a piece read all on one side, or running round
    /// the whole tube, keeps every sample. A surface that is not closed keeps them whatever they
    /// are: the triangle of [`collapsed_triangle`], whose two ends of `u` are different curves.
    #[test]
    fn samples_across_a_seam_are_read_on_their_neighbours_side() {
        let of = |us: &[f64]| us.iter().map(|u| Point2::new(*u, 1.0)).collect::<Vec<_>>();
        let (k, brep, face, _) = tube_and_rim();
        let rec = brep.face(face).unwrap();
        let surface = rec
            .surface
            .as_ref()
            .unwrap()
            .clone_for_evaluation()
            .unwrap();
        for (read, kept) in [
            // the last point, and the last few, read past the seam
            (&[3.5, 3.9, 3.99, 0.0][..], &[3.5, 3.9, 3.99, 4.0][..]),
            (&[3.9, 3.99, 1e-9, 2e-9], &[3.9, 3.99, 4.0, 4.0]),
            // the first few
            (&[4.0, 3.9999, 0.1, 0.2], &[0.0, 0.0, 0.1, 0.2]),
            // a short piece at the seam, read at either end in turn
            (
                &[0.0, 4.0, 1e-7, 4.0, 2e-7, 4.0],
                &[0.0, 0.0, 1e-7, 0.0, 2e-7, 0.0],
            ),
            // on one side, and once round
            (&[0.0, 0.1, 0.2], &[0.0, 0.1, 0.2]),
            (&[0.0, 1.0, 2.0, 3.0, 4.0], &[0.0, 1.0, 2.0, 3.0, 4.0]),
        ] {
            let mut uvs = of(read);
            on_one_side_of_the_seam(&k, &surface, &rec.uv_domain, &mut uvs).unwrap();
            assert_eq!(uvs, of(kept), "{read:?}");
        }
        let (mut k, open, _, _) = collapsed_triangle(true);
        let (brep, face) = crate::topology::brep::sheet::sheet_on(
            &mut k,
            open.clone_for_evaluation().unwrap(),
            1e-5,
        )
        .unwrap();
        let domain = &brep.face(face).unwrap().uv_domain;
        let (lo, hi) = (domain.min(), domain.max());
        let read = [lo, Point2::new(hi.x, lo.y), hi, Point2::new(lo.x, hi.y)];
        let mut uvs = read.to_vec();
        on_one_side_of_the_seam(&k, &open, domain, &mut uvs).unwrap();
        assert_eq!(uvs, read);
    }

    #[test]
    fn point_face_gap_bound_covers_plane_cylinder_sphere_and_bspline() {
        use crate::eval::vec::VecExt;
        use crate::surface::surface::SurfaceKind;
        use crate::Vec3;

        let mid = |d: &crate::geom::extent2d::Extent2d| {
            Point2::new(0.5 * (d.min().x + d.max().x), 0.5 * (d.min().y + d.max().y))
        };

        let mut k = Kernel::default();
        // Plane face (top face of a box at z = 3.0)
        let box_b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 2.0, 2.0, 3.0)
                .unwrap();
        let top_face = crate::query::api_queries::get_faces(&box_b)
            .unwrap()
            .into_iter()
            .find(|&f| {
                let rec = box_b.face(f).unwrap();
                let s = rec.surface.as_ref().unwrap();
                let uv = mid(&rec.uv_domain);
                (s.evaluate_point(&k, uv).unwrap().z - 3.0).abs() < 1e-9
            })
            .unwrap();
        let uv_plane = mid(&box_b.face(top_face).unwrap().uv_domain);
        let s_plane = box_b
            .face(top_face)
            .unwrap()
            .surface
            .as_ref()
            .unwrap()
            .evaluate_point(&k, uv_plane)
            .unwrap();
        let lift = 3.5e-4;
        let pt_plane = Point3::new(s_plane.x, s_plane.y, s_plane.z + lift);
        let b_plane = point_face_gap_bound(&k, &box_b, top_face, pt_plane, uv_plane)
            .unwrap()
            .unwrap();
        assert!(
            b_plane >= lift && (b_plane - lift).abs() < 1e-9,
            "plane {b_plane:e} vs {lift:e}"
        );

        // Cylinder (`Cone`) face
        let cyl = crate::primitive::api_primitives::create_cylinder(&mut k, Point3::ZERO, 5.0, 4.0)
            .unwrap();
        let cyl_face = crate::query::api_queries::get_faces(&cyl)
            .unwrap()
            .into_iter()
            .find(|&f| {
                matches!(
                    cyl.face(f).unwrap().surface.as_ref().unwrap().kind(),
                    SurfaceKind::Cone(_)
                )
            })
            .unwrap();
        let uv_cyl = mid(&cyl.face(cyl_face).unwrap().uv_domain);
        let s_cyl = cyl
            .face(cyl_face)
            .unwrap()
            .surface
            .as_ref()
            .unwrap()
            .evaluate_point(&k, uv_cyl)
            .unwrap();
        let radial = Vec3::new(s_cyl.x, s_cyl.y, 0.0).normalized().unwrap();
        let pt_cyl = s_cyl + radial * lift;
        let b_cyl = point_face_gap_bound(&k, &cyl, cyl_face, pt_cyl, uv_cyl)
            .unwrap()
            .unwrap();
        assert!(
            b_cyl >= lift && b_cyl <= lift + 1e-7,
            "cyl {b_cyl:e} vs {lift:e}"
        );

        // Sphere face
        let sph =
            crate::primitive::api_primitives::create_sphere(&mut k, Point3::ZERO, 4.0).unwrap();
        let sph_face = crate::query::api_queries::get_faces(&sph)
            .unwrap()
            .into_iter()
            .find(|&f| {
                matches!(
                    sph.face(f).unwrap().surface.as_ref().unwrap().kind(),
                    SurfaceKind::Sphere(_)
                )
            })
            .unwrap();
        let uv_sph = mid(&sph.face(sph_face).unwrap().uv_domain);
        let s_sph = sph
            .face(sph_face)
            .unwrap()
            .surface
            .as_ref()
            .unwrap()
            .evaluate_point(&k, uv_sph)
            .unwrap();
        let n_sph = s_sph.normalized().unwrap();
        let pt_sph = s_sph + n_sph * lift;
        let b_sph = point_face_gap_bound(&k, &sph, sph_face, pt_sph, uv_sph)
            .unwrap()
            .unwrap();
        assert!(
            b_sph >= lift && (b_sph - lift).abs() < 1e-9,
            "sphere {b_sph:e} vs {lift:e}"
        );

        // BSpline face
        let mut bs_brep = box_b;
        let s_bs = bs_brep
            .face(top_face)
            .unwrap()
            .surface
            .as_ref()
            .unwrap()
            .clone();
        let bs = as_b_spline(&k, &s_bs).unwrap().unwrap().into_owned();
        let bs_domain = bs.natural_uv_domain();
        {
            let f = bs_brep.face_mut(top_face).unwrap();
            f.surface = Some(Surface::from(bs));
            f.uv_domain = bs_domain;
        }
        let uv_bs = mid(&bs_domain);
        let s_pt = bs_brep
            .face(top_face)
            .unwrap()
            .surface
            .as_ref()
            .unwrap()
            .evaluate_point(&k, uv_bs)
            .unwrap();
        let b_bs = point_face_gap_bound(
            &k,
            &bs_brep,
            top_face,
            s_pt + Vec3::new(0.0, 0.0, lift),
            uv_bs,
        )
        .unwrap()
        .unwrap();
        assert!(
            b_bs >= lift && (b_bs - lift).abs() < 1e-9,
            "bspline {b_bs:e} vs {lift:e}"
        );

        // Plane face whose stored net is lifted 1e-8 along z (within the 20x20x10 corner probe,
        // so the net is kept and the residual adds 1e-8)
        let mut lifted_brep =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 20.0, 20.0, 10.0)
                .unwrap();
        let lifted_top = crate::query::api_queries::get_faces(&lifted_brep)
            .unwrap()
            .into_iter()
            .find(|&f| {
                let rec = lifted_brep.face(f).unwrap();
                let s = rec.surface.as_ref().unwrap();
                let uv = mid(&rec.uv_domain);
                (s.evaluate_point(&k, uv).unwrap().z - 10.0).abs() < 1e-9
            })
            .unwrap();
        let dz = 1e-8;
        let uv_lifted = mid(&lifted_brep.face(lifted_top).unwrap().uv_domain);
        let orig_surf = lifted_brep
            .face(lifted_top)
            .unwrap()
            .surface
            .clone()
            .unwrap();
        let s_lifted = orig_surf.evaluate_point(&k, uv_lifted).unwrap();
        lifted_brep.face_mut(lifted_top).unwrap().surface = Some(lifted_plane(&orig_surf, dz));
        let b_lifted = point_face_gap_bound(
            &k,
            &lifted_brep,
            lifted_top,
            Point3::new(s_lifted.x, s_lifted.y, s_lifted.z + dz),
            uv_lifted,
        )
        .unwrap()
        .unwrap();
        assert!(
            b_lifted >= dz && b_lifted <= dz * 1.05,
            "lifted plane {b_lifted:e} vs {dz:e}"
        );
    }

    #[test]
    fn point_face_gap_bound_stays_sub_nanometre_far_from_origin() {
        let mut k = Kernel::default();
        let origin = Point3::new(100_000.0, -200_000.0, 50_000.0);
        let box_b = crate::primitive::api_primitives::create_box(
            &mut k, origin, 20_000.0, 20_000.0, 30_000.0,
        )
        .unwrap();
        let top_face = crate::query::api_queries::get_faces(&box_b)
            .unwrap()
            .into_iter()
            .find(|&f| {
                let rec = box_b.face(f).unwrap();
                let s = rec.surface.as_ref().unwrap();
                let uv = Point2::new(
                    0.5 * (rec.uv_domain.min().x + rec.uv_domain.max().x),
                    0.5 * (rec.uv_domain.min().y + rec.uv_domain.max().y),
                );
                (s.evaluate_point(&k, uv).unwrap().z - (origin.z + 30_000.0)).abs() < 1.0
            })
            .unwrap();
        let mut bs_brep = box_b;
        let s_bs = bs_brep
            .face(top_face)
            .unwrap()
            .surface
            .as_ref()
            .unwrap()
            .clone();
        let bs = as_b_spline(&k, &s_bs).unwrap().unwrap().into_owned();
        let bs_domain = bs.natural_uv_domain();
        {
            let f = bs_brep.face_mut(top_face).unwrap();
            f.surface = Some(Surface::from(bs));
            f.uv_domain = bs_domain;
        }
        let u0 = bs_domain.min().x;
        let u1 = bs_domain.max().x;
        let v0 = bs_domain.min().y;
        let v1 = bs_domain.max().y;
        for uv in [
            Point2::new(u0, v0),
            Point2::new(u0 + 0.37 * (u1 - u0), v0 + 0.61 * (v1 - v0)),
        ] {
            let pt = bs_brep
                .face(top_face)
                .unwrap()
                .surface
                .as_ref()
                .unwrap()
                .evaluate_point(&k, uv)
                .unwrap();
            let on_surf = point_face_gap_bound(&k, &bs_brep, top_face, pt, uv)
                .unwrap()
                .unwrap();
            assert!(
                on_surf < 1e-10,
                "far-from-origin on-surface bound too loose at {uv:?}: {on_surf:e}"
            );
            let lift = 1e-8;
            let lifted_pt = Point3::new(pt.x, pt.y, pt.z + lift);
            let actual_lift = lifted_pt.z - pt.z;
            let lifted = point_face_gap_bound(&k, &bs_brep, top_face, lifted_pt, uv)
                .unwrap()
                .unwrap();
            assert!(
                lifted >= actual_lift && lifted <= actual_lift * 1.05,
                "far-from-origin lifted bound at {uv:?}: {lifted:e} vs {actual_lift:e}"
            );
        }
    }

    #[test]
    fn full_turn_cone_bisection_windows_its_residual_to_visited_uv() {
        let mut k = Kernel::default();
        let center = Point3::new(120.0, 110.0, 125.0);
        let b =
            crate::primitive::api_primitives::create_cylinder(&mut k, center, 25.0, 7.0).unwrap();
        let cyl_face = crate::query::api_queries::get_faces(&b)
            .unwrap()
            .into_iter()
            .find(|&f| {
                matches!(
                    b.face(f).unwrap().surface.as_ref().map(Surface::kind),
                    Some(crate::surface::surface::SurfaceKind::Cone(_))
                )
            })
            .unwrap();
        let surface = b.face(cyl_face).unwrap().surface.clone().unwrap();
        // Along a ruling away from the seam (u = 1.0, i.e. 90 degrees around the turn),
        // the whole-cone net carries a seam snap residual elsewhere, while the visited UV
        // window around u = 1.0 has near-zero residual.
        let p0 = surface.evaluate_point(&k, Point2::new(1.0, 0.0)).unwrap();
        let p1 = surface.evaluate_point(&k, Point2::new(1.0, 7.0)).unwrap();
        let p_mid = surface.evaluate_point(&k, Point2::new(1.0, 3.5)).unwrap();
        let limit = 4.5e-4;
        let floor = 9.0e-6;
        // 1. Ruling line shifted slightly in tangent direction (~1.4e-4 off surface, within limit)
        let shifted = Point3::new(p0.x + 1.4e-4, p0.y, p0.z);
        let line = Line::create_line_segment(3, shifted, p1, None).unwrap();
        let range = [
            line.base.natural_interval().min(),
            line.base.natural_interval().max(),
        ];
        let gap =
            curve_face_gap_bound_within(&k, &b, cyl_face, &line.base, range, floor, [limit, limit])
                .unwrap()
                .unwrap();
        assert!(
            gap.is_finite() && gap <= limit,
            "shifted ruling gap={gap:e}"
        );

        // 2. Curved NURBS arc span centered at u = 1.0 (goes through full bisection, not
        // `ruled_line_gap_bound`), also staying away from the seam.
        let p_a = surface.evaluate_point(&k, Point2::new(0.999, 0.0)).unwrap();
        let p_b = surface.evaluate_point(&k, Point2::new(1.001, 7.0)).unwrap();
        let arc_like = BSplineCurve::from_nurb(
            NurbCurve::new(
                vec![
                    CPoint::new(p_a.x, p_a.y, p_a.z, NOW),
                    CPoint::new(p_mid.x, p_mid.y, p_mid.z, NOW),
                    CPoint::new(p_b.x, p_b.y, p_b.z, NOW),
                ],
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            )
            .unwrap(),
            3,
            false,
        );
        let arc_gap =
            curve_face_gap_bound_within(&k, &b, cyl_face, &arc_like, [0.0, 1.0], floor, [1.0, 1.0])
                .unwrap()
                .unwrap();
        assert!(arc_gap.is_finite() && arc_gap < 0.05, "arc gap={arc_gap:e}");
    }

    /// A bisection stopped open is not enclosed (#32004 review): the arch
    /// `z = h - c (x - 8)^2` (`c` 1e-9) over x 0..16 at y = 7, its top `h` a picometre under the
    /// tolerance 1e-6, above the plane sheet z = 0 (a degree-1 net over [0, 16] x [0, 10]). The
    /// bisection proves it within the tolerance. With the pieces stopped at the first ones
    /// ([`with_depth_cap`]), each still open with its second term (about 6e-11) above the
    /// picometre and no end value past the tolerance: `curve_surface_gap_bound_within` says not
    /// enclosed (`None`), the face bisection past the tolerance (infinite), as before.
    #[test]
    fn a_bisection_stopped_open_is_not_enclosed() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::surface::surface::Surface;
        let k = Kernel::default();
        let tol = 1e-6;
        let pw: Vec<Vec<CPoint>> = [0.0, 16.0]
            .iter()
            .map(|&x| {
                [0.0, 10.0]
                    .iter()
                    .map(|&y| CPoint::new(x, y, 0.0, 1.0))
                    .collect()
            })
            .collect();
        let knots = [0.0, 0.0, 1.0, 1.0];
        let sheet = Surface::from(
            BSplineSurface::from_data(1, 1, 1, 1, 3, 3, &pw, &knots, &knots).unwrap(),
        );
        let dom = sheet.natural_uv_domain_with_nurb(&k).unwrap();
        let (h, c) = (tol - 1e-12, 1e-9);
        let net = [
            CPoint::new(0.0, 7.0, h - 64.0 * c, 1.0),
            CPoint::new(8.0, 7.0, h + 64.0 * c, 1.0),
            CPoint::new(16.0, 7.0, h - 64.0 * c, 1.0),
        ];
        let arch =
            BSplineCurve::from_data(3, 2, 5, 2, &net, &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).unwrap();
        let bound = |unenclosed: bool| {
            bisected_surface_gap_bound(
                &k,
                &sheet,
                &dom,
                &arch,
                [0.0, 1.0],
                1e-8,
                [tol, tol],
                &Cell::new(0),
                true,
                unenclosed,
                false,
            )
            .unwrap()
        };
        let proved = bound(true).unwrap();
        assert!(proved <= tol && proved >= h, "{proved:e}");
        assert_eq!(with_depth_cap(0, || bound(false)), Some(f64::INFINITY));
        assert_eq!(with_depth_cap(0, || bound(true)), None);
        let public = curve_surface_gap_bound_within(
            &k,
            &sheet,
            &dom,
            &arch,
            [0.0, 1.0],
            1e-8,
            [tol, tol],
            true,
        );
        assert!(public.unwrap().is_some_and(|g| g <= tol));
        let stopped = with_depth_cap(0, || {
            curve_surface_gap_bound_within(
                &k,
                &sheet,
                &dom,
                &arch,
                [0.0, 1.0],
                1e-8,
                [tol, tol],
                true,
            )
        });
        assert_eq!(stopped.unwrap(), None);
    }

    /// A straight edge stored as a fitted spline, against the straight trim it was fitted to, on a tilted plane: control points
    /// at the Greville abscissae of the line, each off it by `wobble` in turn (#24180 W225).
    struct FittedEdge {
        surface: Surface,
        plane: crate::surface::plane::Plane,
        uv: [Point2; 2],
        knots: Vec<f64>,
        degree: usize,
        /// Taken over with its knots as they are: a curve of its own has nearly equal ones made equal.
        borrowed: bool,
    }

    impl FittedEdge {
        fn at(origin: Point3, degree: usize, knots: &[f64]) -> Self {
            use crate::geom::extent2d::Extent2d;
            use crate::math::{Vec2, Vec3};
            let x = Vec3::new(3.0, 4.0, 0.0).unitize().unwrap();
            let z = Vec3::new(-4.0, 3.0, 5.0).unitize().unwrap();
            let y = z.cross(x).unitize().unwrap();
            let domain = Extent2d::from_bounds(-100.0, -100.0, 100.0, 100.0);
            let plane =
                crate::surface::plane::Plane::new(origin, x, y, Vec2::new(1.0, 1.0), &domain);
            let uv = [Point2::new(-20.0, 1.5), Point2::new(45.0, -30.0)];
            Self {
                surface: Surface::from(plane.clone()),
                plane,
                uv,
                knots: knots.to_vec(),
                degree,
                borrowed: false,
            }
        }

        fn ends(&self) -> [f64; 2] {
            [self.knots[0], self.knots[self.knots.len() - 1]]
        }

        /// The edge; `wobble` of its `i`-th control point, along the plane's normal and in it.
        fn edge(&self, wobble: impl Fn(usize) -> [f64; 2]) -> Curve {
            let ([a, b], n) = (self.ends(), self.knots.len() - self.degree - 1);
            let position = self.plane.position();
            let normal = position.x_axis().cross(position.y_axis());
            let points: Vec<CPoint> = (0..n)
                .map(|i| {
                    let greville = self.knots[i + 1..=i + self.degree].iter().sum::<f64>()
                        / self.degree as f64;
                    let t = (greville - a) / (b - a);
                    let uv = Point2::new(
                        self.uv[0].x + (self.uv[1].x - self.uv[0].x) * t,
                        self.uv[0].y + (self.uv[1].y - self.uv[0].y) * t,
                    );
                    let [up, aside] = wobble(i);
                    let p = self.plane.evaluate_point(uv) + normal * up + position.y_axis() * aside;
                    CPoint::new(p.x, p.y, p.z, NOW)
                })
                .collect();
            let edge = NurbCurve::new(points, self.degree, self.knots.clone()).unwrap();
            Curve::from(BSplineCurve::from_nurb(edge, 3, self.borrowed))
        }

        /// The straight trim the edge was fitted to, over `[lo, hi]`: at the edge's own parameters but `late` later. Run the
        /// other way over that range where `back`.
        fn trim(&self, [lo, hi]: [f64; 2], late: f64, back: bool) -> Line {
            use crate::curve::line::BoundedLineOptions;
            use crate::geom::extent1d::Extent1d;
            use crate::math::Vec3;
            let [a, b] = self.ends();
            let way = Vec3::new(
                self.uv[1].x - self.uv[0].x,
                self.uv[1].y - self.uv[0].y,
                0.0,
            ) * (1.0 / (b - a));
            Line::bounded(
                Point3::new(self.uv[0].x, self.uv[0].y, 0.0) - way * (a + late),
                way,
                &Extent1d::from_min_max(lo, hi),
                &BoundedLineOptions {
                    scale: way.length(),
                    dim: 2,
                    nurb: None,
                    inside_out: back,
                },
            )
        }

        /// The largest distance seen between `edge` and the trim's image, at 4,001 parameters of `range`.
        fn seen(&self, edge: &Curve, trim: &Line, [lo, hi]: [f64; 2]) -> f64 {
            let k = Kernel::default();
            (0..=4000)
                .map(|i| {
                    let t = lo + (hi - lo) * f64::from(i) / 4000.0;
                    let uv = trim.evaluate_point(t);
                    edge.evaluate_point(&k, t)
                        .unwrap()
                        .distance(self.plane.evaluate_point(Point2::new(uv.x, uv.y)))
                })
                .fold(0.0, f64::max)
        }
    }

    const CUBIC: [f64; 12] = [2.0, 2.0, 2.0, 2.0, 2.5, 3.25, 3.25, 4.0, 5.0, 5.0, 5.0, 5.0];

    #[test]
    fn a_straight_spline_edge_on_a_plane_is_bounded_by_its_control_points_w225() {
        let k = Kernel::default();
        let tol = 1e-5;
        for (origin, degree, knots) in [
            (Point3::new(1.5, -2.25, 3.75), 3, &CUBIC[..]),
            (Point3::new(13_000.0, -9_000.0, 4_000.0), 3, &CUBIC[..]),
            (
                Point3::new(1.5, -2.25, 3.75),
                2,
                &[0.0, 0.0, 0.0, 0.3, 1.0, 1.0, 1.0][..],
            ),
            (
                Point3::new(1.5, -2.25, 3.75),
                1,
                &[0.0, 0.0, 0.4, 0.7, 1.0, 1.0][..],
            ),
            (
                Point3::new(1.5, -2.25, 3.75),
                5,
                &[
                    -1.0, -1.0, -1.0, -1.0, -1.0, -1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0,
                ][..],
            ),
        ] {
            let fitted = FittedEdge::at(origin, degree, knots);
            let trim = fitted.trim(fitted.ends(), 0.0, false);
            for wobble in [0.0, 1.3e-7, 4e-6] {
                let edge = fitted.edge(|i| {
                    if i % 2 == 0 {
                        [wobble, 0.0]
                    } else {
                        [-wobble, 0.5 * wobble]
                    }
                });
                let [a, b] = fitted.ends();
                for range in [[a, b], [a + 0.21 * (b - a), a + 0.83 * (b - a)]] {
                    let bound =
                        plane_affine_line_trim_gap_bound(&fitted.surface, &edge, &trim, range, tol)
                            .unwrap();
                    let seen = fitted.seen(&edge, &trim, range);
                    // the wobble is at most sqrt(1.25) of `wobble` long, a box round it and the chord's own ends sqrt(3) times 2
                    assert!(
                        bound >= seen,
                        "degree {degree} wobble {wobble:e} {range:?}: {bound:e} under {seen:e}"
                    );
                    assert!(
                        bound <= 4.0 * wobble + 1e-9,
                        "degree {degree} wobble {wobble:e} {range:?}: {bound:e}"
                    );
                    // and the search says the same: within the tolerance (it lets the two slip along each other, so its own
                    // bound can be under the distance at one parameter)
                    let uv = Curve::from(trim.base_with_nurb().unwrap().into_owned());
                    let search =
                        trim_image_gap_bound(&k, &fitted.surface, &edge, &uv, range, 1e-10)
                            .unwrap()
                            .unwrap();
                    assert!(search <= tol, "{search:e} {seen:e}");
                }
            }
        }
    }

    #[test]
    fn a_spline_edge_off_its_trim_is_left_to_the_search_w225() {
        let tol = 1e-5;
        let fitted = FittedEdge::at(Point3::new(1.5, -2.25, 3.75), 3, &CUBIC);
        let [a, b] = fitted.ends();
        let trim = fitted.trim([a, b], 0.0, false);
        let bound = |edge: &Curve, trim: &Line, range, target| {
            plane_affine_line_trim_gap_bound(&fitted.surface, edge, trim, range, target)
        };
        // one control point just past the tolerance, and an edge that bends: no bound within the tolerance, a right one above it
        for off in [1.2e-5, 1e-3] {
            let edge = fitted.edge(|i| if i == 3 { [off, 0.0] } else { [0.0; 2] });
            let at_once = bound(&edge, &trim, [a, b], tol);
            assert!(at_once.is_none_or(|b| b > tol), "{off:e}: {at_once:?}");
            let wide = bound(&edge, &trim, [a, b], 1.0).unwrap();
            assert!(
                wide >= fitted.seen(&edge, &trim, [a, b]) && wide <= 2.0 * off,
                "{off:e}: {wide:e}"
            );
        }
        // straight, but shifted off the plane as a whole: its chord is right, the plane is not under it
        let shifted = fitted.edge(|_| [2e-5, 0.0]);
        assert!(bound(&shifted, &trim, [a, b], tol).unwrap() > tol);
        let straight = fitted.edge(|_| [1e-7, 0.0]);
        assert!(bound(&straight, &trim, [a, b], tol).unwrap() <= tol);
        // a trim that runs on past the edge at both ends covers it as well as one that ends with it
        let longer = fitted.trim([a - 0.4, b + 0.7], 0.0, false);
        assert!(bound(&straight, &longer, [a, b], tol).unwrap() <= tol);
        // one that runs the other way, or at other parameters, is as far off as the two are at one parameter: no yes from it
        for (what, other, least) in [
            ("back", fitted.trim([a, b], 0.0, true), 70.0),
            ("late", fitted.trim([a, b], 0.25, false), 5.0),
        ] {
            let far = bound(&straight, &other, [a, b], tol).unwrap();
            let seen = fitted.seen(&straight, &other, [a, b]);
            assert!(
                far >= seen && seen > least && far < 2.0 * seen,
                "{what}: {far} {seen}"
            );
        }
        // none outside the edge's own range, and none for a knot span the evaluation refuses
        assert_eq!(bound(&straight, &longer, [a, b + 0.5], tol), None);
        let mut tight = FittedEdge::at(
            Point3::new(1.5, -2.25, 3.75),
            2,
            &[0.0, 0.0, 0.0, 0.5, 0.5 + f64::EPSILON, 1.0, 1.0, 1.0],
        );
        tight.borrowed = true;
        let edge = tight.edge(|_| [0.0; 2]);
        assert_eq!(
            plane_affine_line_trim_gap_bound(
                &tight.surface,
                &edge,
                &tight.trim([0.0, 1.0], 0.0, false),
                [0.0, 1.0],
                tol
            ),
            None
        );
    }

    #[test]
    fn plane_affine_fast_path_certifies_lines_and_bsplines_and_falls_back_cleanly() {
        use crate::curve::line::BoundedLineOptions;
        use crate::geom::extent1d::Extent1d;
        use crate::geom::extent2d::Extent2d;
        use crate::math::{Point3, Vec2, Vec3};
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::surface::plane::Plane;

        let k = Kernel::default();
        let x_axis = Vec3::new(3.0, 4.0, 0.0).unitize().unwrap();
        let z_axis = Vec3::new(-4.0, 3.0, 5.0).unitize().unwrap();
        let y_axis = z_axis.cross(x_axis).unitize().unwrap();
        let uv_dom = Extent2d::from_bounds(-10.0, -10.0, 10.0, 10.0);
        let plane = Plane::new(
            Point3::new(1.5, -2.25, 3.75),
            x_axis,
            y_axis,
            Vec2::new(2.0, 3.0),
            &uv_dom,
        );
        let surf = Surface::from(plane.clone());

        let uv0 = Point2::new(-2.0, 1.5);
        let uv1 = Point2::new(4.5, -3.0);
        let p0 = plane.evaluate_point(uv0);
        let p1 = plane.evaluate_point(uv1);

        // 1. Exact on-plane 3D Line + 2D Line UV trim on [0, 1].
        let unit_dom = Extent1d::from_min_max(0.0, 1.0);
        let dp = p1 - p0;
        let duv = Vec3::new(uv1.x - uv0.x, uv1.y - uv0.y, 0.0);
        let c_line_unit = Line::bounded(
            p0,
            dp,
            &unit_dom,
            &BoundedLineOptions {
                scale: dp.length(),
                dim: 3,
                nurb: None,
                inside_out: false,
            },
        );
        let uv_line_same_range = Line::bounded(
            Point3::new(uv0.x, uv0.y, 0.0),
            duv,
            &unit_dom,
            &BoundedLineOptions {
                scale: duv.length(),
                dim: 2,
                nurb: None,
                inside_out: false,
            },
        );
        let b_line = plane_affine_line_trim_gap_bound(
            &surf,
            &Curve::from(c_line_unit.clone()),
            &uv_line_same_range,
            [0.0, 1.0],
            1e-6,
        )
        .unwrap();
        assert!(b_line < 1e-12, "exact on-plane lines bound = {b_line:e}");

        // 2. Inside-out 3D Line + inside-out 2D Line on a sub-interval.
        let c_rev = Line::bounded(
            p0,
            dp,
            &unit_dom,
            &BoundedLineOptions {
                scale: dp.length(),
                dim: 3,
                nurb: None,
                inside_out: true,
            },
        );
        let uv_rev = Line::bounded(
            Point3::new(uv0.x, uv0.y, 0.0),
            duv,
            &unit_dom,
            &BoundedLineOptions {
                scale: duv.length(),
                dim: 2,
                nurb: None,
                inside_out: true,
            },
        );
        let b_rev = plane_affine_line_trim_gap_bound(
            &surf,
            &Curve::from(c_rev),
            &uv_rev,
            [0.2, 0.85],
            1e-6,
        )
        .unwrap();
        assert!(b_rev < 1e-12, "inside_out sub-interval bound = {b_rev:e}");

        // 3. Degree-1 polynomial BSpline 3D curve + degree-1 BSpline UV trim (sub-interval),
        //    plus parity with `trim_image_gap_bound` on offset curves (`1e-7` and `1e-4`).
        let uv_bs = Curve::from(
            BSplineCurve::create_line_segment(
                2,
                Point3::new(uv0.x, uv0.y, 0.0),
                Point3::new(uv1.x, uv1.y, 0.0),
            )
            .unwrap(),
        );
        let bs_range = [0.15, 0.9];
        for shift in [0.0, 1e-7, 1e-4] {
            let off = z_axis * shift;
            let c_bs =
                Curve::from(BSplineCurve::create_line_segment(3, p0 + off, p1 + off).unwrap());
            let fast = plane_affine_trim_gap_bound(&surf, &c_bs, &uv_bs, bs_range, 1e-6).unwrap();
            let general = trim_image_gap_bound(&k, &surf, &c_bs, &uv_bs, bs_range, 1e-10)
                .unwrap()
                .unwrap();
            assert!(
                fast >= shift * (1.0 - 1e-12),
                "shift={shift:e}: fast bound {fast:e} must not underestimate true gap"
            );
            assert!(
                (fast - shift).abs() <= 1e-11_f64.max(1e-6 * shift),
                "shift={shift:e}: fast={fast:e} vs general={general:e}"
            );
            let within = trim_image_gap_bound_within(
                &k,
                &surf,
                &c_bs,
                &uv_bs,
                bs_range,
                1e-10,
                [1e-6, f64::INFINITY],
                None,
            )
            .unwrap()
            .unwrap();
            let same_p = trim_same_parameter_gap_bound_within(
                &k,
                &surf,
                &c_bs,
                &uv_bs,
                bs_range,
                1e-10,
                [1e-6, f64::INFINITY],
                None,
            )
            .unwrap()
            .unwrap();
            assert!(within >= shift * (1.0 - 1e-12));
            assert!(same_p >= shift * (1.0 - 1e-12));
            if shift <= 1e-7 {
                assert!(within <= 1e-6 && same_p <= 1e-6);
            } else {
                assert!(within > 1e-6 && same_p > 1e-6);
            }
        }

        // 4. Far-from-origin coordinates (`1e6`): centered exact-expansion refinement stays tight.
        let far_plane = Plane::new(
            Point3::new(1.2e6, -2.3e6, 3.4e6),
            x_axis,
            y_axis,
            Vec2::new(1.0, 1.0),
            &uv_dom,
        );
        let far_surf = Surface::from(far_plane.clone());
        let fp0 = far_plane.evaluate_point(uv0);
        let fp1 = far_plane.evaluate_point(uv1);
        let far_c = Curve::from(BSplineCurve::create_line_segment(3, fp0, fp1).unwrap());
        let far_bound =
            plane_affine_trim_gap_bound(&far_surf, &far_c, &uv_bs, [0.0, 1.0], 1e-12).unwrap();
        assert!(
            far_bound < 1e-8,
            "far-from-origin exact expansion bound should stay tight, got {far_bound:e}"
        );

        // 4b. Boundary edges lying right on `dom_min`/`dom_max` of a clamping plane:
        // `±w.eval_err` pokes ~1e-15 past the domain boundary, which clamping-overshoot
        // enclosure handles soundly without falling back (crucial for extruded side walls!).
        assert!(!plane.is_out_of_bounds_enabled());
        let b_uv0 = Point2::new(-10.0, -10.0);
        let b_uv1 = Point2::new(-10.0, 10.0);
        let bp0 = plane.evaluate_point(b_uv0);
        let bp1 = plane.evaluate_point(b_uv1);
        let b_dp = bp1 - bp0;
        let b_duv = Vec3::new(0.0, 20.0, 0.0);
        let c_boundary = Line::bounded(
            bp0,
            b_dp,
            &unit_dom,
            &BoundedLineOptions {
                scale: b_dp.length(),
                dim: 3,
                nurb: None,
                inside_out: false,
            },
        );
        let uv_boundary = Line::bounded(
            Point3::new(b_uv0.x, b_uv0.y, 0.0),
            b_duv,
            &unit_dom,
            &BoundedLineOptions {
                scale: b_duv.length(),
                dim: 2,
                nurb: None,
                inside_out: false,
            },
        );
        let b_edge = plane_affine_line_trim_gap_bound(
            &surf,
            &Curve::from(c_boundary.clone()),
            &uv_boundary,
            [0.0, 1.0],
            1e-6,
        )
        .unwrap();
        assert!(
            b_edge < 1e-11,
            "clamping plane boundary-edge bound should certify tightly, got {b_edge:e}"
        );
        // Tiny 1e-13 overshoot of a BSpline trim outside `dom_min` must enclose at least the
        // true clamped surface gap (`1e-13 * sx`).
        let tiny_out = 1.0e-11;
        let uv_tiny_out = Curve::from(
            BSplineCurve::create_line_segment(
                2,
                Point3::new(-10.0 - tiny_out, -10.0, 0.0),
                Point3::new(-10.0 - tiny_out, 10.0, 0.0),
            )
            .unwrap(),
        );
        let b_tiny = plane_affine_trim_gap_bound(
            &surf,
            &Curve::from(c_boundary),
            &uv_tiny_out,
            [0.0, 1.0],
            1e-6,
        )
        .unwrap();
        assert!(
            b_tiny >= tiny_out * 2.0 * (1.0 - 1e-6) && b_tiny < 1e-9,
            "tiny boundary overshoot bound = {b_tiny:e}"
        );

        // 5. Out-of-domain UV trim on a clamping plane MUST return None (fallback).
        let uv_out = Curve::from(
            BSplineCurve::create_line_segment(
                2,
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(12.0, 0.0, 0.0),
            )
            .unwrap(),
        );
        assert_eq!(
            plane_affine_trim_gap_bound(
                &surf,
                &Curve::from(c_line_unit.clone()),
                &uv_out,
                [0.0, 1.0],
                1e-6
            ),
            None
        );

        // 6. Non-plane (bilinear BSplineSurface) and non-affine (degree-2 BSpline) MUST return None.
        let pw: Vec<Vec<CPoint>> = [0.0, 1.0]
            .iter()
            .map(|&u| {
                [0.0, 1.0]
                    .iter()
                    .map(|&v| CPoint::new(u, v, 0.0, 1.0))
                    .collect()
            })
            .collect();
        let knots = [0.0, 0.0, 1.0, 1.0];
        let bspline_surf = Surface::from(
            BSplineSurface::from_data(1, 1, 1, 1, 3, 3, &pw, &knots, &knots).unwrap(),
        );
        assert_eq!(
            plane_affine_trim_gap_bound(
                &bspline_surf,
                &Curve::from(c_line_unit),
                &uv_bs,
                [0.0, 1.0],
                1e-6
            ),
            None
        );
        let quad = Curve::from(
            BSplineCurve::from_data(
                3,
                2,
                5,
                2,
                &[
                    CPoint::new(p0.x, p0.y, p0.z, 1.0),
                    CPoint::new(
                        0.5 * (p0.x + p1.x) + y_axis.x,
                        0.5 * (p0.y + p1.y) + y_axis.y,
                        0.5 * (p0.z + p1.z) + y_axis.z,
                        1.0,
                    ),
                    CPoint::new(p1.x, p1.y, p1.z, 1.0),
                ],
                &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            )
            .unwrap(),
        );
        assert_eq!(
            plane_affine_trim_gap_bound(&surf, &quad, &uv_bs, [0.0, 1.0], 1e-6),
            None
        );

        // 7. Tiny knot span below `EFF_ZERO_SQ` (`basis_eval_into` rejects interior eval) must
        //    decline the affine shortcut rather than returning a finite certificate.
        let tiny_span = 1.0e-25;
        let tiny_3d = Curve::from(
            BSplineCurve::from_data(
                3,
                1,
                3,
                1,
                &[
                    CPoint::new(0.0, 0.0, 0.0, NOW),
                    CPoint::new(0.0, 1.0, 0.0, NOW),
                ],
                &[0.0, 0.0, tiny_span, tiny_span],
            )
            .unwrap(),
        );
        let tiny_uv = Curve::from(
            BSplineCurve::from_data(
                2,
                1,
                3,
                1,
                &[
                    CPoint::new(0.0, 0.0, crate::nurbs::math::NOZ, NOW),
                    CPoint::new(0.0, 1.0, crate::nurbs::math::NOZ, NOW),
                ],
                &[0.0, 0.0, tiny_span, tiny_span],
            )
            .unwrap(),
        );
        assert!(affine_curve_endpoints(&tiny_3d, [0.0, tiny_span], false).is_none());
        assert_eq!(
            analytic_affine_trim_gap_bound(&surf, &tiny_3d, &tiny_uv, [0.0, tiny_span], 1e-6),
            None
        );

        // 8. Interior B-spline evaluation rounding at large offset M must be enclosed by the
        //    affine plane certificate (must not understate the 2^-12 displacement at t = 0.1).
        let big_m = 1.5 * ((1_u64 << 40) as f64) + 2.0 / ((1_u64 << 12) as f64);
        let plane_big = Surface::from(Plane::new(
            Point3::new(-big_m, 0.0, 0.0),
            Vec3::X,
            Vec3::Y,
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(0.0, 0.0, 2.0 * big_m, 2.0),
        ));
        let uv_big = Curve::from(
            BSplineCurve::from_data(
                2,
                1,
                3,
                1,
                &[
                    CPoint::new(big_m, 0.0, crate::nurbs::math::NOZ, NOW),
                    CPoint::new(big_m, 1.0, crate::nurbs::math::NOZ, NOW),
                ],
                &[0.0, 0.0, 1.0, 1.0],
            )
            .unwrap(),
        );
        let c3d_unit = Curve::from(
            BSplineCurve::from_data(
                3,
                1,
                3,
                1,
                &[
                    CPoint::new(0.0, 0.0, 0.0, NOW),
                    CPoint::new(0.0, 1.0, 0.0, NOW),
                ],
                &[0.0, 0.0, 1.0, 1.0],
            )
            .unwrap(),
        );
        let bound_big =
            analytic_affine_trim_gap_bound(&plane_big, &c3d_unit, &uv_big, [0.0, 1.0], 1e-8)
                .unwrap();
        let eval_uv = uv_big.evaluate_point(&k, 0.1).unwrap();
        let eval_c = c3d_unit.evaluate_point(&k, 0.1).unwrap();
        let eval_s = plane_big
            .evaluate_point(&k, Point2::new(eval_uv.x, eval_uv.y))
            .unwrap();
        let actual_gap = eval_c.distance(eval_s);
        assert!(
            bound_big >= actual_gap && bound_big > 1e-8,
            "bound_big={bound_big:e} actual_gap={actual_gap:e}"
        );

        // 9. Opposite-sign cancellation on a degree-1 B-spline with A = 2^52 encloses interior
        //    rounding error.
        let big_a = (1_u64 << 52) as f64;
        let c_cancel = Curve::from(
            BSplineCurve::from_data(
                3,
                1,
                3,
                1,
                &[
                    CPoint::new(2.0, 0.0, -big_a, NOW),
                    CPoint::new(2.0, 0.0, big_a, NOW),
                ],
                &[0.0, 0.0, big_a, big_a],
            )
            .unwrap(),
        );
        let ep_cancel =
            affine_curve_endpoints(&c_cancel, [0.5 * big_a - 1.0, 0.5 * big_a + 1.0], false)
                .unwrap();
        let p_mid = c_cancel.evaluate_point(&k, 0.5 * big_a - 0.25).unwrap();
        let actual_z_err = (p_mid.z - (-0.5)).abs();
        assert!(
            ep_cancel.eval_err[2] >= actual_z_err,
            "eval_err_z={} actual_z_err={}",
            ep_cancel.eval_err[2],
            actual_z_err
        );
    }
}
