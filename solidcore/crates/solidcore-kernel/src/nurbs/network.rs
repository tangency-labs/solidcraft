//! Surfaces through curve networks (Boundary Surface): one non-rational B-spline surface through
//! curves in one direction (a loft that skins them), or through curves in two directions that
//! cross each other (a Gordon surface; with two curves each way, the bilinearly blended Coons
//! patch). A boundary curve may carry a continuity condition with a neighbouring face
//! ([`CrossFace`]): G1, the surface leaves that face tangent to it, or G2, with its normal
//! curvature as well.
//!
//! Upstream: none (not upstream; solidcore-native). Moved from SolidCraft's
//! `crates/kernel/src/network.rs` with its results (#23840): the method below is that
//! construction's, on the kernel's spline space ([`crate::geom::spline_space`]).
//!
//! | Rust                 | Upstream |
//! |----------------------|----------|
//! | [`network_surface`]  | none     |
//! | [`NetCurve`], [`PointCurve`], [`CrossFace`], [`FaceFrame`], [`Condition`] | none |
//! | [`NetworkSurfaceRefusal`]   | none     |
//!
//! Method:
//! - Each curve is measured by (normalised) arc length. Where curves of the two directions cross
//!   (`closest`: refused when they miss by more than the crossing tolerance, or cross twice),
//!   the crossing positions give the network's parameters: `ū_j` (where v-curve `j` crosses the
//!   u-curves) and `v̄_i` the other way, averages of the relative positions over the curves.
//!   With curves in one direction only, `v̄_i` is the mean distance between neighbours (chord
//!   length, NURBS Book §9.2.1 applied across).
//! - Each curve is reparameterised onto the network parameter by a monotone cubic through its
//!   crossings, so that every u-curve passes crossing `j` at `ū_j`; the small gap at a crossing
//!   (within tolerance) is closed by moving each curve onto the crossing's mid-point, the move
//!   spread linearly between crossings.
//! - All curves of one direction, and the cross-boundary derivative functions, are fitted in one
//!   common cubic spline space whose breaks include every crossing parameter (refined where a
//!   fit misses, until each is within tolerance at the quarter points and the midpoint of every
//!   span: a sampled check, not a bound, [`fit_direction`]): so they are compatible from the
//!   start and pass exactly through the crossing points.
//! - The surface is Gordon's `S = P_u + P_v − P_uv` (W. J. Gordon, "Spline-blended surface
//!   interpolation through curve networks", 1969; the NURBS Book, ch. 10, interpolation of a
//!   bidirectional curve network): `P_u` interpolates the u-curves across v (skinning: the same
//!   interpolation applied to every column of control points), `P_v` the v-curves across u, and
//!   `P_uv` the crossing points both ways, by the same two interpolation operators. `S` then
//!   reproduces every curve. Two curves each way and linear operators give the bilinearly blended
//!   Coons patch (S. A. Coons, 1967); curves in one direction only give `S = P_u`.
//! - A continuity condition enters the across-v operator as Hermite end conditions (NURBS Book
//!   §9.2.2): the surface's first (G1) and second (G2) v-derivatives along the boundary curve.
//!   The first lies in the face's tangent plane, pointing away from the face (or into it at the
//!   far end); the second has the normal component `II(T, T)` that matches the face's normal
//!   curvature in that direction (the face's second fundamental form). A curve that crosses
//!   such a boundary is part of the surface, so it must already leave the face tangent to it
//!   (G1) and with its curvature (G2), within tolerance; otherwise the network is refused,
//!   naming the curve.
//! - A condition carries a tangent strength `σ` ([`Condition::strength`], #24168): a factor on
//!   the length of the first cross derivative, `T_σ = σ T`. Tangency fixes the direction in
//!   which the surface leaves the face, not how far it runs that way before it turns; that
//!   length is `σ` times the step to the neighbouring curve. Between crossings the natural
//!   tangent's components `a` (outward) and `c` (along the curve) are both scaled, so the
//!   tangent keeps its direction. At a crossing the field is the crossing curve's derivative
//!   (the surface contains the curve), so that curve's speed where it ends on the conditioned
//!   curve is scaled too: its placement's end slope is `σ` times the end secant
//!   ([`Monotone::with_end_factors`]). Through three nodes or more the placement's end interval
//!   runs its strength-1 cubic at another speed (a quartic change of parameter), so the
//!   placement is as smooth at its inner nodes as at strength 1, and so is the surface. Scaling
//!   the end cubic's slope instead left a jump in the placement's second derivative at the
//!   first inner node: a misfit along the curve that the fit, with a simple knot there, met
//!   only at its finest refinement or not at all (#24168 review). A double knot there in the
//!   fitting space would fit that placement too, but it would leave the whole surface only C1
//!   along that parameter line. The corrections are `σ` times today's, and the whole field is
//!   `σ` times today's (to the shift that closes a crossing's gap, which is not scaled).
//!   Every `σ` in `(0, 3]` keeps the placement increasing for any network (Fritsch and
//!   Carlson's square through two nodes; the change of parameter for any `σ` below 5 through
//!   more), so the field and the crossing curves always agree and no strength in range is
//!   clamped or refused at a crossing; the one exception is a crossing curve between exactly
//!   two conditioned curves both at 3, which stands still at its middle: there it moves only
//!   by the shift that closes its crossings' gaps, and where that does not keep it moving the
//!   fold check below finds the surface without a normal. G2 uses the same `a` and `c`: the normal part
//!   of the second derivative is `II(σ d, σ d) = σ² II(d, d)`, so the normal curvature
//!   `II(d, d) / |d|²` across the curve is the face's at any `σ`. A crossing curve's normal
//!   curvature `d₂·n / |d₁|²` is unchanged by its new speed where it lies in the face; where it
//!   leans out of the face by `θ` (within 1°) its new acceleration along itself adds
//!   `sin θ s'' / s'²`. The G2 check therefore reads each crossing curve on its strength-1
//!   placement ([`Placement::ders_at_one`]): the same curve, so what it accepts does not depend
//!   on the strength, and at strength 1 it is the check as it was.
//! - Where conditions sit both ways, each family's strength speeds the other family's
//!   placements where they leave its curve: `σ_u` the v-curves at the u-curve, `σ_v` the
//!   u-curves at the v-curve. The twist each field asks for at a corner (its derivative along
//!   its own curve) is its strength times the derivative of the step to its neighbour, taken
//!   along curves that the other family's strength speeds there: both twists scale by
//!   `σ_u σ_v` (to the share of the corrections), not by one strength each. Between crossings
//!   a field is `σ`
//!   times its strength-1 value only where the other family's strength is 1: its natural part
//!   is the step between curves of its own family, whose placements the other strength speeds
//!   near the corners (at `[2, 2]` the field is 2.000 to 2.010 times strength 1's, its direction
//!   off by up to 3e-3 rad). The Gregory-weighted residuals take what that leaves as they take
//!   faces that bend differently. A strength of exactly 1 takes the path without it.
//! - A strength above 1 can fold the surface (#24168 review). A surface folds where its normal
//!   `N = S_s × S_t` (`s` along the conditioned curve, `t` across) vanishes: it has no tangent
//!   plane there and turns back over itself. `N` is continuous, so it cannot reverse without
//!   passing through 0: a vanishing normal is also the only way the surface turns inside out.
//!   Across two curves with one condition the section is `p + σ T v + (D − σ T) v²`, whose
//!   derivative `σ T (1 − 2v) + 2 D v` runs along the segment from `σ T` to `2 D − σ T`. With
//!   `T` the natural tangent (along the face's outward direction, as long as the step, at the
//!   angle `φ` to it) and the step square to the curve, its part square to `D` is
//!   `σ |T| sin φ (1 − 2v)`, 0 only at `v = ½`, where its part along `D` is `|D|`. So for
//!   `φ > 0` the section never stops: past `σ = 2 / cos φ` it runs beyond the neighbour and
//!   comes back to it, an overhang, and the surface is regular (its normal turns past 90° from
//!   the face's at large strengths, which is no fold). For `φ = 0` it stops at the neighbour at
//!   `σ = 2` and inside past it: a fold. Two conditions give the cubic Hermite of end slopes `α`
//!   and `β` along the step (in steps); in the plane of the step it stops inside only past
//!   Fritsch and Carlson's square, which `α, β ≤ 3` reach only at its corner `α = β = 3`. More
//!   curves give the operator's cubic through the inner curves as well, which can stop past
//!   the first of them: lines at y = 0, 2.5 and 10 with the edge at 0 stop at `v = 5/12` from
//!   `σ = 25/13`. With crossing curves the surface is not the operator: at each crossing it is
//!   the crossing curve, whose placement increases but between two conditioned curves at 3,
//!   and between crossings the operator carries only the field's part that the crossings do
//!   not (a Coons patch whose crossing lines run along the step does not fold at 3).
//!
//!   So the check ([`check_folds`]) reads the built surface wherever the strength changes it,
//!   which is in general every patch: the operator's basis for an end derivative is a cubic
//!   through the curves, 0 on no span, and the crossing curves' placements change on their end
//!   intervals. On each Bézier patch, in its own unit parameters, `S_s` and `S_t` are
//!   polynomials, and so is `q = |N|² − tol² |S_s|²` (of degrees (10, 10) on a bicubic). It is
//!   at most 0 where the part of `S_t` square to the curve, `|N| / |S_s|`, is within the
//!   field's fitting tolerance `tol` of 0 (1e-4 of the field's size, so the test does not
//!   depend on the network's size): there the construction does not tell the surface from a
//!   singular one. Its Bernstein coefficients bound it on the patch in both parameters
//!   (Farouki and Rajan), each computed with a bound of its rounding ([`Bounded`]: the
//!   extraction's knot insertions, the derivatives, every product): all above their bound,
//!   `q > 0` on the patch; a corner coefficient at or below minus its bound (the value there),
//!   `q ≤ 0` at that corner. A fold across a line has `q ≤ 0` only in a band about
//!   `tol / |∂_t S_t|` wide, which corners at a fixed level miss, so a cell where `N` turns over
//!   (`N·e` changes sign between two corners) while its part square to `e` stays within
//!   `tol |S_s|` everywhere also shows `q ≤ 0`, at the point between ([`folds_across`]). A
//!   cheaper sufficient test for `q > 0` runs first ([`regular_along`]): with `e` the unit
//!   normal at the cell's centre, `N·e` above `tol` times a bound of `|S_s|` on the whole cell.
//!   A patch that is neither shown regular nor shown to fold is quartered, at most
//!   [`FOLD_LEVELS`] times. An overhang's normal turns but does not vanish, so its cells are shown regular
//!   once they are small enough. A surface shown regular on every cell builds.
//!
//!   A defect strength 1 has too is not the strength's. A three-sided patch is singular at its
//!   apex at any strength (`S_s = 0` and `N = 0` there, so `q = 0` and no cell beside it is
//!   shown regular); a field singular on its curve is singular at strength 1 too (the strength
//!   lengthens it, it does not turn it). So where the requested surface is not shown regular
//!   everywhere, the surface with every strength at 1 is built too (the same curves,
//!   crossings and network parameters; its fold check is not run), and both are read in one
//!   space (their knot vectors merged and both nets embedded, so their patches are the same).
//!   A cell counts against the strengths only where strength 1 is shown regular on it. There a
//!   corner where the requested surface folds refuses the strength
//!   ([`NetworkSurfaceRefusal::StrengthFolds`]), and a last cell neither shown regular nor
//!   folded leaves it not proved ([`NetworkSurfaceRefusal::StrengthNotProved`]): building
//!   could build a fold, and refusing it as a fold would claim one that was not shown. A last
//!   cell where strength 1 is not shown regular either is strength 1's and is passed over.
//!   This needs no rule for exact crossings: a crossing curve that stands still has `S_t = 0`
//!   and `q = −tol² |S_s|² < 0` on its column, where strength 1's runs; one kept moving by its
//!   shift is regular where the shift is above the tolerance.
//!
//!   The largest strength that fits is estimated on the cells found: the surface at
//!   `1 + τ (σ − 1)` for each strength `σ` is taken as strength 1's plus `τ` times the change
//!   to the requested one, exact at both ends (and between them for a loft of G1 curves,
//!   linear in the strengths), and bisection gives the largest `τ` shown regular on those
//!   cells. It comes from the two surfaces, not from building again. The refusal names the
//!   checked curve nearest the cells that fold (the first of those as near).
//!
//!   The check's work is fixed: one cell per patch of each surface it reads and
//!   [`FOLD_EXTRA_CELLS`] more, counted over every cell it encloses, with the kernel's cancel
//!   token polled at each; it has no recursion. A cancel stops the construction. Work that
//!   runs out leaves the strength not proved, as the kernel's certificates refuse what they
//!   cannot certify (`docs/definitions-and-certificates.md`, invariant 12): only a strength
//!   above 1 reaches the check, so no network that built without a strength is refused by it.
//!
//!   The check runs only for strengths above 1 (a [`FoldCheck`] is made only there), so a
//!   network whose strengths are all at most 1 is never refused by it, and strength 1 builds
//!   without it, bit for bit the construction without a strength. Below 1 the sections derived
//!   above do not stop: across two curves the part of the section's derivative along `D` at
//!   `φ = 0` is `|D| (σ + 2 (1 − σ) v) ≥ σ |D|`, and two conditions stay inside Fritsch and
//!   Carlson's square.
//! - A surface whose control net doubles back on itself beside a conditioned side is a surface no
//!   body can be stitched from, though it was built: the tangent is as long as the step across,
//!   and the side may bend more tightly than that. A side at strength 1 is then built with a
//!   shorter tangent, at which the net does not double back; the `turns` module has the condition
//!   and its proof. A network whose net does not double back is not touched.
//! - The three surfaces are brought into one space ([`embed`]: Bézier degree elevation and knot
//!   insertion) and summed.
//! - A side may collapse to a point ([`PointCurve`]: the apex of a three-sided patch, where the
//!   two sides beside it meet). The curves through it cross it at the point itself, so the side
//!   stays one point; the surface is singular there, as a three-sided tensor patch must be.
//!
//! - Conditions may sit on the first and last curves of both directions (#23840). Where two
//!   conditioned curves meet, the surface has one twist (its mixed second derivative), and each
//!   cross-boundary field has its own there. They agree only when the two faces bend alike at
//!   the corner (S. A. Coons, 1967: the twist compatibility of a patch with cross-boundary
//!   derivatives). So each field `T` is split into a coarse part `c` (its values at the
//!   crossings, and a twist `X` at a corner: the mean of the two fields' there) and a residual
//!   `ρ = T − c`. The coarse parts give a Boolean sum `C` as above, and each residual is added
//!   with a weight after Gregory (J. A. Gregory, "Smooth interpolation without twist
//!   constraints", 1974; R. E. Barnhill and J. A. Gregory, "Compatible smooth interpolation in
//!   triangles", 1975): `S = C + Σ β(t) ρ(s) a(s)² / (a(s)² + b(t)²)`, with `s` along the
//!   field's curve, `t` across, `β` the across operator's basis for the field's derivative, `a`
//!   the product of the distances to the conditioned crossing curves and `b` the same product
//!   over the conditioned curves of the field's own family ([`Weighted`]). The weights of the
//!   two families add to 1, so `X` cancels and the surface does not depend on it; each weight
//!   is 1 on its own curve and 0 on the crossing ones, so the surface takes each field exactly
//!   along its curve. The squares keep the surface from bending off a face just inside its
//!   edge, which a weight `a / (a + b)` does. A weighted term is not a polynomial: it is
//!   fitted ([`fit_weighted`]) on a mesh graded toward each corner, so that the misfit the two
//!   twists force stays in one small cell there, and a corner whose faces have no common
//!   tangent plane is refused ([`NetworkSurfaceRefusal::CreasedCorner`]). With conditions on
//!   one direction only there is nothing to weight: the construction is the one above.
//! - G2 on curves of both directions (#40199) is the same construction one order further. A
//!   conditioned curve then gives two fields, the surface's first and second derivative across it,
//!   and the corner two more shared derivatives each way: the coarse parts hold the means of the
//!   two fields' `∂ᵐ⁺ⁿ/∂sᵐ∂tⁿ` for `m, n ≤ 2`. The weights' squares leave a residual of the
//!   crossing family with value, slope and second derivative 0 on this curve, so each side has
//!   its own fields exactly. At a corner a surface has one second fundamental form, so two faces
//!   that are both to be matched there must bend alike in every direction, their twist `II(t, b)`
//!   included; where they don't no surface exists and the network is refused
//!   ([`NetworkSurfaceRefusal::CornerBends`]) with the largest difference of their normal
//!   curvatures. What is left to disagree is tangential, how the two parametrisations run
//!   into each other, and bends nothing: only the part of a misfit along the surface's normal
//!   counts toward the fit of a second derivative. G2 on one side meeting G1 on the other asks
//!   for one form at the corner alone, so faces that bend differently build, and the
//!   difference stays in the corner's cell.
//! - Closed curves (#34061): curves of one direction that close on themselves (their ends within
//!   the crossing tolerance) are rings round a tube, and the surface is periodic along them. They
//!   are put in the u-direction. Each ring is read from a seam: with curves across, where the
//!   first of them (as the caller gave them) crosses it, so that the seam is that curve; with
//!   none (a loft of rings), the first ring's start and the nearest point of each next ring to
//!   the seam before it. Round a ring and back to its seam is one more crossing, the seam's
//!   again at `ū = 1`, so the network parameters and each ring's placement run from 0 to 1 as
//!   for an open curve; the placement takes its end slopes from the interval either side of the
//!   seam, so a ring runs through it at one speed. The u-direction's fit and the operator
//!   across the u-curves are then periodic cubic interpolation (values at the breaks but the
//!   last, the seam closing with value, slope and curvature: `Interpolant::periodic`), in the
//!   clamped space, so the rest of the construction (the skin across v, the embeddings, the
//!   Boolean sum) is the one above and the surface is C2 across its seam as at any other break.
//!   Its first and last control columns are then set equal, so its seam is one curve. Which way
//!   round each ring runs: its crossings' order with three curves across or more, else the way
//!   of the ring before it (the nearer way at equal arc length from the seams). A point may be
//!   a ring (a cone's apex). Not built yet, and refused naming the curve: a continuity condition
//!   on a ring; a condition on a curve across a tube is inside the network. A direction of closed
//!   and open curves is refused.
//! - Closed curves both ways (#35149; a torus's network) are the same done for each direction: the
//!   v-curves are read from where the first u-curve crosses them, so the two seams cross at one
//!   corner, at 0 on both, and the v-direction's fit and the operator across the v-curves' places
//!   are periodic too. The surface is C2 across both seams. Between its curves it is as near the
//!   shape they were taken from as cubic interpolation is: of a product `f(u) g(v)` the Boolean
//!   sum leaves the product of the two interpolation errors. It has no side, so a condition on
//!   any of its curves is inside the network, and it takes two curves or more each way
//!   ([`NetworkSurfaceRefusal::ClosedBothWaysOneCurve`]). Few curves, or all on one part of the
//!   way round, can leave both errors large, and the surface pinched or turned over between them:
//!   it is built only where its normal is shown to vanish nowhere, with the strengths' fold
//!   certificate ([`check_ring`]), and refused naming the two neighbours farthest apart
//!   otherwise. With two curves across, which way round the others run is not read from their
//!   order: the likeliest way is built first, and the next ones only where it folds
//!   ([`ring_ways`]; [`first_regular`] says why more than one is built), whichever curve is given
//!   first. Nothing here shows whether two parts of
//!   the surface pass through each other. Its normal `S_u × S_v` is turned to point out of what it
//!   encloses, whatever way its curves run.
//!
//! Deviations: none (no upstream counterpart). Refusals are [`NetworkSurfaceRefusal`]s naming each
//! curve by its family and its index in the caller's list ([`CurveId`]), where the SolidCraft
//! copy formatted a message with its label. Input is hostile: sizes are capped, every
//! evaluation is checked, and nothing here panics. No recursion.

use crate::error::nurbs::NurbsFailure;
use crate::error::{Result, SolidError};
use crate::geom::certified::above;
use crate::geom::spline_space::{
    contract, embed, tensor_fit, Cond, Interpolant, Linear, Monotone, Space, MAX_END_FACTOR,
};
use crate::kernel::Kernel;
use crate::math::{clamp_to, det, Vec3, EFF_ZERO_PARAM};
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::knots::Side;
use crate::nurbs::math::{gamma, CPoint};
use crate::nurbs::srf_basic::Surface;
use crate::nurbs::srf_tool::p1::decompose_to_bez;
use crate::offset::construction::bernstein::{
    cross_bounded, deriv_u3_bounded, deriv_v3_bounded, dot_bounded, Bernstein2, Binomials, Bounded,
    Bounded3,
};
use crate::query::api_queries::point_distance;

pub mod mirror;
pub mod sources;
mod turns;

pub use turns::{FoldTests, SideNote};

const OP: &str = "nurbs::network";

/// Whether `a > b` (false where either is NaN).
fn gt(a: f64, b: f64) -> bool {
    matches!(a.partial_cmp(&b), Some(core::cmp::Ordering::Greater))
}

/// Most curves in one direction of a network. 64 lets a surface run through many sections (a
/// texture lofted through 50 slices, #29082); the fit stays bounded by [`MAX_SPANS`] spans each way,
/// and the crossings to find by at most 64 × 64.
pub const MAX_NETWORK_CURVES: usize = 64;
/// Most spans of the common fitting space in one direction.
const MAX_SPANS: usize = 512;
/// Breaks closer than this are one break ([`sorted_breaks`]): the network parameter carries
/// about 1e-13 of rounding from the curves' crossings, so finer breaks resolve nothing. A
/// corner's graded mesh ([`fit_weighted`]) stops above it.
const BREAK_GAP: f64 = 1e-12;
/// Where the fits of one direction are checked in each span ([`fit_direction`]) and a corner's
/// weighted terms in each cell ([`fit_weighted`]), as fractions of the span or cell: the quarter
/// points and the midpoint. The error of a cubic that meets its data at a
/// cell's ends is `f⁗ h⁴ t²(1 − t)² / 24` (NURBS Book §9.2, Hermite remainder), largest at the
/// midpoint; at the quarter points alone a check sees `t²(1 − t)²` at 9/16 of that peak.
const SAMPLES: [f64; 3] = [0.25, 0.5, 0.75];
/// The largest value, over the cells of a mesh graded by halving toward an end ([`graded`]),
/// of the cubic spline with values 0 at every break, slope 1 at that end and slope 0 at the
/// other, in units of the smallest cell's width `ε` ([`fit_weighted`]). The slopes `m_k` at the
/// breaks follow from the continuity of the second derivative, `h_k m_(k−1) + 2 (h_(k−1) + h_k)
/// m_k + h_(k−1) m_(k+1) = 0`; on cells `ε, ε, 2ε, 4ε, …` they give `m_1 = −0.2743`, and the
/// first cell's cubic `ε (τ (1 − τ)² − m_1 τ² (1 − τ))` peaks at `0.1706 ε`. Each cell further
/// out is twice as wide and its slopes about 0.35 times as large, so the first cell holds the
/// peak (computed for 0 to 12 halvings, with spans beyond the graded ones from a quarter to
/// four times as wide as the last of them).
const CORNER_PEAK: f64 = 0.171;
/// The largest value in a fit's end span, in units of the span's width `h`, of the cubic spline
/// with values 0 at every break, slope 1 at that end and slope `m₁` at the next break: the
/// misfit a slope error of 1 at an end that gives one derivative leaves there
/// ([`fit_direction`]; two derivatives: [`G2_LEAN_PEAK`]). In the end span it
/// is `h (τ (1 − τ)² − m₁ τ² (1 − τ))`. The continuity of the second derivative at the next
/// break gives `2 (h + h₁) m₁ = −h₁ − h m₂`; with `|m₂|` below `|m₁|` (each slope a fraction of
/// the one before), `|m₁| < 1/2` for any next span `h₁` (`2 − √3` on even spans), and the cubic
/// stays below `0.193 h`.
const LEAN_PEAK: f64 = 0.2;
/// [`LEAN_PEAK`] at an end that gives two derivatives (G2). The end span has a knot at its
/// middle and no value there. In units of the span's width, the error with value 0, slope 1 and
/// second derivative 0 at the end is `e = τ + a τ³` up to `τ = 1/2`, and
/// `τ + a τ³ − 8 (1 + a) (τ − 1/2)³` past it (0 at `τ = 1`). Its slope there is `m₁ = −5 − 3a`
/// and its second derivative `−24 − 18a`, which continuity sets to `−λ m₁` for a `λ > 0` that
/// the spans beyond decide: `a = −(24 + 5λ) / (18 + 3λ)`, from −4/3 to −5/3 (−1.455 on even
/// spans). The peak, `(2/3) / √(−3a)`, is then at most 1/3. On even spans the error is 0.227,
/// 0.318 and 0.193 at the samples ([`SAMPLES`]).
const G2_LEAN_PEAK: f64 = 1.0 / 3.0;
/// The misfit a kink leaves at the quarter point nearer it, in units of `h J` (`h` the span's
/// width, `J` the jump of the slope), when the kink sits at a break of equal spans
/// ([`fit_direction`]'s length floor). Take `|x|` (`J = 2`) on breaks at the integers: the
/// spline is even, so its slope at 0 is 0 and the error `e = s − |x|` has the slope `m₀ = −1`
/// there from the right, values 0 at every break, and continuous second derivative at the
/// others: `m_(k−1) + 4 m_k + m_(k+1) = 0`, whose decaying solution is `m_k = m₀ (√3 − 2)^k`.
/// On `[0, 1]`, `e(τ) = m₀ τ (1 − τ)² − m₁ τ² (1 − τ)` with `m₁ = 2 − √3`, which is
/// `−(9 + 3 (2 − √3)) / 64 = −0.1532` at `τ = 1/4`: `0.0766 h J`. Between two pieces of speed
/// `σ` that meet at an angle `θ`, `J = 2 σ sin(θ/2)`, so the misfit is `2 · 0.0766 · L
/// sin(θ/2)` for a span of length `L = σ h`. At `τ = 1/2` the same error is
/// `−(1 + (2 − √3)) / 8`: `0.0792 h J`, 1.035 times this. The late-miss rules judge the quarter
/// points only ([`fit_direction`]).
///
/// It is that value, not a lower bound. Computed for the review of #24604: a kink inside a
/// span leaves as little as 0.060 `h J` on equal spans (17 % into the span), 0.040 on the
/// meshes grading makes, and less in the first spans from the network's end. So the floor
/// stops a kink above [`TANGENT_TOL`] at a break of equal spans; one up to about 1.3 times
/// `TANGENT_TOL` inside the network, and larger ones in the first spans from an end, can be
/// split far enough past the last level of equal spans to be fitted. A lower constant would
/// stop those too, but would also refuse valid smooth input that builds with this one: a line
/// with an arc of radius 1 mm between 20 mm lines, smooth 45° turns of radius 0.5 mm on curves
/// of 80 to 200 mm, at the fit tolerance of 1e-4 mm.
const KINK_QUARTER: f64 = 0.0766;
/// The narrowest half width of an end span where a target gives two derivatives (G2), once
/// the span is at [`fit_direction`]'s last level of equal spans or past it. Its interpolation
/// system has rows of second
/// derivatives that grow as the inverse square of that span's width, and the LU's pivot floor
/// (1e-13 of its largest entry, `crate::geom::spline_space`) refuses the system as singular,
/// an untyped failure, when the end span is about 2.7e-6 wide (a prototype of the system on
/// 8 spans with the end span halved, measured for the design in #24604). A miss
/// splits such an end span only while its half width is at least the floor, which leaves it at
/// least 1e-4 wide, 37 times that; grading leaves it at least 2e-4 wide. A miss that the leans
/// account for has its own floor ([`G2_LEAN_FLOOR`]).
const G2_END_FLOOR: f64 = 1e-4;
/// [`G2_END_FLOOR`] for a miss that the target's leans account for at every sample that misses
/// ([`lean_responses`]). Such a miss falls in proportion to the end span's width (at most
/// `h |d1| sin θ / 3`, [`G2_LEAN_PEAK`]), so the span that fits can be narrower than the
/// general floor leaves it: a line 10 long leaning 0.5° at strength 3 misses by 1.02e-5 at the
/// middle of a span `2^-13` wide, at a tolerance of 1e-5. Such a miss splits the end span while
/// its half width is at least this floor, which leaves it at least 2e-5 wide: 7 times the
/// singular width, so 55 times the pivot at which the LU refuses (it goes as the width squared).
/// Halving reaches a width below 4e-5, where a lean with `|d1| sin θ` up to 0.75 fits at 1e-5; a
/// larger one is refused.
const G2_LEAN_FLOOR: f64 = 2e-5;
/// A span of a cross-boundary field is refused as not fitted only when its half width (in the
/// network parameter) is below this, the width an end span with two derivatives is split to
/// ([`G2_END_FLOOR`]). A field has no tangent whose kink the length rule of a curve could
/// judge: it is made of the face's derivatives, which have a kink where the edge crosses a knot
/// line of the face, and the misfit there falls with the span's width. A field that jumps never
/// fits, and is refused at this width.
const FIELD_FLOOR: f64 = 1e-4;
/// Fewest spans the fitting starts with in one direction.
const MIN_SPANS: usize = 8;
/// Samples of a curve's arc-length table (its joints are added to them).
const TABLE: usize = 256;
/// Most joints of one curve ([`NetCurve::joints`]). A curve with more joints is refused
/// ([`NetworkSurfaceRefusal::TooManyPieces`]). It is above
/// [`sources::MAX_CHAIN_CURVES`], so every chain of sketch curves a source accepts fits; only a
/// chain of a body's edges, which has no limit of its own, can reach it.
const MAX_JOINTS: usize = 1024;
/// How far a curve that crosses a G1 or G2 boundary may lean out of the face's tangent plane
/// there (radians, about 1°).
const TANGENT_TOL: f64 = 0.0175;
/// How much a curve that crosses a G2 boundary may differ from the face's normal curvature in
/// its direction there, relative to that curvature (or to one over the network's size, when
/// larger).
const CURVATURE_TOL: f64 = 0.02;
/// The largest tangent strength ([`Condition::strength`]): the largest factor on a crossing
/// curve's end speed that keeps its placement increasing for any network
/// ([`MAX_END_FACTOR`], Fritsch and Carlson's square), except a crossing curve between exactly
/// two conditioned curves both at this strength, which stops at its middle (the fold check
/// refuses the surface there unless the shift that closes its crossings' gaps keeps it
/// moving). Past
/// it the largest strength that fits would depend on the slope beside the end, so a strength
/// would build on one network and be refused on the next. It bounds the placements only: the
/// section across a conditioned curve can fold at a lower strength (2 across two curves whose
/// step runs along the face), which is checked per network
/// ([`NetworkSurfaceRefusal::StrengthFolds`]).
pub const MAX_STRENGTH: f64 = MAX_END_FACTOR;
/// How far the fit of the corners' weighted terms may take the normal curvature across a G2 side
/// off its face's ([`bend_tolerance`]), relative to that curvature (or to one over the
/// network's size, when larger): a twentieth of what a crossing curve may differ by
/// ([`CURVATURE_TOL`]), so the fit adds little to what the given curves leave.
const BEND_FIT: f64 = 1e-3;
/// How many equal steps the check of a cross-boundary field takes along its curve
/// ([`EndCondition::scale`]).
const FIELD_STEPS: u32 = 32;
/// The smallest tangent strength ([`Condition::strength`]). The construction holds for every
/// strength above 0 (at 0 the crossing curves stand still at the face and the surface has no
/// tangent there); this bound is a choice of how sharp a turn the edge may take. Across two
/// curves the section is the quadratic `p + σ T v + (D − σ T) v²`, whose curvature at the edge
/// is `2 |T × D| / (σ² |T|³)`: it grows as `1 / σ²`. At 0.1 the surface turns 100 times as
/// sharply at the edge as at strength 1, a crease to the eye, while the length that leaves no
/// overshoot past a neighbour, the step's part along the face `D·b` (strength `cos φ`, `φ` the
/// angle between the face and the step), stays within reach for faces up to 84° to the step.
pub const MIN_STRENGTH: f64 = 0.1;

fn bad(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

/// A curve of a network: its points along a parameter running over `[0, 1]` (any regular
/// parameterisation; the network measures its arc length).
pub trait NetCurve {
    /// The point at `t`, or `None` where the curve cannot be evaluated.
    fn point(&mut self, t: f64) -> Option<Vec3>;

    /// A side collapsed to a point (a three-sided patch: the apex where two sides meet). Any
    /// other curve of no length is refused.
    fn is_point(&self) -> bool {
        false
    }

    /// Where two of the curve's pieces meet with the largest change of direction, and that
    /// change (radians, from 0 for pieces that meet tangent to π for one that turns back): named
    /// when the curve cannot be fitted. `None` for a curve of one piece.
    fn sharpest_joint(&self) -> Option<(Vec3, f64)> {
        None
    }

    /// The parameters in `(0, 1)` where two of the curve's pieces meet. The curve may change
    /// speed there, and its derivatives may jump: the network measures it, and fits it, piece by
    /// piece. None for a curve of one piece.
    fn joints(&self) -> Vec<f64> {
        Vec::new()
    }

    /// The least and the greatest height of the curve over the plane through `origin` with the
    /// unit normal `normal`: bounds of the whole curve, not of points on it, each within `slack`
    /// of a height it has. `None` for a curve that is known by its points alone.
    fn heights(&self, origin: Vec3, normal: Vec3, slack: f64) -> Option<[f64; 2]> {
        let _ = (origin, normal, slack);
        None
    }
}

/// A side of a network collapsed to one point: the apex of a three-sided patch, where the two
/// sides beside it meet.
pub struct PointCurve(pub Vec3);

impl NetCurve for PointCurve {
    fn point(&mut self, _: f64) -> Option<Vec3> {
        Some(self.0)
    }

    fn is_point(&self) -> bool {
        true
    }
}

/// A face along a boundary curve, seen from a point of the curve.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceFrame {
    /// The face's unit normal there.
    pub normal: Vec3,
    /// A unit vector in the face's tangent plane, square to the curve, pointing away from the
    /// face (out across its edge).
    pub outward: Vec3,
    /// The face's second fundamental form against `normal` (`II(w, w)`: the normal component of
    /// the second derivative of a curve on the face with first derivative `w`), in the
    /// orthonormal basis of the tangent asked about `t` (made unit in the tangent plane, running
    /// the way it was given) and `outward` `b`: `[II(t, t), II(t, b), II(b, b)]`.
    pub form: [f64; 3],
}

/// The face a boundary curve runs along: its frame at a point of the curve (`tangent`: the
/// curve's direction there, either way).
pub trait CrossFace {
    /// The frame at `at`, or `None` where the face cannot be evaluated there.
    fn frame(&mut self, at: Vec3, tangent: Vec3) -> Option<FaceFrame>;
}

/// How smoothly a surface meets a neighbouring face across a boundary curve.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Continuity {
    /// Position only.
    #[default]
    G0,
    /// Tangent: the same tangent plane along the curve.
    G1,
    /// Curvature: the same tangent plane and normal curvature along the curve.
    G2,
}

impl Continuity {
    /// The number of cross-boundary derivatives it fixes.
    pub fn order(self) -> usize {
        match self {
            Continuity::G0 => 0,
            Continuity::G1 => 1,
            Continuity::G2 => 2,
        }
    }
}

/// A boundary curve's continuity with the face beside it.
pub struct Condition<'a> {
    /// How smoothly the surface meets the face.
    pub continuity: Continuity,
    /// The face.
    pub face: Box<dyn CrossFace + 'a>,
    /// The tangent strength (G1 and G2): a factor on the length of the surface's tangent across
    /// the curve, 1 for the step to the neighbouring curve. Less than 1 turns sooner after the
    /// edge, more than 1 follows the face further. From [`MIN_STRENGTH`] to [`MAX_STRENGTH`];
    /// the module documentation derives what it scales.
    pub strength: f64,
}

impl<'a> Condition<'a> {
    /// The condition with `continuity` against `face`, at strength 1.
    pub fn new(continuity: Continuity, face: Box<dyn CrossFace + 'a>) -> Condition<'a> {
        Condition {
            continuity,
            face,
            strength: 1.0,
        }
    }
}

/// One curve of a network: the curve, and its continuity with a face.
pub struct NetworkCurve<'a> {
    /// The curve.
    pub curve: Box<dyn NetCurve + 'a>,
    /// Its continuity with the face beside it, that face and the tangent strength.
    pub condition: Option<Condition<'a>>,
}

/// The two directions of a network, as the caller gave them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    /// The curves given first (`u`).
    U,
    /// The curves given second (`v`).
    V,
}

/// A curve of a network as the caller gave it: its family and its index in that list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CurveId {
    /// Which list.
    pub family: Family,
    /// Its index there.
    pub index: usize,
}

/// The tolerances of a network (mm): how close curves must come to cross, and how far the fitted
/// curves may stray from the given ones.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tolerances {
    /// How close two curves must come to cross.
    pub cross: f64,
    /// How far a fitted curve may stray from the given one.
    pub fit: f64,
}

/// What a fit that could not be made close enough was fitting ([`NetworkSurfaceRefusal::NotFitted`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fitted {
    /// The curve itself.
    Curve(CurveId),
    /// The surface's cross-boundary tangent along the curve.
    CrossTangent(CurveId),
}

/// Why a network has no surface here, naming its curves as the caller gave them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NetworkSurfaceRefusal {
    /// The curve has more than [`MAX_JOINTS`] joints (one more piece than joints).
    TooManyPieces {
        /// The curve.
        curve: CurveId,
    },
    /// The curve cannot be evaluated somewhere along it.
    NotEvaluated {
        /// The curve.
        curve: CurveId,
    },
    /// A point (a side collapsed to a point) that moves.
    PointMoves {
        /// The point.
        curve: CurveId,
    },
    /// A point with a continuity condition.
    PointConditioned {
        /// The point.
        curve: CurveId,
    },
    /// A condition whose tangent strength is not a number from [`MIN_STRENGTH`] to
    /// [`MAX_STRENGTH`].
    StrengthOutOfRange {
        /// The conditioned curve.
        curve: CurveId,
        /// The strength it was given.
        strength: f64,
    },
    /// A curve of no length.
    NoLength {
        /// The curve.
        curve: CurveId,
    },
    /// Two curves that pass `gap` apart near `at`, more than the crossing tolerance `tol`.
    Miss {
        /// The u-curve.
        a: CurveId,
        /// The v-curve.
        b: CurveId,
        /// How far apart they pass (mm).
        gap: f64,
        /// Where they come closest.
        at: [f64; 3],
        /// The crossing tolerance (mm).
        tol: f64,
    },
    /// Two curves that cross more than once.
    CrossTwice {
        /// The u-curve.
        a: CurveId,
        /// The v-curve.
        b: CurveId,
    },
    /// A fit that cannot be made within its tolerance.
    NotFitted {
        /// What was being fitted.
        what: Fitted,
        /// How far off the best fit is (mm).
        off: f64,
        /// The curve's sharpest joint where it turns, and by how much (radians).
        joint: Option<([f64; 3], f64)>,
    },
    /// A curve crossed out of order.
    CrossedOutOfOrder {
        /// The curve.
        curve: CurveId,
    },
    /// More than [`MAX_NETWORK_CURVES`] curves in one direction.
    TooManyCurves,
    /// Closed curves in both directions (a network round a torus) with one curve alone in one of
    /// them, which says nothing of the way round across it.
    ClosedBothWaysOneCurve {
        /// The curve alone in its direction.
        curve: CurveId,
    },
    /// A point among closed curves both ways: every curve of such a network runs round it.
    PointOnRing {
        /// The point.
        curve: CurveId,
    },
    /// The surface through closed curves both ways is not shown to have a normal near `at`: it
    /// pinches or turns over on itself there, or comes too near it to tell, as it does where its
    /// curves leave too much of the way round to be made up.
    RingFolds {
        /// The two neighbours farthest apart round it ([`NetworkSides::widest`]).
        between: [CurveId; 2],
        /// A point where it was not shown.
        at: [f64; 3],
    },
    /// Whether the surface through closed curves both ways has a normal everywhere was not
    /// decided: the work of showing it ran out. Nothing is known of where it would not.
    RingUndecided {
        /// The two neighbours farthest apart round it ([`NetworkSides::widest`]).
        between: [CurveId; 2],
    },
    /// Two closed curves of one direction that meet, in a network closed both ways that doesn't
    /// build: no surface passes between them there.
    RingCurvesMeet {
        /// The first.
        a: CurveId,
        /// The second.
        b: CurveId,
        /// Where they meet.
        at: [f64; 3],
    },
    /// Two closed curves across the others of a network closed both ways leave open which way
    /// round `curve` runs beside its neighbours: turned round, it gives another surface that has
    /// a normal everywhere too, and nothing about the curves prefers either ([`ring_ways`]).
    RingEitherWay {
        /// The curve.
        curve: CurveId,
    },
    /// A closed curve and an open one in the same direction: the curves of a direction are all
    /// closed (rings round a tube) or all open.
    ClosedAndOpen {
        /// The closed curve.
        closed: CurveId,
        /// The open curve.
        open: CurveId,
    },
    /// A continuity condition on a closed curve, which is not built yet.
    ClosedConditioned {
        /// The curve.
        curve: CurveId,
    },
    /// Continuity conditions on curves of both directions, with fewer than two curves in one of
    /// them.
    ConditionsBothWays,
    /// Two conditioned curves, one of each direction, that meet where their faces have no
    /// common tangent plane: no surface is tangent to both faces there.
    ///
    /// Faces closer than the 1° of [`NetworkSurfaceRefusal::LeavesFace`] share one here. Each
    /// curve at such a corner is then a crossing curve that leans out of the other's face by
    /// at most the angle between the faces, and is fitted as any such curve is, with that
    /// face's tangent as its end derivative: an angle that fit cannot take is refused as
    /// [`NetworkSurfaceRefusal::LeansOffFace`]. A corner that builds is off each face by at
    /// most the angle between them, at the corner, and tangent to it beyond the end span of
    /// the curve's fit.
    CreasedCorner {
        /// The u-curve.
        u: CurveId,
        /// The v-curve.
        v: CurveId,
        /// The corner, where the two curves cross.
        at: [f64; 3],
        /// The angle between the two faces' normals there (degrees).
        degrees: f64,
    },
    /// Two G2 curves, one of each direction, that meet where their faces share a tangent plane
    /// but bend differently: a surface has one second fundamental form at a point, so none has
    /// the curvature of both faces there. The faces' own curves at the corner may agree and
    /// their twists still differ (a plane and a saddle through its edge), which no check of a
    /// crossing curve sees.
    CornerBends {
        /// The u-curve.
        u: CurveId,
        /// The v-curve.
        v: CurveId,
        /// The corner, where the two curves cross.
        at: [f64; 3],
        /// The largest difference of the two faces' normal curvatures there, over the
        /// directions of their tangent plane (per mm).
        difference: f64,
    },
    /// The surface where two conditioned curves, one of each direction, meet cannot be fitted
    /// within its tolerance in the most spans allowed.
    CornerNotFitted {
        /// The u-curve.
        u: CurveId,
        /// The v-curve.
        v: CurveId,
        /// How far off the best fit is (mm, or mm per unit of the network parameter for a
        /// tangent).
        off: f64,
    },
    /// Fewer than two curves in one direction and no crossing curves.
    TooFewCurves,
    /// One curve in one direction, crossed, with no condition.
    OneCurve,
    /// A point that stands for more than one side, or with no curve running from it.
    PointMisplaced,
    /// A curve crossing the others out of order, or two of them at one point.
    OutOfOrder {
        /// The curve.
        curve: CurveId,
    },
    /// Two curves of a loft that meet at an end the other curves do not reach.
    MeetAtEnd {
        /// The first.
        a: CurveId,
        /// The second.
        b: CurveId,
    },
    /// A point inside the network.
    PointInside {
        /// The point.
        curve: CurveId,
    },
    /// A condition on a curve inside the network.
    ConditionInside {
        /// The curve.
        curve: CurveId,
    },
    /// A crossing curve that crosses the lone conditioned curve partway along.
    MustStartOn {
        /// The crossing curve.
        v: CurveId,
        /// The conditioned curve.
        u: CurveId,
    },
    /// A crossing curve with no direction where it meets the conditioned curve.
    NoDirection {
        /// The crossing curve.
        v: CurveId,
        /// The conditioned curve.
        u: CurveId,
    },
    /// A crossing curve that meets the conditioned curve at an angle to its face.
    LeavesFace {
        /// The crossing curve.
        v: CurveId,
        /// The conditioned curve.
        u: CurveId,
        /// The conditioned curve's continuity.
        continuity: Continuity,
        /// The angle to the face (degrees).
        degrees: f64,
    },
    /// A curve that crosses a conditioned curve with its tangent leaning out of that curve's
    /// face by less than [`NetworkSurfaceRefusal::LeavesFace`] refuses, but by more than its
    /// fit can take: the curve is fitted with the face's tangent as its end derivative, so the
    /// lean is a slope error at its end ([`LEAN_PEAK`]).
    LeansOffFace {
        /// The curve that leans.
        curve: CurveId,
        /// The conditioned curve whose face it leans out of.
        boundary: CurveId,
        /// The angle between its tangent and the face's tangent plane (degrees).
        degrees: f64,
        /// The conditioned curve's tangent strength ([`Condition::strength`]). The slope error
        /// is the lean times the crossing curve's speed there, which the strength scales: above
        /// 1 a lean that builds at strength 1 can be refused.
        strength: f64,
    },
    /// A crossing curve that turns back over the face of the conditioned curve.
    TurnsBack {
        /// The crossing curve.
        v: CurveId,
        /// The conditioned curve.
        u: CurveId,
    },
    /// A crossing curve whose normal curvature at the G2 curve is not the face's.
    CurvatureOff {
        /// The crossing curve.
        v: CurveId,
        /// The conditioned curve.
        u: CurveId,
        /// The crossing curve's normal curvature (per mm).
        got: f64,
        /// The face's (per mm).
        want: f64,
    },
    /// The surface's tangent across the conditioned curve would turn back over its face.
    TangentTurnsBack {
        /// The conditioned curve.
        curve: CurveId,
    },
    /// A tangent strength above 1 that would fold the surface: its normal would vanish (to the
    /// field's tolerance) where strength 1's does not, so it turns back over itself there
    /// ([`check_folds`]). A crossing curve that stops between two conditioned curves at
    /// [`MAX_STRENGTH`] ([`Monotone::with_end_factors`]) is one such place.
    StrengthFolds {
        /// The conditioned curve whose strength makes the fold: the checked one nearest it.
        curve: CurveId,
        /// The strength it was given.
        strength: f64,
        /// An estimate of the largest strength that fits there, the other strengths above 1
        /// brought toward 1 in the same proportion: the largest shown regular where the
        /// fold was found, on the surface taken as strength 1's plus the same part of the
        /// change to the requested one. For a loft of G1 curves that is the surface at that
        /// strength. Elsewhere (crossing curves, G2) a strength below it can still fold; it is
        /// checked again when it is given.
        largest: f64,
    },
    /// A tangent strength above 1 that the fold check could not decide ([`check_folds`]): the
    /// surface is not shown regular there and not shown to fold, while strength 1 is shown
    /// regular; or the check's work ran out, or strength 1's surface could not be made to
    /// compare with.
    StrengthNotProved {
        /// The conditioned curve.
        curve: CurveId,
        /// The strength it was given.
        strength: f64,
        /// The largest strength shown to fit where the check could decide (an estimate, as
        /// [`NetworkSurfaceRefusal::StrengthFolds`]'s); 1 where it could not.
        largest: f64,
    },
    /// The face along the conditioned curve cannot be evaluated at `at`.
    FaceNotEvaluated {
        /// The conditioned curve.
        curve: CurveId,
        /// Where.
        at: [f64; 3],
    },
    /// The face along the conditioned curve has no normal.
    FaceNoNormal {
        /// The conditioned curve.
        curve: CurveId,
    },
    /// The conditioned curve runs along its face's normal.
    AlongNormal {
        /// The conditioned curve.
        curve: CurveId,
    },
    /// The face along the conditioned curve has no outward direction.
    NoOutward {
        /// The conditioned curve.
        curve: CurveId,
    },
    /// A curve crosses the others at the end of some and partway along others.
    CrossEndAndPartway,
    /// The one curve across crosses the others at opposite ends: at the start of one and the end
    /// of another, so they can't be lined up through it.
    CrossOppositeEnds {
        /// The curve across.
        curve: CurveId,
    },
    /// The curves cross out of order.
    CrossOutOfOrder,
    /// Two curves cross the others at the same place.
    SamePlace,
    /// Two curves of a loft that lie on each other.
    OnEachOther {
        /// The first.
        a: CurveId,
        /// The second.
        b: CurveId,
    },
    /// The construction's spline space (`geom::spline_space`) failed on the network: a fit or an
    /// operator whose system is singular, whose knots or parameters it refuses, or that gives
    /// no finite answer. `failure` is the spline space's reason; `what` is the fit it was making
    /// where that fit is one curve's (a curve's reparametrisation, or the fit of a curve or of a
    /// cross-boundary tangent on the shared mesh), and `None` where it is shared by the curves
    /// of a direction.
    FitFailed {
        /// What the fit was fitting, where it is one curve's.
        what: Option<Fitted>,
        /// The spline space's reason.
        failure: NurbsFailure,
    },
    /// A curve that is to leave its mirror plane square, and cannot ([`mirror::set_conditions`]).
    Mirror {
        /// The curve.
        curve: CurveId,
        /// Why.
        problem: mirror::MirrorRefusal,
    },
}

/// The step error `e` of a fit of `what` (`None`: a fit the curves of a direction share): a
/// failure of the spline space becomes [`NetworkSurfaceRefusal::FitFailed`] with its reason,
/// so it is not passed on as a bare status; any other step error is passed on unchanged.
fn fit_failed(e: Stop, what: Option<Fitted>) -> Stop {
    match e {
        Stop::Failed(f) if f.operation() == crate::geom::spline_space::OP => {
            match f.nurbs_failure() {
                Some(&failure) => Stop::Refused(NetworkSurfaceRefusal::FitFailed { what, failure }),
                None => Stop::Failed(f),
            }
        }
        other => other,
    }
}

/// What stops a construction step: a refusal, or a failure of the kernel.
#[derive(Debug)]
enum Stop {
    Refused(NetworkSurfaceRefusal),
    Failed(SolidError),
}

impl From<SolidError> for Stop {
    fn from(e: SolidError) -> Self {
        Stop::Failed(e)
    }
}

impl From<NetworkSurfaceRefusal> for Stop {
    fn from(r: NetworkSurfaceRefusal) -> Self {
        Stop::Refused(r)
    }
}

type Step<T> = std::result::Result<T, Stop>;

fn refuse<T>(r: NetworkSurfaceRefusal) -> Step<T> {
    Err(Stop::Refused(r))
}

fn internal(reason: &'static str) -> Stop {
    Stop::Failed(bad(reason))
}

/// The curves the fitted functions share, borrowed for one use: a failure, not a panic, if
/// they are borrowed already.
fn borrowed<T>(cell: &std::cell::RefCell<T>) -> Step<std::cell::RefMut<'_, T>> {
    cell.try_borrow_mut()
        .map_err(|_| internal("the network's curves borrowed twice"))
}

/// Whether every component of `v` is finite.
fn finite(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

/// The shortest vector [`unit`] makes unit: the floor of the SolidCraft copy this construction
/// moved from (its `normalized`, at that crate's `EPS`), so a face frame refuses where that copy
/// refused (a normal, a tangent or an outward direction that all but vanishes).
const UNIT_FLOOR: f64 = 1e-9;

/// `v` made unit, or `None` for a vector no longer than [`UNIT_FLOOR`] or not finite.
fn unit(v: Vec3) -> Option<Vec3> {
    let len = v.length();
    (gt(len, UNIT_FLOOR) && len.is_finite()).then(|| v / len)
}

/// The distance from `p` to the segment from `a` to `b`.
fn dist_to_segment(p: Vec3, a: Vec3, b: Vec3) -> f64 {
    let ab = b - a;
    let len2 = ab.length_squared();
    let t = if len2 > 0.0 {
        ((p - a).dot(ab) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (a + ab * t).distance(p)
}

/// A curve measured by arc length: `point(s)` with `s` in `[0, 1]` (reversed when `flipped`).
///
/// The arc length is measured along a table of samples: evenly spaced in the curve's parameter,
/// with the curve's joints added. An inner even sample within half a cell of a joint is left out,
/// so no cell is longer than one and a half even cells and none between a joint and an even sample
/// is shorter than half of one: a cell much smaller than its neighbour would amplify the rounding
/// in its chord and in a piece's end slope read inside it, or make its piece's spline singular.
/// Between the samples the curve's parameter follows a cubic spline through them, one per piece
/// between joints ([`Piece`]), so the curve is as smooth along `s` as it is along its own
/// parameter.
struct Track<'a> {
    id: CurveId,
    curve: Box<dyn NetCurve + 'a>,
    /// Normalised arc length at each table sample, and the sample.
    s: Vec<f64>,
    pts: Vec<Vec3>,
    /// The map from `s` to the curve's parameter, piece by piece (none for a point).
    pieces: Vec<Piece>,
    /// Normalised arc length at each of the curve's joints (in its own direction).
    joints: Vec<f64>,
    length: f64,
    flipped: bool,
    /// A side collapsed to a point ([`PointCurve`]).
    point: bool,
    /// The finite-difference step of [`Track::ders`]: a quarter of the smallest cell between
    /// the evenly spaced samples the table keeps.
    step: f64,
    /// The curve's sharpest joint ([`NetCurve::sharpest_joint`]).
    joint: Option<(Vec3, f64)>,
    condition: Option<Condition<'a>>,
    /// A closed curve (its ends meet within the crossing tolerance): its parameter wraps, and it
    /// runs from `offset` (normalised arc length along the curve as given), its seam.
    closed: bool,
    offset: f64,
}

/// One piece of a curve, between two of its joints or ends: a cubic spline from normalised arc
/// length to the curve's parameter through the table samples on the piece, with its slopes at the
/// ends (interpolation with end derivatives and knots by averaging, the NURBS Book §9.2.1–9.2.2).
struct Piece {
    /// The piece's ends: arc length and parameter.
    s: [f64; 2],
    t: [f64; 2],
    space: Space,
    ctrl: Vec<f64>,
}

impl Piece {
    /// The piece through `nodes` (arc length, parameter), both increasing, with the slopes
    /// `dt/ds` at its ends (none where the curve stands still); a sample that doesn't move along
    /// the curve adds nothing and is left out. None for a piece of no length.
    fn new(nodes: &[(f64, f64)], slopes: [Option<f64>; 2]) -> Result<Option<Piece>> {
        let mut kept: Vec<(f64, f64)> = Vec::new();
        for &n in nodes {
            if kept.last().is_none_or(|l| n.0 > l.0) {
                kept.push(n);
            }
        }
        let (Some(&first), Some(&last)) = (kept.first(), kept.last()) else {
            return Ok(None);
        };
        if kept.len() < 2 {
            return Ok(None);
        }
        let mut conds: Vec<Cond> = kept.iter().map(|n| Cond { t: n.0, der: 0 }).collect();
        let mut data: Vec<f64> = kept.iter().map(|n| n.1).collect();
        for (at, slope) in [first.0, last.0].into_iter().zip(slopes) {
            if let Some(m) = slope {
                conds.push(Cond { t: at, der: 1 });
                data.push(m);
            }
        }
        let interp = Interpolant::lowest(conds, first.0, last.0)?;
        let ctrl = interp.fit(&data)?;
        Ok(Some(Piece {
            s: [first.0, last.0],
            t: [first.1, last.1],
            space: interp.space().clone(),
            ctrl,
        }))
    }

    /// The curve's parameter at arc length `s` (on the piece).
    fn param(&self, s: f64) -> Result<f64> {
        let t = self
            .space
            .eval(&self.ctrl, clamp_to(s, self.s[0], self.s[1]), 0)?;
        Ok(clamp_to(t, self.t[0], self.t[1]))
    }
}

impl<'a> Track<'a> {
    fn new(id: CurveId, c: NetworkCurve<'a>) -> Step<Track<'a>> {
        let NetworkCurve {
            mut curve,
            condition,
        } = c;
        if let Some(c) = &condition {
            if !(MIN_STRENGTH..=MAX_STRENGTH).contains(&c.strength) {
                return refuse(NetworkSurfaceRefusal::StrengthOutOfRange {
                    curve: id,
                    strength: c.strength,
                });
            }
        }
        let mut joints = curve.joints();
        if joints.len() > MAX_JOINTS {
            return refuse(NetworkSurfaceRefusal::TooManyPieces { curve: id });
        }
        joints.retain(|j| j.is_finite() && *j > 0.0 && *j < 1.0);
        joints.sort_by(f64::total_cmp);
        joints.dedup();
        // The evenly spaced samples and the joints. An inner sample within half a cell of a joint
        // is left out, so no cell between a joint and an even sample is shorter than half an even
        // cell, and none is longer than one and a half. An end sample is left out only for a
        // joint within 1e-9 of it.
        let half = 0.5 / TABLE as f64;
        let mut t: Vec<(f64, bool)> = (0..=TABLE)
            .filter(|&k| {
                let tk = k as f64 / TABLE as f64;
                let near = if k == 0 || k == TABLE { 1e-9 } else { half };
                !joints.iter().any(|j| (j - tk).abs() <= near)
            })
            .map(|k| (k as f64 / TABLE as f64, false))
            .chain(joints.iter().map(|j| (*j, true)))
            .collect();
        t.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (t, is_joint): (Vec<f64>, Vec<bool>) = t.into_iter().unzip();
        let point = curve.is_point();
        let mut at = |tk: f64| -> Step<Vec3> {
            curve.point(tk).filter(|p| finite(*p)).ok_or(Stop::Refused(
                NetworkSurfaceRefusal::NotEvaluated { curve: id },
            ))
        };
        let mut pts = Vec::new();
        for &tk in &t {
            pts.push(at(tk)?);
        }
        let mut s = vec![0.0];
        let mut acc = 0.0;
        for w in pts.windows(2) {
            if let [a, b] = w {
                acc += a.distance(*b);
            }
            s.push(acc);
        }
        if point {
            // Its parameter runs evenly: every value is the same point.
            if acc > 1e-9 || !acc.is_finite() {
                return refuse(NetworkSurfaceRefusal::PointMoves { curve: id });
            }
            if condition
                .as_ref()
                .is_some_and(|c| c.continuity != Continuity::G0)
            {
                return refuse(NetworkSurfaceRefusal::PointConditioned { curve: id });
            }
            let step = step(&t);
            return Ok(Track {
                id,
                curve,
                s: t,
                pts,
                pieces: Vec::new(),
                joints: Vec::new(),
                length: 0.0,
                flipped: false,
                point,
                step,
                joint: None,
                condition: None,
                closed: false,
                offset: 0.0,
            });
        }
        if !(acc > 1e-9 && acc.is_finite()) {
            return refuse(NetworkSurfaceRefusal::NoLength { curve: id });
        }
        for x in &mut s {
            *x /= acc;
        }
        // The pieces between joints, each through its samples (a joint ends one and starts the
        // next), with dt/ds at its ends: the normalised length over the curve's speed there, from
        // a one-sided difference of second order inside the piece, a 64th of its end cell long.
        let mut slope = |t0: f64, h: f64| -> Step<Option<f64>> {
            let (a, b, c) = (at(t0)?, at(t0 + h)?, at(t0 + 2.0 * h)?);
            let speed = ((b - a) * 4.0 - (c - a)).length() / (2.0 * h.abs());
            Ok((speed.is_finite() && speed > 1e-9 * acc).then(|| acc / speed))
        };
        let tt = |i: usize| t.get(i).copied().ok_or_else(|| internal("a table index"));
        let ss = |i: usize| s.get(i).copied().ok_or_else(|| internal("a table index"));
        let mut pieces = Vec::new();
        let mut from = 0;
        for k in 1..t.len() {
            if is_joint.get(k).copied().unwrap_or(false) || k + 1 == t.len() {
                let nodes: Vec<(f64, f64)> = (from..=k)
                    .map(|i| Ok((ss(i)?, tt(i)?)))
                    .collect::<Step<_>>()?;
                let (t0, t1, tk, tk1) = (tt(from)?, tt(from + 1)?, tt(k)?, tt(k - 1)?);
                let slopes = [slope(t0, (t1 - t0) / 64.0)?, slope(tk, -(tk - tk1) / 64.0)?];
                let piece = Piece::new(&nodes, slopes)
                    .map_err(|e| fit_failed(e.into(), Some(Fitted::Curve(id))))?;
                if let Some(piece) = piece {
                    pieces.push(piece);
                }
                from = k;
            }
        }
        let joints = s
            .iter()
            .zip(&is_joint)
            .filter(|(_, j)| **j)
            .map(|(x, _)| *x)
            .collect();
        let even: Vec<f64> = s
            .iter()
            .zip(&is_joint)
            .filter(|(_, j)| !**j)
            .map(|(x, _)| *x)
            .collect();
        let condition = condition.filter(|c| c.continuity != Continuity::G0);
        let step = step(&even);
        let joint = curve.sharpest_joint();
        Ok(Track {
            id,
            curve,
            s,
            pts,
            pieces,
            joints,
            length: acc,
            flipped: false,
            point,
            step,
            joint,
            condition,
            closed: false,
            offset: 0.0,
        })
    }

    /// The normalised arc length `s` in the curve's current direction and from its seam, of the
    /// one `raw` along the curve as given: the inverse of the map [`Track::point`] reads by.
    fn s_of_raw(&self, raw: f64) -> f64 {
        let r = if self.closed {
            (raw - self.offset).rem_euclid(1.0)
        } else {
            raw
        };
        if self.flipped {
            1.0 - r
        } else {
            r
        }
    }

    fn continuity(&self) -> Continuity {
        self.condition
            .as_ref()
            .map_or(Continuity::G0, |c| c.continuity)
    }

    /// The tangent strength of its condition (1 without one).
    fn strength(&self) -> f64 {
        self.condition.as_ref().map_or(1.0, |c| c.strength)
    }

    /// The point at normalised arc length `s` (clamped to `[0, 1]`; on a closed curve, from its
    /// seam, wrapping round).
    fn point(&mut self, s: f64) -> Step<Vec3> {
        let s = if self.flipped { 1.0 - s } else { s };
        let s = if self.closed {
            (s + self.offset).rem_euclid(1.0)
        } else {
            s.clamp(0.0, 1.0)
        };
        let k = self
            .pieces
            .partition_point(|p| p.s[1] < s)
            .min(self.pieces.len().saturating_sub(1));
        let t = match self.pieces.get(k) {
            Some(piece) => piece.param(s)?,
            // A point: every parameter is the point.
            None => s,
        };
        let id = self.id;
        self.curve
            .point(t)
            .filter(|p| finite(*p))
            .ok_or(Stop::Refused(NetworkSurfaceRefusal::NotEvaluated {
                curve: id,
            }))
    }

    /// Normalised arc length at the curve's joints, in its current direction.
    fn joint_params(&self) -> Vec<f64> {
        let mut out: Vec<f64> = self.joints.iter().map(|s| self.s_of_raw(*s)).collect();
        // A closed curve runs on from its end into its start, where it may turn (pieces that
        // join there, a drawn loop's corner), and its seam need not be there: its start is a
        // joint too, unless it is the seam (within the gap breaks are told apart by), where the
        // domain's ends already break it.
        if self.closed {
            let start = self.s_of_raw(0.0);
            if start > BREAK_GAP && start < 1.0 - BREAK_GAP {
                out.push(start);
            }
        }
        out
    }

    /// Normalised arc length at table sample `i` of [`Track::polyline`].
    fn sample_s(&self, i: usize) -> f64 {
        let n = self.s.len();
        if self.flipped {
            1.0 - self.s.get(n.saturating_sub(1 + i)).copied().unwrap_or(0.0)
        } else {
            self.s.get(i).copied().unwrap_or(1.0)
        }
    }

    /// The table's points in the curve's current direction.
    fn polyline(&self) -> Vec<Vec3> {
        if self.flipped {
            self.pts.iter().rev().copied().collect()
        } else {
            self.pts.clone()
        }
    }

    /// The first two derivatives by `s` at `s`, by finite differences within one table cell,
    /// read only from `[lo, hi]`, the part of the curve its placement keeps: one-sided near
    /// either end of it. A curve that runs on past its first or last crossing may turn there
    /// (a corner of a sketch), and a central difference would average the piece outside with
    /// the piece the surface uses (#24163). The step is at most a fifth of `[lo, hi]`, so each
    /// one-sided stencil (three steps from its end of the span, taken within two of it) stays
    /// inside: from `s < lo + 2h` the forward one reaches `s + 3h < lo + 5h <= hi`, and the
    /// backward one likewise.
    fn ders(&mut self, s: f64, [lo, hi]: [f64; 2]) -> Step<(Vec3, Vec3)> {
        let span = hi - lo;
        let h = if span > 0.0 {
            self.step.min(span / 5.0)
        } else {
            self.step
        };
        if s - 2.0 * h < lo {
            let (f0, f1, f2, f3) = (
                self.point(s)?,
                self.point(s + h)?,
                self.point(s + 2.0 * h)?,
                self.point(s + 3.0 * h)?,
            );
            Ok((
                (f0 * -3.0 + f1 * 4.0 - f2) / (2.0 * h),
                (f0 * 2.0 - f1 * 5.0 + f2 * 4.0 - f3) / (h * h),
            ))
        } else if s + 2.0 * h > hi {
            let (f0, f1, f2, f3) = (
                self.point(s)?,
                self.point(s - h)?,
                self.point(s - 2.0 * h)?,
                self.point(s - 3.0 * h)?,
            );
            Ok((
                (f0 * 3.0 - f1 * 4.0 + f2) / (2.0 * h),
                (f0 * 2.0 - f1 * 5.0 + f2 * 4.0 - f3) / (h * h),
            ))
        } else {
            let (a, b, c) = (self.point(s - h)?, self.point(s)?, self.point(s + h)?);
            Ok(((c - a) / (2.0 * h), (a - b * 2.0 + c) / (h * h)))
        }
    }
}

/// The finite-difference step along a table of parameters: a quarter of its smallest cell, at
/// most 1e-3.
fn step(s: &[f64]) -> f64 {
    let cell = s
        .windows(2)
        .filter_map(|w| match w {
            [a, b] => Some(b - a),
            _ => None,
        })
        .filter(|d| *d > 0.0)
        .fold(f64::INFINITY, f64::min);
    (cell / 4.0).min(1e-3)
}

/// Where two curves cross: the arc-length positions on each and the mid-point between them.
#[derive(Clone, Copy, Debug)]
struct Crossing {
    s: f64,
    r: f64,
    at: Vec3,
}

/// The one place where `a` and `b` come within `tol` of each other. Refused when they don't, or
/// do at two places.
fn closest(a: &mut Track, b: &mut Track, tol: f64) -> Step<Crossing> {
    let (pa, pb) = (a.polyline(), b.polyline());
    let longest = |p: &[Vec3]| {
        p.windows(2)
            .filter_map(|w| match w {
                [x, y] => Some(x.distance(*y)),
                _ => None,
            })
            .fold(0.0, f64::max)
    };
    let near = tol + longest(&pa) + longest(&pb);
    // Distance from each sample of `a` to the polyline of `b`, and the nearest segment.
    let mut d: Vec<(f64, usize)> = Vec::new();
    for p in &pa {
        let mut best = (f64::INFINITY, 0usize);
        for (k, w) in pb.windows(2).enumerate() {
            if let [x, y] = w {
                let to = dist_to_segment(*p, *x, *y);
                if to < best.0 {
                    best = (to, k);
                }
            }
        }
        d.push(best);
    }
    let dk = |k: usize| d.get(k).map_or(f64::INFINITY, |x| x.0);
    // Runs of samples near `b`: one candidate crossing each, refined from its nearest sample.
    let n = d.len();
    let mut starts = Vec::new();
    let mut k = 0;
    while k < n {
        if dk(k) > near {
            k += 1;
            continue;
        }
        let mut m = k;
        while k < n && dk(k) <= near {
            if dk(k) < dk(m) {
                m = k;
            }
            k += 1;
        }
        starts.push(m);
    }
    if starts.is_empty() {
        starts.push((0..n).min_by(|x, y| dk(*x).total_cmp(&dk(*y))).unwrap_or(0));
    }
    let mut found: Vec<Crossing> = Vec::new();
    let mut miss: Option<(f64, Vec3)> = None;
    for m in starts {
        // From the sample of `a` and the middle of the nearest segment of `b`.
        let seg = d.get(m).map_or(0, |x| x.1);
        let (sa, rb) = (a.sample_s(m), (b.sample_s(seg) + b.sample_s(seg + 1)) / 2.0);
        let c = refine(a, b, sa, rb)?;
        let c = round_the_end(a, b, c)?;
        let gap = a.point(c.s)?.distance(b.point(c.r)?);
        if gap <= tol {
            // on a closed curve its two ends are one point: a crossing found from either is one
            let apart = |x: f64, y: f64, closed: bool| {
                let d = (x - y).abs();
                if closed {
                    d.min(1.0 - d)
                } else {
                    d
                }
            };
            if !found
                .iter()
                .any(|f| apart(f.s, c.s, a.closed) < 1e-6 && apart(f.r, c.r, b.closed) < 1e-6)
            {
                found.push(c);
            }
        } else if miss.is_none_or(|(g, _)| gap < g) {
            miss = Some((gap, c.at));
        }
    }
    match found.as_slice() {
        [c] => Ok(*c),
        [] => {
            let (gap, at) = miss.unwrap_or((f64::INFINITY, Vec3::ZERO));
            refuse(NetworkSurfaceRefusal::Miss {
                a: a.id,
                b: b.id,
                gap,
                at: at.to_array(),
                tol,
            })
        }
        _ => refuse(NetworkSurfaceRefusal::CrossTwice { a: a.id, b: b.id }),
    }
}

/// The crossing `c`, found with a closed curve's parameter held at an end ([`refine`]), looked
/// for from that curve's other end too: the two ends are one point, and the curves may cross
/// just round it. A ring whose start is a hair from the line crossing it has samples near the
/// line at both its ends, and the search from the end the crossing is not beside stops at that
/// end, within the tolerance of the line: the same crossing was read as two, and the network
/// refused ([`NetworkSurfaceRefusal::CrossTwice`]; tangency-labs/solidcraft#35147 review). The
/// nearer of the two is the crossing; one found at the same place stays as it is.
fn round_the_end(a: &mut Track, b: &mut Track, mut c: Crossing) -> Step<Crossing> {
    let held = |x: f64| x <= 0.0 || x >= 1.0;
    let gap = |a: &mut Track, b: &mut Track, c: &Crossing| -> Step<f64> {
        Ok(a.point(c.s)?.distance(b.point(c.r)?))
    };
    let apart = |x: f64, y: f64| {
        let d = (x - y).abs();
        d.min(1.0 - d)
    };
    if a.closed && held(c.s) {
        let round = refine(a, b, 1.0 - c.s, c.r)?;
        if apart(round.s, c.s) > BREAK_GAP && gap(a, b, &round)? < gap(a, b, &c)? {
            c = round;
        }
    }
    if b.closed && held(c.r) {
        let round = refine(a, b, c.s, 1.0 - c.r)?;
        if apart(round.r, c.r) > BREAK_GAP && gap(a, b, &round)? < gap(a, b, &c)? {
            c = round;
        }
    }
    Ok(c)
}

/// The closest points of `a` and `b` near `(s, r)`: Gauss–Newton on `|a(s) − b(r)|²`, the
/// parameters kept in `[0, 1]`.
fn refine(a: &mut Track, b: &mut Track, mut s: f64, mut r: f64) -> Step<Crossing> {
    let h = 1e-7;
    let slope = |t: &mut Track, x: f64| -> Step<Vec3> {
        let (x0, x1) = ((x - h).max(0.0), (x + h).min(1.0));
        Ok((t.point(x1)? - t.point(x0)?) / (x1 - x0))
    };
    for _ in 0..40 {
        let (pa, pb) = (a.point(s)?, b.point(r)?);
        let (da, db) = (slope(a, s)?, slope(b, r)?);
        let e = pa - pb;
        // Normal equations of the 3×2 system [da, −db]·(Δs, Δr) = −e.
        let (m11, m12, m22) = (da.dot(da), -da.dot(db), db.dot(db));
        let (g1, g2) = (-da.dot(e), db.dot(e));
        let det = m11 * m22 - m12 * m12;
        let (ds, dr) = if det.abs() > 1e-14 * (m11 * m22).max(1e-300) {
            ((g1 * m22 - m12 * g2) / det, (m11 * g2 - m12 * g1) / det)
        } else {
            // Parallel there: a plain step along the gradient.
            (g1 / m11.max(1e-300), g2 / m22.max(1e-300))
        };
        let (ns, nr) = ((s + ds).clamp(0.0, 1.0), (r + dr).clamp(0.0, 1.0));
        let done = (ns - s).abs() < 1e-13 && (nr - r).abs() < 1e-13;
        (s, r) = (ns, nr);
        if done {
            break;
        }
    }
    let (pa, pb) = (a.point(s)?, b.point(r)?);
    Ok(Crossing {
        s,
        r,
        at: (pa + pb) * 0.5,
    })
}

/// What an interpolation condition across the network is matched with: curve `i`'s value, the
/// `order`-th cross derivative at the first (`end` 0) or last (`end` 1) curve, or zero (the
/// slope that holds a single curve's value constant).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Datum {
    Curve(usize),
    Der { end: usize, order: usize },
    Zero,
}

/// An interpolation operator across a direction: values at `params`, cross derivatives of the
/// orders in `ders` at the first and last, on `[0, 1]`.
struct Across {
    interp: Interpolant,
    data: Vec<Datum>,
}

impl Across {
    fn new(params: &[f64], ders: [usize; 2]) -> Step<Across> {
        let mut conds = Vec::new();
        let mut data = Vec::new();
        for (i, &t) in params.iter().enumerate() {
            conds.push(Cond { t, der: 0 });
            data.push(Datum::Curve(i));
        }
        for (end, &count) in ders.iter().enumerate() {
            let t = if end == 0 {
                params.first()
            } else {
                params.last()
            };
            let Some(&t) = t else {
                return Err(internal("an operator across no curves"));
            };
            for order in 1..=count {
                conds.push(Cond { t, der: order });
                data.push(Datum::Der { end, order });
            }
        }
        let interp = Interpolant::lowest(conds, 0.0, 1.0)?;
        // A lone value gets a zero slope to hold it constant.
        data.resize(interp.conds().len(), Datum::Zero);
        Ok(Across { interp, data })
    }

    /// Periodic interpolation across a direction whose curves are closed the other way round
    /// (rings): values at `params` (the first at 0), a cubic spline with simple knots at them
    /// and at 1 that closes on itself at 1 with its slope and curvature
    /// ([`Interpolant::periodic`]).
    fn periodic(params: &[f64]) -> Step<Across> {
        let mut breaks = params.to_vec();
        breaks.push(1.0);
        let interp = Interpolant::periodic(Space::with_breaks(3, &breaks)?, params.to_vec())?;
        Ok(Across {
            interp,
            data: (0..params.len()).map(Datum::Curve).collect(),
        })
    }

    /// Interpolation of values given by `datum` (one per condition).
    fn fit<T: Linear>(&self, mut datum: impl FnMut(Datum) -> Step<T>) -> Step<Vec<T>> {
        let values: Vec<T> = self
            .data
            .iter()
            .map(|d| {
                if *d == Datum::Zero {
                    Ok(T::zero())
                } else {
                    datum(*d)
                }
            })
            .collect::<Step<_>>()?;
        Ok(self.interp.fit(&values)?)
    }

    fn space(&self) -> &Space {
        self.interp.space()
    }

    /// The interpolant's interior knots (the fitting space must contain them).
    fn knots(&self) -> Vec<f64> {
        let [a, b] = self.space().domain();
        self.space()
            .knots()
            .iter()
            .copied()
            .filter(|k| *k > a && *k < b)
            .collect()
    }
}

/// A function along one direction that is fitted: its values (and, at the ends, derivatives) and
/// how close the fit must come.
struct Target<'f> {
    what: Fitted,
    value: Box<dyn FnMut(f64) -> Step<Vec3> + 'f>,
    /// Derivatives (orders 1, 2, …) at the first and last parameter.
    ders: [Vec<Vec3>; 2],
    tol: f64,
    /// The sharpest joint of the curve it follows, named when it cannot be fitted.
    joint: Option<(Vec3, f64)>,
    /// The network parameters of the joints of the curve it follows (for a cross-boundary
    /// field, the conditioned curve's): breaks of the fit, where its derivatives may jump.
    joints: Vec<f64>,
    /// At each end, where the curve crosses a conditioned curve: how its own tangent leans out
    /// of that curve's face.
    lean: [Option<Lean>; 2],
}

/// How a curve's tangent leans out of a conditioned face where it crosses it: the conditioned
/// curve, the tangent's part along the face's normal (`|d1| sin θ`, per unit of the network
/// parameter: the slope error of the curve's fit there, which takes the face's tangent as end
/// derivative), the angle `θ` (degrees) and the conditioned curve's tangent strength.
#[derive(Clone, Copy, Debug)]
struct Lean {
    boundary: CurveId,
    slope: f64,
    degrees: f64,
    strength: f64,
}

/// The worst fit so far: how far past its tolerance, what, how far off, the joint to name, and
/// the lean that accounts for it ([`fit_direction`]).
type Worst = (f64, Fitted, f64, Option<(Vec3, f64)>, Option<Lean>);

/// The interpolation of one pattern of end conditions in a direction's space: values at the
/// breaks, the derivatives a target gives at each end, and in place of each derivative it does
/// not give, a value inside the end span (its midpoint for one).
struct EndFit {
    /// How many derivatives the targets it serves give at each end.
    given: [usize; 2],
    interp: Interpolant,
    /// What each condition takes: `(end, order)`, order 0 a value at the condition's parameter.
    kinds: Vec<(usize, usize)>,
}

impl EndFit {
    fn new(
        space: &Space,
        breaks: &[f64],
        ders: [usize; 2],
        given: [usize; 2],
        periodic: bool,
    ) -> Step<EndFit> {
        let spans = breaks.len().saturating_sub(1);
        if periodic {
            // values at the breaks but the last, which is the first round again; the seam
            // closes with the space's continuity ([`Interpolant::periodic`])
            let nodes: Vec<f64> = breaks.iter().take(spans).copied().collect();
            return Ok(EndFit {
                given,
                kinds: nodes.iter().map(|_| (0, 0)).collect(),
                interp: Interpolant::periodic(space.clone(), nodes)?,
            });
        }
        let br = |k: usize| breaks.get(k).copied().unwrap_or(0.0);
        let mid = |k: usize| (br(k) + br(k + 1)) / 2.0;
        let mut conds: Vec<Cond> = breaks.iter().map(|&t| Cond { t, der: 0 }).collect();
        let mut kinds: Vec<(usize, usize)> = breaks.iter().map(|_| (0, 0)).collect();
        for (end, (&count, &have)) in ders.iter().zip(&given).enumerate() {
            let t = if end == 0 { 0.0 } else { 1.0 };
            for order in 1..=have {
                conds.push(Cond { t, der: order });
                kinds.push((end, order));
            }
            // The end's other room: one basis function per derivative not given (at least one,
            // the room an end without conditions has), each matched with a value in the end span.
            let room = count.max(1).saturating_sub(have);
            let k = if end == 0 { 0 } else { spans.saturating_sub(1) };
            for j in 1..=room {
                let t = if room == 1 {
                    mid(k)
                } else {
                    br(k) + (br(k + 1) - br(k)) * j as f64 / (room + 1) as f64
                };
                conds.push(Cond { t, der: 0 });
                kinds.push((0, 0));
            }
        }
        Ok(EndFit {
            given,
            interp: Interpolant::new(space.clone(), conds)?,
            kinds,
        })
    }
}

/// One span of a direction's mesh ([`fit_direction`]): part `index` of base interval `interval`
/// cut into `m₀ 2^level` equal parts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Span {
    interval: usize,
    level: u32,
    index: u64,
}

/// How many grading passes [`Mesh::grade`] makes at most. A pass splits every span more than
/// twice as wide as a refined neighbour, so a refinement's grading moves one span outward per
/// pass and needs at most as many passes as the mesh has levels. The levels stay below 40: a
/// span past the last equal level is split only while its half is at least `2 BREAK_GAP` wide
/// ([`fit_direction`]), and `2^-40` of an interval no wider than 1 is below that; a narrow base
/// interval's refined spans grade a wide neighbour down by one level per pass too, at most
/// `log₂(1 / BREAK_GAP)` (40) levels.
const GRADE_PASSES: usize = 64;

/// A direction's mesh: its base intervals, each cut into equal parts at the levels of its spans.
struct Mesh<'b> {
    base: &'b [f64],
    m0: u64,
    spans: Vec<Span>,
}

impl Mesh<'_> {
    /// How many parts of its interval a span at `level` is: `m₀ 2^level` (below `2^53`, so it
    /// and every index are exact as floats).
    fn parts(&self, level: u32) -> Step<u64> {
        1u64.checked_shl(level)
            .and_then(|p| p.checked_mul(self.m0))
            .filter(|p| *p < 1u64 << 53)
            .ok_or_else(|| internal("a span past the mesh's levels"))
    }

    /// The ends of base interval `i`.
    fn interval(&self, i: usize) -> Step<(f64, f64)> {
        match (self.base.get(i), self.base.get(i + 1)) {
            (Some(&a), Some(&b)) => Ok((a, b)),
            _ => Err(internal("a base interval index")),
        }
    }

    /// Break `i` of `interval` cut at `level`: `a + (b − a) i / (m₀ 2^level)`, and the
    /// interval's ends exactly. The equal cuts of the construction before refinement use the
    /// same expression, so a mesh that is not refined has its breaks bit for bit; and a break
    /// is the same float at every level that has it (`2i / 2n` rounds as `i / n`: both are
    /// the same quotient of exact values).
    fn at(&self, interval: usize, level: u32, i: u64) -> Step<f64> {
        let (a, b) = self.interval(interval)?;
        let n = self.parts(level)?;
        Ok(if i == 0 {
            a
        } else if i >= n {
            b
        } else {
            a + (b - a) * i as f64 / n as f64
        })
    }

    /// The breaks: each span's start and the last span's end.
    fn breaks(&self) -> Step<Vec<f64>> {
        let mut out = Vec::new();
        for s in &self.spans {
            out.push(self.at(s.interval, s.level, s.index)?);
        }
        if let Some(s) = self.spans.last() {
            out.push(self.at(s.interval, s.level, s.index.saturating_add(1))?);
        }
        Ok(out)
    }

    /// A span's width, from its interval and level (so spans of one interval compare exactly).
    fn width(&self, s: Span) -> Step<f64> {
        let (a, b) = self.interval(s.interval)?;
        Ok((b - a) / self.parts(s.level)? as f64)
    }

    /// The mesh with each span flagged in `cut` split into its two halves.
    fn split(&mut self, cut: &[bool]) -> Step<()> {
        let mut out = Vec::new();
        for (s, c) in self.spans.iter().zip(cut) {
            if *c {
                let level = s
                    .level
                    .checked_add(1)
                    .ok_or_else(|| internal("a span past the mesh's levels"))?;
                let index = s
                    .index
                    .checked_mul(2)
                    .ok_or_else(|| internal("a span past the mesh's levels"))?;
                self.parts(level)?;
                out.push(Span { level, index, ..*s });
                out.push(Span {
                    level,
                    index: index + 1,
                    ..*s
                });
            } else {
                out.push(*s);
            }
        }
        self.spans = out;
        Ok(())
    }

    /// Splits every span more than twice as wide as a neighbour that has been refined (level
    /// above 0), pass by pass, until none is or [`GRADE_PASSES`] are made. Neighbouring spans
    /// then differ by at most a factor 2 where the mesh was refined: the interpolant's
    /// Lebesgue constant on a mesh graded over 10 levels is 3.2 at ratio 2, 19 at ratio 3 and
    /// 153 at ratio 4 (computed for the design in #24604), so the misfit a span leaves does
    /// not grow into its coarser neighbours. Spans of the start mesh are not split for each
    /// other: neighbouring base intervals may differ by any factor, as without refinement. Nor
    /// are spans across a joint where a target breaks (`corners`, [`breaks_at`]): equal spans
    /// never graded across a base break, and a corner's misfit is judged on the spans its
    /// misses make ([`fit_direction`]). An end flagged in `floor` (a target gives two
    /// derivatives there) keeps an end span that halving would take below [`G2_END_FLOOR`] in
    /// half width: a neighbour refined for its own misses must not narrow it toward the width
    /// at which its interpolation system is singular.
    fn grade(&mut self, corners: &[f64], floor: [bool; 2]) -> Step<()> {
        for _ in 0..GRADE_PASSES {
            let widths: Vec<f64> = self
                .spans
                .iter()
                .map(|s| self.width(*s))
                .collect::<Step<_>>()?;
            let breaks = self.breaks()?;
            // the break between span `i` and span `i + 1` is a corner
            let corner = |i: usize| {
                breaks
                    .get(i + 1)
                    .is_some_and(|x| corners.iter().any(|c| (c - x).abs() <= BREAK_GAP))
            };
            let finer = |w: f64, j: Option<usize>| {
                j.and_then(|j| self.spans.get(j).zip(widths.get(j)))
                    .is_some_and(|(n, wn)| n.level > 0 && w > 2.0 * wn)
            };
            let last = widths.len().saturating_sub(1);
            let kept = |i: usize, w: f64| {
                w / 4.0 < G2_END_FLOOR && ((i == 0 && floor[0]) || (i == last && floor[1]))
            };
            let cut: Vec<bool> = widths
                .iter()
                .enumerate()
                .map(|(i, &w)| {
                    let left = i.checked_sub(1).filter(|&j| !corner(j));
                    let right = i.checked_add(1).filter(|_| !corner(i));
                    !kept(i, w) && (finer(w, left) || finer(w, right))
                })
                .collect();
            if !cut.contains(&true) {
                return Ok(());
            }
            self.split(&cut)?;
        }
        Ok(())
    }
}

/// Whether target `tg` breaks at its joint `j`: a curve whose one-sided tangents there turn by
/// more than [`TANGENT_TOL`] (a corner), or a field whose one-sided values there differ by more
/// than its tolerance. Each side is read with its own step, a 64th of `reach` on that side but
/// at most a 64th of the way to the next joint or the network's end (the step of the
/// arc-length table's end slopes, [`Track::new`]), so a short piece beside a long one is read
/// inside itself: the tangents by second-order one-sided differences, the values extrapolated
/// linearly from two points, off by about `|f‴| d²` or `|f″| d²` for the step `d`, against a
/// turn or a jump of the first order. Only a joint at the network's end itself has no side
/// there, and is no break. A tangent joint, where the misfit falls as `h²`, is split as any
/// span is.
fn breaks_at(tg: &mut Target, j: f64, reach: [f64; 2]) -> Step<bool> {
    let (mut below, mut above) = (0.0f64, 1.0f64);
    for &x in &tg.joints {
        if x < j - BREAK_GAP {
            below = below.max(x);
        } else if x > j + BREAK_GAP {
            above = above.min(x);
        }
    }
    let (gl, gr) = (j - below, above - j);
    if !(gt(gl, BREAK_GAP) && gt(gr, BREAK_GAP)) {
        return Ok(false);
    }
    let (a, b) = (reach[0].min(gl) / 64.0, reach[1].min(gr) / 64.0);
    let mut f = |x: f64| (tg.value)(x);
    let (m2, m1, c, p1, p2) = (
        f(j - 2.0 * a)?,
        f(j - a)?,
        f(j)?,
        f(j + b)?,
        f(j + 2.0 * b)?,
    );
    Ok(match tg.what {
        Fitted::Curve(_) => {
            let left = c * 3.0 - m1 * 4.0 + m2;
            let right = p1 * 4.0 - c * 3.0 - p2;
            // the angle between them; not a number (a side that stands still) breaks
            let angle = det::atan2(left.cross(right).length(), left.dot(right));
            angle.is_nan() || gt(angle, TANGENT_TOL)
        }
        Fitted::CrossTangent(_) => {
            let jump = (m1 * 2.0 - m2).distance(p1 * 2.0 - p2);
            jump.is_nan() || gt(jump, tg.tol)
        }
    })
}

/// Whether target `tg` breaks ([`breaks_at`]) at one of its joints at an end of the span
/// `[lo, hi]`, each side read within the span's width.
fn breaks_at_joint(tg: &mut Target, lo: f64, hi: f64) -> Step<bool> {
    let h = hi - lo;
    let near: Vec<f64> = tg
        .joints
        .iter()
        .copied()
        .filter(|j| (j - lo).abs() <= BREAK_GAP || (j - hi).abs() <= BREAK_GAP)
        .collect();
    for j in near {
        if breaks_at(tg, j, [h, h])? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The refusal for the worst fit: a curve whose misfit its lean out of a face accounts for is
/// refused as leaning; else not fitted, naming the curve's sharpest joint where it turns.
fn not_fitted((_, what, off, joint, lean): Worst) -> NetworkSurfaceRefusal {
    if let (Fitted::Curve(curve), Some(l)) = (what, lean) {
        return NetworkSurfaceRefusal::LeansOffFace {
            curve,
            boundary: l.boundary,
            degrees: l.degrees,
            strength: l.strength,
        };
    }
    NetworkSurfaceRefusal::NotFitted {
        what,
        off,
        joint: named(joint),
    }
}

/// A joint named in a refusal: only one that turns (pieces that meet tangent are no corner).
fn named(joint: Option<(Vec3, f64)>) -> Option<([f64; 3], f64)> {
    joint
        .filter(|(_, angle)| *angle > TANGENT_TOL)
        .map(|(p, a)| (p.to_array(), a))
}

/// A target's misfit past its tolerance in one span ([`fit_direction`]).
#[derive(Clone, Copy)]
struct Miss {
    span: usize,
    target: usize,
    /// The largest misfit past the tolerance at the span's samples ([`SAMPLES`]).
    off: f64,
    /// `off` over the target's tolerance.
    ratio: f64,
    /// The largest misfit past the tolerance at the span's quarter points; 0 where only the
    /// midpoint misses.
    quarter: f64,
    /// Every quarter point that misses does so by no more than the target's leans leave there
    /// ([`lean_responses`]).
    leaned: bool,
    /// The same of every sample that misses, the midpoint too ([`G2_LEAN_FLOOR`]).
    leaned_all: bool,
}

/// For each end of `tg` where it leans out of a face and takes a derivative, the spline of
/// the error that the lean leaves in its fit, in `fit`'s space.
///
/// The fit is linear in its data. The end derivative it takes, `D`, is the curve's own, `c′`,
/// without its part along the face's normal: `D = c′ − δ`, `|δ| = |d1| sin θ`
/// ([`Lean::slope`]). So the fit is the fit with `c′` as end derivative minus the spline `e`
/// with the same conditions, `δ` as that end derivative and 0 for all other data. `e = δ φ`,
/// `φ` the response to a unit slope, so `|e(t)| = |δ| |φ(t)|`: exact at every `t`, for the
/// mesh at hand. `e` is 0 at every break, and `φ` falls from each span to the next away from
/// the end (by `2 − √3` on even spans), but not to nothing: the spans beside the end span miss
/// by the lean too. By the triangle inequality a miss is at most the misfit of the fit with
/// `c′` plus `Σ |e(t)|` over the ends, so one past its tolerance by more than that sum is not
/// the leans' doing: a kink there is judged as anywhere else.
fn lean_responses(fit: &EndFit, tg: &Target) -> Step<Vec<Vec<Vec3>>> {
    let mut responses = Vec::new();
    for (e, lean) in tg.lean.iter().enumerate() {
        let (Some(l), Some(given)) = (lean, fit.given.get(e)) else {
            continue;
        };
        if *given == 0 {
            continue;
        }
        // any direction: only the length of `e` is read
        let data: Vec<Vec3> = fit
            .kinds
            .iter()
            .map(|&(end, order)| {
                let slope = if end == e && order == 1 { l.slope } else { 0.0 };
                Vec3::new(slope, 0.0, 0.0)
            })
            .collect();
        responses.push(fit.interp.fit(&data)?);
    }
    Ok(responses)
}

/// The common cubic space of a direction and each target's control points in it, refined
/// where the fit misses (#24604).
///
/// The start mesh cuts each interval of `base` (increasing, from 0 to 1) into `m₀` equal parts,
/// `m₀ = ⌈MIN_SPANS / intervals⌉`. Each round fits every target in the mesh's space and checks
/// it at [`SAMPLES`] of every span, the quarter points and the midpoint; every span where a
/// target is off by more than its tolerance at one of them is split in half, and the mesh is
/// graded ([`Mesh::grade`]). A G2 end gets one more knot in its end span, room for its second
/// derivative. `ders` counts the derivatives at each end; a target that gives fewer there (a
/// cross-boundary field at a corner, which is fitted free, #23840) is matched with values
/// inside the end span in their place. A mesh that fits on its start is the start mesh, so
/// such a network is built as with equal spans, bit for bit.
///
/// A fit that returns is within its tolerance at the quarter points and the midpoint of every
/// span. That is a sampled check, not a bound (`u` runs across a span):
/// - where the error has the shape of the Hermite remainder `u²(1 − u)²`, the midpoint is its
///   peak;
/// - where the target is a quartic on a span that the fit takes as one cubic piece, the error
///   there is `u (1 − u) q(u)` with `q` quadratic (the fit meets the target at every break),
///   and it is at most 1.8601 times the largest of its three samples: the Lebesgue constant
///   `max Σᵢ |u (1 − u) ℓᵢ(u) / (uᵢ (1 − uᵢ))|`, `ℓᵢ` the quadratic Lagrange basis on
///   `uᵢ = 1/4, 1/2, 3/4`, reached at `u = 0.128` and `0.872`. The quarter points alone give no
///   such constant: `u (1 − u)(u − 1/4)(u − 3/4)` is 0 at both;
/// - a feature narrower than a quarter of a span that lies between the samples and the breaks
///   is not seen.
///
/// The level `K` is the last one equal spans doubled reached: the smallest `k` with
/// `intervals m₀ 2^k · 2 > MAX_SPANS`. Up to it a span is split freely. The rules below judge a
/// span's misfit at its quarter points only. [`KINK_QUARTER`] and the length floor are
/// quarter-point values: the same kink reads 1.035 times as much at the midpoint, and so does a
/// lean's end-span misfit on equal spans. Judged with them, a midpoint miss refuses networks
/// that a check at the quarter points builds (a declared corner of 1.01° between lines of 18.4
/// to 18.8 mm, at 1e-4 mm). So a span at `K` or past it that misses only at its midpoint is
/// split, and refused as not fitted only where the floors of the last item forbid the split.
///
/// A span at `K` or past it that misses at a quarter point beside a joint where its target
/// breaks ([`breaks_at_joint`]: a corner, or a field that jumps) refuses the network at once:
/// the misfit there falls with `h` or not at all, and a coarser span across the joint only
/// lowers it on this side, so the miss is a miss on equal spans at this level too. A tangent
/// joint is split as any span is.
/// Any other miss at `K` or past it is judged only when both its neighbours are at `K` or past
/// it, as on equal spans at `K`: the misfit beside a jump of a derivative depends on the spans
/// on both sides, and a coarser neighbour makes it larger. A coarser neighbour is split with
/// it instead, and the miss is judged in a later round. A miss that is judged refuses the
/// network instead of splitting under the conditions below.
///
/// A span whose quarter-point misses the target's leaning ends account for is split instead,
/// down to the numerical floors below: the end span, and the spans beside it that the end
/// slope's error carries into ([`lean_responses`]). The error falls with the end span's width,
/// so narrowing compensates for an increased tangent strength without widening the tolerance.
/// An end span with two derivatives goes down to [`G2_LEAN_FLOOR`], not [`G2_END_FLOOR`], when
/// the leans account for every sample that misses, the midpoint included.
///
/// - half the target's polyline through the span's ends and its quarter points is shorter than
///   `L* = tol / (2 · 0.0766 sin(TANGENT_TOL / 2))` (about 746 tol). A kink of angle `θ` at a
///   break of equal spans leaves `2 · 0.0766 · L sin(θ/2)` in a span of length `L`
///   ([`KINK_QUARTER`]), so a span split only while half its polyline is at least `L*` does not
///   fit a kink above [`TANGENT_TOL`] there. Inside a span, on graded spans and near the
///   network's end a kink leaves less, so an undeclared kink up to about 1.3 times
///   `TANGENT_TOL`, and larger ones in the first spans from an end, can be fitted past `K`. The
///   polyline, not the chord, so that a hairpin is split. This length is a curve's; a
///   cross-boundary field whose polyline is that short is refused only where its half width is
///   below [`FIELD_FLOOR`] too;
/// - it is an end span at an end where a target gives two derivatives and its half width is
///   below [`G2_END_FLOOR`] ([`G2_LEAN_FLOOR`] for a miss the leans account for; the mesh is
///   shared, so a miss of any target there counts, and grading leaves an end span below the
///   general floor as it is), or any span whose half width is below `2 BREAK_GAP`
///   ([`BREAK_GAP`]).
///
/// More than [`MAX_SPANS`] spans refuse as the worst misfit of the round. Each round that does
/// not return splits a span or refuses, so at most `MAX_SPANS` rounds run; the kernel's cancel
/// token is polled each round and for each target.
#[allow(clippy::too_many_lines)] // one refinement loop: fit, check, refuse or split
fn fit_direction(
    k: &Kernel,
    base: &[f64],
    ders: [usize; 2],
    targets: &mut [Target],
    periodic: bool,
) -> Step<(Space, Vec<Vec<Vec3>>)> {
    let intervals = base.len().saturating_sub(1).max(1);
    // `intervals` is at least 1: a ceiling division, by a divisor that is never 0
    let m0 = (MIN_SPANS + intervals - 1)
        .checked_div(intervals)
        .unwrap_or(1);
    // The last level of equal spans: at most 6, as `intervals m₀` is at least MIN_SPANS.
    let mut last = 0u32;
    for level in 0..u32::BITS {
        last = level;
        let spans = intervals
            .checked_mul(m0)
            .and_then(|n| n.checked_mul(1usize.checked_shl(level)?))
            .and_then(|n| n.checked_mul(2));
        if spans.is_none_or(|n| n > MAX_SPANS) {
            break;
        }
    }
    let mut mesh = Mesh {
        base,
        m0: u64::try_from(m0).map_err(|_| internal("a span count"))?,
        spans: Vec::new(),
    };
    for interval in 0..base.len().saturating_sub(1) {
        for index in 0..mesh.m0 {
            mesh.spans.push(Span {
                interval,
                level: 0,
                index,
            });
        }
    }
    let kink = 2.0 * KINK_QUARTER * det::sin(TANGENT_TOL / 2.0);
    // The joints where a target breaks, each side read at the last level of equal spans of its
    // base interval: grading does not cross them.
    let mut corners: Vec<f64> = Vec::new();
    let level_k = mesh.parts(last)? as f64;
    for tg in targets.iter_mut() {
        k.check_cancelled(OP)?;
        let joints = tg.joints.clone();
        for j in joints {
            let at = base.iter().position(|b| (b - j).abs() <= BREAK_GAP);
            let side = |d: isize| {
                let i = at?;
                Some((base.get(i.checked_add_signed(d)?)? - base.get(i)?).abs())
            };
            let (Some(l), Some(r)) = (side(-1), side(1)) else {
                continue;
            };
            if breaks_at(tg, j, [l / level_k, r / level_k])? {
                corners.push(j);
            }
        }
    }
    let mut worst_seen: Option<Worst> = None;
    for _ in 0..=MAX_SPANS {
        k.check_cancelled(OP)?;
        let breaks = mesh.breaks()?;
        let spans = breaks.len().saturating_sub(1);
        let mut space = Space::with_breaks(3, &breaks)?;
        let br = |k: usize| breaks.get(k).copied().unwrap_or(0.0);
        let mid = |k: usize| (br(k) + br(k + 1)) / 2.0;
        let mut extra = Vec::new();
        if ders[0] >= 2 {
            extra.push(mid(0));
        }
        if ders[1] >= 2 {
            extra.push(mid(spans.saturating_sub(1)));
        }
        space = space.refined(&extra)?;
        let mut fits: Vec<EndFit> = Vec::new();
        let mut ctrls = Vec::new();
        let mut worst: Option<Worst> = None;
        let mut misses: Vec<Miss> = Vec::new();
        let mut givens: Vec<[usize; 2]> = Vec::new();
        for (ti, tg) in targets.iter_mut().enumerate() {
            k.check_cancelled(OP)?;
            let given = [0, 1].map(|e| {
                tg.ders
                    .get(e)
                    .map_or(0, Vec::len)
                    .min(ders.get(e).copied().unwrap_or(0))
            });
            givens.push(given);
            let fi = if let Some(fi) = fits.iter().position(|f| f.given == given) {
                fi
            } else {
                fits.push(EndFit::new(&space, &breaks, ders, given, periodic)?);
                fits.len() - 1
            };
            let fit = fits.get(fi).ok_or_else(|| internal("an end fit index"))?;
            let data: Vec<Vec3> = fit
                .interp
                .conds()
                .iter()
                .zip(&fit.kinds)
                .map(|(c, (end, order))| match order {
                    0 => (tg.value)(c.t),
                    o => tg
                        .ders
                        .get(*end)
                        .and_then(|d| d.get(o - 1))
                        .copied()
                        .ok_or_else(|| internal("a derivative is missing")),
                })
                .collect::<Step<_>>()?;
            let what = Some(tg.what);
            let ctrl = fit
                .interp
                .fit(&data)
                .map_err(|e| fit_failed(e.into(), what))?;
            let responses = lean_responses(fit, tg).map_err(|e| fit_failed(e, what))?;
            for s in 0..spans {
                let h = br(s + 1) - br(s);
                // A lean at the crossing this span ends at, if it accounts for a misfit here:
                // the end slope error leaves at most LEAN_PEAK h |d1| sin θ in the end span
                // (G2_LEAN_PEAK with two derivatives), and
                // that is at least the part of the misfit past the tolerance, so without the lean
                // the span would be within it.
                let end = match (s == 0, s + 1 == spans) {
                    (true, _) => Some(0),
                    (_, true) => Some(1),
                    _ => None,
                };
                let lean = end.and_then(|e| tg.lean.get(e).copied().flatten());
                let two = end.and_then(|e| given.get(e)).is_some_and(|n| *n >= 2);
                let peak = if two { G2_LEAN_PEAK } else { LEAN_PEAK };
                let (mut miss, mut quarter) = (0.0f64, 0.0f64);
                // only a target with a leaning end can have a miss the lean accounts for
                let mut leaned = !responses.is_empty();
                let mut leaned_all = leaned;
                for q in SAMPLES {
                    let t = br(s) + h * q;
                    let off = space.eval(&ctrl, t, 0)?.distance((tg.value)(t)?);
                    if off > tg.tol {
                        miss = miss.max(off);
                        let mut carried = 0.0;
                        for e in &responses {
                            carried += space.eval(e, t, 0)?.length();
                        }
                        let accounted = off - tg.tol <= carried;
                        leaned_all &= accounted;
                        // the late-miss rules judge the quarter points only
                        if q != 0.5 {
                            quarter = quarter.max(off);
                            leaned &= accounted;
                        }
                        if worst.as_ref().is_none_or(|(w, ..)| off / tg.tol > *w) {
                            let lean = lean.filter(|l| peak * h * l.slope >= off - tg.tol);
                            worst = Some((off / tg.tol, tg.what, off, tg.joint, lean));
                        }
                    }
                }
                if miss > 0.0 {
                    misses.push(Miss {
                        span: s,
                        target: ti,
                        off: miss,
                        ratio: miss / tg.tol,
                        quarter,
                        leaned,
                        leaned_all,
                    });
                }
            }
            ctrls.push(ctrl);
        }
        let Some(worst) = worst else {
            return Ok((space, ctrls));
        };
        // Misses at the last level of equal spans or past it, the worst first: refuse where
        // splitting would build what equal spans refused.
        let mut late: Vec<Miss> = misses
            .iter()
            .filter(|m| mesh.spans.get(m.span).is_some_and(|sp| sp.level >= last))
            .copied()
            .collect();
        late.sort_by(|a, b| b.ratio.total_cmp(&a.ratio));
        // An end where some target gives two derivatives: its end span has a floor.
        let g2 = [0, 1].map(|e| givens.iter().any(|g| g.get(e).is_some_and(|n| *n >= 2)));
        let mut cut = vec![false; mesh.spans.len()];
        for m in &misses {
            if let Some(c) = cut.get_mut(m.span) {
                *c = true;
            }
        }
        for Miss {
            span: s,
            target: ti,
            off,
            quarter,
            leaned,
            leaned_all,
            ..
        } in late
        {
            let (lo, hi) = (br(s), br(s + 1));
            let h = hi - lo;
            let end = match (s == 0, s + 1 == spans) {
                (true, _) => Some(0),
                (_, true) => Some(1),
                _ => None,
            };
            let two = end.and_then(|e| g2.get(e)).copied().unwrap_or(false);
            let g2_floor = if leaned_all {
                G2_LEAN_FLOOR
            } else {
                G2_END_FLOOR
            };
            let floor = (two && h / 2.0 < g2_floor) || h / 2.0 < 2.0 * BREAK_GAP;
            // A miss at the midpoint only is split, unless a floor forbids it: the rules below
            // take quarter-point values (KINK_QUARTER, the length floor).
            if quarter <= 0.0 {
                if floor {
                    let tg = targets.get(ti).ok_or_else(|| internal("a target index"))?;
                    return refuse(NetworkSurfaceRefusal::NotFitted {
                        what: tg.what,
                        off,
                        joint: named(tg.joint),
                    });
                }
                continue;
            }
            let off = quarter;
            {
                let tg = targets
                    .get_mut(ti)
                    .ok_or_else(|| internal("a target index"))?;
                // A corner first: a coarser span across it lowers the misfit on this side, so a
                // miss here is a miss on equal spans at this level too.
                if breaks_at_joint(tg, lo, hi)? {
                    return refuse(NetworkSurfaceRefusal::NotFitted {
                        what: tg.what,
                        off,
                        joint: named(tg.joint),
                    });
                }
            }
            // A miss is judged only between spans at the last level or past it, where equal
            // spans had the same mesh on both sides: the misfit beside a jump of a derivative
            // depends on the spans on both sides. A coarser neighbour is split with it instead.
            let mut coarse = false;
            for j in [s.checked_sub(1), s.checked_add(1)].into_iter().flatten() {
                if mesh.spans.get(j).is_some_and(|sp| sp.level < last) {
                    coarse = true;
                    if let Some(c) = cut.get_mut(j) {
                        *c = true;
                    }
                }
            }
            if coarse {
                continue;
            }
            let tg = targets
                .get_mut(ti)
                .ok_or_else(|| internal("a target index"))?;
            // Grade a lean's boundary layer rather than applying the interior kink's length
            // floor to it, within the numerical floors; the sampled fit decides when it is
            // close enough.
            if leaned && !floor {
                continue;
            }
            let refusal = NetworkSurfaceRefusal::NotFitted {
                what: tg.what,
                off,
                joint: named(tg.joint),
            };
            let mut length = 0.0;
            let mut prev: Option<Vec3> = None;
            for t in [lo, lo + h * 0.25, lo + h * 0.75, hi] {
                let p = (tg.value)(t)?;
                if let Some(q) = prev {
                    length += p.distance(q);
                }
                prev = Some(p);
            }
            let short = !gt(length / 2.0 * kink, tg.tol)
                && match tg.what {
                    Fitted::Curve(_) => true,
                    Fitted::CrossTangent(_) => h / 2.0 < FIELD_FLOOR,
                };
            if short || floor {
                return refuse(refusal);
            }
        }
        mesh.split(&cut)?;
        mesh.grade(&corners, g2)?;
        if mesh.spans.len() > MAX_SPANS {
            return refuse(not_fitted(worst));
        }
        worst_seen = Some(worst);
    }
    Err(worst_seen.map_or_else(
        || internal("a fit that neither fits nor misses"),
        |w| Stop::Refused(not_fitted(w)),
    ))
}

/// Linear interpolation at `x` of `values` given at the increasing parameters `xs` (held
/// constant beyond the first and last; a lone value everywhere).
fn lerp_between<T: Linear>(xs: &[f64], values: &[T], x: f64) -> T {
    let at = |i: usize| values.get(i).copied().unwrap_or_else(T::zero);
    match (xs.len(), values.len()) {
        (0, _) | (_, 0) => T::zero(),
        (1, _) | (_, 1) => at(0),
        (n, _) => {
            let k = xs.partition_point(|t| *t <= x).saturating_sub(1).min(n - 2);
            let (x0, x1) = (
                xs.get(k).copied().unwrap_or(0.0),
                xs.get(k + 1).copied().unwrap_or(0.0),
            );
            let w = if x1 > x0 {
                ((x - x0) / (x1 - x0)).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let next = values.get(k + 1).copied().unwrap_or_else(|| at(k));
            at(k).times(1.0 - w).plus(next.times(w))
        }
    }
}

/// How a curve runs over the network parameter: its arc-length position at network parameter
/// `x`, and the shift that puts it through the crossing points exactly.
struct Placement {
    map: Monotone,
    /// The map at strength 1 where an end of `map` is scaled by a tangent strength
    /// ([`Placement::ders_at_one`]).
    at_one: Option<Monotone>,
    /// The network parameters of the crossings and each crossing's shift.
    at: Vec<f64>,
    shift: Vec<Vec3>,
}

impl Placement {
    fn point(&self, track: &mut Track, x: f64) -> Step<Vec3> {
        Ok(track.point(self.map.eval(x)[0])? + lerp_between(&self.at, &self.shift, x))
    }

    /// The network parameter at which the curve is at arc length `s`: the map's inverse, by
    /// bisection (the map increases).
    fn param_of(&self, s: f64) -> f64 {
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..64 {
            let mid = (lo + hi) / 2.0;
            if self.map.eval(mid)[0] < s {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        (lo + hi) / 2.0
    }

    /// The first two derivatives by the network parameter at `x`.
    fn ders(&self, track: &mut Track, x: f64) -> Step<(Vec3, Vec3)> {
        self.ders_on(&self.map, track, x)
    }

    /// [`Placement::ders`] on the placement at strength 1: the same curve, run at the speed it
    /// has where no tangent strength scales its ends. The G2 check reads the curve here
    /// ([`end_conditions`]), so that what it accepts does not depend on the strength.
    fn ders_at_one(&self, track: &mut Track, x: f64) -> Step<(Vec3, Vec3)> {
        self.ders_on(self.at_one.as_ref().unwrap_or(&self.map), track, x)
    }

    fn ders_on(&self, map: &Monotone, track: &mut Track, x: f64) -> Step<(Vec3, Vec3)> {
        let [s, ds, dds] = map.eval(x);
        // The curve runs from its first node to its last (the map increases).
        let kept = [map.eval(0.0)[0], map.eval(1.0)[0]];
        let (p1, p2) = track.ders(s, kept)?;
        // The shift is linear between crossings: its slope on the span at x.
        let slope = match self.at.len() {
            0 | 1 => Vec3::ZERO,
            n => {
                let k = self
                    .at
                    .partition_point(|t| *t <= x)
                    .saturating_sub(1)
                    .min(n - 2);
                match (
                    self.at.get(k),
                    self.at.get(k + 1),
                    self.shift.get(k),
                    self.shift.get(k + 1),
                ) {
                    (Some(&x0), Some(&x1), Some(&s0), Some(&s1)) if x1 > x0 => {
                        (s1 - s0) / (x1 - x0)
                    }
                    _ => Vec3::ZERO,
                }
            }
        };
        Ok((p1 * ds + slope, p2 * (ds * ds) + p1 * dds))
    }
}

/// The [`placement`] of a curve through its crossings `cross` (network parameter, place along the
/// curve, point), in order; `periodic` round a closed curve, and back to its seam at 1.
fn placed_round(
    track: &mut Track,
    mut cross: Vec<(f64, f64, Vec3)>,
    ends: [f64; 2],
    periodic: bool,
) -> Step<Placement> {
    if let Some(&(_, _, at)) = cross.first().filter(|_| periodic) {
        cross.push((1.0, 1.0, at));
    }
    let nodes = place_nodes(&cross, cross.len());
    placement(track, &nodes, &cross, ends, periodic)
}

/// A placement through `nodes` (network parameter, arc-length position), with the shifts that
/// take the curve onto `targets` at the crossings `(x, s)` it was measured at. `ends` scales the
/// curve's speed at its first and last node: the tangent strength of the conditioned curve it
/// ends on there, 1 elsewhere ([`Monotone::with_end_factors`]; the strengths are in range, so
/// the map increases; through three nodes or more it is as smooth at the inner nodes as the
/// map at strength 1).
fn placement(
    track: &mut Track,
    nodes: &[(f64, f64)],
    crossings: &[(f64, f64, Vec3)],
    ends: [f64; 2],
    periodic: bool,
) -> Step<Placement> {
    let (mut xs, mut ys): (Vec<f64>, Vec<f64>) = (
        nodes.iter().map(|n| n.0).collect(),
        nodes.iter().map(|n| n.1).collect(),
    );
    if periodic {
        // Round a ring, from 0 back to 1: one node more each way, a period on, so that the
        // slopes at 0 and 1 are both the one from the last interval and the first (Fritsch and
        // Butland's at an inner node), and the ring runs on through its seam at one speed. The
        // slopes at the other nodes are as without them.
        let at = |v: &[f64], i: usize| v.get(i).copied();
        let n = xs.len();
        if let (Some(x0), Some(y0), Some(x1), Some(y1)) = (
            n.checked_sub(2).and_then(|i| at(&xs, i)),
            n.checked_sub(2).and_then(|i| at(&ys, i)),
            at(&xs, 1),
            at(&ys, 1),
        ) {
            xs = [x0 - 1.0].into_iter().chain(xs).chain([1.0 + x1]).collect();
            ys = [y0 - 1.0].into_iter().chain(ys).chain([1.0 + y1]).collect();
        }
    }
    let curve = track.id;
    let out_of_order =
        move |_: SolidError| Stop::Refused(NetworkSurfaceRefusal::CrossedOutOfOrder { curve });
    let (map, at_one) = if ends == [1.0, 1.0] {
        (Monotone::new(xs, ys).map_err(out_of_order)?, None)
    } else {
        let one = Monotone::new(xs.clone(), ys.clone()).map_err(out_of_order)?;
        (
            Monotone::with_end_factors(xs, ys, ends).map_err(out_of_order)?,
            Some(one),
        )
    };
    let mut at = Vec::new();
    let mut shift = Vec::new();
    for &(x, s, q) in crossings {
        at.push(x);
        shift.push(q - track.point(s)?);
    }
    Ok(Placement {
        map,
        at_one,
        at,
        shift,
    })
}

/// The frame of the face along conditioned curve `e`, with the tangent and outward directions
/// made orthonormal in its tangent plane.
struct Frame {
    n: Vec3,
    t: Vec3,
    b: Vec3,
    form: [f64; 3],
}

impl Frame {
    /// `II(w, w)` for `w = a·b + c·t`.
    fn second(&self, a: f64, c: f64) -> f64 {
        let [tt, tb, bb] = self.form;
        c * c * tt + 2.0 * a * c * tb + a * a * bb
    }

    /// How far apart this face and `other`, tangent to it at the same point, bend there: the
    /// largest difference of their normal curvatures over the directions of the tangent plane,
    /// and the largest normal curvature of either (sizes). `other`'s form is read in this
    /// frame's basis, against this frame's normal (`II` changes sign with the normal). Both
    /// are the larger size of a symmetric 2 × 2 form's two eigenvalues, `m ± √(d² + q²)`.
    fn bends_apart(&self, other: &Frame) -> (f64, f64) {
        let largest = |[tt, tb, bb]: [f64; 3]| {
            let (mean, half) = ((tt + bb) / 2.0, (tt - bb) / 2.0);
            mean.abs() + (half * half + tb * tb).sqrt()
        };
        let sign = if self.n.dot(other.n) < 0.0 { -1.0 } else { 1.0 };
        // this frame's t and b as (outward, along) components in the other's basis
        let of = |w: Vec3| (w.dot(other.b), w.dot(other.t));
        let ((at, ct), (ab, cb)) = (of(self.t), of(self.b));
        let [tt, tb, bb] = other.form;
        let theirs = [
            sign * other.second(at, ct),
            sign * (ct * cb * tt + (at * cb + ab * ct) * tb + at * ab * bb),
            sign * other.second(ab, cb),
        ];
        let [a, b, c] = self.form;
        let [d, e, f] = theirs;
        (
            largest([a - d, b - e, c - f]),
            largest(self.form).max(largest(theirs)),
        )
    }
}

/// `ts[i]`, mutably.
fn track<'t, 'a>(ts: &'t mut [Track<'a>], i: usize) -> Step<&'t mut Track<'a>> {
    ts.get_mut(i).ok_or_else(|| internal("a curve index"))
}

/// `x[i][j]`.
fn cross_at(x: &[Vec<Crossing>], i: usize, j: usize) -> Step<Crossing> {
    x.get(i)
        .and_then(|row| row.get(j))
        .copied()
        .ok_or_else(|| internal("a crossing index"))
}

/// `xs[i]`.
fn param(xs: &[f64], i: usize) -> Step<f64> {
    xs.get(i)
        .copied()
        .ok_or_else(|| internal("a parameter index"))
}

/// The componentwise least and greatest of two points.
fn lo_hi(lo: Vec3, hi: Vec3, p: Vec3) -> (Vec3, Vec3) {
    (
        Vec3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z)),
        Vec3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z)),
    )
}

/// A surface through a curve network (see the module documentation): curves `u` in one
/// direction, `v` (possibly none) in the other. A refusal names the curves by their family and
/// their index in `u` or `v`.
///
/// # Errors
///
/// `InvalidInput` for tolerances that are not finite and positive; those of the surface's
/// construction. A failure of the spline space is not an error but the refusal
/// [`NetworkSurfaceRefusal::FitFailed`], which keeps its reason.
pub fn network_surface(
    k: &Kernel,
    u: Vec<NetworkCurve>,
    v: Vec<NetworkCurve>,
    tol: Tolerances,
) -> Result<std::result::Result<BSplineSurface, NetworkSurfaceRefusal>> {
    Ok(network_surface_with_sides(k, u, v, tol)?.map(|(s, _)| s))
}

/// [`network_surface_with_sides`] with what a caller may want to say of its conditioned sides
/// ([`SideNote`]): a tangent that was shortened because the full one turned the surface back over
/// itself, or a surface that turns back whatever its length, as `folds` reads its net. Without
/// them ([`network_surface`]) every tangent keeps its length.
///
/// # Errors
///
/// As [`network_surface`].
#[allow(clippy::type_complexity)] // the surface, its sides and its notes, or a refusal
pub fn network_surface_noted(
    k: &Kernel,
    u: Vec<NetworkCurve>,
    v: Vec<NetworkCurve>,
    tol: Tolerances,
    folds: &FoldTests,
) -> Result<std::result::Result<(BSplineSurface, NetworkSides, Vec<SideNote>), NetworkSurfaceRefusal>>
{
    surface_told(k, u, v, tol, FOLD_EXTRA_CELLS, Some(folds))
}

/// [`network_surface`] with the curves at the surface's sides, as the network placed them
/// ([`NetworkSides`]): which curves a caller proves the sides on, and whether the surface is
/// closed round.
///
/// # Errors
///
/// As [`network_surface`].
pub fn network_surface_with_sides(
    k: &Kernel,
    u: Vec<NetworkCurve>,
    v: Vec<NetworkCurve>,
    tol: Tolerances,
) -> Result<std::result::Result<(BSplineSurface, NetworkSides), NetworkSurfaceRefusal>> {
    Ok(surface_within(k, u, v, tol, FOLD_EXTRA_CELLS)?.map(|(s, sides, _)| (s, sides)))
}

/// The curves at the sides of a network surface, after the network has ordered, oriented and
/// (where a direction's curves are closed, or carry the conditions) swapped its curves: the
/// surface's u runs along its u-curves, which are at `v` = its first and last parameter, and
/// its v along the v-curves, at `u` = its first and last. A caller proves the sides on these
/// curves, and reads whether the surface is closed round from here rather than from the
/// curves' geometry, so that the two never disagree (a curve whose ends are within the
/// crossing tolerance is a ring here, whatever its ends' topology says).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NetworkSides {
    /// Whether the u-curves and the v-curves are closed. Closed u-curves alone are rings round a
    /// tube: the surface is periodic in u, its seam at u's first and last parameter (one
    /// curve), and its two sides along u are rings, each closed on itself. Closed curves both
    /// ways are a network round a ring (a torus is one): the surface is periodic in v too, its
    /// second seam at v's first and last parameter, and it has no side that is not a seam.
    /// Closed v-curves alone are put in u, so the second is never closed without the first.
    pub closed: [bool; 2],
    /// On a surface closed both ways, the two neighbours of one direction with the most of the way
    /// round between them, where another curve would tell it most; `None` on any other.
    pub widest: Option<[CurveId; 2]>,
    /// The first and last u-curve (along the v-curves, or as given in a loft): the sides at the
    /// first and last v. A point stands for a side collapsed to it; with one u-curve, both are
    /// that curve. On a surface closed both ways both are the seam curve, the first u-curve.
    pub u_ends: [CurveId; 2],
    /// The first and last v-curve (along the u-curves): the sides at the first and last u. On a
    /// closed surface both are the seam curve, the first v-curve (the other v-curves lie
    /// inside). With one v-curve on an open surface, both are that curve where it crosses the
    /// u-curves at their ends. `None` where no v-curve is a side: there are none (a loft: its
    /// sides there are the curves' ends, or, round rings, the seam through their starts), or
    /// the one v-curve crosses the u-curves partway.
    pub v_ends: Option<[CurveId; 2]>,
}

/// [`network_surface_with_sides`] with `extra` cells of the fold check's work ([`check_folds`]).
#[allow(clippy::type_complexity)] // the surface, its sides and its notes, or a refusal
fn surface_within(
    k: &Kernel,
    u: Vec<NetworkCurve>,
    v: Vec<NetworkCurve>,
    tol: Tolerances,
    extra: usize,
) -> Result<std::result::Result<(BSplineSurface, NetworkSides, Vec<SideNote>), NetworkSurfaceRefusal>>
{
    surface_told(k, u, v, tol, extra, None)
}

/// [`surface_within`], with the notes where the caller hands in `folds`.
#[allow(clippy::type_complexity)] // the surface, its sides and its notes, or a refusal
fn surface_told(
    k: &Kernel,
    u: Vec<NetworkCurve>,
    v: Vec<NetworkCurve>,
    tol: Tolerances,
    extra: usize,
    folds: Option<&FoldTests>,
) -> Result<std::result::Result<(BSplineSurface, NetworkSides, Vec<SideNote>), NetworkSurfaceRefusal>>
{
    match build(k, u, v, tol, extra, folds).map_err(|e| fit_failed(e, None)) {
        Ok(s) => Ok(Ok(s)),
        Err(Stop::Refused(r)) => Ok(Err(r)),
        Err(Stop::Failed(e)) => Err(e),
    }
}

fn build(
    k: &Kernel,
    u: Vec<NetworkCurve>,
    v: Vec<NetworkCurve>,
    tol: Tolerances,
    extra: usize,
    folds: Option<&FoldTests>,
) -> Step<(BSplineSurface, NetworkSides, Vec<SideNote>)> {
    if !(tol.cross > 0.0 && tol.cross.is_finite() && tol.fit > 0.0 && tol.fit.is_finite()) {
        return Err(Stop::Failed(bad("the tolerances must be positive")));
    }
    if u.len() > MAX_NETWORK_CURVES || v.len() > MAX_NETWORK_CURVES {
        return refuse(NetworkSurfaceRefusal::TooManyCurves);
    }
    let id = |family: Family, index: usize| CurveId { family, index };
    let mut us: Vec<Track> = u
        .into_iter()
        .enumerate()
        .map(|(i, c)| Track::new(id(Family::U, i), c))
        .collect::<Step<_>>()?;
    let mut vs: Vec<Track> = v
        .into_iter()
        .enumerate()
        .map(|(i, c)| Track::new(id(Family::V, i), c))
        .collect::<Step<_>>()?;
    // Closed curves (their ends within the crossing tolerance) are the rings of a tube: the
    // surface is periodic along them. They go in the u-direction, whose curves are then all
    // closed (a point may stand for a ring of no size, the apex of a cone), and carry no
    // continuity condition yet; the curves across a tube lie inside the network, so they carry
    // none either. Closed curves both ways close the surface both ways (a torus): every curve
    // then lies inside it, so none carries a condition and none is a point.
    for t in us.iter_mut().chain(vs.iter_mut()).filter(|t| !t.point) {
        t.closed = t
            .pts
            .first()
            .zip(t.pts.last())
            .is_some_and(|(a, b)| a.distance(*b) <= tol.cross);
    }
    let first_closed = |ts: &[Track]| ts.iter().find(|t| t.closed).map(|t| t.id);
    if first_closed(&us).is_none() && first_closed(&vs).is_some() {
        std::mem::swap(&mut us, &mut vs);
    }
    let closed = [first_closed(&us).is_some(), first_closed(&vs).is_some()];
    let [closed_u, closed_v] = closed;
    for ts in [&us, &vs] {
        let open = ts.iter().find(|t| !t.closed && !t.point).map(|t| t.id);
        if let (Some(closed), Some(open)) = (first_closed(ts), open) {
            return refuse(NetworkSurfaceRefusal::ClosedAndOpen { closed, open });
        }
    }
    if closed_u {
        if let Some(t) = us.iter().find(|t| t.condition.is_some()) {
            return refuse(if closed_v {
                NetworkSurfaceRefusal::ConditionInside { curve: t.id }
            } else {
                NetworkSurfaceRefusal::ClosedConditioned { curve: t.id }
            });
        }
        if let Some(t) = vs.iter().find(|t| t.condition.is_some()) {
            return refuse(NetworkSurfaceRefusal::ConditionInside { curve: t.id });
        }
    }
    if closed_v {
        if us.iter().chain(&vs).any(|t| t.point) {
            let point = us.iter().chain(&vs).find(|t| t.point).map(|t| t.id);
            return match point {
                Some(curve) => refuse(NetworkSurfaceRefusal::PointOnRing { curve }),
                None => Err(internal("a point")),
            };
        }
        for ts in [&us, &vs] {
            if let [t] = ts.as_slice() {
                return refuse(NetworkSurfaceRefusal::ClosedBothWaysOneCurve { curve: t.id });
            }
        }
    }
    let conditioned = |ts: &[Track]| ts.iter().any(|t| t.condition.is_some());
    let both = conditioned(&us) && conditioned(&vs);
    if both {
        // Conditions on curves of both directions meet at corners: two curves each way.
        if us.len() < 2 || vs.len() < 2 {
            return refuse(NetworkSurfaceRefusal::ConditionsBothWays);
        }
    }
    // Conditions go on the u-curves (on both directions when both carry some), and there are
    // two u-curves where possible.
    if !closed_u
        && ((conditioned(&vs) && !both) || (us.len() < 2 && vs.len() >= 2 && !conditioned(&us)))
    {
        std::mem::swap(&mut us, &mut vs);
    }
    let size = us
        .iter()
        .chain(&vs)
        .flat_map(|t| t.pts.iter())
        .fold(None, |acc: Option<(Vec3, Vec3)>, p| {
            Some(acc.map_or((*p, *p), |(lo, hi)| lo_hi(lo, hi, *p)))
        });
    let size = size.map_or(0.0, |(lo, hi)| lo.distance(hi));
    match (us.len(), vs.len()) {
        (0, _) | (1, 0) => return refuse(NetworkSurfaceRefusal::TooFewCurves),
        (1, _) if !conditioned(&us) => return refuse(NetworkSurfaceRefusal::OneCurve),
        _ => {}
    }
    let (nu, nv) = (us.len(), vs.len());
    // A side collapsed to a point: one at most, with another curve beside it in its own direction,
    // and the curves the other way (if any) running from it to the far side.
    let points = |ts: &[Track]| ts.iter().filter(|t| t.point).count();
    match (points(&us), points(&vs)) {
        (0, 0) => {}
        (1, 0) if nu >= 2 && nv != 1 => {}
        (0, 1) if nv >= 2 && nu >= 2 => {}
        _ => return refuse(NetworkSurfaceRefusal::PointMisplaced),
    }

    // Crossings: x[i][j] where u-curve i meets v-curve j (s along u-curve i, r along v-curve j).
    // Where one of them is a point, the crossing is that point itself, so that every curve
    // through it is moved onto it and the side stays collapsed.
    let mut x: Vec<Vec<Crossing>> = Vec::new();
    for a in &mut us {
        let mut row = Vec::new();
        for b in &mut vs {
            let mut c = closest(a, b, tol.cross)?;
            if a.point {
                c.at = a.point(0.0)?;
            } else if b.point {
                c.at = b.point(0.0)?;
            }
            row.push(c);
        }
        x.push(row);
    }
    // The first curve of a direction that is not a point (orders are read along it).
    let first_curve = |ts: &[Track]| ts.iter().position(|t| !t.point).unwrap_or(0);
    if closed_u {
        seams(&mut us, &mut x, nv)?;
    }
    if closed_v {
        // likewise each v-curve, where the first u-curve crosses it: the two seams cross at one
        // corner, which is at 0 on both
        x = crossed_over(&x);
        seams(&mut vs, &mut x, nu)?;
        x = crossed_over(&x);
    }

    // Order and orient: the u-curves in their order along the first v-curve, each v-curve running
    // from the first u-curve to the last; likewise the v-curves along the first u-curve.
    if nv >= 1 && nu >= 2 {
        let mut order: Vec<usize> = (0..nu).collect();
        let j0 = first_curve(&vs);
        let r_at = |i: usize| cross_at(&x, i, j0).map_or(0.0, |c| c.r);
        order.sort_by(|a, b| r_at(*a).total_cmp(&r_at(*b)));
        us = reorder(us, &order);
        x = reorder(x, &order);
        for (j, vj) in vs.iter_mut().enumerate() {
            // A point runs no way: nothing to orient. Closed curves: [`ring`], below.
            if vj.point || closed_v {
                continue;
            }
            let rs: Vec<f64> = (0..nu)
                .map(|i| cross_at(&x, i, j).map(|c| c.r))
                .collect::<Step<_>>()?;
            match direction(&rs) {
                Some(true) => {}
                Some(false) => {
                    vj.flipped = !vj.flipped;
                    for row in &mut x {
                        if let Some(c) = row.get_mut(j) {
                            c.r = 1.0 - c.r;
                        }
                    }
                }
                None => return refuse(NetworkSurfaceRefusal::OutOfOrder { curve: vj.id }),
            }
        }
    } else if nv >= 1 {
        // One conditioned u-curve: each v-curve starts on it.
        if let Some(row) = x.first_mut() {
            for (vj, c) in vs.iter_mut().zip(row.iter_mut()) {
                if c.r > 0.5 {
                    vj.flipped = !vj.flipped;
                    c.r = 1.0 - c.r;
                }
            }
        }
    }
    if nv >= 2 {
        let mut order: Vec<usize> = (0..nv).collect();
        let i0 = first_curve(&us);
        let s_at = |j: usize| cross_at(&x, i0, j).map_or(0.0, |c| c.s);
        order.sort_by(|a, b| s_at(*a).total_cmp(&s_at(*b)));
        vs = reorder(vs, &order);
        for row in &mut x {
            *row = reorder(std::mem::take(row), &order);
        }
        for (ui, row) in us.iter_mut().zip(x.iter_mut()) {
            if ui.point || closed_u {
                continue;
            }
            let ss: Vec<f64> = row.iter().map(|c| c.s).collect();
            match direction(&ss) {
                Some(true) => {}
                Some(false) => {
                    ui.flipped = !ui.flipped;
                    for c in row.iter_mut() {
                        c.s = 1.0 - c.s;
                    }
                }
                None => return refuse(NetworkSurfaceRefusal::OutOfOrder { curve: ui.id }),
            }
        }
    }
    if closed_v {
        let (made, sides) = ring(k, &mut us, &mut vs, x, size, tol, extra)?;
        // (no condition on any curve: nothing to note)
        let made = surface(&made.su, &made.sv, &made.net)?;
        return Ok((made, sides, Vec::new()));
    }
    if closed_u {
        ring_senses(&mut us, &mut x, nv)?;
    } else if nv < 2 {
        // No order along the u-curves: each runs the way the one before it does.
        for i in 1..nu {
            let (prev_point, this_point) = (track(&mut us, i - 1)?.point, track(&mut us, i)?.point);
            if this_point || prev_point {
                continue;
            }
            let prev = track(&mut us, i - 1)?;
            let (ps, pe) = (prev.point(0.0)?, prev.point(1.0)?);
            let this = track(&mut us, i)?;
            let (s, e) = (this.point(0.0)?, this.point(1.0)?);
            if s.distance(ps) + e.distance(pe) > s.distance(pe) + e.distance(ps) {
                this.flipped = !this.flipped;
                if let Some(row) = x.get_mut(i) {
                    for c in row.iter_mut() {
                        c.s = 1.0 - c.s;
                    }
                }
            }
        }
    }
    // Where every curve of a loft ends at one point, that point ([`Network::meet`]).
    let mut meet: [Option<Vec3>; 2] = [None, None];
    // (a ring has no ends)
    if nv == 0 && !closed_u {
        // A loft passes through the curves in turn, so along each end it runs through their ends
        // in turn. Two neighbours that meet at an end (cross there, within the crossing
        // tolerance) hold it still for one step; unless every curve ends at that point it then
        // has to move on, and a smooth path through a point it stands still at overshoots back
        // past it: the surface folds out past its curves. Curves that meet end to end are the
        // sides of a patch, not sections across it.
        for (slot, e) in meet.iter_mut().zip([0.0, 1.0]) {
            let ends: Vec<Vec3> = us.iter_mut().map(|t| t.point(e)).collect::<Step<_>>()?;
            if let Some(first) = common_end(&ends, tol.cross)? {
                // the side of a three-sided patch: the first curve's end stands for it
                if ends.len() >= 2 {
                    *slot = Some(first);
                }
                continue;
            }
            let meet =
                |a: Vec3, b: Vec3| -> Step<bool> { Ok(point_distance(a, b)?.value <= tol.cross) };
            for (i, w) in ends.windows(2).enumerate() {
                if let [a, b] = w {
                    if meet(*a, *b)? {
                        let (a, b) = (track(&mut us, i)?.id, track(&mut us, i + 1)?.id);
                        return refuse(NetworkSurfaceRefusal::MeetAtEnd { a, b });
                    }
                }
            }
        }
    }

    // A point is a side: the first or last curve of its direction.
    for ts in [&us, &vs] {
        for (i, t) in ts.iter().enumerate() {
            if t.point && i != 0 && i + 1 != ts.len() {
                return refuse(NetworkSurfaceRefusal::PointInside { curve: t.id });
            }
        }
    }
    // Conditions only on the first and last u-curve.
    for (i, t) in us.iter().enumerate() {
        if t.condition.is_some() && i != 0 && i + 1 != nu {
            return refuse(NetworkSurfaceRefusal::ConditionInside { curve: t.id });
        }
    }
    let end_order = [
        us.first().map_or(0, |t| t.continuity().order()),
        if nu >= 2 {
            us.last().map_or(0, |t| t.continuity().order())
        } else {
            0
        },
    ];
    // Conditions only on the first and last v-curve.
    for (j, t) in vs.iter().enumerate() {
        if t.condition.is_some() && j != 0 && j + 1 != nv {
            return refuse(NetworkSurfaceRefusal::ConditionInside { curve: t.id });
        }
    }
    let end_order_v = [
        vs.first().map_or(0, |t| t.continuity().order()),
        if nv >= 2 {
            vs.last().map_or(0, |t| t.continuity().order())
        } else {
            0
        },
    ];

    // Network parameters (a point has no positions along it to average).
    let rows: Vec<Vec<f64>> = x
        .iter()
        .zip(&us)
        .filter(|(_, t)| !t.point)
        .map(|(row, _)| row.iter().map(|c| c.s).collect())
        .collect();
    let v_ids: Vec<CurveId> = vs.iter().map(|t| t.id).collect();
    let ubar = direction_params(rows, nv, &v_ids, closed_u)?;
    let vbar: Vec<f64> = if nv == 0 {
        chord_params(&mut us)?
    } else if nu >= 2 {
        let cols: Vec<Vec<f64>> = (0..nv)
            .filter(|j| vs.get(*j).is_some_and(|t| !t.point))
            .map(|j| {
                (0..nu)
                    .map(|i| cross_at(&x, i, j).map(|c| c.r))
                    .collect::<Step<_>>()
            })
            .collect::<Step<_>>()?;
        let u_ids: Vec<CurveId> = us.iter().map(|t| t.id).collect();
        network_params(&cols, nu, &u_ids)?
    } else {
        // One conditioned curve, crossed at the start of every v-curve.
        for (j, vj) in vs.iter().enumerate() {
            if cross_at(&x, 0, j)?.r * vj.length > tol.cross {
                let u0 = track(&mut us, 0)?.id;
                return refuse(NetworkSurfaceRefusal::MustStartOn { v: vj.id, u: u0 });
            }
        }
        vec![0.0]
    };
    // Likewise with curves both ways, where every u-curve ends at one point and no v-curve
    // crosses them there: two curves that meet at one end and a curve across their other ends
    // (solidcraft#17053). The side there is that point, as in a loft. Only one v-curve leaves
    // an end uncrossed: two or more cross at both ends, and one crossing at an end is placed
    // at it exactly ([`network_params`]).
    if !closed_u && nu >= 2 && nv >= 1 && points(&us) == 0 && points(&vs) == 0 {
        for (slot, e) in meet.iter_mut().zip([0.0, 1.0]) {
            if !ubar.contains(&e) {
                let ends: Vec<Vec3> = us.iter_mut().map(|t| t.point(e)).collect::<Step<_>>()?;
                *slot = common_end(&ends, tol.cross)?;
            }
        }
    }

    // A point is placed evenly: its crossings sit at the network parameters themselves.
    for (i, row) in x.iter_mut().enumerate() {
        for (j, c) in row.iter_mut().enumerate() {
            if us.get(i).is_some_and(|t| t.point) {
                c.s = ubar.get(j).copied().unwrap_or(c.s);
            }
            if vs.get(j).is_some_and(|t| t.point) {
                c.r = vbar.get(i).copied().unwrap_or(c.r);
            }
        }
    }

    let ends = |ts: &[Track]| Some([ts.first()?.id, ts.last()?.id]);
    let Some(u_ends) = ends(&us) else {
        return refuse(NetworkSurfaceRefusal::TooFewCurves);
    };
    // One open v-curve is a side only where it crosses the u-curves at their ends (its network
    // parameter is then that end exactly, [`network_params`]); crossing them partway, it lies
    // inside the surface.
    let inside = !closed_u && nv == 1 && ubar.first().is_some_and(|x| *x > 0.0 && *x < 1.0);
    let v_ends = ends(&vs)
        .filter(|_| !inside)
        .map(|[first, last]| [first, if closed_u { first } else { last }]);
    let sides = NetworkSides {
        widest: None,
        closed,
        u_ends,
        v_ends,
    };
    let network = Network {
        x,
        ubar,
        vbar,
        nu,
        nv,
        size,
        end_order,
        end_order_v,
        both,
        meet,
        closed,
    };
    let mut made = construct(k, &mut us, &mut vs, &network, tol)?;
    if closed_u {
        close_seam(&mut made.net);
    }
    if !made.checks.is_empty() {
        let mut at_one = || at_strengths(k, &mut us, &mut vs, &network, tol, &|_, _| 1.0);
        check_folds(k, &made, &mut at_one, extra)?;
    }
    let (made, notes) = turns::settle(k, folds, &made, &mut us, &mut vs, &network, tol, extra)?;
    Ok((made, sides, notes))
}

/// The seam of a surface closed in u: the clamped net's first and last columns are the surface at
/// 0 and 1, the same curve to rounding by the periodic fits; one curve exactly, so that the
/// face's seam edge is one edge.
fn close_seam(net: &mut [Vec<Vec3>]) {
    if let Some(first) = net.first().cloned() {
        if let Some(last) = net.last_mut() {
            *last = first;
        }
    }
}

/// The ring through closed curves both ways, two or more each, in their order round and with
/// their crossings `x` read from their seams ([`seams`]): the surface, facing out, and its sides.
///
/// With three curves or more across, each curve's crossings say which way round it runs
/// ([`ring_senses`]). With two they don't, and the ways are taken in the order [`ring_ways`]
/// gives them, past those that fold, to the first that has a normal everywhere
/// ([`first_regular`]). Where all fold, the refusal is the likeliest way's. Whatever a refusal is,
/// two curves of a direction that meet ([`meeting`]) are its cause, and are named instead.
fn ring<'a>(
    k: &Kernel,
    us: &mut [Track<'a>],
    vs: &mut [Track<'a>],
    mut x: Vec<Vec<Crossing>>,
    size: f64,
    tol: Tolerances,
    extra: usize,
) -> Step<(Made, NetworkSides)> {
    let (nu, nv) = (us.len(), vs.len());
    let as_read = || vec![RingWay::default()];
    let ways_u = if nv < 3 {
        ring_ways(us, &x)?
    } else {
        ring_senses(us, &mut x, nv)?;
        as_read()
    };
    x = crossed_over(&x);
    let ways_v = if nu < 3 {
        ring_ways(vs, &x)?
    } else {
        ring_senses(vs, &mut x, nu)?;
        as_read()
    };
    let x = crossed_over(&x);
    let mut ways: Vec<(f64, [&[usize]; 2])> = ways_u
        .iter()
        .flat_map(|a| {
            ways_v
                .iter()
                .map(move |b| (a.loss + b.loss, [a.turned.as_slice(), b.turned.as_slice()]))
        })
        .collect();
    ways.sort_by(|a, b| a.0.total_cmp(&b.0));
    ways.truncate(RING_WAYS);
    let mut met = false;
    let found = first_regular(&ways, |[turned_u, turned_v]| {
        let mut x = x.clone();
        turn_rings(us, &mut x, turned_u);
        x = crossed_over(&x);
        turn_rings(vs, &mut x, turned_v);
        x = crossed_over(&x);
        // (a fit that fails is a refusal here too: curves that meet can be why)
        let made = ring_as_turned(k, us, vs, x, size, tol, extra).map_err(|e| fit_failed(e, None));
        // as they were, for the next way
        for (ts, turned) in [(&mut *us, turned_u), (&mut *vs, turned_v)] {
            for i in *turned {
                let t = track(ts, *i)?;
                t.flipped = !t.flipped;
            }
        }
        if !met && matches!(made, Err(Stop::Refused(_))) {
            met = true;
            for ts in [&mut *us, &mut *vs] {
                if let Some((a, b, at)) = meeting(k, ts, tol.cross)? {
                    return refuse(NetworkSurfaceRefusal::RingCurvesMeet {
                        a,
                        b,
                        at: at.to_array(),
                    });
                }
            }
        }
        made
    })?;
    match found {
        Found::One(made) => Ok(made),
        Found::Two([a, b]) => {
            // the first curve that runs another way in the one than in the other
            let differs = |a: &[usize], b: &[usize]| {
                let once = |p: &[usize], q: &[usize]| p.iter().copied().find(|i| !q.contains(i));
                once(a, b).or_else(|| once(b, a))
            };
            let [[au, av], [bu, bv]] = [a, b];
            let curve = match (differs(au, bu), differs(av, bv)) {
                (Some(i), _) => track(us, i)?.id,
                (None, Some(j)) => track(vs, j)?.id,
                (None, None) => return Err(internal("two ways round a ring that are one")),
            };
            refuse(NetworkSurfaceRefusal::RingEitherWay { curve })
        }
    }
}

/// Whether `e` says that a ring folds, at a place found ([`check_ring`]).
fn folds(e: &Stop) -> bool {
    matches!(e, Stop::Refused(NetworkSurfaceRefusal::RingFolds { .. }))
}

/// What [`first_regular`] finds: the one thing made, or the two ways that serve alike.
#[derive(Debug, PartialEq)]
enum Found<T, W> {
    One(T),
    Two([W; 2]),
}

/// The first of `ways` (each with its loss, least first) that `make` makes, past those that
/// [`folds`] rules out; or two, where the next one within [`ALIKE_WAYS`] of its loss is made as
/// well, so that rounding never decides between them. Where all fold, the first refusal.
///
/// More than one way is built here on purpose, though a construction is otherwise chosen from the
/// geometry and built once. Two curves across don't say which way round the others run, so each
/// way is a correct reading of the same curves, built by the same construction, and [`ring_ways`]
/// only says which is likelier: on rare sound rings it puts the right way second. What rules a way
/// out is a property of its surface, the fold the certificate finds at a place (or comes too near
/// to tell from one, which is refused just the same), not that its construction failed. Any other
/// refusal says nothing against the way, so it ends the search and is given back: after a check
/// that ran out of work ([`NetworkSurfaceRefusal::RingUndecided`]) above all, a less likely ring
/// is never built in its place. The ways are at most [`RING_WAYS`].
fn first_regular<T, W: Copy>(
    ways: &[(f64, W)],
    mut make: impl FnMut(&W) -> Step<T>,
) -> Step<Found<T, W>> {
    let mut refused: Option<Stop> = None;
    let mut found: Option<(f64, W, T)> = None;
    for (loss, way) in ways {
        let other = found.as_ref().map(|(least, other, _)| (*least, *other));
        if other.is_some_and(|(least, _)| *loss > least + ALIKE_WAYS) {
            break;
        }
        match make(way) {
            Ok(made) => match other {
                Some((_, other)) => return Ok(Found::Two([other, *way])),
                None => found = Some((*loss, *way, made)),
            },
            // the likeliest way's fold stands for the others'
            Err(e) if folds(&e) => refused = refused.or(Some(e)),
            Err(e) => return Err(e),
        }
    }
    match (found, refused) {
        (Some((_, _, made)), _) => Ok(Found::One(made)),
        (None, Some(e)) => Err(e),
        (None, None) => Err(internal("a ring without a way round")),
    }
}

/// [`ring`] with its curves running as they now do: closed both ways, shown regular
/// ([`check_ring`]) and facing out ([`turn_outward`]).
fn ring_as_turned<'a>(
    k: &Kernel,
    us: &mut [Track<'a>],
    vs: &mut [Track<'a>],
    x: Vec<Vec<Crossing>>,
    size: f64,
    tol: Tolerances,
    extra: usize,
) -> Step<(Made, NetworkSides)> {
    let (nu, nv) = (us.len(), vs.len());
    let ids = |ts: &[Track]| -> Vec<CurveId> { ts.iter().map(|t| t.id).collect() };
    let places = |x: &[Vec<Crossing>]| -> Vec<Vec<f64>> {
        x.iter()
            .map(|row| row.iter().map(|c| c.s).collect())
            .collect()
    };
    let ubar = direction_params(places(&x), nv, &ids(vs), true)?;
    let vbar = direction_params(places(&crossed_over(&x)), nu, &ids(us), true)?;
    let (Some(first_u), Some(first_v), Some(between)) = (
        us.first().map(|t| t.id),
        vs.first().map(|t| t.id),
        widest_gap(us, &vbar, vs, &ubar),
    ) else {
        return Err(internal("a ring without curves"));
    };
    let sides = NetworkSides {
        closed: [true; 2],
        widest: Some(between),
        u_ends: [first_u; 2],
        v_ends: Some([first_v; 2]),
    };
    let network = Network {
        x,
        ubar,
        vbar,
        nu,
        nv,
        size,
        end_order: [0, 0],
        end_order_v: [0, 0],
        both: false,
        meet: [None, None],
        closed: [true; 2],
    };
    let mut made = construct(k, us, vs, &network, tol)?;
    close_seam(&mut made.net);
    // the second seam, its ends the same corner as the first's
    for column in &mut made.net {
        if let Some(first) = column.first().copied() {
            if let Some(last) = column.last_mut() {
                *last = first;
            }
        }
    }
    check_ring(k, &made, between, tol.fit, extra)?;
    turn_outward(&mut made)?;
    Ok((made, sides))
}

/// Two of the curves `ts` that come within `tol` of each other, and where: the first pair, in
/// their order round.
fn meeting(k: &Kernel, ts: &mut [Track], tol: f64) -> Step<Option<(CurveId, CurveId, Vec3)>> {
    let mut rest = ts;
    while let Some((a, others)) = rest.split_first_mut() {
        for b in others.iter_mut() {
            k.check_cancelled(OP_RING)?;
            // the nearest samples, by their places as the curves were given, then the nearest
            // points about them, from the seams
            let mut nearest = (f64::INFINITY, 0.0, 0.0);
            for (q, r) in b.pts.iter().zip(&b.s) {
                for (p, s) in a.pts.iter().zip(&a.s) {
                    let d = p.distance(*q);
                    if d < nearest.0 {
                        nearest = (d, *s, *r);
                    }
                }
            }
            let (s, r) = (a.s_of_raw(nearest.1), b.s_of_raw(nearest.2));
            let c = refine(a, b, s, r)?;
            let c = round_the_end(a, b, c)?;
            if a.point(c.s)?.distance(b.point(c.r)?) <= tol {
                return Ok(Some((a.id, b.id, c.at)));
            }
        }
        rest = others;
    }
    Ok(None)
}

/// The two neighbours farthest apart round a network closed both ways, by the share of the way
/// round between them (their network parameters, `vbar` of the u-curves and `ubar` of the
/// v-curves, each from 0 round to 1): where another curve tells the surface most. Of shares
/// alike, the u-curves'.
fn widest_gap(us: &[Track], vbar: &[f64], vs: &[Track], ubar: &[f64]) -> Option<[CurveId; 2]> {
    const ALIKE: f64 = 1e-6;
    let mut widest: Option<(f64, [CurveId; 2])> = None;
    for (ts, at) in [(us, vbar), (vs, ubar)] {
        let first = ts.first()?.id;
        let next = ts.iter().skip(1).map(|t| t.id).chain([first]);
        let to = at.iter().skip(1).copied().chain([1.0]);
        for (((t, next), from), to) in ts.iter().zip(next).zip(at).zip(to) {
            if widest.is_none_or(|(w, _)| to - from > w + ALIKE) {
                widest = Some((to - from, [t.id, next]));
            }
        }
    }
    widest.map(|(_, ids)| ids)
}

/// A surface closed both ways that isn't shown regular everywhere ([`first_cells_shown`], along
/// both parameters, with the curves' fitting tolerance `tol` as the least a tangent across counts
/// for) is refused ([`ring_shown`]), naming `between`. A ring that turns
/// over between its curves has a point without a normal where it does: its normal can't change sides
/// without one where the surface is tangent continuous, as it is but along a corner its curves have
/// ([`joint_breaks`]). Each side of such a corner is shown by itself, not how far it turns there.
fn check_ring(k: &Kernel, made: &Made, between: [CurveId; 2], tol: f64, extra: usize) -> Step<()> {
    let patches = fold_patches(&made.su, &made.sv, &made.net, 0.0)?;
    let mut work = FoldWork {
        k,
        left: extra.saturating_add(patches.len()),
    };
    let shown = first_cells_shown(&mut work, patches, &[(true, tol), (false, tol)])?;
    ring_shown(&shown, made, between)
}

/// What [`check_ring`] says of `shown`: nothing, or its refusal. Work that ran out shows nothing
/// of any place, and is not told as a fold.
fn ring_shown(shown: &Shown, made: &Made, between: [CurveId; 2]) -> Step<()> {
    match *shown {
        Shown::Regular => Ok(()),
        Shown::Not([u0, u1, v0, v1]) => {
            let (u, v) = ((u0 + u1) / 2.0, (v0 + v1) / 2.0);
            let at = surface_of(made)?.eval(u, v, Side::Left, Side::Left)?;
            refuse(NetworkSurfaceRefusal::RingFolds {
                between,
                at: at.to_array(),
            })
        }
        Shown::Spent => refuse(NetworkSurfaceRefusal::RingUndecided { between }),
    }
}

/// The surface of `made`.
fn surface_of(made: &Made) -> Step<Surface> {
    let rows = made
        .net
        .iter()
        .map(|col| col.iter().copied().map(CPoint::from_point).collect())
        .collect();
    Ok(Surface::new(
        rows,
        made.su.degree(),
        made.sv.degree(),
        made.su.knots().to_vec(),
        made.sv.knots().to_vec(),
    )?)
}

/// Turns a closed surface round in u where its normal `S_u × S_v` points into what it encloses:
/// where `∫ (S - S₀)·(S_u × S_v) / 3`, the volume it encloses by the divergence theorem, signed,
/// is negative. Three Gauss points each way on each patch, exact to degree 5, give a sign: the
/// volume is that of a ring, far from 0.
fn turn_outward(made: &mut Made) -> Step<()> {
    // The Gauss points on [0, 1]: (1 ∓ √0.6)/2, and their weights.
    const GAUSS: [(f64, f64); 3] = [
        (0.112_701_665_379_258_3, 5.0 / 18.0),
        (0.5, 4.0 / 9.0),
        (0.887_298_334_620_741_7, 5.0 / 18.0),
    ];
    let s = surface_of(made)?;
    let spans = |knots: &[f64]| -> Vec<(f64, f64)> {
        knots
            .windows(2)
            .filter_map(|w| match w {
                [a, b] if b > a => Some((*a, *b)),
                _ => None,
            })
            .flat_map(|(a, b)| GAUSS.map(|(x, w)| (a + (b - a) * x, (b - a) * w)))
            .collect()
    };
    let (along_u, along_v) = (spans(made.su.knots()), spans(made.sv.knots()));
    let from = made
        .net
        .first()
        .and_then(|c| c.first())
        .copied()
        .ok_or_else(|| internal("an empty net"))?;
    let mut volume = 0.0;
    for &(u, wu) in &along_u {
        for &(v, wv) in &along_v {
            let mut d = [[Vec3::ZERO; 2]; 2];
            s.first_derivs_into(u, v, Side::Left, Side::Left, false, &mut d)?;
            let [[p, dv], [du, _]] = d;
            volume += wu * wv * (p - from).dot(du.cross(dv));
        }
    }
    if volume < 0.0 {
        made.net.reverse();
        let knots = made.su.knots();
        let (first, last) = (
            knots.first().copied().unwrap_or(0.0),
            knots.last().copied().unwrap_or(1.0),
        );
        let turned = knots.iter().rev().map(|x| first + last - x).collect();
        made.su = Space::new(made.su.degree(), turned)?;
    }
    Ok(())
}

/// What [`build`] finds before the strengths enter: the crossings, the network parameters, the
/// counts, the network's size, the derivative orders at the ends of each family, and whether
/// conditions sit on both.
struct Network {
    x: Vec<Vec<Crossing>>,
    ubar: Vec<f64>,
    vbar: Vec<f64>,
    nu: usize,
    nv: usize,
    size: f64,
    end_order: [usize; 2],
    end_order_v: [usize; 2],
    both: bool,
    /// In a loft of curves in one direction, the point every curve ends at (within the
    /// crossing tolerance, as [`build`] finds them to meet), at their start and at their end:
    /// the collapsed side of a three-sided patch, the first curve's end standing for it.
    /// With curves in both directions, the same where every u-curve ends at one point and no
    /// v-curve crosses them there. `None` where the curves' ends are apart.
    meet: [Option<Vec3>; 2],
    /// The u-curves are closed (rings): the surface is periodic in u, its seam on the first
    /// v-curve (at `ū = 0`, and round again at 1) or, with no v-curves, at the start of the
    /// first ring and the nearest points of the others ([`seams`]). Likewise the v-curves, in
    /// v, with the seam on the first u-curve ([`NetworkSides::closed`]).
    closed: [bool; 2],
}

/// The surface [`construct`] makes, before the fold check: its spaces and net, and the
/// conditioned ends whose strength is above 1.
pub struct Made {
    su: Space,
    sv: Space,
    net: Vec<Vec<Vec3>>,
    checks: Vec<FoldCheck>,
    /// The parts a loft of curves in one direction is skinned from ([`turns::settle`]).
    loft: Option<turns::Loft>,
}

/// [`construct`] with the tangent strength of every conditioned curve set to what `strength` says
/// for it and its own, then put back: every one at 1 is the surface the fold check compares with
/// ([`check_folds`]), others are the shorter tangents [`turns::settle`] tries.
fn at_strengths<'a>(
    kernel: &Kernel,
    us: &mut [Track<'a>],
    vs: &mut [Track<'a>],
    network: &Network,
    tol: Tolerances,
    strength: &dyn Fn(CurveId, f64) -> f64,
) -> Step<Made> {
    let mut given = Vec::new();
    for t in us.iter_mut().chain(vs.iter_mut()) {
        let id = t.id;
        if let Some(c) = t.condition.as_mut() {
            given.push(c.strength);
            c.strength = strength(id, c.strength);
        }
    }
    let made = construct(kernel, us, vs, network, tol);
    let mut given = given.into_iter();
    for t in us.iter_mut().chain(vs.iter_mut()) {
        if let Some(c) = t.condition.as_mut() {
            c.strength = given.next().unwrap_or(1.0);
        }
    }
    made
}

/// The strength-dependent part of [`build`]: the placements, the operators, the conditions'
/// fields, the fits and the sum, as a net with its spaces.
#[allow(clippy::too_many_lines)] // one construction, kept in the shape it was moved in
fn construct<'a>(
    kernel: &Kernel,
    mut us: &mut [Track<'a>],
    mut vs: &mut [Track<'a>],
    network: &Network,
    tol: Tolerances,
) -> Step<Made> {
    let Network {
        x,
        ubar,
        vbar,
        nu,
        nv,
        size,
        end_order,
        end_order_v,
        both,
        meet,
        closed: [periodic_u, periodic_v],
    } = network;
    let (nu, nv, size, end_order, end_order_v, both) =
        (*nu, *nv, *size, *end_order, *end_order_v, *both);
    let (periodic_u, periodic_v) = (*periodic_u, *periodic_v);
    // Placements: each curve through its crossings at the network parameters, its speed where
    // it ends on a conditioned curve of the other direction scaled by that curve's tangent
    // strength. Conditions sit only on first and last curves: a curve's first node is its
    // crossing with the first curve across (network parameter 0), its last node its crossing
    // with the last one (1) where there are two or more ([`place_nodes`]).
    let ends_on = |ts: &[Track]| {
        let n = ts.len();
        [
            ts.first().map_or(1.0, Track::strength),
            if n >= 2 {
                ts.last().map_or(1.0, Track::strength)
            } else {
                1.0
            },
        ]
    };
    let (ends_u, ends_v) = (ends_on(vs), ends_on(us));
    let mut up = Vec::new();
    for (i, t) in us.iter_mut().enumerate() {
        let cross: Vec<(f64, f64, Vec3)> = (0..nv)
            .map(|j| {
                let c = cross_at(x, i, j)?;
                Ok((param(ubar, j)?, c.s, c.at))
            })
            .collect::<Step<_>>()?;
        up.push(placed_round(t, cross, ends_u, periodic_u)?);
    }
    let mut vp = Vec::new();
    for (j, t) in vs.iter_mut().enumerate() {
        let cross: Vec<(f64, f64, Vec3)> = (0..nu)
            .map(|i| {
                let c = cross_at(x, i, j)?;
                Ok((param(vbar, i)?, c.r, c.at))
            })
            .collect::<Step<_>>()?;
        vp.push(placed_round(t, cross, ends_v, periodic_v)?);
    }

    // The operators across: Π_v over the u-curves and Π_u over the v-curves, each with the end
    // conditions of the curves it interpolates; and the plain ones (values at the crossings only)
    // the corrections are interpolated with. With conditions on the u-curves only, Π_u is plain.
    // Round closed curves the operators across are periodic: no curve carries conditions there.
    let across_v = if periodic_v {
        Across::periodic(vbar)?
    } else {
        Across::new(vbar, end_order)?
    };
    let across_u = match nv {
        0 => None,
        _ if periodic_u => Some(Across::periodic(ubar)?),
        _ => Some(Across::new(ubar, end_order_v)?),
    };
    let plain_u = match nv {
        0 => None,
        _ if periodic_u => Some(Across::periodic(ubar)?),
        _ => Some(Across::new(ubar, [0, 0])?),
    };
    let plain_v = if end_order_v == [0, 0] {
        None
    } else {
        Some(Across::new(vbar, [0, 0])?)
    };
    // A corner where conditioned curves of both directions meet needs one tangent plane for the
    // two faces (#23840). It is checked before the crossing curves are checked against each
    // face, which would otherwise name one of the two curves as leaving the other's face.
    for (eu, &ou) in end_order.iter().enumerate() {
        for (ev, &ov) in end_order_v.iter().enumerate() {
            if ou == 0 || ov == 0 {
                continue;
            }
            let i = if eu == 0 { 0 } else { nu.saturating_sub(1) };
            let j = if ev == 0 { 0 } else { nv.saturating_sub(1) };
            let fu = end_frame(us, &up, i, param(ubar, j)?)?;
            let fv = end_frame(vs, &vp, j, param(vbar, i)?)?;
            // the angle between the two tangent planes, whichever way each normal points
            let sin = fu.n.cross(fv.n).length().clamp(0.0, 1.0);
            if sin > det::sin(TANGENT_TOL) {
                return refuse(NetworkSurfaceRefusal::CreasedCorner {
                    u: track(us, i)?.id,
                    v: track(vs, j)?.id,
                    at: cross_at(x, i, j)?.at.to_array(),
                    degrees: det::asin(sin).to_degrees(),
                });
            }
            // G2 on both: one second fundamental form too
            if ou >= 2 && ov >= 2 {
                let (difference, largest) = fu.bends_apart(&fv);
                if gt(
                    difference,
                    CURVATURE_TOL * largest.max(1.0 / size.max(1e-9)),
                ) {
                    return refuse(NetworkSurfaceRefusal::CornerBends {
                        u: track(us, i)?.id,
                        v: track(vs, j)?.id,
                        at: cross_at(x, i, j)?.at.to_array(),
                        difference,
                    });
                }
            }
        }
    }

    // Cross-boundary conditions: for each conditioned end, the frame along it, the natural
    // derivatives, and the corrections that make them agree with the crossing curves.
    let ends = end_conditions(
        us,
        &up,
        vbar,
        vs,
        &vp,
        ubar,
        end_order,
        size,
        plain_u.as_ref(),
    )?;
    let ends_v = if end_order_v == [0, 0] {
        vec![None, None]
    } else {
        end_conditions(
            vs,
            &vp,
            ubar,
            us,
            &up,
            vbar,
            end_order_v,
            size,
            plain_v.as_ref(),
        )?
    };

    // The v-direction fields at each u-curve's crossing: the end derivatives of its fit.
    let mut cross_ders_v: Vec<[[Vec3; 2]; 2]> = vec![[[Vec3::ZERO; 2]; 2]; nu];
    for cond in ends_v.iter().flatten() {
        for (i, cd) in cross_ders_v.iter_mut().enumerate() {
            let (d1, d2) = cond.derivatives(vs, &vp, plain_v.as_ref(), param(vbar, i)?)?;
            if let Some(slot) = cd.get_mut(cond.end) {
                *slot = [d1, d2];
            }
        }
    }
    // The fitting tolerance of each field (first cross derivative): 1e-4 of its size; and per
    // conditioned end of each family, for the fold check.
    let mut field_tols: Vec<f64> = Vec::new();
    let (mut tol_u, mut tol_v) = ([0.0f64; 2], [0.0f64; 2]);
    // How each curve leans out of the faces of the conditioned curves it crosses, at its ends.
    let (u_ids, v_ids): (Vec<CurveId>, Vec<CurveId>) = (
        us.iter().map(|t| t.id).collect(),
        vs.iter().map(|t| t.id).collect(),
    );
    let leans = |ends: &[Option<EndCondition>], ids: &[CurveId], k: usize| {
        [0, 1].map(|e| {
            let c = ends.get(e)?.as_ref()?;
            let &(slope, degrees) = c.lean.get(k)?;
            Some(Lean {
                boundary: *ids.get(c.curve)?,
                slope,
                degrees,
                strength: c.strength,
            })
        })
    };

    // Fit the u-direction: the u-curves, then each condition's first and second derivatives.
    // The fields take no derivative at their ends: at a corner the surface's twist is not theirs.
    let mut base_u: Vec<f64> = vec![0.0, 1.0];
    base_u.extend(ubar.iter().copied());
    if let Some(au) = &across_u {
        base_u.extend(au.knots());
    }
    if let Some(au) = &plain_u {
        base_u.extend(au.knots());
    }
    let u_joints = joint_breaks(us, &up, tol.cross);
    base_u.extend(u_joints.iter().flatten());
    let knots_u = across_u.as_ref().map_or_else(Vec::new, Across::knots);
    let base_u = sorted_breaks(base_u, &knots_u);
    let (u_space, u_ctrl) = {
        let us_cell = std::cell::RefCell::new(&mut us);
        let up_ref = &up;
        let mut targets: Vec<Target> = Vec::new();
        for i in 0..nu {
            let (cid, joint) = {
                let tracks = borrowed(&us_cell)?;
                let t = tracks.get(i).ok_or_else(|| internal("a curve index"))?;
                (t.id, t.joint)
            };
            let cell = &us_cell;
            let cd = cross_ders_v.get(i).copied().unwrap_or([[Vec3::ZERO; 2]; 2]);
            // the v-direction fields where a conditioned v-curve ends this curve
            let ders = [0, 1].map(|e| {
                let n = end_order_v.get(e).copied().unwrap_or(0);
                cd.get(e)
                    .map(|d| d.iter().take(n).copied().collect())
                    .unwrap_or_default()
            });
            targets.push(Target {
                what: Fitted::Curve(cid),
                value: Box::new(move |t| {
                    let mut tracks = borrowed(cell)?;
                    let place = up_ref.get(i).ok_or_else(|| internal("a placement index"))?;
                    place.point(track(&mut tracks, i)?, t)
                }),
                ders,
                tol: tol.fit,
                joint,
                joints: u_joints.get(i).cloned().unwrap_or_default(),
                lean: leans(&ends_v, &v_ids, i),
            });
        }
        for cond in ends.iter().flatten() {
            let cid = borrowed(&us_cell)?
                .get(cond.curve)
                .map(|t| t.id)
                .ok_or_else(|| internal("a curve index"))?;
            let scale = cond.scale(&mut borrowed(&us_cell)?, up_ref, plain_u.as_ref())?;
            for order in 1..=cond.order {
                let cell = &us_cell;
                let au = plain_u.as_ref();
                let tolerance = scale.get(order - 1).copied().unwrap_or(1e-9) * 1e-4;
                if order == 1 {
                    field_tols.push(tolerance);
                    if let Some(slot) = tol_u.get_mut(cond.end) {
                        *slot = tolerance;
                    }
                }
                targets.push(Target {
                    what: Fitted::CrossTangent(cid),
                    value: Box::new(move |t| {
                        let mut tracks = borrowed(cell)?;
                        let (d1, d2) = cond.derivatives(&mut tracks, up_ref, au, t)?;
                        Ok(if order == 1 { d1 } else { d2 })
                    }),
                    ders: [Vec::new(), Vec::new()],
                    tol: tolerance,
                    joint: None,
                    joints: u_joints.get(cond.curve).cloned().unwrap_or_default(),
                    lean: [None, None],
                });
            }
        }
        fit_direction(kernel, &base_u, end_order_v, &mut targets, periodic_u)?
    };
    // Which fitted function is which: the u-curves, then per conditioned end its derivatives.
    let mut der_index: [[Option<usize>; 2]; 2] = [[None; 2]; 2];
    let mut next = nu;
    for cond in ends.iter().flatten() {
        for order in 1..=cond.order {
            if let Some(slot) = der_index
                .get_mut(cond.end)
                .and_then(|e| e.get_mut(order - 1))
            {
                *slot = Some(next);
            }
            next += 1;
        }
    }
    // The derivative data at each crossing of a conditioned boundary, exactly as the fitted
    // functions take them there.
    let mut cross_ders: Vec<[[Vec3; 2]; 2]> = vec![[[Vec3::ZERO; 2]; 2]; nv];
    for cond in ends.iter().flatten() {
        for (j, cd) in cross_ders.iter_mut().enumerate() {
            let (d1, d2) = cond.derivatives(us, &up, plain_u.as_ref(), param(ubar, j)?)?;
            if let Some(slot) = cd.get_mut(cond.end) {
                *slot = [d1, d2];
            }
        }
    }
    // The u-conditions whose strength is above 1, for the fold check on the built surface.
    let mut folds: Vec<FoldCheck> = Vec::new();
    for cond in ends.iter().flatten().filter(|c| c.strength > 1.0) {
        folds.push(FoldCheck {
            curve: track(us, cond.curve)?.id,
            strength: cond.strength,
            along_u: true,
            end: cond.end,
            tol: tol_u.get(cond.end).copied().unwrap_or(0.0),
        });
    }
    let nu_ctrl = u_space.count();
    let v_op_space = across_v.space().clone();
    let Some(across_u) = across_u else {
        // Curves in one direction only: the skinned surface.
        let mut pu = skinned(&across_v, &u_ctrl, &der_index, &Coarse::default(), nu_ctrl)?;
        // Where every curve ends at one point the patch has three sides, and the side there
        // is that point: stored once, in every row. Each curve is fitted from its own end,
        // and two curves that end in one point, computed apart, end a rounding apart (one
        // sketch point read through two sketch planes: 9e-13 on a body 7000 long,
        // solidcraft#24714). Left so, the net has a fourth side of that length whose
        // direction is the rounding's: the surface turns through an angle along it, its
        // normal there is not the patch's, and no offset of the face is regular, while the
        // face over it has one vertex there. The curves' ends are within the crossing
        // tolerance of the point, as `build` found them to meet; what the surface leaves
        // each curve by is for the caller's bound of the curve from the surface, as the fit's is.
        collapse_sides(&mut pu, meet);
        return Ok(Made {
            su: u_space,
            sv: v_op_space,
            net: pu,
            checks: folds,
            loft: Some(turns::Loft {
                across_v,
                u_ctrl,
                der_index,
                meet: *meet,
            }),
        });
    };

    // Fit the v-direction: the v-curves, with the conditioned ends' derivatives.
    let mut base_v: Vec<f64> = vec![0.0, 1.0];
    base_v.extend(vbar.iter().copied());
    base_v.extend(across_v.knots());
    if let Some(av) = &plain_v {
        base_v.extend(av.knots());
    }
    let v_joints = joint_breaks(vs, &vp, tol.cross);
    base_v.extend(v_joints.iter().flatten());
    let base_v = sorted_breaks(base_v, &across_v.knots());
    let (v_space, v_ctrl) = {
        let vs_cell = std::cell::RefCell::new(&mut vs);
        let vp_ref = &vp;
        let mut targets: Vec<Target> = Vec::new();
        for (j, cd) in cross_ders.iter().enumerate() {
            let (cid, joint) = {
                let tracks = borrowed(&vs_cell)?;
                let t = tracks.get(j).ok_or_else(|| internal("a curve index"))?;
                (t.id, t.joint)
            };
            let cell = &vs_cell;
            let take = |e: usize| -> Vec<Vec3> {
                let n = end_order.get(e).copied().unwrap_or(0);
                cd.get(e)
                    .map(|d| d.iter().take(n).copied().collect())
                    .unwrap_or_default()
            };
            let ders = [take(0), take(1)];
            targets.push(Target {
                what: Fitted::Curve(cid),
                value: Box::new(move |t| {
                    let mut tracks = borrowed(cell)?;
                    let place = vp_ref.get(j).ok_or_else(|| internal("a placement index"))?;
                    place.point(track(&mut tracks, j)?, t)
                }),
                ders,
                tol: tol.fit,
                joint,
                joints: v_joints.get(j).cloned().unwrap_or_default(),
                lean: leans(&ends, &u_ids, j),
            });
        }
        for cond in ends_v.iter().flatten() {
            let cid = borrowed(&vs_cell)?
                .get(cond.curve)
                .map(|t| t.id)
                .ok_or_else(|| internal("a curve index"))?;
            let scale = cond.scale(&mut borrowed(&vs_cell)?, vp_ref, plain_v.as_ref())?;
            for order in 1..=cond.order {
                let cell = &vs_cell;
                let av = plain_v.as_ref();
                let tolerance = scale.get(order - 1).copied().unwrap_or(1e-9) * 1e-4;
                if order == 1 {
                    field_tols.push(tolerance);
                    if let Some(slot) = tol_v.get_mut(cond.end) {
                        *slot = tolerance;
                    }
                }
                targets.push(Target {
                    what: Fitted::CrossTangent(cid),
                    value: Box::new(move |t| {
                        let mut tracks = borrowed(cell)?;
                        let (d1, d2) = cond.derivatives(&mut tracks, vp_ref, av, t)?;
                        Ok(if order == 1 { d1 } else { d2 })
                    }),
                    ders: [Vec::new(), Vec::new()],
                    tol: tolerance,
                    joint: None,
                    joints: v_joints.get(cond.curve).cloned().unwrap_or_default(),
                    lean: [None, None],
                });
            }
        }
        fit_direction(kernel, &base_v, end_order, &mut targets, periodic_v)?
    };
    // Which fitted function is which: the v-curves, then per conditioned end its derivatives.
    let mut der_index_v: [[Option<usize>; 2]; 2] = [[None; 2]; 2];
    let mut next = nv;
    for cond in ends_v.iter().flatten() {
        for order in 1..=cond.order {
            if let Some(slot) = der_index_v
                .get_mut(cond.end)
                .and_then(|e| e.get_mut(order - 1))
            {
                *slot = Some(next);
            }
            next += 1;
        }
    }
    for cond in ends_v.iter().flatten().filter(|c| c.strength > 1.0) {
        folds.push(FoldCheck {
            curve: track(vs, cond.curve)?.id,
            strength: cond.strength,
            along_u: false,
            end: cond.end,
            tol: tol_v.get(cond.end).copied().unwrap_or(0.0),
        });
    }
    // The twist at each corner where conditioned curves of both directions meet
    // (`twist[eu][ev]`, #23840): the mean of the two fitted fields' derivatives there, exact from
    // their splines. The weights add to 1 ([`Weighted`]), so the twist cancels from the surface
    // and any value gives the same surface up to the fit. The mean is chosen because it makes
    // each residual's slope at the corner half the faces' disagreement, not all of it on one
    // side: that halves the misfit the corner cell holds and so doubles the cell
    // ([`fit_weighted`]).
    // With G2 (#40199) the corner has a mixed derivative `∂_u^m ∂_v^n S` for every order `m` of
    // the v-curve's condition and `n` of the u-curve's: the `m`-th derivative of the u-field of
    // order `n` and the `n`-th of the v-field of order `m`. Each is the mean of the two likewise,
    // `twist[eu][ev][m - 1][n - 1]`.
    let mut twist = [[[[Vec3::ZERO; 2]; 2]; 2]; 2];
    if both {
        for cu in ends.iter().flatten() {
            for cv in ends_v.iter().flatten() {
                for m in 1..=cv.order {
                    for n in 1..=cu.order {
                        let fu = field_of(&der_index, &u_ctrl, cu.end, n)
                            .ok_or_else(|| internal("a u-field"))?;
                        let fv = field_of(&der_index_v, &v_ctrl, cv.end, m)
                            .ok_or_else(|| internal("a v-field"))?;
                        let du = u_space.eval(fu, cv.end as f64, m)?;
                        let dv = v_space.eval(fv, cu.end as f64, n)?;
                        if let Some(slot) = twist
                            .get_mut(cu.end)
                            .and_then(|r| r.get_mut(cv.end))
                            .and_then(|r| r.get_mut(m - 1))
                            .and_then(|r| r.get_mut(n - 1))
                        {
                            *slot = (du + dv) * 0.5;
                        }
                    }
                }
            }
        }
    }
    let twist_at = |eu: usize, ev: usize, m: usize, n: usize| {
        twist
            .get(eu)
            .and_then(|r| r.get(ev))
            .and_then(|r| r.get(m.wrapping_sub(1)))
            .and_then(|r| r.get(n.wrapping_sub(1)))
            .copied()
            .unwrap_or(Vec3::ZERO)
    };
    // With conditions both ways, each u-field's coarse part: its values at the crossings and the
    // corners' twists (Π_u of those data), in the u-direction's space.
    let mut coarse_u: Coarse = Coarse::default();
    if both {
        for cond in ends.iter().flatten() {
            for n in 1..=cond.order {
                let c = across_u.fit(|d| match d {
                    Datum::Curve(j) => cross_ders
                        .get(j)
                        .and_then(|cd| cd.get(cond.end))
                        .and_then(|e| e.get(n - 1))
                        .copied()
                        .ok_or_else(|| internal("a crossing")),
                    Datum::Der { end, order } => Ok(twist_at(cond.end, end, order, n)),
                    Datum::Zero => Ok(Vec3::ZERO),
                })?;
                if let Some(slot) = coarse_u.get_mut(cond.end).and_then(|e| e.get_mut(n - 1)) {
                    *slot = Some(embed(across_u.space(), &c, &u_space)?);
                }
            }
        }
    }
    let pu = skinned(&across_v, &u_ctrl, &der_index, &coarse_u, nu_ctrl)?;
    // Each v-field's coarse part across v (Π_v of its values at the u-curves and the corners'
    // twists): P_uv's data along that end, and with conditions both ways the field P_v carries
    // (in the v-direction's space).
    let mut cols_v: Coarse = Coarse::default();
    let mut coarse_v: Coarse = Coarse::default();
    for cond in ends_v.iter().flatten() {
        for m in 1..=cond.order {
            let col = across_v.fit(|d| match d {
                Datum::Curve(i) => Ok(cross_ders_v
                    .get(i)
                    .and_then(|cd| cd.get(cond.end))
                    .and_then(|e| e.get(m - 1))
                    .copied()
                    .unwrap_or(Vec3::ZERO)),
                Datum::Der { end, order } => Ok(twist_at(end, cond.end, m, order)),
                Datum::Zero => Ok(Vec3::ZERO),
            })?;
            if both {
                if let Some(slot) = coarse_v.get_mut(cond.end).and_then(|e| e.get_mut(m - 1)) {
                    *slot = Some(embed(&v_op_space, &col, &v_space)?);
                }
            }
            if let Some(slot) = cols_v.get_mut(cond.end).and_then(|e| e.get_mut(m - 1)) {
                *slot = Some(col);
            }
        }
    }
    let nv_ctrl = v_space.count();
    // P_v: across u, row by row of the v-direction control points.
    let mut pv_rows: Vec<Vec<Vec3>> = Vec::new();
    for b in 0..nv_ctrl {
        pv_rows.push(across_u.fit(|d| {
            match d {
                Datum::Curve(j) => v_ctrl
                    .get(j)
                    .and_then(|c| c.get(b))
                    .copied()
                    .ok_or_else(|| internal("a v-curve")),
                Datum::Der { end, order } => {
                    if let Some(c) = part_of(&coarse_v, end, order) {
                        return Ok(c.get(b).copied().unwrap_or(Vec3::ZERO));
                    }
                    Ok(field_of(&der_index_v, &v_ctrl, end, order)
                        .and_then(|c| c.get(b))
                        .copied()
                        .unwrap_or(Vec3::ZERO))
                }
                Datum::Zero => Ok(Vec3::ZERO),
            }
        })?);
    }
    // P_uv: the crossing points (and cross derivatives) across v, then across u.
    let mut cols: Vec<Vec<Vec3>> = Vec::new();
    for (j, cd) in cross_ders.iter().enumerate() {
        cols.push(across_v.fit(|d| {
            match d {
                Datum::Curve(i) => cross_at(x, i, j).map(|c| c.at),
                Datum::Der { end, order } => Ok(cd
                    .get(end)
                    .and_then(|e| e.get(order.wrapping_sub(1)))
                    .copied()
                    .unwrap_or(Vec3::ZERO)),
                Datum::Zero => Ok(Vec3::ZERO),
            }
        })?);
    }
    let nvop = v_op_space.count();
    let mut puv_rows: Vec<Vec<Vec3>> = Vec::new();
    for b in 0..nvop {
        puv_rows.push(across_u.fit(|d| {
            match d {
                Datum::Curve(j) => cols
                    .get(j)
                    .and_then(|c| c.get(b))
                    .copied()
                    .ok_or_else(|| internal("a crossing")),
                Datum::Der { end, order } => Ok(part_of(&cols_v, end, order)
                    .and_then(|c| c.get(b))
                    .copied()
                    .unwrap_or(Vec3::ZERO)),
                Datum::Zero => Ok(Vec3::ZERO),
            }
        })?);
    }
    // Into the common space KU × KV and summed.
    let u_op_space = across_u.space().clone();
    let pu_full: Vec<Vec<Vec3>> = pu
        .iter()
        .map(|col| embed(&v_op_space, col, &v_space))
        .collect::<Result<_>>()?;
    let pv_cols = transpose(
        &pv_rows
            .iter()
            .map(|row| embed(&u_op_space, row, &u_space))
            .collect::<Result<Vec<_>>>()?,
    );
    let puv_rows_u: Vec<Vec<Vec3>> = puv_rows
        .iter()
        .map(|row| embed(&u_op_space, row, &u_space))
        .collect::<Result<_>>()?;
    let puv_cols: Vec<Vec<Vec3>> = transpose(&puv_rows_u)
        .iter()
        .map(|col| embed(&v_op_space, col, &v_space))
        .collect::<Result<_>>()?;
    let mut net = Vec::new();
    for a in 0..nu_ctrl {
        let col: Vec<Vec3> = (0..nv_ctrl)
            .map(|b| {
                let get = |m: &Vec<Vec<Vec3>>| {
                    m.get(a)
                        .and_then(|c| c.get(b))
                        .copied()
                        .unwrap_or(Vec3::ZERO)
                };
                get(&pu_full) + get(&pv_cols) - get(&puv_cols)
            })
            .collect();
        net.push(col);
    }
    // A side where every u-curve ends at one point is that point, as in a loft above.
    collapse_sides(&mut net, meet);
    if !both {
        return Ok(Made {
            su: u_space,
            sv: v_space,
            net,
            checks: folds,
            loft: None,
        });
    }

    // Conditions both ways (#23840): `net` is the coarse Boolean sum C. Each field's residual
    // over its coarse part is added with Gregory's weight ([`Weighted`]).
    let flag = |order: [usize; 2]| [order[0] >= 1, order[1] >= 1];
    let mut terms: Vec<Weighted> = Vec::new();
    let mut rho_u: Coarse = Coarse::default();
    let mut rho_v: Coarse = Coarse::default();
    for (along_u, conds) in [(true, &ends), (false, &ends_v)] {
        let (index, ctrl, coarse, own_space, across, across_space) = if along_u {
            (
                &der_index,
                &u_ctrl,
                &coarse_u,
                &u_space,
                &across_v,
                &v_op_space,
            )
        } else {
            (
                &der_index_v,
                &v_ctrl,
                &coarse_v,
                &v_space,
                &across_u,
                &u_op_space,
            )
        };
        let (family, crossing) = if along_u {
            (flag(end_order), flag(end_order_v))
        } else {
            (flag(end_order_v), flag(end_order))
        };
        for cond in conds.iter().flatten() {
            for order in 1..=cond.order {
                let field = field_of(index, ctrl, cond.end, order)
                    .ok_or_else(|| internal("a cross-boundary field"))?;
                let part = part_of(coarse, cond.end, order)
                    .ok_or_else(|| internal("a coarse cross-boundary field"))?;
                let rho: Vec<Vec3> = field.iter().zip(part).map(|(f, c)| *f - *c).collect();
                let datum = Datum::Der {
                    end: cond.end,
                    order,
                };
                let beta = across.fit(|d| Ok(if d == datum { 1.0 } else { 0.0 }))?;
                terms.push(Weighted {
                    along_u,
                    beta_space: across_space.clone(),
                    beta,
                    rho_space: own_space.clone(),
                    rho: rho.clone(),
                    family,
                    crossing,
                });
                let residuals = if along_u { &mut rho_u } else { &mut rho_v };
                if let Some(slot) = residuals
                    .get_mut(cond.end)
                    .and_then(|e| e.get_mut(order - 1))
                {
                    *slot = Some(rho);
                }
            }
        }
    }
    // The corners, each with the size of its smallest cell: along each edge the fit's cross
    // derivative is off by at most CORNER_PEAK |ρ'| ε ([`fit_weighted`]), with ρ' the other
    // field's residual slope at the corner, kept within the fields' tolerance. A G2 side's
    // second cross derivative is off by the same multiple of its own residual's slope; only its
    // part along the faces' normal bends the surface, and is kept within BEND_FIT.
    let tol_der = field_tols.iter().copied().fold(f64::INFINITY, f64::min);
    let mut corners: Vec<Corner> = Vec::new();
    for cu in ends.iter().flatten() {
        for cv in ends_v.iter().flatten() {
            let at = [cv.end as f64, cu.end as f64];
            let slope = |rho: &Coarse, end: usize, order: usize, space: &Space, x: f64| {
                part_of(rho, end, order).map_or(Ok(Vec3::ZERO), |r| space.eval(r, x, 1))
            };
            let steep = slope(&rho_u, cu.end, 1, &u_space, at[0])?
                .length()
                .max(slope(&rho_v, cv.end, 1, &v_space, at[1])?.length());
            let mut cell = if gt(steep, 0.0) {
                tol_der / (CORNER_PEAK * steep)
            } else {
                f64::INFINITY
            };
            if cu.order >= 2 || cv.order >= 2 {
                // the corner's own derivatives, as the u-curve's and the v-curve's fits take them
                let [sv, svv] = ders_at(&cross_ders, cv.curve, cu.end);
                let [su, suu] = ders_at(&cross_ders_v, cu.curve, cv.end);
                if let Some(n) = unit(su.cross(sv)) {
                    for (order, along, across, second, rho) in [
                        (
                            cu.order,
                            su,
                            sv,
                            svv,
                            slope(&rho_u, cu.end, 2, &u_space, at[0])?,
                        ),
                        (
                            cv.order,
                            sv,
                            su,
                            suu,
                            slope(&rho_v, cv.end, 2, &v_space, at[1])?,
                        ),
                    ] {
                        let steep = rho.dot(n).abs();
                        if order >= 2 && gt(steep, 0.0) {
                            let tol = bend_tolerance(along, across, second, n, size);
                            cell = cell.min(tol / (CORNER_PEAK * steep));
                        }
                    }
                }
            }
            corners.push(Corner {
                u: track(us, cu.curve)?.id,
                v: track(vs, cv.curve)?.id,
                at,
                cell,
            });
        }
    }
    let base = Base {
        net: &net,
        su: &u_space,
        sv: &v_space,
        orders: [end_order_v, end_order],
        size,
    };
    let (fu, fv, weighted) = fit_weighted(&terms, &corners, &base, tol.fit, tol_der)?;
    let mut net = embed_net(&net, &u_space, &v_space, &fu, &fv)?;
    for (col, add) in net.iter_mut().zip(&weighted) {
        for (p, w) in col.iter_mut().zip(add) {
            *p += *w;
        }
    }
    collapse_sides(&mut net, meet);
    Ok(Made {
        su: fu,
        sv: fv,
        net,
        checks: folds,
        loft: None,
    })
}

/// The point the curves' `ends` (at one end of each) meet at, within `tol` of the first one:
/// the side there of a three-sided patch ([`Network::meet`]); none if one ends apart.
fn common_end(ends: &[Vec3], tol: f64) -> Step<Option<Vec3>> {
    let Some(&first) = ends.first() else {
        return Ok(None);
    };
    let mut all_meet = true;
    for p in ends {
        all_meet &= point_distance(*p, first)?.value <= tol;
    }
    Ok(all_meet.then_some(first))
}

/// The first and last columns of `net` (along u) each made the one point `meet` gives for
/// that end, where it gives one ([`Network::meet`]).
fn collapse_sides(net: &mut [Vec<Vec3>], meet: &[Option<Vec3>; 2]) {
    for (end, point) in meet.iter().enumerate() {
        let column = if end == 0 {
            net.first_mut()
        } else {
            net.last_mut()
        };
        if let (Some(point), Some(column)) = (point, column) {
            for c in column.iter_mut() {
                *c = *point;
            }
        }
    }
}

/// Per conditioned end of a direction and derivative order (1, 2), the control points of a part
/// of that end's cross-boundary field: its coarse part, or its residual.
type Coarse = [[Option<Vec<Vec3>>; 2]; 2];

/// The part of the field of order `order` (from 1) at `end`, where there is one.
fn part_of(parts: &Coarse, end: usize, order: usize) -> Option<&Vec<Vec3>> {
    parts
        .get(end)
        .and_then(|e| e.get(order.wrapping_sub(1)))
        .and_then(Option::as_ref)
}

/// The fitted field of order `order` (from 1) at `end` in the direction's fits `ctrl`, where
/// there is one.
fn field_of<'c>(
    index: &[[Option<usize>; 2]; 2],
    ctrl: &'c [Vec<Vec3>],
    end: usize,
    order: usize,
) -> Option<&'c Vec<Vec3>> {
    index
        .get(end)
        .and_then(|e| e.get(order.wrapping_sub(1)))
        .copied()
        .flatten()
        .and_then(|k| ctrl.get(k))
}

/// The first two cross derivatives at `end` along curve `k`, 0 where there are none.
fn ders_at(cross: &[[[Vec3; 2]; 2]], k: usize, end: usize) -> [Vec3; 2] {
    cross
        .get(k)
        .and_then(|c| c.get(end))
        .copied()
        .unwrap_or([Vec3::ZERO; 2])
}

/// `P_u`: across v, column by column of the `count` u-direction control points. A field's data
/// is its coarse part where it has one (conditions both ways, #23840), else its fit.
fn skinned(
    across_v: &Across,
    u_ctrl: &[Vec<Vec3>],
    der_index: &[[Option<usize>; 2]; 2],
    coarse_u: &Coarse,
    count: usize,
) -> Step<Vec<Vec<Vec3>>> {
    let u_fn = |d: Datum, a: usize| -> Step<Vec3> {
        if let Datum::Der { end, order } = d {
            if let Some(c) = part_of(coarse_u, end, order) {
                return Ok(c.get(a).copied().unwrap_or(Vec3::ZERO));
            }
        }
        let k = match d {
            Datum::Curve(i) => Some(i),
            Datum::Der { end, order } => der_index
                .get(end)
                .and_then(|e| e.get(order.wrapping_sub(1)))
                .copied()
                .flatten(),
            Datum::Zero => None,
        };
        Ok(k.and_then(|k| u_ctrl.get(k))
            .and_then(|c| c.get(a))
            .copied()
            .unwrap_or(Vec3::ZERO))
    };
    (0..count).map(|a| across_v.fit(|d| u_fn(d, a))).collect()
}

/// The conditioned ends of the curves `ts` (placed by `tp`, at `own` across them), crossed by
/// the curves `os` (placed by `op`, at `along` on each curve of `ts`): at each, the face's frame,
/// the crossing curves' derivatives checked against it, and the corrections that make the
/// natural derivatives agree with them, interpolated by `plain` (values at `along` only).
#[allow(clippy::too_many_arguments)]
fn end_conditions(
    ts: &mut [Track],
    tp: &[Placement],
    own: &[f64],
    os: &mut [Track],
    op: &[Placement],
    along: &[f64],
    order: [usize; 2],
    size: f64,
    plain: Option<&Across>,
) -> Step<Vec<Option<EndCondition>>> {
    // Cross-boundary conditions: for each conditioned end, the frame along it, the natural
    // derivatives, and the corrections that make them agree with the v-curves at the crossings.
    let (nu, nv) = (ts.len(), os.len());
    let mut ends: Vec<Option<EndCondition>> = vec![None, None];
    for (end, &order) in order.iter().enumerate() {
        if order == 0 {
            continue;
        }
        let i = if end == 0 { 0 } else { nu - 1 };
        let mut cond = EndCondition {
            end,
            curve: i,
            order,
            strength: track(ts, i)?.strength(),
            neighbour: None,
            at: Vec::new(),
            corr: [None, None, None, None],
            lean: Vec::new(),
        };
        if nu >= 2 {
            let k = if end == 0 { 1 } else { nu - 2 };
            cond.neighbour = Some((k, (param(own, k)? - param(own, i)?).abs()));
        }
        let ul = track(ts, i)?.id;
        let continuity = track(ts, i)?.continuity();
        // The v-curves where they meet this boundary: their derivatives, checked against the face.
        let mut values: Vec<[f64; 4]> = Vec::new();
        for j in 0..nv {
            let xj = param(along, j)?;
            let frame = end_frame(ts, tp, i, xj)?;
            let vt = track(os, j)?;
            let vl = vt.id;
            let place = op.get(j).ok_or_else(|| internal("a placement index"))?;
            let (d1, d2) = place.ders(vt, param(own, i)?)?;
            let len = d1.length();
            if !gt(len, 0.0) {
                return refuse(NetworkSurfaceRefusal::NoDirection { v: vl, u: ul });
            }
            let lean = d1.dot(frame.n).abs();
            let degrees = det::asin((lean / len).clamp(0.0, 1.0)).to_degrees();
            if lean > det::sin(TANGENT_TOL) * len {
                return refuse(NetworkSurfaceRefusal::LeavesFace {
                    v: vl,
                    u: ul,
                    continuity,
                    degrees,
                });
            }
            let a = d1.dot(frame.b);
            let outward = if end == 0 { a } else { -a };
            if outward <= det::sin(TANGENT_TOL) * len {
                return refuse(NetworkSurfaceRefusal::TurnsBack { v: vl, u: ul });
            }
            let c = d1.dot(frame.t);
            let (mut kb, mut kt) = (0.0, 0.0);
            if order >= 2 {
                let tproj = frame.b * a + frame.t * c;
                let want = frame.second(a, c) / tproj.length_squared();
                // the curve read on its strength-1 placement (the same at strength 1)
                let (e1, e2) = place.ders_at_one(vt, param(own, i)?)?;
                let got = e2.dot(frame.n) / e1.length_squared();
                let scale = want.abs().max(1.0 / size.max(1e-9));
                if (got - want).abs() > CURVATURE_TOL * scale {
                    return refuse(NetworkSurfaceRefusal::CurvatureOff {
                        v: vl,
                        u: ul,
                        got,
                        want,
                    });
                }
                kb = d2.dot(frame.b);
                kt = d2.dot(frame.t);
            }
            values.push([a, c, kb, kt]);
            cond.lean.push((lean, degrees));
        }
        cond.at = values;
        if let Some(slot) = ends.get_mut(end) {
            *slot = Some(cond);
        }
    }
    // Corrections: Π_u through (crossing value − natural value), so each function hits the
    // v-curves' own derivatives at the crossings.
    if let Some(au) = plain {
        for slot in &mut ends {
            let Some(mut cond) = slot.take() else {
                continue;
            };
            let mut diffs: [Vec<f64>; 4] = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
            for (&xj, at) in along.iter().zip(&cond.at) {
                let frame = end_frame(ts, tp, cond.curve, xj)?;
                let natural = cond.natural(ts, tp, &frame, xj)?;
                for ((d, a), n) in diffs.iter_mut().zip(at).zip(natural) {
                    d.push(a - n);
                }
            }
            for (k, d) in diffs.iter().enumerate() {
                let ctrl = au.fit(|datum| match datum {
                    Datum::Curve(j) => d.get(j).copied().ok_or_else(|| internal("a crossing")),
                    _ => Ok(0.0),
                })?;
                if let Some(c) = cond.corr.get_mut(k) {
                    *c = Some(ctrl);
                }
            }
            *slot = Some(cond);
        }
    }
    Ok(ends)
}

/// A cross-boundary field's residual with a Gregory-type weight, where conditioned curves of
/// both directions meet (#23840; J. A. Gregory, "Smooth interpolation without twist
/// constraints", 1974; R. E. Barnhill and J. A. Gregory, 1975):
/// `W(s, t) = β(t) ρ(s) a(s)² / (a(s)² + b(t)²)`, with `s` the network parameter along the
/// field's curve and `t` across it.
///
/// `ρ` is the field less its coarse part (zero at every crossing), `β` the across operator's
/// basis for the field's derivative (zero at every curve across, slope 1 at the field's own).
/// Conditions sit only on the first and last curve of a direction, at network parameter 0 and 1
/// ([`network_params`] puts them there). `a` is the product of the distances to the conditioned
/// curves that cross the field's curve: `s`, `1 − s` or `s (1 − s)`. `b` is the same product
/// over the conditioned curves of the field's own family, in `t`: `t`, `1 − t` or `t (1 − t)`.
/// So with `A(u)` the product over the conditioned v-curves and `B(v)` the one over the
/// conditioned u-curves, every u-field has the weight `w_u = A² / (A² + B²)` and every v-field
/// `w_v = B² / (A² + B²)`. They add to 1 for any number of conditioned sides, so the twists of
/// the coarse parts cancel from the surface: the coarse sum gains `X β(u) β(v)` at a corner and
/// the two terms there lose `X β(u) β(v) (w_u + w_v)`. Each weight is 1 along its field's curve
/// (`b` = 0) and 0 along a conditioned crossing curve (`a` = 0): the surface takes each field
/// there and adds nothing to the other's.
///
/// Why squares. Along a u-curve at `v = 0`, the v-field's term `β(u) ρ_v(v) w_v` adds nothing
/// to the value or the cross derivative (`ρ_v(0) = 0`, `w_v = 0`). Its second cross derivative
/// is `β(u) (ρ_v'' w_v + 2 ρ_v' ∂_v w_v + ρ_v ∂_vv w_v)`, at `v = 0` just `2 β(u) D ∂_v w_v`
/// with `D = ρ_v'(0) = T_v'(0) − X` (with the mean twist, half the faces' twist
/// disagreement). With the weight `B / (A + B)`, `∂_v w_v = 1 / A` there: the surface bends off
/// the face just inside the edge by `2 D β(u) / u` (one conditioned v-curve, at `u = 0`), all
/// along the edge, whatever the faces' bend radius. With squares, `∂_v w_v = 2 B B' A² /
/// (A² + B²)²` is 0 at `B = 0`, and so is the second cross derivative. The first term left is
/// in the third, `3 ρ_v' ∂_vv w_v = 6 β D / A²` (`∂_vv w_v = 2 / A²` at `B = 0`), which tilts
/// the cross derivative a distance `δ` inside the edge by `3 β D δ² / u²`.
struct Weighted {
    /// The field's curve runs along u (a u-curve); else along v.
    along_u: bool,
    beta_space: Space,
    beta: Vec<f64>,
    rho_space: Space,
    rho: Vec<Vec3>,
    /// Which ends of the across parameter carry a conditioned curve of the field's own family
    /// (its own curve's end is one of them).
    family: [bool; 2],
    /// Which ends of the field's own parameter carry a conditioned crossing curve.
    crossing: [bool; 2],
}

/// The product of the distances from `x` to the ends of `[0, 1]` flagged in `ends`, and its
/// derivative. An empty product is 1.
fn distance_product(ends: [bool; 2], x: f64) -> [f64; 2] {
    match ends {
        [true, true] => [x * (1.0 - x), 1.0 - 2.0 * x],
        [true, false] => [x, 1.0],
        [false, true] => [1.0 - x, -1.0],
        [false, false] => [1.0, 0.0],
    }
}

/// A squared distance product `d²`, its derivative `2 d d'` and its second, `2 (d'² + d d'')`:
/// `d''` is −2 with both ends flagged ([`distance_product`]) and 0 otherwise.
fn squared(ends: [bool; 2], x: f64) -> [f64; 3] {
    let [d, dd] = distance_product(ends, x);
    let ddd = if ends == [true, true] { -2.0 } else { 0.0 };
    [d * d, 2.0 * d * dd, 2.0 * (dd * dd + d * ddd)]
}

/// A weighted term at one parameter along its field: `ρ` and `a²`, each with its first two
/// derivatives.
#[derive(Clone, Copy)]
struct AlongField {
    rho: [Vec3; 3],
    a: [f64; 3],
}

/// A weighted term at one parameter across its field: `β` and `b²`, each with its first two
/// derivatives.
#[derive(Clone, Copy)]
struct AcrossField {
    beta: [f64; 3],
    b: [f64; 3],
}

/// The `(m, n)`-th partial derivative (each order 0 to 2) of the weight `a / (a + b)`, `a` a
/// function of `s` and `b` of `t` given with their first two derivatives, `a + b > 0`. The
/// derivatives of `g(a + b)` with `g(x) = 1 / x` are `Σ B_mi(a) B_nj(b) g^(i + j)`, `B` the Bell
/// polynomials (Faà di Bruno's formula each way: `B_11 = x'`, `B_21 = x''`, `B_22 = x'²`) and
/// `g^(k) = (−1)^k k! / x^(k + 1)`; the product with `a` is Leibniz's.
fn weight_partial(a: &[f64; 3], b: &[f64; 3], m: usize, n: usize) -> f64 {
    let bell = |x: &[f64; 3], order: usize| match order {
        0 => [1.0, 0.0, 0.0],
        1 => [0.0, x[1], 0.0],
        _ => [0.0, x[2], x[1] * x[1]],
    };
    let inverse = 1.0 / (a[0] + b[0]);
    let reciprocal = |m: usize| {
        let mut sum = 0.0;
        for (i, p) in bell(a, m).iter().enumerate() {
            for (j, q) in bell(b, n).iter().enumerate() {
                let mut g = inverse;
                for k in 1..=i + j {
                    g *= -(k as f64) * inverse;
                }
                sum += p * q * g;
            }
        }
        sum
    };
    match m {
        0 => a[0] * reciprocal(0),
        1 => a[0] * reciprocal(1) + a[1] * reciprocal(0),
        _ => a[0] * reciprocal(2) + 2.0 * a[1] * reciprocal(1) + a[2] * reciprocal(0),
    }
}

impl Weighted {
    fn along(&self, s: f64) -> Step<AlongField> {
        let rho = [
            self.rho_space.eval(&self.rho, s, 0)?,
            self.rho_space.eval(&self.rho, s, 1)?,
            self.rho_space.eval(&self.rho, s, 2)?,
        ];
        // no conditioned crossing curve: the weight is 1 ([`Weighted::partial`])
        let a = squared(self.crossing, s);
        Ok(AlongField { rho, a })
    }

    fn across(&self, t: f64) -> Step<AcrossField> {
        let beta = [
            self.beta_space.eval(&self.beta, t, 0)?,
            self.beta_space.eval(&self.beta, t, 1)?,
            self.beta_space.eval(&self.beta, t, 2)?,
        ];
        let b = squared(self.family, t);
        Ok(AcrossField { beta, b })
    }

    /// The `(ds, dt)`-th partial derivative of `W` (each order 0 to 2). With `P = a²` and
    /// `Q = b²` the weight is `P / (P + Q)`. Where `P + Q = 0` (a corner, where the weight has
    /// no value) the weight is taken as on the field's own curve: 1, with no slope. At the
    /// corner of the field's own curve `β = 0` and `ρ = 0`, so only the twist `β' ρ'` is left,
    /// which keeps the field exact along its curve; the other curve's side is the misfit the
    /// corner cell holds ([`fit_weighted`]). At a corner away from its own curve `β` and `β'`
    /// are both 0 and the term is 0 to first order. The second orders (G2) follow the same rule:
    /// at the corner the term's own `ρ^(m) β^(n)`, whose sum over the two fields is 0, as each
    /// coarse part has the mean of their mixed derivatives.
    fn partial(&self, p: &AlongField, q: &AcrossField, ds: usize, dt: usize) -> Vec3 {
        if ds > 1 || dt > 1 {
            return self.second_partial(p, q, ds, dt);
        }
        let ([a, da, _], [b, db, _]) = (p.a, q.b);
        let sum = a + b;
        let (w, ws, wt, wst) = if self.crossing == [false, false] || !gt(sum, 0.0) {
            (1.0, 0.0, 0.0, 0.0)
        } else {
            let sum2 = sum * sum;
            (
                a / sum,
                da * b / sum2,
                -a * db / sum2,
                da * db * (a - b) / (sum2 * sum),
            )
        };
        let ([r, dr, _], [be, dbe, _]) = (p.rho, q.beta);
        match (ds, dt) {
            (0, 0) => r * (be * w),
            (_, 0) => (dr * w + r * ws) * be,
            (0, _) => r * (dbe * w + be * wt),
            _ => (dr * w + r * ws) * dbe + (dr * wt + r * wst) * be,
        }
    }

    /// [`Weighted::partial`] where an order is 2: Leibniz's rule both ways on `ρ β w`.
    fn second_partial(&self, p: &AlongField, q: &AcrossField, ds: usize, dt: usize) -> Vec3 {
        let plain = self.crossing == [false, false] || !gt(p.a[0] + q.b[0], 0.0);
        let binomial = |n: usize, k: usize| if n == 2 && k == 1 { 2.0 } else { 1.0 };
        let mut sum = Vec3::ZERO;
        for (i, rho) in p.rho.iter().take(ds + 1).enumerate() {
            for (j, beta) in q.beta.iter().take(dt + 1).enumerate() {
                let (m, n) = (ds - i, dt - j);
                let w = match (plain, m, n) {
                    (true, 0, 0) => 1.0,
                    (true, ..) => 0.0,
                    _ => weight_partial(&p.a, &q.b, m, n),
                };
                sum += *rho * (binomial(ds, i) * binomial(dt, j) * beta * w);
            }
        }
        sum
    }
}

/// A corner where conditioned curves of both directions meet: the two curves, where it is
/// (`[u, v]`, each 0 or 1), and the width its smallest cell needs.
struct Corner {
    u: CurveId,
    v: CurveId,
    at: [f64; 2],
    cell: f64,
}

/// The breaks of a space with simple knots: its distinct knots.
fn breaks_of(space: &Space) -> Vec<f64> {
    let mut b = space.knots().to_vec();
    b.dedup();
    b
}

/// Adds the breaks `new` inside `(0, 1)` that are not within [`BREAK_GAP`] of one already there,
/// keeping them sorted; how many were added.
fn add_breaks(breaks: &mut Vec<f64>, new: impl IntoIterator<Item = f64>) -> usize {
    let mut added = 0;
    for x in new {
        let fresh = x.is_finite()
            && x > 0.0
            && x < 1.0
            && !breaks.iter().any(|b| (b - x).abs() < BREAK_GAP);
        if fresh {
            breaks.push(x);
            added += 1;
        }
    }
    breaks.sort_by(f64::total_cmp);
    added
}

/// Breaks graded geometrically toward the end `at` (0 or 1) of sorted `breaks`: at `w/2`,
/// `w/4`, … from it, `w` the end span's width, until the smallest cell is at most `cell` wide
/// (and no narrower than twice `floor`).
fn graded(breaks: &mut Vec<f64>, at: f64, cell: f64, floor: f64) {
    let end = if at <= 0.0 {
        breaks.first().zip(breaks.get(1)).map(|(a, b)| b - a)
    } else {
        let n = breaks.len();
        breaks
            .get(n.saturating_sub(1))
            .zip(breaks.get(n.saturating_sub(2)))
            .map(|(z, y)| z - y)
    };
    let mut width = end.unwrap_or(0.0);
    let mut new = Vec::new();
    while gt(width, cell) && width >= 4.0 * floor {
        width /= 2.0;
        new.push(if at <= 0.0 { width } else { 1.0 - width });
    }
    add_breaks(breaks, new);
}

/// A point where a fit is checked: its span, its parameter, and the space's basis functions and
/// their first derivatives there.
struct Sample {
    span: usize,
    at: f64,
    basis: [(usize, Vec<f64>); 2],
}

/// The points [`SAMPLES`] of every span of a space with simple knots at `breaks`.
fn samples(space: &Space, breaks: &[f64]) -> Step<Vec<Sample>> {
    let mut out = Vec::new();
    for (span, w) in breaks.windows(2).enumerate() {
        if let [a, b] = w {
            for q in SAMPLES {
                let at = a + (b - a) * q;
                out.push(Sample {
                    span,
                    at,
                    basis: [space.basis(at, 0)?, space.basis(at, 1)?],
                });
            }
        }
    }
    Ok(out)
}

/// `Σ N_k ctrl[first + k]` for the basis functions `n`.
fn dot(ctrl: &[Vec3], n: &(usize, Vec<f64>)) -> Vec3 {
    n.1.iter()
        .zip(ctrl.iter().skip(n.0))
        .fold(Vec3::ZERO, |sum, (nk, c)| sum + *c * *nk)
}

/// What the weighted terms are added to ([`fit_weighted`]): the coarse Boolean sum in the
/// directions' fitting spaces, the conditions' orders at the ends of u (the v-curves') and of v
/// (the u-curves'), and the network's size.
struct Base<'n> {
    net: &'n [Vec<Vec3>],
    su: &'n Space,
    sv: &'n Space,
    orders: [[usize; 2]; 2],
    size: f64,
}

/// How far a G2 side's second cross derivative may be off along the surface's normal `n`, where
/// the surface has the first derivatives `along` the side and `across` it and the second one
/// across `second`: the normal curvature square to the side is `second · n / a²` to the terms the
/// side itself fixes, `a = |along × across| / |along|` the part of `across` square to it, so
/// [`BEND_FIT`] of that curvature, or of one over the network's size where that is larger, is
/// `BEND_FIT max(|second · n|, a² / size)`.
fn bend_tolerance(along: Vec3, across: Vec3, second: Vec3, n: Vec3, size: f64) -> f64 {
    let a = along.cross(across).length() / along.length().max(UNIT_FLOOR);
    BEND_FIT * second.dot(n).abs().max(a * a / size.max(UNIT_FLOOR))
}

/// The interpolant the weighted terms are fitted with in one direction, in the cubic space with
/// simple knots at `breaks`: values at the breaks and first derivatives at both ends
/// ([`Interpolant::complete`]), and at an end whose conditions have order 2 the second
/// derivative too, with a knot at the middle of the end span for it, as in [`fit_direction`].
fn weighted_interpolant(breaks: &[f64], orders: [usize; 2]) -> Step<Interpolant> {
    let space = Space::with_breaks(3, breaks)?;
    if orders.iter().all(|o| *o < 2) {
        return Ok(Interpolant::complete(space, breaks)?);
    }
    let mut conds: Vec<Cond> = breaks.iter().map(|&t| Cond { t, der: 0 }).collect();
    let mut middles = Vec::new();
    let n = breaks.len();
    for (order, (t, k)) in orders.iter().zip([(0.0, 1), (1.0, n.saturating_sub(1))]) {
        conds.push(Cond { t, der: 1 });
        if *order >= 2 {
            conds.push(Cond { t, der: 2 });
            if let (Some(a), Some(b)) = (breaks.get(k.wrapping_sub(1)), breaks.get(k)) {
                middles.push((a + b) / 2.0);
            }
        }
    }
    Ok(Interpolant::new(space.refined(&middles)?, conds)?)
}

/// The weighted terms at a grid of parameters: each term's values along its field and across
/// it, at the u-parameters `us` and the v-parameters `vs`.
struct TermGrid {
    along: Vec<Vec<AlongField>>,
    across: Vec<Vec<AcrossField>>,
}

impl TermGrid {
    fn new(terms: &[Weighted], us: &[f64], vs: &[f64]) -> Step<TermGrid> {
        let mut along = Vec::new();
        let mut across = Vec::new();
        for term in terms {
            let (s, t) = if term.along_u { (us, vs) } else { (vs, us) };
            along.push(s.iter().map(|x| term.along(*x)).collect::<Step<_>>()?);
            across.push(t.iter().map(|x| term.across(*x)).collect::<Step<_>>()?);
        }
        Ok(TermGrid { along, across })
    }

    /// The sum of the terms' `(du, dv)`-th partial derivatives at grid point `(i, j)`.
    fn sum(&self, terms: &[Weighted], i: usize, j: usize, du: usize, dv: usize) -> Vec3 {
        let mut sum = Vec3::ZERO;
        for ((term, along), across) in terms.iter().zip(&self.along).zip(&self.across) {
            let (s, t, ds, dt) = if term.along_u {
                (i, j, du, dv)
            } else {
                (j, i, dv, du)
            };
            if let (Some(p), Some(q)) = (along.get(s), across.get(t)) {
                sum += term.partial(p, q, ds, dt);
            }
        }
        sum
    }
}

/// The weighted terms (#23840) summed and fitted as one tensor-product cubic spline: the spaces
/// along u and v and the net.
///
/// The spaces are the directions' fitting spaces, graded toward each corner ([`graded`]) to its
/// cell width. The sum is interpolated ([`Interpolant::complete`]) from its values at the
/// breaks and its first derivatives at the ends. Interpolation is linear, so this is the sum of each term's
/// interpolant. Along a term's field's curve it takes value 0 and the residual as cross
/// derivative, which the space holds exactly (the field's own control points less its coarse
/// part's), so the surface's tangent there is exact; along a conditioned crossing curve, value
/// 0 and cross derivative 0. At the corner the two ask for different twists, and each term
/// takes its own field's ([`Weighted::partial`]). Along an edge the interpolant's cross
/// derivative is the one-direction interpolant of the edge's data (the tensor interpolant's
/// cross-derivative condition there), and the data are the field's own except the end slope at
/// the corner, which is off by the other field's residual slope `ρ'`. So the cross derivative
/// is off by `ρ'` times the cubic spline that is 0 at every break with slope 1 at the corner:
/// at most [`CORNER_PEAK`] `|ρ'| ε` on the mesh graded to a smallest cell `ε`. The weight does
/// not enter (it is 1 on the field's own edge and 0 on the other, with no slope across either).
/// The caller sets `ε = tol_der / (CORNER_PEAK |ρ'|)`, `|ρ'|` the larger of the two residual
/// slopes at the corner, so that this is within the fields' tolerance `tol_der`; the grading
/// stops at a cell between `ε / 2` and `ε`.
///
/// With G2 (#40199) the data hold the second derivatives at an end whose conditions have order 2
/// too ([`weighted_interpolant`]), so along a G2 side the interpolant's second cross derivative
/// is the one-direction interpolant of the second field's residual, exact in the same way, but
/// for the corner's data: there the mixed derivatives of the two fields cancel instead of being
/// each its own, and it is off by `ρ'` (and `ρ''`) times a spline that falls with the corner
/// cell. What bends the surface, the part along its normal, is checked along every G2 side at
/// [`SAMPLES`] of every span against [`bend_tolerance`], with the first cross derivative against
/// `tol_der`; a span out of tolerance is split. An end span with a second derivative is not
/// split below twice [`G2_END_FLOOR`], where its system loses its last digits; a corner that
/// needs a narrower one is refused as not fitted.
///
/// The sum, which is what the surface carries, is checked at [`SAMPLES`] of every cell: its
/// value against `tol_pos` and its first derivatives against `tol_der`. A term alone is not
/// checked: each term holds a part `X β β w` of the corner's twist that only cancels in the
/// sum. A cell out of tolerance is split in the directions its misfit comes from and the sum is
/// fitted again. A split that takes a direction past its fitting space's breaks and [`MAX_SPANS`]
/// more (about twice `MAX_SPANS` basis functions, within the dense solve's
/// [`crate::geom::spline_space::MAX_SPACE_DIMENSION`]), or one that adds no break, is refused,
/// naming the corner nearest the worst cell.
#[allow(clippy::too_many_lines)] // one refinement loop: fit, check, split or refuse
fn fit_weighted(
    terms: &[Weighted],
    corners: &[Corner],
    base: &Base,
    tol_pos: f64,
    tol_der: f64,
) -> Step<(Space, Space, Vec<Vec<Vec3>>)> {
    let (mut ub, mut vb) = (breaks_of(base.su), breaks_of(base.sv));
    let [orders_u, orders_v] = base.orders;
    // the most breaks in each direction: the fitting space's and MAX_SPANS more
    let cap = [ub.len() + MAX_SPANS, vb.len() + MAX_SPANS];
    // the half width an end span is not split below
    let floor = |orders: [usize; 2], at: f64| {
        let order = if at <= 0.0 { orders[0] } else { orders[1] };
        if order >= 2 {
            G2_END_FLOOR
        } else {
            BREAK_GAP
        }
    };
    for c in corners {
        graded(&mut ub, c.at[0], c.cell, floor(orders_u, c.at[0]));
        graded(&mut vb, c.at[1], c.cell, floor(orders_v, c.at[1]));
    }
    loop {
        let (iu, iv) = (
            weighted_interpolant(&ub, orders_u)?,
            weighted_interpolant(&vb, orders_v)?,
        );
        let (fu, fv) = (iu.space().clone(), iv.space().clone());
        let params = |i: &Interpolant| i.conds().iter().map(|c| c.t).collect::<Vec<_>>();
        let grid = TermGrid::new(terms, &params(&iu), &params(&iv))?;
        let (cu, cv) = (iu.conds(), iv.conds());
        let net = tensor_fit(&iu, &iv, |k, l| match (cu.get(k), cv.get(l)) {
            (Some(c), Some(d)) => grid.sum(terms, k, l, c.der, d.der),
            _ => Vec3::ZERO,
        })?;
        let (gu, gv) = (samples(&fu, &ub)?, samples(&fv, &vb)?);
        let pts = |g: &[Sample]| g.iter().map(|s| s.at).collect::<Vec<_>>();
        let grid = TermGrid::new(terms, &pts(&gu), &pts(&gv))?;
        let mut failing: Vec<(usize, usize)> = Vec::new();
        // the worst misfit: past its tolerance by, how far off, and where (u, v)
        let mut worst: Option<(f64, f64, [f64; 2])> = None;
        for (i, su_i) in gu.iter().enumerate() {
            for (j, sv_j) in gv.iter().enumerate() {
                let [n0, n1] = &su_i.basis;
                let [m0, m1] = &sv_j.basis;
                let off = [
                    contract(&net, n0, m0).distance(grid.sum(terms, i, j, 0, 0)) / tol_pos,
                    contract(&net, n1, m0).distance(grid.sum(terms, i, j, 1, 0)) / tol_der,
                    contract(&net, n0, m1).distance(grid.sum(terms, i, j, 0, 1)) / tol_der,
                ];
                let (k, ratio) = off.iter().copied().enumerate().fold((0, 0.0), |m, (k, r)| {
                    if gt(r, m.1) {
                        (k, r)
                    } else {
                        m
                    }
                });
                if ratio > 1.0 || ratio.is_nan() {
                    failing.push((i, j));
                    if worst.is_none_or(|w| gt(ratio, w.0)) {
                        let scale = if k == 0 { tol_pos } else { tol_der };
                        worst = Some((ratio, ratio * scale, [su_i.at, sv_j.at]));
                    }
                }
            }
        }
        // The G2 sides: along each, the spans where a cross derivative is out of tolerance.
        let mut bent = [
            vec![false; ub.len().saturating_sub(1)],
            vec![false; vb.len().saturating_sub(1)],
        ];
        for along_u in [true, false] {
            let (g, orders) = if along_u {
                (&gu, orders_v)
            } else {
                (&gv, orders_u)
            };
            for (end, order) in orders.into_iter().enumerate() {
                if order < 2 {
                    continue;
                }
                for (span, miss) in
                    side_misses(terms, base, [&fu, &fv], &net, g, along_u, end, tol_der)?
                {
                    if let Some(x) = bent
                        .get_mut(usize::from(!along_u))
                        .and_then(|b| b.get_mut(span))
                    {
                        *x = true;
                    }
                    if worst.is_none_or(|w| gt(miss.0, w.0)) {
                        worst = Some(miss);
                    }
                }
            }
        }
        let Some((_, off, at)) = worst else {
            return Ok((fu, fv, net));
        };
        // Which direction each failing sample's misfit comes from: the misfit of interpolation
        // along u alone (through the sum at the sample's v, and its v-derivative), `E_u`, and
        // along v alone, `E_v`. The tensor interpolant is `I_u I_v`, and `1 − I_u I_v = (1 − I_u)
        // + I_u (1 − I_v)`: its misfit is `E_u` plus `E_v` carried along u by `I_u`, which is
        // `E_v` to within `I_u`'s own misfit on it. So a misfit past the tolerance has `E_u` or
        // `E_v` past half of it, unless `I_u` carries `E_v` poorly. A cell is split in each
        // direction whose own misfit is past half the tolerance, and in both where neither is
        // (the misfit then comes from the two directions together).
        let rows = TermGrid::new(terms, &params(&iu), &pts(&gv))?;
        let cols = TermGrid::new(terms, &pts(&gu), &params(&iv))?;
        let line = |interp: &Interpolant, f: &dyn Fn(usize) -> Vec3| -> Step<Vec<Vec3>> {
            let data: Vec<Vec3> = (0..interp.conds().len()).map(f).collect();
            Ok(interp.fit(&data)?)
        };
        let order = |c: &[Cond], k: usize| c.get(k).map_or(0, |c| c.der);
        let [mut split_u, mut split_v] = bent;
        let mut along_v: Vec<Option<[Vec<Vec3>; 2]>> = vec![None; gv.len()];
        let mut along_u: Vec<Option<[Vec<Vec3>; 2]>> = vec![None; gu.len()];
        for &(i, j) in &failing {
            let (Some(su_i), Some(sv_j)) = (gu.get(i), gv.get(j)) else {
                continue;
            };
            let exact = |du: usize, dv: usize| grid.sum(terms, i, j, du, dv);
            // along u at v_j: the sum and its v-derivative
            if along_v.get(j).is_some_and(Option::is_none) {
                let f0 = line(&iu, &|k| rows.sum(terms, k, j, order(cu, k), 0))?;
                let f1 = line(&iu, &|k| rows.sum(terms, k, j, order(cu, k), 1))?;
                if let Some(slot) = along_v.get_mut(j) {
                    *slot = Some([f0, f1]);
                }
            }
            if along_u.get(i).is_some_and(Option::is_none) {
                let f0 = line(&iv, &|l| cols.sum(terms, i, l, 0, order(cv, l)))?;
                let f1 = line(&iv, &|l| cols.sum(terms, i, l, 1, order(cv, l)))?;
                if let Some(slot) = along_u.get_mut(i) {
                    *slot = Some([f0, f1]);
                }
            }
            let [n0, n1] = &su_i.basis;
            let [m0, m1] = &sv_j.basis;
            let misfit = |fits: Option<&[Vec<Vec3>; 2]>,
                          b0: &(usize, Vec<f64>),
                          b1: &(usize, Vec<f64>),
                          cross: [usize; 2]| {
                fits.map_or(f64::INFINITY, |[f0, f1]| {
                    let [d0, d1] = cross;
                    let along = if d0 == 1 { (0, 1) } else { (1, 0) };
                    (dot(f0, b0).distance(exact(0, 0)) / tol_pos)
                        .max(dot(f0, b1).distance(exact(along.0, along.1)) / tol_der)
                        .max(dot(f1, b0).distance(exact(d0, d1)) / tol_der)
                })
            };
            let ru = misfit(along_v.get(j).and_then(Option::as_ref), n0, n1, [0, 1]);
            let rv = misfit(along_u.get(i).and_then(Option::as_ref), m0, m1, [1, 0]);
            let (cut_u, cut_v) = match (ru > 0.5, rv > 0.5) {
                (false, false) => (true, true),
                both => both,
            };
            if cut_u {
                if let Some(x) = split_u.get_mut(su_i.span) {
                    *x = true;
                }
            }
            if cut_v {
                if let Some(x) = split_v.get_mut(sv_j.span) {
                    *x = true;
                }
            }
        }
        let mids = |b: &[f64], split: &[bool]| -> Vec<f64> {
            b.windows(2)
                .zip(split)
                .filter_map(|(w, s)| match w {
                    [x, y] if *s => Some((x + y) / 2.0),
                    _ => None,
                })
                .collect()
        };
        // an end span with a second derivative keeps the width its system needs
        let keep = |b: &[f64], split: &mut [bool], orders: [usize; 2]| {
            let narrow = |w: Option<&[f64]>| {
                w.is_none_or(|w| matches!(w, [x, y] if (y - x) / 2.0 < 2.0 * G2_END_FLOOR))
            };
            if orders[0] >= 2 && narrow(b.windows(2).next()) {
                if let Some(x) = split.first_mut() {
                    *x = false;
                }
            }
            if orders[1] >= 2 && narrow(b.windows(2).last()) {
                if let Some(x) = split.last_mut() {
                    *x = false;
                }
            }
        };
        keep(&ub, &mut split_u, orders_u);
        keep(&vb, &mut split_v, orders_v);
        let (mu, mv) = (mids(&ub, &split_u), mids(&vb, &split_v));
        let added = add_breaks(&mut ub, mu) + add_breaks(&mut vb, mv);
        if added == 0 || ub.len() > cap[0] || vb.len() > cap[1] {
            let near = corners.iter().min_by(|a, b| {
                let d = |c: &Corner| (c.at[0] - at[0]).abs().max((c.at[1] - at[1]).abs());
                d(a).total_cmp(&d(b))
            });
            let Some(c) = near else {
                return Err(internal("a weighted term without a corner"));
            };
            return refuse(NetworkSurfaceRefusal::CornerNotFitted {
                u: c.u,
                v: c.v,
                off,
            });
        }
    }
}

/// A misfit past its tolerance ([`fit_weighted`]): by how much, how far off, and where (u, v).
type Misfit = (f64, f64, [f64; 2]);

/// Where the fitted sum `net` (in `spaces`) misses the weighted terms' cross derivatives along the
/// G2 side at `end` (0 or 1) across, sampled at `at`: the first against `tol_der`, the second
/// along the surface's normal against [`bend_tolerance`]. Each miss with its span; `along_u`
/// where the side runs along u.
#[allow(clippy::too_many_arguments)]
fn side_misses(
    terms: &[Weighted],
    base: &Base,
    [fu, fv]: [&Space; 2],
    net: &[Vec<Vec3>],
    at: &[Sample],
    along_u: bool,
    end: usize,
    tol_der: f64,
) -> Step<Vec<(usize, Misfit)>> {
    let e = end as f64;
    let along: Vec<f64> = at.iter().map(|s| s.at).collect();
    let grid = if along_u {
        TermGrid::new(terms, &along, &[e])?
    } else {
        TermGrid::new(terms, &[e], &along)?
    };
    // the derivative of order `n` across (and `m` along) of a net at the sample `s`
    let read = |net: &[Vec<Vec3>], su: &Space, sv: &Space, s: f64, m: usize, n: usize| {
        let (u, v, du, dv) = if along_u { (s, e, m, n) } else { (e, s, n, m) };
        Ok::<Vec3, SolidError>(contract(net, &su.basis(u, du)?, &sv.basis(v, dv)?))
    };
    let mut out = Vec::new();
    for (i, s) in at.iter().enumerate() {
        let exact = |n: usize| {
            if along_u {
                grid.sum(terms, i, 0, 0, n)
            } else {
                grid.sum(terms, 0, i, n, 0)
            }
        };
        let coarse = |m: usize, n: usize| read(base.net, base.su, base.sv, s.at, m, n);
        let (first, second) = (exact(1), exact(2));
        let off_first = read(net, fu, fv, s.at, 0, 1)?.distance(first);
        // the terms are 0 along the side, so the surface's derivative along it is the sum's
        let (t, d) = (coarse(1, 0)?, coarse(0, 1)? + first);
        // no normal: nothing bends there
        let (off_second, tol_second) = match unit(t.cross(d)) {
            Some(n) => (
                (read(net, fu, fv, s.at, 0, 2)? - second).dot(n).abs(),
                bend_tolerance(t, d, coarse(0, 2)? + second, n, base.size),
            ),
            None => (0.0, 1.0),
        };
        for (off, tol) in [(off_first, tol_der), (off_second, tol_second)] {
            let ratio = off / tol;
            if ratio > 1.0 || ratio.is_nan() {
                let place = if along_u { [s.at, e] } else { [e, s.at] };
                out.push((s.span, (ratio, off, place)));
            }
        }
    }
    Ok(out)
}

/// A net in the spaces `su` × `sv` (`net[a][b]`, a along u) in the spaces `tu` × `tv` that
/// contain them.
fn embed_net(
    net: &[Vec<Vec3>],
    su: &Space,
    sv: &Space,
    tu: &Space,
    tv: &Space,
) -> Step<Vec<Vec<Vec3>>> {
    let cols: Vec<Vec<Vec3>> = net
        .iter()
        .map(|c| embed(sv, c, tv))
        .collect::<Result<_>>()?;
    let rows: Vec<Vec<Vec3>> = transpose(&cols)
        .iter()
        .map(|r| embed(su, r, tu))
        .collect::<Result<_>>()?;
    Ok(transpose(&rows))
}

/// A conditioned end of a direction: which curve, the derivative orders, its neighbouring
/// curve (and the parameter gap to it) for the natural tangent, the scalar values the v-curves
/// give at each crossing (`[a, c, kb, kt]`: the tangent's outward and along-curve components, the
/// second derivative's), and the corrections to the natural values (control values across u).
struct EndCondition {
    end: usize,
    curve: usize,
    order: usize,
    /// The curve's tangent strength: a factor on the natural tangent ([`Condition::strength`]).
    strength: f64,
    neighbour: Option<(usize, f64)>,
    at: Vec<[f64; 4]>,
    corr: [Option<Vec<f64>>; 4],
    /// Each crossing curve's lean out of the face there: `|d1| sin θ` and `θ` (degrees).
    lean: Vec<(f64, f64)>,
}

impl EndCondition {
    /// The natural `[a, c, kb, kt]` at `x`: the tangent as long as the step to the neighbouring
    /// curve times the strength, outward from the face (into it at the far end), sheared along
    /// the curve as that step is; no tangential second derivative.
    fn natural(&self, us: &mut [Track], up: &[Placement], frame: &Frame, x: f64) -> Step<[f64; 4]> {
        let Some((k, gap)) = self.neighbour else {
            return Ok([0.0; 4]);
        };
        let place = |i: usize| up.get(i).ok_or_else(|| internal("a placement index"));
        let p = place(self.curve)?.point(track(us, self.curve)?, x)?;
        let q = place(k)?.point(track(us, k)?, x)?;
        let step = if self.end == 0 { q - p } else { p - q };
        let gap = gap.max(1e-12);
        let mut a = step.length() / gap * if self.end == 0 { 1.0 } else { -1.0 };
        let mut c = step.dot(frame.t) / gap;
        // the whole tangent scaled, so it keeps its direction (strength 1 left as it was)
        if self.strength != 1.0 {
            a *= self.strength;
            c *= self.strength;
        }
        Ok([a, c, 0.0, 0.0])
    }

    /// The first and second v-derivatives of the surface along this boundary at `x`.
    fn derivatives(
        &self,
        us: &mut [Track],
        up: &[Placement],
        across_u: Option<&Across>,
        x: f64,
    ) -> Step<(Vec3, Vec3)> {
        self.derivatives_framed(us, up, across_u, x)
            .map(|(d1, d2, _)| (d1, d2))
    }

    /// [`EndCondition::derivatives`] with the face's frame there (projecting onto the face is
    /// the costly part: it is done once).
    fn derivatives_framed(
        &self,
        us: &mut [Track],
        up: &[Placement],
        across_u: Option<&Across>,
        x: f64,
    ) -> Step<(Vec3, Vec3, Frame)> {
        let frame = end_frame(us, up, self.curve, x)?;
        let mut v = self.natural(us, up, &frame, x)?;
        if let Some(au) = across_u {
            for (vk, c) in v.iter_mut().zip(&self.corr) {
                if let Some(c) = c {
                    *vk += au.space().eval(c, x, 0)?;
                }
            }
        }
        let [a, c, kb, kt] = v;
        let d1 = frame.b * a + frame.t * c;
        let d2 = frame.n * frame.second(a, c) + frame.b * kb + frame.t * kt;
        Ok((d1, d2, frame))
    }

    /// Typical sizes of the first and second derivatives along the boundary (for fitting
    /// tolerances), checking that the tangent never turns back along it.
    fn scale(
        &self,
        us: &mut [Track],
        up: &[Placement],
        across_u: Option<&Across>,
    ) -> Step<[f64; 2]> {
        let mut big = [0.0f64; 2];
        for k in 0..=FIELD_STEPS {
            let x = f64::from(k) / f64::from(FIELD_STEPS);
            let (d1, d2, frame) = self.derivatives_framed(us, up, across_u, x)?;
            let out = d1.dot(frame.b) * if self.end == 0 { 1.0 } else { -1.0 };
            if !gt(out, 0.0) {
                let curve = track(us, self.curve)?.id;
                return refuse(NetworkSurfaceRefusal::TangentTurnsBack { curve });
            }
            big = [big[0].max(d1.length()), big[1].max(d2.length())];
        }
        Ok([big[0].max(1e-9), big[1].max(big[0] * 1e-3).max(1e-9)])
    }
}

/// The face's frame along conditioned u-curve `i` at network parameter `x`.
fn end_frame(us: &mut [Track], up: &[Placement], i: usize, x: f64) -> Step<Frame> {
    let place = up.get(i).ok_or_else(|| internal("a placement index"))?;
    let t = track(us, i)?;
    let p = place.point(t, x)?;
    let (d1, _) = place.ders(t, x)?;
    let curve = t.id;
    let face = t
        .condition
        .as_mut()
        .map(|c| &mut c.face)
        .ok_or_else(|| internal("a conditioned curve without its face"))?;
    let f = face.frame(p, d1).ok_or_else(|| {
        Stop::Refused(NetworkSurfaceRefusal::FaceNotEvaluated {
            curve,
            at: p.to_array(),
        })
    })?;
    let n = unit(f.normal).ok_or(Stop::Refused(NetworkSurfaceRefusal::FaceNoNormal { curve }))?;
    let t = unit(d1 - n * d1.dot(n))
        .ok_or(Stop::Refused(NetworkSurfaceRefusal::AlongNormal { curve }))?;
    let mut b = f.outward - n * f.outward.dot(n);
    b = unit(b - t * b.dot(t)).ok_or(Stop::Refused(NetworkSurfaceRefusal::NoOutward { curve }))?;
    Ok(Frame {
        n,
        t,
        b,
        form: f.form,
    })
}

/// A conditioned end whose tangent strength is above 1, for the fold check on the built
/// surface ([`check_folds`]).
#[derive(Clone, Copy, Debug)]
struct FoldCheck {
    curve: CurveId,
    strength: f64,
    /// The conditioned curve runs along u (the surface's first parameter); else along v.
    along_u: bool,
    /// The end of its family it is: on the parameter line 0 across (end 0) or 1 (end 1).
    end: usize,
    /// The field's fitting tolerance: a derivative across whose part square to the curve is
    /// within it of 0 is singular to the construction.
    tol: f64,
}

/// How many times [`check_folds`] quarters a patch's cell that it has not decided: the last
/// cells are 1/64 of a patch each way. A fixed loop count, the levels 0 to 6 the kernel's
/// certificates take (`docs/definitions-and-certificates.md`, invariant 12).
const FOLD_LEVELS: usize = 6;

/// The cells [`check_folds`] may enclose beyond one per patch of each surface it reads: room
/// for the quarters near a fold (a curve across the patches, `2^6` last cells along it per
/// patch it crosses) and for the bisection's cells.
const FOLD_EXTRA_CELLS: usize = 1 << 16;

/// The bisection steps of the largest strength that fits: `2^-24` of the strength's range.
const FOLD_BISECTIONS: usize = 24;

/// The most ways round its curves that [`ring`] builds and checks: all there are with two curves
/// each way, each of which may be turned round against the other of its direction.
const RING_WAYS: usize = 4;

/// How near two ways round a ring's curves ([`RingWay::loss`]) count as alike. A loss is a sum of
/// shares of the way round and ratios of distances, read from the curves' tables of [`TABLE`]
/// chords, whose lengths are short of their arcs' by about `(2π / TABLE)² / 24`, 2.5e-5 of them on
/// a circle: below this, which way comes first is not the curves' own doing.
const ALIKE_WAYS: f64 = 1e-4;

/// The operation path of the cancel polls of [`meeting`].
const OP_RING: &str = "nurbs::network::ring";

/// The operation path of the fold check's cancel polls.
const OP_FOLDS: &str = "nurbs::network::check_folds";

/// The fold check's work: the kernel's cancel token, polled once per cell, and the cells left.
struct FoldWork<'k> {
    k: &'k Kernel,
    left: usize,
}

impl FoldWork<'_> {
    /// One cell's work: `Ok(false)` when the budget has run out; a cancel stops the
    /// construction.
    fn spend(&mut self) -> Step<bool> {
        self.k.check_cancelled(OP_FOLDS)?;
        if self.left == 0 {
            return Ok(false);
        }
        self.left -= 1;
        Ok(true)
    }
}

/// One Bézier patch of a surface: the first derivatives of its polynomial by the patch's own
/// unit parameters, with their arithmetic bounds, and its rectangle of surface parameters
/// `[u0, u1, v0, v1]`.
struct FoldPatch {
    d: [Bounded3; 2],
    rect: [f64; 4],
}

/// The Bézier patches of the surface of `net` over `su × sv` ([`decompose_to_bez`]), in its
/// order: column by column along u, each from v's start. Each coefficient is within `e0` of
/// the exact patch's: the extraction's knot insertions, at most `γ_{16 (p + q)}` of the net's
/// largest coordinate (the count [`crate::query::distance_bound`] derives for The NURBS Book's
/// A5.6), plus `extra` (an earlier embedding's). The derivatives' bounds are
/// [`Bounded::deriv_u`]'s and [`Bounded::deriv_v`]'s.
fn fold_patches(su: &Space, sv: &Space, net: &[Vec<Vec3>], extra: f64) -> Step<Vec<FoldPatch>> {
    let (p, q) = (su.degree(), sv.degree());
    let size = net.iter().flatten().fold(0.0f64, |m, c| {
        m.max(c.x.abs()).max(c.y.abs()).max(c.z.abs())
    });
    let e0 = (gamma(16 * (p + q)) * size + extra) * (1.0 + gamma(2));
    if !e0.is_finite() {
        return Err(internal("a net that is not finite"));
    }
    let rows: Vec<Vec<CPoint>> = net
        .iter()
        .map(|col| col.iter().copied().map(CPoint::from_point).collect())
        .collect();
    let s = Surface::new(rows, p, q, su.knots().to_vec(), sv.knots().to_vec())?;
    let mut out = Vec::new();
    for column in decompose_to_bez(&s)? {
        for patch in column {
            let (pu, pv) = patch.degrees();
            let (uk, vk) = (patch.u_knots(), patch.v_knots());
            let (Some(&u0), Some(&u1), Some(&v0), Some(&v1)) =
                (uk.first(), uk.last(), vk.first(), vk.last())
            else {
                return Err(internal("a patch without knots"));
            };
            let mut c: [Vec<f64>; 3] = Default::default();
            for row in patch.rows() {
                for cp in row {
                    for (dst, x) in c.iter_mut().zip([cp.x, cp.y, cp.z]) {
                        dst.push(x);
                    }
                }
            }
            let [x, y, z] = c;
            let coordinate = |c: Vec<f64>| -> Result<Bounded> {
                Ok(Bounded {
                    f: Bernstein2::new(pu, pv, c)?,
                    err: e0,
                })
            };
            let at = [coordinate(x)?, coordinate(y)?, coordinate(z)?];
            out.push(FoldPatch {
                d: [deriv_u3_bounded(&at), deriv_v3_bounded(&at)],
                rect: [u0, u1, v0, v1],
            });
        }
    }
    Ok(out)
}

/// How the computed `q` of a cell decides its sign ([`fold_q`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FoldSign {
    /// Every coefficient is above its bound: `q > 0` on the cell.
    Regular,
    /// A corner coefficient (the value at that corner) is at or below minus its bound:
    /// `q ≤ 0` there.
    Folds,
    /// Neither, or a coefficient or bound is not finite.
    Open,
}

/// `q = |N|² − (tol h_t)² |S_s|²` on a cell, `N = d_u × d_v` (given as `n`) from the
/// derivatives `d` by the patch's unit parameters, `S_s` the one along the conditioned curve
/// (`d_u` when `along_u`), `h_t` the patch's width across; with its bound ([`Bounded`]). It is
/// `h_s² h_t²` times [`check_folds`]'s `q` in the surface's parameters, so it has that sign.
/// `(tol h_t)²` is the predicate's constant: its two roundings move the tolerance by an ulp, not
/// the sign of the `q` it defines.
fn fold_q(
    n: &Bounded3,
    d: &[Bounded3; 2],
    along_u: bool,
    tol: f64,
    h: [f64; 2],
    b: &Binomials,
) -> Result<Bounded> {
    let [du, dv] = d;
    let along = if along_u { du } else { dv };
    let x = tol * if along_u { h[1] } else { h[0] };
    dot_bounded(n, n, b)?.add_scaled(&dot_bounded(along, along, b)?, -(x * x), b)
}

/// A cheaper test that `q > 0` on a cell, tried first ([`cell_sign`]): with `e` the unit normal
/// at the cell's centre, every coefficient of `N·e` above its bound plus `tol h_t` times a bound
/// of `|S_s|` on the cell. Then `|N| ≥ N·e > tol h_t |S_s|` everywhere on it (`|e|` is 1 to two
/// roundings, which the last factor takes). `|S_s|` is at most its coefficients' largest length
/// (they bound it: their convex hull holds it) plus their bounds, the length's own rounding in
/// the same factor. A cell it does not show regular is decided on `q` itself.
fn regular_along(
    n: &Bounded3,
    d: &[Bounded3; 2],
    along_u: bool,
    tol: f64,
    h: [f64; 2],
    b: &Binomials,
) -> Result<bool> {
    let [nx, ny, nz] = n;
    let Some(e) = unit(Vec3::new(
        nx.f.eval(0.5, 0.5),
        ny.f.eval(0.5, 0.5),
        nz.f.eval(0.5, 0.5),
    )) else {
        return Ok(false);
    };
    let ne = nx
        .scale(e.x)
        .add(&ny.scale(e.y), b)?
        .add(&nz.scale(e.z), b)?;
    let [du, dv] = d;
    let [sx, sy, sz] = if along_u { du } else { dv };
    let largest =
        sx.f.coefficients()
            .iter()
            .zip(sy.f.coefficients())
            .zip(sz.f.coefficients())
            .map(|((x, y), z)| Vec3::new(*x, *y, *z).length())
            .fold(0.0f64, f64::max);
    let across = if along_u { h[1] } else { h[0] };
    let floor = (ne.err + tol * across * (largest + sx.err + sy.err + sz.err)) * (1.0 + gamma(8));
    Ok(ne.is_finite() && floor.is_finite() && ne.f.coefficients().iter().all(|c| above(*c, floor)))
}

/// [`FoldSign`] of a computed `q`: the coefficients decide the sign on the cell (they bound it,
/// Farouki and Rajan), each moved by at most the bound from the exact polynomial's.
fn fold_sign(q: &Bounded) -> FoldSign {
    if !q.is_finite() {
        return FoldSign::Open;
    }
    let (c, e) = (q.f.coefficients(), q.err);
    if c.iter().all(|x| above(*x, e)) {
        return FoldSign::Regular;
    }
    let (du, dv) = q.f.degrees();
    let corners = [0, dv, du * (dv + 1), du * (dv + 1) + dv];
    // `x + e`, rounded, is at or below 0 only if the exact sum is: rounding is monotone and
    // keeps 0
    if corners
        .iter()
        .any(|&i| c.get(i).is_some_and(|x| x + e <= 0.0))
    {
        return FoldSign::Folds;
    }
    FoldSign::Open
}

/// The sign of a cell for every orientation the checks need: regular when it is regular for
/// all, folded when it folds for one.
fn cell_sign(
    d: &[Bounded3; 2],
    orients: &[(bool, f64)],
    h: [f64; 2],
    b: &Binomials,
) -> Result<FoldSign> {
    let [du, dv] = d;
    let n = cross_bounded(du, dv, b)?;
    let mut out = FoldSign::Regular;
    for &(along_u, tol) in orients {
        if regular_along(&n, d, along_u, tol, h, b)? {
            continue;
        }
        match fold_sign(&fold_q(&n, d, along_u, tol, h, b)?) {
            FoldSign::Regular => {}
            FoldSign::Folds => return Ok(FoldSign::Folds),
            FoldSign::Open if folds_across(&n, d, along_u, tol, h, b)? => {
                return Ok(FoldSign::Folds);
            }
            FoldSign::Open => out = FoldSign::Open,
        }
    }
    Ok(out)
}

/// Whether the normal turns over inside the cell, which shows `q ≤ 0` at a point no corner
/// need fall on: a surface that folds across a line has `|N| / |S_s|` within `tol` only in a band
/// about `tol / |∂_t S_t⊥|` wide, which corners at a fixed level miss. With `e` the unit normal
/// at the corner where `|N|` is largest: `N·e` above its bound there and at or below minus its
/// bound at another corner, so `N·e = 0` at some point `m` of the cell (it is continuous and the
/// cell connected); and `|N × e|² ≤ (tol h_t)² |S_s|²` on the whole cell, from the largest
/// coefficient of `|N × e|²` and the least of `|S_s|²` with their bounds. At `m`, `N` is all
/// square to `e`, so `|N|² = |N × e|²`, and `q(m) ≤ 0`. The comparison takes four roundings of
/// its own sides in its factor.
fn folds_across(
    n: &Bounded3,
    d: &[Bounded3; 2],
    along_u: bool,
    tol: f64,
    h: [f64; 2],
    b: &Binomials,
) -> Result<bool> {
    let [nx, ny, nz] = n;
    let (du, dv) = nx.f.degrees();
    let corners = [0, dv, du * (dv + 1), du * (dv + 1) + dv];
    let at = |i: usize| {
        let c = |p: &Bounded| p.f.coefficients().get(i).copied().unwrap_or(0.0);
        Vec3::new(c(nx), c(ny), c(nz))
    };
    let Some(top) = corners
        .iter()
        .copied()
        .max_by(|a, b| at(*a).length().total_cmp(&at(*b).length()))
    else {
        return Ok(false);
    };
    let Some(e) = unit(at(top)) else {
        return Ok(false);
    };
    let ne = nx
        .scale(e.x)
        .add(&ny.scale(e.y), b)?
        .add(&nz.scale(e.z), b)?;
    let value = |i: usize| ne.f.coefficients().get(i).copied().unwrap_or(f64::NAN);
    let turns = above(value(top), ne.err) && corners.iter().any(|&i| value(i) + ne.err <= 0.0);
    if !turns || !ne.is_finite() {
        return Ok(false);
    }
    // `N × e`, its components linear in `N`
    let side = [
        ny.scale(e.z).sub(&nz.scale(e.y), b)?,
        nz.scale(e.x).sub(&nx.scale(e.z), b)?,
        nx.scale(e.y).sub(&ny.scale(e.x), b)?,
    ];
    let off = dot_bounded(&side, &side, b)?;
    let [du3, dv3] = d;
    let along = if along_u { du3 } else { dv3 };
    let speed = dot_bounded(along, along, b)?;
    let x = tol * if along_u { h[1] } else { h[0] };
    let most = (off.f.max_coefficient() + off.err) * (1.0 + gamma(4));
    let least = speed.f.min_coefficient() - speed.err;
    Ok(off.is_finite() && speed.is_finite() && above(least, 0.0) && most <= x * x * least)
}

/// A cell of a patch: its rectangle of surface parameters, the patch's widths, its level of
/// quartering, and the derivatives on it of the surface at the requested strengths and, where
/// read, at strength 1 (both by the patch's unit parameters).
struct FoldCell {
    rect: [f64; 4],
    h: [f64; 2],
    level: usize,
    d: [Bounded3; 2],
    one: Option<[Bounded3; 2]>,
}

/// The quarter of the derivatives `d` ([`Bounded::quarter`]).
fn quarter(d: &[Bounded3; 2], upper_u: bool, upper_v: bool) -> [Bounded3; 2] {
    d.clone().map(|c| c.map(|x| x.quarter(upper_u, upper_v)))
}

impl FoldCell {
    fn quarters(&self) -> Vec<FoldCell> {
        let [u0, u1, v0, v1] = self.rect;
        let (um, vm) = ((u0 + u1) / 2.0, (v0 + v1) / 2.0);
        [(false, false), (true, false), (false, true), (true, true)]
            .into_iter()
            .map(|(hu, hv)| FoldCell {
                rect: [
                    if hu { um } else { u0 },
                    if hu { u1 } else { um },
                    if hv { vm } else { v0 },
                    if hv { v1 } else { vm },
                ],
                h: self.h,
                level: self.level + 1,
                d: quarter(&self.d, hu, hv),
                one: self.one.as_ref().map(|o| quarter(o, hu, hv)),
            })
            .collect()
    }
}

/// The first cells of `patches`, with the matching patches at strength 1 where given (the
/// same grid).
fn first_cells(patches: Vec<FoldPatch>, one: Option<Vec<FoldPatch>>) -> Step<Vec<FoldCell>> {
    let mut ones = one.map(Vec::into_iter);
    let mut out = Vec::new();
    for p in patches {
        let one = match ones.as_mut() {
            Some(it) => Some(
                it.next()
                    .ok_or_else(|| internal("the patches at strength 1"))?
                    .d,
            ),
            None => None,
        };
        let [u0, u1, v0, v1] = p.rect;
        out.push(FoldCell {
            rect: p.rect,
            h: [u1 - u0, v1 - v0],
            level: 0,
            d: p.d,
            one,
        });
    }
    Ok(out)
}

/// The two sorted knot vectors merged, each value as many times as the more of the two has it:
/// the least space that contains both.
fn merged_knots(a: &[f64], b: &[f64]) -> Vec<f64> {
    let (mut i, mut j, mut out) = (0, 0, Vec::new());
    loop {
        let next = match (a.get(i), b.get(j)) {
            (Some(&x), Some(&y)) => x.min(y),
            (Some(&x), None) => x,
            (None, Some(&y)) => y,
            (None, None) => break,
        };
        let count = |v: &[f64], k: usize| {
            v.get(k..)
                .map_or(0, |r| r.iter().take_while(|x| **x == next).count())
        };
        let (ca, cb) = (count(a, i), count(b, j));
        if ca + cb == 0 {
            break;
        }
        out.extend(std::iter::repeat_n(next, ca.max(cb)));
        i += ca;
        j += cb;
    }
    out
}

/// What the cells of [`check_folds`] showed.
enum FoldOutcome {
    /// Every cell is regular, or strength 1 is not shown regular there either.
    Regular,
    /// Cells where strength 1 is regular and the requested strengths are not shown to be,
    /// each with whether it folds there.
    Strength { cells: Vec<(FoldCell, bool)> },
    /// The work ran out first.
    Spent,
}

/// The checks' orientations, each with the least tolerance of its checks (the predicate that
/// refuses least).
fn orientations(checks: &[FoldCheck]) -> Vec<(bool, f64)> {
    let mut out: Vec<(bool, f64)> = Vec::new();
    for c in checks {
        match out.iter_mut().find(|o| o.0 == c.along_u) {
            Some(o) => o.1 = o.1.min(c.tol),
            None => out.push((c.along_u, c.tol)),
        }
    }
    out
}

/// The surface at strength 1 that [`check_folds`] compares with, from `at_one`'s step. A
/// refusal of strength 1's geometry leaves `first`'s strength not proved; a failed fit of the
/// spline space ([`NetworkSurfaceRefusal::FitFailed`]) is the cause and passes on with its
/// reason (#34253 review), as a failure of the kernel does.
fn compared_with(one: Step<Made>, first: &FoldCheck) -> Step<Made> {
    match one {
        Err(Stop::Refused(r)) if !matches!(r, NetworkSurfaceRefusal::FitFailed { .. }) => {
            refuse(NetworkSurfaceRefusal::StrengthNotProved {
                curve: first.curve,
                strength: first.strength,
                largest: 1.0,
            })
        }
        other => other,
    }
}

/// What [`first_cells_shown`] finds.
enum Shown {
    /// Every cell is regular for every orientation.
    Regular,
    /// A cell of the last level that is not shown to be: its rectangle of surface parameters.
    Not([f64; 4]),
    /// The work ran out first.
    Spent,
}

/// Whether the surface of `patches` is shown regular everywhere for the orientations `orients`:
/// each patch's cell is quartered, up to [`FOLD_LEVELS`] times, until it is.
fn first_cells_shown(
    work: &mut FoldWork,
    patches: Vec<FoldPatch>,
    orients: &[(bool, f64)],
) -> Step<Shown> {
    let b = Binomials::new();
    let mut stack = first_cells(patches, None)?;
    while let Some(cell) = stack.pop() {
        if !work.spend()? {
            return Ok(Shown::Spent);
        }
        match cell_sign(&cell.d, orients, cell.h, &b)? {
            FoldSign::Regular => {}
            _ if cell.level < FOLD_LEVELS => stack.extend(cell.quarters()),
            _ => return Ok(Shown::Not(cell.rect)),
        }
    }
    Ok(Shown::Regular)
}

/// A tangent strength above 1 that folds the built surface is refused (see the module
/// documentation for the derivation): [`NetworkSurfaceRefusal::StrengthFolds`] where the
/// surface is shown to fold at the requested strengths and to be regular at strength 1, with
/// the largest strength shown to fit; [`NetworkSurfaceRefusal::StrengthNotProved`] where
/// neither is shown, or the work ran out. `at_one` builds the surface with every strength at
/// 1, only when the requested surface is not shown regular everywhere. `extra` is the cells
/// the check may enclose beyond one per patch of each surface ([`FOLD_EXTRA_CELLS`]).
fn check_folds(
    k: &Kernel,
    made: &Made,
    at_one: &mut dyn FnMut() -> Step<Made>,
    extra: usize,
) -> Step<()> {
    let Some(first) = made.checks.first() else {
        return Ok(());
    };
    let orients = orientations(&made.checks);
    let b = Binomials::new();
    let mut work = FoldWork { k, left: extra };
    let not_proved = |c: &FoldCheck, largest: f64| {
        refuse(NetworkSurfaceRefusal::StrengthNotProved {
            curve: c.curve,
            strength: c.strength,
            largest,
        })
    };
    // At the requested strengths alone: a surface shown regular on every cell builds.
    let patches = fold_patches(&made.su, &made.sv, &made.net, 0.0)?;
    work.left = work.left.saturating_add(patches.len());
    match first_cells_shown(&mut work, patches, &orients)? {
        Shown::Regular => return Ok(()),
        Shown::Spent => return not_proved(first, 1.0),
        Shown::Not(_) => {}
    }
    // Against strength 1, both surfaces in one space so that their patches are the same.
    let one = compared_with(at_one(), first)?;
    let (Ok(cu), Ok(cv)) = (
        Space::new(
            made.su.degree(),
            merged_knots(made.su.knots(), one.su.knots()),
        ),
        Space::new(
            made.sv.degree(),
            merged_knots(made.sv.knots(), one.sv.knots()),
        ),
    ) else {
        return not_proved(first, 1.0);
    };
    // Boehm insertion: each insertion moves a coefficient by at most `8 u M` (`M` the net's
    // largest coordinate, which convex combinations keep) and carries its error in a convex
    // combination: at most `γ_{9 n}` of `M` after `n` insertions each way.
    let common = |m: &Made| -> Step<Vec<FoldPatch>> {
        let size = m.net.iter().flatten().fold(0.0f64, |a, c| {
            a.max(c.x.abs()).max(c.y.abs()).max(c.z.abs())
        });
        let inserted = cu.knots().len().saturating_sub(m.su.knots().len())
            + cv.knots().len().saturating_sub(m.sv.knots().len());
        let net = embed_net(&m.net, &m.su, &m.sv, &cu, &cv)?;
        fold_patches(&cu, &cv, &net, gamma(9 * inserted) * size)
    };
    let (Ok(at_sigma), Ok(at_one)) = (common(made), common(&one)) else {
        return not_proved(first, 1.0);
    };
    work.left = work.left.saturating_add(at_sigma.len());
    let mut stack = first_cells(at_sigma, Some(at_one))?;
    let mut cells: Vec<(FoldCell, bool)> = Vec::new();
    let outcome = loop {
        let Some(cell) = stack.pop() else {
            break if cells.is_empty() {
                FoldOutcome::Regular
            } else {
                FoldOutcome::Strength {
                    cells: std::mem::take(&mut cells),
                }
            };
        };
        if !work.spend()? {
            break FoldOutcome::Spent;
        }
        let sigma = cell_sign(&cell.d, &orients, cell.h, &b)?;
        if sigma == FoldSign::Regular {
            continue;
        }
        let one = match &cell.one {
            Some(o) => cell_sign(o, &orients, cell.h, &b)?,
            None => FoldSign::Open,
        };
        if one == FoldSign::Regular && (sigma == FoldSign::Folds || cell.level == FOLD_LEVELS) {
            cells.push((cell, sigma == FoldSign::Folds));
        } else if cell.level < FOLD_LEVELS {
            stack.extend(cell.quarters());
        }
        // else strength 1 is not shown regular on this last cell either: not the strength's
    };
    let cells = match outcome {
        FoldOutcome::Regular => return Ok(()),
        FoldOutcome::Spent => return not_proved(first, 1.0),
        FoldOutcome::Strength { cells } => cells,
    };
    let folds = cells.iter().any(|c| c.1);
    // The largest strength that fits: the surface at `1 + τ (σ − 1)` for every strength `σ` is
    // estimated as strength 1's plus `τ` times the change to the requested one, exact at both
    // ends (and for a loft of G1 curves, which is linear in the strengths). On the cells found
    // it is regular at τ = 0; bisection gives the largest τ shown regular on all of them.
    let (mut good, mut bad) = (0.0, 1.0);
    'bisect: for _ in 0..FOLD_BISECTIONS {
        let mid = (good + bad) / 2.0;
        let mut fits = true;
        'cells: for (cell, _) in &cells {
            let Some(one) = &cell.one else {
                fits = false;
                break;
            };
            let blend = |o: &Bounded, s: &Bounded| -> Result<Bounded> {
                o.add_scaled(&s.sub(o, &b)?, mid, &b)
            };
            let mut d = [one[0].clone(), one[1].clone()];
            for (slot, (o, s)) in d.iter_mut().zip(one.iter().zip(&cell.d)) {
                let [ox, oy, oz] = o;
                let [sx, sy, sz] = s;
                *slot = [blend(ox, sx)?, blend(oy, sy)?, blend(oz, sz)?];
            }
            let mut stack = vec![FoldCell {
                rect: cell.rect,
                h: cell.h,
                level: cell.level,
                d,
                one: None,
            }];
            while let Some(c) = stack.pop() {
                if !work.spend()? {
                    break 'bisect;
                }
                match cell_sign(&c.d, &orients, c.h, &b)? {
                    FoldSign::Regular => {}
                    _ if c.level < FOLD_LEVELS => stack.extend(c.quarters()),
                    _ => {
                        fits = false;
                        break 'cells;
                    }
                }
            }
        }
        if fits {
            good = mid;
        } else {
            bad = mid;
        }
    }
    // Named: the check nearest the cells that fold (all found, if none folds), across its
    // curve; the first of those as near.
    let gap = |c: &FoldCheck| {
        cells
            .iter()
            .filter(|(_, f)| *f == folds)
            .map(|(cell, _)| {
                let [u0, u1, v0, v1] = cell.rect;
                let (lo, hi) = if c.along_u { (v0, v1) } else { (u0, u1) };
                let line = c.end as f64;
                (lo - line).abs().min((hi - line).abs())
            })
            .fold(f64::INFINITY, f64::min)
    };
    let named = made
        .checks
        .iter()
        .fold(first, |n, c| if gap(c) < gap(n) { c } else { n });
    let largest = 1.0 + good * (named.strength - 1.0);
    if folds {
        refuse(NetworkSurfaceRefusal::StrengthFolds {
            curve: named.curve,
            strength: named.strength,
            largest,
        })
    } else {
        not_proved(named, largest)
    }
}

/// `true` when `xs` increase strictly, `false` when they decrease strictly, `None` otherwise.
fn direction(xs: &[f64]) -> Option<bool> {
    let gap = 1e-9;
    let pairs = || {
        xs.windows(2).filter_map(|w| match w {
            [a, b] => Some((*a, *b)),
            _ => None,
        })
    };
    if pairs().all(|(a, b)| b - a > gap) {
        Some(true)
    } else if pairs().all(|(a, b)| a - b > gap) {
        Some(false)
    } else {
        None
    }
}

/// Each ring's seam ([`Network::closed`]), before the rings are ordered: with curves across,
/// where the first of them (as the caller gave them) crosses it, its crossings then measured
/// round it from there (that one at 0); with none, the first ring's own start, and on each ring
/// after it the point nearest the seam of the one before (a loft of rings corresponds them by
/// arc length from their seams).
fn seams(us: &mut [Track], x: &mut [Vec<Crossing>], nv: usize) -> Step<()> {
    if nv >= 1 {
        for (t, row) in us.iter_mut().zip(x.iter_mut()) {
            if t.point {
                continue;
            }
            let off = row.first().map_or(0.0, |c| c.s);
            t.offset = off;
            for c in row.iter_mut() {
                c.s = (c.s - off).rem_euclid(1.0);
            }
            if let Some(c) = row.first_mut() {
                c.s = 0.0;
            }
        }
        return Ok(());
    }
    let mut prev: Option<Vec3> = None;
    for t in us.iter_mut().filter(|t| !t.point) {
        if let Some(p) = prev {
            t.offset = nearest_on_ring(t, p)?;
        }
        prev = Some(t.point(0.0)?);
    }
    Ok(())
}

/// Where on the ring `t` (as given: not yet turned or flipped) the point nearest `p` is, as
/// normalised arc length: the nearest sample of its table, then golden-section search over the
/// cells either side of it (the distance is unimodal there once the cells are small against
/// the ring's curvature, as the table's are).
fn nearest_on_ring(t: &mut Track, p: Vec3) -> Step<f64> {
    let pts = t.polyline();
    let k = (0..pts.len())
        .min_by(|a, b| {
            let d = |i: usize| pts.get(i).map_or(f64::INFINITY, |q| q.distance(p));
            d(*a).total_cmp(&d(*b))
        })
        .unwrap_or(0);
    let cell =
        t.s.windows(2)
            .filter_map(|w| match w {
                [a, b] => Some(b - a),
                _ => None,
            })
            .fold(0.0, f64::max);
    let mid = t.sample_s(k);
    let (mut lo, mut hi) = (mid - cell, mid + cell);
    let g = 0.5 * (5f64.sqrt() - 1.0);
    for _ in 0..80 {
        let (a, b) = (hi - g * (hi - lo), lo + g * (hi - lo));
        // the ring wraps, so a parameter past either end is read round it
        if t.point(a)?.distance(p) < t.point(b)?.distance(p) {
            hi = b;
        } else {
            lo = a;
        }
    }
    Ok((0.5 * (lo + hi)).rem_euclid(1.0))
}

/// The crossings `x` with the two directions exchanged: `x[i][j]` at `[j][i]`, each read along
/// the other curve first, so that what is done to the u-curves and their rows can be done to the
/// v-curves and their columns.
fn crossed_over(x: &[Vec<Crossing>]) -> Vec<Vec<Crossing>> {
    let count = x.first().map_or(0, Vec::len);
    (0..count)
        .map(|j| {
            x.iter()
                .filter_map(|row| row.get(j))
                .map(|c| Crossing {
                    s: c.r,
                    r: c.s,
                    at: c.at,
                })
                .collect()
        })
        .collect()
}

/// Which way round each ring of `ts` runs, with `across` curves across it, in their order round
/// the first ring. A ring's crossings `x` run from its seam (the first curve across, at 0) round
/// it: three or more give its direction, and are refused in another order; fewer do not
/// ([`ring_directions`], and [`ring_ways`] in a network closed both ways).
fn ring_senses(ts: &mut [Track], x: &mut [Vec<Crossing>], across: usize) -> Step<()> {
    if across < 3 {
        return ring_directions(ts, x);
    }
    for (t, row) in ts.iter_mut().zip(x.iter_mut()).filter(|(t, _)| !t.point) {
        let ss: Vec<f64> = row.iter().skip(1).map(|c| c.s).collect();
        match direction(&ss) {
            Some(true) => {}
            Some(false) => flip_ring(t, row),
            None => return refuse(NetworkSurfaceRefusal::OutOfOrder { curve: t.id }),
        }
    }
    Ok(())
}

/// Turn the ring `t` round the other way about its seam, with its crossings `row` (its seam's,
/// first, stays at 0).
fn flip_ring(t: &mut Track, row: &mut [Crossing]) {
    t.flipped = !t.flipped;
    for c in row.iter_mut().skip(1) {
        c.s = 1.0 - c.s;
    }
}

/// Turns round the rings `turned` of `ts`, by index, with their crossings ([`flip_ring`]).
fn turn_rings(ts: &mut [Track], x: &mut [Vec<Crossing>], turned: &[usize]) {
    for (i, (t, row)) in ts.iter_mut().zip(x.iter_mut()).enumerate() {
        if turned.contains(&i) {
            flip_ring(t, row);
        }
    }
}

/// A way the closed curves of one direction may run round: the ones turned round against how they
/// now run, by index, and how much less the curves agree that way than in the likeliest one.
#[derive(Clone, Debug, Default, PartialEq)]
struct RingWay {
    loss: f64,
    turned: Vec<usize>,
}

/// The likeliest ways round of the curves `ts` of a network closed both ways that two curves
/// cross, at the crossings `x`: at most [`RING_WAYS`], the likeliest first.
///
/// How far two neighbours agree to run the same way is [`runs_alike`], positive where they do. Of
/// a way, the sum of it over the pairs of neighbours all the way round counts, a pair that runs
/// opposite ways taken with its sign turned. Each curve after the first is turned to agree with
/// the one before it. Only the last pair, back to the first, can then disagree; any other way
/// turns a run of the curves between two pairs, and loses twice what those two give. So the
/// likeliest way is found with no regard to which curve is the first.
fn ring_ways(ts: &mut [Track], x: &[Vec<Crossing>]) -> Step<Vec<RingWay>> {
    let n = ts.len();
    let mut turned = vec![false; n];
    let mut agree = Vec::new();
    let mut way = false;
    for i in 0..n {
        let next = if i + 1 < n { i + 1 } else { 0 };
        let alike = runs_alike(ts, x, i, next)?;
        if next == 0 {
            // back to the first, which is not turned
            agree.push(if way { -alike } else { alike });
        } else {
            way ^= alike < 0.0;
            agree.push(alike.abs());
            if let Some(slot) = turned.get_mut(next) {
                *slot = way;
            }
        }
    }
    // the run turned: the curves after the first of the two pairs, to the second's
    let mut runs: Vec<(f64, [usize; 2])> = vec![(0.0, [0, 0])];
    for (i, a) in agree.iter().enumerate() {
        for (j, b) in agree.iter().enumerate().skip(i + 1) {
            runs.push((2.0 * (a + b), [i, j]));
        }
    }
    runs.sort_by(|a, b| a.0.total_cmp(&b.0));
    runs.truncate(RING_WAYS);
    let least = runs.first().map_or(0.0, |r| r.0);
    Ok(runs
        .into_iter()
        .map(|(loss, [from, to])| RingWay {
            loss: loss - least,
            turned: turned
                .iter()
                .enumerate()
                .filter(|(i, t)| **t != (*i > from && *i <= to))
                .map(|(i, _)| i)
                .collect(),
        })
        .collect())
}

/// How far the closed curves `i` and `j` of `ts` agree that they run the same way round, from -2
/// (they run opposite ways) to 2: the sum of two shares, each from -1 to 1 and neither hanging on
/// which of the two curves across is the seam, nor on which of `i` and `j` comes first.
///
/// - Where the second curve across crosses them, at `a` and `b` of the way round from the first:
///   on two sections alike of a ring `a` is `b` if they run the same way and `1 - b` if they don't.
///   It tells nothing where both are halfway.
/// - How near they run, over points the same way on from a crossing both have, from either
///   crossing. That tells two long curves beside each other, and little of two sections on
///   opposite sides of the ring.
fn runs_alike(ts: &mut [Track], x: &[Vec<Crossing>], i: usize, j: usize) -> Step<f64> {
    const SAMPLES: u32 = 32;
    let (a, b) = (cross_at(x, i, 1)?.s, cross_at(x, j, 1)?.s);
    let place = (1.0 - a - b).abs() - (a - b).abs();
    let (mut same, mut other) = (0.0, 0.0);
    for (a, b) in [(0.0, 0.0), (a, b)] {
        for k in 0..SAMPLES {
            let on = f64::from(k) / f64::from(SAMPLES);
            let p = track(ts, i)?.point(a + on)?;
            let t = track(ts, j)?;
            same += t.point(b + on)?.distance(p);
            other += t.point(b - on)?.distance(p);
        }
    }
    let sum: f64 = same + other;
    let near = if sum > 0.0 { (other - same) / sum } else { 0.0 };
    Ok(place + near)
}

/// With fewer than three curves across, which way round each ring of a tube runs is not read from
/// its crossings (two crossings, or one, are in order either way): each runs the way of the one
/// before it, the way whose points at the same arc length from their seams are nearer (the
/// rule an open loft's curves follow at their ends, taken all round).
fn ring_directions(us: &mut [Track], x: &mut [Vec<Crossing>]) -> Step<()> {
    const SAMPLES: u32 = 32;
    let mut prev: Option<usize> = None;
    for i in 0..us.len() {
        if track(us, i)?.point {
            continue;
        }
        if let Some(j) = prev {
            let (mut same, mut other) = (0.0, 0.0);
            for k in 0..SAMPLES {
                let s = f64::from(k) / f64::from(SAMPLES);
                let q = track(us, j)?.point(s)?;
                let t = track(us, i)?;
                same += t.point(s)?.distance(q);
                other += t.point(1.0 - s)?.distance(q);
            }
            if other < same {
                let row = x.get_mut(i).ok_or_else(|| internal("a ring's crossings"))?;
                flip_ring(track(us, i)?, row);
            }
        }
        prev = Some(i);
    }
    Ok(())
}

fn reorder<T>(items: Vec<T>, order: &[usize]) -> Vec<T> {
    let mut slots: Vec<Option<T>> = items.into_iter().map(Some).collect();
    order
        .iter()
        .filter_map(|&k| slots.get_mut(k).and_then(Option::take))
        .collect()
}

fn transpose(m: &[Vec<Vec3>]) -> Vec<Vec<Vec3>> {
    let cols = m.first().map_or(0, Vec::len);
    (0..cols)
        .map(|c| {
            m.iter()
                .map(|row| row.get(c).copied().unwrap_or(Vec3::ZERO))
                .collect()
        })
        .collect()
}

/// The network parameters of each curve's joints. A curve's derivatives may jump at a joint (a
/// natural cubic's third derivative does at each of its fit points), and a cubic spline follows
/// such a jump only where it has a knot: without one there it converges slowly, and a curve that
/// bends tightly at a joint can't be fitted within the tolerance at all.
///
/// On a ring, a joint within `cross` (along the ring) of its seam or of a crossing is taken at
/// it, as two points that close are one crossing. A ring's seam and its crossings are located
/// points: a seam found as the point nearest another ring's lies on a flat minimum of the
/// distance, read only to about `√(2ε)` of that distance over the ring's length (5e-9 of a
/// R10 ring for rings 20 apart), so a joint at the seam or at a crossing (a sketch circle's
/// quarter points, where lines cross it at 0°, 90°, ...) came out a few 1e-9 beside it, a
/// second break that close: a fitting space no interpolation solves (#34061). Moving a break
/// changes no checked value, since the fit is held to its tolerance wherever its breaks are.
///
/// A joint within `cross` of one of an earlier ring's is taken at that one for the same reason:
/// two sketch circles lofted with no lines across have their quarter points as far apart as the
/// second's seam was read, two breaks closer than a surface can tell knots apart
/// ([`EFF_ZERO_PARAM`]). The surface made of the fit had them moved, so it was not the surface
/// the fit was checked on, and the larger the rings the finer the fit cut the span between them:
/// from a radius of about 950 (rings 20 apart) the surface could not be proved, or was no valid
/// spline (tangency-labs/solidcraft#35147 review).
fn joint_breaks(tracks: &[Track], places: &[Placement], cross: f64) -> Vec<Vec<f64>> {
    // the network parameters of the joints of the rings before
    let mut placed: Vec<f64> = Vec::new();
    tracks
        .iter()
        .zip(places)
        .map(|(t, p)| {
            let located: Vec<(f64, f64)> = if t.closed && t.length > 0.0 {
                [0.0, 1.0]
                    .into_iter()
                    .chain(p.at.iter().copied())
                    .chain(placed.iter().copied())
                    .map(|x| (x, p.map.eval(x)[0]))
                    .collect()
            } else {
                Vec::new()
            };
            // along the ring, and never closer than a surface's knots are told apart
            let reach = cross.max(EFF_ZERO_PARAM * t.length);
            let breaks: Vec<f64> = t
                .joint_params()
                .into_iter()
                .map(|s| {
                    located
                        .iter()
                        .filter(|(_, at)| (s - at).abs() * t.length <= reach)
                        .min_by(|a, b| (s - a.1).abs().total_cmp(&(s - b.1).abs()))
                        .map_or_else(|| p.param_of(s), |(x, _)| *x)
                })
                .collect();
            if t.closed {
                placed.extend(&breaks);
            }
            breaks
        })
        .collect()
}

/// `b` sorted, breaks closer than [`BREAK_GAP`] taken as one. A break that is one of the knots
/// `knots` to that gap becomes that knot: the interpolant's surface is embedded in the fitting
/// space, which must have its knots to the last bit, and a knot that averages parameters is a
/// rounding off the parameter it equals (three curves at 0, ½ and 1). Two breaks on either side of
/// a knot can be farther than the gap from each other and are that one knot all the same.
fn sorted_breaks(mut b: Vec<f64>, knots: &[f64]) -> Vec<f64> {
    b.retain(|x| x.is_finite() && (0.0..=1.0).contains(x));
    b.sort_by(f64::total_cmp);
    b.dedup_by(|a, b| (*a - *b).abs() < BREAK_GAP);
    for x in &mut b {
        let off = |k: &f64| (*k - *x).abs();
        let near = knots.iter().min_by(|p, q| off(p).total_cmp(&off(q)));
        if let Some(&k) = near.filter(|k| off(k) < BREAK_GAP) {
            *x = k;
        }
    }
    b.dedup();
    b
}

/// [`network_params`] of curves that are `closed` or not: round closed ones and back to their
/// seam, the first curve across is crossed again at 1, and the parameters are those before it.
fn direction_params(
    mut rows: Vec<Vec<f64>>,
    count: usize,
    across: &[CurveId],
    closed: bool,
) -> Step<Vec<f64>> {
    if !closed || count == 0 {
        return network_params(&rows, count, across);
    }
    for r in &mut rows {
        r.push(1.0);
    }
    let mut round = network_params(&rows, count + 1, across)?;
    round.pop();
    Ok(round)
}

/// The network parameters of the crossings along one direction: `rows[i][j]` is where curve `j`
/// of the other direction crosses curve `i` (arc length). With two crossings or more each curve
/// runs from its first to its last crossing; the parameters are the relative positions,
/// averaged over the curves. With one, it is its mean position along the whole curves, or the
/// end itself where it crosses each curve at that end (to rounding); one crossing curve at the
/// start of some curves and the end of others (`across`, the curves of the other direction,
/// names it) can't line them up, and is refused.
fn network_params(rows: &[Vec<f64>], count: usize, across: &[CurveId]) -> Step<Vec<f64>> {
    let n = rows.len().max(1) as f64;
    match count {
        0 => Ok(Vec::new()),
        1 => {
            let firsts: Vec<f64> = rows.iter().filter_map(|r| r.first().copied()).collect();
            let at_end = |x: f64| x <= 1e-9 || x >= 1.0 - 1e-9;
            let all_at_ends = firsts.iter().all(|x| at_end(*x));
            if firsts.iter().any(|x| at_end(*x)) && !all_at_ends {
                return refuse(NetworkSurfaceRefusal::CrossEndAndPartway);
            }
            // At the start of one and the end of another: their mean, 0.5, is no crossing, and
            // placing each curve through it would put the crossing curve at their middles.
            if all_at_ends && firsts.iter().any(|x| *x < 0.5) && firsts.iter().any(|x| *x > 0.5) {
                let curve = across
                    .first()
                    .copied()
                    .ok_or_else(|| internal("a crossing without its curve"))?;
                return refuse(NetworkSurfaceRefusal::CrossOppositeEnds { curve });
            }
            // Crossings at an end to rounding are at that end: their mean a hair inside it
            // would be a knot that close to the surface's edge (solidcraft#17053).
            if all_at_ends {
                let end = if firsts.iter().all(|x| *x < 0.5) {
                    0.0
                } else {
                    1.0
                };
                return Ok(vec![end]);
            }
            Ok(vec![firsts.iter().sum::<f64>() / n])
        }
        _ => {
            let mut out = vec![0.0; count];
            for r in rows {
                let (Some(&a), Some(&b)) = (r.first(), r.last()) else {
                    return Err(internal("a curve without crossings"));
                };
                if !gt(b - a, 1e-12) {
                    return refuse(NetworkSurfaceRefusal::CrossOutOfOrder);
                }
                for (o, x) in out.iter_mut().zip(r) {
                    *o += (x - a) / (b - a) / n;
                }
            }
            if let Some(first) = out.first_mut() {
                *first = 0.0;
            }
            if let Some(last) = out.last_mut() {
                *last = 1.0;
            }
            if out.windows(2).any(|w| !matches!(w, [a, b] if b - a > 1e-9)) {
                return refuse(NetworkSurfaceRefusal::SamePlace);
            }
            Ok(out)
        }
    }
}

/// Lofting parameters of curves in one direction only: cumulative mean distances between
/// neighbouring curves, from 0 to 1.
fn chord_params(us: &mut [Track]) -> Step<Vec<f64>> {
    let mut out = vec![0.0];
    let mut acc = 0.0;
    for i in 1..us.len() {
        let mut d = 0.0;
        for k in 0..=32 {
            let s = f64::from(k) / 32.0;
            let p = track(us, i - 1)?.point(s)?;
            let q = track(us, i)?.point(s)?;
            d += p.distance(q) / 33.0;
        }
        if !gt(d, 1e-9) {
            let (a, b) = (track(us, i - 1)?.id, track(us, i)?.id);
            return refuse(NetworkSurfaceRefusal::OnEachOther { a, b });
        }
        acc += d;
        out.push(acc);
    }
    Ok(out.into_iter().map(|x| x / acc).collect())
}

/// The nodes `(network parameter, arc length)` a curve is placed through: its crossings, and
/// with fewer than two the curve's ends at 0 and 1 (a crossing at an end standing for that end).
fn place_nodes(cross: &[(f64, f64, Vec3)], count: usize) -> Vec<(f64, f64)> {
    if count >= 2 {
        return cross.iter().map(|c| (c.0, c.1)).collect();
    }
    let mut nodes = vec![(0.0, 0.0)];
    if let Some(&(x, s, _)) = cross.first() {
        if x > 1e-9 && x < 1.0 - 1e-9 && s > 1e-9 && s < 1.0 - 1e-9 {
            nodes.push((x, s));
        }
    }
    nodes.push((1.0, 1.0));
    nodes
}

/// The tensor surface of a net of control points (`net[a][b]`: a along u).
fn surface(su: &Space, sv: &Space, net: &[Vec<Vec3>]) -> Step<BSplineSurface> {
    let (nu, nv) = (su.count(), sv.count());
    if net.len() != nu || net.iter().any(|c| c.len() != nv) {
        return Err(internal("a control net of the wrong size"));
    }
    let rows: Vec<Vec<CPoint>> = net
        .iter()
        .map(|col| col.iter().copied().map(CPoint::from_point).collect())
        .collect();
    let s = Surface::new(
        rows,
        su.degree(),
        sv.degree(),
        su.knots().to_vec(),
        sv.knots().to_vec(),
    )?;
    Ok(BSplineSurface::from_gw_nurb(&s))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::CancelToken;

    /// A curve given by a function of its parameter.
    struct F<G: FnMut(f64) -> Vec3>(G);
    impl<G: FnMut(f64) -> Vec3> NetCurve for F<G> {
        fn point(&mut self, t: f64) -> Option<Vec3> {
            Some((self.0)(t))
        }
    }

    fn curve<'a>(f: impl FnMut(f64) -> Vec3 + 'a) -> NetworkCurve<'a> {
        NetworkCurve {
            curve: Box::new(F(f)),
            condition: None,
        }
    }

    fn lerp(a: Vec3, b: Vec3, t: f64) -> Vec3 {
        a + (b - a) * t
    }

    fn line<'a>(a: Vec3, b: Vec3) -> NetworkCurve<'a> {
        curve(move |t| lerp(a, b, t))
    }

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    fn u_id(index: usize) -> CurveId {
        CurveId {
            family: Family::U,
            index,
        }
    }

    fn v_id(index: usize) -> CurveId {
        CurveId {
            family: Family::V,
            index,
        }
    }

    const TOL: Tolerances = Tolerances {
        cross: 1e-3,
        fit: 1e-5,
    };

    fn built(u: Vec<NetworkCurve>, vs: Vec<NetworkCurve>) -> Surface {
        let s = network_surface(&Kernel::default(), u, vs, TOL)
            .unwrap()
            .unwrap();
        s.nurb.as_ref().unwrap().clone()
    }

    fn refused(u: Vec<NetworkCurve>, vs: Vec<NetworkCurve>) -> NetworkSurfaceRefusal {
        network_surface(&Kernel::default(), u, vs, TOL)
            .unwrap()
            .unwrap_err()
    }

    fn eval(s: &Surface, u: f64, w: f64) -> Vec3 {
        s.eval(u, w, Side::Left, Side::Left).unwrap()
    }

    fn domain(s: &Surface) -> ([f64; 2], [f64; 2]) {
        let r = s.parameter_bounds();
        ([r.ul, r.ur], [r.vb, r.vt])
    }

    fn grid(s: &Surface, n: usize) -> Vec<Vec3> {
        let (du, dv) = domain(s);
        let mut out = Vec::new();
        for i in 0..=n {
            for j in 0..=n {
                let (a, b) = (
                    du[0] + (du[1] - du[0]) * i as f64 / n as f64,
                    dv[0] + (dv[1] - dv[0]) * j as f64 / n as f64,
                );
                out.push(eval(s, a, b));
            }
        }
        out
    }

    /// Distance from `p` to the polyline of `f` sampled finely.
    fn dist_to(p: Vec3, f: &dyn Fn(f64) -> Vec3) -> f64 {
        (0..2000)
            .map(|k| dist_to_segment(p, f(f64::from(k) / 2000.0), f(f64::from(k + 1) / 2000.0)))
            .fold(f64::INFINITY, f64::min)
    }

    /// The bilinearly blended Coons patch of four straight lines reproduces the hyperbolic
    /// paraboloid z = x·y they bound, exactly; four coplanar curves (two arcs, two lines) give a
    /// patch in their plane.
    #[test]
    fn coons_patch_reproduces_a_hyperbolic_paraboloid_and_a_plane() {
        let p = |x: f64, y: f64| v(x, y, x * y);
        let s = built(
            vec![
                line(p(0.0, 0.0), p(4.0, 0.0)),
                line(p(0.0, 3.0), p(4.0, 3.0)),
            ],
            vec![
                line(p(0.0, 0.0), p(0.0, 3.0)),
                line(p(4.0, 3.0), p(4.0, 0.0)),
            ],
        );
        for q in grid(&s, 20) {
            assert!(
                (q.z - q.x * q.y).abs() < 1e-9,
                "{q:?} off z = xy by {}",
                q.z - q.x * q.y
            );
        }
        assert!(
            eval(&s, 0.5, 0.5).distance(p(2.0, 1.5)) < 1e-9,
            "the middle of the patch"
        );
        // A plane z = 0.3x + 0.2y + 1 bounded by two arcs bulging out and two lines.
        let on = |x: f64, y: f64| v(x, y, 0.3 * x + 0.2 * y + 1.0);
        let arc = |y: f64, sign: f64| {
            move |t: f64| {
                on(
                    10.0 * t,
                    y + sign * 2.0 * det::sin(std::f64::consts::PI * t),
                )
            }
        };
        let s = built(
            vec![curve(arc(0.0, -1.0)), curve(arc(8.0, 1.0))],
            vec![
                line(on(0.0, 0.0), on(0.0, 8.0)),
                line(on(10.0, 0.0), on(10.0, 8.0)),
            ],
        );
        for q in grid(&s, 20) {
            assert!(
                (q.z - (0.3 * q.x + 0.2 * q.y + 1.0)).abs() < 1e-9,
                "{q:?} off the plane"
            );
        }
    }

    /// #29082: a network takes up to [`MAX_NETWORK_CURVES`] (64) curves in one direction. Sixty-four
    /// sections of the smooth surface z = 0.05x² − 0.03y² + 0.02xy, between two of its v-curves,
    /// build a surface that follows it; a 65th section is refused as too many.
    #[test]
    fn sixty_four_sections_one_way_build_and_a_65th_is_refused() {
        let z = |x: f64, y: f64| 0.05 * x * x - 0.03 * y * y + 0.02 * x * y;
        let ucurve = |y: f64| move |t: f64| v(10.0 * t, y, z(10.0 * t, y));
        let vcurve = |x: f64| move |t: f64| v(x, 8.0 * t, z(x, 8.0 * t));
        let sections = |n: usize| {
            (0..n)
                .map(|j| curve(ucurve(8.0 * j as f64 / (n - 1) as f64)))
                .collect::<Vec<_>>()
        };
        let sides = || vec![curve(vcurve(10.0)), curve(vcurve(0.0))];
        assert_eq!(MAX_NETWORK_CURVES, 64);
        let s = built(sections(64), sides());
        let worst = grid(&s, 20)
            .into_iter()
            .map(|q| (q.z - z(q.x, q.y)).abs())
            .fold(0.0, f64::max);
        assert!(worst < 1e-4, "the surface leaves z(x, y) by {worst}");
        assert!(matches!(
            refused(sections(65), sides()),
            NetworkSurfaceRefusal::TooManyCurves
        ));
    }

    /// Area of a surface over its whole domain: `|S_u × S_v|` by central differences on an n × n grid
    /// of cell centres.
    fn area(s: &Surface, n: usize) -> f64 {
        let (du, dv) = domain(s);
        let (hu, hv) = ((du[1] - du[0]) / n as f64, (dv[1] - dv[0]) / n as f64);
        let mut a = 0.0;
        for i in 0..n {
            for j in 0..n {
                let (x, y) = (du[0] + hu * (i as f64 + 0.5), dv[0] + hv * (j as f64 + 0.5));
                let su = (eval(s, x + hu * 0.25, y) - eval(s, x - hu * 0.25, y)) / (hu * 0.5);
                let sv = (eval(s, x, y + hv * 0.25) - eval(s, x, y - hv * 0.25)) / (hv * 0.5);
                a += su.cross(sv).length() * hu * hv;
            }
        }
        a
    }

    /// A ring of radius `r` at height `z` about the z-axis, from angle `a0`, turning `turn`
    /// (+1 counter-clockwise, -1 clockwise) once round.
    fn ring<'a>(r: f64, z: f64, a0: f64, turn: f64) -> NetworkCurve<'a> {
        curve(move |t| {
            let a = a0 + turn * std::f64::consts::TAU * t;
            v(r * det::cos(a), r * det::sin(a), z)
        })
    }

    /// The straight lines from the ring of radius `r0` at 0 to the one of `r1` at `h`, at the
    /// angles `deg` (degrees).
    fn generators<'a>(r0: f64, r1: f64, h: f64, deg: &[f64]) -> Vec<NetworkCurve<'a>> {
        deg.iter()
            .map(|d| {
                let a = d.to_radians();
                line(
                    v(r0 * det::cos(a), r0 * det::sin(a), 0.0),
                    v(r1 * det::cos(a), r1 * det::sin(a), h),
                )
            })
            .collect()
    }

    /// The surface's distance from the frustum (cone, or cylinder for `r0 = r1`) between the
    /// rings of radius `r0` at 0 and `r1` at `h` about the z-axis, worst on a 64 × 64 grid: at
    /// height `z` the frustum's radius is `r0 + (r1 − r0) z / h`, and a point's distance from
    /// it is at most its radial miss there (exact for the cylinder; the cone's slant only
    /// shortens it by the cosine of its half-angle), and its height must stay within `[0, h]`.
    fn off_frustum(s: &Surface, r0: f64, r1: f64, h: f64) -> f64 {
        let mut worst = 0.0f64;
        for p in grid(s, 64) {
            let want = r0 + (r1 - r0) * p.z / h;
            worst = worst.max((det::hypot(p.x, p.y) - want).abs());
            worst = worst.max((-p.z).max(p.z - h).max(0.0));
        }
        worst
    }

    /// How far the derivatives of order `order` at the two ends of a closed direction, one of them
    /// `x`, may lie apart by rounding: 1e-9 of their size, and for the second at least 16 ulps of
    /// the point `at` times `6 / h²`, with `h` the shorter of the knot spans at the ends. That is
    /// the factor by which a cubic's second derivative takes up a change of a control point. Spans
    /// of 8e-4, where a curve starts near a crossing, make 6 ulps of the points 1.1e-9 of it.
    fn seam_rounding(order: usize, x: Vec3, at: Vec3, knots: &[f64]) -> f64 {
        let near = 1e-9 * (1.0 + x.length());
        if order < 2 {
            return near;
        }
        let spans = || {
            knots
                .windows(2)
                .map(|w| w[1] - w[0])
                .filter(|span| *span > 0.0)
        };
        let h = spans().next().unwrap().min(spans().next_back().unwrap());
        near.max(16.0 * f64::EPSILON * at.length() * 6.0 / (h * h))
    }

    /// The surface closes on itself across its seam in u: its first and last columns are one
    /// curve, and its first and second u-derivatives agree there (a periodic C2 cubic), at
    /// eleven heights, to rounding ([`seam_rounding`]).
    fn closes_round_in_u(s: &Surface) {
        let (du, dv) = domain(s);
        for k in 0..=10 {
            let w = dv[0] + (dv[1] - dv[0]) * f64::from(k) / 10.0;
            let at =
                |u: f64, upper: bool| s.derivs(u, w, Side::Left, Side::Left, upper, 2, 0).unwrap();
            let (a, b) = (at(du[0], false), at(du[1], true));
            for order in 0..=2 {
                let (x, y) = (a[order][0], b[order][0]);
                assert!(
                    x.distance(y) <= seam_rounding(order, x, a[0][0], s.u_knots()),
                    "order {order} at v = {w}: {x:?} against {y:?}"
                );
            }
        }
    }

    /// The issue's tube (#34061): rings of radius 10 at z = 0 and z = 20 and four straight lines
    /// on the cylinder joining them at 0°, 90°, 180° and 270°. Every curve lies on the cylinder,
    /// and the lines are linear in v as the two-ring skin is, so the Gordon surface is the skin
    /// of the two rings: the cylinder itself, to the fit (1e-5 here). Its area is the lateral
    /// area 2π r h = 2π · 10 · 20 = 1256.637 mm²: the rings are read by arc length from seams on
    /// the first line, so the parametrisation's speed is constant and the midpoint rule of
    /// [`area`] is exact but for the fit, which moves the radius, and the area with it, by a
    /// relative 1e-6 at most. The seam closes with the surface's slope and curvature, so the
    /// curvature does not jump across any curve of the network: every one is on simple knots
    /// of the cubic in u, and the seam's knot is one of them. The first line is the seam
    /// whichever of the rings' points it crosses, here each ring's own start at 0°.
    #[test]
    fn rings_and_lines_on_a_cylinder_build_the_cylinder_closed_round() {
        let s = built(
            vec![ring(10.0, 0.0, 0.0, 1.0), ring(10.0, 20.0, 0.0, 1.0)],
            generators(10.0, 10.0, 20.0, &[0.0, 90.0, 180.0, 270.0]),
        );
        assert!(off_frustum(&s, 10.0, 10.0, 20.0) < 2e-5);
        let want = std::f64::consts::TAU * 10.0 * 20.0;
        assert!(
            (area(&s, 128) - want).abs() < 1e-4 * want,
            "{}",
            area(&s, 128)
        );
        closes_round_in_u(&s);
        // the seam on the first line, at 90°, wherever the rings start (here at 45° and -100°,
        // the second running clockwise): the same cylinder
        let s = built(
            vec![ring(10.0, 0.0, 0.785, 1.0), ring(10.0, 20.0, -1.745, -1.0)],
            generators(10.0, 10.0, 20.0, &[90.0, 0.0, 180.0, 270.0]),
        );
        assert!(off_frustum(&s, 10.0, 10.0, 20.0) < 2e-5);
        assert!((eval(&s, domain(&s).0[0], 0.5) - v(0.0, 10.0, 10.0)).length() < 2e-5);
        closes_round_in_u(&s);
    }

    /// The sides are the curves the network placed there, not the first and last given. Rings
    /// of radius 10 at z = 0, 20 and 10 (given out of order) with lines across at 0°, 90°, 180°
    /// and 270°: the tube runs from the first ring given to the second (the third lies inside,
    /// at z = 10), its seam the first line. The same lines given as the u-curves, with the rings
    /// across: the rings are put in u, so the ends are the same rings, named in their own
    /// family. An open Coons patch keeps its order: its sides are its four curves. A loft of
    /// rings names no curve across. Two lines with one line across: across their ends (x = 0),
    /// it is a side; partway (x = 4), it lies inside, and no curve across is a side.
    #[test]
    fn the_sides_are_the_curves_placed_there() {
        let sides = |u: Vec<NetworkCurve>, vs: Vec<NetworkCurve>| {
            network_surface_with_sides(&Kernel::default(), u, vs, TOL)
                .unwrap()
                .unwrap()
                .1
        };
        let rings = || {
            vec![
                ring(10.0, 0.0, 0.0, 1.0),
                ring(10.0, 20.0, 0.0, 1.0),
                ring(10.0, 10.0, 0.0, 1.0),
            ]
        };
        let lines = || generators(10.0, 10.0, 20.0, &[0.0, 90.0, 180.0, 270.0]);
        assert_eq!(
            sides(rings(), lines()),
            NetworkSides {
                closed: [true, false],
                widest: None,
                u_ends: [u_id(0), u_id(1)],
                v_ends: Some([v_id(0), v_id(0)]),
            }
        );
        assert_eq!(
            sides(lines(), rings()),
            NetworkSides {
                closed: [true, false],
                widest: None,
                u_ends: [v_id(0), v_id(1)],
                v_ends: Some([u_id(0), u_id(0)]),
            }
        );
        let open = sides(
            vec![
                line(v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0)),
                line(v(0.0, 10.0, 0.0), v(10.0, 10.0, 0.0)),
            ],
            vec![
                line(v(0.0, 0.0, 0.0), v(0.0, 10.0, 0.0)),
                line(v(10.0, 0.0, 0.0), v(10.0, 10.0, 0.0)),
            ],
        );
        assert_eq!(
            open,
            NetworkSides {
                closed: [false; 2],
                widest: None,
                u_ends: [u_id(0), u_id(1)],
                v_ends: Some([v_id(0), v_id(1)]),
            }
        );
        for (x, v_ends) in [(0.0, Some([v_id(0), v_id(0)])), (4.0, None)] {
            let one = sides(
                vec![
                    line(v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0)),
                    line(v(0.0, 10.0, 0.0), v(10.0, 10.0, 0.0)),
                ],
                vec![line(v(x, 0.0, 0.0), v(x, 10.0, 0.0))],
            );
            assert_eq!(
                one,
                NetworkSides {
                    closed: [false; 2],
                    widest: None,
                    u_ends: [u_id(0), u_id(1)],
                    v_ends,
                },
                "across at x = {x}"
            );
        }
        let loft = sides(
            vec![ring(10.0, 0.0, 0.0, 1.0), ring(10.0, 20.0, 0.0, 1.0)],
            vec![],
        );
        assert_eq!(
            loft,
            NetworkSides {
                closed: [true, false],
                widest: None,
                u_ends: [u_id(0), u_id(1)],
                v_ends: None,
            }
        );
    }

    /// A ring of radius `r` at height `z` read with joints at its quarter points, as a sketch
    /// circle is (its spans end there, `sources::CurveChain`), from angle 0 counter-clockwise.
    struct QuarterRing(f64, f64);
    impl NetCurve for QuarterRing {
        fn point(&mut self, t: f64) -> Option<Vec3> {
            let a = std::f64::consts::TAU * t;
            Some(v(self.0 * det::cos(a), self.0 * det::sin(a), self.1))
        }
        fn joints(&self) -> Vec<f64> {
            vec![0.25, 0.5, 0.75]
        }
    }
    fn quarter_ring<'a>(r: f64, z: f64) -> NetworkCurve<'a> {
        NetworkCurve {
            curve: Box::new(QuarterRing(r, z)),
            condition: None,
        }
    }

    /// #34061, at the app's tolerances (crossings 0.01, fit 1e-4): rings whose joints are at
    /// their quarter points, with lines crossing them there (0°, 90°, 180°, 270°: the issue's
    /// tube, its rings sketch circles), and a loft of two plain rings, whose second seam is found
    /// as the point nearest the first's. Each seam or crossing is located to a few 1e-9 of the
    /// ring, so a joint at it, or the second ring's start, came out a second break that close
    /// beside it and no interpolation solved the fitting space ("solidcore failed (status
    /// 1001)"). Both are the cylinder r = 10, h = 20, to the fit, of area 2π · 10 · 20 (the
    /// midpoint rule exact as in `rings_and_lines_on_a_cylinder_build_the_cylinder_closed_round`).
    #[test]
    fn rings_with_joints_at_crossings_and_a_plain_loft_build_at_the_app_tolerances() {
        let app = Tolerances {
            cross: 0.01,
            fit: 1e-4,
        };
        let want = std::f64::consts::TAU * 10.0 * 20.0;
        let build = |u: Vec<NetworkCurve>, vs: Vec<NetworkCurve>| {
            let s = network_surface(&Kernel::default(), u, vs, app)
                .unwrap()
                .unwrap();
            s.nurb.as_ref().unwrap().clone()
        };
        for s in [
            build(
                vec![quarter_ring(10.0, 0.0), quarter_ring(10.0, 20.0)],
                generators(10.0, 10.0, 20.0, &[0.0, 90.0, 180.0, 270.0]),
            ),
            build(
                vec![quarter_ring(10.0, 0.0), quarter_ring(10.0, 20.0)],
                Vec::new(),
            ),
            build(
                vec![ring(10.0, 0.0, 0.0, 1.0), ring(10.0, 20.0, 0.0, 1.0)],
                Vec::new(),
            ),
        ] {
            assert!(off_frustum(&s, 10.0, 10.0, 20.0) < 2e-4);
            assert!(
                (area(&s, 128) - want).abs() < 1e-4 * want,
                "{}",
                area(&s, 128)
            );
            closes_round_in_u(&s);
        }
    }

    /// Two breaks on either side of a knot, farther than [`BREAK_GAP`] from each other and each
    /// nearer than that to it, are that knot once: twice, the space between them would be empty
    /// (tangency-labs/solidcraft#40199 review). With no knot between them they stay two.
    #[test]
    fn breaks_on_either_side_of_a_knot_are_that_knot_once() {
        let around = [1.0, 0.5 + 0.75e-12, 0.0, 0.5 - 0.75e-12];
        assert_eq!(
            sorted_breaks(around.to_vec(), &[0.0, 0.5, 1.0]),
            [0.0, 0.5, 1.0]
        );
        assert_eq!(sorted_breaks(around.to_vec(), &[]).len(), 4);
    }

    /// tangency-labs/solidcraft#35147 review: a loft of two rings with joints at their quarter
    /// points, at the app's tolerances, from a radius of 10 to 5000, 20 and twice the radius
    /// apart. The second's seam is the point nearest the first's, read to a few 1e-9 of the ring,
    /// so its quarter points came out that far from the first's: breaks closer than the surface
    /// tells knots apart (1.2e-8), which the surface then moved. Each quarter point is one break
    /// now, so every knot comes from halving the quarters. A circle is as easy to fit everywhere
    /// but beside its joints, where the map from arc length to its parameter bends a little (its
    /// table measures chords, its end slope the true speed): equal spans up to 1250, 1/128 each,
    /// and a few spans halved to 1/512 at 2000 and 1/1024 at 5000 beside each quarter point.
    /// None is halved past 1/2048. The surface is the cylinder to the fit.
    #[test]
    fn a_loft_of_rings_has_one_break_at_each_quarter_at_every_size() {
        let app = Tolerances {
            cross: 0.01,
            fit: 1e-4,
        };
        for r in [10.0, 900.0, 1000.0, 1250.0, 2000.0, 5000.0] {
            for h in [20.0, 2.0 * r] {
                let s = network_surface(
                    &Kernel::default(),
                    vec![quarter_ring(r, 0.0), quarter_ring(r, h)],
                    Vec::new(),
                    app,
                )
                .unwrap()
                .unwrap_or_else(|e| panic!("r {r}, h {h}: {e:?}"));
                let s = s.nurb.as_ref().unwrap().clone();
                let nearest = s
                    .u_knots()
                    .windows(2)
                    .map(|w| w[1] - w[0])
                    .filter(|d| *d > 0.0)
                    .fold(f64::INFINITY, f64::min);
                assert!(nearest > 0.999 / 2048.0, "r {r}, h {h}: {nearest:e}");
                let off = off_frustum(&s, r, r, h);
                assert!(off < 2e-4, "r {r}, h {h}: {off:e}");
                closes_round_in_u(&s);
            }
        }
    }

    /// tangency-labs/solidcraft#35147 review: rings whose starts are a hair apart, at the app's
    /// tolerances. The first starts at 0°, the second `d` mm of arc round from it either way,
    /// with a line across at 0° alone and four at 0°, 90°, 180° and 270°. The 0° line crosses
    /// the second ring once, `d` from its start, though points at both of the ring's ends are
    /// within the 0.01 mm of it (for `d` up to that): it was refused as crossing it twice. Each
    /// is the cylinder r = 10, h = 20, closed round, to the fit.
    #[test]
    fn a_line_crossing_a_ring_a_hair_from_its_start_crosses_it_once() {
        let app = Tolerances {
            cross: 0.01,
            fit: 1e-4,
        };
        for across in [&[0.0][..], &[0.0, 90.0, 180.0, 270.0][..]] {
            for d in [1e-9, 1e-7, 3e-5, 9e-5, 1e-4, 6e-4, 6e-3, 1e-2, 0.1] {
                for d in [d, -d] {
                    let s = network_surface(
                        &Kernel::default(),
                        vec![ring(10.0, 0.0, 0.0, 1.0), ring(10.0, 20.0, d / 10.0, 1.0)],
                        generators(10.0, 10.0, 20.0, across),
                        app,
                    )
                    .unwrap()
                    .unwrap_or_else(|e| panic!("{} across, {d:e}: {e:?}", across.len()));
                    let s = s.nurb.as_ref().unwrap().clone();
                    let off = off_frustum(&s, 10.0, 10.0, 20.0);
                    assert!(off < 2e-4, "{} across, {d:e}: {off:e}", across.len());
                    closes_round_in_u(&s);
                }
            }
        }
    }

    /// A frustum: rings of radius 10 at z = 0 and 5 at z = 20, and lines between them at 0°,
    /// 120° and 240°, given as the u-curves with the rings across (the rings are put in u). The
    /// skin of two rings read by arc length from aligned seams joins points at equal angles by
    /// straight lines, which are the cone's generators, and the given lines are three of them,
    /// so the surface is the frustum. Its lateral area is π (r0 + r1) √((r0 − r1)² + h²) =
    /// 15π √425 = 971.47 mm²; the midpoint rule is exact on it too (the speed across is
    /// constant and along a ring linear in v, so `|S_u × S_v|` is linear in v).
    #[test]
    fn rings_given_across_lines_on_a_cone_build_the_frustum() {
        let s = built(
            generators(10.0, 5.0, 20.0, &[0.0, 120.0, 240.0]),
            vec![ring(10.0, 0.0, 0.0, 1.0), ring(5.0, 20.0, 0.0, 1.0)],
        );
        assert!(off_frustum(&s, 10.0, 5.0, 20.0) < 2e-5);
        let want = std::f64::consts::PI * 15.0 * 425f64.sqrt();
        assert!(
            (area(&s, 128) - want).abs() < 1e-4 * want,
            "{}",
            area(&s, 128)
        );
        closes_round_in_u(&s);
    }

    /// Rings alone, a closed loft: the second ring starts 1 rad round from the first and runs
    /// the other way. Its seam is the point nearest the first ring's start, and it is turned to
    /// run the first ring's way, so the two are read from the same angle the same way round and
    /// the loft is the cylinder, of area 2π · 10 · 20 as above. Two rings with one line across
    /// take the line as their seam, the second ring turned to run the first's way.
    #[test]
    fn a_loft_of_rings_is_the_cylinder_closed_round() {
        let s = built(
            vec![ring(10.0, 0.0, 0.0, 1.0), ring(10.0, 20.0, 1.0, -1.0)],
            vec![],
        );
        assert!(off_frustum(&s, 10.0, 10.0, 20.0) < 2e-5);
        let want = std::f64::consts::TAU * 10.0 * 20.0;
        assert!(
            (area(&s, 128) - want).abs() < 1e-4 * want,
            "{}",
            area(&s, 128)
        );
        closes_round_in_u(&s);
        let s = built(
            vec![ring(10.0, 0.0, 0.0, 1.0), ring(10.0, 20.0, 0.0, -1.0)],
            generators(10.0, 10.0, 20.0, &[30.0]),
        );
        assert!(off_frustum(&s, 10.0, 10.0, 20.0) < 2e-5);
        closes_round_in_u(&s);
    }

    /// A ring and a point: a cone, the point its apex (a ring of no size, the side it stands
    /// for collapsed). Radius 10 at z = 0, apex at z = 10, four generators: its lateral area is
    /// π r √(r² + h²) = 10π √200 = 444.29 mm²; the points of the surface lie on the cone.
    #[test]
    fn a_ring_and_its_apex_build_a_cone() {
        let s = built(
            vec![ring(10.0, 0.0, 0.0, 1.0), apex(v(0.0, 0.0, 10.0))],
            generators(10.0, 0.0, 10.0, &[0.0, 90.0, 180.0, 270.0]),
        );
        assert!(off_frustum(&s, 10.0, 0.0, 10.0) < 2e-5);
        let want = std::f64::consts::PI * 10.0 * 200f64.sqrt();
        assert!(
            (area(&s, 128) - want).abs() < 1e-4 * want,
            "{}",
            area(&s, 128)
        );
        closes_round_in_u(&s);
    }

    /// What a closed network does not build: one closed curve across closed curves, a
    /// ring and an open curve in one direction, a condition on a ring, and one on a curve
    /// across a tube (it lies inside the network). Of closed curves both ways also: a condition
    /// on any (every curve lies inside), a point, and an open curve beside closed ones.
    #[test]
    fn closed_networks_that_are_not_built_are_refused_by_name() {
        // a meridian of the torus whose tube is centred on the circle of radius 11 in z = 0:
        // it crosses both rings, of radius 10 and 12, in that plane
        let meridian = curve(|t| {
            let a = std::f64::consts::TAU * t;
            v(11.0 + det::cos(a), 0.0, det::sin(a))
        });
        assert_eq!(
            refused(
                vec![ring(10.0, 0.0, 0.0, 1.0), ring(12.0, 0.0, 0.0, 1.0)],
                vec![meridian]
            ),
            NetworkSurfaceRefusal::ClosedBothWaysOneCurve { curve: v_id(0) }
        );
        let torus = || {
            (
                parallels(1.0, &[0.0, 90.0, 180.0, 270.0]),
                meridians(1.0, &[0.0, 90.0, 180.0, 270.0]),
            )
        };
        let g1 = || Some(Condition::new(Continuity::G1, Box::new(Plane)));
        let (mut u, vs) = torus();
        u[2].condition = g1();
        assert_eq!(
            refused(u, vs),
            NetworkSurfaceRefusal::ConditionInside { curve: u_id(2) }
        );
        let (u, mut vs) = torus();
        vs[0].condition = g1();
        assert_eq!(
            refused(u, vs),
            NetworkSurfaceRefusal::ConditionInside { curve: v_id(0) }
        );
        let (mut u, vs) = torus();
        u.push(apex(v(0.0, 0.0, 0.0)));
        assert_eq!(
            refused(u, vs),
            NetworkSurfaceRefusal::PointOnRing { curve: u_id(4) }
        );
        let (u, mut vs) = torus();
        vs.push(line(v(14.0, 0.0, 0.0), v(26.0, 0.0, 0.0)));
        assert_eq!(
            refused(u, vs),
            NetworkSurfaceRefusal::ClosedAndOpen {
                closed: v_id(0),
                open: v_id(4)
            }
        );
        assert_eq!(
            refused(
                vec![
                    ring(10.0, 0.0, 0.0, 1.0),
                    line(v(10.0, 0.0, 20.0), v(0.0, 10.0, 20.0))
                ],
                vec![]
            ),
            NetworkSurfaceRefusal::ClosedAndOpen {
                closed: u_id(0),
                open: u_id(1)
            }
        );
        let g1_ring = NetworkCurve {
            curve: Box::new(F(|t: f64| {
                let a = std::f64::consts::TAU * t;
                v(10.0 * det::cos(a), 10.0 * det::sin(a), 0.0)
            })),
            condition: Some(Condition::new(Continuity::G1, Box::new(Plane))),
        };
        assert_eq!(
            refused(vec![g1_ring, ring(10.0, 20.0, 0.0, 1.0)], vec![]),
            NetworkSurfaceRefusal::ClosedConditioned { curve: u_id(0) }
        );
        let mut across = generators(10.0, 10.0, 20.0, &[0.0, 180.0]);
        across[1].condition = Some(Condition::new(Continuity::G1, Box::new(Plane)));
        assert_eq!(
            refused(
                vec![ring(10.0, 0.0, 0.0, 1.0), ring(10.0, 20.0, 0.0, 1.0)],
                across
            ),
            NetworkSurfaceRefusal::ConditionInside { curve: v_id(1) }
        );
    }

    /// The torus of [`parallels`] and [`meridians`]: a circle of radius 5 `k` carried round one
    /// of radius 20 `k` about the z-axis, at the angle `a` round the axis and `b` round the tube
    /// (from outside, upward).
    fn on_torus(k: f64, a: f64, b: f64) -> Vec3 {
        let r = k * (20.0 + 5.0 * det::cos(b));
        v(r * det::cos(a), r * det::sin(a), k * 5.0 * det::sin(b))
    }

    /// A circle of that torus at `deg` (degrees) round the tube (`along`) or round the axis,
    /// drawn from the angle `start` (radians), `turn` 1 or -1.
    fn torus_circle<'a>(along: bool, k: f64, deg: f64, start: f64, turn: f64) -> NetworkCurve<'a> {
        let at = deg.to_radians();
        curve(move |t| {
            let run = start + turn * std::f64::consts::TAU * t;
            if along {
                on_torus(k, run, at)
            } else {
                on_torus(k, at, run)
            }
        })
    }

    /// The torus's circles about the axis, at the angles `deg` round the tube.
    fn parallels<'a>(k: f64, deg: &[f64]) -> Vec<NetworkCurve<'a>> {
        deg.iter()
            .map(|d| torus_circle(true, k, *d, 0.0, 1.0))
            .collect()
    }

    /// The torus's tube circles, at the angles `deg` round the axis.
    fn meridians<'a>(k: f64, deg: &[f64]) -> Vec<NetworkCurve<'a>> {
        deg.iter()
            .map(|d| torus_circle(false, k, *d, 0.0, 1.0))
            .collect()
    }

    /// A network closed both ways closes as [`closes_round_in_u`] says in each direction, and
    /// its control net's end rows and columns are one seam each, to the last bit, so its four
    /// corners are one point.
    fn closes_both_ways(s: &Surface) {
        closes_round_in_u(s);
        let (du, dv) = domain(s);
        for k in 0..=10 {
            let u = du[0] + (du[1] - du[0]) * f64::from(k) / 10.0;
            let at =
                |w: f64, upper: bool| s.derivs(u, w, Side::Left, Side::Left, upper, 0, 2).unwrap();
            let (a, b) = (at(dv[0], false), at(dv[1], true));
            for order in 0..=2 {
                let (x, y) = (a[0][order], b[0][order]);
                assert!(
                    x.distance(y) <= seam_rounding(order, x, a[0][0], s.v_knots()),
                    "order {order} at u = {u}: {x:?} against {y:?}"
                );
            }
        }
        let net: Vec<Vec<[u64; 3]>> = s
            .cpts()
            .iter()
            .map(|c| {
                c.iter()
                    .map(|p| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()])
                    .collect()
            })
            .collect();
        assert_eq!(net.first(), net.last(), "the seam in u");
        assert!(net.iter().all(|c| c.first() == c.last()), "the seam in v");
    }

    /// How far the surface of four parallels and four meridians at the quarters is from the one
    /// worked out by hand, over its 16 mid-places, each an eighth on from a crossing both ways
    /// (`k` the torus's scale).
    ///
    /// The torus is `(20 cos a + 5 cos a cos b, 20 sin a + 5 sin a cos b, 5 sin b)`. Of each
    /// product `f(a) g(b)` a Boolean sum leaves `(f - Pf)(g - Pg)`, with `P` the interpolation in
    /// one direction, which is exact on constants: only the products with `cos b` are left off.
    /// `P` is the periodic cubic spline through the quarters. Its second derivatives there are
    /// `M cos`, with `h = π/2` and `h/6 (M₋ + 4 M₀ + M₊) = (f₋ - 2 f₀ + f₊)/h` at `cos = 1`:
    /// `4 M h²/6 = -2`, so `M h² = -3`; at mid-places `P cos = (1 + 0)/2 - h² (M + 0)/16 = 11/16`
    /// (to a sign) where `cos` is `√2/2`. So the point lies `5 √2 e²` nearer the tube's middle
    /// circle in its distance from the axis than the torus's point, with `e = √2/2 - 11/16`
    /// (0.0027 mm), at the torus's height:
    /// 20 ± (5 √2/2 - 5 √2 e²) from the axis, ±5 √2/2 up.
    fn off_four_by_four(s: &Surface, k: f64) -> f64 {
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let e = half - 11.0 / 16.0;
        let (out, up) = (5.0 * half - 10.0 * half * e * e, 5.0 * half);
        assert!((20.0 + out - 23.532_815_6).abs() < 1e-7);
        let (du, dv) = domain(s);
        let place = |d: [f64; 2], i: i32| d[0] + (d[1] - d[0]) * (f64::from(i) / 4.0 + 0.125);
        let mut worst = 0.0f64;
        for i in 0..4 {
            for j in 0..4 {
                let p = eval(s, place(du, i), place(dv, j));
                let from_axis = det::hypot(p.x, p.y) / k - 20.0;
                worst = worst
                    .max((from_axis.abs() - out).abs())
                    .max(((p.z / k).abs() - up).abs());
            }
        }
        worst
    }

    /// The area over the domain by the midpoint rule on `n × n` cells, from the surface's own
    /// derivatives.
    fn exact_area(s: &Surface, n: i32) -> f64 {
        let (du, dv) = domain(s);
        let (hu, hv) = (
            (du[1] - du[0]) / f64::from(n),
            (dv[1] - dv[0]) / f64::from(n),
        );
        let mut sum = 0.0;
        for i in 0..n {
            for j in 0..n {
                let (x, y) = (
                    du[0] + hu * (f64::from(i) + 0.5),
                    dv[0] + hv * (f64::from(j) + 0.5),
                );
                let d = s.derivs(x, y, Side::Left, Side::Left, false, 1, 1).unwrap();
                sum += d[1][0].cross(d[0][1]).length() * hu * hv;
            }
        }
        sum
    }

    /// tangency-labs/solidcraft#35149: four parallels and four meridians of the torus of radii 20
    /// and 5, the issue's example. The surface is closed both ways and passes its mid-places at
    /// the points worked out by hand ([`off_four_by_four`]), not on the torus. The areas are
    /// those of the same closed form, `|S_a × S_b|` over its domain by six-point Gauss
    /// quadrature on 48 cells each way: 3947.429 for four each way, 3933.602 for two and
    /// 3947.841 for eight (the torus: 4π² · 20 · 5 = 3947.842). The fit moves the surface by
    /// 1e-5 at most, and the area by that times the integral of the curvatures' sum,
    /// 4π² · 20 = 789.6: 0.008.
    #[test]
    fn closed_curves_both_ways_build_the_ring_through_them() {
        for (deg, want) in [
            (&[0.0, 180.0][..], 3_933.602_41),
            (&[0.0, 90.0, 180.0, 270.0][..], 3_947.428_91),
            (
                &[0.0, 45.0, 90.0, 135.0, 180.0, 225.0, 270.0, 315.0][..],
                3_947.841_03,
            ),
        ] {
            let s = built(parallels(1.0, deg), meridians(1.0, deg));
            closes_both_ways(&s);
            let area = exact_area(&s, 96);
            assert!((area - want).abs() < 0.01, "{} each way: {area}", deg.len());
            if deg.len() == 4 {
                let off = off_four_by_four(&s, 1.0);
                assert!(off < 3e-5, "{off}");
            }
        }
    }

    /// The same ring whatever order the curves are given in, which of them comes first, where
    /// each was drawn from and which way round, and with the two directions exchanged; its seams
    /// are the first curve given each way. And at a hundredth and a hundred times the size, to
    /// tolerances of that size.
    #[test]
    fn a_ring_does_not_depend_on_how_its_curves_are_drawn() {
        let drawn = |along: bool, list: &[(f64, f64, f64)]| -> Vec<NetworkCurve<'static>> {
            list.iter()
                .map(|(deg, start, turn)| torus_circle(along, 1.0, *deg, *start, *turn))
                .collect()
        };
        let u = || {
            drawn(
                true,
                &[
                    (180.0, 0.785, 1.0),
                    (0.0, -1.745, -1.0),
                    (270.0, 3.0, 1.0),
                    (90.0, 0.0, -1.0),
                ],
            )
        };
        let w = || {
            drawn(
                false,
                &[
                    (90.0, 2.0, -1.0),
                    (270.0, 0.0, 1.0),
                    (0.0, -0.3, -1.0),
                    (180.0, 5.0, 1.0),
                ],
            )
        };
        for (a, b) in [(u(), w()), (w(), u())] {
            let (s, sides) = network_surface_with_sides(&Kernel::default(), a, b, TOL)
                .unwrap()
                .unwrap();
            let s = s.nurb.as_ref().unwrap().clone();
            closes_both_ways(&s);
            let off = off_four_by_four(&s, 1.0);
            assert!(off < 3e-5, "{off}");
            assert_eq!(
                sides,
                NetworkSides {
                    closed: [true; 2],
                    widest: Some([u_id(0), u_id(3)]),
                    u_ends: [u_id(0); 2],
                    v_ends: Some([v_id(0); 2]),
                }
            );
            // the corner is where the first curves cross: 90° round the axis, inside the tube
            let corner = eval(&s, domain(&s).0[0], domain(&s).1[0]);
            assert!(corner.distance(v(0.0, 15.0, 0.0)) < 3e-5, "{corner:?}");
        }
        let quarters = [0.0, 90.0, 180.0, 270.0];
        for k in [0.01, 100.0] {
            let tol = Tolerances {
                cross: TOL.cross * k,
                fit: TOL.fit * k,
            };
            let s = network_surface(
                &Kernel::default(),
                parallels(k, &quarters),
                meridians(k, &quarters),
                tol,
            )
            .unwrap()
            .unwrap_or_else(|e| panic!("{k}: {e:?}"));
            let off = off_four_by_four(s.nurb.as_ref().unwrap(), k);
            assert!(off < 3e-5, "{k}: {off}");
        }
    }

    /// How much of the way round the torus the surface's normal `S_u × S_v` points out of the
    /// torus, over the middles of 24 × 24 cells: 1 where it does everywhere, 0 nowhere.
    fn share_outward(s: &Surface) -> f64 {
        let (du, dv) = domain(s);
        let place = |d: [f64; 2], i: i32| d[0] + (d[1] - d[0]) * (f64::from(i) + 0.5) / 24.0;
        let mut out = 0;
        for i in 0..24 {
            for j in 0..24 {
                let d = s
                    .derivs(
                        place(du, i),
                        place(dv, j),
                        Side::Left,
                        Side::Left,
                        false,
                        1,
                        1,
                    )
                    .unwrap();
                let p = d[0][0];
                let r = det::hypot(p.x, p.y);
                let middle = v(20.0 * p.x / r, 20.0 * p.y / r, 0.0);
                out += i32::from(d[1][0].cross(d[0][1]).dot(p - middle) > 0.0);
            }
        }
        f64::from(out) / 576.0
    }

    /// The normal points out of the ring whichever curve of each direction comes first, whichever
    /// way the curves of each direction run, and whichever direction is given as u.
    #[test]
    fn a_ring_faces_out_however_its_curves_are_given() {
        let quarters = [0.0, 90.0, 180.0, 270.0];
        for first in 0..4 {
            for (along, round) in [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
                let drawn = |which: bool, turn: f64| -> Vec<NetworkCurve<'static>> {
                    (0..4)
                        .map(|i| torus_circle(which, 1.0, quarters[(first + i) % 4], 0.4, turn))
                        .collect()
                };
                for exchanged in [false, true] {
                    let (u, w) = if exchanged {
                        (drawn(false, round), drawn(true, along))
                    } else {
                        (drawn(true, along), drawn(false, round))
                    };
                    let s = built(u, w);
                    closes_both_ways(&s);
                    let out = share_outward(&s);
                    assert_eq!(out, 1.0, "{first} {along} {round} {exchanged}");
                }
            }
        }
    }

    /// Two curves a direction, or several close together, tell little of the way round. Where both
    /// directions do, the surface pinches or turns over between them and is refused, naming the
    /// two neighbours with the most of the way round between them; where one direction tells
    /// enough, it builds. Of the torus's closed form ([`off_four_by_four`]), sections at `a` and
    /// long curves at `b` leave off `5 (e - P e)(cos b - P cos b)`, `e = (cos a, sin a)`: with long
    /// curves at the top and bottom `P cos b` is 0, so the section at `a` is the torus's height
    /// by `5 P e cos b` across. Through sections at 0° and 180° alone `P sin a` is 0 and
    /// `P cos a` is 0 at 90°: the section there is a line of no width, with no normal at its ends.
    /// Through 0° and 90°, or 0°, 10° and 20°, `P e` never turns round, and is along the way
    /// round somewhere. Evaluating the closed form at 180 × 180 places, the normal's length is
    /// at least 0.42 times the torus's for every ring that builds here and comes to under 0.03
    /// for every one refused.
    ///
    /// One more curve in the gap that is named makes each of the first three build.
    #[test]
    fn a_ring_pinched_or_turned_over_between_its_curves_is_refused() {
        let (top, sides) = ([90.0, 270.0], [0.0, 180.0]);
        let refused_between = |a: &[f64], b: &[f64], want: [CurveId; 2]| match refused(
            meridians(1.0, a),
            parallels(1.0, b),
        ) {
            NetworkSurfaceRefusal::RingFolds { between, .. } => {
                assert_eq!(between, want, "{a:?} {b:?}");
            }
            other => panic!("{a:?} {b:?}: {other:?}"),
        };
        refused_between(&sides, &top, [u_id(0), u_id(1)]);
        refused_between(&[0.0, 90.0], &top, [u_id(1), u_id(0)]);
        refused_between(&[0.0, 10.0, 20.0], &top, [u_id(2), u_id(0)]);
        refused_between(&[0.0, 10.0, 20.0], &[0.0, 10.0, 20.0], [u_id(2), u_id(0)]);
        for (a, b) in [
            (&[0.0, 90.0, 180.0][..], &top[..]),
            (&[0.0, 90.0, 225.0][..], &top[..]),
            (&[0.0, 10.0, 20.0, 190.0][..], &top[..]),
            (&sides[..], &sides[..]),
            (&sides[..], &[45.0, 225.0][..]),
            (&sides[..], &[0.0, 120.0, 240.0][..]),
            (&[0.0, 120.0, 240.0][..], &top[..]),
            (&[0.0, 90.0][..], &sides[..]),
            (&[0.0, 10.0, 20.0][..], &sides[..]),
            (&[0.0, 10.0, 20.0][..], &[0.0, 90.0, 180.0, 270.0][..]),
        ] {
            let s = built(meridians(1.0, a), parallels(1.0, b));
            closes_both_ways(&s);
        }
    }

    /// A circle about `c` from `c + a`, by way of `c + b`.
    fn circle<'a>(c: Vec3, a: Vec3, b: Vec3) -> NetworkCurve<'a> {
        curve(move |t| {
            let on = std::f64::consts::TAU * t;
            c + a * det::cos(on) + b * det::sin(on)
        })
    }

    /// The volume a closed surface encloses, `∫ S · (S_u × S_v) / 3`, positive where its normal
    /// points out, by the midpoint rule on `n × n` cells.
    fn enclosed(s: &Surface, n: i32) -> f64 {
        let (du, dv) = domain(s);
        let (hu, hv) = (
            (du[1] - du[0]) / f64::from(n),
            (dv[1] - dv[0]) / f64::from(n),
        );
        let mut sum = 0.0;
        for i in 0..n {
            for j in 0..n {
                let (x, y) = (
                    du[0] + hu * (f64::from(i) + 0.5),
                    dv[0] + hv * (f64::from(j) + 0.5),
                );
                let d = s.derivs(x, y, Side::Left, Side::Left, false, 1, 1).unwrap();
                sum += d[0][0].dot(d[1][0].cross(d[0][1])) * hu * hv / 3.0;
            }
        }
        sum
    }

    /// Two sections, at 0° and 180°, and two long circles: nothing in the order of the crossings
    /// says which way round any of them runs. The same ring comes out whichever curve of each
    /// direction is first, whichever way one of each is drawn and whichever direction is u:
    ///
    /// - the circles inside and on top, across which the sections are as near to each other one way
    ///   round as the other when read from the top;
    /// - the one inside and one 2.5 off the axis, crossing the sections at 120° and at 60°, across
    ///   which they are nearer the wrong way round when read from it;
    /// - the one outside and one tilted to cross them at 160° and at 200°: it is at 4/9 of the way
    ///   round the one and 5/9 of the other, so the likeliest way is the wrong one. The ring that
    ///   way is not regular, and the next way is the ring.
    ///
    /// The volumes are those of the construction's own formula, by quadrature. For circles of radii
    /// `R_j` about the axis it comes down to one integral. With `ρ(v)` the periodic cubic through
    /// the `R_j`, `h(v) = 20 + 5 cos b` the section's distance from the axis at its angle `b(v)`,
    /// and `g` the cubic through 1 and -1 at the two sections (`1 - 6τ² + 4τ³` from one to the
    /// other), the slice at the height `5 sin b` is `(ρ (cos u - g) + h g, ρ sin u)`. Its area is
    /// `π ρ² + κ ρ (h - ρ)` with `κ = 2π ∫ g cos = 96/π³`, and the volume the integral of that over
    /// the height, once round: 6406.741 for the radii 20 and 15. The fits of the two
    /// directions, 1e-5 each, over some 3900 mm² are 0.08.
    #[test]
    fn two_sections_and_two_long_curves_are_one_ring_however_they_are_given() {
        type Long<'l> = &'l dyn Fn(f64) -> NetworkCurve<'static>;
        let up = |deg: f64| 5.0 * det::sin(deg.to_radians());
        let out = |deg: f64| 20.0 + 5.0 * det::cos(deg.to_radians());
        let about = |x: f64, r: f64, z: f64, turn: f64| {
            circle(v(x, 0.0, z), v(r, 0.0, 0.0), v(0.0, r * turn, 0.0))
        };
        let inner: Long = &|turn| about(0.0, 15.0, 0.0, turn);
        let outer: Long = &|turn| about(0.0, 25.0, 0.0, turn);
        let top: Long = &|turn| about(0.0, 20.0, 5.0, turn);
        let off: Long = &|turn| about(-2.5, 20.0, up(60.0), turn);
        // its ends across are (out 160°, up 160°) and the same the other side of the axis
        let tilted: Long = &|turn| {
            let a = v(out(160.0), 0.0, up(160.0));
            circle(Vec3::ZERO, a, v(0.0, a.length() * turn, 0.0))
        };
        for (name, first, second, want) in [
            ("inner, top", inner, top, 6406.741),
            ("inner, off the axis", inner, off, 6295.469),
            ("outer, tilted", outer, tilted, 9554.566),
        ] {
            for way in 0..16 {
                let set = |bit: i32| way & (1 << bit) != 0;
                let turn = if set(0) { -1.0 } else { 1.0 };
                let mut sections = vec![
                    torus_circle(false, 1.0, 0.0, 0.3, 1.0),
                    torus_circle(false, 1.0, 180.0, 2.0, turn),
                ];
                let mut long = vec![first(1.0), second(if set(1) { -1.0 } else { 1.0 })];
                if set(2) {
                    long.reverse();
                }
                if set(3) {
                    sections.reverse();
                }
                // (each direction as u in half of the ways)
                let s = if set(0) == set(2) {
                    built(sections, long)
                } else {
                    built(long, sections)
                };
                closes_both_ways(&s);
                let volume = enclosed(&s, 96);
                assert!((volume - want).abs() < 0.08, "{name}, {way}: {volume}");
            }
        }
    }

    /// Two curves one way and three the other, from every curve of the three and with one of them
    /// drawn the other way: the three say which way round the two run, and the two don't say it of
    /// the three. Volumes of the construction's formula by quadrature, as above.
    #[test]
    fn two_curves_across_three_are_one_ring_from_every_start() {
        let drawn = |along: bool, deg: &[f64], first: usize| -> Vec<NetworkCurve<'static>> {
            (0..deg.len())
                .map(|i| (first + i) % deg.len())
                .map(|i| torus_circle(along, 1.0, deg[i], 0.4, if i == 1 { -1.0 } else { 1.0 }))
                .collect()
        };
        for first in 0..6 {
            let (i, j) = (first % 3, first % 2);
            let s = built(
                drawn(false, &[0.0, 180.0], j),
                drawn(true, &[90.0, 180.0, 300.0], i),
            );
            let volume = enclosed(&s, 96);
            assert!(
                (volume - 9196.794).abs() < 0.08,
                "3 long, {first}: {volume}"
            );
            let s = built(
                drawn(false, &[0.0, 90.0, 225.0], i),
                drawn(true, &[90.0, 180.0], j),
            );
            let volume = enclosed(&s, 96);
            assert!(
                (volume - 9349.659).abs() < 0.08,
                "3 sections, {first}: {volume}"
            );
        }
    }

    /// Of ways round a ring, the first that is regular is taken, and the next only looked at where
    /// it is as likely to rounding; two as likely and both regular are both given back, and where
    /// all fold the refusal is the likeliest's. Only a fold moves on to the next way: a check that
    /// ran out of work, or any other refusal, is given back from whichever way it comes, and no
    /// way after it is made.
    #[test]
    fn of_two_ways_alike_neither_is_picked_by_rounding() {
        let id = u_id(0);
        let folds = |x: f64| {
            refuse(NetworkSurfaceRefusal::RingFolds {
                between: [id, id],
                at: [x, 0.0, 0.0],
            })
        };
        let run = |ways: &[(f64, usize)], regular: &[usize]| {
            let mut tried = Vec::new();
            let found = first_regular(ways, |way| {
                tried.push(*way);
                if regular.contains(way) {
                    Ok(*way)
                } else {
                    folds(*way as f64)
                }
            });
            let found = match found {
                Ok(found) => Ok(found),
                Err(Stop::Refused(r)) => Err(r),
                Err(e) => panic!("{e:?}"),
            };
            (found, tried)
        };
        let apart = [(0.0, 7), (0.01, 8), (0.02, 9)];
        assert_eq!(run(&apart, &[7, 8, 9]), (Ok(Found::One(7)), vec![7]));
        assert_eq!(run(&apart, &[8, 9]), (Ok(Found::One(8)), vec![7, 8]));
        let alike = [(0.0, 7), (1e-12, 8), (0.02, 9)];
        assert_eq!(run(&alike, &[7, 8]), (Ok(Found::Two([7, 8])), vec![7, 8]));
        assert_eq!(run(&alike, &[7]), (Ok(Found::One(7)), vec![7, 8]));
        assert_eq!(run(&alike, &[8]), (Ok(Found::One(8)), vec![7, 8]));
        let (none, tried) = run(&alike, &[]);
        assert!(
            matches!(none, Err(NetworkSurfaceRefusal::RingFolds { at, .. }) if at[0] == 7.0),
            "{none:?}"
        );
        assert_eq!(tried, [7, 8, 9]);
        // `at` stops with `why`, the ways in `regular` are made, the others fold
        let stop = |ways: &[(f64, usize)], regular: &[usize], at: usize, why| {
            let mut tried = Vec::new();
            let found = first_regular(ways, |way| {
                tried.push(*way);
                if *way == at {
                    refuse(why)
                } else if regular.contains(way) {
                    Ok(*way)
                } else {
                    folds(*way as f64)
                }
            });
            match found {
                Err(Stop::Refused(r)) => assert_eq!(r, why),
                other => panic!("{other:?}"),
            }
            tried
        };
        let between = [id, id];
        for why in [
            NetworkSurfaceRefusal::RingUndecided { between },
            NetworkSurfaceRefusal::SamePlace,
        ] {
            // the likeliest way, though the next would be made
            assert_eq!(stop(&apart, &[8, 9], 7, why), [7]);
            // the next, after a fold, though the third would be made
            assert_eq!(stop(&apart, &[9], 8, why), [7, 8]);
            // one of two alike, in either order, though the other is made
            assert_eq!(stop(&alike, &[8], 7, why), [7]);
            assert_eq!(stop(&alike, &[7], 8, why), [7, 8]);
        }
    }

    /// Work that ran out shows no fold, and is told as undecided with no place.
    #[test]
    fn a_ring_not_decided_is_not_told_as_a_fold() {
        let space = || Space::new(1, vec![0.0, 0.0, 1.0, 1.0]).unwrap();
        let made = Made {
            su: space(),
            sv: space(),
            net: vec![
                vec![v(0.0, 0.0, 0.0), v(0.0, 2.0, 0.0)],
                vec![v(2.0, 0.0, 0.0), v(2.0, 2.0, 0.0)],
            ],
            checks: Vec::new(),
            loft: None,
        };
        let between = [u_id(0), u_id(1)];
        let told = |shown: Shown| match ring_shown(&shown, &made, between) {
            Ok(()) => None,
            Err(Stop::Refused(r)) => Some(r),
            Err(e) => panic!("{e:?}"),
        };
        assert_eq!(told(Shown::Regular), None);
        assert_eq!(
            told(Shown::Spent),
            Some(NetworkSurfaceRefusal::RingUndecided { between })
        );
        assert_eq!(
            told(Shown::Not([0.0, 1.0, 0.0, 1.0])),
            Some(NetworkSurfaceRefusal::RingFolds {
                between,
                at: [1.0, 1.0, 0.0]
            })
        );
    }

    /// Many curves: 32 sections and 8 long circles build the torus. What they leave off it is the
    /// product of what cubic interpolation leaves off a circle each way, `h⁴/384` of its radius:
    /// 1e-3 at 8 places (`h = 2π/8`) times 4e-6 at 32, which is nothing beside the fits' 1e-5
    /// each (the sections', the long curves' and the crossings' part). And showing it
    /// regular takes one look at each patch: no patch is quartered, so the work grows with the
    /// patches alone and [`FOLD_EXTRA_CELLS`] is not touched.
    #[test]
    fn a_ring_of_many_curves_is_shown_regular_patch_by_patch() {
        let even = |n: i32| -> Vec<f64> {
            (0..n)
                .map(|i| 360.0 * f64::from(i) / f64::from(n))
                .collect()
        };
        let s = built(meridians(1.0, &even(32)), parallels(1.0, &even(8)));
        closes_both_ways(&s);
        for p in grid(&s, 40) {
            let off = (det::hypot(det::hypot(p.x, p.y) - 20.0, p.z) - 5.0).abs();
            assert!(off < 5e-5, "{off} at {p:?}");
        }
        let (pu, pv) = s.degrees();
        let net: Vec<Vec<Vec3>> = s
            .cpts()
            .iter()
            .map(|c| c.iter().map(|p| v(p.x, p.y, p.z)).collect())
            .collect();
        let patches = fold_patches(
            &Space::new(pu, s.u_knots().to_vec()).unwrap(),
            &Space::new(pv, s.v_knots().to_vec()).unwrap(),
            &net,
            0.0,
        )
        .unwrap();
        assert!(patches.len() >= 32 * 8, "{}", patches.len());
        let k = Kernel::default();
        let mut work = FoldWork {
            k: &k,
            left: patches.len(),
        };
        let shown = first_cells_shown(&mut work, patches, &[(true, 1e-5), (false, 1e-5)]).unwrap();
        assert!(matches!(shown, Shown::Regular));
        assert_eq!(work.left, 0);
    }

    /// Two long curves that meet, one along the outside and one that goes once round the tube as
    /// it goes round the axis: no surface passes between them where they do, on the far side at
    /// (-25, 0, 0), and no curve added between the sections would help. They are named.
    #[test]
    fn a_ring_whose_long_curves_meet_is_refused_naming_them() {
        let round = std::f64::consts::TAU;
        let winding = curve(move |t| on_torus(1.0, round * t, round * (t + 0.5)));
        let mut long = parallels(1.0, &[0.0]);
        long.push(winding);
        let r = refused(meridians(1.0, &[0.0, 90.0, 270.0]), long);
        let NetworkSurfaceRefusal::RingCurvesMeet { a, b, at } = r else {
            panic!("{r:?}");
        };
        assert_eq!((a, b), (v_id(0), v_id(1)));
        assert!(Vec3::from(at).distance(v(-25.0, 0.0, 0.0)) < 1e-3, "{at:?}");
    }

    /// The two first curves cross a hair from where both are drawn to start, on either side of
    /// each start, at the app's tolerances: the crossing is found held at an end of both curves
    /// at once ([`round_the_end`]), and each start is a joint that near the corner
    /// ([`joint_breaks`]). It is one crossing, and the ring is the one drawn from the corner.
    /// `d` is the angle from the corner to the starts: 2.5e-11 mm to 0.25 mm along the larger
    /// circle, past the crossing tolerance.
    #[test]
    fn a_ring_whose_curves_start_a_hair_from_its_corner_builds() {
        let app = Tolerances {
            cross: 0.01,
            fit: 1e-4,
        };
        let mut wrong = Vec::new();
        for d in [1e-12, 1e-9, 1e-7, 1e-5, 4e-4, 1e-2] {
            for (a, b) in [(d, d), (d, -d), (-d, d), (-d, -d)] {
                let all = |along: bool, start: f64| -> Vec<NetworkCurve<'static>> {
                    [0.0, 90.0, 180.0, 270.0]
                        .iter()
                        .map(|deg| torus_circle(along, 1.0, *deg, start, 1.0))
                        .collect()
                };
                match network_surface(&Kernel::default(), all(true, a), all(false, b), app) {
                    Ok(Ok(s)) => {
                        let s = s.nurb.as_ref().unwrap().clone();
                        closes_both_ways(&s);
                        let off = off_four_by_four(&s, 1.0);
                        if off > 3e-4 {
                            wrong.push(format!("{a} {b}: off by {off}"));
                        }
                    }
                    r => wrong.push(format!("{a} {b}: {:?}", r.map(std::result::Result::err))),
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    /// A closed curve that crosses the meridians in another order round than the others do (0°,
    /// 180°, 90°, 270°) leaves no ring: refused, naming it. Each of its legs arches from one
    /// meridian's top to another's, up to 10 above, so it meets each meridian there alone.
    #[test]
    fn a_ring_crossed_in_another_order_round_is_refused() {
        let tops = [0.0f64, 180.0, 90.0, 270.0, 0.0].map(|deg| {
            let a = deg.to_radians();
            v(20.0 * det::cos(a), 20.0 * det::sin(a), 5.0)
        });
        let astray = curve(move |t| {
            let i = ((4.0 * t) as usize).min(3);
            let f = 4.0 * t - i as f64;
            let up = 10.0 * det::sin(std::f64::consts::PI * f);
            lerp(tops[i], tops[i + 1], f) + v(0.0, 0.0, up)
        });
        let mut u = parallels(1.0, &[0.0, 90.0, 180.0, 270.0]);
        u[1] = astray;
        assert_eq!(
            refused(u, meridians(1.0, &[0.0, 90.0, 180.0, 270.0])),
            NetworkSurfaceRefusal::OutOfOrder { curve: u_id(1) }
        );
    }

    fn apex<'a>(p: Vec3) -> NetworkCurve<'a> {
        NetworkCurve {
            curve: Box::new(PointCurve(p)),
            condition: None,
        }
    }

    /// Three sides: one of them a point. A triangle of lines and a quarter disc (two radii and the
    /// arc, the apex at the centre) are filled flat, the whole patch on their plane, every point of
    /// the collapsed side at the apex, with the area of the triangle and of the quarter disc.
    #[test]
    fn three_sides_collapse_one_to_a_point() {
        let (a, b, c) = (v(0.0, 0.0, 2.0), v(10.0, 0.0, 2.0), v(4.0, 8.0, 2.0));
        let s = built(vec![line(a, b), apex(c)], vec![line(a, c), line(c, b)]);
        for q in grid(&s, 20) {
            assert!((q.z - 2.0).abs() < 1e-9, "{q:?} off the plane");
        }
        let (du, dv) = domain(&s);
        let collapsed = [
            eval(&s, du[0], dv[0]),
            eval(&s, du[1], dv[0]),
            eval(&s, du[0], dv[1]),
            eval(&s, du[1], dv[1]),
        ];
        assert!(
            collapsed.iter().filter(|p| p.distance(c) < 1e-12).count() == 2,
            "two corners at the apex: {collapsed:?}"
        );
        let tri = area(&s, 200);
        assert!((tri - 40.0).abs() < 1e-3, "triangle area {tri}");
        // The quarter disc of radius 10 about the origin.
        let r = 10.0;
        let arc = move |t: f64| {
            v(
                r * det::cos(std::f64::consts::FRAC_PI_2 * t),
                r * det::sin(std::f64::consts::FRAC_PI_2 * t),
                0.0,
            )
        };
        let s = built(
            vec![curve(arc), apex(Vec3::ZERO)],
            vec![
                line(Vec3::ZERO, v(r, 0.0, 0.0)),
                line(v(0.0, r, 0.0), Vec3::ZERO),
            ],
        );
        for q in grid(&s, 20) {
            assert!(
                q.z.abs() < 1e-9 && q.length() <= r + 1e-4,
                "{q:?} off the quarter disc"
            );
        }
        let quarter = area(&s, 200);
        let want = std::f64::consts::PI * r * r / 4.0;
        assert!(
            (quarter - want).abs() < 2e-3 * want,
            "quarter disc area {quarter} vs {want}"
        );
        // A point given as a v-curve is the same patch.
        let s2 = built(
            vec![
                line(Vec3::ZERO, v(r, 0.0, 0.0)),
                line(v(0.0, r, 0.0), Vec3::ZERO),
            ],
            vec![curve(arc), apex(Vec3::ZERO)],
        );
        assert!((area(&s2, 200) - quarter).abs() < 1e-6);
    }

    /// Points where a patch has no side for them, a point that moves, and a point with a
    /// continuity condition are refused, never a panic.
    #[test]
    fn misplaced_points_are_refused() {
        struct Moving;
        impl NetCurve for Moving {
            fn point(&mut self, t: f64) -> Option<Vec3> {
                Some(Vec3::new(t, 0.0, 0.0))
            }
            fn is_point(&self) -> bool {
                true
            }
        }
        let (a, b, c) = (Vec3::ZERO, v(10.0, 0.0, 0.0), v(4.0, 8.0, 0.0));
        assert_eq!(
            refused(vec![apex(a), apex(c)], vec![]),
            NetworkSurfaceRefusal::PointMisplaced
        );
        assert_eq!(
            refused(vec![line(a, b), apex(c)], vec![apex(a), line(c, b)]),
            NetworkSurfaceRefusal::PointMisplaced
        );
        assert!(!matches!(
            network_surface(
                &Kernel::default(),
                vec![apex(c)],
                vec![line(a, c), line(c, b)],
                TOL
            ),
            Ok(Ok(_))
        ));
        assert_eq!(
            refused(vec![line(a, b), apex(c)], vec![line(a, c)]),
            NetworkSurfaceRefusal::PointMisplaced
        );
        // A point between two curves of its direction.
        let mid = refused(
            vec![
                line(a, b),
                apex(v(5.0, 4.0, 0.0)),
                line(v(0.0, 8.0, 0.0), v(10.0, 8.0, 0.0)),
            ],
            vec![],
        );
        assert_eq!(mid, NetworkSurfaceRefusal::PointInside { curve: u_id(1) });
        let moving = NetworkCurve {
            curve: Box::new(Moving),
            condition: None,
        };
        assert_eq!(
            refused(vec![line(a, b), moving], vec![]),
            NetworkSurfaceRefusal::PointMoves { curve: u_id(1) }
        );
        let with_g1 = NetworkCurve {
            curve: Box::new(PointCurve(c)),
            condition: Some(Condition::new(Continuity::G1, Box::new(Plane))),
        };
        assert_eq!(
            refused(vec![line(a, b), with_g1], vec![]),
            NetworkSurfaceRefusal::PointConditioned { curve: u_id(1) }
        );
    }

    /// Two curves loft straight between them; three or more pass smoothly through all; curves
    /// given running opposite ways are turned to agree.
    #[test]
    fn curves_one_way_are_lofted() {
        let ruled = built(
            vec![
                line(Vec3::ZERO, v(10.0, 0.0, 0.0)),
                line(v(10.0, 5.0, 2.0), v(0.0, 5.0, 2.0)),
            ],
            vec![],
        );
        assert_eq!(ruled.degrees().1, 1, "ruled between two curves");
        for q in grid(&ruled, 10) {
            assert!(
                (q.z - 0.4 * q.y).abs() < 1e-9,
                "{q:?}: a flat strip, not twisted"
            );
        }
        let arc = |z: f64, r: f64| {
            move |t: f64| {
                v(
                    r * det::cos(std::f64::consts::PI * t),
                    r * det::sin(std::f64::consts::PI * t),
                    z,
                )
            }
        };
        let fs: Vec<(f64, f64)> = vec![(0.0, 5.0), (4.0, 6.0), (8.0, 5.5), (12.0, 7.0)];
        let s = built(fs.iter().map(|&(z, r)| curve(arc(z, r))).collect(), vec![]);
        // Every section lies on the surface: its iso-curve at the section's parameter is close.
        let pts = grid(&s, 60);
        for &(z, r) in &fs {
            let f = arc(z, r);
            for k in 0..=10 {
                let p = f(f64::from(k) / 10.0);
                let d = pts
                    .iter()
                    .map(|q| q.distance(p))
                    .fold(f64::INFINITY, f64::min);
                assert!(
                    d < 0.3,
                    "section at z = {z} is {d} from the surface's samples"
                );
            }
        }
    }

    /// Three curves of one direction that meet end to end (an arc, and two lines up from its ends
    /// to a common top) are the sides of a patch: a loft through them in turn folded out far past
    /// them (#17220), so it is refused, naming the two that meet. Two of them that share a corner
    /// loft to a surface inside the curves' bounding box.
    #[test]
    fn curves_one_way_that_meet_end_to_end_are_refused_not_folded() {
        let (a, b, c) = (v(30.0, 0.0, 0.0), v(0.0, 30.0, 0.0), v(30.0, 15.0, 50.0));
        let arc = |t: f64| {
            v(
                30.0 * det::cos(std::f64::consts::FRAC_PI_2 * t),
                30.0 * det::sin(std::f64::consts::FRAC_PI_2 * t),
                0.0,
            )
        };
        assert_eq!(
            refused(vec![curve(arc), line(a, c), line(b, c)], vec![]),
            NetworkSurfaceRefusal::MeetAtEnd {
                a: u_id(0),
                b: u_id(1)
            }
        );
        let s = built(vec![curve(arc), line(a, c)], vec![]);
        // The box of the arc and the line: x and y 0 to 30, z 0 to 50.
        let inside = |q: Vec3| {
            let m = TOL.cross;
            (-m..=30.0 + m).contains(&q.x)
                && (-m..=30.0 + m).contains(&q.y)
                && (-m..=50.0 + m).contains(&q.z)
        };
        let pts = grid(&s, 40);
        for q in &pts {
            assert!(inside(*q), "{q:?} outside the curves' bounding box");
        }
        // It spans to the side across: the top and the arc's far end are on it.
        for p in [b, c] {
            assert!(
                pts.iter().any(|q| q.distance(p) < TOL.cross),
                "{p:?} not on the surface"
            );
        }
    }

    /// Two straight lines one way that end in one point, `(0, -30, 0)`, the second's end
    /// computed apart and stored one unit in the last place of 140 (2.8e-14) away in every
    /// coordinate (`x` and `z` are 0 there): the sides of a flat triangle with corners
    /// `(-90, -80, 140)` and `(90, -80, 140)`. The loft has three sides, and the side where
    /// the lines meet is the first line's end, stored once: every control point of that side
    /// of the net is that point bit for bit, so the net has a pole there and not a side
    /// 2.8e-14 long pointing where the rounding left it. The far side still runs between the
    /// lines' own starts, and the surface is the triangle's plane, whose offset is a plane at
    /// any distance (`det(I - d W) = 1`): certified regular (solidcraft#24714: stored twice,
    /// the corner made the offset "not proved regular").
    #[test]
    fn curves_one_way_that_end_in_one_point_loft_to_a_side_that_is_that_point() {
        use crate::offset::construction::sheets::{certify_regular, Regularity};
        let (a, b, top) = (
            v(-90.0, -80.0, 140.0),
            v(90.0, -80.0, 140.0),
            v(0.0, -30.0, 0.0),
        );
        let e = 140.0_f64.next_up() - 140.0;
        let apart = v(e, -30.0 - e, e);
        assert!(top.distance(apart) > 0.0 && top.distance(apart) < 1.0e-13);
        let s = built(vec![line(a, top), line(b, apart)], vec![]);
        let (n, m) = (s.n(), s.m());
        let at = |i: usize, j: usize| {
            let c = s.cpt(i, j).unwrap();
            (c.x, c.y, c.z)
        };
        // the net's four sides, as their control points
        let sides: [Vec<(f64, f64, f64)>; 4] = [
            (0..=m).map(|j| at(0, j)).collect(),
            (0..=m).map(|j| at(n, j)).collect(),
            (0..=n).map(|i| at(i, 0)).collect(),
            (0..=n).map(|i| at(i, m)).collect(),
        ];
        let one_point = |side: &Vec<(f64, f64, f64)>| side.iter().all(|p| *p == (0.0, -30.0, 0.0));
        assert_eq!(
            sides.iter().filter(|side| one_point(side)).count(),
            1,
            "{sides:?}"
        );
        // the side across runs from one line's start to the other's
        let corners: Vec<Vec3> = [(0, 0), (n, 0), (0, m), (n, m)]
            .iter()
            .map(|&(i, j)| {
                let (x, y, z) = at(i, j);
                v(x, y, z)
            })
            .collect();
        for p in [a, b] {
            assert!(
                corners.iter().any(|q| q.distance(p) < TOL.fit),
                "{p:?} is no corner of the net: {corners:?}"
            );
        }
        let k = Kernel::default();
        for d in [-12.0, 12.0, -1.0, 1.0] {
            assert_eq!(
                certify_regular(&k, &s, d, None).unwrap(),
                Regularity::Regular,
                "d={d}"
            );
        }
    }

    /// solidcraft#17053: two u-curves that meet at one end (a quarter arc and a line rising
    /// from its end) and one v-curve across their other ends. Where the v-curve ends on the arc
    /// only to rounding, a hair inside its start (the end of a line in a sketch on a tilted
    /// plane), it crosses the arc at its end all the same: the patch builds and passes through
    /// that corner, as it does where the v-curve ends exactly at the arc's start or a hair
    /// outside it. Before, the hair inside became a knot that far from the surface's edge and
    /// the build failed (status 1001, or "knots must not decrease"). The side where the arc and
    /// the line meet is that point, stored once: computed from each curve's end it was a side a
    /// rounding long whose control points zigzag, a net that doubles back on itself (SMLib's
    /// test #5), so that Stitch refused the face.
    #[test]
    fn one_cross_curve_ending_on_a_curve_to_rounding_crosses_it_at_its_end() {
        use crate::surface::surface::assert_valid::fails_net_fold_test;
        use crate::surface::surface::Surface as Whole;
        let r = 1500.0;
        let arc = move |t: f64| {
            let a = std::f64::consts::FRAC_PI_2 * (1.0 + t);
            v(r * det::cos(a), r * det::sin(a), 0.0)
        };
        let (corner, top) = (v(-r, 0.0, 0.0), v(-3000.0, 1500.0, 5000.0));
        for dx in [0.0, 1e-9, -1e-12, -1e-9, -1e-6] {
            let end = v(dx, r, 0.0);
            let s = network_surface(
                &Kernel::default(),
                vec![curve(arc), line(corner, top)],
                vec![line(top, end)],
                TOL,
            )
            .unwrap_or_else(|e| panic!("dx {dx}: {e:?}"))
            .unwrap_or_else(|e| panic!("dx {dx}: {e:?}"));
            assert!(
                !fails_net_fold_test(&Kernel::default(), &Whole::from(s.clone())).unwrap(),
                "dx {dx}: the net doubles back"
            );
            let s = s.nurb.as_ref().unwrap();
            let (n, m) = (s.n(), s.m());
            let at = |i: usize, j: usize| {
                let c = s.cpt(i, j).unwrap();
                v(c.x, c.y, c.z)
            };
            let sides: [Vec<Vec3>; 4] = [
                (0..=m).map(|j| at(0, j)).collect(),
                (0..=m).map(|j| at(n, j)).collect(),
                (0..=n).map(|i| at(i, 0)).collect(),
                (0..=n).map(|i| at(i, m)).collect(),
            ];
            let one_point = |side: &Vec<Vec3>| {
                side.iter().all(|p| *p == side[0]) && side[0].distance(corner) < 1e-9
            };
            assert_eq!(
                sides.iter().filter(|side| one_point(side)).count(),
                1,
                "dx {dx}: {sides:?}"
            );
            let (du, dv) = domain(s);
            let corners = [
                eval(s, du[0], dv[0]),
                eval(s, du[1], dv[0]),
                eval(s, du[0], dv[1]),
                eval(s, du[1], dv[1]),
            ];
            for p in [v(0.0, r, 0.0), top] {
                assert!(
                    corners.iter().any(|q| q.distance(p) < TOL.fit),
                    "dx {dx}: {p:?} is no corner: {corners:?}"
                );
            }
        }
        // Curves that end apart (by more than the crossing tolerance) keep the side between
        // their ends: no side of the net is one point.
        let lifted = v(-r, 0.0, 0.5);
        let s = built(
            vec![curve(arc), line(lifted, top)],
            vec![line(top, v(0.0, r, 0.0))],
        );
        let (n, m) = (s.n(), s.m());
        let at = |i: usize, j: usize| {
            let c = s.cpt(i, j).unwrap();
            v(c.x, c.y, c.z)
        };
        for side in [
            (0..=m).map(|j| at(0, j)).collect::<Vec<_>>(),
            (0..=m).map(|j| at(n, j)).collect(),
            (0..=n).map(|i| at(i, 0)).collect(),
            (0..=n).map(|i| at(i, m)).collect(),
        ] {
            assert!(side.iter().any(|p| *p != side[0]), "{side:?}");
        }
        // A v-curve ending well along the arc still crosses one curve at its end and the other
        // partway: refused, as before.
        let along = arc(0.3);
        assert_eq!(
            refused(vec![curve(arc), line(corner, top)], vec![line(top, along)]),
            NetworkSurfaceRefusal::CrossEndAndPartway
        );
    }

    /// solidcraft#17053: two radii of a quarter disc that meet at its centre, and the arc across
    /// their other ends as the one v-curve, fill the quarter disc: flat, inside it, with its
    /// area. The side at the centre is that point; built from both radii's ends, the arc's sag
    /// carried along the patch to it and the patch came out 1.5 % short of the disc.
    #[test]
    fn one_curved_cross_curve_over_two_curves_that_meet_fills_the_patch() {
        let r = 10.0;
        let arc = move |t: f64| {
            v(
                r * det::cos(std::f64::consts::FRAC_PI_2 * t),
                r * det::sin(std::f64::consts::FRAC_PI_2 * t),
                0.0,
            )
        };
        let s = built(
            vec![
                line(Vec3::ZERO, v(r, 0.0, 0.0)),
                line(Vec3::ZERO, v(0.0, r, 0.0)),
            ],
            vec![curve(arc)],
        );
        for q in grid(&s, 20) {
            assert!(
                q.z.abs() < 1e-9 && q.length() <= r + 1e-4,
                "{q:?} off the quarter disc"
            );
        }
        let quarter = area(&s, 200);
        let want = std::f64::consts::PI * r * r / 4.0;
        assert!(
            (quarter - want).abs() < 1e-3 * want,
            "quarter disc area {quarter} vs {want}"
        );
    }

    /// A 3 × 3 network: the Gordon surface passes through all six curves (within the fit
    /// tolerance), the interior ones included.
    #[test]
    fn gordon_surface_passes_through_every_curve() {
        let z = |x: f64, y: f64| 0.05 * x * x - 0.03 * y * y + 0.02 * x * y;
        let ux: Vec<f64> = vec![0.0, 4.0, 10.0];
        let vy: Vec<f64> = vec![0.0, 3.0, 8.0];
        let ucurve = |y: f64| move |t: f64| v(10.0 * t, y, z(10.0 * t, y));
        let vcurve = |x: f64| move |t: f64| v(x, 8.0 * t, z(x, 8.0 * t));
        let s = built(
            vy.iter().map(|&y| curve(ucurve(y))).collect(),
            ux.iter().rev().map(|&x| curve(vcurve(x))).collect(),
        );
        // The surface's iso-curves at the crossing parameters are the given curves.
        let (du, dv) = domain(&s);
        for &y in &vy {
            let f = ucurve(y);
            // Find the v of this curve by its start point.
            let start = f(0.0);
            let off = |w: f64| eval(&s, du[0], w).distance(start);
            let mut w = (0..=1000)
                .map(|k| dv[0] + (dv[1] - dv[0]) * f64::from(k) / 1000.0)
                .min_by(|a, b| off(*a).total_cmp(&off(*b)))
                .unwrap();
            let (mut lo, mut hi) = ((w - 0.002).max(dv[0]), (w + 0.002).min(dv[1]));
            for _ in 0..100 {
                let (a, b) = (lo + (hi - lo) / 3.0, hi - (hi - lo) / 3.0);
                if off(a) < off(b) {
                    hi = b;
                } else {
                    lo = a;
                }
            }
            w = (lo + hi) / 2.0;
            for k in 0..=20 {
                let q = eval(&s, du[0] + (du[1] - du[0]) * f64::from(k) / 20.0, w);
                assert!(
                    dist_to(q, &f) < 1e-4,
                    "y = {y}: {q:?} is {} off",
                    dist_to(q, &f)
                );
            }
        }
        for q in grid(&s, 10) {
            assert!(
                (q.z - z(q.x, q.y)).abs() < 0.05,
                "{q:?} strays from the network's surface"
            );
        }
    }

    /// A plane face along the x axis (normal +z, the face on the −y side): a frame for G1 and G2.
    struct Plane;
    impl CrossFace for Plane {
        fn frame(&mut self, _: Vec3, _: Vec3) -> Option<FaceFrame> {
            Some(FaceFrame {
                normal: v(0.0, 0.0, 1.0),
                outward: v(0.0, 1.0, 0.0),
                form: [0.0; 3],
            })
        }
    }

    /// A face whose normal is shorter than the moved code's floor ([`UNIT_FLOOR`]): refused as
    /// having no normal, as the SolidCraft copy refused it, not made unit.
    #[test]
    fn a_face_normal_below_the_unit_floor_is_refused() {
        struct Faint;
        impl CrossFace for Faint {
            fn frame(&mut self, _: Vec3, _: Vec3) -> Option<FaceFrame> {
                Some(FaceFrame {
                    normal: v(0.0, 0.0, 5e-10),
                    outward: v(0.0, 1.0, 0.0),
                    form: [0.0; 3],
                })
            }
        }
        let faint = NetworkCurve {
            curve: Box::new(F(|t: f64| lerp(v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0), t))),
            condition: Some(Condition::new(
                Continuity::G1,
                Box::new(Faint) as Box<dyn CrossFace>,
            )),
        };
        let r = refused(
            vec![faint, line(v(0.0, 5.0, 0.0), v(10.0, 5.0, 0.0))],
            vec![],
        );
        assert_eq!(r, NetworkSurfaceRefusal::FaceNoNormal { curve: u_id(0) });
        assert!(unit(v(2e-9, 0.0, 0.0)).is_some());
        assert!(unit(v(1e-9, 0.0, 0.0)).is_none());
    }

    /// A cylinder of radius R about the x axis, the face below its edge at (y = R, z = 0): it
    /// leaves the edge straight up (+z), bending toward the axis.
    struct Cylinder(f64);
    impl CrossFace for Cylinder {
        fn frame(&mut self, at: Vec3, _tangent: Vec3) -> Option<FaceFrame> {
            let n = unit(v(0.0, at.y, at.z))?;
            // Outward normal n; curvature −1/R in the direction around the axis, none along it.
            Some(FaceFrame {
                normal: n,
                outward: v(0.0, 0.0, 1.0),
                form: [0.0, 0.0, -1.0 / self.0],
            })
        }
    }

    fn deriv_v(s: &Surface, u: f64, h: f64) -> (Vec3, Vec3) {
        let f: Vec<Vec3> = (0..4).map(|k| eval(s, u, f64::from(k) * h)).collect();
        (
            (f[0] * -3.0 + f[1] * 4.0 - f[2]) / (2.0 * h),
            (f[0] * 2.0 - f[1] * 5.0 + f[2] * 4.0 - f[3]) / (h * h),
        )
    }

    /// G1: the surface leaves a plane edge tangent to the plane. G2 against a cylinder: the
    /// surface's normal curvature across the edge is the cylinder's, 1/R; with G1 only it is
    /// not.
    #[test]
    fn g1_and_g2_conditions_meet_the_face() {
        let edge = |c: Box<dyn CrossFace>, g| NetworkCurve {
            curve: Box::new(F(|t: f64| v(10.0 * t, 0.0, 0.0))),
            condition: Some(Condition::new(g, c)),
        };
        let s = built(
            vec![
                edge(Box::new(Plane), Continuity::G1),
                line(v(0.0, 10.0, 5.0), v(10.0, 10.0, 5.0)),
            ],
            vec![],
        );
        for k in 0..=10 {
            let u = f64::from(k) / 10.0;
            let (d1, _) = deriv_v(&s, u, 1e-5);
            let angle = det::asin(d1.z / d1.length()).to_degrees().abs();
            assert!(
                angle < 1e-3 && d1.y > 0.0,
                "u = {u}: leaves the plane at {angle}°"
            );
        }
        let r = 10.0;
        let cyl = |g| {
            let edge = NetworkCurve {
                curve: Box::new(F(move |t: f64| v(10.0 * t, r, 0.0))),
                condition: Some(Condition::new(
                    g,
                    Box::new(Cylinder(r)) as Box<dyn CrossFace>,
                )),
            };
            built(
                vec![edge, line(v(0.0, 3.0, 12.0), v(10.0, 3.0, 12.0))],
                vec![],
            )
        };
        let curvature = |s: &Surface, u: f64| {
            let (d1, d2) = deriv_v(s, u, 1e-4);
            // Curvature of the v-curve: |d1 × d2| / |d1|³.
            d1.cross(d2).length() / det::powi(d1.length(), 3)
        };
        let g2 = cyl(Continuity::G2);
        for k in 0..=4 {
            let kappa = curvature(&g2, f64::from(k) / 4.0);
            assert!(
                (kappa - 1.0 / r).abs() < 1e-3 / r,
                "G2: curvature {kappa} vs {}",
                1.0 / r
            );
        }
        let g1 = cyl(Continuity::G1);
        let kappa = curvature(&g1, 0.5);
        assert!(
            (kappa - 1.0 / r).abs() > 0.1 / r,
            "G1 alone does not match the curvature: {kappa}"
        );
    }

    /// A Coons patch with a G1 edge: the side curves leave the plane tangent to it (arcs), so the
    /// patch does too; a side curve that leaves it at an angle is refused, named.
    #[test]
    fn crossing_curves_must_agree_with_a_g1_face() {
        let edge = || NetworkCurve {
            curve: Box::new(F(|t: f64| v(10.0 * t, 0.0, 0.0))),
            condition: Some(Condition::new(
                Continuity::G1,
                Box::new(Plane) as Box<dyn CrossFace>,
            )),
        };
        // Arcs in x = const from (y, z) = (0, 0), tangent to +y, to (10, 5): centre (0, 12.5).
        let side = |x: f64| {
            move |t: f64| {
                let a = -std::f64::consts::FRAC_PI_2 + t * 0.927_295_218_001_612_2;
                v(x, 12.5 * det::cos(a), 12.5 + 12.5 * det::sin(a))
            }
        };
        let far = line(v(0.0, 10.0, 5.0), v(10.0, 10.0, 5.0));
        let s = built(vec![edge(), far], vec![curve(side(0.0)), curve(side(10.0))]);
        for k in 0..=10 {
            let (d1, _) = deriv_v(&s, f64::from(k) / 10.0, 1e-5);
            let angle = det::asin(d1.z / d1.length()).to_degrees().abs();
            assert!(angle < 0.01, "leaves the plane at {angle}°");
        }
        let far = line(v(0.0, 10.0, 5.0), v(10.0, 10.0, 5.0));
        let steep = line(v(0.0, 0.0, 0.0), v(0.0, 10.0, 5.0));
        let err = refused(vec![edge(), far], vec![steep, curve(side(10.0))]);
        assert!(
            matches!(err, NetworkSurfaceRefusal::LeavesFace { v, u, .. } if v == v_id(0) && u == u_id(0)),
            "{err:?}"
        );
    }

    /// Two straight pieces end to end, run by length, with a joint where they meet.
    struct TwoLines([Vec3; 3]);
    impl TwoLines {
        fn split(&self) -> f64 {
            let [a, b, c] = self.0;
            a.distance(b) / (a.distance(b) + b.distance(c))
        }
    }
    impl NetCurve for TwoLines {
        fn point(&mut self, t: f64) -> Option<Vec3> {
            let [a, b, c] = self.0;
            let j = self.split();
            Some(if t <= j {
                lerp(a, b, t / j)
            } else {
                lerp(b, c, (t - j) / (1.0 - j))
            })
        }

        fn joints(&self) -> Vec<f64> {
            vec![self.split()]
        }
    }

    /// A cross curve that crosses a G1 edge partway along, at a corner of its own, and runs on
    /// past the edge (#24163): the surface uses only its piece inside the network, so its
    /// tangent there is that piece's, not the mean of the two pieces at the corner. The piece
    /// inside is flat, along +y in the plane z = 0: the network is the flat square (built, not
    /// refused as leaving the face at 13.3°, half the 26.6° between the pieces). A smooth cross
    /// curve run on past the edge (the arc of `crossing_curves_must_agree_with_a_g1_face`
    /// continued below it) still builds the same surface as the arc that starts on the edge.
    #[test]
    fn a_cross_curve_with_a_corner_on_a_g1_edge_takes_the_tangent_of_its_piece_inside() {
        let edge = || NetworkCurve {
            curve: Box::new(F(|t: f64| v(10.0 * t, 0.0, 0.0))),
            condition: Some(Condition::new(
                Continuity::G1,
                Box::new(Plane) as Box<dyn CrossFace>,
            )),
        };
        let cornered = NetworkCurve {
            curve: Box::new(TwoLines([
                v(0.0, -10.0, 5.0),
                v(0.0, 0.0, 0.0),
                v(0.0, 10.0, 0.0),
            ])),
            condition: None,
        };
        let s = built(
            vec![edge(), line(v(0.0, 10.0, 0.0), v(10.0, 10.0, 0.0))],
            vec![cornered, line(v(10.0, 0.0, 0.0), v(10.0, 10.0, 0.0))],
        );
        for q in grid(&s, 20) {
            assert!(q.z.abs() < 1e-6, "{q:?} off the flat square");
        }
        // The arc from (y, z) = (0, 0), tangent to +y, to (10, 5) (centre (0, 12.5)), and the
        // same circle continued 0.4 rad below the edge: the edge crosses it partway along.
        let arc = |x: f64, from: f64| {
            move |t: f64| {
                let a = -std::f64::consts::FRAC_PI_2 + from + t * (0.927_295_218_001_612_2 - from);
                v(x, 12.5 * det::cos(a), 12.5 + 12.5 * det::sin(a))
            }
        };
        let far = || line(v(0.0, 10.0, 5.0), v(10.0, 10.0, 5.0));
        let on = built(
            vec![edge(), far()],
            vec![curve(arc(0.0, 0.0)), curve(arc(10.0, 0.0))],
        );
        let past = built(
            vec![edge(), far()],
            vec![curve(arc(0.0, -0.4)), curve(arc(10.0, 0.0))],
        );
        for k in 0..=10 {
            let (d1, _) = deriv_v(&past, f64::from(k) / 10.0, 1e-5);
            let angle = det::asin(d1.z / d1.length()).to_degrees().abs();
            assert!(
                angle < 0.01,
                "run on past the edge: leaves the plane at {angle}°"
            );
        }
        let gap = grid(&on, 20)
            .iter()
            .zip(grid(&past, 20))
            .map(|(p, q)| p.distance(q))
            .fold(0.0f64, f64::max);
        // within the fitting tolerance: the one-sided second difference is of first order in
        // the step (at most 1e-3 of the length), where the central one was of second
        assert!(
            gap < TOL.fit,
            "run on past the edge: {gap} from the arc on it"
        );
        // A kept part shorter than the curve's step (#24482 review): 10 mm along +y, then on
        // 10 m rising at atan(6/8) = 36.9°. The 10 mm are 1e-3 of the length, about one step
        // (a quarter of a 256th), so a stencil of the full step from either end of them would
        // read the rising piece; read within them, the tangent is +y at both ends.
        let short = NetworkCurve {
            curve: Box::new(TwoLines([
                v(0.0, 0.0, 0.0),
                v(0.0, 10.0, 0.0),
                v(0.0, 8010.0, 6000.0),
            ])),
            condition: None,
        };
        let Ok(mut t) = Track::new(v_id(0), short) else {
            panic!("the curve of two lines is measured");
        };
        let joint = 10.0 / 10010.0;
        assert!(t.step > joint / 2.0, "step {} vs kept {joint}", t.step);
        for s in [0.0, joint] {
            let Ok((d1, _)) = t.ders(s, [0.0, joint]) else {
                panic!("derivatives at {s}");
            };
            assert!(
                d1.y > 0.0 && d1.z.abs() < 1e-9 * d1.length(),
                "at {s}: {d1:?} leaves the kept piece"
            );
        }
    }

    /// `c` with its condition at the tangent strength `strength` (#24168).
    fn strong(mut c: NetworkCurve<'_>, strength: f64) -> NetworkCurve<'_> {
        if let Some(k) = c.condition.as_mut() {
            k.strength = strength;
        }
        c
    }

    /// `S_u`, `S_v` and `S_vv` at `(u, w)`, exact from the surface's spline.
    fn partials_v(s: &Surface, u: f64, w: f64) -> (Vec3, Vec3, Vec3) {
        let d = s.derivs(u, w, Side::Left, Side::Left, false, 1, 2).unwrap();
        (d[1][0], d[0][1], d[0][2])
    }

    /// A Coons patch with a G1 edge at the tangent strength `strength` (#24168): the edge along
    /// x on the plane z = 0 (outward +y), the far curve `(10 t, 10, 5 + 2 t²)` rising along it,
    /// and arcs in x = 0 and x = 10 leaving the plane tangent to it (+y) up to the far curve's
    /// ends. An arc tangent to +y at the origin through `(y, z) = (10, h)` has its centre at
    /// `(0, R)`, `R = (100 + h²) / (2 h)`, and turns from −90° to `atan2(h − R, 10)`. The step to
    /// the far curve changes along the edge, so the field is not in the fitting space.
    fn arcs_patch(strength: f64) -> Surface {
        let edge = strong(
            NetworkCurve {
                curve: Box::new(F(|t: f64| v(10.0 * t, 0.0, 0.0))),
                condition: Some(Condition::new(
                    Continuity::G1,
                    Box::new(Plane) as Box<dyn CrossFace>,
                )),
            },
            strength,
        );
        let side = |x: f64, h: f64| {
            let r = (100.0 + h * h) / (2.0 * h);
            let start = -std::f64::consts::FRAC_PI_2;
            let sweep = det::atan2(h - r, 10.0) - start;
            curve(move |t: f64| {
                let (sn, cs) = det::sin_cos(start + t * sweep);
                v(x, r * cs, r + r * sn)
            })
        };
        let far = curve(|t: f64| v(10.0 * t, 10.0, 5.0 + 2.0 * t * t));
        built(vec![edge, far], vec![side(0.0, 5.0), side(10.0, 7.0)])
    }

    /// Tangent strength on one direction (#24168), on [`arcs_patch`]: the surface leaves the
    /// plane tangent to it at strengths 0.25, 0.5, 2 and 3, within 0.01° (the field is fitted
    /// within 1e-4 of its size, about 0.006°, as at strength 1). Its cross derivative along the
    /// edge is the strength times the one at strength 1, at the crossings (the edge's ends) and
    /// between them. The field's data are `σ` times strength 1's: the natural tangent scaled,
    /// the crossing curves' end speeds scaled, so the corrections too (the crossings' shifts
    /// are rounding here: the arcs meet the curves exactly). The fit is linear in its data and
    /// its tolerance scales with the field, so it refines alike and the fitted field is `σ`
    /// times strength 1's everywhere, to rounding (1e-9 of the field), in its breaks (every
    /// eighth of the edge) and between them.
    #[test]
    fn tangent_strength_scales_the_cross_derivative_one_way() {
        let one = arcs_patch(1.0);
        let (du, dv) = domain(&one);
        for sigma in [0.25, 0.5, 2.0, 3.0] {
            let s = arcs_patch(sigma);
            assert_eq!(domain(&s), (du, dv));
            let size = (0..=40)
                .map(|k| partials_v(&one, du[0] + (du[1] - du[0]) * f64::from(k) / 40.0, dv[0]).1)
                .fold(0.0f64, |m, d| m.max(d.length()));
            let mut worst = [0.0f64; 2];
            let mut steepest = 0.0f64;
            for k in 0..=40 {
                let u = du[0] + (du[1] - du[0]) * f64::from(k) / 40.0;
                let (_, d, _) = partials_v(&s, u, dv[0]);
                let angle = det::asin(d.z.abs() / d.length()).to_degrees();
                steepest = steepest.max(angle);
                assert!(angle < 0.01 && d.y > 0.0, "σ = {sigma}, u = {u}: {angle}°");
                let (_, d1, _) = partials_v(&one, u, dv[0]);
                let off = d.distance(d1 * sigma) / (sigma * size);
                let at_break = k % 5 == 0;
                let slot = usize::from(!at_break);
                worst[slot] = worst[slot].max(off);
            }
            eprintln!(
                "σ = {sigma}: {steepest:.2e}° off the plane; |S_v − σ S_v(1)| / σ|S_v(1)| at breaks {:e}, between {:e}",
                worst[0], worst[1]
            );
            assert!(worst[0] < 1e-9 && worst[1] < 1e-9, "σ = {sigma}: {worst:?}");
        }
    }

    /// A wall (#24168): the edge along x at the foot of the vertical face y = 0 (the surface
    /// leaves it straight up, +z), the neighbouring curve 10 mm to the side at the same height.
    /// Across two curves the section is the quadratic with the edge's value and tangent and the
    /// neighbour's value: the tangent is `σ` times the step's length up, `T = (0, 0, 10 σ)`, the
    /// step `D = (0, 10, 0)`, so `z(v) = 10 σ v (1 − v)`. It rises `σ |D| / 4 = 2.5 σ` mm above
    /// the neighbour at mid-section, falling with the strength. The edge and the neighbour are
    /// lines and the field is constant, all in the fitting space, so the fits are exact and the
    /// overshoot is that to rounding (1e-9 mm).
    #[test]
    fn a_weaker_tangent_rises_less_above_a_neighbour_beside_a_wall() {
        let wall = || {
            Given(|_: Vec3| FaceFrame {
                normal: v(0.0, 1.0, 0.0),
                outward: v(0.0, 0.0, 1.0),
                form: [0.0; 3],
            })
        };
        let mut last = f64::INFINITY;
        for sigma in [3.0, 2.0, 1.0, 0.5, 0.25, 0.1] {
            let edge = strong(
                NetworkCurve {
                    curve: Box::new(F(|t: f64| v(10.0 * t, 0.0, 0.0))),
                    condition: Some(Condition::new(
                        Continuity::G1,
                        Box::new(wall()) as Box<dyn CrossFace>,
                    )),
                },
                sigma,
            );
            let s = built(
                vec![edge, line(v(0.0, 10.0, 0.0), v(10.0, 10.0, 0.0))],
                vec![],
            );
            let (du, dv) = domain(&s);
            let top = (0..=200)
                .map(|k| {
                    let w = dv[0] + (dv[1] - dv[0]) * f64::from(k) / 200.0;
                    eval(&s, (du[0] + du[1]) / 2.0, w).z
                })
                .fold(f64::NEG_INFINITY, f64::max);
            eprintln!(
                "wall: strength {sigma}, {top} mm above the neighbour (want {})",
                2.5 * sigma
            );
            assert!((top - 2.5 * sigma).abs() < 1e-9, "σ = {sigma}: {top}");
            assert!(top < last, "σ = {sigma}: {top} not below {last}");
            last = top;
        }
    }

    /// G2 with a tangent strength (#24168), against the cylinder of radius r = 10 of
    /// [`g1_and_g2_conditions_meet_the_face`]. The normal part of the second cross derivative is
    /// `II(σ d, σ d) = σ² II(d, d)` and the tangent `σ d`, so the normal curvature across the
    /// edge, `S_vv·N / |S_v|²`, is the face's `−1/r` at any strength. A loft (the field alone)
    /// and a Coons patch whose crossing curves are arcs of the cylinder (they follow its
    /// curvature, and their new end speed adds an acceleration along themselves only). Each
    /// field is constant along the straight edge, in the fitting space, and the crossing
    /// curves' end derivatives are the fits' end conditions, so the curvature is the face's to
    /// rounding (1e-6 of 1/r).
    ///
    /// The loft overhangs at 2 and does not fold (#24168 review): its section is the cubic with
    /// the edge's value, tangent `T = σ a ẑ` (`a = |D| = √193`, `D = (0, −7, 12)`), second
    /// derivative `K = −19.3 σ² ŷ` (the face's `σ² a² / r` toward the axis) and the far line's
    /// value, so with `E = D − T − K/2` its derivative is `S_v = T + K v + 3 E v²`. Its part
    /// along `D` reaches 0 at the far line at `σ = 1.3612` (the old check refused 2 there), but
    /// the section lies in the plane x = 0 square to `S_u` and `S_v` misses 0: its y part is 0 at
    /// `v = 0` and `v = 0.814`, where its z part is `σ a = 27.8` and −3.6. The surface is regular,
    /// `|S_u × S_v| / |S_u|` at least 2.54 mm per unit at 2 (the closed form at the same points),
    /// and the loft builds at 0.5, 1.3 and 2, as does the Coons patch, whose crossing arcs hold
    /// the sections.
    #[test]
    fn g2_with_a_tangent_strength_keeps_the_face_curvature() {
        let r = 10.0;
        let edge = |sigma: f64| {
            strong(
                NetworkCurve {
                    curve: Box::new(F(move |t: f64| v(10.0 * t, r, 0.0))),
                    condition: Some(Condition::new(
                        Continuity::G2,
                        Box::new(Cylinder(r)) as Box<dyn CrossFace>,
                    )),
                },
                sigma,
            )
        };
        let arc = |x: f64| {
            curve(move |t: f64| {
                let (sn, cs) = det::sin_cos(1.2 * t);
                v(x, r * cs, r * sn)
            })
        };
        let (sn, cs) = det::sin_cos(1.2);
        let far = || line(v(0.0, 3.0, 12.0), v(10.0, 3.0, 12.0));
        let a = 193.0_f64.sqrt();
        let sigma = 2.0;
        let closed = (0..=800)
            .map(|j| {
                let w = f64::from(j) / 800.0;
                let y = -19.3 * sigma * sigma * w + 3.0 * (9.65 * sigma * sigma - 7.0) * w * w;
                let z = sigma * a + 3.0 * (12.0 - sigma * a) * w * w;
                (y * y + z * z).sqrt()
            })
            .fold(f64::INFINITY, f64::min);
        let (least, steady) = least_normal(&built(vec![edge(sigma), far()], vec![]));
        eprintln!("G2 loft, σ = 2: |S_u × S_v| / |S_u| at least {least} (closed form {closed})");
        assert!(
            (least - closed).abs() < 1e-6 && steady,
            "{least} vs {closed}"
        );
        for sigma in [0.5, 1.3, 2.0] {
            let coons = built(
                vec![
                    edge(sigma),
                    line(v(0.0, r * cs, r * sn), v(10.0, r * cs, r * sn)),
                ],
                vec![arc(0.0), arc(10.0)],
            );
            let made = [
                ("coons", coons),
                ("loft", built(vec![edge(sigma), far()], vec![])),
            ];
            for (name, s) in made.iter().map(|(n, s)| (*n, s)) {
                let (du, dv) = domain(s);
                let mut worst = 0.0f64;
                for k in 0..=8 {
                    let u = du[0] + (du[1] - du[0]) * f64::from(k) / 8.0;
                    let (su, d1, d2) = partials_v(s, u, dv[0]);
                    let n = unit(su.cross(d1)).unwrap();
                    let kappa = d2.dot(n) / d1.length_squared();
                    worst = worst.max((kappa.abs() - 1.0 / r).abs() * r);
                    assert!(
                        (kappa.abs() - 1.0 / r).abs() < 1e-6 / r,
                        "{name}, σ = {sigma}, u = {u}: normal curvature {kappa} vs {}",
                        1.0 / r
                    );
                }
                eprintln!("G2 {name}, σ = {sigma}: |κ − 1/r| r at most {worst:e}");
            }
        }
    }

    /// Tangent strength on curves of both directions (#24168), on [`both_ways_strong`] (the
    /// plane, and the saddle that bends differently at the corner): at strengths 0.25, 0.5, 2
    /// and 3 on the first u-curve, on the first v-curve and on both, and 0.5 on one with 2 on
    /// the other, the surface leaves both faces tangent along both edges within 0.01°, as at
    /// strength 1. The cross derivative where the first u-curve meets the last v-curve is that
    /// v-curve's end speed, scaled by the u-curve's strength alone: `σ_u` times strength 1's
    /// there, to rounding (the corner of two plain curves is a crossing, a break of every fit).
    #[test]
    fn tangent_strength_both_ways_leaves_both_faces_tangent() {
        let mut cases: Vec<[f64; 2]> = Vec::new();
        for s in [0.25, 0.5, 2.0, 3.0] {
            cases.extend([[s, 1.0], [1.0, s], [s, s]]);
        }
        cases.extend([[0.5, 2.0], [2.0, 0.5]]);
        for c in [0.0, 0.01] {
            let one = both_ways(c);
            let (du, dv) = domain(&one);
            let (_, far1, _) = partials_v(&one, du[1], dv[0]);
            for strengths in &cases {
                let s = both_ways_strong(c, *strengths);
                assert_eq!(domain(&s), (du, dv));
                let mut worst = [0.0f64; 2];
                for k in 0..=40 {
                    let f = f64::from(k) / 40.0;
                    let (u, w) = (du[0] + (du[1] - du[0]) * f, dv[0] + (dv[1] - dv[0]) * f);
                    let off_u = normal_off(&s, u, dv[0], v(0.0, 0.0, 1.0));
                    let q = eval(&s, du[0], w);
                    let off_v = normal_off(&s, du[0], w, v(-c * q.y, 0.0, 1.0));
                    worst = [worst[0].max(off_u), worst[1].max(off_v)];
                    assert!(
                        off_u < 0.01 && off_v < 0.01,
                        "c = {c}, {strengths:?}: {off_u}° off the plane, {off_v}° off the saddle at {f}"
                    );
                }
                let (_, far, _) = partials_v(&s, du[1], dv[0]);
                let off = far.distance(far1 * strengths[0]) / (strengths[0] * far1.length());
                eprintln!(
                    "both ways c = {c}, {strengths:?}: {:.2e}° off the plane, {:.2e}° off the saddle, S_v at the crossing off σ_u times by {off:.1e}",
                    worst[0], worst[1]
                );
                assert!(
                    off < 1e-9,
                    "c = {c}, {strengths:?}: {far:?} vs {far1:?}: {off:e}"
                );
            }
        }
    }

    /// The corners of the known surfaces (#24168, [`conditions_both_ways_on_known_surfaces`])
    /// with tangent strengths 0.5 and 2 on the curve, on the cross curve and on both: the
    /// surface stays tangent to the known surface along both conditioned edges within 0.01°
    /// (the fields' tolerance). Away from the edges it is not the known surface: a strength
    /// other than 1 asks for another tangent length.
    #[test]
    fn tangent_strength_at_known_corners_stays_tangent() {
        let g1 = [true, false, true, false];
        for (name, kn) in [
            ("bilinear", bilinear(0.0)),
            ("sphere cap", sphere_cap()),
            ("torus patch", torus_patch()),
        ] {
            for strengths in [
                [0.5, 1.0],
                [1.0, 0.5],
                [0.5, 0.5],
                [2.0, 1.0],
                [1.0, 2.0],
                [2.0, 2.0],
            ] {
                let (us, vs) = known_curves(&kn, &[0.0, 1.0], &[0.0, 1.0], g1, even);
                let us = us.into_iter().map(|c| strong(c, strengths[0])).collect();
                let vs = vs.into_iter().map(|c| strong(c, strengths[1])).collect();
                let s = built(us, vs);
                let (angles, _) = known_report(&s, &kn, g1);
                eprintln!(
                    "{name}, {strengths:?}: {:.2e}° off along the edges",
                    angles[0]
                );
                assert!(angles[0] < 0.01, "{name}, {strengths:?}: {angles:?}");
            }
        }
    }

    /// Strength 1 is the construction without a strength (#24168): it takes the path that
    /// scales nothing. A strength one part in 2^40 above 1 takes the scaled path (end factors on
    /// the placements, the natural tangent multiplied) and gives the same surface to within
    /// 1e-9 mm, one way ([`arcs_patch`]) and both ways ([`both_ways_strong`]): the scaled path
    /// meets the plain one at 1.
    #[test]
    fn strength_one_is_the_construction_without_it() {
        let near = 1.0 + det::powi(2.0, -40);
        let gap = |a: &Surface, b: &Surface| {
            grid(a, 20)
                .iter()
                .zip(grid(b, 20))
                .map(|(p, q)| p.distance(q))
                .fold(0.0, f64::max)
        };
        let one_way = gap(&arcs_patch(1.0), &arcs_patch(near));
        let both = gap(
            &both_ways_strong(0.01, [1.0, 1.0]),
            &both_ways_strong(0.01, [near, near]),
        );
        eprintln!("strength 1 against 1 + 2^-40: {one_way:e} mm one way, {both:e} mm both ways");
        assert!(one_way < 1e-9 && both < 1e-9, "{one_way:e} {both:e}");
    }

    /// A tangent strength that is not a number from 0.1 to 3 is refused, naming the curve
    /// (#24168); the two bounds themselves build.
    #[test]
    fn strengths_out_of_range_are_refused() {
        let edge = |sigma: f64| {
            strong(
                NetworkCurve {
                    curve: Box::new(F(|t: f64| v(10.0 * t, 0.0, 0.0))),
                    condition: Some(Condition::new(
                        Continuity::G1,
                        Box::new(Plane) as Box<dyn CrossFace>,
                    )),
                },
                sigma,
            )
        };
        let far = || line(v(0.0, 10.0, 5.0), v(10.0, 10.0, 5.0));
        for sigma in [
            0.0,
            0.099,
            -1.0,
            3.001,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ] {
            let r = refused(vec![far(), edge(sigma)], vec![]);
            assert!(
                matches!(r, NetworkSurfaceRefusal::StrengthOutOfRange { curve, strength }
                    if curve == u_id(1) && (strength.to_bits() == sigma.to_bits())),
                "{sigma}: {r:?}"
            );
            // on a cross curve too, named in its own family
            let r = refused(
                vec![line(v(0.0, -1.0, 0.0), v(0.0, 11.0, 0.0))],
                vec![edge(sigma)],
            );
            assert!(
                matches!(r, NetworkSurfaceRefusal::StrengthOutOfRange { curve, .. } if curve == v_id(0)),
                "{sigma}: {r:?}"
            );
        }
        // The bounds build: the far line at (y, z) = (10, 20), where `α = σ 10 / √500` stays
        // below 2 up to 3 (at (10, 5) it is `3 · 10 / √125 = 2.68`, an overhang that builds as
        // well, [`a_strength_on_the_far_curve`]).
        for sigma in [MIN_STRENGTH, MAX_STRENGTH] {
            built(
                vec![edge(sigma), line(v(0.0, 10.0, 20.0), v(10.0, 10.0, 20.0))],
                vec![],
            );
        }
    }

    /// A face whose frame is given in closed form along an edge: its unit normal, outward
    /// direction and second fundamental form at a point (#23840 tests).
    struct Given<G: FnMut(Vec3) -> FaceFrame>(G);
    impl<G: FnMut(Vec3) -> FaceFrame> CrossFace for Given<G> {
        fn frame(&mut self, at: Vec3, _tangent: Vec3) -> Option<FaceFrame> {
            Some((self.0)(at))
        }
    }

    /// The angle (degrees) between the surface's normal at `(u, w)` and `n`, either sense, by
    /// central differences.
    fn normal_off(s: &Surface, u: f64, w: f64, n: Vec3) -> f64 {
        // the surface's own first derivatives (a difference quotient would span the short end
        // spans at a corner)
        let d = s.derivs(u, w, Side::Left, Side::Left, false, 1, 1).unwrap();
        let (su, sv) = (d[1][0], d[0][1]);
        let m = su.cross(sv);
        det::asin(m.cross(n).length() / (m.length() * n.length())).to_degrees()
    }

    /// The first u-curve and the first v-curve both G1 (#23840), the network the square
    /// [0, 10]^2 with its far curves z = 2 t^2 rising from the plane z = 0. With `c` = 0 both
    /// faces are that plane; with `c` = 0.01 the face beside the first v-curve is the saddle
    /// z = c x y over x < 0, tangent to the plane at the corner but bending differently there
    /// (its II(t, b) is c / (1 + c^2 y^2) where the plane's is 0). The last u-curve then starts
    /// along the saddle's slope, dz/dx = 10 c at (0, 10).
    fn both_ways(c: f64) -> Surface {
        both_ways_strong(c, [1.0, 1.0])
    }

    /// [`both_ways`] with the tangent strengths `[σ_u, σ_v]` on the first u-curve and the first
    /// v-curve (#24168).
    fn both_ways_strong(c: f64, [su, sv]: [f64; 2]) -> Surface {
        let plane = Given(|_: Vec3| FaceFrame {
            normal: v(0.0, 0.0, 1.0),
            outward: v(0.0, 1.0, 0.0),
            form: [0.0; 3],
        });
        let saddle = Given(move |at: Vec3| {
            let norm = (1.0 + det::powi(c * at.y, 2)).sqrt();
            FaceFrame {
                normal: v(-c * at.y, 0.0, 1.0) / norm,
                outward: v(1.0, 0.0, c * at.y) / norm,
                form: [0.0, c / (norm * norm), 0.0],
            }
        });
        let u0 = strong(
            NetworkCurve {
                curve: Box::new(F(|t: f64| v(10.0 * t, 0.0, 0.0))),
                condition: Some(Condition::new(
                    Continuity::G1,
                    Box::new(plane) as Box<dyn CrossFace>,
                )),
            },
            su,
        );
        let v0 = strong(
            NetworkCurve {
                curve: Box::new(F(|t: f64| v(0.0, 10.0 * t, 0.0))),
                condition: Some(Condition::new(
                    Continuity::G1,
                    Box::new(saddle) as Box<dyn CrossFace>,
                )),
            },
            sv,
        );
        // the far curves meet at (10, 10, 2 + 100 c)
        let u1 = curve(move |t: f64| v(10.0 * t, 10.0, 100.0 * c * t + 2.0 * t * t));
        let v1 = curve(move |t: f64| v(10.0, 10.0 * t, (2.0 + 100.0 * c) * t * t));
        built(vec![u0, u1], vec![v0, v1])
    }

    /// G1 on a curve and a cross curve that meet at a corner (#23840): the surface leaves both
    /// faces tangent to them all along both edges, within 0.01° (the fit's own tolerance, 1e-4
    /// of the cross derivative, is about 0.006°), also where the faces bend differently at the
    /// corner (the saddle), which the twist leaves to the fit's first span.
    #[test]
    fn conditions_on_both_ways_leave_both_faces_tangent() {
        for c in [0.0, 0.01] {
            let s = both_ways(c);
            let (du, dv) = domain(&s);
            for k in 0..=40 {
                let f = f64::from(k) / 40.0;
                let (u, w) = (du[0] + (du[1] - du[0]) * f, dv[0] + (dv[1] - dv[0]) * f);
                // along the first u-curve the plane's normal; along the first v-curve the saddle's
                let p = eval(&s, u, dv[0]);
                let off_u = normal_off(&s, u, dv[0], v(0.0, 0.0, 1.0));
                assert!(off_u < 0.01, "c = {c}: {off_u}° off the plane at {p:?}");
                let q = eval(&s, du[0], w);
                let off_v = normal_off(&s, du[0], w, v(-c * q.y, 0.0, 1.0));
                assert!(off_v < 0.01, "c = {c}: {off_v}° off the saddle at {q:?}");
            }
        }
    }

    /// G1 on the first curve of each direction with curves inside the network: five u-curves
    /// and two v-curves of the flat square [0, 10]^2, the first of each against the plane z = 0.
    /// The u-curves put knots inside the v-direction's plain interpolation, which the v-fit takes
    /// with its other breaks. The surface is the plane.
    #[test]
    fn conditions_on_both_ways_with_curves_inside() {
        let plane = |outward: Vec3| {
            Given(move |_: Vec3| FaceFrame {
                normal: v(0.0, 0.0, 1.0),
                outward,
                form: [0.0; 3],
            })
        };
        let flat = |a: Vec3, b: Vec3| curve(move |t: f64| lerp(a, b, t));
        let mut us = vec![NetworkCurve {
            curve: Box::new(F(|t: f64| v(10.0 * t, 0.0, 0.0))),
            condition: Some(Condition::new(
                Continuity::G1,
                Box::new(plane(v(0.0, 1.0, 0.0))) as Box<dyn CrossFace>,
            )),
        }];
        for y in [2.5, 5.0, 7.5, 10.0] {
            us.push(flat(v(0.0, y, 0.0), v(10.0, y, 0.0)));
        }
        let vs = vec![
            NetworkCurve {
                curve: Box::new(F(|t: f64| v(0.0, 10.0 * t, 0.0))),
                condition: Some(Condition::new(
                    Continuity::G1,
                    Box::new(plane(v(1.0, 0.0, 0.0))) as Box<dyn CrossFace>,
                )),
            },
            flat(v(10.0, 0.0, 0.0), v(10.0, 10.0, 0.0)),
        ];
        let s = built(us, vs);
        let (du, dv) = domain(&s);
        for i in 0..=10 {
            for j in 0..=10 {
                let (u, w) = (
                    du[0] + (du[1] - du[0]) * f64::from(i) / 10.0,
                    dv[0] + (dv[1] - dv[0]) * f64::from(j) / 10.0,
                );
                let p = eval(&s, u, w);
                assert!(p.z.abs() < 1e-9, "{p:?} off the plane");
            }
        }
    }

    /// The network of [`a_face_bending_sharply_at_a_corner_is_local`]: the flat square
    /// [0, 10]^2, the first u-curve G1 against the plane z = 0, the first v-curve G1 against
    /// z = c x y e^(-(x^2 + y^2) / r^2) over x < 0; and that face's slope along x = 0.
    fn sharp_corner(c: f64, r: f64) -> (Surface, impl Fn(f64) -> f64) {
        let (us, vs) = sharp_curves(c, r, [false, false]);
        (built(us, vs), move |y: f64| {
            c * y * det::exp(-y * y / (r * r))
        })
    }

    /// The curves of [`sharp_corner`]; with `far` the last u-curve (y = 10) and the last
    /// v-curve (x = 10) G1 against the plane z = 0 beyond them too.
    fn sharp_curves<'a>(
        c: f64,
        r: f64,
        far: [bool; 2],
    ) -> (Vec<NetworkCurve<'a>>, Vec<NetworkCurve<'a>>) {
        let plane = |outward: Vec3| {
            Given(move |_: Vec3| FaceFrame {
                normal: v(0.0, 0.0, 1.0),
                outward,
                form: [0.0; 3],
            })
        };
        // along x = 0: f_x = c y g and f_xy = c g (1 - 2 y^2 / r^2), g = e^(-y^2 / r^2)
        let bump = Given(move |at: Vec3| {
            let g = det::exp(-at.y * at.y / (r * r));
            let (fx, fxy) = (c * at.y * g, c * g * (1.0 - 2.0 * at.y * at.y / (r * r)));
            let norm = (1.0 + fx * fx).sqrt();
            FaceFrame {
                normal: v(-fx, 0.0, 1.0) / norm,
                outward: v(1.0, 0.0, fx) / norm,
                form: [0.0, fxy / (norm * norm), 0.0],
            }
        });
        let u0 = NetworkCurve {
            curve: Box::new(F(|t: f64| v(10.0 * t, 0.0, 0.0))),
            condition: Some(Condition::new(
                Continuity::G1,
                Box::new(plane(v(0.0, 1.0, 0.0))) as Box<dyn CrossFace>,
            )),
        };
        let v0 = NetworkCurve {
            curve: Box::new(F(|t: f64| v(0.0, 10.0 * t, 0.0))),
            condition: Some(Condition::new(
                Continuity::G1,
                Box::new(bump) as Box<dyn CrossFace>,
            )),
        };
        let edge = |a: Vec3, b: Vec3, outward: Option<Vec3>| NetworkCurve {
            curve: Box::new(F(move |t: f64| lerp(a, b, t))),
            condition: outward
                .map(|o| Condition::new(Continuity::G1, Box::new(plane(o)) as Box<dyn CrossFace>)),
        };
        let u1 = edge(
            v(0.0, 10.0, 0.0),
            v(10.0, 10.0, 0.0),
            far[0].then(|| v(0.0, -1.0, 0.0)),
        );
        let v1 = edge(
            v(10.0, 0.0, 0.0),
            v(10.0, 10.0, 0.0),
            far[1].then(|| v(-1.0, 0.0, 0.0)),
        );
        (vec![u0, u1], vec![v0, v1])
    }

    /// The bending face of [`sharp_curves`] along x = 0: its slope `f_x` and twist `f_xy` at `y`.
    fn sharp_face(c: f64, r: f64, y: f64) -> (f64, f64) {
        let g = det::exp(-y * y / (r * r));
        (c * y * g, c * g * (1.0 - 2.0 * y * y / (r * r)))
    }

    /// The fields' fit tolerance on the networks of [`sharp_curves`]: 1e-4 of the largest
    /// field, and every field there is the step to the curve across, 10 mm per unit.
    const SHARP_TOL_DER: f64 = 1e-3;

    /// How far the surface of [`sharp_curves`] may rise off the plane beyond 5 r, where every
    /// face is flat. Every curve and the plane faces' fields have z = 0, and a fit of zero data
    /// is zero, so only the bending face's field gives height. With the weights adding to 1
    /// ([`Weighted`]) the corners' twists cancel, and the height is `β(u) ρ_v(v) w_v` with `ρ_v`
    /// that field less its values at the crossings (0 at y = 0, below 1e-8 at y = 10). Beyond
    /// 5 r the field is below 10 c 5 r e^-25 (1e-8 for c, r ≤ 10) plus its fit error: within
    /// `SHARP_TOL_DER` at the fit's samples of each span ([`SAMPLES`]), and taken as 16/9 of it
    /// between them (the Hermite remainder `t²(1 − t)²` seen at the quarter points alone; the
    /// samples bound no other shape). `β` is at most 1/4 (`u (1 − u)`; with
    /// both v-curves conditioned `u (1 − u)²`, at most 4/27) and `w_v` at most 1. The weighted
    /// terms' fit adds up to `TOL.fit`.
    const SHARP_FLAT: f64 = 0.25 * (16.0 / 9.0 * SHARP_TOL_DER + 1e-8) + TOL.fit;

    /// G1 on a curve and a cross curve that meet at a corner where one face bends sharply and
    /// the other not at all (#23840). At the corner the faces are tangent, and their twists
    /// differ by c x 10 x 10 against fields of 10 (up to 1000 times the field). The surface
    /// leaves both faces tangent along both edges within 0.01° (the fields' tolerance, 1e-4 of
    /// the field, is about 0.006°), also at 1e-2 to 1e-7 of the edge from the corner, inside
    /// and outside the corner's smallest cell. Just inside the edges (0.5 % and 2 % in, half
    /// the edge or more from the corner) the tilt is within [`sharp_inside_bounds`]. The corner
    /// stays local: beyond 5 r from it, where both faces are flat, the surface is the plane.
    /// (Fed into the blends across the patch, the faces' mean twist made the middle sag by up
    /// to 9 mm.)
    ///
    /// Test change (#24604): c = 30 was refused as not fitted, its bending face's field (slope
    /// up to 3000 per unit at the corner, varying on the scale r) beyond 512 equal spans of the
    /// v-direction. The fit now refines only where it misses, which fits that field near the
    /// corner in few spans; the bounds below are derived for any c, so c = 30 is held to them
    /// as the others are.
    #[test]
    fn a_face_bending_sharply_at_a_corner_is_local() {
        for c in [0.3, 1.0, 3.0, 10.0, 30.0] {
            for r in [0.5, 1.0, 2.0] {
                let (s, slope) = sharp_corner(c, r);
                let (du, dv) = domain(&s);
                let at =
                    |f: f64, g: f64| (du[0] + (du[1] - du[0]) * f, dv[0] + (dv[1] - dv[0]) * g);
                // more samples near the corner, where the faces differ
                let near = (2..=7).map(|k| det::powi(10.0, -k));
                let along = (0..=80).map(|k| det::powi(f64::from(k) / 80.0, 2));
                for f in along.chain(near) {
                    let (u, w) = at(f, f);
                    let p = eval(&s, u, dv[0]);
                    let off_u = normal_off(&s, u, dv[0], v(0.0, 0.0, 1.0));
                    assert!(
                        off_u < 0.01,
                        "c = {c}, r = {r}: {off_u}° off the plane at {p:?}"
                    );
                    let q = eval(&s, du[0], w);
                    let off_v = normal_off(&s, du[0], w, v(-slope(q.y), 0.0, 1.0));
                    assert!(
                        off_v < 0.01,
                        "c = {c}, r = {r}: {off_v}° off the bending face at {q:?}"
                    );
                }
                for k in 20..=40 {
                    let f = f64::from(k) / 40.0;
                    for d in [0.005, 0.02] {
                        let (plane_bound, bend_bound) = sharp_inside_bounds(c, r, f, d);
                        let (u, w) = at(f, d);
                        let off = normal_off(&s, u, w, v(0.0, 0.0, 1.0));
                        assert!(
                            off < plane_bound,
                            "c = {c}, r = {r}: {off}° off the plane {d} in at {f}, bound {plane_bound}°"
                        );
                        let (u, w) = at(d, f);
                        let q = eval(&s, u, w);
                        let (fx, fxy) = sharp_face(c, r, q.y);
                        let off = normal_off(&s, u, w, v(-fx, -q.x * fxy, 1.0));
                        assert!(
                            off < bend_bound,
                            "c = {c}, r = {r}: {off}° off the bending face {d} in at {f}, bound {bend_bound}°"
                        );
                    }
                }
                for i in 0..=20 {
                    for j in 0..=20 {
                        let (u, w) = at(f64::from(i) / 20.0, f64::from(j) / 20.0);
                        let p = eval(&s, u, w);
                        assert!(
                            p.y < 5.0 * r || p.z.abs() < 1e-6,
                            "c = {c}, r = {r}: {p:?} off the plane"
                        );
                    }
                }
            }
        }
        // No test reaches CornerNotFitted, and none can cheaply: the corner's cell needs
        // `tol_der / (CORNER_PEAK s)` for a residual slope `s` at the corner, and goes below the
        // break floor (4e-12) only for `s` near 1e9 times the fields' tolerance. Away from the
        // corner the terms are the fields' splines times a weight that is smooth at the scale of
        // the distance to the corner, which the graded mesh resolves.
    }

    /// The bounds (degrees) on the tilt of [`sharp_curves`]'s surface at the fraction `f` along
    /// an edge and `d` in from it: off the plane inside its edge (v = d), and off the bending
    /// face inside its edge (u = d). The surface maps `(u, v)` to about `(10 u, 10 v)` in the
    /// plane, and its height is `β(u) ρ(v) w_v` ([`SHARP_FLAT`]), with `β = u (1 − u)`,
    /// `w_v = v² / (u² + v²)` and `ρ` the bending face's field less its crossings' values:
    /// `|ρ(v)| ≤ D v` and `|ρ'| ≤ D` with `D = 100 c` (its twist at the corner in network units;
    /// the field is `10 sin atan f_x`).
    ///
    /// Inside the plane's edge ([`Weighted`]): `w_v ≤ d² / u²` and `∂_v w_v ≤ 2 d / u²`, so
    /// `|∂_v z| ≤ β (D d · 2 d + D d²) / u² = 3 β D d² / u²`, the remainder after the squared
    /// weight; and `|∂_u z| ≤ (|1 − 2u| + 2β / u) D d³ / u²`. Inside the bending face's edge the
    /// face's normal at the same point is `(−f_x, −x f_xy, 1)`, and the surface's slopes differ
    /// from it by `|f_x| (2 d + 3 d² / v²)` across (the across operator's own curvature, `2 d`,
    /// which G1 leaves free, and the weight's `3 d² / v²`) and `d² (10 |f_xy| (1 + d / v²) +
    /// 2 |f_x| d / v³)` along. Each bound is the angle of those slopes over 10 mm per unit,
    /// times a safety factor of 1.25 for the steps taken as exact (the plane map, the normal
    /// taken from the slopes alone), plus 0.01° for the fits.
    fn sharp_inside_bounds(c: f64, r: f64, f: f64, d: f64) -> (f64, f64) {
        let big_d = 100.0 * c;
        let beta = f * (1.0 - f);
        let zv = 3.0 * beta * big_d * d * d / (f * f);
        let zu = ((1.0 - 2.0 * f).abs() + 2.0 * beta / f) * big_d * d * d * d / (f * f);
        // the angle (degrees) of a slope (mm per mm)
        let angle = |slope: f64| (1.25 * det::atan(slope)).to_degrees() + 0.01;
        let (fx, fxy) = sharp_face(c, r, 10.0 * f);
        let across = fx.abs() * (2.0 * d + 3.0 * d * d / (f * f));
        let along =
            d * d * (10.0 * fxy.abs() * (1.0 + d / (f * f)) + 2.0 * fx.abs() * d / (f * f * f));
        (
            angle(det::hypot(zu, zv) / 10.0),
            angle(det::hypot(across, along)),
        )
    }

    /// Three and four sides G1 on [`sharp_curves`] (#23840): the far u-curve, and then the far
    /// v-curve too, against the plane, so the bending face's field meets two conditioned
    /// curves (`a = v (1 − v)`) and at its corner the faces disagree. Tangent to its face along
    /// every conditioned edge within 0.01° (the fields' tolerance, about 0.006°), also near the
    /// corners; flat beyond 5 r within [`SHARP_FLAT`]. (With the weight `b` the plain distance
    /// from a field's own edge, the weights added to less than 1 and the mean twist stayed in
    /// the surface: 0.27 mm off the plane beyond 5 r at c = 1, 2.7 mm at c = 10.)
    #[test]
    fn conditions_on_three_and_four_sides_where_the_faces_disagree() {
        for far in [[true, false], [true, true]] {
            for c in [1.0, 10.0] {
                for r in [0.5, 1.0, 2.0] {
                    let (us, vs) = sharp_curves(c, r, far);
                    let s = built(us, vs);
                    let (du, dv) = domain(&s);
                    let at =
                        |f: f64, g: f64| (du[0] + (du[1] - du[0]) * f, dv[0] + (dv[1] - dv[0]) * g);
                    let near = (2..=7).map(|k| det::powi(10.0, -k));
                    let along = (0..=80).map(|k| det::powi(f64::from(k) / 80.0, 2));
                    let up = v(0.0, 0.0, 1.0);
                    for f in along.chain(near).flat_map(|f| [f, 1.0 - f]) {
                        let mut edges = vec![("first u", at(f, 0.0)), ("last u", at(f, 1.0))];
                        if far[1] {
                            edges.push(("last v", at(1.0, f)));
                        }
                        for (name, (u, w)) in edges {
                            let off = normal_off(&s, u, w, up);
                            assert!(off < 0.01, "{far:?} c = {c}, r = {r}: {off}° off the plane on the {name} curve at {f}");
                        }
                        let (u, w) = at(0.0, f);
                        let q = eval(&s, u, w);
                        let off = normal_off(&s, u, w, v(-sharp_face(c, r, q.y).0, 0.0, 1.0));
                        assert!(
                            off < 0.01,
                            "{far:?} c = {c}, r = {r}: {off}° off the bending face at {q:?}"
                        );
                    }
                    for i in 0..=20 {
                        for j in 0..=20 {
                            let (u, w) = at(f64::from(i) / 20.0, f64::from(j) / 20.0);
                            let p = eval(&s, u, w);
                            assert!(
                                p.y < 5.0 * r || p.z.abs() < SHARP_FLAT,
                                "{far:?} c = {c}, r = {r}: {p:?} off the plane, bound {SHARP_FLAT}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// The same network given with its curves reversed and in the other order, both ways
    /// (#23840): the network orders and orients them, so the surface is the same, to rounding.
    #[test]
    fn conditions_both_ways_with_curves_reversed_and_out_of_order() {
        struct Rev(Box<dyn NetCurve>);
        impl NetCurve for Rev {
            fn point(&mut self, t: f64) -> Option<Vec3> {
                self.0.point(1.0 - t)
            }
        }
        let flip = |cs: Vec<NetworkCurve<'static>>| -> Vec<NetworkCurve<'static>> {
            cs.into_iter()
                .rev()
                .map(|c| NetworkCurve {
                    curve: Box::new(Rev(c.curve)),
                    condition: c.condition,
                })
                .collect()
        };
        let kn = sphere_cap();
        let (qs, ps) = (&[0.0, 0.4, 1.0], &[0.0, 0.25, 0.6, 1.0]);
        let g1 = [true, false, true, false];
        let (us, vs) = known_curves(&kn, qs, ps, g1, even);
        let plain = built(us, vs);
        let (us, vs) = known_curves(&kn, qs, ps, g1, even);
        let (mut us, vs) = (flip(us), flip(vs));
        // and the u-curves out of order
        us.swap(0, 1);
        let other = built(us, vs);
        let (du, dv) = domain(&plain);
        let (eu, ev) = domain(&other);
        let lerp1 = |r: [f64; 2], f: f64| r[0] + (r[1] - r[0]) * f;
        // the second surface may run either way in each direction
        let gap = [(false, false), (false, true), (true, false), (true, true)]
            .iter()
            .map(|&(fu, fv)| {
                let mut worst = 0.0f64;
                for i in 0..=20 {
                    for j in 0..=20 {
                        let (a, b) = (f64::from(i) / 20.0, f64::from(j) / 20.0);
                        let p = eval(&plain, lerp1(du, a), lerp1(dv, b));
                        let (a, b) = (if fu { 1.0 - a } else { a }, if fv { 1.0 - b } else { b });
                        worst = worst.max(p.distance(eval(&other, lerp1(eu, a), lerp1(ev, b))));
                    }
                }
                worst
            })
            .fold(f64::INFINITY, f64::min);
        assert!(gap < 1e-9, "{gap}");
    }

    /// A known surface `K(p, q)` over `[0, 1]²` (#23840 tests): its point and first partials,
    /// the parameters of a point on it, and for any point the distance to it and its unit normal
    /// at the nearest point.
    #[derive(Clone)]
    struct Known {
        k: std::rc::Rc<dyn Fn(f64, f64) -> Vec3>,
        dk: std::rc::Rc<dyn Fn(f64, f64) -> (Vec3, Vec3)>,
        inv: std::rc::Rc<dyn Fn(Vec3) -> (f64, f64)>,
        near: std::rc::Rc<dyn Fn(Vec3) -> (f64, Vec3)>,
    }

    /// The bilinear surface `(10 p + shear q, 10 sin 60° q, 3 p q)`: over a rectangle with no
    /// shear, a 60° parallelogram with a shear of 5. Its sides are straight and run at constant
    /// speed, so arc length is its own parameter. Over the rectangle its cross-boundary fields
    /// are the network's natural tangents (the step to the next curve, square to the curve) and
    /// lie in the network's spaces with its curves: the construction gives it back to the fits'
    /// tolerance. Over the parallelogram the natural tangent takes the step's whole length,
    /// not its part square to the curve, and the corrections at the crossings are linear: the
    /// field is off by at most 0.0152 per unit (`√(75 + 9p²) − √(100 + 9p²)` less its chord at
    /// p = 1/2), and the surface by at most a quarter of that (the largest `β`), 0.0038 mm.
    fn bilinear(shear: f64) -> Known {
        let h = 10.0 * det::sin(std::f64::consts::FRAC_PI_3);
        let dk = move |p: f64, q: f64| (v(10.0, 0.0, 3.0 * q), v(shear, h, 3.0 * p));
        Known {
            k: std::rc::Rc::new(move |p, q| v(10.0 * p + shear * q, h * q, 3.0 * p * q)),
            dk: std::rc::Rc::new(dk),
            inv: std::rc::Rc::new(move |x: Vec3| {
                let q = x.y / h;
                ((x.x - shear * q) / 10.0, q)
            }),
            near: std::rc::Rc::new(move |x: Vec3| {
                let q = x.y / h;
                let p = (x.x - shear * q) / 10.0;
                let (a, b) = dk(p, q);
                // the height off it bounds the distance
                ((x.z - 3.0 * p * q).abs(), unit(a.cross(b)).unwrap())
            }),
        }
    }

    /// A cap of the sphere of radius 20 about (5, 5, −15), over the square [0, 10]².
    fn sphere_cap() -> Known {
        let (c, r) = (v(5.0, 5.0, -15.0), 20.0);
        let z =
            move |x: f64, y: f64| (r * r - (x - 5.0) * (x - 5.0) - (y - 5.0) * (y - 5.0)).sqrt();
        Known {
            k: std::rc::Rc::new(move |p, q| v(10.0 * p, 10.0 * q, z(10.0 * p, 10.0 * q) - 15.0)),
            dk: std::rc::Rc::new(move |p, q| {
                let (x, y) = (10.0 * p, 10.0 * q);
                let h = z(x, y);
                (
                    v(10.0, 0.0, -10.0 * (x - 5.0) / h),
                    v(0.0, 10.0, -10.0 * (y - 5.0) / h),
                )
            }),
            inv: std::rc::Rc::new(|x: Vec3| (x.x / 10.0, x.y / 10.0)),
            near: std::rc::Rc::new(move |x: Vec3| {
                ((x.distance(c) - r).abs(), unit(x - c).unwrap())
            }),
        }
    }

    /// A patch of the torus of radii 20 and 8 about the z axis: `θ = 0.5 p`, `φ = q − 0.3`.
    fn torus_patch() -> Known {
        let (big, small) = (20.0, 8.0);
        let at = move |p: f64, q: f64| {
            let (st, ct) = det::sin_cos(0.5 * p);
            let (sf, cf) = det::sin_cos(q - 0.3);
            (st, ct, sf, cf)
        };
        Known {
            k: std::rc::Rc::new(move |p, q| {
                let (st, ct, sf, cf) = at(p, q);
                let w = big + small * cf;
                v(w * ct, w * st, small * sf)
            }),
            dk: std::rc::Rc::new(move |p, q| {
                let (st, ct, sf, cf) = at(p, q);
                let w = big + small * cf;
                (
                    v(-w * st, w * ct, 0.0) * 0.5,
                    v(-small * sf * ct, -small * sf * st, small * cf),
                )
            }),
            inv: std::rc::Rc::new(move |x: Vec3| {
                let theta = det::atan2(x.y, x.x);
                let phi = det::atan2(x.z, det::hypot(x.x, x.y) - big);
                (theta / 0.5, phi + 0.3)
            }),
            near: std::rc::Rc::new(move |x: Vec3| {
                let ring = unit(v(x.x, x.y, 0.0)).unwrap() * big;
                ((x.distance(ring) - small).abs(), unit(x - ring).unwrap())
            }),
        }
    }

    /// The face of `kn` beside its side `q = 0` (`side` 0), `q = 1` (1), `p = 0` (2) or `p = 1`
    /// (3): its normal, and its tangent across the side, into the patch, as outward direction.
    fn known_face(kn: &Known, side: usize) -> Box<dyn CrossFace> {
        let (dk, inv) = (kn.dk.clone(), kn.inv.clone());
        Box::new(Given(move |at: Vec3| {
            let (p, q) = inv(at);
            let (kp, kq) = dk(p, q);
            let outward = match side {
                0 => kq,
                1 => -kq,
                2 => kp,
                _ => -kp,
            };
            FaceFrame {
                normal: unit(kp.cross(kq)).unwrap(),
                outward,
                form: [0.0; 3],
            }
        }))
    }

    /// The network of `kn`'s curves `q = qs[i]` (u-curves) and `p = ps[j]` (v-curves), each
    /// running at the speed `speed` gives its parameter; the sides in `g1` (`q = 0`, `q = 1`,
    /// `p = 0`, `p = 1`) G1 against `kn` beyond them.
    fn known_curves<'a>(
        kn: &Known,
        qs: &[f64],
        ps: &[f64],
        g1: [bool; 4],
        speed: fn(f64) -> f64,
    ) -> (Vec<NetworkCurve<'a>>, Vec<NetworkCurve<'a>>) {
        let cond =
            |side: usize| g1[side].then(|| Condition::new(Continuity::G1, known_face(kn, side)));
        let side_of = |i: usize, n: usize, first: usize| {
            if i == 0 {
                Some(first)
            } else if i + 1 == n {
                Some(first + 1)
            } else {
                None
            }
        };
        let us = qs
            .iter()
            .enumerate()
            .map(|(i, &q)| {
                let k = kn.k.clone();
                NetworkCurve {
                    curve: Box::new(F(move |t: f64| k(speed(t), q))),
                    condition: side_of(i, qs.len(), 0).and_then(cond),
                }
            })
            .collect();
        let vs = ps
            .iter()
            .enumerate()
            .map(|(j, &p)| {
                let k = kn.k.clone();
                NetworkCurve {
                    curve: Box::new(F(move |t: f64| k(p, speed(t)))),
                    condition: side_of(j, ps.len(), 2).and_then(cond),
                }
            })
            .collect();
        (us, vs)
    }

    fn even(t: f64) -> f64 {
        t
    }

    /// The worst angle (degrees) between the surface's normal and `kn`'s nearest normal at 0,
    /// 0.5 % and 2 % of the domain in from each side of `s` that lies on a G1 side of `kn`
    /// (`g1` as in [`known_curves`]), over 41 points along it; and the worst distance from the
    /// surface to `kn` on a 21 × 21 grid.
    fn known_report(s: &Surface, kn: &Known, g1: [bool; 4]) -> ([f64; 3], f64) {
        type Side = Box<dyn Fn(f64, f64) -> (f64, f64)>;
        let (du, dv) = domain(s);
        let lerp1 = |r: [f64; 2], f: f64| r[0] + (r[1] - r[0]) * f;
        let mut worst = [0.0f64; 3];
        // each side of s: a point on it at f along, and in by g
        let sides: Vec<Side> = vec![
            Box::new(move |f, g| (lerp1(du, f), lerp1(dv, g))),
            Box::new(move |f, g| (lerp1(du, f), lerp1(dv, 1.0 - g))),
            Box::new(move |f, g| (lerp1(du, g), lerp1(dv, f))),
            Box::new(move |f, g| (lerp1(du, 1.0 - g), lerp1(dv, f))),
        ];
        for side in &sides {
            let (p, q) = (kn.inv)({
                let (a, b) = side(0.5, 0.0);
                eval(s, a, b)
            });
            let on = [
                q.abs() < 1e-6,
                (q - 1.0).abs() < 1e-6,
                p.abs() < 1e-6,
                (p - 1.0).abs() < 1e-6,
            ];
            if !on.iter().zip(g1).any(|(o, g)| *o && g) {
                continue;
            }
            for (w, g) in worst.iter_mut().zip([0.0, 0.005, 0.02]) {
                for k in 0..=40 {
                    let (a, b) = side(f64::from(k) / 40.0, g);
                    let (_, n) = (kn.near)(eval(s, a, b));
                    *w = w.max(normal_off(s, a, b, n));
                }
            }
        }
        let far = grid(s, 20)
            .iter()
            .map(|p| (kn.near)(*p).0)
            .fold(0.0, f64::max);
        (worst, far)
    }

    /// Conditions both ways on known surfaces (#23840): the surface through a known surface's
    /// curves, G1 against it on a curve and a cross curve, is tangent to it along both and just
    /// inside them, and close to it. The bilinear surface lies in the network's spaces, so it
    /// comes back to the fits' tolerance (1e-5 mm, tangent 1e-4 of the field: about 0.006°):
    /// on the curves, inside, and everywhere. On the sphere cap and the torus the edges are
    /// tangent to that tolerance. Inside, the surface's section across an edge is the across
    /// operator's: the quadratic `g` with the known section `f`'s value and slope at the edge
    /// and its value at the far curve. Their difference has `e(0) = e'(0) = e(1) = 0` and
    /// `e''' = f'''`, so `e''(0) = −f'''/3` and `e'(δ)` is about `|f'''| δ / 3`. A circle of
    /// radius `ρ` run at speed `s` has `|f'''| = s³ / ρ²`, so the normal parts by about
    /// `(s / ρ)² δ / 3` radians a fraction `δ` in. The sphere cap's sections are circles of
    /// radius 19.36 to 20 run at up to 10.35 mm per unit, `(s / ρ)² ≤ 0.286`; the torus patch's
    /// are circles of radius 8 run at 8 (and of radius `w` run at `w / 2`), `(s / ρ)² ≤ 1`.
    /// The weights' remainder is second order in `δ` and, where the faces agree, carries no
    /// twist disagreement. The bound takes that estimate times 1.5 for the steps taken as
    /// exact, plus 0.01° for the fits.
    #[test]
    fn conditions_both_ways_on_known_surfaces() {
        let g1 = [true, false, true, false];
        let kn = bilinear(0.0);
        let (us, vs) = known_curves(&kn, &[0.0, 1.0], &[0.0, 1.0], g1, even);
        let s = built(us, vs);
        let (angles, far) = known_report(&s, &kn, g1);
        eprintln!("bilinear: angles {angles:?}, distance {far:e}");
        assert!(
            angles.iter().all(|a| *a < 0.01) && far < 1e-5,
            "{angles:?} {far}"
        );
        for (name, kn, bend) in [
            ("sphere cap", sphere_cap(), 0.286_f64),
            ("torus patch", torus_patch(), 1.0),
        ] {
            let (us, vs) = known_curves(&kn, &[0.0, 1.0], &[0.0, 1.0], g1, even);
            let s = built(us, vs);
            let (angles, _) = known_report(&s, &kn, g1);
            assert!(angles[0] < 0.01, "{name}: {angles:?}");
            for (a, d) in angles.iter().zip([0.0_f64, 0.005, 0.02]).skip(1) {
                let bound = 0.01 + (1.5 * bend * d / 3.0).to_degrees();
                assert!(*a < bound, "{name}: {a}° at {d} in, bound {bound}°");
            }
        }
    }

    /// The expected height of [`both_ways`]`(0.0)` (#23840): both faces are the plane z = 0
    /// and the far curves `z = 2 t²` over 10 mm, so every field lies in the plane and the
    /// weighted parts add no height. The height is the coarse Boolean sum's, `z₁(u) v² + z₁(v)
    /// u² − 2 u² v²`, with `z₁(x)` the far curve's height at the fraction `x` of its length, and
    /// its derivatives.
    fn planes_height(u: f64, w: f64) -> (f64, f64, f64) {
        // arc length of (10 t, 2 t²): ∫ √(100 + 16 t²)
        let len = |t: f64| t / 2.0 * (100.0 + 16.0 * t * t).sqrt() + 12.5 * det::asinh(0.4 * t);
        let total = len(1.0);
        let at = |x: f64| {
            let (mut lo, mut hi) = (0.0, 1.0);
            for _ in 0..80 {
                let m = (lo + hi) / 2.0;
                if len(m) / total < x {
                    lo = m;
                } else {
                    hi = m;
                }
            }
            (lo + hi) / 2.0
        };
        // z₁ and its derivative by the fraction of length: dt/dx = total / speed
        let z1 = |x: f64| {
            let t = at(x);
            (2.0 * t * t, 4.0 * t * total / (100.0 + 16.0 * t * t).sqrt())
        };
        let ((zu, dzu), (zw, dzw)) = (z1(u), z1(w));
        (
            zu * w * w + zw * u * u - 2.0 * u * u * w * w,
            dzu * w * w + 2.0 * zw * u - 4.0 * u * w * w,
            2.0 * zu * w + dzw * u * u - 4.0 * u * u * w,
        )
    }

    /// Two plane faces with far curves `z = 2 t²` (#23840; the network a review found 2.9° off
    /// the plane 0.5 % inside an edge): the height is the coarse Boolean sum's
    /// ([`planes_height`]) to the fits' tolerance, at the centre `0.5 z₁(0.5) − 0.125`, and its
    /// slopes across both edges at 0, 0.5 % and 2 % in are that sum's to the fields' tolerance
    /// (1e-4 of the field, 10 mm per unit). The weighted parts lie in the plane and tilt
    /// nothing.
    #[test]
    fn planes_with_rising_far_curves_keep_the_coarse_height() {
        let s = both_ways(0.0);
        let (du, dv) = domain(&s);
        let at = |f: f64, g: f64| (du[0] + (du[1] - du[0]) * f, dv[0] + (dv[1] - dv[0]) * g);
        let (cu, cw) = at(0.5, 0.5);
        let centre = eval(&s, cu, cw).z;
        let want = planes_height(0.5, 0.5).0;
        // Every field and its coarse part lie in the plane (z = 0, and a fit of zero data is
        // zero), so the height comes from the two far curves alone, each fitted within
        // TOL.fit and blended across with weights that add to 1 (`1 − v²` and `v²`); the
        // crossing points are exact.
        assert!(
            (centre - want).abs() < 2.0 * TOL.fit,
            "centre {centre} vs {want}"
        );
        let mut worst = [0.0f64; 3];
        for k in 0..=40 {
            let f = f64::from(k) / 40.0;
            for (slot, g) in worst.iter_mut().zip([0.0, 0.005, 0.02]) {
                for (a, b) in [(f, g), (g, f)] {
                    let (u, w) = at(a, b);
                    let d = s.derivs(u, w, Side::Left, Side::Left, false, 1, 1).unwrap();
                    let (z, zu, zw) = planes_height(a, b);
                    let off = (d[0][0].z - z)
                        .abs()
                        .max((d[1][0].z - zu).abs())
                        .max((d[0][1].z - zw).abs());
                    *slot = slot.max(off);
                }
            }
        }
        assert!(worst.iter().all(|w| *w < 1e-3), "{worst:?}");
    }

    /// The far-end corners and all four sides (#23840), on the bilinear surface over the
    /// rectangle: G1 on the last u-curve and the last v-curve, on the first u-curve and the last
    /// v-curve, and on all four sides, with two curves each way and with curves inside. Each is
    /// tangent on and inside every G1 side to the fields' tolerance (0.01°). Along the far sides
    /// the curves cross at an angle other than square (`K_p · K_q = 9 p q`), and the natural
    /// tangent takes the step's whole length: between the crossings the field is off by at most
    /// 0.0098 per unit (`√(75 + 9p²) − √(75 + 9p² − 81p²/109)` less its chord at p = 1/2) and
    /// the surface by a quarter of that (the largest `β`), 0.0025 mm. (With four sides each
    /// field meets two conditioned curves and its weight `a = s (1 − s)`. The weights add to 1
    /// on any number of sides ([`Weighted`]), so the corners' twists cancel.)
    #[test]
    fn conditions_both_ways_at_far_corners_and_on_all_sides() {
        type Case<'c> = (&'c str, [bool; 4], &'c [f64], &'c [f64]);
        let kn = bilinear(0.0);
        let cases: [Case; 5] = [
            (
                "last u, last v",
                [false, true, false, true],
                &[0.0, 1.0],
                &[0.0, 1.0],
            ),
            (
                "first u, last v",
                [true, false, false, true],
                &[0.0, 1.0],
                &[0.0, 1.0],
            ),
            ("four sides", [true; 4], &[0.0, 1.0], &[0.0, 1.0]),
            (
                "four sides, curves inside",
                [true; 4],
                &[0.0, 0.3, 0.7, 1.0],
                &[0.0, 0.5, 1.0],
            ),
            (
                "first u, first v, inside",
                [true, false, true, false],
                &[0.0, 0.4, 1.0],
                &[0.0, 0.25, 0.6, 1.0],
            ),
        ];
        for (name, g1, qs, ps) in cases {
            let (us, vs) = known_curves(&kn, qs, ps, g1, even);
            let s = built(us, vs);
            let (angles, far) = known_report(&s, &kn, g1);
            eprintln!("{name}: angles {angles:?}, distance {far:e}");
            assert!(
                angles.iter().all(|a| *a < 0.01) && far < 0.0025,
                "{name}: {angles:?} {far}"
            );
        }
        // the sphere cap with all four sides G1: tangent along every side
        let kn = sphere_cap();
        let (us, vs) = known_curves(&kn, &[0.0, 1.0], &[0.0, 1.0], [true; 4], even);
        let s = built(us, vs);
        let (angles, far) = known_report(&s, &kn, [true; 4]);
        eprintln!("sphere cap, four sides: angles {angles:?}, distance {far:e}");
        assert!(angles[0] < 0.01, "{angles:?}");
    }

    /// Curves that run at uneven speeds (`(t + t²) / 2`, half to three halves the mean), first
    /// cells of 1 % of each direction, and the 60° parallelogram (#23840). The network measures
    /// arc length, so on the rectangle the surface is the bilinear one to the fits' tolerance;
    /// on the parallelogram it is tangent on and inside the G1 sides to that tolerance, and off
    /// the surface by at most the natural tangent's error ([`bilinear`]: 0.0038 mm).
    #[test]
    fn conditions_both_ways_with_uneven_curves_and_a_small_first_cell() {
        fn uneven(t: f64) -> f64 {
            (t + t * t) / 2.0
        }
        let g1 = [true, false, true, false];
        for (shear, qs, ps, speed, near) in [
            (
                0.0,
                &[0.0, 1.0][..],
                &[0.0, 1.0][..],
                uneven as fn(f64) -> f64,
                1e-5,
            ),
            (
                0.0,
                &[0.0, 0.01, 1.0][..],
                &[0.0, 0.01, 1.0][..],
                even as fn(f64) -> f64,
                1e-5,
            ),
            (
                5.0,
                &[0.0, 1.0][..],
                &[0.0, 1.0][..],
                uneven as fn(f64) -> f64,
                0.0038,
            ),
            (
                5.0,
                &[0.0, 0.01, 1.0][..],
                &[0.0, 0.01, 1.0][..],
                even as fn(f64) -> f64,
                0.0038,
            ),
        ] {
            let kn = bilinear(shear);
            let (us, vs) = known_curves(&kn, qs, ps, g1, speed);
            let s = built(us, vs);
            let (angles, far) = known_report(&s, &kn, g1);
            eprintln!("shear {shear}, curves {qs:?}: angles {angles:?}, distance {far:e}");
            assert!(
                angles.iter().all(|a| *a < 0.01) && far < near,
                "{angles:?} {far}"
            );
        }
    }

    /// Faces that meet at an angle at a corner where conditions sit both ways (#23840): the
    /// first u-curve against the plane z = 0, the first v-curve against a plane through the y
    /// axis tilted by `alpha` about it. 5° is refused, naming both curves and the angle, before
    /// either curve is named as leaving the other's face.
    ///
    /// Where 0.05° builds, the u-curve is fitted with the tilted face's field `(cos α, 0,
    /// sin α)` as its end derivative, and the v-curve with the plane's field `(0, 1, 0)`, which
    /// is the v-curve's own direction. So at the corner the surface's normal is
    /// `(cos α, 0, sin α) × (0, 1, 0)`, the tilted face's: it is off the plane by `α` there and
    /// off the tilted face by nothing. Along the u-curve the surface takes the plane's field,
    /// so it is off the plane only in the end span of the u-curve's fit, which the mesh graded
    /// toward the corner keeps short: measured 0.0456° at 0.01 % of the edge, 0.0129° at
    /// 0.1 %, 0.0027° at 0.5 %, 4e-5° at 2 %. Along the v-curve it takes the tilted face's
    /// field, so it is tangent to that face all along. The bounds are those values plus the
    /// fields' tolerance (0.006°, rounded up to 0.01°).
    #[test]
    fn faces_creased_at_a_corner_are_refused() {
        let net = |alpha: f64| {
            let (s, c) = det::sin_cos(alpha.to_radians());
            let plane = Given(|_: Vec3| FaceFrame {
                normal: v(0.0, 0.0, 1.0),
                outward: v(0.0, 1.0, 0.0),
                form: [0.0; 3],
            });
            let tilted = Given(move |_: Vec3| FaceFrame {
                normal: v(-s, 0.0, c),
                outward: v(c, 0.0, s),
                form: [0.0; 3],
            });
            let u0 = NetworkCurve {
                curve: Box::new(F(|t: f64| v(10.0 * t, 0.0, 0.0))),
                condition: Some(Condition::new(
                    Continuity::G1,
                    Box::new(plane) as Box<dyn CrossFace>,
                )),
            };
            let v0 = NetworkCurve {
                curve: Box::new(F(|t: f64| v(0.0, 10.0 * t, 0.0))),
                condition: Some(Condition::new(
                    Continuity::G1,
                    Box::new(tilted) as Box<dyn CrossFace>,
                )),
            };
            (
                vec![u0, line(v(0.0, 10.0, 0.0), v(10.0, 10.0, 0.0))],
                vec![v0, line(v(10.0, 0.0, 0.0), v(10.0, 10.0, 0.0))],
                (s, c),
            )
        };
        // Graded end spans accommodate both 0.05° and 0.5°; the geometric
        // one-degree face-compatibility limit still refuses the 5° corner.
        let (us, vs, (sa, ca)) = net(0.05);
        let s = built(us, vs);
        let (du, dv) = domain(&s);
        assert!(eval(&s, du[0], dv[0]).length() < 1e-9);
        assert!(eval(&s, du[1], dv[0]).distance(v(10.0, 0.0, 0.0)) < 1e-9);
        let fs = [
            0.0, 1e-4, 1e-3, 0.005, 0.01, 0.02, 0.05, 0.1, 0.25, 0.5, 1.0,
        ];
        let lerp1 = |r: [f64; 2], f: f64| r[0] + (r[1] - r[0]) * f;
        let off_u: Vec<f64> = fs
            .iter()
            .map(|f| normal_off(&s, lerp1(du, *f), dv[0], v(0.0, 0.0, 1.0)))
            .collect();
        let off_v: Vec<f64> = fs
            .iter()
            .map(|f| normal_off(&s, du[0], lerp1(dv, *f), v(-sa, 0.0, ca)))
            .collect();
        let corner = off_u.first().copied().unwrap_or(f64::NAN);
        assert!((corner - 0.05).abs() < 0.01, "{off_u:?}");
        assert!(off_u.iter().all(|a| *a < 0.05 + 0.01), "{off_u:?}");
        assert!(
            fs.iter().zip(&off_u).all(|(f, a)| *f < 0.005 || *a < 0.01),
            "{off_u:?}"
        );
        assert!(off_v.iter().all(|a| *a < 0.01), "{off_v:?}");
        // Grading confines the 0.5° slope error to a narrower end span.
        let (us, vs, _) = net(0.5);
        built(us, vs);
        let (us, vs, _) = net(5.0);
        let r = refused(us, vs);
        assert!(
            matches!(r, NetworkSurfaceRefusal::CreasedCorner { u, v, degrees, .. }
                if u == u_id(0) && v == v_id(0) && (degrees - 5.0).abs() < 1e-6),
            "{r:?}"
        );
    }

    /// A crossing curve that leans out of a G1 face by less than the 1° that
    /// [`NetworkSurfaceRefusal::LeavesFace`] refuses (#23840): the first u-curve G1 against the
    /// plane z = 0, the first v-curve a straight line rising at `θ` from it. Its fit takes the
    /// face's tangent as end derivative, a slope error of `10 sin θ` per unit, which leaves
    /// `0.17 h · 10 sin θ` in the end span of width `h`. Equal spans stopped at
    /// 1/512 and refused 0.5°; graded end spans can narrow below that width, keeping
    /// the same 1e-5 mm tolerance. A kink away from the end is still refused.
    #[test]
    fn a_curve_leaning_out_of_a_face_is_fitted_by_grading() {
        let net = |theta: f64, kink: f64| {
            let rise = 10.0 * det::tan(theta.to_radians());
            let u0 = NetworkCurve {
                curve: Box::new(F(|t: f64| v(10.0 * t, 0.0, 0.0))),
                condition: Some(Condition::new(
                    Continuity::G1,
                    Box::new(Plane) as Box<dyn CrossFace>,
                )),
            };
            // straight, then bending up by `kink` per unit past 0.3
            let v0 = curve(move |t: f64| v(0.0, 10.0 * t, rise * t + kink * (t - 0.3).max(0.0)));
            let top = rise + 0.7 * kink;
            (
                vec![u0, line(v(0.0, 10.0, top), v(10.0, 10.0, 0.0))],
                vec![v0, line(v(10.0, 0.0, 0.0), v(10.0, 10.0, 0.0))],
            )
        };
        let (us, vs) = net(0.05, 0.0);
        built(us, vs);
        // At 0.5°, h < tol / (LEAN_PEAK * 10 tan(0.5°)) suffices:
        // about 5.7e-4 for tol = 1e-5, attainable by graded end spans.
        for theta in [0.2, 0.5, 0.9] {
            let (us, vs) = net(theta, 0.0);
            built(us, vs);
        }
        let (us, vs) = net(0.0, 6.0);
        let r = refused(us, vs);
        assert!(
            matches!(r, NetworkSurfaceRefusal::NotFitted { what: Fitted::Curve(id), .. } if id == v_id(0)),
            "{r:?}"
        );
    }

    /// Networks that can't be built are refused, naming the curves; none panics.
    #[test]
    fn bad_networks_are_refused() {
        let l = |a: [f64; 3], b: [f64; 3]| line(Vec3::from(a), Vec3::from(b));
        let miss = refused(
            vec![
                l([0.0, 0.0, 0.0], [10.0, 0.0, 0.0]),
                l([0.0, 5.0, 0.0], [10.0, 5.0, 0.0]),
            ],
            vec![
                l([0.0, 0.0, 0.0], [0.0, 5.0, 0.0]),
                l([10.0, 0.0, 1.0], [10.0, 5.0, 1.0]),
            ],
        );
        assert!(
            matches!(miss, NetworkSurfaceRefusal::Miss { a, b, .. }
                if (a == u_id(0) || a == u_id(1)) && b == v_id(1)),
            "{miss:?}"
        );
        assert!(!matches!(
            network_surface(
                &Kernel::default(),
                vec![l([0.0, 0.0, 0.0], [1.0, 0.0, 0.0])],
                vec![],
                TOL
            ),
            Ok(Ok(_))
        ));
        assert!(!matches!(
            network_surface(&Kernel::default(), vec![], vec![], TOL),
            Ok(Ok(_))
        ));
        let circle = curve(|t: f64| {
            let p = v(det::cos(6.3 * t), det::sin(6.3 * t), 0.0);
            if t >= 1.0 {
                v(1.0, 0.0, 0.0)
            } else {
                p
            }
        });
        assert_eq!(
            refused(vec![circle, l([0.0, 0.0, 1.0], [1.0, 0.0, 1.0])], vec![]),
            NetworkSurfaceRefusal::ClosedAndOpen {
                closed: u_id(0),
                open: u_id(1)
            }
        );
        assert_eq!(
            refused(
                vec![l([0.0; 3], [0.0; 3]), l([0.0, 0.0, 1.0], [1.0, 0.0, 1.0])],
                vec![]
            ),
            NetworkSurfaceRefusal::NoLength { curve: u_id(0) }
        );
        let nan = network_surface(
            &Kernel::default(),
            vec![
                l([f64::NAN, 0.0, 0.0], [1.0, 0.0, 0.0]),
                l([0.0, 0.0, 1.0], [1.0, 0.0, 1.0]),
            ],
            vec![],
            TOL,
        );
        assert!(!matches!(nan, Ok(Ok(_))));
        // A parabola crossing a line twice.
        let wave = curve(|t: f64| v(10.0 * t, 4.0 * det::powi(2.0 * t - 1.0, 2) - 1.0, 0.0));
        let twice = refused(
            vec![
                l([0.0, 0.0, 0.0], [10.0, 0.0, 0.0]),
                l([0.0, 5.0, 0.0], [10.0, 5.0, 0.0]),
            ],
            vec![l([0.0, 0.0, 0.0], [0.0, 5.0, 0.0]), wave],
        );
        assert!(
            matches!(twice, NetworkSurfaceRefusal::CrossTwice { .. }),
            "{twice:?}"
        );
        // One cross curve at the start of one section and the end of the other (#24164): the
        // sections can't be lined up through it (their mean crossing, 0.5, would place the cross
        // curve at their middles), so it is refused, naming the cross curve. Built, it ran
        // across the patch from corner to corner, not along it: with the first section bowed
        // (y = -2 sin(pi t)) the surface missed the arched cross curve by 0.63 mm.
        for first in [
            l([0.0, 0.0, 0.0], [10.0, 0.0, 0.0]),
            curve(|t: f64| v(10.0 * t, -2.0 * det::sin(std::f64::consts::PI * t), 0.0)),
        ] {
            let opposite = refused(
                vec![first, l([-10.0, 10.0, 0.0], [0.0, 10.0, 0.0])],
                vec![curve(|t: f64| {
                    v(0.0, 10.0 * t, 3.0 * det::sin(std::f64::consts::PI * t))
                })],
            );
            assert_eq!(
                opposite,
                NetworkSurfaceRefusal::CrossOppositeEnds { curve: v_id(0) }
            );
        }
        // Crossings at the same end of both sections, or partway along both, still build, and
        // the surface runs through the (arched) cross curve's top.
        let arch =
            |x: f64| curve(move |t: f64| v(x, 10.0 * t, 3.0 * det::sin(std::f64::consts::PI * t)));
        for x in [0.0, 4.0] {
            let s = built(
                vec![
                    l([0.0, 0.0, 0.0], [10.0, 0.0, 0.0]),
                    l([0.0, 10.0, 0.0], [10.0, 10.0, 0.0]),
                ],
                vec![arch(x)],
            );
            let top = v(x, 5.0, 3.0);
            let d = grid(&s, 60)
                .iter()
                .map(|q| q.distance(top))
                .fold(f64::INFINITY, f64::min);
            assert!(
                d < 0.3,
                "cross curve at x = {x}: its top is {d} from the surface"
            );
        }
        let bad_tol = network_surface(
            &Kernel::default(),
            vec![
                l([0.0; 3], [1.0, 0.0, 0.0]),
                l([0.0, 1.0, 0.0], [1.0, 1.0, 0.0]),
            ],
            vec![],
            Tolerances {
                cross: f64::NAN,
                fit: 1.0,
            },
        );
        assert!(bad_tol.is_err());
    }

    /// The height of a graph `z = f(x, y)` with its derivatives in closed form, `[f, f_x, f_y,
    /// f_xx, f_xy, f_yy]` (#40199 tests).
    type Height = fn(f64, f64) -> [f64; 6];

    /// The unit normal of the graph at `(x, y)` and its second fundamental form there on two
    /// tangent vectors, `n · S_xy = f_xy / w` with `w = √(1 + f_x² + f_y²)`: differential
    /// geometry of a graph, nothing of the construction's.
    fn graph_form(h: Height, x: f64, y: f64) -> (Vec3, impl Fn(Vec3, Vec3) -> f64) {
        let [_, fx, fy, fxx, fxy, fyy] = h(x, y);
        let w = (1.0 + fx * fx + fy * fy).sqrt();
        let form = move |a: Vec3, b: Vec3| {
            (fxx * a.x * b.x + fxy * (a.x * b.y + a.y * b.x) + fyy * a.y * b.y) / w
        };
        (v(-fx, -fy, 1.0) / w, form)
    }

    /// The graph `h` as the face beside a side that the patch leaves toward `inward` (in x, y).
    fn graph_face(h: Height, inward: Vec3) -> Box<dyn CrossFace> {
        struct Beside(Height, Vec3);
        impl CrossFace for Beside {
            fn frame(&mut self, at: Vec3, tangent: Vec3) -> Option<FaceFrame> {
                let (n, form) = graph_form(self.0, at.x, at.y);
                let t = unit(tangent)?;
                let b = n.cross(t);
                let b = if b.dot(self.1) < 0.0 { -b } else { b };
                Some(FaceFrame {
                    normal: n,
                    outward: b,
                    form: [form(t, t), form(t, b), form(b, b)],
                })
            }
        }
        Box::new(Beside(h, inward))
    }

    /// The network over `[x0, x1] × [y0, y1]` whose curves lie on the graph `h`: u-curves at the
    /// fractions `ys` of the height, v-curves at the fractions `xs` of the width, and the sides
    /// (`y = y0`, `y = y1`, `x = x0`, `x = x1`) held to the graphs `beside` at their orders.
    fn graph_net<'a>(
        h: Height,
        [[x0, x1], [y0, y1]]: [[f64; 2]; 2],
        (xs, ys): (&[f64], &[f64]),
        beside: [Option<(Height, Continuity)>; 4],
    ) -> (Vec<NetworkCurve<'a>>, Vec<NetworkCurve<'a>>) {
        let on = move |x: f64, y: f64| v(x, y, h(x, y)[0]);
        let inward = [
            v(0.0, 1.0, 0.0),
            v(0.0, -1.0, 0.0),
            v(1.0, 0.0, 0.0),
            v(-1.0, 0.0, 0.0),
        ];
        let cond =
            |side: usize| beside[side].map(|(f, g)| Condition::new(g, graph_face(f, inward[side])));
        let side_of = |f: f64, first: usize| {
            if f == 0.0 {
                Some(first)
            } else if f == 1.0 {
                Some(first + 1)
            } else {
                None
            }
        };
        let us = ys
            .iter()
            .map(|&f| NetworkCurve {
                curve: Box::new(F(move |t: f64| on(x0 + (x1 - x0) * t, y0 + (y1 - y0) * f))),
                condition: side_of(f, 0).and_then(cond),
            })
            .collect();
        let vs = xs
            .iter()
            .map(|&f| NetworkCurve {
                curve: Box::new(F(move |t: f64| on(x0 + (x1 - x0) * f, y0 + (y1 - y0) * t))),
                condition: side_of(f, 2).and_then(cond),
            })
            .collect();
        (us, vs)
    }

    /// The worst angle (degrees) between the surface and the graphs `beside` along its sides
    /// `[y = y0, y = y1, x = x0, x = x1]`, and the worst difference of normal curvature square to
    /// the side (per mm), over 401 points of each side and points crowding into its corners. The
    /// surface's curvature is read from its own first and second derivatives, `n · S_ww` for the
    /// parameter direction `w` that maps to the unit vector square to the side; the graph's is
    /// [`graph_form`]'s at the surface's point.
    fn seams(s: &Surface, beside: [Option<Height>; 4]) -> [[f64; 2]; 4] {
        let (du, dv) = domain(s);
        let mut fs: Vec<f64> = (0..=400).map(|k| f64::from(k) / 400.0).collect();
        for k in 1..=12 {
            let e = det::powi(0.1, k);
            fs.extend([e, 0.3 * e, 1.0 - e, 1.0 - 0.3 * e]);
        }
        let mut out = [[0.0f64; 2]; 4];
        for (side, (worst, face)) in out.iter_mut().zip(beside).enumerate() {
            let Some(h) = face else { continue };
            for &f in &fs {
                let along_u = side < 2;
                let (r, end) = if along_u { (du, dv) } else { (dv, du) };
                let (along, at) = (r[0] + (r[1] - r[0]) * f, end[side % 2]);
                let (a, b) = if along_u { (along, at) } else { (at, along) };
                let d = s.derivs(a, b, Side::Left, Side::Left, false, 2, 2).unwrap();
                let (su, sv) = (d[1][0], d[0][1]);
                let mut n = unit(su.cross(sv)).unwrap();
                if n.z < 0.0 {
                    n = -n;
                }
                let t = unit(if along_u { su } else { sv }).unwrap();
                let across = n.cross(t);
                // across = α su + β sv
                let (e, m, g) = (su.dot(su), su.dot(sv), sv.dot(sv));
                let (p, q) = (across.dot(su), across.dot(sv));
                let den = e * g - m * m;
                let (al, be) = ((p * g - q * m) / den, (q * e - p * m) / den);
                let own = n.dot(d[2][0]) * al * al
                    + 2.0 * n.dot(d[1][1]) * al * be
                    + n.dot(d[0][2]) * be * be;
                let x = d[0][0];
                let (want_n, form) = graph_form(h, x.x, x.y);
                let c = unit(want_n.cross(t)).unwrap();
                worst[0] = worst[0].max(det::asin(want_n.cross(n).length().min(1.0)).to_degrees());
                worst[1] = worst[1].max((own - form(c, c)).abs());
            }
        }
        out
    }

    /// The bowl `z = 0.01 (x² + y²)` of issue #40199.
    fn bowl(x: f64, y: f64) -> [f64; 6] {
        [0.01 * (x * x + y * y), 0.02 * x, 0.02 * y, 0.02, 0.0, 0.02]
    }

    /// A graph whose curvature and twist change along every side.
    fn wave(x: f64, y: f64) -> [f64; 6] {
        let ((sx, cx), (sy, cy)) = (det::sin_cos(0.2 * x), det::sin_cos(0.15 * y));
        [
            sx * cy,
            0.2 * cx * cy,
            -0.15 * sx * sy,
            -0.04 * sx * cy,
            -0.03 * cx * sy,
            -0.0225 * sx * cy,
        ]
    }

    fn level(_: f64, _: f64) -> [f64; 6] {
        [0.0; 6]
    }

    /// `z = 0.01 x y`: flat along both axes, with the twist `II(x, y) = 0.01` at the origin.
    fn saddle(x: f64, y: f64) -> [f64; 6] {
        [0.01 * x * y, 0.01 * y, 0.01 * x, 0.0, 0.01, 0.0]
    }

    const SQUARE: [[f64; 2]; 2] = [[-10.0, 10.0]; 2];
    const SIDES_ONLY: (&[f64], &[f64]) = (&[0.0, 1.0], &[0.0, 1.0]);

    /// G2 on all four sides (#40199): a patch in a hole of a known graph has the graph's tangent
    /// plane and its normal curvature square to the side all along each of the four, its corners
    /// included. The reference is the graph's closed form ([`graph_form`]) at the surface's
    /// point, against the surface's own second derivatives. The bounds are the issue's: 0.01°
    /// and 1e-4 per mm (it aims at the first and asks for the second at the side's middle; here
    /// both hold everywhere). Without G2 the wave's curvature misses by a hundred times that.
    #[test]
    fn curvature_on_all_four_sides_of_known_graphs() {
        let inside: (&[f64], &[f64]) = (&[0.0, 0.3, 1.0], &[0.0, 0.2, 0.7, 1.0]);
        // a curve through the middle each way, straight on the saddle: the interpolant's knot
        // there averages to a rounding off the curve's parameter
        let middles: (&[f64], &[f64]) = (&[0.0, 0.5, 1.0], &[0.0, 0.5, 1.0]);
        for (name, h) in [("bowl", bowl as Height), ("wave", wave), ("saddle", saddle)] {
            for net in [SIDES_ONLY, inside, middles] {
                let (us, vs) = graph_net(h, SQUARE, net, [Some((h, Continuity::G2)); 4]);
                let s = built(us, vs);
                for (side, [angle, bend]) in seams(&s, [Some(h); 4]).into_iter().enumerate() {
                    assert!(
                        angle < 0.01 && bend < 1e-4,
                        "{name}, {net:?}, side {side}: {angle}°, {bend} /mm"
                    );
                }
            }
        }
        let (us, vs) = graph_net(wave, SQUARE, SIDES_ONLY, [Some((wave, Continuity::G1)); 4]);
        let g1 = seams(&built(us, vs), [Some(wave); 4]);
        assert!(g1.iter().any(|[_, bend]| *bend > 1e-2), "{g1:?}");
    }

    /// The issue's own numbers for the bowl (#40199): across the seam at (10, 0) the section
    /// `z = 0.01 x²` has the curvature `0.02 / (1 + 0.04)^1.5 = 0.018858` per mm, and the bowl's
    /// area over the square is `∬ √(1 + 0.0004 r²) = 405.285` mm² (the series `400 (1 + 0.0002
    /// ⟨r²⟩ − 2·10⁻⁸ ⟨r⁴⟩ + 4·10⁻¹² ⟨r⁶⟩ − …)` with the means `200/3`, `56000/9` and
    /// `4800000/7` over the square). On the level sheet the patch is the 400 mm² square, with no
    /// curvature anywhere.
    #[test]
    fn curvature_on_all_four_sides_gives_the_bowls_numbers() {
        let patch = |h: Height| {
            let (us, vs) = graph_net(h, SQUARE, SIDES_ONLY, [Some((h, Continuity::G2)); 4]);
            built(us, vs)
        };
        let s = patch(bowl);
        let (du, dv) = domain(&s);
        let mid = (dv[0] + dv[1]) / 2.0;
        // x runs along u: its last end is the seam x = 10, and y = 0 is its middle by symmetry
        let d = s
            .derivs(du[1], mid, Side::Left, Side::Left, false, 2, 2)
            .unwrap();
        assert!(
            d[0][0].distance(v(10.0, 0.0, 1.0)) < TOL.fit,
            "{:?}",
            d[0][0]
        );
        let (su, suu) = (d[1][0], d[2][0]);
        let kappa = su.cross(suu).length() / det::powi(su.length(), 3);
        let want = 0.02 / det::powf(1.04, 1.5);
        assert!((kappa - want).abs() < 1e-4, "{kappa} against {want}");
        let a = area(&s, 60);
        assert!((a - 405.285).abs() < 0.001 * 405.285, "{a}");
        let s = patch(level);
        assert!((area(&s, 20) - 400.0).abs() < 1e-9);
        let flat = seams(&s, [Some(level as Height); 4]);
        assert!(flat.iter().flatten().all(|x| *x < 1e-9), "{flat:?}");
    }

    /// A curve inside the network each way, G2 on all four sides (#40199), the inner curves
    /// bulging off the bowl by `0.5 · 64 t³ (1 − t)³` mm: the bulge has value, slope and second
    /// derivative 0 where they leave the sides, so they fit the faces there, and they cross at
    /// their tops. The surface runs through both within the issue's 0.001 mm, and keeps the
    /// bowl's tangent and curvature on every side.
    #[test]
    fn curvature_on_all_four_sides_with_curves_inside() {
        let bulge = |t: f64| 32.0 * det::powi(t * (1.0 - t), 3);
        let across = move |t: f64| {
            let x = -10.0 + 20.0 * t;
            v(x, 0.0, bowl(x, 0.0)[0] + bulge(t))
        };
        let along = move |t: f64| {
            let y = -10.0 + 20.0 * t;
            v(0.0, y, bowl(0.0, y)[0] + bulge(t))
        };
        let (mut us, mut vs) =
            graph_net(bowl, SQUARE, SIDES_ONLY, [Some((bowl, Continuity::G2)); 4]);
        us.insert(1, curve(across));
        vs.insert(1, curve(along));
        let s = built(us, vs);
        for (side, [angle, bend]) in seams(&s, [Some(bowl as Height); 4]).into_iter().enumerate() {
            assert!(
                angle < 0.01 && bend < 1e-4,
                "side {side}: {angle}°, {bend} /mm"
            );
        }
        let (du, dv) = domain(&s);
        let at = |r: [f64; 2], f: f64| r[0] + (r[1] - r[0]) * f;
        // the inner curves cross the others at their middles, so they lie at the domain's
        for k in 0..=200 {
            let f = f64::from(k) / 200.0;
            let p = eval(&s, at(du, f), at(dv, 0.5));
            let q = eval(&s, at(du, 0.5), at(dv, f));
            let (off_p, off_q) = (dist_to(p, &across), dist_to(q, &along));
            assert!(
                off_p < 1e-3 && off_q < 1e-3,
                "{f}: {off_p}, {off_q} mm off the curves"
            );
        }
        let top = eval(&s, at(du, 0.5), at(dv, 0.5));
        assert!(top.distance(v(0.0, 0.0, 0.5)) < 1e-3, "{top:?}");
    }

    /// Faces that meet tangent at a corner and bend differently there (#40199): the level sheet
    /// beside `y = 0` and the saddle `z = 0.01 x y` beside `x = 0`, whose forms at the origin are
    /// 0 and the twist `II(x, y) = 0.01`. The saddle's normal curvature in the direction `θ` is
    /// `0.01 sin 2θ` there, 0.01 per mm at most. With G2 on both sides no surface has both, and
    /// the refusal names the corner, the two curves and that difference. With G1 on either it
    /// builds: tangent to both faces all along, and with the curvature of the one that asked for
    /// it, right into the corner.
    #[test]
    fn curvature_both_ways_is_refused_where_the_faces_bend_differently() {
        // on x = 10 it leaves the sheet's side with slope and second derivative 0, on y = 10 the
        // saddle's with the saddle's slope 0.1, straight as the saddle is there
        let sides: Height = |x, y| {
            let (c, dc, ddc) = (1e-4 * y * y * y, 3e-4 * y * y, 6e-4 * y);
            [x * c, c, x * dc, 0.0, dc, x * ddc]
        };
        let net = |gu, gv| {
            graph_net(
                sides,
                [[0.0, 10.0]; 2],
                SIDES_ONLY,
                [Some((level, gu)), None, Some((saddle, gv)), None],
            )
        };
        let (us, vs) = net(Continuity::G2, Continuity::G2);
        let r = refused(us, vs);
        assert!(
            matches!(r, NetworkSurfaceRefusal::CornerBends { u, v, at, difference }
                if u == u_id(0) && v == v_id(0)
                    && Vec3::from(at).length() < 1e-9
                    && (difference - 0.01).abs() < 1e-9),
            "{r:?}"
        );
        for (gu, gv) in [
            (Continuity::G2, Continuity::G1),
            (Continuity::G1, Continuity::G2),
        ] {
            let (us, vs) = net(gu, gv);
            let s = built(us, vs);
            let [on_level, _, on_saddle, _] =
                seams(&s, [Some(level), None, Some(saddle as Height), None]);
            let asked = if gu == Continuity::G2 {
                on_level
            } else {
                on_saddle
            };
            assert!(
                on_level[0] < 0.01 && on_saddle[0] < 0.01 && asked[1] < 1e-4,
                "{gu:?}, {gv:?}: {on_level:?}, {on_saddle:?}"
            );
        }
    }

    /// The G2 check does not depend on the tangent strength (#24168 review). A Coons patch whose
    /// crossing curves are straight lines leaning `θ` out of the plane z = 0, at a G2 edge on that
    /// plane: their normal curvature is 0 and so is the plane's, so the network builds at
    /// strength 1. At strength `σ` their placement's end slope is `σ` secants and its second
    /// derivative at the end is `4 (1 − σ)` secants per unit, so the curve's acceleration along
    /// itself is no longer 0, and its part along the plane's normal, `sin θ s'' / s'²` per
    /// length, read as normal curvature, reached `4 sin θ (1 − σ) / (σ² L)`: 0.0063 per mm at
    /// θ = 0.01°, σ = 0.1, past the check's 0.02 / 14.2 mm. The check reads the curve on its
    /// strength-1 placement, so every lean that builds at strength 1 builds at every strength.
    #[test]
    fn the_g2_check_does_not_depend_on_the_strength() {
        for theta in [0.01, 0.05, 0.1] {
            let h = 10.0 * det::tan(f64::to_radians(theta));
            for sigma in [1.0, 0.5, 0.25, 0.1] {
                let edge = strong(
                    NetworkCurve {
                        curve: Box::new(F(|t: f64| v(10.0 * t, 0.0, 0.0))),
                        condition: Some(Condition::new(
                            Continuity::G2,
                            Box::new(Plane) as Box<dyn CrossFace>,
                        )),
                    },
                    sigma,
                );
                let r = network_surface(
                    &Kernel::default(),
                    vec![edge, line(v(0.0, 10.0, h), v(10.0, 10.0, h))],
                    vec![
                        line(v(0.0, 0.0, 0.0), v(0.0, 10.0, h)),
                        line(v(10.0, 0.0, 0.0), v(10.0, 10.0, h)),
                    ],
                    TOL,
                )
                .unwrap();
                assert!(r.is_ok(), "θ = {theta}°, σ = {sigma}: {r:?}");
            }
        }
    }

    /// A G1 edge on the plane z = 0 at `y` (the face on the side away from `toward`, outward
    /// toward it along y), at the tangent strength `strength` (#24168).
    fn plane_edge<'a>(y: f64, toward: f64, strength: f64) -> NetworkCurve<'a> {
        let out = if toward > y { 1.0 } else { -1.0 };
        strong(
            NetworkCurve {
                curve: Box::new(F(move |t: f64| v(10.0 * t, y, 0.0))),
                condition: Some(Condition::new(
                    Continuity::G1,
                    Box::new(Given(move |_: Vec3| FaceFrame {
                        normal: v(0.0, 0.0, 1.0),
                        outward: v(0.0, out, 0.0),
                        form: [0.0; 3],
                    })) as Box<dyn CrossFace>,
                )),
            },
            strength,
        )
    }

    /// The least of `S_v·D̂` over a grid (21 along, 801 across), `D` the step from `v = 0` to
    /// `v = 1` at each `u`, from the surface's exact derivatives.
    fn least_along_step(s: &Surface) -> f64 {
        let (du, dv) = domain(s);
        let mut least = f64::INFINITY;
        for i in 0..=20 {
            let u = du[0] + (du[1] - du[0]) * f64::from(i) / 20.0;
            let step = unit(eval(s, u, dv[1]) - eval(s, u, dv[0])).unwrap();
            for j in 0..=800 {
                let w = dv[0] + (dv[1] - dv[0]) * f64::from(j) / 800.0;
                least = least.min(partials_v(s, u, w).1.dot(step));
            }
        }
        least
    }

    /// The least of `|S_u × S_v| / |S_u|` (the part of `S_v` square to the curves) over a grid
    /// (21 along, 801 across), from the surface's exact derivatives, and whether the normal
    /// turns by less than 90° between neighbouring points across (it does not reverse).
    fn least_normal(s: &Surface) -> (f64, bool) {
        let (du, dv) = domain(s);
        let (mut least, mut steady) = (f64::INFINITY, true);
        for i in 0..=20 {
            let u = du[0] + (du[1] - du[0]) * f64::from(i) / 20.0;
            let mut last: Option<Vec3> = None;
            for j in 0..=800 {
                let w = dv[0] + (dv[1] - dv[0]) * f64::from(j) / 800.0;
                let (su, sv, _) = partials_v(s, u, w);
                let n = su.cross(sv);
                least = least.min(n.length() / su.length());
                steady &= last.is_none_or(|m| m.dot(n) > 0.0);
                last = Some(n);
            }
        }
        (least, steady)
    }

    /// The least length of `p0 + w (p1 − p0)` over `w` in `[0, 1]`: the least `|S_v|` of a
    /// quadratic section whose derivative runs from `p0` to `p1`.
    fn least_on_segment(p0: Vec3, p1: Vec3) -> f64 {
        let e = p1 - p0;
        let w = (-p0.dot(e) / e.length_squared()).clamp(0.0, 1.0);
        (p0 + e * w).length()
    }

    /// The strength and the largest that fits of a fold refusal on `curve`.
    fn folds(r: NetworkSurfaceRefusal, curve: CurveId) -> (f64, f64) {
        match r {
            NetworkSurfaceRefusal::StrengthFolds {
                curve: c,
                strength,
                largest,
            } if c == curve => (strength, largest),
            other => panic!("not a fold of {curve:?}: {other:?}"),
        }
    }

    /// A strength that would fold a loft is refused (#24168 review). The edge on the plane
    /// z = 0 at y = 0 and the far line at y = 10 in that plane: the natural tangent is the step
    /// `D = (0, 10, 0)` itself, so the section is `y(v) = 10 (σ v + (1 − σ) v²)` with
    /// `y'(v) = 10 (σ + 2 (1 − σ) v)`, least at the far line, `10 (2 − σ)`, and `S_v` runs
    /// along y, square to `S_u`. At 1.9 it is 1: the loft builds and `S_v·D̂` is at least 1
    /// (lines and a constant field are exact in the fit: to 1e-6). At 2 it is 0 at the far line
    /// and at 3 it is 0 at `v = ¾` (the surface runs 1.25 mm past the line and back over
    /// itself): the normal vanishes, both are refused, and the largest strength that fits is 2,
    /// less the field's tolerance (1e-4 of `σ |D|` in `|S_v|`, so within 2e-3 below 2). At 2.5
    /// it is 0 at `v = 5/6`, on no corner of the check's cells (multiples of 2^-6 of a patch),
    /// where `S_v` is within the tolerance (2.5e-3) only in a band 1.7e-4 wide: the normal turns over
    /// across it, which refuses it too ([`folds_across`]).
    #[test]
    fn a_strength_that_would_fold_a_loft_is_refused() {
        let loft = |sigma: f64| {
            (
                vec![
                    plane_edge(0.0, 10.0, sigma),
                    line(v(0.0, 10.0, 0.0), v(10.0, 10.0, 0.0)),
                ],
                vec![],
            )
        };
        let (us, vs) = loft(1.9);
        let least = least_along_step(&built(us, vs));
        eprintln!("σ = 1.9: S_v·D̂ at least {least}");
        assert!((least - 1.0).abs() < 1e-6, "{least}");
        for sigma in [2.0, 2.5, 3.0] {
            let (us, vs) = loft(sigma);
            let (strength, largest) = folds(refused(us, vs), u_id(0));
            eprintln!("σ = {sigma}: refused, the largest that fits {largest}");
            assert!(
                strength == sigma && largest < 2.0 && largest > 2.0 - 2e-3,
                "{largest}"
            );
        }
    }

    /// A section that runs past its neighbour and comes back builds (#24168 review): the far
    /// line at the angle `φ` above the plane, at `(y, z) = (10, h)` with `h = 10 tan φ`, so
    /// `D = (0, 10, h)`. The natural tangent is `L = |D|` along +y, and the section's derivative
    /// `S_v = σ L ŷ (1 − 2v) + 2 D v` runs along the segment from `(σ L, 0)` to `(20 − σ L, 2h)`
    /// in `(y, z)`. Past `σ = 2 / cos φ` (2.0076 at 5°, 2.3094 at 30°) its part along `D` turns
    /// negative before the far line, which the old check refused. The segment misses 0, so
    /// `S_v` never vanishes, and `S_u = 10 x̂` is square to it: the surface is regular, with
    /// `|S_u × S_v| / |S_u|` at least the segment's distance from 0 (1.659 at 5° and 2.1, 1.309
    /// at 5° and 3, 7.903 at 30° and 3, mm per unit). The built surface follows that to the
    /// grid's step (lines and a constant field are exact in the fit), and its normal does not
    /// reverse. At 30° and 3 the normal at the far line points against the normal at the edge
    /// (`S_v·ŷ = 20 − σ L < 0` there): it turns past 90°, which is no fold. At 5° and 2 the
    /// section stops short of an overhang and its least `S_v·D̂` is `L (2 − 2 cos φ)`.
    #[test]
    fn a_section_that_overhangs_its_neighbour_builds() {
        let loft = |degrees: f64, sigma: f64| {
            let h = 10.0 * det::tan(f64::to_radians(degrees));
            built(
                vec![
                    plane_edge(0.0, 10.0, sigma),
                    line(v(0.0, 10.0, h), v(10.0, 10.0, h)),
                ],
                vec![],
            )
        };
        let h = 10.0 * det::tan(f64::to_radians(5.0));
        let len = (100.0 + h * h).sqrt();
        let least = least_along_step(&loft(5.0, 2.0));
        let want = len * (2.0 - 2.0 * 10.0 / len);
        eprintln!("5°, σ = 2: S_v·D̂ at least {least} (want {want})");
        assert!((least - want).abs() < 1e-6, "{least} vs {want}");
        for (degrees, sigma) in [(5.0, 2.1), (5.0, 3.0), (30.0, 3.0)] {
            let h = 10.0 * det::tan(f64::to_radians(degrees));
            let l = (100.0 + h * h).sqrt();
            let want = least_on_segment(v(0.0, sigma * l, 0.0), v(0.0, 20.0 - sigma * l, 2.0 * h));
            let s = loft(degrees, sigma);
            let (least, steady) = least_normal(&s);
            eprintln!(
                "{degrees}°, σ = {sigma}: |S_u × S_v| / |S_u| at least {least} (want {want})"
            );
            assert!(
                least > want * (1.0 - 1e-6) && least < want + 1e-3 && steady,
                "{degrees}°, σ = {sigma}: {least} vs {want}"
            );
            if degrees == 30.0 {
                let (du, dv) = domain(&s);
                let normal = |w: f64| {
                    let (su, sv, _) = partials_v(&s, du[0], w);
                    su.cross(sv)
                };
                assert!(normal(dv[0]).dot(normal(dv[1])) < 0.0, "turns past 90°");
            }
        }
    }

    /// Two conditioned ends and three curves (#24168 review), all in the plane z = 0 with the
    /// natural tangents along the steps. Both ends: the section is the cubic Hermite with end
    /// slopes `σ₀` and `σ₁` steps, increasing for both in `[0, 3]` but `3` and `3`, where its
    /// slope is `30 (1 − 2v)²`, 0 at the midline: refused, the largest strength that fits on
    /// the first curve just below 3 with the other at 3; 3 with 2.9 builds. Three curves at
    /// y = 0, 5, 10: the operator is the cubic through the three with slope `10 σ` at the edge,
    /// `y(v) = 10 v + 20 (σ − 1) v (v − ½)(v − 1)`, whose slope `10 − 5 (σ − 1)` at the inner
    /// curve (the end segment's other end) is 0 at 3: refused, largest just below 3; 2.9 builds
    /// with the slope at least 0.5 mm per unit there.
    #[test]
    fn both_ends_and_three_curves_fold_at_three() {
        let both = |a: f64, b: f64| vec![plane_edge(0.0, 10.0, a), plane_edge(10.0, 0.0, b)];
        let (_, largest) = folds(refused(both(3.0, 3.0), vec![]), u_id(0));
        eprintln!("both ends at 3: the largest that fits {largest}");
        assert!(largest < 3.0 && largest > 3.0 - 3e-3, "{largest}");
        let least = least_along_step(&built(both(3.0, 2.9), vec![]));
        assert!(least > 0.0, "3 and 2.9: {least}");
        let three = |sigma: f64| {
            vec![
                plane_edge(0.0, 10.0, sigma),
                line(v(0.0, 5.0, 0.0), v(10.0, 5.0, 0.0)),
                line(v(0.0, 10.0, 0.0), v(10.0, 10.0, 0.0)),
            ]
        };
        let (_, largest) = folds(refused(three(3.0), vec![]), u_id(0));
        eprintln!("three curves at 3: the largest that fits {largest}");
        assert!(largest < 3.0 && largest > 3.0 - 3e-3, "{largest}");
        let least = least_along_step(&built(three(2.9), vec![]));
        eprintln!("three curves at 2.9: S_v·D̂ at least {least}");
        assert!((least - 0.5).abs() < 1e-6, "{least}");
    }

    /// With crossing curves the surface is not the operator (#24168 review): a Coons patch
    /// whose crossing lines run along the step, in the plane z = 0, at strength 3. The field is
    /// constant, so between crossings the operator carries nothing the crossings do not, and
    /// every section is the crossing lines' placement, the Hermite map of end slopes 3 and 1:
    /// slope `10 (3 − 8v + 6v²)`, least `10/3` at `v = 2/3`. It builds. Two conditioned edges
    /// at 3 put both ends of each crossing line's map at 3: it stands still at the middle
    /// ([`Monotone::with_end_factors`]), so `S_v = 0` there: refused naming the first edge.
    /// Strength 1's lines run at 10 per unit, so between the two surfaces ([`check_folds`])
    /// `S_v` at the middle is `10 (1 − τ)` and comes within the field's tolerance (1e-4 of
    /// `σ |D| = 30`, 3e-3) at `τ = 1 − 3e-4`: the largest strength that fits, `1 + 2τ`, is
    /// 6e-4 below 3, within 3e-3.
    #[test]
    fn crossing_curves_carry_the_section_past_the_operator() {
        let sides = || {
            vec![
                line(v(0.0, 0.0, 0.0), v(0.0, 10.0, 0.0)),
                line(v(10.0, 0.0, 0.0), v(10.0, 10.0, 0.0)),
            ]
        };
        let s = built(
            vec![
                plane_edge(0.0, 10.0, 3.0),
                line(v(0.0, 10.0, 0.0), v(10.0, 10.0, 0.0)),
            ],
            sides(),
        );
        let least = least_along_step(&s);
        eprintln!("coons at 3: S_v·D̂ at least {least} (want {})", 10.0 / 3.0);
        assert!((least - 10.0 / 3.0).abs() < 1e-3, "{least}");
        let r = refused(
            vec![plane_edge(0.0, 10.0, 3.0), plane_edge(10.0, 0.0, 3.0)],
            sides(),
        );
        let (strength, largest) = folds(r, u_id(0));
        eprintln!("coons at 3 and 3: refused, the largest that fits {largest}");
        assert!(
            strength == 3.0 && largest < MAX_STRENGTH && largest > MAX_STRENGTH - 3e-3,
            "{largest}"
        );
    }

    /// Crossing curves whose ends were moved onto their crossings (#24168 review): the two G1
    /// edges of [`crossing_curves_carry_the_section_past_the_operator`] at 3 and 3, but the
    /// crossing lines run from y = 0.008 to 9.992, inside a crossing tolerance of 0.01. Each
    /// crossing is the gap's mid-point, so each line is moved by −0.004 along y at its first
    /// crossing and +0.004 at its last, the move spread linearly: 0.008 per unit of the network
    /// parameter. The placement stands still at the middle as before, so there the lines'
    /// derivative is that move alone, `S_v = 0.008 ŷ` (lines, a cubic placement and a linear
    /// move are exact in the fit), square to `S_u = 10 x̂`. That is above the field's tolerance
    /// (1e-4 of `σ |D| = 30`, 3e-3): the surface is regular and builds, `|S_u × S_v| / |S_u|`
    /// least at that midline, 0.008. With exact crossings it stands still and is refused.
    #[test]
    fn crossing_curves_moved_onto_their_crossings_keep_moving_at_three() {
        let tol = Tolerances {
            cross: 0.01,
            fit: 1e-5,
        };
        let us = vec![plane_edge(0.0, 10.0, 3.0), plane_edge(10.0, 0.0, 3.0)];
        let vs = vec![
            line(v(0.0, 0.008, 0.0), v(0.0, 9.992, 0.0)),
            line(v(10.0, 0.008, 0.0), v(10.0, 9.992, 0.0)),
        ];
        let s = network_surface(&Kernel::default(), us, vs, tol)
            .unwrap()
            .unwrap();
        let s = s.nurb.as_ref().unwrap().clone();
        let (least, steady) = least_normal(&s);
        eprintln!("moved crossings at 3 and 3: |S_u × S_v| / |S_u| at least {least}");
        assert!((least - 0.008).abs() < 1e-6 && steady, "{least}");
    }

    /// A fold past the first neighbour (#24168 review): three lines in the plane z = 0 at y = 0,
    /// 2.5 and 10, the G1 edge at y = 0. Their parameters are 0, ¼ and 1 (chord lengths), and
    /// the operator is the cubic through the three with slope `10 σ` at the edge (the step to
    /// the neighbour, 2.5 over ¼, times σ): `y(v) = 10 v + 40 (σ − 1) v (v − ¼)(v − 1)`, with
    /// slope `10 + 40 (σ − 1)(3v² − 5v/2 + ¼)`, least at `v = 5/12`: `10 − 65 (σ − 1) / 6`.
    /// That is 0 at `σ = 25/13` (1.9231), past the end segment `[0, ¼]`, where at 2 the slope
    /// is at least 2.5 (at `v = ¼`). At 2 it is −5/6 at `v = 5/12`: the surface folds back,
    /// refused, the largest strength that fits 25/13 less the field's tolerance (1e-4 of
    /// `σ |D| = 20`, 2e-3, in the slope: 1.8e-4 in σ), so within 1e-3 below 25/13. At 1.9 the
    /// least slope is 0.25, at `v = 5/12`; the grid's nearest across is 1/1600 off it, where
    /// the slope (third derivative 216) is at most 5e-5 higher.
    #[test]
    fn a_fold_past_the_first_neighbour_is_refused() {
        let loft = |sigma: f64| {
            vec![
                plane_edge(0.0, 10.0, sigma),
                line(v(0.0, 2.5, 0.0), v(10.0, 2.5, 0.0)),
                line(v(0.0, 10.0, 0.0), v(10.0, 10.0, 0.0)),
            ]
        };
        let (strength, largest) = folds(refused(loft(2.0), vec![]), u_id(0));
        let fold = 25.0 / 13.0;
        eprintln!("three uneven lines at 2: refused, the largest that fits {largest}");
        assert!(
            strength == 2.0 && largest < fold && largest > fold - 1e-3,
            "{largest}"
        );
        let least = least_along_step(&built(loft(1.9), vec![]));
        eprintln!("three uneven lines at 1.9: S_v·D̂ at least {least}");
        assert!(least > 0.25 && least < 0.25 + 1e-4, "{least}");
    }

    /// The fold check's work is bounded and cancellable (#24168 review). A cancelled kernel stops
    /// the construction as a cancel, not a refusal. Strength 1 takes no fold check, but the fit
    /// of each direction polls the cancel token before its first fit and each round after
    /// (#24604: its rounds refine the spans where it misses, a count that depends on the
    /// network), so strength 1 stops as a cancel too; it built here before the fit polled. With
    /// no cells beyond one per patch, the fold of
    /// [`a_strength_that_would_fold_a_loft_is_refused`] at 3 cannot be quartered down to: it is
    /// refused as not proved, naming nothing it did not show (largest 1), not built and not
    /// called a fold.
    #[test]
    fn the_fold_check_is_bounded_and_cancellable() {
        let loft = |sigma: f64| {
            vec![
                plane_edge(0.0, 10.0, sigma),
                line(v(0.0, 10.0, 0.0), v(10.0, 10.0, 0.0)),
            ]
        };
        let mut k = Kernel::default();
        let token = CancelToken::new();
        token.cancel();
        k.set_cancel_token(token);
        for sigma in [3.0, 1.0] {
            let r = network_surface(&k, loft(sigma), vec![], TOL);
            assert!(
                r.as_ref().is_err_and(SolidError::is_cancelled),
                "σ = {sigma}: {r:?}"
            );
        }
        assert!(matches!(
            network_surface(&Kernel::default(), loft(1.0), vec![], TOL),
            Ok(Ok(_))
        ));
        let r = surface_within(&Kernel::default(), loft(3.0), vec![], TOL, 0).unwrap();
        assert!(
            matches!(
                r,
                Err(NetworkSurfaceRefusal::StrengthNotProved { curve, strength, largest })
                    if curve == u_id(0) && strength == 3.0 && largest == 1.0
            ),
            "{r:?}"
        );
    }

    /// A strength on the far curve (#24168 review): the near line at `(y, z) = (0, 5)` and the
    /// G1 edge at y = 10 on the plane z = 0, its face beyond (outward −y). At the far end the
    /// natural tangent runs into the face, `L = |D|` along +y with `D = (0, 10, −5)`, so `S_v`
    /// along the edge is `σ L` along +y, exact (lines and a constant field). Along the step
    /// `α = σ 10 / L`, 2.68 at 3: past 2 the section starts back from the near line before it
    /// turns to the edge, an overhang. Its derivative runs from `2D − σ L ŷ` at the near line to
    /// `σ L ŷ` at the edge, a segment that misses 0, so the surface is regular: at 3,
    /// `|S_u × S_v| / |S_u|` is at least that segment's distance from 0, 6.97 mm per unit, and
    /// it builds (the old check refused it).
    #[test]
    fn a_strength_on_the_far_curve() {
        let loft = |sigma: f64| {
            vec![
                line(v(0.0, 0.0, 5.0), v(10.0, 0.0, 5.0)),
                plane_edge(10.0, 0.0, sigma),
            ]
        };
        let l = 125.0_f64.sqrt();
        for sigma in [0.5, 2.0, 3.0] {
            let s = built(loft(sigma), vec![]);
            let (du, dv) = domain(&s);
            for k in 0..=10 {
                let u = du[0] + (du[1] - du[0]) * f64::from(k) / 10.0;
                let d = partials_v(&s, u, dv[1]).1;
                let want = v(0.0, sigma * l, 0.0);
                assert!(d.distance(want) < 1e-9, "σ = {sigma}, u = {u}: {d:?}");
            }
        }
        let want = least_on_segment(v(0.0, 20.0 - 3.0 * l, -10.0), v(0.0, 3.0 * l, 0.0));
        let (least, steady) = least_normal(&built(loft(3.0), vec![]));
        eprintln!("far curve at 3: |S_u × S_v| / |S_u| at least {least} (want {want})");
        assert!(
            least > want * (1.0 - 1e-6) && least < want + 1e-3 && steady,
            "{least} vs {want}"
        );
    }

    /// One conditioned curve, crossed at the start of each crossing curve (#24168 review): the
    /// edge on the plane z = 0, the crossing lines in that plane, one along +y and one leaning
    /// 2 mm along x over its 10 mm (tangent to the face, so the field changes along the edge). With no
    /// neighbouring curve the natural tangent is 0, so the field is the crossing lines'
    /// derivatives carried along the edge, and each is `σ` times its strength-1 value (its
    /// placement's end slope is `σ` secants): the field is `σ` times strength 1's, at the
    /// crossings and between them (to 1e-9 of its size).
    #[test]
    fn a_strength_on_a_single_conditioned_curve() {
        let net = |sigma: f64| {
            built(
                vec![plane_edge(0.0, 10.0, sigma)],
                vec![
                    line(v(0.0, 0.0, 0.0), v(0.0, 10.0, 0.0)),
                    line(v(10.0, 0.0, 0.0), v(12.0, 10.0, 0.0)),
                ],
            )
        };
        let one = net(1.0);
        let (du, dv) = domain(&one);
        for sigma in [0.5, 2.0, 3.0] {
            let s = net(sigma);
            let mut worst = 0.0f64;
            for k in 0..=20 {
                let u = du[0] + (du[1] - du[0]) * f64::from(k) / 20.0;
                let (d, d1) = (partials_v(&s, u, dv[0]).1, partials_v(&one, u, dv[0]).1);
                worst = worst.max(d.distance(d1 * sigma) / (sigma * d1.length()));
            }
            eprintln!("single curve, σ = {sigma}: off σ times strength 1's by {worst:e}");
            assert!(worst < 1e-9, "σ = {sigma}: {worst:e}");
        }
    }

    /// The parameter in `[lo, hi]` at which `f`, increasing there, reaches `target` (bisection).
    fn where_reaches(lo: f64, hi: f64, target: f64, f: impl Fn(f64) -> f64) -> f64 {
        let (mut lo, mut hi) = (lo, hi);
        for _ in 0..80 {
            let mid = (lo + hi) / 2.0;
            if f(mid) < target {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        (lo + hi) / 2.0
    }

    /// The knot of `knots` nearest `x`.
    fn knot_near(knots: &[f64], x: f64) -> f64 {
        knots
            .iter()
            .copied()
            .min_by(|a, b| (a - x).abs().total_cmp(&(b - x).abs()))
            .unwrap()
    }

    /// Across a knot of the surface (the u-knot `u` with `across_u`, else the v-knot `w`): the
    /// angle (degrees) between the normals of the two polynomial pieces that meet there, and how
    /// far apart their second derivatives across the knot are (mm per unit²), from the exact
    /// derivatives of each piece. A simple knot of the cubic surface gives 0 and 0 (it is C2
    /// there); a double knot would leave it C1, the normals equal and the second derivatives
    /// apart.
    fn jump(s: &Surface, u: f64, w: f64, across_u: bool) -> (f64, f64) {
        let piece = |side: Side| {
            let (a, b) = if across_u {
                (side, Side::Left)
            } else {
                (Side::Left, side)
            };
            let d = s.derivs(u, w, a, b, false, 2, 2).unwrap();
            let second = if across_u { d[2][0] } else { d[0][2] };
            (d[1][0].cross(d[0][1]), second)
        };
        let ((n0, s0), (n1, s1)) = (piece(Side::Left), piece(Side::Right));
        let sin = n0.cross(n1).length() / (n0.length() * n1.length());
        (det::asin(sin.min(1.0)).to_degrees(), s0.distance(s1))
    }

    /// How far a surface iso-line `at(t)` is from the curve `c` ([`dist_to`]), `t` running over
    /// the surface's knots `knots` in that direction: the largest at the quarter points and the
    /// midpoint of each span, where its fit is checked ([`SAMPLES`]), and the largest at 400 even
    /// steps. The fit checks the distance to the placed curve's point at the same parameter,
    /// which is at least the distance to the curve.
    ///
    /// A fit within the tolerance at those samples can be further off between them: the check
    /// is sampled, not a bound. The tests allow `16/9` of the tolerance between samples, the
    /// factor for an error of the cubic Hermite's shape `f⁗ h⁴ s² (1 − s)² / 24` seen at the
    /// quarter points alone (`(3/16)²` of the peak's scale there, `(1/4)²` at the middle).
    fn iso_off(knots: &[f64], at: impl Fn(f64) -> Vec3, c: &dyn Fn(f64) -> Vec3) -> [f64; 2] {
        let off = |t: f64| dist_to(at(t), c);
        let samples = knots
            .windows(2)
            .filter(|k| k[1] > k[0])
            .flat_map(|k| SAMPLES.map(|q| k[0] + (k[1] - k[0]) * q))
            .map(off)
            .fold(0.0, f64::max);
        let (lo, hi) = (knots[0], knots[knots.len() - 1]);
        let dense = (0..=400)
            .map(|k| off(lo + (hi - lo) * f64::from(k) / 400.0))
            .fold(0.0, f64::max);
        [samples, dense]
    }

    /// The number of spans of a knot vector (its distinct values less one).
    fn spans(knots: &[f64]) -> usize {
        knots.windows(2).filter(|k| k[1] > k[0]).count()
    }

    /// The largest of each of a list of [`iso_off`]s.
    fn worst_of(offs: &[[f64; 2]]) -> [f64; 2] {
        offs.iter()
            .fold([0.0f64; 2], |w, o| [w[0].max(o[0]), w[1].max(o[1])])
    }

    /// G2 with three nodes on each crossing curve and a strength (#24168 review): the cylinder
    /// of radius 10 of [`g2_with_a_tangent_strength_keeps_the_face_curvature`], three u-curves
    /// (the G2 edge, a line at 0.6 rad and the far line at 1.2 rad) and two arcs of the cylinder
    /// through them, at strengths 0.5, 0.75, 1.25, 1.5 and 2.
    ///
    /// Each arc is placed through three nodes, and the strength sets the speed at its first.
    /// Scaling the end cubic's slope left the placement C1 at the inner node with a jump of
    /// `4 (σ − 1)` per unit² in its second derivative, 48 |σ − 1| mm per unit² on the 12 mm arc,
    /// along the arc's tangent. The fit compares the placed curve point by point, so a cubic
    /// spline with a simple knot there missed it by about the jump times `h² / 8`: 1.15e-5 mm at
    /// σ = 0.5 and 1.5, and 2.3e-5 mm at 2, with 512 spans, past the 1e-5 mm tolerance, so these
    /// were refused as not fitted (at 0.75 and 1.25 the fit needed 289 spans). The end interval
    /// now runs its strength-1 cubic at another speed ([`Monotone::with_end_factors`]), as
    /// smooth at the inner node as at strength 1. Every case builds (25 to 30 spans across). The
    /// curves lie on the surface within the tolerance at the fit's samples and within `16/9` of
    /// it between them ([`iso_off`]). The surface leaves
    /// the face tangent to it within 0.01° (the field's tolerance, as at strength 1), with the
    /// face's normal curvature `−1/r` within 1e-6 relative. Across the line at 0.6 rad the
    /// surface's pieces meet with the same normal and the same second derivative ([`jump`]):
    /// the surface stays C2 there.
    #[test]
    fn g2_with_three_nodes_and_a_strength() {
        let r = 10.0;
        let at = |a: f64, x: f64| {
            let (sn, cs) = det::sin_cos(a);
            v(x, r * cs, r * sn)
        };
        let arc_at = move |x: f64| {
            move |t: f64| {
                let (sn, cs) = det::sin_cos(1.2 * t);
                v(x, r * cs, r * sn)
            }
        };
        let line_at = move |a: f64| move |t: f64| lerp(at(a, 0.0), at(a, 10.0), t);
        for sigma in [0.5, 0.75, 1.25, 1.5, 2.0] {
            let edge = strong(
                NetworkCurve {
                    curve: Box::new(F(move |t: f64| v(10.0 * t, r, 0.0))),
                    condition: Some(Condition::new(
                        Continuity::G2,
                        Box::new(Cylinder(r)) as Box<dyn CrossFace>,
                    )),
                },
                sigma,
            );
            let s = built(
                vec![
                    edge,
                    line(at(0.6, 0.0), at(0.6, 10.0)),
                    line(at(1.2, 0.0), at(1.2, 10.0)),
                ],
                vec![curve(arc_at(0.0)), curve(arc_at(10.0))],
            );
            let (du, dv) = domain(&s);
            let along = |f: f64| du[0] + (du[1] - du[0]) * f;
            let mut worst = 0.0f64;
            for k in 0..=8 {
                let u = along(f64::from(k) / 8.0);
                let (su, d1, d2) = partials_v(&s, u, dv[0]);
                let n = unit(su.cross(d1)).unwrap();
                worst = worst.max((d2.dot(n).abs() / d1.length_squared() - 1.0 / r).abs() * r);
            }
            // the curves: the arcs along u = du0 and du1, the lines along w = 0, w(0.6) and 1
            let w6 = where_reaches(dv[0], dv[1], 0.6, |w| {
                let p = eval(&s, du[0], w);
                det::atan2(p.z, p.y)
            });
            let (ku, kv) = (s.u_knots(), s.v_knots());
            let off = worst_of(&[
                iso_off(kv, |w| eval(&s, du[0], w), &arc_at(0.0)),
                iso_off(kv, |w| eval(&s, du[1], w), &arc_at(10.0)),
                iso_off(ku, |u| eval(&s, u, dv[0]), &line_at(0.0)),
                iso_off(ku, |u| eval(&s, u, w6), &line_at(0.6)),
                iso_off(ku, |u| eval(&s, u, dv[1]), &line_at(1.2)),
            ]);
            // tangency along the edge, and the pieces across the inner line
            let knot = knot_near(kv, w6);
            let (mut tangent, mut normal_jump, mut second_jump) = (0.0f64, 0.0f64, 0.0f64);
            for k in 0..=40 {
                let u = along(f64::from(k) / 40.0);
                tangent = tangent.max(normal_off(&s, u, dv[0], v(0.0, 1.0, 0.0)));
                let (n, d2) = jump(&s, u, knot, false);
                normal_jump = normal_jump.max(n);
                second_jump = second_jump.max(d2);
            }
            eprintln!(
                "G2, three nodes, σ = {sigma}: |κ − 1/r| r at most {worst:.1e}; curves off by {:.2e} mm at the samples, {:.2e} mm between; {tangent:.1e}° off the face; across the inner line normals {normal_jump:e}°, S_vv {second_jump:e}",
                off[0], off[1]
            );
            assert!(worst < 1e-6, "σ = {sigma}: {worst:e}");
            assert!(
                off[0] < TOL.fit && off[1] < TOL.fit * 16.0 / 9.0,
                "σ = {sigma}: curves off by {off:?}"
            );
            assert!(tangent < 0.01, "σ = {sigma}: {tangent}°");
            assert!((knot - w6).abs() < 1e-9, "σ = {sigma}: {knot} vs {w6}");
            assert!(
                normal_jump < 1e-9 && second_jump < 1e-9,
                "σ = {sigma}: {normal_jump:e}°, {second_jump:e}"
            );
        }
    }

    /// The trough z = y² / 40 over [0, 10]² (#24168 review): u-curves at y = 0, 5 and 10 (lines
    /// along x), v-curves at x = 0, 5 and 10 (the parabolas `(x, 10 t, 2.5 t²)`). The first
    /// u-curve is G1 against the plane z = 0 (the trough's tangent plane along it, outward +y)
    /// at the strength `su`; with `sv`, the first v-curve is G1 against the trough's tangent
    /// plane along x = 0 (outward +x) at that strength. Each curve crosses three curves, so each
    /// placement that a strength speeds has an inner node.
    fn trough(su: f64, sv: Option<f64>) -> Surface {
        let mut us = vec![strong(
            NetworkCurve {
                curve: Box::new(F(|t: f64| v(10.0 * t, 0.0, 0.0))),
                condition: Some(Condition::new(
                    Continuity::G1,
                    Box::new(Plane) as Box<dyn CrossFace>,
                )),
            },
            su,
        )];
        for y in [5.0, 10.0] {
            us.push(curve(move |t: f64| v(10.0 * t, y, y * y / 40.0)));
        }
        let side = |x: f64| move |t: f64| v(x, 10.0 * t, 2.5 * t * t);
        let first = match sv {
            Some(sv) => strong(
                NetworkCurve {
                    curve: Box::new(F(side(0.0))),
                    condition: Some(Condition::new(
                        Continuity::G1,
                        Box::new(Given(|at: Vec3| {
                            let norm = (1.0 + det::powi(at.y / 20.0, 2)).sqrt();
                            FaceFrame {
                                normal: v(0.0, -at.y / 20.0, 1.0) / norm,
                                outward: v(1.0, 0.0, 0.0),
                                form: [0.0; 3],
                            }
                        })) as Box<dyn CrossFace>,
                    )),
                },
                sv,
            ),
            None => curve(side(0.0)),
        };
        built(us, vec![first, curve(side(5.0)), curve(side(10.0))])
    }

    /// [`trough`]'s checks: how far its iso-lines are from the six curves (mm, [`iso_off`]);
    /// the largest angle (degrees) between its normal and the plane's along the first u-curve,
    /// and the trough's along the first v-curve; and across the knots at the inner curves
    /// (y = 5 and x = 5) the largest angle between the normals of the pieces that meet there
    /// (degrees) and the largest gap between their second derivatives across (mm per unit²,
    /// [`jump`]); and the surface's spans along u and v.
    fn trough_report(s: &Surface) -> ([f64; 2], [f64; 2], f64, f64, [usize; 2]) {
        let (du, dv) = domain(s);
        let w5 = where_reaches(dv[0], dv[1], 5.0, |w| eval(s, du[0], w).y);
        let u5 = where_reaches(du[0], du[1], 5.0, |u| eval(s, u, dv[0]).x);
        let side = |x: f64| move |t: f64| v(x, 10.0 * t, 2.5 * t * t);
        let row = |y: f64| move |t: f64| v(10.0 * t, y, y * y / 40.0);
        let (ku, kv) = (s.u_knots(), s.v_knots());
        let off = worst_of(&[
            iso_off(kv, |w| eval(s, du[0], w), &side(0.0)),
            iso_off(kv, |w| eval(s, u5, w), &side(5.0)),
            iso_off(kv, |w| eval(s, du[1], w), &side(10.0)),
            iso_off(ku, |u| eval(s, u, dv[0]), &row(0.0)),
            iso_off(ku, |u| eval(s, u, w5), &row(5.0)),
            iso_off(ku, |u| eval(s, u, dv[1]), &row(10.0)),
        ]);
        let (kw, ku) = (knot_near(kv, w5), knot_near(ku, u5));
        assert!(
            (kw - w5).abs() < 1e-9 && (ku - u5).abs() < 1e-9,
            "{kw} {w5} {ku} {u5}"
        );
        let (mut tangent, mut normal_jump, mut second_jump) = ([0.0f64; 2], 0.0f64, 0.0f64);
        for k in 0..=40 {
            let f = f64::from(k) / 40.0;
            let (u, w) = (du[0] + (du[1] - du[0]) * f, dv[0] + (dv[1] - dv[0]) * f);
            let y = eval(s, du[0], w).y;
            tangent = [
                tangent[0].max(normal_off(s, u, dv[0], v(0.0, 0.0, 1.0))),
                tangent[1].max(normal_off(s, du[0], w, v(0.0, -y / 20.0, 1.0))),
            ];
            for (n, d2) in [jump(s, u, kw, false), jump(s, ku, w, true)] {
                normal_jump = normal_jump.max(n);
                second_jump = second_jump.max(d2);
            }
        }
        let count = [spans(s.u_knots()), spans(s.v_knots())];
        (off, tangent, normal_jump, second_jump, count)
    }

    /// G1 with curves inside the network and a strength (#24168 review): [`trough`] with its
    /// first u-curve conditioned at strengths 0.25, 0.5, 2 and 3 (and 1). Each v-curve is placed
    /// through three nodes with its first slope scaled. These built before, but the jump that
    /// scaling the end cubic's slope left at the inner node
    /// ([`g2_with_three_nodes_and_a_strength`]) held the v fit to its finest refinement:
    /// [`MAX_SPANS`] spans at strength 3 against 8 at strength 1 (on the arcs of that test with a
    /// G1 edge: 256 spans at 0.5, [`MAX_SPANS`] at 2 and 3). Now every case builds in fewer than
    /// [`MAX_SPANS`] (24 to 28 at 0.25 to 2, 43 at 3); the curves lie on the surface within the
    /// tolerance at the fit's samples and within `16/9` of it between them ([`iso_off`]); the
    /// surface leaves the plane tangent to it within 0.01°; and across the
    /// inner curves its pieces meet with the same normal and second derivative: it is C2 there.
    #[test]
    fn g1_with_curves_inside_and_a_strength() {
        for sigma in [0.25, 0.5, 1.0, 2.0, 3.0] {
            let s = trough(sigma, None);
            let (off, tangent, normal_jump, second_jump, count) = trough_report(&s);
            eprintln!(
                "trough G1, σ = {sigma}: curves off by {:.2e} mm at the samples, {:.2e} mm between; {:.1e}° off the plane; across the inner curves normals {normal_jump:e}°, second derivatives {second_jump:e}; spans {count:?}",
                off[0], off[1], tangent[0]
            );
            assert!(count[1] < MAX_SPANS, "σ = {sigma}: {count:?} spans");
            assert!(
                off[0] < TOL.fit && off[1] < TOL.fit * 16.0 / 9.0,
                "σ = {sigma}: curves off by {off:?}"
            );
            assert!(tangent[0] < 0.01, "σ = {sigma}: {tangent:?}");
            assert!(
                normal_jump < 1e-9 && second_jump < 1e-9,
                "σ = {sigma}: {normal_jump:e}°, {second_jump:e}"
            );
        }
    }

    /// Conditions on both directions with curves inside the network and strengths (#24168
    /// review): [`trough`] with its first u-curve and its first v-curve conditioned, at
    /// strengths 0.25, 0.5, 2 and 3 on one, on the other and on both, and 0.5 with 2. Every
    /// placement a strength speeds has an inner node. The checks of
    /// [`g1_with_curves_inside_and_a_strength`] hold along both directions, the tangency on
    /// both faces (at most 0.004° off the trough, at 2).
    #[test]
    fn both_ways_with_curves_inside_and_strengths() {
        let mut cases: Vec<[f64; 2]> = vec![[1.0, 1.0]];
        for s in [0.25, 0.5, 2.0, 3.0] {
            cases.extend([[s, 1.0], [1.0, s], [s, s]]);
        }
        cases.extend([[0.5, 2.0], [2.0, 0.5]]);
        for [su, sv] in cases {
            let s = trough(su, Some(sv));
            let (off, tangent, normal_jump, second_jump, count) = trough_report(&s);
            eprintln!(
                "trough both ways, [{su}, {sv}]: curves off by {:.2e} mm at the samples, {:.2e} mm between; {:.1e}° off the plane, {:.1e}° off the trough; across the inner curves normals {normal_jump:e}°, second derivatives {second_jump:e}; spans {count:?}",
                off[0], off[1], tangent[0], tangent[1]
            );
            assert!(
                count[0] < MAX_SPANS && count[1] < MAX_SPANS,
                "[{su}, {sv}]: {count:?} spans"
            );
            assert!(
                off[0] < TOL.fit && off[1] < TOL.fit * 16.0 / 9.0,
                "[{su}, {sv}]: curves off by {off:?}"
            );
            assert!(
                tangent[0] < 0.01 && tangent[1] < 0.01,
                "[{su}, {sv}]: {tangent:?}"
            );
            assert!(
                normal_jump < 1e-9 && second_jump < 1e-9,
                "[{su}, {sv}]: {normal_jump:e}°, {second_jump:e}"
            );
        }
    }

    /// A lean that builds at strength 1 also builds at strengths from 0.1 to 3: the slope error
    /// of the leaning curve's fit is its speed at the crossing times `sin θ`, and the strength
    /// scales that speed. Grading narrows the end span until its error is within tolerance.
    /// G2 at 0.5° and strength 3 needs an end span `2^-14` wide: at `2^-13` only its midpoint
    /// misses (1.02e-5 at the tolerance of 1e-5), below the general floor of a G2 end span
    /// ([`G2_LEAN_FLOOR`]).
    #[test]
    fn a_lean_builds_independently_of_tangent_strength() {
        let net = |sigma: f64, theta: f64, continuity| {
            let rise = 10.0 * det::tan(theta.to_radians());
            let u0 = strong(
                NetworkCurve {
                    curve: Box::new(F(|t: f64| v(10.0 * t, 0.0, 0.0))),
                    condition: Some(Condition::new(
                        continuity,
                        Box::new(Plane) as Box<dyn CrossFace>,
                    )),
                },
                sigma,
            );
            (
                vec![u0, line(v(0.0, 10.0, rise), v(10.0, 10.0, 0.0))],
                vec![
                    curve(move |t: f64| v(0.0, 10.0 * t, rise * t)),
                    line(v(10.0, 0.0, 0.0), v(10.0, 10.0, 0.0)),
                ],
            )
        };
        for continuity in [Continuity::G1, Continuity::G2] {
            // 0.5° with G2 at high strength also misses in the span beside the end
            // span, by the lean's error carried into it
            for theta in [0.1, 0.15, 0.5] {
                for step in 1..=30 {
                    let sigma = f64::from(step) / 10.0;
                    let (us, vs) = net(sigma, theta, continuity);
                    built(us, vs);
                }
            }
        }
    }

    /// The bow profile of a 10 m hull (#24604): the cubic Bézier with control points
    /// (73.47, 1200), (55.96, −59.92), (49.44, −160), (0, −160) in the plane x = 0 (a sketch on
    /// YZ: its x along world y, its y along world z). It runs about 1260 mm nearly straight and
    /// turns 90° into the keel within its last 100 mm.
    fn bow(t: f64) -> Vec3 {
        let p = [
            (73.47, 1200.0),
            (55.96, -59.92),
            (49.44, -160.0),
            (0.0, -160.0),
        ];
        let s = 1.0 - t;
        let w = [s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t];
        let (y, z) = p
            .iter()
            .zip(w)
            .fold((0.0, 0.0), |(y, z), (q, w)| (y + q.0 * w, z + q.1 * w));
        v(0.0, y, z)
    }

    /// The distance from `p` to the curve `f` over `[0, 1]`: the nearest of 4000 even samples,
    /// then a golden-section search on the two cells beside it. The search's bracket shrinks to
    /// 1e-12 of the cells, so on a curve of any length here (2 m at most) its error is far below
    /// a fit tolerance (1e-5 mm); a polyline's chord error ([`dist_to`]) is not.
    fn off_curve(p: Vec3, f: &dyn Fn(f64) -> Vec3) -> f64 {
        let n = 4000;
        let d = |t: f64| f(t).distance(p);
        let k = (0..=n)
            .min_by(|a, b| {
                d(f64::from(*a) / f64::from(n)).total_cmp(&d(f64::from(*b) / f64::from(n)))
            })
            .unwrap();
        let (mut lo, mut hi) = (
            (f64::from(k) - 1.0).max(0.0) / f64::from(n),
            (f64::from(k) + 1.0).min(f64::from(n)) / f64::from(n),
        );
        let g = (5.0_f64.sqrt() - 1.0) / 2.0;
        for _ in 0..60 {
            let (a, b) = (hi - g * (hi - lo), lo + g * (hi - lo));
            if d(a) < d(b) {
                hi = b;
            } else {
                lo = a;
            }
        }
        d((lo + hi) / 2.0)
    }

    /// [`iso_off`] with [`off_curve`]: how far the iso-line `at(t)` is from the curve `c`, at the
    /// fit's samples of each span of `knots` ([`SAMPLES`]) and at 400 even steps.
    fn iso_off_exact(knots: &[f64], at: impl Fn(f64) -> Vec3, c: &dyn Fn(f64) -> Vec3) -> [f64; 2] {
        let off = |t: f64| off_curve(at(t), c);
        let samples = knots
            .windows(2)
            .filter(|k| k[1] > k[0])
            .flat_map(|k| SAMPLES.map(|q| k[0] + (k[1] - k[0]) * q))
            .map(off)
            .fold(0.0, f64::max);
        let (lo, hi) = (knots[0], knots[knots.len() - 1]);
        let dense = (0..=400)
            .map(|k| off(lo + (hi - lo) * f64::from(k) / 400.0))
            .fold(0.0, f64::max);
        [samples, dense]
    }

    /// A curve given by a function of its parameter, with joints (pieces that meet tangent).
    struct Jointed<G: FnMut(f64) -> Vec3>(G, Vec<f64>);
    impl<G: FnMut(f64) -> Vec3> NetCurve for Jointed<G> {
        fn point(&mut self, t: f64) -> Option<Vec3> {
            Some((self.0)(t))
        }

        fn joints(&self) -> Vec<f64> {
            self.1.clone()
        }
    }

    /// The hyperbola `y = √((x − x₀)² + ρ²)` in the plane z = `z`, from `x = a` to `x = b`: two
    /// lines at 45° joined by a smooth 90° turn of radius `ρ` at its vertex `x₀`. Run by
    /// `x − x₀ = c sinh u` with `u` even in the parameter, so the samples of the curve's
    /// arc-length table crowd at the turn, `c` setting how much.
    fn hyperbola(
        z: f64,
        [a, b]: [f64; 2],
        x0: f64,
        rho: f64,
        c: f64,
    ) -> impl Fn(f64) -> Vec3 + Clone {
        let (u0, u1) = (det::asinh((a - x0) / c), det::asinh((b - x0) / c));
        move |t: f64| {
            let x = c * det::sinh(u0 + (u1 - u0) * t);
            v(x0 + x, (x * x + rho * rho).sqrt(), z)
        }
    }

    /// The smallest span of a knot vector.
    fn narrowest(knots: &[f64]) -> f64 {
        knots
            .windows(2)
            .map(|k| k[1] - k[0])
            .filter(|w| *w > 0.0)
            .fold(f64::INFINITY, f64::min)
    }

    /// #24604: the bow profile of a 10 m hull ([`bow`]), nearly straight for 1260 mm and then
    /// turning 90° into the keel within 100 mm, lofted to a curve 5 m aft that turns as tightly
    /// at its other end (the bow upside down) and has the joints of the issue's fit point spline
    /// there (at its chord-length fractions, 0.234 and 0.429). The joints give the u-direction
    /// three base intervals, as in the issue, where equal spans doubled until the fit passed
    /// reached 288 spans 1.71e-4 mm off at the fit tolerance of 1e-4 mm, and the next doubling
    /// (576) passed [`MAX_SPANS`]: refused as a curve that turns too sharply. Spans refined only
    /// where the fit misses put short spans at both turns in the one mesh the curves share and
    /// leave the straight parts coarse: the loft builds with fewer than 116 spans, and both
    /// curves lie on the surface within the tolerance at the fit's samples and within `16/9` of
    /// it between them ([`iso_off`]). The bound was 100 while the fit was checked at the quarter
    /// points alone (#24683). For an error of the Hermite remainder's shape the midpoint check
    /// is 16/9 stricter, and with the error falling as `h⁴` that takes up to
    /// `(16/9)^(1/4) = 1.155` times the spans: `100 · 1.155 = 115.5`.
    #[test]
    fn curves_that_turn_tightly_near_their_ends_are_lofted() {
        let (fit, most) = (1e-4, 116);
        let aft = |t: f64| {
            let p = bow(t);
            v(5000.0, p.y, 1040.0 - p.z)
        };
        let chords: [f64; 3] = [
            det::hypot(677.78, 32.06),
            det::hypot(539.35, 169.74),
            det::hypot(432.87, 1596.47),
        ];
        let total: f64 = chords.iter().sum();
        let joints = vec![chords[0] / total, (chords[0] + chords[1]) / total];
        let made = network_surface(
            &Kernel::default(),
            vec![
                curve(bow),
                NetworkCurve {
                    curve: Box::new(Jointed(aft, joints)),
                    condition: None,
                },
            ],
            vec![],
            Tolerances { cross: 1e-3, fit },
        )
        .unwrap();
        let s = match made {
            Ok(s) => s.nurb.as_ref().unwrap().clone(),
            Err(r) => panic!("refused {r:?}"),
        };
        let (_, dv) = domain(&s);
        let ku = s.u_knots();
        let off = worst_of(&[
            iso_off_exact(ku, |u| eval(&s, u, dv[0]), &bow),
            iso_off_exact(ku, |u| eval(&s, u, dv[1]), &aft),
        ]);
        let count = spans(ku);
        eprintln!(
            "#24604 at {fit:e}: {count} spans; curves off by {:.3e} at the samples ({:.2} of the tolerance), {:.3e} between ({:.2})",
            off[0],
            off[0] / fit,
            off[1],
            off[1] / fit
        );
        assert!(count < most, "{fit:e}: {count} spans");
        assert!(
            off[0] <= fit && off[1] <= fit * 16.0 / 9.0,
            "{fit:e}: curves off by {off:?}"
        );
    }

    /// A smooth turn inside one span of the start mesh that needs spans past the last level of
    /// equal spans: the loft of two hyperbolas ([`hyperbola`]) 1414 mm long, their 90° turn of
    /// radius 5 mm at 40 % of their length, inside the start span from 3/8 to 1/2. At the fit
    /// tolerance of 1e-5 mm a cubic spline meets a circle of radius `ρ` with spans of about
    /// `(384/5 tol ρ³)^(1/4)` (the spline's error `5/384 h⁴ |f⁗|`, `|f⁗| = 1/ρ³` by arc
    /// length): 0.56 mm at the turn against 2.8 mm at 1/512. Such spans are far longer than the
    /// length floor ([`fit_direction`], spans of about 746 tol: 0.0075 mm), which stops only
    /// what bends within less (a kink, or a turn of radius below about 0.016 mm here, where
    /// `(384/5 tol ρ³)^(1/4)` reaches that length): the loft builds, with
    /// spans past 1/512, and the curves lie on it within the tolerance at the fit's samples and
    /// within `16/9` of it between them.
    #[test]
    fn a_tight_smooth_turn_is_split_past_the_last_equal_level() {
        let a = hyperbola(0.0, [-400.0, 600.0], 0.0, 5.0, 100.0);
        let b = hyperbola(300.0, [-400.0, 600.0], 0.0, 5.0, 100.0);
        let s = built(vec![curve(a.clone()), curve(b.clone())], vec![]);
        let (_, dv) = domain(&s);
        let ku = s.u_knots();
        let off = worst_of(&[
            iso_off_exact(ku, |u| eval(&s, u, dv[0]), &a),
            iso_off_exact(ku, |u| eval(&s, u, dv[1]), &b),
        ]);
        let narrow = narrowest(ku);
        eprintln!(
            "tight turn: {} spans, the narrowest {narrow:e}; curves off by {:.3e} at the samples, {:.3e} between",
            spans(ku),
            off[0],
            off[1]
        );
        assert!(narrow < 1.0 / 512.0, "{narrow}");
        assert!(
            off[0] <= TOL.fit && off[1] <= TOL.fit * 16.0 / 9.0,
            "curves off by {off:?}"
        );
    }

    /// A line of length `l`, a tangent arc of radius `r` turning left by 90°, and a line of
    /// length `l`, in the plane z = `z`: three pieces run by length, with a joint where each
    /// meets the next (tangent, the curvature jumping there).
    #[derive(Clone, Copy)]
    struct Fillet {
        l: f64,
        r: f64,
        z: f64,
    }

    impl Fillet {
        fn arc(&self) -> f64 {
            self.r * std::f64::consts::FRAC_PI_2
        }

        fn at(&self, t: f64) -> Vec3 {
            let s = t.clamp(0.0, 1.0) * (2.0 * self.l + self.arc());
            if s <= self.l {
                v(s, 0.0, self.z)
            } else if s <= self.l + self.arc() {
                let a = (s - self.l) / self.r;
                v(
                    self.l + self.r * det::sin(a),
                    self.r * (1.0 - det::cos(a)),
                    self.z,
                )
            } else {
                v(self.l + self.r, self.r + s - self.l - self.arc(), self.z)
            }
        }
    }

    impl NetCurve for Fillet {
        fn point(&mut self, t: f64) -> Option<Vec3> {
            Some(self.at(t))
        }

        fn joints(&self) -> Vec<f64> {
            let total = 2.0 * self.l + self.arc();
            vec![self.l / total, (self.l + self.arc()) / total]
        }
    }

    /// Fillets between lines (#24604 review): the loft of a line, a tangent 90° arc and a line
    /// ([`Fillet`]) and its copy 10 mm up, at the fit tolerance of 1e-4 mm. The curvature jumps
    /// at each joint, which a cubic spline with a knot there follows with a misfit falling as
    /// `h²`. Line 17 + R5 + line 17: equal spans built it at 288; a miss judged at the last
    /// level of equal spans beside a coarser span (whose misfit beside the jump is larger than
    /// on equal spans) refused it, 1.33e-4 off. Line 500 + R10 + line 500: equal spans refused
    /// it, and so did a miss beside a joint at the last level, though the joint is tangent and
    /// splitting converges. Both build, the curves on the surface within the tolerance at the
    /// fit's samples and within `16/9` of it between them.
    #[test]
    fn fillets_between_lines_are_lofted() {
        let fit = 1e-4;
        for (l, r) in [(17.0, 5.0), (500.0, 10.0)] {
            let (a, b) = (Fillet { l, r, z: 0.0 }, Fillet { l, r, z: 10.0 });
            let made = network_surface(
                &Kernel::default(),
                vec![
                    NetworkCurve {
                        curve: Box::new(a),
                        condition: None,
                    },
                    NetworkCurve {
                        curve: Box::new(b),
                        condition: None,
                    },
                ],
                vec![],
                Tolerances { cross: 1e-3, fit },
            )
            .unwrap();
            let s = match made {
                Ok(s) => s.nurb.as_ref().unwrap().clone(),
                Err(e) => panic!("line {l} + R{r}: refused {e:?}"),
            };
            let (_, dv) = domain(&s);
            let ku = s.u_knots();
            let off = worst_of(&[
                iso_off_exact(ku, |u| eval(&s, u, dv[0]), &|t| a.at(t)),
                iso_off_exact(ku, |u| eval(&s, u, dv[1]), &|t| b.at(t)),
            ]);
            eprintln!(
                "line {l} + R{r} + line {l}: {} spans; curves off by {:.3e} at the samples, {:.3e} between",
                spans(ku),
                off[0],
                off[1]
            );
            assert!(
                off[0] <= fit && off[1] <= fit * 16.0 / 9.0,
                "line {l} + R{r}: curves off by {off:?}"
            );
        }
    }

    /// A fillet ([`Fillet`], R5) whose first joint falls 2e-9 or 2e-8 of the parameter past
    /// even sample 104 of the arc-length table (lines of `l = (π r / 2) x / (1 − 2x)` put the
    /// joint at `x`, about 17 mm). Kept beside the joint, that sample left a table cell about
    /// 1e-6 of its neighbour: the piece's spline through it was singular at 2e-9 (the curve
    /// failed to measure), and at 2e-8 it amplified the rounding in that cell's chord and end
    /// slope (the placed curve's speed 1 % off beside the joint). An inner sample within half a
    /// cell of a joint is left out, so each cell here is 0.5 to 1.5 even cells. The placed curve
    /// then runs at steady speed: `|P(s + η) − P(s − η)| / (2η · length)` is within 1e-3 of 1 for
    /// two cells each side of the joint. On the lines a chord is the arc, the map from length to
    /// parameter is linear and the cubic reproduces it: 1 to rounding. On the arc a chord of a
    /// cell turning θ is short by θ²/24 relative, with θ ≤ 1.5 L / (256 r) = 0.049 rad for the
    /// length L = 41.9 mm: at most 1.0e-4. The bound leaves ten times that for the spline's swing
    /// between its end slopes (the curve's own speed) and the chords. The fillet then lofts as
    /// the 17 + R5 + 17 fillet does ([`fillets_between_lines_are_lofted`]).
    #[test]
    fn a_joint_just_past_a_table_sample_is_placed_at_steady_speed() {
        let (r, fit) = (5.0, 1e-4);
        let cell = 1.0 / TABLE as f64;
        for past in [2e-9, 2e-8] {
            let x = 104.0 * cell + past;
            let l = r * std::f64::consts::FRAC_PI_2 * x / (1.0 - 2.0 * x);
            let (a, b) = (Fillet { l, r, z: 0.0 }, Fillet { l, r, z: 10.0 });
            let mut t = match Track::new(
                v_id(0),
                NetworkCurve {
                    curve: Box::new(a),
                    condition: None,
                },
            ) {
                Ok(t) => t,
                Err(e) => panic!("{past:e} past: not measured, {e:?}"),
            };
            let joint = t.joints[0];
            let eta = 1e-7;
            let mut worst = 0.0f64;
            for i in -200..=200 {
                let s = joint + cell * f64::from(i) / 100.0;
                let speed = t
                    .point(s + eta)
                    .unwrap()
                    .distance(t.point(s - eta).unwrap())
                    / (2.0 * eta * t.length);
                worst = worst.max((speed - 1.0).abs());
            }
            let made = network_surface(
                &Kernel::default(),
                vec![
                    NetworkCurve {
                        curve: Box::new(a),
                        condition: None,
                    },
                    NetworkCurve {
                        curve: Box::new(b),
                        condition: None,
                    },
                ],
                vec![],
                Tolerances { cross: 1e-3, fit },
            )
            .unwrap();
            let s = match made {
                Ok(s) => s.nurb.as_ref().unwrap().clone(),
                Err(e) => panic!("{past:e} past: refused {e:?}"),
            };
            let (_, dv) = domain(&s);
            let ku = s.u_knots();
            let off = worst_of(&[
                iso_off_exact(ku, |u| eval(&s, u, dv[0]), &|t| a.at(t)),
                iso_off_exact(ku, |u| eval(&s, u, dv[1]), &|t| b.at(t)),
            ]);
            eprintln!(
                "joint {past:e} past a sample: speed off by {worst:.3e} beside it; {} spans, curves off by {:.3e} at the samples, {:.3e} between",
                spans(ku),
                off[0],
                off[1]
            );
            assert!(worst < 1e-3, "{past:e} past: speed off by {worst:e}");
            assert!(
                off[0] <= fit && off[1] <= fit * 16.0 / 9.0,
                "{past:e} past: curves off by {off:?}"
            );
        }
    }

    /// A declared corner beside a short piece (#24604 review): a line 100 mm long, a joint where
    /// it turns by 2°, and a line 0.2 mm long, lofted with its copy 10 mm up at the fit
    /// tolerance of 1e-4 mm. Equal spans refused it, 2.08e-3 off at their last level. The short
    /// piece is one base interval, its spans much narrower than the long side's at the same
    /// level: a rule that took it for the coarser side postponed the miss beside the joint, and
    /// grading then split the long side past the last level, where it was fitted. A miss beside
    /// a joint where the curve turns is refused at once, naming the joint.
    #[test]
    fn a_corner_beside_a_short_piece_is_refused() {
        struct Bent(f64);
        impl NetCurve for Bent {
            fn point(&mut self, t: f64) -> Option<Vec3> {
                let s = t.clamp(0.0, 1.0) * 100.2;
                let (sn, cs) = det::sin_cos(2.0_f64.to_radians());
                Some(if s <= 100.0 {
                    v(s, 0.0, self.0)
                } else {
                    v(100.0 + (s - 100.0) * cs, (s - 100.0) * sn, self.0)
                })
            }

            fn joints(&self) -> Vec<f64> {
                vec![100.0 / 100.2]
            }

            fn sharpest_joint(&self) -> Option<(Vec3, f64)> {
                Some((v(100.0, 0.0, self.0), 2.0_f64.to_radians()))
            }
        }
        let r = network_surface(
            &Kernel::default(),
            vec![
                NetworkCurve {
                    curve: Box::new(Bent(0.0)),
                    condition: None,
                },
                NetworkCurve {
                    curve: Box::new(Bent(10.0)),
                    condition: None,
                },
            ],
            vec![],
            Tolerances {
                cross: 1e-3,
                fit: 1e-4,
            },
        )
        .unwrap();
        assert!(
            matches!(
                r,
                Err(NetworkSurfaceRefusal::NotFitted {
                    what: Fitted::Curve(_),
                    joint: Some(([x, ..], angle)),
                    ..
                }) if (x - 100.0).abs() < 1e-9 && (angle - 2.0_f64.to_radians()).abs() < 1e-12
            ),
            "{:?}",
            r.map(|_| "built")
        );
    }

    /// A declared corner that misses only at a midpoint is split (#24683): two lines of 18.6 mm
    /// that meet at a joint where the curve turns by 1.01°, just past [`TANGENT_TOL`], lofted
    /// with its copy 10 mm up at the fit tolerance of 1e-4 mm. Checked at the quarter points it
    /// built with 36 spans. The midpoint check finds a miss beside the joint at the last level of
    /// equal spans and splits it: 38 spans. Judged by the late-miss rules, that midpoint miss
    /// would refuse the network as a corner, 1.02e-4 off: those rules take quarter-point values
    /// ([`KINK_QUARTER`]), and the same kink reads 1.035 times as much at the midpoint.
    #[test]
    fn a_corner_that_misses_only_at_a_midpoint_is_split() {
        #[derive(Clone, Copy)]
        struct Bent(f64);
        impl Bent {
            fn at(self, t: f64) -> Vec3 {
                let s = t.clamp(0.0, 1.0) * 37.2;
                let (sn, cs) = det::sin_cos(1.01_f64.to_radians());
                if s <= 18.6 {
                    v(s, 0.0, self.0)
                } else {
                    v(18.6 + (s - 18.6) * cs, (s - 18.6) * sn, self.0)
                }
            }
        }
        impl NetCurve for Bent {
            fn point(&mut self, t: f64) -> Option<Vec3> {
                Some(self.at(t))
            }

            fn joints(&self) -> Vec<f64> {
                vec![0.5]
            }

            fn sharpest_joint(&self) -> Option<(Vec3, f64)> {
                Some((v(18.6, 0.0, self.0), 1.01_f64.to_radians()))
            }
        }
        let (a, b) = (Bent(0.0), Bent(10.0));
        let fit = 1e-4;
        let made = network_surface(
            &Kernel::default(),
            vec![
                NetworkCurve {
                    curve: Box::new(a),
                    condition: None,
                },
                NetworkCurve {
                    curve: Box::new(b),
                    condition: None,
                },
            ],
            vec![],
            Tolerances { cross: 1e-3, fit },
        )
        .unwrap();
        let s = match made {
            Ok(s) => s.nurb.as_ref().unwrap().clone(),
            Err(r) => panic!("refused {r:?}"),
        };
        let (_, dv) = domain(&s);
        let ku = s.u_knots();
        let off = worst_of(&[
            iso_off_exact(ku, |u| eval(&s, u, dv[0]), &|t| a.at(t)),
            iso_off_exact(ku, |u| eval(&s, u, dv[1]), &|t| b.at(t)),
        ]);
        eprintln!(
            "corner of 1.01° between lines of 18.6 mm: {} spans; curves off by {:.3e} at the samples, {:.3e} between",
            spans(ku),
            off[0],
            off[1]
        );
        assert!(off[0] <= fit, "curves off by {off:?}");
    }

    /// The start mesh is not graded for neighbouring base intervals of very different width:
    /// curves crossed at 0, 1 and 10 mm along x, so the two base intervals are about 1:9 and the
    /// start mesh cuts each into 4 spans, nine times as wide in the second. Straight lines fit
    /// there: the surface has those 8 spans, as with equal spans. With a turn near the far end
    /// (a hyperbola, radius 2 mm, at 9.5 mm along) the fit refines and grades the far spans;
    /// the narrow interval keeps the start mesh's breaks bit for bit (`a + (b − a) k / 4`), and
    /// the wide interval's first span stays more than twice as wide as them: grading splits a
    /// span only beside a refined one, never for a span of the start mesh.
    #[test]
    fn the_start_mesh_is_not_graded_between_its_intervals() {
        let start = |ku: &[f64]| {
            let b = knot_near(ku, 0.1);
            let want: Vec<f64> = (0..=4)
                .map(|k| match k {
                    0 => 0.0,
                    4 => b,
                    _ => b * f64::from(k) / 4.0,
                })
                .collect();
            (b, want)
        };
        let lines = |z: f64| line(v(0.0, 0.0, z), v(10.0, 0.0, z));
        let side = |p: Vec3| line(p, p + v(0.0, 0.0, 5.0));
        let s = built(
            vec![lines(0.0), lines(5.0)],
            [0.0, 1.0, 10.0]
                .iter()
                .map(|&x| side(v(x, 0.0, 0.0)))
                .collect(),
        );
        let mut ku = s.u_knots().to_vec();
        ku.dedup();
        let (b, want) = start(&ku);
        assert_eq!(spans(&ku), 8, "{ku:?}");
        assert_eq!(&ku[..5], want.as_slice());
        assert!((b - 0.1).abs() < 1e-9, "{b}");
        let rho = 2.0;
        let along = |z: f64| hyperbola(z, [0.0, 10.0], 9.5, rho, rho);
        let at = |x: f64| v(x, ((x - 9.5) * (x - 9.5) + rho * rho).sqrt(), 0.0);
        let s = built(
            vec![curve(along(0.0)), curve(along(5.0))],
            [0.0, 1.0, 10.0].iter().map(|&x| side(at(x))).collect(),
        );
        let mut ku = s.u_knots().to_vec();
        ku.dedup();
        let (b, want) = start(&ku);
        eprintln!(
            "1:9 intervals and a turn: crossing at {b}, {} spans, breaks {ku:?}",
            spans(&ku)
        );
        assert!((b - 0.1).abs() < 0.03, "{b}");
        assert!(spans(&ku) > 8, "the turn is refined: {ku:?}");
        assert_eq!(&ku[..5], want.as_slice());
        // the wide interval's first span stays more than twice as wide as the narrow spans
        // beside it: grading splits a span beside a refined one only
        assert!(ku[5] - b > 2.0 * (b / 4.0), "{ku:?}");
    }

    /// The floor of an end span where two derivatives are given ([`G2_END_FLOOR`]) holds for
    /// every target of the direction (#24604 review). The targets share the mesh: a line that
    /// gives two derivatives at the start, and a field that gives none there, running at 1e5
    /// per unit (so half the polyline of a span 2e-7 wide is past the length floor, 746 tol at
    /// 1e-5) with a smooth step of 10 within the first 2e-5. A cubic spline meets the step only
    /// with spans of about `(384/5 tol / |f⁗|)^(1/4)`, `|f⁗| ≈ 10 / (2e-5)⁴`: 1.9e-6, narrower
    /// than the 2.7e-6 at which the line's interpolation system with two end derivatives is
    /// singular to the LU's pivot floor. The field's misses split the end span until it is at
    /// the floor, and then refuse as not fitted, never failed.
    ///
    /// Grading keeps that floor too. Base breaks at 0, 3e-4, 3.5e-4, 0.2, … give a start mesh
    /// of one span per interval: an end span 3e-4 wide beside one 5e-5 wide. The field has a
    /// bump of 2e-5 (width 8e-6) at 3.375e-4, in the narrow span: that span is split, the end
    /// span never misses, and grading would halve it (3e-4 against twice 2.5e-5) to a half
    /// width of 7.5e-5. It is left 3e-4 wide: the space's first knot, the G2 end's extra knot
    /// at the end span's middle, is at least the floor.
    #[test]
    fn a_g2_end_span_keeps_its_floor_for_every_target() {
        let tol = 1e-5;
        let ramp = |x: f64| {
            let e = |y: f64| if y > 0.0 { det::exp(-1.0 / y) } else { 0.0 };
            e(x) / (e(x) + e(1.0 - x))
        };
        let target = |what: Fitted, value: Box<dyn FnMut(f64) -> Step<Vec3>>, ders| Target {
            what,
            value,
            ders,
            tol,
            joint: None,
            joints: Vec::new(),
            lean: [None, None],
        };
        let mut targets = [
            target(
                Fitted::Curve(u_id(0)),
                Box::new(|x: f64| Ok(v(1000.0 * x, 0.0, 0.0))),
                [vec![v(1000.0, 0.0, 0.0), Vec3::ZERO], Vec::new()],
            ),
            target(
                Fitted::CrossTangent(u_id(0)),
                Box::new(move |x: f64| Ok(v(1e5 * x, 10.0 * ramp(x / 2e-5), 0.0))),
                [Vec::new(), Vec::new()],
            ),
        ];
        let r = fit_direction(&Kernel::default(), &[0.0, 1.0], [2, 0], &mut targets, false);
        assert!(
            matches!(
                r,
                Err(Stop::Refused(NetworkSurfaceRefusal::NotFitted {
                    what: Fitted::CrossTangent(_),
                    ..
                }))
            ),
            "{:?}",
            r.map(|_| "fitted")
        );
        let mut targets = [
            target(
                Fitted::Curve(u_id(0)),
                Box::new(|x: f64| Ok(v(1000.0 * x, 0.0, 0.0))),
                [vec![v(1000.0, 0.0, 0.0), Vec3::ZERO], Vec::new()],
            ),
            target(
                Fitted::CrossTangent(u_id(0)),
                Box::new(move |x: f64| {
                    let y = (x - 3.375e-4) / 8e-6;
                    Ok(v(1e5 * x, 2e-5 * det::exp(-y * y), 0.0))
                }),
                [Vec::new(), Vec::new()],
            ),
        ];
        let base = [0.0, 3e-4, 3.5e-4, 0.2, 0.4, 0.6, 0.8, 0.9, 1.0];
        let r = fit_direction(&Kernel::default(), &base, [2, 0], &mut targets, false);
        let first = r.as_ref().map(|(space, _)| {
            let mut k = space.knots().to_vec();
            k.dedup();
            k.get(1).copied().unwrap_or(0.0)
        });
        assert!(
            first.as_ref().is_ok_and(|k| *k >= G2_END_FLOOR),
            "{first:?}"
        );
    }

    /// A cross-boundary field with a kink, as the face's second derivatives have where the edge
    /// crosses a knot line of the face (#37172): `f(x) = (0, max(0, x − 1/3), 0)` on one base
    /// interval, at a tolerance of 6e-5. A cubic spline is off a kink whose slope jumps by `J`
    /// by about `0.0766 J h` in spans `h` wide ([`KINK_QUARTER`]): 1.5e-4 on the last equal
    /// level (`h` = 1/512), so it is split past that level, to widths near 1/2048. Half the
    /// field's change over such a span, `h / 2`, times `2 × 0.0766 sin(TANGENT_TOL / 2)` is
    /// 1.3e-6, far below the tolerance: a curve's length rule would refuse it there. A field
    /// that jumps by 0.01 at the same place is off by a share of the jump in every width, far
    /// past the tolerance, and is refused.
    #[test]
    fn a_field_with_a_kink_is_split_past_the_last_equal_level() {
        let tol = 6e-5;
        let at = 1.0 / 3.0;
        let target = |value: Box<dyn FnMut(f64) -> Step<Vec3>>| Target {
            what: Fitted::CrossTangent(u_id(0)),
            value,
            ders: [Vec::new(), Vec::new()],
            tol,
            joint: None,
            joints: Vec::new(),
            lean: [None, None],
        };
        let fit =
            |t: Target| fit_direction(&Kernel::default(), &[0.0, 1.0], [0, 0], &mut [t], false);
        let kink = move |x: f64| v(0.0, (x - at).max(0.0), 0.0);
        let (space, ctrls) = match fit(target(Box::new(move |x| Ok(kink(x))))) {
            Ok(fitted) => fitted,
            Err(e) => panic!("refused: {e:?}"),
        };
        let off = space.eval(&ctrls[0], at, 0).unwrap().distance(kink(at));
        assert!(off <= 2.0 * tol, "off by {off:e} at the kink");
        let mut knots = space.knots().to_vec();
        knots.dedup();
        let narrowest = knots.windows(2).map(|w| w[1] - w[0]).fold(1.0, f64::min);
        assert!(narrowest < 1.0 / 512.0, "narrowest span {narrowest:e}");
        let jump = move |x: f64| v(0.0, if x < at { 0.0 } else { 0.01 }, 0.0);
        let r = fit(target(Box::new(move |x| Ok(jump(x)))));
        assert!(
            matches!(
                r,
                Err(Stop::Refused(NetworkSurfaceRefusal::NotFitted {
                    what: Fitted::CrossTangent(_),
                    ..
                }))
            ),
            "{:?}",
            r.map(|_| "fitted")
        );
    }

    /// A lean is named as the cause of a late miss only where it accounts for it (#24605
    /// review). A line rising at 0.5° from a G1 face, fitted with the face's tangent as its
    /// end derivative: grading fits the slope mismatch within tolerance. The same line
    /// with an undeclared 5° kink 0.01 or 0.015 mm from the face, in the span beside the
    /// final end span or the one that holds the same point on coarser meshes, still
    /// refuses: the kink's error exceeds what the lean carries there, so it is subject to
    /// the interior length floor.
    #[test]
    fn a_lean_is_named_only_where_it_accounts_for_the_misfit() {
        let lean = Lean {
            boundary: u_id(0),
            slope: 10.0 * det::sin(0.5_f64.to_radians()),
            degrees: 0.5,
            strength: 1.0,
        };
        let rise = det::tan(0.5_f64.to_radians());
        let kink = det::tan(5.0_f64.to_radians());
        let fitted = |bend: f64, at: f64| {
            let mut targets = [Target {
                what: Fitted::Curve(v_id(0)),
                value: Box::new(move |x: f64| {
                    Ok(v(
                        0.0,
                        10.0 * x,
                        10.0 * (rise * x + bend * (x - at).max(0.0)),
                    ))
                }),
                ders: [vec![v(0.0, 10.0, 0.0)], Vec::new()],
                tol: TOL.fit,
                joint: None,
                joints: Vec::new(),
                lean: [Some(lean), None],
            }];
            fit_direction(&Kernel::default(), &[0.0, 1.0], [1, 0], &mut targets, false)
                .map(|_| "fitted")
        };
        let r = fitted(0.0, 1e-3);
        assert!(r.is_ok(), "{r:?}");
        for at in [1e-3, 1.5e-3] {
            let r = fitted(kink, at);
            assert!(
                matches!(
                    r,
                    Err(Stop::Refused(NetworkSurfaceRefusal::NotFitted {
                        what: Fitted::Curve(id),
                        joint: None,
                        ..
                    })) if id == v_id(0)
                ),
                "{at}: {r:?}"
            );
        }
    }

    /// A failure of the spline space keeps its reason and the fit it was making (#34253): it
    /// was passed on as the bare status 1001. Any other failure is passed on as it was.
    #[test]
    fn a_failed_spline_space_fit_is_refused_with_its_reason() {
        use crate::geom::spline_space::{error, Refusal};
        let what = Some(Fitted::Curve(v_id(1)));
        let r = fit_failed(Stop::Failed(error(Refusal::Singular)), what);
        assert!(
            matches!(
                r,
                Stop::Refused(NetworkSurfaceRefusal::FitFailed {
                    what: Some(Fitted::Curve(id)),
                    failure: NurbsFailure::Singular,
                }) if id == v_id(1)
            ),
            "{r:?}"
        );
        let r = fit_failed(Stop::Failed(error(Refusal::Knots)), None);
        assert!(
            matches!(
                r,
                Stop::Refused(NetworkSurfaceRefusal::FitFailed {
                    what: None,
                    failure: NurbsFailure::Knots,
                })
            ),
            "{r:?}"
        );
        let r = fit_failed(Stop::Failed(bad("not the spline space")), what);
        assert!(matches!(r, Stop::Failed(_)), "{r:?}");
    }

    /// A periodic fit (a tube's, round its rings) fails as the spline space's own fits do, so it
    /// is refused with its reason the same way: a cubic on one span has four unknowns, and two
    /// nodes and three seam rows are five conditions, which the space refuses.
    #[test]
    fn a_failed_periodic_fit_is_refused_with_its_reason() {
        use crate::geom::spline_space::{Interpolant, Space};
        let space = Space::polynomial(3, 0.0, 1.0).unwrap();
        let Err(e) = Interpolant::periodic(space, vec![0.0, 0.5]) else {
            panic!("five conditions on four unknowns were solved");
        };
        let want = *e.nurbs_failure().unwrap();
        let r = fit_failed(Stop::Failed(e), Some(Fitted::Curve(u_id(0))));
        assert!(
            matches!(
                r,
                Stop::Refused(NetworkSurfaceRefusal::FitFailed {
                    what: Some(Fitted::Curve(id)),
                    failure,
                }) if id == u_id(0) && failure == want
            ),
            "{r:?}"
        );
    }

    /// A failed fit of strength 1's surface, which the fold check compares with, is refused
    /// with its reason (#34253 review): it was taken for a strength not proved, whose advice is
    /// a lower strength. A refusal of strength 1's geometry still leaves the strength not
    /// proved, and a failure of the kernel passes on.
    #[test]
    fn a_failed_fit_at_strength_one_passes_through_the_fold_check() {
        let first = FoldCheck {
            curve: u_id(0),
            strength: 2.5,
            along_u: true,
            end: 0,
            tol: 1e-6,
        };
        let failed = NetworkSurfaceRefusal::FitFailed {
            what: None,
            failure: NurbsFailure::Singular,
        };
        let r = compared_with(Err(Stop::Refused(failed)), &first).err();
        assert!(
            matches!(
                r,
                Some(Stop::Refused(NetworkSurfaceRefusal::FitFailed {
                    what: None,
                    failure: NurbsFailure::Singular,
                }))
            ),
            "{r:?}"
        );
        let turns = NetworkSurfaceRefusal::TangentTurnsBack { curve: v_id(1) };
        let r = compared_with(Err(Stop::Refused(turns)), &first).err();
        assert!(
            matches!(
                r,
                Some(Stop::Refused(NetworkSurfaceRefusal::StrengthNotProved {
                    curve,
                    strength,
                    largest,
                })) if curve == u_id(0) && strength == 2.5 && largest == 1.0
            ),
            "{r:?}"
        );
        let r = compared_with(Err(Stop::Failed(bad("not the spline space"))), &first).err();
        assert!(matches!(r, Some(Stop::Failed(_))), "{r:?}");
    }

    /// A flat face square to z along a curve, on the side of it that `outward` points away from:
    /// `side` 1 leaves it the way of +x, -1 the way of -x.
    struct FlatBeside(f64);
    impl CrossFace for FlatBeside {
        fn frame(&mut self, _: Vec3, tangent: Vec3) -> Option<FaceFrame> {
            let normal = v(0.0, 0.0, 1.0);
            let across = tangent.cross(normal);
            let way = if across.x > 0.0 { self.0 } else { -self.0 };
            Some(FaceFrame {
                normal,
                outward: across * (way / across.length()),
                form: [0.0; 3],
            })
        }
    }

    /// The bent edge of #37172's tests at height `z`: the cubic Bézier curve of (0, -80), (80, 0),
    /// (80, 0), (0, 80), which with `t` from its middle is `x = 240 (1/4 - t²)`,
    /// `y = 80 (2 t³ + 1.5 t)`. In the middle `y' = 120` and `x'' = -480`, so it bends with radius
    /// `120² / 480 = 30`, its tightest, about (30, 0): towards -x.
    fn bent_edge<'a>(z: f64, side: f64, g: Continuity, strength: f64) -> NetworkCurve<'a> {
        let c = NetworkCurve {
            curve: Box::new(F(move |s: f64| {
                let t = s - 0.5;
                v(
                    240.0 * (0.25 - t * t),
                    80.0 * (2.0 * t * t * t + 1.5 * t),
                    z,
                )
            })),
            condition: Some(Condition::new(
                g,
                Box::new(FlatBeside(side)) as Box<dyn CrossFace>,
            )),
        };
        strong(c, strength)
    }

    fn noted(u: Vec<NetworkCurve>) -> (BSplineSurface, Vec<SideNote>) {
        use crate::surface::surface::assert_valid::NET_FOLD_TESTS;
        let (s, _, notes) =
            network_surface_noted(&Kernel::default(), u, vec![], TOL, &NET_FOLD_TESTS)
                .unwrap()
                .unwrap();
        (s, notes)
    }

    fn net_doubles_back(s: &BSplineSurface) -> bool {
        use crate::surface::surface::assert_valid::fails_net_fold_test;
        use crate::surface::surface::Surface as Whole;
        fails_net_fold_test(&Kernel::default(), &Whole::from(s.clone())).unwrap()
    }

    /// #37172: two flat sheets 270 mm apart (z = 0 and z = 270) cut along the same bent edge
    /// ([`bent_edge`]), the first left the way the edge bulges, the second towards the centre it
    /// bends about. The step between them is square to both, so the natural tangent is 270 mm
    /// long, straight out.
    ///
    /// G1: the surface is cubic across on one span, so the row beside the second edge is the edge
    /// moved in by 270 / 3 = 90 mm. A curve moved by `d` towards the centre of a bend of radius
    /// 30 runs at `1 - d / 30` of its speed there: -2, backwards, and forwards again at the ends,
    /// so the row turns back twice, and Stitch refuses the surface. It runs forward for strengths
    /// below 30 / 90 = 0.333: of 0.75, 0.5625, 0.4219, 0.3164 the last is the first.
    ///
    /// G2: cubic on three spans, knots 1/3 and 2/3: the first row is moved by `270 (1/3) / 3 = 30`
    /// mm, the second by `270 (1/3 + 2/3) / 3 = 90` mm (the faces are flat, no second derivative),
    /// as far as G1's row, so the same strength is the first.
    ///
    /// The first edge's rows move away from the centre, and are only longer: it keeps strength 1.
    /// The surface still leaves both sheets in their planes, and with no curvature for G2.
    #[test]
    fn a_tangent_too_long_for_the_bend_of_its_side_is_shortened() {
        let strength = 0.316_406_25;
        for g in [Continuity::G1, Continuity::G2] {
            let (s, notes) = noted(vec![
                bent_edge(0.0, 1.0, g, 1.0),
                bent_edge(270.0, -1.0, g, 1.0),
            ]);
            assert!(!net_doubles_back(&s), "{g:?}");
            let curve = u_id(1);
            assert_eq!(notes, vec![SideNote::Eased { curve, strength }], "{g:?}");
            let s = s.nurb.as_ref().unwrap();
            let (du, dv) = domain(s);
            for k in 0..=20 {
                let u = du[0] + (du[1] - du[0]) * f64::from(k) / 20.0;
                for w in dv {
                    let off = normal_off(s, u, w, v(0.0, 0.0, 1.0));
                    assert!(off < 1e-6, "{g:?}: {off}° at {u}, {w}");
                    let (_, _, second) = partials_v(s, u, w);
                    if g == Continuity::G2 {
                        assert!(second.z.abs() < 1e-6, "{second:?} at {u}, {w}");
                    }
                }
            }
        }
    }

    /// The same sheets with the second tangent's strength chosen by the caller, the double just
    /// below 1: it is kept, the net turns back as at 1, and the side is named.
    #[test]
    fn a_tangent_strength_the_caller_chose_is_kept_where_it_turns_back() {
        for g in [Continuity::G1, Continuity::G2] {
            let (s, notes) = noted(vec![
                bent_edge(0.0, 1.0, g, 1.0),
                bent_edge(270.0, -1.0, g, 1.0 - f64::EPSILON / 2.0),
            ]);
            assert!(net_doubles_back(&s), "{g:?}");
            assert_eq!(notes, vec![SideNote::TurnsBack { curve: u_id(1) }], "{g:?}");
        }
    }

    /// Sides that need no shorter tangent keep theirs: two lines 10 mm apart in one plane, facing
    /// each other with G1. The tangents are the step, so the net's rows are at y = 0, 10/3, 20/3
    /// and 10, and there is nothing to say.
    #[test]
    fn a_net_that_does_not_turn_back_keeps_its_tangents() {
        let (s, notes) = noted(vec![plane_edge(0.0, 10.0, 1.0), plane_edge(10.0, 0.0, 1.0)]);
        assert!(notes.is_empty(), "{notes:?}");
        let s = s.nurb.as_ref().unwrap();
        assert_eq!(s.m(), 3, "one cubic span across");
        for i in 0..=s.n() {
            for (j, y) in [0.0, 10.0 / 3.0, 20.0 / 3.0, 10.0].into_iter().enumerate() {
                let c = s.cpt(i, j).unwrap();
                assert!((c.y - y).abs() < 1e-9 && c.z.abs() < 1e-9, "{c:?}");
            }
        }
    }

    /// A side no length helps: it leaves its plane the way of +y, and the other curve is behind
    /// it, at (y, z) = (-10, 1). The angle from +y to that step is `180° - atan(1 / 10)` = 174.3°,
    /// and the turn of the net's columns is that at the least, more at every longer tangent. The
    /// surface is built as asked, and the side named.
    #[test]
    fn a_side_no_tangent_length_cures_is_built_and_named() {
        let (s, notes) = noted(vec![
            plane_edge(0.0, 10.0, 1.0),
            line(v(0.0, -10.0, 1.0), v(10.0, -10.0, 1.0)),
        ]);
        assert!(net_doubles_back(&s));
        assert_eq!(notes, vec![SideNote::TurnsBack { curve: u_id(0) }]);
    }
}
